// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the plugin does with any calls that a host of VST3's may make of it, held to what it promises:
//! a property of an input of any bytes, which panics where the plugin breaks its promise. The
//! mutation tests of keptone-vst3 (`any_calls.rs`) check it on inputs made at random, and a fuzz target
//! of fuzz/libfuzzer, which takes this file and the simulator by their paths, on what libFuzzer makes
//! up: the two check the same.

#![allow(dead_code, unreachable_pub, reason = "each of the tests takes some of it")]

use core::cell::Cell;

use keptone_host::parameters::Parameter;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State};
use keptone_model::system::{Block as Voices, ProgramSelect};
use keptone_vst3::abi;

use crate::simulator::{ANY, Block, Curve, Event, Format, Host, Terms};

/// The most work that an input may ask for, in samples rendered: a call that renders none takes as
/// long as some of them, which [`price`] says, so that no input of any length keeps a target for
/// longer than a few seconds.
const MOST: u32 = 8192;

/// What a call costs beside the samples that it renders, in samples, by the time that both take under
/// the address sanitizer.
const fn price(call: u8) -> u32 {
    match call {
        // Every parameter's value, twice.
        0xd1 => 400,
        // An engine prepared.
        0xd3 => 600,
        // A state written, read and loaded.
        0xe0..=0xef => 20,
        _ => 10,
    }
}

/// Asserts that a block is one that a host can take: rendered, every sample a number, no channel said
/// to be silent that is not, and what the plugin gives beside it at the block's own samples in their
/// order, the parameters' values normalized.
pub fn assert_sound(block: &Block, label: &str) {
    assert_eq!(block.result, abi::OK, "{label}");
    let samples = block.channels.first().map_or(0, Vec::len);
    for (n, channel) in block.channels.iter().enumerate() {
        for (n, sample) in channel.iter().enumerate() {
            assert!(sample.is_finite(), "{label}, sample {n}: {sample}");
        }
        let silent = channel.iter().all(|&sample| sample == 0.0);
        assert!(silent || block.silence >> n & 1 == 0, "{label}: channel {n}");
    }
    let last = i32::try_from(samples.saturating_sub(1)).expect("a short block");
    for curve in &block.changes {
        let (at, values): (Vec<i32>, Vec<f64>) = curve.points.iter().copied().unzip();
        let within = at.iter().all(|at| (0..=last).contains(at));
        assert!(within && at.is_sorted(), "{label}: {curve:?}");
        assert!(
            values.iter().all(|value| (0.0..=1.0).contains(value)),
            "{label}: {curve:?}"
        );
    }
    for (at, bytes) in &block.sent {
        assert!((0..=last).contains(at), "{label}: {at}");
        assert_eq!((bytes.first(), bytes.last()), (Some(&0xf0), Some(&0xf7)), "{label}");
    }
}

/// An input's bytes, 0 after the last.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn byte(&mut self) -> u8 {
        let Some((&byte, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        byte
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        [(); N].map(|()| self.byte())
    }

    /// So many, as far as there are.
    fn take(&mut self, count: usize) -> &[u8] {
        let (taken, rest) = self.0.split_at(count.min(self.0.len()));
        self.0 = rest;
        taken
    }

    /// A normalized number in the steps of a byte and some beyond its ends; one that a host may give by
    /// mistake, which is none, one without end, the largest there are, the least or a 0 from below; or
    /// any at all.
    fn number(&mut self) -> f64 {
        match self.byte() {
            248 => f64::NAN,
            249 => f64::INFINITY,
            250 => f64::NEG_INFINITY,
            251 => f64::MAX,
            252 => f64::MIN,
            253 => f64::from_bits(1),
            254 => -0.0,
            255 => f64::from_bits(u64::from_le_bytes(self.array())),
            step => (f64::from(step) - 40.0) / 160.0,
        }
    }

    /// The same in 32 bits.
    #[expect(clippy::cast_possible_truncation, reason = "the nearest of 32 bits")]
    #[expect(clippy::as_conversions, reason = "no other conversion rounds a binary64 to 32 bits")]
    fn small(&mut self) -> f32 {
        self.number() as f32
    }

    /// A number that names something, −1 for any.
    fn name(&mut self) -> i8 {
        i8::from_le_bytes(self.array())
    }

    /// A sample of a block of so many, or one just about it.
    fn sample(&mut self, samples: u8) -> i32 {
        i32::from(self.byte()) % (i32::from(samples) + 3) - 1
    }

    /// A parameter's identifier: one of the parts' own, one of a channel's, or any at all.
    fn parameter(&mut self) -> u32 {
        let place = u16::from_le_bytes(self.array());
        match (Parameter::at(usize::from(place), 2), place >> 13) {
            (Some(parameter), _) => parameter.id().bits(),
            (None, 1..=6) => 7 << 28 | u32::from(place >> 8 & 0x1f) << 12 | u32::from(place & 0xff) << (place >> 15),
            _ => u32::from_le_bytes(self.array()),
        }
    }

    /// The points of a parameter in a block, whose samples a host has in their order most often.
    fn curve(&mut self, samples: u8) -> Curve {
        let id = self.parameter();
        let count = self.byte();
        let mut points: Vec<(i32, f64)> = (0..count % 6).map(|_| (self.sample(samples), self.number())).collect();
        if count < 0xf0 {
            points.sort_by_key(|&(at, _)| at);
        }
        Curve { id, points }
    }

    /// An event at one of so many samples or just about them.
    fn event(&mut self, samples: u8) -> Event {
        let kind = self.byte();
        let sample = self.sample(samples);
        let id = i32::from(self.name());
        let place = |bytes: &mut Self| [bytes.name(), bytes.name()].map(i16::from);
        match kind % 8 {
            0 | 1 => {
                let place = place(self);
                Event::tuned(sample, id, place, self.small(), 100.0 * self.small())
            }
            2 => Event::off(sample, id, place(self)),
            3 => {
                let place = place(self);
                Event::pressure(sample, id, place, self.small())
            }
            4 => {
                let types = [0, 1, 2, 3, 4, 5, 6, 100_000, 100_001, 202_001, 202_002, 202_003];
                let type_id = types[usize::from(self.byte()) % types.len()];
                Event::expression(sample, type_id, id, self.number())
            }
            5 | 6 => {
                let count = usize::from(u16::from_le_bytes(self.array()));
                Event::sysex(sample, self.take(count))
            }
            // What says nothing to Keptone, or nothing at all.
            _ => {
                let mut other = Event::off(sample, id, [0, 60]);
                (other.raw.kind, other.raw.bus_index) = (u16::from(self.byte() | 8), i32::from(self.name()));
                other
            }
        }
    }

    /// A state of settings that make an engine small enough to prepare and to render at once.
    fn state(&mut self) -> State {
        let [voices, parts, flags, notes] = self.array();
        let mut state = State::new();
        let on = |bit: u8| u64::from(flags >> bit & 1);
        let choice = |bit: u8| Value::Choice(flags >> bit & 1);
        for (name, value) in [
            ("voice.count", Value::Integer(1 + u64::from(voices % 4))),
            ("part.count", Value::Integer(1 + u64::from(parts % 3))),
            ("output.kernel_s", Value::Number(if on(0) == 1 { 0.002 } else { 0.005 })),
            ("output.channels", choice(1)),
            ("lfo.scope", choice(2)),
            ("midi.mpe_lower", Value::Integer(5 * on(3))),
            ("syx.accept_bad_checksum", Value::Switch(on(4) == 0)),
            ("syx.report_bytes", Value::Integer(300 * on(5))),
            ("expression.notes", Value::Integer(u64::from(notes % 5))),
            ("voice.max_panels", Value::Integer(16)),
        ] {
            let number = settings::number_of(name).expect("a setting");
            assert!(state.set_setting(number, value), "{name}");
        }
        if on(6) == 1 {
            state.system.program_select = ProgramSelect::Performance;
        }
        if on(7) == 1 {
            state.system.receive_block = Voices::SECOND;
        }
        state
    }
}

/// The channels of the output that a state's settings ask for.
pub fn channels(state: &State) -> usize {
    let number = settings::number_of("output.channels").expect("a setting");
    if state.settings().get(number) == Some(Value::Choice(1)) {
        1
    } else {
        2
    }
}

/// The normalized values that the host sees of the parts' own parameters.
fn seen(host: &Host) -> Vec<(u32, u64)> {
    let ids = (0..host.count()).map(|place| host.info(place).expect("a parameter").id);
    ids.filter(|id| id >> 28 < 7)
        .map(|id| (id, host.value(id).to_bits()))
        .collect()
}

/// Saves the plugin's state and loads it, which changes nothing that the host sees.
fn saved_and_loaded(host: &Host) -> Vec<u8> {
    let saved = host.save(1 << 16, usize::MAX).expect("a state");
    let before = seen(host);
    assert!(host.load(&saved, 1 << 16, usize::MAX, abi::OK));
    assert_eq!(seen(host), before);
    saved
}

/// Looks at the parameter at a place that a number gives: its value is a normalized one, and the text of
/// that and of any other reads back as a value of the same text.
fn look(host: &Host, drawn: u16) {
    let info = host.info(i32::from(drawn) % host.count()).expect("a parameter");
    let value = host.value(info.id);
    for value in [value, f64::from(drawn) / 65_535.0] {
        assert!((0.0..=1.0).contains(&value), "{value}");
        let text = host.text(info.id, value).expect("a text");
        let read = host.read(info.id, &text).expect("a value");
        assert_eq!(host.text(info.id, read), Some(text), "{value}");
    }
}

/// Drives an instance of the plugin by the calls that an input's bytes say, 0 after the last: four for
/// the settings, and then a byte for each call with what it needs after it. Every block's samples are
/// numbers, what the plugin gives beside them is what a host can take, and it never calls the allocator
/// on the audio thread; a value that the controller is told is the one that it shows, where the host
/// gives a number and the parameter is there; and a state that is saved is one that loads as itself, with
/// every value as it was. A state of the input's own may ask for more than there is, and is not prepared.
pub fn drive(input: &[u8]) {
    let mut bytes = Bytes(input);
    let mut host = Host::new();
    // Every second one counts its samples.
    host.time = Cell::new(input.len().is_multiple_of(2).then_some(0));
    let state = bytes.state();
    host.take(&state::write(&state));
    let mut active = host.activate(48_000.0);
    assert!(active);
    host.channels = channels(&state);
    let (mut spent, mut foreign) = (0, false);
    while !bytes.0.is_empty() && spent < MOST {
        let call = bytes.byte();
        spent += price(call);
        match call {
            0..=0xbf if active => {
                let samples = bytes.byte();
                let curves: Vec<Curve> = (0..call & 3).map(|_| bytes.curve(samples)).collect();
                let mut events: Vec<Event> = (0..call >> 2 & 7).map(|_| bytes.event(samples)).collect();
                if call & 0x20 == 0 {
                    events.sort_by_key(|event| event.raw.sample_offset);
                }
                let terms = match call >> 6 {
                    0 => ANY,
                    1 => Terms {
                        format: Format::Narrow,
                        ..ANY
                    },
                    _ => Terms {
                        room: [None, Some(0), Some(1)][usize::from(samples % 3)],
                        ..ANY
                    },
                };
                let block = host.render(&curves, &events, i32::from(samples), terms);
                assert_sound(&block, "a block");
                if samples & 1 == 0 {
                    host.attend(&block);
                }
                spent += u32::from(samples);
            }
            0xc0..=0xcf => host.sleep(1 << (call & 15)),
            0xd0 => {
                host.meet(false);
                host.meet(true);
            }
            0xd1 => {
                saved_and_loaded(&host);
            }
            0xd2 if active => host.reset(),
            0xd3 => {
                if active {
                    host.deactivate();
                    active = false;
                }
                if foreign {
                    break;
                }
                let rate = [44_100.0, 48_000.0, 96_000.0, 8000.0][usize::from(bytes.byte() % 4)];
                active = host.activate(rate);
                assert!(active);
                let saved = host.save(1 << 16, usize::MAX).expect("a state");
                host.channels = channels(&state::read(&saved, 64).expect("a state").0);
            }
            0xd4 => look(&host, u16::from_le_bytes(bytes.array())),
            0xd5 => {
                let count = usize::from(u16::from_le_bytes(bytes.array()));
                foreign |= host.load(bytes.take(count), 1 << 16, usize::MAX, abi::OK);
            }
            0xd6..=0xdf => {
                let (id, given) = (bytes.parameter(), bytes.number());
                let shown = host.show(id, given);
                assert!(shown == abi::OK || shown == abi::INVALID_ARGUMENT);
                assert!((0.0..=1.0).contains(&host.value(id)));
            }
            0xe0..=0xef => {
                let saved = host.save(1 << 16, usize::MAX).expect("a state");
                let (mut state, _) = state::read(&saved, 64).expect("a state");
                let place = usize::from(u16::from_le_bytes(bytes.array()));
                let number = 200.0 * bytes.number();
                if let Some(Parameter::Part(part, parameter)) = Parameter::at(place, 2)
                    && let Some(part) = state.parts_mut().get_mut(usize::from(part))
                {
                    part.set_value(parameter, number);
                }
                host.take(&state::write(&state));
            }
            _ => {}
        }
    }
    if active {
        host.deactivate();
    }
    let saved = saved_and_loaded(&host);
    assert_eq!(host.save(1 << 16, usize::MAX).expect("a state"), saved);
}

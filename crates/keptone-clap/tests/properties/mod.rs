// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the plugin does with any calls that a host may make of it, held to what it promises: a
//! property of an input of any bytes, which panics where the plugin breaks its promise. The
//! mutation tests of keptone-clap (`any_calls.rs`) check it on inputs made at random, and a fuzz
//! target of fuzz/libfuzzer, which takes this file and the simulator by their paths, on what
//! libFuzzer makes up: the two check the same.

#![allow(dead_code, unreachable_pub, reason = "each of the tests takes some of it")]

use core::sync::atomic::AtomicI64;

use keptone_clap::abi;
use keptone_host::parameters::Parameter;
use keptone_model::id::ParameterId;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State};
use keptone_model::system::{Block, ProgramSelect};

use crate::simulator::{Block as Rendered, Event, Format, Role, Simulator, header};

/// The most work that an input may ask for, in samples rendered: a call that renders none takes as
/// long as some of them, which [`price`] says, so that no input of any length keeps a target for
/// longer than a few seconds.
const MOST: u32 = 8192;

/// What a call costs beside the samples that it renders, in samples, by the time that both take under
/// the address sanitizer.
const fn price(call: u8) -> u32 {
    match call {
        // Every parameter's description and value, twice.
        0xd1 => 800,
        // An engine prepared.
        0xd3 => 600,
        // A state written, read and loaded.
        0xe0..=0xef => 20,
        _ => 10,
    }
}

/// Asserts that a block is one that a host can take: rendered, every sample a number, and what the
/// plugin sent in the order of its samples.
pub fn assert_sound(block: &Rendered, label: &str) {
    assert_ne!(block.status, abi::PROCESS_ERROR, "{label}");
    for channel in &block.channels {
        for (n, sample) in channel.iter().enumerate() {
            assert!(sample.is_finite(), "{label}, sample {n}: {sample}");
        }
    }
    let times: Vec<u32> = block.sent.iter().map(|event| event.header().time).collect();
    assert!(times.is_sorted(), "{label}: {times:?}");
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

    /// A number of a range and half as much again beyond it, in the steps of a byte; one that a host
    /// may give by mistake, which is none, one without end, the largest there are, the least or a 0
    /// from below; or any at all.
    fn number(&mut self, least: f64, most: f64) -> f64 {
        match self.byte() {
            248 => f64::NAN,
            249 => f64::INFINITY,
            250 => f64::NEG_INFINITY,
            251 => f64::MAX,
            252 => f64::MIN,
            253 => f64::from_bits(1),
            254 => -0.0,
            255 => f64::from_bits(u64::from_le_bytes(self.array())),
            step => least + (most - least) * (f64::from(step) - 40.0) / 160.0,
        }
    }

    /// A number that names something, −1 for any.
    fn name(&mut self) -> i8 {
        i8::from_le_bytes(self.array())
    }

    /// A parameter's identifier, by its place among those of two parts, or any at all.
    fn parameter(&mut self) -> (u32, (f64, f64)) {
        let place = usize::from(u16::from_le_bytes(self.array()));
        if let Some(parameter) = Parameter::at(place, 2) {
            return (parameter.id().bits(), parameter.range());
        }
        let id = u32::from_le_bytes(self.array());
        (id, named(id).map_or((0.0, 1.0), Parameter::range))
    }

    /// Puts a number into a state, a setting's that a host moves or a parameter's of a part, which
    /// may lie beyond its scale; one that it does not take changes nothing.
    fn put(&mut self, state: &mut State) {
        let place = usize::from(u16::from_le_bytes(self.array()));
        let Some(parameter) = Parameter::at(place, 2) else {
            return;
        };
        let (least, most) = parameter.range();
        let number = self.number(least, most);
        if let Parameter::Part(part, parameter) = parameter {
            if let Some(part) = state.parts_mut().get_mut(usize::from(part)) {
                part.set_value(parameter, number);
            }
        } else if parameter != Parameter::MasterTune {
            state.set_setting(parameter.id().number(), Value::Number(number));
        }
    }

    /// An event at one of so many samples or just after them.
    fn event(&mut self, samples: u32) -> Event {
        let kind = self.byte();
        let time = u32::from(self.byte()) % (samples + 2);
        match kind % 10 {
            kind @ 0..=2 => {
                let id = i32::from(self.name());
                let place = [self.name(), self.name()].map(i16::from);
                let kinds = [abi::EVENT_NOTE_ON, abi::EVENT_NOTE_OFF, abi::EVENT_NOTE_CHOKE];
                Event::note(kinds[usize::from(kind)], time, id, place, self.number(0.0, 1.0))
            }
            3 => {
                let (expression, id) = (i32::from(self.name()), i32::from(self.name()));
                Event::expression(time, expression, id, self.number(0.0, 1.0))
            }
            4 => {
                let (id, (least, most)) = self.parameter();
                Event::value(time, id, self.number(least, most))
            }
            5 => {
                let (id, (least, most)) = self.parameter();
                let notes = i32::from(self.name());
                Event::modulation(time, id, notes, self.number(least - most, most - least))
            }
            6 => Event::midi(time, self.array()),
            7 => {
                let count = usize::from(u16::from_le_bytes(self.array()));
                Event::sysex(time, self.take(count))
            }
            // Of a channel's message or a system-exclusive one's most often, which have two words.
            9 => {
                let [one, other] = [self.array(), self.array()].map(u32::from_be_bytes);
                Event::packet(time, [one, other, 0, 0])
            }
            // What says nothing, or says too little of what it is.
            _ => {
                let mut other = header::<abi::EventHeader>(u16::from(self.byte()), time);
                other.space_id = u16::from(self.byte() % 3);
                Event::Other(other)
            }
        }
    }

    /// So many events, in the order of their samples, as the interface asks for them.
    fn events(&mut self, count: u8, samples: u32) -> Vec<Event> {
        let mut events: Vec<Event> = (0..count).map(|_| self.event(samples)).collect();
        events.sort_by_key(|event| event.header().time);
        events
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
            state.system.receive_block = Block::SECOND;
        }
        state
    }
}

/// The channels of the output that a state's settings ask for.
fn channels(state: &State) -> u32 {
    let number = settings::number_of("output.channels").expect("a setting");
    if state.settings().get(number) == Some(Value::Choice(1)) {
        1
    } else {
        2
    }
}

/// A note's start whose header says so many bytes too few of it, one at the least.
fn cut(by: u32) -> Event {
    let mut event = Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 60], 1.0);
    if let Event::Note(note) = &mut event {
        note.header.size -= 1 + by % 24;
    }
    event
}

/// The values that the host sees.
fn seen(host: &Simulator) -> Vec<f64> {
    let value = |place| host.value(host.info(place).expect("a parameter").id);
    (0..host.count()).map(|place| value(place).expect("a value")).collect()
}

/// The parameter that an identifier names, where it names one.
fn named(id: u32) -> Option<Parameter> {
    Parameter::of(ParameterId::from_bits(id)?, u16::MAX)
}

/// Whether the host is told to hide a parameter, which nothing has then: one of a supplement's, of a
/// part whose patch has none.
fn is_hidden(host: &Simulator, id: u32) -> bool {
    // Its place among the parameters, whose descriptions take long, all of them.
    let is_it = |place: &u32| {
        let place = usize::try_from(*place).expect("a place");
        named(id).is_some_and(|parameter| Parameter::at(place, u16::MAX) == Some(parameter))
    };
    let info = (0..host.count()).find(is_it).and_then(|place| host.info(place));
    info.is_some_and(|info| info.flags & abi::PARAM_IS_HIDDEN != 0)
}

/// Saves the plugin's state and loads it, which changes nothing that the host sees.
fn saved_and_loaded(host: &Simulator) -> Vec<u8> {
    let saved = host.save(1 << 16, usize::MAX).expect("a state");
    let before = seen(host);
    assert!(host.load(&saved, 1 << 16, usize::MAX));
    let after = seen(host);
    assert_eq!(after.len(), before.len());
    for (place, (after, before)) in after.iter().zip(&before).enumerate() {
        assert!(after - before == 0.0, "the one at {place}: {after}, {before} before");
    }
    saved
}

/// Looks at the parameter at a place that a number gives: its value lies within its range, and
/// the text of that value, and of the place in the range that the number gives, where the
/// parameter may take none, reads back as a value of the same text.
fn look(host: &Simulator, drawn: u16) {
    let info = host.info(u32::from(drawn) % host.count()).expect("a parameter");
    let value = host.value(info.id).expect("a value");
    assert!((info.min_value..=info.max_value).contains(&value), "{value}");
    let within = (info.max_value - info.min_value).mul_add(f64::from(drawn) / 65_535.0, info.min_value);
    for value in [value, within] {
        let text = host.text(info.id, value, 256).expect("a text");
        let read = host.read(info.id, &text).expect("a value");
        assert_eq!(host.text(info.id, read, 256), Some(text), "{value}");
    }
}

/// Drives an instance of the plugin by the calls that an input's bytes say, 0 after the last: four
/// for the settings, and then a byte for each call with what it needs after it. Every block's
/// samples are numbers, what the plugin sends comes in order, and it never calls the allocator on
/// the audio thread; a plugin that says that it sleeps gives silence until something comes, which
/// an event is not that says too little of itself; the host sees values within their ranges, and
/// after one that it gives what the parameter takes of it, or the one before where it gives no
/// number, where the parameter is hidden, and where it gives A4 a frequency that is not above 0;
/// and a state that is saved is one that loads as itself, with every value as it was. A state of
/// the input's own may ask for more than there is, and is not activated.
pub fn drive(input: &[u8]) {
    let mut bytes = Bytes(input);
    let mut host = Simulator::new();
    // Every second one counts the samples for which it lets the plugin sleep.
    host.steady = AtomicI64::new(i64::from(input.len().is_multiple_of(2)) - 1);
    let state = bytes.state();
    assert!(host.load(state::write(&state).as_bytes(), 1 << 16, usize::MAX));
    let mut active = host.activate(48_000.0);
    assert!(active);
    host.channels = channels(&state);
    let (mut spent, mut foreign) = (0, false);
    while !bytes.0.is_empty() && spent < MOST {
        let call = bytes.byte();
        spent += price(call);
        match call {
            0..=0xbf if active => {
                let samples = u32::from(bytes.byte());
                let events = bytes.events(call & 15, samples);
                let format = if call & 16 == 0 { Format::Wide } else { Format::Narrow };
                let room = if call & 32 == 0 { usize::MAX } else { 2 };
                let block = host.render(&events, samples, format, room);
                assert_sound(&block, "a block");
                if block.status == abi::PROCESS_SLEEP {
                    // For up to an hour, by the block's length.
                    host.sleep(1 << (samples % 28));
                    let asleep = host.block(&[cut(samples)], 4);
                    assert_eq!(asleep.status, abi::PROCESS_SLEEP);
                    assert!(asleep.channels.iter().flatten().all(|&sample| sample == 0.0));
                }
                spent += samples;
            }
            0xc0..=0xcf => {
                let role = if active { Role::Audio } else { Role::Main };
                host.flush(&bytes.events(call & 15, 1), role);
            }
            0xd0 => {
                host.attend();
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
            0xd4 => {
                look(&host, u16::from_le_bytes(bytes.array()));
            }
            0xd5 => {
                let count = usize::from(u16::from_le_bytes(bytes.array()));
                foreign |= host.load(bytes.take(count), 1 << 16, usize::MAX);
            }
            0xd6..=0xdf => {
                let (id, (least, most)) = bytes.parameter();
                let given = bytes.number(least, most);
                let before = host.value(id);
                let no_frequency = named(id) == Some(Parameter::A4) && given <= 0.0;
                let taken = given.is_finite() && !no_frequency && !is_hidden(&host, id);
                host.flush(
                    &[Event::value(0, id, given)],
                    if active { Role::Audio } else { Role::Main },
                );
                let after = host.value(id);
                assert_eq!(after.is_some(), before.is_some());
                if let Some((before, after)) = before.zip(after) {
                    let expected = if taken { given.clamp(least, most) } else { before };
                    let apart = (after - expected).abs();
                    // Of a parameter of whole values it is the integer part, or the next one
                    // where the number all but reaches it.
                    let whole = taken && named(id).is_some_and(|parameter| !parameter.is_number());
                    let part = after.fract() == 0.0 && (-1.0 / 1024.0..1.0).contains(&(expected - after));
                    assert!(
                        apart == 0.0 || whole && part,
                        "{given:e} of {least} to {most} is seen as {after}, after {before}"
                    );
                }
            }
            0xe0..=0xef => {
                let saved = host.save(1 << 16, usize::MAX).expect("a state");
                let (mut state, _) = state::read(&saved, 64).expect("a state");
                bytes.put(&mut state);
                assert!(host.load(state::write(&state).as_bytes(), 1 << 16, usize::MAX));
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

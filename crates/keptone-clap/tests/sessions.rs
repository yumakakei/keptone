// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whole sessions through CLAP's binary interface (docs/DESIGN.md §9.2), drawn at random: blocks
//! of any length with events of every kind, those that no host should send among them, in
//! settings drawn too, between which the main thread saves and loads states, asks for values and
//! answers the plugin's callbacks, on one thread and on two at once. Every sample is finite, and
//! the audio thread never calls the allocator, which ends the test where it does: that it would
//! a canary shows. What a session gives does not hang on the blocks in which it is rendered.

mod properties;
mod simulator;

use std::path::Path;
use std::process::Command;

use keptone_clap::abi;
use keptone_host::parameters::Parameter;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State};
use keptone_model::system::{Block, ProgramSelect};
use keptone_model::syx::{self, Options};
use properties::assert_sound;
use simulator::{Event, Format, Role, Simulator, clumsily, header};

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: u32) -> u32 {
        u32::try_from(self.next() % u64::from(count)).expect("below 32 bits")
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[usize::try_from(self.below(u32::try_from(of.len()).expect("a few"))).expect("a place")]
    }

    fn byte(&mut self, count: u32) -> u8 {
        u8::try_from(self.below(count)).expect("a byte")
    }

    /// From one number to another.
    fn within(&mut self, least: f64, most: f64) -> f64 {
        f64::from(self.below(1 << 20)) / 1_048_575.0 * (most - least) + least
    }

    /// A number of a range or beyond it, or one that is none.
    fn number(&mut self, least: f64, most: f64) -> f64 {
        match self.below(40) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => -1.0e300,
            3 => 1.0e18,
            4 | 5 => self.within(3.0 * least - 2.0 * most, 3.0 * most - 2.0 * least),
            _ => self.within(least, most),
        }
    }
}

/// The system-exclusive messages of the seeds of the reader's fuzzing.
fn dumps() -> Vec<Vec<u8>> {
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    let names = [
        "voice.syx",
        "bank.syx",
        "supplement.syx",
        "keys.syx",
        "messages.syx",
        "performance.syx",
        "performances.syx",
        "dx7ii.syx",
        "tx802.syx",
    ];
    names
        .iter()
        .flat_map(|name| {
            let bytes = std::fs::read(seeds.join(name)).expect("a seed");
            syx::read(&bytes, Options::default())
                .map(|message| bytes[message.offset..message.offset + message.length].to_vec())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The first two words of a packet of MIDI 2.0's drawn at random: most often of a message of a
/// key's own, or of a channel, on a few channels of two groups, or any.
fn packet(random: &mut Random) -> [u32; 4] {
    let kind = random.pick(&[0x40, 0x40, 0x40, 0x40, 0x41, 0x20, 0x30, 0x30]);
    let key = random.pick(&[36, 48, 60, 64, 67, 72, 127, 200]);
    let [status, last] = match random.below(8) {
        0 => [random.byte(256), random.byte(256)],
        1 | 2 => [0x90, random.pick(&[0, 3])],
        3 => [0x80, 0],
        4 => [random.pick(&[0x60, 0xa0]), 0],
        5 => [0xf0, random.byte(4)],
        _ => [0x00, random.pick(&[1, 2, 3, 7, 11, 74, 77])],
    };
    let head = u32::from_be_bytes([kind, status | random.pick(&[0, 1]), key, last]);
    [
        head,
        random.pick(&[0, u32::MAX, 0x8000_0000, 0x6200_0000, 0x7f80_1234]),
        0,
        0,
    ]
}

/// An event drawn at random, at a sample.
fn drawn(random: &mut Random, time: u32, dumps: &[Vec<u8>]) -> Event {
    let id = random.pick(&[-1, 0, 1, 2, 3, 4, 5, i32::MAX, i32::MIN]);
    let place = [
        random.pick(&[0, 0, 0, 1, 2, -1, 15, 16]),
        random.pick(&[36, 48, 60, 64, 67, 72, -1, 127, 128]),
    ];
    let parameter = || Parameter::at(0, 2).expect("a parameter");
    match random.below(28) {
        24.. => Event::packet(time, packet(random)),
        0..=5 => Event::note(abi::EVENT_NOTE_ON, time, id, place, random.number(0.0, 1.0)),
        6..=8 => Event::note(abi::EVENT_NOTE_OFF, time, id, place, 0.0),
        9 => Event::note(abi::EVENT_NOTE_CHOKE, time, id, place, 0.0),
        10..=12 => {
            let expression = random.pick(&[0, 1, 2, 3, 4, 5, 6, 7]);
            Event::expression(time, expression, id, random.number(0.0, 2.0))
        }
        13..=16 => {
            let count = u32::try_from(Parameter::count(2)).expect("a few hundred");
            let at = usize::try_from(random.below(count)).expect("a place");
            let parameter = Parameter::at(at, 2).unwrap_or_else(parameter);
            let (least, most) = parameter.range();
            let id = match random.below(12) {
                0 => random.below(u32::MAX),
                _ => parameter.id().bits(),
            };
            if random.below(3) == 0 {
                let notes = random.pick(&[-1, -1, 1, 2, 3]);
                Event::modulation(time, id, notes, random.number(least - most, most - least) / 4.0)
            } else {
                Event::value(time, id, random.number(least, most))
            }
        }
        17..=20 => Event::midi(time, [0x80 | random.byte(128), random.byte(128), random.byte(128)]),
        21 | 22 => {
            let at = usize::try_from(random.below(u32::try_from(dumps.len()).expect("a few"))).expect("a place");
            let mut bytes = dumps[at].clone();
            if random.below(3) == 0 {
                let at = usize::try_from(random.below(u32::try_from(bytes.len()).expect("a length"))).expect("a place");
                bytes[at] = random.byte(256);
            }
            Event::sysex(time, &bytes)
        }
        // What says nothing, or lies about its length, or of another's space.
        _ => {
            let kind = random.pick(&[0, 4, 5, 6, 7, 9, 10, 11, 12, 700]);
            let mut other = header::<abi::EventHeader>(kind, time);
            other.space_id = random.pick(&[0, 0, 1, 0xffff]);
            Event::Other(other)
        }
    }
}

/// So many events for a block, in the order of their samples, or in none.
fn events(random: &mut Random, samples: u32, dumps: &[Vec<u8>]) -> Vec<Event> {
    let count = random.pick(&[0, 0, 1, 2, 3, 8, 30]);
    let mut events: Vec<Event> = (0..count)
        .map(|_| {
            let time = random.below(samples.max(1));
            drawn(random, time, dumps)
        })
        .collect();
    if random.below(10) > 0 {
        events.sort_by_key(|event| event.header().time);
    }
    events
}

/// A state of settings drawn among those that a plugin is likely to have, small enough to render
/// at once.
fn configured(random: &mut Random) -> State {
    let mut state = State::new();
    let mut set = |name: &str, value| {
        let number = settings::number_of(name).expect("a setting");
        assert!(state.set_setting(number, value), "{name}");
    };
    set("voice.count", Value::Integer(random.pick(&[1, 2, 6, 16])));
    set("part.count", Value::Integer(random.pick(&[1, 2, 3])));
    set("output.kernel_s", Value::Number(random.pick(&[0.005, 0.002])));
    set("voice.max_panels", Value::Integer(random.pick(&[16, 256])));
    set("output.channels", Value::Choice(random.pick(&[0, 0, 1])));
    set("lfo.scope", Value::Choice(random.pick(&[0, 1])));
    set("expression.notes", Value::Integer(random.pick(&[0, 3, 256])));
    set("midi.mpe_lower", Value::Integer(random.pick(&[0, 0, 7])));
    set("syx.report_bytes", Value::Integer(random.pick(&[0, 300, 262_144])));
    set("syx.accept_bad_checksum", Value::Switch(random.below(2) == 0));
    state.system.program_select = random.pick(&[ProgramSelect::Voice, ProgramSelect::Performance]);
    state.system.receive_block = random.pick(&[Block::FIRST, Block::new(2.0).expect("a block")]);
    state
}

/// Drives a third of the sessions, from one on.
fn sessions(first: u64) {
    let dumps = dumps();
    let count = if cfg!(debug_assertions) { 12 } else { 48 };
    let (mut heard, mut sent) = (0, 0);
    for seed in (first..count).step_by(3) {
        let mut random = Random(0x636c_6170 ^ seed << 32);
        let mut host = Simulator::new();
        let state = state::write(&configured(&mut random));
        assert!(host.load(state.as_bytes(), 4096, usize::MAX));
        let mut saved = vec![state.clone().into_bytes()];
        let mut active = false;
        for step in 0..60 {
            let label = format!("session {seed}, step {step}");
            if !active {
                let rate = random.pick(&[44_100.0, 48_000.0, 96_000.0]);
                assert!(host.activate(rate), "{label}");
                active = true;
                let (current, _) = state::read(&host.save(4096, usize::MAX).expect("a state"), 64).expect("a state");
                let mono = settings::number_of("output.channels")
                    .and_then(|number| current.settings().get(number))
                    .is_some_and(|value| value == Value::Choice(1));
                host.channels = if mono { 1 } else { 2 };
            }
            match random.below(30) {
                0 => {
                    host.deactivate();
                    active = false;
                }
                1 => host.reset(),
                2 => {
                    let given = saved
                        [usize::try_from(random.below(u32::try_from(saved.len()).expect("a few"))).expect("a place")]
                    .clone();
                    assert!(host.load(&given, 4096, usize::MAX), "{label}");
                }
                3 => saved.push(host.save(4096, usize::MAX).expect("a state")),
                4 => {
                    let events = events(&mut random, 1, &dumps);
                    host.flush(&events, Role::Audio);
                }
                5 | 6 => {
                    host.attend();
                }
                7 => {
                    let place = random.below(host.count());
                    let info = host.info(place).expect("a parameter");
                    let value = host.value(info.id).expect("a value");
                    assert!((info.min_value..=info.max_value).contains(&value), "{label}: {value}");
                }
                _ => {
                    let samples = random.pick(&[1, 16, 64, 333, 1024, 2500]);
                    let events = events(&mut random, samples, &dumps);
                    let format = random.pick(&[Format::Wide, Format::Narrow]);
                    let room = random.pick(&[usize::MAX, usize::MAX, 2]);
                    let block = host.render(&events, samples, format, room);
                    assert_sound(&block, &label);
                    heard += u32::from(block.channels[0].iter().any(|x| x.abs() > 1e-3));
                    sent += block.sent.len();
                }
            }
        }
        if active {
            host.deactivate();
        }
    }
    assert!(heard > 20 && sent > 40, "{heard}, {sent}");
}

#[test]
fn drawn_sessions_are_sound() {
    sessions(0);
}

#[test]
fn further_drawn_sessions_are_sound() {
    sessions(1);
}

#[test]
fn more_drawn_sessions_are_sound() {
    sessions(2);
}

/// Whether an event says something that a host means to say: no number far from what it stands
/// for, whose rounding a render could carry far.
fn sensible(event: &Event) -> bool {
    let (value, least, most) = match event {
        Event::Note(event) => (event.velocity, 0.0, 1.0),
        Event::Expression(event) => (event.value, 0.0, 2.0),
        Event::Value(abi::ParamValueEvent {
            param_id, value: given, ..
        })
        | Event::Modulation(abi::ParamModEvent {
            param_id,
            amount: given,
            ..
        }) => {
            let named = (0..Parameter::count(2))
                .filter_map(|at| Parameter::at(at, 2))
                .find(|parameter| parameter.id().bits() == *param_id);
            let Some((least, most)) = named.map(Parameter::range) else {
                return false;
            };
            (*given, if least < least - most { least } else { least - most }, most)
        }
        Event::Midi(_) | Event::Packet(_) | Event::Sysex(..) | Event::Other(_) => (0.0, 0.0, 0.0),
    };
    (least..=most).contains(&value)
}

#[test]
fn a_drawn_session_is_the_same_in_any_blocks() {
    const LENGTH: u32 = 6000;
    let dumps = dumps();
    let (mut heard, mut sent) = (0, 0);
    let sessions = if cfg!(debug_assertions) { 6 } else { 60 };
    for seed in 0..sessions {
        let mut random = Random(0x626c_6f63 ^ seed << 32);
        let mut state = configured(&mut random);
        let stereo = settings::number_of("output.channels").expect("a setting");
        assert!(state.set_setting(stereo, Value::Choice(0)));
        let state = state::write(&state);
        let mut events: Vec<Event> = (0..60)
            .map(|_| {
                let time = random.below(LENGTH);
                drawn(&mut random, time, &dumps)
            })
            .filter(sensible)
            .collect();
        events.sort_by_key(|event| event.header().time);
        // The samples, and each word of the plugin's at its sample of the whole.
        let play = |lengths: &mut dyn FnMut() -> u32| {
            let host = Simulator::new();
            assert!(host.load(state.as_bytes(), 4096, usize::MAX));
            assert!(host.activate(48_000.0));
            let (mut samples, mut words) = (Vec::new(), Vec::new());
            let mut from = 0;
            while from < LENGTH {
                let length = lengths().min(LENGTH - from);
                let within: Vec<Event> = events
                    .iter()
                    .filter(|event| (from..from + length).contains(&event.header().time))
                    .map(|event| event.moved(from))
                    .collect();
                let block = host.render(&within, length, Format::Wide, usize::MAX);
                assert_sound(&block, "a block");
                samples.extend_from_slice(&block.channels[0]);
                words.extend(block.sent.iter().map(|event| {
                    let at = event.header().time;
                    (from + at, event.moved(at))
                }));
                from += length;
            }
            host.deactivate();
            (samples, words)
        };
        let (whole, words) = play(&mut || LENGTH);
        let (cut, others) = play(&mut || random.pick(&[1, 5, 64, 100, 333, 1024]));
        assert_eq!(words, others, "session {seed}");
        for (n, (a, b)) in whole.iter().zip(&cut).enumerate() {
            assert!((a - b).abs() <= 1e-6, "session {seed}, sample {n}: {a} against {b}");
        }
        heard += u64::from(whole.iter().any(|x| x.abs() > 0.01));
        sent += words.len();
    }
    assert!(heard > sessions / 2 && sent > 10, "{heard}, {sent}");
}

#[test]
fn two_threads_drive_one_plugin() {
    let dumps = dumps();
    let sessions = if cfg!(debug_assertions) { 3 } else { 12 };
    for seed in 0..sessions {
        let mut random = Random(0x7477_6f20 ^ seed << 32);
        let host = Simulator::new();
        let mut state = configured(&mut random);
        let number = settings::number_of("output.channels").expect("a setting");
        assert!(state.set_setting(number, Value::Choice(0)));
        assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
        assert!(host.activate(48_000.0));
        std::thread::scope(|scope| {
            let audio = scope.spawn(|| {
                let mut random = Random(seed);
                for block in 0..300 {
                    let events = events(&mut random, 64, &dumps);
                    let block_of = host.block(&events, 64);
                    assert_sound(&block_of, &format!("session {seed}, block {block}"));
                }
            });
            let mut saved = host.save(4096, usize::MAX).expect("a state");
            while !audio.is_finished() {
                match random.below(5) {
                    0 => assert!(host.load(&saved, 4096, usize::MAX)),
                    1 => saved = host.save(4096, usize::MAX).expect("a state"),
                    2 => {
                        let place = random.below(host.count());
                        let info = host.info(place).expect("a parameter");
                        assert!(host.value(info.id).is_some());
                    }
                    _ => {
                        host.attend();
                    }
                }
            }
        });
        host.deactivate();
        assert!(host.save(4096, usize::MAX).is_some());
    }
}

/// The variable by which the canary's process knows itself.
const CANARY: &str = "KEPTONE_CANARY";

/// An allocation inside the plugin's `process` ends the process, by the tests' allocator, or by the
/// sanitizer of real-time contexts where they are built for it, so that the silence of the
/// sessions says that there is none.
#[test]
fn an_allocation_on_the_audio_thread_ends_the_test() {
    if std::env::var_os(CANARY).is_some() {
        let host = Simulator::new();
        assert!(host.activate(48_000.0));
        clumsily(|| host.block(&[], 64));
        return;
    }
    let own = std::env::current_exe().expect("a test");
    let ran = Command::new(own)
        .args([
            "--exact",
            "an_allocation_on_the_audio_thread_ends_the_test",
            "--nocapture",
        ])
        .env(CANARY, "1")
        .output()
        .expect("the canary runs");
    assert!(!ran.status.success(), "the canary went unseen");
    let said = String::from_utf8_lossy(&ran.stderr);
    let report = if cfg!(keptone_rtsan) {
        "RealtimeSanitizer: unsafe-library-call"
    } else {
        "the audio thread allocates"
    };
    assert!(said.contains(report), "{said}");
}

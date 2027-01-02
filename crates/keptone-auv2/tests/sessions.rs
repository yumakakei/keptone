// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whole sessions through an Audio Unit's binary interface (docs/DESIGN.md §9.2), drawn at random:
//! renders of any length, before which the host says whatever it may say, and what none should, in
//! settings drawn too, between which it saves and loads the instance and asks it for values, on one
//! thread and on several at once. Every sample is finite, and no function that a host may call on the
//! thread that renders ever calls the allocator, which ends the test where it does: that it would a
//! canary shows. What a session gives does not hang on the renders into which it is cut.

#[path = "../../keptone-clap/tests/drawn/mod.rs"]
mod drawn;
mod properties;
mod simulator;

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::collections::BTreeSet;
use std::process::Command;

use drawn::{Random, compared, configured, dumps, voices};
use keptone_auv2::abi::{AudioUnitParameterEvent, OsStatus, error};
use keptone_host::io::narrowed;
use keptone_host::parameters::Parameter;
use keptone_model::id::{Area, ParameterId};
use keptone_model::settings::{self, Value};
use keptone_model::state;
use properties::assert_sound;
use properties::bytes::channels;
use simulator::{Host, clumsily, line, step};

/// A parameter drawn at random of two parts, most often, or an identifier of any.
fn parameter(random: &mut Random) -> (u32, (f64, f64)) {
    if random.below(20) == 0 {
        return (random.below(u32::MAX), (0.0, 1.0));
    }
    let count = u32::try_from(Parameter::count(2)).expect("a few hundred");
    let place = usize::try_from(random.below(count)).expect("a place");
    let parameter = Parameter::at(place, 2).expect("a parameter");
    (parameter.id().bits(), parameter.range())
}

/// A number of 32 bits of a range, or beyond it, or one that is none.
#[expect(clippy::cast_possible_truncation, reason = "the nearest of 32 bits")]
#[expect(clippy::as_conversions, reason = "no other conversion rounds a binary64 to 32 bits")]
fn small(random: &mut Random, (least, most): (f64, f64)) -> f32 {
    random.number(least, most) as f32
}

/// A number of 32 bits of a range.
fn within(random: &mut Random, (least, most): (f64, f64)) -> f32 {
    narrowed(random.within(least, most))
}

/// One of several.
fn one<'a, T>(random: &mut Random, of: &'a [T]) -> &'a T {
    let place = random.below(u32::try_from(of.len()).expect("a few"));
    &of[usize::try_from(place).expect("a place")]
}

/// A short message of MIDI's drawn at random, most often one that says something.
fn message(random: &mut Random) -> [u8; 3] {
    let channel = random.pick(&[0, 0, 0, 1, 2, 15]);
    let key = random.pick(&[36, 48, 60, 64, 67, 72]);
    let controller = random.pick(&[
        0, 1, 2, 4, 5, 6, 7, 11, 32, 38, 64, 65, 74, 98, 99, 100, 101, 120, 121, 123, 126, 127,
    ]);
    match random.below(12) {
        0..=3 => [0x90 | channel, key, random.byte(128)],
        4 | 5 => [0x80 | channel, key, random.byte(128)],
        6..=8 => [0xb0 | channel, controller, random.byte(128)],
        9 => [0xe0 | channel, random.byte(128), random.byte(128)],
        10 => [
            random.pick(&[0xa0, 0xc0, 0xd0]) | channel,
            random.byte(128),
            random.byte(128),
        ],
        _ => [random.byte(256), random.byte(256), random.byte(256)],
    }
}

/// Has the host say something to the next render, at one of so many frames or just after them, and gives
/// how that went where it went wrong for want of room or of an instance that is ready.
fn say(random: &mut Random, host: &Host, frames: u32, dumps: &[Vec<u8>]) -> Result<(), OsStatus> {
    let at = random.below(frames + 2);
    let said = match random.below(14) {
        0..=4 => host.midi(message(random), at),
        5 => {
            let [status, one, two] = message(random).map(u32::from);
            let words = match random.below(3) {
                0 => vec![0x2000_0000 | status << 16 | one << 8 | two],
                1 => vec![0x4000_0000 | status << 16 | one << 8, random.below(u32::MAX)],
                _ => (0..random.below(9)).map(|_| random.below(u32::MAX)).collect(),
            };
            host.packets(&[(u64::from(random.below(40)), words)], at)
        }
        6 => {
            let mut bytes = one(random, dumps).clone();
            if random.below(4) == 0 {
                let place = random.below(u32::try_from(bytes.len()).expect("a length"));
                bytes[usize::try_from(place).expect("a place")] = random.byte(256);
            }
            host.sysex(&bytes)
        }
        // A request for a voice, or for a memory of them.
        7 => host.sysex(&[0xf0, 0x43, 0x20, random.pick(&[0, 9]), 0xf7]),
        8 | 9 => {
            let (id, range) = parameter(random);
            host.move_at(id, small(random, range), at)
        }
        10 | 11 => {
            let events: Vec<AudioUnitParameterEvent> = (0..random.below(4))
                .map(|_| {
                    let (id, range) = parameter(random);
                    let from = i32::try_from(random.below(2 * frames + 9)).expect("a frame");
                    let from = from - i32::try_from(frames).expect("a short render");
                    let over = random.pick(&[0, 1, 64, 1000, u32::MAX]);
                    let ends = [small(random, range), small(random, range)];
                    if random.below(3) == 0 {
                        step(id, at, ends[0])
                    } else {
                        line(id, from, over, ends)
                    }
                })
                .collect();
            host.schedule(&events)
        }
        12 => {
            let pitch = small(random, (30.0, 90.0));
            let velocity = small(random, (0.0, 127.0));
            host.start(random.pick(&[0, 0, 1, 15, 300]), pitch, velocity, at)
                .map(|_| ())
        }
        _ => host.stop(random.pick(&[0, 0, 1, 300]), random.below(20), at),
    };
    match said {
        // What says nothing that there is.
        Err(error::PARAMETER | error::INVALID_PARAMETER | error::INVALID_ELEMENT) => Ok(()),
        said => said,
    }
}

/// Drives a third of the sessions, from one on.
fn sessions(first: u64) {
    let dumps = dumps();
    let count = if cfg!(debug_assertions) { 12 } else { 48 };
    let (mut heard, mut sent, mut told) = (0, 0, 0);
    for seed in (first..count).step_by(3) {
        let mut random = Random(0x6175_7632 ^ seed << 32);
        let host = Host::new();
        let given = state::write(&configured(&mut random));
        host.take(&given);
        let mut saved = vec![given.into_bytes()];
        let mut active = false;
        for step in 0..60 {
            let label = format!("session {seed}, step {step}");
            if !active {
                host.wide.set(random.below(2) == 0);
                assert_eq!(
                    host.activate(random.pick(&[44_100.0, 48_000.0, 96_000.0])),
                    Ok(()),
                    "{label}"
                );
                active = true;
                let (current, _) = state::read(&host.save(), 64).expect("a state");
                assert_eq!(host.channels.get(), usize::from(channels(&current)), "{label}");
            }
            match random.below(30) {
                0 => {
                    host.uninitialize();
                    active = false;
                }
                1 => assert_eq!(host.reset(), Ok(()), "{label}"),
                2 => assert_eq!(host.load(one(&mut random, &saved), "A preset"), Ok(()), "{label}"),
                3 => saved.push(host.save()),
                4 => assert_eq!(host.notify(random.below(3) == 0), Ok(()), "{label}"),
                5 | 6 => {
                    let ids = host.parameters();
                    let id = *one(&mut random, &ids);
                    let (info, _) = host.parameter(id).expect("a parameter");
                    let value = host.value(id).expect("a value");
                    assert!((info.min_value..=info.max_value).contains(&value), "{label}: {value}");
                }
                _ => {
                    let frames = random.pick(&[0, 1, 16, 64, 333, 1024, 2500]);
                    for _ in 0..random.pick(&[0, 0, 1, 2, 3, 8, 30]) {
                        assert_eq!(say(&mut random, &host, frames, &dumps), Ok(()), "{label}");
                    }
                    host.room.set(random.below(3) > 0);
                    let block = host.block(frames);
                    assert_sound(&block, &label);
                    heard += u32::from(block.channels[0].iter().any(|x| x.abs() > 1e-3));
                    (sent, told) = (sent + block.sent.len(), told + block.told.len());
                    if random.below(3) > 0 {
                        host.attend();
                    }
                }
            }
        }
        if active {
            host.uninitialize();
        }
    }
    assert!(heard > 20 && sent > 2 && told > 40, "{heard}, {sent}, {told}");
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

/// What a host says at a frame of a session.
#[derive(Debug, Clone)]
enum Said {
    Midi([u8; 3]),
    Packet(Vec<u32>),
    Value(u32, f32),
    Start(f32, f32),
    Stop(u32),
}

/// The packets of MIDI 2.0's in which a system-exclusive message comes, which may come at any frame.
fn packets(message: &[u8]) -> Vec<u32> {
    let bytes = &message[1..message.len() - 1];
    let count = bytes.len().div_ceil(6);
    let packet = |(n, chunk): (usize, &[u8])| {
        let role = match (n == 0, n + 1 == count) {
            (true, true) => 0,
            (true, false) => 1,
            (false, false) => 2,
            (false, true) => 3,
        };
        let mut packet = [0; 8];
        packet[0] = 0x30;
        packet[1] = role << 4 | u8::try_from(chunk.len()).expect("a few bytes");
        packet[2..2 + chunk.len()].copy_from_slice(chunk);
        [0, 4].map(|from| u32::from_be_bytes(core::array::from_fn(|at| packet[from + at])))
    };
    bytes.chunks(6).enumerate().flat_map(packet).collect()
}

/// Something that a host means to say.
fn sensible(random: &mut Random, dumps: &[Vec<u8>], values: bool) -> Said {
    let key = random.pick(&[36, 48, 55, 60, 64, 67, 72]);
    match random.below(12) {
        0..=3 => Said::Midi([0x90, key, 1 + random.byte(127)]),
        4 | 5 => Said::Midi([0x80, key, 0]),
        6 => Said::Midi([
            0xb0 | random.pick(&[0, 0, 1]),
            random.pick(&[1, 2, 4, 7, 11]),
            random.byte(128),
        ]),
        7 => Said::Midi([0xe0, random.byte(128), random.byte(128)]),
        8 => Said::Start(within(random, (40.0, 80.0)), 100.0),
        9 => Said::Stop(1 + random.below(3)),
        10 if !dumps.is_empty() => Said::Packet(packets(one(random, dumps))),
        _ if values => {
            let count = u32::try_from(Parameter::count(2)).expect("a few hundred");
            let place = usize::try_from(random.below(count)).expect("a place");
            let parameter = Parameter::at(place, 2).expect("a parameter");
            Said::Value(parameter.id().bits(), within(random, parameter.range()))
        }
        _ => Said::Midi([0xb0, 64, random.pick(&[0, 127])]),
    }
}

/// A line of a parameter's in a session: where it starts, over how many frames it goes, and its ends.
type Line = (u32, i32, u32, [f32; 2]);

/// Lines of numbers that no message moves, one after another for each, as a host's automation has them.
fn lines(random: &mut Random, host: &Host, frames: i32) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for _ in 0..random.below(8) {
        let count = u32::try_from(Parameter::count(2)).expect("a few hundred");
        let place = usize::try_from(random.below(count)).expect("a place");
        let parameter = Parameter::at(place, 2).expect("a parameter");
        let id = parameter.id().bits();
        let moved = matches!(parameter, Parameter::Part(_, of) if of.area() == Area::Controller);
        let known = lines.iter().any(|&(other, ..)| other == id);
        // There may be a part alone.
        let Some(mut value) = host
            .value(id)
            .ok()
            .filter(|_| parameter.is_number() && !moved && !known)
        else {
            continue;
        };
        let mut at = 0;
        while at < frames {
            at += i32::try_from(random.below(1500)).expect("a few frames");
            let over = 1 + random.below(2500);
            let to = within(random, parameter.range());
            lines.push((id, at, over, [value, to]));
            at += i32::try_from(over).expect("a few frames");
            value = to;
        }
    }
    lines
}

/// The parameters of which renders have told themselves, but for those of which they need not: one that the host has set as
/// well, as a message's value that the host's own follows in the same render is none, and where a dump has come all but the
/// controllers, since the main thread tells of what it has moved.
fn told_by_itself(told: &[u32], said: &[(u32, Said)]) -> BTreeSet<u32> {
    let is_set = |id: u32| {
        said.iter()
            .any(|(_, said)| matches!(said, Said::Value(other, _) if *other == id))
    };
    let has_dumps = said.iter().any(|(_, said)| matches!(said, Said::Packet(_)));
    let is_moved_by_dumps = |id: u32| ParameterId::from_bits(id).is_none_or(|id| id.area() != Area::Controller);
    let own = told.iter().copied();
    own.filter(|&id| !(is_set(id) || has_dumps && is_moved_by_dumps(id)))
        .collect()
}

#[test]
fn a_drawn_session_is_the_same_in_any_renders() {
    const LENGTH: u32 = 7000;
    let (dumps, voices) = (dumps(), voices());
    let (mut heard, mut told) = (0, 0);
    let sessions = if cfg!(debug_assertions) { 12 } else { 60 };
    for seed in 0..sessions {
        let mut random = Random(0x626c_6f63 ^ seed << 32);
        let state = compared(&mut random);
        // The instruments' messages move the numbers that a host's lines would move as well, in whose
        // stead the next render then puts its own.
        let messages = seed % 2 == 0;
        let ready = || {
            let host = Host::new();
            host.take(&state::write(&state));
            host.wide.set(true);
            assert_eq!(host.activate(48_000.0), Ok(()));
            assert_eq!(host.prepare(48_000.0, 4096), Ok(()));
            host
        };
        // Two halves, and what these are cut into.
        let halves = [LENGTH / 2, LENGTH - LENGTH / 2];
        let (mut lengths, mut done) = (Vec::new(), 0);
        while done < LENGTH {
            let end = if done < halves[0] { halves[0] } else { LENGTH };
            lengths.push(random.pick(&[1, 5, 64, 100, 333, 1024]).min(end - done));
            done += lengths[lengths.len() - 1];
        }
        let lines = if messages {
            Vec::new()
        } else {
            lines(&mut random, &ready(), i32::try_from(LENGTH).expect("a short session"))
        };
        // A performance gives the parts other channels.
        let dumps = if messages {
            one(&mut random, &[&dumps, &voices]).as_slice()
        } else {
            &[]
        };
        let mut said: Vec<(u32, Said)> = (0..60)
            .map(|_| (random.below(LENGTH), sensible(&mut random, dumps, messages)))
            .collect();
        said.sort_by_key(|&(at, _)| at);
        let play = |lengths: &[u32]| {
            let host = ready();
            let (mut samples, mut values, mut from) = (Vec::new(), Vec::new(), 0);
            for &length in lengths {
                let until = LENGTH.min(from + length);
                let frame = |at: u32| i32::try_from(at).expect("a frame");
                let through = |&&(_, at, over, _): &&Line| at < frame(until) && at + frame(over) > frame(from);
                let events: Vec<AudioUnitParameterEvent> = lines
                    .iter()
                    .filter(through)
                    .map(|&(id, at, over, ends)| line(id, at - frame(from), over, ends))
                    .collect();
                assert_eq!(host.schedule(&events), Ok(()));
                for (at, said) in said.iter().filter(|(at, _)| (from..until).contains(at)) {
                    let at = at - from;
                    let went = match said {
                        Said::Midi(bytes) => host.midi(*bytes, at),
                        Said::Packet(words) => host.packets(&[(0, words.clone())], at),
                        Said::Value(id, value) => match host.move_at(*id, *value, at) {
                            Err(error::INVALID_PARAMETER) => Ok(()),
                            went => went,
                        },
                        Said::Start(pitch, velocity) => host.start(0, *pitch, *velocity, at).map(|_| ()),
                        Said::Stop(id) => host.stop(0, *id, at),
                    };
                    assert_eq!(went, Ok(()));
                }
                let block = host.block(until - from);
                assert_sound(&block, "a render");
                samples.extend_from_slice(&block.channels[0]);
                values.extend(block.told);
                from = until;
            }
            let ids = host.parameters();
            let shown: Vec<f32> = ids.iter().map(|&id| host.value(id).expect("a value")).collect();
            host.uninitialize();
            (samples, values, shown)
        };
        let (whole, cut) = (play(&halves), play(&lengths));
        // One render tells of what a message moves where it ends at another value, and so do the renders into
        // which it is cut.
        let told_of = |told| told_by_itself(told, &said);
        assert!(told_of(&whole.1).is_subset(&told_of(&cut.1)), "session {seed}");
        // The values to which they come, those on their way along a line by its law.
        assert_eq!(whole.2.len(), cut.2.len(), "session {seed}");
        let near = |(a, b): (&f32, &f32)| (a - b).abs() <= 2.0 * f32::EPSILON * a.abs();
        assert!(whole.2.iter().zip(&cut.2).all(near), "session {seed}");
        for (n, (a, b)) in whole.0.iter().zip(&cut.0).enumerate() {
            // The roundings of some thousand samples come to 10⁻¹³.
            assert!((a - b).abs() <= 1e-10, "session {seed}, sample {n}: {a} against {b}");
        }
        heard += u64::from(whole.0.iter().any(|x| x.abs() > 0.01));
        told += whole.1.len();
    }
    assert!(heard > sessions / 2 && told > 0, "{heard}, {told}");
}

/// Whether a word went where it was to, or found no room: of two threads one may leave none.
fn is_said(went: Result<(), OsStatus>) -> bool {
    matches!(went, Ok(()) | Err(error::CANNOT_DO_IN_CURRENT_CONTEXT))
}

/// A word that is given as this goes, by whichever way that is.
struct Ends<'a>(&'a AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn threads_drive_one_plugin() {
    // One renders, one says what it may from any thread, and the main one saves, loads and asks.
    let dumps = dumps();
    let sessions = if cfg!(debug_assertions) { 3 } else { 12 };
    for seed in 0..sessions {
        let mut random = Random(0x7477_6f20 ^ seed << 32);
        let host = Host::new();
        let mut state = configured(&mut random);
        let stereo = settings::number_of("output.channels").expect("a setting");
        assert!(state.set_setting(stereo, Value::Choice(0)));
        host.take(&state::write(&state));
        assert_eq!(host.activate(48_000.0), Ok(()));
        let (over, blocks) = (AtomicBool::new(false), AtomicU32::new(0));
        std::thread::scope(|scope| {
            let (host, dumps, blocks) = (&host, &dumps, &blocks);
            let renders = scope.spawn(move || {
                let mut random = Random(seed);
                for block in 0..300 {
                    for _ in 0..random.below(4) {
                        assert!(is_said(say(&mut random, host, 64, dumps)));
                    }
                    assert_sound(&host.block(64), &format!("session {seed}, block {block}"));
                    blocks.fetch_add(1, Ordering::Relaxed);
                }
            });
            // The third ends once this one does, however it ends.
            let (over, ends) = (&over, Ends(&over));
            scope.spawn(move || {
                let mut random = Random(!seed);
                while !over.load(Ordering::Relaxed) {
                    // So many words while a block is rendered, and now and then more than there is room for.
                    let block = blocks.load(Ordering::Relaxed);
                    let most = if random.below(100) == 0 { 10_000 } else { 30 };
                    for _ in 0..random.below(most) {
                        assert!(is_said(say(&mut random, host, 64, dumps)));
                    }
                    while blocks.load(Ordering::Relaxed) == block && !over.load(Ordering::Relaxed) {
                        std::thread::yield_now();
                    }
                }
            });
            let mut saved = host.save();
            while !renders.is_finished() {
                match random.below(6) {
                    0 => assert_eq!(host.load(&saved, "A preset"), Ok(())),
                    1 => saved = host.save(),
                    2 => {
                        let ids = host.parameters();
                        let id = *one(&mut random, &ids);
                        assert!(host.value(id).is_ok());
                    }
                    3 => assert_eq!(host.notify(random.below(2) == 0), Ok(())),
                    // One for a block at the most, as the render has to do each of them.
                    4 => {
                        let block = blocks.load(Ordering::Relaxed);
                        assert!(is_said(host.reset()));
                        while blocks.load(Ordering::Relaxed) == block && !renders.is_finished() {
                            std::thread::yield_now();
                        }
                    }
                    _ => host.attend(),
                }
            }
            drop(ends);
        });
        // What it says that the values are is what they are, once nothing waits any longer. Where there is no
        // room for this word either, the render does the same.
        assert!(is_said(host.reset()));
        host.block(64);
        host.attend();
        let (state, _) = state::read(&host.save(), 64).expect("a state");
        for id in host.parameters() {
            let parameter = ParameterId::from_bits(id).and_then(|id| Parameter::of(id, 3));
            if let Some(parameter @ Parameter::Part(part, of)) = parameter {
                let value = state.parts()[usize::from(part)].value(of).expect("a value");
                assert_eq!(
                    host.value(id),
                    Ok(parameter.narrowed(value)),
                    "session {seed}: {parameter:?}"
                );
            }
        }
        host.uninitialize();
    }
}

/// The variable by which the canary's process knows itself.
const CANARY: &str = "KEPTONE_CANARY";

/// An allocation inside the plugin's `render` ends the process, by the tests' allocator, or by the
/// sanitizer of real-time contexts where they are built for it, so that the silence of the sessions
/// says that there is none.
#[test]
fn an_allocation_on_the_audio_thread_ends_the_test() {
    if std::env::var_os(CANARY).is_some() {
        let host = Host::new();
        assert_eq!(host.activate(48_000.0), Ok(()));
        assert_eq!(host.notify(true), Ok(()));
        clumsily(|| host.block(64));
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

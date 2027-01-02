// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whole sessions through VST3's binary interface (docs/DESIGN.md §9.2), drawn at random: blocks of
//! any length with curves of every parameter and events of every kind, those that no host should send
//! among them, in settings drawn too, between which the main thread saves and loads states, tells the
//! controller what the processor changed and what the user moved, and asks it for values, on one
//! thread and on two at once. Every sample is finite, and the audio thread never calls the
//! allocator, which ends the test where it does: that it would a canary shows. What a session gives
//! does not hang on the blocks in which it is rendered.

#[path = "../../keptone-clap/tests/drawn/mod.rs"]
mod drawn;
mod properties;
mod simulator;

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::mpsc;

use drawn::{Random, compared, configured, dumps, voices};
use keptone_host::parameters::Parameter;
use keptone_model::id::Kind;
use keptone_model::settings::{self, Value};
use keptone_model::state;
use keptone_vst3::abi;
use properties::assert_sound;
use properties::bytes::channels;
use simulator::{Curve, Event, Format, Host, Terms, clumsily, curve};

/// The area of the identifiers of what is MIDI's, and that by which the plugin asks for the main thread.
const MIDI: u32 = 7 << 28;
const ATTENTION: u32 = MIDI | 16 << 12;

/// That of the positions of the parts' controllers, which MIDI's move.
const POSITIONS: u32 = 6;

/// The first channel's controllers whose positions go from one to another by way of those between them,
/// its pressure and its bend.
const GLIDING: [u32; 7] = [1, 2, 4, 7, 11, 0x80, 0x81];

/// A parameter's identifier drawn at random: most often one of the parts', or one of MIDI's.
fn parameter(random: &mut Random) -> u32 {
    match random.below(12) {
        0 => random.below(u32::MAX),
        1..=4 => {
            let steps = [
                0, 6, 32, 38, 64, 65, 74, 98, 99, 100, 101, 120, 121, 123, 126, 127, 0x82, 0x100, 0x106,
            ];
            let number = if random.below(2) == 0 {
                random.pick(&GLIDING)
            } else {
                random.pick(&steps)
            };
            MIDI | random.pick(&[0, 0, 0, 1, 2, 15]) << 12 | number
        }
        _ => {
            let count = u32::try_from(Parameter::count(2)).expect("a few hundred");
            let place = usize::try_from(random.below(count)).expect("a place");
            Parameter::at(place, 2).expect("a parameter").id().bits()
        }
    }
}

/// A sample of a block of so many.
fn within(random: &mut Random, samples: i32) -> i32 {
    let count = u32::try_from(samples.max(1)).expect("a length");
    i32::try_from(random.below(count)).expect("a sample")
}

/// Curves for a block, whose points are in their order most often.
fn curves(random: &mut Random, samples: i32) -> Vec<Curve> {
    let count = random.pick(&[0, 0, 1, 2, 5, 20]);
    (0..count)
        .map(|_| {
            let id = parameter(random);
            let count = random.pick(&[1, 1, 2, 3, 10]);
            let mut points: Vec<(i32, f64)> = (0..count)
                .map(|_| (within(random, samples), random.number(0.0, 1.0)))
                .collect();
            if random.below(10) > 0 {
                points.sort_by_key(|&(at, _)| at);
            }
            Curve { id, points }
        })
        .collect()
}

/// A number of 32 bits of a range, or one that is none.
#[expect(clippy::cast_possible_truncation, reason = "the nearest of 32 bits")]
#[expect(clippy::as_conversions, reason = "no other conversion rounds a binary64 to 32 bits")]
fn small(random: &mut Random, least: f64, most: f64) -> f32 {
    random.number(least, most) as f32
}

/// An event drawn at random, at a sample.
fn drawn(random: &mut Random, sample: i32, dumps: &[Vec<u8>]) -> Event {
    let id = random.pick(&[-1, 0, 1, 2, 3, 4, 5, i32::MAX, i32::MIN]);
    let place = [
        random.pick(&[0, 0, 0, 1, 2, -1, 15, 16]),
        random.pick(&[36, 48, 60, 64, 67, 72, -1, 127, 128]),
    ];
    match random.below(20) {
        0..=5 => Event::tuned(
            sample,
            id,
            place,
            small(random, 0.0, 1.0),
            random.pick(&[0.0, 0.0, 50.0, -1200.0]),
        ),
        6..=8 => Event::off(sample, id, place),
        9 | 10 => Event::pressure(sample, id, place, small(random, 0.0, 1.0)),
        11..=14 => {
            let expression = random.pick(&[0, 1, 2, 3, 4, 5, 6, 100_000, 100_001, 202_001, 202_002, 202_003]);
            Event::expression(sample, expression, id, random.number(0.0, 1.0))
        }
        // A request for a voice, or for a memory of them.
        15 => Event::sysex(sample, &[0xf0, 0x43, 0x20, random.pick(&[0, 9]), 0xf7]),
        16 | 17 => {
            let mut bytes = one(random, dumps).clone();
            match random.below(4) {
                0 => {
                    let at = random.below(u32::try_from(bytes.len()).expect("a length"));
                    bytes[usize::try_from(at).expect("a place")] = random.byte(256);
                }
                // Without its ends, as some hosts have it.
                1 => bytes = bytes[1..bytes.len() - 1].to_vec(),
                _ => {}
            }
            Event::sysex(sample, &bytes)
        }
        // What says nothing to Keptone, or is for another bus.
        _ => {
            let mut other = Event::on(sample, id, place, 1.0);
            (other.raw.kind, other.raw.bus_index) = random.pick(&[(0, 1), (0, -1), (5, 0), (6, 0), (700, 0)]);
            other
        }
    }
}

/// So many events for a block, in the order of their samples, or in none.
fn events(random: &mut Random, samples: i32, dumps: &[Vec<u8>]) -> Vec<Event> {
    let count = random.pick(&[0, 0, 1, 2, 3, 8, 30]);
    let mut events: Vec<Event> = (0..count)
        .map(|_| {
            let sample = within(random, samples);
            drawn(random, sample, dumps)
        })
        .collect();
    if random.below(10) > 0 {
        events.sort_by_key(|event| event.raw.sample_offset);
    }
    events
}

/// One of several.
fn one<'a, T>(random: &mut Random, of: &'a [T]) -> &'a T {
    let place = random.below(u32::try_from(of.len()).expect("a few"));
    &of[usize::try_from(place).expect("a place")]
}

/// Drives a third of the sessions, from one on.
fn sessions(first: u64) {
    let dumps = dumps();
    let count = if cfg!(debug_assertions) { 12 } else { 48 };
    let (mut heard, mut sent, mut told) = (0, 0, 0);
    for seed in (first..count).step_by(3) {
        let mut random = Random(0x7673_7433 ^ seed << 32);
        let mut host = Host::new();
        if random.below(2) == 0 {
            host.time.set(Some(1 << 20));
        }
        let given = state::write(&configured(&mut random));
        host.take(&given);
        let mut saved = vec![given.into_bytes()];
        let mut active = false;
        for step in 0..60 {
            let label = format!("session {seed}, step {step}");
            if !active {
                assert!(host.activate(random.pick(&[44_100.0, 48_000.0, 96_000.0])), "{label}");
                active = true;
                let (current, _) = state::read(&host.save(4096, usize::MAX).expect("a state"), 64).expect("a state");
                host.channels = usize::from(channels(&current));
            }
            match random.below(30) {
                0 => {
                    host.deactivate();
                    active = false;
                }
                1 => host.reset(),
                2 => assert!(
                    host.load(one(&mut random, &saved), 4096, usize::MAX, abi::OK),
                    "{label}"
                ),
                3 => saved.push(host.save(4096, usize::MAX).expect("a state")),
                4 => host.sleep(i64::from(random.below(100_000))),
                5 | 6 => {
                    host.show(parameter(&mut random), random.within(0.0, 1.0));
                }
                7 => {
                    let place = random.below(u32::try_from(host.count()).expect("a count"));
                    let info = host.info(i32::try_from(place).expect("a place")).expect("a parameter");
                    let value = host.value(info.id);
                    assert!((0.0..=1.0).contains(&value), "{label}: {value}");
                }
                _ => {
                    let samples = random.pick(&[0, 1, 16, 64, 333, 1024, 2500]);
                    let (curves, events) = (curves(&mut random, samples), events(&mut random, samples, &dumps));
                    let terms = Terms {
                        format: random.pick(&[Format::Wide, Format::Narrow]),
                        room: random.pick(&[Some(usize::MAX), Some(usize::MAX), Some(2), None]),
                    };
                    let block = host.render(&curves, &events, samples, terms);
                    assert_sound(&block, &label);
                    heard += u32::from(block.channels[0].iter().any(|x| x.abs() > 1e-3));
                    (sent, told) = (sent + block.sent.len(), told + block.changes.len());
                    if random.below(3) > 0 {
                        host.attend(&block);
                    }
                }
            }
        }
        if active {
            host.deactivate();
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

/// A parameter's curve over a session of so many samples, from where it is: it rests, first of all, or
/// moves over more than a thousand samples, or jumps over one.
fn path(random: &mut Random, id: u32, from: f64, samples: i64) -> (u32, Vec<(i64, f64)>) {
    let (mut at, mut value) = (-1, from);
    let mut points = vec![(at, value)];
    while at < samples {
        let first = at < 0;
        at += 1100 + i64::from(random.below(1500));
        if !first && random.below(3) > 0 {
            value = random.within(0.0, 1.0);
        }
        points.push((at, value));
        let other = random.within(0.0, 1.0);
        if (other - value).abs() > 0.1 && random.below(2) == 0 {
            (at, value) = (at + 1, other);
            points.push((at, value));
        }
    }
    (id, points)
}

/// The value at a sample of the straight lines from each point to the next.
fn along(points: &[(i64, f64)], sample: i64) -> f64 {
    let after = points.iter().position(|&(at, _)| at >= sample).expect("a longer curve");
    let ((from, low), (to, high)) = (points[after - 1], points[after]);
    let [part, whole] = [sample - from, to - from].map(|over| f64::from(i32::try_from(over).expect("a short line")));
    (part / whole).mul_add(high - low, low)
}

/// The curve as a host gives it with a block of so many samples from one on: its points there, and the
/// value at the block's last sample.
fn part((id, points): &(u32, Vec<(i64, f64)>), from: i64, samples: i64) -> Curve {
    let last = from + samples - 1;
    let mut given: Vec<(i64, f64)> = points
        .iter()
        .copied()
        .filter(|(at, _)| (from..last).contains(at))
        .collect();
    given.push((last, along(points, last)));
    let given = given
        .into_iter()
        .map(|(at, value)| (i32::try_from(at - from).expect("a short block"), value));
    Curve {
        id: *id,
        points: given.collect(),
    }
}

/// A controller of MIDI's that goes from one position to another by way of those between.
fn moving(random: &mut Random) -> u32 {
    MIDI | random.pick(&[0, 0, 1]) << 12 | random.pick(&GLIDING)
}

/// The points of a host that gives one for each message of a controller's and says nothing of what was before it,
/// by their samples in a session of blocks of these lengths: what they are is the same in any blocks but where the
/// message comes with the first of a block's samples or with its last, or repeats where its controller is, as the point
/// does that a host that draws a curve has to give before a jump.
fn messages_alone(random: &mut Random, lengths: &[i64], (samples, host): (i64, &Host)) -> Vec<(i64, u32, f64)> {
    let mut borders = vec![0, samples - 1];
    let mut from = 0;
    for length in lengths {
        from += length;
        borders.extend([from - 1, from]);
    }
    let mut points: Vec<(i64, u32, f64)> = (0..random.below(60))
        .map(|_| {
            let sample = within(random, i32::try_from(samples).expect("a short session"));
            (i64::from(sample), moving(random), random.within(0.0, 1.0))
        })
        .filter(|(at, ..)| !borders.contains(at))
        .collect();
    points.sort_by_key(|&(at, ..)| at);
    let mut rests = BTreeMap::new();
    points.retain(|&(_, id, value)| {
        let before = rests.insert(id, value).unwrap_or_else(|| host.value(id));
        before.to_bits() != value.to_bits()
    });
    points
}

/// An event that says something that a host means to say, at a sample.
fn sensible(random: &mut Random, sample: i32, dumps: &[Vec<u8>]) -> Event {
    let id = i32::from(random.byte(6));
    let place = [i16::from(random.byte(2)), random.pick(&[36, 48, 55, 60, 64, 67, 72])];
    let velocity = random.pick(&[0.25_f32, 0.5, 0.8, 1.0]);
    match random.below(10) {
        0..=4 => Event::tuned(sample, id, place, velocity, random.pick(&[0.0, 0.0, 30.0])),
        5 | 6 => Event::off(sample, id, place),
        7 => Event::pressure(sample, id, place, velocity),
        8 if !dumps.is_empty() => Event::sysex(sample, one(random, dumps)),
        _ => {
            let expression = random.pick(&[0, 2, 3, 4, 5]);
            Event::expression(sample, expression, id, random.within(0.0, 1.0))
        }
    }
}

#[test]
fn a_drawn_session_is_the_same_in_any_blocks() {
    const LENGTH: i64 = 7000;
    let (dumps, voices) = (dumps(), voices());
    let (mut heard, mut told) = (0, 0);
    let sessions = if cfg!(debug_assertions) { 12 } else { 60 };
    for seed in 0..sessions {
        let mut random = Random(0x626c_6f63 ^ seed << 32);
        let state = compared(&mut random);
        // The instruments' messages move the numbers that a host's curves would move as well, in whose
        // stead a host's next block then puts its own.
        let messages = seed % 2 == 0;
        let host = Host::new();
        host.take(&state::write(&state));
        let mut lengths = Vec::new();
        while lengths.iter().sum::<i64>() < LENGTH {
            lengths.push(random.pick(&[1, 5, 64, 100, 333, 1024]));
        }
        // MIDI's controllers, from a host that draws their curves, or from one that does not. Of the curves
        // none moves a position that another does, which would go with the one whose line began last, as one
        // does with each block.
        let draws = seed % 4 < 2;
        let (mut paths, points) = if draws {
            let mut ids: Vec<u32> = (0..random.below(5)).map(|_| moving(&mut random)).collect();
            ids.sort_by_key(|id| id & 0xfff);
            ids.dedup_by_key(|id| *id & 0xfff);
            let paths = ids.iter().map(|&id| path(&mut random, id, host.value(id), LENGTH));
            (paths.collect::<Vec<_>>(), Vec::new())
        } else {
            (Vec::new(), messages_alone(&mut random, &lengths, (LENGTH, &host)))
        };
        let controlled = !paths.is_empty() || !points.is_empty();
        for _ in 0..if messages { 0 } else { random.below(8) } {
            let count = u32::try_from(Parameter::count(2)).expect("a few hundred");
            let place = usize::try_from(random.below(count)).expect("a place");
            let parameter = Parameter::at(place, 2).expect("a parameter");
            let id = parameter.id().bits();
            if matches!(parameter.kind(), Kind::Number { .. }) && !(controlled && id >> 28 == POSITIONS) {
                paths.push(path(&mut random, id, host.value(id), LENGTH));
            }
        }
        paths.sort_by_key(|&(id, _)| id);
        paths.dedup_by_key(|&mut (id, _)| id);
        let mut events: Vec<Event> = (0..40)
            .map(|_| {
                let sample = within(&mut random, i32::try_from(LENGTH).expect("a short session"));
                // A performance gives the parts other channels, whose lines they then follow no longer than to
                // the end of the block.
                let dumps = if draws { &voices } else { &dumps };
                sensible(&mut random, sample, if messages { dumps } else { &[] })
            })
            .collect();
        events.sort_by_key(|event| event.raw.sample_offset);
        // The samples, and each value that the plugin tells at its sample of the whole.
        let play = |lengths: &[i64]| {
            let host = Host::new();
            host.take(&state::write(&state));
            assert!(host.activate(48_000.0));
            let (mut samples, mut values) = (Vec::new(), Vec::new());
            let mut from = 0;
            for &length in lengths {
                let length = length.min(LENGTH - from);
                let mut curves: Vec<Curve> = paths.iter().map(|path| part(path, from, length)).collect();
                for &(at, id, value) in points.iter().filter(|(at, ..)| (from..from + length).contains(at)) {
                    let point = (i32::try_from(at - from).expect("a short block"), value);
                    match curves.iter_mut().find(|curve| curve.id == id) {
                        Some(curve) => curve.points.push(point),
                        None => curves.push(curve(id, &[point])),
                    }
                }
                // Of two at one sample the host's order says which is the last.
                curves.sort_by_key(|curve| curve.id);
                let within: Vec<Event> = events
                    .iter()
                    .filter(|event| (from..from + length).contains(&i64::from(event.raw.sample_offset)))
                    .map(|event| event.moved(i32::try_from(from).expect("a sample")))
                    .collect();
                let block = host.block(&curves, &within, i32::try_from(length).expect("a short block"));
                assert_sound(&block, "a block");
                samples.extend_from_slice(&block.channels[0]);
                // Where a controller's curve has more points, its position is told at more of them.
                let told = |curve: &&Curve| curve.id != ATTENTION && curve.id >> 28 != POSITIONS;
                for curve in block.changes.iter().filter(told) {
                    let points = curve.points.iter();
                    values.extend(points.map(|&(at, value)| (from + i64::from(at), curve.id, value.to_bits())));
                }
                from += length;
            }
            host.deactivate();
            values.sort_by_key(|&(at, id, _)| (at, id));
            (samples, values)
        };
        let whole = play(&[LENGTH]);
        let cut = play(&lengths);
        assert_eq!(whole.1, cut.1, "session {seed}");
        for (n, (a, b)) in whole.0.iter().zip(&cut.0).enumerate() {
            // The roundings of some thousand samples come to 10⁻¹³, and a line that begins a sample late to 10⁻⁵.
            assert!((a - b).abs() <= 1e-10, "session {seed}, sample {n}: {a} against {b}");
        }
        heard += u64::from(whole.0.iter().any(|x| x.abs() > 0.01));
        told += whole.1.len();
    }
    assert!(heard > sessions / 2 && told > 0, "{heard}, {told}");
}

#[test]
fn two_threads_drive_one_plugin() {
    let dumps = dumps();
    let sessions = if cfg!(debug_assertions) { 3 } else { 12 };
    for seed in 0..sessions {
        let mut random = Random(0x7477_6f20 ^ seed << 32);
        let host = Host::new();
        let mut state = configured(&mut random);
        let number = settings::number_of("output.channels").expect("a setting");
        assert!(state.set_setting(number, Value::Choice(0)));
        host.take(&state::write(&state));
        assert!(host.activate(48_000.0));
        let (give, take) = mpsc::channel();
        std::thread::scope(|scope| {
            let (host, dumps) = (&host, &dumps);
            let audio = scope.spawn(move || {
                let mut random = Random(seed);
                for block in 0..300 {
                    let (curves, events) = (curves(&mut random, 64), events(&mut random, 64, dumps));
                    let rendered = host.block(&curves, &events, 64);
                    assert_sound(&rendered, &format!("session {seed}, block {block}"));
                    give.send(rendered).expect("a host that listens");
                }
            });
            let mut saved = host.save(4096, usize::MAX).expect("a state");
            while !audio.is_finished() {
                match random.below(6) {
                    0 => assert!(host.load(&saved, 4096, usize::MAX, abi::OK)),
                    1 => saved = host.save(4096, usize::MAX).expect("a state"),
                    2 => {
                        let place = random.below(u32::try_from(host.count()).expect("a count"));
                        let info = host.info(i32::try_from(place).expect("a place")).expect("a parameter");
                        assert!((0.0..=1.0).contains(&host.value(info.id)));
                    }
                    3 => {
                        host.show(parameter(&mut random), random.within(0.0, 1.0));
                    }
                    _ => {
                        for block in take.try_iter() {
                            host.attend(&block);
                        }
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
/// sanitizer of real-time contexts where they are built for it, so that the silence of the sessions
/// says that there is none.
#[test]
fn an_allocation_on_the_audio_thread_ends_the_test() {
    if std::env::var_os(CANARY).is_some() {
        let host = Host::new();
        assert!(host.activate(48_000.0));
        clumsily(|| host.block(&[curve(MIDI, &[(0, 0.5)])], &[], 64));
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

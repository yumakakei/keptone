// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The output's gain while the output sounds (docs/MATH.md §14, §17): `output.gain`, which a
//! change moves in a line over `param.level_glide_s`, each host sample of the output taking the
//! gain of the instant that it stands for, against that line times the output at a gain of 1,
//! at every latency, however the changes and the blocks fall, through a silence and after a
//! reset.

mod common;

use common::Random;
use common::roundings::between_renders;
use keptone_engine::engine::{Engine, Event, Key, Kind, Notes};
use keptone_math::MinMax;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// An engine of VOICE INIT for some changes of its settings.
fn prepared(changes: &[(&str, Value)]) -> Engine {
    let mut settings = Settings::new();
    for &(name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    Engine::new(&settings, RATE, &[Part::initial(true)]).expect("an engine")
}

/// A note's start.
fn on(number: u8) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: Key::new(number).expect("a key"),
        velocity: 100.0,
        id: None,
    }
}

/// A key's release.
fn off(number: u8) -> Kind {
    Kind::NoteOff {
        notes: Notes::on(0, Key::new(number).expect("a key")),
    }
}

/// So many host samples of an engine's left channel, its events at samples, in blocks of drawn
/// lengths.
fn render(engine: &mut Engine, events: &[(u64, Kind)], samples: u64, random: &mut Random) -> Vec<f64> {
    let mut output = Vec::new();
    let mut from = 0;
    while from < samples {
        let longest = [1, 30, 900][random.index(3)];
        let to = samples.min(from + 1 + random.below(longest));
        let given: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .map(|&(at, kind)| Event {
                offset: u32::try_from(at - from).expect("a short block"),
                kind,
            })
            .collect();
        let length = usize::try_from(to - from).expect("a short block");
        let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
        engine.render(&given, &mut [], &mut [&mut left, &mut right]);
        output.extend(left);
        from = to;
    }
    output
}

/// A whole count of samples as a binary64.
fn whole(count: u64) -> f64 {
    f64::from(u32::try_from(count).expect("a short render"))
}

/// The gain at each sample from a first one: its changes at samples, the last of those at one
/// alone, each a line of a length in samples from where the gain is there.
fn lines(first: f64, changes: &[(u64, f64)], length: f64, samples: u64) -> Vec<f64> {
    let mut line = (0, first, first);
    let at = |(start, from, to): (u64, f64, f64), n: u64| {
        let gone = whole(n - start);
        if gone >= length {
            to
        } else {
            from + (to - from) * (gone / length)
        }
    };
    (0..samples)
        .map(|n| {
            if let Some(&(_, to)) = changes.iter().rfind(|&&(when, _)| when == n) {
                line = (n, at(line, n), to);
            }
            at(line, n)
        })
        .collect()
}

/// The gains drawn for changes at drawn samples, some of them one after another and some at one
/// sample.
fn drawn(random: &mut Random, samples: u64) -> Vec<(u64, f64)> {
    let mut changes = Vec::new();
    let mut at = random.below(200);
    while at < samples {
        let gains = [random.unit().mul_add(4.0, -2.0), 0.0, 1.0, 1e-3];
        let gain = gains[random.index(4)];
        changes.push((at, gain));
        let apart = [0, 1, random.below(100), random.below(3000)];
        at += apart[random.index(4)];
    }
    changes
}

#[test]
fn the_output_s_gain_goes_along_its_lines() {
    let mut random = Random(0x6C69_6E65_7320);
    let filter = |choice: u8| ("resample.filter", Value::Choice(choice));
    let bare = [
        ("engine.oversampling", Value::Integer(1)),
        ("output.discontinuity_reach", Value::Integer(0)),
    ];
    // The latency of the output's filters and of its residuals, or none; lines of 96 samples,
    // of a length that is no whole number of them, of more than the render and of none.
    for (settings, latency) in [
        (vec![], 11),
        (vec![filter(1)], 39),
        (bare.to_vec(), 0),
        (vec![("param.level_glide_s", Value::Number(0.0101))], 11),
        (vec![("param.level_glide_s", Value::Number(5.0))], 11),
        (vec![("param.level_glide_s", Value::Number(0.0)), filter(1)], 39),
    ] {
        let samples = 12_000;
        let notes = [(100, on(60)), (3000, off(60)), (9000, on(67))];
        let first = 0.25;
        let changes = drawn(&mut random, samples);
        let mut events: Vec<(u64, Kind)> = notes.to_vec();
        events.extend(changes.iter().map(|&(at, gain)| (at, Kind::Gain { gain })));
        events.sort_by_key(|&(at, _)| at);
        let with = |gain: f64| {
            let mut settings = settings.clone();
            settings.push(("output.gain", Value::Number(gain)));
            prepared(&settings)
        };
        let (mut engine, mut plain) = (with(first), with(1.0));
        assert_eq!(engine.latency(), latency, "{settings:?}");
        let glide = engine.configuration().level_glide_s * RATE;
        let gains = lines(first, &changes, glide, samples);
        let bound = between_renders(&[Part::initial(true)], plain.configuration(), samples);
        let given = render(&mut engine, &events, samples, &mut random);
        let ones = render(&mut plain, &notes, samples, &mut random);
        for (n, (&given, &one)) in (0..samples).zip(given.iter().zip(&ones)) {
            let gain = gains[usize::try_from(n.saturating_sub(latency)).expect("a short render")];
            let within = 4.0 * f64::EPSILON * 2.0 * one.abs() + bound * gain.abs().at_least(1.0);
            assert!(
                (given - gain * one).abs() <= within,
                "{settings:?}, sample {n}: {given:e}, not {gain} times {one:e}"
            );
        }
        assert!(ones.iter().any(|one| one.abs() > 0.1));
        // A reset leaves the gain that the last change gave.
        engine.reset();
        plain.reset();
        let last = changes.last().map_or(first, |&(_, gain)| gain);
        let again = render(&mut engine, &notes[..1], 1000, &mut random);
        let ones = render(&mut plain, &notes[..1], 1000, &mut random);
        for (given, one) in again.into_iter().zip(ones) {
            let within = f64::EPSILON * one.abs() + bound * last.abs().at_least(1.0);
            assert!((given - last * one).abs() <= within, "{settings:?}: {given:e}, {one:e}");
        }
    }
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Voices that go on side by side (docs/MATH.md §9.5, docs/DESIGN.md §6.2): notes that sound
//! together in one engine, on parts whose loops differ and on one that has none, against each of them
//! by itself in an engine of its own. Two ways to one signal are held to the bound of their roundings'
//! distance (`common::roundings`), which a voice that took another's numbers exceeds by far; how near
//! the signal one voice lies is asked in `tests/signal.rs`, and what its loops give in
//! `tests/stretches.rs`.

mod common;

use common::by_sample;
use common::roundings::{assert_renders, between_renders, whole_loop};
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Engine, Event, Key, Kind, Notes};
use keptone_engine::feedback;
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter};

/// The host samples of a render: the notes' first 1600 and what the last of them leave.
const SAMPLES: u32 = 2400;

/// The FB at which κ is so much.
fn feedback_of(kappa: f64) -> f64 {
    let whole = (1..=7_u8).rev().map(f64::from).find(|fb| feedback::kappa(*fb) <= kappa);
    let fb = whole.unwrap_or(0.0);
    let (here, next) = (feedback::kappa(fb), feedback::kappa(fb + 1.0));
    fb + (kappa - here) / (next - here)
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A part of an algorithm from 0 on whose loop has so large a gain where its operators are the loudest,
/// on a channel of its own.
fn part(channel: u8, algorithm: u8, output_level: f64, gain: f64) -> Part {
    let mut part = Part::initial(true);
    (part.omni, part.channel) = (false, Index::new(channel).expect("a channel"));
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::from_step(algorithm).expect("an algorithm");
    for (k, operator) in (0_u8..).zip(&mut voice.operators) {
        operator.output_level = value(output_level);
        operator.coarse = value(f64::from(1 + k % 3));
        operator.envelope.rates[1] = value(60.0);
        operator.envelope.levels[1] = value(90.0);
        operator.envelope.rates[3] = value(75.0);
    }
    voice.feedback = value(0.0);
    voice.feedback = value(feedback_of(gain * whole_loop(voice)));
    part
}

/// Renders some notes in an engine of all of the parts: each its channel, its key, its velocity, and
/// where it starts and is released.
fn render(settings: &Settings, parts: &[Part], notes: &[(u8, u8, f64, [u32; 2])]) -> Vec<f64> {
    let mut engine = Engine::new(settings, 48_000.0, parts).expect("an engine");
    let mut events: Vec<Event> = Vec::new();
    for &(channel, key, velocity, [from, to]) in notes {
        let key = Key::new(key).expect("a key");
        let on = Kind::NoteOn {
            channel,
            key,
            velocity,
            id: None,
        };
        let notes = Notes::on(channel, key);
        events.extend([Event::at(from, on), Event::at(to, Kind::NoteOff { notes })]);
    }
    events.sort_by_key(|event| event.offset);
    let mut out = vec![0.0; usize::try_from(SAMPLES).expect("few")];
    engine.render(&events, &mut [], &mut [&mut out]);
    out
}

/// Loops of three operators, one of which nothing lags and one that lags, a loop of two, an operator
/// that hears itself, and a part without feedback, five notes each, which start and end one after
/// another, some within one quantum of the engine's.
#[test]
fn notes_that_sound_together_sound_as_each_does_by_itself() {
    let parts = vec![
        part(0, 3, 74.0, 0.6),
        part(1, 3, 78.0, 0.95),
        part(2, 5, 80.0, 0.97),
        part(3, 0, 82.0, 0.8),
        part(4, 31, 75.0, 0.0),
    ];
    let mut settings = by_sample();
    for (name, value) in [("part.count", 5), ("voice.count", 32)] {
        let number = settings::number_of(name).expect("a setting");
        assert!(settings.set(number, Value::Integer(value)), "{name}");
    }
    let notes: Vec<_> = (0..25_u8)
        .map(|n| {
            let (order, key) = (u32::from(n), 36 + (n * 7) % 48);
            let (from, to) = (order * 37 % 301, 700 + order * 53 % 900);
            (n % 5, key, 40.0 + 3.0 * f64::from(n), [from, to])
        })
        .collect();
    let together = render(&settings, &parts, &notes);
    let mut sum = vec![0.0; together.len()];
    for note in &notes {
        let alone = render(&settings, &parts, core::slice::from_ref(note));
        for (sum, alone) in sum.iter_mut().zip(alone) {
            *sum += alone;
        }
    }
    let configuration = Configuration::new(&settings, 48_000.0).expect("a configuration");
    let voices = notes.iter().map(|&(channel, ..)| &parts[usize::from(channel)]);
    let bound = between_renders(voices, &configuration, u64::from(SAMPLES));
    let most = together.iter().zip(&sum).map(|(a, b)| (a - b).abs());
    println!(
        "{:e} apart at the most, within {bound:e}",
        most.fold(0.0, f64::at_least)
    );
    assert!(together.iter().any(|output| output.abs() > 0.1));
    assert_renders(&together, &sum, bound, "together");
}

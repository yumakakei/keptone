// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the band-limiting of discontinuities adds to an engine's output (docs/MATH.md
//! §10.2) where its carriers move faster than its rate holds: operators far past the
//! Nyquist frequency, one that a deep modulator drives there, and a feedback at the
//! edge of its waveform, each struck again and again while it sounds, its phase
//! starting anew: no more than its gains on either side of a key-on give at
//! `output.discontinuity_band`'s default, and many times them in a band past every
//! phase, whose derivatives stand for nothing there; and no more where a switch's ramp
//! and a taken voice's fade are over in far less than a sample.

use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Engine, Event, Key, Kind};
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter};

/// The samples between two key-ons, more than two reaches, and how many follow the
/// first.
const APART: usize = 337;
const AGAIN: usize = 29;

/// The gain of a carrier at full level (MATH §3.4).
const FULL: f64 = 2.0;

/// A patch of one carrier at full level, what modulates it and the key that strikes it.
struct Struck {
    name: &'static str,
    /// The carrier's coarse, FB on it where that is above 0, and its modulator's
    /// output level and coarse.
    carrier: f64,
    feedback: f64,
    modulator: (f64, f64),
    key: u8,
    /// `feedback.relaxation_onset`.
    onset: f64,
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// An engine's output at a reach R in a band, `output.gain` 1, the key struck at the
/// first sample and every [`APART`] samples after it, one voice taking them all, from
/// the output's first sample at the first key-on's instant.
fn struck(patch: &Struck, reach: u64, band: f64) -> Vec<f64> {
    let mut settings = Settings::new();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(1)),
        ("voice.count", Value::Integer(1)),
        ("part.count", Value::Integer(1)),
        ("output.gain", Value::Number(1.0)),
        ("output.channels", Value::Choice(1)),
        ("output.discontinuity_band", Value::Number(band)),
        ("feedback.relaxation_onset", Value::Number(patch.onset)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let mut configuration = Configuration::new(&settings, 48_000.0).expect("a configuration");
    configuration.reach = usize::try_from(reach).expect("a small reach");
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    // A pair on algorithm 1, and a self-loop alone on algorithm 32.
    let looped = patch.feedback > 0.0;
    voice.algorithm = Algorithm::new(if looped { 32 } else { 1 }).expect("an algorithm");
    voice.feedback = value(patch.feedback);
    for operator in &mut voice.operators {
        operator.output_level = value(0.0);
    }
    let [first, second, .., last] = &mut voice.operators;
    let carrier = if looped { last } else { first };
    carrier.output_level = value(99.0);
    carrier.coarse = value(patch.carrier);
    if !looped {
        second.output_level = value(patch.modulator.0);
        second.coarse = value(patch.modulator.1);
    }
    let mut engine = Engine::prepared(configuration, &[part]).expect("an engine");
    let key = Key::new(patch.key).expect("a key");
    let on = [Event {
        offset: 0,
        kind: Kind::NoteOn {
            channel: 0,
            key,
            velocity: 100.0,
            id: None,
        },
    }];
    let mut output = vec![0.0; APART * (AGAIN + 1)];
    for block in output.chunks_mut(APART) {
        engine.render(&on, &mut [], &mut [block]);
    }
    let delay = usize::try_from(engine.design().delay()).expect("a small delay");
    output.split_off(delay)
}

#[test]
fn a_correction_stays_within_the_gains_of_its_carriers() {
    let plain = Struck {
        name: "ratio 31 at key 127, 8.1 cycles a sample",
        carrier: 31.0,
        feedback: 0.0,
        modulator: (0.0, 1.0),
        key: 127,
        onset: 0.9,
    };
    let patches = [
        Struck {
            name: "a pair whose modulator has ratio 14, at key 96",
            carrier: 1.0,
            modulator: (99.0, 14.0),
            key: 96,
            ..plain
        },
        Struck {
            // κ 0.0794, and β 0.997 at a gain of 2.
            name: "FB 4.27 without lag, at key 100",
            carrier: 1.0,
            feedback: 4.27,
            key: 100,
            onset: 0.999,
            ..plain
        },
        plain,
    ];
    for patch in &patches {
        // How far the corrections move the output at the most.
        let [held, free] = [0.5, 1e300].map(|band| {
            let [without, with] = [0, 16].map(|reach| struck(patch, reach, band));
            let moved = without.iter().zip(&with).map(|(a, b)| (a - b).abs());
            moved.fold(0.0_f64, f64::at_least)
        });
        println!("{}: {held:.3} at a band of 1/2, {free:.3} past every phase", patch.name);
        // A key-on's jumps, the gain on both sides at most full level and still but
        // for the envelope's corner there, whose slope is far below the band's.
        assert!(held <= 0.95 * 2.0 * FULL, "{}: {held}", patch.name);
        assert!(held > 0.1 * FULL, "{}: {held}", patch.name);
        assert!(free > 4.0 * FULL && free > 4.0 * held, "{}: {free}", patch.name);
    }
}

/// An engine at a reach of 16 of two parts of VOICE INIT, the first on channel 0 and
/// the second on channel 1, with one voice between them and a glide of so many seconds.
fn pair(glide: f64) -> (Engine, Vec<CompiledPart>) {
    let mut settings = Settings::new();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(1)),
        ("voice.count", Value::Integer(1)),
        ("part.count", Value::Integer(2)),
        ("output.gain", Value::Number(1.0)),
        ("output.channels", Value::Choice(1)),
        ("param.level_glide_s", Value::Number(glide)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let mut configuration = Configuration::new(&settings, 48_000.0).expect("a configuration");
    configuration.reach = 16;
    let parts = [0, 1].map(|channel| {
        let mut part = Part::initial(true);
        part.omni = false;
        part.channel = Index::new(channel).expect("a channel");
        part
    });
    let mut off = parts[0].clone();
    off.patch.voice.operators[0].on = false;
    let patches = vec![CompiledPart::new(&off, &configuration)];
    (Engine::prepared(configuration, &parts).expect("an engine"), patches)
}

#[test]
fn a_ramp_over_in_no_time_is_corrected_within_its_gain() {
    // OP1 switched off, and its voice taken by the other part, in the least time that a
    // glide can last and in one of a hundredth of a sample, whose slope passes the
    // gain by as much as the sample passes the glide.
    let on = |channel| Kind::NoteOn {
        channel,
        key: Key::new(60).expect("a key"),
        velocity: 100.0,
        id: None,
    };
    for ends in [Kind::Patch { part: 0, index: 0 }, on(1)] {
        for glide in [f64::from_bits(1), 1e-300, 1e-12, 0.01 / 48_000.0] {
            let (mut engine, mut patches) = pair(glide);
            let mut output = vec![0.0; 1200];
            let (before, after) = output.split_at_mut(1000);
            let first = Event { offset: 0, kind: on(0) };
            let second = Event { offset: 0, kind: ends };
            engine.render(&[first], &mut patches, &mut [before]);
            engine.render(&[second], &mut patches, &mut [after]);
            // The note at full level, and what a ramp from it to 0 adds.
            let peak = output.iter().fold(0.0_f64, |most, x| most.at_least(x.abs()));
            assert!(peak <= 2.0 * FULL, "{ends:?} in {glide:e} s: {peak}");
        }
    }
}

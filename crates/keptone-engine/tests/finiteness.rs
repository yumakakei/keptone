// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Finiteness (docs/MATH.md §0.5, §16): parts whose every number is drawn on
//! its scale, between its steps, beyond its ends or of any magnitude up to
//! binary64's largest finite number, of either sign, under settings drawn
//! within their bounds, at host rates from 8 kHz to 384 kHz, played by random
//! input whose numbers are drawn so too and that brings in new compiled
//! patches drawn so, rendered in blocks of random lengths: every sample of
//! the output is finite; and so with the settings at values far from those of any use
//! (§17), and at any positive host rate, from binary64's least to its largest.

mod common;

use core::f64::consts::TAU;

use common::roundings::{KERNEL, turns};
use common::scenario::{kind, settings_of, value};
use common::{
    Drawn, Random, compiled_with, draw_factors, draw_operators, drawn, drawn_at, drawn_by, drawn_graph, drawn_with,
};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Engine, Event, Kind};
use keptone_engine::lfo::{Clock, Lfo};
use keptone_engine::peg::{Parameters, PitchEnvelope, level};
use keptone_engine::portamento::Glissando;
use keptone_engine::positions::Pace;
use keptone_engine::time::Instant;
use keptone_engine::tuning::Place;
use keptone_math::sin2pi;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Voice, Wave};

/// Renders the events over so many samples from the engine's next, in blocks
/// of random lengths, the compiled parts given, and asserts that every sample
/// of both channels is finite.
fn render_finite(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    samples: u64,
    random: &mut Random,
    label: &str,
) {
    let mut done = 0;
    while done < samples {
        let length = (1 + random.below(700)).min(samples - done);
        let within: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (done..done + length).contains(at))
            .map(|&(at, kind)| Event::at(u32::try_from(at - done).expect("a short block"), kind))
            .collect();
        let size = usize::try_from(length).expect("a short block");
        let (mut left, mut right) = (vec![0.0; size], vec![0.0; size]);
        engine.render(&within, patches, &mut [&mut left, &mut right]);
        for (n, (a, b)) in left.iter().zip(&right).enumerate() {
            assert!(
                a.is_finite() && b.is_finite(),
                "{label}, sample {}: {a:e}, {b:e}",
                done + u64::try_from(n).expect("a short block")
            );
        }
        done += length;
    }
}

/// A drawn render, rendered as [`render_finite`] renders.
fn render_drawn(drawn: Drawn) {
    let Drawn {
        mut engine,
        mut patches,
        events,
        label,
        mut random,
        ..
    } = drawn;
    render_finite(&mut engine, (&events, &mut patches), SAMPLES, &mut random, &label);
}

/// The samples of a drawn render.
const SAMPLES: u64 = 3000;

/// An operator whose level lies beyond what binary64 holds, or that the amplitude modulation raises beyond
/// 2⁹⁶⁰, has the loudest gain that its sums leave room for, 2⁹⁶⁰ (§11.2), wherever its envelope goes
/// meanwhile: its output is the sine of its phase at that gain, each phase within the bound of [`turns`].
#[test]
fn an_operator_beyond_the_loudest_gain_is_held_there() {
    held_at_the_loudest(|voice| voice.operators[0].output_level = value(30_000.0));
    // By some 990 octaves, all through the first half of the slowest square.
    held_at_the_loudest(|voice| {
        voice.operators[0].amplitude_sensitivity = value(-479.0);
        (voice.lfo.amplitude_depth, voice.lfo.speed, voice.lfo.wave) = (value(99.0), value(0.0), Wave::Square);
    });
}

/// Holds the output of VOICE INIT with a change to the sine at the loudest gain.
fn held_at_the_loudest(change: impl Fn(&mut Voice)) {
    const RATE: f64 = 48_000.0;
    let loudest = |sign: u64| f64::from_bits((1023 + sign * 960) << 52);
    let mut part = Part::initial(true);
    let operator = &mut part.patch.voice.operators[0];
    // Down from the start on, by half a step a sample.
    operator.envelope.levels = [99.0, 0.0, 0.0, 99.0].map(value);
    operator.envelope.rates[1] = value(70.0);
    change(&mut part.patch.voice);
    let settings = settings_of(&[("output.gain", Value::Number(1.0 / loudest(1)))]);
    let mut engine = Engine::new(&settings, RATE, core::slice::from_ref(&part)).expect("an engine");
    let on = Event::at(0, kind("on", &[69.0, 100.0]));
    let latency = usize::try_from(engine.latency()).expect("a short latency");
    let (mut left, mut right) = (vec![0.0; latency + 3000], vec![0.0; latency + 3000]);
    engine.render(&[on], &mut [], &mut [&mut left, &mut right]);
    let off = turns(&part.patch.voice, engine.configuration(), 3000)[0];
    let bound = KERNEL * (TAU * off + 8.0 * f64::EPSILON);
    // From where the output's kernel holds the key-on no more.
    for (n, given) in left[latency..].iter().enumerate().skip(latency) {
        let exact = sin2pi(440.0 * f64::from(u32::try_from(n).expect("a short render")) / RATE);
        assert!(
            (given - exact).abs() <= bound,
            "sample {n}: {given:e} against {exact:e}"
        );
    }
}

#[test]
fn drawn_renders_are_finite() {
    for seed in 1..=20 {
        render_drawn(drawn(seed, SAMPLES));
    }
}

#[test]
fn more_drawn_renders_are_finite() {
    for seed in 21..=40 {
        render_drawn(drawn(seed, SAMPLES));
    }
}

#[test]
fn still_more_drawn_renders_are_finite() {
    for seed in 41..=60 {
        render_drawn(drawn(seed, SAMPLES));
    }
}

/// The settings whose bounds take values far from those of any use (MATH §17), drawn from a
/// stream of the seed's own, each one time in two: operators silenced or raised to the largest
/// gain by the amplitude modulation, the output turned over at its largest magnitude, every loop
/// gain lagging, and the controllers moving at once, within a sample or for longer than binary64
/// counts.
fn widened(seed: u64) -> impl Fn(&mut Settings) {
    move |settings: &mut Settings| {
        let mut random = Random(seed ^ 0x3c6e_f372_fe94_f82b);
        let values: [(&str, &[f64]); 4] = [
            ("am.max_steps", &[-2048.0, -1.0, -1e300, f64::MIN]),
            ("output.gain", &[-0.5, -1e300, f64::MIN]),
            ("feedback.relaxation_onset", &[-0.5, -1e300, f64::MIN]),
            ("control.glide_s", &[0.0, 5e-324, 1e-5, 0.05, 1e300, f64::MAX]),
        ];
        for (name, choices) in values {
            if random.one_in(2) {
                let value = Value::Number(choices[random.index(choices.len())]);
                assert!(
                    settings.set(settings::number_of(name).expect("a setting"), value),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn drawn_renders_with_the_widened_settings_are_finite() {
    for seed in 73..=88 {
        render_drawn(drawn_with(seed, SAMPLES, widened(seed)));
    }
}

/// The same where the edges between operators have factors of any magnitude as well (MATH §8.2), one in three of them
/// 1, by a stream of the seed's own.
#[test]
fn drawn_renders_with_edges_of_any_factors_are_finite() {
    let rate = |random: &mut Random| [8000.0, 48_000.0, 192_000.0][random.index(3)];
    for seed in 113..=136 {
        let mut own = Random(seed ^ 0x6a09_e667_f3bc_c908);
        let factors = |part: &mut Part| {
            draw_factors(part, &mut own, 6, |own| if own.one_in(3) { 1.0 } else { own.wild(1.0) });
        };
        render_drawn(drawn_by(seed, SAMPLES, (|_: &mut Settings| {}, rate), factors));
    }
}

/// The same with graphs of the parts' own, of few edges and of many, whose loops any number of feedback edges close
/// (MATH §9.6), with factors of any magnitude; each part has another from some event of the input on.
#[test]
fn drawn_renders_of_any_graphs_are_finite() {
    let rate = |random: &mut Random| [8000.0, 48_000.0, 192_000.0][random.index(3)];
    for seed in 137..=160 {
        let mut own = Random(seed ^ 0xbb67_ae85_84ca_a73b);
        let mut parts = Vec::new();
        let factors = |part: &mut Part| {
            draw_factors(part, &mut own, 6, |own| if own.one_in(2) { 1.0 } else { own.wild(1.0) });
            parts.push(part.clone());
        };
        let mut drawn = drawn_by(seed, SAMPLES, (|_: &mut Settings| {}, rate), factors);
        // The last two drawn are those that the engine plays first.
        let count = drawn.patches.len();
        let (first, later) = parts[parts.len() - count - 2..].split_at(2);
        let mut with = |part: &Part| {
            let graph = drawn_graph(&mut own, [2, 4, 8][usize::try_from(seed % 3).expect("a few")], 6);
            compiled_with(part, &graph, drawn.engine.configuration())
        };
        let patches: Vec<CompiledPart> = later.iter().chain(first).map(&mut with).collect();
        drawn.patches = patches;
        let there = (0..2).map(|part| {
            (
                0,
                Kind::Patch {
                    part,
                    index: count + part,
                },
            )
        });
        drawn.events = there.chain(drawn.events).collect();
        render_drawn(drawn);
    }
}

/// The same where the engine has fewer operators than a voice, or more, which parts have of their own beside their
/// voices' six (MATH §8.4), and where they have more than are played.
#[test]
fn drawn_renders_of_any_number_of_operators_are_finite() {
    let rate = |random: &mut Random| [8000.0, 48_000.0, 192_000.0][random.index(3)];
    for (seed, count) in (161..=184).zip([1, 2, 5, 7, 8, 9, 12, 17].into_iter().cycle()) {
        let settings = |settings: &mut Settings| {
            let number = settings::number_of("graph.operators").expect("a setting");
            assert!(settings.set(number, Value::Integer(count)));
        };
        let mut own = Random(seed ^ 0xa54f_f53a_5f1d_36f1);
        let count = usize::try_from(count).expect("a few");
        let more = |part: &mut Part| {
            let operators = count.max(6) + own.index(3);
            draw_operators(part, &mut own, operators);
        };
        render_drawn(drawn_by(seed, SAMPLES, (settings, rate), more));
    }
}

/// A host rate of any positive finite binary64, its bits drawn evenly, so that
/// every binade from the subnormals to binary64's largest is as likely; one
/// time in four one of its extremes, or of the rates near 1 Hz.
fn any_rate(random: &mut Random) -> f64 {
    if random.one_in(4) {
        [
            5e-324,
            1e-300,
            1e-100,
            1e-10,
            0.001,
            0.5,
            1.0,
            3.0,
            1e6,
            1e10,
            1e100,
            1e300,
            f64::MAX,
        ][random.index(13)]
    } else {
        f64::from_bits(1 + random.below(0x7fef_ffff_ffff_ffff))
    }
}

#[test]
fn steps_beyond_binary64_take_its_largest_number() {
    // At an engine rate far below 1 Hz, here binary64's least, a step a sample,
    // a speed over the rate, passes binary64's largest number and takes it
    // (MATH §0.5): at a piece's start, where no time has passed, the piece has
    // moved by 0, not by ∞ times 0, a NaN that the lesser and the greater of
    // MinMax would take for the far end; a sample later it has gone as far as
    // it goes. The LFO's phase stands still from 2⁵³ turns a sample on
    // (MATH §6.1), as it does here.
    let (rate, start, later) = (f64::from_bits(1), Instant::at(7), Instant::at(8));
    let parameters = Parameters {
        rates: [99.0; 4],
        levels: [99.0, 0.0, 50.0, 50.0],
    };
    let mut envelope = PitchEnvelope::new(&parameters, start);
    envelope.key_on(start, &parameters, rate);
    assert_eq!(envelope.level(start).to_bits(), level(50.0).to_bits());
    assert_eq!(envelope.level(later).to_bits(), level(99.0).to_bits());
    for wave in [Wave::Triangle, Wave::Sine, Wave::SampleAndHold] {
        let clock = Clock {
            sample_rate: rate,
            steps: 1,
        };
        let mut lfo = Lfo::new(start, (99.0, 0.0), clock, 3, 0);
        assert_eq!((lfo.turns(start).to_bits(), lfo.turns(later).to_bits()), (0, 0));
        assert!(lfo.wave(start, wave).is_finite() && lfo.wave(later, wave).is_finite());
        lfo.set_speed(later, 50.0, Pace::AT_ONCE);
        assert_eq!(lfo.turns(later).to_bits(), 0);
        assert!(lfo.wave(later, wave).is_finite());
    }
    let mut glissando = Glissando::new(start, -3.0, 1.0, rate);
    assert_eq!(glissando.glide(start).to_bits(), (-3.0_f64).to_bits());
    assert_eq!(glissando.offset().to_bits(), (-3.0_f64).to_bits());
    glissando.set_speed(start, 2.0, rate, Place::from(60.0));
    assert_eq!(glissando.glide(start).to_bits(), (-3.0_f64).to_bits());
    assert_eq!(glissando.glide(later).to_bits(), 0);
}

#[test]
fn drawn_renders_at_any_host_rate_are_finite() {
    for seed in 89..=112 {
        render_drawn(drawn_at(seed, SAMPLES, |_| {}, any_rate));
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A part's output against its exact values under everything that moves its voices
//! (docs/MATH.md §0.2, §16): scenarios of six operators under every built-in
//! algorithm's kind of graph, their feedback the delay-free solution, with tremolos and
//! an EG bias, vibratos whose fade rises after a delay, glides, pitch envelopes that
//! move the rates' key, what moves both level and pitch at once, and notes that end,
//! with silences of every length between them, their events at any samples, several at
//! one among them; each output within the bound that `scripts/signal_references.py`
//! follows from keptone-engine's documented errors (`tests/data/signal.txt`), whether
//! the host asks for the render in one block, sample by sample or in blocks of random
//! lengths (§0.3), so that whatever way the engine takes to a sample is held to the
//! exact signal.

mod common;

use common::Random;
use common::scenario::{audio_part, integer, kind, settings_of, value};
use keptone_engine::engine::{Engine, Event, Kind};
use keptone_math::MinMax;
use keptone_model::part::Part;
use keptone_model::settings::Value;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The numbers of a line after its rate and its length that are an audio scenario's.
const AUDIO: usize = 113;

/// A scenario of the references: its rate, its length, its numbers, its events at
/// samples and its outputs, each its sample, its value and its bound.
struct Scenario {
    rate: f64,
    length: u64,
    head: Vec<f64>,
    events: Vec<(u64, Kind)>,
    outputs: Vec<(u64, f64, f64)>,
}

/// The references' scenarios.
fn references() -> Vec<Scenario> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    let mut scenarios: Vec<Scenario> = Vec::new();
    let lines = include_str!("data/signal.txt").lines();
    for line in lines.filter(|line| !line.starts_with('#')) {
        let mut words = line.split(' ');
        let name = words.next().expect("a name");
        let x: Vec<f64> = words.map(number).collect();
        if name == "signal" {
            scenarios.push(Scenario {
                rate: x[0],
                length: integer(x[1]),
                head: x[2..].to_vec(),
                events: Vec::new(),
                outputs: Vec::new(),
            });
            continue;
        }
        let scenario = scenarios.last_mut().expect("a scenario first");
        if name == "output" {
            scenario.outputs.push((integer(x[0]), x[1], x[2]));
        } else {
            scenario.events.push((integer(x[0]), kind(name, &x[1..])));
        }
    }
    scenarios
}

/// A scenario's part: an audio scenario's with the LFO's DELAY and AMD, each operator's
/// AMS, the breath controller on the amplitude, aftertouch on the EG bias and the
/// portamento's TIME.
fn part(head: &[f64]) -> Part {
    let mut part = audio_part(&head[..AUDIO]);
    let x = &head[AUDIO..];
    let voice = &mut part.patch.voice;
    voice.lfo.delay = value(x[0]);
    voice.lfo.amplitude_depth = value(x[1]);
    for (operator, &sensitivity) in voice.operators.iter_mut().zip(&x[2..8]) {
        operator.amplitude_sensitivity = value(sensitivity);
    }
    let function = &mut part.function;
    function.breath_controller.range = value(x[8]);
    function.breath_controller.assign.amplitude = true;
    function.aftertouch.range = value(x[9]);
    function.aftertouch.assign.eg_bias = true;
    function.portamento_time = value(x[10]);
    part
}

/// An engine for a scenario, with its `lfo.scope`, `feedback.model`, `scaling.rate_key`
/// and `eg.rate_law`.
fn engine(scenario: &Scenario) -> Engine {
    let choice = |x: f64| Value::Choice(u8::try_from(integer(x)).expect("a choice"));
    let head = &scenario.head;
    let settings = settings_of(&[
        ("lfo.scope", choice(head[0])),
        ("feedback.model", choice(head[3])),
        ("scaling.rate_key", choice(head[4])),
        ("eg.rate_law", choice(head[5])),
    ]);
    Engine::new(&settings, scenario.rate, &[part(head)]).expect("an engine")
}

/// The first channel of a scenario's render, in blocks of the lengths that `block`
/// gives.
fn render(engine: &mut Engine, scenario: &Scenario, mut block: impl FnMut() -> u64) -> Vec<f64> {
    let index = |samples: u64| usize::try_from(samples).expect("a short render");
    let mut out = vec![0.0; index(scenario.length)];
    let mut other = out.clone();
    let mut done = 0;
    while done < scenario.length {
        let length = block().clamp(1, scenario.length - done);
        let within: Vec<Event> = scenario
            .events
            .iter()
            .filter(|(at, _)| (done..done + length).contains(at))
            .map(|&(at, kind)| Event {
                offset: u32::try_from(at - done).expect("a short block"),
                kind,
            })
            .collect();
        let range = index(done)..index(done + length);
        engine.render(&within, &mut [], &mut [&mut out[range.clone()], &mut other[range]]);
        done += length;
    }
    out
}

/// Asserts that each output of a render lies within its bound of the exact one, but for
/// the binary64 nearest to it that the reference gives and the subtraction, u of its
/// magnitude; gives the worst error over its bound.
fn within(scenario: &Scenario, out: &[f64], label: &str) -> f64 {
    let mut worst = 0.0_f64;
    for &(sample, exact, bound) in &scenario.outputs {
        let given = out[usize::try_from(sample).expect("a short render")];
        let (error, bound) = ((given - exact).abs(), bound + U * exact.abs());
        assert!(
            error <= bound,
            "{label}, sample {sample}: {given:e} against {exact:e}, {error:e} > {bound:e}"
        );
        if bound > 0.0 {
            worst = worst.at_least(error / bound);
        }
    }
    worst
}

/// The length of a render's next block.
type Length = fn(&mut Random) -> u64;

/// The scenarios from `first` up to `last`, each rendered in one block, sample by sample
/// and in blocks of random lengths; a build with debug assertions leaves the first two
/// out.
fn scenarios_agree(first: usize, last: usize) {
    let lengths: [(&str, Length); 3] = [
        ("in random blocks", |random| 1 + random.below(300)),
        ("in one block", |_| u64::MAX),
        ("sample by sample", |_| 1),
    ];
    let taken = if cfg!(debug_assertions) { 1 } else { lengths.len() };
    let (mut worst, mut checked, mut heard) = (0.0_f64, 0, 0);
    for (number, scenario) in references().iter().enumerate().take(last).skip(first) {
        let mut random = Random(u64::try_from(number).expect("a few"));
        for (blocks, block) in &lengths[..taken] {
            let out = render(&mut engine(scenario), scenario, || block(&mut random));
            worst = worst.at_least(within(scenario, &out, &format!("scenario {number} {blocks}")));
        }
        checked += scenario.outputs.len();
        assert!(worst > 0.0, "scenario {number}");
        heard += scenario
            .outputs
            .iter()
            .filter(|(_, exact, _)| exact.abs() > 1e-3)
            .count();
    }
    println!(
        "scenarios {first} to {}: {checked} outputs, the worst {worst:.3} of its bound",
        last - 1
    );
    assert!(
        checked > 80 * (last - first) && 5 * heard > checked,
        "{heard} of {checked} heard"
    );
}

#[test]
fn tremolos_and_biases_agree_with_the_exact_signal() {
    scenarios_agree(0, 7);
}

#[test]
fn vibratos_that_rise_agree_with_the_exact_signal() {
    scenarios_agree(7, 13);
}

#[test]
fn glides_agree_with_the_exact_signal() {
    scenarios_agree(13, 19);
}

#[test]
fn moving_rates_agree_with_the_exact_signal() {
    scenarios_agree(19, 24);
}

#[test]
fn levels_and_pitches_that_move_together_agree_with_the_exact_signal() {
    scenarios_agree(24, 32);
}

#[test]
fn notes_with_silences_between_them_agree_with_the_exact_signal() {
    scenarios_agree(32, 38);
}

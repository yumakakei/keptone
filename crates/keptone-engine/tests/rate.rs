// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! A voice's pitch and its operators' levels at 44.1, 48, 96 and 192 kHz
//! (docs/MATH.md §0.3, §16): scenarios of a part and its input, every event on
//! the grid of 1/300 s that the four rates share, rendered through the engine
//! at each rate; each voice's pitch envelope's level, its stage and the instant
//! at which its piece began, the LFO's wave and fade, and the pitches of OP1 in
//! the ratio mode and OP2 in the fixed mode, read through the voice's probes at
//! the sample and, where no event acts there, a sample ahead of the voice's
//! last; and OP1's and OP2's levels, their envelopes' stages and the instants at
//! which their pieces began, where the rates' key holds still and where the
//! pitch envelope moves it and the engine drives the envelopes over each sample:
//! against the exact values that `scripts/rate_references.py` computes at each
//! rate's own samples, within the bounds that it follows from keptone-engine's
//! documented errors (`tests/data/rate.txt`); and the rates against one another
//! at the instants that they share, within the sum of their bounds.

use std::collections::BTreeMap;

use keptone_engine::eg::envelope::Stage;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind};
use keptone_engine::time::Instant;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Mode, Value as Parameter, Wave};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The grid's instants a second.
const GRID: u64 = 300;

/// A scenario of the references: whether it checks the levels or the pitch,
/// its head, its events at steps of the grid, and each rate's checks.
struct Scenario {
    levels: bool,
    head: Vec<f64>,
    events: Vec<(u64, Kind)>,
    rates: Vec<(u64, Vec<Vec<f64>>)>,
}

/// A whole number that a binary64 of the references holds.
fn integer(x: f64) -> u64 {
    x.to_string().parse().expect("a whole number")
}

/// A key that a binary64 of the references holds.
fn key(x: f64) -> Key {
    Key::new(u8::try_from(integer(x)).expect("a key")).expect("a key")
}

/// An event of the references: its kind's name and its numbers after its step.
fn kind(name: &str, x: &[f64]) -> Kind {
    match name {
        "on" => Kind::NoteOn {
            channel: 0,
            key: key(x[0]),
            velocity: x[1],
            id: None,
        },
        "off" => Kind::NoteOff {
            channel: 0,
            key: key(x[0]),
            id: None,
        },
        "wheel" => Kind::Controller {
            channel: 0,
            controller: Controller::Wheel,
            position: x[0],
        },
        "bend" => Kind::Bend {
            channel: 0,
            position: x[0],
        },
        "per-note" => Kind::PerNote {
            channel: 0,
            key: key(x[0]),
            id: None,
            keys: x[1],
        },
        "tune" => Kind::MasterTune { cents: x[0] },
        "foot" => Kind::Portamento {
            channel: 0,
            on: x[0] != 0.0,
        },
        _ => panic!("an event of no kind: {name}"),
    }
}

/// The references' scenarios.
fn references() -> Vec<Scenario> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    let mut scenarios: Vec<Scenario> = Vec::new();
    for line in include_str!("data/rate.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut words = line.split(' ');
        let name = words.next().expect("a name");
        let x: Vec<f64> = words.map(number).collect();
        if name == "scenario" || name == "levels" {
            scenarios.push(Scenario {
                levels: name == "levels",
                head: x,
                events: Vec::new(),
                rates: Vec::new(),
            });
            continue;
        }
        let scenario = scenarios.last_mut().expect("a scenario first");
        match name {
            "rate" => scenario.rates.push((integer(x[0]), Vec::new())),
            "check" | "level" => scenario.rates.last_mut().expect("a rate first").1.push(x),
            _ => scenario.events.push((integer(x[0]), kind(name, &x[1..]))),
        }
    }
    scenarios
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// The part of a scenario's head: VOICE INIT with its pitch envelope, its LFO,
/// its PMS and TRANSPOSE, OP1's DETUNE, OP2 in the fixed mode, every operator
/// released at R4 = 1 so that no voice ends within the scenario, and its bend,
/// modulation wheel and portamento.
fn part(head: &[f64]) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.pitch_envelope.rates = [value(head[1]), value(head[2]), value(head[3]), value(head[4])];
    voice.pitch_envelope.levels = [value(head[5]), value(head[6]), value(head[7]), value(head[8])];
    voice.lfo.speed = value(head[9]);
    voice.lfo.delay = value(head[10]);
    voice.lfo.wave = Wave::from_step(u8::try_from(integer(head[11])).expect("a step")).expect("a wave");
    voice.lfo.sync = head[12] != 0.0;
    voice.lfo.pitch_depth = value(head[13]);
    voice.pitch_sensitivity = value(head[14]);
    voice.transpose = value(head[15]);
    voice.operators[0].detune = value(head[16]);
    let fixed = &mut voice.operators[1];
    fixed.mode = Mode::Fixed;
    fixed.coarse = value(head[17]);
    fixed.fine = value(head[18]);
    fixed.detune = value(head[19]);
    for operator in &mut voice.operators {
        operator.envelope.rates[3] = value(1.0);
    }
    let function = &mut part.function;
    function.pitch_bend_range = value(head[20]);
    function.pitch_bend_step = value(head[21]);
    function.modulation_wheel.range = value(head[22]);
    function.portamento_time = value(head[23]);
    part
}

/// An engine at a rate for a scenario: the settings at their defaults but for
/// M3's three (DESIGN §16) and the scenario's `lfo.scope`.
fn engine(head: &[f64], rate: u64) -> Engine {
    let mut settings = Settings::new();
    let changes = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
        (
            "lfo.scope",
            Value::Choice(u8::try_from(integer(head[0])).expect("a scope")),
        ),
    ];
    for (name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let rate = f64::from(u32::try_from(rate).expect("a rate"));
    Engine::new(&settings, rate, &[part(head)]).expect("an engine")
}

/// Renders the samples from the engine's next through `to`, the events at their
/// samples.
fn render_to(engine: &mut Engine, events: &[(u64, Kind)], to: u64) {
    let first = engine.sample();
    if to < first {
        return;
    }
    let within: Vec<Event> = events
        .iter()
        .filter(|(at, _)| (first..=to).contains(at))
        .map(|&(at, kind)| Event {
            offset: u32::try_from(at - first).expect("a short block"),
            kind,
        })
        .collect();
    let length = usize::try_from(to + 1 - first).expect("a short block");
    let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
    engine.render(&within, &mut [], &mut [&mut left, &mut right]);
}

/// A stage as the references number it.
fn stage_number(stage: Stage) -> f64 {
    match stage {
        Stage::Segment(segment) => f64::from(segment),
        Stage::Held => 4.0,
        Stage::Resting => 5.0,
    }
}

/// A count of samples below 2³² as a binary64.
fn real(samples: u64) -> f64 {
    f64::from(u32::try_from(samples).expect("a short scenario"))
}

/// What a check reads of a voice: its values and their bounds, the instant at
/// which its pitch envelope's piece began in samples, and the reference's
/// values, each a NaN bound where it is not compared: the pitch envelope's
/// level, the piece's start, the wave, the fade and the two pitches.
#[derive(Debug, Clone, Copy)]
struct Read {
    values: [f64; 6],
    references: [f64; 6],
    bounds: [f64; 6],
}

/// The names of what a check reads, for the messages.
const NAMES: [&str; 6] = [
    "the pitch envelope's level",
    "the piece's start",
    "the wave",
    "the fade",
    "OP1's pitch",
    "OP2's pitch",
];

/// A check against the voice in its slot at its sample: its stage where the
/// reference gives one, and each value within its bound, but for the binary64
/// nearest to the exact value that the reference gives, within u/2 of it, and
/// the subtraction's rounding, u of the reference's magnitude for both; gives
/// what it read and each value's error over its bound. The piece's start is
/// compared in samples, the engine's instant a whole sample and a fraction, so
/// that their difference loses nothing to its magnitude.
fn read(engine: &Engine, x: &[f64], label: &str) -> (Read, [f64; 6]) {
    let at = Instant::at(integer(x[0]));
    let slot = usize::try_from(integer(x[1])).expect("a slot");
    let context = engine.context(0).expect("a part");
    let voice = engine.voice(0, slot).expect("a voice");
    let controls = voice.controls(at, &context).expect("a note");
    let first = voice.probe(0, at, &context).expect("a probe");
    let second = voice.probe(1, at, &context).expect("a probe");
    if !x[4].is_nan() {
        assert_eq!(
            stage_number(controls.pitch_stage),
            x[4],
            "{label}: the pitch envelope's stage"
        );
    }
    let since = controls.pitch_since;
    let start = (real(since.sample()) - x[5]) + since.fraction() + x[5];
    let read = Read {
        values: [
            controls.pitch_envelope,
            start,
            controls.wave,
            controls.fade,
            first.pitch,
            second.pitch,
        ],
        references: [x[2], x[5], x[7], x[9], x[11], x[13]],
        bounds: [x[3], x[6], x[8], x[10], x[12], x[14]],
    };
    let mut ratios = [0.0; 6];
    for (k, ratio) in ratios.iter_mut().enumerate() {
        let (value, reference, bound) = (read.values[k], read.references[k], read.bounds[k]);
        if bound.is_nan() {
            continue;
        }
        let difference = if k == 1 {
            ((real(since.sample()) - reference) + since.fraction()).abs()
        } else {
            (value - reference).abs()
        };
        let bound = bound + U * reference.abs();
        assert!(
            difference <= bound,
            "{label}: {}: {value:e} against {reference:e}, {difference:e} > {bound:e}",
            NAMES[k]
        );
        if bound > 0.0 {
            *ratio = difference / bound;
        }
    }
    (read, ratios)
}

/// The rates against one another at the instants of the grid that a scenario's
/// checks share: the exact values are the same there, the piece's start in
/// seconds, so that the engine's values at two rates lie within the sum of
/// their two bounds of each other; gives how many values it compared.
fn compare_rates(number: usize, shared: &BTreeMap<(u64, usize), Vec<(u64, Read)>>) -> usize {
    let mut pairs = 0;
    for ((step, slot), reads) in shared {
        for (k, (a_rate, a)) in reads.iter().enumerate() {
            for (b_rate, b) in &reads[k + 1..] {
                let (a_rate, b_rate) = (real(*a_rate), real(*b_rate));
                for q in 0..6 {
                    if a.bounds[q].is_nan() || b.bounds[q].is_nan() {
                        continue;
                    }
                    let (scale_a, scale_b) = if q == 1 { (a_rate, b_rate) } else { (1.0, 1.0) };
                    let (exact_a, exact_b) = (a.references[q] / scale_a, b.references[q] / scale_b);
                    assert!(
                        (exact_a - exact_b).abs() <= 4.0 * U * exact_a.abs(),
                        "scenario {number}, step {step}, slot {slot}: the references of {}",
                        NAMES[q]
                    );
                    let difference = (a.values[q] / scale_a - b.values[q] / scale_b).abs();
                    let bound = (a.bounds[q] + U * a.references[q].abs()) / scale_a
                        + (b.bounds[q] + U * b.references[q].abs()) / scale_b
                        + 4.0 * U * exact_a.abs();
                    assert!(
                        difference <= bound,
                        "scenario {number}, step {step}, slot {slot}: {} at {a_rate} and {b_rate} Hz, {difference:e} > {bound:e}",
                        NAMES[q]
                    );
                    pairs += 1;
                }
            }
        }
    }
    pairs
}

/// The references' scenarios from `first` up to `last` at every rate: each
/// check against the engine, then the rates against one another; asserts
/// that each part of the references is compared, and prints the worst error
/// of each value over its bound.
fn scenarios_agree(first: usize, last: usize) {
    let (mut checked, mut ahead, mut pairs, mut worst) = (0, 0, 0, [0.0_f64; 6]);
    let pitch: Vec<Scenario> = references().into_iter().filter(|scenario| !scenario.levels).collect();
    for (number, scenario) in pitch.iter().enumerate().take(last).skip(first) {
        // What each rate read at the instants of the grid, by step and slot.
        let mut shared: BTreeMap<(u64, usize), Vec<(u64, Read)>> = BTreeMap::new();
        for (rate, checks) in &scenario.rates {
            let mut engine = engine(&scenario.head, *rate);
            let events: Vec<(u64, Kind)> = scenario
                .events
                .iter()
                .map(|&(step, kind)| (step * rate / GRID, kind))
                .collect();
            for x in checks {
                let sample = integer(x[0]);
                let label = format!("scenario {number} at {rate} Hz, sample {sample}, slot {}", x[1]);
                // Where no event acts at the sample, the voice read a sample
                // ahead of its last, its pitch envelope taken there through
                // the ends between, as the probes say.
                if sample > engine.sample() && !events.iter().any(|(at, _)| *at == sample) {
                    render_to(&mut engine, &events, sample - 1);
                    read(&engine, x, &format!("{label}, read ahead"));
                    ahead += 1;
                }
                render_to(&mut engine, &events, sample);
                let (read, ratios) = read(&engine, x, &label);
                for (worst, ratio) in worst.iter_mut().zip(ratios) {
                    *worst = worst.max(ratio);
                }
                checked += 1;
                if (sample * GRID).is_multiple_of(*rate) {
                    let slot = usize::try_from(integer(x[1])).expect("a slot");
                    shared
                        .entry((sample * GRID / rate, slot))
                        .or_default()
                        .push((*rate, read));
                }
            }
        }
        pairs += compare_rates(number, &shared);
    }
    println!(
        "scenarios {first} to {}: {checked} checks, {ahead} of them read ahead too, {pairs} values compared between rates",
        last - 1
    );
    for (name, worst) in NAMES.iter().zip(worst) {
        println!("  {name}: the worst {worst:.3} of its bound");
    }
    assert!(
        checked > 800 && ahead > 200 && pairs > 4000,
        "{checked} checks, {ahead} read ahead, {pairs} pairs"
    );
}

#[test]
fn the_designed_scenarios_agree_at_every_rate() {
    scenarios_agree(0, 3);
}

#[test]
fn the_designed_scenarios_agree_at_every_rate_with_each_voice_s_lfo() {
    scenarios_agree(3, 6);
}

#[test]
fn drawn_scenarios_agree_at_every_rate() {
    scenarios_agree(6, 9);
}

#[test]
fn more_drawn_scenarios_agree_at_every_rate() {
    scenarios_agree(9, 12);
}

/// The part of a level scenario's head: VOICE INIT with its pitch envelope and
/// TRANSPOSE, OP1's and OP2's envelopes, rate scalings, output levels and
/// velocity sensitivities, and OP3, the other carrier of algorithm 1, at
/// output level 99 and released at R4 = 1, so that no voice ends within the
/// scenario.
fn level_part(head: &[f64]) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.pitch_envelope.rates = [value(head[3]), value(head[4]), value(head[5]), value(head[6])];
    voice.pitch_envelope.levels = [value(head[7]), value(head[8]), value(head[9]), value(head[10])];
    voice.transpose = value(head[11]);
    for (k, x) in [&head[12..23], &head[23..34]].into_iter().enumerate() {
        let operator = &mut voice.operators[k];
        operator.envelope.rates = [value(x[0]), value(x[1]), value(x[2]), value(x[3])];
        operator.envelope.levels = [value(x[4]), value(x[5]), value(x[6]), value(x[7])];
        operator.rate_scaling = value(x[8]);
        operator.output_level = value(x[9]);
        operator.velocity_sensitivity = value(x[10]);
    }
    let keeper = &mut voice.operators[2];
    keeper.output_level = value(99.0);
    keeper.envelope.rates[3] = value(1.0);
    part
}

/// An engine at a rate for a level scenario: the settings at their defaults
/// but for M3's three (DESIGN §16), the scenario's `scaling.rate_key` and its
/// `eg.rate_law`.
fn level_engine(head: &[f64], rate: u64) -> Engine {
    let mut settings = Settings::new();
    let changes = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
        (
            "scaling.rate_key",
            Value::Choice(u8::try_from(integer(head[1])).expect("a key")),
        ),
        (
            "eg.rate_law",
            Value::Choice(u8::try_from(integer(head[2])).expect("a law")),
        ),
    ];
    for (name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let rate = f64::from(u32::try_from(rate).expect("a rate"));
    Engine::new(&settings, rate, &[level_part(head)]).expect("an engine")
}

/// What a level check reads of OP1 and OP2: each operator's level (−∞ where it
/// is silent) and the instant at which its envelope's piece began, in samples,
/// with the references' values and their bounds, NaN where they are not
/// compared.
#[derive(Debug, Clone, Copy)]
struct Levels {
    values: [f64; 4],
    references: [f64; 4],
    bounds: [f64; 4],
}

/// A level check against the voice in its slot at its sample: for OP1 and OP2
/// the stage where the reference gives one, the level within its bound, None
/// where the reference has it silent, and the instant at which the envelope's
/// piece began within its bound, but for the reference's binary64 and the
/// subtraction, u of the reference's magnitude; gives what it read and each
/// value's error over its bound.
fn read_levels(engine: &Engine, x: &[f64], label: &str) -> (Levels, [f64; 4]) {
    let at = Instant::at(integer(x[0]));
    let slot = usize::try_from(integer(x[1])).expect("a slot");
    let context = engine.context(0).expect("a part");
    let voice = engine.voice(0, slot).expect("a voice");
    let mut read = Levels {
        values: [0.0; 4],
        references: [0.0; 4],
        bounds: [f64::NAN; 4],
    };
    let mut ratios = [0.0; 4];
    for k in 0..2 {
        let y = &x[2 + 5 * k..7 + 5 * k];
        let probe = voice.probe(k, at, &context).expect("a probe");
        let name = format!("{label}: OP{}", k + 1);
        if !y[2].is_nan() {
            assert_eq!(stage_number(probe.stage), y[2], "{name}'s stage");
        }
        if y[0] == f64::NEG_INFINITY {
            if !y[1].is_nan() {
                assert_eq!(probe.level, None, "{name}'s level");
            }
        } else if !y[1].is_nan() {
            let level = probe
                .level
                .unwrap_or_else(|| panic!("{name}'s level: silent against {:e}", y[0]));
            let (difference, bound) = ((level - y[0]).abs(), y[1] + U * y[0].abs());
            assert!(
                difference <= bound,
                "{name}'s level: {level:e} against {:e}, {difference:e} > {bound:e}",
                y[0]
            );
            read.values[2 * k] = level;
            read.references[2 * k] = y[0];
            read.bounds[2 * k] = y[1];
            if bound > 0.0 {
                ratios[2 * k] = difference / bound;
            }
        }
        if !y[4].is_nan() {
            let since = probe.since;
            let difference = ((real(since.sample()) - y[3]) + since.fraction()).abs();
            let bound = y[4] + U * y[3].abs();
            assert!(
                difference <= bound,
                "{name}'s piece's start: {difference:e} > {bound:e}"
            );
            read.values[2 * k + 1] = (real(since.sample()) - y[3]) + since.fraction() + y[3];
            read.references[2 * k + 1] = y[3];
            read.bounds[2 * k + 1] = y[4];
            if bound > 0.0 {
                ratios[2 * k + 1] = difference / bound;
            }
        }
    }
    (read, ratios)
}

/// The names of what a level check reads, for the messages.
const LEVEL_NAMES: [&str; 4] = [
    "OP1's level",
    "OP1's piece's start",
    "OP2's level",
    "OP2's piece's start",
];

/// The references' level scenarios, driven or still, at every rate: each check
/// against the engine, then the rates against one another at the instants of
/// the grid that they share, the levels and, in seconds, the pieces' starts;
/// asserts that each part of the references is compared, and prints the worst
/// error of each value over its bound.
fn levels_agree(driven: bool) {
    let (mut checked, mut pairs, mut worst) = (0, 0, [0.0_f64; 4]);
    let levels: Vec<Scenario> = references()
        .into_iter()
        .filter(|scenario| scenario.levels && (scenario.head[0] != 0.0) == driven)
        .collect();
    for (number, scenario) in levels.iter().enumerate() {
        let mut shared: BTreeMap<(u64, usize), Vec<(u64, Levels)>> = BTreeMap::new();
        for (rate, checks) in &scenario.rates {
            let mut engine = level_engine(&scenario.head, *rate);
            let events: Vec<(u64, Kind)> = scenario
                .events
                .iter()
                .map(|&(step, kind)| (step * rate / GRID, kind))
                .collect();
            for x in checks {
                let sample = integer(x[0]);
                render_to(&mut engine, &events, sample);
                let label = format!("level scenario {number} at {rate} Hz, sample {sample}, slot {}", x[1]);
                let (read, ratios) = read_levels(&engine, x, &label);
                for (worst, ratio) in worst.iter_mut().zip(ratios) {
                    *worst = worst.max(ratio);
                }
                checked += 1;
                if (sample * GRID).is_multiple_of(*rate) {
                    let slot = usize::try_from(integer(x[1])).expect("a slot");
                    shared
                        .entry((sample * GRID / rate, slot))
                        .or_default()
                        .push((*rate, read));
                }
            }
        }
        for ((step, slot), reads) in &shared {
            for (k, (a_rate, a)) in reads.iter().enumerate() {
                for (b_rate, b) in &reads[k + 1..] {
                    let (a_rate, b_rate) = (real(*a_rate), real(*b_rate));
                    for q in 0..4 {
                        if a.bounds[q].is_nan() || b.bounds[q].is_nan() {
                            continue;
                        }
                        let (scale_a, scale_b) = if q % 2 == 1 { (a_rate, b_rate) } else { (1.0, 1.0) };
                        let (exact_a, exact_b) = (a.references[q] / scale_a, b.references[q] / scale_b);
                        assert!(
                            (exact_a - exact_b).abs() <= 4.0 * U * exact_a.abs(),
                            "level scenario {number}, step {step}, slot {slot}: the references of {}",
                            LEVEL_NAMES[q]
                        );
                        let difference = (a.values[q] / scale_a - b.values[q] / scale_b).abs();
                        let bound = (a.bounds[q] + U * a.references[q].abs()) / scale_a
                            + (b.bounds[q] + U * b.references[q].abs()) / scale_b
                            + 4.0 * U * exact_a.abs();
                        assert!(
                            difference <= bound,
                            "level scenario {number}, step {step}, slot {slot}: {} at {a_rate} and {b_rate} Hz, {difference:e} > {bound:e}",
                            LEVEL_NAMES[q]
                        );
                        pairs += 1;
                    }
                }
            }
        }
    }
    println!("level scenarios, driven {driven}: {checked} checks, {pairs} values compared between rates");
    for (name, worst) in LEVEL_NAMES.iter().zip(worst) {
        println!("  {name}: the worst {worst:.3} of its bound");
    }
    assert!(checked > 800 && pairs > 2000, "{checked} checks, {pairs} pairs");
}

#[test]
fn levels_whose_rates_key_holds_still_agree_at_every_rate() {
    levels_agree(false);
}

#[test]
fn levels_that_a_moving_rates_key_drives_agree_at_every_rate() {
    levels_agree(true);
}

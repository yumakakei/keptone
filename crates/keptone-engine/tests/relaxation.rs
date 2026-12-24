// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The relaxation's integration (docs/MATH.md §9.6, §16): renders of one
//! voice at 48 kHz whose feedback lags, at `feedback.substep_factor` 2, its
//! default, 4 and 8, on patches whose loop gain runs from below
//! `feedback.relaxation_onset` to beyond `feedback.max_substeps`'s reach,
//! self-loops and the loops of algorithms 4 and 6: the output of the operator
//! that the feedback leaves converges at order 2, and the default's error,
//! against a render with many times its substeps, lies within the
//! extrapolation of its doublings through h⁴. Below the onset, where the
//! operator takes the delay-free solution, the renders lie within their
//! roundings of each other.

mod common;

use common::roundings::{assert_renders, between_voices, differ};
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Engine, Event, Key, Kind};
use keptone_math::{MinMax, exp2};
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter};

/// The engine's rate.
const RATE: f64 = 48_000.0;

/// Settings at their defaults but for point samples at the host's rate, with
/// neither the band-limited form's series nor the discontinuities' residuals, and
/// for some changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    let plain = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
    ];
    for &(name, value) in plain.iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A voice whose feedback the renders integrate.
struct Case {
    /// Where its loop gain lies.
    label: &'static str,
    /// Its algorithm, from VOICE INIT.
    algorithm: u8,
    /// FB.
    feedback: f64,
    /// Every operator's output level.
    output_level: f64,
    /// Settings changed beside `feedback.substep_factor`.
    changes: &'static [(&'static str, Value)],
    /// The operator that the feedback leaves, by its index, OP1's 0.
    leaving: usize,
    /// The samples rendered from key 60's onset.
    samples: usize,
    /// The reference's factor.
    reference: u64,
}

/// A case's part.
fn played(case: &Case) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(case.algorithm).expect("an algorithm");
    voice.feedback = value(case.feedback);
    for operator in &mut voice.operators {
        operator.output_level = value(case.output_level);
    }
    part
}

/// The output of the operator that the feedback leaves at each sample of the
/// case's render of key 60 at a factor.
fn render(case: &Case, factor: u64) -> Vec<f64> {
    let mut changes = case.changes.to_vec();
    changes.push(("feedback.substep_factor", Value::Integer(factor)));
    let mut engine = Engine::new(&settings(&changes), RATE, &[played(case)]).expect("an engine");
    let key = Key::new(60).expect("a key");
    let mut outputs = Vec::with_capacity(case.samples);
    for n in 0..case.samples {
        let start = Event {
            offset: 0,
            kind: Kind::NoteOn {
                channel: 0,
                key,
                velocity: 127.0,
                id: None,
            },
        };
        let events = if n == 0 { vec![start] } else { Vec::new() };
        let (mut left, mut right) = ([0.0], [0.0]);
        engine.render(&events, &mut [], &mut [&mut left, &mut right]);
        let voice = engine.voice(0, 0).expect("a voice");
        outputs.push(voice.outputs()[case.leaving]);
    }
    outputs
}

/// The largest magnitude of a combination of two renders, sample by sample.
fn largest(a: &[f64], b: &[f64], combined: impl Fn(f64, f64) -> f64) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| combined(x, y).abs())
        .fold(0.0, f64::at_least)
}

/// Renders a case at the default factor, 2, at 4, 8 and 16 and at its
/// reference's, and asserts the order and the default's error.
///
/// Where a sample's render at substeps of length h is
/// R + Ch² + Dh⁴ + Eh⁶ + O(h⁸), R the equation's solution there, each
/// doubling divides the error by 4(1 + x)/(1 + x/4) to first order in
/// x = Dh²/C, which tends to 4 as x quarters at each doubling. The test takes
/// each ratio between the largest errors of two renders against the reference
/// within 2^±0.3 of 4, which the h⁴ term's share at the default's substeps
/// where β lies well above 1 still moves by up to 2^0.23 (4.62 at β 6.3), and
/// the last, from factor 8 to 16, within 2^±0.1. The reference's substeps are
/// k/2 times shorter than the default's, its own error some (2/k)² of the
/// default's and (16/k)² of the last render's, which moves the last ratio by
/// less than 2 %.
///
/// The doublings' differences d₁ = R(h) − R(h/2), d₂ = R(h/2) − R(h/4) and
/// d₃ = R(h/4) − R(h/8) give the default's error by Richardson's elimination
/// of the h², h⁴ and h⁶ terms, within O(h⁸):
/// R(h) − R = (4/3)d₁ − (16/45)(d₁ − 4d₂) + (64/2835)((d₁ − 4d₂) − 16(d₂ − 4d₃)).
/// Its largest lies within the sum of the three terms' largest, and the
/// reference's error within twice its share of that bound.
fn converges(case: &Case) {
    let renders = [2, 4, 8, 16].map(|factor| render(case, factor));
    let reference = render(case, case.reference);
    let errors = renders
        .each_ref()
        .map(|render| largest(render, &reference, |a, b| a - b));
    for (k, pair) in errors.windows(2).enumerate() {
        let ratio = pair[0] / pair[1];
        let within = if k == 2 { 0.1 } else { 0.3 };
        assert!(
            (exp2(2.0 - within)..exp2(2.0 + within)).contains(&ratio),
            "{}: the errors {errors:?}, a ratio of {ratio}",
            case.label
        );
    }
    let terms = (0..case.samples).fold([0.0_f64; 3], |largest, n| {
        let [first, second, third] = [0, 1, 2].map(|k| renders[k][n] - renders[k + 1][n]);
        let fourth = first - 4.0 * second;
        let sixth = fourth - 16.0 * (second - 4.0 * third);
        [
            largest[0].at_least(first.abs()),
            largest[1].at_least(fourth.abs()),
            largest[2].at_least(sixth.abs()),
        ]
    });
    let share = 2.0 / f64::from(u32::try_from(case.reference).expect("a factor"));
    let bound =
        (4.0 / 3.0 * terms[0] + 16.0 / 45.0 * terms[1] + 64.0 / 2835.0 * terms[2]) * (1.0 + 2.0 * share * share);
    assert!(
        errors[0] <= bound,
        "{}: the default's error {} beyond {bound:e}",
        case.label,
        errors[0]
    );
}

#[test]
fn below_the_onset_no_factor_changes_a_render() {
    // β 0.79: the delay-free solution, which takes no substeps.
    let case = Case {
        label: "FB 7 at OL 75",
        algorithm: 1,
        feedback: 7.0,
        output_level: 75.0,
        changes: &[],
        leaving: 5,
        samples: 960,
        reference: 64,
    };
    let renders = [1, 2, 4, 8].map(|factor| render(&case, factor));
    let configuration = Configuration::new(&settings(&[]), RATE).expect("a configuration");
    let bound = between_voices([&played(&case).patch.voice], &configuration, 960);
    for render in &renders[1..] {
        assert_renders(render, &renders[0], bound, case.label);
    }
}

#[test]
fn a_self_loop_converges_at_order_2_from_the_onset_on() {
    // A self-loop on OP6 at FB 7, κ 1/2: β 0.93, 1.57, 2.9 and 6.3 at OL 77,
    // 83, 90 and 99, one substep a sample at the fewest that keep the roots
    // unique but at 6.3, which takes two at 48 kHz.
    for (label, output_level) in [("β 0.93", 77.0), ("β 1.57", 83.0), ("β 2.9", 90.0), ("β 6.3", 99.0)] {
        converges(&Case {
            label,
            algorithm: 1,
            feedback: 7.0,
            output_level,
            changes: &[],
            leaving: 5,
            samples: 960,
            reference: 256,
        });
    }
}

#[test]
fn a_self_loop_converges_at_order_2_beyond_max_substeps_s_reach() {
    // β 6.3 with `feedback.max_substeps` at 1, below the two that the roots
    // need; and FB 12, beyond its scale, κ 16: β 201, which needs 69 substeps
    // against the default's 64.
    converges(&Case {
        label: "β 6.3 at max_substeps 1",
        algorithm: 1,
        feedback: 7.0,
        output_level: 99.0,
        changes: &[("feedback.max_substeps", Value::Integer(1))],
        leaving: 5,
        samples: 960,
        reference: 256,
    });
    converges(&Case {
        label: "β 201",
        algorithm: 1,
        feedback: 12.0,
        output_level: 99.0,
        changes: &[],
        leaving: 5,
        samples: 60,
        reference: 128,
    });
}

#[test]
fn the_loops_converge_at_order_2() {
    // The loops of algorithms 4 and 6 at FB 7 and OL 90: loop gains of 96 and
    // 17, which take 33 and 6 substeps a sample at the fewest.
    for (label, algorithm, leaving) in [("algorithm 4", 4, 3), ("algorithm 6", 6, 4)] {
        converges(&Case {
            label,
            algorithm,
            feedback: 7.0,
            output_level: 90.0,
            changes: &[],
            leaving,
            samples: 120,
            reference: 128,
        });
    }
}

#[test]
fn a_loop_s_render_does_not_depend_on_a_cap_that_it_does_not_reach() {
    // Algorithm 4's loop at FB 4.06 and OL 80, whose loop gain reaches 0.95, lags
    // and takes one substep a sample at the fewest and 8 at a factor of 8, all that
    // `feedback.max_substeps` at 1 leaves room for, and an eighth of what it does at
    // 8: the renders are of one signal, each voice's record holding the loop's three
    // operators' values at every substep whatever the cap.
    let case = |changes: &'static [(&'static str, Value)]| Case {
        label: "algorithm 4",
        algorithm: 4,
        feedback: 4.06,
        output_level: 80.0,
        changes,
        leaving: 3,
        samples: 960,
        reference: 128,
    };
    let [low, high] = [
        case(&[("feedback.max_substeps", Value::Integer(1))]),
        case(&[("feedback.max_substeps", Value::Integer(8))]),
    ];
    let configuration = Configuration::new(&settings(&[]), RATE).expect("a configuration");
    let bound = between_voices([&played(&low).patch.voice], &configuration, 960);
    let renders = [&low, &high].map(|case| render(case, 8));
    assert_renders(&renders[0], &renders[1], bound, low.label);
    // The substeps count: at a factor of 1 the render is another.
    assert!(differ(&render(&high, 1), &renders[1], 1000.0 * bound));
}

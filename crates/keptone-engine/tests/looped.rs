// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A self-loop's delay-free solution under the kernels of docs/MATH.md §10.8:
//! a steady tone, its phase moving by D turns a sample and its gain and β
//! standing still, averaged by ADAA-1's box or ADAA-2's tent about each
//! instant, against g Σ aₙ(β) sincʳ(nD) sin 2πnθ, the series of its Kapteyn
//! coefficients (§9.5) weighted by the kernel's response at each harmonic,
//! which `scripts/looped_references.py` computes with mpmath at the tones'
//! instants (`tests/data/looped.txt`), within a bound from rounding analysis,
//! under the relaxation and under clamp, β of either sign; and the same tones'
//! band-limited form at the kernel's stamp (§10.8), whose series drops or
//! tapers the average's harmonics above the taper's start alone, within the
//! tail of the series beyond it of the average; and a self-loop that another
//! operator modulates, which keeps the average of its point form.

use std::sync::OnceLock;

use keptone_engine::compile::FeedbackEdge;
use keptone_engine::configuration::Configuration;
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Jump, Kapteyn, Memory, Plan, Recorded};
use keptone_engine::time::Instant;
use keptone_math::MinMax;
use keptone_math::kapteyn::{Table, tail_bound};
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::settings::{self, Settings, Value};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// 2π.
const TAU: f64 = std::f64::consts::TAU;

/// The lines of the references, each number from its hexadecimal bits.
fn rows() -> Vec<Vec<f64>> {
    include_str!("data/looped.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split(' ')
                .map(|word| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits")))
                .collect()
        })
        .collect()
}

/// The configuration's feedback settings under a model, by its index in
/// `feedback.model`, the band-limited form's `feedback.series_beta_max` at its
/// default 0.8 or at 0.
fn configuration(model: u8, series: bool) -> Configuration {
    let mut settings = Settings::new();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        (
            "feedback.series_beta_max",
            Value::Number(if series { 0.8 } else { 0.0 }),
        ),
        ("feedback.model", Value::Choice(model)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    Configuration::new(&settings, 48_000.0).expect("a configuration")
}

/// A bound of a steady self-loop's average against its exact value, the
/// engine's binary64 β and its exact inputs given (MATH §10.8):
///
/// - each instant's Θ, the solver's within 4u·max(1, |Φ|)/(1 − |β| cos Θ)
///   radians of the root (`feedback::point`), |Φ| ≤ π, so within
///   2u/(1 − |β|) turns, and its offset from Φ and x = θ + that offset each
///   rounding within u/2: eΘ = 2u/(1 − |β|) + u turns; moving a sample's
///   ends by eΘ moves Φ = Θ − β sin Θ along the sample by at most
///   2π(1 + |β|)eΘ and sin Θ by at most 1/(1 − |β|) times that, and the
///   kernel's weights sum to 1;
/// - the sides' rounding at their inputs, `adaa::kepler_side`'s: where
///   β cos σ < 0 the box within u(5.92 + 9.10|β|)/D + 2u and the slope within
///   u(12.2 + 44.8|β| + 13.0β²)/D² + 6.3u, D ≥ 1 − |β|, and elsewhere, near
///   the cusp, the box within 23.1u and the slope within 195u, so within the
///   larger of the two everywhere; ADAA-2's tent takes
///   half of each box and each slope over 2π, and its sum, difference,
///   division by 2π and fused step round by at most 3u and 2u of the slopes'
///   size over 2π, which C's terms bound by (π/(2D²))(0.88 + 1.14|β| +
///   0.67β²) (|S′| ≤ 0.44, |(1 − S(2δ))/δ| ≤ 0.7); ADAA-1 takes one box;
/// - and the product with g, u of the result.
fn bound(order: f64, beta: f64, gain: f64, expected: f64) -> f64 {
    let magnitude = beta.abs();
    let floor = 1.0 - magnitude;
    let at = 2.0 * U / floor + U;
    let inputs = TAU * (1.0 + magnitude) * at / floor;
    let box_error = (U * 9.10_f64.mul_add(magnitude, 5.92) / floor + 2.0 * U).at_least(23.1 * U);
    let kernel = if order >= 2.0 {
        let slope_error = (U * (13.0 * beta * beta + 44.8_f64.mul_add(magnitude, 12.2)) / (floor * floor) + 6.3 * U)
            .at_least(195.0 * U);
        let slopes =
            std::f64::consts::PI / (2.0 * floor * floor) * (0.67 * beta * beta + 1.14_f64.mul_add(magnitude, 0.88));
        box_error + slope_error / std::f64::consts::PI + 3.0 * U + 2.0 * U * slopes / std::f64::consts::PI
    } else {
        box_error
    };
    gain * (kernel + inputs) + U * expected.abs()
}

#[test]
fn a_steady_self_loop_is_averaged_as_its_weighted_series() {
    let rows = rows();
    let mut worst = (0.0_f64, Vec::new());
    let mut checked = 0;
    let mut index = 0;
    while index < rows.len() {
        let tone = rows[index][..6].to_vec();
        let (order, model, kappa, gain, start, step) = (tone[0], tone[1], tone[2], tone[3], tone[4], tone[5]);
        let lines: Vec<&Vec<f64>> = rows[index..].iter().take_while(|row| row[..6] == tone[..]).collect();
        index += lines.len();
        let model = if model == 0.0 { 0 } else { 2 };
        let configuration = configuration(model, false);
        let feedback = configuration.feedback;
        let kernel = Kernel {
            order: if order >= 2.0 { 2 } else { 1 },
            modulators: true,
        };
        let graph = Graph::new(
            1,
            [Edge {
                from: 0,
                to: 0,
                kind: Kind::Feedback,
            }],
            [0],
        )
        .expect("a self-loop");
        let found = components(&graph);
        let edges = [FeedbackEdge { from: 0, to: 0, kappa }];
        let plan = Plan::aligned(&graph, &found, &edges, kernel, 1);
        let mut memory = Memory::new(1, 1).expect("memory");
        let mut outputs = [0.0; 1];
        // The engine's β, clamped under clamp, as the reference takes it.
        let beta = TAU * (kappa * gain);
        let beta = if model == 2 {
            beta.clamp(-feedback.beta_clamp, feedback.beta_clamp)
        } else {
            beta
        };
        let last = lines.last().map_or(0.0, |row| row[6]);
        let mut m = 0.0;
        while m <= last {
            // The phase at the instant m + j samples after the first, exact.
            let phase = |j: u64| {
                let instant = m + f64::from(u32::try_from(j).expect("a few samples"));
                let x = step.mul_add(instant, start);
                x - x.round_ties_even()
            };
            let recorded = |_: usize, j: u64| {
                let theta = phase(j);
                let middle = theta - 0.5 * step;
                Recorded {
                    after: (theta, gain),
                    before: (theta, gain),
                    step,
                    middle: (middle - middle.round_ties_even(), gain),
                    first: 0.5 * step,
                    ..Recorded::default()
                }
            };
            let sum = plan.averaged(
                &mut memory,
                (Instant::at(0), recorded),
                no_jumps,
                &feedback,
                None,
                &mut outputs,
            );
            if let Some(row) = lines.iter().find(|row| row[6].to_bits() == m.to_bits()) {
                let expected = row[7] + row[8];
                let error = ((sum - row[7]) - row[8]).abs();
                let share = error / bound(order, beta, gain, expected);
                assert!(
                    share <= 1.0,
                    "{tone:?}, instant {m}: {sum:e} against {expected:e}, {share} of the bound"
                );
                if share > worst.0 {
                    worst = (share, row[..7].to_vec());
                }
                checked += 1;
            }
            m += 1.0;
        }
    }
    println!(
        "{checked} averages, the worst {:.3} of its bound at {:?}",
        worst.0, worst.1
    );
    assert_eq!(checked, rows.len());
}

/// The table of the band-limited form at the defaults,
/// `feedback.series_beta_max` 0.8 and `feedback.series_epsilon` 2⁻⁵³, which the
/// engine builds from them too (MATH §9.5).
fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::new(0.8, U).expect("the table of the defaults"))
}

/// A bound of the rounding of the band-limited form under a kernel of order r
/// (`feedback::band_limited`): its coefficients within (2 + 8 + 4.46r + 1)u
/// of themselves, the table's each within 1.2·10⁻¹⁶ of aₙ (MATH §9.5's measure
/// of the defaults' table), their sum within 12.3u|g|/(1 − |β|) and the
/// blend's arithmetic within 3u|g|/(1 − |β|), Σ|gaₙ| ≤ |g|/(1 − |β|).
fn band_bound(order: f64, beta: f64, gain: f64, terms: f64) -> f64 {
    let scale = gain.abs() / (1.0 - beta.abs());
    scale * U * 4.46f64.mul_add(order, 26.3) + gain.abs() * terms * 1.2e-16
}

#[test]
fn a_steady_self_loop_s_band_limited_form_lies_within_its_tail_of_its_average() {
    // With the series at its defaults (MATH §9.5, §10.8), a steady tone's
    // band-limited form, at the kernel's stamp and the frequency D cycles a
    // sample that its phase's increment gives, keeps each harmonic of the
    // average up to Nₜ = max(⌊(1 − τ)/(2|D|)⌋, 1) whole and tapers or drops the
    // others, blended with the average below βₘₐₓ: so it lies within
    // |g| tail_bound(|β|, Nₜ) of the exact average, Σ over n > Nₜ of |aₙ|, and
    // within that, the average's bound and its own roundings' of the average
    // that the kernel takes, where it stands. A stamp half a sample or a sample
    // off would move the fundamental by 2π|D||g| sincʳ D at least where D is
    // not small. The form stands from the second evaluation on, the first one
    // finding κ unlike its memory's, so that it takes the average.
    let rows = rows();
    let (mut changed, mut worst) = (0, 0.0_f64);
    let mut index = 0;
    while index < rows.len() {
        let tone = rows[index][..6].to_vec();
        let (order, model, kappa, gain, start, step) = (tone[0], tone[1], tone[2], tone[3], tone[4], tone[5]);
        let lines: Vec<&Vec<f64>> = rows[index..].iter().take_while(|row| row[..6] == tone[..]).collect();
        index += lines.len();
        let model = if model == 0.0 { 0 } else { 2 };
        let configuration = configuration(model, true);
        let feedback = configuration.feedback;
        let kernel = Kernel {
            order: if order >= 2.0 { 2 } else { 1 },
            modulators: true,
        };
        let graph = Graph::new(
            1,
            [Edge {
                from: 0,
                to: 0,
                kind: Kind::Feedback,
            }],
            [0],
        )
        .expect("a self-loop");
        let found = components(&graph);
        let edges = [FeedbackEdge { from: 0, to: 0, kappa }];
        let plan = Plan::aligned(&graph, &found, &edges, kernel, 1);
        let (mut point_memory, mut series_memory) =
            (Memory::new(1, 1).expect("memory"), Memory::new(1, 1).expect("memory"));
        let mut room = vec![0.0; table().len()];
        let mut outputs = [0.0; 1];
        let beta = TAU * (kappa * gain);
        let beta = if model == 2 {
            beta.clamp(-feedback.beta_clamp, feedback.beta_clamp)
        } else {
            beta
        };
        let nu = step.abs();
        let kept = u64::try_from(lines.len()).expect("a few");
        let edge = (0.5 * (1.0 - feedback.band.taper) / nu).floor().at_least(1.0);
        let tail = gain.abs() * tail_bound(beta.abs(), format!("{edge}").parse().unwrap_or(u64::MAX));
        let terms = (0.5 / nu)
            .floor()
            .at_least(1.0)
            .at_most(f64::from(u32::try_from(table().len()).expect("a few")));
        for m in 0..kept {
            let m = f64::from(u32::try_from(m).expect("a few"));
            let phase = |j: u64| {
                let instant = m + f64::from(u32::try_from(j).expect("a few samples"));
                let x = step.mul_add(instant, start);
                x - x.round_ties_even()
            };
            let recorded = |_: usize, j: u64| {
                let theta = phase(j);
                let middle = theta - 0.5 * step;
                Recorded {
                    after: (theta, gain),
                    before: (theta, gain),
                    step,
                    middle: (middle - middle.round_ties_even(), gain),
                    first: 0.5 * step,
                    frequency: nu,
                    middle_frequency: nu,
                }
            };
            let recorded = (Instant::at(0), recorded);
            let average = plan.averaged(&mut point_memory, recorded, no_jumps, &feedback, None, &mut outputs);
            let series = Some(Kapteyn {
                table: table(),
                room: &mut room,
            });
            let form = plan.averaged(&mut series_memory, recorded, no_jumps, &feedback, series, &mut outputs);
            if m == 0.0 {
                let within = bound(order, beta, gain, average);
                assert!((form - average).abs() <= within, "{tone:?}: the first evaluation");
                continue;
            }
            let exact = lines
                .iter()
                .find(|row| row[6].to_bits() == m.to_bits())
                .map_or(average, |row| row[7] + row[8]);
            let bound = tail + bound(order, beta, gain, exact) + band_bound(order, beta, gain, terms);
            let distance = (form - average).abs();
            assert!(
                distance <= bound,
                "{tone:?}, instant {m}: {form:e} against {average:e}, beyond {bound:e}"
            );
            if form.to_bits() != average.to_bits() {
                changed += 1;
                worst = worst.at_least(distance / bound);
            }
        }
    }
    println!("{changed} forms other than their averages, the worst {worst:.3} of its bound");
    assert!(changed > 400, "{changed} forms other than their averages");
}

#[test]
fn a_self_loop_that_another_operator_modulates_keeps_its_averaged_point_form() {
    // Operator 0 feeds back to itself and operator 1 modulates it, as a graph
    // of M8b's may: the band-limited form is for a self-loop that nothing else
    // modulates (MATH §9.5, §10.8), so that under every kernel, the series'
    // table given or not, every output is the average's, where the
    // series would differ from the average: at 0.07 cycles a sample and β 0.47
    // its tail beyond Nₜ = 6 is near 0.05 of g.
    let edges = [
        Edge {
            from: 0,
            to: 0,
            kind: Kind::Feedback,
        },
        Edge {
            from: 1,
            to: 0,
            kind: Kind::Modulation,
        },
    ];
    let graph = Graph::new(2, edges, [0]).expect("a graph");
    let found = components(&graph);
    let feedback = [FeedbackEdge {
        from: 0,
        to: 0,
        kappa: 0.05,
    }];
    let settings = configuration(2, true).feedback;
    let (gains, starts, steps): ([f64; 2], [f64; 2], [f64; 2]) = ([1.5, 0.4], [0.3, 0.1], [0.07, 0.21]);
    for (order, modulators) in [(1, true), (1, false), (2, true), (2, false)] {
        let kernel = Kernel { order, modulators };
        let plan = Plan::aligned(&graph, &found, &feedback, kernel, 2);
        let (mut point_memory, mut series_memory) =
            (Memory::new(2, 1).expect("memory"), Memory::new(2, 1).expect("memory"));
        let mut room = vec![0.0; table().len()];
        let (mut points, mut forms) = ([0.0; 2], [0.0; 2]);
        for m in 0..64_u32 {
            let recorded = |k: usize, j: u64| {
                let instant = f64::from(m) + f64::from(u32::try_from(j).expect("a few samples"));
                let theta = steps[k].mul_add(instant, starts[k]);
                let theta = theta - theta.round_ties_even();
                let middle = theta - 0.5 * steps[k];
                Recorded {
                    after: (theta, gains[k]),
                    before: (theta, gains[k]),
                    step: steps[k],
                    middle: (middle - middle.round_ties_even(), gains[k]),
                    first: 0.5 * steps[k],
                    frequency: steps[k],
                    middle_frequency: steps[k],
                }
            };
            let point = plan.averaged(
                &mut point_memory,
                (Instant::at(0), recorded),
                no_jumps,
                &settings,
                None,
                &mut points,
            );
            let series = Some(Kapteyn {
                table: table(),
                room: &mut room,
            });
            let form = plan.averaged(
                &mut series_memory,
                (Instant::at(0), recorded),
                no_jumps,
                &settings,
                series,
                &mut forms,
            );
            // Some u of a solution, where the form would lie further off by far.
            assert!(
                (point - form).abs() <= 1e-12,
                "order {order}, modulators {modulators}, sample {m}"
            );
            for (k, (point, form)) in points.iter().zip(&forms).enumerate() {
                assert!((point - form).abs() <= 1e-12, "order {order}, sample {m}, operator {k}");
            }
        }
    }
}

/// No jump inside any sample.
const fn no_jumps(_: usize, _: u64) -> &'static [Jump] {
    &[]
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! A self-loop's delay-free solution under the kernels of docs/MATH.md §10.8:
//! a steady tone, its phase moving by D turns a sample and its gain and β
//! standing still, averaged by ADAA-1's box or ADAA-2's tent about each
//! instant, against g Σ aₙ(β) sincʳ(nD) sin 2πnθ, the series of its Kapteyn
//! coefficients (§9.5) weighted by the kernel's response at each harmonic,
//! which `scripts/looped_references.py` computes with mpmath at the tones'
//! instants (`tests/data/looped.txt`), within a bound from rounding analysis,
//! under the relaxation and under clamp, β of either sign.

use keptone_engine::compile::FeedbackEdge;
use keptone_engine::configuration::Configuration;
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Memory, Plan, Recorded};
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
/// `feedback.model`, the engine as it takes M3's settings.
fn configuration(model: u8) -> Configuration {
    let mut settings = Settings::new();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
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
/// - the sides' rounding at their inputs, `adaa::kepler_side`'s: the box
///   within u(5.92 + 9.10|β|)/D + 2u and the slope within
///   u(12.2 + 44.8|β| + 13.0β²)/D² + 6.3u, D ≥ 1 − |β|; ADAA-2's tent takes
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
    let box_error = U * 9.10_f64.mul_add(magnitude, 5.92) / floor + 2.0 * U;
    let kernel = if order >= 2.0 {
        let slope_error = U * (13.0 * beta * beta + 44.8_f64.mul_add(magnitude, 12.2)) / (floor * floor) + 6.3 * U;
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
        let configuration = configuration(model);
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
                }
            };
            let sum = plan.averaged(&mut memory, recorded, &feedback, &mut outputs);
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

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! A kernel's average across jumps of a gain inside its samples
//! (docs/MATH.md §10.9): an operator whose phase moves steadily and whose gain
//! holds still between jumps, two of them in one sample, one at a sample's
//! middle and three at samples' instants, where the events change it, one of
//! them between two samples that jumps split, averaged by ADAA-1's box at a
//! sample's instant and at a half sample's and by ADAA-2's tent, its samples
//! split at the jumps inside them and each part's gain the one at its instant
//! nearest the centre from its own side, which for such a gain is the gain on
//! the part,
//! the gain before the events at the centre on the earlier side and after
//! them on the later, against the integral that `scripts/jump_references.py`
//! computes with mpmath (`tests/data/jumps.txt`), within a bound from rounding
//! analysis.

use keptone_engine::configuration::Configuration;
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Jump, Memory, Plan, Recorded};
use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::settings::{self, Settings, Value};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The lines of the references, each number from its hexadecimal bits.
fn rows() -> Vec<Vec<f64>> {
    include_str!("data/jumps.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split(' ')
                .map(|word| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits")))
                .collect()
        })
        .collect()
}

/// The gain schedule of the references' first line: the gain before the first
/// jump, and each jump's instant and the gain from it on.
struct Schedule {
    first: f64,
    jumps: Vec<(f64, f64)>,
}

impl Schedule {
    /// The gain from an instant on, the latest jump at or before it taken.
    fn at(&self, t: f64) -> f64 {
        self.jumps
            .iter()
            .rfind(|&&(instant, _)| instant <= t)
            .map_or(self.first, |&(_, gain)| gain)
    }

    /// The gain just before an instant.
    fn before(&self, t: f64) -> f64 {
        self.jumps
            .iter()
            .rfind(|&&(instant, _)| instant < t)
            .map_or(self.first, |&(_, gain)| gain)
    }

    /// Each sample's jumps inside it, the sample n running from n − 1 to n,
    /// for a tone of D turns a sample whose phase is `phase` at each instant.
    fn table(&self, step: f64, phase: impl Fn(f64) -> f64) -> Vec<Vec<Jump>> {
        (0..20)
            .map(|n| {
                let start = f64::from(n) - 1.0;
                self.jumps
                    .iter()
                    .filter(|&&(instant, _)| start < instant && instant < start + 1.0)
                    .map(|&(instant, after)| {
                        let at = instant - start;
                        Jump {
                            at,
                            turns: phase(instant),
                            step: step * at,
                            before: self.before(instant),
                            after,
                        }
                    })
                    .collect()
            })
            .collect()
    }

    /// Σ|g|·L over the pieces of a support between its jumps, which the
    /// bound takes, and the count of the kernel's parts there.
    fn pieces(&self, low: f64, high: f64, halves: usize) -> (f64, usize) {
        let inside: Vec<f64> = self
            .jumps
            .iter()
            .map(|&(instant, _)| instant)
            .filter(|&instant| low < instant && instant < high)
            .collect();
        let mut points = vec![low];
        points.extend(&inside);
        points.push(high);
        let weight = points
            .windows(2)
            .map(|pair| self.at(f64::midpoint(pair[0], pair[1])).abs() * (pair[1] - pair[0]))
            .sum();
        (weight, inside.len() + halves)
    }
}

/// The feedback settings of M3's settings, which no plain operator takes.
fn configuration() -> Configuration {
    let mut settings = Settings::new();
    for (name, value) in [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
    ] {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    Configuration::new(&settings, 48_000.0).expect("a configuration")
}

#[test]
fn a_kernel_averages_a_gain_that_jumps_as_its_integral() {
    // OP2 modulates OP1, which is silent, so that OP2 is averaged at a sample's
    // instant two half samples per order after the output's, its box over the
    // sample (m, m + 1] under ADAA-1 and its tent over [m, m + 2] about m + 1
    // under ADAA-2; and OP1 alone, a carrier, is averaged under ADAA-1 at a
    // half sample's instant, its box over [m − ½, m + ½] about m, the halves
    // on either side of m split at the jumps inside them. Each operator's
    // records hold θ at every instant, half instant and jump exactly, its
    // jumps' increments from their samples' starts too, and μ is 0, so that
    // each part's inputs are exact: its integral lies within
    // u·L(7.92|w| + 3.11|γL|) ≤ 11.03u·L of itself (`adaa::part`), its product
    // with g within u more of it, |I| ≤ L, and the sum of P parts within
    // (P − 1)u of their magnitudes: within (13 + P)u·Σ|g|·L in all, Σ over the
    // support's pieces between its jumps; a sample without a jump takes §10.3's
    // own forms, within 13.3u of the gain, which that covers. The first two
    // outputs, before the kernel's memory holds a sample, are not compared.
    let rows = rows();
    let schedule = Schedule {
        first: rows[0][0],
        jumps: rows[0][1..].chunks(2).map(|pair| (pair[0], pair[1])).collect(),
    };
    let feedback = configuration().feedback;
    let pair = Graph::new(
        2,
        [Edge {
            from: 1,
            to: 0,
            kind: Kind::Modulation,
        }],
        [0],
    )
    .expect("a graph");
    let alone = Graph::new(1, [], [0]).expect("a graph");
    let (mut checked, mut worst) = (0, [0.0_f64; 3]);
    for tone in rows[1..].chunk_by(|a, b| a[..3] == b[..3]) {
        let (code, step, theta) = (tone[0][0], tone[0][1], tone[0][2]);
        // 1 and 2: OP2 of the pair under ADAA-1 and ADAA-2; 3: OP1 alone under
        // ADAA-1, at a half sample's instant.
        let half = code >= 3.0;
        let order = if code >= 2.0 && !half { 2 } else { 1 };
        let (graph, k) = if half { (&alone, 0) } else { (&pair, 1) };
        let operators = graph.operators();
        let kernel = Kernel {
            order,
            modulators: true,
        };
        let plan = Plan::aligned(graph, &components(graph), &[], kernel, operators);
        let lead = if half { 1 } else { 2 * u64::from(order) };
        assert_eq!(plan.reach(), lead, "the operator's lead");
        let mut memory = Memory::new(operators, 1).expect("memory");
        let mut outputs = [0.0; 2];
        let phase = |t: f64| {
            let x = step.mul_add(t, theta);
            x - x.round_ties_even()
        };
        let table = schedule.table(step, phase);
        for index in 0_u32..14 {
            let m = f64::from(index);
            let sample = |j: u64| u32::try_from(j).map_or(u32::MAX, |j| index + j);
            let recorded = |operator: usize, j: u64| {
                if operator != k {
                    return Recorded::default();
                }
                let n = f64::from(sample(j));
                Recorded {
                    after: (phase(n), schedule.at(n)),
                    before: (phase(n), schedule.before(n)),
                    step,
                    middle: (phase(n - 0.5), schedule.at(n - 0.5)),
                    first: 0.5 * step,
                    ..Recorded::default()
                }
            };
            let jumps = |operator: usize, j: u64| -> &[Jump] {
                let n = usize::try_from(sample(j)).expect("a sample");
                if operator == k { &table[n] } else { &[] }
            };
            plan.averaged(&mut memory, recorded, jumps, &feedback, None, &mut outputs[..operators]);
            if let Some(row) = tone.iter().find(|row| row[3].to_bits() == m.to_bits())
                && m >= 2.0
            {
                let (low, high, halves) = match (half, order) {
                    (true, _) => (m - 0.5, m + 0.5, 2),
                    (false, 1) => (m, m + 1.0, 1),
                    _ => (m, m + 2.0, 2),
                };
                let (weight, parts) = schedule.pieces(low, high, halves);
                let bound = U * (13.0 + f64::from(u32::try_from(parts).expect("a few"))) * weight;
                let error = ((outputs[k] - row[4]) - row[5]).abs();
                assert!(
                    error <= bound,
                    "kernel {code}, D {step}, m {m}: {} against {}, {} of the bound",
                    outputs[k],
                    row[4],
                    error / bound
                );
                let kind = if half { 2 } else { usize::from(order) - 1 };
                worst[kind] = worst[kind].at_least(error / bound);
                checked += 1;
            }
        }
    }
    println!(
        "{checked} averages, the worst {:.3}, {:.3} and {:.3} of their bounds under ADAA-1 at a sample's instant, \
         ADAA-2 and ADAA-1 at a half sample's",
        worst[0], worst[1], worst[2]
    );
    assert_eq!(checked, rows.len() - 1);
}

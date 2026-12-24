// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A voice's operators at engine samples (docs/MATH.md §1, §8.2, §9): the
//! outputs of the DX7's 32 algorithms with and without their feedback, under
//! the three models of `feedback.model`, through sequences from a new voice in
//! which θ and g move and may jump where a sample's events would act, against
//! their exact values at binary64 inputs, which
//! `scripts/evaluation_references.py` computed with mpmath
//! (`tests/data/evaluation.txt`), within the bounds of their errors that the
//! script follows from the documented ones, one sample at a time and in runs of
//! many at once ([`Plan::run`]); graphs that no algorithm has, taken both ways, within
//! the bounds of their roundings; a loop that no model solves; the memory's renewal;
//! and the relaxation's order of convergence on the loops of algorithms 4 and 6.

use core::f64::consts::TAU;

mod common;

use common::{Random, near, roundings};
use keptone_engine::compile::FeedbackEdge;
use keptone_engine::configuration::{Feedback, FeedbackModel};
use keptone_engine::feedback::{Band, beta, lag, substeps};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Kapteyn, Lag, Memory, Plan, Rows, Sampled, Series, Substep};
use keptone_engine::time::Instant;
use keptone_math::kapteyn::Table;
use keptone_math::{MinMax, sin2pi};
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::voice::Algorithm;

/// The band-limited form's settings with `feedback.series_beta_max` at 0, so
/// that every self-loop takes its point form (MATH §9.5), as the references
/// compute it.
const NO_SERIES: Band = Band {
    beta_max: 0.0,
    taper: 0.1,
    blend: 0.05,
    alias: 1e-9,
};

/// A few substeps' count as binary64.
fn small(count: u64) -> f64 {
    f64::from(u32::try_from(count).expect("a few"))
}

/// The references: each line's kind and its numbers.
fn references() -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/evaluation.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let kind = words.next().expect("a kind").to_owned();
            (kind, words.map(number).collect())
        })
        .collect()
}

/// An operator's θ and g as lines in time, which may jump at a sample: the
/// primed law in effect from the jump's sample on, at its instant and over the
/// samples after it.
#[derive(Debug, Clone, Copy)]
struct Law {
    /// θ, its speed, g and its slope before the jump.
    before: [f64; 4],
    /// The jump's sample, 2⁶⁰ where there is none.
    jump: f64,
    /// θ, its speed, g and its slope from the jump on.
    after: [f64; 4],
}

impl Law {
    /// θ and g at t samples by the law in effect from sample `since` on, as
    /// the script computes them in binary64.
    fn at(&self, t: f64, since: f64) -> (f64, f64) {
        let [theta, speed, gain, slope] = if self.jump <= since { self.after } else { self.before };
        (theta + speed * t, gain + slope * t)
    }
}

/// A case's head: its graph's plan, its settings, the engine's rate, its
/// samples and the operators' laws.
struct Case {
    /// The algorithm's number.
    algorithm: u8,
    /// Its plan.
    plan: Plan,
    /// The feedback's settings.
    settings: Feedback,
    /// The engine's rate.
    rate: f64,
    /// The operators' laws.
    laws: Vec<Law>,
}

impl Case {
    /// The case of a head line.
    fn of(x: &[f64]) -> Self {
        let [
            algorithm,
            feedback,
            model,
            kappa,
            tau,
            onset,
            clamp,
            iterations,
            substeps,
            rate,
            _,
        ] = x[..11]
        else {
            panic!("a case's head")
        };
        let algorithm = (1..=32_u8)
            .find(|number| f64::from(*number).to_bits() == algorithm.to_bits())
            .expect("an algorithm");
        let graph = Graph::of_algorithm(Algorithm::new(algorithm).expect("1 to 32"), feedback != 0.0);
        let plan = plan_of(&graph, kappa);
        let model = match model {
            0.0 => FeedbackModel::Relaxation,
            1.0 => FeedbackModel::Dx7Discrete,
            _ => FeedbackModel::Clamp,
        };
        let count = |value: f64| {
            (1..=1024_u32)
                .find(|n| f64::from(*n).to_bits() == value.to_bits())
                .map(u64::from)
                .expect("a count")
        };
        let laws = x[11..]
            .as_chunks::<9>()
            .0
            .iter()
            .map(|law| Law {
                before: [law[0], law[1], law[2], law[3]],
                jump: law[4],
                after: [law[5], law[6], law[7], law[8]],
            })
            .collect();
        Self {
            algorithm,
            plan,
            settings: Feedback {
                model,
                tau_s: tau,
                beta_clamp: clamp,
                max_iterations: count(iterations),
                relaxation_onset: onset,
                max_substeps: count(substeps),
                substep_factor: 1,
                series_epsilon: f64::EPSILON / 2.0,
                band: NO_SERIES,
            },
            rate,
            laws,
        }
    }
}

/// Integrates the sample from an instant as a voice does (MATH §9.6), from what it records of
/// the sample through `values(τ, out)`, every operator's θ and g at τ samples
/// into it: its two ends, each feedback stage's lag as [`Plan::lags`] counts
/// it, and the stages' operators' values at their substeps' instants.
fn integrate_sample(
    plan: &Plan,
    memory: &mut Memory,
    (from, mut values): (Instant, impl FnMut(f64, &mut [(f64, f64)])),
    before: &[f64],
    settings: &Feedback,
    rate: f64,
) {
    let count = plan.operators();
    let (mut start, mut end, mut all) = (
        vec![(0.0, 0.0); count],
        vec![(0.0, 0.0); count],
        vec![(0.0, 0.0); count],
    );
    values(0.0, &mut start);
    values(1.0, &mut end);
    let mut lags = vec![Lag::default(); count];
    plan.lags(from, [&start, &end], settings, rate, &mut lags);
    let mut substeps = Vec::new();
    for (order, lag) in plan.feedback_stages().zip(&lags) {
        for j in 1..lag.steps {
            values(small(j) / small(lag.steps), &mut all);
            substeps.extend(order.iter().map(|&k| all[k]));
        }
    }
    let sampled = Sampled {
        from,
        start: &start,
        end: &end,
        lags: &lags,
        substeps: &substeps,
    };
    plan.integrate(memory, &sampled, before, settings, rate);
}

/// A graph's plan, its feedback edges at a κ.
fn plan_of(graph: &Graph, kappa: f64) -> Plan {
    let feedback: Vec<FeedbackEdge> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == Kind::Feedback)
        .map(|edge| FeedbackEdge {
            from: edge.from,
            to: edge.to,
            kappa,
        })
        .collect();
    Plan::new(graph, &components(graph), &feedback)
}

/// |y − (hi + lo)|.
fn error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

/// A case's samples: the row of a line, its sample, the operators' exact outputs and
/// their bounds, and the carriers' sum's.
struct Exact<'a> {
    /// The sample.
    sample: f64,
    /// Each operator's output as a double-double and its bound.
    outputs: &'a [[f64; 3]],
    /// The carriers' sum and its bound.
    sum: [f64; 3],
}

impl<'a> Exact<'a> {
    /// The sample of a line.
    fn of(row: &'a [f64]) -> Self {
        let (outputs, _) = row[1..19].as_chunks::<3>();
        Self {
            sample: row[0],
            outputs,
            sum: [row[19], row[20], row[21]],
        }
    }

    /// Asserts that the operators' outputs and their sum lie within their bounds, and
    /// gives the worst error over its bound.
    fn assert(&self, outputs: &[f64], sum: f64, case: &Case) -> f64 {
        let mut worst = 0.0_f64;
        let named = (1..).zip(outputs).map(|(k, &output)| (format!("OP{k}"), output));
        let exact = self.outputs.iter().chain([&self.sum]);
        for ((what, given), &[hi, lo, bound]) in named.chain([("the sum".to_owned(), sum)]).zip(exact) {
            let e = error(given, hi, lo);
            assert!(
                e <= bound,
                "algorithm {}, {:?}, sample {}, {what}: {given:e}, exactly {hi:e}, error {e:e} > {bound:e}",
                case.algorithm,
                case.settings.model,
                self.sample
            );
            if bound > 0.0 {
                worst = worst.at_least(e / bound);
            }
        }
        worst
    }
}

/// A plan like another, its feedback edges' κ on their way to the other's from sample 0 on, each
/// from one κ, over so many samples.
fn under_way(plan: &Plan, kappa: f64, length: f64) -> Plan {
    let mut own = plan.clone();
    own.set_kappa(kappa);
    let mut taken = own.clone();
    assert!(taken.succeed((&own, plan), Instant::at(0), length), "room");
    taken
}

/// Each case of the references with its samples.
fn each_case(mut take: impl FnMut(&Case, &[Exact<'_>])) {
    let lines = references();
    let mut index = 0;
    let (mut models, mut ways) = ([0; 3], 0);
    while index < lines.len() {
        let (kind, head) = &lines[index];
        assert_eq!(kind, "case");
        let mut case = Case::of(head);
        if let Some((_, way)) = lines.get(index + 1).filter(|(kind, _)| kind == "way") {
            case.plan = under_way(&case.plan, way[0], way[1]);
            ways += 1;
            index += 1;
        }
        let count = lines[index + 1..]
            .iter()
            .take_while(|(kind, _)| kind == "sample")
            .count();
        let samples: Vec<Exact> = lines[index + 1..=index + count]
            .iter()
            .map(|(_, row)| Exact::of(row))
            .collect();
        take(&case, &samples);
        models[match case.settings.model {
            FeedbackModel::Relaxation => 0,
            FeedbackModel::Dx7Discrete => 1,
            FeedbackModel::Clamp => 2,
        }] += 1;
        index += count + 1;
    }
    assert!(
        models.iter().all(|&count| count > 100) && ways > 60,
        "{models:?}, {ways}"
    );
}

impl Case {
    /// The instant of a sample.
    fn instant(n: f64) -> Instant {
        Instant::at(0).after(n).expect("a sample")
    }

    /// A sample taken by itself: the lags over it but where it is the first, then the
    /// outputs, which it leaves in place of the last ones; the carriers' sum.
    fn one(&self, memory: &mut Memory, n: f64, outputs: &mut [f64]) -> f64 {
        if n > 0.0 {
            let within = |s: f64, out: &mut [(f64, f64)]| {
                for (law, slot) in self.laws.iter().zip(out) {
                    *slot = law.at((n - 1.0) + s, n - 1.0);
                }
            };
            let within = (Self::instant(n - 1.0), within);
            integrate_sample(&self.plan, memory, within, outputs, &self.settings, self.rate);
        }
        self.plan.output(
            memory,
            (Self::instant(n), |k| self.laws[k].at(n, n)),
            &self.settings,
            None,
            outputs,
        )
    }
}

#[test]
fn outputs_within_their_bound() {
    let (mut samples, mut worst) = (0, 0.0_f64);
    each_case(|case, exact| {
        let mut memory = Memory::new(6, 1).expect("memory");
        let mut outputs = [0.0; 6];
        for exact in exact {
            let sum = case.one(&mut memory, exact.sample, &mut outputs);
            worst = worst.at_least(exact.assert(&outputs, sum, case));
            samples += 1;
        }
    });
    println!("evaluation: {samples} samples, the worst error {worst:.3} of its bound");
}

/// The samples of a case after its first, taken in runs, each as long as may be: from a
/// sample to the one before the next at which a law jumps, as events would there, whose
/// own sample is taken by itself.
#[test]
fn runs_within_their_bound() {
    let mut rows = Rows::new(6, 64).expect("rows");
    let (mut taken, mut lagged, mut worst) = (0, 0, 0.0_f64);
    each_case(|case, exact| {
        let mut memory = Memory::new(6, 1).expect("memory");
        let mut outputs = [0.0; 6];
        let jumps = |n: f64| case.laws.iter().any(|law| law.jump.to_bits() == n.to_bits());
        let mut index = 0;
        while index < exact.len() {
            let count = exact[index..].iter().take_while(|exact| !jumps(exact.sample)).count();
            if index == 0 || count == 0 {
                let sum = case.one(&mut memory, exact[index].sample, &mut outputs);
                exact[index].assert(&outputs, sum, case);
                index += 1;
                continue;
            }
            let first = exact[index].sample - 1.0;
            for (k, law) in case.laws.iter().enumerate() {
                rows.outputs.row_mut(k)[0] = outputs[k];
                for j in 0..=count {
                    let n = first + f64::from(u32::try_from(j).expect("a few"));
                    (rows.turns.row_mut(k)[j], rows.gains.row_mut(k)[j]) = law.at(n, first);
                }
            }
            rows.idle[..=count].fill(false);
            case.plan.run(
                &mut memory,
                &mut rows,
                (Case::instant(first), count),
                (&case.settings, case.rate, 0.0),
                None,
                &mut |substep: Substep, order, out| {
                    let start = first + f64::from(u32::try_from(substep.sample - 1).expect("a few"));
                    for (&k, slot) in order.iter().zip(out) {
                        *slot = case.laws[k].at(start + small(substep.index) / small(substep.count), start);
                    }
                    lagged += 1;
                },
            );
            for (j, exact) in (1..=count).zip(&exact[index..]) {
                for (k, output) in outputs.iter_mut().enumerate() {
                    *output = rows.outputs.row(k)[j];
                }
                worst = worst.at_least(exact.assert(&outputs, rows.sums[j], case));
            }
            taken += count;
            index += count;
        }
    });
    println!("evaluation: {taken} samples in runs, the worst error {worst:.3} of its bound");
    assert!(taken > 1000 && lagged > 500, "{taken}, {lagged}");
}

/// A graph of two to seven operators, modulations from an operator to those below it
/// drawn among them, and one or two feedback edges back up or from an operator to itself.
fn drawn(random: &mut Random) -> Graph {
    let operators = 2 + random.index(6);
    let mut edges = Vec::new();
    for from in 1..operators {
        for to in 0..from {
            if random.one_in(3) {
                let kind = Kind::Modulation;
                edges.push(Edge { from, to, kind });
            }
        }
    }
    let mut closing: Vec<(usize, usize)> = Vec::new();
    for _ in 0..=random.index(2) {
        let to = random.index(operators);
        let from = random.index(to + 1);
        if !closing.contains(&(from, to)) {
            closing.push((from, to));
            let kind = Kind::Feedback;
            edges.push(Edge { from, to, kind });
        }
    }
    let carriers: Vec<usize> = (0..operators).filter(|&k| k == 0 || random.one_in(3)).collect();
    Graph::new(operators, edges, carriers).expect("a graph")
}

/// θ and g of an operator over a run: θ at the instant before it and its increments, and
/// g at each instant from there on.
struct Course {
    turns: Vec<f64>,
    steps: Vec<f64>,
    gains: Vec<f64>,
}

impl Course {
    /// A course over so many samples, its gain up to 2, or there throughout, less than half of
    /// that for a few samples in a third of them, and in a third 0 from somewhere on.
    fn drawn(random: &mut Random, count: usize, full: bool) -> Self {
        let step = 0.0005 + 0.2 * random.unit();
        let bent: f64 = [0.0, 0.0, 0.001][random.index(3)];
        let mut turns = vec![random.unit()];
        let mut steps = Vec::new();
        for j in 0..count {
            steps.push(bent.mul_add(f64::from(u32::try_from(j).expect("a few")), step));
            turns.push((turns[j] + steps[j]).fract());
        }
        let (from, to) = (2.0 * random.unit(), 2.0 * random.unit());
        let to = if random.one_in(2) { from } else { to };
        let (from, to) = if full { (2.0, 2.0) } else { (from, to) };
        let silent = if random.one_in(3) {
            random.index(count)
        } else {
            count + 1
        };
        let falls = random.index(count);
        let falls = falls..falls + if random.one_in(3) { 1 + random.index(4) } else { 0 };
        let [last] = [count].map(|n| f64::from(u32::try_from(n).expect("a few")));
        let gain = |j: usize| {
            let line = (to - from).mul_add(f64::from(u32::try_from(j).expect("a few")) / last, from);
            if falls.contains(&j) { 0.4 * line } else { line }
        };
        Self {
            turns,
            steps,
            gains: (0..=count).map(|j| if j >= silent { 0.0 } else { gain(j) }).collect(),
        }
    }

    /// θ and g inside the j-th sample, i of its m parts from its start.
    fn at(&self, j: usize, index: u64, parts: u64) -> (f64, f64) {
        let part = small(index) / small(parts);
        (
            self.steps[j - 1].mul_add(part, self.turns[j - 1]).fract(),
            (self.gains[j] - self.gains[j - 1]).mul_add(part, self.gains[j - 1]),
        )
    }
}

/// A sample's instant.
fn sample(n: usize) -> Instant {
    Instant::at(u64::try_from(n).expect("a sample"))
}

/// The rate of the drawn runs.
const RATE: f64 = 48_000.0;

/// A graph drawn with what moves its operators over a run.
struct DrawnRun {
    graph: Graph,
    plan: Plan,
    settings: Feedback,
    courses: Vec<Course>,
    /// Whether the voice is silent for long at each sample, and `engine.flush_below`.
    idle: Vec<bool>,
    below: f64,
    /// How far apart the operators' outputs may lie either way.
    bounds: Vec<f64>,
}

impl DrawnRun {
    /// A graph, a model, its loops' gains below 1 and of either sign at the operators'
    /// largest gains, 2, in half of them on their way there from smaller ones of either sign,
    /// some of them from the opposite one, through 0 at a sample's instant, and up to 24
    /// samples.
    fn new(random: &mut Random, band: Band) -> Self {
        let graph = drawn(random);
        let models = [
            FeedbackModel::Relaxation,
            FeedbackModel::Dx7Discrete,
            FeedbackModel::Clamp,
        ];
        let settings = Feedback {
            model: models[random.index(3)],
            tau_s: 1.5 / 49_096.0,
            beta_clamp: 0.999,
            max_iterations: 16,
            relaxation_onset: [0.9, 0.6][random.index(2)],
            max_substeps: 64,
            substep_factor: 2,
            series_epsilon: f64::EPSILON / 2.0,
            band,
        };
        let gain = [0.0, 0.3, 0.85, 0.95, -0.5][random.index(5)];
        let operators = graph.operators();
        let peaks = vec![2.0; operators];
        let kappa = |edge: &Edge| {
            // An edge up that closes no loop modulates, whatever its κ.
            let slope = roundings::loop_slope(&graph, edge, &peaks);
            if slope > 0.0 { gain / slope } else { gain }
        };
        let feedback: Vec<FeedbackEdge> = graph
            .edges()
            .iter()
            .filter(|edge| edge.kind == Kind::Feedback)
            .map(|edge| FeedbackEdge {
                from: edge.from,
                to: edge.to,
                kappa: kappa(edge),
            })
            .collect();
        // The phases are the same numbers either way: what θ + μ and the sine's own
        // rounding add lies below 2⁻⁴⁸ of a turn at θ within a turn and at most six
        // modulators within 2, and the outputs' roundings below 8u of them.
        let turns = vec![16.0 * f64::EPSILON; operators];
        let share = 4.0 * f64::EPSILON;
        let bounds = roundings::outputs(&graph, kappa, (&peaks, &turns, share), &settings);
        let count = 1 + random.index(24);
        // At their largest gains the loops of the largest loop gain lag.
        let full = random.one_in(3);
        let plan = Plan::new(&graph, &components(&graph), &feedback);
        let least = feedback.iter().map(|edge| edge.kappa.abs()).reduce(f64::at_most);
        let plan = if random.one_in(2) {
            // From anywhere below, or from near enough that a loop that lags there lags on.
            let share = if random.one_in(2) {
                2.0 * random.unit() - 1.0
            } else {
                1.0 - 0.04 * random.unit()
            };
            let through = 1 + random.index(count);
            let (share, length) = if random.one_in(3) {
                (-1.0, 2.0 * f64::from(u32::try_from(through).expect("a few samples")))
            } else {
                (share, 0.5 + 30.0 * random.unit())
            };
            under_way(&plan, least.unwrap_or(0.0) * share, length)
        } else {
            plan
        };
        Self {
            plan,
            settings,
            courses: (0..operators).map(|_| Course::drawn(random, count, full)).collect(),
            idle: (0..=count).map(|_| random.one_in(8)).collect(),
            below: [0.0, 1.0e-3, f64::from_bits((1023 - 500) << 52)][random.index(3)],
            bounds: bounds.into_iter().map(|bound| 2.0 * bound).collect(),
            graph,
        }
    }

    /// Its samples after the first instant.
    fn count(&self) -> usize {
        self.idle.len() - 1
    }

    /// How many of its loops take modulators from outside them, those of several
    /// operators and those of one.
    fn modulated(&self) -> [u32; 2] {
        let mut found = [0; 2];
        for order in self.plan.feedback_stages() {
            let outside = |edge: &Edge| !order.contains(&edge.from);
            if order.iter().any(|&k| self.graph.edges_to(k).iter().any(outside)) {
                found[usize::from(order.len() == 1)] += 1;
            }
        }
        found
    }

    /// So many samples from one on in a run, from the outputs at its start.
    fn run(&self, memory: &mut Memory, rows: &mut Rows, (from, count): (usize, usize), last: &[f64], series: Kapteyn) {
        for (k, course) in self.courses.iter().enumerate() {
            rows.turns.row_mut(k)[..=count].copy_from_slice(&course.turns[from..=from + count]);
            rows.gains.row_mut(k)[..=count].copy_from_slice(&course.gains[from..=from + count]);
            rows.outputs.row_mut(k)[0] = last[k];
            rows.frequencies.row_mut(k)[1..=count].copy_from_slice(&course.steps[from..from + count]);
        }
        rows.idle[..=count].copy_from_slice(&self.idle[from..=from + count]);
        let law = (&self.settings, RATE, self.below);
        self.plan.run(
            memory,
            rows,
            (sample(from), count),
            law,
            Some(series),
            &mut |substep: Substep, order, out| {
                for (&k, slot) in order.iter().zip(out) {
                    *slot = self.courses[k].at(from + substep.sample, substep.index, substep.count);
                }
            },
        );
    }

    /// The j-th sample by itself, from the outputs at its start to those at its end, as a
    /// voice takes it; the carriers' sum.
    fn one(&self, memory: &mut Memory, j: usize, outputs: &mut [f64], (table, room): (&Table, &mut [f64])) -> f64 {
        let within = |s: f64, out: &mut [(f64, f64)]| {
            for (course, slot) in self.courses.iter().zip(out) {
                let gains = [course.gains[j - 1], course.gains[j]];
                *slot = (
                    course.steps[j - 1].mul_add(s, course.turns[j - 1]).fract(),
                    (gains[1] - gains[0]).mul_add(s, gains[0]),
                );
            }
        };
        let [from, to] = [j - 1, j].map(sample);
        integrate_sample(&self.plan, memory, (from, within), outputs, &self.settings, RATE);
        let frequency = |k: usize| self.courses[k].steps[j - 1];
        let series = Series {
            table,
            room,
            frequency: &frequency,
        };
        let end = |k: usize| (self.courses[k].turns[j], self.courses[k].gains[j]);
        let sum = self
            .plan
            .output(memory, (to, end), &self.settings, Some(series), outputs);
        if self.idle[j] {
            memory.zero();
        }
        memory.flush(self.below);
        sum
    }

    /// Asserts that the feedback's states agree after both ways, and gives how many loops
    /// lag, which both must say alike.
    fn assert_states(&self, run: &Memory, other: &Memory, label: &str) -> u32 {
        let bound = self.bounds.iter().copied().fold(0.0, f64::at_least);
        for (a, b) in run.states().zip(other.states()) {
            // About the threshold a state may be set to 0 one way alone.
            let flushed = [a, b].iter().all(|state| state.abs() < self.below + bound);
            assert!(
                (a - b).abs() <= bound || flushed,
                "{label}: a state of {a:e} against {b:e}"
            );
        }
        let mut lags = 0;
        for &k in self.plan.feedback_stages().flatten() {
            assert_eq!(run.lagging(k), other.lagging(k), "{label}, operator {k}");
            lags += u32::from(run.lagging(k));
        }
        lags
    }
}

/// Graphs that no algorithm has beside those that one does, whose loops take modulators
/// from outside them, under every model, their loop gains drawn below 1 and of either
/// sign, at gains that move or hold still and that may be 0, through silences that set
/// the feedback's states to 0: a run's samples beside the same taken one at a time, the
/// outputs, the sum and the states within the bounds of both ways' roundings
/// ([`roundings::outputs`]).
#[test]
fn drawn_graphs_agree_in_runs_and_one_sample_at_a_time() {
    let band = Band {
        beta_max: 0.8,
        ..NO_SERIES
    };
    let table = Table::new(band.beta_max, f64::EPSILON / 2.0).expect("a table");
    let mut room = vec![0.0; table.len()];
    let mut random = Random(0x7275_6E73);
    let (mut modulated, mut lagged) = ([0; 2], 0);
    for number in 0..if cfg!(debug_assertions) { 600 } else { 6000 } {
        let drawn = DrawnRun::new(&mut random, band);
        let label = format!("run {number}, {:?}, {:?}", drawn.settings.model, drawn.graph);
        assert!(
            drawn.bounds.iter().all(|&bound| bound < 1e-3),
            "{label}: {:?}",
            drawn.bounds
        );
        for (all, found) in modulated.iter_mut().zip(drawn.modulated()) {
            *all += found;
        }
        let operators = drawn.graph.operators();
        // The instant before the first run, which either way has been evaluated.
        let mut memory = Memory::new(operators, 1).expect("memory");
        let mut outputs = vec![0.0; operators];
        let first = |k: usize| (drawn.courses[k].turns[0], drawn.courses[k].gains[0]);
        drawn.plan.output(
            &mut memory,
            (Instant::at(0), first),
            &drawn.settings,
            None,
            &mut outputs,
        );
        let mut run = memory.clone();
        let mut last = outputs.clone();
        let mut rows = Rows::new(operators, drawn.count()).expect("rows");
        let mut from = 0;
        while from < drawn.count() {
            let count = 1 + random.index(drawn.count() - from);
            let series = Kapteyn {
                table: &table,
                room: &mut room,
            };
            drawn.run(&mut run, &mut rows, (from, count), &last, series);
            for j in 1..=count {
                let sum = drawn.one(&mut memory, from + j, &mut outputs, (&table, &mut room));
                for (k, (&output, &bound)) in outputs.iter().zip(&drawn.bounds).enumerate() {
                    let given = rows.outputs.row(k)[j];
                    assert!(
                        (given - output).abs() <= bound,
                        "{label}, operator {k}, sample {j} from {from}: {given:e} against {output:e}, {bound:e}"
                    );
                }
                let (given, all) = (rows.sums[j], drawn.bounds.iter().sum::<f64>());
                assert!(
                    (given - sum).abs() <= all,
                    "{label}, sample {j} from {from}: {given:e} against {sum:e}"
                );
            }
            for (k, last) in last.iter_mut().enumerate() {
                *last = rows.outputs.row(k)[count];
            }
            lagged += drawn.assert_states(&run, &memory, &label);
            from += count;
        }
    }
    let least = if cfg!(debug_assertions) { 20 } else { 200 };
    assert!(
        modulated.iter().all(|&loops| loops > least) && lagged > least,
        "{modulated:?}, {lagged}"
    );
}

#[test]
fn a_loop_that_no_model_solves_gives_nothing() {
    // Two feedback edges close one loop of OP1 and OP2, which no algorithm has:
    // its operators give 0 and the carrier above them takes nothing from them.
    let edges = [
        Edge {
            from: 0,
            to: 1,
            kind: Kind::Feedback,
        },
        Edge {
            from: 1,
            to: 0,
            kind: Kind::Feedback,
        },
        Edge {
            from: 1,
            to: 2,
            kind: Kind::Modulation,
        },
    ];
    let graph = Graph::new(3, edges, [2]).expect("a graph");
    let plan = plan_of(&graph, 0.25);
    let settings = Feedback {
        model: FeedbackModel::Clamp,
        tau_s: 1.5 / 49096.0,
        beta_clamp: 0.999,
        max_iterations: 16,
        relaxation_onset: 0.9,
        max_substeps: 64,
        substep_factor: 1,
        series_epsilon: f64::EPSILON / 2.0,
        band: NO_SERIES,
    };
    let mut memory = Memory::new(3, 1).expect("memory");
    let mut outputs = [1.0; 3];
    let sum = plan.output(
        &mut memory,
        (Instant::at(0), |_| (0.125, 1.5)),
        &settings,
        None,
        &mut outputs,
    );
    let bits = |values: &[f64]| values.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&outputs[..2]), [0, 0]);
    assert!(near(sum, outputs[2], 2.0));
    assert!(near(sum, 1.5 * core::f64::consts::FRAC_1_SQRT_2, 8.0));
    // Outputs or a memory that hold fewer operators than the plan give nothing.
    let mut short = [7.0; 2];
    let given = plan.output(
        &mut memory,
        (Instant::at(0), |_| (0.125, 1.5)),
        &settings,
        None,
        &mut short,
    );
    assert_eq!((given.to_bits(), bits(&short)), (0, bits(&[7.0; 2])));
    let mut small = Memory::new(2, 1).expect("memory");
    let given = plan.output(
        &mut small,
        (Instant::at(0), |_| (0.125, 1.5)),
        &settings,
        None,
        &mut outputs,
    );
    assert_eq!(given.to_bits(), 0);
}

/// The feedback's default settings but its model and `feedback.substep_factor`,
/// 1, at which `scripts/evaluation_references.py` counts the substeps.
fn settings(model: FeedbackModel) -> Feedback {
    Feedback {
        model,
        tau_s: 1.5 / 49096.0,
        beta_clamp: 0.999,
        max_iterations: 16,
        relaxation_onset: 0.9,
        max_substeps: 64,
        substep_factor: 1,
        series_epsilon: f64::EPSILON / 2.0,
        band: NO_SERIES,
    }
}

#[test]
fn the_feedback_stages_take_their_lags_from_the_sample_s_ends() {
    let settings = settings(FeedbackModel::Relaxation);
    let rate = 48_000.0;
    // Algorithm 4's loop through OP4, OP5 and OP6 is one stage of three
    // operators, whose loop gain at gains of 0.01 lies far below the onset and
    // at 0.4 above it.
    let looped = plan_of(
        &Graph::of_algorithm(Algorithm::new(4).expect("an algorithm"), true),
        0.5,
    );
    let stages: Vec<Vec<usize>> = looped
        .feedback_stages()
        .map(|order| {
            let mut sorted = order.to_vec();
            sorted.sort_unstable();
            sorted
        })
        .collect();
    assert_eq!(stages, [vec![3, 4, 5]]);
    for (gain, lagging) in [(0.01, false), (0.4, true)] {
        let mut lags = [Lag::default(); 6];
        looped.lags(
            Instant::at(0),
            [&[(0.0, gain); 6], &[(0.25, gain); 6]],
            &settings,
            rate,
            &mut lags,
        );
        assert_eq!(lags[0].tau > 0.0, lagging, "gain {gain}");
        assert_eq!(lags[0].steps > 0, lagging, "gain {gain}");
    }
    // Algorithm 1's self-loop on OP6, at κ 0.5, β = 2πκg: the lag at the larger
    // of the loop gain's magnitudes at the sample's two ends, and the substeps
    // as crate::feedback counts them.
    let plan = plan_of(
        &Graph::of_algorithm(Algorithm::new(1).expect("an algorithm"), true),
        0.5,
    );
    let stages: Vec<Vec<usize>> = plan.feedback_stages().map(<[usize]>::to_vec).collect();
    assert_eq!(stages, [vec![5]]);
    for (low, high) in [(0.1, 0.2), (0.2, 0.4), (5.0, 0.1), (-3.0, 0.2)] {
        let (start, end) = ([(0.0, low); 6], [(0.25, high); 6]);
        let mut lags = [Lag::default(); 6];
        plan.lags(Instant::at(0), [&start, &end], &settings, rate, &mut lags);
        let largest = beta(0.5, low).abs().at_least(beta(0.5, high).abs());
        let tau = lag(largest, settings.relaxation_onset, settings.tau_s);
        let steps = if tau > 0.0 {
            substeps(largest, tau, rate, settings.max_substeps).max(1) * settings.substep_factor.max(1)
        } else {
            0
        };
        assert_eq!(lags[0], Lag { tau, steps }, "g {low} to {high}");
        assert_eq!(lags[1], Lag::default(), "one stage alone");
        // Ends that hold fewer operators than the plan give nothing.
        let mut untouched = [Lag::default(); 6];
        plan.lags(Instant::at(0), [&start[..5], &end], &settings, rate, &mut untouched);
        assert_eq!(untouched, [Lag::default(); 6]);
    }
}

#[test]
fn an_integration_takes_nothing_from_a_short_record() {
    // Algorithm 1's self-loop at a loop gain above the onset, where the
    // relaxation lags over several substeps: a record that holds fewer lags or
    // fewer substeps' values than the plan needs leaves the memory as it was,
    // and the whole record moves it.
    let settings = settings(FeedbackModel::Relaxation);
    let rate = 48_000.0;
    let graph = Graph::of_algorithm(Algorithm::new(1).expect("an algorithm"), true);
    let plan = plan_of(&graph, 0.5);
    let start = [(0.1, 5.0); 6];
    let end = [(0.15, 5.0); 6];
    let mut lags = [Lag::default(); 6];
    plan.lags(Instant::at(0), [&start, &end], &settings, rate, &mut lags);
    let steps = lags[0].steps;
    assert!(steps > 2, "{steps} substeps");
    let values: Vec<(f64, f64)> = (1..steps)
        .map(|j| (0.1 + 0.05 * small(j) / small(steps), 5.0))
        .collect();
    let primed = || {
        let mut memory = Memory::new(6, 1).expect("memory");
        let mut outputs = [0.0; 6];
        plan.output(
            &mut memory,
            (Instant::at(0), |k| start[k]),
            &settings,
            None,
            &mut outputs,
        );
        memory
    };
    let sample = |lags: &[Lag], substeps: &[(f64, f64)]| {
        let mut memory = primed();
        let sampled = Sampled {
            from: Instant::at(0),
            start: &start,
            end: &end,
            lags,
            substeps,
        };
        plan.integrate(&mut memory, &sampled, &[0.0; 6], &settings, rate);
        memory.states().collect::<Vec<f64>>()
    };
    let before: Vec<f64> = primed().states().collect();
    assert_eq!(sample(&lags[..0], &values), before, "no lag");
    assert_eq!(sample(&lags, &values[..values.len() - 1]), before, "a substep short");
    assert_ne!(sample(&lags, &values), before, "the whole record");
}

#[test]
fn two_feedback_stages_integrate_from_one_record_as_each_alone() {
    // Two self-loops, OP1's and OP2's, both carriers, at gains whose loop
    // gains lie above the onset, so that each lags over substeps of a count of
    // its own: integrated from one record, each stage's state is what it is
    // integrated alone.
    let settings = settings(FeedbackModel::Relaxation);
    let rate = 48_000.0;
    let edge = |k| Edge {
        from: k,
        to: k,
        kind: Kind::Feedback,
    };
    let graph = |edges: &[Edge]| Graph::new(2, edges.iter().copied(), [0, 1]).expect("a graph");
    let both = plan_of(&graph(&[edge(0), edge(1)]), 0.5);
    let first = plan_of(&graph(&[edge(0)]), 0.5);
    let second = plan_of(&graph(&[edge(1)]), 0.5);
    let law = |k: usize, s: f64| {
        if k == 0 {
            (0.1 + 0.02 * s, 5.0)
        } else {
            (0.3 + 0.015 * s, 3.0)
        }
    };
    let mut lags = [Lag::default(); 2];
    both.lags(
        Instant::at(0),
        [&[law(0, 0.0), law(1, 0.0)], &[law(0, 1.0), law(1, 1.0)]],
        &settings,
        rate,
        &mut lags,
    );
    // OP2's stage first, as the plan evaluates the highest operator first.
    assert!(lags[1].steps > lags[0].steps && lags[0].steps > 1, "{lags:?}");
    let run = |plan: &Plan| -> Vec<f64> {
        let mut memory = Memory::new(2, 1).expect("memory");
        let (mut outputs, mut before) = ([0.0; 2], [0.0; 2]);
        for n in 0..32_u32 {
            let n = f64::from(n);
            if n > 0.0 {
                integrate_sample(
                    plan,
                    &mut memory,
                    (Instant::at(0), |s, out: &mut [(f64, f64)]| {
                        for (k, slot) in out.iter_mut().enumerate() {
                            *slot = law(k, (n - 1.0) + s);
                        }
                    }),
                    &before,
                    &settings,
                    rate,
                );
            }
            plan.output(
                &mut memory,
                (Instant::at(0), |k| law(k, n)),
                &settings,
                None,
                &mut outputs,
            );
            before = outputs;
        }
        memory.states().collect()
    };
    let (together, one, two) = (run(&both), run(&first), run(&second));
    // A loop that lags at such a gain takes a rounding up by some orders of
    // magnitude where it falls from one of its solutions to another, and down again
    // on the next.
    assert!((together[0] - one[0]).abs() <= 1e-9, "OP1's Y");
    assert!((together[1] - two[1]).abs() <= 1e-9, "OP2's Y");
    assert!(together[0].abs() > 1e-3 && together[1].abs() > 1e-3);
}

#[test]
fn a_self_loop_that_an_operator_modulates_is_one_at_the_phase_that_it_gives() {
    // OP2 holds still, so that what it gives OP1, whose output feeds back into itself,
    // only moves OP1's phase: under every model, at a loop gain that the relaxation lags at.
    let edge = |from: usize, to: usize, kind: Kind| Edge { from, to, kind };
    let lone = Graph::new(1, [edge(0, 0, Kind::Feedback)], [0]).expect("a graph");
    let edges = [edge(1, 0, Kind::Modulation), edge(0, 0, Kind::Feedback)];
    let modulated = Graph::new(2, edges, [0]).expect("a graph");
    let given = 0.7 * sin2pi(0.15);
    for model in [
        FeedbackModel::Relaxation,
        FeedbackModel::Dx7Discrete,
        FeedbackModel::Clamp,
    ] {
        let settings = settings(model);
        let run = |graph: &Graph, moved: f64| -> Vec<f64> {
            let plan = plan_of(graph, 0.4);
            let count = graph.operators();
            let law = |k: usize, t: f64| {
                if k == 0 {
                    (0.1 + moved + 0.02 * t, 1.5)
                } else {
                    (0.15, 0.7)
                }
            };
            let mut memory = Memory::new(count, 1).expect("memory");
            let mut outputs = vec![0.0; count];
            (0..48_u32)
                .map(|n| {
                    let (at, t) = (Instant::at(u64::from(n)), f64::from(n));
                    if n > 0 {
                        let within = |s: f64, out: &mut [(f64, f64)]| {
                            for (k, slot) in out.iter_mut().enumerate() {
                                *slot = law(k, (t - 1.0) + s);
                            }
                        };
                        let from = Instant::at(u64::from(n - 1));
                        integrate_sample(&plan, &mut memory, (from, within), &outputs, &settings, 48_000.0);
                    }
                    plan.output(&mut memory, (at, |k| law(k, t)), &settings, None, &mut outputs)
                })
                .collect()
        };
        let (with, without) = (run(&modulated, 0.0), run(&lone, given));
        for (n, (with, without)) in with.iter().zip(&without).enumerate() {
            assert!((with - without).abs() <= 1e-10, "{model:?}, {n}: {with} and {without}");
        }
        assert!(with.iter().any(|x| x.abs() > 0.5));
    }
}

#[test]
fn a_memory_is_renewed_where_its_component_changes() {
    // Under the DX7's recurrence a stage's output depends on its two outputs
    // before: a memory renewed gives a new voice's first output again, and one
    // kept where the component stays goes on with its sequence.
    let settings = settings(FeedbackModel::Dx7Discrete);
    let one = plan_of(&Graph::of_algorithm(Algorithm::new(1).expect("1"), true), 0.5);
    let two = plan_of(&Graph::of_algorithm(Algorithm::new(2).expect("2"), true), 0.5);
    let at = |k: usize| (0.1 + 0.07 * f64::from(u32::try_from(k).expect("small")), 1.25);
    let run = |plan: &Plan, memory: &mut Memory| {
        let mut outputs = [0.0; 6];
        plan.output(memory, (Instant::at(0), at), &settings, None, &mut outputs);
        outputs
    };
    // An operator's output with no operator before it but itself, within some u.
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-14;
    let mut fresh = Memory::new(6, 1).expect("memory");
    let first = run(&one, &mut fresh);
    let second = run(&one, &mut fresh);
    assert!((first[5] - second[5]).abs() > 1e-3, "the recurrence moves");
    let first_two = run(&two, &mut Memory::new(6, 1).expect("memory"));
    // Algorithm 1 kept: OP6's self-loop stays, and so does its memory.
    let mut kept = Memory::new(6, 1).expect("memory");
    run(&one, &mut kept);
    kept.renew_changed(&one, &one);
    assert!(same(run(&one, &mut kept)[5], second[5]));
    // Algorithm 2 twice, then 1, whose OP6 memory is renewed, then 2 again,
    // whose OP2 memory, which algorithm 1 has no stage for, is renewed too.
    let mut moved = Memory::new(6, 1).expect("memory");
    run(&two, &mut moved);
    run(&two, &mut moved);
    moved.renew_changed(&two, &one);
    assert!(same(run(&one, &mut moved)[5], first[5]));
    let mut unrenewed = moved.clone();
    moved.renew_changed(&one, &two);
    assert!(same(run(&two, &mut moved)[1], first_two[1]));
    assert!(
        !same(run(&two, &mut unrenewed)[1], first_two[1]),
        "without the renewal the sequence goes on"
    );
    // renew renews every stage.
    let mut renewed = Memory::new(6, 1).expect("memory");
    run(&one, &mut renewed);
    renewed.renew();
    assert!(same(run(&one, &mut renewed)[5], first[5]));
    // Under the relaxation, at a loop gain of 3.9 where it lags, a renewed
    // memory's voice starts at the next output's instant: the sample before it
    // is not integrated, and its first output is a new voice's.
    let relaxation = self::settings(FeedbackModel::Relaxation);
    let lagging = |plan: &Plan, memory: &mut Memory, integrate: bool| {
        let mut outputs = [0.0; 6];
        if integrate {
            integrate_sample(
                plan,
                memory,
                (Instant::at(0), |_, out: &mut [(f64, f64)]| {
                    for (k, slot) in out.iter_mut().enumerate() {
                        *slot = at(k);
                    }
                }),
                &[0.0; 6],
                &relaxation,
                48_000.0,
            );
        }
        plan.output(memory, (Instant::at(0), at), &relaxation, None, &mut outputs);
        outputs
    };
    let started = lagging(&one, &mut Memory::new(6, 1).expect("memory"), false);
    let mut going = Memory::new(6, 1).expect("memory");
    lagging(&one, &mut going, false);
    let goes_on = lagging(&one, &mut going, true);
    assert!((goes_on[5] - started[5]).abs() > 1e-3, "the lag moves");
    going.renew();
    assert!(same(lagging(&one, &mut going, true)[5], started[5]));
    // flush sets states below its threshold, 2⁻⁵⁰⁰ by default, to 0 and keeps
    // the others; at 0 it sets none.
    let mut tiny = Memory::new(6, 1).expect("memory");
    let quiet = |_: usize| (0.25, 1e-200);
    let mut outputs = [0.0; 6];
    one.output(&mut tiny, (Instant::at(0), quiet), &settings, None, &mut outputs);
    one.output(&mut tiny, (Instant::at(0), quiet), &settings, None, &mut outputs);
    let mut flushed = tiny.clone();
    flushed.flush(f64::from_bits(0x20b0_0000_0000_0000));
    assert_ne!(flushed, tiny);
    let mut none = tiny.clone();
    none.flush(0.0);
    assert_eq!(none, tiny);
    let mut loud = Memory::new(6, 1).expect("memory");
    one.output(&mut loud, (Instant::at(0), at), &settings, None, &mut outputs);
    let mut unchanged = loud.clone();
    unchanged.flush(f64::from_bits(0x20b0_0000_0000_0000));
    assert_eq!(unchanged, loud);
    unchanged.flush(f64::MAX);
    assert_ne!(unchanged, loud);
}

#[test]
fn a_change_of_the_graph_leads_the_kappa_of_the_edges_that_it_keeps() {
    // Algorithm 5's feedback edge is its OP6's to itself, as algorithm 1's is, though the
    // others' edges differ; algorithm 2's is OP2's, which neither has (MATH §8.3, §9.1).
    let graph = |number: u8| Graph::of_algorithm(Algorithm::new(number).expect("an algorithm"), true);
    let of = |number: u8, kappa: f64| plan_of(&graph(number), kappa);
    let mut plan = Plan::room(6).expect("room");
    let kappa = |plan: &Plan, at: Instant| plan.feedback_edges(at).next().expect("a feedback edge").kappa;
    let instant = |n: u64, fraction: f64| Instant::new(n, fraction).expect("an instant");
    assert!(plan.copy_from(&of(1, 0.25)));
    assert_eq!(plan.next_end(Instant::at(0)), None);
    // From 1/4 to 1/2 over 10 samples from sample 100 on.
    assert!(plan.succeed((&of(1, 0.25), &of(5, 0.5)), Instant::at(100), 10.0));
    let taken = [100, 102, 105, 110, 200].map(|n| kappa(&plan, Instant::at(n)));
    let expected = [0.25, 0.3, 0.375, 0.5, 0.5];
    for (taken, expected) in taken.into_iter().zip(expected) {
        assert!((taken - expected).abs() <= f64::EPSILON, "{taken} against {expected}");
    }
    assert_eq!(plan.next_end(Instant::at(100)), Some(Instant::at(110)));
    assert_eq!(plan.next_end(Instant::at(110)), None);
    assert_eq!(plan.carriers(), of(5, 0.5).carriers(), "the new graph's carriers");
    // Halfway, back to where it was: from where it is, over as many samples.
    assert!(plan.succeed((&of(5, 0.5), &of(5, 0.25)), Instant::at(105), 10.0));
    assert!((kappa(&plan, instant(110, 0.0)) - 0.3125).abs() <= f64::EPSILON);
    assert_eq!(plan.next_end(Instant::at(105)), Some(Instant::at(115)));
    // The same κ again leaves it on its way.
    assert!(plan.succeed((&of(5, 0.25), &of(1, 0.25)), Instant::at(107), 10.0));
    assert_eq!(plan.next_end(Instant::at(107)), Some(Instant::at(115)));
    // A component that the new graph alters has its κ at once.
    assert!(plan.succeed((&of(1, 0.25), &of(2, 0.75)), Instant::at(108), 10.0));
    assert_eq!(kappa(&plan, Instant::at(108)).to_bits(), 0.75_f64.to_bits());
    assert_eq!(plan.next_end(Instant::at(108)), None);
    // A way of no length is over at once, and a plan without the room takes nothing.
    assert!(plan.succeed((&of(2, 0.75), &of(2, 0.5)), Instant::at(109), 0.0));
    assert_eq!(kappa(&plan, Instant::at(109)).to_bits(), 0.5_f64.to_bits());
    let mut small = Plan::room(2).expect("room");
    assert!(!small.succeed((&of(1, 0.25), &of(1, 0.5)), Instant::at(0), 10.0));
    assert_eq!(small.operators(), 0);
}

#[test]
fn the_kappas_of_two_loops_come_to_rest_each_at_its_end() {
    // Two operators that each modulate themselves: the κ of the one goes on its way at sample
    // 100 and the other's at 104, in either order, each over 10 samples, so that the first to
    // rest is the first that left, whichever stage it lies in (MATH §7.1, §9.1).
    let edges = [0, 1].map(|k| Edge {
        from: k,
        to: k,
        kind: Kind::Feedback,
    });
    let graph = Graph::new(2, edges, [0, 1]).expect("a graph");
    let of = |kappas: [f64; 2]| {
        let feedback = [0, 1].map(|k| FeedbackEdge {
            from: k,
            to: k,
            kappa: kappas[k],
        });
        Plan::new(&graph, &components(&graph), &feedback)
    };
    for first in [0, 1] {
        let mut plan = Plan::room(2).expect("room");
        let [mut middle, both] = [[0.25; 2], [0.5; 2]];
        middle[first] = 0.5;
        assert!(plan.copy_from(&of([0.25; 2])));
        assert!(plan.succeed((&of([0.25; 2]), &of(middle)), Instant::at(100), 10.0));
        assert!(plan.succeed((&of(middle), &of(both)), Instant::at(104), 10.0));
        let ends = [104, 109, 110, 114].map(|n| plan.next_end(Instant::at(n)));
        let expected = [Some(110), Some(110), Some(114), None].map(|n| n.map(Instant::at));
        assert_eq!(ends, expected, "OP{} first", first + 1);
        for edge in plan.feedback_edges(Instant::at(108)) {
            let kappa = if edge.to == first { 0.45 } else { 0.35 };
            assert!(
                (edge.kappa - kappa).abs() <= f64::EPSILON,
                "OP{}: {}",
                edge.to + 1,
                edge.kappa
            );
        }
    }
}

#[test]
fn the_relaxation_of_a_loop_converges_at_order_two() {
    // The loops of algorithms 4 and 6 at κ = 1/2 and loop gains near 2.5,
    // 124·g₆g₅g₄ and 19.7·g₆g₅, where τ is feedback.tau_s throughout and one
    // substep a sample keeps each equation's root unique at 48 kHz and above,
    // B lying below 1 + 2τfₑ = 3.9: the samples' length halves as the rate
    // doubles, θ and g following the same lines in seconds, and the output of
    // the operator that the feedback leaves at 2 ms converges at order 2.
    for (algorithm, gains) in [(4_u8, [0.5, 0.25, 0.16]), (6, [0.5, 0.25, 0.0])] {
        let graph = Graph::of_algorithm(Algorithm::new(algorithm).expect("an algorithm"), true);
        let plan = plan_of(&graph, 0.5);
        let settings = settings(FeedbackModel::Relaxation);
        let at_rate = |rate: f64| {
            let law = |k: usize, seconds: f64| {
                let index = f64::from(u32::try_from(k).expect("small"));
                let theta = 0.11 * index + (180.0 + 37.0 * index) * seconds;
                let gain = match k {
                    5 => gains[0] * (1.0 - 20.0 * seconds),
                    4 => gains[1] * (1.0 + 30.0 * seconds),
                    3 => gains[2],
                    _ => 0.5,
                };
                (theta, gain)
            };
            let mut memory = Memory::new(6, 1).expect("memory");
            let (mut outputs, mut before) = ([0.0; 6], [0.0; 6]);
            let samples = (0..100_000_u32)
                .find(|n| f64::from(*n) >= 0.002 * rate)
                .expect("a few hundred samples");
            for n in 0..=samples {
                let n = f64::from(n);
                if n > 0.0 {
                    integrate_sample(
                        &plan,
                        &mut memory,
                        (Instant::at(0), |s, out: &mut [(f64, f64)]| {
                            for (k, slot) in out.iter_mut().enumerate() {
                                *slot = law(k, ((n - 1.0) + s) / rate);
                            }
                        }),
                        &before,
                        &settings,
                        rate,
                    );
                }
                plan.output(
                    &mut memory,
                    (Instant::at(0), |k| law(k, n / rate)),
                    &settings,
                    None,
                    &mut outputs,
                );
                before = outputs;
            }
            let leaving = if algorithm == 4 { 3 } else { 4 };
            outputs[leaving]
        };
        let values: Vec<f64> = [48_000.0, 96_000.0, 192_000.0, 384_000.0]
            .into_iter()
            .map(at_rate)
            .collect();
        let differences: Vec<f64> = values.windows(2).map(|pair| (pair[0] - pair[1]).abs()).collect();
        for pair in differences.windows(2) {
            let ratio = pair[0] / pair[1];
            assert!(
                (3.4..4.6).contains(&ratio),
                "algorithm {algorithm}: {values:?}, ratio {ratio}"
            );
        }
        println!("algorithm {algorithm}: differences {differences:?}");
    }
}

#[test]
fn a_feedback_edge_at_kappa_0_gives_the_plain_outputs() {
    // FB 0 keeps its feedback edge at κ 0 (MATH §8.1, §9.1), where a stage
    // gives its operators' plain outputs (§10.8): every algorithm's graph with
    // its feedback edge at κ 0 gives the outputs of the graph without it, under
    // every model, over samples whose θ and g move, the roundings of a chain of six
    // operators at gains of up to 1.5 taken up by at most (3π)⁵, some 10⁵ times.
    let law = |k: usize, n: f64| {
        let index = f64::from(u32::try_from(k).expect("small"));
        let theta = (0.07 * index).mul_add(n, 0.13 * index);
        let gain = (0.002 * n).mul_add(-1.0, 1.5 - 0.2 * index);
        (theta, gain)
    };
    for algorithm in 1..=32 {
        let algorithm = Algorithm::new(algorithm).expect("1 to 32");
        let with = plan_of(&Graph::of_algorithm(algorithm, true), 0.0);
        let without = plan_of(&Graph::of_algorithm(algorithm, false), 0.0);
        for model in [
            FeedbackModel::Relaxation,
            FeedbackModel::Dx7Discrete,
            FeedbackModel::Clamp,
        ] {
            let settings = settings(model);
            let (mut memory, mut plain) = (Memory::new(6, 1).expect("memory"), Memory::new(6, 1).expect("memory"));
            let (mut outputs, mut expected, mut before) = ([0.0; 6], [0.0; 6], [0.0; 6]);
            for n in 0..64_u32 {
                let n = f64::from(n);
                if n > 0.0 {
                    integrate_sample(
                        &with,
                        &mut memory,
                        (Instant::at(0), |s, out: &mut [(f64, f64)]| {
                            for (k, slot) in out.iter_mut().enumerate() {
                                *slot = law(k, (n - 1.0) + s);
                            }
                        }),
                        &before,
                        &settings,
                        48_000.0,
                    );
                }
                let sum = with.output(
                    &mut memory,
                    (Instant::at(0), |k| law(k, n)),
                    &settings,
                    None,
                    &mut outputs,
                );
                let plain_sum = without.output(
                    &mut plain,
                    (Instant::at(0), |k| law(k, n)),
                    &settings,
                    None,
                    &mut expected,
                );
                let each = outputs.iter().zip(&expected).chain([(&sum, &plain_sum)]);
                let apart = each.map(|(a, b)| (a - b).abs()).fold(0.0, f64::at_least);
                assert!(apart <= 1e-9, "{algorithm:?}, {model:?}, sample {n}: {apart:e}");
                before = outputs;
            }
        }
    }
}

#[test]
fn loops_stay_within_binary64_at_their_edge() {
    // The loops of algorithms 4 and 6 with every gain near binary64's largest
    // number, where a loop's fixed point brackets [−|g|, |g|], whose width
    // leaves binary64, and its slope's g·2π does: under every model, at κ from
    // 10⁻³⁰⁸ to 1, every operator's output stays finite and within its gain,
    // over 64 samples whose phases move.
    for algorithm in [4_u8, 6] {
        let graph = Graph::of_algorithm(Algorithm::new(algorithm).expect("an algorithm"), true);
        for model in [
            FeedbackModel::Relaxation,
            FeedbackModel::Dx7Discrete,
            FeedbackModel::Clamp,
        ] {
            let settings = settings(model);
            for gain in [0.9 * f64::MAX, f64::MAX] {
                for kappa in [1e-308, 1e-300, 1.0] {
                    let plan = plan_of(&graph, kappa);
                    let law = |k: usize, n: f64| {
                        let index = f64::from(u32::try_from(k).expect("small"));
                        ((0.11 * index + 0.013 * n).fract(), gain)
                    };
                    let mut memory = Memory::new(6, 1).expect("memory");
                    let (mut outputs, mut before) = ([0.0; 6], [0.0; 6]);
                    for n in 0..64_u32 {
                        let n = f64::from(n);
                        if n > 0.0 {
                            integrate_sample(
                                &plan,
                                &mut memory,
                                (Instant::at(0), |s, out: &mut [(f64, f64)]| {
                                    for (k, slot) in out.iter_mut().enumerate() {
                                        *slot = law(k, (n - 1.0) + s);
                                    }
                                }),
                                &before,
                                &settings,
                                48_000.0,
                            );
                        }
                        plan.output(
                            &mut memory,
                            (Instant::at(0), |k| law(k, n)),
                            &settings,
                            None,
                            &mut outputs,
                        );
                        assert!(
                            outputs.iter().all(|y| y.is_finite() && y.abs() <= gain),
                            "algorithm {algorithm}, {model:?}, g {gain:e}, κ {kappa:e}, sample {n}: {outputs:?}"
                        );
                        before = outputs;
                    }
                }
            }
        }
    }
}

#[test]
fn a_loop_s_fixed_point_solves_its_equation_at_binary64_s_edge() {
    // Algorithm 6's loop of OP5 and OP6, OP5's gain near binary64's largest
    // number and OP6's 1, the loop's gain 4π²κg₅g₆ 0.85, below the
    // relaxation's onset, so that the fixed point brackets y₅ in [−g₅, g₅],
    // whose width leaves binary64, and bisects it where Newton's steps leave
    // it, as F′, at least 0.15, lets them: the outputs satisfy y₆ = g₆ sin
    // 2π(θ₆ + κy₅) within 16u·g₆ and y₅ = g₅ sin 2π(θ₅ + y₆), here computed at
    // a quarter of its scale, within 128u·g₅, at a quarter 32u·g₅. y₅ lies
    // within the error of G, 2π·u|θ₅ + y₆|·g₅ and the sine's and the product's
    // 2.5u·g₅, and u(|y| + |G|), over |F′| ≥ 0.15, of the root, at most
    // 62u·g₅; the first equation's value moves by 2πκg₆ = 0.85/(2πg₅) times
    // that, 8.4u·g₆, and the second's by 1.85 times it, 115u·g₅, and this
    // check's roundings add 4u·g₆ and 4u·g₅.
    let graph = Graph::of_algorithm(Algorithm::new(6).expect("an algorithm"), true);
    let u = f64::EPSILON / 2.0;
    for model in [FeedbackModel::Relaxation, FeedbackModel::Clamp] {
        let settings = settings(model);
        for gain in [0.9 * f64::MAX, f64::MAX] {
            let kappa = 0.85 / TAU / TAU / gain;
            let plan = plan_of(&graph, kappa);
            let law = |k: usize, n: f64| {
                let index = f64::from(u32::try_from(k).expect("small"));
                let g = match k {
                    4 => gain,
                    _ => 1.0,
                };
                ((0.11 * index + 0.037 * n).fract(), g)
            };
            let mut memory = Memory::new(6, 1).expect("memory");
            let mut outputs = [0.0; 6];
            for n in 0..32_u32 {
                let n = f64::from(n);
                plan.output(
                    &mut memory,
                    (Instant::at(0), |k| law(k, n)),
                    &settings,
                    None,
                    &mut outputs,
                );
                let ((theta5, _), (theta6, _)) = (law(4, n), law(5, n));
                let sixth = outputs[5] - sin2pi(kappa.mul_add(outputs[4], theta6));
                let fifth = 0.25 * outputs[4] - (0.25 * gain) * sin2pi(theta5 + outputs[5]);
                assert!(
                    sixth.abs() <= 16.0 * u && fifth.abs() <= 32.0 * u * gain,
                    "{model:?}, g {gain:e}, sample {n}: {outputs:?}, residuals {sixth:e} and {fifth:e} at a quarter"
                );
            }
        }
    }
}

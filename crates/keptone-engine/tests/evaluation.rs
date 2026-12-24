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
//! script follows from the documented ones; a loop that no model solves; the
//! memory's renewal; and the relaxation's order of convergence on the loops of
//! algorithms 4 and 6.

use core::f64::consts::TAU;

mod common;

use common::near;
use keptone_engine::compile::FeedbackEdge;
use keptone_engine::configuration::{Feedback, FeedbackModel};
use keptone_engine::feedback::{Band, beta, lag, substeps};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Lag, Memory, Plan, Sampled};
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

/// Integrates a sample as a voice does (MATH §9.6), from what it records of
/// the sample through `values(τ, out)`, every operator's θ and g at τ samples
/// into it: its two ends, each feedback stage's lag as [`Plan::lags`] counts
/// it, and the stages' operators' values at their substeps' instants.
fn integrate_sample(
    plan: &Plan,
    memory: &mut Memory,
    mut values: impl FnMut(f64, &mut [(f64, f64)]),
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
    plan.lags(&start, &end, settings, rate, &mut lags);
    let mut substeps = Vec::new();
    for (order, lag) in plan.feedback_stages().zip(&lags) {
        for j in 1..lag.steps {
            values(small(j) / small(lag.steps), &mut all);
            substeps.extend(order.iter().map(|&k| all[k]));
        }
    }
    let sampled = Sampled {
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

#[test]
fn outputs_within_their_bound() {
    let lines = references();
    let mut index = 0;
    let (mut cases, mut samples, mut worst, mut models) = (0, 0, 0.0_f64, [0; 3]);
    while index < lines.len() {
        let (kind, head) = &lines[index];
        assert_eq!(kind, "case");
        index += 1;
        let case = Case::of(head);
        models[match case.settings.model {
            FeedbackModel::Relaxation => 0,
            FeedbackModel::Dx7Discrete => 1,
            FeedbackModel::Clamp => 2,
        }] += 1;
        let mut memory = Memory::new(6, 1).expect("memory");
        let (mut outputs, mut before) = ([0.0; 6], [0.0; 6]);
        while index < lines.len() && lines[index].0 == "sample" {
            let row = &lines[index].1;
            index += 1;
            let n = row[0];
            if n > 0.0 {
                integrate_sample(
                    &case.plan,
                    &mut memory,
                    |s, out: &mut [(f64, f64)]| {
                        for (k, slot) in out.iter_mut().enumerate() {
                            *slot = case.laws[k].at((n - 1.0) + s, n - 1.0);
                        }
                    },
                    &before,
                    &case.settings,
                    case.rate,
                );
            }
            let sum = case.plan.output(
                &mut memory,
                |k| case.laws[k].at(n, n),
                &case.settings,
                None,
                &mut outputs,
            );
            for (k, output) in outputs.iter().enumerate() {
                let [hi, lo, bound] = row[1 + 3 * k..4 + 3 * k] else {
                    panic!("an output")
                };
                let e = error(*output, hi, lo);
                assert!(
                    e <= bound,
                    "algorithm {}, {:?}, sample {n}, OP{}: {output:e}, exactly {hi:e}, error {e:e} > {bound:e}",
                    case.algorithm,
                    case.settings.model,
                    k + 1
                );
                if bound > 0.0 {
                    worst = worst.at_least(e / bound);
                }
            }
            let [hi, lo, bound] = row[19..22] else { panic!("a sum") };
            let e = error(sum, hi, lo);
            assert!(
                e <= bound,
                "algorithm {}, sample {n}: the sum {sum:e}, exactly {hi:e}",
                case.algorithm
            );
            before = outputs;
            samples += 1;
        }
        cases += 1;
    }
    assert!(
        cases >= 384 && models.iter().all(|&count| count > 100),
        "{cases} cases, {models:?}"
    );
    println!("evaluation: {cases} cases, {samples} samples, the worst error {worst:.3} of its bound");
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
    let sum = plan.output(&mut memory, |_| (0.125, 1.5), &settings, None, &mut outputs);
    let bits = |values: &[f64]| values.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&outputs[..2]), [0, 0]);
    assert!(near(sum, outputs[2], 2.0));
    assert!(near(sum, 1.5 * core::f64::consts::FRAC_1_SQRT_2, 8.0));
    // Outputs or a memory that hold fewer operators than the plan give nothing.
    let mut short = [7.0; 2];
    let given = plan.output(&mut memory, |_| (0.125, 1.5), &settings, None, &mut short);
    assert_eq!((given.to_bits(), bits(&short)), (0, bits(&[7.0; 2])));
    let mut small = Memory::new(2, 1).expect("memory");
    let given = plan.output(&mut small, |_| (0.125, 1.5), &settings, None, &mut outputs);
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
        looped.lags(&[(0.0, gain); 6], &[(0.25, gain); 6], &settings, rate, &mut lags);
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
        plan.lags(&start, &end, &settings, rate, &mut lags);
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
        plan.lags(&start[..5], &end, &settings, rate, &mut untouched);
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
    plan.lags(&start, &end, &settings, rate, &mut lags);
    let steps = lags[0].steps;
    assert!(steps > 2, "{steps} substeps");
    let values: Vec<(f64, f64)> = (1..steps)
        .map(|j| (0.1 + 0.05 * small(j) / small(steps), 5.0))
        .collect();
    let primed = || {
        let mut memory = Memory::new(6, 1).expect("memory");
        let mut outputs = [0.0; 6];
        plan.output(&mut memory, |k| start[k], &settings, None, &mut outputs);
        memory
    };
    let sample = |lags: &[Lag], substeps: &[(f64, f64)]| {
        let mut memory = primed();
        let sampled = Sampled {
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
        &[law(0, 0.0), law(1, 0.0)],
        &[law(0, 1.0), law(1, 1.0)],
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
                    |s, out: &mut [(f64, f64)]| {
                        for (k, slot) in out.iter_mut().enumerate() {
                            *slot = law(k, (n - 1.0) + s);
                        }
                    },
                    &before,
                    &settings,
                    rate,
                );
            }
            plan.output(&mut memory, |k| law(k, n), &settings, None, &mut outputs);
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
        plan.output(memory, at, &settings, None, &mut outputs);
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
                |_, out: &mut [(f64, f64)]| {
                    for (k, slot) in out.iter_mut().enumerate() {
                        *slot = at(k);
                    }
                },
                &[0.0; 6],
                &relaxation,
                48_000.0,
            );
        }
        plan.output(memory, at, &relaxation, None, &mut outputs);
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
    one.output(&mut tiny, quiet, &settings, None, &mut outputs);
    one.output(&mut tiny, quiet, &settings, None, &mut outputs);
    let mut flushed = tiny.clone();
    flushed.flush(f64::from_bits(0x20b0_0000_0000_0000));
    assert_ne!(flushed, tiny);
    let mut none = tiny.clone();
    none.flush(0.0);
    assert_eq!(none, tiny);
    let mut loud = Memory::new(6, 1).expect("memory");
    one.output(&mut loud, at, &settings, None, &mut outputs);
    let mut unchanged = loud.clone();
    unchanged.flush(f64::from_bits(0x20b0_0000_0000_0000));
    assert_eq!(unchanged, loud);
    unchanged.flush(f64::MAX);
    assert_ne!(unchanged, loud);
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
                        |s, out: &mut [(f64, f64)]| {
                            for (k, slot) in out.iter_mut().enumerate() {
                                *slot = law(k, ((n - 1.0) + s) / rate);
                            }
                        },
                        &before,
                        &settings,
                        rate,
                    );
                }
                plan.output(&mut memory, |k| law(k, n / rate), &settings, None, &mut outputs);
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
                        |s, out: &mut [(f64, f64)]| {
                            for (k, slot) in out.iter_mut().enumerate() {
                                *slot = law(k, (n - 1.0) + s);
                            }
                        },
                        &before,
                        &settings,
                        48_000.0,
                    );
                }
                let sum = with.output(&mut memory, |k| law(k, n), &settings, None, &mut outputs);
                let plain_sum = without.output(&mut plain, |k| law(k, n), &settings, None, &mut expected);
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
                                |s, out: &mut [(f64, f64)]| {
                                    for (k, slot) in out.iter_mut().enumerate() {
                                        *slot = law(k, (n - 1.0) + s);
                                    }
                                },
                                &before,
                                &settings,
                                48_000.0,
                            );
                        }
                        plan.output(&mut memory, |k| law(k, n), &settings, None, &mut outputs);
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
                plan.output(&mut memory, |k| law(k, n), &settings, None, &mut outputs);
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

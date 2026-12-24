// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The jets of a graph whose loops feed back, and the jumps of their voices'
//! outputs (docs/MATH.md §9.6, §9.7, §10.10): each algorithm's loop at its
//! delay-free solution, κ as it is or scaled to a clamp, under the relaxation's
//! lag and with the recurrence's mean, against exact ones that their definition
//! checks, `scripts/jet_references.py`'s; and the relaxation's Y at instants inside a
//! sample, taken by the substeps that the sample's integration takes.

mod common;

use common::{Random, jets_near};
use core::f64::consts::TAU;
use keptone_engine::compile::FeedbackEdge;
use keptone_engine::configuration::{Configuration, Feedback, FeedbackModel};
use keptone_engine::feedback::{band_limited_jet, beta};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Kapteyn, Lag, Memory, Plan, Returned, Room, Sampled, Series};
use keptone_engine::jet::Jet;
use keptone_engine::positions::Side;
use keptone_engine::time::Instant;
use keptone_math::kapteyn::Table;
use keptone_math::{MinMax, sin2pi};
use keptone_model::graph::{Edge, Graph, Kind as EdgeKind};
use keptone_model::settings::Settings;
use keptone_model::voice::Algorithm;

/// The bounds of the references are first order in u; their terms of the order
/// of u² are far below this share of them.
const SECOND_ORDER: f64 = 1.0 + 1e-6;

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

/// A plan of a graph, its feedback edges at a κ.
fn plan_of(graph: &Graph, kappa: f64) -> Plan {
    let feedback: Vec<FeedbackEdge> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Feedback)
        .map(|edge| FeedbackEdge {
            from: edge.from,
            to: edge.to,
            kappa,
        })
        .collect();
    Plan::new(graph, &components(graph), &feedback)
}

/// A sample of a plan whose operators' θ and g go along lines, drawn, their loop
/// lagging by a lag or more: its two ends, its stages' lags and their operators' θ
/// and g at the substeps' instants, and what gives them at any instant.
struct Drawn {
    ends: [[(f64, f64); 6]; 2],
    lags: Vec<Lag>,
    substeps: Vec<(f64, f64)>,
}

impl Drawn {
    fn new(random: &mut Random, plan: &Plan, feedback: &Feedback) -> Self {
        let start: [(f64, f64); 6] = core::array::from_fn(|_| (random.unit(), 0.3 + 0.7 * random.unit()));
        let end = start.map(|(phase, gain)| (phase + 0.3 * random.unit(), gain * (0.8 + 0.4 * random.unit())));
        Self::between([start, end], plan, feedback)
    }

    /// The sample of a plan between two ends.
    fn between(ends: [[(f64, f64); 6]; 2], plan: &Plan, feedback: &Feedback) -> Self {
        let mut lags = vec![Lag { tau: 0.0, steps: 0 }; 6];
        plan.lags(Instant::at(0), [&ends[0], &ends[1]], feedback, RATE, &mut lags);
        let mut drawn = Self {
            ends,
            lags,
            substeps: Vec::new(),
        };
        let stages: Vec<Vec<usize>> = plan.feedback_stages().map(<[usize]>::to_vec).collect();
        for (order, lag) in stages.iter().zip(drawn.lags.clone()) {
            for j in 1..lag.steps {
                let share = small(j) / small(lag.steps);
                let there: Vec<(f64, f64)> = order.iter().map(|&k| drawn.at(share, k)).collect();
                drawn.substeps.extend(there);
            }
        }
        drawn
    }

    /// An operator's θ and g so many samples into it.
    fn at(&self, share: f64, k: usize) -> (f64, f64) {
        let [start, end] = self.ends;
        let between = |a: f64, b: f64| if share < 1.0 { (b - a).mul_add(share, a) } else { b };
        (between(start[k].0, end[k].0), between(start[k].1, end[k].1))
    }

    /// The same signals as a sample of another plan.
    fn of(&self, plan: &Plan, feedback: &Feedback) -> Self {
        Self::between(self.ends, plan, feedback)
    }

    fn sampled(&self) -> Sampled<'_> {
        Sampled {
            from: Instant::at(0),
            start: &self.ends[0],
            end: &self.ends[1],
            lags: &self.lags,
            substeps: &self.substeps,
        }
    }
}

/// The engine's rate of the relaxation's tests.
const RATE: f64 = 96_000.0;

/// The κ of their loops.
const KAPPA: f64 = 0.5;

/// A loop's output yᵇ at a value fed back, taken by its κ, so many samples into a sample, the
/// operators outside it, which `outputs` holds, held there (MATH §9.7): each of the
/// loop's in its order from its modulators' outputs, the value added where the feedback edge
/// enters.
fn yielded(graph: &Graph, order: &[usize], sample: &Drawn, outputs: &[f64; 6], (fed, elapsed): (f64, f64)) -> f64 {
    let mut outputs = *outputs;
    for &k in order {
        let mu: f64 = graph
            .edges()
            .iter()
            .filter(|edge| edge.to == k)
            .map(|edge| match edge.kind {
                EdgeKind::Feedback => fed,
                EdgeKind::Modulation => outputs[edge.from],
            })
            .sum();
        let (phase, gain) = sample.at(elapsed, k);
        outputs[k] = gain * sin2pi(phase + mu);
    }
    let edge = graph.edges().iter().find(|edge| edge.kind == EdgeKind::Feedback);
    outputs[edge.expect("a loop").from]
}

/// A small count as a binary64.
fn small(count: u64) -> f64 {
    f64::from(u32::try_from(count).expect("a small count"))
}

#[test]
fn the_relaxation_comes_to_an_instant_by_its_sample_s_substeps() {
    // The loops of algorithms 1, 4 and 6, of one operator, three and two, at FB 7
    // (MATH §9.6, §9.7, §10.10): up to instants inside a sample in their order, Y is
    // what it is straight from the sample's start; between two substeps' ends it
    // follows from the first of them by the trapezoidal rule's step over the time from
    // there; and at the sample's end it is what the sample's integration
    // gives, which it leaves to be taken from the start. κ holds still, or falls on its way to
    // its new value, over all of the sample or to its rest within it (§7.1, §9.1).
    let feedback = Configuration::new(&Settings::new(), RATE)
        .expect("a configuration")
        .feedback;
    let mut random = Random(0x0072_656c_6178);
    let (mut inside, mut most, mut worst) = (0, 0, 0.0_f64);
    for case in 0..300_u32 {
        let algorithm = Algorithm::new([1, 4, 6][usize::try_from(case % 3).expect("small")]).expect("an algorithm");
        let graph = Graph::of_algorithm(algorithm, true);
        let length = [0.0, 1.5, 0.6][usize::try_from(case / 3 % 3).expect("small")];
        let kappa = |elapsed: f64| {
            let left = if length > 0.0 {
                (1.0 - elapsed / length).at_least(0.0)
            } else {
                0.0
            };
            KAPPA.mul_add(left, KAPPA)
        };
        let mut plan = Plan::room(6).expect("room");
        let [old, new] = [plan_of(&graph, 2.0 * KAPPA), plan_of(&graph, KAPPA)];
        assert!(plan.copy_from(&old) && plan.succeed((&old, &new), Instant::at(0), length));
        let order = plan.feedback_stages().next().expect("a loop").to_vec();
        let entered = order[0];
        let sample = Drawn::new(&mut random, &plan, &feedback);
        let mut memory = Memory::new(6, 1).expect("memory");
        let mut outputs = [0.0; 6];
        // A memory renewed since the sample before has no lag to take.
        memory.enter();
        let there = |k: usize| sample.at(0.5, k);
        plan.relax(
            &mut memory,
            &sample.sampled(),
            &outputs,
            (0.5, there),
            (&feedback, RATE),
        );
        let anew = memory.inside(entered, feedback.model).expect("a loop");
        assert_eq!((anew.value, anew.lagging), (0.0, None), "case {case}, a memory renewed");
        plan.output(
            &mut memory,
            (Instant::at(0), |k| sample.ends[0][k]),
            &feedback,
            None,
            &mut outputs,
        );
        let at = |memory: &mut Memory, outputs: &[f64; 6], elapsed: f64| {
            let there = |k: usize| sample.at(elapsed, k);
            plan.relax(memory, &sample.sampled(), outputs, (elapsed, there), (&feedback, RATE));
            let returned = memory.inside(entered, feedback.model).expect("a loop");
            assert_eq!(returned.lagging, Some(true));
            returned.value
        };
        let before: Vec<f64> = memory.states().collect();
        let Lag { tau, steps } = sample.lags[0];
        most = most.max(steps);
        let mut instants: Vec<f64> = (0..5).map(|_| random.unit()).collect();
        instants.extend((1..=steps).map(|j| small(j) / small(steps)));
        instants.sort_by(f64::total_cmp);
        memory.enter();
        for elapsed in instants {
            let value = at(&mut memory, &outputs, elapsed);
            let mut straight = memory.clone();
            straight.enter();
            // The two within the roundings of a sample's substeps.
            assert!(
                (at(&mut straight, &outputs, elapsed) - value).abs() <= 1e-13,
                "case {case} at {elapsed}"
            );
            let last = (elapsed * small(steps)).floor() / small(steps);
            if elapsed > last {
                straight.enter();
                let first = if last > 0.0 {
                    at(&mut straight, &outputs, last)
                } else {
                    memory.states().nth(entered).expect("Y")
                };
                let a = (elapsed - last) / (2.0 * tau * RATE);
                let [from, to] = [(first, last), (value, elapsed)]
                    .map(|(fed, at)| yielded(&graph, &order, &sample, &outputs, (kappa(at) * fed, at)) - fed);
                // The step's solution is found to 2u and computed in some twenty
                // operations of numbers of 1 at the most, a loop's slope at most 2πκg
                // for each of three operators beside them.
                let error = a.mul_add(-(from + to), value - first).abs();
                worst = worst.at_least(error);
                assert!(error < 1e-13, "case {case} at {elapsed}: {error:e} off its step");
                inside += 1;
            }
        }
        assert_eq!(memory.states().collect::<Vec<f64>>(), before, "Y is left as it was");
        let end = at(&mut memory, &outputs, 1.0);
        plan.integrate(&mut memory, &sample.sampled(), &outputs, &feedback, RATE);
        let own = memory.states().nth(entered).expect("Y");
        assert!((own - end).abs() <= 1e-13, "case {case}: Y at the sample's end");
        // In the next sample, before a lag of its is taken, Y is that at its start.
        memory.enter();
        let next = memory.inside(entered, feedback.model).expect("a loop");
        assert!((next.value - own).abs() <= 1e-13 && next.lagging == Some(false));
    }
    println!("{inside} instants between substeps, {worst:.2e} off their steps at the worst");
    assert!(
        inside > 1000 && most > 8,
        "{inside} instants between substeps, {most} substeps"
    );
}

#[test]
fn the_relaxation_takes_each_of_its_loops_alone() {
    // A graph of two self-loops, OP1's and OP4's, each lagging by substeps of its
    // own, their loop gains up to 25: inside a sample each loop's Y is that of the
    // graph of it alone.
    let feedback = Configuration::new(&Settings::new(), RATE)
        .expect("a configuration")
        .feedback;
    let looped = |loops: &[usize]| {
        let edges = loops.iter().map(|&k| Edge {
            from: k,
            to: k,
            kind: EdgeKind::Feedback,
        });
        let graph = Graph::new(6, edges, 0..6).expect("a graph");
        plan_of(&graph, 4.0)
    };
    let mut random = Random(0x7477_6f6c_6f6f);
    let mut apart = 0;
    for case in 0..60 {
        let plan = looped(&[0, 3]);
        let sample = Drawn::new(&mut random, &plan, &feedback);
        apart += usize::from(sample.lags[0].steps != sample.lags[1].steps);
        let taken = |plan: &Plan, sample: &Drawn| {
            let mut memory = Memory::new(6, 1).expect("memory");
            let mut outputs = [0.0; 6];
            plan.output(
                &mut memory,
                (Instant::at(0), |k| sample.ends[0][k]),
                &feedback,
                None,
                &mut outputs,
            );
            memory.enter();
            let there = |k: usize| sample.at(0.4, k);
            plan.relax(
                &mut memory,
                &sample.sampled(),
                &outputs,
                (0.4, there),
                (&feedback, RATE),
            );
            [0, 3].map(|k| memory.inside(k, feedback.model).expect("an operator"))
        };
        let both = taken(&plan, &sample);
        for (place, entered) in [0, 3].into_iter().enumerate() {
            let alone = looped(&[entered]);
            let own = taken(&alone, &sample.of(&alone, &feedback))[place];
            assert_eq!(own.lagging, Some(true));
            let apart = (both[place].value - own.value).abs();
            assert!(
                apart <= 1e-12 && both[place].lagging == own.lagging,
                "case {case}, operator {entered}"
            );
        }
    }
    assert!(apart > 20, "{apart} samples of loops of different substeps");
}

/// The parts of a jet.
const fn parts(jet: Jet) -> [f64; 3] {
    [jet.value, jet.slope, jet.curvature]
}

/// A reference of a loop: its algorithm and its feedback's model, 0 delay-free, 1 a
/// clamp, 2 a lag and 3 a mean, κ, the value returned, the lag in samples and the
/// clamp, each operator's θ and g as jets, then each operator's output's jet and the
/// sum's.
struct Looped {
    algorithm: Algorithm,
    model: usize,
    x: Vec<f64>,
}

impl Looped {
    fn all() -> impl Iterator<Item = Self> {
        include_str!("data/jets.txt")
            .lines()
            .filter(|line| line.starts_with("loop "))
            .map(|line| {
                let words: Vec<&str> = line.split(' ').collect();
                Self {
                    algorithm: Algorithm::new(words[1].parse().expect("an algorithm")).expect("1 to 32"),
                    model: words[2].parse().expect("a model"),
                    x: words[3..].iter().map(|word| bits(word)).collect(),
                }
            })
    }

    fn plan(&self) -> Plan {
        plan_of(&Graph::of_algorithm(self.algorithm, true), self.x[0])
    }

    /// An operator's θ and g.
    fn at(&self, k: usize) -> (Jet, Jet) {
        let jet = |at: usize| Jet {
            value: self.x[at],
            slope: self.x[at + 1],
            curvature: self.x[at + 2],
        };
        (jet(4 + 6 * k), jet(7 + 6 * k))
    }

    /// Its feedback's settings: at an engine rate of 1 a lag of τ seconds is one of τ
    /// samples, which a loop gain of 1 or more takes whole.
    fn feedback(&self) -> Feedback {
        let default = Configuration::new(&Settings::new(), 48_000.0)
            .expect("a configuration")
            .feedback;
        Feedback {
            model: [
                FeedbackModel::Relaxation,
                FeedbackModel::Clamp,
                FeedbackModel::Relaxation,
                FeedbackModel::Dx7Discrete,
            ][self.model],
            tau_s: self.x[2],
            beta_clamp: self.x[3],
            ..default
        }
    }

    /// The operators' outputs' jets and the carriers' sum's under settings, from a
    /// value returned, whether the loop lags or not.
    fn jets(&self, feedback: &Feedback, value: f64, lagging: bool) -> [Jet; 7] {
        let returned = |_| {
            Some(Returned {
                value,
                lagging: Some(lagging),
            })
        };
        let mut outputs = [Jet::ZERO; 6];
        let mut room = Room::new(6).expect("memory");
        let sum = self
            .plan()
            .jets(
                ((Instant::at(0), Side::After), |k| Some(self.at(k))),
                returned,
                (feedback, 1.0, 0.5),
                None,
                &mut room,
                &mut outputs,
            )
            .expect("a loop's jets");
        core::array::from_fn(|k| outputs.get(k).copied().unwrap_or(sum))
    }
}

#[test]
fn a_loop_s_jets_lie_within_their_bounds() {
    let (mut cases, mut worst) = ([0; 4], [0.0_f64; 4]);
    for case in Looped::all() {
        let (algorithm, model, x) = (case.algorithm, case.model, &case.x);
        for (k, got) in case.jets(&case.feedback(), x[1], model == 2).into_iter().enumerate() {
            for (part, value) in parts(got).into_iter().enumerate() {
                let place = 40 + 9 * k + 3 * part;
                let (high, low, bound) = (x[place], x[place + 1], x[place + 2]);
                let error = ((value - high) - low).abs();
                let limit = bound * SECOND_ORDER;
                assert!(
                    error <= limit,
                    "algorithm {algorithm:?}, model {model}, output {k}, part {part}: {value:e}, exactly {high:e}: \
                     {error:e} > {limit:e}"
                );
                if limit > 0.0 {
                    worst[model] = worst[model].at_least(error / limit);
                }
            }
        }
        cases[model] += 1;
    }
    println!("{cases:?} loops by their models, the worst errors {worst:?} of their bounds");
    assert_eq!(cases, [96, 64, 96, 64]);
}

#[test]
fn a_loop_s_jets_take_its_output_s_value() {
    // A delay-free loop's, κ as it is and scaled to its clamp: the sum's value and
    // each operator's those that the output takes there, within the roundings of six
    // operators and of a solution.
    let mut scaled = 0;
    for case in Looped::all().filter(|case| case.model < 2) {
        let feedback = case.feedback();
        let mut memory = Memory::new(6, 1).expect("memory");
        let mut outputs = [0.0; 6];
        let at = |k: usize| (case.at(k).0.value, case.at(k).1.value);
        let sum = case
            .plan()
            .output(&mut memory, (Instant::at(0), at), &feedback, None, &mut outputs);
        let jets = case.jets(&feedback, case.x[1], false);
        for (jet, output) in jets.iter().zip(outputs.iter().chain([&sum])) {
            let apart = (jet.value - output).abs();
            assert!(apart <= 1e-11, "algorithm {:?}: {apart:e}", case.algorithm);
        }
        let free = Feedback {
            model: FeedbackModel::Relaxation,
            relaxation_onset: 0.999,
            ..feedback
        };
        scaled += usize::from(case.model == 1 && jets != case.jets(&free, case.x[1], false));
    }
    assert!(scaled > 30, "{scaled} loops scaled to their clamps");
}

#[test]
fn a_lag_that_the_samples_do_not_resolve_is_taken_as_none_or_as_one_sample() {
    // Below a loop gain of 1 a lag of less than a sample leaves the loop at its
    // delay-free solution, derivatives and all; from 1 on it is taken as a sample.
    for case in Looped::all() {
        let feedback = case.feedback();
        match case.model {
            0 => {
                let brief = Feedback {
                    relaxation_onset: -0.5,
                    tau_s: 0.9,
                    ..feedback
                };
                let solved = case.jets(&feedback, case.x[1], false);
                let given = case.jets(&brief, case.x[1], false);
                let alike = given.iter().zip(&solved).all(|(&a, &b)| jets_near(a, b, 1e-9));
                assert!(alike, "{:?}: {given:?} against {solved:?}", case.algorithm);
            }
            2 => {
                let [brief, whole] = [0.3, 1.0].map(|tau_s| Feedback { tau_s, ..feedback });
                let one = case.jets(&whole, case.x[1], true);
                let given = case.jets(&brief, case.x[1], true);
                let alike = given.iter().zip(&one).all(|(&a, &b)| jets_near(a, b, 1e-9));
                assert!(alike, "{:?}: {given:?} against {one:?}", case.algorithm);
            }
            _ => {}
        }
    }
}

/// The jets of a self-loop's band-limited form, from its value and its point form's
/// jets, whose frequency moves as its phase says and the logarithm of the frequency
/// along a line (MATH §10.10), at a κ that holds still.
fn formed((value, point): (f64, Jet), (phase, gain): (Jet, Jet), feedback: &Feedback, table: &Table) -> Jet {
    let frequency = Jet {
        value: phase.slope,
        slope: phase.curvature,
        curvature: phase.curvature * phase.curvature / phase.slope,
    };
    let loop_gain = Jet {
        value: beta(KAPPA, gain.value),
        ..Jet::constant(KAPPA) * gain * TAU
    };
    band_limited_jet(
        (value, point),
        phase,
        (gain, loop_gain),
        frequency,
        &feedback.band,
        table,
    )
}

#[test]
fn a_self_loop_takes_its_band_limited_form_s_jets_where_its_output_takes_the_form() {
    // OP1 feeding back alone, and with OP2 modulating it, at β 0.6 and a frequency
    // rising from 0.1175 cycles a sample, which puts the fourth harmonic in the taper:
    // with the table at hand the first's jets are those of the form (MATH §9.5,
    // §10.10), whose value the output takes, its frequency moving as its phase says,
    // and the second's those of its solution, as is a lag's where the onset lies below
    // β; and where the loop comes to lag there, the form's value goes on by the lag.
    let table = Table::new(0.8, 0.5 * f64::EPSILON).expect("the defaults");
    let feedback = Configuration::new(&Settings::new(), 48_000.0)
        .expect("a configuration")
        .feedback;
    let lagging = Feedback {
        relaxation_onset: 0.2,
        tau_s: 20.0,
        ..feedback
    };
    let edge = |from: usize, kind: EdgeKind| Edge { from, to: 0, kind };
    let own = edge(0, EdgeKind::Feedback);
    let graphs = [vec![own], vec![own, edge(1, EdgeKind::Modulation)]].map(|edges| Graph::new(2, edges, [0]));
    let gain = 0.6 / (TAU * KAPPA);
    let at = |k: usize| {
        let bend = Jet {
            value: gain,
            slope: 1e-3,
            curvature: -1e-5,
        };
        Some(if k == 0 {
            (
                Jet {
                    value: 0.2,
                    slope: 0.1175,
                    curvature: 2e-3,
                },
                bend,
            )
        } else {
            (Jet::line(0.7, 0.01), Jet::constant(0.1))
        })
    };
    let mut terms = vec![0.0; table.len()];
    let mut taken = |graph: &Graph, (feedback, lags): (&Feedback, bool), form: bool| {
        let returned = |_| {
            Some(Returned {
                value: 0.1,
                lagging: Some(lags),
            })
        };
        let series = form.then_some(Kapteyn {
            table: &table,
            room: &mut terms,
        });
        let mut outputs = [Jet::ZERO; 2];
        let mut room = Room::new(2).expect("memory");
        plan_of(graph, KAPPA)
            .jets(
                ((Instant::at(0), Side::After), at),
                returned,
                (feedback, 1.0, 0.5),
                series,
                &mut room,
                &mut outputs,
            )
            .expect("a loop's jets")
    };
    let [alone, modulated] = graphs.map(|graph| graph.expect("a graph"));
    let [form, point] = [true, false].map(|form| taken(&alone, (&feedback, false), form));
    assert!((form.value - point.value).abs() > 1e-4, "{form:?} beside {point:?}");
    let mut own = vec![0.0; table.len()];
    let output = plan_of(&alone, KAPPA).output(
        &mut Memory::new(2, 1).expect("memory"),
        (Instant::at(0), |k| {
            at(k).map(|(phase, gain)| (phase.value, gain.value)).expect("a jet")
        }),
        &feedback,
        Some(Series {
            table: &table,
            room: &mut own,
            frequency: &|_| 0.1175,
        }),
        &mut [0.0; 2],
    );
    // Each within some u of the form's terms, of which there are some hundreds, and
    // their derivatives by the phase of up to some 10³.
    assert!((form.value - output).abs() <= 1e-12, "the output's own form");
    let expected = formed((form.value, point), at(0).expect("a jet"), &feedback, &table);
    assert!(jets_near(form, expected, 1e-10), "{form:?} against {expected:?}");
    let [with, without] = [true, false].map(|form| taken(&modulated, (&feedback, false), form));
    assert!(jets_near(with, without, 1e-12), "a modulated loop");
    let [with, without] = [true, false].map(|form| taken(&alone, (&lagging, true), form));
    assert!(jets_near(with, without, 1e-12), "a lag");
    let [came, solved] = [true, false].map(|form| taken(&alone, (&lagging, false), form));
    assert!((solved.value - point.value).abs() <= 1e-12, "a loop that comes to lag");
    assert!((solved.slope - point.slope).abs() > 1e-4, "{solved:?} beside {point:?}");
    let expected = Jet {
        value: form.value,
        ..solved
    };
    assert!(jets_near(came, expected, 1e-12), "a loop that comes to lag");
}

#[test]
fn a_loop_that_no_model_solves_gives_no_jets_of_its_own() {
    // OP1 and OP2 in a loop, OP1 feeding itself back besides: more than one feedback
    // edge closes their component, which is silent (MATH §9.7), whatever its operators
    // gave before in the same room, and OP3 beside it is heard alone.
    let feedback = Configuration::new(&Settings::new(), 48_000.0)
        .expect("a configuration")
        .feedback;
    let edge = |from: usize, to: usize, kind: EdgeKind| Edge { from, to, kind };
    let looped = [
        edge(0, 0, EdgeKind::Feedback),
        edge(0, 1, EdgeKind::Modulation),
        edge(1, 0, EdgeKind::Feedback),
    ];
    let [plain, silent] = [Vec::new(), looped.to_vec()].map(|edges| {
        let graph = Graph::new(3, edges, [0, 1, 2]).expect("a graph");
        plan_of(&graph, KAPPA)
    });
    let at = |k: usize| {
        let phase = [0.1, 0.2, 0.3][k];
        Some((Jet::line(phase, 0.01), Jet::line(1.0, 1e-3)))
    };
    let mut room = Room::new(3).expect("memory");
    let mut outputs = [Jet::ZERO; 3];
    let mut jets = |plan: &Plan| {
        let sum = plan.jets(
            ((Instant::at(0), Side::After), at),
            |_| None,
            (&feedback, 1.0, 0.5),
            None,
            &mut room,
            &mut outputs,
        );
        (sum.expect("jets"), outputs)
    };
    let (sum, all) = jets(&plain);
    assert!(jets_near(sum, all[0] + all[1] + all[2], 1e-12));
    let (sum, left) = jets(&silent);
    assert_eq!(left[..2], [Jet::ZERO, Jet::ZERO]);
    assert!(jets_near(left[2], all[2], 1e-12) && jets_near(sum, all[2], 1e-12));
}

#[test]
fn a_loop_that_comes_to_lag_starts_from_its_solution() {
    // Where the sample before had no lag, the output there takes the delay-free
    // solution, whatever the value returned, and Y goes on from it: the jets are those
    // of a loop that lags and returns that solution, within what its last bits move.
    let mut looped = 0;
    for case in Looped::all().filter(|case| case.model == 2) {
        let feedback = case.feedback();
        let from = case.plan().feedback_stages().next().expect("a loop").len();
        let given = case.jets(&feedback, case.x[1], false);
        let last = {
            let graph = Graph::of_algorithm(case.algorithm, true);
            let edge = graph.edges().iter().find(|edge| edge.kind == EdgeKind::Feedback);
            edge.expect("a loop").from
        };
        let lagging = case.jets(&feedback, given[last].value, true);
        for (a, b) in given.iter().zip(&lagging) {
            for (a, b) in parts(*a).into_iter().zip(parts(*b)) {
                assert!(
                    (a - b).abs() <= 1e-9 * (1.0 + a.abs()),
                    "{:?}: {a:e}, {b:e}",
                    case.algorithm
                );
            }
        }
        looped += usize::from(from > 1);
    }
    assert!(looped > 0, "no loop of several operators");
}

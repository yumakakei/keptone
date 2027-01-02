// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Graphs whose operators lie on loops that several feedback edges close (docs/MATH.md §9.6,
//! §16): random ones over stretches of time, what their edges feed back heard at once, late or
//! both, on its way or not, each by itself and the four cases of a graph side by side, against
//! integrals of their carriers' sum, and the outputs that are fed back at their ends, that
//! `scripts/loop_references.py` computes to 26 digits.

use keptone_engine::graph::evaluation::Plan;
use keptone_engine::graph::evaluation::flow::abreast::{SIDE, Steps};
use keptone_engine::graph::evaluation::panels::{Feeding, Hint, Loops, Nodes, Signal, Stretch, Turns, Weight};
use keptone_math::series::Series;
use keptone_math::{MinMax, cos2pi};
use keptone_model::graph::{Edge, Graph, Kind};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The frequencies of the integrals' weights, in cycles a sample.
const FREQUENCIES: [f64; 3] = [0.0, 0.2, 0.45];

/// How far from its exact value an integral may lie, in u of the carriers' largest gains times its length, and an
/// output that is fed back, and what is fed back late of it, at the end, in u of its largest gain: where nothing
/// lags, and where anything does, whose errors grow from step to step. Each is some twice the most
/// that these graphs' errors come to; a corner missed, a step too few or an edge forgotten gives thousands.
const SOLVED: f64 = 24.0;
const LAGGING: f64 = 48.0;

/// An operator that is fed back, its output at a stretch's end and what is fed back late of it there, each as a sum of
/// two numbers.
struct End {
    operator: usize,
    given: [f64; 2],
    lagged: [f64; 2],
}

/// A case of the references.
struct Case {
    length: f64,
    lag: f64,
    signals: Vec<Signal>,
    /// The edges between operators, and what each carries: a modulation a factor, and a feedback edge what it feeds
    /// back at once and late.
    modulations: Vec<(usize, usize, Series)>,
    feedback: Vec<(usize, usize, Feeding)>,
    carriers: Vec<usize>,
    /// What is fed back late at the start of each operator that is, in their order.
    lagged: Vec<f64>,
    integrals: Vec<[f64; 2]>,
    ends: Vec<End>,
}

/// The cases of the references.
fn cases() -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    for line in include_str!("data/loops.txt").lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let index = |word: &str| word.parse::<usize>().expect("an operator");
        let numbers = |words: &[&str]| -> Vec<f64> {
            let of = |word: &&str| f64::from_bits(u64::from_str_radix(word, 16).expect("a binary64"));
            words.iter().map(of).collect()
        };
        let line = |value: f64, slope: f64| Series::line(value, slope);
        match words[0] {
            "#" => {}
            "case" => {
                let [length, lag] = numbers(&words[1..])[..] else {
                    panic!("{words:?}");
                };
                cases.push(Case {
                    length,
                    lag,
                    signals: Vec::new(),
                    modulations: Vec::new(),
                    feedback: Vec::new(),
                    carriers: Vec::new(),
                    lagged: Vec::new(),
                    integrals: Vec::new(),
                    ends: Vec::new(),
                });
            }
            name => {
                let case = cases.last_mut().expect("a case first");
                match name {
                    "operator" => {
                        let [start, speed, bend, size, rate] = numbers(&words[1..])[..] else {
                            panic!("{words:?}");
                        };
                        // x is half of the length times 1 + s.
                        let along = Series::line(case.length / 2.0, case.length / 2.0);
                        case.signals.push(Signal {
                            turns: Turns {
                                start: (start, 0.0),
                                speed: (speed, 0.0),
                                bend: along.times(&along).scaled(bend),
                            },
                            gain: Series::power(size, rate),
                        });
                    }
                    "modulation" => {
                        let of = numbers(&words[3..]);
                        case.modulations
                            .push((index(words[1]), index(words[2]), line(of[0], of[1])));
                    }
                    "feedback" => {
                        let of = numbers(&words[3..]);
                        let feeding = Feeding {
                            at_once: line(of[0], of[1]),
                            lagged: line(of[2], of[3]),
                        };
                        case.feedback.push((index(words[1]), index(words[2]), feeding));
                    }
                    "carriers" => case.carriers = words[1..].iter().map(|word| index(word)).collect(),
                    "lagged" => case.lagged = numbers(&words[1..]),
                    "integral" => {
                        let of = numbers(&words[1..]);
                        case.integrals.push([of[0], of[1]]);
                    }
                    "end" => {
                        let of = numbers(&words[2..]);
                        case.ends.push(End {
                            operator: index(words[1]),
                            given: [of[0], of[1]],
                            lagged: [of[2], of[3]],
                        });
                    }
                    _ => panic!("{words:?}"),
                }
            }
        }
    }
    cases
}

/// A case on its way: its plan, and the integrals up to where its panels have come.
struct Run {
    case: Case,
    plan: Plan,
    feedings: Vec<Feeding>,
    weights: Vec<Weight>,
    loops: Loops,
    hint: Hint,
    room: Nodes,
    left: u64,
    sums: [f64; 3],
    reached: f64,
}

/// A case's stretch, from the parts of its run that it takes.
macro_rules! stretch {
    ($run:expr) => {
        Stretch {
            half: $run.case.length / 2.0,
            signals: &$run.case.signals,
            feedings: &$run.feedings,
            weights: &$run.weights,
            lag: $run.case.lag,
        }
    };
}

impl Run {
    fn new(case: Case) -> Self {
        let edge = |from, to, kind| Edge { from, to, kind };
        let modulations = case
            .modulations
            .iter()
            .map(|(from, to, _)| edge(*from, *to, Kind::Modulation));
        let feedback = case
            .feedback
            .iter()
            .map(|(from, to, _)| edge(*from, *to, Kind::Feedback));
        let carriers = case.carriers.iter().copied();
        let graph = Graph::new(6, modulations.chain(feedback), carriers).expect("a graph");
        let plan = Plan::new(&graph).expect("memory");
        let weights = plan.edges().map(|lead| {
            let mut own = case.modulations.iter();
            let own = own.find(|(from, to, _)| (*from, *to) == (lead.from, lead.to));
            own.map_or(Weight::ONE, |(_, _, factor)| Weight::of(factor))
        });
        let weights = weights.collect();
        let mut feedings = vec![Feeding::NONE; plan.edges().count()];
        let mut closing = 0;
        for edge in plan.loops().flat_map(|ring| ring.closing) {
            let mut own = case.feedback.iter();
            let own = own.find(|(from, to, _)| (*from, *to) == (edge.from, edge.to));
            feedings[edge.edge] = own.expect("a feedback edge").2;
            closing += 1;
        }
        assert_eq!(closing, case.feedback.len(), "each closes a loop");
        let mut loops = Loops::new(6).expect("room");
        for (end, lagged) in case.ends.iter().zip(&case.lagged) {
            loops.set(end.operator, *lagged);
        }
        let mut run = Self {
            case,
            plan,
            feedings,
            weights,
            loops,
            hint: Hint::NONE,
            room: Nodes::new(6, 240.0, 1.0).expect("room"),
            left: u64::MAX,
            sums: [0.0; 3],
            reached: 0.0,
        };
        run.plan.begin(&stretch!(run), &mut run.loops, &mut run.room, run.left);
        run
    }

    /// Takes it on until it waits for steps: whether it has come to its end.
    fn go_on(&mut self) -> bool {
        let one = Series::still(1.0);
        let (sums, reached) = (&mut self.sums, &mut self.reached);
        self.plan.over(
            &stretch!(self),
            (0.0, &one),
            (&mut self.loops, &mut self.hint),
            &mut self.room,
            &mut self.left,
            |panel, values| {
                *reached = panel.start + panel.length;
                let of = panel
                    .rule
                    .nodes
                    .as_flattened()
                    .iter()
                    .zip(panel.rule.weights.as_flattened());
                for ((node, weight), value) in of.zip(values.as_flattened()) {
                    let place = panel.length.mul_add(*node, panel.start);
                    for (sum, frequency) in sums.iter_mut().zip(FREQUENCIES) {
                        *sum += panel.length * weight * value * cos2pi(frequency * place);
                    }
                }
            },
        )
    }

    /// Takes it on alone until it comes to its end.
    fn finish(&mut self) {
        while !self.go_on() {
            self.room.step(stretch!(self));
        }
    }

    /// Holds what it came to against the exact values: whether anything lags, and the errors, in u, of its integrals and
    /// of the outputs that are fed back.
    fn judged(&self, label: &str) -> (usize, [f64; 2]) {
        let case = &self.case;
        assert_eq!(self.reached.to_bits(), case.length.to_bits(), "{label}");
        let gain = |k: usize| case.signals[k].gain.largest(1.0);
        let gains: f64 = case.carriers.iter().map(|k| gain(*k)).sum();
        let lags = case.feedback.iter().any(|(_, _, feeding)| feeding.lags());
        let errors = self.sums.iter().zip(&case.integrals);
        let scale = gains * case.length.at_least(1.0) * U;
        let error = errors
            .map(|(sum, exact)| ((sum - exact[0]) - exact[1]).abs() / scale)
            .fold(0.0, f64::at_least);
        let mut ended = 0.0_f64;
        for end in &case.ends {
            let off = |given: Option<f64>, exact: [f64; 2]| {
                let given = given.expect("what is fed back is known");
                ((given - exact[0]) - exact[1]).abs() / (gain(end.operator) * U)
            };
            ended = ended.at_least(off(self.loops.given(end.operator), end.given));
            let lagged = if lags { end.lagged } else { end.given };
            ended = ended.at_least(off(self.loops.lagged(end.operator), lagged));
        }
        let within = if lags { LAGGING } else { SOLVED };
        assert!(
            error <= within && ended <= within,
            "{label}: {error:.1}u and {ended:.1}u"
        );
        (usize::from(lags), [error, ended])
    }
}

/// The worst errors where nothing lags and where anything does.
fn told(errors: &[(usize, [f64; 2])]) -> [[f64; 2]; 2] {
    let mut worst = [[0.0_f64; 2]; 2];
    for (kind, errors) in errors {
        for (worst, error) in worst[*kind].iter_mut().zip(errors) {
            *worst = worst.at_least(*error);
        }
    }
    worst
}

#[test]
fn loops_that_several_edges_close_have_the_integrals_of_their_exact_sum() {
    let runs = cases().into_iter().enumerate().map(|(n, case)| {
        let mut run = Run::new(case);
        run.finish();
        run.judged(&format!("case {n}"))
    });
    let errors: Vec<_> = runs.collect();
    assert!(errors.len() >= 80, "{}", errors.len());
    println!("the worst errors, in u: {:.1?} of {}", told(&errors), errors.len());
}

/// The same where the steps of the cases of one graph are taken side by side, of which one hears nothing late,
/// one nothing at once and two both, each with a stretch, a lag and laws of its own.
#[test]
fn loops_side_by_side_have_the_integrals_of_their_exact_sums() {
    let mut runs: Vec<Run> = cases().into_iter().map(Run::new).collect();
    let mut steps = Steps::new(6).expect("room");
    let mut errors = Vec::new();
    for (n, runs) in runs.chunks_mut(4).enumerate() {
        assert!(runs.len() <= SIDE);
        let mut over = [false; 4];
        while over.contains(&false) {
            for (run, over) in runs.iter_mut().zip(&mut over) {
                *over = *over || run.go_on();
            }
            let waiting = runs.iter_mut().zip(&over).filter(|(_, over)| !**over);
            steps.take(waiting.filter_map(|(run, _)| run.room.waiting(stretch!(run))));
        }
        errors.extend(
            runs.iter()
                .enumerate()
                .map(|(k, run)| run.judged(&format!("case {k} of graph {n}"))),
        );
    }
    println!("the worst errors, in u: {:.1?}", told(&errors));
}

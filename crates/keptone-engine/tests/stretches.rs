// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A voice's graph over stretches of time (docs/MATH.md §8.2, §8.4, §9, §11, §16): the DX7's 32
//! algorithms with moving pitches and gains, their loops still, solved at once and lagging, and
//! their edges' factors 1 or their own, on their way or not, against integrals of their
//! carriers' sum that `scripts/stretch_references.py` computes to 26 digits; how many panels a
//! stretch takes, and what it does where fewer are left; and a loop that another operator
//! modulates.

use core::f64::consts::{LOG2_E, PI, TAU};

use keptone_engine::graph::evaluation::Plan;
use keptone_engine::graph::evaluation::flow::abreast::{SIDE, Steps};
use keptone_engine::graph::evaluation::panels::{Feeding, Hint, Loops, Nodes, Panel, Signal, Stretch, Turns, Weight};
use keptone_math::panel::Eight;
use keptone_math::series::Series;
use keptone_math::{MinMax, cos2pi, exp2, log2, sin2pi, sinc};
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::voice::Algorithm;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// How far from its exact value an integral may lie, in u of the carriers' largest gains times
/// its length, and a loop's output at the end, in u of its largest gain, where nothing lags: some
/// three times the most that these graphs' errors come to, 4.2. Each node's error is up to some
/// hundreds of that, each operator passing its modulators' on by up to 4π, and they fall either
/// way from node to node; a corner missed, a step too few or a panel too long gives thousands.
/// The loop's output has the errors of that one instant: so it may lie as much further away as it moves
/// more with its operators' phases than a lone sine does with its own, 2π of its gain a turn.
const SOLVED: f64 = 12.0;

/// The same where a loop lags, whose errors grow from step to step and fall otherwise with every
/// change of the steps' lengths: some twice the most, 12.
const LAGGING: f64 = 24.0;

/// What edges carry where every factor is 1.
const WHOLE: &[Weight] = &[Weight::ONE; 36];

/// The frequencies of the integrals' weights, in cycles a sample.
const FREQUENCIES: [f64; 3] = [0.0, 0.2, 0.45];

/// The numbers of the references' lines.
fn rows() -> Vec<Vec<f64>> {
    include_str!("data/stretches.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let numbers = line.split_whitespace();
            numbers
                .map(|bits| f64::from_bits(u64::from_str_radix(bits, 16).expect("a binary64 in hexadecimal")))
                .collect()
        })
        .collect()
}

/// The plan of an algorithm from 0 on, and the operators that its feedback edge leaves and enters.
fn plan_of(algorithm: u8) -> (Plan, usize, usize) {
    let graph = Graph::of_algorithm(Algorithm::from_step(algorithm).expect("an algorithm"), true);
    let edge = graph
        .edges()
        .iter()
        .find(|edge| edge.kind == Kind::Feedback)
        .expect("a loop");
    (Plan::new(&graph).expect("memory"), edge.from, edge.to)
}

/// What a plan's edges feed back where those by which loops close from one operator to another do so much, and the
/// others nothing.
fn fed(plan: &Plan, given: &[((usize, usize), Feeding)]) -> Vec<Feeding> {
    let mut feedings = vec![Feeding::NONE; plan.edges().count()];
    for closing in plan.loops().flat_map(|ring| ring.closing) {
        let own = given.iter().find(|(ends, _)| *ends == (closing.from, closing.to));
        feedings[closing.edge] = own.map_or(Feeding::NONE, |(_, feeding)| *feeding);
    }
    feedings
}

/// What a panel has at each of its nodes: the node's place in the stretch, its weight in an integral over the
/// panel, and the value there.
fn nodes<'a>(panel: &Panel, values: &'a [Eight]) -> impl Iterator<Item = (f64, f64, f64)> + 'a {
    let &Panel { start, length, rule } = panel;
    assert_eq!(values.len(), rule.nodes.len());
    let of = rule.nodes.as_flattened().iter().zip(rule.weights.as_flattened());
    of.zip(values.as_flattened())
        .map(move |((node, weight), value)| (length.mul_add(*node, start), length * weight, *value))
}

/// How many nodes a panel has.
fn count(values: &[Eight]) -> usize {
    values.as_flattened().len()
}

/// A line of the references: a graph and what it does over a stretch.
struct Case {
    row: Vec<f64>,
    /// The algorithm from 0 on.
    algorithm: u8,
    plan: Plan,
    /// The operators that the loop's feedback edge leaves and enters.
    giver: usize,
    taker: usize,
    signals: Vec<Signal>,
    feedings: Vec<Feeding>,
    weights: Vec<Weight>,
}

impl Case {
    fn new(row: Vec<f64>) -> Self {
        let half = row[1] / 2.0;
        let algorithm = (0..32)
            .find(|step| f64::from(*step).to_bits() == row[0].to_bits())
            .expect("an algorithm");
        let (plan, giver, taker) = plan_of(algorithm);
        let operators = row[3..33].as_chunks::<5>().0.iter();
        let signals = operators.map(|&[start, speed, bend, size, rate]| {
            let along = Series::line(half, half);
            Signal {
                turns: Turns {
                    start: (start, 0.0),
                    speed: (speed, 0.0),
                    bend: along.times(&along).scaled(bend),
                },
                gain: Series::power(size, rate),
            }
        });
        let signals = signals.collect();
        let feedings = fed(
            &plan,
            &[(
                (giver, taker),
                Feeding {
                    at_once: Series::line(row[33], row[34]),
                    lagged: Series::line(row[35], row[36]),
                },
            )],
        );
        // Those of the modulations in the plan's order, in which the loop's edge lies among them.
        let mut factors = row[38..56].as_chunks::<3>().0.iter();
        let weights = plan.edges().map(|lead| {
            if (lead.from, lead.to) == (giver, taker) {
                Weight::ONE
            } else {
                let &[factor, slope, curve] = factors.next().expect("a factor");
                let square = Series::line(0.0, 1.0).times(&Series::line(0.0, curve));
                Weight::of(&Series::line(factor, slope).plus(&square))
            }
        });
        let weights = weights.collect();
        Self {
            row,
            algorithm,
            plan,
            giver,
            taker,
            signals,
            feedings,
            weights,
        }
    }

    fn stretch(&self) -> Stretch<'_> {
        Stretch {
            half: self.row[1] / 2.0,
            signals: &self.signals,
            feedings: &self.feedings,
            weights: &self.weights,
            lag: self.row[2],
        }
    }
}

/// A case on its way: the integrals up to where its panels have come.
struct Run<'a> {
    case: &'a Case,
    loops: Loops,
    hint: Hint,
    room: Nodes,
    left: u64,
    sums: [f64; 3],
    panels: usize,
    reached: f64,
}

impl<'a> Run<'a> {
    /// One that has begun.
    fn new(case: &'a Case) -> Self {
        let mut run = Self {
            case,
            loops: Loops::new(6).expect("room"),
            hint: Hint::NONE,
            room: Nodes::new(6, 240.0, 1.0).expect("room"),
            left: u64::MAX,
            sums: [0.0; 3],
            panels: 0,
            reached: 0.0,
        };
        run.loops.set(case.giver, case.row[37]);
        case.plan
            .begin(&case.stretch(), &mut run.loops, &mut run.room, run.left);
        run
    }

    /// Takes it on until it waits for steps: whether it has come to its end.
    fn go_on(&mut self) -> bool {
        let one = Series::still(1.0);
        let (sums, panels, reached) = (&mut self.sums, &mut self.panels, &mut self.reached);
        self.case.plan.over(
            &self.case.stretch(),
            (0.0, &one),
            (&mut self.loops, &mut self.hint),
            &mut self.room,
            &mut self.left,
            |panel, values| {
                // Where one of the graph's parts has come to the stretch's end, the next one starts.
                if panel.start == 0.0 && *panels > 0 {
                    assert_eq!(reached.to_bits(), self.case.row[1].to_bits());
                } else {
                    assert_eq!(panel.start.to_bits(), reached.to_bits());
                }
                *reached = panel.start + panel.length;
                *panels += 1;
                for (place, weight, value) in nodes(panel, values) {
                    for (sum, frequency) in sums.iter_mut().zip(FREQUENCIES) {
                        *sum += weight * value * cos2pi(frequency * place);
                    }
                }
            },
        )
    }

    /// Holds what it came to against the exact values: of what kind of loops it is, none that sounds,
    /// one solved at once or one that lags, and the errors of its integrals and of its loop's output.
    fn judged(&self) -> (usize, [f64; 2]) {
        let Self { case, loops, .. } = self;
        let (row, length) = (&case.row, case.row[1]);
        assert_eq!(self.reached.to_bits(), length.to_bits());
        let gain = |k: usize| case.signals[k].gain.largest(1.0);
        let gains: f64 = case.plan.carriers().iter().map(|k| gain(*k)).sum();
        let still = |series: &Series| series.holds() && series.middle() == 0.0;
        let edges = case.plan.edges().zip(&case.feedings);
        let mut looped = edges.filter(|(lead, _)| (lead.from, lead.to) == (case.giver, case.taker));
        let (_, feeding) = looped.next().expect("a loop");
        let kind = match (still(&feeding.at_once), still(&feeding.lagged)) {
            (true, true) => 0,
            (false, true) => 1,
            _ => 2,
        };
        let error = (0..3)
            .map(|i| ((self.sums[i] - row[56 + 2 * i]) - row[57 + 2 * i]).abs() / (gains * length.at_least(1.0)))
            .fold(0.0, f64::at_least);
        let given = loops.given(case.giver);
        let sways = (row[66] / TAU).at_least(1.0);
        let fed = (given.unwrap_or(row[62]) - row[62]).abs() / (gain(case.giver) * sways);
        let label = format!(
            "algorithm {}, {length:.3} samples in {} panels",
            case.algorithm + 1,
            self.panels
        );
        let within = if kind == 2 { LAGGING } else { SOLVED };
        assert!(error <= within * U, "{label}: {:.1}u", error / U);
        assert_eq!(given.is_none(), kind == 0, "{label}");
        assert!(fed <= within * U, "{label}: the loop {:.1}u", fed / U);
        (kind, [error / U, fed / U])
    }
}

/// The worst errors of the integrals and of the loops' outputs, of graphs without feedback, with loops
/// solved at once and with loops that lag.
#[derive(Default)]
struct Worst([[f64; 2]; 3], usize);

impl Worst {
    fn take(&mut self, (kind, errors): (usize, [f64; 2])) {
        let worst = &mut self.0[kind];
        *worst = [worst[0].at_least(errors[0]), worst[1].at_least(errors[1])];
        self.1 += 1;
    }
}

#[test]
fn a_graph_over_a_stretch_has_the_integrals_of_its_exact_sum() {
    let mut worst = Worst::default();
    for row in rows() {
        let case = Case::new(row);
        let mut run = Run::new(&case);
        while !run.go_on() {
            run.room.step(case.stretch());
        }
        worst.take(run.judged());
    }
    println!("the worst errors, in u: {:.1?} of {}", worst.0, worst.1);
}

/// The same where the steps of the loops are taken side by side, up to eight of one kind at once, each
/// with a stretch, a lag and laws of its own.
#[test]
fn graphs_side_by_side_have_the_integrals_of_their_exact_sums() {
    let mut cases: Vec<Case> = rows().into_iter().map(Case::new).collect();
    // Those whose loops are alike come after one another.
    cases.sort_by_key(|case| (case.giver, case.taker));
    let mut next = cases.iter().map(Run::new);
    let mut lanes: [Option<Run<'_>>; SIDE] = core::array::from_fn(|_| None);
    let mut steps = Steps::new(6).expect("room");
    let mut worst = Worst::default();
    loop {
        for lane in &mut lanes {
            while let Some(run) = lane.take().or_else(|| next.next()) {
                let run = lane.insert(run);
                if run.room.waiting(run.case.stretch()).is_some() || !run.go_on() {
                    break;
                }
                worst.take(run.judged());
                *lane = None;
            }
        }
        let waiting = lanes.iter_mut().flatten();
        if !steps.take(waiting.filter_map(|run| run.room.waiting(run.case.stretch()))) {
            break;
        }
    }
    assert_eq!(worst.1, cases.len());
    println!("the worst errors, in u: {:.1?}", worst.0);
}

/// Runs a plan over a stretch by itself, the steps of its loops taken as it waits for them.
fn run(
    plan: &Plan,
    stretch: &Stretch<'_>,
    scale: (f64, &Series),
    (loops, hint): (&mut Loops, &mut Hint),
    room: &mut Nodes,
    left: &mut u64,
    mut give: impl FnMut(&Panel, &[Eight]),
) {
    plan.begin(stretch, loops, room, *left);
    while !plan.over(stretch, scale, (loops, hint), room, left, &mut give) {
        room.step(*stretch);
    }
}

/// The signals of steady sines: each one's phase at the start, its speed in turns a sample and
/// its gain.
fn steady(sines: &[[f64; 3]]) -> Vec<Signal> {
    let of = |&[start, speed, gain]: &[f64; 3]| Signal {
        turns: Turns {
            start: (start, 0.0),
            speed: (speed, 0.0),
            bend: Series::ZERO,
        },
        gain: Series::still(gain),
    };
    sines.iter().map(of).collect()
}

/// Takes signals over 16 samples by operators side by side, as many as there are, as far as the panels
/// left let it: the integrals of the output with the weights, the panels taken, and where the last of
/// them ends.
fn side_by_side(signals: &[Signal], left: &mut u64, weights_of: &[f64], hint: &mut Hint) -> (Vec<f64>, u64, f64) {
    let graph = Graph::new(signals.len(), [], 0..signals.len()).expect("a graph");
    let plan = Plan::new(&graph).expect("memory");
    let feedings = vec![Feeding::NONE; signals.len()];
    let stretch = Stretch {
        half: 8.0,
        signals,
        feedings: &feedings,
        weights: WHOLE,
        lag: 1.0,
    };
    let mut loops = Loops::new(signals.len()).expect("room");
    let mut room = Nodes::new(signals.len(), 240.0, 1.0).expect("room");
    let one = Series::still(1.0);
    let (mut sums, mut panels, mut reached) = (vec![0.0_f64; weights_of.len()], 0, 0.0);
    run(
        &plan,
        &stretch,
        (0.0, &one),
        (&mut loops, hint),
        &mut room,
        left,
        |panel, values| {
            panels += 1;
            reached = panel.start + panel.length;
            for (place, weight, value) in nodes(panel, values) {
                for (sum, frequency) in sums.iter_mut().zip(weights_of) {
                    *sum += weight * value * cos2pi(frequency * place);
                }
            }
        },
    );
    (sums, panels, reached)
}

/// The panels hold a sine with a weight at any frequency up to the Nyquist frequency, the most
/// that the output's kernel has: their integrals against sin 2π(θ + fx) cos 2πνx's own, a sinc
/// each for f + ν and f − ν; and in no more panels than such a product asks for, one for some
/// 32 turns of it at the least, once a voice's stretches have found that out.
#[test]
fn a_sine_takes_the_panels_that_its_product_with_the_kernel_asks_for() {
    let weights_of = [0.0, 0.2, 0.45, 0.5];
    let mut worst = 0.0_f64;
    for step in 0..80 {
        let (start, speed) = (0.13 * f64::from(step), 0.05 * exp2(f64::from(step) / 10.0));
        let mut sines = [[0.0; 3]; 6];
        sines[2] = [start, speed, 1.0];
        let (signals, mut hint) = (steady(&sines), Hint::NONE);
        for _ in 0..20 {
            side_by_side(&signals, &mut { u64::MAX }, &[], &mut hint);
        }
        let mut left = u64::MAX;
        let (sums, panels, _) = side_by_side(&signals, &mut left, &weights_of, &mut hint);
        // Where each part has its own, the five that give nothing count as one each.
        let silent = u64::MAX - left - panels;
        assert!(silent == 0 || silent == 5, "{speed} turns a sample: {silent}");
        let most = (16.0 * (speed + 0.5) / 32.0).ceil();
        assert!(
            f64::from(u32::try_from(panels).expect("few")) <= most,
            "{speed} turns: {panels} beyond {most}"
        );
        for (sum, weight) in sums.iter().zip(weights_of) {
            let part = |f: f64| 8.0 * sinc(16.0 * f) * sin2pi(8.0f64.mul_add(f, start));
            let exact = part(speed + weight) + part(speed - weight);
            // The phase of the sine at a node is within u of the fraction of a turn that it is taken
            // at, the weight's within 16νu turns, and the sums within some u of their terms' sizes.
            let bound = TAU.mul_add(speed + 1.0, 4.0) * 16.0 * U;
            let error = (sum - exact).abs();
            assert!(
                error <= bound,
                "{speed} turns, weight {weight}: {error:e} beyond {bound:e}"
            );
            worst = worst.at_least(error / bound);
        }
    }
    println!("the worst error of a sine's integral {worst:.3} of its bound");
}

/// The fewest nodes by which a bound that knows nothing of the phases has the integral of a stretch whose
/// carrier turns so fast, modulated so deeply by one that turns as fast, both in turns: over the panels of
/// one length, Gauss–Legendre's rules of up to 64 nodes and the heights of the ellipse, each within a 1/32 of
/// an octave of ρ.
fn fewest_nodes((speed, depth): (f64, f64), length: f64) -> f64 {
    let grown = |radians: f64| radians * LOG2_E + log2(exp2(-2.0 * radians * LOG2_E) + 1.0) - 1.0;
    let far = 2.0 / PI * (1.0 + log2(PI * 240.0) / LOG2_E);
    // log₂ of what is left out over ε of a panel by an ellipse.
    let left_out = |panel: f64, ratio: f64| {
        let (height, reach) = (
            0.25 * panel * (ratio - 1.0 / ratio),
            0.25 * panel * (ratio + 1.0 / ratio),
        );
        let own = TAU * speed * height;
        let heard = if depth > 0.0 {
            depth * (exp2(own * LOG2_E) - exp2(-own * LOG2_E)) / 2.0
        } else {
            0.0
        };
        grown(PI * height)
            + 18.0 * (height / 240.0) * (height / 240.0) * LOG2_E
            + log2(2.0 * reach + panel + far)
            + grown(own + TAU * heard)
    };
    let holds = |count: u32, nodes: u32| {
        let panel = length / f64::from(count);
        (2..=256).any(|k| {
            let ratio = exp2(f64::from(k) / 32.0);
            let rule = 1.0 - 2.0 * f64::from(nodes) * log2(ratio) - log2(1.0 - 1.0 / (ratio * ratio));
            left_out(panel, ratio) + rule <= -50.0
        })
    };
    let rules = (8..=64).step_by(8);
    let of = |count: u32| {
        rules
            .clone()
            .find(|&nodes| holds(count, nodes))
            .map(|nodes| f64::from(count * nodes))
    };
    let first = (1..).find_map(|count| of(count).map(|nodes| (count, nodes)));
    let (first, nodes) = first.expect("a cut");
    (first + 1..=first + 3).filter_map(of).fold(nodes, f64::at_most)
}

/// A voice's stretches take hardly more nodes anywhere than such a bound asks for, and fewer in all, their panels
/// found from what the stretches before asked for (§11.2): of a carrier by itself and one modulated, at speeds that
/// double from one to the next and halve again, over stretches of one length and of two in turns,
/// from the tenth that is like the ones before it on.
#[test]
fn a_voice_s_stretches_take_few_nodes() {
    let (plan, ..) = plan_of(4);
    let feedings = [Feeding::NONE; 6];
    let (mut worst, mut sums) = (0.0_f64, [0.0_f64; 2]);
    for depth in [0.0, 0.05, 0.5, 3.0] {
        for lengths in [[16.0, 16.0], [5.0, 5.0], [0.7, 0.7], [16.0, 1.5], [6.0, 0.1]] {
            let mut hint = Hint::NONE;
            let mut loops = Loops::new(6).expect("room");
            let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
            for step in (0_i32..=7).chain((0..7).rev()) {
                let speed = 0.01 * exp2(f64::from(step));
                let mut sines = [[0.0; 3]; 6];
                (sines[0], sines[1]) = ([0.1, speed, 1.0], [0.3, speed, depth]);
                let signals = steady(&sines);
                let mut taken = [0.0_f64; 2];
                for n in 0..60 {
                    let half = lengths[n % 2] / 2.0;
                    let stretch = Stretch {
                        half,
                        signals: &signals,
                        feedings: &feedings,
                        weights: WHOLE,
                        lag: 1.0,
                    };
                    let (one, mut left, mut nodes) = (Series::still(1.0), u64::MAX, 0);
                    let give = |_: &Panel, values: &[Eight]| nodes += count(values);
                    run(
                        &plan,
                        &stretch,
                        (0.0, &one),
                        (&mut loops, &mut hint),
                        &mut room,
                        &mut left,
                        give,
                    );
                    if n >= 10 {
                        taken[n % 2] += f64::from(u32::try_from(nodes).expect("few")) / 25.0;
                    }
                }
                for (taken, length) in taken.iter().zip(lengths) {
                    let fewest = fewest_nodes((speed, depth), length);
                    let label = format!("{speed} turns, {depth} deep, {length} of {lengths:?}: {taken} for {fewest}");
                    assert!(taken <= &fewest.mul_add(1.25, 8.0), "{label}");
                    worst = worst.at_least((taken - 8.0) / fewest);
                    sums = [sums[0] + taken, sums[1] + fewest];
                }
            }
        }
    }
    println!(
        "at the worst {worst:.3} of the fewest and 8 more; in all {:.3}",
        sums[0] / sums[1]
    );
    assert!(sums[0] <= 0.9 * sums[1], "{sums:?}");
}

/// A voice that asked for more panels than were left finds its next ones as a new voice does, once it
/// asks for no more than any other: a carrier by itself, and one whose loop lags.
#[test]
fn a_voice_that_asked_for_too_much_goes_on_as_a_new_one() {
    let (plan, source, taker) = plan_of(4);
    for lagged in [0.0, 0.4] {
        let feeding = Feeding {
            lagged: Series::still(lagged),
            ..Feeding::NONE
        };
        let feedings = fed(&plan, &[((source, taker), feeding)]);
        let mut hint = Hint::NONE;
        let played = |hint: &mut Hint, speed: f64, mut left: u64| {
            let mut sines = [[0.0; 3]; 6];
            (sines[0], sines[taker]) = ([0.1, speed, 1.0], [0.3, speed, 0.5]);
            let (signals, one) = (steady(&sines), Series::still(1.0));
            let stretch = Stretch {
                half: 8.0,
                signals: &signals,
                feedings: &feedings,
                weights: WHOLE,
                lag: 1.5,
            };
            let mut loops = Loops::new(6).expect("room");
            let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
            let (mut nodes, mut whole) = (0, 0.0);
            let give = |panel: &Panel, values: &[Eight]| {
                nodes += count(values);
                whole += panel.length;
            };
            run(
                &plan,
                &stretch,
                (0.0, &one),
                (&mut loops, hint),
                &mut room,
                &mut left,
                give,
            );
            (nodes, whole)
        };
        for _ in 0..3 {
            let (_, whole) = played(&mut hint, 1e9, 1000);
            assert!(whole < 1.0, "{whole} samples, {lagged} late");
            let [(given, whole), (new, _)] = [&mut hint, &mut { Hint::NONE }].map(|hint| played(hint, 0.02, 1000));
            assert_eq!(whole, 16.0, "{lagged} late");
            assert!(given <= new, "{given} nodes for {new}, {lagged} late");
        }
    }
}

/// A stretch takes its panels from those that are left: as many as it asks for where there are
/// so many; and where there are fewer it falls silent on its way, with none left for what follows.
#[test]
fn a_stretch_that_asks_for_more_panels_than_are_left_falls_silent() {
    let signals = steady(&[[0.1, 19.0, 1.0]]);
    let taken = |left: &mut u64| side_by_side(&signals, left, &[0.0], &mut { Hint::NONE });
    let mut left = u64::MAX;
    let (whole, count, end) = taken(&mut left);
    assert_eq!(end, 16.0);
    assert!(count > 8, "{count}");
    assert_eq!(left, u64::MAX - count);
    let mut left = 2 * count;
    for rest in [count, 0] {
        assert_eq!(taken(&mut left), (whole.clone(), count, end));
        assert_eq!(left, rest);
    }
    assert_eq!(taken(&mut left), (vec![0.0], 0, 0.0));
    let mut before = 0;
    for few in 1..count {
        let mut left = few;
        let (_, panels, reached) = taken(&mut left);
        assert!(
            panels <= few && reached < 16.0 && left == 0,
            "{few}: {panels} up to {reached}"
        );
        // None any more once even panels twice as long would not reach the end.
        assert!(
            panels >= before && (panels == 0 || 2 * panels >= few),
            "{few}: {panels}"
        );
        before = panels;
    }
    assert!(2 * before >= count, "{before} of {count}");
    // An operator beside it that gives nothing counts as one panel.
    let mut left = 100;
    let (_, panels, _) = side_by_side(&steady(&[[0.1, 19.0, 1.0], [0.2, 1.0, 0.0]]), &mut left, &[], &mut {
        Hint::NONE
    });
    assert_eq!((panels, left), (count, 99 - count));
}

/// A loop that another operator modulates, solved at once, and one that the first modulates, are
/// known at the end of a stretch as their equations have them there, whatever bends the
/// modulator's phase on the way.
#[test]
fn a_modulated_loop_is_known_at_a_stretch_s_end() {
    let edge = |from, to, kind| Edge { from, to, kind };
    let edges = [
        edge(0, 1, Kind::Modulation),
        edge(1, 1, Kind::Feedback),
        edge(1, 2, Kind::Modulation),
        edge(2, 2, Kind::Feedback),
    ];
    let graph = Graph::new(3, edges, [2]).expect("a graph");
    let plan = Plan::new(&graph).expect("memory");
    let mut signals = steady(&[[0.1, 0.1, 0.3], [0.2, 0.05, 0.4], [0.35, 0.02, 0.5]]);
    // 0.01x², x the time from the start, 4 + 4s.
    let along = Series::line(4.0, 4.0);
    signals[0].turns.bend = along.times(&along).scaled(0.01);
    // Loop gains of 2π·0.25·0.4 = 0.63 and 0.79, which the flow takes, and of 0.25 and 0.31, which it
    // leaves to the panels' nodes.
    for kappas in [[0.25, 0.25], [0.1, 0.1], [0.1, 0.25], [0.25, 0.1]] {
        let [first, second] = kappas.map(|kappa| Feeding {
            at_once: Series::still(kappa),
            lagged: Series::ZERO,
        });
        let feedings = fed(&plan, &[((1, 1), first), ((2, 2), second)]);
        let stretch = Stretch {
            half: 4.0,
            signals: &signals,
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.0,
        };
        // The loops' outputs at a place, from iterations that come as much nearer each time as the loop
        // gain is small.
        let solved =
            |gain: f64, turns: f64, kappa: f64| (0..200).fold(0.0, |y: f64, _| gain * sin2pi(kappa.mul_add(y, turns)));
        let exact = |x: f64| {
            let modulator = 0.3 * sin2pi((0.01 * x).mul_add(x, 0.1f64.mul_add(x, 0.1)));
            let first = solved(0.4, 0.05f64.mul_add(x, 0.2) + modulator, kappas[0]);
            [first, solved(0.5, 0.02f64.mul_add(x, 0.35) + first, kappas[1])]
        };
        let mut loops = Loops::new(3).expect("room");
        let mut room = Nodes::new(3, 240.0, 1.0).expect("room");
        let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut left,
            |panel, values| {
                for (place, _, value) in nodes(panel, values) {
                    let [_, sum] = exact(place);
                    assert!((value - sum).abs() <= 32.0 * U, "{kappas:?}: {value} for {sum}");
                }
            },
        );
        for (k, exact) in (1..).zip(exact(8.0)) {
            let given = loops.given(k).expect("a loop that is known");
            assert!(
                (given - exact).abs() <= 32.0 * U,
                "{kappas:?}, {k}: {given} for {exact}"
            );
            assert_eq!(loops.lagged(k), Some(given));
        }
    }
}

/// What an edge carries is the series that it has been given, whether that bends or not.
#[test]
fn what_an_edge_carries_is_its_series() {
    for terms in [[0.5, 0.0, 0.0], [0.5, -0.25, 0.0], [0.5, -0.25, 2.0]] {
        let given = Series::bent(terms);
        assert_eq!(Weight::of(&given).series(), given);
    }
}

/// A loop that begins to feed something back, late and at once, has been fed back until then what it gives
/// by itself: one operator's, and the last's of the three on algorithm 4's, while what the edges between them
/// carry is half at that moment and on its way.
#[test]
fn a_loop_that_begins_has_heard_what_it_gives_without_itself() {
    for (algorithm, order) in [(0, &[5_usize][..]), (3, &[5, 4, 3])] {
        let (plan, giver, taker) = plan_of(algorithm);
        assert_eq!((order[0], order[order.len() - 1]), (taker, giver));
        let sines = [0.05, 0.6, 0.15, 0.3, 0.45, 0.2].map(|turns| [turns, 0.01, 0.4]);
        let feedings = fed(
            &plan,
            &[(
                (giver, taker),
                Feeding {
                    at_once: Series::still(0.1),
                    lagged: Series::still(0.2),
                },
            )],
        );
        let signals = steady(&sines);
        let weights = [Weight::of(&Series::line(0.75, 0.25)); 36];
        let run = |loops: &mut Loops, feedings: &[Feeding]| {
            let stretch = Stretch {
                half: 0.5,
                signals: &signals,
                feedings,
                weights: &weights,
                lag: 1.5,
            };
            let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
            let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
            run(
                &plan,
                &stretch,
                (0.0, &one),
                (loops, &mut hint),
                &mut room,
                &mut left,
                |_, _| {},
            );
            loops.lagged(giver)
        };
        // After a stretch in which nothing is fed back.
        let mut begun = Loops::new(6).expect("room");
        assert_eq!(run(&mut begun, &[Feeding::NONE; 6]), None);
        let mut known = Loops::new(6).expect("room");
        known.set(
            giver,
            order
                .iter()
                .fold(0.0, |heard, &k| 0.4 * sin2pi(0.5f64.mul_add(heard, sines[k][0]))),
        );
        let [begun, known] = [begun, known].map(|mut loops| run(&mut loops, &feedings).expect("a loop that is known"));
        assert!(
            (begun - known).abs() <= 8.0 * U,
            "algorithm {}: {begun} for {known}",
            algorithm + 1
        );
    }
}

/// Loops whose gain comes near to 1 ask for few nodes, their steps being short near one phase of
/// each turn alone: the loop of algorithm 4 and the operator that hears itself on algorithm 1 below
/// three others, over a voice's stretches from one phase to the next.
#[test]
fn a_loop_near_a_gain_of_1_asks_for_few_nodes() {
    for (algorithm, gain, over, most) in [(3, 0.386, 3, 160.0), (0, 2.0, 1, 1200.0)] {
        let (plan, giver, taker) = plan_of(algorithm);
        let feeding = Feeding {
            at_once: Series::still((0..over).fold(0.89, |kappa, _| kappa / (TAU * gain))),
            ..Feeding::NONE
        };
        let feedings = fed(&plan, &[((giver, taker), feeding)]);
        let mut loops = Loops::new(6).expect("room");
        let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
        let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
        let mut nodes = 0;
        for stretch in 0..100 {
            let start = f64::from(stretch) * 0.088;
            let sines = [0.0, 0.13, 0.26, 0.39, 0.52, 0.65].map(|turns| [(start + turns) % 1.0, 0.0055, gain]);
            let stretch = Stretch {
                half: 8.0,
                signals: &steady(&sines),
                feedings: &feedings,
                weights: WHOLE,
                lag: 1.5,
            };
            run(
                &plan,
                &stretch,
                (0.0, &one),
                (&mut loops, &mut hint),
                &mut room,
                &mut left,
                |_, values| nodes += count(values),
            );
        }
        let count = f64::from(u32::try_from(nodes).expect("few")) / 100.0;
        println!("algorithm {}: {count} nodes a stretch", algorithm + 1);
        assert!(count < most, "algorithm {}: {count} nodes a stretch", algorithm + 1);
    }
}

/// A loop that lags and that another operator modulates, whose output moves as its gain alone
/// does, its phase resting at a quarter of a turn: the same as that loop by itself with so much
/// more of a phase.
#[test]
fn a_lagging_loop_hears_what_lies_outside_of_it() {
    let looped = |k: usize| Edge {
        from: k,
        to: k,
        kind: Kind::Feedback,
    };
    let modulates = Edge {
        from: 1,
        to: 0,
        kind: Kind::Modulation,
    };
    let alone = Graph::new(1, [looped(0)], [0]).expect("a graph");
    let heard = Graph::new(2, [looped(0), modulates], [0]).expect("a graph");
    let gain = Series::line(0.2, 0.15);
    let mut signals = steady(&[[0.1, 0.12, 0.6], [0.25, 0.0, 1.0]]);
    signals[1].gain = gain;
    let mut bent = signals[..1].to_vec();
    // The gain from the stretch's start on, and what it has there.
    bent[0].turns.bend = gain.raised(-gain.at(-1.0));
    bent[0].turns.start.0 += gain.at(-1.0);
    let feeding = Feeding {
        at_once: Series::still(0.03),
        lagged: Series::still(0.4),
    };
    let ended = |graph: &Graph, signals: &[Signal]| {
        let plan = Plan::new(graph).expect("memory");
        let feedings = fed(&plan, &[((0, 0), feeding)]);
        let stretch = Stretch {
            half: 8.0,
            signals,
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.5,
        };
        let mut loops = Loops::new(signals.len()).expect("room");
        loops.set(0, 0.3);
        let mut room = Nodes::new(signals.len(), 240.0, 1.0).expect("room");
        let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
        let mut sum = 0.0;
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut left,
            |panel, values| {
                sum += nodes(panel, values)
                    .map(|(_, weight, value)| weight * value)
                    .sum::<f64>();
            },
        );
        [Some(sum), loops.given(0), loops.lagged(0)].map(|value| value.expect("a loop that is known"))
    };
    let (alone, heard) = (ended(&alone, &bent), ended(&heard, &signals));
    for (alone, heard) in alone.iter().zip(heard) {
        assert!(alone.abs() > 0.01, "{alone}: a loop that gives something");
        assert!((alone - heard).abs() <= 2.0 * LAGGING * U * 16.0, "{heard} for {alone}");
    }
}

/// A loop that a silent carrier alone hears asks for nothing of the panels, one of which so holds more of
/// its steps than are kept at once. It goes on through them all the same, and what the other carriers
/// give is what they give without it.
#[test]
fn a_loop_that_nobody_hears_leaves_the_others_as_they_are() {
    // On algorithm 2 the first operator hears the second, which hears itself, and the third is a carrier.
    let (plan, source, taker) = plan_of(1);
    let run = |heard: f64, lagged: f64| {
        let mut sines = [[0.0; 3]; 6];
        sines[0] = [0.4, 0.01, heard];
        sines[taker] = [0.1, 0.7, 2.0];
        sines[2] = [0.2, 0.05, 1.0];
        let feeding = Feeding {
            lagged: Series::still(lagged),
            ..Feeding::NONE
        };
        let feedings = fed(&plan, &[((source, taker), feeding)]);
        let stretch = Stretch {
            half: 8.0,
            signals: &steady(&sines),
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.5,
        };
        let mut loops = Loops::new(6).expect("room");
        loops.set(source, 0.3);
        let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
        let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
        let (mut sum, mut whole, mut panels) = (0.0, 0.0, 0);
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut left,
            |panel, values| {
                assert!(
                    panel.start == 0.0 || (panel.start - whole).abs() <= 16.0 * U,
                    "{panel:?} after {whole}"
                );
                sum += nodes(panel, values)
                    .map(|(_, weight, value)| weight * value)
                    .sum::<f64>();
                (whole, panels) = (panel.start + panel.length, panels + 1);
            },
        );
        assert_eq!(whole, 16.0);
        (sum, loops.lagged(source), u64::MAX - left - panels)
    };
    let (alone, ..) = run(0.0, 0.0);
    // A sine's own integral over 16 samples.
    let exact = (cos2pi(0.2) - cos2pi(0.2 + 0.05 * 16.0)) / (TAU * 0.05);
    assert!((alone - exact).abs() <= 64.0 * U, "{alone} for {exact}");
    let (given, unheard, steps) = run(0.0, 0.5);
    assert!(steps > 100, "{steps} steps");
    assert!((given - alone).abs() <= 64.0 * U, "{given} for {alone}");
    let (_, heard, _) = run(1.0, 0.5);
    let [unheard, heard] = [unheard, heard].map(|lagged| lagged.expect("a loop that is known"));
    assert!((unheard - heard).abs() <= 1e-12, "{unheard} for {heard}");
}

/// A voice whose loop feeds back little at first and then lags, later on again little: what it gives over each stretch
/// is what one gives that keeps nothing from the stretches before, whatever panels these took.
#[test]
fn a_loop_that_begins_to_lag_takes_no_panel_of_the_stretches_before() {
    let (plan, source, taker) = plan_of(4);
    let sines = [
        [0.1, 0.01, 0.8],
        [0.3, 0.012, 0.2],
        [0.2, 0.014, 0.7],
        [0.4, 0.016, 0.1],
        [0.6, 0.02, 0.9],
        [0.7, 0.015, 0.3],
    ];
    let signals = steady(&sines);
    let [mut kept, mut new] = [0, 1].map(|_| Loops::new(6).expect("room"));
    let mut hint = Hint::new(6).expect("room");
    for (n, share) in [0.0, 0.0, 0.05, 0.05, 0.4, 0.4, 0.05, 0.0].into_iter().enumerate() {
        let mut feedings = [Feeding::NONE; 6];
        let lags = share > 0.1;
        feedings[taker] = Feeding {
            at_once: Series::still(if lags { 0.0 } else { share }),
            lagged: Series::still(if lags { share } else { 0.0 }),
        };
        let stretch = Stretch {
            half: 8.0,
            signals: &signals,
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.5,
        };
        let sum = |loops: &mut Loops, hint: &mut Hint| {
            let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
            let (one, mut left, mut sum) = (Series::still(1.0), u64::MAX, 0.0);
            run(
                &plan,
                &stretch,
                (0.0, &one),
                (loops, hint),
                &mut room,
                &mut left,
                |panel, values| {
                    sum += nodes(panel, values)
                        .map(|(_, weight, value)| weight * value)
                        .sum::<f64>();
                },
            );
            (sum, loops.lagged(source))
        };
        let (given, end) = sum(&mut kept, &mut hint);
        let (expected, alone) = sum(&mut new, &mut { Hint::NONE });
        assert!(
            (given - expected).abs() <= LAGGING * U * 2.4 * 16.0,
            "stretch {n}: {given} for {expected}"
        );
        assert_eq!(end.is_some(), alone.is_some());
        let apart = end.zip(alone).map_or(0.0, |(end, alone)| end - alone);
        assert!(apart.abs() <= LAGGING * U, "stretch {n}: {end:?} for {alone:?}");
    }
}

/// What nobody hears leaves what sounds as it is: operators above one that gives nothing, whatever they do, and
/// those of a loop that only such a one hears, while what gives nothing itself is 0 to those that hear it.
#[test]
fn what_nobody_hears_changes_nothing() {
    let run = |algorithm: u8, silent: usize, deep: f64| {
        let (plan, giver, taker) = plan_of(algorithm);
        let mut sines = [
            [0.1, 0.021, 0.9],
            [0.3, 0.034, 0.8],
            [0.6, 0.012, 0.7],
            [0.7, 0.045, 0.6],
            [0.2, 0.026, 0.8],
            [0.4, 0.017, 0.5],
        ];
        // The operators above the silent one, and the loop, which lies above it as well.
        for sine in &mut sines[silent + 1..] {
            sine[2] = deep;
        }
        sines[silent][2] = 0.0;
        let feedings = fed(
            &plan,
            &[(
                (giver, taker),
                Feeding {
                    at_once: Series::still(0.02),
                    lagged: Series::still(0.2 * deep),
                },
            )],
        );
        let stretch = Stretch {
            half: 8.0,
            signals: &steady(&sines),
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.5,
        };
        let mut loops = Loops::new(6).expect("room");
        let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
        // Something of the last stretch at the nodes, which nobody is to take.
        let (one, mut hint) = (Series::still(1.0), Hint::NONE);
        let mut own = [[0.3, 0.02, 1.0]; 6];
        own[silent][2] = 0.5;
        let before = Stretch {
            signals: &steady(&own),
            ..stretch
        };
        run(
            &plan,
            &before,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut { u64::MAX },
            |_, _| {},
        );
        let (mut sums, mut count) = ([0.0; 3], 0);
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut { u64::MAX },
            |panel, values| {
                count += values.len();
                for (place, weight, value) in nodes(panel, values) {
                    for (sum, frequency) in sums.iter_mut().zip(FREQUENCIES) {
                        *sum += weight * value * cos2pi(frequency * place);
                    }
                }
            },
        );
        (sums, count)
    };
    // On algorithm 1 the operators 6, 5 and 4 one above the other lie above the third, a carrier, and on
    // algorithm 16 the fourth hears nobody but the fifth hears the sixth, which hears itself.
    for (algorithm, silent) in [(0, 2), (0, 3), (0, 4), (15, 4)] {
        let [(faint, few), (loud, many)] = [0.1, 30.0].map(|deep| run(algorithm, silent, deep));
        assert!(faint[0].abs() > 0.1, "{faint:?}");
        for (faint, loud) in faint.iter().zip(loud) {
            assert!(
                (faint - loud).abs() <= 64.0 * U,
                "{algorithm}, {silent}: {faint} and {loud}"
            );
        }
        assert_eq!(few, many, "{algorithm}, {silent}");
    }
}

/// Two loops that hear nothing of one another, whose steps are taken together, and a carrier beside them: the sum of
/// what each gives by itself.
#[test]
fn loops_apart_from_one_another_go_on_side_by_side() {
    let sines = [
        [0.1, 0.03, 1.0],
        [0.3, 0.05, 1.5],
        [0.6, 0.02, 0.8],
        [0.7, 0.11, 0.9],
        [0.2, 0.9, 0.7],
    ];
    let feeding = |lagged: f64| Feeding {
        at_once: Series::still(0.03),
        lagged: Series::still(lagged),
    };
    // Each carrier with what it hears and what feeds back.
    let run = |own: &[usize]| {
        let edge = |from, to, kind| Edge { from, to, kind };
        let mut edges = Vec::new();
        for (carrier, looped) in [(0, 1), (2, 3)] {
            if own.contains(&carrier) {
                edges.push(edge(looped, carrier, Kind::Modulation));
                edges.push(edge(looped, looped, Kind::Feedback));
            }
        }
        let graph = Graph::new(5, edges, own.iter().copied()).expect("a graph");
        let plan = Plan::new(&graph).expect("memory");
        let mut signals = steady(&sines);
        for k in [0, 2, 4] {
            if !own.contains(&k) {
                signals[k].gain = Series::ZERO;
            }
        }
        let feedings = fed(&plan, &[((1, 1), feeding(0.3)), ((3, 3), feeding(0.5))]);
        let stretch = Stretch {
            half: 8.0,
            signals: &signals,
            feedings: &feedings,
            weights: WHOLE,
            lag: 1.5,
        };
        let mut loops = Loops::new(5).expect("room");
        let mut room = Nodes::new(5, 240.0, 1.0).expect("room");
        let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
        let (mut sums, mut panels) = ([0.0; 3], 0);
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut left,
            |panel, values| {
                panels += 1;
                for (place, weight, value) in nodes(panel, values) {
                    for (sum, frequency) in sums.iter_mut().zip(FREQUENCIES) {
                        *sum += weight * value * cos2pi(frequency * place);
                    }
                }
            },
        );
        (sums, [1, 3].map(|k| loops.lagged(k)), panels)
    };
    let (all, ends, panels) = run(&[0, 2, 4]);
    let alone = [0, 2, 4].map(|k| run(&[k]));
    assert!(panels > 2, "{panels}");
    for (i, all) in all.iter().enumerate() {
        let sum: f64 = alone.iter().map(|(sums, ..)| sums[i]).sum();
        assert!((all - sum).abs() <= LAGGING * U * 2.5 * 16.0, "{all} for {sum}");
    }
    for (k, (all, alone)) in ends.iter().zip([alone[0].1[0], alone[1].1[1]]).enumerate() {
        let [all, alone] = [*all, alone].map(|end| end.expect("a loop that is known"));
        assert!(
            (all - alone).abs() <= LAGGING * U * 1.5 && all.abs() > 0.01,
            "{k}: {all} for {alone}"
        );
    }
}

/// A lag shorter than a sample, whose loop is run in steps of its own time: a stretch of 4
/// samples with a lag of 0.4 leaves its loop where one of 16 with a lag of 1.6 leaves it, whose
/// operators turn four times as slowly, a case like those of the references.
#[test]
fn a_lag_shorter_than_a_sample_runs_as_one_drawn_out() {
    let (plan, giver, taker) = plan_of(4);
    let ended = |drawn_out: f64| {
        let mut signals = steady(&[
            [0.1, 0.2, 0.5],
            [0.2, 0.3, 0.7],
            [0.3, 0.25, 0.4],
            [0.4, 0.1, 0.6],
            [0.5, 0.35, 0.8],
            [0.6, 0.15, 1.9],
        ]);
        for signal in &mut signals {
            signal.turns.speed.0 /= drawn_out;
        }
        let feedings = fed(
            &plan,
            &[(
                (giver, taker),
                Feeding {
                    at_once: Series::still(0.05),
                    lagged: Series::still(0.4),
                },
            )],
        );
        let stretch = Stretch {
            half: 2.0 * drawn_out,
            signals: &signals,
            feedings: &feedings,
            weights: WHOLE,
            lag: 0.4 * drawn_out,
        };
        let mut loops = Loops::new(6).expect("room");
        loops.set(giver, 0.3);
        let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
        let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            &mut left,
            |_, _| {},
        );
        [loops.given(giver), loops.lagged(giver)].map(|value| value.expect("a loop that is known"))
    };
    assert_eq!((giver, taker), (5, 5), "algorithm 5's loop is operator 6's own");
    let (short, long) = (ended(1.0), ended(4.0));
    for (short, long) in short.iter().zip(long) {
        assert!(long.abs() > 0.01, "{long}: a loop that gives something");
        assert!((short - long).abs() <= 2.0 * LAGGING * U * 1.9, "{short} for {long}");
    }
}

/// The steps of a lagging loop are paid as its panels are: a stretch that has just enough of
/// them for both sounds to its end, one with fewer falls silent on its way, and none is left.
#[test]
fn a_lagging_loop_s_steps_count_as_panels() {
    let (plan, giver, taker) = plan_of(4);
    let signals = steady(&[[0.1, 0.6, 1.9]; 6]);
    let feedings = fed(
        &plan,
        &[(
            (giver, taker),
            Feeding {
                at_once: Series::still(0.05),
                lagged: Series::still(0.4),
            },
        )],
    );
    let stretch = Stretch {
        half: 8.0,
        signals: &signals,
        feedings: &feedings,
        weights: WHOLE,
        lag: 1.5,
    };
    let sounded = |left: &mut u64| {
        let mut loops = Loops::new(6).expect("room");
        let mut room = Nodes::new(6, 240.0, 1.0).expect("room");
        let (one, mut hint) = (Series::still(1.0), Hint::NONE);
        let (mut panels, mut reached) = (0, 0.0);
        run(
            &plan,
            &stretch,
            (0.0, &one),
            (&mut loops, &mut hint),
            &mut room,
            left,
            |panel, _| {
                panels += 1;
                reached = panel.start + panel.length;
            },
        );
        (panels, reached)
    };
    let mut left = u64::MAX;
    let (panels, reached) = sounded(&mut left);
    let asked = u64::MAX - left;
    assert_eq!(reached, 16.0);
    assert!(asked > panels + 10, "{panels} panels and {} steps", asked - panels);
    let mut left = asked;
    assert_eq!((sounded(&mut left), left), ((panels, 16.0), 0));
    let mut left = asked - 1;
    let (fewer, short) = sounded(&mut left);
    assert!(
        fewer < panels && short < 16.0 && left == 0,
        "{fewer} panels up to {short}, {left} left"
    );
}

/// An operator that begins to hear itself, at once, by a share that rises from 0 at a stretch's start, gives what its
/// equation has from there on.
#[test]
fn a_share_that_rises_from_0_is_heard_from_its_start() {
    let edge = Edge {
        from: 0,
        to: 0,
        kind: Kind::Feedback,
    };
    let graph = Graph::new(1, [edge], [0]).expect("a graph");
    let plan = Plan::new(&graph).expect("memory");
    let signals = steady(&[[0.1, 0.05, 0.6]]);
    let feedings = [Feeding {
        at_once: Series::line(0.1, 0.1),
        lagged: Series::ZERO,
    }];
    let stretch = Stretch {
        half: 8.0,
        signals: &signals,
        feedings: &feedings,
        weights: WHOLE,
        lag: 1.0,
    };
    let mut loops = Loops::new(1).expect("room");
    let mut room = Nodes::new(1, 240.0, 1.0).expect("room");
    let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
    // 0.2 of its output at the end, a loop gain of 0.75.
    let exact = |place: f64| {
        let (turns, share) = (0.05f64.mul_add(place, 0.1), 0.0125 * place);
        (0..300).fold(0.0, |y: f64, _| 0.6 * sin2pi(share.mul_add(y, turns)))
    };
    let mut count = 0;
    run(
        &plan,
        &stretch,
        (0.0, &one),
        (&mut loops, &mut hint),
        &mut room,
        &mut left,
        |panel, values| {
            for (place, _, value) in nodes(panel, values) {
                assert!((value - exact(place)).abs() <= 32.0 * U, "at {place}: {value}");
                count += 1;
            }
        },
    );
    assert!(count >= 16, "{count} nodes");
    let given = loops.given(0).expect("a loop that is known");
    assert!((given - exact(16.0)).abs() <= 32.0 * U, "{given} at the end");
}

/// An operator whose gain and whose feedback both pass 0 in the middle of a stretch gives what
/// its equation has at every node, on either side of it: neither is nothing for being 0 there.
#[test]
fn what_passes_0_in_the_middle_of_a_stretch_is_not_nothing() {
    let edge = Edge {
        from: 0,
        to: 0,
        kind: Kind::Feedback,
    };
    let graph = Graph::new(1, [edge], [0]).expect("a graph");
    let plan = Plan::new(&graph).expect("memory");
    let mut signals = steady(&[[0.1, 0.05, 1.0]]);
    signals[0].gain = Series::line(0.0, 0.5);
    let feedings = [Feeding {
        at_once: Series::line(0.0, 0.25),
        lagged: Series::ZERO,
    }];
    let stretch = Stretch {
        half: 8.0,
        signals: &signals,
        feedings: &feedings,
        weights: WHOLE,
        lag: 1.0,
    };
    let mut loops = Loops::new(1).expect("room");
    let mut room = Nodes::new(1, 240.0, 1.0).expect("room");
    let (one, mut hint, mut left) = (Series::still(1.0), Hint::NONE, u64::MAX);
    let mut most = 0.0_f64;
    run(
        &plan,
        &stretch,
        (0.0, &one),
        (&mut loops, &mut hint),
        &mut room,
        &mut left,
        |panel, values| {
            for (place, _, value) in nodes(panel, values) {
                let s = place / 8.0 - 1.0;
                let turns = 0.05f64.mul_add(place, 0.1);
                // β is 2π·0.25s·0.5s, 0.79 at the most.
                let exact = (0..200).fold(0.0, |y: f64, _| 0.5 * s * sin2pi((0.25 * s).mul_add(y, turns)));
                assert!((value - exact).abs() <= 32.0 * U, "at {place}: {value} for {exact}");
                most = most.at_least(exact.abs());
            }
        },
    );
    assert!(most > 0.4, "{most}");
}

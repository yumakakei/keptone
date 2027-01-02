// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The order of evaluation (docs/MATH.md §8.2): the components of the DX7's
//! algorithms, and those of random graphs against what the edges make of them.

use keptone_engine::graph::evaluation::{Plan, Planner};
use keptone_model::graph::{Edge, Graph, Kind, Refusal};
use keptone_model::voice::Algorithm;

/// `SplitMix64`, the generator kiral's tests use: a 64-bit state advanced by a
/// constant and mixed, so that a seed gives the same sequence on every system.
#[derive(Debug, Clone)]
struct SplitMix64(u64);

impl SplitMix64 {
    /// The next 64 bits.
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A uniform integer of [0, n), n not 0.
    fn below(&mut self, n: usize) -> usize {
        let n = u64::try_from(n).expect("a usize of 64 bits at most");
        usize::try_from(self.next_u64() % n).expect("below a usize")
    }
}

/// A plan's components in their order, each with whether its operators lie on loops, these ascending.
fn components(plan: &Plan) -> Vec<(Vec<usize>, bool)> {
    let ascending = |(operators, is_looped): (&[usize], bool)| {
        let mut operators = operators.to_vec();
        operators.sort_unstable();
        (operators, is_looped)
    };
    plan.components().map(ascending).collect()
}

#[test]
fn the_algorithms_go_from_op6_down_with_the_loops_of_4_and_6() {
    for number in 1..=32 {
        let algorithm = Algorithm::new(number).expect("1 to 32");
        let of = |feedback: bool| {
            let graph = Graph::of_algorithm(algorithm, feedback);
            let mut components = components(&Plan::new(&graph).expect("memory"));
            // Its parts, which hear nothing of one another, follow one another.
            let (place, count) = parts(&graph);
            let parts: Vec<usize> = components.iter().map(|(operators, _)| place[operators[0]]).collect();
            assert!(
                parts.is_sorted() && parts.last() == Some(&(count - 1)),
                "algorithm {number}"
            );
            components.sort_by_key(|(operators, _)| core::cmp::Reverse(operators.last().copied()));
            (graph, components)
        };
        let (_, without) = of(false);
        let operators: Vec<_> = (0..6).rev().map(|k| (vec![k], false)).collect();
        assert_eq!(without, operators, "algorithm {number} without its feedback");
        let (graph, components) = of(true);
        let feedback = graph.edges().iter().find(|edge| edge.kind == Kind::Feedback);
        let feedback = feedback.expect("a feedback edge");
        let round: &[usize] = match number {
            4 => &[3, 4, 5],
            6 => &[4, 5],
            _ => &[feedback.to],
        };
        let others = (0..6).rev().filter(|k| !round.contains(k)).map(|k| (vec![k], false));
        let mut expected: Vec<_> = others.chain([(round.to_vec(), true)]).collect();
        expected.sort_by_key(|(operators, _)| core::cmp::Reverse(operators.last().copied()));
        assert_eq!(components, expected, "algorithm {number}");
    }
}

/// Which operators an edge joins directly or by way of others, whichever way the edges go, and the loops all to one
/// another: each one's part, counted from the one of OP1 on by their least operators, and how many there are.
fn parts(graph: &Graph) -> (Vec<usize>, usize) {
    let n = graph.operators();
    let looped = reach(graph, false);
    let first = (0..n).find(|&k| looped[k][k]);
    let with = reach(graph, true);
    let mut part = vec![usize::MAX; n];
    let mut count = 0;
    for k in 0..n {
        if part[k] != usize::MAX {
            continue;
        }
        let is_looped = (0..n).any(|other| (with[k][other] || other == k) && looped[other][other]);
        for (other, part) in part.iter_mut().enumerate() {
            let joins_loops =
                is_looped && first.is_some() && (0..n).any(|l| looped[l][l] && (with[other][l] || other == l));
            if other == k || with[k][other] || joins_loops {
                *part = count;
            }
        }
        count += 1;
    }
    (part, count)
}

/// Which operators each reaches along one edge or several, or, whichever way they go, is joined with by them: by
/// Warshall's closure.
fn reach(graph: &Graph, either_way: bool) -> Vec<Vec<bool>> {
    let n = graph.operators();
    let mut reach = vec![vec![false; n]; n];
    for edge in graph.edges() {
        reach[edge.from][edge.to] = true;
        reach[edge.to][edge.from] |= either_way;
    }
    for k in 0..n {
        for i in 0..n {
            if reach[i][k] {
                for j in 0..n {
                    if reach[k][j] {
                        reach[i][j] = true;
                    }
                }
            }
        }
    }
    reach
}

#[test]
fn a_plan_is_what_the_edges_of_random_graphs_make_of_it() {
    let mut random = SplitMix64(0x6772_6170_6873);
    // Each in the room of the one before.
    let most = 140;
    let (mut planner, mut plan) = (Planner::room(most).expect("memory"), Plan::room(most).expect("memory"));
    for n in 0..4000 {
        // Some of more operators than a word has bits.
        let operators = 1 + random.below(if n % 400 == 0 { most } else { 12 });
        // An edge's chance runs from 1/(4N) to 1/2, sparse graphs to dense.
        let chance = 1 + random.below(if operators > 12 { 12 } else { 2 * operators });
        let mut edges = Vec::new();
        for from in 0..operators {
            for to in 0..operators {
                if random.below(4 * operators) < chance {
                    let kind = if random.below(4) == 0 {
                        Kind::Feedback
                    } else {
                        Kind::Modulation
                    };
                    edges.push(Edge { from, to, kind });
                }
            }
        }
        let carriers: Vec<_> = (0..operators).filter(|_| random.below(2) == 0).collect();
        // A loop without a feedback edge is refused, and has one from then on.
        let graph = loop {
            match Graph::new(operators, edges.iter().copied(), carriers.iter().copied()) {
                Ok(graph) => break graph,
                Err(Refusal::Loop(round)) => {
                    let closing = edges.iter_mut().find(|edge| **edge == round[0]);
                    closing.expect("one of its edges").kind = Kind::Feedback;
                }
                Err(refusal) => panic!("{refusal}"),
            }
        };
        assert!(planner.plan(&graph, operators, &mut plan));
        check(&graph, &plan);
        // That for another number of operators is the plan of what there is of the graph between them (MATH §8.4).
        let others = 1 + random.below(operators + 2);
        let part = graph.of(others);
        assert!(planner.plan(&graph, others, &mut plan));
        check(&part, &plan);
        assert_eq!(Some(&plan), Plan::new(&part).as_ref());
    }
}

/// Holds a plan to its graph: that its components part the operators, that two operators share one exactly when each
/// reaches the other, that those on loops are said to be, that every edge goes forward in their order, along
/// modulations within a component too, and that each comes first of those of its part whose modulators all came before
/// it by its highest operator; that the parts come one after another, each from its least operator on; and that
/// the edges and the carriers are the graph's.
fn check(graph: &Graph, plan: &Plan) {
    let n = graph.operators();
    let reach = reach(graph, false);
    let order: Vec<(&[usize], bool)> = plan.components().collect();
    let mut place = vec![None; n];
    let mut within = vec![0; n];
    for (position, (operators, is_looped)) in order.iter().enumerate() {
        for (at, &k) in operators.iter().enumerate() {
            assert_eq!(place[k].replace(position), None, "operator {k} in two components");
            within[k] = at;
            assert_eq!(*is_looped, reach[k][k], "operator {k}");
        }
    }
    let place: Vec<usize> = place
        .into_iter()
        .map(|p| p.expect("every operator in a component"))
        .collect();
    for a in 0..n {
        for b in 0..n {
            if a != b {
                assert_eq!(
                    place[a] == place[b],
                    reach[a][b] && reach[b][a],
                    "operators {a} and {b}"
                );
            }
        }
    }
    for edge in graph.edges() {
        assert!(place[edge.from] <= place[edge.to], "{edge:?}");
        if edge.kind == Kind::Modulation && place[edge.from] == place[edge.to] {
            assert!(within[edge.from] < within[edge.to], "{edge:?}");
        }
    }
    let (part, count) = parts(graph);
    let of: Vec<usize> = order.iter().map(|(operators, _)| part[operators[0]]).collect();
    assert!(of.is_sorted() && of.last() == Some(&(count - 1)), "{of:?}");
    let highest = |(operators, _): &(&[usize], bool)| operators.iter().max().copied().expect("not empty");
    for (position, chosen) in order.iter().enumerate() {
        for later in order[position + 1..]
            .iter()
            .filter(|later| part[later.0[0]] == of[position])
        {
            let heard = later.0.iter().flat_map(|&k| graph.edges_to(k));
            let is_ready = heard
                .map(|edge| edge.from)
                .all(|from| place[from] < position || later.0.contains(&from));
            assert!(
                !is_ready || highest(later) < highest(chosen),
                "{later:?} was ready before {chosen:?}"
            );
        }
    }
    let edges: Vec<(usize, usize)> = graph.edges().iter().map(|edge| (edge.from, edge.to)).collect();
    let planned: Vec<(usize, usize)> = plan.edges().map(|lead| (lead.from, lead.to)).collect();
    assert_eq!((planned, plan.carriers()), (edges, graph.carriers()));
}

#[test]
fn loops_have_the_gain_of_all_that_comes_back() {
    let feedback = |(from, to)| Edge {
        from,
        to,
        kind: Kind::Feedback,
    };
    let modulation = |(from, to)| Edge {
        from,
        to,
        kind: Kind::Modulation,
    };
    let gains = |edges: &[Edge], index: [f64; 3], factor: &dyn Fn(usize, usize) -> f64| {
        let graph = Graph::new(3, edges.iter().copied(), [0]).expect("a graph");
        let mut plan = Plan::new(&graph).expect("memory");
        plan.set_kappa(-0.25);
        plan.set_factors(factor);
        plan.loop_gains(|operator| index[operator]).expect("memory")
    };
    let near = |given: f64, exact: f64| {
        assert!(
            (given - exact).abs() <= 1e-15 * (1.0 + exact.abs()),
            "{given} for {exact}"
        );
    };
    // An operator that hears itself: κ times its index, whatever the sign, however large.
    let [(operators, gain)] = &*gains(&[feedback((1, 1))], [0.0, 20.0, 0.0], &|_, _| 1.0) else {
        panic!("one")
    };
    assert_eq!(*operators, [1]);
    near(*gain, 5.0);
    // One loop through three, with an edge turned over that carries half.
    let round = [modulation((2, 1)), modulation((1, 0)), feedback((0, 2))];
    let half = |from: usize, _| if from == 2 { -0.5 } else { 1.0 };
    let [(operators, gain)] = &*gains(&round, [2.0, 3.0, 0.5], &half) else {
        panic!("one")
    };
    assert_eq!(*operators, [0, 1, 2]);
    near(*gain, 0.25 * 2.0 * 3.0 * 0.5 * 0.5);
    // Two that hear themselves and one another, M = ((a, b), (c, d)): 1 − (1 − a)(1 − d) + bc.
    let all = [(0, 0), (0, 1), (1, 0), (1, 1)].map(feedback);
    let factor = |from: usize, to: usize| [[0.5, 0.25], [-0.75, 0.5]][from][to];
    let [(_, gain)] = &*gains(&all, [2.0, 1.0, 0.0], &factor) else {
        panic!("one")
    };
    let [a, b, c, d] = [0.25 * 2.0 * 0.5, 0.25 * 2.0 * 0.75, 0.25 * 0.25, 0.25 * 0.5];
    near(*gain, 1.0 - (1.0 - a) * (1.0 - d) + b * c);
    // And no number any more once they move one another by 1 and more.
    let [(_, gain)] = &*gains(&all, [8.0, 8.0, 0.0], &|_, _| 1.0) else {
        panic!("one")
    };
    assert_eq!(*gain, f64::INFINITY);
    // Loops that do not hear one another have each their own, and what is on none has none.
    let apart = gains(
        &[feedback((0, 0)), feedback((2, 2)), modulation((2, 1))],
        [1.0, 9.0, 2.0],
        &|_, _| 1.0,
    );
    let mut apart: Vec<(Vec<usize>, f64)> = apart.into_iter().collect();
    apart.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(apart, [(vec![0], 0.25), (vec![2], 0.5)]);
}

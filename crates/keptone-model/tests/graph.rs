// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The operator graph (docs/MATH.md §8.4): any graph within its operators is
//! one, its edges and carriers held once and in their orders.

mod common;

use common::{SplitMix64, random_graph};
use keptone_model::graph::{Chart, Edge, Factors, Graph, Kind, Refusal, UserGraph};
use keptone_model::voice::Algorithm;

/// An edge between operators of these indices.
fn edge(from: usize, to: usize, kind: Kind) -> Edge {
    Edge { from, to, kind }
}

#[test]
fn a_graph_holds_its_edges_and_carriers_once_in_their_orders() {
    let (m, f) = (Kind::Modulation, Kind::Feedback);
    let given = [
        edge(3, 0, m),
        edge(1, 0, m),
        edge(3, 0, m),
        edge(0, 3, f),
        edge(2, 2, f),
    ];
    let graph = Graph::new(4, given, [3, 0, 3]).expect("within four operators");
    assert_eq!(graph.operators(), 4);
    assert_eq!(
        graph.edges(),
        [edge(1, 0, m), edge(3, 0, m), edge(2, 2, f), edge(0, 3, f)]
    );
    assert_eq!(graph.carriers(), [0, 3]);
    assert_eq!(graph.edges_to(0), [edge(1, 0, m), edge(3, 0, m)]);
    assert_eq!(graph.edges_to(1), []);
    assert_eq!(graph.edges_to(2), [edge(2, 2, f)]);
    assert_eq!(graph.edges_to(3), [edge(0, 3, f)]);
    assert_eq!(graph.edges_to(4), []);
    let reversed = Graph::new(4, graph.edges().iter().rev().copied(), [3, 0]);
    assert_eq!(reversed, Ok(graph));
}

#[test]
fn a_graph_takes_any_edges_within_its_operators() {
    let (m, f) = (Kind::Modulation, Kind::Feedback);
    // Edges upward and downward, loops that share operators, each with a
    // feedback edge, operators modulating themselves, a carrier that
    // modulates, an operator that is heard by no carrier: what a graph drawn
    // by hand may hold.
    let edges = [
        edge(0, 1, m),
        edge(1, 0, f),
        edge(0, 0, f),
        edge(2, 3, m),
        edge(3, 4, m),
        edge(4, 2, f),
        edge(5, 5, f),
        edge(6, 6, f),
        edge(5, 0, m),
    ];
    let graph = Graph::new(8, edges, [0, 4]).expect("within eight operators");
    assert_eq!(graph.edges().len(), edges.len());
    assert!(Graph::new(1, [edge(0, 0, f)], []).is_ok());
    assert!(Graph::new(100, [], 0..100).is_ok());
}

#[test]
fn a_graph_refuses_what_lies_beyond_it_and_an_edge_of_two_kinds() {
    let (m, f) = (Kind::Modulation, Kind::Feedback);
    let beyond = |operator| Err(Refusal::Operator(operator));
    assert_eq!(Graph::new(3, [edge(3, 0, m)], []), beyond(3));
    assert_eq!(Graph::new(3, [edge(0, 4, f)], []), beyond(4));
    assert_eq!(Graph::new(3, [], [3]), beyond(3));
    assert_eq!(Graph::new(0, [], [0]), beyond(0));
    let twice = Graph::new(3, [edge(1, 0, m), edge(1, 0, f)], []);
    assert_eq!(twice, Err(Refusal::Twice { from: 1, to: 0 }));
    assert!(Graph::new(3, [edge(1, 0, m), edge(0, 1, f)], []).is_ok());
    assert_eq!(
        twice.expect_err("an edge of two kinds").to_string(),
        "two edges from operator 2 to operator 1"
    );
    assert_eq!(
        Refusal::Operator(6).to_string(),
        "operator 7 that the graph does not have"
    );
}

/// Whoever goes round by modulations alone is refused, by the edges that lead round, each from where the one
/// before it leads to, and no other edge: not those that lead into the loop or out of it, and not a loop
/// with a feedback edge.
#[test]
fn a_graph_refuses_a_loop_of_modulations_alone() {
    let (m, f) = (Kind::Modulation, Kind::Feedback);
    let own = Graph::new(2, [edge(1, 1, m), edge(1, 0, m)], [0]);
    let round = Refusal::Loop(vec![edge(1, 1, m)]);
    assert_eq!(round.to_string(), "a loop without a feedback edge: 2 \u{2192} 2");
    assert_eq!(own, Err(round));
    // One is found behind an operator that is fed back, and behind one that modulates it from without.
    for beside in [edge(0, 0, f), edge(0, 1, m)] {
        let own = Graph::new(3, [beside, edge(1, 2, m), edge(2, 1, m)], [0]);
        let Err(Refusal::Loop(round)) = own else {
            panic!("{own:?}");
        };
        assert_eq!(round.len(), 2, "{round:?}");
    }
    let edges = [
        edge(6, 2, m),
        edge(2, 4, m),
        edge(4, 3, m),
        edge(3, 2, m),
        edge(3, 1, m),
        edge(1, 0, m),
        edge(0, 1, f),
        edge(5, 5, f),
    ];
    let refusal = Graph::new(7, edges, [0]).expect_err("a loop");
    let Refusal::Loop(round) = &refusal else {
        panic!("{refusal:?}");
    };
    let mut named = round.clone();
    named.sort_unstable();
    assert_eq!(named, [edge(2, 4, m), edge(3, 2, m), edge(4, 3, m)]);
    for (one, next) in round.iter().zip(round.iter().cycle().skip(1)) {
        assert_eq!(one.to, next.from, "{round:?}");
    }
    let words = refusal.to_string();
    assert!(
        words.starts_with("a loop without a feedback edge: ") && words.matches('\u{2192}').count() == 3,
        "{words}"
    );
    // A feedback edge in the place of any of them is enough.
    for closing in round {
        let edges = edges.map(|own| Edge {
            kind: if own == *closing { f } else { own.kind },
            ..own
        });
        assert!(Graph::new(7, edges, [0]).is_ok());
    }
    // One of any length, which a search by calls of calls would take from the thread's stack.
    let n = 200_000;
    let mut round: Vec<Edge> = (0..n).map(|k| edge(k, (k + 1) % n, m)).collect();
    let refused = Graph::new(n, round.iter().copied(), [0]);
    assert!(matches!(&refused, Err(Refusal::Loop(edges)) if edges.len() == n));
    round[n - 1].kind = f;
    assert!(Graph::new(n, round, [0]).is_ok());
}

/// In how many places two graphs of six operators are drawn otherwise, counted pair by pair and operator by operator.
fn places_apart(one: &Graph, other: &Graph) -> usize {
    let kind = |graph: &Graph, from: usize, to: usize| {
        let edge = graph.edges().iter().find(|edge| (edge.from, edge.to) == (from, to));
        edge.map(|edge| edge.kind)
    };
    let count = one.operators().max(other.operators());
    let pairs = (0..count).flat_map(|from| (0..count).map(move |to| (from, to)));
    let edges = pairs
        .filter(|&(from, to)| kind(one, from, to) != kind(other, from, to))
        .count();
    let carriers = (0..count).filter(|k| one.carriers().contains(k) != other.carriers().contains(k));
    edges + carriers.count()
}

#[test]
fn the_algorithm_drawn_most_like_a_graph_is_found() {
    let algorithms: Vec<Algorithm> = (0..).map_while(Algorithm::from_step).collect();
    let of = |algorithm: Algorithm| Graph::of_algorithm(algorithm, true);
    for &algorithm in &algorithms {
        let graph = of(algorithm);
        assert_eq!(graph.nearest(), (algorithm, 0));
        // Without one of its edges it is one place away from it at the most, and so without one of its carriers.
        for gone in graph.edges() {
            let edges = graph.edges().iter().copied().filter(|edge| edge != gone);
            let less = Graph::new(6, edges, graph.carriers().iter().copied()).expect("a graph");
            assert_eq!((less.distance(&graph), graph.distance(&less)), (1, 1));
            assert!(less.nearest().1 <= 1, "{algorithm:?} without {gone:?}");
        }
    }
    let mut random = SplitMix64(0x6e65_6172);
    for _ in 0..500 {
        // Of operators that one of them has not it has no lines.
        let count = [6, 6 + random.below(3)];
        let [graph, other] = count.map(|operators| random_graph(&mut random, operators));
        assert_eq!(graph.distance(&other), places_apart(&graph, &other));
        let every = algorithms.iter().map(|own| (places_apart(&graph, &of(*own)), *own));
        let (distance, algorithm) = every.min().expect("32 of them");
        assert_eq!(graph.nearest(), (algorithm, distance));
    }
}

#[test]
fn a_graph_of_more_operators_or_of_fewer() {
    let mut random = SplitMix64(0x0077_6964_6572);
    for _ in 0..300 {
        let graph = random_graph(&mut random, 8);
        for operators in 0..11 {
            let other = graph.of(operators);
            let is_there = |k: usize| k < operators;
            let edges = graph.edges().iter().copied();
            let edges = edges.filter(|edge| is_there(edge.from) && is_there(edge.to));
            let carriers = graph.carriers().iter().copied().filter(|k| is_there(*k));
            assert_eq!(
                Ok(other),
                Graph::new(operators, edges, carriers),
                "{operators} of {graph:?}"
            );
        }
    }
}

#[test]
fn a_user_s_graph_is_one_of_any_operators_at_any_places() {
    let mut own = UserGraph::initial();
    assert_eq!(*own.graph(), Graph::of_algorithm(Algorithm::FIRST, true));
    assert!(!own.is_played() && own.places().is_empty());
    let edges = [edge(4, 4, Kind::Feedback), edge(4, 2, Kind::Modulation)];
    let graph = |operators, carriers: [usize; 2]| Graph::new(operators, edges, carriers).expect("a graph");
    // It has as many as have a line, and six at the least, however many the graph was given for.
    for (operators, carriers, expected) in [(6, [2, 5], 6), (9, [2, 3], 6), (12, [2, 8], 9), (5, [2, 3], 6)] {
        assert!(own.draw(&graph(operators, carriers)));
        assert_eq!(*own.graph(), graph(expected, carriers), "{operators}");
    }
    let mut places = [[1.5, -2.0]; 8];
    places[3] = [-0.0, 1e300];
    for count in [8, 4] {
        assert!(own.put(&places[..count]));
        let taken = own.places();
        assert_eq!(taken.len(), count);
        assert_eq!((taken[3][0].to_bits(), taken[3][1].to_bits()), (0, 1e300_f64.to_bits()));
    }
    for wrong in [f64::NAN, f64::INFINITY] {
        let mut others = places;
        others[5][1] = wrong;
        assert!(!own.put(&others));
        assert_eq!(own.places().last(), Some(&[0.0, 1e300]));
    }
    let mut other = UserGraph::initial();
    other.set_from(&own);
    assert_eq!((&other, &own.clone()), (&own, &own));
    assert!(own.put(&[]) && own.places().is_empty() && own != other);
}

#[test]
fn factors_are_1_but_for_those_that_are_given() {
    let mut random = SplitMix64(0x0066_6163_746f_7273);
    let (mut own, mut expected) = (Factors::ONES, std::collections::BTreeMap::new());
    for n in 0..4_000 {
        let edge = (random.below(9), random.below(9));
        let factor = [1.0, 0.0, -0.0, 0.5, -3e300, 1.0][random.below(6)];
        assert!(own.set(edge, factor));
        expected.insert(edge, factor + 0.0);
        assert!(!own.set(edge, f64::NAN) && !own.set((0, 99), f64::NEG_INFINITY));
        if n % 50 == 0 {
            expected.retain(|_, factor: &mut f64| factor.to_bits() != 1.0_f64.to_bits());
            let others: Vec<_> = own.others().collect();
            assert_eq!(
                others,
                expected
                    .iter()
                    .map(|(edge, factor)| (*edge, *factor))
                    .collect::<Vec<_>>()
            );
            for (from, to) in (0..10).flat_map(|from| (0..10).map(move |to| (from, to))) {
                let factor = expected.get(&(from, to)).copied().unwrap_or(1.0);
                assert_eq!(own.get(from, to).to_bits(), factor.to_bits(), "{from}, {to}");
            }
        }
    }
    assert_eq!(own.clone(), own);
    assert_ne!(own, Factors::ONES);
}

/// The chart printed on a DX7II-D's panel \[DX7-PANEL\] as a photograph of it shows it: the
/// operators of each row, from the top one down, `.` for a place that has none.
const CHART: [&str; 32] = [
    ".6 .5 24 13",
    ".6 .5 24 13",
    "36 25 14",
    "36 25 14",
    "246 135",
    "246 135",
    "..6 245 13.",
    "..6 245 13.",
    "..6 245 13.",
    "..3 562 .41",
    "..3 562 .41",
    "4562 .3.1",
    "4562 .3.1",
    "56 24 13",
    "56 24 13",
    ".46 235 .1.",
    ".46 235 .1.",
    "..6 ..5 234 .1.",
    "3.. 26. 145",
    "356 124",
    "3.6. 1245",
    "2.6. 1345",
    ".36. 1245",
    "...6. 12345",
    "...6. 12345",
    ".356 12.4",
    ".356 12.4",
    ".5. 24. 136",
    "..46 1235",
    "..5. ..4. 1236",
    "....6 12345",
    "123456",
];

#[test]
fn an_algorithm_lies_as_the_printed_chart_has_it() {
    for (step, picture) in (0..32).zip(CHART) {
        let algorithm = Algorithm::from_step(step).expect("an algorithm");
        let Chart { places, is_left } = Graph::chart(algorithm);
        assert_eq!(is_left, [2, 8, 9, 15].contains(&algorithm.number()));
        let most = |n: usize| places.iter().map(|place| place[n]).max().expect("six operators");
        let row = |row: u8| -> String {
            let at = |column: u8| {
                let mut there = places.iter().zip('1'..).filter(|(place, _)| **place == [column, row]);
                let found = there.next().map_or('.', |(_, number)| number);
                assert_eq!(there.next(), None);
                found
            };
            (0..=most(0)).map(at).collect()
        };
        let rows: Vec<String> = (0..=most(1)).rev().map(row).collect();
        assert_eq!(rows.join(" "), picture, "{}", step + 1);
        // A line of the chart goes down by one row.
        for edge in Graph::of_algorithm(algorithm, false).edges() {
            assert_eq!(places[edge.from][1], places[edge.to][1] + 1);
        }
    }
}

#[test]
fn what_is_heard_is_what_leads_to_a_carrier() {
    let mut random = SplitMix64(0x0068_6561_7264);
    for _ in 0..500 {
        let graph = random_graph(&mut random, 7);
        // By going round until nothing more is found.
        let mut expected: Vec<bool> = (0..graph.operators()).map(|k| graph.carriers().contains(&k)).collect();
        for _ in 0..graph.operators() {
            for edge in graph.edges() {
                expected[edge.from] |= expected[edge.to];
            }
        }
        assert_eq!(graph.heard(), expected, "{graph:?}");
    }
}

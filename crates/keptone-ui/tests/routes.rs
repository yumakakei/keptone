// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Where the operators of any graph are drawn, and the ways of its lines between them (docs/UI.md §3.1, §3.4): of
//! random graphs at the places that the editor finds for them and at any others.

use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind, Refusal};
use keptone_model::voice::Algorithm;
use keptone_ui::arrange::{arranged, placed, settled};
use keptone_ui::routes::{End, NODE, Route, Ways};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// `SplitMix64`.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(count).unwrap()).unwrap()
    }
}

/// A random graph of so many operators, of about so many edges for each.
fn drawn(random: &mut Random, operators: usize, edges_each: usize) -> Graph {
    let pairs = (0..operators).flat_map(|from| (0..operators).map(move |to| (from, to)));
    let mut edges = Vec::new();
    for (from, to) in pairs {
        if random.below(operators) < edges_each {
            let kind = if random.below(4) == 0 {
                Kind::Feedback
            } else {
                Kind::Modulation
            };
            edges.push(Edge { from, to, kind });
        }
    }
    let carriers: Vec<usize> = (0..operators).filter(|_| random.below(3) == 0).collect();
    loop {
        match Graph::new(operators, edges.iter().copied(), carriers.iter().copied()) {
            Ok(graph) => return graph,
            Err(Refusal::Loop(round)) => {
                let own = edges.iter_mut().find(|edge| **edge == round[0]);
                own.unwrap().kind = Kind::Feedback;
            }
            Err(refusal) => panic!("{refusal}"),
        }
    }
}

/// The picture of a graph whose operators have some places, at a pitch.
struct Picture {
    corners: Vec<[f64; 2]>,
    output: f64,
    ways: Vec<Route>,
}

impl Picture {
    fn new(graph: &Graph, places: &[[f64; 2]], pitch: [f64; 2], is_left: Option<bool>) -> Self {
        let lefts: Vec<f64> = places.iter().map(|[column, _]| pitch[0] * column).collect();
        let row = |row: f64| (0..64).position(|n| f64::from(n) >= row).expect("a row");
        let rows: Vec<usize> = places.iter().map(|[_, own]| row(*own)).collect();
        let ways = Ways::new(graph, &lefts, &rows, is_left);
        let rooms = ways.rooms();
        // As far from one row to the next as the pitch has it, or as the lines between them need.
        let count = rows.iter().max().expect("operators") + 1;
        assert_eq!(rooms.len(), count + 1);
        let mut tops = vec![0.0; count];
        for row in (1..count).rev() {
            tops[row - 1] = tops[row] + NODE[1] + rooms[row].at_least(pitch[1] - NODE[1]);
        }
        let output = tops[0] + NODE[1] + rooms[0].at_least(30.0);
        Self {
            ways: ways.at(&tops, output),
            corners: lefts.iter().zip(&rows).map(|(left, row)| [*left, tops[*row]]).collect(),
            output,
        }
    }

    fn middle(&self, operator: usize) -> f64 {
        0.5f64.mul_add(NODE[0], self.corners[operator][0])
    }

    /// Holds it to what anybody has to be able to read from it.
    fn check(&self, graph: &Graph, label: &str) {
        let edges = graph
            .edges()
            .iter()
            .map(|edge| (edge.from, End::Operator(edge.to), edge.kind == Kind::Feedback));
        let carriers = graph.carriers().iter().map(|from| (*from, End::Output, false));
        let own: Vec<(usize, End, bool)> = self.ways.iter().map(|way| (way.from, way.to, way.is_back)).collect();
        assert_eq!(own, edges.chain(carriers).collect::<Vec<_>>(), "{label}");
        for route in &self.ways {
            let way = &route.way;
            let label = format!("{label}: {route:?}");
            // From the middle of an operator's lower side to the middle of another one's upper side, or to the output.
            let start = [self.middle(route.from), self.corners[route.from][1] + NODE[1]];
            assert_eq!(way[0], start, "{label}");
            let end = way[way.len() - 1];
            match route.to {
                End::Operator(to) => {
                    // Beside the middle only where another line would lie upon it there.
                    let aside = end[0] - self.middle(to);
                    assert!(aside == 0.0 || (aside.abs() - 12.0).abs() < 1e-9, "{label}");
                    assert_eq!(end[1].to_bits(), self.corners[to][1].to_bits(), "{label}");
                }
                End::Output => assert_eq!(end[1].to_bits(), self.output.to_bits(), "{label}"),
            }
            // Upright and level, down where it begins and where it ends, there with room for an arrow's head.
            for pair in way.windows(2) {
                let [[x, y], [a, b]] = [pair[0], pair[1]];
                assert!((x - a).abs() < 1e-6 || (y - b).abs() < 1e-6, "{label}");
            }
            assert!(way[1][1] >= start[1] + 6.0 - 1e-6, "{label}");
            assert!(end[1] - way[way.len() - 2][1] >= 10.0 - 1e-6, "{label}");
            // Over no operator, and near none that it only passes.
            for (k, [left, top]) in self.corners.iter().enumerate() {
                for pair in way.windows(2) {
                    let [[x, y], [a, b]] = [pair[0], pair[1]];
                    let ([from, to], [high, low]) = ([x.at_most(a), x.at_least(a)], [y.at_most(b), y.at_least(b)]);
                    let over = from < left + NODE[0] + 8.0 - 1e-6
                        && to > left - 8.0 + 1e-6
                        && high < top + NODE[1] - 1e-6
                        && low > top + 1e-6;
                    assert!(!over, "{label}: over {k}");
                }
            }
        }
        // Two that do not belong together are never nearer to one another than lanes are, but where that says nothing false.
        let pairs = self.ways.iter().enumerate();
        for (one, other) in pairs.flat_map(|(n, one)| self.ways[n + 1..].iter().map(move |other| (one, other))) {
            let is = |from: &Route, to: &Route| own.contains(&(from.from, to.to, one.is_back));
            let says_as_much = is(one, other) && is(other, one);
            let is_joined = one.from == other.from || one.to == other.to;
            if one.is_back == other.is_back && (is_joined || says_as_much) {
                continue;
            }
            for a in one.way.windows(2) {
                for b in other.way.windows(2) {
                    let along = |n: usize| {
                        let [from, to] =
                            [a, b].map(|pair| [pair[0][n].at_most(pair[1][n]), pair[0][n].at_least(pair[1][n])]);
                        // How much of them lies side by side, and how far they are from one another there.
                        from[1].at_most(to[1]) - from[0].at_least(to[0])
                    };
                    let apart = |n: usize| (a[0][n] - b[0][n]).abs();
                    // Two of different kinds that join lie upon one another upright alone, where they begin or end.
                    for (across, along_it) in [(0, 1), (1, 0)].into_iter().skip(usize::from(is_joined)) {
                        let both = [a, b]
                            .iter()
                            .all(|pair| (pair[0][across] - pair[1][across]).abs() < 1e-6);
                        let upon = both && along(along_it) > 1e-6 && apart(across) < 8.0 - 1e-6;
                        assert!(!upon, "{label}: {one:?} upon {other:?}");
                    }
                }
            }
        }
    }
}

/// The pitches at which the canvas draws a graph, the largest first.
const PITCH: [[f64; 2]; 2] = [[160.0, 104.0], [132.0, 92.0]];

#[test]
fn the_ways_of_random_graphs_are_read_wherever_their_operators_lie() {
    let mut random = Random(0x7761_7973);
    for case in 0..3_000 {
        let edges_each = 1 + random.below(2);
        let graph = drawn(&mut random, 6, edges_each);
        let mut places = arranged(&graph);
        for anywhere in [false, true] {
            if anywhere {
                // Each in a place of its own among some rows and columns, these in halves.
                let mut free: Vec<[f64; 2]> = (0..4)
                    .flat_map(|row| (0..5).map(move |column| (column, row)))
                    .map(|(column, row)| [1.5 * f64::from(column) + 0.5 * f64::from(row % 2), f64::from(row)])
                    .collect();
                places = (0..6).map(|_| free.swap_remove(random.below(free.len()))).collect();
                let first = places.iter().map(|place| place[0]).fold(f64::INFINITY, f64::at_most);
                for place in &mut places {
                    place[0] -= first;
                }
            }
            for pitch in PITCH {
                let picture = Picture::new(&graph, &places, pitch, None);
                picture.check(
                    &graph,
                    &format!("case {case}, anywhere {anywhere}, {graph:?} at {places:?}"),
                );
            }
        }
    }
}

#[test]
fn the_ways_of_the_algorithms_go_as_the_chart_has_them() {
    for algorithm in (1..=32).map(|number| Algorithm::new(number).unwrap()) {
        let (graph, chart) = (Graph::of_algorithm(algorithm, true), Graph::chart(algorithm));
        let places: Vec<[f64; 2]> = chart.places.iter().map(|place| place.map(f64::from)).collect();
        for pitch in PITCH {
            let picture = Picture::new(&graph, &places, pitch, Some(chart.is_left));
            picture.check(&graph, &format!("{algorithm:?}"));
            // The feedback goes up on the side on which the chart has it, and every other line is as short as can be.
            for route in &picture.ways {
                let End::Operator(to) = route.to else {
                    assert_eq!(route.way.len(), 2, "{algorithm:?}: {route:?}");
                    continue;
                };
                if route.is_back {
                    let aside = route.way[1][0] - route.way[2][0];
                    assert!(
                        aside.abs() > 50.0 && (aside > 0.0) == chart.is_left,
                        "{algorithm:?}: {route:?}"
                    );
                } else {
                    let is_straight = chart.places[route.from][0] == chart.places[to][0];
                    assert_eq!(
                        route.way.len(),
                        if is_straight { 2 } else { 4 },
                        "{algorithm:?}: {route:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn operators_lie_above_all_that_they_modulate_and_side_by_side() {
    let mut random = Random(0x706c_6163_6573);
    for case in 0..2_000 {
        let operators = 1 + random.below(9);
        let edges_each = 1 + random.below(3);
        let graph = drawn(&mut random, operators, edges_each);
        let places = arranged(&graph);
        assert_eq!(places.len(), operators);
        let label = format!("case {case}, {graph:?}: {places:?}");
        let modulations = || graph.edges().iter().filter(|edge| edge.kind == Kind::Modulation);
        // Those that no line joins with anything lie beside the others, one above another.
        let is_joined = |k: usize| {
            let has = |edge: &Edge| edge.from == k || edge.to == k;
            graph.carriers().contains(&k) || graph.edges().iter().any(has)
        };
        let (own, others): (Vec<usize>, Vec<usize>) = (0..operators).partition(|k| is_joined(*k));
        let last = |two: usize| own.iter().map(|k| places[*k][two]).fold(-1.0, f64::at_least);
        let rows = (last(1) + 1.0).at_least(3.0);
        for (n, k) in (0..).map(f64::from).zip(&others) {
            let expected = [(n / rows).floor() + last(0) + 1.0, n % rows];
            assert_eq!(places[*k].map(f64::to_bits), expected.map(f64::to_bits), "{label}");
        }
        for (k, [column, row]) in places.iter().enumerate().filter(|(k, _)| own.contains(k)) {
            // In halves of a column and whole rows from 0 on, as low as its modulations let it be.
            assert!(
                *column >= 0.0 && (2.0 * column).fract() == 0.0 && row.fract() == 0.0,
                "{label}"
            );
            let under = modulations()
                .filter(|edge| edge.from == k)
                .map(|edge| places[edge.to][1] + 1.0);
            let expected = under.fold(0.0, |most: f64, row| if row > most { row } else { most });
            assert_eq!(row.to_bits(), expected.to_bits(), "{label}");
            for [other, other_row] in &places[k + 1..] {
                assert!(
                    row.to_bits() != other_row.to_bits() || (column - other).abs() >= 1.0,
                    "{label}"
                );
            }
        }
        assert!(places.iter().any(|place| place[0] == 0.0), "{label}");
    }
}

/// Those that have no places of their own lie beside the others, in as many rows as these have, and in more where there are
/// so many of them that they would be twice as far across.
#[test]
fn what_nobody_has_put_anywhere_lies_beside_the_others() {
    let after = |own: &[[f64; 2]], operators: usize| placed(own, operators)[own.len()..].to_vec();
    // From the lowest row on, three of them at the least, or as many as the others reach over.
    assert_eq!(
        after(&[[4.0, 1.0]], 5),
        [[5.0, 1.0], [5.0, 2.0], [5.0, 3.0], [6.0, 1.0]]
    );
    let four = after(&[[0.5, 7.0], [-3.0, 10.0]], 8);
    assert_eq!(four[..5], [[1.5, 7.0], [1.5, 8.0], [1.5, 9.0], [1.5, 10.0], [2.5, 7.0]]);
    assert_eq!(after(&[], 2), [[0.0, 0.0], [0.0, 1.0]]);
    let many = after(&[[0.0, 0.0]], 201);
    let last = |side: usize| many.iter().map(|own| own[side]).fold(0.0, f64::at_least);
    assert_eq!([last(0), last(1)], [20.0, 9.0]);
    // And of more than there are, none.
    assert_eq!(placed(&[[0.0, 0.0], [1.0, 0.0]], 1), [[0.0, 0.0]]);
}

/// A graph with lines beyond counting is arranged at once, as no more orders are tried than there is time for.
/// A line that meets no other goes as it would without the others, which need more than one height between the same rows.
#[test]
fn lines_far_from_one_another_go_as_they_would_alone() {
    let places = [0.0, 1.0]
        .map(|row| [0.0, 1.0, 5.0, 6.0].map(|column| [column, row]))
        .concat();
    let line = |from, to| Edge {
        from,
        to,
        kind: Kind::Modulation,
    };
    let [alone, among] = [vec![line(6, 3)], vec![line(6, 3), line(4, 1), line(5, 0)]].map(|edges| {
        let graph = Graph::new(8, edges, [0]).unwrap();
        let picture = Picture::new(&graph, &places, [160.0, 200.0], None);
        let own = picture.ways.iter().find(|way| way.from == 6).unwrap();
        own.way.clone()
    });
    assert_eq!(alone, among);
}

#[test]
fn many_lines_are_arranged_as_they_come() {
    let edges = (1..5_200).flat_map(|from| [from / 2, from - 1].map(move |to| (from, to)));
    let edges: BTreeSet<(usize, usize)> = edges.collect();
    let edges = edges.into_iter().map(|(from, to)| Edge {
        from,
        to,
        kind: Kind::Modulation,
    });
    let graph = Graph::new(5_200, edges.collect::<Vec<Edge>>(), [0]).unwrap();
    let begun = Instant::now();
    let places = arranged(&graph);
    assert_eq!(places.len(), 5_200);
    // Some hundred times what it takes, for a machine that is busy.
    assert!(begun.elapsed() < Duration::from_secs(60));
}

/// How often two lines of a picture that do not join cross, of those that go from operator to operator.
fn crossings(picture: &Picture) -> usize {
    let lines: Vec<&Route> = picture.ways.iter().filter(|way| way.to != End::Output).collect();
    let pairs = lines
        .iter()
        .enumerate()
        .flat_map(|(n, one)| lines[n + 1..].iter().map(move |other| (one, other)));
    let pairs = pairs.filter(|(one, other)| one.from != other.from && one.to != other.to);
    let cross = |one: &[[f64; 2]], other: &[[f64; 2]]| {
        let within = |x: f64, ends: [f64; 2]| ends[0].at_most(ends[1]) < x && x < ends[0].at_least(ends[1]);
        let [[x, y], [a, b]] = [one[0], one[1]];
        let [[left, top], [right, low]] = [other[0], other[1]];
        // One upright and one level.
        (x.to_bits() == a.to_bits() && top.to_bits() == low.to_bits())
            && within(x, [left, right])
            && within(top, [y, b])
    };
    let count = |one: &Route, other: &Route| {
        let parts = one
            .way
            .windows(2)
            .flat_map(|a| other.way.windows(2).map(move |b| (a, b)));
        parts.filter(|(a, b)| cross(a, b) || cross(b, a)).count()
    };
    pairs.map(|(one, other)| count(one, other)).sum()
}

/// How many operators straight lines along a graph's modulations would go over.
fn covered(graph: &Graph, places: &[[f64; 2]]) -> usize {
    let over = |edge: &Edge| {
        let [[x, high], [end, low]] = [places[edge.from], places[edge.to]];
        let is_over = |[own, row]: &&[f64; 2]| {
            low < *row && *row < high && (x + (end - x) * (high - row) / (high - low) - own).abs() < 0.5
        };
        places.iter().filter(is_over).count()
    };
    let modulations = graph.edges().iter().filter(|edge| edge.kind == Kind::Modulation);
    modulations.map(over).sum()
}

#[test]
fn few_lines_cross_and_few_go_over_an_operator() {
    let mut random = Random(0x6665_7721);
    let (mut crossed, mut over) = (0, 0);
    for _ in 0..400 {
        let graph = drawn(&mut random, 8, 2);
        let places = arranged(&graph);
        crossed += crossings(&Picture::new(&graph, &places, PITCH[0], None));
        over += covered(&graph, &places);
    }
    // As many as where the layout was last found good, of some six thousand lines: a change may have fewer.
    assert!(crossed <= 2_427 && over <= 1_066, "{crossed} {over}");
}

#[test]
fn the_algorithms_are_laid_out_without_a_crossing() {
    for algorithm in (1..=32).map(|number| Algorithm::new(number).unwrap()) {
        let graph = Graph::of_algorithm(algorithm, true);
        let places = arranged(&graph);
        let picture = Picture::new(&graph, &places, PITCH[0], None);
        picture.check(&graph, &format!("{algorithm:?}"));
        let forth: Vec<&Route> = picture.ways.iter().filter(|route| !route.is_back).collect();
        for (one, other) in forth
            .iter()
            .enumerate()
            .flat_map(|(n, one)| forth[n + 1..].iter().map(move |other| (one, other)))
        {
            if one.from == other.from || one.to == other.to {
                continue;
            }
            let crosses = one.way.windows(2).any(|a| {
                other.way.windows(2).any(|b| {
                    let side = |n: usize| {
                        let [p, q] =
                            [a, b].map(|pair| [pair[0][n].at_most(pair[1][n]), pair[0][n].at_least(pair[1][n])]);
                        p[0] <= q[1] && q[0] <= p[1]
                    };
                    side(0) && side(1)
                })
            });
            assert!(!crosses, "{algorithm:?}: {one:?}, {other:?}");
        }
        // As high as the chart has it.
        let rows =
            |rows: &mut dyn Iterator<Item = f64>| rows.fold(0.0, |most: f64, row| if row > most { row } else { most });
        let chart = Graph::chart(algorithm).places;
        let own = rows(&mut places.iter().map(|place| place[1]));
        assert_eq!(
            own.to_bits(),
            rows(&mut chart.iter().map(|place| f64::from(place[1]))).to_bits(),
            "{algorithm:?}"
        );
    }
}

#[test]
fn operators_lie_where_somebody_has_put_them_as_far_as_there_is_room() {
    let mut random = Random(0x7365_7474_6c65);
    for case in 0..4_000 {
        // Near to one another, as the editor leaves them, or anywhere that a number tells.
        let size = [1.0, 1.0, 40.0, 1e300][case % 4];
        let mut draw = |most: usize| {
            let steps: [f64; 9] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
            steps[random.below(most)]
        };
        let put: Vec<[f64; 2]> = (0..6)
            .map(|_| [size * (0.5 * draw(9) - 1.0), size * (draw(4) + 0.1 * (draw(5) - 2.0))])
            .collect();
        let places = settled(&put);
        let label = format!("case {case}, {put:?}: {places:?}");
        // Those of one row, and of one above another, stay so, and no row between two of them is empty.
        let mut rows: Vec<u64> = places.iter().map(|place| place[1].to_bits()).collect();
        rows.sort_unstable();
        rows.dedup();
        for (number, row) in (0..8).map(f64::from).zip(&rows) {
            assert_eq!(number.to_bits(), *row, "{label}");
        }
        let pairs = (0..6).flat_map(|a| (0..6).filter(move |b| *b != a).map(move |b| (a, b)));
        for (a, b) in pairs {
            let ([x, row], [y, other]) = (places[a], places[b]);
            let asked = (put[a][1].round() + 0.0).total_cmp(&(put[b][1].round() + 0.0));
            assert!(asked.is_eq() || row.total_cmp(&other) == asked, "{label}");
            // In halves of a column, a whole one apart in a row, in their order along it.
            assert!((2.0 * x).fract() == 0.0 && x >= 0.0, "{label}");
            if row.to_bits() == other.to_bits() {
                assert!((x - y).abs() >= 1.0, "{label}");
                assert!(put[a][0] >= put[b][0] || x < y, "{label}");
            }
        }
        // No more than two columns in which none lies, from the first one on.
        let mut columns: Vec<f64> = places.iter().map(|place| place[0]).collect();
        columns.sort_by(f64::total_cmp);
        assert_eq!(columns[0].to_bits(), 0.0f64.to_bits(), "{label}");
        assert!(columns.windows(2).all(|pair| pair[1] - pair[0] <= 2.0), "{label}");
        // Where there is nothing against where they lie they stay there.
        let again = settled(&places);
        assert_eq!(again, places, "{label}");
    }
    assert_eq!(settled(&[]), Vec::<[f64; 2]>::new());
}

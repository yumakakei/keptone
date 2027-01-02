// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Where the editor draws the operators of a graph that no printed chart has (docs/UI.md §3.4): in rows, each
//! above all those that it modulates, and in such orders along them that few lines cross \[SUGIYAMA\].

use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind};

/// Moves numbers as little as it takes, by the sum of the squares of how far each moves, for none to be less than the one
/// before it: neighbours that do not ascend go to their mean together, which is the least that they can move by themselves,
/// until all of them do.
pub(crate) fn ascend(numbers: &mut [f64]) {
    // Runs that have gone to one place: where that is, and how many there are in each.
    let mut runs: Vec<(f64, usize)> = Vec::with_capacity(numbers.len());
    for number in numbers.iter() {
        let mut run = (*number, 1);
        while let Some((place, count)) = runs.pop_if(|last| last.0 > run.0) {
            let all = count + run.1;
            run = ((place * f64_of(count) + run.0 * f64_of(run.1)) / f64_of(all), all);
        }
        runs.push(run);
    }
    let places = runs
        .into_iter()
        .flat_map(|(place, count)| core::iter::repeat_n(place, count));
    numbers
        .iter_mut()
        .zip(places)
        .for_each(|(number, place)| *number = place);
}

/// The rows of a graph's operators, from 0 at the bottom: each one's above those of all that it modulates, as low as that
/// lets it be.
fn rows(graph: &Graph) -> Vec<usize> {
    let mut rows = vec![0; graph.operators()];
    // This comes to an end, as no way along modulations comes back.
    loop {
        let mut is_done = true;
        for edge in modulations(graph) {
            if rows[edge.from] <= rows[edge.to] {
                (rows[edge.from], is_done) = (rows[edge.to] + 1, false);
            }
        }
        if is_done {
            return rows;
        }
    }
}

/// The edges that go down from row to row: the modulations, as no way along them alone comes back.
fn modulations(graph: &Graph) -> impl Iterator<Item = &Edge> {
    graph.edges().iter().filter(|edge| edge.kind == Kind::Modulation)
}

/// The operators with which modulations join each one.
fn joined(graph: &Graph) -> Vec<Vec<usize>> {
    let mut joined = vec![Vec::new(); graph.operators()];
    for edge in modulations(graph) {
        joined[edge.from].push(edge.to);
        joined[edge.to].push(edge.from);
    }
    joined
}

/// How much is to be said against an order of the operators along their rows: how often two lines cross and how often one
/// meets an operator between its ends, as straight lines would, and then how far the lines go to the sides, in halves of a
/// column.
type Against = (usize, usize);

/// Operators in rows, each row's in an order.
#[derive(Debug, Clone)]
struct Arranged<'a> {
    graph: &'a Graph,
    /// Those with which each is joined.
    joined: Vec<Vec<usize>>,
    /// Each operator's row.
    rows: Vec<usize>,
    /// Each row's operators, the lowest row's first, from the left to the right.
    order: Vec<Vec<usize>>,
}

impl Arranged<'_> {
    /// The columns of the operators, from 0 on, in whole numbers and halves: each as near as the others of its row let it
    /// be to the middle of those with which modulations join it.
    fn columns(&self) -> Vec<f64> {
        let mut columns = vec![0.0; self.graph.operators()];
        for row in &self.order {
            (0..).zip(row).for_each(|(n, k)| columns[*k] = f64::from(n));
        }
        let upward = 0..self.order.len();
        let ways = (0..ROUNDS).flat_map(|_| upward.clone().chain(upward.clone().rev()));
        for row in ways.map(|row| &self.order[row]) {
            let wish = |k: usize| {
                let others = &self.joined[k];
                let sum = others.iter().map(|own| columns[*own]).sum::<f64>();
                (!others.is_empty()).then(|| sum / f64_of(others.len()))
            };
            // Less its number along the row, by which it is to lie beyond the first one at the least.
            let wishes = (0..).zip(row).map(|(n, k)| (n, wish(*k)));
            let joined: (Vec<usize>, Vec<f64>) = wishes.filter_map(|(n, wish)| Some((n, wish? - f64_of(n)))).unzip();
            let (numbers, mut places) = joined;
            ascend(&mut places);
            // One that nothing is joined with lies beside the one before it, or the next one where there is none before.
            let mut joined = numbers.into_iter().zip(places).peekable();
            let mut place = joined.peek().map_or(0.0, |(_, place)| *place);
            for (n, k) in row.iter().enumerate() {
                place = joined.next_if(|(number, _)| *number == n).map_or(place, |(_, own)| own);
                columns[*k] = place + f64_of(n);
            }
        }
        let first = columns.iter().copied().fold(f64::INFINITY, f64::at_most);
        columns
            .iter()
            .map(|column| (2.0 * (column - first)).round() / 2.0)
            .collect()
    }

    /// Has two operators of a row change their places wherever that is better, until nothing is, or it has looked at so
    /// many orders that their pairs of lines come to [`PAIRS`].
    fn search(&mut self) {
        let mut looks = PAIRS / self.graph.edges().len().pow(2).max(1);
        if looks == 0 {
            return;
        }
        let mut against = self.against();
        let mut goes_on = true;
        while goes_on {
            goes_on = false;
            for row in 0..self.order.len() {
                let count = self.order[row].len();
                for (a, b) in (0..count).flat_map(|a| (a + 1..count).map(move |b| (a, b))) {
                    if looks == 0 {
                        return;
                    }
                    looks -= 1;
                    self.order[row].swap(a, b);
                    let now = self.against();
                    if now < against {
                        (against, goes_on) = (now, true);
                    } else {
                        self.order[row].swap(a, b);
                    }
                }
            }
        }
    }

    /// What is to be said against it.
    fn against(&self) -> Against {
        let columns = self.columns();
        let at = |k: usize| [columns[k], f64_of(self.rows[k])];
        let lines: Vec<(&Edge, [[f64; 2]; 2])> = modulations(self.graph)
            .map(|edge| (edge, [at(edge.from), at(edge.to)]))
            .collect();
        let pairs = lines
            .iter()
            .enumerate()
            .flat_map(|(n, one)| lines[n + 1..].iter().map(move |other| (one, other)));
        let crossings = pairs.filter(|((a, one), (b, other))| {
            a.from != b.from && a.to != b.to && a.from != b.to && a.to != b.from && cross(*one, *other)
        });
        let met = lines.iter().map(|(edge, [[x, high], [end, low]])| {
            let between = (self.rows[edge.to] + 1..self.rows[edge.from]).flat_map(|row| &self.order[row]);
            let meets = |k: &&usize| {
                let [own, row] = at(**k);
                let there = x + (end - x) * (high - row) / (high - low);
                (there - own).abs() < 0.5
            };
            between.filter(meets).count()
        });
        let far = lines
            .iter()
            .map(|(_, [[x, _], [end, _]])| 2.0 * (x - end).abs())
            .sum::<f64>();
        (crossings.count() + met.sum::<usize>(), nearest(far))
    }
}

/// How often the operators of each row find their places by those of the rows about it.
const ROUNDS: usize = 4;

/// How many pairs of lines are held against one another in search of a better order, so that an editor opens at once
/// whatever graph a state has: 32 operators, each of which modulates two, take a tenth of them.
const PAIRS: usize = 1 << 24;

/// A count, or a row's number, as a number.
pub(crate) fn f64_of(count: usize) -> f64 {
    u32::try_from(count).map_or(f64::INFINITY, f64::from)
}

/// The count that is nearest to a number.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the nearest count, the largest beyond it"
)]
pub(crate) fn nearest(number: f64) -> usize {
    number.round() as usize
}

/// Whether two lines between two places each cross, or meet where one of them ends.
fn cross(one: [[f64; 2]; 2], other: [[f64; 2]; 2]) -> bool {
    // On which side of a line a place lies.
    let side = |[[x, y], [end, low]]: [[f64; 2]; 2], [a, b]: [f64; 2]| (end - x) * (b - y) - (low - y) * (a - x);
    let apart = |line: [[f64; 2]; 2], ends: [[f64; 2]; 2]| side(line, ends[0]) * side(line, ends[1]) <= 0.0;
    apart(one, other) && apart(other, one)
}

/// The places of a graph's operators, OP1's first: each one's column, from 0 on the left, in whole numbers and halves, and
/// its row, from 0 at the bottom, in which those lie that modulate no other. Those that no line joins with anything lie
/// beside the others.
#[must_use]
pub fn arranged(graph: &Graph) -> Vec<[f64; 2]> {
    let mut is_joined = vec![false; graph.operators()];
    let ends = graph.edges().iter().flat_map(|edge| [edge.from, edge.to]);
    ends.chain(graph.carriers().iter().copied())
        .for_each(|operator| is_joined[operator] = true);
    // The numbers that these have without the others, which come after them.
    let (mut numbers, mut count) = (vec![0; graph.operators()], 0);
    for is_own in [true, false] {
        for (number, _) in numbers
            .iter_mut()
            .zip(&is_joined)
            .filter(|(_, joined)| **joined == is_own)
        {
            *number = count;
            count += 1;
        }
    }
    let edges = graph.edges().iter().map(|edge| Edge {
        from: numbers[edge.from],
        to: numbers[edge.to],
        kind: edge.kind,
    });
    let carriers = graph.carriers().iter().map(|operator| numbers[*operator]);
    let count = is_joined.iter().filter(|joined| **joined).count();
    let others = Graph::new(count, edges.collect::<Vec<Edge>>(), carriers.collect::<Vec<usize>>());
    let mut places = others.map_or_default(|others| in_rows(&others));
    beside(&mut places, graph.operators());
    numbers.iter().map(|number| places[*number]).collect()
}

/// The same of a graph each of whose operators is joined with something.
fn in_rows(graph: &Graph) -> Vec<[f64; 2]> {
    let (rows, joined) = (rows(graph), joined(graph));
    let mut order = vec![Vec::new(); rows.iter().max().map_or(0, |row| row + 1)];
    rows.iter().enumerate().for_each(|(k, row)| order[*row].push(k));
    let mut own = Arranged {
        graph,
        joined,
        rows,
        order,
    };
    own.search();
    let columns = own.columns().into_iter().zip(&own.rows);
    columns.map(|(column, row)| [column, f64_of(*row)]).collect()
}

/// How far apart two columns are drawn at the most between which no operator lies.
const APART: f64 = 2.0;

/// How many rows those have at the least that lie beside the others.
const BESIDE: usize = 3;

/// Gives those of so many operators a column and a row each that come after others which have theirs: on the right of all of
/// these, one above another from their lowest row on, in as many rows as they have, and in more where they would have more
/// than twice as many columns.
fn beside(places: &mut Vec<[f64; 2]>, operators: usize) {
    let more = operators.saturating_sub(places.len());
    let [last, low, high] = places.iter().fold(
        [-1.0, f64::INFINITY, f64::NEG_INFINITY],
        |[last, low, high], [column, row]| [column.at_least(last), row.at_most(low), row.at_least(high)],
    );
    let (low, own) = if low.is_finite() {
        (low, nearest(high - low).saturating_add(1))
    } else {
        (0.0, 0)
    };
    let rows = own.max(BESIDE).max(more.div_ceil(2).isqrt());
    let place = |n: usize| [last + 1.0 + f64_of(n / rows), low + f64_of(n % rows)];
    places.extend((0..more).map(place));
}

/// A column and a row for each of so many operators, where a user has put the first of them: the others lie beside these.
#[must_use]
pub fn placed(places: &[[f64; 2]], operators: usize) -> Vec<[f64; 2]> {
    let mut every = places[..places.len().min(operators)].to_vec();
    beside(&mut every, operators);
    every
}

/// Where operators are drawn that somebody has put somewhere, each by its column and its row, whatever numbers these are:
/// in the nearest row, without rows between them in which none lies, and as near to their columns, in halves, as the others
/// of their rows let them be, without columns between them in which none lies but for a few.
#[must_use]
pub fn settled(places: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let count = places.len();
    let mut columns: Vec<f64> = places.iter().map(|[column, _]| *column).collect();
    let by_column = |columns: &[f64], mut own: Vec<usize>| {
        own.sort_by(|a, b| columns[*a].total_cmp(&columns[*b]));
        own
    };
    let (mut before, mut column) = (None, 0.0);
    for k in by_column(&columns, (0..count).collect()) {
        let own = columns[k];
        column += before.map_or(0.0, |before: f64| (own - before).at_most(APART));
        (before, columns[k]) = (Some(own), column);
    }
    let rows: Vec<f64> = places.iter().map(|[_, row]| row.round() + 0.0).collect();
    let mut every = rows.clone();
    every.sort_by(f64::total_cmp);
    every.dedup_by(|one, other| one.to_bits() == other.to_bits());
    let mut settled = vec![[0.0; 2]; count];
    for (number, row) in every.iter().enumerate() {
        let is_own = |k: &usize| rows[*k].to_bits() == row.to_bits();
        let own = by_column(&columns, (0..count).filter(is_own).collect());
        // Less its number along the row, by which it is to lie beyond the first one at the least.
        let mut places: Vec<f64> = own.iter().enumerate().map(|(n, k)| columns[*k] - f64_of(n)).collect();
        ascend(&mut places);
        for (n, (k, place)) in own.into_iter().zip(places).enumerate() {
            settled[k] = [(2.0 * place).round() / 2.0 + f64_of(n), f64_of(number)];
        }
    }
    let first = settled
        .iter()
        .map(|[column, _]| *column)
        .fold(f64::INFINITY, f64::at_most);
    settled.into_iter().map(|[column, row]| [column - first, row]).collect()
}

#[cfg(test)]
mod tests {
    use super::{arranged, ascend};
    use crate::canvas::charted;
    use keptone_math::MinMax;
    use keptone_model::graph::{Edge, Graph, Kind};
    use keptone_model::voice::Algorithm;
    use std::time::{Duration, Instant};

    /// Those that play of an algorithm's operators lie as the printed chart has them, from its left side and its lowest row
    /// on, whichever do not play.
    #[test]
    fn what_plays_of_a_chart_begins_at_its_left_side() {
        for algorithm in (0..).map_while(Algorithm::from_step) {
            let chart = Graph::chart(algorithm).places.map(|place| place.map(f64::from));
            for operators in 1..=6 {
                let places = charted(algorithm, operators);
                for side in [0, 1] {
                    let least = places.iter().map(|place| place[side]).fold(f64::INFINITY, f64::at_most);
                    assert!(least.abs() < 1e-9, "{algorithm:?} of {operators}: {places:?}");
                    for (one, other) in places.iter().zip(&chart) {
                        let from_the_first = [one[side] - places[0][side], other[side] - chart[0][side]];
                        assert!((from_the_first[0] - from_the_first[1]).abs() < 1e-9, "{places:?}");
                    }
                }
            }
        }
    }

    /// However many lines a graph has: here each of 64 operators modulates each of 64 others, whose lines make eight
    /// million pairs.
    #[test]
    fn a_graph_of_thousands_of_lines_is_arranged_in_a_moment() {
        let edges = (64..128).flat_map(|from| (0..64).map(move |to| (from, to)));
        let edges = edges.map(|(from, to)| Edge {
            from,
            to,
            kind: Kind::Modulation,
        });
        let graph = Graph::new(128, edges, 0..64).unwrap();
        let start = Instant::now();
        let places = arranged(&graph);
        // Some hundredths of a second, where every order in which two operators change places would take minutes.
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
        let rows: Vec<f64> = places.iter().map(|place| place[1]).collect();
        assert!(
            rows[..64].iter().all(|row| row.to_bits() == 0) && rows[64..].iter().all(|row| (*row - 1.0).abs() < 1e-9)
        );
    }

    /// What ascends does so without having moved further than anything that does: no run of neighbours may move either way
    /// from there without going farther from where they were.
    #[test]
    fn numbers_ascend_by_moving_as_little_as_they_can() {
        let mut state = 7_u64;
        let mut draw = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            f64::from(u32::try_from(state >> 32).expect("32 bits")) / 4_294_967_296.0
        };
        for case in 0..400 {
            let count = case % 10;
            let wishes: Vec<f64> = (0..count).map(|_| 6.0 * draw()).collect();
            let mut places = wishes.clone();
            ascend(&mut places);
            let far = |places: &[f64]| -> f64 { places.iter().zip(&wishes).map(|(a, b)| (a - b) * (a - b)).sum() };
            let holds = |places: &[f64]| places.windows(2).all(|pair| pair[1] - pair[0] >= -1e-9);
            assert!(holds(&places), "{case}: {places:?}");
            let own = far(&places);
            for (from, to) in (0..count).flat_map(|from| (from + 1..=count).map(move |to| (from, to))) {
                for step in [1e-3, -1e-3] {
                    let mut moved = places.clone();
                    moved[from..to].iter_mut().for_each(|place| *place += step);
                    assert!(!holds(&moved) || far(&moved) >= own - 1e-12, "{case}: {from}..{to}");
                }
            }
        }
        // What ascends already stays.
        let mut still = [0.0, 1.0, 1.0, 7.5];
        ascend(&mut still);
        assert!(
            still
                .iter()
                .zip([0.0, 1.0, 1.0, 7.5])
                .all(|(a, b): (&f64, f64)| (a - b).abs() < 1e-12)
        );
    }
}

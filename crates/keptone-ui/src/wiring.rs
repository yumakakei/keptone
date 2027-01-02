// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user does to a graph (docs/UI.md §3.2): each act gives the graph that there is after it, or none where it
//! changes nothing. And which of the 32 algorithms a graph is, by its operators' own numbers or by others (§3.5).

use crate::routes::End;
use keptone_model::graph::{Edge, Graph, Kind, Refusal};
use keptone_model::voice::Algorithm;
use std::collections::BTreeSet;

/// A graph with other edges and carriers: none where these are none, as where modulations alone would close a loop.
fn with(graph: &Graph, edges: Vec<Edge>, carriers: Vec<usize>) -> Result<Graph, Refusal> {
    Graph::new(graph.operators(), edges, carriers)
}

/// The kind of the line from an operator to another or to itself, where there is one.
#[must_use]
pub fn kind_of(graph: &Graph, from: usize, to: usize) -> Option<Kind> {
    let own = graph.edges_to(to).iter().find(|edge| edge.from == from);
    own.map(|edge| edge.kind)
}

/// Whether there is a line from an operator to where it goes.
#[must_use]
pub fn is_joined(graph: &Graph, from: usize, to: End) -> bool {
    match to {
        End::Operator(to) => kind_of(graph, from, to).is_some(),
        End::Output => graph.carriers().contains(&from),
    }
}

/// The graph with a line more, from an operator to another, to itself or to the output: none where there is that line. It
/// is a modulation, or a feedback where it closes a loop that modulations alone would make.
#[must_use]
pub fn joined(graph: &Graph, from: usize, to: End) -> Option<Graph> {
    if from >= graph.operators() || is_joined(graph, from, to) {
        return None;
    }
    let (edges, carriers) = (graph.edges().to_vec(), graph.carriers().to_vec());
    let End::Operator(to) = to else {
        return with(graph, edges, [&carriers[..], &[from]].concat()).ok();
    };
    let of = |kind| {
        let edges = [&edges[..], &[Edge { from, to, kind }]].concat();
        with(graph, edges, carriers.clone())
    };
    of(Kind::Modulation).or_else(|_| of(Kind::Feedback)).ok()
}

/// The graph without a line: none where there is no such one.
#[must_use]
pub fn parted(graph: &Graph, from: usize, to: End) -> Option<Graph> {
    if !is_joined(graph, from, to) {
        return None;
    }
    let is_kept = |edge: &&Edge| edge.from != from || to != End::Operator(edge.to);
    let edges = graph.edges().iter().filter(is_kept).copied().collect();
    let is_carrier = |own: &&usize| **own != from || to != End::Output;
    let carriers = graph.carriers().iter().filter(is_carrier).copied().collect();
    with(graph, edges, carriers).ok()
}

/// The graph with a line of another kind: none where it is of that kind, or where it would close a loop of modulations
/// alone.
#[must_use]
pub fn turned(graph: &Graph, (from, to): (usize, usize), kind: Kind) -> Option<Graph> {
    if kind_of(graph, from, to)? == kind {
        return None;
    }
    let edges = graph.edges().iter().map(|edge| {
        let is_own = (edge.from, edge.to) == (from, to);
        Edge {
            kind: if is_own { kind } else { edge.kind },
            ..*edge
        }
    });
    with(graph, edges.collect(), graph.carriers().to_vec()).ok()
}

/// What becomes of each of so many operators: numbers from 0 on, each once. Those after the last of them stay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order(Vec<usize>);

impl Order {
    /// The one in which each of so many stays.
    #[must_use]
    pub fn same(operators: usize) -> Self {
        Self((0..operators).collect())
    }

    /// The one in which two operators have each other's place.
    #[must_use]
    pub fn exchange(one: usize, other: usize) -> Self {
        let Self(mut order) = Self::same(one.max(other) + 1);
        order.swap(one, other);
        Self(order)
    }

    /// What becomes of an operator.
    #[must_use]
    pub fn of(&self, operator: usize) -> usize {
        self.0.get(operator).copied().unwrap_or(operator)
    }

    /// Whether every operator stays.
    #[must_use]
    pub fn is_same(&self) -> bool {
        self.moved().next().is_none()
    }

    /// Those that do not stay, each with what becomes of it.
    pub fn moved(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.0.iter().copied().enumerate().filter(|(from, to)| from != to)
    }
}

/// The graph with each operator's lines at the one that an order makes of it.
#[must_use]
pub fn reordered(graph: &Graph, order: &Order) -> Option<Graph> {
    let edges = graph.edges().iter().map(|edge| Edge {
        from: order.of(edge.from),
        to: order.of(edge.to),
        kind: edge.kind,
    });
    let carriers = graph.carriers().iter().map(|own| order.of(*own));
    with(graph, edges.collect(), carriers.collect()).ok()
}

/// The graph of the operators that play with the lines that another one has of those that do not. Nobody sees these, so they
/// have no say in what is done to the others: they stay as they are, but where modulations alone would close a loop through
/// them, round which they are feedbacks then.
#[must_use]
pub fn with_others(graph: &Graph, whole: &Graph) -> Option<Graph> {
    let count = graph.operators();
    let is_other = |edge: &Edge| edge.from.max(edge.to) >= count;
    let others = whole.edges().iter().copied().filter(is_other);
    let mut edges: Vec<Edge> = graph.edges().iter().copied().chain(others).collect();
    let others = whole.carriers().iter().filter(|own| **own >= count);
    let carriers: Vec<usize> = graph.carriers().iter().chain(others).copied().collect();
    loop {
        let own = Graph::new(
            whole.operators().max(count),
            edges.iter().copied(),
            carriers.iter().copied(),
        );
        let Err(Refusal::Loop(round)) = own else {
            return own.ok();
        };
        let round: BTreeSet<(usize, usize)> = round.iter().map(|edge| (edge.from, edge.to)).collect();
        // There is one at the least, as those that play make a graph by themselves.
        let on_it = edges
            .iter_mut()
            .filter(|edge| is_other(edge) && round.contains(&(edge.from, edge.to)));
        if on_it.map(|edge| edge.kind = Kind::Feedback).count() == 0 {
            return None;
        }
    }
}

/// Which algorithm a graph is whose lines join six of its operators, the first that there is, and by what its operators
/// become that algorithm's: themselves where that is so for any of the 32, and else whatever order it takes, in which the
/// others have the numbers that are left. None where it is none of them.
#[must_use]
pub fn algorithm_of(graph: &Graph) -> Option<(Algorithm, Order)> {
    let ends = graph.edges().iter().flat_map(|edge| [edge.from, edge.to]);
    let joined: BTreeSet<usize> = ends.chain(graph.carriers().iter().copied()).collect();
    let joined = <[usize; 6]>::try_from(Vec::from_iter(joined)).ok()?;
    let every = || (1..=32).filter_map(Algorithm::new);
    let chart = |algorithm: Algorithm| Graph::of_algorithm(algorithm, true).of(graph.operators());
    if let Some(own) = every().find(|algorithm| chart(*algorithm) == *graph) {
        return Some((own, Order::same(graph.operators())));
    }
    every().find_map(|algorithm| {
        let becomes = order_between(graph, &chart(algorithm), &joined)?;
        // The others take the numbers from 6 on, in their own order.
        let mut others = joined.len()..;
        let of = |operator: usize| match joined.binary_search(&operator) {
            Ok(place) => Some(becomes[place]),
            Err(_) => others.next(),
        };
        Some((algorithm, Order((0..graph.operators()).map_while(of).collect())))
    })
}

/// What six operators of a graph become in another one that has the same lines between its first six.
fn order_between(graph: &Graph, other: &Graph, own: &[usize; 6]) -> Option<[usize; 6]> {
    let sizes = |graph: &Graph| (graph.edges().len(), graph.carriers().len());
    let mut order = [usize::MAX; 6];
    (sizes(graph) == sizes(other) && fits((graph, other), own, 0, &mut order)).then_some(order)
}

/// Finds what those from one on become, those before it having found that: each what has the same lines with them.
fn fits(graphs: (&Graph, &Graph), own: &[usize; 6], n: usize, order: &mut [usize; 6]) -> bool {
    if n == own.len() {
        return true;
    }
    let (graph, other) = graphs;
    (0..own.len()).any(|becomes| {
        let is_free = !order[..n].contains(&becomes);
        order[n] = becomes;
        let like =
            |from: usize, to: usize| kind_of(graph, own[from], own[to]) == kind_of(other, order[from], order[to]);
        let carries = |graph: &Graph, operator: usize| graph.carriers().contains(&operator);
        is_free
            && carries(graph, own[n]) == carries(other, becomes)
            && (0..=n).all(|before| like(before, n) && like(n, before))
            && fits(graphs, own, n + 1, order)
    })
}

#[cfg(test)]
mod tests {
    use super::{Order, algorithm_of, is_joined, joined, kind_of, parted, reordered, turned, with_others};
    use crate::routes::End;
    use keptone_model::graph::{Edge, Graph, Kind};
    use keptone_model::voice::Algorithm;
    use std::collections::BTreeSet;

    /// The outputs of a `SplitMix64` generator, below a number.
    struct Random(u64);

    impl Random {
        fn below(&mut self, count: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            usize::try_from((z ^ (z >> 31)) >> 33).expect("31 bits") % count
        }
    }

    /// Every order of six operators, each once.
    fn orders() -> Vec<Order> {
        let mut every = vec![Order::same(6)];
        for last in 1..6 {
            let before = every.clone();
            for place in 0..last {
                every.extend(before.iter().map(|order| {
                    let mut order = order.clone();
                    order.0.swap(place, last);
                    order
                }));
            }
        }
        every
    }

    /// Whether modulations alone lead from an operator to another.
    fn leads(graph: &Graph, from: usize, to: usize) -> bool {
        let mut reached = [false; 6];
        reached[from] = true;
        for _ in 0..6 {
            for edge in graph.edges().iter().filter(|edge| edge.kind == Kind::Modulation) {
                reached[edge.to] |= reached[edge.from];
            }
        }
        reached[to]
    }

    /// Lines come, go and become of the other kind one after another: each act changes its own line alone, and whatever is
    /// drawn is a graph.
    #[test]
    fn a_line_is_drawn_and_taken_away_by_itself() {
        let mut random = Random(0x6c69_6e65);
        let mut graph = Graph::of_algorithm(Algorithm::FIRST, true);
        let (mut drawn, mut back, mut turns) = (0, 0, 0);
        for _ in 0..30_000 {
            let (from, to) = (random.below(6), random.below(7));
            let to = if to == 6 { End::Output } else { End::Operator(to) };
            let was = is_joined(&graph, from, to);
            let act = random.below(3);
            let next = if act == 0 {
                let next = joined(&graph, from, to);
                assert_eq!(next.is_none(), was, "{graph:?}: {from} to {to:?}");
                if let (Some(next), End::Operator(to)) = (&next, to) {
                    // A feedback where it closes a loop of modulations, and only there.
                    let closes = leads(&graph, to, from);
                    let kind = if closes { Kind::Feedback } else { Kind::Modulation };
                    assert_eq!(kind_of(next, from, to), Some(kind), "{graph:?}: {from} to {to}");
                    back += usize::from(closes);
                    drawn += 1;
                }
                next
            } else if let (1, End::Operator(to)) = (act, to) {
                let was = kind_of(&graph, from, to);
                let kind = if was == Some(Kind::Feedback) {
                    Kind::Modulation
                } else {
                    Kind::Feedback
                };
                let next = turned(&graph, (from, to), kind);
                // A modulation as long as none leads back from where it goes, and a feedback in any case.
                let is_one = was.is_some() && (kind == Kind::Feedback || !leads(&graph, to, from));
                assert_eq!(next.is_some(), is_one, "{graph:?}: {from} to {to}");
                assert!(next.iter().all(|next| kind_of(next, from, to) == Some(kind)));
                turns += usize::from(is_one);
                next
            } else {
                let next = parted(&graph, from, to);
                assert_eq!(next.is_some(), was, "{graph:?}: {from} to {to:?}");
                next
            };
            let Some(next) = next else { continue };
            assert_eq!(is_joined(&next, from, to), act == 1 && to != End::Output || !was);
            // Nothing else has changed.
            let others = |graph: &Graph| -> Vec<Edge> {
                let own = |edge: &&Edge| edge.from != from || to != End::Operator(edge.to);
                graph.edges().iter().filter(own).copied().collect()
            };
            assert_eq!(others(&next), others(&graph));
            let carriers = |graph: &Graph| -> Vec<usize> {
                let own = |own: &&usize| **own != from || to != End::Output;
                graph.carriers().iter().filter(own).copied().collect()
            };
            assert_eq!(carriers(&next), carriers(&graph));
            graph = next;
        }
        assert!(drawn > 2000 && back > 500 && turns > 2000, "{drawn}, {back}, {turns}");
        // Of operators that there are not there are no lines.
        assert_eq!(joined(&graph, 6, End::Output), None);
        assert_eq!(joined(&graph, 0, End::Operator(6)), None);
        assert_eq!(parted(&graph, 9, End::Output), None);
    }

    /// A graph of six operators with the lines that another one has of four more: all of them, and each as it is but where
    /// modulations alone would lead round through it.
    #[test]
    fn lines_of_others_stay_and_close_no_loop() {
        let mut random = Random(0x6f74_6865);
        let mut graph = |operators: usize| {
            let mut edges: Vec<Edge> = Vec::new();
            for _ in 0..3 * operators {
                let (from, to) = (random.below(operators), random.below(operators));
                // By an order of their own, so that as many go up as down.
                let is_modulation = 7 * from % 11 > 7 * to % 11 && random.below(5) > 0;
                let kind = if is_modulation {
                    Kind::Modulation
                } else {
                    Kind::Feedback
                };
                if edges.iter().all(|edge| (edge.from, edge.to) != (from, to)) {
                    edges.push(Edge { from, to, kind });
                }
            }
            let carriers: Vec<usize> = (0..operators).filter(|_| random.below(3) == 0).collect();
            Graph::new(operators, edges, carriers).expect("a graph")
        };
        let (mut mended, mut others) = (0, 0);
        for _ in 0..3000 {
            let whole = graph(10);
            // Of operators in another order, so that the two do not fit together as they are.
            let own = reordered(&graph(6), &Order(vec![5, 4, 3, 2, 1, 0])).expect("a graph");
            let both = with_others(&own, &whole).expect("a graph");
            assert_eq!((both.operators(), both.of(6)), (10, own.clone()), "{whole:?}");
            let of_others = |graph: &Graph| -> Vec<Edge> {
                let edges = graph.edges().iter().copied();
                edges.filter(|edge| edge.from.max(edge.to) >= 6).collect()
            };
            let carriers =
                |graph: &Graph| -> Vec<usize> { graph.carriers().iter().copied().filter(|own| *own >= 6).collect() };
            assert_eq!(carriers(&both), carriers(&whole));
            let (was, is) = (of_others(&whole), of_others(&both));
            assert_eq!(was.len(), is.len());
            let turned: Vec<Edge> = was
                .iter()
                .zip(&is)
                .filter(|(was, is)| was != is)
                .map(|(was, _)| *was)
                .collect();
            let is_same = |(was, is): (&Edge, &Edge)| (was.from, was.to) == (is.from, is.to);
            assert!(was.iter().zip(&is).all(is_same), "{whole:?}");
            // Where nothing has to give way nothing does, and what does is one that has modulated.
            let every = own.edges().iter().chain(&was).copied();
            let fits = Graph::new(
                10,
                every,
                carriers(&whole).into_iter().chain(own.carriers().iter().copied()),
            );
            assert_eq!(fits.is_ok(), turned.is_empty(), "{own:?} in {whole:?}");
            assert!(turned.iter().all(|edge| edge.kind == Kind::Modulation));
            mended += usize::from(!turned.is_empty());
            others += is.len();
        }
        assert!(mended > 200 && others > 10_000, "{mended} of {others}");
        // Of as many operators or more there is nobody else.
        let own = Graph::of_algorithm(Algorithm::FIRST, true);
        assert_eq!(with_others(&own.of(8), &own), Some(own.of(8)));
    }

    #[test]
    fn a_line_is_of_the_other_kind_wherever_that_makes_a_graph() {
        // 6 → 5 → 4 → 3 and 2 → 1, and 6 back to itself.
        let graph = Graph::of_algorithm(Algorithm::FIRST, true);
        let back = turned(&graph, (1, 0), Kind::Feedback).expect("a graph");
        assert_eq!(kind_of(&back, 1, 0), Some(Kind::Feedback));
        assert_eq!(turned(&back, (1, 0), Kind::Modulation), Some(graph.clone()));
        // It is of that kind, would hear itself at once, or is none.
        assert_eq!(turned(&graph, (1, 0), Kind::Modulation), None);
        assert_eq!(turned(&graph, (5, 5), Kind::Modulation), None);
        assert_eq!(turned(&graph, (0, 1), Kind::Feedback), None);
    }

    #[test]
    fn an_algorithm_is_found_by_whatever_numbers_its_operators_have() {
        let orders = orders();
        let distinct: BTreeSet<&[usize]> = orders.iter().map(|order| &*order.0).collect();
        assert_eq!((orders.len(), distinct.len()), (720, 720));
        let few = if cfg!(debug_assertions) { 7 } else { 1 };
        for algorithm in (1..=32).filter_map(Algorithm::new) {
            let graph = Graph::of_algorithm(algorithm, true);
            assert_eq!(algorithm_of(&graph), Some((algorithm, Order::same(6))));
            for order in orders.iter().step_by(few) {
                let other = reordered(&graph, order).expect("a graph");
                let (found, order) = algorithm_of(&other).expect("an algorithm");
                // Which may be another one that is the same but for the numbers.
                assert_eq!(
                    reordered(&other, &order),
                    Some(Graph::of_algorithm(found, true)),
                    "{other:?}"
                );
                let own = (1..=32).filter_map(Algorithm::new);
                let is_one = own.map(|own| Graph::of_algorithm(own, true)).any(|own| own == other);
                assert_eq!(order.is_same(), is_one, "{other:?}");
            }
            // Whatever differs from it in one line is none of them, or another one just as it is: without one, with one of
            // the other kind, and with one from another operator to the output.
            let edges = || graph.edges().iter();
            let less = edges().map(|edge| parted(&graph, edge.from, End::Operator(edge.to)));
            let turned = edges().map(|edge| {
                let other = match edge.kind {
                    Kind::Modulation => Kind::Feedback,
                    Kind::Feedback => Kind::Modulation,
                };
                turned(&graph, (edge.from, edge.to), other)
            });
            let pairs = graph
                .carriers()
                .iter()
                .flat_map(|own| (0..6).map(move |other| (*own, other)));
            let moved = pairs.map(|(own, other)| joined(&parted(&graph, own, End::Output)?, other, End::Output));
            let mut count = 0;
            for other in less
                .chain(turned)
                .chain(moved)
                .flatten()
                .filter(|other| *other != graph)
            {
                if let Some((found, order)) = algorithm_of(&other) {
                    assert_eq!(
                        reordered(&other, &order),
                        Some(Graph::of_algorithm(found, true)),
                        "{other:?}"
                    );
                }
                count += 1;
            }
            assert!(count >= graph.edges().len(), "{algorithm:?}: {count}");
        }
        // 32 carriers' lines without a feedback are none.
        let alone = Graph::new(6, [], 0..6).expect("a graph");
        assert_eq!(algorithm_of(&alone), None);
        // Two that change places do so once more to be where they were.
        let graph = Graph::of_algorithm(Algorithm::new(9).expect("one"), true);
        let other = reordered(&graph, &Order::exchange(1, 4)).expect("a graph");
        assert_ne!(other, graph);
        assert_eq!(reordered(&other, &Order::exchange(4, 1)), Some(graph));
    }

    /// Of more operators than six any six may make an algorithm, whose numbers they then have, the others having what is
    /// left; and an order says nothing of those after its last one.
    #[test]
    fn any_six_of_more_operators_are_an_algorithm() {
        let mut random = Random(0x7369_7820);
        for algorithm in (1..=32).filter_map(Algorithm::new) {
            let chart = Graph::of_algorithm(algorithm, true).of(11);
            assert_eq!(algorithm_of(&chart), Some((algorithm, Order::same(11))));
            for _ in 0..40 {
                let mut order = Order::same(11);
                for place in (1..11).rev() {
                    order.0.swap(place, random.below(place + 1));
                }
                let graph = reordered(&chart, &order).expect("a graph");
                let (found, back) = algorithm_of(&graph).expect("an algorithm");
                let own = Graph::of_algorithm(found, true).of(11);
                assert_eq!(reordered(&graph, &back), Some(own), "{graph:?}");
                let every: BTreeSet<usize> = (0..11).map(|operator| back.of(operator)).collect();
                assert_eq!(every, BTreeSet::from_iter(0..11), "{back:?}");
                // Those that no line joins keep their order.
                let heard = graph.heard();
                let others: Vec<usize> = (0..11).filter(|k| !heard[*k]).map(|k| back.of(k)).collect();
                assert_eq!(others, [6, 7, 8, 9, 10], "{back:?}");
                // A line more from one of those makes it none.
                let alone = heard.iter().position(|heard| !heard).expect("five that are not");
                assert_eq!(algorithm_of(&joined(&graph, alone, End::Output).expect("a line")), None);
            }
        }
        let order = Order::exchange(7, 2);
        assert_eq!([2, 7, 8, 100].map(|own| order.of(own)), [7, 2, 8, 100]);
        assert_eq!(order.moved().collect::<Vec<_>>(), [(2, 7), (7, 2)]);
        assert!(!order.is_same() && Order::exchange(3, 3).is_same());
        // Five of them make none.
        assert_eq!(algorithm_of(&Graph::of_algorithm(Algorithm::FIRST, true).of(5)), None);
    }
}

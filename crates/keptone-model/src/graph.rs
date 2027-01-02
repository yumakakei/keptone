// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The operator graph (docs/MATH.md §8): a graph of any number of operators,
//! the edges along which they modulate one another and the carriers, whose
//! outputs a voice adds, and the DX7's 32 algorithms as graphs of six.
//!
//! Any directed graph is one (MATH §8.4), so that the 32 algorithms are 32 of
//! its values and nothing in it is bound to them: an edge joins any operator
//! to any other, in either direction, or to itself; loops of any length, and
//! any number of them, are allowed, each with a feedback edge, by which alone
//! what goes round may be taken back; and any of the operators are carriers. A
//! graph names its operators by their indices, 0 for OP1, as
//! [`crate::voice::Voice`] holds them; the table of the algorithms gives them
//! by their numbers, as the chart it transcribes does.

use crate::voice::Algorithm;

/// What sets an edge's gain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A modulation, of unit gain (MATH §8.1).
    Modulation,
    /// A feedback edge, of the gain that its FB sets (MATH §9.1).
    Feedback,
}

/// An edge of a graph: operator `from` modulates operator `to`, both by their
/// indices, with the gain that its kind says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Edge {
    /// The index of the operator that modulates.
    pub from: usize,
    /// The index of the operator modulated.
    pub to: usize,
    /// What sets its gain.
    pub kind: Kind,
}

/// Where the printed chart draws the operators of an algorithm ([`Graph::chart`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chart {
    /// Of each operator, OP1 first, the column, from 0 on the left, and the row, from 0 at the
    /// bottom, as many as the modulations between it and the voice's output.
    pub places: [[u8; 2]; 6],
    /// Whether the feedback goes round the left side of its operators, and not the right one.
    pub is_left: bool,
}

/// Why some edges and carriers make no graph ([`Graph::new`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// One of them names an operator that there is not, by its index.
    Operator(usize),
    /// A modulation and a feedback edge go from one operator to another, or to itself.
    Twice {
        /// The operator that modulates.
        from: usize,
        /// The one modulated.
        to: usize,
    },
    /// Modulations alone lead round a loop: these, each from the operator that the one before it
    /// enters, and the first from that of the last.
    Loop(Vec<Edge>),
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Operator(index) => write!(f, "operator {} that the graph does not have", index + 1),
            Self::Twice { from, to } => {
                write!(f, "two edges from operator {} to operator {}", from + 1, to + 1)
            }
            Self::Loop(edges) => {
                write!(f, "a loop without a feedback edge:")?;
                for edge in edges {
                    write!(f, " {} \u{2192}", edge.from + 1)?;
                }
                let first = edges.first().map_or(0, |edge| edge.from + 1);
                write!(f, " {first}")
            }
        }
    }
}

impl core::error::Error for Refusal {}

/// A graph of operators (MATH §8.4): operators 0 to N − 1, the edges along
/// which they modulate one another, and the carriers.
///
/// It holds each edge and each carrier once, two operators joined in one
/// direction by one edge at most, the edges in ascending order of the operator
/// modulated and then of the one that modulates and the carriers in ascending
/// order: the orders of the sums of MATH §8.2, so that two graphs of the same
/// edges and carriers are equal however they were given.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Graph {
    /// N.
    operators: usize,
    /// The edges, in their order.
    edges: Vec<Edge>,
    /// The carriers' indices, ascending.
    carriers: Vec<usize>,
}

impl Graph {
    /// The graph of `operators` operators with these edges and carriers, in
    /// any order and each any number of times.
    ///
    /// # Errors
    ///
    /// Why they make none ([`Refusal`]).
    pub fn new(
        operators: usize,
        edges: impl IntoIterator<Item = Edge>,
        carriers: impl IntoIterator<Item = usize>,
    ) -> Result<Self, Refusal> {
        let graph = Self::ordered(operators, edges.into_iter().collect(), carriers.into_iter().collect());
        let ends = graph.edges.iter().flat_map(|edge| [edge.from, edge.to]);
        if let Some(beyond) = ends.chain(graph.carriers.iter().copied()).find(|k| *k >= operators) {
            return Err(Refusal::Operator(beyond));
        }
        let mut pairs = graph.edges.windows(2);
        if let Some(pair) = pairs.find(|pair| (pair[0].to, pair[0].from) == (pair[1].to, pair[1].from)) {
            let Edge { from, to, .. } = pair[0];
            return Err(Refusal::Twice { from, to });
        }
        match graph.modulated_round() {
            Some(edges) => Err(Refusal::Loop(edges)),
            None => Ok(graph),
        }
    }

    /// The modulations of a loop round which they lead alone, each from the operator that the one before
    /// it enters, if there is one.
    ///
    /// The operators that no loop leads to are placed one after another, each after those that modulate
    /// it (Kahn's order); whatever is left hears another that is left, so that the way back along these edges
    /// comes round.
    fn modulated_round(&self) -> Option<Vec<Edge>> {
        let modulations = || self.edges.iter().filter(|edge| edge.kind == Kind::Modulation);
        let mut heard_by = vec![Vec::new(); self.operators];
        let mut waits = vec![0_usize; self.operators];
        for edge in modulations() {
            heard_by[edge.from].push(edge.to);
            waits[edge.to] += 1;
        }
        let mut ready: Vec<usize> = (0..self.operators).filter(|k| waits[*k] == 0).collect();
        while let Some(k) = ready.pop() {
            for &to in &heard_by[k] {
                waits[to] -= 1;
                if waits[to] == 0 {
                    ready.push(to);
                }
            }
        }
        let mut operator = waits.iter().position(|waits| *waits > 0)?;
        // Each operator's place on the way back, if it has been there.
        let mut way: Vec<Edge> = Vec::new();
        let mut places = vec![None; self.operators];
        loop {
            if let Some(place) = places[operator].replace(way.len()) {
                way.drain(..place);
                way.reverse();
                return Some(way);
            }
            let heard = self.edges_to(operator).iter();
            let left = |edge: &&Edge| edge.kind == Kind::Modulation && waits[edge.from] > 0;
            let edge = heard.copied().find(|edge| left(&edge))?;
            way.push(edge);
            operator = edge.from;
        }
    }

    /// The graph of six operators of one of the DX7's algorithms, as the chart
    /// printed on the instruments' panels draws it \[DX7-PANEL\], with its
    /// feedback edge where `feedback` is true, as the engine takes it at every
    /// FB, κ being 0 at FB 0 (MATH §8.1), and without it where false. The
    /// feedback edge is a self-loop, but in
    /// algorithms 4 and 6, whose edges from OP4 and from OP5 to OP6 close loops
    /// of three operators and of two.
    #[must_use]
    pub fn of_algorithm(algorithm: Algorithm, feedback: bool) -> Self {
        let mut graph = Self {
            operators: OPERATORS,
            edges: Vec::new(),
            carriers: Vec::new(),
        };
        graph.become_algorithm(algorithm, feedback);
        graph
    }

    /// Becomes the graph of an algorithm, as [`Graph::of_algorithm`] gives it, which takes no memory where it has the
    /// room ([`Graph::with_room`]).
    fn become_algorithm(&mut self, algorithm: Algorithm, feedback: bool) {
        let (modulations, (from, to), carriers) = ALGORITHMS[usize::from(algorithm.step())];
        let Self {
            operators,
            edges,
            carriers: own,
        } = self;
        *operators = OPERATORS;
        edges.clear();
        edges.extend(modulations.iter().map(|&(from, to)| edge(from, to, Kind::Modulation)));
        edges.extend(feedback.then_some(edge(from, to, Kind::Feedback)));
        edges.sort_unstable_by_key(|edge| (edge.to, edge.from));
        own.clear();
        own.extend(carriers.iter().map(|&number| index(number)));
    }

    /// How the chart printed on the instruments' panels draws an algorithm \[DX7-PANEL\].
    #[must_use]
    pub fn chart(algorithm: Algorithm) -> Chart {
        let (modulations, _, _) = ALGORITHMS[usize::from(algorithm.step())];
        let mut places = COLUMNS[usize::from(algorithm.step())].map(|column| [column, 0]);
        // Every operator but the carriers has a higher number than those that it modulates, the first of which come
        // first.
        for number in 1..=6 {
            let first = modulations.iter().find(|(from, _)| *from == number);
            if let Some(&(from, to)) = first {
                places[index(from)][1] = places[index(to)][1] + 1;
            }
        }
        Chart {
            places,
            is_left: matches!(algorithm.number(), 2 | 8 | 9 | 15),
        }
    }

    /// The graph of these edges and carriers, put in their orders, each once.
    fn ordered(operators: usize, mut edges: Vec<Edge>, mut carriers: Vec<usize>) -> Self {
        edges.sort_unstable_by_key(|edge| (edge.to, edge.from, edge.kind));
        edges.dedup();
        carriers.sort_unstable();
        carriers.dedup();
        Self {
            operators,
            edges,
            carriers,
        }
    }

    /// N, the number of operators.
    #[must_use]
    pub fn operators(&self) -> usize {
        self.operators
    }

    /// The edges, in ascending order of the operator modulated and then of the
    /// one that modulates.
    #[must_use]
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// The edges into an operator, in ascending order of the operator that
    /// modulates, the order in which its modulation adds them (MATH §8.2): an
    /// edge from itself among them where it modulates itself, and none for an
    /// index beyond the graph.
    #[must_use]
    pub fn edges_to(&self, operator: usize) -> &[Edge] {
        let start = self.edges.partition_point(|edge| edge.to < operator);
        let end = self.edges.partition_point(|edge| edge.to <= operator);
        &self.edges[start..end]
    }

    /// The carriers' indices, ascending, the order in which the voice adds
    /// their outputs (MATH §8.2).
    #[must_use]
    pub fn carriers(&self) -> &[usize] {
        &self.carriers
    }

    /// Which operators are heard: the carriers, and all whose outputs go to one that is heard along edges of either kind.
    #[must_use]
    pub fn heard(&self) -> Vec<bool> {
        let mut heard = vec![false; self.operators];
        let mut next = self.carriers.clone();
        while let Some(operator) = next.pop() {
            if !core::mem::replace(&mut heard[operator], true) {
                next.extend(self.edges_to(operator).iter().map(|edge| edge.from));
            }
        }
        heard
    }

    /// In how many places another graph is drawn otherwise: the ordered pairs of operators that an edge joins in one of
    /// the two alone, or an edge of another kind, and the operators that are carriers in one of them alone.
    #[must_use]
    pub fn distance(&self, other: &Self) -> usize {
        let pair = |edge: &Edge| (edge.to, edge.from);
        let of = |graph: &Self, edge: &Edge| {
            let place = graph.edges.binary_search_by_key(&pair(edge), pair);
            place.ok().map(|place| graph.edges[place].kind)
        };
        // Those of this graph that the other has not, or otherwise, and then those that this one has not.
        let own = self.edges.iter().filter(|edge| of(other, edge) != Some(edge.kind));
        let others = other.edges.iter().filter(|edge| of(self, edge).is_none());
        let only = |one: &Self, other: &Self| {
            let carriers = one.carriers.iter();
            carriers.filter(|k| other.carriers.binary_search(k).is_err()).count()
        };
        own.count() + others.count() + only(self, other) + only(other, self)
    }

    /// The algorithm whose graph, with its feedback edge, is drawn most like this one, the first of those that are so
    /// alike, and in how many places it is drawn otherwise ([`Graph::distance`]).
    #[must_use]
    pub fn nearest(&self) -> (Algorithm, usize) {
        let every = (0..).map_while(Algorithm::from_step);
        let distances = every.map(|own| (self.distance(&Self::of_algorithm(own, true)), own));
        distances
            .min()
            .map_or((Algorithm::FIRST, 0), |(distance, own)| (own, distance))
    }

    /// The same graph of so many operators: of more of them those after its own have no edge and are no carriers, and of
    /// fewer it has the edges between them and the carriers among them alone.
    #[must_use]
    pub fn of(&self, operators: usize) -> Self {
        let mut graph = Self {
            operators,
            edges: Vec::new(),
            carriers: Vec::new(),
        };
        graph.take(self, operators);
        graph
    }

    /// How many operators there are up to the last one that has an edge or is a carrier.
    fn joined(&self) -> usize {
        let ends = self.edges.iter().map(|edge| edge.from.max(edge.to));
        ends.chain(self.carriers.last().copied())
            .max()
            .map_or(0, |last| last + 1)
    }

    /// Takes the edges and the carriers of another graph that lie among its first so many operators.
    fn take(&mut self, other: &Self, operators: usize) {
        let edges = other.edges.iter().filter(|edge| edge.from.max(edge.to) < operators);
        self.edges.clear();
        self.edges.extend(edges);
        let carriers = other.carriers.iter().filter(|own| **own < operators);
        self.carriers.clear();
        self.carriers.extend(carriers);
    }
}

/// How many operators an algorithm has.
const OPERATORS: usize = 6;

/// A graph that a patch has of its own beside its voice's algorithm (docs/MATH.md §8.4): any graph of its
/// operators, which a user has drawn. It is there whether the patch plays it or not, so that a host's automation goes
/// from it to an algorithm and back.
///
/// It is of six operators, or of as many as there are up to the last one that has an edge or is a carrier.
#[derive(Debug)]
pub struct UserGraph {
    /// The graph, and of how many operators it may be.
    graph: Graph,
    room: usize,
    /// Whether the patch plays it, in the place of its voice's algorithm.
    is_played: bool,
    /// Where the editor draws its operators, OP1 first, each by its column, from 0 on the left, and its row, from 0 at
    /// the bottom, where a user has put them (docs/UI.md §3.4): none, or as many of them as the user has put there.
    places: Vec<[f64; 2]>,
}

impl UserGraph {
    /// That of a patch in which nobody has drawn one: the first algorithm's, which it does not play.
    #[must_use]
    pub fn initial() -> Self {
        Self {
            graph: Graph::of_algorithm(Algorithm::FIRST, true),
            room: usize::MAX,
            is_played: false,
            places: Vec::new(),
        }
    }

    /// The same with the memory for every graph of so many operators, six at the least, and no more of them; none where it
    /// cannot be had.
    pub(crate) fn confined(&self, operators: usize) -> Option<Self> {
        let mut own = Self {
            graph: Graph {
                operators: OPERATORS,
                edges: room_for(operators.checked_mul(operators)?)?,
                carriers: room_for(operators)?,
            },
            room: operators,
            is_played: false,
            places: room_for(operators)?,
        };
        own.set_from(self);
        Some(own)
    }

    /// How many bytes that takes.
    pub(crate) fn bytes(operators: usize) -> Option<usize> {
        let edges = operators.checked_mul(operators)?.checked_mul(size_of::<Edge>())?;
        let others = operators.checked_mul(size_of::<usize>() + size_of::<[f64; 2]>())?;
        edges.checked_add(others)
    }

    /// Takes as much of another graph as there is room for.
    fn take(&mut self, other: &Graph) {
        self.graph.take(other, self.room);
        self.graph.operators = self.graph.joined().max(OPERATORS);
    }

    /// Becomes that one again, which allocates nothing.
    pub(crate) fn clear(&mut self) {
        self.graph.become_algorithm(Algorithm::FIRST, true);
        self.is_played = false;
        self.places.clear();
    }

    /// Whether its patch plays it.
    #[must_use]
    pub const fn is_played(&self) -> bool {
        self.is_played
    }

    /// Has its patch play it, or not.
    pub(crate) const fn play(&mut self, is_played: bool) {
        self.is_played = is_played;
    }

    /// The graph.
    #[must_use]
    pub const fn graph(&self) -> &Graph {
        &self.graph
    }

    /// Takes another one, unless its patch is confined to fewer operators ([`crate::patch::Patch::confine`]), and says
    /// whether it did.
    pub fn draw(&mut self, graph: &Graph) -> bool {
        let has_room = graph.joined() <= self.room;
        if has_room {
            self.take(graph);
        }
        has_room
    }

    /// Where its operators are drawn, as far as a user has put them: for the others, and for all where there are none, the
    /// editor is to find places.
    #[must_use]
    pub fn places(&self) -> &[[f64; 2]] {
        &self.places
    }

    /// Has them drawn elsewhere, or where the editor finds places for them where it is given none, if these are finite
    /// numbers and there is room for so many, and says whether it did. −0 is taken as 0, so that equal places are written
    /// alike.
    pub fn put(&mut self, places: &[[f64; 2]]) -> bool {
        let are = places.len() <= self.room && places.iter().flatten().all(|place| place.is_finite());
        if are {
            self.places.clear();
            self.places
                .extend(places.iter().map(|place| place.map(|number| number + 0.0)));
        }
        are
    }

    /// Takes another one's graph and places, as far as there is room, and stays played or not as it is.
    pub fn redraw(&mut self, other: &Self) {
        self.take(&other.graph);
        self.places.clear();
        self.places.extend(other.places.iter().take(self.room));
    }

    /// Becomes another one, as far as there is room.
    pub fn set_from(&mut self, other: &Self) {
        self.redraw(other);
        self.is_played = other.is_played;
    }
}

impl PartialEq for UserGraph {
    /// Whether two are the same, whatever they have room for.
    fn eq(&self, other: &Self) -> bool {
        (&self.graph, self.is_played, &self.places) == (&other.graph, other.is_played, &other.places)
    }
}

impl Clone for UserGraph {
    /// One with as much room.
    fn clone(&self) -> Self {
        let Graph { edges, carriers, .. } = &self.graph;
        let mut copy = Self {
            graph: Graph {
                operators: OPERATORS,
                edges: Vec::with_capacity(edges.capacity()),
                carriers: Vec::with_capacity(carriers.capacity()),
            },
            places: Vec::with_capacity(self.places.capacity()),
            ..*self
        };
        copy.set_from(self);
        copy
    }
}

/// A vector with the memory for so many, none where it cannot be had.
fn room_for<T>(count: usize) -> Option<Vec<T>> {
    let mut all = Vec::new();
    all.try_reserve_exact(count).ok()?;
    Some(all)
}

/// How much of an operator's output the edge to another carries, a factor for each ordered pair
/// of a patch's operators (docs/MATH.md §8.4): 1 where the patch has no other, as in every
/// voice of the DX7; from −1 to 1 on its scale, or beyond it any finite binary64 (§0.5). That of
/// a pair that no edge joins does nothing.
#[derive(Debug)]
pub struct Factors {
    /// Those that are not 1, each with the operators from which and to which its edge goes, in the order of these.
    others: Vec<((usize, usize), f64)>,
    /// Of how many operators it may have any.
    room: usize,
}

impl Factors {
    /// Each of them 1.
    pub const ONES: Self = Self {
        others: Vec::new(),
        room: usize::MAX,
    };

    /// The same with the memory for those of so many operators and no more; none where it cannot be had.
    pub(crate) fn confined(&self, operators: usize) -> Option<Self> {
        let mut own = Self {
            others: room_for(operators.checked_mul(operators)?)?,
            room: operators,
        };
        own.set_from(self);
        Some(own)
    }

    /// How many bytes that takes.
    pub(crate) fn bytes(operators: usize) -> Option<usize> {
        operators
            .checked_mul(operators)?
            .checked_mul(size_of::<((usize, usize), f64)>())
    }

    /// Each of them 1 again.
    pub(crate) fn clear(&mut self) {
        self.others.clear();
    }

    /// How many operators there are up to the last one to or from which an edge has another than 1.
    pub(crate) fn operators(&self) -> usize {
        let ends = self.others.iter().map(|((from, to), _)| from.max(to) + 1);
        ends.max().unwrap_or(0)
    }

    /// Those that are not 1, each with the operators from which and to which its edge goes, in the order of these.
    pub fn others(&self) -> impl Iterator<Item = ((usize, usize), f64)> + '_ {
        self.others.iter().copied()
    }

    /// The one of the edge from an operator to another, by their indices.
    #[must_use]
    pub fn get(&self, from: usize, to: usize) -> f64 {
        let place = self.others.binary_search_by_key(&(from, to), |own| own.0);
        place.map_or(1.0, |place| self.others[place].1)
    }

    /// Gives an edge another, if it is a finite number and the patch is not confined to fewer operators
    /// ([`crate::patch::Patch::confine`]), and says whether it did. −0 is taken as 0, so that equal factors are written
    /// alike.
    pub fn set(&mut self, edge: (usize, usize), factor: f64) -> bool {
        if edge.0.max(edge.1) >= self.room || !factor.is_finite() {
            return false;
        }
        let (factor, place) = (factor + 0.0, self.others.binary_search_by_key(&edge, |own| own.0));
        match (place, factor.to_bits() == 1.0_f64.to_bits()) {
            (Ok(place), false) => self.others[place].1 = factor,
            (Ok(place), true) => drop(self.others.remove(place)),
            (Err(place), false) => self.others.insert(place, (edge, factor)),
            (Err(_), true) => {}
        }
        true
    }

    /// Takes those of another, as far as there is room for the operators.
    pub(crate) fn set_from(&mut self, other: &Self) {
        let own = other.others.iter().filter(|((from, to), _)| from.max(to) < &self.room);
        self.others.clear();
        self.others.extend(own);
    }
}

impl PartialEq for Factors {
    /// Whether two are the same, whatever they have room for.
    fn eq(&self, other: &Self) -> bool {
        self.others == other.others
    }
}

impl Clone for Factors {
    /// Those with as much room.
    fn clone(&self) -> Self {
        let mut copy = Self {
            others: Vec::with_capacity(self.others.capacity()),
            room: self.room,
        };
        copy.set_from(self);
        copy
    }
}

/// The edge between two operators given by their numbers.
fn edge(from: u8, to: u8, kind: Kind) -> Edge {
    Edge {
        from: index(from),
        to: index(to),
        kind,
    }
}

/// The index of an operator given by its number, 1 or more.
fn index(number: u8) -> usize {
    usize::from(number) - 1
}

/// A row of the table of the algorithms: the modulations, each (from, to) by
/// the operators' numbers, in ascending order of the operator modulated and
/// then of the one that modulates; the feedback edge; and the carriers'
/// numbers, ascending.
type Row = (&'static [(u8, u8)], (u8, u8), &'static [u8]);

/// The 32 algorithms: the chart printed on the panels of the DX7 and of the DX7II
/// \[DX7-PANEL\], read from a photograph of a DX7II-D's: boxes numbered by
/// their operators, a line from a modulator down to each operator it
/// modulates, a loop from an operator's output back to an input for the
/// feedback, and the carriers joined by the line beneath them. Two encodings
/// made apart from the chart agree with it in all 32, \[MSFA\]'s flags and the
/// OPS's algorithm ROM as \[SHIRRIFF-ALG\] reads it from the die, which
/// tests/algorithms.rs checks (docs/VERIFICATION.md V16).
static ALGORITHMS: [Row; 32] = [
    (&[(2, 1), (4, 3), (5, 4), (6, 5)], (6, 6), &[1, 3]),
    (&[(2, 1), (4, 3), (5, 4), (6, 5)], (2, 2), &[1, 3]),
    (&[(2, 1), (3, 2), (5, 4), (6, 5)], (6, 6), &[1, 4]),
    (&[(2, 1), (3, 2), (5, 4), (6, 5)], (4, 6), &[1, 4]),
    (&[(2, 1), (4, 3), (6, 5)], (6, 6), &[1, 3, 5]),
    (&[(2, 1), (4, 3), (6, 5)], (5, 6), &[1, 3, 5]),
    (&[(2, 1), (4, 3), (5, 3), (6, 5)], (6, 6), &[1, 3]),
    (&[(2, 1), (4, 3), (5, 3), (6, 5)], (4, 4), &[1, 3]),
    (&[(2, 1), (4, 3), (5, 3), (6, 5)], (2, 2), &[1, 3]),
    (&[(2, 1), (3, 2), (5, 4), (6, 4)], (3, 3), &[1, 4]),
    (&[(2, 1), (3, 2), (5, 4), (6, 4)], (6, 6), &[1, 4]),
    (&[(2, 1), (4, 3), (5, 3), (6, 3)], (2, 2), &[1, 3]),
    (&[(2, 1), (4, 3), (5, 3), (6, 3)], (6, 6), &[1, 3]),
    (&[(2, 1), (4, 3), (5, 4), (6, 4)], (6, 6), &[1, 3]),
    (&[(2, 1), (4, 3), (5, 4), (6, 4)], (2, 2), &[1, 3]),
    (&[(2, 1), (3, 1), (5, 1), (4, 3), (6, 5)], (6, 6), &[1]),
    (&[(2, 1), (3, 1), (5, 1), (4, 3), (6, 5)], (2, 2), &[1]),
    (&[(2, 1), (3, 1), (4, 1), (5, 4), (6, 5)], (3, 3), &[1]),
    (&[(2, 1), (3, 2), (6, 4), (6, 5)], (6, 6), &[1, 4, 5]),
    (&[(3, 1), (3, 2), (5, 4), (6, 4)], (3, 3), &[1, 2, 4]),
    (&[(3, 1), (3, 2), (6, 4), (6, 5)], (3, 3), &[1, 2, 4, 5]),
    (&[(2, 1), (6, 3), (6, 4), (6, 5)], (6, 6), &[1, 3, 4, 5]),
    (&[(3, 2), (6, 4), (6, 5)], (6, 6), &[1, 2, 4, 5]),
    (&[(6, 3), (6, 4), (6, 5)], (6, 6), &[1, 2, 3, 4, 5]),
    (&[(6, 4), (6, 5)], (6, 6), &[1, 2, 3, 4, 5]),
    (&[(3, 2), (5, 4), (6, 4)], (6, 6), &[1, 2, 4]),
    (&[(3, 2), (5, 4), (6, 4)], (3, 3), &[1, 2, 4]),
    (&[(2, 1), (4, 3), (5, 4)], (5, 5), &[1, 3, 6]),
    (&[(4, 3), (6, 5)], (6, 6), &[1, 2, 3, 5]),
    (&[(4, 3), (5, 4)], (5, 5), &[1, 2, 3, 6]),
    (&[(6, 5)], (6, 6), &[1, 2, 3, 4, 5]),
    (&[], (6, 6), &[1, 2, 3, 4, 5, 6]),
];

/// The columns in which the same chart draws the operators of each algorithm, OP1's first, from
/// 0 on the left.
static COLUMNS: [[u8; 6]; 32] = [
    [0, 0, 1, 1, 1, 1],
    [0, 0, 1, 1, 1, 1],
    [0, 0, 0, 1, 1, 1],
    [0, 0, 0, 1, 1, 1],
    [0, 0, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2],
    [2, 2, 2, 1, 0, 1],
    [2, 2, 2, 1, 0, 1],
    [3, 3, 1, 0, 1, 2],
    [3, 3, 1, 0, 1, 2],
    [0, 0, 1, 1, 0, 1],
    [0, 0, 1, 1, 0, 1],
    [1, 0, 1, 1, 2, 2],
    [1, 0, 1, 1, 2, 2],
    [1, 0, 1, 2, 2, 2],
    [0, 0, 0, 1, 2, 1],
    [0, 1, 0, 2, 1, 2],
    [0, 1, 0, 2, 3, 2],
    [0, 0, 1, 2, 3, 2],
    [0, 1, 1, 2, 3, 2],
    [0, 1, 2, 3, 4, 3],
    [0, 1, 2, 3, 4, 3],
    [0, 1, 1, 3, 2, 3],
    [0, 1, 1, 3, 2, 3],
    [0, 0, 1, 1, 1, 2],
    [0, 1, 2, 2, 3, 3],
    [0, 1, 2, 2, 2, 3],
    [0, 1, 2, 3, 4, 4],
    [0, 1, 2, 3, 4, 5],
];

#[cfg(test)]
impl UserGraph {
    /// Where its vectors are in memory, and how much room each has.
    pub(crate) fn places_in_memory(&self) -> [(usize, usize); 3] {
        let Graph { edges, carriers, .. } = &self.graph;
        [
            (edges.as_ptr().addr(), edges.capacity()),
            (carriers.as_ptr().addr(), carriers.capacity()),
            (self.places.as_ptr().addr(), self.places.capacity()),
        ]
    }
}

#[cfg(test)]
impl Factors {
    /// Where they are in memory, and for how many there is room.
    pub(crate) fn place_in_memory(&self) -> (usize, usize) {
        (self.others.as_ptr().addr(), self.others.capacity())
    }
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A patch: what a part plays (docs/DESIGN.md §6.4), a DX7 voice with the
//! DX7II's supplement and fractional scaling where it has them, and with operators after the sixth, the
//! factors of its graph's edges and a graph that a user has drawn, which are Keptone's own.
//!
//! There is no last operator of a patch (docs/MATH.md §8.4): one that nobody has given anything is as it starts
//! ([`Operator::INITIAL`]). A patch grows with what it is given; one that is confined to a room ([`Patch::confine`])
//! takes nothing of operators beyond that, and no memory ever, so that the audio thread can hold it.
//!
//! A patch made of a DX7's voice has neither of the DX7II's, nothing of an operator after the sixth, every factor of it is
//! 1, it plays its algorithm, and so it plays as a DX7 voice; one
//! made of a DX7II's has either or both. What these do to the sound is written
//! in docs/MATH.md with the milestones that give it (docs/DESIGN.md §16);
//! until then a patch holds them and they are not heard.

use std::borrow::Cow;

use crate::dx7ii::FractionalScaling;
use crate::graph::{Factors, Graph, UserGraph};
use crate::supplement::Supplement;
use crate::voice::{Algorithm, Operator, Voice};

/// The operators of a patch after its voice's six, OP7's first, as many as have been given something; the others are as
/// they start, so that two patches that differ in such ones alone are the same.
#[derive(Debug)]
pub struct Further {
    own: Vec<Operator>,
    /// How many there may be.
    room: usize,
}

impl Further {
    /// None, which may be any number.
    const NONE: Self = Self {
        own: Vec::new(),
        room: usize::MAX,
    };

    /// The one of an index.
    fn get(&self, index: usize) -> &Operator {
        self.own.get(index).unwrap_or(&Operator::INITIAL)
    }

    /// The same to be changed: none beyond the room that there is.
    fn get_mut(&mut self, index: usize) -> Option<&mut Operator> {
        if (self.own.len()..self.room).contains(&index) {
            self.own.resize(index + 1, Operator::INITIAL);
        }
        self.own.get_mut(index)
    }

    /// How many there are up to the last one that is not as it starts.
    fn count(&self) -> usize {
        let last = self.own.iter().rposition(|own| *own != Operator::INITIAL);
        last.map_or(0, |last| last + 1)
    }

    /// Takes those of another, as far as there is room.
    fn set_from(&mut self, other: &Self) {
        self.own.clear();
        self.own.extend_from_slice(&other.own[..other.count().min(self.room)]);
    }
}

impl PartialEq for Further {
    fn eq(&self, other: &Self) -> bool {
        self.own[..self.count()] == other.own[..other.count()]
    }
}

impl Clone for Further {
    /// As many with as much room.
    fn clone(&self) -> Self {
        let mut copy = Self {
            own: Vec::with_capacity(self.own.capacity()),
            room: self.room,
        };
        copy.set_from(self);
        copy
    }
}

/// How many operators a voice has.
const OF_A_VOICE: usize = 6;

/// A patch: a voice, the operators after its six, the supplement and the fractional scaling it has, its graph's factors, and
/// a graph of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    /// The voice.
    pub voice: Voice,
    /// The operators after its six, which [`Patch::operator`] tells and [`Patch::operator_mut`] changes.
    pub further: Further,
    /// The voice's supplement, if it has one.
    pub supplement: Option<Supplement>,
    /// The voice's fractional scaling, if it has one.
    pub fractional_scaling: Option<FractionalScaling>,
    /// How much of an operator's output each edge of its graph carries (docs/MATH.md §8.4).
    pub factors: Factors,
    /// A graph that a user has drawn, which the patch plays or not ([`Patch::play_user_graph`]).
    pub user_graph: UserGraph,
}

impl Patch {
    /// The patch a part starts with (MATH §13.5): the DX7's VOICE INIT
    /// ([`Voice::init`]).
    #[must_use]
    pub fn init() -> Self {
        Self::of_voice(Voice::init())
    }

    /// The patch of a voice as a DX7 has it: with no supplement and no fractional scaling, and
    /// with edges that carry the whole of their operators' outputs.
    #[must_use]
    pub fn of_voice(voice: Voice) -> Self {
        Self {
            voice,
            further: Further::NONE,
            supplement: None,
            fractional_scaling: None,
            factors: Factors::ONES,
            user_graph: UserGraph::initial(),
        }
    }

    /// An operator by its index, 0 for OP1: one of its voice's, or one after them, of which there is no last.
    #[must_use]
    pub fn operator(&self, index: usize) -> &Operator {
        match index.checked_sub(OF_A_VOICE) {
            Some(index) => self.further.get(index),
            None => &self.voice.operators[index],
        }
    }

    /// The same to be changed: none where the patch is confined to fewer ([`Patch::confine`]).
    pub fn operator_mut(&mut self, index: usize) -> Option<&mut Operator> {
        match index.checked_sub(OF_A_VOICE) {
            Some(index) => self.further.get_mut(index),
            None => self.voice.operators.get_mut(index),
        }
    }

    /// How many operators it says anything of: six, or as many as there are up to the last one that is not as it starts, that
    /// has a line in the graph that a user has drawn or a place there, or to or from which a line has a factor of its own.
    #[must_use]
    pub fn operators(&self) -> usize {
        let drawn = self.user_graph.graph().operators().max(self.user_graph.places().len());
        let own = (OF_A_VOICE + self.further.count()).max(self.factors.operators());
        own.max(drawn)
    }

    /// Confines it to so many operators, six at the least, and takes the memory for all that can be said of these: whatever
    /// changes it from then on takes nothing of any others, and allocates nothing. Its copies are confined as it is. None
    /// where the memory cannot be had.
    #[must_use]
    pub fn confine(mut self, operators: usize) -> Option<Self> {
        let operators = operators.max(OF_A_VOICE);
        let further = operators - OF_A_VOICE;
        let mut own = Vec::new();
        own.try_reserve_exact(further).ok()?;
        own.extend_from_slice(&self.further.own[..self.further.count().min(further)]);
        self.further = Further { own, room: further };
        self.factors = self.factors.confined(operators)?;
        self.user_graph = self.user_graph.confined(operators)?;
        Some(self)
    }

    /// How many bytes a patch takes beside its own when it is confined to so many operators; none where that is more than
    /// there can be.
    #[must_use]
    pub fn bytes(operators: usize) -> Option<usize> {
        let operators = operators.max(OF_A_VOICE);
        let further = (operators - OF_A_VOICE).checked_mul(size_of::<Operator>())?;
        let lines = Factors::bytes(operators)?.checked_add(UserGraph::bytes(operators)?)?;
        further.checked_add(lines)
    }

    /// The graph that it plays: the one that a user has drawn, or its voice's algorithm's, with the feedback edge that
    /// this has at every FB (MATH §8.1).
    #[must_use]
    pub fn graph(&self) -> Cow<'_, Graph> {
        if self.user_graph.is_played() {
            Cow::Borrowed(self.user_graph.graph())
        } else {
            Cow::Owned(Graph::of_algorithm(self.voice.algorithm, true))
        }
    }

    /// Plays an algorithm; the graph that a user has drawn stays.
    pub const fn play(&mut self, algorithm: Algorithm) {
        self.voice.algorithm = algorithm;
        self.user_graph.play(false);
    }

    /// Plays the graph that a user has drawn. Its voice's algorithm is then the first, which nobody hears.
    pub const fn play_user_graph(&mut self) {
        self.voice.algorithm = Algorithm::FIRST;
        self.user_graph.play(true);
    }

    /// Leaves of what a voice's dump has not what a patch of it has: six operators, and an algorithm whose edges carry all.
    pub(crate) fn clear_beside_the_voice(&mut self) {
        self.further.own.clear();
        self.factors.clear();
        self.user_graph.clear();
    }

    /// The voice that an instrument of the DX7's family is given of it, which has six operators and one of the 32
    /// algorithms: where it plays another graph the one whose graph is drawn most like that ([`Graph::nearest`]). And whether
    /// that is all of it: that it plays the graph that the patch does, each edge carrying as much, and that the patch has no
    /// operator after the sixth of which it says anything.
    #[must_use]
    pub fn as_voice(&self) -> (Cow<'_, Voice>, bool) {
        let graph = self.graph();
        let (algorithm, distance) = if self.user_graph.is_played() {
            graph.nearest()
        } else {
            (self.voice.algorithm, 0)
        };
        let carries_all = |factor: f64| factor.to_bits() == 1.0_f64.to_bits();
        let mut edges = graph.edges().iter();
        let is_whole = distance == 0
            && self.further.count() == 0
            && edges.all(|edge| carries_all(self.factors.get(edge.from, edge.to)));
        let voice = if algorithm == self.voice.algorithm {
            Cow::Borrowed(&self.voice)
        } else {
            Cow::Owned(Voice {
                algorithm,
                ..self.voice.clone()
            })
        };
        (voice, is_whole)
    }

    /// Takes every value of another patch but its voice's name. Where it is confined, it takes those of as many operators as
    /// it has room for, and allocates nothing.
    pub fn set_from(&mut self, other: &Self) {
        let Self {
            voice,
            further,
            supplement,
            fractional_scaling,
            factors,
            user_graph,
        } = other;
        self.voice.set_from(voice);
        self.further.set_from(further);
        self.supplement.clone_from(supplement);
        self.fractional_scaling.clone_from(fractional_scaling);
        self.factors.set_from(factors);
        self.user_graph.set_from(user_graph);
    }
}

#[cfg(test)]
mod tests {
    use super::Patch;
    use crate::graph::{Edge, Graph, Kind};
    use crate::voice::{Operator, Value};

    /// Everything that can be said of so many operators: each with values of its own, a line between each two of them, its
    /// factor, and places.
    fn full(operators: usize) -> Patch {
        let mut patch = Patch::init();
        for (own, level) in (0..operators).zip(1_u8..) {
            patch.operator_mut(own).expect("one").output_level = Value::saturating(level);
        }
        let pairs = || (0..operators).flat_map(|from| (0..operators).map(move |to| (from, to)));
        let kind = |from, to| if from > to { Kind::Modulation } else { Kind::Feedback };
        let edges = pairs().map(|(from, to)| Edge {
            from,
            to,
            kind: kind(from, to),
        });
        let graph = Graph::new(operators, edges, 0..operators).expect("a graph");
        assert!(patch.user_graph.draw(&graph) && patch.user_graph.put(&vec![[1.5, 2.0]; operators]));
        patch.play_user_graph();
        assert!(pairs().all(|edge| patch.factors.set(edge, 0.25)));
        assert_eq!(patch.operators(), operators);
        patch
    }

    /// What a patch that is confined takes stays where it was in memory, whatever that is, and so do its copies: the audio
    /// thread asks for none.
    #[test]
    fn a_patch_that_is_confined_takes_no_memory() {
        let place = |patch: &Patch| {
            let own = &patch.further.own;
            let further = (own.as_ptr().addr(), own.capacity());
            (
                further,
                patch.factors.place_in_memory(),
                patch.user_graph.places_in_memory(),
            )
        };
        for room in [6, 7, 9] {
            let mut own = Patch::init().confine(room).expect("memory");
            assert_eq!(own, Patch::init());
            let mut copy = own.clone();
            let before = [&own, &copy].map(place);
            for operators in [room, 6, 12, room] {
                let other = full(operators);
                own.set_from(&other);
                copy.set_from(&other);
                // As much of it as is of the operators for which there is room.
                let shown = operators.min(room);
                for k in 0..14 {
                    let expected = if k < shown {
                        other.operator(k)
                    } else {
                        &Operator::INITIAL
                    };
                    let expected = if k < 6 { other.operator(k) } else { expected };
                    assert_eq!(own.operator(k), expected, "{operators} in {room}: {k}");
                    for own in [&mut own, &mut copy] {
                        assert_eq!(own.operator_mut(k).is_some(), k < room, "{k} in {room}");
                    }
                }
                assert_eq!(*own.graph(), other.graph().of(shown));
                assert_eq!(own.user_graph.places().len(), shown);
                assert_eq!(own.factors.others().count(), shown * shown);
                assert_eq!(copy, own);
            }
            // Nor does what it is given one after another, which is nothing of any others.
            assert!(!own.factors.set((room, 0), 0.5) && !own.factors.set((0, room), 0.5));
            let whole = own.clone();
            let line = Edge {
                from: 1,
                to: 0,
                kind: Kind::Modulation,
            };
            assert!(
                !own.user_graph
                    .draw(&Graph::new(room + 1, [line], [room]).expect("a graph"))
            );
            assert!(!own.user_graph.put(&vec![[0.0; 2]; room + 1]));
            assert_eq!(own, whole);
            assert!(
                own.user_graph
                    .draw(&Graph::new(room + 1, [], [room - 1]).expect("a graph"))
            );
            own.user_graph.redraw(&full(12).user_graph);
            own.clear_beside_the_voice();
            assert_eq!(own.operators(), 6);
            own.set_from(&full(room));
            assert_eq!([&own, &copy].map(place), before, "{room}");
        }
    }

    /// One that is confined has what it had before of the operators that it may be of.
    #[test]
    fn a_patch_keeps_what_it_has_when_it_is_confined() {
        for (operators, room) in [(6, 6), (9, 9), (9, 12), (9, 7), (12, 3)] {
            let whole = full(operators);
            let own = whole.clone().confine(room).expect("memory");
            let shown = operators.min(room.max(6));
            assert_eq!(own.operators(), shown, "{operators} in {room}");
            assert!((0..shown).all(|k| own.operator(k) == whole.operator(k)));
            assert_eq!(*own.graph(), whole.graph().of(shown));
            assert_eq!(own.user_graph.places(), &whole.user_graph.places()[..shown]);
            assert_eq!(own.factors.others().count(), shown * shown);
            assert_eq!(own == whole, shown == operators);
        }
    }

    #[test]
    fn a_patch_says_how_many_bytes_it_takes_to_be_confined() {
        for room in [0, 6, 8, 40] {
            let own = Patch::init().confine(room).expect("memory");
            let [edges, carriers, places] = own.user_graph.places_in_memory().map(|(_, room)| room);
            let (_, factors) = own.factors.place_in_memory();
            let bytes = edges * size_of::<Edge>()
                + carriers * size_of::<usize>()
                + places * size_of::<[f64; 2]>()
                + factors * size_of::<((usize, usize), f64)>()
                + own.further.own.capacity() * size_of::<Operator>();
            assert_eq!(Patch::bytes(room), Some(bytes), "{room}");
        }
        assert_eq!(Patch::bytes(usize::MAX), None);
        assert!(Patch::init().confine(usize::MAX).is_none());
    }
}

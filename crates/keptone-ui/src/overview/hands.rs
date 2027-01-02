// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user does with the graph (docs/UI.md §3.2): draws lines from one operator to another, takes them away, moves
//! operators, and has two of them change places or values. Whatever is done to an algorithm gives the patch a graph of its
//! own, and each act is a step that goes back as a whole.

use super::{Overview, algorithm_of};
use crate::arrange::settled;
use crate::canvas::{self, Marks};
use crate::meaning;
use crate::places::{Act, Places, Region, Target};
use crate::routes::End;
use crate::wiring::{self, Order};
use keptone_host::parameters::Parameter;
use keptone_math::MinMax;
use keptone_model::graph::{Graph, Kind};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_platform::{Key, Modifiers};
use std::collections::BTreeMap;
use std::time::Instant;

/// The graph of so many operators that a patch plays, as its user sees it: the lines of those that do not play are none of
/// it.
pub(super) fn graph_of(patch: &Patch, operators: usize) -> Graph {
    patch.graph().of(operators)
}

/// A line that is being drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wire {
    from: usize,
    /// Where it went to, if it has been taken away from there.
    taken: Option<End>,
}

impl Wire {
    /// Where it goes to by what it is let go at: to an operator, its port included, to the output, or nowhere, as at the port
    /// from which it comes.
    fn end(self, target: Target) -> Option<End> {
        match target {
            Target::Port(operator) if operator == self.from => None,
            Target::Operator(operator) | Target::Port(operator) | Target::Panel(operator) => {
                Some(End::Operator(operator))
            }
            Target::Output(_) => Some(End::Output),
            _ => None,
        }
    }

    /// The graph that there is once it is let go at a target: none where that changes nothing, as where there is such a line
    /// already, be it this one. One that has been taken away from where it went is no more where it is let go beside
    /// everything.
    fn made(self, graph: &Graph, target: Target) -> Option<Graph> {
        let end = self.end(target);
        let without = self.taken.map(|was| wiring::parted(graph, self.from, was));
        match (without, end) {
            (None, Some(end)) => wiring::joined(graph, self.from, end),
            (Some(without), Some(end)) if self.taken != Some(end) => wiring::joined(&without?, self.from, end),
            (Some(without), None) if target == Target::Canvas => without,
            _ => None,
        }
    }
}

/// An operator that goes along with the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Moved {
    operator: usize,
    /// How far it has gone, in logical pixels.
    by: [f64; 2],
    /// Which keys are held.
    keys: Modifiers,
}

impl Moved {
    /// The operator that it meets where the pointer is: with Alt or Control held, as else it goes wherever it is let go.
    fn meets(self, target: Target) -> Option<usize> {
        let (Target::Operator(other) | Target::Port(other) | Target::Panel(other)) = target else {
            return None;
        };
        (other != self.operator && (self.keys.alt || self.keys.control)).then_some(other)
    }
}

/// What a user has begun with the graph that is shown, and which of its lines is selected.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Hands {
    wire: Option<Wire>,
    moved: Option<Moved>,
    line: Option<(usize, End)>,
}

impl Hands {
    /// Whether a line is being drawn.
    pub(super) const fn is_drawing(&self) -> bool {
        self.wire.is_some()
    }

    /// Where what has been begun would go, which the graph shows: to what lies where the user is.
    pub(super) fn goes_to(&self, places: &Places) -> Option<(Option<Target>, Option<[f64; 2]>)> {
        let has_begun = self.wire.is_some() || self.moved.is_some();
        has_begun.then(|| (places.under(), places.hand()))
    }

    /// The line that is selected, which the graph that is shown has or not.
    pub(super) const fn line(&self) -> Option<(usize, End)> {
        self.line
    }

    /// How a graph shows it, with the operators that are selected.
    pub(super) fn marks<'a>(&self, graph: &Graph, places: &Places, selected: &'a [usize]) -> Marks<'a> {
        let over = places.over();
        let of = match over {
            Some(Target::Operator(operator) | Target::Panel(operator) | Target::Port(operator)) => Some(operator),
            _ => None,
        };
        let line = match over {
            Some(Target::Line(from, to)) => Some((from, to)),
            _ => None,
        };
        // While a line is drawn its own port alone is to be seen.
        let port = match self.wire {
            Some(wire) => Some((wire.from, true)),
            None => of.map(|operator| (operator, over == Some(Target::Port(operator)))),
        };
        // Where something would come of it if it were let go.
        let meets = places.under().and_then(|target| match (self.wire, self.moved) {
            (Some(wire), _) => wire.end(target).filter(|_| wire.made(graph, target).is_some()),
            (None, Some(moved)) => moved.meets(target).map(End::Operator),
            (None, None) => None,
        });
        Marks {
            selected,
            over: of,
            is_gear: matches!(over, Some(Target::Panel(_))),
            port: port.filter(|_| self.moved.is_none()),
            lines: [line, self.line],
            wire: self.wire.and_then(|wire| Some((wire.from, places.hand()?))),
            taken: self.wire.and_then(|wire| Some((wire.from, wire.taken?))),
            meets,
            moved: self.moved.map(|moved| (moved.operator, moved.by)),
        }
    }
}

impl Overview {
    /// Does what an act does with the graph, and says whether it was one of those.
    pub(super) fn do_by_hand(&mut self, act: Act) -> bool {
        let is_there = self.places.acted() == Region::Graph;
        match act {
            // A line that a click has begun ends where the next one is.
            Act::Click(target, _) | Act::Press(target, ..) if self.hands.is_drawing() => {
                let is_own = is_there && self.hands.wire.is_some_and(|wire| wire.end(target).is_some());
                self.end_wire(is_there.then_some(target));
                // Whatever else it is about happens as well.
                return is_own || matches!(target, Target::Port(_) | Target::Canvas);
            }
            Act::Click(Target::Port(from), _) | Act::Drag(Target::Port(from), ..) => {
                self.hands.wire = Some(Wire { from, taken: None });
            }
            Act::Drag(Target::Line(from, to), ..) => {
                self.hands.wire = Some(Wire { from, taken: Some(to) });
            }
            Act::Drop(Target::Port(_) | Target::Line(..)) => {
                let target = self.places.under();
                self.end_wire(target);
            }
            Act::Drag(Target::Operator(operator), [right, down], keys) if is_there => {
                let [x, y] = self.hands.moved.map_or([0.0; 2], |moved| moved.by);
                let by = [x + right, y + down];
                self.hands.moved = Some(Moved { operator, by, keys });
            }
            Act::Drop(Target::Operator(_)) if is_there => self.put_down(),
            Act::Click(Target::Line(from, to), _) => self.hands.line = Some((from, to)),
            Act::Click(Target::Cut, _) => self.cut(),
            Act::Click(Target::Turn(is_back), _) => self.turn_line(is_back),
            Act::Click(Target::Tidy, _) => self.play_graph(None, &[]),
            Act::Click(Target::Adopt, _) => self.adopt(),
            Act::Click(Target::Exchange(is_of_values), _) => {
                if let [one, other] = *self.operators() {
                    let order = Order::exchange(one, other);
                    if is_of_values {
                        self.move_values(&order);
                    } else {
                        self.reorder(&order);
                    }
                }
            }
            Act::Click(Target::Copy, _) => {
                let selected = self.operators().to_vec();
                if let Some((from, others)) = selected.split_last() {
                    for to in others {
                        self.copy_values(*from, *to);
                    }
                }
            }
            _ => {
                // Whatever else is clicked in the graph is about something else than its line.
                if is_there
                    && matches!(
                        act,
                        Act::Click(Target::Operator(_) | Target::Panel(_) | Target::Canvas, _)
                    )
                {
                    self.hands.line = None;
                }
                return false;
            }
        }
        true
    }

    /// Ends what has been begun without doing it, and says whether there was anything.
    pub(super) fn drop_hands(&mut self) -> bool {
        let before = self.hands;
        self.hands = Hands::default();
        before != self.hands
    }

    /// Takes the line away at which the keys are, or else the one that is selected.
    pub(super) fn cut_there(&mut self, now: Instant) {
        if let Some((Target::Line(from, to), _)) = self.places.focus() {
            self.hands.line = Some((from, to));
        }
        if self.hands.line.is_some() {
            self.act(Act::Click(Target::Cut, Modifiers::default()), now);
        }
    }

    /// The part that is shown.
    fn part(&self) -> Option<&Part> {
        self.view.seen().parts.get(self.shown())
    }

    /// How many operators play.
    fn count(&self) -> usize {
        self.view.seen().operators
    }

    /// The graph that the part plays.
    fn graph(&self) -> Option<Graph> {
        self.part().map(|part| graph_of(&part.patch, self.count()))
    }

    /// Where its operators are drawn.
    fn operators_places(&self) -> Vec<[f64; 2]> {
        self.part()
            .map_or_default(|part| self.sketch.places_of(&part.patch, self.count()))
    }

    /// Ends the line that is being drawn at what the user lets it go at.
    fn end_wire(&mut self, target: Option<Target>) {
        let Some((wire, target)) = self.hands.wire.take().zip(target) else {
            return;
        };
        let Some(patch) = self.part().map(|part| &part.patch) else {
            return;
        };
        let Some(next) = wire.made(&graph_of(patch, self.count()), target) else {
            return;
        };
        if let Some(End::Operator(to)) = wire.end(target) {
            // It takes along what it has carried, and one that is new carries all.
            let carried = match wire.taken {
                Some(End::Operator(was)) => patch.factors.get(wire.from, was),
                _ => 1.0,
            };
            self.put_own(PartParameter::of_edge(wire.from, to), carried);
        }
        // Where it has been selected, or its end, that one is so now.
        self.hands.line = self.hands.line.and_then(|_| Some((wire.from, wire.end(target)?)));
        self.change_graph(Some(next));
    }

    /// Takes the line away that is selected.
    fn cut(&mut self) {
        let Some(graph) = self.graph() else { return };
        let line = self.hands.line.take();
        self.change_graph(line.and_then(|(from, to)| wiring::parted(&graph, from, to)));
    }

    /// Has it be a feedback, or a modulation where it may be one.
    fn turn_line(&mut self, is_back: bool) {
        let kind = if is_back { Kind::Feedback } else { Kind::Modulation };
        if let Some((graph, (from, End::Operator(to)))) = self.graph().zip(self.hands.line) {
            self.change_graph(wiring::turned(&graph, (from, to), kind));
        }
    }

    /// Has the patch play another graph, its operators staying where they are drawn.
    fn change_graph(&mut self, next: Option<Graph>) {
        if next.is_some() {
            self.play_graph(next, &self.operators_places());
        }
    }

    /// Has the patch play a graph of the user's, the one that it plays or another one, its operators at some places, or where
    /// the editor finds places for them where there are none; or an algorithm, where it is one and is drawn as that. Whatever
    /// belongs to operators that do not play stays.
    fn play_graph(&mut self, graph: Option<Graph>, places: &[[f64; 2]]) {
        let shown = self.shown();
        let Some((patch, parameter)) = self.part().map(|part| &part.patch).zip(algorithm_of(shown)) else {
            return;
        };
        let operators = self.count();
        let graph = graph.unwrap_or_else(|| graph_of(patch, operators));
        let Some(whole) = wiring::with_others(&graph, &patch.graph()) else {
            return;
        };
        let mut own = patch.user_graph.clone();
        let others = own.places().get(places.len()..).filter(|_| !places.is_empty());
        let every = [places, others.unwrap_or_default()].concat();
        if !(own.draw(&whole) && own.put(&every)) {
            return;
        }
        let algorithm = wiring::algorithm_of(&graph)
            .filter(|(algorithm, order)| order.is_same() && places == canvas::charted(*algorithm, operators));
        // The last of its values is the graph that the user has drawn.
        let number = algorithm.map_or(parameter.range().1, |(algorithm, _)| f64::from(algorithm.number()));
        self.view.draw(&mut self.step, shown, &own);
        self.put(parameter, number);
    }

    /// Puts an operator down that the pointer has moved: in the place of another one, which has its place, its values into
    /// another one, or where it is let go.
    fn put_down(&mut self) {
        let Some(moved) = self.hands.moved.take() else { return };
        let Moved { operator, by, keys } = moved;
        match self.places.under().and_then(|target| moved.meets(target)) {
            Some(other) if keys.alt => self.reorder(&Order::exchange(operator, other)),
            Some(other) => self.copy_values(operator, other),
            None if keys.alt || keys.control => {}
            None => {
                let [wide, high] = self.pitch;
                if wide > 0.0 && high > 0.0 {
                    let by = [0.5 * (2.0 * by[0] / wide).round(), -(by[1] / high).round()];
                    self.move_by(operator, by);
                }
            }
        }
    }

    /// Moves the operator at which the keys are to the next place on a side, and says whether they are at one and it is a key
    /// that does so: by a row, or by half a column, and past the one beside it where that is in its way.
    pub(super) fn nudge(&mut self, key: Key) -> bool {
        let (is_along, side) = match key {
            Key::Left => (true, -1.0),
            Key::Right => (true, 1.0),
            Key::Up => (false, 1.0),
            Key::Down => (false, -1.0),
            _ => return false,
        };
        let Some((Target::Operator(operator), Region::Graph)) = self.places.focus() else {
            return false;
        };
        let places = self.operators_places();
        let Some([column, row]) = places.get(operator).copied() else {
            return true;
        };
        let by = if is_along {
            let far = |[other, level]: &[f64; 2]| ((other - column) * side, (level - row).abs());
            let others = places.iter().map(far);
            let beside = others.filter(|(far, apart)| *apart < 0.5 && *far > 0.0 && *far <= 1.0);
            let far = beside.map(|(far, _)| far).reduce(f64::at_most).unwrap_or(0.0);
            [(far + 0.5) * side, 0.0]
        } else {
            [0.0, side]
        };
        self.move_by(operator, by);
        true
    }

    /// Has an operator lie so many columns and rows farther, and the others of its row go aside: nothing where they all lie
    /// where they have been.
    fn move_by(&mut self, operator: usize, [right, up]: [f64; 2]) {
        let was = self.operators_places();
        let mut places = was.clone();
        let Some([column, row]) = places.get_mut(operator) else {
            return;
        };
        (*column, *row) = (*column + right, *row + up);
        let places = settled(&places);
        if places != was {
            self.play_graph(None, &places);
        }
    }

    /// Has the operators change places in the graph by an order, each with the lines of the one whose place it has, and what
    /// those carry.
    fn reorder(&mut self, order: &Order) {
        let graph = self.graph().and_then(|graph| wiring::reordered(&graph, order));
        let was = self.operators_places();
        let mut places = was.clone();
        for (from, to) in order.moved() {
            if let Some((place, was)) = places.get_mut(to).zip(was.get(from)) {
                *place = *was;
            }
        }
        self.move_factors(order);
        self.play_graph(graph, &places);
    }

    /// Gives what each edge between the operators that play carries to the edge that an order makes of it.
    fn move_factors(&mut self, order: &Order) {
        let (operators, of) = (self.count(), |(from, to): (usize, usize)| {
            (order.of(from), order.of(to))
        });
        let Some(part) = self.part() else { return };
        let moved = part.patch.factors.others();
        let moved = moved.filter(|(edge, _)| edge.0.max(edge.1) < operators && of(*edge) != *edge);
        // Where one has been to which none comes, all is carried again.
        let mut next = BTreeMap::new();
        for (edge, factor) in moved {
            next.entry(edge).or_insert(1.0);
            next.insert(of(edge), factor);
        }
        for ((from, to), factor) in next {
            self.put_own(PartParameter::of_edge(from, to), factor);
        }
    }

    /// Gives each operator's values to the one that an order makes of it.
    fn move_values(&mut self, order: &Order) {
        self.give_values(|from| Some(order.of(from)).filter(|to| *to != from));
    }

    /// Gives an operator the values of another one.
    fn copy_values(&mut self, from: usize, to: usize) {
        self.give_values(|own| (own == from).then_some(to));
    }

    /// Gives the values of operators to those that a function makes of them, where it makes one.
    fn give_values(&mut self, of: impl Fn(usize) -> Option<usize>) {
        let operators = self.count();
        let values = |part: &Part| -> Vec<(PartParameter, f64)> {
            let every = PartParameter::all(operators).filter_map(|own| {
                let to = of(meaning::operator_of(own)?)?;
                Some((meaning::of_another(own, to)?, part.value(own)?))
            });
            every.collect()
        };
        for (own, value) in self.part().map_or_default(values) {
            self.put_own(Some(own), value);
        }
    }

    /// Has the patch play the algorithm that its graph is, each operator's values going to the one that it is there.
    fn adopt(&mut self) {
        let (operators, Some(graph)) = (self.count(), self.graph()) else {
            return;
        };
        let Some((algorithm, order)) = wiring::algorithm_of(&graph) else {
            return;
        };
        self.move_factors(&order);
        self.move_values(&order);
        self.play_graph(
            wiring::reordered(&graph, &order),
            &canvas::charted(algorithm, operators),
        );
    }

    /// Gives one of the shown part's parameters a value.
    fn put_own(&mut self, parameter: Option<PartParameter>, value: f64) {
        let part = u16::try_from(self.shown()).ok();
        if let Some((part, parameter)) = part.zip(parameter) {
            self.put(Parameter::Part(part, parameter), value);
        }
    }
}

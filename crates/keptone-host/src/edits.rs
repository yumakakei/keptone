// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user moves in an editor (docs/DESIGN.md §5), on its way from the thread that draws to
//! the audio thread, to the main one and to the host.
//!
//! Each state that the plugin is given has a desk, with a cell for each of its parameters. The
//! thread that draws alone writes there: the value that the user gives a parameter, the edit's
//! number, and where a movement begins and ends. Whoever looks there finds what has come since it
//! looked last, the audio thread at a block's start and the main one whenever it is called, and of a
//! parameter that has moved several times meanwhile where it stands now. So no edit is lost for want
//! of room, however long a host calls nobody; and one that is made on a state which another has
//! replaced reaches nobody, as that one has a desk of its own.
//!
//! What a user calls a patch goes the same way, and so does the graph that a user draws for one: the desk
//! keeps the names that have been written and the graphs that have been drawn, and has a cell for each part's
//! of either, in which its number is.

use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keptone_model::graph::UserGraph;
use keptone_model::voice::Name;

use crate::io::{Input, Message, narrowed};
use crate::made::Made;
use crate::parameters::{Extent, Parameter};
use crate::steps::Steps;

/// What a user does to a parameter in an editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
    /// Takes hold of it: what it is given until it is let go of is one movement.
    Begin(Parameter),
    /// Gives it a value.
    Value(Parameter, f64),
    /// Lets go of it.
    End(Parameter),
}

impl Edit {
    /// The parameter.
    #[must_use]
    pub const fn parameter(self) -> Parameter {
        match self {
            Self::Begin(parameter) | Self::Value(parameter, _) | Self::End(parameter) => parameter,
        }
    }
}

/// The number of a cell whose value is being written.
const WRITING: u64 = u64::MAX;

/// What a user has done to one parameter, or to the name or the graph of one part's patch.
#[derive(Debug, Default)]
struct Cell {
    /// The bits of the value that it was given last, or the number of that name or graph, and the number of
    /// the edit that gave it, 0 where none has.
    value: AtomicU64,
    number: AtomicU64,
    /// How many movements have begun, and how many had when the last one ended.
    begun: AtomicU64,
    ended: AtomicU64,
}

impl Cell {
    /// Writes a value's bits, as a sequence lock has it.
    fn write(&self, bits: u64, number: u64) {
        self.number.store(WRITING, Ordering::Relaxed);
        // Whoever reads this value reads a number after it that is not the one before.
        self.value.store(bits, Ordering::Release);
        self.number.store(number, Ordering::Release);
    }

    /// The number of the last edit and its value's bits. None while it is written: it is there with a
    /// number that comes after all that whoever reads it has heard of.
    fn read(&self) -> Option<(u64, u64)> {
        let number = self.number.load(Ordering::Acquire);
        let value = self.value.load(Ordering::Acquire);
        let after = self.number.load(Ordering::Relaxed);
        (number == after && number != WRITING).then_some((number, value))
    }
}

/// How many cells have a mark together.
const MARKED: usize = 64;

/// What a user has done to the parameters of one state, and to the names and the graphs of its parts' patches.
#[derive(Debug)]
pub(crate) struct Desk {
    extent: Extent,
    /// A cell for each parameter, and behind them one for each part's name and then one for each part's graph.
    cells: Vec<Cell>,
    /// The number of the last edit among so many cells each, and that of the last one of all.
    marks: Vec<AtomicU64>,
    latest: AtomicU64,
    /// What has been done, one step after another.
    steps: Mutex<Steps>,
    /// The names that the user has written and the graphs that the user has drawn, and those that were there
    /// before.
    names: Made<Name>,
    graphs: Made<UserGraph>,
}

impl Desk {
    /// One for the parameters that a host sees, to which nothing has been done.
    pub(crate) fn new(extent: Extent) -> Arc<Self> {
        Self::with(extent, Steps::default(), Made::default(), Made::default())
    }

    /// One with what has been done in another's place.
    fn with(extent: Extent, steps: Steps, names: Made<Name>, graphs: Made<UserGraph>) -> Arc<Self> {
        let count = Parameter::count(extent) + 2 * usize::from(extent.parts());
        let mut cells = Vec::new();
        cells.resize_with(count, Cell::default);
        let mut marks = Vec::new();
        marks.resize_with(count.div_ceil(MARKED), AtomicU64::default);
        Arc::new(Self {
            extent,
            cells,
            marks,
            latest: AtomicU64::new(0),
            steps: Mutex::new(steps),
            names,
            graphs,
        })
    }

    /// One for other parameters in the place of this one, which has the steps, the names and the graphs that this one
    /// had, and cells for all that the steps may bring back: of operators as well that do not play any more.
    pub(crate) fn resized(&self, extent: Extent) -> Arc<Self> {
        let extent = extent.with_operators(self.operators());
        let steps = core::mem::take(&mut *self.steps());
        Self::with(extent, steps, self.names.clone(), self.graphs.clone())
    }

    /// Which parameters it is for.
    pub(crate) const fn extent(&self) -> Extent {
        self.extent
    }

    /// The cell of a parameter.
    fn cell(&self, parameter: Parameter) -> Option<&Cell> {
        self.cells.get(parameter.place(self.extent)?)
    }

    /// The steps of what the user has done, which the threads that draw and the main one ask for, and the audio thread never.
    pub(crate) fn steps(&self) -> MutexGuard<'_, Steps> {
        locked(&self.steps)
    }

    /// Keeps a name, and gives its number: on the thread that draws, which alone calls it.
    pub(crate) fn keep_name(&self, name: Name) -> u64 {
        self.names.put(name)
    }

    /// Keeps a graph, as [`Desk::keep_name`] keeps a name.
    pub(crate) fn keep_graph(&self, graph: UserGraph) -> u64 {
        self.graphs.put(graph)
    }

    /// The name of a number, none where none has it.
    pub(crate) fn name(&self, number: u64) -> Option<&Name> {
        self.names.get(number)
    }

    /// The graph of a number, none where none has it.
    pub(crate) fn graph(&self, number: u64) -> Option<&UserGraph> {
        self.graphs.get(number)
    }

    /// Of how many operators there is anything that a step may bring back, a value or a graph.
    pub(crate) fn operators(&self) -> usize {
        let graphs = self.graphs.every();
        let drawn = graphs.map(|own| own.graph().operators().max(own.places().len()));
        drawn.fold(self.steps().operators(), Ord::max)
    }

    /// The places of the first cell for a part's name and of the first for a part's graph.
    fn kept(&self) -> [usize; 2] {
        let names = Parameter::count(self.extent);
        [names, names + usize::from(self.extent.parts())]
    }

    /// Has a part's patch be called by the name of a number: on the thread that draws, which alone calls it.
    pub(crate) fn call(&self, part: usize, name: u64) {
        self.write(self.kept()[0] + part, |cell, number| cell.write(name, number));
    }

    /// Has a part's patch have the graph of a number: on the thread that draws, which alone calls it.
    pub(crate) fn draw(&self, part: usize, graph: u64) {
        if part < usize::from(self.extent.parts()) {
            self.write(self.kept()[1] + part, |cell, number| cell.write(graph, number));
        }
    }

    /// Notes what the user does: on the thread that draws, which alone calls it.
    pub(crate) fn note(&self, edit: Edit) {
        let Some(place) = edit.parameter().place(self.extent) else {
            return;
        };
        self.write(place, |cell, number| match edit {
            Edit::Begin(_) => {
                cell.begun.fetch_add(1, Ordering::Release);
            }
            Edit::Value(_, value) => cell.write(value.to_bits(), number),
            Edit::End(_) => cell.ended.store(cell.begun.load(Ordering::Relaxed), Ordering::Release),
        });
    }

    /// Writes in the cell at a place by the number of a new edit.
    fn write(&self, place: usize, write: impl FnOnce(&Cell, u64)) {
        let (Some(cell), Some(mark)) = (self.cells.get(place), self.marks.get(place / MARKED)) else {
            return;
        };
        let number = self.latest.load(Ordering::Relaxed).wrapping_add(1);
        write(cell, number);
        mark.store(number, Ordering::Release);
        self.latest.store(number, Ordering::Release);
    }

    /// The number of the last edit.
    pub(crate) fn latest(&self) -> u64 {
        self.latest.load(Ordering::Acquire)
    }

    /// Calls a function with the place and the cell of each parameter to which something may have been
    /// done after the edit of a number.
    fn after(&self, number: u64, mut each: impl FnMut(usize, &Cell)) {
        for (run, mark) in self.marks.iter().enumerate() {
            if mark.load(Ordering::Acquire) > number {
                let cells = self.cells.iter().enumerate().skip(run * MARKED).take(MARKED);
                cells.for_each(|(place, cell)| each(place, cell));
            }
        }
    }

    /// Gives each parameter to which an edit has given a value, after the one of a number and up to the
    /// one of another, that value. One whose last edit comes after them is left for the next time.
    pub(crate) fn values(&self, after: u64, up_to: u64, mut each: impl FnMut(Parameter, f64)) {
        self.given(after, up_to, |place, bits| {
            if let Some(parameter) = Parameter::at(place, self.extent) {
                each(parameter, f64::from_bits(bits));
            }
        });
    }

    /// The same of the parts whose patches such an edit has given a name, by the names' numbers.
    pub(crate) fn names(&self, after: u64, up_to: u64, mut each: impl FnMut(usize, u64)) {
        let [names, graphs] = self.kept();
        self.given(after, up_to, |place, name| {
            if (names..graphs).contains(&place) {
                each(place - names, name);
            }
        });
    }

    /// The same of the parts for whose patches such an edit has drawn a graph, or any one that has come since: a graph
    /// that comes with the word to play it is written before that, so that whoever has the word has the graph.
    pub(crate) fn graphs(&self, after: u64, up_to: u64, mut each: impl FnMut(usize, u64)) {
        let [_, graphs] = self.kept();
        if after != up_to {
            self.given(after, WRITING - 1, |place, graph| {
                if let Some(part) = place.checked_sub(graphs) {
                    each(part, graph);
                }
            });
        }
    }

    /// The places of the cells in which such an edit has written, with the bits that are there.
    fn given(&self, after: u64, up_to: u64, mut each: impl FnMut(usize, u64)) {
        if after == up_to {
            return;
        }
        self.after(after, |place, cell| {
            if let Some((_, bits)) = cell.read().filter(|&(number, _)| number > after && number <= up_to) {
                each(place, bits);
            }
        });
    }

    /// The number of a parameter's last edit and its value, none where none has given it one, or while
    /// one does.
    fn last(&self, parameter: Parameter) -> Option<(u64, f64)> {
        let (number, bits) = self.cell(parameter)?.read()?;
        (number > 0).then(|| (number, f64::from_bits(bits)))
    }

    /// The value of the edit that a host's number is, where it is what the host was told of the
    /// parameter's last one.
    pub(crate) fn returned(&self, message: &Message<'_>) -> Option<f64> {
        if self.latest() == 0 {
            return None;
        }
        let (_, value) = self.last(message.given()?)?;
        is_told(message, value).then_some(value)
    }
}

/// Whether a number that a host gives a parameter is what it was told of a value, to the 32 bits
/// that some hosts keep at the least.
fn is_told(message: &Message<'_>, value: f64) -> bool {
    let near = |told: f64, given: f64| same(told, given) || same(f64::from(narrowed(told)), given);
    match *message {
        Message::Set {
            parameter,
            value: given,
        } => near(value, given) || near(parameter.shown(value), given),
        Message::Normalized {
            parameter,
            value: given,
            ..
        } => near(parameter.normalized(value), given),
        Message::Narrowed {
            parameter,
            value: given,
            ..
        } => same(f64::from(parameter.narrowed(value)), given),
        _ => false,
    }
}

/// Whether two numbers are one.
#[expect(
    clippy::float_cmp,
    reason = "a number that a host sends back is the one that it was given"
)]
fn same(one: f64, other: f64) -> bool {
    one == other
}

/// What the host was told of a parameter.
#[derive(Debug, Clone, Copy, Default)]
struct Told {
    /// The number of the edit of whose value it was told last.
    number: u64,
    /// How many movements had begun then, and whether it was told that one has and not yet that it has
    /// ended.
    begun: u64,
    held: bool,
}

/// Who tells the host what the user does.
#[derive(Debug)]
pub(crate) struct Teller {
    desk: Arc<Desk>,
    /// Which parameters the host sees, and is told of.
    seen: Extent,
    told: Vec<Told>,
    /// The number of the last edit of all as it told the host last.
    heard: u64,
}

impl Teller {
    /// One who has told a host nothing that sees these parameters.
    pub(crate) fn new(desk: &Arc<Desk>, seen: Extent) -> Self {
        Self {
            told: vec![Told::default(); desk.cells.len()],
            desk: Arc::clone(desk),
            seen,
            heard: 0,
        }
    }

    /// Tells what has been done since it told the host last, each with its edit's number: of each
    /// parameter that a movement has begun, where it has come to, and that it has ended, whatever there
    /// is of these. Of movements of one parameter that followed one another meanwhile it makes one, and
    /// of each value of a movement that has begun on the desk before this one.
    pub(crate) fn tell(&mut self, mut tell: impl FnMut(Edit, u64)) {
        let Self {
            desk,
            seen,
            told,
            heard,
        } = self;
        let latest = desk.latest();
        if latest == *heard {
            return;
        }
        desk.after(*heard, |place, cell| {
            let Some(told) = told.get_mut(place) else {
                return;
            };
            // The other way round than they are written: an end is told after all that came before it, and
            // a value after its movement's beginning.
            let ended = cell.ended.load(Ordering::Acquire);
            let given = cell.read().filter(|&(number, _)| number > told.number);
            let begun = cell.begun.load(Ordering::Acquire);
            if begun == told.begun && given.is_none() && !told.held {
                return;
            }
            let parameter = Parameter::at(place, desk.extent);
            let Some(parameter) = parameter.filter(|own| own.place(*seen).is_some()) else {
                return;
            };
            if (begun != told.begun || given.is_some()) && !told.held {
                told.held = true;
                tell(Edit::Begin(parameter), latest);
            }
            told.begun = begun;
            if let Some((number, bits)) = given {
                told.number = number;
                tell(Edit::Value(parameter, f64::from_bits(bits)), number);
            }
            if told.held && ended == begun {
                told.held = false;
                tell(Edit::End(parameter), latest);
            }
        });
        *heard = latest;
    }

    /// Ends every movement of which the host has heard no end, as another state takes this one's place.
    pub(crate) fn close(&mut self, mut tell: impl FnMut(Edit)) {
        for (place, told) in self.told.iter_mut().enumerate() {
            if core::mem::take(&mut told.held)
                && let Some(parameter) = Parameter::at(place, self.desk.extent)
            {
                tell(Edit::End(parameter));
            }
        }
    }

    /// Whether it tells what is done on this desk.
    pub(crate) fn is_of(&self, desk: &Arc<Desk>) -> bool {
        Arc::ptr_eq(&self.desk, desk)
    }

    /// Takes which parameters the host sees from now on.
    pub(crate) const fn see(&mut self, seen: Extent) {
        self.seen = seen;
    }
}

/// How many of the values that the host was told are kept, and for how many seconds.
pub(crate) const KEPT: usize = 256;
const SECONDS: f64 = 1.0;

/// A value that the host was told of an edit, on its way to the audio thread where the main one
/// told it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Echo {
    parameter: Parameter,
    value: f64,
    /// The edit's number.
    number: u64,
    /// The sample of the output after which it is kept no more.
    until: u64,
}

impl Echo {
    /// One of an edit of a number, if it has a value.
    pub(crate) const fn of(edit: Edit, number: u64) -> Option<Self> {
        match edit {
            Edit::Value(parameter, value) => Some(Self {
                parameter,
                value,
                number,
                until: 0,
            }),
            Edit::Begin(_) | Edit::End(_) => None,
        }
    }
}

/// What the audio thread knows of the edits: those that it has yet to take, and what the host was
/// told of the others, by which it knows a number again that is one of them come back.
#[derive(Debug)]
pub(crate) struct Taker {
    desk: Arc<Desk>,
    /// The number of the last edit that it has taken.
    taken: u64,
    /// Who tells the host, where that is done with the blocks.
    teller: Option<Teller>,
    /// The values that it takes with a block, and the parts whose patches have other names and other graphs, with the
    /// numbers of those.
    values: Vec<(Parameter, f64)>,
    names: Vec<(usize, u64)>,
    graphs: Vec<(usize, u64)>,
    /// What the host was told last, the oldest first.
    kept: Vec<Echo>,
    /// The places of the block's messages that are edits come back, one after another, each with what the
    /// message is to do.
    found: Vec<(usize, Option<(Parameter, f64)>)>,
    /// For how many samples a value is kept.
    samples: u64,
}

impl Taker {
    /// One who has taken the edits of a desk up to one, at a host's rate: on the main thread, which
    /// takes its memory.
    pub(crate) fn new(desk: &Arc<Desk>, taken: u64, teller: Option<Teller>, rate: f64) -> Self {
        Self {
            desk: Arc::clone(desk),
            taken,
            teller,
            values: Vec::with_capacity(desk.cells.len()),
            names: Vec::with_capacity(usize::from(desk.extent.parts())),
            graphs: Vec::with_capacity(usize::from(desk.extent.parts())),
            kept: Vec::with_capacity(KEPT),
            found: Vec::with_capacity(KEPT),
            samples: whole(rate * SECONDS),
        }
    }

    /// The number of the last edit that it has taken.
    pub(crate) const fn taken(&self) -> u64 {
        self.taken
    }

    /// Keeps what the host was told of an edit by the main thread, at a sample of the output.
    pub(crate) fn keep(&mut self, echo: Echo, now: u64) {
        if self.kept.len() == KEPT {
            self.kept.remove(0);
        }
        self.kept.push(Echo {
            until: now.saturating_add(self.samples),
            ..echo
        });
    }

    /// Takes the edits that have come, for the block that begins at a sample of the output, tells the
    /// host of them where that is done here, and finds those of the block's messages that are edits come
    /// back.
    pub(crate) fn take(&mut self, input: &dyn Input, now: u64, mut tell: impl FnMut(Edit)) {
        self.values.clear();
        self.names.clear();
        self.graphs.clear();
        self.found.clear();
        let (values, names, graphs) = (&mut self.values, &mut self.names, &mut self.graphs);
        let latest = self.desk.latest();
        if latest == 0 {
            return;
        }
        self.desk
            .values(self.taken, latest, |parameter, value| values.push((parameter, value)));
        self.desk
            .names(self.taken, latest, |part, name| names.push((part, name)));
        self.desk
            .graphs(self.taken, latest, |part, graph| graphs.push((part, graph)));
        self.taken = latest;
        if let Some(mut teller) = self.teller.take() {
            teller.tell(|edit, number| {
                tell(edit);
                if let Some(echo) = Echo::of(edit, number) {
                    self.keep(echo, now);
                }
            });
            self.teller = Some(teller);
        }
        self.kept.retain(|echo| echo.until > now);
        for place in 0..input.count() {
            if self.found.len() == KEPT {
                return;
            }
            let Some(message) = input.message(place).1 else {
                continue;
            };
            let Some(parameter) = message.given() else {
                continue;
            };
            let is_it = |echo: &Echo| echo.parameter == parameter && is_told(&message, echo.value);
            let does = if let Some(at) = self.kept.iter().position(is_it) {
                let Echo { value, number, .. } = self.kept[at];
                // Those of the parameter before it do not come back any more, and nor does it.
                let mut index = 0;
                self.kept.retain(|echo| {
                    index += 1;
                    echo.parameter != parameter || index > at + 1
                });
                let is_last = self.desk.last(parameter).is_some_and(|last| last.0 == number);
                is_last.then_some(value)
            } else if let Some(value) = self.desk.returned(&message) {
                Some(value)
            } else {
                continue;
            };
            self.found.push((place, does.map(|value| (parameter, value))));
        }
    }

    /// The block's messages with the edits before them.
    pub(crate) fn with<'a>(&'a self, input: &'a dyn Input) -> impl Input + 'a {
        Edited {
            desk: &self.desk,
            values: &self.values,
            names: &self.names,
            graphs: &self.graphs,
            found: &self.found,
            input,
        }
    }

    /// Ends every movement of which the host has heard no end, where it is told here.
    pub(crate) fn close(&mut self, tell: impl FnMut(Edit)) {
        if let Some(teller) = &mut self.teller {
            teller.close(tell);
        }
    }

    /// Gives back who tells the host.
    pub(crate) fn into_teller(self) -> Option<Teller> {
        self.teller
    }
}

/// A block's messages as a host sends them, with the edits before them, and with those that are edits
/// come back read as these.
struct Edited<'a> {
    desk: &'a Desk,
    values: &'a [(Parameter, f64)],
    names: &'a [(usize, u64)],
    graphs: &'a [(usize, u64)],
    found: &'a [(usize, Option<(Parameter, f64)>)],
    input: &'a dyn Input,
}

impl Input for Edited<'_> {
    fn count(&self) -> usize {
        (self.values.len() + self.names.len() + self.graphs.len()).saturating_add(self.input.count())
    }

    fn message(&self, place: usize) -> (u32, Option<Message<'_>>) {
        let edited = |(parameter, value)| Message::Edited { parameter, value };
        if let Some(&given) = self.values.get(place) {
            return (0, Some(edited(given)));
        }
        let place = place - self.values.len();
        if let Some(&(part, name)) = self.names.get(place) {
            return (0, Some(Message::Named { part, name }));
        }
        let place = place - self.names.len();
        if let Some(&(part, number)) = self.graphs.get(place) {
            let drawn = |graph| Message::Drawn { part, graph };
            return (0, self.desk.graph(number).map(drawn));
        }
        let place = place - self.graphs.len();
        let (sample, message) = self.input.message(place);
        match self.found.binary_search_by_key(&place, |found| found.0) {
            Ok(at) => (sample, self.found[at].1.map(edited)),
            Err(_) => (sample, message),
        }
    }
}

/// What a `Mutex` holds, for whichever of the two threads comes that ask for it.
fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A count of samples as a number of them.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the nearest count that a u64 holds"
)]
fn whole(samples: f64) -> u64 {
    samples as u64
}

#[cfg(test)]
mod tests {
    use super::{Desk, Edit, KEPT, Taker, Teller};
    use crate::io::Message;
    use crate::parameters::{Extent, Parameter};

    /// The audio thread takes no memory, so that nothing that it keeps grows beyond the room that the main one has taken
    /// for it, however many edits come and however many of the host's numbers are edits come back.
    #[test]
    fn what_is_kept_stays_within_its_room() {
        let (desk, parameter) = (Desk::new(Extent::new(1, 6)), Parameter::Gain);
        let mut taker = Taker::new(&desk, 0, Some(Teller::new(&desk, desk.extent())), 48_000.0);
        let room = |taker: &Taker| [taker.values.capacity(), taker.kept.capacity(), taker.found.capacity()];
        let before = room(&taker);
        let messages: Vec<(u32, Message<'_>)> = (0..1_000_u16)
            .map(|n| {
                let value = f64::from(n);
                (0, Message::Set { parameter, value })
            })
            .collect();
        for n in 0..1_000_u16 {
            desk.note(Edit::Value(parameter, f64::from(n)));
            taker.take(&&[][..], u64::from(n), |_| ());
        }
        assert_eq!((taker.kept.len(), room(&taker)), (KEPT, before));
        // Each of the last is one that is kept, and a block of the parameter's last value is that edit all along.
        taker.take(&&messages[1_000 - KEPT..], 1_000, |_| ());
        assert_eq!((taker.found.len(), room(&taker)), (KEPT, before));
        let last = vec![messages[999]; 2 * KEPT];
        taker.take(&&last[..], 1_000, |_| ());
        assert_eq!((taker.found.len(), room(&taker)), (KEPT, before));
    }
}

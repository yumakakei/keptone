// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What sounds, as values (docs/DESIGN.md §5): the parts, the system set-up, the memories of
//! voices and of performances, and what is kept of an instrument (§11.7), which the audio thread
//! owns while the plugin is active. What the host, its messages and the main thread change is
//! changed here, typed, and the engine's parts are compiled from it.
//!
//! No change of a value allocates. A name does not sound, and is a text, of any length: the
//! texts stay with the main thread, and here each patch has a [`Naming`], which says whose name
//! of those that it was given with it has now, or which of those that a user has written, and what
//! messages have written of it since.

use keptone_math::room;
use keptone_model::arrangement::Arrangement;
use keptone_model::graph::UserGraph;
use keptone_model::id::{Area, PartParameter};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings;
use keptone_model::state::{Performed, Place, State};
use keptone_model::system::{Block, MasterTune, ProgramSelect, System};
use keptone_model::syx::{Instrument, KeptDump, KeptPerformance, KeptSetup, PerformanceForm};
use keptone_model::voice::Name;
use keptone_sys::memory;

use crate::io::Message;
use crate::parameters::Parameter;
use crate::sysex::{Changed, Rules};

/// How many voices a dump brings to the memory at once.
pub const BANK: usize = Block::PLACES;

/// How many voices, the two blocks of the family's instruments, and how many performances, as
/// many as a dump of the DX1's or the TX802's brings, the memories have room for from the start.
pub const ROOM: usize = 64;

/// How many copies of the values there are while the plugin is active: the main thread's, the
/// audio thread's, and those of the three slots of the mailbox between the two.
const COPIES: usize = 5;

/// How many characters of a name a dump holds, and a bit for each.
const CHARACTERS: usize = 10;
const WHOLE: u16 = (1 << CHARACTERS) - 1;

/// What a patch is called, without its text: the name that another place's patch, or its own,
/// had when the values were given their names, or none of them once a dump has brought the patch
/// one; which of the names that a user has written has taken that one's place; and the characters
/// that messages have written over it, which are a whole name once they have written all ten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Naming {
    /// Whose name it was.
    from: Option<Place>,
    /// The number of the one that the user has written for it, 0 where none is.
    own: u64,
    /// The codes written over it, and the places at which one was, a bit each.
    codes: [u8; CHARACTERS],
    written: u16,
}

impl Naming {
    /// That of a place's patch as it was given.
    const fn given(place: Place) -> Self {
        Self {
            from: Some(place),
            own: 0,
            codes: [0; CHARACTERS],
            written: 0,
        }
    }

    /// That of a dump's ten codes.
    pub(crate) const fn of(codes: [u8; CHARACTERS]) -> Self {
        Self {
            from: None,
            own: 0,
            codes,
            written: WHOLE,
        }
    }

    /// Whose name it is, or was before the user has written another one, as it was given, but for the
    /// characters written since; none where it is no one's.
    #[must_use]
    pub const fn from(&self) -> Option<Place> {
        self.from
    }

    /// Writes the code of a character at a place, from 0.
    fn write(&mut self, place: usize, code: u8) {
        if let Some(written) = self.codes.get_mut(place) {
            *written = code;
            self.written |= 1 << place;
            if self.written == WHOLE {
                (self.from, self.own) = (None, 0);
            }
        }
    }

    /// The name, `given` telling those that the places had, and `written` those of the user's by their
    /// numbers.
    pub fn name<'a>(
        &self,
        given: impl FnOnce(Place) -> Option<&'a Name>,
        written: impl FnOnce(u64) -> Option<Name>,
    ) -> Name {
        let was = || self.from.and_then(given).cloned();
        let own = (self.own > 0).then(|| written(self.own)).flatten();
        let mut name = own.or_else(was).unwrap_or_default();
        for (place, &code) in self.codes.iter().enumerate() {
            if self.written >> place & 1 == 1 {
                name.set_code(place, code);
            }
        }
        name
    }
}

/// What a program change has selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selected {
    /// A voice, for this part.
    Voice(usize),
    /// A performance, for all the parts.
    Performance,
}

/// The parts, the system set-up, the memories, what is kept of an instrument, and the two
/// settings that move while notes sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    /// `output.gain` (docs/MATH.md §14).
    pub gain: f64,
    /// `tuning.a4_hz` (MATH §2.1).
    pub a4_hz: f64,
    /// The parts.
    pub parts: Vec<Part>,
    /// What each part's patch is called, and how many messages have given it since the state.
    names: Vec<Naming>,
    patches: Vec<u64>,
    /// The system set-up.
    pub system: System,
    /// The memory of voices.
    pub memory: Memory,
    /// The memory of performances.
    pub performances: Performances,
    /// The performance that the parts were given last, if they were given one; and how many they
    /// were given, and how many voices a change of one meant that the memory did not hold.
    performance: Option<Performed>,
    performed: u64,
    /// The system set-up that an instrument sent last, if one has.
    pub setup: Option<KeptSetup>,
}

impl Values {
    /// Those of a state, whose names theirs are.
    #[must_use]
    pub fn of(state: &State) -> Self {
        let number = |number| match state.settings().get(number) {
            Some(settings::Value::Number(value)) => value,
            _ => 1.0,
        };
        Self {
            gain: number(settings::OUTPUT_GAIN),
            a4_hz: number(settings::A4_HZ),
            names: (0..state.parts().len())
                .map(|part| Naming::given(Place::Part(part)))
                .collect(),
            patches: vec![0; state.parts().len()],
            parts: state.parts().to_vec(),
            system: state.system,
            memory: Memory::with_room(
                state.memory.iter().map(|stored| stored.value().clone()).collect(),
                state.system.receive_block.first_place().saturating_add(BANK),
            ),
            performances: Performances::new(state.performances.iter().map(|stored| *stored.value()).collect()),
            performance: state.performance.as_ref().map(|stored| *stored.value()),
            performed: 0,
            setup: state.setup.as_ref().map(|stored| *stored.value()),
        }
    }

    /// Has as many parts as a count, at least one: the last ones gone, or others there, off, as
    /// they start.
    pub fn resize(&mut self, count: usize) {
        self.parts.truncate(count);
        self.names.truncate(count);
        self.patches.resize(count, 0);
        while self.parts.len() < count {
            let part = self.parts.len();
            self.parts.push(Part::initial(false));
            self.names.push(Naming::given(Place::Part(part)));
        }
    }

    /// The same for the audio thread: each part has the memory for whatever patch it may be given, of so many operators
    /// or of as many as any patch here says anything of, and its copies have it as well. None where that cannot be had.
    pub(crate) fn confined(mut self, operators: usize) -> Option<Self> {
        let patches = self.parts.iter().map(|part| &part.patch).chain(self.memory.voices());
        let most = patches.map(Patch::operators).fold(operators, Ord::max);
        for part in &mut self.parts {
            room::take::<[u8; COPIES]>(Patch::bytes(most)?)?;
            part.patch = part.patch.clone().confine(most)?;
        }
        Some(self)
    }

    /// What a part's patch is called.
    #[must_use]
    pub fn name(&self, part: usize) -> Option<&Naming> {
        self.names.get(part)
    }

    /// Notes that a message has given a part another patch.
    pub(crate) fn renew(&mut self, part: usize) {
        if let Some(patch) = self.patches.get_mut(part) {
            *patch = patch.wrapping_add(1);
        }
    }

    /// How many patches messages have given each part since the state.
    #[must_use]
    pub fn patches(&self) -> &[u64] {
        &self.patches
    }

    /// The value of a parameter, none where nothing has it.
    #[must_use]
    pub fn value(&self, parameter: Parameter) -> Option<f64> {
        value([self.gain, self.a4_hz], &self.system, &self.parts, parameter)
    }

    /// Takes a value that a host gives a parameter, and says whether that changed anything
    /// ([`Parameter::taken`]).
    pub fn set(&mut self, parameter: Parameter, given: f64) -> bool {
        let value = self.value(parameter).and_then(|value| parameter.taken(value, given));
        value.is_some_and(|value| self.put(parameter, value))
    }

    /// The same of a normalized value ([`Parameter::taken_normalized`]).
    pub fn set_normalized(&mut self, parameter: Parameter, given: f64) -> bool {
        let value = self.value(parameter);
        let value = value.and_then(|value| parameter.taken_normalized(value, given));
        value.is_some_and(|value| self.put(parameter, value))
    }

    /// The same of a value of a format's that has them in 32 bits ([`Parameter::taken_narrowed`]).
    pub fn set_narrowed(&mut self, parameter: Parameter, given: f64) -> bool {
        let value = self.value(parameter);
        let value = value.and_then(|value| parameter.taken_narrowed(value, given));
        value.is_some_and(|value| self.put(parameter, value))
    }

    /// The same of a value that a user has given a parameter in the editor, which is what it is meant to
    /// be: the end of a parameter's scale as well, for one that lies beyond it.
    pub fn edit(&mut self, parameter: Parameter, given: f64) -> bool {
        self.value(parameter)
            .is_some_and(|value| parameter.is_taken(given) && value.to_bits() != given.to_bits())
            && self.put(parameter, given)
    }

    /// Takes the value that a message gives a parameter, and says whether that changed anything: as the
    /// message's format has values, and none of any other message.
    pub(crate) fn take(&mut self, message: &Message<'_>) -> bool {
        match *message {
            Message::Set { parameter, value } => self.set(parameter, value),
            Message::Edited { parameter, value } => self.edit(parameter, value),
            Message::Normalized { parameter, value, .. } => self.set_normalized(parameter, value),
            Message::Narrowed { parameter, value, .. } => self.set_narrowed(parameter, value),
            _ => false,
        }
    }

    /// Gives a parameter another value, and says whether it takes it.
    fn put(&mut self, parameter: Parameter, value: f64) -> bool {
        let numbers = [&mut self.gain, &mut self.a4_hz];
        put(numbers, &mut self.system, &mut self.parts, parameter, value)
    }

    /// The first part that is on and receives a channel, which a message for one part alone
    /// reaches (docs/DESIGN.md §11.2).
    #[must_use]
    pub fn first(&self, channel: u8) -> Option<usize> {
        self.parts.iter().position(|part| part.receives(channel))
    }

    /// A program change on a channel, for the place in a memory that it counts, from 0
    /// (docs/DESIGN.md §11.2, §11.7), and what it has selected: nothing where the memory holds
    /// nothing there, or the system set-up has program changes select nothing. Where the set-up has
    /// those of the channel select performances, one gives the parts the performance there; and any
    /// other gives the first part that is on and receives the channel the voice there.
    pub fn program(&mut self, channel: u8, place: usize) -> Option<Selected> {
        let System {
            program_change,
            program_select,
            performance_channel,
            ..
        } = self.system;
        if !program_change {
            return None;
        }
        if program_select == ProgramSelect::Performance && performance_channel.is_none_or(|own| own == channel) {
            let performance = *self.performances.held().get(place)?;
            self.perform(performance, Some(place));
            return Some(Selected::Performance);
        }
        let part = self.first(channel)?;
        let Self {
            parts, names, memory, ..
        } = self;
        memory
            .give(place, &mut parts[part], &mut names[part])
            .then_some(Selected::Voice(part))
    }

    /// What a program change on a channel for a place would select by its name, `voice` that of the
    /// voice at a place of the memory; none where it would select nothing
    /// ([`Values::program`]).
    pub fn program_name(&self, channel: u8, place: usize, voice: impl FnOnce(usize) -> Name) -> Option<String> {
        let System {
            program_change,
            program_select,
            performance_channel,
            ..
        } = self.system;
        if !program_change {
            return None;
        }
        if program_select == ProgramSelect::Performance && performance_channel.is_none_or(|own| own == channel) {
            return self.performances.held().get(place).map(KeptPerformance::name);
        }
        (place < self.memory.voices().len()).then(|| voice(place).as_str().trim_end().to_owned())
    }

    /// What says that the names of the programs may be others ([`Values::program_name`]): how many
    /// times messages have changed the memories, and what the system set-up has program changes do.
    pub(crate) const fn programs(&self) -> ([u64; 2], bool, ProgramSelect, Option<u8>) {
        let System {
            program_change,
            program_select,
            performance_channel,
            ..
        } = self.system;
        let changes = [self.memory.changes, self.performances.changes];
        (changes, program_change, program_select, performance_channel)
    }

    /// Gives the parts a performance (docs/DESIGN.md §11.7), from its place in the memory of
    /// performances where a program change selects it: each
    /// part that it has everything that a part has of its own, and the voice that it means where
    /// the memory of voices holds one there; and switches the others off. It is kept.
    pub fn perform(&mut self, performance: KeptPerformance, place: Option<usize>) {
        let Self {
            parts, names, memory, ..
        } = self;
        Arrangement::new(performance, place, self.setup).lay(parts, |part, number, place| {
            memory.give(place, part, &mut names[number]);
        });
        self.performance = Some(Performed { performance, place });
        self.performed = self.performed.wrapping_add(1);
    }

    /// The performance and the system set-up of an instrument that the parts and Keptone's own set-up
    /// are held against: those that are kept, where they are the instrument's, and otherwise its
    /// initial performance.
    #[must_use]
    pub fn arrangement(&self, instrument: Instrument) -> Arrangement {
        let kept = self.performance;
        let (performance, place) = kept
            .filter(|kept| kept.performance.form().instrument() == instrument)
            .map_or_else(
                || (KeptPerformance::initial(instrument.form()), None),
                |kept| (kept.performance, kept.place),
            );
        Arrangement::new(performance, place, self.setup)
    }

    /// Changes the performance of an instrument, or its system set-up, `of`, as `change` writes
    /// them, in what the parts and Keptone's own set-up give back at this moment
    /// (docs/DESIGN.md §11.7): they take what that says otherwise, and `changed` is given it; and
    /// the performance, or the set-up, is the one that is kept from then on. Nothing where the data
    /// have no place for the change.
    pub(crate) fn rearrange(
        &mut self,
        (instrument, of): (Instrument, Of),
        rules: Rules,
        change: impl Fn(&mut Arrangement) -> bool,
        changed: &mut dyn FnMut(Changed),
    ) {
        let arrangement = self.arrangement(instrument);
        let Some((after, difference)) = arrangement.change(&self.parts, &self.system, rules.export, change) else {
            return;
        };
        // What a difference can move, but a voice.
        let moved =
            || PartParameter::all(6).filter(|parameter| matches!(parameter.area(), Area::Part | Area::Function));
        let parts = self.parts.iter_mut().enumerate();
        for (number, part) in parts.filter(|&(number, _)| difference.reaches(number)) {
            let before = numbers(part, moved());
            let voice = difference.lay(number, part);
            if voice.is_some_and(|place| self.memory.give(place, part, &mut self.names[number])) {
                changed(Changed::Patch { part: number });
                continue;
            }
            if voice.is_some() {
                self.performed = self.performed.wrapping_add(1);
            }
            tell_numbers((number, part), moved(), &before, changed);
        }
        let tune = self.system.master_tune;
        difference.lay_system(&mut self.system);
        if self.system.master_tune != tune {
            changed(Changed::MasterTune);
        }
        match of {
            Of::Performance => {
                self.performance = Some(Performed {
                    performance: *after.performance(),
                    place: after.place(),
                });
            }
            Of::Setup => self.setup = after.setup().copied(),
        }
        changed(Changed::Kept);
    }

    /// The performance that the parts were given last, if they were given one.
    #[must_use]
    pub const fn performance(&self) -> Option<&Performed> {
        self.performance.as_ref()
    }

    /// How many performances the parts have been given, and how many times a change of one has
    /// meant a voice that the memory did not hold: whoever has seen another count reports what the
    /// parts have not.
    #[must_use]
    pub const fn performed(&self) -> u64 {
        self.performed
    }

    /// Has a part's patch be called by the name of a number that the user has written, whatever has been
    /// written over the one before.
    pub fn call(&mut self, part: usize, number: u64) {
        if let Some(name) = self.names.get_mut(part) {
            (name.own, name.codes, name.written) = (number, [0; CHARACTERS], 0);
        }
    }

    /// Has a part's patch have a graph that a user has drawn, and its operators drawn where that has them, whether the
    /// patch plays it or not; and says whether there is such a part. It allocates nothing.
    pub fn draw(&mut self, part: usize, graph: &UserGraph) -> bool {
        let own = self.parts.get_mut(part).map(|part| &mut part.patch.user_graph);
        own.map(|own| own.redraw(graph)).is_some()
    }

    /// The name that a dump brings a part's patch.
    pub(crate) fn rename(&mut self, part: usize, codes: [u8; CHARACTERS]) {
        if let Some(name) = self.names.get_mut(part) {
            *name = Naming::of(codes);
        }
    }

    /// A character that a message writes into the name of a part's patch.
    pub(crate) fn write_name(&mut self, part: usize, place: usize, code: u8) {
        if let Some(name) = self.names.get_mut(part) {
            name.write(place, code);
        }
    }

    /// Takes every value of others that were given with the same names, as far as both have the
    /// parts, and of the memory those that messages have changed. It allocates nothing.
    pub fn set_from(&mut self, other: &Self) {
        let Self {
            gain,
            a4_hz,
            parts,
            names,
            patches,
            system,
            memory,
            performances,
            performance,
            performed,
            setup,
        } = other;
        self.gain = *gain;
        self.a4_hz = *a4_hz;
        for (part, other) in self.parts.iter_mut().zip(parts) {
            part.set_from(other);
        }
        for (name, other) in self.names.iter_mut().zip(names) {
            *name = *other;
        }
        for (patch, other) in self.patches.iter_mut().zip(patches) {
            *patch = *other;
        }
        self.system = *system;
        self.memory.set_from(memory);
        self.performances.set_from(performances);
        (self.performance, self.performed, self.setup) = (*performance, *performed, *setup);
    }
}

/// The value of a parameter: of `output.gain` and `tuning.a4_hz`, of the system set-up or of a part.
/// None where nothing has it.
pub(crate) fn value([gain, a4_hz]: [f64; 2], system: &System, parts: &[Part], of: Parameter) -> Option<f64> {
    match of {
        Parameter::Gain => Some(gain),
        Parameter::A4 => Some(a4_hz),
        Parameter::MasterTune => Some(system.master_tune.cents()),
        Parameter::Part(part, parameter) => parts.get(usize::from(part))?.value(parameter),
    }
}

/// Gives one of these another value, and says whether it takes it.
pub(crate) fn put(
    [gain, a4_hz]: [&mut f64; 2],
    system: &mut System,
    parts: &mut [Part],
    of: Parameter,
    value: f64,
) -> bool {
    match of {
        Parameter::Gain => *gain = value,
        Parameter::A4 => *a4_hz = value,
        Parameter::MasterTune => match MasterTune::new(value) {
            Some(tune) => system.master_tune = tune,
            None => return false,
        },
        Parameter::Part(part, parameter) => {
            let part = parts.get_mut(usize::from(part));
            return part.is_some_and(|part| part.set_value(parameter, value));
        }
    }
    true
}

/// Which of an instrument's data a change is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of {
    /// The performance.
    Performance,
    /// The system set-up.
    Setup,
}

/// The values of some of the parameters that an instrument's messages move, which has six operators at the most: 0 for a
/// supplement's where it has none, and after the last.
pub(crate) fn numbers(part: &Part, of: impl Iterator<Item = PartParameter>) -> [f64; PartParameter::OF_SIX] {
    let mut numbers = [0.0; PartParameter::OF_SIX];
    for (number, parameter) in numbers.iter_mut().zip(of) {
        *number = part.value(parameter).unwrap_or(0.0);
    }
    numbers
}

/// Tells of each of these parameters of a part, whose number is given with it, that has another
/// value than before.
pub(crate) fn tell_numbers(
    (part, now): (usize, &Part),
    of: impl Iterator<Item = PartParameter>,
    before: &[f64; PartParameter::OF_SIX],
    changed: &mut dyn FnMut(Changed),
) {
    for (parameter, before) in of.zip(before) {
        let value = now.value(parameter).unwrap_or(0.0);
        if before.to_bits() != value.to_bits() {
            changed(Changed::Value { part, parameter, value });
        }
    }
}

/// The memory of voices, from which program changes select (docs/DESIGN.md §11.2), each a patch.
/// It has [`ROOM`] from the start, so that taking a dump for either of the family's two blocks
/// allocates nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    /// The voices that it holds, and room after them, and what each is called.
    voices: Vec<Patch>,
    names: Vec<Naming>,
    /// VOICE INIT, which a place before a dump's holds where it had no voice yet.
    initial: Patch,
    /// How many it holds.
    count: usize,
    /// How many messages have changed it, and over how many of its first patches they have laid
    /// something.
    changes: u64,
    reached: usize,
}

/// The memory that there is for the plugin: what its caller leaves it, where that says so ([`room::within`]), and else what
/// the system has.
pub(crate) fn available() -> Option<u64> {
    room::left().or_else(memory::available)
}

impl Memory {
    /// One that holds these voices.
    #[must_use]
    pub fn new(voices: Vec<Patch>) -> Self {
        Self::with_room(voices, 0)
    }

    /// One that holds these voices, and has room for so many places where there is memory for
    /// every copy of them.
    #[must_use]
    pub fn with_room(mut voices: Vec<Patch>, places: usize) -> Self {
        let count = voices.len();
        let fits = room::within(available(), || room::take::<[(Patch, Naming); COPIES]>(places)).is_some();
        voices.resize(if fits { places } else { 0 }.max(count).max(ROOM), Patch::init());
        Self {
            names: (0..voices.len())
                .map(|place| Naming::given(Place::Memory(place)))
                .collect(),
            voices,
            initial: Patch::init(),
            count,
            changes: 0,
            reached: 0,
        }
    }

    /// How many voices it has room for.
    #[must_use]
    pub const fn room(&self) -> usize {
        self.voices.len()
    }

    /// Gives a part the voice at a place, from 0, with its name, its supplement and its fractional
    /// scaling, and has the part say which it is; and says whether it holds one there.
    fn give(&self, place: usize, part: &mut Part, name: &mut Naming) -> bool {
        let voice = self.voices().get(place);
        if let Some(patch) = voice {
            part.patch.set_from(patch);
            part.program = Some(place);
            *name = self.names[place];
        }
        voice.is_some()
    }

    /// The voices that it holds.
    #[must_use]
    pub fn voices(&self) -> &[Patch] {
        &self.voices[..self.count]
    }

    /// What each of them is called.
    #[must_use]
    pub fn names(&self) -> &[Naming] {
        &self.names[..self.count]
    }

    /// How many messages have changed it.
    #[must_use]
    pub const fn changes(&self) -> u64 {
        self.changes
    }

    /// Takes what messages have laid over the patches of another that was given with the same
    /// voices and names, unless it has it already.
    fn set_from(&mut self, other: &Self) {
        if self.changes == other.changes {
            return;
        }
        let patches = self.voices.iter_mut().zip(&mut self.names);
        for ((patch, name), (other, called)) in patches.zip(other.voices.iter().zip(&other.names)).take(other.reached) {
            patch.set_from(other);
            *name = *called;
        }
        (self.count, self.changes, self.reached) = (other.count, other.changes, other.reached);
    }

    /// Lays something over so many of its patches from the first of a block on, those that it has
    /// yet to hold among them, as far as it has room, and says whether it had room for any. Where
    /// it is voices, `voices`, it then holds them, and VOICE INIT at each place before them where it
    /// held none.
    pub(crate) fn lay(
        &mut self,
        block: Block,
        count: usize,
        voices: bool,
        mut over: impl FnMut(usize, &mut Patch, &mut Naming),
    ) -> bool {
        let first = block.first_place();
        let end = first.saturating_add(count).min(self.voices.len());
        if first >= end {
            return false;
        }
        if voices {
            let before = self.voices.iter_mut().zip(&mut self.names).take(first);
            for (patch, name) in before.skip(self.count) {
                patch.set_from(&self.initial);
                *name = Naming::of(*b"INIT VOICE");
            }
        }
        let patches = self.voices.iter_mut().zip(&mut self.names);
        for (place, (patch, name)) in patches.take(end).skip(first).enumerate() {
            over(place, patch, name);
        }
        if voices {
            self.count = self.count.max(end);
        }
        self.changes = self.changes.wrapping_add(1);
        self.reached = self.reached.max(end);
        true
    }
}

/// The memory of performances, from which program changes select (docs/DESIGN.md §11.7), each as
/// its dump had it. It has [`ROOM`] from the start, as the memory of voices has.
#[derive(Debug, Clone, PartialEq)]
pub struct Performances {
    /// Those that it holds, and room after them.
    all: Vec<KeptPerformance>,
    /// How many it holds.
    count: usize,
    /// How many dumps have changed it.
    changes: u64,
}

impl Performances {
    /// One that holds these performances.
    #[must_use]
    pub fn new(mut all: Vec<KeptPerformance>) -> Self {
        let count = all.len();
        all.resize(count.max(ROOM), KeptPerformance::initial(PerformanceForm::Dx7ii));
        Self { all, count, changes: 0 }
    }

    /// The performances that it holds.
    #[must_use]
    pub fn held(&self) -> &[KeptPerformance] {
        &self.all[..self.count]
    }

    /// Takes the performances of a dump to its places from the first on, as far as it has room.
    pub(crate) fn take(&mut self, dump: &KeptDump<'_>) {
        let count = dump.count().min(self.all.len());
        for (place, held) in self.all.iter_mut().enumerate().take(count) {
            if let Some(performance) = dump.performance(place) {
                *held = performance;
            }
        }
        self.count = self.count.max(count);
        self.changes = self.changes.wrapping_add(1);
    }

    /// Takes those of another that was given with the same, unless it has them already.
    fn set_from(&mut self, other: &Self) {
        if self.changes != other.changes {
            for (held, other) in self.all.iter_mut().zip(other.held()) {
                *held = *other;
            }
            (self.count, self.changes) = (other.count, other.changes);
        }
    }
}

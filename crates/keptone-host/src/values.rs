// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What sounds, as values (docs/DESIGN.md §5): the parts, the system set-up and the memory of
//! voices, which the audio thread owns while the plugin is active. What the host, its messages
//! and the main thread change is changed here, typed, and the engine's parts are compiled from
//! it.
//!
//! No change of a value allocates. A name does not sound, and is a text, of any length: the
//! texts stay with the main thread, and here each patch has a [`Naming`], which says whose name
//! of those that it was given with it has now, and what messages have written of it since.

use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings;
use keptone_model::state::{Place, State};
use keptone_model::system::{MasterTune, System};
use keptone_model::voice::Name;

use crate::parameters::Parameter;

/// How many voices a dump brings to the memory at once, and how many it has room for from the
/// start.
pub const BANK: usize = 32;

/// How many characters of a name a dump holds, and a bit for each.
const CHARACTERS: usize = 10;
const WHOLE: u16 = (1 << CHARACTERS) - 1;

/// What a patch is called, without its text: the name that another place's patch, or its own,
/// had when the values were given their names, or none of them once a dump has brought the patch
/// one; and the characters that messages have written over it, which are a whole name once they
/// have written all ten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Naming {
    /// Whose name it was.
    from: Option<Place>,
    /// The codes written over it, and the places at which one was, a bit each.
    codes: [u8; CHARACTERS],
    written: u16,
}

impl Naming {
    /// That of a place's patch as it was given.
    const fn given(place: Place) -> Self {
        Self {
            from: Some(place),
            codes: [0; CHARACTERS],
            written: 0,
        }
    }

    /// That of a dump's ten codes.
    pub(crate) const fn of(codes: [u8; CHARACTERS]) -> Self {
        Self {
            from: None,
            codes,
            written: WHOLE,
        }
    }

    /// Whose name it is, as it was given, but for the characters written since; none where it is
    /// no one's.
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
                self.from = None;
            }
        }
    }

    /// The name, `given` telling those that the places had.
    pub fn name<'a>(&self, given: impl FnOnce(Place) -> Option<&'a Name>) -> Name {
        let mut name = self.from.and_then(given).cloned().unwrap_or_default();
        for (place, &code) in self.codes.iter().enumerate() {
            if self.written >> place & 1 == 1 {
                name.set_code(place, code);
            }
        }
        name
    }
}

/// The parts, the system set-up, the memory of voices, and the two settings that move while
/// notes sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    /// `output.gain` (docs/MATH.md §14).
    pub gain: f64,
    /// `tuning.a4_hz` (MATH §2.1).
    pub a4_hz: f64,
    /// The parts.
    pub parts: Vec<Part>,
    /// What each part's patch is called.
    names: Vec<Naming>,
    /// The system set-up.
    pub system: System,
    /// The memory of voices.
    pub memory: Memory,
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
            parts: state.parts().to_vec(),
            system: state.system,
            memory: Memory::new(state.memory.iter().map(|stored| stored.value().clone()).collect()),
        }
    }

    /// Has as many parts as a count, at least one: the last ones gone, or others there, off, as
    /// they start.
    pub fn resize(&mut self, count: usize) {
        self.parts.truncate(count);
        self.names.truncate(count);
        while self.parts.len() < count {
            let part = self.parts.len();
            self.parts.push(Part::initial(false));
            self.names.push(Naming::given(Place::Part(part)));
        }
    }

    /// What a part's patch is called.
    #[must_use]
    pub fn name(&self, part: usize) -> Option<&Naming> {
        self.names.get(part)
    }

    /// The value of a parameter, none where nothing has it.
    #[must_use]
    pub fn value(&self, parameter: Parameter) -> Option<f64> {
        match parameter {
            Parameter::Gain => Some(self.gain),
            Parameter::A4 => Some(self.a4_hz),
            Parameter::MasterTune => Some(self.system.master_tune.cents()),
            Parameter::Part(part, parameter) => self.parts.get(usize::from(part))?.value(parameter),
        }
    }

    /// Takes a value that a host gives a parameter, and says whether that changed anything
    /// ([`Parameter::taken`]).
    pub fn set(&mut self, parameter: Parameter, given: f64) -> bool {
        let Some(value) = self.value(parameter).and_then(|value| parameter.taken(value, given)) else {
            return false;
        };
        match parameter {
            Parameter::Gain => self.gain = value,
            Parameter::A4 if value > 0.0 => self.a4_hz = value,
            Parameter::A4 => return false,
            Parameter::MasterTune => match MasterTune::new(value) {
                Some(tune) => self.system.master_tune = tune,
                None => return false,
            },
            Parameter::Part(part, of) => {
                let part = self.parts.get_mut(usize::from(part));
                return part.is_some_and(|part| part.set_value(of, value));
            }
        }
        true
    }

    /// The first part that is on and receives a channel, which a message for one part alone
    /// reaches (docs/DESIGN.md §11.2).
    #[must_use]
    pub fn first(&self, channel: u8) -> Option<usize> {
        self.parts.iter().position(|part| part.receives(channel))
    }

    /// A program change on a channel: gives the first part that is on and receives the channel
    /// the voice at a place of the memory, from 0, with its name, its supplement and its
    /// fractional scaling, and has the part say so. The part, where it took one: not where the memory holds none there, or
    /// the system set-up has program changes select nothing.
    pub fn program(&mut self, channel: u8, place: usize) -> Option<usize> {
        let part = self.first(channel).filter(|_| self.system.program_change)?;
        self.parts[part].patch.set_from(self.memory.voices().get(place)?);
        self.parts[part].program = Some(place);
        self.names[part] = self.memory.names[place];
        Some(part)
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
            system,
            memory,
        } = other;
        self.gain = *gain;
        self.a4_hz = *a4_hz;
        for (part, other) in self.parts.iter_mut().zip(parts) {
            part.set_from(other);
        }
        for (name, other) in self.names.iter_mut().zip(names) {
            *name = *other;
        }
        self.system = *system;
        self.memory.set_from(memory);
    }
}

/// The memory of voices, from which program changes select (docs/DESIGN.md §11.2), each a patch.
/// It has room for the [`BANK`] that a dump brings from the start, so that taking one allocates
/// nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    /// The voices that it holds, and room after them, and what each is called.
    voices: Vec<Patch>,
    names: Vec<Naming>,
    /// How many it holds.
    count: usize,
    /// How many messages have changed it, and over how many of its first patches they have laid
    /// something.
    changes: u64,
    reached: usize,
}

impl Memory {
    /// One that holds these voices.
    #[must_use]
    pub fn new(mut voices: Vec<Patch>) -> Self {
        let count = voices.len();
        if count < BANK {
            voices.resize(BANK, Patch::init());
        }
        Self {
            names: (0..voices.len())
                .map(|place| Naming::given(Place::Memory(place)))
                .collect(),
            voices,
            count,
            changes: 0,
            reached: 0,
        }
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

    /// Counts its changes on from those of the one before it, so that whoever has that one's sees
    /// that this is another.
    pub(crate) const fn follow(&mut self, before: &Self) {
        self.changes = before.changes.wrapping_add(1);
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

    /// Lays something over so many of its first patches, those that it has yet to hold among
    /// them, as far as it has room; `voices` where it is voices, which it then holds.
    pub(crate) fn lay(&mut self, count: usize, voices: bool, mut over: impl FnMut(usize, &mut Patch, &mut Naming)) {
        let count = count.min(self.voices.len());
        let patches = self.voices.iter_mut().zip(&mut self.names);
        for (place, (patch, name)) in patches.enumerate().take(count) {
            over(place, patch, name);
        }
        if voices {
            self.count = self.count.max(count);
        }
        self.changes = self.changes.wrapping_add(1);
        self.reached = self.reached.max(count);
    }
}

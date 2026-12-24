// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host and the processor say to each other in a block, in terms that belong to no
//! format (docs/DESIGN.md §7): each format's crate gives the host's messages one at a time, as
//! they are asked for ([`Input`]), and takes what the processor says ([`Output`]).

use keptone_engine::engine::{Key, Notes, Played};

use crate::parameters::Parameter;

/// A note expression (docs/DESIGN.md §7.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expression {
    /// The pressure, from 0 to 1.
    Pressure,
    /// The brightness, from 0 to 1.
    Brightness,
    /// The vibrato, from 0 to 1.
    Vibrato,
    /// The expression, from 0 to 1.
    Expression,
    /// The per-note pitch, in semitones, or in keys under `tuning.modulation = keys`.
    Tuning,
    /// The volume, a factor of the note's output.
    Volume,
}

/// What a host sends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Message<'a> {
    /// A note's start.
    NoteOn {
        /// Its channel, by its number across MIDI 2.0's groups.
        channel: u8,
        /// Its key.
        key: Key,
        /// Its velocity, on the scale of 0 to 127.
        velocity: f64,
        /// Its identifier, where the host gives one, below 2³².
        id: Option<u32>,
    },
    /// The release of notes.
    NoteOff(Notes),
    /// The choke of notes, which stops them at once.
    Choke(Notes),
    /// An expression of notes.
    Expression {
        /// The notes.
        notes: Notes,
        /// Which.
        expression: Expression,
        /// Its value.
        value: f64,
    },
    /// A value of a parameter.
    Set {
        /// The parameter.
        parameter: Parameter,
        /// The value.
        value: f64,
    },
    /// The amount by which a parameter is modulated, in the place of any before it: for notes,
    /// or for all of what the parameter belongs to where it names none.
    Modulate {
        /// The parameter.
        parameter: Parameter,
        /// The notes.
        notes: Option<Notes>,
        /// The amount.
        amount: f64,
    },
    /// A message of MIDI 1.0's, but a system-exclusive one.
    Midi {
        /// Its group.
        group: u8,
        /// Its bytes, those after its last whatever they are.
        bytes: [u8; 3],
    },
    /// A system-exclusive message, from 0xF0 to 0xF7.
    Sysex {
        /// Its group.
        group: u8,
        /// Its bytes.
        bytes: &'a [u8],
    },
}

/// A block's messages, in the order in which they act, each with its sample.
pub trait Input {
    /// How many there are.
    fn count(&self) -> usize;

    /// The sample of the one at a place, from 0, and the message, none where it is one that
    /// Keptone passes over. A place beyond them is asked for by nobody.
    fn message(&self, place: usize) -> (u32, Option<Message<'_>>);
}

impl Input for &[(u32, Message<'_>)] {
    fn count(&self) -> usize {
        self.len()
    }

    fn message(&self, place: usize) -> (u32, Option<Message<'_>>) {
        self.get(place)
            .map_or((u32::MAX, None), |&(sample, message)| (sample, Some(message)))
    }
}

/// What the processor says to a host in a block, each with its sample, in their order.
pub trait Output {
    /// A note has ended (docs/MATH.md §13.3).
    fn ended(&mut self, sample: u32, note: &Played);

    /// A parameter has a value that something else than the host gave it, a message or a
    /// program of the memory, which the host has recorded where it records.
    fn set(&mut self, sample: u32, parameter: Parameter, value: f64);

    /// A part has another patch, many of whose parameters have other values, which the host has
    /// to ask for.
    fn renewed(&mut self, sample: u32, part: usize);

    /// A system-exclusive message that Keptone sends, from 0xF0 to 0xF7, to a group.
    fn sysex(&mut self, sample: u32, group: u8, bytes: &[u8]);
}

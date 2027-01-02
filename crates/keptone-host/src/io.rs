// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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
use keptone_model::graph::UserGraph;

use crate::edits::Edit;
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
    /// The note's own modulation wheel, from 0 to 1, whatever the settings say.
    Modulation,
    /// Its own breath controller, the same.
    Breath,
    /// The per-note pitch, in semitones, or in keys under `tuning.modulation = keys`.
    Tuning,
    /// The volume, a factor of the note's output.
    Volume,
}

/// The expressions that move one of the four controllers: those whose controller a setting
/// names, and the two that are a controller's own.
pub const MOVING: [Expression; 6] = [
    Expression::Pressure,
    Expression::Brightness,
    Expression::Vibrato,
    Expression::Expression,
    Expression::Modulation,
    Expression::Breath,
];

/// The place of an expression in [`MOVING`], none for the tuning and the volume.
pub(crate) fn moves(expression: Expression) -> Option<usize> {
    MOVING.iter().position(|&moving| moving == expression)
}

/// What a note has of its own of what a player moves while it sounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Expressed {
    /// The expressions that move a controller, in the order of [`MOVING`], each at rest at 0.
    pub moving: [f64; MOVING.len()],
    /// Its per-note pitch, in keys.
    pub keys: f64,
    /// Its volume.
    pub volume: f64,
    /// Its pitch in the place of its key's (docs/MATH.md §2.1), in octaves, log₂ of a frequency
    /// in hertz, where it has one.
    pub pitch: Option<f64>,
}

impl Expressed {
    /// What a note has that nothing has moved.
    pub const REST: Self = Self {
        moving: [0.0; MOVING.len()],
        keys: 0.0,
        volume: 1.0,
        pitch: None,
    };

    /// Its value of an expression.
    #[must_use]
    pub fn value(&self, expression: Expression) -> f64 {
        match (expression, moves(expression)) {
            (_, Some(place)) => self.moving[place],
            (Expression::Volume, None) => self.volume,
            (_, None) => self.keys,
        }
    }

    /// Sets an expression.
    pub fn express(&mut self, expression: Expression, value: f64) {
        match (expression, moves(expression)) {
            (_, Some(place)) => self.moving[place] = value,
            (Expression::Volume, None) => self.volume = value,
            (_, None) => self.keys = value,
        }
    }
}

/// What of a channel a position moves, where a format has MIDI's controllers as parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// The controller of a number below 128.
    Controller(u8),
    /// The channel's pressure.
    Pressure,
    /// The bend, whose centre lies halfway.
    Bend,
    /// What the registered controller of a number of MIDI 2.0's first bank sets, by the place of its
    /// 32 bits among them all.
    Registered(u8),
}

impl Moved {
    /// Whether it goes from one position to another by way of those between them, and not at once,
    /// as a switch, a mode and a byte of a number that several make up.
    #[must_use]
    pub const fn glides(self) -> bool {
        match self {
            Self::Controller(number) => matches!(number, 1 | 2 | 4 | 5 | 7 | 11 | 74),
            Self::Pressure | Self::Bend => true,
            Self::Registered(_) => false,
        }
    }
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
        /// By how much its pitch differs from its key's for as long as it sounds, beside what an
        /// expression of its own does, as the per-note pitch counts it.
        tuning: f64,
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
    /// A value that a user has given a parameter in the editor, which it takes as it is.
    Edited {
        /// The parameter.
        parameter: Parameter,
        /// The value.
        value: f64,
    },
    /// The name that a user has written for a part's patch in the editor, by its number among those that
    /// have been written ([`crate::values::Values::call`]).
    Named {
        /// The part, from 0.
        part: usize,
        /// The name's number, from 1.
        name: u64,
    },
    /// The graph that a user has drawn for a part's patch in the editor, or its operators moved there
    /// ([`crate::values::Values::draw`]).
    Drawn {
        /// The part, from 0.
        part: usize,
        /// The graph.
        graph: &'a UserGraph,
    },
    /// A value of the host's as a format has it whose values all lie from 0 to 1
    /// ([`Parameter::normalized`]), and which may say how a number goes there.
    Normalized {
        /// The parameter.
        parameter: Parameter,
        /// The value, normalized.
        value: f64,
        /// Over how many samples a number goes there in the host's own line, where it draws one.
        over: Option<f64>,
    },
    /// One as a format has it whose values are of 32 bits ([`Parameter::narrowed`]), which
    /// lies between two of these inside a line of the host's.
    Narrowed {
        /// The parameter.
        parameter: Parameter,
        /// The value.
        value: f64,
        /// As a normalized one's.
        over: Option<f64>,
    },
    /// A position from 0 to 1 of what a message of MIDI's moves, in binary64, where a format has
    /// such messages as changes of parameters.
    Moved {
        /// The channel.
        channel: u8,
        /// What it moves.
        moved: Moved,
        /// The position.
        position: f64,
        /// Over how many samples it goes there in the host's own line, where it draws one.
        over: Option<f64>,
    },
    /// A program change, to one below 128 of the channel's bank.
    Program {
        /// The channel.
        channel: u8,
        /// The program.
        program: u8,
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
    /// A packet of MIDI 2.0's Universal MIDI Packet format, whose words after its last are
    /// whatever they are.
    Packet([u32; 4]),
    /// A system-exclusive message, from 0xF0 to 0xF7, or, as some hosts give it, without these two.
    Sysex {
        /// Its group.
        group: u8,
        /// Its bytes.
        bytes: &'a [u8],
    },
}

impl Message<'_> {
    /// The parameter to which it is the host's word on a value, in whichever way a format has values.
    #[must_use]
    pub const fn given(&self) -> Option<Parameter> {
        match *self {
            Self::Set { parameter, .. } | Self::Normalized { parameter, .. } | Self::Narrowed { parameter, .. } => {
                Some(parameter)
            }
            _ => None,
        }
    }

    /// Over how many samples what it moves goes to its new value, where the host says it: of what
    /// goes there by way of the values between.
    #[must_use]
    pub fn over(&self) -> Option<f64> {
        match *self {
            Self::Normalized { parameter, over, .. } | Self::Narrowed { parameter, over, .. } => {
                over.filter(|_| parameter.is_number())
            }
            Self::Moved { moved, over, .. } => over.filter(|_| moved.glides()),
            _ => None,
        }
    }
}

/// A sample in 32 bits, where a host asks for that: the nearest, the largest finite one for any
/// beyond it, and 0 for one that 32 bits hold as a subnormal alone, which a host's next plugins would
/// compute with slowly.
#[must_use]
#[expect(clippy::cast_possible_truncation, reason = "the samples are rounded to 32 bits")]
#[expect(clippy::as_conversions, reason = "no other conversion rounds a binary64 to 32 bits")]
pub fn narrowed(sample: f64) -> f32 {
    let largest = f64::from(f32::MAX);
    if sample.abs() < f64::from(f32::MIN_POSITIVE) {
        0.0
    } else {
        sample.clamp(-largest, largest) as f32
    }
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

/// What the processor says to a host in a block, each with its sample, those of a kind in their
/// order: as many samples as the block has where it happens at the block's end.
pub trait Output {
    /// A note has ended (docs/MATH.md §13.3).
    fn ended(&mut self, sample: u32, note: &Played);

    /// A parameter has a value that something else than the host gave it, a message or a
    /// program of the memory, which the host has recorded where it records.
    fn set(&mut self, sample: u32, parameter: Parameter, value: f64);

    /// The user does something in the editor, which the host is told of with the blocks where the
    /// plugin has been made for that ([`crate::plugin::Telling::Blocks`]).
    fn edited(&mut self, _sample: u32, _edit: Edit) {}

    /// A part has another patch, many of whose parameters have other values, which the host has
    /// to ask for.
    fn renewed(&mut self, sample: u32, part: usize);

    /// A system-exclusive message that Keptone sends, from 0xF0 to 0xF7, to a group. Its bytes lie
    /// there until the next block begins, or the plugin is no longer active, for a host that reads
    /// them once the block is rendered.
    fn sysex(&mut self, sample: u32, group: u8, bytes: &[u8]);
}

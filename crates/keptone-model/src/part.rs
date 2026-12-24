// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A part, what Keptone plays: one patch, on the notes it takes (docs/MATH.md
//! §13.5, docs/DESIGN.md §6.4).
//!
//! A [`Part`] holds what a part has of its own: whether it is on, the channels
//! and the keys it takes, its note shift, its note limit and whether it
//! alternates, where its controllers stand, its function data and its patch.
//! Every value is typed, as a voice's are ([`crate::voice`]), and
//! [`crate::id`] numbers and names the parameters. What else a part is to
//! have, its detune, volume and pan among it, comes with the milestones that
//! write its laws (docs/DESIGN.md §16).

use std::num::NonZeroU64;

use crate::dx7ii::Index;
use crate::function::Function;
use crate::patch::Patch;

/// Which of the keys in a part's range it takes, by its step: every key, or
/// every other one (MATH §13.5) \[DX7II-MANUAL\].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyFilter {
    /// 0: every key. The default.
    #[default]
    All,
    /// 1: the odd keys.
    Odd,
    /// 2: the even keys.
    Even,
}

impl KeyFilter {
    /// The filter of a step, if the step is 0 to 2.
    #[must_use]
    pub const fn from_step(step: u8) -> Option<Self> {
        match step {
            0 => Some(Self::All),
            1 => Some(Self::Odd),
            2 => Some(Self::Even),
            _ => None,
        }
    }

    /// Its step.
    #[must_use]
    pub const fn step(self) -> u8 {
        match self {
            Self::All => 0,
            Self::Odd => 1,
            Self::Even => 2,
        }
    }
}

/// A part's note shift, in semitones, which adds to its patch's transpose (MATH
/// §13.5) \[TX802-MANUAL\]: on the TX802's scale of −24 to +24, or beyond it,
/// any finite binary64 (docs/MATH.md §0.5).
///
/// A shift may lie between the semitones, as a host's automation leaves it,
/// and beyond the scale's ends. It is never NaN, never infinite and never −0,
/// which [`NoteShift::new`] takes as 0, so that equal shifts are written alike.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct NoteShift(f64);

impl NoteShift {
    /// No shift.
    pub const NONE: Self = Self(0.0);

    /// The shift, if it is a finite number.
    #[must_use]
    pub fn new(semitones: f64) -> Option<Self> {
        // Adding +0 takes −0 to +0 and leaves every other number as it is.
        semitones.is_finite().then_some(Self(semitones + 0.0))
    }

    /// The shift, in semitones.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Where a controller stands (docs/MATH.md §7.1, §14): from 0 at rest to 1 at its
/// far end, the bend from −1 to 1 about its centre, or anywhere beyond, any finite
/// binary64 (§0.5).
///
/// It is never NaN, never infinite and never −0, which [`Position::new`] takes as
/// 0, so that equal positions are written alike.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Position(f64);

impl Position {
    /// A controller's at rest, and the bend's centre.
    pub const REST: Self = Self(0.0);

    /// A controller's far end.
    pub const FULL: Self = Self(1.0);

    /// The position, if it is a finite number.
    #[must_use]
    pub fn new(position: f64) -> Option<Self> {
        // Adding +0 takes −0 to +0 and leaves every other number as it is.
        position.is_finite().then_some(Self(position + 0.0))
    }

    /// The position.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Where a part's controllers stand: what the messages of the channel that it receives
/// move, and what a host moves as the part's own parameters (docs/DESIGN.md §7.4). The
/// function data say what the four of the DX7 do to the sound (docs/MATH.md §7.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controllers {
    /// The modulation wheel.
    pub modulation_wheel: Position,
    /// The foot controller.
    pub foot_controller: Position,
    /// The breath controller.
    pub breath_controller: Position,
    /// The aftertouch.
    pub aftertouch: Position,
    /// The bend, −1 at its lower end and 1 at its upper (docs/MATH.md §2.4).
    pub bend: Position,
    /// Whether the sustain pedal is down (§13.3).
    pub sustain: bool,
    /// Whether the portamento's foot switch is down (§7.3).
    pub portamento: bool,
    /// The channel's volume (§14), 1 its full one.
    pub volume: Position,
    /// The expression, which scales the volume (§14), 1 its full one.
    pub expression: Position,
}

impl Controllers {
    /// Every controller at rest: the pedals up, the bend at its centre, and the volume and
    /// the expression, which rest at their far ends, there.
    pub const REST: Self = Self {
        modulation_wheel: Position::REST,
        foot_controller: Position::REST,
        breath_controller: Position::REST,
        aftertouch: Position::REST,
        bend: Position::REST,
        sustain: false,
        portamento: false,
        volume: Position::FULL,
        expression: Position::FULL,
    };
}

/// A part's note limit, at most how many voices it holds (MATH §13.5): a whole
/// number from 1 that binary64 holds below 2⁶⁴, as a host gives a parameter's
/// value as a binary64 and the native state writes it as one, every integer to
/// 2⁵³ and beyond them the multiples of binary64's step there, the largest
/// 2⁶⁴ − 2048. So it is the same count wherever it goes, set, written or read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteLimit(NonZeroU64);

impl NoteLimit {
    /// The limit of a count, if it is at least 1 and binary64 holds it.
    #[must_use]
    pub fn new(count: u64) -> Option<Self> {
        let value = binary64(count);
        if value < TWO_TO_64 && whole(value) == count {
            NonZeroU64::new(count).map(Self)
        } else {
            None
        }
    }

    /// The limit of a binary64, if it is a whole number from 1 below 2⁶⁴.
    #[must_use]
    pub fn of(value: f64) -> Option<Self> {
        if value.fract() == 0.0 && (1.0..TWO_TO_64).contains(&value) {
            NonZeroU64::new(whole(value)).map(Self)
        } else {
            None
        }
    }

    /// The count.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// The count as a binary64, exactly.
    #[must_use]
    pub fn value(self) -> f64 {
        binary64(self.get())
    }
}

/// 2⁶⁴.
pub(crate) const TWO_TO_64: f64 = 18_446_744_073_709_551_616.0;

/// A count as the binary64 nearest it, ties to even.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the nearest binary64 of a count, which `NoteLimit::new` asks to be exact"
)]
pub(crate) fn binary64(count: u64) -> f64 {
    count as f64
}

/// A whole binary64 of [0, 2⁶⁴) as 64 bits, exactly.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly"
)]
pub(crate) fn whole(value: f64) -> u64 {
    value as u64
}

/// A part.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Whether it takes notes at all, as a tone generator of the TX802 that is
    /// switched on does \[TX802-MANUAL\].
    pub on: bool,
    /// Whether it receives every channel, whatever [`Part::group`] and
    /// [`Part::channel`] say.
    pub omni: bool,
    /// The group of MIDI 2.0 whose channel it receives, 0 for the first of 16;
    /// MIDI 1.0 has the first alone.
    pub group: Index<15>,
    /// The channel it receives, 0 for the first of 16.
    pub channel: Index<15>,
    /// The lowest key it takes, by MIDI's numbers of keys.
    pub lowest_key: Index<127>,
    /// The highest key it takes.
    pub highest_key: Index<127>,
    /// Which keys in its range it takes.
    pub key_filter: KeyFilter,
    /// How far it shifts the keys it takes.
    pub note_shift: NoteShift,
    /// At most how many voices it holds, if it has a limit.
    pub note_limit: Option<NoteLimit>,
    /// Whether it belongs to the alternate group of the part before it, whose
    /// parts take their channel's notes in turn (MATH §13.5) \[TX802-MANUAL\].
    pub alternate: bool,
    /// The place in the memory of voices, from 0, that a program change or a performance has
    /// selected last for its patch, if one has (docs/DESIGN.md §11.7): the patch may have been
    /// edited since, and so may the memory.
    pub program: Option<usize>,
    /// Where its controllers stand.
    pub controllers: Controllers,
    /// Its function data, whose place its patch's supplement takes where it
    /// has one and `part.function_source` says so (MATH §13.5).
    pub function: Function,
    /// Its patch.
    pub patch: Patch,
}

impl Part {
    /// A part as it starts (MATH §13.5), on or off as `on` says: it receives
    /// every channel, takes every key without a shift, a filter or a note
    /// limit, alternates with none, has its controllers at rest, and plays the
    /// DX7's VOICE INIT ([`Patch::init`]), which no program change has selected,
    /// with the function data of [`Function::initial`].
    #[must_use]
    pub fn initial(on: bool) -> Self {
        Self {
            on,
            omni: true,
            group: Index::saturating(0),
            channel: Index::saturating(0),
            lowest_key: Index::saturating(0),
            highest_key: Index::saturating(127),
            key_filter: KeyFilter::All,
            note_shift: NoteShift::NONE,
            note_limit: None,
            alternate: false,
            program: None,
            controllers: Controllers::REST,
            function: Function::initial(),
            patch: Patch::init(),
        }
    }

    /// Takes every value of another part but its voice's name, which allocates nothing.
    pub fn set_from(&mut self, other: &Self) {
        let Self {
            on,
            omni,
            group,
            channel,
            lowest_key,
            highest_key,
            key_filter,
            note_shift,
            note_limit,
            alternate,
            program,
            controllers,
            function,
            patch,
        } = other;
        self.on = *on;
        self.omni = *omni;
        self.group = *group;
        self.channel = *channel;
        self.lowest_key = *lowest_key;
        self.highest_key = *highest_key;
        self.key_filter = *key_filter;
        self.note_shift = *note_shift;
        self.note_limit = *note_limit;
        self.alternate = *alternate;
        self.program = *program;
        self.controllers = *controllers;
        self.function.clone_from(function);
        self.patch.set_from(patch);
    }

    /// The channel of its own, by its number across the groups of MIDI 2.0, sixteen in
    /// each.
    #[must_use]
    pub const fn own_channel(&self) -> u8 {
        // Either lies below 16.
        (self.group.get() << 4) | self.channel.get()
    }

    /// Whether it receives a channel's messages: it is on, and receives that channel or
    /// every channel (docs/MATH.md §13.5).
    #[must_use]
    pub const fn receives(&self, channel: u8) -> bool {
        self.on && (self.omni || self.own_channel() == channel)
    }
}

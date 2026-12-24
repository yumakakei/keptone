// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone's system set-up: what belongs to the whole of Keptone rather than to a part
//! (docs/DESIGN.md §6.4), its own, into which an instrument's reads. [`crate::id`] numbers
//! and names its parameters.

use crate::part::{TWO_TO_64, binary64, whole};

/// The master tune (docs/MATH.md §2.4), in cents: on the scale of −100 to 100 that a host
/// is shown, or beyond it, any finite binary64 (§0.5).
///
/// It is never NaN, never infinite and never −0, which [`MasterTune::new`] takes as 0, so
/// that equal tunes are written alike.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct MasterTune(f64);

impl MasterTune {
    /// Concert pitch.
    pub const NONE: Self = Self(0.0);

    /// The tune, if it is a finite number.
    #[must_use]
    pub fn new(cents: f64) -> Option<Self> {
        // Adding +0 takes −0 to +0 and leaves every other number as it is.
        cents.is_finite().then_some(Self(cents + 0.0))
    }

    /// The tune of the value that the data of the TX7, the DX7II and the TX802
    /// carry, 0 to 127 (docs/MATH.md §2.4): 1200/1024 of a cent a step, 64 at
    /// concert pitch.
    #[must_use]
    pub fn of_step(step: u8) -> Self {
        Self::of_value(f64::from(step))
    }

    /// The tune of such a value.
    pub(crate) fn of_value(value: f64) -> Self {
        Self::new(1.171_875 * (value - 64.0)).unwrap_or(Self::NONE)
    }

    /// The value that stands for the tune in these data, a step of theirs where it is a whole
    /// number from 0 to 127.
    #[must_use]
    pub fn value(self) -> f64 {
        self.0 / 1.171_875 + 64.0
    }

    /// The tune, in cents.
    #[must_use]
    pub const fn cents(self) -> f64 {
        self.0
    }
}

/// What a program change selects (docs/DESIGN.md §11.7), by its step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProgramSelect {
    /// 0: a voice of the memory of voices, for a part.
    #[default]
    Voice,
    /// 1: a performance of the memory of performances, for all the parts, where it comes on
    /// [`System::performance_channel`].
    Performance,
}

impl ProgramSelect {
    /// The choice of a step, if the step is 0 or 1.
    #[must_use]
    pub const fn from_step(step: u8) -> Option<Self> {
        match step {
            0 => Some(Self::Voice),
            1 => Some(Self::Performance),
            _ => None,
        }
    }

    /// Its step.
    #[must_use]
    pub const fn step(self) -> u8 {
        match self {
            Self::Voice => 0,
            Self::Performance => 1,
        }
    }
}

/// A block of the memory of voices, 32 places of it, as many as a dump has voices, by its number
/// from 0 (docs/DESIGN.md §11.7): any whole number that binary64 holds below 2⁶⁴, as a
/// parameter's value is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Block(u64);

impl Block {
    /// How many places a block has.
    pub const PLACES: usize = 32;

    /// The first block.
    pub const FIRST: Self = Self(0);

    /// The second, the last that the DX7II and the TX802 have.
    pub const SECOND: Self = Self(1);

    /// The block of a number, if it is a whole number of [0, 2⁶⁴).
    #[must_use]
    pub fn new(number: f64) -> Option<Self> {
        let taken = number.fract() == 0.0 && (0.0..TWO_TO_64).contains(&number);
        taken.then(|| Self(whole(number)))
    }

    /// Its number, exactly.
    #[must_use]
    pub fn number(self) -> f64 {
        binary64(self.0)
    }

    /// Its first place in the memory, from 0, or the last that a memory of any size could have,
    /// where it would lie beyond it.
    #[must_use]
    pub fn first_place(self) -> usize {
        usize::try_from(self.0)
            .unwrap_or(usize::MAX)
            .saturating_mul(Self::PLACES)
    }
}

/// The system set-up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct System {
    /// The master tune, which every part and every tuning takes.
    pub master_tune: MasterTune,
    /// Whether the memories and this set-up take no dump (docs/DESIGN.md §11.2, §11.7).
    pub memory_protect: bool,
    /// Whether a program change selects anything.
    pub program_change: bool,
    /// What a program change selects.
    pub program_select: ProgramSelect,
    /// The channel whose program changes select performances, by its number across MIDI 2.0's
    /// groups; none for every channel.
    pub performance_channel: Option<u8>,
    /// The block of the memory of voices to which a dump of 32 gives them.
    pub receive_block: Block,
    /// The block of the memory of voices with which a request for 32 is answered.
    pub transmit_block: Block,
}

impl System {
    /// The set-up that Keptone starts with: at concert pitch, its memories open to dumps, and
    /// program changes selecting voices.
    #[must_use]
    pub const fn initial() -> Self {
        Self {
            master_tune: MasterTune::NONE,
            memory_protect: false,
            program_change: true,
            program_select: ProgramSelect::Voice,
            performance_channel: None,
            receive_block: Block::FIRST,
            transmit_block: Block::FIRST,
        }
    }
}

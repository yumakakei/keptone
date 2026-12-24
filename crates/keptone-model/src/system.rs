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
        Self(1.171_875 * (f64::from(step) - 64.0))
    }

    /// The tune, in cents.
    #[must_use]
    pub const fn cents(self) -> f64 {
        self.0
    }
}

/// The system set-up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct System {
    /// The master tune, which every part and every tuning takes.
    pub master_tune: MasterTune,
    /// Whether the memory of voices takes no dump (docs/DESIGN.md §11.2).
    pub memory_protect: bool,
    /// Whether a program change selects from the memory of voices.
    pub program_change: bool,
}

impl System {
    /// The set-up that Keptone starts with: at concert pitch, its memory open to dumps and
    /// to program changes.
    #[must_use]
    pub const fn initial() -> Self {
        Self {
            master_tune: MasterTune::NONE,
            memory_protect: false,
            program_change: true,
        }
    }
}

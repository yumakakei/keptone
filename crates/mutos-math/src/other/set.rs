// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sets of instructions of a processor for which no kernel is written.

/// The sets of instructions: none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Set {
    /// None that kernels are written for: the portable forms.
    Portable,
}

impl Set {
    /// The sets that this processor has.
    pub fn available() -> impl Iterator<Item = Self> {
        std::iter::once(Self::Portable)
    }

    /// The set's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        "portable"
    }
}

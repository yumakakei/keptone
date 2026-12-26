// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sets of instructions that kernels are written for on AArch64, which every processor has.

/// The sets of instructions of AArch64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Set {
    /// None that kernels are written for: the portable forms.
    Portable,
    /// The baseline's NEON, two lanes a vector, with its fused operations.
    Neon,
}

impl Set {
    /// The sets that this processor has, as every one has the baseline, the most preferred last.
    pub fn available() -> impl Iterator<Item = Self> {
        [Self::Portable, Self::Neon].into_iter()
    }

    /// The set's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Portable => "portable",
            Self::Neon => "neon",
        }
    }
}

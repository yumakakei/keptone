// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The levels of instruction set that kernels are written for (docs/DESIGN.md §7.3), those of this crate and those of the
//! crates above it. A level is chosen once, off the audio thread, and handed to what runs; a plan is made for one level, and
//! is a function of its parameters and of the level alone.
//!
//! The forms of every level keep the same bounds of error (docs/DESIGN.md §6.1), and may take the operations of a sum in
//! orders of their own, whichever takes the least time at each.

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
#[path = "aarch64/set.rs"]
mod set;
#[cfg(not(any(all(target_arch = "aarch64", target_endian = "little"), target_arch = "x86_64")))]
#[path = "other/set.rs"]
mod set;
#[cfg(target_arch = "x86_64")]
#[path = "x86_64/set.rs"]
mod set;

pub use set::Set;

/// A level that this processor has: the portable forms in Rust alone, or the kernels for a set of instructions: `neon` on
/// AArch64; `avx2` for x86-64-v3, and `avx2-zen3` for AMD's Zen 3, whose shuffles across the halves of a vector take the
/// units of products; and for x86-64-v4 `avx512`, `avx512-intel` for Intel's processors, which take shuffles of 512 bits at
/// one port alone, `avx512-halves` for processors that run vectors of 512 bits in halves, and `avx512vl`, on vectors of 256
/// bits alone, for those on which vectors of 512 have a price. There is no value for a level that the processor does not
/// have, so that who holds one may run its kernels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Level(Set);

impl Level {
    /// The portable forms, which every processor has.
    pub const PORTABLE: Self = Self(Set::Portable);

    /// The levels that this processor has, from the portable forms to the most preferred, whose kernels take the
    /// least time on processors of its kind.
    pub fn available() -> impl Iterator<Item = Self> {
        Set::available().map(Self)
    }

    /// The level that plans take unless told otherwise, the most preferred that this processor has.
    #[must_use]
    pub fn best() -> Self {
        Self::available().last().unwrap_or(Self::PORTABLE)
    }

    /// The level of this name, where this processor has it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::available().find(|level| level.name() == name)
    }

    /// The level's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.0.name()
    }

    /// The set of instructions, which this processor has: the kernels for it may run.
    #[must_use]
    pub fn set(self) -> Set {
        self.0
    }
}

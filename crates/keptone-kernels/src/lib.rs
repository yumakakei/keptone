// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The inner loops of `keptone-math` and `keptone-engine` (docs/DESIGN.md §10).
//!
//! Each has a portable form in plain Rust, which is written for every processor alike. It
//! has a kernel in assembly for a set of instructions, AVX2, AVX-512 or NEON, wherever a
//! measurement shows that this takes less time or fewer instructions than what the compiler
//! makes of the portable form, or errs less; what it gains is recorded beside it, with the
//! processor and its clock. Either form is tested against the loop's accuracy contract at
//! every level of the processor, under Intel's Software Development Emulator where no
//! machine at hand has the level. Kernels are naked functions in a folder for each
//! architecture, declared `extern "sysv64"` on x86-64 and `extern "C"` on AArch64; no
//! intrinsics are used. Each call into assembly is one unsafe block in the module of its
//! architecture, whose comment says what was checked; the rest of the crate denies unsafe
//! code.
//!
//! Which of them run is a matter of the processor's level of instructions, [`level`], a
//! value of mutos-math's that whoever prepares an engine asks for once and hands on.
//!
//! [`operator`] has an operator at a panel's nodes, [`terms`] the power series of a loop's operators, and [`grid`] the
//! output's grid.
#![deny(unsafe_code)]

#[expect(unsafe_code, reason = "kernels in assembly and their calls")]
mod arch;
pub mod grid;
mod numbers;
pub mod operator;
pub mod terms;
mod turns;

pub use mutos_math::level::Level;

/// Eight numbers side by side. What is worked out of many values is so over eight at a time, as many as the widest vectors
/// hold, two of AVX2's or four of NEON's.
pub type Eight = [f64; 8];

/// The level of instructions whose kernels an engine runs: the one that the variable
/// `KEPTONE_ISA` of the environment names, `portable` among them, where this processor has
/// it, for a measurement or a test, and the best that it has otherwise ([`Level::best`]).
///
/// It asks the processor and the environment, which takes memory: it is for whoever
/// prepares, never for the audio thread.
#[must_use]
pub fn level() -> Level {
    chosen(std::env::var("KEPTONE_ISA").ok().as_deref())
}

/// The level of a name, where this processor has it, or else the best that it has.
fn chosen(name: Option<&str>) -> Level {
    name.and_then(Level::named).unwrap_or_else(Level::best)
}

/// Eight numbers by their places.
#[inline]
fn each(of: impl FnMut(usize) -> f64) -> Eight {
    core::array::from_fn(of)
}

#[cfg(test)]
mod tests {
    use super::{Level, chosen};

    #[test]
    fn a_level_is_had_by_its_name_or_else_the_best() {
        for level in Level::available() {
            assert_eq!(chosen(Some(level.name())), level);
        }
        assert_eq!(chosen(Some("portable")), Level::PORTABLE);
        for name in [None, Some(""), Some("a level of no processor")] {
            assert_eq!(chosen(name), Level::best(), "{name:?}");
        }
    }
}

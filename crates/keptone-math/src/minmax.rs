// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The lesser and the greater of two numbers, the same on every processor and
//! in every build (docs/MATH.md §0.2).
//!
//! Rust's `f64::min` and `f64::max` may give either of two numbers that
//! compare equal \[RUST-F64\], and where +0 and −0 meet they do not agree:
//! AArch64 gives −0 for the lesser, and x86-64 gives +0 in a release build
//! but the second of the two in a debug build (rustc 1.100.1). A zero's sign
//! shows wherever a later operation divides by it, multiplies it by a
//! negative number or adds it to a zero of the other sign, and in the bits of
//! the output, so that the portable form would not give the same bits on
//! every processor. [`MinMax`] orders −0 below +0, as IEEE 754-2019's
//! minimumNumber and maximumNumber do \[IEEE-754\], and gives what `f64::min`
//! and `f64::max` give everywhere else: the other of the two where one is a
//! NaN, and a NaN where both are. Clippy's `disallowed-methods` refuses
//! `f64::min` and `f64::max` in every crate of the workspace
//! (docs/DESIGN.md §4).

/// The lesser and the greater of two binary64 numbers, −0 below +0: IEEE
/// 754-2019's minimumNumber and maximumNumber, which Keptone takes in place
/// of Rust's `f64::min` and `f64::max` (see the module's documentation).
pub trait MinMax {
    /// The lesser of `self` and `other`, as `f64::min` but for zeros: −0
    /// where they are zeros of either sign, the other where one of them is a
    /// NaN, and a NaN where both are.
    #[must_use]
    fn at_most(self, other: f64) -> f64;

    /// The greater of `self` and `other`, as `f64::max` but for zeros: +0
    /// where they are zeros of either sign, the other where one of them is a
    /// NaN, and a NaN where both are.
    #[must_use]
    fn at_least(self, other: f64) -> f64;
}

impl MinMax for f64 {
    #[inline]
    fn at_most(self, other: f64) -> f64 {
        if self < other || other.is_nan() {
            self
        } else if other < self || self.is_nan() {
            other
        } else {
            // Equal: two zeros, of which a sign bit in either gives −0, or the
            // same number, whose bits are the same.
            f64::from_bits(self.to_bits() | other.to_bits())
        }
    }

    #[inline]
    fn at_least(self, other: f64) -> f64 {
        if self > other || other.is_nan() {
            self
        } else if other > self || self.is_nan() {
            other
        } else {
            // Equal: two zeros, of which a sign bit in both alone gives −0, or
            // the same number, whose bits are the same.
            f64::from_bits(self.to_bits() & other.to_bits())
        }
    }
}

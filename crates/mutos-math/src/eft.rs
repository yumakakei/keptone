// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt). It follows Keptone's keptone-math::eft, by
// the same author.

//! Error-free transformations: a sum or a product of two binary64 numbers as the rounded result and
//! the exact error of its rounding, which binary64 holds (Dekker's and Knuth's; Higham, *Accuracy
//! and Stability of Numerical Algorithms*, 2nd ed., §4.3). Exact sums and double-length arithmetic
//! rest on them: the plans that need more than binary64 while they are made, and the references
//! against which the tests measure the kernels.

/// a·b as (p, e) with p = fl(a·b) and p + e = a·b exactly: the fused operation rounds once, so
/// a·b − p is computed exactly. Exact unless a·b underflows or overflows.
#[inline]
#[must_use]
pub fn two_product(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    (p, a.mul_add(b, -p))
}

/// a + b as (s, e) with s = fl(a + b) and s + e = a + b exactly, given |a| ≥ |b| or a = 0
/// (Dekker's fast two-sum). Exact unless the sum overflows.
#[inline]
#[must_use]
pub fn fast_two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    (s, b - (s - a))
}

/// a + b as (s, e) with s = fl(a + b) and s + e = a + b exactly, whatever the sizes of a and b
/// (Knuth's two-sum). Exact unless the sum overflows.
#[inline]
#[must_use]
pub fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let a_part = s - b;
    let b_part = s - a_part;
    (s, (a - a_part) + (b - b_part))
}

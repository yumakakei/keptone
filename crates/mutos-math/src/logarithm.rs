// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The logarithms of signals: log₂ x, log₂(1 + x) and the level of a gain in dB.
//!
//! x = 2ᵏ·z, z from 0.6855 to 1.371 in one of 128 intervals, for each of which a table has a number c of few bits,
//! nearly the inverse of all numbers in it: r = zc − 1 is a binary64 exactly, at most 0.0053 in size, and
//! log₂ x = k − log₂ c + log₂(1 + r). k and the first part of −log₂ c make an exact sum K, and
//! log₂(1 + r) = r log₂ e + r²·q(r), q a polynomial of seven terms. K + r log₂ e is taken as a rounded sum and what that
//! leaves; the rest is small beside it. c is 1 for the interval about 1, so that a logarithm near 0 keeps its relative
//! accuracy.

#![expect(clippy::inline_always, reason = "loops over these are to run in vectors")]
#![expect(clippy::many_single_char_names, reason = "the names of the formulas above")]

use crate::dd::LOG2_E;
use crate::eft::{fast_two_sum, two_product, two_sum};
use crate::numbers::NUMBERS;
use crate::tables::{DECIBELS, DECIBELS_LO, FIRST_MANTISSA, LOG2_TAIL};
use crate::{by_pairs, fused_sum, row};

/// log₂ x: −∞ at 0, and NaN below it.
#[inline]
#[must_use]
pub fn log2(x: f64) -> f64 {
    if is_normal(x) { log2_near(x) } else { log2_far(x) }
}

/// The level of a gain in dB, 20 log₁₀ x: −∞ at 0, and NaN below it.
#[inline]
#[must_use]
pub fn gain_to_db(x: f64) -> f64 {
    if is_normal(x) {
        gain_to_db_near(x)
    } else {
        gain_to_db_far(x)
    }
}

/// log₂(1 + x), without the rounding of 1 + x: −∞ at −1, and NaN below it.
#[inline]
#[must_use]
pub fn log2p1(x: f64) -> f64 {
    if log2p1_is_near(x) {
        log2p1_near(x)
    } else {
        log2p1_far(x)
    }
}

/// Whether [`log2_near`] and [`gain_to_db_near`] take x, a positive normal number.
#[inline(always)]
pub(crate) fn is_normal(x: f64) -> bool {
    (f64::MIN_POSITIVE..f64::INFINITY).contains(&x)
}

/// Whether [`log2p1_near`] takes x, above −1 and below 2⁵².
#[inline(always)]
pub(crate) fn log2p1_is_near(x: f64) -> bool {
    x > -1.0 && x < 4_503_599_627_370_496.0
}

#[inline(always)]
pub(crate) fn log2_near(x: f64) -> f64 {
    let (hi, lo) = log2_parts(x);
    hi + lo
}

#[inline(always)]
pub(crate) fn gain_to_db_near(x: f64) -> f64 {
    decibels(log2_parts(x))
}

#[inline(always)]
pub(crate) fn log2p1_near(x: f64) -> f64 {
    let (hi, lo) = log2p1_parts(x);
    hi + lo
}

/// 20 log₁₀ 2 times a sum of two parts.
#[inline(always)]
fn decibels((hi, lo): (f64, f64)) -> f64 {
    let (p, p_lo) = two_product(hi, DECIBELS);
    p + lo.mul_add(DECIBELS, hi.mul_add(DECIBELS_LO, p_lo))
}

/// Where a positive normal number lies: its exponent k, by itself and in a binary64's place for it, and the numbers of
/// its row, c and −log₂ c in two parts.
struct Place {
    k: f64,
    exponent: u64,
    c: f64,
    log: f64,
    log_lo: f64,
}

#[inline(always)]
fn place(x: f64) -> Place {
    let from = x.to_bits().wrapping_sub(FIRST_MANTISSA);
    let [log, log_lo, c, _] = NUMBERS.logarithms[row(from >> 45)];
    // The upper 12 bits, k with its sign, turned into a number of units of 2⁵² + 2¹¹, where a unit is 1.
    let k = f64::from_bits((from >> 52) ^ 0x4330_0000_0000_0800) - 4_503_599_627_372_544.0;
    Place {
        k,
        exponent: from & 0xFFF0_0000_0000_0000,
        c: f64::from_bits(c),
        log: f64::from_bits(log),
        log_lo: f64::from_bits(log_lo),
    }
}

/// log₂ x for a positive normal number: the rounded sum of the two largest terms, and the rest, up to some 2⁻⁸ of it.
#[inline(always)]
fn log2_parts(x: f64) -> (f64, f64) {
    let at = place(x);
    let z = f64::from_bits(x.to_bits().wrapping_sub(at.exponent));
    let r = z.mul_add(at.c, -1.0);
    let (hi, lo) = fused_sum(at.k + at.log, r, LOG2_E.hi);
    let rest = r.mul_add(LOG2_E.lo, lo + at.log_lo);
    let r2 = r * r;
    (hi, r2.mul_add(by_pairs(&LOG2_TAIL, r, r2), rest))
}

/// log₂(1 + x) for x above −1, in the same parts. 1 + x is taken as its rounded sum s and what that leaves, e, which come
/// exactly up to x = 2⁵³, as 1 is a multiple of the last place of s; and with C = c·2⁻ᵏ by the k and c of s,
/// r = (Cs − 1) + Ce, whose first part is exact.
#[inline(always)]
fn log2p1_parts(x: f64) -> (f64, f64) {
    let (s, e) = fast_two_sum(1.0, x);
    let at = place(s);
    let c = f64::from_bits(at.c.to_bits().wrapping_sub(at.exponent));
    let (r, r_lo) = fused_sum(s.mul_add(c, -1.0), c, e);
    let (hi, lo) = fused_sum(at.k + at.log, r, LOG2_E.hi);
    let rest = r.mul_add(LOG2_E.lo, r_lo.mul_add(LOG2_E.hi, lo + at.log_lo));
    let r2 = r * r;
    (hi, r2.mul_add(by_pairs(&LOG2_TAIL, r, r2), rest))
}

/// log₂ x for x no positive normal number, as two parts, the second 0 where the first is not finite.
fn log2_beyond(x: f64) -> (f64, f64) {
    /// 2⁶⁴, by which a subnormal number becomes a normal one.
    const LIFT: f64 = 18_446_744_073_709_551_616.0;
    if x == 0.0 {
        (f64::NEG_INFINITY, 0.0)
    } else if x < 0.0 {
        (f64::NAN, 0.0)
    } else if x < f64::INFINITY {
        let (hi, lo) = log2_parts(x * LIFT);
        let (hi, rest) = two_sum(hi, -64.0);
        (hi, lo + rest)
    } else {
        (x, 0.0)
    }
}

#[cold]
fn log2_far(x: f64) -> f64 {
    let (hi, lo) = log2_beyond(x);
    hi + lo
}

#[cold]
fn gain_to_db_far(x: f64) -> f64 {
    let (hi, lo) = log2_beyond(x);
    if hi.is_finite() { decibels((hi, lo)) } else { hi }
}

/// log₂(1 + x) for x from 2⁵² on, −1 and below, and NaN.
#[cold]
fn log2p1_far(x: f64) -> f64 {
    if x <= -1.0 {
        if x < -1.0 { f64::NAN } else { f64::NEG_INFINITY }
    } else if x < f64::INFINITY {
        // log₂(s + e) = log₂ s + (e/s) log₂ e, e at most u of s.
        let (s, e) = fast_two_sum(x, 1.0);
        let (hi, lo) = log2_parts(s);
        hi + (lo + e / s * LOG2_E.hi)
    } else {
        x
    }
}

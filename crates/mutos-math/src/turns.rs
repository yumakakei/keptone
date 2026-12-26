// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The trigonometric functions of signals, of a phase in turns: sin 2πx, cos 2πx, both at once, and tan πx.
//!
//! x less its nearest whole number is exact, and so is what it leaves beside i/128, t, at most 1/256. A table
//! has S = sin(2πi/128) and D = 2π cos(2πi/128), each as a double-double, and
//!
//! sin 2π(i/128 + t) = S + D·t + (S·(cos 2πt − 1) + D·t·(sin 2πt/(2πt) − 1)).
//!
//! S + D·t is taken as a rounded sum and what that leaves; the rest, with polynomials of three terms in t², is at most
//! 0.0003 in size, and less beside it where the sum is small. The cosine is the sine a quarter of a turn on, and the
//! tangent their quotient.

#![expect(clippy::inline_always, reason = "loops over these are to run in vectors")]

use crate::eft::fast_two_sum;
use crate::numbers::NUMBERS;
use crate::tables::{COSINE_TAIL, SINE_TAIL};
use crate::{SHIFT_TURNS, fused_sum, horner, quotient, row};

/// sin 2πx, x in turns; NaN where x is not finite.
#[inline]
#[must_use]
pub fn sin2pi(x: f64) -> f64 {
    sin2pi_near(near(x))
}

/// cos 2πx, x in turns; NaN where x is not finite.
#[inline]
#[must_use]
pub fn cos2pi(x: f64) -> f64 {
    cos2pi_near(near(x))
}

/// (sin 2πx, cos 2πx), x in turns; NaN where x is not finite.
#[inline]
#[must_use]
pub fn sin_cos_2pi(x: f64) -> (f64, f64) {
    sin_cos_2pi_near(near(x))
}

/// tan πx, whose period is 1; at its poles n + 1/2, +∞ for an even n and −∞ for an odd one, as C23's `tanpi`; NaN where x
/// is not finite.
#[inline]
#[must_use]
pub fn tanpi(x: f64) -> f64 {
    let [numerator, denominator] = tangent_parts(near(x));
    tangent(numerator, denominator)
}

/// x less the nearest whole number, exactly: from −1/2 to 1/2, and NaN where x is not finite.
#[inline(always)]
pub(crate) fn within_a_turn(x: f64) -> f64 {
    x - x.round_ties_even()
}

/// x where [`split`] takes it, up to 2⁴⁰ turns, and else x less the nearest whole number: one number by itself takes less
/// time without that step, and many beside one another more with a choice.
#[inline(always)]
fn near(x: f64) -> f64 {
    if x.abs() < 1_099_511_627_776.0 { x } else { far(x) }
}

/// [`within_a_turn`] in a branch of its own.
#[cold]
fn far(x: f64) -> f64 {
    within_a_turn(x)
}

/// x = n/128 + t, both exactly: the row of n, counted from half a turn before 0 on, in the lowest bits of the first
/// number, and t, at most 1/256 in size.
#[inline(always)]
fn split(x: f64) -> (u64, f64) {
    let z = x + SHIFT_TURNS;
    (z.to_bits(), x - (z - SHIFT_TURNS))
}

/// The sine at a row and t beside it: the rounded sum of the two largest terms, and the rest, up to some 2⁻¹⁰ of it.
#[inline(always)]
fn sine(row: &[u64; 4], t: f64) -> (f64, f64) {
    let [s, s_lo, d, d_lo] = row.map(f64::from_bits);
    let t2 = t * t;
    let (hi, lo) = fused_sum(s, d, t);
    // −D·t, but for what the sum's rounding leaves.
    let turned = s - hi;
    let second = turned.mul_add(-horner(&SINE_TAIL, t2), s * horner(&COSINE_TAIL, t2));
    (hi, lo + second.mul_add(t2, d_lo.mul_add(t, s_lo)))
}

#[inline(always)]
pub(crate) fn sin2pi_near(x: f64) -> f64 {
    let (n, t) = split(x);
    let (hi, lo) = sine(&NUMBERS.turns[row(n)], t);
    hi + lo
}

#[inline(always)]
pub(crate) fn cos2pi_near(x: f64) -> f64 {
    let (n, t) = split(x);
    let (hi, lo) = sine(&NUMBERS.turns[row(n) + 32], t);
    hi + lo
}

#[inline(always)]
pub(crate) fn sin_cos_2pi_near(x: f64) -> (f64, f64) {
    let (n, t) = split(x);
    let (sine_hi, sine_lo) = sine(&NUMBERS.turns[row(n)], t);
    let (cosine_hi, cosine_lo) = sine(&NUMBERS.turns[row(n) + 32], t);
    (sine_hi + sine_lo, cosine_hi + cosine_lo)
}

/// The sine and the cosine of x/2 turns, whose quotient tan πx is, for x up to 2⁴⁰ in size, each in two parts.
#[inline(always)]
pub(crate) fn tangent_parts(x: f64) -> [(f64, f64); 2] {
    let (n, t) = split(0.5 * x);
    [sine(&NUMBERS.turns[row(n)], t), sine(&NUMBERS.turns[row(n) + 32], t)]
}

/// The quotient of [`tangent_parts`].
#[inline(always)]
pub(crate) fn tangent(numerator: (f64, f64), (hi, lo): (f64, f64)) -> f64 {
    // The quotient leaves out the products of its rest and the divisor's second part, which has to be small.
    let denominator = fast_two_sum(hi, lo);
    let (hi, lo) = quotient(numerator, denominator);
    let sum = hi + lo;
    // At a pole, ∞ of the numerator's sign, whose rest is no number.
    if denominator.0 == 0.0 { hi } else { sum }
}

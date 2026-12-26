// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The exponentials of signals: 2ˣ, 2ˣ − 1, eˣ and the gain of a level in dB.
//!
//! In steps of which 128 make a factor of 2, x is n of them, n the nearest whole number, and r, what is left, at most
//! half a step: bˣ = 2^(n/128)·bʳ. The table of powers has 2^(i/128) for i = n mod 128 as s(1 + t), s the nearest
//! binary64, whose exponent takes the rest of n; and bʳ − 1 = r ln b + r²·q(r), q a polynomial of four terms. So bˣ is
//! s + s·p with p = r ln b + r²q + t at most 0.0028 in size: only the last sum, one fused operation, rounds at the size
//! of the result, and what p errs by is 0.0028 times as much. t·(bʳ − 1) is left out, at most 0.0014 units in the last
//! place of the result, but by 2ˣ − 1.

#![expect(clippy::inline_always, reason = "loops over these are to run in vectors")]
#![expect(clippy::many_single_char_names, reason = "the names of the formulas above")]

use crate::dd::{DoubleDouble, LN_2};
use crate::eft::{fast_two_sum, two_product, two_sum};
use crate::elementary::rounded;
use crate::numbers::NUMBERS;
use crate::tables::{
    EXP_PER, EXP_STEP, EXP_STEP_LO, EXP_TAIL, EXP2_TAIL, EXP2M1_TAIL, GAIN_PER, GAIN_RATE, GAIN_STEP, GAIN_STEP_LO,
    GAIN_TAIL,
};
use crate::{SHIFT, SHIFT_STEPS, by_pairs, fused_sum, row};

/// 2ˣ: +∞ from 1024 up, and rounded to a multiple of 2⁻¹⁰⁷⁴ below −1022.
#[inline]
#[must_use]
pub fn exp2(x: f64) -> f64 {
    if exp2_is_near(x) {
        exp2_near(x)
    } else {
        far(x, 1.0, exp2_split)
    }
}

/// eˣ: +∞ from ln 2¹⁰²⁴ ≈ 709.78 up, and rounded to a multiple of 2⁻¹⁰⁷⁴ below ln 2⁻¹⁰²² ≈ −708.40.
#[inline]
#[must_use]
pub fn exp(x: f64) -> f64 {
    if exp_is_near(x) {
        exp_near(x)
    } else {
        far(x, core::f64::consts::LOG2_E, exp_split)
    }
}

/// The gain of a level in dB, 10^(x/20): +∞ from 20 log₁₀ 2¹⁰²⁴ ≈ 6165.1 dB up, and rounded to a multiple of 2⁻¹⁰⁷⁴
/// below about −6153.1 dB.
#[inline]
#[must_use]
pub fn db_to_gain(x: f64) -> f64 {
    if db_to_gain_is_near(x) {
        db_to_gain_near(x)
    } else {
        far(x, core::f64::consts::LOG2_10 / 20.0, db_to_gain_split)
    }
}

/// 2ˣ − 1, without the cancellation of 2ˣ and 1 near x = 0: +∞ from 1024 up.
#[inline]
#[must_use]
pub fn exp2m1(x: f64) -> f64 {
    if exp2m1_is_near(x) {
        exp2m1_near(x)
    } else {
        exp2m1_far(x)
    }
}

/// Whether [`exp2_near`] takes x, whose result is then a normal number.
#[inline(always)]
pub(crate) fn exp2_is_near(x: f64) -> bool {
    x.abs() < 1022.0
}

/// Whether [`exp_near`] takes x, whose result is then a normal number.
#[inline(always)]
pub(crate) fn exp_is_near(x: f64) -> bool {
    x.abs() < 708.0
}

/// Whether [`db_to_gain_near`] takes x, whose result is then a normal number.
#[inline(always)]
pub(crate) fn db_to_gain_is_near(x: f64) -> bool {
    x.abs() < 6150.0
}

/// Whether [`exp2m1_near`] takes x: 2ˣ less 1 is exact where it is no smaller than 1.
#[inline(always)]
pub(crate) fn exp2m1_is_near(x: f64) -> bool {
    x < 52.0
}

#[inline(always)]
pub(crate) fn exp2_near(x: f64) -> f64 {
    grown(exp2_split(x))
}

#[inline(always)]
pub(crate) fn exp_near(x: f64) -> f64 {
    grown(exp_split(x))
}

#[inline(always)]
pub(crate) fn db_to_gain_near(x: f64) -> f64 {
    grown(db_to_gain_split(x))
}

/// bˣ as 2^(n/128)·(1 + p), n in the lowest bits of the first number.
type Split = (u64, f64);

/// The sum of a [`Split`], where it is a normal number.
#[inline(always)]
fn grown((n, p): Split) -> f64 {
    let s = power(n);
    p.mul_add(s, s)
}

/// 2^(n/128) for n in the lowest bits of a number, rounded.
#[inline(always)]
fn power(n: u64) -> f64 {
    f64::from_bits(NUMBERS.powers[row(n)][0].wrapping_add(n << 45))
}

/// How much more than [`power`] the exact power is, relatively.
#[inline(always)]
fn power_rest(n: u64) -> f64 {
    f64::from_bits(NUMBERS.powers[row(n)][1])
}

/// x = n/128 + r, both exactly.
#[inline(always)]
fn exp2_split(x: f64) -> Split {
    let z = x + SHIFT_STEPS;
    let r = x - (z - SHIFT_STEPS);
    let n = z.to_bits();
    let r2 = r * r;
    let rest = r2.mul_add(by_pairs(&EXP2_TAIL, r, r2), power_rest(n));
    (n, r.mul_add(LN_2.hi, rest))
}

/// x = n·ln 2/128 + r, r rounded once: the first product and x differ by a binary64 exactly, and what the step's second
/// part takes of it is small.
#[inline(always)]
fn exp_split(x: f64) -> Split {
    let z = x.mul_add(EXP_PER, SHIFT);
    let steps = z - SHIFT;
    let r = steps.mul_add(-EXP_STEP_LO, steps.mul_add(-EXP_STEP, x));
    let n = z.to_bits();
    let r2 = r * r;
    (n, r + r2.mul_add(by_pairs(&EXP_TAIL, r, r2), power_rest(n)))
}

/// The same for steps of 20 log₁₀ 2/128 dB.
#[inline(always)]
fn db_to_gain_split(x: f64) -> Split {
    let z = x.mul_add(GAIN_PER, SHIFT);
    let steps = z - SHIFT;
    let r = steps.mul_add(-GAIN_STEP_LO, steps.mul_add(-GAIN_STEP, x));
    let n = z.to_bits();
    let r2 = r * r;
    let rest = r2.mul_add(by_pairs(&GAIN_TAIL, r, r2), power_rest(n));
    (n, r.mul_add(GAIN_RATE, rest))
}

/// bˣ where it is no normal number, or close to the ends of these; x is `octaves` times as many octaves.
#[cold]
fn far(x: f64, octaves: f64, split: impl Fn(f64) -> Split) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x * octaves > 1030.0 {
        return f64::INFINITY;
    }
    if x * octaves < -1080.0 {
        return 0.0;
    }
    let (n, p) = split(x);
    let s = power(n & 127);
    let (hi, lo) = fused_sum(s, p, s);
    // The 52 bits of the sum by which n was rounded are 2⁵¹ + n.
    let steps = i64::try_from(n & ((1 << 52) - 1)).expect("a number of 52 bits") - (1 << 51);
    let octave = i32::try_from(steps >> 7).expect("an exponent within the limits above");
    rounded(DoubleDouble { hi, lo }, octave)
}

/// 2ˣ − 1 from x = n/128 + r: s(1 + p + q) − 1 with p = r ln 2 rounded, and q what that leaves, the terms of r² and
/// beyond, and what s leaves of its power. s − 1 and s·p are summed exactly, up to the last sum of all.
#[inline(always)]
pub(crate) fn exp2m1_near(x: f64) -> f64 {
    // From −54 down, 2ˣ − 1 rounds to −1.
    let x = if x < -60.0 { -60.0 } else { x };
    // Where s is 1 or more the difference is exact, and where it is less, 1 is the larger.
    exp2m1_by(x, |s| fast_two_sum(-1.0, s))
}

#[inline(always)]
fn exp2m1_by(x: f64, less_one: impl Fn(f64) -> (f64, f64)) -> f64 {
    let z = x + SHIFT_STEPS;
    let r = x - (z - SHIFT_STEPS);
    let n = z.to_bits();
    let (s, t) = (power(n), power_rest(n));
    let (p, p_lo) = two_product(r, LN_2.hi);
    let p_lo = t.mul_add(p, r.mul_add(LN_2.lo, p_lo));
    let r2 = r * r;
    let q = r2.mul_add(by_pairs(&EXP2M1_TAIL, r, r2), p_lo + t);
    let (a, a_lo) = less_one(s);
    let (hi, lo) = fused_sum(a, s, p);
    hi + s.mul_add(q, lo + a_lo)
}

/// 2ˣ − 1 from x = 52 on, and NaN.
#[cold]
fn exp2m1_far(x: f64) -> f64 {
    if x < 1024.0 {
        // Twice 2ˣ⁻¹ − 1/2, as the s of x itself may be 2¹⁰²⁴, which is beyond the format. x − 1 is exact.
        2.0 * exp2m1_by(x - 1.0, |s| two_sum(s, -0.5))
    } else if x.is_nan() {
        x
    } else {
        f64::INFINITY
    }
}

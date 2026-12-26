// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Elementary functions for plans, in double-double: 2ˣ, 2ˣ − 1, log₂ x, log₂(1 + x), and the
//! cosine and the sine of a number of turns, as functions of binary64 rounded once from a
//! double-double, and as functions of double-doubles that the designs of filters chain.
//!
//! libm takes no part: its results differ among systems and its accuracy is not specified, and a
//! plan is a function of its parameters alone (docs/ALGORITHMS.md §1).
//! Each double-double result is within a few tens of u² of its exact value relatively,
//! u = 2⁻⁵³, as each function's documentation derives from the bounds of [`crate::dd`], so that
//! rounded once to binary64 it is the nearest binary64 but where the exact value lies that close to
//! the midpoint between two, and errs by at most μ = u(1 + 2⁻⁴⁰) of itself, or by 2⁻¹⁰⁷⁴ where it
//! falls below binary64's normal numbers. Every zero that they give is +0.

use crate::dd::{DoubleDouble, LN_2, LOG2_E, QUARTER_PI};
use crate::eft::two_sum;

/// The terms of the Taylor series of eᵗ that `exp_series` and `expm1_tail` take, to t²³/23!:
/// for |t| ≤ 0.3466 = ln 2/2 the rest lies below 2⁻¹¹³ of the sum.
const EXP_TERMS: u32 = 23;

/// The terms of the series Σ zʲ/(2j + 1) that `log2_split` takes, j from 0 to 21: for
/// z ≤ 0.0295 the rest lies below 2⁻¹¹² of the sum.
const ATANH_TERMS: u32 = 21;

/// 2⁻⁹⁰⁰, below which an argument takes the first term of its function's series alone, the next
/// lying below 2⁻⁸⁹⁹ of it.
const TINY: f64 = f64::from_bits(123 << 52);

/// 2⁶⁰⁰, by which an argument below [`TINY`] is scaled, so that its products stay normal.
const LIFT: f64 = f64::from_bits(1623 << 52);

/// The binary64 nearest √2, above it: the mantissas that `log2_split` takes lie within
/// [1/√2, √2] but for what a double-double's second part adds.
const SQRT_2: f64 = core::f64::consts::SQRT_2;

/// 2ˣ rounded once: +∞ from 1024 up, +0 at −1075 and below. A double-double of 2ᶠ,
/// f = x − round(x) in [−1/2, 1/2], within 15.1u² of itself (`exp_series` at t = f·ln 2, whose
/// error of 2.07u² moves the result by at most 0.73u²), scaled by 2^round(x) and rounded once by
/// `rounded`.
#[must_use]
pub fn exp2(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x >= 1024.0 {
        return f64::INFINITY;
    }
    if x <= -1076.0 {
        return 0.0;
    }
    let k = x.round_ties_even();
    rounded(exp_series(LN_2.mul_f64(x - k)), whole(k))
}

/// 2ˣ − 1 rounded once, without the cancellation of 2ˣ and 1 near x = 0: +∞ from 1024 up and −1 at
/// −54 and below, where it rounds to −1. Below 2⁻⁹⁰⁰ in size it is x·ln 2 rounded once; up to 1/2
/// it is t times `expm1_tail` of t = x·ln 2, within 22u² of itself; beyond, `exp_series`'s 2ˣ
/// less 1, within 60u², the subtraction raising 2ˣ's error by at most 2ˣ/|2ˣ − 1| ≤ 3.42.
#[must_use]
pub fn exp2m1(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x >= 1024.0 {
        return f64::INFINITY;
    }
    if x <= -54.0 {
        return -1.0;
    }
    if x.abs() < TINY {
        return rounded(LN_2.mul_f64(x * LIFT), -600) + 0.0;
    }
    if x.abs() <= 0.5 {
        let t = LN_2.mul_f64(x);
        return (t * expm1_tail(t)).to_f64() + 0.0;
    }
    let k = x.round_ties_even();
    let value = exp_series(LN_2.mul_f64(x - k));
    let k = whole(k);
    if k > 1000 {
        return rounded(value, k);
    }
    (value.scaled(k) - DoubleDouble::from_f64(1.0)).to_f64() + 0.0
}

/// log₂ x rounded once: NaN below 0, −∞ at ±0 and +∞ at +∞. A subnormal x is scaled by 2⁶⁴ first.
/// `log2_split`'s e + log₂ m, within 39u² of itself.
#[must_use]
pub fn log2(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x == f64::INFINITY {
        return x;
    }
    let (exponent, fraction) = if x < f64::MIN_POSITIVE {
        let (exponent, fraction) = log2_split(DoubleDouble::from_f64(x * 18_446_744_073_709_551_616.0));
        (exponent - 64, fraction)
    } else {
        log2_split(DoubleDouble::from_f64(x))
    };
    (DoubleDouble::from_f64(f64::from(exponent)) + fraction).to_f64() + 0.0
}

/// log₂(1 + x) rounded once, without the rounding of 1 + x: NaN below −1, −∞ at −1 and +∞ at +∞.
/// Below 2⁻⁹⁰⁰ in size it is x·log₂ e rounded once; elsewhere 1 + x is held exactly as a
/// double-double, whose `log2_split` keeps x itself where 1 + x lies near 1.
#[must_use]
pub fn log2p1(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x <= -1.0 {
        return if x < -1.0 { f64::NAN } else { f64::NEG_INFINITY };
    }
    if x == f64::INFINITY {
        return x;
    }
    if x.abs() < TINY {
        return rounded(LOG2_E.mul_f64(x * LIFT), -600) + 0.0;
    }
    let (hi, lo) = two_sum(1.0, x);
    let (exponent, fraction) = log2_split(DoubleDouble { hi, lo });
    (DoubleDouble::from_f64(f64::from(exponent)) + fraction).to_f64() + 0.0
}

/// sin 2πx rounded once; NaN where x is not finite.
#[must_use]
pub fn sin2pi(x: f64) -> f64 {
    cos_sin_2pi(x).1
}

/// cos 2πx rounded once; NaN where x is not finite.
#[must_use]
pub fn cos2pi(x: f64) -> f64 {
    cos_sin_2pi(x).0
}

/// (cos 2πx, sin 2πx), each rounded once; NaN where x is not finite. x is reduced exactly: r = x −
/// round(x) in [−1/2, 1/2], its quarter q = round(4r), and s = r − q/4 in [−1/8, 1/8], which
/// Sterbenz's lemma makes exact. θ = (π/4)·8s comes within 2.1u² of itself, so that the series'
/// cosine and sine of θ are within 68u² and 48u² of those of 2πs; the quarter's symmetries take
/// them to 2πx's. Below 2⁻⁹⁰⁰, s takes 2πs and 1 for its sine and cosine.
#[must_use]
pub fn cos_sin_2pi(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let r = x - x.round_ties_even();
    let quarter = (4.0 * r).round_ties_even();
    let s = r - 0.25 * quarter;
    let (cosine, sine) = if s.abs() < TINY {
        (1.0, rounded(QUARTER_PI.mul_f64(8.0 * s * LIFT), -600))
    } else {
        let (cosine, sine) = cos_sin_series(QUARTER_PI.mul_f64(8.0 * s));
        (cosine.to_f64(), sine.to_f64())
    };
    let (cosine, sine) = place(whole(quarter), cosine, sine);
    (cosine + 0.0, sine + 0.0)
}

/// 2ˣ for a double-double x, within 17u² of itself where it lies from 2⁻⁹⁶⁹ to below 2¹⁰²⁴, both
/// of its parts normal numbers; 0 below 2⁻¹¹⁰⁰ and +∞ from 2¹¹⁰⁰ up. f = x − round(x), exact,
/// times ln 2 within 5.1u², and `exp_series`, within 14.3u² for |t| ≤ 0.3466.
#[must_use]
pub fn exp2_dd(x: DoubleDouble) -> DoubleDouble {
    if x.hi < -1100.0 {
        return DoubleDouble::from_f64(0.0);
    }
    if x.hi > 1100.0 {
        return DoubleDouble::from_f64(f64::INFINITY);
    }
    let k = x.hi.round_ties_even();
    let (hi, lo) = two_sum(x.hi - k, x.lo);
    exp_series(DoubleDouble { hi, lo } * LN_2).scaled(whole(k))
}

/// 2ˣ − 1 for a double-double x: where |x| ≤ 1/2, t·`expm1_tail` of t = x·ln 2, within 22u² of
/// itself, without the cancellation of 2ˣ and 1; beyond, [`exp2_dd`] less 1, within 61u² of
/// itself.
#[must_use]
pub fn exp2m1_dd(x: DoubleDouble) -> DoubleDouble {
    if x.hi.abs() <= 0.5 {
        let t = x * LN_2;
        return t * expm1_tail(t);
    }
    exp2_dd(x) - DoubleDouble::from_f64(1.0)
}

/// log₂ x for a double-double x above 0 whose parts are normal numbers or 0, within 39u² of itself
/// (more where it lies near 0, at x near 1: within 36u² of x's distance from 1 then, as
/// `log2_split` keeps it).
#[must_use]
pub fn log2_dd(x: DoubleDouble) -> DoubleDouble {
    let (exponent, fraction) = log2_split(x);
    DoubleDouble::from_f64(f64::from(exponent)) + fraction
}

/// (cos (π/4)y, sin (π/4)y) for a double-double y in [−1, 1]: θ = (π/4)·y within 5.1u² of itself,
/// and the series' cosine and sine, within 68u² and 48u² of those of (π/4)y.
#[must_use]
pub fn cos_sin_quarter_pi_dd(y: DoubleDouble) -> (DoubleDouble, DoubleDouble) {
    cos_sin_series(QUARTER_PI * y)
}

/// (cos 2πx, sin 2πx) for a double-double x of turns, reduced as [`cos_sin_2pi`] reduces a binary64:
/// x − round(x) and less its quarter, each held exactly as a double-double, so that the cosine and
/// sine are within 71u² and 51u² of themselves.
#[must_use]
pub fn cos_sin_2pi_dd(x: DoubleDouble) -> (DoubleDouble, DoubleDouble) {
    let whole_turns = x.hi.round_ties_even();
    let (hi, lo) = two_sum(x.hi - whole_turns, x.lo);
    let quarter = (4.0 * hi).round_ties_even();
    let (hi, lo) = two_sum(hi - 0.25 * quarter, lo);
    let (cosine, sine) = cos_sin_series(QUARTER_PI * DoubleDouble { hi, lo }.scaled(3));
    place(whole(quarter), cosine, sine)
}

/// The cosine and sine of an angle q quarters of a turn on from θ, q from −2 to 2, from those of θ.
fn place<T: core::ops::Neg<Output = T>>(quarter: i32, cosine: T, sine: T) -> (T, T) {
    match quarter {
        0 => (cosine, sine),
        1 => (-sine, cosine),
        -1 => (sine, -cosine),
        _ => (-cosine, -sine),
    }
}

/// The cosine and sine of θ in [−π/4, π/4] by their Taylor series in double-double: the sine to its
/// term in θ²⁷/27! and the cosine to its term in θ²⁸/28!, after which the terms left out are below
/// 2⁻¹¹² of the sums; each term is the one before it times −θ² over the next two factorial factors.
/// The kth term is within 13ku² of itself (θ², a product and a quotient a step), and each of the
/// sums rounds within 3.01u² of its partial sum, at most |θ| for the sine and 1 for the cosine: the
/// sine is within 45.5u² of itself, and the cosine, at least 1/√2, within 66u².
#[must_use]
pub fn cos_sin_series(theta: DoubleDouble) -> (DoubleDouble, DoubleDouble) {
    let square = theta * theta;
    let mut term = theta;
    let mut sine = theta;
    for k in 1..=13u32 {
        term = (term * square).div_f64(f64::from((2 * k) * (2 * k + 1)));
        sine = if k % 2 == 1 { sine - term } else { sine + term };
    }
    let mut term = DoubleDouble::from_f64(1.0);
    let mut cosine = term;
    for k in 1..=14u32 {
        term = (term * square).div_f64(f64::from((2 * k - 1) * (2 * k)));
        cosine = if k % 2 == 1 { cosine - term } else { cosine + term };
    }
    (cosine, sine)
}

/// eᵗ for a double-double |t| ≤ 0.3466 by Horner's scheme on its Taylor series to t²³/23!:
/// v ← 1 + (t/j)·v from j = 23 down to 1. Each step rounds its quotient, product and sum within
/// 3u², 5u² and 3.01u², and carries the error before it times |t/j|·v/v′ ≤ 0.71/j, so that the sum
/// is within 14.3u² of itself.
fn exp_series(t: DoubleDouble) -> DoubleDouble {
    let one = DoubleDouble::from_f64(1.0);
    let mut v = one;
    for j in (1..=EXP_TERMS).rev() {
        v = one + t.div_f64(f64::from(j)) * v;
    }
    v
}

/// w = (eᵗ − 1)/t for a double-double |t| ≤ 0.3466, by `exp_series`'s steps from j = 23 down to
/// 2, within 14.3u² of itself.
fn expm1_tail(t: DoubleDouble) -> DoubleDouble {
    let one = DoubleDouble::from_f64(1.0);
    let mut v = one;
    for j in (2..=EXP_TERMS).rev() {
        v = one + t.div_f64(f64::from(j)) * v;
    }
    v
}

/// (e, log₂ m) for x = 2ᵉ·m, x a double-double above 0 whose parts are normal numbers or 0: e from
/// the exponent of x's first part, and m = x·2⁻ᵉ within [1/√2, √2] but for its second part, exactly.
/// With t = m − 1, exact by Sterbenz's lemma and a two-sum, ln m = 2 atanh s, s = t/(2 + t) at most
/// 0.172 in size and within 14u² of itself, is 2s Σ s²ʲ/(2j + 1) by Horner's scheme, within 11.4u²,
/// and log₂ m that times log₂ e: within 36u² of itself, and of t's size where m lies near 1, so that
/// x near 1 keeps its relative accuracy.
fn log2_split(value: DoubleDouble) -> (i32, DoubleDouble) {
    let mut exponent = exponent(value.hi);
    let mut mantissa = value.scaled(-exponent);
    if mantissa.hi > SQRT_2 {
        mantissa = mantissa.scaled(-1);
        exponent += 1;
    }
    let (hi, lo) = two_sum(mantissa.hi - 1.0, mantissa.lo);
    let offset = DoubleDouble { hi, lo };
    let ratio = offset / (DoubleDouble::from_f64(2.0) + offset);
    let square = ratio * ratio;
    let mut sum = DoubleDouble::ratio(1, 2 * u64::from(ATANH_TERMS) + 1);
    for j in (0..u64::from(ATANH_TERMS)).rev() {
        sum = DoubleDouble::ratio(1, 2 * j + 1) + square * sum;
    }
    (exponent, (ratio * sum).scaled(1) * LOG2_E)
}

/// v·2ᵏ rounded once to binary64, for a double-double v whose first part is a normal number, 0 or
/// not finite: where the result is a normal number, v's first part scaled, which is v rounded;
/// below, the integer nearest v·2^(k + 1074), ties to even, in units of 2⁻¹⁰⁷⁴, the least
/// subnormal number, so that a subnormal result is rounded once too. k lies from −2044 to 2046.
#[must_use]
pub fn rounded(v: DoubleDouble, k: i32) -> f64 {
    if v.hi == 0.0 || !v.hi.is_finite() {
        return v.hi;
    }
    if exponent(v.hi) + k >= -1022 {
        return v.scaled(k).hi;
    }
    let w = v.scaled(k + 1074);
    let count = w.hi.round_ties_even();
    // The rest lies within [−1/2, 1/2]: at its ends w's first part is a tie, which its second part
    // breaks.
    let rest = w.hi - count;
    let count = if rest >= 0.5 && w.lo > 0.0 {
        count + 1.0
    } else if rest <= -0.5 && w.lo < 0.0 {
        count - 1.0
    } else {
        count
    };
    count * f64::from_bits(1)
}

/// The exponent of a normal binary64: ⌊log₂ |x|⌋.
fn exponent(x: f64) -> i32 {
    let biased = u32::try_from((x.to_bits() >> 52) & 0x7FF).expect("an exponent of 11 bits");
    i32::try_from(biased).expect("an exponent of 11 bits") - 1023
}

/// A whole binary64 below 2³¹ in size as an i32.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a whole binary64 below 2^31 in size converts exactly"
)]
fn whole(x: f64) -> i32 {
    x as i32
}

#[cfg(test)]
mod tests {
    use super::rounded;
    use crate::dd::{DoubleDouble, exact_f64};

    #[test]
    fn subnormal_results_are_rounded_once() {
        // 3·2⁻¹⁰⁷⁶ lies between 0 and 2⁻¹⁰⁷⁴, nearer the latter.
        assert_eq!(rounded(DoubleDouble::from_f64(3.0), -1076), f64::from_bits(1));
        // 2⁻¹⁰⁷⁵ is a tie, to the even 0; a hair above, up.
        assert_eq!(rounded(DoubleDouble::from_f64(1.0), -1075), 0.0);
        let above = DoubleDouble { hi: 1.0, lo: 1e-20 };
        assert_eq!(rounded(above, -1075), f64::from_bits(1));
        let below = DoubleDouble { hi: 3.0, lo: -1e-20 };
        // 3·2⁻¹⁰⁷⁵ = 1.5 units, a hair below: to 1 unit.
        assert_eq!(rounded(below, -1075), f64::from_bits(1));
        assert_eq!(rounded(DoubleDouble::from_f64(exact_f64(5)), -1075), f64::from_bits(2));
    }
}

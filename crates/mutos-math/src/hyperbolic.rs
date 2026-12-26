// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The hyperbolic functions of signals: tanh x, and ln cosh x, whose derivative it is, as antiderivative antialiasing
//! takes them (docs/ALGORITHMS.md §2.4).
//!
//! Each has a table of rows, one for each interval of |x|. A row has a number c of the interval, the function and its
//! derivative there, and a polynomial q of eight terms for the rest: with d = |x| − c, which is exact,
//! f(x) = f(c) + f′(c)·d + d²·q(d). The first two terms are taken as a rounded sum and what that leaves, and the third is
//! at most a thousandth of them. c is chosen so that what the two numbers lie off as binary64s makes some thousandths of a
//! unit in the last place of the result, and no second parts are needed.
//!
//! The intervals of ln cosh x are as wide as x is large, as the function is about x²/2 where x is small. In its first row,
//! which holds for all numbers below 1/32, f(c) is 0 and the slope d/2: so x²/2 is the first of the terms, and what its
//! rounding leaves is in the rest, as for the others.

#![expect(clippy::inline_always, reason = "loops over these may run in vectors")]

use crate::dd::LN_2;
use crate::fused_sum;
use crate::numbers::NUMBERS;

/// From here on tanh x is within 2⁻⁵⁶ of 1.
const FLAT: f64 = 20.0;

/// From here on ln cosh x is x − ln 2 within 2⁻⁹⁸, and what binary64 leaves of ln 2 is below 0.004 units in the last
/// place: the last row holds for all of these.
const STRAIGHT: f64 = 34.0;

/// 2²⁵⁰, up to which the fourth power of a number is finite.
pub(crate) const HUGE: f64 = f64::from_bits((1023 + 250) << 52);

/// A row: c; 1/2 where the slope is d/2, and 0 in all others; and the function and its derivative at c.
type Row = [u64; 4];

/// The coefficients of a row's polynomial, those of d², d⁴, d⁶ and d⁸ and then those of d³ to d⁹.
type Terms = [u64; 8];

/// The rows of a function.
type Rows<const N: usize> = (&'static [Row; N], &'static [Terms; N]);

/// tanh x.
#[inline]
#[must_use]
pub fn tanh(x: f64) -> f64 {
    let a = tanh_argument(x);
    by_row(at_place(tanh_rows(), tanh_place(a)), a).copysign(x)
}

/// ln cosh x.
#[inline]
#[must_use]
pub fn ln_cosh(x: f64) -> f64 {
    let a = x.abs();
    if a < HUGE {
        by_row(at_place(ln_cosh_rows(), ln_cosh_place(a)), a)
    } else {
        straight(a)
    }
}

#[inline(always)]
fn tanh_rows() -> Rows<101> {
    (&NUMBERS.tanh, &NUMBERS.tanh_terms)
}

#[inline(always)]
fn ln_cosh_rows() -> Rows<163> {
    (&NUMBERS.ln_cosh, &NUMBERS.ln_cosh_terms)
}

/// What the rows of tanh x take for x: |x|, or [`FLAT`], and NaN for NaN.
#[inline(always)]
fn tanh_argument(x: f64) -> f64 {
    let a = x.abs();
    if a > FLAT { FLAT } else { a }
}

/// The place of the row for tanh a.
#[inline(always)]
fn tanh_place(a: f64) -> u64 {
    place(a + 0.25, 0.25)
}

/// The place of the row for ln cosh a: that of the first, for all numbers below 1/32, is the one before that of 1/32.
#[inline(always)]
fn ln_cosh_place(a: f64) -> u64 {
    let first = f64::from_bits((1.0_f64 / 32.0).to_bits() - 1);
    let at = if a > first { a } else { first };
    place(if at < STRAIGHT { at } else { STRAIGHT }, first)
}

/// The place of the row that a number's exponent and the first four bits of its mantissa tell, from that of `first` on.
#[inline(always)]
fn place(at: f64, first: f64) -> u64 {
    (at.to_bits() >> 48).wrapping_sub(first.to_bits() >> 48)
}

/// The row at a place, and the first one for NaN, whose place is beyond them.
#[inline(always)]
fn at_place<const N: usize>((rows, terms): Rows<N>, place: u64) -> (&'static Row, &'static Terms) {
    let place = usize::try_from(place).unwrap_or(0);
    let place = if place < N { place } else { 0 };
    (&rows[place], &terms[place])
}

/// ln cosh a beyond [`HUGE`], and NaN.
#[cold]
fn straight(a: f64) -> f64 {
    a - LN_2.hi
}

/// The function of a row at a.
#[inline(always)]
fn by_row((row, terms): (&Row, &Terms), a: f64) -> f64 {
    let [c, half, value, slope] = row.map(f64::from_bits);
    let [c2, c4, c6, c8, c3, c5, c7, c9] = terms.map(f64::from_bits);
    let d = a - c;
    let (hi, lo) = fused_sum(value, half.mul_add(d, slope), d);
    let square = d * d;
    // By pairs of pairs of terms, for the least waiting.
    let low = d.mul_add(c5, c4).mul_add(square, d.mul_add(c3, c2));
    let high = d.mul_add(c9, c8).mul_add(square, d.mul_add(c7, c6));
    let rest = high.mul_add(square * square, low);
    hi + rest.mul_add(square, lo)
}

/// tanh x of each value.
pub(crate) fn tanh_of_each(values: &mut [f64]) {
    by_rows(
        values,
        tanh_rows(),
        |_| true,
        tanh_argument,
        tanh_place,
        f64::copysign,
        tanh,
    );
}

/// ln cosh x of each value.
pub(crate) fn ln_cosh_of_each(values: &mut [f64]) {
    by_rows(
        values,
        ln_cosh_rows(),
        |x| x.abs() < HUGE,
        f64::abs,
        ln_cosh_place,
        |result, _| result,
        ln_cosh,
    );
}

/// How many numbers the loops over many take at once, and the room for what one leaves to the next: little, as each call
/// clears it first.
const PASS: usize = 16;

/// [`by_row`] for each value, from its argument and the place of its row, and `last` of the result and the value. The loops
/// but one can run in vectors: that finds the rows, and takes the sums of two terms each that a row has side by side. A pass
/// with a number that is not `near` goes by the function of `one`.
#[inline(always)]
fn by_rows<const N: usize>(
    values: &mut [f64],
    rows: Rows<N>,
    near: impl Fn(f64) -> bool,
    argument: impl Fn(f64) -> f64,
    place: impl Fn(f64) -> u64,
    last: impl Fn(f64, f64) -> f64,
    one: impl Fn(f64) -> f64,
) {
    let mut arguments = [0.0; PASS];
    let mut places = [0; PASS];
    let mut firsts = [[0.0; 4]; PASS];
    let mut pairs = [[0.0; 4]; PASS];
    for values in values.chunks_mut(PASS) {
        if !values.iter().fold(true, |all, &x| all & near(x)) {
            for value in values {
                *value = one(*value);
            }
            continue;
        }
        let count = values.len();
        let (arguments, places) = (&mut arguments[..count], &mut places[..count]);
        let (firsts, pairs) = (&mut firsts[..count], &mut pairs[..count]);
        for (&x, a) in values.iter().zip(&mut *arguments) {
            *a = argument(x);
        }
        for (&a, at) in arguments.iter().zip(&mut *places) {
            *at = place(a);
        }
        let rests = firsts.iter_mut().zip(&mut *pairs);
        for ((&a, &at), (first, pairs)) in arguments.iter().zip(&*places).zip(rests) {
            let ([c, others @ ..], [e2, e4, e6, e8, o3, o5, o7, o9]) = at_place(rows, at);
            let d = a - f64::from_bits(*c);
            let [half, value, slope] = others.map(f64::from_bits);
            *first = [d, half, value, slope];
            for ((pair, &even), &odd) in pairs.iter_mut().zip([e2, e4, e6, e8]).zip([o3, o5, o7, o9]) {
                *pair = d.mul_add(f64::from_bits(odd), f64::from_bits(even));
            }
        }
        let rests = firsts.iter().zip(&*pairs);
        for (x, (&[d, half, value, slope], &[p0, p1, p2, p3])) in values.iter_mut().zip(rests) {
            let (hi, lo) = fused_sum(value, half.mul_add(d, slope), d);
            let square = d * d;
            let rest = p3.mul_add(square, p2);
            let rest = rest.mul_add(square * square, p1.mul_add(square, p0));
            *x = last(hi + rest.mul_add(square, lo), *x);
        }
    }
}

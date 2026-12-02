// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The decimators' Kaiser-windowed halfbands (docs/MATH.md §11.2), the `fir`
//! form of `resample.filter`: the ideal halfband's taps under a Kaiser window
//! \[KAISER\], whose I₀ is summed from its power series. Here are a stage's
//! taps.

use core::f64::consts::FRAC_1_PI;

use crate::eft::two_sum;

/// 2⁻⁵⁶: once the terms of I₀'s series fall by half at least from one to the
/// next, the series ends at its first term below this share of its sum.
const TINY: f64 = 1.387_778_780_781_445_7e-17;

/// The taps hₙ, n from 0 to d, of the Kaiser-windowed halfband of 2d + 1
/// taps, d = `half`, of the window's β = `beta` (MATH §11.2): the filter is
/// symmetric, h₋ₙ = hₙ, with h₀ = 1/2, 0 at every even n other than 0, and
///
/// hₙ = sin(πn/2)/(πn) · I₀(β√(1 − (n/d)²))/I₀(β)
///
/// at odd n, the ideal halfband's (1/2) sinc(n/2) under the window, of sign +
/// where n is 1 more than a multiple of 4 and − where it is 3 more.
///
/// I₀(x) is its power series Σ qʲ/(j!)², q = x²/4 \[DLMF-10.25 (10.25.2)\],
/// each term the one before times q/j², summed with each addition's rounding
/// carried apart and added at the end (Knuth's two-sum), from j = 0 to the
/// first term below 2⁻⁵⁶ of the sum from which on each term is at most half
/// the one before, so that what is left out is at most 2⁻⁵⁶ of the sum. q is
/// taken as (β/(2d))²(d − n)(d + n) for a tap, which never forms 1 − (n/d)²,
/// within 5u of itself, and as β²/4 for the window's norm I₀(β), within u. A
/// term errs relatively by at most j times q's error and 2u, and the terms' j
/// averages √q I₁(2√q)/I₀(2√q) < √q = x/2 \[DLMF-10.37\], so that I₀ is within
/// (x/2)(ε + 2u) + 1.13u of its value relatively, ε being q's error; the
/// quotient, 1/π's representation, the product by it and the division by n add
/// 4u. So each tap is within (5|β| + 6.3)u of its value relatively, and 2⁻¹⁰⁷³
/// more where it is subnormal, for d below 2⁵², as `scripts/rounding_bounds.py`
/// computes.
///
/// `None` where d is 0, where β is not finite or I₀(β) lies beyond binary64,
/// for |β| above about 713.99, or where the d + 1 taps' memory cannot be had.
#[must_use]
pub fn taps(half: u64, beta: f64) -> Option<Vec<f64>> {
    if half == 0 {
        return None;
    }
    let norm = bessel_i0(0.25 * (beta * beta))?;
    let scale = beta / (2.0 * whole_f64(u128::from(half)));
    let square = scale * scale;
    let mut out = Vec::new();
    out.try_reserve_exact(usize::try_from(half).ok()?.checked_add(1)?)
        .ok()?;
    out.push(0.5);
    for n in 1..=half {
        if n % 2 == 0 {
            out.push(0.0);
            continue;
        }
        let product = u128::from(half - n) * (u128::from(half) + u128::from(n));
        let window = bessel_i0(square * whole_f64(product))? / norm;
        let tap = window * FRAC_1_PI / whole_f64(u128::from(n));
        out.push(if n % 4 == 1 { tap } else { -tap });
    }
    Some(out)
}

/// I₀(2√q), x = 2√q, by its power series Σ qʲ/(j!)² as [`taps`] says; `None`
/// where it is not finite.
fn bessel_i0(q: f64) -> Option<f64> {
    let (mut sum, mut low, mut term) = (1.0_f64, 0.0_f64, 1.0_f64);
    let mut j = 1.0_f64;
    loop {
        term *= q / (j * j);
        let (high, error) = two_sum(sum, term);
        sum = high;
        low += error;
        if !sum.is_finite() {
            return None;
        }
        let next = j + 1.0;
        if term <= TINY * sum && 2.0 * q <= next * next {
            return Some(sum + low);
        }
        j = next;
    }
}

/// A whole number as binary64, rounded where it is beyond 2⁵³.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
fn whole_f64(value: u128) -> f64 {
    value as f64
}

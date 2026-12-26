// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! sinc u = sin(πu)/(πu) (docs/MATH.md §12.2), which the output's kernel is made of.

use crate::coefficients::{
    PI_0_HI, PI_0_LO, SINC_TAYLOR_2, SINC_TAYLOR_4, SINC_TAYLOR_6, SINC_TAYLOR_8, SINC_TAYLOR_10, SINC_TAYLOR_12,
};
use crate::eft::two_product;
use crate::sin2pi;

/// 2⁻⁶, below which sinc takes its Taylor polynomial.
const SINC_SERIES_BELOW: f64 = 0.015_625;

/// 2⁵²: from there on every binary64 is an integer, where sinc is 0.
const INTEGERS_FROM: f64 = 4_503_599_627_370_496.0;

/// sinc u = sin(πu)/(πu), sinc 0 = 1: within 1.51 ulp of sinc u, and so within
/// 2 ulp of the correctly rounded result (MATH §12.2, §16).
///
/// For |u| < 2⁻⁶ the Taylor polynomial to degree 12, which is within 2⁻⁶⁶ of
/// sinc there with its coefficients as they are; the result, 1 + u²P(u²) with
/// |u²P| ≤ 4.1 · 10⁻⁴, is within 0.5 ulp + 2u · 4.1 · 10⁻⁴ ≤ 0.51 ulp. Above,
/// sin 2π(u/2), whose argument is exact and whose relative error is below
/// 1.01u ([`crate::sin2pi`]), divided by πu as a double-double: the quotient is
/// corrected by the remainder of the division, which the fused operation gives
/// exactly, so that before the last addition rounds it is within a relative
/// 1.01u and a few u² of sinc u. Error ≤ 0.5 ulp + 1.01u |sinc u| ≤ 1.51 ulp;
/// and as that relative error is below 1.5u, the result is within 2 ulp of the
/// correctly rounded one also where the two lie on either side of a power of
/// two. Integers but 0 give 0, of either sign as [`crate::sin2pi`] does; ±∞ and NaN give NaN.
#[must_use]
pub fn sinc(u: f64) -> f64 {
    if !u.is_finite() {
        return f64::NAN;
    }
    let magnitude = u.abs();
    if magnitude < SINC_SERIES_BELOW {
        let square = u * u;
        let mut tail = SINC_TAYLOR_12;
        for c in [
            SINC_TAYLOR_10,
            SINC_TAYLOR_8,
            SINC_TAYLOR_6,
            SINC_TAYLOR_4,
            SINC_TAYLOR_2,
        ] {
            tail = tail.mul_add(square, c);
        }
        return square.mul_add(tail, 1.0);
    }
    if magnitude >= INTEGERS_FROM {
        return 0.0;
    }
    let sine = sin2pi(0.5 * u);
    let (pi_u, pi_u_lo) = two_product(PI_0_HI, u);
    let pi_u_lo = PI_0_LO.mul_add(u, pi_u_lo);
    let quotient = sine / pi_u;
    let remainder = (-quotient).mul_add(pi_u, sine);
    quotient + (-quotient).mul_add(pi_u_lo, remainder) / pi_u
}

#[cfg(test)]
mod tests {
    use super::sinc;

    #[test]
    fn exact_points() {
        assert_eq!(sinc(0.0), 1.0);
        for n in 1..=8 {
            assert_eq!(sinc(f64::from(n)), 0.0, "sinc({n})");
            assert_eq!(sinc(f64::from(-n)), 0.0, "sinc({})", -n);
        }
        assert_eq!(sinc(2.0_f64.powi(60)), 0.0);
        assert!(sinc(f64::INFINITY).is_nan() && sinc(f64::NAN).is_nan());
    }
}

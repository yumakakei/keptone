// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sine and cosine of phases in turns as the solver of Kepler's equation takes them, whose
//! residual has reduced them already (docs/MATH.md §9.4): two minimax polynomials on
//! |t| ≤ 1/8, their approximation errors below 2⁻⁶³ ([`crate::coefficients`]), and the
//! octants about a quarter turn and a half. The compiler takes them side by side for the many
//! values of [`crate::lanes::kepler`].

use crate::coefficients::{
    COS_2PI_2_HI, COS_2PI_2_LO, COS_2PI_4, COS_2PI_6, COS_2PI_8, COS_2PI_10, COS_2PI_12, COS_2PI_14, COS_2PI_16,
    SIN_2PI_1_HI, SIN_2PI_1_LO, SIN_2PI_3, SIN_2PI_5, SIN_2PI_7, SIN_2PI_9, SIN_2PI_11, SIN_2PI_13, SIN_2PI_15,
};
use crate::eft::{fast_two_sum, two_product};

/// sin 2πx and cos 2πx for x in [1/4, 1/2], each with a relative error below 1.46u: x lies about a
/// quarter turn or about a half, and x less that is exact.
#[inline]
pub(crate) fn past_a_quarter(x: f64) -> (f64, f64) {
    let q = (4.0 * x).round_ties_even();
    let t = x - 0.25 * q;
    let (sine, cosine) = (sin_kernel(t), cos_kernel(t));
    if q < 1.5 { (cosine, -sine) } else { (-sine, -cosine) }
}

/// sin 2πt for |t| ≤ 1/8: c₁t + t³·P(t²), the term c₁t as a double-double.
///
/// The result is hi + δ, hi = fl(c₁,hi·t), with δ the exact low part of that
/// product, c₁,lo·t and the odd tail t³P, |t³P| ≤ 0.111 |sin 2πt|. Only the
/// tail rounds at the order of u: t² by u, Horner's fused steps give P within
/// 1.13u (the rounding of t² included), and the two fused steps that multiply
/// by t and add round by u each, 4.13u of the tail, so 0.46u of the result; the
/// final addition rounds once. Error ≤ 0.5 ulp + 0.46u |sin 2πt| ≤ 0.96 ulp,
/// and the relative error is below 1.46u; the polynomial's own bound, 7.05 ·
/// 10⁻²⁰ relative, is below 0.001u.
#[inline]
pub(crate) fn sin_kernel(t: f64) -> f64 {
    let t2 = t * t;
    let mut tail = SIN_2PI_15;
    for c in [SIN_2PI_13, SIN_2PI_11, SIN_2PI_9, SIN_2PI_7, SIN_2PI_5, SIN_2PI_3] {
        tail = tail.mul_add(t2, c);
    }
    let (hi, lo) = two_product(SIN_2PI_1_HI, t);
    hi + t.mul_add(t2.mul_add(tail, SIN_2PI_1_LO), lo)
}

/// cos 2πt for |t| ≤ 1/8: 1 + c₂t² + t⁴·Q(t²), with t², c₂t² and 1 + c₂t² as
/// double-doubles.
///
/// The double-doubles leave errors of the order of u² only. What rounds at the
/// order of u is t⁴Q, |t⁴Q| ≤ 0.0156, computed within 5.09u (t² rounded and
/// squared, 2u, the two products, 2u, and Horner's fused steps, 1.09u with the
/// rounding of t² in their argument), and two additions below 2⁻⁶, which round
/// by u/128 each: 0.095u before the final addition, which rounds once. The
/// result is at least cos(π/4) > 0.70, where an ulp is u: error ≤ 0.6 ulp,
/// relative error below 0.85u; the polynomial's own bound is 5.09 · 10⁻²⁰
/// relative to cos 2πt − 1.
#[inline]
pub(crate) fn cos_kernel(t: f64) -> f64 {
    let (t2, t2_lo) = two_product(t, t);
    let mut tail = COS_2PI_16;
    for c in [COS_2PI_14, COS_2PI_12, COS_2PI_10, COS_2PI_8, COS_2PI_6, COS_2PI_4] {
        tail = tail.mul_add(t2, c);
    }
    let fourth = t2 * t2 * tail;
    let (a, a_lo) = two_product(COS_2PI_2_HI, t2);
    let a_lo = a_lo + COS_2PI_2_HI.mul_add(t2_lo, COS_2PI_2_LO * t2);
    let (s, s_lo) = fast_two_sum(1.0, a);
    s + (s_lo + (a_lo + fourth))
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The decimators' elliptic halfbands (docs/MATH.md §11.2): two-path
//! polyphase allpass filters \[VALENZUELA\] designed at activation by
//! \[HIIR\]'s formulas, with the nome computed exactly from Jacobi's λ of the
//! selectivity or of its complement, whichever gives the smaller nome. Here
//! are a stage's nome and the order that an attenuation asks of it.

use core::f64::consts::{FRAC_1_SQRT_2, LOG2_10};

use crate::exponential::exp2;
use crate::logarithm::{log2, log2p1};
use crate::trig::{cos2pi, sin2pi};

/// (π log₂ e)², correctly rounded: log₂ q · log₂ q′ for the nomes q and q′ of
/// a modulus and of its complement, ln q · ln q′ being π².
const PI_LOG2_E_SQUARED: f64 = 20.542_288_455_223_82;

/// The nome q = e^(−πK(k′)/K(k)) \[DLMF-22.2 (22.2.1)\] of the elliptic
/// halfband stage that passes [0, p] cycles per input sample, p = `passband`,
/// and stops [1/2 − p, 1/2] (MATH §11.2), or `None` unless p is in (0, 1/4).
///
/// The selectivity is k = tan² πp, from [`sin2pi`] and [`cos2pi`] of p/2, and
/// k′ = √(1 − k²) is taken as √(sin πΔ)/cos² πp with Δ = 1/2 − 2p, which equals
/// it and does not cancel as Δ falls. The nome of k′, q′ = e^(−πK(k)/K(k′)),
/// has ln q · ln q′ = π², and the smaller of the two is at most e^(−π): q where
/// k ≤ 1/√2, q′ elsewhere. It comes from Jacobi's λ = ½(1 − √k′)/(1 + √k′),
/// or ½(1 − √k)/(1 + √k) for q′: √k′ being θ₄(0, q)/θ₃(0, q)
/// \[DLMF-22.2 (22.2.2)\], the series of θ₃ ± θ₄ \[DLMF-20.2\] give
/// λ = (q + q⁹ + q²⁵ + ⋯)/(1 + 2q⁴ + 2q¹⁶ + ⋯), and so q = λ(1 + 2q⁴ + 2q¹⁶ +
/// ⋯)/(1 + q⁸ + q²⁴ + ⋯), which three steps of q ← λ(1 + 2q⁴)/(1 + q⁸) from
/// q = λ solve within 1.5 · 10⁻¹⁹ of q. λ is taken as k²/(2(1 + k′)(1 + √k′)²),
/// free of the cancellation of 1 − √k′, and the complement's as ½ tan(πΔ/2),
/// √k being tan πp; where k > 1/√2, q = 2^((π log₂ e)²/log₂ q′).
///
/// k is within 8.83u of its value and k′ within 7.15u, relatively, so that
/// where k ≤ 1/√2 λ is within 32.80u and q within 36.81u; elsewhere the
/// complement's λ is within 3.92u, q′ within 7.92u, log₂ q′ within 11.43u +
/// 1.62u · |log₂ q′| and so within 4.14u of itself, log₂ q within 6.14u, and q
/// within ln 2 · |log₂ q| · 6.14u + 1.86u of its value, at most 21.15u, as
/// `scripts/rounding_bounds.py` computes; and within 2⁻¹⁰⁷⁴ where it is
/// subnormal. Where p is so small that k² is below binary64's least number,
/// q, below k²/16, rounds to 0 as it is computed.
#[must_use]
pub fn nome(passband: f64) -> Option<f64> {
    let (nome, complementary) = smaller(passband)?;
    Some(if complementary {
        exp2(PI_LOG2_E_SQUARED / log2(nome))
    } else {
        nome
    })
}

/// The smaller of the nomes of k and of k′ for p in (0, 1/4), as [`nome`]
/// computes it, and whether it is k′'s.
fn smaller(passband: f64) -> Option<(f64, bool)> {
    if !(passband > 0.0 && passband < 0.25) {
        return None;
    }
    let half = 0.5 * passband;
    let (sine, cosine) = (sin2pi(half), cos2pi(half));
    let tangent = sine / cosine;
    let k = tangent * tangent;
    let transition = 0.5 - 2.0 * passband;
    if k > FRAC_1_SQRT_2 {
        let quarter = 0.25 * transition;
        return Some((jacobi(0.5 * sin2pi(quarter) / cos2pi(quarter)), true));
    }
    let complement = sin2pi(0.5 * transition).sqrt() / (cosine * cosine);
    let sum = 1.0 + complement.sqrt();
    Some((jacobi(0.5 * (k * k) / ((1.0 + complement) * (sum * sum))), false))
}

/// The nome q of Jacobi's λ ≤ 0.04322, the λ of moduli up to 1/√2: the root of
/// q = λ(1 + 2q⁴ + 2q¹⁶ + ⋯)/(1 + q⁸ + q²⁴ + ⋯) by three steps of
/// q ← λ(1 + 2q⁴)/(1 + q⁸) from q = λ, which is within 2q⁴ < 7 · 10⁻⁶ of it.
/// Each step contracts by at most 8q⁴ < 2.8 · 10⁻⁵, so that three leave
/// 1.5 · 10⁻¹⁹ of q, and the terms left out are below 2.1q¹⁶ < 3.2 · 10⁻²² of
/// it; the last step's roundings add 4u to λ's error. These are Jacobi's series
/// q = λ + 2λ⁵ + 15λ⁹ + ⋯, of which HIIR takes four terms at every λ, up to
/// 1/2.
fn jacobi(lambda: f64) -> f64 {
    let mut q = lambda;
    for _ in 0..3 {
        let fourth = (q * q) * (q * q);
        q = lambda * 2.0_f64.mul_add(fourth, 1.0) / fourth.mul_add(fourth, 1.0);
    }
    q
}

/// The order N of the elliptic halfband stage of nome q = `nome` whose
/// stopband's peak power is at most 10^(−A/10), A = `attenuation` in decibels:
/// the least odd number, at least 3, for which 4q^(N/2)/(1 + 4q^(N/2)) is
/// (MATH §11.2), so that N ≥ 2(log₂ ε − 2 − log₂(1 − ε))/log₂ q with ε =
/// 10^(−A/10), log₂ ε = −A log₂ 10/10, taken through logarithms so that it is
/// finite for every A. It is the least odd number at least 3 and at least
/// that bound as binary64 computes it, within a few u of its value: where the
/// bound lies that close above an odd number, N may be that odd number, and
/// the stopband's peak then lies above 10^(−A/10) by a relative few u times
/// ln 10^(A/10).
///
/// `None` unless q is in [0, 1) and A above 0, or where N exceeds 2⁶⁴; a nome
/// of 0 takes N = 3.
#[must_use]
pub fn order(nome: f64, attenuation: f64) -> Option<u64> {
    if !((0.0..1.0).contains(&nome) && attenuation > 0.0) {
        return None;
    }
    let power = -(attenuation * LOG2_10) / 10.0;
    let rest = log2p1(-exp2(power));
    let bound = 2.0 * ((power - 2.0) - rest) / log2(nome);
    if bound.is_nan() || bound >= 18_446_744_073_709_551_616.0 {
        return None;
    }
    let whole = whole(bound.max(3.0).ceil());
    Some(if whole.is_multiple_of(2) { whole + 1 } else { whole })
}

/// A whole binary64 of [0, 2⁶⁴) as an integer.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly"
)]
fn whole(value: f64) -> u64 {
    value as u64
}

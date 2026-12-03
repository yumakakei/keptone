// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The droop equaliser's fit (docs/MATH.md §10.7): the target, the inverse of
//! the kernels' droop sincʳ taken through a soft minimum with the cap, in
//! nepers; the function fitted, the target up to the passband and flattened
//! above it; the cosine series that interpolates it, by a DCT-I; the check
//! that attests the series' error over the passband; and the fit, whose terms
//! are doubled until its check attests it within half the tolerance, or within
//! the floor that its own rounding sets.

use core::f64::consts::{LN_2, LN_10, LOG2_E, TAU};

use crate::{cos2pi, cosines, exp2, exp2m1, log2, log2p1, sinc};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// ln 10/20, the nepers of a decibel, as binary64 computes it: within 0.64u of
/// its value relatively.
const NEPERS: f64 = LN_10 / 20.0;

/// K = ln(1 + e⁻⁸), the soft minimum's offset, correctly rounded.
const SOFT: f64 = f64::from_bits(0x3f35_fb2f_6707_7130);

/// k = e⁻⁸/(1 + e⁻⁸), correctly rounded: below the cap the soft minimum is
/// b − w ln(1 + k(e^(b/w) − 1)).
const KNEE: f64 = f64::from_bits(0x3f35_fa3d_d7d2_f7a6);

/// 4 + 2/e, 4.7358 taken up: |L″| is at most this times rG₁ on the passband.
const CURVATURE: f64 = 4.736;

/// The target's error over ur, 6.91 taken up (`scripts/rounding_bounds.py`).
const TARGET_ROUNDING: f64 = 7.0;

/// The function fitted's error over ur, 13.41 taken up.
const FITTED_ROUNDING: f64 = 14.0;

/// 2⁻¹⁰⁷², which covers the roundings to the subnormals of a cap whose w is
/// subnormal.
const SUBNORMAL: f64 = f64::from_bits(4);

/// 2⁵³, above which the check's points are not counted.
const MOST_POINTS: f64 = 9_007_199_254_740_992.0;

/// The target's natural log magnitude L(t), in nepers, at t = `turns` cycles
/// per engine sample, |t| ≤ 1/2, for ADAA of order r = `order` and the cap
/// C = `cap` decibels, finite and positive (MATH §10.7): with b = −r ln sinc t,
/// C′ = C ln 10/20 and w = C′/8, the soft minimum
///
/// L = min(b, C′) + w(ln(1 + e⁻⁸) − ln(1 + e^(−|C′ − b|/w))),
///
/// which is 0 at t = 0, where its slope in b is 1/(1 + e⁻⁸). Below the cap it
/// is taken as b − w ln(1 + k(e^(b/w) − 1)), k = e⁻⁸/(1 + e⁻⁸), through
/// [`exp2m1`] and [`log2p1`], so that its correction is formed relative to b:
/// the form above takes it as the difference of two terms of w's size, whose
/// rounding, at a cap far above b, lies far above b. Above the cap it is taken
/// as written, through [`exp2`] and [`log2p1`].
///
/// b, from [`sinc`] within 1.96u and [`log2`] within 1 ulp, is within 5.03ur
/// of its value. L's slope in b lies in (0, 1) and its slope in C′ is at most
/// 1.0001 min(b, C′)/C′ in size, so that b's error and C′'s, 1.64u
/// relatively, reach it by at most themselves, and its own roundings add at
/// most 2.55ub below the cap and 1.42uC′ above it, b and C′ at most r ln(π/2)
/// there: so L is within 7ur and 2⁻¹⁰⁷² of its value, the last term for a cap
/// whose w is subnormal, as `scripts/rounding_bounds.py` computes. Where w
/// underflows to 0, L is the lesser of b and C′, within that.
///
/// b is formed as 0 − (r ln 2) log₂ sinc t, which is the negation exactly but
/// +0 where the logarithm is 0, and the lesser of b and C′ is taken by
/// comparison: `f64::min` leaves open which of two zeros of either sign it
/// returns, and gives −0 for min(−0, +0) on AArch64 where it gives +0 on
/// x86-64, while L is to be the same number on every processor (MATH §0.2).
#[must_use]
pub fn target(turns: f64, order: u32, cap: f64) -> f64 {
    let cap = cap * NEPERS;
    let width = 0.125 * cap;
    let boost = 0.0 - (f64::from(order) * LN_2) * log2(sinc(turns));
    if width <= 0.0 {
        return if boost <= cap { boost } else { cap };
    }
    if boost <= cap {
        let rise = exp2m1(boost / width * LOG2_E);
        (-width).mul_add(LN_2 * log2p1(KNEE * rise), boost)
    } else {
        let fall = exp2(-((boost - cap) / width * LOG2_E));
        width.mul_add((-LN_2).mul_add(log2p1(fall), SOFT), cap)
    }
}

/// The function fitted T(t), in nepers, at t = `turns` in [0, 1/2], for the
/// passband tₚ = `passband` cycles per engine sample, taken as 1/2 where it is
/// above, the order r = `order` and the cap C = `cap` decibels (MATH §10.7):
/// the [`target`] L up to tₚ and, above it,
///
/// T(t) = L(tₚ + (1/2 − tₚ)s(x)), x = (t − tₚ)/(1/2 − tₚ),
///
/// s(x) = V(1) − V(1 − x), V(y) = (35/32)y² − (35/64)y⁴ + (7/32)y⁶ − (5/128)y⁸
/// and V(1) = 93/128, so that s′(x) = v(1 − x), v′(y) = (35/16)(1 − y²)³ and
/// v(1) = 1: T meets L at tₚ with four continuous derivatives, and V being
/// even, T is even about t = 1/2, where a cosine series reflects what it fits.
///
/// x is within 3u of its value relatively and 1 − x within 3u; V is summed by
/// Horner's fused steps in y², and the place tₚ + (1/2 − tₚ)s is a fused step:
/// within 3.25u of its value in turns, which L's slope in t, at most 2r, makes
/// 6.5ur. So T is within 14ur and 2⁻¹⁰⁷² of its value.
#[must_use]
pub fn fitted(turns: f64, passband: f64, order: u32, cap: f64) -> f64 {
    let top = passband.min(0.5);
    if turns <= top {
        return target(turns, order, cap);
    }
    let span = 0.5 - top;
    let y = 1.0 - (turns - top) / span;
    let square = y * y;
    let v = (-5.0 / 128.0_f64)
        .mul_add(square, 7.0 / 32.0)
        .mul_add(square, -35.0 / 64.0)
        .mul_add(square, 35.0 / 32.0)
        * square;
    target(span.mul_add(93.0 / 128.0 - v, top), order, cap)
}

/// The coefficients cₖ, k from 0 to N, of the cosine series c₀ + 2Σₖ cₖ cos 2πkt
/// that interpolates `values`, T(tⱼ) at tⱼ = j/(2N), j from 0 to N (MATH §10.7):
/// the DCT-I
///
/// cₖ = (1/N) Σⱼ ηⱼ T(tⱼ) cos(πjk/N), ηⱼ = 1/2 at j = 0 and N and 1 otherwise,
///
/// for k below N, and half that for k = N. Each cosine is one of the 2N
/// values cos(πm/N), m = jk modulo 2N, [`cos2pi`]'s of the exact m/(2N),
/// within 1.46u of itself relatively; each sum is fused term by term from
/// j = 0. So each cₖ is within γ_{N+3} max|T(tⱼ)| of the DCT-I of the values
/// as they are, γₙ = nu/(1 − nu) (\[HIGHAM\]).
///
/// `None` where N is not a power of two or the memory of the 2N cosines and
/// the N + 1 coefficients cannot be had.
#[must_use]
pub fn coefficients(values: &[f64]) -> Option<Vec<f64>> {
    let n = values.len().checked_sub(1)?;
    if !n.is_power_of_two() {
        return None;
    }
    let period = n.checked_mul(2)?;
    let turns = whole_f64(period);
    let mut table = Vec::new();
    table.try_reserve_exact(period).ok()?;
    for m in 0..period {
        table.push(cos2pi(whole_f64(m) / turns));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(n.checked_add(1)?).ok()?;
    let scale = whole_f64(n);
    for k in 0..=n {
        let (mut sum, mut m) = (0.0_f64, 0_usize);
        for (j, &value) in values.iter().enumerate() {
            let weighted = if j == 0 || j == n { 0.5 * value } else { value };
            sum = weighted.mul_add(table[m], sum);
            m = (m + k) % period;
        }
        out.push(if k == n { sum / (2.0 * scale) } else { sum / scale });
    }
    Some(out)
}

/// The cosine series T̂(t) = c₀ + 2Σₖ cₖ cos 2πkt of these coefficients cₖ, k
/// from 0 to N, at t = `turns`, as [`check`] sums it: the zero-phase sum of MATH
/// §11.2's response, within u(8.8A + 3.5B) + (N + 1)2⁻¹⁰⁷⁴ of its value,
/// A = 2Σₖ k|cₖ| and B = |c₀| + 2Σₖ|cₖ|. With no coefficient it is 0.
#[must_use]
pub fn series(coefficients: &[f64], turns: f64) -> f64 {
    cosines::zero_phase(coefficients, turns)
}

/// D₂ of the series of these coefficients cₖ, k from 0 to N, over the passband
/// [0, tₚ], tₚ = `passband` cycles per engine sample taken as 1/2 where it is
/// above, for the order r = `order` (MATH §10.7): in ω = 2πt,
///
/// D₂ = 2Σₖ k²|cₖ| + (4 + 2/e)rG₁, G₁ = (1 + tₚ²)/(12(1 − tₚ²)²),
///
/// at least |T̂″ − L″| there for every cap: the first term bounds T̂″; and
/// L″ = σb″ − σ(1 − σ)b′²/w, σ the soft minimum's slope in b, is the
/// difference of two terms that are not negative, the first at most rG₁, b″
/// being at most rG₁ there, and the second, as b′² ≤ 2rG₁b, at most
/// 2rG₁σ(1 − σ)b/w ≤ 2(2 + e⁻¹)rG₁. It is taken up by 2(N + 32)u of itself,
/// which covers its rounding and that of the check's h²/8.
#[must_use]
pub fn curvature(coefficients: &[f64], passband: f64, order: u32) -> f64 {
    let n = whole_f64(coefficients.len().saturating_sub(1));
    let (_, _, curved) = sums(coefficients);
    let top = passband.min(0.5);
    let square = top * top;
    let below = 1.0 - square;
    let g1 = (1.0 + square) / (12.0 * (below * below));
    CURVATURE.mul_add(f64::from(order) * g1, curved) * (n + 32.0).mul_add(2.0 * U, 1.0)
}

/// What attests a series' error over the passband (MATH §10.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    /// The bound, at least |T̂ − L| over the passband for the coefficients as
    /// they are, in nepers.
    pub bound: f64,
    /// Q: the check's points are Q + 1.
    pub points: u64,
}

/// The check of the cosine series T̂ of these coefficients cₖ, k from 0 to N,
/// against the [`target`] over the passband [0, tₚ], tₚ = `passband` cycles per
/// engine sample taken as 1/2 where it is above, for the order r = `order`, the
/// cap C = `cap` decibels and the goal ε = `goal` nepers (MATH §10.7).
///
/// In ω = 2πt the error E = T̂ − L is at most max|E(ωᵢ)| + (h²/8)D₂ over
/// [0, ωₚ], ωₚ = 2πtₚ, for Q + 1 points ωᵢ = iωₚ/Q and h = ωₚ/Q, the
/// remainder of linear interpolation between them, D₂ the [`curvature`],
/// which is at least |E″| there. Q is ⌈ωₚ(D₂/(2ε))^½⌉, so that the second
/// term is at most ε/4.
///
/// The points are tₚ times the rounded i/Q, within 2utₚ of their places, so
/// that h is taken as ωₚ(1/Q + 4u); each point's T̂ is the [`series`]', within
/// u(8.8A + 3.5B) + (N + 1)2⁻¹⁰⁷⁴, A = 2Σₖ k|cₖ| and B = |c₀| + 2Σₖ|cₖ|, and its
/// L the [`target`]'s, within 7ur and 2⁻¹⁰⁷²; a point's error is taken up by
/// 2u, which covers its difference's rounding, and the bound by 4u, which
/// covers its sums'. So the bound is at least |E| over the passband for the
/// coefficients as they are.
///
/// `None` where there is no coefficient or one is not finite, where r is 0,
/// C is not finite and positive, tₚ is negative or not a number or ε is not
/// positive, or where Q would be above 2⁵³.
#[must_use]
pub fn check(coefficients: &[f64], passband: f64, order: u32, cap: f64, goal: f64) -> Option<Check> {
    let last = coefficients.len().checked_sub(1)?;
    if !valid(passband, order, cap) || goal.is_nan() || goal <= 0.0 || !coefficients.iter().all(|c| c.is_finite()) {
        return None;
    }
    let top = passband.min(0.5);
    let n = whole_f64(last);
    let (weighted, plain, _) = sums(coefficients);
    let d2 = curvature(coefficients, top, order);
    let omega = TAU * top;
    let count = (omega * (d2 / (2.0 * goal)).sqrt()).ceil().max(1.0);
    if count.is_nan() || count > MOST_POINTS {
        return None;
    }
    let points = whole(count);
    let mut largest = 0.0_f64;
    for i in 0..=points {
        let turns = top * (whole_f64_u64(i) / count);
        let error = series(coefficients, turns) - target(turns, order, cap);
        largest = largest.max(error.abs());
    }
    let spacing = omega * (1.0 / count + 4.0 * U);
    let sampling = spacing * spacing * d2 * 0.125;
    let rounding = evaluation(weighted, plain, n) + rounding(order, TARGET_ROUNDING);
    let bound = ((2.0 * U).mul_add(largest, largest) + rounding + sampling) * 4.0_f64.mul_add(U, 1.0);
    bound.is_finite().then_some(Check { bound, points })
}

/// A fit and what attests it (MATH §10.7).
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    /// The coefficients cₖ of its series, k from 0 to N, in nepers.
    pub coefficients: Vec<f64>,
    /// The bound of its error over the passband, its [`check`]'s.
    pub bound: f64,
    /// Four times its floor ρ.
    pub floor: f64,
    /// Its goal, the larger of half the tolerance and four times its floor, of
    /// which its bound is at most.
    pub goal: f64,
    /// Q of its check.
    pub points: u64,
}

/// The fit of the equaliser for the passband tₚ = `passband` cycles per
/// engine sample, taken as 1/2 where it is above, the order r = `order`, the
/// cap C = `cap` decibels and the tolerance τ = `tolerance` decibels (MATH
/// §10.7): the series of the [`coefficients`] of the function [`fitted`] at
/// tⱼ = j/(2N), N a power of two from 8, doubled until its [`check`] attests it
/// within its goal, the larger of τ/2 in nepers, taken down by 4u, and four
/// times its floor
///
/// ρ = u(8.8A + 3.5B) + (N + 1)2⁻¹⁰⁷⁴ + 7ur + 2N(γ_{N+4} max|T(tⱼ)| + 14ur),
///
/// with 2⁻¹⁰⁷² beside each ur, which bounds the points' rounding and what the
/// series' own rounding, its coefficients' and its values', can move it by.
/// The bound falls toward 2ρ as the series converges, while ρ rises as N², so
/// that the doubling ends.
///
/// `None` where r is 0, where C or τ is not finite and positive, where tₚ is
/// negative or not a number, or where the memory cannot be had.
#[must_use]
pub fn fit(passband: f64, order: u32, cap: f64, tolerance: f64) -> Option<Fit> {
    if !valid(passband, order, cap) || !tolerance.is_finite() || tolerance <= 0.0 {
        return None;
    }
    let half = 0.5 * (tolerance * NEPERS) * 4.0_f64.mul_add(-U, 1.0);
    let mut n = 8_usize;
    loop {
        let values = values(n, passband, order, cap)?;
        let coefficients = coefficients(&values)?;
        let floor = 4.0 * floor_of(&coefficients, &values, order);
        let goal = half.max(floor);
        let attest = check(&coefficients, passband, order, cap, goal)?;
        if attest.bound <= goal {
            return Some(Fit {
                coefficients,
                bound: attest.bound,
                floor,
                goal,
                points: attest.points,
            });
        }
        n = n.checked_mul(2)?;
    }
}

/// Whether tₚ, r and C are within the domain of [`check`] and [`fit`].
fn valid(passband: f64, order: u32, cap: f64) -> bool {
    passband >= 0.0 && order > 0 && cap > 0.0 && cap.is_finite()
}

/// The N + 1 values of the function [`fitted`] at tⱼ = j/(2N).
fn values(n: usize, passband: f64, order: u32, cap: f64) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    out.try_reserve_exact(n.checked_add(1)?).ok()?;
    let period = whole_f64(n.checked_mul(2)?);
    for j in 0..=n {
        out.push(fitted(whole_f64(j) / period, passband, order, cap));
    }
    Some(out)
}

/// A, B and D₂'s first term of a series' coefficients: Σₖ k|c′ₖ|, Σₖ|c′ₖ| and
/// Σₖ k²|c′ₖ|, c′₀ = c₀ and c′ₖ = 2cₖ.
fn sums(coefficients: &[f64]) -> (f64, f64, f64) {
    let (mut weighted, mut plain, mut curved) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (k, &c) in coefficients.iter().enumerate() {
        let size = if k == 0 { c.abs() } else { 2.0 * c.abs() };
        let index = whole_f64(k);
        weighted += index * size;
        plain += size;
        curved += index * index * size;
    }
    (weighted, plain, curved)
}

/// The zero-phase sum's rounding, u(8.8A + 3.5B) + (N + 1)2⁻¹⁰⁷⁴.
fn evaluation(weighted: f64, plain: f64, n: f64) -> f64 {
    U * 8.8_f64.mul_add(weighted, 3.5 * plain) + (n + 1.0) * f64::from_bits(1)
}

/// A value's rounding, `coefficient` ur and 2⁻¹⁰⁷².
fn rounding(order: u32, coefficient: f64) -> f64 {
    (coefficient * U).mul_add(f64::from(order), SUBNORMAL)
}

/// ρ, the floor of a fit of these coefficients and values.
fn floor_of(coefficients: &[f64], values: &[f64], order: u32) -> f64 {
    let n = whole_f64(coefficients.len() - 1);
    let (weighted, plain, _) = sums(coefficients);
    let largest = values.iter().fold(0.0_f64, |most, value| most.max(value.abs()));
    let steps = (n + 4.0) * U;
    let gamma = steps / (1.0 - steps);
    evaluation(weighted, plain, n)
        + rounding(order, TARGET_ROUNDING)
        + 2.0 * n * gamma.mul_add(largest, rounding(order, FITTED_ROUNDING))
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

/// A count as binary64, exact below 2⁵³.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
fn whole_f64(value: usize) -> f64 {
    value as f64
}

/// A count as binary64, exact below 2⁵³.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
fn whole_f64_u64(value: u64) -> f64 {
    value as f64
}

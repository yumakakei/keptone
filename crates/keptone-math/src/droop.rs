// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The droop equaliser (docs/MATH.md §10.7): the target, the inverse of the
//! kernels' droop sincʳ taken through a soft minimum with the cap, in nepers;
//! the function fitted, the target up to the passband and flattened above it;
//! the cosine series that interpolates it, by a DCT-I; the check that attests
//! the series' error over the passband; the fit, whose terms are doubled until
//! its check attests it within half the tolerance, or within the floor that its
//! own rounding sets; the taps of the series' exponential, minimum-phase, with
//! the bounds of their rounding and of those left out; the design, whose taps
//! are added until its response is attested within the tolerance; the
//! response; and the rule by which `auto` takes the equaliser.

use core::f64::consts::{LN_2, LN_10, LOG2_E, TAU};

use crate::{MinMax, cos2pi, cosines, exp2, exp2m1, kapteyn, log2, log2p1, sinc};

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

/// e^(c₀)'s error from [`exp2`] of c₀ log₂ e, over u: (1 + 0.127) ln 2 log₂ e
/// = 1.127 of |c₀| for the product's rounding and log₂ e's representation,
/// beside exp2's 1 ulp of its result, taken up.
const START: (f64, f64) = (1.2, 2.1);

/// The exponents e of [`tail`]'s radii ρ = 2^s, s = 2ᵉ and 1.5 · 2ᵉ, run from
/// this to [`HIGHEST_RADIUS`]: every k·s is then a binary64 exactly.
const LOWEST_RADIUS: i32 = -24;

/// The last exponent of [`tail`]'s radii.
const HIGHEST_RADIUS: i32 = 8;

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
    let top = passband.at_most(0.5);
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
    cosines::zero_phase(coefficients, turns, 2.0)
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
    let top = passband.at_most(0.5);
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
    let top = passband.at_most(0.5);
    let n = whole_f64(last);
    let (weighted, plain, _) = sums(coefficients);
    let d2 = curvature(coefficients, top, order);
    let omega = TAU * top;
    let count = (omega * (d2 / (2.0 * goal)).sqrt()).ceil().at_least(1.0);
    if count.is_nan() || count > MOST_POINTS {
        return None;
    }
    let points = whole(count);
    let mut largest = 0.0_f64;
    for i in 0..=points {
        let turns = top * (whole_f64_u64(i) / count);
        let error = series(coefficients, turns) - target(turns, order, cap);
        largest = largest.at_least(error.abs());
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
        let goal = half.at_least(floor);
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

/// The taps hₙ, n from 0 to M, of H = exp(c₀ + 2Σₖ cₖ z⁻ᵏ), with the bound
/// of each one's rounding (MATH §10.7).
#[derive(Debug, Clone, PartialEq)]
pub struct Taps {
    /// The taps hₙ as binary64 computes them.
    pub values: Vec<f64>,
    /// eₙ, at least |ĥₙ − hₙ|, hₙ the exact tap of H for the coefficients as
    /// they are.
    pub errors: Vec<f64>,
}

/// The taps hₙ, n from 0 to M = `last`, of H = exp(c₀ + 2Σₖ cₖ z⁻ᵏ) for these
/// coefficients cₖ, k from 0 to N (MATH §10.7), with the bound eₙ of each
/// one's rounding: h₀ = e^(c₀), [`exp2`] of c₀ log₂ e, and
///
/// n hₙ = Σₖ wₖ hₙ₋ₖ, k from 1 to K = min(n, N), wₖ = 2k cₖ,
///
/// from H′ = (ln H)′H, each sum fused term by term from k = 1 and divided by
/// n. Each tap errs by at most
///
/// eₙ = (Σₖ |wₖ| eₙ₋ₖ + γ_{K+2} Σₖ |wₖ| |ĥₙ₋ₖ|)/n,
///
/// the earlier taps' errors carried by the recurrence, and the rounding of its
/// K fused steps, of each wₖ and of the division, γₙ = nu/(1 − nu): the
/// division's u|ĥₙ| is at most u/n of the sum Σₖ |wₖ| |ĥₙ₋ₖ|, which γ_{K+2}
/// holds with the rest; e₀ = (1.2|c₀| + 2.1)u ĥ₀, the exponent's rounding
/// through 2^x's slope and exp2's own. Each eₙ is taken up by 2(K + 4)u of
/// itself, which covers its own rounding.
///
/// `None` where there is no coefficient or one is not finite, or where the
/// memory of the taps and their bounds cannot be had.
#[must_use]
pub fn taps(coefficients: &[f64], last: usize) -> Option<Taps> {
    let mut recurrence = Recurrence::new(coefficients)?;
    while recurrence.taps.values.len() <= last {
        recurrence.next()?;
    }
    Some(recurrence.taps)
}

/// A bound of Σ |hₙ| over n > M = `last`, the taps of H = exp(c₀ + 2Σₖ cₖ z⁻ᵏ)
/// for these coefficients cₖ, k from 0 to N, that a design of M + 1 taps
/// leaves out (MATH §10.7). H is a polynomial's exponential in ζ = z⁻¹, so
/// entire, and by Cauchy's estimate |hₙ| ≤ M(ρ)ρ⁻ⁿ for every ρ > 0, M(ρ) the
/// largest |H| on |ζ| = ρ, at most exp(c₀ + 2Σₖ |cₖ|ρᵏ); so that for ρ > 1
///
/// Σ over n > M of |hₙ| ≤ M(ρ)ρ^(−(M+1))/(1 − 1/ρ).
///
/// The bound is the least of these over ρ = 2^s, s = 2ᵉ and 1.5 · 2ᵉ for e from
/// −24 to 8, so that ρ comes within 2⁻²⁴ of 1, where N is large, and ks and
/// (M + 1)s are exact: each in base 2, log₂ M(ρ) = (c₀ + 2Σₖ |cₖ|2^(ks)) log₂ e
/// from [`exp2`] of ks, and log₂(1 − 1/ρ) = log₂(−[`exp2m1`](−s)), every
/// rounding taken up, and one exp2 at the end. It is +∞ where no radius gives
/// a finite bound, and 0 where there is no coefficient beyond c₀ and M is past
/// the one tap that H then has.
#[must_use]
pub fn tail(coefficients: &[f64], last: usize) -> f64 {
    tail_at(&radii(coefficients), last)
}

/// The response H(e^(2πit)) = Σₙ hₙ e^(−2πint) of these taps hₙ, n from 0 to
/// M, at t = `turns`, as (real, imaginary) parts (MATH §10.7), which the alias
/// metric's output stage takes (MATH §16.1): the real part
/// h₀ + Σ hₙ cos 2πnt by Reinsch's recurrence in one of its two forms, as the
/// halfbands' zero-phase sum is taken (MATH §11.2), and the imaginary part
/// −Σ hₙ sin 2πnt as [`kapteyn::series`] sums it. With A = Σ n|hₙ| and
/// B = Σ|hₙ|, each part is within u(8.8A + 3.5B) + (M + 1)2⁻¹⁰⁷⁴ of its value.
/// With no tap it is 0; it allocates nothing.
#[must_use]
pub fn response(taps: &[f64], turns: f64) -> (f64, f64) {
    let Some(rest) = taps.get(1..) else {
        return (0.0, 0.0);
    };
    (cosines::zero_phase(taps, turns, 1.0), -kapteyn::series(rest, turns))
}

/// Whether `adaa.droop_eq = auto` takes the equaliser (MATH §10.7): where the
/// droop at the passband's edge, b(tₚ) = −r ln sinc tₚ for the order
/// r = `order` and tₚ = `passband` taken as 1/2 where it is above, exceeds the
/// tolerance τ = `tolerance` decibels, both in nepers as [`target`] and
/// [`fit`] take them; with r = 0 the droop is +0, below every tolerance. b is
/// within 5.03ur of its value, and where it lies that close to τ either answer
/// keeps the response within τ to that.
#[must_use]
pub fn needed(passband: f64, order: u32, tolerance: f64) -> bool {
    let boost = 0.0 - (f64::from(order) * LN_2) * log2(sinc(passband.at_most(0.5)));
    boost > tolerance * NEPERS
}

/// What attests the response of an equaliser's taps over the passband
/// (MATH §10.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attest {
    /// The bound of the response's log magnitude's error over the passband,
    /// in nepers: ε − ln(1 − Δe^ε), ε the fit's bound and Δ the taps'
    /// rounding and tail.
    pub bound: f64,
    /// Four times what the taps' rounding alone moves the log magnitude by,
    /// −4 ln(1 − Re^ε), R the rounding's sum: with ε, the response's
    /// floor.
    pub floor: f64,
    /// The goal, the larger of the tolerance in nepers, taken down by 4u, and
    /// ε and the floor.
    pub goal: f64,
}

/// What attests the response of these taps h₀ … hₘ of the fit's series'
/// exponential H, with the bounds of their rounding, for the tolerance
/// τ = `tolerance` decibels (MATH §10.7). On the passband |H| = e^(T̂) is at
/// least e^(−ε), ε the fit's bound, as T̂ ≥ L − ε ≥ −ε, so that taps
/// that differ from H's by Δ in all, the sum R of their rounding bounds and
/// the [`tail`] T of those left out, change its log magnitude by at most
/// −ln(1 − Δe^ε): the bound is ε and that, and the goal the larger of τ
/// in nepers, taken down by 4u, and ε − 4 ln(1 − Re^ε). Δe^ε is
/// formed with e^ε, R and their product taken up, and each logarithm by
/// [`log2p1`], taken up.
///
/// `None` where there is no tap or the taps' rounding alone reaches
/// e^(−ε), so that it attests nothing.
#[must_use]
pub fn attest(fit: &Fit, taps: &Taps, tolerance: f64) -> Option<Attest> {
    attested(fit, taps, tolerance, &radii(&fit.coefficients))
}

/// [`attest`] with the radii of [`tail`] given.
fn attested(fit: &Fit, taps: &Taps, tolerance: f64, radii: &[(f64, f64)]) -> Option<Attest> {
    let last = taps.values.len().checked_sub(1)?;
    let grow = exp2(fit.bound * LOG2_E) * 4.0_f64.mul_add(U, 1.0);
    let rounding = taps.errors.iter().sum::<f64>() * (whole_f64(last) + 2.0).mul_add(2.0 * U, 1.0);
    let own = rounding * grow;
    if own.is_nan() || own >= 1.0 {
        return None;
    }
    let reach = (rounding + tail_at(radii, last)) * grow * 2.0_f64.mul_add(U, 1.0);
    let share = if reach < 1.0 {
        -(LN_2 * log2p1(-reach)) * 4.0_f64.mul_add(U, 1.0)
    } else {
        f64::INFINITY
    };
    let floor = -(4.0 * LN_2 * log2p1(-own)) * 4.0_f64.mul_add(U, 1.0);
    let whole = (tolerance * NEPERS) * 4.0_f64.mul_add(-U, 1.0);
    Some(Attest {
        bound: (fit.bound + share) * 2.0_f64.mul_add(U, 1.0),
        floor,
        goal: whole.at_least(fit.bound + floor),
    })
}

/// The equaliser's design, its fit and its taps, and what attests them
/// (MATH §10.7).
#[derive(Debug, Clone, PartialEq)]
pub struct Design {
    /// Its fit, whose series' exponential the taps are.
    pub fit: Fit,
    /// Its taps h₀ … hₘ, with the bounds of their rounding.
    pub taps: Taps,
    /// What attests its response, whose bound is at most its goal.
    pub attest: Attest,
}

/// The equaliser for the passband tₚ = `passband` cycles per engine sample,
/// taken as 1/2 where it is above, the order r = `order`, the cap C = `cap`
/// decibels and the tolerance τ = `tolerance` decibels (MATH §10.7): the
/// [`fit`] and the first M + 1 [`taps`] of its series' exponential, M the
/// least from 0 at which [`attest`]'s bound is at most its goal. The tail
/// falls as M grows, so that the bound falls toward the rounding's share,
/// which the goal's second term holds, and the loop ends.
///
/// `None` where the fit is `None`, where the taps' rounding alone reaches
/// e^(−ε), or where the memory cannot be had.
#[must_use]
pub fn design(passband: f64, order: u32, cap: f64, tolerance: f64) -> Option<Design> {
    let fit = fit(passband, order, cap, tolerance)?;
    let radii = radii(&fit.coefficients);
    let mut recurrence = Recurrence::new(&fit.coefficients)?;
    loop {
        let attest = attested(&fit, &recurrence.taps, tolerance, &radii)?;
        if attest.bound <= attest.goal {
            return Some(Design {
                fit,
                taps: recurrence.taps,
                attest,
            });
        }
        recurrence.next()?;
    }
}

/// The recurrence of [`taps`], one tap at a time.
struct Recurrence {
    /// wₖ = 2k cₖ, k from 1 to N, as binary64 rounds them.
    weights: Vec<f64>,
    /// The taps and their bounds so far.
    taps: Taps,
}

impl Recurrence {
    /// The recurrence at h₀, or `None` as [`taps`] says.
    fn new(coefficients: &[f64]) -> Option<Self> {
        let first = *coefficients.first()?;
        if !coefficients.iter().all(|c| c.is_finite()) {
            return None;
        }
        let mut weights = Vec::new();
        weights.try_reserve_exact(coefficients.len() - 1).ok()?;
        for (k, &c) in coefficients.iter().enumerate().skip(1) {
            weights.push(2.0 * whole_f64(k) * c);
        }
        let start = exp2(first * LOG2_E);
        let error = START.0.mul_add(first.abs(), START.1) * U * start;
        let mut taps = Taps {
            values: Vec::new(),
            errors: Vec::new(),
        };
        taps.values.try_reserve(1).ok()?;
        taps.errors.try_reserve(1).ok()?;
        taps.values.push(start);
        taps.errors.push(error);
        Some(Self { weights, taps })
    }

    /// The next tap and its bound, or `None` where their memory cannot be had.
    fn next(&mut self) -> Option<()> {
        let n = self.taps.values.len();
        let count = n.min(self.weights.len());
        let (mut sum, mut carried, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
        for (k, &w) in self.weights.iter().take(count).enumerate() {
            let earlier = n - 1 - k;
            sum = w.mul_add(self.taps.values[earlier], sum);
            carried = w.abs().mul_add(self.taps.errors[earlier], carried);
            size = w.abs().mul_add(self.taps.values[earlier].abs(), size);
        }
        let index = whole_f64(n);
        let value = sum / index;
        let steps = (whole_f64(count) + 2.0) * U;
        let gamma = steps / (1.0 - steps);
        let error = gamma.mul_add(size, carried) / index * (whole_f64(count) + 4.0).mul_add(2.0 * U, 1.0);
        self.taps.values.try_reserve(1).ok()?;
        self.taps.errors.try_reserve(1).ok()?;
        self.taps.values.push(value);
        self.taps.errors.push(error);
        Some(())
    }
}

/// For each radius ρ = 2^s of [`tail`], s and log₂ M(ρ) − log₂(1 − 1/ρ), each
/// taken up.
fn radii(coefficients: &[f64]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let Some((&first, rest)) = coefficients.split_first() else {
        return out;
    };
    let terms = whole_f64(rest.len());
    for e in LOWEST_RADIUS..=HIGHEST_RADIUS {
        for factor in [1.0, 1.5] {
            let s = factor * exp2(f64::from(e));
            let mut sum = 0.0_f64;
            for (k, &c) in rest.iter().enumerate() {
                sum = c.abs().mul_add(exp2(whole_f64(k + 1) * s), sum);
            }
            let size = 2.0_f64.mul_add(sum, first.abs());
            let log = 2.0_f64.mul_add(sum, first) * LOG2_E + (terms + 12.0) * U * 2.0 * size;
            let gap = -log2(-exp2m1(-s));
            let held = (log + gap.abs().mul_add(8.0 * U, gap)) * 4.0_f64.mul_add(U, 1.0);
            out.push((s, held));
        }
    }
    out
}

/// [`tail`] from the radii's exponents.
fn tail_at(radii: &[(f64, f64)], last: usize) -> f64 {
    let after = whole_f64(last) + 1.0;
    let mut smallest = f64::INFINITY;
    for &(s, held) in radii {
        let exponent = held - after * s;
        let exponent = exponent + 4.0 * U * (held.abs() + after * s);
        let bound = exp2(exponent) * 4.0_f64.mul_add(U, 1.0);
        if bound < smallest {
            smallest = bound;
        }
    }
    smallest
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
    let largest = values.iter().fold(0.0_f64, |most, value| most.at_least(value.abs()));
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

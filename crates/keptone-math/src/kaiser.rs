// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The decimators' Kaiser-windowed halfbands (docs/MATH.md §11.2), the `fir`
//! form of `resample.filter`: the ideal halfband's taps under a Kaiser window
//! \[KAISER\], whose I₀ is summed from its power series. Here are a stage's
//! taps, Kaiser's estimates of its window and its length, the bound of its
//! stopband by Szegő's inequality, its design for an attenuation and its
//! response, and the cascade of stages from the engine's rate to the host's,
//! with its delay, its response, and the bounds of its response's error,
//! size and slope.

use core::f64::consts::{FRAC_1_PI, LOG2_10, TAU};

use crate::eft::{two_product, two_sum};
use crate::{MinMax, cos2pi, cosines, exp2, log2, products, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// 20 log₁₀ 2⁵³, the attenuation of u, which no bound of a stopband in
/// binary64 attests, the floor being at least 4u: a design asked for more than
/// this starts here, and is the same as one asked for this (MATH §11.2).
pub const ATTESTED: f64 = 319.091_795_403_820_1;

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

/// Kaiser's estimate of the window's β for an attenuation of A = `attenuation`
/// decibels \[KAISER\] (MATH §11.2): 0.1102(A − 8.7) above 50 dB,
/// 0.5842(A − 21)^0.4 + 0.07886(A − 21) from 21 to 50 dB, the power through
/// [`exp2`] and [`log2`], and 0 below 21 dB, as binary64 computes them.
#[must_use]
pub fn beta(attenuation: f64) -> f64 {
    if attenuation > 50.0 {
        0.1102 * (attenuation - 8.7)
    } else if attenuation >= 21.0 {
        let above = attenuation - 21.0;
        0.5842_f64.mul_add(exp2(0.4 * log2(above)), 0.078_86 * above)
    } else {
        0.0
    }
}

/// d of Kaiser's length for an attenuation of A = `attenuation` decibels and a
/// transition of Δ = `transition` cycles per sample \[KAISER\] (MATH §11.2):
/// L = 2d + 1 is the least number one less than a multiple of 4, and at least
/// 3, that is at least (A − 7.95)/(2.285 · 2πΔ) + 1 as binary64 computes it.
/// `None` where that is not a number or L would exceed 2⁶⁴ − 1.
#[must_use]
pub fn half_length(attenuation: f64, transition: f64) -> Option<u64> {
    let length = (attenuation - 7.95) / (2.285 * TAU * transition) + 1.0;
    if length.is_nan() || length > 18_446_744_073_709_549_568.0 {
        return None;
    }
    let least = whole(length.at_least(3.0).ceil());
    Some((least + (7 - least % 4) % 4 - 1) / 2)
}

/// What attests the stopband of a Kaiser-windowed halfband (MATH §11.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bound {
    /// The bound, (M + E)/c, M the largest magnitude at the points: at least
    /// the stopband's largest magnitude, for the taps as they are.
    pub value: f64,
    /// E, which bounds the rounding of each point's sum.
    pub rounding: f64,
    /// c, cos(π/16 + 6.92ud) taken down by 8u, the share of the stopband's
    /// largest magnitude that Szegő's inequality guarantees at the points.
    pub divisor: f64,
}

/// The λ = −4 sin²(θ/2) of the point ψᵢ = iπ/J, i = `index` from 0 to J =
/// `count`, of a stopband whose sin² πp, taken up as [`bound`] takes it, is
/// `stop` (MATH §11.2), as two binary64 whose sum it is, the second 0 where
/// the first holds it. Up to ψᵢ = π/2 it is −4 times sin²(ψᵢ/2), from
/// [`sin2pi`] of the rounded i/(4J), times `stop`, within 6.92u of its value
/// relatively; beyond, −4·`stop` plus 4·`stop` times sin²(ψ′/2), ψ′ = π − ψᵢ =
/// (J − i)π/J, likewise, this second term within 6.92u of its value
/// relatively and the sum carried exactly by a two-sum. Either places the
/// point within 6.92u tan(ψᵢ/2) or 6.92u tan(ψ′/2), at most 6.92u, of iπ/J
/// at every J, the first point and the last exactly; λ in one binary64 would
/// place the points next to ψ = π within 2u/ψ′ only, which grows with J.
/// Where J is below 2⁵³, as [`bound`] takes it, i, J − i and 4J are exact
/// and i/(4J) is rounded once.
#[must_use]
pub fn point(index: u64, count: u64, stop: f64) -> (f64, f64) {
    let quarter = whole_f64(u128::from(count) * 4);
    if u128::from(index) * 2 <= u128::from(count) {
        let s = sin2pi(whole_f64(u128::from(index)) / quarter);
        (-4.0 * (s * s * stop), 0.0)
    } else {
        let s = sin2pi(whole_f64(u128::from(count.saturating_sub(index))) / quarter);
        two_sum(-4.0 * stop, 4.0 * (s * s * stop))
    }
}

/// The bound of the stopband of the halfband of these taps hₙ, n from 0 to
/// d, whose passband is p = `passband` cycles per input sample (MATH §11.2). With θ =
/// π − ω the stopband is θ in [0, 2πp], where the response is Σ cₖ cos kθ,
/// c₀ = h₀ and cₖ = 2(−1)ᵏhₖ, and sin(θ/2) = sin(ψ/2) sin πp makes it a
/// cosine polynomial H̃(ψ) of degree d on [0, π], whose largest magnitude is
/// the stopband's; by Szegő's inequality \[SZEGO\] that magnitude times
/// cos(dρ) is reached at a point within ρ < π/(2d) of every ψ.
///
/// The points are ψᵢ = iπ/J, i from 0 to J = 8d. sin² πp, from [`sin2pi`]
/// of p/2 within 3.92u, is taken up by 8u, so that the points' interval of θ
/// holds the stopband. Each point's λ is [`point`]'s, which places it within
/// 6.92u of iπ/J at every d. Each H̃(ψᵢ) is summed by Reinsch's modification
/// of Clenshaw's recurrence from λ, as `kapteyn::series` sums its sines: δₖ =
/// λbₖ₊₁ + cₖ + δₖ₊₁ and bₖ = δₖ + bₖ₊₁ from k = d down to 1, b and δ 0
/// above d, and H̃ = (λ/2)b₁ + (c₀ + δ₁), λ's second binary64, where it has
/// one, entering each step by a fused product of its own, which rounds each
/// cₖ once more. With A = Σ k|cₖ| and B = Σ|cₖ|, the steps' roundings reach
/// the sum through the recurrence's solutions, cos kθ and its differences, of
/// sizes at most 1 and 2 sin(θ/2), with θ at most π/2, at most u((2 + 2√2)A +
/// (3 + √2)B) as the exact bₖ and δₖ bound them; the errors that the computed
/// ones carry into the later steps' roundings grow that by the factor
/// 1/(1 − (2 + 2√2)(d + 1)u) at most, and A and B as binary64 sums them lie
/// within a factor 1/(1 − (d + 2)u) of themselves, so that E = (u(4.9A +
/// 4.5B) + (d + 1)2⁻¹⁰⁷³)(1 + 2w), w = (6d + 8)u, bounds the sum's error, the
/// steps that underflow among it, while w is at most 1/2, as
/// `scripts/rounding_bounds.py` derives. So the bound (M + E)/c, M the
/// largest magnitude at the points and c = cos(π/16 + 6.92ud) taken down by
/// 8u below [`cos2pi`]'s error, is at least the stopband's largest magnitude
/// for the taps as they are, and at most 2 % (0.17 dB) above it but for E
/// where d is below 2·10¹²; it is rounded up by its own operations' errors.
/// Where a rounding of sin² πp, of a point's λ or of its second term
/// underflows, it moves sin²(θ/2) by at most 2⁻¹⁰⁷³, θ by at most 2⁻⁵³⁵ and
/// the sum by at most 2⁻⁵³⁵A, which E's coefficients rounded up cover. Its
/// work grows as 8d², the points' count times the taps'.
///
/// `None` where there is no tap but h₀, where a tap is not finite, where p is
/// not in (0, 1/4), or where w passes 1/2, d above 7.5·10¹⁴, beyond which
/// binary64 bounds no such sum by this analysis: the taps alone would take
/// 6·10¹⁵ bytes there, and the bound 4.5·10³⁰ steps. It allocates nothing.
#[must_use]
pub fn bound(taps: &[f64], passband: f64) -> Option<Bound> {
    let half = u64::try_from(taps.len().checked_sub(1)?).ok()?;
    if half == 0 || !(passband > 0.0 && passband < 0.25) {
        return None;
    }
    if !taps.iter().all(|h| h.is_finite()) {
        return None;
    }
    let d = whole_f64(u128::from(half));
    let sine = sin2pi(0.5 * passband);
    let stop = (sine * sine) * 8.0_f64.mul_add(U, 1.0);
    let divisor = cos2pi((6.92 * U * d) / TAU + 1.0 / 32.0) * 8.0_f64.mul_add(-U, 1.0);
    let growth = 6.0_f64.mul_add(d, 8.0) * U;
    if !(divisor > 0.0 && growth <= 0.5) {
        return None;
    }
    let (mut weighted, mut sum) = (0.0_f64, 0.0_f64);
    for (k, &h) in (0_u64..).zip(taps) {
        let magnitude = if k == 0 { h.abs() } else { 2.0 * h.abs() };
        weighted += whole_f64(u128::from(k)) * magnitude;
        sum += magnitude;
    }
    let rounding =
        U.mul_add(4.9_f64.mul_add(weighted, 4.5 * sum), (d + 1.0) * f64::from_bits(2)) * 2.0_f64.mul_add(growth, 1.0);
    let points = half.checked_mul(8)?;
    let mut largest = 0.0_f64;
    for i in 0..=points {
        let (high, low) = point(i, points, stop);
        let value = if low == 0.0 {
            cosines::sum(taps, high, true, 2.0)
        } else {
            cosines::sum_split(taps, (high, low), true, 2.0)
        };
        largest = largest.at_least(value.abs());
    }
    let value = (largest + rounding) / divisor * 4.0_f64.mul_add(U, 1.0);
    value.is_finite().then_some(Bound {
        value,
        rounding,
        divisor,
    })
}

/// A stage's design (MATH §11.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Design {
    /// Its taps hₙ, n from 0 to d.
    pub taps: Vec<f64>,
    /// Its design attenuation, the decibels for which Kaiser's estimates gave
    /// it.
    pub attenuation: f64,
    /// Its window's β, Kaiser's estimate for its design attenuation.
    pub beta: f64,
    /// Its stopband's [`bound`].
    pub bound: f64,
    /// Its floor: four times the bound's E and what the taps' rounding can
    /// change of the response, (5|β| + 6.3)u times the sum of 2|hₙ| over
    /// n ≥ 1, over the bound's divisor.
    pub floor: f64,
}

/// The design of the stage whose passband is p = `passband` cycles per input
/// sample for an attenuation of A = `attenuation` decibels (MATH §11.2): the
/// taps of Kaiser's estimates for a design attenuation that starts at A, or,
/// where 10^(−A/20) lies below the floor of the design for A, or for
/// [`ATTESTED`] where A is above it, at that floor's attenuation, and rises by
/// 1 dB at a time until the bound is at most 10^(−A/20), or the floor where
/// that is larger. Where A asks for more than the floor, the design is so the
/// first from the floor's attenuation up that reaches its floor.
///
/// `None` where p is not in (0, 1/4), where A is not above 0, or where a
/// design on the way has no taps or no bound.
#[must_use]
pub fn design(passband: f64, attenuation: f64) -> Option<Design> {
    if !(passband > 0.0 && passband < 0.25 && attenuation > 0.0) {
        return None;
    }
    let transition = 0.5 - 2.0 * passband;
    let target = exp2(-(attenuation * LOG2_10) / 20.0);
    let mut current = stage(passband, transition, attenuation.at_most(ATTESTED))?;
    if target < current.floor {
        let start = -(20.0 / LOG2_10) * log2(current.floor);
        current = stage(passband, transition, start)?;
    }
    while current.bound > target.at_least(current.floor) {
        current = stage(passband, transition, current.attenuation + 1.0)?;
    }
    Some(current)
}

/// The response H(z) = Σ hₙz⁻⁽ⁿ⁺ᵈ⁾ of the Kaiser-windowed halfband of these taps
/// hₙ, n from 0 to d, at z = e^(2πit), t = `turns` cycles per input sample, as
/// (real, imaginary) parts: e^(−2πitd) times its zero-phase response
/// Σ cₖ cos 2πkt, c₀ = h₀ and cₖ = 2hₖ (MATH §11.2), which the alias metric's
/// output stage takes (MATH §16.1). t is reduced exactly to r in [−1/2, 1/2];
/// where |r| ≤ 1/4 the sum is Reinsch's recurrence from λ = −4 sin² πr, as
/// [`bound`] sums it, and elsewhere from λ = −4 cos² πr for the coefficients
/// (−1)ᵏcₖ, the same at 1/2 − |r|; and the phase r·d is taken modulo 1
/// exactly through a two-product, rounded once. With A = Σ k|cₖ| and
/// B = Σ|cₖ|, the zero-phase response is within u(8.8A + 3.5B) of its value,
/// the 3.92u of λ counting now as a change of the frequency, of 3.92u tan(πr)
/// at most; the phase's rounding, at most πu of an angle, [`cos2pi`]'s and
/// [`sin2pi`]'s 1.46u and the two products add 5.6u|H|, as
/// `scripts/rounding_bounds.py` computes. With no tap it is 0; it allocates
/// nothing.
#[must_use]
pub fn response(taps: &[f64], turns: f64) -> (f64, f64) {
    let Some(last) = taps.len().checked_sub(1) else {
        return (0.0, 0.0);
    };
    let zero_phase = cosines::zero_phase(taps, turns, 2.0);
    let r = turns - turns.round_ties_even();
    let (high, low) = two_product(r, whole_f64(u128::try_from(last).unwrap_or(u128::MAX)));
    let phase = (high - high.round_ties_even()) + low;
    (zero_phase * cos2pi(phase), -(zero_phase * sin2pi(phase)))
}

/// A cascade of Kaiser-windowed halfband stages decimating by 2ᵐ from the
/// engine's rate to the host's (MATH §11.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Cascade {
    /// Each stage's design, from the engine's rate down: stage j, from 1,
    /// takes its input at 2^(m−j+1) times the host's rate.
    pub stages: Vec<Design>,
    /// The cascade's delay in host samples, the same at every frequency: each
    /// stage's d over 2^(m−j+1), summed from stage 1, exact for m up to 30.
    pub delay: f64,
}

impl Cascade {
    /// The cascade's response at t = `turns` cycles per host sample, the
    /// decimators' response that the alias metric takes (MATH §16.1): the
    /// product of its stages' [`response`]s from its last stage, stage j at
    /// t/2^(m−j+1) cycles per its input sample, as (real, imaginary) parts, 1
    /// where there is no stage, the first stage's response taken as it is and
    /// each later one multiplied in by a fused product; [`Cascade::bound`]
    /// bounds its error. It allocates nothing.
    #[must_use]
    pub fn response(&self, turns: f64) -> (f64, f64) {
        let mut out = (1.0_f64, 0.0_f64);
        let mut scale = 0.5;
        for stage in self.stages.iter().rev() {
            let h = response(&stage.taps, turns * scale);
            out = (out.0.mul_add(h.0, -(out.1 * h.1)), out.0.mul_add(h.1, out.1 * h.0));
            scale *= 0.5;
        }
        out
    }

    /// A bound of the error of [`Cascade::response`] at t = `turns` (MATH
    /// §11.2): with each stage's response Ĥⱼ as computed, its bound bⱼ,
    /// u(8.8A + 3.5B) + 5.6u|H| as [`response`] has it, |H| at most |Ĥⱼ| and the
    /// bound's first terms, and Mⱼ = |Ĥⱼ| + bⱼ, at least |Ĥⱼ| and |Hⱼ|, which a
    /// stage's ripple may raise above 1, the m stages' product is within
    /// ΠMⱼ(Σbⱼ/Mⱼ + (m − 1)p)(1 + 2mp), p = (2 + u)u a fused product's error,
    /// raised by 2(4m + 8)u of itself for the bound's own roundings: 0 with no
    /// stage, +∞ where the bound is not finite or that raise passes 1/4. It
    /// allocates nothing.
    #[must_use]
    pub fn bound(&self, turns: f64) -> f64 {
        let mut scale = 0.5;
        products::bound(self.stages.iter().rev().map(|stage| {
            let h = response(&stage.taps, turns * scale);
            scale *= 0.5;
            (h, response_bound(&stage.taps, h))
        }))
    }

    /// A bound of the response's size at every frequency (MATH §11.2): the
    /// product of the stages' B = Σ|cₖ|, each stage e^(−2πitd)Σcₖ cos 2πkt
    /// at most B in size, c₀ = h₀ and cₖ = 2hₖ. Computed in binary64, of
    /// nonnegative quantities, it is raised by 2cu of itself, c = 8 + Σ(2L +
    /// 8), L the count of a stage's taps, for its own roundings. 1 with no
    /// stage; +∞ where the bound is not finite or 2cu passes 1/4. It allocates
    /// nothing.
    #[must_use]
    pub fn peak(&self) -> f64 {
        if self.stages.is_empty() {
            return 1.0;
        }
        let product = self
            .stages
            .iter()
            .fold(1.0_f64, |product, stage| product * sums(&stage.taps).1);
        products::raised(product, self.count())
    }

    /// A bound of the size of the response's derivative in t, |dH/dt| a turn,
    /// at every frequency (MATH §11.2), so that the response at a frequency
    /// rounded by δ lies within δ times it of the response at the frequency
    /// itself: each stage e^(−2πitd)Σcₖ cos 2πkt at most B = Σ|cₖ| in size and
    /// its derivative at most 2π(A + dB) a turn at its input, A = Σk|cₖ|, so
    /// that the cascade's is Σ 2^(−(m−j+1))·2π(Aⱼ + dⱼBⱼ)·Π_(i≠j) Bᵢ, stage j's
    /// frequency the host's over 2^(m−j+1). Computed in binary64, of
    /// nonnegative quantities, it is raised by 2cu of itself, c = 8 + Σ(2L +
    /// 8), L the count of a stage's taps, for its own roundings; where a
    /// stage's frequency underflows, its term moves by at most 2⁻¹⁰⁷⁴, far
    /// below that raise. 0 with no stage; +∞ where the bound is not finite or
    /// 2cu passes 1/4. It allocates nothing.
    #[must_use]
    pub fn slope(&self) -> f64 {
        let (mut total, mut scale) = (0.0_f64, 0.5_f64);
        for (j, stage) in self.stages.iter().enumerate().rev() {
            let (moments, sizes) = sums(&stage.taps);
            let half = whole_f64(u128::try_from(stage.taps.len().saturating_sub(1)).unwrap_or(u128::MAX));
            let others = self
                .stages
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != j)
                .fold(1.0_f64, |product, (_, other)| product * sums(&other.taps).1);
            total = (scale * TAU * half.mul_add(sizes, moments)).mul_add(others, total);
            scale *= 0.5;
        }
        products::raised(total, self.count())
    }

    /// The count of roundings for which [`Cascade::peak`] and
    /// [`Cascade::slope`] are raised, 8 + Σ(2L + 8), L a stage's taps.
    fn count(&self) -> f64 {
        self.stages.iter().fold(8.0, |count, stage| {
            count + 2.0_f64.mul_add(whole_f64(u128::try_from(stage.taps.len()).unwrap_or(u128::MAX)), 8.0)
        })
    }
}

/// A = Σk|cₖ| and B = Σ|cₖ| of these taps, c₀ = h₀ and cₖ = 2hₖ, each summed
/// from k = 0, A by fused steps.
fn sums(taps: &[f64]) -> (f64, f64) {
    taps.iter().enumerate().fold((0.0_f64, 0.0_f64), |(a, b), (k, &tap)| {
        let c = if k == 0 { tap.abs() } else { 2.0 * tap.abs() };
        (whole_f64(u128::try_from(k).unwrap_or(u128::MAX)).mul_add(c, a), b + c)
    })
}

/// [`response`]'s bound for these taps at a response Ĥ as computed:
/// u(8.8A + 3.5B) + 5.6u|H|, A = Σ k|cₖ| and B = Σ|cₖ|, c₀ = h₀ and
/// cₖ = 2hₖ, as `scripts/rounding_bounds.py` computes it; |H| taken at most
/// |re| + |im| of Ĥ and the first terms, A and B raised by (d + 2)u for their
/// sums' roundings.
fn response_bound(taps: &[f64], h: (f64, f64)) -> f64 {
    let (moments, sizes) = sums(taps);
    let raise = whole_f64(u128::try_from(taps.len()).unwrap_or(u128::MAX)).mul_add(U, 1.0 + U);
    let zero_phase = U * 8.8_f64.mul_add(moments, 3.5 * sizes) * raise;
    zero_phase + 5.6 * U * (h.0.abs() + h.1.abs() + zero_phase)
}

/// The cascade of m = `stages` Kaiser-windowed halfbands from 2ᵐfₛ to fₛ, fₛ =
/// `host_rate`, each passing [0, fₚ], fₚ = `passband`, and stopping the band
/// that its decimation folds onto it by A = `attenuation` decibels (MATH
/// §11.2): stage j's passband is fₚ/Rⱼ cycles per input sample, Rⱼ =
/// 2^(m−j+1)fₛ, and its taps are its [`design`]. With no stage the cascade is
/// empty and its delay 0.
///
/// `None` where a stage's passband is not in (0, 1/4) of its rate, as a
/// passband at or above fₛ/2 is where m is at least 1, which MATH refuses, or
/// where a design or its memory cannot be had.
#[must_use]
pub fn cascade(host_rate: f64, stages: u32, passband: f64, attenuation: f64) -> Option<Cascade> {
    let mut out = Cascade {
        stages: Vec::new(),
        delay: 0.0,
    };
    out.stages.try_reserve_exact(usize::try_from(stages).ok()?).ok()?;
    for j in 1..=stages {
        let ratio = exp2(f64::from(stages - j + 1));
        let stage = design(passband / (host_rate * ratio), attenuation)?;
        let half = u128::try_from(stage.taps.len() - 1).unwrap_or(u128::MAX);
        out.delay += whole_f64(half) / ratio;
        out.stages.push(stage);
    }
    Some(out)
}

/// The design of Kaiser's estimates for the design attenuation `attenuation`,
/// with its bound and its floor.
fn stage(passband: f64, transition: f64, attenuation: f64) -> Option<Design> {
    let beta = beta(attenuation);
    let half = half_length(attenuation, transition)?;
    let taps = taps(half, beta)?;
    let attest = bound(&taps, passband)?;
    let weight: f64 = taps.iter().skip(1).map(|h| 2.0 * h.abs()).sum();
    let changed = 5.0_f64.mul_add(beta.abs(), 6.3) * U * weight + whole_f64(u128::from(half)) * f64::from_bits(4);
    let floor = 4.0 * (attest.rounding + changed) / attest.divisor;
    Some(Design {
        taps,
        attenuation,
        beta,
        bound: attest.value,
        floor,
    })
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

/// A whole number as binary64, rounded where it is beyond 2⁵³.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
fn whole_f64(value: u128) -> f64 {
    value as f64
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! Antiderivative antialiasing of the sine of a phase (docs/MATH.md §10): the
//! average of sin 2πx over one sample, x moving linearly between samples, in
//! the closed forms of the first order \[PARKER-ADAA\] and the second, by
//! Bilbao's divided difference \[BILBAO-ADAA\] and by the triangular kernel;
//! the average over a part of a sample, where a jump splits it (MATH §10.9);
//! and a sample's box and slope for a feedback stage's delay-free solution,
//! sin Θ with Θ − β sin Θ = Φ (MATH §10.8).
//!
//! The inputs are the phase at the previous sample, x = xₙ₋₁ in turns, and the
//! increments of the phase over the sample and over the one before it,
//! Δₙ = xₙ − xₙ₋₁ and Δₙ₋₁ = xₙ₋₁ − xₙ₋₂, which the engine computes directly
//! (MATH §10.1). Both functions first reduce x exactly to r = x − round(x),
//! |r| ≤ 1/2, so that their errors do not grow with |x|. The bounds are
//! absolute, an output being an average of a sine, at most 1 in size, and u is
//! 2⁻⁵³; `scripts/rounding_bounds.py` computes their constants from the bounds
//! of sin2pi, cos2pi, sinc and sinc′.

use core::f64::consts::{PI, TAU};

use crate::kepler;
use crate::sinc::{sinc, sinc_derivatives, sinc_prime};
use crate::trig::{cos2pi, sin2pi};

/// 2⁵², from which every binary64 is an integer.
const INTEGERS_FROM: f64 = 4_503_599_627_370_496.0;

/// 2⁻¹⁰ turns, the default of `adaa.tau2` (MATH §17): below it in
/// |xₙ − xₙ₋₂|, [`second_order`] takes its expansion.
pub const DEFAULT_TAU2: f64 = 0.000_976_562_5;

/// ADAA-1 (MATH §10.2): ∫₀¹ sin 2π(x + τΔ) dτ = sinc(Δ) sin 2π(x + Δ/2), with
/// x = xₙ₋₁ and Δ = Δₙ, within 9 · 2⁻⁵³ absolute.
///
/// The midpoint r + Δ/2 rounds once, by at most u/2 where |Δ| < 1, and the
/// sine moves by at most 2π that far; sinc's relative error is below 2.46u,
/// sin2pi's below 1.46u, and the product rounds once: error ≤ πu + 4.92u =
/// 8.06u where |Δ| < 1. From |Δ| = 1 on, |sinc Δ| ≤ 1/(π|Δ|) shrinks both
/// parts, to at most 2.4u. Δ = 0 gives sin2pi(x).
#[must_use]
pub fn first_order(x: f64, delta: f64) -> f64 {
    let r = x - x.round_ties_even();
    sinc(delta) * sin2pi(0.5_f64.mul_add(delta, r))
}

/// ADAA-2 (MATH §10.3): twice the second divided difference of
/// F₂(x) = −sin(2πx)/(4π²) at xₙ = x + Δ, xₙ₋₁ = x and xₙ₋₂ = x − Δ′, with
/// Δ = Δₙ, Δ′ = Δₙ₋₁ and `tau2` the setting `adaa.tau2`, above 0 and at most
/// 1/4 (MATH §17); within max(4.81u/τ₂ + 4.35u, 0.271τ₂⁴ + 14u) absolute,
/// 5.5 · 10⁻¹³ for the default, [`DEFAULT_TAU2`], and finite for every finite
/// input.
///
/// h = Δ + Δ′ is held as its half, 0.5Δ + 0.5Δ′, which above the subnormals
/// is exactly half of h as binary64 rounds it, and which stays within binary64
/// where Δ and Δ′ lie near its largest number with the same sign (MATH §0.5).
///
/// Where h is at least τ₂ in size, the quotient of the difference of the two
/// first differences, each −cos π(a + b) sinc(a − b)/(2π) in closed form, by
/// πh, taken as the difference over h/2 and then over 2π, so that no
/// intermediate leaves binary64 either. The difference cancels as h shrinks:
/// the products in it are within 4.92u and 3.92u of their values, and 2π · u/2
/// each for the roundings of their arguments, 15.11u in all, which the
/// division by πh turns into 4.81u/|h|; with the roundings of h, 2π, the two
/// divisions and the difference, error ≤ 4.81u/|h| + 4.35u, largest at
/// |h| = τ₂, 5.47 · 10⁻¹³ for the default.
///
/// Below τ₂, the expansion about a = (xₙ + xₙ₋₂)/2 and b = xₙ₋₁ of MATH §10.3,
/// 2∂ₐF₂[a, b] + (h²/12) ∂ₐ³F₂[a, b]. Its remainder is at most
/// h⁴ (2π)⁴/5760 ≤ 0.271h⁴, as ∂ₐ⁵F₂[a, b] is the mean of t⁵ F₂⁽⁶⁾ over t in
/// [0, 1] and |F₂⁽⁶⁾| ≤ (2π)⁴, and its evaluation rounds by at most 14u, as the
/// comment on the private function that evaluates it shows: error ≤
/// 0.271τ₂⁴ + 14u, 2.48 · 10⁻¹³ for the default. h = 0 takes the expansion
/// whatever τ₂ is, and three equal points, Δ = Δ′ = 0, give sin2pi(x).
#[must_use]
pub fn second_order(x: f64, delta: f64, previous: f64, tau2: f64) -> f64 {
    let r = x - x.round_ties_even();
    let half = 0.5 * delta + 0.5 * previous;
    if half.abs() < 0.5 * tau2 || half == 0.0 {
        return expansion(r, delta, previous, 2.0 * half);
    }
    let later = cos2pi(0.5_f64.mul_add(delta, r)) * sinc(delta);
    let numerator = cos2pi((-0.5_f64).mul_add(previous, r)).mul_add(sinc(previous), -later);
    numerator / half / TAU
}

/// ADAA-2 by the triangular kernel (MATH §10.3): the tent of two samples about
/// xₙ₋₁ = x, ∫₋₁¹ (1 − |t|) sin 2πx(t) dt with x linear on each side, in
/// closed form,
///
/// ½(sinc Δ′ sin 2πm′ + sinc Δ sin 2πm) + (cos 2πm sinc′Δ − cos 2πm′ sinc′Δ′)/(2π),
///
/// with r the reduced x, m = r + Δ/2 and m′ = r − Δ′/2, Δ = Δₙ and Δ′ = Δₙ₋₁:
/// [`tent`] of the two [`side`]s, within 13.3u absolute (1.5 · 10⁻¹⁵) as
/// [`tent`] says, and finite for every finite input. A still phase,
/// Δ = Δ′ = 0, gives sin2pi(x).
#[must_use]
pub fn triangular(x: f64, delta: f64, previous: f64) -> f64 {
    let r = x - x.round_ties_even();
    tent(
        side(0.5_f64.mul_add(delta, r), delta),
        side((-0.5_f64).mul_add(previous, r), previous),
    )
}

/// One side of the triangular kernel, the sample on which the phase moves by
/// Δ about its midpoint m (MATH §10.3): its box sinc Δ sin 2πm, ADAA-1's
/// average over it, and its slope cos 2πm sinc′Δ, which the tent's weights
/// take. The engine computes each sample's side once, the later side of one
/// sample being the earlier of the next.
#[must_use]
pub fn side(midpoint: f64, delta: f64) -> (f64, f64) {
    (sinc(delta) * sin2pi(midpoint), cos2pi(midpoint) * sinc_prime(delta))
}

/// The triangular kernel from its later and its earlier [`side`], each a box
/// and a slope: ½(later box + earlier box) + (later slope − earlier slope)/(2π)
/// (MATH §10.3).
///
/// Where each side's midpoint has been rounded once from its exact value, the
/// result is within 13.3u absolute of the kernel. Each side errs by at most
/// 5.11u of it, at |Δ| = 1/2: the rounding of its midpoint, which moves the
/// sine and cosine by at most 2π times half an ulp of m; sinc's relative 2.46u,
/// sin2pi's and cos2pi's 1.46u, sinc′'s two ulp below 1/2 and 9 · 2⁻⁵³
/// absolute from 1/2 on; and the products. The sum of the boxes, the
/// difference of the slopes, the division by 2π and the fused step that adds
/// them round by at most 3.03u more. Beyond |Δ| = 64, sinc and sinc′ shrink as
/// 1/|Δ| while the midpoint's rounding grows as |Δ|, so that their product,
/// and the error, stay below the bound; `scripts/rounding_bounds.py` computes
/// the constants.
#[must_use]
pub fn tent(later: (f64, f64), earlier: (f64, f64)) -> f64 {
    0.5_f64.mul_add(later.0 + earlier.0, (later.1 - earlier.1) / TAU)
}

/// A part of a sample (MATH §10.9): the integral over a part of length L of
/// (w + γs) sin 2π(m + sδ/L), s running over [−L/2, L/2] from the part's
/// midpoint, in closed form,
///
/// L(w sinc δ sin 2πm − γL cos 2πm sinc′δ/(2π)),
///
/// with m = `midpoint`, the phase at the part's midpoint, δ = `increment`, the
/// phase's increment over the part, L = `length`, w = `weight`, the kernel's
/// weight at the midpoint, and γ = `slope`, the weight's slope over the
/// sample: w = 1 and γ = 0 for ADAA-1's box, w = ½ and γ = −1 for the later
/// side of the triangular kernel and γ = 1 for the earlier. The inputs taken
/// as exact, within u|L|(7.92|w| + 3.11|γL|) absolute: the box's three factors,
/// sinc's relative 2.46u and sin2pi's 1.46u; the slope's four factors and the
/// division by 2π, cos2pi's 1.46u and sinc′'s error; and the difference and
/// the product by L, as `scripts/rounding_bounds.py` computes them. Finite for
/// every finite m and δ where L, w and γ are at most 1 in size.
#[must_use]
pub fn part(midpoint: f64, increment: f64, length: f64, weight: f64, slope: f64) -> f64 {
    let average = weight * sinc(increment) * sin2pi(midpoint);
    let correction = slope * length * cos2pi(midpoint) * sinc_prime(increment) / TAU;
    length * (average - correction)
}

/// A sample's box and slope for a feedback stage's delay-free solution,
/// sin Θ with Θ − β sin Θ = Φ, Φ linear over the sample (MATH §10.8): with σ
/// and δ the half-sum and the half-difference of the sample's two Θs, in
/// turns `midpoint` = σ/(2π) and `increment` = 2δ/(2π), unwrapped, S(z) =
/// sin z/z and D = 1 − β cos σ S(δ),
///
/// B = S(δ)(sin σ − (β/2) sin 2σ cos δ)/D, the average of sin Θ over the
/// sample, ADAA-1's, and
///
/// C = (π/(2D²))(2 cos σ S′(δ) − β cos 2σ S′(2δ) + β(1 − S(2δ))/δ
/// − (β²/2) S(δ)² sin δ (cos σ + cos 3σ/3)),
///
/// for which ½B + C/(2π) and ½B − C/(2π) are the integrals over the sample of
/// 1 − t and of t times sin Θ, t its time from its start: so [`tent`] of two
/// such sides is the triangular kernel of the stage; and a part of a sample,
/// of length L, on which the kernel weighs by w at its middle and its weight
/// moves by γ a sample, contributes L(wB − γL·C/(2π)), B and C of the part's
/// own two Θs, as [`part`] does for a plain operator. At β = 0 they are
/// [`side`]'s, bit for bit.
///
/// In turns S(δ) is sinc of the increment u and S′(δ) its sinc′ over π, and
/// (1 − S(2δ))/(2δ/π) = (1 − sinc 2u)/(2u), which cancels as u shrinks, is
/// u·Q(u²)/(4π) below a quarter turn, Q(τ²) = (2πτ − sin 2πτ)/τ³ the
/// polynomial of the Kepler solver's cusp; above, 1 − sinc 2u is far from 0.
/// Every factor is bounded and none cancels, so that the box is within
/// u(5.92 + 9.10|β|)/D + 2u absolute and the slope within
/// u(12.2 + 44.8|β| + 13.0β²)/D² + 6.3u, as `scripts/rounding_bounds.py`
/// computes them from the bounds of sin2pi, cos2pi, sinc and sinc′; D is at
/// least 1 − |β|, and the bounds grow as it shrinks, as the solution's own
/// sensitivity does near the cusp. β is to lie below 1 in size, as the
/// delay-free solution's does.
#[must_use]
pub fn kepler_side(midpoint: f64, increment: f64, beta: f64) -> (f64, f64) {
    let r = midpoint - midpoint.round_ties_even();
    let u = increment;
    if beta == 0.0 {
        return side(r, u);
    }
    let (s0, s1) = (sinc(u), sinc_prime(u));
    // From 2⁵² on, twice the increment is an even integer, where sinc is 0 and
    // sinc′ is 1/(2u): it is not formed, as near binary64's largest number it
    // would leave binary64 (MATH §0.5).
    let (s0_double, s1_double) = if u.abs() < INTEGERS_FROM {
        (sinc(2.0 * u), sinc_prime(2.0 * u))
    } else {
        (0.0, 0.5 / u)
    };
    let (sine, cosine) = (sin2pi(r), cos2pi(r));
    let (sine_double, cosine_double) = (sin2pi(2.0 * r), cos2pi(2.0 * r));
    let cosine_triple = cos2pi(3.0 * r);
    let (half_sine, half_cosine) = (sin2pi(0.5 * u), cos2pi(0.5 * u));
    let d = (-beta * cosine).mul_add(s0, 1.0);
    let average = s0 * (-0.5 * beta * sine_double).mul_add(half_cosine, sine) / d;
    let lean = if u.abs() < kepler::CUSP_BELOW {
        0.25 * u * kepler::excess_over_cube(u) / PI
    } else {
        0.5 * ((1.0 - s0_double) / u)
    };
    let quadratic = 0.25 * PI * beta * beta * s0 * s0 * half_sine * cosine_triple.mul_add(1.0 / 3.0, cosine);
    let numerator = cosine.mul_add(
        s1,
        beta.mul_add(lean, (-0.5 * beta * cosine_double).mul_add(s1_double, -quadratic)),
    );
    (average, numerator / (d * d))
}

/// The expansion of ADAA-2 for small h, in r, Δ and Δ′ (MATH §10.3). With
/// d = a − b = (Δ − Δ′)/2 and a + b = 2x + d, so that sin π(a + b) is
/// sin 2πm for m = r + d/2, d formed as 0.5Δ − 0.5Δ′ and d/2 as
/// 0.25Δ − 0.25Δ′, which above the subnormals are exactly a half and a quarter
/// of Δ − Δ′ as binary64 rounds it, and which stay within binary64 where Δ and
/// Δ′ lie near its largest number with opposite signs (MATH §0.5),
///
/// - 2∂ₐF₂ = sin 2πm · sinc d − cos 2πm · sinc′ d/π, and
/// - ∂ₐ³F₂ = sin 2πm · (3/2 · sinc″ d − π²/2 · sinc d)
///   + cos 2πm · (3π/2 · sinc′ d − sinc‴ d/(2π)),
///
/// as `scripts/adaa_derivatives.py` derives them. The first term rounds by at
/// most 13.62u, over all d, of which at most 2.92u comes from Δ − Δ′, which d
/// and m share and which rounds by u|d|; 3.60u from the rounding of m; 1.67u
/// from the sine and cosine; 2.46u from sinc; 2.81u from sinc′; and 2.0u from
/// the operations. The second term is below π²h²/12 < 0.823h² in size, and its
/// errors, below 10⁻¹³ h², are negligible.
fn expansion(r: f64, delta: f64, previous: f64, h: f64) -> f64 {
    let d = 0.5 * delta - 0.5 * previous;
    let m = r + (0.25 * delta - 0.25 * previous);
    let (sine, cosine) = (sin2pi(m), cos2pi(m));
    let (s0, s1, s2, s3) = sinc_derivatives(d);
    let first = sine.mul_add(s0, -(cosine * s1) / PI);
    let sine_part = 1.5_f64.mul_add(s2, -0.5 * PI * PI * s0);
    let cosine_part = (1.5 * PI).mul_add(s1, -s3 / (2.0 * PI));
    let third = sine.mul_add(sine_part, cosine * cosine_part);
    (h * h / 12.0).mul_add(third, first)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_TAU2, first_order, kepler_side, part, second_order, triangular};
    use crate::sin2pi;

    #[test]
    fn a_still_phase_gives_its_sine() {
        for x in [0.0, 0.1, 0.25, -0.3, 0.5, 0.75, 12.375, -1.0e6 - 0.125] {
            let sine = sin2pi(x);
            assert_eq!(first_order(x, 0.0), sine, "first_order({x}, 0)");
            assert_eq!(second_order(x, 0.0, 0.0, DEFAULT_TAU2), sine, "second_order({x}, 0, 0)");
            assert_eq!(
                second_order(x, 0.0, 0.0, 0.0),
                sine,
                "second_order({x}, 0, 0) with tau2 = 0"
            );
        }
    }

    #[test]
    fn non_finite_inputs_give_nan() {
        assert!(first_order(f64::NAN, 0.1).is_nan() && first_order(f64::INFINITY, 0.1).is_nan());
        assert!(second_order(0.1, f64::NAN, 0.1, DEFAULT_TAU2).is_nan());
        assert!(second_order(f64::INFINITY, 0.1, 0.1, DEFAULT_TAU2).is_nan());
    }

    /// `SplitMix64`'s next output (MATH §6.3).
    fn next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (*state ^ (*state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A finite binary64 of either sign, its bits drawn evenly, or one of the
    /// extremes.
    fn finite(state: &mut u64) -> f64 {
        let bits = next(state);
        match bits % 8 {
            0 => f64::MAX,
            1 => -f64::MAX,
            _ => f64::from_bits(((bits >> 1) % 0x7ff0_0000_0000_0000) | ((bits & 1) << 63)),
        }
    }

    #[test]
    fn every_finite_input_gives_a_finite_output() {
        let mut state = 0x6164_6161_2066_696e;
        for _ in 0..200_000 {
            let (x, delta, previous) = (finite(&mut state), finite(&mut state), finite(&mut state));
            let opposite = -delta;
            for tau2 in [DEFAULT_TAU2, 0.25] {
                for (d, p) in [(delta, previous), (delta, opposite), (delta, delta)] {
                    let y = second_order(x, d, p, tau2);
                    assert!(y.is_finite(), "second_order({x:e}, {d:e}, {p:e}, {tau2}) = {y}");
                }
            }
            let y = first_order(x, delta);
            assert!(y.is_finite(), "first_order({x:e}, {delta:e}) = {y}");
            let y = triangular(x, delta, previous);
            assert!(y.is_finite(), "triangular({x:e}, {delta:e}, {previous:e}) = {y}");
            // A part's length, weight and slope at most 1 in size.
            let unit = |bits: u64| f64::from(u32::try_from(bits >> 40).expect("24 bits")) / 8_388_608.0 - 1.0;
            let (length, weight, slope) = (
                unit(next(&mut state)).abs(),
                unit(next(&mut state)),
                unit(next(&mut state)),
            );
            let y = part(x, delta, length, weight, slope);
            assert!(
                y.is_finite(),
                "part({x:e}, {delta:e}, {length}, {weight}, {slope}) = {y}"
            );
            // A feedback stage's side, β below 1 in size.
            let beta = unit(next(&mut state)) * 0.999_999;
            let (average, slope) = kepler_side(x, delta, beta);
            assert!(
                average.is_finite() && slope.is_finite(),
                "kepler_side({x:e}, {delta:e}, {beta}) = ({average}, {slope})"
            );
        }
    }

    /// Where h nears binary64's largest number and the difference does not
    /// vanish, the result is the small number that it is, which πh would have
    /// taken to 0: 2/(π² · MAX) at x = 1/4, Δ = MAX and Δ′ = 1/2.
    #[test]
    fn a_large_h_keeps_a_small_result() {
        let y = second_order(0.25, f64::MAX, 0.5, DEFAULT_TAU2);
        let expected = 2.0 / (core::f64::consts::PI * core::f64::consts::PI) / f64::MAX;
        assert!(y > 0.0, "{y:e}");
        assert!((y - expected).abs() <= 1e-12 * expected, "{y:e} against {expected:e}");
    }
}

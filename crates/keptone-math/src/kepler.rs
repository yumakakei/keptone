// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Kepler's equation Θ − β sin Θ = Φ for β ≤ 1 (docs/MATH.md §9.4), whose
//! solution is the delay-free feedback operator, y = g sin Θ (§9.2).
//!
//! The solver works in turns, as the phases of the engine are: Θ = 2πτ and
//! Φ = 2πφ, so that τ − ε sin 2πτ = φ with ε = β/(2π), where sin2pi and cos2pi
//! reduce their arguments exactly. Newton's iteration is the same in either
//! unit, and the stopping rule of §9.4, |ΔΘ| ≤ 2u max(1, |Θ|), is
//! |Δτ| ≤ 2u max(1/(2π), |τ|) here, u = 2⁻⁵³.
//!
//! φ is reduced exactly to r = φ − round(φ), |r| ≤ 1/2, and the solution keeps
//! r's sign, the equation being odd: the solver works on |r| and gives back the
//! sign, so that the results for r and −r are each other's negatives bit for
//! bit. For r in [0, 1/2] the solution lies in [r, min(r + ε, 1/2)], where
//! 0 ≤ sin 2πτ ≤ 1, and there τ − ε sin 2πτ is increasing and convex: a Newton
//! step from a point where the residual is positive goes down to the root and
//! no further. Every solve starts from \[MARKLEY\]'s starter, but at β = 1
//! for |Φ| below 10⁻¹⁵⁴, where the terms of his cubic fall below binary64's
//! normal numbers, from ∛(6|Φ|), within a relative (6|Φ|)^(2/3)/60 of the
//! solution there, far below u. A Newton step
//! that leaves the bracket \[ODELL-GOODING\] goes to its upper end instead, from
//! where Newton converges so, while that end is the bound r + ε (or 1/2) that
//! nothing has replaced; otherwise it bisects.
//!
//! Near the cusp, β near 1 and Θ small, τ − ε sin 2πτ − r cancels: its terms are
//! of the size of τ, its value of the size of r, which can be far smaller. As
//! \[MARKLEY\] does, the residual is then written (1 − β)τ + ε(2πτ − sin 2πτ) − r,
//! whose terms are no larger than r, with 2πτ − sin 2πτ from its own polynomial
//! below τ = 1/4, and summed in double-double; the derivative is
//! (1 − β) + 2β sin² πτ. From 1/4 on, (τ − r) − ε sin 2πτ is exact but for the
//! sine's error, and 1 − β cos 2πτ ≥ 1. Either way the residual errs by less
//! than u|r| near the root, which both lets the stopping rule be met and keeps
//! |Θ − β sin Θ − Φ| within 4u max(1, |Φ|) (MATH §16); where ετ³ lies among
//! the subnormal numbers, at β near 1 and r below 10⁻³⁰⁷, by a few of the
//! least of them, which that bound, at least 4u, holds far within.

use core::f64::consts::{PI, TAU};

use crate::MinMax;
use crate::coefficients::{
    KEPLER_0_HI, KEPLER_0_LO, KEPLER_2, KEPLER_4, KEPLER_6, KEPLER_8, KEPLER_10, KEPLER_12, KEPLER_14, KEPLER_16,
    KEPLER_18, KEPLER_20,
};
use crate::eft::{two_product, two_sum};
use crate::trig::{past_a_quarter, sin_kernel};

/// The default of `feedback.max_iterations` (MATH §17).
pub const DEFAULT_MAX_ITERATIONS: u64 = 16;

/// u = 2⁻⁵³, the unit roundoff of binary64.
pub(crate) const U: f64 = f64::EPSILON / 2.0;

/// 1/(2π): where |Θ| = 1 in turns, below which the stopping rule is absolute.
pub(crate) const ONE_RADIAN: f64 = 1.0 / TAU;

/// 2⁶⁰⁰ and 2⁻²⁰⁰, which scale the starter's cube root at the cusp.
const TWO_TO_600: f64 = f64::from_bits(0x6570_0000_0000_0000);
const TWO_TO_MINUS_200: f64 = f64::from_bits(0x3370_0000_0000_0000);

/// 1/4, below which the residual takes the polynomial of 2πτ − sin 2πτ.
pub(crate) const CUSP_BELOW: f64 = 0.25;

/// A solution of Kepler's equation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solution {
    /// τ = Θ/(2π), in turns, for the reduced phase r: in [−1/2, 1/2], of r's
    /// sign. The operator's output is g · sin2pi(τ).
    pub turns: f64,
    /// The iterations taken, each one evaluation of the residual: 0 where the
    /// solution is exact without one.
    pub iterations: u64,
}

/// Solves Θ − β sin Θ = Φ for Θ = 2πτ and Φ = 2πφ, φ = `phase` in turns, with
/// 0 ≤ β ≤ 1 (MATH §9.4), from \[MARKLEY\]'s starter: at β = 1 the solution is
/// unique too, with a cusp at Θ = 0 (MATH §9.3), which Φ = 0 gives exactly.
///
/// The iteration stops when a step is at most 2u max(1/(2π), |τ|), or after
/// `max_iterations` (`feedback.max_iterations`, [`DEFAULT_MAX_ITERATIONS`]).
/// β = 0, r = 0 and r = ±1/2 are solved exactly, without an iteration. For
/// β > 1 the equation has more than one solution (MATH §9.3); the result is
/// one of them, which §9.6 does not take. A non-finite input, or β < 0, gives
/// NaN.
#[must_use]
pub fn solve(phase: f64, beta: f64, max_iterations: u64) -> Solution {
    let r = phase - phase.round_ties_even();
    if !r.is_finite() || !beta.is_finite() || beta < 0.0 {
        return Solution {
            turns: f64::NAN,
            iterations: 0,
        };
    }
    if r < 0.0 {
        let mirrored = solve_reduced(-r, beta, max_iterations);
        return Solution {
            turns: -mirrored.turns,
            iterations: mirrored.iterations,
        };
    }
    solve_reduced(r, beta, max_iterations)
}

/// [`solve`] for r in [0, 1/2].
fn solve_reduced(r: f64, beta: f64, max_iterations: u64) -> Solution {
    #[expect(
        clippy::float_cmp,
        reason = "Φ = π is an exact root, Θ = π, which an iteration would only perturb"
    )]
    let half_turn = r == 0.5;
    if beta == 0.0 || r == 0.0 || half_turn {
        return Solution {
            turns: r,
            iterations: 0,
        };
    }
    let epsilon = beta / TAU;
    let complement = 1.0 - beta;
    let (floor, ceiling) = (r, (r + epsilon).at_most(0.5));
    // max and min, not clamp, which would panic on a NaN.
    let mut tau = (markley(TAU * r, beta) / TAU).at_least(floor).at_most(ceiling);
    let (mut low, mut high) = (floor, ceiling);
    // Whether the bracket's top is still the bound r + ε (or 1/2), which no
    // evaluation has replaced: the residual there is not negative.
    let mut top_is_bound = true;
    let mut iterations = 0;
    while iterations < max_iterations {
        iterations += 1;
        let (f, slope) = residual(tau, r, beta, epsilon, complement);
        if f > 0.0 {
            high = tau;
            top_is_bound = false;
        } else if f < 0.0 {
            low = tau;
        } else {
            break;
        }
        let step = -f / slope;
        if step.abs() <= 2.0 * U * tau.abs().at_least(ONE_RADIAN) {
            tau = (tau + step).at_least(floor).at_most(ceiling);
            break;
        }
        let next = tau + step;
        tau = if low < next && next < high {
            next
        } else if next >= high && top_is_bound {
            high
        } else {
            f64::midpoint(low, high)
        };
    }
    Solution { turns: tau, iterations }
}

/// τ − ε sin 2πτ − r and its derivative 1 − β cos 2πτ, for τ in [0, 1/2], each
/// in the form that does not cancel there (the module's documentation).
fn residual(tau: f64, reduced: f64, beta: f64, epsilon: f64, complement: f64) -> (f64, f64) {
    if tau >= CUSP_BELOW {
        residual_past(tau, reduced, beta, epsilon)
    } else {
        residual_below(tau, reduced, beta, epsilon, complement)
    }
}

/// [`residual`] for τ in [1/4, 1/2].
#[inline]
pub(crate) fn residual_past(tau: f64, reduced: f64, beta: f64, epsilon: f64) -> (f64, f64) {
    let (sine, cosine) = past_a_quarter(tau);
    let (gap, gap_lo) = two_sum(tau, -reduced);
    let value = (-epsilon).mul_add(sine, gap) + gap_lo;
    (value, (-beta).mul_add(cosine, 1.0))
}

/// [`residual`] for τ in [0, 1/4).
#[inline]
pub(crate) fn residual_below(tau: f64, reduced: f64, beta: f64, epsilon: f64, complement: f64) -> (f64, f64) {
    // 2πτ − sin 2πτ = τ³Q(τ²), Q's constant term a double-double; τ³, τ³Q and
    // ετ³Q as double-doubles, then (1 − β)τ − r + ετ³Q summed exactly but for
    // the low parts, which are a few hundredths of the result at most.
    let (square, square_lo) = two_product(tau, tau);
    let series_lo = cusp_tail(square);
    let (cube, cube_lo) = two_product(tau, square);
    let cube_lo = tau.mul_add(square_lo, cube_lo);
    let (bend, bend_lo) = two_product(KEPLER_0_HI, cube);
    let bend_lo = bend_lo + KEPLER_0_HI.mul_add(cube_lo, series_lo * cube);
    let (lift, lift_lo) = two_product(epsilon, bend);
    let lift_lo = epsilon.mul_add(bend_lo, lift_lo);
    let (linear, linear_lo) = two_product(complement, tau);
    let (gap, gap_lo) = two_sum(linear, -reduced);
    let (sum, sum_lo) = two_sum(gap, lift);
    let value = sum + (sum_lo + (gap_lo + (linear_lo + lift_lo)));
    // τ/2 lies below 1/8, where sin2pi takes its kernel as it is.
    let half = sin_kernel(0.5 * tau);
    (value, (2.0 * beta * half).mul_add(half, complement))
}

/// Q(τ²) less `KEPLER_0_HI` at τ² = `square`, for |τ| below [`CUSP_BELOW`]:
/// the terms of the polynomial Q(τ²) of (2πτ − sin 2πτ)/τ³ after its
/// constant, by Horner's rule, and the constant's low part `KEPLER_0_LO`,
/// added in the last step, as [`residual`] and [`excess_over_cube`] take them.
#[inline]
fn cusp_tail(square: f64) -> f64 {
    let mut tail = KEPLER_20;
    for c in [
        KEPLER_18, KEPLER_16, KEPLER_14, KEPLER_12, KEPLER_10, KEPLER_8, KEPLER_6, KEPLER_4, KEPLER_2,
    ] {
        tail = tail.mul_add(square, c);
    }
    tail.mul_add(square, KEPLER_0_LO)
}

/// (2πτ − sin 2πτ)/τ³ for |τ| below [`CUSP_BELOW`]: the polynomial Q(τ²)
/// that [`residual`] takes near the cusp, as one binary64, within 2u of its
/// value relatively. Its terms after the constant, the double-double
/// `KEPLER_0_HI` + `KEPLER_0_LO`, sum to less than an eighth of it, so that
/// Horner's errors in them add a fraction of u, and the last addition rounds.
pub(crate) fn excess_over_cube(tau: f64) -> f64 {
    KEPLER_0_HI + cusp_tail(tau * tau)
}

/// \[MARKLEY\]'s starter for E − e sin E = M, 0 < M ≤ π and 0 < e ≤ 1, in
/// radians: the root of the cubic that a Padé approximant of sin E gives, with
/// α of his equation (20) and d, q, r, w and E₁ of (5), (9), (10), (14) and
/// (15), within a relative 2.8 · 10⁻⁴ of the solution (his Figure 4).
///
/// At e = 1 q is −M², and for M below 10⁻¹⁵⁴, where |q| falls below binary64's
/// normal numbers, so do the cubic's terms q³ + r², w² + wq + q² among them,
/// which then lose their bits or vanish, and the starter with them. There the
/// solution of E − sin E = M, E³/6 − E⁵/120 + ⋯ = M, is ∛(6M) within a relative
/// (6M)^(2/3)/60, below 10⁻¹⁰⁴: that is the starter, the cube root taken of 6M
/// scaled by 2⁶⁰⁰, a normal number, and scaled back by 2⁻²⁰⁰, both exact. q
/// lies that small at e = 1 alone: below 1, 1 − e is 2⁻⁵³ at least, and q at
/// least 2αd(1 − e) − M², above 10⁻¹⁴.
fn markley(mean: f64, eccentricity: f64) -> f64 {
    let (start, vanishes) = cubic_starter(mean, eccentricity);
    if vanishes {
        cube_root(6.0 * (mean * TWO_TO_600)) * TWO_TO_MINUS_200
    } else {
        start
    }
}

/// [`markley`]'s starter from his cubic, and whether |q| falls below binary64's
/// normal numbers, where the cubic gives none.
#[inline]
pub(crate) fn cubic_starter(mean: f64, eccentricity: f64) -> (f64, bool) {
    let e = eccentricity;
    let pi_squared = PI * PI;
    let alpha = (3.0 * pi_squared + 1.6 * PI * (PI - mean) / (1.0 + e)) / (pi_squared - 6.0);
    let d = 3.0 * (1.0 - e) + alpha * e;
    let q = 2.0 * alpha * d * (1.0 - e) - mean * mean;
    let cubic = 3.0 * alpha * d * (d - 1.0 + e) * mean + mean * mean * mean;
    let root = cube_root(cubic.abs() + (q * q * q + cubic * cubic).sqrt());
    let w = root * root;
    let start = (2.0 * cubic * w / (w * w + w * q + q * q) + mean) / d;
    (start, q.abs() < f64::MIN_POSITIVE)
}

/// ∛x for x > 0 from basic operations alone, so that the starter is the same on
/// every system, which the system's cbrt need not be: a first guess from a third
/// of the bits, about 3 % off, and four Newton steps, each squaring the relative
/// error, to well below what a starter needs.
#[inline]
fn cube_root(x: f64) -> f64 {
    let mut y = f64::from_bits(x.to_bits() / 3 + 0x2a9f_7893_782d_a1ce);
    for _ in 0..4 {
        y = (2.0 * y + x / (y * y)) / 3.0;
    }
    y
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use super::{DEFAULT_MAX_ITERATIONS, TWO_TO_600, cube_root, markley, solve};

    #[test]
    fn exact_cases() {
        for phase in [0.0, 0.5, -0.5, 3.0, -7.5] {
            let s = solve(phase, 0.9, DEFAULT_MAX_ITERATIONS);
            assert_eq!(s.iterations, 0, "{phase}");
            assert_eq!(s.turns, phase - phase.round_ties_even(), "{phase}");
        }
        let s = solve(0.3, 0.0, DEFAULT_MAX_ITERATIONS);
        assert_eq!((s.turns, s.iterations), (0.3, 0));
        assert!(solve(f64::NAN, 0.5, 8).turns.is_nan());
        assert!(solve(0.1, -0.5, 8).turns.is_nan());
        assert!(solve(0.1, f64::NAN, 8).turns.is_nan());
    }

    #[test]
    fn odd_and_periodic() {
        for (phase, beta) in [(0.1, 0.5), (0.37, 0.95), (0.01, 0.999), (1.0e-12, 0.999)] {
            let up = solve(phase, beta, DEFAULT_MAX_ITERATIONS);
            let down = solve(-phase, beta, DEFAULT_MAX_ITERATIONS);
            assert_eq!(up.turns.to_bits(), (-down.turns).to_bits(), "{phase}, {beta}");
            let far = solve(phase + 1.0e6, beta, DEFAULT_MAX_ITERATIONS);
            let near = solve((phase + 1.0e6) - 1.0e6, beta, DEFAULT_MAX_ITERATIONS);
            assert_eq!(far, near, "{phase}, {beta}");
        }
    }

    #[test]
    fn the_starter_at_the_cusp() {
        // At e = 1 and M below 10⁻¹⁵⁴, ∛(6M), within a few u: its cube, taken
        // at the starter scaled by 2²⁰⁰ and against 6M scaled by 2⁶⁰⁰ so that
        // both are normal, within 16 ε of 6M.
        let scale = 2.0_f64.powi(200);
        for mean in [
            5.0e-324, 3.0e-323, 1.0e-320, 1.0e-310, 1.0e-300, 1.0e-200, 1.0e-160, 1.4e-154,
        ] {
            let start = markley(mean, 1.0);
            let cube = (start * scale) * (start * scale) * (start * scale);
            let six = 6.0 * (mean * TWO_TO_600);
            assert!((cube / six - 1.0).abs() <= 16.0 * f64::EPSILON, "{mean}: {start}");
        }
        // Above it, and below e = 1 at any M, his cubic itself, finite, and
        // within his relative 2.8 · 10⁻⁴ of the solution.
        for (mean, e) in [
            (1.5e-154, 1.0),
            (1.0e-100, 1.0),
            (1.0e-300, 1.0 - f64::EPSILON / 2.0),
            (5.0e-324, 0.5),
        ] {
            let start = markley(mean, e);
            assert!(start.is_finite() && start > 0.0, "{mean}, {e}: {start}");
        }
        for (mean, e) in [
            (1.0, 0.5),
            (2.0, 0.9),
            (0.5, 1.0),
            (3.0, 1.0),
            (1.0e-10, 1.0 - f64::EPSILON / 2.0),
        ] {
            let solution = TAU * solve(mean / TAU, e, DEFAULT_MAX_ITERATIONS).turns;
            let start = markley(mean, e);
            assert!(
                (start / solution - 1.0).abs() <= 2.8e-4,
                "{mean}, {e}: {start} for {solution}"
            );
        }
    }

    #[test]
    fn cube_roots() {
        for x in [1.0e-30, 1.0e-6, 0.5, 1.0, 2.0, 27.0, 1.0e20] {
            let y: f64 = cube_root(x);
            assert!((y * y * y - x).abs() <= 4.0 * f64::EPSILON * x, "{x}: {y}");
        }
    }
}

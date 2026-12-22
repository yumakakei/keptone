// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The Kapteyn series of the feedback operator (docs/MATH.md §9.5): for β < 1,
//! the solution of Θ − β sin Θ = Φ has sin Θ = Σₙ aₙ(β) sin nΦ, n ≥ 1, with
//! aₙ(β) = 2Jₙ(nβ)/(nβ) \[KAPTEYN\], the operator's exact Fourier series.
//!
//! The coefficients come from a real DFT of sin Θ at equispaced Φ, Θ from
//! [`crate::kepler::solve`] \[TW-TRAP\]: every sample the DFT sums is at most 1
//! in size, where Bessel's integral at large n is ill-conditioned
//! \[BOOST-TRAP\]. Kapteyn's inequality, |Jₙ(nβ)| ≤ Ω(β)ⁿ \[DLMF-10.14
//! (10.14.8)\], bounds the series' tail, and so the number of terms to keep. A
//! [`Table`] holds each aₙ as a Chebyshev series in β on [0, βₘₐₓ], built at
//! activation and evaluated by Clenshaw's recurrence without allocating; and
//! [`series`] sums a series of sines, the table's among them, by Clenshaw's
//! recurrence with Reinsch's modification.

use core::f64::consts::LOG2_E;

use crate::MinMax;
use crate::eft::{two_product, two_sum};
use crate::exponential::exp2;
use crate::kepler::solve;
use crate::trig::{cos2pi, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// An upper bound of Ω(β) = β e^√(1 − β²)/(1 + √(1 − β²)) for β in [0, 1]:
/// Ω is in [0, 1) there and 1 at β = 1. The value is computed within a few u
/// and raised by 2⁻⁵⁰ of itself, so that it is not below Ω. Outside [0, 1], or
/// for NaN, the result is NaN.
#[must_use]
pub fn omega(beta: f64) -> f64 {
    if !(0.0..=1.0).contains(&beta) {
        return f64::NAN;
    }
    let s = (-beta).mul_add(beta, 1.0).sqrt();
    let value = beta * exp2(s * LOG2_E) / (1.0 + s);
    value.mul_add(2.0_f64.powi(-50), value)
}

/// An upper bound of the tail, the sum of |aₖ(β)| over k > n, for β in [0, 1):
/// by Kapteyn's inequality |aₖ| ≤ 2Ωᵏ/(kβ), whose sum over k > n is at most
/// 2Ωⁿ⁺¹/((n + 1)β(1 − Ω)). At β = 0 the series is sin Φ alone: the tail is 1
/// for n = 0 and 0 after. For β ≥ 1 the result is +∞; for NaN, NaN.
#[must_use]
pub fn tail_bound(beta: f64, n: u64) -> f64 {
    if beta == 0.0 {
        return if n == 0 { 1.0 } else { 0.0 };
    }
    let omega = omega(beta);
    if omega.is_nan() || omega >= 1.0 {
        return if omega.is_nan() { f64::NAN } else { f64::INFINITY };
    }
    let next = n.saturating_add(1);
    // The bound is raised by a few u of itself for the roundings below.
    let bound = 2.0 * power(omega, next) / (to_f64(next) * beta * (1.0 - omega));
    bound.mul_add(2.0_f64.powi(-48), bound)
}

/// The least number of terms N whose tail bound is below ε, `N_K` of MATH §9.5
/// (ε = `feedback.series_epsilon`), by doubling and bisection on
/// [`tail_bound`]; `None` for β ≥ 1, where the tail does not shrink, or for
/// ε ≤ 0 or NaN.
#[must_use]
pub fn terms(beta: f64, epsilon: f64) -> Option<u64> {
    if epsilon.is_nan() || epsilon <= 0.0 || !(0.0..1.0).contains(&beta) {
        return None;
    }
    if tail_bound(beta, 0) < epsilon {
        return Some(0);
    }
    let mut high = 1_u64;
    while tail_bound(beta, high) >= epsilon {
        high = high.checked_mul(2)?;
    }
    let mut low = high / 2;
    // tail_bound(low) ≥ ε > tail_bound(high).
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if tail_bound(beta, middle) < epsilon {
            high = middle;
        } else {
            low = middle;
        }
    }
    Some(high)
}

/// The first `count` coefficients, a₁, a₂, …, by the DFT of sin Θ at K
/// equispaced phases, K the least power of two that is at least `points`,
/// 4 · count (MATH §9.5) and 8: with Θ = 2πτ and Φ = 2πm/K,
///
/// aₙ = (4/K) Σ sin 2πτₘ · sin 2πnm/K, over m from 1 to K/2 − 1,
///
/// sin Θ being odd in Φ, τₘ from [`solve`] to its stopping rule, which it
/// meets within 8 iterations (MATH §16), whatever cap `feedback.max_iterations`
/// sets on the engine's own solutions, so that the coefficients are the
/// operator's own. The phases m/K and nm/K mod 1 are exact while
/// K is at most 2⁵³ and rounded once beyond, where binary64 holds no finer
/// phase, and each sum is kept in double-double, so that what remains is the
/// error of each sin 2πτₘ, a few u, which the sum averages, and the rounding
/// of aₙ. The aliased terms the DFT adds, of index K − n and beyond, are no
/// larger than the coefficient of index 3 · count, below ε³ when count is N
/// of [`terms`]. It allocates: an activation's work. `None` if β is not in
/// [0, 1), or where K would pass the largest u64 or its memory cannot be had.
#[must_use]
pub fn coefficients(beta: f64, count: u64, points: u64) -> Option<Vec<f64>> {
    if !(0.0..1.0).contains(&beta) {
        return None;
    }
    let k = points.max(count.checked_mul(4)?).max(8).checked_next_power_of_two()?;
    let size = to_f64(k);
    let mask = k - 1;
    let sines = gathered(k, |j| Some(sin2pi(to_f64(j) / size)))?;
    let samples = gathered(k / 2, |m| Some(sin2pi(solve(to_f64(m) / size, beta, u64::MAX).turns)))?;
    let scale = 4.0 / size;
    gathered(count, |i| {
        let n = i + 1;
        let (mut hi, mut lo) = (0.0, 0.0);
        let mut index = 0_u64;
        for &sample in &samples[1..] {
            index = index.wrapping_add(n) & mask;
            let (p, p_lo) = two_product(sample, sines[usize_from(index)]);
            let (s, s_lo) = two_sum(hi, p);
            hi = s;
            lo += s_lo + p_lo;
        }
        Some((hi + lo) * scale)
    })
}

/// f of 0, 1, … for so many values, in memory taken first: none where it
/// cannot be had or where f gives none.
fn gathered<T>(count: u64, mut f: impl FnMut(u64) -> Option<T>) -> Option<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(usize::try_from(count).ok()?).ok()?;
    for i in 0..count {
        out.push(f(i)?);
    }
    Some(out)
}

/// The first N Kapteyn coefficients as Chebyshev series in β on [0, βₘₐₓ]
/// (MATH §9.5), N = [`terms`] for βₘₐₓ = `feedback.series_beta_max` and
/// ε = `feedback.series_epsilon`.
///
/// [`Table::new`] takes the DFT of [`coefficients`] at the M + 1
/// Chebyshev–Lobatto points of [0, βₘₐₓ], βⱼ = βₘₐₓ (1 + cos πj/M)/2, M a
/// power of two from 16, doubled until, for every n, the upper half of aₙ's
/// Chebyshev coefficients lies below its floor; doubling keeps every point it
/// had. The floor is ε/M, ε shared out, or the noise of the values the series
/// interpolates, if that is larger: each value carries the DFT's average of the
/// samples' errors, about u each, so σ = 4u/√(2K) if they are independent, and
/// its own rounding, at most 0.6u max|aₙ| in standard deviation; a coefficient
/// carries 2σ/√M of it, and the floor is four times that. Each series is then
/// cut after its last coefficient above the floor. Coefficients beyond N are
/// below ε for every β up to βₘₐₓ (Ω grows with β), and
/// [`Table::coefficients`] gives 0 for them.
#[derive(Debug, Clone)]
pub struct Table {
    beta_max: f64,
    /// For each n from 1, the Chebyshev coefficients of aₙ in x = 2β/βₘₐₓ − 1,
    /// the first (and the M-th, if kept) halved.
    series: Vec<Vec<f64>>,
}

impl Table {
    /// The table for β in [0, βₘₐₓ] and ε, or `None` if βₘₐₓ is not in [0, 1)
    /// or ε is not positive, or where its sizes pass the largest u64 or its
    /// memory cannot be had. It allocates, and takes about M · (K/2)
    /// solves of Kepler's equation and M · N · K/2 products: an activation's
    /// work, for the worker thread.
    #[must_use]
    pub fn new(beta_max: f64, epsilon: f64) -> Option<Self> {
        let count = terms(beta_max, epsilon)?.max(1);
        let points = count.checked_mul(4)?.max(8).checked_next_power_of_two()?;
        // The DFT's noise in each value, if the samples' errors are independent.
        let dft_noise = 4.0 * U / (2.0 * to_f64(points)).sqrt();
        let node = |j: u64, nodes: u64| {
            let x = cos2pi(to_f64(j) / (2.0 * to_f64(nodes)));
            coefficients(0.5 * beta_max * (1.0 + x), count, points)
        };
        let mut nodes = 16_u64;
        let mut values = gathered(nodes + 1, |j| node(j, nodes))?;
        loop {
            match chebyshev(&values, nodes, epsilon, dft_noise) {
                Fit::Series(series) => return Some(Self { beta_max, series }),
                Fit::Unheld => return None,
                Fit::Unsettled => {}
            }
            let doubled = nodes.checked_mul(2)?;
            let mut old = values.into_iter();
            values = gathered(doubled.checked_add(1)?, |j| {
                if j % 2 == 0 { old.next() } else { node(j, doubled) }
            })?;
            nodes = doubled;
        }
    }

    /// βₘₐₓ, the end of the table's domain.
    #[must_use]
    pub fn beta_max(&self) -> f64 {
        self.beta_max
    }

    /// N: the number of coefficients the table holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.series.len()
    }

    /// Whether the table holds no coefficient, which it never does.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    /// The Chebyshev coefficients the table holds in all: its size, in binary64.
    #[must_use]
    pub fn size(&self) -> usize {
        self.series.iter().map(Vec::len).sum()
    }

    /// The first `out.len()` coefficients at β into `out`, those beyond N as 0,
    /// by Clenshaw's recurrence on each series, without allocating; the number
    /// of them the table held, or `None`, `out` untouched, if β is not in
    /// [0, βₘₐₓ].
    pub fn coefficients(&self, beta: f64, out: &mut [f64]) -> Option<usize> {
        if !(0.0..=self.beta_max).contains(&beta) {
            return None;
        }
        let x = if self.beta_max > 0.0 {
            2.0 * beta / self.beta_max - 1.0
        } else {
            0.0
        };
        let held = out.len().min(self.series.len());
        for (slot, series) in out.iter_mut().zip(&self.series) {
            *slot = clenshaw(series, x);
        }
        out[held..].fill(0.0);
        Some(held)
    }

    /// aₙ at β with its first and its second derivative in β, n from 1 up to N, by
    /// the recurrences that differentiating Clenshaw's gives, without allocating;
    /// aₙ as [`Table::coefficients`] gives it, bit for bit. `None` for another n
    /// and where β is not in [0, βₘₐₓ] or βₘₐₓ is 0.
    ///
    /// The derivatives weigh the errors of the series' coefficients, and those that
    /// it leaves out ([`Table`]), by their index squared and by its fourth power, so
    /// that they lie further from their values than aₙ from its own: tests/kapteyn.rs
    /// finds the defaults' table within 1.3·10⁻¹² of Bessel's equation,
    /// β²aₙ″ + 3βaₙ′ + aₙ + n²(β² − 1)aₙ = 0, for every n on a grid of β.
    #[must_use]
    pub fn derivatives(&self, n: usize, beta: f64) -> Option<[f64; 3]> {
        if !(0.0..=self.beta_max).contains(&beta) || self.beta_max <= 0.0 {
            return None;
        }
        let series = self.series.get(n.checked_sub(1)?)?;
        let x = 2.0 * beta / self.beta_max - 1.0;
        let per = 2.0 / self.beta_max;
        let [mut one, mut two] = [[0.0_f64; 3]; 2];
        for &c in series.iter().skip(1).rev() {
            let next = [
                (2.0 * x).mul_add(one[0], c - two[0]),
                (2.0 * x).mul_add(one[1], 2.0 * one[0] - two[1]),
                (2.0 * x).mul_add(one[2], 4.0 * one[1] - two[2]),
            ];
            (two, one) = (one, next);
        }
        let slope = x.mul_add(one[1], one[0] - two[1]);
        let curvature = x.mul_add(one[2], 2.0 * one[1] - two[2]);
        Some([clenshaw(series, x), slope * per, curvature * per * per])
    }
}

/// Σ cₙ sin 2πnθ for n from 1 to N, cₙ = `coefficients[n − 1]` and θ =
/// `turns`: the series of MATH §9.5, summed by Clenshaw's recurrence with
/// Reinsch's modification. θ is reduced exactly to r in [−1/2, 1/2], x = 2πr.
/// For |r| ≤ 1/4, λ = −4 sin² πr, dₖ = λbₖ₊₁ + cₖ + dₖ₊₁ and bₖ = dₖ + bₖ₊₁,
/// from k = N down, b and d 0 above N; otherwise μ′ = 4 cos² πr,
/// eₖ = μ′bₖ₊₁ + cₖ − eₖ₊₁ and bₖ = eₖ − bₖ₊₁. The sum is b₁ sin x. Clenshaw's
/// own recurrence, bₖ = cₖ + 2 cos x · bₖ₊₁ − bₖ₊₂, loses 2 − 2 cos x near
/// x = 0 and 2 + 2 cos x near x = π, which λ and μ′ hold, from the sine and the
/// cosine of half the angle; and the second form is the first at π − |x| for
/// the coefficients (−1)ⁿ⁺¹cₙ, with the same roundings, so that one bound
/// holds for every θ.
///
/// With A = Σ n|cₙ| and B = Σ|cₙ|, the sum is within u(8.8A + 3.5B) of the
/// exact sum at the binary64 θ, and (N + 1)·2⁻¹⁰⁷⁵ more where steps underflow.
/// To first order, with x′ = min(|x|, π − |x|), at most π/2: the steps'
/// roundings reach the sum through the recurrence's solutions, sin kx and its
/// differences, and add u(2 tan(x′/2) + 2 sec(x′/2))A + uB; the error of λ or
/// μ′, 3.92u of it, is a change of x that adds 3.92u tan(x′/2)·A; and the
/// product by sin x adds its sine's 1.46u and its own rounding, 2.46u·B. That
/// is 8.75u·A + 3.46u·B at x′ = π/2, where each term is largest, as
/// `scripts/rounding_bounds.py` computes; the terms of second order, below
/// (2.67N + 7.8)u of it, are within the constants' rounding up for N below
/// 2⁴⁰. For the Kapteyn coefficients A = Σ naₙ = 1/(1 − β) and B ≤ A, so that
/// their series errs by at most 12.3u/(1 − β), whatever weights in [0, 1] its
/// coefficients take. The sum is finite wherever 4A is, and 0 where N is 0 or
/// r is 0 or ±1/2; it allocates nothing.
#[must_use]
pub fn series(coefficients: &[f64], turns: f64) -> f64 {
    let r = turns - turns.round_ties_even();
    let (mut b, mut d) = (0.0_f64, 0.0_f64);
    if r.abs() <= 0.25 {
        let s = sin2pi(0.5 * r);
        let lambda = -4.0 * (s * s);
        for &c in coefficients.iter().rev() {
            d += lambda.mul_add(b, c);
            b += d;
        }
    } else {
        let s = cos2pi(0.5 * r);
        let mu = 4.0 * (s * s);
        for &c in coefficients.iter().rev() {
            d = mu.mul_add(b, c) - d;
            b = d - b;
        }
    }
    b * sin2pi(r)
}

/// What the Chebyshev fit of the table's values at M + 1 points gave.
enum Fit {
    /// Every aₙ's series.
    Series(Vec<Vec<f64>>),
    /// Some upper half not below its floor yet.
    Unsettled,
    /// Its memory not had.
    Unheld,
}

/// The Chebyshev series of every aₙ from its values at the M + 1
/// Chebyshev–Lobatto points, by the DCT-I in double-double, each cut after its
/// last coefficient above its floor ([`Table`]), while every upper half lies
/// below its floor.
fn chebyshev(values: &[Vec<f64>], nodes: u64, epsilon: f64, dft_noise: f64) -> Fit {
    let size = to_f64(nodes);
    let Some(period) = nodes.checked_mul(2) else {
        return Fit::Unheld;
    };
    let Some(cosines) = gathered(period, |i| Some(cos2pi(to_f64(i) / to_f64(period)))) else {
        return Fit::Unheld;
    };
    let weight = |j: u64| if j == 0 || j == nodes { 0.5 } else { 1.0 };
    let mut series = Vec::new();
    if series.try_reserve_exact(values[0].len()).is_err() {
        return Fit::Unheld;
    }
    for n in 0..values[0].len() {
        let scale = values.iter().map(|v| v[n].abs()).fold(0.0, f64::at_least);
        let noise = 2.0 * (0.6 * U).mul_add(scale, dft_noise) / size.sqrt();
        let floor = (epsilon / size).at_least(4.0 * noise);
        let Some(mut c) = gathered(nodes + 1, |k| {
            let (mut hi, mut lo) = (0.0, 0.0);
            for (j, v) in (0..=nodes).zip(values) {
                let angle = u128::from(j) * u128::from(k) % u128::from(period);
                let (p, p_lo) = two_product(weight(j) * v[n], cosines[usize::try_from(angle).ok()?]);
                let (s, s_lo) = two_sum(hi, p);
                hi = s;
                lo += s_lo + p_lo;
            }
            Some((hi + lo) * 2.0 / size * weight(k))
        }) else {
            return Fit::Unheld;
        };
        if c[usize_from(nodes / 2)..].iter().any(|x| x.abs() > floor) {
            return Fit::Unsettled;
        }
        let last = c.iter().rposition(|x| x.abs() > floor).map_or(1, |i| i + 1);
        c.truncate(last);
        series.push(c);
    }
    Fit::Series(series)
}

/// Σ cₖ Tₖ(x), c₀ already halved, by Clenshaw's recurrence.
fn clenshaw(c: &[f64], x: f64) -> f64 {
    let (mut next, mut after) = (0.0, 0.0);
    for &ck in c[1..].iter().rev() {
        let b = (2.0 * x).mul_add(next, ck) - after;
        after = next;
        next = b;
    }
    x.mul_add(next, c[0]) - after
}

/// xᵏ by squaring, for x in [0, 1], from basic operations alone.
fn power(x: f64, mut k: u64) -> f64 {
    let (mut result, mut base) = (1.0, x);
    while k > 0 {
        if k & 1 == 1 {
            result *= base;
        }
        base *= base;
        k >>= 1;
    }
    result
}

/// k as binary64: exact below 2⁵³, rounded above, where it serves a bound.
fn to_f64(k: u64) -> f64 {
    let high = u32::try_from(k >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(k & 0xffff_ffff).unwrap_or(u32::MAX);
    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

/// An index of u64 as usize, which holds it wherever the index's memory was
/// had.
fn usize_from(i: u64) -> usize {
    usize::try_from(i).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::{clenshaw, omega, power, tail_bound, terms};

    #[test]
    fn bounds_at_the_ends() {
        assert_eq!(omega(0.0), 0.0);
        assert!((omega(1.0) - 1.0).abs() <= 4.0 * f64::EPSILON);
        assert!(omega(1.5).is_nan() && omega(-0.1).is_nan());
        assert_eq!(tail_bound(0.0, 0), 1.0);
        assert_eq!(tail_bound(0.0, 5), 0.0);
        assert_eq!(terms(0.0, 2.0_f64.powi(-53)), Some(1));
        assert_eq!(terms(1.0, 2.0_f64.powi(-53)), None);
        assert_eq!(terms(0.5, 0.0), None);
    }

    #[test]
    fn helpers() {
        assert_eq!(power(0.5, 10), 0.5_f64.powi(10));
        assert_eq!(power(0.9, 0), 1.0);
        // T0 + T1 + T2 at x: 1 + x + (2x² − 1).
        for x in [-1.0, -0.3, 0.0, 0.7, 1.0] {
            let expected = 1.0 + x + (2.0 * x * x - 1.0);
            assert!((clenshaw(&[0.5 * 2.0, 1.0, 1.0], x) - expected).abs() <= 1e-15, "{x}");
        }
    }
}

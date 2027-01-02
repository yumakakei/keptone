// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Power series with a bound of what they leave out (docs/MATH.md §12.10): a function on
//! [−1, 1] as its terms up to s²⁴ and a number that the rest never passes there. Sums,
//! products, powers of 2, logarithms and integrals of such functions are again such series,
//! each with its bound, so that a law made of others is known over a stretch of time as a
//! polynomial, and how far it is from it.

use core::f64::consts::{LN_2, LOG2_E, TAU};

use crate::panel::Eight;
use crate::{MinMax, exp2, exp2m1, log2, sin_cos2pi};

/// The highest power that a series keeps.
pub const ORDER: usize = 24;

/// A share of a series' size below which its last terms are left to its bound, 2⁻⁶⁴.
const LEAST: f64 = f64::from_bits((1023 - 64) << 52);

/// The radii about 0 on which a function's size is taken to bound its terms beyond the last by
/// Cauchy's estimate, each with the sum of its powers −25, −26 …
const RADII: [(f64, f64); 4] = [
    (4.0, powers(4.0)),
    (8.0, powers(8.0)),
    (16.0, powers(16.0)),
    (32.0, powers(32.0)),
];

/// Σ R⁻ᵏ for k from 25 on.
const fn powers(radius: f64) -> f64 {
    let (mut power, mut k) = (1.0, 0);
    while k <= ORDER {
        power /= radius;
        k += 1;
    }
    power / (1.0 - 1.0 / radius)
}

/// 1/n for n from 1 to 24, and 0 for 0.
const INVERSES: [f64; ORDER + 1] = {
    let mut inverses = [0.0; ORDER + 1];
    let (mut n, mut whole) = (1, 1.0);
    while n <= ORDER {
        inverses[n] = 1.0 / whole;
        whole += 1.0;
        n += 1;
    }
    inverses
};

/// n for n from 0 to 24.
const WHOLE: [f64; ORDER + 1] = {
    let mut numbers = [0.0; ORDER + 1];
    let mut n = 1;
    while n <= ORDER {
        numbers[n] = numbers[n - 1] + 1.0;
        n += 1;
    }
    numbers
};

/// Σ cₖsᵏ at eight places by Horner's rule, the terms from the constant up.
#[inline]
#[must_use]
pub fn horner(terms: &[f64], s: &Eight) -> Eight {
    let Some((&last, terms)) = terms.split_last() else {
        return [0.0; 8];
    };
    let from_the_last = terms.iter().rev();
    from_the_last.fold([last; 8], |sums, &term| {
        core::array::from_fn(|i| sums[i].mul_add(s[i], term))
    })
}

/// A function of s on [−1, 1]: Σ cₖsᵏ up to s²⁴ and what it differs from that by, no more than a
/// bound anywhere there. A bound that is not finite says nothing of the function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Series {
    /// c₀ to c₂₄.
    terms: [f64; ORDER + 1],
    /// How many of them there are from c₀ on, 1 at least: every one after them is 0.
    count: usize,
    /// The bound of what is left out.
    rest: f64,
}

impl Series {
    /// 0.
    pub const ZERO: Self = Self::still(0.0);

    /// A number.
    #[must_use]
    pub const fn still(value: f64) -> Self {
        let mut terms = [0.0; ORDER + 1];
        terms[0] = value;
        Self {
            terms,
            count: 1,
            rest: 0.0,
        }
    }

    /// value + slope·s.
    #[must_use]
    pub const fn line(value: f64, slope: f64) -> Self {
        let mut series = Self::still(value);
        series.terms[1] = slope;
        series.count = if slope == 0.0 { 1 } else { 2 };
        series
    }

    /// a + bs + cs².
    #[must_use]
    pub const fn bent([a, b, c]: [f64; 3]) -> Self {
        let mut series = Self::line(a, b);
        if c != 0.0 {
            series.terms[2] = c;
            series.count = 3;
        }
        series
    }

    /// size·2^(rate·s): its terms are size·(rate ln 2)ᵏ/k!, the first within a unit in the last
    /// place of itself and each after it within 3u more.
    #[must_use]
    pub fn power(size: f64, rate: f64) -> Self {
        let mut series = Self::still(size);
        if rate == 0.0 || size == 0.0 {
            return series;
        }
        let step = rate * LN_2;
        for n in 1..=ORDER {
            let term = series.terms[n - 1] * step * INVERSES[n];
            if term.abs() <= LEAST * size.abs() && WHOLE[n] > 2.0 * step.abs() {
                // Each term from here on is at most half of the one before it.
                series.rest = 2.0 * term.abs();
                return series;
            }
            series.terms[n] = term;
            series.count = n + 1;
        }
        series.rest = if step.abs() < 0.5 * WHOLE[ORDER] {
            2.0 * (series.terms[ORDER] * step * INVERSES[ORDER]).abs()
        } else {
            f64::INFINITY
        };
        series
    }

    /// Its terms c₀, c₁ …, those that it has.
    #[must_use]
    pub fn terms(&self) -> &[f64] {
        &self.terms[..self.count]
    }

    /// c₀, its value at 0 but for its rest.
    #[must_use]
    pub const fn middle(&self) -> f64 {
        self.terms[0]
    }

    /// The bound of what its terms leave out on [−1, 1].
    #[must_use]
    pub const fn rest(&self) -> f64 {
        self.rest
    }

    /// Whether it holds still: c₀ alone.
    #[must_use]
    pub const fn holds(&self) -> bool {
        self.count == 1
    }

    /// Σ cₖsᵏ, by Horner's rule with fused steps.
    #[must_use]
    pub fn at(&self, s: f64) -> f64 {
        if self.holds() {
            return self.terms[0];
        }
        self.terms().iter().rev().fold(0.0, |sum, term| sum.mul_add(s, *term))
    }

    /// Σ|cₖ|Rᵏ and the rest: no smaller than the function on the disc of a radius R ≤ 1 about 0,
    /// and than its terms on one of any radius.
    #[must_use]
    pub fn largest(&self, radius: f64) -> f64 {
        if self.holds() {
            return self.terms[0].abs() + self.rest;
        }
        let terms = self.terms().iter().rev();
        terms.fold(0.0, |sum: f64, term| sum.mul_add(radius, term.abs())) + self.rest
    }

    /// Σ|cₖ| from c₁ on: the furthest that its terms go from its middle, either way.
    #[must_use]
    pub fn around(&self) -> f64 {
        self.terms()[1..].iter().fold(0.0, |sum: f64, term| sum + term.abs())
    }

    /// Σ k|cₖ|Rᵏ⁻¹, no smaller than the derivative of its terms on the disc of a radius R about 0.
    #[must_use]
    pub fn steepest(&self, radius: f64) -> f64 {
        if self.holds() {
            return 0.0;
        }
        let terms = self.terms().iter().zip(&WHOLE).skip(1).rev();
        terms.fold(0.0, |sum: f64, (term, k)| sum.mul_add(radius, k * term.abs()))
    }

    /// The derivative of its terms at a place.
    #[must_use]
    pub fn slope_at(&self, s: f64) -> f64 {
        if self.holds() {
            return 0.0;
        }
        let terms = self.terms().iter().zip(&WHOLE).skip(1).rev();
        terms.fold(0.0, |sum: f64, (term, k)| sum.mul_add(s, k * term))
    }

    /// The first place from one on, up to 1, at which its terms come to one of two numbers between
    /// which they lie there; none where they stay between them.
    ///
    /// Each step goes as far as the value and the slope there, with the largest second derivative
    /// Σ k(k − 1)|cₖ|, let it without meeting either, so that no place is passed; the steps shrink
    /// as their squares where the terms cross the number, and by a share where they only touch it,
    /// and the search ends where a step is below 2⁻⁵⁰, or after 200 of them, at a place before the
    /// first. A line comes to the number toward which it goes where a quotient says, from its value
    /// at the place asked from.
    #[must_use]
    pub fn leaves(&self, low: f64, high: f64, from: f64) -> Option<f64> {
        if let [_, slope] = self.terms() {
            let end = if *slope > 0.0 { high } else { low };
            let place = from + ((end - self.at(from)) / slope).at_least(0.0);
            // What is left of two lines may have a slope of 0.
            return (*slope != 0.0 && place < 1.0).then_some(place);
        }
        let bends = self.terms().iter().zip(&WHOLE).skip(2);
        // From 0 on: an empty sum of Rust's is −0, by which a slope divides to −∞.
        let bend = bends.fold(0.0, |sum: f64, (term, k)| (k * (k - 1.0)).mul_add(term.abs(), sum));
        // The least t above 0 at which slope·t + bend·t²/2 is as large as a gap.
        let reaches = |gap: f64, slope: f64| {
            let gap = gap.at_least(0.0);
            let root = (slope * slope + 2.0 * bend * gap).sqrt();
            if slope < 0.0 {
                (root - slope) / bend
            } else if root > 0.0 {
                2.0 * gap / (slope + root)
            } else {
                f64::INFINITY
            }
        };
        let mut s = from;
        for _ in 0..200 {
            let (value, slope) = (self.at(s), self.slope_at(s));
            let step = reaches(high - value, slope).at_most(reaches(value - low, -slope));
            if s + step >= 1.0 {
                return None;
            }
            s += step;
            if step <= 1.0 / 1_125_899_906_842_624.0 {
                break;
            }
        }
        Some(s)
    }

    /// It and another.
    #[inline]
    #[must_use]
    pub fn plus(&self, other: &Self) -> Self {
        // Those after the last are 0, so that all are added in the processor's vectors.
        Self {
            terms: core::array::from_fn(|k| self.terms[k] + other.terms[k]),
            count: self.count.max(other.count),
            rest: self.rest + other.rest,
        }
    }

    /// It less another.
    #[inline]
    #[must_use]
    pub fn less(&self, other: &Self) -> Self {
        Self {
            terms: core::array::from_fn(|k| self.terms[k] - other.terms[k]),
            count: self.count.max(other.count),
            rest: self.rest + other.rest,
        }
    }

    /// It and a number.
    #[inline]
    #[must_use]
    pub fn raised(&self, by: f64) -> Self {
        Self {
            terms: core::array::from_fn(|k| self.terms[k] + if k == 0 { by } else { 0.0 }),
            count: self.count,
            rest: self.rest,
        }
    }

    /// What it has moved by since s = −1, where it is 0: its terms from s¹ on, and their sum there
    /// taken off, so that it rounds by how far it goes and not by how large it is.
    #[must_use]
    pub fn since_start(&self) -> Self {
        // c₁ − (c₂ − (c₃ − …)).
        let gone = self.terms()[1..].iter().rev().fold(0.0, |sum, term| term - sum);
        Self {
            terms: core::array::from_fn(|k| if k == 0 { gone } else { self.terms[k] }),
            count: self.count,
            rest: 2.0 * self.rest,
        }
    }

    /// It times a number. One that is not finite leaves nothing that a bound tells of.
    #[inline]
    #[must_use]
    pub fn scaled(&self, by: f64) -> Self {
        if by == 0.0 {
            return Self::ZERO;
        } else if !by.is_finite() {
            return Self {
                rest: f64::INFINITY,
                ..Self::still(by * self.terms[0])
            };
        }
        Self {
            terms: core::array::from_fn(|k| by * self.terms[k]),
            count: self.count,
            rest: self.rest * by.abs(),
        }
    }

    /// Its product with another.
    #[must_use]
    pub fn times(&self, other: &Self) -> Self {
        if other.count == 1 && other.rest == 0.0 {
            return self.scaled(other.terms[0]);
        }
        if self.count == 1 && self.rest == 0.0 {
            return other.scaled(self.terms[0]);
        }
        let mut product = Self::ZERO;
        let mut left = 0.0;
        for (j, one) in self.terms().iter().enumerate() {
            for (k, two) in other.terms().iter().enumerate() {
                match product.terms.get_mut(j + k) {
                    Some(term) => *term = one.mul_add(*two, *term),
                    None => left += (one * two).abs(),
                }
            }
        }
        product.count = (self.count + other.count - 1).min(ORDER + 1);
        product.rest = left + self.largest(1.0) * other.rest + self.rest * other.largest(1.0);
        product.shorten();
        product
    }

    /// What the terms from s²⁵ on of a function add up to at the most that lies no further from its
    /// value in the middle on a disc of a radius R than 1 lies from 2 to so many times Σ|qⱼ|Rʲ, j
    /// from 1 on (Cauchy's estimate).
    fn beyond(&self, times: f64) -> f64 {
        RADII.iter().fold(f64::INFINITY, |least, (radius, powers)| {
            let size = times * (self.largest(*radius) - self.rest - self.terms[0].abs());
            if size < 900.0 {
                least.at_most(exp2m1(size) * powers)
            } else {
                least
            }
        })
    }

    /// 2 to it: eₙ = (ln 2/n) Σ jqⱼeₙ₋ⱼ over its terms qⱼ. What it leaves out follows from how
    /// far the exponential moves on wider discs, by Cauchy's estimate, and from its own rest.
    #[must_use]
    pub fn exp2(&self) -> Self {
        let first = exp2(self.terms[0]);
        let mut power = Self::still(first);
        // What its own rest does to the whole, 2^r − 1 ≤ r for r up to 1.
        let factor = if self.rest <= 1.0 { self.rest } else { f64::INFINITY };
        if self.count == 1 {
            power.rest = first * factor;
            return power;
        }
        if self.count == 2 && self.rest == 0.0 {
            return Self::power(first, self.terms[1]);
        }
        let mut slopes = [0.0_f64; ORDER + 1];
        for (slope, (term, j)) in slopes.iter_mut().zip(self.terms().iter().zip(&WHOLE)) {
            *slope = LN_2 * j * term;
        }
        let slopes = &slopes[1..self.count];
        let steep = slopes.iter().fold(0.0, |sum: f64, slope| sum + slope.abs());
        // What counts for nothing, beside how far it moves.
        let least = LEAST * steep.at_most(1.0);
        let mut small = 0;
        for n in 1..=ORDER {
            let back = power.terms[n.saturating_sub(slopes.len())..n].iter().rev();
            let sum = slopes
                .iter()
                .zip(back)
                .fold(0.0, |sum: f64, (slope, term)| slope.mul_add(*term, sum));
            power.terms[n] = sum * INVERSES[n];
            power.count = n + 1;
            // Once as many terms as it looks back on are small, and the slopes add up to no more
            // than n, those after them are smaller.
            small = if power.terms[n].abs() <= least * first {
                small + 1
            } else {
                0
            };
            if small >= slopes.len() && steep <= WHOLE[n] {
                break;
            }
        }
        let cut = first * least.mul_add(WHOLE[ORDER], self.beyond(1.0));
        power.rest = (power.largest(1.0) + cut).mul_add(factor, cut);
        power.shorten();
        power
    }

    /// sin 2π and cos 2π of it: sₙ = (2π/n) Σ jqⱼcₙ₋ⱼ and cₙ = −(2π/n) Σ jqⱼsₙ₋ⱼ over its terms qⱼ.
    /// What they leave out follows as that of [`Series::exp2`], either being no larger on a disc
    /// than the exponential of 2π Σ|qⱼ|Rʲ, and from its own rest, 2π of which moves either as far.
    #[must_use]
    pub fn waves(&self) -> (Self, Self) {
        let (sine, cosine) = sin_cos2pi(self.terms[0]);
        let (mut sines, mut cosines) = (Self::still(sine), Self::still(cosine));
        let mut left = 0.0;
        if self.count > 1 {
            let mut slopes = [0.0_f64; ORDER + 1];
            for (slope, (term, j)) in slopes.iter_mut().zip(self.terms().iter().zip(&WHOLE)) {
                *slope = TAU * j * term;
            }
            let slopes = &slopes[1..self.count];
            let steep = slopes.iter().fold(0.0, |sum: f64, slope| sum + slope.abs());
            let least = LEAST * steep.at_most(1.0);
            let mut small = 0;
            for n in 1..=ORDER {
                let from = n.saturating_sub(slopes.len());
                let sum = |terms: &[f64; ORDER + 1]| {
                    let back = terms[from..n].iter().rev();
                    let products = slopes.iter().zip(back);
                    products.fold(0.0, |sum: f64, (slope, term)| slope.mul_add(*term, sum))
                };
                let (up, down) = (sum(&cosines.terms), sum(&sines.terms));
                (sines.terms[n], cosines.terms[n]) = (up * INVERSES[n], -down * INVERSES[n]);
                (sines.count, cosines.count) = (n + 1, n + 1);
                // As for a power of 2.
                small = if sines.terms[n].abs().at_least(cosines.terms[n].abs()) <= least {
                    small + 1
                } else {
                    0
                };
                if small >= slopes.len() && steep <= WHOLE[n] {
                    break;
                }
            }
            left = least.mul_add(WHOLE[ORDER], self.beyond(TAU * LOG2_E));
        }
        let rest = TAU.mul_add(self.rest, left);
        for wave in [&mut sines, &mut cosines] {
            wave.rest = rest;
            wave.shorten();
        }
        (sines, cosines)
    }

    /// log₂ of it, none where its first term is not above 0 or where the others may take it
    /// halfway to 0 within the unit disc.
    #[must_use]
    pub fn log2(&self) -> Option<Self> {
        let first = self.terms[0];
        if first.is_nan() || first <= 0.0 {
            return None;
        }
        let mut logarithm = Self::still(log2(first));
        let moving = |radius: f64| self.largest(radius) - self.rest - first;
        if moving(1.0) + self.rest > 0.5 * first {
            return None;
        }
        // What counts for nothing, beside how far it moves.
        let least = LEAST * (moving(1.0) / first);
        // k times each term: rₙ·n·log₂ e = r₀·mₙ + Σ mⱼrₙ₋ⱼ.
        let mut slopes = [0.0_f64; ORDER + 1];
        let back = self.count - 1;
        let mut small = 0;
        for n in 1..=ORDER {
            let from = n.saturating_sub(back).max(1);
            let terms = slopes[from..n].iter().zip(self.terms[1..=n - from].iter().rev());
            let sum = terms.fold(0.0, |sum: f64, (slope, term)| slope.mul_add(*term, sum));
            slopes[n] = (WHOLE[n] * LOG2_E).mul_add(self.terms[n], -sum) / first;
            logarithm.terms[n] = slopes[n] * INVERSES[n];
            logarithm.count = n + 1;
            small = if n >= back && slopes[n].abs() <= least {
                small + 1
            } else {
                0
            };
            if small >= back {
                break;
            }
        }
        // On a disc where the others of its terms add up to a share x of its first, no more than
        // a half, its logarithm lies within −log₂(1 − x) ≤ 2x of the first's.
        let left = RADII.iter().fold(f64::INFINITY, |least, (radius, powers)| {
            let share = moving(*radius) / first;
            if share <= 0.5 {
                least.at_most(2.0 * share * powers)
            } else {
                least
            }
        });
        let near = 2.0 * LOG2_E * self.rest / first;
        logarithm.rest = if back == 0 {
            near
        } else {
            near + left + least * WHOLE[ORDER]
        };
        logarithm.shorten();
        Some(logarithm)
    }

    /// Its integral from 0.
    #[must_use]
    pub fn integral(&self) -> Self {
        let mut whole = Self::ZERO;
        for (n, term) in self.terms().iter().enumerate() {
            match whole.terms.get_mut(n + 1) {
                Some(slot) => *slot = term * INVERSES[n + 1],
                None => whole.rest += term.abs() / (WHOLE[ORDER] + 1.0),
            }
        }
        whole.count = (self.count + 1).min(ORDER + 1);
        whole.rest += self.rest;
        whole.shorten();
        whole
    }

    /// Leaves its last terms to its rest where they are 0, or below 2⁻⁶⁴ of its size together.
    fn shorten(&mut self) {
        let least = LEAST
            * self
                .terms()
                .iter()
                .fold(0.0, |most: f64, term| most.at_least(term.abs()));
        let mut left = 0.0;
        while self.count > 1 && left + self.terms[self.count - 1].abs() <= least {
            self.count -= 1;
            left += self.terms[self.count].abs();
            self.terms[self.count] = 0.0;
        }
        self.rest += left;
        if self.rest.is_nan() {
            // 0 times a rest without a bound, among others.
            self.rest = f64::INFINITY;
        }
    }
}

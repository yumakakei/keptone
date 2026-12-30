// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The output's kernel (docs/MATH.md §12.9): from values of a signal at any instants, weighted
//! for an integral over time, to samples of what the host's band holds of the signal.
//!
//! The kernel is an ideal low-pass filter's under a Kaiser window, h(t) = 2c sinc(2ct) ·
//! I₀(36√(1 − (t/ℓ)²))/I₀(36) with t and its half length ℓ in host samples. An output is
//! ∫ h(n − τ)S(τ) dτ, and its integral's nodes lie anywhere; so each value is first spread onto a
//! grid of quarters of a sample, by [`Cell`], and an output is a sum of [`Kernel`]'s taps times
//! the grid's values, whose taps hold the kernel and undo the spreading within the band.

use core::f64::consts::{FRAC_1_PI, TAU};

use crate::eft::{fast_two_sum, two_product, two_sum};
use crate::panel::Eight;
use crate::spreading::{SPREAD, UNDOING};
use crate::{MinMax, room, sin_cos2pi};

/// How many points the grid has a host sample.
pub const POINTS: usize = 4;

/// How many of the grid's points a value is spread onto.
pub const WIDTH: usize = 16;

/// β of the kernel's window.
const WINDOW: f64 = 36.0;

/// How many steps of the grid past the window's end the taps go at least, beyond which they add up
/// to less than 2⁻⁶⁰ of the kernel.
const PAST: usize = 8;

/// The count of the sums that each side of an output is added up in: the taps reach a multiple of
/// it on either side.
const LANES: usize = 16;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// What lies between two points of the grid, p and p + 1: Σ vsᵐ of the values v at their places s,
/// from −1 at p to 1 at p + 1, for m from 0 to 15.
///
/// A value is spread onto the 16 points about it, p − 7 to p + 8, with the weights
/// φ(d) = I₀(43√(1 − (d/8)²))/I₀(43) at each point's distance d in steps, 0 from 8 steps on (MATH
/// §12.9). Between p and p + 1 each weight is a polynomial of degree 15 in the value's place,
/// within 2⁻⁶² of φ, so that these sums hold all that any number of values there give the points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell([f64; WIDTH]);

impl Cell {
    /// One with nothing in it.
    pub const EMPTY: Self = Self([0.0; WIDTH]);

    /// Adds eight values at their places, from −1 to 1, each to one of some cells, and none where there is no
    /// such one. Each vsᵐ is within mu of itself: four of them by at most three products, and each four after
    /// them by one with s⁴.
    #[inline]
    pub fn add_to(cells: &mut [Self], which: &[usize; 8], places: &Eight, values: &Eight) {
        let squares: Eight = core::array::from_fn(|i| places[i] * places[i]);
        let nodes = places.iter().zip(&squares).zip(values);
        for (which, ((&place, &square), &value)) in which.iter().zip(nodes) {
            let Some(cell) = cells.get_mut(*which) else {
                continue;
            };
            let ([odd, second], fourth) = ([[1.0, place, 1.0, place], [1.0, 1.0, square, square]], square * square);
            let mut powers: [f64; 4] = core::array::from_fn(|m| value * (odd[m] * second[m]));
            for sums in cell.0.as_chunks_mut::<4>().0 {
                *sums = core::array::from_fn(|m| sums[m] + powers[m]);
                powers = powers.map(|power| power * fourth);
            }
        }
    }

    /// Adds what values at places side by side have come to.
    pub fn add_run(&mut self, run: &Run) {
        for (own, [a, b, c, d]) in self.0.iter_mut().zip(run.0) {
            *own += (a + b) + (c + d);
        }
    }

    /// Spreads what it holds onto the points p − 7 to p + 8. What a value v gives a
    /// point is within 2.1u|v| of its share, beside φ's largest value, 1: the powers' roundings,
    /// the coefficients' and those of the fused steps, from the highest power down.
    #[inline]
    pub fn spread(&self, points: &mut [f64; WIDTH]) {
        let mut given = [0.0_f64; WIDTH];
        for (coefficients, sum) in SPREAD.iter().zip(&self.0).rev() {
            for (given, coefficient) in given.iter_mut().zip(coefficients) {
                *given = coefficient.mul_add(*sum, *given);
            }
        }
        for (point, given) in points.iter_mut().zip(given) {
            *point += given;
        }
    }
}

/// Many values that lie between the same two points of the grid, as they are added up side by side before a
/// [`Cell`] takes them: Σ vsᵐ over every fourth of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run([[f64; 4]; WIDTH]);

impl Run {
    /// One with nothing in it.
    pub const EMPTY: Self = Self([[0.0; 4]; WIDTH]);

    /// Adds eight values at their places, from −1 to 1. Each vsᵐ is within mu of itself: s² and as many
    /// products as it is raised by, and one more for an odd m.
    #[inline]
    pub fn add(&mut self, places: &Eight, values: &Eight) {
        let squares: Eight = core::array::from_fn(|i| places[i] * places[i]);
        let mut powers: [Eight; 2] = [*values, core::array::from_fn(|i| values[i] * places[i])];
        for sums in self.0.as_chunks_mut::<2>().0 {
            for (sum, power) in sums.iter_mut().zip(&mut powers) {
                *sum = core::array::from_fn(|i| sum[i] + (power[i] + power[i + 4]));
                *power = core::array::from_fn(|i| power[i] * squares[i]);
            }
        }
    }
}

/// Why a kernel cannot be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The half length is no number, or so short that its transition alone, 36/(πℓ) cycles a
    /// sample from full to none, would put the filter's cut at 0 or below.
    Short,
    /// The memory of its taps cannot be had.
    Memory,
}

/// The kernel of a half length, as the taps that take the grid's values to an output.
#[derive(Debug, Clone, PartialEq)]
pub struct Kernel {
    /// The taps from −[`Kernel::reach`] to it, symmetric, as many as twice a multiple of
    /// [`LANES`] and one.
    taps: Vec<f64>,
    /// The filter's cut c, in cycles a host sample.
    cut: f64,
    /// ℓ, in host samples.
    half: f64,
    /// What [`Kernel::error`] gives.
    error: f64,
}

impl Kernel {
    /// The kernel of a half length of ℓ = `half` host samples (MATH §12.9).
    ///
    /// Its cut is c = 1/2 − 18/(πℓ) cycles a sample, so that its response is 1 up to
    /// [`Kernel::passband`] and 0 from the Nyquist frequency on. The taps are the convolution of h
    /// at the grid's points, h(m/4), with the filter that undoes the spreading, computed with two
    /// binary64 a number: I₀ by its power series \[DLMF-10.25 (10.25.2)\], whose terms are all
    /// positive; the sine of πcm/2 by [`sin_cos2pi`] at cm/4 taken exactly, within 2u of itself.
    ///
    /// # Errors
    ///
    /// Where the half length leaves no band, or its taps' memory cannot be had.
    pub fn new(half: f64) -> Result<Self, Refusal> {
        let cut = 0.5 - 0.5 * WINDOW * FRAC_1_PI / half;
        if !(half > 0.0 && half.is_finite() && cut > 0.0) {
            return Err(Refusal::Short);
        }
        let (sampled, taps) = Self::designed(4.0 * half, cut).ok_or(Refusal::Memory)?;
        Ok(Self {
            // The window's leak on both sides of the band and what the spreading leaves, below
            // 2⁻⁵³; each value of h within 3u of itself, which the filter that undoes the
            // spreading and the spreading pass on at most as they are, and each tap within u,
            // under the spreading's response alone: both at a quarter, the grid's step.
            error: U * 1.001 * 0.7623_f64.mul_add(magnitude(&taps), 0.75_f64.mul_add(sampled, 1.0)),
            taps,
            cut,
            half,
        })
    }

    /// The sum of |h| over the grid and the taps, for a window that ends `end` steps from its middle
    /// and a cut; none where the memory cannot be had.
    fn designed(end: f64, cut: f64) -> Option<(f64, Vec<f64>)> {
        let last = whole(end)?;
        let reach = reach_of(last)?;
        let mut kernel = room::empty(last.checked_add(1)?)?;
        kernel.push(Pair::of(2.0 * cut));
        let whole_window = bessel(Pair::of(0.25 * WINDOW * WINDOW));
        let square = Pair::product(end, end);
        let mut distance = 0.0;
        for _ in 1..=last {
            distance += 1.0;
            // (β²/4)(1 − (m/end)²), which bessel takes, by the product of the sum and the difference.
            let inside = Pair::sum(end, -distance).times(Pair::sum(end, distance)).over(square);
            let window = bessel(inside.times(Pair::of(0.25 * WINDOW * WINDOW))).over(whole_window);
            let (turns, rest) = two_product(0.25 * cut, distance);
            let (sine, cosine) = sin_cos2pi(turns);
            let sine = Pair::sum(sine, TAU * rest * cosine);
            kernel.push(
                sine.times(Pair::PER_PI)
                    .times(Pair::of(4.0))
                    .over(Pair::of(distance))
                    .times(window),
            );
        }
        let mut taps = room::filled(reach.checked_mul(2)?.checked_add(1)?, 0.0)?;
        for tap in 0..=reach {
            let at = |index: Option<usize>| index.and_then(|index| kernel.get(index)).copied();
            let value = UNDOING
                .iter()
                .enumerate()
                .fold(Pair::of(0.0), |sum, (step, (high, low))| {
                    let below = at(Some(tap.abs_diff(step)));
                    let above = if step > 0 { at(tap.checked_add(step)) } else { None };
                    let taken = [below, above].into_iter().flatten().fold(Pair::of(0.0), Pair::plus);
                    sum.plus(taken.times(Pair { high: *high, low: *low }))
                });
            taps[reach - tap] = value.high;
            taps[reach + tap] = value.high;
        }
        let sampled = kernel
            .iter()
            .skip(1)
            .fold(2.0 * cut, |sum, value| 2.0_f64.mul_add(value.high.abs(), sum));
        Some((sampled, taps))
    }

    /// How many steps of the grid the taps reach on either side of an output's instant: what is
    /// spread at an instant enters the outputs up to this and 8 steps from it.
    #[must_use]
    pub fn reach(&self) -> usize {
        self.taps.len() / 2
    }

    /// The same for a kernel of a half length of so many host samples that is not made; none where no
    /// count holds it.
    #[must_use]
    pub fn reach_at(half: f64) -> Option<usize> {
        reach_of(whole(4.0 * half)?)
    }

    /// ℓ, its half length in host samples.
    #[must_use]
    pub fn half(&self) -> f64 {
        self.half
    }

    /// The frequency in cycles a host sample up to which its response is 1, 1/2 − 36/(πℓ), below
    /// 0 where the transition takes the whole band.
    #[must_use]
    pub fn passband(&self) -> f64 {
        2.0_f64.mul_add(self.cut, -0.5)
    }

    /// How far its response lies at most from 1 up to [`Kernel::passband`], and from 0 from the
    /// Nyquist frequency on, however high: the window's leak past its main lobe, which is at most
    /// 2⁻⁵⁴ on either side of the band, what the spreading and its undoing leave, and the rounding
    /// of the taps as they are.
    #[must_use]
    pub fn error(&self) -> f64 {
        self.error
    }

    /// The taps, from [`Kernel::reach`] steps before an output's instant to as many after it.
    #[must_use]
    pub fn taps(&self) -> &[f64] {
        &self.taps
    }

    /// The output at an instant of the grid: the sum of the taps times the grid's values about it,
    /// `grid` those from [`Kernel::reach`] steps before the instant to as many after it. A slice of
    /// another length gives 0.
    ///
    /// Each side is taken from its end to the middle, in 16 sums, so that the many small terms are
    /// added up before the few large ones, and all of them by pairs.
    #[must_use]
    pub fn output(&self, grid: &[f64]) -> f64 {
        if grid.len() != self.taps.len() {
            return 0.0;
        }
        let (mut before, mut after) = ([0.0; LANES], [0.0; LANES]);
        let ((taps, last_taps), (values, last_values)) = (sides(&self.taps), sides(grid));
        let outer = taps.iter().zip(values).zip(last_taps.iter().zip(last_values).rev());
        for ((taps, values), (last_taps, last_values)) in outer {
            for (sum, (tap, value)) in before.iter_mut().zip(taps.iter().zip(values)) {
                *sum = tap.mul_add(*value, *sum);
            }
            for (sum, (tap, value)) in after.iter_mut().zip(last_taps.iter().zip(last_values)) {
                *sum = tap.mul_add(*value, *sum);
            }
        }
        for (sum, other) in before.iter_mut().zip(after) {
            *sum += other;
        }
        let mut count = LANES;
        while count > 1 {
            count /= 2;
            let (low, high) = before.split_at_mut(count);
            for (sum, other) in low.iter_mut().zip(high) {
                *sum += *other;
            }
        }
        let middle = self.reach();
        self.taps[middle].mul_add(grid[middle], before[0])
    }
}

/// The values before the middle one and those after it, in runs of 16.
fn sides(values: &[f64]) -> (&[[f64; LANES]], &[[f64; LANES]]) {
    let (before, from) = values.split_at(values.len() / 2);
    let after = from.get(1..).unwrap_or_default();
    (before.as_chunks().0, after.as_chunks().0)
}

/// The sum of the magnitudes of values.
fn magnitude(values: &[f64]) -> f64 {
    values.iter().map(|value| value.abs()).sum()
}

/// How many steps the taps of a kernel reach whose window ends after so many: as many as the filter that
/// undoes the spreading adds, up to a count that fills the vectors.
fn reach_of(last: usize) -> Option<usize> {
    last.checked_add(PAST)?.checked_next_multiple_of(LANES)
}

/// The whole part of a number from 0 on as a count, none where a count does not hold it.
fn whole(value: f64) -> Option<usize> {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a number from 0 on, which the conversion rounds down and holds at the largest count"
    )]
    let count = value.at_least(0.0) as usize;
    (count < usize::MAX).then_some(count)
}

/// I₀(x) from q = x²/4, its power series Σ qʲ/(j!)² to the first term below 2⁻⁸⁰ of the sum from
/// which on the terms fall by half at least.
fn bessel(quarter_square: Pair) -> Pair {
    const TINY: f64 = f64::from_bits((1023 - 80) << 52);
    let (mut term, mut sum, mut j) = (Pair::of(1.0), Pair::of(1.0), 0.0);
    loop {
        j += 1.0;
        term = term.times(quarter_square).over(Pair::of(j * j));
        sum = sum.plus(term);
        if term.high <= TINY * sum.high && 2.0 * quarter_square.high <= j * j {
            return sum;
        }
    }
}

/// A number as the sum of two binary64, the second at most half a step of the first; each of its
/// operations is within 16u² of its result relatively, sums of numbers of either sign of their
/// terms' magnitudes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pair {
    /// The nearest binary64.
    high: f64,
    /// The rest.
    low: f64,
}

impl Pair {
    /// 1/π.
    const PER_PI: Self = Self {
        high: FRAC_1_PI,
        low: f64::from_bits(0xbc76_b01e_c541_7056),
    };

    /// A binary64 itself.
    const fn of(value: f64) -> Self {
        Self { high: value, low: 0.0 }
    }

    /// The sum of two binary64, exactly.
    fn sum(first: f64, second: f64) -> Self {
        let (high, low) = two_sum(first, second);
        Self { high, low }
    }

    /// The product of two binary64, exactly where it does not underflow.
    fn product(first: f64, second: f64) -> Self {
        let (high, low) = two_product(first, second);
        Self { high, low }
    }

    /// Their sum.
    fn plus(self, other: Self) -> Self {
        let highs = Self::sum(self.high, other.high);
        let lows = Self::sum(self.low, other.low);
        let (high, low) = fast_two_sum(highs.high, highs.low + lows.high);
        let (high, low) = fast_two_sum(high, low + lows.low);
        Self { high, low }
    }

    /// Their product.
    fn times(self, other: Self) -> Self {
        let highs = Self::product(self.high, other.high);
        let crossed = self.high.mul_add(other.low, self.low.mul_add(other.high, highs.low));
        let (high, low) = fast_two_sum(highs.high, crossed);
        Self { high, low }
    }

    /// Their quotient, by the binary64 quotient and that of what it leaves.
    fn over(self, other: Self) -> Self {
        let quotient = self.high / other.high;
        let left = self.plus(other.times(Self::of(-quotient)));
        let (high, low) = fast_two_sum(quotient, left.high / other.high);
        Self { high, low }
    }
}

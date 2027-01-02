// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The feedback of docs/MATH.md §9: a step of FB's scale κ (§9.1), and the
//! delay-free solution of loops through several operators (§9.6), a search for the
//! root of one equation inside a bracket, or for that of as many as there are outputs
//! that feed back, which the graph's evaluation asks for at
//! each instant at which it takes the loops. A self-loop's solution is Kepler's
//! equation's (§9.4, `keptone_math::lanes::sin2pi_fed`), and what lags is
//! `crate::graph::evaluation::flow`'s (§9.5).
//!
//! Each function documents its error against the law's exact value at its binary64
//! inputs; tests/feedback.rs holds κ to its law and tests/stretches.rs what the
//! loops give to exact values.

use std::f64::consts::TAU;

use keptone_math::MinMax;
use keptone_math::room::filled;

use crate::binary64::{finite, scaled};
use crate::steps::between;

/// 2⁻⁷, κ at FB 1, the slope of its first step.
const FIRST_STEP: f64 = 1.0 / 128.0;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// 1/(2π), a radian in turns.
const ONE_RADIAN: f64 = 1.0 / TAU;

/// κ of MATH §9.1 in turns per unit of output at a FB: 2^(FB − 8) at FB 1 to 7,
/// and at the whole FBs above as that formula gives them; linear between
/// whole FBs (§0.6), from 0 at FB 0; and along its first step below 0, where κ
/// and the feedback are inverted. At FB 0 κ is 0, its feedback edge staying
/// in the graph (§8.1), where a stage gives its operators' plain outputs.
///
/// Exact at whole FBs, binary64's largest finite number where 2^(FB − 8) lies
/// beyond it, and below 0, where it is FB·2⁻⁷, but where it is subnormal;
/// between whole FBs the steps and their difference are exact, and the fused
/// step rounds within u|κ|.
#[must_use]
pub fn kappa(fb: f64) -> f64 {
    if fb < 0.0 {
        return fb * FIRST_STEP;
    }
    between(fb, |whole| if whole <= 0.0 { 0.0 } else { scaled(1.0, whole - 8.0) })
}

/// 2¹⁰²⁰, beyond which a loop's fixed point is solved at an eighth of its scale.
const TWO_TO_1020: f64 = f64::from_bits((1023 + 1020) << 52);

/// The points of a search after which it halves its bracket at every step.
const STEPS: u32 = 16;

/// A search for a root inside a bracket at whose ends the function has its two signs, below 0 at
/// the lower: what is left of the bracket, and the points taken.
///
/// Each point takes the place of the end on its side of the root, and the next is where a
/// method's step leads, or the bracket's middle where that step leaves it \[ODELL-GOODING\].
/// The methods here take a few points; after [`STEPS`] of them the middle alone is taken, so
/// that the search ends for any function, at the latest where no number is left inside.
#[derive(Debug, Clone, Copy)]
struct Search {
    low: f64,
    high: f64,
    points: u32,
}

impl Search {
    /// One that has taken no point yet.
    const fn new(low: f64, high: f64) -> Self {
        Self { low, high, points: 0 }
    }

    /// Whether a point lies inside what is left of the bracket.
    fn holds(&self, point: f64) -> bool {
        self.low < point && point < self.high
    }

    /// Takes a point by the function's value there: false where it is 0, the point the root, or
    /// no number.
    fn take(&mut self, point: f64, value: f64) -> bool {
        if value > 0.0 {
            self.high = point;
        } else if value < 0.0 {
            self.low = point;
        } else {
            return false;
        }
        self.points = self.points.saturating_add(1);
        true
    }

    /// The point after the one just taken, from where a method's step leads; none where no
    /// number is left inside the bracket.
    fn next(&self, point: f64, stepped: f64) -> Option<f64> {
        let next = if self.points < STEPS && self.holds(stepped) {
            stepped
        } else {
            self.low + (self.high - self.low) / 2.0
        };
        (next.to_bits() != point.to_bits()).then_some(next)
    }
}

/// What a fed-back signal y gives at a value of it: the output that feeds back, G(y), and G′(y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fed {
    /// G(y).
    pub(crate) value: f64,
    /// G′(y).
    pub(crate) slope: f64,
}

/// The delay-free solution y = G(y) of loops through several operators of one of which the
/// output feeds back, y (MATH §9.6): Newton on F(y) = y − G(y) inside
/// [−|bound|, |bound|], a bound of |G|, from a start ([`Search`]), stopping where a
/// step moves y by at most 2u of itself, or the phase that hears the most of it, κ turns a unit, by
/// 2u radians.
///
/// The loops' gain B lies below 1 wherever the engine asks for it, at or below
/// `feedback.relaxation_onset`, so that F′ = 1 − G′ ≥ 1 − B > 0: the
/// root is unique, and the last step's y lies within the residual's error, the
/// error of G at its binary64 inputs and u(|y| + |G|), over |F′|, of it, but
/// for a term of the second order in the step, which the stopping rule makes
/// negligible.
///
/// Where y's start or the bound lies beyond 2¹⁰²⁰, at which the bracket's width
/// and y − G could leave binary64 though the root does not, it solves for y/8
/// instead and takes the root up by 8 again.
pub(crate) fn fixed_point(start: f64, bound: f64, kappa: f64, mut fed: impl FnMut(f64) -> Fed) -> f64 {
    if start.abs().at_least(bound.abs()) <= TWO_TO_1020 {
        return fixed(start, bound, kappa, fed);
    }
    let down = |value: f64| value / 8.0;
    let root = fixed(down(start), down(bound), finite(kappa * 8.0), |value| {
        let at = fed(finite(value * 8.0));
        Fed {
            value: down(at.value),
            slope: at.slope,
        }
    });
    finite(root * 8.0)
}

/// [`fixed_point`]'s root at values within 2¹⁰²⁰.
fn fixed(start: f64, bound: f64, kappa: f64, mut fed: impl FnMut(f64) -> Fed) -> f64 {
    let reach = bound.abs();
    let mut search = Search::new(-reach, reach);
    let mut value = start.at_least(-reach).at_most(reach);
    loop {
        let at = fed(value);
        let residual = finite(value - at.value);
        if !search.take(value, residual) {
            return value;
        }
        let slope = finite(1.0 - at.slope);
        let step = -residual / slope;
        let stepped = value + step;
        if step.abs() <= 2.0 * U * value.abs().at_least(ONE_RADIAN / kappa.abs()) {
            return stepped.at_least(search.low).at_most(search.high);
        }
        let Some(next) = search.next(value, stepped) else {
            return value;
        };
        value = next;
    }
}

/// Room for the search for several outputs at once ([`fixed_points`]).
#[derive(Debug, Clone)]
pub(crate) struct Points {
    /// Where the search stands.
    pub(crate) values: Vec<f64>,
    /// How large each output is at the most.
    pub(crate) bounds: Vec<f64>,
    /// Where a step leads to.
    tried: Vec<f64>,
    /// The outputs there, and how much each grows with another, row by row.
    outputs: Vec<f64>,
    slopes: Vec<f64>,
    /// The step.
    step: Vec<f64>,
}

impl Points {
    /// Room for so many outputs, none where the memory cannot be had.
    pub(crate) fn new(count: usize) -> Option<Self> {
        Some(Self {
            values: filled(count, 0.0)?,
            bounds: filled(count, 0.0)?,
            tried: filled(count, 0.0)?,
            outputs: filled(count, 0.0)?,
            slopes: filled(count.checked_mul(count)?, 0.0)?,
            step: filled(count, 0.0)?,
        })
    }
}

/// A largest |yⱼ − Gⱼ(y)|/gⱼ of 2⁻⁴⁰, from which on a whole step of [`fixed_points`] that does not halve it is
/// taken for one of its roundings.
const NEAR: f64 = f64::from_bits((1023 - 40) << 52);

/// The delay-free solution y = G(y) of several outputs that feed back (MATH §9.6), from where the
/// room's values stand, G at the most as large as its bounds: Newton's steps for all of them, each
/// halved until the largest of the |yⱼ − Gⱼ(y)|/gⱼ falls. `given` gives G at some values, and how much
/// each of it grows with each of these, row by row.
///
/// The largest eigenvalue of the sizes of these slopes lies below 1 wherever the engine asks for it, so that y − G(y)
/// has one root and a derivative that is nowhere singular: along a step what is left falls in
/// proportion to the step at first, so that one that is short enough lowers it. The search ends at the latest where no
/// step that moves a value does, which is where the roundings of G are all that is left.
pub(crate) fn fixed_points(points: &mut Points, count: usize, mut given: impl FnMut(&[f64], &mut [f64], &mut [f64])) {
    let Points {
        values,
        bounds,
        tried,
        outputs,
        slopes,
        step,
    } = points;
    let (values, tried, outputs, step) = (
        &mut values[..count],
        &mut tried[..count],
        &mut outputs[..count],
        &mut step[..count],
    );
    let (bounds, slopes) = (&bounds[..count], &mut slopes[..count * count]);
    for (value, bound) in values.iter_mut().zip(bounds) {
        *value = value.at_least(-bound).at_most(*bound);
    }
    let left = |values: &[f64], outputs: &[f64]| {
        let off = values.iter().zip(outputs).zip(bounds);
        let sounding = off.filter(|(_, bound)| **bound > 0.0);
        sounding.fold(0.0_f64, |most, ((value, output), bound)| {
            most.at_least((value - output).abs() / bound)
        })
    };
    given(values, outputs, slopes);
    let mut size = left(values, outputs);
    while size > 4.0 * U {
        for ((step, output), value) in step.iter_mut().zip(&*outputs).zip(&*values) {
            *step = output - value;
        }
        solve(slopes, step);
        if !step.iter().all(|step| step.is_finite()) {
            return;
        }
        let (before, mut share) = (size, 1.0);
        loop {
            for ((tried, value), step) in tried.iter_mut().zip(&*values).zip(&*step) {
                *tried = step.mul_add(share, *value);
            }
            if tried
                .iter()
                .zip(&*values)
                .all(|(tried, value)| tried.to_bits() == value.to_bits())
            {
                return;
            }
            given(tried, outputs, slopes);
            let own = left(tried, outputs);
            if own < size {
                values.copy_from_slice(tried);
                size = own;
                break;
            }
            share /= 2.0;
        }
        if size < NEAR && size > before / 2.0 {
            return;
        }
    }
}

/// Solves (I − D)x = e for x in e's place, D given row by row and lost, without exchanging rows: the sizes of D's
/// entries have a largest eigenvalue below 1, so that no pivot comes to 0.
fn solve(slopes: &mut [f64], given: &mut [f64]) {
    let count = given.len();
    for (place, slope) in slopes.iter_mut().enumerate() {
        *slope = if place % (count + 1) == 0 {
            1.0 - *slope
        } else {
            -*slope
        };
    }
    for pivot in 0..count {
        for row in pivot + 1..count {
            let share = slopes[count * row + pivot] / slopes[count * pivot + pivot];
            for column in pivot + 1..count {
                slopes[count * row + column] -= share * slopes[count * pivot + column];
            }
            given[row] -= share * given[pivot];
        }
    }
    for row in (0..count).rev() {
        let own = (row + 1..count).fold(given[row], |own, column| {
            own - slopes[count * row + column] * given[column]
        });
        given[row] = own / slopes[count * row + row];
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use keptone_math::{MinMax, sin_cos2pi};

    use super::{Points, STEPS, Search, U, fixed_points};

    /// Three outputs that hear one another and themselves, each a sine of what it hears of the three: whatever their phases
    /// are, the search finds where they give themselves, from as far away as they can be, within the
    /// roundings of what they hear over how far their gain lies from 1; at gains that bring that within a twentieth,
    /// and of a size that binary64 hardly holds.
    #[test]
    fn several_outputs_are_found_wherever_the_search_starts() {
        let mut state = 0x706f_696e_7473_u64;
        let mut unit = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            f64::from(u32::try_from(state >> 32).expect("32 bits")) / 4_294_967_296.0
        };
        let (mut points, mut most, mut worst) = (Points::new(3).expect("room"), 0, 0.0_f64);
        for case in 0..3000 {
            // Gains of 2⁻²⁰ to 2²⁰, and as much of each output heard, by its gain, as leaves the sum of a row below 1.
            let gains: [f64; 3] = core::array::from_fn(|_| keptone_math::exp2(40.0 * unit() - 20.0));
            // At times 2⁹⁰⁰ times as large.
            let loudest = if case % 7 == 0 {
                f64::from_bits((1023 + 900) << 52)
            } else {
                1.0
            };
            let gains = gains.map(|gain| gain * loudest);
            let row_sum = [0.5, 0.9, 0.95][case % 3];
            let heard: [[f64; 3]; 3] = core::array::from_fn(|_| {
                let shares: [f64; 3] = core::array::from_fn(|_| unit() - 0.5);
                let sum: f64 = shares.iter().map(|share| share.abs()).sum();
                core::array::from_fn(|column| row_sum * shares[column] / sum / (TAU * gains[column]))
            });
            let phases: [f64; 3] = core::array::from_fn(|_| unit());
            let at = |values: &[f64], row: usize| -> [f64; 2] {
                let turns = heard[row]
                    .iter()
                    .zip(values)
                    .fold(phases[row], |sum, (share, value)| share.mul_add(*value, sum));
                let (sine, cosine) = sin_cos2pi(turns);
                [gains[row] * sine, TAU * gains[row] * cosine]
            };
            for (place, value) in points.values.iter_mut().enumerate() {
                *value = [-2.0, 0.3, 2.0][(case + place) % 3] * gains[place];
            }
            points.bounds.copy_from_slice(&gains);
            let mut asked = 0;
            fixed_points(&mut points, 3, |values, outputs, slopes| {
                asked += 1;
                for row in 0..3 {
                    let [output, slope] = at(values, row);
                    outputs[row] = output;
                    for column in 0..3 {
                        slopes[3 * row + column] = slope * heard[row][column];
                    }
                }
            });
            most = most.max(asked);
            for row in 0..3 {
                let [output, _] = at(&points.values, row);
                let left = (points.values[row] - output).abs() / gains[row];
                assert!(left <= 16.0 * U, "case {case}: {left:e} after {asked}");
                worst = worst.at_least(left);
            }
        }
        println!("{most} at the most, within {:.1}u", worst / U);
        assert!(most <= 40, "{most}");
    }

    /// A search ends at the numbers on either side of a function's change of sign whatever step a
    /// method takes from each point: none, one that creeps, one that leads out of the bracket, one
    /// back to where it was; within the points at which it takes the method's steps, and a halving for each binary
    /// place from the bracket's width to the least that a number there has.
    #[test]
    fn a_search_ends_whatever_its_steps() {
        type Step = fn(f64) -> f64;
        let steps: [Step; 6] = [
            |_| f64::NAN,
            |_| 1e-300,
            |_| -1e-9,
            |point| if point > 0.0 { -1e300 } else { 1e300 },
            |_| 0.0,
            |point| -point,
        ];
        for (n, step) in steps.into_iter().enumerate() {
            for root in [0.3, -0.7, 1e-12, 0.999_999] {
                let mut search = Search::new(-1.0, 1.0);
                let mut point = 0.5;
                let mut points = 0;
                // The last points below the change and above it.
                let mut ends = [-1.0, 1.0];
                loop {
                    points += 1;
                    assert!(points <= STEPS + 100, "step {n}, {root}: {point:e}");
                    let value = if point < root { -1.0 } else { 1.0 };
                    ends[usize::from(value > 0.0)] = point;
                    assert!(search.take(point, value));
                    match search.next(point, point + step(point)) {
                        Some(next) => point = next,
                        None => break,
                    }
                }
                let [below, above] = ends;
                assert!(below < root && root <= above, "step {n}, {root}: {ends:?}");
                assert!(above <= below.next_up().next_up(), "step {n}, {root}: {ends:?}");
            }
        }
        // A point that is the root, or whose value is no number, ends it.
        let mut search = Search::new(-1.0, 1.0);
        assert!(!search.take(0.5, 0.0) && !search.take(0.5, f64::NAN));
    }
}

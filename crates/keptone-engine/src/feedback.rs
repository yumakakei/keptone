// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The feedback of docs/MATH.md §9: a step of FB's scale κ (§9.1), and the
//! delay-free solution of a loop through several operators (§9.6), a search for the
//! root of one equation inside a bracket, which the graph's evaluation asks for at
//! each instant at which it takes the loop. A self-loop's solution is Kepler's
//! equation's (§9.4, `keptone_math::lanes::sin2pi_fed`), and what lags is
//! `crate::graph::evaluation::flow`'s (§9.5).
//!
//! Each function documents its error against the law's exact value at its binary64
//! inputs; tests/feedback.rs holds κ to its law and tests/stretches.rs what the
//! loops give to exact values.

use std::f64::consts::TAU;

use keptone_math::MinMax;

use crate::binary64::{finite, scaled};
use crate::steps::between;

/// 2⁻⁷, κ at FB 1, the slope of its first step.
const FIRST_STEP: f64 = 1.0 / 128.0;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// 1/(2π): where |Θ| = 1 in turns, below which the stopping rule is absolute.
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

/// x − round(x), exactly: a phase in turns reduced to a half turn.
fn reduced(turns: f64) -> f64 {
    turns - turns.round_ties_even()
}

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

/// What a fed-back signal Y gives at a value of it: the phase in turns of the
/// operator that it enters, θ + μ + κY, by which the stopping rules measure a
/// step; the output that feeds back, G(Y); and G′(Y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fed {
    /// θ + μ + κY of the operator that the feedback enters, in turns.
    pub(crate) turns: f64,
    /// G(Y).
    pub(crate) value: f64,
    /// G′(Y).
    pub(crate) slope: f64,
}

/// The delay-free solution y = G(y) of a loop through several operators
/// (MATH §9.6), y the output that feeds back: Newton on F(y) = y − G(y) inside
/// [−|bound|, |bound|], a bound of |G|, from a start ([`Search`]), stopping where a
/// step moves the fed-back phase by at most 2u·max(1/(2π), |θ + μ + κy|) turns,
/// that phase reduced to a half turn.
///
/// The loop's gain B lies below 1 wherever the engine asks for it, at or below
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
            turns: at.turns,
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
        if (step * kappa).abs() <= 2.0 * U * reduced(at.turns).abs().at_least(ONE_RADIAN) {
            return stepped.at_least(search.low).at_most(search.high);
        }
        let Some(next) = search.next(value, stepped) else {
            return value;
        };
        value = next;
    }
}

#[cfg(test)]
mod tests {
    use super::{STEPS, Search};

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

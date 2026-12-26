// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Functions at many values at once (docs/MATH.md §9.4, §12.1).
//!
//! The sine is `mutos-math`'s, which takes a slice in batches by kernels in assembly for
//! the [`Level`] of instructions that it is given, within the bound of [`crate::sin2pi`]. Who
//! takes it asks for the level once, off the audio thread ([`Level::best`]).
//!
//! The solver of Kepler's equation is written so that no value's way depends on a branch,
//! both sides of a choice computed and one of them taken: the compiler then takes the values
//! side by side in the processor's vectors, as many as they hold (docs/DESIGN.md §10.2). A
//! value's result meets the bound that the solver at one value meets, wherever it lies and
//! whatever lies beside it. The few values at which it would need more than its common way
//! take the solver at one value afterwards.
//!
//! On an i7-1360P's performance core, x86-64-v3, a sine takes 0.65 ns a value where
//! [`crate::sin2pi`] takes 1.6, and a solution of Kepler's equation 26 where
//! [`crate::kepler::solve`] takes 99 (32 values at a time, the best of 7 runs of 4000 at
//! 4.9 GHz).

use core::f64::consts::TAU;

use crate::MinMax;
use crate::kepler::{CUSP_BELOW, ONE_RADIAN, U, cubic_starter, residual_below, residual_past, solve};

pub use mutos_math::level::Level;
pub use mutos_math::slices::sin2pi;

/// How many values a pass takes, whose working numbers lie on the stack.
const PASS: usize = 32;

/// Kepler's equation at each phase, in turns, and its β ([`crate::kepler::solve`]):
/// the solution in turns takes the phase's place, as many as both slices hold.
///
/// Every phase of a pass takes the steps that the one with the most needs, and one
/// that has its solution keeps it.
pub fn kepler(phases: &mut [f64], betas: &[f64]) {
    for (phases, betas) in phases.chunks_mut(PASS).zip(betas.chunks(PASS)) {
        pass(phases, betas);
    }
}

/// [`kepler`] at the values of a pass.
fn pass(phases: &mut [f64], betas: &[f64]) {
    let count = phases.len().min(betas.len()).min(PASS);
    let (phases, betas) = (&mut phases[..count], &betas[..count]);
    // The scalar solver's variables: r, ε, τ, the bracket and its first top, and
    // whether the top is still that bound; whether the value has yet to be solved,
    // and whether it is one that the scalar form takes. The last three are 1 for yes
    // and 0 for no, which the compiler takes side by side as it takes the numbers.
    let mut given = [0.0; PASS];
    let [mut reduced, mut epsilons, mut turns] = [[0.0; PASS]; 3];
    let [mut lows, mut highs, mut ceilings] = [[0.0; PASS]; 3];
    let [mut bounds, mut opens, mut others] = [[1.0; PASS]; 3];
    given[..count].copy_from_slice(phases);
    for i in 0..count {
        let r = (phases[i] - phases[i].round_ties_even()).abs();
        let beta = betas[i];
        let epsilon = beta / TAU;
        let ceiling = (r + epsilon).at_most(0.5);
        let (start, vanishes) = cubic_starter(TAU * r, beta);
        turns[i] = (start / TAU).at_least(r).at_most(ceiling);
        reduced[i] = r;
        epsilons[i] = epsilon;
        lows[i] = r;
        highs[i] = ceiling;
        ceilings[i] = ceiling;
        // But at the exact root of Φ = 0, where the solver refuses a number, and where Φ
        // is so small at β = 1 that the starter's cubic gives none. At the other exact
        // roots, of Φ = π and at β = 0, the bracket is the root alone.
        let common = r > 0.0 && (0.0..f64::INFINITY).contains(&beta) && !vanishes;
        opens[i] = if common { 1.0 } else { 0.0 };
        others[i] = if common { 0.0 } else { 1.0 };
    }
    let mut left = 1;
    while left > 0 {
        left = 0_u64;
        for i in 0..count {
            let (tau, r, beta, epsilon) = (turns[i], reduced[i], betas[i], epsilons[i]);
            let (low, high, ceiling) = (lows[i], highs[i], ceilings[i]);
            let (bound, open) = (bounds[i], opens[i] > 0.5);
            let past = residual_past(tau, r, beta, epsilon);
            let below = residual_below(tau, r, beta, epsilon, 1.0 - beta);
            let (f, slope) = if tau >= CUSP_BELOW { past } else { below };
            let (above, under) = (f > 0.0, f < 0.0);
            let next_high = if above { tau } else { high };
            let next_bound = if above { 0.0 } else { bound };
            let next_low = if under { tau } else { low };
            let step = -f / slope;
            let last = step.abs() <= 2.0 * U * tau.abs().at_least(ONE_RADIAN);
            let next = tau + step;
            let ended = next.at_least(r).at_most(ceiling);
            let middle = f64::midpoint(next_low, next_high);
            let outside = if next >= next_high && next_bound > 0.5 {
                next_high
            } else {
                middle
            };
            let inside = if next_low < next && next < next_high {
                next
            } else {
                outside
            };
            // At a root the step is 0, and the last; and where the next point is the one
            // just taken, no number is left inside the bracket.
            let solved = if last { ended } else { inside };
            let goes_on = open && !last && inside - tau != 0.0;
            turns[i] = if open { solved } else { tau };
            lows[i] = if open { next_low } else { low };
            highs[i] = if open { next_high } else { high };
            bounds[i] = if open { next_bound } else { bound };
            opens[i] = if goes_on { 1.0 } else { 0.0 };
            left += u64::from(goes_on);
        }
    }
    let mut remaining = 0_u64;
    for i in 0..count {
        let signed = given[i] - given[i].round_ties_even();
        phases[i] = if signed < 0.0 { -turns[i] } else { turns[i] };
        remaining += u64::from(others[i] > 0.5);
    }
    if remaining > 0 {
        for i in 0..count {
            if others[i] > 0.5 {
                phases[i] = solve(given[i], betas[i]).turns;
            }
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The reference functions at many values at once (docs/MATH.md §0.2, §12).
//!
//! Each is written so that no value's way depends on a branch, both sides of a choice
//! computed and one of them taken, by the kernels of the functions of one value: the
//! compiler then takes the values side by side in the processor's vectors, as many as
//! they hold (docs/DESIGN.md §10.2). A value's result meets the bound that the function
//! of one value meets, wherever it lies and whatever lies beside it. The few values at
//! which a form would need more than its common way, which no signal of the engine's
//! reaches but at the ends of binary64's range, take the function of one value
//! afterwards.
//!
//! On an i7-1360P's performance core, x86-64-v3, a sine takes 1.6 ns a value where
//! [`crate::sin2pi`] takes 3.6, a power of two 0.6 where [`crate::exp2`] takes 3.3,
//! and a solution of Kepler's equation 30 where [`crate::kepler::solve`] takes 130
//! (32 values at a time, the best of 7 runs of 4000 at 4.8 GHz).

use core::f64::consts::TAU;

use crate::MinMax;
use crate::exponential::{self, exp2_kernel};
use crate::kepler::{CUSP_BELOW, ONE_RADIAN, U, cubic_starter, residual_below, residual_past, solve};
use crate::trig::sin_cos2pi;

/// How many values a pass takes, whose working numbers lie on the stack.
const PASS: usize = 32;

/// sin 2πx at each value, x in turns, within 1 ulp of the correctly rounded result, as
/// [`crate::sin2pi`].
pub fn sin2pi(values: &mut [f64]) {
    for value in values {
        *value = sin_cos2pi(*value).0;
    }
}

/// 2^z at each value, within 1 ulp of the correctly rounded result, as [`crate::exp2`].
pub fn exp2(values: &mut [f64]) {
    let mut given = [0.0; PASS];
    for values in values.chunks_mut(PASS) {
        let given = &mut given[..values.len()];
        given.copy_from_slice(values);
        // 2^k is one factor where k lies within ±1022.
        let mut beyond = 0_u64;
        for value in values.iter_mut() {
            let k = value.round_ties_even();
            let within = k.abs() <= 1022.0;
            *value = exp2_kernel(*value - k) * power_of_two(k);
            beyond += u64::from(!within);
        }
        if beyond > 0 {
            for (value, &z) in values.iter_mut().zip(given.iter()) {
                *value = exponential::exp2(z);
            }
        }
    }
}

/// 2^k for an integral k within ±1022: k + 1023 as the exponent's bits, the lowest of
/// its sum with 2⁵² + 2⁵¹.
#[inline]
fn power_of_two(k: f64) -> f64 {
    /// 2⁵² + 2⁵¹ + 1023.
    const SHIFT: f64 = 6_755_399_441_056_767.0;
    f64::from_bits((k + SHIFT).to_bits() << 52)
}

/// Kepler's equation at each phase, in turns, and its β ([`crate::kepler::solve`]):
/// the solution in turns takes the phase's place, as many as both slices hold.
///
/// Every phase of a pass takes the steps that the one with the most needs, and one
/// that has its solution keeps it.
pub fn kepler(phases: &mut [f64], betas: &[f64], max_iterations: u64) {
    for (phases, betas) in phases.chunks_mut(PASS).zip(betas.chunks(PASS)) {
        pass(phases, betas, max_iterations);
    }
}

/// [`kepler`] at the values of a pass.
fn pass(phases: &mut [f64], betas: &[f64], max_iterations: u64) {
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
    let mut iterations = 0;
    let mut left = 1;
    while left > 0 && iterations < max_iterations {
        iterations += 1;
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
            // At a root the step is 0, and the last.
            let solved = if last { ended } else { inside };
            let goes_on = open && !last;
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
                phases[i] = solve(given[i], betas[i], max_iterations).turns;
            }
        }
    }
}

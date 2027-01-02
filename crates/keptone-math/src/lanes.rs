// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Functions at many values at once (docs/MATH.md §9.4, §12.1).
//!
//! The sine with the cosine, the power of 2 and the logarithm are `mutos-math`'s, which takes a
//! slice in batches by kernels in assembly for the [`Level`] of instructions that it is given,
//! within the bounds of the functions of one value. Who takes them asks for the level once, off
//! the audio thread (`keptone_kernels::level`).
//!
//! [`sin2pi_fed`] is the sine that hears itself. It is written so that no value's way depends
//! on a branch: the compiler then takes the values side by side in the processor's vectors, as
//! many as they hold (docs/DESIGN.md §10.2). A value's result meets its bound wherever it lies
//! and whatever lies beside it. The values whose β lies near 1 take the solver of Kepler's
//! equation at one value ([`crate::kepler::solve`]).
//!
//! On an i7-1360P's performance core, x86-64-v3, one that hears itself takes 4.4 ns for |β| up to
//! 0.17, 5.4 up to 0.7 and 7.7 beyond, where the solution of Kepler's equation and its sine take some
//! 130 one at a time (32 values at a time, the best of 60 runs of 500 at 4.9 GHz).

use crate::kepler::solve;

pub use mutos_math::level::Level;
pub use mutos_math::slices::{exp2, log2, sin_cos_2pi as sin_cos2pi};

/// How many values a pass takes, whose working numbers lie on the stack.
const PASS: usize = 64;

/// The largest |β| that goes side by side with others.
const LARGEST: f64 = 0.95;

/// The |β| up to which Halley's first step leaves what one more step takes.
const SHALLOW: f64 = 0.17;

/// The step after which none is left to take, 2⁻¹⁴: what a step leaves goes as its fourth power,
/// no more than 9.3 times that for a β of up to [`LARGEST`], here 1.2 u.
const LAST: f64 = 1.0 / 16_384.0;

/// How many steps a pass takes at the most. Three are the most that were ever asked for.
const STEPS: usize = 8;

/// The terms of (sin δ − δ)/δ³ in δ², up to the one of δ¹⁷ in sin δ: for |δ| up to [`LARGEST`]
/// the next is below 0.03u.
const SINE: [f64; 8] = [
    -1.0 / 6.0,
    1.0 / 120.0,
    -1.0 / 5040.0,
    1.0 / 362_880.0,
    -1.0 / 39_916_800.0,
    1.0 / 6_227_020_800.0,
    -1.0 / 1_307_674_368_000.0,
    1.0 / 355_687_428_096_000.0,
];

/// Those of (cos δ − 1)/δ², up to the one of δ¹⁸ in cos δ, the next below 0.01u.
const COSINE: [f64; 9] = [
    -1.0 / 2.0,
    1.0 / 24.0,
    -1.0 / 720.0,
    1.0 / 40_320.0,
    -1.0 / 3_628_800.0,
    1.0 / 479_001_600.0,
    -1.0 / 87_178_291_200.0,
    1.0 / 20_922_789_888_000.0,
    -1.0 / 6_402_373_705_728_000.0,
];

/// A polynomial by Horner's rule.
#[inline]
fn horner<const N: usize>(terms: &[f64; N], x: f64) -> f64 {
    terms.iter().rev().fold(0.0, |sum: f64, term| sum.mul_add(x, *term))
}

/// The sine y = sin(2πφ + βy) of each phase φ, in turns, that hears itself β radians deep, in the
/// phase's place, as many as both slices hold: with y = sin Θ, Θ − β sin Θ = 2πφ is Kepler's
/// equation, whose solution is the only one for |β| ≤ 1 (MATH §9.4).
///
/// What is left of the equation at a result, y − sin(2πφ + βy), is at most 8.8 u for |β| up to
/// 0.95, and 17 u beyond it; y itself errs by that over 1 − β cos Θ. A φ or a β that is no finite
/// number gives NaN; for |β| > 1, where there may be more than one solution, the result is one of
/// them.
pub fn sin2pi_fed(level: Level, phases: &mut [f64], betas: &[f64]) {
    for (phases, betas) in phases.chunks_mut(PASS).zip(betas.chunks(PASS)) {
        pass(level, phases, betas);
    }
}

/// [`sin2pi_fed`] at the values of a pass.
///
/// It solves for δ = Θ − 2πφ, no larger than |β|: f(δ) = δ − β sin(2πφ + δ) = 0. The sine and the
/// cosine of 2πφ are taken once, and those of δ are short sums. The first δ is where Halley's step
/// from 0 leads, or where a |β| above [`SHALLOW`] asks for it another one by the first terms of these
/// sums alone. Each step then is that of the inverse function's series to the third power of
/// Newton's step t = −f/f′, for which f″ = β sin Θ and f‴ = β cos Θ are there already.
fn pass(level: Level, phases: &mut [f64], betas: &[f64]) {
    let count = phases.len().min(betas.len());
    let (phases, betas) = (&mut phases[..count], &betas[..count]);
    let [mut sines, mut cosines, mut deltas, mut results] = [[0.0; PASS]; 4];
    let (sines, cosines) = (&mut sines[..count], &mut cosines[..count]);
    let (deltas, results) = (&mut deltas[..count], &mut results[..count]);
    sin_cos2pi(level, phases, sines, cosines);
    let mut others = 0_u64;
    for i in 0..count {
        let beta = betas[i];
        let together = beta.abs() <= LARGEST;
        let x = beta * sines[i] / (-beta).mul_add(cosines[i], 1.0);
        deltas[i] = if together { x / (0.5 * x).mul_add(x, 1.0) } else { 0.0 };
        others += u64::from(!together);
    }
    if betas.iter().fold(false, |deep, beta| deep | (beta.abs() > SHALLOW)) {
        // By the first terms alone: the next step needs no better.
        for i in 0..count {
            let (beta, delta) = (betas[i], deltas[i]);
            let square = delta * delta;
            let turned = (delta * square).mul_add((1.0 / 120.0f64).mul_add(square, -1.0 / 6.0), delta);
            let fallen = square * (1.0 / 24.0f64).mul_add(square, -0.5);
            let sine = cosines[i].mul_add(turned, sines[i].mul_add(fallen, sines[i]));
            let cosine = (-sines[i]).mul_add(turned, cosines[i].mul_add(fallen, cosines[i]));
            let over = 1.0 / (-beta).mul_add(cosine, 1.0);
            let newton = beta.mul_add(sine, -delta) * over;
            deltas[i] = (-0.5 * newton * newton).mul_add(beta * sine * over, delta + newton);
        }
    }
    for _ in 0..STEPS {
        let mut left = 0_u64;
        for i in 0..count {
            let (beta, delta) = (betas[i], deltas[i]);
            let square = delta * delta;
            let turned = (delta * square).mul_add(horner(&SINE, square), delta);
            let fallen = square * horner(&COSINE, square);
            let sine = cosines[i].mul_add(turned, sines[i] * fallen) + sines[i];
            let cosine = (-sines[i]).mul_add(turned, cosines[i] * fallen) + cosines[i];
            let over = 1.0 / (-beta).mul_add(cosine, 1.0);
            let newton = beta.mul_add(sine, -delta) * over;
            // f″/f′ and f‴/f′, and the series' terms after the first.
            let (a, b) = (beta * sine * over, beta * cosine * over);
            let third = 0.5f64.mul_add(a * a, b * (-1.0 / 6.0));
            let bent = newton.mul_add(third, -0.5 * a);
            let step = newton * newton.mul_add(bent, 1.0);
            deltas[i] = delta + step;
            // The sine a step further on, which matters where that is the last.
            let squared = step * step;
            let gone = (step * squared).mul_add(-1.0 / 6.0, step);
            results[i] = cosine.mul_add(gone, -0.5 * sine * squared) + sine;
            left += u64::from(step.abs() > LAST);
        }
        if left == 0 {
            break;
        }
    }
    if others > 0 {
        for i in 0..count {
            let beta = betas[i];
            if beta.abs() <= LARGEST {
                continue;
            }
            // Below 0 half a turn away, where the sine turns over.
            let (phase, sign) = if beta < 0.0 {
                (phases[i] - 0.5f64.copysign(phases[i]), -1.0)
            } else {
                (phases[i], 1.0)
            };
            results[i] = sign * crate::sin2pi(solve(phase, beta.abs()).turns);
        }
    }
    phases.copy_from_slice(results);
}

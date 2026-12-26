// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sine that hears itself, at many phases at once (docs/MATH.md §9.4, §12, §16): what is
//! left of its equation y = sin(2πφ + βy) at each result, computed in double-double, is within its
//! bound over a grid of phases and β, and for slices of every length up to more than two passes,
//! each phase and its β of any kind beside its neighbours', so that no value can take anything from
//! another; and a number that is no phase or no β gives NaN and leaves the others theirs. The sine
//! and 2^z at many values at once are measured in tests/oracle.rs.

mod common;

use common::{SplitMix64, left_of_fed};
use keptone_math::MinMax;
use keptone_math::lanes::{Level, sin2pi_fed};

/// The runs of a test, fewer in debug.
fn runs(count: u64) -> u64 {
    if cfg!(debug_assertions) { count / 20 } else { count }
}

/// What may be left at a β, in u.
fn bound(beta: f64) -> f64 {
    if beta.abs() <= 0.95 { 8.8 } else { 17.0 }
}

/// A slice's length, up to more than two passes of 64.
fn length(rng: &mut SplitMix64) -> usize {
    usize::try_from(rng.below(140)).expect("a length")
}

/// A finite phase in turns: within a turn, near a multiple of an eighth, small, far out,
/// or of any size.
fn phase(rng: &mut SplitMix64) -> f64 {
    let unit = rng.unit();
    match rng.below(8) {
        0 => [0.0, -0.0, 0.25, 0.5, -0.5, 1.0, 5e-324, f64::MAX][usize::try_from(rng.below(8)).expect("an index")],
        1 => (8.0 * unit).round() / 8.0 + (rng.unit() - 0.5) * 1.0e-15,
        2 => unit * 1.0e-9,
        3 => (unit - 0.5) * 1.0e12,
        4 => rng.binades(1023 + 60),
        _ => 2.0 * unit - 1.0,
    }
}

/// β on [−1, 1], more often within what goes side by side, near its ends and at 0.
fn beta(rng: &mut SplitMix64) -> f64 {
    let unit = rng.unit();
    let size = match rng.below(14) {
        0 => 0.0,
        1 => 1.0,
        2 => 1.0 - unit * 1.0e-6,
        3 => unit * 1.0e-9,
        4 => 0.05f64.mul_add(unit, 0.93),
        5 => unit,
        _ => 0.95 * unit,
    };
    if rng.below(2) == 0 { size } else { -size }
}

#[test]
fn what_is_left_over_a_grid_lies_within_the_bound() {
    let level = Level::best();
    let rows: u32 = if cfg!(debug_assertions) { 100 } else { 500 };
    let phases: Vec<f64> = (0..2 * rows)
        .map(|j| f64::from(j) / f64::from(2 * rows) - 0.5)
        .collect();
    let mut worst = (0.0_f64, 0.0, 0.0);
    for i in 0..=2 * rows {
        let beta = 0.95 * (f64::from(i) / f64::from(rows) - 1.0);
        let mut results = phases.clone();
        sin2pi_fed(level, &mut results, &vec![beta; phases.len()]);
        for (&phase, &y) in phases.iter().zip(&results) {
            let left = left_of_fed(phase, beta, y).abs();
            assert!(left <= bound(beta), "{y:e} at {phase} and {beta}: {left} u");
            if left > worst.0 {
                worst = (left, phase, beta);
            }
        }
    }
    println!("at most {:.2} u left, at {} and {}", worst.0, worst.1, worst.2);
}

#[test]
fn what_is_left_lies_within_the_bound_whatever_lies_beside() {
    let level = Level::best();
    let mut rng = SplitMix64(0x0066_6564);
    let mut worst = [0.0_f64; 2];
    for _ in 0..runs(30_000) {
        let phases: Vec<f64> = (0..length(&mut rng)).map(|_| phase(&mut rng)).collect();
        let betas: Vec<f64> = phases.iter().map(|_| beta(&mut rng)).collect();
        let mut results = phases.clone();
        sin2pi_fed(level, &mut results, &betas);
        for ((&phase, &beta), &y) in phases.iter().zip(&betas).zip(&results) {
            let left = left_of_fed(phase, beta, y).abs();
            assert!(left <= bound(beta), "{y:e} at {phase:e} and {beta}: {left} u");
            let place = usize::from(beta.abs() > 0.95);
            worst[place] = worst[place].at_least(left);
        }
    }
    println!("at most {:.2} u left, {:.2} u near 1", worst[0], worst[1]);
}

/// A number that is no phase, or one that is no β, gives NaN and leaves its neighbours theirs.
#[test]
fn what_is_no_number_gives_nan() {
    let level = Level::best();
    for (phase, beta) in [
        (f64::NAN, 0.5),
        (f64::INFINITY, 0.5),
        (f64::NEG_INFINITY, 0.0),
        (f64::NAN, 0.99),
        (0.1, f64::NAN),
        (0.1, f64::INFINITY),
        (0.0, f64::NEG_INFINITY),
        (0.0, f64::NAN),
    ] {
        for place in [0, 3, 62, 63, 64, 71] {
            let (mut phases, mut betas) = ([0.1; 72], [0.5; 72]);
            (phases[place], betas[place]) = (phase, beta);
            sin2pi_fed(level, &mut phases, &betas);
            for (n, &y) in phases.iter().enumerate() {
                if n == place {
                    assert!(y.is_nan(), "{y} at {phase} and {beta}");
                } else {
                    assert!(left_of_fed(0.1, 0.5, y).abs() <= 8.8, "{y} beside {phase} and {beta}");
                }
            }
        }
    }
}

/// Values beyond the shorter slice stay as they are.
#[test]
fn results_are_as_many_as_there_are_both_of() {
    let mut phases = [0.1; 80];
    sin2pi_fed(Level::best(), &mut phases, &[0.5; 75]);
    assert!(phases[..75].iter().all(|&y| left_of_fed(0.1, 0.5, y).abs() <= 8.8));
    assert!(phases[75..].iter().all(|&phase| (phase - 0.1).abs() == 0.0));
}

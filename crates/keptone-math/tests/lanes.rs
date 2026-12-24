// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The solver of Kepler's equation at many phases at once (docs/MATH.md §9.4, §12,
//! §16): slices of every length up to more than two passes, each phase and its β of
//! any kind beside its neighbours', so that no value's solution can take anything from
//! another's. The residual is within the bound that the solver of one phase meets on
//! its grid (tests/kepler.rs, which takes that grid with both), at phases within a turn
//! and far out, at β from 0 to 1 and at both ends; the exact solutions are exact; a
//! number that is no phase or no β gives NaN; and where the iterations are too few, no
//! solution is further off than the solver of one phase leaves it. The sine and 2^z at
//! many values at once are measured in tests/oracle.rs.

mod common;

use common::{SplitMix64, residual_ratio};
use keptone_math::kepler::DEFAULT_MAX_ITERATIONS;
use keptone_math::{MinMax, kepler, lanes};

/// The runs of a test, fewer in debug.
fn runs(count: u64) -> u64 {
    if cfg!(debug_assertions) { count / 20 } else { count }
}

/// A slice's length, up to more than two passes of 32.
fn length(rng: &mut SplitMix64) -> usize {
    usize::try_from(rng.below(71)).expect("a length")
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

/// β on [0, 1], near 1 and at both ends.
fn beta(rng: &mut SplitMix64) -> f64 {
    let unit = rng.unit();
    match rng.below(12) {
        0 => 0.0,
        1 => 1.0,
        2 => 1.0 - unit * 1.0e-6,
        3 => unit * 1.0e-9,
        _ => unit,
    }
}

#[test]
fn solutions_meet_the_solver_s_bound_whatever_lies_beside_them() {
    let mut rng = SplitMix64(0x006b_6570_6c65);
    let mut worst = 0.0_f64;
    for _ in 0..runs(60_000) {
        let phases: Vec<f64> = (0..length(&mut rng)).map(|_| phase(&mut rng)).collect();
        let betas: Vec<f64> = phases.iter().map(|_| beta(&mut rng)).collect();
        let mut turns = phases.clone();
        lanes::kepler(&mut turns, &betas, DEFAULT_MAX_ITERATIONS);
        for ((&phase, &beta), &turns) in phases.iter().zip(&betas).zip(&turns) {
            let ratio = residual_ratio(phase, beta, turns);
            assert!(ratio <= 1.0, "{turns:e} at {phase:e} and {beta}: {ratio} of the bound");
            worst = worst.at_least(ratio);
        }
    }
    println!("the worst residual {worst:.3} of its bound");
}

/// At a phase of 0 or of half a turn, whatever β is, and at β = 0 at any phase, the
/// solution is the phase, reduced.
#[test]
fn exact_solutions_are_exact() {
    let mut rng = SplitMix64(0x6578_6163);
    for _ in 0..runs(20_000) {
        let betas: Vec<f64> = (0..32).map(|n| if n < 8 { 0.0 } else { 7.0 * rng.unit() }).collect();
        let phases: Vec<f64> = (0..32)
            .map(|n| match n {
                0..8 => rng.unit() - 0.5,
                8..20 => 0.0,
                _ => 0.5,
            })
            .collect();
        let mut given = phases.clone();
        lanes::kepler(&mut given, &betas, 16);
        assert!(
            given.iter().zip(&phases).all(|(a, b)| (a - b).abs() == 0.0),
            "{given:?}"
        );
    }
}

/// A number that is no phase, or a β that has no solution of its own, gives NaN and
/// leaves its neighbours theirs.
#[test]
fn what_the_solver_refuses_gives_nan() {
    for (phase, beta) in [
        (f64::NAN, 0.5),
        (f64::INFINITY, 0.5),
        (f64::NEG_INFINITY, 0.0),
        (0.1, f64::NAN),
        (0.1, f64::INFINITY),
        (0.1, -0.25),
        (0.0, f64::NAN),
        (0.0, -0.25),
    ] {
        for place in [0, 3, 30, 31, 32, 39] {
            let (mut phases, mut betas) = ([0.1; 40], [0.5; 40]);
            (phases[place], betas[place]) = (phase, beta);
            lanes::kepler(&mut phases, &betas, DEFAULT_MAX_ITERATIONS);
            for (n, &turns) in phases.iter().enumerate() {
                if n == place {
                    assert!(turns.is_nan(), "{turns} at {phase} and {beta}");
                } else {
                    assert!(
                        residual_ratio(0.1, 0.5, turns) <= 1.0,
                        "{turns} beside {phase} and {beta}"
                    );
                }
            }
        }
    }
}

/// After fewer iterations than a solution takes, none is further off than twice what the
/// solver of one phase leaves, beside the bound; and as many are yet to be solved, within
/// a twentieth, so that `feedback.max_iterations` bounds the work of both alike.
#[test]
fn iterations_cut_short_leave_no_more_than_one_phase_s_solver_does() {
    let mut rng = SplitMix64(0x0066_6577);
    let mut unsolved = [[0_u64; 2]; 4];
    for _ in 0..runs(20_000) {
        let phases: Vec<f64> = (0..40).map(|_| 2.0 * rng.unit() - 1.0).collect();
        let betas: Vec<f64> = phases.iter().map(|_| beta(&mut rng)).collect();
        let most = rng.below(4);
        let mut turns = phases.clone();
        lanes::kepler(&mut turns, &betas, most);
        for ((&phase, &beta), &turns) in phases.iter().zip(&betas).zip(&turns) {
            let one = residual_ratio(phase, beta, kepler::solve(phase, beta, most).turns);
            let ratio = residual_ratio(phase, beta, turns);
            assert!(
                ratio <= 2.0f64.mul_add(one, 1.0),
                "{ratio}, not {one}, after {most} at {phase:e} and {beta}"
            );
            let counts = &mut unsolved[usize::try_from(most).expect("a few")];
            for (count, ratio) in counts.iter_mut().zip([ratio, one]) {
                *count += u64::from(ratio > 10.0);
            }
        }
    }
    println!("yet to be solved after 0 to 3 iterations, of many phases and of one: {unsolved:?}");
    for [many, one] in unsolved {
        assert!(20 * many.abs_diff(one) <= one + 200, "{unsolved:?}");
    }
    assert!(unsolved[0][1] > runs(20_000), "{unsolved:?}");
}

/// Values beyond the shorter slice stay as they are.
#[test]
fn solutions_are_as_many_as_there_are_both_of() {
    let mut phases = [0.1; 40];
    lanes::kepler(&mut phases, &[0.5; 35], 16);
    assert!(phases[..35].iter().all(|&turns| residual_ratio(0.1, 0.5, turns) <= 1.0));
    assert!(phases[35..].iter().all(|&phase| (phase - 0.1).abs() == 0.0));
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The solver of Kepler's equation against docs/MATH.md §16: over a β × Φ grid,
//! β in [0, 0.999] and Φ in [−π, π), 10⁶ points in the release profile, the
//! residual |Θ − β sin Θ − Φ| is within 4u max(1, |Φ|), u = 2⁻⁵³, and no point
//! takes more than 8 iterations, from \[MARKLEY\]'s starter. The residual is
//! computed in double-double, with a sine of its own (`common::sin2pi_dd`),
//! so that its own error, about 10⁻³⁰, does not count. The same holds beyond
//! the grid, nearer the cusp, up to β = 1 − 2⁻⁵² and at β = 1, and at its
//! smallest phases, binary64's least number among them. The solver at many phases at
//! once ([`keptone_math::lanes::kepler`]), given no more than 8 iterations, meets the
//! same bound at the same points.

mod common;

use common::{Dd, SplitMix64, residual_ratio, sin2pi_dd};
use keptone_math::kepler::{DEFAULT_MAX_ITERATIONS, solve};
use keptone_math::{MinMax, lanes, sin2pi};

/// The largest residual ratio and iteration count found, a histogram of the counts, and
/// the largest residual ratio of the solver at many phases at once.
#[derive(Debug, Default)]
struct Record {
    ratio: f64,
    at: (f64, f64),
    iterations: u64,
    counts: [u64; 17],
    at_once: f64,
}

impl Record {
    /// Solves the equation at each of some phases with one β, one at a time and all at
    /// once.
    fn take(&mut self, phases: &[f64], beta: f64) {
        for &phase in phases {
            let solution = solve(phase, beta, DEFAULT_MAX_ITERATIONS);
            let ratio = residual_ratio(phase, beta, solution.turns);
            assert!(ratio.is_finite(), "{solution:?} at a phase of {phase:e} and {beta}");
            if ratio > self.ratio {
                (self.ratio, self.at) = (ratio, (phase, beta));
            }
            self.iterations = self.iterations.max(solution.iterations);
            let index = usize::try_from(solution.iterations.min(16)).expect("at most 16");
            self.counts[index] += 1;
        }
        let mut turns = phases.to_vec();
        lanes::kepler(&mut turns, &vec![beta; phases.len()], 8);
        for (&phase, &turns) in phases.iter().zip(&turns) {
            let ratio = residual_ratio(phase, beta, turns);
            assert!(ratio.is_finite(), "{turns:e} at a phase of {phase:e} and {beta}");
            self.at_once = self.at_once.at_least(ratio);
        }
    }

    /// Says what it found, and asserts that it lies within the bounds.
    fn assert(&self, what: &str) {
        println!(
            "{what}: worst residual {:.3} of the bound at (phase, beta) = {:?}, {:.3} at many phases at once; \
             iterations at most {}, counts {:?}",
            self.ratio,
            self.at,
            self.at_once,
            self.iterations,
            &self.counts[..=usize::try_from(self.iterations).expect("small")]
        );
        assert!(self.ratio <= 1.0 && self.at_once <= 1.0, "{self:?}");
        assert!(self.iterations <= 8, "{self:?}");
    }
}

#[test]
fn the_double_double_sine() {
    let mut rng = SplitMix64(0x6b65_706c_6572);
    for _ in 0..10_000 {
        let x = 2.0 * rng.unit() - 1.0;
        let s = sin2pi_dd(x);
        assert!(common::ulp_error(sin2pi(x), s.value()) <= 1.0, "sin2pi_dd({x})");
        let c = sin2pi_dd(x + 0.25);
        let one = s.mul(s).add(c.mul(c)).add(Dd(-1.0, 0.0));
        assert!(one.value().abs() <= 1e-30, "sin² + cos² − 1 at {x}: {one:?}");
    }
    let half_sqrt2 = {
        let s = 2.0_f64.sqrt();
        Dd(s, (-s).mul_add(s, 2.0) / (2.0 * s)).div(2.0)
    };
    let eighth = sin2pi_dd(0.125).add(half_sqrt2.neg());
    assert!(eighth.value().abs() <= 1e-31, "sin(π/4): {eighth:?}");
}

#[test]
fn grid_within_the_bound_and_8_iterations() {
    // 10⁶ points in the release profile, as MATH §16 asks; fewer in the dev one.
    let n: u32 = if cfg!(debug_assertions) { 200 } else { 1000 };
    let mut record = Record::default();
    let phases: Vec<f64> = (0..n).map(|j| -0.5 + f64::from(j) / f64::from(n)).collect();
    for i in 0..n {
        record.take(&phases, 0.999 * f64::from(i) / f64::from(n - 1));
    }
    record.assert(&format!("grid of {}", n * n));
}

#[test]
fn near_the_cusp_within_the_bound_and_8_iterations() {
    let mut record = Record::default();
    let mut rng = SplitMix64(0x6375_7370);
    let mut phases = vec![
        1e-300, 1e-100, 1e-30, 1e-20, 1e-15, 1e-10, 1e-8, 1e-6, 1e-4, 0.001, 0.01, 0.1,
    ];
    phases.extend([5e-324, 1e-320, 1e-310, 1e-200, 1e-160, 1e-155, 1e-150]);
    phases.extend([0.2499, 0.25, 0.2501, 0.3, 0.49]);
    phases.extend((0..2000).map(|_| 0.01 * rng.unit() * rng.unit()));
    for beta in [
        0.999,
        0.9999,
        1.0 - 2.0_f64.powi(-20),
        1.0 - 2.0_f64.powi(-40),
        1.0 - 2.0_f64.powi(-52),
        1.0,
    ] {
        let negative: Vec<f64> = phases.iter().map(|phase| -phase).collect();
        record.take(&phases, beta);
        record.take(&negative, beta);
    }
    record.assert("near the cusp");
}

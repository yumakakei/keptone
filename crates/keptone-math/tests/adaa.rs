// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! ADAA-1 and ADAA-2 against references that mpmath computed from the inputs
//! taken as exact (`tests/data/adaa1.txt` and `adaa2.txt`, written by
//! `scripts/adaa_references.py`): ADAA-1 within 9 · 2⁻⁵³ absolute, and ADAA-2
//! within the bound its documentation derives, for the thresholds 2⁻¹², 2⁻¹⁰
//! (the default of `adaa.tau2`) and 2⁻⁸ (docs/MATH.md §10, §16). The inputs
//! include h = Δ + Δ′ on either side of each threshold, so that both branches
//! of ADAA-2 are measured where they meet. The triangular kernel and the parts
//! of MATH §10.9 against their references (`tests/data/triangular.txt` and
//! `parts.txt`) within the bounds of their documentation, and against one
//! another; and a feedback stage's box and slope (`tests/data/kepler_sides.txt`)
//! within theirs, and at β = 0 a sine's side bit for bit.

use keptone_math::adaa::{DEFAULT_TAU2, first_order, kepler_side, part, second_order, side, triangular};
use keptone_math::{MinMax, cos2pi, sin2pi, sinc};

/// u = 2⁻⁵³.
const U: f64 = 1.0 / 9_007_199_254_740_992.0;

/// The lines of a reference file, each number from its hexadecimal bits.
fn rows(text: &str) -> Vec<Vec<f64>> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split(' ')
                .map(|word| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits")))
                .collect()
        })
        .collect()
}

/// |y − (hi + lo)|: y − hi is exact where the two are close (Sterbenz's lemma).
fn absolute_error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

/// The bound of `second_order`'s documentation for a threshold τ₂.
fn bound(tau2: f64) -> f64 {
    let quotient = 4.81 * U / tau2 + 4.35 * U;
    let expansion = 0.271 * tau2.powi(4) + 14.0 * U;
    quotient.at_least(expansion)
}

#[test]
fn first_order_within_9_units() {
    let rows = rows(include_str!("data/adaa1.txt"));
    let (mut worst, mut at) = (0.0_f64, (0.0, 0.0));
    for row in &rows {
        let y = first_order(row[0], row[1]);
        assert!(y.is_finite(), "ADAA-1 at {row:?}: {y}");
        let error = absolute_error(y, row[2], row[3]);
        if error > worst {
            (worst, at) = (error, (row[0], row[1]));
        }
    }
    println!(
        "ADAA-1: worst {:.3} * 2^-53 at x = {:e}, delta = {:e}, over {} references",
        worst / U,
        at.0,
        at.1,
        rows.len()
    );
    assert!(worst <= 9.0 * U, "ADAA-1: {worst:e} at {at:?}");
}

#[test]
fn second_order_within_its_bound() {
    let rows = rows(include_str!("data/adaa2.txt"));
    for tau2 in [2.0_f64.powi(-12), DEFAULT_TAU2, 2.0_f64.powi(-8)] {
        // The worst error of each branch, and where it is.
        let mut worst = [(0.0_f64, [0.0; 3]); 2];
        for row in &rows {
            let (x, delta, previous) = (row[0], row[1], row[2]);
            let y = second_order(x, delta, previous, tau2);
            assert!(y.is_finite(), "ADAA-2 at {row:?}, tau2 = {tau2:e}: {y}");
            let error = absolute_error(y, row[3], row[4]);
            let half = 0.5 * delta + 0.5 * previous;
            let branch = usize::from(half.abs() < 0.5 * tau2 || half == 0.0);
            if error > worst[branch].0 {
                worst[branch] = (error, [x, delta, previous]);
            }
        }
        let [quotient, expansion] = worst;
        println!(
            "ADAA-2, tau2 = 2^{}: quotient worst {:.3e} at {:?}, expansion worst {:.3e} at {:?}, bound {:.3e}",
            tau2.log2(),
            quotient.0,
            quotient.1,
            expansion.0,
            expansion.1,
            bound(tau2)
        );
        assert!(
            quotient.0 <= bound(tau2),
            "ADAA-2 quotient, tau2 = {tau2:e}: {quotient:?}"
        );
        assert!(
            expansion.0 <= bound(tau2),
            "ADAA-2 expansion, tau2 = {tau2:e}: {expansion:?}"
        );
    }
}

/// The bound of `tent`'s documentation, for the triangular kernel.
const TRIANGULAR: f64 = 13.3 * U;

/// The bound of `part`'s documentation for a part of length L, weight w and
/// slope β.
fn part_bound(length: f64, weight: f64, slope: f64) -> f64 {
    U * length.abs() * 7.92_f64.mul_add(weight.abs(), 3.11 * (slope * length).abs())
}

#[test]
fn triangular_within_its_bound() {
    let rows = rows(include_str!("data/triangular.txt"));
    let (mut worst, mut at) = (0.0_f64, [0.0; 3]);
    for row in &rows {
        let y = triangular(row[0], row[1], row[2]);
        assert!(y.is_finite(), "the triangular kernel at {row:?}: {y}");
        let error = absolute_error(y, row[3], row[4]);
        if error > worst {
            (worst, at) = (error, [row[0], row[1], row[2]]);
        }
    }
    println!(
        "triangular: worst {:.3} * 2^-53 at {at:?}, over {} references",
        worst / U,
        rows.len()
    );
    assert!(worst <= TRIANGULAR, "the triangular kernel: {worst:e} at {at:?}");
}

#[test]
fn parts_within_their_bound() {
    let rows = rows(include_str!("data/parts.txt"));
    let (mut worst, mut at) = (0.0_f64, [0.0; 5]);
    for row in &rows {
        let y = part(row[0], row[1], row[2], row[3], row[4]);
        assert!(y.is_finite(), "a part at {row:?}: {y}");
        let error = absolute_error(y, row[5], row[6]);
        let share = if error == 0.0 {
            0.0
        } else {
            error / part_bound(row[2], row[3], row[4])
        };
        if share > worst {
            (worst, at) = (share, [row[0], row[1], row[2], row[3], row[4]]);
        }
    }
    println!(
        "parts: worst {worst:.3} of the bound at {at:?}, over {} references",
        rows.len()
    );
    assert!(worst <= 1.0, "a part: {worst} of its bound at {at:?}");
}

/// The triangular kernel is the sum of its two sides as parts of a whole
/// sample, the later of weight 1 − t and the earlier of weight t, from the
/// same midpoints; where the increments are equal it is Bilbao's form; and a
/// still phase gives its sine. Each within the sum of the bounds of what it
/// compares.
#[test]
fn the_kernel_agrees_with_its_parts_and_with_bilbao() {
    let rows = rows(include_str!("data/triangular.txt"));
    for row in &rows {
        let (x, delta, previous) = (row[0], row[1], row[2]);
        let r = x - x.round_ties_even();
        let (later, earlier) = (0.5_f64.mul_add(delta, r), (-0.5_f64).mul_add(previous, r));
        let sides = part(later, delta, 1.0, 0.5, -1.0) + part(earlier, previous, 1.0, 0.5, 1.0);
        let tri = triangular(x, delta, previous);
        let parts = TRIANGULAR + 2.0 * part_bound(1.0, 0.5, 1.0) + U;
        assert!(
            (tri - sides).abs() <= parts,
            "{row:?}: {tri:e} against its parts {sides:e}"
        );
        if delta.to_bits() == previous.to_bits() {
            let bilbao = second_order(x, delta, previous, DEFAULT_TAU2);
            assert!(
                (tri - bilbao).abs() <= TRIANGULAR + bound(DEFAULT_TAU2),
                "{row:?}: {tri:e} against Bilbao's {bilbao:e}"
            );
        }
    }
    for x in [0.0, 0.1, 0.25, -0.3, 0.5, 12.375] {
        assert_eq!(triangular(x, 0.0, 0.0), sin2pi(x), "triangular({x}, 0, 0)");
    }
}

/// The bounds of `kepler_side`'s documentation for the box and the slope,
/// with D a little below its value at the inputs, so that D's own rounding is
/// on the bounds' side.
fn kepler_bounds(midpoint: f64, increment: f64, beta: f64) -> (f64, f64) {
    let d = (-beta * cos2pi(midpoint)).mul_add(sinc(increment), 1.0) - 8.0 * U;
    let size = beta.abs();
    let box_bound = U * 9.10_f64.mul_add(size, 5.92) / d + 2.0 * U;
    let slope_bound = U * 13.0_f64.mul_add(beta * beta, 44.8_f64.mul_add(size, 12.2)) / (d * d) + 6.3 * U;
    (box_bound, slope_bound)
}

#[test]
fn feedback_sides_within_their_bounds() {
    let rows = rows(include_str!("data/kepler_sides.txt"));
    let (mut worst_box, mut worst_slope) = ((0.0_f64, [0.0; 3]), (0.0_f64, [0.0; 3]));
    for row in &rows {
        let (midpoint, increment, beta) = (row[0], row[1], row[2]);
        let (average, slope) = kepler_side(midpoint, increment, beta);
        assert!(
            average.is_finite() && slope.is_finite(),
            "a feedback side at {row:?}: {average}, {slope}"
        );
        let (box_bound, slope_bound) = kepler_bounds(midpoint, increment, beta);
        let shares = (
            absolute_error(average, row[3], row[4]) / box_bound,
            absolute_error(slope, row[5], row[6]) / slope_bound,
        );
        if shares.0 > worst_box.0 {
            worst_box = (shares.0, [midpoint, increment, beta]);
        }
        if shares.1 > worst_slope.0 {
            worst_slope = (shares.1, [midpoint, increment, beta]);
        }
        if beta == 0.0 {
            let plain = side(midpoint, increment);
            assert_eq!(
                (average.to_bits(), slope.to_bits()),
                (plain.0.to_bits(), plain.1.to_bits()),
                "at beta 0, {row:?}"
            );
        }
    }
    println!(
        "feedback sides: the box worst {:.3} of its bound at {:?}, the slope {:.3} at {:?}, over {} references",
        worst_box.0,
        worst_box.1,
        worst_slope.0,
        worst_slope.1,
        rows.len()
    );
    assert!(worst_box.0 <= 1.0, "a feedback side's box: {worst_box:?}");
    assert!(worst_slope.0 <= 1.0, "a feedback side's slope: {worst_slope:?}");
}

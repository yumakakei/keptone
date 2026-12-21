// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! ADAA-1 and ADAA-2 against references that mpmath computed from the inputs
//! taken as exact, written by `scripts/adaa_references.py` (docs/MATH.md §10,
//! §16): ADAA-1 (`tests/data/adaa1.txt`) within 9 · 2⁻⁵³ absolute; ADAA-2's
//! triangular kernel and the parts of MATH §10.9 (`tests/data/triangular.txt`
//! and `parts.txt`) within the bounds of their documentation, and against one
//! another and the kernel's response; and a feedback stage's box and slope
//! (`tests/data/kepler_sides.txt`) within theirs, and at β = 0 a sine's side
//! bit for bit.

use keptone_math::adaa::{first_order, kepler_side, part, side, triangular};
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
/// same midpoints; where the increments are equal it is its response at a
/// steady partial, sinc²(Δ) sin 2πx (MATH §10.3), which sinc's relative 2.46u
/// twice, sin2pi's 1.46u and two products put within 8.4u of its value; and a
/// still phase gives its sine. Each within the sum of the bounds of what it
/// compares.
#[test]
fn the_kernel_agrees_with_its_parts_and_its_response() {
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
            let steady = sinc(delta) * sinc(delta) * sin2pi(x);
            assert!(
                (tri - steady).abs() <= TRIANGULAR + 8.4 * U,
                "{row:?}: {tri:e} against the response's {steady:e}"
            );
        }
    }
    for x in [0.0, 0.1, 0.25, -0.3, 0.5, 12.375] {
        assert_eq!(triangular(x, 0.0, 0.0), sin2pi(x), "triangular({x}, 0, 0)");
    }
}

/// Where `kepler_side` takes a side: as written, near the cusp by its closed
/// form, near the cusp by its rule, or at the cusp's still phase or vanishing
/// D.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Path {
    Written,
    Closed,
    Ruled,
    Still,
}

/// The bounds of `kepler_side`'s documentation for the box and the slope, and
/// the path that it takes. Where β cos σ < 0, those of the closed forms as
/// written, with D a little below its value so that D's own rounding is on
/// the bounds' side; elsewhere, half a turn away for a negative β, 23.1u for
/// the box and, for the slope, that of the closed form over the stable D,
/// u(12.2 + 13.9|β| + 13.0β²)/D² + 30.8u, where D is at least 1/2, and 195u
/// below, the larger within 2⁻⁴⁰ of 1/2, where the engine's D and the exact
/// one may lie on either side of it. D is taken as `kepler_side` takes it near
/// the cusp, its sums that do not cancel, 1 − sinc u by its series below half
/// a turn, as the bounds need it only to choose the path and where it is
/// near 1/2.
fn kepler_bounds(midpoint: f64, increment: f64, beta: f64) -> ((f64, f64), Path) {
    let r = midpoint - midpoint.round_ties_even();
    let cosine = cos2pi(r);
    let size = beta.abs();
    if beta * cosine < 0.0 || beta == 0.0 {
        let d = (-beta * cosine).mul_add(sinc(increment), 1.0) - 8.0 * U;
        let box_bound = U * 9.10_f64.mul_add(size, 5.92) / d + 2.0 * U;
        let slope_bound = U * 13.0_f64.mul_add(beta * beta, 44.8_f64.mul_add(size, 12.2)) / (d * d) + 6.3 * U;
        return ((box_bound, slope_bound), Path::Written);
    }
    let near = if beta < 0.0 { r - 0.5_f64.copysign(r) } else { r };
    let half = sin2pi(0.5 * near);
    let u = increment;
    let lag = if u.abs() < 0.5 {
        // 1 − sinc u = (πu)²/6 − (πu)⁴/120 + ⋯, its terms summed until they
        // fall below 2⁻⁶⁰ of the first.
        let square = (core::f64::consts::PI * u) * (core::f64::consts::PI * u);
        let (mut term, mut sum, mut k) = (square / 6.0, 0.0, 1.0);
        while term.abs() > square * 1e-19 {
            sum += term;
            term *= -square / ((2.0 * k + 2.0) * (2.0 * k + 3.0));
            k += 1.0;
        }
        sum
    } else {
        1.0 - sinc(u)
    };
    let d = size.mul_add(cos2pi(near).mul_add(lag, 2.0 * half * half), 1.0 - size);
    let path = if d < f64::from_bits((1023 - 500) << 52) || u == 0.0 {
        Path::Still
    } else if d >= 0.5 {
        Path::Closed
    } else {
        Path::Ruled
    };
    let low = d * (1.0 - 1.0 / 1_099_511_627_776.0);
    let closed = U * 13.0_f64.mul_add(beta * beta, 13.9_f64.mul_add(size, 12.2)) / (low * low) + 30.8 * U;
    let ruled = 195.0 * U;
    let slope_bound = if d > 0.5 + 1.0 / 2_199_023_255_552.0 {
        closed
    } else if d < 0.5 - 1.0 / 2_199_023_255_552.0 {
        ruled
    } else {
        closed.at_least(ruled)
    };
    ((23.1 * U, slope_bound), path)
}

#[test]
fn feedback_sides_within_their_bounds() {
    let rows = rows(include_str!("data/kepler_sides.txt"));
    let (mut worst_box, mut worst_slope) = ((0.0_f64, [0.0; 3]), (0.0_f64, [0.0; 3]));
    let mut paths = std::collections::BTreeMap::<String, (usize, f64, f64)>::new();
    for row in &rows {
        let (midpoint, increment, beta) = (row[0], row[1], row[2]);
        let (average, slope) = kepler_side(midpoint, increment, beta);
        assert!(
            average.is_finite() && slope.is_finite(),
            "a feedback side at {row:?}: {average}, {slope}"
        );
        let ((box_bound, slope_bound), path) = kepler_bounds(midpoint, increment, beta);
        let shares = (
            absolute_error(average, row[3], row[4]) / box_bound,
            absolute_error(slope, row[5], row[6]) / slope_bound,
        );
        let taken = paths.entry(format!("{path:?}")).or_insert((0, 0.0, 0.0));
        *taken = (taken.0 + 1, taken.1.at_least(shares.0), taken.2.at_least(shares.1));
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
        "feedback sides: the box worst {:.3} of its bound at {:?}, the slope {:.3} at {:?}, over {} references; \
         by path, the references and the worst of the box and of the slope: {paths:?}",
        worst_box.0,
        worst_box.1,
        worst_slope.0,
        worst_slope.1,
        rows.len()
    );
    assert!(worst_box.0 <= 1.0, "a feedback side's box: {worst_box:?}");
    assert!(worst_slope.0 <= 1.0, "a feedback side's slope: {worst_slope:?}");
}

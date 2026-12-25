// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The rule of a panel (docs/MATH.md §12.9, §16): the powers that its nodes and its weights
//! integrate exactly, within the bounds of their rounding; and sines of up to 40 turns a
//! panel, whose integrals are known, within those bounds and what an ellipse says that the
//! rule leaves out, wherever that ellipse lies.

mod common;

use std::f64::consts::PI;

use common::SplitMix64;
use keptone_math::panel::{COUNT, Ellipse, Values, nodes, rests, weights};
use keptone_math::{MinMax, eft, exp2, sin2pi, sinc};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// A count as a binary64.
fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a small count"))
}

/// A function at each node.
fn at_nodes(function: impl Fn(f64) -> f64) -> Values {
    nodes().map(function)
}

/// Σ wⱼvⱼ, the weights within u of theirs relatively, in eight sums of four fused steps and
/// three rounds of additions: within 8u Σ wⱼ|vⱼ| of the exact sum.
fn integral(values: &Values) -> f64 {
    let mut sums = [0.0_f64; 8];
    for (weights, values) in weights().as_chunks::<8>().0.iter().zip(values.as_chunks::<8>().0) {
        for (sum, (weight, value)) in sums.iter_mut().zip(weights.iter().zip(values)) {
            *sum = weight.mul_add(*value, *sum);
        }
    }
    let [a, b, c, d]: [f64; 4] = std::array::from_fn(|pair| sums[2 * pair] + sums[2 * pair + 1]);
    (a + b) + (c + d)
}

/// xᵏ by k products, within (k − 1)u of itself at most.
fn power(x: f64, degree: usize) -> f64 {
    (0..degree).fold(1.0, |power, _| power * x)
}

#[test]
fn the_nodes_and_the_weights_lie_as_the_rule_has_them() {
    assert!(nodes()[0] > 0.0 && nodes()[COUNT - 1] < 1.0);
    for pair in nodes().windows(2) {
        assert!(pair[0] < pair[1], "the nodes ascend");
    }
    for low in 0..COUNT {
        let high = COUNT - 1 - low;
        // Two that lie symmetric about 1/2 sum to 1, with what each leaves within 2⁻¹⁰⁶ of it, and
        // what it leaves is at most half of its step.
        let (sum, error) = eft::two_sum(nodes()[low], nodes()[high]);
        let left = (sum - 1.0) + error + (rests()[low] + rests()[high]);
        assert!(left.abs() <= 4.0 * U * U, "node {low}: {left}");
        assert!(
            rests()[low] != 0.0 && rests()[low].abs() <= U * nodes()[low],
            "node {low}"
        );
        assert_eq!(weights()[low], weights()[high], "weight {low}");
        assert!(weights()[low] > 0.0);
    }
}

/// The powers of x up to the 63rd over the panel: each power at a node within ku of itself from
/// the node's own rounding and (k − 1)u from the products, then the sum's rounding.
#[test]
fn powers_are_integrated_exactly() {
    for degree in 0..2 * COUNT {
        let values = at_nodes(|x| power(x, degree));
        let (exact, given) = (1.0 / real(degree + 1), integral(&values));
        let bound = (2.0 * real(degree) + 8.0) * U * exact;
        assert!(
            (given - exact).abs() <= 1.01 * bound,
            "degree {degree}: {given}, {exact}"
        );
    }
}

/// sin 2π(a + bx): its integral over the panel is sinc(b) sin 2π(a + b/2), and it is no larger
/// than cosh 2πbη inside an ellipse of height η.
#[test]
fn sines_are_integrated_within_what_an_ellipse_says() {
    let mut random = SplitMix64(0x70_616e_656c);
    let ratios: Vec<f64> = (0..24).map(|k| exp2(0.25 * f64::from(k) + 0.25)).collect();
    let mut worst = 0.0_f64;
    let (mut seen, mut left_out) = (0, 0);
    for _ in 0..4000 {
        let (a, b) = (random.unit(), 40.0 * random.unit() * random.unit());
        let function = |x: f64| sin2pi(b.mul_add(x, a));
        let exact = sinc(b) * sin2pi(0.5f64.mul_add(b, a));
        let values = at_nodes(function);
        // The least of the bounds over the ellipses, e^x + e^−x written by powers of 2.
        let largest = |ellipse: &Ellipse| {
            let turns = 2.0 * PI * b * ellipse.height / core::f64::consts::LN_2;
            f64::midpoint(exp2(turns), exp2(-turns))
        };
        let ellipses = ratios.iter().map(|ratio| Ellipse::new(*ratio));
        let rest = ellipses.fold(f64::INFINITY, |least, ellipse| {
            least.at_most(largest(&ellipse) * ellipse.integral)
        });
        // The phase a + bx within 2u(1 + b) turns, that of a node's own rounding with it, and
        // the sine within u; the reference's three factors within 6u and its phase alike.
        let noise = (2.0 * PI * 3.0 * (1.0 + b) + 2.0) * U;
        let error = (integral(&values) - exact).abs();
        let bound = 2.0 * noise + 14.0 * U + rest;
        assert!(error <= bound, "{b} turns: {error} beyond {bound}");
        worst = worst.at_least(error / bound);
        seen += 1;
        left_out += u32::from(rest > 1e-12);
    }
    println!("{seen} sines, {left_out} beyond the rule: worst {worst:.3} of the bound");
    assert!(left_out > 500 && seen - left_out > 500);
}

/// An ellipse's own numbers: its semiaxes sum to half of its ratio, its foci lie at 0 and 1, and
/// its bound is the formula's.
#[test]
fn an_ellipse_is_its_formulas() {
    for k in 1..=60 {
        let ratio = exp2(0.1 * f64::from(k));
        let ellipse = Ellipse::new(ratio);
        assert!((ellipse.half_width + ellipse.height - 0.5 * ratio).abs() <= 4.0 * U * ratio);
        let focal = (ellipse.half_width - ellipse.height) * (ellipse.half_width + ellipse.height);
        assert!((focal - 0.25).abs() <= 8.0 * U * ellipse.half_width * ellipse.half_width);
        let integral = 2.000_488_400_488_4 * exp2(-6.4 * f64::from(k)) / (1.0 - 1.0 / (ratio * ratio));
        assert!(
            (ellipse.integral / integral - 1.0).abs() < 1e-11,
            "{ratio}: {}",
            ellipse.integral
        );
        assert!(ellipse.integral > integral);
    }
}

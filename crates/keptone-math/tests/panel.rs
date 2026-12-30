// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The rules of a panel (docs/MATH.md §12.8, §16): the powers that the nodes and the weights of
//! each integrate exactly, within the bounds of their rounding; sines of up to a turn and a quarter a
//! node, whose integrals are known, within those bounds and what a region says that the rule leaves
//! out, wherever that lies; and the regions, by their formulas and by what the nodes' moving makes of
//! an ellipse.

mod common;

use std::f64::consts::PI;

use common::SplitMix64;
use keptone_math::panel::{COUNT, REGIONS, RULES, Region, Rule};
use keptone_math::{MinMax, eft, exp2, log2, sin2pi, sinc};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// A count as a binary64.
fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a small count"))
}

/// Σ wⱼvⱼ of a function's values at the nodes of a rule, the weights within u of theirs
/// relatively, in eight sums of at most sixteen fused steps and three rounds of additions: within
/// 20u Σ wⱼ|vⱼ| of the exact sum.
fn integral(rule: &Rule, function: impl Fn(f64) -> f64) -> f64 {
    let mut sums = [0.0_f64; 8];
    for (weights, nodes) in rule.weights.iter().zip(rule.nodes) {
        for (sum, (weight, node)) in sums.iter_mut().zip(weights.iter().zip(nodes)) {
            *sum = weight.mul_add(function(*node), *sum);
        }
    }
    let [a, b, c, d]: [f64; 4] = std::array::from_fn(|pair| sums[2 * pair] + sums[2 * pair + 1]);
    (a + b) + (c + d)
}

/// xᵏ by k products, within (k − 1)u of itself at most.
fn power(x: f64, degree: usize) -> f64 {
    (0..degree).fold(1.0, |power, _| power * x)
}

/// How large a function is inside a region that is no larger than cosh 2πbη at a height η there.
fn largest(b: f64, region: &Region) -> f64 {
    let octaves = 2.0 * PI * b * region.height / core::f64::consts::LN_2;
    f64::midpoint(exp2(octaves), exp2(-octaves))
}

#[test]
fn the_nodes_and_the_weights_lie_as_the_rules_have_them() {
    let kinds: Vec<(usize, bool)> = RULES.iter().map(|rule| (rule.count(), rule.moved)).collect();
    let still = (8..=56).step_by(8).map(|count| (count, false));
    let moved = [64, 72, 80, 96, 112, COUNT].map(|count| (count, true));
    assert!(kinds.into_iter().eq(still.chain(moved)));
    for rule in &RULES {
        let count = rule.count();
        let [nodes, rests, weights] = [rule.nodes, rule.rests, rule.weights].map(<[_]>::as_flattened);
        assert_eq!([nodes.len(), rests.len(), weights.len()], [count; 3]);
        assert!(nodes[0] > 0.0 && nodes[count - 1] < 1.0);
        for pair in nodes.windows(2) {
            assert!(pair[0] < pair[1], "the nodes ascend");
        }
        for low in 0..count {
            let high = count - 1 - low;
            // Two that lie symmetric about 1/2 sum to 1, with what each leaves within 2⁻¹⁰⁶ of it,
            // and what it leaves is at most half of its step.
            let (sum, error) = eft::two_sum(nodes[low], nodes[high]);
            let left = (sum - 1.0) + error + (rests[low] + rests[high]);
            assert!(left.abs() <= 4.0 * U * U, "node {low} of {count}: {left}");
            assert!(
                rests[low] != 0.0 && rests[low].abs() <= U * nodes[low],
                "node {low} of {count}"
            );
            assert_eq!(weights[low], weights[high], "weight {low} of {count}");
            assert!(weights[low] > 0.0);
        }
    }
    // Gauss–Legendre's lie up to π/2 of an even spacing apart, and those that g moves hardly more than
    // that spacing.
    for rule in &RULES[1..] {
        let nodes = rule.nodes.as_flattened();
        let gap = nodes
            .windows(2)
            .fold(0.0_f64, |gap, pair| gap.at_least(pair[1] - pair[0]));
        let widest = gap * real(rule.count());
        let (least, most) = if rule.moved { (1.1, 1.25) } else { (1.45, 1.571) };
        assert!(widest > least && widest < most, "{}: {widest}", rule.count());
    }
}

/// The powers of x over the panel, up to the (2n − 1)-th by a rule whose nodes stay, and up to where
/// the ninefold power of t times the eighth is that where g moves them: each power at a node within
/// ku of itself from the node's own rounding and (k − 1)u from the products, then the sum's rounding.
#[test]
fn powers_are_integrated_exactly() {
    for rule in &RULES {
        let count = rule.count();
        let powers = if rule.moved { (2 * count - 9) / 9 + 1 } else { 2 * count };
        let mut worst = 0.0_f64;
        for degree in 0..powers {
            let (exact, given) = (1.0 / real(degree + 1), integral(rule, |x| power(x, degree)));
            let bound = (2.0 * real(degree) + 20.0) * U * exact;
            let error = (given - exact).abs();
            assert!(
                error <= 1.01 * bound,
                "{count} nodes, degree {degree}: {given}, {exact}"
            );
            worst = worst.at_least(error / bound);
        }
        println!("{count} nodes: {powers} powers, worst {worst:.3} of the bound");
    }
}

/// sin 2π(a + bx): its integral over the panel is sinc(b) sin 2π(a + b/2), and it is no larger
/// than cosh 2πbη inside a region η high.
#[test]
fn sines_are_integrated_within_what_a_region_says() {
    let mut random = SplitMix64(0x70_616e_656c);
    for (place, rule) in RULES.iter().enumerate() {
        let count = rule.count();
        let mut worst = [0.0_f64; 2];
        let (mut seen, mut left_out) = (0, 0);
        for _ in 0..1000 {
            let (a, b) = (random.unit(), 1.25 * real(count) * random.unit() * random.unit());
            let exact = sinc(b) * sin2pi(0.5f64.mul_add(b, a));
            let given = integral(rule, |x: f64| sin2pi(b.mul_add(x, a)));
            let rest = REGIONS.iter().fold(f64::INFINITY, |least, region| {
                least.at_most(largest(b, region) * region.left_out[place])
            });
            // The phase a + bx within 2u(1 + b) turns, that of a node's own rounding with it, and
            // the sine within u; the reference's three factors within 6u and its phase alike.
            let noise = (2.0 * PI * 3.0 * (1.0 + b) + 2.0) * U;
            let error = (given - exact).abs();
            let bound = 2.0 * noise + 26.0 * U + rest;
            assert!(error <= bound, "{count} nodes, {b} turns: {error} beyond {bound}");
            let beyond = rest > 1e-12;
            worst[usize::from(beyond)] = worst[usize::from(beyond)].at_least(error / bound);
            seen += 1;
            left_out += u32::from(beyond);
        }
        let [within, beyond] = worst;
        println!("{count} nodes: {seen} sines, worst {within:.3}; {left_out} beyond the rule, {beyond:.3}");
        assert!(left_out > 100 && seen - left_out > 50, "{count}: {left_out}");
    }
}

/// How many turns a sine may make over a panel for a rule to leave out no more than 2⁻⁵³, as the regions say: more
/// where g moves the nodes than any ellipse says of as many that stay, from 96 of them on.
#[test]
fn moved_nodes_do_for_more_turns() {
    let most = |does: &dyn Fn(f64) -> bool| {
        let turns = (1..400).map(|k| 0.25 * f64::from(k)).take_while(|b| does(*b)).last();
        turns.unwrap_or(0.0)
    };
    let mut last = 0.0;
    for (place, rule) in RULES.iter().enumerate() {
        let count = real(rule.count());
        let own = most(&|b| {
            REGIONS
                .iter()
                .any(|region| largest(b, region) * region.left_out[place] <= U)
        });
        // By every ellipse, those with a sum of semiaxes of 2^(k/16) times a half.
        let theirs = most(&|b| {
            (1..64).any(|k| {
                let octaves = f64::from(k) / 16.0;
                let height = 0.25 * (exp2(octaves) - exp2(-octaves));
                let grown = exp2(2.0 * PI * b * height / core::f64::consts::LN_2 - 1.0);
                (grown + 1.0) * 2.1 * exp2(-2.0 * count * octaves) / (1.0 - exp2(-2.0 * octaves)) <= U
            })
        });
        println!(
            "{count} nodes, moved {}: {own} turns, {theirs} by any ellipse",
            rule.moved
        );
        assert!(
            own > last || rule.count() == 8 || rule.count() == 64,
            "{count}: {own}, {last}"
        );
        if rule.moved {
            assert!(rule.count() < 96 || own > 1.04 * theirs, "{count}: {own}, {theirs}");
        } else {
            assert!(own >= 0.8 * theirs || theirs < 1.0, "{count}: {own}, {theirs}");
        }
        last = own;
    }
    assert!(last > 65.0, "{last}");
}

/// A region's own numbers. About a rule whose nodes stay it is an ellipse, whose semiaxes sum to half of its ρ and whose
/// foci lie at 0 and 1; about the others it holds what g makes of an ellipse 53089/40320 times as high.
#[test]
fn a_region_is_its_formulas() {
    let terms = [40320.0, 6720.0, 3024.0, 1800.0, 1225.0];
    let total: f64 = terms.iter().sum();
    for region in &REGIONS {
        let &Region {
            height,
            half_width,
            moved,
            ..
        } = region;
        let b = 2.0 * height * if moved { total / terms[0] } else { 1.0 };
        let a = b.mul_add(b, 1.0).sqrt();
        let (ratio, slope) = (a + b, if moved { 2.56 } else { 1.0 });
        if moved {
            // Its corners are not far from what lies in it.
            let (mut wide, mut high, mut steep) = (0.0_f64, 0.0_f64, 0.0_f64);
            for k in 0..=4096 {
                let turns = 0.25 * f64::from(k) / 4096.0;
                let x = [a * sin2pi(0.25 - turns), b * sin2pi(turns)];
                let times = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [a * c - b * d, a * d + b * c];
                let square = times(x, x);
                let mut odd = 9.0;
                let (mut value, mut derivative) = ([0.0; 2], [0.0; 2]);
                for term in terms.iter().rev() {
                    let share = term / total;
                    value = times(value, square);
                    value[0] += share;
                    derivative = times(derivative, square);
                    derivative[0] += odd * share;
                    odd -= 2.0;
                }
                let value = times(value, x);
                (wide, high) = (wide.at_least(value[0]), high.at_least(value[1]));
                steep = steep.at_least((derivative[0] * derivative[0] + derivative[1] * derivative[1]).sqrt());
            }
            assert!(wide <= 2.0 * half_width && wide > 1.98 * half_width, "{height}: {wide}");
            assert!(high <= 2.0 * height && high > 1.97 * height, "{height}: {high}");
            assert!(steep <= slope && steep > 0.8 * slope, "{height}: {steep}");
        } else {
            assert!((half_width + height - 0.5 * ratio).abs() <= 4.0 * U * ratio);
            let focal = (half_width - height) * (half_width + height);
            assert!((focal - 0.25).abs() <= 8.0 * U * half_width * half_width);
        }
        let octaves = log2(ratio);
        assert!((region.nodes * 2.0 * octaves - 1.0).abs() < 1e-12, "{height}");
        for (rule, given) in RULES.iter().zip(region.left_out) {
            if rule.moved != moved {
                assert_eq!(given, f64::INFINITY);
                continue;
            }
            let twice = 2.0 * real(rule.count());
            let own = (2.0 + 2.0 / (twice * twice - 1.0)) * exp2(-octaves * twice);
            let integral = slope * own / (1.0 - 1.0 / (ratio * ratio));
            assert!(
                (given / integral - 1.0).abs() < 1e-11,
                "{height}, {} nodes: {given}",
                rule.count()
            );
        }
        let least = region
            .left_out
            .iter()
            .fold(f64::INFINITY, |least, given| least.at_most(*given));
        assert_eq!(region.least, least);
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The Gauss–Legendre rules (docs/MATH.md §2.5): their nodes and weights as
//! the tables hold them, the monomials up to degree 2n − 1 that each rule
//! integrates exactly, within the bound of [`Rule::sum`]'s rounding and of the
//! nodes', and the constants of their truncation.

use keptone_math::quadrature::{HIGHEST, LOWEST, Rule};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// A count as a binary64.
fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a small count"))
}

#[test]
fn every_rule_is_there_once() {
    let orders: Vec<usize> = Rule::all().map(Rule::order).collect();
    assert_eq!(orders, (LOWEST..=HIGHEST).collect::<Vec<_>>());
    assert_eq!(Rule::new(2), None);
    assert_eq!(Rule::new(17), None);
    assert_eq!(Rule::new(3), Some(Rule::THREE));
    for rule in Rule::all() {
        assert_eq!(rule.nodes().len(), rule.order());
        assert_eq!(rule.weights().len(), rule.order());
    }
}

#[test]
fn nodes_and_weights_lie_as_the_rule_has_them() {
    for rule in Rule::all() {
        let (nodes, weights) = (rule.nodes(), rule.weights());
        let n = rule.order();
        for pair in nodes.windows(2) {
            assert!(pair[0] < pair[1], "{n}: the nodes ascend");
        }
        assert!(nodes[0] > 0.0 && nodes[n - 1] < 1.0, "{n}: the nodes lie inside");
        for low in 0..n {
            let high = n - 1 - low;
            // Each node within half a step of its value: the two, symmetric
            // about 1/2, sum to 1 within a step, 2u, and their weights are the
            // same.
            assert!((nodes[low] + nodes[high] - 1.0).abs() <= 2.0 * U, "{n}: node {low}");
            assert_eq!(weights[low], weights[high], "{n}: weight {low}");
            assert!(weights[low] > 0.0);
        }
        if n % 2 == 1 {
            assert_eq!(nodes[n / 2], 0.5, "{n}: the middle node");
        }
        // The weights' values sum to 1, each within u of its value and each
        // sum within u of itself.
        let sum: f64 = weights.iter().sum();
        assert!((sum - 1.0).abs() <= 2.0 * real(n) * U, "{n}: the weights sum to {sum}");
    }
}

#[test]
fn each_rule_integrates_its_polynomials() {
    for rule in Rule::all() {
        let n = rule.order();
        for degree in 0..2 * n {
            // xᵏ at each node, by k − 1 products: within ku relatively of the
            // node's power from its rounding, u of it, and within (k − 1)u
            // from the products; then the sum's (⌈n/2⌉ + 2)u.
            let values: Vec<f64> = rule
                .nodes()
                .iter()
                .map(|node| (0..degree).fold(1.0, |power, _| power * node))
                .collect();
            let exact = 1.0 / real(degree + 1);
            let sum = rule.sum(&values);
            let bound = (real(n.div_ceil(2)) + 2.0 + 2.0 * real(degree)) * U * exact;
            assert!(
                (sum - exact).abs() <= bound,
                "{n}-point rule, degree {degree}: {sum:e}, exactly {exact:e}"
            );
        }
    }
}

#[test]
fn a_rule_sums_only_its_own_values() {
    let rule = Rule::new(4).expect("a rule");
    let ones = [1.0; 6];
    let sum = rule.sum(&ones);
    assert!((sum - 1.0).abs() <= 4.0 * U, "{sum}");
    assert_eq!(rule.sum(&[]), 0.0);
    // A value missing is taken as 0: the first pair alone.
    let first = rule.sum(&[1.0]);
    assert_eq!(first, rule.weights()[0]);
}

#[test]
fn the_constants_of_the_truncation() {
    // (2n + 1)((2n)!)³/(n!)⁴: 2016000 for n = 3, exactly, and growing with n.
    assert_eq!(Rule::THREE.constant(), 2_016_000.0);
    assert_eq!(
        Rule::new(4).expect("a rule").constant(),
        9.0 * 40320.0_f64.powi(3) / 24.0_f64.powi(4)
    );
    for pair in Rule::all().collect::<Vec<_>>().windows(2) {
        assert!(pair[1].constant() > pair[0].constant());
    }
}

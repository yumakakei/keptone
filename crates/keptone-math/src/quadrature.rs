// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The n-point Gauss–Legendre rules on [0, 1] for n from 3 to 16 (docs/MATH.md
//! §2.5): their nodes and weights, the binary64 nearest to each of mpmath's
//! values (`scripts/gauss_legendre.py`, `src/gauss_legendre.rs`), the
//! weighted sum of values at the nodes, and the constant of the truncation.
//!
//! The n-point rule integrates a polynomial of degree 2n − 1 exactly, and on an
//! interval of length h errs by h^(2n+1)·(n!)⁴/((2n + 1)((2n)!)³) times a 2n-th
//! derivative of the integrand at some point of it: the remainder γₙf⁽²ⁿ⁾(ξ)/(2n)!
//! with Gauss–Legendre's γₙ = 2^(2n+1)(n!)⁴/((2n + 1)((2n)!)²) on [−1, 1]
//! \[DLMF-3.5 (3.5.19), (3.5.21)\], moved to an interval of length h by the
//! factor (h/2)^(2n+1). [`Rule::constant`] is the reciprocal of that constant,
//! 2016000 for n = 3.

use crate::gauss_legendre::{CONSTANTS, NODES, WEIGHTS};

/// The lowest order of the rules, 3.
pub const LOWEST: usize = 3;

/// The highest order of the rules, 16.
pub const HIGHEST: usize = 16;

/// An n-point Gauss–Legendre rule on [0, 1].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule {
    /// n − 3, the rule's place in the tables.
    index: usize,
}

impl Rule {
    /// The 3-point rule.
    pub const THREE: Self = Self { index: 0 };

    /// The n-point rule, none where n is not from 3 to 16.
    #[must_use]
    pub const fn new(order: usize) -> Option<Self> {
        if order >= LOWEST && order <= HIGHEST {
            Some(Self { index: order - LOWEST })
        } else {
            None
        }
    }

    /// Every rule, from the 3-point one to the 16-point one.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..=HIGHEST - LOWEST).map(|index| Self { index })
    }

    /// n, its count of nodes.
    #[must_use]
    pub const fn order(self) -> usize {
        self.index + LOWEST
    }

    /// Its nodes on [0, 1], in ascending order, each the binary64 nearest to
    /// its value.
    #[must_use]
    pub const fn nodes(self) -> &'static [f64] {
        NODES[self.index]
    }

    /// Its weights, in the nodes' order, each the binary64 nearest to its
    /// value, the exact values summing to 1; a node's weight and that of the
    /// node placed as far from the other end are the same.
    #[must_use]
    pub const fn weights(self) -> &'static [f64] {
        WEIGHTS[self.index]
    }

    /// (2n + 1)((2n)!)³/(n!)⁴, the reciprocal of the constant of its
    /// truncation, the binary64 nearest to it: the rule errs by h^(2n+1) times
    /// a 2n-th derivative of the integrand divided by it.
    #[must_use]
    pub const fn constant(self) -> f64 {
        CONSTANTS[self.index]
    }

    /// The weighted sum of values at its nodes, Σ wᵢvᵢ over [0, 1], `values`
    /// in the nodes' order: the values of a node and of the node placed as far
    /// from the other end summed and weighted together, from the outermost
    /// pair in, by fused steps, the middle node last where n is odd.
    ///
    /// Of values of one sign, it lies within (⌈n/2⌉ + 2)u of the rule's exact
    /// sum relatively, to the first order: each weight within u of its value
    /// relatively, half a step of binary64, which moves the sum by u of itself
    /// at most; each pair's sum within u; and ⌈n/2⌉ fused steps, a rounding
    /// each. Values beyond the rule's count are not read; missing ones are
    /// taken as 0.
    #[must_use]
    pub fn sum(self, values: &[f64]) -> f64 {
        let weights = self.weights();
        let count = weights.len();
        let value = |index: usize| values.get(index).copied().unwrap_or(0.0);
        let mut sum = 0.0;
        for (low, weight) in weights.iter().enumerate().take(count / 2) {
            let high = count - 1 - low;
            sum = weight.mul_add(value(low) + value(high), sum);
        }
        if count % 2 == 1 {
            let middle = count / 2;
            sum = weights[middle].mul_add(value(middle), sum);
        }
        sum
    }
}

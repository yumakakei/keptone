// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The rules of a panel (docs/MATH.md §12.8): 8, 16 and so on up to 64 Gauss–Legendre nodes on
//! [0, 1] and their weights, by which a function's values at the nodes give its integral over the
//! panel, with the bound of what the function's own course between the nodes leaves out.
//!
//! The nodes and the weights are the binary64 nearest to their values, which
//! `scripts/panel_rule.py` computes with mpmath.

pub use crate::panel_rule::{OF_8, OF_16, OF_24, OF_32, OF_40, OF_48, OF_56, OF_64};

/// The most nodes that a rule has.
pub const COUNT: usize = 64;

/// How many rules there are.
pub const RULES: usize = COUNT / 8;

/// Room for a value at each of a panel's nodes, whatever its rule.
pub type Values = [f64; COUNT];

/// The nodes of a rule by its place among them, from 0 on: 8 of the first, 8 more of each after it.
#[must_use]
pub const fn count(rule: usize) -> usize {
    8 * (rule + 1)
}

/// A rule of N nodes.
#[derive(Debug, PartialEq)]
pub struct Rule<const N: usize> {
    /// The nodes on [0, 1], ascending, each the binary64 nearest to its value.
    pub nodes: [f64; N],
    /// What each of the nodes leaves of its value, the binary64 nearest to it, within 2⁻¹⁰⁶ of a
    /// panel. On a panel of many samples a node's own rounding would move it by several u of a
    /// sample, and an integral with it by as much of its integrand's slope.
    pub rests: [f64; N],
    /// The weights wⱼ, each the binary64 nearest to its value, the exact values summing to 1: the
    /// integral over [0, 1] is Σ wⱼvⱼ of the values vⱼ at the nodes.
    pub weights: [f64; N],
}

impl<const N: usize> Rule<N> {
    /// Its nodes, what each leaves of its value, and its weights.
    const fn parts(&self) -> [&[f64]; 3] {
        [&self.nodes, &self.rests, &self.weights]
    }
}

/// The nodes of the rule that has so many, what each of them leaves of its value, and the weights;
/// those of the most nodes for a count that no rule has.
#[must_use]
pub const fn parts(count: usize) -> [&'static [f64]; 3] {
    match count {
        8 => OF_8.parts(),
        16 => OF_16.parts(),
        24 => OF_24.parts(),
        32 => OF_32.parts(),
        40 => OF_40.parts(),
        48 => OF_48.parts(),
        56 => OF_56.parts(),
        _ => OF_64.parts(),
    }
}

/// The ellipse about [0, 1] with its foci at 0 and 1 and with semiaxes that sum to half of a ratio
/// ρ > 1, and the bound that follows for a function analytic inside it, by how large it is there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse {
    /// Its semiaxis along the real line, (ρ + 1/ρ)/4: it reaches from 1/2 less this to 1/2 more.
    pub half_width: f64,
    /// Its semiaxis across the real line, (ρ − 1/ρ)/4: the largest imaginary part inside it.
    pub height: f64,
    /// What each rule's integral leaves out at most of a function that is no larger than 1 inside
    /// it, by the rule's place ([`count`]).
    pub integrals: [f64; RULES],
}

impl Ellipse {
    /// The ellipse of a ratio ρ > 1.
    ///
    /// Moved to [−1, 1], a function of size at most 1 inside it has Chebyshev coefficients
    /// |aₖ| ≤ 2ρ⁻ᵏ \[TREFETHEN-GAUSS (4.7)\]. The rule of n nodes integrates every Tₖ of k < 2n and
    /// every odd one exactly, and errs by 2 + 2/(k² − 1) at most of the others
    /// \[TREFETHEN-GAUSS (5.6)\], so that on [0, 1], half as long, it errs by
    /// (2 + 2/(4n² − 1))ρ⁻²ⁿ/(1 − ρ⁻²) at most. The bound is raised by 2⁻⁴⁰ of itself for the
    /// roundings of this function.
    #[must_use]
    pub const fn new(ratio: f64) -> Self {
        const RAISED: f64 = 1.0 + f64::from_bits((1023 - 40) << 52);
        let inverse = 1.0 / ratio;
        let mut sixteenth = inverse;
        let mut squarings = 0;
        while squarings < 4 {
            sixteenth *= sixteenth;
            squarings += 1;
        }
        let mut integrals = [0.0; RULES];
        // ρ⁻²ⁿ and 2n of the rule of n nodes.
        let (mut power, mut twice) = (1.0, 0.0);
        let mut rule = 0;
        while rule < RULES {
            power *= sixteenth;
            twice += 16.0;
            integrals[rule] = RAISED * (2.0 + 2.0 / (twice * twice - 1.0)) * power / (1.0 - inverse * inverse);
            rule += 1;
        }
        Self {
            half_width: 0.25 * (ratio + inverse),
            height: 0.25 * (ratio - inverse),
            integrals,
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The rules of a panel (docs/MATH.md §12.8): 8 to 128 nodes on [0, 1] and their weights, by which a
//! function's values at the nodes give its integral over the panel, and the regions about the panel by
//! which what a rule leaves out is bounded.
//!
//! Those of up to 56 nodes are Gauss–Legendre's, whose nodes crowd toward a panel's ends and leave gaps
//! in its middle that ask for more of them. In those of 64 and more a polynomial g moves them inwards,
//! arcsin's series up to t⁹ scaled to give 1 at 1,
//! (40320t + 6720t³ + 3024t⁵ + 1800t⁷ + 1225t⁹)/53089 \[HALE-TREFETHEN (4.3)\].
//!
//! The nodes and the weights are the binary64 nearest to their values, which
//! `scripts/panel_rule.py` computes with mpmath.

pub use crate::panel_rule::{REGIONS, RULES};

/// The most nodes that a rule has.
pub const COUNT: usize = 128;

/// Eight numbers side by side: the nodes of a panel come by eights, so that the compiler keeps
/// what is worked out at eight of them in the processor's vectors from step to step.
pub type Eight = [f64; 8];

/// Room for a value at each of a panel's nodes, whatever its rule.
pub type Values = [Eight; COUNT / 8];

/// A rule: as many nodes as a multiple of 8, and what goes with each.
#[derive(Debug, PartialEq)]
pub struct Rule {
    /// Whether its nodes are moved by g.
    pub moved: bool,
    /// The nodes on [0, 1], ascending, each the binary64 nearest to its value.
    pub nodes: &'static [Eight],
    /// What each of the nodes leaves of its value, the binary64 nearest to it, within 2⁻¹⁰⁶ of a
    /// panel. On a panel of many samples a node's own rounding would move it by several u of a
    /// sample, and an integral with it by as much of its integrand's slope.
    pub rests: &'static [Eight],
    /// The weights wⱼ, each the binary64 nearest to its value, the exact values summing to 1: the
    /// integral over [0, 1] is Σ wⱼvⱼ of the values vⱼ at the nodes.
    pub weights: &'static [Eight],
}

impl Rule {
    /// How many nodes it has.
    #[must_use]
    pub const fn count(&self) -> usize {
        8 * self.nodes.len()
    }
}

/// A region about a panel off the real line, and what the rules of one kind leave out of the integral of a
/// function that is analytic inside it, by how large that is there.
///
/// For the rules whose nodes stay it is an ellipse with its foci at the panel's ends. Moved to [−1, 1], a
/// function of size at most 1 inside the ellipse whose semiaxes there sum to ρ has Chebyshev
/// coefficients |aₖ| ≤ 2ρ⁻ᵏ \[TREFETHEN-GAUSS (4.7)\]. The rule of n nodes integrates every Tₖ of k < 2n
/// and every odd one exactly, and errs by 2 + 2/(k² − 1) at most of the others \[TREFETHEN-GAUSS (5.6)\],
/// so that on [0, 1], half as long, it errs by (2 + 2/(4n² − 1))ρ⁻²ⁿ/(1 − ρ⁻²) at most.
///
/// A rule whose nodes g moves is that rule for f(g(t))g′(t) \[HALE-TREFETHEN (Theorem 2.2)\]. Its region is a
/// rectangle that holds what g makes of an ellipse 53089/40320 times as high as itself, on which g's
/// slope is at most 2.56 and multiplies the bound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    /// How high it is, in lengths of the panel: the largest imaginary part inside it.
    pub height: f64,
    /// How far it reaches from the panel's middle along the real line, in the same.
    pub half_width: f64,
    /// About how many nodes more of its rules leave out an octave less.
    pub nodes: f64,
    /// Whether it tells of the rules whose nodes g moves, or of the others.
    pub moved: bool,
    /// What each rule leaves out at the most of the integral over [0, 1] of a function that is no
    /// larger than 1 inside it, by the rule's place among [`RULES`]: ∞ where the region says nothing
    /// of the rule.
    pub left_out: [f64; RULES.len()],
    /// The least of these.
    pub least: f64,
}

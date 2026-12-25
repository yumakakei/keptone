// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The rule of a panel (docs/MATH.md §12.8): 32 Gauss–Legendre nodes on [0, 1] and their
//! weights, by which a function's values at the nodes give its integral over the panel, with
//! the bound of what the function's own course between the nodes leaves out.
//!
//! The nodes and the weights are the binary64 nearest to their values, which
//! `scripts/panel_rule.py` computes with mpmath.

use crate::panel_rule::{NODES, RESTS, WEIGHTS};

/// The count of a panel's nodes.
pub const COUNT: usize = 32;

/// A value at each of a panel's nodes.
pub type Values = [f64; COUNT];

/// The nodes on [0, 1], ascending, each the binary64 nearest to its value.
#[must_use]
pub fn nodes() -> &'static Values {
    &NODES
}

/// What each of [`nodes`] leaves of its value, the binary64 nearest to it, within 2⁻¹⁰⁶ of a
/// panel. On a panel of many samples a node's own rounding would move it by several u of a
/// sample, and an integral with it by as much of its integrand's slope.
#[must_use]
pub fn rests() -> &'static Values {
    &RESTS
}

/// The rule's weights wⱼ, each the binary64 nearest to its value, the exact values summing to 1:
/// the integral over [0, 1] is Σ wⱼvⱼ of the values vⱼ at the nodes.
#[must_use]
pub fn weights() -> &'static Values {
    &WEIGHTS
}

/// The ellipse about [0, 1] with its foci at 0 and 1 and with semiaxes that sum to half of a ratio
/// ρ > 1, and the bound that follows for a function analytic inside it, by how large it is there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse {
    /// Its semiaxis along the real line, (ρ + 1/ρ)/4: it reaches from 1/2 less this to 1/2 more.
    pub half_width: f64,
    /// Its semiaxis across the real line, (ρ − 1/ρ)/4: the largest imaginary part inside it.
    pub height: f64,
    /// What the rule's integral leaves out at most of a function that is no larger than 1 inside it.
    pub integral: f64,
}

impl Ellipse {
    /// The ellipse of a ratio ρ > 1.
    ///
    /// Moved to [−1, 1], a function of size at most 1 inside it has Chebyshev coefficients
    /// |aₖ| ≤ 2ρ⁻ᵏ \[TREFETHEN-GAUSS (4.7)\]. The rule integrates every Tₖ of k < 64 and every odd
    /// one exactly, and errs by 2 + 2/(k² − 1) at most of the others \[TREFETHEN-GAUSS (5.6)\], so
    /// that on [0, 1], half as long, it errs by (2 + 2/4095)ρ⁻⁶⁴/(1 − ρ⁻²) at most. The bound is
    /// raised by 2⁻⁴⁰ of itself for the roundings of this function.
    #[must_use]
    pub const fn new(ratio: f64) -> Self {
        const RAISED: f64 = 1.0 + f64::from_bits((1023 - 40) << 52);
        let inverse = 1.0 / ratio;
        let mut power = inverse;
        let mut squarings = 0;
        while squarings < 5 {
            power *= power;
            squarings += 1;
        }
        Self {
            half_width: 0.25 * (ratio + inverse),
            height: 0.25 * (ratio - inverse),
            integral: RAISED * (2.0 + 2.0 / 4095.0) * power * power / (1.0 - inverse * inverse),
        }
    }
}

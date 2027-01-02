// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An operator at the nodes of a panel (docs/MATH.md §12.1): its phase, which others turn, the sine of that, and its gain.
//!
//! On an i7-1360P's performance core a node takes 0.91 ns with the kernel for AVX2 where the portable form takes 1.49, and
//! 1.34 for 1.88 where the pitch moves (128 nodes and 32, the least of several runs at some 4.9 GHz). Where no machine at
//! hand tells the times, the instructions for 128 nodes are counted: AVX-512's kernel takes 1013, where AVX2's takes 2054 and
//! the compiler's code for x86-64-v4 1560, and NEON's 3536 where the compiler's takes 4674.

use mutos_math::eft::two_product;

use crate::numbers::{NUMBERS, SHIFT};
use crate::turns::{COSINE, SINE};
use crate::{Eight, Level, arch, each};

/// The most nodes that are taken together; of a longer rule so many after one another.
pub const MOST: usize = 128;

/// The size of a phase, in turns, up to which the kernels tell its parts of a turn, 2⁴⁴.
pub const LARGEST: f64 = f64::from_bits((1023 + 44) << 52);

/// The turns over a panel up to which a place's share of them takes one fused step, which then rounds by u/4 at the most:
/// half as much as the phase itself does.
pub(crate) const NEAR: f64 = 0.5;

/// An operator over a panel, whose nodes x go from 0 to 1.
#[derive(Debug, Clone, Copy)]
pub struct Operator<'a> {
    /// The nodes by eights.
    pub nodes: &'a [Eight],
    /// What each node leaves of its exact value.
    pub rests: &'a [Eight],
    /// The nodes' places s in the stretch over which the bend and the gain are told.
    pub places: &'a [Eight],
    /// The turns of its phase at the node 0, but for what bends it, as the sum of two, of which the first is no further from
    /// 0 than half a turn.
    pub start: (f64, f64),
    /// The turns that it goes on by from there to the node 1, as the sum of two.
    pub step: (f64, f64),
    /// The turns that a moving pitch adds, Σ bₖsᵏ, from b₀ on.
    pub bend: &'a [f64],
    /// The turns that other operators add at each node, where any do. A phase with these and with the bend that is to stay below
    /// [`LARGEST`] in size may come less any whole number.
    pub heard: Option<&'a [Eight]>,
    /// Its gain, Σ gₖsᵏ, from g₀ on.
    pub gain: &'a [f64],
}

impl<'a> Operator<'a> {
    /// One whose phases are known.
    #[must_use]
    pub const fn hearing(nodes: &'a [Eight], places: &'a [Eight], phases: &'a [Eight], gain: &'a [f64]) -> Self {
        Self {
            nodes,
            rests: nodes,
            places,
            start: (0.0, 0.0),
            step: (0.0, 0.0),
            bend: &[],
            heard: Some(phases),
            gain,
        }
    }
}

/// The operator's output at each node, g sin 2πθ.
///
/// Each is within 0.51 units in its last place, 0.78 by the kernel for AVX-512, of g sin 2πθ̂ for the gain as it is computed
/// and a phase θ̂ that is within u(2 + |θ| + (n + 4)β) of θ, n the number of the bend's terms and β the sum of their sizes; the
/// gain is within mγ u of its series, m the number of its terms and γ the sum of theirs (`scripts/rounding_bounds.py`). Of
/// slices of several lengths as many nodes are taken as the shortest has, and other outputs stay as they are.
#[inline]
pub fn outputs(level: Level, operator: &Operator<'_>, out: &mut [Eight]) {
    if !arch::outputs(level, operator, out) {
        in_parts(level, operator, out);
    }
}

/// [`outputs`] of any nodes and series, by the portable form where the level's kernel has not done it: as many nodes as all
/// slices have, and of more than go together so many after one another.
fn in_parts(level: Level, operator: &Operator<'_>, out: &mut [Eight]) {
    let Operator {
        nodes,
        rests,
        places,
        bend,
        heard,
        gain,
        ..
    } = *operator;
    let lengths = [
        nodes.len(),
        rests.len(),
        places.len(),
        heard.map_or(usize::MAX, <[Eight]>::len),
    ];
    let count = lengths.into_iter().fold(out.len(), usize::min);
    // A series without a term is 0.
    let [bend, gain] = [bend, gain].map(|terms| if terms.is_empty() { &[0.0] } else { terms });
    for (k, out) in out[..count].chunks_mut(MOST / 8).enumerate() {
        let from = k * (MOST / 8);
        let operator = Operator {
            nodes: &nodes[from..],
            rests: &rests[from..],
            places: &places[from..],
            bend,
            heard: heard.map(|heard| &heard[from..]),
            gain,
            ..*operator
        };
        if !arch::outputs(level, &operator, out) {
            in_rust(&operator, out);
        }
    }
}

/// Σ cₖxᵏ at eight places by Horner's rule.
#[inline]
fn horner(terms: &[f64], x: &Eight) -> Eight {
    terms
        .iter()
        .rev()
        .fold([0.0; 8], |sum, term| each(|i| sum[i].mul_add(x[i], *term)))
}

/// The portable form of [`outputs`].
fn in_rust(operator: &Operator<'_>, out: &mut [Eight]) {
    let Operator { start, step, .. } = *operator;
    for (k, out) in out.iter_mut().enumerate() {
        let (x, rests, s) = (&operator.nodes[k], &operator.rests[k], &operator.places[k]);
        let bend = horner(operator.bend, s);
        let turns = each(|i| {
            let (whole, rest) = two_product(step.0, x[i]);
            let small = step.0.mul_add(rests[i], step.1.mul_add(x[i], bend[i] + start.1)) + rest;
            (start.0 + (whole - whole.round_ties_even())) + small
        });
        let turns = operator.heard.map_or(turns, |heard| each(|i| turns[i] + heard[k][i]));
        let gain = horner(operator.gain, s);
        *out = each(|i| {
            let (sine, rest) = sine(turns[i]);
            gain[i].mul_add(sine, gain[i] * rest)
        });
    }
}

/// sin 2πx of a phase x in turns, up to 2⁴⁴ of them, as a rounded sum and the rest, below a thousandth of it (MATH §12.1).
#[inline]
fn sine(x: f64) -> (f64, f64) {
    let shifted = x + SHIFT;
    let t = x - (shifted - SHIFT);
    let [sine, sine_rest, slope, slope_rest] = NUMBERS.rows[row(shifted)];
    let square = t * t;
    let tail = |[a, b, c]: [f64; 3]| c.mul_add(square, b).mul_add(square, a);
    let whole = slope.mul_add(t, sine);
    // −2πt cos, but for what the sum's rounding leaves, and that.
    let turned = sine - whole;
    let lost = slope.mul_add(t, turned);
    let more = turned.mul_add(-tail(SINE), sine * tail(COSINE));
    (whole, more.mul_add(square, slope_rest.mul_add(t, sine_rest)) + lost)
}

/// The row that [`SHIFT`] and a phase have in their lowest bits.
#[expect(clippy::as_conversions, reason = "seven bits are left")]
const fn row(shifted: f64) -> usize {
    (shifted.to_bits() & 127) as usize
}

#[cfg(test)]
mod tests {
    use super::{Operator, outputs};
    use crate::Level;

    /// The kernels run here with a look at the registers that they have to give back.
    #[test]
    fn kernels_keep_what_is_not_theirs() {
        let eights = [[0.25; 8]; 16];
        for level in Level::available() {
            for count in [1, 2, 7, 16] {
                for step in [0.0, 3.0] {
                    for terms in [&[0.5][..], &[0.5, 0.0], &[0.5, 0.0, 0.0, 0.0]] {
                        let operator = Operator {
                            nodes: &eights,
                            rests: &[[0.0; 8]; 16],
                            places: &eights,
                            start: (-0.25, 0.0),
                            step: (step, 0.0),
                            bend: terms,
                            heard: None,
                            gain: terms,
                        };
                        let mut out = [[0.0; 8]; 16];
                        outputs(level, &operator, &mut out[..count]);
                        // A quarter of a turn, or that and three quarters.
                        let expected = if step == 0.0 { 0.5 } else { 0.0 };
                        let given = out[..count].iter().flatten();
                        assert!(
                            given.copied().all(|out: f64| (out - expected).abs() == 0.0),
                            "{}",
                            level.name()
                        );
                    }
                }
            }
        }
    }
}

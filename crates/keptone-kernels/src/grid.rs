// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The grid of the output (docs/MATH.md §12.9): values at any instants go into the cells between its points, by whose
//! sums they all reach the points at once.

use crate::{Eight, Level, arch, each};

/// How many sums a cell has, as many as the points of the grid that a value reaches.
pub const WIDTH: usize = 16;

/// What lies between two points of the grid, p and p + 1: Σ vsᵐ of the values v at their places s, from −1 at p to 1 at
/// p + 1, for m from 0 to 15.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C, align(64))]
pub struct Cell(pub [f64; WIDTH]);

impl Cell {
    /// One with nothing in it.
    pub const EMPTY: Self = Self([0.0; WIDTH]);

    /// Whether nothing lies in it. All of its sums are looked at at once, as most cells of a quantum of slow voices have
    /// none.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.iter().fold(0, |bits, sum| bits | sum.to_bits()) == 0
    }
}

/// The most nodes that go into the cells together; of a longer rule so many after one another.
pub(crate) const MOST: usize = 128;

/// What a place that has been added to it is rounded to, a cell's middle, and has it in its lowest bits: 1.5·2⁵³, in whose
/// binade the numbers are 2 apart, the length of a cell.
pub(crate) const ROUND: f64 = f64::from_bits(((1023 + 53) << 52) | (1 << 51));

/// A rule's nodes as they lie on the grid.
#[derive(Debug, Clone, Copy)]
pub struct Laid<'a> {
    /// The nodes on [0, 1] by eights, ascending.
    pub nodes: &'a [Eight],
    /// What each node leaves of its exact value.
    pub rests: &'a [Eight],
    /// Their weights.
    pub weights: &'a [Eight],
    /// How many steps of the grid the place 0 lies after the first cell's lower point, 0 or more: a number whose distances
    /// from the grid's points about the nodes binary64 holds, as it does for multiples of 2⁻⁴⁶ over 64 steps.
    pub start: f64,
    /// Over how many steps the nodes go from 0 to 1.
    pub length: f64,
    /// By what every value is multiplied beside its node's weight.
    pub share: f64,
}

/// Adds values at a rule's nodes to the cells in which they lie, each times its weight and the share: a v at a place s of
/// its cell gives vsᵐ to the m-th sum.
///
/// Each place s is within u of the node's. What a value gives to the m-th sum is within (m + 2)u of vsᵐ for that s, m for
/// the powers' roundings and 2 for v's, and a sum rounds once with each value that it takes and twice more. A node on a
/// point of the grid may go into the cell on either side, and one beyond the last cell goes into that. Of slices of
/// several lengths it takes as many nodes as the shortest has.
///
/// Of 128 nodes over 15 cells one takes 2.0 ns in the portable form and 1.2 with AVX2, on an i7-1360P's performance core at
/// 4.8 GHz (`keptone-tools bench --loops`). Where no machine at hand tells the times, the instructions for all of them are
/// counted: AVX-512's kernel takes 1822, where AVX2's takes 3005 and the compiler's code for x86-64-v4 7727, and NEON's 4413
/// where the compiler's takes 5996.
pub fn into_cells(level: Level, laid: &Laid<'_>, values: &[Eight], cells: &mut [Cell]) {
    let lengths = [laid.nodes.len(), laid.rests.len(), laid.weights.len(), values.len()];
    let count = lengths.into_iter().fold(usize::MAX, usize::min);
    if cells.is_empty() {
        return;
    }
    for from in (0..count).step_by(MOST / 8) {
        let own = from..(from + MOST / 8).min(count);
        let laid = Laid {
            nodes: &laid.nodes[own.clone()],
            rests: &laid.rests[own.clone()],
            weights: &laid.weights[own.clone()],
            ..*laid
        };
        if !arch::into_cells(level, &laid, &values[own.clone()], cells) {
            in_rust(&laid, &values[own], cells);
        }
    }
}

/// The portable form of [`into_cells`] for up to [`MOST`] nodes, of which the slices have as many each.
///
/// Places are taken in halves of a step, by which a cell is 2 long and its middle 2c for the cell c, so that a place's
/// distance from the nearest even number is s. Each node's first four products and s⁴ are worked out for all nodes first;
/// then a cell's nodes, which follow one another, are added up by themselves before the cell takes them.
fn in_rust(laid: &Laid<'_>, values: &[Eight], cells: &mut [Cell]) {
    let (slope, from) = (2.0 * laid.length, 2.0f64.mul_add(laid.start, -1.0));
    let (mut which, mut fourths, mut firsts) = ([0_usize; MOST], [0.0; MOST], [[0.0_f64; 4]; MOST]);
    let rooms = which.as_chunks_mut::<8>().0.iter_mut();
    let rooms = rooms
        .zip(fourths.as_chunks_mut::<8>().0)
        .zip(firsts.as_chunks_mut::<8>().0);
    let given = laid.nodes.iter().zip(laid.rests).zip(laid.weights.iter().zip(values));
    for (((nodes, rests), (weights, values)), ((which, fourths), firsts)) in given.zip(rooms) {
        let middles = each(|i| slope.mul_add(nodes[i], from) + ROUND);
        let s = each(|i| {
            let near = slope.mul_add(nodes[i], from - (middles[i] - ROUND));
            slope.mul_add(rests[i], near)
        });
        *which = middles.map(cell);
        let squares = each(|i| s[i] * s[i]);
        *fourths = each(|i| squares[i] * squares[i]);
        let values = each(|i| laid.share * weights[i] * values[i]);
        let odd = each(|i| values[i] * s[i]);
        *firsts = core::array::from_fn(|i| [values[i], odd[i], values[i] * squares[i], odd[i] * squares[i]]);
    }
    let count = 8 * values.len();
    let (mut fourths, mut firsts) = (&fourths[..count], &firsts[..count]);
    for run in which[..count].chunk_by(PartialEq::eq) {
        let own = fourths.split_at(run.len());
        let (own_firsts, next) = firsts.split_at(run.len());
        (fourths, firsts) = (own.1, next);
        let mut sums = [[0.0_f64; 4]; WIDTH / 4];
        for (first, fourth) in own_firsts.iter().zip(own.0) {
            let mut products = *first;
            for sums in &mut sums {
                *sums = core::array::from_fn(|m| sums[m] + products[m]);
                products = products.map(|product| product * fourth);
            }
        }
        let cell = run[0].min(cells.len() - 1);
        for (own, sum) in cells[cell].0.iter_mut().zip(sums.as_flattened()) {
            *own += sum;
        }
    }
}

/// The cell whose middle [`ROUND`] has been added to: the lowest bits.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the lowest 32 bits are all that count the cells"
)]
const fn cell(rounded: f64) -> usize {
    rounded.to_bits() as u32 as usize
}

#[cfg(test)]
mod tests {
    use super::{Cell, Laid, into_cells};
    use crate::Level;

    /// The kernels run here with a look at the registers that they have to give back.
    #[test]
    fn kernels_keep_what_is_not_theirs() {
        for level in Level::available() {
            for eights in 1..=17 {
                for length in [0.5, 7.9] {
                    // One number after another from 0 up to 1, whose cells come by themselves and several nodes a cell.
                    let whole = f64::from(u8::try_from(8 * eights).expect("a few"));
                    let mut gone = 0.0;
                    let nodes: Vec<[f64; 8]> = (0..eights)
                        .map(|_| {
                            core::array::from_fn(|_| {
                                gone += 1.0;
                                gone / whole
                            })
                        })
                        .collect();
                    let laid = Laid {
                        nodes: &nodes,
                        rests: &nodes.iter().map(|_| [0.0; 8]).collect::<Vec<_>>(),
                        weights: &nodes.iter().map(|_| [1.0; 8]).collect::<Vec<_>>(),
                        start: 0.05,
                        length,
                        share: 1.0,
                    };
                    let mut cells = [Cell::EMPTY; 8];
                    into_cells(
                        level,
                        &laid,
                        &nodes.iter().map(|_| [1.0; 8]).collect::<Vec<_>>(),
                        &mut cells,
                    );
                    let given: f64 = cells.iter().map(|cell| cell.0[0]).sum();
                    assert_eq!(given.to_bits(), whole.to_bits(), "{}", level.name());
                }
            }
        }
    }
}

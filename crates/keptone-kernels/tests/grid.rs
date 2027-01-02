// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The loops of the output's grid (docs/MATH.md §12.9, docs/DESIGN.md §10), each at every level of instructions that the
//! processor has, against double-double arithmetic.

use keptone_kernels::grid::{Cell, Laid, WIDTH, into_cells};
use keptone_kernels::{Eight, Level};
use mutos_math::dd::DoubleDouble;
use mutos_math::eft::two_product;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The least distance of two places on the grid, 2⁻⁴⁶ of a step.
const GRAIN: f64 = f64::from_bits((1023 - 46) << 52);

/// The outputs of a `SplitMix64` generator as numbers of [0, 1).
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        f64::from(u32::try_from((z ^ (z >> 31)) >> 32).expect("32 bits")) / 4_294_967_296.0
    }

    /// A number of [−1, 1).
    fn signed(&mut self) -> f64 {
        2.0f64.mul_add(self.unit(), -1.0)
    }

    /// As many eights.
    fn eights(&mut self, count: usize, mut of: impl FnMut(&mut Self) -> f64) -> Vec<Eight> {
        (0..count).map(|_| std::array::from_fn(|_| of(self))).collect()
    }
}

/// A rule's nodes, which ascend from near 0 to near 1, with rests as small as half a step of each.
struct Rule {
    nodes: Vec<Eight>,
    rests: Vec<Eight>,
    weights: Vec<Eight>,
}

impl Rule {
    fn of(eights: usize, random: &mut Random) -> Self {
        let gaps = random.eights(eights, |random| 0.05 + random.unit());
        let whole = gaps.iter().flatten().sum::<f64>() * 1.000_001;
        let mut gone = 0.0;
        let nodes = gaps.iter().map(|gaps| {
            gaps.map(|gap| {
                gone += gap;
                gone / whole
            })
        });
        let nodes: Vec<Eight> = nodes.collect();
        let rests = nodes
            .iter()
            .map(|nodes| nodes.map(|node| 0.5 * random.signed() * U * node))
            .collect();
        let weights = random.eights(eights, |random| random.unit() / 128.0);
        Self { nodes, rests, weights }
    }

    fn laid(&self, start: f64, length: f64, share: f64) -> Laid<'_> {
        let Self { nodes, rests, weights } = self;
        Laid {
            nodes,
            rests,
            weights,
            start,
            length,
            share,
        }
    }
}

/// What a cell is to hold: each sum, and how far from it the one that the loop gives may lie.
#[derive(Clone)]
struct Exact {
    sums: [DoubleDouble; WIDTH],
    bounds: [f64; WIDTH],
    /// The sizes of what each sum takes, added up, and how many values there are.
    sizes: [f64; WIDTH],
    count: f64,
}

impl Exact {
    /// Those of values at a rule's nodes: a v at a place s gives vsᵐ to the m-th sum, which errs by the u by which s may and
    /// by (m + 2)u of it.
    fn of(laid: &Laid<'_>, values: &[Eight], cells: usize) -> Vec<Self> {
        let none = Self {
            sums: [DoubleDouble::default(); WIDTH],
            bounds: [0.0; WIDTH],
            sizes: [0.0; WIDTH],
            count: 0.0,
        };
        let mut exact = vec![none; cells];
        let [nodes, rests, weights] = [laid.nodes, laid.rests, laid.weights].map(<[Eight]>::as_flattened);
        let given = nodes.iter().zip(rests).zip(weights.iter().zip(values.as_flattened()));
        for ((node, rest), (weight, value)) in given {
            let (place, less) = two_product(laid.length, *node);
            let place = DoubleDouble { hi: place, lo: less } + DoubleDouble::from_f64(laid.start);
            let place = place + DoubleDouble::from_f64(laid.length * rest);
            let cell = place.to_f64().floor();
            let s = (place - DoubleDouble::from_f64(cell)).mul_f64(2.0) - DoubleDouble::from_f64(1.0);
            let value = DoubleDouble::from_f64(laid.share).mul_f64(*weight).mul_f64(*value);
            let cell = &mut exact[format!("{cell}").parse::<usize>().expect("a cell")];
            let (mut product, mut before, mut m) = (value, 0.0, 0.0);
            for ((sum, bound), size) in cell.sums.iter_mut().zip(&mut cell.bounds).zip(&mut cell.sizes) {
                *sum = *sum + product;
                let own = product.to_f64().abs();
                *bound += U * ((m + 2.0) * own + m * before);
                *size += own;
                (product, before, m) = (product * s, own, m + 1.0);
            }
            cell.count += 1.0;
        }
        for cell in &mut exact {
            for (bound, size) in cell.bounds.iter_mut().zip(cell.sizes) {
                // A sum rounds with each value and twice more; the bounds themselves are of first order.
                *bound = 1.000_001 * (cell.count + 2.0).mul_add(U * size, *bound);
            }
        }
        exact
    }
}

/// What lies beside the cells that a loop may write to.
const MARK: Cell = Cell([7.0; WIDTH]);

/// The cells that the loop gives, with a marked one on either side that stays as it is.
fn celled(level: Level, laid: &Laid<'_>, values: &[Eight], cells: usize) -> Vec<Cell> {
    let mut all = vec![MARK; cells + 2];
    all[1..=cells].fill(Cell::EMPTY);
    into_cells(level, laid, values, &mut all[1..=cells]);
    assert!(
        all[0] == MARK && all[cells + 1] == MARK,
        "{} writes beside the cells",
        level.name()
    );
    all[1..=cells].to_vec()
}

/// Rules of 8 nodes up to more than go together, over a part of a cell up to all of 64, at every level.
#[test]
fn values_go_into_the_cells_in_which_they_lie() {
    let mut random = Random(0x6365_6c6c);
    for level in Level::available() {
        let (mut worst, mut count) = (0.0, 0);
        for eights in 1..=20 {
            for length in [0.3, 2.9, 15.2, 40.0, 63.5] {
                let rule = Rule::of(eights, &mut random);
                let values = random.eights(eights, Random::signed);
                // A place whose distance from every point of the grid binary64 holds.
                let start = ((64.0 - length) * random.unit() / GRAIN).floor() * GRAIN;
                let laid = rule.laid(start, length, 0.37);
                let cells = celled(level, &laid, &values, 64);
                for (cell, exact) in cells.iter().zip(Exact::of(&laid, &values, 64)) {
                    for (given, (sum, bound)) in cell.0.iter().zip(exact.sums.iter().zip(exact.bounds)) {
                        let error = (DoubleDouble::from_f64(*given) - *sum).to_f64().abs();
                        assert!(
                            error <= bound,
                            "{}, {eights} by 8 over {length}: {error} beyond {bound}",
                            level.name()
                        );
                        if bound > 0.0 && error / bound > worst {
                            worst = error / bound;
                        }
                        count += 1;
                    }
                }
            }
        }
        println!("{}: {count} sums within {worst:.3} of their bounds", level.name());
    }
}

/// A node on a point of the grid goes into the cell before it or into that after it, and whole into one.
#[test]
fn a_node_on_a_point_goes_into_one_of_two_cells() {
    let mut random = Random(0x706f_696e);
    for level in Level::available() {
        for point in 1..8_u8 {
            for start in [0.0, f64::from(point) - 0.75, f64::from(point)] {
                // Eight nodes on the one point, whose values have few bits.
                let values = [random.eights(1, |random| (64.0 * random.signed()).floor())[0]];
                let laid = Laid {
                    nodes: &[[1.0; 8]],
                    rests: &[[0.0; 8]],
                    weights: &[[1.0; 8]],
                    start,
                    length: f64::from(point) - start,
                    share: 1.0,
                };
                let cells = celled(level, &laid, &values, 9);
                let whole: f64 = values[0].iter().sum();
                let point = usize::from(point);
                // At the end of the one cell every power is 1, and at the other's start they go by turns.
                let end = Cell([whole; WIDTH]);
                let begin = Cell(std::array::from_fn(|m| if m % 2 == 0 { whole } else { -whole }));
                let others = |cell: &usize| ![point - 1, point].contains(cell);
                assert!((0..9).filter(others).all(|cell| cells[cell] == Cell::EMPTY));
                assert!(
                    (&cells[point - 1], &cells[point]) == (&end, &Cell::EMPTY)
                        || (&cells[point - 1], &cells[point]) == (&Cell::EMPTY, &begin),
                    "{}: {:?}",
                    level.name(),
                    &cells[point - 1..=point]
                );
            }
        }
    }
}

/// Whatever the numbers are, nothing beside the cells is written to, and what lies beyond the last cell goes into that.
#[test]
fn no_number_leads_beside_the_cells() {
    let numbers = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        1e-310,
        3.0e9,
        -3.0e9,
        1e17,
        1e300,
        -1e300,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    for level in Level::available() {
        for start in numbers {
            for length in numbers {
                let nodes: [Eight; 3] =
                    std::array::from_fn(|n| std::array::from_fn(|i| numbers[(3 * n + 5 * i) % numbers.len()]));
                let laid = Laid {
                    nodes: &nodes,
                    rests: &nodes,
                    weights: &nodes,
                    start,
                    length,
                    share: 1.0,
                };
                for cells in 1..4 {
                    celled(level, &laid, &nodes, cells);
                }
            }
        }
        // One node in the cell 6 of three.
        let laid = Laid {
            nodes: &[[1.0; 8]],
            rests: &[[0.0; 8]],
            weights: &[[1.0; 8]],
            start: 6.5,
            length: 0.0,
            share: 1.0,
        };
        let cells = celled(level, &laid, &[[1.0; 8]], 3);
        let only: [f64; WIDTH] = std::array::from_fn(|m| if m == 0 { 8.0 } else { 0.0 });
        assert_eq!(cells, [Cell::EMPTY, Cell::EMPTY, Cell(only)], "{}", level.name());
    }
}

/// Of slices of several lengths as many nodes are taken as the shortest has; without a cell or a node nothing happens.
#[test]
fn the_shortest_slice_says_how_many_there_are() {
    let mut random = Random(0x7368_6f72);
    let rule = Rule::of(20, &mut random);
    let values = random.eights(20, Random::signed);
    let whole = rule.laid(0.25, 9.0, 1.0);
    for level in Level::available() {
        for count in [0, 1, 15, 16, 17, 20] {
            let exact = Laid {
                nodes: &whole.nodes[..count],
                rests: &whole.rests[..count],
                weights: &whole.weights[..count],
                ..whole
            };
            let expected = celled(level, &exact, &values[..count], 10);
            assert_eq!(expected == vec![Cell::EMPTY; 10], count == 0);
            let shorter = [
                (
                    Laid {
                        nodes: exact.nodes,
                        ..whole
                    },
                    &values[..],
                ),
                (
                    Laid {
                        rests: exact.rests,
                        ..whole
                    },
                    &values[..],
                ),
                (
                    Laid {
                        weights: exact.weights,
                        ..whole
                    },
                    &values[..],
                ),
                (whole, &values[..count]),
            ];
            for (laid, values) in shorter {
                assert_eq!(celled(level, &laid, values, 10), expected, "{}, {count}", level.name());
            }
        }
        into_cells(level, &whole, &values, &mut []);
    }
}

/// A cell is empty where none of its sums is anything, whichever it is.
#[test]
fn a_cell_with_any_sum_is_not_empty() {
    assert!(Cell::EMPTY.is_empty());
    for m in 0..WIDTH {
        for sum in [1e-300, -2.0, f64::INFINITY, f64::NAN] {
            let mut cell = Cell::EMPTY;
            cell.0[m] = sum;
            assert!(!cell.is_empty(), "{m}: {sum}");
        }
    }
}

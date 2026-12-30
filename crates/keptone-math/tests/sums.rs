// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sums of the kernel's taps over the grid (docs/MATH.md §12.9, §16) against the same sums carried with their
//! roundings, for kernels and blocks of several lengths and values that grow and fall by many powers of 2 from one
//! block to the next: each within its bound. And what gives 0: nothing, and what was long ago.

mod common;

use common::SplitMix64;
use keptone_math::kernel::{Kernel, POINTS};
use keptone_math::sums::{LEAST, Sums};
use keptone_math::{MinMax, eft, exp2, room};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// A count as a binary64.
fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a small count"))
}

/// The sum of the products of values, each product and each sum with what its rounding leaves.
fn exact(taps: &[f64], values: impl Iterator<Item = f64>) -> f64 {
    let (mut sum, mut rest) = (0.0, 0.0);
    for (tap, value) in taps.iter().zip(values) {
        let (product, less) = eft::two_product(*tap, value);
        let (next, lost) = eft::two_sum(sum, product);
        (sum, rest) = (next, rest + (less + lost));
    }
    sum + rest
}

/// √Σ v².
fn norm(values: &[f64]) -> f64 {
    values.iter().map(|value| value * value).sum::<f64>().sqrt()
}

/// How far a block's outputs may lie from their exact sums, for a block that ends at a point of the grid:
/// 11u Σ|q||g| over the taps within 64 steps of the middle, at the most for any of the outputs, and
/// (12.1 log₂ K + 5.7P)u Σ‖g‖₂‖q‖₂ over the runs of the others.
fn bound(taps: &[f64], grid: &[f64], (size, end): (usize, usize)) -> f64 {
    let middle = taps.len() / 2;
    let largest = grid[end.saturating_sub(middle + 64 + size)..(end + 64).saturating_sub(middle).max(1)]
        .iter()
        .fold(0.0, |most: f64, value| most.at_least(value.abs()));
    let near: f64 = taps[middle - 64..=middle + 64].iter().map(|tap| tap.abs()).sum();
    let mut far = taps.to_vec();
    far[middle - 64..=middle + 64].fill(0.0);
    let runs = far.chunks(size);
    let factor = 12.1f64.mul_add(f64::from(size.ilog2()), 5.7 * real(runs.len()));
    let norms = runs.enumerate().map(|(run, taps)| {
        let to = end.saturating_sub(run * size);
        norm(taps) * norm(&grid[to.saturating_sub(2 * size)..to])
    });
    factor.mul_add(U * norms.sum::<f64>(), 11.0 * U * near * largest)
}

#[test]
fn each_output_is_the_sum_of_the_taps_times_the_points() {
    let mut random = SplitMix64(0x7375_6d73);
    let (mut worst, mut largest) = (0.0_f64, 0.0_f64);
    for (half, size) in [
        (11.5, 64),
        (19.5, 128),
        (31.9, 64),
        (240.0, 64),
        (240.0, 128),
        (240.0, 1024),
        (480.0, 128),
        (100.0, 4096),
    ] {
        let kernel = Kernel::new(half).expect("a kernel");
        let taps = kernel.taps();
        let mut sums = Sums::new(&kernel, size).expect("the sums");
        assert_eq!(sums.lasts(), taps.len().div_ceil(size) + 1);
        let blocks = 2 * sums.lasts() + 3;
        // Some blocks are of nothing, and some louder than others by up to 2⁴⁰.
        let mut grid: Vec<f64> = Vec::new();
        for _ in 0..blocks {
            let size_of = if random.unit() < 0.2 {
                0.0
            } else {
                exp2((40.0 * random.unit() - 20.0).floor())
            };
            grid.extend((0..size).map(|_| size_of * (2.0 * random.unit() - 1.0)));
        }
        for (block, points) in grid.chunks(size).enumerate() {
            let mut outputs = vec![f64::NAN; size / POINTS];
            sums.give(points, &mut outputs);
            let end = (block + 1) * size;
            let bound = bound(taps, &grid, (size, end));
            for (n, given) in outputs.iter().enumerate() {
                let last = block * size + POINTS * n + POINTS - 1;
                let values = grid[..=last].iter().rev().copied();
                let error = (given - exact(taps, values)).abs();
                assert!(
                    error <= bound,
                    "half length {half}, blocks of {size}, {last}: {error:e} beyond {bound:e}"
                );
                if bound > 0.0 {
                    worst = worst.at_least(error / bound);
                    largest = largest.at_least(error / exact(taps, grid[..=last].iter().rev().map(|v| v.abs())).abs());
                }
            }
        }
    }
    println!("the sums lie within {worst:.3} of their bounds");
    assert!(worst > 1e-3, "{worst}");
}

/// A point counts for no more blocks than is said, of whose last one the taps may end before it; nothing gives 0, and
/// so does what is forgotten.
#[test]
fn what_is_gone_gives_nothing() {
    let kernel = Kernel::new(60.0).expect("a kernel");
    let mut sums = Sums::new(&kernel, 64).expect("the sums");
    let (silence, mut outputs) = ([0.0; 64], [1.0; 16]);
    let give = |sums: &mut Sums, points: &[f64; 64], outputs: &mut [f64; 16]| {
        sums.give(points, outputs);
        outputs.iter().any(|output| *output != 0.0)
    };
    assert!(!give(&mut sums, &silence, &mut outputs));
    let mut one = silence;
    one[63] = 1.0;
    assert!(give(&mut sums, &one, &mut outputs));
    for _ in 2..sums.lasts() {
        assert!(give(&mut sums, &silence, &mut outputs));
    }
    give(&mut sums, &silence, &mut outputs);
    assert!(!give(&mut sums, &silence, &mut outputs));
    assert!(give(&mut sums, &one, &mut outputs));
    sums.clear();
    assert!(!give(&mut sums, &silence, &mut outputs));
    // Points and outputs of other numbers.
    assert!(give(&mut sums, &one, &mut outputs));
    for (points, count) in [(65, 16), (63, 16), (64, 15), (64, 17), (0, 0)] {
        let mut outputs = vec![1.0; count];
        sums.give(&vec![1.0; points], &mut outputs);
        assert!(outputs.iter().all(|output| *output == 0.0), "{points}, {count}");
    }
}

#[test]
fn blocks_are_powers_of_2_and_their_memory_is_had_or_not() {
    let kernel = Kernel::new(240.0).expect("a kernel");
    for points in [0, 1, 32, 65, 96, usize::MAX] {
        assert!(Sums::new(&kernel, points).is_none(), "{points}");
    }
    assert!(Sums::new(&kernel, LEAST).is_some());
    // 7 rows of roots; a transform's room twice, and that of a run of taps after as many zeros; the taps' values and the
    // blocks'; the near taps; the points of 33 blocks and of the 976 + 64 before the last one's; and the products.
    let row = 16 * 8;
    let points = 64 * 33 + (976_u64 + 64).next_multiple_of(64);
    let needed = 7 * row + 2 * 8 * row + 2 * 64 * 8 + 2 * 31 * 8 * row + 129 * 8 + points * 8 + 2 * row;
    let had = |bytes: u64| room::within(Some(bytes), || Sums::new(&kernel, LEAST).is_some());
    assert_eq!((had(needed), had(needed - 1)), (true, false));
}

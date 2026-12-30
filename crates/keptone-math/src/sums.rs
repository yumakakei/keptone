// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sums of a kernel's taps times the values on the grid, a block of outputs at a time (docs/MATH.md §12.9).
//!
//! The taps about an output's instant, which are by far the largest, are taken one by one. All others, whose number grows
//! with the kernel's length, are cut into runs of K, as many as a block has points. A block's points gⱼ and those g′ⱼ of the
//! one before it make the polynomial Σ (gⱼ − ig′ⱼ)zʲ, and a run's taps qⱼ make Σ qⱼzʲ. At a root of zᴷ = i, where z⁻ᴷ is −i, the
//! product of their values is that of a polynomial whose coefficients have in their real parts the sums that the run gives at
//! the block's points. So each run's values at the K roots are multiplied by those of the block that lies as many
//! blocks back, all of these products are added up, and one transform takes their sum back to the outputs.
//!
//! A transform takes a polynomial modulo z²ᵐ − w² to its two rests modulo zᵐ − w and zᵐ + w, a + wb and a − wb of its lower
//! half a and its upper one b, from zᴷ − i down to the roots themselves. Four roots that come out side by side have the
//! same fourth power; and as only every fourth coefficient is an output, the values at them are added up, and the way back
//! is one of a quarter of the points.

use crate::kernel::{Kernel, POINTS};
use crate::panel::Eight;
use crate::room::{copy, empty, filled};
use crate::sin_cos2pi;

/// Eight complex numbers side by side, their real parts and their imaginary ones: points one after another, or what is
/// the same of eight blocks of roots.
type Row = [Eight; 2];

/// Four rows, at whose roots the fourth powers are the same.
type Four = [Row; POINTS];

/// Nothing.
const NONE: Row = [[0.0; 8]; 2];

/// The least points of a block.
pub const LEAST: usize = 64;

/// How many taps on either side of the middle one are taken one by one: within 16 samples of an output's instant, beyond
/// which the kernel is a fiftieth of its largest value at the most.
const NEAR: usize = 64;

/// In how many sums side by side these are added up.
const LANES: usize = 16;

/// For how many blocks the points have room beside those that an output takes, before they move back to its start.
const LAPS: usize = 32;

/// The place of a block of roots among those of a stage, 0 for all of them, in turns: the block holds the roots of
/// zᵐ = e^(2πi·place), m the points that it is left with.
fn place(stage: u32, block: usize) -> f64 {
    let turned = block.reverse_bits().checked_shr(usize::BITS - stage).unwrap_or(0);
    let blocks = f64::from_bits((1023 + u64::from(stage)) << 52);
    (whole(turned) + 0.25) / blocks
}

/// A count far below 2⁵³.
#[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "exact below 2⁵³")]
const fn whole(count: usize) -> f64 {
    count as f64
}

/// e^(2πi·turns), within 0.8u of itself.
fn root(turns: f64) -> [f64; 2] {
    let (sine, cosine) = sin_cos2pi(turns);
    [cosine, sine]
}

/// The w by which each block of a stage is halved.
#[derive(Debug, Clone)]
struct Roots {
    /// Those of the first three stages, 1, 2 and 4 of them, each eight times over.
    first: [Row; 7],
    /// Those of the stages after them, of eight blocks side by side: 1, 2, 4 and so on.
    then: Vec<Row>,
}

impl Roots {
    /// Those for so many rows of roots, a power of 2 from 8 on; none where the memory cannot be had.
    fn new(rows: usize) -> Option<Self> {
        let first = core::array::from_fn(|n| {
            let stage = (n + 1).ilog2();
            let [re, im] = root(0.5 * place(stage, n + 1 - (1 << stage)));
            [[re; 8], [im; 8]]
        });
        let mut then = empty(rows - 1)?;
        for n in 1..rows {
            let stage = n.ilog2();
            then.push(row(|lane| {
                root(0.5 * place(3 + stage, (lane << stage) + n - (1 << stage)))
            }));
        }
        Some(Self { first, then })
    }

    /// The values of a block's polynomial at the roots, from the points of the one before it and its own; a row those of
    /// eight blocks of roots at one place in them.
    fn values(&self, points: &[f64], work: &mut [Row], rows: &mut [Row]) {
        let (before, now) = points.split_at(points.len() / 2);
        let points = now.as_chunks().0.iter().zip(before.as_chunks().0);
        for (row, (now, before)) in work.iter_mut().zip(points) {
            *row = [*now, before.map(|before: f64| -before)];
        }
        for stage in [0..1, 1..3, 3..7] {
            split(work, &self.first[stage]);
        }
        // Eight blocks one after another, to lie side by side.
        let run = rows.len() / 8;
        for (from, rows) in rows.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            for (place, row) in rows.iter_mut().enumerate() {
                *row = core::array::from_fn(|part| core::array::from_fn(|lane| work[lane * run + from][part][place]));
            }
        }
        let mut count = 1;
        while count < rows.len() {
            split(rows, &self.then[count - 1..2 * count - 1]);
            count *= 2;
        }
    }

    /// The real parts of the coefficients of what has these values at the roots, as many times as it has roots.
    fn outputs(&self, rows: &mut [Row], outputs: &mut [f64]) {
        let mut count = rows.len() / 2;
        while count > 0 {
            join(rows, &self.then[count - 1..2 * count - 1]);
            count /= 2;
        }
        for (place, row) in rows.iter().enumerate() {
            for (lane, output) in self.joined(row).into_iter().enumerate() {
                outputs[lane * rows.len() + place] = output;
            }
        }
    }

    /// The first three stages back, of the eight blocks of a row.
    fn joined(&self, row: &Row) -> Eight {
        let mut own: [[f64; 2]; 8] = core::array::from_fn(|lane| [row[0][lane], row[1][lane]]);
        for (half, stage) in [(1, 3..7), (2, 1..3), (4, 0..1)] {
            for (block, w) in own.chunks_exact_mut(2 * half).zip(&self.first[stage]) {
                let (low, high) = block.split_at_mut(half);
                for (low, high) in low.iter_mut().zip(high) {
                    let apart = [low[0] - high[0], low[1] - high[1]];
                    *low = [low[0] + high[0], low[1] + high[1]];
                    *high = [
                        apart[0].mul_add(w[0][0], apart[1] * w[1][0]),
                        apart[1].mul_add(w[0][0], -(apart[0] * w[1][0])),
                    ];
                }
            }
        }
        own.map(|[re, _]| re)
    }
}

/// A row of eight complex numbers.
fn row(of: impl Fn(usize) -> [f64; 2]) -> Row {
    let own: [[f64; 2]; 8] = core::array::from_fn(of);
    core::array::from_fn(|part| own.map(|own| own[part]))
}

/// a + b.
#[inline]
fn plus(a: &Row, b: &Row) -> Row {
    core::array::from_fn(|part| core::array::from_fn(|i| a[part][i] + b[part][i]))
}

/// a − b.
#[inline]
fn less(a: &Row, b: &Row) -> Row {
    core::array::from_fn(|part| core::array::from_fn(|i| a[part][i] - b[part][i]))
}

/// a·w, each part by two steps of which one is fused.
#[inline]
fn times(a: &Row, w: &Row) -> Row {
    [
        core::array::from_fn(|i| a[0][i].mul_add(w[0][i], -(a[1][i] * w[1][i]))),
        core::array::from_fn(|i| a[0][i].mul_add(w[1][i], a[1][i] * w[0][i])),
    ]
}

/// a·w̄.
#[inline]
fn back(a: &Row, w: &Row) -> Row {
    [
        core::array::from_fn(|i| a[0][i].mul_add(w[0][i], a[1][i] * w[1][i])),
        core::array::from_fn(|i| a[1][i].mul_add(w[0][i], -(a[0][i] * w[1][i]))),
    ]
}

/// One stage on: the rows of each block, as many blocks as there are roots, to those of its two halves.
fn split(rows: &mut [Row], roots: &[Row]) {
    let size = rows.len() / roots.len();
    for (block, w) in rows.chunks_exact_mut(size).zip(roots) {
        let (low, high) = block.split_at_mut(size / 2);
        for (low, high) in low.iter_mut().zip(high) {
            let turned = times(high, w);
            (*low, *high) = (plus(low, &turned), less(low, &turned));
        }
    }
}

/// The same stage back, twice as large.
fn join(rows: &mut [Row], roots: &[Row]) {
    let size = rows.len() / roots.len();
    for (block, w) in rows.chunks_exact_mut(size).zip(roots) {
        let (low, high) = block.split_at_mut(size / 2);
        for (low, high) in low.iter_mut().zip(high) {
            (*low, *high) = (plus(low, high), back(&less(low, high), w));
        }
    }
}

/// sum + z·h.
#[inline]
fn add(sum: &mut Row, z: &Row, h: &Row) {
    let [re, im] = *sum;
    *sum = [
        core::array::from_fn(|i| z[1][i].mul_add(-h[1][i], z[0][i].mul_add(h[0][i], re[i]))),
        core::array::from_fn(|i| z[1][i].mul_add(h[0][i], z[0][i].mul_add(h[1][i], im[i]))),
    ];
}

/// The sum of the taps near the middle times the points about it, as many of either. Each side is taken from its end to
/// the middle, so that the small terms are added up first.
fn near(taps: &[f64], points: &[f64]) -> f64 {
    let middle = taps.len() / 2;
    let (mut before, mut after) = ([0.0; LANES], [0.0; LANES]);
    let ((first_taps, last_taps), (first, last)) = (sides(taps), sides(points));
    let outer = first_taps.iter().zip(first);
    for ((first_taps, first), (last_taps, last)) in outer.zip(last_taps.iter().zip(last).rev()) {
        before = core::array::from_fn(|i| first_taps[i].mul_add(first[i], before[i]));
        after = core::array::from_fn(|i| last_taps[i].mul_add(last[i], after[i]));
    }
    for (sum, other) in before.iter_mut().zip(after) {
        *sum += other;
    }
    let mut count = LANES;
    while count > 1 {
        count /= 2;
        let (low, high) = before.split_at_mut(count);
        for (sum, other) in low.iter_mut().zip(high) {
            *sum += *other;
        }
    }
    taps[middle].mul_add(points[middle], before[0])
}

/// The values before the middle one and those after it, in runs of 16.
fn sides(values: &[f64]) -> (&[[f64; LANES]], &[[f64; LANES]]) {
    let (before, from) = values.split_at(values.len() / 2);
    (before.as_chunks().0, from[1..].as_chunks().0)
}

/// The sums of a kernel's taps over the grid.
#[derive(Debug, Clone)]
pub struct Sums {
    /// The taps within [`NEAR`] steps of the middle one, and how many steps that lies from the last.
    near: Vec<f64>,
    reach: usize,
    /// How many points a block has.
    block: usize,
    /// The points that the next block's outputs take beside its own, from `first` on, and room for [`LAPS`] blocks more.
    points: Vec<f64>,
    first: usize,
    /// By what each stage of a transform halves its blocks.
    roots: Roots,
    /// How many runs the taps have.
    runs: usize,
    /// Of each four rows, the values there of the taps' runs but for the near ones, one after another, from the run that
    /// meets the latest points on.
    taps: Vec<Four>,
    /// Of each four rows, those of as many blocks, from the latest on, which lies at `latest`, and round.
    past: Vec<Four>,
    latest: usize,
    /// Room for a transform, and for the products added up, of a quarter of the roots.
    work: Vec<Row>,
    rows: Vec<Row>,
    products: Vec<Row>,
}

impl Sums {
    /// Those of a kernel, by blocks of so many points, a power of 2 and [`LEAST`] at least; none otherwise, and where the
    /// memory cannot be had.
    #[must_use]
    pub fn new(kernel: &Kernel, block: usize) -> Option<Self> {
        if block < LEAST || !block.is_power_of_two() {
            return None;
        }
        let (taps, reach) = (kernel.taps(), kernel.reach());
        let middle = reach.checked_sub(NEAR)?..=reach + NEAR;
        let count = block / 8;
        let roots = Roots::new(count)?;
        let runs = taps.len().div_ceil(block);
        let room = runs.checked_mul(count / POINTS)?;
        let (mut work, mut rows) = (filled(count, NONE)?, filled(count, NONE)?);
        let (mut own, mut spectra) = (filled(2 * block, 0.0)?, filled(room, [NONE; POINTS])?);
        // The coefficients come out times the number of roots.
        let share = 1.0 / whole(block);
        for (run, some) in taps.chunks(block).enumerate() {
            let from = run * block;
            for (place, own) in own[block..].iter_mut().enumerate() {
                let far = !middle.contains(&(from + place));
                *own = some.get(place).filter(|_| far).map_or(0.0, |tap| tap * share);
            }
            roots.values(&own, &mut work, &mut rows);
            for (place_in, value) in rows.iter().enumerate() {
                // The outputs lie at the points 3, 7 and so on of a block, where the polynomial over z³ has them at 0, 4 …
                let turn = row(|lane| root(3.0 * place(block.ilog2(), lane * count + place_in)));
                spectra[place_in / POINTS * runs + run][place_in % POINTS] = back(value, &turn);
            }
        }
        // As far back as the near taps of a block's first output, and as the block before.
        let kept = (reach + NEAR).checked_next_multiple_of(block)?.checked_add(block)?;
        Some(Self {
            near: copy(&taps[middle])?,
            reach,
            block,
            points: filled(block.checked_mul(LAPS)?.checked_add(kept)?, 0.0)?,
            first: 0,
            roots,
            runs,
            taps: spectra,
            past: filled(room, [NONE; POINTS])?,
            latest: 0,
            work,
            rows,
            products: filled(count / POINTS, NONE)?,
        })
    }

    /// Of how many blocks the outputs take a block's points, from its own on.
    #[must_use]
    pub const fn lasts(&self) -> usize {
        self.runs + 1
    }

    /// Forgets every block.
    pub fn clear(&mut self) {
        self.points.fill(0.0);
        self.past.fill([NONE; POINTS]);
        (self.first, self.latest) = (0, 0);
    }

    /// Takes the grid's next block of points, and gives an output for every fourth of them, the sum whose last tap lies
    /// on it: on the block's fourth point for the first output, and on its last one for the last. Points or outputs of
    /// other numbers give 0.
    ///
    /// Each lies within 11u Σ|q||g| of the exact sum over the near taps q, and within (12.1 log₂ K + 5.7P)u Σ‖g‖₂‖q‖₂ of
    /// it over the P runs of the others, ‖q‖₂ the norm of a run's K taps and ‖g‖₂ that of the 2K points that they meet
    /// for one of the block's outputs or another.
    pub fn give(&mut self, points: &[f64], outputs: &mut [f64]) {
        let block = self.block;
        if points.len() != block || outputs.len() * POINTS != block {
            outputs.fill(0.0);
            return;
        }
        let kept = self.points.len() - LAPS * block;
        if self.first == LAPS * block {
            self.points.copy_within(self.first + block.., 0);
            self.first = 0;
        } else {
            self.first += block;
        }
        let end = self.first + kept;
        self.points[end - block..end].copy_from_slice(points);
        self.far(end, outputs);
        for (n, output) in outputs.iter_mut().enumerate() {
            let middle = end - block + POINTS * n + POINTS - 1 - self.reach;
            *output += near(&self.near, &self.points[middle - NEAR..=middle + NEAR]);
        }
    }

    /// What the taps give that are not near, of the block that ends at a point.
    fn far(&mut self, end: usize, outputs: &mut [f64]) {
        let points = &self.points[end - 2 * self.block..end];
        self.roots.values(points, &mut self.work, &mut self.rows);
        self.latest = self.latest.checked_sub(1).unwrap_or(self.runs - 1);
        let own = self.past.chunks_exact_mut(self.runs);
        let own = own.zip(self.taps.chunks_exact(self.runs));
        for ((past, taps), (rows, sum)) in own.zip(self.rows.as_chunks().0.iter().zip(&mut self.products)) {
            past[self.latest] = *rows;
            let (later, sooner) = past.split_at(self.latest);
            let (first, second) = taps.split_at(sooner.len());
            // Two sums side by side, which keep the processor busy.
            let [mut even, mut odd] = [NONE; 2];
            for (z, h) in sooner.iter().zip(first).chain(later.iter().zip(second)) {
                add(&mut even, &z[0], &h[0]);
                add(&mut odd, &z[1], &h[1]);
                add(&mut even, &z[2], &h[2]);
                add(&mut odd, &z[3], &h[3]);
            }
            *sum = plus(&even, &odd);
        }
        self.roots.outputs(&mut self.products, outputs);
    }
}

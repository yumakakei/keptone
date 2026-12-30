// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The output (docs/MATH.md §11.1, §12.9): what the voices give at the nodes of their panels is
//! spread onto a grid of four points a sample, and a sum over the grid is the integral of the
//! voices' sound times the kernel about each of the host's samples.

use keptone_math::kernel::{self, Cell, Kernel, POINTS, Run, WIDTH};
use keptone_math::panel::{COUNT, Eight, Values};
use keptone_math::room::{empty, filled};
use keptone_math::sums::Sums;

use crate::binary64::{count_f64, finite};
use crate::graph::evaluation::panels::Panel;
use crate::time::Quantum;

/// The panels that voices share in a quantum and that are spread but once.
const SHARED: usize = 32;

/// The grid with the kernel over it.
#[derive(Debug, Clone)]
pub(super) struct Grid {
    /// The kernel, and its sums over the points that are whole.
    kernel: Kernel,
    sums: Sums,
    /// How many of the host's samples one of the engine's holds, how many a quantum, and the points that this goes on by.
    division: f64,
    samples: usize,
    step: usize,
    /// The points that a quantum's nodes reach, from the seventh before its start on. No later quantum reaches the
    /// first [`Grid::step`] of them, up to the eighth before its end.
    points: Vec<f64>,
    /// The panels of this quantum so far, with the sum of what the voices give at the nodes of each.
    panels: Vec<(Panel, Values)>,
    /// What the nodes of this quantum's panels give between each two of its points, the last cell
    /// from the quantum's end on.
    cells: Vec<Cell>,
    /// Whether any voice has given anything in this quantum.
    has_some: bool,
    /// The quanta from this one on whose outputs take what the grid holds.
    sounding: usize,
}

impl Grid {
    /// One for a kernel so many of the host's samples long on either side, where one of the engine's holds so many.
    pub(super) fn new(half: f64, division: u64) -> Result<Self, kernel::Refusal> {
        let kernel = Kernel::new(half)?;
        Self::over(kernel, division).ok_or(kernel::Refusal::Memory)
    }

    /// One for a kernel; none where the memory cannot be had.
    fn over(kernel: Kernel, division: u64) -> Option<Self> {
        let samples = Self::samples_of(division)?;
        let step = samples.checked_mul(POINTS)?;
        Some(Self {
            sums: Sums::new(&kernel, step)?,
            points: filled(step.checked_add(WIDTH)?, 0.0)?,
            panels: empty(SHARED)?,
            cells: filled(step.checked_add(1)?, Cell::EMPTY)?,
            kernel,
            division: count_f64(division),
            samples,
            step,
            has_some: false,
            sounding: 0,
        })
    }

    /// The host's samples in a quantum.
    fn samples_of(division: u64) -> Option<usize> {
        usize::try_from(Quantum::LENGTH.checked_mul(division)?).ok()
    }

    /// The same of its own, and as many outputs as each quantum gives.
    pub(super) const fn samples(&self) -> usize {
        self.samples
    }

    /// The output's latency in the host's samples: a quantum is computed once its last sample has come, and
    /// gives as many outputs from there on as it has samples, the last of them the kernel's reach before the last
    /// point that is whole.
    pub(super) fn latency(&self) -> usize {
        self.samples + self.kernel.reach() / POINTS
    }

    /// The same for a kernel of a reach.
    pub(super) fn latency_of(reach: usize, division: u64) -> Option<usize> {
        Self::samples_of(division)?.checked_add(reach / POINTS)
    }

    /// The kernel.
    pub(super) const fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Takes it back to silence.
    pub(super) fn reset(&mut self) {
        self.points.fill(0.0);
        self.sums.clear();
        self.panels.clear();
        self.cells.fill(Cell::EMPTY);
        (self.sounding, self.has_some) = (0, false);
    }

    /// Whether nothing that it holds reaches an output.
    pub(super) const fn is_silent(&self) -> bool {
        self.sounding == 0
    }

    /// Adds what a voice gives at the nodes of a panel.
    pub(super) fn add(&mut self, panel: &Panel, values: &[Eight]) {
        self.has_some = true;
        // Voices share only panels that come of a quantum cut into a few.
        if panel.length < 2.0 {
            self.spread(panel, values);
            return;
        }
        let shared = |(other, _): &&mut (Panel, Values)| {
            let places = |panel: &Panel| [panel.start.to_bits(), panel.length.to_bits()];
            core::ptr::eq(other.rule, panel.rule) && places(other) == places(panel)
        };
        if let Some((_, sums)) = self.panels.iter_mut().find(shared) {
            for (sums, values) in sums.iter_mut().zip(values) {
                *sums = core::array::from_fn(|i| finite(sums[i] + values[i]));
            }
        } else if self.panels.len() < SHARED {
            let mut kept = [[0.0; 8]; COUNT / 8];
            kept[..values.len()].copy_from_slice(values);
            self.panels.push((*panel, kept));
        } else {
            self.spread(panel, values);
        }
    }

    /// Puts a panel's values into the cells between the grid's points, each times its weight and
    /// the panel's length in the host's samples.
    ///
    /// A node lies at start + length·x; the point before it, and its place between that and the
    /// next, from −1 to 1, are taken from the start's own distance to the point, which is exact,
    /// so that the place rounds as a quarter of a sample does and not as the whole quantum.
    fn spread(&mut self, panel: &Panel, values: &[Eight]) {
        // The points' distance and those that lie in a sample, powers of 2.
        let (pitch, per_sample) = (0.25 / self.division, 4.0 * self.division);
        let &Panel { start, length, rule } = panel;
        let share = length * self.division;
        let nodes = rule.nodes.iter().zip(rule.rests);
        // Where a panel is short beside the grid's steps, many of its nodes lie between the same two points.
        let (mut run, mut within) = (Run::EMPTY, None);
        for ((nodes, rests), (weights, values)) in nodes.zip(rule.weights.iter().zip(values)) {
            let cells: Eight = core::array::from_fn(|i| (length.mul_add(nodes[i], start) * per_sample).floor());
            let places = core::array::from_fn(|i| {
                let from = cells[i].mul_add(-pitch, start);
                let after = length.mul_add(rests[i], length.mul_add(nodes[i], from));
                let place = (2.0 * per_sample).mul_add(after, -1.0);
                let place = if place > -1.0 { place } else { -1.0 };
                if place < 1.0 { place } else { 1.0 }
            });
            let shares = core::array::from_fn(|i| share * weights[i] * values[i]);
            let which = indices(&cells);
            let own = (which[0] == which[7]).then_some(which[0]);
            if own != within {
                self.end_run(&mut run, within);
                within = own;
            }
            if own.is_some() {
                run.add(&places, &shares);
            } else {
                Cell::add_to(&mut self.cells, &which, &places, &shares);
            }
        }
        self.end_run(&mut run, within);
    }

    /// Gives a cell what a run of values between its two points has come to, if there is one, and empties that.
    fn end_run(&mut self, run: &mut Run, cell: Option<usize>) {
        if let Some(cell) = cell.and_then(|cell| self.cells.get_mut(cell)) {
            cell.add_run(run);
            *run = Run::EMPTY;
        }
    }

    /// Ends the quantum: gives its outputs and goes on to the next.
    pub(super) fn give(&mut self, outputs: &mut [f64]) {
        if self.has_some {
            self.has_some = false;
            let mut panels = core::mem::take(&mut self.panels);
            for (panel, values) in &panels {
                self.spread(panel, values);
            }
            panels.clear();
            self.panels = panels;
            // Each cell onto the points about it, 8 before and 8 after what lies in it.
            for (from, cell) in self.cells.iter_mut().enumerate() {
                if *cell != Cell::EMPTY {
                    if let Some(points) = self.points[from..].first_chunk_mut() {
                        cell.spread(points);
                    }
                    *cell = Cell::EMPTY;
                }
            }
            // The next quantum's first points, which its nodes reach as well, count no longer than its own last ones.
            self.sounding = self.sums.lasts();
        }
        if self.sounding == 0 {
            outputs.fill(0.0);
            return;
        }
        self.sums.give(&self.points[..self.step], outputs);
        for output in outputs {
            // What is no number comes of sums beyond binary64.
            *output = if output.is_nan() { 0.0 } else { finite(*output) };
        }
        self.sounding -= 1;
        // On to the next quantum, which reaches the last points as well.
        self.points.copy_within(self.step.., 0);
        self.points[WIDTH..].fill(0.0);
    }
}

/// Points of a quantum as indices, whole numbers from 0 on: the lowest bits of the binary64 2⁵² above each.
#[inline]
fn indices(points: &Eight) -> [usize; 8] {
    const WHOLE: f64 = f64::from_bits((1023 + 52) << 52);
    let bits = points.map(|point| (point + WHOLE).to_bits() & ((1 << 52) - 1));
    bits.map(|bits| usize::try_from(bits).unwrap_or(usize::MAX))
}

#[cfg(test)]
mod tests {
    use keptone_math::panel::RULES;

    use super::*;

    /// Values at binary64's end, whose sums it does not hold, give outputs all the same, and none once they are gone.
    #[test]
    fn sums_beyond_binary64_give_numbers() {
        let mut grid = Grid::new(240.0, 2).expect("a grid");
        let rule = &RULES[0];
        let panel = Panel {
            start: 0.0,
            length: 16.0,
            rule,
        };
        let mut outputs = vec![0.0; grid.samples()];
        assert_eq!(outputs.len(), 32);
        for quantum in 0..40 {
            if quantum < 3 {
                let values: Vec<Eight> = (0..rule.nodes.len())
                    .map(|_| core::array::from_fn(|i| if i % 3 == 0 { f64::MIN } else { f64::MAX }))
                    .collect();
                grid.add(&panel, &values);
            }
            grid.give(&mut outputs);
            assert!(
                outputs.iter().all(|output| output.is_finite()),
                "{quantum}: {outputs:?}"
            );
        }
        assert!(grid.is_silent());
        assert!(outputs.iter().all(|output| *output == 0.0), "{outputs:?}");
    }

    /// The outputs go on for just as long as one of them takes anything that the grid holds, whatever the number of the
    /// kernel's taps: where a grid is kept from its rest, the last quantum before that gives something yet, and the next
    /// one nothing but roundings.
    #[test]
    fn a_quantum_sounds_as_long_as_the_kernel_meets_its_points() {
        let panel = Panel {
            start: 0.0,
            length: 16.0,
            rule: &RULES[0],
        };
        let kernels = [46.0, 100.0, 220.5, 228.0, 232.0, 236.0, 240.0, 480.0].map(|half| (half, 1));
        for (half, division) in kernels
            .into_iter()
            .chain([(240.0, 2), (480.0, 2), (960.0, 4), (3840.0, 16)])
        {
            let mut grid = Grid::new(half, division).expect("a grid");
            grid.add(&panel, &vec![[1.0; 8]; panel.rule.nodes.len()]);
            let mut outputs = vec![0.0; grid.samples()];
            grid.give(&mut outputs);
            let rest = grid.sounding;
            grid.sounding += 1;
            let gives: Vec<bool> = (0..=rest)
                .map(|_| {
                    grid.give(&mut outputs);
                    outputs.iter().any(|output| output.abs() > 1e-30)
                })
                .collect();
            assert_eq!(gives[rest - 1..], [true, false], "{half} by {division}");
        }
    }
}

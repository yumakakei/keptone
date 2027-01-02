// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The output (docs/MATH.md §11.1, §12.9): what the voices give at the nodes of their panels is
//! spread onto a grid of four points a sample, and a sum over the grid is the integral of the
//! voices' sound times the kernel about each of the host's samples.

use keptone_kernels::Level;
use keptone_kernels::grid::{Laid, into_cells};
use keptone_math::kernel::{self, Cell, Kernel, POINTS, WIDTH};
use keptone_math::panel::{COUNT, Eight, Values};
use keptone_math::room::{empty, filled};
use keptone_math::sums::Sums;

use crate::binary64::{count_f64, finite};
use crate::graph::evaluation::panels::Panel;
use crate::time::Quantum;

/// The grid's steps in a sample of the host's.
const STEPS: f64 = 4.0;
const _: () = assert!(POINTS == 4);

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
    /// The processor's level of instructions, whose kernels put the nodes into the cells.
    level: Level,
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
            level: keptone_kernels::level(),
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
    /// the panel's length in the host's samples. Binary64 holds every place of a quantum's
    /// ([`Quantum::GRAIN`]) as steps of the grid, of which a sample has a power of 2, and its distance
    /// from each of the grid's points.
    fn spread(&mut self, panel: &Panel, values: &[Eight]) {
        let &Panel { start, length, rule } = panel;
        let share = length * self.division;
        let laid = Laid {
            nodes: rule.nodes,
            rests: rule.rests,
            weights: rule.weights,
            start: start * self.division * STEPS,
            length: share * STEPS,
            share,
        };
        into_cells(self.level, &laid, values, &mut self.cells);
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
                        kernel::onto_points(cell, points);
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

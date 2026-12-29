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

use keptone_math::MinMax;
use keptone_math::kernel::{self, Cell, Kernel, POINTS, WIDTH};
use keptone_math::panel::{self, COUNT, Values};
use keptone_math::room::{empty, filled};

use crate::binary64::finite;
use crate::time::Quantum;

/// The host's samples of a quantum.
pub(super) const SAMPLES: usize = 16;

/// The points that a quantum goes on by.
const STEP: usize = SAMPLES * POINTS;

/// The points before a quantum's start that its nodes reach.
const BEFORE: usize = WIDTH / 2 - 1;

/// The panels that voices share in a quantum and that are spread but once.
const SHARED: usize = 32;

/// How often the grid moves back to the start of its room.
const LAPS: usize = 32;

/// The grid with the kernel over it.
#[derive(Debug, Clone)]
pub(super) struct Grid {
    /// The kernel.
    kernel: Kernel,
    /// The points, in a room for [`LAPS`] quanta more than an output takes.
    points: Vec<f64>,
    /// Where in the room the earliest point is that an output of this quantum takes.
    first: usize,
    /// The panels of this quantum so far, each its start and its length and the count of its nodes,
    /// with the sum of what the voices give at them.
    panels: Vec<((f64, f64), usize, Values)>,
    /// What the nodes of this quantum's panels give between each two of its points, the last cell
    /// from the quantum's end on.
    cells: Vec<Cell>,
    /// The quanta from this one on whose outputs take what the grid holds.
    sounding: usize,
}

impl Grid {
    /// One for a kernel so many samples long on either side.
    pub(super) fn new(half: f64) -> Result<Self, kernel::Refusal> {
        let kernel = Kernel::new(half)?;
        let taken = Self::taken(&kernel);
        let room = STEP
            .checked_mul(LAPS)
            .and_then(|laps| laps.checked_add(taken))
            .ok_or(kernel::Refusal::Memory)?;
        Ok(Self {
            points: filled(room, 0.0).ok_or(kernel::Refusal::Memory)?,
            panels: empty(SHARED).ok_or(kernel::Refusal::Memory)?,
            cells: filled(STEP + 1, Cell::EMPTY).ok_or(kernel::Refusal::Memory)?,
            kernel,
            first: 0,
            sounding: 0,
        })
    }

    /// The points that a quantum's outputs and its nodes take together: from the first tap of the
    /// earliest output, whose last tap is 60 points before the latest one's, to the last weight of
    /// a node at the quantum's end.
    fn taken(kernel: &Kernel) -> usize {
        2 * kernel.reach() + 1 + (STEP - POINTS) + WIDTH + BEFORE
    }

    /// Where a quantum's start lies among the points that it takes: the latest output's last tap
    /// is the last point that no later quantum reaches, [`BEFORE`] + 1 before the quantum's end.
    fn start(&self) -> usize {
        2 * self.kernel.reach() + (STEP - POINTS) + BEFORE + 1 - STEP
    }

    /// The output's latency in samples: a quantum is computed once its last sample has come, and
    /// gives the 16 outputs from there on, the last of them the kernel's reach before the last
    /// point that is whole.
    pub(super) fn latency(&self) -> usize {
        Self::latency_of(self.kernel.reach())
    }

    /// The same for a kernel of a reach.
    pub(super) const fn latency_of(reach: usize) -> usize {
        SAMPLES + reach / POINTS
    }

    /// The kernel.
    pub(super) const fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Takes it back to silence.
    pub(super) fn reset(&mut self) {
        self.points.fill(0.0);
        self.panels.clear();
        self.cells.fill(Cell::EMPTY);
        (self.first, self.sounding) = (0, 0);
    }

    /// Whether nothing that it holds reaches an output.
    pub(super) const fn is_silent(&self) -> bool {
        self.sounding == 0
    }

    /// Adds what a voice gives at the nodes of a panel, its start in the quantum and its length, as
    /// many as its rule has.
    pub(super) fn add(&mut self, panel: (f64, f64), values: &[f64]) {
        let same = |of: (f64, f64)| of.0.to_bits() == panel.0.to_bits() && of.1.to_bits() == panel.1.to_bits();
        let shared = |(of, count, _): &&mut (_, usize, _)| *count == values.len() && same(*of);
        if let Some((.., sums)) = self.panels.iter_mut().find(shared) {
            for (sum, value) in sums.iter_mut().zip(values) {
                *sum = finite(*sum + *value);
            }
        } else if self.panels.len() < SHARED {
            let mut kept = [0.0; COUNT];
            for (kept, value) in kept.iter_mut().zip(values) {
                *kept = *value;
            }
            self.panels.push((panel, values.len(), kept));
        } else {
            self.spread(panel, values);
        }
    }

    /// Puts a panel's values into the cells between the grid's points, each times its weight and
    /// the panel's length.
    ///
    /// A node lies at start + length·x; the point before it, and its place between that and the
    /// next, from −1 to 1, are taken from the start's own distance to the point, which is exact,
    /// so that the place rounds as a quarter of a sample does and not as the whole quantum.
    fn spread(&mut self, (start, length): (f64, f64), values: &[f64]) {
        const PITCH: f64 = 0.25;
        let [nodes, rests, weights] = panel::parts(values.len());
        let (mut cells, mut places) = ([0.0; COUNT], [0.0; COUNT]);
        for ((cell, place), (node, rest)) in cells.iter_mut().zip(&mut places).zip(nodes.iter().zip(rests)) {
            *cell = (length.mul_add(*node, start) / PITCH).floor();
            let from = cell.mul_add(-PITCH, start);
            let after = length.mul_add(*rest, length.mul_add(*node, from));
            *place = (2.0 / PITCH).mul_add(after, -1.0).at_least(-1.0).at_most(1.0);
        }
        for ((cell, place), (weight, value)) in cells.iter().zip(places).zip(weights.iter().zip(values)) {
            if let Some(cell) = self.cells.get_mut(index_of(*cell)) {
                cell.add(place, finite(length * weight * value));
            }
        }
    }

    /// Ends the quantum: gives its outputs and goes on to the next.
    pub(super) fn give(&mut self, outputs: &mut [f64; SAMPLES]) {
        if !self.panels.is_empty() {
            let mut panels = core::mem::take(&mut self.panels);
            for (panel, count, values) in &panels {
                self.spread(*panel, &values[..*count]);
            }
            panels.clear();
            self.panels = panels;
            // Each cell onto the points about it, 8 before and 8 after what lies in it.
            let origin = self.first + self.start() - BEFORE;
            let about = (origin..).zip(&mut self.cells);
            for (from, cell) in about.filter(|(_, cell)| **cell != Cell::EMPTY) {
                if let Some(points) = self.points[from..].first_chunk_mut() {
                    cell.spread(points);
                }
                *cell = Cell::EMPTY;
            }
            // What this quantum's nodes reach goes through every output's taps.
            self.sounding = Self::taken(&self.kernel).div_ceil(STEP) + 1;
        }
        if self.sounding == 0 {
            outputs.fill(0.0);
            return;
        }
        let taps = 2 * self.kernel.reach() + 1;
        for (n, output) in outputs.iter_mut().enumerate() {
            let from = self.first + n * POINTS;
            *output = finite(self.kernel.output(&self.points[from..from + taps]));
        }
        self.sounding -= 1;
        // On to the next quantum, the room's start once its end has come.
        self.first += STEP;
        let taken = Self::taken(&self.kernel);
        if self.sounding == 0 {
            self.points.fill(0.0);
            self.first = 0;
        } else if self.first + taken > self.points.len() {
            self.points.copy_within(self.first.., 0);
            let kept = self.points.len() - self.first;
            self.points[kept..].fill(0.0);
            self.first = 0;
        }
    }
}

/// A point of a quantum as an index, from 0 to 64.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 from 0 to 64 converts exactly"
)]
fn index_of(point: f64) -> usize {
    point.clamp(0.0, Quantum::END * 4.0) as usize
}

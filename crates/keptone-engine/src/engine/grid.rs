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

use crate::binary64::finite;
use crate::graph::evaluation::panels::Panel;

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
            has_some: false,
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
        (self.first, self.sounding, self.has_some) = (0, 0, false);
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
    /// the panel's length.
    ///
    /// A node lies at start + length·x; the point before it, and its place between that and the
    /// next, from −1 to 1, are taken from the start's own distance to the point, which is exact,
    /// so that the place rounds as a quarter of a sample does and not as the whole quantum.
    fn spread(&mut self, panel: &Panel, values: &[Eight]) {
        const PITCH: f64 = 0.25;
        let &Panel { start, length, rule } = panel;
        let nodes = rule.nodes.iter().zip(rule.rests);
        // Where a panel is short beside the grid's steps, many of its nodes lie between the same two points.
        let (mut run, mut within) = (Run::EMPTY, None);
        for ((nodes, rests), (weights, values)) in nodes.zip(rule.weights.iter().zip(values)) {
            let cells: Eight = core::array::from_fn(|i| (length.mul_add(nodes[i], start) / PITCH).floor());
            let places = core::array::from_fn(|i| {
                let from = cells[i].mul_add(-PITCH, start);
                let after = length.mul_add(rests[i], length.mul_add(nodes[i], from));
                let place = (2.0 / PITCH).mul_add(after, -1.0);
                let place = if place > -1.0 { place } else { -1.0 };
                if place < 1.0 { place } else { 1.0 }
            });
            let shares = core::array::from_fn(|i| length * weights[i] * values[i]);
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
    pub(super) fn give(&mut self, outputs: &mut [f64; SAMPLES]) {
        if self.has_some {
            self.has_some = false;
            let mut panels = core::mem::take(&mut self.panels);
            for (panel, values) in &panels {
                self.spread(panel, values);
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

/// Points of a quantum as indices, whole numbers from 0 to 64: the lowest bits of the binary64 2⁵² above
/// each.
#[inline]
fn indices(points: &Eight) -> [usize; 8] {
    const WHOLE: f64 = f64::from_bits((1023 + 52) << 52);
    let bits = points.map(|point| (point + WHOLE).to_bits() & 0x7f);
    bits.map(|bits| usize::try_from(bits).unwrap_or(usize::MAX))
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What moves the controllers of a voice in the tests (docs/MATH.md §7.1): the ways of its
//! part's positions, of its note's own, of the bend and of the per-note pitch, under function
//! data that assigns the controllers to all that they can be, and beside them the way of its
//! note's volume (§14), with events that give each another value.

use keptone_engine::compile::{CompiledController, CompiledFunction};
use keptone_engine::control;
use keptone_engine::positions::{Depths, Hands, Pace, Way, Ways};
use keptone_engine::time::Instant;

use super::Random;

/// The ways, and the function data by which they act.
#[derive(Debug, Clone)]
pub struct Hand {
    /// The function data.
    pub function: CompiledFunction,
    /// The part's positions.
    pub part: [Way; 4],
    /// The note's own.
    pub own: [Way; 4],
    /// The bend's position.
    pub bend: Way,
    /// The per-note pitch, in keys, within ±3.
    pub per_note: Way,
    /// The note's volume, 1.3 at most.
    pub volume: Way,
    /// The length of a way in samples.
    pub length: f64,
}

/// A line over so many samples.
const fn over(samples: f64) -> Pace {
    Pace { samples, hosted: false }
}

impl Hand {
    /// Ways drawn from sample 0 on, so many samples long, of four controllers of these ranges,
    /// assigned to the pitch, to the pitch and the amplitude, to the amplitude, and to the EG
    /// bias, and of a bend whose RANGE and STEP are drawn.
    pub fn drawn(random: &mut Random, ranges: [f64; 4], length: f64) -> Self {
        let assigned = [
            (true, false, false),
            (true, true, false),
            (false, true, false),
            (false, false, true),
        ];
        let function = CompiledFunction {
            mono: false,
            bend_range: [2.0, 12.0][random.index(2)],
            bend_step: [0.0, 0.0, 1.0, 2.5][random.index(4)],
            follow: false,
            glissando: false,
            portamento_time: 0.0,
            portamento_speed: None,
            controllers: core::array::from_fn(|j| {
                let (pitch, amplitude, eg_bias) = assigned[j];
                CompiledController {
                    range: ranges[j],
                    pitch,
                    amplitude,
                    eg_bias,
                }
            }),
        };
        let mut way = |low: f64, high: f64| {
            let mut way = Way::still(Self::value(random, low, high));
            way.turn(Instant::at(0), Self::value(random, low, high), over(length));
            way
        };
        Self {
            function,
            part: core::array::from_fn(|_| way(0.0, 1.0)),
            own: [Way::still(0.0); 4],
            bend: way(-1.0, 1.0),
            per_note: way(-3.0, 3.0),
            volume: way(0.0, 1.3),
            length,
        }
    }

    /// Ways that all rest, so that nothing moves, the volume's at 1.
    pub fn still(function: CompiledFunction) -> Self {
        Self {
            function,
            part: [Way::still(0.0); 4],
            own: [Way::still(0.0); 4],
            bend: Way::still(0.0),
            per_note: Way::still(0.0),
            volume: Way::still(1.0),
            length: 0.0,
        }
    }

    /// A value of a range: one of its ends, 0, or one drawn.
    fn value(random: &mut Random, low: f64, high: f64) -> f64 {
        match random.index(6) {
            0 => low,
            1 => high,
            2 => 0.0,
            _ => low + (high - low) * random.unit(),
        }
    }

    /// An event at a sample that gives one of them another value.
    pub fn touch(&mut self, random: &mut Random, at: Instant) {
        let pace = over(self.length);
        match random.index(11) {
            j @ 0..=3 => self.part[j].turn(at, Self::value(random, 0.0, 1.0), pace),
            j @ 4..=7 => self.own[j - 4].turn(at, Self::value(random, 0.0, 1.0), pace),
            8 => self.bend.turn(at, Self::value(random, -1.0, 1.0), pace),
            9 => self.volume.turn(at, Self::value(random, 0.0, 1.3), pace),
            _ => self.per_note.turn(at, Self::value(random, -3.0, 3.0), pace),
        }
    }

    /// The ways.
    pub fn ways(&self) -> Ways<'_> {
        Ways {
            part: &self.part,
            own: &self.own,
            bend: &self.bend,
            per_note: &self.per_note,
            moving: self.length > 0.0,
        }
    }

    /// What moves the controllers.
    pub fn hands(&self) -> Hands<'_> {
        Hands {
            function: &self.function,
            ways: self.ways(),
        }
    }

    /// What the positions give where they go.
    pub fn depths(&self) -> Depths {
        let [part, own] = [&self.part, &self.own].map(|ways| ways.map(|way| way.target()));
        Depths::new(&self.function, &part, &own)
    }

    /// The bend in keys where it goes.
    pub fn bend_keys(&self) -> f64 {
        let CompiledFunction {
            bend_range, bend_step, ..
        } = self.function;
        control::bend(self.bend.target(), bend_range, bend_step)
    }
}

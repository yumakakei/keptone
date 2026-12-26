// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The controllers' positions on their way (docs/MATH.md §7.1): an event that gives
//! a position a new value moves it there in a straight line from where it is, over
//! `control.glide_s` from the event's instant, a [`Way`].
//!
//! What a voice takes of the positions of its part and of its note ([`Hands`]) follows
//! them: the depths of the controllers assigned to the pitch and to the amplitude and
//! the EG bias, [`Depths`], and the keys that the bend and the per-note pitch add to the
//! note. [`Hands::at`] takes each at an instant, by the laws of `crate::control`;
//! tests/positions.rs holds them against exact values
//! (`scripts/positions_references.py`). Over a stretch of time a voice takes the same laws
//! along the ways themselves (docs/MATH.md §11.3).

use keptone_math::MinMax;

use crate::binary64::finite;
use crate::compile::{CompiledController, CompiledFunction};
use crate::configuration::Configuration;
use crate::control::{self, Limited, Source};
use crate::time::Instant;

/// The length in samples of the way that an event gives a position (MATH §7.1),
/// `control.glide_s` at the engine's rate.
pub(crate) fn movement(configuration: &Configuration) -> f64 {
    finite(configuration.control_glide_s * configuration.sample_rate)
}

/// The way of a position, or of another number that a player moves, from where it was at an
/// event's instant to the value that the event gave it: a straight line over so many samples,
/// `control.glide_s` at the engine's rate, and that value from then on (MATH §7.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Way {
    /// The event's instant.
    start: Instant,
    /// Where it was there.
    from: f64,
    /// Where it goes.
    to: f64,
}

impl Way {
    /// One that rests at a value.
    #[must_use]
    pub const fn still(value: f64) -> Self {
        Self {
            start: Instant::at(0),
            from: value,
            to: value,
        }
    }

    /// Where it goes, or rests.
    #[must_use]
    pub const fn target(&self) -> f64 {
        self.to
    }

    /// Whether it rests from the first, a way of no length or between a value and itself.
    fn rests(&self, length: f64) -> bool {
        length <= 0.0 || self.from.to_bits() == self.to.to_bits()
    }

    /// Where it is at an instant, for a length in samples: x₀ + (x₁ − x₀)·Δ/G, Δ the samples
    /// since the event, and x₁ from Δ = G on.
    ///
    /// Δ is exact at a sample's instant below 2⁵³ samples and else within u(|Δ| + 1/2); the
    /// quotient, the difference and the fused step round within u of themselves each: within
    /// u(3|x₁ − x₀| + |x|) of its exact value, and |x₁ − x₀|u/(2G) more within a sample.
    #[must_use]
    pub fn at(&self, at: Instant, length: f64) -> f64 {
        if self.rests(length) {
            return self.to;
        }
        let gone = at.samples_since(self.start).at_least(0.0);
        if gone >= length {
            return self.to;
        }
        finite((gone / length).mul_add(finite(self.to - self.from), self.from))
    }

    /// An event at an instant that gives it another value, toward which it goes from where it
    /// is there. One that gives it the value toward which it goes already leaves it on its way.
    pub fn turn(&mut self, at: Instant, to: f64, length: f64) {
        if self.to.to_bits() == to.to_bits() {
            return;
        }
        *self = Self {
            start: at,
            from: self.at(at, length),
            to,
        };
    }

    /// The instant at which it comes to rest, none where it rests from the first, or where the
    /// instant lies beyond what a u64 counts.
    #[must_use]
    pub fn end(&self, length: f64) -> Option<Instant> {
        if self.rests(length) {
            return None;
        }
        self.start.after(length)
    }

    /// Its value at an instant and its slope a sample from there on, on the side of its end on
    /// which a place so many samples later lies.
    #[must_use]
    pub fn course(&self, from: Instant, length: f64, middle: f64) -> (f64, f64) {
        match self.end(length) {
            Some(end) if middle < end.samples_since(from) => {
                (self.at(from, length), finite(finite(self.to - self.from) / length))
            }
            _ => (self.to, 0.0),
        }
    }
}

/// What the positions of the controllers give a voice (MATH §7.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Depths {
    /// The depth of the controllers assigned to the pitch.
    pub pitch: Limited,
    /// The depth of those assigned to the amplitude.
    pub amplitude: Limited,
    /// The EG bias of those assigned to it.
    pub bias: Limited,
}

impl Depths {
    /// No depth and no bias.
    pub const NONE: Self = {
        let none = Limited {
            value: 0.0,
            on_scale: 0.0,
        };
        Self {
            pitch: none,
            amplitude: none,
            bias: none,
        }
    };

    /// Those of the function data's ranges and assignments at the sums of a part's
    /// positions and a note's own, each at most 1.
    #[must_use]
    pub fn new(function: &CompiledFunction, part: &[f64; 4], own: &[f64; 4]) -> Self {
        let assigned = |pick: fn(&CompiledController) -> bool| {
            let mut sources = [Source {
                position: 0.0,
                range: 0.0,
            }; 4];
            let mut count = 0;
            for ((controller, &part), &own) in function.controllers.iter().zip(part).zip(own) {
                if pick(controller)
                    && let Some(source) = sources.get_mut(count)
                {
                    *source = Source {
                        position: finite(part + own).at_most(1.0),
                        range: controller.range,
                    };
                    count += 1;
                }
            }
            (sources, count)
        };
        let (pitch, pitches) = assigned(|controller| controller.pitch);
        let (amplitude, amplitudes) = assigned(|controller| controller.amplitude);
        let (bias, biases) = assigned(|controller| controller.eg_bias);
        Self {
            pitch: control::controllers(&pitch[..pitches]),
            amplitude: control::controllers(&amplitude[..amplitudes]),
            bias: control::bias(&bias[..biases]),
        }
    }
}

/// The ways of what moves the controllers of a voice: of its part's positions and of its
/// note's own, of its part's bend and of its note's per-note pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ways<'a> {
    /// The part's positions, in the function data's order.
    pub part: &'a [Way; 4],
    /// The note's own.
    pub own: &'a [Way; 4],
    /// The bend's position, from −1 to 1.
    pub bend: &'a Way,
    /// The per-note pitch, in keys.
    pub per_note: &'a Way,
    /// Whether one of them may not have come to rest.
    pub moving: bool,
}

/// The last of the instants after one given at which some positions come to rest, of those by
/// which the function data's controllers do something, and of another way that does; none
/// where none of these moves then.
pub(crate) fn resting(
    function: &CompiledFunction,
    (positions, other): (&[Way; 4], Option<&Way>),
    length: f64,
    at: Instant,
) -> Option<Instant> {
    let acts = |controller: &CompiledController| {
        controller.range != 0.0 && (controller.pitch || controller.amplitude || controller.eg_bias)
    };
    let positions = positions.iter().zip(&function.controllers);
    positions
        .filter(|(_, controller)| acts(controller))
        .map(|(way, _)| way)
        .chain(other)
        .filter_map(|way| way.end(length).filter(|&end| end > at))
        .reduce(|last, end| if end > last { end } else { last })
}

/// A position at rest at 0.
static REST: Way = Way::still(0.0);
static RESTS: [Way; 4] = [Way::still(0.0); 4];

impl Ways<'_> {
    /// None that moves, whatever the values at which they rest.
    pub const STILL: Ways<'static> = Ways {
        part: &RESTS,
        own: &RESTS,
        bend: &REST,
        per_note: &REST,
        moving: false,
    };
}

/// What moves the controllers of a voice ([`Ways`]), with the function data by which they act
/// and the length of a way.
#[derive(Debug, Clone, Copy)]
pub struct Hands<'a> {
    /// The function data.
    pub function: &'a CompiledFunction,
    /// The ways.
    pub ways: Ways<'a>,
    /// The length of a way in samples, `control.glide_s` at the engine's rate.
    pub length: f64,
}

impl Hands<'_> {
    /// What the positions give at an instant (MATH §7.1), and the keys that the bend and the
    /// per-note pitch add to the note there (§2.4): each law at the ways' own values ([`Way::at`]).
    #[must_use]
    pub fn at(&self, at: Instant) -> (Depths, f64) {
        let Ways {
            part,
            own,
            bend,
            per_note,
            ..
        } = self.ways;
        let there = |ways: &[Way; 4]| ways.map(|way| way.at(at, self.length));
        let depths = Depths::new(self.function, &there(part), &there(own));
        let CompiledFunction {
            bend_range, bend_step, ..
        } = *self.function;
        let bent = control::bend(bend.at(at, self.length), bend_range, bend_step);
        (depths, finite(bent + per_note.at(at, self.length)))
    }
}

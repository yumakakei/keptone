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

/// How a number goes to a new value (MATH §0.8).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// The samples that it takes, in a straight line; in none it is there at once.
    pub samples: f64,
    /// Whether the line is a host's, which every note follows: one that starts on the way joins it
    /// where it is, and has the new value from its start of any other.
    pub hosted: bool,
}

impl Pace {
    /// There at once.
    pub const AT_ONCE: Self = Self {
        samples: 0.0,
        hosted: false,
    };

    /// That of a new value that comes at once, in a line over `control.glide_s` (MATH §7.1).
    #[must_use]
    pub fn own(configuration: &Configuration) -> Self {
        Self::over(configuration.control_glide_s, configuration)
    }

    /// The same over so many seconds.
    #[must_use]
    pub fn over(seconds: f64, configuration: &Configuration) -> Self {
        Self {
            samples: finite(seconds * configuration.sample_rate),
            hosted: false,
        }
    }

    /// That of a line which a host draws over so many samples.
    #[must_use]
    pub const fn hosted(samples: f64) -> Self {
        Self {
            // A number of samples that is none has its line there at once.
            samples: if samples > 0.0 { samples } else { 0.0 },
            hosted: true,
        }
    }
}

/// The way of a position, or of another number that a player or a host moves, from where it was at
/// an event's instant to the value that the event gave it: a straight line over so many samples,
/// `control.glide_s` at the engine's rate or as many as the host says (MATH §0.8), and that value
/// from then on (§7.1).
///
/// A line of a host's goes on from where the host had the number, whether it is there yet or not:
/// what is left of a way to that goes on beside the line, so that the number comes to the host's curve
/// when it would have come to rest, however the host cuts the curve into lines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Way {
    /// The event's instant.
    start: Instant,
    /// Where its line begins: where it was there, but for what is left.
    from: f64,
    /// Where it goes.
    to: f64,
    /// How it goes there.
    pace: Pace,
    /// What is left there of the way before.
    left: Left,
}

/// How far a number is from a host's curve where a line of it begins, and the samples after which
/// that is gone, in a straight line.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Left {
    apart: f64,
    samples: f64,
}

impl Left {
    /// Nothing.
    const NONE: Self = Self {
        apart: 0.0,
        samples: 0.0,
    };

    /// What there still is after so many samples.
    fn after(self, gone: f64) -> f64 {
        if gone < self.samples {
            finite((gone / self.samples).mul_add(-self.apart, self.apart))
        } else {
            0.0
        }
    }
}

impl Way {
    /// One that rests at a value.
    #[must_use]
    pub const fn still(value: f64) -> Self {
        Self {
            start: Instant::at(0),
            from: value,
            to: value,
            pace: Pace::AT_ONCE,
            left: Left::NONE,
        }
    }

    /// Where it goes, or rests.
    #[must_use]
    pub const fn target(&self) -> f64 {
        self.to
    }

    /// How many samples its line takes: none for one of no length or between a value and itself.
    fn length(&self) -> f64 {
        if self.from.to_bits() == self.to.to_bits() {
            0.0
        } else {
            self.pace.samples
        }
    }

    /// Where its line is after so many samples.
    fn line(&self, gone: f64) -> f64 {
        let length = self.length();
        if gone < length {
            finite((gone / length).mul_add(finite(self.to - self.from), self.from))
        } else {
            self.to
        }
    }

    /// Where it is at an instant: x₀ + (x₁ − x₀)·Δ/G, Δ the samples since the event and G its
    /// length, and x₁ from Δ = G on; and with what is left of the way before, d(1 − Δ/L) of the d
    /// that there was at the event, for the L samples after which that is gone.
    ///
    /// Δ is exact at a sample's instant below 2⁵³ samples and else within u(|Δ| + 1/2); the
    /// quotient, the difference and the fused step round within u of themselves each: within
    /// u(3|x₁ − x₀| + |x|) of its exact value, and |x₁ − x₀|u/(2G) more within a sample; and
    /// where something is left within u(3|d| + |x|) and |d|u/(2L) more.
    #[must_use]
    pub fn at(&self, at: Instant) -> f64 {
        let gone = at.samples_since(self.start).at_least(0.0);
        let line = self.line(gone);
        if gone < self.left.samples {
            finite(line + self.left.after(gone))
        } else {
            line
        }
    }

    /// An event at an instant that gives it another value, toward which it goes from where it
    /// is there; or along a host's line, which begins where the host had it there. One that gives it
    /// the value toward which it goes already leaves it on its way.
    pub fn turn(&mut self, at: Instant, to: f64, pace: Pace) {
        if self.to.to_bits() == to.to_bits() {
            return;
        }
        let there = self.at(at);
        let (from, left) = if pace.hosted {
            let gone = at.samples_since(self.start).at_least(0.0);
            // On a line of the host's, or where it has been since its last value came.
            let (from, over) = if self.pace.hosted {
                (self.line(gone), self.left.samples)
            } else {
                (self.to, self.length())
            };
            let left = if gone < over {
                Left {
                    apart: finite(there - from),
                    samples: over - gone,
                }
            } else {
                Left::NONE
            };
            (from, left)
        } else {
            (there, Left::NONE)
        };
        *self = Self {
            start: at,
            from,
            to,
            pace,
            left,
        };
    }

    /// The instants at which its line and what is left of the way before end, each none where there is
    /// none, or where the instant lies beyond what a u64 counts.
    #[must_use]
    pub fn ends(&self) -> [Option<Instant>; 2] {
        [self.length(), self.left.samples].map(|samples| if samples > 0.0 { self.start.after(samples) } else { None })
    }

    /// The instant at which it comes to rest, the later of these, none where it rests from the first.
    #[must_use]
    pub fn end(&self) -> Option<Instant> {
        match self.ends() {
            [Some(line), Some(left)] if left > line => Some(left),
            [None, left] => left,
            [line, _] => line,
        }
    }

    /// The first of these after an instant.
    #[must_use]
    pub fn corner(&self, after: Instant) -> Option<Instant> {
        let later = self.ends().into_iter().flatten().filter(|&end| end > after);
        later.reduce(|first, end| if end < first { end } else { first })
    }

    /// Whether it has yet to come to rest at an instant.
    #[must_use]
    pub fn moves(&self, at: Instant) -> bool {
        at.samples_since(self.start) < self.length().at_least(self.left.samples)
    }

    /// Whether it moves from an instant on, on the side of its end on which a place so many samples
    /// later lies.
    #[must_use]
    pub fn goes(&self, from: Instant, middle: f64) -> bool {
        self.end().is_some_and(|end| middle < end.samples_since(from))
    }

    /// Its value at an instant and its slope a sample from there on, each of its two parts on the
    /// side of its end on which a place so many samples later lies.
    #[must_use]
    pub fn course(&self, from: Instant, middle: f64) -> (f64, f64) {
        let gone = from.samples_since(self.start).at_least(0.0);
        let [line, left] = self
            .ends()
            .map(|end| end.is_some_and(|end| middle < end.samples_since(from)));
        let (mut value, mut slope) = (self.to, 0.0);
        if line {
            value = self.line(gone);
            slope = finite(finite(self.to - self.from) / self.pace.samples);
        }
        if left {
            value = finite(value + self.left.after(gone));
            slope = finite(slope - finite(self.left.apart / self.left.samples));
        }
        (value, slope)
    }

    /// By how much its two parts move from one instant to another, both together.
    #[must_use]
    pub fn moved(&self, from: Instant, to: Instant) -> f64 {
        let [before, after] = [from, to].map(|at| {
            let gone = at.samples_since(self.start).at_least(0.0);
            [self.line(gone), self.left.after(gone)]
        });
        finite((after[0] - before[0]).abs() + (after[1] - before[1]).abs())
    }

    /// What a note that starts takes of it: a host's line where it is, and of another the value to
    /// which it goes; nothing of what is left of a way before that.
    #[must_use]
    pub const fn joined(&self) -> Self {
        if self.pace.hosted {
            Self {
                left: Left::NONE,
                ..*self
            }
        } else {
            Self::still(self.to)
        }
    }

    /// It with another value at its end, moved by as much all along.
    #[must_use]
    pub fn ending(&self, to: f64) -> Self {
        Self {
            from: finite(self.from + finite(to - self.to)),
            to,
            ..*self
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
        .filter_map(|way| way.end().filter(|&end| end > at))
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

/// What moves the controllers of a voice ([`Ways`]), with the function data by which they act.
#[derive(Debug, Clone, Copy)]
pub struct Hands<'a> {
    /// The function data.
    pub function: &'a CompiledFunction,
    /// The ways.
    pub ways: Ways<'a>,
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
        let there = |ways: &[Way; 4]| ways.map(|way| way.at(at));
        let depths = Depths::new(self.function, &there(part), &there(own));
        let CompiledFunction {
            bend_range, bend_step, ..
        } = *self.function;
        let bent = control::bend(bend.at(at), bend_range, bend_step);
        (depths, finite(bent + per_note.at(at)))
    }
}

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
//! the EG bias, [`Depths`], and how far the bend and the per-note pitch lie from where
//! they go, the slide. Each of these goes in a straight line ([`Lines`]) between the
//! instants at which a way ends, a part's position and its note's sum to 1, a sum of
//! depths meets its limit (MATH §0.7), or the bend passes a step (§2.4), where the
//! slide jumps: from one of these instants to the next is a [`Stretch`], which the
//! walk of a sample takes one after another (`crate::pieces`).
//!
//! [`Hands::at`] takes each law at an instant itself, and [`Course::stretch`] the
//! lines about one, both by the laws of `crate::control`; tests/positions.rs holds
//! them against exact values (`scripts/positions_references.py`) and against each
//! other.

use keptone_math::MinMax;

use crate::binary64::finite;
use crate::compile::{CompiledController, CompiledFunction};
use crate::configuration::Configuration;
use crate::control::{self, Limited, SATURATION, Source, depth};
use crate::jet::Jet;
use crate::steps::lerp;
use crate::time::Instant;

/// A share of a sum's magnitude, some 8u, within which a value counts as being at
/// a limit: its line, whose roundings are as large, would otherwise meet
/// the limit again a rounding after it met it, or a rounding before the end of a stretch
/// at which it does.
const AT: f64 = 8.9e-16;

/// The length in samples of the way that an event gives a position (MATH §7.1),
/// `control.glide_s` at the engine's rate.
pub(crate) fn movement(configuration: &Configuration) -> f64 {
    finite(configuration.control_glide_s * configuration.sample_rate)
}

/// A side of an instant, on which a law that ends there still goes, or does no more (MATH
/// §10.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The side before it.
    Before,
    /// The side after it.
    After,
}

impl Side {
    /// Whether this side of an instant lies before the end of a law.
    #[must_use]
    pub fn lies_before(self, at: Instant, end: Instant) -> bool {
        match self {
            Self::Before => at <= end,
            Self::After => at < end,
        }
    }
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

    /// Whether it rests at 0 and has not come there from another value.
    pub(crate) fn is_zero(&self) -> bool {
        self.from == 0.0 && self.to == 0.0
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

    /// Its value at an instant and its slope a sample on the side of it that `side` says,
    /// (x₁ − x₀)/G where it goes there and 0 from its end on (MATH §10.10).
    #[must_use]
    pub fn jet(&self, at: Instant, side: Side, length: f64) -> Jet {
        let value = self.at(at, length);
        if self.end(length).is_some_and(|end| side.lies_before(at, end)) {
            Jet::line(value, finite(finite(self.to - self.from) / length))
        } else {
            Jet::constant(value)
        }
    }

    /// It as a line in the samples from an instant on.
    fn line(&self, from: Instant, length: f64) -> Line {
        let Some(end) = self.end(length) else {
            return Line::still(self.to);
        };
        let until = end.samples_since(from);
        if until <= 0.0 {
            return Line::still(self.to);
        }
        let whole = finite(self.to - self.from);
        Line {
            value: self.at(from, length),
            slope: finite(whole / length),
            until,
            to: self.to,
        }
    }
}

/// A [`Way`] as a line in τ, the samples from an instant on: x + x′τ up to its end, and where it
/// goes from there on.
#[derive(Debug, Clone, Copy)]
struct Line {
    /// x, where it is at τ = 0.
    value: f64,
    /// x′.
    slope: f64,
    /// τ at its end, at or below 0 where it rests.
    until: f64,
    /// Where it goes.
    to: f64,
}

impl Line {
    /// One that rests.
    const fn still(value: f64) -> Self {
        Self {
            value,
            slope: 0.0,
            until: 0.0,
            to: value,
        }
    }

    /// Its value and its slope at τ, on the side of its end on which the middle of a stretch
    /// lies, so that a stretch takes one of the two at both its ends.
    fn on(&self, samples: f64, middle: f64) -> (f64, f64) {
        if middle < self.until {
            (finite(self.slope.mul_add(samples, self.value)), self.slope)
        } else {
            (self.to, 0.0)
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

/// What the controllers give a voice over a time in which each goes in a straight line, in the
/// samples from its start: what the positions give, and the slide, how far the bend and the
/// per-note pitch lie from where they go, in octaves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lines {
    /// What the positions give at the start.
    pub depths: Depths,
    /// Their slopes a sample.
    pub slopes: Depths,
    /// The slide there.
    pub slide: f64,
    /// Its slope a sample.
    pub slide_slope: f64,
}

impl Lines {
    /// Those that hold still, the bend and the per-note pitch where they go.
    #[must_use]
    pub const fn still(depths: Depths) -> Self {
        Self {
            depths,
            slopes: Depths::NONE,
            slide: 0.0,
            slide_slope: 0.0,
        }
    }

    /// What the positions give so many samples on, each value in one fused step.
    #[must_use]
    pub fn depths_at(&self, samples: f64) -> Depths {
        let on = |value: Limited, slope: Limited| Limited {
            value: finite(slope.value.mul_add(samples, value.value)),
            on_scale: finite(slope.on_scale.mul_add(samples, value.on_scale)),
        };
        let Self { depths, slopes, .. } = self;
        Depths {
            pitch: on(depths.pitch, slopes.pitch),
            amplitude: on(depths.amplitude, slopes.amplitude),
            bias: on(depths.bias, slopes.bias),
        }
    }

    /// The slide so many samples on.
    #[must_use]
    pub fn slide_at(&self, samples: f64) -> f64 {
        finite(self.slide_slope.mul_add(samples, self.slide))
    }

    /// The same lines from so many samples on.
    #[must_use]
    pub fn on(&self, samples: f64) -> Self {
        Self {
            depths: self.depths_at(samples),
            slide: self.slide_at(samples),
            ..*self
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
    /// What the positions give at an instant (MATH §7.1), and how far the bend and the per-note
    /// pitch lie there from where they go, the slide, in octaves: each law at the ways' own
    /// values ([`Way::at`]).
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
        let keys = |position| control::bend(position, bend_range, bend_step);
        let bent = finite(keys(bend.at(at, self.length)) - keys(bend.to));
        let moved = finite(per_note.at(at, self.length) - per_note.to);
        (depths, finite(finite(bent + moved) / 12.0))
    }

    /// Its ways as lines from an instant on.
    #[must_use]
    pub fn course(&self, from: Instant) -> Course {
        let lines = |ways: &[Way; 4]| ways.map(|way| way.line(from, self.length));
        let (part, own) = (lines(self.ways.part), lines(self.ways.own));
        let CompiledFunction {
            bend_range,
            bend_step,
            ref controllers,
            ..
        } = *self.function;
        let nearer = controllers.map(|controller| depth(controller.range.clamp(0.0, 99.0)));
        let whole = controllers.map(|controller| depth(controller.range));
        Course {
            controllers: core::array::from_fn(|j| Handled {
                part: part[j],
                own: own[j],
                depth: whole[j],
                nearer: nearer[j],
                pitch: controllers[j].pitch,
                amplitude: controllers[j].amplitude,
                bias: controllers[j].eg_bias,
            }),
            bend: self.ways.bend.line(from, self.length),
            bend_range,
            bend_step,
            per_note: self.ways.per_note.line(from, self.length),
        }
    }
}

/// A controller of a voice's on its way: its part's position and its note's, the depth of its
/// range as it is and at its scale's nearer end, and what it is assigned to.
#[derive(Debug, Clone, Copy)]
struct Handled {
    part: Line,
    own: Line,
    depth: f64,
    nearer: f64,
    pitch: bool,
    amplitude: bool,
    bias: bool,
}

/// A sum of depths in its two evaluations (MATH §0.7), its value and its slope a sample, with
/// the sum of its terms' magnitudes, by which it rounds.
#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    value: f64,
    on_scale: f64,
    slope: f64,
    slope_on_scale: f64,
    magnitude: f64,
}

impl Sum {
    /// Adds a controller at a position that moves so much a sample.
    fn add(&mut self, controller: &Handled, (position, slope): (f64, f64)) {
        self.value = finite(position.mul_add(controller.depth, self.value));
        self.on_scale = finite(position.mul_add(controller.nearer, self.on_scale));
        self.slope = finite(slope.mul_add(controller.depth, self.slope));
        self.slope_on_scale = finite(slope.mul_add(controller.nearer, self.slope_on_scale));
        self.magnitude = finite(self.magnitude + (position * controller.nearer).abs());
    }

    /// The samples to where its second evaluation meets a bound inside a stretch so long.
    fn meeting(&self, bound: f64, length: f64) -> Option<f64> {
        let line = (self.on_scale, self.slope_on_scale);
        crossing(line, bound, self.magnitude + bound.abs(), length)
    }

    /// It and its slopes within a limit, where its second evaluation has passed the limit: the
    /// bound, and beyond it what the first evaluation adds (MATH §0.7).
    fn limited(&self, bound: f64, passed: bool) -> (Limited, Limited) {
        if passed {
            let value = finite(bound + finite(self.value - self.on_scale));
            let slope = finite(self.slope - self.slope_on_scale);
            (
                Limited { value, on_scale: bound },
                Limited {
                    value: slope,
                    on_scale: 0.0,
                },
            )
        } else {
            (
                Limited {
                    value: self.value,
                    on_scale: self.on_scale,
                },
                Limited {
                    value: self.slope,
                    on_scale: self.slope_on_scale,
                },
            )
        }
    }
}

/// The samples to where a line, a value and its slope, meets a bound inside a stretch so long;
/// none where it does not, nor where it lies within its rounding of the bound, a share [`AT`]
/// of the magnitudes that it sums, at either end of the stretch.
pub(crate) fn crossing((value, slope): (f64, f64), bound: f64, magnitude: f64, length: f64) -> Option<f64> {
    if slope == 0.0 {
        return None;
    }
    let end = slope.mul_add(length, value);
    let near = AT * magnitude;
    let [first, last] = [value, end].map(|value| bound - value);
    let meets = first.abs() > near && last.abs() > near && (first > 0.0) != (last > 0.0);
    meets.then(|| first / slope)
}

/// What [`Hands`] give from an instant on, in τ, the samples from there.
#[derive(Debug, Clone, Copy)]
pub struct Course {
    controllers: [Handled; 4],
    bend: Line,
    bend_range: f64,
    bend_step: f64,
    per_note: Line,
}

/// From one instant to the next at which a law of [`Hands`] changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    /// What the controllers give over it.
    pub lines: Lines,
    /// Its end, in samples from the course's instant.
    pub end: f64,
    /// The keys of the bend's staircase over it (MATH §2.4).
    pub stairs: f64,
}

impl Stretch {
    /// Whether the bend steps where another stretch goes on from it, so that the slide jumps
    /// there: its staircase is another, which tells a step also where it rounds to the wrong
    /// side of another corner at its instant.
    #[must_use]
    pub fn steps_to(&self, next: &Self) -> bool {
        steps(self.stairs, next.stairs)
    }
}

/// Whether the bend steps between two readings of its staircase.
pub(crate) fn steps(before: f64, after: f64) -> bool {
    (after - before).abs() > AT * (1.0 + before.abs())
}

impl Course {
    /// The stretch from τ on, which ends at an instant given at the latest: the laws on the side
    /// after τ, each of whose branches the stretch's middle chooses, so that a corner that
    /// rounds to either side of its instant splits no stretch twice.
    ///
    /// Each line's value is its way's within the bound of [`Way::at`] beside u|x′τ|, and each
    /// sum's within that of `crate::control`'s of its positions; a corner lies within a few u of
    /// the magnitudes that meet there over the slope at which they do, and the depths are
    /// continuous at theirs, so that what lies on its wrong side errs by as little.
    #[must_use]
    pub fn stretch(&self, samples: f64, end: f64) -> Stretch {
        let after = |next: f64, at: f64| if at > samples { next.at_most(at) } else { next };
        // The ends of the ways.
        let ways = self.controllers.iter().flat_map(|handled| [handled.part, handled.own]);
        let ends = ways.chain([self.bend, self.per_note]).map(|line| line.until);
        let mut next = ends.fold(end, after);
        // An instant inside the stretch up to `next`, its middle where it ends.
        let middle = |next: f64| {
            if next.is_finite() {
                samples + (next - samples) / 2.0
            } else {
                samples + 1.0
            }
        };
        // Where a part's position and its note's sum to 1.
        let sums = self.controllers.map(|handled| {
            let [(part, rise), (own, own_rise)] =
                [handled.part, handled.own].map(|line| line.on(samples, middle(next)));
            (finite(part + own), finite(rise + own_rise), part.abs() + own.abs())
        });
        for (sum, slope, magnitude) in sums {
            if let Some(at) = crossing((sum, slope), 1.0, 1.0 + magnitude, next - samples) {
                next = after(next, samples + at);
            }
        }
        // The bend's stairs, and its next step.
        let (bend, bend_slope) = self.bend.on(samples, middle(next));
        let (stairs, stepped) = self.climb(bend, bend_slope);
        if let Some(at) = stepped {
            next = after(next, samples + at);
        }
        let half = middle(next) - samples;
        let [mut pitch, mut amplitude, mut bias] = [Sum::default(); 3];
        let (mut ranges, mut ranges_on_scale) = (0.0, 0.0);
        for (handled, (sum, slope, _)) in self.controllers.iter().zip(sums) {
            // At its far end from where the two sum to 1 on.
            let position = if slope.mul_add(half, sum) > 1.0 {
                (1.0, 0.0)
            } else {
                (sum, slope)
            };
            for (assigned, of) in [(handled.pitch, &mut pitch), (handled.amplitude, &mut amplitude)] {
                if assigned {
                    of.add(handled, position);
                }
            }
            if handled.bias {
                // What it leaves of its range.
                bias.add(handled, (-position.0, -position.1));
                ranges = finite(ranges + handled.depth);
                ranges_on_scale = finite(ranges_on_scale + handled.nearer);
            }
        }
        let within = ranges_on_scale.at_most(SATURATION);
        let beyond = finite(within + finite(ranges - ranges_on_scale));
        (bias.value, bias.on_scale) = (finite(beyond + bias.value), finite(within + bias.on_scale));
        bias.magnitude = finite(bias.magnitude + within.abs());
        // The limits of the sums.
        for (sum, bound) in [(&pitch, SATURATION), (&amplitude, SATURATION), (&bias, 0.0)] {
            if let Some(at) = sum.meeting(bound, next - samples) {
                next = after(next, samples + at);
            }
        }
        let half = middle(next) - samples;
        let there = |sum: &Sum| sum.slope_on_scale.mul_add(half, sum.on_scale);
        let (pitch, pitch_slope) = pitch.limited(SATURATION, there(&pitch) > SATURATION);
        let (amplitude, amplitude_slope) = amplitude.limited(SATURATION, there(&amplitude) > SATURATION);
        let (bias, bias_slope) = bias.limited(0.0, there(&bias) < 0.0);
        let (slide, slide_slope) = self.slide(samples, middle(next), stairs);
        Stretch {
            lines: Lines {
                depths: Depths { pitch, amplitude, bias },
                slopes: Depths {
                    pitch: pitch_slope,
                    amplitude: amplitude_slope,
                    bias: bias_slope,
                },
                slide,
                slide_slope,
            },
            end: next,
            stairs,
        }
    }

    /// How much of the bend goes with its position, its RANGE at STEP 0 (MATH §2.4): the part
    /// of it that a STEP below 1 leaves, the rest being the staircase's.
    fn proportion(&self) -> f64 {
        if self.bend_step < 1.0 {
            finite((1.0 - self.bend_step) * self.bend_range)
        } else {
            0.0
        }
    }

    /// The staircase of the bend at a position: the bend at a RANGE of 0.
    fn stairs(&self, position: f64) -> f64 {
        control::bend(position, 0.0, self.bend_step)
    }

    /// The staircase of the bend from a position on that moves so much a sample: its keys up to
    /// the next step that it passes, and the samples to there, none where it passes none. A
    /// position within its rounding of a step, a share [`AT`] of its terms, has passed it, so
    /// that no step is passed twice.
    fn climb(&self, position: f64, slope: f64) -> (f64, Option<f64>) {
        if slope == 0.0 || self.bend_step == 0.0 {
            return (self.stairs(position), None);
        }
        // One that falls is the mirror of one that rises.
        let sign = 1.0_f64.copysign(slope);
        let climb = |step: f64| {
            if step <= 0.0 {
                return (0.0, None);
            }
            let most = (12.0 / step).floor();
            let share = most + 0.5;
            let place = sign * position * share;
            let slack = AT * (place.abs() + share);
            let (count, next) = if place >= -slack {
                let count = (place + slack).floor().at_most(most);
                (count, count + 1.0)
            } else {
                // Down to the centre, where there is no step, and up from there.
                let count = ((-place - slack).ceil() - 1.0).at_most(most);
                (-count, if count > 0.0 { -count } else { 1.0 })
            };
            let samples = (next - place) / share / slope.abs();
            (sign * count * step, (next <= most).then_some(samples))
        };
        // Between the whole STEPs about it, and along the first below 0 (MATH §2.4).
        let whole = self.bend_step.floor().at_least(0.0);
        let part = self.bend_step - whole;
        let (below, first) = climb(whole);
        if part == 0.0 {
            return (below, first);
        }
        let (above, second) = climb(whole + 1.0);
        let next = first.into_iter().chain(second).reduce(f64::at_most);
        (lerp(part, below, above), next)
    }

    /// The slide at τ in octaves and its slope a sample, on the side of each way's end on which a
    /// stretch's middle lies, its stairs given.
    fn slide(&self, samples: f64, middle: f64, stairs: f64) -> (f64, f64) {
        let (position, rise) = self.bend.on(samples, middle);
        let proportion = self.proportion();
        let bend = if middle < self.bend.until {
            let stairs = finite(stairs - self.stairs(self.bend.to));
            finite(proportion.mul_add(finite(position - self.bend.to), stairs))
        } else {
            0.0
        };
        let (keys, keys_rise) = self.per_note.on(samples, middle);
        let per_note = finite(keys - self.per_note.to);
        (
            finite(finite(bend + per_note) / 12.0),
            finite(finite(finite(proportion * rise) + keys_rise) / 12.0),
        )
    }
}

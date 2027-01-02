// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How far a value goes by what a pointer does (docs/UI.md §4.1): up and down with one that holds it, and by the
//! notches of a wheel, in steps of a whole number, or of a hundredth where the whole scale is no longer than two. With
//! Shift held the steps are a tenth of that, and with Control everything goes ten times as far.

use keptone_host::parameters::Parameter;
use keptone_math::MinMax;
use keptone_platform::Modifiers;

/// How far a pointer goes from one end of a scale to the other, in logical pixels, and the least and the most that it
/// goes for a step.
const WAY: f64 = 200.0;
const PIXELS: [f64; 2] = [2.0, 10.0];

/// By how much of a step a value may lie beside it by its rounding.
const ROUNDING: f64 = 1e-6;

/// How many steps a parameter has for each whole number.
fn steps(parameter: Parameter) -> f64 {
    let (least, most) = parameter.range();
    if parameter.is_number() && most - least <= 2.0 {
        100.0
    } else {
        1.0
    }
}

/// How many times as far as without them a value goes with these keys held, and how many of the steps that it goes in then
/// are one of its own.
fn speed(parameter: Parameter, keys: Modifiers) -> [f64; 2] {
    let coarse = if keys.control { 10.0 } else { 1.0 };
    if keys.shift {
        // What has whole numbers alone goes more slowly, and by whole numbers.
        [0.1 * coarse, if parameter.is_number() { 10.0 } else { 1.0 }]
    } else {
        [coarse, 1.0]
    }
}

/// The range within which a value goes: the parameter's scale, and as far as it lies beyond that.
fn range(parameter: Parameter, value: f64) -> [f64; 2] {
    let (least, most) = parameter.range();
    [least.at_most(value), most.at_least(value)]
}

/// The nearest value of so many for each whole number, within a range.
fn stepped(value: f64, steps: f64, [least, most]: [f64; 2]) -> f64 {
    ((value * steps).round() / steps).at_least(least).at_most(most)
}

/// The nearest value to a place on a parameter's scale among those that there are with these keys held.
#[must_use]
pub fn nearest(parameter: Parameter, place: f64, keys: Modifiers) -> f64 {
    let [_, parts] = speed(parameter, keys);
    let (least, most) = parameter.range();
    stepped(place, steps(parameter) * parts, [least, most])
}

/// A value that goes as far as another one does, within its own scale: what it has beside whole steps stays, but for what
/// a difference leaves behind by its rounding.
#[must_use]
pub fn shifted(parameter: Parameter, from: f64, by: f64) -> f64 {
    /// The finest that is of any use to anybody.
    const FINEST: f64 = 1e9;
    let next = stepped(from + by, FINEST, range(parameter, from));
    if by == 0.0 { from } else { next }
}

/// A value that a pointer holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grip {
    parameter: Parameter,
    /// Where it is without its steps.
    to: f64,
    range: [f64; 2],
}

impl Grip {
    /// Of a parameter that has a value.
    #[must_use]
    pub fn new(parameter: Parameter, value: f64) -> Self {
        Self {
            parameter,
            to: value,
            range: range(parameter, value),
        }
    }

    /// The parameter.
    #[must_use]
    pub const fn parameter(&self) -> Parameter {
        self.parameter
    }

    /// The value once the pointer has gone so many logical pixels further down, with these keys held.
    pub fn go(&mut self, down: f64, keys: Modifiers) -> f64 {
        let (least, most) = self.parameter.range();
        let own = steps(self.parameter);
        let pixels = (WAY / ((most - least) * own)).at_least(PIXELS[0]).at_most(PIXELS[1]);
        let [speed, parts] = speed(self.parameter, keys);
        let to = self.to - down / pixels * speed / own;
        self.to = to.at_least(self.range[0]).at_most(self.range[1]);
        stepped(self.to, own * parts, self.range)
    }
}

/// What a wheel has turned last, and how much of a step it has turned since the last whole one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wheel {
    last: Option<(Parameter, f64)>,
}

impl Wheel {
    /// The value of a parameter once a wheel has turned so many notches up over it, with these keys held.
    pub fn turn(&mut self, (parameter, value): (Parameter, f64), notches: f64, keys: Modifiers) -> f64 {
        let before = self.last.filter(|last| last.0 == parameter);
        let [speed, parts] = speed(parameter, keys);
        let turned = notches.mul_add(speed * parts, before.map_or(0.0, |last| last.1));
        self.last = Some((parameter, turned.fract()));
        let range = range(parameter, value);
        if turned.trunc() == 0.0 {
            return value;
        }
        let steps = steps(parameter) * parts;
        // To the next steps, from between two of them on: a value that is one but for its rounding is that one.
        let at = value * steps;
        let from = if turned > 0.0 {
            (at + ROUNDING).floor()
        } else {
            (at - ROUNDING).ceil()
        };
        ((from + turned.trunc()) / steps).at_least(range[0]).at_most(range[1])
    }
}

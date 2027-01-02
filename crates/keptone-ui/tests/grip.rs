// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! How far a value goes by what a pointer does.

use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;
use keptone_platform::Modifiers;
use keptone_ui::grip::{Grip, Wheel};

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };
const BOTH: Modifiers = Modifiers { control: true, ..SHIFT };

fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).unwrap())
}

#[test]
fn a_value_goes_with_the_pointer_by_whole_steps() {
    let level = named("voice.op1.output_level");
    let mut grip = Grip::new(level, 60.0);
    assert_eq!(grip.parameter(), level);
    // 200 pixels are the whole scale, 99 steps, of which each motion does its share.
    for (down, value) in [(-1.0, 60.0), (-1.0, 61.0), (-2.0, 62.0), (100.0, 12.0), (0.0, 12.0)] {
        assert_eq!(grip.go(down, NONE), value, "{down}");
    }
    // A tenth of them and as many decimals with Shift, ten times as many with Control, and both undo one another.
    let mut grip = Grip::new(level, 60.0);
    let there = 200.0 / 99.0;
    for (down, keys, value) in [
        (-there, SHIFT, 60.1),
        (-3.0 * there, SHIFT, 60.4),
        (-0.4 * there, SHIFT, 60.4),
        (-there, NONE, 61.0),
        (there, CONTROL, 51.0),
        (0.0, SHIFT, 51.4),
        (there, BOTH, 50.4),
        (0.0, NONE, 50.0),
    ] {
        assert_eq!(grip.go(down, keys), value, "{down} with {keys:?}");
    }
}

#[test]
fn a_value_stays_within_its_scale() {
    let level = named("voice.op1.output_level");
    let mut grip = Grip::new(level, 60.0);
    // Beyond an end the way is lost, so that back again it goes at once.
    assert_eq!(grip.go(-1_000.0, NONE), 99.0);
    assert_eq!(grip.go(4.0, NONE), 97.0);
    assert_eq!(grip.go(1_000.0, NONE), 0.0);
    assert_eq!(grip.go(-4.0, NONE), 2.0);
    // From beyond an end back into the scale, but no further out.
    let mut grip = Grip::new(level, 120.5);
    assert_eq!(grip.go(-10.0, NONE), 120.5);
    assert_eq!(grip.go(4.0, NONE), 119.0);
    assert_eq!(grip.go(100.0, NONE), 69.0);
    let mut grip = Grip::new(level, -7.0);
    assert_eq!(grip.go(1.0, NONE), -7.0);
    assert_eq!(grip.go(-1_000.0, NONE), 99.0);
}

#[test]
fn each_scale_has_steps_of_its_own() {
    // How many pixels take a value to the next step, and what that is.
    for (name, value, pixels, next) in [
        ("voice.op1.output_level", 60.0, 200.0 / 99.0, 61.0),
        ("voice.op1.coarse", 1.0, 200.0 / 31.0, 2.0),
        ("voice.op1.detune", 7.0, 10.0, 8.0),
        ("voice.feedback", 0.0, 10.0, 1.0),
        ("part.lowest_key", 60.0, 2.0, 61.0),
        ("controller.volume", 0.5, 2.0, 0.51),
        ("controller.bend", 0.0, 2.0, 0.01),
        ("voice.op1.mode", 0.0, 10.0, 1.0),
    ] {
        let parameter = named(name);
        let mut grip = Grip::new(parameter, value);
        assert_eq!(grip.go(-0.49 * pixels, NONE), value, "{name}");
        assert_eq!(grip.go(-0.02 * pixels, NONE), next, "{name}");
    }
    // What takes whole numbers alone goes a tenth as far with Shift, and by whole ones.
    let algorithm = named("voice.algorithm");
    let mut grip = Grip::new(algorithm, 5.0);
    let step = 200.0 / 32.0;
    assert_eq!(grip.go(-4.9 * step, SHIFT), 5.0);
    assert_eq!(grip.go(-0.2 * step, SHIFT), 6.0);
}

#[test]
fn a_wheel_takes_a_value_from_step_to_step() {
    let (level, volume, algorithm) = (
        named("voice.op1.output_level"),
        named("controller.volume"),
        named("voice.algorithm"),
    );
    for (parameter, value, notches, keys, next) in [
        (level, 79.0, 1.0, NONE, 80.0),
        (level, 79.0, -3.0, NONE, 76.0),
        // From between two steps to the next one.
        (level, 79.068, 1.0, NONE, 80.0),
        (level, 79.068, -1.0, NONE, 79.0),
        (level, 79.068, -2.0, SHIFT, 78.9),
        (level, 79.0, 1.0, SHIFT, 79.1),
        (level, 79.0, 2.0, CONTROL, 99.0),
        (level, 79.0, 1.0, BOTH, 80.0),
        // Within the scale, and back into it.
        (level, 99.0, 1.0, NONE, 99.0),
        (level, 120.5, 1.0, NONE, 120.5),
        (level, 120.5, -1.0, NONE, 120.0),
        (level, -7.0, 1.0, NONE, -6.0),
        (volume, 0.5, 1.0, NONE, 0.51),
        (volume, 0.5, 1.0, SHIFT, 0.501),
        (algorithm, 5.0, 9.0, SHIFT, 5.0),
        (algorithm, 5.0, 10.0, SHIFT, 6.0),
    ] {
        let own = Wheel::default().turn((parameter, value), notches, keys);
        assert_eq!(own, next, "{parameter:?} from {value} by {notches} with {keys:?}");
    }
    // Every tenth of a scale is one notch from the next, and every hundredth and thousandth of a short one, whatever its
    // rounding: 100 times 0.29 is less than 29.
    for (parameter, keys, count, each) in [
        (level, SHIFT, 990u16, 10.0),
        (volume, NONE, 100, 100.0),
        (volume, SHIFT, 1_000, 1_000.0),
    ] {
        for step in 0..count {
            let [own, next] = [step, step + 1].map(|step| f64::from(step) / each);
            assert_eq!(Wheel::default().turn((parameter, own), 1.0, keys), next);
            assert_eq!(Wheel::default().turn((parameter, next), -1.0, keys), own);
        }
    }
}

#[test]
fn parts_of_a_notch_add_up_over_one_value() {
    let (level, other) = (named("voice.op1.output_level"), named("voice.op2.output_level"));
    let mut wheel = Wheel::default();
    let mut turn = |parameter, notches| wheel.turn((parameter, 50.0), notches, NONE);
    for (parameter, notches, value) in [
        (level, 0.5, 50.0),
        (level, 0.75, 51.0),
        (level, 0.75, 51.0),
        (level, -0.5, 50.0),
        (level, -0.75, 49.0),
        // Not from one to the other.
        (level, 0.5, 50.0),
        (other, 0.5, 50.0),
        (level, 0.5, 50.0),
        (level, 0.5, 51.0),
    ] {
        assert_eq!(turn(parameter, notches), value, "{parameter:?} by {notches}");
    }
}

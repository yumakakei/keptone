// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The controllers' positions on their way (docs/MATH.md §7.1): what they give a voice at an
//! instant, the depths of MATH §7.1 and the keys that the bend and the per-note pitch add to the
//! note, against the exact values of `scripts/positions_references.py` within the bounds that
//! it follows from the documented ones; and a way's turns.

use keptone_engine::compile::{CompiledController, CompiledFunction};
use keptone_engine::control::Limited;
use keptone_engine::positions::{Depths, Hands, Pace, Way, Ways};
use keptone_engine::time::Instant;
use keptone_math::MinMax;

/// A factor for the terms of the second order that the first-order bounds leave out.
const SECOND_ORDER: f64 = 1.0 + 1.0 / 1024.0;

/// A part's function data that plays poly and glides nowhere.
fn function(controllers: [CompiledController; 4], bend_range: f64, bend_step: f64) -> CompiledFunction {
    CompiledFunction {
        mono: false,
        bend_range,
        bend_step,
        follow: false,
        glissando: false,
        portamento_time: 0.0,
        portamento_speed: None,
        controllers,
    }
}

/// The ways of a scenario: its part's four, its note's four, the bend's and the per-note pitch's.
struct Scenario {
    function: CompiledFunction,
    ways: [Way; 10],
}

impl Scenario {
    /// What moves the controllers, by each way's place.
    fn with<R>(&self, take: impl FnOnce(&Hands<'_>) -> R) -> R {
        let [part, own] = [0, 4].map(|first| core::array::from_fn(|j| self.ways[first + j]));
        take(&Hands {
            function: &self.function,
            ways: Ways {
                part: &part,
                own: &own,
                bend: &self.ways[8],
                per_note: &self.ways[9],
                moving: true,
            },
        })
    }
}

/// A line over so many samples.
const fn over(samples: f64) -> Pace {
    Pace { samples, hosted: false }
}

/// A way from a value to another from a sample on, over so many samples.
fn way(start: u64, from: f64, to: f64, length: f64) -> Way {
    let mut way = Way::still(from);
    way.turn(Instant::at(start), to, over(length));
    way
}

/// The depths' numbers and the keys in their order.
fn numbers(depths: &Depths, keys: f64) -> [f64; 7] {
    let Depths { pitch, amplitude, bias } = depths;
    [
        pitch.value,
        pitch.on_scale,
        amplitude.value,
        amplitude.on_scale,
        bias.value,
        bias.on_scale,
        keys,
    ]
}

/// A small whole number of a line's.
fn count(value: f64) -> u64 {
    (0..100_000_u32)
        .find(|&n| f64::from(n).to_bits() == value.to_bits())
        .map(u64::from)
        .expect("a sample")
}

#[test]
fn what_the_controllers_give_on_their_way_lies_within_its_bounds() {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal digits"));
    let mut scenario: Option<Scenario> = None;
    let (mut checked, mut steps, mut worst) = (0, 0, [0.0_f64; 7]);
    for line in include_str!("data/positions.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut words = line.split(' ');
        let kind = words.next().expect("a kind");
        let x: Vec<f64> = words.map(number).collect();
        if kind == "hands" {
            let controllers = core::array::from_fn(|j| CompiledController {
                range: x[4 * j],
                pitch: x[4 * j + 1] > 0.0,
                amplitude: x[4 * j + 2] > 0.0,
                eg_bias: x[4 * j + 3] > 0.0,
            });
            let length = x[18];
            scenario = Some(Scenario {
                function: function(controllers, x[16], x[17]),
                ways: core::array::from_fn(|k| {
                    let at = 19 + 3 * k;
                    way(count(x[at]), x[at + 1], x[at + 2], length)
                }),
            });
            continue;
        }
        let at = Instant::new(count(x[0]), x[1]).expect("an instant");
        let (depths, keys) = scenario.as_ref().expect("a scenario").with(|hands| hands.at(at));
        for (part, (given, exact)) in numbers(&depths, keys).iter().zip(x[2..].as_chunks::<3>().0).enumerate() {
            let [high, low, bound] = *exact;
            if bound.is_nan() {
                steps += 1;
                continue;
            }
            let error = ((given - high) - low).abs();
            let bound = bound * SECOND_ORDER;
            assert!(
                error <= bound,
                "part {part} at {at:?}: {given:e}, {high:e}: {error:e} > {bound:e}"
            );
            if bound > 0.0 {
                worst[part] = worst[part].at_least(error / bound);
            }
            checked += 1;
        }
    }
    println!("{checked} values, {steps} at a bend's step, the worst {worst:.3?} of their bounds");
    assert!(checked > 5000 && steps < 50, "{checked}, {steps}");
}

#[test]
fn a_way_turns_from_where_it_is() {
    let at = |sample| Instant::at(sample);
    let mut way = Way::still(0.25);
    assert_eq!((way.end(), way.target()), (None, 0.25));
    way.turn(at(100), 1.25, over(8.0));
    assert_eq!(way.at(at(102)), 0.5);
    assert_eq!(way.at(Instant::new(103, 0.5).expect("an instant")), 0.6875);
    assert_eq!((way.end(), way.target()), (Some(at(108)), 1.25));
    // To where it goes already it goes on.
    way.turn(at(104), 1.25, over(100.0));
    assert_eq!((way.at(at(106)), way.end()), (1.0, Some(at(108))));
    // To another value it turns, over a length of its own.
    way.turn(at(106), 0.0, over(16.0));
    assert_eq!((way.at(at(106)), way.at(at(110))), (1.0, 0.75));
    assert_eq!((way.end(), way.at(at(500))), (Some(at(122)), 0.0));
    // Over no length it is there at once.
    let mut sudden = Way::still(0.0);
    sudden.turn(at(7), 0.5, Pace::AT_ONCE);
    assert_eq!((sudden.at(at(7)), sudden.end()), (0.5, None));
}

/// A host's line is every note's: one that starts on the way takes it from there on, moved by how far
/// its own value lies from the part's, and of any other line the value to which that goes.
#[test]
fn a_note_joins_a_host_s_line_alone() {
    let at = |sample| Instant::at(sample);
    let mut way = Way::still(1.0);
    way.turn(at(0), 3.0, over(8.0));
    assert_eq!(way.joined(), Way::still(3.0));
    way.turn(at(4), 6.0, Pace::hosted(16.0));
    assert_eq!(way.joined(), way);
    let own = way.ending(6.5);
    assert_eq!([4, 12, 20, 21].map(|n| way.at(at(n))), [2.0, 4.0, 6.0, 6.0]);
    assert_eq!([4, 12, 20, 21].map(|n| own.at(at(n))), [2.5, 4.5, 6.5, 6.5]);
    // What is no number of samples has the line there at once.
    for none in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
        let mut way = Way::still(1.0);
        way.turn(at(0), 3.0, Pace::hosted(none));
        assert_eq!((way.at(at(0)), way.end()), (3.0, None), "{none}");
    }
}

#[test]
fn positions_that_rest_give_what_the_controllers_do() {
    let limited = |value: f64| Limited { value, on_scale: value };
    let controllers = core::array::from_fn(|j| CompiledController {
        range: [64.0, 32.0, 99.0, 16.0][j],
        pitch: j < 2,
        amplitude: j == 2,
        eg_bias: j == 3,
    });
    let function = function(controllers, 2.0, 0.0);
    let depth = |value: f64| (165.0 * value / 64.0).floor() / 256.0;
    // The note's positions add to the part's, the first two past their far end.
    let given = Depths::new(&function, &[0.75, 0.5, 0.25, 0.5], &[0.5, 0.0, 0.5, 0.25]);
    let expected = Depths {
        pitch: limited(depth(64.0) + 0.5 * depth(32.0)),
        amplitude: limited(0.75 * depth(99.0)),
        bias: limited(0.25 * depth(16.0)),
    };
    assert_eq!(given, expected);
    let part = [0.75, 0.5, 0.25, 0.5].map(Way::still);
    let own = [0.5, 0.0, 0.5, 0.25].map(Way::still);
    let ways = Ways {
        part: &part,
        own: &own,
        moving: true,
        ..Ways::STILL
    };
    let hands = Hands {
        function: &function,
        ways,
    };
    assert_eq!(hands.at(Instant::at(5)), (expected, 0.0));
}

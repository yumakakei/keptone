// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The controllers' positions on their way (docs/MATH.md §7.1): what they give a voice at an
//! instant, the depths of MATH §7.1 and how far the bend and the per-note pitch lie from where
//! they go, against the exact values of `scripts/positions_references.py` within the bounds that
//! it follows from the documented ones; and the stretches on which each goes in a straight line,
//! against those values, up to an end at which one of them turns.

mod common;

use common::Random;
use keptone_engine::compile::{CompiledController, CompiledFunction};
use keptone_engine::control::Limited;
use keptone_engine::positions::{Depths, Hands, Lines, Stretch, Way, Ways};
use keptone_engine::time::Instant;
use keptone_math::MinMax;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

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
        portamento_speed: None,
        controllers,
    }
}

/// The ways of a scenario: its part's four, its note's four, the bend's and the per-note pitch's.
struct Scenario {
    function: CompiledFunction,
    length: f64,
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
            length: self.length,
        })
    }
}

/// A way from a value to another from a sample on, over so many samples.
fn way(start: u64, from: f64, to: f64, length: f64) -> Way {
    let mut way = Way::still(from);
    way.turn(Instant::at(start), to, length);
    way
}

/// A depth's or the slide's numbers in their order.
fn numbers(depths: &Depths, slide: f64) -> [f64; 7] {
    let Depths { pitch, amplitude, bias } = depths;
    [
        pitch.value,
        pitch.on_scale,
        amplitude.value,
        amplitude.on_scale,
        bias.value,
        bias.on_scale,
        slide,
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
                length,
                ways: core::array::from_fn(|k| {
                    let at = 19 + 3 * k;
                    way(count(x[at]), x[at + 1], x[at + 2], length)
                }),
            });
            continue;
        }
        let at = Instant::new(count(x[0]), x[1]).expect("an instant");
        let (depths, slide) = scenario.as_ref().expect("a scenario").with(|hands| hands.at(at));
        for (part, (given, exact)) in numbers(&depths, slide)
            .iter()
            .zip(x[2..].as_chunks::<3>().0)
            .enumerate()
        {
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

/// A scenario drawn as the script draws them.
fn drawn(random: &mut Random) -> Scenario {
    let range = |random: &mut Random| match random.index(4) {
        0 => 99.0,
        1 => 99.0 * random.unit(),
        2 => 0.0,
        _ => 400.0 * random.unit() - 150.0,
    };
    let controllers = core::array::from_fn(|_| CompiledController {
        range: range(random),
        pitch: random.one_in(2),
        amplitude: random.one_in(2),
        eg_bias: random.one_in(2),
    });
    let step = [0.0, 0.0, 1.0, 5.0, 13.5 * random.unit() - 0.5][random.index(5)];
    let bend_range = [2.0, 12.0, 18.0 * random.unit() - 3.0][random.index(3)];
    let length = if random.one_in(2) {
        0.2 + 4.0 * random.unit()
    } else {
        4.0 + 60.0 * random.unit()
    };
    let resting = random.one_in(2);
    let ways = core::array::from_fn(|k| {
        let (low, high) = match k {
            8 => (-1.0, 1.0),
            9 => (-48.0, 48.0),
            _ => (0.0, 1.0),
        };
        let value = |random: &mut Random| match random.index(4) {
            0 => low,
            1 => high,
            2 => 0.0,
            _ => low + (high - low) * random.unit(),
        };
        let from = value(random);
        let to = if random.one_in(4) { from } else { value(random) };
        let start = 100 + u64::try_from(random.index(8)).expect("a few");
        if resting && (4..8).contains(&k) {
            Way::still(0.0)
        } else {
            way(start, from, to, length)
        }
    });
    Scenario {
        function: function(controllers, bend_range, step),
        length,
        ways,
    }
}

/// How far a line's numbers may lie from the laws' at an instant inside its stretch: both ways
/// round each term of the depths and of the slide a few times, and each corner lies within a
/// few roundings of the magnitudes that meet there over the slope at which they do.
fn agree(scenario: &Scenario) -> [f64; 7] {
    let ranges: f64 = scenario
        .function
        .controllers
        .iter()
        .map(|controller| 3.0 * controller.range.abs() / 99.0 + 0.1)
        .sum();
    let bends = 2.0 * scenario.function.bend_range.abs() + 4.0 * (48.0 + 13.0);
    [ranges, ranges, ranges, ranges, ranges, ranges, bends].map(|magnitude| 64.0 * U * (1.0 + magnitude))
}

#[test]
fn a_stretch_goes_in_lines_up_to_where_one_of_them_turns() {
    // Every stretch over a drawn time, one after another, from the instant of a sample: its
    // lines beside the laws at instants inside it, near its ends among them; and at its end a
    // turn of one of the lines, or a step of the bend, where the slide jumps.
    let mut random = Random(0x7374_7265_7463_6865);
    let (mut stretches, mut stepped, mut worst) = (0, 0, 0.0_f64);
    for number in 0..if cfg!(debug_assertions) { 3000 } else { 30_000 } {
        let scenario = drawn(&mut random);
        let from = Instant::at(107 + u64::try_from(random.index(20)).expect("a few"));
        let bounds = agree(&scenario);
        scenario.with(|hands| {
            let course = hands.course(from);
            // Beyond the last way's end by a bit.
            let end = scenario.length + 1.0;
            let mut samples = 0.0;
            let mut before: Option<(Stretch, f64)> = None;
            let mut turns = 0;
            while samples < end {
                let stretch = course.stretch(samples, end);
                assert!(
                    stretch.end > samples && stretch.end <= end,
                    "{number}: {samples}, {stretch:?}"
                );
                let length = stretch.end - samples;
                for share in [1e-3, 0.1, 0.5, 0.77, 0.999] {
                    let inside = share * length;
                    let Some(at) = from.after(samples + inside) else {
                        continue;
                    };
                    let (depths, slide) = hands.at(at);
                    let lines = stretch.lines.on(at.samples_since(from) - samples);
                    let [given, expected] = [numbers(&lines.depths, lines.slide), numbers(&depths, slide)];
                    for (part, (given, expected)) in given.iter().zip(expected).enumerate() {
                        // A corner's own rounding, on a stretch so short that it reaches there.
                        let near = 16.0 * U * (samples + 64.0) * 200.0 / scenario.length;
                        let bound = bounds[part] + near;
                        let error = (given - expected).abs();
                        assert!(
                            error <= bound,
                            "{number}, part {part} at {samples} + {inside}: {given:e} against {expected:e}, \
                             {error:e} > {bound:e}, {stretch:?}"
                        );
                        worst = worst.at_least(error / bound);
                    }
                }
                if let Some((last, at)) = &before {
                    let (lines, steps) = (&last.lines, (stretch.stairs - last.stairs).abs() > 1e-9);
                    let here = numbers(&stretch.lines.slopes, stretch.lines.slide_slope);
                    let there = numbers(&lines.slopes, lines.slide_slope);
                    let turned = here.iter().zip(there).any(|(here, there)| (here - there).abs() > 1e-12);
                    let end = lines.slide_at(samples - at);
                    let jumped = (stretch.lines.slide - end).abs() > 1e-9;
                    assert_eq!(jumped, steps, "{number} at {samples}: {end} then {stretch:?}");
                    // A way of a controller that nothing takes, and one within a limit's
                    // reach, turns nothing.
                    turns += u32::from(turned || jumped);
                    stepped += u32::from(jumped);
                }
                before = Some((stretch, samples));
                samples = stretch.end;
                stretches += 1;
                assert!(turns < 200, "{number}: no end of the turns");
            }
            // Each has come to rest.
            let (depths, slide) = hands.at(from.after(end).expect("an instant"));
            let (last, at) = before.expect("a stretch");
            let last = last.lines;
            assert_eq!((last.slopes, last.slide_slope), (Depths::NONE, 0.0), "{number}");
            assert_eq!((slide, last.slide), (0.0, 0.0), "{number}");
            let [given, expected] = [last.depths_at(end - at), depths].map(|depths| numbers(&depths, 0.0));
            for ((given, expected), bound) in given.iter().zip(expected).zip(bounds) {
                assert!((given - expected).abs() <= bound, "{number}: {given:e}, {expected:e}");
            }
        });
    }
    println!("{stretches} stretches, {stepped} that end at a step of the bend, the worst {worst:.3} of its bound");
    assert!(stretches > 9000 && stepped > 900, "{stretches}, {stepped}");
}

#[test]
fn a_way_turns_from_where_it_is() {
    let at = |sample| Instant::at(sample);
    let mut way = Way::still(0.25);
    assert_eq!((way.end(8.0), way.target()), (None, 0.25));
    way.turn(at(100), 1.25, 8.0);
    assert_eq!(way.at(at(102), 8.0), 0.5);
    assert_eq!(way.at(Instant::new(103, 0.5).expect("an instant"), 8.0), 0.6875);
    assert_eq!((way.end(8.0), way.target()), (Some(at(108)), 1.25));
    // To where it goes already it goes on.
    way.turn(at(104), 1.25, 8.0);
    assert_eq!((way.at(at(106), 8.0), way.end(8.0)), (1.0, Some(at(108))));
    // To another value it turns, over a whole way's length.
    way.turn(at(106), 0.0, 8.0);
    assert_eq!((way.at(at(106), 8.0), way.at(at(110), 8.0)), (1.0, 0.5));
    assert_eq!((way.end(8.0), way.at(at(500), 8.0)), (Some(at(114)), 0.0));
    // Over no length it is there at once.
    let mut sudden = Way::still(0.0);
    sudden.turn(at(7), 0.5, 0.0);
    assert_eq!((sudden.at(at(7), 0.0), sudden.end(0.0)), (0.5, None));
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
        length: 96.0,
    };
    assert_eq!(hands.at(Instant::at(5)), (expected, 0.0));
    let stretch = hands.course(Instant::at(5)).stretch(0.0, f64::INFINITY);
    assert_eq!((stretch.lines, stretch.stairs), (Lines::still(expected), 0.0));
    assert!(stretch.end.is_infinite());
}

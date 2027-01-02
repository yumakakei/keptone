// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plots of envelopes in the inspector, and what a user does with their points (docs/UI.md §4.2).

mod drawn;

use drawn::{Alone, Drawn, codes, courses, end_of, is_like, moved, part, points, told};
use keptone_engine::random;

use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Modifiers, Pointer};

use keptone_render::scene::{Rect, Shape};
use keptone_ui::course::Course;
use keptone_ui::grid::Grid;
use keptone_ui::meaning::Unit;
use keptone_ui::overview::SIZE;
use keptone_ui::plot::{self, Axis, Times, Until, Whose};
use keptone_ui::text::Face;
use keptone_ui::theme::Theme;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// The ground beside the inspector's titles.
const GROUND: [f64; 2] = [866.0, 100.0];

/// Operator 3's own colour and what stands out, what a longer hold goes on with, what lies between the lowest key's envelope
/// and the highest one's, and below them all.
fn colours() -> [u32; 4] {
    codes(|theme| [theme.operators[2], theme.text_secondary, theme.plot_fill, theme.field])
}

/// An envelope whose segments take their time, the last one after the key is let go: its rates, and then its levels.
const SLOW: [f64; 8] = [62.0, 45.0, 30.0, 48.0, 99.0, 80.0, 55.0, 0.0];

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// A rate or a level of operator 3's envelope, or of the pitch's, 0 to 3.
fn of(is_pitch: bool, name: &str, point: usize) -> PartParameter {
    let own = if is_pitch { "pitch_eg" } else { "op3.eg" };
    named(&format!("voice.{own}.{name}.{}", point + 1))
}

/// An editor that shows operator 3 with an output level and an envelope, or without one the patch with the pitch's.
fn editor(plugin: &Plugin, level: Option<f64>, values: [f64; 8]) -> Drawn {
    let mut state = State::new();
    let part = &mut state.parts_mut()[0];
    part.patch.voice.algorithm = Algorithm::new(18).unwrap();
    let is_pitch = level.is_none();
    assert!(part.set_value(named("voice.op3.output_level"), level.unwrap_or(0.0)));
    for (n, value) in values.into_iter().enumerate() {
        let name = if n < 4 { "rate" } else { "level" };
        assert!(part.set_value(of(is_pitch, name, n % 4), value));
    }
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(if is_pitch { drawn::CANVAS } else { drawn::OPERATOR });
    drawn.go([1.0, 1.0]);
    plugin.attend();
    drawn
}

/// Where the plot lies, by what its border leaves free of it: from the left, from above, across and down.
fn plot(drawn: &mut Drawn) -> [f64; 4] {
    let shapes = drawn.show(0).0;
    let mut every = shapes.iter().map(Shape::bounds);
    let ground = every.find(|bounds| (bounds.right - bounds.left, bounds.bottom - bounds.top) == (308, 110));
    let ground = ground.expect("a plot");
    [ground.left - 2, ground.top - 1]
        .map(f64::from)
        .into_iter()
        .zip([8.0, 8.0])
        .fold(
            [0.0, 0.0, 312.0 - 16.0, 112.0 - 25.0],
            |[_, last, wide, high], (side, free)| [last, side + free, wide, high],
        )
}

/// The axes of a plot: its place, its last second, and its lowest level and its highest.
#[derive(Clone, Copy, Debug)]
struct Axes([f64; 4], f64, [f64; 2]);

impl Axes {
    /// Where a time and a level lie, also above and below the edges: but for an operator's levels, which are no lower than
    /// the lower one.
    fn beyond(&self, [time, level]: [f64; 2]) -> [f64; 2] {
        let Self([left, top, wide, high], end, [least, most]) = *self;
        // An operator's plot has nothing above its upper edge's 0 dB, and the pitch's has cents to either side.
        let level = if most > 0.0 { level } else { level.at_least(least) };
        let down = (most - level) / (most - least);
        [
            (time / end).at_most(1.0).sqrt().mul_add(wide, left),
            down.mul_add(high, top),
        ]
    }

    /// Where they are drawn.
    fn at(&self, point: [f64; 2]) -> [f64; 2] {
        let ([x, y], [_, top, _, high]) = (self.beyond(point), self.0);
        [x, y.at_least(top).at_most(top + high)]
    }
}

/// The axes that a plot has for a part: its last second is the least of 1, 2 and 5 and of their tens by which everything is
/// over, and the pitch's levels go as far as they do.
fn axes(drawn: &mut Drawn, part: &Part, is_pitch: bool) -> Axes {
    let end = end_of(&points(part, is_pitch));
    let range = if is_pitch {
        let levels = [0, 1, 2, 3].map(|point| courses(part, true, 69.0)[0].target(point));
        let most = levels.iter().fold(0.0f64, |most, level| most.at_least(level.abs()));
        let round = [100.0, 200.0, 500.0, 1_000.0, 2_000.0, 4_800.0];
        let most = round.into_iter().find(|cents| *cents >= most).unwrap();
        [-most, most]
    } else {
        [-96.0, 0.0]
    };
    Axes(plot(drawn), end, range)
}

/// Whether a frame has a point there.
fn has(drawn: &mut Drawn, at: [f64; 2], is_chosen: bool, is_pitch: bool) -> bool {
    let theme = Theme::membrane();
    drawn.has_point(at, is_chosen, if is_pitch { theme.accent } else { theme.operators[2] })
}

/// Numbers from 0 to 1, always the same.
fn draws() -> impl FnMut() -> f64 {
    let mut count = 0;
    move || {
        count += 1;
        f64::from(u32::try_from(random::value(0x706c_6f74, count) >> 32).unwrap()) / f64::from(u32::MAX)
    }
}

/// The rates and the levels of an envelope of any kind that takes some time.
fn drawn_values(draw: &mut impl FnMut() -> f64, is_pitch: bool) -> [f64; 8] {
    [0, 1, 2, 3, 4, 5, 6, 7].map(|n| {
        if n < 4 {
            draw().mul_add(60.0, 25.0).round()
        } else if is_pitch {
            draw().mul_add(60.0, 20.0).round()
        } else {
            (99.0 * draw()).round()
        }
    })
}

/// The output level of an operator that is to be heard, and none for the pitch.
fn drawn_level(draw: &mut impl FnMut() -> f64, is_pitch: bool) -> Option<f64> {
    (!is_pitch).then(|| draw().mul_add(59.0, 40.0).round())
}

#[test]
fn the_points_lie_where_the_envelope_comes_to_its_levels() {
    let mut draw = draws();
    for n in 0..24 {
        let (plugin, is_pitch) = (Plugin::new(), n % 2 == 0);
        let values = drawn_values(&mut draw, is_pitch);
        let mut drawn = editor(&plugin, drawn_level(&mut draw, is_pitch), values);
        let part = part(&plugin);
        let axes = axes(&mut drawn, &part, is_pitch);
        for (n, point) in points(&part, is_pitch).into_iter().enumerate() {
            assert!(
                has(&mut drawn, axes.at(point), false, is_pitch),
                "{values:?}, {n}: {point:?} in {axes:?}"
            );
        }
    }
}

#[test]
fn a_curve_is_what_the_envelope_does() {
    for is_pitch in [false, true] {
        let plugin = Plugin::new();
        let values = if is_pitch {
            [60.0, 50.0, 45.0, 50.0, 60.0, 45.0, 52.0, 42.0]
        } else {
            SLOW
        };
        let mut drawn = editor(&plugin, (!is_pitch).then_some(75.0), values);
        let part = part(&plugin);
        let (axes, [held, released]) = (axes(&mut drawn, &part, is_pitch), courses(&part, is_pitch, 69.0));
        let (pixels, [hue, longer, ..]) = (drawn.picture(), colours());
        for n in 1..200u8 {
            let time = axes.1 * (f64::from(n) / 200.0).powi(2);
            // Not beside a point, whose disc lies above it.
            let is_free = |at: [f64; 2]| {
                points(&part, is_pitch).into_iter().all(|point| {
                    let [across, down] = [0, 1].map(|n| axes.at(point)[n] - at[n]);
                    across.hypot(down) > 6.0
                })
            };
            let course = if time < 1.0 { &held } else { &released };
            let at = axes.at([time, course.at(time)]);
            if is_free(at) {
                let colour = pixels.at(at);
                assert!(is_like(colour, hue), "{time}: {at:?}, {colour:x}");
            }
            // And what a longer hold would go on with.
            let later = axes.at([time, held.at(time)]);
            if time > 1.0 && is_free(later) && (later[1] - at[1]).abs() > 4.0 {
                let colour = pixels.at(later);
                assert!(is_like(colour, longer), "{time}: {later:?}, {colour:x}");
            }
        }
    }
}

/// Whether a place lies on a line of the ground: of a quarter of the height, or of a round time.
fn is_ruled(axes: Axes, [x, y]: [f64; 2]) -> bool {
    let Axes([_, top, _, high], end, _) = axes;
    let rows = [0.0, 0.25, 0.5, 0.75, 1.0].map(|share: f64| share.mul_add(high, top));
    let tens = [1e-3, 0.01, 0.1, 1.0, 10.0].into_iter();
    let times = tens
        .flat_map(|ten| [ten, 2.0 * ten, 5.0 * ten])
        .filter(|time| *time <= end);
    let mut lines = times
        .map(|time| axes.at([time, 0.0])[0] - x)
        .chain(rows.map(|row| row - y));
    lines.any(|away| away.abs() < 2.0)
}

#[test]
fn the_keyboard_s_ends_have_a_band_where_the_rates_are_scaled() {
    let [.., band, field] = colours();
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin, Some(99.0), SLOW);
    let own = ["rate_scaling", "left_depth", "break_point"].map(|name| named(&format!("voice.op3.{name}")));
    // The scaling of levels alone gives none, though quieter keys rise in another time.
    for [value, depth] in [[0.0, 0.0], [5.0, 0.0], [0.0, 40.0]] {
        let mut part = part(&plugin);
        assert!(
            own.into_iter()
                .zip([value, depth, 60.0])
                .all(|(own, value)| part.set_value(own, value))
        );
        plugin.load(state_of(&part).as_bytes()).unwrap();
        let axes = axes(&mut drawn, &part, false);
        let [own, low, high] = [69.0, 21.0, 108.0].map(|key| courses(&part, false, key));
        // And what a longer hold would go on with.
        let later = [own[0].clone(), own[0].clone()];
        let pixels = drawn.picture();
        // How far down the upper and the lower one of some courses come within so many pixels to either side.
        let sides = |courses: &[&[Course; 2]], x: f64, near: [f64; 3]| {
            let every = courses.iter().flat_map(|[held, released]| {
                near.map(|across| {
                    let time = axes.1 * ((x + across - axes.0[0]) / axes.0[2]).at_least(0.0).powi(2);
                    axes.at([time, if time < 1.0 { held } else { released }.at(time)])[1]
                })
            });
            every.fold([f64::INFINITY, 0.0], |[least, most], y| {
                [least.at_most(y), most.at_least(y)]
            })
        };
        let (mut within, mut beyond) = (0, 0);
        for n in 1..290u16 {
            let x = axes.0[0] + f64::from(n);
            // The band's edges are smooth, and so is the curve, which lies above it.
            let every = [-1.0, 0.0, 1.0].map(|across| sides(&[&low, &high], x + across, [0.0; 3]));
            let curves = [&own, &later].map(|course| sides(&[course], x, [-2.0, 0.0, 2.0]));
            for y in (0..85u8).map(|down| axes.0[1] + f64::from(down)) {
                let is_near = |point| {
                    let [across, down] = [0, 1].map(|n| axes.at(point)[n] - [x, y][n]);
                    across.hypot(down) < 8.0
                };
                let is_hidden = curves.iter().any(|[top, bottom]| y > top - 3.0 && y < bottom + 3.0)
                    || points(&part, false).into_iter().any(is_near);
                if is_hidden || is_ruled(axes, [x, y]) {
                    continue;
                }
                let is_within = every.iter().all(|[top, bottom]| y > top + 1.0 && y < bottom - 1.0);
                let is_beyond = every.iter().all(|[top, bottom]| y < top - 1.0 || y > bottom + 1.0);
                if is_within || is_beyond {
                    let expected = if is_within && value > 0.0 { band } else { field };
                    assert_eq!(pixels.at([x, y]), expected, "{value} {depth}: {x} {y}");
                    within += usize::from(is_within);
                    beyond += usize::from(is_beyond);
                }
            }
        }
        // Both scalings have the two keys go apart.
        assert_eq!(within > 50, value + depth > 0.0, "{within}");
        assert!(beyond > 1_000, "{beyond}");
    }
}

/// The value of a parameter, among all those that there are, at which a point lies the nearest to a place along an axis: of
/// several the one that is the nearest to its own.
fn nearest(
    part: &Part,
    axes: Axes,
    is_pitch: bool,
    (own, point): (PartParameter, usize),
    along: usize,
    to: f64,
) -> f64 {
    let (mut part, there) = (part.clone(), part.value(own).unwrap());
    let every = (0..=99u8).map(|value| {
        assert!(part.set_value(own, f64::from(value)));
        let at = axes.beyond(points(&part, is_pitch)[point]);
        (f64::from(value), (at[along] - to).abs())
    });
    let every: Vec<(f64, f64)> = every.collect();
    let least = every
        .iter()
        .fold(f64::INFINITY, |least, (_, away)| least.at_most(*away));
    let near = every
        .into_iter()
        .filter(|(_, away)| *away <= least + 1e-9)
        .map(|(value, _)| value);
    near.min_by(|one, other| (one - there).abs().total_cmp(&(other - there).abs()))
        .unwrap()
}

#[test]
fn a_point_goes_to_where_the_pointer_takes_it() {
    let mut draw = draws();
    let [mut both, mut low] = [0; 2];
    for n in 0..60 {
        let (plugin, is_pitch) = (Plugin::new(), n % 2 == 0);
        let values = drawn_values(&mut draw, is_pitch);
        let mut drawn = editor(&plugin, drawn_level(&mut draw, is_pitch), values);
        let mut own = part(&plugin);
        let (before, axes) = (own.clone(), axes(&mut drawn, &own, is_pitch));
        let every = points(&own, is_pitch);
        let point = usize::try_from(drawn::pixels((3.99 * draw()).floor())).unwrap();
        let from = axes.at(every[point]);
        let near = [draw(), draw()].map(|share| (share - 0.5) * 12.0);
        let near = [from[0] + near[0], from[1] + near[1]];
        // The nearest one is the one that is taken, and of those that lie at one place the last.
        let far = |other: [f64; 2]| {
            let [across, down] = [0, 1].map(|n| axes.at(other)[n] - near[n]);
            across.mul_add(across, down * down)
        };
        let taken = |one: usize, other: usize| {
            if far(every[other]) <= far(every[one]) {
                other
            } else {
                one
            }
        };
        let is_taken = (0..every.len()).reduce(taken) == Some(point);
        let way = [draw(), draw()].map(|share| (share - 0.5) * 140.0);
        let length = way[0].hypot(way[1]);
        if !is_taken || length < 20.0 {
            continue;
        }
        let [level, rate] = ["level", "rate"].map(|name| of(is_pitch, name, point));
        // Taken somewhere near it, it goes as far as the pointer: but for the first three pixels, and along an axis only once
        // the pointer has gone four, from then on also back to where it was.
        drawn.press(near, NONE);
        let mut goes = [false; 2];
        for share in [0.3, 0.7, 1.0, 3.5 / length] {
            drawn.go([0, 1].map(|n| share.mul_add(way[n], near[n])));
            let gone = way.map(|way| (share - 3.0 / length) * way);
            for (axis, parameter) in [(1, level), (0, rate)] {
                goes[axis] |= gone[axis].abs() >= 4.0;
                if goes[axis] {
                    let to = from[axis] + gone[axis];
                    let value = nearest(&own, axes, is_pitch, (parameter, point), axis, to);
                    assert!(own.set_value(parameter, value));
                    low += usize::from(axis == 1 && to > axes.0[1] + axes.0[3]);
                }
            }
            let after = part(&plugin);
            for parameter in [level, rate] {
                assert_eq!(
                    after.value(parameter),
                    own.value(parameter),
                    "{n}, {parameter:?} {share}"
                );
            }
            // It lies there on the axes that there were.
            let there = axes.at(points(&own, is_pitch)[point]);
            assert!(has(&mut drawn, there, true, is_pitch), "{n}: {there:?}");
        }
        drawn.go([0, 1].map(|n| near[n] + way[n]));
        // Which are others only once it is let go.
        drawn.release([1.0, 1.0]);
        drawn.go([1.0, 1.0]);
        let after = part(&plugin);
        let axes = self::axes(&mut drawn, &after, is_pitch);
        let there = points(&after, is_pitch)[point];
        assert!(has(&mut drawn, axes.at(there), false, is_pitch), "{n}: {there:?}");
        // One movement for each parameter that is another now, or was for a while.
        let told = moved(&plugin);
        for parameter in [level, rate] {
            let own = Parameter::Part(0, parameter);
            assert!(told.contains(&own) || after.value(parameter) == before.value(parameter));
        }
        assert!(told.len() <= goes.iter().filter(|goes| **goes).count());
        both += usize::from(told.len() == 2);
    }
    assert!(both > 12 && low > 5, "{both} {low}");
}

#[test]
fn a_point_goes_along_an_axis_once_the_pointer_does() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin, Some(99.0), SLOW);
    let part_of = |plugin: &Plugin| part(plugin);
    let before = part_of(&plugin);
    let axes = axes(&mut drawn, &before, false);
    let from = axes.at(points(&before, false)[1]);
    let [level, rate] = ["level", "rate"].map(|name| Parameter::Part(0, of(false, name, 1)));
    // Down alone, and to the right alone, though the pointer trembles across.
    for (way, own) in [([2.0, 30.0], level), ([-40.0, 3.0], rate)] {
        let at = axes.at(points(&part_of(&plugin), false)[1]);
        drawn.press(at, NONE);
        drawn.go([at[0] + way[0], at[1] + way[1]]);
        drawn.release([at[0] + way[0], at[1] + way[1]]);
        assert_eq!(moved(&plugin), [own]);
    }
    // With Shift by tenths of a step, a tenth as far as the pointer.
    plugin.load(state_of(&before).as_bytes()).unwrap();
    drawn.show(0);
    drawn.press(from, SHIFT);
    drawn.point(Pointer::Moved([from[0], from[1] + 23.0], SHIFT));
    let value = plugin.value(level).unwrap();
    assert!(((10.0 * value).round() - 10.0 * value).abs() < 1e-9, "{value}");
    let down = axes.at(points(&part_of(&plugin), false)[1])[1] - from[1];
    assert!((down - 2.0).abs() < 0.08, "{value}: {down}");
    drawn.release(from);
    // A click takes it nowhere.
    told(&plugin);
    let value = plugin.value(level);
    drawn.click(from);
    assert_eq!((told(&plugin), plugin.value(level)), (vec![], value));
}

/// The state of a part.
fn state_of(part: &Part) -> String {
    let mut state = State::new();
    state.parts_mut()[0].clone_from(part);
    state::write(&state)
}

#[test]
fn a_point_of_a_patch_that_goes_is_held_no_more() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin, Some(99.0), SLOW);
    plugin.activate(48_000.0).unwrap();
    let own = part(&plugin);
    let axes = axes(&mut drawn, &own, false);
    let from = axes.at(points(&own, false)[1]);
    let level = Parameter::Part(0, of(false, "level", 1));
    // Whether it has gone anywhere by then or not.
    for (far, is_state) in [20.0, 5.0].into_iter().flat_map(|far| [(far, true), (far, false)]) {
        drawn.press(from, NONE);
        drawn.go([from[0], from[1] + far]);
        assert_eq!(plugin.value(level) != Some(80.0), far > 10.0);
        drawn::bring(&plugin, &own.patch.voice, is_state);
        drawn.show(0);
        drawn.go([from[0], from[1] + 40.0]);
        drawn.go([from[0] + 30.0, from[1] + 50.0]);
        drawn.release([1.0, 1.0]);
        assert_eq!(plugin.value(level), Some(80.0));
    }
}

#[test]
fn points_at_one_place_are_one_of_which_the_last_is_taken() {
    let plugin = Plugin::new();
    // The pitch that holds still has three of them where the key is pressed.
    let mut drawn = editor(&plugin, None, [99.0, 99.0, 99.0, 99.0, 50.0, 50.0, 50.0, 50.0]);
    let own = part(&plugin);
    let axes = axes(&mut drawn, &own, true);
    assert_eq!(axes.2, [-100.0, 100.0]);
    let at = axes.at([0.0, 0.0]);
    assert!(has(&mut drawn, at, false, true));
    let disc = drawn.shapes_of(|paint| paint.disc(at, 3.5, Theme::membrane().accent));
    let shapes = drawn.show(0).0;
    assert_eq!(shapes.iter().filter(|shape| **shape == disc[0]).count(), 1);
    drawn.press(at, NONE);
    drawn.go([at[0], at[1] - 20.0]);
    drawn.release([at[0], at[1] - 20.0]);
    assert_eq!(moved(&plugin), [Parameter::Part(0, of(true, "level", 2))]);
}

#[test]
fn a_wheel_over_a_plot_moves_the_sections() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin, Some(99.0), SLOW);
    let own = part(&plugin);
    let axes = axes(&mut drawn, &own, false);
    let middle = [axes.0[0] + 200.0, axes.0[1] + 70.0];
    for at in [middle, axes.at(points(&own, false)[1])] {
        let still = plot(&mut drawn);
        drawn.go(at);
        drawn.turn(at, -1.0);
        assert_eq!(plot(&mut drawn)[1], still[1] - 48.0);
        drawn.go(GROUND);
        drawn.turn(GROUND, 100.0);
        assert_eq!(plot(&mut drawn), still);
    }
    assert_eq!(told(&plugin), []);
}

#[test]
fn what_a_point_does_is_said_beside_the_title() {
    for (is_pitch, values) in [(false, SLOW), (true, [60.0, 50.0, 45.0, 50.0, 60.0, 45.0, 50.0, 42.0])] {
        let plugin = Plugin::new();
        let mut drawn = editor(&plugin, (!is_pitch).then_some(75.0), values);
        let own = part(&plugin);
        let axes = axes(&mut drawn, &own, is_pitch);
        let says = |drawn: &mut Drawn, words: &str| {
            drawn.has(|paint| {
                let style = paint.beside(Face::Mono, 11.0);
                paint.cut_before(style, [axes.0[0] - 8.0 + 312.0, axes.0[1] - 20.0, 200.0], words);
            })
        };
        assert!(says(&mut drawn, "key off after 1 s"));
        // How long the segment to it takes, from a release on for the last one, and the level toward which that goes.
        let [held, released] = courses(&own, is_pitch, 69.0);
        for (n, at) in (0u8..).zip(points(&own, is_pitch)) {
            let course = if n < 3 { &held } else { &released };
            let [from, end] = course.segment(n).unwrap();
            let unit = if is_pitch { Unit::Cent } else { Unit::Decibel };
            let words = &format!("{}  {}", Unit::Second.text(end - from), unit.text(course.target(n)));
            drawn.go(axes.at(at));
            assert!(says(&mut drawn, words), "{words}");
            // Also while it is held and the pointer is elsewhere.
            drawn.press(axes.at(at), NONE);
            assert!(says(&mut drawn, words) && has(&mut drawn, axes.at(at), true, is_pitch));
            drawn.release([1.0, 1.0]);
            drawn.go([1.0, 1.0]);
            assert!(says(&mut drawn, "key off after 1 s"));
        }
    }
}

#[test]
fn the_key_is_let_go_and_the_time_lies_as_the_user_says() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin, Some(75.0), SLOW);
    let [left, top, wide, high] = plot(&mut drawn);
    let (mut own, hue) = (part(&plugin), Theme::membrane().operators[2]);
    let third = |part: &Part| courses(part, false, 69.0)[0].segment(2).unwrap()[1];
    let sustained = third(&own);
    // With a third segment that never ends there is no such time.
    let mut endless = own.clone();
    assert!(endless.set_value(of(false, "rate", 2), -1e5) && third(&endless).is_infinite());
    for (until, axis, is_endless, expected) in [
        (Some(0.25), Axis::Root, false, 0.25),
        (Some(0.0), Axis::Linear, false, 0.0),
        (None, Axis::Root, false, sustained),
        (None, Axis::Linear, false, sustained),
        (Some(700.0), Axis::Linear, false, 700.0),
        (None, Axis::Root, true, 1.0),
    ] {
        if is_endless {
            own = endless.clone();
            let mut state = State::new();
            state.parts_mut()[0] = own.clone();
            plugin.load(state::write(&state).as_bytes()).unwrap();
        }
        drawn.look.settings.times = Times {
            until: Until(until),
            axis,
        };
        drawn.show(0);
        let [held, _] = courses(&own, false, 69.0);
        let released = held.released(expected);
        let last = released.target(3).at_least(-96.0);
        let every = [
            held.end(0),
            held.end(1),
            held.arrival(2, held.target(2)).map(|time| [time, held.target(2)]),
            released.arrival(3, last).map(|time| [time, last]),
        ];
        let every: Vec<[f64; 2]> = every
            .into_iter()
            .flatten()
            .filter(|[time, _]| time.is_finite())
            .collect();
        assert_eq!(every.len(), if is_endless { 3 } else { 4 });
        let end = end_of(&[&every[..], &[[expected, 0.0]]].concat());
        let x = |time: f64| {
            let share = time / end;
            wide.mul_add(if axis == Axis::Root { share.sqrt() } else { share }, left)
        };
        for [time, level] in every {
            let at = [x(time), (level / -96.0).mul_add(high, top)];
            assert!(drawn.has_point(at, false, hue), "{until:?} {axis:?}: {time} of {end}");
        }
        assert!(drawn.has(|paint| paint.solid([x(expected) - 0.5, top, 1.0, 3.0], paint.theme.text_secondary)));
    }
    // Whatever goes beyond is as good as for ever.
    let mut of = |until: f64| {
        drawn.look.settings.times.until = Until(Some(until));
        drawn.show(0).0
    };
    let longest = of(1e18);
    assert!([1e19, 1e300, f64::MAX].into_iter().all(|until| of(until) == longest) && of(1e17) != longest);
    // It is said beside the title.
    for (until, words) in [(0.25, "key off after 250 ms"), (7.0, "key off after 7 s")] {
        drawn.look.settings.times.until = Until(Some(until));
        assert!(drawn.has(|paint| {
            let style = paint.beside(Face::Mono, 11.0);
            paint.cut_before(style, [left - 8.0 + 312.0, top - 20.0, 200.0], words);
        }));
    }
}

#[test]
fn a_peak_between_two_pixels_is_drawn_as_high_as_it_is() {
    let mut seen = 0;
    // An attack and a fall within some milliseconds, beside a rise of minutes.
    for (rise, slow) in (70..=99u8).flat_map(|rise| (0..8u8).map(move |slow| (rise, slow))) {
        let values = [f64::from(rise), 99.0, f64::from(slow), 60.0, 99.0, 0.0, 99.0, 0.0];
        let mut part = Part::initial(true);
        for (n, value) in values.into_iter().enumerate() {
            assert!(part.set_value(of(false, if n < 4 { "rate" } else { "level" }, n % 4), value));
        }
        assert!(part.set_value(named("voice.op3.output_level"), 99.0));
        // Where the curve is some pixels lower at each of the two halves of a pixel beside its peak.
        let axes = Axes([882.0, 315.0, 296.0, 87.0], end_of(&points(&part, false)), [-96.0, 0.0]);
        let ([held, _], top) = (courses(&part, false, 69.0), axes.at(points(&part, false)[0]));
        let half = (2.0 * top[0]).floor() / 2.0;
        let lower = [half, half + 0.5].map(|x| {
            let time = axes.1 * ((x - axes.0[0]) / axes.0[2]).powi(2);
            axes.at([time, held.at(time)])[1] - top[1]
        });
        if lower[0].at_most(lower[1]) < 5.5 {
            continue;
        }
        let plugin = Plugin::new();
        let mut drawn = editor(&plugin, Some(99.0), values);
        assert_eq!(plot(&mut drawn), axes.0);
        // Right below its point, whose disc hides the peak itself.
        let (pixels, row) = (drawn.picture(), top[1] + 4.5);
        let near = [-1.0, 0.0, 1.0].map(|across| pixels.at([top[0] + across, row]));
        assert!(
            near.into_iter().any(|colour| is_like(colour, colours()[0])),
            "{rise} {slow}: {near:x?}"
        );
        seen += 1;
    }
    assert!(seen > 2, "{seen}");
}

/// The place of a plot by itself.
const ALONE: [f64; 4] = [100.0, 60.0, 312.0, 112.0];

#[test]
fn whatever_the_values_are_a_plot_lies_within_its_place() {
    let mut draw = draws();
    let wild = [-1e300, -40.0, -1.0, 0.0, 0.5, 20.0, 50.0, 99.0, 120.0, 1e300];
    for n in 0..600 {
        let whose = [Whose::Pitch, Whose::Operator(2), Whose::Keys(2), Whose::Wave][n % 4];
        let (mut part, is_pitch) = (Part::initial(true), whose == Whose::Pitch);
        let values =
            [0, 1, 2, 3, 4, 5, 6, 7].map(|_| wild[usize::try_from(drawn::pixels((9.99 * draw()).floor())).unwrap()]);
        for (n, value) in values.into_iter().enumerate() {
            assert!(part.set_value(of(is_pitch, if n < 4 { "rate" } else { "level" }, n % 4), value));
        }
        assert!(part.set_value(named("voice.op3.output_level"), values[0]));
        assert!(part.set_value(named("voice.op3.rate_scaling"), values[5]));
        for (name, value) in [("break_point", 1), ("left_depth", 2), ("right_depth", 3)] {
            assert!(part.set_value(named(&format!("voice.op3.{name}")), values[value]));
        }
        for name in ["left_curve", "right_curve"] {
            assert!(part.set_value(named(&format!("voice.op3.{name}")), (3.99 * draw()).floor()));
        }
        for (name, value) in [
            ("speed", values[6]),
            ("delay", values[7]),
            ("wave", (5.99 * draw()).floor()),
        ] {
            assert!(part.set_value(named(&format!("voice.lfo.{name}")), value));
        }
        for scale in [1.0, 1.25, 2.0] {
            let grid = Grid(scale);
            let [left, top, wide, high] = ALONE;
            let [sides, rows] = [[left, left + wide], [top, top + high]].map(|ends| ends.map(|end| grid.edge(end)));
            let mut marks = 0;
            for shape in Alone::new(&part, scale, |fields| plot::draw(fields, ALONE, whose)).shapes {
                let bounds = shape.bounds();
                let lies = |rows: [i32; 2]| rows[0] <= bounds.top && bounds.bottom <= rows[1];
                // What it says lies beside its title, above it.
                let title = [grid.edge(top - 24.0), rows[0]];
                assert!(
                    sides[0] <= bounds.left && bounds.right <= sides[1],
                    "{values:?} {bounds:?}"
                );
                assert!(lies(rows) || lies(title), "{values:?} {bounds:?}");
                // The marks of the time, of which there is one at the least, or the names of the keys.
                marks += usize::from(bounds.top > grid.edge(top + high - 16.0) && bounds.bottom < rows[1] - 1);
            }
            assert!(marks > 0, "{values:?}");
        }
    }
}

#[test]
fn an_axis_goes_on_until_the_key_is_let_go() {
    let plugin = Plugin::new();
    // All of it is over by then, and the release never is.
    let mut drawn = editor(&plugin, Some(99.0), [99.0, 99.0, 99.0, -1e300, 99.0, 90.0, 80.0, 0.0]);
    let axes = Axes(plot(&mut drawn), 1.0, [-96.0, 0.0]);
    let shapes = drawn.show(0).0;
    for time in [0.05, 0.2, 0.5, 1.0] {
        let [left, top] = axes.at([time, 0.0]).map(|side| Grid(1.0).edge(side));
        let is_line =
            |own: Rect| (own.left, own.top, own.right - own.left) == (left, top, 1) && own.bottom - own.top > 80;
        assert!(shapes.iter().map(Shape::bounds).any(is_line), "{time}");
    }
}

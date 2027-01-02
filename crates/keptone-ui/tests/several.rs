// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Several operators that are selected at once (docs/UI.md §2.2): how they come to be, what is shown of them, and what a
//! user does to the values of all of them.

mod drawn;

use drawn::{Drawn, codes, courses, end_of, is_like, moved, points};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Key, Modifiers};
use keptone_render::scene::{Rect, Shape};
use keptone_ui::canvas::{self, Marks};
use keptone_ui::meaning::Terms;
use keptone_ui::overview::{SIZE, places_of};
use keptone_ui::paint::Style;
use keptone_ui::plot::{self, Whose};
use keptone_ui::table;
use keptone_ui::text::Face;
use keptone_ui::theme::Theme;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };

/// The output level in the inspector of a window as it opens, FINE above it, and the first rate and the first level of the
/// envelope below it.
const OUTPUT: [f64; 2] = [950.0, 245.0];
const FINE: [f64; 2] = [1_020.0, 160.0];
const RATE: [f64; 2] = [900.0, 445.0];

/// The output levels of the operators.
const LEVELS: [f64; 6] = [99.0, 40.0, 70.0, 96.0, 70.0, 5.0];

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

fn own(operator: usize, name: &str) -> Parameter {
    Parameter::Part(0, named(&format!("voice.op{operator}.{name}")))
}

fn part() -> Part {
    let mut part = Part::initial(true);
    part.patch.voice.algorithm = Algorithm::new(18).unwrap();
    for (operator, level) in (1..=6).zip(LEVELS) {
        assert!(part.set_value(named(&format!("voice.op{operator}.output_level")), level));
    }
    part
}

/// A plugin with that part twice, and an editor.
fn editor() -> (Plugin, Drawn) {
    let mut state = State::new();
    for each in state.parts_mut() {
        each.clone_from(&part());
    }
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// Where each operator's node lies.
fn places() -> Vec<[f64; 4]> {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let mut nodes = Vec::new();
    drop(drawn::Alone::new(&part(), 1.0, |fields| {
        nodes = canvas::draw(
            fields.paint,
            places_of(SIZE, true).0,
            &part(),
            Some(&terms),
            Marks::default(),
        )
        .nodes;
    }));
    nodes
}

/// The middle of each of them.
fn nodes() -> Vec<[f64; 2]> {
    let middle = |[left, top, wide, high]: [f64; 4]| [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)];
    places().into_iter().map(middle).collect()
}

/// Clicks on nodes, by their operators' numbers: the first with no key held, the others with one.
fn select(drawn: &mut Drawn, operators: &[usize]) {
    for (n, operator) in operators.iter().enumerate() {
        let at = nodes()[operator - 1];
        drawn.press(at, if n == 0 { NONE } else { SHIFT });
        drawn.release(at);
    }
    drawn.go([1.0, 1.0]);
}

/// Whether the inspector's head has a title.
fn is_titled(drawn: &mut Drawn, title: &str) -> bool {
    drawn.has(|paint| {
        let from = if title.starts_with("Operator") { 894.0 } else { 874.0 };
        let style = paint.style(Face::SansBold, 14.0);
        paint.words(style, [from, 80.0], title);
    })
}

/// Which rows of the table stand out, and with them their nodes.
fn selected(drawn: &mut Drawn) -> Vec<usize> {
    let [_, top, wide, _] = places_of(SIZE, true).1.unwrap();
    let is_so = |drawn: &mut Drawn, operator: u8| {
        drawn.has(|paint| {
            let row = [0.0, 24.0f64.mul_add(f64::from(operator), top), wide, 24.0];
            paint.solid(row, paint.theme.row_selected);
        })
    };
    let rows: Vec<usize> = (1..=6u8)
        .filter(|operator| is_so(drawn, *operator))
        .map(usize::from)
        .collect();
    let (picture, [accent]) = (drawn.picture(), codes(|theme| [theme.accent]));
    let rims = (1..=6).zip(places()).filter(|(_, [left, top, wide, _])| {
        let above = [0.25f64.mul_add(*wide, *left), top + 1.0];
        is_like(picture.at(above), accent)
    });
    assert_eq!(rims.map(|(operator, _)| operator).collect::<Vec<usize>>(), rows);
    rows
}

/// A cell of the table.
fn cell(name: &str, operator: u8) -> [f64; 2] {
    let [left, top, wide, _] = places_of(SIZE, true).1.unwrap();
    let column = table::columns(left, wide)
        .into_iter()
        .find(|own| own.0 == name)
        .unwrap();
    [column.1[0] + 8.0, 24.0f64.mul_add(f64::from(operator), top + 12.0)]
}

fn values(plugin: &Plugin, name: &str) -> Vec<f64> {
    (1..=6)
        .map(|operator| plugin.value(own(operator, name)).unwrap())
        .collect()
}

#[test]
fn clicks_with_a_key_held_select_one_more_or_one_less() {
    let (plugin, mut drawn) = editor();
    let nodes = nodes();
    let click = |drawn: &mut Drawn, at: [f64; 2], keys: Modifiers| {
        drawn.press(at, keys);
        drawn.release(at);
        drawn.go([1.0, 1.0]);
        selected(drawn)
    };
    assert_eq!(click(&mut drawn, nodes[2], NONE), [3]);
    assert!(is_titled(&mut drawn, "Operator 3"));
    assert_eq!(click(&mut drawn, nodes[4], SHIFT), [3, 5]);
    assert_eq!(click(&mut drawn, nodes[0], CONTROL), [1, 3, 5]);
    assert!(is_titled(&mut drawn, "Operators 1, 3, 5"));
    // A row does what a node does.
    assert_eq!(click(&mut drawn, cell("Role", 5), SHIFT), [1, 3]);
    assert_eq!(click(&mut drawn, nodes[0], SHIFT), [3]);
    assert!(is_titled(&mut drawn, "Operator 3"));
    assert_eq!(click(&mut drawn, nodes[2], CONTROL), []);
    assert!(is_titled(&mut drawn, "Patch"));
    // One without a key is selected alone, and the canvas has none.
    assert_eq!(click(&mut drawn, nodes[1], SHIFT), [2]);
    assert_eq!(click(&mut drawn, nodes[3], SHIFT), [2, 4]);
    assert_eq!(click(&mut drawn, nodes[1], NONE), [2]);
    assert_eq!(click(&mut drawn, nodes[3], SHIFT), [2, 4]);
    assert_eq!(click(&mut drawn, drawn::CANVAS, SHIFT), []);
    // The names of the columns have all of them.
    assert_eq!(click(&mut drawn, nodes[1], NONE), [2]);
    assert_eq!(click(&mut drawn, cell("Level", 0), NONE), [1, 2, 3, 4, 5, 6]);
    assert!(is_titled(&mut drawn, "Operators 1, 2, 3, 4, 5, 6"));
    // They stand out where the pointer is over them.
    let [left, top] = cell("Level", 0);
    let stands_out = |drawn: &mut Drawn| {
        drawn.has(|paint| {
            let colour = paint.theme.text;
            let style = Style {
                colour,
                ..paint.label()
            };
            paint.words(style, [left - 8.0, top + 4.0], "LEVEL");
        })
    };
    assert!(!stands_out(&mut drawn));
    drawn.go([left, top]);
    assert!(stands_out(&mut drawn));
    // Each part has its own.
    let parts = [[170.0, 25.0], [197.0, 25.0]];
    assert_eq!(click(&mut drawn, parts[1], NONE), []);
    assert_eq!(click(&mut drawn, nodes[4], NONE), [5]);
    assert_eq!(click(&mut drawn, parts[0], NONE), [1, 2, 3, 4, 5, 6]);
    assert_eq!(click(&mut drawn, nodes[2], NONE), [3]);
    assert_eq!(click(&mut drawn, parts[1], NONE), [5]);
    assert_eq!(moved(&plugin), []);
}

#[test]
fn a_field_says_whether_they_have_the_same() {
    let (_, mut drawn) = editor();
    let says = |drawn: &mut Drawn, words: &str, line: [f64; 2]| {
        drawn.has(|paint| {
            let style = paint.style(Face::Mono, 15.0);
            paint.cut(style, [883.0, 258.0, 200.0], words);
            paint.solid(
                [883.0 + line[0] * 294.0, 265.0, (line[1] - line[0]) * 294.0, 2.0],
                paint.theme.accent,
            );
        })
    };
    // Operator 5 has the same level as 3, operator 2 another one. The one that was selected last is shown.
    select(&mut drawn, &[1, 5]);
    let accent = |from: f64, to: f64| [from / 99.0, to / 99.0];
    assert!(says(&mut drawn, "\u{2014}", accent(70.0, 99.0)));
    select(&mut drawn, &[3, 2]);
    // Its level has less room beside the feedback, which operator 3 alone gives.
    let (_, mut drawn) = editor();
    select(&mut drawn, &[2, 5, 4]);
    assert!(says(&mut drawn, "\u{2014}", accent(40.0, 96.0)));
}

#[test]
fn a_drag_takes_them_all_as_far_each_within_its_scale() {
    let (plugin, mut drawn) = editor();
    select(&mut drawn, &[4, 6, 2]);
    drawn.press(OUTPUT, NONE);
    // Two pixels for a step: up by 10.
    drawn.go([OUTPUT[0], OUTPUT[1] - 23.0]);
    assert_eq!(values(&plugin, "output_level"), [99.0, 50.0, 70.0, 99.0, 70.0, 15.0]);
    // On to 25 more, of which one has no room; and back again to where they were.
    drawn.go([OUTPUT[0], OUTPUT[1] - 53.0]);
    assert_eq!(values(&plugin, "output_level"), [99.0, 65.0, 70.0, 99.0, 70.0, 30.0]);
    drawn.go([OUTPUT[0], OUTPUT[1] - 3.0]);
    assert_eq!(values(&plugin, "output_level"), LEVELS);
    drawn.go([OUTPUT[0], OUTPUT[1] + 17.0]);
    assert_eq!(values(&plugin, "output_level"), [99.0, 30.0, 70.0, 86.0, 70.0, 0.0]);
    drawn.release([1.0, 1.0]);
    let mut told = moved(&plugin);
    told.sort_by_key(|parameter| parameter.id().bits());
    let mut expected = [2, 4, 6].map(|operator| own(operator, "output_level"));
    expected.sort_by_key(|parameter| parameter.id().bits());
    assert_eq!(told, expected);
}

#[test]
fn a_wheel_turns_them_all_and_what_is_written_is_for_all_of_them() {
    let (plugin, mut drawn) = editor();
    select(&mut drawn, &[3, 2]);
    drawn.go(OUTPUT);
    drawn.turn(OUTPUT, 3.0);
    assert_eq!(values(&plugin, "output_level"), [99.0, 43.0, 73.0, 96.0, 70.0, 5.0]);
    // Of a scale's end all have the same, and going back each has its own again.
    drawn.click(OUTPUT);
    drawn.key(Key::Home, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 0.0, 0.0, 96.0, 70.0, 5.0]);
    drawn.key(Key::End, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 99.0, 99.0, 96.0, 70.0, 5.0]);
    drawn.key(Key::Down, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 98.0, 98.0, 96.0, 70.0, 5.0]);
    drawn.key(Key::Escape, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 43.0, 73.0, 96.0, 70.0, 5.0]);
    drawn.click(OUTPUT);
    drawn.write("81");
    drawn.key(Key::Enter, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 81.0, 81.0, 96.0, 70.0, 5.0]);
    let mut told = moved(&plugin);
    told.sort_by_key(|parameter| parameter.id().bits());
    assert_eq!(told, [own(3, "output_level"), own(2, "output_level")]);
    // With Control held a click gives each what it has at first.
    drawn.press(FINE, CONTROL);
    drawn.release(FINE);
    assert_eq!(moved(&plugin), []);
    drawn.go(FINE);
    drawn.turn(FINE, 5.0);
    assert_eq!(values(&plugin, "fine"), [0.0, 5.0, 5.0, 0.0, 0.0, 0.0]);
    drawn.press(FINE, CONTROL);
    drawn.release(FINE);
    assert_eq!(values(&plugin, "fine"), [0.0; 6]);
    // Which is another one for operator 1 than for the others.
    let (plugin, mut drawn) = editor();
    let output = Part::initial(true)
        .patch
        .voice
        .operators
        .map(|own| own.output_level.get());
    assert_eq!(output, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    select(&mut drawn, &[1]);
    drawn.go(OUTPUT);
    drawn.turn(OUTPUT, -9.0);
    assert_eq!(values(&plugin, "output_level"), [90.0, 40.0, 70.0, 96.0, 70.0, 5.0]);
    select(&mut drawn, &[4, 1, 5]);
    drawn.press(OUTPUT, CONTROL);
    drawn.release(OUTPUT);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 70.0, 0.0, 0.0, 5.0]);
}

#[test]
fn values_far_beyond_their_scales_go_nowhere() {
    let mut state = State::new();
    let mut wild = part();
    // One of them has more decimals than anybody needs.
    let own_level = 300.0 + 1.0 / 3.0;
    for (operator, level) in [(2, 1e300), (3, -1e300), (4, own_level)] {
        assert!(wild.set_value(named(&format!("voice.op{operator}.output_level")), level));
    }
    state.parts_mut()[0].clone_from(&wild);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    select(&mut drawn, &[2, 3, 4, 5]);
    // The pointer takes operator 5 down, and with it the one that is within a difference's reach.
    drawn.press(OUTPUT, NONE);
    drawn.go([OUTPUT[0], OUTPUT[1] + 23.0]);
    let lower = [99.0, 1e300, -1e300, 290.333_333_333, 60.0, 5.0];
    assert_eq!(values(&plugin, "output_level"), lower);
    // Upwards one that lies above its scale already stays where it is, and so it does with the pointer where it began.
    for (down, level) in [(-3.0, 73.0), (3.0, 70.0)] {
        drawn.go([OUTPUT[0], OUTPUT[1] + down]);
        let expected = [99.0, 1e300, -1e300, own_level, level, 5.0];
        assert_eq!(values(&plugin, "output_level"), expected, "{down}");
    }
    drawn.release([1.0, 1.0]);
}

/// How many letters a field of that size has at its lower right, where it says what its value does, with operators 2 and 3
/// selected and these values of theirs.
fn says(name: &str, [wide, high]: [f64; 2], values: [f64; 2]) -> usize {
    let mut part = part();
    for (operator, value) in [2, 3].into_iter().zip(values) {
        assert!(part.set_value(named(&format!("voice.op{operator}.{name}")), value));
    }
    let own = drawn::Alone::new(&part, 1.0, |fields| {
        fields.selected = &[1, 2];
        fields.value([0.0, 0.0, wide, high], "", named(&format!("voice.op3.{name}")));
    });
    let bounds = own.shapes.iter().map(Shape::bounds);
    let is_there = |own: &Rect| own.left > 28 && own.top > 20 && f64::from(own.bottom) < high - 8.0;
    bounds.filter(is_there).count()
}

#[test]
fn a_field_says_what_a_value_does_only_where_all_have_it() {
    for (name, size) in [("output_level", [142.0, 54.0]), ("eg.rate.2", [73.0, 44.0])] {
        let of = |values: [f64; 2]| says(name, size, values);
        assert!(of([50.0, 50.0]) > 3, "{name}");
        assert_eq!([of([40.0, 50.0]), of([60.0, 50.0])], [0, 0], "{name}");
    }
}

#[test]
fn a_button_is_pressed_for_all_of_them() {
    let (plugin, mut drawn) = editor();
    // One of them is off: the button is so as well, and has both on, and only then both off.
    drawn.click(cell("On", 5));
    assert_eq!(values(&plugin, "on"), [1.0, 1.0, 1.0, 1.0, 0.0, 1.0]);
    let stands_out = |drawn: &mut Drawn, place: [f64; 4]| {
        drawn.go([1.0, 1.0]);
        drawn.has(|paint| paint.boxed(place, paint.theme.accent, paint.theme.accent))
    };
    let lamp = [1_092.0, 63.0, 34.0, 24.0];
    select(&mut drawn, &[5, 1]);
    assert!(!stands_out(&mut drawn, lamp));
    let (switch, fixed) = ([1_110.0, 75.0], [1_160.0, 114.0]);
    for is_on in [1.0, 0.0, 1.0] {
        drawn.click(switch);
        assert_eq!(values(&plugin, "on"), [is_on, 1.0, 1.0, 1.0, is_on, 1.0]);
        assert_eq!(stands_out(&mut drawn, lamp), is_on > 0.0);
    }
    drawn.click(cell("On", 5));
    assert_eq!(values(&plugin, "on"), [0.0, 1.0, 1.0, 1.0, 0.0, 1.0]);
    // The same where the one that is off is the one whose values are shown.
    let (other, mut second) = editor();
    second.click(cell("On", 5));
    select(&mut second, &[1, 5]);
    second.click(switch);
    assert_eq!(values(&other, "on"), [1.0; 6]);
    drawn.click(fixed);
    assert_eq!(values(&plugin, "mode"), [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    // Where they have not the same mode, neither of its buttons is what they have.
    drawn.click(drawn::CANVAS);
    select(&mut drawn, &[2, 1]);
    let modes = |drawn: &mut Drawn| [1_074.0, 1_130.0].map(|left| stands_out(drawn, [left, 102.0, 56.0, 24.0]));
    assert_eq!(modes(&mut drawn), [false; 2]);
    drawn.click(fixed);
    assert_eq!(modes(&mut drawn), [false, true]);
    assert_eq!(values(&plugin, "mode"), [1.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
}

#[test]
fn a_cell_of_the_table_moves_the_selected_ones_with_its_own() {
    let (plugin, mut drawn) = editor();
    let turn = |drawn: &mut Drawn, operator: u8| {
        drawn.go(cell("Level", operator));
        drawn.turn(cell("Level", operator), -2.0);
    };
    select(&mut drawn, &[2, 3]);
    turn(&mut drawn, 2);
    assert_eq!(values(&plugin, "output_level"), [99.0, 38.0, 68.0, 96.0, 70.0, 5.0]);
    // One that is not selected goes alone.
    turn(&mut drawn, 5);
    assert_eq!(values(&plugin, "output_level"), [99.0, 38.0, 68.0, 96.0, 68.0, 5.0]);
    drawn.click(cell("Level", 0));
    turn(&mut drawn, 5);
    assert_eq!(values(&plugin, "output_level"), [97.0, 36.0, 66.0, 94.0, 66.0, 3.0]);
}

#[test]
fn the_lines_of_a_plot_lie_behind_the_curves_of_all() {
    // Operator 2 comes to a level at once and stays there, while operator 3, whose plot it is, stays at the highest.
    let mut own_part = part();
    for (name, value) in [("eg.level.2", 60.0), ("eg.level.3", 60.0), ("output_level", 99.0)] {
        assert!(own_part.set_value(named(&format!("voice.op2.{name}")), value));
    }
    let mut state = State::new();
    state.parts_mut()[0].clone_from(&own_part);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    select(&mut drawn, &[2, 3]);
    own_part.patch.voice.operators[2] = own_part.patch.voice.operators[1];
    let level = courses(&own_part, false, 69.0)[0].at(0.5);
    let (picture, hue) = (drawn.picture(), codes(|theme| theme.operators)[1]);
    let row = (level / -96.0).mul_add(87.0, 315.0);
    let along: Vec<bool> = (930..1_080u16)
        .map(|x| is_like(picture.at([f64::from(x), row]), hue))
        .collect();
    assert_eq!(along, vec![true; along.len()]);
}

#[test]
fn a_point_takes_those_of_the_others_along() {
    let mut own_part = part();
    for (operator, level) in [(2, 60.0), (3, 80.0), (5, 90.0)] {
        for (name, value) in [
            ("eg.level.2", level),
            ("eg.rate.2", level - 30.0),
            ("eg.level.3", 10.0),
            ("eg.rate.3", 30.0),
            ("output_level", 99.0),
        ] {
            assert!(own_part.set_value(named(&format!("voice.op{operator}.{name}")), value));
        }
    }
    let mut state = State::new();
    state.parts_mut()[0].clone_from(&own_part);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    select(&mut drawn, &[2, 5, 3]);
    // The second point of operator 3's envelope, whose curve lies above those of the others.
    let every = points(&own_part, false);
    let end = end_of(&every);
    let at = |[time, level]: [f64; 2]| {
        let share = (time / end).at_most(1.0).sqrt();
        [
            share.mul_add(296.0, 882.0),
            (level.at_least(-96.0) / -96.0).mul_add(87.0, 315.0),
        ]
    };
    let (picture, hues) = (drawn.picture(), codes(|theme| theme.operators));
    for (operator, hue) in [(1, hues[1]), (4, hues[4])] {
        let mut other = own_part.clone();
        other.patch.voice.operators[2] = own_part.patch.voice.operators[operator];
        let [held, _] = courses(&other, false, 69.0);
        let is_there = |n: u8| {
            let time = f64::from(n) / 50.0;
            is_like(picture.at(at([time * time, held.at(time * time)])), hue)
        };
        assert!((5..45).filter(|n| is_there(*n)).count() > 15, "{operator}");
    }
    let from = at(every[1]);
    drawn.press(from, NONE);
    drawn.go([from[0], from[1] + 23.0]);
    drawn.release([1.0, 1.0]);
    let level = plugin.value(own(3, "eg.level.2")).unwrap();
    assert!(level < 75.0);
    let levels = values(&plugin, "eg.level.2");
    assert_eq!([levels[1], levels[4]], [60.0 + level - 80.0, 90.0 + level - 80.0]);
    assert_eq!(values(&plugin, "eg.rate.2"), [99.0, 30.0, 50.0, 99.0, 60.0, 99.0]);
    // Its rate alone, by the field.
    drawn.go(RATE);
    drawn.turn(RATE, -4.0);
    assert_eq!(values(&plugin, "eg.rate.1"), [99.0, 95.0, 95.0, 99.0, 95.0, 99.0]);
}

#[test]
fn the_scalings_of_the_others_lie_behind_its_own() {
    let mut part = part();
    for (operator, depth) in [(2, 10.0), (3, 25.0), (4, 40.0), (5, 55.0)] {
        for (name, value) in [
            ("output_level", 90.0),
            ("break_point", 39.0),
            ("left_depth", depth),
            ("right_depth", depth),
        ] {
            assert!(part.set_value(named(&format!("voice.op{operator}.{name}")), value));
        }
    }
    let picture = drawn::Alone::new(&part, 1.0, |fields| {
        fields.selected = &[1, 4, 2];
        plot::draw(fields, [20.0, 20.0, 312.0, 110.0], Whose::Keys(2));
    });
    let picture = picture.picture([400.0, 200.0]);
    // Where the curve of an operator lies at a key; operator 4 is not selected.
    let has = |operator: usize, hue: u32| {
        let is_there = |key: &u8| {
            let key = f64::from(*key);
            let level = drawn::level_at(&part, operator, key);
            let at = [
                3.0f64.mul_add(key - 20.5, 26.0),
                (level.at_least(-96.0) / -96.0).mul_add(71.0, 28.0),
            ];
            is_like(picture.at(at), hue)
        };
        (30..110).filter(is_there).count()
    };
    let hues = codes(|theme| theme.operators);
    let found = [1, 2, 3, 4].map(|own| has(own, hues[own]));
    assert!(
        found[0] > 60 && found[1] > 60 && found[2] < 3 && found[3] > 60,
        "{found:?}"
    );
}

#[test]
fn a_popover_says_for_how_many_more_it_is() {
    let (_, mut drawn) = editor();
    let says = |drawn: &mut Drawn, name: &str| {
        // As high as its field, which has the middle of the popover at its own.
        (60..200u8).any(|top| {
            drawn.has(|paint| {
                let label = paint.label();
                paint.cut(label, [504.0 + 18.0, f64::from(top) + 25.0, 310.0], name);
            })
        })
    };
    select(&mut drawn, &[2, 6, 1]);
    drawn.click(OUTPUT);
    assert!(says(&mut drawn, "OP1 OUTPUT LEVEL +2"));
    drawn.key(Key::Escape, NONE);
    // The names of the columns leave the same one shown.
    select(&mut drawn, &[4]);
    drawn.click(cell("Level", 0));
    drawn.click(OUTPUT);
    assert!(says(&mut drawn, "OP4 OUTPUT LEVEL +5"));
    drawn.key(Key::Escape, NONE);
    // What is the whole patch's is for no more than that.
    select(&mut drawn, &[2, 3]);
    drawn.click([1_120.0, 245.0]);
    assert!(says(&mut drawn, "FEEDBACK"));
    let theme = Theme::membrane();
    assert_eq!(theme.operators.len(), 6);
}

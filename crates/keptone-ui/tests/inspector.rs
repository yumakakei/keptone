// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The inspector (docs/UI.md §4) by what a user does to it with the pointer: every value of a patch is there to be moved,
//! of the operator and of the part that have been gone to.

mod drawn;

use drawn::Drawn;
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_model::id::{Area, Kind, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings};
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Button, Modifiers, Pointer};
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::canvas::{self, Marks};
use keptone_ui::grid::Grid;
use keptone_ui::overview::{LEAST, SIZE, places_of};
use keptone_ui::paint::Paint;
use keptone_ui::text::{Hinting, Text};
use keptone_ui::theme::Theme;
use keptone_ui::words::Language;
use std::collections::BTreeSet;

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// A plugin of so many parts, all of whose numbers lie amid their scales, with an algorithm.
fn plugin(parts: u64, algorithm: u8) -> Plugin {
    let plugin = Plugin::new();
    load(&plugin, parts, algorithm);
    plugin
}

/// Gives a plugin such a state.
fn load(plugin: &Plugin, parts: u64, algorithm: u8) {
    let mut state = State::new();
    let count = settings::number_of("part.count").unwrap();
    assert!(state.set_setting(count, settings::Value::Integer(parts)));
    for part in state.parts_mut() {
        for parameter in PartParameter::all(6).filter(|own| matches!(own.area(), Area::Voice | Area::Function)) {
            if let Kind::Number(most) = parameter.kind() {
                assert!(part.set_value(parameter, (0.5 * most).floor()));
            }
        }
        part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
    }
    plugin.load(state::write(&state).as_bytes()).unwrap();
}

/// Where the operators lie in the graph beside the inspector, or without it.
fn nodes(algorithm: u8, size: [f64; 2], is_open: bool) -> Vec<[f64; 2]> {
    let (mut text, theme) = (Text::new(Hinting::None, Stripes::None), Theme::membrane());
    let mut scene = Scene::new(Rect::new(0, 0, 4_000, 4_000));
    let mut paint = Paint {
        scene: &mut scene,
        text: &mut text,
        theme: &theme,
        grid: Grid(1.0),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    let mut part = Part::initial(true);
    part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
    let (place, _) = places_of(size, is_open);
    let terms = keptone_ui::meaning::Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let laid = canvas::draw(&mut paint, place, &part, Some(&terms), Marks::default());
    laid.nodes
        .into_iter()
        .map(|[left, top, wide, high]| [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)])
        .collect()
}

/// The parameters that the user has moved since this was asked last.
fn moved(plugin: &Plugin) -> Vec<Parameter> {
    let edits = plugin.attend().map_or_else(Vec::new, |attended| attended.edits);
    let begun = edits.iter().filter(|edit| matches!(edit, Edit::Begin(_)));
    begun.map(|edit| edit.parameter()).collect()
}

/// Which parameter a wheel moves at a place of a window at one pixel for each logical one.
fn at(drawn: &mut Drawn, plugin: &Plugin, place: [f64; 2]) -> Option<Parameter> {
    moved(plugin);
    // Upwards, and downwards where it is at its end.
    for up in [1.0, -1.0] {
        drawn.go([1.0, 1.0]);
        drawn.turn(place, up);
        if let Some(parameter) = moved(plugin).pop() {
            return Some(parameter);
        }
    }
    None
}

/// The first field of the first section below the inspector's head: an operator's COARSE, or the patch's feedback.
const FIRST: [f64; 2] = [880.0, 160.0];
/// The ground beside a section's title.
const GROUND: [f64; 2] = [866.0, 100.0];

#[test]
fn every_value_of_a_patch_is_to_be_moved_by_the_pointer() {
    let plugin = plugin(2, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    let none = Modifiers::default();
    let mut found = BTreeSet::new();
    let nodes = nodes(1, SIZE, true);
    for operator in [None].into_iter().chain((0..6).map(Some)) {
        drawn.click(operator.map_or([20.0, 70.0], |operator: usize| nodes[operator]));
        assert_eq!(moved(&plugin), []);
        // Every place of the inspector, first with its first sections and then with its last, but for what closes it and
        // what opens a panel.
        for notches in [100.0, -100.0] {
            drawn.turn(GROUND, notches);
            for (x, y) in (0..56).flat_map(|y| (0..32).map(move |x| (x, y))) {
                let place = [864.0 + 10.0 * f64::from(x), 60.0 + 10.0 * f64::from(y)];
                if place[0] > 1_128.0 && place[1] < 97.0 {
                    continue;
                }
                let up = [place[0], place[1] - 30.0];
                for pointer in [
                    Pointer::Pressed(Button::Primary, place, none),
                    Pointer::Released(Button::Primary, place),
                    Pointer::Pressed(Button::Primary, place, none),
                    Pointer::Moved(up, none),
                    Pointer::Released(Button::Primary, up),
                ] {
                    drawn.hear(pointer);
                }
                found.extend(moved(&plugin).into_iter().map(Parameter::name));
            }
        }
    }
    let every = PartParameter::all(6).filter(|own| matches!(own.area(), Area::Voice | Area::Function));
    // The algorithm is the header's.
    let every: BTreeSet<String> = every
        .filter(|parameter| *parameter != named("voice.algorithm"))
        .map(|parameter| Parameter::Part(0, parameter).name())
        .collect();
    assert_eq!(&every - &found, BTreeSet::new());
    assert_eq!(&found - &every, BTreeSet::new());
}

#[test]
fn a_click_on_an_operator_goes_to_its_values() {
    let plugin = plugin(2, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    for number in [1, 5, 19, 32] {
        load(&plugin, 2, number);
        let still = drawn.show(0).0;
        for (operator, node) in nodes(number, SIZE, true).into_iter().enumerate() {
            drawn.click(node);
            let coarse = named(&format!("voice.op{}.coarse", operator + 1));
            assert_eq!(at(&mut drawn, &plugin, FIRST), Some(Parameter::Part(0, coarse)));
        }
        // Beside them all it goes back to the patch's.
        drawn.click(drawn::CANVAS);
        assert_eq!(
            at(&mut drawn, &plugin, FIRST),
            Some(Parameter::Part(0, named("voice.feedback")))
        );
        assert_ne!(drawn.show(0).0, still);
    }
}

#[test]
fn a_node_shows_that_it_is_selected_or_below_the_pointer() {
    let plugin = plugin(2, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    let nodes = nodes(1, SIZE, true);
    let look = |drawn: &mut Drawn, [x, y]: [f64; 2]| {
        let node = Grid(1.0).rect([x - 57.0, y - 31.0, 114.0, 62.0]);
        let within = |shape: &&Shape| shape.bounds().within(node) == shape.bounds();
        drawn.show(0).0.iter().filter(within).copied().collect::<Vec<Shape>>()
    };
    let still = nodes.iter().map(|node| look(&mut drawn, *node)).collect::<Vec<_>>();
    for (own, node) in nodes.iter().enumerate() {
        drawn.go(*node);
        let over = nodes.iter().map(|node| look(&mut drawn, *node)).collect::<Vec<_>>();
        drawn.click(*node);
        drawn.go([1.0, 1.0]);
        let selected = nodes.iter().map(|node| look(&mut drawn, *node)).collect::<Vec<_>>();
        for operator in 0..6 {
            assert_eq!(selected[operator] != still[operator], operator == own);
            // What has been selected before is still.
            assert_eq!(
                over[operator] != still[operator],
                operator == own || operator + 1 == own
            );
        }
        assert_ne!(over[own], selected[own]);
    }
}

#[test]
fn the_operator_that_feeds_back_has_the_feedback() {
    let plugin = plugin(2, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    // By the algorithm, from which operator the feedback goes: around itself, and around three.
    for (number, own) in [(1, 5), (4, 3)] {
        load(&plugin, 2, number);
        drawn.show(0);
        for (operator, node) in nodes(number, SIZE, true).into_iter().enumerate() {
            drawn.click(node);
            // The right half of what the output level has to itself in every other one.
            let name = if operator == own {
                "voice.feedback".to_owned()
            } else {
                format!("voice.op{}.output_level", operator + 1)
            };
            let expected = Parameter::Part(0, named(&name));
            assert_eq!(at(&mut drawn, &plugin, [1_100.0, 240.0]), Some(expected));
        }
    }
}

#[test]
fn each_part_keeps_what_is_selected_in_it() {
    let plugin = plugin(3, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    let nodes = nodes(1, SIZE, true);
    let number = |part: u8| [28.0f64.mul_add(f64::from(part), 168.0), 25.0];
    let first = |drawn: &mut Drawn| match at(drawn, &plugin, FIRST) {
        Some(Parameter::Part(part, own)) => (part, own.name()),
        other => panic!("{other:?}"),
    };
    let own = |part: u16, name: &str| (part, name.to_owned());
    drawn.click(nodes[1]);
    assert_eq!(first(&mut drawn), own(0, "voice.op2.coarse"));
    drawn.click(number(2));
    assert_eq!(first(&mut drawn), own(2, "voice.feedback"));
    drawn.click(nodes[4]);
    drawn.click(number(0));
    assert_eq!(first(&mut drawn), own(0, "voice.op2.coarse"));
    drawn.click(number(2));
    assert_eq!(first(&mut drawn), own(2, "voice.op5.coarse"));
    // The algorithm is that of the part too.
    assert_eq!(
        at(&mut drawn, &plugin, [500.0, 25.0]),
        Some(Parameter::Part(2, named("voice.algorithm")))
    );
    // Another state may have no such part.
    load(&plugin, 1, 1);
    drawn.show(0);
    assert_eq!(first(&mut drawn), own(0, "voice.op2.coarse"));
    // Where there is one alone it has no number.
    drawn.click(number(0));
    drawn.click(number(1));
    assert_eq!(first(&mut drawn), own(0, "voice.op2.coarse"));
}

#[test]
fn many_parts_are_gone_through_one_after_another() {
    let plugin = plugin(6, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    let (before, next) = ([166.0, 25.0], [246.0, 25.0]);
    let part = |drawn: &mut Drawn| match at(drawn, &plugin, FIRST) {
        Some(Parameter::Part(part, _)) => part,
        other => panic!("{other:?}"),
    };
    // None before the first, and none after the last.
    for (to, expected) in [(before, 0), (next, 1), (next, 2), (before, 1)] {
        drawn.click(to);
        assert_eq!(part(&mut drawn), expected);
    }
    for expected in [2, 3, 4, 5, 5] {
        drawn.click(next);
        assert_eq!(part(&mut drawn), expected);
    }
}

#[test]
fn a_wheel_and_a_bar_move_the_sections() {
    let plugin = plugin(1, 1);
    // As low as the window may be.
    let size = [SIZE[0], LEAST[1]];
    let mut drawn = Drawn::new(&plugin, size, 1.0);
    let still = drawn.show(0).0;
    assert_eq!(moved(&plugin), []);
    drawn.turn(GROUND, 3.0);
    assert_eq!(drawn.show(0).0, still);
    // By as much as there is, and no further.
    drawn.turn(GROUND, -1.0);
    let once = drawn.show(0).0;
    drawn.turn(GROUND, -1_000.0);
    let last = drawn.show(0).0;
    drawn.turn(GROUND, -1.0);
    assert!(once != still && last != once && drawn.show(0).0 == last);
    // Its last controls lie right above what stays free below them.
    let controls = Rect::new(874, 97, 1_186, 420);
    let ends = last.iter().map(Shape::bounds);
    let ends = ends.filter(|bounds| bounds.within(controls) == *bounds && bounds.top > 300);
    assert_eq!(ends.map(|bounds| bounds.bottom).max(), Some(420 - 10));
    drawn.turn(GROUND, 1_000.0);
    assert_eq!(drawn.show(0).0, still);
    // So does one over a button, which it does not press.
    for button in [[1_160.0, 114.0], [1_100.0, 220.0]] {
        drawn.go(button);
        let before = drawn.show(0).0;
        drawn.turn(button, -1.0);
        assert_ne!(drawn.show(0).0, before);
        drawn.turn(button, 1.0);
        assert_eq!(drawn.show(0).0, before);
    }
    drawn.go([1.0, 1.0]);
    // The bar goes with the pointer, from one end of its way to the other.
    let (from, to) = ([1_193.0, 120.0], [1_193.0, 1_000.0]);
    drawn.press(from, Modifiers::default());
    drawn.go(to);
    drawn.go([1.0, 1_000.0]);
    drawn.release([1.0, 1_000.0]);
    assert_eq!(drawn.show(0).0, last);
    drawn.press(from, Modifiers::default());
    drawn.go([1_193.0, 114.0]);
    let near = drawn.show(0).0;
    assert!(near != last && near != still);
    drawn.go([1_193.0, -900.0]);
    drawn.release([1.0, 1.0]);
    drawn.go([1.0, 1.0]);
    assert_eq!(drawn.show(0).0, still);
    // Nothing of all that has moved a value.
    assert_eq!(moved(&plugin), []);
}

#[test]
fn the_bar_stays_below_the_pointer() {
    let plugin = plugin(1, 1);
    let mut drawn = Drawn::new(&plugin, [SIZE[0], LEAST[1]], 1.0);
    let bar = |drawn: &mut Drawn| {
        let every = drawn.show(0).0;
        let bar = every
            .iter()
            .map(Shape::bounds)
            .find(|bounds| (bounds.left, bounds.right) == (1_193, 1_197));
        bar.map(|bar| [bar.top, bar.bottom]).unwrap()
    };
    // From below the head to above the strip.
    let (top, bottom) = (97, 420);
    let first = bar(&mut drawn);
    assert!(first[0] == top && first[1] < bottom - 50, "{first:?}");
    let way = bottom - first[1];
    drawn.press([1_190.0, 100.0], Modifiers::default());
    // The first three pixels are none of the way.
    for down in [way / 3, way / 2] {
        drawn.go([1_190.0, 103.0 + f64::from(down)]);
        let now = bar(&mut drawn);
        assert!(
            (now[0] - top - down).abs() <= 1 && (now[1] - first[1] - down).abs() <= 1,
            "{down}: {now:?}"
        );
    }
    // At its end it has shown everything.
    drawn.go([1_190.0, 104.0 + f64::from(way)]);
    let last = drawn.show(0).0;
    assert_eq!(bar(&mut drawn)[1], bottom);
    drawn.go([1_190.0, 900.0]);
    assert_eq!(drawn.show(0).0, last);
}

#[test]
fn nothing_is_found_below_the_inspector_s_head() {
    let plugin = plugin(1, 1);
    let mut drawn = Drawn::new(&plugin, [SIZE[0], LEAST[1]], 1.0);
    drawn.show(0);
    let mut found = 0;
    for _ in 0..20 {
        // By a third of a notch, so that a field comes to lie everywhere below it.
        drawn.go([1.0, 1.0]);
        drawn.turn(GROUND, -1.0 / 3.0);
        for y in [60.0, 70.0, 80.0, 95.0] {
            assert_eq!(at(&mut drawn, &plugin, [1_000.0, y]), None);
        }
        // Nor below the strip.
        assert_eq!(at(&mut drawn, &plugin, [1_000.0, LEAST[1] - 139.0]), None);
        found += u8::from(at(&mut drawn, &plugin, [1_000.0, 100.0]).is_some());
    }
    assert!(found > 5);
}

#[test]
fn a_wheel_that_moves_the_sections_goes_on_over_whatever_comes() {
    let plugin = plugin(1, 1);
    let mut drawn = Drawn::new(&plugin, [SIZE[0], LEAST[1]], 1.0);
    let still = drawn.show(0).0;
    // Beside the pitch envelope's title, below which the first notch brings a field.
    let place = [1_000.0, 262.0];
    for _ in 0..8 {
        drawn.turn(place, -1.0);
    }
    assert_eq!(moved(&plugin), []);
    assert_ne!(drawn.show(0).0, still);
    // Once the pointer has moved it turns what lies there: the LFO's speed.
    drawn.go([1_000.0, 263.0]);
    drawn.turn([1_000.0, 263.0], 1.0);
    let speed = Parameter::Part(0, named("voice.lfo.speed"));
    assert_eq!(moved(&plugin), [speed]);
}

#[test]
fn the_graph_has_the_inspector_s_room_where_that_is_closed() {
    let plugin = plugin(2, 1);
    for size in [SIZE, LEAST] {
        let mut drawn = Drawn::new(&plugin, size, 1.0);
        drawn.show(0);
        let close = [size[0] - 26.0, 75.0];
        let open = [size[0] - 26.0, 79.0];
        let [beside, alone] = [true, false].map(|is_open| nodes(1, size, is_open));
        drawn.click(close);
        // A click on an operator says what it has, and so opens it.
        for operator in [2, 5] {
            drawn.click(alone[operator]);
            let coarse = named(&format!("voice.op{}.coarse", operator + 1));
            let field = [size[0] - 320.0, 160.0];
            assert_eq!(at(&mut drawn, &plugin, field), Some(Parameter::Part(0, coarse)));
            drawn.click(close);
            assert_eq!(at(&mut drawn, &plugin, field), None);
        }
        // So does what stands in its place.
        drawn.click(open);
        drawn.click(beside[3]);
        let field = [size[0] - 320.0, 160.0];
        let coarse = Parameter::Part(0, named("voice.op4.coarse"));
        assert_eq!(at(&mut drawn, &plugin, field), Some(coarse));
    }
}

#[test]
fn a_switch_and_a_choice_are_pressed() {
    let plugin = plugin(2, 1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(nodes(1, SIZE, true)[0]);
    let value = |name: &str| plugin.value(Parameter::Part(0, named(name))).unwrap();
    let movement = |name: &str, to: f64| {
        let parameter = Parameter::Part(0, named(name));
        [Edit::Begin(parameter), Edit::Value(parameter, to), Edit::End(parameter)]
    };
    let mut press = |place: [f64; 2]| {
        drawn.click(place);
        plugin.attend().unwrap().edits
    };
    // An operator's own switch, off and on again.
    for to in [0.0, 1.0] {
        assert_eq!(press([1_110.0, 75.0]), movement("voice.op1.on", to));
        assert_eq!(value("voice.op1.on"), to);
    }
    // Its frequency's mode, by the one of two buttons that it does not have.
    let (ratio, fixed) = ([1_100.0, 114.0], [1_160.0, 114.0]);
    assert_eq!(press(ratio), []);
    assert_eq!(press(fixed), movement("voice.op1.mode", 1.0));
    assert_eq!(press(fixed), []);
    assert_eq!(press(ratio), movement("voice.op1.mode", 0.0));
    // The four curves below the depths, from the left, with the last sections in sight.
    drawn.turn(GROUND, -100.0);
    let mut press = |place: [f64; 2]| {
        drawn.click(place);
        plugin.attend().unwrap().edits
    };
    for index in 0..4u8 {
        let place = |left: f64| [25.0f64.mul_add(f64::from(index), left + 12.0), 460.0];
        for (left, name) in [(980.0, "voice.op1.left_curve"), (1_086.0, "voice.op1.right_curve")] {
            press(place(left));
            assert_eq!(value(name), f64::from(index), "{name}");
        }
    }
    // A field of what is on or off.
    drawn.click(drawn::CANVAS);
    drawn.click([1_100.0, 220.0]);
    let sync = movement("voice.oscillator_sync", 0.0);
    assert_eq!(plugin.attend().unwrap().edits, sync);
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The popover of a value (docs/UI.md §4.1.1) by what a user does in it and beside it, and what is in it for every value
//! that has one.

mod drawn;

use drawn::Drawn;
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_host::steps::Origin;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::state::{self, State};
use keptone_model::voice::{Algorithm, Mode};
use keptone_platform::{Button, Key, Modifiers, Pointer};
use keptone_render::colour::Colour;
use keptone_render::cpu::Canvas;
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::fields::Fields;
use keptone_ui::grid::Grid;
use keptone_ui::meaning::{Quantity, Terms, Unit};
use keptone_ui::overview::{LEAST, SIZE};
use keptone_ui::paint::Paint;
use keptone_ui::places::{Places, Region, Target};
use keptone_ui::popover::{Popover, WIDE, has_one};
use keptone_ui::text::{Face, Hinting, Text};
use keptone_ui::theme::Theme;
use keptone_ui::thread::{Menu, Next};
use keptone_ui::words::Language;
use std::time::Duration;

/// Fields of operator 3 in the inspector of a window as it opens, and one once its sections have gone up as far as they go.
const COARSE: [f64; 2] = [900.0, 160.0];
const OUTPUT: [f64; 2] = [950.0, 245.0];
const RATE: [f64; 2] = [1_148.0, 445.0];
const VELOCITY: [f64; 2] = [900.0, 580.0];
/// The canvas beside its graph.
const CANVAS: [f64; 2] = drawn::CANVAS;

/// The ground beside the inspector's titles, over which a wheel brings its last sections, and its first ones again.
const GROUND: [f64; 2] = [866.0, 100.0];
const SHIFT: Modifiers = Modifiers {
    shift: true,
    control: false,
    alt: false,
};

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

fn of(name: &str) -> Parameter {
    Parameter::Part(0, named(name))
}

/// An editor of a plugin with an algorithm whose operators all lie in one column of the canvas but for operator 3, which
/// is selected, and whose numbers lie amid their scales.
fn editor(plugin: &Plugin) -> Drawn {
    let mut state = State::new();
    for part in state.parts_mut() {
        for name in ["output_level", "velocity_sensitivity", "eg.rate.1"] {
            for operator in 1..=6 {
                let parameter = named(&format!("voice.op{operator}.{name}"));
                let (_, most) = Parameter::Part(0, parameter).range();
                assert!(part.set_value(parameter, (0.5 * most).floor()));
            }
        }
        part.patch.voice.algorithm = Algorithm::new(18).unwrap();
    }
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(drawn::OPERATOR);
    drawn
}

/// Where the popover lies in a frame, if there is one, by its left, its upper and its lower edge.
fn popover(drawn: &mut Drawn) -> Option<[f64; 3]> {
    // Its ground without the border and the two corners at each side, which nothing else is as wide as.
    let shapes = drawn.show(0).0;
    let mut every = shapes.iter().map(Shape::bounds);
    let ground = every.rfind(|bounds| bounds.right - bounds.left == 342 && bounds.bottom - bounds.top > 100)?;
    Some([ground.left - 2, ground.top - 1, ground.bottom + 1].map(f64::from))
}

/// What the user has moved since this was asked last.
fn told(plugin: &Plugin) -> Vec<Edit> {
    plugin.attend().map_or_else(Vec::new, |attended| attended.edits)
}

fn press(at: [f64; 2], keys: Modifiers) -> Pointer {
    Pointer::Pressed(Button::Primary, at, keys)
}

#[test]
fn a_click_on_a_value_opens_its_popover_beside_the_inspector() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    drawn.go([1.0, 1.0]);
    let still = drawn.show(0).0;
    assert_eq!(popover(&mut drawn), None);
    drawn.click(OUTPUT);
    let [left, top, bottom] = popover(&mut drawn).unwrap();
    // Beside the inspector, and its middle as high as the field's.
    assert_eq!(left, 860.0 - 10.0 - 346.0);
    let middle = f64::midpoint(top, bottom);
    assert!((middle - 246.0).abs() <= 1.0, "{middle}");
    // Its field stands out wherever the pointer is, and no other one.
    drawn.go([1.0, 1.0]);
    let open = drawn.show(0).0;
    let of = |shapes: &[Shape], field: Rect| {
        let own = shapes
            .iter()
            .filter(|shape| shape.bounds().within(field) == shape.bounds());
        own.copied().collect::<Vec<Shape>>()
    };
    let (field, other) = (Rect::new(874, 219, 1_027, 273), Rect::new(874, 131, 975, 185));
    assert_ne!(of(&open, field), of(&still, field));
    assert_eq!(of(&open, other), of(&still, other));
    // Another value has another in its place, and a click on the same one closes it.
    drawn.click(RATE);
    let [_, other, _] = popover(&mut drawn).unwrap();
    assert!(other > top);
    drawn.click(RATE);
    drawn.go([1.0, 1.0]);
    assert_eq!((popover(&mut drawn), drawn.show(0).0), (None, still));
    // So does the button that says so.
    drawn.click(OUTPUT);
    drawn.click([left + WIDE - 55.0, bottom - 31.0]);
    assert_eq!(popover(&mut drawn), None);
    // None of it moves anything.
    assert_eq!(told(&plugin), []);
}

#[test]
fn a_double_click_leaves_the_popover_open() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let (none, level) = (Modifiers::default(), of("voice.op3.output_level"));
    let click = |drawn: &mut Drawn, wait: u64, keys: Modifiers| {
        drawn.press_after(Duration::from_millis(wait), OUTPUT, keys);
        drawn.release(OUTPUT);
        popover(drawn)
    };
    let open = click(&mut drawn, 1_000, none);
    assert!(open.is_some());
    // However many there are, one soon after another; what is written then takes the place of all that is there.
    for wait in [200, 499, 100] {
        assert_eq!(click(&mut drawn, wait, none), open);
    }
    drawn.write("5");
    drawn.key(Key::Enter, none);
    assert_eq!(plugin.value(level), Some(5.0));
    // Once it has closed the next click opens it again, however soon that comes. One that comes later closes it, and one with
    // Control held gives the value its default at any time.
    assert!(click(&mut drawn, 100, none).is_some());
    assert_eq!(click(&mut drawn, 500, none), None);
    assert!(click(&mut drawn, 1_000, none).is_some());
    let control = Modifiers { control: true, ..none };
    click(&mut drawn, 200, control);
    assert_eq!(plugin.value(level), Some(level.initial()));
}

#[test]
fn the_second_button_asks_for_the_host_s_menu_of_a_value() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let click = |drawn: &mut Drawn, at: [f64; 2]| {
        let at = at.map(|side| side * drawn.scale);
        drawn.point(Pointer::Pressed(Button::Secondary, at, Modifiers::default()));
        drawn.point(Pointer::Released(Button::Secondary, at));
        core::mem::take(&mut drawn.menus)
    };
    let level = of("voice.op3.output_level");
    let there = |at: [f64; 2]| vec![Menu { parameter: level, at }];
    // By the editor's own pixels at every scale.
    for scale in [1.5, 1.0] {
        drawn.scale = scale;
        drawn.show(0);
        assert_eq!(click(&mut drawn, OUTPUT), there(OUTPUT));
    }
    // With an open popover too, which stays, and by the popover's own controls.
    drawn.click(OUTPUT);
    let open = popover(&mut drawn);
    assert_eq!(click(&mut drawn, OUTPUT), there(OUTPUT));
    assert_eq!(popover(&mut drawn), open);
    let [left, top, _] = open.unwrap();
    let slider = [left + 100.0, top + 106.0];
    assert_eq!(click(&mut drawn, slider), there(slider));
    // Nothing else has one, and nothing has moved.
    for at in [CANVAS, drawn::OPERATOR, GROUND] {
        assert_eq!(click(&mut drawn, at), []);
    }
    assert_eq!(told(&plugin), []);
}

#[test]
fn whatever_is_about_a_value_has_the_host_s_menu_of_that() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let mut kinds = Vec::new();
    // Beside the page itself, with the popovers of a value of many steps, of one of a few, and with nothing open again.
    for at in [GROUND, OUTPUT, VELOCITY, GROUND] {
        drawn.click(at);
        let every: Vec<[f64; 4]> = drawn.editor.places().every().map(|(_, place)| place).collect();
        for [left, top, wide, high] in every {
            let at = [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)];
            drawn.point(Pointer::Pressed(Button::Secondary, at, Modifiers::default()));
            drawn.point(Pointer::Released(Button::Secondary, at));
            // Another thing may lie above the middle of that one.
            let over = drawn.editor.places().over();
            let parameter = match over {
                Some(
                    Target::Value(own)
                    | Target::Step(own, _)
                    | Target::Slider(own)
                    | Target::Text(own)
                    | Target::Choice(own, _)
                    | Target::Switch(own),
                ) => Some(own),
                _ => None,
            };
            let there = parameter.map(|parameter| Menu { parameter, at });
            assert_eq!(core::mem::take(&mut drawn.menus), Vec::from_iter(there), "{over:?}");
            kinds.extend(over.map(|own| core::mem::discriminant(&own)));
        }
    }
    let any = of("voice.transpose");
    for own in [
        Target::Value(any),
        Target::Step(any, 1),
        Target::Slider(any),
        Target::Text(any),
        Target::Choice(any, 0),
        Target::Switch(any),
        Target::Bar,
    ] {
        assert!(kinds.contains(&core::mem::discriminant(&own)), "{own:?}");
    }
}

#[test]
fn what_is_pressed_beside_the_popover_closes_it() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    drawn.go([1.0, 1.0]);
    let selected = drawn.show(0).0;
    // The ground of the canvas and of the header, and that of the inspector, do nothing else.
    for beside in [CANVAS, [700.0, 48.0], [866.0, 100.0], [900.0, 634.0]] {
        drawn.click(OUTPUT);
        assert!(popover(&mut drawn).is_some());
        drawn.click(beside);
        drawn.go([1.0, 1.0]);
        assert_eq!(drawn.show(0).0, selected, "{beside:?}");
    }
    // And without the popover the canvas has nothing selected.
    drawn.click(CANVAS);
    assert_ne!(drawn.show(0).0, selected);
    drawn.click(drawn::OPERATOR);
    // Whatever does something does it as well: operator 1 is selected, and the wheel turns nothing below the popover.
    drawn.click(OUTPUT);
    drawn.click(drawn::LOWER);
    assert_eq!(popover(&mut drawn), None);
    drawn.click(OUTPUT);
    let [left, top, bottom] = popover(&mut drawn).unwrap();
    told(&plugin);
    drawn.turn([left + 20.0, bottom - 60.0], 1.0);
    assert_eq!(told(&plugin), []);
    drawn.turn([left + 100.0, top + 106.0], 1.0);
    let one = of("voice.op1.output_level");
    assert_eq!(plugin.value(one), Some(50.0));
    assert!(popover(&mut drawn).is_some());
    // A click on what lies about its own controls does nothing at all.
    drawn.click([left + 170.0, bottom - 60.0]);
    assert!(popover(&mut drawn).is_some());
}

#[test]
fn a_wheel_moves_nothing_below_the_popover() {
    let plugin = Plugin::new();
    editor(&plugin);
    // In the least window, where the inspector has sections that find no room.
    let mut drawn = Drawn::new(&plugin, LEAST, 1.0);
    drawn.show(0);
    drawn.click([600.0, 160.0]);
    let [left, _, bottom] = popover(&mut drawn).unwrap();
    let open = drawn.show(0).0;
    let beside = [left + 170.0, bottom - 60.0];
    drawn.turn(beside, -1.0);
    drawn.go([1.0, 1.0]);
    assert_eq!(drawn.show(0).0, open);
    // Over the inspector it does, and the popover goes with its field.
    drawn.turn([546.0, 100.0], -1.0);
    drawn.go([1.0, 1.0]);
    assert_ne!(drawn.show(0).0, open);
    assert!(popover(&mut drawn).is_some());
}

#[test]
fn a_key_takes_a_value_from_the_pointer() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    let before = plugin.value(level).unwrap();
    drawn.click(OUTPUT);
    let [left, top, _] = popover(&mut drawn).unwrap();
    let at = |value: f64| [(value / 99.0).mul_add(WIDE - 36.0, left + 18.0), top + 106.0];
    let [begun, ended] = [Edit::Begin(level), Edit::End(level)];
    let to = |value| Edit::Value(level, value);
    told(&plugin);
    drawn.point(press(at(20.0), Modifiers::default()));
    assert_eq!(told(&plugin), [begun, to(20.0)]);
    drawn.key(Key::Up, Modifiers::default());
    assert_eq!(told(&plugin), [to(21.0)]);
    // It goes on with the pointer where that goes on: that the one movement has ended before the other the host does not
    // hear where nothing has been asked for between them.
    drawn.point(Pointer::Moved(at(40.0), Modifiers::default()));
    assert_eq!(told(&plugin), [to(40.0)]);
    // One that gives it a value of its own has a movement for itself, after which the pointer has another.
    drawn.key(Key::Home, Modifiers::default());
    assert_eq!(told(&plugin), [to(0.0), ended]);
    drawn.point(Pointer::Moved(at(50.0), Modifiers::default()));
    assert_eq!(told(&plugin), [begun, to(50.0)]);
    drawn.key(Key::Escape, Modifiers::default());
    assert_eq!(told(&plugin), [to(before), ended]);
    assert!(popover(&mut drawn).is_none());
    drawn.point(Pointer::Moved(at(60.0), Modifiers::default()));
    drawn.release(at(60.0));
    assert_eq!(told(&plugin), []);
}

#[test]
fn a_slider_has_the_value_where_the_pointer_is() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    drawn.click(OUTPUT);
    let [left, top, _] = popover(&mut drawn).unwrap();
    let (from, wide, y) = (left + 18.0, WIDE - 36.0, top + 106.0);
    let at = |value: f64| [(value / 99.0).mul_add(wide, from), y];
    told(&plugin);
    // As soon as it is pressed, and then wherever the pointer goes, by whole steps and within the scale.
    drawn.point(press(at(20.2), Modifiers::default()));
    assert_eq!(told(&plugin), [Edit::Begin(level), Edit::Value(level, 20.0)]);
    for (to, value) in [
        (20.6, 21.0),
        (74.3, 74.0),
        (140.0, 99.0),
        (98.0, 98.0),
        (-60.0, 0.0),
        (33.0, 33.0),
    ] {
        drawn.point(Pointer::Moved(at(to), Modifiers::default()));
        assert_eq!(
            (told(&plugin), plugin.value(level)),
            (vec![Edit::Value(level, value)], Some(value))
        );
    }
    // With Shift held a tenth as far, by tenths.
    drawn.point(Pointer::Moved(at(38.0), SHIFT));
    assert_eq!(plugin.value(level), Some(33.5));
    drawn.point(Pointer::Moved(at(0.0), SHIFT));
    assert_eq!(plugin.value(level), Some(29.7));
    told(&plugin);
    // It ends wherever that is.
    drawn.release([3.0, 3.0]);
    assert_eq!(told(&plugin), [Edit::End(level)]);
    assert!(popover(&mut drawn).is_some());
    // A press that goes nowhere is a movement as well, and its wheel turns the value.
    drawn.click(at(50.0));
    assert_eq!(
        told(&plugin),
        [Edit::Begin(level), Edit::Value(level, 50.0), Edit::End(level)]
    );
    drawn.turn(at(10.0), 1.0);
    assert_eq!(plugin.value(level), Some(51.0));
}

#[test]
fn a_value_goes_back_to_what_it_was() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    drawn.click(OUTPUT);
    let [left, top, bottom] = popover(&mut drawn).unwrap();
    let still = drawn.show(0).0;
    let revert = [left + WIDE - 135.0, bottom - 31.0];
    for x in [600.0, 700.0] {
        drawn.click([x, top + 106.0]);
    }
    assert_ne!(plugin.value(level), Some(49.0));
    told(&plugin);
    drawn.click(revert);
    assert_eq!(
        told(&plugin),
        [Edit::Begin(level), Edit::Value(level, 49.0), Edit::End(level)]
    );
    assert_eq!(popover(&mut drawn), None);
    // Where nothing has changed it closes the popover alone, which looks as it did.
    drawn.click(OUTPUT);
    drawn.go([1.0, 1.0]);
    assert_eq!(drawn.show(0).0, still);
    drawn.click(revert);
    assert_eq!((told(&plugin), popover(&mut drawn)), (vec![], None));
}

#[test]
fn a_button_that_is_held_goes_on() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    drawn.click(OUTPUT);
    let [left, top, _] = popover(&mut drawn).unwrap();
    let [less, more] = [35.0, WIDE - 35.0].map(|x| [left + x, top + 170.0]);
    told(&plugin);
    // At once, after 400 ms and then every 60, for as long as the pointer is over it.
    drawn.hear(press(more, Modifiers::default()));
    assert_eq!(told(&plugin), [Edit::Begin(level), Edit::Value(level, 50.0)]);
    let value = |drawn: &mut Drawn, at: u64| {
        let (_, next) = drawn.show(at);
        assert!(matches!(next, Next::At(_) | Next::Frame), "{next:?}");
        plugin.value(level).unwrap()
    };
    let every = [1_000, 1_399, 1_400, 1_459, 1_460, 1_519, 1_520].map(|at| value(&mut drawn, at));
    assert_eq!(every, [50.0, 50.0, 51.0, 51.0, 52.0, 52.0, 53.0]);
    drawn.hear(Pointer::Moved([5.0, 5.0], Modifiers::default()));
    assert_eq!([1_700, 2_000].map(|at| value(&mut drawn, at)), [53.0; 2]);
    drawn.hear(Pointer::Moved(more, Modifiers::default()));
    assert_eq!(value(&mut drawn, 2_100), 54.0);
    let edits = told(&plugin);
    assert!(edits.iter().all(|edit| matches!(edit, Edit::Value(..))), "{edits:?}");
    drawn.hear(Pointer::Released(Button::Primary, more));
    assert_eq!(told(&plugin), [Edit::End(level)]);
    // Once it is let go nothing goes on, and the frame is not asked again.
    drawn.show(9_000);
    assert_eq!((drawn.show(9_900).1, plugin.value(level)), (Next::Change, Some(54.0)));
    // The other one goes back, by tenths with Shift held.
    drawn.click(less);
    drawn.point(press(less, SHIFT));
    drawn.release(less);
    assert_eq!(plugin.value(level), Some(52.9));
}

#[test]
fn a_value_of_few_has_a_button_for_each() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    for (field, name, count) in [
        (COARSE, "voice.op3.coarse", 32u8),
        (VELOCITY, "voice.op3.velocity_sensitivity", 8),
    ] {
        drawn.turn(GROUND, if count > 8 { 100.0 } else { -100.0 });
        drawn.click(field);
        let [left, top, _] = popover(&mut drawn).unwrap();
        let high = if count > 8 { 32.0 } else { 42.0 };
        for index in 0..count {
            let (row, column) = (f64::from(index / 8), f64::from(index % 8));
            let at = [
                column.mul_add(39.25, left + 18.0 + 17.0),
                row.mul_add(high, top + 76.0 + 14.0),
            ];
            let before = drawn.show(0).0;
            drawn.click(at);
            assert_eq!(plugin.value(of(name)), Some(f64::from(index)));
            assert_ne!(drawn.show(0).0, before);
        }
        drawn.click(field);
    }
}

#[test]
fn a_fixed_frequency_has_a_button_for_each_power_of_ten() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let mut state = State::new();
    let voice = &mut state.parts_mut()[0].patch.voice;
    voice.algorithm = Algorithm::new(18).unwrap();
    voice.operators[2].mode = Mode::Fixed;
    let coarse = named("voice.op3.coarse");
    assert!(state.parts_mut()[0].set_value(coarse, 14.0));
    plugin.load(state::write(&state).as_bytes()).unwrap();
    drawn.show(0);
    drawn.click(COARSE);
    let [left, top, _] = popover(&mut drawn).unwrap();
    // Four in a row, of which the one of 100 Hz is chosen: a click on it takes the least value that comes to the same.
    let wide = (WIDE - 36.0 + 4.0) / 4.0;
    let at = |index: f64| [index.mul_add(wide, left + 40.0), top + 90.0];
    drawn.click(at(2.0));
    assert_eq!(plugin.value(Parameter::Part(0, coarse)), Some(2.0));
    let chosen = drawn.show(0).0;
    drawn.click(at(3.0));
    assert_eq!(plugin.value(Parameter::Part(0, coarse)), Some(3.0));
    assert_ne!(drawn.show(0).0, chosen);
    drawn.click(at(4.0) /* beside them all */);
    assert_eq!(plugin.value(Parameter::Part(0, coarse)), Some(3.0));
}

#[test]
fn another_patch_has_no_popover_of_the_last_one() {
    let voice = Part::initial(true).patch.voice;
    for is_state in [true, false] {
        let plugin = Plugin::new();
        let mut drawn = editor(&plugin);
        plugin.activate(48_000.0).unwrap();
        let level = of("voice.op3.output_level");
        drawn.click(OUTPUT);
        let [left, top, _] = popover(&mut drawn).unwrap();
        // Also amid a movement, which ends with its own patch.
        drawn.point(press([left + 100.0, top + 106.0], Modifiers::default()));
        told(&plugin);
        drawn::bring(&plugin, &voice, is_state);
        assert_eq!(popover(&mut drawn), None);
        assert_eq!(plugin.value(level), Some(0.0));
        drawn.point(Pointer::Moved([left + 200.0, top + 106.0], Modifiers::default()));
        drawn.release([left + 200.0, top + 106.0]);
        // Nor does its value go back to what the last one's was.
        drawn.click(OUTPUT);
        drawn.key(Key::Escape, Modifiers::default());
        assert_eq!(plugin.value(level), Some(0.0), "{is_state}");
        assert!(!told(&plugin).iter().any(|edit| matches!(edit, Edit::Value(..))));
    }
}

/// What a popover has for a value of a part, in a window at a scale, and where.
fn alone(text: &mut Text, part: &Part, parameter: PartParameter, window: [f64; 2], scale: f64) -> (Vec<Shape>, Rect) {
    let mut popover = Popover::new(Parameter::Part(0, parameter), Origin::default(), 1.25).unwrap();
    by(&Theme::membrane(), text, (part, &[]), &mut popover, window, scale)
}

/// The same by a theme, with some operators selected.
fn by(
    theme: &Theme,
    text: &mut Text,
    (part, selected): (&Part, &[usize]),
    popover: &mut Popover,
    window: [f64; 2],
    scale: f64,
) -> (Vec<Shape>, Rect) {
    let mut scene = Scene::new(Rect::new(-9_000, -9_000, 9_000, 9_000));
    let mut paint = Paint {
        scene: &mut scene,
        text,
        theme,
        grid: Grid(scale),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let mut places = Places::default();
    let panel = [window[0] - 340.0, 53.0, 340.0, window[1] - 193.0];
    // Down to where the last of the inspector's fields lie.
    let field = [panel[0] + 14.0, panel[1] + panel[3] - 60.0, 100.0, 54.0];
    places.note(field, Target::Value(popover.parameter()));
    let mut fields = Fields {
        paint: &mut paint,
        places: &mut places,
        view: [0.0, 53.0, window[0], window[1] - 53.0],
        number: 0,
        part,
        selected,
        terms: Some(&terms),
        open: None,
        pull: None,
    };
    popover.draw(&mut fields, (panel, Region::Header), true);
    let place = places.place_of(Target::Popover, Region::Header).unwrap();
    (scene.shapes().to_vec(), Grid(scale).rect(place))
}

#[test]
fn a_popover_goes_with_whatever_else_changes() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let (theme, level) = (Theme::membrane(), of("voice.op3.output_level"));
    let mut part = Part::initial(true);
    assert!(part.set_value(named("voice.op3.output_level"), 60.0));
    let mut kept = Popover::new(level, Origin::default(), 1.25).unwrap();
    let mut last = Vec::new();
    // As a modulator it has other marks than as a carrier, and says something else.
    for algorithm in [18, 32, 19] {
        part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
        let shapes = by(&theme, &mut text, (&part, &[]), &mut kept, SIZE, 1.0).0;
        assert_eq!(
            shapes,
            alone(&mut text, &part, named("voice.op3.output_level"), SIZE, 1.0).0
        );
        assert_ne!(shapes, last);
        last = shapes;
    }
}

#[test]
fn a_value_is_whole_however_many_figures_it_has() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let level = named("voice.op3.output_level");
    let mut part = Part::initial(true);
    let mut last = i32::MAX;
    for (value, count) in [(74.0, 2), (74.25, 5), (12_345.625, 9), (1_234_567.125, 11)] {
        part.set_value(level, value);
        let (shapes, place) = alone(&mut text, &part, level, SIZE, 1.0);
        let row = Rect::new(place.left + 10, place.top + 38, place.left + 150, place.top + 69);
        let own = shapes.iter().map(Shape::bounds);
        let mut own: Vec<Rect> = own.filter(|bounds| bounds.within(row) == *bounds).collect();
        own.sort_by_key(|bounds| bounds.left);
        // Up to where what the value does begins.
        let end = own.windows(2).position(|pair| pair[1].left - pair[0].right > 14);
        own.truncate(end.map_or(own.len(), |end| end + 1));
        assert_eq!(own.len(), count, "{value}: {own:?}");
        // The more there are the smaller they are.
        let high = own.iter().map(|bounds| bounds.bottom - bounds.top).max().unwrap();
        assert!(high <= last, "{value}");
        // A round figure is higher than a flat one by a pixel.
        last = high + 1;
    }
    assert!(last <= 13);
}

#[test]
fn everything_of_a_popover_lies_within_it_and_that_within_the_window() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let every = PartParameter::all(6).filter(|own| has_one(Parameter::Part(0, *own)));
    // One operator stands for all.
    let every = every.filter(|own| !own.name().starts_with("voice.op") || own.name().starts_with("voice.op3."));
    let mut count = 0;
    for parameter in every {
        let (least, most) = Parameter::Part(0, parameter).range();
        for (algorithm, mode) in [(1, Mode::Ratio), (4, Mode::Fixed), (32, Mode::Ratio)] {
            for (value, window, scale) in [
                (least, SIZE, 1.0),
                (most, LEAST, 1.5),
                (0.501 * most, LEAST, 1.0),
                (12.345_678, SIZE, 2.0),
                (-1.234e30, LEAST, 1.25),
            ] {
                let mut part = Part::initial(true);
                part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
                part.patch.voice.operators[2].mode = mode;
                part.set_value(parameter, value);
                let (shapes, place) = alone(&mut text, &part, parameter, window, scale);
                let view = Grid(scale).rect([0.0, 53.0, window[0], window[1] - 53.0]);
                assert_eq!(place.within(view), place, "{}", parameter.name());
                let mut outside = shapes
                    .iter()
                    .map(Shape::bounds)
                    .filter(|bounds| bounds.within(place) != *bounds);
                assert_eq!(outside.next(), None, "{} at {value} by {scale}", parameter.name());
                count += 1;
            }
        }
    }
    assert!(count > 500, "{count}");
    assert!(!has_one(of("voice.algorithm")) && !has_one(of("voice.op1.mode")) && !has_one(Parameter::Gain));
}

/// A theme that has its accent, what stands beside the text and what is of an operator in colours of their own.
const ACCENT: [u8; 3] = [0, 255, 0];
const BESIDE: [u8; 3] = [255, 0, 0];
const HUES: [[u8; 3]; 6] = [
    [0, 0, 255],
    [0, 255, 255],
    [255, 0, 255],
    [255, 255, 0],
    [0, 0, 0],
    [255, 255, 255],
];

fn plain() -> Theme {
    let colour = |codes: [u8; 3]| Colour::of_srgb(codes, 1.0);
    let mut theme = Theme::membrane();
    theme.accent = colour(ACCENT);
    theme.text_secondary = colour(BESIDE);
    theme.operators = HUES.map(colour);
    theme
}

/// The pixels of a popover, and where it lies in them.
struct Picture {
    canvas: Canvas,
    left: usize,
    top: usize,
}

const PIXELS: [usize; 2] = [1_200, 760];

impl Picture {
    /// Of a value of a part in a window as it opens.
    fn of(part: &Part, parameter: PartParameter) -> Self {
        Self::among((part, &[]), parameter)
    }

    /// The same with some operators selected.
    fn among(part: (&Part, &[usize]), parameter: PartParameter) -> Self {
        let mut text = Text::new(Hinting::None, Stripes::None);
        let mut popover = Popover::new(Parameter::Part(0, parameter), Origin::default(), 1.25).unwrap();
        let (shapes, place) = by(&plain(), &mut text, part, &mut popover, SIZE, 1.0);
        let mut canvas = Canvas::new(PIXELS[0], PIXELS[1]);
        canvas.draw(&shapes, text.masks().words(), Rect::new(0, 0, 1_200, 760));
        let [left, top] = [place.left, place.top].map(|side| usize::try_from(side).unwrap());
        Self { canvas, left, top }
    }

    /// Whether a pixel of the popover has a colour.
    fn is(&self, [x, y]: [usize; 2], colour: [u8; 3]) -> bool {
        let at = (self.top + y) * PIXELS[0] + self.left + x;
        let [_, codes @ ..] = self.canvas.pixels()[at].to_be_bytes();
        codes == colour
    }

    /// Those of a row within the popover's border that have it.
    fn row(&self, y: usize, colour: [u8; 3]) -> Vec<u32> {
        let every = (1..345).filter(|x| self.is([*x, y], colour));
        every.map(|x| u32::try_from(x).unwrap()).collect()
    }
}

#[test]
fn a_slider_s_line_goes_from_where_the_value_does_nothing() {
    // By the value, where its line begins and where the default is.
    for (name, value, [rest, default]) in [
        ("voice.op3.output_level", 50.0, [0.0, 0.0]),
        ("voice.op3.eg.rate.1", 20.0, [0.0, 99.0]),
        ("voice.op3.detune", 10.0, [7.0, 7.0]),
        ("voice.op3.detune", 2.0, [7.0, 7.0]),
        ("voice.transpose", 40.0, [24.0, 24.0]),
        ("voice.pitch_eg.level.1", 80.0, [50.0, 50.0]),
    ] {
        let parameter = named(name);
        let mut part = Part::initial(true);
        assert!(part.set_value(parameter, value));
        let picture = Picture::of(&part, parameter);
        let (least, most) = Parameter::Part(0, parameter).range();
        let x = |value: f64| (value - least) / (most - least) * (WIDE - 36.0) + 18.0;
        // The first and the last pixel of the line, with the knob about the value.
        let row = picture.row(106, ACCENT);
        let ends = [row[0], *row.last().unwrap()];
        assert_eq!(row.len(), usize::try_from(ends[1] - ends[0] + 1).unwrap(), "{name}");
        let expected = if rest <= value {
            [x(rest).at_most(x(value) - 7.0), x(value) + 7.0]
        } else {
            [x(value) - 7.0, x(rest)]
        };
        // The knob lies on whole pixels, half of one beside its place at the most, and its outermost ones, the last of
        // which begins a pixel before its edge, are not whole of its colour.
        for (end, expected) in ends.into_iter().zip(expected) {
            let is_near = (f64::from(end) - expected).abs() <= 2.5;
            assert!(is_near, "{name} at {value}: {ends:?}, {expected}");
        }
        // The default's mark goes beyond the line above and below, and no other does.
        let marks = picture.row(98, BESIDE);
        assert_eq!(marks.len(), 1, "{name}: {marks:?}");
        assert!((f64::from(marks[0]) - x(default)).abs() <= 1.0, "{name}: {marks:?}");
    }
}

#[test]
fn the_button_of_the_value_that_there_is_stands_out() {
    let is_on = |part: &Part, name: &str, count: usize| {
        let (parameter, columns) = (named(name), count.min(8));
        let picture = Picture::of(part, parameter);
        let high = if count > 8 || count == 4 { 32 } else { 42 };
        // Two pixels within each one's upper left corner.
        let on = |index: &usize| {
            let x = 18 + (314 * (index % columns)).div_ceil(columns) + 3;
            picture.is([x, 76 + high * (index / columns) + 3], ACCENT)
        };
        (0..count).filter(on).collect::<Vec<usize>>()
    };
    let mut part = Part::initial(true);
    for value in 0..32u8 {
        part.set_value(named("voice.op3.coarse"), f64::from(value));
        assert_eq!(is_on(&part, "voice.op3.coarse", 32), [usize::from(value)]);
        part.set_value(named("voice.feedback"), f64::from(value % 8));
        assert_eq!(is_on(&part, "voice.feedback", 8), [usize::from(value % 8)]);
    }
    // None where the value lies between two, or beyond them all.
    for value in [2.5, 12.0, -1.0, 33.0] {
        part.set_value(named("voice.feedback"), value);
        assert_eq!(is_on(&part, "voice.feedback", 8), [0usize; 0], "{value}");
        part.set_value(named("voice.op3.coarse"), if value < 32.0 { 1.5 } else { value });
        assert_eq!(is_on(&part, "voice.op3.coarse", 32), [0usize; 0], "{value}");
    }
    part.patch.voice.operators[2].mode = Mode::Fixed;
    for value in 0..32u8 {
        part.set_value(named("voice.op3.coarse"), f64::from(value));
        assert_eq!(is_on(&part, "voice.op3.coarse", 4), [usize::from(value % 4)]);
    }
}

#[test]
fn what_the_other_selected_operators_have_is_marked_in_their_colours() {
    // Operator 3 is the one whose popover it is, and operator 2 is not selected.
    let selected = [0, 4, 3, 5, 2];
    let mut part = Part::initial(true);
    let mut give = |name: &str, values: [f64; 6]| {
        for (operator, value) in (1..=6).zip(values) {
            assert!(part.set_value(named(&format!("voice.op{operator}.{name}")), value));
        }
    };
    let levels = [99.0, 20.0, 55.0, 40.0, 75.0, -3.0];
    give("output_level", levels);
    let sensitivities = [1.0, 1.0, 5.0, 7.0, 1.0, 3.5];
    give("velocity_sensitivity", sensitivities);
    give("coarse", [6.0, 2.0, 1.0, 5.0, 13.0, 2.0]);
    // On the slider at each one's value, above the line and below it, and held within the scale.
    let picture = Picture::among((&part, &selected), named("voice.op3.output_level"));
    for y in [99, 112] {
        for (operator, level) in levels.iter().enumerate() {
            let row = picture.row(y, HUES[operator]);
            if [1, 2].contains(&operator) {
                assert_eq!(row, [], "{operator}");
                continue;
            }
            let middle = (level / 99.0).at_least(0.0).mul_add(WIDE - 36.0, 18.0);
            assert_eq!(row.len(), 3, "{operator}: {row:?}");
            assert!(
                (f64::from(row[1]) + 0.5 - middle).abs() <= 0.5,
                "{operator}: {row:?}, {middle}"
            );
        }
    }
    // At the foot of the button of each one's value, one beside another; none where that is no button's.
    let marks = |part: &Part, name: &str, y: usize| {
        let picture = Picture::among((part, &selected), named(name));
        HUES.map(|hue| picture.row(y, hue).first().copied())
    };
    let button = |index: f64, n: f64| {
        let left = 18.0 + index * 314.0 / 8.0 + 3.0 + 5.0 * n;
        Some(left.round())
    };
    let found = marks(&part, "voice.op3.velocity_sensitivity", 76 + 35).map(|x| x.map(f64::from));
    assert_eq!(
        found,
        [button(1.0, 0.0), None, None, button(7.0, 0.0), button(1.0, 1.0), None]
    );
    // Those of a fixed frequency's coarse ratio begin again after four.
    part.patch.voice.operators[2].mode = Mode::Fixed;
    let quarter = |index: f64, n: f64| Some((18.0 + index * 314.0 / 4.0 + 3.0 + 5.0 * n).round());
    let found = marks(&part, "voice.op3.coarse", 76 + 25).map(|x| x.map(f64::from));
    let expected = [
        quarter(2.0, 0.0),
        None,
        None,
        quarter(1.0, 1.0),
        quarter(1.0, 0.0),
        quarter(2.0, 1.0),
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_button_says_what_its_value_does() {
    let theme = plain();
    let mut part = Part::initial(true);
    for (name, value) in [("voice.op6.output_level", 99.0), ("voice.op3.coarse", 9.0)] {
        assert!(part.set_value(named(name), value));
    }
    let check = |part: &Part, name: &str, y: f64, size: f64, every: &[&str]| {
        let mut text = Text::new(Hinting::None, Stripes::None);
        let mut popover = Popover::new(of(name), Origin::default(), 1.25).unwrap();
        let (shapes, place) = by(&theme, &mut text, (part, &[]), &mut popover, SIZE, 1.0);
        let wide = 314.0 / f64::from(u32::try_from(every.len().min(8)).unwrap());
        for (index, words) in every.iter().enumerate() {
            let [row, column] = [index / 8, index % 8].map(|n| f64::from(u32::try_from(n).unwrap()));
            let middle = (column + 0.5).mul_add(wide, f64::from(place.left) + 18.0 - 2.0);
            let mut scene = Scene::new(Rect::new(0, 0, 1_200, 760));
            let mut paint = Paint {
                scene: &mut scene,
                text: &mut text,
                theme: &theme,
                grid: Grid(1.0),
                language: Language::English,
                lives: &mut Vec::new(),
            };
            // By the places of the letters alone, whatever their colour is.
            let y = row.mul_add(32.0, f64::from(place.top) + 76.0 + y);
            paint.centred(paint.style(Face::Mono, size), [middle, y, wide - 6.0], words);
            let letters: Vec<Rect> = scene.shapes().iter().map(Shape::bounds).collect();
            let row = shapes.iter().map(Shape::bounds).filter(|bounds| {
                let is_level = letters.iter().any(|own| own.bottom.abs_diff(bounds.bottom) <= 3);
                let [from, to] = [0.5, -0.5].map(|half: f64| half.mul_add(-wide, middle));
                let is_within = f64::from(bounds.left) > from + 2.0 && f64::from(bounds.right) < to - 2.0;
                is_level && is_within && bounds.right - bounds.left < 12
            });
            assert_eq!(row.collect::<Vec<Rect>>(), letters, "{name} {index}: {words}");
        }
    };
    let beta = ["0.00", "0.10", "0.20", "0.39", "0.79", "1.57", "3.14", "6.28"];
    check(&part, "voice.feedback", 30.0, 11.0, &beta);
    let ratios: Vec<String> = (1..32).map(|n: u8| n.to_string()).collect();
    let ratios: Vec<&str> = ["0.5"].into_iter().chain(ratios.iter().map(String::as_str)).collect();
    check(&part, "voice.op3.coarse", 18.0, 12.0, &ratios);
    // With as many decimals as the longest has room for.
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let softer: Vec<String> = (0..8u8)
        .map(|value| {
            let mut own = part.clone();
            own.set_value(named("voice.op3.velocity_sensitivity"), f64::from(value));
            Unit::Decibel.rounded(Quantity::Velocity(2).of(&own, &terms), 0)
        })
        .collect();
    let softer: Vec<&str> = softer.iter().map(String::as_str).collect();
    check(&part, "voice.op3.velocity_sensitivity", 30.0, 11.0, &softer);
    part.patch.voice.operators[2].mode = Mode::Fixed;
    check(&part, "voice.op3.coarse", 18.0, 12.0, &["1", "10", "100", "1000"]);
}

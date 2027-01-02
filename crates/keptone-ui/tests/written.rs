// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user writes in a value's popover, and what the keys do there (docs/UI.md §4.1.1).

mod drawn;

use drawn::Drawn;
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_model::id::PartParameter;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Event, Key, Modifiers, Pointer};
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::grid::Grid;
use keptone_ui::overview::SIZE;
use keptone_ui::paint::{Paint, Style};
use keptone_ui::popover::WIDE;
use keptone_ui::text::Face;
use keptone_ui::theme::Theme;
use keptone_ui::words::Language;
use std::ops::Range;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
/// The ground beside the inspector's titles, over which a wheel brings its last sections, and its first ones again.
const GROUND: [f64; 2] = [866.0, 100.0];
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// The output level of operator 3 in the inspector of a window as it opens, and its COARSE, and the canvas.
const OUTPUT: [f64; 2] = [950.0, 245.0];
const COARSE: [f64; 2] = [900.0, 160.0];
const CANVAS: [f64; 2] = drawn::CANVAS;

fn of(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).unwrap())
}

/// An editor whose operator 3 modulates and is selected, with an output level of 74.
fn editor(plugin: &Plugin) -> Drawn {
    let mut state = State::new();
    for part in state.parts_mut() {
        part.patch.voice.algorithm = Algorithm::new(18).unwrap();
        assert!(part.set_value(PartParameter::of_name("voice.op3.output_level").unwrap(), 74.0));
    }
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(drawn::OPERATOR);
    drawn
}

/// Where the popover lies in a frame, if there is one, by its left and its upper edge.
fn popover(drawn: &mut Drawn) -> Option<[f64; 2]> {
    let shapes = drawn.show(0).0;
    let mut every = shapes.iter().map(Shape::bounds);
    let ground = every.rfind(|bounds| bounds.right - bounds.left == 342 && bounds.bottom - bounds.top > 100)?;
    Some([ground.left - 2, ground.top - 1].map(f64::from))
}

/// The middle of the buttons of a popover with a slider: a step back, a step on, going back and being done.
fn button(drawn: &mut Drawn, which: usize) -> [f64; 2] {
    let [left, top] = popover(drawn).unwrap();
    let places = [
        [35.0, 170.0],
        [WIDE - 35.0, 170.0],
        [WIDE - 135.0, 263.0],
        [WIDE - 55.0, 263.0],
    ];
    [left + places[which][0], top + places[which][1]]
}

/// What the user has moved since this was asked last.
fn told(plugin: &Plugin) -> Vec<Edit> {
    plugin.attend().map_or_else(Vec::new, |attended| attended.edits)
}

/// A movement of a value to another one.
fn moved(parameter: Parameter, value: f64) -> [Edit; 3] {
    [
        Edit::Begin(parameter),
        Edit::Value(parameter, value),
        Edit::End(parameter),
    ]
}

/// The shapes within the field of a popover with a slider, whose ground and border lie beyond them.
fn field(drawn: &mut Drawn) -> Vec<Shape> {
    let [left, top] = popover(drawn).unwrap().map(|side| drawn::pixels(side).cast_signed());
    let place = Rect::new(left + 62, top + 156, left + 284, top + 184);
    let shapes = drawn.show(0).0;
    // Above the popover's ground, below which the graph may lie.
    let ground = shapes
        .iter()
        .rposition(|shape| shape.bounds().right - shape.bounds().left == 342);
    let own = shapes[ground.unwrap()..].iter();
    own.filter(|shape| shape.bounds().within(place) == shape.bounds())
        .copied()
        .collect()
}

/// Where a text begins in the field, and how wide each of its signs is.
fn begin(drawn: &mut Drawn) -> [f64; 2] {
    let [left, _] = popover(drawn).unwrap();
    let theme = Theme::membrane();
    let mut scene = Scene::new(Rect::new(0, 0, 1_200, 760));
    let mut paint = Paint {
        scene: &mut scene,
        text: &mut drawn.text,
        theme: &theme,
        grid: Grid(1.0),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    let (label, style) = (paint.label(), paint.style(Face::Mono, 14.0));
    let from = left + 70.0 + paint.width(label, "TYPE") + 8.0;
    [from, paint.width(style, "0")]
}

/// What the field has with a text in it, of which some signs are selected or before one of which the cursor stands, and
/// with what that comes to.
fn with(drawn: &mut Drawn, text: &str, selected: Range<usize>, cursor: Option<usize>, comes_to: &str) -> Vec<Shape> {
    let ([left, top], [from, wide]) = (popover(drawn).unwrap(), begin(drawn));
    let theme = Theme::membrane();
    let mut scene = Scene::new(Rect::new(0, 0, 1_200, 760));
    let mut paint = Paint {
        scene: &mut scene,
        text: &mut drawn.text,
        theme: &theme,
        grid: Grid(1.0),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    let (to, y) = (left + WIDE - 70.0, top + 174.5);
    paint.words(paint.label(), [left + 70.0, y], "TYPE");
    // In half of the field at the most.
    paint.cut_before(paint.beside(Face::Mono, 11.0), [to, y, 0.5 * (to - from)], comes_to);
    let style = paint.style(Face::Mono, 14.0);
    let at = |n: usize| f64::from(u32::try_from(n).unwrap()).mul_add(wide, from);
    let place = |from: f64, to: f64| [from, top + 161.0, to - from, 18.0];
    if !selected.is_empty() {
        paint.solid(place(at(selected.start), at(selected.end)), theme.accent);
    }
    for (n, sign) in text.chars().enumerate() {
        let colour = if selected.contains(&n) {
            theme.accent_ink
        } else {
            theme.text
        };
        paint.words(Style { colour, ..style }, [at(n), y], &sign.to_string());
    }
    if let Some(cursor) = cursor {
        paint.solid(place(at(cursor), at(cursor) + 1.0), theme.text);
    }
    scene.shapes().to_vec()
}

#[test]
fn a_value_is_written_by_its_number_or_by_what_it_does() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    told(&plugin);
    for (text, value) in [
        ("79", 79.0),
        ("-18.81dB", 74.0),
        ("2.2rad", 79.0),
        // A comma is a point.
        ("50,5", 50.5),
        // Beyond the scale.
        ("120", 120.0),
        ("-3", -3.0),
    ] {
        drawn.click(OUTPUT);
        drawn.write(text);
        // Nothing moves until it is entered.
        assert_eq!(told(&plugin), [], "{text}");
        drawn.key(Key::Enter, NONE);
        assert_eq!(told(&plugin), moved(level, value), "{text}");
        assert_eq!((popover(&mut drawn), plugin.value(level)), (None, Some(value)));
    }
}

#[test]
fn a_value_goes_to_the_clipboard_and_comes_from_it() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    told(&plugin);
    let control = Modifiers { control: true, ..NONE };
    drawn.click(OUTPUT);
    drawn.write("79");
    for (key, board) in [('a', None), ('c', Some("79"))] {
        drawn.key(Key::Letter(key), control);
        assert_eq!(drawn.board.as_deref(), board);
    }
    drawn.board = Some("50.5".into());
    drawn.key(Key::Letter('v'), control);
    drawn.key(Key::Enter, NONE);
    assert_eq!(told(&plugin), moved(level, 50.5));
}

#[test]
fn what_says_nothing_new_moves_nothing() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    // A value with more figures than its number has.
    drawn.click(OUTPUT);
    drawn.write("-19.00dB");
    drawn.key(Key::Enter, NONE);
    let value = plugin.value(level).unwrap();
    assert!(value.fract() != 0.0 && (value * 1e3).fract() != 0.0, "{value}");
    told(&plugin);
    let shown = format!("{value:.3}");
    let texts = [
        String::new(),
        "1\u{8}".into(),
        "1\u{8} ".into(),
        shown.trim_end_matches('0').to_owned(),
    ];
    for text in &texts {
        for is_done in [false, true] {
            drawn.click(OUTPUT);
            for sign in text.chars() {
                if sign == '\u{8}' {
                    drawn.key(Key::Backspace, NONE);
                } else {
                    drawn.write(&sign.to_string());
                }
            }
            if is_done {
                let done = button(&mut drawn, 3);
                drawn.click(done);
            } else {
                drawn.key(Key::Enter, NONE);
            }
            assert_eq!((popover(&mut drawn), told(&plugin)), (None, vec![]), "{text:?}");
            assert_eq!(plugin.value(level), Some(value));
        }
    }
}

#[test]
fn what_is_no_value_stays_to_be_put_right() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    told(&plugin);
    drawn.click(OUTPUT);
    drawn.write("79z");
    drawn.key(Key::Enter, NONE);
    let done = button(&mut drawn, 3);
    drawn.click(done);
    assert_eq!(field(&mut drawn), with(&mut drawn, "79z", 0..0, None, "not a value"));
    assert_eq!(told(&plugin), []);
    drawn.key(Key::Backspace, NONE);
    drawn.key(Key::Enter, NONE);
    assert_eq!(
        (popover(&mut drawn), told(&plugin)),
        (None, moved(level, 79.0).to_vec())
    );
    // Whoever closes the popover otherwise has it forgotten.
    drawn.click(OUTPUT);
    drawn.write("12z");
    drawn.click(CANVAS);
    assert_eq!((popover(&mut drawn), told(&plugin)), (None, vec![]));
    drawn.click(OUTPUT);
    assert_eq!(field(&mut drawn), with(&mut drawn, "79", 0..0, None, ""));
}

#[test]
fn whoever_goes_on_elsewhere_enters_what_is_written() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    told(&plugin);
    // Beside the popover, on the value itself and on another one, whose popover opens.
    for (value, beside, is_open) in [(60.0, CANVAS, false), (61.0, OUTPUT, false), (62.0, COARSE, true)] {
        drawn.click(OUTPUT);
        drawn.write(&value.to_string());
        drawn.click(beside);
        assert_eq!(
            (told(&plugin), popover(&mut drawn).is_some()),
            (moved(level, value).to_vec(), is_open)
        );
    }
    drawn.key(Key::Escape, NONE);
    // A step goes on from what is written, by a button and by a key.
    drawn.click(OUTPUT);
    drawn.write("40");
    let more = button(&mut drawn, 1);
    drawn.click(more);
    // Both of its movements have come to one by the time that the host is told.
    assert_eq!(told(&plugin), moved(level, 41.0));
    drawn.write("30");
    drawn.key(Key::Down, NONE);
    drawn.rest();
    assert_eq!(told(&plugin), moved(level, 29.0));
    // What says the value itself takes the place of a text.
    drawn.write("55");
    let [left, top] = popover(&mut drawn).unwrap();
    drawn.click([left + 18.0, top + 106.0]);
    assert_eq!(told(&plugin), moved(level, 0.0));
    assert_eq!(field(&mut drawn), with(&mut drawn, "0", 0..0, None, ""));
    // And so does a wheel, over the slider and over the field.
    for (y, value) in [(106.0, 1.0), (170.0, 2.0)] {
        drawn.write("55");
        drawn.turn([left + 100.0, top + y], 1.0);
        drawn.rest();
        assert_eq!(told(&plugin), moved(level, value));
    }
    drawn.key(Key::Enter, NONE);
    assert_eq!(told(&plugin), []);
    drawn.click(COARSE);
    let [left, top] = popover(&mut drawn).unwrap();
    drawn.write("5");
    drawn.click([left + 18.0 + 3.0 * 39.25 + 10.0, top + 90.0]);
    drawn.key(Key::Enter, NONE);
    assert_eq!(told(&plugin), moved(of("voice.op3.coarse"), 3.0));
}

#[test]
fn escape_goes_back_to_what_there_was() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    drawn.click(OUTPUT);
    drawn.key(Key::Up, NONE);
    drawn.write("12");
    drawn.rest();
    told(&plugin);
    drawn.key(Key::Escape, NONE);
    assert_eq!(
        (popover(&mut drawn), told(&plugin)),
        (None, moved(level, 74.0).to_vec())
    );
    drawn.click(OUTPUT);
    drawn.write("12");
    drawn.key(Key::Escape, NONE);
    assert_eq!((popover(&mut drawn), told(&plugin)), (None, vec![]));
}

#[test]
fn keys_step_a_value() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    told(&plugin);
    let mut steps = |(notches, field): (f64, [f64; 2]), parameter: Parameter, steps: &[(Key, Modifiers, f64)]| {
        drawn.turn(GROUND, notches);
        drawn.click(field);
        for (key, keys, value) in steps {
            let before = plugin.value(parameter).unwrap();
            drawn.key(*key, *keys);
            drawn.rest();
            let expected = if before.to_bits() == value.to_bits() {
                vec![]
            } else {
                moved(parameter, *value).to_vec()
            };
            assert_eq!(told(&plugin), expected, "{key:?} {keys:?}");
        }
        drawn.key(Key::Enter, NONE);
    };
    steps(
        (0.0, OUTPUT),
        level,
        &[
            (Key::Up, NONE, 75.0),
            (Key::Right, NONE, 76.0),
            (Key::Down, NONE, 75.0),
            (Key::Left, NONE, 74.0),
            (Key::PageUp, NONE, 84.0),
            (Key::PageUp, NONE, 94.0),
            (Key::PageUp, NONE, 99.0),
            (Key::Up, NONE, 99.0),
            (Key::PageDown, NONE, 89.0),
            (Key::Up, SHIFT, 89.1),
            (Key::PageDown, SHIFT, 88.1),
            // From between two steps to the next.
            (Key::Up, NONE, 89.0),
            (Key::Home, NONE, 0.0),
            (Key::Down, NONE, 0.0),
            (Key::End, NONE, 99.0),
            (Key::Tab, NONE, 99.0),
        ],
    );
    // In rows of buttons upwards is the row above.
    let coarse = of("voice.op3.coarse");
    steps(
        (0.0, COARSE),
        coarse,
        &[
            (Key::Right, NONE, 2.0),
            (Key::Down, NONE, 10.0),
            (Key::Down, NONE, 18.0),
            (Key::Up, NONE, 10.0),
            (Key::Left, NONE, 9.0),
            (Key::End, NONE, 31.0),
            (Key::Down, NONE, 31.0),
            (Key::Home, NONE, 0.0),
        ],
    );
    // And in one row it is the next one.
    let velocity = of("voice.op3.velocity_sensitivity");
    let up = [(Key::Up, NONE, 1.0), (Key::Right, NONE, 2.0), (Key::Down, NONE, 1.0)];
    steps((-100.0, [900.0, 580.0]), velocity, &up);
}

#[test]
fn the_field_shows_what_is_written_and_what_that_comes_to() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    drawn.click(OUTPUT);
    drawn.go([1.0, 1.0]);
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..0, None, ""));
    // The value itself by what it does, and what it does by the value.
    for (text, comes_to) in [
        ("79", "2.221 rad"),
        ("0", "0.000 rad"),
        ("-15dB", "= 79"),
        ("1.44rad", "= 74"),
        ("50,5", "0.188 rad"),
        ("73.9999", "1.440 rad"),
        ("7a", "not a value"),
        ("3ms", "not a value"),
    ] {
        drawn.key(Key::Letter('a'), Modifiers { control: true, ..NONE });
        drawn.write(text);
        let expected = with(&mut drawn, text, 0..0, None, comes_to);
        assert_eq!(field(&mut drawn), expected, "{text}");
    }
    // What stands there already comes to nothing new.
    for _ in 0..3 {
        drawn.key(Key::Backspace, NONE);
    }
    assert_eq!(field(&mut drawn), with(&mut drawn, "", 0..0, None, ""));
    drawn.write("74");
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..0, None, ""));
    // The cursor is there while the window has the keyboard, and what is selected always.
    drawn.event(Event::Focused(true));
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..0, Some(2), ""));
    drawn.key(Key::Left, NONE);
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..0, Some(1), ""));
    drawn.key(Key::Left, SHIFT);
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..1, None, ""));
    drawn.event(Event::Focused(false));
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..1, None, ""));
    drawn.key(Key::Right, NONE);
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..0, None, ""));
    // A value that has a name has that, by which it may be written as well.
    for (text, comes_to) in [("39", "C3"), ("c4", "= 51")] {
        drawn.key(Key::Escape, NONE);
        drawn.turn(GROUND, -100.0);
        drawn.click([900.0, 414.0]);
        drawn.write(text);
        assert_eq!(field(&mut drawn), with(&mut drawn, text, 0..0, None, comes_to));
    }
    // One with many figures has as many as half of the field has room for, whatever is seen of the text.
    drawn.key(Key::Escape, NONE);
    drawn.turn(GROUND, 100.0);
    drawn.click([1_010.0, 160.0]);
    drawn.write("-99999999.5%");
    let expected = with(&mut drawn, "", 0..0, None, "= -99999999.5");
    assert_eq!(field(&mut drawn)[..expected.len()], expected);
}

#[test]
fn the_pointer_sets_the_cursor_and_selects() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    drawn.event(Event::Focused(true));
    drawn.click(OUTPUT);
    let ([_, top], [first, wide]) = (popover(&mut drawn).unwrap(), begin(&mut drawn));
    let at = |signs: f64| [wide.mul_add(signs, first), top + 170.0];
    // There is none before somebody writes.
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..0, None, ""));
    // The first time all of it is selected, wherever it is pressed, or what the pointer passes from there on.
    drawn.press(at(1.1), NONE);
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 0..2, None, ""));
    drawn.point(Pointer::Moved(at(3.0), NONE));
    assert_eq!(field(&mut drawn), with(&mut drawn, "74", 1..2, None, ""));
    drawn.release(at(3.0));
    // Whatever is written takes its place.
    drawn.write("9");
    assert_eq!(field(&mut drawn), with(&mut drawn, "79", 0..0, Some(2), "2.221 rad"));
    drawn.key(Key::Letter('a'), Modifiers { control: true, ..NONE });
    drawn.write("1.2345");
    // Then the cursor stands between the two signs to whose edge it is nearest, and before or behind them all.
    for (place, cursor) in [(2.1, 2), (2.45, 2), (2.55, 3), (0.1, 0), (5.9, 6), (14.0, 6), (-4.0, 0)] {
        drawn.click(at(place));
        let expected = with(&mut drawn, "1.2345", 0..0, Some(cursor), "0.000 rad");
        assert_eq!(field(&mut drawn), expected, "{place}");
    }
    // What the pointer passes is selected, to either side of where it was pressed, and also beyond the field.
    drawn.press(at(3.0), NONE);
    for (place, selected) in [(5.0, 3..5), (4.1, 3..4), (1.0, 1..3), (-9.0, 0..3), (90.0, 3..6)] {
        drawn.point(Pointer::Moved(at(place), NONE));
        let expected = with(&mut drawn, "1.2345", selected.clone(), None, "0.000 rad");
        assert_eq!(field(&mut drawn), expected, "{selected:?}");
    }
    drawn.release(at(90.0));
    // With Shift held a press selects up to there.
    drawn.click(at(1.0));
    drawn.press(at(4.0), SHIFT);
    drawn.release(at(4.0));
    drawn.write("0");
    drawn.click(at(4.0));
    drawn.write("z");
    drawn.click(at(2.0));
    assert_eq!(
        field(&mut drawn),
        with(&mut drawn, "1045z", 0..0, Some(2), "not a value")
    );
}

#[test]
fn a_long_text_goes_to_the_left_for_its_cursor_to_be_seen() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    drawn.event(Event::Focused(true));
    drawn.click(OUTPUT);
    let [left, _] = popover(&mut drawn).unwrap();
    drawn.write("1");
    let short = field(&mut drawn);
    let begin = short.last().unwrap().bounds().left;
    for _ in 0..80 {
        drawn.write("9");
        let shapes = field(&mut drawn);
        // The cursor comes last, within the field's border, and what lies before the text is as it was.
        let cursor = shapes.last().unwrap().bounds();
        assert!(
            cursor.right - cursor.left == 1 && f64::from(cursor.right) < left + 284.0,
            "{cursor:?}"
        );
        assert_eq!(shapes[..4], short[..4]);
        assert!(shapes[4..].iter().all(|shape| shape.bounds().left >= begin - 9));
        // Nor does any of it lie over what it comes to.
        let mut places: Vec<Rect> = shapes.iter().map(Shape::bounds).collect();
        places.sort_by_key(|place| place.left);
        let is_apart = |two: &[Rect]| two[1].left >= two[0].right - 2;
        assert!(places.windows(2).all(is_apart), "{places:?}");
    }
    drawn.key(Key::Home, NONE);
    let cursor = field(&mut drawn).last().unwrap().bounds();
    assert!((cursor.left - (begin - 8)).abs() <= 1, "{cursor:?}");
}

#[test]
fn an_editor_takes_the_keyboard_while_a_popover_is_open() {
    let plugin = Plugin::new();
    let mut drawn = editor(&plugin);
    let level = of("voice.op3.output_level");
    told(&plugin);
    // Without one keys do nothing.
    assert!(!drawn.takes_keys());
    for event in [
        Event::Written('5'),
        Event::Key(Key::Up, NONE),
        Event::Key(Key::Enter, NONE),
        Event::Key(Key::Escape, NONE),
        Event::Focused(true),
    ] {
        assert!(!drawn.event(event), "{event:?}");
    }
    assert_eq!((told(&plugin), popover(&mut drawn)), (vec![], None));
    for closes in [Key::Enter, Key::Escape] {
        drawn.click(OUTPUT);
        assert!(drawn.takes_keys());
        // What it hears then may be seen.
        assert!(drawn.event(Event::Key(Key::Up, NONE)));
        assert!(drawn.event(Event::Written('5')) && drawn.event(Event::Focused(true)));
        drawn.key(closes, NONE);
        assert!(!drawn.takes_keys());
    }
    assert_eq!(plugin.value(level), Some(5.0));
    // Another state has it no more.
    drawn.click(OUTPUT);
    plugin.load(state::write(&State::new()).as_bytes()).unwrap();
    drawn.show(0);
    assert!(!drawn.takes_keys());
}

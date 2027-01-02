// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What keys do in the editor (docs/UI.md §6): they reach everything that a pointer does and do there what a click does;
//! when it has the keyboard, and where a frame shows that they are.

mod drawn;

use drawn::{Drawn, moved, part};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_model::id::{Area, PartParameter};
use keptone_platform::{Event, Key, Modifiers, Takes};
use keptone_render::scene::{Rect, Shape};
use keptone_ui::overview::{Keyboard, LEAST, SIZE};
use keptone_ui::thread::Content;
use std::collections::BTreeSet;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };

/// The button that opens the settings.
const GEAR: [f64; 2] = [SIZE[0] - 28.0, 25.0];

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// An editor that has the keyboard for as long as its user goes about in it, as it has by now.
fn entered(plugin: &Plugin, size: [f64; 2]) -> Drawn {
    let mut drawn = Drawn::new(plugin, size, 1.0);
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.event(Event::Focused(true));
    drawn
}

/// The place in which the line lies by which a frame shows where the keys are: four rectangles of two pixels one behind
/// another, of which the first two go as far as both others together.
fn ring(shapes: &[Shape]) -> Option<[i32; 4]> {
    shapes.windows(4).find_map(|sides| {
        let sides: Vec<Rect> = sides.iter().map(Shape::bounds).collect();
        let [upper, lower, left, right] = sides.as_slice() else {
            return None;
        };
        let whole = Rect::new(upper.left, upper.top, lower.right, lower.bottom);
        let expected = [
            Rect::new(whole.left, whole.top, whole.right, whole.top + 2),
            Rect::new(whole.left, whole.bottom - 2, whole.right, whole.bottom),
            Rect::new(whole.left, whole.top, whole.left + 2, whole.bottom),
            Rect::new(whole.right - 2, whole.top, whole.right, whole.bottom),
        ];
        let is_one = whole.bottom - whole.top > 8 && [*upper, *lower, *left, *right] == expected;
        is_one.then_some([whole.left, whole.top, whole.right, whole.bottom])
    })
}

/// The same of the next frame, which then has one.
fn at(drawn: &mut Drawn) -> [i32; 4] {
    ring(&drawn.show(0).0).unwrap()
}

/// The ways to every place to which keys go, by how many regions and how many places in the last one, with where each is.
fn ways(drawn: &mut Drawn) -> Vec<([usize; 2], [i32; 4])> {
    let (mut firsts, mut every) = (Vec::new(), Vec::new());
    for region in 1.. {
        drawn.event(Event::Key(Key::Tab, NONE));
        drawn.event(Event::Key(Key::Home, NONE));
        let first = at(drawn);
        if firsts.contains(&first) {
            break;
        }
        firsts.push(first);
        let mut last = None;
        for place in 0.. {
            let own = at(drawn);
            if last == Some(own) {
                break;
            }
            every.push(([region, place], own));
            last = Some(own);
            drawn.event(Event::Key(Key::Right, NONE));
        }
    }
    every
}

/// Goes one of the ways.
fn go(drawn: &mut Drawn, [regions, places]: [usize; 2]) {
    let tabs = core::iter::repeat_n(Key::Tab, regions);
    let rights = core::iter::repeat_n(Key::Right, places);
    for key in tabs.chain([Key::Home]).chain(rights) {
        drawn.event(Event::Key(key, NONE));
    }
    drawn.show(0);
}

#[test]
fn enter_does_what_a_click_does_wherever_keys_go() {
    /// What there is before: nothing more than at first, an operator with its panel, and the settings.
    const BEFORE: [&[[f64; 2]]; 3] = [&[], &[drawn::OPERATOR, [474.0, 264.0]], &[GEAR]];
    for clicks in BEFORE {
        let opened = |plugin: &Plugin| {
            let mut drawn = entered(plugin, SIZE);
            // With what the settings have where the user has files.
            drawn.look.folder = Some("/home/user/Keptone".into());
            for at in clicks {
                drawn.click(*at);
            }
            drawn.go([1.0, 1.0]);
            drawn
        };
        let new = || {
            let plugin = Plugin::new();
            plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
            plugin
        };
        let every = ways(&mut opened(&new()));
        // One in seven where nobody has optimised the program.
        let step = if cfg!(debug_assertions) { 7 } else { 1 };
        // What lies below the panel is reached by keys alone.
        let is_below = |[left, top, right, bottom]: [i32; 4]| {
            // A node, or its wheel, with the line about it.
            let is_of_the_graph = [[118, 66], [30, 30]].contains(&[right - left, bottom - top]);
            clicks.len() > 1 && is_of_the_graph && left < 340
        };
        let every = every.into_iter().filter(|(_, own)| !is_below(*own));
        for (way, [left, top, right, bottom]) in every.step_by(step) {
            let (first, second) = (new(), new());
            let (mut by_keys, mut by_pointer) = (opened(&first), opened(&second));
            // Both go there, as a view may move for that.
            go(&mut by_keys, way);
            go(&mut by_pointer, way);
            by_keys.key(Key::Enter, NONE);
            // A row of the table is clicked where it has no value.
            let middle = if right - left > 700 {
                f64::from(left) + 6.0
            } else {
                0.5 * f64::from(left + right)
            };
            by_pointer.click([middle, 0.5 * f64::from(top + bottom)]);
            by_pointer.go([1.0, 1.0]);
            by_keys.go([1.0, 1.0]);
            let last = |drawn: &mut Drawn| {
                drawn.event(Event::Focused(false));
                drawn.show(0).0
            };
            let is_same = last(&mut by_keys) == last(&mut by_pointer);
            assert!(is_same, "{way:?} at {left}, {top}");
            assert_eq!(moved(&first), moved(&second), "{way:?}");
            assert_eq!(by_keys.exports, by_pointer.exports, "{way:?}");
        }
    }
}

#[test]
fn a_theme_is_written_out_by_keys() {
    let plugin = Plugin::new();
    let opened = || {
        let mut drawn = entered(&plugin, SIZE);
        drawn.look.folder = Some("/home/user/Keptone".into());
        drawn.click(GEAR);
        drawn.go([1.0, 1.0]);
        drawn
    };
    let asks = |way: [usize; 2]| {
        let mut drawn = opened();
        go(&mut drawn, way);
        drawn.key(Key::Enter, NONE);
        drawn.exports
    };
    // By one of all the places to which keys go there.
    let every = ways(&mut opened());
    assert_eq!(every.into_iter().map(|(way, _)| asks(way)).sum::<usize>(), 1);
}

/// Gives a value where the keys are, one that it does not have, or presses what is there, and says what has moved.
fn moves(drawn: &mut Drawn, plugin: &Plugin) -> Vec<Parameter> {
    for sign in ['7', '8'] {
        drawn.event(Event::Written(sign));
        if drawn.editor.takes_keys() != Takes::Text {
            break;
        }
        drawn.key(Key::Enter, NONE);
        let own = moved(plugin);
        if !own.is_empty() {
            return own;
        }
    }
    drawn.key(Key::Enter, NONE);
    moved(plugin)
}

/// Goes through what is left of a region from where the keys are, and moves everything there but what is passed over.
fn through(drawn: &mut Drawn, plugin: &Plugin, passes_over: impl Fn([i32; 4]) -> bool) -> BTreeSet<String> {
    let (mut found, mut last) = (BTreeSet::new(), None);
    loop {
        let own = at(drawn);
        if last == Some(own) {
            return found;
        }
        last = Some(own);
        if !passes_over(own) {
            found.extend(moves(drawn, plugin).into_iter().map(Parameter::name));
        }
        drawn.event(Event::Key(Key::Right, NONE));
    }
}

#[test]
fn every_value_is_to_be_written_by_keys() {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
    let mut drawn = entered(&plugin, SIZE);
    // The header, the graph, the table, the inspector and the strip, of which the graph has buttons beside its nodes.
    let every = ways(&mut drawn);
    let nodes = every
        .iter()
        .filter(|([region, _], [left, _, right, _])| *region == 2 && right - left > 100);
    let nodes: Vec<usize> = nodes.map(|([_, place], _)| *place).collect();
    assert_eq!((nodes.len(), every.last().unwrap().0[0]), (6, 5));
    let mut drawn = entered(&plugin, SIZE);
    go(&mut drawn, [1, 0]);
    let mut found = BTreeSet::new();
    // What closes the inspector and what opens a panel stand in its head.
    let is_button = |[left, top, ..]: [i32; 4]| left > 1_100 && top < 90;
    for node in nodes {
        go(&mut drawn, [1, node]);
        drawn.key(Key::Enter, NONE);
        go(&mut drawn, [2, 0]);
        found.append(&mut through(&mut drawn, &plugin, is_button));
        go(&mut drawn, [2, 0]);
    }
    // The tabs of the strip.
    go(&mut drawn, [4, 0]);
    for tab in 0..7 {
        go(&mut drawn, [5, tab]);
        drawn.key(Key::Enter, NONE);
        // The one that has been there is folded by that.
        if at(&mut drawn)[1] > 700 {
            drawn.key(Key::Enter, NONE);
        }
        let names = at(&mut drawn)[1];
        found.append(&mut through(&mut drawn, &plugin, |[_, top, ..]| top == names));
    }
    // The two buttons of the algorithm in the header, behind the parts' numbers and before what takes a step back.
    go(&mut drawn, [1, 0]);
    let is_other = |[left, ..]: [i32; 4]| !(600..670).contains(&left);
    found.append(&mut through(&mut drawn, &plugin, is_other));
    let is_there = |own: &PartParameter| !matches!(own.area(), Area::Supplement | Area::Graph);
    let every = PartParameter::all(6)
        .filter(is_there)
        .map(|own| Parameter::Part(0, own).name());
    let every: BTreeSet<String> = every.collect();
    assert_eq!(&every - &found, BTreeSet::new());
    assert_eq!(&found - &every, BTreeSet::new());
}

#[test]
fn the_keyboard_is_the_host_s_until_something_is_written() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    let takes = |drawn: &mut Drawn, event: Event| {
        let is_other = drawn.event(event);
        drawn.show(0);
        (is_other, drawn.editor.takes_keys())
    };
    drawn.click(drawn::CANVAS);
    // Whatever a window hears, that the user goes about by keys is another setting's.
    let still = drawn.show(0).0;
    for event in [
        Event::Focused(true),
        Event::Key(Key::Tab, NONE),
        Event::Key(Key::Right, NONE),
        Event::Key(Key::Enter, NONE),
        Event::Key(Key::Letter('z'), CONTROL),
        Event::Written('7'),
    ] {
        assert_eq!(takes(&mut drawn, event), (false, Takes::None), "{event:?}");
    }
    let is_still = drawn.show(0).0 == still;
    assert!(is_still);
    drawn.look.settings.keyboard = Keyboard::Editor;
    assert_eq!(takes(&mut drawn, Event::Focused(false)), (false, Takes::None));
    // A click has it take the keyboard, by whichever button, and what it is about says of which keys it has a use.
    for (at, keys) in [
        (drawn::CANVAS, Takes::Ways),
        ([700.0, 25.0], Takes::Ways),
        (GEAR, Takes::Ways),
        ([900.0, 251.0], Takes::Text),
        (GEAR, Takes::Ways),
    ] {
        drawn.click(at);
        assert_eq!(drawn.editor.takes_keys(), keys, "{at:?}");
    }
    assert_eq!(takes(&mut drawn, Event::Focused(true)), (true, Takes::Ways));
    // Until the user goes elsewhere, or gives it back.
    assert_eq!(takes(&mut drawn, Event::Focused(false)), (true, Takes::None));
    assert_eq!(takes(&mut drawn, Event::Key(Key::Tab, NONE)), (false, Takes::None));
    drawn.click(drawn::CANVAS);
    assert_eq!(takes(&mut drawn, Event::Key(Key::Escape, NONE)), (true, Takes::None));
    // Or comes by the desktop's own ways.
    assert_eq!(takes(&mut drawn, Event::Focused(true)), (true, Takes::Ways));
    drawn.look.settings.keyboard = Keyboard::Editing;
    drawn.show(0);
    assert_eq!(drawn.editor.takes_keys(), Takes::None);
}

/// The value whose popover is open, by the border of its field in the inspector.
fn is_open(drawn: &mut Drawn, [left, top, wide, high]: [f64; 4]) -> bool {
    drawn.has(|paint| paint.field([left, top, wide, high], paint.theme.accent))
}

/// The first three fields of an operator in the inspector, and the next one.
const FIELDS: [[f64; 4]; 4] = [
    [874.0, 131.0, 100.0, 54.0],
    [980.0, 131.0, 100.0, 54.0],
    [1_086.0, 131.0, 100.0, 54.0],
    [874.0, 219.0, 153.0, 54.0],
];

#[test]
fn tab_takes_what_is_written_and_goes_on_to_the_next_value() {
    let plugin = Plugin::new();
    for keyboard in [Keyboard::Editing, Keyboard::Editor] {
        plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
        let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
        drawn.look.settings.keyboard = keyboard;
        drawn.show(0);
        drawn.click(drawn::OPERATOR);
        drawn.click([900.0, 160.0]);
        drawn.event(Event::Focused(true));
        moved(&plugin);
        let of = |name: &str| Parameter::Part(0, named(&format!("voice.op3.{name}")));
        let written = [("coarse", "14", 14.0), ("fine", "25", 25.0), ("detune", "3", 3.0)];
        for (place, (name, text, value)) in FIELDS.iter().zip(written) {
            assert!(is_open(&mut drawn, *place), "{name}");
            drawn.write(text);
            drawn.key(Key::Tab, NONE);
            assert_eq!(moved(&plugin), [of(name)]);
            assert_eq!(plugin.value(of(name)), Some(value));
        }
        // Each is a step of its own, and each value has had one popover.
        assert!(is_open(&mut drawn, FIELDS[3]));
        // What says no value stays to be put right, and with Shift it goes back.
        drawn.write("much");
        drawn.key(Key::Tab, NONE);
        assert!(is_open(&mut drawn, FIELDS[3]));
        for _ in 0..4 {
            drawn.key(Key::Backspace, NONE);
        }
        drawn.write("77");
        for place in FIELDS[..3].iter().rev() {
            drawn.key(Key::Tab, SHIFT);
            assert!(is_open(&mut drawn, *place));
        }
        assert_eq!(moved(&plugin), [of("output_level")]);
        assert_eq!(drawn.editor.takes_keys(), Takes::Text);
        // Beyond the first one lies the last, which the view has to show then.
        drawn.key(Key::Tab, SHIFT);
        assert!(!is_open(&mut drawn, FIELDS[0]));
        drawn.key(Key::Tab, NONE);
        let [left, _, wide, high] = FIELDS[0];
        let mut tops = (100..140u8).map(f64::from);
        let top = tops.find(|top| is_open(&mut drawn, [left, *top, wide, high])).unwrap();
        // Its popover is no place that the keys are about beside it.
        assert_eq!(ring(&drawn.show(0).0), None);
        drawn.key(Key::Enter, NONE);
        let expected = if keyboard == Keyboard::Editor {
            let top = i32::try_from(drawn::pixels(top)).unwrap();
            (Takes::Numbers, Some([871, top - 3, 977, top + 57]))
        } else {
            (Takes::None, None)
        };
        assert_eq!((drawn.editor.takes_keys(), ring(&drawn.show(0).0)), expected);
        // A text that has been asked for there, and comes late, opens none of them again.
        drawn.board = Some("7".into());
        assert!(!drawn.paste());
        assert_eq!((drawn.editor.takes_keys(), ring(&drawn.show(0).0)), expected);
    }
}

#[test]
fn the_cells_of_the_table_are_written_one_after_another() {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    // From the level of operator 2 to the first value of the next one, above whose table the popovers stand.
    drawn.click([440.0, 512.0]);
    let level = Parameter::Part(0, named("voice.op2.output_level"));
    let coarse = Parameter::Part(0, named("voice.op3.coarse"));
    let popover = |drawn: &mut Drawn| {
        let shapes = drawn.show(0).0;
        let mut every = shapes.iter().map(Shape::bounds);
        every
            .rfind(|own| own.right - own.left == 342 && own.bottom - own.top > 100)
            .unwrap()
    };
    for (own, text, value) in [(level, "66", 66.0), (coarse, "9", 9.0)] {
        let place = popover(&mut drawn);
        assert!(place.bottom < 453 && place.top > 52, "{place:?}");
        drawn.write(text);
        drawn.key(Key::Tab, NONE);
        assert_eq!((moved(&plugin), plugin.value(own)), (vec![own], Some(value)));
    }
}

#[test]
fn a_step_is_taken_back_by_its_keys() {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
    let mut drawn = entered(&plugin, SIZE);
    let level = || part(&plugin).patch.voice.operators[0].output_level.get();
    drawn.click(drawn::LOWER);
    drawn.click([950.0, 245.0]);
    drawn.write("50");
    drawn.key(Key::Enter, NONE);
    let both = Modifiers { shift: true, ..CONTROL };
    assert_eq!(level().to_bits(), 50f64.to_bits());
    for (letter, keys, value) in [
        ('z', CONTROL, 99.0),
        ('z', both, 50.0),
        ('z', CONTROL, 99.0),
        ('y', CONTROL, 50.0),
        ('y', CONTROL, 50.0),
        ('x', CONTROL, 50.0),
    ] {
        drawn.key(Key::Letter(letter), keys);
        plugin.attend();
        assert_eq!(level().to_bits(), f64::to_bits(value), "{letter}");
    }
}

#[test]
fn the_settings_are_reached_and_left_by_keys() {
    let plugin = Plugin::new();
    let mut drawn = entered(&plugin, SIZE);
    // The last place of the header opens them, and the first section that has a number to write is the first of all.
    for key in [
        Key::Tab,
        Key::End,
        Key::Enter,
        Key::Tab,
        Key::Tab,
        Key::Down,
        Key::Down,
        Key::Right,
    ] {
        drawn.key(key, NONE);
    }
    assert_eq!(drawn.editor.takes_keys(), Takes::Numbers);
    drawn.write("150");
    assert_eq!(drawn.editor.takes_keys(), Takes::Text);
    // Its section has one field alone, which is there again behind it.
    drawn.key(Key::Tab, NONE);
    assert_eq!(drawn.look.settings.scale.to_bits(), 1.5f64.to_bits());
    assert_eq!(drawn.editor.takes_keys(), Takes::Text);
    drawn.write("200");
    drawn.key(Key::Escape, NONE);
    assert_eq!(drawn.look.settings.scale.to_bits(), 1.5f64.to_bits());
    assert_eq!(drawn.editor.takes_keys(), Takes::Numbers);
    // Another section, with several of them.
    for key in [
        Key::Home,
        Key::Tab,
        Key::Tab,
        Key::Down,
        Key::Down,
        Key::Enter,
        Key::Tab,
        Key::Down,
        Key::Right,
    ] {
        drawn.key(key, NONE);
    }
    for text in ["0.5", "4", "24"] {
        drawn.write(text);
        drawn.key(Key::Tab, NONE);
    }
    drawn.write("-90");
    drawn.key(Key::Enter, NONE);
    let settings = &drawn.look.settings;
    let own = (
        settings.scope_periods,
        settings.spectrum.periods,
        settings.spectrum.floor.0,
    );
    assert_eq!(own.0.to_bits(), 4f64.to_bits(), "{own:?}");
    // They go first, and then the keyboard.
    let still = entered(&plugin, SIZE).show(0).0.len();
    drawn.key(Key::Escape, NONE);
    assert_eq!(drawn.editor.takes_keys(), Takes::Ways);
    assert!(drawn.show(0).0.len() > still / 2);
    // Back at the button that opens them.
    assert_eq!(at(&mut drawn), [1_157, 6, 1_187, 45]);
    drawn.key(Key::Escape, NONE);
    assert_eq!(drawn.editor.takes_keys(), Takes::None);
}

#[test]
fn a_key_that_is_pressed_twice_makes_no_double_click() {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
    let mut drawn = entered(&plugin, SIZE);
    // On an operator's node, a double click on which opens its panel.
    let mut every = ways(&mut entered(&plugin, SIZE)).into_iter();
    let (way, _) = every
        .find(|(_, [left, top, right, bottom])| [right - left, bottom - top] == [118, 66])
        .unwrap();
    go(&mut drawn, way);
    let there = drawn.show(0).0.len();
    drawn.event(Event::Key(Key::Enter, NONE));
    let selected = drawn.show(0).0.len();
    drawn.event(Event::Key(Key::Enter, NONE));
    assert!(selected != there && drawn.show(0).0.len() == selected);
}

#[test]
fn the_keys_are_seen_as_soon_as_a_state_has_taken_a_popover_away() {
    let (plugin, state) = (Plugin::new(), drawn::state_of("One", 18));
    plugin.load(state.as_bytes()).unwrap();
    let mut drawn = entered(&plugin, SIZE);
    drawn.click(drawn::LOWER);
    // On from one field to the next one, whose popover the key opens.
    drawn.click([950.0, 245.0]);
    drawn.key(Key::Tab, NONE);
    assert_eq!((ring(&drawn.show(0).0), drawn.editor.takes_keys()), (None, Takes::Text));
    plugin.load(state.as_bytes()).unwrap();
    assert!(ring(&drawn.show(0).0).is_some());
}

#[test]
fn nothing_shows_where_the_keys_are_while_a_name_is_written() {
    /// The place of the name's field, with two parts before it.
    const NAME: [i32; 4] = [217, 6, 443, 45];
    let plugin = Plugin::new();
    let mut every = ways(&mut entered(&plugin, SIZE)).into_iter();
    let (way, _) = every.find(|(_, own)| *own == NAME).unwrap();
    let mut drawn = entered(&plugin, SIZE);
    go(&mut drawn, way);
    for (key, takes, place) in [
        (Key::Enter, Takes::Words, None),
        (Key::Escape, Takes::Ways, Some(NAME)),
        (Key::Enter, Takes::Words, None),
        (Key::Enter, Takes::Ways, Some(NAME)),
    ] {
        drawn.key(key, NONE);
        assert_eq!((drawn.editor.takes_keys(), ring(&drawn.show(0).0)), (takes, place));
    }
}

#[test]
fn a_view_moves_so_that_the_place_where_the_keys_are_is_seen() {
    // The section of the LFO and the controllers, whose settings take the most room.
    let controllers = &[GEAR, [100.0, 365.0]];
    for (size, clicks) in [(LEAST, &[drawn::OPERATOR][..]), ([SIZE[0], 460.0], controllers)] {
        let plugin = Plugin::new();
        let mut drawn = entered(&plugin, size);
        for place in clicks {
            drawn.click(*place);
        }
        // Below the header, right of the graph or of the sections' names, nothing is as low as what an edge cuts.
        let right = if clicks[0] == GEAR { 200 } else { 530 };
        let every = ways(&mut drawn).into_iter().map(|(_, own)| own);
        let own: Vec<[i32; 4]> = every.filter(|[left, top, ..]| *left > right && *top > 52).collect();
        let is_whole = |[_, top, _, bottom]: &[i32; 4]| bottom - top >= 30;
        assert!(own.len() > 9 && own.iter().all(is_whole), "{own:?}");
    }
}

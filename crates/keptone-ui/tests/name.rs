// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The name of a patch in the header, which its user may write there (docs/UI.md §4.1.2).

mod drawn;

use drawn::{Drawn, part};
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::part::Part;
use keptone_platform::{Button, Composition, Event, Key, Modifiers, Pointer, Takes};
use keptone_render::scene::Shape;
use keptone_ui::overview::{Keyboard, SIZE};
use keptone_ui::paint::Paint;
use keptone_ui::text::Face;
use keptone_ui::thread::Content;
use keptone_ui::writing::Writing;
use std::time::{Duration, Instant};

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// The name's field with two parts before it, a place in that, and the buttons by which a step is taken back or done again,
/// that of the second part and the one of the settings.
const FIELD: [f64; 4] = [220.0, 9.0, 220.0, 33.0];
const NAME: [f64; 2] = [300.0, 25.0];
const STEPS: [[f64; 2]; 2] = [[694.0, 25.0], [722.0, 25.0]];
const SECOND: [f64; 2] = [196.0, 25.0];
const GEAR: [f64; 2] = [SIZE[0] - 28.0, 25.0];

/// An editor of a plugin whose first part has a patch of that name.
fn editor(name: &str) -> (Plugin, Drawn) {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of(name, 18).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// What the first part's patch is called.
fn name(plugin: &Plugin) -> String {
    part(plugin).patch.voice.name.as_str().to_owned()
}

/// Whether the field has a name as it stands there while nobody writes it.
fn shows(drawn: &mut Drawn, name: &str) -> bool {
    let [left, _, wide, _] = FIELD;
    drawn.go([1.0, 1.0]);
    drawn.has(|paint| {
        paint.field(FIELD, paint.theme.rule);
        paint.cut(paint.style(Face::Mono, 14.0), [left + 15.0, 30.0, wide - 30.0], name);
    })
}

#[test]
fn a_name_is_written_in_the_header() {
    let (plugin, mut drawn) = editor("One");
    assert!(shows(&mut drawn, "One"));
    drawn.click(NAME);
    drawn.event(Event::Focused(true));
    // All of it is selected, so that the first sign takes its place, and a blank is a sign.
    assert_eq!(drawn.editor.takes_keys(), Takes::Words);
    let accent = |paint: &mut Paint<'_>| paint.field(FIELD, paint.theme.accent);
    assert!(drawn.has(accent));
    drawn.write("E. Piano 2");
    drawn.key(Key::Backspace, NONE);
    drawn.write("1");
    assert_eq!(
        (name(&plugin).as_str(), drawn.editor.takes_keys()),
        ("One", Takes::Words)
    );
    drawn.key(Key::Enter, NONE);
    assert_eq!(
        (name(&plugin).as_str(), drawn.editor.takes_keys()),
        ("E. Piano 1", Takes::None)
    );
    assert!(shows(&mut drawn, "E. Piano 1") && !drawn.has(accent));
    // By the tabulator's key as well, and Escape leaves the one that is there.
    drawn.click(NAME);
    drawn.write("Two");
    drawn.key(Key::Escape, NONE);
    assert_eq!(
        (name(&plugin).as_str(), drawn.editor.takes_keys()),
        ("E. Piano 1", Takes::None)
    );
    drawn.click(NAME);
    drawn.write("Two");
    drawn.key(Key::Tab, NONE);
    assert_eq!(
        (name(&plugin).as_str(), drawn.editor.takes_keys()),
        ("Two", Takes::None)
    );
    // The cursor goes to where the field is pressed once it is written in, and what the pointer goes over is selected.
    drawn.click(NAME);
    drawn.show(0);
    drawn.click([FIELD[0] + 16.0, 25.0]);
    drawn.write("My ");
    drawn.press([FIELD[0] + 15.0, 25.0], NONE);
    drawn.go([FIELD[0] + 28.0, 25.0]);
    drawn.release([FIELD[0] + 28.0, 25.0]);
    drawn.write("B");
    drawn.key(Key::Enter, NONE);
    assert_eq!(name(&plugin), "B Two");
    // A patch without a name says so.
    drawn.click(NAME);
    drawn.key(Key::Delete, NONE);
    drawn.key(Key::Enter, NONE);
    assert_eq!(name(&plugin), "");
    drawn.go([1.0, 1.0]);
    assert!(drawn.has(|paint| {
        let none = paint.named("No name");
        paint.cut(
            paint.beside(Face::Sans, 12.0),
            [FIELD[0] + 15.0, 30.0, FIELD[2] - 30.0],
            &none,
        );
    }));
}

#[test]
fn a_name_goes_to_the_clipboard_and_comes_from_it() {
    let (plugin, mut drawn) = editor("One");
    let letter = |drawn: &mut Drawn, letter| drawn.key(Key::Letter(letter), CONTROL);
    // While nobody writes in it the keys are the host's, and nothing comes of a text that comes late.
    drawn.board = Some("late".into());
    letter(&mut drawn, 'v');
    assert!(!drawn.paste());
    drawn.click(NAME);
    drawn.event(Event::Focused(true));
    // All of it is selected at first.
    letter(&mut drawn, 'c');
    assert_eq!(drawn.board.as_deref(), Some("One"));
    drawn.key(Key::End, NONE);
    drawn.board = Some(" and\r\n音色 2\n".into());
    letter(&mut drawn, 'v');
    // Where nothing is selected nothing is copied or cut.
    for (selects, cuts, expected) in [
        (false, 'c', " and\r\n音色 2\n"),
        (false, 'x', " and\r\n音色 2\n"),
        (true, 'x', "2"),
    ] {
        if selects {
            drawn.key(Key::Left, SHIFT);
        }
        letter(&mut drawn, cuts);
        assert_eq!(drawn.board.as_deref(), Some(expected));
    }
    drawn.write("3");
    drawn.key(Key::Enter, NONE);
    assert_eq!(name(&plugin), "One and 音色 3");
    assert!(shows(&mut drawn, "One and 音色 3"));
}

/// Where each sign of a text begins that is written in the field from its left side on, and where the last one ends.
fn edges(paint: &mut Paint<'_>, text: &str) -> Vec<f64> {
    let (style, mut edges) = (paint.style(Face::Mono, 14.0), vec![FIELD[0] + 15.0]);
    for sign in text.chars().map(String::from) {
        edges.push(edges[edges.len() - 1] + paint.width(style, &sign));
    }
    edges
}

/// Whether the field shows a text while somebody writes: with a line below the signs from one place to another, which are not
/// written yet, and the cursor or the thicker line where that is.
fn shows_composed(drawn: &mut Drawn, text: &str, composed: [usize; 2], at: Option<[usize; 2]>) -> bool {
    drawn.has(|paint| {
        let edges = edges(paint, text);
        paint.within([FIELD[0] + 15.0, FIELD[1], FIELD[2] - 28.0, FIELD[3]], |paint| {
            let (style, theme) = (paint.style(Face::Mono, 14.0), paint.theme);
            for (sign, from) in text.chars().map(String::from).zip(&edges) {
                paint.words(style, [*from, 30.0], &sign);
            }
            let mut below = |[from, to]: [usize; 2], high: f64| {
                paint.level([edges[from], 34.0, edges[to] - edges[from], high], theme.text);
            };
            below(composed, 1.0);
            match at {
                Some([from, to]) if from == to => paint.upright([edges[from], 16.0, 1.0, 19.0], theme.text),
                Some(at) => below(at, 2.0),
                None => {}
            }
        });
    })
}

/// Where the editor says that its user writes, beside the place of a sign in a text: whether it is the place from that one on
/// up to another.
fn writes_at(drawn: &mut Drawn, text: &str, [from, to]: [usize; 2]) -> bool {
    let mut places = Vec::new();
    drawn.has(|paint| places = edges(paint, text));
    let [left, right] = [places[from], places[to]];
    let expected = [left, FIELD[1], (right - left).at_least(1.0), FIELD[3]];
    let place = drawn.editor.writes_at().unwrap();
    place
        .iter()
        .zip(expected)
        .all(|(own, expected)| (own - expected).abs() < 1e-9)
}

#[test]
fn a_name_is_composed_where_the_cursor_stands() {
    let (plugin, mut drawn) = editor("One");
    // Nobody writes yet.
    assert!(!drawn.compose("あ", Some([1, 1])) && drawn.editor.writes_at().is_none());
    drawn.compose("", Some([0, 0]));
    drawn.click(NAME);
    drawn.event(Event::Focused(true));
    drawn.show(0);
    assert!(writes_at(&mut drawn, "One", [3, 3]));
    // It takes the place of what is selected, unless it is nothing, and is not written yet.
    drawn.compose("", None);
    drawn.key(Key::Letter('c'), CONTROL);
    assert_eq!(drawn.board.as_deref(), Some("One"));
    assert!(drawn.compose("おんしょく", Some([2, 2])));
    assert!(shows_composed(&mut drawn, "おんしょく", [0, 5], Some([2, 2])));
    assert!(writes_at(&mut drawn, "おんしょく", [2, 2]));
    assert!(drawn.compose("音色は", Some([0, 2])));
    assert!(shows_composed(&mut drawn, "音色は", [0, 3], Some([0, 2])));
    assert!(writes_at(&mut drawn, "音色は", [0, 2]));
    // A place beyond its end is that, and a method may show none.
    drawn.compose("音色", Some([7, 9]));
    assert!(shows_composed(&mut drawn, "音色", [0, 2], Some([2, 2])));
    drawn.compose("音色", None);
    assert!(shows_composed(&mut drawn, "音色", [0, 2], None));
    assert!(!shows_composed(&mut drawn, "音色", [0, 2], Some([2, 2])) && writes_at(&mut drawn, "音色", [2, 2]));
    assert_eq!(name(&plugin), "One");
    // As the method ends it, and goes on with another one between what is written.
    drawn.write("音色");
    drawn.compose("", Some([0, 0]));
    drawn.key(Key::Left, NONE);
    drawn.compose("ab", Some([1, 1]));
    assert!(shows_composed(&mut drawn, "音ab色", [1, 3], Some([2, 2])));
    assert!(writes_at(&mut drawn, "音ab色", [2, 2]));
    // Whoever takes the name takes what stands there.
    drawn.click(drawn::CANVAS);
    assert_eq!(
        (name(&plugin).as_str(), drawn.editor.takes_keys()),
        ("音ab色", Takes::None)
    );
    assert!(drawn.editor.writes_at().is_none());
}

#[test]
fn what_is_composed_stays_as_it_is_once_the_user_goes_on() {
    let (plugin, mut drawn) = editor("One");
    drawn.click(NAME);
    drawn.event(Event::Focused(true));
    drawn.compose("音色", Some([2, 2]));
    // A press in the field takes the cursor elsewhere, and the method begins anew: for a moment there is no place to write at.
    drawn.hear(Pointer::Pressed(Button::Primary, [FIELD[0] + 16.0, 25.0], NONE));
    assert!(drawn.editor.writes_at().is_none());
    drawn.show(0);
    assert!(writes_at(&mut drawn, "音色", [0, 0]));
    drawn.release([FIELD[0] + 16.0, 25.0]);
    drawn.compose("x", Some([1, 1]));
    assert!(shows_composed(&mut drawn, "x音色", [0, 1], Some([1, 1])));
    // So does a key that the method leaves, before it does what it does.
    drawn.event(Event::Key(Key::End, NONE));
    assert!(drawn.editor.writes_at().is_none());
    drawn.show(0);
    assert!(writes_at(&mut drawn, "x音色", [3, 3]));
    // Where nothing is composed it only does that.
    drawn.event(Event::Key(Key::Home, NONE));
    assert!(drawn.editor.writes_at().is_some());
    drawn.compose("y", None);
    drawn.key(Key::Enter, NONE);
    assert_eq!(name(&plugin), "yx音色");
    // Who leaves the field as it was leaves nothing of it.
    drawn.click(NAME);
    drawn.compose("z", None);
    drawn.key(Key::Escape, NONE);
    assert_eq!(name(&plugin), "yx音色");
    drawn.click(NAME);
    assert!(writes_at(&mut drawn, "yx音色", [4, 4]));
    assert_eq!(drawn.editor.takes_keys(), Takes::Words);
}

/// Nobody writes at any place of a field that waits for that, and one that has been left has nothing of what the method was
/// about to write there.
#[test]
fn a_field_that_is_left_is_as_it_was() {
    let (_, mut drawn) = editor("One");
    let mut draw = |own: &mut Writing| {
        drawn.shapes_of(|paint| {
            let style = paint.style(Face::Sans, 13.0);
            own.draw(paint, ([10.0, 110.0], [0.0, 30.0], 20.0), (style, "One"), true);
        })
    };
    let mut own = Writing::default();
    let before = draw(&mut own);
    assert_eq!(own.place(), None);
    own.write("Two", "One");
    let (text, at) = ("音".to_owned(), Some(1..1));
    own.compose(Composition { text, at }, "One");
    assert!(draw(&mut own) != before && own.place().is_some());
    own.leave();
    assert_eq!((own.place(), own.words()), (None, None));
    assert_eq!(draw(&mut own), before);
}

#[test]
fn a_click_beside_it_takes_a_name_and_does_what_it_does() {
    let (plugin, mut drawn) = editor("One");
    // On the ground, on an operator, on a value whose popover opens, and on the button of the settings, which stay as it is
    // written then.
    for (at, text, takes) in [
        (drawn::CANVAS, "A", Takes::None),
        (drawn::OPERATOR, "B", Takes::None),
        ([950.0, 245.0], "C", Takes::Text),
        (GEAR, "D", Takes::None),
    ] {
        drawn.click(NAME);
        drawn.write(text);
        drawn.click(at);
        assert_eq!((name(&plugin).as_str(), drawn.editor.takes_keys()), (text, takes));
    }
    drawn.click(NAME);
    drawn.write("E");
    // Beside the settings, which stay open; and a click on the name closes a popover.
    drawn.click([700.0, 700.0]);
    assert_eq!(name(&plugin), "E");
    drawn.click(GEAR);
    drawn.click([950.0, 245.0]);
    drawn.write("12");
    drawn.click(NAME);
    assert_eq!(drawn.editor.takes_keys(), Takes::Words);
    assert_eq!(
        part(&plugin).patch.voice.operators[2].output_level.get().to_bits(),
        12f64.to_bits()
    );
    // The number of another part takes it, and shows that one's, which has one of its own.
    drawn.write("F");
    drawn.click(SECOND);
    assert_eq!(name(&plugin), "F");
    assert!(shows(&mut drawn, "INIT VOICE"));
    drawn.click(NAME);
    drawn.write("G");
    drawn.key(Key::Enter, NONE);
    assert!(shows(&mut drawn, "G"));
    assert_eq!(name(&plugin), "F");
}

#[test]
fn a_name_is_a_step() {
    let (plugin, mut drawn) = editor("One");
    drawn.click(NAME);
    drawn.write("Two");
    // Beside a button that moves a value, whose movement is a step of its own.
    drawn.click([652.0, 25.0]);
    assert_eq!(
        (name(&plugin).as_str(), part(&plugin).patch.voice.algorithm.number()),
        ("Two", 19)
    );
    let own = |plugin: &Plugin| (name(plugin), part(plugin).patch.voice.algorithm.number());
    for (button, expected) in [(0, ("Two", 18)), (0, ("One", 18)), (1, ("Two", 18)), (1, ("Two", 19))] {
        drawn.click(STEPS[button]);
        assert_eq!(own(&plugin), (expected.0.to_owned(), expected.1));
    }
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.click(NAME);
    drawn.write("Three");
    drawn.key(Key::Enter, NONE);
    // The keys are about the name then, and take it back.
    drawn.key(Key::Letter('z'), CONTROL);
    assert_eq!(name(&plugin), "Two");
    drawn.key(Key::Enter, NONE);
    assert_eq!(drawn.editor.takes_keys(), Takes::Words);
    // What a user has not taken is none, and one that is as it was is none either.
    drawn.key(Key::Escape, NONE);
    drawn.key(Key::Letter('z'), CONTROL);
    assert_eq!(own(&plugin), ("Two".to_owned(), 18));
    // The part whose name it was comes to be shown.
    drawn.key(Key::Letter('y'), CONTROL);
    drawn.key(Key::Letter('y'), CONTROL);
    drawn.click(SECOND);
    drawn.click(STEPS[0]);
    assert!(shows(&mut drawn, "Two"));
}

#[test]
fn a_name_that_is_being_written_goes_with_its_patch() {
    let (plugin, mut drawn) = editor("One");
    plugin.activate(48_000.0).unwrap();
    drawn.click(NAME);
    drawn.write("Two");
    drawn::bring(&plugin, &Part::initial(true).patch.voice, false);
    drawn.show(0);
    assert_eq!(drawn.editor.takes_keys(), Takes::None);
    drawn.key(Key::Enter, NONE);
    assert_eq!(name(&plugin), "INIT VOICE");
    assert!(shows(&mut drawn, "INIT VOICE"));
    // So it does with its state.
    drawn.click(NAME);
    drawn.write("Two");
    plugin.load(drawn::state_of("Another", 3).as_bytes()).unwrap();
    drawn.show(0);
    assert_eq!(drawn.editor.takes_keys(), Takes::None);
    assert!(shows(&mut drawn, "Another"));
}

/// The words of a frame that lie within the field: as many shapes as there are signs.
fn signs(drawn: &mut Drawn) -> usize {
    let is_within = |shape: &&Shape| {
        let own = shape.bounds();
        own.left >= 230 && own.right <= 432 && own.top >= 14 && own.bottom <= 38
    };
    drawn.show(0).0.iter().filter(is_within).count()
}

#[test]
fn a_name_of_any_length_costs_what_is_seen_of_it() {
    let long = "0123456789".repeat(20_000);
    let (plugin, mut drawn) = editor(&long);
    let begin = Instant::now();
    // Each takes 8.4 of 190 pixels: as many as find room, with what says that there are more.
    assert_eq!(signs(&mut drawn), 22);
    drawn.click(NAME);
    drawn.key(Key::End, NONE);
    drawn.write("ab");
    // With the one that the field's edge cuts.
    assert_eq!(signs(&mut drawn), 23);
    drawn.key(Key::Enter, NONE);
    assert_eq!(name(&plugin), long + "ab");
    // The time that all of this takes where each sign is looked at once in a frame.
    assert!(begin.elapsed() < Duration::from_secs(20), "{:?}", begin.elapsed());
}

/// What of some words is there where they are cut, by the definition: all of them where they find room, and else as many of
/// the first as do with the sign behind them that says that there are more.
fn expected(paint: &mut Paint<'_>, words: &str, room: f64) -> Option<String> {
    let style = paint.style(Face::Mono, 14.0);
    if paint.width(style, words) <= room {
        return Some(words.to_owned());
    }
    let ends = words.char_indices().map(|(at, _)| at).rev();
    let mut every = ends.map(|end| format!("{}\u{2026}", &words[..end]));
    every.find(|own| paint.width(style, own) <= room)
}

#[test]
fn words_are_cut_where_the_room_ends() {
    let (_, mut drawn) = editor("One");
    for words in [
        "",
        "a",
        "音色 One",
        "WWWWiiii",
        "ends with \u{2026}",
        "e\u{301}e\u{301}",
    ] {
        // As many pixels as they take are enough for all of them.
        let mut whole = 0.0;
        drawn.shapes_of(|paint| whole = paint.width(paint.style(Face::Mono, 14.0), words));
        for room in (0..90u8).map(f64::from).chain([whole]) {
            let mut cut = |draw: &mut dyn FnMut(&mut Paint<'_>)| drawn.shapes_of(|paint| draw(paint));
            let own = cut(&mut |paint| paint.cut(paint.style(Face::Mono, 14.0), [10.0, 30.0, room], words));
            let other = cut(&mut |paint| {
                if let Some(expected) = expected(paint, words, room) {
                    paint.words(paint.style(Face::Mono, 14.0), [10.0, 30.0], &expected);
                }
            });
            assert!(own == other, "{words} in {room}");
        }
    }
}

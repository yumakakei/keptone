// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The steps of what a user does, which are taken back and done again (docs/UI.md §4.7).

mod drawn;

use drawn::{Drawn, codes, moved, told};
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Key, Modifiers};
use keptone_ui::overview::{Keyboard, SIZE};
use keptone_ui::thread::Next;
use std::time::Duration;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };

/// The header's buttons, the numbers of the two parts in it, and the output level and FINE in the inspector.
const UNDO: [f64; 2] = [694.0, 25.0];
const REDO: [f64; 2] = [722.0, 25.0];
const PARTS: [[f64; 2]; 2] = [[170.0, 25.0], [197.0, 25.0]];
const OUTPUT: [f64; 2] = [950.0, 245.0];
const FINE: [f64; 2] = [1_020.0, 160.0];

fn own(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).unwrap())
}

/// A plugin whose operators have levels of their own, and an editor with operator 3 selected.
fn editor() -> (Plugin, Drawn) {
    let mut state = State::new();
    for part in state.parts_mut() {
        part.patch.voice.algorithm = Algorithm::new(18).unwrap();
        for (operator, level) in (1..=6).zip([99.0, 40.5, 70.0, 96.0, 70.0, 5.0]) {
            let level_of = PartParameter::of_name(&format!("voice.op{operator}.output_level")).unwrap();
            assert!(part.set_value(level_of, level));
        }
    }

    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(drawn::OPERATOR);
    (plugin, drawn)
}

/// The parts as the plugin has them.
fn parts(plugin: &Plugin) -> Vec<Part> {
    let mut view = plugin.view().unwrap();
    view.look();
    view.seen().parts.clone()
}

/// How many steps there are to take back and to do again, by what the two buttons look like: whether there is any.
fn are_there(drawn: &mut Drawn) -> [bool; 2] {
    drawn.go([1.0, 1.0]);
    [(UNDO, -1.0), (REDO, 1.0)].map(|(at, to)| drawn.has(|paint| paint.turn([at[0], 25.5], to, paint.theme.text)))
}

#[test]
fn whatever_a_user_does_is_one_step() {
    let (plugin, mut drawn) = editor();
    assert_eq!(are_there(&mut drawn), [false, false]);
    let mut every = vec![parts(&plugin)];
    let level = own("voice.op3.output_level");
    // A drag, there and back and on.
    drawn.press(OUTPUT, NONE);
    for way in [-30.0, 20.0, -53.0] {
        drawn.go([OUTPUT[0], OUTPUT[1] + way]);
    }
    drawn.release([1.0, 1.0]);
    assert_eq!(plugin.value(level), Some(95.0));
    every.push(parts(&plugin));
    // The notches of a wheel that come soon after one another, those that do not, and those over another value.
    drawn.go(FINE);
    for wait in [0, 0, 950, 950] {
        drawn.wait(Duration::from_millis(wait));
        drawn.turn(FINE, 1.0);
    }
    every.push(parts(&plugin));
    drawn.wait(Duration::from_millis(1_050));
    drawn.turn(FINE, 1.0);
    every.push(parts(&plugin));
    drawn.turn(OUTPUT, -1.0);
    every.push(parts(&plugin));
    drawn.turn(FINE, 1.0);
    every.push(parts(&plugin));
    // All that a popover does, with what is written, by its slider's scale and by keys.
    drawn.click(OUTPUT);
    drawn.write("44");
    drawn.key(Key::Enter, NONE);
    every.push(parts(&plugin));
    drawn.click(OUTPUT);
    drawn.key(Key::Home, NONE);
    drawn.key(Key::Up, NONE);
    drawn.write("81");
    // Closed by a click on a switch, which is a step of its own.
    drawn.click([1_110.0, 75.0]);
    assert_eq!(
        [plugin.value(level), plugin.value(own("voice.op3.on"))],
        [Some(81.0), Some(0.0)]
    );
    let last = parts(&plugin);
    let mut before = last.clone();
    before[0].patch.voice.operators[2].on = true;
    every.push(before);
    every.push(last);
    // A button for several operators at once.
    drawn.press(drawn::LOWER, SHIFT);
    drawn.release(drawn::LOWER);
    drawn.click([1_110.0, 75.0]);
    every.push(parts(&plugin));
    // What comes back to where it was is none: a popover's way back, and a drag there and back.
    drawn.click(OUTPUT);
    drawn.key(Key::Home, NONE);
    drawn.key(Key::Escape, NONE);

    drawn.press(OUTPUT, NONE);
    for way in [30.0, 3.0] {
        drawn.go([OUTPUT[0], OUTPUT[1] + way]);
    }
    drawn.release([1.0, 1.0]);

    assert_eq!(parts(&plugin), *every.last().unwrap());
    assert_eq!(are_there(&mut drawn), [true, false]);
    // Back through all of them, bit for bit, and then forth.
    told(&plugin);
    for state in every[..every.len() - 1].iter().rev() {
        drawn.click(UNDO);
        assert_eq!(parts(&plugin), *state);
        assert_ne!(moved(&plugin), []);
    }
    assert_eq!(are_there(&mut drawn), [false, true]);
    drawn.click(UNDO);
    assert_eq!((parts(&plugin), told(&plugin)), (every[0].clone(), Vec::new()));
    for state in &every[1..] {
        drawn.click(REDO);
        assert_eq!(parts(&plugin), *state);
        moved(&plugin);
    }
    assert_eq!(are_there(&mut drawn), [true, false]);
    drawn.click(REDO);
    assert_eq!(
        (parts(&plugin), told(&plugin)),
        (every.last().unwrap().clone(), Vec::new())
    );
}

#[test]
fn notches_and_strokes_that_follow_one_another_are_one_movement() {
    let (plugin, mut drawn) = editor();
    let level = own("voice.op3.output_level");
    let [begun, ended] = [Edit::Begin(level), Edit::End(level)];
    let to = |value| Edit::Value(level, value);
    let ms = Duration::from_millis;
    drawn.turn(OUTPUT, 1.0);
    assert_eq!(told(&plugin), [begun, to(71.0)]);
    drawn.wait(ms(999));
    drawn.turn(OUTPUT, 1.0);
    assert_eq!(told(&plugin), [to(72.0)]);
    // The editor asks to be drawn once a second is over, and not again.
    assert_eq!(drawn.frame().1, Next::At(drawn.after(ms(1_000))));
    drawn.wait(ms(999));
    assert_eq!(
        (drawn.frame().1, told(&plugin)),
        (Next::At(drawn.after(ms(1))), Vec::new())
    );
    drawn.wait(ms(1));
    assert_eq!((drawn.frame().1, told(&plugin)), (Next::Change, vec![ended]));
    // Of several operators each has its own, and whatever else is done ends it.
    drawn.press(drawn::LOWER, SHIFT);
    drawn.release(drawn::LOWER);
    let other = own("voice.op1.output_level");
    drawn.turn(OUTPUT, -1.0);
    drawn.turn(OUTPUT, -1.0);
    let both = [begun, to(70.0), Edit::Begin(other), Edit::Value(other, 97.0)];
    let mut edits = told(&plugin);
    edits.sort_by_key(|edit| edit.parameter() == other);
    assert_eq!(edits, both);
    drawn.click(OUTPUT);
    assert_eq!(told(&plugin), [ended, Edit::End(other)]);
    // A key's strokes likewise.
    drawn.key(Key::Up, NONE);
    drawn.wait(ms(999));
    drawn.key(Key::Up, NONE);
    drawn.rest();
    assert_eq!(moved(&plugin).len(), 2);
    drawn.key(Key::Down, NONE);
    assert_eq!(told(&plugin).len(), 4);
    drawn.key(Key::Home, NONE);
    let zero = |own| [Edit::Value(own, 0.0), Edit::End(own)];
    assert_eq!(told(&plugin), [zero(level), zero(other)].concat());
}

#[test]
fn the_arrows_lead_back_and_forth() {
    let (_, mut drawn) = editor();
    drawn.turn(OUTPUT, 1.0);
    drawn.turn(FINE, 1.0);
    drawn.click(UNDO);
    drawn.go([1.0, 1.0]);
    let picture = drawn.picture();
    // The two sides of each one's head, of which one has something.
    for (at, to) in [(UNDO, -1.0), (REDO, 1.0)] {
        for side in [-1.0f64, 1.0] {
            let there = picture.at([side.mul_add(2.6, at[0]), 21.6]);
            let [text, raised] = codes(|theme| [theme.text, theme.raised]);
            let expected = if side.to_bits() == f64::to_bits(to) {
                text
            } else {
                raised
            };
            assert!(drawn::is_like(there, expected), "{there:x} at {side} of {at:?}");
        }
    }
}

#[test]
fn a_step_that_is_done_leaves_none_to_do_again() {
    let (plugin, mut drawn) = editor();
    for _ in 0..3 {
        drawn.wait(Duration::from_secs(2));
        drawn.turn(FINE, 1.0);
    }
    drawn.click(UNDO);
    drawn.click(UNDO);
    assert_eq!(plugin.value(own("voice.op3.fine")), Some(1.0));
    assert_eq!(are_there(&mut drawn), [true, true]);
    drawn.turn(OUTPUT, 1.0);
    assert_eq!(are_there(&mut drawn), [true, false]);
    // What a wheel has turned is a step at once, before it is over.
    drawn.click(UNDO);
    assert_eq!(
        [
            plugin.value(own("voice.op3.output_level")),
            plugin.value(own("voice.op3.fine"))
        ],
        [Some(70.0), Some(1.0)]
    );
}

#[test]
fn what_is_being_done_is_the_next_step_to_go_back() {
    let (_, mut drawn) = editor();
    drawn.press(OUTPUT, NONE);
    assert_eq!(are_there(&mut drawn), [true, false]);
    drawn.release([1.0, 1.0]);
    drawn.click(UNDO);
    assert_eq!(are_there(&mut drawn), [false, true]);
    // A popover in which nothing is done yet, something, and nothing again.
    drawn.click(OUTPUT);
    assert_eq!(are_there(&mut drawn), [false, true]);
    drawn.key(Key::Home, NONE);
    assert_eq!(are_there(&mut drawn), [true, false]);
    drawn.key(Key::Escape, NONE);
    assert_eq!(are_there(&mut drawn), [false, true]);
}

#[test]
fn a_popover_is_closed_before_its_step_is_taken_back() {
    let (plugin, mut drawn) = editor();
    let level = own("voice.op3.output_level");
    drawn.click(OUTPUT);
    drawn.key(Key::Home, NONE);
    drawn.write("12");
    drawn.click(UNDO);
    assert_eq!(plugin.value(level), Some(70.0));
    drawn.click(REDO);
    assert_eq!(plugin.value(level), Some(12.0));
}

#[test]
fn a_step_of_another_part_shows_that_part() {
    let (plugin, mut drawn) = editor();
    drawn.turn(OUTPUT, 1.0);
    drawn.click(PARTS[1]);
    drawn.click(drawn::OPERATOR);
    drawn.turn(OUTPUT, 2.0);
    let level = PartParameter::of_name("voice.op3.output_level").unwrap();
    let values = |plugin: &Plugin| [0, 1].map(|part| plugin.value(Parameter::Part(part, level)).unwrap());
    assert_eq!(values(&plugin), [71.0, 72.0]);
    let shown = |drawn: &mut Drawn| {
        [154.0, 182.0]
            .map(|left| drawn.has(|paint| paint.boxed([left, 9.0, 28.0, 33.0], paint.theme.accent, paint.theme.accent)))
    };
    drawn.click(PARTS[0]);
    assert_eq!(shown(&mut drawn), [true, false]);
    drawn.click(UNDO);
    assert_eq!((values(&plugin), shown(&mut drawn)), ([71.0, 70.0], [false, true]));
    drawn.click(UNDO);
    assert_eq!((values(&plugin), shown(&mut drawn)), ([70.0, 70.0], [true, false]));
}

#[test]
fn the_steps_outlast_the_editor_and_go_with_their_state() {
    let (plugin, mut drawn) = editor();
    drawn.turn(OUTPUT, 1.0);
    drawn.click(FINE);
    drawn.key(Key::Up, NONE);
    // It is closed with a popover open, and while a value is held in the next one.
    drop(drawn);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    assert_eq!(are_there(&mut drawn), [true, false]);
    drawn.click(drawn::OPERATOR);
    drawn.press(OUTPUT, NONE);
    drawn.go([OUTPUT[0], OUTPUT[1] - 23.0]);
    drop(drawn);
    let values = || ["output_level", "fine"].map(|name| plugin.value(own(&format!("voice.op3.{name}"))).unwrap());
    assert_eq!(values(), [81.0, 1.0]);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    for expected in [[71.0, 1.0], [71.0, 0.0], [70.0, 0.0]] {
        drawn.click(UNDO);
        assert_eq!(values(), expected);
    }
    // Another state has none, also of what is being done as it comes.
    drawn.click(REDO);
    drawn.click(drawn::OPERATOR);
    drawn.press(OUTPUT, NONE);
    drawn.go([OUTPUT[0], OUTPUT[1] - 23.0]);
    plugin.load(state::write(&State::new()).as_bytes()).unwrap();
    drawn.show(0);
    drawn.release([1.0, 1.0]);
    assert_eq!(are_there(&mut drawn), [false, false]);
    drawn.click(UNDO);
    assert_eq!(parts(&plugin), State::new().parts());
}

/// Keys that take a step back while the pointer holds a value take back what that has come to first, as it is the last
/// thing that has been done; and what the pointer goes on with is another step.
#[test]
fn a_step_back_by_keys_begins_with_what_the_pointer_holds() {
    let (plugin, mut drawn) = editor();
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    let level = own("voice.op3.output_level");
    let pull = |drawn: &mut Drawn, far: f64| {
        drawn.press(OUTPUT, NONE);
        drawn.go([OUTPUT[0], OUTPUT[1] - far]);
    };
    pull(&mut drawn, 30.0);
    drawn.release([OUTPUT[0], OUTPUT[1] - 30.0]);
    let first = plugin.value(level).unwrap();
    assert!(first > 70.0, "{first}");
    pull(&mut drawn, 20.0);
    let second = plugin.value(level).unwrap();
    assert!(second > first, "{second}");
    drawn.key(Key::Letter('z'), CONTROL);
    assert_eq!(plugin.value(level), Some(first));
    assert_eq!(plugin.view().unwrap().steps(), [1, 1]);
    // The pointer is still down.
    drawn.go([OUTPUT[0], OUTPUT[1] - 60.0]);
    drawn.release([OUTPUT[0], OUTPUT[1] - 60.0]);
    assert!(plugin.value(level) > Some(first));
    assert_eq!(plugin.view().unwrap().steps(), [2, 0]);
    for value in [first, 70.0] {
        drawn.key(Key::Letter('z'), CONTROL);
        assert_eq!(plugin.value(level), Some(value));
    }
    // The host has heard one movement after another.
    let mut is_held = false;
    for edit in told(&plugin) {
        match edit {
            Edit::Begin(_) => assert!(!std::mem::replace(&mut is_held, true)),
            Edit::Value(..) => assert!(is_held),
            Edit::End(_) => assert!(std::mem::replace(&mut is_held, false)),
        }
    }
}

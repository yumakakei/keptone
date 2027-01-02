// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a frame keeps of the last one (docs/DESIGN.md §8.4): nothing of what has changed since, though nobody has told the
//! editor of that. Every frame that these tests ask for is held against one that is laid out anew.

mod drawn;

use drawn::{Drawn, Unheard};
use keptone_engine::engine::Key;
use keptone_host::io::Message;
use keptone_host::plugin::Plugin;
use keptone_platform::{Button, Modifiers, Pointer};
use keptone_render::outline::Stripes;
use keptone_render::scene::Shape;
use keptone_ui::alive::Activity;
use keptone_ui::overview::{LEAST, SIZE};
use keptone_ui::places::Target;
use keptone_ui::text::{Hinting, Text};
use keptone_ui::theme::{Theme, Variant};
use std::time::Duration;

/// The transposition, which the editor shows first.
const TRANSPOSE: [f64; 2] = [950.0, 218.0];

#[test]
fn a_frame_goes_by_what_changes_without_a_word() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let mut last = drawn.show(0).0;
    let mut shows = |drawn: &mut Drawn, what: &str| {
        let own = drawn.show(0).0;
        assert!(own != last, "{what}");
        last = own;
    };
    drawn.size = LEAST;
    shows(&mut drawn, "the size");
    drawn.scale = 1.5;
    shows(&mut drawn, "the size and the scale");
    // As many of the display's pixels as before.
    (drawn.size, drawn.scale) = (LEAST.map(|side| 1.5 * side), 1.0);
    shows(&mut drawn, "the scale");
    drawn.dress(&Theme::built_in("city-night", Variant::Light).unwrap());
    shows(&mut drawn, "the theme");
    // Another state, which the host has loaded.
    plugin.load(drawn::state_of("Two", 5).as_bytes()).unwrap();
    shows(&mut drawn, "the state");
    // Another editor's step, of which the arrow back says that there is one before anybody has left anything.
    let mut other = Drawn::new(&plugin, SIZE, 1.0);
    other.show(0);
    other.turn(TRANSPOSE, 1.0);
    other.rest();
    shows(&mut drawn, "the steps");
    // And what draws it, where that is said.
    (drawn.size, drawn.scale) = (SIZE, 1.0);
    drawn.show(0);
    drawn.click([SIZE[0] - 28.0, 25.0]);
    drawn.click([100.0, 141.0]);
    drawn.go([1.0, 1.0]);
    drawn.show(0);
    let before = drawn.show(0).0;
    drawn.by = "another one";
    assert_ne!(drawn.show(0).0, before);
}

#[test]
fn what_moves_is_seen_no_further_than_the_rest() {
    let plugin = Plugin::new();
    plugin.activate(48_000.0).unwrap();
    let mut drawn = Drawn::new(&plugin, [SIZE[0], LEAST[1]], 1.0);
    drawn.show(0);
    let every: Vec<(Target, [f64; 4])> = drawn.editor.places().every().collect();
    let place = every.iter().find(|(target, _)| *target == Target::Operator(0));
    let [left, top, wide, high] = place.unwrap().1;
    drawn.click([0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)]);
    let note = Message::NoteOn {
        channel: 0,
        key: Key::new(60).unwrap(),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    };
    let (mut channels, mut seen) = ([[0.0; 480]; 2], 0);
    let mut channels = channels.each_mut().map(|own| &mut own[..]);
    plugin.process(&&[(0, note)][..], &mut Unheard, &mut channels).unwrap();
    // The inspector's sections go up behind the header, and with them the plot in which the note is seen.
    for _ in 0..40 {
        drawn.turn([1_000.0, 300.0], -0.5);
        // Of the shapes on that side, all of them and those that lie in the header.
        let [with, without] = [Activity::Latest, Activity::Off].map(|activity| {
            drawn.look.settings.activity = activity;
            plugin.process(&&[][..], &mut Unheard, &mut channels).unwrap();
            let shapes = drawn.show(0).0;
            let own = shapes.iter().map(Shape::bounds).filter(|own| own.left > 860);
            let above = own.clone().filter(|own| own.top < 53).count();
            [own.count(), above]
        });
        assert_eq!(with[1], without[1]);
        seen += u32::from(with[0] > without[0]);
    }
    assert!((5..40).contains(&seen), "{seen}");
}

#[test]
fn letters_are_made_again_where_there_are_none() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let shapes = drawn.show(0).0;
    let words = drawn.text.masks().words().to_vec();
    drawn.text = Text::new(Hinting::None, Stripes::None);
    assert_eq!(drawn.show_once(0).0, shapes);
    assert_eq!(drawn.text.masks().words(), words);
}

#[test]
fn what_goes_on_by_itself_is_seen() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(TRANSPOSE);
    // The button beside the slider, which goes on for as long as it is held.
    let every: Vec<(Target, [f64; 4])> = drawn.editor.places().every().collect();
    let step = every
        .into_iter()
        .find_map(|(target, [left, top, wide, high])| match target {
            Target::Step(own, 1..) => Some((own, [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)])),
            _ => None,
        });
    let (own, step) = step.unwrap();
    let before = plugin.value(own).unwrap();
    drawn.point(Pointer::Pressed(Button::Primary, step, Modifiers::default()));
    let mut frames = vec![drawn.frame().0];
    for _ in 0..40 {
        drawn.wait(Duration::from_millis(40));
        let own = drawn.frame().0;
        if frames.last() != Some(&own) {
            frames.push(own);
        }
    }
    plugin.attend();
    let steps = plugin.value(own).unwrap() - before;
    assert!(steps > 5.0 && frames.len() > 5, "{steps}, {}", frames.len());
    drawn.point(Pointer::Released(Button::Primary, step));
}

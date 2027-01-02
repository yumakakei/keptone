// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tests of an editor in a host's window.

use crate::cocoa::{Act, Host, act, children, pixels, resize, until};
use crate::shows::{DRAWINGS, Shows, State, drawing};
use keptone_platform::{Button, Event, Key, Modifiers, Pointer};
use keptone_render::gpu::devices;
use keptone_ui::thread::{Editor, Next, Place, Renderer};
use std::sync::{Arc, Mutex};

/// Every test by its name.
macro_rules! all {
    ($($name:ident),* $(,)?) => {
        pub const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

all! {
    an_editor_lies_in_a_hosts_window,
    an_editor_has_the_keyboard_while_its_content_takes_it,
    editors_come_and_go_while_others_draw,
}

fn coloured(colour: u8) -> Arc<Mutex<State>> {
    Arc::new(Mutex::new(State {
        colour,
        ..State::default()
    }))
}

fn an_editor_lies_in_a_hosts_window() {
    let names: Vec<String> = devices(true).unwrap().map(|(name, _)| name).collect();
    for renderer in DRAWINGS {
        let host = Host::new([200, 150]);
        let scale = host.scale();
        let state = coloured(50);
        let content = Box::new(Shows(Arc::clone(&state)));
        let editor = Editor::open(
            host.within([60, 40]),
            content,
            drawing(renderer),
            Place::default(),
            || (),
        )
        .unwrap();
        // The host finds it there at once.
        let own = host.only();
        // Its lower right corner, beside the letter that it shows, as the view lies in the window's lower left one.
        let shows = |colour: u32, wide: f64| {
            let ground = 0xff00_0709 | colour << 16;
            host.shows(&[([wide - 3.0, 147.0], ground), ([wide - 15.0, 125.0], ground)]);
        };
        shows(50, 60.0);
        // Where the screen is not to be seen, nothing has waited for the first frame yet.
        until(|| !state.lock().unwrap().asked.is_empty());
        let by = state.lock().unwrap().drawn_by.clone();
        assert_eq!(names.contains(&by), renderer == Renderer::Graphics, "{by}");
        assert_eq!(state.lock().unwrap().scale.to_bits(), scale.to_bits());
        let mut changes = state.lock().unwrap();
        changes.colour = 70;
        changes.wake();
        drop(changes);
        shows(70, 60.0);
        // Another size, by whoever has the editor, and by the host itself.
        editor.resize([130, 90]);
        until(|| state.lock().unwrap().size == pixels([130.0, 90.0], scale));
        shows(70, 130.0);
        resize(own, [150.0, 100.0]);
        until(|| state.lock().unwrap().size == pixels([150.0, 100.0], scale));
        shows(70, 150.0);
        assert_eq!(editor.size(), pixels([150.0, 100.0], scale));
        // A press changes what there is to see.
        act(own, Act::Press, [20.0, 30.0], 0);
        let place = [20.0, 70.0].map(|side| side * scale);
        let pressed = Pointer::Pressed(Button::Primary, place, Modifiers::default());
        until(|| state.lock().unwrap().heard.contains(&Event::Pointer(pressed)));
        shows(71, 150.0);
        drop(editor);
        assert_eq!(Arc::strong_count(&state), 1);
        // The view has gone before the host is told that the editor has.
        assert_eq!(children(host.view()), []);
    }
}

fn an_editor_has_the_keyboard_while_its_content_takes_it() {
    let host = Host::new([200, 150]);
    host.take_focus();
    let state = coloured(50);
    let content = Box::new(Shows(Arc::clone(&state)));
    let editor = Editor::open(
        host.within([60, 40]),
        content,
        drawing(Renderer::Processor),
        Place::default(),
        || (),
    )
    .unwrap();
    let own = host.only();
    for _ in 0..2 {
        // From a frame on in which it says so, and until it has heard something after which it does so no longer.
        let mut changes = state.lock().unwrap();
        changes.heard.clear();
        changes.types = true;
        changes.wake();
        drop(changes);
        until(|| host.focus() == own);
        host.write("5\n");
        until(|| host.focus() == host.view());
        let told = [
            Event::Focused(true),
            Event::Written('5'),
            Event::Key(Key::Enter, Modifiers::default()),
            Event::Focused(false),
        ];
        until(|| state.lock().unwrap().typed().len() >= told.len());
        assert_eq!(state.lock().unwrap().typed(), told);
    }
    // What the user copies there goes to the system's clipboard, and what is pasted comes from that.
    let mut changes = state.lock().unwrap();
    (changes.copies, changes.types) = ("音色 1,\n2".into(), true);
    changes.wake();
    drop(changes);
    until(|| host.focus() == own);
    host.write("12");
    until(|| state.lock().unwrap().pasted.is_some());
    let pasted = state.lock().unwrap().pasted.take();
    let (text, frames) = pasted.unwrap();
    assert_eq!(text, "音色 1,\n2");
    // And is drawn.
    until(|| state.lock().unwrap().asked.len() > frames);
    drop(editor);
}

fn editors_come_and_go_while_others_draw() {
    let host = Host::new([200, 150]);
    for renderer in DRAWINGS {
        for _ in 0..10 {
            let states = [(); 2].map(|()| coloured(50));
            let editors = states.each_ref().map(|state| {
                let mut asks = state.lock().unwrap();
                (asks.next, asks.moves) = (Some(Next::Frame), true);
                drop(asks);
                let content = Box::new(Shows(Arc::clone(state)));
                Editor::open(
                    host.within([60, 40]),
                    content,
                    drawing(renderer),
                    Place::default(),
                    || (),
                )
                .unwrap()
            });
            until(|| states.iter().all(|state| state.lock().unwrap().asked.len() >= 2));
            drop(editors);
            assert_eq!(children(host.view()), []);
            assert!(states.iter().all(|state| Arc::strong_count(state) == 1));
        }
    }
}

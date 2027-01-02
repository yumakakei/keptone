// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the tests' editors show.
#![allow(dead_code, reason = "each test takes a part of it")]

use keptone_model::json::Value;
use keptone_platform::{Composition, Event, Key, Pointer, Takes};
use keptone_render::colour::Colour;
use keptone_render::scene::Rect;
use keptone_ui::settings::Settings;
use keptone_ui::text::Face;
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::thread::{Clip, Content, Drawing, Frame, Menu, Next, Renderer, Waker};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// What an editor of the tests' shows: a colour, and what comes after each frame.
#[derive(Debug, Default)]
pub struct State {
    pub colour: u8,
    pub next: Option<Next>,
    /// From when on it has another colour, and asks for nothing more.
    pub later: Option<(Instant, u8)>,
    /// Whether the colour is another at every frame.
    pub moves: bool,
    /// How often it has been asked, by whom, and when.
    pub asked: Vec<(ThreadId, Instant)>,
    pub heard: Vec<Event>,
    pub size: [u32; 2],
    pub scale: f64,
    pub drawn_by: String,
    /// The theme's name, and which of its variants each frame has had that had another one than the last.
    pub theme: String,
    pub variants: Vec<Variant>,
    /// How large its letter is, where it is another than usual.
    pub letter: f32,
    /// How long it takes to say what it shows.
    pub takes: Duration,
    /// How many words the letters' masks had before it was drawn.
    pub words: usize,
    pub waker: Option<Waker>,
    /// Whether it takes the keyboard, until Enter is pressed.
    pub types: bool,
    /// Whether it fails, and the thread that draws with it.
    pub fails: bool,
    /// What its user has set there for every editor.
    pub sets: Option<(&'static str, Value)>,
    /// What is wrong with the user's files.
    pub wrong: Vec<String>,
    /// How often its user has asked for the theme as a file, into which one it has been written, and which themes there are.
    pub exports: usize,
    pub written: Option<String>,
    /// The value of which its user would have the host's menu.
    pub menu: Option<Menu>,
    pub themes: Vec<(String, String)>,
    /// What its user copies by writing a 1, and what has come of the clipboard, for which a 2 asks, after how many frames.
    pub copies: String,
    pub clip: Option<Clip>,
    pub pasted: Option<(String, usize)>,
    /// Where its user writes a text of words, and what has come of the input method there, after how many frames.
    pub writes: Option<[f64; 4]>,
    pub composed: Option<(Composition, usize)>,
}

impl State {
    /// What it has heard of the keyboard.
    pub fn typed(&self) -> Vec<Event> {
        let is_one = |event: &&Event| matches!(event, Event::Key(..) | Event::Written(_) | Event::Focused(_));
        self.heard.iter().filter(is_one).copied().collect()
    }

    /// Says that something has changed.
    pub fn wake(&self) {
        self.waker.as_ref().unwrap().wake();
    }
}

pub struct Shows(pub Arc<Mutex<State>>);

impl Content for Shows {
    fn begin(&mut self, waker: Waker) {
        self.0.lock().unwrap().waker = Some(waker);
    }

    fn show(&mut self, frame: &mut Frame<'_>) -> Next {
        let mut state = self.0.lock().unwrap();
        if state.fails {
            // Whoever looks at the state goes on.
            drop(state);
            panic!("an editor that fails");
        }
        let now = Instant::now();
        state.asked.push((std::thread::current().id(), now));
        if let Some((_, colour)) = state.later.take_if(|(time, _)| now >= *time) {
            (state.colour, state.next) = (colour, None);
        }
        let takes = state.takes;
        state.colour = state.colour.wrapping_add(u8::from(state.moves));
        (state.size, state.scale) = (frame.size, frame.scale);
        frame.drawn_by.clone_into(&mut state.drawn_by);
        state.theme.clone_from(&frame.look.theme.name);
        state.variants.push(frame.look.theme.variant);
        state.variants.dedup();
        state.wrong.clone_from(&frame.look.wrong);
        state.written.clone_from(&frame.look.written);
        state.themes.clone_from(&frame.look.themes);
        let [wide, high] = frame.size.map(|side| i32::try_from(side).unwrap());
        let colour = Colour::of_srgb([state.colour, 7, 9], 1.0);
        frame.scene.solid(Rect::new(0, 0, wide, high), colour);
        let white = Colour([1.0; 4]);
        state.words = frame.text.masks().words().len();
        let letter = if state.letter > 0.0 { state.letter } else { 12.0 };
        frame.text.draw(
            &mut frame.scene,
            Theme::membrane().cut(Face::Mono),
            letter,
            [4.0, 20.0],
            "0",
            white,
        );
        let next = state.next.unwrap_or(Next::Change);
        drop(state);
        std::thread::sleep(takes);
        next
    }

    fn hear(&mut self, event: Event, _now: Instant) -> bool {
        let mut state = self.0.lock().unwrap();
        state.heard.push(event);
        // A press changes what there is to see.
        let presses = matches!(event, Event::Pointer(Pointer::Pressed(..)));
        state.colour += u8::from(presses);
        state.types &= !matches!(event, Event::Key(Key::Enter, _));
        state.clip = match event {
            Event::Written('1') => Some(Clip::Copy(state.copies.clone())),
            Event::Written('2') => Some(Clip::Paste),
            _ => None,
        };
        presses
    }

    fn takes_keys(&self) -> Takes {
        if self.0.lock().unwrap().types {
            Takes::Text
        } else {
            Takes::None
        }
    }

    fn wishes(&mut self, settings: &Settings) -> Option<Settings> {
        let (name, value) = self.0.lock().unwrap().sets.take()?;
        let mut own = settings.clone();
        assert!(own.set(name, &value));
        Some(own)
    }

    fn exports(&mut self) -> bool {
        std::mem::take(&mut self.0.lock().unwrap().exports) > 0
    }

    fn menu(&mut self) -> Option<Menu> {
        self.0.lock().unwrap().menu.take()
    }

    fn clip(&mut self) -> Option<Clip> {
        self.0.lock().unwrap().clip.take()
    }

    fn paste(&mut self, text: &str, _: Instant) -> bool {
        let mut state = self.0.lock().unwrap();
        state.pasted = Some((text.to_owned(), state.asked.len()));
        true
    }

    fn writes_at(&self) -> Option<[f64; 4]> {
        self.0.lock().unwrap().writes
    }

    fn compose(&mut self, composition: Composition) -> bool {
        let mut state = self.0.lock().unwrap();
        state.composed = Some((composition, state.asked.len()));
        true
    }
}

pub const DRAWINGS: [Renderer; 2] = [Renderer::Graphics, Renderer::Processor];

pub fn drawing(renderer: Renderer) -> Drawing {
    let settings = Settings {
        renderer,
        ..Settings::default()
    };
    Drawing {
        settings,
        ..Drawing::default()
    }
}

// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The user's input method for a window on X11 (docs/DESIGN.md §8.1), by the door that `IBus` has on the session's bus for
//! programs in a sandbox (`org.freedesktop.portal.IBus`, \[IBUS\]), at which fcitx 5 answers as well.
//!
//! The method hears of every key while a text of words is written, and says whether it has made anything of that. Until then
//! the key waits, and those after it: nobody waits for the method itself. What it has ended and what is being written come
//! before its word on the key.

use super::{Line, Said, Word, address};
use crate::{Composition, Event};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

/// Who gives a window what it is to have of the method, and the interface of that.
const PORTAL: [&str; 3] = [
    "org.freedesktop.portal.IBus",
    "/org/freedesktop/IBus",
    "org.freedesktop.IBus.Portal",
];
const CONTEXT: &str = "org.freedesktop.IBus.InputContext";

/// What the window can do: show what is being written itself, and say when it has the keyboard (`IBusCapabilite`).
const CAN: u32 = 1 | 1 << 3;

/// Beside the keys that are held, that a key is let go (`IBUS_RELEASE_MASK`).
const RELEASED: u32 = 1 << 30;

/// How long a key waits at the most.
const PATIENCE: Duration = Duration::from_secs(1);

/// What a window hears of the method.
#[derive(Debug)]
pub enum Heard<K> {
    /// A sign that is written, or that something else is being written.
    Event(Event),
    /// A key of which the method has made nothing.
    Key(K),
    /// One that it has the window hear in its place: its symbol, its number, or 0 where it knows of none, and the keys that
    /// are held, and whether it is let go.
    Other([u32; 3], bool),
}

/// A key that waits for the method's word, by the number of the call that tells of it, or 0 behind one of those.
#[derive(Debug)]
struct Waits<K> {
    call: u32,
    key: K,
    since: Instant,
}

/// The method of one window, and the window's keys that wait for it, as the window has them.
#[derive(Debug)]
pub struct Method<K> {
    /// The address of a bus in the place of the session's.
    bus: Option<String>,
    line: Option<Line>,
    /// The call by which something for the window has been asked for, until that comes, and then its path.
    asked: Option<u32>,
    path: Option<String>,
    /// Where the cursor stands while a text is written, by the pixels of the screen: from the left and from above, across
    /// and down; and the same as the method has been told.
    place: Option<[i32; 4]>,
    told: Option<[i32; 4]>,
    /// The call by which the method has been told that the user writes here, until it is done: what comes before that
    /// belongs to somewhere else.
    begun: Option<u32>,
    waiting: VecDeque<Waits<K>>,
    /// What is being written, as the method has it, and what of that the window has: nothing while the method hides it.
    composition: Composition,
    shown: Composition,
}

impl<K> Default for Method<K> {
    fn default() -> Self {
        Self {
            bus: None,
            line: None,
            asked: None,
            path: None,
            place: None,
            told: None,
            begun: None,
            waiting: VecDeque::new(),
            composition: Composition::default(),
            shown: Composition::default(),
        }
    }
}

impl<K> Method<K> {
    /// Looks for it on the bus of an address from now on.
    pub fn look_on(&mut self, bus: &str) {
        self.bus = Some(bus.to_owned());
    }

    /// Has the user write at a place, or no longer: then nothing is left of what has not been ended.
    pub fn write_at(&mut self, place: Option<[i32; 4]>) {
        if self.place.is_none() && place.is_some() && self.line.is_none() {
            let session = || address(|name| std::env::var(name).ok());
            self.line = self.bus.clone().or_else(session).and_then(|bus| Line::new(&bus));
            self.ask();
        }
        self.place = place;
        if place.is_none() {
            // Whoever says so knows it.
            self.forget(&mut Vec::new());
        }
        self.tell();
    }

    /// Asks for something of the method's for the window.
    fn ask(&mut self) {
        let words = [Word::Text("keptone")];
        let line = self.line.as_mut();
        self.asked = line.map(|line| line.call(PORTAL, "CreateInputContext", &words));
        (self.path, self.told, self.begun) = (None, None, None);
    }

    /// Tells the method what it does not know yet of where the user writes.
    fn tell(&mut self) {
        let (Some(line), Some(path)) = (&mut self.line, &self.path) else {
            return;
        };
        let of = [PORTAL[0], path, CONTEXT];
        if self.place == self.told {
            return;
        }
        if let Some(place) = self.place {
            if self.told.is_none() {
                self.begun = Some(line.call(of, "FocusIn", &[]));
            }
            line.call(of, "SetCursorLocation", &place.map(Word::Whole));
        } else {
            line.call(of, "Reset", &[]);
            line.call(of, "FocusOut", &[]);
        }
        self.told = self.place;
    }

    /// Has it hear of a key, by its symbol, its number and the keys that are held, and keeps that until the method has said
    /// what it has made of it. The key comes back at once where there is nobody to hear of it, and none waits before it.
    pub fn strike(&mut self, key: K, [symbol, number, held]: [u32; 3], is_pressed: bool) -> Option<K> {
        let call = match (&mut self.line, &self.path) {
            (Some(line), Some(path)) if self.told.is_some() => {
                let held = if is_pressed { held } else { held | RELEASED };
                let words = [symbol, number, held].map(Word::Number);
                line.call([PORTAL[0], path, CONTEXT], "ProcessKeyEvent", &words)
            }
            _ if self.waiting.is_empty() => return Some(key),
            _ => 0,
        };
        let since = Instant::now();
        self.waiting.push_back(Waits { call, key, since });
        None
    }

    /// What is being written, as far as it is to be seen.
    pub fn composed(&self) -> Composition {
        self.shown.clone()
    }

    /// The bus, for the thread that waits: what comes of it, and, where not all has been said yet, its room for that.
    pub fn files(&self) -> (Option<BorrowedFd<'_>>, Option<BorrowedFd<'_>>) {
        let line = self.line.as_ref();
        let is_full = line.filter(|line| !line.going.is_empty());
        (
            line.map(|line| line.stream.as_fd()),
            is_full.map(|line| line.stream.as_fd()),
        )
    }

    /// When the first key has waited for long enough.
    pub fn due(&self) -> Option<Instant> {
        self.waiting.front().and_then(|first| first.since.checked_add(PATIENCE))
    }

    /// Goes on with what there is to say, and adds what has come.
    pub fn go_on(&mut self, heard: &mut Vec<Heard<K>>) {
        let Some(line) = &mut self.line else { return };
        let mut said = Vec::new();
        let is_there = line.go_on(&mut said);
        for own in said {
            self.hear(own, heard);
        }
        if !is_there || self.due().is_some_and(|due| due <= Instant::now()) {
            self.end(heard);
        }
    }

    /// It has gone, or says nothing any more: whatever waits for it is the window's.
    fn end(&mut self, heard: &mut Vec<Heard<K>>) {
        self.line = None;
        (self.asked, self.path, self.told, self.begun) = (None, None, None, None);
        self.forget(heard);
        heard.extend(self.waiting.drain(..).map(|own| Heard::Key(own.key)));
    }

    /// What the bus says.
    fn hear(&mut self, said: Said, heard: &mut Vec<Heard<K>>) {
        // Whether it is of what the user writes here.
        let is_here = self.told.is_some() && self.begun.is_none();
        match said {
            Said::Given(call, path) if self.asked == Some(call) => {
                let of = [PORTAL[0], &path, CONTEXT];
                if let Some(line) = &mut self.line {
                    line.call(of, "SetCapabilities", &[Word::Number(CAN)]);
                }
                (self.asked, self.path) = (None, Some(path));
                self.tell();
            }
            // Nobody has any: whoever writes the next text asks again.
            Said::Refused(call) if self.asked == Some(call) => self.end(heard),
            Said::Done(call) | Said::Refused(call) if self.begun == Some(call) => self.begun = None,
            Said::Taken(call, is_taken) => self.answer(call, is_taken, heard),
            // The one that there was has gone, with what was being written, and another one may have come in its place.
            Said::Refused(call) if self.waiting.iter().any(|own| own.call == call) => {
                self.forget(heard);
                self.answer(call, false, heard);
                self.ask();
            }
            Said::Ended(text) if is_here => {
                heard.extend(text.chars().filter_map(Event::written).map(Heard::Event));
            }
            Said::Composed(composition, is_seen) if is_here => {
                self.composition = composition;
                self.show(is_seen, heard);
            }
            Said::Shown(is_seen) if is_here => self.show(is_seen, heard),
            Said::Forwarded([symbol, number, held]) if is_here => {
                heard.push(Heard::Other([symbol, number, held & !RELEASED], held & RELEASED != 0));
            }
            _ => {}
        }
    }

    /// The method's word on the key of a call, if there is one, and that on all before it.
    fn answer(&mut self, call: u32, is_taken: bool, heard: &mut Vec<Heard<K>>) {
        let Some(place) = self.waiting.iter().position(|own| own.call == call) else {
            return;
        };
        for own in self.waiting.drain(..=place) {
            if !(own.call == call && is_taken) {
                heard.push(Heard::Key(own.key));
            }
        }
        // Those of which it has not heard have waited for the ones before them alone.
        while let Some(own) = self.waiting.pop_front_if(|own| own.call == 0) {
            heard.push(Heard::Key(own.key));
        }
    }

    /// Nothing is being written any more.
    fn forget(&mut self, heard: &mut Vec<Heard<K>>) {
        self.composition = Composition::default();
        self.show(false, heard);
    }

    /// Shows what is being written, or hides it, of which the window hears where it has something else then.
    fn show(&mut self, is_seen: bool, heard: &mut Vec<Heard<K>>) {
        let shown = if is_seen {
            self.composition.clone()
        } else {
            Composition::default()
        };
        if self.shown != shown {
            self.shown = shown;
            heard.push(Heard::Event(Event::Composed));
        }
    }
}

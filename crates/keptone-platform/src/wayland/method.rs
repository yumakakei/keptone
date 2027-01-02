// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The input method of a seat of a Wayland compositor (docs/DESIGN.md §8.1) \[WAYLAND-PROTOCOLS\].
//!
//! The compositor tells a window that gets the keyboard that its user may write by the method there, and the window says
//! for how long there is a text to write, and where its cursor stands. What the method says comes in parts, and holds as
//! one with the word that ends them: a text that it has ended, and another one that is being written.

use super::client::{Client, Object, Value, Word, ZWP_TEXT_INPUT};
use super::{Ears, Held, Said, end, hear};
use crate::{Composition, Event};
use std::ffi::CString;

/// What a window has to do with it.
#[derive(Debug)]
pub struct Method {
    /// What gives the seats' methods, and this seat's.
    manager: Object,
    own: Object,
    /// Whether the window has what the user writes.
    is_here: bool,
    /// Where the cursor stands while a text is written, in the compositor's units: from the left and from above, across and
    /// down; and the same as the compositor has been told.
    place: Option<[i32; 4]>,
    told: Option<[i32; 4]>,
    /// How often that has been told anything, and as how many times that was when the window began to write last.
    count: u32,
    first: u32,
    /// What holds with the next word that says so.
    next: (String, Composition),
    composition: Composition,
}

impl Method {
    /// That of a seat, by what gives them.
    pub fn new(client: &Client, manager: Object, seat: Object, ears: &Ears) -> Option<Self> {
        let words = [Word::New, Word::Object(Some(seat))];
        let own = client.make(manager, c"get_text_input", &ZWP_TEXT_INPUT, &words)?;
        hear(client, own, ears);
        Some(Self {
            manager,
            own,
            is_here: false,
            place: None,
            told: None,
            count: 0,
            first: 0,
            next: Default::default(),
            composition: Composition::default(),
        })
    }

    /// Has the user write at a place, or no longer: then nothing is left of what has not been ended.
    pub fn write_at(&mut self, client: &Client, place: Option<[i32; 4]>) {
        self.place = place;
        if place.is_none() {
            self.composition = Composition::default();
        }
        self.tell(client);
    }

    /// Tells the compositor what it does not know yet, which it takes from who has the keyboard alone.
    fn tell(&mut self, client: &Client) {
        if !self.is_here || self.place == self.told {
            return;
        }
        self.count = self.count.wrapping_add(1);
        if let Some(place) = self.place {
            if self.told.is_none() {
                client.ask(self.own, c"enable", &[]);
                (self.first, self.next) = (self.count, Default::default());
            }
            client.ask(self.own, c"set_cursor_rectangle", &place.map(Word::Int));
        } else {
            client.ask(self.own, c"disable", &[]);
        }
        client.ask(self.own, c"commit", &[]);
        self.told = self.place;
    }

    /// Hears what the compositor says of it, adds what the window hears by that, and says whether that was for it.
    pub fn hear(&mut self, held: &Held, said: &Said, heard: &mut Vec<Event>) -> bool {
        if !self.own.is(said.object) {
            return false;
        }
        let text = |text: &CString| String::from_utf8_lossy(text.to_bytes()).into_owned();
        match (said.name.to_bytes(), said.values.as_slice()) {
            (b"enter", [Value::Object(surface)]) if held.surface.is(*surface) => {
                self.is_here = true;
                self.tell(&held.client);
            }
            // The compositor has forgotten what it has been told.
            (b"leave", _) => {
                (self.is_here, self.told) = (false, None);
                self.compose(Composition::default(), heard);
            }
            (b"commit_string", [Value::Text(ended)]) => self.next.0 = text(ended),
            (b"preedit_string", [Value::Text(own), Value::Int(from), Value::Int(to)]) => {
                let text = text(own);
                let at = signs_before(&text, *from).zip(signs_before(&text, *to));
                let at = at.map(|(from, to)| from.min(to)..from.max(to));
                self.next.1 = Composition { text, at };
            }
            (b"done", [Value::Uint(count)]) => {
                let (ended, composition) = std::mem::take(&mut self.next);
                // By how many of the window's words the compositor had heard as it said this, it may belong to what the
                // window wrote before.
                let is_late = self.first.wrapping_sub(*count).cast_signed() > 0;
                if self.told.is_some() && !is_late {
                    heard.extend(ended.chars().filter_map(Event::written));
                    self.compose(composition, heard);
                }
            }
            _ => {}
        }
        true
    }

    /// Notes what is being written from now on, where that is something else.
    fn compose(&mut self, composition: Composition, heard: &mut Vec<Event>) {
        if self.composition != composition {
            self.composition = composition;
            heard.push(Event::Composed);
        }
    }

    /// What is being written.
    pub fn composed(&self) -> Composition {
        self.composition.clone()
    }

    /// Lets all that it has of the compositor's go.
    pub fn end(&self, client: &Client) {
        for object in [self.own, self.manager] {
            end(client, object);
        }
    }
}

/// How many signs lie before a byte of a text: none where that is within a sign or beyond the text, or below 0, by which a
/// method says that it shows no cursor.
fn signs_before(text: &str, byte: i32) -> Option<usize> {
    let before = text.get(..usize::try_from(byte).ok()?)?;
    Some(before.chars().count())
}

#[cfg(test)]
mod tests {
    use super::signs_before;

    #[test]
    fn a_place_within_a_text_is_told_by_its_signs() {
        let text = "aé音b";
        for (byte, signs) in [
            (-1, None),
            (0, Some(0)),
            (1, Some(1)),
            (2, None),
            (3, Some(2)),
            (5, None),
            (6, Some(3)),
            (7, Some(4)),
            (8, None),
            (i32::MIN, None),
            (i32::MAX, None),
        ] {
            assert_eq!(signs_before(text, byte), signs, "{byte}");
        }
    }
}

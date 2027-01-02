// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A line of text that a user writes in: its signs, where the cursor stands among them, and how much of it is selected.

use keptone_platform::{Key, Modifiers};
use std::ops::Range;

/// A line of text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    signs: Vec<char>,
    /// How many signs lie before the cursor, and before the other end of what is selected: as many where nothing is.
    cursor: usize,
    other: usize,
}

impl Line {
    /// One that has a text, all of it selected, so that whatever is written takes its place.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let signs: Vec<char> = text.chars().collect();
        Self {
            cursor: signs.len(),
            other: 0,
            signs,
        }
    }

    /// Its signs.
    #[must_use]
    pub fn signs(&self) -> &[char] {
        &self.signs
    }

    /// The text.
    #[must_use]
    pub fn text(&self) -> String {
        self.signs.iter().collect()
    }

    /// How many signs lie before the cursor.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// Which signs are selected.
    #[must_use]
    pub fn selected(&self) -> Range<usize> {
        self.cursor.min(self.other)..self.cursor.max(self.other)
    }

    /// Takes the cursor to where so many signs lie before it, and selects what lies between that and the other end where
    /// that is asked for.
    pub fn go(&mut self, to: usize, selects: bool) {
        self.cursor = to.min(self.signs.len());
        if !selects {
            self.other = self.cursor;
        }
    }

    /// Writes a text in the place of what is selected: its lines as one, with a blank between each and the next, since a
    /// line has no place for what only tells a machine something.
    pub fn write(&mut self, text: &str) {
        let parts = text.split(char::is_control).filter(|part| !part.is_empty());
        let signs: Vec<char> = parts.collect::<Vec<_>>().join(" ").chars().collect();
        let selected = self.selected();
        let next = selected.start + signs.len();
        self.signs.splice(selected, signs);
        self.go(next, false);
    }

    /// Does what a key is there for in a text, and says whether it is there for anything: an arrow goes on by a sign, with
    /// Control held to the end, and with Shift held it takes what it passes with it. What is cut goes, and whoever asks
    /// takes that and what is copied before ([`Line::selected`]).
    pub fn hear(&mut self, key: Key, keys: Modifiers) -> bool {
        let selected = self.selected();
        let leaves = !selected.is_empty() && !keys.shift && !keys.control;
        let end = self.signs.len();
        match key {
            Key::Left if leaves => self.go(selected.start, false),
            Key::Right if leaves => self.go(selected.end, false),
            Key::Left if !keys.control => self.go(self.cursor.saturating_sub(1), keys.shift),
            Key::Right if !keys.control => self.go(self.cursor + 1, keys.shift),
            Key::Left | Key::Home => self.go(0, keys.shift),
            Key::Right | Key::End => self.go(end, keys.shift),
            Key::Letter('a') => {
                self.go(0, false);
                self.go(end, true);
            }
            Key::Letter('c' | 'v') => {}
            Key::Backspace | Key::Delete | Key::Letter('x') => {
                if selected.is_empty() && key != Key::Letter('x') {
                    let way = if key == Key::Delete { Key::Right } else { Key::Left };
                    self.hear(way, Modifiers { shift: true, ..keys });
                }
                let selected = self.selected();
                let start = selected.start;
                self.signs.drain(selected);
                self.go(start, false);
            }
            _ => return false,
        }
        true
    }
}

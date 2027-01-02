// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The name of a part's patch in the header, and what a user writes there (docs/UI.md §4.1.2).

use super::Overview;
use crate::writing::Writing;
use keptone_host::steps::Origin;
use keptone_model::voice::Name;
use keptone_platform::{Composition, Key, Modifiers};

/// A name while a user writes it.
#[derive(Debug)]
pub(super) struct Naming {
    pub writing: Writing,
    /// The part whose patch has it, and where that belongs.
    part: usize,
    origin: Origin,
}

impl Overview {
    /// Presses the name's field at a place from the window's left edge, in which the user writes from then on.
    pub(super) fn touch_the_name(&mut self, x: f64, keys: Modifiers) {
        // What is written in a field of the settings is taken, as by any click beside that.
        self.screen.iter_mut().for_each(super::Screen::enter);
        self.take_changes();
        let (part, seen) = (self.shown(), self.view.seen());
        let Some(own) = seen.parts.get(part) else { return };
        let naming = self.naming.get_or_insert_with(|| Naming {
            writing: Writing::default(),
            part,
            origin: seen.origin_of(part),
        });
        naming.writing.touch(x, keys, own.patch.voice.name.as_str());
    }

    /// Does what a key does there.
    pub(super) fn strike_the_name(&mut self, key: Key, keys: Modifiers) {
        match key {
            Key::Enter | Key::Tab => self.take_the_name(),
            Key::Escape => self.naming = None,
            _ => {
                if let Some(own) = &mut self.naming {
                    own.writing.hear(key, keys);
                }
            }
        }
    }

    /// Writes a sign or more of them there.
    pub(super) fn write_the_name(&mut self, text: &str) {
        let seen = self.view.seen();
        if let Some(own) = &mut self.naming
            && let Some(part) = seen.parts.get(own.part)
        {
            own.writing.write(text, part.patch.voice.name.as_str());
        }
    }

    /// Has the input method be about to write something there, and says whether anybody writes there.
    pub(super) fn compose_the_name(&mut self, composition: Composition) -> bool {
        let seen = self.view.seen();
        let Some(own) = &mut self.naming else { return false };
        let Some(part) = seen.parts.get(own.part) else {
            return false;
        };
        own.writing.compose(composition, part.patch.voice.name.as_str());
        true
    }

    /// Has the patch be called what is written there, and leaves the field.
    pub(super) fn take_the_name(&mut self) {
        let own = self.naming.take();
        if let Some((part, text)) = own.and_then(|own| Some((own.part, own.writing.words()?))) {
            self.view.rename(&mut self.step, part, Name::new(text));
        }
    }

    /// Leaves it as it was where another part is shown by now, or where the part has another patch.
    pub(super) fn keep_the_name(&mut self) {
        let (shown, seen) = (self.shown(), self.view.seen());
        let is_there = |own: &mut Naming| own.part == shown && own.origin == seen.origin_of(shown);
        self.naming.take_if(|own| !is_there(own));
    }
}

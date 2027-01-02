// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What keys do in the editor (docs/UI.md §6): in the field in which a user writes, and else from one place to another and
//! what a click does there.

use super::{Overview, has_one};
use crate::places::{Act, Region, Target};
use crate::popover::Popover;
use crate::screen::Screen;
use crate::thread::Clip;
use crate::ways::Way;
use keptone_platform::{Key, Modifiers, Takes};
use std::time::Instant;

/// When the editor has the keyboard, `ui.keyboard_focus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keyboard {
    /// While a user writes in it.
    #[default]
    Editing,
    /// From a click on it on, until the user goes elsewhere.
    Editor,
}

/// What the editor has to do with the keyboard.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Typing {
    /// When it has it by the user's settings.
    pub when: Keyboard,
    /// Whether the user goes about in it by keys, so that it has the keyboard also where nothing is written.
    pub is_in: bool,
    /// Whether its window has the keyboard.
    pub has_keys: bool,
}

impl Typing {
    /// Has the user be in the editor, as by a click, or no longer.
    pub fn come(&mut self, is_in: bool) {
        self.is_in = is_in && self.when == Keyboard::Editor;
    }
}

impl Overview {
    /// Which keys the editor has a use for.
    pub(super) fn takes(&self) -> Takes {
        if self.naming.is_some() {
            return Takes::Words;
        }
        if self.popover.is_some() || self.is_written() {
            return Takes::Text;
        }
        match self.places.focus() {
            _ if !self.typing.is_in => Takes::None,
            Some((Target::Value(own), _)) if has_one(own) => Takes::Numbers,
            Some((Target::Entry(_), _)) => Takes::Numbers,
            _ => Takes::Ways,
        }
    }

    /// Goes by when the editor is to have the keyboard, and has the next frame show where the keys are, where nothing is
    /// written by them.
    pub(super) fn show_keys(&mut self, when: Keyboard) {
        self.typing.when = when;
        self.typing.come(self.typing.is_in);
        let is_written = self.popover.is_some() || self.is_written() || self.naming.is_some();
        self.places.show_focus(self.typing.is_in && !is_written);
        self.reveal();
    }

    /// Whether the user writes in a field of the settings.
    pub(super) fn is_written(&self) -> bool {
        self.screen.as_ref().is_some_and(Screen::is_written)
    }

    /// Does what a key does: in the field in which the user writes, to the value whose popover is open, or else where the
    /// keys are.
    pub(super) fn strike(&mut self, key: Key, keys: Modifiers, now: Instant) {
        let is_open = self.popover.is_some();
        match key {
            Key::Letter('c' | 'x') => self.clip = self.selected().map(Clip::Copy),
            Key::Letter('v') => self.clip = Some(Clip::Paste),
            _ => {}
        }
        // What has been begun with the graph ends first.
        if key == Key::Escape && !is_open && self.naming.is_none() && self.drop_hands() {
            self.places.let_go();
            return;
        }
        if self.naming.is_some() {
            self.strike_the_name(key, keys);
        } else if key == Key::Tab && (is_open || self.is_written()) {
            self.write_on(!keys.shift, now);
        } else if is_open {
            self.acts_in = self.opened_in;
            self.press(key, keys, now);
        } else if self.is_written() {
            self.screen.iter_mut().for_each(|screen| screen.press(key, keys));
            self.take_changes();
        } else if self.typing.is_in {
            self.turn_on(None, now);
            self.go(key, keys, now);
        }
    }

    /// Takes what is written, and goes on to the next field of the region, or to the one before; stays where what is written
    /// says no value.
    fn write_on(&mut self, is_forth: bool, now: Instant) {
        let (target, region) = if let Some(popover) = &self.popover {
            let from = (Target::Value(popover.parameter()), self.opened_in);
            self.click(Target::Done, Modifiers::default());
            if self.popover.is_some() {
                return;
            }
            from
        } else {
            let Some(which) = self.screen.as_ref().and_then(Screen::written) else {
                return;
            };
            self.screen.iter_mut().for_each(Screen::enter);
            self.take_changes();
            (Target::Entry(which), Region::Settings)
        };
        self.places.go_on(target, region, is_forth);
        self.do_what_a_click_does(Modifiers::default(), now);
    }

    /// Goes where a key goes that does not write, or does what a click does there.
    fn go(&mut self, key: Key, keys: Modifiers, now: Instant) {
        if keys.shift && self.nudge(key) {
            return;
        }
        let way = match key {
            Key::Tab => Way::Region(!keys.shift),
            Key::Left | Key::Right => Way::Along(key == Key::Right),
            Key::Up | Key::Down => Way::Across(key == Key::Down),
            Key::Home | Key::End => Way::End(key == Key::End),
            Key::Enter => return self.do_what_a_click_does(keys, now),
            Key::Escape if self.list.picker.take().is_some() => return,
            // The screen goes first, and then the keyboard goes back to the host.
            Key::Escape if self.screen.is_some() => return self.open_the_screen(false),
            Key::Escape => {
                self.typing.is_in = false;
                return;
            }
            Key::Letter('z') => return self.click(if keys.shift { Target::Redo } else { Target::Undo }, keys),
            Key::Letter('y') => return self.click(Target::Redo, keys),
            Key::Delete | Key::Backspace => return self.cut_there(now),
            _ => return,
        };
        self.places.go_by(way);
    }

    /// Does what a click does where the keys are.
    fn do_what_a_click_does(&mut self, keys: Modifiers, now: Instant) {
        let Some(act) = self.places.press(keys) else { return };
        // A key that is pressed twice makes no double click.
        self.clicked = None;
        self.do_there(act, now);
        // Nobody holds it.
        if let Act::Press(target, ..) = act {
            self.do_there(Act::Drop(target), now);
        }
    }

    /// Has the next frame show the whole of what the keys have gone to since the last one.
    fn reveal(&mut self) {
        /// What stays free beside it.
        const BESIDE: f64 = 8.0;
        let hidden = self.places.hidden();
        if hidden == 0.0 {
            return;
        }
        let by = hidden + BESIDE.copysign(hidden);
        if let Some((_, region)) = self.places.focus()
            && let Some(own) = self.scroll(region)
        {
            own.go(by);
        }
    }

    /// What is selected in the field in which the user writes, where anything is.
    fn selected(&self) -> Option<String> {
        let name = self.naming.as_ref().map(|own| own.writing.selected());
        let value = || self.popover.as_ref().map(Popover::selected);
        let setting = || self.screen.as_ref().map(Screen::selected);
        name.or_else(value).or_else(setting).flatten()
    }

    /// Writes a sign or more of them in the field in which the user writes, or in that of the value or the setting where the
    /// keys are.
    pub(super) fn write(&mut self, text: &str, now: Instant) {
        if self.naming.is_some() {
            self.write_the_name(text);
            return;
        }
        if self.popover.is_none() && !self.is_written() {
            if self.takes() != Takes::Numbers {
                return;
            }
            self.do_what_a_click_does(Modifiers::default(), now);
        }
        if let Some(screen) = &mut self.screen {
            screen.write(text);
            return;
        }
        let value = |popover: &Popover| self.view.seen().value(popover.parameter());
        if let Some(value) = self.popover.as_ref().and_then(value)
            && let Some(popover) = &mut self.popover
        {
            popover.write(text, value);
        }
    }
}

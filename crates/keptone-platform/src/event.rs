// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a window hears, the same on every windowing system.

use std::ops::Range;

/// A place in a window: pixels of the display to the right of its left side and
/// below its top.
pub type Point = [f64; 2];

/// A part of a window: the pixels from its left side and its top up to its right side
/// and its bottom, without those.
pub type Part = [u32; 4];

/// The bar above a window that has its frame itself, as its desktop draws none: what of it is to
/// be drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bar {
    /// Its pixels across and down. A press on its last square closes the window.
    pub size: [u32; 2],
    /// The window's title.
    pub title: String,
}

/// What a window hears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The display takes the next frame, of which the window had asked to be told.
    Due,
    /// It has so many pixels across and down from now on.
    Resized([u32; 2]),
    /// The system's scale is another: so many pixels of the display for each of the
    /// editor's own.
    Rescaled(f64),
    /// What it showed is lost, and has to be drawn again.
    Lost,
    /// The user has closed it, or its host's window has gone and taken it along.
    Closed,
    /// The pointer has done something.
    Pointer(Pointer),
    /// A key does what it is there for, as it is pressed and again and again while it is held, with these keys held.
    Key(Key, Modifiers),
    /// Keys have written a sign, by the map that the user's desktop has for them.
    Written(char),
    /// The window has the keyboard from now on, or has it no longer.
    Focused(bool),
    /// The clipboard's text has come, for which the window has asked ([`crate::Window::pasted`]).
    Pasted,
    /// What the user is writing by the system's input method has become something else ([`crate::Window::composed`]). What
    /// that has ended comes before this, sign by sign ([`Self::Written`]).
    Composed,
}

/// What a user is writing by the system's input method, such as a word by its sound that is about to get the signs of its
/// own: it is seen where the cursor stands, and belongs to no text until the method has ended it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    /// Its signs: none where nothing is being written so.
    pub text: String,
    /// Before which of its signs the method's own cursor stands, or for which ones of them, from one up to another, the user
    /// is choosing others; none where the method shows neither.
    pub at: Option<Range<usize>>,
}

/// Which keys a window takes from its host, while it has the keyboard. The others are the host's, its space bar first of
/// all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Takes {
    /// None: it does not have the keyboard.
    #[default]
    None,
    /// Those by which a user goes about in the editor and does what a click does: the tabulator's, the arrows, those to the
    /// beginning and to the end, Enter and Escape, those that take something away, and the shortcuts by which a step is
    /// taken back or done again.
    Ways,
    /// These, and the signs with which a number begins.
    Numbers,
    /// Those that a text has a use for that is being written: every sign but a blank, the keys that move within the text,
    /// change it or end it, and the shortcuts that take all of it, copy it, cut it and paste another one.
    Text,
    /// The same of a text of words, for which a blank is a sign as any other.
    Words,
}

impl Takes {
    /// Whether it has a key, by what that means.
    pub(crate) const fn has(self, event: &Event) -> bool {
        // Those with which a system or a host goes from one of its windows to the next are none of these.
        const fn is_alone(keys: Modifiers) -> bool {
            !keys.control && !keys.alt
        }
        match (self, event) {
            (Self::Text, Event::Written(sign)) => *sign != ' ',
            (Self::Text | Self::Words, Event::Key(Key::Letter(letter), _)) => matches!(letter, 'a' | 'c' | 'v' | 'x'),
            (_, Event::Key(Key::Tab, keys)) => !matches!(self, Self::None) && is_alone(*keys),
            (Self::Words, Event::Written(_)) | (Self::Text | Self::Words, Event::Key(..)) => true,
            (Self::Numbers, Event::Written(sign)) => matches!(sign, '0'..='9' | '+' | '-' | '\u{2212}' | '.' | ','),
            (Self::Ways | Self::Numbers, Event::Key(key, keys)) => match key {
                Key::Letter(letter) => matches!(letter, 'y' | 'z'),
                Key::Enter => !keys.alt,
                Key::PageUp | Key::PageDown => false,
                _ => is_alone(*keys),
            },
            _ => false,
        }
    }
}

impl Event {
    /// A sign that keys have written: not one that only tells a machine something.
    pub(crate) fn written(sign: char) -> Option<Self> {
        (!sign.is_control()).then_some(Self::Written(sign))
    }

    /// Puts it behind what a window has heard. Of the places of a motion the last counts, for as long as the same keys
    /// are held, and of the window's sizes the last of all.
    pub(crate) fn follow(self, heard: &mut Vec<Self>) {
        match self {
            Self::Pointer(Pointer::Moved(_, keys)) => {
                let is_same = |last: &Self| matches!(last, Self::Pointer(Pointer::Moved(_, held)) if *held == keys);
                heard.pop_if(|last| is_same(last));
            }
            Self::Resized(_) => heard.retain(|event| !matches!(event, Self::Resized(_))),
            _ => {}
        }
        heard.push(self);
    }
}

/// What a pointer does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    /// It is at a place, which may lie outside of the window while a button is held, with these keys held.
    Moved(Point, Modifiers),
    /// It has left the window.
    Left,
    /// A button is pressed at a place, with these keys held.
    Pressed(Button, Point, Modifiers),
    /// A button is let go at a place.
    Released(Button, Point),
    /// A wheel has turned at a place by so many of its notches to the right and down,
    /// with these keys held.
    Scrolled([f64; 2], Point, Modifiers),
}

/// A pointer's buttons that the editor knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    /// The one that acts.
    Primary,
    /// The one that opens menus.
    Secondary,
    /// The wheel's.
    Middle,
}

/// A key that writes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// The one that ends a line, or the same of the block of digits.
    Enter,
    /// Escape.
    Escape,
    /// The tabulator's.
    Tab,
    /// The one that takes away what lies before.
    Backspace,
    /// The one that takes away what comes next.
    Delete,
    /// An arrow.
    Left,
    /// The same.
    Right,
    /// The same.
    Up,
    /// The same.
    Down,
    /// To the beginning.
    Home,
    /// To the end.
    End,
    /// A page back.
    PageUp,
    /// A page on.
    PageDown,
    /// That of a letter or another sign with Control held, or with Command on macOS: a shortcut's, a small letter.
    Letter(char),
}

/// The keys that change what others or a pointer do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Control, or on macOS Command: the one of shortcuts.
    pub control: bool,
    /// Alt, or on macOS Option.
    pub alt: bool,
}

#[cfg(test)]
mod tests {
    use super::{Button, Event, Key, Modifiers, Pointer, Takes};

    #[test]
    fn a_window_takes_the_keys_for_which_its_user_has_a_use_there() {
        let none = Modifiers::default();
        let shift = Modifiers { shift: true, ..none };
        let control = Modifiers { control: true, ..none };
        let alt = Modifiers { alt: true, ..none };
        let key = |key, keys| Event::Key(key, keys);
        let numbers = "0123456789+-\u{2212}.,"
            .chars()
            .map(|sign| (Event::Written(sign), [false, true, true]));
        let others = "akéあ!*/%"
            .chars()
            .map(|sign| (Event::Written(sign), [false, false, true]));
        let keys = [
            (Event::Written(' '), [false; 3]),
            (key(Key::Tab, none), [true; 3]),
            (key(Key::Tab, shift), [true; 3]),
            (key(Key::Tab, control), [false; 3]),
            (key(Key::Tab, alt), [false; 3]),
            (key(Key::Enter, shift), [true; 3]),
            (key(Key::Enter, control), [true; 3]),
            (key(Key::Enter, alt), [false, false, true]),
            (key(Key::Letter('a'), control), [false, false, true]),
            (key(Key::Letter('z'), control), [true, true, false]),
            (key(Key::Letter('y'), control), [true, true, false]),
            (key(Key::Letter('c'), control), [false, false, true]),
            (key(Key::Letter('v'), control), [false, false, true]),
            (key(Key::Letter('x'), control), [false, false, true]),
            (key(Key::Letter('s'), control), [false; 3]),
            (Event::Focused(true), [false; 3]),
            (Event::Pointer(Pointer::Left), [false; 3]),
        ];
        let ways = [
            Key::Escape,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Home,
            Key::End,
            Key::Backspace,
            Key::Delete,
        ];
        let ways = ways.into_iter().flat_map(|own| {
            [
                (key(own, none), [true; 3]),
                (key(own, shift), [true; 3]),
                (key(own, control), [false, false, true]),
                (key(own, alt), [false, false, true]),
            ]
        });
        let within = [Key::PageUp, Key::PageDown].map(|own| (key(own, none), [false, false, true]));
        for (event, has) in numbers.chain(others).chain(keys).chain(ways).chain(within) {
            let own = [Takes::Ways, Takes::Numbers, Takes::Text].map(|takes| takes.has(&event));
            assert_eq!(own, has, "{event:?}");
            assert!(!Takes::None.has(&event));
            let is_blank = event == Event::Written(' ');
            assert_eq!(Takes::Words.has(&event), has[2] || is_blank, "{event:?}");
        }
    }

    #[test]
    fn of_the_places_of_a_motion_the_last_counts() {
        let none = Modifiers::default();
        let shift = Modifiers { shift: true, ..none };
        let moved = |x: f64, keys| Event::Pointer(Pointer::Moved([x, 5.0], keys));
        let released = Event::Pointer(Pointer::Released(Button::Primary, [2.0, 5.0]));
        let (small, large) = (Event::Resized([10, 20]), Event::Resized([30, 40]));
        let mut heard = Vec::new();
        for event in [
            moved(1.0, none),
            small,
            moved(2.0, none),
            moved(3.0, none),
            // How far it has come with other keys held counts apart.
            moved(4.0, shift),
            moved(5.0, shift),
            released,
            moved(6.0, shift),
            large,
            moved(7.0, shift),
        ] {
            event.follow(&mut heard);
        }
        let expected = [
            moved(1.0, none),
            moved(3.0, none),
            moved(5.0, shift),
            released,
            moved(6.0, shift),
            large,
            moved(7.0, shift),
        ];
        assert_eq!(heard, expected);
    }
}

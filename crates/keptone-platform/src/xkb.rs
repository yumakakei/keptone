// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the keys of a keyboard write and do on Linux, by the map that its desktop has for
//! them, as libxkbcommon reads it \[XKBCOMMON\]: a server of X11 is asked for it, and a
//! compositor of Wayland gives it as text.
//!
//! The library is there wherever a desktop is, and is loaded once a window takes the
//! keyboard. Where it is missing the window hears of no key.

pub mod library;

use crate::{Event, Key, Modifiers};
use library::{OfServer, Xkb};
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};

/// A keyboard's map, and which of its keys and groups are held.
#[derive(Debug)]
pub struct Keyboard {
    xkb: Xkb,
    map: NonNull<c_void>,
    state: NonNull<c_void>,
}

// SAFETY: the library keeps nothing of a thread's, and both are this one's alone.
unsafe impl Send for Keyboard {}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // SAFETY: nobody else has the state.
        unsafe { (self.xkb.xkb_state_unref)(self.state.as_ptr()) };
        // SAFETY: nor the map.
        unsafe { (self.xkb.xkb_keymap_unref)(self.map.as_ptr()) };
    }
}

impl Keyboard {
    /// One by what makes a map with a context of the library's.
    fn by(make: impl FnOnce(&Xkb, *mut c_void) -> *mut c_void) -> Option<Self> {
        let xkb = Xkb::load()?;
        // SAFETY: no flag is given.
        let context = NonNull::new(unsafe { (xkb.xkb_context_new)(0) })?;
        // It writes nothing where the host's own messages go but what tells of an error of its own.
        // SAFETY: the context is there.
        unsafe { (xkb.xkb_context_set_log_level)(context.as_ptr(), library::CRITICAL) };
        let map = make(&xkb, context.as_ptr());
        // The map has a hold on it of its own.
        // SAFETY: the context is this one's.
        unsafe { (xkb.xkb_context_unref)(context.as_ptr()) };
        let map = NonNull::new(map)?;
        // SAFETY: the map is there.
        let state = unsafe { (xkb.xkb_state_new)(map.as_ptr()) };
        let Some(state) = NonNull::new(state) else {
            // SAFETY: nobody else has the map.
            unsafe { (xkb.xkb_keymap_unref)(map.as_ptr()) };
            return None;
        };
        Some(Self { xkb, map, state })
    }

    /// By the text of a map, as a compositor gives it.
    pub fn of_text(text: &[u8]) -> Option<Self> {
        // There is no other form of such a text.
        let form = library::TEXT;
        Self::by(|xkb, context| {
            // SAFETY: the context is there, and the text has so many bytes.
            unsafe { (xkb.xkb_keymap_new_from_buffer)(context, text.as_ptr().cast(), text.len(), form, 0) }
        })
    }

    /// By the map that a server of X11 has for its first keyboard.
    ///
    /// # Safety
    ///
    /// The connection is one of XCB's that is there.
    pub unsafe fn of_server(connection: *mut c_void) -> Option<Self> {
        let server = OfServer::load()?;
        let none = null_mut();
        // The least version of the server's extension for keyboards that the library takes, which it asks the server for.
        // SAFETY: the connection is there, as the caller says, and nobody asks what the server's own version is.
        let is_there =
            unsafe { (server.xkb_x11_setup_xkb_extension)(connection, 1, 0, 0, none, none, null_mut(), null_mut()) };
        // SAFETY: as above.
        let device = unsafe { (server.xkb_x11_get_core_keyboard_device_id)(connection) };
        if is_there == 0 || device < 0 {
            return None;
        }
        Self::by(|_, context| {
            // SAFETY: the context and the connection are there, and the device is the server's.
            unsafe { (server.xkb_x11_keymap_new_from_device)(context, connection, device, 0) }
        })
    }

    /// Takes over which of the keys that change others are held, latched and locked, by their bits, and which group of
    /// the map's each of the three asks for.
    pub fn hold(&mut self, [pressed, latched, locked]: [u32; 3], groups: [u32; 3]) {
        let state = self.state.as_ptr();
        // SAFETY: the state is there.
        unsafe { (self.xkb.xkb_state_update_mask)(state, pressed, latched, locked, groups[0], groups[1], groups[2]) };
    }

    /// The symbol of a key by its number, 0 where it has none.
    pub fn symbol(&self, key: u32) -> u32 {
        // SAFETY: the state is there, and knows which numbers have keys.
        unsafe { (self.xkb.xkb_state_key_get_one_sym)(self.state.as_ptr(), key) }
    }

    /// What a key means by its number, with these keys held.
    pub fn press(&self, key: u32, keys: Modifiers) -> Option<Event> {
        // SAFETY: as above.
        let sign = unsafe { (self.xkb.xkb_state_key_get_utf32)(self.state.as_ptr(), key) };
        meaning(self.symbol(key), sign, keys)
    }

    /// What a key of a symbol means that no keyboard has given, with these keys held.
    pub fn means(&self, symbol: u32, keys: Modifiers) -> Option<Event> {
        // SAFETY: any number is a symbol, or none.
        let sign = unsafe { (self.xkb.xkb_keysym_to_utf32)(symbol) };
        meaning(symbol, sign, keys)
    }

    /// Whether a key goes on while it is held.
    pub fn repeats(&self, key: u32) -> bool {
        // SAFETY: the map is there, and knows which numbers have keys.
        unsafe { (self.xkb.xkb_keymap_key_repeats)(self.map.as_ptr(), key) != 0 }
    }
}

/// What a key means by its symbol, and by the sign that it writes.
fn meaning(symbol: u32, sign: u32, keys: Modifiers) -> Option<Event> {
    let key = match symbol {
        library::RETURN | library::PAD_ENTER => Key::Enter,
        library::ESCAPE => Key::Escape,
        // With Shift held it is another one.
        library::TAB | library::PAD_TAB | library::TAB_BACK => Key::Tab,
        library::BACKSPACE => Key::Backspace,
        library::DELETE | library::PAD_DELETE => Key::Delete,
        library::HOME | library::PAD_HOME => Key::Home,
        library::LEFT | library::PAD_LEFT => Key::Left,
        library::UP | library::PAD_UP => Key::Up,
        library::RIGHT | library::PAD_RIGHT => Key::Right,
        library::DOWN | library::PAD_DOWN => Key::Down,
        library::PAGE_UP | library::PAD_PAGE_UP => Key::PageUp,
        library::PAGE_DOWN | library::PAD_PAGE_DOWN => Key::PageDown,
        library::END | library::PAD_END => Key::End,
        // With Control held a letter writes nothing, and is one all the same: by its symbol, which is its own number.
        0x20..=0x7e if keys.control && !keys.alt => Key::Letter(char::from_u32(symbol)?.to_ascii_lowercase()),
        // With Alt a sign is a menu's.
        _ if keys.control || keys.alt => return None,
        _ => return Event::written(char::from_u32(sign)?),
    };
    Some(Event::Key(key, keys))
}

#[cfg(test)]
mod tests {
    use super::{Keyboard, meaning};
    use crate::{Event, Key, Modifiers};

    const NONE: Modifiers = Modifiers {
        shift: false,
        control: false,
        alt: false,
    };

    /// A map of some keys, by the numbers that they have on every keyboard of a PC: `a` with Shift and in a second
    /// group, the digit 7 of the block of digits, Escape and the left Shift.
    const MAP: &str = r#"xkb_keymap {
        xkb_keycodes { <ESC> = 9; <AC01> = 38; <LFSH> = 50; <KP7> = 79; };
        xkb_types {
            type "TWO" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Shift"; };
            type "PAD" { modifiers = Lock; map[Lock] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Lock"; };
            type "ONE" { modifiers = none; level_name[Level1] = "Any"; };
        };
        xkb_compat { };
        xkb_symbols {
            key <ESC> { type = "ONE", [ Escape ] };
            key <AC01> { type = "TWO", symbols[Group1] = [ a, A ], symbols[Group2] = [ Cyrillic_ef, Cyrillic_EF ] };
            key <LFSH> { type = "ONE", repeat = no, [ Shift_L ] };
            key <KP7> { type = "PAD", [ KP_Home, KP_7 ] };
            modifier_map Shift { <LFSH> };
        };
    };"#;

    #[test]
    fn a_map_says_what_its_keys_write() {
        let mut keyboard = Keyboard::of_text(MAP.as_bytes()).expect("libxkbcommon");
        let shift = Modifiers { shift: true, ..NONE };
        let control = Modifiers { control: true, ..NONE };
        assert_eq!(keyboard.press(38, NONE), Some(Event::Written('a')));
        assert_eq!(keyboard.press(9, shift), Some(Event::Key(Key::Escape, shift)));
        assert_eq!(keyboard.press(79, NONE), Some(Event::Key(Key::Home, NONE)));
        assert_eq!(keyboard.press(50, NONE), None);
        assert_eq!(keyboard.press(200, NONE), None);
        assert_eq!([38, 79, 50].map(|key| keyboard.repeats(key)), [true, true, false]);
        // Shift pressed, latched and locked are one, and so is what a lock makes of the block of digits.
        for held in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
            keyboard.hold(held, [0; 3]);
            assert_eq!(keyboard.press(38, shift), Some(Event::Written('A')));
        }
        keyboard.hold([0, 0, 2], [0; 3]);
        assert_eq!(keyboard.press(79, NONE), Some(Event::Written('7')));
        // Another group, as of another language.
        for groups in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
            keyboard.hold([0; 3], groups);
            assert_eq!(keyboard.press(38, NONE), Some(Event::Written('\u{444}')));
        }
        // With Control held the bits say so, and a letter is a shortcut's.
        keyboard.hold([1 << 2, 0, 0], [0; 3]);
        assert_eq!(keyboard.press(38, control), Some(Event::Key(Key::Letter('a'), control)));
        for text in ["", "xkb_keymap {", "\u{0}"] {
            assert!(Keyboard::of_text(text.as_bytes()).is_none());
        }
    }

    #[test]
    fn keys_mean_the_same_wherever_they_are_twice() {
        for (symbols, key) in [
            (&[0xff0d, 0xff8d][..], Key::Enter),
            (&[0xff1b], Key::Escape),
            (&[0xff09, 0xff89, 0xfe20], Key::Tab),
            (&[0xff08], Key::Backspace),
            (&[0xffff, 0xff9f], Key::Delete),
            (&[0xff50, 0xff95], Key::Home),
            (&[0xff51, 0xff96], Key::Left),
            (&[0xff52, 0xff97], Key::Up),
            (&[0xff53, 0xff98], Key::Right),
            (&[0xff54, 0xff99], Key::Down),
            (&[0xff55, 0xff9a], Key::PageUp),
            (&[0xff56, 0xff9b], Key::PageDown),
            (&[0xff57, 0xff9c], Key::End),
        ] {
            for symbol in symbols {
                // Whatever sign the library has for it, such as the end of a line for Enter.
                assert_eq!(meaning(*symbol, 0xd, NONE), Some(Event::Key(key, NONE)), "{symbol:x}");
            }
        }
        let control = Modifiers { control: true, ..NONE };
        assert_eq!(meaning(0x41, 1, control), Some(Event::Key(Key::Letter('a'), control)));
        // Neither a key that changes others, nor a sign that writes nothing.
        let alt = Modifiers { alt: true, ..NONE };
        let both = Modifiers { alt: true, ..control };
        for (symbol, sign, keys) in [
            (0xffe1, 0, NONE),
            (0x61, 0x7f, NONE),
            (0x100_0444, 0x444, control),
            (0x61, 0x61, alt),
            (0x61, 1, both),
        ] {
            assert_eq!(meaning(symbol, sign, keys), None, "{symbol:x}");
        }
        assert_eq!(meaning(0x100_3042, 0x3042, NONE), Some(Event::Written('\u{3042}')));
    }
}

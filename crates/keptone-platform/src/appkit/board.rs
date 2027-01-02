// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The clipboard of macOS, which AppKit calls a pasteboard (docs/DESIGN.md §8.1) \[APPKIT\], on the main thread. From the
//! moment at which a text is copied the system itself has it.

use super::{api, read};
use keptone_sys::objc::{Held, Object, class, pool};

/// The one that all programs have in common.
fn general() -> Object {
    // SAFETY: the class is there, or it is none.
    unsafe { api::boards::general(class(c"NSPasteboard")) }
}

/// Has it have a text and nothing else.
pub fn copy(text: &str) {
    pool(|| {
        // SAFETY: the class is there, or it is none.
        let made = unsafe { api::class::alloc(class(c"NSString")) };
        // SAFETY: what has just been made, or none, which has so many bytes of a text from here on.
        let made = unsafe { api::text::init(made, text.as_ptr().cast(), text.len(), api::UTF8) };
        // SAFETY: the message gives a holder of it.
        let Some(text) = (unsafe { Held::given(made) }) else {
            return;
        };
        let board = general();
        // SAFETY: the name is there from the start.
        let kind = unsafe { api::TEXT };
        // SAFETY: the clipboard is there, or it is none.
        unsafe { api::board::clear(board) };
        // SAFETY: as above, and the text and its kind are there.
        unsafe { api::board::set_text(board, text.object(), kind) };
    });
}

/// Its text, where it has any.
pub fn paste() -> Option<String> {
    pool(|| {
        // SAFETY: the name is there from the start.
        let kind = unsafe { api::TEXT };
        // SAFETY: the clipboard is there, or it is none, and so is the kind.
        read(unsafe { api::board::text(general(), kind) })
    })
}

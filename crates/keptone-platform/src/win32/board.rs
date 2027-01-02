// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The clipboard of Windows (docs/DESIGN.md §8.1) \[WIN32\], on a window's own thread: who empties it has that window told,
//! which another thread would have to wait for. From the moment at which a text is copied the system itself has it.
//!
//! A text lies there by UTF-16's words with a 0 at its end, and each of its lines ends with two signs, of which the texts
//! here have the second alone.

use super::api;
use std::ffi::c_void;
use std::time::Duration;

/// How often somebody else who has the clipboard open is waited for, and how long each time: everybody has it so for a
/// moment alone.
const TRIES: usize = 20;
const MOMENT: Duration = Duration::from_millis(5);

/// The clipboard, for as long as this thread has it open.
struct Open;

impl Open {
    fn new(window: *mut c_void) -> Option<Self> {
        for _ in 0..TRIES {
            // SAFETY: the window is there.
            if unsafe { api::OpenClipboard(window) } != 0 {
                return Some(Self);
            }
            std::thread::sleep(MOMENT);
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this thread has it open.
        unsafe { api::CloseClipboard() };
    }
}

/// Has the clipboard have a text, where the system has the memory for that and nobody else keeps it open.
pub fn copy(window: *mut c_void, text: &str) -> Option<()> {
    let lines = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let words: Vec<u16> = lines.encode_utf16().chain([0]).collect();
    let _open = Open::new(window)?;
    // SAFETY: this thread has it open.
    unsafe { api::EmptyClipboard() };
    // SAFETY: the system gives as many bytes, or none.
    let memory = unsafe { api::GlobalAlloc(api::MOVABLE, size_of_val(&words[..])) };
    // SAFETY: the memory is this one's, or none, of which there is no place.
    let place = unsafe { api::GlobalLock(memory) }.cast::<u16>();
    if !place.is_null() {
        // SAFETY: it has room for all of them, and is aligned for any number.
        unsafe { place.copy_from_nonoverlapping(words.as_ptr(), words.len()) };
        // SAFETY: the memory is this one's.
        unsafe { api::GlobalUnlock(memory) };
        // SAFETY: this thread has the clipboard open and emptied, and the memory holds what the number says.
        if !unsafe { api::SetClipboardData(api::UNICODE, memory) }.is_null() {
            // From here on it is the system's.
            return Some(());
        }
    }
    // SAFETY: the memory is this one's, or none, with which the system does nothing.
    unsafe { api::GlobalFree(memory) };
    None
}

/// The clipboard's text, where there is any and nobody else keeps it open.
pub fn paste(window: *mut c_void) -> Option<String> {
    let _open = Open::new(window)?;
    // SAFETY: this thread has it open. What it gives is the system's, and there until the clipboard is closed.
    let memory = unsafe { api::GetClipboardData(api::UNICODE) };
    // SAFETY: as above, or none, of which there is no place.
    let place = unsafe { api::GlobalLock(memory) }.cast::<u16>();
    if place.is_null() {
        return None;
    }
    // SAFETY: the memory is there.
    let count = unsafe { api::GlobalSize(memory) } / size_of::<u16>();
    // SAFETY: it has so many words, which nobody changes while it is locked.
    let words = unsafe { std::slice::from_raw_parts(place, count) };
    let words = words.split(|word| *word == 0).next().unwrap_or_default();
    let text = String::from_utf16_lossy(words).replace("\r\n", "\n");
    // SAFETY: as above.
    unsafe { api::GlobalUnlock(memory) };
    Some(text)
}

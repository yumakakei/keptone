// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The input method of Windows (docs/DESIGN.md §8.1) \[WIN32\], on a window's own thread, by the functions of the system's
//! input method manager, by which its newer methods come as well.
//!
//! A window has the method of its user's language while a text of words is written in it, and none for anything else. It
//! takes what the method says itself, so that the system shows no more of that than what there is to choose from.

use super::api;
use crate::{Composition, Part, units};
use std::ffi::c_void;
use std::ptr::null_mut;

/// What a window has to do with the method, until this goes.
struct Context {
    window: *mut c_void,
    raw: *mut c_void,
}

impl Context {
    fn new(window: *mut c_void) -> Option<Self> {
        // SAFETY: the window is there.
        let raw = unsafe { api::ImmGetContext(window) };
        (!raw.is_null()).then_some(Self { window, raw })
    }

    /// Something that the method has of its text, by the number of that: as many bytes as there are.
    fn bytes(&self, which: u32) -> Vec<u8> {
        // SAFETY: the context is there, and with no place for it the system says how many bytes there are.
        let count = unsafe { api::ImmGetCompositionStringW(self.raw, which, null_mut(), 0) };
        // Below 0 where there is nothing.
        let mut bytes = vec![0; usize::try_from(count).unwrap_or(0)];
        let room = u32::try_from(bytes.len()).unwrap_or(0);
        // SAFETY: as above, with room for so many.
        let count = unsafe { api::ImmGetCompositionStringW(self.raw, which, bytes.as_mut_ptr().cast(), room) };
        bytes.truncate(usize::try_from(count).unwrap_or(0));
        bytes
    }

    /// The same as the words of a text in UTF-16.
    fn words(&self, which: u32) -> Vec<u16> {
        let bytes = self.bytes(which);
        bytes
            .as_chunks()
            .0
            .iter()
            .map(|word| u16::from_ne_bytes(*word))
            .collect()
    }

    /// What is being written.
    fn composition(&self) -> Composition {
        let (words, marks) = (self.words(api::WRITTEN_SO_FAR), self.bytes(api::MARKS));
        // SAFETY: the context is there. The place of the cursor is what the function gives.
        let cursor = unsafe { api::ImmGetCompositionStringW(self.raw, api::CURSOR, null_mut(), 0) };
        units::composition(&words, Some(chosen(&marks, usize::try_from(cursor).unwrap_or(0))))
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the window is there, and the context is its own.
        unsafe { api::ImmReleaseContext(self.window, self.raw) };
    }
}

/// For which words the user is choosing others, whether or not the method has found some already, by a mark for each of
/// them; or else before which one the cursor stands.
fn chosen(marks: &[u8], cursor: usize) -> [usize; 2] {
    let is_chosen = |mark: &u8| [api::CHOSEN, api::CHOSEN_AS_IT_IS].contains(mark);
    let first = marks.iter().position(is_chosen);
    let last = marks.iter().rposition(is_chosen);
    first.zip(last).map_or([cursor; 2], |(first, last)| [first, last + 1])
}

/// Has the window have the method, or none.
pub fn give(window: *mut c_void, has: bool) {
    let how = if has { api::AS_BEFORE } else { 0 };
    if !has && let Some(context) = Context::new(window) {
        // What has not been ended is nothing any more.
        // SAFETY: the context is there.
        unsafe { api::ImmNotifyIME(context.raw, api::OF_THE_TEXT, api::DROPS_IT, 0) };
    }
    // SAFETY: the window is there, and this is its thread.
    unsafe { api::ImmAssociateContextEx(window, null_mut(), how) };
}

/// Has the method lay what there is to choose from beside a part of the window.
pub fn lie_beside(window: *mut c_void, place: Part) {
    let Some(context) = Context::new(window) else { return };
    let [left, top, right, bottom] = place.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
    let beside = api::Beside {
        number: 0,
        how: api::NOT_UPON,
        at: api::Place { x: left, y: top },
        edges: api::Edges {
            left,
            top,
            right,
            bottom,
        },
    };
    // SAFETY: the context is there, and so is the place.
    unsafe { api::ImmSetCandidateWindow(context.raw, &raw const beside) };
}

/// What a message of the method's says by what it says has changed: the text that it has ended, and what is being written
/// from now on, where that is something else.
pub fn said(window: *mut c_void, changed: isize) -> (String, Option<Composition>) {
    let Some(context) = Context::new(window) else {
        return (String::new(), None);
    };
    let is_so = |which: u32| changed.cast_unsigned() & usize::try_from(which).unwrap_or(0) != 0;
    let ended = if is_so(api::ENDED) {
        context.words(api::ENDED)
    } else {
        Vec::new()
    };
    let composition = if is_so(api::WRITTEN_SO_FAR) {
        Some(context.composition())
    } else {
        // With a text that is ended nothing of it is left, and with nothing at all the user has dropped it.
        (is_so(api::ENDED) || changed == 0).then(Composition::default)
    };
    (String::from_utf16_lossy(&ended), composition)
}

#[cfg(test)]
mod tests {
    use super::{api, chosen};

    #[test]
    fn what_is_chosen_goes_before_the_cursor() {
        let (own, as_it_is, other) = (api::CHOSEN, api::CHOSEN_AS_IT_IS, 2);
        for (marks, expected) in [
            (&[][..], [2, 2]),
            (&[0; 4], [2, 2]),
            (&[own, other, other, other], [0, 1]),
            (&[other, own, own, other], [1, 3]),
            (&[other, as_it_is, as_it_is, as_it_is], [1, 4]),
        ] {
            assert_eq!(chosen(marks, 2), expected, "{marks:?}");
        }
    }
}

// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The input methods of macOS (docs/DESIGN.md §8.1) \[APPKIT\], on the main thread: a view in which they write is a
//! `NSTextInputClient`, and hears by the messages of that what they have ended and what is being written.
//!
//! While a text of words is written a key goes to the method first. That says what it writes, or that it is there for
//! something else, such as an arrow: then it is the view's as any other key.

use super::{Own, api, locked, own_of, read};
use crate::{Composition, units};
use keptone_sys::objc::{Method, Name, Object, Places, Point, Rect, class, pool};
use std::ptr::null;

/// `NSNotFound`, a place that there is not.
const NOWHERE: usize = isize::MAX.cast_unsigned();

/// What a text says that comes from a method, with or without the looks of its parts.
fn said(text: Object) -> String {
    // SAFETY: the text is there, and so is the class.
    let is_dressed = unsafe { api::object::is_of(text, class(c"NSAttributedString")) };
    let text = if is_dressed {
        // SAFETY: the text is one with looks.
        unsafe { api::dressed::text(text) }
    } else {
        text
    };
    read(text).unwrap_or_default()
}

/// Has the method hear of a key that is pressed, and says whether it has made anything of it.
pub fn hear(own: &Own, view: Object, event: Object) -> bool {
    own.is_left_to_the_view.set(false);
    pool(|| {
        // SAFETY: the class and the event are there.
        let events = unsafe { api::lists::of(class(c"NSArray"), &raw const event, 1) };
        // SAFETY: the view is there, and the list has events of the keyboard alone.
        unsafe { api::view::interpret(view, events) };
    });
    !own.is_left_to_the_view.get()
}

/// Has the method drop what is being written.
pub fn drop_it(own: &Own, view: Object) {
    own.shared.compose(Composition::default());
    // SAFETY: the view is there.
    let method = unsafe { api::view::method(view) };
    // SAFETY: it is there, or it is none.
    unsafe { api::method::drop_it(method) };
}

/// What a view has in which a text of words is being written. In any other one nobody writes by the method, or by what
/// else the system has for that, such as its table of signs.
///
/// # Safety
///
/// The object is a view of this file's, on the main thread.
unsafe fn writer<'a>(view: Object) -> Option<&'a Own> {
    // SAFETY: as the caller says.
    unsafe { own_of(view) }.filter(|own| own.writes.get().is_some())
}

/// The view's text goes on by one that the method has ended, or by what a key writes.
unsafe extern "C" fn writes(view: Object, _: Name, text: Object, _: Places) {
    // SAFETY: the runtime calls it for such a view, on the main thread.
    if let Some(own) = unsafe { writer(view) } {
        own.write(&said(text));
    }
}

/// Another text is being written, with what the user is choosing for.
unsafe extern "C" fn composes(view: Object, _: Name, text: Object, chosen: Places, _: Places) {
    // SAFETY: as above.
    if let Some(own) = unsafe { writer(view) } {
        let words: Vec<u16> = said(text).encode_utf16().collect();
        let Places { from, count } = chosen;
        let at = (from != NOWHERE).then(|| [from, from.saturating_add(count)]);
        own.shared.compose(units::composition(&words, at));
    }
}

/// What is being written is to stay as it is.
unsafe extern "C" fn ends(view: Object, _: Name) {
    // SAFETY: as above.
    if let Some(own) = unsafe { own_of(view) } {
        let Composition { text, .. } = locked(&own.shared.composition).clone();
        own.write(&text);
    }
}

/// How many words in UTF-16 what is being written has.
fn length(view: Object) -> usize {
    // SAFETY: as above.
    let own = unsafe { own_of(view) };
    own.map_or(0, |own| locked(&own.shared.composition).text.encode_utf16().count())
}

unsafe extern "C" fn is_writing(view: Object, _: Name) -> bool {
    length(view) > 0
}

unsafe extern "C" fn written(view: Object, _: Name) -> Places {
    match length(view) {
        0 => NONE,
        count => Places { from: 0, count },
    }
}

const NONE: Places = Places {
    from: NOWHERE,
    count: 0,
};

/// Nothing of the text about it is told.
unsafe extern "C" fn selected(_: Object, _: Name) -> Places {
    NONE
}

unsafe extern "C" fn part(_: Object, _: Name, _: Places, _: *mut Places) -> Object {
    Object::NONE
}

/// The looks that a method may give to parts of its text, of which the editor knows none.
unsafe extern "C" fn looks(_: Object, _: Name) -> Object {
    // SAFETY: the class is there, and the list has nothing.
    unsafe { api::lists::of(class(c"NSArray"), null(), 0) }
}

/// Where on the screen the user writes, beside which the method lays what there is to choose from.
unsafe extern "C" fn place(view: Object, _: Name, _: Places, _: *mut Places) -> Rect {
    // SAFETY: as above.
    let place = unsafe { own_of(view) }.and_then(|own| own.writes.get());
    // SAFETY: the view is there.
    let window = unsafe { api::view::window(view) };
    // SAFETY: as above. Its window's places are those of none.
    let place = unsafe { api::view::to_another(view, place.unwrap_or_default(), Object::NONE) };
    // SAFETY: the window is there, or it is none.
    unsafe { api::window::to_screen(window, place) }
}

/// Before which sign a place of the screen lies, which is not told.
unsafe extern "C" fn sign_at(_: Object, _: Name, _: Point) -> usize {
    NOWHERE
}

/// A key is there for something else than to write.
unsafe extern "C" fn leaves(view: Object, _: Name, _: Name) {
    // SAFETY: as above.
    if let Some(own) = unsafe { own_of(view) } {
        own.is_left_to_the_view.set(true);
    }
}

/// The messages by which a view hears of the method.
pub fn messages() -> [Method; 11] {
    type Alone<R> = unsafe extern "C" fn(Object, Name) -> R;
    type With<A, R> = unsafe extern "C" fn(Object, Name, A) -> R;
    type About<R> = unsafe extern "C" fn(Object, Name, Places, *mut Places) -> R;
    [
        Method::of::<unsafe extern "C" fn(Object, Name, Object, Places)>(c"insertText:replacementRange:", writes),
        Method::of::<unsafe extern "C" fn(Object, Name, Object, Places, Places)>(
            c"setMarkedText:selectedRange:replacementRange:",
            composes,
        ),
        Method::of::<Alone<()>>(c"unmarkText", ends),
        Method::of::<Alone<bool>>(c"hasMarkedText", is_writing),
        Method::of::<Alone<Places>>(c"markedRange", written),
        Method::of::<Alone<Places>>(c"selectedRange", selected),
        Method::of::<About<Object>>(c"attributedSubstringForProposedRange:actualRange:", part),
        Method::of::<Alone<Object>>(c"validAttributesForMarkedText", looks),
        Method::of::<About<Rect>>(c"firstRectForCharacterRange:actualRange:", place),
        Method::of::<With<Point, usize>>(c"characterIndexForPoint:", sign_at),
        Method::of::<With<Name, ()>>(c"doCommandBySelector:", leaves),
    ]
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The objects that an Audio Unit and its host give each other ([`keptone_sys::foundation`]), held
//! as Rust holds things: a reference that goes when what has it goes, and that is given to a host by
//! giving it away.
//!
//! On macOS the objects are CoreFoundation's. Elsewhere, where the crate is tested and no host is,
//! they are Rust's own behind the same pointers (`foundation/plain.rs`).

use core::ptr::NonNull;
use std::ffi::CStr;

use keptone_sys::foundation::{CfArray, CfData, CfDictionary, CfNumber, CfString, CfType};

#[cfg(not(target_os = "macos"))]
mod plain;

#[cfg(target_os = "macos")]
use keptone_sys::foundation as system;
#[cfg(not(target_os = "macos"))]
use plain as system;

#[cfg(not(target_os = "macos"))]
pub use plain::turn;
pub use system::Timer;

/// A type of object.
pub trait Object {}

impl Object for CfString {}
impl Object for CfNumber {}
impl Object for CfData {}
impl Object for CfArray {}
impl Object for CfDictionary {}

/// A reference to an object, which is let go of with this.
#[derive(Debug)]
pub struct Held<T: Object>(NonNull<T>);

impl<T: Object> Drop for Held<T> {
    fn drop(&mut self) {
        // SAFETY: the reference that this has, and has no longer.
        unsafe { system::release(self.0.as_ptr().cast_const().cast()) };
    }
}

impl<T: Object> Held<T> {
    /// The reference of a pointer that comes with one, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to an object that the caller holds and gives this in its place.
    #[must_use]
    pub unsafe fn of(raw: *const T) -> Option<Self> {
        NonNull::new(raw.cast_mut()).map(Self)
    }

    /// The object, which this goes on holding.
    #[must_use]
    pub fn raw(&self) -> *const T {
        self.0.as_ptr().cast_const()
    }

    /// Gives the reference to someone who is to let go of it, such as a host.
    #[must_use]
    pub fn give(self) -> *const T {
        let raw = self.raw();
        core::mem::forget(self);
        raw
    }
}

/// A text, none where there is no memory for it.
#[must_use]
pub fn text(text: &str) -> Option<Held<CfString>> {
    // SAFETY: a new object, or null.
    unsafe { Held::of(system::text(text)) }
}

/// What a text of a host's says, none for what is none.
///
/// # Safety
///
/// The pointer is null, or one to an object that someone holds for as long as the call takes.
#[must_use]
pub unsafe fn read(text: *const CfString) -> Option<String> {
    // SAFETY: the caller's.
    unsafe { system::read_text(text) }
}

/// An array of texts, none where there is no memory for it.
#[must_use]
pub fn texts<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<Held<CfArray>> {
    let held: Vec<Held<CfString>> = texts.into_iter().map(text).collect::<Option<_>>()?;
    let items: Vec<*const CfType> = held.iter().map(|text| text.raw().cast()).collect();
    // SAFETY: the texts, which are held until it holds them itself.
    let array = unsafe { system::array(&items) };
    // SAFETY: a new object, or null.
    unsafe { Held::of(array) }
}

/// What the texts of an array say, none for what is no array of texts.
///
/// # Safety
///
/// As [`read`].
#[must_use]
pub unsafe fn read_texts(array: *const CfArray) -> Option<Vec<String>> {
    // SAFETY: the caller's.
    let items = unsafe { system::items(array) }?;
    // SAFETY: the objects of the array, which holds them.
    let say = |item: *const CfType| unsafe { system::read_text(item.cast()) };
    items.into_iter().map(say).collect()
}

/// What a dictionary has under a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry<'a> {
    /// A number.
    Number(i32),
    /// A text.
    Text(&'a str),
    /// Bytes.
    Data(&'a [u8]),
}

/// An object of any kind that a dictionary is to have.
#[derive(Debug)]
enum Made {
    Number(Held<CfNumber>),
    Text(Held<CfString>),
    Data(Held<CfData>),
}

impl Made {
    /// The object of an entry.
    fn of(entry: Entry<'_>) -> Option<Self> {
        match entry {
            // SAFETY: a new object, or null.
            Entry::Number(value) => unsafe { Held::of(system::number(value)) }.map(Self::Number),
            Entry::Text(says) => text(says).map(Self::Text),
            // SAFETY: as above.
            Entry::Data(bytes) => unsafe { Held::of(system::data(bytes)) }.map(Self::Data),
        }
    }

    fn raw(&self) -> *const CfType {
        match self {
            Self::Number(object) => object.raw().cast(),
            Self::Text(object) => object.raw().cast(),
            Self::Data(object) => object.raw().cast(),
        }
    }
}

/// A dictionary, none where there is no memory for it.
#[must_use]
pub fn dictionary(entries: &[(&CStr, Entry<'_>)]) -> Option<Held<CfDictionary>> {
    let made: Vec<(Held<CfString>, Made)> = entries
        .iter()
        .map(|&(key, entry)| Some((text(key.to_str().ok()?)?, Made::of(entry)?)))
        .collect::<Option<_>>()?;
    let raw: Vec<(*const CfString, *const CfType)> = made.iter().map(|(key, value)| (key.raw(), value.raw())).collect();
    // SAFETY: the keys and the objects, which are held until it holds them itself.
    let dictionary = unsafe { system::dictionary(&raw) };
    // SAFETY: a new object, or null.
    unsafe { Held::of(dictionary) }
}

/// A dictionary of a host's, for as long as someone holds it.
#[derive(Debug, Clone, Copy)]
pub struct Dictionary(*const CfDictionary);

impl Dictionary {
    /// That of a pointer, whatever it points at: what is no dictionary has nothing.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to an object that someone holds for as long as this is used.
    #[must_use]
    pub const unsafe fn of(raw: *const CfDictionary) -> Self {
        Self(raw)
    }

    /// The object under a key, which the dictionary holds, or null.
    fn entry(self, key: &CStr) -> *const CfType {
        let Some(key) = key.to_str().ok().and_then(text) else {
            return core::ptr::null();
        };
        // SAFETY: the caller's of `of`, and a key that is held here.
        unsafe { system::entry(self.0, key.raw()) }
    }

    /// The number under a key, none where there is none.
    #[must_use]
    pub fn number(self, key: &CStr) -> Option<i32> {
        // SAFETY: an object that the dictionary holds, or null.
        unsafe { system::read_number(self.entry(key).cast()) }
    }

    /// The text under a key, none where there is none.
    #[must_use]
    pub fn text(self, key: &CStr) -> Option<String> {
        // SAFETY: as above.
        unsafe { system::read_text(self.entry(key).cast()) }
    }

    /// The bytes under a key, none where there are none.
    #[must_use]
    pub fn data(self, key: &CStr) -> Option<Vec<u8>> {
        // SAFETY: as above.
        unsafe { system::read_data(self.entry(key).cast()) }
    }
}

// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whether the user would have the programs' windows dark or light, by the registry, which says so again whenever that changes
//! \[WIN32-THEMES\].

use super::api;
use keptone_sys::wait::signalled;
use std::ffi::c_void;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut, without_provenance_mut};
use std::time::Duration;

/// Where the system has it.
const PLACE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const NAME: &str = "AppsUseLightTheme";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A key of the registry's, and what is signalled once a value of it has changed.
#[derive(Debug)]
struct Watch {
    key: *mut c_void,
    changed: OwnedHandle,
}

impl Watch {
    fn new(place: &str) -> Option<Self> {
        let mut key = null_mut();
        let place = wide(place);
        let (of, rights) = (
            without_provenance_mut(api::OWN_KEYS),
            api::READ_VALUES | api::HEAR_CHANGES,
        );
        // SAFETY: the name is there, and ends with a 0; so is the place for the key.
        if unsafe { api::RegOpenKeyExW(of, place.as_ptr(), 0, rights, &raw mut key) } != 0 {
            return None;
        }
        // It stays signalled until it is asked for the next change, and is so at first.
        // SAFETY: nothing is asked of its security, and it has no name.
        let changed = unsafe { api::CreateEventW(null(), 1, 1, null()) };
        if changed.is_null() {
            // SAFETY: the key has been opened, and nobody else has it.
            unsafe { api::RegCloseKey(key) };
            return None;
        }
        // SAFETY: the system has made it just now, and nobody else has it.
        let changed = unsafe { OwnedHandle::from_raw_handle(changed) };
        Some(Self { key, changed })
    }

    /// Whether the value may have changed since the last call, or has never been read: whatever changes from here on is
    /// another change.
    fn has_changed(&self) -> bool {
        if signalled(&[self.changed.as_handle()], Some(Duration::ZERO)).is_none() {
            return false;
        }
        let changed = self.changed.as_raw_handle();
        // SAFETY: the event is there.
        unsafe { api::ResetEvent(changed) };
        // SAFETY: the key and the event are there, and stay as long as this does.
        unsafe { api::RegNotifyChangeKeyValue(self.key, 0, api::OF_VALUES, changed, 1) };
        true
    }

    /// The value, where there is one.
    fn value(&self) -> Option<u32> {
        let (mut kind, mut value, mut size) = (0, 0u32, 4);
        let name = wide(NAME);
        let bytes = (&raw mut value).cast();
        // SAFETY: the key is there, the name ends with a 0, and there are places for the kind, for so many bytes and for
        // their count.
        let failed =
            unsafe { api::RegQueryValueExW(self.key, name.as_ptr(), null_mut(), &raw mut kind, bytes, &raw mut size) };
        (failed == 0 && kind == api::A_NUMBER && size == 4).then_some(value)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: the key has been opened, and nobody else has it. What waits for a change of it ends with that.
        unsafe { api::RegCloseKey(self.key) };
    }
}

/// Whether the user would have everything dark or light, for as long as somebody asks: by one thread.
#[derive(Debug)]
pub struct Shade {
    watch: Option<Watch>,
    is_dark: Option<bool>,
}

// SAFETY: a key of the registry's belongs to no thread; the word of a change does, to the one that has asked for it, and is
// said as that ends, which has it asked for again.
unsafe impl Send for Shade {}

impl Shade {
    /// By what the system says.
    #[must_use]
    pub fn new() -> Self {
        Self::at(PLACE)
    }

    /// By a key of the user's in the registry that has such a value.
    #[must_use]
    pub fn at(place: &str) -> Self {
        Self {
            watch: Watch::new(place),
            is_dark: None,
        }
    }

    /// Whether everything is to be dark, as the system has said last: none where it says neither.
    pub fn is_dark(&mut self) -> Option<bool> {
        if let Some(watch) = self.watch.as_ref().filter(|watch| watch.has_changed()) {
            self.is_dark = watch.value().map(|is_light| is_light == 0);
        }
        self.is_dark
    }

    /// What is signalled once that may have changed, for whoever waits.
    pub(super) fn object(&self) -> Option<BorrowedHandle<'_>> {
        self.watch.as_ref().map(|watch| watch.changed.as_handle())
    }
}

impl Default for Shade {
    fn default() -> Self {
        Self::new()
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whose windows an editor has, and the window of its host's to which it belongs, by the
//! same names on every system.

use crate::native;
use std::ffi::c_void;
use std::num::NonZeroUsize;

/// A windowing system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    /// Windows' own.
    Win32,
    /// macOS' AppKit.
    AppKit,
    /// X11.
    X11,
    /// Wayland.
    Wayland,
    /// Wayland, by a connection that the host opens and whose compositor it is: a window is a part of one of its
    /// surfaces, and none floats.
    WaylandHost,
}

impl System {
    /// Whether an editor may have a window of a kind here: a floating one, or one within
    /// its host's, as a desktop's compositor on Wayland has none.
    #[must_use]
    pub fn has(self, is_floating: bool) -> bool {
        native::has(self, is_floating)
    }

    /// The one that this process has rather than others, by what the system tells it.
    #[must_use]
    pub fn given(is_floating: bool) -> Option<Self> {
        native::given(is_floating)
    }

    /// The pixels of the display for each of the editor's own, as its desktop has it before
    /// there is a window; none where it has one for each window alone.
    #[must_use]
    pub fn scale(self) -> Option<f64> {
        native::scale(self)
    }
}

/// A window of the host's, by what its system knows it by: a number, or an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Other(NonZeroUsize);

impl Other {
    /// One that comes in the place of a pointer, as the plugins' formats have it.
    ///
    /// # Safety
    ///
    /// Where the system knows its windows by pointers, as macOS does, it is null, or one to a view that is there for
    /// as long as anything is opened by this.
    #[expect(unsafe_code, reason = "a system follows it")]
    #[must_use]
    pub unsafe fn new(place: *mut c_void) -> Option<Self> {
        NonZeroUsize::new(place.expose_provenance()).map(Self)
    }

    /// Its number or its address.
    #[must_use]
    pub const fn get(self) -> NonZeroUsize {
        self.0
    }

    /// The pixels of the display for each of the editor's own where the window lies, if
    /// the system has another scale for each display.
    #[must_use]
    pub fn scale(self) -> Option<f64> {
        native::scale_at(self)
    }
}

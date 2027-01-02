// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The editor's window on each windowing system (docs/DESIGN.md §8.1).
//!
//! A [`Window`] is a child of the host's window or one of its own. The thread that
//! draws has it to itself (§8.4): it hears from it what the user does and when the
//! display takes the next frame, as [`Event`]s, and gives a renderer the [`Place`] to
//! draw on, or the window pixels to show. The systems' functions are declared by hand,
//! and the unsafe code of their calls stays in this crate.
//!
//! There is a file for each system: `win32`, `appkit`, `x11` and `wayland`.
#![deny(unsafe_code)]

#[cfg(target_os = "macos")]
#[expect(unsafe_code, reason = "AppKit's messages take pointers")]
mod appkit;
#[cfg(target_os = "linux")]
pub mod bus;
mod event;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod spare;
mod system;
#[cfg(any(test, windows, target_os = "macos"))]
mod units;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
#[expect(unsafe_code, reason = "the system's functions take pointers")]
mod win32;
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "XCB's functions take pointers")]
mod x11;
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "libxkbcommon's functions take pointers")]
mod xkb;

#[cfg(target_os = "macos")]
use appkit as native;
pub use event::{Bar, Button, Composition, Event, Key, Modifiers, Part, Point, Pointer, Takes};
#[cfg(target_os = "linux")]
use linux as native;
#[cfg(target_os = "linux")]
pub use linux::{Lines, Raw, scale_on_x11};
pub use native::{Attendant, Opening, Owner, Place, Shade, Window, languages, wait};
#[cfg(target_os = "linux")]
pub use spare::{Spare, Stroke};
pub use system::{Other, System};
#[cfg(windows)]
use win32 as native;

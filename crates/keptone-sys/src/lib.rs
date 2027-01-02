// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The operating systems' functions Keptone calls, declared by hand: time,
//! hints for threads and loading a library as the program runs
//! (docs/DESIGN.md §4). No crate brings them: there is no `libc`, `windows-sys`
//! or `objc2`. Each call is one unsafe block whose comment says what makes it
//! sound, and the functions here are safe to call.
//!
//! The crate gains each function with the first milestone that needs it. So far:
//! [`memory`], the memory that is there to be taken; for the editor [`wait`], for several
//! things at once, and on Linux `library`, a library of the system's that it may have, and
//! `shared`, memory that another process sees; for an Audio Unit [`foundation`],
//! CoreFoundation's objects; and on macOS `audio_toolbox`, what it calls of `AudioToolbox`,
//! `run_loop`, a thread's run loop, and `objc`, Objective-C's runtime, the functions of the
//! first and of the last of which take pointers and say what these have to be. [`declared`]
//! lets tests hold what the crates declare against the systems' headers.

#[cfg(target_os = "macos")]
pub mod audio_toolbox;
pub mod declared;
pub mod foundation;
#[cfg(target_os = "linux")]
pub mod library;
pub mod memory;
#[cfg(target_os = "macos")]
pub mod objc;
#[cfg(target_os = "macos")]
pub mod run_loop;
#[cfg(target_os = "linux")]
pub mod shared;
pub mod wait;

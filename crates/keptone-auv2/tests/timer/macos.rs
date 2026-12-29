// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The main thread's loop as macOS has it (`CFRunLoop.h` of its SDK), turned by a test.

use keptone_sys::foundation::CfString;

// SAFETY: the declarations of the header.
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    #[link_name = "kCFRunLoopDefaultMode"]
    static DEFAULT_MODE: *const CfString;
    #[link_name = "CFRunLoopRunInMode"]
    fn run(mode: *const CfString, seconds: f64, until_one: u8) -> i32;
}

/// Turns it for long enough that the time of each of its timers comes, more than once.
pub(crate) fn turn() {
    // SAFETY: the name of the mode, which is there from the start.
    let mode = unsafe { DEFAULT_MODE };
    // SAFETY: the main thread's loop is the calling thread's.
    let _ = unsafe { run(mode, 0.25, 0) };
}

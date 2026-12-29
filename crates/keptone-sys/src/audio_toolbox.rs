// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The part of `AudioToolbox` that an Audio Unit calls, which macOS alone has
//! (`AudioUnitUtilities.h` of its SDK).

use core::ffi::c_void;
use core::ptr;

// SAFETY: the declaration of the header.
#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    #[link_name = "AUEventListenerNotify"]
    fn notify(listener: *mut c_void, object: *mut c_void, event: *const c_void) -> i32;
}

/// Tells whoever listens to an Audio Unit of something that has happened to it, on whatever thread:
/// it neither waits nor allocates.
///
/// # Safety
///
/// The pointer is one to an `AudioUnitEvent` of an instance that is open.
pub unsafe fn tell_listeners(event: *const c_void) {
    // SAFETY: the caller's. There is no listener here to be left out, for which it has the first two.
    let _ = unsafe { notify(ptr::null_mut(), ptr::null_mut(), event) };
}

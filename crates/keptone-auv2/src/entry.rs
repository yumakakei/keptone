// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The component: its codes, which never change, and the function by which the system has an instance
//! made (docs/DESIGN.md §7.2, §7.6).

use core::ptr;

use crate::abi::{self, AudioComponentDescription, AudioComponentPlugInInterface, code};
use crate::instance::Instance;

/// The component's type, an instrument's.
pub const KIND: u32 = abi::MUSIC_DEVICE;

/// Which it is of its maker's instruments.
pub const SUBTYPE: u32 = code(*b"Kptn");

/// Its maker.
pub const MANUFACTURER: u32 = code(*b"YmKk");

/// Makes an instance for the system to open, by the name that the bundle's list of components has; null
/// for another component than Keptone's, and where there is no memory for it.
///
/// # Safety
///
/// The pointer is null, or one to a description that lies there until this returns.
#[must_use]
#[unsafe(export_name = "KeptoneFactory")]
pub unsafe extern "C" fn factory(description: *const AudioComponentDescription) -> *mut AudioComponentPlugInInterface {
    // SAFETY: the caller's.
    let asked = unsafe { description.as_ref() };
    let own = |asked: &AudioComponentDescription| {
        (asked.kind, asked.subtype, asked.manufacturer) == (KIND, SUBTYPE, MANUFACTURER)
    };
    if asked.is_some_and(own) {
        Instance::make()
    } else {
        ptr::null_mut()
    }
}

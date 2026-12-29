// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What stands in the place of the system's own where there is none.

use core::ffi::c_void;

/// Nobody listens there.
///
/// # Safety
///
/// None: the pointer is not followed. On macOS it has to be one to an `AudioUnitEvent`.
pub(super) const unsafe fn tell_listeners(_: *const c_void) {}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host calls on macOS as it loads the bundle and before it lets it go, which it requires
//! the bundle to have.

use core::ffi::c_void;

/// There is nothing to prepare, however often a host calls this.
#[unsafe(export_name = "bundleEntry")]
extern "C" fn enter(_: *mut c_void) -> bool {
    true
}

/// Nor to take down.
#[unsafe(export_name = "bundleExit")]
extern "C" fn exit() -> bool {
    true
}

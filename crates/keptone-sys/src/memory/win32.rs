// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Windows: `GlobalMemoryStatusEx` of kernel32.

/// `MEMORYSTATUSEX`.
#[repr(C)]
#[derive(Debug, Default)]
struct Status {
    /// The structure's own size, which says which one it is.
    length: u32,
    load: u32,
    total_physical: u64,
    /// The memory that is there for whoever asks.
    available_physical: u64,
    total_page_file: u64,
    /// What the calling process can still have committed to it.
    available_page_file: u64,
    total_virtual: u64,
    available_virtual: u64,
    available_extended_virtual: u64,
}

// SAFETY: the declaration of sysinfoapi.h.
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GlobalMemoryStatusEx"]
    fn global_memory_status_ex(status: *mut Status) -> i32;
}

/// The physical memory that is there, or what the process can still have, where that is less.
pub(super) fn available() -> Option<u64> {
    let mut status = Status {
        length: u32::try_from(size_of::<Status>()).ok()?,
        ..Status::default()
    };
    // SAFETY: a structure that says its own size.
    let done = unsafe { global_memory_status_ex(&raw mut status) } != 0;
    done.then(|| Ord::min(status.available_physical, status.available_page_file))
}

/// The structure has the size that the system knows it by.
const _: () = assert!(size_of::<Status>() == 64);

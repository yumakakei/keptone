// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! macOS, whose kernel counts the pages that are free and those that no one has used for a
//! while: `host_statistics64` with `HOST_VM_INFO64` (XNU's `mach/host_info.h`,
//! `mach/vm_statistics.h` and `mach/mach_host.defs`).

use std::sync::OnceLock;

/// `mach_port_t`, the name of a port in the task.
type Port = u32;
/// `kern_return_t`, 0 for success.
type Return = i32;

/// The kind of statistics that [`Statistics`] is.
const HOST_VM_INFO64: i32 = 4;

/// `vm_statistics64`, as far as its first revision has it: counts of pages, and of events since
/// the system's start.
#[repr(C, align(8))]
#[derive(Debug, Default)]
struct Statistics {
    /// The pages that are free, those read ahead among them.
    free: u32,
    active: u32,
    /// Those that no one has used for a while, which the system takes back first.
    inactive: u32,
    wired: u32,
    /// From `zero_fill_count` to `purges`.
    events: [u64; 9],
    purgeable: u32,
    speculative: u32,
}

/// How many `integer_t` it is, by which the kernel knows how much of its own it is asked for:
/// `HOST_VM_INFO64_REV0_COUNT`, the offset of the first field that a later revision added over
/// the four bytes of each.
const COUNT: u32 = 24;

// SAFETY: the declarations of XNU's headers, of functions of the system's library.
unsafe extern "C" {
    fn mach_host_self() -> Port;
    fn host_statistics64(host: Port, kind: i32, statistics: *mut Statistics, count: *mut u32) -> Return;
    fn host_page_size(host: Port, size: *mut usize) -> Return;
}

/// The free pages and those that are not in use.
pub(super) fn available() -> Option<u64> {
    /// The port of the machine, asked for once, since each time counts one more user of it.
    static HOST: OnceLock<Port> = OnceLock::new();
    // SAFETY: a function without arguments, which gives a port of the task's.
    let host = *HOST.get_or_init(|| unsafe { mach_host_self() });
    let (mut statistics, mut count) = (Statistics::default(), COUNT);
    // SAFETY: room for as many numbers as the count says.
    let failed = unsafe { host_statistics64(host, HOST_VM_INFO64, &raw mut statistics, &raw mut count) };
    if failed != 0 {
        return None;
    }
    let mut size = 0_usize;
    // SAFETY: room for one number.
    if unsafe { host_page_size(host, &raw mut size) } != 0 {
        return None;
    }
    let pages = u64::from(statistics.free) + u64::from(statistics.inactive);
    pages.checked_mul(u64::try_from(size).ok()?)
}

/// The structure has the bytes that the count says.
const _: () = assert!(size_of::<Statistics>() == 4 * 24 && align_of::<Statistics>() == 8);

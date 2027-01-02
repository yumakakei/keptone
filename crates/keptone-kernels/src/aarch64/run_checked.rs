// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Running a kernel in the unit tests, with a look at the registers that it has to give back: the compiler keeps numbers in
//! them or does not, so that no result need tell of one that a kernel has changed.

use core::arch::asm;

use super::Kernel;

/// Runs a kernel with a known number in each register that its calling convention keeps, and panics where one is not there
/// after it.
///
/// # Safety
///
/// The processor has to have the kernel's level, and the pointer what the kernel takes.
pub unsafe fn run<G>(kernel: Kernel<G>, given: *const G) {
    let changed: u64;
    // SAFETY: the caller answers for the kernel and what it takes. The registers that Rust does not let go go to the stack and
    // come back from it.
    unsafe {
        asm!(
            "sub sp, sp, #160",
            "stp x19, x20, [sp, #0]",
            "stp x21, x22, [sp, #16]",
            "stp x23, x24, [sp, #32]",
            "stp x25, x26, [sp, #48]",
            "stp x27, x28, [sp, #64]",
            "stp x29, x30, [sp, #80]",
            "stp d8, d9, [sp, #96]",
            "stp d10, d11, [sp, #112]",
            "stp d12, d13, [sp, #128]",
            "stp d14, d15, [sp, #144]",
            "mov x19, #19",
            "mov x20, #20",
            "mov x21, #21",
            "mov x22, #22",
            "mov x23, #23",
            "mov x24, #24",
            "mov x25, #25",
            "mov x26, #26",
            "mov x27, #27",
            "mov x28, #28",
            "mov x29, #29",
            "fmov d8, x19",
            "fmov d9, x20",
            "fmov d10, x21",
            "fmov d11, x22",
            "fmov d12, x23",
            "fmov d13, x24",
            "fmov d14, x25",
            "fmov d15, x26",
            "blr x10",
            // Every one less its number is 0, and so are all of them together by `orr`.
            "sub x19, x19, #19",
            "sub x20, x20, #20",
            "sub x21, x21, #21",
            "sub x22, x22, #22",
            "sub x23, x23, #23",
            "sub x24, x24, #24",
            "sub x25, x25, #25",
            "sub x26, x26, #26",
            "sub x27, x27, #27",
            "sub x28, x28, #28",
            "sub x29, x29, #29",
            "orr x19, x19, x20",
            "orr x21, x21, x22",
            "orr x23, x23, x24",
            "orr x25, x25, x26",
            "orr x27, x27, x28",
            "orr x19, x19, x21",
            "orr x23, x23, x25",
            "orr x27, x27, x29",
            "orr x19, x19, x23",
            "orr x19, x19, x27",
            "fmov x20, d8",
            "fmov x21, d9",
            "fmov x22, d10",
            "fmov x23, d11",
            "fmov x24, d12",
            "fmov x25, d13",
            "fmov x26, d14",
            "fmov x27, d15",
            "sub x20, x20, #19",
            "sub x21, x21, #20",
            "sub x22, x22, #21",
            "sub x23, x23, #22",
            "sub x24, x24, #23",
            "sub x25, x25, #24",
            "sub x26, x26, #25",
            "sub x27, x27, #26",
            "orr x20, x20, x21",
            "orr x22, x22, x23",
            "orr x24, x24, x25",
            "orr x26, x26, x27",
            "orr x20, x20, x22",
            "orr x24, x24, x26",
            "orr x20, x20, x24",
            "orr x9, x19, x20",
            "ldp x19, x20, [sp, #0]",
            "ldp x21, x22, [sp, #16]",
            "ldp x23, x24, [sp, #32]",
            "ldp x25, x26, [sp, #48]",
            "ldp x27, x28, [sp, #64]",
            "ldp x29, x30, [sp, #80]",
            "ldp d8, d9, [sp, #96]",
            "ldp d10, d11, [sp, #112]",
            "ldp d12, d13, [sp, #128]",
            "ldp d14, d15, [sp, #144]",
            "add sp, sp, #160",
            // Not one of those that hold the known numbers.
            in("x10") kernel,
            in("x0") given,
            lateout("x9") changed,
            clobber_abi("C"),
        );
    }
    assert_eq!(changed, 0, "a kernel gives its caller's registers back");
}

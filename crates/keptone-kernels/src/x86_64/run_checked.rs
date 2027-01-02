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
    // come back from it, and the others are said to change.
    unsafe {
        asm!(
            "push rbx",
            "push rbp",
            "mov ebx, 0x1b",
            "mov ebp, 0x2b",
            "mov r12d, 0x12",
            "mov r13d, 0x13",
            "mov r14d, 0x14",
            "mov r15d, 0x15",
            "call {kernel}",
            "xor rbx, 0x1b",
            "xor rbp, 0x2b",
            "xor r12, 0x12",
            "xor r13, 0x13",
            "xor r14, 0x14",
            "xor r15, 0x15",
            "mov rcx, rbx",
            "or rcx, rbp",
            "or rcx, r12",
            "or rcx, r13",
            "or rcx, r14",
            "or rcx, r15",
            "pop rbp",
            "pop rbx",
            kernel = in(reg) kernel,
            in("rdi") given,
            lateout("rcx") changed,
            out("r12") _,
            out("r13") _,
            out("r14") _,
            out("r15") _,
            clobber_abi("sysv64"),
        );
    }
    assert_eq!(changed, 0, "a kernel gives its caller's registers back");
}

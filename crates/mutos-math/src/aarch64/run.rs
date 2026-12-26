// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Running a kernel.

use super::{Both, Kernel, Numbers, Scratch};

/// Runs a kernel.
///
/// # Safety
///
/// The processor has to have the kernel's level, and the pointers what the kernel takes.
#[inline]
pub unsafe fn run(
    kernel: Kernel,
    values: *mut f64,
    bytes: usize,
    numbers: *const Numbers,
    scratch: *mut Scratch,
) -> usize {
    // SAFETY: the caller answers for all of it.
    unsafe { kernel(values, bytes, numbers, scratch) }
}

/// Runs the kernel of the sine and the cosine, which go to the two places.
///
/// # Safety
///
/// As of [`run`].
#[inline]
pub unsafe fn run_both(
    kernel: Both,
    turns: *const f64,
    bytes: usize,
    numbers: *const Numbers,
    scratch: *mut Scratch,
    [sines, cosines]: [*mut f64; 2],
) -> usize {
    // SAFETY: the caller answers for all of it.
    unsafe { kernel(turns, bytes, numbers, scratch, sines, cosines) }
}

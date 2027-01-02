// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Running a kernel.

use super::Kernel;

/// Runs a kernel.
///
/// # Safety
///
/// The processor has to have the kernel's level, and the pointer what the kernel takes.
#[inline]
pub unsafe fn run<G>(kernel: Kernel<G>, given: *const G) {
    // SAFETY: the caller answers for all of it.
    unsafe { kernel(given) }
}

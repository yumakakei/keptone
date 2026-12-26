// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels for x86-64: functions of `extern "sysv64"`, the same on every system.

#[macro_use]
mod steps;
#[macro_use]
mod functions;
#[cfg(not(test))]
mod run;
#[cfg(test)]
#[path = "run_checked.rs"]
mod run;

use super::{Kernels, Scratch};
use crate::level::Set;
use crate::numbers::Numbers;
pub use run::{run, run_both};

/// A kernel: it takes so many bytes of values, whole vectors, and gives back how many are left, of a batch in which it found a
/// number that it does not take and of those after it.
pub type Kernel =
    unsafe extern "sysv64" fn(values: *mut f64, bytes: usize, numbers: *const Numbers, scratch: *mut Scratch) -> usize;

/// The kernel of the sine and the cosine at once: it takes every number.
pub type Both = unsafe extern "sysv64" fn(
    turns: *const f64,
    bytes: usize,
    numbers: *const Numbers,
    scratch: *mut Scratch,
    sines: *mut f64,
    cosines: *mut f64,
) -> usize;

/// A kernel by the macro of its function.
macro_rules! kernel {
    ($function:ident, $($how:ident)+) => {
        #[unsafe(naked)]
        unsafe extern "sysv64" fn $function(
            values: *mut f64,
            bytes: usize,
            numbers: *const Numbers,
            scratch: *mut Scratch,
        ) -> usize {
            core::arch::naked_asm!($function!($($how)+))
        }
    };
}

/// The kernels on vectors of a kind.
macro_rules! kernels {
    ($name:ident, $v:ident, $lanes:literal, $narrower:expr; $($function:ident),+) => {
        const $name: Kernels = {
            $(kernel!($function, $v);)+
            #[unsafe(naked)]
            unsafe extern "sysv64" fn sin_cos_2pi(
                turns: *const f64,
                bytes: usize,
                numbers: *const Numbers,
                scratch: *mut Scratch,
                sines: *mut f64,
                cosines: *mut f64,
            ) -> usize {
                core::arch::naked_asm!(sin_cos_2pi!($v))
            }
            Kernels { lanes: $lanes, batch: 8 * $lanes, narrower: $narrower, $($function,)+ sin_cos_2pi }
        };
    };
}
kernels!(YMM, ymm, 4, None; exp2, exp, db_to_gain, exp2m1, log2, gain_to_db, log2p1, sin2pi, cos2pi, tanpi, tanh, ln_cosh);
kernels!(ZMM, zmm, 8, Some(&YMM); exp2, exp, db_to_gain, exp2m1, log2, gain_to_db, log2p1, sin2pi, cos2pi, tanpi, tanh, ln_cosh);

/// `ZMM` for Intel's processors, which take every shuffle of 512 bits at one port.
const ZMM_INTEL: Kernels = {
    kernel!(tanh, zmm apart);
    kernel!(ln_cosh, zmm apart);
    Kernels { tanh, ln_cosh, ..ZMM }
};

/// The kernels for a set of instructions and so many numbers. A short slice takes less time in vectors of 256 bits. What a call
/// takes once is less, and whoever calls may just have written the numbers in such vectors: a read of 512 bits cannot take
/// its value from two writes that are on their way to the cache, and waits for them, some 30 cycles in all.
pub fn kernels(set: Set, count: usize) -> Option<&'static Kernels> {
    match set {
        Set::Portable => None,
        Set::Avx512Intel if count >= 64 => Some(&ZMM_INTEL),
        Set::Avx512 | Set::Avx512Halves if count >= 32 => Some(&ZMM),
        _ => Some(&YMM),
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels for AArch64: functions of `extern "C"`, which leave alone x18, which some systems keep for themselves, and v8 to
//! v15, whose low halves the calling convention keeps.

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
    unsafe extern "C" fn(values: *mut f64, bytes: usize, numbers: *const Numbers, scratch: *mut Scratch) -> usize;

/// The kernel of the sine and the cosine at once: it takes every number.
pub type Both = unsafe extern "C" fn(
    turns: *const f64,
    bytes: usize,
    numbers: *const Numbers,
    scratch: *mut Scratch,
    sines: *mut f64,
    cosines: *mut f64,
) -> usize;

/// The kernels, each by the macro of its function, in batches of sixteen vectors.
macro_rules! kernels {
    ($name:ident, $lanes:literal: $($function:ident),+) => {
        static $name: Kernels = {
            $(
                #[unsafe(naked)]
                unsafe extern "C" fn $function(
                    values: *mut f64,
                    bytes: usize,
                    numbers: *const Numbers,
                    scratch: *mut Scratch,
                ) -> usize {
                    core::arch::naked_asm!($function!())
                }
            )+
            #[unsafe(naked)]
            unsafe extern "C" fn sin_cos_2pi(
                turns: *const f64,
                bytes: usize,
                numbers: *const Numbers,
                scratch: *mut Scratch,
                sines: *mut f64,
                cosines: *mut f64,
            ) -> usize {
                core::arch::naked_asm!(sin_cos_2pi!())
            }
            Kernels { lanes: $lanes, batch: 16 * $lanes, narrower: None, $($function,)+ sin_cos_2pi }
        };
    };
}
kernels!(NEON, 2: exp2, exp, db_to_gain, exp2m1, log2, gain_to_db, log2p1, sin2pi, cos2pi, tanpi, tanh, ln_cosh);

/// The kernels for a set of instructions.
pub fn kernels(set: Set, _: usize) -> Option<&'static Kernels> {
    match set {
        Set::Portable => None,
        Set::Neon => Some(&NEON),
    }
}

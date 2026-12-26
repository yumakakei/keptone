// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A processor for which no kernel is written.

use super::{Kernels, Scratch};
use crate::level::Set;
use crate::numbers::Numbers;

/// A kernel, of which there is none.
pub type Kernel = unsafe extern "C" fn(*mut f64, usize, *const Numbers, *mut Scratch) -> usize;

/// The kernel of the sine and the cosine at once, of which there is none.
pub type Both = unsafe extern "C" fn(*const f64, usize, *const Numbers, *mut Scratch, *mut f64, *mut f64) -> usize;

/// The kernels for a set of instructions: none.
pub fn kernels(_: Set, _: usize) -> Option<&'static Kernels> {
    None
}

#[path = "../x86_64/run.rs"]
mod run;
pub use run::{run, run_both};

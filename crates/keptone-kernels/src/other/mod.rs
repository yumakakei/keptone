// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! No kernels: processors for which none are written.

use mutos_math::level::Set;

use super::{GoOn, IntoCells, Outputs};
#[path = "../x86_64/run.rs"]
mod run;
pub use run::run;

/// A kernel, of which there is none.
pub type Kernel<G> = unsafe extern "C" fn(given: *const G);

/// None.
pub fn into_cells(_: Set) -> Option<Kernel<IntoCells>> {
    None
}

/// None.
pub fn outputs(_: Set) -> Option<Kernel<Outputs>> {
    None
}

/// None.
pub fn go_on(_: Set, _: usize) -> Option<Kernel<GoOn>> {
    None
}

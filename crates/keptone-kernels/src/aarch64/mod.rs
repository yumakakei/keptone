// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels for AArch64: functions of `extern "C"`, which leave alone x18, which some systems keep for themselves, and v8
//! to v15, whose low halves the calling convention keeps.

mod cells;
mod operator;
#[cfg(not(test))]
#[path = "../x86_64/run.rs"]
mod run;
#[cfg(test)]
#[path = "run_checked.rs"]
mod run;
mod terms;

use mutos_math::level::Set;

use super::{GoOn, IntoCells, Outputs};
pub use run::run;

/// A kernel, which takes a pointer to what it is given.
pub type Kernel<G> = unsafe extern "C" fn(given: *const G);

/// That of [`crate::grid::into_cells`].
pub fn into_cells(set: Set) -> Option<Kernel<IntoCells>> {
    match set {
        Set::Portable => None,
        Set::Neon => Some(cells::neon),
    }
}

/// That of [`crate::operator::outputs`].
pub fn outputs(set: Set) -> Option<Kernel<Outputs>> {
    match set {
        Set::Portable => None,
        Set::Neon => Some(operator::neon),
    }
}

/// That of [`crate::terms::Waves::go_on`] for so many flows.
pub fn go_on(set: Set, flows: usize) -> Option<Kernel<GoOn>> {
    match (set, flows) {
        (Set::Neon, 8) => Some(terms::eight),
        (Set::Neon, 4) => Some(terms::four),
        _ => None,
    }
}

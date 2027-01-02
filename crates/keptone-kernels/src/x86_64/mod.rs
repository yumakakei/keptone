// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels for x86-64: functions of `extern "sysv64"`, the same on every system.

mod cells;
mod operator;
#[cfg(not(test))]
mod run;
#[cfg(test)]
#[path = "run_checked.rs"]
mod run;
mod terms;

use mutos_math::level::Set;

use super::{GoOn, IntoCells, Outputs};
pub use run::run;

/// A kernel, which takes a pointer to what it is given.
pub type Kernel<G> = unsafe extern "sysv64" fn(given: *const G);

/// That of [`crate::grid::into_cells`]. Processors that run vectors of 512 bits in halves gain nothing by them here, and those
/// on which such vectors have a price lose.
pub fn into_cells(set: Set) -> Option<Kernel<IntoCells>> {
    match set {
        Set::Portable => None,
        Set::Avx512 | Set::Avx512Intel => Some(cells::avx512),
        Set::Avx2 | Set::Avx2Zen3 | Set::Avx512Halves | Set::Avx512Vl => Some(cells::avx2),
    }
}

/// That of [`crate::operator::outputs`].
pub fn outputs(set: Set) -> Option<Kernel<Outputs>> {
    match set {
        Set::Portable => None,
        Set::Avx512 | Set::Avx512Intel => Some(operator::avx512),
        Set::Avx2 | Set::Avx2Zen3 | Set::Avx512Halves | Set::Avx512Vl => Some(operator::avx2),
    }
}

/// That of [`crate::terms::Waves::go_on`] for so many flows.
pub fn go_on(set: Set, flows: usize) -> Option<Kernel<GoOn>> {
    match (set, flows) {
        (Set::Portable, _) => None,
        (Set::Avx512 | Set::Avx512Intel, 8) => Some(terms::avx512_eight),
        (_, 8) => Some(terms::avx2_eight),
        (_, 4) => Some(terms::avx2_four),
        _ => None,
    }
}

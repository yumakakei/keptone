// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Metal, by the names that the tests of every system's graphics processors have for it.

pub use keptone_render::metal::{Device, Metal as System};

/// How far a graphics processor's codes may lie from their light, of a code \[METAL\].
pub const CODED: f64 = 1.0;

/// Every Mac has a graphics processor.
pub fn missing(why: &str) {
    panic!("no Metal to test: {why}");
}

/// Its own validation is for the environment to ask for, and ends the program where anything is wrong.
pub const fn assert_valid() {}

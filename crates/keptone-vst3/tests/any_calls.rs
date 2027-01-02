// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plugin takes any calls: inputs of bytes made at random, which say what a host calls and with what
//! (`properties::drive`), and those made by changing the fuzz target's seeds (fuzz/seeds/vst3/), do what
//! the plugin promises, by the property that the fuzz target of fuzz/libfuzzer checks as well. The inputs
//! that once broke a promise are kept in fuzz/regressions/vst3/, and driven on every run.

mod properties;
mod simulator;

use properties::bytes::{Often, at_random, near_the_seeds};
use properties::drive;

#[test]
fn a_plugin_takes_calls_of_any_bytes() {
    at_random("vst3", 0x7673_7433, Often::Many, drive);
}

#[test]
fn a_plugin_takes_calls_near_the_seeds() {
    near_the_seeds("vst3", 0x6e65_6172, Often::Many, drive);
}

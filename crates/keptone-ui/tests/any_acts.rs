// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An editor takes any acts: inputs of bytes made at random, which say what a user, a window and a host do
//! (`properties::drive`), and those made by changing the fuzz target's seeds (fuzz/seeds/editor/), do what it promises, by
//! the property that the fuzz target of fuzz/libfuzzer checks as well. The inputs that once broke a promise are kept in
//! fuzz/regressions/editor/, and driven on every run.

mod drawn;
mod properties;

use properties::bytes::{Often, at_random, near_the_seeds};
use properties::drive;

#[test]
fn an_editor_takes_acts_of_any_bytes() {
    at_random("editor", 0x616e_7961, Often::Few, drive);
}

#[test]
fn an_editor_takes_acts_near_the_seeds() {
    near_the_seeds("editor", 0x6163_7473, Often::Few, drive);
}

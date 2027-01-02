// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The editor on what libFuzzer makes up: every input is what a user, a window and a host do, one act after another, and the
//! editor does what it promises of any of them (`properties::drive`, which the crate's mutation tests check as well), never
//! a panic.
#![no_main]

#[path = "../../../crates/keptone-ui/tests/drawn/mod.rs"]
mod drawn;
#[path = "../../../crates/keptone-ui/tests/properties/mod.rs"]
mod properties;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| properties::drive(bytes));

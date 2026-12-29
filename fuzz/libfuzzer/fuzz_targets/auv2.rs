// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The Audio Unit on what libFuzzer makes up: every input is the calls of a host, with their messages,
//! lines, values and states, and the plugin does what it promises of any of them
//! (`properties::drive`, which the crate's mutation tests check as well), never a panic, never a
//! call of the allocator on the thread that renders.
#![no_main]

#[path = "../../../crates/keptone-auv2/tests/properties/mod.rs"]
mod properties;
#[path = "../../../crates/keptone-auv2/tests/simulator/mod.rs"]
mod simulator;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| properties::drive(bytes));

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The file of a user's settings on what libFuzzer makes up: every input is read as one, giving settings or an error and
//! never a panic; and what is read is held to what the reader promises (`files::settings`, which the crate's mutation tests
//! check as well).
#![no_main]
#![forbid(unsafe_code)]

#[path = "../../../crates/keptone-ui/tests/files/mod.rs"]
mod files;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| files::settings(bytes));

// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a session's bus says, on what libFuzzer makes up: every input is read as messages, or refused, and never a panic; and
//! what is read is held to what the reader promises (`said::bus`, which the mutation tests of keptone-ui check as well).
#![no_main]
#![forbid(unsafe_code)]

#[path = "../../../crates/keptone-ui/tests/said/mod.rs"]
mod said;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| said::bus(bytes));

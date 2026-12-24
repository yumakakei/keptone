// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! keptone-host's decoder of MIDI on what libFuzzer makes up: every input is played as messages,
//! never a panic, and what they do keeps to what the decoder promises
//! (`properties::play_midi`, which the crate's mutation tests check as well).
#![no_main]
#![forbid(unsafe_code)]

#[path = "../../../crates/keptone-host/tests/properties/mod.rs"]
mod properties;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| properties::play_midi(bytes));

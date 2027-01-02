// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! A session's bus may say any bytes: some made at random, and those made by changing the seeds of the fuzz target
//! (fuzz/seeds/bus/), are read or refused, never a panic, by the property that this target checks as well (`said`). Those
//! that once broke a promise are kept in fuzz/regressions/, and read on every run.
#![cfg(target_os = "linux")]

#[path = "../../keptone-clap/tests/bytes/mod.rs"]
mod bytes;
mod said;

use bytes::{Often, at_random, near_the_seeds};

#[test]
fn a_bus_is_heard_whatever_its_bytes() {
    at_random("bus", 0x6275_7300, Often::Always, said::bus);
}

#[test]
fn a_bus_is_heard_near_the_seeds() {
    near_the_seeds("bus", 0x7361_6964, Often::Always, said::bus);
}

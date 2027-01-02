// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! A user's files may have any bytes: files made at random, and those made by changing the seeds of the fuzz targets
//! (fuzz/seeds/theme/ and fuzz/seeds/settings/), are read or refused, never a panic, by the properties that these targets
//! check as well (`files`). The files that once broke a promise are kept in fuzz/regressions/, and read on every run.

#[path = "../../keptone-clap/tests/bytes/mod.rs"]
mod bytes;
mod files;

use bytes::{Often, at_random, near_the_seeds};

#[test]
fn a_theme_is_read_of_any_bytes() {
    at_random("theme", 0x7468_656d, Often::Always, files::theme);
}

#[test]
fn a_theme_is_read_near_the_seeds() {
    near_the_seeds("theme", 0x636f_6c6f, Often::Always, files::theme);
}

#[test]
fn settings_are_read_of_any_bytes() {
    at_random("settings", 0x7365_7474, Often::Always, files::settings);
}

#[test]
fn settings_are_read_near_the_seeds() {
    near_the_seeds("settings", 0x696e_6773, Often::Always, files::settings);
}

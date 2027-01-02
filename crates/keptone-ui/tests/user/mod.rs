// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A test in a process of its own, whose user has a folder of files (docs/DESIGN.md §7.6) that is the test's, where every
//! other test has none.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The variable that names the folder.
const NAME: &str = "KEPTONE_FOLDER";

/// What the names of such folders begin with.
const OWN: &str = "keptone-test-";

/// The user's folder in the process that is the test's own, which goes with it; none in the one that has been asked for the
/// test, which has run it in the other one by then.
pub fn folder(test: &str) -> Option<PathBuf> {
    let own = env::var_os(NAME).map(PathBuf::from).filter(|own| {
        let name = own.file_name().map(|name| name.to_string_lossy().into_owned());
        own.is_absolute() && name.is_some_and(|name| name.starts_with(OWN))
    });
    if own.is_some() {
        return own;
    }
    let folder = env::temp_dir().join(format!("{OWN}{}-{test}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let mut process = Command::new(env::current_exe().unwrap());
    let status = process
        .args(["--exact", test, "--nocapture"])
        .env(NAME, &folder)
        .status();
    let _ = fs::remove_dir_all(&folder);
    assert!(status.unwrap().success(), "{test}, in a process of its own");
    None
}

/// Writes the user's settings.
pub fn set(folder: &Path, settings: &str) {
    fs::write(folder.join("settings.json"), settings).unwrap();
}

/// What the user's settings are.
pub fn settings(folder: &Path) -> String {
    fs::read_to_string(folder.join("settings.json")).unwrap()
}

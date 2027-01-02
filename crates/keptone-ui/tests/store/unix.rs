// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a user's file may be where links are any user's to make.

use super::{Folder, light};
use keptone_ui::settings::Settings;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let (folder, default) = (Folder::new(), Settings::default());
    fs::create_dir_all(&folder.0).unwrap();
    // One that leads to itself.
    let path = folder.0.join("settings.json");
    symlink("settings.json", &path).unwrap();
    let (settings, wrong) = folder.store().settings().unwrap();
    assert_eq!((&settings, wrong.len()), (&default, 1));
    assert!(folder.store().keep(&light(&default), &default).is_err());
    assert_eq!(fs::read_link(&path).unwrap(), Path::new("settings.json"));
    assert_eq!(folder.names(), ["settings.json"]);
}

#[test]
fn a_file_that_lies_elsewhere_stays_there() {
    let (folder, default) = (Folder::new(), Settings::default());
    folder.write("elsewhere/own.json", "{\"ui.theme\": \"city-night\"}");
    let path = folder.0.join("settings.json");
    symlink("elsewhere/own.json", &path).unwrap();
    folder.store().keep(&light(&default), &default).unwrap();
    assert_eq!(fs::read_link(&path).unwrap(), Path::new("elsewhere/own.json"));
    assert_eq!(
        folder.read("elsewhere/own.json"),
        "{\n  \"ui.theme\": \"city-night\",\n  \"ui.variant\": \"light\"\n}\n"
    );
    assert_eq!(folder.names(), ["elsewhere", "settings.json"]);
}

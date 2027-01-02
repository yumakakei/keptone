// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! Where a desktop of freedesktop.org's has what programs keep of a user's settings \[XDG-BASEDIR\] (docs/DESIGN.md §7.6).

use std::ffi::OsString;
use std::path::PathBuf;

/// The folder, by what the environment has by a name.
pub(crate) fn folder(of: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| of(name).map(PathBuf::from).filter(|folder| folder.is_absolute());
    absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))
}

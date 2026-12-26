// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host calls on Windows as it loads the library and before it lets it go, where the
//! library has them.

/// There is nothing to prepare, however often a host calls this.
#[unsafe(export_name = "InitDll")]
extern "system" fn enter() -> bool {
    true
}

/// Nor to take down.
#[unsafe(export_name = "ExitDll")]
extern "system" fn exit() -> bool {
    true
}

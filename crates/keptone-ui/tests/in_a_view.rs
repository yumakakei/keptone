// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Editors in a host's window on macOS, by a program without a harness, which has the main thread for that
//! window. It does nothing on other systems, whose own test is `in_a_window`.

#[cfg(target_os = "macos")]
#[path = "../../keptone-platform/tests/cocoa/mod.rs"]
mod cocoa;
#[cfg(target_os = "macos")]
mod shows;
#[cfg(target_os = "macos")]
#[path = "in_a_view/macos.rs"]
mod tests;

fn main() {
    #[cfg(target_os = "macos")]
    cocoa::run(tests::ALL);
}

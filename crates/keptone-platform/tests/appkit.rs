// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Views on macOS, as a host has them ([`cocoa`]), by a program without a harness, which has the main
//! thread for them. It does nothing on other systems.

#[cfg(target_os = "macos")]
mod cocoa;
#[cfg(target_os = "macos")]
#[path = "../../keptone-sys/tests/messages/mod.rs"]
mod messages;
#[cfg(target_os = "macos")]
#[path = "appkit/macos.rs"]
mod tests;

fn main() {
    #[cfg(target_os = "macos")]
    cocoa::run(tests::ALL);
}

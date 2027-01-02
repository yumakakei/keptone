// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of what the renderer calls of Metal and of Core Animation against their
//! headers, by a program in Objective-C++ ([`declared`]), and against what the runtime knows of the
//! messages ([`messages`]).
#![cfg(target_os = "macos")]

#[allow(dead_code, reason = "the renderer calls them")]
#[path = "../src/metal/api.rs"]
mod api;
#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;
#[path = "../../keptone-sys/tests/messages/mod.rs"]
mod messages;

#[test]
fn the_declarations_are_the_headers_and_the_runtimes() {
    messages::assert_known(api::MESSAGES);
    let includes = "#import <Metal/Metal.h>\n#import <QuartzCore/QuartzCore.h>\n";
    let constants = declared::laid_out(&[], api::CONSTANTS);
    declared::assert_passed(&[includes, &constants].concat(), api::PASSED);
}

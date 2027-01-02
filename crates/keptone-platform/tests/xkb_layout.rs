// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of libxkbcommon's functions, and the numbers that go with them, against its own headers, by a
//! program in C and one in C++ ([`declared`]).
#![cfg(target_os = "linux")]

#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;
#[allow(dead_code, reason = "the window calls the functions")]
#[path = "../src/xkb/library.rs"]
mod library;

use std::path::Path;

#[test]
fn the_declarations_are_the_headers() {
    if !Path::new("/usr/include/xkbcommon/xkbcommon-x11.h").exists() {
        // The CI's runner has them where it has a desktop (ci/display.sh).
        assert!(
            std::env::var_os("KEPTONE_X11").is_none(),
            "the headers of libxkbcommon are missing"
        );
        eprintln!("the system has no headers of libxkbcommon: nothing is held against them");
        return;
    }
    let includes = "#include <stddef.h>\n#include <xkbcommon/xkbcommon.h>\n#include <xkbcommon/xkbcommon-keysyms.h>\n\
                    #include <xkbcommon/xkbcommon-x11.h>\n";
    let program = [
        includes.to_owned(),
        declared::laid_out(&[], library::CONSTANTS),
        "int main(void) { return 0; }\n".to_owned(),
    ];
    declared::assert_holds(&program.concat(), None);
    let functions = [library::Xkb::PASSED, library::OfServer::PASSED].concat();
    declared::assert_passed(includes, &functions);
}

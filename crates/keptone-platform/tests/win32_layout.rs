// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of what the window calls of Windows against the headers of its SDK, by a
//! program in C and one in C++ ([`declared`]).
#![cfg(windows)]

#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;
#[allow(dead_code, reason = "the window calls the functions")]
#[path = "../src/win32/api.rs"]
mod win32;

#[test]
fn the_declarations_are_the_headers() {
    let includes = "#include <stddef.h>\n#include <windows.h>\n#include <dwmapi.h>\n";
    let timing = "DWM_TIMING_INFO";
    let program = [
        includes.to_owned(),
        declared::laid_out(win32::LAYOUTS, win32::CONSTANTS),
        declared::sized::<win32::Timing>(timing),
        declared::placed(timing, "qpcRefreshPeriod", win32::TIMING_PERIOD),
        declared::placed(timing, "qpcVBlank", win32::TIMING_REFRESH),
        // The numbers stand for a name and for a key, as the headers' macros make them.
        format!(
            "int main(void) {{ return IDC_ARROW != MAKEINTRESOURCE({}) || HKEY_CURRENT_USER != (HKEY)(size_t){:#x}ull; }}\n",
            win32::ARROW,
            win32::OWN_KEYS
        ),
    ];
    let program = program.concat();
    declared::assert_holds(&program, None);
    declared::assert_passed(includes, win32::PASSED);
}

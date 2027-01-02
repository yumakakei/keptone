// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of what the renderer calls of Direct3D 12 and of DXGI against the
//! headers of Windows' SDK, by a program in C and one in C++ ([`declared`]).
#![cfg(windows)]

#[expect(
    non_snake_case,
    clippy::too_many_arguments,
    dead_code,
    reason = "the renderer calls the functions, whose names and arguments are the interfaces' own"
)]
#[path = "../src/d3d12/api.rs"]
mod api;
#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;

use api::Guid;
use std::fmt::Write as _;

/// The assertions that each interface's functions have their places in its table.
fn placed() -> String {
    let mut program = String::new();
    let unknown: (_, &[(&str, usize)]) = ("IUnknown", &[("QueryInterface", 0), ("Release", 2)]);
    let start = "GetCPUDescriptorHandleForHeapStart";
    let places: (_, &[(&str, usize)]) = ("ID3D12DescriptorHeap", &[(start, api::START)]);
    let interfaces = api::INTERFACES.iter().map(|(name, _, functions)| (*name, *functions));
    for (name, functions) in interfaces.chain([unknown, places]) {
        for (function, place) in functions {
            let _ = writeln!(
                program,
                "static_assert(offsetof({name}Vtbl, {function}) == {place} * sizeof(void *));"
            );
        }
    }
    program
}

/// The assertions of the interfaces' identifiers.
fn identified() -> String {
    let mut program = String::new();
    for (name, Guid(first, second, third, rest), _) in api::INTERFACES {
        let id = format!("(__extension__ __uuidof({name}))");
        let _ = writeln!(
            program,
            "static_assert({id}.Data1 == {first} && {id}.Data2 == {second} && {id}.Data3 == {third});"
        );
        for (n, byte) in rest.iter().enumerate() {
            let _ = writeln!(program, "static_assert({id}.Data4[{n}] == {byte});");
        }
    }
    program
}

#[test]
fn the_declarations_are_the_headers() {
    let includes = "#include <stddef.h>\n#include <windows.h>\n#include <d3d12.h>\n#include <dxgi1_4.h>\n";
    let structures = [api::LAYOUTS, api::UNIONS].concat();
    let program = [
        includes.to_owned(),
        declared::laid_out(&structures, api::CONSTANTS),
        declared::sized::<Guid>("GUID"),
        placed(),
        "int main(void) { return 0; }\n".to_owned(),
    ];
    declared::assert_holds(&program.concat(), None);
    let functions = [api::PASSED, api::METHODS].concat();
    declared::assert_passed(&[includes, &identified()].concat(), &functions);
}

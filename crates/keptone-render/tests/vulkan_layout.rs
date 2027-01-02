// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of Vulkan's structures and constants against the system's own
//! headers of Vulkan, by a program in C ([`declared`]): the size and the alignment
//! of every structure, the place of every field, and the value of every constant.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "the renderer takes the functions")]
#[path = "../src/vulkan/api.rs"]
mod api;
#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;

use std::fmt::Write as _;
use std::path::Path;

#[test]
fn the_declarations_are_the_headers() {
    let mut program = String::from(
        "#include <stddef.h>\n#include <string.h>\n#define VK_USE_PLATFORM_XCB_KHR\n#define VK_USE_PLATFORM_WAYLAND_KHR\n#include <vulkan/vulkan.h>\n",
    );
    for (name, size, alignment, fields) in api::LAYOUTS {
        writeln!(program, "static_assert(sizeof({name}) == {size});").unwrap();
        writeln!(program, "static_assert(alignof({name}) == {alignment});").unwrap();
        for (field, place) in *fields {
            program.push_str(&declared::placed(name, field, *place));
        }
    }
    writeln!(
        program,
        "static_assert(sizeof(VkPhysicalDeviceFeatures) == {});",
        size_of::<api::Features>()
    )
    .unwrap();
    let feature = 4 * api::TWO_OUTPUTS;
    writeln!(
        program,
        "static_assert(offsetof(VkPhysicalDeviceFeatures, dualSrcBlend) == {feature});"
    )
    .unwrap();
    for (name, value) in api::KINDS.iter().chain(api::CONSTANTS) {
        writeln!(program, "static_assert({name} == {value}ull);").unwrap();
    }
    let extension = api::PUSH_DESCRIPTOR.to_str().unwrap();
    writeln!(
        program,
        "int main(void) {{ return strcmp(VK_KHR_PUSH_DESCRIPTOR_EXTENSION_NAME, \"{extension}\") != 0; }}"
    )
    .unwrap();
    if Path::new("/usr/include/vulkan/vulkan.h").exists() {
        declared::assert_holds(&program, None);
    } else {
        // The CI has them (ci/display.sh).
        assert!(
            std::env::var_os("KEPTONE_VULKAN").is_none(),
            "the headers of Vulkan are missing"
        );
        eprintln!("the system has no headers of Vulkan: nothing is held against them");
    }
}

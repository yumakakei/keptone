// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of XCB's functions and structures against its own headers, by a
//! program in C and one in C++ ([`declared`]).
#![cfg(target_os = "linux")]

#[allow(dead_code, unused_imports, unused_macros, reason = "each test takes a part of it")]
#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;
#[allow(dead_code, reason = "the window calls the functions")]
#[path = "../src/x11/xcb.rs"]
mod xcb;

use std::mem::offset_of;
use std::path::Path;

/// The assertions of a structure and of its fields, by their names.
macro_rules! structures {
    ($($rust:ty => $name:literal { $($field:ident $(= $there:literal)?),* })*) => {
        [$(
            declared::sized::<$rust>($name),
            $(declared::placed($name, [$($there,)? stringify!($field)][0], offset_of!($rust, $field)),)*
        )*]
    };
}

#[test]
fn the_declarations_are_the_headers() {
    if !Path::new("/usr/include/xcb/present.h").exists() {
        // The CI's runner has them where it has a server (ci/display.sh).
        assert!(
            std::env::var_os("KEPTONE_X11").is_none(),
            "the headers of XCB are missing"
        );
        eprintln!("the system has no headers of XCB: nothing is held against them");
        return;
    }
    // One of them has a field with the name of one of C++'s own words.
    let includes = "#include <stddef.h>\n#include <xcb/xcb.h>\n#include <xcb/present.h>\n\
                    #pragma clang diagnostic ignored \"-Wkeyword-macro\"\n#define explicit its_own\n\
                    #include <xcb/xkb.h>\n#undef explicit\n";
    let structures = structures! {
        xcb::Cookie => "xcb_void_cookie_t" { }
        xcb::Place<xcb::Screen> => "xcb_screen_iterator_t" { data, rem, index }
        xcb::Place<xcb::Depth> => "xcb_depth_iterator_t" { data, rem, index }
        xcb::Place<xcb::Visual> => "xcb_visualtype_iterator_t" { data, rem, index }
        xcb::Screen => "xcb_screen_t" {
            root, default_colormap, white_pixel, black_pixel, current_input_masks, width_in_pixels, height_in_pixels,
            width_in_millimeters, height_in_millimeters, min_installed_maps, max_installed_maps, root_visual,
            backing_stores, save_unders, root_depth, allowed_depths_len
        }
        xcb::Depth => "xcb_depth_t" { depth, pad0, visuals_len, pad1 }
        xcb::Visual => "xcb_visualtype_t" {
            visual_id, class = "_class", bits_per_rgb_value, colormap_entries, red_mask, green_mask, blue_mask, pad0
        }
    };
    let program = [
        includes.to_owned(),
        structures.concat(),
        declared::laid_out(&[], xcb::CONSTANTS),
        "int main(void) { return 0; }\n".to_owned(),
    ];
    declared::assert_holds(&program.concat(), None);
    let functions = [xcb::Xcb::PASSED, xcb::Present::PASSED, xcb::OfKeys::PASSED].concat();
    declared::assert_passed(includes, &functions);
}

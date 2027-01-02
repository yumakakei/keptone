// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the keyboard's map calls of libxkbcommon, and the symbols of keys as X11 numbers them,
//! declared by hand after their headers \[XKBCOMMON\]. `tests/xkb_layout.rs` holds them against
//! these.

use keptone_sys::{constants, functions};
use std::ffi::{c_char, c_int, c_void};

functions! {
    /// libxkbcommon's.
    unsafe extern Xkb in c"libxkbcommon.so.0" {
        fn xkb_context_new(u32) -> *mut c_void;
        fn xkb_context_unref(*mut c_void);
        fn xkb_context_set_log_level(*mut c_void, u32);
        fn xkb_keymap_new_from_buffer(*mut c_void, *const c_char, usize, u32, u32) -> *mut c_void;
        fn xkb_keymap_unref(*mut c_void);
        fn xkb_keymap_key_repeats(*mut c_void, u32) -> c_int;
        fn xkb_state_new(*mut c_void) -> *mut c_void;
        fn xkb_state_unref(*mut c_void);
        fn xkb_state_update_mask(*mut c_void, u32, u32, u32, u32, u32, u32) -> u32;
        fn xkb_state_key_get_one_sym(*mut c_void, u32) -> u32;
        fn xkb_state_key_get_utf32(*mut c_void, u32) -> u32;
        fn xkb_keysym_to_utf32(u32) -> u32;
    }
}

functions! {
    /// Those of it that ask a server of X11.
    unsafe extern OfServer in c"libxkbcommon-x11.so.0" {
        fn xkb_x11_setup_xkb_extension(*mut c_void, u16, u16, u32, *mut u16, *mut u16, *mut u8, *mut u8) -> c_int;
        fn xkb_x11_get_core_keyboard_device_id(*mut c_void) -> i32;
        fn xkb_x11_keymap_new_from_device(*mut c_void, *mut c_void, i32, u32) -> *mut c_void;
    }
}

// Many a key is on the block of digits as well.
constants! {
    CRITICAL = "XKB_LOG_LEVEL_CRITICAL": u32 = 10;
    TEXT = "XKB_KEYMAP_FORMAT_TEXT_V1": u32 = 1;
    BACKSPACE = "XKB_KEY_BackSpace": u32 = 0xff08;
    TAB = "XKB_KEY_Tab": u32 = 0xff09;
    TAB_BACK = "XKB_KEY_ISO_Left_Tab": u32 = 0xfe20;
    RETURN = "XKB_KEY_Return": u32 = 0xff0d;
    ESCAPE = "XKB_KEY_Escape": u32 = 0xff1b;
    HOME = "XKB_KEY_Home": u32 = 0xff50;
    LEFT = "XKB_KEY_Left": u32 = 0xff51;
    UP = "XKB_KEY_Up": u32 = 0xff52;
    RIGHT = "XKB_KEY_Right": u32 = 0xff53;
    DOWN = "XKB_KEY_Down": u32 = 0xff54;
    PAGE_UP = "XKB_KEY_Page_Up": u32 = 0xff55;
    PAGE_DOWN = "XKB_KEY_Page_Down": u32 = 0xff56;
    END = "XKB_KEY_End": u32 = 0xff57;
    DELETE = "XKB_KEY_Delete": u32 = 0xffff;
    PAD_TAB = "XKB_KEY_KP_Tab": u32 = 0xff89;
    PAD_ENTER = "XKB_KEY_KP_Enter": u32 = 0xff8d;
    PAD_HOME = "XKB_KEY_KP_Home": u32 = 0xff95;
    PAD_LEFT = "XKB_KEY_KP_Left": u32 = 0xff96;
    PAD_UP = "XKB_KEY_KP_Up": u32 = 0xff97;
    PAD_RIGHT = "XKB_KEY_KP_Right": u32 = 0xff98;
    PAD_DOWN = "XKB_KEY_KP_Down": u32 = 0xff99;
    PAD_PAGE_UP = "XKB_KEY_KP_Page_Up": u32 = 0xff9a;
    PAD_PAGE_DOWN = "XKB_KEY_KP_Page_Down": u32 = 0xff9b;
    PAD_END = "XKB_KEY_KP_End": u32 = 0xff9c;
    PAD_DELETE = "XKB_KEY_KP_Delete": u32 = 0xff9f;
}

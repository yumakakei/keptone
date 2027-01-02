// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the window calls of XCB, declared by hand after its headers \[XCB\]: the
//! functions, and the structures by which the server describes its screens, with the
//! names of their fields there. `tests/xcb_layout.rs` holds them against the headers.

use keptone_sys::declared::Passed;
use keptone_sys::{constants, functions};
use std::ffi::{c_char, c_int, c_uint, c_void};

/// What a request is known by until its reply comes: `xcb_void_cookie_t` and its like.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Cookie {
    /// Its number.
    pub sequence: c_uint,
}

impl Passed for Cookie {
    const AS: (char, usize) = ('s', size_of::<Self>());
}

/// A place in one of the lists that the server's description holds: `xcb_screen_iterator_t` and its like.
#[repr(C)]
#[derive(Debug)]
pub struct Place<T> {
    pub data: *mut T,
    /// How many there are from it on.
    pub rem: c_int,
    pub index: c_int,
}

impl<T> Passed for Place<T> {
    const AS: (char, usize) = ('s', size_of::<Self>());
}

/// `xcb_screen_t`.
#[repr(C)]
#[derive(Debug)]
pub struct Screen {
    pub root: u32,
    pub default_colormap: u32,
    pub white_pixel: u32,
    pub black_pixel: u32,
    pub current_input_masks: u32,
    pub width_in_pixels: u16,
    pub height_in_pixels: u16,
    pub width_in_millimeters: u16,
    pub height_in_millimeters: u16,
    pub min_installed_maps: u16,
    pub max_installed_maps: u16,
    pub root_visual: u32,
    pub backing_stores: u8,
    pub save_unders: u8,
    pub root_depth: u8,
    pub allowed_depths_len: u8,
}

/// `xcb_depth_t`.
#[expect(clippy::struct_field_names, reason = "the names are XCB's")]
#[repr(C)]
#[derive(Debug)]
pub struct Depth {
    pub depth: u8,
    pub pad0: u8,
    pub visuals_len: u16,
    pub pad1: [u8; 4],
}

/// `xcb_visualtype_t`.
#[expect(clippy::struct_field_names, reason = "the names are XCB's")]
#[repr(C)]
#[derive(Debug)]
pub struct Visual {
    pub visual_id: u32,
    /// `_class`.
    pub class: u8,
    pub bits_per_rgb_value: u8,
    pub colormap_entries: u16,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    pub pad0: [u8; 4],
}

/// The first bytes of every reply, and of an event up to where XCB puts numbers of its own.
pub type Bytes = [u8; 32];

functions! {
    /// XCB's.
    unsafe extern Xcb in c"libxcb.so.1" {
        fn xcb_connect(*const c_char, *mut c_int) -> *mut c_void;
        fn xcb_connection_has_error(*mut c_void) -> c_int;
        fn xcb_disconnect(*mut c_void);
        fn xcb_get_file_descriptor(*mut c_void) -> c_int;
        fn xcb_get_setup(*mut c_void) -> *const c_void;
        fn xcb_get_maximum_request_length(*mut c_void) -> u32;
        fn xcb_setup_roots_iterator(*const c_void) -> Place<Screen>;
        fn xcb_screen_next(*mut Place<Screen>);
        fn xcb_screen_allowed_depths_iterator(*const Screen) -> Place<Depth>;
        fn xcb_depth_next(*mut Place<Depth>);
        fn xcb_depth_visuals_iterator(*const Depth) -> Place<Visual>;
        fn xcb_visualtype_next(*mut Place<Visual>);
        fn xcb_generate_id(*mut c_void) -> u32;
        fn xcb_flush(*mut c_void) -> c_int;
        fn xcb_discard_reply(*mut c_void, c_uint);
        fn xcb_poll_for_event(*mut c_void) -> *mut Bytes;
        fn xcb_poll_for_queued_event(*mut c_void) -> *mut Bytes;
        fn xcb_create_colormap(*mut c_void, u8, u32, u32, u32) -> Cookie;
        fn xcb_create_window(*mut c_void, u8, u32, u32, i16, i16, u16, u16, u16, u16, u32, u32, *const c_void) -> Cookie;
        fn xcb_destroy_window(*mut c_void, u32) -> Cookie;
        fn xcb_map_window(*mut c_void, u32) -> Cookie;
        fn xcb_configure_window(*mut c_void, u32, u16, *const c_void) -> Cookie;
        fn xcb_change_window_attributes(*mut c_void, u32, u32, *const c_void) -> Cookie;
        fn xcb_get_input_focus(*mut c_void) -> Cookie;
        fn xcb_get_input_focus_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut Bytes;
        fn xcb_set_input_focus(*mut c_void, u8, u32, u32) -> Cookie;
        fn xcb_send_event(*mut c_void, u8, u32, u32, *const c_char) -> Cookie;
        fn xcb_create_gc(*mut c_void, u32, u32, u32, *const c_void) -> Cookie;
        fn xcb_put_image(*mut c_void, u8, u32, u32, u16, u16, i16, i16, u8, u8, u32, *const u8) -> Cookie;
        fn xcb_change_property(*mut c_void, u8, u32, u32, u32, u8, u32, *const c_void) -> Cookie;
        fn xcb_intern_atom(*mut c_void, u8, u16, *const c_char) -> Cookie;
        fn xcb_intern_atom_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut Bytes;
        fn xcb_set_selection_owner(*mut c_void, u32, u32, u32) -> Cookie;
        fn xcb_convert_selection(*mut c_void, u32, u32, u32, u32, u32) -> Cookie;
        fn xcb_get_selection_owner(*mut c_void, u32) -> Cookie;
        fn xcb_get_selection_owner_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut Bytes;
        fn xcb_get_property(*mut c_void, u8, u32, u32, u32, u32, u32) -> Cookie;
        fn xcb_get_property_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut Bytes;
        fn xcb_get_property_value(*const Bytes) -> *const u8;
        fn xcb_get_property_value_length(*const Bytes) -> c_int;
        fn xcb_query_extension(*mut c_void, u16, *const c_char) -> Cookie;
        fn xcb_query_extension_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut Bytes;
    }
}

functions! {
    /// Those of its extension for keyboards.
    unsafe extern OfKeys in c"libxcb-xkb.so.1" {
        fn xcb_xkb_per_client_flags(*mut c_void, u16, u32, u32, u32, u32, u32) -> Cookie;
    }
}

constants! {
    CORE_KEYBOARD = "XCB_XKB_ID_USE_CORE_KBD": u16 = 0x100;
    PRESSES_ON = "XCB_XKB_PER_CLIENT_FLAG_DETECTABLE_AUTO_REPEAT": u32 = 1;
}

functions! {
    /// Those of XCB's Present extension.
    unsafe extern Present in c"libxcb-present.so.0" {
        fn xcb_present_query_version(*mut c_void, u32, u32) -> Cookie;
        fn xcb_present_query_version_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut Bytes;
        fn xcb_present_select_input(*mut c_void, u32, u32, u32) -> Cookie;
        fn xcb_present_notify_msc(*mut c_void, u32, u32, u64, u64, u64) -> Cookie;
    }
}

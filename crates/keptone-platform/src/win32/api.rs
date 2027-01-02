// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the window calls of user32, imm32, gdi32, dwmapi and others, declared by hand after their
//! headers \[WIN32\]. `tests/win32_layout.rs` holds it against them.

use keptone_sys::{constants, linked, structures};
use std::ffi::c_void;

/// An accent that has been pressed waits on for the letter that it goes with, as `ToUnicode` has it since Windows 10's
/// version 1607 by a number for which the headers have no name.
pub const KEEPS_ACCENTS: u32 = 4;

/// What hears a window's messages, `WNDPROC`.
pub type Procedure = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

structures! {
    Class = "WNDCLASSEXW" {
        size = "cbSize": u32,
        style = "style": u32,
        procedure = "lpfnWndProc": Procedure,
        more = "cbClsExtra": i32,
        more_each = "cbWndExtra": i32,
        module = "hInstance": *mut c_void,
        icon = "hIcon": *mut c_void,
        cursor = "hCursor": *mut c_void,
        ground = "hbrBackground": *mut c_void,
        menu = "lpszMenuName": *const u16,
        name = "lpszClassName": *const u16,
        small = "hIconSm": *mut c_void,
    }
    Edges = "RECT" {
        left = "left": i32,
        top = "top": i32,
        right = "right": i32,
        bottom = "bottom": i32,
    }
    Place = "POINT" {
        x = "x": i32,
        y = "y": i32,
    }
    Beside = "CANDIDATEFORM" {
        number = "dwIndex": u32,
        how = "dwStyle": u32,
        at = "ptCurrentPos": Place,
        edges = "rcArea": Edges,
    }
    Made = "CREATESTRUCTW" {
        about = "lpCreateParams": *const c_void,
        module = "hInstance": *mut c_void,
        menu = "hMenu": *mut c_void,
        parent = "hwndParent": *mut c_void,
        high = "cy": i32,
        wide = "cx": i32,
        y = "y": i32,
        x = "x": i32,
        style = "style": i32,
        name = "lpszName": *const u16,
        class = "lpszClass": *const u16,
        more_style = "dwExStyle": u32,
    }
    Track = "TRACKMOUSEEVENT" {
        size = "cbSize": u32,
        what = "dwFlags": u32,
        window = "hwndTrack": *mut c_void,
        time = "dwHoverTime": u32,
    }
    Picture = "BITMAPINFOHEADER" {
        size = "biSize": u32,
        wide = "biWidth": i32,
        high = "biHeight": i32,
        planes = "biPlanes": u16,
        bits = "biBitCount": u16,
        coding = "biCompression": u32,
        bytes = "biSizeImage": u32,
        wide_metre = "biXPelsPerMeter": i32,
        high_metre = "biYPelsPerMeter": i32,
        used = "biClrUsed": u32,
        important = "biClrImportant": u32,
    }
}

/// `DWM_TIMING_INFO`, whose fields lie one right after another, and the places in it of `qpcRefreshPeriod` and of
/// `qpcVBlank`.
pub type Timing = [u8; 292];
pub const TIMING_PERIOD: usize = 12;
pub const TIMING_REFRESH: usize = 28;

constants! {
    CLOSE = "WM_CLOSE": u32 = 0x10;
    GOING = "WM_DESTROY": u32 = 0x02;
    MADE = "WM_NCCREATE": u32 = 0x81;
    GONE = "WM_NCDESTROY": u32 = 0x82;
    SIZED = "WM_SIZE": u32 = 0x05;
    PAINT = "WM_PAINT": u32 = 0x0f;
    ERASE = "WM_ERASEBKGND": u32 = 0x14;
    MOVED = "WM_MOUSEMOVE": u32 = 0x200;
    LEFT = "WM_MOUSELEAVE": u32 = 0x2a3;
    PRIMARY_DOWN = "WM_LBUTTONDOWN": u32 = 0x201;
    PRIMARY_UP = "WM_LBUTTONUP": u32 = 0x202;
    SECONDARY_DOWN = "WM_RBUTTONDOWN": u32 = 0x204;
    SECONDARY_UP = "WM_RBUTTONUP": u32 = 0x205;
    MIDDLE_DOWN = "WM_MBUTTONDOWN": u32 = 0x207;
    MIDDLE_UP = "WM_MBUTTONUP": u32 = 0x208;
    TAKEN = "WM_CAPTURECHANGED": u32 = 0x215;
    KEY_DOWN = "WM_KEYDOWN": u32 = 0x100;
    KEY_UP = "WM_KEYUP": u32 = 0x101;
    WRITTEN = "WM_CHAR": u32 = 0x102;
    METHOD_BEGINS = "WM_IME_STARTCOMPOSITION": u32 = 0x10d;
    METHOD_ENDS = "WM_IME_ENDCOMPOSITION": u32 = 0x10e;
    METHOD_WRITES = "WM_IME_COMPOSITION": u32 = 0x10f;
    METHOD_COMES = "WM_IME_SETCONTEXT": u32 = 0x281;
    HAS_KEYS = "WM_SETFOCUS": u32 = 0x07;
    HAS_NO_KEYS = "WM_KILLFOCUS": u32 = 0x08;
    WHICH_KEYS = "WM_GETDLGCODE": u32 = 0x87;
    EVERY_KEY = "DLGC_WANTALLKEYS": isize = 4;
    WHEEL = "WM_MOUSEWHEEL": u32 = 0x20a;
    WHEEL_ACROSS = "WM_MOUSEHWHEEL": u32 = 0x20e;
    RESCALED = "WM_DPICHANGED": u32 = 0x2e0;
    RESCALED_WITHIN = "WM_DPICHANGED_AFTERPARENT": u32 = 0x2e3;
    OWN = "WM_APP": u32 = 0x8000;
    MINIMIZED = "SIZE_MINIMIZED": usize = 1;
    WITH_SHIFT = "MK_SHIFT": usize = 4;
    WITH_CONTROL = "MK_CONTROL": usize = 8;
    SHIFT = "VK_SHIFT": i32 = 0x10;
    CONTROL = "VK_CONTROL": i32 = 0x11;
    ALT = "VK_MENU": i32 = 0x12;
    BACK = "VK_BACK": usize = 0x08;
    TAB = "VK_TAB": usize = 0x09;
    RETURN = "VK_RETURN": usize = 0x0d;
    ESCAPE = "VK_ESCAPE": usize = 0x1b;
    PAGE_UP = "VK_PRIOR": usize = 0x21;
    PAGE_DOWN = "VK_NEXT": usize = 0x22;
    TO_END = "VK_END": usize = 0x23;
    TO_HOME = "VK_HOME": usize = 0x24;
    TO_LEFT = "VK_LEFT": usize = 0x25;
    UPWARDS = "VK_UP": usize = 0x26;
    TO_RIGHT = "VK_RIGHT": usize = 0x27;
    DOWNWARDS = "VK_DOWN": usize = 0x28;
    DELETE = "VK_DELETE": usize = 0x2e;
    OF_THE_METHOD = "VK_PROCESSKEY": usize = 0xe5;
    BLOCK = "VK_NUMPAD0": u32 = 0x60;
    TO_SIGN = "MAPVK_VK_TO_CHAR": u32 = 2;
    NOTCH = "WHEEL_DELTA": i32 = 120;
    WITHIN = "WS_CHILD": u32 = 0x4000_0000;
    SHOWN = "WS_VISIBLE": u32 = 0x1000_0000;
    FRAMED = "WS_OVERLAPPEDWINDOW": u32 = 0x00cf_0000;
    BESIDE_OTHERS = "WS_CLIPSIBLINGS": u32 = 0x0400_0000;
    DEAF = "WS_DISABLED": u32 = 0x0800_0000;
    UNTOLD = "WS_EX_NOPARENTNOTIFY": u32 = 4;
    ANYWHERE = "CW_USEDEFAULT": i32 = i32::MIN;
    USER_DATA = "GWLP_USERDATA": i32 = -21;
    STYLE = "GWL_STYLE": i32 = -16;
    KEEP_PLACE = "SWP_NOMOVE": u32 = 2;
    KEEP_ORDER = "SWP_NOZORDER": u32 = 4;
    KEEP_ACTIVE = "SWP_NOACTIVATE": u32 = 0x10;
    SHOW = "SW_SHOW": i32 = 5;
    SHOW_AS_IT_IS = "SW_SHOWNA": i32 = 8;
    HIDE = "SW_HIDE": i32 = 0;
    TELL_LEAVING = "TME_LEAVE": u32 = 2;
    PLAIN = "BI_RGB": u32 = 0;
    PLAIN_COLOURS = "DIB_RGB_COLORS": u32 = 0;
    USUAL_DOTS = "USER_DEFAULT_SCREEN_DPI": u32 = 96;
    BY_NAMES = "MUI_LANGUAGE_NAME": u32 = 8;
    READ_VALUES = "KEY_QUERY_VALUE": u32 = 1;
    HEAR_CHANGES = "KEY_NOTIFY": u32 = 0x10;
    OF_VALUES = "REG_NOTIFY_CHANGE_LAST_SET": u32 = 4;
    A_NUMBER = "REG_DWORD": u32 = 4;
    UNICODE = "CF_UNICODETEXT": u32 = 13;
    MOVABLE = "GMEM_MOVEABLE": u32 = 2;
    AS_BEFORE = "IACE_DEFAULT": u32 = 0x10;
    SHOWS_THE_TEXT = "ISC_SHOWUICOMPOSITIONWINDOW": u32 = 0x8000_0000;
    WRITTEN_SO_FAR = "GCS_COMPSTR": u32 = 8;
    MARKS = "GCS_COMPATTR": u32 = 0x10;
    CURSOR = "GCS_CURSORPOS": u32 = 0x80;
    ENDED = "GCS_RESULTSTR": u32 = 0x800;
    CHOSEN = "ATTR_TARGET_CONVERTED": u8 = 1;
    CHOSEN_AS_IT_IS = "ATTR_TARGET_NOTCONVERTED": u8 = 3;
    OF_THE_TEXT = "NI_COMPOSITIONSTR": u32 = 0x15;
    DROPS_IT = "CPS_CANCEL": u32 = 4;
    NOT_UPON = "CFS_EXCLUDE": u32 = 0x80;
}

/// `HKEY_CURRENT_USER`, a number in the place of a key.
pub const OWN_KEYS: usize = 0xffff_ffff_8000_0001;

/// `IDC_ARROW`, a number in the place of a name.
pub const ARROW: usize = 32512;

linked! {
    unsafe extern "user32" {
        fn RegisterClassExW(*const Class) -> u16;
        fn UnregisterClassW(*const u16, *mut c_void) -> i32;
        fn CreateWindowExW(
            u32, *const u16, *const u16, u32, i32, i32, i32, i32, *mut c_void, *mut c_void, *mut c_void, *const c_void,
        ) -> *mut c_void;
        fn DefWindowProcW(*mut c_void, u32, usize, isize) -> isize;
        fn DestroyWindow(*mut c_void) -> i32;
        fn GetWindowLongPtrW(*mut c_void, i32) -> isize;
        fn SetWindowLongPtrW(*mut c_void, i32, isize) -> isize;
        fn GetClientRect(*mut c_void, *mut Edges) -> i32;
        fn SetWindowPos(*mut c_void, *mut c_void, i32, i32, i32, i32, u32) -> i32;
        fn AdjustWindowRectExForDpi(*mut Edges, u32, i32, u32, u32) -> i32;
        fn ShowWindow(*mut c_void, i32) -> i32;
        fn ValidateRect(*mut c_void, *const Edges) -> i32;
        fn GetDC(*mut c_void) -> *mut c_void;
        fn ReleaseDC(*mut c_void, *mut c_void) -> i32;
        fn TrackMouseEvent(*mut Track) -> i32;
        fn SetCapture(*mut c_void) -> *mut c_void;
        fn ReleaseCapture() -> i32;
        fn GetKeyState(i32) -> i16;
        fn GetFocus() -> *mut c_void;
        fn SetFocus(*mut c_void) -> *mut c_void;
        fn GetParent(*mut c_void) -> *mut c_void;
        fn MapVirtualKeyW(u32, u32) -> u32;
        fn GetKeyboardState(*mut u8) -> i32;
        fn ToUnicode(u32, u32, *const u8, *mut u16, i32, u32) -> i32;
        fn ScreenToClient(*mut c_void, *mut Place) -> i32;
        fn LoadCursorW(*mut c_void, *const u16) -> *mut c_void;
        fn GetDpiForWindow(*mut c_void) -> u32;
        fn GetDpiForSystem() -> u32;
        fn PostMessageW(*mut c_void, u32, usize, isize) -> i32;
        fn SendMessageW(*mut c_void, u32, usize, isize) -> isize;
        fn OpenClipboard(*mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(u32) -> *mut c_void;
        fn SetClipboardData(u32, *mut c_void) -> *mut c_void;
    }
    unsafe extern "imm32" {
        fn ImmAssociateContextEx(*mut c_void, *mut c_void, u32) -> i32;
        fn ImmGetContext(*mut c_void) -> *mut c_void;
        fn ImmReleaseContext(*mut c_void, *mut c_void) -> i32;
        fn ImmGetCompositionStringW(*mut c_void, u32, *mut c_void, u32) -> i32;
        fn ImmSetCandidateWindow(*mut c_void, *const Beside) -> i32;
        fn ImmNotifyIME(*mut c_void, u32, u32, u32) -> i32;
    }
    unsafe extern "gdi32" {
        fn SetDIBitsToDevice(
            *mut c_void, i32, i32, u32, u32, i32, i32, u32, u32, *const c_void, *const Picture, u32,
        ) -> i32;
    }
    unsafe extern "dwmapi" {
        fn DwmGetCompositionTimingInfo(*mut c_void, *mut Timing) -> i32;
    }
    unsafe extern "kernel32" {
        fn QueryPerformanceCounter(*mut i64) -> i32;
        fn QueryPerformanceFrequency(*mut i64) -> i32;
        fn GetUserPreferredUILanguages(u32, *mut u32, *mut u16, *mut u32) -> i32;
        fn CreateEventW(*const c_void, i32, i32, *const u16) -> *mut c_void;
        fn ResetEvent(*mut c_void) -> i32;
        fn GlobalAlloc(u32, usize) -> *mut c_void;
        fn GlobalFree(*mut c_void) -> *mut c_void;
        fn GlobalLock(*mut c_void) -> *mut c_void;
        fn GlobalUnlock(*mut c_void) -> i32;
        fn GlobalSize(*mut c_void) -> usize;
    }
    unsafe extern "advapi32" {
        fn RegOpenKeyExW(*mut c_void, *const u16, u32, u32, *mut *mut c_void) -> i32;
        fn RegCloseKey(*mut c_void) -> i32;
        fn RegQueryValueExW(*mut c_void, *const u16, *mut u32, *mut u32, *mut u8, *mut u32) -> i32;
        fn RegNotifyChangeKeyValue(*mut c_void, i32, u32, *mut c_void, i32) -> i32;
    }
}

unsafe extern "C" {
    /// Where the file that has this code begins as it is loaded, by which the system knows it: the linker's own name
    /// for that.
    pub safe static __ImageBase: u8;
}

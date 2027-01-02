// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the Audio Unit's view calls of AppKit and of Foundation, declared by hand after their headers
//! \[APPKIT\]. `tests/view_layout.rs` holds it against them and against the runtime.

use keptone_sys::objc::{Object, Rect, Size};
use keptone_sys::{constants, messages};

messages! {
    classes = "+NSObject" {
        fn alloc = "alloc"() -> Object;
    }
    bundles = "+NSBundle" {
        fn of = "bundleForClass:"(class: Object) -> Object;
    }
    bundle = "NSBundle" {
        fn place = "bundleURL"() -> Object;
    }
    view = "NSView" {
        fn init = "initWithFrame:"(frame: Rect) -> Object;
        fn set_size = "setFrameSize:"(size: Size);
        fn set_resizing = "setAutoresizingMask:"(how: usize);
    }
}

constants! {
    WIDE_WITH_IT = "NSViewWidthSizable": usize = 2;
    HIGH_WITH_IT = "NSViewHeightSizable": usize = 16;
}

// SAFETY: the framework of the views.
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

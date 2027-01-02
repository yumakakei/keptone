// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the window calls of AppKit, Core Animation and Core Graphics, declared by hand after
//! their headers \[APPKIT\]. `tests/appkit_layout.rs` holds the messages against what the
//! runtime knows of them, and the constants against the headers.

use keptone_sys::objc::{Name, Object, Point, Rect, Size};
use keptone_sys::{constants, linked, messages};
use std::ffi::{c_char, c_void};

messages! {
    class = "+NSObject" {
        fn alloc = "alloc"() -> Object;
    }
    object = "NSObject" {
        fn init = "init"() -> Object;
        fn perform_on_main = "performSelectorOnMainThread:withObject:waitUntilDone:"(
            message: Name, with: Object, waits: bool,
        );
        fn is_of = "isKindOfClass:"(class: Object) -> bool;
    }
    view = "NSView" {
        fn init = "initWithFrame:"(frame: Rect) -> Object;
        fn add = "addSubview:"(view: Object);
        fn remove = "removeFromSuperview"();
        fn set_layer = "setLayer:"(layer: Object);
        fn set_wants_layer = "setWantsLayer:"(wants: bool);
        fn set_placement = "setLayerContentsPlacement:"(place: isize);
        fn set_clips = "setClipsToBounds:"(clips: bool);
        fn set_frame_size = "setFrameSize:"(size: Size);
        fn frame = "frame"() -> Rect;
        fn window = "window"() -> Object;
        fn from_window = "convertPoint:fromView:"(place: Point, view: Object) -> Point;
        fn track = "addTrackingArea:"(area: Object);
        fn clock = "displayLinkWithTarget:selector:"(target: Object, message: Name) -> Object;
        fn appearance = "effectiveAppearance"() -> Object;
        fn interpret = "interpretKeyEvents:"(events: Object);
        fn method = "inputContext"() -> Object;
        fn to_another = "convertRect:toView:"(place: Rect, view: Object) -> Rect;
    }
    method = "NSTextInputContext" {
        fn drop_it = "discardMarkedText"();
    }
    dressed = "NSAttributedString" {
        fn text = "string"() -> Object;
    }
    appearance = "NSAppearance" {
        fn best = "bestMatchFromAppearancesWithNames:"(names: Object) -> Object;
    }
    lists = "+NSArray" {
        fn of = "arrayWithObjects:count:"(objects: *const Object, count: usize) -> Object;
    }
    window = "NSWindow" {
        fn scale = "backingScaleFactor"() -> f64;
        fn first = "firstResponder"() -> Object;
        fn set_first = "makeFirstResponder:"(who: Object) -> bool;
        fn is_key = "isKeyWindow"() -> bool;
        fn make_key = "makeKeyWindow"();
        fn to_screen = "convertRectToScreen:"(place: Rect) -> Rect;
    }
    event = "NSEvent" {
        fn place = "locationInWindow"() -> Point;
        fn keys = "modifierFlags"() -> usize;
        fn button = "buttonNumber"() -> isize;
        fn turned_across = "scrollingDeltaX"() -> f64;
        fn turned_up = "scrollingDeltaY"() -> f64;
        fn is_in_points = "hasPreciseScrollingDeltas"() -> bool;
        fn written = "characters"() -> Object;
        fn plain = "charactersIgnoringModifiers"() -> Object;
    }
    text = "NSString" {
        fn init = "initWithBytes:length:encoding:"(bytes: *const c_void, count: usize, coding: usize) -> Object;
        fn bytes = "UTF8String"() -> *const c_char;
        fn is = "isEqualToString:"(other: Object) -> bool;
    }
    locales = "+NSLocale" {
        fn languages = "preferredLanguages"() -> Object;
    }
    list = "NSArray" {
        fn count = "count"() -> usize;
        fn at = "objectAtIndex:"(place: usize) -> Object;
    }
    area = "NSTrackingArea" {
        fn init = "initWithRect:options:owner:userInfo:"(
            within: Rect, options: usize, owner: Object, about: Object,
        ) -> Object;
    }
    layer = "CALayer" {
        fn set_contents = "setContents:"(picture: Object);
        fn set_scale = "setContentsScale:"(scale: f64);
        fn set_gravity = "setContentsGravity:"(gravity: Object);
        fn set_frame = "setFrame:"(frame: Rect);
        fn set_hidden = "setHidden:"(is_hidden: bool);
        fn is_flipped = "contentsAreFlipped"() -> bool;
        fn set_opaque = "setOpaque:"(is_opaque: bool);
        fn set_clips = "setMasksToBounds:"(clips: bool);
        fn add = "addSublayer:"(layer: Object);
    }
    metal = "CAMetalLayer" {
        fn set_space = "setColorspace:"(space: *mut c_void);
        fn set_device = "setDevice:"(device: Object);
        fn set_format = "setPixelFormat:"(format: usize);
        fn set_images = "setDrawableSize:"(size: Size);
    }
    changes = "+CATransaction" {
        fn begin = "begin"();
        fn commit = "commit"();
        fn set_without_actions = "setDisableActions:"(is_so: bool);
    }
    clock = "CADisplayLink" {
        fn add = "addToRunLoop:forMode:"(run_loop: Object, mode: Object);
        fn set_paused = "setPaused:"(is_paused: bool);
        fn end = "invalidate"();
    }
    run_loops = "+NSRunLoop" {
        fn own = "currentRunLoop"() -> Object;
    }
    boards = "+NSPasteboard" {
        fn general = "generalPasteboard"() -> Object;
    }
    board = "NSPasteboard" {
        fn clear = "clearContents"() -> isize;
        fn set_text = "setString:forType:"(text: Object, kind: Object) -> bool;
        fn text = "stringForType:"(kind: Object) -> Object;
    }
}

// A pixel is a word whose first eight bits say nothing, and whose last ones come first in memory.
constants! {
    AT_THE_UPPER_LEFT = "NSViewLayerContentsPlacementTopLeft": isize = 11;
    ENTERS = "NSTrackingMouseEnteredAndExited": usize = 1;
    MOVES = "NSTrackingMouseMoved": usize = 2;
    ALWAYS = "NSTrackingActiveAlways": usize = 0x80;
    ALL_OF_IT = "NSTrackingInVisibleRect": usize = 0x200;
    SHIFT = "NSEventModifierFlagShift": usize = 1 << 17;
    CONTROL = "NSEventModifierFlagControl": usize = 1 << 18;
    OPTION = "NSEventModifierFlagOption": usize = 1 << 19;
    COMMAND = "NSEventModifierFlagCommand": usize = 1 << 20;
    ENTER = "NSEnterCharacter": u32 = 0x03;
    TAB = "NSTabCharacter": u32 = 0x09;
    RETURN = "NSCarriageReturnCharacter": u32 = 0x0d;
    TAB_BACK = "NSBackTabCharacter": u32 = 0x19;
    BACK = "NSDeleteCharacter": u32 = 0x7f;
    UPWARDS = "NSUpArrowFunctionKey": u32 = 0xf700;
    DOWNWARDS = "NSDownArrowFunctionKey": u32 = 0xf701;
    TO_LEFT = "NSLeftArrowFunctionKey": u32 = 0xf702;
    TO_RIGHT = "NSRightArrowFunctionKey": u32 = 0xf703;
    DELETE = "NSDeleteFunctionKey": u32 = 0xf728;
    TO_HOME = "NSHomeFunctionKey": u32 = 0xf729;
    TO_END = "NSEndFunctionKey": u32 = 0xf72b;
    PAGE_UP = "NSPageUpFunctionKey": u32 = 0xf72c;
    PAGE_DOWN = "NSPageDownFunctionKey": u32 = 0xf72d;
    PIXELS = "((int)kCGImageAlphaNoneSkipFirst | (int)kCGBitmapByteOrder32Little)": u32 = 6 | 2 << 12;
    AS_IT_IS = "kCGRenderingIntentDefault": u32 = 0;
    UTF8 = "NSUTF8StringEncoding": usize = 4;
}

// SAFETY: the variables of the frameworks' headers.
unsafe extern "C" {
    #[link_name = "kCAGravityTopLeft"]
    pub static UPPER_LEFT: Object;
    #[link_name = "kCAGravityBottomLeft"]
    pub static LOWER_LEFT: Object;
    #[link_name = "NSDefaultRunLoopMode"]
    pub static DEFAULT_MODE: Object;
    #[link_name = "NSAppearanceNameAqua"]
    pub static LIGHT: Object;
    #[link_name = "NSAppearanceNameDarkAqua"]
    pub static DARK: Object;
    #[link_name = "kCGColorSpaceSRGB"]
    pub static SRGB: *const c_void;
    #[link_name = "NSPasteboardTypeString"]
    pub static TEXT: Object;
}

linked! {
    unsafe extern "AppKit" of kind "framework" {}
    unsafe extern "Foundation" of kind "framework" {}
    unsafe extern "QuartzCore" of kind "framework" {}
    unsafe extern "CoreGraphics" of kind "framework" {
        fn CGColorSpaceCreateWithName(*const c_void) -> *mut c_void;
        fn CGColorSpaceRelease(*mut c_void);
        fn CGDataProviderCreateWithCFData(*const c_void) -> *mut c_void;
        fn CGDataProviderRelease(*mut c_void);
        fn CGImageCreate(
            usize, usize, usize, usize, usize, *mut c_void, u32, *mut c_void, *const f64, bool, u32,
        ) -> *mut c_void;
        fn CGImageRelease(*mut c_void);
    }
}

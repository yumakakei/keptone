// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Holds the messages that a file declares (`keptone_sys::messages!`) against what Objective-C's
//! runtime knows of the methods that they are for: what goes with each and what comes back, as the
//! system's own code has it.

use keptone_sys::objc::{Held, Known, Message, Name, Object, POINTER, class, sent};
use std::ffi::{CStr, CString, c_char, c_void};

/// `struct objc_method_description`.
#[repr(C)]
struct Described {
    name: *const c_void,
    codes: *const c_char,
}

// SAFETY: the declarations of `objc/runtime.h`.
#[link(name = "objc")]
unsafe extern "C" {
    fn class_getInstanceMethod(class: Object, name: Name) -> *const c_void;
    fn class_getClassMethod(class: Object, name: Name) -> *const c_void;
    fn method_getTypeEncoding(method: *const c_void) -> *const c_char;
    fn object_getClass(object: Object) -> Object;
    fn objc_getProtocol(name: *const c_char) -> Object;
    fn protocol_getMethodDescription(protocol: Object, name: Name, is_required: bool, is_objects: bool) -> Described;
}

/// The length of the type with which some codes begin.
fn length(codes: &str) -> usize {
    let inner = |at: usize| at + length(&codes[at..]);
    match codes.as_bytes().first() {
        None => 0,
        // What a word says of an argument beside its type, and what a pointer is to.
        Some(b'r' | b'n' | b'N' | b'o' | b'O' | b'R' | b'V' | b'A' | b'^') => inner(1),
        // A block, or an object whose class is told.
        Some(b'@') if codes[1..].starts_with('?') => 2,
        Some(b'@') if codes[1..].starts_with('"') => codes[2..].find('"').map_or(codes.len(), |end| end + 3),
        Some(b'{' | b'(' | b'[') => {
            let mut depth = 0;
            let end = codes.bytes().position(|code| {
                depth += i32::from(b"{([".contains(&code)) - i32::from(b"})]".contains(&code));
                depth == 0
            });
            end.map_or(codes.len(), |end| end + 1)
        }
        Some(_) => 1,
    }
}

/// The types of a method, what comes back before what goes with it, without their places on the stack.
fn types(mut codes: &str) -> Vec<&str> {
    let mut types = Vec::new();
    while !codes.is_empty() {
        let (one, rest) = codes.split_at(length(codes));
        types.push(one.trim_start_matches(['r', 'n', 'N', 'o', 'O', 'R', 'V', 'A']));
        codes = rest.trim_start_matches(|code: char| code.is_ascii_digit() || code == '-');
    }
    types
}

/// Whether a type is the one that is declared, of which a pointer may be one to anything, and an object a class.
fn is(own: &str, known: &str) -> bool {
    own == known || own == POINTER && known.starts_with(['^', '*']) || own == "@" && known == "#"
}

/// The method that a class' objects have for a message. Some of Metal's classes have it themselves only where they are
/// those of an object, which is then of a class below.
fn method(class: Object, name: Name) -> *const c_void {
    // SAFETY: the class is there.
    let method = unsafe { class_getInstanceMethod(class, name) };
    if !method.is_null() {
        return method;
    }
    // SAFETY: the type is that of both messages' methods.
    let send: unsafe extern "C" fn(Object, Name) -> Object = unsafe { sent() };
    // SAFETY: the class makes an object.
    let made = unsafe { send(class, Known::new(c"alloc").name()) };
    // SAFETY: what has just been made, or none.
    let made = unsafe { send(made, Known::new(c"init").name()) };
    // SAFETY: the message gives a holder of it.
    let Some(made) = (unsafe { Held::given(made) }) else {
        return method;
    };
    // SAFETY: the object is there.
    let class = unsafe { object_getClass(made.object()) };
    // SAFETY: as above.
    unsafe { class_getInstanceMethod(class, name) }
}

/// What the runtime knows of a message to a class' objects, to a class of a name after `+`, or to an
/// object that has a protocol, whose name is in `<>`.
fn known(of: &str, name: Name) -> Option<String> {
    let bare = CString::new(of.trim_matches(['+', '<', '>'])).unwrap();
    let codes = if of.starts_with('<') {
        // SAFETY: the name is there.
        let protocol = unsafe { objc_getProtocol(bare.as_ptr()) };
        assert!(!protocol.is_none(), "the runtime knows no protocol {of}");
        let described = [true, false].map(|is_required| {
            // SAFETY: the protocol is there.
            unsafe { protocol_getMethodDescription(protocol, name, is_required, true) }.codes
        });
        described.into_iter().find(|codes| !codes.is_null())
    } else {
        let class = class(&bare);
        assert!(!class.is_none(), "the runtime knows no class {of}");
        let method = if of.starts_with('+') {
            // SAFETY: the class is there.
            unsafe { class_getClassMethod(class, name) }
        } else {
            method(class, name)
        };
        // SAFETY: the method is there.
        (!method.is_null()).then(|| unsafe { method_getTypeEncoding(method) })
    };
    // SAFETY: the codes are there as long as their class or protocol, which is the process' own time.
    codes.map(|codes| unsafe { CStr::from_ptr(codes) }.to_str().unwrap().to_owned())
}

/// Every message is known, with these types.
pub fn assert_known(messages: &[(&str, Message)]) {
    let mut wrong = Vec::new();
    for (of, (name, own)) in messages {
        // The object and the message's name lie between what comes back and what goes with it.
        let own = [&own[..1], &["@", ":"], &own[1..]].concat();
        let known = known(of, Known::new(name).name()).unwrap_or_default();
        let types = types(&known);
        if own.len() != types.len() || !own.iter().zip(&types).all(|(own, known)| is(own, known)) {
            wrong.push(format!("{of} {name:?}: declared as {own:?}, known as {known:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_types_of_a_method_are_read_one_after_another() {
    let codes = "{CGPoint=dd}40@0:8{CGPoint=dd}16@32";
    assert_eq!(types(codes), ["{CGPoint=dd}", "@", ":", "{CGPoint=dd}", "@"]);
    let codes = "Vv36@0:8r^{CGColor={__CFRuntimeBase=Q}}16^@24@?28@\"NSString\"-32r*";
    let read = [
        "v",
        "@",
        ":",
        "^{CGColor={__CFRuntimeBase=Q}}",
        "^@",
        "@?",
        "@\"NSString\"",
        "*",
    ];
    assert_eq!(types(codes), read);
    assert!(is("^v", "^@") && is("^v", "*") && is("@", "@") && !is("@", ":") && !is("^v", "@"));
    assert!(is("@", "#") && !is("#", "@") && !is("^v", "#"));
}

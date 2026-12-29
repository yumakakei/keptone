// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Holds declarations of a binary interface that Rust has by hand against the headers that define
//! it (docs/DESIGN.md §7), for each format's `tests/layout.rs`: the size and the alignment of every
//! structure, the offset and the type of each of its fields, a function's with its arguments and
//! its result, as Rust has them, are written into a C23 program, which Clang (`KEPTONE_CLANG`, else
//! `clang` on PATH) compiles against the headers, and which compares, as it runs, what they declare
//! as variables.

use core::ffi::{c_char, c_void};
use std::path::Path;
use std::process::Command;

/// A type as C writes it: a declarator, what stands about a name, of the type, or of the type as
/// a constant.
pub trait C {
    fn declare(declarator: &str, constant: bool) -> String;
}

/// The types that have names in C.
macro_rules! named {
    ($($rust:ty => $name:literal),* $(,)?) => {
        $(impl $crate::declared::C for $rust {
            fn declare(declarator: &str, constant: bool) -> String {
                $crate::declared::name($name, declarator, constant)
            }
        })*
    };
}
pub(crate) use named;

/// A declarator of a type that has a name.
pub fn name(name: &str, declarator: &str, constant: bool) -> String {
    format!("{name}{} {declarator}", if constant { " const" } else { "" })
}

named! {
    () => "void",
    c_void => "void",
    bool => "bool",
    // Of a character, where that has a sign.
    i8 => "char",
    u8 => "uint8_t",
    u16 => "uint16_t",
    u32 => "uint32_t",
    u64 => "uint64_t",
    i16 => "int16_t",
    i32 => "int32_t",
    i64 => "int64_t",
    f32 => "float",
    f64 => "double",
}

/// A pointer's qualifier.
const fn qualified(constant: bool) -> &'static str {
    if constant { "const " } else { "" }
}

impl<T: C> C for *const T {
    fn declare(declarator: &str, constant: bool) -> String {
        T::declare(&format!("*{}{declarator}", qualified(constant)), true)
    }
}

impl<T: C> C for *mut T {
    fn declare(declarator: &str, constant: bool) -> String {
        T::declare(&format!("*{}{declarator}", qualified(constant)), false)
    }
}

impl<T: C, const N: usize> C for [T; N] {
    fn declare(declarator: &str, constant: bool) -> String {
        T::declare(&format!("({declarator})[{N}]"), constant)
    }
}

/// The functions of an interface's calling convention, of so many arguments.
macro_rules! functions {
    ($convention:tt: $(($($argument:ident),*)),* $(,)?) => {
        $(impl<$($argument: $crate::declared::C,)* R: $crate::declared::C> $crate::declared::C
            for Option<unsafe extern $convention fn($($argument),*) -> R>
        {
            fn declare(declarator: &str, constant: bool) -> String {
                let arguments: Vec<String> = vec![$($argument::declare("", false)),*];
                $crate::declared::function(&arguments, R::declare, declarator, constant)
            }
        })*
    };
}
pub(crate) use functions;

/// The declarator of a pointer to a function of these arguments, whose result `result` declares.
pub fn function(
    arguments: &[String],
    result: impl Fn(&str, bool) -> String,
    declarator: &str,
    constant: bool,
) -> String {
    let arguments = if arguments.is_empty() {
        "void".to_owned()
    } else {
        arguments.join(", ")
    };
    result(&format!("(*{}{declarator})({arguments})", qualified(constant)), false)
}

/// The type of a field, as a pointer to it in C.
pub fn pointer_to<S, T: C>(_: impl Fn(&S) -> T) -> String {
    T::declare("*", false)
}

/// The associations of a generic selection that take a field's type: its own, and where `char` has
/// no sign, so that Rust has one type for it and for `uint8_t`, that with the one name in the
/// place of the other beside it.
pub fn associations(pointer: &str) -> String {
    const UNSIGNED: bool = c_char::MIN == 0;
    let own = format!("{pointer}: 1");
    if UNSIGNED && pointer.contains("uint8_t") {
        format!("{own}, {}: 1", pointer.replace("uint8_t", "char"))
    } else {
        own
    }
}

/// The assertions of a structure's size and alignment.
pub fn sized<T>(name: &str) -> String {
    format!(
        "static_assert(sizeof({name}) == {});\nstatic_assert(alignof({name}) == {});\n",
        size_of::<T>(),
        align_of::<T>()
    )
}

/// The assertion of where a field of a structure lies.
pub fn placed(name: &str, field: &str, offset: usize) -> String {
    format!("static_assert(offsetof({name}, {field}) == {offset});\n")
}

/// The assertion of a field's type, given as a pointer to it.
pub fn typed(name: &str, field: &str, pointer: &str) -> String {
    let own = associations(pointer);
    format!("static_assert(_Generic((typeof((({name} *)0)->{field}) *)0, {own}, default: 0));\n")
}

/// Compiles a program against headers, which lie in a directory once a script has fetched them, or are
/// the system's own, and runs it: its assertions hold, and it finds nothing that differs.
pub fn assert_holds(program: &str, headers: Option<(&Path, &str)>) {
    let mut options = Vec::new();
    if let Some((headers, script)) = headers {
        assert!(headers.exists(), "the headers are missing: fetch them with {script}");
        options = vec!["-isystem".as_ref(), headers.as_os_str()];
    }
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (source, compiled) = (directory.join("layout.c"), directory.join("layout.exe"));
    std::fs::write(&source, program).expect("a file");
    let clang = std::env::var_os("KEPTONE_CLANG").unwrap_or_else(|| "clang".into());
    let made = Command::new(clang)
        .args(["-std=c23", "-Wall", "-Wextra", "-Wpedantic", "-Wconversion", "-Werror"])
        .args(options)
        .arg("-o")
        .arg(&compiled)
        .arg(&source)
        .output()
        .expect("clang runs");
    let said = String::from_utf8_lossy(&made.stderr);
    assert!(
        made.status.success(),
        "the declarations differ from the headers:\n{said}"
    );
    let ran = Command::new(&compiled).output().expect("the program runs");
    let differ = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success(), "these differ from the headers':\n{differ}");
}

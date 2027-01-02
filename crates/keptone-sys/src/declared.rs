// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What is declared by hand of the systems' libraries, so that a test can hold it against
//! their headers: how a function's values go, and the structures and constants by the names
//! that the headers have for them.

/// How a value goes to one of C's functions or comes back from it, for a test to hold
/// what is declared here against a header: `u` a number without a sign, `i` one with it,
/// `f` one with a fraction, `s` a structure, each with its bytes; `p` a pointer, and `v`
/// nothing.
pub trait Passed {
    /// The letter, and the bytes where they are told.
    const AS: (char, usize);
}

macro_rules! passed {
    ($($letter:literal: $($type:ty)*;)*) => { $($(impl Passed for $type {
        const AS: (char, usize) = ($letter, size_of::<$type>());
    })*)* };
}

passed! {
    'u': bool u8 u16 u32 u64 usize;
    'i': i8 i16 i32 i64 isize;
    'f': f32 f64;
    'v': ();
}

impl<T: ?Sized> Passed for *const T {
    const AS: (char, usize) = ('p', 0);
}

impl<T: ?Sized> Passed for *mut T {
    const AS: (char, usize) = ('p', 0);
}

/// A function of C's that another one calls, of five arguments.
impl<A, B, C, D, E, R> Passed for unsafe extern "C" fn(A, B, C, D, E) -> R {
    const AS: (char, usize) = ('p', 0);
}

/// What a function gives back, by its type without its arguments.
pub trait Gives {
    /// How that comes.
    const AS: (char, usize);
}

impl<R: Passed> Gives for fn() -> R {
    const AS: (char, usize) = R::AS;
}

/// Declares functions of libraries that the program is linked with, as `unsafe extern`
/// blocks do, and a list `PASSED` of how their results and their arguments go, for a test.
/// A library may be of a kind, as macOS's frameworks are.
/// The word `unsafe` stands for whoever declares them, as it does there: the libraries'
/// functions of these names have to have these types.
#[macro_export]
macro_rules! linked {
    ($(
        unsafe extern $library:literal $(of kind $kind:literal)? {
            $(fn $name:ident($($argument:ty),* $(,)?) $(-> $result:ty)?;)*
        }
    )*) => {
        $(
            // SAFETY: whoever declares the functions answers for their types.
            #[link(name = $library $(, kind = $kind)?)]
            unsafe extern "system" {
                $(#[doc = concat!("`", stringify!($name), "`")]
                pub fn $name($(_: $argument),*) $(-> $result)?;)*
            }
        )*
        /// Each function's name, and how its result and then its arguments go.
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const PASSED: &[(&str, &[(char, usize)])] = &[$($((
            stringify!($name),
            &[
                <fn() $(-> $result)? as $crate::declared::Gives>::AS,
                $(<$argument as $crate::declared::Passed>::AS),*
            ],
        ),)*)*];
    };
}

/// A structure by its name in C, its size, its alignment, and where its fields lie.
pub type Layout = (&'static str, usize, usize, &'static [(&'static str, usize)]);

/// Declares structures by the names that C's headers have for them and for their fields, and
/// a list `LAYOUTS` of them for a test.
#[macro_export]
macro_rules! structures {
    ($(
        $name:ident = $there:literal { $($field:ident = $field_there:literal: $type:ty),* $(,)? }
    )*) => {
        $(
            #[doc = concat!("`", $there, "`")]
            #[repr(C)]
            #[derive(Clone, Copy, Debug)]
            pub struct $name {
                $(#[doc = concat!("`", $field_there, "`")] pub $field: $type),*
            }
        )*
        /// Each structure's name, its size, its alignment, and where its fields lie.
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const LAYOUTS: &[$crate::declared::Layout] = &[$((
            $there,
            size_of::<$name>(),
            align_of::<$name>(),
            &[$(($field_there, core::mem::offset_of!($name, $field))),*],
        )),*];
    };
}

/// Declares constants by the names that C's headers have for them, and a list `CONSTANTS`
/// of them for a test.
#[macro_export]
macro_rules! constants {
    ($($name:ident = $there:literal: $type:ty = $value:expr;)*) => {
        $(#[doc = concat!("`", $there, "`")] pub const $name: $type = $value;)*
        /// Each constant's name and its value.
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        #[expect(clippy::as_conversions, reason = "each value lies within the type")]
        pub const CONSTANTS: &[(&str, i64)] = &[$(($there, $value as i64)),*];
    };
}

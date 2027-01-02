// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A library of the system's that is loaded as the program runs, for what a system
//! may have and may not: the windows' and the graphics processors' on Linux.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// Every name that a library needs is looked up as it is loaded.
const NOW: c_int = 2;

/// A library, which stays for as long as the process runs: the threads and the
/// callbacks that one like a graphics driver leaves behind have its code.
#[derive(Clone, Copy, Debug)]
pub struct Library(NonNull<c_void>);

impl Library {
    /// Loads a library by its name as the system finds it, and gives none where the
    /// system has none or cannot load it.
    ///
    /// # Safety
    ///
    /// The library's own code runs as it is loaded, which has to be sound at any time
    /// and beside any other thread, as that of the system's own libraries is.
    #[must_use]
    pub unsafe fn open(name: &CStr) -> Option<Self> {
        // SAFETY: the name is a string that ends, and the caller answers for the library's code.
        NonNull::new(unsafe { dlopen(name.as_ptr(), NOW) }).map(Self)
    }

    /// Where a function or a variable of its lies, if it has one of the name.
    #[must_use]
    pub fn find(self, name: &CStr) -> Option<NonNull<c_void>> {
        // SAFETY: the library is loaded and stays so, and the name is a string that ends.
        NonNull::new(unsafe { dlsym(self.0.as_ptr(), name.as_ptr()) })
    }
}

/// Declares functions of a library that is loaded as the program runs, as an
/// `unsafe extern` block does of one that it is linked with: a structure of them, with
/// a function `load` that gives it where the system has the library and every one of
/// them, and a list `PASSED` of how their results and their arguments go. The word
/// `unsafe` stands for whoever declares them, as it does there: the library's functions
/// of these names have to have these types.
#[macro_export]
macro_rules! functions {
    (
        $(#[$note:meta])*
        unsafe extern $all:ident in $library:literal {
            $(fn $name:ident($($argument:ty),* $(,)?) $(-> $result:ty)?;)*
        }
    ) => {
        $(#[$note])*
        #[allow(clippy::struct_field_names, reason = "the names are the library's own")]
        #[derive(Clone, Copy, Debug)]
        pub struct $all {
            $(#[doc = concat!("`", stringify!($name), "`")]
            pub $name: unsafe extern "C" fn($($argument),*) $(-> $result)?),*
        }

        impl $all {
            /// Each function's name, and how its result and then its arguments go.
            #[allow(dead_code, reason = "for a test that holds them against a header")]
            pub const PASSED: &[(&str, &[(char, usize)])] = &[$((
                stringify!($name),
                &[
                    <fn() $(-> $result)? as $crate::declared::Gives>::AS,
                    $(<$argument as $crate::declared::Passed>::AS),*
                ],
            )),*];

            /// Loads the library, where the system has it with every one of these functions.
            #[must_use]
            pub fn load() -> Option<Self> {
                let library: &core::ffi::CStr = $library;
                // SAFETY: whoever declares the functions answers for the library, which is the system's.
                let library = unsafe { $crate::library::Library::open(library) }?;
                Some(Self {
                    $($name: {
                        let name = concat!(stringify!($name), "\0");
                        let name = core::ffi::CStr::from_bytes_until_nul(name.as_bytes()).ok()?;
                        let found = library.find(name)?.as_ptr();
                        // SAFETY: the function has this type, as whoever declares it says.
                        unsafe {
                            core::mem::transmute::<
                                *mut core::ffi::c_void,
                                unsafe extern "C" fn($($argument),*) $(-> $result)?,
                            >(found)
                        }
                    }),*
                })
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::Library;

    functions! {
        /// Some of the mathematical ones.
        unsafe extern Mathematics in c"libm.so.6" {
            fn sqrt(f64) -> f64;
            fn hypot(f64, f64) -> f64;
        }
    }
    functions! {
        /// One that there is not.
        #[allow(dead_code, reason = "nobody can call it")]
        unsafe extern Nothing in c"libm.so.6" {
            fn keptone_has_no_such_function();
        }
    }

    #[test]
    fn declared_functions_are_loaded_all_or_none() {
        let mathematics = Mathematics::load().expect("the system's C library");
        // SAFETY: the function is C's own, and takes any two numbers.
        assert!((unsafe { (mathematics.hypot)(3.0, 4.0) } - 5.0).abs() < 1e-15);
        // SAFETY: the function is C's own, and takes any number.
        assert!((unsafe { (mathematics.sqrt)(9.0) } - 3.0).abs() < 1e-15);
        assert!(Nothing::load().is_none());
        let number = ('f', 8);
        let both: [(&str, &[(char, usize)]); 2] = [("sqrt", &[number; 2]), ("hypot", &[number; 3])];
        assert_eq!(Mathematics::PASSED, both);
        assert_eq!(
            Nothing::PASSED,
            [("keptone_has_no_such_function", [('v', 0)].as_slice())]
        );
    }

    #[test]
    fn a_library_and_its_functions_are_found_and_others_are_not() {
        // SAFETY: the mathematical functions of the system's C library have no code that runs as they are loaded.
        let library = unsafe { Library::open(c"libm.so.6") }.expect("the system's C library");
        assert!(library.find(c"cos").is_some());
        assert!(library.find(c"keptone_has_no_such_function").is_none());
        // SAFETY: there is no such library, and so no code of one.
        assert!(unsafe { Library::open(c"libkeptone-has-no-such-library.so.7") }.is_none());
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! CoreFoundation's objects, which an Audio Unit and its host give each other (docs/DESIGN.md
//! §7.2): texts, numbers, bytes, and arrays and dictionaries of them. Each is known by a pointer and
//! counts those who hold it, with the last of whom it goes.
//!
//! The types are there on every system, since the structures of an Audio Unit name them; what makes
//! and reads the objects, and a timer of the main thread's, is macOS's.

use core::fmt;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::{
    Timer, array, data, dictionary, entry, items, number, read_data, read_number, read_text, release, text,
};

/// Types of which nothing but pointers is known.
macro_rules! opaque {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        $(
            $(#[$doc])*
            #[repr(C)]
            pub struct $name {
                hidden: [u8; 0],
            }

            impl fmt::Debug for $name {
                fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                    formatter.write_str(stringify!($name))
                }
            }
        )*
    };
}

opaque! {
    /// An object of any kind.
    CfType,
    /// A text.
    CfString,
    /// A number.
    CfNumber,
    /// Bytes.
    CfData,
    /// An array of objects.
    CfArray,
    /// Objects under texts.
    CfDictionary,
    /// Where something lies.
    CfUrl,
}

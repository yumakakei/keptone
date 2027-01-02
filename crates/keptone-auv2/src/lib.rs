// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone as an Audio Unit of version 2: the ABI declared by hand, the component's functions and the
//! instance behind them (docs/DESIGN.md §7.2).
//!
//! The `#[repr(C)]` structures and the types of the functions are written from the headers of macOS's
//! SDK, and on macOS a test has Clang check every offset, size and type of them against these
//! (docs/DESIGN.md §7). Its unsafe code is the foreign-function interface, each block one operation
//! with the reason it is sound.
//!
//! - [`abi`]: the declarations;
//! - [`editor`]: what an editor has of an instance;
//! - [`factory`]: what the system calls to have an instance made, of the component whose codes are
//!   [`KIND`], [`SUBTYPE`] and [`MANUFACTURER`];
//! - [`foundation`]: the objects that an instance and its host give each other;
//! - [`told`]: what the listeners of a host's are told of values;
//! - an instance with the functions of its selectors, its properties, the cells of its parameters and the
//!   queue by which a host's word goes to the next render, and that render, which are the crate's own.
//!
//! What a host says is put to `keptone-host`, which knows no format, and what that says to a host is
//! said in an Audio Unit's terms. But for the declarations' test, the system's two libraries and the
//! editor, which only macOS has a host for, the crate is the same on every system, on each of which it
//! is tested.
//!
//! The functions that may be called on the thread that renders are marked as such for LLVM's sanitizer
//! of real-time contexts, by an attribute of rustc's that is unstable, which the build for it alone has
//! (`ci/sanitizers.sh`, docs/DESIGN.md §9.2).
#![cfg_attr(keptone_rtsan, feature(sanitize))]

pub mod abi;
mod calls;
mod cells;
pub mod editor;
mod entry;
pub mod foundation;
mod instance;
mod parameters;
mod properties;
mod render;
pub mod told;
mod unit;
#[cfg(target_os = "macos")]
mod view;
#[cfg(not(target_os = "macos"))]
#[path = "view/plain.rs"]
mod view;
mod words;

pub use entry::{KIND, MANUFACTURER, SUBTYPE, factory};

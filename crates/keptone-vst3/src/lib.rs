// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone as a VST3 plugin: the ABI declared by hand, the factory and the plugin's one object
//! (docs/DESIGN.md §7.2).
//!
//! The `#[repr(C)]` structures and function tables are written from the header of Steinberg's C API
//! of VST 3, and a test has Clang check every offset, size and alignment of them against it
//! (docs/DESIGN.md §7). Its unsafe code is the foreign-function interface, each block one operation
//! with the reason it is sound.
//!
//! - [`abi`]: the declarations;
//! - [`factory`]: what a host looks for in the library, the factory of its one class, whose
//!   identifier is [`CLASS`];
//! - the plugin's one object with its interfaces, the parameters that a host sees and their units,
//!   what it gives with a block and what it is given, the editor's view, and the host as the plugin
//!   calls it, which are the crate's own.
//!
//! What a host says is put to `keptone-host`, which knows no format, and what that says to a host is
//! said in VST3's terms.
//!
//! The functions of the audio thread are marked as such for LLVM's sanitizer of real-time contexts, by
//! an attribute of rustc's that is unstable, which the build for it alone has (`ci/sanitizers.sh`,
//! docs/DESIGN.md §9.2).
#![cfg_attr(keptone_rtsan, feature(sanitize))]

pub mod abi;
mod calls;
mod changes;
mod component;
mod controller;
mod entry;
mod events;
mod host;
mod instance;
mod mapping;
mod object;
mod output;
mod parameters;
mod processor;
mod stream;
mod text;
mod units;
mod view;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(not(target_os = "linux"))]
#[path = "wayland/none.rs"]
mod wayland;

pub use entry::{CLASS, factory};

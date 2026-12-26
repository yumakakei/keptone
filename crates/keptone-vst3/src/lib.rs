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
//! - [`abi`]: the declarations.

pub mod abi;

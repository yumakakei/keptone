// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone as a CLAP plugin: the ABI declared by hand, the entry, the factory
//! and the extensions (docs/DESIGN.md §7.1).
//!
//! The `#[repr(C)]` structures and function tables are written from the CLAP
//! headers, and a test has Clang check every offset, size and alignment of them
//! against the headers (docs/DESIGN.md §7). Built as a
//! shared library, which `ci/plugins.sh` does, the crate is the CLAP plugin; the
//! tests link it as any other. Its unsafe code is the foreign-function interface,
//! each block one operation with the reason it is sound.
//!
//! - [`abi`]: the declarations;
//! - [`clap_entry`]: what a host looks for in the library, with the factory of its plugin;
//! - the plugin's instance, its extensions, the editor's among them, the host as it calls it, and
//!   the events, which are the crate's own.
//!
//! What a host says is put to `keptone-host`, which knows no format, and what that says to a
//! host is said in CLAP's terms (docs/DESIGN.md §5, §7.4).
//!
//! The functions of the audio thread are marked as such for LLVM's sanitizer of real-time
//! contexts, by an attribute of rustc's that is unstable, which the build for it alone has
//! (`ci/sanitizers.sh`, docs/DESIGN.md §9.2).
#![cfg_attr(keptone_rtsan, feature(sanitize))]

pub mod abi;
mod events;
mod extensions;
mod factory;
mod gui;
mod host;
mod instance;

pub use factory::clap_entry;

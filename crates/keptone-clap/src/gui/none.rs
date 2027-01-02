// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What stands in the place of CLAP's drafts for Linux' desktops on every other system.

use core::ffi::{CStr, c_void};

use keptone_platform::Window;

use crate::instance::Instance;

/// No key goes to the host by the plugin's word, as a window hands them on itself.
pub(crate) type Keys = ();

/// Nothing is handed to it.
pub(crate) const fn forward(instance: &Instance) {
    let () = instance.keys;
}

/// No draft is known.
pub(crate) const fn table(_: &CStr) -> Option<*const c_void> {
    None
}

/// Nothing that a host has said.
#[derive(Debug, Default)]
pub(super) struct Words {}

/// A new window is told nothing.
pub(super) fn first(_: &mut Words, _: &Instance) -> impl FnOnce(&mut Window) + Send + use<> {
    |_| ()
}

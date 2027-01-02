// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What stands in the place of a host's connection where there is no Wayland.

use core::ffi::c_void;

use keptone_platform::Window;

use crate::abi::{IPlugFrameVtbl, IWaylandHostVtbl};
use crate::host::Held;

/// There is none.
#[derive(Debug)]
pub(crate) enum Connection {}

/// What would open a window.
type Opens = fn() -> Option<Window>;

impl Connection {
    /// None.
    pub(crate) fn open(
        _: Held<IWaylandHostVtbl>,
        _: Option<&Held<IPlugFrameVtbl>>,
        _: *mut c_void,
        _: [u32; 2],
    ) -> Option<(Self, Opens)> {
        None
    }
}

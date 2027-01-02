// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the renderers of the graphics processors share: what whoever draws has of one,
//! the list that it is given of a frame, and why it does not draw (docs/DESIGN.md §8.3,
//! §8.4).

use std::fmt;

#[cfg(any(target_os = "linux", windows))]
pub(crate) mod images;
pub(crate) mod list;
mod surface;
#[cfg(windows)]
pub use crate::d3d12::devices;
#[cfg(target_os = "macos")]
pub use crate::metal::devices;
#[cfg(target_os = "linux")]
pub use crate::vulkan::devices;
pub use surface::{Device, Devices, Surface};

/// Why a graphics processor does not draw, so that the processor has to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The system has nothing that could, and what is missing.
    Absent(&'static str),
    /// A function of the system's failed, and what it said.
    Refused(&'static str, i32),
}

impl fmt::Display for Failure {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent(what) => write!(to, "the system has no {what}"),
            Self::Refused(function, code) => write!(to, "{function} failed with {code}"),
        }
    }
}

impl std::error::Error for Failure {}

/// What became of a frame that was to be drawn on a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// It is on its way to the display.
    Drawn,
    /// The window shows the same already.
    Same,
    /// The window takes none at the moment.
    Later,
    /// There is no such window any more.
    Gone,
}

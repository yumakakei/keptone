// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What whoever draws on windows has of a graphics processor, by whichever way the
//! system has to one.

use super::{Failure, Shown};
use crate::scene::{Masks, Shape};
use keptone_platform::Window;
use std::fmt::Debug;

/// A graphics processor that draws on windows.
pub trait Device: Debug {
    /// Draws on a window from now on, whose place stays for as long as this does.
    ///
    /// # Errors
    ///
    /// Where it shows nothing on windows like it.
    fn surface(&self, window: &Window) -> Result<Box<dyn Surface>, Failure>;
}

/// A window that a graphics processor draws on.
pub trait Surface: Debug {
    /// Draws what of a frame of so many pixels differs from what the window shows, and
    /// has it shown. `ask` is called just before that, where anything is to be shown: the
    /// display's word for the next frame comes with this one on some systems.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    fn draw(
        &mut self,
        shapes: &[Shape],
        masks: &Masks,
        size: [u32; 2],
        ask: &mut dyn FnMut(),
    ) -> Result<Shown, Failure>;

    /// What the window showed is lost, and the next frame is drawn whatever it is.
    fn forget(&mut self);
}

/// Graphics processors by their names, one after another, each opened as it is asked
/// for.
pub type Devices = Box<dyn Iterator<Item = (String, Result<Box<dyn Device>, Failure>)>>;

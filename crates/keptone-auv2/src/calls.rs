// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The functions of a host's that an instance calls, each with what the host gave it to be given.

use core::ffi::c_void;
use core::ptr::fn_addr_eq;

use crate::abi::{AudioUnit, MidiOutputCallback, PropertyListener, RenderCallback};

/// What a host gave with a function, for the function to be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct About(pub(crate) *mut c_void);

// SAFETY: Keptone follows it nowhere, and gives it to the host's own function alone, on the threads on
// which the interface has that called.
unsafe impl Send for About {}
// SAFETY: as above.
unsafe impl Sync for About {}

/// The functions that the render calls.
#[derive(Debug, Clone, Default)]
pub(crate) struct Calls {
    /// Those that are called before and after it.
    pub(crate) notified: Vec<(RenderCallback, About)>,
    /// The one that takes what goes out as MIDI.
    pub(crate) dumps: Option<(MidiOutputCallback, About)>,
}

impl Calls {
    /// Has a function called no more.
    pub(crate) fn remove(&mut self, call: RenderCallback, about: About) {
        self.notified
            .retain(|&(other, others)| !(fn_addr_eq(other, call) && others == about));
    }
}

/// A function that is called where a property changes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Listener {
    pub(crate) property: u32,
    pub(crate) call: PropertyListener,
    pub(crate) about: About,
}

impl Listener {
    /// Whether it is a property's that is called so, whatever it is given where that is not said.
    pub(crate) fn is(&self, property: u32, call: PropertyListener, about: Option<About>) -> bool {
        self.property == property && fn_addr_eq(self.call, call) && about.is_none_or(|about| about == self.about)
    }

    /// Calls it about an instance.
    pub(crate) fn tell(&self, own: AudioUnit, scope: u32) {
        // SAFETY: the host's own function, with what it is to be given, as the host has asked for.
        unsafe { (self.call)(self.about.0, own, self.property, scope, 0) };
    }
}

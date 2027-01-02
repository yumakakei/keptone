// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host that is itself the compositor of its plugins' windows, as far as one of those needs it: a connection that it
//! has opened for a plugin, with a surface of its own on it, to a compositor of the tests' own.

#[allow(dead_code, reason = "a host takes a part of it")]
#[path = "../../src/wayland/client.rs"]
mod client;

use crate::compositor::Compositor;
use client::{Client, Object, Word};
use keptone_platform::{Other, Window};
use std::ffi::c_void;

/// Such a connection, and the compositor of this one alone.
pub struct Connection {
    client: Client,
    pub compositor: Compositor,
    /// The host's own objects on it, the last of which is the surface.
    objects: Vec<Object>,
}

impl Connection {
    /// One to a compositor that has this much of the protocol, what has surfaces first.
    pub fn new(has: &'static [(&'static str, u32)]) -> Self {
        let compositor = Compositor::new(has);
        Self {
            client: Client::new(Some(&compositor.socket)).unwrap(),
            compositor,
            objects: Vec::new(),
        }
    }

    /// The library's own of it.
    pub const fn display(&self) -> *mut c_void {
        self.client.display()
    }

    /// The surface of which a window is to be a part.
    pub fn surface(&mut self) -> *mut c_void {
        if self.objects.is_empty() {
            let (client, core) = (&self.client, self.client.core);
            let registry = client.registry().unwrap();
            // The numbers are the places in the list of what there is.
            let surfaces = client.bind(registry, 1, core.compositor, 6).unwrap();
            let surface = client.make(surfaces, c"create_surface", core.surface, &[Word::New]);
            client.flush();
            self.objects.extend([registry, surfaces, surface.unwrap()]);
        }
        self.objects.last().unwrap().raw()
    }

    /// What opens a window of so many units as a part of the surface, which goes before this one does.
    pub fn window(&mut self, size: [u32; 2]) -> impl FnOnce() -> Option<Window> + Send + use<> {
        let both = [self.display(), self.surface()];
        // SAFETY: neither is a view of macOS'.
        let [connection, parent] = both.map(|raw| unsafe { Other::new(raw) }.unwrap());
        // SAFETY: both are libwayland-client's, and stay for longer than the window does.
        move || unsafe { Window::within_wayland(connection, parent, size) }
    }

    /// Whether the compositor answers, and has nothing to complain of.
    pub fn is_well(&self) -> bool {
        self.client.round() && self.client.is_well()
    }

    /// Closes it, by which its compositor finds whatever anybody has left on it.
    pub fn close(self) -> Compositor {
        for object in self.objects.into_iter().rev() {
            // SAFETY: nobody uses it any more.
            unsafe { self.client.end(object) };
        }
        self.client.flush();
        self.compositor
    }
}

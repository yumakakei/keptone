// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A view within a window of a host's that is itself a compositor of Wayland's \[VST3-WAYLAND\]: by a
//! connection to it that the host opens for the view, on which the view is a part of the host's surface.
//!
//! The host serves its plugins' connections on the thread on which it calls them. So nothing that this
//! thread waits for may wait for the compositor: the window opens as its answers come.

use core::ffi::c_void;
use core::ptr::NonNull;

use keptone_platform::{Other, Window};

use crate::abi::{IPlugFrameVtbl, IWAYLAND_FRAME, IWaylandFrameVtbl, IWaylandHostVtbl};
use crate::host::Held;

/// A connection to the host, which the host closes with this, on the main thread and once nothing uses it any more.
#[derive(Debug)]
pub(crate) struct Connection {
    host: Held<IWaylandHostVtbl>,
    display: NonNull<c_void>,
}

// SAFETY: the interface has the main thread alone call the host's functions, on which the plugin's
// functions that open and close this are; the window's own requests go by libwayland, which any
// thread may call.
unsafe impl Send for Connection {}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(close) = self.host.table().and_then(|table| table.close_wayland_connection) {
            // SAFETY: the host's object lives, whose holder this is, and the connection is one that it has opened.
            unsafe { close(self.host.raw(), self.display.as_ptr()) };
        }
    }
}

impl Connection {
    /// One that the host opens, and beside it what opens a window of so many of the compositor's units, on the thread
    /// that is to draw: as a part of the surface that the host's frame says, or else of the one that it has given itself.
    pub(crate) fn open(
        host: Held<IWaylandHostVtbl>,
        frame: Option<&Held<IPlugFrameVtbl>>,
        given: *mut c_void,
        size: [u32; 2],
    ) -> Option<(Self, impl FnOnce() -> Option<Window> + Send + use<>)> {
        let open = host.table()?.open_wayland_connection?;
        // SAFETY: the host's object lives, whose holder this is.
        let display = NonNull::new(unsafe { open(host.raw()) })?;
        let own = Self { host, display };
        let frame: Option<Held<IWaylandFrameVtbl>> = frame.and_then(|frame| frame.other(&IWAYLAND_FRAME));
        let said = frame.and_then(|frame| {
            let get = frame.table()?.get_wayland_surface?;
            // SAFETY: the host's object lives, whose holder this is, and the connection is one of its own.
            NonNull::new(unsafe { get(frame.raw(), display.as_ptr()) })
        });
        let parent = said.or_else(|| NonNull::new(given))?;
        // SAFETY: neither is a view of macOS'.
        let [connection, parent] = [display, parent].map(|raw| unsafe { Other::new(raw.as_ptr()) });
        let (connection, parent) = connection.zip(parent)?;
        // SAFETY: both are what the host has given for this view, and stay until it is taken out, before which the window
        // goes.
        Some((own, move || unsafe { Window::within_wayland(connection, parent, size) }))
    }
}

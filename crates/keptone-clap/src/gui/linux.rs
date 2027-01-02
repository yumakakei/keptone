// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What CLAP has as drafts for Linux' desktops \[CLAP-WAYLAND-DRAFT\] (docs/DESIGN.md §8.1). Two are for floating windows
//! on Wayland, where the host's window is another program's to the compositor as the editor's is: a string by which
//! that one lies above the host's, and one by which it comes to the front, since a compositor lets a window do neither
//! by itself. The third is for the keys on Wayland and X11: a host is handed those for which the editor has no use, so
//! that its own shortcuts go on while the editor's window has the keyboard.

use core::ffi::{CStr, c_char, c_void};
use std::ffi::CString;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keptone_platform::{Spare, Stroke, System, Window};

use super::{Gui, text, with};
use crate::abi;
use crate::host::Host;
use crate::instance::Instance;

static FOREIGN: abi::PluginGuiXdgForeignV2 = abi::PluginGuiXdgForeignV2 {
    set_transient: Some(set_transient),
};

static ACTIVATION: abi::PluginGuiXdgActivationV1 = abi::PluginGuiXdgActivationV1 {
    set_activation_token: Some(set_activation_token),
};

/// The table of one of the drafts, by its identifier.
pub(crate) fn table(id: &CStr) -> Option<*const c_void> {
    match id {
        id if id == abi::EXT_GUI_XDG_FOREIGN_V2 => Some((&raw const FOREIGN).cast()),
        id if id == abi::EXT_GUI_XDG_ACTIVATION_V1 => Some((&raw const ACTIVATION).cast()),
        _ => None,
    }
}

/// Keys for the host, from the thread that has the window to the main one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Keys(Arc<Mutex<Vec<Spare>>>);

impl Keys {
    fn locked(&self) -> MutexGuard<'_, Vec<Spare>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a host takes them by, where it does.
fn taker(host: &Host) -> Option<unsafe extern "C" fn(*const abi::Host, *const abi::XkbKeyEvent)> {
    let table = host.extension::<abi::HostGuiXkbKeyForwarding>(abi::EXT_GUI_XKB_KEY_FORWARDING);
    table?.forward_key
}

/// Hands the host the keys that wait for it: on the main thread, as the host has called it for that.
pub(crate) fn forward(instance: &Instance) {
    let keys = std::mem::take(&mut *instance.keys.locked());
    let (raw, taker) = (instance.host.raw, taker(&instance.host));
    // From here on nothing of the instance is needed: a key may have the host let go of the plugin itself.
    for key in keys {
        let Some(taker) = taker else { return };
        let modifiers = (0..).zip(key.held).filter(|(_, is_held)| *is_held);
        let event = abi::XkbKeyEvent {
            keycode: key.key,
            keysym: key.symbol,
            modifiers: modifiers.map(|(bit, _)| 1 << bit).sum(),
            state: match key.stroke {
                Stroke::Released => 0,
                Stroke::Pressed => 1,
                Stroke::Repeated => 2,
            },
        };
        // SAFETY: the host's function, with the host and an event that is there meanwhile.
        unsafe { taker(raw, &raw const event) };
    }
}

/// What the host has said before there is a window: above which one it is to lie, and the word for the front.
#[derive(Debug, Default)]
pub(super) struct Words {
    above: Option<CString>,
    token: Option<CString>,
}

/// What a new window is told before it shows anything. The word for the front is good for one.
pub(super) fn first(words: &mut Words, instance: &Instance) -> impl FnOnce(&mut Window) + Send + use<> {
    let (above, token) = (words.above.clone(), words.token.take());
    let to = taker(&instance.host).map(|_| (instance.keys.clone(), instance.host.caller()));
    move |window| {
        if let Some((keys, caller)) = to {
            window.give_spares(move |key| {
                keys.locked().push(key);
                caller.call();
            });
        }
        if above.is_some() {
            window.lie_above(above.as_deref());
        }
        if let Some(token) = token {
            window.come_forward(token);
        }
    }
}

impl Gui {
    /// Whether its windows are floating ones on Wayland.
    fn floats_there(&self) -> bool {
        self.held.system() == System::Wayland && self.held.is_floating()
    }

    /// Lies above another program's window, by its handle, or above none: whether the desktop can do that.
    fn lie_above(&mut self, handle: Option<CString>) -> bool {
        if !self.floats_there() {
            return false;
        }
        self.words.above.clone_from(&handle);
        // A window knows its desktop, and before there is one another connection asks.
        let is_none = handle.is_none();
        let told = self.held.tell(move |window| window.lie_above(handle.as_deref()));
        is_none || told.unwrap_or_else(|| Window::keeps_above(None))
    }

    fn come_forward(&mut self, token: CString) {
        if !self.floats_there() {
            return;
        }
        if self.held.is_open() {
            self.held.tell(move |window| window.come_forward(token));
        } else {
            self.words.token = Some(token);
        }
    }
}

/// Keeps the editor's window above the host's.
unsafe extern "C" fn set_transient(plugin: *const abi::Plugin, handle: *const c_char) -> bool {
    // SAFETY: a string of the host's, or null.
    let handle = unsafe { text(handle) }.map(CStr::to_owned);
    // SAFETY: the host gives back what it was given.
    unsafe { with(plugin, |_, gui| gui.lie_above(handle)) }.unwrap_or(false)
}

/// Brings it to the front.
unsafe extern "C" fn set_activation_token(plugin: *const abi::Plugin, token: *const c_char) {
    // SAFETY: a string of the host's, or null.
    if let Some(token) = unsafe { text(token) }.map(CStr::to_owned) {
        // SAFETY: the host gives back what it was given.
        unsafe { with(plugin, |_, gui| gui.come_forward(token)) };
    }
}

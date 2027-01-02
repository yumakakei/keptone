// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host's listeners are told of values \[AUDIO-UNIT\], from any thread.
//!
//! On macOS it is the system that passes it on. A test, whose instances no system knows, has a function
//! of its own told in its place, on every system.

use std::sync::OnceLock;

#[cfg(target_os = "macos")]
use keptone_sys::audio_toolbox as system;
#[cfg(not(target_os = "macos"))]
use plain as system;

use crate::abi::{self, AudioUnit, AudioUnitEvent, AudioUnitParameter, scope};

#[cfg(not(target_os = "macos"))]
mod plain;

/// A test's function that is told of every event.
static HEARS: OnceLock<fn(&AudioUnitEvent)> = OnceLock::new();

/// Has a function told of every event from now on in the place of a host's listeners, the first that
/// asks for it.
pub fn hear(hears: fn(&AudioUnitEvent)) {
    let _ = HEARS.set(hears);
}

/// Tells them of an event.
fn tell(event: &AudioUnitEvent) {
    match HEARS.get() {
        Some(hears) => hears(event),
        // SAFETY: an event of an instance's, as the system knows it, which lies there for the call.
        None => unsafe { system::tell_listeners(core::ptr::from_ref(event).cast()) },
    }
}

/// Tells them that a parameter of an instance has another value.
pub(crate) fn value(own: AudioUnit, id: u32) {
    parameter(own, id, abi::PARAMETER_VALUE_CHANGE);
}

/// Tells them that a user begins to move one, or has moved it.
pub(crate) fn gesture(own: AudioUnit, id: u32, begins: bool) {
    let kind = if begins {
        abi::BEGIN_PARAMETER_CHANGE_GESTURE
    } else {
        abi::END_PARAMETER_CHANGE_GESTURE
    };
    parameter(own, id, kind);
}

/// Tells them something of a parameter.
fn parameter(own: AudioUnit, id: u32, kind: u32) {
    if own.is_null() {
        return;
    }
    tell(&AudioUnitEvent {
        kind,
        parameter: AudioUnitParameter {
            audio_unit: own,
            parameter: id,
            scope: scope::GLOBAL,
            element: 0,
        },
    });
}

/// Tells them that any may have.
pub(crate) fn values(own: AudioUnit) {
    value(own, abi::ANY_PARAMETER);
}

#[cfg(test)]
mod tests {
    use core::ptr;
    use core::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    static HEARD: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn nobody_is_told_of_an_instance_that_is_closed() {
        hear(|event| {
            HEARD.fetch_add(event.parameter.parameter, Ordering::Relaxed);
        });
        value(ptr::null_mut(), 100);
        values(ptr::null_mut());
        // An instance is known by its address alone.
        value(ptr::dangling_mut(), 7);
        assert_eq!(HEARD.load(Ordering::Relaxed), 7);
    }
}

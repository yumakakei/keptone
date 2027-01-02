// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The calls of the run loop that a host on Linux has for its plugins, while an editor is open
//! (docs/DESIGN.md §7.2): by them the main thread hears what the audio thread has for it though the
//! host takes no parameters back that the plugin changes.

use core::ffi::c_void;
use core::sync::atomic::AtomicU32;
use std::sync::Weak;

use crate::abi::{self, IPlugFrameVtbl, IRunLoopVtbl, ITimerHandlerVtbl, Tuid};
use crate::host::Held;
use crate::instance::Instance;
use crate::object::{self, Face, Object, Own, unknown};
use crate::view::Place;

/// How often the host is to call, in milliseconds.
const EVERY: u64 = 30;

/// Whom the run loop calls.
#[repr(C)]
#[derive(Debug)]
struct Handler {
    timer: Face<ITimerHandlerVtbl>,
    holders: AtomicU32,
    instance: Own<Instance>,
    place: Weak<Place>,
}

// SAFETY: its one interface is the first of its fields, and `Own::new` puts it in a box.
unsafe impl Object for Handler {
    const FACES: &'static [(Tuid, usize)] = &[(abi::FUNKNOWN, 0), (abi::ITIMER_HANDLER, 0)];

    fn holders(&self) -> &AtomicU32 {
        &self.holders
    }
}

static TABLE: ITimerHandlerVtbl = ITimerHandlerVtbl {
    unknown: unknown::<Handler, 0>(),
    on_timer: Some(on_timer),
};

unsafe extern "system" fn on_timer(face: *mut c_void) {
    // SAFETY: the host gives back what it was given.
    let handler = unsafe { object::of::<Handler, 0>(face) };
    let own = handler.map(|handler| (handler.instance.clone(), handler.place.clone()));
    // The host may close the editor in what it is told here, and with it all but these holders goes.
    if let Some((instance, place)) = own {
        instance.attend();
        if let Some(place) = place.upgrade() {
            place.look(&instance.host);
        }
    }
}

/// What has a host's run loop call an instance, for as long as this is there.
#[derive(Debug)]
pub(crate) struct Calls {
    run_loop: Held<IRunLoopVtbl>,
    handler: Own<Handler>,
}

impl Calls {
    /// Those of the run loop of what a view lies in, where it has one.
    pub(crate) fn of(frame: &Held<IPlugFrameVtbl>, instance: Own<Instance>, place: Weak<Place>) -> Option<Self> {
        let run_loop = frame.other::<IRunLoopVtbl>(&abi::IRUN_LOOP)?;
        let register = run_loop.table()?.register_timer?;
        let handler = Own::new(Handler {
            timer: Face::new(&TABLE),
            holders: AtomicU32::new(1),
            instance,
            place,
        });
        // SAFETY: the host's object lives, whose holder this is, and so does the handler.
        let result = unsafe { register(run_loop.raw(), handler.raw().cast(), EVERY) };
        // One that refuses is not told that it is over.
        (result == abi::OK).then(|| Self { run_loop, handler })
    }
}

impl Drop for Calls {
    fn drop(&mut self) {
        if let Some(unregister) = self.run_loop.table().and_then(|table| table.unregister_timer) {
            // SAFETY: as above.
            unsafe { unregister(self.run_loop.raw(), self.handler.raw().cast()) };
        }
    }
}

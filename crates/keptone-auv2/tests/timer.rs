// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The timer by which an instance has the main thread do what waits for it (docs/DESIGN.md §7.2), by a
//! program without a harness, which has that thread to itself: on macOS the loop that turns the timer is
//! the main thread's.

mod simulator;

#[cfg(target_os = "macos")]
#[path = "timer/macos.rs"]
mod macos;

use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use core::ptr;

use keptone_auv2::abi::{self, AudioUnit, PropertyListener, property};
#[cfg(not(target_os = "macos"))]
use keptone_auv2::foundation::turn;
use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;
use keptone_model::state::State;
use keptone_model::syx::{self, Channel, Export};
#[cfg(target_os = "macos")]
use macos::turn;
use simulator::Host;

thread_local! {
    /// A host whose instance is to go as a listener is called, and how often one was called after it.
    static LEAVING: RefCell<Option<Host>> = const { RefCell::new(None) };
    static AFTER: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "C" fn leaves(_: *mut c_void, _: AudioUnit, _: u32, _: u32, _: u32) {
    drop(LEAVING.take());
}

unsafe extern "C" fn hears_after(_: *mut c_void, _: AudioUnit, _: u32, _: u32, _: u32) {
    AFTER.set(AFTER.get() + 1);
}

fn main() {
    let level = PartParameter::of_name("voice.op1.output_level").expect("a parameter");
    let id = Parameter::Part(0, level).id().bits();
    let mut state = State::new();
    assert!(state.parts_mut()[0].set_value(level, 42.0));
    let voice = &state.parts()[0].patch.voice;
    let (dump, _) = syx::write_voice(voice, Channel::new(0).expect("a channel"), Export::default());
    let host = Host::new();
    let other = Host::new();
    for host in [&host, &other] {
        assert_eq!(host.activate(48_000.0), Ok(()));
        turn();
        host.told_values();
    }
    host.sysex(&dump).expect("room");
    host.block(64);
    assert_eq!((host.told_values(), host.value(id)), (vec![], Ok(42.0)));
    turn();
    assert_eq!(
        (host.told_values(), host.value(id)),
        (vec![abi::ANY_PARAMETER], Ok(42.0))
    );
    // Once, and of the instance alone with which something is.
    turn();
    assert_eq!((host.told_values(), other.told_values()), (vec![], vec![]));
    // An instance that has gone has nothing done, while the others go on.
    host.sysex(&dump).expect("room");
    drop(host);
    other.sysex(&dump).expect("room");
    other.block(64);
    turn();
    assert_eq!(other.told_values(), [abi::ANY_PARAMETER]);
    // One that a listener has go tells nobody of anything from then on, though the call goes on in which it
    // was told.
    let listeners: [PropertyListener; 2] = [leaves, hears_after];
    for call in listeners {
        assert_eq!(other.listen_by(property::CLASS_INFO, call, ptr::null_mut()), Ok(()));
    }
    other.sysex(&dump).expect("room");
    other.block(64);
    LEAVING.set(Some(other));
    turn();
    assert!(LEAVING.take().is_none());
    assert_eq!(AFTER.get(), 0);
}

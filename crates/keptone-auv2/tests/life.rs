// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance's whole life through an Audio Unit's binary interface (docs/DESIGN.md §7.2): once it has
//! gone, the process has the bytes that it had before, by the count of the test's allocator, whatever the
//! instance was given and whatever it left unread; and one whose settings ask for more memory than there
//! is is not made ready, and never asks for it.

mod simulator;

use std::sync::{Mutex, PoisonError};

use keptone_host::parameters::Parameter;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::syx::{self, Channel, Export, Requested};
use simulator::{Host, MOST, held, largest, line};

/// Held by a test that counts what the process allocates, and so runs alone.
static ALONE: Mutex<()> = Mutex::new(());

#[test]
fn an_instance_gives_back_all_that_it_took() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let channel = Channel::new(0).expect("a channel");
    let mut state = State::new();
    let patch = state.parts()[0].patch.clone();
    let (dump, _) = syx::write_voice(&patch.voice, channel, Export::default());
    let request = syx::write_request(channel, Requested::Voice);
    state.memory = vec![Stored::new(patch); 40];
    let text = state::write(&state);
    let gain = Parameter::Gain.id().bits();
    let life = || {
        let host = Host::new();
        host.take(&text);
        assert_eq!(host.activate(48_000.0), Ok(()));
        for ready in [true, false] {
            assert_eq!(host.notify(ready), Ok(()));
        }
        host.midi([0x90, 60, 100], 0).expect("room");
        host.midi([0xc0, 3, 0], 9).expect("room");
        host.sysex(&dump).expect("room");
        host.sysex(&request).expect("room");
        host.schedule(&[line(gain, 0, 100, [0.5, 1.0])]).expect("room");
        let block = host.block(3000);
        assert!(block.channels[0].iter().any(|x| x.abs() > 0.01));
        // The names and the texts of parameters, which the host lets go of.
        for id in host.parameters() {
            host.parameter(id).expect("a parameter");
        }
        // An answer that no render takes, a state that waits for one, and a message that is not read
        // before the instance goes.
        host.attend();
        host.take(&text);
        host.sysex(&request).expect("room");
        host.block(64);
        host.save();
        host.take(&text);
        host.sysex(&dump).expect("room");
        host.move_at(gain, 0.25, 7).expect("a parameter");
        host.uninitialize();
        // One that goes while it is ready.
        assert_eq!(host.initialize(), Ok(()));
        host.midi([0x90, 60, 100], 0).expect("room");
    };
    // What the process makes once, the first life makes.
    life();
    let before = held();
    for _ in 0..3 {
        life();
        assert_eq!(held(), before);
    }
}

#[test]
fn what_is_more_than_there_is_is_not_asked_for() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let own = state::write(&State::new());
    for (name, count) in [("voice.count", 1 << 30), ("syx.report_bytes", 1 << 50)] {
        let mut state = State::new();
        let setting = settings::number_of(name).expect("a setting");
        assert!(state.set_setting(setting, Value::Integer(count)), "{name}");
        let host = Host::new();
        host.take(&state::write(&state));
        assert!(host.activate(48_000.0).is_err(), "{name}");
        // Another system would have granted it, and ended the host as it was written.
        assert!(largest() < MOST, "{name}: {} bytes", largest());
        // With what there is room for it plays.
        host.take(&own);
        assert_eq!(host.activate(48_000.0), Ok(()), "{name}");
    }
    // Renders of more frames than there is room for, where the host gives none.
    let host = Host::new();
    assert_eq!(host.prepare(48_000.0, u32::MAX), Ok(()));
    assert!(host.initialize().is_err());
    assert!(largest() < MOST, "{} bytes", largest());
    assert_eq!(host.activate(48_000.0), Ok(()));
}

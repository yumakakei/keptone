// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance's whole life through VST3's binary interface (docs/DESIGN.md §7.2): once it has gone, the
//! process has the bytes that it had before, by the count of the test's allocator, whatever the instance
//! was given and whatever it left unread; and one whose settings ask for more memory than there is is
//! not made active, and never asks for it.

mod simulator;

use std::sync::{Mutex, PoisonError};

use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::syx::{self, Channel, Export, Requested};
use simulator::{Event, Host, MOST, curve, held, largest};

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
    let life = || {
        let host = Host::new();
        host.take(&text);
        assert!(host.activate(48_000.0));
        let events = [
            Event::on(0, 1, [0, 60], 1.0),
            Event::sysex(10, &dump),
            Event::sysex(20, &request),
        ];
        // A program is selected, whose voice the memory has.
        let program = curve(1 << 18 | 0x82, &[(1, 3.0 / 127.0)]);
        let block = host.block(&[program], &events, 3000);
        assert!(block.channels[0].iter().any(|x| x.abs() > 0.01));
        // An answer that no block takes, a state that waits for one, and a message that is not read
        // before the instance goes.
        assert!(host.attend(&block));
        host.take(&text);
        host.block(&[], &[Event::sysex(0, &request)], 64);
        assert!(host.save(4096, usize::MAX).is_some());
        host.take(&text);
        host.deactivate();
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
    for (name, count) in [("voice.count", 1 << 30), ("syx.report_bytes", 1 << 50)] {
        let mut state = State::new();
        let setting = settings::number_of(name).expect("a setting");
        assert!(state.set_setting(setting, Value::Integer(count)), "{name}");
        let host = Host::new();
        host.take(&state::write(&state));
        assert!(!host.activate(48_000.0), "{name}");
        // Another system would have granted it, and ended the host as it was written.
        assert!(largest() < MOST, "{name}: {} bytes", largest());
        // With what there is room for it plays.
        host.take(&state::write(&State::new()));
        assert!(host.activate(48_000.0), "{name}");
        host.deactivate();
    }
}

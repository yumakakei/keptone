// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance's whole life through CLAP's binary interface (docs/DESIGN.md §7.1): once it has
//! gone, the process has the bytes that it had before, by the count of the test's allocator,
//! whatever the instance was given and whatever it left unread.

mod simulator;

use keptone_clap::abi;
use keptone_model::state::{self, State, Stored};
use keptone_model::syx::{self, Channel, Export, Requested};
use simulator::{Event, Simulator, held};

#[test]
fn an_instance_gives_back_all_that_it_took() {
    let channel = Channel::new(0).expect("a channel");
    let mut state = State::new();
    let patch = state.parts()[0].patch.clone();
    let (dump, _) = syx::write_voice(&patch.voice, channel, Export::default());
    let request = syx::write_request(channel, Requested::Voice);
    state.memory = vec![Stored::new(patch); 40];
    let text = state::write(&state);
    let life = || {
        let host = Simulator::new();
        assert!(host.load(text.as_bytes(), 4096, usize::MAX));
        assert!(host.activate(48_000.0));
        let events = [
            Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 60], 1.0),
            Event::sysex(10, &dump),
            Event::sysex(20, &request),
        ];
        assert!(host.block(&events, 3000).channels[0].iter().any(|x| x.abs() > 0.01));
        // An answer that no block takes, a state that waits for one, and a message that is not
        // read before the instance goes.
        assert!(host.attend());
        assert!(host.load(text.as_bytes(), 4096, usize::MAX));
        host.block(&[Event::sysex(0, &request)], 64);
        assert!(host.save(4096, usize::MAX).is_some());
        assert!(host.load(text.as_bytes(), 4096, usize::MAX));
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

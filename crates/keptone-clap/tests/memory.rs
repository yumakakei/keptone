// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a preparation counts of the memory that it takes (docs/DESIGN.md §5,
//! `keptone_math::room`), by which one that needs more than there is is refused, against the bytes
//! that the test's allocator gives it: for settings that each make another part of an engine
//! large. What is more than the system has is never asked of it.

mod simulator;

use std::sync::{Mutex, PoisonError};

use keptone_engine::engine::Engine;
use keptone_math::room;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::state::{self, State};
use simulator::{MOST, Simulator, held, largest};

/// Held by a test that counts what the process allocates, and so runs alone.
static ALONE: Mutex<()> = Mutex::new(());

#[test]
fn what_is_more_than_there_is_is_not_asked_for() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    for (name, count) in [("voice.count", 1 << 30), ("syx.report_bytes", 1 << 50)] {
        let mut state = State::new();
        let setting = settings::number_of(name).expect("a setting");
        assert!(state.set_setting(setting, Value::Integer(count)), "{name}");
        let host = Simulator::new();
        assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
        assert!(!host.activate(48_000.0), "{name}");
        // Another system would have granted it, and ended the host as it was written.
        assert!(largest() < MOST, "{name}: {} bytes", largest());
    }
}

#[test]
fn a_preparation_counts_what_it_takes() {
    // More than any of them asks for.
    const BOUND: u64 = 1 << 40;
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    // One table for all of them, which only the first to ask for it makes.
    let parts = [Part::initial(true)];
    let first = Engine::new(&Settings::new(), 48_000.0, &parts).expect("an engine");
    let cases: [&[(&str, Value)]; 7] = [
        &[],
        &[("voice.count", Value::Integer(100)), ("part.count", Value::Integer(5))],
        &[("osc.max_pieces", Value::Integer(20_000))],
        &[("feedback.max_substeps", Value::Integer(30_000))],
        &[("output.discontinuity_reach", Value::Integer(300_000))],
        &[
            ("resample.filter", Value::Choice(1)),
            ("engine.oversampling", Value::Integer(64)),
        ],
        &[("feedback.series_beta_max", Value::Number(0.0))],
    ];
    for changes in cases {
        let mut settings = Settings::new();
        for &(name, value) in changes {
            assert!(
                settings.set(settings::number_of(name).expect("a setting"), value),
                "{name}"
            );
        }
        let before = held();
        let (engine, left) = room::within(Some(BOUND), || {
            let engine = Engine::new(&settings, 48_000.0, &parts).expect("an engine");
            (engine, room::left().expect("a bound"))
        });
        let taken = u32::try_from(held() - before).expect("some megabytes");
        let counted = u32::try_from(BOUND - left).expect("some megabytes");
        // What it gave back on its way is counted, and a few names and lists are not.
        let share = f64::from(counted) / f64::from(taken);
        assert!(
            (0.97..1.5).contains(&share),
            "{changes:?}: {counted} counted of {taken}"
        );
        drop(engine);
    }
    drop(first);
}

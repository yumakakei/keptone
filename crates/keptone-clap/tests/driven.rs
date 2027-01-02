// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An editor that a user drives in any way while the plugin sounds (docs/UI.md §8), on Linux, on X11: whatever is done to it
//! holds nothing on the audio thread, which the tests' allocator sees, and in a build for it the sanitizer of real-time
//! contexts (ci/sanitizers.sh).
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod host;
mod simulator;

use core::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use host::{Host, Test, pointer};
use keptone_clap::abi;
use keptone_engine::random;
use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;
use simulator::{Event, Gui, Simulator};

/// A motion, a press and a release by the numbers of X11's events.
const MOTION: u8 = 6;
const PRESS: u8 = 4;
const RELEASE: u8 = 5;

/// The keys of an Escape, a 1, a 5, an Enter and the arrow up.
const KEYS: [u8; 5] = [9, 10, 14, 36, 111];

/// Renders blocks with notes and values of the host's in them until it is over, and says how many values of the user's the
/// host has heard of.
fn render(plugin: &Simulator, is_over: &AtomicBool) -> usize {
    let level = Parameter::Part(0, PartParameter::of_name("voice.op1.output_level").unwrap());
    let mut moved = 0;
    for block in 0u32.. {
        if is_over.load(Ordering::Relaxed) {
            break;
        }
        let note = |kind| vec![Event::note(kind, 5, 1, [0, 57], 0.8)];
        let events = match block % 40 {
            0 => note(abi::EVENT_NOTE_ON),
            20 => note(abi::EVENT_NOTE_OFF),
            30 => vec![Event::value(9, level.id().bits(), f64::from(block % 99))],
            _ => Vec::new(),
        };
        let rendered = plugin.block(&events, 256);
        assert!(rendered.channels.iter().flatten().all(|sample| sample.is_finite()));
        moved += rendered
            .sent
            .iter()
            .filter(|event| matches!(event, Event::Value(_)))
            .count();
    }
    moved
}

/// Does something of what a user does: the pointer goes somewhere, mostly to the inspector, where the values are, and turns
/// a wheel, pulls what is there or clicks on it; or a key is struck.
fn act(host: &Host, user: Test, below: &mut impl FnMut(i16) -> i16) {
    let from = if below(3) == 0 { [0, 0] } else { [870, 60] };
    let at = [from[0] + below(330), from[1] + below(550)];
    host.input(&user, MOTION, 0, at);
    match below(6) {
        0 => {
            // The wheel's two ways are the fourth and the fifth button.
            let wheel = if below(2) == 0 { 4 } else { 5 };
            host.input(&user, PRESS, wheel, at);
            host.input(&user, RELEASE, wheel, at);
        }
        1 => host.strike(user, &[KEYS[usize::try_from(below(5)).unwrap()]]),
        _ => {
            host.input(&user, PRESS, 1, at);
            for _ in 0..below(6) {
                host.input(&user, MOTION, 0, [at[0] + below(60) - 30, at[1] + below(60) - 30]);
                std::thread::sleep(Duration::from_millis(2));
            }
            host.input(&user, RELEASE, 1, at);
        }
    }
}

#[test]
fn the_sound_goes_on_whatever_a_user_does() {
    let Some(host) = Host::new([1_200, 760]) else { return };
    let Some(user) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(plugin.activate(48_000.0));
    assert!(gui.create(Some(abi::WINDOW_API_X11), false));
    assert!(gui.set_parent(abi::WINDOW_API_X11, pointer(host.window)) && gui.show());
    let is_over = AtomicBool::new(false);
    let moved = std::thread::scope(|scope| {
        let audio = scope.spawn(|| render(&plugin, &is_over));
        let (begin, mut count) = (Instant::now(), 0);
        let mut below = |most: i16| {
            count += 1;
            i16::try_from(random::value(7, count) % u64::try_from(most).unwrap()).unwrap()
        };
        while begin.elapsed() < Duration::from_secs(3) && !audio.is_finished() {
            act(&host, user, &mut below);
            plugin.attend();
            std::thread::sleep(Duration::from_millis(2));
        }
        is_over.store(true, Ordering::Relaxed);
        audio.join().unwrap()
    });
    // What was done went to the sound, through which the host hears of it.
    assert!(moved > 20, "{moved}");
    gui.destroy();
    plugin.deactivate();
}

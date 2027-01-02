// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Whose the keys are for which the editor has no use, in a window within a host's on X11 (docs/DESIGN.md §8.1): the
//! host is handed them by CLAP's draft where it takes them, and its window is sent them where it does not.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod host;
mod simulator;

use core::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use host::{Host, Test, pointer};
use keptone_clap::abi;
use simulator::{Gui, Seen, Simulator};

/// The space bar and others, by the numbers that they have on every keyboard.
const SPACE: u8 = 65;
const ONE: u8 = 10;
const ENTER: u8 = 36;
const A: u8 = 38;

/// Clicks at a place, and waits until the editor has the keyboard for what is written there; false where nothing can do
/// what a user does.
fn is_open(host: &Host, own: u32, at: [i16; 2]) -> bool {
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(20) {
        if !host.click(own, at) {
            return false;
        }
        // A second click would lie in what the first one has opened, and is for one that has come to nothing.
        let clicked = Instant::now();
        while clicked.elapsed() < Duration::from_secs(4) {
            if host.focus() == own {
                host.heard_of(&[2, 3]);
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    panic!("no click opens it");
}

#[test]
fn the_space_bar_is_the_hosts_while_a_value_is_written() {
    let Some(host) = Host::new([1_200, 760]) else { return };
    let Some(test) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    for takes in [false, true] {
        plugin.seen.takes_keys.store(takes, Ordering::Relaxed);
        assert!(gui.create(Some(abi::WINDOW_API_X11), false));
        assert!(gui.set_parent(abi::WINDOW_API_X11, pointer(host.window)) && gui.show());
        let own = host.children(host.window)[0];
        host.take_focus();
        // A click on a value opens its popover, for which the editor has the keyboard.
        if !is_open(&host, own, [950, 218]) {
            return;
        }
        host.strike(test, &[SPACE]);
        let (mut handed, mut sent) = (Vec::new(), Vec::new());
        let begin = Instant::now();
        while handed.len() + sent.len() < 2 {
            assert!(begin.elapsed() < Duration::from_secs(5), "{handed:?} {sent:?}");
            plugin.attend();
            handed.extend(Seen::list(&plugin.seen.keys).iter().map(|key| [key.keycode, key.state]));
            sent.extend(host.heard_of(&[2, 3]).iter().map(|event| [event[0], event[1]]));
        }
        let space = u32::from(SPACE);
        if takes {
            assert_eq!((handed, sent), (vec![[space, 1], [space, 0]], vec![]));
        } else {
            // The highest bit says that a program has sent it.
            assert_eq!((handed, sent), (vec![], vec![[0x82, SPACE], [0x83, SPACE]]));
        }
        gui.destroy();
    }
}

#[test]
fn a_name_has_the_space_bar_and_the_host_saves_it() {
    let Some(host) = Host::new([1_200, 760]) else { return };
    let Some(test) = Test::load() else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(abi::WINDOW_API_X11), false));
    assert!(gui.set_parent(abi::WINDOW_API_X11, pointer(host.window)) && gui.show());
    let own = host.children(host.window)[0];
    host.take_focus();
    if !is_open(&host, own, [300, 25]) {
        return;
    }
    host.strike(test, &[A, SPACE, ONE, ENTER]);
    let begin = Instant::now();
    while host.focus() != host.window || plugin.seen.changes.load(Ordering::Relaxed) == 0 {
        assert!(begin.elapsed() < Duration::from_secs(5));
        plugin.attend();
    }
    let state = plugin.save(4_096, usize::MAX).expect("a state");
    assert!(
        String::from_utf8(state)
            .expect("a text")
            .contains("\"voice.name\": \"a 1\"")
    );
    // No key has been pressed for the host, which may have the keyboard again by the time at which the last one is let go.
    let heard = host.heard_of(&[2, 3]);
    let heard: Vec<[u8; 2]> = heard.iter().map(|event| [event[0] & 0x7f, event[1]]).collect();
    assert!(heard.iter().all(|event| *event == [3, ENTER]), "{heard:?}");
    gui.destroy();
}

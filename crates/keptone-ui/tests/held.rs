// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! Themes and the display's grid (docs/UI.md §2.5, §6b).
//! An editor as its plugin's host has it (docs/DESIGN.md §8.1), its windows on the tests' own
//! compositors: the size that it keeps, and the word that its window has closed.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/compositor/mod.rs"]
mod compositor;

use compositor::{ALL, Compositor, Say};
use keptone_host::plugin::Plugin;
use keptone_host::view::Last;
use keptone_platform::{System, Window};
use keptone_ui::held::Held;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Opens an editor on a compositor, and gives what hears that its window has closed.
fn open(held: &mut Held, plugin: &Plugin, compositor: &Compositor) -> Receiver<()> {
    let ((sent, closed), socket, size) = (channel(), compositor.socket.clone(), held.size());
    let window = move || Window::on_wayland(Some(&socket), "", size);
    // Not everybody listens.
    let tell = move || {
        let _ = sent.send(());
    };
    assert!(held.open_by(window, plugin.view().unwrap(), tell));
    assert!(held.is_open());
    closed
}

/// Waits for the size of an editor, by its host and by the picture that its compositor has.
fn wait_for(held: &Held, compositor: &Compositor, size: [u32; 2]) {
    let begin = Instant::now();
    while held.size() != size {
        assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", held.size());
    }
    compositor.wait_for("a picture of that size", |seen| seen.shown.size == size);
}

#[test]
fn a_floating_editor_has_the_size_that_its_user_gives_it() {
    let (plugin, mut held) = (
        Plugin::new(),
        Held::new(System::Wayland, true, &Last::default()).unwrap(),
    );
    assert_eq!(
        (held.size(), held.is_open(), held.is_floating()),
        ([1_200, 760], false, true)
    );
    // Its scale is its compositor's.
    assert_eq!(held.rescale(2.0), None);
    let first = Compositor::new(ALL);
    let closed = open(&mut held, &plugin, &first);
    wait_for(&held, &first, [1_200, 760]);
    first.say(Say::Configure(1_000, 700));
    wait_for(&held, &first, [1_000, 700]);
    // The next one is as large as the last.
    held.close();
    assert_eq!((held.size(), held.is_open()), ([1_000, 700], false));
    assert!(!held.has_closed() && closed.try_recv().is_err());
    let second = Compositor::new(ALL);
    let closed = open(&mut held, &plugin, &second);
    wait_for(&held, &second, [1_000, 700]);
    // Its user closes it, of which the host hears once.
    second.say(Say::Close);
    closed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(held.has_closed() && !held.has_closed() && !held.is_open());
}

#[test]
fn an_editor_within_a_window_has_the_size_that_its_host_gives_it() {
    let (plugin, mut held) = (Plugin::new(), Held::new(System::X11, false, &Last::default()).unwrap());
    // The desktop's scale before the host's.
    let wide = 1_200.0 * System::X11.scale().unwrap();
    assert!((f64::from(held.size()[0]) - wide).abs() <= 0.5 && !held.is_floating());
    assert!(held.rescale(1.0).is_some() && held.resize([1_200, 760]));
    assert_eq!(held.rescale(1.5), Some([1_800, 1_140]));
    assert_eq!(held.size(), [1_200, 760]);
    assert_eq!(held.adjusted([1, 5_000]), [1_320, 5_000]);
    assert!(held.resize([900, 600]) && !held.resize([0, 5]) && !held.resize([5, 0]));
    let compositor = Compositor::new(ALL);
    open(&mut held, &plugin, &compositor);
    wait_for(&held, &compositor, [900, 600]);
    // Whatever its window says of itself.
    compositor.say(Say::Configure(500, 400));
    compositor.wait_for("another picture", |seen| seen.shown.size == [500, 400]);
    assert_eq!(held.size(), [900, 600]);
    assert_eq!(held.rescale(3.0), Some([1_800, 1_200]));
    assert_eq!((held.size(), held.adjusted([1, 1])), ([900, 600], [2_640, 1_680]));
    held.close();
    assert_eq!(held.size(), [900, 600]);
}

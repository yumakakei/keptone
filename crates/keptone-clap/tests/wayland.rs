// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The editor as a floating window on Wayland, by what CLAP has as drafts for that \[CLAP-WAYLAND-DRAFT\]
//! (docs/DESIGN.md §8.1): above the host's window, and brought to the front.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/compositor/mod.rs"]
mod compositor;
mod simulator;

use core::ffi::{CStr, c_char};
use core::ptr;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use compositor::{ALL, Compositor, MAP, Say};
use keptone_clap::abi;
use simulator::{Gui, Seen, Simulator};

/// One test at a time, as one thread draws every editor of the process, and there is one environment.
static ALONE: Mutex<()> = Mutex::new(());

const API: &CStr = abi::WINDOW_API_WAYLAND;

/// The compositor that the environment names from here on.
fn desktop(has: &'static [(&'static str, u32)]) -> Compositor {
    let compositor = Compositor::new(has);
    let socket = OsStr::from_bytes(compositor.socket.to_bytes());
    // SAFETY: nobody else in this process looks at the environment now: no editor is open, and there is one test at a
    // time.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", socket) };
    compositor
}

/// Both of the drafts, called as a host calls them.
struct Drafts<'a> {
    gui: Gui<'a>,
    foreign: abi::PluginGuiXdgForeignV2,
    activation: abi::PluginGuiXdgActivationV1,
}

impl<'a> Drafts<'a> {
    fn of(plugin: &'a Simulator) -> Self {
        // SAFETY: the type of that identifier.
        let foreign = unsafe { plugin.extension(abi::EXT_GUI_XDG_FOREIGN_V2) };
        // SAFETY: as above.
        let activation = unsafe { plugin.extension(abi::EXT_GUI_XDG_ACTIVATION_V1) };
        Self {
            gui: Gui::of(plugin),
            foreign: foreign.expect("the first draft"),
            activation: activation.expect("the second one"),
        }
    }

    fn lie_above(&self, handle: Option<&CStr>) -> bool {
        let handle: *const c_char = handle.map_or(ptr::null(), CStr::as_ptr);
        // SAFETY: the plugin's function, with the plugin and a string that ends, or null.
        unsafe { self.foreign.set_transient.unwrap()(self.gui.raw(), handle) }
    }

    fn come_forward(&self, token: Option<&CStr>) {
        let token: *const c_char = token.map_or(ptr::null(), CStr::as_ptr);
        // SAFETY: as above.
        unsafe { self.activation.set_activation_token.unwrap()(self.gui.raw(), token) };
    }
}

/// Waits until a compositor has put the window above these, one after another, and has been asked to bring it to the
/// front by these words, each once there had been so many pictures at the least.
fn told(compositor: &Compositor, above: &[Option<&str>], forward: &[(&str, u32)]) {
    compositor.wait_for("both", |seen| {
        let own: Vec<_> = seen.above.iter().map(Option::as_deref).collect();
        let words: Vec<_> = seen.forward.iter().map(|(word, _)| word.as_str()).collect();
        let is_so = own == above && words == forward.iter().map(|(word, _)| *word).collect::<Vec<_>>();
        // Never before anything is to be seen.
        is_so
            && (seen.forward.iter().zip(forward)).all(|((_, count), (_, least))| {
                assert!(count >= least);
                true
            })
    });
}

#[test]
fn a_floating_editor_lies_above_the_hosts_window_and_comes_to_the_front() {
    let _alone = ALONE.lock();
    let plugin = Simulator::new();
    let drafts = Drafts::of(&plugin);
    let compositor = desktop(ALL);
    assert!(drafts.gui.create(Some(API), true));
    assert!(drafts.lie_above(Some(c"a track")));
    drafts.gui.suggest(c"Keptone");
    drafts.come_forward(Some(c"a click"));
    drafts.come_forward(None);
    assert!(drafts.gui.show());
    told(&compositor, &[Some("a track")], &[("a click", 1)]);
    compositor.look(|seen| assert_eq!(seen.title, "Keptone"));
    // As it is there: another window of the host's, none, and the front once more.
    assert!(drafts.lie_above(Some(c"the mixer")));
    drafts.come_forward(Some(c"a key"));
    let mut above = vec![Some("a track"), None, Some("the mixer")];
    let forward = [("a click", 1), ("a key", 1)];
    told(&compositor, &above, &forward);
    assert!(drafts.lie_above(None));
    above.push(None);
    told(&compositor, &above, &forward);
    assert!(drafts.lie_above(Some(c"the mixer")));
    // It lies above the same one whenever it is shown again, and has no word for the front any more.
    for is_last in [false, true] {
        assert!(drafts.gui.hide());
        compositor.wait_for("its end", |seen| seen.ended);
        assert!(drafts.gui.show());
        compositor.wait_for("a picture", |seen| !seen.ended && seen.shown.count > 0);
        told(&compositor, &[Some("the mixer")], &[]);
        // What it says after that picture comes after all that goes with it.
        if is_last {
            assert!(drafts.lie_above(Some(c"the mixer")));
            told(&compositor, &[Some("the mixer"), None, Some("the mixer")], &[]);
        }
    }
    // Its user closes it, and it is shown again above no window.
    compositor.say(Say::Close);
    compositor.wait_for("its end", |seen| seen.ended);
    while Seen::list(&plugin.seen.closed).is_empty() {
        plugin.attend();
    }
    assert!(drafts.lie_above(Some(c"another track")) && drafts.gui.show());
    told(&compositor, &[Some("another track")], &[]);
    drafts.gui.destroy();
    compositor.wait_for("its end", |seen| seen.ended);
}

#[test]
fn a_host_is_handed_the_keys_that_the_editor_has_no_use_for() {
    /// The space bar and `a`, by Linux' numbers.
    const SPACE: u32 = 57;
    const A: u32 = 30;
    let _alone = ALONE.lock();
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    let key = |keycode, keysym, modifiers, state| abi::XkbKeyEvent {
        keycode,
        keysym,
        modifiers,
        state,
    };
    let space = |state| key(SPACE + 8, 0x20, 0, state);
    // The host hears of them as it calls the plugin on the main thread, for which it has been asked.
    let handed = |count: usize| {
        let (begin, mut keys) = (Instant::now(), Vec::new());
        while keys.len() < count {
            assert!(begin.elapsed() < Duration::from_secs(5), "{keys:?}");
            plugin.attend();
            keys.extend(Seen::list(&plugin.seen.keys));
        }
        keys
    };
    for takes in [true, false] {
        plugin.seen.takes_keys.store(takes, Ordering::Relaxed);
        let compositor = desktop(ALL);
        assert!(gui.create(Some(API), true) && gui.show());
        compositor.wait_for("a picture", |seen| seen.shown.count > 0);
        let says = |all: &[Say]| {
            static SERIAL: AtomicU32 = AtomicU32::new(1);
            let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
            for what in all.iter().chain([&Say::Ping(serial)]) {
                compositor.say(*what);
            }
            compositor.wait_for("an answer", |seen| seen.answered.last() == Some(&serial));
        };
        says(&[Say::Seat(3)]);
        says(&[Say::Map(1, MAP), Say::Focus(true)]);
        says(&[Say::Key(SPACE, true), Say::Key(SPACE, false)]);
        // With what is held: Shift, Control, Alt and the system's own key, each by its bit, and with all of them.
        for bits in [1, 4, 8, 64, 77] {
            says(&[Say::Modifiers(bits), Say::Key(A, true), Say::Key(A, false)]);
        }
        if takes {
            let mut expected = vec![space(1), space(0)];
            for (symbol, modifiers) in [(0x41, 1), (0x61, 2), (0x61, 4), (0x61, 8), (0x41, 15)] {
                expected.extend([1, 0].map(|state| key(A + 8, symbol, modifiers, state)));
            }
            assert_eq!(handed(12), expected);
            // One that is held goes on, and is let go as the editor goes, for which the key itself may have been.
            says(&[Say::Modifiers(0), Say::Repeat(1_000, 5), Say::Key(SPACE, true)]);
            assert_eq!(handed(3)[..2], [space(1), space(2)]);
            plugin.seen.destroys.store(gui.raw().cast_mut(), Ordering::Relaxed);
            assert_eq!(handed(1)[0], space(2));
            compositor.wait_for("its end", |seen| seen.ended);
            while handed(1).last() != Some(&space(0)) {}
            plugin.seen.destroys.store(ptr::null_mut(), Ordering::Relaxed);
        } else {
            gui.destroy();
            compositor.wait_for("its end", |seen| seen.ended);
        }
        plugin.attend();
        assert_eq!(Seen::list(&plugin.seen.keys), []);
    }
}

#[test]
fn what_makes_no_sense_is_refused() {
    let _alone = ALONE.lock();
    let plugin = Simulator::new();
    let drafts = Drafts::of(&plugin);
    // Before there is an editor.
    let refuses = || {
        assert!(!drafts.lie_above(Some(c"a track")) && !drafts.lie_above(None));
        drafts.come_forward(Some(c"a click"));
    };
    let compositor = desktop(ALL);
    refuses();
    // Windows of another system's, and within the host's.
    for is_floating in [false, true] {
        assert!(drafts.gui.create(Some(abi::WINDOW_API_X11), is_floating));
        refuses();
        drafts.gui.destroy();
    }
    drop(compositor);
    // A desktop that knows of neither, before there is a window and after.
    let compositor = desktop(&ALL[..8]);
    assert!(drafts.gui.create(Some(API), true));
    drafts.come_forward(Some(c"a click"));
    assert!(drafts.lie_above(None));
    assert!(!drafts.lie_above(Some(c"a track")));
    assert!(drafts.gui.show());
    assert!(!drafts.lie_above(Some(c"a track")) && drafts.lie_above(None));
    drafts.come_forward(Some(c"a click"));
    compositor.wait_for("a picture", |seen| seen.shown.count > 0);
    drafts.gui.destroy();
    compositor.wait_for("its end", |seen| seen.ended);
}

#[test]
fn a_draft_is_known_by_its_version() {
    let _alone = ALONE.lock();
    let plugin = Simulator::new();
    for (name, there) in [
        (c"clap.gui-xdg-foreign-v2/1", true),
        (c"clap.gui-xdg-foreign-v2/2", false),
        (c"clap.gui-xdg-foreign-v2", false),
        (c"clap.gui-xdg-activation-v1/1", true),
        (c"clap.gui-xdg-activation-v1/2", false),
        (c"clap.gui-xdg-activation-v1", false),
    ] {
        // SAFETY: each of the two has one function, of which nothing is made here.
        let table = unsafe { plugin.extension::<abi::PluginGuiXdgForeignV2>(name) };
        assert_eq!(table.is_some(), there);
    }
}

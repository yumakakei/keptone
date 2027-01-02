// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The editor through CLAP's binary interface (docs/DESIGN.md §7.1, §8.1), on a desktop without a
//! screen: within a window of a host's, as a floating window, on Linux on X11 and on Wayland, and what
//! a host may do with it in any order.
#![cfg(any(target_os = "linux", windows))]

#[cfg(target_os = "linux")]
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod host;
#[cfg(windows)]
#[path = "../../keptone-platform/tests/desktop/mod.rs"]
mod host;
mod simulator;
#[path = "../../keptone-ui/tests/user/mod.rs"]
mod user;

use core::ffi::CStr;
use core::ptr;
use core::sync::atomic::Ordering;
use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use host::{Host, NOWHERE, Number, pointer};
use keptone_clap::abi;
use keptone_host::parameters::{Extent, Parameter};
use keptone_model::id::PartParameter;
use simulator::{Event, Gui, Role, Seen, Simulator, held};

/// One test at a time from its first allocation on, as one thread draws every editor of the process, and what that has
/// taken is counted.
static ALONE: Mutex<()> = Mutex::new(());

/// The system in whose windows the editor lies here, and others with the kinds of windows that they have: within the
/// host's, and floating ones.
#[cfg(target_os = "linux")]
const API: &CStr = abi::WINDOW_API_X11;
#[cfg(target_os = "linux")]
const OTHERS: [(&CStr, bool, bool); 3] = [
    (abi::WINDOW_API_WAYLAND, false, true),
    (abi::WINDOW_API_WIN32, false, false),
    (c"cocoa", false, false),
];
#[cfg(windows)]
const API: &CStr = abi::WINDOW_API_WIN32;
#[cfg(windows)]
const OTHERS: [(&CStr, bool, bool); 3] = [
    (abi::WINDOW_API_X11, false, false),
    (abi::WINDOW_API_WAYLAND, false, false),
    (c"cocoa", false, false),
];

/// The ground of the header, what lies below it, and what stands out from everything else, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;
const CANVAS: u32 = 0xff17_130f;
const ACCENT: u32 = 0xff7f_d9b5;

/// The one window within the host's.
fn only(host: &Host) -> Number {
    let children = host.children(host.window);
    let [own] = children.as_slice() else {
        panic!("{children:?}");
    };
    *own
}

/// Waits until the editor has a size and is drawn at it: its header from side to side, which is so many pixels high, and
/// what lies below that.
fn drawn(host: &Host, size: [u16; 2], header: usize) {
    let (own, begin, wide) = (only(host), Instant::now(), usize::from(size[0]));
    while host.size(own) != size {
        assert!(begin.elapsed() < Duration::from_secs(10));
    }
    host.wait_for(own, size, |x, y, pixel| match y {
        1..4 if x < 10 || x + 10 > wide => pixel == PANEL,
        y if x < 10 && (1..header).contains(&y) => pixel == PANEL,
        y if x < 10 && (header + 4..header + 40).contains(&y) => pixel == CANVAS,
        _ => true,
    });
}

/// Over how many rows of the part below the graph the output's line reaches.
fn reach(host: &Host, own: Number, size: [u16; 2]) -> usize {
    let [wide, high] = size.map(usize::from);
    let pixels = host.pixels(own, size);
    let rows = pixels[(high - 100) * wide..].chunks_exact(wide);
    rows.filter(|row| row.contains(&ACCENT)).count()
}

#[test]
fn an_editor_lies_in_a_host_s_window() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([1_900, 1_200]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert_eq!(gui.preferred(), Some((API, false)));
    assert!(gui.create(Some(API), false));
    assert_eq!(gui.size(), Some([1_200, 760]));
    assert!(gui.scale(1.5));
    assert_eq!(gui.size(), Some([1_800, 1_140]));
    // Any size from the least on.
    let any = abi::GuiResizeHints {
        can_resize_horizontally: true,
        can_resize_vertically: true,
        preserve_aspect_ratio: false,
        aspect_ratio_width: 1,
        aspect_ratio_height: 1,
    };
    assert!(gui.can_resize());
    assert_eq!(gui.hints(), Some(any));
    assert_eq!(gui.adjusted([10, 2_000]), Some([1_320, 2_000]));
    assert_eq!(gui.adjusted([2_000, 10]), Some([2_000, 840]));
    assert!(gui.resize([1_400, 900]));
    // Nothing is to be seen before it is shown.
    assert!(gui.set_parent(API, pointer(host.window)));
    assert_eq!(host.children(host.window), []);
    assert!(gui.show());
    drawn(&host, [1_400, 900], 78);
    assert_eq!(gui.size(), Some([1_400, 900]));
    // What a host gives it as it is there.
    assert!(gui.resize([1_500, 950]));
    drawn(&host, [1_500, 950], 78);
    // At another scale it asks the host for the size at which it shows as much, which that may not give.
    assert!(gui.scale(1.0));
    drawn(&host, [1_000, 633], 52);
    assert_eq!(gui.size(), Some([1_000, 633]));
    plugin.seen.refuses.store(true, Ordering::Relaxed);
    assert!(gui.scale(2.0));
    assert_eq!(gui.size(), Some([1_000, 633]));
    assert_eq!(gui.adjusted([1, 1]), Some([1_760, 1_120]));
    assert!(gui.scale(1.0));
    let sizes = Seen::list(&plugin.seen.sizes);
    assert_eq!(sizes, [[1_000, 633], [2_000, 1_266], [500, 317]]);
    // Hidden, it is not there, whatever window it is given, and then as it was, and one window however often it is shown.
    assert!(gui.hide() && gui.set_parent(API, pointer(host.window)));
    assert_eq!(host.children(host.window), []);
    assert!(gui.show());
    drawn(&host, [1_000, 633], 52);
    let own = only(&host);
    assert!(gui.show());
    assert_eq!(only(&host), own);
    // Out of one window and into another.
    assert!(gui.set_parent(API, pointer(host.root)));
    assert_eq!(host.children(host.window), []);
    assert!(gui.set_parent(API, pointer(host.window)));
    drawn(&host, [1_000, 633], 52);
    gui.destroy();
    assert_eq!(host.children(host.window), []);
    // The next one is as large, in a window that comes after the word to show it.
    assert!(gui.create(Some(API), false));
    assert!(gui.show());
    assert!(gui.set_parent(API, pointer(host.window)));
    drawn(&host, [1_000, 633], 52);
    // An instance that goes takes its editor along.
    drop(plugin);
    assert_eq!(host.children(host.window), []);
}

#[test]
fn another_scale_of_the_user_s_asks_the_host_for_another_size() {
    let _alone = ALONE.lock();
    let Some(folder) = user::folder("another_scale_of_the_user_s_asks_the_host_for_another_size") else {
        return;
    };
    let Some(host) = Host::new([1_900, 1_200]) else { return };
    let plugins = [(); 4].map(|()| Simulator::new());
    let [first, second, floating, last] = plugins.each_ref().map(Gui::of);
    // An instance's first editor is as large as any was that closed last.
    user::set(&folder, r#"{"ui.size": [1000, 640]}"#);
    assert!(first.create(Some(API), false) && floating.create(Some(API), true));
    assert_eq!(
        (first.size(), first.adjusted([1, 1])),
        (Some([1_000, 640]), Some([880, 560]))
    );
    assert!(first.set_parent(API, pointer(host.window)) && first.show());
    drawn(&host, [1_000, 640], 52);
    assert!(floating.show());
    let begin = Instant::now();
    let wait_for = |is_so: &dyn Fn() -> bool| {
        while !is_so() {
            // On Windows a window hears of its size on this thread.
            host::pump();
            assert!(begin.elapsed() < Duration::from_secs(10));
        }
    };
    wait_for(&|| floating.size() == Some([1_000, 640]));
    // As the next one opens the user has set another scale, by which those that are open are drawn from then on as well: a
    // smaller one, as a window of its own may be no larger than the screen that a system has.
    let calls = |place: usize| plugins[place].seen.callbacks.load(Ordering::Relaxed);
    for plugin in &plugins {
        Seen::taken(&plugin.seen.callbacks);
    }
    user::set(&folder, r#"{"ui.size": [1000, 640], "ui.scale": 0.75}"#);
    assert!(second.create(Some(API), false));
    assert_eq!(
        (second.size(), second.adjusted([1, 1])),
        (Some([750, 480]), Some([660, 420]))
    );
    assert!(second.set_parent(API, pointer(host.root)) && second.show());
    wait_for(&|| calls(0) > 0 && calls(2) > 0);
    assert!(plugins[0].attend() && plugins[2].attend());
    assert_eq!(first.size(), Some([750, 480]));
    // One within a window asks its host for that, and a floating one takes it.
    wait_for(&|| floating.size() == Some([750, 480]));
    let asked = plugins.each_ref().map(|plugin| Seen::list(&plugin.seen.sizes));
    assert_eq!(asked, [vec![[750, 480]], vec![], vec![], vec![]]);
    // The others may lie above it.
    floating.destroy();
    second.destroy();
    drawn(&host, [750, 480], 39);
    assert!(first.resize([900, 600]));
    drawn(&host, [900, 600], 39);
    first.destroy();
    let kept = "{\n  \"ui.size\": [1200, 800],\n  \"ui.scale\": 0.75\n}\n";
    assert_eq!(user::settings(&folder), kept);
    // An instance's next one is as large as its last.
    let every = [(&first, [900, 600]), (&second, [750, 480]), (&last, [900, 600])];
    for (gui, size) in every {
        assert!(gui.create(Some(API), false));
        assert_eq!(gui.size(), Some(size));
    }
}

#[test]
fn it_shows_what_the_plugin_does() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([1_200, 760]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(plugin.activate(48_000.0));
    assert!(gui.create(Some(API), false));
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    let own = only(&host);
    drawn(&host, [1_200, 760], 52);
    // A level line, until a note sounds: the host is asked for a call of the main thread, by which it moves.
    plugin.block(&[], 480);
    plugin.attend();
    let begin = Instant::now();
    let wait = |sounds: bool| {
        while (reach(&host, own, [1_200, 760]) > 20) != sounds {
            assert!(begin.elapsed() < Duration::from_secs(20));
            plugin.block(&[], 480);
            plugin.attend();
        }
    };
    wait(false);
    plugin.block(&[Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 57], 1.0)], 480);
    wait(true);
    // Another algorithm, by its parameter: the picture is another.
    let before = host.pixels(own, [1_200, 600]);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    plugin.block(&[Event::value(0, algorithm.id().bits(), 32.0)], 64);
    assert!(plugin.attend());
    let differs = Cell::new(false);
    while !differs.get() {
        assert!(begin.elapsed() < Duration::from_secs(20));
        let now = host.pixels(own, [1_200, 600]);
        differs.set(now[60 * 1_200..] != before[60 * 1_200..]);
    }
    plugin.block(&[Event::note(abi::EVENT_NOTE_OFF, 0, 1, [0, 57], 0.0)], 480);
    wait(false);
    // Once it is hidden or gone the plugin does nothing for it: no value asks for the main thread.
    let calls = |value: f64| {
        Seen::taken(&plugin.seen.callbacks);
        plugin.block(&[], 64);
        plugin.block(&[Event::value(0, algorithm.id().bits(), value)], 64);
        Seen::taken(&plugin.seen.callbacks)
    };
    assert!(calls(1.0) > 0);
    plugin.attend();
    assert!(gui.hide());
    assert_eq!(calls(2.0), 0);
    assert!(gui.show());
    assert!(calls(3.0) > 0);
    gui.destroy();
    assert_eq!(calls(4.0), 0);
    plugin.deactivate();
}

/// What a list of the plugin's events says of a parameter: the beginning of a movement, its values and its end.
fn moved(events: &[Event], id: u32) -> Vec<Option<f64>> {
    let mut moved = Vec::new();
    for event in events {
        let header = event.header();
        assert_eq!((header.time, header.flags), (0, 0), "{event:?}");
        match event {
            Event::Value(value) => moved.push(Some((value.param_id, value.value))),
            Event::Gesture(gesture) => {
                let is_first = header.kind == abi::EVENT_PARAM_GESTURE_BEGIN;
                assert!(is_first == moved.is_empty() && gesture.param_id == id, "{event:?}");
                moved.push(None);
            }
            _ => panic!("{event:?}"),
        }
    }
    let own = |value: (u32, f64)| {
        assert_eq!(value.0, id);
        value.1
    };
    moved.into_iter().map(|value| value.map(own)).collect()
}

#[test]
fn what_a_user_moves_goes_to_the_host_with_its_calls() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([1_200, 760]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(API), false));
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    let own = only(&host);
    drawn(&host, [1_200, 760], 52);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    let id = algorithm.id().bits();
    // What goes to the next algorithm: where the host calls no block it is asked for a flush, on whichever thread it then
    // has that.
    let mut expected = 1.0;
    let mut next = |events: &dyn Fn() -> Vec<Event>| {
        Seen::taken(&plugin.seen.flushes);
        if !host.click(own, [652, 25]) {
            return false;
        }
        let begin = Instant::now();
        while Seen::taken(&plugin.seen.flushes) == 0 {
            // The button's edge says whether the editor knows of the pointer over it.
            let edge = || host.pixels(own, [1_200, 760])[9 * 1_200 + 652];
            assert!(
                begin.elapsed() < Duration::from_secs(5),
                "{expected}, {:?}: {:x}, {}",
                plugin.value(id),
                edge(),
                host.pointed()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        expected += 1.0;
        // Its end comes once the button is let go, which may be after the host's first call.
        let mut told = events();
        while told.len() < 3 {
            assert!(begin.elapsed() < Duration::from_secs(5), "{told:?}");
            std::thread::sleep(Duration::from_millis(1));
            told.extend(events());
        }
        assert_eq!(moved(&told, id), [None, Some(expected), None]);
        assert_eq!(moved(&events(), id), []);
        assert_eq!(plugin.value(id), Some(expected));
        true
    };
    if !next(&|| plugin.flush(&[], Role::Main)) {
        return;
    }
    assert!(plugin.activate(48_000.0));
    next(&|| plugin.block(&[], 480).sent);
    next(&|| plugin.flush(&[], Role::Audio));
    plugin.deactivate();
    next(&|| plugin.flush(&[], Role::Main));
    // What it saves has it before the host has come for it.
    host.click(own, [652, 25]);
    let begin = Instant::now();
    while plugin.value(id) != Some(6.0) {
        assert!(begin.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    gui.destroy();
}

#[test]
fn the_host_shows_its_own_menu_of_a_value() {
    let _alone = ALONE.lock();
    let transpose = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap());
    let id = transpose.id().bits();
    for (scale, size, header, at) in [
        (1.0, [1_200, 760], 52, [950, 218]),
        (1.5, [1_800, 1_140], 78, [1_425, 327]),
    ] {
        let Some(host) = Host::new(size) else { return };
        let plugin = Simulator::new();
        let gui = Gui::of(&plugin);
        assert!(gui.create(Some(API), false) && gui.scale(scale));
        assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
        let own = only(&host);
        drawn(&host, size, header);
        // The menus that it shows after a click there, once it has been asked for one.
        let shown = || {
            if !host.click_right(own, at) {
                return None;
            }
            let begin = Instant::now();
            while Seen::taken(&plugin.seen.asked_for_menus) == 0 {
                assert!(begin.elapsed() < Duration::from_secs(5), "{}", host.pointed());
                host::pump();
                plugin.attend();
                std::thread::sleep(Duration::from_millis(1));
            }
            Some(Seen::list(&plugin.seen.menus))
        };
        let Some(menus) = shown() else { return };
        let there = [(id, at.map(i32::from))];
        assert_eq!(menus, there);
        // None where it has none for the editor.
        plugin.seen.has_no_menu.store(true, Ordering::Relaxed);
        assert_eq!(shown(), Some(vec![]));
        plugin.seen.has_no_menu.store(false, Ordering::Relaxed);
        // While it shows one it may take the editor down.
        let raw = plugin.raw().0.cast_mut();
        plugin.seen.destroys.store(raw, Ordering::Relaxed);
        assert_eq!(shown().unwrap(), there);
        assert_eq!(host.children(host.window), []);
        plugin.seen.destroys.store(ptr::null_mut(), Ordering::Relaxed);
        assert_eq!(plugin.value(id), Some(24.0));
    }
}

/// The button that opens the settings, that of their section of the notes and the parts, and the one there by which there is
/// one more part, each with a place that is of the accent's colour as soon as that can be clicked. They lie there whatever
/// language the desktop speaks, though the last one lies somewhat lower in Japanese.
const PLACES: [([i16; 2], (usize, usize)); 3] =
    [([1_172, 25], (18, 25)), ([100, 305], (1, 111)), ([990, 536], (1, 305))];

#[test]
fn what_a_user_sets_of_the_project_holds_once_the_plugin_has_been_activated_again() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([1_200, 760]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(plugin.activate(48_000.0));
    assert!(gui.create(Some(API), false));
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    let own = only(&host);
    drawn(&host, [1_200, 760], 52);
    plugin.attend();
    Seen::taken(&plugin.seen.restarts);
    Seen::list(&plugin.seen.rescans);
    let count = |parts| u32::try_from(Parameter::count(Extent::new(parts, 6))).unwrap();
    for (at, before) in PLACES {
        host.wait_for(own, [1_200, 760], |x, y, pixel| (x, y) != before || pixel == ACCENT);
        if !host.click(own, at) {
            return;
        }
    }
    let begin = Instant::now();
    while Seen::taken(&plugin.seen.restarts) == 0 {
        assert!(begin.elapsed() < Duration::from_secs(5), "{}", host.pointed());
        host::pump();
        plugin.block(&[], 64);
        plugin.attend();
    }
    // What the host saves has it, and what sounds goes on as it was until then.
    let saved = String::from_utf8(plugin.save(4096, usize::MAX).unwrap()).unwrap();
    assert!(saved.contains("\"part.count\": 3,"));
    assert_eq!((plugin.count(), Seen::list(&plugin.seen.rescans)), (count(2), vec![]));
    plugin.deactivate();
    assert!(plugin.activate(48_000.0));
    plugin.attend();
    assert!(Seen::list(&plugin.seen.rescans).contains(&abi::PARAM_RESCAN_ALL));
    assert_eq!(plugin.count(), count(3));
    let level = Parameter::Part(2, PartParameter::of_name("voice.op1.output_level").unwrap());
    let id = level.id().bits();
    plugin.block(&[Event::value(0, id, 12.0)], 64);
    plugin.attend();
    assert_eq!(plugin.value(id), Some(12.0));
    gui.destroy();
    plugin.deactivate();
}

#[test]
fn what_a_user_writes_in_a_field_is_the_value() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([1_200, 760]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(API), false));
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    let own = only(&host);
    drawn(&host, [1_200, 760], 52);
    host.take_focus();
    let transpose = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap());
    let id = transpose.id().bits();
    let until = |is_so: &dyn Fn() -> bool| {
        let begin = Instant::now();
        while !is_so() {
            host::pump();
            assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", plugin.value(id));
        }
    };
    for value in ["41", "0"] {
        // A click on the value opens its popover, which has the keyboard until it closes.
        if !host.click(own, [950, 218]) {
            return;
        }
        until(&|| host.focus() == own);
        assert!(host.write(value) && host.write("\n"));
        until(&|| plugin.value(id) == value.parse().ok());
        until(&|| host.focus() == host.window);
    }
    gui.destroy();
}

#[test]
fn an_editor_keeps_the_keyboard_where_its_user_has_that() {
    let _alone = ALONE.lock();
    let Some(folder) = user::folder("an_editor_keeps_the_keyboard_where_its_user_has_that") else {
        return;
    };
    user::set(&folder, r#"{"ui.keyboard_focus": "editor"}"#);
    let Some(host) = Host::new([1_200, 760]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(API), false));
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    let own = only(&host);
    drawn(&host, [1_200, 760], 52);
    host.take_focus();
    let id = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap())
        .id()
        .bits();
    let until = |is_so: &dyn Fn() -> bool| {
        let begin = Instant::now();
        while !is_so() {
            host::pump();
            assert!(
                begin.elapsed() < Duration::from_secs(5),
                "{:?}, {:?} of {own:?} in {:?}",
                plugin.value(id),
                host.focus(),
                host.window
            );
        }
    };
    if !host.click(own, [950, 218]) {
        return;
    }
    until(&|| host.focus() == own);
    // Its field, then the value again without the pointer, and on from there to the next one.
    for (written, value) in [("41\n", 41.0), ("0\n", 0.0), ("7\t", 7.0)] {
        assert!(host.write(written));
        until(&|| plugin.value(id) == Some(value));
        assert_eq!(host.focus(), own);
    }
    // The popover of that goes first, and then the keyboard.
    assert!(host.write("\u{1b}\u{1b}"));
    until(&|| host.focus() == host.window);
    assert_eq!(plugin.value(id), Some(7.0));
    gui.destroy();
}

#[cfg(target_os = "linux")]
#[test]
fn a_floating_editor_is_a_window_of_its_own() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([60, 40]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    // Its windows by their names, which a window manager may have put into some of its own, whose own coming and going
    // says nothing of an editor.
    let own = || {
        let every = host.children(host.root);
        let within = every.iter().flat_map(|window| host.children(*window));
        let is_own = |window: &u32| host.property(*window, c"_NET_WM_NAME").starts_with(b"Keptone");
        let every: Vec<u32> = every.iter().copied().chain(within).collect();
        every.into_iter().filter(is_own).collect::<Vec<_>>()
    };
    assert!(gui.create(Some(abi::WINDOW_API_X11), true));
    assert!(gui.scale(0.75));
    assert!(gui.set_transient(abi::WINDOW_API_X11, pointer(host.window)));
    gui.suggest(c"Keptone \xe2\x80\x94 A track");
    // Its size is nothing of the host's.
    assert!(!gui.can_resize() && !gui.resize([100, 100]));
    assert_eq!((gui.hints(), gui.adjusted([1, 1])), (None, None));
    assert!(gui.show() && !gui.can_resize());
    let every = own();
    let [window] = every[..] else { panic!("{every:?}") };
    assert_eq!(host.property(window, c"_NET_WM_NAME"), "Keptone — A track".as_bytes());
    assert_eq!(host.property(window, c"WM_TRANSIENT_FOR"), host.window.to_ne_bytes());
    assert_eq!(gui.size(), Some([900, 570]));
    // Its user closes it: the window goes at once, and the host is told as the main thread is called.
    assert_eq!(Seen::list(&plugin.seen.closed), []);
    Seen::taken(&plugin.seen.callbacks);
    host.ask_to_close(window);
    let begin = Instant::now();
    while plugin.seen.callbacks.load(Ordering::Relaxed) == 0 {
        assert!(begin.elapsed() < Duration::from_secs(10));
    }
    while !own().is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(10));
    }
    assert!(plugin.attend());
    assert_eq!(Seen::list(&plugin.seen.closed), [true]);
    // It is not to be seen until it is shown again.
    assert!(gui.set_transient(abi::WINDOW_API_X11, pointer(host.window)));
    assert_eq!(own(), []);
    gui.destroy();
    // On Wayland, by the name of the system or by none.
    for api in [Some(abi::WINDOW_API_WAYLAND), Some(c""), None] {
        assert!(gui.create(api, true));
        assert!(!gui.scale(2.0) && !gui.set_transient(abi::WINDOW_API_X11, pointer(host.window)));
        assert!(!gui.set_transient(abi::WINDOW_API_WAYLAND, pointer(host.window)));
        assert!(gui.show());
        assert_eq!(own(), []);
        assert_eq!(gui.size(), Some([1_200, 760]));
        gui.destroy();
    }
    assert_eq!(Seen::list(&plugin.seen.closed), []);
}

#[cfg(windows)]
#[test]
fn a_floating_editor_is_a_window_of_its_own() {
    const CLOSE: u32 = 0x10;
    let _alone = ALONE.lock();
    let host = Host::new([60, 40]).unwrap();
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    let title = "Keptone \u{2014} A track";
    // By the name of the system or by none, above the host's window or above none.
    for (api, other) in [(Some(API), Some(host.window)), (Some(c""), None), (None, None)] {
        assert!(gui.create(api, true));
        assert!(gui.scale(0.75));
        assert!(other.is_none_or(|other| gui.set_transient(API, pointer(other))));
        gui.suggest(c"Keptone \xe2\x80\x94 A track");
        // Its size is nothing of the host's.
        assert!(!gui.can_resize() && !gui.resize([100, 100]));
        assert_eq!((gui.hints(), gui.adjusted([1, 1])), (None, None));
        assert_eq!(host::find(title), 0);
        assert!(gui.show() && !gui.can_resize());
        let own = host::find(title);
        assert_eq!(host::owner(own), other.unwrap_or(0));
        assert_eq!((gui.size(), host.size(own)), (Some([900, 570]), [900, 570]));
        // Its user closes it: the window goes at once, and the host is told as the main thread is called.
        assert_eq!(Seen::list(&plugin.seen.closed), []);
        Seen::taken(&plugin.seen.callbacks);
        host::send(own, CLOSE, 0, 0);
        assert_eq!(host::find(title), 0);
        let begin = Instant::now();
        while plugin.seen.callbacks.load(Ordering::Relaxed) == 0 {
            assert!(begin.elapsed() < Duration::from_secs(10));
        }
        assert!(plugin.attend());
        assert_eq!(Seen::list(&plugin.seen.closed), [true]);
        plugin.seen.closed.lock().unwrap().clear();
        // It is there again once it is shown again.
        assert!(gui.show());
        assert_ne!(host::find(title), 0);
        gui.destroy();
        assert_eq!(host::find(title), 0);
    }
}

#[cfg(windows)]
#[test]
fn an_editor_has_the_scale_of_the_display_on_which_it_comes_to_lie() {
    let _alone = ALONE.lock();
    let plugins = [Simulator::new(), Simulator::new()];
    let [plugin, floating] = &plugins;
    let gui = Gui::of(plugin);
    assert!(gui.create(Some(API), false));
    assert_eq!(gui.size(), Some([1_200, 760]));
    let above = Gui::of(floating);
    assert!(above.create(Some(API), true));
    // Another scale than 1 where the desktop of whoever runs the tests has one.
    host::hear_of_dots();
    let host = Host::new([1_900, 1_200]).unwrap();
    let scale = host.other().scale().unwrap();
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    let sizes = Seen::list(&plugin.seen.sizes);
    assert_eq!(sizes.len(), usize::from(scale > 1.0));
    let [wide, high] = gui.size().unwrap();
    assert!(sizes.iter().all(|size| *size == [wide, high]));
    assert!((f64::from(wide) - 1_200.0 * scale).abs() < 1.0 && (f64::from(high) - 760.0 * scale).abs() < 1.0);
    let header = if scale > 1.4 { 78 } else { 52 };
    drawn(&host, [wide, high].map(|side| u16::try_from(side).unwrap()), header);
    // The host's own word counts from then on, in whatever window it lies.
    assert!(gui.scale(1.0) && gui.hide());
    Seen::list(&plugin.seen.sizes);
    assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
    assert_eq!(Seen::list(&plugin.seen.sizes), [[0; 2]; 0]);
    drawn(&host, [1_200, 760], 52);
    // The size of a floating one is nothing of the host's, above whatever window it is kept.
    assert!(above.set_transient(API, pointer(host.window)) && above.show());
    assert_eq!(Seen::list(&floating.seen.sizes), [[0; 2]; 0]);
}

#[test]
fn what_makes_no_sense_is_refused() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([60, 40]) else { return };
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    let own = Some(API);
    let others = OTHERS.map(|(name, embedded, floating)| (Some(name), embedded, floating));
    let named = [(own, true, true), (Some(c""), false, false), (None, false, false)];
    for (api, embedded, floating) in named.into_iter().chain(others) {
        assert_eq!(
            (gui.supports(api, false), gui.supports(api, true)),
            (embedded, floating)
        );
        // One within a window is of a system that has such.
        assert_eq!(gui.create(api, false), embedded);
        gui.destroy();
    }
    // Before there is one.
    let nothing = |gui: &Gui<'_>| {
        assert_eq!((gui.size(), gui.hints(), gui.adjusted([1, 1])), (None, None, None));
        assert!(!gui.can_resize() && !gui.scale(1.0) && !gui.resize([10, 10]));
        assert!(!gui.set_parent(API, pointer(host.window)) && !gui.show() && !gui.hide());
        gui.suggest(c"nothing");
        gui.destroy();
    };
    nothing(&gui);
    assert!(gui.create(own, false));
    assert!(!gui.create(own, false) && !gui.create(own, true));
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(!gui.scale(scale));
    }
    assert!(!gui.resize([0, 10]) && !gui.resize([10, 0]));
    assert!(!gui.set_parent(abi::WINDOW_API_WAYLAND, pointer(host.window)));
    assert!(!gui.set_parent(c"cocoa", pointer(host.window)) && !gui.set_parent(API, pointer(0)));
    assert!(!gui.set_transient(API, pointer(host.window)));
    assert_eq!(gui.size(), Some([1_200, 760]));
    // A window that is not there takes none, and another then does, once the editor is to be shown.
    assert!(gui.set_parent(API, pointer(NOWHERE)) && !gui.show());
    assert!(gui.set_parent(API, pointer(host.window)));
    assert_eq!(host.children(host.window), []);
    assert!(gui.show());
    only(&host);
    assert!(!gui.set_parent(API, pointer(NOWHERE)));
    assert!(gui.set_parent(API, pointer(host.window)));
    only(&host);
    // The host's goes with what lies in it, of which the host hears as of any other end; it takes the editor down
    // as it does.
    plugin.seen.destroys.store(gui.raw().cast_mut(), Ordering::Relaxed);
    host.close();
    let begin = Instant::now();
    let closed = loop {
        assert!(begin.elapsed() < Duration::from_secs(10));
        plugin.attend();
        let closed = Seen::list(&plugin.seen.closed);
        if !closed.is_empty() {
            break closed;
        }
    };
    assert_eq!(closed, [true]);
    nothing(&gui);
    // Pointers to nothing.
    let table = gui.table;
    // SAFETY: the plugin's function, with the plugin and nothing to write to.
    assert!(!unsafe { table.get_preferred_api.unwrap()(gui.raw(), ptr::null_mut(), ptr::null_mut()) });
    assert!(gui.create(own, false));
    // SAFETY: as above.
    assert!(!unsafe { table.get_size.unwrap()(gui.raw(), ptr::null_mut(), ptr::null_mut()) });
    // SAFETY: as above.
    assert!(!unsafe { table.adjust_size.unwrap()(gui.raw(), ptr::null_mut(), ptr::null_mut()) });
    // SAFETY: as above.
    assert!(!unsafe { table.get_resize_hints.unwrap()(gui.raw(), ptr::null_mut()) });
    // SAFETY: as above.
    assert!(!unsafe { table.set_parent.unwrap()(gui.raw(), ptr::null()) });
    // SAFETY: as above.
    unsafe { table.suggest_title.unwrap()(gui.raw(), ptr::null()) };
    // SAFETY: no plugin at all.
    assert!(!unsafe { table.show.unwrap()(ptr::null()) });
}

#[test]
fn an_editor_gives_back_all_that_it_took() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([1_200, 760]) else { return };
    let life = || {
        let plugin = Simulator::new();
        let gui = Gui::of(&plugin);
        assert!(plugin.activate(48_000.0));
        assert!(gui.create(Some(API), false));
        assert!(gui.set_parent(API, pointer(host.window)) && gui.show());
        drawn(&host, [1_200, 760], 52);
        plugin.block(&[Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 57], 1.0)], 4_800);
        plugin.attend();
        plugin.block(&[], 4_800);
        assert!(gui.hide() && gui.show());
        plugin.block(&[], 4_800);
        plugin.deactivate();
    };
    // What the process makes once, the first life makes.
    life();
    let before = held();
    for _ in 0..3 {
        life();
        assert_eq!(held(), before);
    }
}

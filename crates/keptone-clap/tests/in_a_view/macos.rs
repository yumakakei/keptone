// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tests of CLAP's editor in a view of the host's.

use core::ffi::CStr;
use core::sync::atomic::Ordering;

use crate::cocoa::{Host, children, click, click_right, has_size, until};
use crate::simulator::{Gui, Role, Seen, Simulator};
use keptone_clap::abi;
use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;

const API: &CStr = abi::WINDOW_API_COCOA;

/// Every test by its name.
macro_rules! all {
    ($($name:ident),* $(,)?) => {
        pub const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

all! {
    an_editor_lies_in_a_view_of_the_hosts,
    the_host_shows_its_own_menu_of_a_value,
    what_a_user_moves_goes_to_the_host,
    what_a_user_writes_in_a_field_is_the_value,
}

/// The ground of the header, and what lies below it, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;
const CANVAS: u32 = 0xff17_130f;

fn an_editor_lies_in_a_view_of_the_hosts() {
    let host = Host::new([1_200, 760]);
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    let kinds = |api| [false, true].map(|is_floating| gui.supports(Some(api), is_floating));
    assert_eq!(kinds(API), [true, false]);
    for other in [abi::WINDOW_API_WIN32, abi::WINDOW_API_X11, abi::WINDOW_API_WAYLAND] {
        assert_eq!(kinds(other), [false; 2]);
    }
    assert_eq!(gui.preferred(), Some((API, false)));
    // The sizes are in points, and the display's scale is the view's to know, not the host's to say.
    let shows = |[wide, high]: [f64; 2]| {
        until(|| has_size(host.only(), [wide, high]));
        // The view lies at the window's lower left corner.
        let top = 760.0 - high;
        host.shows(&[
            ([5.0, top + 20.0], PANEL),
            ([wide - 5.0, top + 2.0], PANEL),
            ([5.0, top + 70.0], CANVAS),
        ]);
    };
    assert!(gui.create(Some(API), false) && !gui.scale(2.0));
    assert_eq!(
        (gui.size(), gui.adjusted([10, 2_000])),
        (Some([1_200, 760]), Some([880, 2_000]))
    );
    assert!(gui.set_parent(API, host.view().raw()));
    assert_eq!(children(host.view()), []);
    assert!(gui.show());
    shows([1_200.0, 760.0]);
    assert!(gui.resize([1_000, 640]));
    shows([1_000.0, 640.0]);
    assert_eq!(gui.size(), Some([1_000, 640]));
    assert!(gui.hide());
    assert_eq!(children(host.view()), []);
    assert!(gui.show());
    shows([1_000.0, 640.0]);
    gui.destroy();
    assert_eq!(children(host.view()), []);
}

fn what_a_user_writes_in_a_field_is_the_value() {
    let host = Host::new([1_200, 760]);
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(API), false) && gui.set_parent(API, host.view().raw()) && gui.show());
    host.shows(&[([5.0, 20.0], PANEL), ([5.0, 70.0], CANVAS)]);
    host.take_focus();
    let transpose = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap());
    let id = transpose.id().bits();
    for value in ["41", "0"] {
        // A click on the value, 218 points below the upper edge, opens its popover, which has the keyboard until it
        // closes.
        click(host.view(), [950.0, 542.0]);
        until(|| host.focus() != host.view());
        host.write(value);
        host.write("\n");
        until(|| plugin.value(id) == value.parse().ok());
        until(|| host.focus() == host.view());
    }
    gui.destroy();
}

fn the_host_shows_its_own_menu_of_a_value() {
    let host = Host::new([1_200, 760]);
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(API), false) && gui.set_parent(API, host.view().raw()) && gui.show());
    host.shows(&[([5.0, 20.0], PANEL), ([5.0, 70.0], CANVAS)]);
    let transpose = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap());
    // Its value, 218 points below the upper edge.
    click_right(host.view(), [950.0, 542.0]);
    let mut menus = Vec::new();
    until(|| {
        plugin.attend();
        menus.extend(Seen::list(&plugin.seen.menus));
        !menus.is_empty()
    });
    assert_eq!(menus, [(transpose.id().bits(), [950, 218])]);
    gui.destroy();
}

fn what_a_user_moves_goes_to_the_host() {
    let host = Host::new([1_200, 760]);
    let plugin = Simulator::new();
    let gui = Gui::of(&plugin);
    assert!(gui.create(Some(API), false) && gui.set_parent(API, host.view().raw()) && gui.show());
    host.shows(&[([5.0, 20.0], PANEL), ([5.0, 70.0], CANVAS)]);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    let id = algorithm.id().bits();
    // The button that goes to the next algorithm, 25 points below the upper edge.
    for number in [2.0, 3.0] {
        let before = plugin.seen.flushes.load(Ordering::Relaxed);
        click(host.view(), [652.0, 735.0]);
        until(|| plugin.seen.flushes.load(Ordering::Relaxed) > before);
        let events = plugin.flush(&[], Role::Main);
        let kinds: Vec<u16> = events.iter().map(|event| event.header().kind).collect();
        let movement = [
            abi::EVENT_PARAM_GESTURE_BEGIN,
            abi::EVENT_PARAM_VALUE,
            abi::EVENT_PARAM_GESTURE_END,
        ];
        assert_eq!((kinds, plugin.value(id)), (movement.to_vec(), Some(number)));
    }
    gui.destroy();
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tests of VST 3's view within one of the host's.

use core::sync::atomic::Ordering;

use crate::cocoa::{self, children, click, click_right, has_size, until};
use crate::simulator::{Edit, Host, Seen, View};
use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;
use keptone_vst3::abi;

/// Every test by its name.
macro_rules! all {
    ($($name:ident),* $(,)?) => {
        pub const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

all! {
    a_view_lies_in_one_of_the_hosts,
    the_host_shows_its_own_menu_of_a_value,
    what_a_user_moves_goes_to_the_host,
}

/// The ground of the header, and what lies below it, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;
const CANVAS: u32 = 0xff17_130f;

fn a_view_lies_in_one_of_the_hosts() {
    let desktop = cocoa::Host::new([1_200, 760]);
    let host = Host::new();
    let view = View::of(&host, Some(abi::EDITOR)).unwrap();
    let others = [abi::HWND, abi::WAYLAND_SURFACE_ID, abi::X11_EMBED_WINDOW_ID];
    assert_eq!(view.supports(Some(abi::NS_VIEW)), abi::OK);
    assert_eq!(others.map(|system| view.supports(Some(system))), [abi::FALSE; 3]);
    // The sizes are in points, whatever the display's scale is.
    let shows = |[wide, high]: [f64; 2]| {
        until(|| has_size(desktop.only(), [wide, high]));
        // The view lies at the window's lower left corner.
        let top = 760.0 - high;
        desktop.shows(&[
            ([5.0, top + 20.0], PANEL),
            ([wide - 5.0, top + 2.0], PANEL),
            ([5.0, top + 70.0], CANVAS),
        ]);
    };
    assert_eq!(view.size(), [1_200, 760]);
    let parent = desktop.view().raw();
    assert_eq!(view.attach(parent, Some(abi::HWND)), abi::INVALID_ARGUMENT);
    assert_eq!(view.attach(parent, Some(abi::NS_VIEW)), abi::OK);
    shows([1_200.0, 760.0]);
    assert_eq!(view.resize([0, 0, 1_000, 640]), abi::OK);
    shows([1_000.0, 640.0]);
    assert_eq!(view.size(), [1_000, 640]);
    assert_eq!(view.remove(), abi::OK);
    assert_eq!(children(desktop.view()), []);
    // Into it again, and gone with the last who holds it.
    assert_eq!(view.attach(parent, Some(abi::NS_VIEW)), abi::OK);
    shows([1_000.0, 640.0]);
    view.end();
    assert_eq!(children(desktop.view()), []);
}

fn the_host_shows_its_own_menu_of_a_value() {
    let desktop = cocoa::Host::new([1_200, 760]);
    let host = Host::new();
    let view = View::of(&host, Some(abi::EDITOR)).unwrap();
    assert_eq!(view.attach(desktop.view().raw(), Some(abi::NS_VIEW)), abi::OK);
    desktop.shows(&[([5.0, 20.0], PANEL), ([5.0, 70.0], CANVAS)]);
    let transpose = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap());
    // Its value, 218 points below the upper edge.
    click_right(desktop.view(), [950.0, 542.0]);
    let mut menus = Vec::new();
    until(|| {
        menus.extend(Seen::list(&host.seen().menus));
        !menus.is_empty()
    });
    assert_eq!(menus, [(view.0.raw.addr(), transpose.id().bits(), [950, 218])]);
    assert_eq!(host.seen().held_menus.load(Ordering::Relaxed), 0);
    view.end();
}

fn what_a_user_moves_goes_to_the_host() {
    let desktop = cocoa::Host::new([1_200, 760]);
    let host = Host::new();
    let view = View::of(&host, Some(abi::EDITOR)).unwrap();
    assert_eq!(view.attach(desktop.view().raw(), Some(abi::NS_VIEW)), abi::OK);
    desktop.shows(&[([5.0, 20.0], PANEL), ([5.0, 70.0], CANVAS)]);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    let id = algorithm.id().bits();
    // The button that goes to the next algorithm, 25 points below the upper edge.
    for number in [2.0, 3.0] {
        click(desktop.view(), [652.0, 735.0]);
        let mut told = Vec::new();
        until(|| {
            told.extend(Seen::list(&host.seen().edits));
            told.len() >= 3
        });
        let value = algorithm.normalized(number);
        assert_eq!(told, [Edit::Begin(id), Edit::Perform(id, value), Edit::End(id)]);
        assert_eq!(host.value(id).to_bits(), value.to_bits());
    }
    view.end();
}

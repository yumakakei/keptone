// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tests of the view that a host asks an Audio Unit for.

use core::ptr;

use crate::cocoa::{self, children, click, has_size, resize, size, until};
use crate::simulator::{Host, owned};
use crate::user;
use keptone_auv2::abi::{self, AudioUnit, AudioUnitCocoaViewInfo, error, property, scope};
use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;
use keptone_sys::foundation::release;
use keptone_sys::messages;
use keptone_sys::objc::{Held, Object, Size, class, pool};

/// Every test by its name.
macro_rules! all {
    ($($name:ident),* $(,)?) => {
        pub const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

all! {
    a_host_finds_the_view_by_its_class,
    what_a_user_moves_is_told_to_the_listeners,
    another_scale_of_the_user_s_gives_the_view_another_size,
}

messages! {
    bundles = "+NSBundle" {
        fn at = "bundleWithURL:"(place: Object) -> Object;
    }
    bundle = "NSBundle" {
        fn class = "classNamed:"(name: Object) -> Object;
    }
    classes = "+NSObject" {
        fn alloc = "alloc"() -> Object;
    }
    factory = "NSObject" {
        fn init = "init"() -> Object;
    }
    views = "<AUCocoaUIBase>" {
        fn version = "interfaceVersion"() -> u32;
        fn view = "uiViewForAudioUnit:withSize:"(unit: AudioUnit, size: Size) -> Object;
    }
    view = "NSView" {
        fn remove = "removeFromSuperview"();
        fn add = "addSubview:"(view: Object);
    }
}

/// The ground of the header, and what lies below it, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;
const CANVAS: u32 = 0xff17_130f;

/// What makes the views of an instance's editor, as a host comes to it.
fn factory_of(host: &Host) -> Held {
    let none = AudioUnitCocoaViewInfo {
        bundle: ptr::null(),
        class: [ptr::null()],
    };
    let info = host.ask(property::COCOA_UI, scope::GLOBAL, 0, none).unwrap();
    let name = Object::new(info.class[0].cast_mut().cast());
    let place = Object::new(info.bundle.cast_mut().cast());
    // SAFETY: a place of the plugin's, and the class of the bundles.
    let bundle = unsafe { bundles::at(class(c"NSBundle"), place) };
    assert!(!bundle.is_none());
    // SAFETY: the bundle is there, and so is the name.
    let found = unsafe { bundle::class(bundle, name) };
    assert!(!found.is_none(), "{}", owned(info.class[0]));
    // SAFETY: a class that has objects.
    let made = unsafe { classes::alloc(found) };
    // SAFETY: what has just been made.
    let made = unsafe { factory::init(made) };
    // SAFETY: an object that the plugin has given a holder of.
    unsafe { release(info.bundle.cast()) };
    // SAFETY: the message gives a holder of it.
    unsafe { Held::given(made) }.unwrap()
}

fn a_host_finds_the_view_by_its_class() {
    let host = Host::new();
    assert_eq!(host.info(property::COCOA_UI, scope::GLOBAL, 0), Ok((16, false)));
    assert_eq!(
        host.info(property::COCOA_UI, scope::OUTPUT, 0),
        Err(error::INVALID_SCOPE)
    );
    let desktop = cocoa::Host::new([1_300, 800]);
    let no_size = Size::default();
    pool(|| {
        let factory = factory_of(&host);
        // SAFETY: the object has the message.
        assert_eq!(unsafe { views::version(factory.object()) }, 0);
        // SAFETY: as above, with an instance that nobody knows.
        let none = unsafe { views::view(factory.object(), ptr::null_mut(), no_size) };
        assert!(none.is_none());
    });
    let shows = |[wide, high]: [f64; 2]| {
        until(|| has_size(children(desktop.only())[0], [wide, high]));
        // The view lies at the window's lower left corner.
        let top = 800.0 - high;
        desktop.shows(&[
            ([5.0, top + 20.0], PANEL),
            ([wide - 5.0, top + 2.0], PANEL),
            ([5.0, top + 70.0], CANVAS),
        ]);
    };
    for closes_first in [false, true] {
        let host = Host::new();
        let own = pool(|| {
            let factory = factory_of(&host);
            // SAFETY: the object has the message, and the instance is the host's.
            let view = unsafe { views::view(factory.object(), host.own().cast(), no_size) };
            assert_eq!(size(view), [1_200.0, 760.0]);
            // SAFETY: the view is there as long as the pool around this.
            unsafe { Held::of(view) }.unwrap()
        });
        // SAFETY: both views are there.
        unsafe { view::add(desktop.view(), own.object()) };
        shows([1_200.0, 760.0]);
        // The editor has whatever size the host gives the view.
        resize(own.object(), [1_000.0, 640.0]);
        shows([1_000.0, 640.0]);
        // The instance goes before the view or after it.
        let host = (!closes_first).then_some(host);
        // SAFETY: the view is there.
        unsafe { view::remove(own.object()) };
        drop(own);
        assert_eq!(children(desktop.view()), []);
        drop(host);
    }
}

/// A view of an instance's editor.
fn view_of(host: &Host) -> Held {
    pool(|| {
        let factory = factory_of(host);
        // SAFETY: the object has the message, and the instance is the host's.
        let view = unsafe { views::view(factory.object(), host.own().cast(), Size::default()) };
        // SAFETY: the view is there as long as the pool around this.
        unsafe { Held::of(view) }.unwrap()
    })
}

fn another_scale_of_the_user_s_gives_the_view_another_size() {
    let Some(folder) = user::folder("another_scale_of_the_user_s_gives_the_view_another_size") else {
        return;
    };
    let desktop = cocoa::Host::new([1_500, 960]);
    let hosts = [(); 2].map(|()| Host::new());
    // An instance's first editor is as large as any was that closed last.
    user::set(&folder, r#"{"ui.size": [1000, 640]}"#);
    let first = view_of(&hosts[0]);
    assert_eq!(size(first.object()), [1_000.0, 640.0]);
    // SAFETY: both views are there.
    unsafe { view::add(desktop.view(), first.object()) };
    // As the next one opens the user has set another scale, by which the one that is open is drawn from then on as well.
    user::set(&folder, r#"{"ui.size": [1000, 640], "ui.scale": 1.5}"#);
    let second = view_of(&hosts[1]);
    assert_eq!(size(second.object()), [1_500.0, 960.0]);
    until(|| has_size(first.object(), [1_500.0, 960.0]));
    desktop.shows(&[([5.0, 20.0], PANEL), ([1_495.0, 70.0], PANEL), ([5.0, 100.0], CANVAS)]);
    // SAFETY: the view is there.
    unsafe { view::remove(first.object()) };
}

fn what_a_user_moves_is_told_to_the_listeners() {
    let desktop = cocoa::Host::new([1_200, 760]);
    let host = Host::new();
    let own = view_of(&host);
    // SAFETY: both views are there.
    unsafe { view::add(desktop.view(), own.object()) };
    desktop.shows(&[([5.0, 20.0], PANEL), ([5.0, 70.0], CANVAS)]);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    let id = algorithm.id().bits();
    host.told_moves();
    // The button that goes to the next algorithm, 25 points below the upper edge.
    for number in [2.0, 3.0] {
        click(desktop.view(), [652.0, 735.0]);
        let mut told = Vec::new();
        until(|| {
            told.extend(host.told_moves());
            told.len() >= 3
        });
        let kinds = [
            abi::BEGIN_PARAMETER_CHANGE_GESTURE,
            abi::PARAMETER_VALUE_CHANGE,
            abi::END_PARAMETER_CHANGE_GESTURE,
        ];
        assert_eq!(told, kinds.map(|kind| (id, kind)));
        assert_eq!(host.value(id), Ok(number));
    }
    // SAFETY: the view is there.
    unsafe { view::remove(own.object()) };
}

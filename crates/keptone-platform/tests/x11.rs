// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Windows on X11, as a host has them ([`host`]).
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
mod host;
#[allow(dead_code, reason = "each test takes a part of it")]
mod session;

use host::{Host, Test, hear, number};
use keptone_platform::{
    Button, Composition, Event, Key, Lines, Modifiers, Opening, Other, Part, Pointer, Raw, Spare, Stroke, System,
    Takes, Window, scale_on_x11, wait,
};
use session::{Called, Has, Session};
use std::collections::HashSet;
use std::ptr::without_provenance_mut;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[test]
fn a_window_lies_within_the_hosts_shows_its_pixels_and_goes_with_it() {
    let Some(host) = Host::new([200, 150]) else { return };
    let mut window = Window::within_x11(Some(&host.display), host.window, [120, 90]).unwrap();
    assert_eq!(window.size(), [120, 90]);
    let own = number(&window);
    assert_eq!(host.children(host.window), [own]);
    // A picture of its own for every pixel, whole and then a part of it.
    let picture = |seed: u32| -> Vec<u32> {
        (0..120 * 90)
            .map(|n: u32| 0xff00_0000 | n.wrapping_mul(seed) & 0x00ff_ffff)
            .collect()
    };
    let (first, second) = (picture(0x0013_579b), picture(0x0002_468a));
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    assert!(window.show(&first, [120, 90], &[[0, 0, 120, 90]]));
    assert!(window.show(&second, [120, 90], &[[30, 20, 80, 45], [30, 45, 80, 60]]));
    host.wait_for(own, [120, 90], |x, y, pixel| {
        let within = (30..80).contains(&x) && (20..60).contains(&y);
        pixel == (if within { &second } else { &first })[120 * y + x]
    });
    // What has gone of it, it says, and shows again.
    host.spoil(own, [70, 50]);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    assert!(window.show(&first, [120, 90], &[[0, 0, 120, 90]]));
    host.wait_for(own, [120, 90], |x, y, pixel| pixel == first[120 * y + x]);
    // The word for the next frame comes once for each time that it is asked for.
    for n in 0..4 {
        let heard = hear(&mut window, |heard| heard.contains(&Event::Due));
        assert_eq!(heard.iter().filter(|event| **event == Event::Due).count(), 1);
        if n < 3 {
            window.ask();
        }
    }
    // Asked for twice, it comes once, whatever comes in the time of some more frames.
    window.ask();
    window.ask();
    let mut heard = hear(&mut window, |heard| heard.contains(&Event::Due));
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_millis(80) {
        window.events(&mut heard);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(heard.iter().filter(|event| **event == Event::Due).count(), 1);
    // Another size, whose corner keeps what it showed.
    window.resize([150, 60]);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Resized([150, 60])));
    assert!(!heard.contains(&Event::Due) && window.size() == [150, 60]);
    assert_eq!(host.size(own), [150, 60]);
    host.wait_for(own, [30, 20], |x, y, pixel| pixel == first[120 * y + x]);
    // One that somebody else gives it is another too.
    host.resize(own, [140, 70]);
    hear(&mut window, |heard| heard.contains(&Event::Resized([140, 70])));
    assert_eq!(window.size(), [140, 70]);
    // The host's window goes, and takes it along.
    host.close();
    let heard = hear(&mut window, |heard| heard.contains(&Event::Closed));
    assert_eq!(heard.iter().filter(|event| **event == Event::Closed).count(), 1);
}

#[test]
fn the_displays_word_comes_once_a_refresh() {
    let Some(host) = Host::new([200, 150]) else { return };
    let mut window = Window::within_x11(Some(&host.display), host.window, [20, 10]).unwrap();
    // Whether something is shown at each of them or not.
    for shows in [false, true] {
        let mut begin = Instant::now();
        for n in 0..=10_u32 {
            window.ask();
            hear(&mut window, |heard| heard.contains(&Event::Due));
            if shows {
                window.show(&[0xff00_0000 | n << 4; 20 * 10], [20, 10], &[[0, 0, 20, 10]]);
            }
            // The first one may be of a refresh that is over.
            if n == 0 {
                begin = Instant::now();
            }
        }
        // The tests' display has 60 of them a second, which one or the other of may come late.
        assert!(begin.elapsed() >= Duration::from_millis(100), "{:?}", begin.elapsed());
    }
}

/// What a user does, by X11's numbers of events.
const PRESSED: u8 = 2;
const LET_GO: u8 = 3;
const PRESS: u8 = 4;
const RELEASE: u8 = 5;
const MOVE: u8 = 6;

#[test]
fn a_window_has_gone_once_it_is_let_go() {
    let Some(host) = Host::new([200, 150]) else { return };
    let mut numbers = HashSet::new();
    for _ in 0..20 {
        let window = Window::within_x11(Some(&host.display), host.window, [20, 10]).unwrap();
        assert_eq!(host.children(host.window), [number(&window)]);
        // Nobody who is still at the end of one of before takes this one for it.
        assert!(numbers.insert(number(&window)));
        host.keep_busy();
        drop(window);
        assert_eq!(host.children(host.window), []);
    }
}

#[test]
fn a_window_hears_the_pointer() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let none = Modifiers::default();
    let is_at = |at: [f64; 2]| move |heard: &[Event]| heard.last() == Some(&Event::Pointer(Pointer::Moved(at, none)));
    host.input(&test, MOVE, 0, [150, 120]);
    host.input(&test, MOVE, 0, [40, 30]);
    hear(&mut window, is_at([40.0, 30.0]));
    for (number, button) in [(1, Button::Primary), (3, Button::Secondary), (2, Button::Middle)] {
        host.input(&test, PRESS, number, [0, 0]);
        host.input(&test, RELEASE, number, [0, 0]);
        let heard = hear(&mut window, |heard| heard.len() >= 2);
        let at = [40.0, 30.0];
        let expected = [Pointer::Pressed(button, at, none), Pointer::Released(button, at)].map(Event::Pointer);
        assert_eq!(heard, expected);
    }
    for (number, by) in [(4, [0.0, -1.0]), (5, [0.0, 1.0]), (6, [-1.0, 0.0]), (7, [1.0, 0.0])] {
        host.input(&test, PRESS, number, [0, 0]);
        host.input(&test, RELEASE, number, [0, 0]);
        let heard = hear(&mut window, |heard| !heard.is_empty());
        assert_eq!(heard, [Event::Pointer(Pointer::Scrolled(by, [40.0, 30.0], none))]);
    }
    // Whoever has the pointer to itself for a moment does not take it away from the window.
    host.grab();
    host.input(&test, PRESS, 1, [0, 0]);
    host.input(&test, RELEASE, 1, [0, 0]);
    let heard = hear(&mut window, |heard| heard.len() >= 2);
    let is_left = |event: &Event| *event == Event::Pointer(Pointer::Left);
    assert!(!heard.iter().any(is_left), "{heard:?}");
    // What has come while the server answered something else is in no file any more, and ends a wait at once.
    host.input(&test, PRESS, 5, [0, 0]);
    host.input(&test, RELEASE, 5, [0, 0]);
    for at in [10, 20, 30, 41] {
        host.input(&test, MOVE, 0, [at, 30]);
    }
    std::thread::sleep(Duration::from_millis(20));
    let _ = window.scale();
    let begin = Instant::now();
    wait(&mut [&mut window], None, None, Some(begin + Duration::from_secs(5)));
    assert!(begin.elapsed() < Duration::from_secs(1));
    // One place after another is the last one's.
    let mut heard = Vec::new();
    window.events(&mut heard);
    let scrolled = Event::Pointer(Pointer::Scrolled([0.0, 1.0], [40.0, 30.0], none));
    let moved = Event::Pointer(Pointer::Moved([41.0, 30.0], none));
    assert_eq!(heard, [scrolled, moved]);

    // While a button is held, the pointer is heard of beyond the window's sides.
    host.input(&test, PRESS, 1, [0, 0]);
    host.input(&test, MOVE, 0, [150, 120]);
    hear(&mut window, is_at([150.0, 120.0]));
    host.input(&test, RELEASE, 1, [0, 0]);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Pointer(Pointer::Left)));
    assert_eq!(
        heard[0],
        Event::Pointer(Pointer::Released(Button::Primary, [150.0, 120.0]))
    );
}

/// Some keys by the numbers that they have on a keyboard of the tests' server, whose map is the American one.
const ESCAPE: u8 = 9;
const ONE: u8 = 10;
const TAB: u8 = 23;
const ENTER: u8 = 36;
const A: u8 = 38;
const SPACE: u8 = 65;

/// What a window hears of the keyboard until there is so much of it.
fn typed(window: &mut Window, count: usize) -> Vec<Event> {
    let is_one = |event: &&Event| matches!(event, Event::Key(..) | Event::Written(_) | Event::Focused(_));
    let heard = hear(window, |heard| heard.iter().filter(is_one).count() >= count);
    heard.iter().filter(is_one).copied().collect()
}

#[test]
fn a_window_has_the_keyboard_for_as_long_as_it_takes_it() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    let own = number(&window);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    // Though the pointer is over the window the host's keys are its own.
    host.input(&test, MOVE, 0, [40, 30]);
    host.strike(test, &[A]);
    let of_the_host = |count: usize| {
        let begin = Instant::now();
        let mut keys = Vec::new();
        while keys.len() < count {
            keys.extend(host.heard(2).into_iter().map(|event| event[1]));
            assert!(begin.elapsed() < Duration::from_secs(5), "{keys:?}");
        }
        keys
    };
    assert_eq!(of_the_host(1), [A]);
    for _ in 0..2 {
        window.take_keys(Takes::Text);
        window.take_keys(Takes::Text);
        assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
        assert_eq!(host.focus(), own);
        host.strike(test, &[A, ONE, ENTER, ESCAPE]);
        let expected = [
            Event::Written('a'),
            Event::Written('1'),
            Event::Key(Key::Enter, Modifiers::default()),
            Event::Key(Key::Escape, Modifiers::default()),
        ];
        assert_eq!(typed(&mut window, 4), expected);
        window.take_keys(Takes::None);
        assert_eq!(host.focus(), host.window);
        assert_eq!(host.heard(2).len(), 0);
        // Nor has it a use for what a host hands on of its own.
        host.hand_on(own, A, 0);
        host.strike(test, &[ONE]);
        assert_eq!(of_the_host(1), [ONE]);
        // Whatever comes with that, none of it is a key.
        let mut heard = Vec::new();
        window.events(&mut heard);
        let is_key = |event: &Event| matches!(event, Event::Key(..) | Event::Written(_));
        assert!(!heard.iter().any(is_key), "{heard:?}");
    }
    // A window that goes with the focus gives it to the one around it.
    window.take_keys(Takes::Text);
    typed(&mut window, 1);
    drop(window);
    assert_eq!(host.focus(), host.window);
}

#[test]
fn who_has_taken_the_keyboard_from_a_window_keeps_it() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else { return };
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    let own = number(&window);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    window.take_keys(Takes::Text);
    typed(&mut window, 1);
    host.give_focus(host.root);
    assert_eq!(typed(&mut window, 1), [Event::Focused(false)]);
    window.take_keys(Takes::Text);
    assert_eq!(host.focus(), host.root);
    window.take_keys(Takes::None);
    assert_eq!(host.focus(), host.root);
    // What a host has given to the window itself, it has still.
    host.give_focus(own);
    window.take_keys(Takes::Text);
    window.take_keys(Takes::None);
    assert_eq!(host.focus(), own);
    // Where the window around it has the keyboard, the server tells the one under the pointer of that too.
    host.take_focus();
    window.take_keys(Takes::Text);
    host.input(&test, MOVE, 0, [30, 30]);
    typed(&mut window, 1);
    host.give_focus(0);
    host.take_focus();
    host.input(&test, MOVE, 0, [40, 30]);
    let end = Event::Pointer(Pointer::Moved([40.0, 30.0], Modifiers::default()));
    let mut heard = hear(&mut window, |heard| heard.contains(&end));
    heard.retain(|event| matches!(event, Event::Focused(_)));
    assert_eq!(heard, [Event::Focused(false)]);
    window.take_keys(Takes::None);
    // What the user has done before another one took the keyboard is no reason to take it from that one, but whatever of
    // it came after that is, such as the end of a click by which a desktop brings the host's window to the front.
    let does = |kinds: &[u8]| {
        for kind in kinds {
            // The server's clock counts thousandths of a second.
            std::thread::sleep(Duration::from_millis(5));
            host.input(&test, *kind, 1, [40, 30]);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    for (first, then) in [(&[PRESS, RELEASE][..], &[][..]), (&[PRESS], &[RELEASE])] {
        does(first);
        host.take_focus();
        does(then);
        let end = Event::Pointer(Pointer::Released(Button::Primary, [40.0, 30.0]));
        hear(&mut window, |heard| heard.contains(&end));
        window.take_keys(Takes::Text);
        assert_eq!(host.focus(), if then.is_empty() { host.window } else { own });
        window.take_keys(Takes::None);
        assert_eq!(host.focus(), host.window);
    }
}

#[test]
fn a_window_knows_whose_the_keyboard_was_though_it_is_clicked_as_it_takes_it() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else { return };
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let at = [40.0, 30.0];
    host.input(&test, MOVE, 0, [40, 30]);
    host.input(&test, PRESS, 1, [40, 30]);
    let pressed = Event::Pointer(Pointer::Pressed(Button::Primary, at, Modifiers::default()));
    hear(&mut window, |heard| heard.contains(&pressed));
    // The button is let go before the window takes the keyboard, and it hears of that before the server's word that it has
    // it.
    host.input(&test, RELEASE, 1, [40, 30]);
    std::thread::sleep(Duration::from_millis(5));
    window.take_keys(Takes::Ways);
    assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
    window.take_keys(Takes::None);
    assert_eq!(host.focus(), host.window);
}

#[test]
fn a_window_goes_by_the_map_that_the_keyboard_has_as_it_takes_it() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let own = number(&window);
    for signs in [['1', '!', '1', '!'], ['x', 'X', 'y', 'Y'], ['1', '!', '1', '!']] {
        host.remap(ONE, signs);
        window.take_keys(Takes::Text);
        typed(&mut window, 1);
        host.strike(test, &[ONE]);
        // With Shift and with what locks it, and in the second group.
        for held in [1, 1 << 13, 1 << 13 | 1] {
            host.hand_on(own, ONE, held);
        }
        assert_eq!(typed(&mut window, 4), signs.map(Event::Written));
        window.take_keys(Takes::None);
        hear(&mut window, |heard| heard.contains(&Event::Focused(false)));
    }
}

#[test]
fn a_window_s_keys_are_a_field_s_own_and_the_others_the_host_s() {
    /// F1.
    const F1: u8 = 67;
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    let own = number(&window);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    window.take_keys(Takes::Text);
    assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
    // Those with which a user writes, and as another program hands them on: with Shift, with Control and with both.
    for held in [0, 1, 4, 5] {
        host.hand_on(own, A, held);
        host.hand_on(own, ESCAPE, held);
    }
    let keys = |shift, control| Modifiers {
        shift,
        control,
        alt: false,
    };
    let expected = [
        Event::Written('a'),
        Event::Key(Key::Escape, keys(false, false)),
        Event::Written('A'),
        Event::Key(Key::Escape, keys(true, false)),
        Event::Key(Key::Letter('a'), keys(false, true)),
        Event::Key(Key::Escape, keys(false, true)),
        Event::Key(Key::Letter('a'), keys(true, true)),
        Event::Key(Key::Escape, keys(true, true)),
    ];
    assert_eq!(typed(&mut window, 8), expected);
    host.heard(2);
    // What a field has no use for goes to whoever had the keyboard before, as it is pressed and as it is let go.
    host.strike(test, &[SPACE, A, TAB, F1]);
    let tab = Event::Key(Key::Tab, keys(false, false));
    assert_eq!(typed(&mut window, 2), [Event::Written('a'), tab]);
    let begin = Instant::now();
    let mut every = Vec::new();
    while every.len() < 4 {
        window.events(&mut Vec::new());
        every.extend(host.heard_of(&[2, 3]));
        assert!(begin.elapsed() < Duration::from_secs(5), "{every:?}");
    }
    let told: Vec<[u8; 2]> = every.iter().map(|event| [event[0], event[1]]).collect();
    // The highest bit says that a program has sent it.
    let expected = [SPACE, F1].map(|key| [[0x82, key], [0x83, key]]).concat();
    assert_eq!(told, expected);
    let of_its_own = |event: &[u8; 32]| event[12..16] == host.window.to_ne_bytes();
    assert!(every.iter().all(of_its_own), "{every:?}");
    // Not what comes from there, which would go to and fro.
    host.hand_on(own, SPACE, 0);
    host.hand_on(own, A, 0);
    assert_eq!(typed(&mut window, 1), [Event::Written('a')]);
    assert_eq!(host.heard_of(&[2, 3]), Vec::<[u8; 32]>::new());
    // One who has taken the keyboard meanwhile keeps it until the user comes back to the window.
    host.take_focus();
    assert_eq!(typed(&mut window, 1), [Event::Focused(false)]);
    assert!(host.click(own, [30, 40]));
    assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
    assert_eq!(host.focus(), own);
    window.take_keys(Takes::None);
    assert_eq!(host.focus(), host.window);
    // And then a click is no more than that.
    assert!(host.click(own, [30, 40]));
    hear(&mut window, |heard| {
        heard
            .iter()
            .any(|event| matches!(event, Event::Pointer(Pointer::Released(..))))
    });
    assert_eq!(host.focus(), host.window);
}

#[test]
fn a_window_that_has_the_keyboard_takes_other_keys_as_its_user_goes_on() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else {
        eprintln!("no library to do what a user does");
        return;
    };
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    let own = number(&window);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let [tab, enter] = [Key::Tab, Key::Enter].map(|key| Event::Key(key, Modifiers::default()));
    let [blank, a, one] = [' ', 'a', '1'].map(Event::Written);
    let mut before = vec![Event::Focused(true)];
    for (takes, has, spares) in [
        (Takes::Ways, vec![tab, enter], vec![SPACE, A, ONE]),
        (Takes::Numbers, vec![tab, one, enter], vec![SPACE, A]),
        (Takes::Text, vec![a, tab, one, enter], vec![SPACE]),
        (Takes::Words, vec![blank, a, tab, one, enter], vec![]),
        (Takes::Ways, vec![tab, enter], vec![SPACE, A, ONE]),
    ] {
        window.take_keys(takes);
        // It has come to the window once, and stays there.
        assert_eq!(typed(&mut window, before.len()), before);
        before.clear();
        assert_eq!(host.focus(), own);
        host.strike(test, &[SPACE, A, TAB, ONE, ENTER]);
        assert_eq!(typed(&mut window, has.len()), has, "{takes:?}");
        let begin = Instant::now();
        let mut every: Vec<[u8; 2]> = Vec::new();
        while every.len() < 2 * spares.len() {
            window.events(&mut Vec::new());
            every.extend(host.heard_of(&[2, 3]).iter().map(|event| [event[0], event[1]]));
            assert!(begin.elapsed() < Duration::from_secs(5), "{takes:?}: {every:?}");
        }
        let expected: Vec<[u8; 2]> = spares.iter().flat_map(|key| [[0x82, *key], [0x83, *key]]).collect();
        assert_eq!(every, expected, "{takes:?}");
    }
    window.take_keys(Takes::None);
    assert_eq!(host.focus(), host.window);
}

/// What somebody has been told of a window's keys, once there are so many.
fn told(window: &mut Window, from: &Receiver<Spare>, count: usize) -> Vec<(u32, u32, Stroke)> {
    let (begin, mut told) = (Instant::now(), Vec::new());
    while told.len() < count {
        assert!(begin.elapsed() < Duration::from_secs(5), "{told:?}");
        window.events(&mut Vec::new());
        told.extend(from.try_iter().map(|spare| (spare.key, spare.symbol, spare.stroke)));
    }
    told
}

#[test]
fn whoever_takes_them_is_told_of_the_keys_that_no_field_has_a_use_for() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else { return };
    let both = |key: u8, symbol| [Stroke::Pressed, Stroke::Released].map(|stroke| (u32::from(key), symbol, stroke));
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [100, 100]).unwrap();
    let own = number(&window);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let (to, from) = channel();
    // Where the test has failed the window goes after the other end.
    window.give_spares(move |spare| to.send(spare).unwrap_or_default());
    // One within the host's while it takes the keyboard, and then the host is sent nothing.
    host.strike(test, &[SPACE]);
    // The server has done that before the window has the keyboard.
    host.focus();
    window.take_keys(Takes::Text);
    typed(&mut window, 1);
    host.heard(2);
    host.strike(test, &[SPACE, A, SPACE]);
    let expected = [both(SPACE, 0x20), both(SPACE, 0x20)].concat();
    assert_eq!(told(&mut window, &from, 4), expected);
    // Nor is anybody told of what a program has sent.
    host.hand_on(own, SPACE, 0);
    // One that goes on is let go and pressed again by the server's word, which it is not by its user's.
    host.input(&test, PRESSED, SPACE, [0, 0]);
    let strokes = told(&mut window, &from, 4);
    assert_eq!(strokes[0], both(SPACE, 0x20)[0]);
    let goes_on = (u32::from(SPACE), 0x20, Stroke::Repeated);
    assert!(strokes[1..].iter().all(|stroke| *stroke == goes_on), "{strokes:?}");
    host.input(&test, LET_GO, SPACE, [0, 0]);
    while told(&mut window, &from, 1).last() != Some(&both(SPACE, 0x20)[1]) {}
    // One that is held as the window gives the keyboard back is let go, whoever hears of it then.
    host.input(&test, PRESSED, SPACE, [0, 0]);
    told(&mut window, &from, 1);
    window.take_keys(Takes::None);
    while told(&mut window, &from, 1).last() != Some(&both(SPACE, 0x20)[1]) {}
    host.input(&test, LET_GO, SPACE, [0, 0]);
    let heard: Vec<[u8; 2]> = host
        .heard_of(&[2, 3])
        .iter()
        .map(|event| [event[0], event[1]])
        .collect();
    assert_eq!(heard, [[LET_GO, SPACE]]);
}

#[test]
fn a_window_of_its_own_tells_of_every_key_that_no_field_takes() {
    let Some(host) = Host::new([200, 150]) else { return };
    let Some(test) = Test::load() else { return };
    let mut window = Window::on_x11(Some(&host.display), None, "", [100, 100]).unwrap();
    let own = number(&window);
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    host.free(own);
    // It hears that it has the keyboard, though nobody takes its keys yet.
    host.give_focus(own);
    hear(&mut window, |heard| heard.last() == Some(&Event::Focused(true)));
    let (to, from) = channel();
    // Where the test has failed the window goes after the other end.
    window.give_spares(move |spare| to.send(spare).unwrap_or_default());
    let one = |symbol: char| {
        let strokes = [Stroke::Pressed, Stroke::Released];
        strokes.map(|stroke| (u32::from(ONE), u32::from(symbol), stroke))
    };
    host.strike(test, &[ONE]);
    assert_eq!(told(&mut window, &from, 2), one('1'));
    // Its user has given it the keyboard, whose map is the one of the time.
    for signs in [['1', '!', '1', '!'], ['x', 'X', 'x', 'X'], ['1', '!', '1', '!']] {
        host.take_focus();
        host.remap(ONE, signs);
        host.give_focus(own);
        hear(&mut window, |heard| heard.last() == Some(&Event::Focused(true)));
        host.strike(test, &[ONE]);
        assert_eq!(told(&mut window, &from, 2), one(signs[0]));
        // A field in it has its own keys, and has the keyboard from the window alone.
        window.take_keys(Takes::Text);
        host.strike(test, &[ONE, SPACE]);
        assert_eq!(told(&mut window, &from, 2)[0].1, 0x20);
        window.take_keys(Takes::None);
        assert_eq!(host.focus(), own);
        // One that has been pressed for somebody is let go for that one, though a field takes the keyboard meanwhile.
        host.input(&test, PRESSED, ONE, [0, 0]);
        assert_eq!(told(&mut window, &from, 1), one(signs[0])[..1]);
        window.take_keys(Takes::Text);
        host.input(&test, LET_GO, ONE, [0, 0]);
        assert_eq!(told(&mut window, &from, 1), one(signs[0])[1..]);
        window.take_keys(Takes::None);
    }
}

/// A window within a host's in which its user writes a text of words, on a session with an input method or without one.
struct Typist {
    session: Session,
    window: Window,
    host: Host,
    test: Test,
}

/// Where the window lies in the host's, and that in the screen's corner; and where the cursor stands in it.
const CORNER: [i16; 2] = [7, 5];
const AT: Option<Part> = Some([10, 20, 12, 40]);

impl Typist {
    fn new(has: Has) -> Option<Self> {
        let (host, test) = (Host::new([200, 150])?, Test::load()?);
        host.take_focus();
        let (mut window, session) = (
            Window::within_x11(Some(&host.display), host.window, [120, 90]).unwrap(),
            Session::new(has, 0),
        );
        window.look_on(&session.address);
        hear(&mut window, |heard| heard.contains(&Event::Lost));
        host.take_to(number(&window), CORNER);
        // It may be there already.
        for place in [[41, 31], [40, 30]] {
            host.input(&test, MOVE, 0, place);
            let at = [0, 1].map(|n| f64::from(place[n] - CORNER[n]));
            let moved = Event::Pointer(Pointer::Moved(at, Modifiers::default()));
            hear(&mut window, |heard| heard.contains(&moved));
        }
        window.take_keys(Takes::Words);
        assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
        Some(Self {
            session,
            window,
            host,
            test,
        })
    }

    /// Waits until the input method has been called so many times by a name, while the window hears nothing, and says all
    /// that it has been called.
    #[track_caller]
    fn called(&mut self, name: &str, count: usize) -> Called {
        let (begin, mut called, mut heard) = (Instant::now(), Called::new(), Vec::new());
        while called.iter().filter(|(own, _)| own == name).count() < count {
            assert!(begin.elapsed() < Duration::from_secs(5), "{called:?}");
            self.window.events(&mut heard);
            let soon = Instant::now() + Duration::from_millis(5);
            wait(&mut [&mut self.window], None, None, Some(soon));
            called.extend(self.session.called());
        }
        self.window.events(&mut heard);
        assert_eq!(heard, []);
        called
    }

    /// Waits until the window has let the bus go.
    fn is_let_go(&mut self) {
        let begin = Instant::now();
        while self.session.is_heard() {
            assert!(begin.elapsed() < Duration::from_secs(5));
            self.window.events(&mut Vec::new());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Presses keys and lets them go, and says what the window hears of them until there is so much of it, for which it
    /// waits by what the window itself waits for.
    #[track_caller]
    fn strikes(&mut self, keys: &[u8], count: usize) -> Vec<Event> {
        self.host.strike(self.test, keys);
        let is_one = |event: &&Event| matches!(event, Event::Key(..) | Event::Written(_) | Event::Composed);
        let (begin, mut heard) = (Instant::now(), Vec::new());
        loop {
            self.window.events(&mut heard);
            let called = || self.session.called();
            assert!(
                begin.elapsed() < Duration::from_secs(4),
                "nothing but {heard:?} of {:?}",
                called()
            );
            let own: Vec<Event> = heard.iter().filter(is_one).copied().collect();
            if own.len() >= count {
                return own;
            }
            let last = Some(begin + Duration::from_secs(5));
            wait(&mut [&mut self.window], None, None, last);
        }
    }
}

/// What an input method is at.
fn composed(text: &str, at: [usize; 2]) -> Composition {
    Composition {
        text: text.to_owned(),
        at: Some(at[0]..at[1]),
    }
}

/// The keys by which the tests' input method is told something beside those, by their numbers: `b`, and `t` to `z`.
const B: u8 = 56;
const T: u8 = 28;
const U: u8 = 30;
const V: u8 = 55;
const W: u8 = 25;
const X: u8 = 53;
const Y: u8 = 29;
const Z: u8 = 52;

#[test]
fn a_text_is_written_by_the_input_method_where_the_cursor_stands() {
    let Some(mut typist) = Typist::new(Has::Method) else {
        return;
    };
    typist.window.write_at(AT);
    // There is something to be said, with which nobody waits.
    let begin = Instant::now();
    let last = Some(begin + Duration::from_secs(1));
    wait(&mut [&mut typist.window], None, None, last);
    assert!(begin.elapsed() < Duration::from_millis(500));
    let called = typist.called("SetCursorLocation", 1);
    let place = |[x, y]: [i32; 2]| vec![i32::from(CORNER[0]) + x, i32::from(CORNER[1]) + y, 2, 20];
    let expected = [
        ("CreateInputContext", vec![]),
        ("SetCapabilities", vec![9]),
        ("FocusIn", vec![]),
        ("SetCursorLocation", place([10, 20])),
    ];
    assert_eq!(called, expected.map(|(name, words)| (name.to_owned(), words)));
    typist.window.write_at(AT);
    typist.window.write_at(Some([14, 20, 16, 40]));
    let called = typist.called("SetCursorLocation", 1);
    assert_eq!(called, [("SetCursorLocation".to_owned(), place([14, 20]))]);
    // By the numbers that Linux has for the keys, as they are pressed and as they are let go.
    assert_eq!(typist.strikes(&[A], 1), [Event::Composed]);
    assert_eq!(typist.window.composed(), composed("a", [1, 1]));
    let called = typist.called("ProcessKeyEvent", 2);
    let strokes = [vec![0x61, 30, 0], vec![0x61, 30, 1 << 30]];
    assert_eq!(called, strokes.map(|words| ("ProcessKeyEvent".to_owned(), words)));
    assert_eq!(typist.strikes(&[B, SPACE], 2), [Event::Composed; 2]);
    assert_eq!(typist.window.composed(), composed("音色", [0, 2]));
    // All at once, whatever each of them comes to: a text that is ended, and keys of which the method makes nothing.
    let none = Modifiers::default();
    let heard = typist.strikes(&[ENTER, ENTER, SPACE, ONE, A, ESCAPE, ESCAPE], 9);
    let expected = [
        Event::Written('音'),
        Event::Written('色'),
        Event::Composed,
        Event::Key(Key::Enter, none),
        Event::Written(' '),
        Event::Written('1'),
        Event::Composed,
        Event::Composed,
        Event::Key(Key::Escape, none),
    ];
    assert_eq!(heard, expected);
    assert_eq!(typist.window.composed(), Composition::default());
    // What is hidden is there again as it is shown.
    assert_eq!(typist.strikes(&[A, V], 2), [Event::Composed; 2]);
    assert_eq!(typist.window.composed(), Composition::default());
    assert_eq!(typist.strikes(&[B], 1), [Event::Composed]);
    assert_eq!(typist.window.composed(), composed("ab", [2, 2]));
    assert_eq!(typist.strikes(&[V, W], 2), [Event::Composed; 2]);
    assert_eq!(typist.window.composed(), composed("ab", [2, 2]));
    // A key in the place of another one, and a sign that no key has.
    let heard = typist.strikes(&[Y], 2);
    assert_eq!(heard, [Event::Key(Key::Left, none), Event::Written('♫')]);
}

#[test]
fn what_is_being_written_ends_with_the_field_and_with_the_keyboard_on_x11() {
    let Some(mut typist) = Typist::new(Has::Method) else {
        return;
    };
    let names = |called: Called| -> Vec<String> { called.into_iter().map(|(name, _)| name).collect() };
    typist.window.write_at(AT);
    typist.called("SetCursorLocation", 1);
    assert_eq!(typist.strikes(&[A], 1), [Event::Composed]);
    typist.called("ProcessKeyEvent", 2);
    // What the method ends as the field is left is nobody's, nor does it come to the next one.
    typist.window.write_at(None);
    assert_eq!(typist.window.composed(), Composition::default());
    typist.window.write_at(AT);
    let called = names(typist.called("SetCursorLocation", 1));
    assert_eq!(called, ["Reset", "FocusOut", "FocusIn", "SetCursorLocation"]);
    assert_eq!(typist.strikes(&[B], 1), [Event::Composed]);
    assert_eq!(typist.window.composed(), composed("b", [1, 1]));
    // Somebody else takes the keyboard.
    typist.host.take_focus();
    let heard = hear(&mut typist.window, |heard| heard.contains(&Event::Composed));
    assert_eq!(heard, [Event::Focused(false), Event::Composed]);
    assert_eq!(typist.window.composed(), Composition::default());
    assert_eq!(names(typist.called("FocusOut", 1)).last().unwrap(), "FocusOut");
}

#[test]
fn a_key_waits_for_the_input_method_for_a_second_at_the_most() {
    let Some(mut typist) = Typist::new(Has::Method) else {
        return;
    };
    typist.window.write_at(AT);
    typist.called("SetCursorLocation", 1);
    // A word on a key is one on all before it.
    let begin = Instant::now();
    let heard = typist.strikes(&[U, ONE], 2);
    assert_eq!(heard, [Event::Written('u'), Event::Written('1')]);
    assert_eq!(typist.strikes(&[U, A], 2), [Event::Composed, Event::Written('u')]);
    // One that waits behind another goes on with that, though the method does not hear of it.
    typist.host.strike(typist.test, &[T]);
    typist.called("ProcessKeyEvent", 10);
    typist.window.write_at(None);
    // It is there before the method is told anything.
    typist.host.strike(typist.test, &[ONE]);
    typist.host.focus();
    std::thread::sleep(Duration::from_millis(20));
    let heard = typist.strikes(&[], 2);
    assert_eq!(heard, [Event::Written('t'), Event::Written('1')]);
    assert!(begin.elapsed() < Duration::from_millis(900));
    typist.window.write_at(AT);
    typist.called("SetCursorLocation", 1);
    // Those after the one of which nothing is said come after it.
    let begin = Instant::now();
    let heard = typist.strikes(&[ONE, Z, A, ONE], 4);
    let signs = ['1', 'z', 'a', '1'].map(Event::Written);
    let waited = begin.elapsed();
    let without =
        |heard: Vec<Event>| -> Vec<Event> { heard.into_iter().filter(|event| *event != Event::Composed).collect() };
    assert_eq!(without(heard), signs);
    assert!(
        waited > Duration::from_millis(900) && waited < Duration::from_secs(3),
        "{waited:?}"
    );
    // From then on keys alone write, until the user comes to another field.
    let begin = Instant::now();
    typist.window.write_at(Some([14, 20, 16, 40]));
    assert_eq!(typist.strikes(&[B], 1), [Event::Written('b')]);
    assert!(begin.elapsed() < Duration::from_millis(500));
    typist.is_let_go();
    typist.session.called();
    typist.window.write_at(None);
    typist.window.write_at(AT);
    typist.called("SetCursorLocation", 1);
    assert_eq!(typist.strikes(&[B], 1), [Event::Composed]);
}

#[test]
fn keys_alone_write_where_there_is_no_input_method_or_no_longer() {
    for has in [Has::None, Has::NoWay, Has::Silence, Has::Method] {
        let Some(mut typist) = Typist::new(has) else { return };
        // Who is told that there is none asks again in the next field.
        for _ in 0..if has == Has::None { 2 } else { 0 } {
            typist.window.write_at(AT);
            let called = typist.called("CreateInputContext", 1);
            assert_eq!(called, [("CreateInputContext".to_owned(), vec![])]);
            typist.is_let_go();
            typist.window.write_at(None);
        }
        typist.window.write_at(AT);
        if has == Has::Method {
            typist.called("SetCursorLocation", 1);
            // One that has gone is asked for once more, by the same bus, and what was being written has gone with it.
            assert_eq!(typist.strikes(&[A], 1), [Event::Composed]);
            assert_eq!(typist.strikes(&[X], 2), [Event::Composed, Event::Written('x')]);
            assert_eq!(typist.window.composed(), Composition::default());
            let called = typist.called("SetCursorLocation", 1);
            assert!(
                called.iter().any(|(name, _)| name == "CreateInputContext"),
                "{called:?}"
            );
            // The next one has nothing to show yet.
            assert_eq!(typist.strikes(&[W, A], 1), [Event::Composed]);
            assert_eq!(typist.window.composed(), composed("a", [1, 1]));
            // And then the bus goes, with a key on its way.
            let (address, other) = (String::new(), Session::new(Has::None, 0));
            drop(std::mem::replace(&mut typist.session, other));
            typist.window.look_on(&address);
            let heard = typist.strikes(&[B, ENTER], 3);
            let none = Modifiers::default();
            assert!(heard.contains(&Event::Composed), "{heard:?}");
            let keys: Vec<Event> = heard.into_iter().filter(|event| *event != Event::Composed).collect();
            assert_eq!(keys, [Event::Written('b'), Event::Key(Key::Enter, none)]);
            assert_eq!(typist.window.composed(), Composition::default());
        } else {
            assert_eq!(
                typist.strikes(&[A, B], 2),
                [Event::Written('a'), Event::Written('b')],
                "{has:?}"
            );
        }
        typist.window.write_at(None);
        assert_eq!(typist.strikes(&[ONE], 1), [Event::Written('1')]);
    }
}

#[test]
fn a_window_of_its_own_has_a_title_and_closes_as_it_is_asked_to() {
    let Some(host) = Host::new([20, 20]) else { return };
    let other = Some(host.window);
    let mut window = Window::on_x11(Some(&host.display), other, "Keptone – 音色", [300, 200]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    assert_eq!(window.size(), [300, 200]);
    let own = number(&window);
    assert_eq!(host.property(own, c"_NET_WM_NAME"), "Keptone – 音色".as_bytes());
    let close = host.atom(c"WM_DELETE_WINDOW").to_ne_bytes();
    assert_eq!(host.property(own, c"WM_PROTOCOLS"), close);
    assert_eq!(host.property(own, c"WM_TRANSIENT_FOR"), host.window.to_ne_bytes());
    host.ask_to_close(own);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Closed));
    assert_eq!(heard.iter().filter(|event| **event == Event::Closed).count(), 1);
    // One within the host's says that it is to be shown, and has nothing to be asked by.
    let window = Window::within_x11(Some(&host.display), host.window, [10, 10]).unwrap();
    let embedded = [0u32, 1].map(u32::to_ne_bytes).concat();
    assert_eq!(host.property(number(&window), c"_XEMBED_INFO"), embedded);
    assert_eq!(host.property(number(&window), c"WM_PROTOCOLS"), []);
    // No server, and no window to lie in.
    assert!(Window::on_x11(Some(c":4711"), None, "", [10, 10]).is_none());
    assert!(Window::within_x11(Some(&host.display), 0x7fff_fff0, [10, 10]).is_none());
    assert_eq!(scale_on_x11(Some(c":4711")), None);
}

#[test]
fn an_opening_is_a_window_that_the_system_has() {
    let Some(host) = Host::new([200, 150]) else { return };
    // SAFETY: X11 has numbers.
    let numbered = |number: usize| unsafe { Other::new(without_provenance_mut(number)) };
    let other = numbered(usize::try_from(host.window).unwrap());
    // The host's desktop is the one that the environment names (ci/display.sh).
    let open = |system: System, other, title| Opening::new(system, other, title, [20, 10])?.window();
    let within = open(System::X11, other, None).unwrap();
    assert_eq!(host.children(host.window), [number(&within)]);
    assert_eq!(host.size(number(&within)), [20, 10]);
    let floating = open(System::X11, other, Some("a title")).unwrap();
    let above = host.property(number(&floating), c"WM_TRANSIENT_FOR");
    assert_eq!(above, host.window.to_ne_bytes());
    assert_eq!(host.property(number(&floating), c"_NET_WM_NAME"), b"a title");
    let floating = open(System::Wayland, other, Some("a title")).unwrap();
    let place = floating.place(&Lines::default()).unwrap();
    assert!(matches!(place.raw(), Raw::Wayland(..)));
    // Nothing to lie in, and a number that is none of X11's, though its lower half is a window's.
    assert!(numbered(0).is_none());
    let far = numbered(1 << 40 | usize::try_from(host.window).unwrap());
    for other in [None, far] {
        assert!(open(System::X11, other, None).is_none());
    }
    for (system, title) in [
        (System::Wayland, None),
        (System::Win32, None),
        (System::Win32, Some("a title")),
    ] {
        assert!(Opening::new(system, other, title, [20, 10]).is_none());
    }
    // X11's desktop has a scale for all of its windows, and Wayland's one for each.
    let scales = [System::X11, System::Wayland, System::Win32].map(|system| system.scale().is_some());
    assert_eq!((scales, other.unwrap().scale()), ([true, false, false], None));
}

#[test]
fn a_window_has_the_scale_that_the_desktop_asks_for() {
    let Some(host) = Host::new([20, 20]) else { return };
    let window = Window::within_x11(Some(&host.display), host.window, [30, 20]).unwrap();
    let scale = || {
        // What the host has asked for has been done once it has an answer.
        host.atom(c"_XSETTINGS_S0");
        let scale = window.scale();
        // The same without a window.
        assert_eq!(scale_on_x11(Some(&host.display)), scale);
        scale
    };
    host.set(host.root, c"RESOURCE_MANAGER", b"");
    assert_eq!(scale(), None);
    host.set(host.root, c"RESOURCE_MANAGER", b"Xcursor.size:\t24\nXft.dpi:\t120\n");
    assert_eq!(scale(), Some(1.25));
    assert_eq!(scale_on_x11(Some(c":4711")), None);
    // Its settings go before the resources: one of them, the dots an inch, of which 1024 are one.
    let settings = [
        [0u32, 1, 1, 7 << 16].map(u32::to_ne_bytes).concat(),
        b"Xft/DPI\0".to_vec(),
        [1u32, 144 * 1024].map(u32::to_ne_bytes).concat(),
    ]
    .concat();
    host.set(host.window, c"_XSETTINGS_SETTINGS", &settings);
    assert_eq!(scale(), Some(1.25));
    host.select(c"_XSETTINGS_S0", true);
    assert_eq!(scale(), Some(1.5));
    host.select(c"_XSETTINGS_S0", false);
    for nonsense in ["0", "-96", "inf", "nan"] {
        host.set(
            host.root,
            c"RESOURCE_MANAGER",
            format!("Xft.dpi: {nonsense}\n").as_bytes(),
        );
        assert_eq!(scale(), None);
    }
    host.set(host.root, c"RESOURCE_MANAGER", b"");
}

#[test]
fn a_window_whose_server_goes_is_closed() {
    let Some(host) = Host::new([20, 20]) else { return };
    let mut window = Window::within_x11(Some(&host.display), host.window, [30, 20]).unwrap();
    host.end_owner(number(&window));
    let heard = hear(&mut window, |heard| heard.contains(&Event::Closed));
    assert_eq!(heard.iter().filter(|event| **event == Event::Closed).count(), 1);
    // Nobody waits for it any more, who would come back at once each time.
    let begin = Instant::now();
    for _ in 0..3 {
        wait(&mut [&mut window], None, None, Some(begin + Duration::from_millis(30)));
    }
    assert!(begin.elapsed() >= Duration::from_millis(30));
    // Whatever it is asked for then, nothing fails.
    window.show(&[0xff00_0000; 600], [30, 20], &[[0, 0, 30, 20]]);
    window.tick();
    window.resize([50, 50]);
    let mut heard = Vec::new();
    window.events(&mut heard);
    assert!(!heard.contains(&Event::Closed) && window.scale().is_none() && window.place(&Lines::default()).is_some());
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Windows on Windows, as a host has them ([`desktop`]).
#![cfg(windows)]

mod desktop;

use desktop::{Board, Edges, Host, Method, Number, Word, both, hear, is_seen, on_screen, pump, send, window_at};
use keptone_platform::{
    Button, Composition, Event, Key, Modifiers, Opening, Other, Pointer, Shade, System, Takes, Window, wait,
};
use keptone_sys::wait::Called;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::without_provenance_mut;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Each test has the process' windows to itself.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_lost(heard: &[Event]) -> bool {
    heard.contains(&Event::Lost)
}

/// Ends the process after some time where this is still there: two threads that wait for each other do so for ever.
struct Ends(Arc<AtomicBool>);

impl Ends {
    fn within(time: Duration) -> Self {
        let gone = Arc::new(AtomicBool::new(false));
        let (seen, begin) = (Arc::clone(&gone), Instant::now());
        std::thread::spawn(move || {
            while !seen.load(Ordering::Acquire) {
                if begin.elapsed() > time {
                    eprintln!("a test waits for ever");
                    std::process::exit(1);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Self(gone)
    }
}

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The one window in a host's.
fn only(host: &Host) -> Number {
    let children = host.children(host.window);
    assert_eq!(children.len(), 1);
    children[0]
}

#[test]
fn a_window_lies_within_the_hosts_shows_its_pixels_and_goes_with_it() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [120, 90]).unwrap();
    assert_eq!(window.size(), [120, 90]);
    let own = only(&host);
    assert_eq!(host.size(own), [120, 90]);
    let heard = hear(&mut window, is_lost);
    assert!(!heard.iter().any(|event| matches!(event, Event::Resized(_))));
    // A picture of its own for every pixel, whole and then a part of it.
    let picture = |seed: u32| -> Vec<u32> {
        (0..120 * 90)
            .map(|n: u32| 0xff00_0000 | n.wrapping_mul(seed) & 0x00ff_ffff)
            .collect()
    };
    let (first, second) = (picture(0x0013_579b), picture(0x0002_468a));
    assert!(window.show(&first, [120, 90], &[[0, 0, 120, 90]]));
    assert!(window.show(&second, [120, 90], &[[30, 20, 80, 45], [30, 45, 80, 60]]));
    host.wait_for(own, [120, 90], |x, y, pixel| {
        let within = (30..80).contains(&x) && (20..60).contains(&y);
        pixel == (if within { &second } else { &first })[120 * y + x]
    });
    // Parts that the picture has not.
    assert!(!window.show(&first, [120, 90], &[[0, 80, 120, 91]]));
    assert!(!window.show(&first, [120, 90], &[[0, 0, 121, 90]]));
    // What has gone of it, it says.
    hear(&mut window, |heard| heard.contains(&Event::Due));
    host.spoil(own, [70, 50]);
    hear(&mut window, is_lost);
    // The word for the next frame comes once for each time that it is asked for.
    for _ in 0..4 {
        window.ask();
        window.tick();
        let heard = hear(&mut window, |heard| heard.contains(&Event::Due));
        assert_eq!(heard, [Event::Due]);
    }
    window.resize([150, 60]);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Resized([150, 60])));
    assert!(!heard.contains(&Event::Due) && window.size() == [150, 60]);
    assert_eq!(host.size(own), [150, 60]);
    // A size that somebody else gives it is another too.
    host.resize(own, [145, 75]);
    host.resize(own, [140, 70]);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Resized([140, 70])));
    assert!(!heard.contains(&Event::Resized([145, 75])) && window.size() == [140, 70]);
    // There is a pixel at the least.
    host.resize(own, [0, 0]);
    hear(&mut window, |heard| heard.contains(&Event::Resized([1, 1])));
    // The host's window goes, and takes it along.
    host.close();
    let heard = hear(&mut window, |heard| heard.contains(&Event::Closed));
    assert_eq!(heard.iter().filter(|event| **event == Event::Closed).count(), 1);
    // Whatever it is asked for then, nothing fails.
    assert!(!window.show(&first, [120, 90], &[[0, 0, 120, 90]]));
    window.resize([50, 50]);
    assert_eq!(window.scale(), Some(1.0));
}

#[test]
fn a_window_goes_with_its_owner_on_the_thread_that_has_opened_it() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let module = (&raw const HERE).addr();
    for n in 0..3 {
        let mut window = Window::within(host.other(), [20, 10]).unwrap();
        let mut other = (n == 1).then(|| Window::within(host.other(), [30, 10]).unwrap());
        let owner = window.owner().unwrap();
        assert!(window.owner().is_none());
        // Another thread has the rest of it, shows something, and lets it go.
        let shows = std::thread::spawn(move || {
            assert!(window.show(&[0xff12_3456; 200], [20, 10], &[[0, 0, 20, 10]]));
        });
        shows.join().unwrap();
        let own = *host.children(host.window).last().unwrap();
        assert_eq!(host.pixels(own, [20, 10]), [0xff12_3456; 200]);
        drop(owner);
        assert_eq!(host.children(host.window).len(), usize::from(n == 1));
        // The class stays for as long as there is a window of it.
        assert_eq!(desktop::has_class(module, "Keptone"), n == 1);
        // One that nobody has asked for goes with the window.
        drop(other.take());
        assert_eq!(host.children(host.window), []);
        assert!(!desktop::has_class(module, "Keptone"));
    }
    // One whose window has gone with the host's.
    let mut window = Window::within(host.other(), [20, 10]).unwrap();
    let owner = window.owner();
    host.close();
    drop(owner);
    assert!(!desktop::has_class(module, "Keptone"));
    // There is nothing to lie in.
    // SAFETY: Windows' handles are numbers.
    let nowhere = unsafe { Other::new(without_provenance_mut(0x7ff0)) }.unwrap();
    assert!(Window::within(nowhere, [20, 10]).is_none());
    assert!(!desktop::has_class(module, "Keptone"));
}

unsafe extern "C" {
    /// Where this program lies in memory.
    #[link_name = "__ImageBase"]
    safe static HERE: u8;
}

const PRIMARY_DOWN: u32 = 0x201;
const PRIMARY_UP: u32 = 0x202;
const SECONDARY_DOWN: u32 = 0x204;
const SECONDARY_UP: u32 = 0x205;
const MIDDLE_DOWN: u32 = 0x207;
const MIDDLE_UP: u32 = 0x208;
const MOVE: u32 = 0x200;

#[test]
fn a_window_hears_the_pointer() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    let own = only(&host);
    hear(&mut window, is_lost);
    let heard = |window: &mut Window| {
        let mut heard = Vec::new();
        window.events(&mut heard);
        heard
    };
    let none = Modifiers::default();
    let moved = |at: [f64; 2]| Event::Pointer(Pointer::Moved(at, none));
    let left = Event::Pointer(Pointer::Left);
    // One place after another is the last one's, and one that comes again is none.
    for at in [[10, 20], [11, 20], [40, 30]] {
        send(own, MOVE, 0, both(at));
    }
    assert_eq!(heard(&mut window), [moved([40.0, 30.0])]);
    send(own, MOVE, 0, both([40, 30]));
    assert_eq!(heard(&mut window), []);
    // The system says at once that the pointer is elsewhere, as it is in truth.
    hear(&mut window, |heard| heard == [left]);
    let buttons = [
        (PRIMARY_DOWN, PRIMARY_UP, Button::Primary),
        (SECONDARY_DOWN, SECONDARY_UP, Button::Secondary),
        (MIDDLE_DOWN, MIDDLE_UP, Button::Middle),
    ];
    let (at, there) = (both([40, 30]), [40.0, 30.0]);
    for (n, (down, up, button)) in buttons.into_iter().enumerate() {
        send(own, down, 0, at);
        assert_eq!(desktop::capture(None), own);
        send(own, up, 0, at);
        assert_eq!(desktop::capture(None), 0);
        let expected = [Pointer::Pressed(button, there, none), Pointer::Released(button, there)].map(Event::Pointer);
        let told = heard(&mut window);
        // The first says where it is.
        assert_eq!(told[usize::from(n == 0)..], expected);
        // One that has been pressed elsewhere.
        send(own, up, 0, at);
        assert_eq!(heard(&mut window), []);
    }
    // The keys, of which the message has two and the thread the third.
    desktop::hold(0x12, true);
    send(own, PRIMARY_DOWN, 1 | 4, at);
    desktop::hold(0x12, false);
    let keys = |shift, control, alt| Modifiers { shift, control, alt };
    let pressed = |keys| Event::Pointer(Pointer::Pressed(Button::Primary, there, keys));
    assert_eq!(heard(&mut window)[0], pressed(keys(true, false, true)));
    // A motion has them too, also the one with which a button is let go.
    let moved = |at: [f64; 2], keys| Event::Pointer(Pointer::Moved(at, keys));
    send(own, MOVE, 1 | 8, both([41, 30]));
    send(own, PRIMARY_UP, 4, both([42, 30]));
    send(own, MOVE, 0, at);
    let released = Event::Pointer(Pointer::Released(Button::Primary, [42.0, 30.0]));
    let expected = [
        moved([41.0, 30.0], keys(false, true, false)),
        moved([42.0, 30.0], keys(true, false, false)),
        released,
        moved(there, none),
    ];
    assert_eq!(heard(&mut window), expected);
    // The wheel, whose places are the screen's, by whole notches and parts of them.
    let [x, y] = on_screen(own, [40, 30]);
    let on_screen = both([x, y].map(|at| i16::try_from(at).unwrap()));
    for (what, turned, by) in [
        (0x20a, 120, [0.0, -1.0]),
        (0x20a, -30, [0.0, 0.25]),
        (0x20e, 240, [2.0, 0.0]),
    ] {
        send(own, what, both([8, turned]).cast_unsigned(), on_screen);
        let scrolled = Event::Pointer(Pointer::Scrolled(by, there, keys(false, true, false)));
        assert_eq!(heard(&mut window), [scrolled]);
    }
}

/// The system's numbers for some keys.
const TAB: usize = 0x09;
const ENTER: usize = 0x0d;
const SHIFT: usize = 0x10;
const CONTROL: usize = 0x11;
const ALT: usize = 0x12;
const ESCAPE: usize = 0x1b;
const SPACE: usize = 0x20;
const A: usize = 0x41;
const F1: usize = 0x70;

/// What a window hears of the keyboard until there is so much of it.
fn typed(window: &mut Window, count: usize) -> Vec<Event> {
    let is_one = |event: &&Event| matches!(event, Event::Key(..) | Event::Written(_) | Event::Focused(_));
    let heard = hear(window, |heard| heard.iter().filter(is_one).count() >= count);
    heard.iter().filter(is_one).copied().collect()
}

#[test]
fn a_window_has_the_keyboard_for_as_long_as_it_takes_it() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    host.take_focus();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    let own = only(&host);
    hear(&mut window, is_lost);
    let both = |keys: &[usize]| -> Vec<[usize; 2]> { keys.iter().flat_map(|key| [[0, *key], [1, *key]]).collect() };
    host.strike(&[A]);
    assert_eq!(host.struck(), both(&[A]));
    let keys = |shift, control, alt| Modifiers { shift, control, alt };
    let none = Modifiers::default();
    for _ in 0..2 {
        window.take_keys(Takes::Text);
        window.take_keys(Takes::Text);
        assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
        assert_eq!(host.focus(), own);
        host.strike(&[A, 0x31, ENTER]);
        desktop::hold(SHIFT, true);
        host.strike(&[A, 0x31, ESCAPE]);
        desktop::hold(CONTROL, true);
        host.strike(&[A, ESCAPE]);
        desktop::hold_all(&[]);
        let expected = [
            Event::Written('a'),
            Event::Written('1'),
            Event::Key(Key::Enter, none),
            Event::Written('A'),
            Event::Written('!'),
            Event::Key(Key::Escape, keys(true, false, false)),
            Event::Key(Key::Letter('a'), keys(false, true, false)),
            Event::Key(Key::Escape, keys(false, true, false)),
        ];
        assert_eq!(typed(&mut window, 8), expected);
        // A click on it changes nothing about who has it back.
        host.click(own, [30, 40]);
        window.take_keys(Takes::None);
        assert_eq!(typed(&mut window, 1), [Event::Focused(false)]);
        assert_eq!((host.focus(), host.struck()), (host.window, vec![]));
        host.strike(&[ENTER]);
        assert_eq!(host.struck(), both(&[ENTER]));
    }
    // One who has taken it from the window meanwhile keeps it, until the user comes back to the window.
    window.take_keys(Takes::Text);
    typed(&mut window, 1);
    host.take_focus();
    assert_eq!(typed(&mut window, 1), [Event::Focused(false)]);
    window.take_keys(Takes::Text);
    pump();
    assert_eq!(host.focus(), host.window);
    host.click(own, [30, 40]);
    assert_eq!(typed(&mut window, 1), [Event::Focused(true)]);
    host.give_focus(host.root);
    window.take_keys(Takes::None);
    pump();
    assert_eq!(host.focus(), host.root);
    // And then a click is no more than that.
    host.click(own, [30, 40]);
    assert_eq!(host.focus(), host.root);
    for goes in [false, true] {
        // What a host gives to the window itself, the one around that hears of, whoever had the keyboard before.
        host.give_focus(own);
        host.strike(&[ENTER]);
        assert_eq!(host.struck(), both(&[ENTER]));
        // Another one of the host's windows has it back, and what a field has no use for, also as the window goes.
        host.give_focus(host.root);
        window.take_keys(Takes::Text);
        hear(&mut window, |heard| heard.contains(&Event::Focused(true)));
        host.strike(&[SPACE]);
        assert_eq!(desktop::struck(host.root), both(&[SPACE]));
        if goes {
            drop(window.owner());
        } else {
            window.take_keys(Takes::None);
            hear(&mut window, |heard| heard.contains(&Event::Focused(false)));
        }
        assert_eq!(host.focus(), host.root);
    }
}

#[test]
fn a_window_has_the_keyboard_of_one_that_has_gone_go_to_the_host_s() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut windows = [(); 2].map(|()| Window::within(host.other(), [50, 50]).unwrap());
    for window in &mut windows {
        window.take_keys(Takes::Text);
        hear(window, |heard| heard.contains(&Event::Focused(true)));
    }
    let [mut first, mut second] = windows;
    drop(first.owner());
    second.take_keys(Takes::None);
    hear(&mut second, |heard| heard.contains(&Event::Focused(false)));
    assert_eq!(host.focus(), host.window);
}

#[test]
fn a_window_that_has_the_keyboard_takes_other_keys_as_its_user_goes_on() {
    /// Among them two digits, one of them of the block at the right, and a sign.
    const EVERY: [usize; 7] = [SPACE, A, TAB, 0x31, 0x69, 0xbd, ENTER];
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    host.take_focus();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    hear(&mut window, is_lost);
    let both = |keys: &[usize]| -> Vec<[usize; 2]> { keys.iter().flat_map(|key| [[0, *key], [1, *key]]).collect() };
    let [tab, enter] = [Key::Tab, Key::Enter].map(|key| Event::Key(key, Modifiers::default()));
    let [blank, a, one, nine, less] = [' ', 'a', '1', '9', '-'].map(Event::Written);
    let focused = Event::Focused(true);
    for (takes, has, spares) in [
        (Takes::Ways, vec![focused, tab, enter], vec![SPACE, A, 0x31, 0x69, 0xbd]),
        (Takes::Numbers, vec![tab, one, nine, less, enter], vec![SPACE, A]),
        (Takes::Text, vec![a, tab, one, nine, less, enter], vec![SPACE]),
        (Takes::Words, vec![blank, a, tab, one, nine, less, enter], vec![]),
        (Takes::Ways, vec![tab, enter], vec![SPACE, A, 0x31, 0x69, 0xbd]),
    ] {
        window.take_keys(takes);
        pump();
        desktop::hold_all(&[]);
        host.strike(&EVERY);
        assert_eq!(typed(&mut window, has.len()), has, "{takes:?}");
        assert_eq!(host.struck(), both(&spares), "{takes:?}");
    }
    // What a key writes is seen as it is pressed, with those held that are.
    window.take_keys(Takes::Numbers);
    pump();
    desktop::hold_all(&[SHIFT]);
    host.strike(&[0x31]);
    desktop::hold_all(&[CONTROL]);
    host.strike(&[0x5a, 0x43]);
    desktop::hold_all(&[]);
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    assert_eq!(typed(&mut window, 1), [Event::Key(Key::Letter('z'), control)]);
    assert_eq!(host.struck(), both(&[0x31, 0x43]));
}

#[test]
fn a_window_s_keys_are_a_field_s_own_and_the_others_the_host_s() {
    const WRITTEN: u32 = 0x102;
    const WHICH_KEYS: u32 = 0x87;
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    host.take_focus();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    let own = only(&host);
    hear(&mut window, is_lost);
    assert!(Method::of(host.window).is_some() && Method::of(own).is_none());
    assert_eq!(send(own, WHICH_KEYS, 0, 0), 0);
    // One to which the host has given the keyboard hands all of it on.
    host.give_focus(own);
    host.strike(&[A, ENTER]);
    let all = [[0, A], [1, A], [0, ENTER], [1, ENTER]];
    assert_eq!(
        (host.struck(), typed(&mut window, 1)),
        (all.to_vec(), vec![Event::Focused(true)])
    );
    host.take_focus();
    typed(&mut window, 1);
    window.take_keys(Takes::Text);
    typed(&mut window, 1);
    // Every key is to come here, also where the host's windows are dialogues.
    assert_eq!(send(own, WHICH_KEYS, 0, 0), 4);
    let mut heard_of = |keys: &[usize], held: &[usize]| {
        desktop::hold_all(held);
        host.strike(keys);
        desktop::hold_all(&[]);
        let mut heard = Vec::new();
        window.events(&mut heard);
        (heard, host.struck())
    };
    // What a field has no use for goes to whoever had the keyboard before, as it is pressed and as it is let go.
    for (keys, held) in [
        (&[SPACE, F1][..], &[][..]),
        (&[0x5a, 0x32, 0xbb, TAB], &[CONTROL]),
        (&[SHIFT, CONTROL], &[SHIFT]),
    ] {
        let both = keys.iter().flat_map(|key| [[0, *key], [1, *key]]).collect();
        assert_eq!(heard_of(keys, held), (vec![], both), "{keys:x?}");
    }
    let none = Modifiers::default();
    for (key, meaning) in [
        (0x08, Key::Backspace),
        (TAB, Key::Tab),
        (0x21, Key::PageUp),
        (0x22, Key::PageDown),
        (0x23, Key::End),
        (0x24, Key::Home),
        (0x25, Key::Left),
        (0x26, Key::Up),
        (0x27, Key::Right),
        (0x28, Key::Down),
        (0x2e, Key::Delete),
    ] {
        assert_eq!(
            heard_of(&[key], &[]),
            (vec![Event::Key(meaning, none)], vec![]),
            "{key:x}"
        );
    }
    // The block of digits, and a key that writes something with both of them held, as many a keyboard has it.
    let digits = [0x60, 0x69, 0x6e, 0x6d].map(|key| heard_of(&[key], &[]));
    assert_eq!(
        digits,
        ['0', '9', '.', '-'].map(|sign| (vec![Event::Written(sign)], vec![]))
    );
    assert_eq!(heard_of(&[A], &[CONTROL, ALT]), (vec![], vec![]));
    // A sign that comes in two halves, none of which is one, and signs that write nothing.
    let mut written = |units: &[u16]| {
        for unit in units {
            send(own, WRITTEN, usize::from(*unit), 1);
        }
        let mut heard = Vec::new();
        window.events(&mut heard);
        heard
    };
    assert_eq!(written(&[0xd834, 0xdd1e]), [Event::Written('\u{1d11e}')]);
    assert_eq!(written(&[0xd834, 0x37]), [Event::Written('7')]);
    assert_eq!(written(&[0xdd1e, 0x38]), [Event::Written('8')]);
    assert_eq!(written(&[0x01, 0x08, 0x0d, 0x1b, 0x20, 0x7f]), []);
    // Nor is any of them the window's once it does not take them.
    window.take_keys(Takes::None);
    typed(&mut window, 1);
    send(own, WRITTEN, 0x37, 1);
    let mut heard = Vec::new();
    window.events(&mut heard);
    assert_eq!(heard, []);
}

#[test]
fn a_pointer_that_has_pressed_is_heard_of_beyond_the_windows_sides() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    let own = only(&host);
    hear(&mut window, is_lost);
    let mut heard = Vec::new();
    let (at, beyond) = (both([40, 30]), both([-7, 120]));
    let released = |button, at| Event::Pointer(Pointer::Released(button, at));
    let left = Event::Pointer(Pointer::Left);
    // Until the last button is let go.
    send(own, PRIMARY_DOWN, 0, at);
    send(own, MIDDLE_DOWN, 0, at);
    // The system's word that it has left is none meanwhile.
    pump();
    window.events(&mut heard);
    assert_eq!(heard.len(), 3);
    heard.clear();
    send(own, MOVE, 0, beyond);
    send(own, PRIMARY_UP, 0, beyond);
    assert_eq!(desktop::capture(None), own);
    window.events(&mut heard);
    let there = [-7.0, 120.0];
    let moved = Event::Pointer(Pointer::Moved(there, Modifiers::default()));
    assert_eq!(heard, [moved, released(Button::Primary, there)]);
    heard.clear();
    send(own, MIDDLE_UP, 0, beyond);
    window.events(&mut heard);
    assert_eq!(heard, [released(Button::Middle, there), left]);
    heard.clear();
    // Another window takes the pointer to itself, and with it what is held.
    send(own, SECONDARY_DOWN, 0, at);
    window.events(&mut heard);
    heard.clear();
    assert_eq!(desktop::capture(Some(host.window)), own);
    window.events(&mut heard);
    assert_eq!(heard, [released(Button::Secondary, [40.0, 30.0]), left]);
    heard.clear();
    send(own, SECONDARY_UP, 0, at);
    window.events(&mut heard);
    assert_eq!(heard, []);
}

#[test]
fn a_window_of_its_own_has_a_title_and_closes_as_it_is_asked_to() {
    const SIZE: u32 = 5;
    const CLOSE: u32 = 0x10;
    const RESCALED: u32 = 0x2e0;
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let name = "Keptone – 音色";
    let mut window = Window::floating(Some(host.other()), name, [300, 200]).unwrap();
    let own = desktop::find(name);
    assert_eq!(desktop::title(own), name);
    assert_eq!(desktop::owner(own), host.window);
    // The pixels are those within its frame.
    assert_eq!((window.size(), host.size(own)), ([300, 200], [300, 200]));
    let Edges([left, top, right, bottom]) = desktop::frame(own);
    assert!(right - left > 300 && bottom - top > 200);
    hear(&mut window, is_lost);
    window.resize([240, 160]);
    hear(&mut window, |heard| heard.contains(&Event::Resized([240, 160])));
    assert_eq!(host.size(own), [240, 160]);
    // Made small by its user, it keeps the size that it had.
    send(own, SIZE, 1, 0);
    let mut heard = Vec::new();
    window.events(&mut heard);
    assert_eq!((heard, window.size()), (vec![], [240, 160]));
    // On another display it has the edges that the system says, and that one's scale.
    let edges = Edges([20, 30, 620, 430]);
    let there = (&raw const edges).expose_provenance().cast_signed();
    send(own, RESCALED, 0x0090_0090, there);
    assert_eq!(desktop::frame(own), edges);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Rescaled(1.0)));
    assert!(heard.iter().any(|event| matches!(event, Event::Resized(_))));
    send(own, CLOSE, 0, 0);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Closed));
    assert_eq!(heard.iter().filter(|event| **event == Event::Closed).count(), 1);
    assert_eq!(desktop::find(name), 0);
    // Another one above none.
    let window = Window::floating(None, name, [300, 200]).unwrap();
    assert_eq!(desktop::owner(desktop::find(name)), 0);
    drop(window);
    assert_eq!(desktop::find(name), 0);
}

#[test]
fn a_window_within_another_hears_of_that_ones_display() {
    const RESCALED_WITHIN: u32 = 0x2e3;
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    hear(&mut window, is_lost);
    // The tests' program has said nothing of scales, so that the system draws its windows larger by itself.
    let scales = [System::Win32.scale(), host.other().scale(), window.scale()];
    assert_eq!(scales, [Some(1.0); 3]);
    send(only(&host), RESCALED_WITHIN, 0, 0);
    let mut heard = Vec::new();
    window.events(&mut heard);
    assert_eq!(heard, [Event::Rescaled(1.0)]);
}

#[test]
fn an_opening_is_a_window_that_the_system_has() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let other = Some(host.other());
    for system in [System::Win32, System::X11, System::Wayland] {
        let is_here = system == System::Win32;
        assert_eq!([false, true].map(|is_floating| system.has(is_floating)), [is_here; 2]);
        assert_eq!(system.scale().is_some(), is_here);
        for title in [None, Some("a title")] {
            let opening = Opening::new(system, other, title, [300, 200]);
            assert_eq!(opening.is_some(), is_here);
            let window = opening.and_then(Opening::window);
            assert_eq!(window.map(|window| window.size()), is_here.then_some([300, 200]));
        }
    }
    let given = [false, true].map(System::given);
    assert_eq!(given, [Some(System::Win32); 2]);
    // One within another needs that, and a floating one none.
    assert!(Opening::new(System::Win32, None, None, [20, 10]).is_none());
    assert!(Opening::new(System::Win32, None, Some("a title"), [300, 200]).is_some());
    // SAFETY: null.
    assert!(unsafe { Other::new(without_provenance_mut(0)) }.is_none());
}

#[test]
fn a_window_s_own_thread_does_what_another_asks_for() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let opening = || Opening::new(System::Win32, Some(host.other()), None, [100, 80]).unwrap();
    let count = Rc::new(Cell::new(0));
    let first = opening();
    let counts = Rc::clone(&count);
    let attendant = first.attend_by(move || counts.set(counts.get() + 1)).unwrap();
    assert!(first.attend_by(|| ()).is_none());
    let window = first.window().unwrap();
    // As the thread comes to it, once for all that have asked before.
    for done in 1..=3 {
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| (0..20).for_each(|_| attendant.call()));
            }
        });
        assert_eq!(count.get(), done - 1);
        pump();
        assert_eq!(count.get(), done);
        pump();
        assert_eq!(count.get(), done);
    }
    // For as long as the window is there.
    attendant.call();
    drop(window);
    pump();
    attendant.call();
    pump();
    assert_eq!((count.get(), Rc::strong_count(&count)), (3, 1));
    // It may take its own window with it.
    let own = Rc::new(RefCell::new(None));
    let another = opening();
    let taken = Rc::clone(&own);
    let attendant = another.attend_by(move || drop(taken.take())).unwrap();
    *own.borrow_mut() = another.window();
    assert_eq!(host.children(host.window).len(), 1);
    attendant.call();
    pump();
    assert_eq!((host.children(host.window), Rc::strong_count(&own)), (vec![], 1));
}

#[test]
fn a_wait_ends_by_a_call_by_a_time_and_by_what_a_window_hears() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut windows = [0; 2].map(|_| Window::within(host.other(), [100, 100]).unwrap());
    let own = host.children(host.window);
    let mut heard = Vec::new();
    pump();
    for window in &mut windows {
        window.events(&mut heard);
    }
    let (short, far) = (Duration::from_millis(20), Duration::from_secs(5));
    let mut waits = |caller: Option<&Called>, longest: Duration| {
        let begin = Instant::now();
        let mut windows: Vec<&mut Window> = windows.iter_mut().collect();
        wait(&mut windows, caller, None, Some(begin + longest));
        begin.elapsed()
    };
    assert!((short..far).contains(&(waits(None, short) + Duration::from_millis(1))));
    let (mut waiting, caller) = Called::new().unwrap();
    caller.call();
    assert!(waits(Some(&waiting), far) < far);
    assert!(waiting.take());
    // The second window hears of the pointer.
    send(own[0], MOVE, 0, both([1, 1]));
    assert!(waits(None, far) < far);
}

#[test]
fn a_window_is_told_at_the_pace_of_the_display() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    hear(&mut window, is_lost);
    let begin = Instant::now();
    for _ in 0..30 {
        window.tick();
        let mut heard = Vec::new();
        while heard != [Event::Due] {
            wait(&mut [&mut window], None, None, Some(begin + Duration::from_secs(3)));
            window.events(&mut heard);
        }
    }
    // Of any display between 24 and 1000 Hz, where nobody keeps the processor from it.
    let each = begin.elapsed() / 30;
    assert!(
        (Duration::from_millis(1)..Duration::from_millis(60)).contains(&each),
        "{each:?}"
    );
}

#[test]
fn a_thread_answers_for_its_windows_while_it_waits_for_another() {
    let _alone = alone();
    let _ends = Ends::within(Duration::from_secs(20));
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [100, 100]).unwrap();
    let own = only(&host);
    hear(&mut window, is_lost);
    let (mut waiting, caller) = Called::new().unwrap();
    // The other one waits for the window's word before it calls.
    let other = std::thread::spawn(move || {
        send(own, MOVE, 0, both([5, 6]));
        caller.call();
    });
    waiting.wait();
    assert!(waiting.take());
    other.join().unwrap();
    let mut heard = Vec::new();
    window.events(&mut heard);
    assert_eq!(
        heard,
        [Event::Pointer(Pointer::Moved([5.0, 6.0], Modifiers::default()))]
    );
}

#[test]
fn who_draws_by_a_graphics_processor_has_a_window_of_its_own_within() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [120, 90]).unwrap();
    let own = only(&host);
    let [within] = host.children(own)[..] else { panic!() };
    assert_eq!(host.size(within), [120, 90]);
    hear(&mut window, is_lost);
    // It is seen as long as somebody draws there.
    for _ in 0..2 {
        assert!(!is_seen(within));
        let place = window.place().unwrap();
        assert_eq!(place.raw().addr(), within);
        hear(&mut window, is_lost);
        assert!(is_seen(within));
        // The pointer is the other one's, and so is what the user does with it.
        assert_eq!(window_at(on_screen(own, [60, 40])), own);
        drop(place);
        hear(&mut window, is_lost);
    }
    assert!(!is_seen(within));
    // It has the other one's size, whoever gives it.
    window.resize([150, 60]);
    hear(&mut window, |heard| heard.contains(&Event::Resized([150, 60])));
    assert_eq!(host.size(within), [150, 60]);
    host.resize(own, [33, 44]);
    assert_eq!(host.size(within), [33, 44]);
    // One with a frame has one within it too, as large as what is within the frame.
    let mut framed = Window::floating(None, "drawn on", [300, 200]).unwrap();
    let place = framed.place().unwrap();
    assert_eq!(host.size(place.raw().addr()), [300, 200]);
    framed.resize([310, 210]);
    hear(&mut framed, |heard| heard.contains(&Event::Resized([310, 210])));
    assert_eq!(host.size(place.raw().addr()), [310, 210]);
    drop(framed);
    pump();
    assert!(place.raw().is_null());
    // The host's window goes, and there is no place any more.
    let place = window.place().unwrap();
    host.close();
    assert!(place.raw().is_null() && window.place().is_none());
    drop(place);
    hear(&mut window, |heard| heard.contains(&Event::Closed));
}

#[test]
fn a_window_goes_by_the_word_for_each_frame_where_there_is_one() {
    /// Before somebody looks for the reason that no word has come, which is after a second.
    const SOON: Duration = Duration::from_millis(900);
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut windows = [(); 2].map(|()| Window::within(host.other(), [20, 20]).unwrap());
    for window in &mut windows {
        hear(window, is_lost);
    }
    let places = windows.each_ref().map(|window| window.place().unwrap());
    // Without one, a display takes any number of them.
    assert!((0..3).all(|_| places[0].takes()));
    let words = places.each_ref().map(|place| {
        let (word, object) = Word::new();
        place.go_by(object);
        word
    });
    let is_due = |window: &mut Window| {
        let mut heard = Vec::new();
        window.events(&mut heard);
        heard.contains(&Event::Due)
    };
    for turn in 0..6 {
        assert!(!places[0].takes() && !places[1].takes());
        for window in &mut windows {
            window.tick();
        }
        // Longer than a frame takes.
        let until = Instant::now() + Duration::from_millis(60);
        while Instant::now() < until {
            wait(&mut windows.each_mut(), None, None, Some(until));
            assert!(!windows.iter_mut().any(is_due));
        }
        // The word for one of them ends the wait of all, and is that one's.
        let this = turn % 2;
        let begin = Instant::now();
        std::thread::scope(|threads| {
            threads.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                words[this].give();
            });
            while !is_due(&mut windows[this]) {
                wait(&mut windows.each_mut(), None, None, None);
                assert!(begin.elapsed() < SOON);
            }
        });
        assert!(!is_due(&mut windows[1 - this]));
        // It is there until a frame is given to the display, however often it is asked for.
        windows[this].tick();
        while !is_due(&mut windows[this]) {
            wait(&mut windows.each_mut(), None, None, None);
            assert!(begin.elapsed() < SOON);
        }
        assert!(places[this].takes() && !places[this].takes());
        // The other one's comes before anybody waits for it.
        words[1 - this].give();
        assert!(is_due(&mut windows[1 - this]) && places[1 - this].takes());
    }
    // Where it never comes, somebody looks for the reason after a while.
    windows[0].ask();
    let begin = Instant::now();
    while !is_due(&mut windows[0]) {
        wait(&mut windows.each_mut(), None, None, None);
    }
    let time = begin.elapsed();
    assert!((SOON..Duration::from_secs(5)).contains(&time), "{time:?}");
    // Once nobody draws there, the window goes by the desktop's clock again.
    drop(places);
    let begin = Instant::now();
    windows[0].tick();
    while !is_due(&mut windows[0]) {
        wait(&mut windows.each_mut(), None, None, None);
    }
    assert!(begin.elapsed() < SOON);
}

// SAFETY: the declarations of winreg.h.
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegSetKeyValueW(
        key: *mut c_void,
        place: *const u16,
        name: *const u16,
        kind: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
    fn RegDeleteKeyValueW(key: *mut c_void, place: *const u16, name: *const u16) -> i32;
    fn RegDeleteTreeW(key: *mut c_void, place: *const u16) -> i32;
}

/// A key of the user's in the registry, of the tests' own, which goes with this.
struct Registered(String);

impl Registered {
    const OWN: usize = 0xffff_ffff_8000_0001;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Gives the value that says whether programs are to be light a number, or takes it away.
    fn set(&self, value: Option<u32>) {
        let (own, place) = (without_provenance_mut(Self::OWN), Self::wide(&self.0));
        let name = Self::wide("AppsUseLightTheme");
        let failed = value.map_or_else(
            // SAFETY: the names are there, and end with a 0.
            || unsafe { RegDeleteKeyValueW(own, place.as_ptr(), name.as_ptr()) },
            // SAFETY: as above, and so is the number, a `REG_DWORD` of four bytes.
            |value| unsafe { RegSetKeyValueW(own, place.as_ptr(), name.as_ptr(), 4, (&raw const value).cast(), 4) },
        );
        assert_eq!(failed, 0);
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        let place = Self::wide(&self.0);
        // SAFETY: the name is there, and ends with a 0.
        unsafe { RegDeleteTreeW(without_provenance_mut(Self::OWN), place.as_ptr()) };
    }
}

#[test]
fn the_registry_says_whether_everything_is_to_be_dark_and_as_that_changes() {
    let _ends = Ends::within(Duration::from_secs(20));
    let own = Registered(format!(r"Software\keptone-test-{}", std::process::id()));
    // Without such a key nobody says any.
    let mut none = Shade::at(&own.0);
    assert_eq!(none.is_dark(), None);
    own.set(Some(0));
    assert_eq!(none.is_dark(), None);
    let mut shade = Shade::at(&own.0);
    assert_eq!(shade.is_dark(), Some(true));
    for (value, is_dark) in [
        (Some(1), Some(false)),
        (Some(0), Some(true)),
        (None, None),
        (Some(1), Some(false)),
    ] {
        own.set(value);
        let begin = Instant::now();
        while shade.is_dark() != is_dark {
            // A wait ends by the change alone.
            wait(&mut [], None, Some(&shade), None);
            assert!(begin.elapsed() < Duration::from_secs(5), "{value:?}");
        }
        // And there is nothing more to be heard of it.
        let begin = Instant::now();
        let mut waits = 0;
        while begin.elapsed() < Duration::from_millis(40) {
            wait(&mut [], None, Some(&shade), Some(begin + Duration::from_millis(40)));
            assert_eq!(shade.is_dark(), is_dark);
            waits += 1;
        }
        assert!(waits < 6, "{waits}");
    }
    // The system's own, whatever it says.
    let mut system = Shade::new();
    assert_eq!(system.is_dark(), system.is_dark());
}

/// What a window hears of a text that is written until there is so much of it.
fn composed(window: &mut Window, count: usize) -> (Vec<Event>, Composition) {
    let is_one = |event: &&Event| matches!(event, Event::Written(_) | Event::Composed);
    let heard = hear(window, |heard| heard.iter().filter(is_one).count() >= count);
    (heard.iter().filter(is_one).copied().collect(), window.composed())
}

#[test]
fn a_text_is_written_by_the_input_method_where_the_cursor_stands() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [120, 90]).unwrap();
    let own = only(&host);
    window.take_keys(Takes::Words);
    hear(&mut window, |heard| heard.contains(&Event::Focused(true)));
    // None before a text is written, and the system's from then on, which lays what there is to choose from beside it.
    assert!(Method::of(own).is_none());
    let place = [10, 20, 12, 40];
    for place in [place, [30, 20, 32, 40], place] {
        window.write_at(Some(place));
        pump();
        assert_eq!(Method::of(own).unwrap().place(), Some(place));
    }
    let none = Composition::default();
    let text = |text: &str| Composition {
        text: text.to_owned(),
        at: None,
    };
    let has = |composition: &Composition, text: &str| composition.text == text;
    if Method::of(own).unwrap().compose("おんしょく") {
        let (heard, composition) = composed(&mut window, 1);
        assert!(
            heard == [Event::Composed] && has(&composition, "おんしょく"),
            "{heard:?} {composition:?}"
        );
        // The system shows nothing of it, and a sign may have two words.
        Method::of(own).unwrap().compose("音\u{1f3b9}");
        let (heard, composition) = composed(&mut window, 1);
        assert!(
            heard == [Event::Composed] && has(&composition, "音\u{1f3b9}"),
            "{heard:?} {composition:?}"
        );
        assert!(composition.at.is_none_or(|at| at.end <= 2));
        Method::of(own).unwrap().end(true);
        let expected = [Event::Written('音'), Event::Written('\u{1f3b9}'), Event::Composed];
        assert_eq!(composed(&mut window, 3), (expected.to_vec(), none.clone()));
        // What its user drops is gone.
        Method::of(own).unwrap().compose("a");
        composed(&mut window, 1);
        Method::of(own).unwrap().end(false);
        assert_eq!(composed(&mut window, 1), (vec![Event::Composed], none.clone()));
        // So is what is being written where the method says that it has ended a text, and no more (`GCS_RESULTSTR`).
        Method::of(own).unwrap().compose("c");
        composed(&mut window, 1);
        send(own, 0x10f, 0, 0x800);
        let (heard, composition) = composed(&mut window, 1);
        assert_eq!((heard.last(), composition), (Some(&Event::Composed), none.clone()));
        // And where the field is left.
        Method::of(own).unwrap().compose("b");
        assert!(has(&composed(&mut window, 1).1, "b"));
        window.write_at(None);
        assert_eq!(composed(&mut window, 1), (vec![Event::Composed], none));
    } else {
        eprintln!(
            "the system has no input method that can be told what to write: {:?}",
            text("")
        );
        window.write_at(None);
    }
    pump();
    assert!(Method::of(own).is_none());
    // A key that is the method's is nobody else's.
    let _ = host.struck();
    send(own, 0x100, 0xe5, 0);
    send(own, 0x101, 0xe5, 0);
    assert_eq!(host.struck(), Vec::<[usize; 2]>::new());
}

#[test]
fn a_text_goes_to_the_clipboard_and_comes_from_it() {
    let _alone = alone();
    let host = Host::new([200, 150]).unwrap();
    let mut window = Window::within(host.other(), [120, 90]).unwrap();
    let words = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
    let come = |window: &mut Window| {
        window.paste();
        hear(window, |heard| heard.contains(&Event::Pasted));
        let text = window.pasted();
        assert_eq!(window.pasted(), None);
        text.unwrap()
    };
    // Each line ends there as Windows' do.
    for (text, there, back) in [
        ("音色 1", "音色 1", "音色 1"),
        ("", "", ""),
        (
            "two\nlines\r\nand more",
            "two\r\nlines\r\nand more",
            "two\nlines\nand more",
        ),
    ] {
        // Of two at once the last one is there, and nothing of what somebody else has copied.
        Board::open(host.window).add_another();
        assert!(Board::open(host.window).has_another());
        window.copy("another one");
        window.copy(text);
        hear(&mut window, |_| Board::open(host.window).words() == Some(words(there)));
        assert!(!Board::open(host.window).has_another());
        assert_eq!(come(&mut window), back);
    }
    // What somebody else has copied, up to its end, of which a half of a sign is none.
    Board::open(host.window).put(Some(&[0x97f3, 0xd800, 0x0d, 0x0a, 0x41, 0, 0x42]));
    assert_eq!(come(&mut window), "音\u{fffd}\nA");
    // Nothing comes of nothing.
    Board::open(host.window).put(None);
    window.paste();
    let (begin, mut heard) = (Instant::now(), Vec::new());
    while begin.elapsed() < Duration::from_millis(50) {
        pump();
        window.events(&mut heard);
    }
    assert!(!heard.contains(&Event::Pasted) && window.pasted().is_none());
    // Somebody who has it open is waited for.
    let (open, is_open) = std::sync::mpsc::channel();
    let other = host.window;
    let holds = std::thread::spawn(move || {
        let _board = Board::open(other);
        open.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(30));
    });
    is_open.recv().unwrap();
    window.copy("after that");
    hear(&mut window, |_| {
        Board::open(host.window).words() == Some(words("after that"))
    });
    holds.join().unwrap();
    // A text stays where its window has gone.
    drop(window.owner());
    assert_eq!(Board::open(host.window).words(), Some(words("after that")));
}

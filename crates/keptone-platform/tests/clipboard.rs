// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Texts that are copied in a window and come to others, and back (docs/DESIGN.md §8.1): on X11 against another client
//! that goes by the conventions for selections \[ICCCM\] word by word, and from window to window. Wayland's are among the
//! tests of its windows.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
mod host;

use host::{Host, Test, hear, number};
use keptone_platform::{Event, Pointer, Takes, Window};
use std::ffi::CStr;
use std::time::{Duration, Instant};

/// Events of the server's about selections and properties, by their numbers.
const PROPERTY: u8 = 28;
const CLEARED: u8 = 29;
const ASKED: u8 = 30;
const GIVEN: u8 = 31;

/// The types that every server knows by these numbers.
const ATOM: u32 = 4;
const INTEGER: u32 = 19;
const STRING: u32 = 31;

const CLIPBOARD: &CStr = c"CLIPBOARD";
const UTF8: &CStr = c"UTF8_STRING";
const PLACE: &CStr = c"A_PLACE";

fn word(event: &[u8; 32], at: usize) -> u32 {
    u32::from_ne_bytes([event[at], event[at + 1], event[at + 2], event[at + 3]])
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_ne_bytes(*word))
        .collect()
}

/// Another client, which has nothing to do but to listen, beside a window of ours.
struct Other<'a> {
    host: &'a Host,
    said: Vec<[u8; 32]>,
}

impl Other<'_> {
    /// The next event of a kind that the other client has, once the window has had its time to do what it does.
    fn next(&mut self, window: &mut Window, kind: u8) -> [u8; 32] {
        let begin = Instant::now();
        loop {
            self.said.extend(self.host.heard_of(&[PROPERTY, CLEARED, ASKED, GIVEN]));
            if let Some(place) = self.said.iter().position(|event| event[0] & 0x7f == kind) {
                return self.said.remove(place);
            }
            window.events(&mut Vec::new());
            assert!(begin.elapsed() < Duration::from_secs(20), "nothing of {kind}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Asks the window for its text as something, and says what comes, with its type: none where that is refused.
    fn ask(&mut self, window: &mut Window, target: &CStr) -> Option<(u32, Vec<u8>)> {
        self.host.convert(CLIPBOARD, target, Some(PLACE));
        let event = self.next(window, GIVEN);
        assert_eq!(
            [word(&event, 8), word(&event, 12)],
            [self.host.window, self.host.atom(CLIPBOARD)]
        );
        assert_eq!(word(&event, 16), self.host.atom(target));
        let property = word(&event, 20);
        if property == 0 {
            return None;
        }
        assert_eq!(property, self.host.atom(PLACE));
        let came = self.host.take(self.host.window, PLACE);
        self.said.clear();
        // What it is told of is there.
        assert!(came.is_some());
        came
    }

    /// The time by the server's clock, which that says with every change of a property.
    fn time(&mut self, window: &mut Window) -> u32 {
        self.said.clear();
        let name = self.host.atom(c"A_CLOCK");
        self.host.put(self.host.window, name, INTEGER, &[0; 4]);
        loop {
            let event = self.next(window, PROPERTY);
            if word(&event, 8) == name {
                return word(&event, 12);
            }
        }
    }

    /// Hears what the window asks for, and gives it a property of a type, or refuses, as it does whatever anybody else
    /// asks for, such as the desktop.
    fn answer(&mut self, window: &mut Window, given: Option<(u32, &[u8])>) -> (u32, u32) {
        let own = number(window);
        let [time, requestor, selection, target, property] = loop {
            let asked = self.next(window, ASKED);
            let asked = [4, 12, 16, 20, 24].map(|at| word(&asked, at));
            let [time, requestor, selection, target, _] = asked;
            if requestor == own {
                break asked;
            }
            self.host.tell(requestor, [31, time, requestor, selection, target, 0]);
        };
        assert_eq!(selection, self.host.atom(CLIPBOARD));
        if let Some((kind, bytes)) = given {
            self.host.put(requestor, property, kind, bytes);
        }
        let property = if given.is_some() { property } else { 0 };
        self.host
            .tell(requestor, [31, time, requestor, selection, target, property]);
        (target, property)
    }
}

#[test]
fn a_text_is_handed_out_by_the_conventions() {
    let Some(host) = Host::new([200, 150]) else { return };
    let mut window = Window::within_x11(Some(&host.display), host.window, [20, 10]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let mut other = Other {
        host: &host,
        said: Vec::new(),
    };
    host.listen(host.window);
    for (text, latin) in [
        ("音色 1", None),
        ("caf\u{e9}\n", Some(&b"caf\xe9\n"[..])),
        ("", Some(b"")),
    ] {
        window.copy(text);
        assert_eq!(host.owner(CLIPBOARD), number(&window));
        let (kind, targets) = other.ask(&mut window, c"TARGETS").unwrap();
        let mut expected = [c"TARGETS", c"MULTIPLE", c"TIMESTAMP", UTF8, c"text/plain;charset=utf-8"]
            .map(|name| host.atom(name))
            .to_vec();
        expected.extend(latin.map(|_| STRING));
        assert_eq!((kind, words(&targets)), (ATOM, expected));
        for target in [UTF8, c"text/plain;charset=utf-8"] {
            let own = (host.atom(target), text.as_bytes().to_vec());
            assert_eq!(other.ask(&mut window, target), Some(own));
        }
        let own = latin.map(|latin| (STRING, latin.to_vec()));
        assert_eq!(other.ask(&mut window, c"STRING"), own);
        let (kind, since) = other.ask(&mut window, c"TIMESTAMP").unwrap();
        assert_eq!((kind, since.len()), (INTEGER, 4));
        for none in [c"PIXMAP", c"image/png"] {
            assert_eq!(other.ask(&mut window, none), None);
        }
        // Several at once: pairs of what is asked for and the property to which it is to go.
        let pairs = [UTF8, c"ONE", c"PIXMAP", c"TWO", c"TIMESTAMP", c"THREE"].map(|name| host.atom(name));
        let list = pairs.map(u32::to_ne_bytes).concat();
        host.put(host.window, host.atom(PLACE), host.atom(c"ATOM_PAIR"), &list);
        let (kind, had) = other.ask(&mut window, c"MULTIPLE").unwrap();
        let mut expected = pairs;
        expected[3] = 0;
        assert_eq!((kind, words(&had)), (host.atom(c"ATOM_PAIR"), expected.to_vec()));
        assert_eq!(
            host.take(host.window, c"ONE"),
            Some((host.atom(UTF8), text.as_bytes().to_vec()))
        );
        assert_eq!(host.take(host.window, c"TWO"), None);
        assert_eq!(host.take(host.window, c"THREE"), Some((INTEGER, since)));
        // By the conventions of old, with no name for the property.
        host.convert(CLIPBOARD, UTF8, None);
        assert_eq!(word(&other.next(&mut window, GIVEN), 20), host.atom(UTF8));
        assert_eq!(host.take(host.window, UTF8).unwrap().1, text.as_bytes());
    }
    // Somebody else copies something: the window has nothing more to give.
    host.select(CLIPBOARD, true);
    assert_eq!(host.owner(CLIPBOARD), host.window);
    host.select(CLIPBOARD, false);
    host.convert(CLIPBOARD, UTF8, Some(PLACE));
    assert_eq!(word(&other.next(&mut window, GIVEN), 20), 0);
}

/// A text is on the clipboard since its user has pressed a key or a button for it, by the server's own clock.
#[test]
fn a_text_is_there_since_what_its_user_has_done() {
    let (Some(host), Some(test)) = (Host::new([200, 150]), Test::load()) else {
        return;
    };
    host.take_focus();
    let mut window = Window::within_x11(Some(&host.display), host.window, [120, 90]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    host.input(&test, 6, 0, [40, 30]);
    window.take_keys(Takes::Text);
    hear(&mut window, |heard| heard.contains(&Event::Focused(true)));
    let mut other = Other {
        host: &host,
        said: Vec::new(),
    };
    host.listen(host.window);
    // The shorter the time around it the more the two say: of some within one millisecond it is that one.
    let mut shortest = u32::MAX;
    for round in 0..40 {
        let before = other.time(&mut window);
        let is_done = if round % 2 == 0 {
            host.strike(test, &[38]);
            |event: &Event| matches!(event, Event::Written('a'))
        } else {
            host.input(&test, 4, 1, [0, 0]);
            host.input(&test, 5, 1, [0, 0]);
            |event: &Event| matches!(event, Event::Pointer(Pointer::Pressed(..)))
        };
        // By the same connection, and so after it.
        host.put(host.window, host.atom(c"A_CLOCK"), INTEGER, &[0; 4]);
        hear(&mut window, |heard| heard.iter().any(is_done));
        let after = word(&other.next(&mut window, PROPERTY), 12);
        window.copy("a text");
        let (_, since) = other.ask(&mut window, c"TIMESTAMP").unwrap();
        let since = words(&since)[0];
        assert!((before..=after).contains(&since), "{since} of {before} to {after}");
        shortest = shortest.min(after - before);
    }
    assert!(shortest <= 1, "{shortest} ms");
}

#[test]
fn a_text_comes_from_another_client_in_one_piece_or_in_several() {
    let Some(host) = Host::new([200, 150]) else { return };
    let mut window = Window::within_x11(Some(&host.display), host.window, [20, 10]).unwrap();
    hear(&mut window, |heard| heard.contains(&Event::Lost));
    let mut other = Other {
        host: &host,
        said: Vec::new(),
    };
    let own = number(&window);
    let come = |window: &mut Window| {
        hear(window, |heard| heard.contains(&Event::Pasted));
        let text = window.pasted();
        assert_eq!(window.pasted(), None);
        text.unwrap()
    };
    host.select(CLIPBOARD, true);
    let utf8 = host.atom(UTF8);
    for text in ["音色 1", "", "two\nlines"] {
        window.paste();
        assert_eq!(other.answer(&mut window, Some((utf8, text.as_bytes()))).0, utf8);
        assert_eq!(come(&mut window), text);
        // Taken out of its place.
        assert_eq!(host.take(own, c"KEPTONE_CLIPBOARD"), None);
    }
    // One who has nothing in Unicode is asked for what X11 had before.
    window.paste();
    assert_eq!(other.answer(&mut window, None).0, utf8);
    assert_eq!(other.answer(&mut window, Some((STRING, b"caf\xe9"))).0, STRING);
    assert_eq!(come(&mut window), "caf\u{e9}");
    window.paste();
    other.answer(&mut window, None);
    other.answer(&mut window, None);
    // In pieces, which may end anywhere: each comes once the one before has gone.
    host.listen(own);
    let text = "音色の名前, in pieces";
    let (pieces, place) = (host.atom(c"INCR"), host.atom(c"KEPTONE_CLIPBOARD"));
    let is_taken = |other: &mut Other<'_>, window: &mut Window| {
        while {
            let event = other.next(window, PROPERTY);
            [word(&event, 4), word(&event, 8), u32::from(event[16])] != [own, place, 1]
        } {}
    };
    for size in [1, 5, 100] {
        window.paste();
        other.said.clear();
        other.answer(&mut window, Some((pieces, &10u32.to_ne_bytes())));
        is_taken(&mut other, &mut window);
        for piece in text.as_bytes().chunks(size).chain([&b""[..]]) {
            assert_eq!(window.pasted(), None);
            host.put(own, place, utf8, piece);
            is_taken(&mut other, &mut window);
        }
        assert_eq!(window.pasted().as_deref(), Some(text));
    }
    // Where nobody has anything nothing comes of it.
    host.select(CLIPBOARD, false);
    window.paste();
    let (begin, mut heard) = (Instant::now(), Vec::new());
    while begin.elapsed() < Duration::from_millis(50) {
        window.events(&mut heard);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!heard.contains(&Event::Pasted));
}

#[test]
fn a_text_of_any_length_goes_from_window_to_window() {
    let Some(host) = Host::new([200, 150]) else { return };
    let window = || Window::within_x11(Some(&host.display), host.window, [20, 10]).unwrap();
    let [mut one, mut two] = [window(), window()];
    // The last ones are longer than any request of the server's.
    for length in [0, 1, 70_000, 5_000_000, 40_000_000] {
        let text: String = ('a'..='z').cycle().take(length).collect();
        one.copy(&text);
        for to_itself in [false, true] {
            let to = if to_itself { &mut one } else { &mut two };
            to.paste();
            let (begin, mut heard) = (Instant::now(), Vec::new());
            while !heard.contains(&Event::Pasted) {
                one.events(&mut heard);
                two.events(&mut heard);
                assert!(begin.elapsed() < Duration::from_secs(20), "{length}");
            }
            let to = if to_itself { &mut one } else { &mut two };
            assert!(to.pasted().is_some_and(|came| came == text), "{length}");
        }
    }
}

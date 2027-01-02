// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Windows on Wayland, on a compositor of the tests' own ([`compositor`]).
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
mod compositor;
#[allow(dead_code, reason = "each test takes a part of it")]
mod host;
#[allow(dead_code, reason = "each test takes a part of it")]
mod hosted;

use compositor::{ALL, BARE, Compositor, HOST, MAP, Say, Seen, Side};
use host::hear;
use hosted::Connection;
use keptone_platform::{
    Button, Composition, Event, Key, Modifiers, Part, Pointer, Spare, Stroke, System, Takes, Window, wait,
};
use std::ffi::CString;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Whether there is a library of Wayland's, which the CI has.
fn is_there() -> bool {
    Window::on_wayland(Some(c"/keptone/has/no/such/socket"), "", [1, 1]).is_none()
}

fn open(compositor: &Compositor, size: [u32; 2]) -> Window {
    Window::on_wayland(Some(&compositor.socket), "Keptone – 音色", size).expect("libwayland-client is there")
}

/// A picture with another pixel at every place.
fn picture(seed: u32, [wide, high]: [u32; 2]) -> Vec<u32> {
    (0..wide * high)
        .map(|n| 0xff00_0000 | n.wrapping_mul(seed) & 0x00ff_ffff)
        .collect()
}

#[test]
fn a_window_shows_its_pixels_and_goes() {
    assert!(is_there());
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [120, 90]);
    assert_eq!((window.size(), window.scale()), ([120, 90], Some(1.0)));
    let (one, two) = (picture(0x0013_579b, [120, 90]), picture(0x0002_468a, [120, 90]));
    // Whole, then a part of it, then another part, then very many: what each of the two pictures in memory lacks comes to
    // it.
    let many: Vec<[u32; 4]> = (0..45)
        .flat_map(|n| [[n, 2 * n, n + 1, 2 * n + 1], [60 + n, 7, 61 + n, 9]])
        .collect();
    let some = [[0, 0, 120, 90], [30, 20, 80, 60], [0, 85, 120, 90], [100, 0, 101, 90]].map(|part| vec![part]);
    let mut right = vec![0; 120 * 90];
    let shows = some.into_iter().chain([many, vec![[3, 3, 4, 4]], vec![[5, 5, 6, 6]]]);
    for (n, parts) in shows.enumerate() {
        let from = if n % 2 == 0 { &one } else { &two };
        for part in &parts {
            for y in part[1]..part[3] {
                for x in part[0]..part[2] {
                    let at = usize::try_from(120 * y + x).unwrap();
                    right[at] = from[at];
                }
            }
        }
        assert!(window.show(&right, [120, 90], &parts));
        hear(&mut window, |heard| heard == [Event::Due]);
        let count = u32::try_from(n).unwrap() + 1;
        compositor.wait_for("a picture", |seen| seen.shown.count == count);
        let sides = |part: &[u32; 4]| part.map(|side| i32::try_from(side).unwrap());
        let changed = parts.iter().map(sides);
        let changed: Vec<[i32; 4]> = changed
            .map(|[left, top, end, bottom]| [left, top, end - left, bottom - top])
            .collect();
        compositor.look(|seen| {
            assert!(seen.shown.pixels == right && seen.shown.size == [120, 90], "{n}");
            assert!(seen.shown.screen == right, "{n}");
            assert_eq!(seen.shown.changed, changed);
            // The format whose first byte says nothing.
            assert_eq!(seen.shown.format, 1);
            assert_eq!(seen.shown.destination, Some([120, 90]));
            assert_eq!(seen.shown.geometry, Some([0, 0, 120, 90]));
        });
    }
    compositor.look(|seen| {
        assert_eq!(
            (seen.title.as_str(), seen.name.as_str()),
            ("Keptone – 音色", "jp.yumakakei.keptone")
        );
        // The desktop is asked to draw the frame.
        assert_eq!(seen.decoration, Some(2));
    });
    // The word comes without a picture as well, once.
    window.tick();
    hear(&mut window, |heard| heard == [Event::Due]);
    compositor.say(Say::Ping(4711));
    compositor.say(Say::Close);
    hear(&mut window, |heard| heard == [Event::Closed]);
    compositor.wait_for("an answer", |seen| seen.answered == [4711]);
    drop(window);
    compositor.wait_for("the client's end", |seen| seen.ended);
}

#[test]
fn a_window_takes_the_size_and_the_scale_that_the_desktop_gives_it() {
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [120, 90]);
    let show = |window: &mut Window, count: u32| {
        let size = window.size();
        let right = picture(0x0001_0203, size);
        assert!(window.show(&right, size, &[[0, 0, size[0], size[1]]]));
        hear(window, |heard| heard.contains(&Event::Due));
        compositor.wait_for("a picture", |seen| seen.shown.count == count);
        compositor.look(|seen| assert!(seen.shown.pixels == right && seen.shown.size == size));
    };
    show(&mut window, 1);
    compositor.say(Say::Configure(201, 77));
    hear(&mut window, |heard| heard == [Event::Resized([201, 77])]);
    show(&mut window, 2);
    // One and a half pixels for each unit: the window stays as large, with more pixels, to whole ones.
    compositor.say(Say::Scale(180));
    let resized = Event::Resized([302, 116]);
    hear(&mut window, |heard| heard == [Event::Rescaled(1.5), resized]);
    show(&mut window, 3);
    compositor.look(|seen| {
        assert_eq!(seen.shown.destination, Some([201, 77]));
        assert_eq!(seen.shown.geometry, Some([0, 0, 201, 77]));
        assert_eq!(seen.acknowledged.len(), 2);
    });
    // The host's own word is in pixels.
    window.resize([150, 60]);
    hear(&mut window, |heard| heard == [Event::Resized([150, 60])]);
    show(&mut window, 4);
    compositor.look(|seen| assert_eq!(seen.shown.destination, Some([100, 40])));
    // The same again changes nothing, and a word without a size leaves it.
    compositor.say(Say::Configure(100, 40));
    compositor.say(Say::Configure(0, 0));
    compositor.say(Say::Scale(180));
    window.tick();
    assert_eq!(hear(&mut window, |heard| heard.contains(&Event::Due)), [Event::Due]);
}

#[test]
fn a_window_has_a_whole_scale_where_the_desktop_has_no_other() {
    // Another one that offers a scale with a fraction, but nothing to give a surface a size with.
    let without: [&[(&str, u32)]; 2] = [
        &[("wl_compositor", 6), ("wl_shm", 1), ("xdg_wm_base", 1)],
        &[
            ("wl_compositor", 5),
            ("wl_shm", 1),
            ("xdg_wm_base", 1),
            ("wp_fractional_scale_manager_v1", 1),
        ],
    ];
    for (n, has) in without.into_iter().enumerate() {
        let compositor = Compositor::new(has);
        let mut window = open(&compositor, [50, 40]);
        if n == 0 {
            compositor.say(Say::WholeScale(2));
            hear(&mut window, |heard| {
                heard == [Event::Rescaled(2.0), Event::Resized([100, 80])]
            });
        } else {
            compositor.say(Say::Scale(180));
        }
        let size = window.size();
        assert!(window.show(&picture(3, size), size, &[[0, 0, size[0], size[1]]]));
        hear(&mut window, |heard| heard == [Event::Due]);
        let scale = if n == 0 { 2 } else { 1 };
        compositor.look(|seen| {
            assert_eq!(seen.shown.whole_scale, scale);
            assert_eq!(seen.shown.geometry, Some([0, 0, 50, 40]));
            assert_eq!(seen.shown.size, [100, 80].map(|side| side / if n == 0 { 1 } else { 2 }));
        });
    }
    // One that is too old for a picture's own pixels, and one without windows.
    let unfit: [&[(&str, u32)]; 2] = [
        &[("wl_compositor", 3), ("wl_shm", 1), ("xdg_wm_base", 1)],
        &[("wl_compositor", 6), ("wl_shm", 1)],
    ];
    for has in unfit {
        let compositor = Compositor::new(has);
        assert!(Window::on_wayland(Some(&compositor.socket), "", [5, 5]).is_none());
    }
}

/// Whether a window has answered what the compositor has asked it last.
fn answers(compositor: &Compositor, serial: u32) -> impl Fn(&[Event]) -> bool {
    move |_| compositor.look(|seen| seen.answered.last() == Some(&serial))
}

/// Has a compositor say something, of which its window hears these events and no other.
fn hears(compositor: &Compositor, window: &mut Window, says: &[Say], events: &[Pointer]) {
    for what in says {
        compositor.say(*what);
    }
    // All of it has come once the window answers what it is asked after that.
    let serial = compositor
        .look(|seen| seen.answered.last().copied())
        .map_or(100, |last| last + 1);
    compositor.say(Say::Ping(serial));
    let events: Vec<Event> = events.iter().copied().map(Event::Pointer).collect();
    let mut heard = hear(window, answers(compositor, serial));
    // One place after another is the last one's, where they come together.
    heard.dedup_by(|next, before| {
        let moved = |event: &Event| matches!(event, Event::Pointer(Pointer::Moved(..)));
        let both = moved(next) && moved(before);
        *before = if both { *next } else { *before };
        both
    });
    assert_eq!(heard, events, "{says:?}");
}

#[test]
fn a_window_hears_the_pointer_at_its_pixels() {
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [100, 100]);
    compositor.say(Say::Scale(240));
    hear(&mut window, |heard| heard.contains(&Event::Rescaled(2.0)));
    compositor.wait_for("a pointer", |seen| seen.pointers == 1);
    let mut heard_of = |says: &[Say], events: &[Pointer]| hears(&compositor, &mut window, says, events);
    let none = Modifiers::default();
    let at = [20.5, 41.0];
    heard_of(
        &[Say::Enter(5.0, 6.0), Say::Move(10.25, 20.5)],
        &[Pointer::Moved(at, none)],
    );
    for (number, button) in [
        (0x110, Button::Primary),
        (0x111, Button::Secondary),
        (0x112, Button::Middle),
    ] {
        let both = [Pointer::Pressed(button, at, none), Pointer::Released(button, at)];
        heard_of(
            &[
                Say::Button(number, true),
                Say::Button(number, false),
                Say::Button(0x115, true),
            ],
            &both,
        );
    }
    let shift = Modifiers { shift: true, ..none };
    let control = Modifiers { control: true, ..none };
    let alt = Modifiers { alt: true, ..none };
    let scrolled = |by, keys| [Pointer::Scrolled(by, at, keys)];
    heard_of(&[Say::Modifiers(1), Say::Wheel(2, -1)], &scrolled([-1.0, 2.0], shift));
    heard_of(&[Say::Modifiers(4), Say::Wheel(-1, 0)], &scrolled([0.0, -1.0], control));
    heard_of(&[Say::Modifiers(8), Say::Fingers(-30.0)], &scrolled([0.0, -2.0], alt));
    // A motion has them too. Of places one after another the last counts.
    heard_of(&[Say::Move(3.0, 2.0)], &[Pointer::Moved([6.0, 4.0], alt)]);
    heard_of(
        &[Say::Modifiers(0), Say::Move(1.0, 2.0)],
        &[Pointer::Moved([2.0, 4.0], none)],
    );
    let (begin, far) = (Instant::now(), Duration::from_secs(5));
    let mut heard = Vec::new();
    // Again, where they have not come together.
    while heard != [Event::Pointer(Pointer::Moved(at, none))] {
        assert!(begin.elapsed() < far, "{heard:?}");
        heard.clear();
        for x in [3.0, 5.0, 7.0, 10.25] {
            compositor.say(Say::Move(x, 20.5));
        }
        std::thread::sleep(Duration::from_millis(20));
        wait(&mut [&mut window], None, None, Some(begin + far));
        window.events(&mut heard);
    }
    let mut heard_of = |says: &[Say], events: &[Pointer]| hears(&compositor, &mut window, says, events);
    heard_of(&[Say::Leave], &[Pointer::Left]);
    // A compositor that takes the pointer to itself lets go of what it holds, of which nothing more is heard.
    let held = [
        Say::Enter(1.0, 1.0),
        Say::Button(0x110, true),
        Say::Button(0x112, true),
        Say::Button(0x112, false),
        Say::Leave,
        Say::Enter(1.0, 1.0),
        Say::Leave,
    ];
    let there = [2.0; 2];
    let told = [
        Pointer::Moved(there, none),
        Pointer::Pressed(Button::Primary, there, none),
        Pointer::Pressed(Button::Middle, there, none),
        Pointer::Released(Button::Middle, there),
        Pointer::Released(Button::Primary, there),
        Pointer::Left,
        Pointer::Moved(there, none),
        Pointer::Left,
    ];
    heard_of(&held, &told);
    // What it does elsewhere is nobody's here.
    heard_of(
        &[
            Say::Move(1.0, 1.0),
            Say::Button(0x110, true),
            Say::Wheel(1, 1),
            Say::Enter(1.0, 1.0),
        ],
        &[Pointer::Moved([2.0; 2], none)],
    );
    // The pointer has its arrow each time that it comes.
    let is_arrow = |[_, shape]: &[u32; 2]| *shape == 1;
    compositor.wait_for("four arrows", |seen| {
        seen.shapes.len() == 4 && seen.shapes.iter().all(is_arrow)
    });
    // A seat that loses its pointer and has another one later.
    for what in [Say::Seat(2), Say::Seat(3), Say::Ping(5)] {
        compositor.say(what);
    }
    let heard = hear(&mut window, answers(&compositor, 5));
    assert_eq!(heard, []);
    compositor.say(Say::Enter(3.0, 4.0));
    let moved = Event::Pointer(Pointer::Moved([6.0, 8.0], none));
    assert_eq!(hear(&mut window, |heard| !heard.is_empty()), [moved]);
    compositor.wait_for("another pointer with its arrow", |seen| {
        seen.pointers == 2 && seen.shapes.len() == 5
    });
    drop(window);
    compositor.wait_for("the client's end", |seen| seen.ended);
}

/// `1`, the tabulator's key, `a`, the right arrow, the space bar and the left Shift, by Linux' numbers.
const ONE: u32 = 2;
const TAB: u32 = 15;
const A: u32 = 30;
const RIGHT: u32 = 106;
const SPACE: u32 = 57;
const SHIFT: u32 = 42;
/// `a` is pressed, and let go.
const PRESS: Say = Say::Key(A, true);
const RELEASE: Say = Say::Key(A, false);
/// The keyboard's map, of the one form that there is.
const KEYS: Say = Say::Map(1, MAP);

/// A window on a desktop with a keyboard, of which its user makes use.
struct Typist {
    compositor: Compositor,
    window: Window,
    serial: u32,
}

impl Typist {
    fn new() -> Self {
        let compositor = Compositor::new(ALL);
        let window = Window::on_wayland(Some(&compositor.socket), "", [40, 30]).unwrap();
        let mut typist = Self {
            compositor,
            window,
            serial: 10,
        };
        typist.sits();
        typist
    }

    /// Has a keyboard come, of which the window hears before that has a map.
    fn sits(&mut self) {
        assert_eq!(self.hears(&[Say::Seat(3)]), []);
        assert_eq!(self.hears(&[KEYS]), []);
    }

    /// What the window hears of all that the compositor says.
    fn hears(&mut self, says: &[Say]) -> Vec<Event> {
        self.serial += 1;
        for what in says.iter().copied().chain([Say::Ping(self.serial)]) {
            self.compositor.say(what);
        }
        hear(&mut self.window, answers(&self.compositor, self.serial))
    }

    /// What it hears in a tenth of a second without another word.
    fn rests(&mut self) -> Vec<Event> {
        let (end, mut heard) = (Instant::now() + Duration::from_millis(100), Vec::new());
        while Instant::now() < end {
            wait(&mut [&mut self.window], None, None, Some(end));
            self.window.events(&mut heard);
        }
        heard
    }
}

#[test]
fn a_window_hears_the_keys_while_its_user_has_gone_to_it() {
    let mut typist = Typist::new();
    // Nobody wants them yet.
    let heard = typist.hears(&[Say::Focus(true), PRESS, RELEASE]);
    assert_eq!(heard, [Event::Focused(true)]);
    typist.window.take_keys(Takes::Text);
    let none = Modifiers::default();
    let heard = typist.hears(&[PRESS, RELEASE, Say::Key(RIGHT, true), Say::Key(RIGHT, false)]);
    assert_eq!(heard, [Event::Written('a'), Event::Key(Key::Right, none)]);
    let heard = typist.hears(&[Say::Key(SHIFT, true), Say::Modifiers(1), PRESS, Say::Key(RIGHT, true)]);
    let shift = Modifiers { shift: true, ..none };
    assert_eq!(heard, [Event::Written('A'), Event::Key(Key::Right, shift)]);
    let control = Modifiers { control: true, ..none };
    let heard = typist.hears(&[Say::Modifiers(4), PRESS]);
    assert_eq!(heard, [Event::Key(Key::Letter('a'), control)]);
    // Those that are latched and locked do the same to the signs, and another group is another language's.
    for (held, sign) in [([0, 1, 0, 0], 'A'), ([0, 0, 1, 0], 'A'), ([0, 0, 0, 1], '\u{444}')] {
        assert_eq!(typist.hears(&[Say::Held(held), PRESS]), [Event::Written(sign)]);
    }
    // Without a map that is one, and of the form that is known, no key means anything.
    typist.hears(&[Say::Modifiers(0)]);
    for map in [Say::Map(1, "a map of the world"), Say::Map(0, MAP)] {
        assert_eq!(typist.hears(&[map, PRESS]), []);
        assert_eq!(typist.hears(&[KEYS, PRESS]), [Event::Written('a')]);
    }
    // Once the user has gone elsewhere they are another window's.
    let heard = typist.hears(&[RELEASE, Say::Focus(false), PRESS, RELEASE]);
    assert_eq!(heard, [Event::Focused(false)]);
    // A keyboard that goes is the window's no longer, and another one begins anew.
    typist.hears(&[Say::Focus(true)]);
    assert_eq!(typist.hears(&[Say::Seat(1)]), [Event::Focused(false)]);
    typist.sits();
    let heard = typist.hears(&[Say::Focus(true), PRESS]);
    assert_eq!(heard, [Event::Focused(true), Event::Written('a')]);
}

#[test]
fn a_window_that_has_the_keyboard_takes_other_keys_as_its_user_goes_on() {
    let mut typist = Typist::new();
    let (to, from) = channel();
    typist
        .window
        .give_spares(move |spare: Spare| to.send(spare).unwrap_or_default());
    typist.hears(&[Say::Focus(true)]);
    let [tab, right] = [Key::Tab, Key::Right].map(|key| Event::Key(key, Modifiers::default()));
    let [blank, a, one] = [' ', 'a', '1'].map(Event::Written);
    for (takes, has, spares) in [
        (Takes::None, vec![], vec![SPACE, A, TAB, ONE, RIGHT]),
        (Takes::Ways, vec![tab, right], vec![SPACE, A, ONE]),
        (Takes::Numbers, vec![tab, one, right], vec![SPACE, A]),
        (Takes::Text, vec![a, tab, one, right], vec![SPACE]),
        (Takes::Words, vec![blank, a, tab, one, right], vec![]),
        (Takes::Ways, vec![tab, right], vec![SPACE, A, ONE]),
    ] {
        typist.window.take_keys(takes);
        let strokes = [SPACE, A, TAB, ONE, RIGHT].map(|key| [Say::Key(key, true), Say::Key(key, false)]);
        assert_eq!(typist.hears(strokes.as_flattened()), has, "{takes:?}");
        let told: Vec<u32> = from.try_iter().map(|spare| spare.key - 8).collect();
        let expected: Vec<u32> = spares.iter().flat_map(|key| [*key; 2]).collect();
        assert_eq!(told, expected, "{takes:?}");
    }
}

#[test]
fn a_key_goes_on_while_it_is_held() {
    let mut typist = Typist::new();
    typist.window.take_keys(Takes::Text);
    let count = |heard: &[Event], event: Event| heard.iter().filter(|other| **other == event).count();
    let (right, sign) = (Event::Key(Key::Right, Modifiers::default()), Event::Written('a'));
    // After 60 ms and every one from then on, by the compositor's word, and the last one alone.
    typist.hears(&[Say::Focus(true), Say::Repeat(1_000, 60)]);
    let begin = Instant::now();
    let heard = typist.hears(&[Say::Key(RIGHT, true), PRESS]);
    assert_eq!((count(&heard, right), count(&heard, sign)), (1, 1));
    // Whoever waits for the window hears of it in time.
    let mut heard = Vec::new();
    while count(&heard, sign) < 25 {
        wait(&mut [&mut typist.window], None, None, None);
        typist.window.events(&mut heard);
    }
    let (gone, times) = (begin.elapsed(), Duration::from_millis(84)..Duration::from_millis(1_400));
    assert!(times.contains(&gone), "{gone:?}");
    assert_eq!(count(&heard, right), 0);
    // Another one that is let go, or that changes others, leaves it going on, and it ends as it is let go itself.
    typist.hears(&[Say::Key(RIGHT, false), Say::Key(SHIFT, true), Say::Modifiers(1)]);
    hear(&mut typist.window, |heard| count(heard, Event::Written('A')) > 3);
    typist.hears(&[Say::Modifiers(0), Say::Key(SHIFT, false), RELEASE]);
    assert_eq!(typist.rests(), []);
    // The space bar is not a field's own, however long it is held.
    assert_eq!(typist.hears(&[Say::Key(SPACE, true)]), []);
    assert_eq!(typist.rests(), []);
    // None goes on once nobody wants them any more, or once the user or the keyboard has gone.
    typist.hears(&[PRESS]);
    typist.window.take_keys(Takes::None);
    assert_eq!(typist.rests(), []);
    typist.window.take_keys(Takes::Text);
    for goes in [Say::Focus(false), Say::Seat(1)] {
        typist.hears(&[Say::Focus(true), RELEASE, PRESS]);
        assert_eq!(typist.hears(&[goes]).last(), Some(&Event::Focused(false)));
        assert_eq!(typist.rests(), []);
    }
    // Nor where none ever does.
    typist.sits();
    let heard = typist.hears(&[Say::Repeat(0, 10), Say::Focus(true), PRESS]);
    assert_eq!(heard, [Event::Focused(true), sign]);
    assert_eq!(typist.rests(), []);
}

#[test]
fn whoever_takes_them_is_told_of_the_keys_that_no_field_has_a_use_for() {
    const NONE: [bool; 4] = [false; 4];
    // By the numbers that every map has for them, 8 more than Linux', and by their symbols.
    let of = |key: u32, symbol: u32, held: [bool; 4], strokes: &[Stroke]| -> Vec<Spare> {
        let spare = |stroke: &Stroke| Spare {
            key: key + 8,
            symbol,
            held,
            stroke: *stroke,
        };
        strokes.iter().map(spare).collect()
    };
    let space = |strokes: &[Stroke]| of(SPACE, 0x20, NONE, strokes);
    let (pressed, released) = (&[Stroke::Pressed][..], &[Stroke::Released][..]);
    let (press, release) = (Say::Key(SPACE, true), Say::Key(SPACE, false));
    let mut typist = Typist::new();
    let (to, from) = channel();
    // Where the test has failed the window goes after the other end.
    typist
        .window
        .give_spares(move |spare| to.send(spare).unwrap_or_default());
    let told = || from.try_iter().collect::<Vec<Spare>>();
    // Whoever has nothing to do with the window's keyboard is told of nothing, and then of everything.
    typist.hears(&[press, release]);
    assert_eq!(told(), []);
    typist.hears(&[Say::Focus(true), press, release, PRESS, RELEASE]);
    let both = [Stroke::Pressed, Stroke::Released];
    assert_eq!(told(), [space(&both), of(A, 0x61, NONE, &both)].concat());
    // With what is held, latched and locked, and the symbol that a key has then: of the two locks that alone tells.
    let shift = [true, false, false, false];
    for (held, own, symbol) in [
        ([1, 0, 0, 0], shift, 0x41),
        ([0, 1, 0, 0], shift, 0x41),
        ([0, 0, 1, 0], shift, 0x41),
        ([4, 0, 0, 0], [false, true, false, false], 0x61),
        ([8, 0, 0, 0], [false, false, true, false], 0x61),
        ([64, 0, 0, 0], [false, false, false, true], 0x61),
        ([0, 0, 2, 0], NONE, 0x41),
        ([0, 0, 16, 0], NONE, 0x61),
    ] {
        typist.hears(&[Say::Held(held), PRESS, RELEASE]);
        assert_eq!(told(), of(A, symbol, own, &both), "{held:?}");
    }
    // A field that takes the keyboard has its own, from the next that is pressed on.
    typist.hears(&[Say::Held([0; 4]), PRESS]);
    typist.window.take_keys(Takes::Text);
    assert_eq!(typist.hears(&[RELEASE, PRESS, press]), [Event::Written('a')]);
    let own = [of(A, 0x61, NONE, &[Stroke::Pressed, Stroke::Released]), space(pressed)];
    assert_eq!(told(), own.concat());
    typist.window.take_keys(Takes::None);
    // What was pressed for the field is let go for nobody.
    typist.hears(&[RELEASE, release]);
    assert_eq!(told(), space(released));
    // Nor does it go on for anybody else once the field has it no longer, or once it means nothing there, as with Alt.
    typist.window.take_keys(Takes::Text);
    typist.hears(&[Say::Repeat(1_000, 20), PRESS]);
    typist.window.take_keys(Takes::None);
    assert_eq!((typist.rests(), told()), (vec![], vec![]));
    typist.window.take_keys(Takes::Text);
    typist.hears(&[RELEASE, PRESS]);
    typist.hears(&[Say::Modifiers(8)]);
    assert_eq!((typist.rests(), told()), (vec![], vec![]));
    typist.hears(&[RELEASE, Say::Modifiers(0)]);
    typist.window.take_keys(Takes::None);
    // One that goes on does so for whoever is told as well, and is let go as the window has the keyboard no longer.
    typist.hears(&[press]);
    let begin = Instant::now();
    let mut heard = Vec::new();
    while heard.len() < 12 {
        assert!(begin.elapsed() < Duration::from_secs(5), "{heard:?}");
        // Whoever draws says with every frame that no field takes any.
        typist.window.take_keys(Takes::None);
        typist.rests();
        heard.extend(told());
    }
    assert_eq!(heard[0], space(pressed)[0]);
    assert!(heard[1..].iter().all(|spare| *spare == space(&[Stroke::Repeated])[0]));
    for goes in [Say::Focus(false), Say::Seat(1)] {
        typist.hears(&[goes]);
        assert_eq!(told().last(), space(released).last(), "{goes:?}");
        typist.hears(&[release]);
        assert_eq!((typist.rests(), told()), (vec![], vec![]));
        typist.hears(&[Say::Focus(true), press]);
    }
    // Another keyboard's are told as those of the first one were, and all of them are let go as the window goes.
    typist.sits();
    typist.hears(&[Say::Focus(true), press, PRESS]);
    assert_eq!(told(), [space(pressed), of(A, 0x61, NONE, pressed)].concat());
    drop(typist);
    assert_eq!(told(), [space(released), of(A, 0x61, NONE, released)].concat());
}

/// The types as which a window gives a text, the best first.
const TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

/// A key as its user presses it and lets it go.
const STRUCK: [Say; 2] = [Say::Key(30, true), Say::Key(30, false)];

impl Typist {
    /// Takes the clipboard's text, once it has come, for which the thread that waits goes on as soon as there is something
    /// to read.
    fn pastes(&mut self) -> String {
        self.window.paste();
        let (begin, mut heard) = (Instant::now(), Vec::new());
        while !heard.contains(&Event::Pasted) {
            let last = Some(begin + Duration::from_secs(5));
            wait(&mut [&mut self.window], None, None, last);
            self.window.events(&mut heard);
            assert!(begin.elapsed() < Duration::from_secs(4), "nothing but {heard:?}");
        }
        let text = self.window.pasted().unwrap();
        assert_eq!(self.window.pasted(), None);
        text
    }

    /// What comes of the window's own text as a type.
    fn fetches(&mut self, kind: &'static str) -> Vec<u8> {
        let count = self.compositor.look(|seen| seen.given.len());
        self.compositor.say(Say::Fetch(kind));
        hear(&mut self.window, |_| {
            self.compositor.look(|seen| seen.given.len()) > count
        });
        let (as_what, text) = self.compositor.look(|seen| seen.given[count].clone());
        assert_eq!(as_what, kind);
        text
    }
}

#[test]
fn a_text_that_is_copied_is_had_as_each_of_its_types() {
    if !is_there() {
        return;
    }
    let mut typist = Typist::new();
    for (round, text) in (1..).zip(["音色 1", "", "two\nlines"]) {
        // By the last key or button, as the compositor looks.
        let act = if round == 2 {
            [Say::Enter(1.0, 1.0), Say::Button(0x110, true)]
        } else {
            STRUCK
        };
        typist.hears(&act);
        typist.window.copy(text);
        typist.hears(&[]);
        typist.compositor.look(|seen| {
            assert_eq!(seen.copied.len(), round);
            assert_eq!(seen.copied[round - 1], TYPES);
            // The one before has gone.
            assert_eq!(seen.own, 1);
        });
        for kind in TYPES {
            assert_eq!(typist.fetches(kind), text.as_bytes());
        }
        assert_eq!(typist.fetches("image/png"), b"");
        // It is there for the window as well.
        assert_eq!(typist.pastes(), text);
    }
    // By one key a compositor takes one offer, whose text is then the last.
    typist.window.copy("another");
    typist.hears(&[]);
    assert_eq!(typist.compositor.look(|seen| seen.copied.len()), 3);
    assert_eq!(typist.fetches(TYPES[0]), b"another");
    // Until somebody else copies something.
    typist.hears(&[Say::Offer(&["text/plain"], b"theirs")]);
    typist.hears(&[]);
    assert_eq!(typist.compositor.look(|seen| seen.own), 0);
    assert_eq!(typist.pastes(), "theirs");
}

#[test]
fn a_text_comes_as_the_best_type_that_it_is_offered_as() {
    if !is_there() {
        return;
    }
    let mut typist = Typist::new();
    let offers: [(&[&str], &[u8], &str, &str); 4] = [
        (
            &["UTF8_STRING", "image/png", TYPES[0], "text/plain"],
            "音色".as_bytes(),
            TYPES[0],
            "音色",
        ),
        (&["text/plain", "UTF8_STRING"], b"", "UTF8_STRING", ""),
        (&["text/html", "text/plain"], b"as it is", "text/plain", "as it is"),
        (&["text/plain"], b"no \xff text", "text/plain", "no \u{fffd} text"),
    ];
    for (kinds, bytes, kind, text) in offers {
        typist.hears(&[Say::Offer(kinds, bytes)]);
        assert_eq!(typist.pastes(), text);
        // The offer before has been let go, and this one is there as often as anybody asks.
        assert_eq!(typist.pastes(), text);
        typist.compositor.look(|seen| {
            assert_eq!(seen.offers, 1);
            assert_eq!(seen.asked_as.iter().rev().take(2).collect::<Vec<_>>(), [kind, kind]);
        });
    }
    // What is dragged over the window is not on the clipboard.
    for drags in [true, false] {
        typist.hears(&[Say::Drag(drags)]);
        typist.hears(&[]);
        assert_eq!(typist.compositor.look(|seen| seen.offers), 1);
        assert_eq!(typist.pastes(), "no \u{fffd} text");
    }
    // A picture is none, and nothing is nothing.
    let count = typist.compositor.look(|seen| seen.asked_as.len());
    for (says, offers) in [(Say::Offer(&["image/png"], b"png"), 1), (Say::Nothing, 0)] {
        typist.hears(&[says]);
        typist.window.paste();
        assert!(!typist.rests().contains(&Event::Pasted));
        typist
            .compositor
            .look(|seen| assert_eq!((seen.asked_as.len(), seen.offers), (count, offers)));
    }
}

#[test]
fn a_text_of_any_length_goes_by_pieces_and_nobody_waits_for_it() {
    if !is_there() {
        return;
    }
    let mut typist = Typist::new();
    typist.hears(&STRUCK);
    let text: String = ('a'..='z').cycle().take(3_000_000).collect();
    typist.window.copy(&text);
    typist.hears(&[]);
    // Somebody who reads none of it is nobody's trouble.
    typist.compositor.say(Say::Ignore(TYPES[0]));
    assert_eq!(typist.hears(&[Say::Enter(1.0, 1.0)]).len(), 1);
    // The thread that waits goes on as soon as there is something to read or room for more.
    let begin = Instant::now();
    typist.window.paste();
    let mut heard = Vec::new();
    while !heard.contains(&Event::Pasted) {
        wait(
            &mut [&mut typist.window],
            None,
            None,
            Some(Instant::now() + Duration::from_secs(5)),
        );
        typist.window.events(&mut heard);
    }
    assert!(begin.elapsed() < Duration::from_secs(4), "{:?}", begin.elapsed());
    assert!(typist.window.pasted().is_some_and(|own| own == text));
    assert!(typist.fetches(TYPES[1]) == text.as_bytes());
    // He goes without having read it, which keeps nobody awake.
    typist.compositor.say(Say::Gone);
    typist.hears(&[]);
    assert_eq!(typist.rests(), []);
    let (begin, mut waits) = (Instant::now(), 0);
    let last = Some(begin + Duration::from_millis(100));
    while begin.elapsed() < Duration::from_millis(100) {
        wait(&mut [&mut typist.window], None, None, last);
        typist.window.events(&mut heard);
        waits += 1;
    }
    assert!(waits < 20, "{waits}");
}

#[test]
fn a_window_goes_while_texts_go() {
    if !is_there() {
        return;
    }
    let text: String = ('a'..='z').cycle().take(1_000_000).collect();
    for round in 0..4 {
        let mut typist = Typist::new();
        typist.hears(&STRUCK);
        if round % 2 == 0 {
            typist.window.copy(&text);
            typist.hears(&[]);
            typist.hears(&[Say::Ignore(TYPES[0])]);
        } else {
            typist.hears(&[Say::Offer(&["text/plain"], b"theirs")]);
        }
        if round < 2 {
            typist.window.paste();
            typist.hears(&[]);
        }
        // An offer that comes as it goes is let go as well.
        typist.compositor.heed(Say::Offer(&["text/plain"], b"late"));
        let soon = Some(Instant::now() + Duration::from_millis(20));
        wait(&mut [&mut typist.window], None, None, soon);
        let Typist { compositor, window, .. } = typist;
        drop(window);
        compositor.wait_for("its end", |seen| seen.ended);
        compositor.look(|seen| assert_eq!((seen.offers, seen.own), (0, 0)));
    }
}

impl Typist {
    /// Has the user write where the window says, and tells where the compositor has heard that, and how often anything of it.
    fn writes_at(&mut self, place: Option<Part>) -> (Option<[i32; 4]>, u32) {
        self.window.write_at(place);
        self.hears(&[]);
        self.compositor.look(|seen| (seen.writes_at, seen.words))
    }
}

/// What the input method is at.
fn composed(text: &str, at: Option<[usize; 2]>) -> Composition {
    Composition {
        text: text.to_owned(),
        at: at.map(|[from, to]| from..to),
    }
}

#[test]
fn a_text_is_written_by_the_input_method_where_the_cursor_stands() {
    const AT: Option<Part> = Some([10, 20, 12, 30]);
    let mut typist = Typist::new();
    let none = Composition::default();
    // Nobody says anything of it while the keyboard is elsewhere, and all of it once that comes.
    assert_eq!(typist.writes_at(AT), (None, 0));
    assert_eq!(typist.hears(&[Say::Focus(true)]), [Event::Focused(true)]);
    assert_eq!(typist.writes_at(AT), (Some([10, 20, 2, 10]), 1));
    assert_eq!(typist.writes_at(Some([14, 20, 15, 30])), (Some([14, 20, 1, 10]), 2));
    assert_eq!(typist.writes_at(Some([14, 20, 15, 30])), (Some([14, 20, 1, 10]), 2));
    // What is being written, with the method's cursor or what it has the user choose for.
    for (text, place, at) in [
        ("おんしょく", [0, 0], Some([0, 0])),
        ("おんしょく", [15, 15], Some([5, 5])),
        ("音色を", [3, 6], Some([1, 2])),
        ("音色を", [-1, -1], None),
        ("音色を", [6, 3], Some([1, 2])),
        ("音色", [1, 3], None),
    ] {
        let says = [Say::Compose(None, Some(text), place, 0)];
        assert_eq!(typist.hears(&says), [Event::Composed], "{text} {place:?}");
        assert_eq!(typist.window.composed(), composed(text, at));
        // The same once more is nothing new.
        assert_eq!(typist.hears(&says), []);
    }
    // A text that is ended comes before the next one that is being written, and no sign of it that is for machines.
    let [first, second, last] = ['音', '色', 'a'].map(Event::Written);
    let heard = typist.hears(&[Say::Compose(Some("音色"), Some("b"), [1, 1], 0)]);
    assert_eq!(heard, [first, second, Event::Composed]);
    assert_eq!(typist.window.composed(), composed("b", Some([1, 1])));
    let heard = typist.hears(&[Say::Compose(Some("a\n\u{7}"), None, [0, 0], 0)]);
    assert_eq!(heard, [last, Event::Composed]);
    assert_eq!(typist.window.composed(), none);
    // Keys that the method leaves are the window's as before.
    typist.window.take_keys(Takes::Words);
    assert_eq!(typist.hears(&[PRESS, RELEASE]), [last]);
}

#[test]
fn what_is_being_written_ends_with_the_field_and_with_the_keyboard() {
    const AT: Option<Part> = Some([10, 20, 12, 30]);
    let writing = |count| Say::Compose(None, Some("あ"), [3, 3], count);
    let mut typist = Typist::new();
    typist.hears(&[Say::Focus(true)]);
    assert_eq!(typist.writes_at(AT).1, 1);
    assert_eq!(typist.hears(&[writing(0)]), [Event::Composed]);
    // The user leaves the field, in which nothing of it stays, and what the method says after that is nobody's.
    assert_eq!(typist.writes_at(None), (None, 2));
    assert_eq!(typist.window.composed(), Composition::default());
    assert_eq!(
        typist.hears(&[Say::Compose(Some("あ"), None, [0, 0], 0), writing(0)]),
        []
    );
    // In the next one neither is what it said of the one before: it had heard nothing of this one.
    assert_eq!(typist.writes_at(AT), (Some([10, 20, 2, 10]), 3));
    for unheard in [1, 2, 3] {
        let late = Say::Compose(Some("い"), Some("う"), [3, 3], unheard);
        assert_eq!(typist.hears(&[late]), [], "{unheard}");
    }
    // Of what it has heard of this one it may lack the last.
    assert_eq!(typist.writes_at(Some([11, 20, 13, 30])).1, 4);
    assert_eq!(typist.hears(&[writing(1)]), [Event::Composed]);
    // With the keyboard goes what is being written, and the window says all anew as that comes back.
    assert_eq!(
        typist.hears(&[Say::Focus(false)]),
        [Event::Focused(false), Event::Composed]
    );
    assert_eq!(typist.window.composed(), Composition::default());
    assert_eq!(typist.writes_at(AT), (None, 4));
    assert_eq!(typist.hears(&[writing(0)]), []);
    assert_eq!(typist.hears(&[Say::Focus(true)]), [Event::Focused(true)]);
    assert_eq!(typist.writes_at(AT), (Some([10, 20, 2, 10]), 5));
    // In the compositor's units at another scale.
    let heard = typist.hears(&[Say::Scale(240)]);
    assert!(heard.contains(&Event::Rescaled(2.0)), "{heard:?}");
    assert_eq!(typist.writes_at(Some([20, 41, 24, 61])), (Some([10, 21, 2, 10]), 6));
}

#[test]
fn a_compositor_without_input_methods_has_keys_alone_write() {
    let compositor = Compositor::new(BARE);
    let mut window = open(&compositor, [30, 20]);
    window.write_at(Some([1, 2, 3, 4]));
    assert_eq!(window.composed(), Composition::default());
    assert_eq!(compositor.look(|seen| seen.words), 0);
}

#[test]
fn a_window_without_a_clipboard_copies_nothing() {
    if !is_there() {
        return;
    }
    let mut host = Connection::new(HOST);
    let mut window = host.window([30, 20])().unwrap();
    // Before the compositor has said what it has, and after.
    for _ in 0..2 {
        window.copy("a text");
        window.paste();
        assert_eq!(window.pasted(), None);
        hear(&mut window, |_| host.compositor.look(|seen| seen.part_of.0.is_some()));
    }
    drop(window);
    host.close().wait_for("the client's end", |seen| seen.ended);
}

#[test]
fn a_compositor_of_others_takes_a_window() {
    // One that ends the connection of whoever does what the protocol forbids.
    let Some(socket) = std::env::var_os("KEPTONE_WAYLAND") else {
        eprintln!("no compositor to test: KEPTONE_WAYLAND names none");
        return;
    };
    let socket = CString::new(socket.into_encoded_bytes()).unwrap();
    let mut window = Window::on_wayland(Some(&socket), "Keptone – 音色", [120, 90]).expect("a window");
    let mut all = Vec::new();
    for n in 0..6 {
        let size = window.size();
        let [wide, high] = size;
        let parts = if n == 0 {
            vec![[0, 0, wide, high]]
        } else {
            vec![[3, 4, 50, 60], [70, 5, 80, 6]]
        };
        assert!(window.show(&picture(0x0101 * (n + 1), size), size, &parts));
        all.extend(hear(&mut window, |heard| heard.contains(&Event::Due)));
        if n == 2 {
            // To the nearest whole units of the desktop's.
            window.resize([200, 150]);
            all.extend(hear(&mut window, |heard| {
                heard.iter().any(|event| matches!(event, Event::Resized(_)))
            }));
            let [wide, high] = window.size();
            assert!(wide.abs_diff(200) <= 1 && high.abs_diff(150) <= 1, "{wide}, {high}");
        }
    }
    window.tick();
    all.extend(hear(&mut window, |heard| heard.contains(&Event::Due)));
    assert!(!all.contains(&Event::Closed), "{all:?}");
}

#[test]
fn a_window_whose_compositor_goes_is_closed() {
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [40, 30]);
    drop(compositor);
    let heard = hear(&mut window, |heard| heard.contains(&Event::Closed));
    assert_eq!(heard, [Event::Closed]);
    // Nobody waits for it any more, who would come back at once each time.
    let begin = Instant::now();
    for _ in 0..3 {
        wait(&mut [&mut window], None, None, Some(begin + Duration::from_millis(30)));
    }
    assert!(begin.elapsed() >= Duration::from_millis(30));
    // Whatever it is asked for then, nothing fails.
    let _ = window.show(&picture(1, [40, 30]), [40, 30], &[[0, 0, 40, 30]]);
    window.tick();
    window.resize([50, 50]);
    window.events(&mut Vec::new());
}

#[test]
fn what_a_compositor_has_no_room_for_is_sent_later() {
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [40, 30]);
    window.tick();
    hear(&mut window, |heard| heard == [Event::Due]);
    compositor.say(Say::Rest);
    let wait_for = |window: &mut Window, time| {
        let begin = Instant::now();
        wait(&mut [window], None, None, Some(begin + time));
        begin.elapsed()
    };
    let short = Duration::from_millis(50);
    // Until it has heard of that and the window of all that it has said before.
    while wait_for(&mut window, short) < short {
        window.events(&mut Vec::new());
    }
    let before = compositor.look(|seen| seen.shown.commits);
    let mut asked = 0;
    // Until there is no more room, by which a wait ends before its time.
    loop {
        for _ in 0..20_000 {
            window.tick();
            asked += 1;
        }
        if wait_for(&mut window, short) < short {
            break;
        }
        assert!(asked < 1_000_000, "nobody says that there is no more room");
    }
    // Then it goes on with no more than waiting.
    compositor.say(Say::Ping(1));
    let begin = Instant::now();
    while compositor.look(|seen| seen.shown.commits) < before + asked {
        wait_for(&mut window, Duration::from_millis(500));
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
}

/// Shows a window's bar and a picture of its own in it, and waits until its compositor has both.
fn show(compositor: &Compositor, window: &mut Window) {
    let count = compositor.look(|seen| seen.shown.count);
    if let Some(bar) = window.bar() {
        window.draw_bar(bar.size, &picture(0x0001_0101, bar.size));
    }
    let size = window.size();
    assert!(window.show(&picture(0x0003_0001, size), size, &[[0, 0, size[0], size[1]]]));
    hear(window, |heard| heard.contains(&Event::Due));
    compositor.wait_for("a picture", |seen| seen.shown.count > count);
}

#[test]
fn a_window_has_a_frame_of_its_own_where_the_desktop_draws_none() {
    let compositor = Compositor::new(BARE);
    let mut window = open(&compositor, [300, 200]);
    let bar = window.bar().unwrap();
    assert_eq!((bar.size, bar.title.as_str()), ([300, 30], "Keptone – 音色"));
    // It is there with the window's own picture, and not before.
    window.draw_bar(bar.size, &picture(0x0001_0101, bar.size));
    assert_eq!(window.bar(), None);
    compositor.look(|seen| assert!(seen.sides.iter().all(|side| side.at == [0, 0] && side.size == [0, 0])));
    show(&compositor, &mut window);
    let frame = |[wide, high]: [i32; 2], pixels: [u32; 2]| {
        let sides = |seen: &Seen| {
            let bar = Side {
                at: [0, -30],
                size: [wide, 30],
                is_below: false,
                pixels: picture(0x0001_0101, pixels),
                picture: pixels,
            };
            // A pixel that lets everything through, about the window and its bar.
            let rim = Side {
                at: [-8, -38],
                size: [wide + 16, high + 46],
                is_below: true,
                pixels: vec![0],
                picture: [1, 1],
            };
            assert_eq!(seen.sides, [bar, rim]);
            assert_eq!(seen.shown.geometry, Some([0, -30, wide, high + 30]));
            assert_eq!(seen.shown.destination, Some([wide, high]));
        };
        compositor.look(sides);
    };
    frame([300, 200], [300, 30]);
    // The desktop's sizes are the window's with its bar.
    compositor.say(Say::Configure(400, 330));
    hear(&mut window, |heard| heard == [Event::Resized([400, 300])]);
    assert_eq!(window.bar().unwrap().size, [400, 30]);
    show(&compositor, &mut window);
    frame([400, 300], [400, 30]);
    compositor.say(Say::Scale(180));
    hear(&mut window, |heard| {
        heard == [Event::Rescaled(1.5), Event::Resized([600, 450])]
    });
    show(&compositor, &mut window);
    frame([400, 300], [600, 45]);
    // The same bar is not drawn again, whatever the window shows.
    assert_eq!(window.bar(), None);
    window.resize([600, 300]);
    hear(&mut window, |heard| heard == [Event::Resized([600, 300])]);
    assert_eq!(window.bar(), None);
    show(&compositor, &mut window);
    frame([400, 200], [600, 45]);
    drop(window);
    compositor.wait_for("the client's end", |seen| seen.ended);
}

/// What the pointer does over a window's frame: nothing of it is the window's own.
#[test]
fn the_frame_moves_a_window_gives_it_a_size_and_closes_it() {
    const PRIMARY: u32 = 0x110;
    const SECONDARY: u32 = 0x111;
    let compositor = Compositor::new(BARE);
    let mut window = open(&compositor, [300, 200]);
    show(&compositor, &mut window);
    let quiet = |window: &mut Window| {
        // The compositor has said everything, the window has heard it once it hears of its frame, and the compositor
        // has all that the window has asked for then by the time of the next one.
        compositor.heed(Say::Go);
        for _ in 0..2 {
            window.tick();
            assert_eq!(hear(window, |heard| heard.contains(&Event::Due)), [Event::Due]);
        }
    };
    let last =
        |acts: usize| compositor.look(|seen| (seen.acts.len() == acts).then(|| seen.acts.last().cloned()).flatten());
    let shape = || compositor.look(|seen| seen.shapes.last().map(|shape| shape[1]));
    compositor.say(Say::EnterSide(0, 100.0, 12.0));
    compositor.say(Say::Button(PRIMARY, true));
    quiet(&mut window);
    assert_eq!((last(1), shape()), (Some(("move", vec![])), Some(1)));
    compositor.say(Say::Button(PRIMARY, false));
    // The desktop's menu, where the pointer is, which keeps the picture that it has.
    let shapes = compositor.look(|seen| seen.shapes.len());
    compositor.say(Say::Move(40.0, 7.0));
    compositor.say(Say::Button(SECONDARY, true));
    compositor.say(Say::Button(SECONDARY, false));
    quiet(&mut window);
    assert_eq!(last(2), Some(("menu", vec![40, -23])));
    compositor.look(|seen| assert_eq!(seen.shapes.len(), shapes));
    // The rim by its corners and its sides, whose pictures the pointer has: 316 across and 246 down.
    let mut acts = 2;
    for (at, edges, picture) in [
        ([2.0, 2.0], 5, 21),
        ([23.0, 7.0], 5, 21),
        ([24.0, 7.0], 1, 19),
        ([291.0, 7.0], 1, 19),
        ([292.0, 7.0], 9, 20),
        ([312.0, 100.0], 8, 18),
        ([312.0, 222.0], 10, 23),
        ([312.0, 221.0], 8, 18),
        ([150.0, 243.0], 2, 22),
        ([3.0, 240.0], 6, 24),
        ([3.0, 120.0], 4, 25),
    ] {
        if acts == 2 {
            compositor.say(Say::Leave);
            compositor.say(Say::EnterSide(1, at[0], at[1]));
        } else {
            compositor.say(Say::Move(at[0], at[1]));
        }
        compositor.say(Say::Button(PRIMARY, true));
        compositor.say(Say::Button(PRIMARY, false));
        compositor.say(Say::Button(SECONDARY, true));
        compositor.say(Say::Button(SECONDARY, false));
        quiet(&mut window);
        acts += 1;
        assert_eq!(
            (last(acts), shape()),
            (Some(("resize", vec![edges])), Some(picture)),
            "{at:?}"
        );
    }
    // Over the window itself, everything is the window's again.
    compositor.say(Say::Leave);
    compositor.say(Say::Enter(5.0, 6.0));
    compositor.say(Say::Button(PRIMARY, true));
    let pressed = Event::Pointer(Pointer::Pressed(Button::Primary, [5.0, 6.0], Modifiers::default()));
    hear(&mut window, |heard| heard.last() == Some(&pressed));
    compositor.say(Say::Button(PRIMARY, false));
    compositor.say(Say::Leave);
    hear(&mut window, |heard| {
        heard.last() == Some(&Event::Pointer(Pointer::Left))
    });
    quiet(&mut window);
    assert_eq!((last(acts), shape()), (Some(("resize", vec![4])), Some(1)));
    // It closes by the last square, where the button goes down and comes up there.
    for (down, up) in [([271.0, 5.0], [269.0, 5.0]), ([200.0, 5.0], [280.0, 5.0])] {
        compositor.say(Say::EnterSide(0, down[0], down[1]));
        compositor.say(Say::Button(PRIMARY, true));
        compositor.say(Say::Move(up[0], up[1]));
        compositor.say(Say::Button(PRIMARY, false));
        compositor.say(Say::Leave);
        quiet(&mut window);
    }
    // One that leaves with a button down has thought better of it.
    compositor.say(Say::EnterSide(0, 280.0, 5.0));
    compositor.say(Say::Button(PRIMARY, true));
    compositor.say(Say::Leave);
    compositor.say(Say::EnterSide(0, 280.0, 5.0));
    compositor.say(Say::Button(PRIMARY, false));
    quiet(&mut window);
    compositor.say(Say::Button(PRIMARY, true));
    compositor.say(Say::Button(PRIMARY, false));
    hear(&mut window, |heard| heard == [Event::Closed]);
}

#[test]
fn a_desktop_says_who_draws_the_frame() {
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [300, 200]);
    assert_eq!(window.bar(), None);
    show(&compositor, &mut window);
    let geometry = |compositor: &Compositor, sides: usize, geometry: [i32; 4]| {
        compositor.look(|seen| assert_eq!((seen.sides.len(), seen.shown.geometry), (sides, Some(geometry))));
    };
    geometry(&compositor, 0, [0, 0, 300, 200]);
    for _ in 0..2 {
        compositor.say(Say::Decorated(1));
        hear(&mut window, |heard| heard == [Event::Resized([300, 200])]);
        assert_eq!(window.bar().unwrap().size, [300, 30]);
        show(&compositor, &mut window);
        geometry(&compositor, 2, [0, -30, 300, 230]);
        // The same word again changes nothing.
        compositor.heed(Say::Decorated(1));
        window.tick();
        hear(&mut window, |heard| heard == [Event::Due]);
        compositor.say(Say::Decorated(2));
        hear(&mut window, |heard| heard == [Event::Resized([300, 200])]);
        assert_eq!(window.bar(), None);
        show(&compositor, &mut window);
        geometry(&compositor, 0, [0, 0, 300, 200]);
    }
    compositor.say(Say::Decorated(1));
    hear(&mut window, |heard| heard == [Event::Resized([300, 200])]);
    drop(window);
    compositor.wait_for("the client's end", |seen| seen.ended);
    // One that has not what a frame is made with has a window without one.
    let compositor = Compositor::new(&BARE[..4]);
    let mut window = open(&compositor, [300, 200]);
    assert_eq!(window.bar(), None);
    window.draw_bar([1, 1], &[0]);
    show(&compositor, &mut window);
    geometry(&compositor, 0, [0, 0, 300, 200]);
}

#[test]
fn a_window_lies_above_another_programs_and_comes_to_the_front() {
    let compositor = Compositor::new(ALL);
    let mut window = open(&compositor, [40, 30]);
    let above = |handles: &[Option<&str>]| {
        compositor.wait_for("another window", |seen| {
            let own: Vec<_> = seen.above.iter().map(Option::as_deref).collect();
            assert!(handles.starts_with(&own));
            own == handles
        });
    };
    let forward = |words: &[(&str, u32)]| {
        compositor.wait_for("the front", |seen| {
            let own: Vec<_> = seen
                .forward
                .iter()
                .map(|(word, count)| (word.as_str(), *count))
                .collect();
            assert!(words.starts_with(&own));
            own == words
        });
    };
    // Before anything is to be seen it has its place, and waits for the first picture to come to the front.
    assert!(window.lie_above(Some(c"the host's")));
    above(&[Some("the host's")]);
    window.come_forward(c"no more".into());
    window.come_forward(c"a click".into());
    assert!(window.show(&picture(1, [40, 30]), [40, 30], &[[0, 0, 40, 30]]));
    window.shown();
    forward(&[("a click", 1)]);
    // A word is good for once, and at once from then on.
    window.shown();
    window.come_forward(c"another click".into());
    forward(&[("a click", 1), ("another click", 1)]);
    // Another window, none, and one that goes by itself.
    assert!(window.lie_above(Some(c"another")));
    let mut handles = vec![Some("the host's"), None, Some("another")];
    above(&handles);
    assert!(window.lie_above(None));
    handles.push(None);
    above(&handles);
    assert!(window.lie_above(None) && window.lie_above(Some(c"the last")));
    handles.push(Some("the last"));
    above(&handles);
    compositor.say(Say::Orphan);
    let begin = Instant::now();
    while compositor.look(|seen| seen.above.len()) == handles.len() {
        window.events(&mut Vec::new());
        wait(
            &mut [&mut window],
            None,
            None,
            Some(Instant::now() + Duration::from_millis(5)),
        );
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    handles.push(None);
    above(&handles);
    assert!(Window::keeps_above(Some(&Compositor::new(ALL).socket)));
    drop(window);
    compositor.wait_for("the client's end", |seen| seen.ended);
}

#[test]
fn a_desktop_without_those_has_the_window_all_the_same() {
    const OLD: &[(&str, u32)] = &[("wl_compositor", 6), ("wl_shm", 1), ("xdg_wm_base", 5)];
    let compositor = Compositor::new(OLD);
    let mut window = open(&compositor, [40, 30]);
    assert!(!window.lie_above(Some(c"the host's")) && !window.lie_above(None));
    window.come_forward(c"a click".into());
    assert!(window.show(&picture(1, [40, 30]), [40, 30], &[[0, 0, 40, 30]]));
    window.shown();
    compositor.wait_for("a picture", |seen| seen.shown.count == 1);
    assert!(!Window::keeps_above(Some(&Compositor::new(OLD).socket)));
    assert!(!Window::keeps_above(Some(c"/nowhere/keptone")));
    // Neither is anything to a part of a host's.
    let mut host = Connection::new(HOST);
    let mut window = host.window([40, 30])().unwrap();
    assert!(!window.lie_above(Some(c"the host's")));
    hear(&mut window, |heard| {
        heard == [Event::Resized([40, 30])] || heard.is_empty()
    });
    window.come_forward(c"a click".into());
    window.shown();
    assert!(!window.lie_above(Some(c"the host's")));
    drop(window);
    host.close().wait_for("the client's end", |seen| seen.ended);
}

#[test]
fn a_window_is_a_part_of_the_hosts_surface_and_waits_for_nobody() {
    /// The third object that the connection has made, after its registry and what has surfaces.
    const PARENT: u32 = 4;
    assert!(System::WaylandHost.has(false) && !System::WaylandHost.has(true));
    assert!(System::WaylandHost.scale().is_none());
    let mut host = Connection::new(HOST);
    host.compositor.rest();
    let mut window = host.window([120, 90])().unwrap();
    let compositor = &host.compositor;
    assert_eq!((window.size(), window.scale()), ([120, 90], Some(1.0)));
    assert!(!window.has_place() && window.place(&keptone_platform::Lines::default()).is_none());
    // It takes no picture before its compositor has said anything, and a size that it is given counts from then on.
    assert!(!window.show(&picture(3, [120, 90]), [120, 90], &[]));
    window.tick();
    window.resize([100, 80]);
    let (begin, time) = (Instant::now(), Duration::from_millis(20));
    while begin.elapsed() < time {
        wait(&mut [&mut window], None, None, Some(begin + time));
        let mut heard = Vec::new();
        window.events(&mut heard);
        assert_eq!(heard, []);
    }
    assert!(begin.elapsed() < Duration::from_secs(2));
    compositor.go();
    hear(&mut window, |heard| heard == [Event::Due]);
    assert!(!window.has_place() && window.place(&keptone_platform::Lines::default()).is_none());
    let mut count = 0;
    let mut show = |window: &mut Window, units: [i32; 2]| {
        let size = window.size();
        let right = picture(0x0001_0203, size);
        assert!(window.show(&right, size, &[[0, 0, size[0], size[1]]]));
        hear(window, |heard| heard.contains(&Event::Due));
        count += 1;
        compositor.wait_for("a picture", |seen| seen.shown.count == count);
        compositor.look(|seen| {
            assert!(seen.shown.pixels == right && seen.shown.size == size);
            assert_eq!((seen.shown.destination, seen.shown.geometry), (Some(units), None));
        });
    };
    assert_eq!(window.size(), [100, 80]);
    show(&mut window, [100, 80]);
    compositor.look(|seen| assert_eq!(seen.part_of, (Some(PARENT), true)));
    // Sizes are the compositor's own units, whatever its scale is.
    compositor.say(Say::Scale(180));
    let resized = Event::Resized([150, 120]);
    hear(&mut window, |heard| heard == [Event::Rescaled(1.5), resized]);
    show(&mut window, [100, 80]);
    window.resize([200, 51]);
    hear(&mut window, |heard| heard == [Event::Resized([300, 77])]);
    show(&mut window, [200, 51]);
    compositor.say(Say::Enter(10.0, 20.0));
    compositor.say(Say::Button(0x110, true));
    let at = [15.0, 30.0];
    let pressed = Event::Pointer(Pointer::Pressed(Button::Primary, at, Modifiers::default()));
    hear(&mut window, |heard| {
        heard == [Event::Pointer(Pointer::Moved(at, Modifiers::default())), pressed]
    });
    // The keyboard is not the window's where another surface of the connection has it, such as the host's, and neither is
    // what the user writes there.
    window.write_at(Some([15, 30, 18, 60]));
    let says = [
        Say::Seat(3),
        Say::Elsewhere(PARENT),
        Say::Focus(false),
        Say::Focus(true),
    ];
    for what in says.into_iter().chain([Say::Button(0x110, false)]) {
        compositor.say(what);
    }
    let released = Event::Pointer(Pointer::Released(Button::Primary, at));
    let heard = hear(&mut window, |heard| heard.contains(&released));
    assert_eq!(heard, [Event::Focused(true), released]);
    compositor.wait_for("where the user writes", |seen| seen.writes_at == Some([10, 20, 2, 20]));
    assert_eq!(compositor.look(|seen| seen.words), 1);
    // It goes, and the host's connection stays as it was.
    drop(window);
    compositor.wait_for("the window's end", |seen| seen.gone);
    assert!(host.is_well());
    host.close().wait_for("the client's end", |seen| seen.ended);
}

#[test]
fn a_window_goes_before_the_hosts_compositor_has_said_anything() {
    let mut host = Connection::new(HOST);
    host.compositor.rest();
    let (begin, window) = (Instant::now(), host.window([120, 90])().unwrap());
    drop(window);
    assert!(begin.elapsed() < Duration::from_secs(2));
    host.compositor.go();
    assert!(host.is_well());
    host.close().wait_for("the client's end", |seen| seen.ended);
}

#[test]
fn a_window_closes_where_the_hosts_compositor_goes_or_has_no_parts() {
    // One without what makes a surface a part of another.
    let mut host = Connection::new(&HOST[..3]);
    let mut window = host.window([120, 90])().unwrap();
    hear(&mut window, |heard| heard == [Event::Closed]);
    // It says so once, and is not waited for any more.
    let mut heard = Vec::new();
    window.events(&mut heard);
    assert_eq!(heard, []);
    let (begin, time) = (Instant::now(), Duration::from_millis(5));
    wait(&mut [&mut window], None, None, Some(begin + time));
    assert!(begin.elapsed() >= time);
    window.tick();
    window.resize([1, 1]);
    drop(window);
    host.close().wait_for("the client's end", |seen| seen.ended);
    // One that goes.
    let mut host = Connection::new(HOST);
    host.compositor.rest();
    let mut window = host.window([120, 90])().unwrap();
    host.compositor.say(Say::End);
    hear(&mut window, |heard| heard == [Event::Closed]);
}

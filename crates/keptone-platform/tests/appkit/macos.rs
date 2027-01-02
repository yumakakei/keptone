// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tests of a view on macOS.

use crate::cocoa::{
    self, Act, Host, Input, NONE, NOWHERE, act, children, clipboard, fill_clipboard, hit, pixels, pump, resize, scroll,
    size, struck, takes_the_first, until,
};
use crate::messages;
use keptone_platform::{
    Button, Composition, Event, Key, Modifiers, Opening, Other, Pointer, Shade, System, Takes, Window, wait,
};
use keptone_sys::objc::{Object, Places};
use keptone_sys::wait::Called;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Every test by its name.
macro_rules! all {
    ($($name:ident),* $(,)?) => {
        pub const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

all! {
    the_tests_own_messages_are_the_runtimes,
    an_opening_is_a_view_within_the_hosts,
    a_view_takes_a_size_and_goes_with_its_owner,
    a_view_hears_the_pointer,
    a_pointer_that_has_pressed_is_heard_of_beyond_the_view,
    a_view_hears_wheels,
    a_view_has_the_keyboard_for_as_long_as_it_takes_it,
    a_view_s_keys_are_a_field_s_own_and_the_others_the_host_s,
    a_view_that_has_the_keyboard_takes_other_keys_as_its_user_goes_on,
    a_picture_is_shown_from_the_upper_left_corner_on,
    a_thread_is_told_at_the_pace_of_the_display,
    a_wait_ends_by_a_call_by_a_time_and_by_what_a_view_hears,
    the_main_thread_does_what_another_asks_for,
    a_view_is_as_dark_as_its_window,
    a_text_goes_to_the_clipboard_and_comes_from_it,
    a_text_is_written_by_the_input_method_where_the_cursor_stands,
    a_key_goes_to_the_input_method_first_where_a_text_of_words_is_written,
}

/// AppKit's numbers for keys.
const SHIFT: usize = 1 << 17;
const CONTROL: usize = 1 << 18;
const OPTION: usize = 1 << 19;
const COMMAND: usize = 1 << 20;

fn heard(window: &mut Window) -> Vec<Event> {
    let mut heard = Vec::new();
    window.events(&mut heard);
    heard
}

/// Waits for an event, and says what came before it.
#[track_caller]
fn hears(window: &mut Window, event: Event) -> Vec<Event> {
    let mut before = Vec::new();
    until(|| {
        before.append(&mut heard(window));
        before.contains(&event)
    });
    before.retain(|other| *other != event);
    before
}

/// Lets some time go by, in which the main thread does all that waits for it.
fn rest() {
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_millis(60) {
        pump();
    }
}

fn the_tests_own_messages_are_the_runtimes() {
    messages::assert_known(cocoa::MESSAGES);
}

fn an_opening_is_a_view_within_the_hosts() {
    let host = Host::new([200, 150]);
    // SAFETY: the window's own view, which goes with it.
    let other = unsafe { Other::new(host.view().raw()) };
    assert!(System::AppKit.has(false) && !System::AppKit.has(true));
    assert_eq!([false, true].map(System::given), [Some(System::AppKit), None]);
    assert!(System::AppKit.scale().is_none() && other.unwrap().scale().is_none());
    for system in [System::Win32, System::X11, System::Wayland] {
        assert!(!system.has(false) && !system.has(true));
        assert!(Opening::new(system, other, None, [60, 40]).is_none());
    }
    assert!(Opening::new(System::AppKit, None, None, [60, 40]).is_none());
    assert!(Opening::new(System::AppKit, other, Some("Keptone"), [60, 40]).is_none());
    assert_eq!(children(host.view()), []);
    // One that nobody takes over goes again.
    let opening = Opening::new(System::AppKit, other, None, [60, 40]).unwrap();
    assert_eq!(size(host.only()), [60.0, 40.0]);
    drop(opening);
    assert_eq!(children(host.view()), []);
}

fn a_view_takes_a_size_and_goes_with_its_owner() {
    let host = Host::new([200, 150]);
    let scale = host.scale();
    let mut window = host.within([60, 40])().unwrap();
    let own = host.only();
    assert_eq!(window.scale(), Some(scale));
    assert_eq!(window.size(), pixels([60.0, 40.0], scale));
    assert_eq!(heard(&mut window), []);
    let owner = window.owner().unwrap();
    assert!(window.owner().is_none());
    // It has whatever is over it, and the click that brings its host's window to the front too.
    assert_eq!(hit(host.view(), [30.0, 20.0]), own);
    assert_ne!(hit(host.view(), [100.0, 20.0]), own);
    assert!(takes_the_first(own));
    // Another size, by the thread that draws, of which the last counts.
    window.resize([20, 20]);
    window.resize([100, 80]);
    let sized = Event::Resized(pixels([100.0, 80.0], scale));
    assert_eq!(hears(&mut window, sized), []);
    assert_eq!(size(own), [100.0, 80.0]);
    assert_eq!(window.size(), pixels([100.0, 80.0], scale));
    // And by the host, a point's part among them.
    resize(own, [70.5, 33.0]);
    let sized = Event::Resized(pixels([70.5, 33.0], scale));
    assert_eq!(hears(&mut window, sized), []);
    // The same once more is none.
    resize(own, [70.5, 33.0]);
    rest();
    assert_eq!(heard(&mut window), []);
    // The view stays until its owner goes, on the main thread, whatever the other one has asked for last.
    window.resize([50, 50]);
    drop(window);
    assert_eq!(host.only(), own);
    drop(owner);
    assert_eq!(children(host.view()), []);
    rest();
}

/// A window with a view of 60 points by 40 in its lower left corner, and what turns a place from the view's upper left
/// corner on, in points, into one of the window's.
fn over() -> (Host, Window, Object, impl Fn([f64; 2]) -> [f64; 2]) {
    let host = Host::new([200, 150]);
    let window = host.within([60, 40])().unwrap();
    let own = host.only();
    (host, window, own, |[x, y]: [f64; 2]| [x, 40.0 - y])
}

fn a_view_hears_the_pointer() {
    const NONE: Modifiers = Modifiers {
        shift: false,
        control: false,
        alt: false,
    };
    let (host, mut window, own, there) = over();
    let scale = host.scale();
    let at = |place: [f64; 2]| place.map(|side| side * scale);
    let moved = |place, keys| Event::Pointer(Pointer::Moved(at(place), keys));
    let left = Event::Pointer(Pointer::Left);
    // Of places one after another the last counts.
    act(own, Act::Move, there([10.0, 5.0]), 0);
    act(own, Act::Move, there([11.5, 7.0]), 0);
    assert_eq!(heard(&mut window), [moved([11.5, 7.0], NONE)]);
    act(own, Act::Move, there([12.0, 7.0]), COMMAND);
    let command = Modifiers { control: true, ..NONE };
    assert_eq!(heard(&mut window), [moved([12.0, 7.0], command)]);
    act(own, Act::Leave, there([70.0, 5.0]), 0);
    act(own, Act::Leave, there([70.0, 5.0]), 0);
    assert_eq!(heard(&mut window), [left]);
    // The first button, which with Control held is the second one, whatever is held as it is let go; and the second.
    let held = [
        (0, Button::Primary, NONE),
        (SHIFT, Button::Primary, Modifiers { shift: true, ..NONE }),
        (COMMAND, Button::Primary, Modifiers { control: true, ..NONE }),
        (OPTION, Button::Primary, Modifiers { alt: true, ..NONE }),
        (CONTROL, Button::Secondary, NONE),
        (CONTROL | SHIFT, Button::Secondary, Modifiers { shift: true, ..NONE }),
    ];
    let place = [20.0, 30.0];
    for (keys, button, modifiers) in held {
        act(own, Act::Press, there(place), keys);
        act(own, Act::Release, there(place), 0);
        let pressed = Event::Pointer(Pointer::Pressed(button, at(place), modifiers));
        let released = Event::Pointer(Pointer::Released(button, at(place)));
        let expected = [moved(place, modifiers), pressed, moved(place, NONE), released];
        assert_eq!(heard(&mut window), expected);
    }
    act(own, Act::PressSecond, there(place), SHIFT);
    act(own, Act::ReleaseSecond, there(place), SHIFT);
    let shift = Modifiers { shift: true, ..NONE };
    let pressed = Event::Pointer(Pointer::Pressed(Button::Secondary, at(place), shift));
    let released = Event::Pointer(Pointer::Released(Button::Secondary, at(place)));
    let moved = moved(place, shift);
    assert_eq!(heard(&mut window), [moved, pressed, moved, released]);
    // One that has been pressed elsewhere is not let go here.
    act(own, Act::Release, there(place), 0);
    act(own, Act::ReleaseSecond, there(place), 0);
    assert_eq!(heard(&mut window), []);
}

fn a_pointer_that_has_pressed_is_heard_of_beyond_the_view() {
    let (host, mut window, own, there) = over();
    let scale = host.scale();
    let at = |place: [f64; 2]| place.map(|side| side * scale);
    let [inside, beyond] = [[20.0, 30.0], [-15.0, 90.0]];
    let released = |button| Event::Pointer(Pointer::Released(button, at(beyond)));
    let moved = Event::Pointer(Pointer::Moved(at(beyond), Modifiers::default()));
    let left = Event::Pointer(Pointer::Left);
    act(own, Act::Press, there(inside), 0);
    act(own, Act::PressSecond, there(inside), 0);
    heard(&mut window);
    act(own, Act::Leave, there(beyond), 0);
    act(own, Act::Drag, there(beyond), 0);
    assert_eq!(heard(&mut window), [moved]);
    // It has left once it holds nothing any more.
    act(own, Act::Release, there(beyond), 0);
    assert_eq!(heard(&mut window), [moved, released(Button::Primary)]);
    act(own, Act::ReleaseSecond, there(beyond), 0);
    assert_eq!(heard(&mut window), [moved, released(Button::Secondary), left]);
    act(own, Act::Leave, there(beyond), 0);
    assert_eq!(heard(&mut window), []);
}

/// A key as the host hears of it, pressed and let go.
fn both(sign: &str) -> Vec<(bool, String)> {
    [true, false].map(|is_down| (is_down, sign.to_owned())).to_vec()
}

fn a_view_has_the_keyboard_for_as_long_as_it_takes_it() {
    let (host, mut window, own, at) = over();
    let other = host.within([20, 20])().unwrap();
    host.take_focus();
    struck();
    host.strike(["a"; 2], 0);
    assert_eq!(struck(), both("a"));
    // A click on it is no more than that.
    act(own, Act::Press, at([30.0, 20.0]), 0);
    act(own, Act::Release, at([30.0, 20.0]), 0);
    assert_eq!(host.focus(), host.view());
    heard(&mut window);
    for _ in 0..2 {
        window.take_keys(Takes::Text);
        window.take_keys(Takes::Text);
        assert_eq!(hears(&mut window, Event::Focused(true)), []);
        assert_eq!(host.focus(), own);
        host.write("7\n\u{1b}");
        let none = Modifiers::default();
        let expected = [
            Event::Written('7'),
            Event::Key(Key::Enter, none),
            Event::Key(Key::Escape, none),
        ];
        assert_eq!(heard(&mut window), expected);
        window.take_keys(Takes::None);
        assert_eq!(hears(&mut window, Event::Focused(false)), []);
        assert_eq!((host.focus(), struck()), (host.view(), vec![]));
        host.strike(["\r"; 2], 0);
        assert_eq!((heard(&mut window), struck()), (vec![], both("\r")));
    }
    // One who has taken it from the view meanwhile keeps it.
    window.take_keys(Takes::Text);
    hears(&mut window, Event::Focused(true));
    host.take_focus();
    assert_eq!(heard(&mut window), [Event::Focused(false)]);
    window.take_keys(Takes::None);
    rest();
    assert_eq!((host.focus(), heard(&mut window)), (host.view(), vec![]));
    // A view that goes with it gives it back, and not to one that has gone before.
    let (mut other, is) = (other, |host: &Host, who: Object| until(|| host.focus() == who));
    let second = children(host.view())[1];
    other.take_keys(Takes::Text);
    is(&host, second);
    window.take_keys(Takes::Text);
    is(&host, own);
    drop(window.owner());
    assert_eq!(host.focus(), second);
    drop(other.owner());
    assert_eq!(host.focus(), host.view());
}

fn a_view_s_keys_are_a_field_s_own_and_the_others_the_host_s() {
    let (host, mut window, ..) = over();
    host.take_focus();
    window.take_keys(Takes::Text);
    hears(&mut window, Event::Focused(true));
    struck();
    let mut heard_of = |written: &str, plain: &str, keys: usize| {
        host.strike([written, plain], keys);
        (heard(&mut window), struck())
    };
    let keys = |shift, control, alt| Modifiers { shift, control, alt };
    let none = keys(false, false, false);
    // Those that write no sign, by AppKit's signs for them.
    for (sign, key) in [
        ("\r", Key::Enter),
        ("\u{3}", Key::Enter),
        ("\u{1b}", Key::Escape),
        ("\t", Key::Tab),
        ("\u{7f}", Key::Backspace),
        ("\u{f728}", Key::Delete),
        ("\u{f700}", Key::Up),
        ("\u{f701}", Key::Down),
        ("\u{f702}", Key::Left),
        ("\u{f703}", Key::Right),
        ("\u{f729}", Key::Home),
        ("\u{f72b}", Key::End),
        ("\u{f72c}", Key::PageUp),
        ("\u{f72d}", Key::PageDown),
    ] {
        assert_eq!(
            heard_of(sign, sign, 0),
            (vec![Event::Key(key, none)], vec![]),
            "{sign:?}"
        );
        let held = [Event::Key(key, keys(true, false, false))].to_vec();
        assert_eq!(heard_of(sign, sign, SHIFT), (held, vec![]), "{sign:?}");
    }
    // Those that write some, with Option held as well.
    for (written, plain, held) in [
        ("5", "5", 0),
        ("A", "A", SHIFT),
        ("\u{2013}", "-", OPTION),
        ("´e", "e", OPTION),
    ] {
        let expected: Vec<Event> = written.chars().map(Event::Written).collect();
        assert_eq!(heard_of(written, plain, held), (expected, vec![]), "{written}");
    }
    let all = [Event::Key(Key::Letter('a'), keys(false, true, false))].to_vec();
    assert_eq!(heard_of("a", "a", COMMAND), (all, vec![]));
    // What a field has no use for goes to the views around it, as it is pressed and as it is let go.
    for (written, plain, held) in [
        (" ", " ", 0),
        ("\t", "\t", CONTROL),
        ("\u{f704}", "\u{f704}", 0),
        ("z", "z", COMMAND),
        ("\u{1}", "a", CONTROL),
    ] {
        assert_eq!(heard_of(written, plain, held), (vec![], both(written)), "{written:?}");
    }
}

fn a_view_that_has_the_keyboard_takes_other_keys_as_its_user_goes_on() {
    let (host, mut window, own, _) = over();
    host.take_focus();
    struck();
    let [tab, enter] = [Key::Tab, Key::Enter].map(|key| Event::Key(key, Modifiers::default()));
    let [blank, a, one] = [' ', 'a', '1'].map(Event::Written);
    for (n, (takes, has, spares)) in [
        (Takes::Ways, vec![tab, enter], vec![" ", "a", "1"]),
        (Takes::Numbers, vec![tab, one, enter], vec![" ", "a"]),
        (Takes::Text, vec![a, tab, one, enter], vec![" "]),
        (Takes::Words, vec![blank, a, tab, one, enter], vec![]),
        (Takes::Ways, vec![tab, enter], vec![" ", "a", "1"]),
    ]
    .into_iter()
    .enumerate()
    {
        window.take_keys(takes);
        if n == 0 {
            hears(&mut window, Event::Focused(true));
        }
        rest();
        assert_eq!(host.focus(), own);
        for sign in [" ", "a", "\t", "1", "\r"] {
            host.strike([sign; 2], 0);
        }
        let spares: Vec<(bool, String)> = spares.into_iter().flat_map(both).collect();
        assert_eq!((heard(&mut window), struck()), (has, spares), "{takes:?}");
    }
    window.take_keys(Takes::None);
    assert_eq!(hears(&mut window, Event::Focused(false)), []);
    assert_eq!(host.focus(), host.view());
}

fn a_view_hears_wheels() {
    let (_host, mut window, own, _) = over();
    let mut turned = |is_in_points, by| {
        scroll(own, is_in_points, by);
        let heard = heard(&mut window);
        let [Event::Pointer(Pointer::Scrolled(by, _, keys))] = heard.as_slice() else {
            panic!("{heard:?}")
        };
        assert_eq!(*keys, Modifiers::default());
        *by
    };
    // Up and to the left as they turn, so that what is to the right and down counts from 0 on.
    let near = |own: [f64; 2], right: [f64; 2]| own.iter().zip(right).all(|(own, right)| (own - right).abs() < 1e-9);
    let by = turned(false, [3, 0]);
    assert!(near(by, [0.0, -3.0]), "{by:?}");
    let by = turned(false, [-1, 2]);
    assert!(near(by, [-2.0, 1.0]), "{by:?}");
    // Fingers, of whose way a notch is ten points.
    let by = turned(true, [-25, 5]);
    assert!(near(by, [-0.5, 2.5]), "{by:?}");
    scroll(own, true, [0, 0]);
    assert_eq!(heard(&mut window), []);
}

fn a_picture_is_shown_from_the_upper_left_corner_on() {
    const COLOURS: [u32; 4] = [0xffe0_2010, 0xff10_c030, 0xff20_40e0, 0xfff0_e0a0];
    let host = Host::new([60, 40]);
    let scale = host.scale();
    let mut window = host.within([60, 40])().unwrap();
    let sides = window.size();
    // A colour for each quarter.
    let [wide, high] = sides.map(|side| usize::try_from(side).unwrap());
    let quarter = |n: usize| usize::from(n % wide >= wide / 2) + 2 * usize::from(n / wide >= high / 2);
    let picture: Vec<u32> = (0..wide * high).map(|n| COLOURS[quarter(n)]).collect();
    assert!(!window.show(&picture[1..], sides, &[]));
    assert!(window.show(&picture, sides, &[]));
    let middles = [[15.0, 10.0], [45.0, 10.0], [15.0, 30.0], [45.0, 30.0]];
    let places: Vec<([f64; 2], u32)> = middles.into_iter().zip(COLOURS).collect();
    host.shows(&places);
    // At its first pixels too, and at its last.
    let last = [60.0, 40.0].map(|side| side - 0.5 / scale);
    host.shows(&[([0.0, 0.0], COLOURS[0]), (last, COLOURS[3])]);
    // One that is there as the view has another size stays where it is, as large as it is.
    resize(host.only(), [60.0, 26.0]);
    rest();
    // The view lies at the window's lower left corner.
    let lower = |[x, y]: [f64; 2]| [x, y + 14.0];
    host.shows(&[(lower([15.0, 17.0]), COLOURS[0]), (lower([45.0, 17.0]), COLOURS[1])]);
    host.shows(&[(lower([15.0, 23.0]), COLOURS[2]), (lower([45.0, 23.0]), COLOURS[3])]);
    // And it ends where the view does, beside which the host's own window is to be seen.
    resize(host.only(), [40.0, 26.0]);
    host.hides(lower([45.0, 17.0]), COLOURS[1]);
    host.shows(&[(lower([15.0, 17.0]), COLOURS[0]), (lower([35.0, 17.0]), COLOURS[1])]);
}

/// How often a window is told within some time that the display takes a frame.
fn told(window: &mut Window, within: Duration) -> usize {
    let (end, mut count) = (Instant::now() + within, 0);
    while Instant::now() < end {
        wait(&mut [window], None, None, Some(end));
        count += heard(window).into_iter().filter(|event| *event == Event::Due).count();
    }
    count
}

/// When it is told so next.
fn next(window: &mut Window) -> Instant {
    let begin = Instant::now();
    window.ask();
    while !heard(window).contains(&Event::Due) {
        assert!(begin.elapsed() < Duration::from_secs(10), "the display takes none");
        wait(&mut [window], None, None, Some(begin + Duration::from_secs(10)));
    }
    Instant::now()
}

fn a_thread_is_told_at_the_pace_of_the_display() {
    const QUIET: Duration = Duration::from_millis(100);
    let host = Host::new([200, 150]);
    let open = host.within([60, 40]);
    let (begins, begun) = channel();
    let thread = std::thread::spawn(move || {
        let mut window = open().unwrap();
        // Nobody has asked for it yet, and then it comes once for each time that somebody has.
        assert_eq!(told(&mut window, QUIET), 0);
        next(&mut window);
        assert_eq!(told(&mut window, QUIET), 0);
        let times: Vec<Instant> = (0..41).map(|_| next(&mut window)).collect();
        let pace = (times[40] - times[0]) / 40;
        println!("the display takes a frame every {pace:?}");
        assert!((Duration::from_millis(1)..QUIET).contains(&pace));
        begins.send(()).unwrap();
        let (end, mut count) = (Instant::now() + BUSY, 0);
        while next(&mut window) < end {
            count += 1;
        }
        println!("{count} of them while the main thread does nothing for {BUSY:?}");
        // The view goes on the thread that it is of.
        window.owner()
    });
    until(|| begun.try_recv().is_ok());
    std::thread::sleep(BUSY);
    until(|| thread.is_finished());
    drop(thread.join().unwrap());
    assert_eq!(children(host.view()), []);
}

/// For how long the main thread has something else to do.
const BUSY: Duration = Duration::from_millis(300);

fn a_wait_ends_by_a_call_by_a_time_and_by_what_a_view_hears() {
    let (_host, mut window, own, there) = over();
    let (mut waiting, caller) = Called::new().unwrap();
    let begin = Instant::now();
    let time = Duration::from_millis(30);
    while begin.elapsed() < time {
        wait(&mut [&mut window], Some(&waiting), None, Some(begin + time));
    }
    assert!(begin.elapsed() < Duration::from_secs(5) && !waiting.take());
    caller.call();
    wait(&mut [&mut window], Some(&waiting), None, None);
    assert!(waiting.take());
    act(own, Act::Move, there([1.0, 1.0]), 0);
    wait(&mut [&mut window], None, None, None);
    assert_eq!(heard(&mut window).len(), 1);
}

fn the_main_thread_does_what_another_asks_for() {
    let host = Host::new([200, 150]);
    // SAFETY: the window's own view, which goes with it.
    let other = unsafe { Other::new(host.view().raw()) };
    let opening = || Opening::new(System::AppKit, other, None, [60, 40]).unwrap();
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
                let attendant = attendant.clone();
                scope.spawn(move || (0..20).for_each(|_| attendant.call()));
            }
        });
        assert_eq!(count.get(), done - 1);
        rest();
        assert_eq!(count.get(), done);
    }
    // For as long as the window is there.
    attendant.call();
    drop(attendant);
    drop(window);
    rest();
    assert_eq!((count.get(), Rc::strong_count(&count)), (3, 1));
    // It may take its own window with it.
    let own = Rc::new(RefCell::new(None));
    let another = opening();
    let taken = Rc::clone(&own);
    let attendant = another.attend_by(move || drop(taken.take())).unwrap();
    *own.borrow_mut() = another.window();
    assert_eq!(children(host.view()).len(), 1);
    attendant.call();
    drop(attendant);
    rest();
    assert_eq!((children(host.view()), Rc::strong_count(&own)), (vec![], 1));
}

fn a_view_is_as_dark_as_its_window() {
    let host = Host::new([200, 150]);
    let mut shade = Shade::new();
    // Before anything has been said of one, it is as the view that is made next.
    host.wear(true);
    let mut window = host.within([60, 40])().unwrap();
    assert_eq!(shade.is_dark(), Some(true));
    for is_dark in [false, true, false] {
        host.wear(is_dark);
        // Whoever waits for the window hears of it.
        let (begin, mut waits) = (Instant::now(), 0);
        while shade.is_dark() != Some(is_dark) {
            pump();
            wait(
                &mut [&mut window],
                None,
                Some(&shade),
                Some(begin + Duration::from_secs(5)),
            );
            waits += 1;
            assert!(begin.elapsed() < Duration::from_secs(5), "{waits}");
        }
        assert_eq!(heard(&mut window), []);
    }
}

fn a_text_goes_to_the_clipboard_and_comes_from_it() {
    let host = Host::new([200, 150]);
    let mut window = host.within([60, 40])().unwrap();
    for text in ["音色 1", "", "two\nlines"] {
        // Of two at once the last one is there.
        window.copy("another one");
        window.copy(text);
        until(|| clipboard().as_deref() == Some(text));
        window.paste();
        until(|| heard(&mut window).contains(&Event::Pasted));
        assert_eq!(window.pasted().as_deref(), Some(text));
        assert_eq!(window.pasted(), None);
    }
    fill_clipboard(Some("theirs – 他の"));
    window.paste();
    until(|| heard(&mut window).contains(&Event::Pasted));
    assert_eq!(window.pasted().as_deref(), Some("theirs – 他の"));
    // Nothing comes of nothing.
    fill_clipboard(None);
    window.paste();
    rest();
    assert!(!heard(&mut window).contains(&Event::Pasted));
    assert_eq!(window.pasted(), None);
    // A text stays where its window has gone.
    window.copy("the last one");
    until(|| clipboard().as_deref() == Some("the last one"));
    drop(window);
    rest();
    assert_eq!(clipboard().as_deref(), Some("the last one"));
}

/// A view in which its user writes a text of words, and where that is, by the view's points.
fn writes() -> (Host, Window, Object, [f64; 4]) {
    let (host, mut window, own, at) = over();
    host.take_focus();
    window.take_keys(Takes::Words);
    hears(&mut window, Event::Focused(true));
    assert_eq!(Input(own).written(), None);
    let side = |points: u32| pixels([f64::from(points); 2], host.scale())[0];
    window.write_at(Some([5, 10, 7, 30].map(side)));
    // From the lower left corner of the screen on, as the window does, and of the view's the lower one.
    let [x, y] = at([5.0, 30.0]);
    let place = [60.0 + x, 60.0 + y, 2.0, 20.0];
    let input = Input(own);
    until(|| {
        input
            .place()
            .iter()
            .zip(place)
            .all(|(own, place)| (own - place).abs() < 1e-6)
    });
    (host, window, own, place)
}

fn a_text_is_written_by_the_input_method_where_the_cursor_stands() {
    let (_host, mut window, own, _) = writes();
    let input = Input(own);
    let none = Composition::default();
    let composed = |text: &str, at: Option<[usize; 2]>| Composition {
        text: text.to_owned(),
        at: at.map(|[from, to]| from..to),
    };
    let places = |from, count| Places { from, count };
    for (text, chosen, is_dressed, at, count) in [
        ("おんしょく", places(5, 0), false, Some([5, 5]), 5),
        // Two words for the second sign.
        ("音\u{1f3b9}色", places(1, 2), true, Some([1, 2]), 4),
        ("音\u{1f3b9}色", NONE, false, None, 4),
    ] {
        input.compose(text, chosen, is_dressed);
        assert_eq!(heard(&mut window), [Event::Composed], "{text}");
        assert_eq!(window.composed(), composed(text, at));
        assert_eq!(input.written(), Some(places(0, count)));
        // The same once more is nothing new.
        input.compose(text, chosen, is_dressed);
        assert_eq!(heard(&mut window), []);
    }
    input.write("音色\n");
    let signs = ['音', '色'].map(Event::Written);
    assert_eq!(heard(&mut window), [signs[0], signs[1], Event::Composed]);
    assert_eq!((window.composed(), input.written()), (none.clone(), None));
    // One that is to stay as it is, and one that its user leaves with the field.
    input.compose("a", places(1, 0), false);
    input.end();
    assert_eq!(
        heard(&mut window),
        [Event::Composed, Event::Written('a'), Event::Composed]
    );
    assert_eq!((window.composed(), input.written()), (none.clone(), None));
    input.compose("b", places(NOWHERE, 0), false);
    window.write_at(None);
    until(|| input.written().is_none());
    rest();
    assert_eq!(heard(&mut window), [Event::Composed, Event::Composed]);
    // Nobody writes there any more, whatever the method still says.
    input.write("b");
    input.compose("b", places(1, 0), false);
    assert_eq!(heard(&mut window), []);
    assert_eq!((window.composed(), input.written()), (none, None));
    // It begins anew, also where another place follows at once.
    window.write_at(Some([1, 1, 2, 2]));
    rest();
    input.compose("c", places(1, 0), false);
    window.write_at(None);
    window.write_at(Some([1, 1, 2, 2]));
    until(|| input.written().is_none());
}

fn a_key_goes_to_the_input_method_first_where_a_text_of_words_is_written() {
    let (host, mut window, own, _) = writes();
    struck();
    host.strike(["a"; 2], 0);
    assert_eq!((heard(&mut window), struck()), (vec![Event::Written('a')], vec![]));
    // Those that write nothing do what they do, by whatever name the system has for that.
    let none = Modifiers::default();
    for (sign, key) in [("\u{f702}", Key::Left), ("\r", Key::Enter), ("\u{1b}", Key::Escape)] {
        host.strike([sign; 2], 0);
        assert_eq!(
            (heard(&mut window), struck()),
            (vec![Event::Key(key, none)], vec![]),
            "{sign:?}"
        );
    }
    Input(own).leave();
    assert_eq!(heard(&mut window), []);
}

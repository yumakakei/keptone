// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The thread that draws (docs/DESIGN.md §8.4), by windows on the tests' own Wayland
//! compositor, whose display takes a frame every 4 ms: when it draws and when it does
//! not, whichever of the renderers it has.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/compositor/mod.rs"]
mod compositor;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/hosted/mod.rs"]
mod hosted;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/session/mod.rs"]
mod session;
mod shows;

use compositor::{ALL, BARE, Compositor, HOST, Say, Seen, Side};
use hosted::Connection;
use keptone_host::parameters::Parameter;
use keptone_host::view::Last;
use keptone_model::json::parse;
use keptone_platform::{Event, Modifiers, Pointer, Shade, Window};
use keptone_render::gpu::{Device, Devices, Failure, Shown, Surface};
use keptone_render::scene::{Masks, Shape};
use keptone_ui::store::Store;
use keptone_ui::theme::Variant;
use keptone_ui::thread::{Drawing, Editor, Menu, Next, Place, Renderer, Scale};
use session::{Has, Session};
use shows::{DRAWINGS, Shows, State, drawing};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// An editor on a compositor of its own.
struct Desktop {
    editor: Option<Editor>,
    state: Arc<Mutex<State>>,
    compositor: Compositor,
}

impl Desktop {
    fn new(renderer: Renderer) -> Self {
        Self::drawn(drawing(renderer))
    }

    fn drawn(drawing: Drawing) -> Self {
        let compositor = Compositor::new(ALL);
        let socket = compositor.socket.clone();
        let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
        let (editor, state) = opened(window, drawing);
        Self {
            editor: Some(editor),
            state,
            compositor,
        }
    }

    fn editor(&self) -> &Editor {
        self.editor.as_ref().unwrap()
    }

    /// Changes what there is to see, and says so.
    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.state.lock().unwrap();
        change(&mut state);
        state.wake();
    }

    /// Waits for a picture with a colour at its last pixel.
    fn wait_for(&self, colour: u8) {
        self.compositor.wait_for("a colour", |seen| shows(seen, colour));
    }

    fn counts(&self) -> (usize, u32) {
        (
            self.state.lock().unwrap().asked.len(),
            self.compositor.look(|seen| seen.shown.count),
        )
    }

    /// Waits until its content has been asked so often, for as long as other work keeps the processor from it.
    fn wait_until_asked(&self, often: usize) {
        let begin = Instant::now();
        while self.counts().0 < often {
            assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", self.counts());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Waits until nothing is asked for and nothing drawn any more, and says how often both have been.
    fn rest(&self) -> (usize, u32) {
        let (begin, mut before) = (Instant::now(), self.counts());
        loop {
            std::thread::sleep(Duration::from_millis(60));
            let after = self.counts();
            if after == before {
                return after;
            }
            assert!(begin.elapsed() < Duration::from_secs(5), "{before:?}, {after:?}");
            before = after;
        }
    }

    /// How often the window has asked the compositor for anything about its frames.
    fn commits(&self) -> u32 {
        self.compositor.look(|seen| seen.shown.commits)
    }
}

/// An editor in a window, which shows a colour.
fn opened(window: impl FnOnce() -> Option<Window> + Send + 'static, drawing: Drawing) -> (Editor, Arc<Mutex<State>>) {
    let state = Arc::new(Mutex::new(State {
        colour: 50,
        ..State::default()
    }));
    let content = Box::new(Shows(Arc::clone(&state)));
    (
        Editor::open(window, content, drawing, Place::default(), || ()).unwrap(),
        state,
    )
}

/// Whether a colour is at the last pixel of what a compositor shows.
fn shows(seen: &Seen, colour: u8) -> bool {
    seen.shown.pixels.last() == Some(&(0xff00_0709 | u32::from(colour) << 16))
}

/// The tests that count what one thread does have it to themselves.
static ALONE: Mutex<()> = Mutex::new(());

/// A graphics processor of the tests' own, which draws nothing and says what the test has it say.
#[derive(Clone, Copy, Debug)]
struct Says {
    /// Of a window that it is to draw on.
    window: Result<(), Failure>,
    /// Of its frames, one after another, the last one for ever.
    frames: [Result<Shown, Failure>; 3],
    next: usize,
}

impl Device for Says {
    fn surface(&self, _: &Window) -> Result<Box<dyn Surface>, Failure> {
        self.window.map(|()| -> Box<dyn Surface> { Box::new(*self) })
    }
}

impl Surface for Says {
    fn draw(&mut self, _: &[Shape], _: &Masks, _: [u32; 2], _: &mut dyn FnMut()) -> Result<Shown, Failure> {
        let frame = *self.frames.get(self.next).unwrap_or(&self.frames[2]);
        self.next += 1;
        frame
    }

    fn forget(&mut self) {}
}

fn says(
    name: &str,
    window: Result<(), Failure>,
    frames: [Result<Shown, Failure>; 3],
) -> (String, Result<Box<dyn Device>, Failure>) {
    (
        name.to_owned(),
        Ok(Box::new(Says {
            window,
            frames,
            next: 0,
        })),
    )
}

const LOST: Failure = Failure::Refused("vkQueueSubmit", -4);

/// A driver that does not open, one that cannot show anything, and one that takes no frame at first and then is lost.
#[expect(clippy::unnecessary_wraps, reason = "as whoever asks for them has it")]
fn a_lost_one(_: bool) -> Result<Devices, Failure> {
    let all = [
        ("first".to_owned(), Err(Failure::Refused("vkCreateDevice", -3))),
        says("second", Err(Failure::Absent("way")), [Ok(Shown::Same); 3]),
        says("third", Ok(()), [Ok(Shown::Later), Ok(Shown::Later), Err(LOST)]),
        says("fourth", Ok(()), [Ok(Shown::Same); 3]),
    ];
    Ok(Box::new(all.into_iter()))
}

/// One that draws on a window until that is lost.
#[expect(clippy::unnecessary_wraps, reason = "as whoever asks for them has it")]
fn a_lost_window(_: bool) -> Result<Devices, Failure> {
    Ok(Box::new(std::iter::once(says("only", Ok(()), [Ok(Shown::Gone); 3]))))
}

static LOSES: AtomicBool = AtomicBool::new(false);

/// One that calls a frame drawn, of which no word ever comes, and is lost with the next one once the test says so.
#[derive(Debug)]
struct Loses {
    frames: usize,
}

impl Device for Loses {
    fn surface(&self, _: &Window) -> Result<Box<dyn Surface>, Failure> {
        Ok(Box::new(Self { frames: 0 }))
    }
}

impl Surface for Loses {
    fn draw(&mut self, _: &[Shape], _: &Masks, _: [u32; 2], _: &mut dyn FnMut()) -> Result<Shown, Failure> {
        self.frames += 1;
        if LOSES.load(Ordering::Acquire) {
            Err(LOST)
        } else {
            Ok(Shown::Drawn)
        }
    }

    fn forget(&mut self) {}
}

#[expect(clippy::unnecessary_wraps, reason = "as whoever asks for them has it")]
fn one_that_loses(_: bool) -> Result<Devices, Failure> {
    let device: Box<dyn Device> = Box::new(Loses { frames: 0 });
    Ok(Box::new(std::iter::once(("one".to_owned(), Ok(device)))))
}

static GONE: AtomicBool = AtomicBool::new(false);

/// One that takes its time to go.
#[derive(Debug)]
struct Lingers;

impl Device for Lingers {
    fn surface(&self, _: &Window) -> Result<Box<dyn Surface>, Failure> {
        Ok(Box::new(Loses { frames: 0 }))
    }
}

impl Drop for Lingers {
    fn drop(&mut self) {
        std::thread::sleep(Duration::from_millis(50));
        GONE.store(true, Ordering::Release);
    }
}

#[expect(clippy::unnecessary_wraps, reason = "as whoever asks for them has it")]
fn one_that_lingers(_: bool) -> Result<Devices, Failure> {
    let device: Box<dyn Device> = Box::new(Lingers);
    Ok(Box::new(std::iter::once(("one".to_owned(), Ok(device)))))
}

/// None at all.
fn none(with_software: bool) -> Result<Devices, Failure> {
    if with_software {
        Ok(Box::new(std::iter::empty()))
    } else {
        Err(Failure::Absent("Vulkan"))
    }
}

type Case = (fn(bool) -> Result<Devices, Failure>, Renderer, &'static str);

#[test]
fn the_processor_draws_where_no_graphics_processor_does() {
    let _alone = ALONE.lock();
    let cases: [Case; 4] = [
        (a_lost_one, Renderer::Automatic, "vkQueueSubmit failed with -4"),
        (
            a_lost_window,
            Renderer::Automatic,
            "a window that the graphics processor has lost",
        ),
        (none, Renderer::Automatic, "the system has no Vulkan"),
        (none, Renderer::Graphics, "the system has no graphics processor"),
    ];
    for (devices, renderer, why) in cases {
        let drawing = Drawing {
            devices,
            ..drawing(renderer)
        };
        let desktops = [(); 2].map(|()| Desktop::drawn(drawing.clone()));
        for (n, desktop) in (80..).zip(&desktops) {
            desktop.wait_for(50);
            desktop.change(|state| state.colour = n);
            desktop.wait_for(n);
            assert_eq!(desktop.state.lock().unwrap().drawn_by, why);
        }
    }
}

#[test]
fn the_processor_draws_a_part_of_a_hosts_window_whatever_draws_the_others() {
    let _alone = ALONE.lock();
    LOSES.store(false, Ordering::Release);
    let drawing = Drawing {
        devices: one_that_loses,
        ..Drawing::default()
    };
    // The host answers nobody while it opens the editor and while it closes it.
    let mut host = Connection::new(HOST);
    let window = host.window([60, 40]);
    host.compositor.rest();
    let (editor, state) = opened(window, drawing.clone());
    host.compositor.go();
    let another = Desktop::drawn(drawing);
    host.compositor.wait_for("a colour", |seen| shows(seen, 50));
    let begin = Instant::now();
    while another.counts().0 == 0 {
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    let by = [&state, &another.state].map(|state| state.lock().unwrap().drawn_by.clone());
    assert_eq!(by, ["a window whose compositor is the host", "one"]);
    host.compositor.rest();
    drop(editor);
    host.compositor.go();
    host.close().wait_for("the connection's end", |seen| seen.ended);
}

/// The ground of the bar, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;

/// The first and the last column of a bar that have anything on them but its ground and the line below it, of those from
/// one column up to another.
fn ink(bar: &Side, from: usize, to: usize) -> Option<[usize; 2]> {
    let [wide, high] = bar.picture.map(|side| usize::try_from(side).unwrap());
    let is_inked = |x: &usize| (0..high - 2).any(|y| bar.pixels[y * wide + x] != PANEL);
    let mut inked = (from..to).filter(is_inked);
    inked.next().map(|first| [first, inked.next_back().unwrap_or(first)])
}

#[test]
fn a_window_has_its_title_and_a_cross_in_its_own_bar() {
    let _alone = ALONE.lock();
    let long = "Keptone — ".repeat(30);
    for title in ["Keptone — 音色 3", long.as_str(), ""] {
        let compositor = Compositor::new(BARE);
        let (socket, own) = (compositor.socket.clone(), title.to_owned());
        let window = move || Window::on_wayland(Some(&socket), &own, [400, 100]);
        let (editor, _state) = opened(window, drawing(Renderer::Processor));
        compositor.wait_for("a colour", |seen| shows(seen, 50));
        let looks = |scale: usize| {
            let halves = |n: usize| n * scale / 2;
            compositor.look(|seen| {
                let bar = &seen.sides[0];
                assert_eq!(
                    bar.picture.map(|side| usize::try_from(side).unwrap()),
                    [400, 30].map(halves)
                );
                // The cross lies about the middle of the last square, and reaches 4.5 of the editor's pixels from there.
                let [first, last] = ink(bar, halves(370), halves(400)).unwrap();
                let wide = halves(400);
                let is_inked = |x: usize, y: usize| bar.pixels[y * wide + x] != PANEL;
                let mirrored = |x: usize, y: usize| is_inked(x, y) == is_inked(halves(770) - 1 - x, y);
                assert!((0..halves(29)).all(|y| (halves(371)..halves(399)).all(|x| mirrored(x, y))));
                assert!((halves(379)..=halves(381)).contains(&first) && first + last + 1 == halves(770));
                // The title lies about the bar's middle, or from its left end on up to the last square.
                let title_ink = ink(bar, 0, halves(370));
                if title.is_empty() {
                    assert_eq!(title_ink, None);
                } else if title == long {
                    let [first, last] = title_ink.unwrap();
                    assert!(
                        (halves(15)..halves(19)).contains(&first) && last + 12 > halves(370),
                        "{first} {last}"
                    );
                } else {
                    let [first, last] = title_ink.unwrap();
                    assert!((first + last).abs_diff(halves(400)) <= halves(4), "{first} {last}");
                    assert!(last - first > halves(60));
                }
            });
        };
        looks(2);
        compositor.say(Say::Scale(180));
        compositor.wait_for("another scale", |seen| seen.shown.size == [600, 150]);
        looks(3);
        drop(editor);
        compositor.wait_for("the window's end", |seen| seen.ended);
    }
}

#[test]
fn a_long_title_is_cut_off_at_its_end() {
    let _alone = ALONE.lock();
    let bars = ["1", "2"].map(|first| {
        let compositor = Compositor::new(BARE);
        let (socket, own) = (compositor.socket.clone(), first.to_owned() + &" and so on".repeat(30));
        let window = move || Window::on_wayland(Some(&socket), &own, [400, 100]);
        let (_editor, _state) = opened(window, drawing(Renderer::Processor));
        compositor.wait_for("a colour", |seen| shows(seen, 50));
        compositor.look(|seen| seen.sides[0].clone())
    });
    // Where they differ, their beginnings are to be seen.
    let differ = |x: usize| (0..30).any(|y| bars[0].pixels[400 * y + x] != bars[1].pixels[400 * y + x]);
    let columns: Vec<usize> = (0..400).filter(|x| differ(*x)).collect();
    assert!(
        !columns.is_empty() && columns.iter().all(|x| (15..30).contains(x)),
        "{columns:?}"
    );
}

#[test]
fn a_bar_comes_though_nothing_else_changes() {
    let _alone = ALONE.lock();
    let desktop = Desktop::new(Renderer::Processor);
    desktop.wait_for(50);
    let count = desktop.counts().1;
    desktop.compositor.say(Say::Decorated(1));
    desktop.compositor.wait_for(
        "a bar",
        |seen| matches!(seen.sides.as_slice(), [bar, _] if bar.picture == [60, 30] && bar.at == [0, -30]),
    );
    desktop.compositor.say(Say::Decorated(2));
    desktop.compositor.wait_for("no bar", |seen| seen.sides.is_empty());
    assert_eq!(desktop.counts().1, count);
}

#[test]
fn a_graphics_processor_that_is_lost_gives_every_window_back() {
    let _alone = ALONE.lock();
    LOSES.store(false, Ordering::Release);
    let drawing = Drawing {
        devices: one_that_loses,
        ..Drawing::default()
    };
    let desktops = [(); 2].map(|()| Desktop::drawn(drawing.clone()));
    let begin = Instant::now();
    while desktops.iter().any(|desktop| desktop.counts().0 == 0) {
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    LOSES.store(true, Ordering::Release);
    // One that comes finds out, and those that wait for the display's word are drawn as well.
    let another = Desktop::drawn(drawing);
    for desktop in desktops.iter().chain([&another]) {
        desktop.wait_for(50);
        assert_eq!(desktop.state.lock().unwrap().drawn_by, "vkQueueSubmit failed with -4");
    }
}

#[test]
fn everything_of_the_thread_has_gone_before_the_host_goes_on() {
    let _alone = ALONE.lock();
    LOSES.store(false, Ordering::Release);
    let mut desktop = Desktop::drawn(Drawing {
        devices: one_that_lingers,
        ..Drawing::default()
    });
    let begin = Instant::now();
    while desktop.counts().0 == 0 {
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    drop(desktop.editor.take());
    assert!(GONE.load(Ordering::Acquire));
}

#[test]
fn what_a_window_does_not_take_is_shown_once_it_does() {
    let _alone = ALONE.lock();
    let desktop = Desktop::new(Renderer::Processor);
    desktop.wait_for(50);
    desktop.compositor.heed(Say::Keep(true));
    // The second picture goes there, and there is no third.
    desktop.change(|state| state.colour = 70);
    desktop.wait_for(70);
    desktop.change(|state| state.colour = 71);
    std::thread::sleep(Duration::from_millis(40));
    desktop
        .compositor
        .look(|seen| assert_eq!(seen.shown.pixels.last(), Some(&0xff46_0709)));
    desktop.compositor.say(Say::Keep(false));
    desktop.wait_for(71);
}

#[test]
fn the_letters_are_made_anew_once_they_take_too_much() {
    let _alone = ALONE.lock();
    let desktop = Desktop::new(Renderer::Processor);
    desktop.wait_for(50);
    // Letters of hundreds of pixels, of which each size is another one.
    let mut words = Vec::new();
    for n in 1..40u8 {
        desktop.change(|state| (state.colour, state.letter) = (60 + n, 900.0 + f32::from(n)));
        desktop.wait_for(60 + n);
        words.push(desktop.state.lock().unwrap().words);
    }
    assert!(words.iter().all(|words| *words < 5 << 20), "{words:?}");
    let fewer = words.windows(2).filter(|two| two[1] < two[0]).count();
    assert!(fewer >= 1, "{words:?}");
    // What is to be seen is there again, from what is made anew.
    desktop.change(|state| (state.colour, state.letter) = (120, 12.0));
    desktop.wait_for(120);
    desktop
        .compositor
        .look(|seen| assert!(seen.shown.pixels.iter().any(|pixel| pixel & 0xff > 0x80)));
}

#[test]
fn a_frame_is_drawn_as_something_changes_and_no_other() {
    let _alone = ALONE.lock();
    for renderer in DRAWINGS {
        let desktop = Desktop::new(renderer);
        desktop.wait_for(50);
        let before = desktop.rest();
        assert!(before.1 <= 2, "{before:?}");
        // A change is a frame, and a word without one is none.
        desktop.change(|state| state.colour = 90);
        desktop.wait_for(90);
        let (after, commits) = (desktop.counts(), desktop.commits());
        desktop.change(|_| ());
        desktop.wait_until_asked(after.0 + 1);
        assert_eq!(desktop.rest(), (after.0 + 1, after.1), "{renderer:?}");
        assert_eq!(desktop.commits(), commits, "{renderer:?}");
        // The letter lies on it.
        desktop
            .compositor
            .look(|seen| assert!(seen.shown.pixels.iter().any(|pixel| pixel & 0xff > 0x80)));
        let state = desktop.state.lock().unwrap();
        assert_eq!((state.size, state.scale), ([60, 40], 1.0));
        println!("{renderer:?}: drawn by {:?}", state.drawn_by);
        assert_eq!(state.drawn_by.is_empty(), renderer == Renderer::Processor);
    }
}

#[test]
fn what_changes_as_a_frame_is_made_is_the_next_ones() {
    let _alone = ALONE.lock();
    let desktop = Desktop::new(Renderer::Processor);
    desktop.wait_for(50);
    let before = desktop.counts().0;
    desktop.change(|state| (state.colour, state.takes) = (60, Duration::from_millis(40)));
    let begin = Instant::now();
    while desktop.counts().0 == before {
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    // It has said what it shows, and is still at it.
    desktop.change(|state| (state.colour, state.takes) = (61, Duration::ZERO));
    desktop.wait_for(61);
}

#[test]
fn what_moves_is_drawn_once_for_each_frame_of_the_display() {
    const MANY: usize = 40;
    let _alone = ALONE.lock();
    // How many frames the tests' display has at the most since a moment.
    let most = |begin: Instant| usize::try_from(begin.elapsed().as_millis() / 4).unwrap() + 2;
    for renderer in DRAWINGS {
        let desktop = Desktop::new(renderer);
        desktop.wait_for(50);
        let (begin, before) = (Instant::now(), desktop.counts());
        desktop.change(|state| (state.moves, state.next) = (true, Some(Next::Frame)));
        desktop.wait_until_asked(before.0 + MANY);
        desktop.change(|state| (state.moves, state.next) = (false, None));
        let (asked, shown) = desktop.counts();
        let (frames, most_of_them) = (asked - before.0, most(begin));
        assert!(
            frames <= most_of_them,
            "{renderer:?}: {frames} frames, not {most_of_them}"
        );
        assert!(usize::try_from(shown - before.1).unwrap() + 2 >= frames);
        // One that asks for the next frame and shows nothing new is asked as often, and is not drawn.
        let before = desktop.rest();
        let begin = Instant::now();
        desktop.change(|state| state.next = Some(Next::Frame));
        desktop.wait_until_asked(before.0 + MANY);
        let after = desktop.counts();
        let (frames, most_of_them) = (after.0 - before.0, most(begin));
        assert!(
            frames <= most_of_them,
            "{renderer:?}: {frames} frames, not {most_of_them}"
        );
        assert_eq!(after.1, before.1);
    }
}

#[test]
fn an_editor_is_asked_again_at_the_time_that_it_says() {
    let _alone = ALONE.lock();
    let desktop = Desktop::new(Renderer::Processor);
    desktop.wait_for(50);
    let before = desktop.rest().0;
    let time = Instant::now() + Duration::from_millis(80);
    desktop.change(|state| (state.next, state.later) = (Some(Next::At(time)), Some((time, 91))));
    desktop.wait_for(91);
    let state = desktop.state.lock().unwrap();
    // As something has changed, and then at that time.
    let asked = &state.asked[before..];
    assert!(asked.len() <= 2 && asked.last().unwrap().1 >= time, "{asked:?}");
    drop(state);
    // Of two, the one whose time comes first is asked first.
    let another = Desktop::new(Renderer::Processor);
    another.wait_for(50);
    let near = Instant::now() + Duration::from_millis(60);
    another.change(|state| (state.next, state.later) = (Some(Next::At(near)), Some((near, 92))));
    desktop.change(|state| state.next = Some(Next::At(near + Duration::from_secs(20))));
    another.wait_for(92);
}

#[test]
fn no_more_frames_are_drawn_than_the_user_asks_for() {
    let _alone = ALONE.lock();
    let compositor = Compositor::new(ALL);
    let socket = compositor.socket.clone();
    let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
    let state = Arc::new(Mutex::new(State {
        moves: true,
        next: Some(Next::Frame),
        ..State::default()
    }));
    let mut drawing = drawing(Renderer::Processor);
    drawing.settings.frame_rate = Some(50.0);
    let content = Box::new(Shows(Arc::clone(&state)));
    let begin = Instant::now();
    let editor = Editor::open(window, content, drawing, Place::default(), || ()).unwrap();
    while state.lock().unwrap().asked.len() < 10 {
        assert!(begin.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(editor);
    let most = usize::try_from(begin.elapsed().as_millis() / 20).unwrap() + 2;
    let asked = &state.lock().unwrap().asked;
    let least = asked.windows(2).map(|two| two[1].1 - two[0].1).min().unwrap();
    assert!(
        asked.len() <= most && least >= Duration::from_micros(19_500),
        "{} of {most}, {least:?}",
        asked.len()
    );
}

#[test]
fn an_editor_takes_the_windows_size_and_scale_and_hears_the_pointer() {
    let _alone = ALONE.lock();
    for renderer in DRAWINGS {
        let desktop = Desktop::new(renderer);
        desktop.wait_for(50);
        desktop.compositor.say(Say::Configure(80, 70));
        desktop
            .compositor
            .wait_for("another size", |seen| seen.shown.size == [80, 70]);
        desktop.compositor.say(Say::Scale(180));
        desktop
            .compositor
            .wait_for("another scale", |seen| seen.shown.size == [120, 105]);
        assert_eq!(desktop.state.lock().unwrap().scale, 1.5);
        desktop.editor().resize([90, 60]);
        desktop.compositor.wait_for("the host's size", |seen| {
            seen.shown.size == [90, 60] && seen.shown.destination == Some([60, 40])
        });
        desktop.wait_for(50);
        desktop.editor().rescale(3.0);
        desktop.compositor.say(Say::Enter(1.0, 2.0));
        let begin = Instant::now();
        let moved = Event::Pointer(Pointer::Moved([1.5, 3.0], Modifiers::default()));
        let is_so = |state: &State| state.heard.last() == Some(&moved) && state.scale > 2.0;
        while !is_so(&desktop.state.lock().unwrap()) {
            assert!(begin.elapsed() < Duration::from_secs(5));
        }
        desktop.compositor.say(Say::Button(0x110, true));
        desktop.wait_for(51);
        let state = desktop.state.lock().unwrap();
        assert_eq!((state.size, state.scale), ([90, 60], 3.0));
        let own = [
            Event::Resized([80, 70]),
            Event::Rescaled(1.5),
            Event::Resized([120, 105]),
        ];
        assert_eq!(state.heard[..3], own);
    }
}

/// How many threads of this process draw editors, those of a graphics processor's driver, which have the name of who
/// has made them, among them.
fn drawing_threads() -> usize {
    let threads = std::fs::read_dir("/proc/self/task").unwrap();
    let names = threads.filter_map(|thread| std::fs::read_to_string(thread.ok()?.path().join("comm")).ok());
    names.filter(|name| name.trim_end() == "keptone-editor").count()
}

#[test]
fn editors_share_a_thread_that_goes_with_the_last_one() {
    let _alone = ALONE.lock();
    for renderer in DRAWINGS {
        let mut desktops = [(); 3].map(|()| Desktop::new(renderer));
        for (n, desktop) in (60..).zip(&desktops) {
            desktop.change(|state| state.colour = n);
        }
        for (n, desktop) in (60..).zip(&desktops) {
            desktop.wait_for(n);
        }
        let threads: Vec<ThreadId> = desktops
            .iter()
            .flat_map(|desktop| desktop.state.lock().unwrap().asked.clone())
            .map(|(id, _)| id)
            .collect();
        assert!(
            threads
                .iter()
                .all(|id| *id == threads[0] && *id != std::thread::current().id())
        );
        // Another size is that one's alone.
        desktops[2].editor().resize([50, 30]);
        desktops[2]
            .compositor
            .wait_for("a size", |seen| seen.shown.size == [50, 30]);
        desktops[0]
            .compositor
            .look(|seen| assert_eq!(seen.shown.size, [60, 40]));
        // One closes, and its window and what it shows have gone as it has; the others go on.
        let closed = desktops[1].editor.take();
        drop(closed);
        assert_eq!(Arc::strong_count(&desktops[1].state), 1);
        desktops[1].compositor.wait_for("the window's end", |seen| seen.gone);
        desktops[2].change(|state| state.colour = 99);
        desktops[2].wait_for(99);
        // One whose window the user closes hears so, and is drawn no more.
        desktops[0].compositor.say(Say::Close);
        let begin = Instant::now();
        while !desktops[0].state.lock().unwrap().heard.contains(&Event::Closed) {
            assert!(begin.elapsed() < Duration::from_secs(5));
        }
        let before = desktops[0].counts();
        desktops[0].change(|state| state.colour = 98);
        desktops[2].change(|state| state.colour = 97);
        desktops[2].wait_for(97);
        assert_eq!(desktops[0].counts(), before);
        assert!(drawing_threads() >= 1);
        for desktop in &mut desktops {
            drop(desktop.editor.take());
        }
        // The system has one on its list for a moment after its end.
        let begin = Instant::now();
        while drawing_threads() > 0 {
            assert!(begin.elapsed() < Duration::from_secs(5));
        }
    }
}

#[test]
fn an_editor_says_what_its_window_comes_to() {
    let _alone = ALONE.lock();
    // By the desktop's scale, which has none to begin with, and by the host's.
    for scale in [None, Some(1.25)] {
        let compositor = Compositor::new(ALL);
        let state = Arc::new(Mutex::new(State::default()));
        let (sent, closed) = channel();
        let socket = compositor.socket.clone();
        let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
        let content = Box::new(Shows(Arc::clone(&state)));
        let tell = move || sent.send(()).unwrap();
        let place = Place {
            scale,
            reckoned: Scale {
                display: scale.unwrap_or(1.0),
                user: 1.0,
            },
            last: Last::default(),
        };
        let last = place.last.clone();
        let editor = Editor::open(window, content, drawing(Renderer::Processor), place, tell).unwrap();
        assert_eq!((editor.size(), editor.has_closed()), ([60, 40], false));
        let wait_for = |is_right: &dyn Fn() -> bool| {
            let begin = Instant::now();
            while !is_right() {
                assert!(begin.elapsed() < Duration::from_secs(5));
            }
        };
        wait_for(&|| state.lock().unwrap().scale.to_bits() == scale.unwrap_or(1.0).to_bits());
        compositor.say(Say::Configure(90, 50));
        wait_for(&|| editor.size() == [90, 50]);
        assert!(closed.try_recv().is_err());
        // One that its user closes has gone at once, and what it showed with it.
        compositor.say(Say::Close);
        closed.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(editor.has_closed());
        assert_eq!(editor.size(), [90, 50]);
        wait_for(&|| Arc::strong_count(&state) == 1);
        // For the next one of its instance.
        let own = [90.0, 50.0].map(|side| side / scale.unwrap_or(1.0));
        assert_eq!(
            last.size().map(|last| last.map(f64::to_bits)),
            Some(own.map(f64::to_bits))
        );
        // What is said to it then is said to nobody.
        editor.resize([50, 50]);
        editor.rescale(2.0);
        state.lock().unwrap().wake();
        drop(editor);
        assert!(closed.try_recv().is_err());
    }
}

#[test]
fn every_editor_is_drawn_as_the_user_s_files_say_when_the_last_one_opened() {
    let _alone = ALONE.lock();
    let folder = std::env::temp_dir().join(format!("keptone-thread-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let write = |file: &str| std::fs::write(folder.join("settings.json"), file).unwrap();
    let mut drawing = drawing(Renderer::Graphics);
    drawing.store = Store::new(folder.clone());
    // What draws is the files' word as well, and not that of who opens it.
    write(r#"{"ui.renderer": "cpu", "ui.theme": "city-night"}"#);
    let themes = |desktops: &[&Desktop]| {
        let own = desktops
            .iter()
            .map(|desktop| desktop.state.lock().unwrap().theme.clone());
        own.collect::<Vec<String>>()
    };
    let first = Desktop::drawn(drawing.clone());
    first.wait_for(50);
    assert_eq!(themes(&[&first]), ["city-night"]);
    assert_eq!(first.state.lock().unwrap().drawn_by, "");
    // Nothing is drawn anew as another one opens that finds the same.
    let before = first.rest();
    let same = Desktop::drawn(drawing.clone());
    same.wait_for(50);
    assert_eq!(first.rest(), before);
    // Other letters have masks of their own, and those that there were have gone.
    write(r#"{"ui.theme": "ideal-compute", "ui.text.hinting": "full", "ui.text.subpixel": "rgb"}"#);
    let last = Desktop::drawn(drawing);
    let every = [&first, &same, &last];
    let begin = Instant::now();
    while themes(&every) != ["ideal-compute"; 3] {
        assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", themes(&every));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(first.state.lock().unwrap().drawn_by, "");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The scale and the size of a window, by the display's word and by the user's.
fn reckoned(user: f64) -> Place {
    Place {
        scale: None,
        reckoned: Scale { display: 1.0, user },
        last: Last::default(),
    }
}

#[test]
fn an_editor_leaves_its_size_to_the_next_one() {
    let _alone = ALONE.lock();
    let folder = std::env::temp_dir().join(format!("keptone-size-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("settings.json");
    let mut drawing = drawing(Renderer::Processor);
    drawing.store = Store::new(folder.clone());
    // One of 60 by 40 pixels, of which each logical one takes 1.6.
    let closes = |file: &str, user: f64| {
        std::fs::write(&path, file).unwrap();
        let compositor = Compositor::new(ALL);
        let socket = compositor.socket.clone();
        let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
        let (place, content) = (reckoned(user), Box::new(Shows(Arc::default())));
        let last = place.last.clone();
        let editor = Editor::open(window, content, drawing.clone(), place, || ()).unwrap();
        assert_eq!(last.size(), None);
        drop(editor);
        let size = last.size().unwrap();
        (size.map(f64::to_bits), std::fs::read_to_string(&path).unwrap())
    };
    let own = [60.0f64 / 1.6, 40.0 / 1.6].map(f64::to_bits);
    let (size, file) = closes(r#"{"ui.scale": 1.6, "ui.theme": "city-night"}"#, 1.6);
    assert_eq!(size, own);
    let kept = "{\n  \"ui.scale\": 1.6,\n  \"ui.theme\": \"city-night\",\n  \"ui.size\": [38, 25]\n}\n";
    assert_eq!(file, kept);
    // Where the file has that size already, it is left as it is.
    let same = r#"{"ui.size": [38, 25], "ui.scale": 1.6}"#;
    assert_eq!(closes(same, 1.6), (own, same.to_owned()));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn whoever_has_an_editor_hears_of_another_scale() {
    let _alone = ALONE.lock();
    let folder = std::env::temp_dir().join(format!("keptone-scale-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let write = |file: &str| std::fs::write(folder.join("settings.json"), file).unwrap();
    let mut drawing = drawing(Renderer::Processor);
    drawing.store = Store::new(folder.clone());
    let open = |user: f64| {
        let compositor = Compositor::new(ALL);
        let (state, (sent, told)) = (Arc::<Mutex<State>>::default(), channel());
        let socket = compositor.socket.clone();
        let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
        let content = Box::new(Shows(Arc::clone(&state)));
        let tell = move || sent.send(()).unwrap();
        let editor = Editor::open(window, content, drawing.clone(), reckoned(user), tell).unwrap();
        (editor, told, state, compositor)
    };
    let scale = |user: f64| Scale { display: 1.0, user };
    write("{}");
    let (first, told, state, _first) = open(1.0);
    assert_eq!(first.scale(), scale(1.0));
    // The next one opens as the user has set another scale, for which its window has been made and the first one's has not.
    write(r#"{"ui.scale": 1.5}"#);
    let (second, heard, other, _second) = open(1.5);
    told.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!((first.scale(), first.has_closed()), (scale(1.5), false));
    let begin = Instant::now();
    while state.lock().unwrap().scale.to_bits() != 1.5f64.to_bits() {
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    // And one whose window has been made for another scale hears of that as it opens.
    let (third, late, _shows, _third) = open(1.0);
    late.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!((third.scale(), second.scale()), (scale(1.5), scale(1.5)));
    // Nobody is told of what is as it was.
    drop((first, second, third, other));
    assert!([told, heard, late].iter().all(|told| told.try_recv().is_err()));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_text_comes_from_the_input_method_to_where_the_editor_s_user_writes() {
    let _alone = ALONE.lock();
    let desktop = Desktop::new(Renderer::Processor);
    let compositor = &desktop.compositor;
    desktop.wait_for(50);
    for what in [Say::Scale(240), Say::Seat(3), Say::Focus(true)] {
        compositor.say(what);
    }
    // At the compositor's units, whatever the window's pixels are.
    for sides in [[10, 5, 2, 8], [20, 5, 1, 8]] {
        desktop.change(|state| state.writes = Some(sides.map(f64::from)));
        compositor.wait_for("where the user writes", |seen| seen.writes_at == Some(sides));
    }
    let (frames, _) = desktop.rest();
    compositor.say(Say::Compose(Some("音"), Some("いろ"), [3, 3], 0));
    desktop.wait_until_asked(frames + 1);
    let mut state = desktop.state.lock().unwrap();
    assert!(state.heard.contains(&Event::Written('音')), "{:?}", state.heard);
    let (composition, before) = state.composed.take().unwrap();
    assert_eq!((composition.text.as_str(), composition.at), ("いろ", Some(1..1)));
    assert_eq!(before, frames);
    drop(state);
    desktop.change(|state| state.writes = None);
    compositor.wait_for("an end of that", |seen| seen.writes_at.is_none());
}

#[test]
fn whoever_has_an_editor_hears_that_its_user_would_have_the_host_s_menu() {
    let _alone = ALONE.lock();
    let compositor = Compositor::new(ALL);
    let (state, (sent, told)) = (Arc::<Mutex<State>>::default(), channel());
    let socket = compositor.socket.clone();
    let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
    let content = Box::new(Shows(Arc::clone(&state)));
    let tell = move || sent.send(()).unwrap();
    let editor = Editor::open(window, content, drawing(Renderer::Processor), reckoned(1.0), tell).unwrap();
    assert_eq!(editor.menu(), None);
    for place in 1..=3 {
        let menu = Menu {
            parameter: Parameter::Gain,
            at: [f64::from(place), 0.5],
        };
        let mut own = state.lock().unwrap();
        own.menu = Some(menu);
        own.wake();
        drop(own);
        told.recv_timeout(Duration::from_secs(5)).unwrap();
        // It waits for whoever has the editor, whatever is drawn until then.
        let frames = || state.lock().unwrap().asked.len();
        let (before, begin) = (frames(), Instant::now());
        state.lock().unwrap().wake();
        while frames() < before + 1 {
            assert!(begin.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(20));
        // Once each time, and nobody is told again.
        assert_eq!((editor.menu(), editor.menu()), (Some(menu), None));
        assert!(told.try_recv().is_err());
    }
    drop(editor);
}

#[test]
fn nobody_waits_for_a_thread_that_has_failed() {
    let _alone = ALONE.lock();
    let desktops = [(); 2].map(|()| Desktop::drawn(drawing(Renderer::Processor)));
    for desktop in &desktops {
        desktop.wait_for(50);
    }
    let [first, mut second] = desktops;
    let begin = Instant::now();
    first.change(|state| state.fails = true);
    while drawing_threads() > 0 {
        assert!(begin.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    let editor = second.editor.as_mut().unwrap();
    assert_eq!(editor.tell(|window| window.size()), None);
    editor.resize([1, 1]);
    drop((first, second));
    // The next one has a thread of its own.
    Desktop::drawn(drawing(Renderer::Processor)).wait_for(50);
}

/// Where the desktop says whether everything is to be dark.
static BUS: Mutex<String> = Mutex::new(String::new());

/// How often somebody has asked there.
static ASKS: AtomicU8 = AtomicU8::new(0);

fn shade() -> Shade {
    ASKS.fetch_add(1, Ordering::Relaxed);
    Shade::on(&BUS.lock().unwrap())
}

#[test]
fn nobody_asks_a_desktop_whose_word_does_not_count() {
    let _alone = ALONE.lock();
    let session = Session::new(Has::Both, 1);
    BUS.lock().unwrap().clone_from(&session.address);
    ASKS.store(0, Ordering::Relaxed);
    let drawing = Drawing {
        shade,
        ..drawing(Renderer::Processor)
    };
    let desktop = Desktop::drawn(drawing);
    let wait_until = |is_so: &dyn Fn() -> bool| {
        let begin = Instant::now();
        while !is_so() {
            assert!(begin.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let sets = |value: &[u8]| desktop.change(|state| state.sets = Some(("ui.variant", parse(value, 1).unwrap())));
    let is_drawn = |variant: Variant| desktop.state.lock().unwrap().variants.last() == Some(&variant);
    wait_until(&|| is_drawn(Variant::Dark));
    sets(b"\"light\"");
    wait_until(&|| is_drawn(Variant::Light));
    assert_eq!((ASKS.load(Ordering::Relaxed), session.is_heard()), (0, false));
    sets(b"\"auto\"");
    wait_until(&|| is_drawn(Variant::Dark) && session.is_heard());
    assert_eq!(ASKS.load(Ordering::Relaxed), 1);
    // Nor does anybody listen to it any more once the user has said which.
    sets(b"\"light\"");
    wait_until(&|| is_drawn(Variant::Light) && !session.is_heard());
    assert_eq!(ASKS.load(Ordering::Relaxed), 1);
}

#[test]
fn every_editor_is_as_dark_as_the_desktop_says_where_that_is_left_to_it() {
    use Variant::{Dark, Light};
    let _alone = ALONE.lock();
    let session = Session::new(Has::Both, 2);
    BUS.lock().unwrap().clone_from(&session.address);
    let mut drawing = drawing(Renderer::Processor);
    (drawing.settings.variant, drawing.shade) = (None, shade);
    let desktops = [(); 2].map(|()| Desktop::drawn(drawing.clone()));
    let wait_for = |variants: &[Variant]| {
        let begin = Instant::now();
        let is_so = |desktop: &Desktop| desktop.state.lock().unwrap().variants == variants;
        while !desktops.iter().all(is_so) {
            let seen = desktops
                .each_ref()
                .map(|own| own.state.lock().unwrap().variants.clone());
            assert!(begin.elapsed() < Duration::from_secs(5), "{seen:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // From the first frame on, and as it changes, though nothing else happens.
    wait_for(&[Light]);
    let _ = desktops.each_ref().map(Desktop::rest);
    session.change(1);
    wait_for(&[Light, Dark]);
    session.change(2);
    wait_for(&[Light, Dark, Light]);
    // What a user says goes before that.
    let sets = |value: &[u8]| {
        desktops[1].change(|state| state.sets = Some(("ui.variant", parse(value, 1).unwrap())));
    };
    sets(b"\"dark\"");
    wait_for(&[Light, Dark, Light, Dark]);
    session.change(1);
    session.change(2);
    let _ = desktops.each_ref().map(Desktop::rest);
    wait_for(&[Light, Dark, Light, Dark]);
    sets(b"\"auto\"");
    wait_for(&[Light, Dark, Light, Dark, Light]);
    // Where the desktop says neither, everything is dark.
    session.change(0);
    wait_for(&[Light, Dark, Light, Dark, Light, Dark]);
}

#[test]
fn another_scale_is_told_though_nothing_else_happens() {
    let _alone = ALONE.lock();
    LOSES.store(false, Ordering::Release);
    // What draws here never has the display say anything.
    let drawing = Drawing {
        devices: one_that_loses,
        ..drawing(Renderer::Graphics)
    };
    let compositor = Compositor::new(ALL);
    let (state, (sent, told)) = (Arc::<Mutex<State>>::default(), channel());
    let socket = compositor.socket.clone();
    let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
    let content = Box::new(Shows(Arc::clone(&state)));
    let tell = move || sent.send(()).unwrap();
    let editor = Editor::open(window, content, drawing, reckoned(1.0), tell).unwrap();
    let begin = Instant::now();
    while state.lock().unwrap().asked.is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(5));
    }
    let mut own = state.lock().unwrap();
    own.sets = Some(("ui.scale", parse(b"1.5", 1).unwrap()));
    own.wake();
    drop(own);
    told.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        editor.scale(),
        Scale {
            display: 1.0,
            user: 1.5
        }
    );
}

#[test]
fn what_a_user_sets_in_an_editor_holds_for_every_one_and_is_kept() {
    let _alone = ALONE.lock();
    let folder = std::env::temp_dir().join(format!("keptone-sets-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("settings.json");
    let mut drawing = drawing(Renderer::Processor);
    drawing.store = Store::new(folder.clone());
    std::fs::write(&path, r#"{"ui.theme": "city-night", "another's": 1}"#).unwrap();
    let every = [(); 2].map(|()| {
        let compositor = Compositor::new(ALL);
        let (state, (sent, told)) = (Arc::<Mutex<State>>::default(), channel());
        let socket = compositor.socket.clone();
        let window = move || Window::on_wayland(Some(&socket), "", [60, 40]);
        let content = Box::new(Shows(Arc::clone(&state)));
        let tell = move || sent.send(()).unwrap();
        let editor = Editor::open(window, content, drawing.clone(), reckoned(1.0), tell).unwrap();
        (editor, told, state, compositor)
    });
    let states = || every.iter().map(|(_, _, state, _)| state.lock().unwrap());
    let wait_for = |is_so: &dyn Fn(&State) -> bool| {
        let begin = Instant::now();
        while !states().all(|state| is_so(&state)) {
            assert!(begin.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let sets = |n: usize, name: &'static str, value: &str| {
        let mut state = every[n].2.lock().unwrap();
        state.sets = Some((name, parse(value.as_bytes(), 1).unwrap()));
        state.wake();
    };
    wait_for(&|state| state.theme == "city-night");
    sets(0, "ui.scale", "1.5");
    wait_for(&|state| state.scale.to_bits() == 1.5f64.to_bits());
    for (editor, told, ..) in &every {
        told.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            editor.scale(),
            Scale {
                display: 1.0,
                user: 1.5
            }
        );
    }
    // With what somebody else has written there meanwhile.
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(
        file.contains("\"another's\": 1") && file.contains("\"ui.scale\": 1.5"),
        "{file}"
    );
    std::fs::write(&path, file.replace("city-night", "ideal-compute")).unwrap();
    sets(1, "ui.variant", "\"light\"");
    wait_for(&|state| state.theme == "ideal-compute");
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(
        file.contains("\"ui.variant\": \"light\"") && file.contains("ideal-compute"),
        "{file}"
    );
    assert!(states().all(|state| state.wrong.is_empty()));
    // Where it cannot be kept, it holds all the same, and the user hears why it goes no further than this.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    sets(0, "ui.theme", "\"membrane\"");
    wait_for(&|state| state.theme == "membrane" && state.wrong.len() == 1);
    assert!(states().all(|state| state.wrong[0].starts_with("settings.json: ")));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_theme_is_written_out_once_a_user_asks_for_that() {
    let _alone = ALONE.lock();
    let folder = std::env::temp_dir().join(format!("keptone-writes-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("settings.json"), r#"{"ui.theme": "city-night"}"#).unwrap();
    let mut drawing = drawing(Renderer::Processor);
    drawing.store = Store::new(folder.clone());
    let compositors = [(); 2].map(|()| Compositor::new(ALL));
    let every = compositors.each_ref().map(|compositor| {
        let socket = compositor.socket.clone();
        opened(move || Window::on_wayland(Some(&socket), "", [60, 40]), drawing.clone())
    });
    let ask = |n: usize, is_so: &dyn Fn(&State) -> bool| {
        let mut state = every[n].1.lock().unwrap();
        state.exports += 1;
        state.wake();
        drop(state);
        let begin = Instant::now();
        while !every.iter().all(|(_, state)| is_so(&state.lock().unwrap())) {
            assert!(begin.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // Whichever of them asks, all of them say into which file, and have that theme among the others.
    for (n, file, name) in [
        (0, "my-city-night-dark.keptone-theme", "my-city-night"),
        (1, "my-city-night-2-dark.keptone-theme", "my-city-night-2"),
    ] {
        ask(n, &|state| state.written.as_deref() == Some(file));
        assert!(folder.join("themes").join(file).is_file());
        let is_there = |state: &State| state.themes.iter().any(|(own, _)| own == name);
        assert!(every.iter().all(|(_, state)| is_there(&state.lock().unwrap())));
    }
    assert!(
        every
            .iter()
            .all(|(_, state)| state.lock().unwrap().theme == "city-night")
    );
    // Where it cannot be written they say why.
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, "").unwrap();
    ask(0, &|state| {
        state.written.is_none() && state.wrong.iter().any(|wrong| wrong.starts_with("themes: "))
    });
    std::fs::remove_file(&folder).unwrap();
}

#[test]
fn an_editor_without_a_window_is_none() {
    let _alone = ALONE.lock();
    let state = Arc::new(Mutex::new(State::default()));
    let nowhere = || Window::on_wayland(Some(c"/keptone/has/no/such/socket"), "", [60, 40]);
    let content = Box::new(Shows(Arc::clone(&state)));
    let editor = Editor::open(nowhere, content, Drawing::default(), Place::default(), || ());
    assert!(editor.is_none());
    assert_eq!((Arc::strong_count(&state), state.lock().unwrap().asked.len()), (1, 0));
}

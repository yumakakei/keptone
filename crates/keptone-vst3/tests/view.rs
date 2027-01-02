// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The editor through VST3's binary interface (docs/DESIGN.md §7.2, §8.1), on a desktop without a
//! screen: a view within a window of a host's, and what a host may do with it in any order.
#![cfg(any(target_os = "linux", windows))]

#[cfg(target_os = "linux")]
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod desktop;
#[cfg(windows)]
#[path = "../../keptone-platform/tests/desktop/mod.rs"]
mod desktop;
mod simulator;
#[path = "../../keptone-ui/tests/user/mod.rs"]
mod user;

use core::cell::{Cell, RefCell};
use core::ffi::{CStr, c_char, c_void};
use core::mem::offset_of;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use desktop::{Host as Desktop, NOWHERE, Number, pointer, pump};
use keptone_host::parameters::{Extent, Parameter};
use keptone_model::id::PartParameter;
use keptone_vst3::abi::{
    self, FUnknownVtbl, IPlugFrame, IPlugFrameVtbl, IPlugView, IPlugViewVtbl, IRunLoop, IRunLoopVtbl, ITimerHandler,
    ITimerHandlerVtbl, Interface, Tresult, Tuid, ViewRect,
};
use simulator::{ANY, Edit, Event, Face, Host, Seen, Terms, View, curve, held, query, rect, release};

/// One test at a time from its first allocation on, as one thread draws every editor of the process, and what that has
/// taken is counted.
static ALONE: Mutex<()> = Mutex::new(());

/// The ground of the header, what lies below it, and what stands out from everything else, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;
const CANVAS: u32 = 0xff17_130f;
const ACCENT: u32 = 0xff7f_d9b5;

/// The system in whose windows a view lies here, and another one.
#[cfg(target_os = "linux")]
const SYSTEMS: [&CStr; 2] = [abi::X11_EMBED_WINDOW_ID, abi::HWND];
#[cfg(windows)]
const SYSTEMS: [&CStr; 2] = [abi::HWND, abi::X11_EMBED_WINDOW_ID];
const OWN: &CStr = SYSTEMS[0];

/// What the host puts a view in, which gives it the sizes that it asks for, or does not, and has a run loop, or none.
#[repr(C)]
struct Frame {
    interface: IPlugFrame,
    run_loop: IRunLoop,
    holders: AtomicU32,
    gives: Cell<bool>,
    calls: bool,
    refuses: Cell<bool>,
    asked: RefCell<Vec<ViewRect>>,
    /// Whom the run loop calls, each after so many milliseconds. It does not hold them.
    timers: RefCell<Vec<(*mut ITimerHandler, u64)>>,
}

const RUN_LOOP: usize = offset_of!(Frame, run_loop);

static FRAME: IPlugFrameVtbl = IPlugFrameVtbl {
    unknown: counted::<0>(),
    resize_view: Some(resize_view),
};

static LOOP: IRunLoopVtbl = IRunLoopVtbl {
    unknown: counted::<RUN_LOOP>(),
    register_event_handler: None,
    unregister_event_handler: None,
    register_timer: Some(register_timer),
    unregister_timer: Some(unregister_timer),
};

const fn counted<const FACE: usize>() -> FUnknownVtbl {
    FUnknownVtbl {
        query_interface: Some(other::<FACE>),
        add_ref: Some(add_ref::<FACE>),
        release: Some(let_go::<FACE>),
    }
}

/// The frame of a pointer to one of its interfaces.
///
/// # Safety
///
/// The pointer is that of the interface so many bytes behind a frame, which lies there.
unsafe fn frame<'a, const FACE: usize>(raw: *mut c_void) -> &'a Frame {
    // SAFETY: the caller's.
    let whole = unsafe { raw.byte_sub(FACE) };
    // SAFETY: as above.
    unsafe { &*whole.cast::<Frame>() }
}

unsafe extern "system" fn other<const FACE: usize>(
    raw: *mut c_void,
    asked: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    // SAFETY: the plugin gives back what it was given.
    let frame = unsafe { frame::<FACE>(raw) };
    // SAFETY: an identifier of the plugin's.
    let is_loop = unsafe { asked.cast::<Tuid>().read() } == abi::IRUN_LOOP && frame.calls;
    let (found, result) = if is_loop {
        frame.holders.fetch_add(1, Ordering::Relaxed);
        (ptr::from_ref(&frame.run_loop).cast_mut().cast(), abi::OK)
    } else {
        (ptr::null_mut(), abi::NO_INTERFACE)
    };
    // SAFETY: the plugin's room for a pointer.
    unsafe { object.write(found) };
    result
}

unsafe extern "system" fn add_ref<const FACE: usize>(raw: *mut c_void) -> u32 {
    // SAFETY: the plugin gives back what it was given.
    unsafe { frame::<FACE>(raw) }.holders.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn let_go<const FACE: usize>(raw: *mut c_void) -> u32 {
    // SAFETY: as above.
    let before = unsafe { frame::<FACE>(raw) }.holders.fetch_sub(1, Ordering::Relaxed);
    assert!(before > 1, "the host holds it as well");
    before - 1
}

unsafe extern "system" fn register_timer(raw: *mut c_void, handler: *mut ITimerHandler, every: u64) -> Tresult {
    // SAFETY: as above.
    let frame = unsafe { frame::<RUN_LOOP>(raw) };
    if frame.refuses.get() {
        return abi::FALSE;
    }
    frame.timers.borrow_mut().push((handler, every));
    abi::OK
}

unsafe extern "system" fn unregister_timer(raw: *mut c_void, handler: *mut ITimerHandler) -> Tresult {
    // SAFETY: as above.
    let mut timers = unsafe { frame::<RUN_LOOP>(raw) }.timers.borrow_mut();
    let place = timers.iter().position(|(own, _)| *own == handler);
    timers.remove(place.expect("a handler that it calls"));
    abi::OK
}

unsafe extern "system" fn resize_view(raw: *mut c_void, view: *mut IPlugView, size: *mut ViewRect) -> Tresult {
    // SAFETY: as above.
    let frame = unsafe { frame::<0>(raw) };
    // SAFETY: the plugin's rectangle.
    let mut size = unsafe { size.read() };
    frame.asked.borrow_mut().push(size);
    if !frame.gives.get() {
        return abi::FALSE;
    }
    // SAFETY: the view of an editor's, which lies there.
    let view = unsafe { Face::<IPlugViewVtbl>::of(view.cast()) };
    // SAFETY: the plugin's function, with its own pointer and a size.
    unsafe { view.table.on_size.unwrap()(view.raw, &raw mut size) }
}

impl Frame {
    const fn raw(&self) -> *mut IPlugFrame {
        ptr::from_ref(self).cast_mut().cast()
    }

    fn new() -> Self {
        Self {
            interface: Interface {
                vtbl: ptr::from_ref(&FRAME).cast_mut(),
            },
            run_loop: Interface {
                vtbl: ptr::from_ref(&LOOP).cast_mut(),
            },
            holders: AtomicU32::new(1),
            gives: Cell::new(true),
            calls: false,
            refuses: Cell::new(false),
            asked: RefCell::default(),
            timers: RefCell::default(),
        }
    }

    /// One with a run loop.
    fn calling() -> Self {
        Self {
            calls: true,
            ..Self::new()
        }
    }

    /// After how many milliseconds each time its run loop calls whom it calls.
    fn every(&self) -> Vec<u64> {
        self.timers.borrow().iter().map(|(_, every)| *every).collect()
    }

    /// Has it call them once.
    fn tick(&self) {
        let timers = self.timers.borrow().clone();
        for (handler, _) in timers {
            // SAFETY: a handler of the plugin's, which it has not taken back.
            let handler = unsafe { Face::<ITimerHandlerVtbl>::of(handler.cast()) };
            // SAFETY: the plugin's function, with its own pointer.
            unsafe { handler.table.on_timer.unwrap()(handler.raw) };
        }
    }
}

/// The one window within the desktop's own.
fn only(desktop: &Desktop) -> Number {
    let children = desktop.children(desktop.window);
    let [own] = children.as_slice() else {
        panic!("{children:?}");
    };
    *own
}

/// Waits until the editor has a size and is drawn at it: its header from side to side, which is so many pixels high, and
/// what lies below that.
fn drawn(desktop: &Desktop, size: [u16; 2], header: usize) {
    let (own, begin, wide) = (only(desktop), Instant::now(), usize::from(size[0]));
    while desktop.size(own) != size {
        assert!(begin.elapsed() < Duration::from_secs(10));
    }
    desktop.wait_for(own, size, |x, y, pixel| match y {
        1..4 if x < 10 || x + 10 > wide => pixel == PANEL,
        y if x < 10 && (1..header).contains(&y) => pixel == PANEL,
        y if x < 10 && (header + 4..header + 40).contains(&y) => pixel == CANVAS,
        _ => true,
    });
}

/// Over how many rows of the part below the graph the output's line reaches.
fn reach(desktop: &Desktop, own: Number, size: [u16; 2]) -> usize {
    let [wide, high] = size.map(usize::from);
    let pixels = desktop.pixels(own, size);
    let rows = pixels[(high - 100) * wide..].chunks_exact(wide);
    rows.filter(|row| row.contains(&ACCENT)).count()
}

#[test]
fn a_view_lies_in_a_host_s_window() {
    let _alone = ALONE.lock();
    let Some(desktop) = Desktop::new([1_900, 1_200]) else {
        return;
    };
    let host = Host::new();
    let (view, frame) = (View::of(&host, Some(abi::EDITOR)).unwrap(), Frame::new());
    view.put_in(frame.raw());
    assert_eq!(view.size(), [1_200, 760]);
    // Before it has a window its size goes with the scale, for which nobody is asked.
    assert_eq!(view.scale(1.5), abi::OK);
    assert_eq!(view.size(), [1_800, 1_140]);
    // SAFETY: the plugin's function, with its own pointer.
    assert_eq!(unsafe { view.0.table.can_resize.unwrap()(view.0.raw) }, abi::OK);
    assert_eq!(view.adjusted([10, 20, 20, 2_020]), [10, 20, 1_330, 2_020]);
    assert_eq!(view.adjusted([-10, 20, 1_990, 10]), [-10, 20, 1_990, 860]);
    assert_eq!(view.resize([30, 40, 1_430, 940]), abi::OK);
    assert_eq!(desktop.children(desktop.window), []);
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    drawn(&desktop, [1_400, 900], 78);
    assert_eq!(view.resize([0, 0, 1_500, 950]), abi::OK);
    drawn(&desktop, [1_500, 950], 78);
    // Its size is what the host has given it, whatever its window has.
    desktop.resize(only(&desktop), [1_300, 900]);
    drawn(&desktop, [1_300, 900], 78);
    assert_eq!(view.size(), [1_500, 950]);
    // At another scale it asks its frame for the size at which it shows as much, and has that once the host gives it.
    assert_eq!(view.scale(1.0), abi::OK);
    drawn(&desktop, [1_000, 633], 52);
    assert_eq!(view.size(), [1_000, 633]);
    frame.gives.set(false);
    assert_eq!(view.scale(2.0), abi::OK);
    drawn(&desktop, [1_000, 633], 104);
    assert_eq!(view.size(), [1_000, 633]);
    assert_eq!(view.scale(1.0), abi::OK);
    let asked = [[1_000, 633], [2_000, 1_266], [500, 317]].map(|[wide, high]| rect([0, 0, wide, high]));
    assert_eq!(*frame.asked.borrow(), asked);
    // Without one there is nobody to ask, and it keeps its size.
    view.put_in(ptr::null_mut());
    assert_eq!(frame.holders.load(Ordering::Relaxed), 1);
    assert_eq!(view.scale(1.25), abi::OK);
    drawn(&desktop, [1_000, 633], 65);
    // Out of the window, into it again, and gone with the last who held it.
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::FALSE);
    assert_eq!(view.remove(), abi::OK);
    assert_eq!(desktop.children(desktop.window), []);
    view.put_in(frame.raw());
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    drawn(&desktop, [1_000, 633], 65);
    view.end();
    assert_eq!(desktop.children(desktop.window), []);
    assert_eq!(frame.holders.load(Ordering::Relaxed), 1);
}

#[test]
fn another_scale_of_the_user_s_asks_the_host_for_another_size() {
    let _alone = ALONE.lock();
    let Some(folder) = user::folder("another_scale_of_the_user_s_asks_the_host_for_another_size") else {
        return;
    };
    let Some(desktop) = Desktop::new([1_900, 1_200]) else {
        return;
    };
    let hosts = [(); 2].map(|()| Host::new());
    let frames = [(); 2].map(|()| Frame::calling());
    let view_of = |place: usize| {
        let view = View::of(&hosts[place], Some(abi::EDITOR)).unwrap();
        view.put_in(frames[place].raw());
        view
    };
    // An instance's first editor is as large as any was that closed last.
    user::set(&folder, r#"{"ui.size": [1000, 640]}"#);
    let first = view_of(0);
    assert_eq!(first.size(), [1_000, 640]);
    assert_eq!(first.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    drawn(&desktop, [1_000, 640], 52);
    // As the next one opens the user has set another scale, by which the one that is open is drawn from then on as well.
    user::set(&folder, r#"{"ui.size": [1000, 640], "ui.scale": 1.5}"#);
    let second = view_of(1);
    assert_eq!(
        (second.size(), second.adjusted([0, 0, 1, 1])),
        ([1_500, 960], [0, 0, 1_320, 840])
    );
    assert_eq!(second.attach(pointer(desktop.root), Some(OWN)), abi::OK);
    let begin = Instant::now();
    while frames[0].asked.borrow().is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(10));
        frames[0].tick();
        pump();
    }
    assert_eq!(first.size(), [1_500, 960]);
    drawn(&desktop, [1_500, 960], 78);
    second.end();
    assert_eq!(first.resize([0, 0, 1_800, 1_200]), abi::OK);
    drawn(&desktop, [1_800, 1_200], 78);
    first.end();
    let asked = frames.each_ref().map(|frame| frame.asked.borrow().clone());
    assert_eq!(asked, [vec![rect([0, 0, 1_500, 960])], vec![]]);
    let kept = "{\n  \"ui.size\": [1200, 800],\n  \"ui.scale\": 1.5\n}\n";
    assert_eq!(user::settings(&folder), kept);
    // An instance's next one is as large as its last.
    for (place, size) in [(0, [1_800, 1_200]), (1, [1_500, 960])] {
        let view = view_of(place);
        assert_eq!(view.size(), size);
        view.end();
    }
}

#[cfg(windows)]
#[test]
fn a_view_has_the_scale_of_the_display_on_which_it_comes_to_lie() {
    let _alone = ALONE.lock();
    let host = Host::new();
    let (view, frame) = (View::of(&host, Some(abi::EDITOR)).unwrap(), Frame::new());
    view.put_in(frame.raw());
    assert_eq!(view.size(), [1_200, 760]);
    // Another scale than 1 where the desktop of whoever runs the tests has one.
    desktop::hear_of_dots();
    let desktop = Desktop::new([1_900, 1_200]).unwrap();
    let scale = desktop.other().scale().unwrap();
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    let [wide, high] = view.size();
    let asked = std::mem::take(&mut *frame.asked.borrow_mut());
    assert_eq!(asked.len(), usize::from(scale > 1.0));
    assert!(asked.iter().all(|size| *size == rect([0, 0, wide, high])));
    assert!((f64::from(wide) - 1_200.0 * scale).abs() < 1.0 && (f64::from(high) - 760.0 * scale).abs() < 1.0);
    let header = if scale > 1.4 { 78 } else { 52 };
    drawn(&desktop, [wide, high].map(|side| u16::try_from(side).unwrap()), header);
    view.end();
    assert_eq!(frame.holders.load(Ordering::Relaxed), 1);
}

#[test]
fn it_shows_what_the_plugin_does() {
    let _alone = ALONE.lock();
    let Some(desktop) = Desktop::new([1_200, 760]) else {
        return;
    };
    let host = Host::new();
    let view = View::of(&host, Some(abi::EDITOR)).unwrap();
    assert!(host.activate(48_000.0));
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    drawn(&desktop, [1_200, 760], 52);
    let own = only(&desktop);
    let begin = Instant::now();
    let wait = |sounds: bool| {
        while (reach(&desktop, own, [1_200, 760]) > 20) != sounds {
            assert!(begin.elapsed() < Duration::from_secs(20));
            host.attend(&host.block(&[], &[], 480));
        }
    };
    wait(false);
    host.attend(&host.block(&[], &[Event::on(0, 1, [0, 57], 1.0)], 480));
    wait(true);
    // Another algorithm, by the host's curve: the picture is another.
    let before = desktop.pixels(own, [1_200, 600]);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    host.attend(&host.block(&[curve(algorithm.id().bits(), &[(0, 1.0)])], &[], 64));
    while desktop.pixels(own, [1_200, 600])[60 * 1_200..] == before[60 * 1_200..] {
        assert!(begin.elapsed() < Duration::from_secs(20));
        host.attend(&host.block(&[], &[], 64));
    }
    host.attend(&host.block(&[], &[Event::off(0, 1, [0, 57])], 480));
    wait(false);
    // A value asks for the main thread while there is an editor to show it, and for nobody once that has gone.
    let asks = |value: f64| {
        host.attend(&host.block(&[], &[], 64));
        host.attend(&host.block(&[curve(algorithm.id().bits(), &[(0, value)])], &[], 64))
    };
    assert!(asks(0.25));
    view.end();
    assert!(!asks(0.5));
    host.deactivate();
}

#[test]
fn what_a_user_moves_goes_to_the_host() {
    let _alone = ALONE.lock();
    let Some(desktop) = Desktop::new([1_200, 760]) else {
        return;
    };
    let host = Host::new();
    let (view, frame) = (View::of(&host, Some(abi::EDITOR)).unwrap(), Frame::calling());
    assert!(host.activate(48_000.0));
    view.put_in(frame.raw());
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    drawn(&desktop, [1_200, 760], 52);
    let own = only(&desktop);
    let algorithm = Parameter::Part(0, PartParameter::of_name("voice.algorithm").unwrap());
    let id = algorithm.id().bits();
    let edits = || Seen::list(&host.seen().edits);
    // It hears of it on its main thread, as its run loop calls the plugin or as that thread has its messages, whether it
    // calls blocks or none.
    for (number, renders) in [(2.0, true), (3.0, false), (4.0, true)] {
        if !desktop.click(own, [652, 25]) {
            return;
        }
        let (begin, mut told) = (Instant::now(), Vec::new());
        while told.len() < 3 {
            let is_soon = begin.elapsed() < Duration::from_secs(5);
            assert!(is_soon, "{told:?}: {}", desktop.pointed());
            if renders {
                let block = host.block(&[], &[], 64);
                assert!(!block.changes.iter().any(|curve| curve.id == id));
            }
            frame.tick();
            pump();
            told.extend(edits());
        }
        let value = algorithm.normalized(number);
        assert_eq!(told, [Edit::Begin(id), Edit::Perform(id, value), Edit::End(id)]);
        assert_eq!(host.value(id), value);
        // The host sends it to the processor as its own word, which changes nothing any more and is not told again.
        let block = host.block(&[curve(id, &[(0, value)])], &[], 64);
        host.attend(&block);
        assert!(!block.changes.iter().any(|curve| curve.id == id));
        assert_eq!((edits(), host.value(id)), (vec![], value));
    }
    view.end();
    host.deactivate();
}

#[test]
fn the_host_shows_its_own_menu_of_a_value() {
    let _alone = ALONE.lock();
    let transpose = Parameter::Part(0, PartParameter::of_name("voice.transpose").unwrap());
    // Beside one that has a menu, one that has the first of the handler's interfaces alone, and so none.
    for whole in [true, false] {
        let Some(desktop) = Desktop::new([1_200, 760]) else {
            return;
        };
        let host = Host::with(whole);
        let (view, frame) = (View::of(&host, Some(abi::EDITOR)).unwrap(), Frame::calling());
        view.put_in(frame.raw());
        assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
        drawn(&desktop, [1_200, 760], 52);
        let own = only(&desktop);
        let there = (view.0.raw.addr(), transpose.id().bits(), [950, 218]);
        // It may take the view out of its window while it shows one.
        for removes in [false, true] {
            host.seen().removes.store(removes, Ordering::Relaxed);
            if !desktop.click_right(own, [950, 218]) {
                return;
            }
            let begin = Instant::now();
            let mut menus = Vec::new();
            // A while suffices for what is not to come.
            let most = Duration::from_millis(if whole { 5_000 } else { 200 });
            while menus.is_empty() && begin.elapsed() < most {
                frame.tick();
                pump();
                menus.extend(Seen::list(&host.seen().menus));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(menus, if whole { vec![there] } else { vec![] }, "{}", desktop.pointed());
            // The plugin holds none of them any longer.
            assert_eq!(host.seen().held_menus.load(Ordering::Relaxed), 0);
        }
        assert_eq!(desktop.children(desktop.window).is_empty(), whole);
        view.end();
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
    let Some(desktop) = Desktop::new([1_200, 760]) else {
        return;
    };
    let host = Host::new();
    let (view, frame) = (View::of(&host, Some(abi::EDITOR)).unwrap(), Frame::calling());
    assert!(host.activate(48_000.0));
    view.put_in(frame.raw());
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    drawn(&desktop, [1_200, 760], 52);
    let own = only(&desktop);
    let restarts = || Seen::list(&host.seen().restarts);
    restarts();
    for (at, before) in PLACES {
        desktop.wait_for(own, [1_200, 760], |x, y, pixel| (x, y) != before || pixel == ACCENT);
        if !desktop.click(own, at) {
            return;
        }
    }
    let (begin, mut told) = (Instant::now(), Vec::new());
    while told.is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(5), "{}", desktop.pointed());
        host.block(&[], &[], 64);
        frame.tick();
        pump();
        told = restarts();
    }
    // What sounds goes on as it was until the host has activated it again.
    let count = |parts| i32::try_from(Parameter::count(Extent::new(parts, 6)) + 16 * 134 + 1).unwrap();
    assert_eq!((told, host.count()), (vec![abi::LATENCY_CHANGED], count(2)));
    host.deactivate();
    assert!(host.activate(48_000.0));
    frame.tick();
    pump();
    let told = restarts().into_iter().fold(0, |every, own| every | own);
    assert!(told & abi::PARAM_TITLES_CHANGED != 0, "{told:x}");
    assert_eq!(host.count(), count(3));
    let level = Parameter::Part(2, PartParameter::of_name("voice.op1.output_level").unwrap());
    let id = level.id().bits();
    host.attend(&host.block(&[curve(id, &[(0, 0.125)])], &[], 64));
    assert_eq!(host.value(id).to_bits(), 0.125f64.to_bits());
    view.end();
    host.deactivate();
}

#[test]
fn a_run_loop_calls_the_plugin_while_its_editor_is_open() {
    let _alone = ALONE.lock();
    let Some(desktop) = Desktop::new([1_200, 760]) else {
        return;
    };
    let host = Host::new();
    let (view, frame) = (View::of(&host, Some(abi::EDITOR)).unwrap(), Frame::calling());
    assert!(host.activate(48_000.0));
    view.put_in(frame.raw());
    assert_eq!(frame.every(), []);
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    assert_eq!(frame.every(), [30]);
    drawn(&desktop, [1_200, 760], 52);
    // Whom it calls is that and nothing else.
    let raw = frame.timers.borrow()[0].0.cast();
    for (id, there) in [
        (abi::FUNKNOWN, true),
        (abi::ITIMER_HANDLER, true),
        (abi::IPLUG_VIEW, false),
    ] {
        // SAFETY: an interface of the plugin's.
        let other = unsafe { query(raw, &id) };
        assert_eq!(other, there.then_some(raw));
        // SAFETY: as above, which the host has held once.
        assert!(!there || unsafe { release(raw) } == 1);
    }
    // The host has no list for what the plugin changes, and so does not hear that the main thread is asked for.
    let (own, begin) = (only(&desktop), Instant::now());
    let unheard = Terms { room: None, ..ANY };
    let wait = |sounds: bool| {
        while (reach(&desktop, own, [1_200, 760]) > 20) != sounds {
            assert!(begin.elapsed() < Duration::from_secs(20));
            host.render(&[], &[], 480, unheard);
            frame.tick();
        }
    };
    wait(false);
    host.render(&[], &[Event::on(0, 1, [0, 57], 1.0)], 480, unheard);
    wait(true);
    host.render(&[], &[Event::off(0, 1, [0, 57])], 480, unheard);
    wait(false);
    // It is the loop of what the view lies in, for as long as it is open.
    let another = Frame::calling();
    view.put_in(another.raw());
    assert_eq!((frame.every(), another.every()), (vec![], vec![30]));
    assert_eq!(frame.holders.load(Ordering::Relaxed), 1);
    view.put_in(ptr::null_mut());
    assert_eq!(another.every(), []);
    view.put_in(frame.raw());
    assert_eq!(frame.every(), [30]);
    assert_eq!(view.remove(), abi::OK);
    assert_eq!(frame.every(), []);
    assert_eq!(view.attach(pointer(NOWHERE), Some(OWN)), abi::FALSE);
    assert_eq!(frame.every(), []);
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
    assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::FALSE);
    assert_eq!(frame.every(), [30]);
    // One that takes nobody is not asked to let anybody go.
    another.refuses.set(true);
    view.put_in(another.raw());
    view.put_in(frame.raw());
    assert_eq!(frame.every(), [30]);
    view.end();
    assert_eq!(frame.every(), []);
    for frame in [frame, another] {
        assert_eq!(frame.holders.load(Ordering::Relaxed), 1);
    }
    host.deactivate();
}

#[test]
fn what_makes_no_sense_is_refused() {
    let _alone = ALONE.lock();
    let Some(desktop) = Desktop::new([60, 40]) else { return };
    let host = Host::new();
    for name in [None, Some(c""), Some(c"editors"), Some(c"Editor")] {
        assert!(View::of(&host, name).is_none());
    }
    let view = View::of(&host, Some(abi::EDITOR)).unwrap();
    for (system, result) in [
        (Some(OWN), abi::OK),
        (Some(c"WaylandSurfaceID"), abi::FALSE),
        (Some(SYSTEMS[1]), abi::FALSE),
        (Some(c"NSView"), abi::FALSE),
        (None, abi::FALSE),
    ] {
        assert_eq!(view.supports(system), result);
    }
    assert_eq!(view.attach(ptr::null_mut(), Some(OWN)), abi::INVALID_ARGUMENT);
    assert_eq!(
        view.attach(pointer(desktop.window), Some(SYSTEMS[1])),
        abi::INVALID_ARGUMENT
    );
    assert_eq!(view.attach(pointer(desktop.window), None), abi::INVALID_ARGUMENT);
    assert_eq!(view.attach(pointer(NOWHERE), Some(OWN)), abi::FALSE);
    assert_eq!(desktop.children(desktop.window), []);
    for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(view.scale(scale), abi::FALSE);
    }
    for edges in [
        [0, 0, 0, 10],
        [0, 0, 10, 0],
        [10, 0, 0, 10],
        [0, 10, 10, 0],
        [i32::MIN, 0, i32::MAX, 10],
    ] {
        assert_eq!(view.resize(edges), abi::INVALID_ARGUMENT);
    }
    assert_eq!(view.size(), [1_200, 760]);
    // Pointers to nothing, and to no view.
    let (table, nobody) = (view.0.table, ptr::null_mut());
    for raw in [view.0.raw, nobody] {
        for of_size in [table.get_size, table.on_size, table.check_size_constraint] {
            // SAFETY: the plugin's function, with its own pointer or none, and no room.
            let result = unsafe { of_size.unwrap()(raw, ptr::null_mut()) };
            assert_eq!(result, abi::INVALID_ARGUMENT);
        }
        // SAFETY: as above. It has no use for the wheel or a key.
        assert_eq!(unsafe { table.on_wheel.unwrap()(raw, 1.0) }, abi::FALSE);
        for on_key in [table.on_key_down, table.on_key_up] {
            // SAFETY: as above.
            assert_eq!(unsafe { on_key.unwrap()(raw, abi::Char16(65), 0, 0) }, abi::FALSE);
        }
        // SAFETY: as above.
        assert_eq!(unsafe { table.on_focus.unwrap()(raw, 1) }, abi::OK);
    }
    // SAFETY: no view at all.
    assert_eq!(unsafe { table.removed.unwrap()(nobody) }, abi::INVALID_ARGUMENT);
    // SAFETY: as above.
    let result = unsafe { table.set_frame.unwrap()(nobody, ptr::null_mut()) };
    assert_eq!(result, abi::INVALID_ARGUMENT);
    // It has two interfaces and the first of all, and none of the plugin's others.
    for (id, there) in [
        (abi::FUNKNOWN, true),
        (abi::IPLUG_VIEW, true),
        (abi::IPLUG_VIEW_CONTENT_SCALE_SUPPORT, true),
        (abi::ICOMPONENT, false),
        (Tuid::default(), false),
    ] {
        // SAFETY: an interface of the plugin's.
        let other = unsafe { query(view.0.raw, &id) };
        assert_eq!(other.is_some(), there);
        if let Some(other) = other {
            // SAFETY: as above, which the host has held once more.
            assert_eq!(unsafe { release(other) }, 1);
        }
    }
    view.end();
}

#[test]
fn a_view_keeps_its_plugin_and_gives_back_all_that_it_took() {
    let _alone = ALONE.lock();
    let Some(desktop) = Desktop::new([1_200, 760]) else {
        return;
    };
    let life = || {
        let host = Host::new();
        let view = View::of(&host, Some(abi::EDITOR)).unwrap();
        assert!(host.activate(48_000.0));
        assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
        drawn(&desktop, [1_200, 760], 52);
        host.attend(&host.block(&[], &[Event::on(0, 1, [0, 57], 1.0)], 4_800));
        host.attend(&host.block(&[], &[], 4_800));
        let holders = || {
            // SAFETY: an interface of the plugin's, which the host holds.
            assert!(unsafe { query(host.component.raw, &abi::FUNKNOWN) }.is_some());
            // SAFETY: as above, which has been held once more.
            unsafe { release(host.component.raw) }
        };
        // The view is one more who holds the instance, whatever its window has held.
        assert_eq!((view.remove(), holders()), (abi::OK, 5));
        assert_eq!(view.attach(pointer(desktop.window), Some(OWN)), abi::OK);
        host.attend(&host.block(&[], &[], 4_800));
        host.deactivate();
        view.end();
        assert_eq!(holders(), 4);
    };
    // What the process makes once, the first life makes.
    life();
    let before = held();
    for _ in 0..3 {
        life();
        assert_eq!(held(), before);
    }
}

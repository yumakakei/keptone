// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The editor in a host that is itself its plugins' compositor of Wayland's \[VST3-WAYLAND\] (docs/DESIGN.md §8.1): the
//! host of these tests serves nobody for as long as it calls the plugin, as one does that has a single thread for both.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/compositor/mod.rs"]
mod compositor;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod desktop;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/hosted/mod.rs"]
mod hosted;
mod simulator;

use core::cell::{Cell, RefCell};
use core::ffi::{c_char, c_void};
use core::mem::offset_of;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::thread::{self, ThreadId};

use compositor::{Compositor, HOST, Say, Shown};
use hosted::Connection;
use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;
use keptone_vst3::abi::{
    self, Char16, FUnknown, FUnknownVtbl, IHostApplication, IHostApplicationVtbl, IPlugFrame, IPlugFrameVtbl,
    IPlugView, IWaylandFrame, IWaylandFrameVtbl, IWaylandHost, IWaylandHostVtbl, Interface, Tresult, Tuid, ViewRect,
    WAYLAND_SURFACE_ID, X11_EMBED_WINDOW_ID,
};
use simulator::{Host, View, curve};

/// One test at a time, as one thread draws every editor of the process.
static ALONE: Mutex<()> = Mutex::new(());

/// The ground of the header, and what lies below it, by the built-in theme.
const PANEL: u32 = 0xff1f_1a15;
const CANVAS: u32 = 0xff17_130f;

/// What a host may do otherwise than it should, or in another way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Lack {
    #[default]
    Nothing,
    /// It is no compositor.
    Compositor,
    /// It opens no connection.
    Connection,
    /// Its frame says no surface.
    Surface,
    /// Its frame knows nothing of surfaces.
    Frame,
}

/// All that the host is to its plugins, and what a view lies in: an object of several interfaces.
#[repr(C)]
struct Wayland {
    application: IHostApplication,
    host: IWaylandHost,
    frame: IPlugFrame,
    surfaces: IWaylandFrame,
    holders: AtomicU32,
    lacks: Cell<Lack>,
    /// What the compositors of its connections have.
    has: Cell<&'static [(&'static str, u32)]>,
    /// The connection that it opens next, where it has one before it is asked.
    ready: RefCell<Option<Connection>>,
    open: RefCell<Vec<Connection>>,
    closed: RefCell<Vec<Compositor>>,
    /// How many it has opened.
    count: Cell<usize>,
    /// The one from which its functions are called.
    thread: ThreadId,
}

const APPLICATION: usize = offset_of!(Wayland, application);
const COMPOSITOR: usize = offset_of!(Wayland, host);
const FRAME: usize = offset_of!(Wayland, frame);
const SURFACES: usize = offset_of!(Wayland, surfaces);

const fn unknown<const FACE: usize>() -> FUnknownVtbl {
    FUnknownVtbl {
        query_interface: Some(query_interface::<FACE>),
        add_ref: Some(add_ref::<FACE>),
        release: Some(let_go::<FACE>),
    }
}

static APPLICATION_TABLE: IHostApplicationVtbl = IHostApplicationVtbl {
    unknown: unknown::<APPLICATION>(),
    get_name: Some(get_name),
    create_instance: Some(create_instance),
};

static COMPOSITOR_TABLE: IWaylandHostVtbl = IWaylandHostVtbl {
    unknown: unknown::<COMPOSITOR>(),
    open_wayland_connection: Some(open_wayland_connection),
    close_wayland_connection: Some(close_wayland_connection),
};

static FRAME_TABLE: IPlugFrameVtbl = IPlugFrameVtbl {
    unknown: unknown::<FRAME>(),
    resize_view: Some(resize_view),
};

static SURFACES_TABLE: IWaylandFrameVtbl = IWaylandFrameVtbl {
    unknown: unknown::<SURFACES>(),
    get_wayland_surface: Some(get_wayland_surface),
    get_parent_surface: Some(get_parent_surface),
    get_parent_toplevel: Some(get_parent_toplevel),
};

/// The host of a pointer to its interface at a place, on the thread on which it is called.
///
/// # Safety
///
/// The pointer is that of a host's interface at that place.
unsafe fn of<'a, const FACE: usize>(face: *mut c_void) -> &'a Wayland {
    // SAFETY: the caller's.
    let host = unsafe { face.byte_sub(FACE) };
    // SAFETY: as above.
    let host = unsafe { &*host.cast::<Wayland>() };
    assert_eq!(
        thread::current().id(),
        host.thread,
        "the host is called on its main thread"
    );
    host
}

unsafe extern "system" fn query_interface<const FACE: usize>(
    face: *mut c_void,
    id: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    // SAFETY: the plugin gives back what it was given.
    let host = unsafe { of::<FACE>(face) };
    // SAFETY: an identifier of the plugin's.
    let id = unsafe { id.cast::<Tuid>().read() };
    // What it has for a view is another object than what it is, and its compositor is made alone.
    let is_frame = [FRAME, SURFACES].contains(&FACE);
    let place = match id {
        abi::FUNKNOWN => Some(FACE),
        abi::IHOST_APPLICATION if FACE == APPLICATION => Some(APPLICATION),
        abi::IPLUG_FRAME if is_frame => Some(FRAME),
        abi::IWAYLAND_FRAME if is_frame && host.lacks.get() != Lack::Frame => Some(SURFACES),
        _ => None,
    };
    // As where it makes one.
    let found = place.map_or(ptr::dangling_mut(), |place| host.held(place));
    // SAFETY: the plugin's room for a pointer.
    unsafe { object.write(found) };
    if place.is_some() { abi::OK } else { abi::NO_INTERFACE }
}

unsafe extern "system" fn add_ref<const FACE: usize>(face: *mut c_void) -> u32 {
    // SAFETY: the plugin gives back what it was given.
    unsafe { of::<FACE>(face) }.holders.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn let_go<const FACE: usize>(face: *mut c_void) -> u32 {
    // SAFETY: as above.
    let before = unsafe { of::<FACE>(face) }.holders.fetch_sub(1, Ordering::Relaxed);
    assert!(before > 1, "the host holds it as well");
    before - 1
}

unsafe extern "system" fn get_name(_: *mut c_void, _: *mut Char16) -> Tresult {
    abi::NOT_IMPLEMENTED
}

unsafe extern "system" fn create_instance(
    face: *mut c_void,
    class: *mut c_char,
    id: *mut c_char,
    object: *mut *mut c_void,
) -> Tresult {
    // SAFETY: as above.
    let host = unsafe { of::<APPLICATION>(face) };
    // SAFETY: identifiers of the plugin's.
    let ids = [class, id].map(|id| unsafe { id.cast::<Tuid>().read() });
    let has = ids == [abi::IWAYLAND_HOST; 2] && host.lacks.get() != Lack::Compositor;
    // Where it has none it leaves something that is no object.
    let made = if has {
        host.held(COMPOSITOR)
    } else {
        ptr::dangling_mut()
    };
    // SAFETY: the plugin's room for a pointer.
    unsafe { object.write(made) };
    if has { abi::OK } else { abi::NO_INTERFACE }
}

unsafe extern "system" fn open_wayland_connection(face: *mut c_void) -> *mut c_void {
    // SAFETY: as above.
    let host = unsafe { of::<COMPOSITOR>(face) };
    if host.lacks.get() == Lack::Connection {
        return ptr::null_mut();
    }
    let ready = host.ready.take();
    let connection = ready.unwrap_or_else(|| Connection::new(host.has.get()));
    // It serves nobody before the plugin has come back to the host.
    connection.compositor.rest();
    let display = connection.display();
    host.open.borrow_mut().push(connection);
    host.count.update(|count| count + 1);
    display
}

unsafe extern "system" fn close_wayland_connection(face: *mut c_void, display: *mut c_void) -> Tresult {
    // SAFETY: as above.
    let host = unsafe { of::<COMPOSITOR>(face) };
    let mut open = host.open.borrow_mut();
    let place = open.iter().position(|own| own.display() == display);
    let connection = open.remove(place.expect("a connection that is open"));
    host.closed.borrow_mut().push(connection.close());
    abi::OK
}

unsafe extern "system" fn resize_view(face: *mut c_void, _: *mut IPlugView, _: *mut ViewRect) -> Tresult {
    // SAFETY: as above.
    unsafe { of::<FRAME>(face) };
    panic!("its sizes are the host's own");
}

unsafe extern "system" fn get_wayland_surface(face: *mut c_void, display: *mut c_void) -> *mut c_void {
    // SAFETY: as above.
    let host = unsafe { of::<SURFACES>(face) };
    if host.lacks.get() == Lack::Surface {
        return ptr::null_mut();
    }
    let mut open = host.open.borrow_mut();
    let own = open.iter_mut().find(|own| own.display() == display);
    own.expect("a connection that is open").surface()
}

unsafe extern "system" fn get_parent_surface(_: *mut c_void, _: *mut ViewRect, _: *mut c_void) -> *mut c_void {
    ptr::null_mut()
}

unsafe extern "system" fn get_parent_toplevel(_: *mut c_void, _: *mut c_void) -> *mut c_void {
    ptr::null_mut()
}

const fn interface<T>(table: &'static T) -> Interface<T> {
    Interface {
        vtbl: ptr::from_ref(table).cast_mut(),
    }
}

impl Wayland {
    fn new() -> Self {
        Self {
            application: interface(&APPLICATION_TABLE),
            host: interface(&COMPOSITOR_TABLE),
            frame: interface(&FRAME_TABLE),
            surfaces: interface(&SURFACES_TABLE),
            holders: AtomicU32::new(1),
            lacks: Cell::default(),
            has: Cell::new(HOST),
            ready: RefCell::default(),
            open: RefCell::default(),
            closed: RefCell::default(),
            count: Cell::new(0),
            thread: thread::current().id(),
        }
    }

    /// Its interface at a place.
    const fn face(&self, place: usize) -> *mut c_void {
        // SAFETY: a place within it.
        unsafe { ptr::from_ref(self).cast_mut().cast::<c_void>().byte_add(place) }
    }

    /// The same for one holder more.
    fn held(&self, place: usize) -> *mut c_void {
        self.holders.fetch_add(1, Ordering::Relaxed);
        self.face(place)
    }

    /// An instance of the plugin's, which it tells what it is.
    fn instance(&self) -> Host {
        let application: *mut FUnknown = self.face(APPLICATION).cast();
        // SAFETY: it outlives every instance of these tests.
        self.call(|| unsafe { Host::within(true, application) })
    }

    /// A view of an instance's, which has this one's frame.
    fn view(&self, host: &Host) -> View {
        self.call(|| {
            let view = View::of(host, Some(abi::EDITOR)).unwrap();
            view.put_in(self.face(FRAME).cast());
            view
        })
    }

    /// Calls the plugin, and serves nobody meanwhile. Whatever has been closed by then has been left empty.
    fn call<T>(&self, what: impl FnOnce() -> T) -> T {
        self.open.borrow().iter().for_each(|own| own.compositor.rest());
        let result = what();
        self.open.borrow().iter().for_each(|own| own.compositor.go());
        for compositor in self.closed.take() {
            compositor.go();
            compositor.wait_for("the connection's end", |seen| seen.ended);
        }
        result
    }

    /// Looks at the compositor of the one connection that is open.
    fn only<T>(&self, look: impl FnOnce(&Compositor) -> T) -> T {
        let open = self.open.borrow();
        let [own] = open.as_slice() else {
            panic!("{} connections are open", open.len());
        };
        look(&own.compositor)
    }

    /// Waits until the editor is drawn at a size: its header from side to side, which is so many pixels high, and what
    /// lies below that.
    fn drawn(&self, size: [u32; 2], header: usize) {
        let wide = usize::try_from(size[0]).unwrap();
        let is_so = |shown: &Shown| {
            let row = |y: usize| &shown.pixels[y * wide..][..wide];
            shown.size == size
                && (1..4).all(|y| [row(y)[2], row(y)[wide - 3]] == [PANEL; 2])
                && (1..header).all(|y| row(y)[2] == PANEL)
                && (header + 4..header + 40).all(|y| row(y)[2] == CANVAS)
        };
        self.only(|compositor| compositor.wait_for("the editor", |seen| is_so(&seen.shown)));
    }

    /// Whether nobody holds it any more, and nothing of its is open.
    fn is_alone(&self) -> bool {
        self.holders.load(Ordering::Relaxed) == 1 && self.open.borrow().is_empty()
    }
}

#[test]
fn a_view_is_a_part_of_the_surface_that_the_frame_says() {
    let _alone = ALONE.lock();
    let wayland = Wayland::new();
    let host = wayland.instance();
    let view = wayland.view(&host);
    assert_eq!(view.supports(Some(WAYLAND_SURFACE_ID)), abi::OK);
    // Its sizes are the units of the host's compositor, which knows of scales itself.
    assert_eq!((view.size(), view.scale(2.0)), ([1_200, 760], abi::FALSE));
    // What comes beside the frame's surface may be one of another connection, and is not looked at.
    let attach = || wayland.call(|| view.attach(ptr::dangling_mut(), Some(WAYLAND_SURFACE_ID)));
    assert_eq!((attach(), attach()), (abi::OK, abi::FALSE));
    wayland.drawn([1_200, 760], 52);
    wayland.only(|compositor| compositor.look(|seen| assert_eq!(seen.part_of, (Some(4), true))));
    let resize = |size: [i32; 2]| wayland.call(|| view.resize([0, 0, size[0], size[1]]));
    assert_eq!(resize([1_100, 700]), abi::OK);
    wayland.drawn([1_100, 700], 52);
    wayland.only(|compositor| compositor.say(Say::Scale(180)));
    wayland.drawn([1_650, 1_050], 78);
    assert_eq!(resize([1_000, 640]), abi::OK);
    wayland.drawn([1_500, 960], 78);
    assert_eq!((view.size(), view.scale(2.0)), ([1_000, 640], abi::FALSE));
    // It shows what the plugin does.
    let picture = || wayland.only(|compositor| compositor.look(|seen| seen.shown.pixels.clone()));
    let (algorithm, before) = (PartParameter::of_name("voice.algorithm").unwrap(), picture());
    assert!(wayland.call(|| host.activate(48_000.0)));
    let algorithm = curve(Parameter::Part(0, algorithm).id().bits(), &[(0, 1.0)]);
    wayland.call(|| host.attend(&host.block(&[algorithm], &[], 64)));
    wayland.only(|compositor| compositor.wait_for("another algorithm", |seen| seen.shown.pixels != before));
    wayland.call(|| host.deactivate());
    // Out of it, by which its connection closes, and into it again by another.
    assert_eq!(wayland.call(|| view.remove()), abi::OK);
    assert!(wayland.open.borrow().is_empty());
    assert_eq!(attach(), abi::OK);
    wayland.drawn([1_000, 640], 52);
    wayland.call(|| view.end());
    assert!(wayland.open.borrow().is_empty());
    drop(host);
    assert_eq!((wayland.is_alone(), wayland.count.get()), (true, 2));
}

#[test]
fn a_view_is_a_part_of_the_surface_that_it_is_given() {
    let _alone = ALONE.lock();
    let wayland = Wayland::new();
    let host = wayland.instance();
    let view = wayland.view(&host);
    for lack in [Lack::Frame, Lack::Surface] {
        wayland.lacks.set(lack);
        let mut connection = Connection::new(HOST);
        let surface = connection.surface();
        *wayland.ready.borrow_mut() = Some(connection);
        let attached = wayland.call(|| view.attach(surface, Some(WAYLAND_SURFACE_ID)));
        assert_eq!(attached, abi::OK);
        wayland.drawn([1_200, 760], 52);
        assert_eq!(wayland.call(|| view.remove()), abi::OK);
    }
    // Without a frame as well.
    view.put_in(ptr::null_mut());
    let mut connection = Connection::new(HOST);
    let surface = connection.surface();
    *wayland.ready.borrow_mut() = Some(connection);
    let attached = wayland.call(|| view.attach(surface, Some(WAYLAND_SURFACE_ID)));
    assert_eq!(attached, abi::OK);
    wayland.drawn([1_200, 760], 52);
    wayland.call(|| view.end());
    drop(host);
    assert_eq!((wayland.is_alone(), wayland.count.get()), (true, 3));
}

#[test]
fn a_connection_closes_where_nothing_opens_by_it() {
    let _alone = ALONE.lock();
    let wayland = Wayland::new();
    let host = wayland.instance();
    let view = wayland.view(&host);
    let attach = || wayland.call(|| view.attach(ptr::null_mut(), Some(WAYLAND_SURFACE_ID)));
    // How many connections there have been after each: nothing is a part of no surface.
    for (lack, count) in [(Lack::Connection, 0), (Lack::Surface, 1), (Lack::Frame, 2)] {
        wayland.lacks.set(lack);
        assert_eq!((attach(), wayland.count.get()), (abi::FALSE, count));
        assert!(wayland.open.borrow().is_empty());
    }
    wayland.lacks.set(Lack::Nothing);
    // The compositor says too late that it has no parts, and the window goes with nothing shown.
    wayland.has.set(&HOST[..3]);
    assert_eq!(attach(), abi::OK);
    wayland.only(|compositor| compositor.look(|seen| assert_eq!(seen.shown.count, 0)));
    assert_eq!(wayland.call(|| view.remove()), abi::OK);
    // One that goes takes its connection's window with it, and the view goes on.
    wayland.has.set(HOST);
    assert_eq!(attach(), abi::OK);
    wayland.drawn([1_200, 760], 52);
    let connection = wayland.open.borrow_mut().pop().unwrap();
    connection.compositor.say(Say::End);
    wayland.open.borrow_mut().push(connection);
    assert_eq!(wayland.call(|| view.resize([0, 0, 900, 600])), abi::OK);
    wayland.call(|| view.end());
    drop(host);
    assert_eq!((wayland.is_alone(), wayland.count.get()), (true, 4));
}

#[test]
fn a_host_that_is_no_compositor_has_no_such_view() {
    let _alone = ALONE.lock();
    let wayland = Wayland::new();
    let host = wayland.instance();
    let view = wayland.view(&host);
    // It is asked anew each time, as it may have been told by a user.
    wayland.lacks.set(Lack::Compositor);
    assert_eq!(view.supports(Some(WAYLAND_SURFACE_ID)), abi::FALSE);
    let attached = view.attach(ptr::null_mut(), Some(WAYLAND_SURFACE_ID));
    assert_eq!((attached, wayland.count.get()), (abi::INVALID_ARGUMENT, 0));
    wayland.lacks.set(Lack::Nothing);
    assert_eq!(view.supports(Some(WAYLAND_SURFACE_ID)), abi::OK);
    view.end();
    // It is let go of as the instance ends, which it holds itself for longer.
    // SAFETY: the plugin's function, with its own pointer.
    let ended = unsafe { host.component.table.terminate.unwrap()(host.component.raw) };
    assert_eq!((ended, wayland.is_alone()), (abi::OK, true));
    drop(host);
    // One that says nothing of itself has none either.
    let host = Host::new();
    if let Some(view) = View::of(&host, Some(abi::EDITOR)) {
        assert_eq!(view.supports(Some(WAYLAND_SURFACE_ID)), abi::FALSE);
        view.end();
    }
}

#[test]
fn a_view_lies_in_the_windows_that_the_host_then_has() {
    let _alone = ALONE.lock();
    let Some(desktop) = desktop::Host::new([1_300, 800]) else {
        return;
    };
    let wayland = Wayland::new();
    let host = wayland.instance();
    let view = wayland.view(&host);
    assert_eq!(view.resize([0, 0, 1_250, 780]), abi::OK);
    let window = desktop::pointer(desktop.window);
    for _ in 0..2 {
        assert_eq!(view.attach(window, Some(X11_EMBED_WINDOW_ID)), abi::OK);
        assert_eq!((desktop.children(desktop.window).len(), view.size()), (1, [1_250, 780]));
        assert_eq!(view.remove(), abi::OK);
        assert_eq!(desktop.children(desktop.window), []);
        let attached = wayland.call(|| view.attach(ptr::null_mut(), Some(WAYLAND_SURFACE_ID)));
        assert_eq!(attached, abi::OK);
        wayland.drawn([1_250, 780], 52);
        assert_eq!(wayland.call(|| view.remove()), abi::OK);
    }
    view.end();
    drop(host);
    assert!(wayland.is_alone());
}

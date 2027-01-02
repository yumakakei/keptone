// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The editor, on the main thread (docs/DESIGN.md §7.2, §8.1): a view, which is an object of its own
//! and holds the plugin's instance, within a window of the host's on Windows, on macOS and on X11, and
//! on Wayland within one of a host that is a compositor to its plugins.

use core::ffi::{CStr, c_char, c_void};
use core::mem::offset_of;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use keptone_host::view::View;
use keptone_platform::{Other, System};
use keptone_rt::open;
use keptone_ui::held::Held;

use crate::abi::{
    self, Char16, IPlugFrame, IPlugFrameVtbl, IPlugView, IPlugViewContentScaleSupportVtbl, IPlugViewVtbl, Tresult,
    Tuid, ViewRect,
};
use crate::calls::Calls;
use crate::host;
use crate::instance::{CONTROLLER, Instance};
use crate::object::{self, Face, Object, Own, unknown};
use crate::wayland::Connection;

/// Whose windows it may lie in, by the format's names.
const SYSTEMS: [(&CStr, System); 4] = [
    (abi::HWND, System::Win32),
    (abi::NS_VIEW, System::AppKit),
    (abi::WAYLAND_SURFACE_ID, System::WaylandHost),
    (abi::X11_EMBED_WINDOW_ID, System::X11),
];

/// Whether a view of an instance's may lie in a system's windows: in those of a host that is a compositor
/// where it says that it is one.
fn has(instance: &Instance, system: System) -> bool {
    system.has(false) && (system != System::WaylandHost || instance.host.wayland().is_some())
}

/// A view of an instance.
#[repr(C)]
#[derive(Debug)]
struct Editor {
    view: Face<IPlugViewVtbl>,
    scaling: Face<IPlugViewContentScaleSupportVtbl>,
    holders: AtomicU32,
    instance: Own<Instance>,
    place: Arc<Place>,
    /// The connection to a host that is a compositor, for as long as the view lies in its window.
    connection: Mutex<Option<Connection>>,
    /// The calls of the host's run loop while the view is open.
    calls: Mutex<Option<Calls>>,
}

/// The editor of a view and where it lies, for whatever calls the main thread for it.
#[derive(Debug)]
pub(crate) struct Place {
    held: Mutex<Held>,
    /// What the host puts the view in.
    frame: Mutex<Option<host::Held<IPlugFrameVtbl>>>,
    /// The view as the host knows it, null once it has gone.
    view: AtomicPtr<c_void>,
}

impl Place {
    /// Has the host give the view another size, where everything in it has another one by now, and show its own menu of a
    /// value where the user has asked for that: on the main thread.
    pub(crate) fn look(&self, host: &host::Host) {
        let size = open(&self.held).and_then(|mut held| held.asks());
        if let Some(size) = size {
            self.ask_for(size);
        }
        let menu = open(&self.held).and_then(|held| held.menu());
        let view = self.view.load(Ordering::Acquire);
        if let Some((parameter, at)) = menu.filter(|_| !view.is_null()) {
            host.show_menu(view.cast(), parameter.id().bits(), at);
        }
    }

    /// Asks the host for another size of the view, where there is anybody to ask, who then gives it that.
    fn ask_for(&self, size: [u32; 2]) {
        let frame = open(&self.frame).and_then(|frame| frame.clone());
        let view = self.view.load(Ordering::Acquire);
        if let Some(frame) = frame.filter(|_| !view.is_null())
            && let Some(resize) = frame.table().and_then(|table| table.resize_view)
        {
            let mut size = rect(size);
            // SAFETY: the host's object lives, whose holder this is, and so does the view, which goes on this thread.
            unsafe { resize(frame.raw(), view.cast(), &raw mut size) };
        }
    }
}

const VIEW: usize = offset_of!(Editor, view);
const SCALING: usize = offset_of!(Editor, scaling);

// SAFETY: these are the places of its interfaces, and `create` makes it in a box.
unsafe impl Object for Editor {
    const FACES: &'static [(Tuid, usize)] = &[
        (abi::FUNKNOWN, VIEW),
        (abi::IPLUG_VIEW, VIEW),
        (abi::IPLUG_VIEW_CONTENT_SCALE_SUPPORT, SCALING),
    ];

    fn holders(&self) -> &AtomicU32 {
        &self.holders
    }
}

static TABLE: IPlugViewVtbl = IPlugViewVtbl {
    unknown: unknown::<Editor, VIEW>(),
    is_platform_type_supported: Some(is_platform_type_supported),
    attached: Some(attached),
    removed: Some(removed),
    on_wheel: Some(on_wheel),
    on_key_down: Some(on_key),
    on_key_up: Some(on_key),
    get_size: Some(get_size),
    on_size: Some(on_size),
    on_focus: Some(on_focus),
    set_frame: Some(set_frame),
    can_resize: Some(can_resize),
    check_size_constraint: Some(check_size_constraint),
};

static SCALING_TABLE: IPlugViewContentScaleSupportVtbl = IPlugViewContentScaleSupportVtbl {
    unknown: unknown::<Editor, SCALING>(),
    set_content_scale_factor: Some(set_content_scale_factor),
};

/// A view of the instance of a controller, whose holder the caller is.
///
/// # Safety
///
/// The pointer is null, or that of an instance's controller.
pub(crate) unsafe fn create(controller: *mut c_void) -> *mut IPlugView {
    // SAFETY: the caller's.
    let Some(instance) = (unsafe { Own::<Instance>::of::<CONTROLLER>(controller) }) else {
        return core::ptr::null_mut();
    };
    let mut here = SYSTEMS.into_iter().filter(|(_, system)| has(&instance, *system));
    let Some(held) = here.find_map(|(_, system)| Held::new(system, false, instance.plugin.last())) else {
        return core::ptr::null_mut();
    };
    let view = Box::new(Editor {
        view: Face::new(&TABLE),
        scaling: Face::new(&SCALING_TABLE),
        holders: AtomicU32::new(1),
        instance,
        place: Arc::new(Place {
            held: Mutex::new(held),
            frame: Mutex::new(None),
            view: AtomicPtr::default(),
        }),
        connection: Mutex::new(None),
        calls: Mutex::new(None),
    });
    let place = Arc::clone(&view.place);
    // The view is the first of its interfaces.
    let view = Box::into_raw(view).cast();
    place.view.store(view, Ordering::Release);
    view.cast()
}

impl Editor {
    /// Closes its window, and has the plugin let go of what it had for the editor.
    fn close(&self) {
        if let Some(mut held) = open(&self.place.held) {
            held.close();
        }
        self.listen();
        // The window has gone, and nothing is held as the host closes its connection.
        let _connection = open(&self.connection).and_then(|mut connection| connection.take());
        self.instance.waits.store(true, Ordering::Release);
        self.instance.attend();
    }

    /// Has the run loop of what it lies in, and no other, call the plugin for as long as it is open.
    fn listen(&self) {
        let is_open = open(&self.place.held).is_some_and(|held| held.is_open());
        let frame = open(&self.place.frame).and_then(|frame| frame.clone());
        let frame = frame.filter(|_| is_open);
        let calls = frame.and_then(|frame| Calls::of(&frame, self.instance.clone(), Arc::downgrade(&self.place)));
        let before = open(&self.calls).map(|mut held| core::mem::replace(&mut *held, calls));
        // The host is asked to call no more once nothing here is in use any longer.
        drop(before);
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.close();
        self.place.view.store(core::ptr::null_mut(), Ordering::Release);
    }
}

/// The view of the pointer to one of its interfaces.
///
/// # Safety
///
/// As [`object::of`] has it.
unsafe fn of<'a, const FACE: usize>(face: *mut c_void) -> Option<&'a Editor> {
    // SAFETY: the caller's.
    unsafe { object::of::<Editor, FACE>(face) }
}

/// The system of a name, where it has windows in which a view of an instance's may lie.
///
/// # Safety
///
/// The pointer is null, or one to a string that ends.
unsafe fn system_of(instance: &Instance, name: *const c_char) -> Option<System> {
    if name.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    let name = unsafe { CStr::from_ptr(name) };
    let (_, system) = SYSTEMS.into_iter().find(|(own, _)| *own == name)?;
    has(instance, system).then_some(system)
}

/// So many pixels across and down as a rectangle.
fn rect([wide, high]: [u32; 2]) -> ViewRect {
    let [right, bottom] = [wide, high].map(|side| i32::try_from(side).unwrap_or(i32::MAX));
    ViewRect {
        left: 0,
        top: 0,
        right,
        bottom,
    }
}

/// The other way, 0 between edges that are the wrong way round.
fn sides(rect: ViewRect) -> [u32; 2] {
    let edges = [(rect.left, rect.right), (rect.top, rect.bottom)];
    edges.map(|(from, to)| {
        to.checked_sub(from)
            .and_then(|side| u32::try_from(side).ok())
            .unwrap_or(0)
    })
}

unsafe extern "system" fn is_platform_type_supported(face: *mut c_void, system: *const c_char) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(this) = (unsafe { of::<VIEW>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: a name of the host's.
    if unsafe { system_of(&this.instance, system) }.is_some() {
        abi::OK
    } else {
        abi::FALSE
    }
}

/// Opens it in a window of the host's.
unsafe extern "system" fn attached(face: *mut c_void, parent: *mut c_void, system: *const c_char) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(this) = (unsafe { of::<VIEW>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: a name of the host's.
    let Some(system) = (unsafe { system_of(&this.instance, system) }) else {
        return abi::INVALID_ARGUMENT;
    };
    {
        let Some(mut held) = open(&this.place.held).filter(|held| !held.is_open()) else {
            return abi::FALSE;
        };
        // It has the windows in which it is then to lie, whichever it has been made for.
        if held.system() != system {
            let size = held.size();
            let Some(own) = Held::new(system, false, this.instance.plugin.last()) else {
                return abi::FALSE;
            };
            *held = own;
            held.resize(size);
        }
    }
    // SAFETY: a window of the host's, which is there until the view is taken out of it.
    let other = unsafe { Other::new(parent) };
    let is_open = match (system, other) {
        (System::WaylandHost, _) => this.open_by_connection(parent),
        (_, None) => return abi::INVALID_ARGUMENT,
        (_, Some(other)) => this.open_within(other),
    };
    this.listen();
    if is_open { abi::OK } else { abi::FALSE }
}

impl Editor {
    /// Opens it within a window of the host's.
    fn open_within(&self, other: Other) -> bool {
        let size = open(&self.place.held).and_then(|mut held| held.lies_in(other));
        if let Some(size) = size {
            // The display there has another scale than the host has heard the size for.
            self.place.ask_for(size);
        }
        let (instance, place) = (self.instance.clone(), Arc::downgrade(&self.place));
        // The format has no word for a window that closes by itself.
        let attend = move || {
            instance.attend_editor();
            // The host may have closed the editor in what it has just been told.
            if let Some(place) = place.upgrade() {
                place.look(&instance.host);
            }
        };
        self.seen()
            .zip(open(&self.place.held))
            .is_some_and(|(seen, mut held)| held.open_attended(Some(other), seen, attend))
    }

    /// What the editor sees, by which the main thread hears of what a user does there as the host's run
    /// loop calls it, where a window has no thread of its own.
    fn seen(&self) -> Option<View> {
        let mut view = self.instance.plugin.view()?;
        view.call_by(self.instance.asks());
        Some(view)
    }

    /// Opens it within a surface of the host's, which is the compositor, by a connection that the host opens.
    fn open_by_connection(&self, parent: *mut c_void) -> bool {
        let frame = open(&self.place.frame).and_then(|frame| frame.clone());
        let size = open(&self.place.held).map(|held| held.size());
        let opened = (self.instance.host.wayland().zip(size))
            .and_then(|(host, size)| Connection::open(host, frame.as_ref(), parent, size));
        let (Some((connection, window)), Some(seen)) = (opened, self.seen()) else {
            return false;
        };
        // A connection by which no window has opened is closed at the end of this.
        let is_open = open(&self.place.held).is_some_and(|mut held| held.open_by(window, seen, || ()));
        if let Some(mut own) = open(&self.connection).filter(|_| is_open) {
            *own = Some(connection);
        }
        is_open
    }
}

unsafe extern "system" fn removed(face: *mut c_void) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(this) = (unsafe { of::<VIEW>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    this.close();
    abi::OK
}

/// The window hears the pointer itself.
unsafe extern "system" fn on_wheel(_: *mut c_void, _: f32) -> Tresult {
    abi::FALSE
}

/// There is nothing for a key to do so far.
unsafe extern "system" fn on_key(_: *mut c_void, _: Char16, _: i16, _: i16) -> Tresult {
    abi::FALSE
}

unsafe extern "system" fn on_focus(_: *mut c_void, _: u8) -> Tresult {
    abi::OK
}

unsafe extern "system" fn get_size(face: *mut c_void, size: *mut ViewRect) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let held = unsafe { of::<VIEW>(face) }.and_then(|this| open(&this.place.held));
    let Some(held) = held.filter(|_| !size.is_null()) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: the host's room for it.
    unsafe { size.write(rect(held.size())) };
    abi::OK
}

unsafe extern "system" fn on_size(face: *mut c_void, size: *mut ViewRect) -> Tresult {
    // SAFETY: null, or the host's rectangle.
    let size = unsafe { size.as_ref() }.map(|size| sides(*size));
    // SAFETY: the host gives back what it was given.
    let held = unsafe { of::<VIEW>(face) }.and_then(|this| open(&this.place.held));
    let is_taken = held.zip(size).is_some_and(|(mut held, size)| held.resize(size));
    if is_taken { abi::OK } else { abi::INVALID_ARGUMENT }
}

unsafe extern "system" fn can_resize(_: *mut c_void) -> Tresult {
    abi::OK
}

/// The nearest rectangle that shows all of it, at the same corner.
unsafe extern "system" fn check_size_constraint(face: *mut c_void, size: *mut ViewRect) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let held = unsafe { of::<VIEW>(face) }.and_then(|this| open(&this.place.held));
    // SAFETY: null, or the host's rectangle, which nobody else has meanwhile.
    let Some((held, size)) = held.zip(unsafe { size.as_mut() }) else {
        return abi::INVALID_ARGUMENT;
    };
    let ViewRect { right, bottom, .. } = rect(held.adjusted(sides(*size)));
    size.right = size.left.saturating_add(right);
    size.bottom = size.top.saturating_add(bottom);
    abi::OK
}

unsafe extern "system" fn set_frame(face: *mut c_void, frame: *mut IPlugFrame) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(this) = (unsafe { of::<VIEW>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: null, or the host's own.
    let frame = unsafe { host::Held::of(frame) };
    let before = open(&this.place.frame).map(|mut held| core::mem::replace(&mut *held, frame));
    this.listen();
    // It is let go of once nothing here is in use any longer.
    drop(before);
    abi::OK
}

/// Gives it a scale. An open one asks the host for the size at which it shows as much as before.
unsafe extern "system" fn set_content_scale_factor(face: *mut c_void, factor: f32) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(this) = (unsafe { of::<SCALING>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    let rescaled = open(&this.place.held).and_then(|mut held| {
        let size = held.rescale(f64::from(factor))?;
        let is_open = held.is_open();
        Some((size, is_open || !held.resize(size)))
    });
    let Some((size, asks)) = rescaled else {
        return abi::FALSE;
    };
    if asks {
        this.place.ask_for(size);
    }
    abi::OK
}

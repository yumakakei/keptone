// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host that drives the plugin through VST3's binary interface (docs/DESIGN.md §9.2): from the
//! library's factory to the instance's interfaces, with the host's own objects that note what they are
//! called for, curves and events in lists of the interface's own, and buffers of 32 bits and of 64. The
//! audio thread is watched as `watch` has it.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each of the tests drives the plugin with some of it"
)]

use core::cell::{Cell, RefCell};
use core::ffi::{CStr, c_char, c_void};
use core::hint::black_box;
use core::mem::MaybeUninit;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use keptone_vst3::abi::{
    self, Char16, FUnknown, FUnknownVtbl, IAudioProcessorVtbl, IBStream, IBStreamVtbl, IComponentHandler,
    IComponentHandler2, IComponentHandler2Vtbl, IComponentHandler3, IComponentHandler3Vtbl, IComponentHandlerVtbl,
    IComponentVtbl, IContextMenu, IContextMenuVtbl, IEditControllerVtbl, IEventList, IEventListVtbl, IParamValueQueue,
    IParamValueQueueVtbl, IParameterChanges, IParameterChangesVtbl, IPlugFrame, IPlugView,
    IPlugViewContentScaleSupportVtbl, IPlugViewVtbl, IUnitHandler, IUnitHandlerVtbl, IUnitInfoVtbl, Interface, Tresult,
    Tuid, ViewRect,
};
use keptone_vst3::{CLASS, factory};

#[path = "../../../keptone-clap/tests/watch/mod.rs"]
mod watch;

pub use watch::*;

/// The functions of an interface of the host's that nobody holds: those of a block, which lie there
/// until it is rendered, and the streams'.
const UNHELD: FUnknownVtbl = FUnknownVtbl {
    query_interface: Some(no_other),
    add_ref: Some(uncounted),
    release: Some(uncounted),
};

unsafe extern "system" fn no_other(_: *mut c_void, _: *const c_char, object: *mut *mut c_void) -> Tresult {
    // SAFETY: the plugin's room for a pointer.
    unsafe { object.write(ptr::null_mut()) };
    abi::NO_INTERFACE
}

unsafe extern "system" fn uncounted(_: *mut c_void) -> u32 {
    1
}

/// The points of a parameter's curve in a block, each a sample and a normalized value.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub id: u32,
    pub points: Vec<(i32, f64)>,
}

/// One, of a parameter.
pub fn curve(id: u32, points: &[(i32, f64)]) -> Curve {
    Curve {
        id,
        points: points.to_vec(),
    }
}

/// A queue of a list of curves.
#[repr(C)]
struct Queue {
    interface: IParamValueQueue,
    curve: RefCell<Curve>,
    /// The most points that it takes.
    room: usize,
}

/// A list of curves.
#[repr(C)]
struct Curves {
    interface: IParameterChanges,
    /// Boxed, so that each stays where it is.
    #[expect(clippy::vec_box, reason = "the plugin has pointers to them")]
    queues: RefCell<Vec<Box<Queue>>>,
    /// The most that it takes, and the most points of each.
    room: usize,
}

static QUEUE: IParamValueQueueVtbl = IParamValueQueueVtbl {
    unknown: UNHELD,
    get_parameter_id: Some(queue_id),
    get_point_count: Some(queue_count),
    get_point: Some(queue_point),
    add_point: Some(queue_add),
};

static CURVES: IParameterChangesVtbl = IParameterChangesVtbl {
    unknown: UNHELD,
    get_parameter_count: Some(curves_count),
    get_parameter_data: Some(curves_queue),
    add_parameter_data: Some(curves_add),
};

/// The table of an object of the host's, as an interface has it.
const fn interface<T>(table: &'static T) -> Interface<T> {
    Interface {
        vtbl: ptr::from_ref(table).cast_mut(),
    }
}

impl Queue {
    const fn new(curve: Curve, room: usize) -> Self {
        Self {
            interface: interface(&QUEUE),
            curve: RefCell::new(curve),
            room,
        }
    }
}

impl Curves {
    fn new(curves: &[Curve], room: usize) -> Self {
        Self {
            interface: interface(&CURVES),
            queues: RefCell::new(
                curves
                    .iter()
                    .map(|curve| Box::new(Queue::new(curve.clone(), usize::MAX)))
                    .collect(),
            ),
            room,
        }
    }

    /// What is in it.
    fn taken(self) -> Vec<Curve> {
        let queues = self.queues.into_inner();
        queues.into_iter().map(|queue| queue.curve.into_inner()).collect()
    }
}

/// What an object of the host's is, by the pointer to its first field.
///
/// # Safety
///
/// The pointer is that of such an object, which lies there.
unsafe fn own<'a, T>(raw: *mut c_void) -> &'a T {
    // SAFETY: the caller's.
    unsafe { &*raw.cast::<T>() }
}

unsafe extern "system" fn queue_id(raw: *mut c_void) -> u32 {
    // SAFETY: the plugin gives back what it was given.
    unsafe { own::<Queue>(raw) }.curve.borrow().id
}

unsafe extern "system" fn queue_count(raw: *mut c_void) -> i32 {
    // SAFETY: as above.
    let count = unsafe { own::<Queue>(raw) }.curve.borrow().points.len();
    i32::try_from(count).expect("a short curve")
}

unsafe extern "system" fn queue_point(raw: *mut c_void, place: i32, sample: *mut i32, value: *mut f64) -> Tresult {
    // SAFETY: as above.
    let curve = unsafe { own::<Queue>(raw) }.curve.borrow();
    let point = usize::try_from(place).ok().and_then(|place| curve.points.get(place));
    let &(at, given) = point.expect("a place of the curve's");
    // SAFETY: the plugin's room.
    unsafe { sample.write(at) };
    // SAFETY: as above.
    unsafe { value.write(given) };
    abi::OK
}

unsafe extern "system" fn queue_add(raw: *mut c_void, sample: i32, value: f64, place: *mut i32) -> Tresult {
    hosted(|| {
        // SAFETY: as above.
        let queue = unsafe { own::<Queue>(raw) };
        let points = &mut queue.curve.borrow_mut().points;
        if points.len() >= queue.room {
            return abi::FALSE;
        }
        points.push((sample, value));
        // SAFETY: the plugin's room.
        unsafe { place.write(i32::try_from(points.len() - 1).expect("a short curve")) };
        abi::OK
    })
}

unsafe extern "system" fn curves_count(raw: *mut c_void) -> i32 {
    if is_clumsy() {
        drop(black_box(vec![0_u8; 100]));
    }
    // SAFETY: as above.
    let count = unsafe { own::<Curves>(raw) }.queues.borrow().len();
    i32::try_from(count).expect("a short list")
}

unsafe extern "system" fn curves_queue(raw: *mut c_void, place: i32) -> *mut IParamValueQueue {
    // SAFETY: as above.
    let queues = unsafe { own::<Curves>(raw) }.queues.borrow();
    let queue = usize::try_from(place).ok().and_then(|place| queues.get(place));
    ptr::from_ref(&**queue.expect("a place of the list's"))
        .cast_mut()
        .cast()
}

unsafe extern "system" fn curves_add(raw: *mut c_void, id: *const u32, place: *mut i32) -> *mut IParamValueQueue {
    hosted(|| {
        // SAFETY: as above.
        let curves = unsafe { own::<Curves>(raw) };
        // SAFETY: the plugin's identifier.
        let id = unsafe { id.read() };
        let mut queues = curves.queues.borrow_mut();
        let found = queues.iter().position(|queue| queue.curve.borrow().id == id);
        let at = found.or_else(|| {
            (queues.len() < curves.room).then(|| {
                queues.push(Box::new(Queue::new(Curve { id, points: Vec::new() }, curves.room)));
                queues.len() - 1
            })
        });
        let Some(at) = at else {
            return ptr::null_mut();
        };
        // SAFETY: the plugin's room.
        unsafe { place.write(i32::try_from(at).expect("a short list")) };
        ptr::from_ref(&*queues[at]).cast_mut().cast()
    })
}

/// An event as the interface has it, with the bytes at which it points.
#[derive(Debug, Clone)]
pub struct Event {
    pub raw: abi::Event,
    pub bytes: Vec<u8>,
}

impl Event {
    /// One of a kind, at a sample.
    pub fn new(sample: i32, kind: u16, data: abi::EventData) -> Self {
        Self {
            raw: abi::Event {
                bus_index: 0,
                sample_offset: sample,
                ppq_position: 0.0,
                flags: 0,
                kind,
                data,
            },
            bytes: Vec::new(),
        }
    }

    /// A note's start.
    pub fn on(sample: i32, note_id: i32, [channel, pitch]: [i16; 2], velocity: f32) -> Self {
        Self::tuned(sample, note_id, [channel, pitch], velocity, 0.0)
    }

    /// One so many hundredths of a semitone from its key's pitch.
    pub fn tuned(sample: i32, note_id: i32, [channel, pitch]: [i16; 2], velocity: f32, tuning: f32) -> Self {
        let note_on = abi::NoteOnEvent {
            channel,
            pitch,
            tuning,
            velocity,
            length: 0,
            note_id,
        };
        Self::new(sample, abi::NOTE_ON, abi::EventData { note_on })
    }

    /// A note's release.
    pub fn off(sample: i32, note_id: i32, [channel, pitch]: [i16; 2]) -> Self {
        let note_off = abi::NoteOffEvent {
            channel,
            pitch,
            velocity: 0.0,
            note_id,
            tuning: 0.0,
        };
        Self::new(sample, abi::NOTE_OFF, abi::EventData { note_off })
    }

    /// The pressure of a note's key.
    pub fn pressure(sample: i32, note_id: i32, [channel, pitch]: [i16; 2], pressure: f32) -> Self {
        let poly_pressure = abi::PolyPressureEvent {
            channel,
            pitch,
            pressure,
            note_id,
        };
        Self::new(sample, abi::POLY_PRESSURE, abi::EventData { poly_pressure })
    }

    /// An expression of a note.
    pub fn expression(sample: i32, type_id: u32, note_id: i32, value: f64) -> Self {
        let note_expression_value = abi::NoteExpressionValueEvent {
            type_id,
            note_id,
            value,
        };
        Self::new(
            sample,
            abi::NOTE_EXPRESSION_VALUE,
            abi::EventData { note_expression_value },
        )
    }

    /// A system-exclusive message.
    pub fn sysex(sample: i32, bytes: &[u8]) -> Self {
        let bytes = bytes.to_vec();
        let data = abi::DataEvent {
            size: u32::try_from(bytes.len()).expect("a short message"),
            kind: abi::MIDI_SYSEX,
            // The vector's bytes stay where they are as the vector moves.
            bytes: bytes.as_ptr(),
        };
        let mut event = Self::new(sample, abi::DATA, abi::EventData { data });
        event.bytes = bytes;
        event
    }

    /// Itself in another block, from so many samples of this one on.
    #[must_use]
    pub fn moved(&self, by: i32) -> Self {
        let mut moved = self.clone();
        moved.raw.sample_offset -= by;
        moved.pointed()
    }

    /// Itself with its pointer to its own bytes, where it has any.
    fn pointed(mut self) -> Self {
        if self.raw.kind == abi::DATA && !self.bytes.is_empty() {
            let data = abi::DataEvent {
                size: u32::try_from(self.bytes.len()).expect("a short message"),
                kind: abi::MIDI_SYSEX,
                bytes: self.bytes.as_ptr(),
            };
            self.raw.data = abi::EventData { data };
        }
        self
    }
}

/// A list of events.
#[repr(C)]
struct Events {
    interface: IEventList,
    listed: RefCell<Vec<Event>>,
    /// The most that it takes.
    room: usize,
}

static EVENTS: IEventListVtbl = IEventListVtbl {
    unknown: UNHELD,
    get_event_count: Some(events_count),
    get_event: Some(events_get),
    add_event: Some(events_add),
};

impl Events {
    const fn new(events: Vec<Event>, room: usize) -> Self {
        Self {
            interface: interface(&EVENTS),
            listed: RefCell::new(events),
            room,
        }
    }
}

unsafe extern "system" fn events_count(raw: *mut c_void) -> i32 {
    // SAFETY: the plugin gives back what it was given.
    let count = unsafe { own::<Events>(raw) }.listed.borrow().len();
    i32::try_from(count).expect("a short list")
}

unsafe extern "system" fn events_get(raw: *mut c_void, place: i32, event: *mut abi::Event) -> Tresult {
    // SAFETY: as above.
    let events = unsafe { own::<Events>(raw) }.listed.borrow();
    let found = usize::try_from(place).ok().and_then(|place| events.get(place));
    // SAFETY: the plugin's room.
    unsafe { event.write(found.expect("a place of the list's").raw) };
    abi::OK
}

unsafe extern "system" fn events_add(raw: *mut c_void, event: *mut abi::Event) -> Tresult {
    hosted(|| {
        // SAFETY: as above.
        let list = unsafe { own::<Events>(raw) };
        // SAFETY: the plugin's event.
        let raw = unsafe { event.read() };
        assert_eq!((raw.bus_index, raw.kind), (0, abi::DATA), "a dump");
        // SAFETY: what an event of this kind holds.
        let data = unsafe { raw.data.data };
        assert_eq!(data.kind, abi::MIDI_SYSEX);
        let mut events = list.listed.borrow_mut();
        if events.len() >= list.room {
            return abi::FALSE;
        }
        // Its bytes are read once the block is rendered, as a host may ([`Host::render`]).
        events.push(Event { raw, bytes: Vec::new() });
        abi::OK
    })
}

/// A stream, which a call moves so many bytes of at most, until so many have moved.
#[repr(C)]
struct Stream {
    interface: IBStream,
    bytes: RefCell<Vec<u8>>,
    taken: Cell<usize>,
    piece: usize,
    most: usize,
    /// What it says at its end, where some say that it is done and others that it is not, though they gave
    /// what there was.
    end: Tresult,
}

static STREAM: IBStreamVtbl = IBStreamVtbl {
    unknown: UNHELD,
    read: Some(stream_read),
    write: Some(stream_write),
    seek: None,
    tell: None,
};

unsafe extern "system" fn stream_read(raw: *mut c_void, to: *mut c_void, count: i32, taken: *mut i32) -> Tresult {
    // SAFETY: the plugin gives back what it was given.
    let stream = unsafe { own::<Stream>(raw) };
    let bytes = stream.bytes.borrow();
    let rest = &bytes[stream.taken.get()..];
    if stream.taken.get() >= stream.most {
        return abi::INTERNAL_ERROR;
    }
    let count = usize::try_from(count)
        .expect("a length")
        .min(stream.piece)
        .min(rest.len());
    // SAFETY: the plugin's room, for as many bytes as it says.
    unsafe { ptr::copy_nonoverlapping(rest.as_ptr(), to.cast::<u8>(), count) };
    stream.taken.set(stream.taken.get() + count);
    // SAFETY: as above.
    unsafe { taken.write(i32::try_from(count).expect("a length")) };
    // With the last bytes, and with none after them.
    if count == rest.len() { stream.end } else { abi::OK }
}

unsafe extern "system" fn stream_write(raw: *mut c_void, from: *mut c_void, count: i32, written: *mut i32) -> Tresult {
    // SAFETY: as above.
    let stream = unsafe { own::<Stream>(raw) };
    let mut bytes = stream.bytes.borrow_mut();
    if bytes.len() >= stream.most {
        return abi::INTERNAL_ERROR;
    }
    let count = usize::try_from(count).expect("a length").min(stream.piece);
    // SAFETY: the plugin's bytes, as many as it says.
    bytes.extend_from_slice(unsafe { core::slice::from_raw_parts(from.cast::<u8>(), count) });
    // SAFETY: the plugin's room.
    unsafe { written.write(i32::try_from(count).expect("a length")) };
    abi::OK
}

/// What the host's handler was called for, by the main thread alone.
#[derive(Debug, Default)]
pub struct Seen {
    /// The flags with which something was to be asked for again.
    pub restarts: Mutex<Vec<i32>>,
    /// How many times the state had changed though no parameter had.
    pub dirty: AtomicU32,
    /// The lists of programs with other names.
    pub lists: Mutex<Vec<(i32, i32)>>,
    /// What a user has done to parameters.
    pub edits: Mutex<Vec<Edit>>,
    /// The menus that it has shown, each by its view, its parameter and its place, and how many there are that somebody holds.
    pub menus: Mutex<Vec<(usize, u32, [i32; 2])>>,
    pub held_menus: AtomicU32,
    /// Whether it takes the view out of its window while it shows one.
    pub removes: AtomicBool,
}

/// What a plugin tells its host of a user's movement of a parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
    Begin(u32),
    Perform(u32, f64),
    End(u32),
}

impl Seen {
    /// How many times something was asked for since the last time that this was asked.
    pub fn taken(count: &AtomicU32) -> u32 {
        count.swap(0, Ordering::Relaxed)
    }

    /// What was noted since then.
    pub fn list<T>(list: &Mutex<Vec<T>>) -> Vec<T> {
        core::mem::take(&mut list.lock().expect("a list"))
    }
}

/// The host's handler, with its interfaces, which the plugin may hold.
#[repr(C)]
pub struct Handler {
    first: IComponentHandler,
    second: IComponentHandler2,
    third: IComponentHandler3,
    units: IUnitHandler,
    holders: AtomicU32,
    pub seen: Seen,
    /// Whether it has the others beside the first.
    whole: bool,
}

/// How many bytes the interfaces lie behind it.
const SECOND: usize = core::mem::offset_of!(Handler, second);
const THIRD: usize = core::mem::offset_of!(Handler, third);
const UNITS: usize = core::mem::offset_of!(Handler, units);

const fn counted<const FACE: usize>() -> FUnknownVtbl {
    FUnknownVtbl {
        query_interface: Some(handler_query::<FACE>),
        add_ref: Some(handler_add::<FACE>),
        release: Some(handler_release::<FACE>),
    }
}

static FIRST_TABLE: IComponentHandlerVtbl = IComponentHandlerVtbl {
    unknown: counted::<0>(),
    begin_edit: Some(begin_edit),
    perform_edit: Some(perform_edit),
    end_edit: Some(end_edit),
    restart_component: Some(restart),
};

static SECOND_TABLE: IComponentHandler2Vtbl = IComponentHandler2Vtbl {
    unknown: counted::<SECOND>(),
    set_dirty: Some(set_dirty),
    request_open_editor: None,
    start_group_edit: None,
    finish_group_edit: None,
};

static THIRD_TABLE: IComponentHandler3Vtbl = IComponentHandler3Vtbl {
    unknown: counted::<THIRD>(),
    create_context_menu: Some(create_menu),
};

/// A menu of the host's, until nobody holds it.
#[repr(C)]
struct Menu {
    interface: IContextMenu,
    holders: AtomicU32,
    seen: *const Seen,
    view: *mut IPlugView,
    id: u32,
}

static MENU_TABLE: IContextMenuVtbl = IContextMenuVtbl {
    unknown: FUnknownVtbl {
        query_interface: Some(no_other),
        add_ref: Some(menu_add),
        release: Some(menu_release),
    },
    get_item_count: None,
    get_item: None,
    add_item: None,
    remove_item: None,
    popup: Some(menu_popup),
};

unsafe extern "system" fn create_menu(raw: *mut c_void, view: *mut IPlugView, id: *const u32) -> *mut IContextMenu {
    on_main();
    // SAFETY: the plugin gives back what it was given.
    let seen = &unsafe { handler::<THIRD>(raw) }.seen;
    seen.held_menus.fetch_add(1, Ordering::Relaxed);
    let menu = Menu {
        interface: interface(&MENU_TABLE),
        holders: AtomicU32::new(1),
        seen,
        view,
        // SAFETY: the plugin's identifier.
        id: unsafe { id.read() },
    };
    // Its interface is the first of its fields.
    Box::into_raw(Box::new(menu)).cast()
}

unsafe extern "system" fn menu_add(raw: *mut c_void) -> u32 {
    // SAFETY: the plugin gives back what it was given.
    unsafe { own::<Menu>(raw) }.holders.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn menu_release(raw: *mut c_void) -> u32 {
    // SAFETY: as above.
    let menu = unsafe { own::<Menu>(raw) };
    let left = menu.holders.fetch_sub(1, Ordering::Relaxed) - 1;
    if left == 0 {
        // SAFETY: the handler lives for as long as its host.
        unsafe { &*menu.seen }.held_menus.fetch_sub(1, Ordering::Relaxed);
        // SAFETY: nobody holds it any longer, and `create_menu` has put it in a box.
        drop(unsafe { Box::from_raw(raw.cast::<Menu>()) });
    }
    left
}

unsafe extern "system" fn menu_popup(raw: *mut c_void, x: i32, y: i32) -> Tresult {
    on_main();
    // SAFETY: as above.
    let menu = unsafe { own::<Menu>(raw) };
    // SAFETY: the handler lives for as long as its host.
    let seen = unsafe { &*menu.seen };
    seen.menus
        .lock()
        .expect("a list")
        .push((menu.view.addr(), menu.id, [x, y]));
    if seen.removes.load(Ordering::Relaxed) {
        // SAFETY: the plugin's view, for which it has asked.
        let view = unsafe { Face::<IPlugViewVtbl>::of(menu.view.cast()) };
        // SAFETY: the plugin's function, with its own pointer.
        assert_eq!(unsafe { view.table.removed.unwrap()(view.raw) }, abi::OK);
    }
    abi::OK
}

static UNITS_TABLE: IUnitHandlerVtbl = IUnitHandlerVtbl {
    unknown: counted::<UNITS>(),
    notify_unit_selection: None,
    notify_program_list_change: Some(renamed),
};

/// The handler of a pointer to one of its interfaces.
///
/// # Safety
///
/// The pointer is that of the interface so many bytes behind a handler, which lies there.
unsafe fn handler<'a, const FACE: usize>(raw: *mut c_void) -> &'a Handler {
    // SAFETY: the caller's.
    let raw = unsafe { raw.byte_sub(FACE) };
    // SAFETY: as above.
    unsafe { own::<Handler>(raw) }
}

unsafe extern "system" fn handler_query<const FACE: usize>(
    raw: *mut c_void,
    id: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    // SAFETY: the plugin gives back what it was given.
    let of = unsafe { handler::<FACE>(raw) };
    // SAFETY: the plugin's identifier.
    let id = unsafe { id.cast::<Tuid>().read() };
    let known = [
        (abi::FUNKNOWN, 0),
        (abi::ICOMPONENT_HANDLER, 0),
        (abi::ICOMPONENT_HANDLER2, SECOND),
        (abi::ICOMPONENT_HANDLER3, THIRD),
        (abi::IUNIT_HANDLER, UNITS),
    ];
    let found = known.iter().find(|&&(own, at)| own == id && (at == 0 || of.whole));
    let Some(&(_, at)) = found else {
        // SAFETY: the plugin's room for a pointer.
        unsafe { object.write(ptr::null_mut()) };
        return abi::NO_INTERFACE;
    };
    of.holders.fetch_add(1, Ordering::Relaxed);
    // SAFETY: as above.
    let raw = unsafe { raw.byte_sub(FACE) };
    // SAFETY: the interface lies in the handler.
    let other = unsafe { raw.byte_add(at) };
    // SAFETY: the plugin's room for a pointer.
    unsafe { object.write(other) };
    abi::OK
}

unsafe extern "system" fn handler_add<const FACE: usize>(raw: *mut c_void) -> u32 {
    // SAFETY: the plugin gives back what it was given.
    unsafe { handler::<FACE>(raw) }.holders.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn handler_release<const FACE: usize>(raw: *mut c_void) -> u32 {
    // SAFETY: as above.
    let before = unsafe { handler::<FACE>(raw) }.holders.fetch_sub(1, Ordering::Relaxed);
    assert!(before > 1, "the host holds it as well");
    before - 1
}

/// Asserts that the main thread calls.
fn on_main() {
    assert_eq!(role(), Role::Main, "a function of the main thread's");
}

unsafe extern "system" fn restart(raw: *mut c_void, flags: i32) -> Tresult {
    on_main();
    // SAFETY: as above.
    let seen = &unsafe { handler::<0>(raw) }.seen;
    seen.restarts.lock().expect("a list").push(flags);
    abi::OK
}

/// Notes what a user has done.
///
/// # Safety
///
/// The pointer is that of a handler's first interface.
unsafe fn note(raw: *mut c_void, edit: Edit) -> Tresult {
    on_main();
    // SAFETY: the caller's.
    let seen = &unsafe { handler::<0>(raw) }.seen;
    seen.edits.lock().expect("a list").push(edit);
    abi::OK
}

unsafe extern "system" fn begin_edit(raw: *mut c_void, id: u32) -> Tresult {
    // SAFETY: the plugin gives back what it was given.
    unsafe { note(raw, Edit::Begin(id)) }
}

unsafe extern "system" fn perform_edit(raw: *mut c_void, id: u32, value: f64) -> Tresult {
    // SAFETY: as above.
    unsafe { note(raw, Edit::Perform(id, value)) }
}

unsafe extern "system" fn end_edit(raw: *mut c_void, id: u32) -> Tresult {
    // SAFETY: as above.
    unsafe { note(raw, Edit::End(id)) }
}

unsafe extern "system" fn set_dirty(raw: *mut c_void, state: u8) -> Tresult {
    on_main();
    assert_eq!(state, 1);
    // SAFETY: as above.
    unsafe { handler::<SECOND>(raw) }
        .seen
        .dirty
        .fetch_add(1, Ordering::Relaxed);
    abi::OK
}

unsafe extern "system" fn renamed(raw: *mut c_void, list: i32, program: i32) -> Tresult {
    on_main();
    // SAFETY: as above.
    let seen = &unsafe { handler::<UNITS>(raw) }.seen;
    seen.lists.lock().expect("a list").push((list, program));
    abi::OK
}

/// How the host gives a block its output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Wide,
    Narrow,
}

/// What a host has room for of what the plugin gives it with a block, and what it gives it beside.
#[derive(Debug, Clone, Copy)]
pub struct Terms {
    pub format: Format,
    /// The most curves and the most events, and whether there are lists for them at all.
    pub room: Option<usize>,
}

/// Whatever the plugin gives.
pub const ANY: Terms = Terms {
    format: Format::Wide,
    room: Some(usize::MAX),
};

/// A block as the plugin rendered it.
#[derive(Debug, Clone)]
pub struct Block {
    /// The channels, those of 32 bits as they were given.
    pub channels: Vec<Vec<f64>>,
    /// The parameters that the plugin changed, and the messages that it sent, each at its sample.
    pub changes: Vec<Curve>,
    pub sent: Vec<(i32, Vec<u8>)>,
    pub result: Tresult,
    /// The channels that it says are silent.
    pub silence: u64,
}

/// An interface of the plugin's, with its table.
#[derive(Debug, Clone, Copy)]
pub struct Face<T> {
    pub raw: *mut c_void,
    pub table: T,
}

impl<T: Copy> Face<T> {
    /// That of an interface's pointer.
    ///
    /// # Safety
    ///
    /// The pointer is one to an interface whose table is a `T`.
    pub unsafe fn of(raw: *mut c_void) -> Self {
        // SAFETY: the caller's.
        let vtbl = unsafe { raw.cast::<Interface<T>>().read() }.vtbl;
        // SAFETY: as above.
        let table = unsafe { vtbl.read() };
        Self { raw, table }
    }
}

/// A text of an array of the interface's.
pub fn string(units: &[Char16]) -> String {
    let units: Vec<u16> = units.iter().map(|unit| unit.0).take_while(|&unit| unit != 0).collect();
    String::from_utf16(&units).expect("whole characters")
}

/// A host with an instance of the plugin, which is taken down with it.
pub struct Host {
    pub component: Face<IComponentVtbl>,
    pub processor: Face<IAudioProcessorVtbl>,
    pub controller: Face<IEditControllerVtbl>,
    pub units: Face<IUnitInfoVtbl>,
    pub handler: Box<Handler>,
    pub channels: usize,
    /// The count of the samples that have gone by, where the host has one.
    pub time: Cell<Option<i64>>,
}

// SAFETY: the pointers are the plugin's and the host's own, whose functions the interface has the
// threads call that the tests call them from.
unsafe impl Send for Host {}
// SAFETY: as above; the cell is the audio thread's.
unsafe impl Sync for Host {}

/// An interface of an object of the plugin's, by its identifier, whose holder the host then is.
///
/// # Safety
///
/// The pointer is that of an interface of the plugin's.
pub unsafe fn query(raw: *mut c_void, id: &Tuid) -> Option<*mut c_void> {
    // SAFETY: the caller's.
    let unknown = unsafe { Face::<FUnknownVtbl>::of(raw) }.table;
    // Whatever lay there is written over.
    let mut object = ptr::dangling_mut();
    // SAFETY: the plugin's function, with its own pointer, an identifier and room for a pointer.
    let result = unsafe { unknown.query_interface.expect("a table")(raw, id.as_ptr(), &raw mut object) };
    assert_eq!(result == abi::OK, !object.is_null());
    assert!(result == abi::OK || result == abi::NO_INTERFACE);
    (result == abi::OK).then_some(object)
}

/// Lets go of an object of the plugin's, and gives how many hold it still.
///
/// # Safety
///
/// The pointer is that of an interface of the plugin's, of which the host is a holder.
pub unsafe fn release(raw: *mut c_void) -> u32 {
    // SAFETY: the caller's.
    let unknown = unsafe { Face::<FUnknownVtbl>::of(raw) }.table;
    // SAFETY: the plugin's function, with its own pointer.
    unsafe { unknown.release.expect("a table")(raw) }
}

/// An instance of a class through the library's factory, by its interface of an identifier.
pub fn create(class: &Tuid, id: &Tuid) -> Result<*mut c_void, Tresult> {
    // SAFETY: the library's factory.
    let factory = unsafe { Face::<abi::IPluginFactory3Vtbl>::of(factory().cast()) };
    let make = factory.table.create_instance.expect("a factory");
    let mut object = ptr::dangling_mut();
    // SAFETY: the factory's function, with identifiers and room for a pointer.
    let result = unsafe { make(factory.raw, class.as_ptr(), id.as_ptr(), &raw mut object) };
    assert_eq!(result == abi::OK, !object.is_null());
    if result == abi::OK { Ok(object) } else { Err(result) }
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    /// Makes an instance through the library's factory, and has it initialized, with a handler that has
    /// every interface.
    pub fn new() -> Self {
        Self::with(true)
    }

    /// The same with a handler that has the other interfaces, or the first alone.
    pub fn with(whole: bool) -> Self {
        // SAFETY: none.
        unsafe { Self::within(whole, ptr::null_mut()) }
    }

    /// The same, which gives the instance what a host is to its plugins.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to an interface of the host's that is there for as long as this is.
    pub unsafe fn within(whole: bool, application: *mut FUnknown) -> Self {
        let component = create(&CLASS, &abi::ICOMPONENT).expect("a component");
        // SAFETY: an interface of the plugin's.
        let of = |id: &Tuid| unsafe { query(component, id) }.expect("an interface");
        let handler = Box::new(Handler {
            first: interface(&FIRST_TABLE),
            second: interface(&SECOND_TABLE),
            third: interface(&THIRD_TABLE),
            units: interface(&UNITS_TABLE),
            holders: AtomicU32::new(1),
            seen: Seen::default(),
            whole,
        });
        let host = Self {
            // SAFETY: the interface of that identifier.
            component: unsafe { Face::of(component) },
            // SAFETY: as above.
            processor: unsafe { Face::of(of(&abi::IAUDIO_PROCESSOR)) },
            // SAFETY: as above.
            controller: unsafe { Face::of(of(&abi::IEDIT_CONTROLLER)) },
            // SAFETY: as above.
            units: unsafe { Face::of(of(&abi::IUNIT_INFO)) },
            handler,
            channels: 2,
            time: Cell::new(None),
        };
        let initialize = host.component.table.initialize.expect("a component");
        // SAFETY: the plugin's function, with its own pointer and the caller's.
        assert_eq!(unsafe { initialize(host.component.raw, application) }, abi::OK);
        host.meet(true);
        host
    }

    /// Gives the plugin the host's handler, or none.
    pub fn meet(&self, there: bool) {
        let set = self.controller.table.set_component_handler.expect("a controller");
        let raw = if there {
            ptr::from_ref(&*self.handler).cast_mut().cast()
        } else {
            ptr::null_mut()
        };
        // SAFETY: the plugin's function, with its own pointer and a handler that outlives it.
        assert_eq!(unsafe { set(self.controller.raw, raw) }, abi::OK);
    }

    /// What the host's handler was called for.
    pub const fn seen(&self) -> &Seen {
        &self.handler.seen
    }

    /// How many parameters there are.
    pub fn count(&self) -> i32 {
        let count = self.controller.table.get_parameter_count.expect("a controller");
        // SAFETY: the plugin's function, with its own pointer.
        unsafe { count(self.controller.raw) }
    }

    /// What the parameter at a place is.
    pub fn info(&self, place: i32) -> Option<abi::ParameterInfo> {
        let get = self.controller.table.get_parameter_info.expect("a controller");
        let mut info = MaybeUninit::uninit();
        // SAFETY: the plugin's function, with its own pointer and room for an answer.
        let result = unsafe { get(self.controller.raw, place, info.as_mut_ptr()) };
        // SAFETY: the plugin says that it has written it.
        (result == abi::OK).then(|| unsafe { info.assume_init() })
    }

    /// The normalized value of a parameter.
    pub fn value(&self, id: u32) -> f64 {
        let get = self.controller.table.get_param_normalized.expect("a controller");
        // SAFETY: the plugin's function, with its own pointer.
        unsafe { get(self.controller.raw, id) }
    }

    /// Tells the controller the normalized value of a parameter.
    pub fn show(&self, id: u32, value: f64) -> Tresult {
        let set = self.controller.table.set_param_normalized.expect("a controller");
        // SAFETY: the plugin's function, with its own pointer.
        unsafe { set(self.controller.raw, id, value) }
    }

    /// The text of a normalized value.
    pub fn text(&self, id: u32, value: f64) -> Option<String> {
        let get = self.controller.table.get_param_string_by_value.expect("a controller");
        let mut text = [Char16(u16::MAX); 128];
        // SAFETY: the plugin's function, with its own pointer and room for 128 units.
        let result = unsafe { get(self.controller.raw, id, value, text.as_mut_ptr()) };
        (result == abi::OK).then(|| string(&text))
    }

    /// The normalized value of a text.
    pub fn read(&self, id: u32, text: &str) -> Option<f64> {
        let get = self.controller.table.get_param_value_by_string.expect("a controller");
        let mut units: Vec<Char16> = text.encode_utf16().chain([0]).map(Char16).collect();
        let mut value = f64::NAN;
        // SAFETY: the plugin's function, with its own pointer, a text that ends and room for a number.
        let result = unsafe { get(self.controller.raw, id, units.as_mut_ptr(), &raw mut value) };
        (result == abi::OK).then_some(value)
    }

    /// The name of a program of a list.
    pub fn program(&self, list: i32, place: i32) -> Option<String> {
        let get = self.units.table.get_program_name.expect("units");
        let mut name = [Char16(u16::MAX); 128];
        // SAFETY: the plugin's function, with its own pointer and room for 128 units.
        let result = unsafe { get(self.units.raw, list, place, name.as_mut_ptr()) };
        (result == abi::OK).then(|| string(&name))
    }

    /// Says at which rate blocks are to be rendered.
    pub fn setup(&self, rate: f64) -> Tresult {
        let setup = self.processor.table.setup_processing.expect("a processor");
        let mut terms = abi::ProcessSetup {
            process_mode: 0,
            symbolic_sample_size: abi::SAMPLE_64,
            max_samples_per_block: 1 << 20,
            sample_rate: rate,
        };
        // SAFETY: the plugin's function, with its own pointer and the host's terms.
        unsafe { setup(self.processor.raw, &raw mut terms) }
    }

    /// Has the plugin be active, or not.
    pub fn set_active(&self, active: bool) -> Tresult {
        let set = self.component.table.set_active.expect("a component");
        // SAFETY: the plugin's function, with its own pointer.
        unsafe { set(self.component.raw, u8::from(active)) }
    }

    /// Says that blocks come, or no more.
    pub fn set_processing(&self, on: bool) {
        let set = self.processor.table.set_processing.expect("a processor");
        // SAFETY: the plugin's function, with its own pointer.
        assert_eq!(audio(|| unsafe { set(self.processor.raw, u8::from(on)) }), abi::OK);
    }

    /// Prepares the plugin at a rate, and says whether it took it.
    pub fn activate(&self, rate: f64) -> bool {
        assert_eq!(self.setup(rate), abi::OK);
        if self.set_active(true) != abi::OK {
            return false;
        }
        self.set_processing(true);
        true
    }

    /// Ends that.
    pub fn deactivate(&self) {
        self.set_processing(false);
        assert_eq!(self.set_active(false), abi::OK);
    }

    /// Has it forget what sounds.
    pub fn reset(&self) {
        self.set_processing(false);
        self.set_processing(true);
    }

    /// The samples by which the output comes late.
    pub fn latency(&self) -> u32 {
        let get = self.processor.table.get_latency_samples.expect("a processor");
        // SAFETY: the plugin's function, with its own pointer.
        unsafe { get(self.processor.raw) }
    }

    /// Renders a block of so many samples with curves and events.
    pub fn render(&self, curves: &[Curve], events: &[Event], samples: i32, terms: Terms) -> Block {
        let length = usize::try_from(samples).expect("a short block");
        // What lay there is to be written over.
        let mut wide = vec![vec![f64::NAN; length]; self.channels];
        let mut narrow = vec![vec![f32::NAN; length]; self.channels];
        let mut buffers: Vec<*mut c_void> = match terms.format {
            Format::Wide => wide.iter_mut().map(|channel| channel.as_mut_ptr().cast()).collect(),
            Format::Narrow => narrow.iter_mut().map(|channel| channel.as_mut_ptr().cast()).collect(),
        };
        let mut output = abi::AudioBusBuffers {
            num_channels: i32::try_from(self.channels).expect("a few"),
            silence_flags: u64::MAX,
            channel_buffers: buffers.as_mut_ptr(),
        };
        let room = terms.room.unwrap_or(0);
        let given = events.iter().map(|event| event.clone().pointed()).collect();
        let mut changes = Curves::new(curves, 0);
        let mut events = Events::new(given, 0);
        let mut back = Curves::new(&[], room);
        let mut sent = Events::new(Vec::new(), room);
        // SAFETY: a context of zeros is one that says nothing.
        let mut context = unsafe { MaybeUninit::<abi::ProcessContext>::zeroed().assume_init() };
        // Where there is no such count, anything may lie in its place.
        context.continous_time_samples = 1 << 33;
        if let Some(time) = self.time.get() {
            context.state = abi::CONTINUOUS_TIME_VALID;
            context.continous_time_samples = time;
        }
        let there = terms.room.is_some();
        let mut data = abi::ProcessData {
            process_mode: 0,
            symbolic_sample_size: match terms.format {
                Format::Wide => abi::SAMPLE_64,
                Format::Narrow => abi::SAMPLE_32,
            },
            num_samples: samples,
            num_inputs: 0,
            num_outputs: 1,
            inputs: ptr::null_mut(),
            outputs: &raw mut output,
            input_parameter_changes: (&raw mut changes).cast(),
            output_parameter_changes: if there { (&raw mut back).cast() } else { ptr::null_mut() },
            input_events: (&raw mut events).cast(),
            output_events: if there { (&raw mut sent).cast() } else { ptr::null_mut() },
            process_context: &raw mut context,
        };
        let process = self.processor.table.process.expect("a processor");
        // SAFETY: the plugin's function, with its own pointer and a block whose pointers are valid
        // until it returns.
        let result = audio(|| unsafe { process(self.processor.raw, &raw mut data) });
        self.sleep(i64::from(samples));
        let channels = match terms.format {
            Format::Wide => wide,
            Format::Narrow => narrow
                .iter()
                .map(|channel| channel.iter().map(|&sample| f64::from(sample)).collect())
                .collect(),
        };
        let sent = sent.listed.into_inner().into_iter().map(|event| {
            // SAFETY: what an event of this kind holds, as `events_add` has asserted.
            let data = unsafe { event.raw.data.data };
            let length = usize::try_from(data.size).expect("a short message");
            // SAFETY: the plugin's bytes, which lie there until its next block.
            let bytes = unsafe { core::slice::from_raw_parts(data.bytes, length) };
            (event.raw.sample_offset, bytes.to_vec())
        });
        Block {
            channels,
            sent: sent.collect(),
            changes: back.taken(),
            result,
            silence: output.silence_flags,
        }
    }

    /// Renders a block in 64 bits, with room for whatever the plugin gives.
    pub fn block(&self, curves: &[Curve], events: &[Event], samples: i32) -> Block {
        let block = self.render(curves, events, samples, ANY);
        assert_eq!(block.result, abi::OK);
        block
    }

    /// Lets so many samples go by without a block, where it counts them.
    pub fn sleep(&self, samples: i64) {
        self.time.set(self.time.get().map(|time| time.saturating_add(samples)));
    }

    /// Tells the controller what the processor changed in a block, on the main thread, as a host does,
    /// and says whether it was asked for that thread among it.
    pub fn attend(&self, block: &Block) -> bool {
        let asks = 17 << 18;
        for curve in &block.changes {
            for &(_, value) in &curve.points {
                assert_eq!(self.show(curve.id, value), abi::OK);
            }
        }
        block.changes.iter().any(|curve| curve.id == asks)
    }

    /// The state, through a stream that takes so many bytes at once, and fails after so many.
    pub fn save(&self, piece: usize, most: usize) -> Option<Vec<u8>> {
        let mut stream = Stream {
            interface: interface(&STREAM),
            bytes: RefCell::new(Vec::new()),
            taken: Cell::new(0),
            piece,
            most,
            end: abi::OK,
        };
        let save = self.component.table.get_state.expect("a component");
        // SAFETY: the plugin's function, with its own pointer and a stream that is valid until it returns.
        let result = unsafe { save(self.component.raw, (&raw mut stream).cast()) };
        (result == abi::OK).then(|| stream.bytes.into_inner())
    }

    /// Gives it a state, through a stream that gives so many bytes at once, fails after so many, and
    /// says something of its own at its end.
    pub fn load(&self, bytes: &[u8], piece: usize, most: usize, end: Tresult) -> bool {
        let mut stream = Stream {
            interface: interface(&STREAM),
            bytes: RefCell::new(bytes.to_vec()),
            taken: Cell::new(0),
            piece,
            most,
            end,
        };
        let load = self.component.table.set_state.expect("a component");
        // SAFETY: the plugin's function, with its own pointer and a stream that is valid until it returns.
        unsafe { load(self.component.raw, (&raw mut stream).cast()) == abi::OK }
    }

    /// Gives it a state whole.
    pub fn take(&self, text: &str) {
        assert!(self.load(text.as_bytes(), 1 << 20, usize::MAX, abi::OK));
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // A test that has failed is told of, and a second panic would end the process before that.
        if std::thread::panicking() {
            return;
        }
        let terminate = self.component.table.terminate.expect("a component");
        // SAFETY: the plugin's function, with its own pointer.
        assert_eq!(unsafe { terminate(self.component.raw) }, abi::OK);
        // The host goes, whoever still holds the plugin.
        assert_eq!(
            self.handler.holders.load(Ordering::Relaxed),
            1,
            "the plugin has let go of it"
        );
        let faces = [
            self.units.raw,
            self.controller.raw,
            self.processor.raw,
            self.component.raw,
        ];
        for (left, raw) in (0..4).rev().zip(faces) {
            // SAFETY: an interface of the plugin's that the host has held, once.
            assert_eq!(unsafe { release(raw) }, left);
        }
    }
}

/// The type of an interface that a host asks an object for without calling it.
pub type Unknown = FUnknown;

/// A view of the plugin's, called as a host calls it.
pub struct View(pub Face<IPlugViewVtbl>);

impl View {
    /// One of a name, none where the controller has none of it.
    pub fn of(host: &Host, name: Option<&CStr>) -> Option<Self> {
        let make = host.controller.table.create_view.unwrap();
        // SAFETY: the plugin's function, with its own pointer and a string that ends, or null.
        let raw = unsafe { make(host.controller.raw, name.map_or(ptr::null(), CStr::as_ptr)) };
        // SAFETY: an interface with such a table.
        (!raw.is_null()).then(|| Self(unsafe { Face::of(raw.cast()) }))
    }

    pub fn supports(&self, system: Option<&CStr>) -> Tresult {
        let system = system.map_or(ptr::null(), CStr::as_ptr);
        // SAFETY: the plugin's function, with its own pointer and a string that ends, or null.
        unsafe { self.0.table.is_platform_type_supported.unwrap()(self.0.raw, system) }
    }

    /// Puts it into a window of a system's, by what the format has as the pointer to one.
    pub fn attach(&self, window: *mut c_void, system: Option<&CStr>) -> Tresult {
        let system = system.map_or(ptr::null(), CStr::as_ptr);
        // SAFETY: as above.
        unsafe { self.0.table.attached.unwrap()(self.0.raw, window, system) }
    }

    pub fn remove(&self) -> Tresult {
        // SAFETY: the plugin's function, with its own pointer.
        unsafe { self.0.table.removed.unwrap()(self.0.raw) }
    }

    pub fn size(&self) -> [i32; 2] {
        let mut size = rect([-1, -1, -1, -1]);
        // SAFETY: as above, with room for the answer.
        let result = unsafe { self.0.table.get_size.unwrap()(self.0.raw, &raw mut size) };
        assert_eq!(result, abi::OK);
        assert_eq!([size.left, size.top], [0, 0]);
        [size.right, size.bottom]
    }

    pub fn resize(&self, edges: [i32; 4]) -> Tresult {
        let mut size = rect(edges);
        // SAFETY: as above, with a size.
        unsafe { self.0.table.on_size.unwrap()(self.0.raw, &raw mut size) }
    }

    pub fn adjusted(&self, edges: [i32; 4]) -> [i32; 4] {
        let mut size = rect(edges);
        // SAFETY: as above, with a size to change.
        let result = unsafe { self.0.table.check_size_constraint.unwrap()(self.0.raw, &raw mut size) };
        assert_eq!(result, abi::OK);
        [size.left, size.top, size.right, size.bottom]
    }

    /// Gives it a frame, which outlives it, or null for none.
    pub fn put_in(&self, frame: *mut IPlugFrame) {
        // SAFETY: as above, with a frame that lies there, or null.
        assert_eq!(unsafe { self.0.table.set_frame.unwrap()(self.0.raw, frame) }, abi::OK);
    }

    pub fn scale(&self, scale: f32) -> Tresult {
        // SAFETY: an interface of the plugin's.
        let scaling = unsafe { query(self.0.raw, &abi::IPLUG_VIEW_CONTENT_SCALE_SUPPORT) }.unwrap();
        // SAFETY: the type of that identifier.
        let table = unsafe { Face::<IPlugViewContentScaleSupportVtbl>::of(scaling) }.table;
        // SAFETY: the plugin's function, with its own pointer.
        let result = unsafe { table.set_content_scale_factor.unwrap()(scaling, scale) };
        // SAFETY: an interface that the host has held, once.
        assert!(unsafe { release(scaling) } > 0);
        result
    }

    /// Lets go of it, whose last holder the host is.
    pub fn end(self) {
        // SAFETY: as above.
        assert_eq!(unsafe { release(self.0.raw) }, 0);
    }
}

pub fn rect([left, top, right, bottom]: [i32; 4]) -> ViewRect {
    ViewRect {
        left,
        top,
        right,
        bottom,
    }
}

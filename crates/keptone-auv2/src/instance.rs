// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance as the system has it: a table of three functions, and behind it Keptone; and the
//! functions of the selectors, each of which has the work done by [`Unit`].

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use crate::abi::{
    self, AudioBufferList, AudioComponentMethod, AudioComponentPlugInInterface, AudioTimeStamp, AudioUnit,
    AudioUnitParameterEvent, MidiEventList, MidiEventPacket, MusicDeviceNoteParams, OsStatus, PropertyListener,
    RenderCallback, error, select,
};
use crate::calls::About;
use crate::editor;
use crate::foundation::Timer;
use crate::properties::Room;
use crate::unit::Unit;
use crate::words::{self, Word};

/// How often the main thread looks whether anything waits for it, in seconds.
const EVERY: f64 = 1.0 / 30.0;

/// An instance, which the system knows by a pointer to its table.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct Instance {
    table: AudioComponentPlugInInterface,
    unit: Arc<Unit>,
    /// The main thread's timer, once it is open.
    timer: OnceLock<Option<Timer>>,
}

impl Instance {
    /// Makes one, which is there until the system closes it; null where there is no memory for it.
    pub(crate) fn make() -> *mut AudioComponentPlugInInterface {
        let Some(unit) = Unit::new() else {
            return ptr::null_mut();
        };
        let instance = Self {
            table: AudioComponentPlugInInterface {
                open: Some(open),
                close: Some(close),
                lookup: Some(lookup),
                reserved: ptr::null_mut(),
            },
            unit: Arc::new(unit),
            timer: OnceLock::new(),
        };
        Box::into_raw(Box::new(instance)).cast()
    }
}

/// Has a function work on the instance of a pointer that the system was given.
///
/// # Safety
///
/// The pointer is null, or one that [`Instance::make`] gave and that has not been closed.
unsafe fn with(face: *mut c_void, does: impl FnOnce(&Instance) -> OsStatus) -> OsStatus {
    // SAFETY: the caller's.
    unsafe { face.cast::<Instance>().as_ref() }.map_or(error::PARAMETER, does)
}

/// How a call went that gives nothing.
fn status(result: Result<(), OsStatus>) -> OsStatus {
    result.err().unwrap_or(abi::OK)
}

/// Main thread: the instance is open, and known to the system by a pointer of its own.
unsafe extern "C" fn open(face: *mut c_void, own: AudioUnit) -> OsStatus {
    let open = |instance: &Instance| {
        instance.unit.own.store(own, Ordering::Release);
        editor::opens(&instance.unit);
        let about = Arc::clone(&instance.unit);
        instance.timer.get_or_init(|| Timer::every(EVERY, about, Unit::attend));
        abi::OK
    };
    // SAFETY: the system gives back what it was given.
    unsafe { with(face, open) }
}

/// Main thread: it is not used again.
unsafe extern "C" fn close(face: *mut c_void) -> OsStatus {
    if face.is_null() {
        return error::PARAMETER;
    }
    // SAFETY: the pointer of the box that `Instance::make` made, which nobody uses any longer.
    let instance = unsafe { Box::from_raw(face.cast::<Instance>()) };
    // A call of the timer's may be under way, which then tells nobody of anything.
    instance.unit.own.store(ptr::null_mut(), Ordering::Release);
    abi::OK
}

/// A function of a selector's as the type that the system has for all of them, which it has back as the
/// selector's own before it calls it.
macro_rules! method {
    ($function:ident as $own:ty) => {{
        let function: $own = $function;
        // SAFETY: a pointer to a function is one whatever the function's type.
        Some(unsafe { core::mem::transmute::<$own, AudioComponentMethod>(function) })
    }};
}

/// Any thread: the function of a selector.
unsafe extern "C" fn lookup(selector: i16) -> Option<AudioComponentMethod> {
    match selector {
        select::INITIALIZE => method!(initialize as select::Initialize),
        select::UNINITIALIZE => method!(uninitialize as select::Uninitialize),
        select::GET_PROPERTY_INFO => method!(get_property_info as select::GetPropertyInfo),
        select::GET_PROPERTY => method!(get_property as select::GetProperty),
        select::SET_PROPERTY => method!(set_property as select::SetProperty),
        select::GET_PARAMETER => method!(get_parameter as select::GetParameter),
        select::SET_PARAMETER => method!(set_parameter as select::SetParameter),
        select::RESET => method!(reset as select::Reset),
        select::ADD_PROPERTY_LISTENER => method!(add_property_listener as select::AddPropertyListener),
        select::REMOVE_PROPERTY_LISTENER => method!(remove_property_listener as select::RemovePropertyListener),
        select::REMOVE_PROPERTY_LISTENER_WITH_USER_DATA => {
            method!(remove_property_listener_about as select::RemovePropertyListenerWithUserData)
        }
        select::RENDER => method!(render as select::Render),
        select::ADD_RENDER_NOTIFY => method!(add_render_notify as select::AddRenderNotify),
        select::REMOVE_RENDER_NOTIFY => method!(remove_render_notify as select::RemoveRenderNotify),
        select::SCHEDULE_PARAMETERS => method!(schedule_parameters as select::ScheduleParameters),
        select::MIDI_EVENT => method!(midi_event as select::MidiEvent),
        select::SYS_EX => method!(sys_ex as select::SysEx),
        select::START_NOTE => method!(start_note as select::StartNote),
        select::STOP_NOTE => method!(stop_note as select::StopNote),
        select::MIDI_EVENT_LIST => method!(midi_event_list as select::MidiEventLists),
        _ => None,
    }
}

/// Main thread: renders come from now on.
unsafe extern "C" fn initialize(face: *mut c_void) -> OsStatus {
    // SAFETY: the system gives back what it was given, as in every function below.
    unsafe { with(face, |instance| instance.unit.initialize()) }
}

/// Main thread: or no more.
unsafe extern "C" fn uninitialize(face: *mut c_void) -> OsStatus {
    let uninitialize = |instance: &Instance| {
        instance.unit.uninitialize();
        abi::OK
    };
    // SAFETY: as above.
    unsafe { with(face, uninitialize) }
}

/// Any thread but the one that renders: how large a property is, and whether it can be set.
unsafe extern "C" fn get_property_info(
    face: *mut c_void,
    id: u32,
    scope: u32,
    element: u32,
    size: *mut u32,
    writable: *mut u8,
) -> OsStatus {
    let info = |instance: &Instance| {
        let (bytes, set) = match instance.unit.property_info(id, scope, element) {
            Ok(info) => info,
            Err(error) => return error,
        };
        // SAFETY: null, or the host's room for it.
        if let Some(size) = unsafe { size.as_mut() } {
            *size = u32::try_from(bytes).unwrap_or(u32::MAX);
        }
        // SAFETY: as above.
        if let Some(writable) = unsafe { writable.as_mut() } {
            *writable = u8::from(set);
        }
        abi::OK
    };
    // SAFETY: as above.
    unsafe { with(face, info) }
}

/// Any thread but the one that renders: a property, or how large it is where there is no room for it.
unsafe extern "C" fn get_property(
    face: *mut c_void,
    id: u32,
    scope: u32,
    element: u32,
    data: *mut c_void,
    size: *mut u32,
) -> OsStatus {
    let get = |instance: &Instance| {
        // SAFETY: null, or how many bytes the host has room for, in whose place it is told how many there
        // are.
        let Some(size) = (unsafe { size.as_mut() }) else {
            return error::PARAMETER;
        };
        let given = if data.is_null() {
            instance.unit.property_info(id, scope, element).map(|(bytes, _)| bytes)
        } else {
            // SAFETY: the host's room, of as many bytes as it says, until this returns.
            let room = unsafe { Room::of(data, usize::try_from(*size).unwrap_or(0)) };
            instance.unit.property(id, scope, element, room)
        };
        let bytes = given.as_ref().map_or(0, |&bytes| bytes);
        *size = u32::try_from(bytes).unwrap_or(u32::MAX);
        status(given.map(drop))
    };
    // SAFETY: as above.
    unsafe { with(face, get) }
}

/// Any thread but the one that renders: sets one.
unsafe extern "C" fn set_property(
    face: *mut c_void,
    id: u32,
    scope: u32,
    element: u32,
    data: *const c_void,
    size: u32,
) -> OsStatus {
    let set = |instance: &Instance| {
        if data.is_null() {
            return error::INVALID_PROPERTY_VALUE;
        }
        // SAFETY: the host's bytes, as many as it says, until this returns, which are only read.
        let given = unsafe { Room::of(data.cast_mut(), usize::try_from(size).unwrap_or(0)) };
        instance.unit.set_property(id, scope, element, given)
    };
    // SAFETY: as above.
    unsafe { with(face, set) }
}

/// Any thread: a parameter's value.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn get_parameter(face: *mut c_void, id: u32, scope: u32, element: u32, value: *mut f32) -> OsStatus {
    let get = |instance: &Instance| {
        // SAFETY: null, or the host's room for it.
        let Some(value) = (unsafe { value.as_mut() }) else {
            return error::PARAMETER;
        };
        status(instance.unit.value(id, scope, element).map(|own| *value = own))
    };
    // SAFETY: as above.
    unsafe { with(face, get) }
}

/// Any thread: sets one.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn set_parameter(
    face: *mut c_void,
    id: u32,
    scope: u32,
    element: u32,
    value: f32,
    at: u32,
) -> OsStatus {
    // SAFETY: as above.
    unsafe {
        with(face, |instance| {
            status(instance.unit.set(id, scope, element, value, at))
        })
    }
}

/// Any thread: what sounds is forgotten.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn reset(face: *mut c_void, _: u32, _: u32) -> OsStatus {
    let reset = |instance: &Instance| match instance.unit.say(Word::Reset) {
        // Nothing sounds.
        error::UNINITIALIZED => abi::OK,
        result => result,
    };
    // SAFETY: as above.
    unsafe { with(face, reset) }
}

/// Any thread but the one that renders: has a function called where a property changes.
unsafe extern "C" fn add_property_listener(
    face: *mut c_void,
    property: u32,
    call: Option<PropertyListener>,
    about: *mut c_void,
) -> OsStatus {
    let add = |instance: &Instance| {
        let Some(call) = call else {
            return error::PARAMETER;
        };
        instance.unit.listen(property, call, About(about));
        abi::OK
    };
    // SAFETY: as above.
    unsafe { with(face, add) }
}

/// Any thread but the one that renders: has one called no more, whatever it is given.
unsafe extern "C" fn remove_property_listener(
    face: *mut c_void,
    property: u32,
    call: Option<PropertyListener>,
) -> OsStatus {
    let remove = |instance: &Instance| {
        let Some(call) = call else {
            return error::PARAMETER;
        };
        instance.unit.unlisten(property, call, None);
        abi::OK
    };
    // SAFETY: as above.
    unsafe { with(face, remove) }
}

/// The same for the one that is given what is said.
unsafe extern "C" fn remove_property_listener_about(
    face: *mut c_void,
    property: u32,
    call: Option<PropertyListener>,
    about: *mut c_void,
) -> OsStatus {
    let remove = |instance: &Instance| {
        let Some(call) = call else {
            return error::PARAMETER;
        };
        instance.unit.unlisten(property, call, Some(About(about)));
        abi::OK
    };
    // SAFETY: as above.
    unsafe { with(face, remove) }
}

/// The thread that renders.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn render(
    face: *mut c_void,
    flags: *mut u32,
    time: *const AudioTimeStamp,
    bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> OsStatus {
    // SAFETY: the pointers are what the interface has them be.
    let render = |instance: &Instance| unsafe { instance.unit.render(flags, time, bus, frames, data) };
    // SAFETY: as above.
    unsafe { with(face, render) }
}

/// Any thread but the one that renders: has a function called before and after each render.
unsafe extern "C" fn add_render_notify(
    face: *mut c_void,
    call: Option<RenderCallback>,
    about: *mut c_void,
) -> OsStatus {
    // SAFETY: as above.
    unsafe { with(face, |instance| notify(instance, call, about, true)) }
}

/// Any thread but the one that renders: or no more.
unsafe extern "C" fn remove_render_notify(
    face: *mut c_void,
    call: Option<RenderCallback>,
    about: *mut c_void,
) -> OsStatus {
    // SAFETY: as above.
    unsafe { with(face, |instance| notify(instance, call, about, false)) }
}

fn notify(instance: &Instance, call: Option<RenderCallback>, about: *mut c_void, on: bool) -> OsStatus {
    let Some(call) = call else {
        return error::PARAMETER;
    };
    instance.unit.notify(call, About(about), on);
    abi::OK
}

/// Any thread: parameters change in the next render.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn schedule_parameters(
    face: *mut c_void,
    events: *const AudioUnitParameterEvent,
    count: u32,
) -> OsStatus {
    let schedule = |instance: &Instance| {
        if events.is_null() {
            return error::PARAMETER;
        }
        // SAFETY: as many events as the host says, until this returns.
        let events = unsafe { core::slice::from_raw_parts(events, usize::try_from(count).unwrap_or(0)) };
        status(events.iter().try_for_each(|event| instance.unit.schedule(event)))
    };
    // SAFETY: as above.
    unsafe { with(face, schedule) }
}

/// Any thread: a message of MIDI 1.0's, whose bytes are the lowest of these.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn midi_event(face: *mut c_void, status: u32, one: u32, two: u32, at: u32) -> OsStatus {
    let bytes = [status, one, two].map(|word| word.to_le_bytes()[0]);
    // SAFETY: as above.
    unsafe { with(face, |instance| instance.unit.say(Word::Midi { at, bytes })) }
}

/// Any thread: a system-exclusive message.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn sys_ex(face: *mut c_void, data: *const u8, length: u32) -> OsStatus {
    let take = |instance: &Instance| {
        if data.is_null() || length == 0 {
            return error::PARAMETER;
        }
        // SAFETY: as many bytes as the host says, until this returns.
        let bytes = unsafe { core::slice::from_raw_parts(data, usize::try_from(length).unwrap_or(0)) };
        instance
            .unit
            .say_all(words::pieces(bytes.len()), |place| words::piece(bytes, place))
    };
    // SAFETY: as above.
    unsafe { with(face, take) }
}

/// Any thread: a note starts, by an identifier that it is given here.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn start_note(
    face: *mut c_void,
    _: u32,
    group: u32,
    id: *mut u32,
    at: u32,
    note: *const MusicDeviceNoteParams,
) -> OsStatus {
    let start = |instance: &Instance| {
        // SAFETY: null, or the host's until this returns; the controls after the first two numbers, of
        // which there may be none, are not read.
        let Some(&MusicDeviceNoteParams { pitch, velocity, .. }) = (unsafe { note.as_ref() }) else {
            return error::PARAMETER;
        };
        let Ok(channel) = u8::try_from(group) else {
            return error::INVALID_ELEMENT;
        };
        if !(pitch.is_finite() && velocity.is_finite()) {
            return error::PARAMETER;
        }
        let own = instance.unit.number_note();
        let result = instance.unit.say(Word::Start {
            at,
            channel,
            pitch,
            velocity,
            id: own,
        });
        // SAFETY: null, or the host's room for it.
        if let Some(id) = unsafe { id.as_mut() } {
            *id = own;
        }
        result
    };
    // SAFETY: as above.
    unsafe { with(face, start) }
}

/// Any thread: it ends.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn stop_note(face: *mut c_void, group: u32, id: u32, at: u32) -> OsStatus {
    let stop = |instance: &Instance| {
        let Ok(channel) = u8::try_from(group) else {
            return error::INVALID_ELEMENT;
        };
        instance.unit.say(Word::Stop { at, channel, id })
    };
    // SAFETY: as above.
    unsafe { with(face, stop) }
}

/// Any thread: packets of the Universal MIDI Packet format, each at a time after a frame.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn midi_event_list(face: *mut c_void, at: u32, list: *const MidiEventList) -> OsStatus {
    let take = |instance: &Instance| {
        if list.is_null() {
            return error::PARAMETER;
        }
        // SAFETY: the host's list, until this returns.
        let count = unsafe { (*list).num_packets };
        // SAFETY: as above.
        let mut next = unsafe { &raw const (*list).packet }.cast::<MidiEventPacket>();
        let mut result = abi::OK;
        for _ in 0..count {
            // SAFETY: there are as many packets as it says, one after another.
            let time = unsafe { (*next).time_stamp };
            // SAFETY: as above.
            let length = unsafe { (*next).word_count };
            // SAFETY: as above.
            let first = unsafe { &raw const (*next).words }.cast::<u32>();
            let length = usize::try_from(length).unwrap_or(0);
            // SAFETY: a packet has as many words as it says.
            let words = unsafe { core::slice::from_raw_parts(first, length) };
            let at = at.saturating_add(u32::try_from(time).unwrap_or(u32::MAX));
            for packet in words::packets(words) {
                let said = instance.unit.say(Word::Packet { at, packet });
                result = if result == abi::OK { said } else { result };
            }
            // SAFETY: the next packet begins where the words of this one end, if there is one.
            next = unsafe { first.add(length) }.cast();
        }
        result
    };
    // SAFETY: as above.
    unsafe { with(face, take) }
}

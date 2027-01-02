// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The instance as a component: its buses, whether it is active, and its state.

use core::ffi::{c_char, c_void};

use crate::abi::{self, BusInfo, FUnknown, IBStream, IComponentVtbl, RoutingInfo, Tresult};
use crate::instance::{COMPONENT, Instance, unknown};
use crate::parameters::CHANNELS;
use crate::stream;
use crate::text::units;

/// The component's table.
pub(crate) static TABLE: IComponentVtbl = IComponentVtbl {
    unknown: unknown::<COMPONENT>(),
    initialize: Some(initialize::<COMPONENT>),
    terminate: Some(terminate::<COMPONENT>),
    get_controller_class_id: Some(get_controller_class_id),
    set_io_mode: Some(set_io_mode),
    get_bus_count: Some(get_bus_count),
    get_bus_info: Some(get_bus_info),
    get_routing_info: Some(get_routing_info),
    activate_bus: Some(activate_bus),
    set_active: Some(set_active),
    set_state: Some(set_state),
    get_state: Some(get_state),
};

/// Main thread: the host is there, of whose own object the plugin asks nothing. A host that takes the
/// component and the controller for two may call this for each.
pub(crate) unsafe extern "system" fn initialize<const FACE: usize>(
    face: *mut c_void,
    context: *mut FUnknown,
) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<FACE>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: null, or the host's own.
    unsafe { instance.host.begin(context) };
    instance.begin();
    abi::OK
}

/// Main thread: the host goes, or is to come again.
pub(crate) unsafe extern "system" fn terminate<const FACE: usize>(face: *mut c_void) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<FACE>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: a null pointer, for no handler.
    unsafe { instance.host.meet(core::ptr::null_mut()) };
    // SAFETY: as above, for no host.
    unsafe { instance.host.begin(core::ptr::null_mut()) };
    abi::OK
}

/// Main thread: the controller is no object of its own, for which the host then asks the component.
unsafe extern "system" fn get_controller_class_id(_: *mut c_void, _: *mut c_char) -> Tresult {
    abi::NOT_IMPLEMENTED
}

/// Main thread: there is one way to use it.
unsafe extern "system" fn set_io_mode(_: *mut c_void, _: i32) -> Tresult {
    abi::NOT_IMPLEMENTED
}

/// Whether there is a bus of a kind and a direction at a place: one output of audio, one input of
/// events, and one output of them for the dumps that Keptone sends.
pub(crate) fn has_bus(media: i32, direction: i32, place: i32) -> bool {
    place == 0
        && matches!(
            (media, direction),
            (abi::AUDIO, abi::OUTPUT) | (abi::EVENT, abi::INPUT | abi::OUTPUT)
        )
}

/// Main thread: how many buses there are.
unsafe extern "system" fn get_bus_count(_: *mut c_void, media: i32, direction: i32) -> i32 {
    i32::from(has_bus(media, direction, 0))
}

/// Main thread: what one is.
unsafe extern "system" fn get_bus_info(
    face: *mut c_void,
    media: i32,
    direction: i32,
    place: i32,
    info: *mut BusInfo,
) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<COMPONENT>(face) };
    let Some(shape) = instance.and_then(|instance| instance.plugin.shape()) else {
        return abi::INTERNAL_ERROR;
    };
    if info.is_null() || !has_bus(media, direction, place) {
        return abi::INVALID_ARGUMENT;
    }
    let (name, channels) = match (media, direction) {
        (abi::AUDIO, _) => ("Output", shape.channels),
        (_, abi::INPUT) => ("Notes", CHANNELS),
        _ => ("Dumps", CHANNELS),
    };
    let bus = BusInfo {
        media_type: media,
        direction,
        channel_count: i32::from(channels),
        name: units(name),
        bus_type: abi::MAIN,
        flags: abi::DEFAULT_ACTIVE,
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(bus) };
    abi::OK
}

/// Main thread: every channel of the notes goes to the one output.
unsafe extern "system" fn get_routing_info(
    _: *mut c_void,
    input: *mut RoutingInfo,
    output: *mut RoutingInfo,
) -> Tresult {
    // SAFETY: null, or what the host asks of.
    let input = unsafe { input.as_ref() };
    let known = input.is_some_and(|input| has_bus(input.media_type, abi::INPUT, input.bus_index));
    if !known || output.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    let routed = RoutingInfo {
        media_type: abi::AUDIO,
        bus_index: 0,
        channel: -1,
    };
    // SAFETY: the host's room for it.
    unsafe { output.write(routed) };
    abi::OK
}

/// Main thread: whether the host uses a bus, which the blocks say themselves.
unsafe extern "system" fn activate_bus(_: *mut c_void, media: i32, direction: i32, place: i32, _: u8) -> Tresult {
    if has_bus(media, direction, place) {
        abi::OK
    } else {
        abi::INVALID_ARGUMENT
    }
}

/// Main thread: prepares the engine, or takes it down.
unsafe extern "system" fn set_active(face: *mut c_void, active: u8) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<COMPONENT>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    if active == 0 {
        instance.deactivate()
    } else {
        instance.activate()
    }
}

/// Main thread: takes a state from a stream.
unsafe extern "system" fn set_state(face: *mut c_void, from: *mut IBStream) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<COMPONENT>(face) };
    // SAFETY: the host's stream, until this returns.
    let text = unsafe { stream::read(from) };
    let (Some(instance), Some(text)) = (instance, text) else {
        return abi::INVALID_ARGUMENT;
    };
    instance.load(&text)
}

/// Main thread: writes the state into a stream.
unsafe extern "system" fn get_state(face: *mut c_void, to: *mut IBStream) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<COMPONENT>(face) };
    let Some(state) = instance.and_then(|instance| instance.plugin.save()) else {
        return abi::INTERNAL_ERROR;
    };
    // SAFETY: the host's stream, until this returns.
    if unsafe { stream::write(to, state.as_bytes()) } {
        abi::OK
    } else {
        abi::INTERNAL_ERROR
    }
}

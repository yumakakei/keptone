// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Which parameter each of MIDI's controllers is, and which expressions a note has
//! (docs/DESIGN.md §7.2, §7.3).

use core::ffi::c_void;

use keptone_host::io::{Expression, Moved};
use keptone_host::text::{leading_number, number};
use keptone_math::MinMax;

use crate::abi::{
    self, BusDirections, Char16, IMidiMapping2Vtbl, IMidiMappingVtbl, INoteExpressionControllerVtbl,
    INoteExpressionPhysicalUIMappingVtbl, Midi1ControllerParamIdAssignment, Midi1ControllerParamIdAssignmentList,
    Midi2Controller, Midi2ControllerParamIdAssignment, Midi2ControllerParamIdAssignmentList, NoteExpressionTypeInfo,
    NoteExpressionValueDescription, PhysicalUIMapList, Tresult,
};
use crate::events::{self, PRESSURE_TYPE};
use crate::instance::{EXPRESSIONS, FINGERS, MAPPING, MAPPING2, unknown};
use crate::parameters::{CHANNELS, REGISTERS, Target};
use crate::text::{read, units, write};

/// The table of the controllers of MIDI 1.0's.
pub(crate) static TABLE: IMidiMappingVtbl = IMidiMappingVtbl {
    unknown: unknown::<MAPPING>(),
    get_midi_controller_assignment: Some(get_midi_controller_assignment),
};

/// The table of those of either protocol's.
pub(crate) static TABLE2: IMidiMapping2Vtbl = IMidiMapping2Vtbl {
    unknown: unknown::<MAPPING2>(),
    get_num_midi2_controller_assignments: Some(get_num_midi2_controller_assignments),
    get_midi2_controller_assignments: Some(get_midi2_controller_assignments),
    get_num_midi1_controller_assignments: Some(get_num_midi1_controller_assignments),
    get_midi1_controller_assignments: Some(get_midi1_controller_assignments),
};

/// The table of the expressions of notes.
pub(crate) static EXPRESSIONS_TABLE: INoteExpressionControllerVtbl = INoteExpressionControllerVtbl {
    unknown: unknown::<EXPRESSIONS>(),
    get_note_expression_count: Some(get_note_expression_count),
    get_note_expression_info: Some(get_note_expression_info),
    get_note_expression_string_by_value: Some(get_note_expression_string_by_value),
    get_note_expression_value_by_string: Some(get_note_expression_value_by_string),
};

/// The table of which of them a finger on a key moves.
pub(crate) static FINGERS_TABLE: INoteExpressionPhysicalUIMappingVtbl = INoteExpressionPhysicalUIMappingVtbl {
    unknown: unknown::<FINGERS>(),
    get_physical_ui_mapping: Some(get_physical_ui_mapping),
};

/// The controllers of a channel's that MIDI 1.0 has: the numbered ones, its pressure and its bend.
const CONTROLLERS: u8 = 130;

/// What of a channel a controller of MIDI 1.0's moves, by the number that VST3 gives it.
fn moved(controller: i16) -> Option<Moved> {
    match controller {
        abi::AFTER_TOUCH => Some(Moved::Pressure),
        abi::PITCH_BEND => Some(Moved::Bend),
        _ => u8::try_from(controller)
            .ok()
            .filter(|&number| number < 128)
            .map(Moved::Controller),
    }
}

/// Main thread: the parameter of a controller of a channel's.
unsafe extern "system" fn get_midi_controller_assignment(
    _: *mut c_void,
    bus: i32,
    channel: i16,
    controller: i16,
    id: *mut u32,
) -> Tresult {
    let channel = u8::try_from(channel).ok().filter(|&channel| channel < CHANNELS);
    let (Some(channel), Some(moved)) = (channel, moved(controller)) else {
        return abi::FALSE;
    };
    if bus != 0 || id.is_null() {
        return abi::FALSE;
    }
    // SAFETY: the host's room for it.
    unsafe { id.write(Target::Moved(channel, moved).id()) };
    abi::OK
}

/// Writes what there is into a host's room for so many, as far as it reaches.
///
/// # Safety
///
/// The pointer is null, or one to room for so many.
unsafe fn fill<T>(room: *mut T, count: u32, all: impl Iterator<Item = T>) -> Tresult {
    if room.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    for (place, one) in all.take(usize::try_from(count).unwrap_or(usize::MAX)).enumerate() {
        // SAFETY: the caller's: the place lies in the room.
        let to = unsafe { room.add(place) };
        // SAFETY: as above.
        unsafe { to.write(one) };
    }
    abi::OK
}

/// Main thread: how many of MIDI 2.0's own controllers have a parameter, of those that come in.
unsafe extern "system" fn get_num_midi2_controller_assignments(_: *mut c_void, direction: BusDirections) -> u32 {
    if direction.0 == abi::INPUT {
        u32::try_from(REGISTERS.len()).unwrap_or(0) * u32::from(CHANNELS)
    } else {
        0
    }
}

/// Main thread: which: the registered ones that Keptone knows, of the first bank.
unsafe extern "system" fn get_midi2_controller_assignments(
    _: *mut c_void,
    direction: BusDirections,
    list: *const Midi2ControllerParamIdAssignmentList,
) -> Tresult {
    // SAFETY: null, or the host's room.
    let Some(list) = (unsafe { list.as_ref() }).filter(|_| direction.0 == abi::INPUT) else {
        return abi::FALSE;
    };
    let all = (0..CHANNELS).flat_map(|channel| REGISTERS.map(|number| (channel, number)));
    let assignments = all.map(|(channel, number)| Midi2ControllerParamIdAssignment {
        p_id: Target::Moved(channel, Moved::Registered(number)).id(),
        bus_index: 0,
        channel,
        controller: Midi2Controller {
            byte1: abi::REGISTERED,
            byte2: number,
        },
    });
    // SAFETY: the host's room for as many as it says.
    unsafe { fill(list.map, list.count, assignments) }
}

/// Main thread: how many of MIDI 1.0's have one.
unsafe extern "system" fn get_num_midi1_controller_assignments(_: *mut c_void, direction: BusDirections) -> u32 {
    if direction.0 == abi::INPUT {
        u32::from(CHANNELS) * u32::from(CONTROLLERS)
    } else {
        0
    }
}

/// Main thread: which.
unsafe extern "system" fn get_midi1_controller_assignments(
    _: *mut c_void,
    direction: BusDirections,
    list: *const Midi1ControllerParamIdAssignmentList,
) -> Tresult {
    // SAFETY: null, or the host's room.
    let Some(list) = (unsafe { list.as_ref() }).filter(|_| direction.0 == abi::INPUT) else {
        return abi::FALSE;
    };
    let all = (0..CHANNELS).flat_map(|channel| {
        let numbers = (0..CONTROLLERS).map(i16::from);
        numbers.filter_map(move |number| Some((channel, number, moved(number)?)))
    });
    let assignments = all.map(|(channel, controller, moved)| Midi1ControllerParamIdAssignment {
        p_id: Target::Moved(channel, moved).id(),
        bus_index: 0,
        channel,
        controller,
    });
    // SAFETY: the host's room for as many as it says.
    unsafe { fill(list.map, list.count, assignments) }
}

/// Whether there is a channel of a bus of events.
fn has_channel(bus: i32, channel: i16) -> bool {
    bus == 0 && (0..i16::from(CHANNELS)).contains(&channel)
}

/// Main thread: how many expressions the notes of a channel have.
unsafe extern "system" fn get_note_expression_count(_: *mut c_void, bus: i32, channel: i16) -> i32 {
    if has_channel(bus, channel) {
        i32::try_from(events::EXPRESSIONS.len()).unwrap_or(0)
    } else {
        0
    }
}

/// Main thread: what the one at a place is.
unsafe extern "system" fn get_note_expression_info(
    _: *mut c_void,
    bus: i32,
    channel: i16,
    place: i32,
    info: *mut NoteExpressionTypeInfo,
) -> Tresult {
    let place = usize::try_from(place).ok().filter(|_| has_channel(bus, channel));
    let Some(&(expression, type_id, name)) = place.and_then(|place| events::EXPRESSIONS.get(place)) else {
        return abi::INVALID_ARGUMENT;
    };
    if info.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    // Where a note is that nothing has moved.
    let (default_value, unit, flags) = match expression {
        Expression::Volume => (0.25, "dB", 0),
        Expression::Tuning => (0.5, "semitones", abi::IS_BIPOLAR),
        _ => (0.0, "", 0),
    };
    let described = NoteExpressionTypeInfo {
        type_id,
        title: units(name),
        short_title: units(name),
        units: units(unit),
        unit_id: -1,
        value_desc: NoteExpressionValueDescription {
            default_value,
            minimum: 0.0,
            maximum: 1.0,
            step_count: 0,
        },
        associated_parameter_id: abi::NO_PARAMETER,
        flags,
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(described) };
    abi::OK
}

/// Main thread: the text of a value: a volume's in decibels, a tuning's in semitones, and any other's
/// from 0 to 1.
unsafe extern "system" fn get_note_expression_string_by_value(
    _: *mut c_void,
    bus: i32,
    channel: i16,
    type_id: u32,
    value: f64,
    text: *mut Char16,
) -> Tresult {
    let expression = events::expression(type_id).filter(|_| has_channel(bus, channel) && value.is_finite());
    let Some(expression) = expression else {
        return abi::INVALID_ARGUMENT;
    };
    let value = events::expressed(expression, value.clamp(0.0, 1.0));
    let shown = if expression == Expression::Volume {
        number(DECIBELS * keptone_math::log2(value))
    } else {
        number(value)
    };
    // SAFETY: the host's room for 128 units.
    if unsafe { write(&shown, text) } {
        abi::OK
    } else {
        abi::INVALID_ARGUMENT
    }
}

/// The decibels of a factor of 2, 20·log₁₀ 2.
const DECIBELS: f64 = 20.0 * core::f64::consts::LOG10_2;

/// Main thread: the value of a text.
unsafe extern "system" fn get_note_expression_value_by_string(
    _: *mut c_void,
    bus: i32,
    channel: i16,
    type_id: u32,
    text: *const Char16,
    value: *mut f64,
) -> Tresult {
    let expression = events::expression(type_id).filter(|_| has_channel(bus, channel) && !value.is_null());
    let Some(expression) = expression else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: the host's text, which ends.
    let Some(text) = (unsafe { read(text) }) else {
        return abi::INVALID_ARGUMENT;
    };
    let Some(given) = leading_number(&text).or_else(|| text.contains("inf").then_some(f64::NEG_INFINITY)) else {
        return abi::FALSE;
    };
    let normalized = match expression {
        Expression::Volume => keptone_math::exp2(given / DECIBELS) / 4.0,
        Expression::Tuning => given / 240.0 + 0.5,
        _ => given,
    };
    // SAFETY: the host's room for it.
    unsafe { value.write(normalized.at_least(0.0).at_most(1.0)) };
    abi::OK
}

/// Main thread: what the way of a finger across its key, along it and into it moves.
unsafe extern "system" fn get_physical_ui_mapping(
    _: *mut c_void,
    bus: i32,
    channel: i16,
    list: *mut PhysicalUIMapList,
) -> Tresult {
    // SAFETY: null, or the host's, in which it says which movements it knows.
    let Some(list) = (unsafe { list.as_ref() }).filter(|_| has_channel(bus, channel)) else {
        return abi::INVALID_ARGUMENT;
    };
    if list.map.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    for place in 0..usize::try_from(list.count).unwrap_or(0) {
        // SAFETY: the host's list has so many.
        let map = unsafe { list.map.add(place) };
        // SAFETY: as above.
        let Some(map) = (unsafe { map.as_mut() }) else {
            continue;
        };
        map.note_expression_type_id = match map.physical_ui_type_id {
            abi::X_MOVEMENT => abi::TUNING_TYPE,
            abi::Y_MOVEMENT => abi::BRIGHTNESS_TYPE,
            abi::PRESSURE => PRESSURE_TYPE,
            _ => abi::INVALID_TYPE,
        };
    }
    abi::OK
}

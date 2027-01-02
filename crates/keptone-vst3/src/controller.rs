// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The instance as a controller: its parameters, the units under which a host shows them, and the
//! programs of the channels (docs/DESIGN.md §7.2, §7.4).

use core::ffi::{CStr, c_char, c_void};

use crate::abi::{
    self, Char16, IBStream, IComponentHandler, IEditControllerVtbl, IPlugView, IUnitInfoVtbl, ParameterInfo,
    ProgramListInfo, Tresult, UnitInfo,
};
use crate::component::{has_bus, initialize, terminate};
use crate::instance::{CONTROLLER, Instance, UNITS, unknown};
use crate::parameters::{CHANNELS, PROGRAMS, Target};
use crate::text::{read, units, write};
use crate::{units, view};

/// The controller's table.
pub(crate) static TABLE: IEditControllerVtbl = IEditControllerVtbl {
    unknown: unknown::<CONTROLLER>(),
    initialize: Some(initialize::<CONTROLLER>),
    terminate: Some(terminate::<CONTROLLER>),
    set_component_state: Some(set_component_state),
    set_state: Some(set_state),
    get_state: Some(get_state),
    get_parameter_count: Some(get_parameter_count),
    get_parameter_info: Some(get_parameter_info),
    get_param_string_by_value: Some(get_param_string_by_value),
    get_param_value_by_string: Some(get_param_value_by_string),
    normalized_param_to_plain: Some(normalized_param_to_plain),
    plain_param_to_normalized: Some(plain_param_to_normalized),
    get_param_normalized: Some(get_param_normalized),
    set_param_normalized: Some(set_param_normalized),
    set_component_handler: Some(set_component_handler),
    create_view: Some(create_view),
};

/// The table of the units and the programs.
pub(crate) static UNITS_TABLE: IUnitInfoVtbl = IUnitInfoVtbl {
    unknown: unknown::<UNITS>(),
    get_unit_count: Some(get_unit_count),
    get_unit_info: Some(get_unit_info),
    get_program_list_count: Some(get_program_list_count),
    get_program_list_info: Some(get_program_list_info),
    get_program_name: Some(get_program_name),
    get_program_info: Some(get_program_info),
    has_program_pitch_names: Some(has_program_pitch_names),
    get_program_pitch_name: Some(get_program_pitch_name),
    get_selected_unit: Some(get_selected_unit),
    select_unit: Some(select_unit),
    get_unit_by_bus: Some(get_unit_by_bus),
    set_unit_program_data: Some(set_unit_program_data),
};

/// Main thread: the component has taken its state, which is the controller's as well.
unsafe extern "system" fn set_component_state(_: *mut c_void, _: *mut IBStream) -> Tresult {
    abi::OK
}

/// Main thread: the controller has none of its own.
unsafe extern "system" fn set_state(_: *mut c_void, _: *mut IBStream) -> Tresult {
    abi::OK
}

/// Main thread: as above.
unsafe extern "system" fn get_state(_: *mut c_void, _: *mut IBStream) -> Tresult {
    abi::OK
}

/// A parameter of an instance, by its identifier.
///
/// # Safety
///
/// The pointer is null, or that of an instance's controller.
unsafe fn target<'a>(face: *mut c_void, id: u32) -> Option<(&'a Instance, Target)> {
    // SAFETY: the caller's.
    let instance = unsafe { Instance::of::<CONTROLLER>(face) }?;
    Some((instance, Target::of(id, instance.extent())?))
}

/// Main thread: how many parameters there are.
unsafe extern "system" fn get_parameter_count(face: *mut c_void) -> i32 {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<CONTROLLER>(face) };
    let count = instance.map_or(0, |instance| Target::count(instance.extent()));
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// Main thread: what the one at a place is.
unsafe extern "system" fn get_parameter_info(face: *mut c_void, place: i32, info: *mut ParameterInfo) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<CONTROLLER>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    let target = usize::try_from(place).ok();
    let target = target.and_then(|place| Target::at(place, instance.extent()));
    let Some(target) = target.filter(|_| !info.is_null()) else {
        return abi::INVALID_ARGUMENT;
    };
    let there = match target {
        Target::Own(parameter) => instance.plugin.value(parameter).is_some(),
        _ => true,
    };
    let title = units(&target.name());
    let described = ParameterInfo {
        id: target.id(),
        title,
        short_title: title,
        // A value's text says it.
        units: units(""),
        step_count: target.steps(),
        default_normalized_value: target.initial(),
        unit_id: units::of(target),
        flags: target.flags(there),
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(described) };
    abi::OK
}

/// The name of a program of a channel's, by its place among them.
fn program_name(instance: &Instance, channel: u8, program: u8) -> String {
    let name = instance.plugin.program_name(channel, program);
    name.unwrap_or_else(|| "(empty)".to_owned())
}

/// Main thread: the text of a normalized value, a program's with its name after its number.
unsafe extern "system" fn get_param_string_by_value(
    face: *mut c_void,
    id: u32,
    value: f64,
    text: *mut Char16,
) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some((instance, target)) = (unsafe { target(face, id) }).filter(|_| value.is_finite()) else {
        return abi::INVALID_ARGUMENT;
    };
    let mut shown = target.text(value);
    if let Target::Program(channel) = target
        && let Some(program) = target.program(value)
    {
        shown = format!("{shown}: {}", program_name(instance, channel, program));
    }
    // SAFETY: the host's room for 128 units.
    if unsafe { write(&shown, text) } {
        abi::OK
    } else {
        abi::INVALID_ARGUMENT
    }
}

/// Main thread: the normalized value of a text.
unsafe extern "system" fn get_param_value_by_string(
    face: *mut c_void,
    id: u32,
    text: *mut Char16,
    value: *mut f64,
) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let target = unsafe { target(face, id) };
    // SAFETY: the host's text, which ends.
    let text = unsafe { read(text) };
    let (Some((_, target)), Some(text)) = (target, text) else {
        return abi::INVALID_ARGUMENT;
    };
    let Some(given) = target.value_of(&text).filter(|_| !value.is_null()) else {
        return abi::FALSE;
    };
    // SAFETY: the host's room for it.
    unsafe { value.write(given) };
    abi::OK
}

/// Main thread: the value on the parameter's scale of a normalized one.
unsafe extern "system" fn normalized_param_to_plain(face: *mut c_void, id: u32, value: f64) -> f64 {
    // SAFETY: the host gives back what it was given.
    let target = unsafe { target(face, id) };
    target.map_or(0.0, |(_, target)| target.plain(value))
}

/// Main thread: the normalized value of one on its scale.
unsafe extern "system" fn plain_param_to_normalized(face: *mut c_void, id: u32, value: f64) -> f64 {
    // SAFETY: the host gives back what it was given.
    let target = unsafe { target(face, id) };
    target.map_or(0.0, |(_, target)| target.normalized(value))
}

/// Main thread: a parameter's normalized value.
unsafe extern "system" fn get_param_normalized(face: *mut c_void, id: u32) -> f64 {
    // SAFETY: the host gives back what it was given.
    let target = unsafe { target(face, id) };
    target.map_or(0.0, |(instance, target)| instance.value(target))
}

/// Main thread: the host's word for one, and for what the processor has changed.
unsafe extern "system" fn set_param_normalized(face: *mut c_void, id: u32, value: f64) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let target = unsafe { target(face, id) }.filter(|_| value.is_finite());
    target.map_or(abi::INVALID_ARGUMENT, |(instance, target)| instance.show(target, value))
}

/// Main thread: what the host is told by of what has changed.
unsafe extern "system" fn set_component_handler(face: *mut c_void, handler: *mut IComponentHandler) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<CONTROLLER>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: null, or the host's own.
    unsafe { instance.host.meet(handler) };
    abi::OK
}

/// Main thread: the editor.
unsafe extern "system" fn create_view(face: *mut c_void, name: *const c_char) -> *mut IPlugView {
    // SAFETY: a name of the host's.
    if name.is_null() || unsafe { CStr::from_ptr(name) } != abi::EDITOR {
        return core::ptr::null_mut();
    }
    // SAFETY: the host gives back what it was given.
    unsafe { view::create(face) }
}

/// Main thread: how many units there are.
unsafe extern "system" fn get_unit_count(face: *mut c_void) -> i32 {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<UNITS>(face) };
    let count = instance.map_or(0, |instance| units::count(instance.extent()));
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// Main thread: what the one at a place is.
unsafe extern "system" fn get_unit_info(face: *mut c_void, place: i32, info: *mut UnitInfo) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<UNITS>(face) };
    let place = usize::try_from(place).ok();
    let unit = instance.zip(place);
    let unit = unit.and_then(|(instance, place)| units::at(place, instance.extent()));
    let Some(unit) = unit.filter(|_| !info.is_null()) else {
        return abi::INVALID_ARGUMENT;
    };
    let described = UnitInfo {
        id: unit.id,
        parent_unit_id: unit.parent,
        name: units(&unit.name),
        program_list_id: unit.programs.map_or(abi::NO_PROGRAM_LIST, i32::from),
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(described) };
    abi::OK
}

/// Main thread: each channel has a list of programs, whose identifier is the channel.
unsafe extern "system" fn get_program_list_count(_: *mut c_void) -> i32 {
    i32::from(CHANNELS)
}

/// The channel of a list and, where it is one, the program at a place of it.
fn listed(list: i32, place: i32) -> Option<(u8, u8)> {
    let channel = u8::try_from(list).ok().filter(|&channel| channel < CHANNELS)?;
    let program = u8::try_from(place).ok().filter(|&program| program < PROGRAMS)?;
    Some((channel, program))
}

/// Main thread: what the list at a place is.
unsafe extern "system" fn get_program_list_info(_: *mut c_void, place: i32, info: *mut ProgramListInfo) -> Tresult {
    let Some((channel, _)) = listed(place, 0).filter(|_| !info.is_null()) else {
        return abi::INVALID_ARGUMENT;
    };
    let described = ProgramListInfo {
        id: i32::from(channel),
        name: units(&format!("Channel {} programs", channel + 1)),
        program_count: i32::from(PROGRAMS),
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(described) };
    abi::OK
}

/// Main thread: the name of a program of a list's, in the bank that its channel has.
unsafe extern "system" fn get_program_name(face: *mut c_void, list: i32, place: i32, name: *mut Char16) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<UNITS>(face) };
    let Some((instance, (channel, program))) = instance.zip(listed(list, place)) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: the host's room for 128 units.
    if unsafe { write(&program_name(instance, channel, program), name) } {
        abi::OK
    } else {
        abi::INVALID_ARGUMENT
    }
}

/// Main thread: there is nothing else to say of a program.
unsafe extern "system" fn get_program_info(
    _: *mut c_void,
    _: i32,
    _: i32,
    _: *const c_char,
    _: *mut Char16,
) -> Tresult {
    abi::FALSE
}

/// Main thread: no program has names for its keys.
unsafe extern "system" fn has_program_pitch_names(_: *mut c_void, _: i32, _: i32) -> Tresult {
    abi::FALSE
}

/// Main thread: as above.
unsafe extern "system" fn get_program_pitch_name(_: *mut c_void, _: i32, _: i32, _: i16, _: *mut Char16) -> Tresult {
    abi::FALSE
}

/// Main thread: the unit in which all others are, since there is no view in which to choose another.
unsafe extern "system" fn get_selected_unit(_: *mut c_void) -> i32 {
    abi::ROOT_UNIT
}

/// Main thread: which one the user has chosen in the host makes no difference here.
unsafe extern "system" fn select_unit(_: *mut c_void, _: i32) -> Tresult {
    abi::OK
}

/// Main thread: the unit to which a channel of a bus belongs, by which a host finds the parameter of
/// its programs.
unsafe extern "system" fn get_unit_by_bus(
    _: *mut c_void,
    media: i32,
    direction: i32,
    place: i32,
    channel: i32,
    unit: *mut i32,
) -> Tresult {
    if unit.is_null() || !has_bus(media, direction, place) {
        return abi::INVALID_ARGUMENT;
    }
    let of = match u8::try_from(channel) {
        Ok(channel) if (media, direction) == (abi::EVENT, abi::INPUT) && channel < CHANNELS => {
            units::of_channel(channel)
        }
        _ => abi::ROOT_UNIT,
    };
    // SAFETY: the host's room for it.
    unsafe { unit.write(of) };
    abi::OK
}

/// Main thread: the data of a unit's program are the component's state.
unsafe extern "system" fn set_unit_program_data(_: *mut c_void, _: i32, _: i32, _: *mut IBStream) -> Tresult {
    abi::FALSE
}

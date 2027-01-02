// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The extensions: the parameters, the state, the ports, the latency, the tail and the voices
//! (docs/DESIGN.md §7.1, §7.4), and the editor, which `gui` has.

use core::ffi::{CStr, c_char, c_void};
use core::ptr;

use keptone_host::parameters::Parameter;
use keptone_model::id::{Kind, ParameterId};

use crate::instance::Instance;
use crate::{abi, gui};

/// The table of an extension of the plugin's, null for one that it has not.
pub(crate) fn table(id: &CStr) -> *const c_void {
    let tables: [(&CStr, *const c_void); 8] = [
        (abi::EXT_PARAMS, (&raw const PARAMS).cast()),
        (abi::EXT_STATE, (&raw const STATE).cast()),
        (abi::EXT_NOTE_PORTS, (&raw const NOTE_PORTS).cast()),
        (abi::EXT_AUDIO_PORTS, (&raw const AUDIO_PORTS).cast()),
        (abi::EXT_LATENCY, (&raw const LATENCY).cast()),
        (abi::EXT_TAIL, (&raw const TAIL).cast()),
        (abi::EXT_VOICE_INFO, (&raw const VOICE_INFO).cast()),
        (abi::EXT_GUI, (&raw const gui::TABLE).cast()),
    ];
    let mut tables = tables.into_iter();
    let found = tables.find_map(|(name, table)| (name == id).then_some(table));
    found.or_else(|| gui::draft(id)).unwrap_or(ptr::null())
}

static PARAMS: abi::PluginParams = abi::PluginParams {
    count: Some(params_count),
    get_info: Some(params_get_info),
    get_value: Some(params_get_value),
    value_to_text: Some(params_value_to_text),
    text_to_value: Some(params_text_to_value),
    flush: Some(params_flush),
};

static STATE: abi::PluginState = abi::PluginState {
    save: Some(state_save),
    load: Some(state_load),
};

static NOTE_PORTS: abi::PluginNotePorts = abi::PluginNotePorts {
    count: Some(note_ports_count),
    get: Some(note_ports_get),
};

static AUDIO_PORTS: abi::PluginAudioPorts = abi::PluginAudioPorts {
    count: Some(audio_ports_count),
    get: Some(audio_ports_get),
};

static LATENCY: abi::PluginLatency = abi::PluginLatency { get: Some(latency_get) };

static TAIL: abi::PluginTail = abi::PluginTail { get: Some(tail_get) };

static VOICE_INFO: abi::PluginVoiceInfo = abi::PluginVoiceInfo {
    get: Some(voice_info_get),
};

/// A text into the bytes that a host has for it, cut between two characters where it is longer,
/// 0 in the rest; nothing where there is no byte for the 0 that ends it.
fn write_text(text: &str, room: &mut [c_char]) {
    let Some(most) = room.len().checked_sub(1) else {
        return;
    };
    let text = &text[..text.floor_char_boundary(most)];
    room.fill(0);
    for (to, byte) in room.iter_mut().zip(text.bytes()) {
        *to = c_char::from_ne_bytes([byte]);
    }
}

/// An array of a structure's for a name.
fn named<const N: usize>(text: &str) -> [c_char; N] {
    let mut room = [0; N];
    write_text(text, &mut room);
    room
}

/// Main thread: how many parameters there are.
unsafe extern "C" fn params_count(plugin: *const abi::Plugin) -> u32 {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let Some((instance, shape)) = instance.and_then(|instance| Some((instance, instance.shape()?))) else {
        return 0;
    };
    instance.seen(&shape);
    u32::try_from(Parameter::count(shape.extent)).unwrap_or(u32::MAX)
}

/// Main thread: what the parameter at a place is.
unsafe extern "C" fn params_get_info(plugin: *const abi::Plugin, place: u32, info: *mut abi::ParamInfo) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let Some((instance, shape)) = instance.and_then(|instance| Some((instance, instance.shape()?))) else {
        return false;
    };
    let place = usize::try_from(place).unwrap_or(usize::MAX);
    let Some(parameter) = Parameter::at(place, shape.extent).filter(|_| !info.is_null()) else {
        return false;
    };
    let mut flags = abi::PARAM_IS_AUTOMATABLE;
    if parameter.is_number() {
        flags |= abi::PARAM_IS_MODULATABLE;
    } else {
        flags |= abi::PARAM_IS_STEPPED;
    }
    if parameter.is_modulated_by_notes(shape.lfo_per_voice) {
        flags |= abi::PARAM_IS_MODULATABLE_PER_NOTE_ID
            | abi::PARAM_IS_MODULATABLE_PER_KEY
            | abi::PARAM_IS_MODULATABLE_PER_CHANNEL
            | abi::PARAM_IS_MODULATABLE_PER_PORT;
    }
    if matches!(parameter.kind(), Kind::Choice(_) | Kind::Switch) {
        flags |= abi::PARAM_IS_ENUM;
    }
    if instance.plugin.value(parameter).is_none() {
        // A supplement's, of a patch that has none.
        flags |= abi::PARAM_IS_HIDDEN;
    }
    let (min_value, max_value) = parameter.range();
    let described = abi::ParamInfo {
        id: parameter.id().bits(),
        flags,
        cookie: ptr::null_mut(),
        name: named(&parameter.name()),
        module: named(&parameter.path()),
        min_value,
        max_value,
        default_value: parameter.initial(),
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(described) };
    true
}

/// The parameter of an identifier, of those that an instance has.
fn parameter(instance: &Instance, id: u32) -> Option<Parameter> {
    Parameter::of(ParameterId::from_bits(id)?, instance.shape()?.extent)
}

/// Main thread: a parameter's value.
unsafe extern "C" fn params_get_value(plugin: *const abi::Plugin, id: u32, value: *mut f64) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let Some((instance, parameter)) = instance.and_then(|instance| Some((instance, parameter(instance, id)?))) else {
        return false;
    };
    if value.is_null() {
        return false;
    }
    let held = instance.plugin.value(parameter);
    let shown = held.map_or(parameter.range().0, |held| parameter.shown(held));
    // SAFETY: the host's room for it.
    unsafe { value.write(shown) };
    true
}

/// Main thread: the text of a parameter's value.
unsafe extern "C" fn params_value_to_text(
    plugin: *const abi::Plugin,
    id: u32,
    value: f64,
    text: *mut c_char,
    room: u32,
) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let (Some(parameter), Ok(room)) = (
        instance.and_then(|instance| parameter(instance, id)),
        usize::try_from(room),
    ) else {
        return false;
    };
    if text.is_null() || room == 0 || !value.is_finite() {
        return false;
    }
    // SAFETY: the host's room for so many bytes.
    let text = unsafe { core::slice::from_raw_parts_mut(text, room) };
    write_text(&parameter.text(value), text);
    true
}

/// Main thread: the value of a text.
unsafe extern "C" fn params_text_to_value(
    plugin: *const abi::Plugin,
    id: u32,
    text: *const c_char,
    value: *mut f64,
) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let Some(parameter) = instance.and_then(|instance| parameter(instance, id)) else {
        return false;
    };
    if text.is_null() || value.is_null() {
        return false;
    }
    // SAFETY: the host's string, which ends.
    let text = unsafe { CStr::from_ptr(text) };
    let Some(given) = text.to_str().ok().and_then(|text| parameter.value_of(text)) else {
        return false;
    };
    // SAFETY: the host's room for it.
    unsafe { value.write(given) };
    true
}

/// Audio thread while the plugin is active, and else the main one: the parameters' events, where
/// no block is rendered. What goes back is what a user has moved in the editor, and nothing of what
/// the host itself has.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn params_flush(
    plugin: *const abi::Plugin,
    events: *const abi::InputEvents,
    sent: *const abi::OutputEvents,
) {
    // SAFETY: the host gives back what it was given.
    if let Some(instance) = unsafe { Instance::of(plugin) } {
        // SAFETY: the host's events, and its list for others, until this returns.
        unsafe { instance.flush(events, sent) };
    }
}

/// Main thread: writes the state, in as many pieces as the host takes.
unsafe extern "C" fn state_save(plugin: *const abi::Plugin, stream: *const abi::OutputStream) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    // SAFETY: the host's stream, until this returns.
    let table = unsafe { stream.as_ref() };
    let (Some(instance), Some(write)) = (instance, table.and_then(|table| table.write)) else {
        return false;
    };
    let Some(state) = instance.plugin.save() else {
        return false;
    };
    let mut rest = state.as_bytes();
    while !rest.is_empty() {
        let count = u64::try_from(rest.len()).unwrap_or(u64::MAX);
        // SAFETY: the host's stream, and so many bytes.
        let written = unsafe { write(stream, rest.as_ptr().cast(), count) };
        // None written is no end that a stream has, and would be tried for ever.
        match usize::try_from(written).ok().filter(|&written| written > 0) {
            Some(written) => rest = rest.get(written..).unwrap_or(&[]),
            None => return false,
        }
    }
    true
}

/// Main thread: reads a state to the stream's end, and takes it.
unsafe extern "C" fn state_load(plugin: *const abi::Plugin, stream: *const abi::InputStream) -> bool {
    /// How many bytes are asked for at once.
    const PIECE: usize = 1 << 16;
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    // SAFETY: the host's stream, until this returns.
    let table = unsafe { stream.as_ref() };
    let (Some(instance), Some(read)) = (instance, table.and_then(|table| table.read)) else {
        return false;
    };
    let (mut text, mut piece) = (Vec::new(), vec![0_u8; PIECE]);
    loop {
        let count = u64::try_from(piece.len()).unwrap_or(u64::MAX);
        // SAFETY: the host's stream, and room for so many bytes.
        let taken = unsafe { read(stream, piece.as_mut_ptr().cast(), count) };
        let Some(taken) = usize::try_from(taken).ok().and_then(|taken| piece.get(..taken)) else {
            return false;
        };
        if taken.is_empty() {
            return instance.load(&text);
        }
        if text.try_reserve(taken.len()).is_err() {
            return false;
        }
        text.extend_from_slice(taken);
    }
}

/// Main thread: one port of notes for what comes, and one for the dumps that Keptone sends.
unsafe extern "C" fn note_ports_count(_: *const abi::Plugin, _: bool) -> u32 {
    1
}

/// Main thread: what a port of notes is.
unsafe extern "C" fn note_ports_get(
    _: *const abi::Plugin,
    place: u32,
    is_input: bool,
    info: *mut abi::NotePortInfo,
) -> bool {
    if place != 0 || info.is_null() {
        return false;
    }
    let port = if is_input {
        abi::NotePortInfo {
            id: 0,
            supported_dialects: abi::NOTE_DIALECT_CLAP
                | abi::NOTE_DIALECT_MIDI
                | abi::NOTE_DIALECT_MIDI_MPE
                | abi::NOTE_DIALECT_MIDI2,
            preferred_dialect: abi::NOTE_DIALECT_CLAP,
            name: named("Notes"),
        }
    } else {
        abi::NotePortInfo {
            id: 0,
            supported_dialects: abi::NOTE_DIALECT_MIDI,
            preferred_dialect: abi::NOTE_DIALECT_MIDI,
            name: named("Dumps"),
        }
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(port) };
    true
}

/// Main thread: one output, and no input.
unsafe extern "C" fn audio_ports_count(_: *const abi::Plugin, is_input: bool) -> u32 {
    u32::from(!is_input)
}

/// Main thread: what the output is.
unsafe extern "C" fn audio_ports_get(
    plugin: *const abi::Plugin,
    place: u32,
    is_input: bool,
    info: *mut abi::AudioPortInfo,
) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let Some((instance, shape)) = instance.and_then(|instance| Some((instance, instance.shape()?))) else {
        return false;
    };
    if is_input || place != 0 || info.is_null() {
        return false;
    }
    instance.seen(&shape);
    let port_type = if shape.channels == 1 {
        abi::PORT_MONO
    } else {
        abi::PORT_STEREO
    };
    let port = abi::AudioPortInfo {
        id: 0,
        name: named("Output"),
        flags: abi::AUDIO_PORT_IS_MAIN | abi::AUDIO_PORT_SUPPORTS_64BITS | abi::AUDIO_PORT_PREFERS_64BITS,
        channel_count: u32::from(shape.channels),
        port_type: port_type.as_ptr(),
        in_place_pair: abi::INVALID_ID,
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(port) };
    true
}

/// Main thread, while the plugin is active or being activated: the samples by which the output
/// comes late.
unsafe extern "C" fn latency_get(plugin: *const abi::Plugin) -> u32 {
    // SAFETY: the host gives back what it was given.
    unsafe { Instance::of(plugin) }.map_or(0, Instance::latency)
}

/// Any thread: a note sounds on for as long as its patch says, or its pedal, and what `process`
/// gives back says when nothing does any longer.
unsafe extern "C" fn tail_get(_: *const abi::Plugin) -> u32 {
    abi::TAIL_INFINITE
}

/// Main thread, while the plugin is active: the voices, of which a key may sound several.
unsafe extern "C" fn voice_info_get(plugin: *const abi::Plugin, info: *mut abi::VoiceInfo) -> bool {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    let Some(voices) = instance.filter(|_| !info.is_null()).and_then(Instance::asked_voices) else {
        return false;
    };
    let voices = abi::VoiceInfo {
        voice_count: voices,
        voice_capacity: voices,
        flags: abi::VOICE_INFO_SUPPORTS_OVERLAPPING_NOTES,
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(voices) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_between_two_characters() {
        // Each of these characters takes three bytes, and a text one more for its end.
        for (text, room, expected) in [
            ("音色", 8, "音色"),
            ("音色", 7, "音色"),
            ("音色", 6, "音"),
            ("音色", 4, "音"),
            ("音色", 3, ""),
            ("ab", 2, "a"),
            ("ab", 1, ""),
        ] {
            let mut bytes = [c_char::from_ne_bytes([1]); 8];
            write_text(text, &mut bytes[..room]);
            let written: Vec<u8> = bytes[..room].iter().map(|byte| byte.to_ne_bytes()[0]).collect();
            let mut whole = expected.as_bytes().to_vec();
            whole.resize(room, 0);
            assert_eq!(written, whole, "{text} in {room}");
        }
        // No byte, no end.
        write_text("a", &mut []);
    }
}

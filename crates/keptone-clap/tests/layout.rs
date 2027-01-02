// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of `keptone_clap::abi` against CLAP's own headers, in `thirdparty/clap`
//! (`ci/clap.sh` fetches them; docs/DESIGN.md §7), by a program in C ([`declared`]): the layout and
//! the types of every structure and of every table of functions, and the value of every constant.

mod declared;

use core::ffi::CStr;
use core::mem::offset_of;
use std::fmt::Write as _;
use std::path::Path;

use declared::{C, pointer_to};
use keptone_clap::abi;

declared::named! {
    abi::EventTransport => "clap_event_transport_t",
}

declared::functions! { "C": (), (A), (A, B), (A, B, D), (A, B, D, E), (A, B, D, E, F) }

/// The assertions of a structure and of its fields, each by its name here and there.
macro_rules! structures {
    ($program:ident; $($rust:ident => $name:literal { $($field:ident $(= $there:literal)?),* $(,)? })*) => {
        $(
            impl C for abi::$rust {
                fn declare(declarator: &str, constant: bool) -> String {
                    declared::name($name, declarator, constant)
                }
            }
        )*
        /// Writes them all.
        fn structures($program: &mut String) {
            $(
                $program.push_str(&declared::sized::<abi::$rust>($name));
                $(
                    let there = [$($there,)? stringify!($field)][0];
                    $program.push_str(&declared::placed($name, there, offset_of!(abi::$rust, $field)));
                    let pointer = pointer_to(|structure: &abi::$rust| structure.$field);
                    $program.push_str(&declared::typed($name, there, &pointer));
                )*
            )*
        }
    };
}

structures! { program;
    Version => "clap_version_t" { major, minor, revision }
    PluginEntry => "clap_plugin_entry_t" { clap_version, init, deinit, get_factory }
    PluginFactory => "clap_plugin_factory_t" { get_plugin_count, get_plugin_descriptor, create_plugin }
    PluginDescriptor => "clap_plugin_descriptor_t" {
        clap_version, id, name, vendor, url, manual_url, support_url, version, description, features,
    }
    Plugin => "clap_plugin_t" {
        desc, plugin_data, init, destroy, activate, deactivate, start_processing, stop_processing, reset, process,
        get_extension, on_main_thread,
    }
    Host => "clap_host_t" {
        clap_version, host_data, name, vendor, url, version, get_extension, request_restart, request_process,
        request_callback,
    }
    InputStream => "clap_istream_t" { ctx, read }
    OutputStream => "clap_ostream_t" { ctx, write }
    AudioBuffer => "clap_audio_buffer_t" { data32, data64, channel_count, latency, constant_mask }
    Process => "clap_process_t" {
        steady_time, frames_count, transport, audio_inputs, audio_outputs, audio_inputs_count, audio_outputs_count,
        in_events, out_events,
    }
    InputEvents => "clap_input_events_t" { ctx, size, get }
    OutputEvents => "clap_output_events_t" { ctx, try_push }
    EventHeader => "clap_event_header_t" { size, time, space_id, kind = "type", flags }
    NoteEvent => "clap_event_note_t" { header, note_id, port_index, channel, key, velocity }
    NoteExpressionEvent => "clap_event_note_expression_t" {
        header, expression_id, note_id, port_index, channel, key, value,
    }
    ParamValueEvent => "clap_event_param_value_t" {
        header, param_id, cookie, note_id, port_index, channel, key, value,
    }
    ParamModEvent => "clap_event_param_mod_t" { header, param_id, cookie, note_id, port_index, channel, key, amount }
    ParamGestureEvent => "clap_event_param_gesture_t" { header, param_id }
    MidiEvent => "clap_event_midi_t" { header, port_index, data }
    SysexEvent => "clap_event_midi_sysex_t" { header, port_index, buffer, size }
    Midi2Event => "clap_event_midi2_t" { header, port_index, data }
    ParamInfo => "clap_param_info_t" { id, flags, cookie, name, module, min_value, max_value, default_value }
    PluginParams => "clap_plugin_params_t" { count, get_info, get_value, value_to_text, text_to_value, flush }
    HostParams => "clap_host_params_t" { rescan, clear, request_flush }
    PluginState => "clap_plugin_state_t" { save, load }
    HostState => "clap_host_state_t" { mark_dirty }
    NotePortInfo => "clap_note_port_info_t" { id, supported_dialects, preferred_dialect, name }
    PluginNotePorts => "clap_plugin_note_ports_t" { count, get }
    AudioPortInfo => "clap_audio_port_info_t" { id, name, flags, channel_count, port_type, in_place_pair }
    PluginAudioPorts => "clap_plugin_audio_ports_t" { count, get }
    HostAudioPorts => "clap_host_audio_ports_t" { is_rescan_flag_supported, rescan }
    PluginLatency => "clap_plugin_latency_t" { get }
    HostLatency => "clap_host_latency_t" { changed }
    PluginTail => "clap_plugin_tail_t" { get }
    VoiceInfo => "clap_voice_info_t" { voice_count, voice_capacity, flags }
    PluginVoiceInfo => "clap_plugin_voice_info_t" { get }
    HostVoiceInfo => "clap_host_voice_info_t" { changed }
    Window => "clap_window_t" { api, ptr }
    GuiResizeHints => "clap_gui_resize_hints_t" {
        can_resize_horizontally, can_resize_vertically, preserve_aspect_ratio, aspect_ratio_width, aspect_ratio_height,
    }
    PluginGui => "clap_plugin_gui_t" {
        is_api_supported, get_preferred_api, create, destroy, set_scale, get_size, can_resize, get_resize_hints,
        adjust_size, set_size, set_parent, set_transient, suggest_title, show, hide,
    }
    HostGui => "clap_host_gui_t" { resize_hints_changed, request_resize, request_show, request_hide, closed }
    ContextMenuTarget => "clap_context_menu_target_t" { kind, id }
    ContextMenuBuilder => "clap_context_menu_builder_t" { ctx, add_item, supports }
    HostContextMenu => "clap_host_context_menu_t" { populate, perform, can_popup, popup }
    HostThreadCheck => "clap_host_thread_check_t" { is_main_thread, is_audio_thread }
    HostLog => "clap_host_log_t" { log }
}

/// The constants that are numbers, each by its name there without `CLAP_`.
macro_rules! numbers {
    ($($rust:ident $(= $there:literal)?),* $(,)?) => {
        [$(([$($there,)? stringify!($rust)][0], i64::from(abi::$rust))),*]
    };
}

/// Those that are strings.
macro_rules! strings {
    ($($rust:ident),* $(,)?) => { [$((stringify!($rust), abi::$rust)),*] };
}

/// Writes the assertions of the constants that are numbers.
fn constants(program: &mut String) {
    let sizes = [("NAME_SIZE", abi::NAME_SIZE), ("PATH_SIZE", abi::PATH_SIZE)];
    let version = [
        ("VERSION_MAJOR", abi::VERSION.major),
        ("VERSION_MINOR", abi::VERSION.minor),
        ("VERSION_REVISION", abi::VERSION.revision),
    ];
    let numbers = numbers! {
        PROCESS_ERROR,
        PROCESS_CONTINUE,
        PROCESS_SLEEP,
        EVENT_DONT_RECORD,
        EVENT_NOTE_ON,
        EVENT_NOTE_OFF,
        EVENT_NOTE_CHOKE,
        EVENT_NOTE_END,
        EVENT_NOTE_EXPRESSION,
        EVENT_PARAM_VALUE,
        EVENT_PARAM_MOD,
        EVENT_PARAM_GESTURE_BEGIN,
        EVENT_PARAM_GESTURE_END,
        EVENT_MIDI,
        EVENT_MIDI_SYSEX,
        EVENT_MIDI2,
        EXPRESSION_VOLUME = "NOTE_EXPRESSION_VOLUME",
        EXPRESSION_TUNING = "NOTE_EXPRESSION_TUNING",
        EXPRESSION_VIBRATO = "NOTE_EXPRESSION_VIBRATO",
        EXPRESSION_EXPRESSION = "NOTE_EXPRESSION_EXPRESSION",
        EXPRESSION_BRIGHTNESS = "NOTE_EXPRESSION_BRIGHTNESS",
        EXPRESSION_PRESSURE = "NOTE_EXPRESSION_PRESSURE",
        PARAM_IS_STEPPED,
        PARAM_IS_HIDDEN,
        PARAM_IS_AUTOMATABLE,
        PARAM_IS_MODULATABLE,
        PARAM_IS_MODULATABLE_PER_NOTE_ID,
        PARAM_IS_MODULATABLE_PER_KEY,
        PARAM_IS_MODULATABLE_PER_CHANNEL,
        PARAM_IS_MODULATABLE_PER_PORT,
        PARAM_IS_ENUM,
        PARAM_RESCAN_VALUES,
        PARAM_RESCAN_INFO,
        PARAM_RESCAN_ALL,
        PARAM_CLEAR_ALL,
        NOTE_DIALECT_CLAP,
        NOTE_DIALECT_MIDI,
        NOTE_DIALECT_MIDI_MPE,
        NOTE_DIALECT_MIDI2,
        AUDIO_PORT_IS_MAIN,
        AUDIO_PORT_SUPPORTS_64BITS,
        AUDIO_PORT_PREFERS_64BITS,
        AUDIO_PORTS_RESCAN_CHANNEL_COUNT,
        AUDIO_PORTS_RESCAN_PORT_TYPE,
        CONTEXT_MENU_TARGET_KIND_PARAM,
        LOG_WARNING,
        LOG_ERROR,
        LOG_HOST_MISBEHAVING,
    };
    for (name, value) in sizes {
        writeln!(program, "static_assert(CLAP_{name} == {value});").expect("text");
    }
    for (name, value) in version {
        writeln!(program, "static_assert(CLAP_{name} == {value});").expect("text");
    }
    for (name, value) in numbers {
        writeln!(program, "static_assert(CLAP_{name} == {value});").expect("text");
    }
    let overlapping = abi::VOICE_INFO_SUPPORTS_OVERLAPPING_NOTES;
    writeln!(
        program,
        "static_assert(CLAP_VOICE_INFO_SUPPORTS_OVERLAPPING_NOTES == {overlapping});"
    )
    .expect("text");
    writeln!(program, "static_assert(INT32_MAX == {});", abi::TAIL_INFINITE).expect("text");
}

/// Writes the program's `main`, which compares those that are strings and those that the headers
/// make variables, no constants to C, prints the names of any that differ, and gives back how
/// many there are.
fn comparisons(program: &mut String) {
    let strings: [(&str, &CStr); 18] = strings! {
        PLUGIN_FACTORY_ID,
        EXT_PARAMS,
        EXT_STATE,
        EXT_NOTE_PORTS,
        EXT_AUDIO_PORTS,
        EXT_LATENCY,
        EXT_TAIL,
        EXT_VOICE_INFO,
        EXT_GUI,
        EXT_CONTEXT_MENU,
        WINDOW_API_WIN32,
        WINDOW_API_COCOA,
        WINDOW_API_X11,
        WINDOW_API_WAYLAND,
        EXT_THREAD_CHECK,
        EXT_LOG,
        PORT_MONO,
        PORT_STEREO,
    };
    let features = ["INSTRUMENT", "SYNTHESIZER", "STEREO"].map(|name| format!("PLUGIN_FEATURE_{name}"));
    let features = features.iter().map(String::as_str).zip(abi::FEATURES);
    program.push_str("int main(void) {\n    int differ = 0;\n");
    let variables = [
        ("INVALID_ID", abi::INVALID_ID),
        ("CORE_EVENT_SPACE_ID", u32::from(abi::CORE_EVENTS)),
    ];
    for (name, value) in variables {
        writeln!(
            program,
            "    if (CLAP_{name} != {value}) differ += puts(\"CLAP_{name}\") >= 0;"
        )
        .expect("text");
    }
    for (name, value) in strings.into_iter().chain(features) {
        let value = value.to_str().expect("ASCII");
        writeln!(
            program,
            "    if (strcmp(CLAP_{name}, \"{value}\") != 0) differ += puts(\"CLAP_{name}\") >= 0;"
        )
        .expect("text");
    }
    program.push_str("    return differ;\n}\n");
}

#[test]
fn the_declarations_are_the_headers() {
    let mut program =
        String::from("#include <stddef.h>\n#include <stdio.h>\n#include <string.h>\n#include <clap/clap.h>\n");
    structures(&mut program);
    constants(&mut program);
    // The library's symbol, as the headers declare it.
    program.push_str("static_assert(_Generic(&clap_entry, const clap_plugin_entry_t *: 1, default: 0));\n");
    comparisons(&mut program);
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../thirdparty/clap/include");
    declared::assert_holds(&program, Some((&headers, "ci/clap.sh")));
}

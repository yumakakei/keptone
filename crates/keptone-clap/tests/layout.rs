// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of `keptone_clap::abi` against CLAP's own headers, in `thirdparty/clap`
//! (`ci/clap.sh` fetches them; docs/DESIGN.md §7): the size and the alignment of every structure,
//! the offset and the type of each of its fields, a function's with its arguments and its result,
//! and the value of every constant, as Rust has them, are written into a C23 program, which Clang
//! (`KEPTONE_CLANG`, else `clang` on PATH) compiles against the headers, and which compares, as it
//! runs, the strings and what the headers declare as variables.

use core::ffi::{CStr, c_char, c_void};
use core::mem::offset_of;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use keptone_clap::abi;

/// A type as C writes it: a declarator, what stands about a name, of the type, or of the type as
/// a constant.
trait C {
    fn declare(declarator: &str, constant: bool) -> String;
}

/// The types that have names in C.
macro_rules! named {
    ($($rust:ty => $name:literal),* $(,)?) => {
        $(impl C for $rust {
            fn declare(declarator: &str, constant: bool) -> String {
                format!("{}{} {declarator}", $name, if constant { " const" } else { "" })
            }
        })*
    };
}

named! {
    () => "void",
    c_void => "void",
    bool => "bool",
    // CLAP has no `int8_t`, so that this is `char` where that has a sign.
    i8 => "char",
    u8 => "uint8_t",
    u16 => "uint16_t",
    u32 => "uint32_t",
    u64 => "uint64_t",
    i16 => "int16_t",
    i32 => "int32_t",
    i64 => "int64_t",
    f32 => "float",
    f64 => "double",
    abi::EventTransport => "clap_event_transport_t",
}

/// A pointer's qualifier.
const fn qualified(constant: bool) -> &'static str {
    if constant { "const " } else { "" }
}

impl<T: C> C for *const T {
    fn declare(declarator: &str, constant: bool) -> String {
        T::declare(&format!("*{}{declarator}", qualified(constant)), true)
    }
}

impl<T: C> C for *mut T {
    fn declare(declarator: &str, constant: bool) -> String {
        T::declare(&format!("*{}{declarator}", qualified(constant)), false)
    }
}

impl<T: C, const N: usize> C for [T; N] {
    fn declare(declarator: &str, constant: bool) -> String {
        T::declare(&format!("({declarator})[{N}]"), constant)
    }
}

/// The functions of so many arguments.
macro_rules! functions {
    ($(($($argument:ident),*)),* $(,)?) => {
        $(impl<$($argument: C,)* R: C> C for Option<unsafe extern "C" fn($($argument),*) -> R> {
            fn declare(declarator: &str, constant: bool) -> String {
                let arguments: Vec<String> = vec![$($argument::declare("", false)),*];
                let arguments = if arguments.is_empty() { "void".to_owned() } else { arguments.join(", ") };
                R::declare(&format!("(*{}{declarator})({arguments})", qualified(constant)), false)
            }
        })*
    };
}

functions! { (), (A), (A, B), (A, B, D), (A, B, D, E), (A, B, D, E, F) }

/// The type of a field, as a pointer to it in C.
fn pointer_to<S, T: C>(_: impl Fn(&S) -> &T) -> String {
    T::declare("*", false)
}

/// The associations of a generic selection that take a field's type: its own, and where `char` has
/// no sign, so that Rust has one type for it and for `uint8_t`, that with the one name in the
/// place of the other beside it.
fn associations(pointer: &str) -> String {
    const UNSIGNED: bool = c_char::MIN == 0;
    let own = format!("{pointer}: 1");
    if UNSIGNED && pointer.contains("uint8_t") {
        format!("{own}, {}: 1", pointer.replace("uint8_t", "char"))
    } else {
        own
    }
}

/// The assertions of a structure and of its fields, each by its name here and there.
macro_rules! structures {
    ($program:ident; $($rust:ident => $name:literal { $($field:ident $(= $there:literal)?),* $(,)? })*) => {
        $(
            impl C for abi::$rust {
                fn declare(declarator: &str, constant: bool) -> String {
                    format!("{}{} {declarator}", $name, if constant { " const" } else { "" })
                }
            }
        )*
        /// Writes them all.
        fn structures($program: &mut String) {
            $(
                writeln!($program, "static_assert(sizeof({0}) == {1});", $name, size_of::<abi::$rust>()).expect("text");
                writeln!($program, "static_assert(alignof({0}) == {1});", $name, align_of::<abi::$rust>()).expect("text");
                $(
                    let there = [$($there,)? stringify!($field)][0];
                    let offset = offset_of!(abi::$rust, $field);
                    writeln!($program, "static_assert(offsetof({0}, {there}) == {offset});", $name).expect("text");
                    let own = associations(&pointer_to(|structure: &abi::$rust| &structure.$field));
                    writeln!(
                        $program,
                        "static_assert(_Generic(&(({0} *)0)->{there}, {own}, default: 0));",
                        $name
                    ).expect("text");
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
    let strings: [(&str, &CStr); 12] = strings! {
        PLUGIN_FACTORY_ID,
        EXT_PARAMS,
        EXT_STATE,
        EXT_NOTE_PORTS,
        EXT_AUDIO_PORTS,
        EXT_LATENCY,
        EXT_TAIL,
        EXT_VOICE_INFO,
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
    assert!(
        headers.join("clap/clap.h").exists(),
        "CLAP's headers are missing: fetch them with ci/clap.sh"
    );
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (source, compiled) = (directory.join("layout.c"), directory.join("layout.exe"));
    std::fs::write(&source, program).expect("a file");
    let clang = std::env::var_os("KEPTONE_CLANG").unwrap_or_else(|| "clang".into());
    let made = Command::new(clang)
        .args([
            "-std=c23",
            "-Wall",
            "-Wextra",
            "-Wpedantic",
            "-Wconversion",
            "-Werror",
            "-isystem",
        ])
        .arg(headers)
        .arg("-o")
        .arg(&compiled)
        .arg(&source)
        .output()
        .expect("clang runs");
    let said = String::from_utf8_lossy(&made.stderr);
    assert!(
        made.status.success(),
        "the declarations differ from the headers:\n{said}"
    );
    let ran = Command::new(&compiled).output().expect("the program runs");
    let differ = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success(), "these differ from the headers':\n{differ}");
}

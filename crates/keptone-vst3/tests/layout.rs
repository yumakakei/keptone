// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of `keptone_vst3::abi` against the header of Steinberg's C API of VST 3, in
//! `thirdparty/vst3_c_api` (`ci/vst3.sh` fetches it; docs/DESIGN.md §7), by a program in C
//! ([`declared`]): the layout and the types of every structure and of every interface's table of
//! functions, the interfaces' identifiers, and the value of every constant.

#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;

use core::ffi::CStr;
use core::mem::offset_of;
use std::fmt::Write as _;
use std::path::Path;

use declared::{C, pointer_to};
use keptone_vst3::abi::{self, Tuid};

declared::named! {
    abi::Char16 => "char16_t",
    abi::BusDirections => "Steinberg_Vst_BusDirections",
}

declared::functions! { "system": (A), (A, B), (A, B, D), (A, B, D, E), (A, B, D, E, F), (A, B, D, E, F, G) }

/// A name of Rust's as the header has it: `get_bus_count` as `getBusCount`.
fn camel(name: &str) -> String {
    let mut words = name.split('_');
    let first = words.next().unwrap_or_default().to_owned();
    words.fold(first, |mut camel, word| {
        let (letter, rest) = word.split_at(1);
        camel.push_str(&letter.to_ascii_uppercase());
        camel.push_str(rest);
        camel
    })
}

/// Writes the assertions of where a field lies and of its type, by its name there or as
/// [`camel`] has it.
macro_rules! field {
    ($program:ident, $rust:ident, $name:expr, $field:ident $(, $there:literal)?) => {
        let there = None$(.or(Some($there)))?.map_or_else(|| camel(stringify!($field)), str::to_owned);
        $program.push_str(&declared::placed($name, &there, offset_of!(abi::$rust, $field)));
        let pointer = pointer_to(|structure: &abi::$rust| structure.$field);
        $program.push_str(&declared::typed($name, &there, &pointer));
    };
}

/// The assertions of a structure and of its fields, each by its name here and there.
macro_rules! structures {
    ($program:ident; $($rust:ident => $name:literal { $($field:ident $(= $there:literal)?),* $(,)? })*) => {
        $(
            impl C for abi::$rust {
                fn declare(declarator: &str, constant: bool) -> String {
                    declared::name(concat!("struct Steinberg_", $name), declarator, constant)
                }
            }
        )*
        /// Writes them all.
        fn structures($program: &mut String) {
            $({
                let name = concat!("struct Steinberg_", $name);
                $program.push_str(&declared::sized::<abi::$rust>(name));
                $(field!($program, $rust, name, $field $(, $there)?);)*
            })*
        }
    };
}

/// The same of an interface: of the structure at which its pointer points, of its table, which
/// begins with the functions of every one, and of its identifier.
macro_rules! interfaces {
    ($program:ident; $($rust:ident, $table:ident, [$($id:ident = $known:literal),*] => $name:literal {
        $($field:ident $(= $there:literal)?),* $(,)?
    })*) => {
        $(
            impl C for abi::$table {
                fn declare(declarator: &str, constant: bool) -> String {
                    declared::name(concat!("struct Steinberg_", $name, "Vtbl"), declarator, constant)
                }
            }
            impl C for abi::$rust {
                fn declare(declarator: &str, constant: bool) -> String {
                    declared::name(concat!("struct Steinberg_", $name), declarator, constant)
                }
            }
        )*
        /// Writes them all.
        fn interfaces($program: &mut String) {
            $({
                let name = concat!("struct Steinberg_", $name);
                $program.push_str(&declared::sized::<abi::$rust>(name));
                $program.push_str(&declared::placed(name, "lpVtbl", offset_of!(abi::$rust, vtbl)));
                $program.push_str(&declared::typed(name, "lpVtbl", &pointer_to(|one: &abi::$rust| one.vtbl)));
                let name = concat!("struct Steinberg_", $name, "Vtbl");
                $program.push_str(&declared::sized::<abi::$table>(name));
                assert_eq!(offset_of!(abi::$table, unknown), 0);
                begins($program, name);
                $(field!($program, $table, name, $field $(, $there)?);)*
            })*
        }
        /// The identifiers, each by its name there.
        fn identifiers() -> Vec<(&'static str, Tuid)> {
            vec![$($(($known, abi::$id),)*)*]
        }
    };
}

/// Writes the assertions of the three functions with which a table begins.
fn begins(program: &mut String, name: &str) {
    field!(program, FUnknownVtbl, name, query_interface);
    field!(program, FUnknownVtbl, name, add_ref);
    field!(program, FUnknownVtbl, name, release);
}

structures! { program;
    PFactoryInfo => "PFactoryInfo" { vendor, url, email, flags }
    PClassInfo => "PClassInfo" { cid, cardinality, category, name }
    PClassInfo2 => "PClassInfo2" {
        cid, cardinality, category, name, class_flags, sub_categories, vendor, version, sdk_version,
    }
    PClassInfoW => "PClassInfoW" {
        cid, cardinality, category, name, class_flags, sub_categories, vendor, version, sdk_version,
    }
    BusInfo => "Vst_BusInfo" { media_type, direction, channel_count, name, bus_type, flags }
    RoutingInfo => "Vst_RoutingInfo" { media_type, bus_index, channel }
    ProcessSetup => "Vst_ProcessSetup" { process_mode, symbolic_sample_size, max_samples_per_block, sample_rate }
    AudioBusBuffers => "Vst_AudioBusBuffers" { num_channels, silence_flags }
    NoteOnEvent => "Vst_NoteOnEvent" { channel, pitch, tuning, velocity, length, note_id }
    NoteOffEvent => "Vst_NoteOffEvent" { channel, pitch, velocity, note_id, tuning }
    DataEvent => "Vst_DataEvent" { size, kind = "type", bytes }
    PolyPressureEvent => "Vst_PolyPressureEvent" { channel, pitch, pressure, note_id }
    NoteExpressionValueEvent => "Vst_NoteExpressionValueEvent" { type_id, note_id, value }
    NoteExpressionTextEvent => "Vst_NoteExpressionTextEvent" { type_id, note_id, text_len, text }
    Event => "Vst_Event" { bus_index, sample_offset, ppq_position, flags, kind = "type" }
    Chord => "Vst_Chord" { key_note, root_note, chord_mask }
    FrameRate => "Vst_FrameRate" { frames_per_second, flags }
    ProcessContext => "Vst_ProcessContext" {
        state, sample_rate, project_time_samples, system_time, continous_time_samples, project_time_music,
        bar_position_music, cycle_start_music, cycle_end_music, tempo, time_sig_numerator, time_sig_denominator,
        chord, smpte_offset_subframes, frame_rate, samples_to_next_clock,
    }
    ProcessData => "Vst_ProcessData" {
        process_mode, symbolic_sample_size, num_samples, num_inputs, num_outputs, inputs, outputs,
        input_parameter_changes, output_parameter_changes, input_events, output_events, process_context,
    }
    ParameterInfo => "Vst_ParameterInfo" {
        id, title, short_title, units, step_count, default_normalized_value, unit_id, flags,
    }
    Midi2Controller => "Vst_Midi2Controller" { byte1, byte2 }
    Midi2ControllerParamIdAssignment => "Vst_Midi2ControllerParamIDAssignment" {
        p_id, bus_index, channel, controller,
    }
    Midi2ControllerParamIdAssignmentList => "Vst_Midi2ControllerParamIDAssignmentList" { count, map }
    Midi1ControllerParamIdAssignment => "Vst_Midi1ControllerParamIDAssignment" {
        p_id, bus_index, channel, controller,
    }
    Midi1ControllerParamIdAssignmentList => "Vst_Midi1ControllerParamIDAssignmentList" { count, map }
    UnitInfo => "Vst_UnitInfo" { id, parent_unit_id, name, program_list_id }
    ProgramListInfo => "Vst_ProgramListInfo" { id, name, program_count }
    NoteExpressionValueDescription => "Vst_NoteExpressionValueDescription" {
        default_value, minimum, maximum, step_count,
    }
    NoteExpressionTypeInfo => "Vst_NoteExpressionTypeInfo" {
        type_id, title, short_title, units, unit_id, value_desc, associated_parameter_id, flags,
    }
    PhysicalUIMap => "Vst_PhysicalUIMap" {
        physical_ui_type_id = "physicalUITypeID", note_expression_type_id = "noteExpressionTypeID",
    }
    PhysicalUIMapList => "Vst_PhysicalUIMapList" { count, map }
    ViewRect => "ViewRect" { left, top, right, bottom }
}

interfaces! { program;
    IBStream, IBStreamVtbl, [IBSTREAM = "IBStream"] => "IBStream" { read, write, seek, tell }
    IPlugView, IPlugViewVtbl, [IPLUG_VIEW = "IPlugView"] => "IPlugView" {
        is_platform_type_supported, attached, removed, on_wheel, on_key_down, on_key_up, get_size, on_size, on_focus,
        set_frame, can_resize, check_size_constraint,
    }
    IPlugFrame, IPlugFrameVtbl, [IPLUG_FRAME = "IPlugFrame"] => "IPlugFrame" { resize_view }
    IEventHandler, IEventHandlerVtbl, [] => "Linux_IEventHandler" { on_fd_is_set = "onFDIsSet" }
    ITimerHandler, ITimerHandlerVtbl, [ITIMER_HANDLER = "Linux_ITimerHandler"] => "Linux_ITimerHandler" { on_timer }
    IRunLoop, IRunLoopVtbl, [IRUN_LOOP = "Linux_IRunLoop"] => "Linux_IRunLoop" {
        register_event_handler, unregister_event_handler, register_timer, unregister_timer,
    }
    IHostApplication, IHostApplicationVtbl, [
        IHOST_APPLICATION = "Vst_IHostApplication"
    ] => "Vst_IHostApplication" { get_name, create_instance }
    IPlugViewContentScaleSupport, IPlugViewContentScaleSupportVtbl, [
        IPLUG_VIEW_CONTENT_SCALE_SUPPORT = "IPlugViewContentScaleSupport"
    ] => "IPlugViewContentScaleSupport" { set_content_scale_factor }
    IPluginFactory3, IPluginFactory3Vtbl, [
        IPLUGIN_FACTORY = "IPluginFactory",
        IPLUGIN_FACTORY2 = "IPluginFactory2",
        IPLUGIN_FACTORY3 = "IPluginFactory3"
    ] => "IPluginFactory3" {
        get_factory_info, count_classes, get_class_info, create_instance, get_class_info2, get_class_info_unicode,
        set_host_context,
    }
    IComponent, IComponentVtbl, [
        ICOMPONENT = "Vst_IComponent",
        IPLUGIN_BASE = "IPluginBase"
    ] => "Vst_IComponent" {
        initialize, terminate, get_controller_class_id, set_io_mode, get_bus_count, get_bus_info, get_routing_info,
        activate_bus, set_active, set_state, get_state,
    }
    IParamValueQueue, IParamValueQueueVtbl, [
        IPARAM_VALUE_QUEUE = "Vst_IParamValueQueue"
    ] => "Vst_IParamValueQueue" { get_parameter_id, get_point_count, get_point, add_point }
    IParameterChanges, IParameterChangesVtbl, [
        IPARAMETER_CHANGES = "Vst_IParameterChanges"
    ] => "Vst_IParameterChanges" { get_parameter_count, get_parameter_data, add_parameter_data }
    IEventList, IEventListVtbl, [IEVENT_LIST = "Vst_IEventList"] => "Vst_IEventList" {
        get_event_count, get_event, add_event,
    }
    IAudioProcessor, IAudioProcessorVtbl, [IAUDIO_PROCESSOR = "Vst_IAudioProcessor"] => "Vst_IAudioProcessor" {
        set_bus_arrangements, get_bus_arrangement, can_process_sample_size, get_latency_samples, setup_processing,
        set_processing, process, get_tail_samples,
    }
    IProcessContextRequirements, IProcessContextRequirementsVtbl, [
        IPROCESS_CONTEXT_REQUIREMENTS = "Vst_IProcessContextRequirements"
    ] => "Vst_IProcessContextRequirements" { get_process_context_requirements }
    IEditController, IEditControllerVtbl, [IEDIT_CONTROLLER = "Vst_IEditController"] => "Vst_IEditController" {
        initialize, terminate, set_component_state, set_state, get_state, get_parameter_count, get_parameter_info,
        get_param_string_by_value, get_param_value_by_string, normalized_param_to_plain, plain_param_to_normalized,
        get_param_normalized, set_param_normalized, set_component_handler, create_view,
    }
    IComponentHandler, IComponentHandlerVtbl, [
        ICOMPONENT_HANDLER = "Vst_IComponentHandler"
    ] => "Vst_IComponentHandler" { begin_edit, perform_edit, end_edit, restart_component }
    IComponentHandler2, IComponentHandler2Vtbl, [
        ICOMPONENT_HANDLER2 = "Vst_IComponentHandler2"
    ] => "Vst_IComponentHandler2" { set_dirty, request_open_editor, start_group_edit, finish_group_edit }
    IComponentHandler3, IComponentHandler3Vtbl, [
        ICOMPONENT_HANDLER3 = "Vst_IComponentHandler3"
    ] => "Vst_IComponentHandler3" { create_context_menu }
    // But for what is there for a plugin's own entries, of which Keptone has none.
    IContextMenu, IContextMenuVtbl, [ICONTEXT_MENU = "Vst_IContextMenu"] => "Vst_IContextMenu" { get_item_count, popup }
    IMidiMapping, IMidiMappingVtbl, [IMIDI_MAPPING = "Vst_IMidiMapping"] => "Vst_IMidiMapping" {
        get_midi_controller_assignment,
    }
    IMidiMapping2, IMidiMapping2Vtbl, [IMIDI_MAPPING2 = "Vst_IMidiMapping2"] => "Vst_IMidiMapping2" {
        get_num_midi2_controller_assignments, get_midi2_controller_assignments,
        get_num_midi1_controller_assignments, get_midi1_controller_assignments,
    }
    IUnitInfo, IUnitInfoVtbl, [IUNIT_INFO = "Vst_IUnitInfo"] => "Vst_IUnitInfo" {
        get_unit_count, get_unit_info, get_program_list_count, get_program_list_info, get_program_name,
        get_program_info, has_program_pitch_names, get_program_pitch_name, get_selected_unit, select_unit,
        get_unit_by_bus, set_unit_program_data,
    }
    IUnitHandler, IUnitHandlerVtbl, [IUNIT_HANDLER = "Vst_IUnitHandler"] => "Vst_IUnitHandler" {
        notify_unit_selection, notify_program_list_change,
    }
    INoteExpressionController, INoteExpressionControllerVtbl, [
        INOTE_EXPRESSION_CONTROLLER = "Vst_INoteExpressionController"
    ] => "Vst_INoteExpressionController" {
        get_note_expression_count, get_note_expression_info, get_note_expression_string_by_value,
        get_note_expression_value_by_string,
    }
    INoteExpressionPhysicalUIMapping, INoteExpressionPhysicalUIMappingVtbl, [
        INOTE_EXPRESSION_PHYSICAL_UI_MAPPING = "Vst_INoteExpressionPhysicalUIMapping"
    ] => "Vst_INoteExpressionPhysicalUIMapping" { get_physical_ui_mapping = "getPhysicalUIMapping" }
}

impl C for abi::FUnknownVtbl {
    fn declare(declarator: &str, constant: bool) -> String {
        declared::name("struct Steinberg_FUnknownVtbl", declarator, constant)
    }
}

impl C for abi::FUnknown {
    fn declare(declarator: &str, constant: bool) -> String {
        declared::name("struct Steinberg_FUnknown", declarator, constant)
    }
}

/// Writes the assertions of what the header has as unions without names, at whose place each of
/// their members lies with its own type.
fn unions(program: &mut String) {
    let event = "struct Steinberg_Vst_Event";
    let offset = offset_of!(abi::Event, data);
    for (member, pointer) in [
        ("noteOn", abi::NoteOnEvent::declare("*", false)),
        ("noteOff", abi::NoteOffEvent::declare("*", false)),
        ("data", abi::DataEvent::declare("*", false)),
        ("polyPressure", abi::PolyPressureEvent::declare("*", false)),
        (
            "noteExpressionValue",
            abi::NoteExpressionValueEvent::declare("*", false),
        ),
        ("noteExpressionText", abi::NoteExpressionTextEvent::declare("*", false)),
    ] {
        let member = format!("Steinberg_Vst_Event_{member}");
        program.push_str(&declared::placed(event, &member, offset));
        program.push_str(&declared::typed(event, &member, &pointer));
    }
    let bus = "struct Steinberg_Vst_AudioBusBuffers";
    let offset = offset_of!(abi::AudioBusBuffers, channel_buffers);
    for (member, pointer) in [
        ("channelBuffers32", <*mut *mut f32>::declare("*", false)),
        ("channelBuffers64", <*mut *mut f64>::declare("*", false)),
    ] {
        let member = format!("Steinberg_Vst_AudioBusBuffers_{member}");
        program.push_str(&declared::placed(bus, &member, offset));
        program.push_str(&declared::typed(bus, &member, &pointer));
    }
}

/// The constants that are numbers, each by its name there.
fn numbers() -> Vec<(&'static str, i64)> {
    vec![
        ("kResultOk", abi::OK.into()),
        ("kResultTrue", abi::OK.into()),
        ("kResultFalse", abi::FALSE.into()),
        ("kNoInterface", abi::NO_INTERFACE.into()),
        ("kInvalidArgument", abi::INVALID_ARGUMENT.into()),
        ("kNotImplemented", abi::NOT_IMPLEMENTED.into()),
        ("kInternalError", abi::INTERNAL_ERROR.into()),
        ("kNotInitialized", abi::NOT_INITIALIZED.into()),
        ("kOutOfMemory", abi::OUT_OF_MEMORY.into()),
        ("PFactoryInfo_FactoryFlags_kUnicode", abi::FACTORY_IS_UNICODE.into()),
        ("PClassInfo_ClassCardinality_kManyInstances", abi::MANY_INSTANCES.into()),
        ("Vst_MediaTypes_kAudio", abi::AUDIO.into()),
        ("Vst_MediaTypes_kEvent", abi::EVENT.into()),
        ("Vst_BusDirections_kInput", abi::INPUT.into()),
        ("Vst_BusDirections_kOutput", abi::OUTPUT.into()),
        ("Vst_BusTypes_kMain", abi::MAIN.into()),
        ("Vst_BusInfo_BusFlags_kDefaultActive", abi::DEFAULT_ACTIVE.into()),
        (
            "Vst_ComponentFlags_kSimpleModeSupported",
            abi::SIMPLE_MODE_SUPPORTED.into(),
        ),
        ("Vst_SymbolicSampleSizes_kSample32", abi::SAMPLE_32.into()),
        ("Vst_SymbolicSampleSizes_kSample64", abi::SAMPLE_64.into()),
        ("Vst_SpeakerArr_kMono", abi::SPEAKER_MONO.cast_signed()),
        ("Vst_SpeakerArr_kStereo", abi::SPEAKER_STEREO.cast_signed()),
        ("Vst_DataEvent_DataTypes_kMidiSysEx", abi::MIDI_SYSEX.into()),
        ("Vst_Event_EventTypes_kNoteOnEvent", abi::NOTE_ON.into()),
        ("Vst_Event_EventTypes_kNoteOffEvent", abi::NOTE_OFF.into()),
        ("Vst_Event_EventTypes_kDataEvent", abi::DATA.into()),
        ("Vst_Event_EventTypes_kPolyPressureEvent", abi::POLY_PRESSURE.into()),
        (
            "Vst_Event_EventTypes_kNoteExpressionValueEvent",
            abi::NOTE_EXPRESSION_VALUE.into(),
        ),
        (
            "Vst_ProcessContext_StatesAndFlags_kContTimeValid",
            abi::CONTINUOUS_TIME_VALID.into(),
        ),
        ("Vst_kInfiniteTail", abi::INFINITE_TAIL.into()),
        (
            "Vst_IProcessContextRequirements_Flags_kNeedContinousTimeSamples",
            abi::NEEDS_CONTINUOUS_TIME.into(),
        ),
        (
            "Vst_ParameterInfo_ParameterFlags_kCanAutomate",
            abi::CAN_AUTOMATE.into(),
        ),
        ("Vst_ParameterInfo_ParameterFlags_kIsReadOnly", abi::IS_READ_ONLY.into()),
        ("Vst_ParameterInfo_ParameterFlags_kIsList", abi::IS_LIST.into()),
        (
            "Vst_ParameterInfo_ParameterFlags_kIsProgramChange",
            abi::IS_PROGRAM_CHANGE.into(),
        ),
        ("Vst_kNoParamId", abi::NO_PARAMETER.into()),
        ("Vst_RestartFlags_kIoChanged", abi::IO_CHANGED.into()),
        ("Vst_RestartFlags_kParamValuesChanged", abi::PARAM_VALUES_CHANGED.into()),
        ("Vst_RestartFlags_kLatencyChanged", abi::LATENCY_CHANGED.into()),
        ("Vst_RestartFlags_kReloadComponent", abi::RELOAD_COMPONENT.into()),
        ("Vst_RestartFlags_kParamTitlesChanged", abi::PARAM_TITLES_CHANGED.into()),
        ("Vst_ControllerNumbers_kAfterTouch", abi::AFTER_TOUCH.into()),
        ("Vst_ControllerNumbers_kPitchBend", abi::PITCH_BEND.into()),
        ("Vst_kRootUnitId", abi::ROOT_UNIT.into()),
        ("Vst_kNoParentUnitId", abi::NO_PARENT_UNIT.into()),
        ("Vst_kNoProgramListId", abi::NO_PROGRAM_LIST.into()),
        ("Vst_kAllProgramInvalid", abi::ALL_PROGRAMS.into()),
        (
            "Vst_NoteExpressionTypeInfo_NoteExpressionTypeFlags_kIsBipolar",
            abi::IS_BIPOLAR.into(),
        ),
        (
            "Vst_NoteExpressionTypeInfo_NoteExpressionTypeFlags_kIsAbsolute",
            abi::IS_ABSOLUTE.into(),
        ),
        ("Vst_NoteExpressionTypeIDs_kVolumeTypeID", abi::VOLUME_TYPE.into()),
        ("Vst_NoteExpressionTypeIDs_kTuningTypeID", abi::TUNING_TYPE.into()),
        ("Vst_NoteExpressionTypeIDs_kVibratoTypeID", abi::VIBRATO_TYPE.into()),
        (
            "Vst_NoteExpressionTypeIDs_kExpressionTypeID",
            abi::EXPRESSION_TYPE.into(),
        ),
        (
            "Vst_NoteExpressionTypeIDs_kBrightnessTypeID",
            abi::BRIGHTNESS_TYPE.into(),
        ),
        ("Vst_NoteExpressionTypeIDs_kCustomStart", abi::CUSTOM_START.into()),
        (
            "Vst_NoteExpressionTypeIDs_kMidi2RegisteredPerNoteControllerStart",
            abi::REGISTERED_PER_NOTE_START.into(),
        ),
        ("Vst_NoteExpressionTypeIDs_kInvalidTypeID", abi::INVALID_TYPE.into()),
        ("Vst_PhysicalUITypeIDs_kPUIXMovement", abi::X_MOVEMENT.into()),
        ("Vst_PhysicalUITypeIDs_kPUIYMovement", abi::Y_MOVEMENT.into()),
        ("Vst_PhysicalUITypeIDs_kPUIPressure", abi::PRESSURE.into()),
    ]
}

/// Writes the program's `main`, which compares the constants and the identifiers, prints the names
/// of any that differ, and gives back how many there are.
fn comparisons(program: &mut String) {
    program.push_str("int main(void) {\n    int differ = 0;\n");
    for (name, value) in numbers() {
        // Those of 32 bits are compared by these, since C gives some of them a sign that Rust does not:
        // what an enumeration has beyond `int` is negative on Windows, and on the other systems is not.
        let bits = value & 0xffff_ffff;
        writeln!(
            program,
            "    if ((long long)Steinberg_{name} != {value}LL \
             && (sizeof(Steinberg_{name}) != 4 || (uint32_t)Steinberg_{name} != {bits}U)) \
             differ += puts(\"{name}\") >= 0;"
        )
        .expect("text");
    }
    let strings: [(&str, &CStr); 7] = [
        ("Vst_PlugType_kInstrumentSynth", abi::INSTRUMENT_SYNTH),
        ("Vst_SDKVersionString", abi::SDK_VERSION),
        ("Vst_ViewType_kEditor", abi::EDITOR),
        ("kPlatformTypeHWND", abi::HWND),
        ("kPlatformTypeNSView", abi::NS_VIEW),
        ("kPlatformTypeX11EmbedWindowID", abi::X11_EMBED_WINDOW_ID),
        ("kPlatformTypeWaylandSurfaceID", abi::WAYLAND_SURFACE_ID),
    ];
    for (name, value) in strings {
        let value = value.to_str().expect("ASCII");
        writeln!(
            program,
            "    if (strcmp(Steinberg_{name}, \"{value}\") != 0) differ += puts(\"{name}\") >= 0;"
        )
        .expect("text");
    }
    let identifiers = identifiers().into_iter().chain([("FUnknown", abi::FUNKNOWN)]);
    for (name, value) in identifiers {
        let bytes: Vec<String> = value
            .iter()
            .map(|byte| format!("0x{:02x}", byte.to_ne_bytes()[0]))
            .collect();
        writeln!(
            program,
            "    static const unsigned char {name}_own[] = {{{}}};\n    \
             if (memcmp(Steinberg_{name}_iid, {name}_own, 16) != 0) differ += puts(\"{name}\") >= 0;",
            bytes.join(", ")
        )
        .expect("text");
    }
    program.push_str("    return differ;\n}\n");
}

#[test]
fn the_declarations_are_the_header() {
    let mut program =
        String::from("#include <stddef.h>\n#include <stdio.h>\n#include <string.h>\n#include <vst3_c_api.h>\n");
    begins(&mut program, "struct Steinberg_FUnknownVtbl");
    structures(&mut program);
    interfaces(&mut program);
    unions(&mut program);
    comparisons(&mut program);
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../thirdparty/vst3_c_api");
    declared::assert_holds(&program, Some((&headers, "ci/vst3.sh")));
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The declarations of `keptone_auv2::abi` against the headers of the system's own SDK, which macOS
//! alone has (docs/DESIGN.md §7), by a program in C ([`declared`]): the layout and the types of every
//! structure, the types of the functions of every selector, and the value of every constant.
#![cfg(target_os = "macos")]

#[path = "../../keptone-clap/tests/declared/mod.rs"]
mod declared;

use core::ffi::CStr;
use core::mem::offset_of;
use std::fmt::Write as _;

use declared::{C, pointer_to};
use keptone_auv2::abi::{self, action, error, flag, preset, property, scope, select, unit};
use keptone_sys::foundation::{CfString, CfUrl};

declared::named! {
    abi::ComponentInstanceRecord => "struct ComponentInstanceRecord",
    CfString => "struct __CFString",
    CfUrl => "struct __CFURL",
}

declared::functions! {
    "C": (A), (A, B), (A, B, D), (A, B, D, E), (A, B, D, E, F), (A, B, D, E, F, G)
}

impl C for Option<abi::AudioComponentMethod> {
    fn declare(declarator: &str, constant: bool) -> String {
        let qualifier = if constant { "const " } else { "" };
        format!("int32_t (*{qualifier}{declarator})(void *, ...)")
    }
}

/// The assertions of a structure and of its fields, each by its name here and there.
macro_rules! structures {
    ($program:ident; $($rust:ident => $name:literal { $($field:ident = $there:literal),* $(,)? })*) => {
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
                    $program.push_str(&declared::placed($name, $there, offset_of!(abi::$rust, $field)));
                    let pointer = pointer_to(|structure: &abi::$rust| structure.$field);
                    $program.push_str(&declared::typed($name, $there, &pointer));
                )*
            )*
        }
    };
}

structures! { program;
    AudioComponentDescription => "AudioComponentDescription" {
        kind = "componentType", subtype = "componentSubType", manufacturer = "componentManufacturer",
        flags = "componentFlags", flags_mask = "componentFlagsMask",
    }
    AudioComponentPlugInInterface => "AudioComponentPlugInInterface" {
        open = "Open", close = "Close", lookup = "Lookup", reserved = "reserved",
    }
    AudioBuffer => "AudioBuffer" {
        number_channels = "mNumberChannels", data_byte_size = "mDataByteSize", data = "mData",
    }
    AudioBufferList => "AudioBufferList" { number_buffers = "mNumberBuffers", buffers = "mBuffers" }
    AudioStreamBasicDescription => "AudioStreamBasicDescription" {
        sample_rate = "mSampleRate", format_id = "mFormatID", format_flags = "mFormatFlags",
        bytes_per_packet = "mBytesPerPacket", frames_per_packet = "mFramesPerPacket",
        bytes_per_frame = "mBytesPerFrame", channels_per_frame = "mChannelsPerFrame",
        bits_per_channel = "mBitsPerChannel", reserved = "mReserved",
    }
    SmpteTime => "SMPTETime" {
        subframes = "mSubframes", subframe_divisor = "mSubframeDivisor", counter = "mCounter", kind = "mType",
        flags = "mFlags", hours = "mHours", minutes = "mMinutes", seconds = "mSeconds", frames = "mFrames",
    }
    AudioTimeStamp => "AudioTimeStamp" {
        sample_time = "mSampleTime", host_time = "mHostTime", rate_scalar = "mRateScalar",
        word_clock_time = "mWordClockTime", smpte_time = "mSMPTETime", flags = "mFlags", reserved = "mReserved",
    }
    AudioUnitParameterEvent => "AudioUnitParameterEvent" {
        scope = "scope", element = "element", parameter = "parameter", kind = "eventType",
    }
    AudioUnitParameterInfo => "AudioUnitParameterInfo" {
        name = "name", unit_name = "unitName", clump_id = "clumpID", cf_name_string = "cfNameString", unit = "unit",
        min_value = "minValue", max_value = "maxValue", default_value = "defaultValue", flags = "flags",
    }
    AudioUnitParameterNameInfo => "AudioUnitParameterNameInfo" {
        id = "inID", desired_length = "inDesiredLength", name = "outName",
    }
    AudioUnitCocoaViewInfo => "AudioUnitCocoaViewInfo" {
        bundle = "mCocoaAUViewBundleLocation", class = "mCocoaAUViewClass",
    }
    AudioUnitParameterStringFromValue => "AudioUnitParameterStringFromValue" {
        parameter = "inParamID", value = "inValue", string = "outString",
    }
    AudioUnitParameterValueFromString => "AudioUnitParameterValueFromString" {
        parameter = "inParamID", string = "inString", value = "outValue",
    }
    AuPreset => "AUPreset" { number = "presetNumber", name = "presetName" }
    AuChannelInfo => "AUChannelInfo" { in_channels = "inChannels", out_channels = "outChannels" }
    MidiPacket => "MIDIPacket" { time_stamp = "timeStamp", length = "length", data = "data" }
    MidiPacketList => "MIDIPacketList" { num_packets = "numPackets", packet = "packet" }
    MidiEventPacket => "MIDIEventPacket" { time_stamp = "timeStamp", word_count = "wordCount", words = "words" }
    MidiEventList => "MIDIEventList" { protocol = "protocol", num_packets = "numPackets", packet = "packet" }
    AuMidiOutputCallbackStruct => "AUMIDIOutputCallbackStruct" {
        callback = "midiOutputCallback", user_data = "userData",
    }
    MusicDeviceNoteParams => "MusicDeviceNoteParams" {
        arg_count = "argCount", pitch = "mPitch", velocity = "mVelocity", controls = "mControls",
    }
    NoteParamsControlValue => "NoteParamsControlValue" { id = "mID", value = "mValue" }
    AudioUnitParameter => "AudioUnitParameter" {
        audio_unit = "mAudioUnit", parameter = "mParameterID", scope = "mScope", element = "mElement",
    }
    AudioUnitEvent => "AudioUnitEvent" { kind = "mEventType", parameter = "mArgument.mParameter" }
}

/// The assertions of what the headers have inside other structures, without a name.
fn inside(program: &mut String) {
    let event = "AudioUnitParameterEvent";
    let values = offset_of!(abi::AudioUnitParameterEvent, values);
    let ramp = |program: &mut String, field: &str, offset: usize, pointer: &str| {
        let field = format!("eventValues.{field}");
        program.push_str(&declared::placed(event, &field, values + offset));
        program.push_str(&declared::typed(event, &field, pointer));
    };
    let integer = pointer_to(|ramp: &abi::ParameterRamp| ramp.start_buffer_offset);
    ramp(
        program,
        "ramp.startBufferOffset",
        offset_of!(abi::ParameterRamp, start_buffer_offset),
        &integer,
    );
    let integer = pointer_to(|ramp: &abi::ParameterRamp| ramp.duration_in_frames);
    ramp(
        program,
        "ramp.durationInFrames",
        offset_of!(abi::ParameterRamp, duration_in_frames),
        &integer,
    );
    let number = pointer_to(|ramp: &abi::ParameterRamp| ramp.start_value);
    ramp(
        program,
        "ramp.startValue",
        offset_of!(abi::ParameterRamp, start_value),
        &number,
    );
    ramp(
        program,
        "ramp.endValue",
        offset_of!(abi::ParameterRamp, end_value),
        &number,
    );
    let integer = pointer_to(|step: &abi::ParameterStep| step.buffer_offset);
    ramp(
        program,
        "immediate.bufferOffset",
        offset_of!(abi::ParameterStep, buffer_offset),
        &integer,
    );
    ramp(
        program,
        "immediate.value",
        offset_of!(abi::ParameterStep, value),
        &number,
    );
    // A property of an event lies as a parameter does.
    program.push_str("static_assert(sizeof(AudioUnitProperty) == sizeof(AudioUnitParameter));\n");
    for (property, offset) in [
        ("mAudioUnit", offset_of!(abi::AudioUnitParameter, audio_unit)),
        ("mPropertyID", offset_of!(abi::AudioUnitParameter, parameter)),
        ("mScope", offset_of!(abi::AudioUnitParameter, scope)),
        ("mElement", offset_of!(abi::AudioUnitParameter, element)),
    ] {
        program.push_str(&declared::placed("AudioUnitProperty", property, offset));
    }
}

/// The assertion that a type of the headers' is the one that Rust has, that of a function.
fn same<T: C>(program: &mut String, there: &str) {
    let own = T::declare("", false);
    writeln!(program, "static_assert(_Generic(({there})0, {own}: 1, default: 0));").expect("text");
}

/// The assertions of the functions' types: those of the selectors, by the names that the headers have
/// for them, and those of the host's.
fn functions(program: &mut String) {
    same::<Option<abi::AudioComponentFactoryFunction>>(program, "AudioComponentFactoryFunction");
    same::<Option<select::Initialize>>(program, "AudioUnitInitializeProc");
    same::<Option<select::Uninitialize>>(program, "AudioUnitUninitializeProc");
    same::<Option<select::GetPropertyInfo>>(program, "AudioUnitGetPropertyInfoProc");
    same::<Option<select::GetProperty>>(program, "AudioUnitGetPropertyProc");
    same::<Option<select::SetProperty>>(program, "AudioUnitSetPropertyProc");
    same::<Option<select::GetParameter>>(program, "AudioUnitGetParameterProc");
    same::<Option<select::SetParameter>>(program, "AudioUnitSetParameterProc");
    same::<Option<select::Reset>>(program, "AudioUnitResetProc");
    same::<Option<select::AddPropertyListener>>(program, "AudioUnitAddPropertyListenerProc");
    same::<Option<select::RemovePropertyListener>>(program, "AudioUnitRemovePropertyListenerProc");
    let removal = "AudioUnitRemovePropertyListenerWithUserDataProc";
    same::<Option<select::RemovePropertyListenerWithUserData>>(program, removal);
    same::<Option<select::Render>>(program, "AudioUnitRenderProc");
    same::<Option<select::AddRenderNotify>>(program, "AudioUnitAddRenderNotifyProc");
    same::<Option<select::RemoveRenderNotify>>(program, "AudioUnitRemoveRenderNotifyProc");
    same::<Option<select::ScheduleParameters>>(program, "AudioUnitScheduleParametersProc");
    same::<Option<select::MidiEvent>>(program, "MusicDeviceMIDIEventProc");
    same::<Option<select::SysEx>>(program, "MusicDeviceSysExProc");
    same::<Option<select::StartNote>>(program, "MusicDeviceStartNoteProc");
    same::<Option<select::StopNote>>(program, "MusicDeviceStopNoteProc");
    // The newest has no name of its own: it is the function that a host calls, but for the instance.
    let own = Option::<select::MidiEventLists>::declare("", false);
    let own = own.replacen("void *", "struct ComponentInstanceRecord *", 1);
    writeln!(
        program,
        "static_assert(_Generic(&MusicDeviceMIDIEventList, {own}: 1, default: 0));"
    )
    .expect("text");
    same::<Option<abi::RenderCallback>>(program, "AURenderCallback");
    same::<Option<abi::PropertyListener>>(program, "AudioUnitPropertyListenerProc");
    same::<Option<abi::MidiOutputCallback>>(program, "AUMIDIOutputCallback");
}

/// The selectors, each by its name there.
fn selectors() -> Vec<(&'static str, i64)> {
    vec![
        ("kAudioUnitInitializeSelect", select::INITIALIZE.into()),
        ("kAudioUnitUninitializeSelect", select::UNINITIALIZE.into()),
        ("kAudioUnitGetPropertyInfoSelect", select::GET_PROPERTY_INFO.into()),
        ("kAudioUnitGetPropertySelect", select::GET_PROPERTY.into()),
        ("kAudioUnitSetPropertySelect", select::SET_PROPERTY.into()),
        ("kAudioUnitGetParameterSelect", select::GET_PARAMETER.into()),
        ("kAudioUnitSetParameterSelect", select::SET_PARAMETER.into()),
        ("kAudioUnitResetSelect", select::RESET.into()),
        (
            "kAudioUnitAddPropertyListenerSelect",
            select::ADD_PROPERTY_LISTENER.into(),
        ),
        (
            "kAudioUnitRemovePropertyListenerSelect",
            select::REMOVE_PROPERTY_LISTENER.into(),
        ),
        (
            "kAudioUnitRemovePropertyListenerWithUserDataSelect",
            select::REMOVE_PROPERTY_LISTENER_WITH_USER_DATA.into(),
        ),
        ("kAudioUnitRenderSelect", select::RENDER.into()),
        ("kAudioUnitAddRenderNotifySelect", select::ADD_RENDER_NOTIFY.into()),
        (
            "kAudioUnitRemoveRenderNotifySelect",
            select::REMOVE_RENDER_NOTIFY.into(),
        ),
        ("kAudioUnitScheduleParametersSelect", select::SCHEDULE_PARAMETERS.into()),
        ("kMusicDeviceMIDIEventSelect", select::MIDI_EVENT.into()),
        ("kMusicDeviceSysExSelect", select::SYS_EX.into()),
        ("kMusicDeviceStartNoteSelect", select::START_NOTE.into()),
        ("kMusicDeviceStopNoteSelect", select::STOP_NOTE.into()),
        ("kMusicDeviceMIDIEventListSelect", select::MIDI_EVENT_LIST.into()),
    ]
}

/// The numbers of errors, each by its name there.
fn errors() -> Vec<(&'static str, i64)> {
    vec![
        ("noErr", abi::OK.into()),
        ("kAudioUnitErr_InvalidProperty", error::INVALID_PROPERTY.into()),
        ("kAudioUnitErr_InvalidParameter", error::INVALID_PARAMETER.into()),
        ("kAudioUnitErr_InvalidElement", error::INVALID_ELEMENT.into()),
        (
            "kAudioUnitErr_FailedInitialization",
            error::FAILED_INITIALIZATION.into(),
        ),
        ("kAudioUnitErr_TooManyFramesToProcess", error::TOO_MANY_FRAMES.into()),
        ("kAudioUnitErr_FormatNotSupported", error::FORMAT_NOT_SUPPORTED.into()),
        ("kAudioUnitErr_Uninitialized", error::UNINITIALIZED.into()),
        ("kAudioUnitErr_InvalidScope", error::INVALID_SCOPE.into()),
        ("kAudioUnitErr_PropertyNotWritable", error::PROPERTY_NOT_WRITABLE.into()),
        (
            "kAudioUnitErr_CannotDoInCurrentContext",
            error::CANNOT_DO_IN_CURRENT_CONTEXT.into(),
        ),
        (
            "kAudioUnitErr_InvalidPropertyValue",
            error::INVALID_PROPERTY_VALUE.into(),
        ),
        ("kAudioUnitErr_PropertyNotInUse", error::PROPERTY_NOT_IN_USE.into()),
        ("kAudioUnitErr_Initialized", error::INITIALIZED.into()),
        ("kAudio_ParamError", error::PARAMETER.into()),
        ("kAudio_MemFullError", error::MEMORY_FULL.into()),
    ]
}

/// The other constants that are numbers, each by its name there.
fn numbers() -> Vec<(&'static str, i64)> {
    vec![
        ("kAudioUnitType_MusicDevice", abi::MUSIC_DEVICE.into()),
        ("kAudioUnitScope_Global", scope::GLOBAL.into()),
        ("kAudioUnitScope_Input", scope::INPUT.into()),
        ("kAudioUnitScope_Output", scope::OUTPUT.into()),
        ("kAudioUnitScope_Group", scope::GROUP.into()),
        ("kAudioFormatLinearPCM", abi::LINEAR_PCM.into()),
        ("kAudioFormatFlagIsFloat", abi::FORMAT_IS_FLOAT.into()),
        ("kAudioFormatFlagIsPacked", abi::FORMAT_IS_PACKED.into()),
        (
            "kAudioFormatFlagIsNonInterleaved",
            abi::FORMAT_IS_NON_INTERLEAVED.into(),
        ),
        ("kAudioTimeStampSampleTimeValid", abi::SAMPLE_TIME_VALID.into()),
        ("kAudioUnitRenderAction_PreRender", action::PRE_RENDER.into()),
        ("kAudioUnitRenderAction_PostRender", action::POST_RENDER.into()),
        (
            "kAudioUnitRenderAction_OutputIsSilence",
            action::OUTPUT_IS_SILENCE.into(),
        ),
        (
            "kAudioUnitRenderAction_PostRenderError",
            action::POST_RENDER_ERROR.into(),
        ),
        ("kParameterEvent_Immediate", abi::IMMEDIATE_EVENT.into()),
        ("kParameterEvent_Ramped", abi::RAMPED_EVENT.into()),
        ("kAudioUnitParameterUnit_Generic", unit::GENERIC.into()),
        ("kAudioUnitParameterUnit_Indexed", unit::INDEXED.into()),
        ("kAudioUnitParameterUnit_Boolean", unit::BOOLEAN.into()),
        ("kAudioUnitParameterUnit_Hertz", unit::HERTZ.into()),
        ("kAudioUnitParameterUnit_Cents", unit::CENTS.into()),
        ("kAudioUnitParameterUnit_LinearGain", unit::LINEAR_GAIN.into()),
        ("kAudioUnitParameterFlag_CFNameRelease", flag::CF_NAME_RELEASE.into()),
        ("kAudioUnitParameterFlag_HasClump", flag::HAS_CLUMP.into()),
        (
            "kAudioUnitParameterFlag_ValuesHaveStrings",
            flag::VALUES_HAVE_STRINGS.into(),
        ),
        (
            "kAudioUnitParameterFlag_IsHighResolution",
            flag::IS_HIGH_RESOLUTION.into(),
        ),
        ("kAudioUnitParameterFlag_CanRamp", flag::CAN_RAMP.into()),
        (
            "kAudioUnitParameterFlag_HasCFNameString",
            flag::HAS_CF_NAME_STRING.into(),
        ),
        ("kAudioUnitParameterFlag_IsReadable", flag::IS_READABLE.into()),
        ("kAudioUnitParameterFlag_IsWritable", flag::IS_WRITABLE.into()),
        ("kMIDIProtocol_2_0", abi::MIDI_2.into()),
        (
            "kAudioUnitEvent_ParameterValueChange",
            abi::PARAMETER_VALUE_CHANGE.into(),
        ),
        (
            "kAudioUnitEvent_BeginParameterChangeGesture",
            abi::BEGIN_PARAMETER_CHANGE_GESTURE.into(),
        ),
        (
            "kAudioUnitEvent_EndParameterChangeGesture",
            abi::END_PARAMETER_CHANGE_GESTURE.into(),
        ),
        ("kAUParameterListener_AnyParameter", abi::ANY_PARAMETER.into()),
    ]
}

/// The properties, each by its name there.
fn properties() -> Vec<(&'static str, i64)> {
    vec![
        ("kAudioUnitProperty_ClassInfo", property::CLASS_INFO.into()),
        ("kAudioUnitProperty_CocoaUI", property::COCOA_UI.into()),
        ("kAudioUnitProperty_SampleRate", property::SAMPLE_RATE.into()),
        ("kAudioUnitProperty_ParameterList", property::PARAMETER_LIST.into()),
        ("kAudioUnitProperty_ParameterInfo", property::PARAMETER_INFO.into()),
        ("kAudioUnitProperty_StreamFormat", property::STREAM_FORMAT.into()),
        ("kAudioUnitProperty_ElementCount", property::ELEMENT_COUNT.into()),
        ("kAudioUnitProperty_Latency", property::LATENCY.into()),
        (
            "kAudioUnitProperty_SupportedNumChannels",
            property::SUPPORTED_NUM_CHANNELS.into(),
        ),
        (
            "kAudioUnitProperty_MaximumFramesPerSlice",
            property::MAXIMUM_FRAMES_PER_SLICE.into(),
        ),
        (
            "kAudioUnitProperty_ParameterValueStrings",
            property::PARAMETER_VALUE_STRINGS.into(),
        ),
        ("kAudioUnitProperty_TailTime", property::TAIL_TIME.into()),
        ("kAudioUnitProperty_LastRenderError", property::LAST_RENDER_ERROR.into()),
        (
            "kAudioUnitProperty_ParameterStringFromValue",
            property::PARAMETER_STRING_FROM_VALUE.into(),
        ),
        (
            "kAudioUnitProperty_ParameterClumpName",
            property::PARAMETER_CLUMP_NAME.into(),
        ),
        ("kAudioUnitProperty_PresentPreset", property::PRESENT_PRESET.into()),
        (
            "kAudioUnitProperty_ParameterValueFromString",
            property::PARAMETER_VALUE_FROM_STRING.into(),
        ),
        (
            "kAudioUnitProperty_MIDIOutputCallbackInfo",
            property::MIDI_OUTPUT_CALLBACK_INFO.into(),
        ),
        (
            "kAudioUnitProperty_MIDIOutputCallback",
            property::MIDI_OUTPUT_CALLBACK.into(),
        ),
        ("kAudioUnitProperty_SupportsMPE", property::SUPPORTS_MPE.into()),
        (
            "kAudioUnitProperty_AudioUnitMIDIProtocol",
            property::AUDIO_UNIT_MIDI_PROTOCOL.into(),
        ),
        (
            "kMusicDeviceProperty_InstrumentCount",
            property::INSTRUMENT_COUNT.into(),
        ),
        (
            "kMusicDeviceProperty_SupportsStartStopNote",
            property::SUPPORTS_START_STOP_NOTE.into(),
        ),
    ]
}

/// The program's `main`, which compares the constants, prints the names of any that differ, and gives
/// back how many there are.
fn comparisons(program: &mut String) {
    program.push_str("int main(void) {\n    int differ = 0;\n");
    for (name, value) in [selectors(), errors(), properties(), numbers()].concat() {
        // Those of 32 bits by these, whatever sign C gives them.
        let bits = value & 0xffff_ffff;
        writeln!(
            program,
            "    if ((long long){name} != {value}LL && (sizeof({name}) != 4 || (uint32_t){name} != {bits}U)) \
             differ += puts(\"{name}\") >= 0;"
        )
        .expect("text");
    }
    let keys: [(&str, &CStr); 5] = [
        ("kAUPresetVersionKey", preset::VERSION),
        ("kAUPresetTypeKey", preset::KIND),
        ("kAUPresetSubtypeKey", preset::SUBTYPE),
        ("kAUPresetManufacturerKey", preset::MANUFACTURER),
        ("kAUPresetNameKey", preset::NAME),
    ];
    for (name, value) in keys {
        let value = value.to_str().expect("ASCII");
        writeln!(
            program,
            "    if (strcmp({name}, \"{value}\") != 0) differ += puts(\"{name}\") >= 0;"
        )
        .expect("text");
    }
    program.push_str("    return differ;\n}\n");
}

#[test]
fn the_declarations_are_the_headers() {
    let mut program = String::from(
        "#include <stddef.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <string.h>\n\
         #include <AudioToolbox/AudioToolbox.h>\n#include <CoreMIDI/CoreMIDI.h>\n\
         // What a later system is to do without is still declared as it was.\n\
         #pragma clang diagnostic ignored \"-Wdeprecated-declarations\"\n",
    );
    structures(&mut program);
    inside(&mut program);
    functions(&mut program);
    comparisons(&mut program);
    declared::assert_holds(&program, None);
}

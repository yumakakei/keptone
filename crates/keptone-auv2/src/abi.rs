// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The binary interface of an Audio Unit of version 2 \[AUDIO-UNIT\], as far as Keptone speaks it:
//! the structures, the functions and the constants of `AudioToolbox` and of what its headers take
//! from `CoreAudioTypes` and `CoreMIDI`, declared by hand after those of macOS's SDK.
//!
//! On macOS `tests/layout.rs` writes the size, the alignment, the offsets and the types of all of
//! it, as Rust has them, into a C23 program, which Clang holds against the system's own headers. The
//! declarations are there on every system, on which the rest of the crate is tested.
//!
//! A component is a function that gives a table of three ([`AudioComponentPlugInInterface`]): one that
//! opens an instance, one that closes it, and one that gives the function of a selector. Each of these
//! is given the table's own pointer first, and says how its call went ([`OsStatus`]).

use core::ffi::{c_char, c_void};
use core::fmt;

use keptone_sys::foundation::{CfString, CfUrl};

/// A function of a selector's, with the arguments after the pointer to the instance.
macro_rules! method {
    ($($argument:ty),* $(,)?) => {
        unsafe extern "C" fn(*mut c_void $(, $argument)*) -> OsStatus
    };
}

/// How a call went: 0, or one of the numbers of errors.
pub type OsStatus = i32;

/// It is done.
pub const OK: OsStatus = 0;

/// A code of four characters.
#[must_use]
pub const fn code(characters: [u8; 4]) -> u32 {
    u32::from_be_bytes(characters)
}

/// An instance as the system knows it, which gives it when it opens one.
#[repr(C)]
pub struct ComponentInstanceRecord {
    hidden: [u8; 0],
}

impl fmt::Debug for ComponentInstanceRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ComponentInstanceRecord")
    }
}

/// See [`ComponentInstanceRecord`].
pub type AudioUnit = *mut ComponentInstanceRecord;

/// What a component is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioComponentDescription {
    /// Its type, such as [`MUSIC_DEVICE`].
    pub kind: u32,
    /// Which it is of its maker's of the type.
    pub subtype: u32,
    /// Its maker.
    pub manufacturer: u32,
    /// Flags of the system's.
    pub flags: u32,
    /// The flags that a search looks at.
    pub flags_mask: u32,
}

/// The type of an instrument.
pub const MUSIC_DEVICE: u32 = code(*b"aumu");

/// The function of any selector, called as the type that the selector's has.
pub type AudioComponentMethod = unsafe extern "C" fn(*mut c_void, ...) -> OsStatus;

/// The table of a component's instance, with which what lies behind its pointer begins.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioComponentPlugInInterface {
    /// Opens the instance, which the system then knows by the second argument.
    pub open: Option<method!(AudioUnit)>,
    /// Closes it: the pointer is not used again.
    pub close: Option<method!()>,
    /// The function of a selector, none where there is none.
    pub lookup: Option<unsafe extern "C" fn(i16) -> Option<AudioComponentMethod>>,
    /// Null.
    pub reserved: *mut c_void,
}

/// The function of a component that the bundle names, which makes an instance to be opened.
pub type AudioComponentFactoryFunction =
    unsafe extern "C" fn(*const AudioComponentDescription) -> *mut AudioComponentPlugInInterface;

/// The selectors of the functions that Keptone has, each with the type of its function.
pub mod select {
    use core::ffi::c_void;

    use super::{
        AudioBufferList, AudioTimeStamp, AudioUnitParameterEvent, MidiEventList, MusicDeviceNoteParams, OsStatus,
        PropertyListener, RenderCallback,
    };

    /// Prepares the instance to render.
    pub const INITIALIZE: i16 = 0x0001;
    /// Takes that down.
    pub const UNINITIALIZE: i16 = 0x0002;
    /// The size of a property and whether it can be set.
    pub const GET_PROPERTY_INFO: i16 = 0x0003;
    /// A property's value.
    pub const GET_PROPERTY: i16 = 0x0004;
    /// Sets one.
    pub const SET_PROPERTY: i16 = 0x0005;
    /// A parameter's value.
    pub const GET_PARAMETER: i16 = 0x0006;
    /// Sets one.
    pub const SET_PARAMETER: i16 = 0x0007;
    /// Forgets what sounds.
    pub const RESET: i16 = 0x0009;
    /// Has a function called where a property changes.
    pub const ADD_PROPERTY_LISTENER: i16 = 0x000a;
    /// Has it called no more, whatever it is given.
    pub const REMOVE_PROPERTY_LISTENER: i16 = 0x000b;
    /// Renders.
    pub const RENDER: i16 = 0x000e;
    /// Has a function called before and after each render.
    pub const ADD_RENDER_NOTIFY: i16 = 0x000f;
    /// Has it called no more.
    pub const REMOVE_RENDER_NOTIFY: i16 = 0x0010;
    /// Gives changes of parameters inside the next render.
    pub const SCHEDULE_PARAMETERS: i16 = 0x0011;
    /// Has a listener of a property called no more, by what it is given as well.
    pub const REMOVE_PROPERTY_LISTENER_WITH_USER_DATA: i16 = 0x0012;
    /// Gives a message of MIDI 1.0's.
    pub const MIDI_EVENT: i16 = 0x0101;
    /// Gives a system-exclusive one.
    pub const SYS_EX: i16 = 0x0102;
    /// Starts a note.
    pub const START_NOTE: i16 = 0x0105;
    /// Ends one.
    pub const STOP_NOTE: i16 = 0x0106;
    /// Gives packets of the Universal MIDI Packet format.
    pub const MIDI_EVENT_LIST: i16 = 0x0107;

    /// See [`INITIALIZE`].
    pub type Initialize = method!();
    /// See [`UNINITIALIZE`].
    pub type Uninitialize = method!();
    /// See [`GET_PROPERTY_INFO`].
    pub type GetPropertyInfo = method!(u32, u32, u32, *mut u32, *mut u8);
    /// See [`GET_PROPERTY`].
    pub type GetProperty = method!(u32, u32, u32, *mut c_void, *mut u32);
    /// See [`SET_PROPERTY`].
    pub type SetProperty = method!(u32, u32, u32, *const c_void, u32);
    /// See [`GET_PARAMETER`].
    pub type GetParameter = method!(u32, u32, u32, *mut f32);
    /// See [`SET_PARAMETER`].
    pub type SetParameter = method!(u32, u32, u32, f32, u32);
    /// See [`RESET`].
    pub type Reset = method!(u32, u32);
    /// See [`ADD_PROPERTY_LISTENER`].
    pub type AddPropertyListener = method!(u32, Option<PropertyListener>, *mut c_void);
    /// See [`REMOVE_PROPERTY_LISTENER`].
    pub type RemovePropertyListener = method!(u32, Option<PropertyListener>);
    /// See [`REMOVE_PROPERTY_LISTENER_WITH_USER_DATA`].
    pub type RemovePropertyListenerWithUserData = method!(u32, Option<PropertyListener>, *mut c_void);
    /// See [`RENDER`].
    pub type Render = method!(*mut u32, *const AudioTimeStamp, u32, u32, *mut AudioBufferList);
    /// See [`ADD_RENDER_NOTIFY`].
    pub type AddRenderNotify = method!(Option<RenderCallback>, *mut c_void);
    /// See [`REMOVE_RENDER_NOTIFY`].
    pub type RemoveRenderNotify = method!(Option<RenderCallback>, *mut c_void);
    /// See [`SCHEDULE_PARAMETERS`].
    pub type ScheduleParameters = method!(*const AudioUnitParameterEvent, u32);
    /// See [`MIDI_EVENT`].
    pub type MidiEvent = method!(u32, u32, u32, u32);
    /// See [`SYS_EX`].
    pub type SysEx = method!(*const u8, u32);
    /// See [`START_NOTE`].
    pub type StartNote = method!(u32, u32, *mut u32, u32, *const MusicDeviceNoteParams);
    /// See [`STOP_NOTE`].
    pub type StopNote = method!(u32, u32, u32);
    /// See [`MIDI_EVENT_LIST`].
    pub type MidiEventLists = method!(u32, *const MidiEventList);
}

/// The numbers of errors.
pub mod error {
    use super::OsStatus;

    /// There is no such property.
    pub const INVALID_PROPERTY: OsStatus = -10879;
    /// There is no such parameter.
    pub const INVALID_PARAMETER: OsStatus = -10878;
    /// There is no such element of the scope.
    pub const INVALID_ELEMENT: OsStatus = -10877;
    /// The instance cannot be prepared.
    pub const FAILED_INITIALIZATION: OsStatus = -10875;
    /// The host asks for more frames than it said that it would.
    pub const TOO_MANY_FRAMES: OsStatus = -10874;
    /// The instance does not have its samples so.
    pub const FORMAT_NOT_SUPPORTED: OsStatus = -10868;
    /// The instance is not prepared.
    pub const UNINITIALIZED: OsStatus = -10867;
    /// The scope is none that the property or the parameter has.
    pub const INVALID_SCOPE: OsStatus = -10866;
    /// The property is one that is only read, or read while the instance is prepared.
    pub const PROPERTY_NOT_WRITABLE: OsStatus = -10865;
    /// It cannot be done now.
    pub const CANNOT_DO_IN_CURRENT_CONTEXT: OsStatus = -10863;
    /// The value is none that the property has.
    pub const INVALID_PROPERTY_VALUE: OsStatus = -10851;
    /// The property has no value now.
    pub const PROPERTY_NOT_IN_USE: OsStatus = -10850;
    /// The instance is prepared, and does not do that so.
    pub const INITIALIZED: OsStatus = -10849;
    /// An argument is none that there can be (`paramErr` of `MacErrors.h`).
    pub const PARAMETER: OsStatus = -50;
    /// The memory for it is not to be had (`memFullErr`).
    pub const MEMORY_FULL: OsStatus = -108;
}

/// The scopes of properties and of parameters.
pub mod scope {
    /// The whole instance.
    pub const GLOBAL: u32 = 0;
    /// Its inputs, of which Keptone has none.
    pub const INPUT: u32 = 1;
    /// Its outputs.
    pub const OUTPUT: u32 = 2;
    /// The groups of notes of an instrument, one for each channel.
    pub const GROUP: u32 = 3;
}

/// The properties that Keptone has.
pub mod property {
    /// The whole state, as a dictionary.
    pub const CLASS_INFO: u32 = 0;
    /// The rate of a stream.
    pub const SAMPLE_RATE: u32 = 2;
    /// The identifiers of the parameters.
    pub const PARAMETER_LIST: u32 = 3;
    /// What a parameter is, the element being its identifier.
    pub const PARAMETER_INFO: u32 = 4;
    /// How the samples of a stream lie.
    pub const STREAM_FORMAT: u32 = 8;
    /// How many elements a scope has.
    pub const ELEMENT_COUNT: u32 = 11;
    /// The latency, in seconds.
    pub const LATENCY: u32 = 12;
    /// How many channels there can be.
    pub const SUPPORTED_NUM_CHANNELS: u32 = 13;
    /// The most frames that a render has.
    pub const MAXIMUM_FRAMES_PER_SLICE: u32 = 14;
    /// The names of a parameter's values, the element being its identifier.
    pub const PARAMETER_VALUE_STRINGS: u32 = 16;
    /// For how long the instance sounds after its last input, in seconds.
    pub const TAIL_TIME: u32 = 20;
    /// How the last render that failed did.
    pub const LAST_RENDER_ERROR: u32 = 22;
    /// The editor.
    pub const COCOA_UI: u32 = 31;
    /// The text of a parameter's value.
    pub const PARAMETER_STRING_FROM_VALUE: u32 = 33;
    /// The name of a clump of parameters.
    pub const PARAMETER_CLUMP_NAME: u32 = 35;
    /// The preset that the instance has.
    pub const PRESENT_PRESET: u32 = 36;
    /// The value of a parameter's text.
    pub const PARAMETER_VALUE_FROM_STRING: u32 = 38;
    /// The names of the outputs of MIDI.
    pub const MIDI_OUTPUT_CALLBACK_INFO: u32 = 47;
    /// The function that takes what they give.
    pub const MIDI_OUTPUT_CALLBACK: u32 = 48;
    /// Whether MPE is understood.
    pub const SUPPORTS_MPE: u32 = 58;
    /// The protocol of the packets that the instance takes.
    pub const AUDIO_UNIT_MIDI_PROTOCOL: u32 = 64;
    /// How many instruments there are to choose from.
    pub const INSTRUMENT_COUNT: u32 = 1000;
    /// Whether notes start and stop by functions of their own.
    pub const SUPPORTS_START_STOP_NOTE: u32 = 1014;
}

/// Where the samples of a render lie.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioBuffer {
    /// How many channels lie in it, one frame after another.
    pub number_channels: u32,
    /// How many bytes it has.
    pub data_byte_size: u32,
    /// The samples, or null where the instance is to give its own.
    pub data: *mut c_void,
}

/// The buffers of a render, whose number the first field has.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioBufferList {
    /// How many there are.
    pub number_buffers: u32,
    /// The first of them, after which the others lie.
    pub buffers: [AudioBuffer; 1],
}

/// How the samples of a stream lie.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioStreamBasicDescription {
    /// The rate.
    pub sample_rate: f64,
    /// What they are, such as [`LINEAR_PCM`].
    pub format_id: u32,
    /// The flags of that.
    pub format_flags: u32,
    /// The bytes of a packet, which is a frame here.
    pub bytes_per_packet: u32,
    /// The frames of a packet, 1.
    pub frames_per_packet: u32,
    /// The bytes of a frame in a buffer.
    pub bytes_per_frame: u32,
    /// The channels.
    pub channels_per_frame: u32,
    /// The bits of a sample.
    pub bits_per_channel: u32,
    /// 0.
    pub reserved: u32,
}

/// Samples as they are, without any coding.
pub const LINEAR_PCM: u32 = code(*b"lpcm");
/// They are floating-point numbers.
pub const FORMAT_IS_FLOAT: u32 = 1 << 0;
/// They fill their bytes.
pub const FORMAT_IS_PACKED: u32 = 1 << 3;
/// Each channel has a buffer of its own.
pub const FORMAT_IS_NON_INTERLEAVED: u32 = 1 << 5;

/// A time in hours, minutes and frames of film.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SmpteTime {
    /// Parts of a frame.
    pub subframes: i16,
    /// How many of them a frame has.
    pub subframe_divisor: i16,
    /// The frames in all.
    pub counter: u32,
    /// The kind of time.
    pub kind: u32,
    /// Its flags.
    pub flags: u32,
    /// The hours.
    pub hours: i16,
    /// The minutes.
    pub minutes: i16,
    /// The seconds.
    pub seconds: i16,
    /// The frames.
    pub frames: i16,
}

/// When a render's first frame is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioTimeStamp {
    /// The frame, counted from one of the host's.
    pub sample_time: f64,
    /// The system's clock.
    pub host_time: u64,
    /// How fast the frames go by against their rate.
    pub rate_scalar: f64,
    /// The time of a word clock.
    pub word_clock_time: u64,
    /// The time of film.
    pub smpte_time: SmpteTime,
    /// Which of these it has.
    pub flags: u32,
    /// 0.
    pub reserved: u32,
}

/// The time stamp has its frame.
pub const SAMPLE_TIME_VALID: u32 = 1 << 0;

/// What a render says beside its samples, and a function that is called about one.
pub mod action {
    /// The render is still to come.
    pub const PRE_RENDER: u32 = 1 << 2;
    /// It is done.
    pub const POST_RENDER: u32 = 1 << 3;
    /// Its samples are all 0.
    pub const OUTPUT_IS_SILENCE: u32 = 1 << 4;
    /// It has failed.
    pub const POST_RENDER_ERROR: u32 = 1 << 8;
}

/// A function of the host's that is called about a render: what it was given to be given, the
/// flags, the time, the output, the frames and the samples.
pub type RenderCallback =
    unsafe extern "C" fn(*mut c_void, *mut u32, *const AudioTimeStamp, u32, u32, *mut AudioBufferList) -> OsStatus;

/// A function of the host's that is called where a property has changed: what it was given to be
/// given, the instance, the property, its scope and its element.
pub type PropertyListener = unsafe extern "C" fn(*mut c_void, AudioUnit, u32, u32, u32);

/// A change of a parameter inside a render.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitParameterEvent {
    /// The parameter's scope.
    pub scope: u32,
    /// Its element.
    pub element: u32,
    /// Its identifier.
    pub parameter: u32,
    /// Which of the two kinds it is.
    pub kind: u32,
    /// What it is.
    pub values: ParameterEventValues,
}

/// A new value at a frame.
pub const IMMEDIATE_EVENT: u32 = 1;
/// A line from one value to another.
pub const RAMPED_EVENT: u32 = 2;

/// The change of an [`AudioUnitParameterEvent`], by its kind.
#[repr(C)]
#[derive(Clone, Copy)]
pub union ParameterEventValues {
    /// Of a line.
    pub ramp: ParameterRamp,
    /// Of a new value.
    pub immediate: ParameterStep,
}

impl fmt::Debug for ParameterEventValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ParameterEventValues")
    }
}

/// A line of a parameter's.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterRamp {
    /// The frame at which it starts, before the render's first where it has started already.
    pub start_buffer_offset: i32,
    /// Over how many frames it goes.
    pub duration_in_frames: u32,
    /// From where.
    pub start_value: f32,
    /// To where.
    pub end_value: f32,
}

/// A new value of a parameter's.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterStep {
    /// The frame.
    pub buffer_offset: u32,
    /// The value.
    pub value: f32,
}

/// What a parameter is.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitParameterInfo {
    /// Its name as it once was, all 0.
    pub name: [c_char; 52],
    /// The name of its unit, where that is one of its own.
    pub unit_name: *const CfString,
    /// The clump of parameters to which it belongs.
    pub clump_id: u32,
    /// Its name.
    pub cf_name_string: *const CfString,
    /// Its unit.
    pub unit: u32,
    /// The least of its values.
    pub min_value: f32,
    /// The largest.
    pub max_value: f32,
    /// The one with which it begins.
    pub default_value: f32,
    /// What more there is to say of it.
    pub flags: u32,
}

/// The units of parameters.
pub mod unit {
    /// A number.
    pub const GENERIC: u32 = 0;
    /// One of several values, by its number.
    pub const INDEXED: u32 = 1;
    /// Off or on.
    pub const BOOLEAN: u32 = 2;
    /// Hertz.
    pub const HERTZ: u32 = 8;
    /// Cents.
    pub const CENTS: u32 = 9;
    /// A factor.
    pub const LINEAR_GAIN: u32 = 14;
}

/// The flags of an [`AudioUnitParameterInfo`].
pub mod flag {
    /// The host releases the names.
    pub const CF_NAME_RELEASE: u32 = 1 << 4;
    /// It belongs to a clump.
    pub const HAS_CLUMP: u32 = 1 << 20;
    /// Its values have texts.
    pub const VALUES_HAVE_STRINGS: u32 = 1 << 21;
    /// Steps of a controller's seven bits are too coarse for it.
    pub const IS_HIGH_RESOLUTION: u32 = 1 << 23;
    /// It can go in lines.
    pub const CAN_RAMP: u32 = 1 << 25;
    /// It has a name.
    pub const HAS_CF_NAME_STRING: u32 = 1 << 27;
    /// It can be read.
    pub const IS_READABLE: u32 = 1 << 30;
    /// It can be set.
    pub const IS_WRITABLE: u32 = 1 << 31;
}

/// The name of a clump, which a host asks for by its identifier.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitParameterNameInfo {
    /// The clump.
    pub id: u32,
    /// How long the name is to be, −1 for as long as it is.
    pub desired_length: i32,
    /// The name, which the host releases.
    pub name: *const CfString,
}

/// The editor, by a class whose objects make views of it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitCocoaViewInfo {
    /// Where the bundle lies in which the class is, which the host releases.
    pub bundle: *const CfUrl,
    /// The names of such classes, of which there is one, which the host releases.
    pub class: [*const CfString; 1],
}

/// The text of a parameter's value, which a host asks for.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitParameterStringFromValue {
    /// The parameter.
    pub parameter: u32,
    /// The value, or null for the one that it has.
    pub value: *const f32,
    /// The text, which the host releases.
    pub string: *const CfString,
}

/// The value of a parameter's text, which a host asks for.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitParameterValueFromString {
    /// The parameter.
    pub parameter: u32,
    /// The text.
    pub string: *const CfString,
    /// The value.
    pub value: f32,
}

/// A preset.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AuPreset {
    /// Its number, below 0 for one of the user's.
    pub number: i32,
    /// Its name.
    pub name: *const CfString,
}

/// How many channels there can be together.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuChannelInfo {
    /// Of the input.
    pub in_channels: i16,
    /// Of the output.
    pub out_channels: i16,
}

/// The keys of the dictionary that is an instance's state, and what is told of its preset.
pub mod preset {
    use core::ffi::CStr;

    /// The version of the dictionary's form, 0.
    pub const VERSION: &CStr = c"version";
    /// The component's type.
    pub const KIND: &CStr = c"type";
    /// Its subtype.
    pub const SUBTYPE: &CStr = c"subtype";
    /// Its maker.
    pub const MANUFACTURER: &CStr = c"manufacturer";
    /// The preset's name.
    pub const NAME: &CStr = c"name";
}

/// A message of MIDI 1.0's, or several, as `CoreMIDI` has them.
#[repr(C, packed(4))]
#[derive(Debug, Clone, Copy)]
pub struct MidiPacket {
    /// The frame, from the render's first.
    pub time_stamp: u64,
    /// How many bytes it has, those that follow the structure's own included.
    pub length: u16,
    /// The bytes.
    pub data: [u8; 256],
}

/// Packets that lie one after another.
#[repr(C, packed(4))]
#[derive(Debug, Clone, Copy)]
pub struct MidiPacketList {
    /// How many there are.
    pub num_packets: u32,
    /// The first of them.
    pub packet: [MidiPacket; 1],
}

/// Words of the Universal MIDI Packet format.
#[repr(C, packed(4))]
#[derive(Debug, Clone, Copy)]
pub struct MidiEventPacket {
    /// The frame, from the offset that its list has.
    pub time_stamp: u64,
    /// How many words it has.
    pub word_count: u32,
    /// The words, as many as there are.
    pub words: [u32; 64],
}

/// Such packets, one after another, each as long as its words are many.
#[repr(C, packed(4))]
#[derive(Debug, Clone, Copy)]
pub struct MidiEventList {
    /// The protocol of what is in them.
    pub protocol: i32,
    /// How many there are.
    pub num_packets: u32,
    /// The first of them.
    pub packet: [MidiEventPacket; 1],
}

/// The protocol of MIDI 2.0.
pub const MIDI_2: i32 = 2;

/// A function of the host's that takes what an output of MIDI gives in a render: what it was given
/// to be given, the render's time, the output and the packets.
pub type MidiOutputCallback =
    unsafe extern "C" fn(*mut c_void, *const AudioTimeStamp, u32, *const MidiPacketList) -> OsStatus;

/// What a host sets to have that function called.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AuMidiOutputCallbackStruct {
    /// The function, or none.
    pub callback: Option<MidiOutputCallback>,
    /// What it is given.
    pub user_data: *mut c_void,
}

/// A note that the host starts by a function.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MusicDeviceNoteParams {
    /// How many numbers there are: these two, and those of controls.
    pub arg_count: u32,
    /// The pitch as a key, whose fraction is a part of a semitone.
    pub pitch: f32,
    /// The velocity, from 0 to 127.
    pub velocity: f32,
    /// The first control, where there is one.
    pub controls: [NoteParamsControlValue; 1],
}

/// A parameter of a note that starts.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteParamsControlValue {
    /// Which.
    pub id: u32,
    /// Its value.
    pub value: f32,
}

/// A parameter of an instance's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitParameter {
    /// The instance.
    pub audio_unit: AudioUnit,
    /// The parameter.
    pub parameter: u32,
    /// Its scope.
    pub scope: u32,
    /// Its element.
    pub element: u32,
}

/// Something that has happened to an instance, which a listener of the host's hears of.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioUnitEvent {
    /// What.
    pub kind: u32,
    /// To which parameter or property: the two lie alike.
    pub parameter: AudioUnitParameter,
}

/// A parameter has another value.
pub const PARAMETER_VALUE_CHANGE: u32 = 0;
/// A user begins to move a parameter.
pub const BEGIN_PARAMETER_CHANGE_GESTURE: u32 = 1;
/// The user has moved it.
pub const END_PARAMETER_CHANGE_GESTURE: u32 = 2;
/// Any parameter, in the place of its identifier.
pub const ANY_PARAMETER: u32 = u32::MAX;

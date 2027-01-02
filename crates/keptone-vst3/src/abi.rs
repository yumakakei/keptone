// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! VST 3's binary interface \[VST3-C-API\], as far as Keptone speaks it: its structures, the tables
//! of functions of its interfaces, their identifiers and its constants, declared by hand after the
//! header of the C API of version 3.8.1, each under its name there without `Steinberg_` and `Vst_`.
//!
//! `tests/layout.rs` writes the size, the alignment, the offsets and the types of all of it, as
//! Rust has them, into a C23 program, which Clang holds against the header.
//!
//! An object is known by pointers to its interfaces, each of which points at a structure that
//! begins with the pointer to the interface's table ([`Interface`]). Every table begins with the
//! three functions of [`FUnknownVtbl`]: whoever holds a pointer counts among the object's holders,
//! and asks it for its other interfaces by their identifiers. A function of a table is an `Option`,
//! none where the pointer is null; it is given the interface's own pointer first, and called on the
//! threads that the headers say: the main one, or that which processes.

use core::ffi::{CStr, c_char, c_void};
use core::fmt;

#[cfg(windows)]
mod com;
#[cfg(not(windows))]
mod plain;

#[cfg(windows)]
use com as system;
#[cfg(not(windows))]
use plain as system;

/// A function of an interface, with the arguments after the interface's own pointer and the result
/// that it has.
macro_rules! method {
    ($($argument:ty),* $(,)? => $result:ty) => {
        Option<unsafe extern "system" fn(*mut c_void $(, $argument)*) -> $result>
    };
}

/// The identifier of an interface or of a class.
pub type Tuid = [c_char; 16];

/// An identifier of its four words.
#[must_use]
pub const fn uid(words: [u32; 4]) -> Tuid {
    let bytes = system::bytes(words);
    let mut uid = [0; 16];
    let mut n = 0;
    while n < bytes.len() {
        uid[n] = c_char::from_ne_bytes([bytes[n]]);
        n += 1;
    }
    uid
}

/// What a function says of its call.
pub type Tresult = i32;

/// A result by its bits.
const fn result(bits: u32) -> Tresult {
    bits.cast_signed()
}

/// It is done, or yes.
pub const OK: Tresult = 0;
/// No.
pub const FALSE: Tresult = 1;
/// The object has no interface of the identifier.
pub const NO_INTERFACE: Tresult = result(system::NO_INTERFACE);
/// An argument is none that there can be.
pub const INVALID_ARGUMENT: Tresult = result(system::INVALID_ARGUMENT);
/// The object does not do that.
pub const NOT_IMPLEMENTED: Tresult = result(system::NOT_IMPLEMENTED);
/// It cannot, by no fault of the caller's.
pub const INTERNAL_ERROR: Tresult = result(system::INTERNAL_ERROR);
/// The object is in a state in which it does not do that.
pub const NOT_INITIALIZED: Tresult = result(system::NOT_INITIALIZED);
/// The memory for it is not to be had.
pub const OUT_OF_MEMORY: Tresult = result(system::OUT_OF_MEMORY);

/// A unit of a text in UTF-16.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Char16(pub u16);

/// A text in UTF-16 with its last, 0.
pub type String128 = [Char16; 128];

/// What a pointer to an interface points at.
#[repr(C)]
#[derive(Debug)]
pub struct Interface<T> {
    /// The table of its functions.
    pub vtbl: *mut T,
}

/// The three functions with which every table begins.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FUnknownVtbl {
    /// Another interface of the object, by its identifier, whose holder the caller then is.
    pub query_interface: method!(*const c_char, *mut *mut c_void => Tresult),
    /// One holder more, and how many there are.
    pub add_ref: method!(=> u32),
    /// One less, and how many there are left: none once the object is gone.
    pub release: method!(=> u32),
}

/// The identifier of [`FUnknown`].
pub const FUNKNOWN: Tuid = uid([0, 0, 0xc000_0000, 0x46]);

/// Any interface.
pub type FUnknown = Interface<FUnknownVtbl>;

/// A stream of a host's, from which a state is read or into which one is written.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IBStreamVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Reads so many bytes at most, and says how many it has read.
    pub read: method!(*mut c_void, i32, *mut i32 => Tresult),
    /// Writes so many, and says how many it has written.
    pub write: method!(*mut c_void, i32, *mut i32 => Tresult),
    /// Goes to a place, counted from the beginning, from where it is or from the end, and says
    /// which that is.
    pub seek: method!(i64, i32, *mut i64 => Tresult),
    /// Says where it is.
    pub tell: method!(*mut i64 => Tresult),
}

/// The identifier of [`IBStream`].
pub const IBSTREAM: Tuid = uid([0xc3bf_6ea2, 0x3099_4752, 0x9b6b_f990, 0x1ee3_3e9b]);

/// See [`IBStreamVtbl`].
pub type IBStream = Interface<IBStreamVtbl>;

/// Who made a library.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PFactoryInfo {
    /// The maker's name.
    pub vendor: [c_char; 64],
    /// The maker's page.
    pub url: [c_char; 256],
    /// Where the maker is written to.
    pub email: [c_char; 128],
    /// [`FACTORY_IS_UNICODE`].
    pub flags: i32,
}

/// The library's texts are in UTF-16, where a function asks for them.
pub const FACTORY_IS_UNICODE: i32 = 1 << 4;

/// A class of a library's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PClassInfo {
    /// Its identifier.
    pub cid: Tuid,
    /// [`MANY_INSTANCES`].
    pub cardinality: i32,
    /// The kind of class that it is.
    pub category: [c_char; 32],
    /// Its name.
    pub name: [c_char; 64],
}

/// There may be as many objects of the class as a host makes.
pub const MANY_INSTANCES: i32 = i32::MAX;

/// The category of a component that processes audio, `kVstAudioEffectClass` of the C++ API's
/// `ivstaudioprocessor.h`, which the C API's header leaves out.
pub const AUDIO_EFFECT_CLASS: &CStr = c"Audio Module Class";

/// A class, with more of it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PClassInfo2 {
    /// As [`PClassInfo::cid`].
    pub cid: Tuid,
    /// As [`PClassInfo::cardinality`].
    pub cardinality: i32,
    /// As [`PClassInfo::category`].
    pub category: [c_char; 32],
    /// As [`PClassInfo::name`].
    pub name: [c_char; 64],
    /// [`SIMPLE_MODE_SUPPORTED`], or none.
    pub class_flags: u32,
    /// The kinds of plugin that it is, `|` between them.
    pub sub_categories: [c_char; 128],
    /// The maker's name.
    pub vendor: [c_char; 64],
    /// The plugin's version.
    pub version: [c_char; 64],
    /// The version of the interface that it speaks.
    pub sdk_version: [c_char; 64],
}

/// The same with its texts in UTF-16.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PClassInfoW {
    /// As [`PClassInfo::cid`].
    pub cid: Tuid,
    /// As [`PClassInfo::cardinality`].
    pub cardinality: i32,
    /// As [`PClassInfo::category`].
    pub category: [c_char; 32],
    /// As [`PClassInfo::name`].
    pub name: [Char16; 64],
    /// As [`PClassInfo2::class_flags`].
    pub class_flags: u32,
    /// As [`PClassInfo2::sub_categories`].
    pub sub_categories: [c_char; 128],
    /// As [`PClassInfo2::vendor`].
    pub vendor: [Char16; 64],
    /// As [`PClassInfo2::version`].
    pub version: [Char16; 64],
    /// As [`PClassInfo2::sdk_version`].
    pub sdk_version: [Char16; 64],
}

/// The component does without a controller where a host asks for nothing but its sound.
pub const SIMPLE_MODE_SUPPORTED: u32 = 1 << 1;
/// An instrument that is a synthesizer.
pub const INSTRUMENT_SYNTH: &CStr = c"Instrument|Synth";
/// The version of the interface that these declarations follow.
pub const SDK_VERSION: &CStr = c"VST 3.8.1";

/// The factory of a library's classes, whose functions are called from any thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IPluginFactory3Vtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Who made the library.
    pub get_factory_info: method!(*mut PFactoryInfo => Tresult),
    /// How many classes there are.
    pub count_classes: method!(=> i32),
    /// What the class at a place is.
    pub get_class_info: method!(i32, *mut PClassInfo => Tresult),
    /// An object of the class of an identifier, by its interface of another.
    pub create_instance: method!(*const c_char, *const c_char, *mut *mut c_void => Tresult),
    /// What the class at a place is, with more of it.
    pub get_class_info2: method!(i32, *mut PClassInfo2 => Tresult),
    /// The same in UTF-16.
    pub get_class_info_unicode: method!(i32, *mut PClassInfoW => Tresult),
    /// Gives the library its host.
    pub set_host_context: method!(*mut FUnknown => Tresult),
}

/// The identifiers of the factory's interface and of the two that are its beginning.
pub const IPLUGIN_FACTORY: Tuid = uid([0x7a4d_811c, 0x5211_4a1f, 0xaed9_d2ee, 0x0b43_bf9f]);
/// See [`IPLUGIN_FACTORY`].
pub const IPLUGIN_FACTORY2: Tuid = uid([0x0007_b650, 0xf24b_4c0b, 0xa464_edb9, 0xf00b_2abb]);
/// See [`IPLUGIN_FACTORY`].
pub const IPLUGIN_FACTORY3: Tuid = uid([0x4555_a2ab, 0xc123_4e57, 0x9b12_2910, 0x3687_8931]);

/// See [`IPluginFactory3Vtbl`].
pub type IPluginFactory3 = Interface<IPluginFactory3Vtbl>;

/// The buses of audio.
pub const AUDIO: i32 = 0;
/// Those of events.
pub const EVENT: i32 = 1;
/// The buses that go in.
pub const INPUT: i32 = 0;
/// Those that go out.
pub const OUTPUT: i32 = 1;

/// [`INPUT`] or [`OUTPUT`], where the header has it as the type of its enumeration, which has a sign
/// on Windows alone.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusDirections(pub i32);

/// A bus.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct BusInfo {
    /// [`AUDIO`] or [`EVENT`].
    pub media_type: i32,
    /// [`INPUT`] or [`OUTPUT`].
    pub direction: i32,
    /// Its channels.
    pub channel_count: i32,
    /// Its name.
    pub name: String128,
    /// [`MAIN`].
    pub bus_type: i32,
    /// [`DEFAULT_ACTIVE`].
    pub flags: u32,
}

/// A bus that is no side chain's.
pub const MAIN: i32 = 0;
/// A bus that a host is to activate unless it is asked otherwise.
pub const DEFAULT_ACTIVE: u32 = 1;

/// A channel of a bus, or all of its channels, at −1.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoutingInfo {
    /// [`AUDIO`] or [`EVENT`].
    pub media_type: i32,
    /// The bus's place.
    pub bus_index: i32,
    /// The channel.
    pub channel: i32,
}

/// The part of a plugin that has its buses and its state, whose functions are the main thread's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IComponentVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Called once before anything else, with the host.
    pub initialize: method!(*mut FUnknown => Tresult),
    /// Called after everything else but the release.
    pub terminate: method!(=> Tresult),
    /// The class of its controller, where that is another object.
    pub get_controller_class_id: method!(*mut c_char => Tresult),
    /// How it is used, before `initialize`.
    pub set_io_mode: method!(i32 => Tresult),
    /// How many buses of a kind and a direction there are.
    pub get_bus_count: method!(i32, i32 => i32),
    /// What the one at a place is.
    pub get_bus_info: method!(i32, i32, i32, *mut BusInfo => Tresult),
    /// To which output a channel of an input goes.
    pub get_routing_info: method!(*mut RoutingInfo, *mut RoutingInfo => Tresult),
    /// Has a bus be used, or not.
    pub activate_bus: method!(i32, i32, i32, u8 => Tresult),
    /// Prepares it for blocks, or ends that.
    pub set_active: method!(u8 => Tresult),
    /// Gives it its state.
    pub set_state: method!(*mut IBStream => Tresult),
    /// Asks for its state.
    pub get_state: method!(*mut IBStream => Tresult),
}

/// The identifier of [`IComponent`].
pub const ICOMPONENT: Tuid = uid([0xe831_ff31, 0xf2d5_4301, 0x928e_bbee, 0x2569_7802]);
/// The identifier of the beginning that it shares with [`IEditController`].
pub const IPLUGIN_BASE: Tuid = uid([0x2288_8ddb, 0x156e_45ae, 0x8358_b348, 0x0819_0625]);

/// See [`IComponentVtbl`].
pub type IComponent = Interface<IComponentVtbl>;

/// How blocks are to be rendered.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ProcessSetup {
    /// As they sound, ahead of that, or offline.
    pub process_mode: i32,
    /// [`SAMPLE_32`] or [`SAMPLE_64`].
    pub symbolic_sample_size: i32,
    /// The samples of the longest.
    pub max_samples_per_block: i32,
    /// The sample rate.
    pub sample_rate: f64,
}

/// Samples of 32 bits.
pub const SAMPLE_32: i32 = 0;
/// Samples of 64 bits.
pub const SAMPLE_64: i32 = 1;

/// The channels of a bus in a block.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioBusBuffers {
    /// How many there are.
    pub num_channels: i32,
    /// A bit for each whose samples are all 0.
    pub silence_flags: u64,
    /// Their samples, of the size that the block says.
    pub channel_buffers: *mut *mut c_void,
}

/// The one speaker, in the middle.
pub const SPEAKER_MONO: u64 = 1 << 19;
/// The left one and the right one.
pub const SPEAKER_STEREO: u64 = 3;

/// The values that a parameter has in a block, each at its sample.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IParamValueQueueVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// The parameter.
    pub get_parameter_id: method!(=> u32),
    /// How many there are.
    pub get_point_count: method!(=> i32),
    /// The one at a place, by its sample and its value.
    pub get_point: method!(i32, *mut i32, *mut f64 => Tresult),
    /// One more, and its place.
    pub add_point: method!(i32, f64, *mut i32 => Tresult),
}

/// The identifier of [`IParamValueQueue`].
pub const IPARAM_VALUE_QUEUE: Tuid = uid([0x0126_3a18, 0xed07_4f6f, 0x98c9_d356, 0x4686_f9ba]);

/// See [`IParamValueQueueVtbl`].
pub type IParamValueQueue = Interface<IParamValueQueueVtbl>;

/// The parameters that change in a block.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IParameterChangesVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// How many there are.
    pub get_parameter_count: method!(=> i32),
    /// The values of the one at a place.
    pub get_parameter_data: method!(i32 => *mut IParamValueQueue),
    /// Those of one more, by its identifier, and its place.
    pub add_parameter_data: method!(*const u32, *mut i32 => *mut IParamValueQueue),
}

/// The identifier of [`IParameterChanges`].
pub const IPARAMETER_CHANGES: Tuid = uid([0xa477_9663, 0x0bb6_4a56, 0xb443_84a8, 0x466f_eb9d]);

/// See [`IParameterChangesVtbl`].
pub type IParameterChanges = Interface<IParameterChangesVtbl>;

/// A note's start.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NoteOnEvent {
    /// Its channel, from 0.
    pub channel: i16,
    /// Its key.
    pub pitch: i16,
    /// How far from its key's pitch it is, in cents.
    pub tuning: f32,
    /// Its velocity, from 0 to 1.
    pub velocity: f32,
    /// How long it is to be, if the host knows.
    pub length: i32,
    /// Its identifier, or −1.
    pub note_id: i32,
}

/// A note's release.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NoteOffEvent {
    /// Its channel, from 0.
    pub channel: i16,
    /// Its key.
    pub pitch: i16,
    /// The release's velocity.
    pub velocity: f32,
    /// The note's identifier, or −1.
    pub note_id: i32,
    /// As the start's.
    pub tuning: f32,
}

/// Bytes, of the kind [`MIDI_SYSEX`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DataEvent {
    /// How many there are.
    pub size: u32,
    /// Of what kind they are.
    pub kind: u32,
    /// The first.
    pub bytes: *const u8,
}

/// A system-exclusive message.
pub const MIDI_SYSEX: u32 = 0;

/// The pressure of a note's key.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PolyPressureEvent {
    /// The note's channel, from 0.
    pub channel: i16,
    /// Its key.
    pub pitch: i16,
    /// The pressure, from 0 to 1.
    pub pressure: f32,
    /// The note's identifier, or −1.
    pub note_id: i32,
}

/// An expression of a note.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NoteExpressionValueEvent {
    /// Which.
    pub type_id: u32,
    /// The note's identifier.
    pub note_id: i32,
    /// Its value, from 0 to 1.
    pub value: f64,
}

/// A text of a note's, which is the largest of what an event may be.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NoteExpressionTextEvent {
    /// Which.
    pub type_id: u32,
    /// The note's identifier.
    pub note_id: i32,
    /// The units of the text.
    pub text_len: u32,
    /// The first.
    pub text: *const Char16,
}

/// What an event is, by its kind.
#[repr(C)]
#[derive(Clone, Copy)]
pub union EventData {
    /// Of [`NOTE_ON`].
    pub note_on: NoteOnEvent,
    /// Of [`NOTE_OFF`].
    pub note_off: NoteOffEvent,
    /// Of [`DATA`].
    pub data: DataEvent,
    /// Of [`POLY_PRESSURE`].
    pub poly_pressure: PolyPressureEvent,
    /// Of [`NOTE_EXPRESSION_VALUE`].
    pub note_expression_value: NoteExpressionValueEvent,
    /// Of a kind that Keptone passes over.
    pub note_expression_text: NoteExpressionTextEvent,
}

impl fmt::Debug for EventData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Which it is its event says.
        formatter.write_str("EventData")
    }
}

/// An event of a block.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Event {
    /// The place of its bus.
    pub bus_index: i32,
    /// Its sample.
    pub sample_offset: i32,
    /// Its place in the project.
    pub ppq_position: f64,
    /// Whether it is played as it sounds.
    pub flags: u16,
    /// Its kind.
    pub kind: u16,
    /// What it is.
    pub data: EventData,
}

/// See [`NoteOnEvent`].
pub const NOTE_ON: u16 = 0;
/// See [`NoteOffEvent`].
pub const NOTE_OFF: u16 = 1;
/// See [`DataEvent`].
pub const DATA: u16 = 2;
/// See [`PolyPressureEvent`].
pub const POLY_PRESSURE: u16 = 3;
/// See [`NoteExpressionValueEvent`].
pub const NOTE_EXPRESSION_VALUE: u16 = 4;

/// The events of a block, in their order.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IEventListVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// How many there are.
    pub get_event_count: method!(=> i32),
    /// The one at a place.
    pub get_event: method!(i32, *mut Event => Tresult),
    /// One more.
    pub add_event: method!(*mut Event => Tresult),
}

/// The identifier of [`IEventList`].
pub const IEVENT_LIST: Tuid = uid([0x3a2c_4214, 0x3463_49fe, 0xb2c4_f397, 0xb969_5a44]);

/// See [`IEventListVtbl`].
pub type IEventList = Interface<IEventListVtbl>;

/// A chord of the project's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Chord {
    /// Its key.
    pub key_note: u8,
    /// Its root.
    pub root_note: u8,
    /// Its notes.
    pub chord_mask: i16,
}

/// A rate of pictures.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FrameRate {
    /// How many there are in a second.
    pub frames_per_second: u32,
    /// How they are counted.
    pub flags: u32,
}

/// Where a block is in time.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ProcessContext {
    /// Which of the rest are there, [`CONTINUOUS_TIME_VALID`] among them.
    pub state: u32,
    /// The sample rate.
    pub sample_rate: f64,
    /// The block's first sample in the project.
    pub project_time_samples: i64,
    /// The system's time.
    pub system_time: i64,
    /// The block's first sample in a count that goes on whatever the project does.
    pub continous_time_samples: i64,
    /// The first sample's place in the project's quarter notes.
    pub project_time_music: f64,
    /// The bar's.
    pub bar_position_music: f64,
    /// The cycle's start.
    pub cycle_start_music: f64,
    /// Its end.
    pub cycle_end_music: f64,
    /// The quarter notes in a minute.
    pub tempo: f64,
    /// How many notes a bar has.
    pub time_sig_numerator: i32,
    /// Of what length.
    pub time_sig_denominator: i32,
    /// The chord.
    pub chord: Chord,
    /// The pictures' offset.
    pub smpte_offset_subframes: i32,
    /// The pictures' rate.
    pub frame_rate: FrameRate,
    /// The samples to the next of MIDI's clocks.
    pub samples_to_next_clock: i32,
}

/// [`ProcessContext::continous_time_samples`] is there.
pub const CONTINUOUS_TIME_VALID: u32 = 1 << 17;

/// A block.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ProcessData {
    /// As [`ProcessSetup::process_mode`].
    pub process_mode: i32,
    /// As [`ProcessSetup::symbolic_sample_size`].
    pub symbolic_sample_size: i32,
    /// Its samples.
    pub num_samples: i32,
    /// How many buses of audio go in.
    pub num_inputs: i32,
    /// How many go out.
    pub num_outputs: i32,
    /// Those that go in.
    pub inputs: *mut AudioBusBuffers,
    /// Those that go out.
    pub outputs: *mut AudioBusBuffers,
    /// The parameters that the host changes.
    pub input_parameter_changes: *mut IParameterChanges,
    /// Those that the plugin changes, where the host asks for them.
    pub output_parameter_changes: *mut IParameterChanges,
    /// The events that go in.
    pub input_events: *mut IEventList,
    /// Those that go out, where the host asks for them.
    pub output_events: *mut IEventList,
    /// Where the block is in time.
    pub process_context: *mut ProcessContext,
}

/// The part of a plugin that renders.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IAudioProcessorVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Has the buses of audio have these speakers, or says that they cannot.
    pub set_bus_arrangements: method!(*mut u64, i32, *mut u64, i32 => Tresult),
    /// The speakers of a bus.
    pub get_bus_arrangement: method!(i32, i32, *mut u64 => Tresult),
    /// Whether it renders samples of a size.
    pub can_process_sample_size: method!(i32 => Tresult),
    /// The samples by which its output comes late.
    pub get_latency_samples: method!(=> u32),
    /// How blocks are to be rendered, while it is not active.
    pub setup_processing: method!(*mut ProcessSetup => Tresult),
    /// Blocks come from now on, or no more; on either thread.
    pub set_processing: method!(u8 => Tresult),
    /// Renders one, on the thread that processes.
    pub process: method!(*mut ProcessData => Tresult),
    /// The samples for which it sounds on once nothing comes any longer.
    pub get_tail_samples: method!(=> u32),
}

/// The identifier of [`IAudioProcessor`].
pub const IAUDIO_PROCESSOR: Tuid = uid([0x4204_3f99, 0xb7da_453c, 0xa569_e79d, 0x9aae_c33d]);

/// See [`IAudioProcessorVtbl`].
pub type IAudioProcessor = Interface<IAudioProcessorVtbl>;

/// It may sound on for ever.
pub const INFINITE_TAIL: u32 = u32::MAX;

/// What a plugin needs to know of where a block is in time.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IProcessContextRequirementsVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// It, [`NEEDS_CONTINUOUS_TIME`] and its like.
    pub get_process_context_requirements: method!(=> u32),
}

/// The identifier of [`IProcessContextRequirements`].
pub const IPROCESS_CONTEXT_REQUIREMENTS: Tuid = uid([0x2a65_4303, 0xef76_4e3d, 0x95b5_fe83, 0x730e_f6d0]);

/// See [`IProcessContextRequirementsVtbl`].
pub type IProcessContextRequirements = Interface<IProcessContextRequirementsVtbl>;

/// The count of samples that goes on whatever the project does.
pub const NEEDS_CONTINUOUS_TIME: u32 = 1 << 1;

/// What a parameter is.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ParameterInfo {
    /// Its identifier, below 2³¹.
    pub id: u32,
    /// Its name.
    pub title: String128,
    /// A shorter one.
    pub short_title: String128,
    /// What its values are counted in.
    pub units: String128,
    /// 0 for a number, and one less than the values of any other.
    pub step_count: i32,
    /// Its value at the start, normalized.
    pub default_normalized_value: f64,
    /// The unit to which it belongs.
    pub unit_id: i32,
    /// [`CAN_AUTOMATE`] and its like.
    pub flags: i32,
}

/// A host may record how it moves.
pub const CAN_AUTOMATE: i32 = 1;
/// Only the plugin changes it.
pub const IS_READ_ONLY: i32 = 1 << 1;
/// Its values are the names of a list.
pub const IS_LIST: i32 = 1 << 3;
/// A host does not show it.
pub const IS_HIDDEN: i32 = 1 << 4;
/// Its values are the programs of its unit's list.
pub const IS_PROGRAM_CHANGE: i32 = 1 << 15;
/// The identifier that is no parameter's.
pub const NO_PARAMETER: u32 = u32::MAX;

/// The edges of a view, in the pixels of its windows' system.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ViewRect {
    /// The left one.
    pub left: i32,
    /// The upper one.
    pub top: i32,
    /// The right one, which is beyond the last pixel.
    pub right: i32,
    /// The lower one, as the right one.
    pub bottom: i32,
}

/// The name of the view that a controller has.
pub const EDITOR: &CStr = c"editor";
/// The windows of Windows'.
pub const HWND: &CStr = c"HWND";
/// The views of AppKit's.
pub const NS_VIEW: &CStr = c"NSView";
/// The windows of X11's, the pointer to one of which is its number.
pub const X11_EMBED_WINDOW_ID: &CStr = c"X11EmbedWindowID";
/// The surfaces of a host that is a compositor of Wayland's, the pointer to one of which is libwayland's.
pub const WAYLAND_SURFACE_ID: &CStr = c"WaylandSurfaceID";

/// A view in a window of the host's, whose functions are the main thread's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IPlugViewVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Whether it can lie in a kind of windows.
    pub is_platform_type_supported: method!(*const c_char => Tresult),
    /// Puts it into a window of a kind.
    pub attached: method!(*mut c_void, *const c_char => Tresult),
    /// Takes it out of that.
    pub removed: method!(=> Tresult),
    /// Gives it a turn of the wheel, and hears whether it had a use for it.
    pub on_wheel: method!(f32 => Tresult),
    /// The same with a key that goes down: its character, its code and what is held beside it.
    pub on_key_down: method!(Char16, i16, i16 => Tresult),
    /// The same with one that comes up.
    pub on_key_up: method!(Char16, i16, i16 => Tresult),
    /// Asks for its size.
    pub get_size: method!(*mut ViewRect => Tresult),
    /// Says that its window has another.
    pub on_size: method!(*mut ViewRect => Tresult),
    /// Says whether it hears the keys now.
    pub on_focus: method!(u8 => Tresult),
    /// Gives it what the host puts it in, or takes that away.
    pub set_frame: method!(*mut IPlugFrame => Tresult),
    /// Whether it can have another size.
    pub can_resize: method!(=> Tresult),
    /// Changes a size into one that it can have.
    pub check_size_constraint: method!(*mut ViewRect => Tresult),
}

/// The identifier of [`IPlugView`].
pub const IPLUG_VIEW: Tuid = uid([0x5bc3_2507, 0xd060_49ea, 0xa615_1b52, 0x2b75_5b29]);

/// See [`IPlugViewVtbl`].
pub type IPlugView = Interface<IPlugViewVtbl>;

/// What a host puts a view in.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IPlugFrameVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Asks for another size of a view, which the host then gives it.
    pub resize_view: method!(*mut IPlugView, *mut ViewRect => Tresult),
}

/// The identifier of [`IPlugFrame`].
pub const IPLUG_FRAME: Tuid = uid([0x367f_af01, 0xafa9_4693, 0x8d4d_a2a0, 0xed08_82a3]);

/// See [`IPlugFrameVtbl`].
pub type IPlugFrame = Interface<IPlugFrameVtbl>;

/// Whom a run loop calls once a file has something to read.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IEventHandlerVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Tells it of the file, by its descriptor.
    pub on_fd_is_set: method!(i32 => ()),
}

/// See [`IEventHandlerVtbl`].
pub type IEventHandler = Interface<IEventHandlerVtbl>;

/// Whom a run loop calls time and again.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ITimerHandlerVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Calls it.
    pub on_timer: method!(=> ()),
}

/// The identifier of [`ITimerHandler`].
pub const ITIMER_HANDLER: Tuid = uid([0x10bd_d94f, 0x4142_4774, 0x821f_ad8f, 0xeca7_2ca9]);

/// See [`ITimerHandlerVtbl`].
pub type ITimerHandler = Interface<ITimerHandlerVtbl>;

/// The run loop of the main thread that a host on Linux has for its plugins, as that system has none.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IRunLoopVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Has it call a handler whenever a file of a descriptor has something to read.
    pub register_event_handler: method!(*mut IEventHandler, i32 => Tresult),
    /// Has it call that no more.
    pub unregister_event_handler: method!(*mut IEventHandler => Tresult),
    /// Has it call a handler each time that so many milliseconds have gone by.
    pub register_timer: method!(*mut ITimerHandler, u64 => Tresult),
    /// Has it call that no more.
    pub unregister_timer: method!(*mut ITimerHandler => Tresult),
}

/// The identifier of [`IRunLoop`].
pub const IRUN_LOOP: Tuid = uid([0x18c3_5366, 0x9776_4f1a, 0x9c5b_8385, 0x7a87_1389]);

/// See [`IRunLoopVtbl`].
pub type IRunLoop = Interface<IRunLoopVtbl>;

/// What a host is to its plugins, as they are initialized.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IHostApplicationVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Its name.
    pub get_name: method!(*mut Char16 => Tresult),
    /// Makes an object of a class, or gives the one that there is, by the interface of an identifier. Neither
    /// identifier is written to, though the format does not say so.
    pub create_instance: method!(*mut c_char, *mut c_char, *mut *mut c_void => Tresult),
}

/// The identifier of [`IHostApplication`].
pub const IHOST_APPLICATION: Tuid = uid([0x58e5_95cc, 0xdb2d_4969, 0x8b6a_af8c, 0x36a6_64e5]);

/// See [`IHostApplicationVtbl`].
pub type IHostApplication = Interface<IHostApplicationVtbl>;

/// A host that is a compositor of Wayland's to its plugins, whose functions are the main thread's. The header of
/// the format's C API has neither this one nor the next.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IWaylandHostVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Opens a connection to it, `wl_display`.
    pub open_wayland_connection: method!(=> *mut c_void),
    /// Closes one.
    pub close_wayland_connection: method!(*mut c_void => Tresult),
}

/// The identifier of [`IWaylandHost`], and of the class by which a host has it.
pub const IWAYLAND_HOST: Tuid = uid([0x5e95_82ee, 0x8659_4652, 0xb213_678e, 0x7f1a_705e]);

/// See [`IWaylandHostVtbl`].
pub type IWaylandHost = Interface<IWaylandHostVtbl>;

/// What such a host puts a view in, another interface of its [`IPlugFrame`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IWaylandFrameVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// The surface of which the view's is to be a part, `wl_surface`, on a connection of the view's.
    pub get_wayland_surface: method!(*mut c_void => *mut c_void),
    /// The one by which menus open, `xdg_surface`, and where it lies about the view.
    pub get_parent_surface: method!(*mut ViewRect, *mut c_void => *mut c_void),
    /// The window that has the view in it, `xdg_toplevel`.
    pub get_parent_toplevel: method!(*mut c_void => *mut c_void),
}

/// The identifier of [`IWaylandFrame`].
pub const IWAYLAND_FRAME: Tuid = uid([0x809f_aec6, 0x231c_4ffa, 0x98ed_046c, 0x6e9e_2003]);

/// See [`IWaylandFrameVtbl`].
pub type IWaylandFrame = Interface<IWaylandFrameVtbl>;

/// A view that takes the scale of its windows from its host.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IPlugViewContentScaleSupportVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Gives it one, 1 for a display of the usual density.
    pub set_content_scale_factor: method!(f32 => Tresult),
}

/// The identifier of [`IPlugViewContentScaleSupport`].
pub const IPLUG_VIEW_CONTENT_SCALE_SUPPORT: Tuid = uid([0x65ed_9690, 0x8ac4_4525, 0x8aad_ef7a, 0x72ea_703f]);

/// See [`IPlugViewContentScaleSupportVtbl`].
pub type IPlugViewContentScaleSupport = Interface<IPlugViewContentScaleSupportVtbl>;

/// The part of a plugin that has its parameters, whose functions are the main thread's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IEditControllerVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// As [`IComponentVtbl::initialize`].
    pub initialize: method!(*mut FUnknown => Tresult),
    /// As [`IComponentVtbl::terminate`].
    pub terminate: method!(=> Tresult),
    /// Gives it the component's state.
    pub set_component_state: method!(*mut IBStream => Tresult),
    /// Gives it its own.
    pub set_state: method!(*mut IBStream => Tresult),
    /// Asks for its own.
    pub get_state: method!(*mut IBStream => Tresult),
    /// How many parameters there are.
    pub get_parameter_count: method!(=> i32),
    /// What the one at a place is.
    pub get_parameter_info: method!(i32, *mut ParameterInfo => Tresult),
    /// The text of a value.
    pub get_param_string_by_value: method!(u32, f64, *mut Char16 => Tresult),
    /// The value of a text.
    pub get_param_value_by_string: method!(u32, *mut Char16, *mut f64 => Tresult),
    /// The value on the parameter's scale of a normalized one.
    pub normalized_param_to_plain: method!(u32, f64 => f64),
    /// The normalized value of one on its scale.
    pub plain_param_to_normalized: method!(u32, f64 => f64),
    /// A parameter's value.
    pub get_param_normalized: method!(u32 => f64),
    /// Says what a parameter's value is.
    pub set_param_normalized: method!(u32, f64 => Tresult),
    /// Gives it the host's half.
    pub set_component_handler: method!(*mut IComponentHandler => Tresult),
    /// A view of a name, null where there is none.
    pub create_view: method!(*const c_char => *mut IPlugView),
}

/// The identifier of [`IEditController`].
pub const IEDIT_CONTROLLER: Tuid = uid([0xdcd7_bbe3, 0x7742_448d, 0xa874_aacc, 0x979c_759e]);

/// See [`IEditControllerVtbl`].
pub type IEditController = Interface<IEditControllerVtbl>;

/// What a controller tells its host, on the main thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IComponentHandlerVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// The user begins to move a parameter.
    pub begin_edit: method!(u32 => Tresult),
    /// The user has moved it there.
    pub perform_edit: method!(u32, f64 => Tresult),
    /// The user ends that.
    pub end_edit: method!(u32 => Tresult),
    /// Something else has changed, [`PARAM_VALUES_CHANGED`] and its like.
    pub restart_component: method!(i32 => Tresult),
}

/// The identifier of [`IComponentHandler`].
pub const ICOMPONENT_HANDLER: Tuid = uid([0x93a0_bea3, 0x0bd0_45db, 0x8e89_0b0c, 0xc1e4_6ac6]);

/// See [`IComponentHandlerVtbl`].
pub type IComponentHandler = Interface<IComponentHandlerVtbl>;

/// The plugin is to be made anew with its state.
pub const RELOAD_COMPONENT: i32 = 1;
/// The buses are others: the host deactivates the plugin, asks for them and activates it.
pub const IO_CHANGED: i32 = 1 << 1;
/// The host is to ask for the values of the parameters.
pub const PARAM_VALUES_CHANGED: i32 = 1 << 2;
/// The latency is another: the host deactivates the plugin, activates it and asks for it.
pub const LATENCY_CHANGED: i32 = 1 << 3;
/// The host is to ask what the parameters are.
pub const PARAM_TITLES_CHANGED: i32 = 1 << 4;

/// More that a controller may tell its host.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IComponentHandler2Vtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// The state has changed where no parameter tells it.
    pub set_dirty: method!(u8 => Tresult),
    /// Asks for a view of a name to be opened.
    pub request_open_editor: method!(*const c_char => Tresult),
    /// What follows is one edit.
    pub start_group_edit: method!(=> Tresult),
    /// Up to here.
    pub finish_group_edit: method!(=> Tresult),
}

/// The identifier of [`IComponentHandler2`].
pub const ICOMPONENT_HANDLER2: Tuid = uid([0xf040_b4b3, 0xa360_45ec, 0xabcd_c045, 0xb4d5_a2cc]);

/// See [`IComponentHandler2Vtbl`].
pub type IComponentHandler2 = Interface<IComponentHandler2Vtbl>;

/// What gives a plugin the host's own menus.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IComponentHandler3Vtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// The menu of a parameter for a view, or that of the plugin where that is null, whose holder the plugin is then.
    pub create_context_menu: method!(*mut IPlugView, *const u32 => *mut IContextMenu),
}

/// The identifier of [`IComponentHandler3`].
pub const ICOMPONENT_HANDLER3: Tuid = uid([0x69f1_1617, 0xd26b_400d, 0xa4b6_b964, 0x7b6e_bbab]);

/// See [`IComponentHandler3Vtbl`].
pub type IComponentHandler3 = Interface<IComponentHandler3Vtbl>;

/// A menu of the host's, to which a plugin may add entries of its own, as Keptone does not.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IContextMenuVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// How many entries it has.
    pub get_item_count: method!(=> i32),
    /// The one at a place, and whoever does what it is there for: neither this nor what adds one and takes one away is
    /// called, and what they take is written here as pointers to nothing in particular.
    pub get_item: method!(i32, *mut c_void, *mut *mut c_void => Tresult),
    /// Adds one.
    pub add_item: method!(*const c_void, *mut c_void => Tresult),
    /// Takes one away.
    pub remove_item: method!(*const c_void, *mut c_void => Tresult),
    /// Shows it at a place from the view's upper left corner on, by the measure of the view's sizes.
    pub popup: method!(i32, i32 => Tresult),
}

/// The identifier of [`IContextMenu`].
pub const ICONTEXT_MENU: Tuid = uid([0x2e93_c863, 0x0c9c_4588, 0x97db_ecf5, 0xad17_817d]);

/// See [`IContextMenuVtbl`].
pub type IContextMenu = Interface<IContextMenuVtbl>;

/// The parameters to which MIDI's controllers belong.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IMidiMappingVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// That of a controller of a channel of a bus.
    pub get_midi_controller_assignment: method!(i32, i16, i16, *mut u32 => Tresult),
}

/// The identifier of [`IMidiMapping`].
pub const IMIDI_MAPPING: Tuid = uid([0xdf0f_f9f7, 0x49b7_4669, 0xb63a_b732, 0x7adb_f5e5]);

/// See [`IMidiMappingVtbl`].
pub type IMidiMapping = Interface<IMidiMappingVtbl>;

/// The channel's pressure, among the controllers.
pub const AFTER_TOUCH: i16 = 128;
/// The bend, among them.
pub const PITCH_BEND: i16 = 129;

/// A controller of MIDI 2.0's.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Midi2Controller {
    /// Its bank, and [`REGISTERED`] where it is one of the registered ones.
    pub byte1: u8,
    /// Its index.
    pub byte2: u8,
}

/// The bit of a registered controller's bank.
pub const REGISTERED: u8 = 1 << 7;

/// The parameter of a controller of MIDI 2.0's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Midi2ControllerParamIdAssignment {
    /// The parameter.
    pub p_id: u32,
    /// The bus.
    pub bus_index: i32,
    /// The channel.
    pub channel: u8,
    /// The controller.
    pub controller: Midi2Controller,
}

/// The host's room for so many of them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Midi2ControllerParamIdAssignmentList {
    /// How many.
    pub count: u32,
    /// The first.
    pub map: *mut Midi2ControllerParamIdAssignment,
}

/// The parameter of a controller of MIDI 1.0's.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Midi1ControllerParamIdAssignment {
    /// The parameter.
    pub p_id: u32,
    /// The bus.
    pub bus_index: i32,
    /// The channel.
    pub channel: u8,
    /// The controller.
    pub controller: i16,
}

/// The host's room for so many of them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Midi1ControllerParamIdAssignmentList {
    /// How many.
    pub count: u32,
    /// The first.
    pub map: *mut Midi1ControllerParamIdAssignment,
}

/// The same of a host that knows MIDI 2.0.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IMidiMapping2Vtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// How many of MIDI 2.0's controllers have one, of a direction.
    pub get_num_midi2_controller_assignments: method!(BusDirections => u32),
    /// Which.
    pub get_midi2_controller_assignments: method!(BusDirections, *const Midi2ControllerParamIdAssignmentList => Tresult),
    /// How many of MIDI 1.0's have one.
    pub get_num_midi1_controller_assignments: method!(BusDirections => u32),
    /// Which.
    pub get_midi1_controller_assignments: method!(BusDirections, *const Midi1ControllerParamIdAssignmentList => Tresult),
}

/// The identifier of [`IMidiMapping2`].
pub const IMIDI_MAPPING2: Tuid = uid([0x6de1_4b88, 0x03f9_4f09, 0xa255_2f0f, 0x9326_593e]);

/// See [`IMidiMapping2Vtbl`].
pub type IMidiMapping2 = Interface<IMidiMapping2Vtbl>;

/// A unit, under which a host shows the parameters that belong together.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct UnitInfo {
    /// Its identifier.
    pub id: i32,
    /// That of the unit in which it is.
    pub parent_unit_id: i32,
    /// Its name.
    pub name: String128,
    /// The list of its programs, or [`NO_PROGRAM_LIST`].
    pub program_list_id: i32,
}

/// The unit in which all others are.
pub const ROOT_UNIT: i32 = 0;
/// The one in which that is.
pub const NO_PARENT_UNIT: i32 = -1;
/// A unit without programs.
pub const NO_PROGRAM_LIST: i32 = -1;

/// A list of programs.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ProgramListInfo {
    /// Its identifier.
    pub id: i32,
    /// Its name.
    pub name: String128,
    /// How many there are.
    pub program_count: i32,
}

/// The units and the programs.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IUnitInfoVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// How many units there are.
    pub get_unit_count: method!(=> i32),
    /// What the one at a place is.
    pub get_unit_info: method!(i32, *mut UnitInfo => Tresult),
    /// How many lists of programs there are.
    pub get_program_list_count: method!(=> i32),
    /// What the one at a place is.
    pub get_program_list_info: method!(i32, *mut ProgramListInfo => Tresult),
    /// The name of a program of a list's.
    pub get_program_name: method!(i32, i32, *mut Char16 => Tresult),
    /// Something else of it, by the name of an attribute.
    pub get_program_info: method!(i32, i32, *const c_char, *mut Char16 => Tresult),
    /// Whether it has names for its keys.
    pub has_program_pitch_names: method!(i32, i32 => Tresult),
    /// The name of one.
    pub get_program_pitch_name: method!(i32, i32, i16, *mut Char16 => Tresult),
    /// The unit that the user has chosen.
    pub get_selected_unit: method!(=> i32),
    /// Chooses one.
    pub select_unit: method!(i32 => Tresult),
    /// The one to which a channel of a bus belongs.
    pub get_unit_by_bus: method!(i32, i32, i32, i32, *mut i32 => Tresult),
    /// Gives a unit or a list a program's data.
    pub set_unit_program_data: method!(i32, i32, *mut IBStream => Tresult),
}

/// The identifier of [`IUnitInfo`].
pub const IUNIT_INFO: Tuid = uid([0x3d4b_d6b5, 0x913a_4fd2, 0xa886_e768, 0xa5eb_92c1]);

/// See [`IUnitInfoVtbl`].
pub type IUnitInfo = Interface<IUnitInfoVtbl>;

/// What a controller tells its host of its units.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IUnitHandlerVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// The user has chosen another.
    pub notify_unit_selection: method!(i32 => Tresult),
    /// A program of a list has another name, or at [`ALL_PROGRAMS`] any.
    pub notify_program_list_change: method!(i32, i32 => Tresult),
}

/// The identifier of [`IUnitHandler`].
pub const IUNIT_HANDLER: Tuid = uid([0x4b51_47f8, 0x4654_486b, 0x8dab_30ba, 0x163a_3c56]);

/// See [`IUnitHandlerVtbl`].
pub type IUnitHandler = Interface<IUnitHandlerVtbl>;

/// Every program of a list.
pub const ALL_PROGRAMS: i32 = -1;

/// The values that an expression takes.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NoteExpressionValueDescription {
    /// Where it rests, normalized.
    pub default_value: f64,
    /// The least.
    pub minimum: f64,
    /// The most.
    pub maximum: f64,
    /// 0 for a number.
    pub step_count: i32,
}

/// What an expression of notes is.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NoteExpressionTypeInfo {
    /// Its identifier.
    pub type_id: u32,
    /// Its name.
    pub title: String128,
    /// A shorter one.
    pub short_title: String128,
    /// What its values are counted in.
    pub units: String128,
    /// The unit to which it belongs, or −1.
    pub unit_id: i32,
    /// The values that it takes.
    pub value_desc: NoteExpressionValueDescription,
    /// The parameter that it stands beside, or [`NO_PARAMETER`].
    pub associated_parameter_id: u32,
    /// [`IS_BIPOLAR`] and [`IS_ABSOLUTE`].
    pub flags: i32,
}

/// It rests in the middle.
pub const IS_BIPOLAR: i32 = 1;
/// Its value is the note's own, and not an offset from another.
pub const IS_ABSOLUTE: i32 = 1 << 2;

/// The volume, a quarter of whose way is a gain of 1.
pub const VOLUME_TYPE: u32 = 0;
/// The tuning, over 120 semitones either way.
pub const TUNING_TYPE: u32 = 2;
/// The vibrato.
pub const VIBRATO_TYPE: u32 = 3;
/// The expression.
pub const EXPRESSION_TYPE: u32 = 4;
/// The brightness.
pub const BRIGHTNESS_TYPE: u32 = 5;
/// The first of a plugin's own.
pub const CUSTOM_START: u32 = 100_000;
/// The first of MIDI 2.0's registered per-note controllers.
pub const REGISTERED_PER_NOTE_START: u32 = 202_000;
/// No expression.
pub const INVALID_TYPE: u32 = u32::MAX;

/// The expressions that notes have.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct INoteExpressionControllerVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// How many those of a channel of a bus have.
    pub get_note_expression_count: method!(i32, i16 => i32),
    /// What the one at a place is.
    pub get_note_expression_info: method!(i32, i16, i32, *mut NoteExpressionTypeInfo => Tresult),
    /// The text of a value.
    pub get_note_expression_string_by_value: method!(i32, i16, u32, f64, *mut Char16 => Tresult),
    /// The value of a text.
    pub get_note_expression_value_by_string: method!(i32, i16, u32, *const Char16, *mut f64 => Tresult),
}

/// The identifier of [`INoteExpressionController`].
pub const INOTE_EXPRESSION_CONTROLLER: Tuid = uid([0xb7f8_f859, 0x4123_4872, 0x9116_9581, 0x4f37_21a3]);

/// See [`INoteExpressionControllerVtbl`].
pub type INoteExpressionController = Interface<INoteExpressionControllerVtbl>;

/// What a movement of a finger on its key does.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PhysicalUIMap {
    /// The movement, which the host says.
    pub physical_ui_type_id: u32,
    /// The expression, which the plugin does.
    pub note_expression_type_id: u32,
}

/// The host's room for so many of them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PhysicalUIMapList {
    /// How many.
    pub count: u32,
    /// The first.
    pub map: *mut PhysicalUIMap,
}

/// Across the key.
pub const X_MOVEMENT: u32 = 0;
/// Along it.
pub const Y_MOVEMENT: u32 = 1;
/// Into it.
pub const PRESSURE: u32 = 2;

/// The expressions that the movements of a finger move.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct INoteExpressionPhysicalUIMappingVtbl {
    /// The functions of [`FUnknown`].
    pub unknown: FUnknownVtbl,
    /// Those of a channel of a bus.
    pub get_physical_ui_mapping: method!(i32, i16, *mut PhysicalUIMapList => Tresult),
}

/// The identifier of [`INoteExpressionPhysicalUIMapping`].
pub const INOTE_EXPRESSION_PHYSICAL_UI_MAPPING: Tuid = uid([0xb030_78ff, 0x94d2_4ac8, 0x90cc_d303, 0xd413_3324]);

/// See [`INoteExpressionPhysicalUIMappingVtbl`].
pub type INoteExpressionPhysicalUIMapping = Interface<INoteExpressionPhysicalUIMappingVtbl>;

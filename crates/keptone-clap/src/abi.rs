// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! CLAP's binary interface \[CLAP\], as far as Keptone speaks it: its structures, its tables of
//! functions and its constants, declared by hand after the headers of version 1.2.11, each under
//! its name there without the prefix.
//!
//! `tests/layout.rs` writes the size, the alignment, the offsets and the types of all of it, as
//! Rust has them, into a C23 program, which Clang holds against the headers.
//!
//! A function of a table is an `Option`, none where the pointer is null. Each is called on the
//! threads that the headers say: the main one, or the audio thread, of which an instance of a
//! plugin has one at a time.

use core::ffi::{c_char, c_void};

/// A function of a table, with the arguments and the result that it has.
macro_rules! function {
    ($($argument:ty),* $(,)?) => { Option<unsafe extern "C" fn($($argument),*)> };
    ($($argument:ty),* => $result:ty) => { Option<unsafe extern "C" fn($($argument),*) -> $result> };
}

/// The bytes of a name with its last, 0.
pub const NAME_SIZE: usize = 256;
/// The bytes of a path with its last, 0.
pub const PATH_SIZE: usize = 1024;
/// The identifier that is nobody's.
pub const INVALID_ID: u32 = u32::MAX;

/// A version of the interface.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    /// The first number, 1 or more in every version that is compatible with this.
    pub major: u32,
    /// The second.
    pub minor: u32,
    /// The third.
    pub revision: u32,
}

/// The version of the headers that these declarations follow.
pub const VERSION: Version = Version {
    major: 1,
    minor: 2,
    revision: 11,
};

/// What the symbol `clap_entry` of the shared library is.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginEntry {
    /// The version that the library speaks.
    pub clap_version: Version,
    /// Called before anything else, with the library's path; false where the library cannot be
    /// used.
    pub init: function!(*const c_char => bool),
    /// Called after everything else.
    pub deinit: function!(),
    /// The factory of an identifier, null for one that there is not; from any thread.
    pub get_factory: function!(*const c_char => *const c_void),
}

/// The identifier of the factory of plugins.
pub const PLUGIN_FACTORY_ID: &core::ffi::CStr = c"clap.plugin-factory";

/// The factory of the library's plugins, whose functions are called from any thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginFactory {
    /// How many plugins there are.
    pub get_plugin_count: function!(*const PluginFactory => u32),
    /// The descriptor of one, by its place.
    pub get_plugin_descriptor: function!(*const PluginFactory, u32 => *const PluginDescriptor),
    /// An instance of the plugin of an identifier, null where there is none.
    pub create_plugin: function!(*const PluginFactory, *const Host, *const c_char => *const Plugin),
}

/// What a plugin is.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginDescriptor {
    /// The version of the interface that it speaks.
    pub clap_version: Version,
    /// Its identifier, which never changes.
    pub id: *const c_char,
    /// Its name.
    pub name: *const c_char,
    /// Its maker.
    pub vendor: *const c_char,
    /// Its page.
    pub url: *const c_char,
    /// Its manual's.
    pub manual_url: *const c_char,
    /// Where its users find help.
    pub support_url: *const c_char,
    /// Its version.
    pub version: *const c_char,
    /// What it is, in a line.
    pub description: *const c_char,
    /// The kinds of plugin that it is, a null pointer after the last.
    pub features: *const *const c_char,
}

/// The features of a plugin that Keptone has: an instrument, a synthesizer, of two channels.
pub const FEATURES: [&core::ffi::CStr; 3] = [c"instrument", c"synthesizer", c"stereo"];

/// An instance of a plugin.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Plugin {
    /// What it is.
    pub desc: *const PluginDescriptor,
    /// The plugin's own.
    pub plugin_data: *mut c_void,
    /// Main thread: called once, before anything else.
    pub init: function!(*const Plugin => bool),
    /// Main thread, while it is not active: frees it.
    pub destroy: function!(*const Plugin),
    /// Main thread, while it is not active: at a sample rate, for blocks of so many samples at
    /// least and at most.
    pub activate: function!(*const Plugin, f64, u32, u32 => bool),
    /// Main thread, while it is active.
    pub deactivate: function!(*const Plugin),
    /// Audio thread, while it is active: before its blocks.
    pub start_processing: function!(*const Plugin => bool),
    /// Audio thread: after them.
    pub stop_processing: function!(*const Plugin),
    /// Audio thread, while it is active: forgets what sounds, and keeps the parameters.
    pub reset: function!(*const Plugin),
    /// Audio thread, between the two: renders a block.
    pub process: function!(*const Plugin, *const Process => i32),
    /// Any thread, after `init`: the table of an extension, null for one that it has not.
    pub get_extension: function!(*const Plugin, *const c_char => *const c_void),
    /// Main thread, after [`Host::request_callback`].
    pub on_main_thread: function!(*const Plugin),
}

/// A host. Its functions are called from any thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Host {
    /// The version of the interface that it speaks.
    pub clap_version: Version,
    /// The host's own.
    pub host_data: *mut c_void,
    /// Its name.
    pub name: *const c_char,
    /// Its maker.
    pub vendor: *const c_char,
    /// Its page.
    pub url: *const c_char,
    /// Its version.
    pub version: *const c_char,
    /// The table of an extension, null for one that it has not; not before [`Plugin::init`].
    pub get_extension: function!(*const Host, *const c_char => *const c_void),
    /// Asks it to deactivate the plugin and to activate it again.
    pub request_restart: function!(*const Host),
    /// Asks it to process the plugin.
    pub request_process: function!(*const Host),
    /// Asks it to call [`Plugin::on_main_thread`].
    pub request_callback: function!(*const Host),
}

/// A stream that the plugin reads.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct InputStream {
    /// The host's own.
    pub ctx: *mut c_void,
    /// Reads so many bytes at most: how many it read, 0 at the stream's end, −1 for an error.
    pub read: function!(*const InputStream, *mut c_void, u64 => i64),
}

/// A stream that the plugin writes.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OutputStream {
    /// The host's own.
    pub ctx: *mut c_void,
    /// Writes so many bytes at most: how many it wrote, −1 for an error.
    pub write: function!(*const OutputStream, *const c_void, u64 => i64),
}

/// The channels of a port in a block, in 32 bits or in 64.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioBuffer {
    /// The channels in 32 bits, or null.
    pub data32: *mut *mut f32,
    /// The channels in 64 bits, or null.
    pub data64: *mut *mut f64,
    /// How many there are.
    pub channel_count: u32,
    /// The samples between them and the host's own inputs or outputs.
    pub latency: u32,
    /// The channels that hold one value throughout, a bit each.
    pub constant_mask: u64,
}

/// Where the host's song stands, at which Keptone does not look.
#[repr(C)]
#[derive(Debug)]
pub struct EventTransport {
    /// Nothing of it is declared.
    opaque: [u8; 0],
}

/// What a block brings and takes.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Process {
    /// The samples since some start, −1 where the host has none.
    pub steady_time: i64,
    /// The samples of the block.
    pub frames_count: u32,
    /// Where the host's song stands, or null.
    pub transport: *const EventTransport,
    /// The inputs.
    pub audio_inputs: *const AudioBuffer,
    /// The outputs.
    pub audio_outputs: *mut AudioBuffer,
    /// How many inputs there are.
    pub audio_inputs_count: u32,
    /// How many outputs there are.
    pub audio_outputs_count: u32,
    /// The events that come with it, in the order of their samples.
    pub in_events: *const InputEvents,
    /// Where the plugin's go, in the same order.
    pub out_events: *const OutputEvents,
}

/// The block was not rendered.
pub const PROCESS_ERROR: i32 = 0;
/// The plugin is to be processed on.
pub const PROCESS_CONTINUE: i32 = 1;
/// It need not be until an event comes.
pub const PROCESS_SLEEP: i32 = 4;

/// The events of a block.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct InputEvents {
    /// The host's own.
    pub ctx: *mut c_void,
    /// How many there are.
    pub size: function!(*const InputEvents => u32),
    /// The one at a place, which lies there until the block is rendered.
    pub get: function!(*const InputEvents, u32 => *const EventHeader),
}

/// Where a plugin's events go.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OutputEvents {
    /// The host's own.
    pub ctx: *mut c_void,
    /// Takes a copy of one, and says whether there was room for it.
    pub try_push: function!(*const OutputEvents, *const EventHeader => bool),
}

/// What every event begins with.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventHeader {
    /// The bytes of the whole event.
    pub size: u32,
    /// Its sample in the block.
    pub time: u32,
    /// Whose event it is, [`CORE_EVENTS`] for those here.
    pub space_id: u16,
    /// Which one it is there.
    pub kind: u16,
    /// [`EVENT_DONT_RECORD`] and another.
    pub flags: u32,
}

/// The space of CLAP's own events.
pub const CORE_EVENTS: u16 = 0;
/// The host is not to record the event, which another event that it has made.
pub const EVENT_DONT_RECORD: u32 = 1 << 1;

/// A note's start: [`NoteEvent`].
pub const EVENT_NOTE_ON: u16 = 0;
/// The release of notes: [`NoteEvent`].
pub const EVENT_NOTE_OFF: u16 = 1;
/// The choke of notes: [`NoteEvent`].
pub const EVENT_NOTE_CHOKE: u16 = 2;
/// What the plugin says of a note that has ended: [`NoteEvent`].
pub const EVENT_NOTE_END: u16 = 3;
/// An expression of notes: [`NoteExpressionEvent`].
pub const EVENT_NOTE_EXPRESSION: u16 = 4;
/// A parameter's value: [`ParamValueEvent`].
pub const EVENT_PARAM_VALUE: u16 = 5;
/// The amount of a parameter's modulation: [`ParamModEvent`].
pub const EVENT_PARAM_MOD: u16 = 6;
/// A message of MIDI 1.0's: [`MidiEvent`].
pub const EVENT_MIDI: u16 = 10;
/// A system-exclusive one: [`SysexEvent`].
pub const EVENT_MIDI_SYSEX: u16 = 11;
/// A packet of MIDI 2.0's: [`Midi2Event`].
pub const EVENT_MIDI2: u16 = 12;

/// An event of notes: those of an identifier, a port, a channel and a key, −1 for any of each.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteEvent {
    /// What every event begins with.
    pub header: EventHeader,
    /// The identifier that the host gave the note.
    pub note_id: i32,
    /// The port.
    pub port_index: i16,
    /// The channel, from 0.
    pub channel: i16,
    /// The key.
    pub key: i16,
    /// The velocity, 0 to 1.
    pub velocity: f64,
}

/// An event of an expression of notes, named as [`NoteEvent`] names them.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteExpressionEvent {
    /// What every event begins with.
    pub header: EventHeader,
    /// Which expression: [`EXPRESSION_VOLUME`] and those after it.
    pub expression_id: i32,
    /// The notes' identifier.
    pub note_id: i32,
    /// Their port.
    pub port_index: i16,
    /// Their channel.
    pub channel: i16,
    /// Their key.
    pub key: i16,
    /// The value.
    pub value: f64,
}

/// The volume, a factor from 0 to 4.
pub const EXPRESSION_VOLUME: i32 = 0;
/// The tuning, in semitones.
pub const EXPRESSION_TUNING: i32 = 2;
/// The vibrato, 0 to 1.
pub const EXPRESSION_VIBRATO: i32 = 3;
/// The expression, 0 to 1.
pub const EXPRESSION_EXPRESSION: i32 = 4;
/// The brightness, 0 to 1.
pub const EXPRESSION_BRIGHTNESS: i32 = 5;
/// The pressure, 0 to 1.
pub const EXPRESSION_PRESSURE: i32 = 6;

/// An event of a parameter's value, for the notes that it names.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamValueEvent {
    /// What every event begins with.
    pub header: EventHeader,
    /// The parameter's identifier.
    pub param_id: u32,
    /// What [`ParamInfo::cookie`] gave, or null.
    pub cookie: *mut c_void,
    /// The notes' identifier.
    pub note_id: i32,
    /// Their port.
    pub port_index: i16,
    /// Their channel.
    pub channel: i16,
    /// Their key.
    pub key: i16,
    /// The value.
    pub value: f64,
}

/// An event of the amount by which a parameter is modulated, for the notes that it names.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamModEvent {
    /// What every event begins with.
    pub header: EventHeader,
    /// The parameter's identifier.
    pub param_id: u32,
    /// What [`ParamInfo::cookie`] gave, or null.
    pub cookie: *mut c_void,
    /// The notes' identifier.
    pub note_id: i32,
    /// Their port.
    pub port_index: i16,
    /// Their channel.
    pub channel: i16,
    /// Their key.
    pub key: i16,
    /// The amount.
    pub amount: f64,
}

/// An event of a message of MIDI 1.0's.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    /// What every event begins with.
    pub header: EventHeader,
    /// Its port.
    pub port_index: u16,
    /// Its bytes.
    pub data: [u8; 3],
}

/// An event of a system-exclusive message.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SysexEvent {
    /// What every event begins with.
    pub header: EventHeader,
    /// Its port.
    pub port_index: u16,
    /// Its bytes, which lie there as long as the event does.
    pub buffer: *const u8,
    /// How many there are.
    pub size: u32,
}

/// An event of a packet of MIDI 2.0's.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Midi2Event {
    /// What every event begins with.
    pub header: EventHeader,
    /// Its port.
    pub port_index: u16,
    /// Its words.
    pub data: [u32; 4],
}

/// The parameters: [`PluginParams`] and [`HostParams`].
pub const EXT_PARAMS: &core::ffi::CStr = c"clap.params";

/// What a parameter is.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ParamInfo {
    /// Its identifier, which never changes.
    pub id: u32,
    /// [`PARAM_IS_STEPPED`] and those after it.
    pub flags: u32,
    /// A pointer of the plugin's that the host may give back with an event.
    pub cookie: *mut c_void,
    /// Its name.
    pub name: [c_char; NAME_SIZE],
    /// Its place among the others, `/` between its levels.
    pub module: [c_char; PATH_SIZE],
    /// The least value.
    pub min_value: f64,
    /// The largest.
    pub max_value: f64,
    /// The one that it starts with.
    pub default_value: f64,
}

/// It takes whole values alone.
pub const PARAM_IS_STEPPED: u32 = 1 << 0;
/// The host is not to show it.
pub const PARAM_IS_HIDDEN: u32 = 1 << 2;
/// The host may automate it.
pub const PARAM_IS_AUTOMATABLE: u32 = 1 << 5;
/// The host may modulate it.
pub const PARAM_IS_MODULATABLE: u32 = 1 << 10;
/// For notes of an identifier.
pub const PARAM_IS_MODULATABLE_PER_NOTE_ID: u32 = 1 << 11;
/// For notes of a key.
pub const PARAM_IS_MODULATABLE_PER_KEY: u32 = 1 << 12;
/// For notes of a channel.
pub const PARAM_IS_MODULATABLE_PER_CHANNEL: u32 = 1 << 13;
/// For notes of a port.
pub const PARAM_IS_MODULATABLE_PER_PORT: u32 = 1 << 14;
/// Each of its values has a name.
pub const PARAM_IS_ENUM: u32 = 1 << 16;

/// The plugin's parameters.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginParams {
    /// Main thread: how many there are.
    pub count: function!(*const Plugin => u32),
    /// Main thread: what the one at a place is.
    pub get_info: function!(*const Plugin, u32, *mut ParamInfo => bool),
    /// Main thread: the value of one.
    pub get_value: function!(*const Plugin, u32, *mut f64 => bool),
    /// Main thread: a value's text, into so many bytes.
    pub value_to_text: function!(*const Plugin, u32, f64, *mut c_char, u32 => bool),
    /// Main thread: a text's value.
    pub text_to_value: function!(*const Plugin, u32, *const c_char, *mut f64 => bool),
    /// Audio thread while the plugin is active, and else the main one: the events of
    /// parameters, where no block is rendered.
    pub flush: function!(*const Plugin, *const InputEvents, *const OutputEvents),
}

/// What a host does for parameters.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostParams {
    /// Main thread: asks for them again, for what the flags say has changed.
    pub rescan: function!(*const Host, u32),
    /// Main thread: forgets what it has of one.
    pub clear: function!(*const Host, u32, u32),
    /// Any thread but the audio one: asks for a block or a flush.
    pub request_flush: function!(*const Host),
}

/// Their values have changed.
pub const PARAM_RESCAN_VALUES: u32 = 1 << 0;
/// Their names, or whether they are hidden.
pub const PARAM_RESCAN_INFO: u32 = 1 << 2;
/// Which there are, and all of what they are, while the plugin is not active.
pub const PARAM_RESCAN_ALL: u32 = 1 << 3;

/// Everything that the host has of a parameter: its automation and its modulation.
pub const PARAM_CLEAR_ALL: u32 = 1 << 0;

/// The state: [`PluginState`] and [`HostState`].
pub const EXT_STATE: &core::ffi::CStr = c"clap.state";

/// The plugin's state, on the main thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginState {
    /// Writes it.
    pub save: function!(*const Plugin, *const OutputStream => bool),
    /// Takes one.
    pub load: function!(*const Plugin, *const InputStream => bool),
}

/// What a host does for the state.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostState {
    /// Main thread: the state has changed, though no parameter has.
    pub mark_dirty: function!(*const Host),
}

/// The ports of notes: [`PluginNotePorts`].
pub const EXT_NOTE_PORTS: &core::ffi::CStr = c"clap.note-ports";

/// A port of notes.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NotePortInfo {
    /// Its identifier, which never changes.
    pub id: u32,
    /// The dialects that it speaks: [`NOTE_DIALECT_CLAP`] and those after it.
    pub supported_dialects: u32,
    /// The one of them that it had rather speak.
    pub preferred_dialect: u32,
    /// Its name.
    pub name: [c_char; NAME_SIZE],
}

/// CLAP's own events.
pub const NOTE_DIALECT_CLAP: u32 = 1 << 0;
/// MIDI 1.0.
pub const NOTE_DIALECT_MIDI: u32 = 1 << 1;
/// MIDI 1.0 with MPE's zones.
pub const NOTE_DIALECT_MIDI_MPE: u32 = 1 << 2;
/// MIDI 2.0, in its packets.
pub const NOTE_DIALECT_MIDI2: u32 = 1 << 3;

/// The plugin's ports of notes, on the main thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginNotePorts {
    /// How many inputs there are, or outputs.
    pub count: function!(*const Plugin, bool => u32),
    /// The one at a place.
    pub get: function!(*const Plugin, u32, bool, *mut NotePortInfo => bool),
}

/// The ports of audio: [`PluginAudioPorts`] and [`HostAudioPorts`].
pub const EXT_AUDIO_PORTS: &core::ffi::CStr = c"clap.audio-ports";
/// The type of a port of one channel.
pub const PORT_MONO: &core::ffi::CStr = c"mono";
/// Of two.
pub const PORT_STEREO: &core::ffi::CStr = c"stereo";

/// A port of audio.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioPortInfo {
    /// Its identifier, which never changes.
    pub id: u32,
    /// Its name.
    pub name: [c_char; NAME_SIZE],
    /// [`AUDIO_PORT_IS_MAIN`] and those after it.
    pub flags: u32,
    /// How many channels it has.
    pub channel_count: u32,
    /// [`PORT_MONO`], [`PORT_STEREO`] or null.
    pub port_type: *const c_char,
    /// The input that may lie in the same buffer, or [`INVALID_ID`].
    pub in_place_pair: u32,
}

/// The main one, at place 0.
pub const AUDIO_PORT_IS_MAIN: u32 = 1 << 0;
/// It takes 64 bits a sample.
pub const AUDIO_PORT_SUPPORTS_64BITS: u32 = 1 << 1;
/// And had rather.
pub const AUDIO_PORT_PREFERS_64BITS: u32 = 1 << 2;

/// The plugin's ports of audio, on the main thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginAudioPorts {
    /// How many inputs there are, or outputs.
    pub count: function!(*const Plugin, bool => u32),
    /// The one at a place.
    pub get: function!(*const Plugin, u32, bool, *mut AudioPortInfo => bool),
}

/// What a host does for them, on the main thread.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostAudioPorts {
    /// Whether it takes a flag.
    pub is_rescan_flag_supported: function!(*const Host, u32 => bool),
    /// Asks for them again, for what the flags say has changed.
    pub rescan: function!(*const Host, u32),
}

/// The count of a port's channels has changed, while the plugin is not active.
pub const AUDIO_PORTS_RESCAN_CHANNEL_COUNT: u32 = 1 << 2;
/// And its type.
pub const AUDIO_PORTS_RESCAN_PORT_TYPE: u32 = 1 << 3;

/// The latency: [`PluginLatency`] and [`HostLatency`].
pub const EXT_LATENCY: &core::ffi::CStr = c"clap.latency";

/// The plugin's latency.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginLatency {
    /// Main thread, while the plugin is active or being activated: the samples by which its
    /// output comes late.
    pub get: function!(*const Plugin => u32),
}

/// What a host does for it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostLatency {
    /// Main thread, while the plugin is being activated: it is another than it was.
    pub changed: function!(*const Host),
}

/// The tail: [`PluginTail`].
pub const EXT_TAIL: &core::ffi::CStr = c"clap.tail";

/// The plugin's tail.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginTail {
    /// Main thread and audio thread: the samples for which it sounds on, without an end from
    /// [`TAIL_INFINITE`] on.
    pub get: function!(*const Plugin => u32),
}

/// A tail without an end, the largest `int32_t`.
pub const TAIL_INFINITE: u32 = i32::MAX.unsigned_abs();

/// The voices: [`PluginVoiceInfo`] and [`HostVoiceInfo`].
pub const EXT_VOICE_INFO: &core::ffi::CStr = c"clap.voice-info";

/// How many voices a plugin has.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceInfo {
    /// Those that its patch can play at once.
    pub voice_count: u32,
    /// Those that there is room for.
    pub voice_capacity: u32,
    /// [`VOICE_INFO_SUPPORTS_OVERLAPPING_NOTES`].
    pub flags: u64,
}

/// A key may have several notes at once, each by its identifier.
pub const VOICE_INFO_SUPPORTS_OVERLAPPING_NOTES: u64 = 1 << 0;

/// The plugin's voices.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginVoiceInfo {
    /// Main thread, while the plugin is active: how many there are.
    pub get: function!(*const Plugin, *mut VoiceInfo => bool),
}

/// What a host does for them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostVoiceInfo {
    /// Main thread: they are others than they were.
    pub changed: function!(*const Host),
}

/// What tells the threads apart: [`HostThreadCheck`].
pub const EXT_THREAD_CHECK: &core::ffi::CStr = c"clap.thread-check";

/// What a host says of the thread that calls it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostThreadCheck {
    /// Whether it is the main one.
    pub is_main_thread: function!(*const Host => bool),
    /// Whether it is the audio thread.
    pub is_audio_thread: function!(*const Host => bool),
}

/// The log: [`HostLog`].
pub const EXT_LOG: &core::ffi::CStr = c"clap.log";

/// A host's log.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HostLog {
    /// Any thread: takes a message of a severity, [`LOG_WARNING`] and those beside it.
    pub log: function!(*const Host, i32, *const c_char),
}

/// Something that the user may want to know.
pub const LOG_WARNING: i32 = 2;
/// Something that did not work.
pub const LOG_ERROR: i32 = 3;
/// Something that the host did against the interface's rules.
pub const LOG_HOST_MISBEHAVING: i32 = 5;

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host that drives the plugin through CLAP's binary interface (docs/DESIGN.md §9.2): from the
//! library's entry to the instance's tables, with a host's functions that note what they are
//! called for, events in lists of the interface's own, and buffers of 32 bits and of 64.
//!
//! The test's allocator passes every call on to the system's, and ends the process where one
//! comes from the audio thread, whose calls the host makes inside [`audio`]. Where the tests are
//! built for LLVM's sanitizer of real-time contexts (`ci/sanitizers.sh`), that watches the
//! plugin's functions of the audio thread beside it. The host's own functions are outside both,
//! but in a canary ([`clumsily`]).

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each of the tests drives the plugin with some of it"
)]

use core::cell::{Cell, RefCell, UnsafeCell};
use core::ffi::{CStr, c_char, c_void};
use core::hint::black_box;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::alloc::{GlobalAlloc, Layout, System};
use std::backtrace::Backtrace;
use std::ffi::CString;
use std::sync::Mutex;

use keptone_clap::{abi, clap_entry};

/// Which of the interface's threads a thread is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Main,
    Audio,
    /// Neither of the two.
    Other,
}

thread_local! {
    /// The thread's role, that of the main one but inside [`audio`].
    static ROLE: Cell<Role> = const { Cell::new(Role::Main) };
    /// Whether it is in the plugin's hands as the audio thread, and may not allocate.
    static WATCHED: Cell<bool> = const { Cell::new(false) };
    /// Whether the host allocates as it is asked how many events there are ([`clumsily`]).
    static CLUMSY: Cell<bool> = const { Cell::new(false) };
}

/// The system's allocator, but for the audio thread, which may not call it; it counts the bytes
/// that the process has.
struct Watch;

/// How many bytes the process has of it.
static HELD: AtomicUsize = AtomicUsize::new(0);

/// The bytes that the process has allocated and not freed.
pub fn held() -> usize {
    HELD.load(Ordering::Relaxed)
}

/// The most bytes that one allocation may have, more than any test needs: what a plugin asks for
/// beyond them it is not given, whatever the system would do.
pub const MOST: usize = 1 << 32;

static ASKED: AtomicUsize = AtomicUsize::new(0);

/// The bytes of the largest allocation that the process has asked for, given or not.
pub fn largest() -> usize {
    ASKED.load(Ordering::Relaxed)
}

/// Counts an allocation in the place of another, of no bytes where there was none; false where it
/// is more than [`MOST`].
fn counted_in(bytes: usize, freed: usize) -> bool {
    ASKED.fetch_max(bytes, Ordering::Relaxed);
    if bytes > MOST {
        return false;
    }
    HELD.fetch_add(bytes, Ordering::Relaxed);
    HELD.fetch_sub(freed, Ordering::Relaxed);
    true
}

#[global_allocator]
static ALLOCATOR: Watch = Watch;

/// Ends the process, and says where, if the thread may not call an allocator; but leaves the
/// canary to the sanitizer, where the tests are built for it.
fn watch(call: &str) {
    if CLUMSY.get() && cfg!(keptone_rtsan) {
        return;
    }
    if WATCHED.replace(false) {
        let trace = Backtrace::force_capture();
        eprintln!("the audio thread {call}:\n{trace}");
        std::process::abort();
    }
}

// SAFETY: every call is the system allocator's, with the arguments that it was given, or gives
// no memory.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        watch("allocates");
        if !counted_in(layout.size(), 0) {
            return ptr::null_mut();
        }
        // SAFETY: the caller's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        watch("frees");
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's.
        unsafe { System.dealloc(memory, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        watch("allocates");
        if !counted_in(layout.size(), 0) {
            return ptr::null_mut();
        }
        // SAFETY: the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, memory: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        watch("allocates");
        if !counted_in(size, layout.size()) {
            return ptr::null_mut();
        }
        // SAFETY: the caller's.
        unsafe { System.realloc(memory, layout, size) }
    }
}

/// Calls the plugin as the audio thread, which may not allocate while it is in it.
pub fn audio<R>(call: impl FnOnce() -> R) -> R {
    let role = ROLE.replace(Role::Audio);
    WATCHED.set(true);
    let result = call();
    WATCHED.set(false);
    ROLE.set(role);
    result
}

/// Calls the plugin as a thread that is neither the main one nor the audio thread.
pub fn elsewhere<R>(call: impl FnOnce() -> R) -> R {
    let role = ROLE.replace(Role::Other);
    let result = call();
    ROLE.set(role);
    result
}

/// Has the host allocate inside the plugin's functions, as it is asked how many events there are:
/// what the watchers of the audio thread are to find.
pub fn clumsily<R>(call: impl FnOnce() -> R) -> R {
    CLUMSY.set(true);
    let result = call();
    CLUMSY.set(false);
    result
}

/// The sanitizer's switch for a thread, as its runtime has it (`rtsan_interface.h`).
#[cfg(keptone_rtsan)]
mod sanitizer {
    unsafe extern "C" {
        #[link_name = "__rtsan_disable"]
        fn disable();
        #[link_name = "__rtsan_enable"]
        fn enable();
    }

    /// Runs what it is not to watch.
    pub fn unwatched<R>(call: impl FnOnce() -> R) -> R {
        // SAFETY: a function without arguments, which counts itself until the one below.
        unsafe { disable() };
        let result = call();
        // SAFETY: as above.
        unsafe { enable() };
        result
    }
}

#[cfg(not(keptone_rtsan))]
mod sanitizer {
    /// Runs what there is no sanitizer to watch.
    pub fn unwatched<R>(call: impl FnOnce() -> R) -> R {
        call()
    }
}

/// What a function of the host's does, which may allocate whoever calls it.
fn hosted<R>(call: impl FnOnce() -> R) -> R {
    let watched = WATCHED.replace(false);
    let result = sanitizer::unwatched(call);
    WATCHED.set(watched);
    result
}

/// An event as the interface has it.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Note(abi::NoteEvent),
    Expression(abi::NoteExpressionEvent),
    Value(abi::ParamValueEvent),
    Modulation(abi::ParamModEvent),
    Midi(abi::MidiEvent),
    Packet(abi::Midi2Event),
    /// With its bytes, at which its pointer points.
    Sysex(abi::SysexEvent, Vec<u8>),
    /// One that says nothing to a plugin, by its header alone.
    Other(abi::EventHeader),
}

/// What an event of a type begins with.
pub fn header<T>(kind: u16, time: u32) -> abi::EventHeader {
    abi::EventHeader {
        size: u32::try_from(size_of::<T>()).expect("a small event"),
        time,
        space_id: abi::CORE_EVENTS,
        kind,
        flags: 0,
    }
}

impl Event {
    /// An event of notes: a start, a release, a choke or an end.
    pub fn note(kind: u16, time: u32, note_id: i32, [channel, key]: [i16; 2], velocity: f64) -> Self {
        Self::Note(abi::NoteEvent {
            header: header::<abi::NoteEvent>(kind, time),
            note_id,
            port_index: 0,
            channel,
            key,
            velocity,
        })
    }

    /// An expression of the notes of an identifier.
    pub fn expression(time: u32, expression_id: i32, note_id: i32, value: f64) -> Self {
        Self::Expression(abi::NoteExpressionEvent {
            header: header::<abi::NoteExpressionEvent>(abi::EVENT_NOTE_EXPRESSION, time),
            expression_id,
            note_id,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        })
    }

    /// A parameter's value.
    pub fn value(time: u32, param_id: u32, value: f64) -> Self {
        Self::Value(abi::ParamValueEvent {
            header: header::<abi::ParamValueEvent>(abi::EVENT_PARAM_VALUE, time),
            param_id,
            cookie: ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        })
    }

    /// The amount of a parameter's modulation, for the notes of an identifier or, at −1, for all.
    pub fn modulation(time: u32, param_id: u32, note_id: i32, amount: f64) -> Self {
        Self::Modulation(abi::ParamModEvent {
            header: header::<abi::ParamModEvent>(abi::EVENT_PARAM_MOD, time),
            param_id,
            cookie: ptr::null_mut(),
            note_id,
            port_index: -1,
            channel: -1,
            key: -1,
            amount,
        })
    }

    /// A message of MIDI 1.0's.
    pub fn midi(time: u32, data: [u8; 3]) -> Self {
        Self::Midi(abi::MidiEvent {
            header: header::<abi::MidiEvent>(abi::EVENT_MIDI, time),
            port_index: 0,
            data,
        })
    }

    /// A packet of MIDI 2.0's.
    pub fn packet(time: u32, data: [u32; 4]) -> Self {
        Self::Packet(abi::Midi2Event {
            header: header::<abi::Midi2Event>(abi::EVENT_MIDI2, time),
            port_index: 0,
            data,
        })
    }

    /// A system-exclusive message.
    pub fn sysex(time: u32, bytes: &[u8]) -> Self {
        let bytes = bytes.to_vec();
        Self::Sysex(
            abi::SysexEvent {
                header: header::<abi::SysexEvent>(abi::EVENT_MIDI_SYSEX, time),
                port_index: 0,
                // The vector's bytes stay where they are as the vector moves.
                buffer: bytes.as_ptr(),
                size: u32::try_from(bytes.len()).expect("a short message"),
            },
            bytes,
        )
    }

    /// What it begins with.
    pub const fn header(&self) -> abi::EventHeader {
        match self {
            Self::Note(event) => event.header,
            Self::Expression(event) => event.header,
            Self::Value(event) => event.header,
            Self::Modulation(event) => event.header,
            Self::Midi(event) => event.header,
            Self::Packet(event) => event.header,
            Self::Sysex(event, _) => event.header,
            Self::Other(header) => *header,
        }
    }

    /// Itself in another block, from so many samples of this one on.
    #[must_use]
    pub fn moved(&self, by: u32) -> Self {
        let mut moved = self.clone();
        let header = match &mut moved {
            Self::Note(event) => &mut event.header,
            Self::Expression(event) => &mut event.header,
            Self::Value(event) => &mut event.header,
            Self::Modulation(event) => &mut event.header,
            Self::Midi(event) => &mut event.header,
            Self::Packet(event) => &mut event.header,
            Self::Sysex(event, bytes) => {
                event.buffer = bytes.as_ptr();
                &mut event.header
            }
            Self::Other(header) => header,
        };
        header.time -= by;
        moved
    }

    /// The pointer that the interface has of it.
    const fn raw(&self) -> *const abi::EventHeader {
        match self {
            Self::Note(event) => ptr::from_ref(event).cast(),
            Self::Expression(event) => ptr::from_ref(event).cast(),
            Self::Value(event) => ptr::from_ref(event).cast(),
            Self::Modulation(event) => ptr::from_ref(event).cast(),
            Self::Midi(event) => ptr::from_ref(event).cast(),
            Self::Packet(event) => ptr::from_ref(event).cast(),
            Self::Sysex(event, _) => ptr::from_ref(event).cast(),
            Self::Other(header) => ptr::from_ref(header),
        }
    }

    /// A copy of the event at a pointer that the plugin gave.
    fn copied(raw: *const abi::EventHeader) -> Self {
        /// The event as the type of its kind.
        fn read<T: Copy>(raw: *const abi::EventHeader, header: abi::EventHeader) -> T {
            assert_eq!(usize::try_from(header.size), Ok(size_of::<T>()));
            // SAFETY: the plugin's event of that kind, whose size is the type's.
            unsafe { raw.cast::<T>().read_unaligned() }
        }
        // SAFETY: an event of the plugin's, which begins with its header.
        let header = unsafe { raw.read_unaligned() };
        assert_eq!(header.space_id, abi::CORE_EVENTS);
        match header.kind {
            abi::EVENT_NOTE_END => Self::Note(read(raw, header)),
            abi::EVENT_PARAM_VALUE => Self::Value(read(raw, header)),
            abi::EVENT_MIDI_SYSEX => {
                let mut event: abi::SysexEvent = read(raw, header);
                let length = usize::try_from(event.size).expect("a short message");
                // SAFETY: the event's bytes, which lie there until the host has copied them.
                let bytes = unsafe { core::slice::from_raw_parts(event.buffer, length) }.to_vec();
                event.buffer = ptr::null();
                Self::Sysex(event, bytes)
            }
            kind => panic!("an event of kind {kind}"),
        }
    }
}

/// The events of a list of [`with_events`].
///
/// # Safety
///
/// The pointer is that of such a list.
unsafe fn listed<'a>(list: *const abi::InputEvents) -> &'a [Event] {
    // SAFETY: the caller's.
    let list = unsafe { &*list };
    // SAFETY: the list's own is the slice.
    unsafe { *list.ctx.cast::<&[Event]>() }
}

/// How many events a list has.
unsafe extern "C" fn size(list: *const abi::InputEvents) -> u32 {
    // SAFETY: the plugin gives back the list that it was given.
    let events = unsafe { listed(list) };
    if CLUMSY.get() {
        drop(black_box(vec![0_u8; 100]));
    }
    u32::try_from(events.len()).expect("a short list")
}

/// The event at a place of a list.
unsafe extern "C" fn get(list: *const abi::InputEvents, place: u32) -> *const abi::EventHeader {
    // SAFETY: the plugin gives back the list that it was given.
    let events = unsafe { listed(list) };
    let place = usize::try_from(place).expect("a place");
    events.get(place).expect("a place of the list's").raw()
}

/// Gives the plugin a list of events.
fn with_events<R>(events: &[Event], call: impl FnOnce(*const abi::InputEvents) -> R) -> R {
    let mut events = events;
    let list = abi::InputEvents {
        ctx: ptr::from_mut(&mut events).cast(),
        size: Some(size),
        get: Some(get),
    };
    call(&raw const list)
}

/// What the plugin sends, as far as there is room.
#[derive(Debug)]
struct Outgoing {
    events: RefCell<Vec<Event>>,
    room: usize,
}

/// Takes a copy of an event, if there is room.
unsafe extern "C" fn try_push(list: *const abi::OutputEvents, event: *const abi::EventHeader) -> bool {
    hosted(|| {
        // SAFETY: the plugin gives back the list that it was given.
        let list = unsafe { &*list };
        // SAFETY: the list of `with_room`, whose own is what goes out.
        let outgoing = unsafe { &*list.ctx.cast::<Outgoing>() };
        let mut events = outgoing.events.borrow_mut();
        let taken = events.len() < outgoing.room;
        if taken {
            events.push(Event::copied(event));
        }
        taken
    })
}

/// Gives the plugin a list for so many events at most, and gives what it sent.
fn with_room<R>(room: usize, call: impl FnOnce(*const abi::OutputEvents) -> R) -> (R, Vec<Event>) {
    let mut outgoing = Outgoing {
        events: RefCell::new(Vec::new()),
        room,
    };
    let list = abi::OutputEvents {
        ctx: ptr::from_mut(&mut outgoing).cast(),
        try_push: Some(try_push),
    };
    let result = call(&raw const list);
    (result, outgoing.events.into_inner())
}

/// What a host's functions were called for.
#[derive(Debug, Default)]
pub struct Seen {
    pub restarts: AtomicU32,
    pub processes: AtomicU32,
    pub callbacks: AtomicU32,
    pub flushes: AtomicU32,
    pub changes: AtomicU32,
    pub latencies: AtomicU32,
    pub voices: AtomicU32,
    /// The flags with which the parameters and the ports were to be asked for again.
    pub rescans: Mutex<Vec<u32>>,
    pub ports: Mutex<Vec<u32>>,
    /// Whether the host cannot take a port of other channels.
    pub fixed: AtomicBool,
    /// The parameters that there are no longer.
    pub cleared: Mutex<Vec<u32>>,
    pub lines: Mutex<Vec<(i32, String)>>,
}

impl Seen {
    /// How many times something was asked for since the last time that this was asked.
    pub fn taken(count: &AtomicU32) -> u32 {
        count.swap(0, Ordering::Relaxed)
    }

    /// What was noted since then.
    pub fn list<T>(list: &Mutex<Vec<T>>) -> Vec<T> {
        core::mem::take(&mut list.lock().expect("a list"))
    }
}

/// What a host's functions have noted.
///
/// # Safety
///
/// The pointer is that of a [`Simulator`]'s host.
unsafe fn seen<'a>(host: *const abi::Host) -> &'a Seen {
    // SAFETY: the caller's.
    let host = unsafe { &*host };
    // SAFETY: the host's own is what it has seen, for as long as it lives.
    unsafe { &*host.host_data.cast::<Seen>() }
}

/// Counts a call.
///
/// # Safety
///
/// As for [`seen`].
unsafe fn counted(host: *const abi::Host, of: impl FnOnce(&Seen) -> &AtomicU32) {
    // SAFETY: the caller's.
    of(unsafe { seen(host) }).fetch_add(1, Ordering::Relaxed);
}

/// Asserts that the main thread calls.
fn on_main() {
    assert_eq!(ROLE.get(), Role::Main, "a function of the main thread's");
}

unsafe extern "C" fn request_restart(host: *const abi::Host) {
    // SAFETY: the plugin gives back the host that it was given.
    unsafe { counted(host, |seen| &seen.restarts) };
}

unsafe extern "C" fn request_process(host: *const abi::Host) {
    // SAFETY: as above.
    unsafe { counted(host, |seen| &seen.processes) };
}

unsafe extern "C" fn request_callback(host: *const abi::Host) {
    // SAFETY: as above.
    unsafe { counted(host, |seen| &seen.callbacks) };
}

unsafe extern "C" fn request_flush(host: *const abi::Host) {
    on_main();
    // SAFETY: as above.
    unsafe { counted(host, |seen| &seen.flushes) };
}

unsafe extern "C" fn mark_dirty(host: *const abi::Host) {
    on_main();
    // SAFETY: as above.
    unsafe { counted(host, |seen| &seen.changes) };
}

unsafe extern "C" fn latency_changed(host: *const abi::Host) {
    on_main();
    // SAFETY: as above.
    unsafe { counted(host, |seen| &seen.latencies) };
}

unsafe extern "C" fn voices_changed(host: *const abi::Host) {
    on_main();
    // SAFETY: as above.
    unsafe { counted(host, |seen| &seen.voices) };
}

unsafe extern "C" fn rescan_params(host: *const abi::Host, flags: u32) {
    on_main();
    // SAFETY: as above.
    unsafe { seen(host) }.rescans.lock().expect("a list").push(flags);
}

unsafe extern "C" fn clear_param(host: *const abi::Host, id: u32, flags: u32) {
    on_main();
    assert_eq!(flags, abi::PARAM_CLEAR_ALL);
    // SAFETY: as above.
    unsafe { seen(host) }.cleared.lock().expect("a list").push(id);
}

unsafe extern "C" fn takes_ports_flag(host: *const abi::Host, _: u32) -> bool {
    on_main();
    // SAFETY: as above.
    !unsafe { seen(host) }.fixed.load(Ordering::Relaxed)
}

unsafe extern "C" fn rescan_ports(host: *const abi::Host, flags: u32) {
    on_main();
    // SAFETY: as above.
    unsafe { seen(host) }.ports.lock().expect("a list").push(flags);
}

unsafe extern "C" fn log(host: *const abi::Host, severity: i32, line: *const c_char) {
    // From any thread, but that the plugin allocates its lines.
    assert_ne!(ROLE.get(), Role::Audio);
    // SAFETY: the plugin's line, a string that ends.
    let line = unsafe { CStr::from_ptr(line) }.to_str().expect("UTF-8").to_owned();
    // SAFETY: as above.
    unsafe { seen(host) }
        .lines
        .lock()
        .expect("a list")
        .push((severity, line));
}

unsafe extern "C" fn is_main_thread(_: *const abi::Host) -> bool {
    ROLE.get() == Role::Main
}

unsafe extern "C" fn is_audio_thread(_: *const abi::Host) -> bool {
    ROLE.get() == Role::Audio
}

/// The host's own extensions.
unsafe extern "C" fn get_extension(_: *const abi::Host, id: *const c_char) -> *const c_void {
    static PARAMS: abi::HostParams = abi::HostParams {
        rescan: Some(rescan_params),
        clear: Some(clear_param),
        request_flush: Some(request_flush),
    };
    static STATE: abi::HostState = abi::HostState {
        mark_dirty: Some(mark_dirty),
    };
    static AUDIO_PORTS: abi::HostAudioPorts = abi::HostAudioPorts {
        is_rescan_flag_supported: Some(takes_ports_flag),
        rescan: Some(rescan_ports),
    };
    static LATENCY: abi::HostLatency = abi::HostLatency {
        changed: Some(latency_changed),
    };
    static VOICE_INFO: abi::HostVoiceInfo = abi::HostVoiceInfo {
        changed: Some(voices_changed),
    };
    static LOG: abi::HostLog = abi::HostLog { log: Some(log) };
    static THREAD_CHECK: abi::HostThreadCheck = abi::HostThreadCheck {
        is_main_thread: Some(is_main_thread),
        is_audio_thread: Some(is_audio_thread),
    };
    // SAFETY: the plugin's identifier, a string that ends.
    let id = unsafe { CStr::from_ptr(id) };
    if id == abi::EXT_PARAMS {
        (&raw const PARAMS).cast()
    } else if id == abi::EXT_STATE {
        (&raw const STATE).cast()
    } else if id == abi::EXT_AUDIO_PORTS {
        (&raw const AUDIO_PORTS).cast()
    } else if id == abi::EXT_LATENCY {
        (&raw const LATENCY).cast()
    } else if id == abi::EXT_VOICE_INFO {
        (&raw const VOICE_INFO).cast()
    } else if id == abi::EXT_LOG {
        (&raw const LOG).cast()
    } else if id == abi::EXT_THREAD_CHECK {
        (&raw const THREAD_CHECK).cast()
    } else {
        ptr::null()
    }
}

/// How the host gives a block its output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Wide,
    Narrow,
}

/// A block as the plugin rendered it.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// The channels, those of 32 bits as they were given.
    pub channels: Vec<Vec<f64>>,
    /// What the plugin sent.
    pub sent: Vec<Event>,
    pub status: i32,
}

/// A host with an instance of the plugin, which is taken down with it.
#[derive(Debug)]
pub struct Simulator {
    /// The host, where the plugin has it.
    host: Box<UnsafeCell<abi::Host>>,
    pub seen: Box<Seen>,
    plugin: *const abi::Plugin,
    /// The plugin's functions.
    table: abi::Plugin,
    pub channels: u32,
    /// The steady count of the samples that have gone by, below 0 where the host has none.
    pub steady: AtomicI64,
}

// SAFETY: the pointers are the plugin's and the host's own, whose functions the interface has the
// threads call that the tests call them from.
unsafe impl Send for Simulator {}
// SAFETY: as above.
unsafe impl Sync for Simulator {}

impl Default for Simulator {
    fn default() -> Self {
        Self::new()
    }
}

impl Simulator {
    /// Makes an instance through the library's entry, and has it initialized.
    pub fn new() -> Self {
        let path = c"/nowhere/keptone.clap";
        let init = clap_entry.init.expect("an entry");
        // SAFETY: the entry's function, with a string that ends.
        assert!(unsafe { init(path.as_ptr()) });
        let get_factory = clap_entry.get_factory.expect("an entry");
        // SAFETY: as above.
        let factory = unsafe { get_factory(abi::PLUGIN_FACTORY_ID.as_ptr()) }.cast::<abi::PluginFactory>();
        // SAFETY: the factory of that identifier, which the library keeps.
        let create = unsafe { factory.as_ref() }
            .expect("a factory")
            .create_plugin
            .expect("a factory");
        let seen = Box::new(Seen::default());
        let host = Box::new(UnsafeCell::new(abi::Host {
            clap_version: abi::VERSION,
            host_data: ptr::from_ref(&*seen).cast_mut().cast(),
            name: c"a simulator".as_ptr(),
            vendor: c"Keptone".as_ptr(),
            url: c"".as_ptr(),
            version: c"1".as_ptr(),
            get_extension: Some(get_extension),
            request_restart: Some(request_restart),
            request_process: Some(request_process),
            request_callback: Some(request_callback),
        }));
        // SAFETY: the factory's function, with a host that outlives what it makes and a string.
        let plugin = unsafe { create(factory, host.get(), c"jp.yumakakei.keptone".as_ptr()) };
        // SAFETY: the plugin's table, which lies there until it is destroyed.
        let table = *unsafe { plugin.as_ref() }.expect("a plugin");
        let init = table.init.expect("a plugin");
        // SAFETY: the plugin's function, with the plugin.
        assert!(unsafe { init(plugin) });
        Self {
            host,
            seen,
            plugin,
            table,
            channels: 2,
            steady: AtomicI64::new(-1),
        }
    }

    /// The plugin's pointer, for a call by hand.
    pub const fn raw(&self) -> (*const abi::Plugin, abi::Plugin) {
        (self.plugin, self.table)
    }

    /// Whether the library makes a plugin of an identifier for this host.
    pub fn makes(&self, id: &CStr) -> bool {
        let get_factory = clap_entry.get_factory.expect("an entry");
        // SAFETY: the entry's function, with a string that ends.
        let factory = unsafe { get_factory(abi::PLUGIN_FACTORY_ID.as_ptr()) }.cast::<abi::PluginFactory>();
        // SAFETY: the factory of that identifier, which the library keeps.
        let create = unsafe { factory.as_ref() }
            .expect("a factory")
            .create_plugin
            .expect("a factory");
        // SAFETY: the factory's function, with a host that outlives what it makes and a string.
        let plugin = unsafe { create(factory, self.host.get(), id.as_ptr()) };
        // SAFETY: the plugin's table, which lies there until it is destroyed, or null.
        let Some(table) = (unsafe { plugin.as_ref() }).copied() else {
            return false;
        };
        // SAFETY: the plugin's function, with the plugin, which no one calls from here on.
        unsafe { table.destroy.expect("a plugin")(plugin) };
        true
    }

    /// The table of an extension of the plugin's, of the type that its identifier has.
    ///
    /// # Safety
    ///
    /// The type is the identifier's.
    pub unsafe fn extension<T: Copy>(&self, id: &CStr) -> Option<T> {
        let get = self.table.get_extension.expect("a plugin");
        // SAFETY: the plugin's function, with the plugin and a string that ends.
        let table = unsafe { get(self.plugin, id.as_ptr()) };
        // SAFETY: the caller's.
        unsafe { table.cast::<T>().as_ref() }.copied()
    }

    /// The plugin's parameters.
    pub fn params(&self) -> abi::PluginParams {
        // SAFETY: the type of that identifier.
        unsafe { self.extension(abi::EXT_PARAMS) }.expect("parameters")
    }

    /// How many there are.
    pub fn count(&self) -> u32 {
        let count = self.params().count.expect("a table");
        // SAFETY: the plugin's function, with the plugin.
        unsafe { count(self.plugin) }
    }

    /// What the parameter at a place is.
    pub fn info(&self, place: u32) -> Option<abi::ParamInfo> {
        let get = self.params().get_info.expect("a table");
        let mut info = core::mem::MaybeUninit::uninit();
        // SAFETY: the plugin's function, with the plugin and room for an answer.
        let given = unsafe { get(self.plugin, place, info.as_mut_ptr()) };
        // SAFETY: the plugin says that it has written it.
        given.then(|| unsafe { info.assume_init() })
    }

    /// The value of a parameter.
    pub fn value(&self, id: u32) -> Option<f64> {
        let get = self.params().get_value.expect("a table");
        let mut value = f64::NAN;
        // SAFETY: the plugin's function, with the plugin and room for a number.
        unsafe { get(self.plugin, id, &raw mut value) }.then_some(value)
    }

    /// The text of a value, in so many bytes.
    pub fn text(&self, id: u32, value: f64, room: usize) -> Option<String> {
        let get = self.params().value_to_text.expect("a table");
        let mut text: Vec<c_char> = vec![1; room];
        let count = u32::try_from(room).expect("a short text");
        // SAFETY: the plugin's function, with the plugin and room for so many bytes.
        let given = unsafe { get(self.plugin, id, value, text.as_mut_ptr(), count) };
        given.then(|| string(&text))
    }

    /// The value of a text.
    pub fn read(&self, id: u32, text: &str) -> Option<f64> {
        let get = self.params().text_to_value.expect("a table");
        let text = CString::new(text).expect("a text");
        let mut value = f64::NAN;
        // SAFETY: the plugin's function, with the plugin, a string that ends and room for a number.
        unsafe { get(self.plugin, id, text.as_ptr(), &raw mut value) }.then_some(value)
    }

    /// Activates the plugin at a rate, and has it start to process.
    pub fn activate(&self, rate: f64) -> bool {
        let activate = self.table.activate.expect("a plugin");
        // SAFETY: the plugin's function, with the plugin.
        if !unsafe { activate(self.plugin, rate, 1, 1 << 20) } {
            return false;
        }
        let start = self.table.start_processing.expect("a plugin");
        // SAFETY: as above.
        audio(|| unsafe { start(self.plugin) })
    }

    /// Has it stop, and deactivates it.
    pub fn deactivate(&self) {
        let stop = self.table.stop_processing.expect("a plugin");
        // SAFETY: the plugin's function, with the plugin.
        audio(|| unsafe { stop(self.plugin) });
        let deactivate = self.table.deactivate.expect("a plugin");
        // SAFETY: as above.
        unsafe { deactivate(self.plugin) };
    }

    /// Has it forget what sounds.
    pub fn reset(&self) {
        let reset = self.table.reset.expect("a plugin");
        // SAFETY: the plugin's function, with the plugin.
        audio(|| unsafe { reset(self.plugin) });
    }

    /// Renders a block of so many samples with events, and room for so many of the plugin's.
    pub fn render(&self, events: &[Event], samples: u32, format: Format, room: usize) -> Block {
        let length = usize::try_from(samples).expect("a short block");
        let count = usize::try_from(self.channels).expect("a few");
        // What lay there is to be written over.
        let mut wide = vec![vec![f64::NAN; length]; count];
        let mut narrow = vec![vec![f32::NAN; length]; count];
        let mut wides: Vec<*mut f64> = wide.iter_mut().map(Vec::as_mut_ptr).collect();
        let mut narrows: Vec<*mut f32> = narrow.iter_mut().map(Vec::as_mut_ptr).collect();
        let mut output = abi::AudioBuffer {
            data32: ptr::null_mut(),
            data64: ptr::null_mut(),
            channel_count: self.channels,
            latency: 0,
            constant_mask: u64::MAX,
        };
        match format {
            Format::Wide => output.data64 = wides.as_mut_ptr(),
            Format::Narrow => output.data32 = narrows.as_mut_ptr(),
        }
        let process = self.table.process.expect("a plugin");
        let (status, sent) = with_room(room, |out_events| {
            with_events(events, |in_events| {
                let block = abi::Process {
                    steady_time: self.steady.load(Ordering::Relaxed),
                    frames_count: samples,
                    transport: ptr::null(),
                    audio_inputs: ptr::null(),
                    audio_outputs: &raw mut output,
                    audio_inputs_count: 0,
                    audio_outputs_count: 1,
                    in_events,
                    out_events,
                };
                // SAFETY: the plugin's function, with the plugin and a block whose pointers are
                // valid until it returns.
                audio(|| unsafe { process(self.plugin, &raw const block) })
            })
        });
        self.sleep(u64::from(samples));
        // It does not say of any channel that its samples are all one value.
        assert!(status == abi::PROCESS_ERROR || output.constant_mask == 0);
        let channels = match format {
            Format::Wide => wide,
            Format::Narrow => narrow
                .iter()
                .map(|channel| channel.iter().map(|&sample| f64::from(sample)).collect())
                .collect(),
        };
        Block { channels, sent, status }
    }

    /// Lets so many samples go by without a block, where it counts them.
    pub fn sleep(&self, samples: u64) {
        let steady = self.steady.load(Ordering::Relaxed);
        if steady >= 0 {
            let later = steady.saturating_add(i64::try_from(samples).unwrap_or(i64::MAX));
            self.steady.store(later, Ordering::Relaxed);
        }
    }

    /// Renders a block in 64 bits, with room for whatever the plugin sends.
    pub fn block(&self, events: &[Event], samples: u32) -> Block {
        self.render(events, samples, Format::Wide, usize::MAX)
    }

    /// Gives events where no block is rendered, on the audio thread or on the main one.
    pub fn flush(&self, events: &[Event], role: Role) -> Vec<Event> {
        let flush = self.params().flush.expect("a table");
        let ((), sent) = with_room(usize::MAX, |out| {
            with_events(events, |events| {
                // SAFETY: the plugin's function, with the plugin and lists that are valid until it
                // returns.
                let call = || unsafe { flush(self.plugin, events, out) };
                match role {
                    Role::Audio => audio(call),
                    Role::Main => call(),
                    Role::Other => elsewhere(call),
                }
            });
        });
        sent
    }

    /// Calls the plugin on the main thread, if it asked for that, and says whether it did.
    pub fn attend(&self) -> bool {
        let asked = Seen::taken(&self.seen.callbacks) > 0;
        if asked {
            let call = self.table.on_main_thread.expect("a plugin");
            // SAFETY: the plugin's function, with the plugin.
            unsafe { call(self.plugin) };
        }
        asked
    }

    /// The state, through a stream that takes so many bytes at once, and fails after so many.
    pub fn save(&self, piece: usize, most: usize) -> Option<Vec<u8>> {
        // SAFETY: the type of that identifier.
        let table: abi::PluginState = unsafe { self.extension(abi::EXT_STATE) }.expect("a state");
        let mut file = File {
            bytes: Vec::new(),
            taken: 0,
            piece,
            most,
        };
        let stream = abi::OutputStream {
            ctx: ptr::from_mut(&mut file).cast(),
            write: Some(write),
        };
        let save = table.save.expect("a table");
        // SAFETY: the plugin's function, with the plugin and a stream that is valid until it returns.
        unsafe { save(self.plugin, &raw const stream) }.then_some(file.bytes)
    }

    /// Gives it a state, through a stream that gives so many bytes at once, and fails after so
    /// many.
    pub fn load(&self, bytes: &[u8], piece: usize, most: usize) -> bool {
        // SAFETY: the type of that identifier.
        let table: abi::PluginState = unsafe { self.extension(abi::EXT_STATE) }.expect("a state");
        let mut file = File {
            bytes: bytes.to_vec(),
            taken: 0,
            piece,
            most,
        };
        let stream = abi::InputStream {
            ctx: ptr::from_mut(&mut file).cast(),
            read: Some(read),
        };
        let load = table.load.expect("a table");
        // SAFETY: the plugin's function, with the plugin and a stream that is valid until it returns.
        unsafe { load(self.plugin, &raw const stream) }
    }
}

impl Drop for Simulator {
    fn drop(&mut self) {
        let destroy = self.table.destroy.expect("a plugin");
        // SAFETY: the plugin's function, with the plugin, which no one calls from here on.
        unsafe { destroy(self.plugin) };
        let deinit = clap_entry.deinit.expect("an entry");
        // SAFETY: the entry's function.
        unsafe { deinit() };
    }
}

/// A stream's bytes, which a call moves so many of at most, until so many have moved.
#[derive(Debug)]
struct File {
    bytes: Vec<u8>,
    taken: usize,
    piece: usize,
    most: usize,
}

unsafe extern "C" fn write(stream: *const abi::OutputStream, bytes: *const c_void, count: u64) -> i64 {
    // SAFETY: the plugin gives back the stream that it was given.
    let stream = unsafe { &*stream };
    // SAFETY: the stream of `Simulator::save`, whose own is the file.
    let file = unsafe { &mut *stream.ctx.cast::<File>() };
    if file.bytes.len() >= file.most {
        return -1;
    }
    let count = usize::try_from(count).expect("a length").min(file.piece);
    // SAFETY: the plugin's bytes, as many as it says.
    let bytes = unsafe { core::slice::from_raw_parts(bytes.cast::<u8>(), count) };
    file.bytes.extend_from_slice(bytes);
    i64::try_from(count).expect("a length")
}

unsafe extern "C" fn read(stream: *const abi::InputStream, bytes: *mut c_void, count: u64) -> i64 {
    // SAFETY: the plugin gives back the stream that it was given.
    let stream = unsafe { &*stream };
    // SAFETY: the stream of `Simulator::load`, whose own is the file.
    let file = unsafe { &mut *stream.ctx.cast::<File>() };
    if file.taken >= file.most {
        return -1;
    }
    let rest = &file.bytes[file.taken..];
    let count = usize::try_from(count)
        .expect("a length")
        .min(file.piece)
        .min(rest.len());
    // SAFETY: the plugin's room, for as many bytes as it says.
    unsafe { ptr::copy_nonoverlapping(rest.as_ptr(), bytes.cast::<u8>(), count) };
    file.taken += count;
    i64::try_from(count).expect("a length")
}

/// The text of an array of characters that ends with a 0.
pub fn string(text: &[c_char]) -> String {
    let bytes: Vec<u8> = text.iter().map(|character| character.to_ne_bytes()[0]).collect();
    let text = CStr::from_bytes_until_nul(&bytes).expect("a text that ends");
    text.to_str().expect("UTF-8").to_owned()
}

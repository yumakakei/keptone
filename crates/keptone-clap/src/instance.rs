// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance of the plugin: its table of functions, and what each of them does
//! (docs/DESIGN.md §5, §7.1).

use core::ffi::{CStr, c_char, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use keptone_host::io::narrowed;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Error, Plugin, Shape, Telling};
use keptone_rt::open;

use crate::events::{Events, Sent};
use crate::gui::{self, Gui};
use crate::host::Host;
use crate::{abi, extensions, factory};

/// The samples that are rendered at once: a longer block is rendered in pieces of so many, by
/// the same laws as in one, so that an instance needs no room for the longest that a host may
/// give.
const FRAMES: usize = 1024;

/// An instance of the plugin.
#[derive(Debug)]
pub(crate) struct Instance {
    /// What the host has of it, whose `plugin_data` points at this.
    table: abi::Plugin,
    pub(crate) host: Host,
    /// Keptone, for the threads that call it.
    pub(crate) plugin: Plugin,
    /// The piece of a block that is being rendered, on the audio thread.
    piece: Mutex<Piece>,
    /// Whether the plugin is active, for the main thread.
    active: AtomicBool,
    /// Whether the host had no room for a parameter's value that the audio thread sent it, for
    /// which the main thread is then to have it ask.
    missed: AtomicBool,
    /// What the host has been told, on the main thread.
    told: Mutex<Told>,
    /// The editor, on the main thread, once the host has made one.
    pub(crate) gui: Mutex<Option<Gui>>,
    /// The keys that the editor has no use for, on their way to the main thread, which hands them to the host.
    pub(crate) keys: gui::Keys,
}

/// The channels of a piece of a block, in 64 bits as they are rendered and in 32.
#[derive(Debug)]
struct Piece {
    wide: [[f64; FRAMES]; 2],
    narrow: [f32; FRAMES],
}

/// What the host has been told, or has asked for.
#[derive(Debug)]
struct Told {
    shape: Option<Shape>,
    latency: u32,
    /// The voices that it asked for last.
    voices: Option<u32>,
}

impl Instance {
    /// Makes one for a host, which frees it by its table's `destroy`; null where there is no
    /// host.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to a host that lives for as long as the instance does.
    pub(crate) unsafe fn make(host: *const abi::Host) -> *const abi::Plugin {
        // SAFETY: the caller's.
        let Some(host) = (unsafe { Host::new(host) }) else {
            return ptr::null();
        };
        let instance = Box::new(Self {
            table: abi::Plugin {
                desc: factory::descriptor(),
                plugin_data: ptr::null_mut(),
                init: Some(init),
                destroy: Some(destroy),
                activate: Some(activate),
                deactivate: Some(deactivate),
                start_processing: Some(start_processing),
                stop_processing: Some(stop_processing),
                reset: Some(reset),
                process: Some(process),
                get_extension: Some(get_extension),
                on_main_thread: Some(on_main_thread),
            },
            host,
            plugin: Plugin::telling(Telling::Blocks),
            piece: Mutex::new(Piece {
                wide: [[0.0; FRAMES]; 2],
                narrow: [0.0; FRAMES],
            }),
            active: AtomicBool::new(false),
            missed: AtomicBool::new(false),
            told: Mutex::new(Told {
                shape: None,
                latency: 0,
                voices: None,
            }),
            gui: Mutex::new(None),
            keys: gui::Keys::default(),
        });
        // A system's `Mutex` may take what it needs at its first use, which is here.
        drop(open(&instance.piece));
        let raw = Box::into_raw(instance);
        // SAFETY: the box's own pointer, which nothing else has yet.
        let table = unsafe { &raw mut (*raw).table };
        // SAFETY: as above.
        let data = unsafe { &raw mut (*table).plugin_data };
        // SAFETY: as above.
        unsafe { data.write(raw.cast()) };
        table
    }

    /// The instance of a pointer that the host was given, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one that [`Instance::make`] gave and `destroy` has not taken.
    pub(crate) unsafe fn of<'a>(plugin: *const abi::Plugin) -> Option<&'a Self> {
        // SAFETY: the caller's.
        let table = unsafe { plugin.as_ref() }?;
        // SAFETY: `make` had it point at the instance, which lives until `destroy`.
        unsafe { table.plugin_data.cast::<Self>().as_ref() }
    }

    /// The parts that the host's parameters are counted by, and whether the voices have LFOs of
    /// their own.
    pub(crate) fn shape(&self) -> Option<Shape> {
        self.host.expect_main();
        self.plugin.shape()
    }

    /// Whether the plugin is active.
    fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Writes a refusal into the host's log.
    fn refuse(&self, what: &str, error: &Error) {
        let severity = if *error == Error::Busy {
            abi::LOG_HOST_MISBEHAVING
        } else {
            abi::LOG_ERROR
        };
        self.host.log(severity, &format!("Keptone: {what}: {error}"));
    }

    fn activate(&self, rate: f64) -> bool {
        self.host.expect_main();
        if let Err(error) = self.plugin.activate(rate) {
            self.refuse("it cannot be activated", &error);
            return false;
        }
        self.active.store(true, Ordering::Relaxed);
        let (latency, voices) = (self.latency(), self.voices());
        let [mut later, mut others] = [false; 2];
        if let Some(mut told) = open(&self.told) {
            later = told.latency != latency;
            told.latency = latency;
            // Of the voices only a host that has asked for them.
            others = told.voices.is_some() && told.voices != voices;
            if others {
                told.voices = voices;
            }
        }
        if later {
            self.host.latency_changed();
        }
        if others {
            self.host.voices_changed();
        }
        true
    }

    fn deactivate(&self) {
        self.host.expect_main();
        if let Err(error) = self.plugin.deactivate() {
            self.refuse("it cannot be deactivated", &error);
            return;
        }
        self.active.store(false, Ordering::Relaxed);
        self.tell_shape();
    }

    /// The samples by which the output comes late.
    pub(crate) fn latency(&self) -> u32 {
        let latency = self.plugin.latency().unwrap_or(0);
        u32::try_from(latency).unwrap_or(u32::MAX)
    }

    /// The voices that sound at once at most.
    fn voices(&self) -> Option<u32> {
        let shape = self.plugin.shape()?;
        Some(u32::try_from(shape.voices).unwrap_or(u32::MAX))
    }

    /// The voices, for a host that asks.
    pub(crate) fn asked_voices(&self) -> Option<u32> {
        self.host.expect_main();
        let voices = self.voices();
        if let Some(mut told) = open(&self.told) {
            told.voices = voices;
        }
        voices
    }

    /// Takes a state from its text.
    pub(crate) fn load(&self, text: &[u8]) -> bool {
        self.host.expect_main();
        if let Err(error) = self.plugin.load(text) {
            self.refuse("a state was not taken", &error);
            return false;
        }
        self.attend();
        true
    }

    /// Does what waits for the main thread, and tells the host what it is to be told.
    pub(crate) fn attend(&self) {
        self.host.expect_main();
        if self.missed.swap(false, Ordering::Relaxed) {
            self.host.rescan_params(abi::PARAM_RESCAN_VALUES);
        }
        let Some(attention) = self.plugin.attend() else {
            return;
        };
        for ask in attention.asks {
            match ask {
                Ask::Values => {
                    self.host.rescan_params(abi::PARAM_RESCAN_VALUES);
                    self.tell_shape();
                }
                Ask::Changed => self.host.mark_dirty(),
                // CLAP has them in an extension that Keptone does not have (docs/DESIGN.md §7.1).
                Ask::Programs => {}
                Ask::Restart => self.host.request_restart(),
                Ask::Process => self.host.request_process(),
            }
        }
        for report in attention.reports {
            self.host.log(abi::LOG_WARNING, &format!("Keptone: {report}"));
        }
        // The host may take the editor down as soon as it hears of that.
        let has_closed = open(&self.gui).is_some_and(|mut gui| gui.as_mut().is_some_and(Gui::has_closed));
        if has_closed {
            self.host.editor_closed();
        }
    }

    /// Notes what the host has asked for, by which it is then told of changes.
    pub(crate) fn seen(&self, shape: &Shape) {
        if let Some(mut told) = open(&self.told) {
            told.shape = Some(shape.clone());
        }
    }

    /// Has the host ask again for what it has seen otherwise: which parameters there are and the
    /// channels of the output, which stay as they are while the plugin is active, and which
    /// parameters are hidden.
    fn tell_shape(&self) {
        let Some(shape) = self.plugin.shape() else {
            return;
        };
        let before = open(&self.told).and_then(|mut told| told.shape.replace(shape.clone()));
        let Some(before) = before.filter(|before| *before != shape) else {
            return;
        };
        if self.is_active() {
            self.host.rescan_params(abi::PARAM_RESCAN_INFO);
            return;
        }
        // Those that there are no longer.
        let is_gone = |parameter: &Parameter| parameter.place(shape.extent).is_none();
        for parameter in Parameter::all(before.extent).filter(is_gone) {
            self.host.clear_param(parameter.id().bits());
        }
        self.host.rescan_params(abi::PARAM_RESCAN_ALL);
        if before.channels != shape.channels {
            self.host.rescan_channels();
        }
    }

    /// Takes the events that a host gives where it renders no block, and gives it those of what a user has moved
    /// in the editor.
    ///
    /// # Safety
    ///
    /// As [`Events::of`] and [`Sent::to`] have it.
    pub(crate) unsafe fn flush(&self, events: *const abi::InputEvents, sent: *const abi::OutputEvents) {
        // SAFETY: the caller's.
        let events = unsafe { Events::of(events) };
        // SAFETY: the caller's.
        let mut sent = unsafe { Sent::to(sent, 0) };
        let Some(status) = self.plugin.flush_to(&events, &mut sent) else {
            return;
        };
        if status.attend {
            self.host.request_callback();
        }
        // What came here may go to its new value in a line, whose samples a plugin that sleeps would
        // come to with the next note alone.
        if !status.quiet {
            self.host.wake();
        }
    }

    /// Renders a block, in pieces.
    ///
    /// # Safety
    ///
    /// The block's pointers are those of a host's for `process`: each null or valid until it
    /// returns, the channels of its output as long as the block.
    unsafe fn process(&self, block: &abi::Process) -> i32 {
        // SAFETY: the block's events, until it is rendered.
        let events = unsafe { Events::of(block.in_events) };
        // SAFETY: as above.
        let mut sent = unsafe { Sent::to(block.out_events, block.frames_count) };
        let output = if block.audio_outputs_count > 0 {
            // SAFETY: the block's first output, or null.
            unsafe { block.audio_outputs.as_mut() }
        } else {
            None
        };
        let Some(mut piece) = open(&self.piece) else {
            return abi::PROCESS_ERROR;
        };
        let Piece { wide, narrow } = &mut *piece;
        let frames = usize::try_from(block.frames_count).unwrap_or(0);
        let mut attend = false;
        // A host that does not count its samples gives -1.
        self.plugin.arrive(u64::try_from(block.steady_time).ok());
        let (mut from, mut next) = (0, 0);
        let quiet = loop {
            let until = (from + FRAMES).min(frames);
            let [start, before] = [from, until].map(|sample| u32::try_from(sample).unwrap_or(u32::MAX));
            // The last piece takes every event that is left, as the block would.
            let window = events.between(next, (until < frames).then_some(before), start);
            sent.start = start;
            let [left, right] = &mut *wide;
            let length = until - from;
            // Both channels, of which the host takes those that it has.
            let channels = &mut [&mut left[..length], &mut right[..length]];
            let Some(status) = self.plugin.process(&window, &mut sent, channels) else {
                return abi::PROCESS_ERROR;
            };
            if let Some(output) = &output {
                for (channel, samples) in (0..output.channel_count).zip(wide.iter()) {
                    // SAFETY: the block's output has the channel, as long as the block, of which
                    // the piece is a part.
                    unsafe { write(output, channel, from, &samples[..length], narrow) };
                }
            }
            attend |= status.attend;
            (from, next) = (until, window.end());
            if from >= frames {
                break status.quiet;
            }
        };
        if let Some(output) = output {
            output.constant_mask = 0;
        }
        if sent.missed {
            self.missed.store(true, Ordering::Relaxed);
        }
        if attend || sent.missed {
            self.host.request_callback();
        }
        if quiet {
            abi::PROCESS_SLEEP
        } else {
            abi::PROCESS_CONTINUE
        }
    }
}

/// Writes samples into a channel of an output, from one of its samples on, in 64 bits where the
/// host gives such a buffer and else in 32.
///
/// # Safety
///
/// The output has the channel, with room for the samples there.
unsafe fn write(output: &abi::AudioBuffer, channel: u32, from: usize, samples: &[f64], narrow: &mut [f32; FRAMES]) {
    let Ok(channel) = usize::try_from(channel) else {
        return;
    };
    if !output.data64.is_null() {
        // SAFETY: the caller's: the output has the channel.
        let place = unsafe { output.data64.add(channel) };
        // SAFETY: as above.
        let data = unsafe { place.read() };
        if !data.is_null() {
            // SAFETY: the caller's: the channel reaches so far.
            let to = unsafe { data.add(from) };
            // SAFETY: as above; the samples are Keptone's own, apart from the host's.
            unsafe { ptr::copy_nonoverlapping(samples.as_ptr(), to, samples.len()) };
        }
    } else if !output.data32.is_null() {
        for (narrow, &sample) in narrow.iter_mut().zip(samples) {
            *narrow = narrowed(sample);
        }
        // SAFETY: the caller's: the output has the channel.
        let place = unsafe { output.data32.add(channel) };
        // SAFETY: as above.
        let data = unsafe { place.read() };
        if !data.is_null() {
            // SAFETY: the caller's: the channel reaches so far.
            let to = unsafe { data.add(from) };
            // SAFETY: as above; the samples are Keptone's own, no more than `narrow` holds.
            unsafe { ptr::copy_nonoverlapping(narrow.as_ptr(), to, samples.len()) };
        }
    }
}

/// Main thread: asks the host for its extensions.
unsafe extern "C" fn init(plugin: *const abi::Plugin) -> bool {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of(plugin) }) else {
        return false;
    };
    instance.host.connect();
    true
}

/// Main thread: frees the instance.
unsafe extern "C" fn destroy(plugin: *const abi::Plugin) {
    // SAFETY: the host gives back what it was given.
    let Some(table) = (unsafe { plugin.as_ref() }) else {
        return;
    };
    let instance = table.plugin_data.cast::<Instance>();
    if !instance.is_null() {
        // SAFETY: the pointer of the box that `make` made, which the host gives up here, once.
        drop(unsafe { Box::from_raw(instance) });
    }
}

/// Main thread: prepares the engine at a rate.
unsafe extern "C" fn activate(plugin: *const abi::Plugin, rate: f64, _: u32, _: u32) -> bool {
    // SAFETY: the host gives back what it was given.
    unsafe { Instance::of(plugin) }.is_some_and(|instance| instance.activate(rate))
}

/// Main thread: takes the engine down.
unsafe extern "C" fn deactivate(plugin: *const abi::Plugin) {
    // SAFETY: the host gives back what it was given.
    if let Some(instance) = unsafe { Instance::of(plugin) } {
        instance.deactivate();
    }
}

/// Audio thread: there is nothing to do before the first block.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn start_processing(_: *const abi::Plugin) -> bool {
    true
}

/// Audio thread: nor after the last.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn stop_processing(_: *const abi::Plugin) {}

/// Audio thread: forgets what sounds.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn reset(plugin: *const abi::Plugin) {
    // SAFETY: the host gives back what it was given.
    if let Some(instance) = unsafe { Instance::of(plugin) } {
        // Where another thread is in the audio thread's half, there is nothing that could be done.
        let _ = instance.plugin.reset();
    }
}

/// Audio thread: renders a block.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "C" fn process(plugin: *const abi::Plugin, block: *const abi::Process) -> i32 {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of(plugin) };
    // SAFETY: the host's block, until this returns.
    let block = unsafe { block.as_ref() };
    let (Some(instance), Some(block)) = (instance, block) else {
        return abi::PROCESS_ERROR;
    };
    // SAFETY: the host's block, whose pointers are what the interface has them be.
    unsafe { instance.process(block) }
}

/// Any thread: the table of an extension.
unsafe extern "C" fn get_extension(_: *const abi::Plugin, id: *const c_char) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: an identifier, a string that ends.
    extensions::table(unsafe { CStr::from_ptr(id) })
}

/// Main thread: does what waits for it.
unsafe extern "C" fn on_main_thread(plugin: *const abi::Plugin) {
    // SAFETY: the host gives back what it was given.
    if let Some(instance) = unsafe { Instance::of(plugin) } {
        instance.attend();
        // SAFETY: as above.
        unsafe { gui::look(plugin) };
        gui::forward(instance);
    }
}

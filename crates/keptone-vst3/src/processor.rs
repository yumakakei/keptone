// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The instance as a processor: how it renders the blocks of a host's (docs/DESIGN.md §5, §7.2).

use core::ffi::c_void;
use core::sync::atomic::Ordering;

use keptone_rt::open;

use crate::abi::{self, IAudioProcessorVtbl, IProcessContextRequirementsVtbl, ProcessData, ProcessSetup, Tresult};
use crate::changes::{Block, Changes, When};
use crate::component::has_bus;
use crate::instance::{Instance, PROCESSOR, REQUIREMENTS, unknown};
use crate::output::{Channels, Said};
use crate::parameters::Target;

/// The samples that are rendered at once: a longer block is rendered in pieces of so many, by the same
/// laws as in one, so that an instance needs no room for the longest that a host may give.
const FRAMES: usize = 1024;

/// The processor's table.
pub(crate) static TABLE: IAudioProcessorVtbl = IAudioProcessorVtbl {
    unknown: unknown::<PROCESSOR>(),
    set_bus_arrangements: Some(set_bus_arrangements),
    get_bus_arrangement: Some(get_bus_arrangement),
    can_process_sample_size: Some(can_process_sample_size),
    get_latency_samples: Some(get_latency_samples),
    setup_processing: Some(setup_processing),
    set_processing: Some(set_processing),
    process: Some(process),
    get_tail_samples: Some(get_tail_samples),
};

/// The table of what it needs to know of a block.
pub(crate) static REQUIREMENTS_TABLE: IProcessContextRequirementsVtbl = IProcessContextRequirementsVtbl {
    unknown: unknown::<REQUIREMENTS>(),
    get_process_context_requirements: Some(get_process_context_requirements),
};

/// What the audio thread has for a block.
#[derive(Debug)]
pub(crate) struct Renders {
    /// What the host changes, and its events.
    pub(crate) changes: Changes,
    /// The channels of a piece in 64 bits, as they are rendered, and one of them in 32.
    wide: [[f64; FRAMES]; 2],
    narrow: [f32; FRAMES],
    /// How many times it has asked for the main thread.
    asked: u16,
}

impl Renders {
    /// None yet, or no memory for it.
    pub(crate) fn new() -> Option<Self> {
        Some(Self {
            changes: Changes::new()?,
            wide: [[0.0; FRAMES]; 2],
            narrow: [0.0; FRAMES],
            asked: 0,
        })
    }
}

impl Instance {
    /// Renders a block, in pieces.
    ///
    /// # Safety
    ///
    /// The block's pointers are those of a host's for `process`: each null or valid until it returns,
    /// the channels of its output as long as the block.
    unsafe fn process(&self, data: &ProcessData) -> Tresult {
        let Some(mut renders) = open(&self.renders) else {
            return abi::INTERNAL_ERROR;
        };
        let Renders {
            changes,
            wide,
            narrow,
            asked,
        } = &mut *renders;
        let samples = u32::try_from(data.num_samples).unwrap_or(0);
        // SAFETY: the block's lists, until it is rendered.
        let block = unsafe { Block::of(data, samples) };
        // SAFETY: as above.
        let mut said = unsafe { Said::to(data, samples) };
        let bus = if data.num_outputs > 0 {
            // SAFETY: the block's first output, or null.
            unsafe { data.outputs.as_mut() }
        } else {
            None
        };
        // SAFETY: the bus's channels, as long as the block.
        let channels = unsafe { Channels::of(bus.as_deref(), data.symbolic_sample_size) };
        // SAFETY: the block's context, or null.
        let context = unsafe { data.process_context.as_ref() };
        let time = context.filter(|context| context.state & abi::CONTINUOUS_TIME_VALID != 0);
        self.plugin
            .arrive(time.and_then(|context| u64::try_from(context.continous_time_samples).ok()));
        let (mut silent, mut attend) = ([true; 2], false);
        let (mut from, mut when) = (0_u32, When::at(0));
        loop {
            let until = from
                .saturating_add(u32::try_from(FRAMES).unwrap_or(u32::MAX))
                .min(samples);
            // The last piece takes everything that is left, as the block would.
            let end = if until < samples { When::at(until) } else { When::END };
            let read = changes.read(&block, when, end);
            // Where there was more than there is room for, up to there, which may be no sample yet.
            let until = if read == end { until } else { read.sample };
            let length = usize::try_from(until - from).unwrap_or(0);
            let [left, right] = &mut *wide;
            said.from = from;
            let halves = &mut [&mut left[..length], &mut right[..length]];
            let Some(status) = self.plugin.process(&changes.from(from), &mut said, halves) else {
                changes.end(samples);
                return abi::NOT_INITIALIZED;
            };
            for (channel, (rendered, silent)) in wide.iter().zip(&mut silent).enumerate() {
                let rendered = &rendered[..length];
                *silent &= rendered.iter().all(|&sample| sample == 0.0);
                // SAFETY: a piece of the block.
                unsafe { channels.write(channel, usize::try_from(from).unwrap_or(0), rendered, narrow) };
            }
            attend |= status.attend;
            (from, when) = (until, read);
            if read == When::END {
                break;
            }
        }
        changes.end(samples);
        if let Some(bus) = bus {
            bus.silence_flags = u64::from(silent[0]) | u64::from(silent[1]) << 1;
        }
        if said.missed {
            self.missed.store(true, Ordering::Release);
        }
        if attend || said.missed || self.patience.pass(samples) {
            self.waits.store(true, Ordering::Release);
        }
        // The host tells the controller of it on the main thread. It is asked with every block until
        // that has come, since a host may lose one.
        if self.waits.load(Ordering::Acquire) {
            *asked = asked.wrapping_add(1);
            said.change(Target::Attention.id(), samples, f64::from(*asked) / f64::from(u16::MAX));
        }
        abi::OK
    }

    /// The speakers of the output, as the settings have it.
    fn speakers(&self) -> Option<u64> {
        let shape = self.plugin.shape()?;
        Some(if shape.channels == 1 {
            abi::SPEAKER_MONO
        } else {
            abi::SPEAKER_STEREO
        })
    }
}

/// Main thread: whether the output can have the speakers that the host would like, which it can where
/// it has them; else the host asks which.
unsafe extern "system" fn set_bus_arrangements(
    face: *mut c_void,
    _: *mut u64,
    inputs: i32,
    speakers: *mut u64,
    outputs: i32,
) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<PROCESSOR>(face) };
    if (inputs, outputs) != (0, 1) {
        return abi::FALSE;
    }
    // SAFETY: null, or the speakers of the one output.
    let speakers = unsafe { speakers.as_ref() }.copied();
    if speakers.is_some() && speakers == instance.and_then(Instance::speakers) {
        abi::OK
    } else {
        abi::FALSE
    }
}

/// Main thread: the output's speakers.
unsafe extern "system" fn get_bus_arrangement(
    face: *mut c_void,
    direction: i32,
    place: i32,
    speakers: *mut u64,
) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<PROCESSOR>(face) };
    if speakers.is_null() || !has_bus(abi::AUDIO, direction, place) {
        return abi::INVALID_ARGUMENT;
    }
    let Some(own) = instance.and_then(Instance::speakers) else {
        return abi::INTERNAL_ERROR;
    };
    // SAFETY: the host's room for it.
    unsafe { speakers.write(own) };
    abi::OK
}

/// Any thread: samples of 64 bits, as they are rendered, or of 32.
unsafe extern "system" fn can_process_sample_size(_: *mut c_void, size: i32) -> Tresult {
    if matches!(size, abi::SAMPLE_32 | abi::SAMPLE_64) {
        abi::OK
    } else {
        abi::FALSE
    }
}

/// Main thread: the samples by which the output comes late, at the rate that the host has given.
unsafe extern "system" fn get_latency_samples(face: *mut c_void) -> u32 {
    // SAFETY: the host gives back what it was given.
    unsafe { Instance::of::<PROCESSOR>(face) }.map_or(0, Instance::latency)
}

/// Main thread, while the plugin is not active: the rate. Blocks may be of any length, and of either
/// size of samples.
unsafe extern "system" fn setup_processing(face: *mut c_void, setup: *mut ProcessSetup) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<PROCESSOR>(face) };
    // SAFETY: null, or the host's.
    let setup = unsafe { setup.as_ref() };
    let (Some(instance), Some(setup)) = (instance, setup) else {
        return abi::INVALID_ARGUMENT;
    };
    if !matches!(setup.symbolic_sample_size, abi::SAMPLE_32 | abi::SAMPLE_64) {
        return abi::FALSE;
    }
    instance.set_rate(setup.sample_rate)
}

/// Either thread: blocks come from now on, or no more, with which what sounds is forgotten.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "system" fn set_processing(face: *mut c_void, on: u8) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<PROCESSOR>(face) }) else {
        return abi::INVALID_ARGUMENT;
    };
    if on == 0 {
        // Where another thread is in the audio thread's half, there is nothing that could be done.
        let _ = instance.plugin.reset();
    }
    abi::OK
}

/// Audio thread: renders a block.
#[cfg_attr(keptone_rtsan, sanitize(realtime = "nonblocking"))]
unsafe extern "system" fn process(face: *mut c_void, data: *mut ProcessData) -> Tresult {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<PROCESSOR>(face) };
    // SAFETY: the host's block, until this returns.
    let data = unsafe { data.as_ref() };
    let (Some(instance), Some(data)) = (instance, data) else {
        return abi::INVALID_ARGUMENT;
    };
    // SAFETY: the host's block, whose pointers are what the interface has them be.
    unsafe { instance.process(data) }
}

/// Any thread: a note sounds on for as long as its patch says, or its pedal.
unsafe extern "system" fn get_tail_samples(_: *mut c_void) -> u32 {
    abi::INFINITE_TAIL
}

/// Any thread: the count of samples that goes on whatever the project does.
unsafe extern "system" fn get_process_context_requirements(_: *mut c_void) -> u32 {
    abi::NEEDS_CONTINUOUS_TIME
}

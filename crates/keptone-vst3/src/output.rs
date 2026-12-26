// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What Keptone gives a host with a block: its samples, the parameters that something else than the
//! host has changed, and the dumps that it sends.

use core::ffi::c_void;

use keptone_engine::engine::Played;
use keptone_host::io::{Output, narrowed};
use keptone_host::parameters::Parameter;

use crate::abi::{
    self, AudioBusBuffers, DataEvent, Event, EventData, IEventListVtbl, IParameterChangesVtbl, ProcessData,
};
use crate::host::table;

/// The most channels that the output has.
pub(crate) const CHANNELS: usize = 2;

/// Where what Keptone says goes, the engine's samples counted on from one of the block's.
#[derive(Debug)]
pub(crate) struct Said {
    changes: Option<(*mut c_void, IParameterChangesVtbl)>,
    events: Option<(*mut c_void, IEventListVtbl)>,
    /// The engine's sample, and the host's last.
    pub(crate) from: u32,
    last: u32,
    /// Whether the host had no room for a parameter's value, for which it is then to ask.
    pub(crate) missed: bool,
}

impl Said {
    /// What a block of so many samples has for it.
    ///
    /// # Safety
    ///
    /// The block's two lists that go out are each null, or the host's, which lie there for as long as
    /// this is used.
    pub(crate) unsafe fn to(data: &ProcessData, samples: u32) -> Self {
        let (changes, events) = (data.output_parameter_changes, data.output_events);
        Self {
            // SAFETY: the caller's.
            changes: unsafe { table(changes) }.map(|table| (changes.cast(), table)),
            // SAFETY: the caller's.
            events: unsafe { table(events) }.map(|table| (events.cast(), table)),
            from: 0,
            last: samples.saturating_sub(1),
            missed: false,
        }
    }

    /// The host's sample at one of the engine's, which runs one behind it.
    fn sample(&self, sample: u32) -> i32 {
        let sample = self.from.saturating_add(sample).saturating_sub(1).min(self.last);
        i32::try_from(sample).unwrap_or(i32::MAX)
    }

    /// Gives a parameter a normalized value at one of the engine's samples, and says whether the host
    /// had room for it.
    pub(crate) fn change(&self, id: u32, sample: u32, value: f64) -> bool {
        let sent = || {
            let (raw, table) = self.changes?;
            let mut place = 0;
            // SAFETY: the list lies there, as `Said::to` was promised, and here is room for a place.
            let queue = unsafe { table.add_parameter_data?(raw, &raw const id, &raw mut place) };
            // SAFETY: null, or a queue of the list's.
            let add = unsafe { crate::host::table(queue) }?.add_point?;
            // SAFETY: as above.
            let result = unsafe { add(queue.cast(), self.sample(sample), value, &raw mut place) };
            (result == abi::OK).then_some(())
        };
        sent().is_some()
    }
}

impl Output for Said {
    fn ended(&mut self, _: u32, _: &Played) {
        // VST3 has no word for it.
    }

    fn set(&mut self, sample: u32, parameter: Parameter, value: f64) {
        let sent = self.change(parameter.id().bits(), sample, parameter.normalized(value));
        self.missed |= !sent;
    }

    fn renewed(&mut self, _: u32, _: usize) {
        // The main thread has the host ask for the values.
    }

    fn sysex(&mut self, sample: u32, _: u8, bytes: &[u8]) {
        let (Some((raw, table)), Ok(size)) = (self.events, u32::try_from(bytes.len())) else {
            return;
        };
        let mut event = Event {
            bus_index: 0,
            sample_offset: self.sample(sample),
            ppq_position: 0.0,
            flags: 0,
            kind: abi::DATA,
            data: EventData {
                data: DataEvent {
                    size,
                    kind: abi::MIDI_SYSEX,
                    bytes: bytes.as_ptr(),
                },
            },
        };
        if let Some(add) = table.add_event {
            // SAFETY: the list lies there, as `Said::to` was promised, and copies the event, whose
            // bytes lie there until the next block (`Output::sysex`).
            unsafe { add(raw, &raw mut event) };
        }
    }
}

/// The channels of a host's output in a block.
#[derive(Debug)]
pub(crate) struct Channels {
    /// The samples of each, null where there is none.
    samples: [*mut c_void; CHANNELS],
    /// Whether they are of 64 bits, or of 32.
    wide: bool,
}

impl Channels {
    /// Those of a bus, or none.
    ///
    /// # Safety
    ///
    /// The bus has as many channels as it says, each null or with room for the block's samples of
    /// the size that is given, for as long as this is used.
    pub(crate) unsafe fn of(bus: Option<&AudioBusBuffers>, sample_size: i32) -> Self {
        let mut samples = [core::ptr::null_mut(); CHANNELS];
        if let Some(bus) = bus.filter(|bus| !bus.channel_buffers.is_null()) {
            let count = usize::try_from(bus.num_channels).unwrap_or(0);
            for (channel, samples) in samples.iter_mut().enumerate().take(count) {
                // SAFETY: the caller's: the bus has the channel.
                let place = unsafe { bus.channel_buffers.add(channel) };
                // SAFETY: as above.
                *samples = unsafe { place.read() };
            }
        }
        Self {
            samples,
            wide: sample_size == abi::SAMPLE_64,
        }
    }

    /// Writes samples into a channel from one of its samples on, in 32 bits by way of a room for as
    /// many.
    ///
    /// # Safety
    ///
    /// The channel's room, as [`Channels::of`] was promised, reaches so far.
    pub(crate) unsafe fn write(&self, channel: usize, from: usize, samples: &[f64], narrow: &mut [f32]) {
        let Some(&to) = self.samples.get(channel).filter(|to| !to.is_null()) else {
            return;
        };
        if self.wide {
            // SAFETY: the caller's.
            let to = unsafe { to.cast::<f64>().add(from) };
            // SAFETY: as above; the samples are Keptone's own, apart from the host's.
            unsafe { core::ptr::copy_nonoverlapping(samples.as_ptr(), to, samples.len()) };
        } else {
            for (narrow, &sample) in narrow.iter_mut().zip(samples) {
                *narrow = narrowed(sample);
            }
            let count = narrow.len().min(samples.len());
            // SAFETY: the caller's.
            let to = unsafe { to.cast::<f32>().add(from) };
            // SAFETY: as above; `narrow` holds as many.
            unsafe { core::ptr::copy_nonoverlapping(narrow.as_ptr(), to, count) };
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The instance as the thread that renders has it (docs/DESIGN.md §5, §7.2).

use core::ffi::c_void;
use core::sync::atomic::Ordering;
use std::sync::Arc;

use keptone_engine::engine::Played;
use keptone_host::io::{Output, narrowed};
use keptone_host::parameters::Parameter;
use keptone_math::room;
use keptone_rt::{Exit, Reader, open};

use crate::abi::{self, AudioBuffer, AudioBufferList, AudioTimeStamp, MidiOutputCallback, OsStatus, action, error};
use crate::calls::{About, Calls};
use crate::cells::{Cells, Held};
use crate::told;
use crate::unit::Unit;
use crate::words::{Acts, Word};

/// The frames that are rendered at once: a longer render is made in pieces of so many, by the same
/// laws as in one.
const FRAMES: usize = 1024;

/// The most channels that the output has.
const CHANNELS: usize = 2;

/// The most bytes that a packet of MIDI 1.0's has, and the words of 32 bits that a list with one such
/// takes: one for the count of packets, two for the time, and the bytes after two for their number.
const PACKET: usize = 65_535;
const LIST: usize = 3 + (2 + PACKET).div_ceil(4);

/// What the thread that renders has while the instance is initialized.
#[derive(Debug)]
pub(crate) struct Renders {
    cells: Arc<Cells>,
    words: Exit<Word>,
    acts: Acts,
    changes: Changes,
    /// The functions that it calls, and where the main thread leaves others.
    calls: Calls,
    others: Reader<Calls>,
    /// The most frames that a render has, and whether its samples are of 64 bits.
    most: u32,
    wide: bool,
    /// The channels of a piece in 64 bits, as they are rendered, and one of them in 32.
    piece: [[f64; FRAMES]; CHANNELS],
    narrow: [f32; FRAMES],
    /// The channels of a whole render, for a host that gives no room for them.
    own: [Vec<f64>; CHANNELS],
    /// A list of packets that goes out.
    list: Vec<u32>,
}

/// A parameter that the host changes in a render, or a message.
#[derive(Debug, Clone, Copy)]
struct Change {
    parameter: Parameter,
    /// What the render has taken from its cell, where the host has set it.
    taken: Option<Held>,
    /// Whether a message has moved it, of which the host is to be told.
    moved: bool,
}

/// The parameters that change in a render.
#[derive(Debug)]
struct Changes {
    /// Each once, in room for all of them.
    list: Vec<Change>,
    /// Whether any others may have changed.
    all: bool,
}

impl Changes {
    /// Adds one that is not there yet.
    fn add(&mut self, parameter: Parameter, taken: Option<Held>) {
        if self.list.len() < self.list.capacity() {
            self.list.push(Change {
                parameter,
                taken,
                moved: false,
            });
        }
    }

    /// That of a parameter.
    fn of(&mut self, parameter: Parameter) -> Option<&mut Change> {
        if !self.list.iter().any(|change| change.parameter == parameter) {
            self.add(parameter, None);
        }
        self.list.iter_mut().find(|change| change.parameter == parameter)
    }
}

impl Renders {
    /// None yet, for renders of so many frames at most, whose samples are of 64 bits or of 32; or no
    /// memory for it. The words come out of a queue of so many places.
    pub(crate) fn new(
        cells: Arc<Cells>,
        (words, places): (Exit<Word>, usize),
        (functions, others): (Calls, Reader<Calls>),
        (most, wide): (u32, bool),
    ) -> Option<Self> {
        let frames = usize::try_from(most).ok()?;
        Some(Self {
            acts: Acts::new(places, cells.count())?,
            changes: Changes {
                list: room::empty(cells.count())?,
                all: false,
            },
            cells,
            words,
            calls: functions,
            others,
            most,
            wide,
            piece: [[0.0; FRAMES]; CHANNELS],
            narrow: [0.0; FRAMES],
            own: [room::filled(frames, 0.0)?, room::filled(frames, 0.0)?],
            list: room::filled(LIST, 0)?,
        })
    }

    /// Reads what the host has said since the last render, for one of so many frames.
    fn read(&mut self, unit: &Unit, frames: u32) {
        self.acts.clear();
        self.changes.list.clear();
        // The marked values before the words: one that has given way to a value came as a word before that
        // took its place, so that it is found with it.
        for (parameter, held) in self.cells.marks() {
            self.changes.add(parameter, Some(held));
        }
        let lost = unit.lost.swap(false, Ordering::AcqRel);
        while self.acts.has_room()
            && let Some(word) = self.words.take()
        {
            match word {
                Word::Reset => self.forget(unit),
                Word::Value { at, parameter, value } => {
                    // With the later one that took its place, and not where a state has replaced both or the
                    // host has gone back.
                    let taken = self.changes.of(parameter).and_then(|change| change.taken?.frame());
                    if taken.is_some_and(|later| at < later) {
                        self.acts.set(at, parameter, f64::from(value));
                    }
                }
                Word::Line { parameter, line } => {
                    let _ = self.changes.of(parameter);
                    self.acts.draw(parameter, line, frames);
                }
                _ => self.acts.take(word),
            }
        }
        if lost {
            // The end of a note may be among what found no room.
            self.forget(unit);
        }
        for &Change { parameter, taken, .. } in &self.changes.list {
            if let Some(held) = taken {
                let at = held.frame().unwrap_or(0);
                self.acts.set(at, parameter, f64::from(held.value()));
            }
        }
        self.acts.sort();
    }

    /// Forgets what sounds. What the host said before it acts before it, so that the values are what
    /// they were to become.
    fn forget(&mut self, unit: &Unit) {
        if !self.acts.is_empty() {
            self.acts.sort();
            let _ = unit.plugin.flush(&self.acts.between(0, None));
            self.acts.clear();
            self.changes.all = true;
        }
        let _ = unit.plugin.reset();
    }

    /// Shows the host what its parameters have come to, and tells it of those that a message has moved.
    /// It says whether any may be another, of which the main thread is to tell it.
    fn settle(&mut self, unit: &Unit) -> bool {
        let Self { cells, changes, .. } = self;
        let all = core::mem::take(&mut changes.all);
        // Nobody else is in the half while this has the lock.
        let _ = unit.plugin.sounding(|values, state| {
            for change in &mut changes.list {
                change.moved &= cells.settle(change.parameter, change.taken, (values, state));
            }
            if all {
                cells.refresh((values, state));
            }
        });
        for change in changes.list.drain(..).filter(|change| change.moved) {
            told::value(unit.own(), change.parameter.id().bits());
        }
        all
    }
}

impl Unit {
    /// Renders.
    ///
    /// # Safety
    ///
    /// The pointers are those of a host's for a render: the first is null or to its flags, the second
    /// one to its time and the last one to a list of as many buffers as it says, each null or with room
    /// for as many bytes as it says.
    pub(crate) unsafe fn render(
        &self,
        flags: *mut u32,
        time: *const AudioTimeStamp,
        bus: u32,
        frames: u32,
        data: *mut AudioBufferList,
    ) -> OsStatus {
        if time.is_null() || data.is_null() {
            return error::PARAMETER;
        }
        // SAFETY: the caller's.
        let mut said = unsafe { flags.as_ref() }.copied().unwrap_or(0);
        // SAFETY: the caller's.
        let buffers = unsafe { Buffers::of(data) };
        let result = match open(&self.renders) {
            // The main thread is taking the engine down or up.
            None => buffers.silence(&mut said),
            Some(mut renders) => match renders.as_mut() {
                None => error::UNINITIALIZED,
                Some(_) if bus != 0 => error::INVALID_ELEMENT,
                Some(renders) if frames > renders.most => error::TOO_MANY_FRAMES,
                Some(renders) => {
                    let notify = |calls: &Calls, flags: u32| {
                        for &(call, about) in &calls.notified {
                            let mut flags = flags;
                            // SAFETY: the host's own function, with what it is to be given and the render's
                            // own arguments.
                            unsafe { call(about.0, &raw mut flags, time, bus, frames, data) };
                        }
                    };
                    renders
                        .others
                        .read(|others| core::mem::swap(others, &mut renders.calls));
                    notify(&renders.calls, said | action::PRE_RENDER);
                    let result = self.slice(renders, time, frames, buffers, &mut said);
                    let how = if result == abi::OK {
                        0
                    } else {
                        action::POST_RENDER_ERROR
                    };
                    notify(&renders.calls, said | action::POST_RENDER | how);
                    result
                }
            },
        };
        if result != abi::OK {
            self.fail(result);
        }
        // SAFETY: the caller's.
        if let Some(flags) = unsafe { flags.as_mut() } {
            *flags = said;
        }
        result
    }

    /// Renders so many frames into a host's buffers, in pieces, and says in the flags whether they are
    /// silent.
    fn slice(
        &self,
        renders: &mut Renders,
        time: *const AudioTimeStamp,
        frames: u32,
        mut buffers: Buffers,
        flags: &mut u32,
    ) -> OsStatus {
        if !buffers.fit(frames, renders.wide, &mut renders.own) {
            return error::PARAMETER;
        }
        renders.read(self, frames);
        let Renders {
            acts,
            changes,
            calls,
            piece,
            narrow,
            list,
            wide,
            ..
        } = renders;
        let mut said = Said {
            changes,
            dumps: calls.dumps,
            time,
            list,
            from: 0,
        };
        let (mut silent, mut attend, mut from) = (true, false, 0);
        loop {
            let until = frames.min(from + u32::try_from(FRAMES).unwrap_or(u32::MAX));
            // The last piece takes everything that is left.
            let window = acts.between(from, (until < frames).then_some(until));
            let length = usize::try_from(until - from).unwrap_or(0);
            let [left, right] = &mut *piece;
            said.from = from;
            let halves = &mut [&mut left[..length], &mut right[..length]];
            let Some(status) = self.plugin.process(&window, &mut said, halves) else {
                // Nobody else is in the half while this has the lock.
                return error::CANNOT_DO_IN_CURRENT_CONTEXT;
            };
            attend |= status.attend;
            for (channel, samples) in piece.iter().enumerate() {
                let samples = &samples[..length];
                silent &= samples.iter().all(|&sample| sample == 0.0);
                buffers.write(channel, from, samples, *wide, narrow);
            }
            from = until;
            if from >= frames {
                break;
            }
        }
        if renders.settle(self) {
            self.stale.store(true, Ordering::Release);
            attend = true;
        }
        if attend {
            self.waits.store(true, Ordering::Release);
        }
        if silent {
            *flags |= action::OUTPUT_IS_SILENCE;
        } else {
            *flags &= !action::OUTPUT_IS_SILENCE;
        }
        abi::OK
    }
}

/// The buffers of a render, each with the samples of a channel.
#[derive(Debug, Clone, Copy)]
struct Buffers {
    first: *mut AudioBuffer,
    count: usize,
}

impl Buffers {
    /// Those of a host's.
    ///
    /// # Safety
    ///
    /// The pointer is one to a list of as many buffers as it says, each null or with room for as many
    /// bytes as it says, which lie there for as long as this is used.
    unsafe fn of(data: *mut AudioBufferList) -> Self {
        // SAFETY: the caller's.
        let count = unsafe { (*data).number_buffers };
        // SAFETY: as above.
        let first = unsafe { &raw mut (*data).buffers };
        Self {
            first: first.cast(),
            count: usize::try_from(count).unwrap_or(0),
        }
    }

    /// Them all.
    fn all(&mut self) -> &mut [AudioBuffer] {
        // SAFETY: there are as many, as `Buffers::of` was promised.
        unsafe { core::slice::from_raw_parts_mut(self.first, self.count) }
    }

    /// Has each be as long as so many frames, with the instance's own room where the host gives none;
    /// and whether they are so, and one or two. They need not be as many as there are channels: where a
    /// state has changed that, renders may come before the host has heard of it.
    fn fit(&mut self, frames: u32, wide: bool, own: &mut [Vec<f64>; CHANNELS]) -> bool {
        let Some(bytes) = frames.checked_mul(if wide { 8 } else { 4 }) else {
            return false;
        };
        let fits = |(buffer, own): (&mut AudioBuffer, &mut Vec<f64>)| {
            if buffer.data.is_null() {
                buffer.data = own.as_mut_ptr().cast();
            } else if buffer.data_byte_size < bytes {
                return false;
            }
            buffer.data_byte_size = bytes;
            buffer.number_channels == 1
        };
        (1..=CHANNELS).contains(&self.count) && self.all().iter_mut().zip(own).all(fits)
    }

    /// Writes samples into the buffer of a channel from a frame on, where there is one, in 32 bits by
    /// way of a room for as many. A buffer after the last channel's has silence.
    fn write(&mut self, channel: usize, from: u32, samples: &[f64], wide: bool, narrow: &mut [f32]) {
        let Some(&mut AudioBuffer { data, .. }) = self.all().get_mut(channel) else {
            return;
        };
        let from = usize::try_from(from).unwrap_or(0);
        if wide {
            // SAFETY: the buffer reaches so far, as `fit` has found.
            let to = unsafe { data.cast::<f64>().add(from) };
            // SAFETY: as above; the samples are Keptone's own, apart from the host's.
            unsafe { core::ptr::copy_nonoverlapping(samples.as_ptr(), to, samples.len()) };
        } else {
            for (narrow, &sample) in narrow.iter_mut().zip(samples) {
                *narrow = narrowed(sample);
            }
            // SAFETY: as above.
            let to = unsafe { data.cast::<f32>().add(from) };
            let count = narrow.len().min(samples.len());
            // SAFETY: as above; `narrow` holds as many.
            unsafe { core::ptr::copy_nonoverlapping(narrow.as_ptr(), to, count) };
        }
    }

    /// Fills them with silence where the host gives room for it, which has another try otherwise.
    fn silence(mut self, flags: &mut u32) -> OsStatus {
        for buffer in self.all() {
            if buffer.data.is_null() {
                return error::CANNOT_DO_IN_CURRENT_CONTEXT;
            }
            let bytes = usize::try_from(buffer.data_byte_size).unwrap_or(0);
            // SAFETY: the buffer has room for as many bytes as it says.
            unsafe { core::ptr::write_bytes(buffer.data.cast::<u8>(), 0, bytes) };
        }
        *flags |= action::OUTPUT_IS_SILENCE;
        abi::OK
    }
}

/// Where what Keptone says in a render goes, its samples counted on from one of the render's.
#[derive(Debug)]
struct Said<'a> {
    changes: &'a mut Changes,
    dumps: Option<(MidiOutputCallback, About)>,
    time: *const AudioTimeStamp,
    list: &'a mut [u32],
    from: u32,
}

impl Output for Said<'_> {
    fn ended(&mut self, _: u32, _: &Played) {
        // An Audio Unit has no word for it.
    }

    fn set(&mut self, _: u32, parameter: Parameter, _: f64) {
        // Once the render is over the host is told of it, and shown what it has come to then.
        if let Some(change) = self.changes.of(parameter) {
            change.moved = true;
        }
    }

    fn renewed(&mut self, _: u32, _: usize) {
        self.changes.all = true;
    }

    fn sysex(&mut self, sample: u32, _: u8, bytes: &[u8]) {
        let Some((call, about)) = self.dumps else {
            return;
        };
        for part in bytes.chunks(PACKET) {
            write_list(self.list, u64::from(self.from.saturating_add(sample)), part);
            let list: *const c_void = self.list.as_ptr().cast();
            // SAFETY: the host's own function, with what it is to be given, the render's time and a list
            // of one packet, which lies there until it returns.
            unsafe { call(about.0, self.time, 0, list.cast()) };
        }
    }
}

/// Writes a list of one packet of MIDI 1.0's, as `CoreMIDI` has it: a word for how many packets there
/// are, two for the packet's time, and then its bytes after two for how many they are.
fn write_list(list: &mut [u32], time: u64, bytes: &[u8]) {
    let time = time.to_ne_bytes();
    let length = u16::try_from(bytes.len()).unwrap_or(u16::MAX).to_ne_bytes();
    let all = time.iter().chain(&length).chain(bytes).copied();
    let mut all = all.fuse();
    let [count, words @ ..] = list else {
        return;
    };
    *count = 1;
    for word in words {
        let Some(first) = all.next() else {
            return;
        };
        let rest = [(); 3].map(|()| all.next().unwrap_or(0));
        *word = u32::from_ne_bytes([first, rest[0], rest[1], rest[2]]);
    }
}

#[cfg(test)]
mod tests {
    use core::ptr;
    use std::sync::Mutex;

    use keptone_model::id::PartParameter;
    use keptone_model::state::{self, State};

    use super::*;
    use crate::abi::{MidiPacket, MidiPacketList, scope};

    /// What a host's function has been given: each packet's time and its bytes.
    type Given = Mutex<Vec<(u64, Vec<u8>)>>;

    unsafe extern "C" fn takes(
        about: *mut c_void,
        _: *const AudioTimeStamp,
        output: u32,
        list: *const MidiPacketList,
    ) -> OsStatus {
        // SAFETY: what the test gives with the function.
        let given = unsafe { &*about.cast::<Given>() };
        // SAFETY: a list of one packet.
        assert_eq!((output, unsafe { (*list).num_packets }), (0, 1));
        // SAFETY: as above.
        let packet = unsafe { &raw const (*list).packet }.cast::<MidiPacket>();
        // SAFETY: as above.
        let time = unsafe { (*packet).time_stamp };
        // SAFETY: as above.
        let length = unsafe { (*packet).length };
        // SAFETY: as above.
        let first = unsafe { &raw const (*packet).data }.cast::<u8>();
        // SAFETY: as many bytes as the packet says.
        let bytes = unsafe { core::slice::from_raw_parts(first, usize::from(length)) };
        given.lock().expect("one thread").push((time, bytes.to_vec()));
        abi::OK
    }

    /// A list of two buffers, as the system lays it.
    #[repr(C)]
    struct Two {
        count: u32,
        buffers: [AudioBuffer; 2],
    }

    /// Renders so many frames into room of the instance's own.
    fn render(unit: &Unit, frames: u32) {
        let buffer = AudioBuffer {
            number_channels: 1,
            data_byte_size: 0,
            data: ptr::null_mut(),
        };
        let mut data = Two {
            count: 2,
            buffers: [buffer; 2],
        };
        let time = AudioTimeStamp::default();
        // SAFETY: a time, and a list of as many buffers as it says, which may be null.
        let result = unsafe { unit.render(ptr::null_mut(), &raw const time, 0, frames, (&raw mut data).cast()) };
        assert_eq!(result, abi::OK);
    }

    #[test]
    fn a_value_over_one_of_a_state_that_is_on_its_way_acts_on_that() {
        let level = PartParameter::of_name("voice.op1.output_level").expect("a parameter");
        let (parameter, id) = (Parameter::Part(0, level), Parameter::Part(0, level).id().bits());
        let mut state = State::new();
        assert!(state.parts_mut()[0].set_value(level, 40.0));
        let text = state::write(&state);
        let unit = Unit::new().expect("memory");
        assert_eq!(unit.initialize(), abi::OK);
        let sounds = || {
            unit.plugin
                .sounding(|values, _| values.value(parameter))
                .expect("an engine")
        };
        let shown = || unit.value(id, scope::GLOBAL, 0);
        let cells = unit.cells().expect("cells");
        let given = unit.plugin.load_before(text.as_bytes(), |values, number| {
            // The cells have the state's values, and the audio thread cannot find it yet.
            cells.renew((values, number));
            unit.set(id, scope::GLOBAL, 0, 25.0, 3).expect("a value");
            render(&unit, 16);
            assert_eq!((shown(), sounds()), (Ok(25.0), Some(25.0)));
        });
        assert_eq!(given, Ok(()));
        render(&unit, 16);
        assert_eq!((shown(), sounds()), (Ok(25.0), Some(25.0)));
    }

    #[test]
    fn a_dump_goes_out_whole_at_its_frame_of_the_render() {
        let given = Given::default();
        let mut changes = Changes {
            list: Vec::new(),
            all: false,
        };
        let mut said = Said {
            changes: &mut changes,
            dumps: Some((takes, About(ptr::from_ref(&given).cast_mut().cast()))),
            time: ptr::null(),
            list: &mut vec![u32::MAX; LIST],
            from: 2048,
        };
        // As long as a packet may be, and longer, from which each of its packets has as much as it can.
        let bytes: Vec<u8> = (0..=250).cycle().take(PACKET + 5).collect();
        for length in [1, 2, 3, 4, 5, PACKET, PACKET + 5] {
            said.sysex(9, 0, &bytes[..length]);
            let given = core::mem::take(&mut *given.lock().expect("one thread"));
            assert_eq!(given.len(), length.div_ceil(PACKET), "{length}");
            assert!(given.iter().all(|&(time, _)| time == 2057), "{length}");
            let all: Vec<u8> = given.into_iter().flat_map(|(_, bytes)| bytes).collect();
            assert!(all == bytes[..length], "{length}");
        }
    }
}

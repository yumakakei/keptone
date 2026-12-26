// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host gives with a block, in the order in which it acts: the lines of its parameters'
//! curves and its events, for an engine that runs one sample behind it (docs/DESIGN.md §7.2).
//!
//! A host gives a queue of points for each parameter that changes, and the parameter goes from each
//! point to the next in a straight line \[VST3-CHANGES\], to the first of them from the last sample of
//! the block before. The engine's sample k is the host's sample k − 1, so that the first line begins
//! at the engine's first sample, and what lies at the host's last sample acts at the end of the
//! engine's block. Each line becomes a message at its beginning, with the samples over which the
//! value is reached.
//!
//! A line of one sample that is many times as steep as the curve before it and after it is no way but
//! a jump, such as those by which a host gives what its user does with a knob: a new value at its
//! point, which goes to the notes that sound as any other does. So is the value of what takes whole
//! ones alone. A curve that a host gives sample by sample has lines as short, but they are as steep
//! as each other.
//!
//! The format has a host say where a curve that rests begins to move, by a point of the value until
//! then, unless it begins where the block does. Some hosts give a controller of MIDI's no curve, but
//! one point for each of its messages, at the message's sample, and none before it \[JUCE-VST3,
//! ARDOUR-VST3, VST3-AUDIOHOST\]: as a line it would begin at the block's start, before the message has
//! come. For these an exception is made, just where the point is missing that the format asks for: where
//! a controller that rests has its first point in the midst of a block, at another value, the points
//! that it has there are taken for messages, each a new value at its own sample. A curve of a host's
//! that keeps to the format is taken for that only where it begins to move exactly where a block does
//! and turns within it.

use core::ffi::c_void;

use keptone_host::io::{Input, Message};
use keptone_math::room::empty;

use crate::abi::{self, Event, IEventListVtbl, IParamValueQueue, IParamValueQueueVtbl, IParameterChangesVtbl};
use crate::events;
use crate::host::table;
use crate::parameters::Target;

/// The most changes and events that are held at once: of a block with more the first are rendered,
/// and then the rest.
const MOST: usize = 4096;

/// When something acts in a block: first by the engine's sample, and at one sample the changes before
/// the events; of the changes the first of each parameter's before the second of any, and those of
/// one turn before those of the next ([`Target::turn`]); and what is left by the host's own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct When {
    pub(crate) sample: u32,
    round: u32,
    turn: u8,
    place: i32,
}

impl When {
    /// Before everything that acts at a sample.
    pub(crate) const fn at(sample: u32) -> Self {
        Self {
            sample,
            round: 0,
            turn: 0,
            place: 0,
        }
    }

    /// After everything.
    pub(crate) const END: Self = Self {
        sample: u32::MAX,
        round: u32::MAX,
        turn: u8::MAX,
        place: i32::MAX,
    };
}

/// What acts.
#[derive(Debug, Clone, Copy)]
enum What {
    /// A parameter goes to a normalized value, over so many samples where that is a line.
    Change {
        target: Target,
        value: f64,
        over: Option<f64>,
    },
    /// An event of the host's.
    Event(Event),
}

/// How many times as steep as the curve before it and after it a line of one sample is at the least
/// that is a jump.
const STEEP: f64 = 16.0;

/// How far a line of one sample goes at the least, of the parameter's whole way, that is taken for a
/// jump where nothing says what comes after it, at a block's last sample: a slope that takes a
/// thousand samples for that way, some 20 ms, may as well begin there.
const FAR: f64 = 1.0 / 1024.0;

/// What the points of a parameter are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Points {
    /// Values of their own, of what takes steps.
    Steps,
    /// The ends of a curve's straight lines.
    Curve,
    /// The same, or messages of a controller of MIDI's.
    Controller,
}

/// Where the curve of a parameter is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Course {
    /// Its last value.
    value: f64,
    /// How much its last line moved it a sample, up or down, and where that line ended, in the
    /// engine's samples since the plugin was prepared, from where on it rests.
    slope: f64,
    end: u64,
}

impl Course {
    /// Goes through the points of a block, which begins after so many samples and has so many, and
    /// gives for each the sample at which it acts, its value and the samples of its line where it is
    /// one; and where the curve is after them.
    fn through(
        mut self,
        kind: Points,
        (before, samples): (u64, u32),
        points: impl Iterator<Item = (i32, f64)>,
        mut act: impl FnMut(u32, f64, Option<f64>),
    ) -> Self {
        // The line to a point begins where the one before ended, which is a jump by what comes after
        // it, where it is one by what came before: until then its samples, one or none.
        let (mut start, mut jumps) = (0, None);
        let line = |samples: u32| Some(f64::from(samples));
        // Whether a controller rests that has had no point yet in the block.
        let mut rests = kind == Points::Controller && (self.end < before || self.slope == 0.0);
        let mut steps = kind == Points::Steps;
        for (sample, value) in points.filter(|(_, value)| value.is_finite()) {
            let end = u32::try_from(sample.saturating_add(1)).unwrap_or(0);
            let end = end.min(samples).max(start);
            let over = end - start;
            let slope = (value - self.value).abs() / f64::from(over.max(1));
            // How steep the curve is before it.
            let steep = if self.end == before + u64::from(start) {
                self.slope
            } else {
                0.0
            };
            match jumps.take() {
                Some(_) if steep > STEEP * slope => act(start, self.value, None),
                Some(over) => act(start - over, self.value, line(over)),
                None => {}
            }
            steps |= core::mem::take(&mut rests) && slope > 0.0 && (2..samples).contains(&end);
            if steps {
                act(end, value, None);
            } else if over > 1 || slope <= STEEP * steep {
                act(start, value, line(over));
            } else {
                jumps = Some(over);
            }
            // What has come to a new value by itself rests there.
            self.slope = if steps { 0.0 } else { slope };
            (self.value, self.end, start) = (value, before + u64::from(end), end);
        }
        match jumps {
            Some(over) if over > 0 && start == samples && self.slope < FAR => {
                act(start - over, self.value, line(over));
            }
            Some(_) => act(start, self.value, None),
            None => {}
        }
        self
    }
}

/// A parameter that the host may change.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
    id: u32,
    target: Target,
    /// Its curve at the block's start, and at its end as far as that has been read.
    course: Course,
    next: Course,
}

impl Row {
    /// One at a normalized value.
    pub(crate) fn new(target: Target, value: f64) -> Self {
        let course = Course {
            value,
            slope: 0.0,
            end: 0,
        };
        Self {
            id: target.id(),
            target,
            course,
            next: course,
        }
    }
}

/// The changes and the events of a host's block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block {
    changes: Option<(*mut c_void, IParameterChangesVtbl)>,
    events: Option<(*mut c_void, IEventListVtbl)>,
    samples: u32,
}

impl Block {
    /// Those of a block of so many samples.
    ///
    /// # Safety
    ///
    /// The block's two lists that go in are each null, or the host's, which with what they give lie
    /// there for as long as this and what is read by it are used.
    pub(crate) unsafe fn of(data: &abi::ProcessData, samples: u32) -> Self {
        let (changes, events) = (data.input_parameter_changes, data.input_events);
        Self {
            // SAFETY: the caller's.
            changes: unsafe { table(changes) }.map(|table| (changes.cast(), table)),
            // SAFETY: the caller's.
            events: unsafe { table(events) }.map(|table| (events.cast(), table)),
            samples,
        }
    }

    /// The parameters that change, each with its queue and that one's place.
    fn queues(&self) -> impl Iterator<Item = (i32, Queue)> {
        let lists = self.changes;
        // SAFETY: the list lies there, as `Block::of` was promised.
        let count = lists.and_then(|(raw, table)| Some(unsafe { table.get_parameter_count?(raw) }));
        (0..count.unwrap_or(0)).filter_map(move |place| {
            let (raw, table) = lists?;
            // SAFETY: as above, and it has a queue at the place.
            let queue = unsafe { table.get_parameter_data?(raw, place) };
            // SAFETY: null, or a queue that lies there as long as the list does.
            let queue = unsafe { Queue::of(queue) }?;
            Some((place, queue))
        })
    }

    /// The events, each with its place.
    fn events(&self) -> impl Iterator<Item = (i32, Event)> {
        let list = self.events;
        // SAFETY: the list lies there, as `Block::of` was promised.
        let count = list.and_then(|(raw, table)| Some(unsafe { table.get_event_count?(raw) }));
        (0..count.unwrap_or(0)).filter_map(move |place| {
            let (raw, table) = list?;
            let mut event = core::mem::MaybeUninit::<Event>::zeroed();
            // SAFETY: as above, with room for an event.
            let result = unsafe { table.get_event?(raw, place, event.as_mut_ptr()) };
            // SAFETY: the host has written the event, or it is all 0, which is one too.
            (result == abi::OK).then(|| (place, unsafe { event.assume_init() }))
        })
    }
}

/// The points of a parameter in a block.
#[derive(Debug, Clone, Copy)]
struct Queue {
    raw: *mut c_void,
    table: IParamValueQueueVtbl,
}

impl Queue {
    /// Those of a queue, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to a queue of a host's that lies there for as long as this is used.
    unsafe fn of(raw: *mut IParamValueQueue) -> Option<Self> {
        // SAFETY: the caller's.
        let table = unsafe { table(raw) }?;
        Some(Self { raw: raw.cast(), table })
    }

    /// The parameter's identifier.
    fn id(&self) -> Option<u32> {
        // SAFETY: the queue lies there, as `Queue::of` was promised.
        Some(unsafe { self.table.get_parameter_id?(self.raw) })
    }

    /// Each point's sample and its value.
    fn points(self) -> impl Iterator<Item = (i32, f64)> {
        // SAFETY: as above.
        let count = self.table.get_point_count.map(|count| unsafe { count(self.raw) });
        (0..count.unwrap_or(0)).filter_map(move |place| {
            let (mut sample, mut value) = (0, 0.0);
            // SAFETY: as above, and it has a point at the place; here is room for both.
            let result = unsafe { self.table.get_point?(self.raw, place, &raw mut sample, &raw mut value) };
            (result == abi::OK).then_some((sample, value))
        })
    }
}

/// What acts in a part of a block, in its order, for a processor that asks for it one after another
/// ([`Changes::from`]); and what is kept from one block to the next.
#[derive(Debug)]
pub(crate) struct Changes {
    /// The parameters, by their identifiers.
    rows: Vec<Row>,
    acts: Vec<(When, What)>,
    /// The samples of the blocks before, since the plugin was prepared.
    before: u64,
}

// SAFETY: the pointers of the host's that lie in it are those of the events of the block that is being
// rendered, which the thread that renders it follows; at the block's end they are gone.
unsafe impl Send for Changes {}

impl Changes {
    /// None, and room for as many as are held at once; or no memory for it.
    pub(crate) fn new() -> Option<Self> {
        Some(Self {
            rows: Vec::new(),
            acts: empty(MOST)?,
            before: 0,
        })
    }

    /// Takes the parameters that the host may change, before the first block.
    pub(crate) fn prepare(&mut self, mut rows: Vec<Row>) {
        rows.sort_unstable_by_key(|row| row.id);
        (self.rows, self.before) = (rows, 0);
    }

    /// Reads what acts from one moment of a block on and before another, in its order, and gives the
    /// moment before which it has all of it: that other one, or an earlier one where there is more
    /// than there is room for.
    pub(crate) fn read(&mut self, block: &Block, from: When, until: When) -> When {
        let Self { rows, acts, before } = self;
        acts.clear();
        let mut bound = until;
        let mut take = |when: When, what: What| {
            if when < from || when >= bound {
                return;
            }
            if acts.len() == acts.capacity() {
                // The later half waits.
                let middle = acts.len() / 2;
                acts.select_nth_unstable_by_key(middle, |&(when, _)| when);
                bound = acts[middle].0;
                acts.truncate(middle);
                if when >= bound {
                    return;
                }
            }
            acts.push((when, what));
        };
        for (place, queue) in block.queues() {
            let row = queue
                .id()
                .and_then(|id| rows.binary_search_by_key(&id, |row| row.id).ok());
            let Some(row) = row.map(|at| &mut rows[at]) else {
                continue;
            };
            let (target, turn) = (row.target, row.target.turn());
            let mut last = When::at(u32::MAX);
            let lies = (*before, block.samples);
            row.next = row
                .course
                .through(target.points(), lies, queue.points(), |sample, value, over| {
                    let round = if sample == last.sample { last.round + 1 } else { 0 };
                    last = When {
                        sample,
                        round,
                        turn,
                        place,
                    };
                    take(last, What::Change { target, value, over });
                });
        }
        for (place, event) in block.events() {
            let sample = u32::try_from(event.sample_offset.saturating_add(1)).unwrap_or(0);
            let when = When {
                sample: sample.min(block.samples),
                round: u32::MAX,
                turn: 0,
                place,
            };
            take(when, What::Event(event));
        }
        acts.sort_unstable_by_key(|&(when, _)| when);
        bound
    }

    /// What was read last, each at its sample from one of the engine's on.
    pub(crate) const fn from(&self, sample: u32) -> Window<'_> {
        Window {
            acts: self.acts.as_slice(),
            from: sample,
        }
    }

    /// Ends a block of so many samples, to whose end it has been read: nothing of the host's is held
    /// any longer.
    pub(crate) fn end(&mut self, samples: u32) {
        self.acts.clear();
        self.before += u64::from(samples);
        for row in &mut self.rows {
            row.course = row.next;
        }
    }
}

/// See [`Changes::from`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window<'a> {
    acts: &'a [(When, What)],
    from: u32,
}

impl Input for Window<'_> {
    fn count(&self) -> usize {
        self.acts.len()
    }

    fn message(&self, place: usize) -> (u32, Option<Message<'_>>) {
        let Some((when, what)) = self.acts.get(place) else {
            return (u32::MAX, None);
        };
        let message = match *what {
            What::Change { target, value, over } => target.message(value, over),
            // SAFETY: an event of the host's block, which is being rendered, as `Block::of` was
            // promised.
            What::Event(ref event) => unsafe { events::message(event) },
        };
        (when.sample - self.from, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a parameter's points do in a block of 512 samples that begins with it at 0.2, at rest or on its
    /// way there.
    fn acts(kind: Points, moves: bool, points: &[(i32, f64)]) -> Vec<(u32, f64, Option<f64>)> {
        let course = Course {
            value: 0.2,
            slope: if moves { 1e-4 } else { 0.0 },
            end: 1000,
        };
        let mut acts = Vec::new();
        course.through(kind, (1000, 512), points.iter().copied(), |sample, value, over| {
            acts.push((sample, value, over));
        });
        acts
    }

    #[test]
    fn a_curve_goes_in_the_lines_that_the_format_has() {
        for kind in [Points::Curve, Points::Controller] {
            let from_rest = |points: &[(i32, f64)]| acts(kind, false, points);
            // A jump, by the value before it and the one after; and one where the block begins.
            assert_eq!(
                from_rest(&[(99, 0.2), (100, 0.7)]),
                [(0, 0.2, Some(100.0)), (101, 0.7, None)]
            );
            assert_eq!(from_rest(&[(0, 0.7)]), [(1, 0.7, None)]);
            // A slope that begins within the block and goes on after it, and one that began with it.
            assert_eq!(
                from_rest(&[(99, 0.2), (511, 0.7)]),
                [(0, 0.2, Some(100.0)), (100, 0.7, Some(412.0))]
            );
            assert_eq!(from_rest(&[(511, 0.7)]), [(0, 0.7, Some(512.0))]);
            // One that turns, and one that the block finds on its way.
            assert_eq!(
                from_rest(&[(99, 0.2), (300, 0.7), (400, 0.1)]),
                [(0, 0.2, Some(100.0)), (100, 0.7, Some(201.0)), (301, 0.1, Some(100.0))]
            );
            assert_eq!(acts(kind, true, &[(300, 0.7)]), [(0, 0.7, Some(301.0))]);
        }
        // An automated parameter's first point is the end of a line wherever it lies.
        assert_eq!(acts(Points::Curve, false, &[(300, 0.7)]), [(0, 0.7, Some(301.0))]);
        // Points of no value are none, and one that lies before the one before it comes at that one's sample.
        let points = [
            (100, f64::NAN),
            (200, 0.4),
            (250, f64::INFINITY),
            (100, 0.6),
            (300, 0.7),
        ];
        assert_eq!(
            acts(Points::Curve, false, &points),
            [(0, 0.4, Some(201.0)), (201, 0.6, None), (201, 0.7, Some(100.0))]
        );
    }

    #[test]
    fn a_steep_curve_goes_on_from_block_to_block() {
        // Given sample by sample in blocks of one: its first step is a jump for all that a block says, and each
        // after that is as steep as the one before.
        let mut course = Course {
            value: 0.2,
            slope: 0.0,
            end: 0,
        };
        let mut acts = Vec::new();
        for block in 0..5_u32 {
            let points = [(0, f64::from(block + 1).mul_add(0.01, 0.2))].into_iter();
            course = course.through(Points::Curve, (u64::from(block), 1), points, |sample, _, over| {
                acts.push((sample, over));
            });
        }
        let line = (0, Some(1.0));
        assert_eq!(acts, [(1, None), line, line, line, line]);
        // One that has rested since is steep no longer: what is ten times as steep as it was is a jump.
        for (end, expected) in [(512, line), (511, (1, None))] {
            let course = Course {
                value: 0.2,
                slope: 0.01,
                end,
            };
            let mut acts = Vec::new();
            course.through(Points::Curve, (512, 64), [(0, 0.3)].into_iter(), |sample, _, over| {
                acts.push((sample, over));
            });
            assert_eq!(acts, [expected], "{end}");
        }
    }

    #[test]
    fn a_controller_s_point_without_one_before_it_is_a_message() {
        let points = [(100, 0.7), (300, 0.1), (511, 0.4)];
        let messages = [(101, 0.7, None), (301, 0.1, None), (512, 0.4, None)];
        assert_eq!(acts(Points::Controller, false, &points), messages);
        assert_eq!(acts(Points::Steps, false, &points), messages);
        // After it the controller rests, for the block after this as well.
        let course = Course {
            value: 0.2,
            slope: 0.0,
            end: 0,
        };
        let course = course.through(Points::Controller, (0, 512), points.into_iter(), |_, _, _| {});
        let mut acts = Vec::new();
        let next = [(7, 0.9)].into_iter();
        course.through(Points::Controller, (512, 512), next, |sample, value, over| {
            acts.push((sample, value, over));
        });
        assert_eq!(acts, [(8, 0.9, None)]);
    }
}

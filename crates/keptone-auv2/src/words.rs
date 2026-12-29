// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host says between two renders, on whatever thread, and how the next one reads it
//! (docs/DESIGN.md §7.2).
//!
//! An Audio Unit is given no list with a render: messages of MIDI's, notes and lines of parameters come
//! by calls of their own before it, each with the frame of the render at which it acts. They wait in
//! a queue of many producers, beside the last value that the host has set for each parameter, which lies
//! in its cell. The render puts it all in the order in which it acts: by the frames, and at one frame
//! first the values, then the lines, and then the rest as the host said it.
//!
//! A line belongs to one render: a host that has one go on through several gives it with each of them,
//! whole, with a start that lies before the render once it has begun \[AUDIO-UNIT\]. Each render takes
//! the piece that lies in it, from the value at its first frame there to the one at its last, so that the
//! pieces make one line however the renders cut it, and it ends where the host gives no more of it.

use core::ops::Range;

use keptone_engine::engine::{Key, Notes};
use keptone_host::io::{Input, Message};
use keptone_host::parameters::Parameter;
use keptone_math::room;

use crate::abi::ParameterRamp;

/// How many bytes of a system-exclusive message one word has.
const BYTES: usize = 60;

/// How many words of other kinds there is room for between two renders.
const MOST: usize = 4096;

/// What a host says, at a frame of the next render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Word {
    /// A value of a parameter's that has given way in its cell to one at a later frame.
    Value { at: u32, parameter: Parameter, value: f32 },
    /// A line of a parameter's.
    Line { parameter: Parameter, line: ParameterRamp },
    /// A message of MIDI 1.0's.
    Midi { at: u32, bytes: [u8; 3] },
    /// A packet of the Universal MIDI Packet format.
    Packet { at: u32, packet: [u32; 4] },
    /// So many of a system-exclusive message's bytes, whether they are the last of them.
    Bytes { length: u8, last: bool, bytes: [u8; BYTES] },
    /// A note that starts, by its pitch as a key with a fraction, its velocity and the identifier that
    /// it was given.
    Start {
        at: u32,
        channel: u8,
        pitch: f32,
        velocity: f32,
        id: u32,
    },
    /// The end of one.
    Stop { at: u32, channel: u8, id: u32 },
    /// What sounds is to be forgotten.
    Reset,
}

/// How many words there is to be room for, system-exclusive messages of so many bytes among them.
pub(crate) fn room_for(bytes: usize) -> usize {
    bytes.div_ceil(BYTES).saturating_add(MOST)
}

/// How many words a system-exclusive message of so many bytes takes.
pub(crate) const fn pieces(bytes: usize) -> usize {
    bytes.div_ceil(BYTES)
}

/// The one at a place among a system-exclusive message's.
pub(crate) fn piece(message: &[u8], place: usize) -> Word {
    let rest = message.get(place * BYTES..).unwrap_or(&[]);
    let length = rest.len().min(BYTES);
    let mut bytes = [0; BYTES];
    bytes[..length].copy_from_slice(&rest[..length]);
    Word::Bytes {
        length: u8::try_from(length).unwrap_or(0),
        last: rest.len() <= BYTES,
        bytes,
    }
}

/// How many words of 32 bits a packet has, by the first four bits of its first.
const WORDS: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];

/// The packets that lie in words, one after another.
pub(crate) fn packets(mut words: &[u32]) -> impl Iterator<Item = [u32; 4]> {
    core::iter::from_fn(move || {
        let (head, _) = words.split_first()?;
        let count = WORDS[usize::try_from(head >> 28).unwrap_or(0)];
        // One that is cut short is none.
        let (whole, rest) = words.split_at_checked(count)?;
        words = rest;
        let mut packet = [0; 4];
        packet[..count].copy_from_slice(whole);
        Some(packet)
    })
}

/// What acts, and when.
#[derive(Debug, Clone)]
struct Act {
    at: u32,
    turn: Turn,
    place: usize,
    what: What,
}

/// The order of what acts at one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// New values, those at which lines begin among them.
    Values,
    Lines,
    Others,
}

#[derive(Debug, Clone)]
enum What {
    Message(Message<'static>),
    /// A system-exclusive message, by where its bytes lie.
    Bytes(Range<usize>),
}

/// What acts in a render.
#[derive(Debug)]
pub(crate) struct Acts {
    list: Vec<Act>,
    /// How many of them words may make, beside which there is room for every cell's.
    most: usize,
    /// The bytes of system-exclusive messages, and from where on they are of one whose last have yet to
    /// come.
    bytes: Vec<u8>,
    begun: usize,
}

impl Acts {
    /// Nothing, and room for what as many words and as many cells make as there are; none where there
    /// is no memory for it.
    pub(crate) fn new(words: usize, cells: usize) -> Option<Self> {
        // A line makes two.
        let most = words.checked_mul(2)?;
        Some(Self {
            list: room::empty(most.checked_add(cells)?)?,
            most,
            bytes: room::empty(words.checked_mul(BYTES)?)?,
            begun: 0,
        })
    }

    /// Whether there is nothing.
    pub(crate) const fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Whether there is room for what another word makes. There always is once it has been cleared: a
    /// message whose end has yet to come is no longer than what the words hold.
    pub(crate) const fn has_room(&self) -> bool {
        self.list.len() + 2 <= self.most && self.bytes.capacity() - self.bytes.len() >= BYTES
    }

    /// Forgets everything but the beginning of a message whose end has yet to come.
    pub(crate) fn clear(&mut self) {
        self.list.clear();
        self.bytes.drain(..self.begun);
        self.begun = 0;
    }

    /// Adds what acts at a frame, where there is room.
    fn add(&mut self, at: u32, turn: Turn, what: What) {
        let place = self.list.len();
        if place < self.list.capacity() {
            self.list.push(Act { at, turn, place, what });
        }
    }

    /// Adds a new value of a parameter's.
    pub(crate) fn set(&mut self, at: u32, parameter: Parameter, value: f64) {
        let message = Message::Narrowed {
            parameter,
            value,
            over: None,
        };
        self.add(at, Turn::Values, What::Message(message));
    }

    /// Adds what a word says that is a message or a note; the others are the render's to read.
    pub(crate) fn take(&mut self, word: Word) {
        let (at, message) = match word {
            Word::Bytes { length, last, bytes } => {
                let length = usize::from(length).min(BYTES);
                if self.bytes.len() + length <= self.bytes.capacity() {
                    self.bytes.extend_from_slice(&bytes[..length]);
                }
                if last {
                    let whole = self.begun..self.bytes.len();
                    self.begun = whole.end;
                    self.add(0, Turn::Others, What::Bytes(whole));
                }
                return;
            }
            Word::Midi { at, bytes } => (at, Message::Midi { group: 0, bytes }),
            Word::Packet { at, packet } => (at, Message::Packet(packet)),
            Word::Start {
                at,
                channel,
                pitch,
                velocity,
                id,
            } => {
                let pitch = f64::from(pitch);
                let Some(key) = nearest(pitch) else {
                    return;
                };
                let message = Message::NoteOn {
                    channel,
                    key,
                    velocity: f64::from(velocity).clamp(0.0, 127.0),
                    id: Some(id),
                    tuning: pitch - f64::from(key.get()),
                };
                (at, message)
            }
            Word::Stop { at, channel, id } => {
                let notes = Notes {
                    channel: Some(channel),
                    id: Some(u64::from(id)),
                    ..Notes::ALL
                };
                (at, Message::NoteOff(notes))
            }
            Word::Value { .. } | Word::Line { .. } | Word::Reset => return,
        };
        self.add(at, Turn::Others, What::Message(message));
    }

    /// Adds the piece of a parameter's line that lies in a render of so many frames. What takes steps
    /// has the line's last value where it ends.
    pub(crate) fn draw(&mut self, parameter: Parameter, line: ParameterRamp, frames: u32) {
        let Some(piece) = Piece::of(line, frames) else {
            return;
        };
        if !parameter.is_number() {
            if piece.whole {
                self.set(piece.until, parameter, f64::from(line.end_value));
            }
            return;
        }
        self.set(piece.from, parameter, piece.start);
        let message = Message::Narrowed {
            parameter,
            value: piece.end,
            over: Some(f64::from(piece.until - piece.from)),
        };
        if piece.until > piece.from {
            self.add(piece.from, Turn::Lines, What::Message(message));
        }
    }

    /// Puts it all in the order in which it acts.
    pub(crate) fn sort(&mut self) {
        self.list.sort_unstable_by_key(|act| (act.at, act.turn, act.place));
    }

    /// What acts from a frame on and before another, or with all that is left where there is none, for
    /// a processor whose first sample is the first of these frames.
    pub(crate) fn between(&self, from: u32, until: Option<u32>) -> Window<'_> {
        let first = |frame| self.list.partition_point(|act| act.at < frame);
        Window {
            acts: &self.list[first(from)..until.map_or(self.list.len(), first)],
            bytes: &self.bytes,
            from,
        }
    }
}

/// The key that lies nearest to a pitch.
fn nearest(pitch: f64) -> Option<Key> {
    let within = |key: &Key| pitch <= f64::from(key.get()) + 0.5;
    Key::all().find(within).or_else(|| Key::all().last())
}

/// The piece of a line that lies in a render.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    /// Its first frame and the one at which it is reached, and the values there.
    from: u32,
    until: u32,
    start: f64,
    end: f64,
    /// Whether the line ends with it.
    whole: bool,
}

impl Piece {
    /// That of a line in a render of so many frames, none where the line starts after its last, or has
    /// values that are no numbers.
    fn of(line: ParameterRamp, frames: u32) -> Option<Self> {
        let (start, length) = (i64::from(line.start_buffer_offset), i64::from(line.duration_in_frames));
        let (first, last) = (f64::from(line.start_value), f64::from(line.end_value));
        let frames = i64::from(frames);
        if !(first.is_finite() && last.is_finite()) || start > (frames - 1).max(0) {
            return None;
        }
        // One that is over before the render begins has its last value from there on.
        let end = (start + length).max(0);
        let (from, until) = (start.max(0), end.min(frames));
        let value = |frame: i64| match u32::try_from(end - frame) {
            // How far it is along the line, by a count that binary64 holds as it is.
            Ok(1..) => {
                let gone = f64::from(u32::try_from(frame - start).unwrap_or(0));
                (last - first).mul_add(gone / f64::from(line.duration_in_frames), first)
            }
            _ => last,
        };
        Some(Self {
            from: u32::try_from(from).ok()?,
            until: u32::try_from(until).ok()?,
            start: value(from),
            end: value(until),
            whole: end <= frames,
        })
    }
}

/// What acts in some frames of a render.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window<'a> {
    acts: &'a [Act],
    bytes: &'a [u8],
    from: u32,
}

impl Input for Window<'_> {
    fn count(&self) -> usize {
        self.acts.len()
    }

    fn message(&self, place: usize) -> (u32, Option<Message<'_>>) {
        let Some(act) = self.acts.get(place) else {
            return (u32::MAX, None);
        };
        let message = match &act.what {
            What::Message(message) => Some(*message),
            What::Bytes(range) => {
                let bytes = self.bytes.get(range.clone());
                bytes.map(|bytes| Message::Sysex { group: 0, bytes })
            }
        };
        (act.at.saturating_sub(self.from), message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_room_for_every_cell_s_beside_the_words() {
        // Threads may go on putting words in as they are taken, more than the queue has places.
        let mut acts = Acts::new(5, 3).expect("memory");
        let mut taken = 0;
        while acts.has_room() {
            let word = Word::Midi {
                at: 0,
                bytes: [0x90, 60, taken],
            };
            acts.take(word);
            taken += 1;
        }
        assert_eq!(taken, 9);
        for value in [1.0, 2.0, 3.0] {
            acts.set(0, Parameter::Gain, value);
        }
        assert_eq!(acts.between(0, None).count(), 12);
        // Once they are gone there is room again.
        acts.clear();
        assert!(acts.has_room());
    }

    #[test]
    fn a_message_whose_pieces_come_with_two_renders_is_whole() {
        let message: Vec<u8> = (0..200).collect();
        let whole = |acts: &Acts| -> Vec<Vec<u8>> {
            let window = acts.between(0, None);
            (0..window.count())
                .filter_map(|place| match window.message(place) {
                    (0, Some(Message::Sysex { group: 0, bytes })) => Some(bytes.to_vec()),
                    _ => None,
                })
                .collect()
        };
        for length in [59, 60, 61, 120, 200] {
            let message = &message[..length];
            for first in 0..=pieces(length) {
                let mut acts = Acts::new(8, 0).expect("memory");
                // One that is whole, which goes with its render, and the pieces that there are of the next.
                acts.take(piece(&[1, 2, 3], 0));
                (0..first).for_each(|place| acts.take(piece(message, place)));
                let mut found = whole(&acts);
                acts.clear();
                (first..pieces(length)).for_each(|place| acts.take(piece(message, place)));
                found.extend(whole(&acts));
                assert_eq!(found, [vec![1, 2, 3], message.to_vec()], "{length}, {first}");
            }
        }
    }
}

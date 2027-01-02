// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! CLAP's events as Keptone's messages, and what Keptone says as CLAP's events
//! (docs/DESIGN.md §7).

use keptone_engine::engine::{Key, Notes, Played};
use keptone_host::edits::Edit;
use keptone_host::io::{Expression, Input, Message, Output};
use keptone_host::midi::known_as;
use keptone_host::parameters::Parameter;
use keptone_model::id::ParameterId;

use crate::abi;

/// The events that a host gives with a block, or some of them that follow one another, whose
/// samples are counted from another than the block's first.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Events {
    raw: *const abi::InputEvents,
    get: Option<unsafe extern "C" fn(*const abi::InputEvents, u32) -> *const abi::EventHeader>,
    /// The place of the first, how many there are, and the sample from which theirs are
    /// counted.
    first: u32,
    count: u32,
    start: u32,
}

impl Events {
    /// All the events of a list, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to a list that lies there, with its events, for as long as
    /// this and what it gives are used.
    pub(crate) unsafe fn of(raw: *const abi::InputEvents) -> Self {
        // SAFETY: the caller's.
        let table = unsafe { raw.as_ref() };
        let count = table.and_then(|table| table.size).map_or(0, |size| {
            // SAFETY: the list is there, which its pointer says.
            unsafe { size(raw) }
        });
        Self {
            raw,
            get: table.and_then(|table| table.get),
            first: 0,
            count,
            start: 0,
        }
    }

    /// Those from a place on whose samples lie before one, or all of them where none is given,
    /// their samples counted from another.
    pub(crate) fn between(&self, first: u32, before: Option<u32>, start: u32) -> Self {
        let mut end = first;
        while end < self.count && before.is_none_or(|before| self.header(end).is_none_or(|header| header.time < before))
        {
            end += 1;
        }
        Self {
            first,
            count: end - first,
            start,
            ..*self
        }
    }

    /// The place after the last.
    pub(crate) const fn end(&self) -> u32 {
        self.first + self.count
    }

    /// The pointer to the event at a place of the list's, none where it is null.
    fn at(&self, place: u32) -> Option<*const abi::EventHeader> {
        let get = self.get?;
        // SAFETY: the list is there, as `Events::of` was promised, and has an event at the place.
        let event = unsafe { get(self.raw, place) };
        (!event.is_null()).then_some(event)
    }

    /// What the event at a place of the list's begins with.
    fn header(&self, place: u32) -> Option<abi::EventHeader> {
        let event = self.at(place)?;
        // SAFETY: an event of the list's, which begins with its header.
        Some(unsafe { event.read_unaligned() })
    }

    /// An event as the type that its kind has, none where its size says that it is less.
    fn read<T: Copy>(event: *const abi::EventHeader, header: &abi::EventHeader) -> Option<T> {
        if usize::try_from(header.size).ok()? < size_of::<T>() {
            return None;
        }
        // SAFETY: the event has as many bytes as its header says, which are no fewer than the
        // type's, and any bytes are a value of the types that this is asked for.
        Some(unsafe { event.cast::<T>().read_unaligned() })
    }

    /// The message of the event at a place of the list's, none for one that says nothing to
    /// Keptone.
    fn decode(&self, place: u32) -> Option<Message<'_>> {
        let event = self.at(place)?;
        let header = self.header(place)?;
        if header.space_id != abi::CORE_EVENTS {
            return None;
        }
        match header.kind {
            abi::EVENT_NOTE_ON => {
                let on: abi::NoteEvent = Self::read(event, &header)?;
                let notes = notes(on.note_id, on.port_index, on.channel, on.key)?;
                Some(Message::NoteOn {
                    channel: notes.channel?,
                    key: notes.key?,
                    velocity: 127.0 * unit(on.velocity),
                    id: u32::try_from(on.note_id).ok(),
                    tuning: 0.0,
                })
            }
            abi::EVENT_NOTE_OFF | abi::EVENT_NOTE_CHOKE => {
                let off: abi::NoteEvent = Self::read(event, &header)?;
                let notes = notes(off.note_id, off.port_index, off.channel, off.key)?;
                Some(if header.kind == abi::EVENT_NOTE_OFF {
                    Message::NoteOff(notes)
                } else {
                    Message::Choke(notes)
                })
            }
            abi::EVENT_NOTE_EXPRESSION => {
                let moved: abi::NoteExpressionEvent = Self::read(event, &header)?;
                Some(Message::Expression {
                    notes: notes(moved.note_id, moved.port_index, moved.channel, moved.key)?,
                    expression: match moved.expression_id {
                        abi::EXPRESSION_VOLUME => Expression::Volume,
                        abi::EXPRESSION_TUNING => Expression::Tuning,
                        abi::EXPRESSION_VIBRATO => Expression::Vibrato,
                        abi::EXPRESSION_EXPRESSION => Expression::Expression,
                        abi::EXPRESSION_BRIGHTNESS => Expression::Brightness,
                        abi::EXPRESSION_PRESSURE => Expression::Pressure,
                        _ => return None,
                    },
                    value: moved.value,
                })
            }
            abi::EVENT_PARAM_VALUE => {
                let set: abi::ParamValueEvent = Self::read(event, &header)?;
                Some(Message::Set {
                    parameter: parameter(set.param_id)?,
                    value: set.value,
                })
            }
            abi::EVENT_PARAM_MOD => {
                let modulated: abi::ParamModEvent = Self::read(event, &header)?;
                let notes = notes(
                    modulated.note_id,
                    modulated.port_index,
                    modulated.channel,
                    modulated.key,
                )?;
                Some(Message::Modulate {
                    parameter: parameter(modulated.param_id)?,
                    notes: (notes != Notes::ALL).then_some(notes),
                    amount: modulated.amount,
                })
            }
            abi::EVENT_MIDI => {
                let midi: abi::MidiEvent = Self::read(event, &header)?;
                (midi.port_index == 0).then_some(Message::Midi {
                    group: 0,
                    bytes: midi.data,
                })
            }
            abi::EVENT_MIDI2 => {
                let midi: abi::Midi2Event = Self::read(event, &header)?;
                (midi.port_index == 0).then_some(Message::Packet(midi.data))
            }
            abi::EVENT_MIDI_SYSEX => {
                let sysex: abi::SysexEvent = Self::read(event, &header)?;
                if sysex.port_index != 0 || sysex.buffer.is_null() {
                    return None;
                }
                let length = usize::try_from(sysex.size).ok()?;
                // SAFETY: the event has so many bytes, which lie there as long as it does.
                let bytes = unsafe { core::slice::from_raw_parts(sysex.buffer, length) };
                Some(Message::Sysex { group: 0, bytes })
            }
            _ => None,
        }
    }
}

impl Input for Events {
    fn count(&self) -> usize {
        usize::try_from(self.count).unwrap_or(usize::MAX)
    }

    fn message(&self, place: usize) -> (u32, Option<Message<'_>>) {
        let place = u32::try_from(place).ok().filter(|&place| place < self.count);
        let Some(place) = place.map(|place| self.first + place) else {
            return (u32::MAX, None);
        };
        let at = self.header(place).map_or(0, |header| header.time);
        (at.saturating_sub(self.start), self.decode(place))
    }
}

/// What names the notes that an event names, −1 for any; none for notes that Keptone's port
/// cannot have.
fn notes(id: i32, port: i16, channel: i16, key: i16) -> Option<Notes> {
    if !matches!(port, 0 | -1) {
        return None;
    }
    let any = |number: i16| number == -1;
    Some(Notes {
        channel: if any(channel) {
            None
        } else {
            Some(u8::try_from(channel).ok().filter(|channel| *channel < 16)?)
        },
        key: if any(key) {
            None
        } else {
            Some(Key::new(u8::try_from(key).ok()?)?)
        },
        id: if id == -1 { None } else { Some(u64::try_from(id).ok()?) },
        ..Notes::ALL
    })
}

/// A velocity from 0 to 1, 0 where it is no number.
fn unit(velocity: f64) -> f64 {
    if velocity.is_nan() {
        0.0
    } else {
        velocity.clamp(0.0, 1.0)
    }
}

/// The parameter of an identifier. One of a part that there is not has no value to set.
fn parameter(id: u32) -> Option<Parameter> {
    Parameter::named(ParameterId::from_bits(id)?)
}

/// Where Keptone's events go, their samples counted on from one of the block's, and the block's
/// last for what happens at its end.
#[derive(Debug)]
pub(crate) struct Sent {
    raw: *const abi::OutputEvents,
    push: Option<unsafe extern "C" fn(*const abi::OutputEvents, *const abi::EventHeader) -> bool>,
    /// The sample, and the block's last.
    pub(crate) start: u32,
    last: u32,
    /// Whether the host had no room for a parameter's value, for which it is then to ask.
    pub(crate) missed: bool,
}

impl Sent {
    /// Those of a list, which is null where they go nowhere, with a block of so many samples.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to a list that lies there for as long as this is used.
    pub(crate) unsafe fn to(raw: *const abi::OutputEvents, samples: u32) -> Self {
        // SAFETY: the caller's.
        let table = unsafe { raw.as_ref() };
        Self {
            raw,
            push: table.and_then(|table| table.try_push),
            start: 0,
            last: samples.saturating_sub(1),
            missed: false,
        }
    }

    /// What an event of a type begins with.
    fn header<T>(&self, kind: u16, sample: u32, flags: u32) -> abi::EventHeader {
        abi::EventHeader {
            size: u32::try_from(size_of::<T>()).unwrap_or(u32::MAX),
            time: self.start.saturating_add(sample).min(self.last),
            space_id: abi::CORE_EVENTS,
            kind,
            flags,
        }
    }

    /// Sends an event, which begins with its header, and says whether there was room for it.
    fn send<T>(&self, event: &T) -> bool {
        self.push.is_some_and(|push| {
            // SAFETY: the list is there, as `Sent::to` was promised, and copies the event, which
            // begins with a header that says how many bytes it has.
            unsafe { push(self.raw, core::ptr::from_ref(event).cast()) }
        })
    }
}

impl Sent {
    /// Sends the value that a parameter has now.
    fn value(&mut self, sample: u32, parameter: Parameter, value: f64, flags: u32) {
        let sent = self.send(&abi::ParamValueEvent {
            header: self.header::<abi::ParamValueEvent>(abi::EVENT_PARAM_VALUE, sample, flags),
            param_id: parameter.id().bits(),
            cookie: core::ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value: parameter.shown(value),
        });
        self.missed |= !sent;
    }
}

impl Output for Sent {
    fn ended(&mut self, sample: u32, note: &Played) {
        let (channel, id) = known_as(note);
        // A note of another group than the first has a channel that no event of CLAP's names.
        if channel > 15 {
            return;
        }
        // A host that has no more room for it loses a word that it can do without.
        self.send(&abi::NoteEvent {
            header: self.header::<abi::NoteEvent>(abi::EVENT_NOTE_END, sample, 0),
            note_id: id.and_then(|id| i32::try_from(id).ok()).unwrap_or(-1),
            port_index: 0,
            channel: i16::from(channel),
            key: i16::from(note.key.get()),
            velocity: 0.0,
        });
    }

    fn set(&mut self, sample: u32, parameter: Parameter, value: f64) {
        self.value(sample, parameter, value, abi::EVENT_DONT_RECORD);
    }

    fn edited(&mut self, sample: u32, edit: Edit) {
        let kind = match edit {
            // The host records what a user does.
            Edit::Value(parameter, value) => return self.value(sample, parameter, value, 0),
            Edit::Begin(_) => abi::EVENT_PARAM_GESTURE_BEGIN,
            Edit::End(_) => abi::EVENT_PARAM_GESTURE_END,
        };
        self.send(&abi::ParamGestureEvent {
            header: self.header::<abi::ParamGestureEvent>(kind, sample, 0),
            param_id: edit.parameter().id().bits(),
        });
    }

    fn renewed(&mut self, _: u32, _: usize) {
        // The main thread has the host ask for the values.
    }

    fn sysex(&mut self, sample: u32, _: u8, bytes: &[u8]) {
        let Ok(size) = u32::try_from(bytes.len()) else {
            return;
        };
        self.send(&abi::SysexEvent {
            header: self.header::<abi::SysexEvent>(abi::EVENT_MIDI_SYSEX, sample, 0),
            port_index: 0,
            buffer: bytes.as_ptr(),
            size,
        });
    }
}

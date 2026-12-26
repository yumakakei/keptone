// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host's events as Keptone's messages, and the expressions of notes as VST3 has them
//! (docs/DESIGN.md §7.2, §7.3).

use keptone_engine::engine::{Key, Notes};
use keptone_host::io::{Expression, Message};

use crate::abi::{self, Event};

/// The expression that a note's pressure is, a type of Keptone's own.
pub(crate) const PRESSURE_TYPE: u32 = abi::CUSTOM_START;

/// The expressions, each with its type and its name: the standard's, Keptone's own, and those that
/// have the numbers of MIDI 2.0's registered per-note controllers.
pub(crate) const EXPRESSIONS: [(Expression, u32, &str); 8] = [
    (Expression::Volume, abi::VOLUME_TYPE, "Volume"),
    (Expression::Tuning, abi::TUNING_TYPE, "Tuning"),
    (Expression::Vibrato, abi::VIBRATO_TYPE, "Vibrato"),
    (Expression::Expression, abi::EXPRESSION_TYPE, "Expression"),
    (Expression::Brightness, abi::BRIGHTNESS_TYPE, "Brightness"),
    (Expression::Pressure, PRESSURE_TYPE, "Pressure"),
    (Expression::Modulation, abi::REGISTERED_PER_NOTE_START + 1, "Modulation"),
    (Expression::Breath, abi::REGISTERED_PER_NOTE_START + 2, "Breath"),
];

/// The expression of a type.
pub(crate) fn expression(type_id: u32) -> Option<Expression> {
    let found = EXPRESSIONS.iter().find(|(_, own, _)| *own == type_id);
    found.map(|&(expression, ..)| expression)
}

/// What a normalized value of an expression is: a volume four times as much as a factor, a tuning in
/// semitones over 120 of them either way of its middle, and any other as it is.
pub(crate) fn expressed(expression: Expression, normalized: f64) -> f64 {
    match expression {
        Expression::Volume => 4.0 * normalized,
        Expression::Tuning => 240.0 * (normalized - 0.5),
        _ => normalized,
    }
}

/// The message of an event, none for one that says nothing to Keptone.
///
/// # Safety
///
/// The event is a host's, whose kind says what it holds, and what it points at lies there for as long
/// as the message is used.
pub(crate) unsafe fn message(event: &Event) -> Option<Message<'_>> {
    if event.bus_index != 0 {
        return None;
    }
    match event.kind {
        abi::NOTE_ON => {
            // SAFETY: what an event of this kind holds, as the caller promises.
            let on = unsafe { event.data.note_on };
            let notes = notes(on.channel, on.pitch, on.note_id)?;
            Some(Message::NoteOn {
                channel: notes.channel?,
                key: notes.key?,
                velocity: 127.0 * unit(on.velocity),
                id: u32::try_from(on.note_id).ok(),
                // In hundredths of a semitone.
                tuning: f64::from(on.tuning) / 100.0,
            })
        }
        abi::NOTE_OFF => {
            // SAFETY: as above.
            let off = unsafe { event.data.note_off };
            Some(Message::NoteOff(notes(off.channel, off.pitch, off.note_id)?))
        }
        abi::POLY_PRESSURE => {
            // SAFETY: as above.
            let pressed = unsafe { event.data.poly_pressure };
            Some(Message::Expression {
                notes: notes(pressed.channel, pressed.pitch, pressed.note_id)?,
                expression: Expression::Pressure,
                value: unit(pressed.pressure),
            })
        }
        abi::NOTE_EXPRESSION_VALUE => {
            // SAFETY: as above.
            let moved = unsafe { event.data.note_expression_value };
            let expression = expression(moved.type_id)?;
            Some(Message::Expression {
                notes: Notes {
                    id: Some(u64::try_from(moved.note_id).ok()?),
                    ..Notes::ALL
                },
                expression,
                value: expressed(expression, moved.value.clamp(0.0, 1.0)),
            })
        }
        abi::DATA => {
            // SAFETY: as above.
            let data = unsafe { event.data.data };
            if data.kind != abi::MIDI_SYSEX || data.bytes.is_null() {
                return None;
            }
            let length = usize::try_from(data.size).ok()?;
            // SAFETY: the event has so many bytes, which lie there as the caller promises.
            let bytes = unsafe { core::slice::from_raw_parts(data.bytes, length) };
            Some(Message::Sysex { group: 0, bytes })
        }
        _ => None,
    }
}

/// What names the notes of an event: its channel, its key, and its identifier where it has one; none
/// for a channel or a key that there is not.
fn notes(channel: i16, pitch: i16, id: i32) -> Option<Notes> {
    Some(Notes {
        channel: Some(u8::try_from(channel).ok().filter(|channel| *channel < 16)?),
        key: Some(Key::new(u8::try_from(pitch).ok()?)?),
        id: u64::try_from(id).ok(),
        ..Notes::ALL
    })
}

/// A number from 0 to 1, 0 where it is none.
fn unit(value: f32) -> f64 {
    let value = f64::from(value);
    if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) }
}

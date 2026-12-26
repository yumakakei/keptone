// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! MIDI 2.0's packets (docs/DESIGN.md §7.5): what each channel message does, against the
//! standard's own words and beside MIDI 1.0's; what the per-note messages of a key give its
//! notes, those that sound and those to come; the system-exclusive messages that come in
//! packets; and what the processor plays of them, beside notes of the keys at their pitches and
//! the same messages in one piece.

use keptone_engine::engine::{Key, Kind, Notes, Played};
use keptone_host::io::{Expressed, Expression, Message, Output};
use keptone_host::midi::{Act, Expressions, Midi};
use keptone_host::packets::Gather;
use keptone_host::parameters::Parameter;
use keptone_host::processor::Processor;
use keptone_host::values::Values;
use keptone_model::dx7ii::Index;
use keptone_model::function::Polyphony;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::state::State;
use keptone_model::syx::{self, Channel, Export};
use keptone_model::voice::{Value as Level, Voice};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// How far two renders of one signal of a few thousand samples may lie apart: each phase is a
/// sum of increments, each within 14u of itself, of less than a tenth of a turn, which after
/// 10⁴ samples makes less than 10⁻¹¹ of an output of 2 in each render; and the pitch of a note
/// that has one within 64u of its key's, some 16 octaves, which after 10³ turns makes less than
/// that too. What a message changes is some millions of times that.
const BETWEEN: f64 = 1e-10;

/// The identifier of the notes of a zone's channel.
fn member(channel: u8) -> u64 {
    (1 << 32) + u64::from(channel)
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// The two words of a channel message: its group, its status, its index and its data.
fn wide(group: u8, status: u8, [index, last]: [u8; 2], data: u32) -> [u32; 2] {
    [u32::from_be_bytes([0x40 | group, status, index, last]), data]
}

/// A decoder that no message has reached, its first group's zones of so many members.
fn decoder(members: [u64; 2]) -> Midi {
    Midi::new(
        Expressions {
            pressure: None,
            brightness: None,
        },
        members,
    )
    .expect("the memory")
}

/// What messages do.
fn acts(midi: &mut Midi, messages: &[[u32; 2]]) -> Vec<Act> {
    let mut acts = Vec::new();
    for &message in messages {
        midi.take_wide(message, &mut |act| acts.push(act));
    }
    acts
}

/// What messages of MIDI 1.0's do in the first group.
fn narrow(midi: &mut Midi, messages: &[[u8; 3]]) -> Vec<Act> {
    let mut acts = Vec::new();
    for &message in messages {
        midi.take(0, message, &mut |act| acts.push(act));
    }
    acts
}

/// A parameter of the parts that receive a channel.
const fn set(channel: u8, parameter: PartParameter, value: f64) -> Act {
    Act::Set {
        channel,
        own: false,
        parameter,
        value,
    }
}

/// An expression of notes by their key.
const fn express(notes: Notes, expression: Expression, value: f64) -> Act {
    Act::Express {
        notes,
        expression,
        value,
    }
}

/// What a note of a channel and a key would have of its own as it begins.
fn held(midi: &Midi, channel: u8, number: u8) -> Expressed {
    midi.held(&Played {
        channel,
        key: key(number),
        id: None,
        place: 0,
    })
}

/// The pitch of a number of semitones in twelve equal steps, key 69 at 440 Hz, in octaves above
/// 1 Hz, and whether a pitch is that to its last places.
fn is_pitch(given: f64, semitones: f64) -> bool {
    (given - (440.0_f64.log2() + (semitones - 69.0) / 12.0)).abs() <= 16.0 * f64::EPSILON
}

#[test]
fn a_channel_s_messages_have_all_of_their_bits() {
    let mut midi = decoder([0; 2]);
    // The channels of each group, a velocity of 16 bits, and one of 0 that starts a note.
    let on = |channel, velocity| {
        Act::Event(Kind::NoteOn {
            channel,
            key: key(60),
            velocity,
            id: None,
        })
    };
    let steps = 127.0 / 65_535.0;
    assert_eq!(
        acts(
            &mut midi,
            &[
                wide(0, 0x93, [60, 0], 0xffff_1234),
                wide(2, 0x93, [60, 0], 0x0001_0000),
                // The highest bit of a key is reserved, and an attribute that Keptone does not
                // have says nothing.
                wide(0, 0x93, [0x80 | 0x3c, 1], 0),
            ],
        ),
        [on(3, 127.0), on(2 * 16 + 3, steps), on(3, 0.0)]
    );
    let released = Act::Event(Kind::NoteOff {
        notes: Notes::on(3, key(60)),
    });
    assert_eq!(acts(&mut midi, &[wide(0, 0x83, [60, 0], 0)]), [released]);
    // The controllers that move parts, by 32 bits.
    let quarter = f64::from(1_u32 << 30) / f64::from(u32::MAX);
    for (number, parameter, scale) in [
        (1, PartParameter::MODULATION_WHEEL, 1.0),
        (2, PartParameter::BREATH_CONTROLLER, 1.0),
        (4, PartParameter::FOOT_CONTROLLER, 1.0),
        (5, PartParameter::PORTAMENTO_TIME, 99.0),
        (7, PartParameter::VOLUME, 1.0),
        (11, PartParameter::EXPRESSION, 1.0),
    ] {
        let messages = [0, 1 << 30, u32::MAX].map(|data| wide(1, 0xb5, [number, 0], data));
        let expected = [0.0, quarter, 1.0].map(|position| set(16 + 5, parameter, position * scale));
        assert_eq!(acts(&mut midi, &messages), expected);
        // The one of MIDI 1.0's that refines it does so still, by its highest seven bits, as a
        // translator sends it.
        let pair = [
            wide(1, 0xb5, [number, 0], 100 << 25),
            wide(1, 0xb5, [32 + number, 0], 64 << 25),
        ];
        let refined = acts(&mut midi, &pair);
        assert_eq!(refined[1], set(16 + 5, parameter, 100.5 / 127.0 * scale));
    }
    // A switch is on from the half.
    for (number, parameter) in [(64, PartParameter::SUSTAIN), (65, PartParameter::PORTAMENTO)] {
        let messages = [0x7fff_ffff, 0x8000_0000].map(|data| wide(0, 0xb0, [number, 0], data));
        assert_eq!(acts(&mut midi, &messages), [0.0, 1.0].map(|on| set(0, parameter, on)));
    }
    // The channel's pressure and its bend, whose centre is 2³¹.
    let bends = [0, 1 << 31, 3 << 30, u32::MAX].map(|data| wide(0, 0xe0, [0, 0], data));
    let half = f64::from(1_u32 << 30) / f64::from((1_u32 << 31) - 1);
    assert_eq!(
        acts(&mut midi, &bends),
        [-1.0, 0.0, half, 1.0].map(|position| set(0, PartParameter::BEND, position))
    );
    let pressures = [1 << 30, u32::MAX].map(|data| wide(0, 0xd0, [0, 0], data));
    assert_eq!(
        acts(&mut midi, &pressures),
        [quarter, 1.0].map(|position| set(0, PartParameter::AFTERTOUCH, position))
    );
    // What MIDI 1.0 says by several controllers these say no longer, nor do the assignable and
    // the relative ones, the assignable ones of a note, or a status that there is not.
    for number in [0, 6, 32, 38, 98, 99, 100, 101, 3, 84] {
        assert_eq!(acts(&mut midi, &[wide(0, 0xb0, [number, 0], u32::MAX)]), [], "{number}");
    }
    // Nor together, as MIDI 1.0's messages that select a bank and set the bend's range.
    let selected = [(0, 2), (32, 3), (101, 0), (100, 0), (6, 12)];
    let selected = selected.map(|(number, step): (u8, u32)| wide(0, 0xb6, [number, 0], step << 25));
    assert_eq!(acts(&mut midi, &selected), []);
    let program = Act::Program { channel: 6, place: 1 };
    assert_eq!(narrow(&mut midi, &[[0xc6, 1, 0]]), [program]);
    for status in [0x10, 0x30, 0x40, 0x50, 0x70] {
        assert_eq!(acts(&mut midi, &[wide(0, status, [0, 1], u32::MAX)]), [], "{status}");
    }
    // The modes are MIDI 1.0's.
    for number in 120..=127 {
        let one = acts(&mut midi, &[wide(0, 0xb4, [number, 0], 0)]);
        assert_eq!(one, narrow(&mut midi, &[[0xb4, number, 0]]), "{number}");
    }
}

#[test]
fn a_program_comes_with_its_bank_or_without() {
    let mut midi = decoder([0; 2]);
    let program = |place| Act::Program { channel: 9, place };
    let messages = [
        // Without one, of the bank that the channel has.
        wide(0, 0xc9, [0, 0], 0x0500_0203),
        wide(0, 0xc9, [0, 1], 0x0500_0203),
        wide(0, 0xc9, [0, 0], 0x0600_0000),
        // The reserved bits say nothing.
        wide(0, 0xc9, [0xff, 0xfe], 0x87ff_ffff),
    ];
    let bank = (2 * 128 + 3) * 128;
    assert_eq!(
        acts(&mut midi, &messages),
        [5, bank + 5, bank + 6, bank + 7].map(program)
    );
    // MIDI 1.0's of the same channel have it too.
    assert_eq!(narrow(&mut midi, &[[0xc9, 1, 0]]), [program(bank + 1)]);
}

#[test]
fn a_registered_controller_is_one_message() {
    let mut midi = decoder([0; 2]);
    let range = |channel, semitones| set(channel, PartParameter::PITCH_BEND_RANGE, semitones);
    // Seven bits of semitones and seven of hundredths, and the others whatever they are.
    let data = 7 << 25 | 50 << 18 | 0x3_ffff;
    assert_eq!(acts(&mut midi, &[wide(0, 0x24, [0, 0], data)]), [range(4, 7.5)]);
    // A parameter that Keptone does not have.
    assert_eq!(
        acts(&mut midi, &[wide(0, 0x24, [0, 1], data), wide(0, 0x24, [1, 0], data)]),
        []
    );
    // A zone of three members, as by MIDI 1.0's three messages.
    let zone = acts(&mut midi, &[wide(0, 0x20, [0, 6], 3 << 25)]);
    let mut other = decoder([0; 2]);
    assert_eq!(
        zone,
        narrow(&mut other, &[[0xb0, 101, 0], [0xb0, 100, 6], [0xb0, 6, 3]])
    );
    assert!(midi.touch(Some(member(3))).is_some() && midi.touch(Some(member(4))).is_none());
    // A member's bend has 32 bits over its zone's range, which one message gives them all.
    acts(
        &mut midi,
        &[wide(0, 0x21, [0, 0], 12 << 25), wide(0, 0xe2, [0, 0], u32::MAX)],
    );
    assert_eq!(midi.touch(Some(member(2))).map(|touch| touch.keys), Some(12.0));
    // On another channel than the first and the last it makes none.
    assert_eq!(acts(&mut midi, &[wide(0, 0x25, [0, 6], 3 << 25)]), []);
}

#[test]
fn a_key_s_messages_move_its_notes_and_those_to_come() {
    let mut midi = decoder([0; 2]);
    let notes = Notes::on(5, key(60));
    let quarter = f64::from(1_u32 << 30) / f64::from(u32::MAX);
    let mut expected = Expressed::REST;
    for (number, expression, value) in [
        (1, Expression::Modulation, quarter),
        (2, Expression::Breath, quarter),
        (7, Expression::Volume, quarter * quarter),
        (11, Expression::Expression, quarter),
        (74, Expression::Brightness, quarter),
        (77, Expression::Vibrato, quarter),
    ] {
        let given = acts(&mut midi, &[wide(0, 0x05, [60, number], 1 << 30)]);
        assert_eq!(given, [express(notes, expression, value)], "{number}");
        expected.express(expression, value);
        assert_eq!(held(&midi, 5, 60), expected, "{number}");
    }
    let given = acts(&mut midi, &[wide(0, 0xa5, [60, 0], u32::MAX)]);
    assert_eq!(given, [express(notes, Expression::Pressure, 1.0)]);
    expected.express(Expression::Pressure, 1.0);
    // Its bend goes 48 semitones either way, until a message gives its channel another range, over
    // which the keys that are bent then bend at once, and any other later.
    let bend = |data| wide(0, 0x65, [60, 0], data);
    let given = acts(&mut midi, &[bend(0), bend(1 << 31), bend(u32::MAX)]);
    assert_eq!(
        given,
        [-48.0, 0.0, 48.0].map(|keys| express(notes, Expression::Tuning, keys))
    );
    acts(&mut midi, &[wide(0, 0x65, [70, 0], 0), wide(0, 0x65, [80, 0], 1 << 31)]);
    assert_eq!(
        acts(&mut midi, &[wide(0, 0x25, [0, 7], 5 << 24)]),
        [(60, 2.5), (70, -2.5)].map(|(number, keys)| express(Notes::on(5, key(number)), Expression::Tuning, keys))
    );
    assert_eq!(acts(&mut midi, &[bend(0)]), [express(notes, Expression::Tuning, -2.5)]);
    expected.express(Expression::Tuning, -2.5);
    // Its pitch, of seven bits of semitones and 25 of their fraction.
    let given = acts(&mut midi, &[wide(0, 0x05, [60, 3], 61 << 25 | 1 << 23)]);
    let [Act::Pitch { notes: named, pitch }] = given[..] else {
        panic!("{given:?}");
    };
    assert!(named == notes && is_pitch(pitch, 61.25), "{given:?}");
    expected.pitch = Some(pitch);
    assert_eq!(held(&midi, 5, 60), expected);
    // None of it is another key's or another channel's.
    for (channel, number) in [(5, 61), (4, 60), (16 + 5, 60)] {
        assert_eq!(held(&midi, channel, number), Expressed::REST);
    }
    // One that Keptone does not have.
    for number in [0, 8, 10, 72, 91, 255] {
        assert_eq!(acts(&mut midi, &[wide(0, 0x05, [60, number], 1)]), [], "{number}");
    }
    // Controller 121 puts the pressures to rest, and nothing else of a key's.
    acts(&mut midi, &[wide(0, 0xb5, [121, 0], 0)]);
    expected.express(Expression::Pressure, 0.0);
    assert_eq!(held(&midi, 5, 60), expected);
    midi.reset();
    assert_eq!(held(&midi, 5, 60), Expressed::REST);
}

#[test]
fn the_management_of_a_key_detaches_its_notes_or_puts_it_to_rest() {
    let notes = Notes::on(0, key(60));
    let rest: Vec<Act> = [
        (Expression::Pressure, 0.0),
        (Expression::Brightness, 0.0),
        (Expression::Vibrato, 0.0),
        (Expression::Expression, 0.0),
        (Expression::Modulation, 0.0),
        (Expression::Breath, 0.0),
        (Expression::Tuning, 0.0),
        (Expression::Volume, 1.0),
    ]
    .map(|(expression, value)| express(notes, expression, value))
    .into();
    let detach = Act::Detach { notes };
    for (flags, expected, resets) in [
        (0, vec![], false),
        (2, vec![detach], false),
        (1, rest.clone(), true),
        // First the one and then the other; the flags beside them are reserved.
        (0xff, [vec![detach], rest].concat(), true),
    ] {
        let mut midi = decoder([0; 2]);
        let moved = [
            wide(0, 0x00, [60, 1], 9),
            wide(0, 0x00, [60, 3], 9),
            wide(0, 0x60, [60, 0], 9),
            wide(0, 0x00, [61, 1], 9),
        ];
        acts(&mut midi, &moved);
        let [before, other] = [60, 61].map(|number| held(&midi, 0, number));
        assert_eq!(acts(&mut midi, &[wide(0, 0xf0, [60, flags], 0)]), expected, "{flags}");
        let after = if resets { Expressed::REST } else { before };
        assert_eq!([60, 61].map(|number| held(&midi, 0, number)), [after, other], "{flags}");
        assert_ne!(before, Expressed::REST);
    }
}

#[test]
fn a_zone_s_members_have_their_channels_controllers_alone() {
    let mut midi = decoder([3, 0]);
    let messages = |channel: u8| {
        [
            wide(0, 0xa0 | channel, [60, 0], 9),
            wide(0, 0x60 | channel, [60, 0], 9),
            wide(0, channel, [60, 1], 9),
            wide(0, channel, [60, 3], 9),
            wide(0, 0xf0 | channel, [60, 3], 0),
            wide(0, 0x20 | channel, [0, 7], 48 << 25),
        ]
    };
    // What a channel's keys had before it entered a zone stays with it, but for the pressures,
    // which come to rest as its controllers do, and says nothing there.
    acts(&mut midi, &messages(5)[..4]);
    let mut before = held(&midi, 5, 60);
    before.express(Expression::Pressure, 0.0);
    acts(&mut midi, &[wide(0, 0x20, [0, 6], 7 << 25)]);
    for channel in [2, 5] {
        assert_eq!(acts(&mut midi, &messages(channel)), [], "{channel}");
        let note = Played {
            channel: 0,
            key: key(60),
            id: Some(member(channel)),
            place: 0,
        };
        assert_eq!(midi.held(&note), Expressed::REST, "{channel}");
    }
    acts(&mut midi, &[wide(0, 0x20, [0, 6], 0)]);
    assert_eq!(held(&midi, 5, 60), before);
    // The manager's keys are its own, and so is a pitch that comes with a member's note.
    let mut midi = decoder([3, 0]);
    let own = Notes {
        id: Some(member(0)),
        ..Notes::on(0, key(60))
    };
    let given = acts(&mut midi, &[wide(0, 0x00, [60, 1], u32::MAX)]);
    assert_eq!(given, [express(own, Expression::Modulation, 1.0)]);
    let given = acts(&mut midi, &[wide(0, 0x92, [7, 3], 0x8000_0000 | 72 << 9 | 1 << 8)]);
    let [Act::Starts { pitch }, Act::Event(Kind::NoteOn { channel: 0, id, .. })] = given[..] else {
        panic!("{given:?}");
    };
    assert!(is_pitch(pitch, 72.5) && id == Some(member(2)), "{given:?}");
}

/// A packet of a system-exclusive message: its group, what it is of the message, 0 the whole of
/// it, 1 its first, 2 another and 3 its last, and its bytes.
fn exclusive(group: u8, role: u8, bytes: &[u8]) -> [u32; 4] {
    let mut packet = [0; 8];
    packet[0] = 0x30 | group;
    packet[1] = role << 4 | u8::try_from(bytes.len()).expect("a few bytes");
    packet[2..2 + bytes.len()].copy_from_slice(bytes);
    let (words, _) = packet.as_chunks::<4>();
    [u32::from_be_bytes(words[0]), u32::from_be_bytes(words[1]), 0, 0]
}

/// The packets of a system-exclusive message, from its first byte, 0xF0, to its last, 0xF7.
fn packets(group: u8, message: &[u8]) -> Vec<[u32; 4]> {
    let bytes = &message[1..message.len() - 1];
    let count = bytes.len().div_ceil(6);
    let role = |n: usize| match n {
        0 if count == 1 => 0,
        0 => 1,
        n if n + 1 == count => 3,
        _ => 2,
    };
    bytes
        .chunks(6)
        .enumerate()
        .map(|(n, chunk)| exclusive(group, role(n), chunk))
        .collect()
}

#[test]
fn a_system_exclusive_message_comes_whole_with_its_last_packet() {
    let mut gather = Gather::new(64).expect("the memory");
    let mut take = |packet: [u32; 4]| gather.take(packet).map(|(group, bytes)| (group, bytes.to_vec()));
    // In one packet, with no byte, and in several, of which one has none.
    assert_eq!(take(exclusive(3, 0, &[1, 2])), Some((3, vec![0xf0, 1, 2, 0xf7])));
    assert_eq!(take(exclusive(3, 0, &[])), Some((3, vec![0xf0, 0xf7])));
    assert_eq!(take(exclusive(0, 1, &[1, 2, 3, 4, 5, 6])), None);
    assert_eq!(take(exclusive(0, 2, &[])), None);
    // Other groups' come between, and messages of none, and a real-time one.
    assert_eq!(take(exclusive(1, 1, &[9])), None);
    assert_eq!(take([0x0010_0000, 0, 0, 0]), None);
    assert_eq!(take([0xf000_0000, 0, 0, 0]), None);
    assert_eq!(take([0x10f8_0000, 0, 0, 0]), None);
    assert_eq!(take([0x2190_3c40, 0, 0, 0]), None);
    assert_eq!(
        take(exclusive(0, 3, &[7])),
        Some((0, vec![0xf0, 1, 2, 3, 4, 5, 6, 7, 0xf7]))
    );
    // The second group's ended with the note between: what comes of it after says nothing.
    assert_eq!(take(exclusive(1, 3, &[8])), None);
    // Any other message of its group ends one, and so does another's beginning.
    for between in [
        0x2090_3c40,
        0x4090_3c00,
        0x10f2_0000,
        0x5000_0000,
        0xd000_0000,
        0x3070_0000,
    ] {
        assert_eq!(take(exclusive(0, 1, &[1])), None);
        assert_eq!(take([between, 0, 0, 0]), None);
        assert_eq!(take(exclusive(0, 3, &[2])), None, "{between:x}");
    }
    assert_eq!(take(exclusive(0, 1, &[1])), None);
    assert_eq!(take(exclusive(0, 1, &[2])), None);
    assert_eq!(take(exclusive(0, 3, &[3])), Some((0, vec![0xf0, 2, 3, 0xf7])));
    // One that says that it holds more than it can.
    assert_eq!(take([0x3007_0102, 0x0304_0506, 0x0700_0000, 0]), None);
    assert_eq!(gather.lost(), 0);
}

#[test]
fn a_message_that_comes_without_its_ends_is_given_with_them() {
    let mut gather = Gather::new(100).expect("the memory");
    let whole = [0xf0, 0x43, 0x10, 0x01, 0x11, 65, 0xf7];
    // One that has them is given as it is, and one that lacks them with them, of any length.
    let given = gather.whole(3, &whole).expect("a message");
    assert!(core::ptr::eq(given, &raw const whole[..]));
    for length in [0, 1, 5, 98] {
        let bytes: Vec<u8> = (0..length).collect();
        let expected = [&[0xf0], &bytes[..], &[0xf7]].concat();
        assert_eq!(gather.whole(3, &bytes), Some(&expected[..]), "{length}");
    }
    assert_eq!(gather.whole(3, &[1; 99]), None);
    assert_eq!(gather.lost(), 1);
    // The packets of another group go on about it, and those of its own have been ended by it.
    let long = [0xf0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xf7];
    let (one, other) = (packets(1, &long), packets(2, &long));
    for first in [one[0], other[0]] {
        assert_eq!(gather.take(first), None);
    }
    assert_eq!(gather.whole(2, &whole[1..6]), Some(&whole[..]));
    assert_eq!(gather.take(one[1]), Some((1, &long[..])));
    assert_eq!(gather.take(other[1]), None);
    // Two of them, one after the other, leave no more than the last, nor do the packets that they end.
    for _ in 0..100 {
        assert_eq!(gather.whole(5, &whole[1..6]), Some(&whole[..]));
        assert_eq!(gather.take(packets(5, &long)[0]), None);
    }
    // One that has been given is over, whatever its group's packets say after one of another group.
    assert_eq!(gather.whole(5, &whole[1..6]), Some(&whole[..]));
    assert_eq!(gather.whole(6, &whole[1..6]), Some(&whole[..]));
    assert_eq!(gather.take(other[1]), None);
    assert_eq!(gather.take(packets(5, &long)[1]), None);
    assert_eq!(gather.lost(), 1);
}

#[test]
fn a_message_too_long_for_the_room_is_lost_whole() {
    let mut gather = Gather::new(80).expect("the memory");
    let long: Vec<u8> = [0xf0].into_iter().chain(0..79).chain([0xf7]).collect();
    // Eighty bytes have room, and one more none; and a message of another group takes its share.
    for (message, room) in [([&long[..79], &[0xf7]].concat(), true), (long.clone(), false)] {
        let before = gather.lost();
        let given: Vec<Vec<u8>> = packets(0, &message)
            .into_iter()
            .filter_map(|packet| gather.take(packet).map(|(_, bytes)| bytes.to_vec()))
            .collect();
        assert_eq!(given, if room { vec![message] } else { vec![] });
        assert_eq!(gather.lost() - before, u64::from(!room));
    }
    assert_eq!(gather.take(exclusive(1, 1, &[1, 2, 3, 4])), None);
    let short = [&long[..75], &[0xf7]].concat();
    assert!(
        packets(0, &short)
            .into_iter()
            .all(|packet| gather.take(packet).is_none())
    );
    assert_eq!(gather.lost(), 2);
    // The other's goes on.
    let ended = gather.take(exclusive(1, 3, &[5]));
    assert_eq!(ended, Some((1, &[0xf0, 1, 2, 3, 4, 5, 0xf7][..])));
    gather.take(exclusive(1, 1, &[1]));
    gather.reset();
    assert_eq!(gather.take(exclusive(1, 3, &[2])), None);
    // A request has room whatever is asked for.
    let mut least = Gather::new(0).expect("the memory");
    let request = [0xf0, 0x43, 0x20, 0x7e, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0xf7];
    let given = packets(0, &request)
        .into_iter()
        .filter_map(|packet| least.take(packet).map(|(_, bytes)| bytes.to_vec()));
    assert_eq!(given.collect::<Vec<_>>(), [request.to_vec()]);
}

/// What the processor says, of which these tests ask for the notes' ends and the values.
#[derive(Debug, Default, PartialEq)]
struct Said {
    ended: Vec<Played>,
    set: Vec<(String, f64)>,
    renewed: usize,
}

impl Output for Said {
    fn ended(&mut self, _: u32, note: &Played) {
        self.ended.push(*note);
    }

    fn set(&mut self, _: u32, parameter: Parameter, value: f64) {
        self.set.push((parameter.name(), value));
    }

    fn renewed(&mut self, _: u32, _: usize) {
        self.renewed += 1;
    }

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {
        panic!("a processor sends none");
    }
}

/// A number of a scale.
fn level<const MAX: u8>(value: f64) -> Level<MAX> {
    Level::new(value).expect("a finite number")
}

/// A part of two operators whose second one moves the sound of the first and whose controllers
/// each move something: the four of them the pitch, by a vibrato and a bias of the levels.
fn part() -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.operators[1].output_level = level(70.0);
    voice.operators[0].break_point = level(45.0);
    voice.operators[0].right_depth = level(60.0);
    for operator in &mut voice.operators {
        operator.amplitude_sensitivity = level(3.0);
        operator.envelope.rates[3] = level(90.0);
    }
    voice.lfo.pitch_depth = level(0.0);
    voice.pitch_sensitivity = level(7.0);
    for (range, assign) in [
        (60.0, "modulation_wheel"),
        (70.0, "foot_controller"),
        (80.0, "breath_controller"),
        (90.0, "aftertouch"),
    ] {
        for (name, value) in [("range", range), ("assign.pitch", 1.0), ("assign.amplitude", 1.0)] {
            let name = format!("function.{assign}.{name}");
            let parameter = PartParameter::of_name(&name).expect("a parameter");
            assert!(part.set_value(parameter, value), "{name}");
        }
    }
    part
}

/// A processor of one part under changes of the settings.
fn processor(part: &Part, changes: &[(&str, Value)]) -> Processor {
    let mut settings = Settings::new();
    for &(name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    let mut state = State::new();
    state.parts_mut()[0] = part.clone();
    Processor::new(&settings, RATE, Values::of(&state), None).expect("a processor")
}

/// What a processor renders of messages, each at its sample, in blocks of 100.
fn render(processor: &mut Processor, messages: &[(u32, Message<'_>)], samples: usize) -> (Vec<f64>, Said) {
    let (mut out, mut said) = (vec![0.0; samples], Said::default());
    for (n, left) in out.chunks_mut(100).enumerate() {
        let from = u32::try_from(100 * n).expect("a short render");
        let within: Vec<(u32, Message<'_>)> = messages
            .iter()
            .filter(|(at, _)| (from..from + 100).contains(at))
            .map(|&(at, message)| (at - from, message))
            .collect();
        let mut right = vec![0.0; left.len()];
        processor.process(&within.as_slice(), &mut said, &mut [left, &mut right]);
    }
    (out, said)
}

/// A packet of a channel's message in the first group.
fn packet(status: u8, index: [u8; 2], data: u32) -> Message<'static> {
    let [head, data] = wide(0, status, index, data);
    Message::Packet([head, data, 0, 0])
}

/// A pitch as a per-note controller gives it, in whole semitones and quarters of one.
const fn semitones(whole: u32, quarters: u32) -> u32 {
    whole << 25 | quarters << 23
}

#[test]
fn a_note_by_packets_is_the_note_of_its_pitch() {
    // The notes of keys 64 and 67, with the same expressions, by numbers that say nothing:
    // one's pitch comes with its start and the other's before it.
    let part = part();
    let strong = 0xffff_0000;
    let packets = [
        (100, packet(0x90, [3, 3], strong | 64 << 9)),
        (400, packet(0x00, [90, 3], semitones(67, 0))),
        (400, packet(0x00, [90, 74], u32::MAX)),
        (500, packet(0x90, [90, 0], strong)),
        // Each expression, of the one and of the other.
        (900, packet(0xa0, [3, 0], u32::MAX)),
        (1000, packet(0x00, [90, 77], u32::MAX)),
        (1100, packet(0x00, [90, 11], u32::MAX)),
        (1200, packet(0x00, [3, 7], u32::MAX)),
        (1300, packet(0x60, [3, 0], 0)),
        // The first moves on to another pitch, its bend with it.
        (1500, packet(0x00, [3, 3], semitones(60, 1))),
        (1800, packet(0x80, [90, 0], 0)),
        (2200, packet(0x80, [3, 0], 0)),
    ];
    let of = |id: u32| Notes {
        id: Some(u64::from(id)),
        ..Notes::ALL
    };
    let on = |number, id| Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 127.0,
        id: Some(id),
        tuning: 0.0,
    };
    let moved = |id, expression, value| Message::Expression {
        notes: of(id),
        expression,
        value,
    };
    let expected = [
        (100, on(64, 1)),
        (500, on(67, 2)),
        (500, moved(2, Expression::Brightness, 1.0)),
        (900, moved(1, Expression::Pressure, 1.0)),
        (1000, moved(2, Expression::Vibrato, 1.0)),
        (1100, moved(2, Expression::Expression, 1.0)),
        (1300, moved(1, Expression::Tuning, -48.0)),
        (1500, moved(1, Expression::Tuning, -48.0 + 60.25 - 64.0)),
        (1800, Message::NoteOff(of(2))),
        (2200, Message::NoteOff(of(1))),
    ];
    for scaling in 0..3 {
        let changes = [("scaling.key", Value::Choice(scaling))];
        let (given, said) = render(&mut processor(&part, &changes), &packets, 9000);
        let (expected, other) = render(&mut processor(&part, &changes), &expected, 9000);
        for (n, (a, b)) in given.iter().zip(&expected).enumerate() {
            assert!((a - b).abs() <= BETWEEN, "scaling {scaling}, sample {n}: {a}, not {b}");
        }
        assert!(expected.iter().any(|sample| sample.abs() > 0.1));
        // Each ends by the number that names it.
        let numbers = |said: &Said| -> Vec<u8> { said.ended.iter().map(|note| note.key.get()).collect() };
        assert_eq!((numbers(&said), numbers(&other)), (vec![90, 3], vec![67, 64]));
    }
}

#[test]
fn a_detached_note_keeps_what_it_has() {
    // Two notes by one number, the first in its release as the second begins: detached, it
    // keeps its bend, and the second's moves the second alone.
    let part = part();
    let messages = |flags: u8| {
        [
            (100, packet(0x60, [60, 0], 0xa000_0000)),
            (100, packet(0x90, [60, 0], 0xffff_0000)),
            (600, packet(0x80, [60, 0], 0)),
            (700, packet(0xf0, [60, flags], 0)),
            (700, packet(0x90, [60, 0], 0xffff_0000)),
            (900, packet(0x60, [60, 0], 0x7000_0000)),
            // The pitch of the number's notes, beside their bend.
            (1300, packet(0x00, [60, 3], semitones(62, 0))),
        ]
    };
    let of = |id: u32| Notes {
        id: Some(u64::from(id)),
        ..Notes::ALL
    };
    let on = |id| Message::NoteOn {
        channel: 0,
        key: key(60),
        velocity: 127.0,
        id: Some(id),
        tuning: 0.0,
    };
    let bent = |id, keys| Message::Expression {
        notes: of(id),
        expression: Expression::Tuning,
        value: keys,
    };
    // 48 semitones over a quarter of the way up, of 2³¹ − 1 steps, and an eighth down.
    let up = 48.0 * f64::from(0x2000_0000_u32) / f64::from(0x7fff_ffff_u32);
    let down = -6.0;
    let starts = [
        (100, on(1)),
        (100, bent(1, up)),
        (600, Message::NoteOff(of(1))),
        (700, on(2)),
    ];
    // What the management says of the one that sounds and of the one to come.
    for (flags, first, second) in [
        (
            0,
            vec![(900, bent(1, down)), (1300, bent(1, 2.0 + down))],
            vec![(700, bent(2, up))],
        ),
        (
            1,
            vec![(700, bent(1, 0.0)), (900, bent(1, down)), (1300, bent(1, 2.0 + down))],
            vec![],
        ),
        (2, vec![], vec![(700, bent(2, up))]),
        (3, vec![], vec![]),
    ] {
        let last = vec![(900, bent(2, down)), (1300, bent(2, 2.0 + down))];
        let mut others = [starts.to_vec(), first, second, last].concat();
        others.sort_by_key(|&(at, _)| at);
        let (given, _) = render(&mut processor(&part, &[]), &messages(flags), 3000);
        let (expected, _) = render(&mut processor(&part, &[]), &others, 3000);
        for (n, (a, b)) in given.iter().zip(&expected).enumerate() {
            assert!((a - b).abs() <= BETWEEN, "flags {flags}, sample {n}: {a}, not {b}");
        }
    }
}

#[test]
fn a_mono_part_goes_back_to_a_key_s_own() {
    // A key pressed, moved and held in silence while another sounds, moved once more, and
    // sounding again as the other comes up: at its own pitch and pressure as they are by then.
    let mut part = part();
    part.function.polyphony = Polyphony::Mono;
    let strong = 0xffff_0000;
    let packets = [
        // The higher of the two has the lower number.
        (100, packet(0x90, [90, 3], strong | 62 << 9)),
        (300, packet(0x90, [10, 3], strong | 67 << 9)),
        (500, packet(0xa0, [90, 0], u32::MAX)),
        (600, packet(0x00, [90, 3], semitones(61, 0))),
        (900, packet(0x80, [10, 0], 0)),
        (1500, packet(0x80, [90, 0], 0)),
    ];
    let of = |id: u32| Notes {
        id: Some(u64::from(id)),
        ..Notes::ALL
    };
    let on = |number, id| Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 127.0,
        id: Some(id),
        tuning: 0.0,
    };
    let expected = [
        (100, on(62, 1)),
        (300, on(67, 2)),
        (
            500,
            Message::Expression {
                notes: of(1),
                expression: Expression::Pressure,
                value: 1.0,
            },
        ),
        (
            600,
            Message::Expression {
                notes: of(1),
                expression: Expression::Tuning,
                value: -1.0,
            },
        ),
        (900, Message::NoteOff(of(2))),
        (1500, Message::NoteOff(of(1))),
    ];
    let (given, _) = render(&mut processor(&part, &[]), &packets, 3000);
    let (other, _) = render(&mut processor(&part, &[]), &expected, 3000);
    for (n, (a, b)) in given.iter().zip(&other).enumerate() {
        assert!((a - b).abs() <= BETWEEN, "sample {n}: {a}, not {b}");
    }
    // And MIDI 1.0's pressure of a key is kept for its note as MIDI 2.0's is.
    let narrow = |bytes| Message::Midi { group: 0, bytes };
    let keys = [
        [0x90, 62, 127],
        [0x90, 67, 127],
        [0xa0, 62, 127],
        [0x80, 67, 0],
        [0x80, 62, 0],
    ];
    let messages: Vec<(u32, Message<'_>)> = [100, 300, 500, 900, 1500].into_iter().zip(keys.map(narrow)).collect();
    let still: Vec<(u32, Message<'_>)> = expected.iter().filter(|(at, _)| *at != 600).copied().collect();
    let (given, _) = render(&mut processor(&part, &[]), &messages, 3000);
    let (other, _) = render(&mut processor(&part, &[]), &still, 3000);
    for (n, (a, b)) in given.iter().zip(&other).enumerate() {
        assert!((a - b).abs() <= BETWEEN, "sample {n}: {a}, not {b}");
    }
}

#[test]
fn a_dump_in_packets_acts_with_its_last() {
    let mut other = Voice::init();
    other.operators[0].output_level = level(80.0);
    other.operators[1].output_level = level(80.0);
    let (dump, _) = syx::write_voice(&other, Channel::new(0).expect("a channel"), Export::default());
    // The packets three samples apart from sample 1000 on, between which other groups' come and
    // a real-time message of its own.
    let mut parts: Vec<(u32, Message<'_>)> = Vec::new();
    let mut at = 1000;
    for packet in packets(0, &dump) {
        parts.push((at, Message::Packet(packet)));
        parts.push((at + 1, Message::Packet([0x10fe_0000, 0, 0, 0])));
        parts.push((at + 1, Message::Packet([0x21b0_0340, 0, 0, 0])));
        at += 3;
    }
    let last = at - 3;
    let on = packet(0x90, [60, 0], 0xffff_0000);
    let messages: Vec<(u32, Message<'_>)> = [(10, on)].into_iter().chain(parts).collect();
    let whole = [(10, on), (last, Message::Sysex { group: 0, bytes: &dump })];
    let start = Part::initial(true);
    let (given, said) = render(&mut processor(&start, &[]), &messages, 4000);
    let (expected, other) = render(&mut processor(&start, &[]), &whole, 4000);
    assert_eq!(said, other);
    assert_eq!(said.renewed, 1);
    for (n, (a, b)) in given.iter().zip(&expected).enumerate() {
        assert!((a - b).abs() <= BETWEEN, "sample {n}: {a}, not {b}");
    }
    // One that has begun goes on through a block of no samples, a reset ends it, and it ends
    // unread where another message of its group comes between.
    let halves = {
        let packets = packets(0, &dump);
        let (first, second) = packets.split_at(packets.len() / 2);
        [first.to_vec(), second.to_vec()]
    };
    let block = |packets: &[[u32; 4]]| -> Vec<(u32, Message<'static>)> {
        packets.iter().map(|&packet| (0, Message::Packet(packet))).collect()
    };
    for (between, renewed) in [(None, 1), (Some(false), 0), (Some(true), 0)] {
        let mut processor = processor(&start, &[]);
        let mut said = Said::default();
        processor.process(&block(&halves[0]).as_slice(), &mut said, &mut [&mut [], &mut []]);
        match between {
            Some(true) => processor.reset(),
            Some(false) => {
                let _ = render(&mut processor, &[(0, on)], 100);
            }
            None => {}
        }
        let (_, said) = render(&mut processor, &block(&halves[1]), 100);
        assert_eq!(said.renewed, renewed, "{between:?}");
    }
}

#[test]
fn a_note_s_start_gives_its_pitch_before_its_number_s() {
    // A number that has had a pitch, a note of it that begins with another, and one that begins
    // without.
    let part = part();
    let strong = 0xffff_0000;
    let packets = [
        (100, packet(0x00, [90, 3], semitones(67, 0))),
        (200, packet(0x90, [90, 3], strong | 60 << 9)),
        (900, packet(0x80, [90, 0], 0)),
        (1000, packet(0x90, [90, 0], strong)),
    ];
    let on = |number, id| Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 127.0,
        id: Some(id),
        tuning: 0.0,
    };
    let off = Message::NoteOff(Notes {
        id: Some(1),
        ..Notes::ALL
    });
    let expected = [(200, on(60, 1)), (900, off), (1000, on(67, 2))];
    let [given, expected] =
        [&packets[..], &expected].map(|messages| render(&mut processor(&part, &[]), messages, 4000).0);
    for (n, (a, b)) in given.iter().zip(&expected).enumerate() {
        assert!((a - b).abs() <= BETWEEN, "sample {n}: {a}, not {b}");
    }
}

#[test]
fn a_note_s_modulation_and_breath_are_its_wheel_s_and_its_breath_controller_s() {
    // By the note's registered controllers 1 and 2, as by expressions that move the two.
    let part = part();
    let packets = [
        (100, packet(0x90, [60, 0], 0xffff_0000)),
        (500, packet(0x00, [60, 1], 1 << 31)),
        (900, packet(0x00, [60, 2], u32::MAX)),
        (1300, packet(0x00, [60, 1], 0)),
    ];
    let of = Notes {
        id: Some(1),
        ..Notes::ALL
    };
    let moved = |expression, value| Message::Expression {
        notes: of,
        expression,
        value,
    };
    let half = f64::from(1_u32 << 31) / f64::from(u32::MAX);
    let expected = [
        (
            100,
            Message::NoteOn {
                channel: 0,
                key: key(60),
                velocity: 127.0,
                id: Some(1),
                tuning: 0.0,
            },
        ),
        (500, moved(Expression::Pressure, half)),
        (900, moved(Expression::Brightness, 1.0)),
        (1300, moved(Expression::Pressure, 0.0)),
    ];
    let by_expressions = [
        ("expression.pressure", Value::Choice(1)),
        ("expression.brightness", Value::Choice(3)),
    ];
    let (given, _) = render(&mut processor(&part, &[]), &packets, 3000);
    let (expected, _) = render(&mut processor(&part, &by_expressions), &expected, 3000);
    for (n, (a, b)) in given.iter().zip(&expected).enumerate() {
        assert!((a - b).abs() <= BETWEEN, "sample {n}: {a}, not {b}");
    }
}

#[test]
fn a_value_set_before_a_packet_s_note_is_the_note_s() {
    // The note takes what its velocity makes of its level at once, and not by a ramp from it.
    let name = "voice.op1.velocity_sensitivity";
    let sensitivity = PartParameter::of_name(name).expect("a parameter");
    let set = Message::Set {
        parameter: Parameter::Part(0, sensitivity),
        value: 7.0,
    };
    let notes = [
        packet(0x90, [60, 0], 0x4000_0000),
        Message::Packet([0x2090_3c20, 0, 0, 0]),
    ];
    // 2¹⁴ of 65 535 for a velocity, and 32 of 127.
    let expected = [127.0 * 16_384.0 / 65_535.0, 32.0].map(|velocity| Message::NoteOn {
        channel: 0,
        key: key(60),
        velocity,
        id: None,
        tuning: 0.0,
    });
    let part = Part::initial(true);
    for (note, expected) in notes.into_iter().zip(expected) {
        let [given, other] =
            [note, expected].map(|note| render(&mut processor(&part, &[]), &[(100, set), (100, note)], 1000).0);
        for (n, (a, b)) in given.iter().zip(&other).enumerate() {
            assert!((a - b).abs() <= BETWEEN, "sample {n}: {a}, not {b}");
        }
    }
}

#[test]
fn packets_of_midi_1_0_are_its_messages() {
    // Beside what changes a value before a note at one sample, which the note then plays.
    let messages = [
        (100, [0xb0, 7, 100]),
        (100, [0xb0, 101, 0]),
        (100, [0xb0, 100, 0]),
        (100, [0xb0, 6, 12]),
        (100, [0xe0, 0, 127]),
        (100, [0x90, 57, 90]),
        (700, [0xb0, 1, 127]),
        (1200, [0x80, 57, 0]),
    ];
    // In the group whose channels the part takes, and in another.
    let mut part = part();
    (part.omni, part.group) = (false, Index::new(3).expect("a group"));
    for group in [3_u8, 0] {
        let narrow: Vec<(u32, Message<'_>)> = messages
            .iter()
            .map(|&(at, bytes)| (at, Message::Midi { group, bytes }))
            .collect();
        let packets: Vec<(u32, Message<'_>)> = messages
            .iter()
            .map(|&(at, [status, first, second])| {
                let head = u32::from_be_bytes([0x20 | group, status, first, second]);
                (at, Message::Packet([head, 0, 0, 0]))
            })
            .collect();
        let [given, expected] = [&packets, &narrow].map(|messages| render(&mut processor(&part, &[]), messages, 3000));
        assert_eq!(given.1, expected.1);
        assert_eq!(expected.0.iter().any(|sample| sample.abs() > 0.1), group == 3);
        for (n, (a, b)) in given.0.iter().zip(&expected.0).enumerate() {
            assert!((a - b).abs() <= BETWEEN, "group {group}, sample {n}: {a}, not {b}");
        }
    }
}

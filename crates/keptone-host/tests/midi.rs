// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! MIDI 1.0 and MPE (docs/DESIGN.md §7.5): what each message does, against the standards' own
//! words; and the zones of MPE's examples, and what a member channel gives its notes; and the
//! same messages as positions in binary64.

use keptone_engine::control::bend_position;
use keptone_engine::engine::{Controller, Key, Kind, Notes};
use keptone_host::io::{Expression, Moved};
use keptone_host::midi::{Act, Expressions, Midi, Touch};
use keptone_math::MinMax;
use keptone_model::id::PartParameter;

/// What the expressions move by default.
const DEFAULT: Expressions = Expressions {
    pressure: Some(Controller::Aftertouch),
    brightness: Some(Controller::Foot),
};

/// A decoder that no message has reached, its first group's zones of so many members.
fn decoder(expressions: Expressions, members: [u64; 2]) -> Midi {
    Midi::new(expressions, members).expect("the memory")
}

/// The pressure of notes by their keys.
const fn pressure(notes: Notes, value: f64) -> Act {
    Act::Express {
        notes,
        expression: Expression::Pressure,
        value,
    }
}

/// The identifier of the notes of a zone's channel.
fn member(channel: u8) -> u64 {
    (1 << 32) + u64::from(channel)
}

/// What messages of the first group do.
fn acts(midi: &mut Midi, messages: &[[u8; 3]]) -> Vec<Act> {
    let mut acts = Vec::new();
    for &message in messages {
        midi.take(0, message, &mut |act| acts.push(act));
    }
    acts
}

/// A parameter of the parts that receive a channel.
fn set(channel: u8, parameter: PartParameter, value: f64) -> Act {
    Act::Set {
        channel,
        own: false,
        parameter,
        value,
    }
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// The messages that give a zone so many members, on the channel of its manager.
fn configuration(channel: u8, members: u8) -> [[u8; 3]; 3] {
    [[101, 0], [100, 6], [6, members]].map(|[number, value]| [0xb0 | channel, number, value])
}

#[test]
fn notes_are_their_channel_s() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    let on = |channel: u8, velocity: f64| {
        Act::Event(Kind::NoteOn {
            channel,
            key: key(60),
            velocity,
            id: None,
        })
    };
    let off = |channel: u8| {
        Act::Event(Kind::NoteOff {
            notes: Notes::on(channel, key(60)),
        })
    };
    assert_eq!(acts(&mut midi, &[[0x93, 60, 100]]), [on(3, 100.0)]);
    // A velocity of 0 is a release, whose own velocity says nothing.
    assert_eq!(acts(&mut midi, &[[0x93, 60, 0], [0x83, 60, 90]]), [off(3), off(3)]);
    // Each group has channels of its own.
    let mut taken = Vec::new();
    midi.take(2, [0x93, 60, 1], &mut |act| taken.push(act));
    assert_eq!(taken, [on(2 * 16 + 3, 1.0)]);
    let pressed = pressure(Notes::on(3, key(60)), 1.0);
    assert_eq!(acts(&mut midi, &[[0xa3, 60, 127]]), [pressed]);
}

#[test]
fn controllers_move_the_parts_of_their_channel() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    for (number, parameter, scale) in [
        (1, PartParameter::MODULATION_WHEEL, 1.0),
        (2, PartParameter::BREATH_CONTROLLER, 1.0),
        (4, PartParameter::FOOT_CONTROLLER, 1.0),
        (5, PartParameter::PORTAMENTO_TIME, 99.0),
        (7, PartParameter::VOLUME, 1.0),
        (11, PartParameter::EXPRESSION, 1.0),
    ] {
        // A first byte sets the second to 0; the second refines it, up to the far end.
        for (first, second, steps) in [
            (0, 0, 0.0),
            (64, 32, 64.25),
            (100, 127, 100.0 + 127.0 / 128.0),
            (127, 127, 127.0),
        ] {
            let given = acts(&mut midi, &[[0xb5, number, first], [0xb5, number + 32, second]]);
            let [
                Act::Set { value: coarse, .. },
                Act::Set {
                    channel: 5,
                    own: false,
                    parameter: moved,
                    value: fine,
                },
            ] = given[..]
            else {
                panic!("{number}: {given:?}");
            };
            assert_eq!(moved, parameter);
            for (value, steps) in [(coarse, f64::from(first)), (fine, steps)] {
                assert!(
                    (value - scale * steps / 127.0).abs() <= 2.0 * f64::EPSILON * scale,
                    "{number}: {value}"
                );
            }
        }
        // Another channel has a first byte of its own.
        acts(&mut midi, &[[0xb6, number, 1]]);
        assert_eq!(acts(&mut midi, &[[0xb5, number + 32, 0]]), [set(5, parameter, scale)]);
    }
    for (number, parameter) in [(64, PartParameter::SUSTAIN), (65, PartParameter::PORTAMENTO)] {
        for (value, on) in [(0, 0.0), (63, 0.0), (64, 1.0), (127, 1.0)] {
            assert_eq!(acts(&mut midi, &[[0xb0, number, value]]), [set(0, parameter, on)]);
        }
    }
    assert_eq!(
        acts(&mut midi, &[[0xd1, 127, 0xff]]),
        [set(1, PartParameter::AFTERTOUCH, 1.0)]
    );
    for (first, second, position) in [(0, 0, -1.0), (0, 64, 0.0), (127, 127, 1.0), (1, 64, 1.0 / 8191.0)] {
        assert_eq!(
            acts(&mut midi, &[[0xe0, first, second]]),
            [set(0, PartParameter::BEND, position)]
        );
    }
    // What names nothing that Keptone has, and what is no message of a channel's.
    let nothing: Vec<[u8; 3]> = (0..128)
        .filter(|number| {
            !matches!(
                number,
                1 | 2 | 4 | 5 | 7 | 11 | 33 | 34 | 36 | 37 | 39 | 43 | 64 | 65 | 120 | 121 | 123..=127
            )
        })
        .map(|number| [0xb0, number, 100])
        .chain([
            [0xf0, 0x43, 0],
            [0xf8, 0, 0],
            [0x60, 1, 1],
            [0x90, 200, 1],
            [0x90, 60, 200],
            [0xb0, 1, 0x80],
        ])
        .collect();
    assert_eq!(acts(&mut midi, &nothing), []);
}

#[test]
fn a_program_is_one_of_its_bank() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    let program = |channel, place| Act::Program { channel, place };
    assert_eq!(acts(&mut midi, &[[0xc2, 5, 0]]), [program(2, 5)]);
    // A bank's selection changes nothing by itself; its first byte sets its second to 0.
    let bank = [[0xb2, 0, 1], [0xb2, 32, 3], [0xc2, 127, 0x90]];
    assert_eq!(acts(&mut midi, &bank), [program(2, (128 + 3) * 128 + 127)]);
    assert_eq!(acts(&mut midi, &[[0xb2, 0, 2], [0xc2, 0, 0]]), [program(2, 256 * 128)]);
    assert_eq!(acts(&mut midi, &[[0xc3, 9, 0]]), [program(3, 9)]);
}

#[test]
fn modes_release_the_notes_and_set_the_parts_of_the_channel_s_own() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    let notes = Notes {
        channel: Some(4),
        ..Notes::ALL
    };
    let released = Act::Event(Kind::NoteOff { notes });
    let own = |parameter, value| Act::Set {
        channel: 4,
        own: true,
        parameter,
        value,
    };
    assert_eq!(acts(&mut midi, &[[0xb4, 120, 0]]), [Act::Event(Kind::Choke { notes })]);
    assert_eq!(acts(&mut midi, &[[0xb4, 123, 0]]), [released]);
    for (number, parameter, value) in [
        (124, PartParameter::OMNI, 0.0),
        (125, PartParameter::OMNI, 1.0),
        (126, PartParameter::POLYPHONY, 1.0),
        (127, PartParameter::POLYPHONY, 0.0),
    ] {
        assert_eq!(acts(&mut midi, &[[0xb4, number, 1]]), [released, own(parameter, value)]);
    }
    // Every controller at rest but the volume, whose second byte refines what it was, and the
    // bank; and no registered parameter is selected any more.
    acts(
        &mut midi,
        &[
            [0xb4, 7, 100],
            [0xb4, 1, 50],
            [0xb4, 11, 10],
            [0xb4, 0, 3],
            [0xb4, 101, 0],
            [0xb4, 100, 0],
        ],
    );
    let rest = acts(&mut midi, &[[0xb4, 121, 0]]);
    let mut expected: Vec<Act> = [
        (PartParameter::MODULATION_WHEEL, 0.0),
        (PartParameter::BREATH_CONTROLLER, 0.0),
        (PartParameter::FOOT_CONTROLLER, 0.0),
        (PartParameter::EXPRESSION, 1.0),
        (PartParameter::SUSTAIN, 0.0),
        (PartParameter::PORTAMENTO, 0.0),
        (PartParameter::AFTERTOUCH, 0.0),
        (PartParameter::BEND, 0.0),
    ]
    .map(|(parameter, value)| set(4, parameter, value))
    .into();
    expected.push(pressure(notes, 0.0));
    assert_eq!(rest, expected);
    let after = [[0xb4, 39, 0], [0xb4, 33, 0], [0xb4, 43, 9], [0xb4, 6, 12], [0xc4, 0, 0]];
    let expected = [
        set(4, PartParameter::VOLUME, 100.0 / 127.0),
        set(4, PartParameter::MODULATION_WHEEL, 0.0),
        set(4, PartParameter::EXPRESSION, 1.0),
        Act::Program {
            channel: 4,
            place: 3 * 128 * 128,
        },
    ];
    assert_eq!(acts(&mut midi, &after), expected);
    // A channel that no message has reached rests alike.
    let mut midi = decoder(DEFAULT, [0; 2]);
    let rest = acts(&mut midi, &[[0xb0, 39, 9], [0xb0, 43, 9], [0xb0, 33, 0]]);
    let [volume, expression, wheel] = [
        (PartParameter::VOLUME, 1.0),
        (PartParameter::EXPRESSION, 1.0),
        (PartParameter::MODULATION_WHEEL, 0.0),
    ]
    .map(|(parameter, value)| set(0, parameter, value));
    assert_eq!(rest, [volume, expression, wheel]);
}

#[test]
fn the_bend_s_range_is_a_registered_parameter() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    let range = |value| set(0, PartParameter::PITCH_BEND_RANGE, value);
    let select = [[0xb0, 101, 0], [0xb0, 100, 0]];
    assert_eq!(acts(&mut midi, &select), []);
    assert_eq!(
        acts(&mut midi, &[[0xb0, 6, 7], [0xb0, 38, 50], [0xb0, 6, 12]]),
        [range(7.0), range(7.5), range(12.0)]
    );
    // Another registered parameter, none and one that is not registered take the data, and
    // the range keeps what it had.
    for other in [
        [[0xb0, 101, 0], [0xb0, 100, 5]],
        [[0xb0, 101, 127], [0xb0, 100, 127]],
        [[0xb0, 99, 0], [0xb0, 98, 0]],
    ] {
        assert_eq!(acts(&mut midi, &select), []);
        assert_eq!(acts(&mut midi, &other), []);
        assert_eq!(acts(&mut midi, &[[0xb0, 6, 7], [0xb0, 38, 50]]), [], "{other:?}");
        assert_eq!(acts(&mut midi, &select), []);
        assert_eq!(acts(&mut midi, &[[0xb0, 38, 25]]), [range(12.25)], "{other:?}");
    }
    // Each channel has one of its own, two semitones at first.
    let second = [[0xb1, 101, 0], [0xb1, 100, 0], [0xb1, 38, 50]];
    assert_eq!(acts(&mut midi, &second), [set(1, PartParameter::PITCH_BEND_RANGE, 2.5)]);
}

/// The manager's channel of each of a group's channels, itself where it is of no zone, and
/// whether its notes are a zone's.
fn managers(midi: &mut Midi) -> Vec<(u8, bool)> {
    (0..16)
        .map(|channel| match acts(midi, &[[0x90 | channel, 60, 1]])[..] {
            [
                Act::Event(Kind::NoteOn {
                    channel: address, id, ..
                }),
            ] => {
                assert!(id.is_none() || id == Some(member(channel)));
                (address, id.is_some())
            }
            ref other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn zones_are_those_of_the_standard_s_examples() {
    // M1-100-UM, appendix B: each step's channel and members, and then the channels of the
    // lower zone, its manager's among them, and of the upper.
    let steps: [&[(u8, u8)]; 7] = [
        &[(0, 15)],
        &[(0, 7), (15, 0)],
        &[(0, 7), (15, 7)],
        &[(15, 15)],
        &[(0, 7), (15, 11)],
        &[(0, 7), (15, 14)],
        // The last message takes the channels back, and a zone of no member is none.
        &[(15, 15), (0, 3), (0, 0)],
    ];
    let zones: [(std::ops::Range<u8>, std::ops::Range<u8>); 7] = [
        (0..16, 16..16),
        (0..8, 16..16),
        (0..8, 8..16),
        (0..0, 0..16),
        (0..4, 4..16),
        (0..0, 1..16),
        (0..0, 4..16),
    ];
    for (steps, (lower, upper)) in steps.iter().zip(zones) {
        let mut midi = decoder(DEFAULT, [0; 2]);
        for &(channel, members) in *steps {
            acts(&mut midi, &configuration(channel, members));
        }
        let expected: Vec<(u8, bool)> = (0..16)
            .map(|channel| {
                if lower.contains(&channel) {
                    (0, true)
                } else if upper.contains(&channel) {
                    (15, true)
                } else {
                    (channel, false)
                }
            })
            .collect();
        assert_eq!(managers(&mut midi), expected, "{steps:?}");
        // Another group has none, and the configuration's words elsewhere say nothing.
        let mut other = Vec::new();
        midi.take(1, [0x91, 60, 1], &mut |act| other.push(act));
        assert!(matches!(
            other[..],
            [Act::Event(Kind::NoteOn {
                channel: 17,
                id: None,
                ..
            })]
        ));
        acts(&mut midi, &configuration(3, 2));
        assert_eq!(managers(&mut midi), expected, "{steps:?}");
    }
    // The zones that Keptone starts with, and takes again as it is reset.
    let mut midi = decoder(DEFAULT, [5, u64::MAX]);
    let full: Vec<(u8, bool)> = vec![(15, true); 16];
    assert_eq!(managers(&mut midi), full);
    acts(&mut midi, &configuration(0, 15));
    assert_eq!(managers(&mut midi), vec![(0, true); 16]);
    midi.reset();
    assert_eq!(managers(&mut midi), full);
    // A zone that there is not is taken away without a channel of the other's.
    acts(&mut midi, &configuration(0, 0));
    assert_eq!(managers(&mut midi), full);
}

#[test]
fn a_reset_forgets_every_message() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    // A bank and a controller of a channel's, and a zone of another group's.
    acts(&mut midi, &[[0xb4, 0, 3], [0xb4, 1, 50]]);
    let started = |midi: &mut Midi| {
        let mut started = Vec::new();
        midi.take(1, [0x91, 60, 64], &mut |act| started.push(act));
        match started[..] {
            [Act::Event(Kind::NoteOn { channel, id, .. })] => (channel, id),
            _ => panic!("{started:?}"),
        }
    };
    for message in configuration(0, 3) {
        midi.take(1, message, &mut |_| ());
    }
    assert_eq!(started(&mut midi), (16, Some(member(17))));
    midi.reset();
    assert_eq!(started(&mut midi), (17, None));
    let program = Act::Program { channel: 4, place: 7 };
    assert_eq!(
        acts(&mut midi, &[[0xc4, 7, 0], [0xb4, 33, 0]]),
        [program, set(4, PartParameter::MODULATION_WHEEL, 0.0)]
    );
}

#[test]
fn a_member_channel_moves_its_own_notes() {
    let mut midi = decoder(DEFAULT, [7, 0]);
    let down = |channel| Notes {
        channel: Some(0),
        id: Some(member(channel)),
        down: true,
        ..Notes::ALL
    };
    let bent = |channel, keys| {
        Act::Event(Kind::PerNote {
            notes: down(channel),
            keys,
        })
    };
    let moved = |channel, controller, position| {
        Act::Event(Kind::NoteController {
            notes: down(channel),
            controller,
            position,
        })
    };
    // The standard's example of a note's setup (its table 4): a quarter tone above middle C.
    let quarter = bend_position(0x41 << 7 | 0x2b, 14).expect("14 bits") * 48.0;
    assert!((quarter - 1.0).abs() < 0.01, "{quarter}");
    let setup = [[0xe2, 0x2b, 0x41], [0xb2, 74, 0x40], [0xd2, 0, 0], [0x92, 60, 56]];
    assert_eq!(
        acts(&mut midi, &setup),
        [
            bent(2, quarter),
            moved(2, Controller::Foot, 64.0 / 127.0),
            moved(2, Controller::Aftertouch, 0.0),
            Act::Event(Kind::NoteOn {
                channel: 0,
                key: key(60),
                velocity: 56.0,
                id: Some(member(2)),
            }),
        ]
    );
    let touch = Touch {
        keys: quarter,
        positions: [0.0, 64.0 / 127.0, 0.0, 0.0],
    };
    assert_eq!(midi.touch(Some(member(2))), Some(touch));
    // A note of another channel, of the manager's and of none.
    assert_eq!(midi.touch(Some(member(3))).map(|touch| touch.keys), Some(0.0));
    assert_eq!(
        [None, Some(5), Some(member(0)), Some(member(8)), Some(u64::MAX)].map(|id| midi.touch(id)),
        [None; 5]
    );
    // The release is of the channel's own key.
    let released = Notes {
        channel: Some(0),
        key: Some(key(60)),
        id: Some(member(2)),
        ..Notes::ALL
    };
    assert_eq!(
        acts(&mut midi, &[[0x82, 60, 0]]),
        [Act::Event(Kind::NoteOff { notes: released })]
    );
    // A range that one member is given is every member's, whose notes it moves.
    let ranged = acts(&mut midi, &[[0xb3, 101, 0], [0xb3, 100, 0], [0xb3, 6, 24]]);
    let expected: Vec<Act> = (1..8)
        .map(|channel| bent(channel, if channel == 2 { quarter / 2.0 } else { 0.0 }))
        .collect();
    assert_eq!(ranged, expected);
    // What a member's channel does not say: programs, pedals, a key's own pressure.
    let ignored = [
        [0xc2, 5, 0],
        [0xb2, 64, 127],
        [0xb2, 1, 9],
        [0xb2, 7, 9],
        [0xa2, 60, 9],
        [0xb2, 0, 1],
    ];
    assert_eq!(acts(&mut midi, &ignored), []);
    // Controllers at rest on a member's channel are its notes'.
    assert_eq!(
        acts(&mut midi, &[[0xb2, 121, 0]]),
        [
            bent(2, 0.0),
            moved(2, Controller::Aftertouch, 0.0),
            moved(2, Controller::Foot, 0.0),
        ]
    );
}

#[test]
fn a_manager_s_channel_moves_its_zone() {
    let mut midi = decoder(DEFAULT, [0, 4]);
    let whole = Notes {
        channel: Some(15),
        ..Notes::ALL
    };
    let messages = [
        [0xef, 0, 0],
        [0xbf, 74, 127],
        [0xdf, 127, 0],
        [0xcf, 1, 0],
        [0xbf, 64, 127],
    ];
    assert_eq!(
        acts(&mut midi, &messages),
        [
            set(15, PartParameter::BEND, -1.0),
            set(15, PartParameter::FOOT_CONTROLLER, 1.0),
            set(15, PartParameter::AFTERTOUCH, 1.0),
            Act::Program { channel: 15, place: 1 },
            set(15, PartParameter::SUSTAIN, 1.0),
        ]
    );
    // Its keys are notes of its own, which may have a pressure each.
    let pressed = Notes {
        key: Some(key(60)),
        id: Some(member(15)),
        ..whole
    };
    assert_eq!(acts(&mut midi, &[[0xaf, 60, 127]]), [pressure(pressed, 1.0)]);
    // The modes that a zone has, by the standard's appendix E: the manager's release all of
    // its notes, a member's its own, and none but a member's chokes them.
    let own = Notes {
        id: Some(member(12)),
        ..whole
    };
    for (channel, notes) in [(15, whole), (12, own)] {
        let released = Act::Event(Kind::NoteOff { notes });
        let modes = [123, 124, 125, 126, 127].map(|number| [0xb0 | channel, number, 0]);
        assert_eq!(acts(&mut midi, &modes), [released; 2]);
    }
    let choke = Act::Event(Kind::Choke { notes: own });
    assert_eq!(acts(&mut midi, &[[0xbf, 120, 0], [0xbc, 120, 0]]), [choke]);
    // A channel beside the zone is its own.
    assert_eq!(
        acts(&mut midi, &[[0xda, 127, 0]]),
        [set(10, PartParameter::AFTERTOUCH, 1.0)]
    );
}

#[test]
fn expressions_that_move_one_controller_add() {
    let both = Expressions {
        pressure: Some(Controller::Wheel),
        brightness: Some(Controller::Wheel),
    };
    let mut midi = decoder(both, [3, 0]);
    acts(&mut midi, &[[0xd1, 127, 0], [0xb1, 74, 127]]);
    assert_eq!(
        midi.touch(Some(member(1))).map(|touch| touch.positions),
        Some([2.0, 0.0, 0.0, 0.0])
    );
    let none = Expressions {
        pressure: None,
        brightness: None,
    };
    let mut midi = decoder(none, [3, 0]);
    let messages = [[0xd1, 127, 0], [0xb1, 74, 127], [0xb0, 74, 127]];
    assert_eq!(acts(&mut midi, &messages), []);
    assert_eq!(midi.touch(Some(member(1))).map(|touch| touch.positions), Some([0.0; 4]));
}

#[test]
fn a_change_of_zones_stops_the_notes_of_the_channels_that_it_moves() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    acts(&mut midi, &[[0xb0, 101, 0], [0xb0, 100, 0], [0xb0, 6, 12]]);
    let given = acts(&mut midi, &configuration(0, 3));
    // Channels 0 to 3 enter the zone: their notes, by the addresses that they had, are choked
    // and their controllers rest; the manager's bend has the zone's range, whatever it had.
    let chokes = |given: &[Act]| -> Vec<Notes> {
        given
            .iter()
            .filter_map(|act| match act {
                Act::Event(Kind::Choke { notes }) => Some(*notes),
                _ => None,
            })
            .collect()
    };
    let plain = |channel| Notes {
        channel: Some(channel),
        ..Notes::ALL
    };
    assert_eq!(chokes(&given), [0, 1, 2, 3].map(plain));
    assert!((0..4).all(|channel| given.contains(&set(channel, PartParameter::SUSTAIN, 0.0))));
    assert!(given.contains(&set(0, PartParameter::PITCH_BEND_RANGE, 2.0)));
    // The same again moves no channel, and gives the ranges anew.
    acts(
        &mut midi,
        &[[0xb1, 101, 0], [0xb1, 100, 0], [0xb1, 6, 5], [0xe1, 127, 127]],
    );
    assert_eq!(midi.touch(Some(member(1))).map(|touch| touch.keys), Some(5.0));
    let again = acts(&mut midi, &[[0xb0, 6, 3]]);
    assert_eq!(chokes(&again), []);
    assert_eq!(midi.touch(Some(member(1))).map(|touch| touch.keys), Some(48.0));
    // One fewer lets a channel go, whose notes were the manager's of its own.
    let fewer = acts(&mut midi, &[[0xb0, 6, 2]]);
    let left = Notes {
        id: Some(member(3)),
        ..plain(0)
    };
    assert_eq!(chokes(&fewer), [left]);
    assert_eq!(midi.touch(Some(member(3))), None);
    // None ends the zone, and with it the notes of all of its channels.
    let none = acts(&mut midi, &[[0xb0, 6, 0]]);
    assert_eq!(chokes(&none).len(), 3);
    assert!(
        managers(&mut midi)
            .iter()
            .zip(0..)
            .all(|(&(address, zone), channel)| address == channel && !zone)
    );
}

/// What a position in binary64 does.
fn moves(midi: &mut Midi, channel: u8, moved: Moved, position: f64) -> Vec<Act> {
    let mut acts = Vec::new();
    midi.take_position(channel, moved, position, &mut |act| acts.push(act));
    acts
}

#[test]
fn a_position_of_seven_bits_is_the_message_that_it_stands_for() {
    // Every controller at every value, one after another in an order that mixes them, as in the
    // zones of MPE and beside them.
    for members in [[0; 2], [5, 3]] {
        let (mut midi, mut other) = (decoder(DEFAULT, members), decoder(DEFAULT, members));
        let (mut state, mut counted) = (1_u32, 0);
        for _ in 0..60_000 {
            // Marsaglia's xorshift of 32 bits.
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let [channel, number, value, kind] = state.to_be_bytes();
            let (channel, number, value) = (channel & 15, number & 127, value & 127);
            // One of a zone's configuration now and then, which leaves most channels as they are.
            let position = f64::from(value) / 127.0;
            let [given, expected] = match kind & 7 {
                0 => [
                    moves(&mut midi, channel, Moved::Pressure, position),
                    acts(&mut other, &[[0xd0 | channel, value, 0]]),
                ],
                1 => {
                    let mut program = Vec::new();
                    midi.take_program(channel, value, &mut |act| program.push(act));
                    [program, acts(&mut other, &[[0xc0 | channel, value, 0]])]
                }
                2 => {
                    // One of those that say something together.
                    let number = [0, 6, 32, 38, 98, 99, 100, 101][usize::from(number & 7)];
                    let value = if number >= 100 { value & 7 } else { value };
                    [
                        moves(&mut midi, channel, Moved::Controller(number), f64::from(value) / 127.0),
                        acts(&mut other, &[[0xb0 | channel, number, value]]),
                    ]
                }
                _ => [
                    moves(&mut midi, channel, Moved::Controller(number), position),
                    acts(&mut other, &[[0xb0 | channel, number, value]]),
                ],
            };
            assert_eq!(given, expected, "{number} at {value} of channel {channel}");
            counted += given.len();
        }
        assert!(counted > 10_000, "{counted}");
    }
}

#[test]
fn a_registered_controller_s_position_is_its_32_bits() {
    let expressions = Expressions {
        pressure: None,
        brightness: None,
    };
    for number in [0, 6, 7, 5] {
        let [mut one, mut other] = [(); 2].map(|()| Midi::new(expressions, [0; 2]).expect("the memory"));
        for data in [0, 1, 0x0400_0000, 0x1234_5678, 0x8000_0000, 0xfe00_0001, u32::MAX] {
            for channel in [0, 7, 15] {
                let head = u32::from_be_bytes([0x40, 0x20 | channel, 0, number]);
                // At its own position, and at others that it is the nearest to.
                for beside in [0.0, 0.25, -0.25] {
                    let mut expected = Vec::new();
                    one.take_wide([head, data], &mut |act| expected.push(act));
                    let position = (f64::from(data) + beside) / f64::from(u32::MAX);
                    let given = moves(&mut other, channel, Moved::Registered(number), position);
                    assert_eq!(given, expected, "{number} at {data} of {channel}, {beside} beside");
                }
            }
        }
    }
}

#[test]
fn a_position_moves_with_all_of_its_bits() {
    let mut midi = decoder(DEFAULT, [0; 2]);
    let third = 1.0 / 3.0;
    for (moved, parameter, value) in [
        (Moved::Controller(1), PartParameter::MODULATION_WHEEL, third),
        (Moved::Controller(5), PartParameter::PORTAMENTO_TIME, third * 99.0),
        (Moved::Controller(11), PartParameter::EXPRESSION, third),
        (Moved::Pressure, PartParameter::AFTERTOUCH, third),
        (Moved::Bend, PartParameter::BEND, 2.0 * third - 1.0),
    ] {
        assert_eq!(moves(&mut midi, 3, moved, third), [set(3, parameter, value)]);
        assert!(moved.glides());
        for (beyond, end) in [(-7.0, 0.0), (7.0, 1.0)] {
            assert_eq!(moves(&mut midi, 3, moved, beyond), moves(&mut midi, 3, moved, end));
        }
        for nonsense in [f64::NAN, f64::INFINITY] {
            assert_eq!(moves(&mut midi, 3, moved, nonsense), []);
        }
    }
    // A switch is down from its middle on, and none that takes steps goes there by way of others.
    for (number, parameter) in [(64, PartParameter::SUSTAIN), (65, PartParameter::PORTAMENTO)] {
        for (position, on) in [(0.499, 0.0), (0.5, 1.0)] {
            let given = moves(&mut midi, 0, Moved::Controller(number), position);
            assert_eq!(given, [set(0, parameter, on)]);
        }
    }
    let glides = (0..=255).filter(|&number| Moved::Controller(number).glides());
    assert_eq!(glides.collect::<Vec<_>>(), [1, 2, 4, 5, 7, 11, 74]);
    assert!([0, 6, 7].iter().all(|&number| !Moved::Registered(number).glides()));
    // Numbers that MIDI has not.
    assert_eq!(moves(&mut midi, 0, Moved::Controller(128), 1.0), []);
    let mut program = Vec::new();
    midi.take_program(0, 128, &mut |act| program.push(act));
    assert_eq!(program, []);
}

#[test]
fn a_wheel_at_rest_is_at_rest() {
    // The bend of a host that divides 14 bits by 2¹⁴, or by the largest number of them: its centre
    // and its near end are MIDI's, and nothing lies further from MIDI's than half a step of it.
    let mut midi = decoder(DEFAULT, [0; 2]);
    let mut worst = 0.0_f64;
    for value in 0..1_u32 << 14 {
        for most in [16_383.0, 16_384.0] {
            let given = moves(&mut midi, 0, Moved::Bend, f64::from(value) / most);
            let [Act::Set { value: given, .. }] = given[..] else {
                panic!("{given:?}");
            };
            let expected = bend_position(u64::from(value), 14).expect("a position");
            if matches!(value, 0 | 8192) {
                assert_eq!(given, expected);
            }
            worst = worst.at_least((given - expected).abs());
        }
    }
    assert!(worst <= 1.0 / 8192.0, "{worst}");
}

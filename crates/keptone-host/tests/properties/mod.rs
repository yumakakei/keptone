// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the host's decoders make of any bytes, held to what they promise: a property of an
//! input of any bytes, which panics where a decoder breaks its promise. The mutation tests of
//! keptone-host (`any_bytes.rs`) check it on inputs made at random, and the fuzz targets of
//! fuzz/libfuzzer, which take this file by its path, on what libFuzzer makes up: the two check
//! the same.

use keptone_engine::engine::{Controller, Key, Kind, Notes};
use keptone_host::midi::{Act, Expressions, Midi, Touch};
use keptone_model::id::PartParameter;

/// The identifiers of the notes of a zone's channels, from the first channel's on.
const MEMBERS: u64 = 1 << 32;

/// The largest range of the bend that a message can give: 127 semitones and 127 hundredths.
const WIDEST: f64 = 128.27;

/// What an input's messages have done so far.
struct Heard {
    /// The notes that are played: the channel, the key and the identifier that each was started
    /// with.
    notes: Vec<(u8, Key, Option<u64>)>,
    /// What each channel's messages have given its own notes, if it is a zone's.
    touches: [Touch; 256],
}

impl Heard {
    /// Takes what a message of a group's does, every parameter within its messages' range.
    fn take(&mut self, group: u8, act: &Act) {
        match *act {
            Act::Set {
                channel,
                parameter,
                value,
                ..
            } => {
                let range = match parameter {
                    PartParameter::PITCH_BEND_RANGE => 0.0..=WIDEST,
                    PartParameter::PORTAMENTO_TIME => 0.0..=99.0,
                    PartParameter::BEND => -1.0..=1.0,
                    _ => 0.0..=1.0,
                };
                assert!(channel >> 4 == group && range.contains(&value), "{act:?}");
            }
            Act::Program { channel, place } => {
                assert!(channel >> 4 == group && place < 1 << 21, "{act:?}");
            }
            Act::Event(event) => self.hear(group, &event),
        }
    }

    /// Takes an event of a group's.
    fn hear(&mut self, group: u8, event: &Kind) {
        match *event {
            Kind::NoteOn {
                channel,
                key,
                velocity,
                id,
            } => {
                assert!(channel >> 4 == group && (1.0..=127.0).contains(&velocity), "{event:?}");
                self.notes.push((channel, key, id));
            }
            Kind::NoteOff { notes } | Kind::Choke { notes } => {
                assert!(notes.channel.is_some_and(|channel| channel >> 4 == group), "{event:?}");
                self.notes.retain(|note| !names(&notes, note));
            }
            Kind::PerNote { notes, keys } => {
                assert!(notes.down && keys.abs() <= WIDEST, "{event:?}");
                self.touch(&notes).keys = keys;
            }
            Kind::NoteController {
                notes,
                controller,
                position,
            } => {
                assert!((0.0..=2.0).contains(&position), "{event:?}");
                if notes.down {
                    self.touch(&notes).positions[controller.index()] = position;
                }
            }
            _ => panic!("{event:?}"),
        }
    }

    /// What has been given to the notes that an event of a zone's channel names: all of that
    /// channel's.
    fn touch(&mut self, notes: &Notes) -> &mut Touch {
        let channel = notes
            .id
            .and_then(|id| id.checked_sub(MEMBERS))
            .expect("a zone's channel");
        assert!(notes.key.is_none(), "{notes:?}");
        &mut self.touches[usize::try_from(channel).expect("a channel")]
    }
}

/// Whether an event that names notes names one of these.
fn names(notes: &Notes, &(channel, key, id): &(u8, Key, Option<u64>)) -> bool {
    notes.channel.is_none_or(|named| named == channel)
        && notes.key.is_none_or(|named| named == key)
        && notes.id.is_none_or(|named| Some(named) == id)
}

/// Messages of MIDI 1.0: four bytes that say what the expressions move and how many member
/// channels the first group's zones start with, and then four a message, its group and its
/// three. Whatever comes, what each does keeps to the ranges of what it moves; a note that
/// begins on a zone's channel takes what that channel's notes have been given; and once the
/// keys of all of them are let go of on every channel, no note is left (docs/DESIGN.md §7.5).
pub fn play_midi(input: &[u8]) {
    let (setup, messages) = input.split_at(input.len().min(4));
    let setup = |place: usize| setup.get(place).copied().unwrap_or(0);
    let controller = |choice: u8| match choice % 5 {
        1 => Some(Controller::Wheel),
        2 => Some(Controller::Foot),
        3 => Some(Controller::Breath),
        4 => Some(Controller::Aftertouch),
        _ => None,
    };
    let expressions = Expressions {
        pressure: controller(setup(0)),
        brightness: controller(setup(1)),
    };
    let mut midi = Midi::new(expressions, [setup(2), setup(3)].map(u64::from));
    let mut heard = Heard {
        notes: Vec::new(),
        touches: [Touch {
            keys: 0.0,
            positions: [0.0; 4],
        }; 256],
    };
    for &[group, status, first, second] in messages.as_chunks::<4>().0 {
        let group = group & 15;
        midi.take(group, [status, first, second], &mut |act| heard.take(group, &act));
        for channel in group << 4..=group << 4 | 15 {
            if let Some(touch) = midi.touch(Some(MEMBERS + u64::from(channel))) {
                assert_eq!(touch, heard.touches[usize::from(channel)], "channel {channel}");
            }
        }
    }
    for (address, key, _) in heard.notes.clone() {
        let group = address >> 4;
        for channel in 0..16 {
            midi.take(group, [0x80 | channel, key.get(), 64], &mut |act| {
                heard.take(group, &act);
            });
        }
    }
    assert!(heard.notes.is_empty(), "{:?}", heard.notes);
}

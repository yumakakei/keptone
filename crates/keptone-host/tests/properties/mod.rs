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

use std::collections::BTreeMap;

use keptone_engine::engine::{Controller, Key, Kind, Notes, Played};
use keptone_host::io::{Expressed, Expression};
use keptone_host::midi::{Act, Expressions, Midi, Touch};
use keptone_host::packets::Gather;
use keptone_model::id::PartParameter;

/// The identifiers of the notes of a zone's channels, from the first channel's on.
const MEMBERS: u64 = 1 << 32;

/// The largest range of the bend that a message can give: 127 semitones and 127 hundredths.
const WIDEST: f64 = 128.27;

/// The pitch of the key of a number in 12-TET, with key 69 at 440 Hz, in octaves above 1 Hz.
const CONCERT: f64 = 8.781_359_713_524_66;
fn equal(key: f64) -> f64 {
    CONCERT + (key - 69.0) / 12.0
}

/// What an input's messages have done so far.
struct Heard {
    /// The notes that are played: the channel, the key and the identifier that each was started
    /// with.
    notes: Vec<(u8, Key, Option<u64>)>,
    /// What each channel's messages have given its own notes, if it is a zone's.
    touches: [Touch; 256],
    /// What the messages of a channel's key have given its notes, those to come too: MIDI 2.0's,
    /// since a pressure of MIDI 1.0's is of the notes alone that there are.
    keys: BTreeMap<(u8, Key), Expressed>,
    /// Whether the message is one of MIDI 2.0's.
    wide: bool,
    /// Whether a pitch has been given that belongs to the next note's start.
    starts: bool,
}

impl Heard {
    /// Nothing yet.
    const fn new() -> Self {
        Self {
            notes: Vec::new(),
            touches: [Touch {
                keys: 0.0,
                positions: [0.0; 4],
            }; 256],
            keys: BTreeMap::new(),
            wide: false,
            starts: false,
        }
    }

    /// Asserts that a note of each key that a message has reached would take what the messages
    /// have given it: nothing on a zone's member channel.
    fn assert_held(&self, midi: &Midi) {
        for (&(channel, key), given) in &self.keys {
            let id = Some(MEMBERS + u64::from(channel));
            let held = midi.held(&Played {
                channel,
                key,
                id,
                place: 0,
            });
            let expected = if midi.touch(id).is_some() {
                Expressed::REST
            } else {
                *given
            };
            // The range of the bends to come may be another than theirs.
            assert_eq!(
                (held.moving, held.volume, held.pitch),
                (expected.moving, expected.volume, expected.pitch)
            );
        }
    }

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
            Act::Starts { pitch } => {
                assert!((equal(0.0)..equal(128.0)).contains(&pitch), "{act:?}");
                self.starts = true;
            }
            Act::Express {
                notes,
                expression,
                value,
            } => {
                let range = match expression {
                    Expression::Tuning => -128.0..=128.0,
                    _ => 0.0..=1.0,
                };
                assert!(range.contains(&value), "{act:?}");
                let Some(key) = notes.key else {
                    // Every key's pressure at rest.
                    assert_eq!((expression, value), (Expression::Pressure, 0.0));
                    let channel = notes.channel.expect("a channel");
                    for (_, held) in self.keys.iter_mut().filter(|((of, _), _)| *of == channel) {
                        held.express(expression, value);
                    }
                    return;
                };
                let wide = self.wide;
                let held = self.held(group, &notes, key);
                if wide {
                    held.express(expression, value);
                }
            }
            Act::Pitch { notes, pitch } => {
                assert!((equal(0.0)..equal(128.0)).contains(&pitch), "{act:?}");
                let key = notes.key.expect("a key");
                self.held(group, &notes, key).pitch = Some(pitch);
            }
            Act::Detach { notes } => {
                let key = notes.key.expect("a key");
                self.held(group, &notes, key);
            }
        }
    }

    /// What the key that an event names has been given: one of a channel that is no member's of
    /// a zone.
    fn held(&mut self, group: u8, notes: &Notes, key: Key) -> &mut Expressed {
        let channel = notes.channel.expect("a channel");
        assert!(channel >> 4 == group && !notes.down, "{notes:?}");
        let own = notes.id.is_none_or(|id| id == MEMBERS + u64::from(channel));
        assert!(own, "{notes:?}");
        self.keys.entry((channel, key)).or_insert(Expressed::REST)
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
                assert!(channel >> 4 == group && (0.0..=127.0).contains(&velocity), "{event:?}");
                self.notes.push((channel, key, id));
                self.starts = false;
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

/// The system-exclusive messages that packets have begun, by their groups, written apart from the
/// decoder that puts them together.
struct Open {
    messages: [Option<Vec<u8>>; 16],
    /// How many bytes there is room for, and how many messages have found none.
    room: usize,
    lost: u64,
}

impl Open {
    /// Takes the bytes of a packet of two words, and gives the message that ends with it.
    fn take(&mut self, [first, second, bytes @ ..]: [u8; 8]) -> Option<(u8, Vec<u8>)> {
        let group = first & 15;
        let of = usize::from(group);
        if first >> 4 != 3 {
            self.messages[of] = None;
            return None;
        }
        let (role, count) = (second >> 4, usize::from(second & 15));
        if role < 2 {
            self.messages[of] = Some(vec![0xf0]);
        }
        let length: usize = self.messages.iter().flatten().map(Vec::len).sum();
        let message = self.messages[of].as_mut()?;
        let ends = matches!(role, 0 | 3);
        if role > 3 || count > 6 {
            self.messages[of] = None;
            return None;
        }
        if length + count + usize::from(ends) > self.room {
            self.messages[of] = None;
            self.lost += 1;
            return None;
        }
        message.extend(&bytes[..count]);
        if !ends {
            return None;
        }
        message.push(0xf7);
        self.messages[of].take().map(|message| (group, message))
    }
}

/// Messages of MIDI's: four bytes that say what the expressions move, how many member channels
/// the first group's zones start with and how much room there is for system-exclusive messages,
/// and then four a message of MIDI 1.0's, its group and its three, and eight one of MIDI 2.0's
/// or a packet of a system-exclusive one, whose group has its highest bit set, or its two
/// highest, and whose other four are its data. Whatever comes, what each does keeps to the
/// ranges of what it moves; a note that begins on a zone's channel takes what that channel's
/// notes have been given, and one of another channel what its key's notes have; the
/// system-exclusive messages are the ones that their packets hold; and once the keys of all
/// the notes are let go of on every channel, none is left (docs/DESIGN.md §7.5).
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
        pressure: controller(setup(0) & 15),
        brightness: controller(setup(1)),
    };
    let mut midi = Midi::new(expressions, [setup(2), setup(3)].map(u64::from)).expect("the memory");
    let mut heard = Heard::new();
    let mut open = Open {
        messages: Default::default(),
        room: (1 << (setup(0) >> 4)).max(60),
        lost: 0,
    };
    let mut gather = Gather::new(open.room).expect("the memory");
    let mut rest = messages;
    while let Some((&[first, status, number, last], after)) = rest.split_first_chunk::<4>() {
        rest = after;
        let (kind, group) = (first >> 6, first & 15);
        let mut data = [0; 4];
        if kind >= 2 {
            let Some((given, after)) = rest.split_first_chunk::<4>() else {
                break;
            };
            (data, rest) = (*given, after);
        }
        let kind = match kind {
            0 | 1 => 0x20,
            2 => 0x40,
            _ => 0x30,
        };
        let words = [[kind | group, status, number, last], data];
        let [one, other] = words.map(u32::from_be_bytes);
        let whole = gather
            .take([one, other, 0, 0])
            .map(|(group, bytes)| (group, bytes.to_vec()));
        let mut bytes = [0; 8];
        bytes.copy_from_slice(words.as_flattened());
        assert_eq!(whole, open.take(bytes));
        assert_eq!(gather.lost(), open.lost);
        heard.wide = kind == 0x40;
        if kind == 0x20 {
            midi.take(group, [status, number, last], &mut |act| heard.take(group, &act));
        }
        if heard.wide {
            midi.take_wide([one, other], &mut |act| heard.take(group, &act));
            assert!(!heard.starts, "a pitch without its note");
            let (channel, key) = (group << 4 | status & 15, Key::new(number & 127).expect("a key"));
            // A reset takes the pitch from the notes to come, of which no act tells; a zone's
            // member channel has none.
            if status >> 4 == 0xf
                && last & 1 == 1
                && midi.touch(Some(MEMBERS + u64::from(channel))).is_none()
                && let Some(held) = heard.keys.get_mut(&(channel, key))
            {
                held.pitch = None;
            }
        }
        for channel in group << 4..=group << 4 | 15 {
            if let Some(touch) = midi.touch(Some(MEMBERS + u64::from(channel))) {
                assert_eq!(touch, heard.touches[usize::from(channel)], "channel {channel}");
            }
        }
    }
    heard.assert_held(&midi);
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

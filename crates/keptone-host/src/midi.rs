// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! MIDI 1.0, MPE and MIDI 2.0 (docs/DESIGN.md §7.5): what each message does, in terms of the
//! engine's events and of the parts' parameters, at the sample at which it comes.
//!
//! [`Midi`] keeps for every channel what the standard has a receiver keep between messages: the
//! first byte of a controller that a second one refines, the registered parameter that is
//! selected, the bank, MPE's zones with what each member channel has moved, and for each of its
//! keys what MIDI 2.0's per-note messages have set. It allocates nothing after it is made, and
//! takes any bytes.

use core::ops::Range;

use keptone_engine::control::bend_position;
use keptone_engine::engine::{Controller, Key, Kind, Notes, Played};
use keptone_math::room::filled;
use keptone_math::{MinMax, log2};
use keptone_model::id::PartParameter;

use crate::io::{Expressed, Expression, MOVING, Moved, moves};

/// How many channels there are, sixteen in each of the sixteen groups of MIDI 2.0, of which
/// MIDI 1.0 has the first alone.
const CHANNELS: usize = 256;

/// How many keys a channel has.
const KEYS: usize = 128;

/// The identifiers of the notes of an MPE zone's member channels: this and the channel's number,
/// beyond the 31 bits of those that a host gives its notes. By them the notes of a member
/// channel are told apart from the others of its manager's, whose notes they are.
const MEMBER: u64 = 1 << 32;

/// The channel and the identifier by which a host knows a note: those that the host gave it, or
/// for a zone's note the member channel on which its message came, and no identifier.
#[must_use]
pub fn known_as(note: &Played) -> (u8, Option<u32>) {
    let member = note.id.and_then(|id| id.checked_sub(MEMBER));
    match member.and_then(|channel| u8::try_from(channel).ok()) {
        Some(channel) => (channel, None),
        None => (note.channel, note.id.and_then(|id| u32::try_from(id).ok())),
    }
}

/// The bend's range, in semitones and hundredths of one, of a zone's member channels until a
/// message sets another \[MPE\] §2.2.5; and that of its manager's, as of any other.
const MEMBERS_RANGE: [u8; 2] = [48, 0];
const RANGE: [u8; 2] = [2, 0];

/// The range of a key's own bend, in semitones, until a message gives its channel another: as
/// wide as that of a zone's members, since the standard names none.
const KEY_RANGE: f64 = 48.0;

/// The most member channels that a zone has.
const MOST_MEMBERS: u8 = 15;

/// The most that one message does: one that configures a zone may stop the notes of each of a
/// group's channels, put what it moves to rest, ten acts for each, set the manager's range and
/// bend the notes of its members.
pub const MOST_ACTS: usize = 16 * 10 + 1 + 15;

/// The most of these that are expressions of one note's: one that puts a key's own controllers to
/// rest, the bend and the volume among them.
pub const MOST_EXPRESSIONS: usize = MOVING.len() + 2;

/// What a message does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// An event of the engine's.
    Event(Kind),
    /// The note whose start comes next has a pitch in the place of its key's (docs/MATH.md
    /// §2.1), in octaves, log₂ of a frequency in hertz.
    Starts {
        /// The pitch.
        pitch: f64,
    },
    /// An expression of the notes of a key, those of them that answer its messages.
    Express {
        /// The notes.
        notes: Notes,
        /// Which.
        expression: Expression,
        /// Its value.
        value: f64,
    },
    /// The pitch of the notes of a key, those of them that answer its messages, in the place of
    /// their key's, as [`Act::Starts`] gives one.
    Pitch {
        /// The notes.
        notes: Notes,
        /// The pitch.
        pitch: f64,
    },
    /// The notes of a key answer its messages no longer, and keep what they have.
    Detach {
        /// The notes.
        notes: Notes,
    },
    /// A parameter takes a value in every part that receives a channel, or in those alone whose
    /// own channel it is.
    Set {
        /// The channel.
        channel: u8,
        /// Whether a part that receives every channel is passed over but on its own.
        own: bool,
        /// The parameter.
        parameter: PartParameter,
        /// The value.
        value: f64,
    },
    /// A program of the memory of voices, for the first part that is on and receives a channel
    /// (docs/DESIGN.md §11.2).
    Program {
        /// The channel.
        channel: u8,
        /// The program's place in the memory, 128 to a bank.
        place: usize,
    },
}

/// The controllers of a note's own that its expressions move, `expression.pressure` and
/// `expression.brightness` (docs/DESIGN.md §7.3), each where it moves one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expressions {
    /// The one that a key's and a member channel's pressure moves.
    pub pressure: Option<Controller>,
    /// The one that controller 74 of an MPE zone's channels moves.
    pub brightness: Option<Controller>,
}

/// What a member channel of an MPE zone gives the notes that it plays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    /// Their per-note pitch, in keys.
    pub keys: f64,
    /// Their own positions of the four controllers, in the order of [`Controller`].
    pub positions: [f64; 4],
}

/// The registered parameters that a message can select, by their two bytes: the bend's range,
/// an MPE zone's configuration, and the range of the keys' own bends, which MIDI 2.0 alone has.
const BEND_RANGE: [u8; 2] = [0, 0];
const CONFIGURATION: [u8; 2] = [0, 6];
const KEYS_BEND_RANGE: [u8; 2] = [0, 7];

/// What stands for no registered parameter.
const NONE: [u8; 2] = [127, 127];

/// The first bytes of controllers 0 to 31 on a channel that no message has reached: 127 for
/// the volume and the expression, which rest at their far ends.
const FIRSTS: [u8; 32] = {
    let mut firsts = [0; 32];
    firsts[7] = 127;
    firsts[11] = 127;
    firsts
};

/// What a receiver keeps of a channel between its messages.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Channel {
    /// The first bytes of controllers 0 to 31, which 32 to 63 refine.
    firsts: [u8; 32],
    /// The bank, 128 times its first byte and its second.
    bank: usize,
    /// The registered parameter that is selected, by its two bytes.
    registered: [u8; 2],
    /// The bend's range, in semitones and hundredths of one, which it keeps until another
    /// comes, whatever parameter is selected meanwhile.
    range: [u8; 2],
    /// The bend's position, −1 to 1, the pressure and the brightness, 0 to 1, of a member
    /// channel.
    bend: f64,
    pressure: f64,
    brightness: f64,
    /// The range of its keys' own bends, in semitones.
    key_range: f64,
}

impl Channel {
    /// One that no message has reached.
    const REST: Self = Self {
        firsts: FIRSTS,
        bank: 0,
        registered: NONE,
        range: RANGE,
        bend: 0.0,
        pressure: 0.0,
        brightness: 0.0,
        key_range: KEY_RANGE,
    };
}

/// What MIDI 2.0's per-note messages have set of a key of a channel, which holds for the notes
/// that the key has started and for those that it starts later \[UMP\] §7.4.4: as they gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    /// The expressions that move a controller, in the order of [`MOVING`], and the volume.
    moving: [u32; MOVING.len()],
    volume: u32,
    /// The bend, 2³¹ at its centre.
    bend: u32,
    /// The pitch in the place of the key's, in semitones of 2²⁵, where one has been given.
    pitch: Option<u32>,
}

impl Held {
    /// A key that no message has reached.
    const REST: Self = Self {
        moving: [0; MOVING.len()],
        volume: u32::MAX,
        bend: 1 << 31,
        pitch: None,
    };
}

/// A controller's value, as a message gives it.
#[derive(Debug, Clone, Copy)]
struct Value {
    /// Its position, from 0 to 1, by all of its bits.
    position: f64,
    /// Its seven highest bits: all of them in MIDI 1.0, and what a switch goes by.
    high: u8,
}

impl Value {
    /// One of MIDI 1.0's seven bits.
    fn narrow(byte: u8) -> Self {
        Self {
            position: position(byte, 0),
            high: byte,
        }
    }

    /// One of MIDI 2.0's 32.
    fn wide(data: u32) -> Self {
        Self {
            position: whole(data),
            high: seven(data, 25),
        }
    }

    /// One that a format gives in binary64, a number from 0 to 1, whose seven bits are those of the
    /// whole value that it stands for of the 128 \[VST3-PARAMETERS\].
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a number from 0 to 127 converts to its integer part"
    )]
    fn normalized(position: f64) -> Self {
        Self {
            position,
            high: (position * 128.0).at_most(127.0) as u8,
        }
    }
}

/// The two zones that a group of sixteen channels can have \[MPE\] §2.2.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    /// Of the first channel and the ones above it.
    Lower,
    /// Of the last channel and the ones below it.
    Upper,
}

impl Zone {
    /// Its place among the two.
    const fn index(self) -> usize {
        match self {
            Self::Lower => 0,
            Self::Upper => 1,
        }
    }

    /// The number of its manager's channel in a group.
    const fn manager(self) -> u8 {
        match self {
            Self::Lower => 0,
            Self::Upper => 15,
        }
    }
}

/// What a channel is among the zones of its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Of no zone.
    Plain,
    /// The channel of a zone that moves all of it.
    Manager(Zone),
    /// A channel of a zone's whose notes it alone moves.
    Member(Zone),
}

/// A group's zones: how many member channels each has, none where there is no such zone, and
/// the bend's range of all of its members, as [`Channel::range`] writes one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Zones {
    members: [u8; 2],
    ranges: [[u8; 2]; 2],
}

impl Zones {
    /// No zone.
    const NONE: Self = Self {
        members: [0; 2],
        ranges: [MEMBERS_RANGE; 2],
    };

    /// What the channel of a number in the group is.
    fn role(self, number: u8) -> Role {
        let [lower, upper] = self.members;
        if lower > 0 && number <= lower {
            return match number {
                0 => Role::Manager(Zone::Lower),
                _ => Role::Member(Zone::Lower),
            };
        }
        if upper > 0 && number >= 15 - upper {
            return match number {
                15 => Role::Manager(Zone::Upper),
                _ => Role::Member(Zone::Upper),
            };
        }
        Role::Plain
    }

    /// Gives a zone so many members, whose channels the other zone loses where it had them:
    /// what is left between the two managers is fourteen channels, and a zone without a member
    /// is none.
    fn configure(&mut self, zone: Zone, members: u8) {
        let members = members.min(MOST_MEMBERS);
        let other = &mut self.members[1 - zone.index()];
        if members > 0 {
            *other = (*other).min((MOST_MEMBERS - 1).saturating_sub(members));
        }
        self.members[zone.index()] = members;
        self.ranges[zone.index()] = MEMBERS_RANGE;
    }
}

/// The decoder of the channel messages of MIDI 1.0 and of MIDI 2.0.
#[derive(Debug, Clone)]
pub struct Midi {
    /// What it keeps of each channel, by its number across the groups.
    channels: Vec<Channel>,
    /// What it keeps of each of their keys, one channel's after another's.
    keys: Vec<Held>,
    /// Each group's zones.
    zones: [Zones; 16],
    /// How many member channels the zones have that the first group starts with.
    first: [u8; 2],
    /// What the expressions move.
    expressions: Expressions,
    /// How many times a channel's bank has become another.
    banked: u64,
}

impl Midi {
    /// One that no message has reached, whose first group starts with a lower zone and then an
    /// upper one of so many member channels, `midi.mpe_lower` and `midi.mpe_upper`, or of as
    /// many as there are, none at 0; and none at all where the memory cannot be had.
    #[must_use]
    pub fn new(expressions: Expressions, members: [u64; 2]) -> Option<Self> {
        let mut midi = Self {
            channels: filled(CHANNELS, Channel::REST)?,
            keys: filled(CHANNELS * KEYS, Held::REST)?,
            zones: [Zones::NONE; 16],
            first: members.map(|members| u8::try_from(members).unwrap_or(u8::MAX)),
            expressions,
            banked: 0,
        };
        midi.reset();
        Some(midi)
    }

    /// The bank from which a channel's program changes select.
    #[must_use]
    pub fn bank(&self, channel: u8) -> usize {
        self.channel(channel).bank
    }

    /// How many times one has become another, as those that a reset puts back do at once.
    #[must_use]
    pub const fn banked(&self) -> u64 {
        self.banked
    }

    /// Gives a channel another bank.
    fn select(&mut self, channel: u8, bank: usize) {
        let held = &mut self.channel_mut(channel).bank;
        if core::mem::replace(held, bank) != bank {
            self.banked = self.banked.wrapping_add(1);
        }
    }

    /// Forgets every message.
    pub fn reset(&mut self) {
        if self.channels.iter().any(|channel| channel.bank != 0) {
            self.banked = self.banked.wrapping_add(1);
        }
        self.channels.fill(Channel::REST);
        self.keys.fill(Held::REST);
        self.zones = [Zones::NONE; 16];
        let [lower, upper] = self.first;
        self.zones[0].configure(Zone::Lower, lower);
        self.zones[0].configure(Zone::Upper, upper);
    }

    /// Takes a message of MIDI 1.0's in a group, giving what it does to `act`, in its order. A
    /// message of the system's, one that names nothing that Keptone has, and bytes that are no
    /// message do nothing. The bytes after a message's own are passed over.
    pub fn take(&mut self, group: u8, message: [u8; 3], act: &mut dyn FnMut(Act)) {
        let [status, first, second] = message;
        let channel = (group & 15) << 4 | status & 15;
        let kind = status >> 4;
        // Every byte after the status lies below 128, as a key does.
        let Some(key) = Key::new(first) else {
            return;
        };
        if second >= 0x80 && !matches!(kind, 0xc | 0xd) {
            return;
        }
        match kind {
            0x8 => self.release(channel, key, act),
            0x9 if second == 0 => self.release(channel, key, act),
            0x9 => self.start(channel, key, f64::from(second), act),
            0xa => self.press_key(channel, Some(key), position(second, 0), act),
            0xb if matches!(first, 0 | 6 | 32 | 38 | 98..=101) => self.compose(channel, first, second, act),
            0xb => self.control(channel, first, Value::narrow(second), act),
            0xc => self.program(channel, None, first, act),
            0xd => self.press(channel, position(first, 0), act),
            0xe => {
                let value = u64::from(second) << 7 | u64::from(first);
                self.bend(channel, bend_position(value, 14).unwrap_or(0.0), act);
            }
            _ => {}
        }
    }

    /// Takes a channel message of MIDI 2.0's, the two words of its packet \[UMP\] §7.4, as
    /// [`Midi::take`] takes one of MIDI 1.0's: with all of the bits of what it gives, in one
    /// message where MIDI 1.0 needs several, and with those that a key's notes have of their own.
    pub fn take_wide(&mut self, [head, data]: [u32; 2], act: &mut dyn FnMut(Act)) {
        let [first, status, index, last] = head.to_be_bytes();
        let channel = (first & 15) << 4 | status & 15;
        // The highest bit of an index is reserved.
        let (index, low) = (index & 127, last & 127);
        let Some(key) = Key::new(index) else {
            return;
        };
        match status >> 4 {
            0x0 => self.hold(channel, key, last, data, act),
            0x2 => self.register(channel, [index, low], data, act),
            0x6 => {
                if self.holds(channel) {
                    self.held_mut(channel, key).bend = data;
                    self.express_key(channel, key, Expression::Tuning, act);
                }
            }
            0x8 => self.release(channel, key, act),
            0x9 => {
                // A pitch as the note's attribute, of 7 bits and 9 of a semitone.
                if last == 3 {
                    act(Act::Starts {
                        pitch: pitch(f64::from(data & 0xffff) / 512.0),
                    });
                }
                self.start(channel, key, 127.0 * f64::from(data >> 16) / 65_535.0, act);
            }
            0xa => {
                if self.holds(channel) {
                    self.held_mut(channel, key).moving[PRESSURE] = data;
                    self.express_key(channel, key, Expression::Pressure, act);
                }
            }
            // What these say MIDI 2.0 says in one message.
            0xb if matches!(index, 0 | 6 | 32 | 38 | 98..=101) => {}
            0xb => self.control(channel, index, Value::wide(data), act),
            0xc => {
                let bank = [seven(data, 8), seven(data, 0)];
                self.program(channel, (last & 1 == 1).then_some(bank), seven(data, 24), act);
            }
            0xd => self.press(channel, whole(data), act),
            0xe => self.bend(channel, bend_position(u64::from(data), 32).unwrap_or(0.0), act),
            0xf => self.manage(channel, key, last, act),
            _ => {}
        }
    }

    /// Takes a position from 0 to 1 of what a channel's message moves, as a format gives it that has
    /// MIDI's controllers as parameters: in binary64, but for a byte of what several make up, a
    /// mode and a switch, which are those of MIDI 1.0's seven bits.
    pub fn take_position(&mut self, channel: u8, moved: Moved, position: f64, act: &mut dyn FnMut(Act)) {
        if !position.is_finite() {
            return;
        }
        let value = Value::normalized(position.clamp(0.0, 1.0));
        match moved {
            Moved::Controller(number) if matches!(number, 0 | 6 | 32 | 38 | 98..=101) => {
                self.compose(channel, number, value.high, act);
            }
            Moved::Controller(number) => self.control(channel, number, value, act),
            Moved::Pressure => self.press(channel, value.position, act),
            Moved::Bend => self.bend(channel, centred(value.position), act),
            Moved::Registered(number) => self.register(channel, [0, number], bits(value.position), act),
        }
    }

    /// Takes a program change of a channel's, in the bank that it has.
    pub fn take_program(&mut self, channel: u8, program: u8, act: &mut dyn FnMut(Act)) {
        if program < 128 {
            self.program(channel, None, program, act);
        }
    }

    /// What the messages of a note's key have given it as it begins, but for a pitch of its own
    /// message's.
    #[must_use]
    pub fn held(&self, note: &Played) -> Expressed {
        let (channel, _) = known_as(note);
        if !self.holds(channel) {
            return Expressed::REST;
        }
        let held = self.keys[place(channel, note.key)];
        Expressed {
            moving: held.moving.map(whole),
            keys: bend_position(u64::from(held.bend), 32).unwrap_or(0.0) * self.channel(channel).key_range,
            volume: volume(held.volume),
            pitch: held.pitch.map(|semitones| pitch(f64::from(semitones) / SEMITONE)),
        }
    }

    /// What a member channel gives a note that begins, of the notes that this has started.
    #[must_use]
    pub fn touch(&self, id: Option<u64>) -> Option<Touch> {
        let channel = u8::try_from(id?.checked_sub(MEMBER)?).ok()?;
        let Role::Member(zone) = self.role(channel) else {
            return None;
        };
        Some(Touch {
            keys: self.keys(channel, zone),
            positions: self.positions(channel),
        })
    }

    /// The per-note pitch that a zone's member channel gives its notes, in keys.
    fn keys(&self, channel: u8, zone: Zone) -> f64 {
        self.channel(channel).bend * semitones(self.zones[usize::from(channel >> 4)].ranges[zone.index()])
    }

    /// The positions that a member channel gives its notes: its pressure's and its brightness's,
    /// added where both move one controller.
    fn positions(&self, channel: u8) -> [f64; 4] {
        let of = self.channel(channel);
        let mut positions = [0.0; 4];
        for (controller, position) in [
            (self.expressions.pressure, of.pressure),
            (self.expressions.brightness, of.brightness),
        ] {
            if let Some(controller) = controller {
                positions[controller.index()] += position;
            }
        }
        positions
    }

    /// What it keeps of a channel.
    fn channel(&self, channel: u8) -> &Channel {
        &self.channels[usize::from(channel)]
    }

    /// The same, to change.
    fn channel_mut(&mut self, channel: u8) -> &mut Channel {
        &mut self.channels[usize::from(channel)]
    }

    /// What a channel is among its group's zones.
    fn role(&self, channel: u8) -> Role {
        self.zones[usize::from(channel >> 4)].role(channel & 15)
    }

    /// The channel and the identifier of the notes that a channel's messages start: its own and
    /// none, or in a zone its manager's channel and one that names the channel.
    fn address(&self, channel: u8) -> (u8, Option<u64>) {
        match self.role(channel) {
            Role::Plain => (channel, None),
            Role::Manager(zone) | Role::Member(zone) => {
                (channel & 0xf0 | zone.manager(), Some(MEMBER + u64::from(channel)))
            }
        }
    }

    /// The notes that a channel's messages started; of a zone's manager, those of all of its
    /// zone.
    fn notes(&self, channel: u8) -> Notes {
        let (address, id) = self.address(channel);
        Notes {
            channel: Some(address),
            id: id.filter(|_| matches!(self.role(channel), Role::Member(_))),
            ..Notes::ALL
        }
    }

    /// A key's release.
    fn release(&self, channel: u8, key: Key, act: &mut dyn FnMut(Act)) {
        act(Act::Event(Kind::NoteOff {
            notes: self.notes_of(channel, Some(key)),
        }));
    }

    /// A note's start.
    fn start(&self, channel: u8, key: Key, velocity: f64, act: &mut dyn FnMut(Act)) {
        let (address, id) = self.address(channel);
        act(Act::Event(Kind::NoteOn {
            channel: address,
            key,
            velocity,
            id,
        }));
    }

    /// A program, of a bank that its message gives, which the channel then keeps, or of the one
    /// that it has.
    fn program(&mut self, channel: u8, bank: Option<[u8; 2]>, program: u8, act: &mut dyn FnMut(Act)) {
        if matches!(self.role(channel), Role::Member(_)) {
            return;
        }
        if let Some([first, second]) = bank {
            self.select(channel, usize::from(first) << 7 | usize::from(second));
        }
        let place = self.channel(channel).bank * 128 + usize::from(program);
        act(Act::Program { channel, place });
    }

    /// Whether a channel's keys have controllers of their own, which a member channel's do not
    /// \[MPE\] §2.2.7: its notes have the channel's.
    fn holds(&self, channel: u8) -> bool {
        !matches!(self.role(channel), Role::Member(_))
    }

    /// A key's own pressure, or that of every key.
    fn press_key(&self, channel: u8, key: Option<Key>, position: f64, act: &mut dyn FnMut(Act)) {
        if self.holds(channel) {
            act(Act::Express {
                notes: self.notes_of(channel, key),
                expression: Expression::Pressure,
                value: position,
            });
        }
    }

    /// The notes of a channel's key, or of every key of its.
    fn notes_of(&self, channel: u8, key: Option<Key>) -> Notes {
        let (address, id) = self.address(channel);
        Notes {
            channel: Some(address),
            key,
            id,
            ..Notes::ALL
        }
    }

    /// What MIDI 2.0's per-note messages have set of a key, to change.
    fn held_mut(&mut self, channel: u8, key: Key) -> &mut Held {
        &mut self.keys[place(channel, key)]
    }

    /// Gives the notes of a key an expression as its messages have set it.
    fn express_key(&self, channel: u8, key: Key, expression: Expression, act: &mut dyn FnMut(Act)) {
        let note = Played {
            channel,
            key,
            id: None,
            place: 0,
        };
        act(Act::Express {
            notes: self.notes_of(channel, Some(key)),
            expression,
            value: self.held(&note).value(expression),
        });
    }

    /// A registered per-note controller \[UMP\] appendix A.
    fn hold(&mut self, channel: u8, key: Key, number: u8, data: u32, act: &mut dyn FnMut(Act)) {
        if !self.holds(channel) {
            return;
        }
        let expression = match number {
            1 => Expression::Modulation,
            2 => Expression::Breath,
            3 => {
                self.held_mut(channel, key).pitch = Some(data);
                act(Act::Pitch {
                    notes: self.notes_of(channel, Some(key)),
                    pitch: pitch(f64::from(data) / SEMITONE),
                });
                return;
            }
            7 => Expression::Volume,
            11 => Expression::Expression,
            74 => Expression::Brightness,
            77 => Expression::Vibrato,
            _ => return,
        };
        let held = self.held_mut(channel, key);
        match moves(expression) {
            Some(place) => held.moving[place] = data,
            None => held.volume = data,
        }
        self.express_key(channel, key, expression, act);
    }

    /// The management of a key's notes and controllers \[UMP\] §7.4.5: those that sound answer
    /// its messages no longer, or its controllers are put to rest, or first the one and then the
    /// other. A pitch has no rest: the notes to come lose it, and those that sound keep theirs.
    fn manage(&mut self, channel: u8, key: Key, flags: u8, act: &mut dyn FnMut(Act)) {
        if !self.holds(channel) {
            return;
        }
        if flags & 2 != 0 {
            act(Act::Detach {
                notes: self.notes_of(channel, Some(key)),
            });
        }
        if flags & 1 != 0 {
            *self.held_mut(channel, key) = Held::REST;
            for expression in MOVING.into_iter().chain([Expression::Tuning, Expression::Volume]) {
                self.express_key(channel, key, expression, act);
            }
        }
    }

    /// A registered controller, a registered parameter's number and its data in one message, each
    /// of whose fields begins at the data's highest bit \[UMP\] §7.4.7.
    fn register(&mut self, channel: u8, parameter: [u8; 2], data: u32, act: &mut dyn FnMut(Act)) {
        match parameter {
            BEND_RANGE => {
                *self.range(channel) = [seven(data, 25), seven(data, 18)];
                self.bend_over(channel, act);
            }
            CONFIGURATION => self.configure(channel, seven(data, 25), act),
            KEYS_BEND_RANGE => {
                self.channel_mut(channel).key_range = f64::from(data) / SEMITONE;
                self.bend_keys(channel, act);
            }
            _ => {}
        }
    }

    /// Has the keys of a channel that are bent bend over their range, as the channel does over
    /// its own ([`Midi::bend_over`]).
    fn bend_keys(&self, channel: u8, act: &mut dyn FnMut(Act)) {
        if !self.holds(channel) {
            return;
        }
        for key in (0..=127).filter_map(Key::new) {
            if self.keys[place(channel, key)].bend != Held::REST.bend {
                self.express_key(channel, key, Expression::Tuning, act);
            }
        }
    }

    /// A channel's pressure: the aftertouch of the parts that receive it, or that of a member
    /// channel's notes.
    fn press(&mut self, channel: u8, position: f64, act: &mut dyn FnMut(Act)) {
        if let Role::Member(_) = self.role(channel) {
            self.channel_mut(channel).pressure = position;
            self.touch_notes(channel, self.expressions.pressure, act);
        } else {
            set(channel, PartParameter::AFTERTOUCH, position, act);
        }
    }

    /// A channel's bend.
    fn bend(&mut self, channel: u8, position: f64, act: &mut dyn FnMut(Act)) {
        if let Role::Member(zone) = self.role(channel) {
            self.channel_mut(channel).bend = position;
            self.pitch_notes(channel, zone, act);
        } else {
            set(channel, PartParameter::BEND, position, act);
        }
    }

    /// The per-note pitch of a member channel's notes whose keys are down.
    fn pitch_notes(&self, channel: u8, zone: Zone, act: &mut dyn FnMut(Act)) {
        let notes = Notes {
            down: true,
            ..self.notes(channel)
        };
        let keys = self.keys(channel, zone);
        act(Act::Event(Kind::PerNote { notes, keys }));
    }

    /// The position of a controller of a member channel's notes whose keys are down.
    fn touch_notes(&self, channel: u8, controller: Option<Controller>, act: &mut dyn FnMut(Act)) {
        if let Some(controller) = controller {
            let notes = Notes {
                down: true,
                ..self.notes(channel)
            };
            let position = self.positions(channel)[controller.index()];
            act(Act::Event(Kind::NoteController {
                notes,
                controller,
                position,
            }));
        }
    }

    /// A controller of MIDI 1.0's that says something with others, for which MIDI 2.0 has one
    /// message: a byte of the bank, of a registered parameter's number or of its data.
    fn compose(&mut self, channel: u8, number: u8, value: u8, act: &mut dyn FnMut(Act)) {
        let member = matches!(self.role(channel), Role::Member(_));
        let of = self.channel_mut(channel);
        let bank = of.bank;
        match number {
            0 if !member => self.select(channel, usize::from(value) << 7),
            32 if !member => self.select(channel, bank & !127 | usize::from(value)),
            98 | 99 => of.registered = NONE,
            100 => of.registered[1] = value,
            101 => of.registered[0] = value,
            6 | 38 => self.enter(channel, number, value, act),
            _ => {}
        }
    }

    /// A controller's change.
    fn control(&mut self, channel: u8, number: u8, value: Value, act: &mut dyn FnMut(Act)) {
        let role = self.role(channel);
        match number {
            // A zone has some of the modes of a channel alone \[MPE\] appendix E: its manager's
            // does not silence it, and it plays neither every channel nor in mono.
            120 if !matches!(role, Role::Manager(_)) => act(Act::Event(Kind::Choke {
                notes: self.notes(channel),
            })),
            121 => {
                self.channel_mut(channel).registered = NONE;
                self.rest(channel, act);
            }
            123..=127 if role == Role::Plain || number < 125 => {
                act(Act::Event(Kind::NoteOff {
                    notes: self.notes(channel),
                }));
                let mode = match number {
                    124 => Some((PartParameter::OMNI, 0.0)),
                    125 => Some((PartParameter::OMNI, 1.0)),
                    126 => Some((PartParameter::POLYPHONY, 1.0)),
                    127 => Some((PartParameter::POLYPHONY, 0.0)),
                    _ => None,
                };
                if let Some((parameter, value)) = mode
                    && role == Role::Plain
                {
                    act(Act::Set {
                        channel,
                        own: true,
                        parameter,
                        value,
                    });
                }
            }
            74 => match role {
                Role::Plain => {}
                Role::Manager(_) => {
                    if let Some(controller) = self.expressions.brightness {
                        set(channel, part_controller(controller), value.position, act);
                    }
                }
                Role::Member(_) => {
                    self.channel_mut(channel).brightness = value.position;
                    self.touch_notes(channel, self.expressions.brightness, act);
                }
            },
            _ if !matches!(role, Role::Member(_)) => self.control_part(channel, number, value, act),
            _ => {}
        }
    }

    /// A change of a controller that moves the parts that receive a channel.
    fn control_part(&mut self, channel: u8, number: u8, value: Value, act: &mut dyn FnMut(Act)) {
        let on = if value.high >= 64 { 1.0 } else { 0.0 };
        match number {
            64 => set(channel, PartParameter::SUSTAIN, on, act),
            65 => set(channel, PartParameter::PORTAMENTO, on, act),
            _ => {
                let parameter = match number & !32 {
                    1 => PartParameter::MODULATION_WHEEL,
                    2 => PartParameter::BREATH_CONTROLLER,
                    4 => PartParameter::FOOT_CONTROLLER,
                    5 => PartParameter::PORTAMENTO_TIME,
                    7 => PartParameter::VOLUME,
                    11 => PartParameter::EXPRESSION,
                    _ => return,
                };
                let position = self.refined(channel, number, value);
                let scale = if parameter == PartParameter::PORTAMENTO_TIME {
                    99.0
                } else {
                    1.0
                };
                set(channel, parameter, position * scale, act);
            }
        }
    }

    /// The position of a controller of 0 to 63 after a value of it, its own or, from 32 on, that
    /// of the one which refines it by a second byte, which the first sets to 0 ([`position`]).
    fn refined(&mut self, channel: u8, number: u8, value: Value) -> f64 {
        let first = &mut self.channel_mut(channel).firsts[usize::from(number & 31)];
        if number < 32 {
            *first = value.high;
            value.position
        } else {
            position(*first, value.high)
        }
    }

    /// The bend's range of a channel, which every member of a zone shares \[MPE\] §2.2.5.
    fn range(&mut self, channel: u8) -> &mut [u8; 2] {
        match self.role(channel) {
            Role::Member(zone) => &mut self.zones[usize::from(channel >> 4)].ranges[zone.index()],
            Role::Plain | Role::Manager(_) => &mut self.channel_mut(channel).range,
        }
    }

    /// A byte of the data of the registered parameter that is selected: its first by controller
    /// 6, which sets its second to 0, or its second by 38.
    fn enter(&mut self, channel: u8, number: u8, value: u8, act: &mut dyn FnMut(Act)) {
        match self.channel(channel).registered {
            BEND_RANGE => {
                let range = self.range(channel);
                *range = if number == 6 { [value, 0] } else { [range[0], value] };
                self.bend_over(channel, act);
            }
            CONFIGURATION if number == 6 => self.configure(channel, value, act),
            _ => {}
        }
    }

    /// Has a channel bend over its range: the parts that receive it, or the notes of every
    /// member of its zone.
    fn bend_over(&mut self, channel: u8, act: &mut dyn FnMut(Act)) {
        if let Role::Member(zone) = self.role(channel) {
            for member in (channel & 0xf0)..=(channel | 15) {
                if self.role(member) == Role::Member(zone) {
                    self.pitch_notes(member, zone, act);
                }
            }
        } else {
            let range = semitones(*self.range(channel));
            set(channel, PartParameter::PITCH_BEND_RANGE, range, act);
        }
    }

    /// Gives the zone of which a channel is the manager, the first or the last of its group, so
    /// many members \[MPE\] §2.2.1. The channels that enter a zone or leave one have their notes
    /// stopped and their controllers put to rest (§2.2.3), and the zone's ranges of the bend are
    /// those that it starts with (§2.2.5).
    fn configure(&mut self, channel: u8, members: u8, act: &mut dyn FnMut(Act)) {
        let zone = match channel & 15 {
            0 => Zone::Lower,
            15 => Zone::Upper,
            _ => return,
        };
        let group = channel & 0xf0;
        let mut zones = self.zones[usize::from(group >> 4)];
        zones.configure(zone, members);
        for channel in group..=(group | 15) {
            if zones.role(channel & 15) != self.role(channel) {
                act(Act::Event(Kind::Choke {
                    notes: self.notes(channel),
                }));
                self.rest(channel, act);
            }
        }
        self.zones[usize::from(group >> 4)] = zones;
        if members > 0 {
            let manager = group | zone.manager();
            *self.range(manager) = RANGE;
            self.bend_over(manager, act);
            for channel in group..=(group | 15) {
                if self.role(channel) == Role::Member(zone) {
                    self.pitch_notes(channel, zone, act);
                }
            }
        }
    }

    /// Puts a channel's controllers to rest, as controller 121 asks \[MIDI-CC-PROFILE\]: what its
    /// messages move of the parts that receive it, or of a member channel's notes, and its keys'
    /// pressures, but the volume, the bank, what are numbers of a part's own data, and what else
    /// MIDI 2.0's per-note messages have set \[UMP\] §B.2.
    fn rest(&mut self, channel: u8, act: &mut dyn FnMut(Act)) {
        let role = self.role(channel);
        let of = self.channel_mut(channel);
        for number in [1, 2, 4, 11] {
            of.firsts[number] = FIRSTS[number];
        }
        (of.bend, of.pressure, of.brightness) = (0.0, 0.0, 0.0);
        if let Role::Member(zone) = role {
            self.pitch_notes(channel, zone, act);
            self.touch_notes(channel, self.expressions.pressure, act);
            self.touch_notes(channel, self.expressions.brightness, act);
            return;
        }
        for (parameter, value) in [
            (PartParameter::MODULATION_WHEEL, 0.0),
            (PartParameter::BREATH_CONTROLLER, 0.0),
            (PartParameter::FOOT_CONTROLLER, 0.0),
            (PartParameter::EXPRESSION, 1.0),
            (PartParameter::SUSTAIN, 0.0),
            (PartParameter::PORTAMENTO, 0.0),
            (PartParameter::AFTERTOUCH, 0.0),
            (PartParameter::BEND, 0.0),
        ] {
            set(channel, parameter, value, act);
        }
        for held in &mut self.keys[of_channel(channel)] {
            held.moving[PRESSURE] = 0;
        }
        self.press_key(channel, None, 0.0, act);
    }
}

/// The place of the pressure among what moves a controller ([`MOVING`]).
const PRESSURE: usize = 0;

/// The places of a channel's keys among those of every channel.
fn of_channel(channel: u8) -> Range<usize> {
    let first = usize::from(channel) * KEYS;
    first..first + KEYS
}

/// The place of a key of a channel's among them.
fn place(channel: u8, key: Key) -> usize {
    of_channel(channel).start + usize::from(key.get())
}

/// A parameter of every part that receives a channel.
fn set(channel: u8, parameter: PartParameter, value: f64, act: &mut dyn FnMut(Act)) {
    act(Act::Set {
        channel,
        own: false,
        parameter,
        value,
    });
}

/// The parameter of a part's position of a controller.
const fn part_controller(controller: Controller) -> PartParameter {
    match controller {
        Controller::Wheel => PartParameter::MODULATION_WHEEL,
        Controller::Foot => PartParameter::FOOT_CONTROLLER,
        Controller::Breath => PartParameter::BREATH_CONTROLLER,
        Controller::Aftertouch => PartParameter::AFTERTOUCH,
    }
}

/// The position of a controller of two bytes, the second 0 where it has none: (M + L/128)/127, at
/// most 1. The far end is a first byte of 127, all that a sender of seven bits has, and the
/// steps of a sender of fourteen are even across its first bytes.
fn position(first: u8, second: u8) -> f64 {
    let steps = f64::from(first) + f64::from(second) / 128.0;
    if steps >= 127.0 { 1.0 } else { steps / 127.0 }
}

/// The position of a controller of 32 bits, its far end all of them.
fn whole(data: u32) -> f64 {
    f64::from(data) / f64::from(u32::MAX)
}

/// The 32 bits of a controller at a position from 0 to 1, whose position ([`whole`]) is the nearest
/// to it.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole number of 32 bits converts exactly"
)]
fn bits(position: f64) -> u32 {
    (position * f64::from(u32::MAX)).round_ties_even() as u32
}

/// The bend's position at one from 0 to 1, whose centre lies halfway, and where a host has it that
/// divides MIDI's 14 bits by the largest number of them: a wheel at rest is at rest.
fn centred(position: f64) -> f64 {
    let rests = position.to_bits() == (8192.0_f64 / 16_383.0).to_bits();
    if rests { 0.0 } else { 2.0 * position - 1.0 }
}

/// The volume at a position of a note's own: its square, as of a part's (docs/MATH.md §14).
fn volume(data: u32) -> f64 {
    whole(data) * whole(data)
}

/// Seven bits of a packet's data, from one on.
fn seven(data: u32, from: u32) -> u8 {
    u8::try_from(data >> from & 127).unwrap_or(127)
}

/// A semitone, where a pitch or an interval has 25 bits of its fraction.
const SEMITONE: f64 = 33_554_432.0;

/// The pitch of a number of semitones, whole or not, in octaves, log₂ of a frequency in hertz: the
/// one of MIDI's key of that number in twelve equal steps, with key 69 at 440 Hz \[UMP\] §7.4.15.
fn pitch(semitones: f64) -> f64 {
    log2(440.0) + (semitones - 69.0) / 12.0
}

/// A bend's range in semitones, of its two bytes: whole ones and hundredths.
fn semitones([whole, hundredths]: [u8; 2]) -> f64 {
    f64::from(whole) + f64::from(hundredths) / 100.0
}

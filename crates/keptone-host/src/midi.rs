// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! MIDI 1.0 and MPE (docs/DESIGN.md §7.5): what each message does, in terms of the engine's
//! events and of the parts' parameters, at the sample at which it comes.
//!
//! [`Midi`] keeps for every channel what the standard has a receiver keep between messages: the
//! first byte of a controller that a second one refines, the registered parameter that is
//! selected, the bank, and MPE's zones with what each member channel has moved. It allocates
//! nothing after it is made, and takes any bytes.

use keptone_engine::control::bend_position;
use keptone_engine::engine::{Controller, Key, Kind, Notes};
use keptone_model::id::PartParameter;

/// How many channels there are, sixteen in each of the sixteen groups of MIDI 2.0, of which
/// MIDI 1.0 has the first alone.
const CHANNELS: usize = 256;

/// The identifiers of the notes of an MPE zone's member channels: this and the channel's number,
/// beyond the 31 bits of those that a host gives its notes. By them the notes of a member
/// channel are told apart from the others of its manager's, whose notes they are.
const MEMBER: u64 = 1 << 32;

/// The bend's range, in semitones and hundredths of one, of a zone's member channels until a
/// message sets another \[MPE\] §2.2.5; and that of its manager's, as of any other.
const MEMBERS_RANGE: [u8; 2] = [48, 0];
const RANGE: [u8; 2] = [2, 0];

/// The most member channels that a zone has.
const MOST_MEMBERS: u8 = 15;

/// The most that one message does: one that configures a zone may stop the notes of each of a
/// group's channels, put what it moves to rest, ten acts for each, set the manager's range and
/// bend the notes of its members.
pub const MOST_ACTS: usize = 16 * 10 + 1 + 15;

/// What a message does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// An event of the engine's.
    Event(Kind),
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
/// and an MPE zone's configuration.
const BEND_RANGE: [u8; 2] = [0, 0];
const CONFIGURATION: [u8; 2] = [0, 6];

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
    };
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

/// The decoder of MIDI 1.0's channel messages.
#[derive(Debug, Clone)]
pub struct Midi {
    /// What it keeps of each channel, by its number across the groups.
    channels: Vec<Channel>,
    /// Each group's zones.
    zones: [Zones; 16],
    /// How many member channels the zones have that the first group starts with.
    first: [u8; 2],
    /// What the expressions move.
    expressions: Expressions,
}

impl Midi {
    /// One that no message has reached, whose first group starts with a lower zone and then an
    /// upper one of so many member channels, `midi.mpe_lower` and `midi.mpe_upper`, or of as
    /// many as there are; none at 0.
    #[must_use]
    pub fn new(expressions: Expressions, members: [u64; 2]) -> Self {
        let mut midi = Self {
            channels: vec![Channel::REST; CHANNELS],
            zones: [Zones::NONE; 16],
            first: members.map(|members| u8::try_from(members).unwrap_or(u8::MAX)),
            expressions,
        };
        midi.reset();
        midi
    }

    /// Forgets every message.
    pub fn reset(&mut self) {
        self.channels.fill(Channel::REST);
        self.zones = [Zones::NONE; 16];
        let [lower, upper] = self.first;
        self.zones[0].configure(Zone::Lower, lower);
        self.zones[0].configure(Zone::Upper, upper);
    }

    /// Takes a message of a group's, giving what it does to `act`, in its order. A message of
    /// the system's, one that names nothing that Keptone has, and bytes that are no message do
    /// nothing. The bytes after a message's own are passed over.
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
            0x9 => {
                let (address, id) = self.address(channel);
                act(Act::Event(Kind::NoteOn {
                    channel: address,
                    key,
                    velocity: f64::from(second),
                    id,
                }));
            }
            0xa => self.press_key(channel, Some(key), position(second, 0), act),
            0xb => self.control(channel, first, second, act),
            0xc => {
                if !matches!(self.role(channel), Role::Member(_)) {
                    let place = self.channel(channel).bank * 128 + usize::from(first);
                    act(Act::Program { channel, place });
                }
            }
            0xd => self.press(channel, position(first, 0), act),
            0xe => {
                let value = u64::from(second) << 7 | u64::from(first);
                self.bend(channel, bend_position(value, 14).unwrap_or(0.0), act);
            }
            _ => {}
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
        let (address, id) = self.address(channel);
        let notes = Notes {
            channel: Some(address),
            key: Some(key),
            id,
            ..Notes::ALL
        };
        act(Act::Event(Kind::NoteOff { notes }));
    }

    /// A key's own pressure, which a member channel does not have \[MPE\] §2.2.7.
    fn press_key(&self, channel: u8, key: Option<Key>, position: f64, act: &mut dyn FnMut(Act)) {
        let (address, id) = self.address(channel);
        if let Some(controller) = self.expressions.pressure
            && !matches!(self.role(channel), Role::Member(_))
        {
            let notes = Notes {
                channel: Some(address),
                key,
                id,
                ..Notes::ALL
            };
            act(Act::Event(Kind::NoteController {
                notes,
                controller,
                position,
            }));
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

    /// A controller's change.
    fn control(&mut self, channel: u8, number: u8, value: u8, act: &mut dyn FnMut(Act)) {
        let role = self.role(channel);
        match number {
            98 | 99 => self.channel_mut(channel).registered = NONE,
            100 => self.channel_mut(channel).registered[1] = value,
            101 => self.channel_mut(channel).registered[0] = value,
            6 | 38 => self.enter(channel, number, value, act),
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
                        set(channel, part_controller(controller), position(value, 0), act);
                    }
                }
                Role::Member(_) => {
                    self.channel_mut(channel).brightness = position(value, 0);
                    self.touch_notes(channel, self.expressions.brightness, act);
                }
            },
            _ if !matches!(role, Role::Member(_)) => self.control_part(channel, number, value, act),
            _ => {}
        }
    }

    /// A change of a controller that moves the parts that receive a channel.
    fn control_part(&mut self, channel: u8, number: u8, value: u8, act: &mut dyn FnMut(Act)) {
        let on = if value >= 64 { 1.0 } else { 0.0 };
        match number {
            0 => self.channel_mut(channel).bank = usize::from(value) << 7,
            32 => {
                let channel = self.channel_mut(channel);
                channel.bank = channel.bank & !127 | usize::from(value);
            }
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

    /// The position of a controller of 0 to 63 after a byte of it, its first or, from 32 on, its
    /// second, which the first sets to 0 ([`position`]).
    fn refined(&mut self, channel: u8, number: u8, value: u8) -> f64 {
        let first = &mut self.channel_mut(channel).firsts[usize::from(number & 31)];
        if number < 32 {
            *first = value;
            position(value, 0)
        } else {
            position(*first, value)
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
            CONFIGURATION if number == 6 => {
                let zone = match channel & 15 {
                    0 => Zone::Lower,
                    15 => Zone::Upper,
                    _ => return,
                };
                self.configure(channel & 0xf0, zone, value, act);
            }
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

    /// Gives a zone of a group so many members \[MPE\] §2.2.1. The channels that enter a zone or
    /// leave one have their notes stopped and their controllers put to rest (§2.2.3), and the
    /// zone's ranges of the bend are those that it starts with (§2.2.5).
    fn configure(&mut self, group: u8, zone: Zone, members: u8, act: &mut dyn FnMut(Act)) {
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
    /// messages move of the parts that receive it, or of a member channel's notes, but the
    /// volume, the bank and what are numbers of a part's own data.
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
        self.press_key(channel, None, 0.0, act);
    }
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

/// A bend's range in semitones, of its two bytes: whole ones and hundredths.
fn semitones([whole, hundredths]: [u8; 2]) -> f64 {
    f64::from(whole) + f64::from(hundredths) / 100.0
}

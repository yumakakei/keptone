// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a host has parameters for (docs/DESIGN.md §7.2, §7.4): Keptone's own, what MIDI's messages
//! move of each channel, the channels' programs, and one by which the audio thread asks for the main
//! one.

use keptone_host::io::{Message, Moved};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::text;
use keptone_math::MinMax;
use keptone_model::id::{Kind, ParameterId};

use crate::abi;
use crate::changes::Points;

/// The channels of the bus of events.
pub(crate) const CHANNELS: u8 = 16;

/// The programs of a channel's bank.
pub(crate) const PROGRAMS: u8 = 128;

/// The bits of a number in an identifier. What is no parameter of Keptone's own has identifiers that
/// [`ParameterId`] gives none: in the area of the settings, which belong to no part, with the channel
/// from 1 on in a part's place, and for a number the controllers' own first, and then these.
const NUMBER: u32 = ParameterId::NUMBERS.trailing_zeros();
const PRESSURE: u32 = 128;
const BEND: u32 = 129;
const PROGRAM: u32 = 130;
const REGISTERED: u32 = 256;

/// The registered controllers of MIDI 2.0's that have parameters: the bend's range, an MPE zone's
/// configuration, and the range of the keys' own bends.
pub(crate) const REGISTERS: [u8; 3] = [0, 6, 7];

/// How many parameters a channel has.
const OF_A_CHANNEL: usize = 131 + REGISTERS.len();

/// What a parameter of the host's stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// A parameter of Keptone's own.
    Own(Parameter),
    /// What a message of MIDI's moves of a channel.
    Moved(u8, Moved),
    /// The program of a channel.
    Program(u8),
    /// Nothing: by its changes the audio thread asks for the main one.
    Attention,
}

impl Target {
    /// How many a host sees: Keptone's own, and those that stand for MIDI's.
    pub(crate) fn count(extent: Extent) -> usize {
        Parameter::count(extent) + Self::BESIDE
    }

    /// Every one of them.
    pub(crate) fn all(extent: Extent) -> impl Iterator<Item = Self> {
        let beside = (0..Self::BESIDE).filter_map(Self::beside);
        Parameter::all(extent).map(Self::Own).chain(beside)
    }

    /// The one at a place among them.
    pub(crate) fn at(place: usize, extent: Extent) -> Option<Self> {
        match place.checked_sub(Parameter::count(extent)) {
            Some(place) => Self::beside(place),
            None => Parameter::at(place, extent).map(Self::Own),
        }
    }

    /// How many there are beside Keptone's own.
    const BESIDE: usize = 16 * OF_A_CHANNEL + 1;

    /// The one at a place among these.
    fn beside(place: usize) -> Option<Self> {
        let channel = u8::try_from(place / OF_A_CHANNEL).ok()?;
        let number = u32::try_from(place % OF_A_CHANNEL).ok()?;
        let number = match number.checked_sub(PROGRAM + 1) {
            None => number,
            Some(of) => REGISTERED + u32::from(REGISTERS[usize::try_from(of).ok()?]),
        };
        Self::of_channel(channel, number)
    }

    /// The one of a channel and a number, the last of all where the channel is one beyond them.
    fn of_channel(channel: u8, number: u32) -> Option<Self> {
        if channel >= CHANNELS {
            return ((channel, number) == (CHANNELS, 0)).then_some(Self::Attention);
        }
        let moved = match number {
            0..PRESSURE => Moved::Controller(u8::try_from(number).ok()?),
            PRESSURE => Moved::Pressure,
            BEND => Moved::Bend,
            PROGRAM => return Some(Self::Program(channel)),
            _ => Moved::Registered(
                u8::try_from(number.checked_sub(REGISTERED)?)
                    .ok()
                    .filter(|number| REGISTERS.contains(number))?,
            ),
        };
        Some(Self::Moved(channel, moved))
    }

    /// The one that an identifier names among those that a host sees.
    pub(crate) fn of(id: u32, extent: Extent) -> Option<Self> {
        if let Some(channel) = (id >> NUMBER).checked_sub(1).filter(|_| id >> 28 == 0) {
            return Self::of_channel(u8::try_from(channel).ok()?, id & (ParameterId::NUMBERS - 1));
        }
        Parameter::of(ParameterId::from_bits(id)?, extent).map(Self::Own)
    }

    /// Its identifier, which never changes.
    pub(crate) fn id(self) -> u32 {
        let of = |channel: u8, number: u32| (u32::from(channel) + 1) << NUMBER | number;
        match self {
            Self::Own(parameter) => parameter.id().bits(),
            Self::Moved(channel, moved) => of(
                channel,
                match moved {
                    Moved::Controller(number) => u32::from(number),
                    Moved::Pressure => PRESSURE,
                    Moved::Bend => BEND,
                    Moved::Registered(number) => REGISTERED + u32::from(number),
                },
            ),
            Self::Program(channel) => of(channel, PROGRAM),
            Self::Attention => of(CHANNELS, 0),
        }
    }

    /// What a host's points of it are.
    pub(crate) fn points(self) -> Points {
        match self {
            Self::Own(parameter) if parameter.is_number() => Points::Curve,
            Self::Moved(_, moved) if moved.glides() => Points::Controller,
            _ => Points::Steps,
        }
    }

    /// Its turn among those that change at one sample, whose order the host does not say: what
    /// selects a bank or a registered parameter comes before what sets that, and a program after its
    /// bank.
    pub(crate) fn turn(self) -> u8 {
        match self {
            Self::Moved(_, Moved::Controller(0 | 32 | 98..=101)) => 0,
            Self::Moved(_, Moved::Controller(6 | 38)) => 1,
            Self::Program(_) => 3,
            _ => 2,
        }
    }

    /// What a value of it says to the plugin, over how many samples it goes there where the host says
    /// so.
    pub(crate) fn message(self, value: f64, over: Option<f64>) -> Option<Message<'static>> {
        Some(match self {
            Self::Own(parameter) => Message::Normalized { parameter, value, over },
            Self::Moved(channel, moved) => Message::Moved {
                channel,
                moved,
                position: value,
                over,
            },
            Self::Program(channel) => Message::Program {
                channel,
                program: program(value),
            },
            Self::Attention => return None,
        })
    }

    /// The ends of its scale.
    fn scale(self) -> (f64, f64) {
        match self {
            Self::Own(parameter) => parameter.range(),
            Self::Moved(_, Moved::Bend) => (-1.0, 1.0),
            // The bend's ranges, in semitones, and a zone's members, by the highest of 32 bits.
            Self::Moved(_, Moved::Registered(_)) => (0.0, 128.0),
            Self::Moved(..) | Self::Program(_) => (0.0, 127.0),
            Self::Attention => (0.0, 1.0),
        }
    }

    /// One less than the values that it takes, or 0 for a number.
    pub(crate) fn steps(self) -> i32 {
        let steps = match self {
            Self::Own(parameter) if !parameter.is_number() => {
                let (least, most) = parameter.range();
                most - least
            }
            Self::Program(_) => 127.0,
            _ => 0.0,
        };
        small(steps)
    }

    /// The value on its scale of a normalized one.
    pub(crate) fn plain(self, normalized: f64) -> f64 {
        match self {
            Self::Own(parameter) => parameter.plain(normalized),
            Self::Program(_) => f64::from(program(normalized)),
            _ => {
                let (least, most) = self.scale();
                normalized.clamp(0.0, 1.0).mul_add(most - least, least)
            }
        }
    }

    /// The program that a normalized value of a channel's stands for.
    pub(crate) fn program(self, normalized: f64) -> Option<u8> {
        matches!(self, Self::Program(_)).then(|| program(normalized))
    }

    /// The normalized value of one on its scale.
    pub(crate) fn normalized(self, value: f64) -> f64 {
        if let Self::Own(parameter) = self {
            return parameter.normalized(value);
        }
        let (least, most) = self.scale();
        (value.clamp(least, most) - least) / (most - least)
    }

    /// Its value at the start, normalized: a controller's at rest, as the parts and the decoder
    /// start (docs/DESIGN.md §7.5).
    pub(crate) fn initial(self) -> f64 {
        match self {
            Self::Own(parameter) => parameter.normalized(parameter.initial()),
            Self::Moved(_, Moved::Controller(7 | 11)) => 1.0,
            Self::Moved(_, Moved::Bend) => 0.5,
            Self::Moved(_, Moved::Registered(0)) => self.normalized(2.0),
            Self::Moved(_, Moved::Registered(7)) => self.normalized(48.0),
            _ => 0.0,
        }
    }

    /// Its name.
    pub(crate) fn name(self) -> String {
        let of = |channel: u8, what: &str| format!("Channel {} {what}", channel + 1);
        match self {
            Self::Own(parameter) => parameter.name(),
            Self::Moved(channel, moved) => match moved {
                Moved::Controller(number) => of(channel, &format!("controller {number}")),
                Moved::Pressure => of(channel, "pressure"),
                Moved::Bend => of(channel, "bend"),
                Moved::Registered(number) => of(channel, &format!("registered controller {number}")),
            },
            Self::Program(channel) => of(channel, "program"),
            Self::Attention => "Attention".to_owned(),
        }
    }

    /// The text of a normalized value.
    pub(crate) fn text(self, normalized: f64) -> String {
        let value = self.plain(normalized);
        match self {
            Self::Own(parameter) => parameter.text(value),
            // As the instruments number them.
            Self::Program(_) => text::number(value + 1.0),
            _ => text::number(value),
        }
    }

    /// The normalized value of a text.
    pub(crate) fn value_of(self, given: &str) -> Option<f64> {
        let value = match self {
            Self::Own(parameter) => parameter.value_of(given)?,
            Self::Program(_) => text::leading_number(given)? - 1.0,
            _ => text::leading_number(given)?,
        };
        Some(self.normalized(value))
    }

    /// What it is to a host, of a part that has it or not: a supplement's parameters are hidden
    /// where the part's patch has none.
    pub(crate) fn flags(self, there: bool) -> i32 {
        match self {
            Self::Own(_) if !there => abi::IS_HIDDEN | abi::IS_READ_ONLY,
            Self::Own(parameter) if matches!(parameter.kind(), Kind::Choice(_)) => abi::CAN_AUTOMATE | abi::IS_LIST,
            Self::Own(_) => abi::CAN_AUTOMATE,
            Self::Moved(..) => 0,
            Self::Program(_) => abi::IS_LIST | abi::IS_PROGRAM_CHANGE,
            Self::Attention => abi::IS_HIDDEN | abi::IS_READ_ONLY,
        }
    }
}

/// The program that a normalized value stands for.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a number from 0 to 127 converts to its integer part"
)]
fn program(normalized: f64) -> u8 {
    (normalized.clamp(0.0, 1.0) * f64::from(PROGRAMS)).at_most(127.0) as u8
}

/// A whole number of a few steps as an integer.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a whole number of a few hundred at the most converts exactly"
)]
fn small(steps: f64) -> i32 {
    steps as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_has_a_place_and_an_identifier() {
        for (parts, operators) in [(1, 6), (2, 6), (5, 6), (2, 9)] {
            let extent = Extent::new(parts, operators);
            let all: Vec<Target> = (0..).map_while(|place| Target::at(place, extent)).collect();
            assert_eq!(all, Target::all(extent).collect::<Vec<Target>>());
            assert_eq!(all.len(), Target::count(extent));
            assert_eq!(all.len(), Parameter::count(extent) + 16 * (128 + 3 + 3) + 1);
            assert_eq!(all.last(), Some(&Target::Attention));
            assert_eq!(Target::at(all.len(), extent), None);
            let mut ids: Vec<u32> = all.iter().map(|target| target.id()).collect();
            for (&target, &id) in all.iter().zip(&ids) {
                // A host keeps those from 2³¹ on for itself.
                assert!(id < 1 << 31, "{target:?}");
                assert_eq!(Target::of(id, extent), Some(target));
            }
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), all.len());
        }
        // Of a part, a channel, a controller, an edge and an area that there are not.
        for id in [
            3 << 18 | 1 << 28,
            18 << 18,
            1023 << 18,
            1 << 18 | 0x83,
            1 << 18 | 0x101,
            17 << 18 | 1,
            7 << 28 | 6,
            1 << 31,
            u32::MAX,
        ] {
            assert_eq!(Target::of(id, Extent::new(2, 6)), None, "{id:x}");
        }
        // The first channel's first controller, and what comes after the last channel's.
        let [first, last] = [1 << 18, 17 << 18].map(|id| Target::of(id, Extent::new(2, 6)));
        assert_eq!(first, Some(Target::Moved(0, Moved::Controller(0))));
        assert_eq!(last, Some(Target::Attention));
    }

    #[test]
    fn a_value_is_as_far_along_its_scale() {
        for target in Target::all(Extent::new(1, 6)) {
            let (initial, steps) = (target.initial(), target.steps());
            assert!((0.0..=1.0).contains(&initial), "{target:?}");
            for step in 0..=steps {
                let value = if steps > 0 {
                    f64::from(step) / f64::from(steps)
                } else {
                    0.25
                };
                let plain = target.plain(value);
                assert!(
                    (target.normalized(plain) - value).abs() < 1e-15,
                    "{target:?} at {value}"
                );
                // It reads back as a value of the same text.
                let text = target.text(value);
                let read = target.value_of(&text).expect("a value");
                assert_eq!(target.text(read), text, "{target:?} at {value}");
            }
        }
        let bend = Target::Moved(3, Moved::Bend);
        assert_eq!([0.0, 0.5, 1.0].map(|x| bend.plain(x)), [-1.0, 0.0, 1.0]);
        let program = Target::Program(0);
        // Each program has as much of the way as the others.
        assert_eq!(
            [0.0, 0.1, 0.5, 0.9, 1.0].map(|x| program.plain(x)),
            [0.0, 12.0, 64.0, 115.0, 127.0]
        );
        assert_eq!(
            (program.text(0.0), program.value_of("128")),
            ("1".to_owned(), Some(1.0))
        );
    }
}

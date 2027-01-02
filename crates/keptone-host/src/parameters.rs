// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameters that a host sees (docs/DESIGN.md §7.4): each part's and three that belong to
//! no part, their identifiers, names and paths, their ranges, their texts, and what a value
//! beyond its scale is to a host.
//!
//! A host knows a value as the binary64 that the part holds, of its parameter's [`Kind`]: a
//! number as it is, an integer as itself, an enumeration's name by its index and a switch as 0
//! or 1. The names and the texts allocate, and are the main thread's to ask for; the rest is
//! for either thread.

use keptone_math::MinMax;
use keptone_model::id::{Area, Kind, ParameterId, PartParameter, SystemParameter};
use keptone_model::part::Part;
use keptone_model::settings::{self, SPECS};

use crate::io::narrowed;
use crate::text;

/// A parameter that a host sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Parameter {
    /// `output.gain` (docs/MATH.md §14).
    Gain,
    /// `tuning.a4_hz` (MATH §2.1).
    A4,
    /// The system set-up's master tune (MATH §2.4).
    MasterTune,
    /// One of a part's, by the part's index, 0 for the first.
    Part(u16, PartParameter),
}

/// Those that belong to no part, which a host sees before the parts'.
const OF_NO_PART: [Parameter; 3] = [Parameter::Gain, Parameter::A4, Parameter::MasterTune];

/// The most voices of a part's note limit that a host's control reaches.
const NOTE_LIMIT: f64 = 128.0;

/// How far the parameters go that a host sees: so many parts, and so many operators in each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Extent {
    parts: u16,
    operators: usize,
}

impl Extent {
    /// That of so many parts, each played by so many operators: of those that have parameters
    /// ([`ParameterId::PARTS`], [`PartParameter::OPERATORS`]), and of the six operators of a voice at the least,
    /// which every patch has.
    #[must_use]
    pub fn new(parts: usize, operators: usize) -> Self {
        Self {
            parts: u16::try_from(parts).unwrap_or(u16::MAX).min(ParameterId::PARTS),
            operators: operators.clamp(OF_A_VOICE, PartParameter::OPERATORS),
        }
    }

    /// How many parts there are.
    #[must_use]
    pub const fn parts(self) -> u16 {
        self.parts
    }

    /// How many operators each of them has.
    #[must_use]
    pub const fn operators(self) -> usize {
        self.operators
    }

    /// How many parameters each of them has.
    #[must_use]
    pub fn of_a_part(self) -> usize {
        PartParameter::count(self.operators)
    }

    /// Whether each of another one's parameters is one of its own.
    pub(crate) const fn has(self, other: Self) -> bool {
        self.parts >= other.parts && self.operators >= other.operators
    }

    /// The same with so many operators in each part at the least.
    pub(crate) fn with_operators(self, least: usize) -> Self {
        Self::new(usize::from(self.parts), self.operators.max(least))
    }
}

/// How many operators a voice has, which every patch has.
pub(crate) const OF_A_VOICE: usize = 6;

impl Parameter {
    /// How many a host sees.
    #[must_use]
    pub fn count(extent: Extent) -> usize {
        OF_NO_PART.len() + usize::from(extent.parts) * extent.of_a_part()
    }

    /// Those that a host sees: those of no part, and then each part's in the order of their identifiers.
    pub fn all(extent: Extent) -> impl Iterator<Item = Self> {
        let of = move |part| PartParameter::all(extent.operators).map(move |parameter| Self::Part(part, parameter));
        OF_NO_PART.into_iter().chain((0..extent.parts).flat_map(of))
    }

    /// The one at a place among them.
    #[must_use]
    pub fn at(place: usize, extent: Extent) -> Option<Self> {
        let Some(place) = place.checked_sub(OF_NO_PART.len()) else {
            return OF_NO_PART.get(place).copied();
        };
        let count = extent.of_a_part();
        let part = u16::try_from(place / count).ok().filter(|&part| part < extent.parts)?;
        let parameter = PartParameter::at(place % count, extent.operators)?;
        Some(Self::Part(part, parameter))
    }

    /// Its place among those that a host sees ([`Parameter::at`]), none where it is none of them.
    #[must_use]
    pub fn place(self, extent: Extent) -> Option<usize> {
        match self {
            Self::Gain => Some(0),
            Self::A4 => Some(1),
            Self::MasterTune => Some(2),
            Self::Part(part, parameter) => {
                let own = parameter.index(extent.operators).filter(|_| part < extent.parts)?;
                Some(OF_NO_PART.len() + usize::from(part) * extent.of_a_part() + own)
            }
        }
    }

    /// How many operators a patch has at the least where it has this one.
    pub(crate) fn operators(self) -> usize {
        let Self::Part(_, own) = self else {
            return OF_A_VOICE;
        };
        let edge = || own.edge().map(|(from, to)| from.max(to));
        let last = own.of_operator().map(|(operator, _)| operator).or_else(edge);
        last.map_or(OF_A_VOICE, |last| OF_A_VOICE.max(last + 1))
    }

    /// The one that an identifier names, however many parts and operators there are.
    #[must_use]
    pub fn named(id: ParameterId) -> Option<Self> {
        let of_no_part = OF_NO_PART.into_iter().find(|parameter| parameter.id() == id);
        of_no_part.or_else(|| {
            let parameter = PartParameter::new(id.area(), id.number())?;
            Some(Self::Part(id.part(), parameter))
        })
    }

    /// The one that an identifier names among those that a host sees.
    #[must_use]
    pub fn of(id: ParameterId, extent: Extent) -> Option<Self> {
        Self::named(id).filter(|parameter| parameter.place(extent).is_some())
    }

    /// The number of the setting that it is, none where it is none.
    #[must_use]
    pub const fn setting(self) -> Option<u16> {
        match self {
            Self::Gain => Some(settings::OUTPUT_GAIN),
            Self::A4 => Some(settings::A4_HZ),
            Self::MasterTune | Self::Part(..) => None,
        }
    }

    /// Its identifier, which never changes.
    #[must_use]
    pub fn id(self) -> ParameterId {
        match self {
            Self::Gain => setting(settings::OUTPUT_GAIN),
            Self::A4 => setting(settings::A4_HZ),
            Self::MasterTune => SystemParameter::MASTER_TUNE.id(),
            Self::Part(part, parameter) => parameter.id(part),
        }
    }

    /// What values it takes, `output.gain` and `tuning.a4_hz` those of the scales that a host
    /// is given.
    #[must_use]
    pub fn kind(self) -> Kind {
        match self {
            Self::Gain => Kind::Number(2.0),
            Self::A4 => Kind::Number(480.0),
            Self::MasterTune => SystemParameter::MASTER_TUNE.kind(),
            Self::Part(_, parameter) => parameter.kind(),
        }
    }

    /// The ends of the range that a host is given: a number's scale, an integer's, an
    /// enumeration's indices, a switch's 0 and 1, and where a number has no scale of an
    /// instrument's, what suits a control.
    #[must_use]
    pub fn range(self) -> (f64, f64) {
        if self == Self::A4 {
            return (400.0, 480.0);
        }
        match self.kind() {
            Kind::Number(most) => (0.0, most),
            Kind::Signed(most) => (-most, most),
            Kind::Integer(least, most) => (f64::from(least), f64::from(most)),
            Kind::Numbered(last, _) => (1.0, f64::from(last) + 1.0),
            Kind::Choice(names) => (
                0.0,
                f64::from(u32::try_from(names.len().saturating_sub(1)).unwrap_or(u32::MAX)),
            ),
            Kind::Switch => (0.0, 1.0),
            Kind::Count => (0.0, NOTE_LIMIT),
        }
    }

    /// Whether it is a number, which takes any value on its scale and beyond it, and not one of
    /// a few, whole ones, as an integer's, a name's and a switch's are.
    #[must_use]
    pub fn is_number(self) -> bool {
        matches!(self.kind(), Kind::Number(_) | Kind::Signed(_))
    }

    /// Whether a host may modulate it for single notes: a number of a voice or the factor of an edge, which
    /// a note can take in a patch of its own, and not the LFO's speed and delay where the part's notes
    /// share one LFO, which `lfo.scope = voice` ends (MATH §6.5).
    #[must_use]
    pub fn is_modulated_by_notes(self, lfo_per_voice: bool) -> bool {
        match self {
            Self::Part(_, parameter) => match parameter.area() {
                Area::Voice => {
                    self.is_number() && (lfo_per_voice || !matches!(parameter.number(), LFO_SPEED | LFO_DELAY))
                }
                Area::Graph => true,
                _ => false,
            },
            _ => false,
        }
    }

    /// What it is as Keptone starts (MATH §13.5), a supplement's the least of its values, since
    /// no part has one then.
    #[must_use]
    pub fn initial(self) -> f64 {
        let setting = |number: u16| match SPECS.get(usize::from(number)).map(|spec| spec.default) {
            Some(settings::Value::Number(value)) => value,
            _ => 0.0,
        };
        match self {
            Self::Gain => setting(settings::OUTPUT_GAIN),
            Self::A4 => setting(settings::A4_HZ),
            Self::MasterTune => 0.0,
            Self::Part(part, parameter) => Part::initial(part == 0)
                .value(parameter)
                .unwrap_or_else(|| self.range().0),
        }
    }

    /// The value that a host is shown for one: itself, or its range's nearer end where it lies
    /// beyond it, for which a host has no place.
    #[must_use]
    pub fn shown(self, value: f64) -> f64 {
        let (least, most) = self.range();
        value.clamp(least, most)
    }

    /// Whether a number that a host gives stands for a value of it, whatever that is taken for
    /// ([`Parameter::taken`]): any finite one does, of A4 one above 0.
    #[must_use]
    pub fn has_one_for(self, given: f64) -> bool {
        given.is_finite() && (self != Self::A4 || given > 0.0)
    }

    /// Whether it takes a value as it is: a number any finite one, A4 one above 0, and what takes whole
    /// values alone one of these within its range.
    #[must_use]
    pub fn is_taken(self, given: f64) -> bool {
        self.has_one_for(given) && (self.is_number() || same(given, whole(given)) && self.takes(given))
    }

    /// Whether a whole value is one of its own: any count from 0 on, and else one within the range that
    /// a host is given.
    fn takes(self, given: f64) -> bool {
        let (least, most) = self.range();
        self.kind() == Kind::Count && given >= 0.0 || (least..=most).contains(&given)
    }

    /// What a value that a host gives changes one to, none where it changes nothing: where it is
    /// not finite, or a frequency for A4 that is not above 0, where it is the one that it has already,
    /// and where it is the end of the range that the host was shown for one beyond it, which some hosts
    /// write back as they were given it. Of a parameter that takes whole values alone it is the number's integer
    /// part, as CLAP defines a stepped parameter's value, or the next one where the number falls
    /// 2⁻¹⁰ short of it at most, by a host's roundings; and within the range.
    #[must_use]
    pub fn taken(self, value: f64, given: f64) -> Option<f64> {
        if !self.has_one_for(given) || same(given, self.shown(value)) {
            return None;
        }
        let given = if self.is_number() {
            given
        } else {
            self.shown(whole(given))
        };
        (!same(given, value)).then_some(given)
    }

    /// A value as a format has it whose values all lie from 0 to 1 \[VST3-PARAMETERS\]: its place in
    /// the range that a host is given, that of the nearer end for one beyond it. The value n of a
    /// parameter that takes the whole ones 0 to N lies at n/N.
    #[must_use]
    pub fn normalized(self, value: f64) -> f64 {
        let (least, most) = self.range();
        // The range of a name that is the only one of its kind would be a point.
        if most > least {
            (self.shown(value) - least) / (most - least)
        } else {
            0.0
        }
    }

    /// The value that a normalized one stands for, which is taken from 0 to 1: a number's as far
    /// along its range, and of a parameter that takes the whole ones 0 to N the one of number
    /// min(N, ⌊x(N + 1)⌋), as the format defines it, so that each has as much of the way as the
    /// others.
    #[must_use]
    pub fn plain(self, normalized: f64) -> f64 {
        let (least, most) = self.range();
        let (span, normalized) = (most - least, normalized.clamp(0.0, 1.0));
        least
            + if self.is_number() {
                normalized * span
            } else {
                (normalized * (span + 1.0)).floor().at_most(span)
            }
    }

    /// What a normalized value that a host gives changes one to, as [`Parameter::taken`] has it of a
    /// value on the parameter's scale: none for the one that the host was given for it, whose way to
    /// that and back may round.
    #[must_use]
    pub fn taken_normalized(self, value: f64, given: f64) -> Option<f64> {
        if !given.is_finite() || same(given, self.normalized(value)) {
            return None;
        }
        Some(self.plain(given)).filter(|&given| !same(given, value))
    }

    /// A value as a format has it whose values are of 32 bits: the nearest to the one that a host is
    /// shown.
    #[must_use]
    pub fn narrowed(self, value: f64) -> f32 {
        narrowed(self.shown(value))
    }

    /// What a value of such a format that a host gives changes one to, as [`Parameter::taken`] has it:
    /// none for the one that the host was given for it.
    #[must_use]
    pub fn taken_narrowed(self, value: f64, given: f64) -> Option<f64> {
        if same(given, f64::from(self.narrowed(value))) {
            return None;
        }
        self.taken(value, given)
    }

    /// Its name, which says enough by itself, the part's number before it from the second part
    /// on, since some hosts show no path.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Gain => "Output gain".to_owned(),
            Self::A4 => "A4".to_owned(),
            Self::MasterTune => "Master tune".to_owned(),
            Self::Part(0, parameter) => label(parameter),
            Self::Part(part, parameter) => format!("{}: {}", u32::from(part) + 1, label(parameter)),
        }
    }

    /// Its place among the others, its part and what of it it belongs to, `/` between them;
    /// empty for those that belong to no part.
    #[must_use]
    pub fn path(self) -> String {
        let Self::Part(part, parameter) = self else {
            return String::new();
        };
        let part = format!("Part {}", u32::from(part) + 1);
        match place(parameter) {
            place if place.is_empty() => part,
            place => format!("{part}/{place}"),
        }
    }

    /// A value's text: a number in the steps of its scale, with three decimals at most, and
    /// beside it what the instruments' displays show in its place, where they do; or a name.
    /// One that the parameter does not take, between two whole ones or past its ends, has the
    /// text of the one that it is taken for ([`Parameter::taken`]). It reads back
    /// ([`Parameter::value_of`]) as a value of the same text.
    #[must_use]
    pub fn text(self, value: f64) -> String {
        let value = match self.kind() {
            Kind::Number(_) | Kind::Signed(_) => value,
            // A limit beyond what a control reaches is a limit all the same.
            Kind::Count => whole(value).clamp(0.0, f64::INFINITY),
            _ => self.shown(whole(value)),
        };
        let number = text::number(value);
        // What stands beside the number is what the number, as it is written, shows.
        let value = text::leading_number(&number).unwrap_or(value);
        match self.kind() {
            Kind::Choice(names) => index(value)
                .and_then(|index| names.get(index))
                .map_or(number, |name| (*name).to_owned()),
            Kind::Switch => if value > 0.5 { "on" } else { "off" }.to_owned(),
            Kind::Numbered(last, name) if value > f64::from(last) => name.to_owned(),
            Kind::Count if value == 0.0 => "0 (none)".to_owned(),
            _ => match self.beside(value) {
                Some(beside) => format!("{number} ({beside})"),
                None => match self {
                    Self::A4 => format!("{number} Hz"),
                    Self::MasterTune => format!("{number} cents"),
                    _ => number,
                },
            },
        }
    }

    /// The value that a text gives: a name of the parameter's, a key's name where its text has
    /// one beside the number, or the number that the text begins with; none where the text
    /// gives none or the parameter does not take it.
    #[must_use]
    pub fn value_of(self, given: &str) -> Option<f64> {
        let word = given.trim();
        let named = match self.kind() {
            Kind::Choice(names) => names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(word))
                .and_then(|index| u32::try_from(index).ok())
                .map(f64::from),
            Kind::Numbered(last, name) if word.eq_ignore_ascii_case(name) => Some(f64::from(last) + 1.0),
            Kind::Switch if word.eq_ignore_ascii_case("on") => Some(1.0),
            Kind::Switch if word.eq_ignore_ascii_case("off") => Some(0.0),
            _ => self
                .key_at_0()
                .and_then(|first| Some(f64::from(text::leading_key(word)?.checked_sub(first)?))),
        };
        let value = named.or_else(|| text::leading_number(word))?;
        if self.is_number() {
            return Some(value);
        }
        let (least, most) = match self.kind() {
            // A limit beyond what a control reaches is a limit all the same.
            Kind::Count => (0.0, f64::INFINITY),
            _ => self.range(),
        };
        Some(value.round_ties_even()).filter(|value| (least..=most).contains(value))
    }

    /// What the instruments' displays show in a number's place: the name of a key of the break
    /// point, of the transposition's C and of the ends of a part's keys, the detune about 0,
    /// and a channel's or a group's number from 1.
    fn beside(self, value: f64) -> Option<String> {
        if let Some(first) = self.key_at_0() {
            let whole = value.fract() == 0.0 && value.abs() < 1000.0;
            return whole.then(|| text::key(first + small(value)));
        }
        let Self::Part(_, parameter) = self else {
            return None;
        };
        if matches!(parameter.of_operator(), Some((_, DETUNE))) {
            let offset = value - 7.0;
            let sign = if offset > 0.0 { "+" } else { "" };
            return Some(format!("{sign}{}", text::number(offset)));
        }
        match (parameter.area(), parameter.number()) {
            (Area::Part, GROUP) => Some(format!("group {}", text::number(value + 1.0))),
            (Area::Part, CHANNEL) => Some(format!("channel {}", text::number(value + 1.0))),
            _ => None,
        }
    }

    /// The key of MIDI's numbers that a value of 0 stands for, where its values stand for keys:
    /// the break point's A-1 and the transposition's C1, as the DX7 shows them, and the first
    /// of the keys that end a part's range.
    fn key_at_0(self) -> Option<i32> {
        let Self::Part(_, parameter) = self else {
            return None;
        };
        match (parameter.area(), parameter.number()) {
            _ if matches!(parameter.of_operator(), Some((_, BREAK_POINT))) => Some(21),
            (Area::Voice, TRANSPOSE) => Some(36),
            (Area::Part, LOWEST_KEY | HIGHEST_KEY) => Some(0),
            _ => None,
        }
    }
}

/// The voice's numbers (docs/STATE-FORMAT.md §5.1): two among an operator's, and three of the
/// voice's own.
const BREAK_POINT: u8 = 8;
const DETUNE: u8 = 20;
const LFO_SPEED: u32 = 137;
const LFO_DELAY: u32 = 138;
const TRANSPOSE: u32 = 144;

/// Numbers of what a part has of its own (§5.5).
const GROUP: u32 = 2;
const CHANNEL: u32 = 3;
const LOWEST_KEY: u32 = 4;
const HIGHEST_KEY: u32 = 5;

/// The identifier of a setting.
fn setting(number: u16) -> ParameterId {
    // Every setting's number is one of its area's.
    ParameterId::new(Area::Setting, 0, u32::from(number)).unwrap_or(SystemParameter::MASTER_TUNE.id())
}

/// Whether two values are one.
#[expect(
    clippy::float_cmp,
    reason = "a value that a host writes back is the one that it was given"
)]
fn same(a: f64, b: f64) -> bool {
    a == b
}

/// By how much a number that a host means to be whole may fall short of it by the host's own
/// roundings, as where it keeps a parameter's place in its range in 32 bits.
const SHORT: f64 = 1.0 / 1024.0;

/// The whole value that a number stands for where a parameter takes no other: its integer part,
/// as CLAP defines a stepped parameter's value, but the next one out where it falls [`SHORT`] of
/// that at most.
fn whole(value: f64) -> f64 {
    (value + SHORT.copysign(value)).trunc()
}

/// A whole value from 0 on as an index.
fn index(value: f64) -> Option<usize> {
    (0..=u8::MAX)
        .find(|&index| same(f64::from(index), value))
        .map(usize::from)
}

/// A whole value within ±1000 as an integer.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a whole number within ±1000 converts exactly"
)]
fn small(value: f64) -> i32 {
    value as i32
}

/// A part's parameter in words, from its name that never changes (docs/STATE-FORMAT.md §5):
/// `voice.op6.eg.rate.1` is `OP6 EG rate 1`. The supplement's say that they are, since the
/// voice and the function data have parameters of the same words, and the graph's, since two
/// operators alone say little: `graph.op6.to.op5` is `Graph OP6 to OP5`.
fn label(parameter: PartParameter) -> String {
    if (parameter.area(), parameter.number()) == (Area::Part, 0) {
        return "Part on".to_owned();
    }
    let name = parameter.name();
    let own = name.split_once('.').map_or("", |(_, own)| own);
    let kept = if matches!(parameter.area(), Area::Supplement | Area::Graph) {
        &name
    } else {
        own
    };
    let words: Vec<String> = kept.split(['.', '_']).map(word).collect();
    capitalized(&words.join(" "))
}

/// A word of a name as it is shown.
fn word(word: &str) -> String {
    match word {
        "eg" | "lfo" => word.to_ascii_uppercase(),
        "assign" => "to".to_owned(),
        _ if word
            .strip_prefix("op")
            .is_some_and(|number| number.parse::<usize>().is_ok()) =>
        {
            word.to_ascii_uppercase()
        }
        _ => word.to_owned(),
    }
}

/// A text with its first letter a capital.
fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_ascii_uppercase().to_string() + letters.as_str()
    })
}

/// What of its part a parameter belongs to, `/` between its parts, empty for what a part has of
/// its own.
fn place(parameter: PartParameter) -> String {
    let name = parameter.name();
    let words: Vec<&str> = name.split('.').collect();
    let own = |words: &str| capitalized(&words.replace('_', " "));
    match (parameter.area(), &words[1..]) {
        (Area::Voice, [operator, rest @ ..]) if operator.starts_with("op") && !rest.is_empty() => {
            let group = match rest[0] {
                "eg" => "/EG",
                "break_point" | "left_depth" | "right_depth" | "left_curve" | "right_curve" | "rate_scaling" => {
                    "/Scaling"
                }
                _ => "",
            };
            format!("{}{group}", operator.to_ascii_uppercase())
        }
        (Area::Voice, ["pitch_eg", ..]) => "Pitch EG".to_owned(),
        (Area::Voice, ["lfo", ..]) => "LFO".to_owned(),
        (Area::Voice, _) => "Voice".to_owned(),
        (Area::Function, [controller, _, ..]) => format!("Function/{}", own(controller)),
        (Area::Function, _) => "Function".to_owned(),
        (Area::Supplement, [group, _, ..]) if group.starts_with("op") => {
            format!("Supplement/{}", group.to_ascii_uppercase())
        }
        (Area::Supplement, [controller, _, ..]) => format!("Supplement/{}", own(controller)),
        (Area::Supplement, _) => "Supplement".to_owned(),
        (Area::Controller, _) => "Controllers".to_owned(),
        (Area::Graph, _) => "Graph".to_owned(),
        _ => String::new(),
    }
}

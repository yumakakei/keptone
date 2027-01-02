// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a part's values do, as numbers with units (docs/UI.md §0, §4): how loud an operator is, by
//! how many radians it modulates another one, how long a segment of its envelope takes.
//!
//! The engine's own functions work each of them out, from the part with everything in it that has a
//! say in the matter, so that the editor has no formula of its own. By the same functions the value
//! is found that comes to a number that a user types ([`Quantity::value_at`], [`typed`]).

use crate::course::Course;
use crate::plot::Times;
use crate::wiring;
use crate::words::Language;
use keptone_engine::configuration::Configuration;
use keptone_engine::control;
use keptone_engine::eg::envelope;
use keptone_engine::graph::evaluation::Plan;
use keptone_engine::level::{self, Side};
use keptone_engine::peg;
use keptone_engine::pitch::{self, TwelveTet};
use keptone_engine::time::Instant;
use keptone_engine::{eg, feedback, lfo, portamento};
use keptone_host::parameters::Parameter;
use keptone_host::text::number;
use keptone_math::{MinMax, log2};
use keptone_model::graph::{Graph, Kind};
use keptone_model::id::{self, Area, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::voice::{Mode, Operator, Value, Voice};

/// The key at which what depends on one is worked out: A4.
const KEY: f64 = 69.0;

/// The ends of a piano's keyboard, A0 and C8, at which the keyboard's scaling is.
const ENDS: [f64; 2] = [21.0, 108.0];

/// The decibels of a step of an operator's level, of which an octave of gain has 256 (MATH §3.4).
pub(crate) const DECIBELS: f64 = 20.0 * core::f64::consts::LOG10_2 / 256.0;

/// What a number measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A level over another.
    Decibel,
    /// A phase.
    Radian,
    /// A frequency over that of the key.
    Ratio,
    /// A frequency.
    Hertz,
    /// A time.
    Second,
    /// A pitch over another, a hundredth of a semitone.
    Cent,
    /// The same, a twelfth of an octave.
    Semitone,
    /// A share.
    Percent,
}

/// What an operator does, a loop, the LFO or a voice as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quantity {
    /// An operator's level where its envelope is highest, over full scale (MATH §3.3).
    Level(usize),
    /// The same as the most by which it modulates another operator's phase (MATH §8.2).
    Index(usize),
    /// An operator's frequency over its key's (MATH §2.2).
    Ratio(usize),
    /// Its frequency at A4 (MATH §2.2, §2.3).
    Frequency(usize),
    /// What its FINE adds to its ratio.
    Fine(usize),
    /// What its detune adds to its pitch at A4.
    Detune(usize),
    /// How long a segment of its envelope takes at A4 (MATH §4).
    Segment(usize, usize),
    /// A level of its envelope over its highest.
    Stage(usize, usize),
    /// What the keyboard's scaling adds to its level at the lower end of a piano's keyboard or at the
    /// upper one (MATH §3.2).
    Scaling(usize, usize),
    /// How much softer it is at the softest velocity than at the hardest (MATH §3.2).
    Velocity(usize),
    /// How far the LFO takes its level down (MATH §7.2).
    Tremolo(usize),
    /// By how much the output that a line takes from one operator to another moves that one's phase at the most, the other
    /// way round below 0 (MATH §8.2, §8.4).
    Line(usize, usize),
    /// The gain of the feedback's loop where its operators' envelopes are highest, β (MATH §9.1, §9.6).
    Loop,
    /// The same with its operators at full level.
    FullLoop,
    /// How long a segment of the pitch's envelope takes (MATH §5).
    PitchSegment(usize),
    /// A level of the pitch's envelope.
    PitchStage(usize),
    /// The LFO's frequency (MATH §6.1).
    LfoFrequency,
    /// How long the LFO waits after a key (MATH §6.4).
    LfoWait,
    /// How long it takes to its whole depth after that.
    LfoRise,
    /// How far the LFO takes the pitch to either side (MATH §2.4).
    Vibrato,
    /// By how much the keys are moved (MATH §2.1).
    Transposition,
    /// How far the bend goes (MATH §2.4).
    Bend,
    /// How far it goes at once, where it goes in steps.
    BendStep,
    /// How long a glide over an octave takes (MATH §7.3).
    Glide,
    /// By how much a part moves its notes (MATH §2.1).
    Shift,
    /// What a part's volume takes from its level (MATH §14).
    Volume,
    /// What its expression takes from that.
    Expression,
}

/// What the quantities take beside the part.
#[derive(Debug, Clone)]
pub struct Terms {
    configuration: Configuration,
    /// The pitch of A4, with the master tune in it.
    pitch: f64,
    /// How the plots of the envelopes have the time.
    pub times: Times,
    /// How many operators play, of which all that there is of a part is to see.
    pub operators: usize,
}

impl Terms {
    /// Those of a state's settings, with A4 in hertz and the master tune in cents as they are now:
    /// where the engine refuses the settings its defaults, which it takes.
    #[must_use]
    pub fn new(settings: &Settings, a4_hz: f64, master_tune: f64) -> Option<Self> {
        // No quantity depends on the rate.
        let taken = |settings: &Settings| Configuration::new(settings, 48_000.0).ok();
        Some(Self {
            configuration: taken(settings).or_else(|| taken(&Settings::default()))?,
            pitch: TwelveTet::new(a4_hz).a4() + master_tune / 1_200.0,
            times: Times::default(),
            operators: 6,
        })
    }

    /// The graph that a part plays with that many operators.
    pub(crate) fn graph_of(&self, part: &Part) -> Graph {
        part.patch.graph().of(self.operators)
    }

    /// What operators' envelopes go by, whose instants count seconds.
    pub(crate) const fn of_envelopes(&self) -> envelope::Settings {
        envelope::Settings {
            sample_rate: 1.0,
            ..self.configuration.envelope
        }
    }

    /// By how many decibels the LFO takes an operator's level down at the most.
    pub(crate) fn deepest(&self) -> f64 {
        DECIBELS * self.configuration.am_max_steps
    }
}

/// The instant from which a time counts, in seconds, as at an engine of one sample a second.
const START: Instant = Instant::at(0);

impl Quantity {
    /// Its unit.
    #[must_use]
    pub const fn unit(self) -> Unit {
        match self {
            Self::Level(_)
            | Self::Stage(..)
            | Self::Scaling(..)
            | Self::Velocity(_)
            | Self::Tremolo(_)
            | Self::Volume
            | Self::Expression => Unit::Decibel,
            Self::Index(_) | Self::Line(..) | Self::Loop | Self::FullLoop => Unit::Radian,
            Self::Ratio(_) => Unit::Ratio,
            Self::Frequency(_) | Self::LfoFrequency => Unit::Hertz,
            Self::Fine(_) => Unit::Percent,
            Self::Detune(_) | Self::PitchStage(_) | Self::Vibrato => Unit::Cent,
            Self::Segment(..) | Self::PitchSegment(_) | Self::LfoWait | Self::LfoRise | Self::Glide => Unit::Second,
            Self::Transposition | Self::Bend | Self::BendStep | Self::Shift => Unit::Semitone,
        }
    }

    /// What an operator's output level does, the first of all what the operator is there for: how loud it is
    /// where it is heard, and by how much it modulates others where it is not.
    #[must_use]
    pub fn of_level(number: usize, part: &Part) -> [Self; 2] {
        if part.patch.graph().carriers().contains(&number) {
            [Self::Level(number), Self::Index(number)]
        } else {
            [Self::Index(number), Self::Level(number)]
        }
    }

    /// Its value in a part: −∞ for the level of what is silent, and ∞ for the time of what never ends.
    #[must_use]
    pub fn of(self, part: &Part, terms: &Terms) -> f64 {
        let voice = &part.patch.voice;
        let operator = |number: usize, says: &dyn Fn(&Operator) -> f64| says(part.patch.operator(number));
        match self {
            Self::Level(number) => operator(number, &|own| decibels(highest(own))),
            Self::Index(number) => operator(number, &|own| index(highest(own))),
            Self::Ratio(number) => operator(number, &|own| pitch::ratio(own.coarse.get(), own.fine.get())),
            Self::Frequency(number) => operator(number, &|own| frequency(own, terms)),
            Self::Fine(number) => operator(number, &|own| own.fine.get()),
            Self::Detune(number) => operator(number, &|own| 1_200.0 * detune(own, terms)),
            Self::Segment(number, segment) => {
                operator(number, &|own| length_of(&Course::of_operator(own, KEY, terms), segment))
            }
            Self::Stage(number, stage) => operator(number, &|own| {
                let level = own.envelope.levels.get(stage).map_or(f64::NAN, |level| level.get());
                let below = |level| level::envelope(level).unwrap_or(f64::NEG_INFINITY);
                DECIBELS * (below(level) - below(99.0))
            }),
            // 32 of the level's steps for each of the scaling's.
            Self::Scaling(number, end) => operator(number, &|own| {
                ENDS.get(end)
                    .map_or(f64::NAN, |&key| 32.0 * DECIBELS * scaling(own, key).value)
            }),
            Self::Velocity(number) => operator(number, &|own| of_velocity(own, 0.0) - of_velocity(own, 127.0)),
            Self::Tremolo(number) => operator(number, &|own| -tremolo(own, voice, terms, -1.0)),
            Self::Line(from, to) => {
                let factor = part.patch.factors.get(from, to);
                let share = match wiring::kind_of(&part.patch.graph(), from, to) {
                    Some(Kind::Feedback) => factor * feedback::kappa(voice.feedback.get()),
                    _ => factor,
                };
                operator(from, &|own| share * index(highest(own)))
            }
            Self::Loop | Self::FullLoop => largest(loops_of(self, (part, terms))),
            Self::PitchSegment(segment) => length_of(&Course::of_pitch(&voice.pitch_envelope), segment),
            Self::PitchStage(stage) => {
                let level = voice.pitch_envelope.levels.get(stage);
                level.map_or(f64::NAN, |level| 1_200.0 * peg::level(level.get()))
            }
            Self::LfoFrequency => lfo::frequency(voice.lfo.speed.get()),
            Self::LfoWait => lfo::stages(voice.lfo.delay.get()).map_or(0.0, |stages| stages.0),
            Self::LfoRise => lfo::stages(voice.lfo.delay.get()).map_or(0.0, |stages| stages.1),
            Self::Vibrato => {
                let depth = control::modulation(voice.lfo.pitch_depth.get(), 1.0, control::controllers(&[]));
                1_200.0 * control::pitch_sensitivity(voice.pitch_sensitivity.get()) * depth.value
            }
            Self::Transposition => voice.transpose.get() - 24.0,
            Self::Shift => part.note_shift.get(),
            Self::Volume => squared(part.controllers.volume.get()),
            Self::Expression => squared(part.controllers.expression.get()),
            Self::Bend => control::bend(
                1.0,
                part.function.pitch_bend_range.get(),
                part.function.pitch_bend_step.get(),
            ),
            Self::BendStep => part.function.pitch_bend_step.get(),
            Self::Glide => glide(part.function.portamento_time.get()),
        }
    }
}

impl Quantity {
    /// Its value in a part as the editor writes it: a loop's gain by its letter, and everything else with its unit.
    #[must_use]
    pub fn text(self, part: &Part, terms: &Terms, language: Language) -> String {
        self.text_of(self.of(part, terms), language)
    }

    /// The same of any value.
    #[must_use]
    pub fn text_of(self, value: f64, language: Language) -> String {
        let unit = self.unit();
        // From 1 on there is no such number of loops by which several outputs come back.
        let gain = || match value {
            f64::INFINITY => "\u{3b2} \u{2265} 1".to_owned(),
            _ => format!("\u{3b2} {}", unit.number(value)),
        };
        match self {
            Self::Loop => gain(),
            Self::FullLoop => language.with("full level {1}", &[&gain()]),
            _ => unit.said(value, language),
        }
    }
}

impl Quantity {
    /// The same with when or where it is so much.
    #[must_use]
    pub fn whole_text(self, part: &Part, terms: &Terms, language: Language) -> String {
        let text = self.text(part, terms, language);
        match self.when(part) {
            Some(when) => language.with(when, &[&text]),
            None => text,
        }
    }

    /// When or where it is so much, or what it is that is; none where it is so always.
    fn when(self, part: &Part) -> Option<&'static str> {
        let is_fixed = |own: usize| part.patch.operator(own).mode == Mode::Fixed;
        Some(match self {
            Self::Index(_) | Self::Line(..) => "index {1}",
            Self::Level(_) => "{1} at full envelope",
            Self::Frequency(own) if is_fixed(own) => "{1} at every key",
            Self::Frequency(_) | Self::Segment(..) => "{1} at A4",
            Self::Scaling(_, 0) => "{1} at A0",
            Self::Scaling(..) => "{1} at C8",
            Self::Velocity(_) => "{1} at the softest",
            Self::Tremolo(_) => "{1} at the most",
            Self::LfoWait => "{1} of waiting",
            Self::LfoRise => "{1} to its whole depth",
            Self::Vibrato | Self::Bend => "{1} to either side",
            Self::Glide => "{1} an octave",
            _ => return None,
        })
    }

    /// How far it has gone from one value to another, in what tells the most of that: a loop's gain and an index in
    /// decibels, a frequency in semitones and a time as a multiple. None where the one or the other says nothing.
    #[must_use]
    pub fn change(self, before: f64, now: f64) -> Option<String> {
        let octaves = |now: f64| Some(log2(now / before)).filter(|octaves| before > 0.0 && octaves.is_finite());
        match self.unit() {
            unit @ (Unit::Decibel | Unit::Cent | Unit::Semitone | Unit::Percent) => {
                Some(now - before).filter(|by| by.is_finite()).map(|by| unit.text(by))
            }
            Unit::Radian => octaves(now).map(|by| Unit::Decibel.text(256.0 * DECIBELS * by)),
            Unit::Ratio | Unit::Hertz => octaves(now).map(|by| Unit::Semitone.text(12.0 * by)),
            Unit::Second => octaves(now).map(|_| Unit::Ratio.short(now / before, 2)),
        }
    }
}

/// The scaling that an operator's level has at a key (MATH §3.2).
pub(crate) fn scaling(own: &Operator, key: f64) -> level::Scaling {
    let side = |curve, depth: Value<99>| Side {
        curve,
        depth: depth.get(),
    };
    let distance = level::distance(key, own.break_point.get());
    let left = side(own.left_curve, own.left_depth);
    level::keyboard_scaling(distance, left, side(own.right_curve, own.right_depth))
}

/// What a velocity adds to an operator's level, in decibels.
pub(crate) fn of_velocity(own: &Operator, velocity: f64) -> f64 {
    DECIBELS * level::velocity_offset(own.velocity_sensitivity.get(), velocity)
}

/// By how many decibels the LFO takes an operator's level down where its wave is somewhere from −1 to 1.
pub(crate) fn tremolo(own: &Operator, voice: &Voice, terms: &Terms, wave: f64) -> f64 {
    let depth = control::modulation(voice.lfo.amplitude_depth.get(), 1.0, control::controllers(&[]));
    let kept = control::kept(control::bias(&[]), depth, wave);
    let sensitivity = own.amplitude_sensitivity.get();
    DECIBELS * control::attenuation(terms.configuration.am_max_steps, sensitivity, kept)
}

/// By how many octaves an operator's envelope goes faster at a key than one whose rates no key scales.
pub(crate) fn faster(own: &Operator, key: f64, terms: &Terms) -> f64 {
    let settings = terms.of_envelopes();
    let speed = |scaling| eg::speed(eg::rate(0.0, scaling, key), settings.clock_hz, settings.rate_law);
    log2(speed(own.rate_scaling.get()) / speed(0.0))
}

/// The output level at which an operator has a gain where its envelope is highest and nothing else changes its level: a step
/// of that is 32 of its level's from 20 on (MATH §3.1), and is taken as much below that.
pub(crate) fn as_loud(gain: f64) -> f64 {
    let none = level::Scaling {
        value: 0.0,
        on_scale: 0.0,
    };
    let highest = level::offset(99.0, none, 0.0, 127.0).zip(level::envelope(99.0));
    let highest = highest.map_or(0.0, |(offset, highest)| level::total(highest, offset));
    // T of a gain, by the law that the engine has the other way round (MATH §3.4).
    let own = 256.0 * (log2(gain) + 14.0);
    99.0 - (highest - own) / 32.0
}

/// The level that an operator has at a key where its envelope is highest, in decibels over the highest that there is.
pub(crate) fn level_at(own: &Operator, key: f64) -> f64 {
    let none = level::Scaling {
        value: 0.0,
        on_scale: 0.0,
    };
    let [highest, there] = [(99.0, none), (own.output_level.get(), scaling(own, key))]
        .map(|(level, scaling)| level::offset(level, scaling, 0.0, 127.0));
    let over = there.zip(highest).map(|(there, highest)| there - highest);
    over.map_or(f64::NEG_INFINITY, |over| DECIBELS * over)
}

/// An operator's total level where its envelope is highest, by its output level alone: none where it is
/// silent.
fn highest(own: &Operator) -> Option<f64> {
    let none = level::Scaling {
        value: 0.0,
        on_scale: 0.0,
    };
    let offset = level::offset(own.output_level.get(), none, 0.0, 127.0)?;
    Some(level::total(level::envelope(99.0)?, offset))
}

/// A total level over full scale.
fn decibels(level: Option<f64>) -> f64 {
    level.map_or(f64::NEG_INFINITY, |level| DECIBELS * (level - level::FULL_SCALE))
}

/// The radians by which an operator of a total level modulates another one's phase at the most.
fn index(level: Option<f64>) -> f64 {
    level.map_or(0.0, |level| core::f64::consts::TAU * level::gain(level))
}

/// What an operator's detune adds to its pitch, in octaves.
fn detune(own: &Operator, terms: &Terms) -> f64 {
    match own.mode {
        Mode::Ratio => pitch::detune(own.detune.get(), terms.pitch),
        Mode::Fixed => pitch::fixed_detune(own.detune.get(), terms.configuration.fixed_detune),
    }
}

/// An operator's frequency at A4, in hertz.
fn frequency(own: &Operator, terms: &Terms) -> f64 {
    let (coarse, fine) = (own.coarse.get(), own.fine.get());
    match own.mode {
        Mode::Ratio => pitch::frequency(pitch::ratio(coarse, fine), terms.pitch + detune(own, terms)),
        Mode::Fixed => {
            let law = terms.configuration.fixed_detune;
            pitch::frequency(1.0, pitch::fixed_pitch(coarse, fine, own.detune.get(), law))
        }
    }
}

/// The time from an instant to another, in seconds, of which the second may never come.
fn time(from: Instant, to: Option<Instant>) -> f64 {
    to.map_or(f64::INFINITY, |to| to.samples_since(from))
}

/// How long a segment of an envelope takes, the last one from where the note holds: at infinity where it never ends.
fn length_of(course: &Course, segment: usize) -> f64 {
    let segment = u8::try_from(segment).unwrap_or(u8::MAX);
    let times = if segment < 3 {
        course.segment(segment)
    } else {
        // Where it never holds the key is never let go.
        let end = course.segment(2).map(|[_, end]| end).filter(|end| end.is_finite());
        end.and_then(|end| course.released(end).segment(segment))
    };
    times.map_or(f64::INFINITY, |[from, end]| end - from)
}

/// How long a glide over an octave takes at a TIME.
fn glide(time_of_it: f64) -> f64 {
    portamento::speed(time_of_it).map_or(0.0, |speed| {
        let glide = portamento::Glide::new(START, 1.0, speed, portamento::Unit::Octaves, 1.0);
        time(START, glide.end())
    })
}

/// The operators of a part's graph that are on loops, those together that are on common ones, and the gain of these loops
/// (MATH §9.6), each operator, by its number, at the index that a function gives it.
pub(crate) fn loops((part, terms): (&Part, &Terms), of: impl Fn(usize) -> f64) -> Vec<(Vec<usize>, f64)> {
    let gains = Plan::new(&terms.graph_of(part)).and_then(|mut plan| {
        plan.set_kappa(feedback::kappa(part.patch.voice.feedback.get()));
        plan.set_factors(|from, to| part.patch.factors.get(from, to));
        plan.loop_gains(of)
    });
    gains.unwrap_or_default()
}

/// The same at the operators' own levels, or at the full one.
pub(crate) fn loops_of(quantity: Quantity, (part, terms): (&Part, &Terms)) -> Vec<(Vec<usize>, f64)> {
    loops((part, terms), |number| match quantity {
        Quantity::FullLoop => index(Some(level::FULL_SCALE)),
        _ => index(highest(part.patch.operator(number))),
    })
}

/// The largest of their gains, 0 where there are none.
fn largest(loops: Vec<(Vec<usize>, f64)>) -> f64 {
    loops.into_iter().map(|(_, gain)| gain).fold(0.0, f64::at_least)
}

/// The largest of the gains of a part's loops.
pub(crate) fn loop_gain(own: (&Part, &Terms), of: impl Fn(usize) -> f64) -> f64 {
    largest(loops(own, of))
}

/// A number with as many figures as binary64 always has, fifteen of them, or fifteen decimals below 1.
#[must_use]
pub fn full(number: f64) -> String {
    let (mut decimals, mut least) = (15, 1.0);
    while decimals > 0 && number.abs() >= least {
        decimals -= 1;
        least *= 10.0;
    }
    as_shown(if number.abs() < least {
        format!("{number:.decimals$}")
    } else {
        format!("{number:.14e}")
    })
}

/// What a parameter's value does in a part, the first of all what is shown beside it; nothing where the
/// value says all of it.
#[must_use]
pub fn of(parameter: PartParameter, part: &Part) -> Vec<Quantity> {
    if let Some((own, place)) = parameter.of_operator() {
        return of_operator(own, place, part);
    }
    if let Some((from, to)) = parameter.edge() {
        let is_there = wiring::kind_of(&part.patch.graph(), from, to).is_some();
        return if is_there {
            vec![Quantity::Line(from, to)]
        } else {
            Vec::new()
        };
    }
    // One that no one below is, where there are more.
    let number = u8::try_from(parameter.number()).unwrap_or(u8::MAX);
    match parameter.area() {
        Area::Voice => match number {
            126..=129 => vec![Quantity::PitchSegment(usize::from(number - 126))],
            130..=133 => vec![Quantity::PitchStage(usize::from(number - 130))],
            135 => vec![Quantity::Loop, Quantity::FullLoop],
            137 => vec![Quantity::LfoFrequency],
            138 => vec![Quantity::LfoWait, Quantity::LfoRise],
            139 | 143 => vec![Quantity::Vibrato],
            144 => vec![Quantity::Transposition],
            _ => Vec::new(),
        },
        Area::Function => match number {
            1 => vec![Quantity::Bend],
            2 => vec![Quantity::BendStep, Quantity::Bend],
            5 => vec![Quantity::Glide],
            _ => Vec::new(),
        },
        Area::Part if number == 7 => vec![Quantity::Shift],
        Area::Controller if number == 7 => vec![Quantity::Volume],
        Area::Controller if number == 8 => vec![Quantity::Expression],
        _ => Vec::new(),
    }
}

/// The decibels of a factor's square.
fn squared(factor: f64) -> f64 {
    40.0 * core::f64::consts::LOG10_2 * log2(factor.abs())
}

/// The same of an operator's parameter by its place among the operator's own.
fn of_operator(own: usize, place: u8, part: &Part) -> Vec<Quantity> {
    let is_fixed = part.patch.operator(own).mode == Mode::Fixed;
    match place {
        0..=3 => vec![Quantity::Segment(own, usize::from(place))],
        4..=7 => vec![Quantity::Stage(own, usize::from(place - 4))],
        9 | 10 => vec![Quantity::Scaling(own, usize::from(place - 9))],
        14 => vec![Quantity::Tremolo(own)],
        15 => vec![Quantity::Velocity(own)],
        16 => Quantity::of_level(own, part).to_vec(),
        18 | 19 if is_fixed => vec![Quantity::Frequency(own)],
        18 => vec![Quantity::Ratio(own), Quantity::Frequency(own)],
        19 => vec![Quantity::Fine(own), Quantity::Ratio(own), Quantity::Frequency(own)],
        20 => vec![Quantity::Detune(own), Quantity::Frequency(own)],
        _ => Vec::new(),
    }
}

/// How far the number that a user sees lies above a value: channels and groups are counted from 1 there.
fn counted(parameter: Parameter) -> f64 {
    let is_so = |own: PartParameter| own.area() == Area::Part && matches!(own.number(), 2 | 3);
    if matches!(parameter, Parameter::Part(_, own) if is_so(own)) {
        1.0
    } else {
        0.0
    }
}

/// A value as the editor writes it.
#[must_use]
pub fn shown(parameter: Parameter, value: f64) -> String {
    number(value + counted(parameter))
}

/// The name of a value that has one beside its number, such as that of a key.
#[must_use]
pub fn named(parameter: Parameter, value: f64) -> Option<String> {
    let text = parameter.text(value);
    let (_, name) = text.split_once('(')?;
    name.strip_suffix(')').map(str::to_owned)
}

/// What stands before the number of an operator in the name of one of its values, that operator, from 0 on, and what comes
/// after it.
fn of_its_own(name: &str) -> Option<(&str, usize, &str)> {
    let (area, rest) = name.split_once(".op")?;
    let (number, own) = rest.split_once('.')?;
    let operator = number.parse::<usize>().ok()?.checked_sub(1)?;
    matches!(area, "voice" | "supplement").then_some((area, operator, own))
}

/// The operator to whose values a parameter belongs, from 0 on.
pub(crate) fn operator_of(parameter: PartParameter) -> Option<usize> {
    of_its_own(&parameter.name()).map(|(_, operator, _)| operator)
}

/// The same parameter of another operator.
pub(crate) fn of_another(parameter: PartParameter, operator: usize) -> Option<PartParameter> {
    let name = parameter.name();
    let (area, _, own) = of_its_own(&name)?;
    PartParameter::of_name(&format!("{area}.op{}.{own}", operator + 1))
}

/// The same parameter of each of the other operators that are selected, with its number: none where it is not one of theirs.
pub(crate) fn others(parameter: PartParameter, selected: &[usize]) -> Vec<(usize, PartParameter)> {
    // Of one alone there are none, which is so most of the time.
    let several = Some(selected).filter(|selected| selected.len() > 1);
    let own = several.and_then(|_| operator_of(parameter));
    let Some(own) = own.filter(|own| selected.contains(own)) else {
        return Vec::new();
    };
    let others = selected.iter().filter(|other| **other != own);
    others
        .filter_map(|other| Some((*other, of_another(parameter, *other)?)))
        .collect()
}

/// The key at which a break point of 0 lies.
pub(crate) const LOWEST_KEY: f64 = 21.0;

/// A key's name, as a break point there has it.
pub(crate) fn key_name(key: f64) -> String {
    let own = PartParameter::of_name("voice.op1.break_point").map(|own| Parameter::Part(0, own));
    own.and_then(|own| named(own, key - LOWEST_KEY)).unwrap_or_default()
}

/// The value at which a parameter does nothing, from where it goes either way; none where it has no such value within its
/// scale.
#[must_use]
pub fn rest(parameter: PartParameter) -> Option<f64> {
    match (parameter.area(), parameter.kind()) {
        _ if matches!(parameter.of_operator(), Some((_, 20))) => Some(7.0),
        (Area::Voice, _) => match parameter.number() {
            130..=133 => Some(50.0),
            144 => Some(24.0),
            _ => None,
        },
        (_, kind) => matches!(kind, id::Kind::Signed(_)).then_some(0.0),
    }
}

/// A number as it is written, in a unit of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Written {
    /// The number.
    pub number: f64,
    /// How many decimals it has.
    pub decimals: usize,
    /// How much of the quantity's unit its own is, 1/1000 for milliseconds.
    pub share: f64,
}

impl Written {
    /// Whether a number of the quantity's unit is written the same.
    fn is(self, number: f64) -> bool {
        let text = |number: f64| format!("{:.*}", self.decimals, number + 0.0);
        text(number / self.share) == text(self.number)
    }
}

/// The part of a parameter's scale over which what its values do goes one way: the whole of it but for the COARSE of a
/// fixed frequency, which begins again after every four steps (MATH §2.3).
pub(crate) fn one_way(parameter: PartParameter, part: &Part) -> (f64, f64) {
    let coarse = parameter.of_operator().filter(|(_, place)| *place == 18);
    if coarse.is_some_and(|(own, _)| part.patch.operator(own).mode == Mode::Fixed) {
        (0.0, 3.0)
    } else {
        Parameter::Part(0, parameter).range()
    }
}

impl Quantity {
    /// The value of a parameter at which this comes to a number, with everything else in the part as it
    /// is: a whole one where its number is written the same, and otherwise the one that comes to it as
    /// exactly as binary64 has it, beyond the parameter's scale where that is what it takes. None where
    /// no value does, or where this has nothing to do with the parameter.
    #[must_use]
    pub fn value_at(self, parameter: PartParameter, part: &Part, terms: &Terms, written: Written) -> Option<f64> {
        let mut own = part.clone();
        let mut at = |value: f64| {
            own.set_value(parameter, value);
            self.of(&own, terms)
        };
        let wanted = written.number * written.share;
        let (least, most) = one_way(parameter, part);
        let ends = [at(least), at(most)];
        let way = ends[0].partial_cmp(&ends[1]).filter(|way| way.is_ne())?;
        // An end may be written as a number that lies a little beyond it.
        for (end, number) in [least, most].into_iter().zip(ends) {
            if written.is(number) {
                return Some(end);
            }
        }
        // How a value's number lies to the wanted one on the way from the scale's start to its end.
        let mut lies = |value: f64| {
            at(value)
                .partial_cmp(&wanted)
                .map(|order| if way.is_lt() { order } else { order.reverse() })
        };
        let (mut low, mut high) = (least, most);
        let mut span = most - least;
        // The laws go on beyond the scale, on either side, as far as binary64 does.
        while lies(low)?.is_gt() {
            (high, low, span) = (low, low - span, 2.0 * span);
            if !low.is_finite() {
                return None;
            }
        }
        while lies(high)?.is_lt() {
            (low, high, span) = (high, high + span, 2.0 * span);
            if !high.is_finite() {
                return None;
            }
        }
        loop {
            let middle = f64::midpoint(low, high);
            if middle <= low || middle >= high {
                break;
            }
            if lies(middle)?.is_lt() {
                low = middle;
            } else {
                high = middle;
            }
        }
        let whole = [high.round(), high.floor(), high.ceil()];
        Some(whole.into_iter().find(|&whole| written.is(at(whole))).unwrap_or(high))
    }
}

/// The units as a user writes them behind a number, and how much of the quantity's own each is, the longer ones before
/// those that they end with.
const UNITS: [(&str, Unit, f64); 16] = [
    ("db", Unit::Decibel, 1.0),
    ("rad", Unit::Radian, 1.0),
    ("khz", Unit::Hertz, 1e3),
    ("hz", Unit::Hertz, 1.0),
    ("ms", Unit::Second, 1e-3),
    ("\u{b5}s", Unit::Second, 1e-6),
    ("\u{3bc}s", Unit::Second, 1e-6),
    ("cents", Unit::Cent, 1.0),
    ("cent", Unit::Cent, 1.0),
    ("semitones", Unit::Semitone, 1.0),
    ("semitone", Unit::Semitone, 1.0),
    ("st", Unit::Semitone, 1.0),
    ("s", Unit::Second, 1.0),
    ("c", Unit::Cent, 1.0),
    ("%", Unit::Percent, 1.0),
    ("x", Unit::Ratio, 1.0),
];

/// What a text has before a unit that it ends with, or behind the sign of a ratio, that unit, and how much of the
/// quantity's own it is.
fn unit_of(text: &str) -> Option<(&str, Unit, f64)> {
    let of = |&(name, unit, share): &(&str, Unit, f64)| Some((text.strip_suffix(name)?, unit, share));
    let ratio = || text.strip_prefix('x').map(|rest| (rest, Unit::Ratio, 1.0));
    // The names of units have no units before them, so that the first that fits is the longest.
    ratio().or_else(|| UNITS.iter().find_map(of))
}

/// A number as a user writes it, by its digits alone and no other words that stand for numbers.
fn written(text: &str, share: f64) -> Option<Written> {
    let text = text.trim().trim_start_matches('\u{b1}').replace('\u{2212}', "-");
    let is_plain = text.chars().all(|sign| sign.is_ascii_digit() || "+-.".contains(sign));
    Some(Written {
        number: text.parse().ok().filter(|_| is_plain)?,
        decimals: text.split_once('.').map_or(0, |(_, decimals)| decimals.len()),
        share,
    })
}

/// Whether a text is a number and nothing else, as one that says a value itself.
pub(crate) fn is_number(text: &str) -> bool {
    written(&text.replace(',', "."), 1.0).is_some()
}

/// Whether a text is the name of a key and nothing else: a letter, a sharp or a flat where it has one, and an octave.
fn is_key(text: &str) -> bool {
    let mut left = text.chars();
    let is_letter = left.next().is_some_and(|letter| letter.is_ascii_alphabetic());
    let rest = left.as_str();
    let octave = rest.strip_prefix(['#', '\u{266f}', 'b', '\u{266d}']).unwrap_or(rest);
    is_letter && written(octave, 1.0).is_some()
}

/// The value that a parameter of a part is to have by what a user writes: one of its own scale, or a number with the unit
/// of something that the value does, such as `-18.81 dB` or `1.44 rad`, at which that comes to so much
/// ([`Quantity::value_at`]). None where it says neither, or says anything else beside that.
#[must_use]
pub fn typed(text: &str, parameter: Parameter, part: &Part, terms: &Terms) -> Option<f64> {
    let Parameter::Part(_, own) = parameter else {
        return parameter.value_of(text);
    };
    let all = of(own, part);
    // Many a keyboard has a comma where its digits have their point.
    let text = &text.replace(',', ".");
    let lower = text.trim().to_lowercase().replace('\u{d7}', "x");
    let plain = written(&lower, 1.0);
    // What takes whole numbers alone has none between two of them.
    if !parameter.is_number() && plain.is_some_and(|own| own.number.fract() != 0.0) {
        return None;
    }
    let from = counted(parameter);
    if from > 0.0 {
        return parameter.value_of(&number(plain?.number - from));
    }
    let Some((rest, unit, share)) = unit_of(&lower).filter(|_| !all.is_empty()) else {
        let value = parameter.value_of(text)?;
        let is_whole = written(&lower, 1.0).is_some() || is_key(&lower) || parameter.text(value) == text.trim();
        return is_whole.then_some(value);
    };
    let quantity = all.into_iter().find(|quantity| quantity.unit() == unit)?;
    quantity.value_at(own, part, terms, written(rest, share)?)
}

impl Unit {
    /// A number of this unit as the editor shows it, with the unit: a level and a phase with as many
    /// decimals as their last ones say something, a frequency with four figures at the least and a time
    /// with three, a difference with its sign.
    #[must_use]
    pub fn text(self, number: f64) -> String {
        let [number, unit] = self.parts(number, usize::MAX);
        number + &unit
    }

    /// The same in a language, where it says something else than a number.
    #[must_use]
    pub fn said(self, number: f64, language: Language) -> String {
        language.known(self.text(number))
    }

    /// The same without the unit, for where that stands elsewhere: but for a time and for kHz, of which a number alone
    /// would not say which of a unit's multiples it is of.
    #[must_use]
    pub fn number(self, number: f64) -> String {
        bare(self.parts(number, usize::MAX))
    }

    /// The same with so many decimals at the most, for where there is less room.
    #[must_use]
    pub fn rounded(self, number: f64, decimals: usize) -> String {
        bare(self.parts(number, decimals))
    }

    /// The same without those at their end that are 0.
    #[must_use]
    pub fn short(self, number: f64, decimals: usize) -> String {
        let [number, unit] = self.parts(number, decimals);
        let is_short = !number.contains('.') || number.contains('e');
        let end = |sign: char| !is_short && sign == '0';
        bare([number.trim_end_matches(end).trim_end_matches('.').to_owned(), unit])
    }

    /// A number with so many decimals at the most, and its unit.
    fn parts(self, number: f64, most: usize) -> [String; 2] {
        let [one, two, three] = [1, 2, 3].map(|decimals: usize| decimals.min(most));
        let (number, unit) = match self {
            _ if number.is_nan() => ("\u{2014}".to_owned(), ""),
            Self::Decibel if number == f64::NEG_INFINITY => ("silent".to_owned(), ""),
            Self::Decibel => (signed(number, two), " dB"),
            Self::Radian => (fixed(number, three), " rad"),
            Self::Ratio => (format!("\u{d7}{}", at_least(number, two, three)), ""),
            Self::Hertz if number == 0.0 => ("0".to_owned(), " Hz"),
            Self::Hertz if number.abs() >= 1e5 => (figures(number / 1e3, 4, [one, most]), " kHz"),
            Self::Hertz => (figures(number, 4, [one, most]), " Hz"),
            Self::Second if number.is_infinite() => ("\u{221e}".to_owned(), ""),
            Self::Second if number == 0.0 => ("0".to_owned(), " ms"),
            Self::Second if number < 0.9995 => (figures(1e3 * number, 3, [0, most]), " ms"),
            Self::Second => (figures(number, 3, [0, most]), " s"),
            Self::Cent => (difference(number, one), " c"),
            Self::Semitone => (difference(number, two), " st"),
            Self::Percent => (difference(number, one), "%"),
        };
        [number, unit.to_owned()]
    }
}

/// A number without its unit, but for a time and a multiple of a unit.
fn bare([number, unit]: [String; 2]) -> String {
    match unit.as_str() {
        " kHz" | " ms" | " s" => number + &unit,
        _ => number,
    }
}

/// A number with so many decimals, or from 10⁹ on with four figures at the most and a power of ten.
fn fixed(number: f64, decimals: usize) -> String {
    let text = if number.abs() < 1e9 {
        format!("{number:.decimals$}")
    } else {
        let text = format!("{number:.3e}");
        let (figures, power) = text.split_once('e').unwrap_or((&text, "0"));
        format!("{}e{power}", figures.trim_end_matches('0').trim_end_matches('.'))
    };
    as_shown(text)
}

/// A number's text as it is shown: what is 0 in it has no sign, and what lies below that has the sign that is as wide as a
/// plus.
fn as_shown(text: String) -> String {
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|sign| "0.".contains(sign)) => rest.to_owned(),
        Some(rest) => format!("\u{2212}{rest}"),
        None => text,
    }
}

/// The same without the zeros at the end that say nothing beyond so many decimals.
fn at_least(number: f64, least: usize, most: usize) -> String {
    let mut text = fixed(number, most);
    for _ in least..most {
        if !text.contains('e') && text.ends_with('0') {
            text.pop();
        }
    }
    text.trim_end_matches('.').to_owned()
}

/// A number with its sign, none for 0.
fn signed(number: f64, decimals: usize) -> String {
    let text = fixed(number, decimals);
    if number > 0.0 && text.chars().any(|sign| sign.is_ascii_digit() && sign != '0') {
        format!("+{text}")
    } else {
        text
    }
}

/// The same of a difference, without the zeros at its end: one of 0 has both signs.
fn difference(number: f64, decimals: usize) -> String {
    let text = at_least(number, 0, decimals);
    match text.as_str() {
        "0" => "\u{b1}0".to_owned(),
        _ if number > 0.0 => format!("+{text}"),
        _ => text,
    }
}

/// A number of so many figures at the least, and with so many decimals at the least and at the most.
fn figures(number: f64, count: usize, [least, most]: [usize; 2]) -> String {
    let after = count.saturating_sub(1);
    let text = format!("{number:.after$e}");
    let power: i32 = text
        .split_once('e')
        .and_then(|(_, power)| power.parse().ok())
        .unwrap_or(0);
    match usize::try_from(power) {
        Ok(power) => fixed(number, after.saturating_sub(power).max(least).min(most)),
        // Below 1/1000, by its power of ten.
        Err(_) if power < -3 => format!("{number:.*e}", after.min(most)).replace('-', "\u{2212}"),
        Err(_) => fixed(number, (after + usize::try_from(-power).unwrap_or(0)).min(most)),
    }
}

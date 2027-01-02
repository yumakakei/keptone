// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What an operator's envelope, the pitch's and the LFO do in time as a key is pressed, held and let go, by the engine's own
//! (docs/MATH.md §4 to §6): how long an envelope's segments go, and what each comes to at any time.

use crate::meaning::{self, Terms};
use keptone_engine::eg::envelope::{self, Envelope, Stage};
use keptone_engine::level;
use keptone_engine::lfo::{self, Clock, Lfo};
use keptone_engine::peg::{self, PitchEnvelope};
use keptone_engine::time::Instant;
use keptone_math::MinMax;
use keptone_model::voice::{Envelope as Pitches, Lfo as Values, Operator, Value, Wave};

/// When a key is pressed.
const START: Instant = Instant::at(0);

/// An envelope as a key has it, from its press or its release on.
#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    /// Every stage from its beginning on: the segments, and what holds or rests after them.
    stages: Vec<(Instant, Own)>,
}

/// An envelope with what it goes by. Its instants count seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Own {
    Level {
        envelope: Envelope,
        parameters: envelope::Parameters,
        settings: envelope::Settings,
        key: f64,
        offset: f64,
    },
    Pitch {
        envelope: PitchEnvelope,
        parameters: peg::Parameters,
    },
}

impl Own {
    /// When its segment ends, none where it holds or never does.
    fn end(&self) -> Option<Instant> {
        match self {
            Self::Level { envelope, .. } => envelope.end(),
            Self::Pitch { envelope, .. } => envelope.end(),
        }
    }

    fn stage(&self) -> Stage {
        match self {
            Self::Level { envelope, .. } => envelope.stage(),
            Self::Pitch { envelope, .. } => envelope.stage(),
        }
    }

    /// Goes through the end of its segment.
    fn next(&mut self) {
        match self {
            Self::Level {
                envelope,
                parameters,
                settings,
                key,
                offset,
            } => {
                envelope.next(parameters, settings, *key, *offset);
            }
            Self::Pitch { envelope, parameters } => envelope.next(parameters, 1.0),
        }
    }

    /// Presses the key, or lets it go.
    fn strike(&mut self, at: Instant, is_pressed: bool) {
        match self {
            Self::Level {
                envelope,
                parameters,
                settings,
                key,
                offset,
            } => {
                let strike = if is_pressed {
                    Envelope::key_on
                } else {
                    Envelope::key_off
                };
                strike(envelope, at, parameters, settings, *key, *offset);
            }
            Self::Pitch { envelope, parameters } => {
                let strike = if is_pressed {
                    PitchEnvelope::key_on
                } else {
                    PitchEnvelope::key_off
                };
                strike(envelope, at, parameters, 1.0);
            }
        }
    }

    /// What it comes to: an operator's in decibels over its highest, and the pitch's in cents.
    fn at(&self, at: Instant) -> f64 {
        match self {
            Self::Level { envelope, offset, .. } => decibels(envelope.level(at, *offset), *offset),
            Self::Pitch { envelope, .. } => 1_200.0 * envelope.level(at),
        }
    }

    /// The same of the level toward which a segment goes, 0 to 3, whether or not it comes to that before it ends.
    fn target(&self, segment: usize) -> f64 {
        match self {
            Self::Level { parameters, offset, .. } => {
                let level = level::envelope(parameters.levels[segment]);
                decibels(level.map(|level| level::total(level, *offset)), *offset)
            }
            Self::Pitch { parameters, .. } => 1_200.0 * peg::level(parameters.levels[segment]),
        }
    }
}

/// An operator's total level over the highest that its envelope takes it to.
fn decibels(level: Option<f64>, offset: f64) -> f64 {
    let highest = level::envelope(99.0).map(|highest| level::total(highest, offset));
    let over = level.zip(highest).map(|(level, highest)| level - highest);
    over.map_or(f64::NEG_INFINITY, |over| meaning::DECIBELS * over)
}

impl Course {
    /// An operator's at a key, by its output level and the keyboard's scaling of that, whatever a velocity does to it. One that
    /// is silent there is taken as it goes at the highest level, as with none its envelope never leaves the DX7's floor (MATH
    /// §4.6).
    #[must_use]
    pub fn of_operator(own: &Operator, key: f64, terms: &Terms) -> Self {
        let parameters = envelope::Parameters {
            rates: own.envelope.rates.map(Value::get),
            levels: own.envelope.levels.map(Value::get),
            rate_scaling: own.rate_scaling.get(),
        };
        let settings = terms.of_envelopes();
        let offset = level::offset(own.output_level.get(), meaning::scaling(own, key), 0.0, 127.0);
        let loudest = || {
            level::offset(
                99.0,
                level::Scaling {
                    value: 0.0,
                    on_scale: 0.0,
                },
                0.0,
                127.0,
            )
        };
        let offset = offset.or_else(loudest).unwrap_or(envelope::SILENT);
        Self::pressed(Own::Level {
            envelope: Envelope::new(&parameters, offset, START),
            parameters,
            settings,
            key,
            offset,
        })
    }

    /// The pitch's.
    #[must_use]
    pub fn of_pitch(own: &Pitches) -> Self {
        let parameters = peg::Parameters {
            rates: own.rates.map(Value::get),
            levels: own.levels.map(Value::get),
        };
        Self::pressed(Own::Pitch {
            envelope: PitchEnvelope::new(&parameters, START),
            parameters,
        })
    }

    fn pressed(mut own: Own) -> Self {
        own.strike(START, true);
        Self::from(START, own)
    }

    /// From a stage on through all those after it.
    fn from(mut at: Instant, mut own: Own) -> Self {
        let mut stages = vec![(at, own)];
        while let Some(end) = own.end() {
            at = end;
            own.next();
            stages.push((at, own));
        }
        Self { stages }
    }

    /// The same key's from when it is let go on, after so many seconds.
    #[must_use]
    pub fn released(&self, after: f64) -> Self {
        let at = START.after(after).unwrap_or(START);
        let mut own = *self.stage(at);
        own.strike(at, false);
        Self::from(at, own)
    }

    fn stage(&self, at: Instant) -> &Own {
        let there = self.stages.iter().rposition(|(from, _)| at.samples_since(*from) >= 0.0);
        &self.stages[there.unwrap_or(0)].1
    }

    /// A segment, 0 to 3, from its beginning on.
    fn of(&self, segment: u8) -> Option<&(Instant, Own)> {
        self.stages
            .iter()
            .find(|(_, own)| own.stage() == Stage::Segment(segment))
    }

    /// When a segment begins, 0 to 3, in seconds since the key was pressed, and when it ends: at infinity where it never
    /// does. None where the envelope does not come to it.
    #[must_use]
    pub fn segment(&self, segment: u8) -> Option<[f64; 2]> {
        let (from, own) = self.of(segment)?;
        let end = own.end().map_or(f64::INFINITY, |end| end.samples_since(START));
        Some([from.samples_since(START), end])
    }

    /// When a segment ends, 0 to 3, and what the envelope has come to by then: short of the segment's own level where that
    /// lies below the DX7's floor (MATH §4.6). None where it does not end.
    #[must_use]
    pub fn end(&self, segment: u8) -> Option<[f64; 2]> {
        let (_, own) = self.of(segment)?;
        let end = own.end()?;
        Some([end.samples_since(START), own.at(end)])
    }

    /// When the envelope comes to a level by a segment, 0 to 3, or by what goes on after it: a fall of an operator's toward a
    /// level near silence is over before it is there, and goes on at the same speed.
    #[must_use]
    pub fn arrival(&self, segment: u8, level: f64) -> Option<f64> {
        let ([end, there], (_, own)) = (self.end(segment)?, self.of(segment)?);
        let left = match own {
            Own::Level { envelope, .. } => (there - level) / (meaning::DECIBELS * envelope.step()),
            Own::Pitch { .. } => 0.0,
        };
        Some(end + left.at_least(0.0))
    }

    /// The level toward which a segment goes, 0 to 3, whether or not it comes to that before it ends.
    #[must_use]
    pub fn target(&self, segment: u8) -> f64 {
        let own = self.stages.first().map(|(_, own)| own);
        own.map_or(f64::NAN, |own| own.target(usize::from(segment.min(3))))
    }

    /// What it comes to after so many seconds: decibels over an operator's highest level, and cents.
    #[must_use]
    pub fn at(&self, after: f64) -> f64 {
        START.after(after).map_or(f64::NAN, |at| self.stage(at).at(at))
    }
}

/// The LFO from the press of a key on, at which its phase begins.
#[derive(Debug, Clone, Copy)]
pub struct Swing {
    own: Lfo,
    wave: Wave,
    /// The seconds of a period, and those of the wait before its depth rises and of the rise.
    period: f64,
    stages: [f64; 2],
}

impl Swing {
    /// The one of a voice's values.
    #[must_use]
    pub fn of(own: &Values) -> Self {
        // Its instants count seconds, too, and its values rest.
        let clock = Clock {
            sample_rate: 1.0,
            steps: 1,
        };
        let (speed, delay) = (own.speed.get(), own.delay.get());
        let mut lfo = Lfo::new(START, (speed, delay), clock, 0, 0);
        lfo.key_on(START, true);
        Self {
            own: lfo,
            wave: own.wave,
            period: 1.0 / lfo::frequency(speed),
            stages: lfo::stages(delay).map_or([0.0; 2], |(wait, rise)| [wait, rise]),
        }
    }

    /// The seconds of a period.
    #[must_use]
    pub const fn period(&self) -> f64 {
        self.period
    }

    /// When its depth is whole.
    #[must_use]
    pub fn whole(&self) -> f64 {
        self.stages[0] + self.stages[1]
    }

    /// Its wave after so many seconds, from −1 to 1 whatever its depth is by then; and 0 beyond the engine's last instant.
    #[must_use]
    pub fn wave(&self, after: f64) -> f64 {
        START.after(after).map_or(0.0, |at| self.own.wave(at, self.wave))
    }

    /// Its depth after so many seconds, from 0 to 1; and beyond the engine's last instant whether it is whole by then.
    #[must_use]
    pub fn depth(&self, after: f64) -> f64 {
        let is_whole = after >= self.whole();
        START
            .after(after)
            .map_or(f64::from(u8::from(is_whole)), |at| self.own.fade(at))
    }

    /// Where it has a corner or a jump before a time, and just before each of its jumps: at every half of its period, and
    /// where its depth begins to rise and has risen.
    #[must_use]
    pub fn corners(&self, until: f64) -> Vec<f64> {
        let half = 0.5 * self.period;
        let halves = (0..=u16::MAX)
            .map(|n| f64::from(n) * half)
            .take_while(|time| *time < until);
        let every = halves
            .flat_map(|time| [time.next_down(), time])
            .chain([self.stages[0], self.whole()]);
        every.filter(|time| *time >= 0.0 && *time < until).collect()
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What envelopes do in time as a plot has it, against the engine's own at a rate of samples (docs/MATH.md §4, §5).

use keptone_engine::eg::envelope::{self, Envelope, Stage};
use keptone_engine::lfo::{self, Clock, Lfo};
use keptone_engine::peg::{self, PitchEnvelope};
use keptone_engine::time::Instant;
use keptone_engine::{level, random};
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::voice::{Operator, Value};
use keptone_ui::course::{Course, Swing};
use keptone_ui::meaning::Terms;

/// The samples a second at which the engine's own run.
const RATE: f64 = 48_000.0;

/// The decibels of a step of an operator's level.
const STEP: f64 = 20.0 * core::f64::consts::LOG10_2 / 256.0;

fn terms() -> Terms {
    Terms::new(&Settings::default(), 440.0, 0.0).unwrap()
}

/// Numbers from 0 to 1, always the same.
fn draws() -> impl FnMut() -> f64 {
    let mut count = 0;
    move || {
        count += 1;
        f64::from(u32::try_from(random::value(0x636f_7572_7365, count) >> 32).unwrap()) / f64::from(u32::MAX)
    }
}

/// A part with envelopes of any rates and levels, most of them in the upper half of their scales, where they take less
/// time.
fn drawn(draw: &mut impl FnMut() -> f64) -> Part {
    let mut part = Part::initial(true);
    for own in ["voice.op1.eg", "voice.pitch_eg"] {
        for n in 1..=4 {
            let rate = 99.0 * draw().sqrt();
            assert!(part.set_value(named(&format!("{own}.rate.{n}")), rate.round()));
            assert!(part.set_value(named(&format!("{own}.level.{n}")), (99.0 * draw()).round()));
        }
    }
    assert!(part.set_value(named("voice.op1.rate_scaling"), (7.0 * draw()).round()));
    assert!(part.set_value(named("voice.op1.output_level"), (99.0 * draw()).round()));
    part
}

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// Whether two levels are the same, or lie so near to each other.
fn is_near(one: f64, other: f64, near: f64) -> bool {
    one.to_bits() == other.to_bits() || (one - other).abs() <= near
}

/// An envelope of the engine's with what it goes by, at [`RATE`].
trait Own {
    fn strike(&mut self, at: Instant, is_pressed: bool);
    fn end(&self) -> Option<Instant>;
    fn next(&mut self);
    fn stage(&self) -> Stage;
    /// What it comes to in the units of a course.
    fn at(&self, at: Instant) -> f64;
}

struct Level(Envelope, envelope::Parameters, envelope::Settings, [f64; 2]);

impl Level {
    fn new(own: &Operator, key: f64) -> Self {
        let parameters = envelope::Parameters {
            rates: own.envelope.rates.map(Value::get),
            levels: own.envelope.levels.map(Value::get),
            rate_scaling: own.rate_scaling.get(),
        };
        let settings = envelope::Settings {
            sample_rate: RATE,
            clock_hz: 49_096.0,
            rate_law: keptone_engine::eg::RateLaw::Dx7,
            attack_jump: true,
            waits: true,
        };
        let none = level::Scaling {
            value: 0.0,
            on_scale: 0.0,
        };
        // One that is silent as it goes where it is as loud as can be.
        let offset = [own.output_level.get(), 99.0].map(|level| level::offset(level, none, 0.0, 127.0));
        let offset = offset[0].or(offset[1]).unwrap();
        let envelope = Envelope::new(&parameters, offset, Instant::at(0));
        Self(envelope, parameters, settings, [key, offset])
    }
}

impl Own for Level {
    fn strike(&mut self, at: Instant, is_pressed: bool) {
        let Self(envelope, parameters, settings, [key, offset]) = self;
        if is_pressed {
            envelope.key_on(at, parameters, settings, *key, *offset);
        } else {
            envelope.key_off(at, parameters, settings, *key, *offset);
        }
    }

    fn end(&self) -> Option<Instant> {
        self.0.end()
    }

    fn next(&mut self) {
        let Self(envelope, parameters, settings, [key, offset]) = self;
        envelope.next(parameters, settings, *key, *offset);
    }

    fn stage(&self) -> Stage {
        self.0.stage()
    }

    fn at(&self, at: Instant) -> f64 {
        let Self(envelope, _, _, [_, offset]) = self;
        let highest = level::total(level::envelope(99.0).unwrap(), *offset);
        let level = envelope.level(at, *offset);
        level.map_or(f64::NEG_INFINITY, |level| STEP * (level - highest))
    }
}

struct Pitch(PitchEnvelope, peg::Parameters);

impl Own for Pitch {
    fn strike(&mut self, at: Instant, is_pressed: bool) {
        if is_pressed {
            self.0.key_on(at, &self.1, RATE);
        } else {
            self.0.key_off(at, &self.1, RATE);
        }
    }

    fn end(&self) -> Option<Instant> {
        self.0.end()
    }

    fn next(&mut self) {
        self.0.next(&self.1, RATE);
    }

    fn stage(&self) -> Stage {
        self.0.stage()
    }

    fn at(&self, at: Instant) -> f64 {
        1_200.0 * self.0.level(at)
    }
}

/// Holds a course against the engine's own envelope, from a key's press or its release on, over so many places of its
/// time; how many segments have ended.
fn follows(own: &mut dyn Own, from: f64, is_pressed: bool, course: &Course, draw: &mut impl FnMut() -> f64) -> usize {
    let seconds = |at: Instant| at.samples_since(Instant::at(0)) / RATE;
    let instant = |time: f64| Instant::at(0).after(time * RATE).unwrap();
    own.strike(instant(from), is_pressed);
    let (mut last, mut ends) = (from, 0);
    loop {
        let end = own.end().map(seconds);
        // Within every stage, but not at its two ends, where the next one may jump, and after the last one.
        let until = end.unwrap_or(last + 2.0);
        for _ in 0..if until - last > 1e-9 { 4 } else { 0 } {
            let time = draw().mul_add(0.98, 0.01).mul_add(until - last, last);
            let [mine, theirs] = [course.at(time), own.at(instant(time))];
            assert!(
                is_near(mine, theirs, 1e-6 * (1.0 + theirs.abs())),
                "{time}: {mine}, {theirs}"
            );
        }
        let Stage::Segment(segment) = own.stage() else {
            // What holds has no end, and neither has what rests.
            assert_eq!(end, None);
            return ends;
        };
        let [begin, over] = course.segment(segment).unwrap();
        assert!((begin - last).abs() < 1e-9 * (1.0 + last), "{begin}, {last}");
        let Some(end) = end else {
            assert_eq!(over, f64::INFINITY);
            return ends;
        };
        assert!((over - end).abs() < 1e-9 * (1.0 + end), "{over}, {end}");
        // What it has come to by then, before the next one may jump.
        let ([at, mine], theirs) = (course.end(segment).unwrap(), own.at(instant(end)));
        assert!(
            is_near(at, end, 1e-9 * (1.0 + end)) && is_near(mine, theirs, 1e-6 * (1.0 + theirs.abs())),
            "{mine}, {theirs}"
        );
        own.next();
        (last, ends) = (end, ends + 1);
    }
}

#[test]
fn a_course_is_the_engines_own_envelope() {
    let (terms, mut draw) = (terms(), draws());
    let mut ends = 0;
    for n in 0..200 {
        let mut part = drawn(&mut draw);
        if n % 10 == 0 {
            assert!(part.set_value(named("voice.op1.output_level"), 0.0));
        }
        let voice = &part.patch.voice;
        let key = draw().mul_add(127.0, 0.0).round();
        let operator = &voice.operators[0];
        let level = Course::of_operator(operator, key, &terms);
        let pitch = Course::of_pitch(&voice.pitch_envelope);
        let parameters = peg::Parameters {
            rates: voice.pitch_envelope.rates.map(Value::get),
            levels: voice.pitch_envelope.levels.map(Value::get),
        };
        let mut own: [(Box<dyn Own>, &Course); 2] = [
            (Box::new(Level::new(operator, key)), &level),
            (
                Box::new(Pitch(PitchEnvelope::new(&parameters, Instant::at(0)), parameters)),
                &pitch,
            ),
        ];
        for (own, course) in &mut own {
            ends += follows(own.as_mut(), 0.0, true, course, &mut draw);
        }
        // Let go somewhere on the way, or after it has come to where it holds.
        let after = 3.0 * draw() * draw();
        let mut own: [(Box<dyn Own>, &Course); 2] = [
            (Box::new(Level::new(operator, key)), &level),
            (
                Box::new(Pitch(PitchEnvelope::new(&parameters, Instant::at(0)), parameters)),
                &pitch,
            ),
        ];
        for (own, course) in &mut own {
            own.strike(Instant::at(0), true);
            while let Some(end) = own
                .end()
                .filter(|end| end.samples_since(Instant::at(0)) <= after * RATE)
            {
                let _ = end;
                own.next();
            }
            ends += follows(own.as_mut(), after, false, &course.released(after), &mut draw);
        }
    }
    assert!(ends > 1_500, "{ends}");
}

#[test]
fn a_course_comes_to_the_levels_of_its_segments() {
    let (terms, mut draw) = (terms(), draws());
    let mut late = 0;
    for _ in 0..200 {
        let part = drawn(&mut draw);
        let voice = &part.patch.voice;
        for (own, course) in [
            ("op1.eg", Course::of_operator(&voice.operators[0], 60.0, &terms)),
            ("pitch_eg", Course::of_pitch(&voice.pitch_envelope)),
        ] {
            for segment in 0..3u8 {
                // By the same functions of the engine's that say what a level comes to.
                let parameter = named(&format!("voice.{own}.level.{}", segment + 1));
                let level = part.value(parameter).unwrap();
                let target = if own == "pitch_eg" {
                    1_200.0 * peg::level(level)
                } else {
                    let [own, highest] = [level, 99.0].map(level::envelope);
                    own.map_or(f64::NEG_INFINITY, |own| STEP * (own - highest.unwrap()))
                };
                let found = course.target(segment);
                assert!(is_near(found, target, 1e-9), "{found}, {target}");
            }
            // The last segment goes on toward its level at its own speed where it was over before that.
            let Some([end, there]) = course.end(2) else {
                continue;
            };
            for lowest in [-96.0, -80.0, -60.0] {
                let level = course.target(2).at_least(lowest);
                let arrival = course.arrival(2, level).unwrap();
                if there <= level + 1e-9 {
                    assert_eq!(arrival.to_bits(), end.to_bits());
                } else {
                    late += 1;
                    assert!(arrival > end && is_near(course.at(arrival), level, 1e-6), "{level}");
                }
            }
        }
    }
    assert!(late > 10, "{late}");
}

#[test]
fn a_course_that_never_ends_says_so() {
    let mut part = Part::initial(true);
    // Its second level holds the note for ever where the rate is nothing.
    assert!(part.set_value(named("voice.pitch_eg.rate.2"), -1e300));
    assert!(part.set_value(named("voice.pitch_eg.level.1"), 60.0));
    let course = Course::of_pitch(&part.patch.voice.pitch_envelope);
    let [begin, end] = course.segment(1).unwrap();
    assert!(begin > 0.0 && end == f64::INFINITY, "{begin} {end}");
    assert_eq!(
        (course.segment(2), course.end(1), course.arrival(1, 0.0)),
        (None, None, None)
    );
    assert_eq!(course.at(1e6), course.at(begin));
}

#[test]
fn a_swing_is_the_engines_own_lfo() {
    let mut draw = draws();
    let clock = Clock {
        sample_rate: RATE,
        steps: 1,
    };
    for n in 0..120u8 {
        let mut part = Part::initial(true);
        let [speed, delay] = [draw(), draw()].map(|share| (99.0 * share).round());
        for (name, value) in [("speed", speed), ("delay", delay), ("wave", f64::from(n % 6))] {
            assert!(part.set_value(named(&format!("voice.lfo.{name}")), value));
        }
        let own = &part.patch.voice.lfo;
        let (swing, mut lfo) = (Swing::of(own), Lfo::new(Instant::at(0), (speed, delay), clock, 0, 0));
        lfo.key_on(Instant::at(0), true);
        let stages = lfo::stages(delay).map_or([0.0; 2], |(wait, rise)| [wait, wait + rise]);
        assert!(
            is_near(swing.period() * lfo::frequency(speed), 1.0, 1e-12) && is_near(swing.whole(), stages[1], 1e-12)
        );
        let until = stages[1] + 5.0 * swing.period();
        let corners = swing.corners(until);
        for _ in 0..40 {
            let time = until * draw();
            let at = Instant::at(0).after(time * RATE).unwrap();
            // Beside a corner a rounding may have come by it already.
            if corners.iter().all(|corner| (corner - time).abs() > 1e-9 * until) {
                assert!(is_near(swing.wave(time), lfo.wave(at, own.wave), 1e-6), "{time}");
                assert!(is_near(swing.depth(time), lfo.fade(at), 1e-6), "{time}");
            }
        }
        // Where the depth begins to rise and has risen, and each half of a period, with the last moment before it.
        let mut halves: Vec<f64> = (0..10u8).map(|half| 0.5 * f64::from(half) * swing.period()).collect();
        halves.extend(stages.into_iter().filter(|stage| *stage < until));
        assert!(
            halves
                .iter()
                .all(|half| corners.iter().any(|corner| is_near(*corner, *half, 1e-9))),
            "{corners:?}"
        );
        assert!(corners.iter().all(|corner| *corner >= 0.0 && *corner < until));
        // A jump lies between two of them side by side.
        if n % 6 == 3 {
            let before = corners
                .iter()
                .find(|corner| is_near(**corner, halves[1], 1e-9))
                .unwrap();
            assert_eq!([swing.wave(*before), swing.wave(halves[1] + 1e-9)], [-1.0, 1.0]);
        }
    }
}

#[test]
fn a_swing_goes_on_beyond_the_engine_s_last_instant() {
    // Two to the power of 64 of the engine's samples, of which this one has one a second.
    let mut part = Part::initial(true);
    for (delay, depth) in [(33.0, 1.0), (2_000.0, 0.0)] {
        assert!(part.set_value(named("voice.lfo.delay"), delay));
        let swing = Swing::of(&part.patch.voice.lfo);
        assert_eq!([swing.depth(1e30), swing.wave(1e30)], [depth, 0.0]);
    }
}

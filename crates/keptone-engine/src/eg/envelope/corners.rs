// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The corners of an operator envelope's level inside a sample, where its
//! value, its slope or its curvature jumps, which a voice's output takes as
//! discontinuities (docs/MATH.md §10.10): the end of each segment, where the
//! next starts, a rise jumping (§4.3); within a piece of law, where a fall or an
//! attack reaches its target and where an attack passes its knee; where its
//! speed ρ/fₑ or that speed's slope in time changes, its rates' key turning,
//! jumping or crossing a corner of ρ (§4.7); and where its operator's T crosses
//! the end level of `eg.end_db`, below which its gain is 0 (§4.6).
//!
//! The envelope finds them as it runs the sample, which leaves the run as it is,
//! bit for bit ([`Envelope::run_with_corners`]): in closed form where its rates'
//! key holds still, and stretch by stretch between ρ's corners where the key
//! moves ([`Stretch`]), so that its segments end at the run's own instants.
//! Each corner of its law is decided by the progress against the law's own, so
//! that T just before it and just after it are those of the two laws that meet
//! there; and whether its operator sounds, T lying at or above the end level, by
//! the arithmetic that gives the output its level at a sample's instant, a
//! crossing being found wherever that differs between two instants between
//! which T is monotone, so that each is found once whatever the roundings
//! ([`Cut`]).

use keptone_math::MinMax;

use crate::binary64::finite;
use crate::jet::Jet;
use crate::pieces::{Budget, Keys};
use crate::time::Instant;

use super::super::progress::Stretch;
use super::{ENDS, End, Envelope, Parameters, Settings, Side, Stage, instant_after};

/// The corners of an envelope's level that its search gives within one sample
/// (MATH §10.10), at most, beside one for each piece that its rates' key may
/// take of the sample, `osc.max_pieces`: the [`ENDS`] ends of its segments; in
/// each of the pieces of law before, between and after them the knee and the
/// arrival, and a crossing of the end level up to where T turns, to the knee,
/// to the arrival and to the piece's end; and one up to the end of a ramp of
/// the offset, in one of them.
pub const CORNERS: usize = ENDS + 6 * (ENDS + 1) + 1;

/// The least distance in samples at which a crossing of the end level is taken
/// after the instant from which it is looked for, u: a sample's instant at which
/// the output still takes T on one side of the level lies before a crossing to
/// the other.
const LEAST: f64 = f64::EPSILON / 2.0;

/// The most halvings of the time between two instants between which a ramp of
/// the offset may turn T: a part 2⁻⁶⁰ of it long is taken as one on which T is
/// monotone, as a rates' key's piece is halved (`super::super::progress`).
const HALVINGS: usize = 60;

/// 1 + 2⁻⁴⁰, by which a bound of T's curvature is taken larger, so that the
/// roundings of its terms, a few u of each, never make it smaller than the
/// curvature.
const MARGIN: f64 = 1.0 + 1.0 / 1_099_511_627_776.0;

/// A corner of an envelope's level inside a sample, which a voice's output
/// takes as a discontinuity (MATH §10.10): its instant, and T's jet on either
/// side of it at the offset there, its value with its slope and curvature in
/// time, none where it is silent. It is the end of a segment, where the next
/// starts, a rise jumping as §4.3 says, or where the level goes on by the
/// segment's law into the hold or the rest; where a fall or an attack reaches
/// its target within its piece of law, its slope and curvature falling to 0;
/// where an attack passes its knee, its curvature jumping; where its speed or
/// the speed's slope in time changes, its slope or its curvature jumping; or
/// where its level crosses the end level of `eg.end_db` within its piece of
/// law, T the same on either side and the operator's gain 0 on the side below
/// (MATH §4.6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corner {
    /// Its instant.
    pub at: Instant,
    /// T's jet just before it.
    pub before: Option<Jet>,
    /// T's jet just after it.
    pub after: Option<Jet>,
    /// Whether its operator sounds just before it and just after it, T lying
    /// at or above the end level, where that is given ([`Cut`]); T's own value
    /// there may round to the other side of that level.
    pub sounds: Option<[bool; 2]>,
}

/// The end level of `eg.end_db` as the corners of an operator's envelope take
/// it over a sample (MATH §4.6, §10.10): the level below which the operator's
/// gain is 0, and the ramp that moves its offset there, where a change made one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    /// The end level.
    pub level: f64,
    /// The ramp of the operator's offset, none where the offset holds still.
    pub ramp: Option<OffsetRamp>,
}

/// A ramp of an operator's offset O that a change made (MATH §4.7): O moves
/// linearly up to its end and holds still from there on, or the operator falls
/// silent there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffsetRamp {
    /// O's slope up to its end, in steps a sample.
    pub slope: f64,
    /// Its end, none where that lies beyond the samples that an instant counts.
    pub end: Option<Instant>,
    /// O just before its end, the ramp's target.
    pub target: f64,
    /// Whether the operator falls silent at its end.
    pub silent: bool,
}

impl Cut {
    /// It as it holds from an instant on: with no ramp from the ramp's end on,
    /// and none where the operator falls silent there.
    fn since(&self, at: Instant) -> Option<Self> {
        match self.ramp {
            Some(ramp) if ramp.end.is_some_and(|end| end <= at) => (!ramp.silent).then_some(Self {
                ramp: None,
                level: self.level,
            }),
            _ => Some(*self),
        }
    }

    /// O just before an instant, given O there: the ramp's target at its end.
    fn before(&self, at: Instant, there: f64) -> f64 {
        match self.ramp {
            Some(ramp) if ramp.end == Some(at) => ramp.target,
            _ => there,
        }
    }

    /// O's slope while its ramp moves it, 0 without one.
    fn slope(&self) -> f64 {
        self.ramp.map_or(0.0, |ramp| ramp.slope)
    }
}

/// An instant, and the progress that a piece of law has made by it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Reached {
    /// The instant.
    pub(super) at: Instant,
    /// The progress.
    pub(super) progress: f64,
}

/// An instant with the progress of a piece of law there, and T less the end
/// level.
type Lying = (Reached, f64);

/// How a piece of law makes its progress from one instant to a later one within
/// a sample (MATH §4.7).
#[derive(Clone, Copy)]
pub(super) enum Course<'a> {
    /// At its step, its rates' key holding still: its closed form.
    Even,
    /// On a stretch of a piece of its rates' key, which moves.
    Moving {
        /// The sample's start.
        sample: Instant,
        /// The samples from there to the start of the key's piece.
        start: f64,
        /// The progress that the piece of law had made by that start.
        made: f64,
        /// The stretch.
        stretch: &'a Stretch,
    },
}

impl Course<'_> {
    /// An instant with the progress that an envelope's piece of law has made by
    /// it.
    fn reached(&self, envelope: &Envelope, at: Instant) -> Reached {
        let progress = match *self {
            Self::Even => envelope.progress(at),
            Self::Moving {
                sample,
                start,
                made,
                stretch,
            } => finite(made + stretch.progress(at.samples_since(sample) - start)),
        };
        Reached { at, progress }
    }

    /// Where an envelope's piece of law makes a progress after one instant and at
    /// another at the latest, before its segment's end's progress, whose corner
    /// is the end's: in closed form where the progress left from the piece's
    /// start is made at its step, as [`Envelope::end`] finds its segment's end,
    /// and on a stretch where the stretch makes it ([`Stretch::reaches`]); none
    /// elsewhere.
    fn when(&self, envelope: &Envelope, progress: f64, (from, to): (Reached, Reached)) -> Option<Reached> {
        let piece = &envelope.piece;
        if piece.end.is_some_and(|end| progress >= end) {
            return None;
        }
        let at = match *self {
            Self::Even => {
                let made = envelope.made();
                if progress <= made {
                    return None;
                }
                piece
                    .start
                    .after(finite(progress - made) / piece.step)
                    .filter(|&at| at > from.at && at <= to.at)?
            }
            Self::Moving {
                sample,
                start,
                made,
                stretch,
            } => {
                if progress <= from.progress || progress > to.progress {
                    return None;
                }
                let samples = finite(start + stretch.reaches(finite(progress - made)));
                let at = instant_after(sample, samples.at_least(LEAST));
                if at < from.at {
                    from.at
                } else if at > to.at {
                    to.at
                } else {
                    at
                }
            }
        };
        Some(Reached { at, progress })
    }

    /// An envelope's progress a sample at an instant, with its slope in time.
    fn speed(&self, envelope: &Envelope, at: Instant) -> (f64, f64) {
        match *self {
            Self::Even => (envelope.piece.step, 0.0),
            Self::Moving {
                sample, start, stretch, ..
            } => stretch.step(at.samples_since(sample) - start),
        }
    }

    /// The largest progress a sample between two instants, and a bound of its
    /// slope in time there.
    fn fastest(&self, envelope: &Envelope, one: Instant, other: Instant) -> (f64, f64) {
        match *self {
            Self::Even => (envelope.piece.step, 0.0),
            Self::Moving {
                sample, start, stretch, ..
            } => stretch.largest(one.samples_since(sample) - start, other.samples_since(sample) - start),
        }
    }
}

/// What finds the corners of an envelope's level as a run goes over a sample, in
/// their order (MATH §10.10): the end level with the ramp of the offset, as
/// they hold from the last instant that it has come to, and whether the operator
/// sounds from there on.
pub(super) struct Finder<'a> {
    /// The end level, none where it is not given or the operator has fallen
    /// silent.
    cut: Option<Cut>,
    /// Whether the operator sounds, T lying at or above the end level.
    sounds: bool,
    /// The last stretch, at whose end the next one starts, none where no
    /// stretch of the sample came before or a segment has ended since.
    last: Option<Stretch>,
    /// The halvings left.
    halvings: Budget,
    /// How many corners it may still give.
    room: usize,
    /// Whether it has found more than it may give.
    full: bool,
    /// What takes each corner.
    visit: &'a mut dyn FnMut(Corner),
}

impl Finder<'_> {
    /// Gives a corner, where it may give one more.
    fn give(&mut self, corner: Corner) {
        if self.room == 0 {
            self.full = true;
            return;
        }
        self.room -= 1;
        (self.visit)(corner);
    }

    /// Comes to an instant, at or after the end of the offset's ramp from there
    /// on where it lies there ([`Cut::since`]).
    fn since(&mut self, at: Instant) {
        if let Some(cut) = self.cut {
            self.cut = cut.since(at);
            self.sounds = self.sounds && self.cut.is_some();
        }
    }

    /// O on either side of an instant, the two the same but at the end of its
    /// ramp.
    fn sides(&self, at: Instant, offset: &impl Fn(Instant) -> f64) -> [f64; 2] {
        let there = offset(at);
        [self.cut.map_or(there, |cut| cut.before(at, there)), there]
    }

    /// Whether the operator sounds just before an instant and just after it,
    /// where T crosses no level there: it falls silent at the end of a ramp to
    /// silence. None where no end level is given.
    fn sounding(&self, at: Instant) -> Option<[bool; 2]> {
        let cut = self.cut?;
        Some([self.sounds, self.sounds && cut.since(at).is_some()])
    }

    /// Whether the operator sounds where an envelope's piece of law has made a
    /// progress, at an offset O: T at or above the end level, false where that
    /// is not given.
    fn heard(&self, envelope: &Envelope, progress: f64, offset: f64) -> bool {
        self.cut
            .is_some_and(|cut| envelope.value(progress, offset).is_some_and(|level| level >= cut.level))
    }

    /// A corner of an envelope's piece of law where it has made a progress along
    /// a course: T on either side at the offset O on that side and the course's
    /// speed there.
    fn corner(
        envelope: &Envelope,
        course: &Course<'_>,
        there: Reached,
        [before, after]: [f64; 2],
        sounds: Option<[bool; 2]>,
    ) -> Corner {
        let speed = course.speed(envelope, there.at);
        Corner {
            at: there.at,
            before: envelope.jet_by(there.progress, before, Side::Before, speed),
            after: envelope.jet_by(there.progress, after, Side::After, speed),
            sounds,
        }
    }

    /// Takes an envelope's piece of law from one instant to a later one along a
    /// course, giving its corners between them ([`Envelope::inside`]): up to
    /// the end of its offset's ramp, where that lies between them, and from
    /// there on with the offset holding still or, where the operator falls
    /// silent, with no end level to cross.
    pub(super) fn pass(
        &mut self,
        envelope: &Envelope,
        course: &Course<'_>,
        (from, to): (Reached, Reached),
        offset: &impl Fn(Instant) -> f64,
    ) {
        let ending = self
            .cut
            .and_then(|cut| cut.ramp)
            .and_then(|ramp| ramp.end)
            .filter(|&end| end > from.at && end < to.at);
        let Some(ending) = ending else {
            self.along(envelope, course, (from, to), offset);
            return;
        };
        let there = course.reached(envelope, ending);
        self.along(envelope, course, (from, there), offset);
        self.since(ending);
        self.along(envelope, course, (there, to), offset);
    }

    /// [`Finder::pass`] between two instants between which no ramp of the offset
    /// ends: where an attack passes its knee and where a fall or an attack
    /// reaches its target, in their order, and the crossings of the end level
    /// up to each and to the later instant.
    fn along(
        &mut self,
        envelope: &Envelope,
        course: &Course<'_>,
        (from, to): (Reached, Reached),
        offset: &impl Fn(Instant) -> f64,
    ) {
        let law = envelope.piece.law;
        let reached = |progress: f64| course.when(envelope, progress, (from, to));
        let (knee, arrival) = (law.knee().and_then(reached), law.arrival().and_then(reached));
        let mut left = from;
        for (stop, corner) in [(knee, true), (arrival, true), (Some(to), false)] {
            let Some(stop) = stop else {
                continue;
            };
            let sides = self.sides(stop.at, offset);
            self.cross(envelope, course, (left, stop), sides[0], offset);
            if corner {
                let sounds = self.sounding(stop.at);
                self.give(Self::corner(envelope, course, stop, sides, sounds));
            }
            left = stop;
        }
    }

    /// Takes whether the operator sounds from one instant to a later one, between
    /// which T goes by one branch of its law and its offset along a line,
    /// giving each crossing of the end level between them, `last` the offset
    /// just before the later one.
    ///
    /// Where the offset holds still, T is monotone between them, and it has
    /// crossed the level where the operator sounds at the later and not at the
    /// earlier, or the other way round. While a ramp moves it T may turn, and
    /// the time between them is halved, each part in turn, until T either lies
    /// on one side of the level throughout or is monotone ([`Finder::halved`]).
    fn cross(
        &mut self,
        envelope: &Envelope,
        course: &Course<'_>,
        (from, to): (Reached, Reached),
        last: f64,
        offset: &impl Fn(Instant) -> f64,
    ) {
        let Some(cut) = self.cut else {
            return;
        };
        let lying = |there: Reached, offset: f64| {
            let level = envelope.value(there.progress, offset);
            (there, level.map_or(f64::MIN, |level| finite(level - cut.level)))
        };
        let right = lying(to, last);
        if cut.slope() == 0.0 {
            if (right.1 >= 0.0) != self.sounds {
                let left = lying(from, offset(from.at));
                self.crossed(envelope, course, (left, right), offset, &lying);
            }
            return;
        }
        let (mut left, mut right) = (lying(from, offset(from.at)), right);
        let mut ends = [right; HALVINGS];
        let mut depth = 0;
        loop {
            if depth < HALVINGS
                && let Some(middle) = self.halved(envelope, course, (left, right), cut.slope())
            {
                ends[depth] = right;
                depth += 1;
                right = lying(middle, offset(middle.at));
                continue;
            }
            if (right.1 >= 0.0) != self.sounds {
                self.crossed(envelope, course, (left, right), offset, &lying);
            }
            if depth == 0 {
                return;
            }
            depth -= 1;
            left = right;
            right = ends[depth];
        }
    }

    /// The instant midway between two, where T may cross the end level more than
    /// once between them while a ramp moves the offset at a slope: none where
    /// it lies on one side of the level at both, farther from it than M·L²/8,
    /// which it leaves the line between its values there by at most, M a bound of
    /// |T″| between them and L the samples from one to the other; none where it
    /// is monotone, |T′| midway at least M·L/2, by which it changes at most up to
    /// either; and none where no halving is left, T then taken as monotone. T″ is
    /// the law's curvature in its progress times the speed's square and its slope
    /// times the speed's, each largest in magnitude at the earlier instant, as an
    /// attack's below its knee fall toward it, a fall's and an attack's from there
    /// on holding still.
    fn halved(
        &mut self,
        envelope: &Envelope,
        course: &Course<'_>,
        (left, right): (Lying, Lying),
        slope: f64,
    ) -> Option<Reached> {
        let law = envelope.piece.law;
        let (_, rising, bending) = law.jet(left.0.progress, Side::After)?;
        let span = right.0.at.samples_since(left.0.at);
        let (speed, quickening) = course.fastest(envelope, left.0.at, right.0.at);
        let bend = finite(bending.abs() * finite(speed * speed));
        let bend = finite(finite(bend + finite(rising.abs() * quickening)) * MARGIN);
        let nearest = left.1.abs().at_most(right.1.abs());
        if (left.1 >= 0.0) == (right.1 >= 0.0) && nearest >= finite(finite(bend * span) * span) / 8.0 {
            return None;
        }
        let middle = course.reached(envelope, left.0.at.after(0.5 * span)?);
        let (_, rising, _) = law.jet(middle.progress, Side::After)?;
        let moving = finite(finite(rising * course.speed(envelope, middle.at).0) + slope);
        if moving.abs() >= finite(bend * span) / 2.0 || !self.halvings.take_part() {
            return None;
        }
        Some(middle)
    }

    /// Gives the crossing of the end level between two instants, T on either side
    /// of it at them and monotone between them, and takes the operator's sounding
    /// across it. It lies after the first of the two, by u of a sample at least,
    /// and at the second at the latest.
    fn crossed(
        &mut self,
        envelope: &Envelope,
        course: &Course<'_>,
        (left, right): (Lying, Lying),
        offset: &impl Fn(Instant) -> f64,
        lying: &impl Fn(Reached, f64) -> Lying,
    ) {
        let sounds = !self.sounds;
        let there = self.meeting(envelope, course, (left, right), offset, lying);
        let lasts = self.cut.is_some_and(|cut| cut.since(there.at).is_some());
        let sides = self.sides(there.at, offset);
        let corner = Self::corner(envelope, course, there, sides, Some([self.sounds, sounds && lasts]));
        self.give(corner);
        self.sounds = sounds;
    }

    /// The instant at which T meets the end level between two at which it lies
    /// on either side of it, monotone between them: the later where T lies at the
    /// level there, and elsewhere from where the line through T at the two meets
    /// it, by Newton's iteration within the bracket that they make, each point
    /// taken becoming one of its ends, and from the bracket's middle where a step
    /// leaves it or has not halved T's distance from the level, until that
    /// distance is no more than T's rounding, u times the magnitudes of T, of the
    /// level and of the offsets that T is made of, a last step taken from there,
    /// or the bracket is no longer than u or one of binary64's steps, its later
    /// end then. It lies within e/|T′| samples of the crossing and a few u, e the
    /// errors of T there and T′ its slope.
    fn meeting(
        &self,
        envelope: &Envelope,
        course: &Course<'_>,
        (left, right): (Lying, Lying),
        offset: &impl Fn(Instant) -> f64,
        lying: &impl Fn(Reached, f64) -> Lying,
    ) -> Reached {
        if right.1 == 0.0 {
            return right.0;
        }
        let (level, slope) = self.cut.map_or((0.0, 0.0), |cut| (cut.level, cut.slope()));
        let span = right.0.at.samples_since(left.0.at);
        // A bracket of no length where T leaves the level from the earlier on.
        let (mut low, mut high) = (0.0, if left.1 == 0.0 { 0.0 } else { span });
        let mut next = span * (left.1 / finite(left.1 - right.1));
        let mut distance = f64::INFINITY;
        let samples = loop {
            let samples = if next > low && next < high {
                next
            } else {
                f64::midpoint(low, high)
            };
            if high - low <= LEAST || samples <= low || samples >= high {
                break high;
            }
            let Some(at) = left.0.at.after(samples) else {
                break high;
            };
            let there = offset(at);
            let (reached, gap) = lying(course.reached(envelope, at), there);
            let law = envelope.piece.law.jet(reached.progress, Side::After);
            let rising = law.map_or(0.0, |(_, rising, _)| rising);
            let moving = finite(finite(rising * course.speed(envelope, at).0) + slope);
            next = samples - gap / moving;
            let made_of = [gap, level, level, there, envelope.offset];
            let rounding = LEAST * made_of.iter().fold(0.0, |sum, part| finite(sum + part.abs()));
            if gap.abs() <= rounding {
                break if next > low && next < high { next } else { samples };
            }
            if (gap >= 0.0) == (right.1 >= 0.0) {
                high = samples;
            } else {
                low = samples;
            }
            if gap.abs() > 0.5 * distance {
                next = high;
            }
            distance = gap.abs();
        };
        let samples = samples.at_least(LEAST).at_most(span);
        match left.0.at.after(samples) {
            Some(at) if at < right.0.at => {
                let there = course.reached(envelope, at);
                Reached {
                    at,
                    progress: there.progress.at_most(right.0.progress),
                }
            }
            _ => right.0,
        }
    }

    /// Takes a stretch of a sample on which an envelope's rates' key moves, in a
    /// piece of the key that starts so many samples after the sample does, with
    /// the progress that the envelope's piece of law had made by there: the corner at
    /// its start, where the speed or its slope in time is not the one at the end
    /// of the stretch before while the level moves, and those within it up to
    /// `to`, its end.
    pub(super) fn stretch(
        &mut self,
        envelope: &Envelope,
        (sample, start, made): (Instant, f64, f64),
        stretch: &Stretch,
        to: Option<Reached>,
        offset: &impl Fn(Instant) -> f64,
    ) {
        let reached = |samples: f64, progress: f64| Reached {
            at: instant_after(sample, finite(start + samples)),
            progress: finite(made + progress),
        };
        let from = reached(stretch.start, stretch.made);
        let to = to.unwrap_or_else(|| reached(stretch.end, stretch.done));
        let moves = |(_, rising, bending)| rising != 0.0 || bending != 0.0;
        if let Some(last) = self.last
            && envelope.piece.law.jet(from.progress, Side::After).is_some_and(moves)
        {
            let (speed, now) = (last.step(last.end), stretch.step(stretch.start));
            if !(same(speed.0, now.0) && same(speed.1, now.1)) {
                let sides = self.sides(from.at, offset);
                self.give(Corner {
                    at: from.at,
                    before: envelope.jet_by(from.progress, sides[0], Side::After, speed),
                    after: envelope.jet_by(from.progress, sides[1], Side::After, now),
                    sounds: self.sounding(from.at),
                });
            }
        }
        self.since(from.at);
        let course = Course::Moving {
            sample,
            start,
            made,
            stretch,
        };
        self.pass(envelope, &course, (from, to), offset);
        self.last = Some(*stretch);
    }

    /// Ends an envelope's segment at an instant, as its run does
    /// ([`Envelope::next`]), giving the corner there: T just before it by its
    /// segment's law at the end's progress, at a speed with its slope in time,
    /// and just after it by what starts there, the next segment's law at its
    /// start, or by the segment's own law going on at the end's progress into
    /// the hold or the rest, at the speed that `after` gives of it, and the
    /// offset O on each side. The end, and the progress that the piece of law
    /// going on from there has made; none where it holds.
    pub(super) fn end(
        &mut self,
        envelope: &mut Envelope,
        at: Instant,
        (parameters, settings, key): (&Parameters, &Settings, f64),
        (before, after): ((f64, f64), impl FnOnce(&Envelope) -> (f64, f64)),
        offset: &impl Fn(Instant) -> f64,
    ) -> Option<(End, f64)> {
        let progress = envelope.piece.end?;
        let sides = self.sides(at, offset);
        let first = envelope.jet_by(progress, sides[0], Side::Before, before);
        let stage = envelope.stage;
        let end = envelope.finish(at, parameters, settings, key, sides[1])?;
        let made = match stage {
            Stage::Segment(0 | 1) => 0.0,
            Stage::Segment(_) | Stage::Held | Stage::Resting => progress,
        };
        let (given, sounded) = (self.cut.is_some(), self.sounds);
        self.since(at);
        self.sounds = self.heard(envelope, made, sides[1]);
        self.give(Corner {
            at,
            before: first,
            after: envelope.jet_by(made, sides[1], Side::After, after(envelope)),
            sounds: given.then_some([sounded, self.sounds]),
        });
        self.last = None;
        Some((end, made))
    }
}

/// Whether two speeds, or two of their slopes, are the same number, a 0 of
/// either sign being the other.
fn same(one: f64, other: f64) -> bool {
    finite(one - other) == 0.0
}

impl Envelope {
    /// The corners of its piece of law at instants after one and up to
    /// another, in their order, calling `visit` with each, T on either side at
    /// the offset there (MATH §10.10): where an attack passes its knee before
    /// it reaches its target and where a fall or an attack reaches its target,
    /// at their progresses, a fall's T₀ − Tₜ and an attack's as
    /// [`super::super::attack_progress`] gives them, each only before its
    /// segment's end's progress, whose corner is the end's
    /// ([`Envelope::next_corner`]), and after the progress that its piece had
    /// made by its start, its instant found as [`Envelope::end`] finds its
    /// segment's end's: the progress left from its piece's start over its step;
    /// and where `cut` is given, where T crosses the end level, while a ramp
    /// moves the offset and while it holds still ([`Cut`]). A run finds them on
    /// its way ([`Envelope::run_with_corners`]); this gives a piece's alone, by
    /// its closed form, as the suites compare them.
    ///
    /// Within a piece of law T is monotone while the offset holds still, and
    /// while a ramp moves it, adding a line, between the instants to which the
    /// time between the piece's corners is halved. At each of these T is taken as
    /// [`Envelope::level`] gives it, and where the operator sounds at one and not
    /// at the next, T lying at or above the end level at one alone, the crossing
    /// between them is where T meets the level there: within e/|T′| samples and a
    /// few u, e the errors of T there and T′ its slope at the crossing. A
    /// crossing found so lies after the first of the two, by u at least, and at
    /// the second at the latest.
    pub fn inside(
        &self,
        after: Instant,
        until: Instant,
        offset: impl Fn(Instant) -> f64,
        cut: Option<&Cut>,
        mut visit: impl FnMut(Corner),
    ) {
        let mut finder = self.finder(after, &offset, cut.copied(), u64::MAX, &mut visit);
        let course = Course::Even;
        let ends = [after, until].map(|at| course.reached(self, at));
        finder.pass(self, &course, (ends[0], ends[1]), &offset);
    }

    /// Ends its segment at [`Envelope::end`] and starts what follows there, as
    /// [`Envelope::next`] does, at the offset O there (MATH §4.5), giving the
    /// corner there (MATH §10.10): T just before the end by its segment's law
    /// at the end's progress, and just after it by what starts there, the next
    /// segment's law at its start, or by the segment's own law going on at the
    /// end's progress into the hold or the rest. Nothing where it holds. A run
    /// finds it on its way as [`Envelope::inside`]'s.
    pub fn next_corner(
        &mut self,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        offset: f64,
    ) -> Option<Corner> {
        let at = self.end()?;
        let (mut found, speed) = (None, (self.piece.step, 0.0));
        let mut visit = |corner| found = Some(corner);
        let mut finder = self.finder(at, &|_| offset, None, 0, &mut visit);
        finder.end(
            self,
            at,
            (parameters, settings, key),
            (speed, |envelope: &Self| (envelope.piece.step, 0.0)),
            &|_| offset,
        );
        found
    }

    /// What finds its corners from an instant on, the offset there and the end
    /// level given: whether the operator sounds there as T there says, and room
    /// for [`CORNERS`] and `more` of them.
    fn finder<'a>(
        &self,
        from: Instant,
        offset: &impl Fn(Instant) -> f64,
        cut: Option<Cut>,
        more: u64,
        visit: &'a mut dyn FnMut(Corner),
    ) -> Finder<'a> {
        let mut finder = Finder {
            cut: cut.and_then(|cut| cut.since(from)),
            sounds: false,
            last: None,
            halvings: Budget::of(more),
            room: CORNERS.saturating_add(usize::try_from(more).unwrap_or(usize::MAX)),
            full: false,
            visit,
        };
        finder.sounds = finder.heard(self, self.progress(from), offset(from));
        finder
    }

    /// Runs it over the sample that runs from an instant at the rates' key over
    /// it, `keys`, as [`Envelope::run`] does, bit for bit, calling `ends` as it
    /// does, and calls `visit` with each corner of its level inside the sample,
    /// in their order, T on either side at the offset that a segment starting at
    /// an instant within it takes (MATH §10.10): those of each piece of law
    /// ([`Envelope::inside`]) and each segment's end's
    /// ([`Envelope::next_corner`]), and where the key moves, those at which its
    /// speed or the speed's slope in time changes while T moves; and where the
    /// end level `cut` is given, its crossings of it and whether the operator
    /// sounds on either side of each corner, each going on from the one before,
    /// T jumping across the end level at a segment's end alone.
    ///
    /// It gives whether the operator sounds at the sample's start, from which the
    /// first corner goes on, T there at or above the end level: false where that
    /// is not given. None where the run takes its fallback, or where the corners
    /// are more than [`CORNERS`] and one for each of the pieces that the key may
    /// take, `osc.max_pieces` ([`Keys::limit`]): those that it has given then are
    /// to be left. The halvings of the time over which a ramp of the offset may
    /// turn T are as many at most.
    pub fn run_with_corners(
        &mut self,
        from: Instant,
        keys: &Keys,
        parameters: &Parameters,
        settings: &Settings,
        (offset, cut): (impl Fn(Instant) -> f64, Option<Cut>),
        (mut ends, mut visit): (impl FnMut(End), impl FnMut(Corner)),
    ) -> Option<bool> {
        let mut finder = self.finder(from, &offset, cut, keys.limit(), &mut visit);
        let start = finder.sounds;
        let given = (parameters, settings);
        let found = self.over((from, keys), given, &offset, &mut ends, Some(&mut finder));
        (found && !finder.full).then_some(start)
    }
}

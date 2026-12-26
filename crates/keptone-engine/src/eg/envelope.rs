// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The envelope of an operator (docs/MATH.md §4): its segments toward L1 to L4,
//! timed as the DX7's are, its key events and holds, and the re-anchoring of
//! live changes, its level at each instant in closed form from the start of
//! the piece of law that it is in.
//!
//! The envelope keeps two levels (MATH §4.6). The DX7's, max(T, 16), times
//! its segments: a segment starts, waits and ends where the DX7's would, with
//! its level and its target taken no lower than its floor, 16. Its own, T,
//! which it gives, goes on below the floor toward the target of the segment it is
//! in, by that segment's law, and stays where it reaches it; a segment that
//! rises as the DX7 takes it starts it from max(T, 16). So max(T, 16) is the
//! DX7's level at every instant.
//!
//! Its levels are its own part of the total level, E − 4256, which T = E + O −
//! 4256 leaves of T without the offset O (MATH §3.3, §4.7); the level that it
//! gives at an instant adds the offset there, so that a change of O moves T and
//! every target and leaves the segments where they were. The laws that depend on
//! T, the attack's, the jump and the floor, take it at the offset that its segment
//! started with. A piece
//! of law counts its progress ∫ρ dt from an instant at its speed, which holds
//! still within it: a change of a rate, a level, the rate scaling or the key
//! of the rates starts a new piece there (§4.7). Where the key of the rates
//! moves, a voice works out the progress over each stretch of time that it takes
//! ([`Envelope::carry`]) and adds it to the one from which the piece of law counts.
//!
//! Its time is the engine's, in instants (§0.1). At each instant, the segments
//! that end at or before it end first ([`Envelope::end`], [`Envelope::next`]);
//! then the events there act (MATH §0.3). [`Envelope::going`] gives the form in
//! which its level goes on from an instant and where that form ends, at which a
//! voice ends the stretch that it takes (§11.3).

use keptone_math::MinMax;
use keptone_math::eft::two_sum;

use crate::binary64::{finite, same};
use crate::level::{envelope as envelope_level, total};
use crate::time::{Instant, Quantum};

use super::{ASYMPTOTE, FLOOR, JUMP, KNEE, RateLaw, attack_progress, attack_progress_over, climb, rate, speed, wait};

/// The offset O at which the envelope of an operator that is silent runs, its
/// level λ at or below 0 (MATH §3.2): every level of an envelope lies there
/// below the floor of MATH §4.6, as it does at any O below 400, so that its segments
/// take the floor's timing, as the DX7's do for an operator so far down
/// (§4.6), and an offset that a moving scaling key raises later (§2.6) moves
/// its levels as a live change of O does (§4.7).
pub const SILENT: f64 = 0.0;

/// The most segments that end within one sample: segments 0, 1 and 2 to the
/// hold, or segment 3 to the rest, and one more for a key-on's.
pub const ENDS: usize = 4;

/// The settings that an envelope takes (MATH §17), and the engine's rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The engine's sample rate fₑ, at which instants count samples.
    pub sample_rate: f64,
    /// `eg.clock_hz`.
    pub clock_hz: f64,
    /// `eg.rate_law`.
    pub rate_law: RateLaw,
    /// `eg.attack_jump`.
    pub attack_jump: bool,
    /// `eg.static_segments`: `dx7`, true, waits; `none`, false, does not.
    pub waits: bool,
}

/// An operator's parameters that its envelope takes (MATH §4): its rates R1 to
/// R4 and its levels L1 to L4, 0 to 99 on their scales, and its rate scaling
/// KRS, 0 to 7.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parameters {
    /// R1 to R4.
    pub rates: [f64; 4],
    /// L1 to L4.
    pub levels: [f64; 4],
    /// KRS.
    pub rate_scaling: f64,
}

/// Where an envelope is (MATH §4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// In a segment, 0 to 3, toward L1 to L4.
    Segment(u8),
    /// Past segment 2, holding at L3 while the key or the pedal holds the note.
    Held,
    /// Past segment 3, at L4.
    Resting,
}

/// The law of a piece: the envelope's own part of the level, T less the offset, as a
/// function of its progress.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    /// A level that holds still, or silence, none being −∞.
    Still(Option<f64>),
    /// A fall at the speed from a level to a target, or on toward −∞.
    Fall { from: f64, to: Option<f64> },
    /// An attack from a level to a target (§4.3), whose T is theirs at the offset at its
    /// segment's start.
    Rise { from: f64, to: f64, offset: f64 },
}

impl Law {
    /// The level after a progress of 0 or more: a fall's start less Φ, and an attack's
    /// more what it has climbed ([`climb`]), each stopping at its target.
    fn level(self, progress: f64) -> Option<f64> {
        match self {
            Self::Still(level) => level,
            Self::Fall { from, to } => {
                let fallen = finite(from - progress);
                Some(to.map_or(fallen, |to| fallen.at_least(to)))
            }
            Self::Rise { from, to, offset } => Some(finite(from + climb(finite(from + offset), progress)).at_most(to)),
        }
    }

    /// The level after a progress as what follows it there takes it: its target itself
    /// from its arrival on, which the rounding of [`Law::level`] may leave a few steps of
    /// binary64 off, so that a segment toward the same level does not move.
    fn settled(self, progress: f64) -> Option<f64> {
        match self {
            Self::Fall { to: Some(to), .. } | Self::Rise { to, .. }
                if self.arrival().is_some_and(|arrival| progress >= arrival) =>
            {
                Some(to)
            }
            _ => self.level(progress),
        }
    }

    /// The law that goes on after a progress at which its segment has ended: once it has
    /// reached its target, that level holding still, so that its arrival, the end's own
    /// corner, is not found again however the sums of its progress round.
    fn onward(self, progress: f64) -> Self {
        if self.arrival().is_some_and(|arrival| progress >= arrival) {
            Self::Still(self.settled(progress))
        } else {
            self
        }
    }

    /// The progress at which it reaches its target, A, none where it holds
    /// still or falls on toward −∞: a fall's start less its target, within u of itself
    /// beside their errors, and an attack's as [`attack_progress`] gives it, the
    /// progress at which its segment's own move ends (MATH §4.2, §4.3).
    fn arrival(self) -> Option<f64> {
        match self {
            Self::Still(_) | Self::Fall { to: None, .. } => None,
            Self::Fall { from, to: Some(to) } => Some(finite(from - to)),
            Self::Rise { from, to, offset } => {
                let [start, target] = [from, to].map(|level| finite(level + offset));
                Some(attack_progress_over(start, target, finite(to - from)))
            }
        }
    }
}

/// How the envelope's own part of the level, T less the offset, goes with its progress Φ up to
/// its next change of form (MATH §4.2, §4.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Going {
    /// It holds still, silent where it is none.
    Still(Option<f64>),
    /// A line, `level` where Φ is 0: down as Φ goes up in a fall, and up with it in an attack from
    /// its knee on.
    Line {
        /// Its value at Φ = 0.
        level: f64,
        /// Whether it goes up.
        up: bool,
    },
    /// An attack below its knee: `top` less `distance`·2^(−Φ/(256 ln 2)).
    Curve {
        /// What it goes toward.
        top: f64,
        /// How far below that it lies at Φ = 0.
        distance: f64,
    },
}

/// A piece of law: a law from an instant on, at a speed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    /// The instant from which its progress counts at its step.
    start: Instant,
    /// The progress that it had made by `start`: 0 where it begins there, and
    /// where the rates' key moves (MATH §4.7) the sum of what the samples
    /// since its beginning have made, beside `low`.
    base: f64,
    /// What the sums of `base` have rounded away.
    low: f64,
    /// Its progress a sample from `start`, ρ/fₑ.
    step: f64,
    /// The rates' key at which its step is taken.
    key: f64,
    /// Its law.
    law: Law,
    /// The progress from its start at which its segment ends, none where the
    /// envelope holds.
    end: Option<f64>,
}

/// The level of a target L, the envelope's own part of T(L), E(L) − 4256; none for an
/// L at or below 0, whose target is −∞ (MATH §3.3, §4.6).
pub(crate) fn target(level: f64) -> Option<f64> {
    envelope_level(level).map(|envelope| total(envelope, 0.0))
}

/// The level from which a segment that rises to a target starts where it jumps (MATH
/// §4.3): from below [`JUMP`] at the offset at its start, there, or at the target where
/// that lies below it.
fn jumped(from: f64, to: f64, offset: f64) -> f64 {
    let jump = finite(JUMP - offset);
    if from < jump { to.at_most(jump) } else { from }
}

/// The law of a segment that the DX7 does not see rise, its own level going
/// toward its own target as its own direction says (MATH §4.6): a fall, a rise
/// that jumps as at a segment's start, there being one below the floor, or a
/// level that holds. From −∞, a rise takes its target at once where it jumps
/// and never leaves −∞ where it does not.
fn own_law(from: Option<f64>, to: Option<f64>, jumps: bool, offset: f64) -> Law {
    match (from, to) {
        (None, Some(to)) if jumps => Law::Still(Some(to)),
        (None, _) => Law::Still(None),
        (Some(level), None) => Law::Fall { from: level, to: None },
        (Some(level), Some(to)) if to < level => Law::Fall {
            from: level,
            to: Some(to),
        },
        (Some(level), Some(to)) if to > level => Law::Rise {
            from: if jumps { jumped(level, to, offset) } else { level },
            to,
            offset,
        },
        (Some(level), Some(_)) => Law::Still(Some(level)),
    }
}

/// The envelope of an operator (MATH §4).
///
/// Its level at an instant follows its piece's law at the progress Φ = Φ₀ +
/// step·Δ, Δ the samples since the piece's start, the step ρ/fₑ and Φ₀ the
/// progress of the stretches of time since the law's start over which the rates' key
/// moved, 0 where it did over none, each the integral of a series (MATH §11.3) and their
/// sum's roundings kept beside it, so that it rounds within u|Φ|.
/// The speed is within 2.5u of its value at the rate that [`rate`] gives, 2.86u
/// under the exponential law ([`speed`]), and within a quarter of the rate's
/// error more, the speed's slope in the rate being at most a quarter of the
/// speed; the quotient rounds within u, Δ within u(|Δ| + 1/2) and the product
/// within u: the progress lies within Φ(ε + 2u) + u·step/2 of ∫ρ dt at the
/// parameters' binary64 values, ε the step's relative error, and a step more
/// for each sample of its start's error. A law passes the progress's error on
/// by its slope, 1 for a fall and max(1, 2 + (3840 − T₀)/256) for an attack
/// from T₀, beside its own ([`climb`]) and its sum's rounding; a piece starts from a
/// target, which carries the errors of E(L) ([`envelope_level`]) and of E − 4256, or
/// from where the piece before it was, whose error its law passes on; and an end lies
/// within its start's error, and its progress's and the step's over the step, of the
/// exact instant. T is the level and the offset there, rounded once more.
/// `scripts/envelope_references.py` follows these through every piece of the
/// scenarios that tests/envelope.rs runs, and `scripts/signal_references.py` checks the
/// levels along moving keys by the outputs that they make.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Envelope {
    /// Where it is.
    stage: Stage,
    /// Its piece of law.
    piece: Piece,
    /// The instant at which its piece of law began: its segment, its hold or
    /// its rest, or a change that re-anchored it; the piece's own start moves on
    /// with the stretches over which the rates' key moves.
    anchored: Instant,
    /// The offset O at its segment's start (MATH §4.7).
    offset: f64,
    /// The progress that its segment made before its piece started, which its
    /// wait counts (MATH §4.7).
    counted: f64,
    /// The steps by which its level, as the DX7 takes it, had moved since its segment began when
    /// its piece did, which shorten the wait (MATH §4.4, §4.7).
    path: f64,
    /// That level where its piece began, before a jump.
    origin: f64,
}

/// Where an envelope has come to on a stretch of time toward a target on its way (MATH §4.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Arrived {
    /// Its own part of the level, none where it is silent.
    pub level: Option<f64>,
    /// Whether that is its target's.
    pub met: bool,
    /// The steps by which its level, as the DX7 takes it, has moved since its segment began.
    pub moved: f64,
    /// Whether its segment is over.
    pub over: bool,
}

/// Where an envelope is, from which it goes on toward a target on its way (MATH §4.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Whereabouts {
    /// Its own part of the level, none where it is silent.
    pub level: Option<f64>,
    /// The offset at its segment's start.
    pub offset: f64,
    /// The progress that its segment has made.
    pub counted: f64,
    /// The steps by which its level, as the DX7 takes it, has moved since the segment began.
    pub moved: f64,
    /// The progress for which its segment waits where it does not move, none where it holds.
    pub wait: Option<f64>,
    /// Whether a rise from below [`JUMP`] starts there.
    pub jumps: bool,
}

impl Envelope {
    /// The envelope of a voice that has had no note, or whose note has ended
    /// (MATH §4.5): resting at L4's level at an offset, from an instant on, as
    /// a key-on takes it.
    #[must_use]
    pub fn new(parameters: &Parameters, offset: f64, at: Instant) -> Self {
        let law = Law::Still(target(parameters.levels[3]));
        Self {
            stage: Stage::Resting,
            piece: Piece {
                start: at,
                base: 0.0,
                low: 0.0,
                step: 0.0,
                key: f64::NEG_INFINITY,
                law,
                end: None,
            },
            anchored: at,
            offset,
            counted: 0.0,
            path: 0.0,
            origin: 0.0,
        }
    }

    /// Where it is.
    #[must_use]
    pub const fn stage(&self) -> Stage {
        self.stage
    }

    /// The instant at which its piece of law began: where its segment, its
    /// hold or its rest began, at a key event or where the segment before it
    /// ended, or where a change re-anchored it (MATH §4.4, §4.7).
    #[must_use]
    pub const fn start(&self) -> Instant {
        self.anchored
    }

    /// The progress that its piece had made by its start.
    fn made(&self) -> f64 {
        finite(self.piece.base + self.piece.low)
    }

    /// The progress of its piece at an instant: what it had made by its start
    /// and its step times the samples since, none before it.
    pub(crate) fn progress(&self, at: Instant) -> f64 {
        let moved = finite(self.piece.step * at.samples_since(self.piece.start).at_least(0.0));
        finite(self.piece.base + (self.piece.low + moved))
    }

    /// T at an instant at or after its piece's start, at the offset O there; none
    /// where it is silent, at −∞ (MATH §4.6).
    #[must_use]
    pub fn level(&self, at: Instant, offset: f64) -> Option<f64> {
        self.value(self.progress(at), offset)
    }

    /// Whether its piece runs at the speed of a key of the rates, at which its
    /// closed form goes on over a sample where that key holds still
    /// ([`Envelope::run`]).
    pub(crate) fn runs_at(&self, key: f64) -> bool {
        same(self.piece.key, key)
    }

    /// The rates' key at whose speed its piece runs.
    pub(crate) const fn key(&self) -> f64 {
        self.piece.key
    }

    /// Its progress a sample, which holds still while the rates' key does.
    #[must_use]
    pub const fn step(&self) -> f64 {
        self.piece.step
    }

    /// Whether its progress at an instant has come to another, within what the progress rounds by
    /// and what it makes in the least distance of two places in a quantum.
    fn has_come(&self, progress: f64, goal: f64) -> bool {
        const ROUNDING: f64 = 8.0 * f64::EPSILON;
        goal - progress <= self.piece.step.mul_add(Quantum::GRAIN, ROUNDING * goal.abs())
    }

    /// How its level goes on from an instant, its progress there and the progress at which that
    /// next changes its form or its segment ends, none where neither comes.
    #[must_use]
    pub fn going(&self, at: Instant) -> (Going, f64, Option<f64>) {
        let progress = self.progress(at);
        let law = self.piece.law;
        // What is still to come of the changes of form.
        let mut next = self.piece.end.filter(|&end| !self.has_come(progress, end));
        let arrival = law.arrival();
        let going = if arrival.is_some_and(|arrival| self.has_come(progress, arrival)) {
            Going::Still(law.settled(f64::INFINITY))
        } else {
            if let Some(arrival) = arrival {
                next = Some(next.map_or(arrival, |next| next.at_most(arrival)));
            }
            match law {
                Law::Still(level) => Going::Still(level),
                Law::Fall { from, .. } => Going::Line { level: from, up: false },
                Law::Rise { from, offset, .. } => {
                    let start = finite(from + offset);
                    let knee = attack_progress(start, KNEE);
                    if start >= KNEE {
                        Going::Line { level: from, up: true }
                    } else if self.has_come(progress, knee) {
                        Going::Line {
                            level: finite(finite(KNEE - offset) - knee),
                            up: true,
                        }
                    } else {
                        next = next.map(|next| next.at_most(knee));
                        Going::Curve {
                            top: finite(ASYMPTOTE - offset),
                            distance: finite(ASYMPTOTE - start),
                        }
                    }
                }
            }
        };
        (going, progress, next)
    }

    /// Ends its segment at an instant at which its progress has come to the segment's end, and
    /// starts what follows, as [`Envelope::next`] does at [`Envelope::end`]; false, and nothing
    /// done, where it has not, or where the envelope holds.
    pub fn pass(
        &mut self,
        at: Instant,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        offset: impl FnOnce() -> f64,
    ) -> bool {
        let over = self.piece.end.is_some_and(|end| self.has_come(self.progress(at), end));
        over && self.finish(at, parameters, settings, key, offset())
    }

    /// The rate R of its stage and its rate scaling KRS, by which its speed follows the rates'
    /// key.
    #[must_use]
    pub fn paces(&self, parameters: &Parameters) -> (f64, f64) {
        (parameters.rates[self.index()], parameters.rate_scaling)
    }

    /// Its level at a progress of its piece as the DX7 takes it, no lower than its floor.
    fn shown(&self, progress: f64) -> f64 {
        let floor = finite(FLOOR - self.offset);
        let level = self.piece.law.settled(progress);
        level.map_or(floor, |level| level.at_least(floor))
    }

    /// The steps by which that has moved since its segment began.
    fn moved(&self, progress: f64) -> f64 {
        finite(self.path + (self.shown(progress) - self.origin).abs())
    }

    /// Goes on from an instant at the speed of a key of the rates, its progress there kept.
    pub fn rekey(&mut self, at: Instant, key: f64, parameters: &Parameters, settings: &Settings) {
        if !self.runs_at(key) {
            self.freeze(at);
            self.settle(at, key, parameters, settings);
        }
    }

    /// Where it is at an instant.
    pub(crate) fn whereabouts(&self, at: Instant, settings: &Settings) -> Whereabouts {
        let progress = self.progress(at);
        let waits = |segment: u8| if settings.waits { wait(segment == 0, 0.0) } else { 0.0 };
        Whereabouts {
            level: self.piece.law.settled(progress),
            offset: self.offset,
            counted: finite(self.counted + progress),
            moved: self.moved(progress),
            wait: match self.stage {
                Stage::Segment(segment) => Some(waits(segment)),
                Stage::Held | Stage::Resting => None,
            },
            jumps: settings.attack_jump,
        }
    }

    /// Goes on, from where it has come to over a stretch of time from an instant to another on which
    /// it made a progress toward a target on its way, toward that target where it is now; its
    /// segment ends there where it is over.
    pub(crate) fn arrive(
        &mut self,
        (from, to): (Instant, Instant),
        (progress, arrived): (f64, Arrived),
        (parameters, settings, key): (&Parameters, &Settings, f64),
    ) {
        self.counted = finite(self.counted + finite(self.progress(from) + progress));
        self.path = arrived.moved;
        let level = if arrived.met {
            target(parameters.levels[self.index()])
        } else {
            arrived.level
        };
        self.anchor(to, level, parameters, settings, key);
        if arrived.over {
            self.piece.end = Some(0.0);
        }
    }

    /// The index of the level toward which it goes, or at which it holds, and of its rate.
    pub(crate) const fn index(&self) -> usize {
        match self.stage {
            Stage::Segment(0) => 0,
            Stage::Segment(1) => 1,
            Stage::Segment(2) | Stage::Held => 2,
            Stage::Segment(_) | Stage::Resting => 3,
        }
    }

    /// Goes on from an instant at the speed of its rate and its rate scaling as they are now.
    pub(crate) fn repace(&mut self, at: Instant, key: f64, parameters: &Parameters, settings: &Settings) {
        self.freeze(at);
        self.settle(at, key, parameters, settings);
    }

    /// Its progress over a stretch of time from an instant to another, along which the rates' key
    /// moved: from there on it goes on at the key at its end.
    pub fn carry(
        &mut self,
        (from, to): (Instant, Instant),
        progress: f64,
        key: f64,
        (parameters, settings): (&Parameters, &Settings),
    ) {
        self.freeze(from);
        self.add(progress);
        self.settle(to, key, parameters, settings);
    }

    /// T at a progress of its piece of law, at an offset O; none where it is
    /// silent.
    fn value(&self, progress: f64, offset: f64) -> Option<f64> {
        let level = self.piece.law.level(progress)?;
        Some(finite(level + offset))
    }

    /// The instant at which its segment ends, where the DX7's level has reached
    /// its target and its wait is over (MATH §4): none while it holds, and none
    /// where its speed is 0 or the instant lies beyond the samples that an
    /// instant counts.
    #[must_use]
    pub fn end(&self) -> Option<Instant> {
        let left = finite(self.piece.end? - self.made());
        if left <= 0.0 {
            Some(self.piece.start)
        } else {
            self.piece.start.after(left / self.piece.step)
        }
    }

    /// Ends its segment at [`Envelope::end`] and starts what follows there, at
    /// the offset O there (MATH §4.5): after segment 0 or 1 the next, from the
    /// level that the segment's law gives at its end's progress; after segment
    /// 2 the hold at L3, and after segment 3 the rest at L4, in each of which
    /// the level goes on by the segment's law, or holds its target once it has
    /// reached it. False, and nothing done, where it holds.
    pub fn next(&mut self, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) -> bool {
        self.end()
            .is_some_and(|at| self.finish(at, parameters, settings, key, offset))
    }

    /// Ends its segment at an instant at which its progress reaches the
    /// segment's end, and starts what follows there, as [`Envelope::next`]
    /// does at [`Envelope::end`]; false where it holds.
    fn finish(&mut self, at: Instant, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) -> bool {
        let Some(progress) = self.piece.end else {
            return false;
        };
        match self.stage {
            Stage::Segment(segment @ 0..=1) => {
                self.begin(segment + 1, at, progress, parameters, settings, key, offset);
            }
            Stage::Segment(segment) => {
                self.stage = if segment == 2 { Stage::Held } else { Stage::Resting };
                self.piece.law = self.piece.law.onward(progress);
                self.piece.end = None;
                self.anchored = at;
            }
            Stage::Held | Stage::Resting => return false,
        }
        true
    }

    /// A key-on at an instant, at the key of the rates and the offset O there
    /// (MATH §4.5): segment 0 from the level there, as the DX7's firmware has
    /// the EGS start it.
    pub fn key_on(&mut self, at: Instant, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) {
        self.begin(0, at, self.progress(at), parameters, settings, key, offset);
    }

    /// A key-off at an instant, once neither the key nor the pedal holds the note
    /// (MATH §4.5): segment 3 from the level there, by the rise or the fall as
    /// its direction says, a wait ending with the segment it was in. Nothing
    /// where segment 3 or the rest after it has begun.
    pub fn key_off(&mut self, at: Instant, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) {
        if matches!(self.stage, Stage::Segment(3) | Stage::Resting) {
            return;
        }
        self.begin(3, at, self.progress(at), parameters, settings, key, offset);
    }

    /// A change at an instant to its rates or levels, its rate scaling or the key
    /// of the rates (MATH §4.7): its law re-anchored there, from its level there
    /// toward its new target at its new speed, a rise jumping as at a segment's
    /// start, at its segment's offset, and its wait keeping what it has counted.
    /// A change of the offset alone needs none: [`Envelope::level`] takes it.
    pub fn change(&mut self, at: Instant, parameters: &Parameters, settings: &Settings, key: f64) {
        let progress = self.progress(at);
        let level = self.piece.law.settled(progress);
        if matches!(self.stage, Stage::Segment(_)) {
            (self.counted, self.path) = (finite(self.counted + progress), self.moved(progress));
        }
        self.anchor(at, level, parameters, settings, key);
    }

    /// Takes its piece's progress at an instant into its base, from which it
    /// counts at no step: the progress that a sample on which the rates' key
    /// moves adds to.
    fn freeze(&mut self, at: Instant) {
        let moved = finite(self.piece.step * at.samples_since(self.piece.start).at_least(0.0));
        let (base, error) = two_sum(self.piece.base, finite(self.piece.low + moved));
        self.piece.base = finite(base);
        self.piece.low = if base.is_finite() { error } else { 0.0 };
        self.piece.start = at;
        self.piece.step = 0.0;
    }

    /// Adds a progress to its base, keeping what the sum rounds away beside it.
    fn add(&mut self, progress: f64) {
        let (base, error) = two_sum(self.piece.base, progress);
        if base.is_finite() {
            self.piece.base = base;
            self.piece.low = finite(self.piece.low + error);
        } else {
            // A sum beyond binary64, held at its largest number, which keeps
            // nothing beside it (MATH §0.5).
            self.piece.base = finite(base);
            self.piece.low = 0.0;
        }
    }

    /// Its closed form from an instant on at the speed of a key, which a sample
    /// where the key holds still there takes on.
    fn settle(&mut self, at: Instant, key: f64, parameters: &Parameters, settings: &Settings) {
        let (r, sensitivity) = self.paces(parameters);
        let rho = speed(rate(r, sensitivity, key), settings.clock_hz, settings.rate_law);
        self.piece.start = at;
        self.piece.key = key;
        self.piece.step = finite(rho / settings.sample_rate);
    }

    /// Starts a segment at an instant from the level at a progress of its piece of law, at
    /// an offset.
    #[expect(
        clippy::too_many_arguments,
        reason = "a segment's start takes all that it depends on"
    )]
    fn begin(
        &mut self,
        segment: u8,
        at: Instant,
        progress: f64,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        offset: f64,
    ) {
        let from = self.piece.law.settled(progress);
        self.stage = Stage::Segment(segment);
        self.offset = offset;
        (self.counted, self.path) = (0.0, 0.0);
        self.anchor(at, from, parameters, settings, key);
    }

    /// Anchors its law at an instant, from a level there toward its target at
    /// its speed, and its end where the DX7's segment ends (MATH §4.3–§4.6):
    /// where the DX7 sees it rise, an attack from max(T, 16), jumping, and
    /// elsewhere its own level's law, the DX7 falling or holding still; its wait
    /// counting what it has counted before.
    fn anchor(&mut self, at: Instant, from: Option<f64>, parameters: &Parameters, settings: &Settings, key: f64) {
        let index = self.index();
        let to = target(parameters.levels[index]);
        let rho = speed(
            rate(parameters.rates[index], parameters.rate_scaling, key),
            settings.clock_hz,
            settings.rate_law,
        );
        // The two as the DX7 takes them, no lower than its floor, −∞ at the floor.
        let (offset, jumps) = (self.offset, settings.attack_jump);
        let floor = finite(FLOOR - offset);
        let [shown_from, shown_to] = [from, to].map(|level| level.map_or(floor, |level| level.at_least(floor)));
        let rise = finite(shown_to - shown_from);
        let (moved, law) = if rise > 0.0 {
            let law = own_law(Some(shown_from), Some(shown_to), jumps, offset);
            (law.arrival().unwrap_or(0.0), law)
        } else {
            (-rise, own_law(from, to, jumps, offset))
        };
        let waited = if settings.waits {
            wait(index == 0, finite(self.path + rise.abs()))
        } else {
            0.0
        };
        self.origin = shown_from;
        let end = matches!(self.stage, Stage::Segment(_)).then(|| moved.at_least(waited - self.counted));
        self.anchored = at;
        self.piece = Piece {
            start: at,
            base: 0.0,
            low: 0.0,
            step: finite(rho / settings.sample_rate),
            key,
            law,
            end,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{Envelope, Parameters, Settings};
    use crate::eg::{RateLaw, rate, speed};
    use crate::time::Instant;

    /// A stretch of time along a moving key adds its progress to what the envelope had made by
    /// its start, whenever its piece of law began, and leaves it on its way at the speed of the key
    /// at the stretch's end.
    #[test]
    fn an_envelope_goes_on_from_what_a_moving_key_made() {
        let settings = Settings {
            sample_rate: 48_000.0,
            clock_hz: 49_096.0,
            rate_law: RateLaw::Dx7,
            attack_jump: true,
            waits: true,
        };
        let parameters = Parameters {
            rates: [40.0; 4],
            levels: [99.0, 80.0, 60.0, 0.0],
            rate_scaling: 3.0,
        };
        let [struck, from, to, later] = [10, 200, 201, 209].map(Instant::at);
        let mut envelope = Envelope::new(&parameters, 0.0, Instant::at(0));
        envelope.key_on(struck, &parameters, &settings, 60.0, 0.0);
        let made = envelope.progress(from);
        assert!(made > 0.0);
        envelope.carry((from, to), 0.75, 80.0, (&parameters, &settings));
        // The speed at the key that it is left at, and not at the one before.
        let step = speed(rate(40.0, 3.0, 80.0), 49_096.0, RateLaw::Dx7) / 48_000.0;
        assert!((envelope.step() - step).abs() <= 2.0 * f64::EPSILON * step);
        assert!(step > speed(rate(40.0, 3.0, 60.0), 49_096.0, RateLaw::Dx7) / 48_000.0);
        // Each sum of three numbers rounds at most thrice.
        for (at, more) in [(to, 0.75), (later, 8.0f64.mul_add(step, 0.75))] {
            let progress = envelope.progress(at);
            assert!(
                (progress - (made + more)).abs() <= 2.0 * f64::EPSILON * progress,
                "{progress} against {made} + {more}"
            );
        }
        assert!(envelope.runs_at(80.0) && !envelope.runs_at(60.0));
    }
}

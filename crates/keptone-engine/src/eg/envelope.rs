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
//! moves within a sample, [`Envelope::run`] drives it over that sample: each
//! piece of the key adds the progress that it makes to a base from which the
//! piece of law counts, and a segment ends at the instant within the sample
//! at which its progress reaches its end.
//!
//! Its time is the engine's, in instants (§0.1). At each instant, the segments
//! that end at or before it end first ([`Envelope::end`], [`Envelope::next`]),
//! as a sample at or after a segment's end takes the next segment; then the
//! events there act; and then the level is read (MATH §0.3).
//!
//! Its level's corners, where its value, slope or curvature jumps, which a
//! voice's output takes as discontinuities (MATH §10.10), are found by its run
//! over a sample on the way ([`Envelope::run_with_corners`], `corners`).

mod corners;

use keptone_math::MinMax;
use keptone_math::eft::two_sum;
use keptone_math::quadrature::Rule;

use crate::binary64::{count_f64, finite, floor_count, same};
use crate::jet::Jet;
use crate::level::{envelope as envelope_level, total};
use crate::pieces::{Budget, Keys};
use crate::pitch::phase::gauss_instants;
use crate::time::Instant;

use super::progress::{Rates, Reach, advance, advance_by};
use super::{
    FLOOR, JUMP, KNEE, RateLaw, attack_progress, attack_progress_over, attack_slopes_below, climb, rate, speed, wait,
};

pub use corners::{CORNERS, Corner, Cut, OffsetRamp};
use corners::{Course, Finder, Reached};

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

/// The side of a progress on which a law's slope and curvature are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// Just before it.
    Before,
    /// Just after it.
    After,
}

/// A segment's end within a sample that an envelope ran over (MATH §4.5,
/// §10.9): its instant, and T just before and just after it at the offset
/// there, none where it is silent. After segment 0 or 1 the next segment
/// starts there, a rise jumping as §4.3 says, so that the two differ where it
/// does; after segment 2 and 3 the level goes on by the segment's law into
/// the hold or the rest, or holds its target once it has reached it, and they
/// are the same but for the law's rounding there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct End {
    /// Its instant.
    pub at: Instant,
    /// T just before it.
    pub before: Option<f64>,
    /// T just after it.
    pub after: Option<f64>,
}

/// The instant τ samples after the start of a sample, exactly for τ from 0 to 1.
fn instant_after(from: Instant, samples: f64) -> Instant {
    from.after(samples).unwrap_or(from)
}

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

    /// The progress at which an attack passes its knee before it reaches its
    /// target (MATH §4.3), as [`attack_progress`] gives it, the progress at
    /// which [`climb`] takes its law from the knee on; none for a fall, a still
    /// level, or an attack from the knee or above, or that reaches its target
    /// no later.
    fn knee(self) -> Option<f64> {
        match self {
            Self::Rise { from, to, offset } if from + offset < KNEE && KNEE < to + offset => {
                let knee = attack_progress(finite(from + offset), KNEE);
                self.arrival().is_some_and(|arrival| knee < arrival).then_some(knee)
            }
            Self::Still(_) | Self::Fall { .. } | Self::Rise { .. } => None,
        }
    }

    /// The level after a progress of 0 or more, as [`Law::level`] gives it,
    /// with its slope and curvature in the progress on a side of it (MATH
    /// §10.10): a fall's −1 and 0 before its arrival and 0 and 0 from there on;
    /// an attack's before its arrival by its law below its knee
    /// ([`attack_slopes_below`]) up to it and 1 and 0 from there on, and 0 and
    /// 0 from its arrival on; a still level's 0 and 0. The arrival and the knee
    /// are decided by the progress against the law's own ([`Law::arrival`],
    /// [`Law::knee`]): just before one, the law that leads to it, and just
    /// after, the one that follows it.
    fn jet(self, progress: f64, side: Side) -> Option<(f64, f64, f64)> {
        let level = self.level(progress)?;
        let reached = |corner: f64| match side {
            Side::Before => progress > corner,
            Side::After => progress >= corner,
        };
        if self.arrival().is_some_and(reached) {
            return Some((level, 0.0, 0.0));
        }
        Some(match self {
            Self::Still(_) => (level, 0.0, 0.0),
            Self::Fall { .. } => (level, -1.0, 0.0),
            Self::Rise { from, offset, .. } => {
                let start = finite(from + offset);
                if start < KNEE && !reached(attack_progress(start, KNEE)) {
                    let (slope, curvature) = attack_slopes_below(finite(level + offset));
                    (level, slope, curvature)
                } else {
                    (level, 1.0, 0.0)
                }
            }
        })
    }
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
fn target(level: f64) -> Option<f64> {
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
/// progress that the samples driven since the law's start made, 0 where none
/// was: each piece of the key's within the bound that
/// `super::progress::advance` gives, or past the budget the rule's on the
/// sample's equal parts, summed by two-sums, whose total rounds within u|Φ|.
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
/// scenarios that tests/envelope.rs runs, and `scripts/drive_references.py`
/// through the driven samples of those that tests/drive.rs runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Envelope {
    /// Where it is.
    stage: Stage,
    /// Its piece of law.
    piece: Piece,
    /// The instant at which its piece of law began: its segment, its hold or
    /// its rest, or a change that re-anchored it; the piece's own start moves on
    /// with the samples that a moving rates' key drives.
    anchored: Instant,
    /// The offset O at its segment's start (MATH §4.7).
    offset: f64,
    /// The progress that its segment made before its piece started, which its
    /// wait counts (MATH §4.7).
    counted: f64,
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
    /// where it is silent, at −∞ (MATH §4.6). An operator whose T lies below
    /// [`super::end_level`]'s level has gain 0 besides.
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

    /// Whether its level holds still from an instant on until its segment ends:
    /// its law still, or at its target since a sample before.
    pub(crate) fn holds_still(&self, at: Instant) -> bool {
        let before = self.progress(at) - self.piece.step;
        matches!(self.piece.law, Law::Still(_)) || self.piece.law.arrival().is_some_and(|arrival| arrival < before)
    }

    /// Its progress a sample, which holds still while the rates' key does.
    pub(crate) const fn step(&self) -> f64 {
        self.piece.step
    }

    /// Its level after a progress of its piece of law, at an offset O, none where it is
    /// silent.
    pub(crate) fn level_after(&self, progress: f64, offset: f64) -> Option<f64> {
        self.value(progress, offset)
    }

    /// It at an instant after a way from another along which the rates' key moved and
    /// neither a corner of its speed nor one of its own lies: its progress over the way,
    /// and the key at the way's end with the progress a sample there.
    pub(crate) fn after(mut self, (from, to): (Instant, Instant), progress: f64, (key, step): (f64, f64)) -> Self {
        self.freeze(from);
        self.add(progress);
        (self.piece.start, self.piece.key, self.piece.step) = (to, key, step);
        self
    }

    /// The last engine sample after an instant's up to which no segment of it ends
    /// and its level meets no corner, neither its target, its knee nor the end
    /// level, given with the offset O, both holding still, where the operator is
    /// not silent, its progress a sample a step at the most: a sample early, and the
    /// instant's own where a corner lies within a sample before it or two after it, so
    /// that no rounding of the progress or of the instant decides.
    pub(crate) fn even_until(&self, at: Instant, step: f64, cut: Option<(f64, f64)>) -> u64 {
        if step <= 0.0 {
            return u64::MAX;
        }
        let now = self.progress(at);
        let crossing = cut.and_then(|(offset, end)| {
            let end = finite(end - offset);
            match self.piece.law {
                Law::Fall { from, to } if from >= end && to.is_none_or(|to| to <= end) => Some(finite(from - end)),
                Law::Rise { from, to, offset } if from <= end && end <= to => {
                    let [start, level] = [from, end].map(|level| finite(level + offset));
                    Some(attack_progress_over(start, level, finite(end - from)))
                }
                Law::Still(_) | Law::Fall { .. } | Law::Rise { .. } => None,
            }
        });
        let law = self.piece.law;
        [self.piece.end, law.arrival(), law.knee(), crossing]
            .into_iter()
            .flatten()
            .filter(|&corner| corner >= now - step)
            .map(|corner| floor_count((corner - now) / step - 1.0))
            .min()
            .map_or(u64::MAX, |samples| at.sample().saturating_add(samples))
    }

    /// T at an instant at or after its piece's start, at the offset O there, as
    /// [`Envelope::level`] gives it, with its slope and curvature in time on
    /// the side after the instant (MATH §10.10): its law's in the progress
    /// times its step and the step's square, the step holding still over its
    /// piece; none where it is silent.
    #[must_use]
    pub fn jet(&self, at: Instant, offset: f64) -> Option<Jet> {
        self.jet_by(self.progress(at), offset, Side::After, (self.piece.step, 0.0))
    }

    /// T at an instant at or after its piece's start, at the offset O there, as
    /// [`Envelope::level`] gives it, with its slope and curvature in time on
    /// the side after the instant, or where `before` is set on the side before
    /// it, at the speed of the rates' key there on that side, the key and its
    /// slope in keys a sample given (MATH §4.7, §10.10): its law's slope and
    /// curvature in the progress, as [`Envelope::jet`] takes them on either
    /// side, times the progress a sample at the key and its square, and the
    /// law's slope times that progress's own slope in time beside the curvature
    /// ([`Rates::step_jet`]), its stage's rates and the settings given; none
    /// where it is silent. A corner of its law at the instant itself, which
    /// [`Envelope::run_with_corners`] finds, is taken on the side after it on
    /// both.
    #[must_use]
    pub fn jet_moving(
        &self,
        (at, offset): (Instant, f64),
        parameters: &Parameters,
        settings: &Settings,
        (key, slope, before): (f64, f64, bool),
    ) -> Option<Jet> {
        let speed = self.rates(parameters, settings).step_jet(key, slope, before);
        self.jet_by(self.progress(at), offset, Side::After, speed)
    }

    /// T at a progress of its piece of law, at an offset O; none where it is
    /// silent.
    fn value(&self, progress: f64, offset: f64) -> Option<f64> {
        let level = self.piece.law.level(progress)?;
        Some(finite(level + offset))
    }

    /// T's jet at a progress of its piece of law on a side of it, at the offset
    /// O there, at a speed, its progress a sample, and that speed's slope in
    /// time (MATH §10.10): its law's slope in the progress on that side times
    /// the speed, and the law's curvature times the speed's square beside its
    /// slope times the speed's ([`Law::jet`]); none where it is silent.
    fn jet_by(&self, progress: f64, offset: f64, side: Side, (speed, quickening): (f64, f64)) -> Option<Jet> {
        let (level, rising, bending) = self.piece.law.jet(progress, side)?;
        Some(Jet {
            value: finite(level + offset),
            slope: finite(rising * speed),
            curvature: finite(finite(bending * finite(speed * speed)) + finite(rising * quickening)),
        })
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
    /// reached it. Nothing where it holds; else the end, T on either side of it.
    pub fn next(&mut self, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) -> Option<End> {
        let at = self.end()?;
        self.finish(at, parameters, settings, key, offset)
    }

    /// Its closed form over a sample from an instant to another, at a key that
    /// holds still there at the key of its speed, as [`Envelope::run`] takes it:
    /// each segment that ends by then ends, [`ENDS`] at most, `ends` taking each
    /// end in their order; and where `finder` is given, it finds the corners of
    /// the level on the way ([`Finder::pass`], [`Finder::end`]).
    fn closed(
        &mut self,
        (from, to): (Instant, Instant),
        key: f64,
        (parameters, settings): (&Parameters, &Settings),
        offset: &impl Fn(Instant) -> Option<f64>,
        ends: &mut impl FnMut(End),
        mut finder: Option<&mut Finder<'_>>,
    ) {
        let reached = |envelope: &Self, at| Reached {
            at,
            progress: envelope.progress(at),
        };
        let mut left = reached(self, from);
        for _ in 0..ENDS {
            let Some(at) = self.end().filter(|end| *end <= to) else {
                break;
            };
            let Some(finder) = finder.as_deref_mut() else {
                if let Some(end) = self.next(parameters, settings, key, offset(at).unwrap_or(SILENT)) {
                    ends(end);
                }
                continue;
            };
            let progress = self.piece.end.unwrap_or(left.progress);
            finder.pass(self, &Course::Even, (left, Reached { at, progress }), offset);
            let speed = (self.piece.step, 0.0);
            let after = |envelope: &Self| (envelope.piece.step, 0.0);
            if let Some((end, made)) = finder.end(self, at, (parameters, settings, key), (speed, after), offset) {
                left = Reached { at, progress: made };
                ends(end);
            }
        }
        if let Some(finder) = finder {
            finder.pass(self, &Course::Even, (left, reached(self, to)), offset);
        }
    }

    /// Ends its segment at an instant at which its progress reaches the
    /// segment's end, and starts what follows there, as [`Envelope::next`]
    /// does at [`Envelope::end`]: the end, T on either side of it, none where
    /// it holds.
    fn finish(
        &mut self,
        at: Instant,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        offset: f64,
    ) -> Option<End> {
        let progress = self.piece.end?;
        let level = self.value(progress, offset);
        let after = match self.stage {
            Stage::Segment(segment @ 0..=1) => {
                self.begin(segment + 1, at, progress, parameters, settings, key, offset);
                self.level(at, offset)
            }
            Stage::Segment(segment) => {
                self.stage = if segment == 2 { Stage::Held } else { Stage::Resting };
                self.piece.law = self.piece.law.onward(progress);
                self.piece.end = None;
                self.anchored = at;
                self.value(progress, offset)
            }
            Stage::Held | Stage::Resting => return None,
        };
        Some(End {
            at,
            before: level,
            after,
        })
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
            self.counted = finite(self.counted + progress);
        }
        self.anchor(at, level, parameters, settings, key);
    }

    /// The rates of its stage (MATH §4.1): the rate R of its segment, R3 while
    /// it holds and R4 while it rests, and the operator's rate scaling, with
    /// the settings.
    pub(crate) fn rates(&self, parameters: &Parameters, settings: &Settings) -> Rates {
        let index = match self.stage {
            Stage::Segment(segment) => usize::from(segment),
            Stage::Held => 2,
            Stage::Resting => 3,
        };
        Rates {
            rate: parameters.rates[index],
            sensitivity: parameters.rate_scaling,
            clock_hz: settings.clock_hz,
            law: settings.rate_law,
            sample_rate: settings.sample_rate,
        }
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
        let rates = self.rates(parameters, settings);
        self.piece.start = at;
        self.piece.key = key;
        self.piece.step = rates.step(key);
    }

    /// The progress left in its segment from its base, none where it holds.
    fn remaining(&self) -> Option<f64> {
        self.piece.end.map(|end| finite(end - self.made()).at_least(0.0))
    }

    /// Runs it over the sample that runs one engine sample from an instant
    /// (MATH §4.7), at the rates' key over that sample, `keys`, and the offset
    /// O that a segment starting at an instant within it takes, calling `ends`
    /// with the instant of each segment that ends within the sample, in their
    /// order, once the sample is done, with T on either side of it ([`End`]).
    /// Over keys walked for a span of a sample, shorter than 1
    /// ([`Keys::span`]), it runs over that span alone, as the relaxation takes
    /// g within a sample (MATH §9.6).
    ///
    /// Where the key holds still over the sample at the key that its piece's
    /// speed was taken at, its closed form goes on, each segment ending at
    /// [`Envelope::end`]. Elsewhere each piece of the key gives its progress
    /// (`super::progress::advance`), which a two-sum adds to the piece's base,
    /// and a segment whose progress reaches its end within a piece ends at
    /// that instant, where the next starts and the piece goes on at its
    /// rates; at the sample's end the closed form takes over from there at the
    /// key's speed there. A sample past the budget of `osc.max_pieces` takes
    /// instead the 3-point rule on that many equal parts of the sample, ρ at its
    /// instants, a segment that ends within a part ending where its progress,
    /// taken as even across the part, reaches its end.
    pub fn run(
        &mut self,
        from: Instant,
        keys: &Keys,
        parameters: &Parameters,
        settings: &Settings,
        offset: impl Fn(Instant) -> f64,
        mut ends: impl FnMut(End),
    ) {
        let offset = |at| Some(offset(at));
        self.over((from, keys), (parameters, settings), &offset, &mut ends, None);
    }

    /// Runs it over a sample as [`Envelope::run`] says, and where `finder` is
    /// given, finds the corners of its level on the way
    /// ([`Envelope::run_with_corners`]), which leaves what it runs as it is, bit
    /// for bit. Whether it has gone over all of the sample so: false where it
    /// takes the fallback, which finds none.
    fn over(
        &mut self,
        (from, keys): (Instant, &Keys),
        (parameters, settings): (&Parameters, &Settings),
        offset: &impl Fn(Instant) -> Option<f64>,
        ends: &mut impl FnMut(End),
        finder: Option<&mut Finder<'_>>,
    ) -> bool {
        let to = instant_after(from, keys.length());
        if let Some(key) = keys.still()
            && finite(key - self.piece.key) == 0.0
        {
            self.closed((from, to), key, (parameters, settings), offset, ends, finder);
            return true;
        }
        let saved = *self;
        let mut found = [None; ENDS];
        let driven = self.drive(from, keys, (parameters, settings), offset, &mut found, finder);
        if !driven {
            *self = saved;
            found = [None; ENDS];
            self.fallback(from, keys, parameters, settings, offset, &mut found);
        }
        for end in found.into_iter().flatten() {
            ends(end);
        }
        driven
    }

    /// The driven walk over a sample's pieces of the key, within the budget;
    /// false where the key's own walk ran out of it or this one does. Where
    /// `finder` is given, it finds the corners of the level on the way, on each
    /// stretch that the walk takes ([`Finder::stretch`]), the last of a piece or
    /// of a segment once its progress is in the base, whose sum there is the
    /// one that the next piece or the next sample starts from, and at each end
    /// ([`Finder::end`]).
    fn drive(
        &mut self,
        from: Instant,
        keys: &Keys,
        (parameters, settings): (&Parameters, &Settings),
        offset: &impl Fn(Instant) -> Option<f64>,
        found: &mut [Option<End>; ENDS],
        mut finder: Option<&mut Finder<'_>>,
    ) -> bool {
        let Some(pieces) = keys.pieces() else {
            return false;
        };
        self.freeze(from);
        let mut budget = Budget::of(keys.limit());
        let mut count = 0;
        let mut last = self.piece.key;
        for (index, piece) in pieces.iter().enumerate() {
            let (mut key, mut start, mut length) = (piece.key, piece.start, piece.length);
            loop {
                let rates = self.rates(parameters, settings);
                let (left, made) = (self.remaining(), self.made());
                let mut held = None;
                let reach = match finder.as_deref_mut() {
                    None => advance(&rates, &key, length, left, &mut budget),
                    Some(finder) => {
                        let envelope = &*self;
                        advance_by(&rates, &key, length, left, &mut budget, &mut |stretch| {
                            if let Some(before) = held.replace(*stretch) {
                                finder.stretch(envelope, (from, start, made), &before, None, offset);
                            }
                        })
                    }
                };
                match reach {
                    None => return false,
                    Some(Reach::Beyond(progress)) => {
                        self.add(progress);
                        if let (Some(finder), Some(stretch)) = (finder.as_deref_mut(), held) {
                            let end = pieces.get(index + 1).map_or(keys.length(), |next| next.start);
                            let to = Reached {
                                at: instant_after(from, end),
                                progress: self.made(),
                            };
                            finder.stretch(self, (from, start, made), &stretch, Some(to), offset);
                        }
                        last = key.at(length);
                        break;
                    }
                    Some(Reach::Within(samples)) => {
                        if count >= ENDS {
                            return false;
                        }
                        let at = instant_after(from, start + samples);
                        let reached = key.at(samples);
                        // The progress to the end, which a hold or the rest
                        // after it goes on from by the same law.
                        self.add(left.unwrap_or(0.0));
                        found[count] = if let (Some(finder), Some(stretch)) = (finder.as_deref_mut(), held) {
                            let progress = self.piece.end.unwrap_or(made);
                            let to = Reached { at, progress };
                            finder.stretch(self, (from, start, made), &stretch, Some(to), offset);
                            let (speed, (_, slope)) = (stretch.step(samples), stretch.key_at(samples));
                            let after = |envelope: &Self| {
                                let rates = envelope.rates(parameters, settings);
                                rates.step_jet(reached, slope, false)
                            };
                            finder
                                .end(self, at, (parameters, settings, reached), (speed, after), offset)
                                .map(|(end, _)| end)
                        } else {
                            self.finish(at, parameters, settings, reached, offset(at).unwrap_or(SILENT))
                        };
                        self.freeze(at);
                        count += 1;
                        key = key.later(samples);
                        start += samples;
                        length -= samples;
                    }
                }
            }
        }
        self.settle(instant_after(from, keys.length()), last, parameters, settings);
        true
    }

    /// The fallback past the budget: the 3-point rule on `osc.max_pieces` equal parts
    /// of the sample, the rates' key at its instants from the sample's pieces
    /// or, past their budget, as the key's own fallback took it.
    fn fallback(
        &mut self,
        from: Instant,
        keys: &Keys,
        parameters: &Parameters,
        settings: &Settings,
        offset: &impl Fn(Instant) -> Option<f64>,
        found: &mut [Option<End>; ENDS],
    ) {
        self.freeze(from);
        let (count, span) = (keys.limit(), keys.length());
        let boundary = |index: u64| {
            if index >= count {
                span
            } else {
                span * count_f64(index) / count_f64(count)
            }
        };
        let held = self.piece.key;
        let key_at = |index: u64, node: usize, samples: f64| match keys.pieces() {
            Some(pieces) => pieces
                .iter()
                .find(|piece| samples < piece.start + piece.length)
                .or(pieces.last())
                .map_or(held, |piece| piece.key.at(samples - piece.start)),
            None => keys
                .nodes()
                .get(usize::try_from(index).unwrap_or(usize::MAX))
                .map_or(held, |nodes| nodes[node]),
        };
        let mut ended = 0;
        let mut last = held;
        for index in 0..count {
            let start = boundary(index);
            let length = boundary(index + 1) - start;
            let instants = gauss_instants(Rule::THREE, length);
            let at_nodes = [0, 1, 2].map(|node| key_at(index, node, start + instants[node]));
            let mut taken = 0.0;
            loop {
                let rates = self.rates(parameters, settings);
                let [first, middle, end] = at_nodes.map(|key| rates.step(key));
                let whole = finite(length * Rule::THREE.sum(&[first, middle, end]));
                let rest = finite(whole * (1.0 - taken));
                match self.remaining() {
                    Some(left) if left <= rest && whole > 0.0 && ended < ENDS => {
                        taken = (taken + left / whole).at_most(1.0);
                        let at = instant_after(from, start + taken * length);
                        self.add(left);
                        let offset = offset(at).unwrap_or(SILENT);
                        found[ended] = self.finish(at, parameters, settings, at_nodes[1], offset);
                        self.freeze(at);
                        ended += 1;
                    }
                    _ => {
                        self.add(rest);
                        break;
                    }
                }
            }
            last = at_nodes[2];
        }
        self.settle(instant_after(from, span), last, parameters, settings);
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
        self.counted = 0.0;
        self.anchor(at, from, parameters, settings, key);
    }

    /// Anchors its law at an instant, from a level there toward its target at
    /// its speed, and its end where the DX7's segment ends (MATH §4.3–§4.6):
    /// where the DX7 sees it rise, an attack from max(T, 16), jumping, and
    /// elsewhere its own level's law, the DX7 falling or holding still; its wait
    /// counting what it has counted before.
    fn anchor(&mut self, at: Instant, from: Option<f64>, parameters: &Parameters, settings: &Settings, key: f64) {
        let index = match self.stage {
            Stage::Segment(segment) => usize::from(segment),
            Stage::Held => 2,
            Stage::Resting => 3,
        };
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
        let waited = if settings.waits { wait(index == 0, rise) } else { 0.0 };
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
    use crate::eg::RateLaw;
    use crate::time::Instant;

    /// A way along a moving key adds its progress to what the envelope had made by the
    /// way's start, whenever its piece of law began, and leaves it on its way at the key
    /// and the progress a sample of the way's end.
    #[test]
    fn a_way_goes_on_from_what_the_envelope_had_made() {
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
        let way = envelope.after((from, to), 0.75, (61.5, 0.25));
        // Each sum of three numbers rounds at most thrice.
        for (at, more) in [(to, 0.75), (later, 2.75)] {
            let progress = way.progress(at);
            assert!(
                (progress - (made + more)).abs() <= 2.0 * f64::EPSILON * progress,
                "{progress} against {made} + {more}"
            );
        }
        assert!(way.runs_at(61.5) && !way.runs_at(60.0));
        assert!((way.step() - 0.25).abs() <= 0.0);
    }
}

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
//! Its levels are total levels T at the offset O that its segment started
//! with, which the laws that depend on T take (MATH §4.7); the level that it
//! gives at an instant adds the offset's change since, so that a change of O
//! moves T and every target and leaves the segments where they were. A piece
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
//! Its level's corners, where its value, slope or curvature jumps, are the
//! discontinuities that a voice's output takes from it (MATH §10.10): the end
//! of each segment, and within a piece of law where a fall or an attack
//! reaches its target and where an attack passes its knee. Each is decided by
//! the progress against the law's own, so that T just before it and just
//! after it are those of the two laws that meet there ([`Corner`],
//! [`Envelope::inside`], [`Envelope::next_corner`], [`Envelope::corners`]).
//! Where T crosses the end level of `eg.end_db`, below which the operator's
//! gain is 0 (MATH §4.6), its gain jumps besides ([`Cut`]): whether T lies at or
//! above that level is decided at the instants between which T is monotone, by
//! the arithmetic that gives the output its level at a sample's instant, and a
//! crossing found wherever two of them differ, so that each is found once
//! whatever the roundings.

use keptone_math::MinMax;
use keptone_math::eft::two_sum;
use keptone_math::quadrature::Rule;

use crate::binary64::{count_f64, finite};
use crate::jet::Jet;
use crate::level::{envelope as envelope_level, total};
use crate::pieces::{Budget, Keys};
use crate::pitch::phase::gauss_instants;
use crate::time::Instant;

use super::progress::{Rates, Reach, advance};
use super::{
    FLOOR, KNEE, RateLaw, attack, attack_level_of_slope, attack_progress, attack_slopes_below, jump, rate, speed, wait,
};

/// The most segments that end within one sample: segments 0, 1 and 2 to the
/// hold, or segment 3 to the rest, and one more for a key-on's.
pub const ENDS: usize = 4;

/// The most corners of an envelope's level within one sample (MATH §10.10):
/// the [`ENDS`] ends of its segments; in each of the pieces of law before,
/// between and after them the knee and the arrival, and a crossing of the end
/// level up to where T turns, to the knee, to the arrival and to the piece's
/// end; and one up to the end of a ramp of the offset, in one of them.
pub const CORNERS: usize = ENDS + 6 * (ENDS + 1) + 1;

/// The least distance in samples at which a crossing of the end level is taken
/// after the instant from which it is looked for, u: a sample's instant at which
/// the output still takes T on one side of the level lies before a crossing to
/// the other.
const LEAST: f64 = f64::EPSILON / 2.0;

/// A corner of an envelope's level inside a sample, which a voice's output
/// takes as a discontinuity (MATH §10.10): its instant, and T's jet on either
/// side of it at the offset there, its value with its slope and curvature in
/// time, none where it is silent. It is the end of a segment, where the next
/// starts, a rise jumping as §4.3 says, or where the level goes on by the
/// segment's law into the hold or the rest; where a fall or an attack reaches
/// its target within its piece of law, its slope and curvature falling to 0;
/// where an attack passes its knee, its curvature jumping; or where its level
/// crosses the end level of `eg.end_db` within its piece of law, T the same
/// on either side and the operator's gain 0 on the side below (MATH §4.6).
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
}

/// An instant, and the progress that a piece of law has made by it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reached {
    /// The instant.
    at: Instant,
    /// The progress.
    progress: f64,
}

/// Where a run takes the corners of a level: the end level, where it takes
/// the crossings of it besides, and what visits each corner.
type Taking<'a> = Option<(Option<Cut>, &'a mut dyn FnMut(Corner))>;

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
/// the hold or the rest, and they are the same.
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

/// The law of a piece: the level as a function of its progress.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    /// A level that holds still, or silence, none being −∞.
    Still(Option<f64>),
    /// A fall at the speed from a level to a target, or on toward −∞.
    Fall { from: f64, to: Option<f64> },
    /// An attack from a level to a target (§4.3).
    Rise { from: f64, to: f64 },
}

impl Law {
    /// The level after a progress of 0 or more: a fall's T₀ − Φ, and an attack,
    /// each stopping at its target.
    fn level(self, progress: f64) -> Option<f64> {
        match self {
            Self::Still(level) => level,
            Self::Fall { from, to } => {
                let fallen = finite(from - progress);
                Some(to.map_or(fallen, |to| fallen.at_least(to)))
            }
            Self::Rise { from, to } => Some(attack(from, progress).at_most(to)),
        }
    }

    /// The progress at which it reaches its target, A, none where it holds
    /// still or falls on toward −∞: a fall's T₀ − Tₜ within u of itself beside
    /// its levels' errors, and an attack's as [`attack_progress`] gives it, the
    /// progress at which its segment's own move ends (MATH §4.2, §4.3).
    fn arrival(self) -> Option<f64> {
        match self {
            Self::Still(_) | Self::Fall { to: None, .. } => None,
            Self::Fall { from, to: Some(to) } => Some(finite(from - to)),
            Self::Rise { from, to } => Some(attack_progress(from, to)),
        }
    }

    /// The progress at which an attack passes its knee before it reaches its
    /// target (MATH §4.3), as [`attack_progress`] gives it, the progress at
    /// which [`attack`] takes its law from the knee on; none for a fall, a still
    /// level, or an attack from the knee or above, or that reaches its target
    /// no later.
    fn knee(self) -> Option<f64> {
        match self {
            Self::Rise { from, to } if from < KNEE && KNEE < to => {
                let knee = attack_progress(from, KNEE);
                (knee < attack_progress(from, to)).then_some(knee)
            }
            Self::Still(_) | Self::Fall { .. } | Self::Rise { .. } => None,
        }
    }

    /// The progress at which T turns in an attack while its offset falls by
    /// `fall` steps, above 0, a step of its progress (MATH §4.3, §4.7): where
    /// its law below its knee rises as fast, T rising up to there and falling
    /// from there on; 0 where it rises more slowly from its start on. Past the
    /// knee or the arrival it means nothing, T turning at the arrival then; and
    /// none for a fall or a still level, which turn at their arrival or nowhere.
    fn turn(self, fall: f64) -> Option<f64> {
        match self {
            Self::Rise { from, .. } => Some(attack_progress(from, attack_level_of_slope(fall))),
            Self::Still(_) | Self::Fall { .. } => None,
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
            Self::Rise { from, .. } => {
                if from < KNEE && !reached(attack_progress(from, KNEE)) {
                    let (slope, curvature) = attack_slopes_below(level);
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

/// The level of a target L, at an offset: T(L) = E(L) + O − 4256, none for an
/// L at or below 0, whose target is −∞ (MATH §3.3, §4.6).
fn target(level: f64, offset: f64) -> Option<f64> {
    envelope_level(level).map(|envelope| total(envelope, offset))
}

/// A level as the DX7 takes it, no lower than its floor, −∞ at the floor.
fn shown(level: Option<f64>) -> f64 {
    level.map_or(FLOOR, |level| level.at_least(FLOOR))
}

/// The law of a segment that the DX7 does not see rise, its own level going
/// toward its own target as its own direction says (MATH §4.6): a fall, a rise
/// that jumps as at a segment's start, there being one below the floor, or a
/// level that holds. From −∞, a rise takes its target at once where it jumps
/// and never leaves −∞ where it does not.
fn own_law(from: Option<f64>, to: Option<f64>, jumps: bool) -> Law {
    match (from, to) {
        (None, Some(to)) if jumps => Law::Still(Some(to)),
        (None, _) => Law::Still(None),
        (Some(level), None) => Law::Fall { from: level, to: None },
        (Some(level), Some(to)) if to < level => Law::Fall {
            from: level,
            to: Some(to),
        },
        (Some(level), Some(to)) if to > level => Law::Rise {
            from: if jumps { jump(level, to) } else { level },
            to,
        },
        (Some(level), Some(_)) => Law::Still(Some(level)),
    }
}

/// The samples x, from 0 to `span`, at which an attack from `from` below its
/// knee meets a level while its offset moves (MATH §4.3, §4.7, §10.10): where
/// G(x) = A(Φ₀ + s·x) + d·x + r is 0, A the attack's level after a progress, Φ₀
/// its progress and s its step, `rest` r the offset's move at x = 0 less the
/// level and `slope` d the offset's; G monotone there, rising through 0 where
/// `rising` and falling through it elsewhere.
///
/// G is concave, so that Newton's iteration from the end at which it lies below
/// 0, 0 where it rises and `span` where it falls, moves toward the root at each
/// step and never passes it: the slope at each point is that of the tangent,
/// which lies above G. It converges quadratically where G's slope does not
/// vanish at the root and halves the distance at least where it does, and stops
/// at the first point at which G is not below 0 or the step moves it no
/// further, G's rounding, e, then hiding the root: within e/|G′| of it.
fn met((from, progress, step): (f64, f64, f64), (rest, slope): (f64, f64), span: f64, rising: bool) -> f64 {
    let mut samples = if rising { 0.0 } else { span };
    loop {
        let level = attack(from, finite(progress + finite(step * samples)));
        let gap = finite(level + finite(slope.mul_add(samples, rest)));
        if gap >= 0.0 {
            return samples;
        }
        let speed = finite(finite(step * attack_slopes_below(level).0) + slope);
        let next = (samples - gap / speed).at_least(0.0).at_most(span);
        let nearer = if rising { next > samples } else { next < samples };
        if !nearer {
            return samples;
        }
        samples = next;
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
/// from T₀, beside its own ([`attack`]); a piece starts from a target, which
/// carries the errors of E(L) and of the total level ([`envelope_level`],
/// [`total`]), or from where the piece before it was, whose error its law
/// passes on; and an end lies within its start's error, and its progress's and
/// the step's over the step, of the exact instant.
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
        let law = Law::Still(target(parameters.levels[3], offset));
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

    /// The progress of its piece at an instant: what it had made by its start
    /// and its step times the samples since, none before it.
    fn progress(&self, at: Instant) -> f64 {
        let moved = finite(self.piece.step * at.samples_since(self.piece.start).at_least(0.0));
        finite(self.piece.base + (self.piece.low + moved))
    }

    /// T at an instant at or after its piece's start, at the offset O there; none
    /// where it is silent, at −∞ (MATH §4.6). An operator whose T lies below
    /// [`super::end_level`]'s level has gain 0 besides.
    #[must_use]
    pub fn level(&self, at: Instant, offset: f64) -> Option<f64> {
        let level = self.piece.law.level(self.progress(at));
        level.map(|level| finite(level + (offset - self.offset)))
    }

    /// T at an instant at or after its piece's start, at the offset O there, as
    /// [`Envelope::level`] gives it, with its slope and curvature in time on
    /// the side after the instant (MATH §10.10): its law's in the progress
    /// times its step and the step's square, the step holding still over its
    /// piece; none where it is silent.
    #[must_use]
    pub fn jet(&self, at: Instant, offset: f64) -> Option<Jet> {
        self.jet_of(self.progress(at), offset, Side::After)
    }

    /// T at an instant at or after its piece's start, at the offset O there, as
    /// [`Envelope::level`] gives it, with its slope and curvature in time on
    /// the side after the instant where its rates' key moves there, the key
    /// and its slope in keys a sample given (MATH §4.7, §10.10): its law's
    /// slope and curvature in the progress, as [`Envelope::jet`] takes them,
    /// times the progress a sample at the key and its square, and the law's
    /// slope times that progress's own slope in time beside the curvature
    /// ([`Rates::step_jet`]), its stage's rates and the settings given; none
    /// where it is silent.
    #[must_use]
    pub fn jet_moving(
        &self,
        (at, offset): (Instant, f64),
        parameters: &Parameters,
        settings: &Settings,
        (key, slope): (f64, f64),
    ) -> Option<Jet> {
        let (level, rising, bending) = self.piece.law.jet(self.progress(at), Side::After)?;
        let (step, step_slope) = self.rates(parameters, settings).step_jet(key, slope);
        Some(Jet {
            value: finite(level + (offset - self.offset)),
            slope: finite(rising * step),
            curvature: finite(finite(bending * finite(step * step)) + finite(rising * step_slope)),
        })
    }

    /// T at a progress of its piece of law on a side of it, at the offset O
    /// there, as [`Envelope::jet`] gives it at an instant: its law's slope and
    /// curvature in the progress on that side ([`Law::jet`]) times its step and
    /// the step's square; none where it is silent.
    fn jet_of(&self, progress: f64, offset: f64, side: Side) -> Option<Jet> {
        let (level, slope, curvature) = self.piece.law.jet(progress, side)?;
        let step = self.piece.step;
        Some(Jet {
            value: finite(level + (offset - self.offset)),
            slope: finite(slope * step),
            curvature: finite(curvature * finite(step * step)),
        })
    }

    /// The corners of its piece of law at instants after one and up to
    /// another, in their order, calling `visit` with each, T on either side at
    /// the offset there (MATH §10.10): where an attack passes its knee before
    /// it reaches its target and where a fall or an attack reaches its target,
    /// at their progresses, a fall's T₀ − Tₜ and an attack's as
    /// [`attack_progress`] gives them, each only before its segment's
    /// end's progress, whose corner is the end's ([`Envelope::next_corner`]),
    /// and after the progress that its piece had made by its start, its
    /// instant found as [`Envelope::end`] finds its segment's end's: the
    /// progress left from its piece's start over its step; and where `cut` is
    /// given, where T crosses the end level, while a ramp moves the offset and
    /// while it holds still ([`Cut`]).
    ///
    /// T is linear in time within a piece of law but in an attack below its knee,
    /// where it is concave, and a ramp of the offset adds a line to it. So T turns
    /// once at most in a piece of law while a ramp moves the offset, where a fall
    /// or an attack reaches its target or where an attack's law below its knee
    /// rises as fast as the offset falls, and is monotone between any two that
    /// follow each other of these, the knee, the ramp's end and the two instants
    /// given. At each of them T is taken as [`Envelope::level`] gives it, and where
    /// the operator sounds at one and not at the next, T lying at or above the end
    /// level at one alone, the crossing between them is where the line through T at
    /// the two meets the level, or in an attack below its knee where Newton's
    /// iteration does: within e/|T′| samples and a few u, e the errors of T there
    /// and T′ its slope at the crossing. A crossing found so lies after the first
    /// of the two, by u at least, and at the second at the latest.
    pub fn inside(
        &self,
        after: Instant,
        until: Instant,
        offset: impl Fn(Instant) -> f64,
        cut: Option<&Cut>,
        mut visit: impl FnMut(Corner),
    ) {
        let from = self.reached(after);
        let mut sounds = self.sounds(from, offset(after), cut);
        self.pass((from, self.reached(until)), &offset, cut, &mut sounds, &mut visit);
    }

    /// An instant with the progress of its piece there.
    fn reached(&self, at: Instant) -> Reached {
        Reached {
            at,
            progress: self.progress(at),
        }
    }

    /// T at a progress of its piece of law, at an offset O; none where it is
    /// silent.
    fn value(&self, progress: f64, offset: f64) -> Option<f64> {
        let level = self.piece.law.level(progress)?;
        Some(finite(level + (offset - self.offset)))
    }

    /// Whether its operator sounds where its piece has made a progress, at an
    /// offset O: T at or above the end level, where that is given.
    fn sounds(&self, there: Reached, offset: f64, cut: Option<&Cut>) -> bool {
        cut.is_some_and(|cut| {
            self.value(there.progress, offset)
                .is_some_and(|level| level >= cut.level)
        })
    }

    /// Takes its piece of law from one instant to a later one, `sounds` with
    /// it, calling `visit` with its corners between them ([`Envelope::inside`]):
    /// up to the end of the ramp of its offset, where that lies between them,
    /// and from there on with the offset holding still or, where the operator
    /// falls silent, with no end level to cross.
    fn pass(
        &self,
        (from, to): (Reached, Reached),
        offset: &impl Fn(Instant) -> f64,
        cut: Option<&Cut>,
        sounds: &mut bool,
        visit: &mut dyn FnMut(Corner),
    ) {
        let ending = cut
            .and_then(|cut| cut.ramp)
            .and_then(|ramp| ramp.end)
            .filter(|&end| end > from.at && end < to.at);
        let (Some(cut), Some(ending)) = (cut, ending) else {
            self.stretch((from, to), offset, cut, sounds, visit);
            return;
        };
        let there = self.reached(ending);
        self.stretch((from, there), offset, Some(cut), sounds, visit);
        let still = cut.since(ending);
        *sounds = *sounds && still.is_some();
        self.stretch((there, to), offset, still.as_ref(), sounds, visit);
    }

    /// [`Envelope::pass`] over a stretch within which no ramp of its offset
    /// ends.
    fn stretch(
        &self,
        (from, to): (Reached, Reached),
        offset: &impl Fn(Instant) -> f64,
        cut: Option<&Cut>,
        sounds: &mut bool,
        visit: &mut dyn FnMut(Corner),
    ) {
        let law = self.piece.law;
        let made = finite(self.piece.base + self.piece.low);
        let reached = |progress: f64| {
            if progress <= made || self.piece.end.is_some_and(|end| progress >= end) {
                return None;
            }
            let at = self.piece.start.after(finite(progress - made) / self.piece.step)?;
            (at > from.at && at <= to.at).then_some(Reached { at, progress })
        };
        // O on either side of an instant, the two the same but at the ramp's
        // end, and whether an operator that sounds there goes on sounding.
        let sides = |at: Instant| {
            let there = offset(at);
            [cut.map_or(there, |cut| cut.before(at, there)), there]
        };
        let lasts = |at: Instant| cut.is_some_and(|cut| cut.since(at).is_some());
        let slope = cut.and_then(|cut| cut.ramp).map_or(0.0, |ramp| ramp.slope);
        let (knee, arrival) = (law.knee().and_then(reached), law.arrival().and_then(reached));
        let turn = (slope < 0.0)
            .then(|| law.turn(-slope / self.piece.step))
            .flatten()
            .and_then(reached)
            .filter(|turn| knee.or(arrival).is_none_or(|next| turn.at < next.at));
        let mut left = from;
        // In their order, the knee before the arrival.
        for (stop, corner) in [(turn, false), (knee, true), (arrival, true), (Some(to), false)] {
            let Some(stop) = stop else {
                continue;
            };
            let there = sides(stop.at);
            if let Some(cut) = cut {
                let sounding = self.sounds(stop, there[0], Some(cut));
                if sounding != *sounds {
                    let crossing = self.crossing((left, stop), [offset(left.at), there[0]], (cut.level, slope));
                    let after = sounding && lasts(crossing.at);
                    visit(self.corner(crossing, sides(crossing.at), Some([*sounds, after])));
                    *sounds = sounding;
                }
            }
            if corner {
                let after = *sounds && lasts(stop.at);
                visit(self.corner(stop, there, cut.map(|_| [*sounds, after])));
            }
            left = stop;
        }
    }

    /// Its corner where its piece of law has made a progress, T on either side
    /// at the offset O on that side, and whether the operator sounds on each.
    fn corner(&self, there: Reached, [before, after]: [f64; 2], sounds: Option<[bool; 2]>) -> Corner {
        Corner {
            at: there.at,
            before: self.jet_of(there.progress, before, Side::Before),
            after: self.jet_of(there.progress, after, Side::After),
            sounds,
        }
    }

    /// Where T crosses the end level between two instants of its piece of law
    /// between which it is monotone and at which it lies on either side of the
    /// level, the offset O at each and its slope between them given
    /// ([`Envelope::inside`]).
    fn crossing(
        &self,
        (left, right): (Reached, Reached),
        [first, last]: [f64; 2],
        (level, slope): (f64, f64),
    ) -> Reached {
        let span = right.at.samples_since(left.at);
        let at = |there: Reached, offset| self.value(there.progress, offset).unwrap_or(f64::MIN);
        let (low, high) = (at(left, first), at(right, last));
        let middle = left.progress + 0.5 * (right.progress - left.progress);
        let bends = self
            .piece
            .law
            .jet(middle, Side::After)
            .is_some_and(|(_, _, bending)| bending != 0.0);
        let samples = match self.piece.law {
            Law::Rise { from, .. } if bends => {
                let rest = finite(finite(first - self.offset) - level);
                met((from, left.progress, self.piece.step), (rest, slope), span, low < level)
            }
            _ => span * (finite(level - low) / finite(high - low)),
        };
        let samples = samples.at_least(LEAST).at_most(span);
        match left.at.after(samples) {
            Some(at) if at < right.at => Reached {
                at,
                progress: finite(self.piece.step.mul_add(samples, left.progress)).at_most(right.progress),
            },
            _ => right,
        }
    }

    /// Ends its segment at [`Envelope::end`] and starts what follows there, as
    /// [`Envelope::next`] does, at the offset O there (MATH §4.5), giving the
    /// corner there (MATH §10.10): T just before the end by its segment's law
    /// at the end's progress, and just after it by what starts there, the next
    /// segment's law at its start, or by the segment's own law going on at the
    /// end's progress into the hold or the rest. Nothing where it holds.
    pub fn next_corner(
        &mut self,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        offset: f64,
    ) -> Option<Corner> {
        self.ended(parameters, settings, key, [offset; 2])
            .map(|(_, corner, _)| corner)
    }

    /// Ends its segment as [`Envelope::next`] does, giving the end, its corner
    /// ([`Envelope::next_corner`]), T just before it at the offset O on that
    /// side, where a ramp of the offset ends there, and the progress that the
    /// piece of law going on from there has made: 0 where a segment starts.
    fn ended(
        &mut self,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        [before, offset]: [f64; 2],
    ) -> Option<(End, Corner, f64)> {
        let at = self.end()?;
        let progress = self.piece.end?;
        let before = self.jet_of(progress, before, Side::Before);
        let stage = self.stage;
        let end = self.finish(at, parameters, settings, key, offset)?;
        let made = match stage {
            Stage::Segment(0 | 1) => 0.0,
            Stage::Segment(_) | Stage::Held | Stage::Resting => progress,
        };
        let corner = Corner {
            at,
            before,
            after: self.jet_of(made, offset, Side::After),
            sounds: None,
        };
        Some((end, corner, made))
    }

    /// The instant at which its segment ends, where the DX7's level has reached
    /// its target and its wait is over (MATH §4): none while it holds, and none
    /// where its speed is 0 or the instant lies beyond the samples that an
    /// instant counts.
    #[must_use]
    pub fn end(&self) -> Option<Instant> {
        let left = finite(self.piece.end? - (self.piece.base + self.piece.low));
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
    /// the level goes on by the segment's law. Nothing where it holds; else the
    /// end, T on either side of it.
    pub fn next(&mut self, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) -> Option<End> {
        let at = self.end()?;
        self.finish(at, parameters, settings, key, offset)
    }

    /// Its closed form over a sample up to an instant, at a key that holds
    /// still there at the key of its speed, as [`Envelope::run`] takes it: each
    /// segment that ends by then ends, [`ENDS`] at most, `ends` taking each end
    /// in their order; and where `corners` is given, it takes the corners of
    /// the level on the way, in their order (MATH §10.10): those of each piece
    /// of law after `from` ([`Envelope::inside`]), its crossings of the end
    /// level among them where that is given, and each end's
    /// ([`Envelope::next_corner`]). Whether the operator sounds goes on from
    /// each corner to the next, T jumping across the end level at an end alone;
    /// it gives whether it sounds at `from`.
    #[expect(clippy::too_many_arguments, reason = "a sample's run takes all that it depends on")]
    fn closed(
        &mut self,
        from: Instant,
        to: Instant,
        key: f64,
        parameters: &Parameters,
        settings: &Settings,
        offset: &impl Fn(Instant) -> f64,
        ends: &mut impl FnMut(End),
        mut corners: Taking<'_>,
    ) -> bool {
        let mut left = Reached {
            at: from,
            progress: 0.0,
        };
        let (mut cut, mut start) = (None, false);
        if let Some((given, _)) = &corners {
            left = self.reached(from);
            cut = given.and_then(|cut| cut.since(from));
            start = self.sounds(left, offset(from), cut.as_ref());
        }
        let mut sounds = start;
        for _ in 0..ENDS {
            let Some(end) = self.end().filter(|end| *end <= to) else {
                break;
            };
            let there = offset(end);
            let Some((_, visit)) = corners.as_mut() else {
                if let Some(ended) = self.next(parameters, settings, key, there) {
                    ends(ended);
                }
                continue;
            };
            let progress = self.piece.end.unwrap_or(left.progress);
            let reached = Reached { at: end, progress };
            self.pass((left, reached), offset, cut.as_ref(), &mut sounds, &mut **visit);
            // O just before the end, and whether the operator sounds from there
            // on, which a ramp that ends there says.
            let (given, before) = (cut.is_some(), cut.map_or(there, |cut| cut.before(end, there)));
            cut = cut.and_then(|cut| cut.since(end));
            if let Some((ended, corner, made)) = self.ended(parameters, settings, key, [before, there]) {
                left = Reached {
                    at: end,
                    progress: made,
                };
                let after = self.sounds(left, there, cut.as_ref());
                visit(Corner {
                    sounds: given.then_some([sounds, after]),
                    ..corner
                });
                sounds = after;
                ends(ended);
            }
        }
        if let Some((_, visit)) = corners.as_mut() {
            self.pass(
                (left, self.reached(to)),
                offset,
                cut.as_ref(),
                &mut sounds,
                &mut **visit,
            );
        }
        start
    }

    /// The corners of its level inside the sample that runs from an instant at
    /// the rates' key over it, `keys`, in their order, as [`Envelope::run`]
    /// runs it by its closed form, calling `visit` with each, T on either side
    /// at the offset that a segment starting at an instant within it takes
    /// (MATH §10.10), and where the end level `cut` is given, its crossings of
    /// it ([`Envelope::inside`]) and whether the operator sounds on either side
    /// of each corner, each going on from the one before. It gives whether the
    /// operator sounds at the sample's start, from which the first goes on, T
    /// there at or above the end level: false where that is not given. None,
    /// and no corner, where the key does not hold still over the sample at the
    /// key at which its piece's speed was taken, where the run drives it or
    /// takes its fallback. It leaves itself as it is.
    pub fn corners(
        &self,
        from: Instant,
        keys: &Keys,
        parameters: &Parameters,
        settings: &Settings,
        (offset, cut): (impl Fn(Instant) -> f64, Option<Cut>),
        mut visit: impl FnMut(Corner),
    ) -> Option<bool> {
        let key = keys.still().filter(|&key| finite(key - self.piece.key) == 0.0)?;
        let to = instant_after(from, keys.length());
        let mut copy = *self;
        Some(copy.closed(
            from,
            to,
            key,
            parameters,
            settings,
            &offset,
            &mut |_| {},
            Some((cut, &mut visit)),
        ))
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
        let level = self
            .piece
            .law
            .level(progress)
            .map(|level| finite(level + (offset - self.offset)));
        let after = match self.stage {
            Stage::Segment(segment @ 0..=1) => {
                self.begin(segment + 1, at, level, parameters, settings, key, offset);
                self.level(at, offset)
            }
            Stage::Segment(2) => {
                self.stage = Stage::Held;
                self.piece.end = None;
                self.anchored = at;
                level
            }
            Stage::Segment(_) => {
                self.stage = Stage::Resting;
                self.piece.end = None;
                self.anchored = at;
                level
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
        let level = self.level(at, offset);
        self.begin(0, at, level, parameters, settings, key, offset);
    }

    /// A key-off at an instant, once neither the key nor the pedal holds the note
    /// (MATH §4.5): segment 3 from the level there, by the rise or the fall as
    /// its direction says, a wait ending with the segment it was in. Nothing
    /// where segment 3 or the rest after it has begun.
    pub fn key_off(&mut self, at: Instant, parameters: &Parameters, settings: &Settings, key: f64, offset: f64) {
        if matches!(self.stage, Stage::Segment(3) | Stage::Resting) {
            return;
        }
        let level = self.level(at, offset);
        self.begin(3, at, level, parameters, settings, key, offset);
    }

    /// A change at an instant to its rates or levels, its rate scaling or the key
    /// of the rates (MATH §4.7): its law re-anchored there, from its level there
    /// toward its new target at its new speed, a rise jumping as at a segment's
    /// start, at its segment's offset, and its wait keeping what it has counted.
    /// A change of the offset alone needs none: [`Envelope::level`] takes it.
    pub fn change(&mut self, at: Instant, parameters: &Parameters, settings: &Settings, key: f64) {
        let progress = self.progress(at);
        let level = self.piece.law.level(progress);
        if matches!(self.stage, Stage::Segment(_)) {
            self.counted = finite(self.counted + progress);
        }
        self.anchor(at, level, parameters, settings, key);
    }

    /// The rates of its stage (MATH §4.1): the rate R of its segment, R3 while
    /// it holds and R4 while it rests, and the operator's rate scaling, with
    /// the settings.
    fn rates(&self, parameters: &Parameters, settings: &Settings) -> Rates {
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
        let made = finite(self.piece.base + self.piece.low);
        self.piece.end.map(|end| finite(end - made).at_least(0.0))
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
        let to = instant_after(from, keys.length());
        if let Some(key) = keys.still()
            && finite(key - self.piece.key) == 0.0
        {
            self.closed(from, to, key, parameters, settings, &offset, &mut ends, None);
            return;
        }
        let saved = *self;
        let mut found = [None; ENDS];
        let walked = keys.pieces().is_some_and(|pieces| {
            self.drive(
                from,
                keys.length(),
                pieces,
                keys.limit(),
                parameters,
                settings,
                &offset,
                &mut found,
            )
        });
        if !walked {
            *self = saved;
            found = [None; ENDS];
            self.fallback(from, keys, parameters, settings, &offset, &mut found);
        }
        for end in found.into_iter().flatten() {
            ends(end);
        }
    }

    /// The driven walk over a sample's pieces of the key, within the budget;
    /// false where it runs out.
    #[expect(clippy::too_many_arguments, reason = "a sample's run takes all that it depends on")]
    fn drive(
        &mut self,
        from: Instant,
        span: f64,
        pieces: &[crate::pieces::KeyPiece],
        limit: u64,
        parameters: &Parameters,
        settings: &Settings,
        offset: &impl Fn(Instant) -> f64,
        found: &mut [Option<End>; ENDS],
    ) -> bool {
        self.freeze(from);
        let mut budget = Budget::of(limit);
        let mut count = 0;
        let mut last = self.piece.key;
        for piece in pieces {
            let (mut key, mut start, mut length) = (piece.key, piece.start, piece.length);
            loop {
                let rates = self.rates(parameters, settings);
                let left = self.remaining();
                match advance(&rates, &key, length, left, &mut budget) {
                    None => return false,
                    Some(Reach::Beyond(progress)) => {
                        self.add(progress);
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
                        found[count] = self.finish(at, parameters, settings, reached, offset(at));
                        self.freeze(at);
                        count += 1;
                        key = key.later(samples);
                        start += samples;
                        length -= samples;
                    }
                }
            }
        }
        self.settle(instant_after(from, span), last, parameters, settings);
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
        offset: &impl Fn(Instant) -> f64,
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
                        found[ended] = self.finish(at, parameters, settings, at_nodes[1], offset(at));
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

    /// Starts a segment at an instant from a level, at an offset.
    #[expect(
        clippy::too_many_arguments,
        reason = "a segment's start takes all that it depends on"
    )]
    fn begin(
        &mut self,
        segment: u8,
        at: Instant,
        from: Option<f64>,
        parameters: &Parameters,
        settings: &Settings,
        key: f64,
        offset: f64,
    ) {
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
        let to = target(parameters.levels[index], self.offset);
        let rho = speed(
            rate(parameters.rates[index], parameters.rate_scaling, key),
            settings.clock_hz,
            settings.rate_law,
        );
        let (shown_from, shown_to) = (shown(from), shown(to));
        let (moved, law) = if shown_to > shown_from {
            let start = if settings.attack_jump {
                jump(shown_from, shown_to)
            } else {
                shown_from
            };
            (
                attack_progress(start, shown_to),
                Law::Rise {
                    from: start,
                    to: shown_to,
                },
            )
        } else {
            (shown_from - shown_to, own_law(from, to, settings.attack_jump))
        };
        let waited = if settings.waits {
            wait(index == 0, shown_to - shown_from)
        } else {
            0.0
        };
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

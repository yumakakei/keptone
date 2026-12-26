// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An envelope that goes toward a level on its way to a new value (docs/MATH.md §0.8, §4.7, §5),
//! over a stretch of time ([`super::span`]).
//!
//! At each instant it goes toward the target that there is: down at its speed from above it, up by
//! the law of an attack from below it, a rise from below the jump's level jumping there, and with
//! it once it has met it, for as long as the target goes no faster than the envelope could. The
//! pitch envelope goes at its speed either way. Each of these is a form of its law, and a stretch
//! ends where one gives way to another, or where the segment is over.

use keptone_math::MinMax;
use keptone_math::series::Series;

use crate::binary64::finite;
use crate::eg::envelope::{Arrived, Whereabouts};
use crate::eg::{ASYMPTOTE, FLOOR, JUMP, KNEE, PER_HALVING};

use super::laws::Goal;
use super::span::{Shorter, Span};

/// How near a level lies to its target where it has met it, in steps of T: what the roundings of
/// both come to, 2⁻³⁷ steps, some 3·10⁻¹⁴ of the gain.
const MET: f64 = 1.0 / 137_438_953_472.0;

/// The same of a pitch, in octaves: 2⁻⁴⁸.
const MET_PITCH: f64 = 1.0 / 281_474_976_710_656.0;

/// 256/ln 2, the steps of T by which a gain moves for each of its size that it does.
const PER_GAIN: f64 = 256.0 * core::f64::consts::LOG2_E;

/// An envelope's own part of the level over a stretch, and what its gain is multiplied by beside,
/// where that is not 1; none where it is silent.
pub(super) type Level = Option<(Series, Option<Series>)>;

/// What an envelope does over a stretch as it goes toward a target on its way.
pub(super) struct Chased {
    /// Its level.
    pub level: Level,
    /// How it is at the stretch's end.
    pub end: Arrived,
}

/// Which way a level lies from its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Above,
    Below,
    On,
}

impl Side {
    /// That of a level that lies apart from its target.
    fn of(level: f64, target: f64) -> Self {
        if level > target { Self::Above } else { Self::Below }
    }
}

/// One stretch of an operator's envelope.
pub(super) struct Chase<'a> {
    pub span: &'a Span,
    /// Where it is at the stretch's start.
    pub from: Whereabouts,
    /// Its target.
    pub goal: Goal,
    /// Its progress from the stretch's start, and how fast that goes, in s.
    pub made: &'a Series,
    pub pace: &'a Series,
}

impl Chase<'_> {
    /// What it does over the stretch, or why the stretch is to be shorter.
    pub fn over(&self) -> Result<Chased, Shorter> {
        match &self.goal {
            Goal::Silence => self.toward_silence(),
            Goal::Level(goal) => self.toward(goal),
            Goal::Faint(one, share) => self.toward_faint(*one, share),
        }
    }

    /// The lowest level that the DX7 has, as its own part (MATH §4.6).
    fn floor(&self) -> f64 {
        FLOOR - self.from.offset
    }

    /// The level from which it sets out: its own, or the DX7's floor where that lies above it and the
    /// target does not lie below the floor, as the DX7 has a rise start from there (MATH §4.6).
    fn start(&self, low: bool) -> Option<f64> {
        let floor = self.floor();
        if low || self.from.level.is_some_and(|level| level >= floor) {
            self.from.level
        } else {
            Some(floor)
        }
    }

    /// Whether a series lies below a number, as [`Span::is_below`] tells it; for a brief stretch as
    /// a longer one from its start would, which may have been taken so short for that.
    fn is_below(&self, x: &Series, bound: f64) -> Result<bool, Shorter> {
        if self.span.is_brief() {
            Ok(self.span.soon(x) < bound)
        } else {
            self.span.is_below(x, bound)
        }
    }

    /// Whether the segment, whose level has met its target as the DX7 takes the two, is over at the
    /// stretch's end: once it has waited, by the steps that it had moved at the start and those that
    /// it moves on the way (MATH §4.4, §4.7). A stretch on which it comes to be over ends there.
    fn waits(&self, moved: f64, more: Option<&Series>) -> Result<bool, Shorter> {
        let Some(wait) = self.from.wait else {
            return Ok(false);
        };
        let counted = self.made.raised(self.from.counted);
        let left = match more {
            Some(more) => {
                let there = more.raised(moved);
                if self.is_below(&there, 1.0)? {
                    counted.plus(&there.raised(-1.0).scaled(wait))
                } else {
                    counted
                }
            }
            None => counted.raised(wait * (moved.at_most(1.0) - 1.0)),
        };
        if self.is_below(&left, 0.0)? {
            Ok(false)
        } else if self.span.is_brief() {
            Ok(true)
        } else {
            Err(Shorter::To(self.span.start))
        }
    }

    /// Down from a level at its speed, above a target or toward silence, whose own level as the DX7
    /// takes it is so much at the most.
    fn falls(&self, level: f64, most: f64) -> Result<(Series, f64, bool), Shorter> {
        let (falling, floor) = (self.made.scaled(-1.0).raised(level), self.floor());
        // Once it has come to the floor, where the stretch before ends, the DX7 has the two there.
        let low = level <= floor || (most <= floor && self.is_below(&falling, floor)?);
        let over = low && self.waits(self.from.moved, None)?;
        let gone = self.made.at(1.0).at_most((level - floor).at_least(0.0));
        Ok((falling, self.from.moved + gone, over))
    }

    /// Up from a level by the law of an attack (MATH §4.3).
    fn rises(&self, level: f64) -> Result<Series, Shorter> {
        let (top, knee) = (ASYMPTOTE - self.from.offset, KNEE - self.from.offset);
        if level >= knee {
            return Ok(self.made.raised(level));
        }
        let falling = self.made.scaled(-PER_HALVING).exp2();
        let climbing = falling.scaled(level - top).raised(top);
        // From the knee on it goes at the speed.
        if self.span.is_below(&climbing, knee)? {
            Ok(climbing)
        } else {
            Ok(self.made.raised(level))
        }
    }

    /// Toward silence.
    fn toward_silence(&self) -> Result<Chased, Shorter> {
        let Some(level) = self.from.level else {
            let over = self.waits(self.from.moved, None)?;
            return Ok(Chased::silent(self.from.moved, over));
        };
        let (falling, moved, over) = self.falls(level, f64::NEG_INFINITY)?;
        Ok(Chased::at(&falling, (moved, over), false))
    }

    /// Toward a target of a level of 1 or more.
    fn toward(&self, goal: &Series) -> Result<Chased, Shorter> {
        let (floor, there) = (self.floor(), goal.at(-1.0));
        // The floor is a corner of what the DX7 has of its target.
        let low = self.span.is_below(goal, floor)?;
        let mut moved = self.from.moved;
        let Some(level) = self.start(low) else {
            // Silence that nothing raises.
            let over = self.waits(moved, None)?;
            return Ok(Chased::silent(moved, over));
        };
        let steepness = goal.slope_at(self.span.chosen());
        let mut met = (level - there).abs() <= MET;
        let mut side = if met {
            self.beside(goal, steepness)?
        } else {
            Side::of(level, there)
        };
        while side != Side::On {
            let near = (MET, 1.0, low);
            if let Some(chased) = self.alone(level, side, (moved, near), |going| going.less(goal))? {
                return Ok(chased);
            }
            side = if met { Side::On } else { self.beside(goal, steepness)? };
            met = true;
        }
        let going = goal.since_start().scaled(if steepness < 0.0 { -1.0 } else { 1.0 });
        let over = self.waits(moved, (!low).then_some(&going))?;
        if !low {
            moved += going.at(1.0).at_least(0.0);
        }
        Ok(Chased::at(goal, (moved, over), true))
    }

    /// By its own law from a level above its target or below it, the segment having moved so many
    /// steps before. `beyond` says how far a level lies above the target, in a unit of so many
    /// steps; the target counts as met at so little from it, and lies at the DX7's floor or not.
    /// None where the two have met by where the stretch's form is chosen.
    fn alone(
        &self,
        level: f64,
        side: Side,
        (moved, (near, unit, low)): (f64, (f64, f64, bool)),
        beyond: impl Fn(&Series) -> Series,
    ) -> Result<Option<Chased>, Shorter> {
        let (going, moved, over, distance) = if side == Side::Above {
            let (falling, moved, over) = self.falls(level, if low { self.floor() } else { f64::INFINITY })?;
            (falling, moved, over, beyond(&falling))
        } else {
            let climbing = self.rises(level)?;
            let distance = beyond(&climbing).scaled(-1.0);
            if low {
                (climbing, moved, self.waits(moved, None)?, distance)
            } else {
                (climbing, moved + climbing.since_start().at(1.0), false, distance)
            }
        };
        if self.span.is_below(&distance.raised(near), 0.0)? {
            return Ok(None);
        }
        let left = distance.at(1.0);
        let met = left <= 2.0 * near;
        // One that has met its target has moved as far as that lies, and no further.
        let moved = if met && !low { unit.mul_add(left, moved) } else { moved };
        Ok(Some(Chased::at(&going, (moved, over), met)))
    }

    /// Whether it can go with a target that it has met from there on, which has a slope in s, or on
    /// which side of it it is left.
    fn beside(&self, goal: &Series, steepness: f64) -> Result<Side, Shorter> {
        if steepness <= 0.0 {
            // The target falls no faster than the envelope.
            let room = self.pace.raised(steepness);
            return Ok(if self.span.is_below(&room, 0.0)? {
                Side::Above
            } else {
                Side::On
            });
        }
        // A rise to below the jump's level is done at once.
        if self.from.jumps && self.span.is_below(goal, JUMP - self.from.offset)? {
            return Ok(Side::On);
        }
        // It rises no faster than an attack does from where it is.
        let knee = KNEE - self.from.offset;
        let climb = if self.span.is_below(goal, knee)? {
            let steps = goal.scaled(-1.0).raised(ASYMPTOTE - self.from.offset);
            self.pace.times(&steps.scaled(1.0 / 256.0))
        } else {
            *self.pace
        };
        Ok(if self.span.is_below(&climb.raised(-steepness), 0.0)? {
            Side::Below
        } else {
            Side::On
        })
    }

    /// Toward a target of a level between 0 and 1: `share` of the gain of one of 1, whose own part
    /// of the level is `one` (MATH §4.6).
    fn toward_faint(&self, one: f64, share: &Series) -> Result<Chased, Shorter> {
        let floor = self.floor();
        // Where the DX7 has the target at its floor.
        let least = keptone_math::exp2((floor - one) / 256.0);
        let low = self.span.is_below(share, least)?;
        let (chosen, there) = (self.span.chosen(), share.at(-1.0));
        let shown = |share: f64| {
            if share <= least {
                floor
            } else {
                256.0f64.mul_add(keptone_math::log2(share), one)
            }
        };
        let (level, mut moved) = (self.start(low), self.from.moved);
        // Its gain beside that of a level of 1.
        let gain = level.map_or(0.0, |level| keptone_math::exp2((level - one) / 256.0));
        let near = MET / PER_GAIN * there.abs().at_least(gain);
        let steepness = share.slope_at(chosen);
        // The jump's level lies far above such a target, so that a rise with the jump has met it.
        let mut on = (gain - there).abs() <= near || (self.from.jumps && gain < there);
        if level.is_none() && !self.from.jumps {
            // From silence a rise that does not jump never leaves it, not even with a target that
            // sets out from there.
            let over = self.waits(moved, None)?;
            return Ok(Chased::silent(moved, over));
        }
        let mut side = if on {
            self.beside_faint(share, steepness, one)?
        } else {
            Side::of(gain, there)
        };
        while side != Side::On {
            let Some(level) = level else {
                let over = self.waits(moved, None)?;
                return Ok(Chased::silent(moved, over));
            };
            // By their gains beside that of a level of 1.
            let beyond = |going: &Series| going.raised(-one).scaled(1.0 / 256.0).exp2().less(share);
            let near = (near, finite(PER_GAIN / share.at(1.0)), low);
            if let Some(chased) = self.alone(level, side, (moved, near), beyond)? {
                return Ok(chased);
            }
            side = if on {
                Side::On
            } else {
                self.beside_faint(share, steepness, one)?
            };
            on = true;
        }
        let going = if low || moved >= 1.0 {
            None
        } else {
            let octaves = share.log2().ok_or(Shorter::Half)?;
            let steps = octaves.raised(-keptone_math::log2(there)).scaled(256.0);
            Some(steps.scaled(if steepness < 0.0 { -1.0 } else { 1.0 }))
        };
        let over = self.waits(moved, going.as_ref())?;
        let end = share.at(1.0);
        moved += (shown(end) - shown(there)).abs();
        let level = (end > 0.0).then(|| 256.0f64.mul_add(keptone_math::log2(end), one));
        Ok(Chased {
            level: Some((Series::still(one), Some(*share))),
            end: Arrived {
                level,
                met: true,
                moved,
                over,
            },
        })
    }

    /// [`Chase::beside`] of such a target, by its share of the gain of a level of 1 and the slope
    /// of that in s.
    fn beside_faint(&self, share: &Series, steepness: f64, one: f64) -> Result<Side, Shorter> {
        if steepness < 0.0 {
            // The target falls no faster than the envelope.
            let room = self.pace.times(share).raised(steepness * PER_GAIN);
            return Ok(if self.span.is_below(&room, 0.0)? {
                Side::Above
            } else {
                Side::On
            });
        }
        // The jump's level lies far above.
        if self.from.jumps || steepness == 0.0 {
            return Ok(Side::On);
        }
        // It rises no faster than an attack does from where it is.
        let Some(octaves) = share.log2() else {
            return if self.span.is_least() {
                Ok(Side::On)
            } else {
                Err(Shorter::Half)
            };
        };
        let steps = octaves.scaled(-256.0).raised(ASYMPTOTE - self.from.offset - one);
        let climb = self.pace.times(share).times(&steps.scaled(1.0 / 256.0));
        Ok(if self.span.is_below(&climb.raised(-steepness * PER_GAIN), 0.0)? {
            Side::Below
        } else {
            Side::On
        })
    }
}

impl Chased {
    /// Silence, the steps moved by then, and whether the segment is over at its end.
    fn silent(moved: f64, over: bool) -> Self {
        Self {
            level: None,
            end: Arrived {
                level: None,
                met: false,
                moved,
                over,
            },
        }
    }

    /// A level that is one series over the stretch, the steps moved by its end, whether the segment
    /// is over there, and whether it has met its target.
    fn at(level: &Series, (moved, over): (f64, bool), met: bool) -> Self {
        Self {
            level: Some((*level, None)),
            end: Arrived {
                level: Some(level.at(1.0)),
                met,
                moved,
                over,
            },
        }
    }
}

/// The pitch envelope's level over a stretch, from one at its start toward a target on its way,
/// by its progress and the pace of that in s (MATH §5); and whether it has met the target at the
/// end.
pub(super) fn pitched(
    span: &Span,
    level: f64,
    goal: &Series,
    (made, pace): (&Series, &Series),
) -> Result<(Series, bool), Shorter> {
    let (there, steepness) = (goal.at(-1.0), goal.slope_at(span.chosen()));
    let mut met = (level - there).abs() <= MET_PITCH;
    loop {
        // It goes with a target that it has met where that is no faster.
        if met && !span.is_below(&pace.raised(-steepness.abs()), 0.0)? {
            return Ok((*goal, true));
        }
        let up = if met { steepness > 0.0 } else { level < there };
        let sign = if up { 1.0 } else { -1.0 };
        let going = made.scaled(sign).raised(level);
        let distance = goal.less(&going).scaled(sign);
        if !span.is_below(&distance.raised(MET_PITCH), 0.0)? || met {
            return Ok((going, distance.at(1.0) <= 2.0 * MET_PITCH));
        }
        // The two have met by where the stretch's form is chosen.
        met = true;
    }
}

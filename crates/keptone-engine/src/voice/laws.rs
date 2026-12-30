// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The laws of MATH §2 to §7 along a stretch of time (docs/MATH.md §11.3), each as its section
//! has it, of numbers that may move: the depths, the sensitivities and the bend of the
//! controllers and the LFO, the key after transposition and in its tuning, an operator's ratio, its
//! fixed pitch and its detune, the feedback's strength, the LFO's wave and fade, the envelopes'
//! speeds and an operator's offset. At an instant they are those of the modules that name them,
//! [`crate::control`], [`crate::pitch`], [`crate::tuning`], [`crate::feedback`], [`crate::lfo`],
//! [`crate::eg`] and [`crate::level`], whose laws at whole steps they take.

use core::f64::consts::LOG2_E;

use keptone_math::eft::two_product;
use keptone_math::series::Series;
use keptone_math::{MinMax, exp2};
use keptone_model::voice::{Curve, Wave};

use crate::binary64::same;
use crate::control::{self, Limited, SATURATION};
use crate::eg::{self, RateLaw, envelope};
use crate::feedback;
use crate::level::{self, HIGHEST_OFFSET};
use crate::lfo::{Lfo, Stage};
use crate::peg;
use crate::pitch::{self, FixedDetune, TransposeOctave};
use crate::positions::{Depths, Hands};
use crate::steps::scale_value;
use crate::tuning::Tuning;

use super::span::{Shorter, Span, Twice};

/// The scales of what goes from 0 to 99.
const SCALE: (f64, f64) = (0.0, 99.0);

/// An advance of the LFO a sample from which its phase stands still, 2⁵³ turns (MATH §6.1).
const STILL: f64 = 9_007_199_254_740_992.0;

/// 2⁶⁴.
const TWO_TO_64: f64 = 18_446_744_073_709_551_616.0;

/// The depth of a depth or of a range (MATH §7.1, [`control::depth`]).
pub(super) fn depth(span: &Span, value: &Series) -> Result<Twice, Shorter> {
    span.twice(value, SCALE, |value| {
        span.steps(value, |step| scale_value(step) / 256.0)
    })
}

/// A sum of depths within the instrument's limit (MATH §7.1).
pub(super) fn saturated(span: &Span, depth: &Twice) -> Result<Twice, Shorter> {
    span.at_most(depth, SATURATION)
}

/// A sensitivity by a table's steps from 0 on (MATH §2.4, §7.2), and beyond its scale along the
/// table's first step and its last ([`control::pitch_sensitivity`],
/// [`control::amplitude_sensitivity`]).
pub(super) fn sensitivity(
    span: &Span,
    value: &Series,
    (last, table): (f64, fn(f64) -> f64),
) -> Result<Series, Shorter> {
    if span.is_below(value, 0.0)? {
        Ok(value.scaled(table(1.0)))
    } else if span.is_below(value, last)? {
        span.steps(value, table)
    } else {
        Ok(value
            .raised(-last)
            .scaled(table(last + 1.0) - table(last))
            .raised(table(last)))
    }
}

/// The key of a note after its transposition and its part's note shift (MATH §2.1,
/// [`pitch::transposed_key`]).
pub(super) fn transposed(
    span: &Span,
    key: f64,
    shifts: [&Series; 2],
    (octave, period): (TransposeOctave, f64),
) -> Result<Series, Shorter> {
    let [transpose, shift] = shifts;
    let moved = |keys: &Series| match octave {
        TransposeOctave::Keys => Ok(*keys),
        TransposeOctave::Period => span.steps(keys, |keys| pitch::shift(keys, octave, period)),
    };
    Ok(moved(&transpose.raised(-24.0))?.plus(&moved(shift)?).raised(key))
}

/// An operator's frequency ratio (MATH §2.2, [`pitch::ratio`]).
pub(super) fn ratio(span: &Span, coarse: &Series, fine: &Series) -> Result<Series, Shorter> {
    let whole = if span.is_below(coarse, 1.0)? {
        coarse.raised(1.0).scaled(0.5)
    } else {
        *coarse
    };
    Ok(whole.times(&fine.raised(100.0).scaled(0.01)))
}

/// An operator's pitch in the fixed mode (MATH §2.3, [`pitch::fixed_pitch`]).
pub(super) fn fixed_pitch(
    span: &Span,
    [coarse, fine, detune]: [&Series; 3],
    law: FixedDetune,
) -> Result<Series, Shorter> {
    let decades = span
        .steps(coarse, |step| step.rem_euclid(4.0))?
        .plus(&fine.scaled(0.01));
    let bent = if detune.holds() {
        Series::still(pitch::fixed_detune(detune.middle(), law))
    } else {
        // A line on either side of 7, by its values a step from there.
        let side = if span.is_below(detune, 7.0)? { -1.0 } else { 1.0 };
        let step = side * pitch::fixed_detune(7.0 + side, law);
        detune.raised(-7.0).scaled(step)
    };
    Ok(decades.scaled(core::f64::consts::LOG2_10).plus(&bent))
}

/// The detune of an operator in the ratio mode at the pitch of its key (MATH §2.2,
/// [`pitch::detune`]).
pub(super) fn detune(steps: &Series, key: &Series) -> Series {
    let one = if key.holds() {
        Series::still(pitch::detune(8.0, key.middle()))
    } else {
        let falling = key.scaled(-pitch::DETUNE_SLOPE).exp2();
        key.scaled(pitch::DETUNE_SCALE).times(&falling)
    };
    steps.raised(-7.0).times(&one)
}

/// κ at a FB (MATH §9.1, [`feedback::kappa`]).
pub(super) fn kappa(span: &Span, feedback: &Series) -> Result<Series, Shorter> {
    if span.is_below(feedback, 0.0)? {
        Ok(feedback.scaled(feedback::kappa(1.0)))
    } else {
        span.steps(feedback, feedback::kappa)
    }
}

/// The keys of the bend (MATH §2.4, [`control::bend`]) at a position, a RANGE and a STEP.
pub(super) fn bend(span: &Span, position: &Series, range: &Series, step: &Series) -> Result<Series, Shorter> {
    if position.holds() && range.holds() && step.holds() {
        return Ok(Series::still(control::bend(
            position.middle(),
            range.middle(),
            step.middle(),
        )));
    }
    let at = |step: f64| {
        if step <= 0.0 {
            return Ok(position.times(range));
        }
        let most = (12.0 / step).floor();
        // ⌊|x|(N + ½)⌋ steps toward x's side: those of the cell's end that lies nearer to 0.
        let (whole, _) = span.cell(&position.scaled(most + 0.5))?;
        let steps = if whole < 0.0 {
            (whole + 1.0).at_least(-most)
        } else {
            whole.at_most(most)
        };
        Ok(Series::still(steps * step))
    };
    if span.is_below(step, 0.0)? {
        let still = at(0.0)?;
        return Ok(still.plus(&at(1.0)?.less(&still).times(step)));
    }
    span.between(step, at)
}

/// The pitch of a key in a tuning of Scala's files (MATH §2.1, [`Tuning::pitch`]): lines between
/// its keys, and 12-TET's beyond them; and how far A4 goes from the tuning's, in octaves, of which
/// a key's pitch takes what the tuning says ([`Tuning::leans`]).
pub(super) fn tuned(span: &Span, (tuning, a4): (&Tuning, &Series), key: &Series) -> Result<Series, Shorter> {
    let (first, last) = (-1.0, 128.0);
    let beyond = |end: f64| key.raised(-end).scaled(1.0 / 12.0).raised(tuning.pitch(end)).plus(a4);
    if span.is_below(key, first)? {
        Ok(beyond(first))
    } else if span.is_below(key, last)? {
        let pitch = span.steps(key, |key| tuning.pitch(key))?;
        if *a4 == Series::ZERO {
            return Ok(pitch);
        }
        Ok(pitch.plus(&a4.times(&span.steps(key, |key| tuning.leans(key))?)))
    } else {
        Ok(beyond(last))
    }
}

/// A glide's offset from its target, by its law from one at the stretch's start (MATH §7.3): its
/// distance from an asymptote that lies a quarter of an octave beyond the target falls as an
/// exponential of its rate.
pub(super) fn glide(span: &Span, (offset, quarter, rate): (f64, f64, f64)) -> Series {
    if offset == 0.0 {
        return Series::ZERO;
    }
    let beyond = quarter.copysign(offset);
    let octaves = rate * LOG2_E * span.half();
    Series::power((offset + beyond) * exp2(-octaves), -octaves).raised(-beyond)
}

/// What the controllers give a voice over a stretch (MATH §7.1, [`Hands::at`]).
pub(super) struct Given {
    /// The depths of the controllers assigned to the pitch and to the amplitude.
    pub pitch: Twice,
    pub amplitude: Twice,
    /// The EG bias.
    pub bias: Twice,
}

impl Given {
    /// What they give where nothing moves them.
    pub fn still(depths: Depths) -> Self {
        Self {
            pitch: Twice::still(depths.pitch),
            amplitude: Twice::still(depths.amplitude),
            bias: Twice::still(depths.bias),
        }
    }

    /// What they give where something does, their ranges so much there.
    pub fn over(span: &Span, hands: &Hands<'_>, ranges: &[Series; 4]) -> Result<Self, Shorter> {
        let [mut pitch, mut amplitude, mut whole, mut depths] = [Twice::ZERO; 4];
        let ways = hands.ways.part.iter().zip(hands.ways.own);
        for ((controller, range), (part, own)) in hands.function.controllers.iter().zip(ranges).zip(ways) {
            if *range == Series::ZERO || !(controller.pitch || controller.amplitude || controller.eg_bias) {
                continue;
            }
            // A part's position and its note's, at most 1.
            let sum = span.way(part).plus(&span.way(own));
            let position = if span.is_below(&sum, 1.0)? {
                sum
            } else {
                Series::still(1.0)
            };
            let range = depth(span, range)?;
            let given = range.times(&position);
            if controller.pitch {
                pitch = pitch.plus(&given);
            }
            if controller.amplitude {
                amplitude = amplitude.plus(&given);
            }
            if controller.eg_bias {
                (whole, depths) = (whole.plus(&range), depths.plus(&given));
            }
        }
        let bias = saturated(span, &whole)?.less(&depths);
        Ok(Self {
            pitch: saturated(span, &pitch)?,
            amplitude: saturated(span, &amplitude)?,
            bias: span.at_least(&bias, 0.0)?,
        })
    }
}

/// The fade w of an LFO's delay (MATH §6.4), on the side of each of its corners on which the middle
/// lies; none where it is full.
pub(super) fn fade(span: &Span, lfo: &Lfo) -> Result<Option<Series>, Shorter> {
    let (at, middle) = (span.quantum.at(span.start), span.half());
    let (delay, slope) = lfo.delay(at, middle);
    if slope == 0.0 {
        let fading = lfo.fading(at);
        return Ok(if fading.full.is_none_or(|full| middle >= full) {
            None
        } else if fading.rise.is_some_and(|rise| middle < rise) {
            Some(Series::ZERO)
        } else {
            Some(span.line((fading.depth, 1.0 / fading.length)))
        });
    }
    if span.is_least() {
        // Where DELAY comes to 0 its stages pass all but at once.
        return Ok(Some(Series::still(lfo.fade(at))));
    }
    // DELAY is on its way: a stage's share passes at 1 over the length that the stage has there.
    let delay = span.line((delay, slope));
    let (mut stage, mut passed) = lfo.stage(at);
    while stage != Stage::Full {
        let length = span.steps(&delay, |step| lfo.length_of(stage, step))?;
        let octaves = length.log2().ok_or(Shorter::Half)?;
        let gone = octaves.scaled(-1.0).exp2().scaled(middle).integral();
        let share = gone.raised(passed - gone.at(-1.0));
        if span.is_below(&share, 1.0)? {
            return Ok(Some(if stage == Stage::Rising { share } else { Series::ZERO }));
        }
        // It is over where the stretch starts.
        (stage, passed) = (stage.next(), 0.0);
    }
    Ok(None)
}

/// The speed κ of the portamento (MATH §7.3, [`portamento::speed`]) of a TIME on its way, in octaves
/// a second; none where there is no glide.
pub(super) fn portamento_speed(span: &Span, time: &Series) -> Result<Option<Series>, Shorter> {
    if *time == Series::ZERO || span.is_below(time, 0.0)? {
        return Ok(None);
    }
    if span.is_below(time, 1.0)? {
        // κ(1)/TIME, all but without end where TIME comes to 0.
        return match time.log2() {
            Some(octaves) if octaves.rest() < f64::INFINITY => {
                Ok(Some(octaves.scaled(-1.0).exp2().scaled(peg::speed(98.0))))
            }
            _ if span.is_least() => Ok(None),
            _ => Err(Shorter::Half),
        };
    }
    pitch_speed(span, &time.scaled(-1.0).raised(99.0)).map(Some)
}

/// The wave ℓ of an LFO over a stretch (MATH §6.2).
pub(super) fn wave(span: &Span, lfo: &Lfo, wave: Wave) -> Result<Series, Shorter> {
    let at = span.quantum.at(span.start);
    let turns = lfo.turns(at);
    let (speed, slope) = lfo.speed(at, span.half());
    let step = if lfo.step() < STILL { lfo.step() } else { 0.0 };
    let phase = if slope == 0.0 {
        span.line((turns, step))
    } else {
        let octaves = span.steps(&span.line((speed, slope)), |step| lfo.octaves(step))?;
        let gone = octaves.exp2().scaled(span.half()).integral();
        gone.raised(turns - gone.at(-1.0))
    };
    let half = |phase: &Series| span.cell(&phase.scaled(2.0));
    Ok(match wave {
        Wave::Sine if slope != 0.0 => phase.waves().0.scaled(-1.0),
        Wave::Sine => {
            let (high, low) = two_product(step, span.half());
            let middle = (high - high.round_ties_even()) + (low + turns);
            Series::line(middle, high).waves().0.scaled(-1.0)
        }
        Wave::Triangle => {
            let (cell, part) = half(&phase)?;
            if cell.rem_euclid(2.0) < 1.0 {
                part.scaled(-2.0).raised(1.0)
            } else {
                part.scaled(2.0).raised(-1.0)
            }
        }
        Wave::Square => Series::still(if half(&phase)?.0.rem_euclid(2.0) < 1.0 {
            -1.0
        } else {
            1.0
        }),
        Wave::SawDown => span.cell(&phase)?.1.scaled(-2.0).raised(1.0),
        Wave::SawUp => span.cell(&phase)?.1.scaled(2.0).raised(-1.0),
        Wave::SampleAndHold => {
            let (periods, _) = span.cell(&phase)?;
            Series::still(lfo.held(lfo.draws(at).wrapping_add(whole(periods))))
        }
    })
}

/// A whole count of periods as a u64 modulo 2⁶⁴, as the random source takes its indices (MATH
/// §6.3): a binary64 at or beyond 2⁶⁴ is a multiple of 2¹², and its remainder by 2⁶⁴ is exact.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly"
)]
fn whole(periods: f64) -> u64 {
    (periods - TWO_TO_64 * (periods / TWO_TO_64).floor()) as u64
}

/// The rate q of an envelope's segment (MATH §4.1, [`eg::rate`]) of a rate R, a rate scaling KRS
/// and a key of the rates.
pub(super) fn rate(span: &Span, rate: &Series, scaling: &Series, key: &Series) -> Result<Series, Shorter> {
    let law = |rate: &Series, scaling: &Series, most: f64| {
        span.between(rate, |rate| {
            span.between(scaling, |scaling| {
                span.steps(key, |key| eg::unbounded(rate, scaling, key).at_most(most))
            })
        })
    };
    let (nearer, on_scale) = (span.held(rate, 0.0, 99.0)?, span.held(scaling, 0.0, 7.0)?);
    let within = law(&nearer, &on_scale, 63.0)?;
    if nearer == *rate && on_scale == *scaling {
        return Ok(within);
    }
    let beyond = law(rate, scaling, f64::INFINITY)?.less(&law(&nearer, &on_scale, f64::INFINITY)?);
    Ok(within.plus(&beyond))
}

/// The speed of an envelope at a rate q, in steps a second (MATH §4.1, [`eg::speed`]).
pub(super) fn speed(span: &Span, rate: &Series, (clock_hz, law): (f64, RateLaw)) -> Result<Series, Shorter> {
    let (quarters, base) = (rate.scaled(0.25), clock_hz / 4096.0);
    match law {
        RateLaw::Dx7 => span.steps(&quarters, |whole| crate::binary64::scaled(base, whole)),
        RateLaw::Exponential => Ok(quarters.exp2().scaled(base)),
    }
}

/// Where an operator's envelope goes, as its own part of the level, E(L) − 4256 (MATH §3.3, §4.6).
pub(super) enum Goal {
    /// Silence, that of a level at or below 0.
    Silence,
    /// That of a level of 1 or more.
    Level(Series),
    /// That of a level between 0 and 1, whose gain is so much of the gain of a level of 1, whose own
    /// part of the level comes first.
    Faint(f64, Series),
}

/// The target of an envelope's level (MATH §3.3, [`envelope::target`]).
pub(super) fn goal(span: &Span, level: &Series) -> Result<Goal, Shorter> {
    let at = |step: f64| envelope::target(step).unwrap_or(0.0);
    if span.is_below(level, 0.0)? || (level.holds() && level.middle() <= 0.0) {
        Ok(Goal::Silence)
    } else if span.is_below(level, 1.0)? {
        Ok(Goal::Faint(at(1.0), *level))
    } else {
        span.steps(level, at).map(Goal::Level)
    }
}

/// The level of the pitch envelope, in octaves (MATH §5, [`peg::level`]).
pub(super) fn pitch_goal(span: &Span, level: &Series) -> Result<Series, Shorter> {
    span.steps(level, peg::level)
}

/// The speed of the pitch envelope, in octaves a second (MATH §5, [`peg::speed`]).
pub(super) fn pitch_speed(span: &Span, rate: &Series) -> Result<Series, Shorter> {
    if span.is_below(rate, 0.0)? {
        Ok(rate.exp2().scaled(peg::speed(0.0)))
    } else {
        span.steps(rate, peg::speed)
    }
}

/// What an operator's offset is made of (MATH §3.2), but for its key.
#[derive(Debug, Clone, Copy)]
pub(super) struct Offset {
    /// OL.
    pub output_level: Series,
    /// BP.
    pub break_point: Series,
    /// The curves of the keyboard level scaling and their depths, left of the break point and
    /// right of it.
    pub sides: [(Curve, Series); 2],
    /// KVS.
    pub sensitivity: Series,
    /// The key's velocity.
    pub velocity: f64,
}

impl Offset {
    /// O along the key of the level's scaling (MATH §3.2, [`level::offset`]), and λ beside it
    /// where that lies between 0 and 1, which the gain takes as a factor; none where the operator
    /// is silent.
    pub fn along(&self, key: &Series, span: &Span) -> Result<Option<(Series, Option<Series>)>, Shorter> {
        let (scaling, velocity) = (self.still_scaling(key), self.still_velocity());
        if let Some(offset) = self.plain(scaling, velocity) {
            return Ok(Some((offset, None)));
        }
        let curve = span.twice(&self.output_level, SCALE, |level| {
            if span.is_below(level, 0.0)? {
                Ok(level.scaled(5.0))
            } else if span.is_below(level, 20.0)? {
                span.steps(level, level::curve)
            } else {
                Ok(level.raised(28.0))
            }
        })?;
        let scaling = scaling.map_or_else(|| self.scaling(key, span), |still| Ok(Twice::still(still)))?;
        let unlimited = curve.plus(&scaling);
        let lambda = span.at_most(&span.at_least(&unlimited, 0.0)?, 127.0)?;
        let level = lambda.value();
        if span.is_below(&level, 0.0)? || (level.holds() && level.middle() <= 0.0) {
            return Ok(None);
        }
        let velocity = velocity.map_or_else(
            || {
                span.twice(&self.sensitivity, (0.0, 7.0), |sensitivity| {
                    span.steps(sensitivity, |step| level::velocity_offset(step, self.velocity))
                })
            },
            |still| Ok(Twice::still(still)),
        )?;
        let whole = lambda.scaled(32.0).plus(&velocity);
        let held = span.at_most(&whole, HIGHEST_OFFSET)?;
        if span.is_below(&level, 1.0)? {
            let one = velocity.value().raised(32.0);
            Ok(Some((one.plus(&held.on_scale.less(&whole.on_scale)), Some(level))))
        } else {
            Ok(Some((held.value(), None)))
        }
    }

    /// O where OL alone moves and nothing that the law asks for lies on its way, a line in it,
    /// 32(OL + 28 ± c) + V: OL stays past its curve's first steps, and λ and O within their limits.
    fn plain(&self, scaling: Option<Limited>, velocity: Option<Limited>) -> Option<Series> {
        let on_scale = |part: Limited| (same(part.value, part.on_scale)).then_some(part.value);
        let (scaling, velocity) = (on_scale(scaling?)?, on_scale(velocity?)?);
        let (middle, around) = (self.output_level.middle(), self.output_level.around());
        let (low, high) = (middle - around, middle + around);
        let raised = 28.0 + scaling;
        let within = low >= 20.0 && low + raised >= 1.0 && high + raised <= 127.0;
        let line = self.output_level.raised(raised).scaled(32.0).raised(velocity);
        (within && line.middle() + line.around() <= HIGHEST_OFFSET).then_some(line)
    }

    /// ±c where nothing of what it is made of moves.
    fn still_scaling(&self, key: &Series) -> Option<Limited> {
        let [left, right] = &self.sides;
        let still = [key, &self.break_point, &left.1, &right.1].iter().all(|x| x.holds());
        still.then(|| {
            let side = |(curve, depth): &(Curve, Series)| level::Side {
                curve: *curve,
                depth: depth.middle(),
            };
            let distance = level::distance(key.middle(), self.break_point.middle());
            let level::Scaling { value, on_scale } = level::keyboard_scaling(distance, side(left), side(right));
            Limited { value, on_scale }
        })
    }

    /// V where KVS holds still.
    fn still_velocity(&self) -> Option<Limited> {
        let sensitivity = self.sensitivity.middle();
        let part = |sensitivity: f64| level::velocity_offset(sensitivity, self.velocity);
        self.sensitivity.holds().then(|| Limited {
            value: part(sensitivity),
            on_scale: part(sensitivity.clamp(0.0, 7.0)),
        })
    }

    /// ±c (MATH §3.2, [`level::keyboard_scaling`]).
    fn scaling(&self, key: &Series, span: &Span) -> Result<Twice, Shorter> {
        let [left, right] = &self.sides;
        let group = |key: &Series| span.steps(key, level::group_at);
        let distance = group(key)?.raised(1.0).less(&group(&self.break_point.raised(20.0))?);
        let at = |distance: f64| {
            let ((curve, depth), away) = if distance >= 1.0 {
                (right, distance)
            } else {
                (left, -distance)
            };
            let value = level::scaling_curve(*curve, away);
            let nearer = span.held(depth, 0.0, 99.0)?;
            let of =
                |depth: &Series, most: f64| span.steps(depth, |depth| level::unbounded(value, depth).at_most(most));
            let beyond = if nearer == *depth {
                Series::ZERO
            } else {
                of(depth, f64::INFINITY)?.less(&of(&nearer, f64::INFINITY)?)
            };
            let sign = match curve {
                Curve::PositiveExponential | Curve::PositiveLinear => 1.0,
                Curve::NegativeLinear | Curve::NegativeExponential => -1.0,
            };
            let on_scale = of(&nearer, 127.0)?;
            Ok(Twice { on_scale, beyond }.times(&Series::still(sign)))
        };
        let (whole, part) = span.cell(&distance)?;
        let below: Twice = at(whole)?;
        if part.holds() && part.middle() == 0.0 {
            return Ok(below);
        }
        Ok(below.plus(&at(whole + 1.0)?.less(&below).times(&part)))
    }
}

#[cfg(test)]
mod tests {
    use keptone_math::MinMax;
    use keptone_math::series::Series;
    use keptone_model::scala::{Mapping, parse_kbm, parse_scl};
    use keptone_model::voice::{Curve, Wave};

    use super::{
        Given, Goal, Offset, bend, depth, detune, fade, fixed_pitch, glide, goal, kappa, pitch_goal, pitch_speed,
        portamento_speed, rate, ratio, sensitivity, speed, transposed, tuned, wave,
    };
    use crate::compile::{CompiledController, CompiledFunction};
    use crate::control::{self, Limited};
    use crate::eg::{self, RateLaw, envelope};
    use crate::feedback;
    use crate::level::{self, Side};
    use crate::lfo::{Clock, Lfo};
    use crate::peg;
    use crate::pitch::{self, FixedDetune, TransposeOctave};
    use crate::portamento;
    use crate::positions::{Depths, Hands, Pace, Way, Ways};
    use crate::random::value;
    use crate::time::{Instant, Quantum};
    use crate::tuning::Tuning;
    use crate::voice::span::{Shorter, Span, Twice};

    /// Numbers drawn one after another.
    struct Drawn(u64);

    impl Drawn {
        /// One of [0, 1).
        fn unit(&mut self) -> f64 {
            self.0 += 1;
            crate::random::phase(value(0x6C61_7773, self.0))
        }

        /// One between two.
        fn within(&mut self, low: f64, high: f64) -> f64 {
            (high - low).mul_add(self.unit(), low)
        }

        /// One of so many.
        fn of<T: Copy>(&mut self, these: &[T]) -> T {
            let count = f64::from(u32::try_from(these.len()).expect("a few"));
            let place = (self.unit() * count).floor();
            let index = (0..these.len()).find(|&n| f64::from(u32::try_from(n).expect("a few")) >= place);
            these[index.expect("one of them")]
        }

        /// A number that moves over a quantum from about one place of a scale to another, holds
        /// still at one, or lies at one of its whole steps.
        fn moving(&mut self, low: f64, high: f64) -> Moving {
            let from = self.within(low, high);
            let kind = self.unit();
            let (from, to) = if kind < 0.2 {
                (from.floor(), from.floor())
            } else if kind < 0.35 {
                (from, from)
            } else if kind < 0.6 {
                (from.floor(), self.within(low, high).floor())
            } else {
                (from, self.within(low, high))
            };
            let rate = if kind < 0.8 {
                0.0
            } else {
                self.within(0.05, 0.5) * self.of(&[-1.0, 1.0])
            };
            Moving { from, to, rate }
        }
    }

    /// A number that goes over a quantum from one value to another, in a line or as an
    /// exponential.
    #[derive(Debug, Clone, Copy)]
    struct Moving {
        from: f64,
        to: f64,
        rate: f64,
    }

    impl Moving {
        /// One that holds still.
        const fn still(value: f64) -> Self {
            Self {
                from: value,
                to: value,
                rate: 0.0,
            }
        }

        /// The share of its way that it has gone at a place, and how steep that is there.
        fn at(&self, place: f64) -> f64 {
            if self.rate == 0.0 {
                return (self.to - self.from).mul_add(place / Quantum::END, self.from);
            }
            let whole = keptone_math::exp2m1(self.rate * Quantum::END);
            (self.to - self.from).mul_add(keptone_math::exp2m1(self.rate * place) / whole, self.from)
        }

        /// It over a stretch.
        fn over(&self, span: &Span) -> Series {
            if self.from.to_bits() == self.to.to_bits() {
                return Series::still(self.from);
            }
            if self.rate == 0.0 {
                return span.line((self.at(span.start), (self.to - self.from) / Quantum::END));
            }
            let scale = (self.to - self.from) / keptone_math::exp2m1(self.rate * Quantum::END);
            let (middle, half) = (span.start + span.half(), span.half());
            Series::power(scale * keptone_math::exp2(self.rate * middle), self.rate * half).raised(self.from - scale)
        }

        /// The most that it moves in a place's rounding.
        fn slip(&self) -> f64 {
            16.0 * (self.to - self.from).abs() * Quantum::GRAIN
        }
    }

    /// Takes a law over a quantum from one stretch to the next, as a voice does, and holds it at
    /// five places of each against itself at an instant, within a number of what its values come
    /// to; gives the number of stretches and the worst error over that.
    fn followed(
        label: &str,
        law: impl Fn(&Span) -> Result<Series, Shorter>,
        there: impl Fn(f64) -> f64,
        within: f64,
    ) -> (u32, f64) {
        let (mut start, mut count, mut worst) = (0.0, 0, 0.0_f64);
        while start < Quantum::END {
            let mut span = Span {
                quantum: Quantum::of(0),
                start,
                end: Quantum::END,
            };
            let series = loop {
                match law(&span) {
                    // What a series leaves out has a voice take a stretch shorter.
                    Ok(series) if series.rest() > within => span.end = Quantum::nearest(start + span.half()),
                    Ok(series) => break series,
                    Err(Shorter::To(end)) => span.end = end.at_least(start + Quantum::GRAIN),
                    Err(Shorter::Half) => span.end = Quantum::nearest(start + span.half()),
                    Err(Shorter::Never) => panic!("{label}: never"),
                }
            };
            count += 1;
            assert!(count < 5000, "{label}: no end");
            // A jump's own place is taken to be on either side of it.
            if span.end - span.start > 1e-6 {
                for s in [-0.999, -0.5, 0.0, 0.5, 0.999] {
                    let place = (1.0 + s) * span.half() + start;
                    let error = (series.at(s) - there(place)).abs();
                    assert!(
                        error <= 2.0 * within,
                        "{label}: {} against {} at {place} of {span:?}, {error:e} of {within:e}",
                        series.at(s),
                        there(place)
                    );
                    worst = worst.at_least(error / within);
                }
            }
            start = span.end;
        }
        (count, worst)
    }

    /// Runs a law many times over what is drawn for it, asserts that it took more than so many
    /// stretches, and prints how many and how near it came.
    fn many(label: &str, least: u32, mut one: impl FnMut(&mut Drawn, u64) -> (u32, f64)) {
        let (mut stretches, mut worst) = (0, 0.0_f64);
        for n in 0..2000 {
            let mut drawn = Drawn(n * 1_000_003);
            let (count, error) = one(&mut drawn, n);
            (stretches, worst) = (stretches + count, worst.at_least(error));
        }
        println!("{label}: {stretches} stretches, the worst {worst:.3} of its bound");
        assert!(stretches > least, "{label}: hardly a corner");
    }

    /// What an engine says of its LFOs.
    const fn clock(sample_rate: f64) -> Clock {
        Clock {
            sample_rate,
            steps: 1 << 20,
        }
    }

    /// A line over so many samples.
    const fn over(samples: f64) -> Pace {
        Pace { samples, hosted: false }
    }

    /// 2⁻⁴⁸ of a size, some 32 roundings of it.
    fn roundings(size: f64) -> f64 {
        size * 16.0 * f64::EPSILON
    }

    /// The fade as a series, also where it is full.
    fn faded(span: &Span, lfo: &Lfo) -> Result<Series, Shorter> {
        Ok(fade(span, lfo)?.unwrap_or(Series::still(1.0)))
    }

    #[test]
    fn depths_and_bends_go_as_they_are_at_each_instant() {
        many("depths", 40_000, |drawn, _| {
            let value = drawn.moving(-20.0, 130.0);
            let within = roundings(0.5) + 0.02 * value.slip();
            let label = format!("the depth of {value:?}");
            let on_scale = |span: &Span| Ok(depth(span, &value.over(span))?.on_scale);
            let limited = |place| control::depth(value.at(place).clamp(0.0, 99.0));
            let (_, first) = followed(&label, on_scale, limited, within);
            let whole = |span: &Span| Ok(depth(span, &value.over(span))?.value());
            let (count, second) = followed(&label, whole, |place| control::depth(value.at(place)), within);
            (count, first.at_least(second))
        });
        many("bends", 8000, |drawn, _| {
            let [position, range, step] =
                [(-1.0, 1.0), (0.0, 12.0), (-1.0, 13.0)].map(|(low, high)| drawn.moving(low, high));
            let within = roundings(2.0) + 40.0 * (position.slip() + range.slip() + step.slip());
            followed(
                &format!("the bend of {position:?}, {range:?} and {step:?}"),
                |span| bend(span, &position.over(span), &range.over(span), &step.over(span)),
                |place| control::bend(position.at(place), range.at(place), step.at(place)),
                within,
            )
        });
    }

    /// One of the three things that the controllers give, at an instant and over a stretch.
    type Assigned = (&'static str, fn(&Depths) -> Limited, fn(&Given) -> &Twice);

    #[test]
    fn what_the_controllers_give_goes_as_it_is_at_each_instant() {
        let goals: [Assigned; 3] = [
            ("the pitch's depth", |depths| depths.pitch, |given| &given.pitch),
            ("the amplitude's", |depths| depths.amplitude, |given| &given.amplitude),
            ("the EG bias", |depths| depths.bias, |given| &given.bias),
        ];
        for (label, there, given) in goals {
            many(label, 3000, |drawn, _| {
                let controllers = core::array::from_fn(|_| CompiledController {
                    range: drawn.of(&[0.0, 40.0, 99.0, 99.0, 150.0, -20.0]),
                    pitch: drawn.unit() < 0.5,
                    amplitude: drawn.unit() < 0.5,
                    eg_bias: drawn.unit() < 0.7,
                });
                let function = CompiledFunction {
                    mono: false,
                    bend_range: 0.0,
                    bend_step: 0.0,
                    follow: false,
                    glissando: false,
                    portamento_time: 0.0,
                    portamento_speed: None,
                    controllers,
                };
                // Positions on their way through the whole quantum, the part's and the note's own.
                let mut way = |low: f64, high: f64| {
                    let mut way = Way::still(drawn.within(low, high));
                    way.turn(Instant::at(0), drawn.within(low, high), over(20.0));
                    way
                };
                let part: [Way; 4] = core::array::from_fn(|_| way(-0.2, 1.4));
                let own: [Way; 4] = core::array::from_fn(|n| if n < 2 { Way::still(0.0) } else { way(-0.5, 0.5) });
                let rest = Way::still(0.0);
                let hands = Hands {
                    function: &function,
                    ways: Ways {
                        part: &part,
                        own: &own,
                        bend: &rest,
                        per_note: &rest,
                        moving: true,
                    },
                };
                let ranges = controllers.map(|controller| Series::still(controller.range));
                let over = |span: &Span| Given::over(span, &hands, &ranges);
                let at = |place| hands.at(Quantum::of(0).at(place)).0;
                let whole = |span: &Span| Ok(given(&over(span)?).value());
                let within = roundings(16.0);
                let (count, first) = followed(label, whole, |place| there(&at(place)).value, within);
                let on_scale = |span: &Span| Ok(given(&over(span)?).on_scale);
                let (_, second) = followed(label, on_scale, |place| there(&at(place)).on_scale, within);
                (count, first.at_least(second))
            });
        }
    }

    #[test]
    fn a_key_goes_through_its_tuning_as_it_is_at_each_instant() {
        let scale = parse_scl(b"five\n 5\n 200.\n 4/3\n 702.5\n 1000.\n 2/1\n").expect("a scale");
        let tuning = Tuning::scala(Some(&scale), Some(&Mapping::linear()), 440.0);
        many("keys", 40_000, |drawn, _| {
            let key = drawn.moving(-20.0, 150.0);
            let within = roundings(40.0) + key.slip();
            let law = |span: &Span| tuned(span, (&tuning, &Series::ZERO), &key.over(span));
            followed(&format!("{key:?}"), law, |place| tuning.pitch(key.at(place)), within)
        });
        // A4 on its way, which the keys outside the mapping's follow, and those of a mapping that
        // gives one of them a frequency do not.
        let mapping = parse_kbm(b"5\n48\n72\n60\n60\n262.5\n5\n0\n1\n2\nx\n4\n").expect("a mapping");
        let mapped = Tuning::scala(Some(&scale), Some(&mapping), 440.0);
        let mut moved = [0, 0];
        many("keys with A4 on its way", 30_000, |drawn, _| {
            let (key, a4) = (drawn.moving(20.0, 100.0), drawn.moving(256.0, 1024.0));
            let within = roundings(40.0) + key.slip() + a4.slip() / 256.0 * core::f64::consts::LOG2_E;
            let law = |span: &Span| {
                let there = a4.at(span.start);
                let tuning = mapped.with_a4(there);
                let gone = a4.over(span).scaled(1.0 / there).log2().ok_or(Shorter::Half)?;
                tuned(span, (&tuning, &gone), &key.over(span))
            };
            let there = |place| mapped.with_a4(a4.at(place)).pitch(key.at(place));
            moved[usize::from((48.0..=72.0).contains(&key.at(8.0)))] += 1;
            followed(&format!("{key:?} at {a4:?}"), law, there, within)
        });
        assert!(moved.iter().all(|&count| count > 400), "{moved:?}");
    }

    #[test]
    fn sensitivities_go_as_they_are_at_each_instant() {
        let check = |label: &str, table: (f64, fn(f64) -> f64)| {
            many(label, 4000, |drawn, _| {
                let value = drawn.moving(-3.0, table.0 + 3.0);
                let law = |span: &Span| sensitivity(span, &value.over(span), table);
                let within = roundings(4.0) + 4.0 * value.slip();
                followed(&format!("{value:?}"), law, |place| (table.1)(value.at(place)), within)
            });
        };
        check("σ", (7.0, control::pitch_sensitivity));
        check("α", (3.0, control::amplitude_sensitivity));
        many("κ", 5000, |drawn, _| {
            let value = drawn.moving(-3.0, 9.0);
            let law = |span: &Span| kappa(span, &value.over(span));
            let there = |place| feedback::kappa(value.at(place));
            followed(&format!("{value:?}"), law, there, roundings(4.0) + 4.0 * value.slip())
        });
    }

    #[test]
    fn an_envelope_s_target_goes_as_it_is_at_each_instant() {
        // By the steps from the target of a level of 1 on, and below it by the share of its gain, less 1.
        let one = envelope::target(1.0).expect("a level");
        many("targets", 6000, |drawn, _| {
            let level = drawn.moving(-5.0, 104.0);
            let law = |span: &Span| {
                goal(span, &level.over(span)).map(|goal| match goal {
                    Goal::Silence => Series::still(-1.0),
                    Goal::Faint(_, share) => share.raised(-1.0),
                    Goal::Level(own) => own.raised(-one),
                })
            };
            let there = |place| match envelope::target(level.at(place)) {
                None => -1.0,
                Some(own) if own < one => keptone_math::exp2m1((own - one) / 256.0),
                Some(own) => own - one,
            };
            followed(
                &format!("{level:?}"),
                law,
                there,
                roundings(4300.0) + 400.0 * level.slip(),
            )
        });
        many("the pitch's levels", 6000, |drawn, _| {
            let level = drawn.moving(-5.0, 104.0);
            let law = |span: &Span| pitch_goal(span, &level.over(span));
            followed(
                &format!("{level:?}"),
                law,
                |place| peg::level(level.at(place)),
                roundings(5.0) + level.slip(),
            )
        });
        many("the pitch's speeds", 6000, |drawn, _| {
            let rate = drawn.moving(-5.0, 104.0);
            let law = |span: &Span| pitch_speed(span, &rate.over(span));
            followed(
                &format!("{rate:?}"),
                law,
                |place| peg::speed(rate.at(place)),
                roundings(13.0) + 2.0 * rate.slip(),
            )
        });
        // By their product with TIME, which goes nowhere where the glide's time scale falls to 0.
        many("the portamento's speeds", 6000, |drawn, _| {
            let time = if drawn.unit() < 0.5 {
                drawn.moving(-2.0, 3.0)
            } else {
                drawn.moving(-5.0, 104.0)
            };
            let law = |span: &Span| {
                let there = time.over(span);
                let speed = portamento_speed(span, &there)?;
                Ok(speed.map_or(Series::ZERO, |speed| speed.times(&there)))
            };
            let there = |place| portamento::speed(time.at(place)).map_or(0.0, |speed| speed * time.at(place));
            followed(&format!("{time:?}"), law, there, roundings(100.0) + 64.0 * time.slip())
        });
    }

    #[test]
    fn a_transposed_key_goes_as_it_is_at_each_instant() {
        for (n, octave) in [TransposeOctave::Keys, TransposeOctave::Period].into_iter().enumerate() {
            many(&format!("transposed keys {n}"), [1500, 40_000][n], |drawn, _| {
                let (transpose, shift) = (drawn.moving(-10.0, 60.0), drawn.moving(-30.0, 30.0));
                let period = drawn.of(&[5.0, 12.0, 19.0, 31.0]);
                let law = |span: &Span| {
                    let shifts = [&transpose.over(span), &shift.over(span)];
                    transposed(span, 60.0, shifts, (octave, period))
                };
                let there = |place| pitch::transposed_key(60.0, transpose.at(place), shift.at(place), octave, period);
                let label = format!("{transpose:?} and {shift:?} by {period}");
                followed(
                    &label,
                    law,
                    there,
                    roundings(400.0) + 20.0 * (transpose.slip() + shift.slip()),
                )
            });
        }
    }

    #[test]
    fn an_operator_s_pitch_goes_as_it_is_at_each_instant() {
        many("ratios", 2200, |drawn, _| {
            let (coarse, fine) = (drawn.moving(-3.0, 33.0), drawn.moving(-20.0, 120.0));
            let law = |span: &Span| ratio(span, &coarse.over(span), &fine.over(span));
            let there = |place| pitch::ratio(coarse.at(place), fine.at(place));
            let within = roundings(70.0) + 2.2 * coarse.slip() + 0.33 * fine.slip();
            followed(&format!("{coarse:?} and {fine:?}"), law, there, within)
        });
        let laws = [FixedDetune::Msfa, FixedDetune::Symmetric, FixedDetune::None];
        many("fixed pitches", 15_000, |drawn, _| {
            let of = [(-3.0, 33.0), (-20.0, 120.0), (-3.0, 17.0)];
            let [coarse, fine, steps] = of.map(|(low, high)| drawn.moving(low, high));
            let bent = drawn.of(&laws);
            let law = |span: &Span| {
                let numbers = [&coarse.over(span), &fine.over(span), &steps.over(span)];
                fixed_pitch(span, numbers, bent)
            };
            let there = |place| pitch::fixed_pitch(coarse.at(place), fine.at(place), steps.at(place), bent);
            let within = roundings(16.0) + 10.0 * coarse.slip() + 0.04 * fine.slip() + 0.02 * steps.slip();
            let label = format!("{coarse:?}, {fine:?} and {steps:?} under {bent:?}");
            followed(&label, law, there, within)
        });
        many("detunes", 1900, |drawn, _| {
            let (steps, key) = (drawn.moving(-3.0, 17.0), drawn.moving(-2.0, 14.0));
            let law = |span: &Span| Ok(detune(&steps.over(span), &key.over(span)));
            let there = |place| pitch::detune(steps.at(place), key.at(place));
            let within = roundings(0.25) + 0.02 * (steps.slip() + key.slip());
            followed(&format!("{steps:?} at {key:?}"), law, there, within)
        });
    }

    #[test]
    fn a_glide_goes_as_its_law_has_it() {
        for (n, offset) in [0.0, 2.5, -0.125].into_iter().enumerate() {
            let there = |place: f64| {
                let away = f64::abs(offset) + 0.25;
                f64::copysign(
                    away * keptone_math::exp2(-0.01 * place * core::f64::consts::LOG2_E) - 0.25,
                    offset,
                )
            };
            let law = |span: &Span| Ok(glide(span, (there(span.start) * f64::from(offset != 0.0), 0.25, 0.01)));
            let expected = |place| if offset == 0.0 { 0.0 } else { there(place) };
            let (count, _) = followed(&format!("glide {n}"), law, expected, roundings(4.0));
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn a_wave_and_its_fade_go_as_they_are_at_each_instant() {
        const WAVES: [Wave; 6] = [
            Wave::Triangle,
            Wave::SawDown,
            Wave::SawUp,
            Wave::Square,
            Wave::Sine,
            Wave::SampleAndHold,
        ];
        many("waves", 12_000, |drawn, n| {
            // From a cycle in some thousand samples to some in a sample.
            let rate = 48_000.0 * keptone_math::exp2(drawn.within(-14.0, 2.0));
            let numbers = (drawn.within(0.0, 99.0), drawn.within(-5.0, 60.0));
            let mut lfo = Lfo::new(Instant::at(0), numbers, clock(rate), n, 0);
            lfo.key_on(Instant::at(0), drawn.unit() < 0.5);
            let shape = drawn.of(&WAVES);
            let within = roundings(4.0) + 64.0 * lfo.step() * (Quantum::GRAIN + f64::EPSILON * Quantum::END);
            let at = |place| Quantum::of(0).at(place);
            let label = format!("{shape:?} of {lfo:?}");
            followed(
                &label,
                |span| wave(span, &lfo, shape),
                |place| lfo.wave(at(place), shape),
                within,
            )
        });
        // A voice ends a stretch where a number of its LFO comes to rest, and where the fade of a
        // delay that rests has its corners.
        let known = |span: &Span, lfo: &Lfo| {
            let at = span.quantum.at(span.start);
            let fading = lfo.fading(at);
            let corners = [fading.rise, fading.full].into_iter().flatten();
            let corners = corners.map(|samples| Quantum::nearest(span.start + samples));
            let corners = corners.filter(|_| lfo.delay(at, Quantum::GRAIN).1 == 0.0);
            let ends = lfo.ends().map(|at| span.quantum.place(at));
            let end = ends.chain(corners).filter(|&place| place > span.start);
            let end = end.fold(span.end, f64::at_most);
            if end < span.end { Err(Shorter::To(end)) } else { Ok(()) }
        };
        // The same while the speed is on its way, and after it.
        many("waves of moving speeds", 20_000, |drawn, n| {
            let rate = 48_000.0 * keptone_math::exp2(drawn.within(-14.0, 0.0));
            let [from, to] = [0, 1].map(|_| drawn.within(-3.0, 104.0));
            let pace = over(drawn.within(2.0, 40.0));
            let mut lfo = Lfo::new(Instant::at(0), (from, 0.0), clock(rate), n, 0);
            lfo.set_speed(Instant::at(0), to, pace);
            let shape = drawn.of(&WAVES);
            let step = crate::lfo::frequency(from.at_least(to)) / rate;
            let within = roundings(8.0) + 64.0 * step * (Quantum::GRAIN + f64::EPSILON * 100.0 * Quantum::END);
            let at = |place| Quantum::of(0).at(place);
            let label = format!("{shape:?} of {lfo:?}");
            let law = |span: &Span| known(span, &lfo).and_then(|()| wave(span, &lfo, shape));
            followed(&label, law, |place| lfo.wave(at(place), shape), within)
        });
        // And of a delay on its way, which ends its stages itself, and after it.
        many("fades of moving delays", 6000, |drawn, n| {
            let rate = 48_000.0 * keptone_math::exp2(drawn.within(-14.0, -4.0));
            let [from, to] = [0, 1].map(|_| drawn.within(1.0, 60.0));
            let pace = over(drawn.within(2.0, 40.0));
            let mut lfo = Lfo::new(Instant::at(0), (30.0, from), clock(rate), n, 0);
            lfo.key_on(Instant::at(0), true);
            lfo.set_delay(Instant::at(0), to, Pace::AT_ONCE);
            lfo.set_delay(Instant::at(0), from, pace);
            let at = |place| Quantum::of(0).at(place);
            let shortest = 256.0 / 18.0 / 372.3 * rate;
            let within = roundings(4.0) + 64.0 / shortest * Quantum::GRAIN;
            let label = format!("the fade of {lfo:?}");
            followed(
                &label,
                |span: &Span| known(span, &lfo).and_then(|()| faded(span, &lfo)),
                |place| lfo.fade(at(place)),
                within,
            )
        });
        // The corners of the fade of a delay that rests are known beforehand, where a voice ends a
        // stretch.
        for n in 0..500_u64 {
            let mut drawn = Drawn(n * 1_000_003);
            let rate = 48_000.0 * keptone_math::exp2(drawn.within(-14.0, 0.0));
            let mut lfo = Lfo::new(Instant::at(0), (30.0, drawn.within(-5.0, 99.0)), clock(rate), 1, 0);
            lfo.key_on(Instant::at(0), true);
            let mut start = 0.0_f64;
            while start < Quantum::END {
                let quantum = Quantum::of(0);
                let fading = lfo.fading(quantum.at(start));
                let corners = [fading.rise, fading.full].into_iter().flatten();
                let end = corners
                    .map(|samples| Quantum::nearest(start + samples))
                    .filter(|&place| place > start)
                    .fold(Quantum::END, f64::at_most);
                let span = Span { quantum, start, end };
                let series = faded(&span, &lfo).expect("a delay that rests");
                for s in [-1.0_f64, 0.0, 1.0] {
                    let there = lfo.fade(quantum.at((1.0 + s).mul_add(span.half(), start)));
                    assert!(
                        (series.at(s) - there).abs() <= 1e-9,
                        "{n}: {} against {there} at {s} of {span:?}",
                        series.at(s)
                    );
                }
                start = end;
            }
        }
    }

    /// Where a DELAY comes to 0 its stages pass all but at once, and where a TIME does its glide goes
    /// all but without end: either is told in stretches that come to that place, each with a bound
    /// of what its series leaves out, and past it the fade is full and there is no glide.
    #[test]
    fn a_delay_and_a_time_come_to_0_in_some_stretches() {
        fn come<T>(label: &str, law: impl Fn(&Span) -> Result<T, Shorter>, rest: impl Fn(&T) -> f64) -> T {
            let (mut start, mut count) = (0.0, 0);
            loop {
                let mut span = Span {
                    quantum: Quantum::of(0),
                    start,
                    end: Quantum::END,
                };
                let found = loop {
                    match law(&span) {
                        Ok(found) if rest(&found) > 1e-9 && !span.is_least() => {
                            span.end = Quantum::nearest(start + span.half());
                        }
                        Ok(found) => break found,
                        Err(Shorter::To(end)) => span.end = end.at_least(start + Quantum::GRAIN),
                        Err(Shorter::Half) => span.end = Quantum::nearest(start + span.half()),
                        Err(Shorter::Never) => panic!("{label}: never"),
                    }
                };
                assert!(rest(&found).is_finite(), "{label}: nothing is known of {span:?}");
                count += 1;
                assert!(count < 1000, "{label}: no end");
                if span.end >= Quantum::END {
                    return found;
                }
                start = span.end;
            }
        }
        for n in 0..400 {
            let mut drawn = Drawn(n * 1_000_003);
            let rate = 48_000.0 * keptone_math::exp2(drawn.within(-14.0, 1.0));
            let (from, to) = (drawn.within(0.01, 12.0), drawn.of(&[0.0, 0.0, -2.5]));
            let glide = drawn.within(2.0, 15.0);
            let mut lfo = Lfo::new(Instant::at(0), (30.0, from), clock(rate), 1, 0);
            lfo.key_on(Instant::at(0), true);
            lfo.set_delay(Instant::at(0), to, over(glide));
            let label = format!("the fade of {lfo:?}");
            let known = |span: &Span| {
                let ends = lfo.ends().map(|at| span.quantum.place(at));
                let end = ends.filter(|&place| place > span.start).fold(span.end, f64::at_most);
                if end < span.end { Err(Shorter::To(end)) } else { Ok(()) }
            };
            let last = come(
                &label,
                |span| known(span).and_then(|()| faded(span, &lfo)),
                Series::rest,
            );
            assert_eq!(last, Series::still(1.0), "{label}");
            let time = |span: &Span| {
                // A voice asks for it on the way alone, and ends a stretch where that is over.
                if span.start >= glide {
                    return Ok(None);
                }
                if span.end > glide {
                    return Err(Shorter::To(glide));
                }
                let slope = (to - from) / glide;
                portamento_speed(span, &span.line((slope.mul_add(span.start, from), slope)))
            };
            let label = format!("the speed at a TIME from {from} to {to} over {glide}");
            let rest = |speed: &Option<Series>| speed.map_or(0.0, |speed| speed.rest() / speed.largest(1.0));
            assert_eq!(come(&label, time, rest), None, "{label}");
        }
    }

    #[test]
    fn rates_and_speeds_go_as_they_are_at_each_instant() {
        many("rates", 80_000, |drawn, _| {
            let of = |drawn: &mut Drawn| {
                [(-10.0, 120.0), (-2.0, 9.0), (0.0, 127.0)].map(|(low, high)| drawn.moving(low, high))
            };
            let [r, scaling, key] = of(drawn);
            let label = format!("the rate of {r:?}, {scaling:?} and {key:?}");
            let law = |span: &Span| rate(span, &r.over(span), &scaling.over(span), &key.over(span));
            let there = |place| eg::rate(r.at(place), scaling.at(place), key.at(place));
            let within = roundings(16.0) + 40.0 * (r.slip() + scaling.slip() + key.slip());
            followed(&label, law, there, within)
        });
        for (law, least) in [(RateLaw::Dx7, 8000), (RateLaw::Exponential, 2000)] {
            many(&format!("speeds, {law:?}"), least, |drawn, _| {
                let q = drawn.moving(-20.0, 80.0);
                let most = eg::speed(q.from.at_least(q.to), 49_096.0, law);
                let within = roundings(32.0 * most) + most * q.slip();
                let label = format!("the speed of {q:?}");
                let along = |span: &Span| speed(span, &q.over(span), (49_096.0, law));
                followed(&label, along, |place| eg::speed(q.at(place), 49_096.0, law), within)
            });
        }
    }

    /// What an operator's offset is made of, as each goes over a quantum.
    #[derive(Debug)]
    struct Made {
        output: Moving,
        point: Moving,
        curves: [Curve; 2],
        depths: [Moving; 2],
        sensitivity: Moving,
        key: Moving,
        velocity: f64,
    }

    impl Made {
        /// The offset's gain at a place, as a voice takes it, 0 where it is silent.
        fn at(&self, place: f64) -> f64 {
            let side = |n: usize| Side {
                curve: self.curves[n],
                depth: self.depths[n].at(place),
            };
            let distance = level::distance(self.key.at(place), self.point.at(place));
            let scaling = level::keyboard_scaling(distance, side(0), side(1));
            let sensitivity = self.sensitivity.at(place);
            let offset = level::offset(self.output.at(place), scaling, sensitivity, self.velocity);
            offset.map_or(0.0, |offset| keptone_math::exp2(offset / 256.0 - 14.0))
        }

        /// Its law over a stretch.
        fn over(&self, span: &Span) -> Result<Series, Shorter> {
            let side = |n: usize| (self.curves[n], self.depths[n].over(span));
            let law = Offset {
                output_level: self.output.over(span),
                break_point: self.point.over(span),
                sides: [side(0), side(1)],
                sensitivity: self.sensitivity.over(span),
                velocity: self.velocity,
            };
            let Some((steps, factor)) = law.along(&self.key.over(span), span)? else {
                return Ok(Series::ZERO);
            };
            let gain = steps.scaled(1.0 / 256.0).raised(-14.0).exp2();
            Ok(factor.map_or(gain, |factor| gain.times(&factor)))
        }

        /// Takes the law through the quantum, each value within its roundings ([`followed`]).
        fn followed(&self) -> (u32, f64) {
            let there = |place: f64| self.at(place);
            let largest = (0..=64).fold(1e-3, |most: f64, n| most.at_least(there(f64::from(n) / 4.0)));
            let [left, right] = &self.depths;
            let moves = [&self.output, &self.point, left, right, &self.sensitivity, &self.key]
                .iter()
                .fold(0.0, |sum, x| sum + x.slip());
            let within = roundings(32.0 * largest) + 64.0 * largest * moves;
            followed(&format!("{self:?}"), |span| self.over(span), there, within)
        }
    }

    #[test]
    fn an_offset_goes_as_it_is_at_each_instant() {
        const CURVES: [Curve; 4] = [
            Curve::NegativeLinear,
            Curve::NegativeExponential,
            Curve::PositiveExponential,
            Curve::PositiveLinear,
        ];
        let mut kinds = [0_u32; 3];
        many("offsets", 100_000, |drawn, _| {
            let made = Made {
                output: drawn.moving(-10.0, 110.0),
                point: drawn.moving(-5.0, 105.0),
                depths: [drawn.moving(-10.0, 120.0), drawn.moving(-10.0, 120.0)],
                sensitivity: drawn.moving(-1.0, 9.0),
                key: drawn.moving(0.0, 127.0),
                curves: [drawn.of(&CURVES), drawn.of(&CURVES)],
                velocity: drawn.within(1.0, 127.0).floor(),
            };
            let gain = made.at(8.0);
            kinds[usize::from(gain > 0.0) + usize::from(gain > 1.0)] += 1;
            made.followed()
        });
        println!("silent, soft and loud: {kinds:?}");
        assert!(kinds.iter().all(|&kind| kind > 50), "{kinds:?}");
    }

    /// An OL that alone moves, up and down across each place at which its law changes its form
    /// (MATH §3.1, §3.2, §0.7): the first steps of its curve, 0 and 20, and the end of its scale,
    /// a λ of 0 and 1 and of 127, and the limit of O.
    #[test]
    fn an_output_level_that_alone_moves_takes_each_form_of_its_law() {
        // The ends of its way, the curve on the right, its depth, the key, KVS, the velocity and
        // how many places its law has on the way.
        let cases = [
            ((10.0, 30.0), Curve::PositiveLinear, 0.0, 60.0, 0.0, 100.0, 1),
            ((-9.5, 25.0), Curve::PositiveLinear, 0.0, 60.0, 0.0, 100.0, 2),
            ((90.0, 130.0), Curve::PositiveLinear, 0.0, 60.0, 0.0, 100.0, 1),
            // 8 groups above the break point, 63 less; and 3 above it, 23 more.
            ((20.5, 45.0), Curve::NegativeLinear, 99.0, 80.0, 2.0, 90.0, 2),
            ((60.0, 98.0), Curve::PositiveLinear, 99.0, 65.0, 2.0, 90.0, 1),
            // In the first group above it, 7 more, where the limit of O lies beyond that of λ.
            ((85.0, 96.0), Curve::PositiveLinear, 99.0, 59.0, 0.0, 100.0, 1),
            ((80.0, 98.5), Curve::PositiveLinear, 0.0, 60.0, 7.0, 127.0, 1),
        ];
        for ((from, to), curve, depth, key, sensitivity, velocity, corners) in cases {
            for (from, to) in [(from, to), (to, from)] {
                let made = Made {
                    output: Moving { from, to, rate: 0.0 },
                    point: Moving::still(39.0),
                    curves: [Curve::PositiveLinear, curve],
                    depths: [Moving::still(0.0), Moving::still(depth)],
                    sensitivity: Moving::still(sensitivity),
                    key: Moving::still(key),
                    velocity,
                };
                let (count, _) = made.followed();
                assert!(count > corners, "{made:?}: {count} stretches");
            }
        }
    }

    /// An operator so far beyond its scale that it is faint where the instrument's own offset is
    /// at its limit, 4240 (MATH §0.7): OL below 0, which the scaling of a far key brings up to
    /// between 0 and 1, and the velocity's whole share.
    #[test]
    fn a_faint_operator_s_offset_is_held_at_the_instrument_s_limit() {
        let far = Moving::still(127.0);
        let output = Moving {
            from: -25.41,
            to: -25.25,
            rate: 0.0,
        };
        let side = Side {
            curve: Curve::PositiveLinear,
            depth: 99.0,
        };
        let there = |place: f64| {
            let scaling = level::keyboard_scaling(level::distance(127.0, 0.0), side, side);
            let offset = level::offset(output.at(place), scaling, 7.0, 127.0);
            offset.map_or(0.0, |offset| keptone_math::exp2(offset / 256.0 - 14.0))
        };
        let limited = core::cell::Cell::new(false);
        let law = |span: &Span| {
            let still = Series::still;
            let law = Offset {
                output_level: output.over(span),
                break_point: still(0.0),
                sides: [(side.curve, still(side.depth)); 2],
                sensitivity: still(7.0),
                velocity: 127.0,
            };
            let Some((steps, factor)) = law.along(&far.over(span), span)? else {
                return Ok(Series::ZERO);
            };
            // The velocity's share and 32 for the level of 1, less what lies above 4240.
            let unlimited = 32.0 + level::velocity_offset(7.0, 127.0);
            limited.set(limited.get() || (factor.is_some() && steps.middle() < unlimited));
            let gain = steps.scaled(1.0 / 256.0).raised(-14.0).exp2();
            Ok(factor.map_or(gain, |factor| gain.times(&factor)))
        };
        let (count, _) = followed("a faint operator", law, there, roundings(1.0));
        assert!(count >= 2 && limited.get(), "{count} stretches");
    }
}

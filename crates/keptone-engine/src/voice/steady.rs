// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The samples in which nothing of a voice's laws changes.
//!
//! Most samples of a sounding voice hold no corner of any law: no segment of an
//! envelope ends, no level reaches its target, no ramp is under way, the LFO's wave
//! takes no turn and no edge, and no event comes. The walk of such a sample
//! (docs/MATH.md §2.5, §4.7, §10.10) finds nothing, gives each phase the increment
//! that it gave it in the sample before, where the pitch holds still, and leaves
//! every envelope at the piece of law that it was in, where the rates' key does. So
//! once a sample has been walked and found so ([`Steady::settle`]), the samples up to
//! the first in which a law may have a corner take that increment, or where the pitch
//! moves the one that the sample's one piece gives, and each level by its closed form
//! at the sample's instant ([`Steady::run`]), by the functions that the walk takes them
//! by, within the same bounds. Where the pitch envelope or a glide moves the rates' key,
//! each envelope's progress from the stretch's start follows in closed form as well, from
//! how far the key has gone ([`Pace`]), up to where the key turns or meets a corner of
//! an envelope's speed.
//!
//! The first such sample is found once, early where a rounding could decide: a
//! sample walked without need costs its walk, and one that was not walked where a
//! law had its corner would lose it.

use keptone_math::MinMax;

use super::{Context, State, filled, glide, increment, rated, rates_keys, signals};
use crate::binary64::{count_f64, finite, floor_count, same};
use crate::configuration::ScalingKey;
use crate::control::{lowering, trembles};
use crate::eg::end_level;
use crate::eg::envelope::Envelope;
use crate::eg::progress::{Gone, Key, Pace};
use crate::graph::evaluation::{Rows, Substep};
use crate::level::{self, gain};
use crate::pieces::{self, Keys, Parts, Path, until_split};
use crate::pitch::phase::Phase;
use crate::positions::{Depths, Lines};
use crate::time::Instant;

/// The most samples that a voice is taken over at once ([`Steady::run_over`]): enough
/// that what a run costs beside its samples is small, and few enough that its rows
/// stay in the processor's nearest cache.
pub(crate) const RUN: usize = 64;

/// What a run of samples is worked on, which every voice of an engine can share: its
/// operators' rows, and room for their phases and their gains.
#[derive(Debug, Clone)]
pub(crate) struct Bench {
    /// The operators' rows.
    pub(super) rows: Rows,
    /// λ over the run's samples, where the pitch moves.
    pub(super) path: Path,
    /// Each operator's increments over the run's samples, an operator's after
    /// another's, [`RUN`] each.
    increments: Vec<f64>,
    /// Each operator's phases at the starts of the run's samples, an operator's after
    /// another's, [`RUN`] each.
    pub(super) starts: Vec<Phase>,
    /// How far the rates' key has gone at each sample.
    ways: Vec<Gone>,
    /// What the LFO takes from a level at a sensitivity at each sample.
    lowered: Vec<f64>,
    /// Whether an operator sounds at each sample.
    sounds: Vec<bool>,
}

impl Bench {
    /// Room for a voice of so many operators over [`RUN`] samples, none where the
    /// memory cannot be had.
    pub(crate) fn new(operators: usize) -> Option<Self> {
        Some(Self {
            rows: Rows::new(operators, RUN)?,
            path: Path::new(RUN)?,
            increments: filled(operators.checked_mul(RUN)?, 0.0)?,
            starts: filled(operators.checked_mul(RUN)?, Phase::ZERO)?,
            ways: filled(RUN, Gone::default())?,
            lowered: filled(RUN, 0.0)?,
            sounds: filled(RUN, false)?,
        })
    }
}

/// The most samples, 1024, that a stretch over which the rates' key moves lasts before the
/// voice looks how far it goes on: the farther a key goes, the more corners of an
/// envelope's speed there are to look for.
const FARTHEST: f64 = 1024.0;

/// An operator's envelope over a stretch in which the rates' key moves.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ride {
    /// It at the stretch's start, none before the first such stretch.
    envelope: Option<Envelope>,
    /// The progress that its piece of law had made there.
    made: f64,
    /// Its speed along the key.
    pace: Pace,
}

impl Ride {
    /// None.
    const NONE: Self = Self {
        envelope: None,
        made: 0.0,
        pace: Pace::NONE,
    };

    /// The level T where the key has gone so far, at an offset O, none where it is silent.
    fn level(&self, gone: &Gone, offset: f64) -> Option<f64> {
        let (progress, _) = self.pace.over(gone);
        self.envelope?.level_after(finite(self.made + progress), offset)
    }
}

/// How an operator's gain follows from its level in a steady stretch.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Even {
    /// Its offset O (MATH §3.2), none where it is silent.
    offset: Option<f64>,
    /// The level by which the amplitude modulation and the EG bias lower it (MATH
    /// §7.2), where that holds still; none where the LFO moves it.
    lowered: Option<f64>,
    /// Its gain, where that holds still.
    gain: Option<f64>,
}

/// What a voice keeps of a stretch of samples in which nothing of its laws
/// changes.
#[derive(Debug, Clone)]
pub(super) struct Steady {
    /// Whether the voice is made to walk every sample ([`Steady::forbid`]).
    forbidden: bool,
    /// The first sample's instant that it does not hold for, 0 where there is no
    /// such stretch.
    until: u64,
    /// The count of its context's changes for which it holds ([`Context::changes`]).
    changes: u64,
    /// Whether the pitch moves in it.
    moves: bool,
    /// What the controllers give from its first instant on.
    given: (Lines, Instant),
    /// Where the pitch envelope or a glide moves the rates' key in it (MATH §4.7), the
    /// key's law from its first instant on, and each operator's envelope along it, by its
    /// index.
    key: Option<(Key, Instant)>,
    rides: Vec<Ride>,
    /// The constant part of each operator's pitch (MATH §2.2–§2.4), by its index,
    /// and the highest of them.
    constants: Vec<f64>,
    highest: f64,
    /// Each operator's increment over each sample where the pitch holds still, by its
    /// index, and else over the last one that was taken by itself.
    steps: Vec<f64>,
    /// How each operator's gain follows, by its index.
    operators: Vec<Even>,
    /// The sample at whose instant `values` are the operators' θ and g, none
    /// before the first of the stretch.
    at: Option<u64>,
    /// Their θ and g there.
    values: Vec<(f64, f64)>,
    /// Each operator's increments from a sample's start to its substeps' instants, an
    /// operator's after another's, by the instants' indices, and the count of substeps
    /// whose instants they lie at, 0 where they are not every sample's.
    strides: Vec<f64>,
    strided: Vec<u64>,
}

impl Steady {
    /// Room for a voice of so many operators, or none where the memory cannot be
    /// had.
    pub(super) fn new(operators: usize, steps: u64) -> Option<Self> {
        let even = Even {
            offset: None,
            lowered: None,
            gain: None,
        };
        Some(Self {
            forbidden: false,
            until: 0,
            changes: 0,
            moves: false,
            given: (Lines::still(Depths::NONE), Instant::at(0)),
            key: None,
            rides: filled(operators, Ride::NONE)?,
            constants: filled(operators, 0.0)?,
            steps: filled(operators, 0.0)?,
            highest: 0.0,
            operators: filled(operators, even)?,
            at: None,
            values: filled(operators, (0.0, 0.0))?,
            strides: filled(operators.checked_mul(usize::try_from(steps).ok()?)?, 0.0)?,
            strided: filled(operators, 0)?,
        })
    }

    /// Ends the stretch, and lets none begin.
    pub(super) const fn forbid(&mut self) {
        self.until = 0;
        self.forbidden = true;
    }

    /// Ends the stretch, as every change of the voice's state does.
    pub(super) const fn end(&mut self) {
        self.until = 0;
    }

    /// Ends it, at the latest, before the sample inside which an instant lies, or at whose
    /// end, which that sample's walk is to find.
    pub(super) fn stop_before(&mut self, corner: Instant) {
        let whole = corner.fraction() == 0.0;
        self.until = self.until.min(corner.sample().saturating_sub(u64::from(whole)));
    }

    /// As [`Steady::new`] gives it, but for its rooms, which a stretch writes before
    /// it reads them.
    pub(super) const fn reset(&mut self) {
        self.forbidden = false;
        self.until = 0;
        self.changes = 0;
        self.moves = false;
        self.given = (Lines::still(Depths::NONE), Instant::at(0));
        self.key = None;
        self.highest = 0.0;
        self.at = None;
    }

    /// Whether the sample from an instant is one of the stretch.
    pub(super) const fn holds(&self, from: Instant, context: &Context<'_>) -> bool {
        from.sample() < self.until && self.changes == context.changes
    }

    /// Whether the pitch moves in the stretch.
    pub(super) const fn moves(&self) -> bool {
        self.moves
    }

    /// The operators' θ and g at a sample's instant after its events, where the
    /// stretch reaches it and no event came there.
    pub(super) fn values(&self, at: Instant, context: &Context<'_>) -> Option<&[(f64, f64)]> {
        (self.at == Some(at.sample()) && self.until > 0 && self.changes == context.changes)
            .then_some(self.values.as_slice())
    }

    /// Looks whether a stretch begins at an instant, the end of a sample that was
    /// walked, its events not acted yet, from the voice's state there and the walk of
    /// the sample after it, into `parts` and `keys`: the rates' key holding still, every
    /// envelope at its speed, or moving along a line or a glide; no scaling key that
    /// moves with the pitch; and no ramp of an offset or a switch under way. The
    /// stretch lasts until the first sample in which the walk splits, though what
    /// splits it may move nothing, as the LFO's turns do at a depth of 0, a law of what the
    /// controllers give changing or the tremolo's depth meeting the room that the EG bias
    /// leaves it among them (MATH §7.1, §7.2); in which the
    /// rates' key may turn or cross a corner of an envelope's speed (§4.7); or in which an
    /// envelope's segment may end or its level meet a corner.
    pub(super) fn settle(
        &mut self,
        state: &State,
        parts: &mut Parts,
        keys: &mut Keys,
        at: Instant,
        context: &Context<'_>,
    ) {
        self.until = 0;
        self.at = None;
        if self.forbidden {
            return;
        }
        let (patch, configuration) = (context.patch, context.configuration);
        let (motion, lfo) = (state.motion, state.lfo(context));
        let moving = signals(motion, state.ways(context), lfo, context, state.highest(context));
        let base = state.base((state.transposed, state.scaling), context);
        rates_keys(keys, base, at, 1.0, &moving, context);
        let Some([piece]) = keys.pieces() else {
            return;
        };
        let key = piece.key;
        let drives = key.moves();
        pieces::sample(parts, at, &moving);
        let moves = !parts.still();
        if moves && configuration.scaling_key == ScalingKey::Pitch {
            return;
        }
        // What the controllers give, and whether that or the LFO moves what an operator keeps.
        let stretch = until_split(at, &moving);
        let Lines {
            depths: given, slopes, ..
        } = stretch.lines;
        let trembles = (slopes.amplitude, slopes.bias) != (Depths::NONE.amplitude, Depths::NONE.bias)
            || trembles(patch.lfo.amplitude_depth, given.amplitude, given.bias);
        let mut until = at.sample().saturating_add(floor_count(stretch.end - 1.0));
        let (glide, end) = (glide(context), end_level(configuration.end_db));
        // What an operator keeps where the wave has no part in it.
        let still = if trembles {
            1.0
        } else {
            state.kept(&given, at, 0.0, context)
        };
        for (k, compiled) in patch.operators.iter().enumerate() {
            let (Some(operator), Some(even)) = (state.operators.get(k), self.operators.get_mut(k)) else {
                return;
            };
            // A switch's ramp is over where its end lies no later, whatever its factor has
            // rounded to: its end is found with the sample that holds it (MATH §10.10).
            if operator.ramp.is_some_and(|ramp| !ramp.over(at, glide))
                || operator.switch.end(glide).is_some_and(|end| end > at)
                || !(drives || operator.envelope.runs_at(key.at(0.0)))
            {
                return;
            }
            // The largest progress a sample.
            let mut step = operator.envelope.step();
            if drives {
                let rates = operator.envelope.rates(&compiled.envelope, &configuration.envelope);
                let ahead = count_f64(until.saturating_sub(at.sample())).at_most(FARTHEST);
                let Some((pace, clear)) = Pace::along(&rates, &key, ahead) else {
                    return;
                };
                until = until.min(at.sample().saturating_add(floor_count(clear - 1.0)));
                self.rides[k] = Ride {
                    envelope: Some(operator.envelope),
                    made: operator.envelope.progress(at),
                    pace,
                };
                step = pace.most;
            }
            let offset = match configuration.scaling_key {
                ScalingKey::Pitch => state.offset_at(k, at, motion, context),
                ScalingKey::Key | ScalingKey::OnsetPitch => operator.offset,
            };
            let sensitivity = compiled.amplitude_sensitivity;
            let lowered = (!trembles || finite(configuration.am_max_steps / 8.0 * sensitivity) == 0.0)
                .then(|| lowering(configuration.am_max_steps, sensitivity, still));
            let cut = offset.map(|offset| (offset, end));
            until = until.min(operator.envelope.even_until(at, step, cut));
            *even = Even {
                offset,
                lowered,
                gain: None,
            };
            if let Some(lowered) = lowered
                && operator.envelope.holds_still(at)
            {
                let level = offset.and_then(|offset| operator.envelope.level(at, offset));
                even.gain = Some(gain_of(level, lowered, operator.switch.on, end));
            }
        }
        if until <= at.sample() {
            return;
        }
        self.until = until;
        self.changes = context.changes;
        self.strided.fill(0);
        self.moves = moves;
        self.given = (stretch.lines, at);
        self.key = drives.then_some((key, at));
        self.highest = moving.highest;
        for (k, compiled) in patch.operators.iter().enumerate() {
            let constant = state.constant(k, context);
            self.constants[k] = constant;
            self.steps[k] = increment(parts, compiled, constant, configuration.sample_rate);
        }
    }

    /// Takes the envelopes of so many operators to a sample's instant along the rates' key
    /// where it moves, those at the instant a sample before beside them.
    fn ride(&self, state: &mut State, to: Instant, operators: usize) {
        let Some((key, start)) = &self.key else {
            return;
        };
        let at = |instant: Instant| {
            let samples = instant.samples_since(*start);
            (instant, key.at(samples), key.gone(samples))
        };
        let (before, now) = (at(Instant::at(to.sample().saturating_sub(1))), at(to));
        let states = state.operators.iter_mut().zip(&mut state.saved);
        for ((operator, saved), ride) in states.zip(&self.rides).take(operators) {
            let Some(envelope) = ride.envelope else {
                return;
            };
            let after = |(instant, key, gone): (Instant, f64, Gone)| {
                let (progress, step) = ride.pace.over(&gone);
                envelope.after((*start, instant), progress, (key, step))
            };
            (saved.envelope, operator.envelope) = (after(before), after(now));
        }
    }

    /// Runs the voice's operators over a sample of the stretch, from an instant to
    /// the next, their θ and g at its end from there on its values: each phase by the
    /// stretch's increment, or by the one that the sample's parts, walked into
    /// `parts`, give it where the pitch moves, and each gain from its level's closed
    /// form.
    pub(super) fn run(
        &mut self,
        state: &mut State,
        parts: &mut Parts,
        (from, to): (Instant, Instant),
        context: &Context<'_>,
    ) {
        let (patch, configuration) = (context.patch, context.configuration);
        let count = patch.operators.len();
        if self.at.is_none() {
            Self::enter(state, count);
        }
        state.from = from;
        if self.moves {
            self.move_on(state, parts, from, context);
        }
        let operators = state.operators.iter_mut().zip(&mut state.saved);
        for ((operator, saved), &step) in operators.zip(&self.steps).take(count) {
            (saved.phase, saved.step) = (operator.phase, operator.step);
            operator.step = step;
            operator.phase.advance(step);
        }
        self.ride(state, to, count);
        let end = end_level(configuration.end_db);
        // What the LFO leaves an operator there, once for all of them, and what
        // that takes from a level at a sensitivity, once for those that have the
        // sensitivity of the one before.
        let mut left = None;
        let mut last: Option<(f64, f64)> = None;
        for (k, compiled) in patch.operators.iter().enumerate() {
            let (even, operator) = (self.operators[k], &state.operators[k]);
            let level = || even.offset.and_then(|offset| operator.envelope.level(to, offset));
            let gain = match (even.gain, even.lowered) {
                (Some(gain), _) => gain,
                (None, Some(lowered)) => gain_of(level(), lowered, operator.switch.on, end),
                (None, None) => {
                    let kept = *left.get_or_insert_with(|| self.kept(state, to, context));
                    let sensitivity = compiled.amplitude_sensitivity;
                    let lowered = match last {
                        Some((other, lowered)) if same(other, sensitivity) => lowered,
                        _ => lowering(configuration.am_max_steps, sensitivity, kept),
                    };
                    last = Some((sensitivity, lowered));
                    gain_of(level(), lowered, operator.switch.on, end)
                }
            };
            self.values[k] = (operator.phase.turns(), gain);
        }
        self.at = Some(to.sample());
    }

    /// How many samples of the stretch follow an instant.
    pub(super) const fn left(&self, from: Instant, context: &Context<'_>) -> u64 {
        if self.holds(from, context) {
            self.until - from.sample()
        } else {
            0
        }
    }

    /// Runs the voice's operators over `count` samples of the stretch from an instant,
    /// as [`Steady::run`] does over each of them: their θ and g into the bench's rows,
    /// those at the instant itself at entry 0, and where `ends` asks for it, λ at the
    /// samples' ends into its path ([`Path::frequencies`]). What the state and the stretch
    /// keep is then what the last of the samples leaves.
    pub(super) fn run_over(
        &mut self,
        state: &mut State,
        (parts, bench): (&mut Parts, &mut Bench),
        (from, count): (Instant, usize),
        ends: bool,
        context: &Context<'_>,
    ) {
        let operators = context.patch.operators.len();
        if self.at.is_none() {
            state.values(&mut self.values[..operators], from, context);
            Self::enter(state, operators);
        }
        for (k, &(turns, gain)) in self.values.iter().enumerate().take(operators) {
            bench.rows.turns.row_mut(k)[0] = turns;
            bench.rows.gains.row_mut(k)[0] = gain;
        }
        self.increments_over(state, (parts, bench), (from, count), ends, context);
        Self::phases_over(state, bench, count, operators);
        self.gains_over(state, bench, (from, count), context);
        self.ride(state, from.later(count), operators);
        for (k, value) in self.values.iter_mut().enumerate().take(operators) {
            *value = (bench.rows.turns.row(k)[count], bench.rows.gains.row(k)[count]);
        }
        state.from = from.later(count - 1);
        self.at = Some(from.later(count).sample());
    }

    /// What the state keeps from the stretch's first sample on: the operators as they
    /// are at its start, of which the phases and the increments alone then differ from a
    /// sample's start to the next.
    fn enter(state: &mut State, operators: usize) {
        state.saved[..operators].copy_from_slice(&state.operators[..operators]);
        state.saved_motion = state.motion;
    }

    /// The phases of so many operators over a run of samples by their increments, their θ
    /// into the rows from entry 1 on, and the phases at each sample's start beside them.
    fn phases_over(state: &mut State, bench: &mut Bench, count: usize, operators: usize) {
        for j in 0..count {
            let states = state.operators.iter_mut().zip(&mut state.saved);
            for (k, (operator, saved)) in states.enumerate().take(operators) {
                (saved.phase, saved.step) = (operator.phase, operator.step);
                bench.starts[k * RUN + j] = operator.phase;
                operator.step = bench.increments[k * RUN + j];
                operator.phase.advance(operator.step);
                bench.rows.turns.row_mut(k)[j + 1] = operator.phase.turns();
            }
        }
    }

    /// The operators' increments over each of a run's samples from an instant: the
    /// stretch's where the pitch holds still, and where it moves those that each
    /// sample's one piece gives, all of them at once where they go alike
    /// ([`Path::take`]), λ at the samples' ends beside them where `ends` asks for it.
    fn increments_over(
        &self,
        state: &State,
        (parts, bench): (&mut Parts, &mut Bench),
        (from, count): (Instant, usize),
        ends: bool,
        context: &Context<'_>,
    ) {
        let Bench { path, increments, .. } = bench;
        let rate = context.configuration.sample_rate;
        let operators = context.patch.operators.iter().zip(&self.constants);
        let rows = increments.as_chunks_mut::<RUN>().0.iter_mut();
        if !self.moves {
            for (row, &step) in rows.zip(&self.steps) {
                row[..count].fill(step);
            }
            return;
        }
        let lfo = state.lfo.as_ref().unwrap_or(context.lfo);
        let moving = signals(state.motion, state.ways(context), lfo, context, self.highest);
        if path.take(from, count, &moving, ends) {
            for (row, (compiled, &constant)) in rows.zip(operators) {
                let (ratio, fixed) = rated(compiled, rate);
                path.increments(ratio, constant, fixed, &mut row[..count]);
            }
            return;
        }
        for j in 0..count {
            pieces::sample(parts, from.later(j), &moving);
            for (k, (compiled, &constant)) in operators.clone().enumerate() {
                increments[k * RUN + j] = increment(parts, compiled, constant, rate);
            }
        }
    }

    /// The operators' increments over the sample from an instant, whose one piece gives
    /// them where the pitch moves.
    fn move_on(&mut self, state: &State, parts: &mut Parts, from: Instant, context: &Context<'_>) {
        let lfo = state.lfo.as_ref().unwrap_or(context.lfo);
        let moving = signals(state.motion, state.ways(context), lfo, context, self.highest);
        pieces::sample(parts, from, &moving);
        let given = context.patch.operators.iter().zip(&self.constants);
        for (step, (compiled, &constant)) in self.steps.iter_mut().zip(given) {
            *step = increment(parts, compiled, constant, context.configuration.sample_rate);
        }
    }

    /// The operators' gains at the instants of a run of samples from an instant, into
    /// the rows from entry 1 on.
    fn gains_over(&self, state: &State, bench: &mut Bench, (from, count): (Instant, usize), context: &Context<'_>) {
        let Bench {
            rows,
            ways,
            lowered,
            sounds,
            ..
        } = bench;
        let configuration = context.configuration;
        let end = end_level(configuration.end_db);
        if let Some((key, start)) = &self.key {
            for (j, way) in ways.iter_mut().enumerate().take(count) {
                *way = key.gone(from.later(j + 1).samples_since(*start));
            }
        }
        // The sensitivity at which `lowered` holds what the LFO takes from a level.
        let mut lowered_at: Option<f64> = None;
        for (k, compiled) in context.patch.operators.iter().enumerate() {
            let even = self.operators[k];
            let gains = &mut rows.gains.row_mut(k)[1..=count];
            if let Some(gain) = even.gain {
                gains.fill(gain);
                continue;
            }
            let sensitivity = compiled.amplitude_sensitivity;
            if even.lowered.is_none() && !lowered_at.is_some_and(|last| same(last, sensitivity)) {
                for (j, lowered) in lowered.iter_mut().enumerate().take(count) {
                    let kept = self.kept(state, from.later(j + 1), context);
                    *lowered = lowering(configuration.am_max_steps, sensitivity, kept);
                }
                lowered_at = Some(sensitivity);
            }
            let operator = &state.operators[k];
            for (j, gain) in gains.iter_mut().enumerate() {
                let level = even.offset.and_then(|offset| {
                    if self.key.is_some() {
                        self.rides[k].level(&ways[j], offset)
                    } else {
                        operator.envelope.level(from.later(j + 1), offset)
                    }
                });
                let level = level.filter(|&level| level >= end);
                sounds[j] = level.is_some();
                *gain = level.map_or(0.0, |level| finite(level - even.lowered.unwrap_or(lowered[j])));
            }
            level::gains(gains);
            let factor = if operator.switch.on { 1.0 } else { 0.0 };
            for (gain, &sounds) in gains.iter_mut().zip(sounds.iter()) {
                *gain = if sounds { finite(*gain * factor) } else { 0.0 };
            }
        }
    }

    /// What the LFO and the controllers leave an operator at an instant of the stretch (MATH
    /// §7.2).
    fn kept(&self, state: &State, at: Instant, context: &Context<'_>) -> f64 {
        let (lines, start) = &self.given;
        let wave = state.lfo(context).wave(at, context.patch.lfo.wave);
        state.kept(&lines.depths_at(at.samples_since(*start)), at, wave, context)
    }

    /// The θ and g of a stage's operators at a substep's instant inside a sample of the
    /// last run from an instant, in the stage's order, as [`State::within_of`] gives
    /// them, `starts` the phases at the samples' starts that the run left: each phase
    /// from the sample's start by its increment over the part of the sample up to there,
    /// which is every sample's where the pitch holds still, and each gain from its level
    /// there.
    pub(super) fn within(
        &mut self,
        state: &State,
        (parts, starts): (&mut Parts, &[Phase]),
        (from, substep): (Instant, Substep),
        order: &[usize],
        out: &mut [(f64, f64)],
        context: &Context<'_>,
    ) {
        let configuration = context.configuration;
        let start = from.later(substep.sample - 1);
        let samples = |index: u64| count_f64(index) / count_f64(substep.count);
        let room = self.strides.len() / self.strided.len().max(1);
        let place = |k: usize, index: u64| k * room + usize::try_from(index).unwrap_or(0);
        if self.moves || order.iter().any(|&k| self.strided[k] != substep.count) {
            let lfo = state.lfo.as_ref().unwrap_or(context.lfo);
            let moving = signals(state.motion, state.ways(context), lfo, context, self.highest);
            let taken = if self.moves {
                substep.index..=substep.index
            } else {
                1..=substep.count - 1
            };
            for index in taken {
                pieces::span(parts, start, samples(index), &moving);
                for &k in order {
                    let compiled = &context.patch.operators[k];
                    self.strides[place(k, index)] =
                        increment(parts, compiled, self.constants[k], configuration.sample_rate);
                }
            }
            for &k in order {
                self.strided[k] = substep.count;
            }
        }
        let at = start.after(samples(substep.index)).unwrap_or(start);
        for (&k, slot) in order.iter().zip(out) {
            let even = self.operators[k];
            let mut phase = starts[k * RUN + substep.sample - 1];
            phase.advance(self.strides[place(k, substep.index)]);
            let gain = even.gain.unwrap_or_else(|| {
                let lowered = even.lowered.unwrap_or_else(|| {
                    let sensitivity = context.patch.operators[k].amplitude_sensitivity;
                    lowering(configuration.am_max_steps, sensitivity, self.kept(state, at, context))
                });
                let operator = &state.operators[k];
                let level = even.offset.and_then(|offset| match &self.key {
                    Some((key, start)) => self.rides[k].level(&key.gone(at.samples_since(*start)), offset),
                    None => operator.envelope.level(at, offset),
                });
                gain_of(level, lowered, operator.switch.on, end_level(configuration.end_db))
            });
            *slot = (phase.turns(), gain);
        }
    }
}

/// An operator's gain at its level lowered so (MATH §3.4, §7.2, §8.5), 0 where it is
/// silent, switched off or below the end level.
fn gain_of(level: Option<f64>, lowered: f64, on: bool, end: f64) -> f64 {
    match level {
        Some(level) if level >= end => finite(gain(finite(level - lowered)) * if on { 1.0 } else { 0.0 }),
        _ => 0.0,
    }
}

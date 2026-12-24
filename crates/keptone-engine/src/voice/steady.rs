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
//! by, within the same bounds.
//!
//! The first such sample is found once, early where a rounding could decide: a
//! sample walked without need costs its walk, and one that was not walked where a
//! law had its corner would lose it.

use keptone_math::MinMax;

use super::{Context, State, filled, glide, increment, rates_keys, signals};
use crate::binary64::{finite, floor_count, same};
use crate::configuration::ScalingKey;
use crate::control::{kept, lowering, meeting_fade, modulation, trembles};
use crate::eg::end_level;
use crate::level::gain;
use crate::pieces::{self, Keys, Parts, reaching, until_split};
use crate::time::Instant;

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
    /// The constant part of each operator's pitch (MATH §2.2–§2.4), by its index,
    /// and the highest of them.
    constants: Vec<f64>,
    highest: f64,
    /// Each operator's increment over the stretch's first sample, and over each of
    /// them where the pitch holds still, by its index.
    steps: Vec<f64>,
    /// How each operator's gain follows, by its index.
    operators: Vec<Even>,
    /// The sample at whose instant `values` are the operators' θ and g, none
    /// before the first of the stretch.
    at: Option<u64>,
    /// Their θ and g there.
    values: Vec<(f64, f64)>,
}

impl Steady {
    /// Room for a voice of so many operators, or none where the memory cannot be
    /// had.
    pub(super) fn new(operators: usize) -> Option<Self> {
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
            constants: filled(operators, 0.0)?,
            steps: filled(operators, 0.0)?,
            highest: 0.0,
            operators: filled(operators, even)?,
            at: None,
            values: filled(operators, (0.0, 0.0))?,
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

    /// As [`Steady::new`] gives it, but for its rooms, which a stretch writes before
    /// it reads them.
    pub(super) const fn reset(&mut self) {
        self.forbidden = false;
        self.until = 0;
        self.changes = 0;
        self.moves = false;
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
    /// the sample after it, into `parts` and `keys`, which hold the sample's before:
    /// the rates' key holding still, every envelope at its speed; no scaling key that
    /// moves with the pitch; and no ramp of an offset or a switch under way. The
    /// stretch lasts until the first sample in which the walk splits, though what
    /// splits it may move nothing, as the LFO's turns do at a depth of 0; in which the
    /// tremolo's depth meets the room that
    /// the EG bias leaves it (MATH §7.2); or in which an envelope's segment may end or
    /// its level meet a corner.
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
        if keys.still().is_none() {
            return;
        }
        let (patch, configuration) = (context.patch, context.configuration);
        let (motion, lfo) = (state.motion, state.lfo(context));
        let moving = signals(motion, lfo, context, state.highest(context));
        rates_keys(keys, (state.transposed, state.scaling), at, 1.0, &moving, context);
        let Some(key) = keys.still() else {
            return;
        };
        pieces::sample(parts, at, &moving);
        let moves = !parts.still();
        if moves && configuration.scaling_key == ScalingKey::Pitch {
            return;
        }
        let (tremolo, controllers) = (patch.lfo.amplitude_depth, context.amplitude_controllers);
        let trembles = trembles(tremolo, controllers, context.bias);
        let split = until_split(at, &moving);
        let corner = meeting_fade(tremolo, controllers, context.bias).and_then(|fade| reaching(lfo, at, fade));
        let split = split.at_most(corner.unwrap_or(f64::INFINITY));
        let mut until = at.sample().saturating_add(floor_count(split - 1.0));
        let (glide, end) = (glide(context), end_level(configuration.end_db));
        // Without a depth the wave has no part in what an operator keeps.
        let still = kept(context.bias, modulation(tremolo, 0.0, controllers), 0.0);
        for (k, compiled) in patch.operators.iter().enumerate() {
            let (Some(operator), Some(even)) = (state.operators.get(k), self.operators.get_mut(k)) else {
                return;
            };
            // A switch's ramp is over where its end lies no later, whatever its factor has
            // rounded to: its end is found with the sample that holds it (MATH §10.10).
            if operator.ramp.is_some_and(|ramp| !ramp.over(at, glide))
                || operator.switch.end(glide).is_some_and(|end| end > at)
                || !operator.envelope.runs_at(key)
            {
                return;
            }
            let offset = match configuration.scaling_key {
                ScalingKey::Pitch => state.offset_at(k, at, motion, context),
                ScalingKey::Key | ScalingKey::OnsetPitch => operator.offset,
            };
            let sensitivity = compiled.amplitude_sensitivity;
            let lowered = (!trembles || finite(configuration.am_max_steps / 8.0 * sensitivity) == 0.0)
                .then(|| lowering(configuration.am_max_steps, sensitivity, still));
            until = until.min(operator.envelope.even_until(at, offset.map(|offset| (offset, end))));
            *even = Even {
                offset,
                lowered,
                gain: None,
            };
            if let Some(lowered) = lowered
                && operator.envelope.holds_still(at)
            {
                even.gain = Some(Self::gain(k, *even, lowered, state, at, end));
            }
        }
        if until <= at.sample() {
            return;
        }
        self.until = until;
        self.changes = context.changes;
        self.moves = moves;
        self.highest = moving.highest;
        for (k, compiled) in patch.operators.iter().enumerate() {
            let constant = state.constant(k, context);
            self.constants[k] = constant;
            self.steps[k] = increment(parts, compiled, constant, configuration.sample_rate);
        }
    }

    /// An operator's gain at an instant, its level lowered so (MATH §3.4, §7.2,
    /// §8.5), as `State::gain_of` gives it.
    fn gain(k: usize, even: Even, lowered: f64, state: &State, at: Instant, end: f64) -> f64 {
        let operator = &state.operators[k];
        let level = even.offset.and_then(|offset| operator.envelope.level(at, offset));
        match level {
            Some(level) if level >= end => {
                let factor = if operator.switch.on { 1.0 } else { 0.0 };
                finite(gain(finite(level - lowered)) * factor)
            }
            _ => 0.0,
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
        // What the state keeps of a sample's start: from the stretch's second sample
        // on, the phases alone differ from the sample before.
        if self.at.is_none() {
            state.saved[..count].copy_from_slice(&state.operators[..count]);
            state.saved_motion = state.motion;
            for (operator, &step) in state.operators.iter_mut().zip(&self.steps) {
                operator.step = step;
            }
        }
        state.from = from;
        if self.moves {
            let lfo = state.lfo.as_ref().unwrap_or(context.lfo);
            pieces::sample(parts, from, &signals(state.motion, lfo, context, self.highest));
            let given = patch.operators.iter().zip(&self.constants);
            for (operator, (compiled, &constant)) in state.operators.iter_mut().zip(given) {
                operator.step = increment(parts, compiled, constant, configuration.sample_rate);
            }
        }
        for (operator, saved) in state.operators.iter_mut().zip(&mut state.saved).take(count) {
            saved.phase = operator.phase;
            operator.phase.advance(operator.step);
        }
        let end = end_level(configuration.end_db);
        // What the LFO leaves an operator there, once for all of them, and what
        // that takes from a level at a sensitivity, once for those that have the
        // sensitivity of the one before.
        let mut trembling = None;
        let mut last: Option<(f64, f64)> = None;
        for (k, compiled) in patch.operators.iter().enumerate() {
            let even = self.operators[k];
            let gain = match (even.gain, even.lowered) {
                (Some(gain), _) => gain,
                (None, Some(lowered)) => Self::gain(k, even, lowered, state, to, end),
                (None, None) => {
                    let kept = *trembling.get_or_insert_with(|| {
                        let lfo = state.lfo(context);
                        let depth = modulation(patch.lfo.amplitude_depth, lfo.fade(to), context.amplitude_controllers);
                        kept(context.bias, depth, lfo.wave(to, patch.lfo.wave))
                    });
                    let sensitivity = compiled.amplitude_sensitivity;
                    let lowered = match last {
                        Some((other, lowered)) if same(other, sensitivity) => lowered,
                        _ => lowering(configuration.am_max_steps, sensitivity, kept),
                    };
                    last = Some((sensitivity, lowered));
                    Self::gain(k, even, lowered, state, to, end)
                }
            };
            self.values[k] = (state.operators[k].phase.turns(), gain);
        }
        self.at = Some(to.sample());
    }
}

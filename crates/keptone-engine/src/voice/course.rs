// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A voice over time (docs/MATH.md §11.3): from one place in a quantum to another it is cut into
//! stretches in which none of its laws changes its form, and over each of them its operators'
//! phases and gains, what its loops feed back and what scales its output are power series in
//! time (§12.10), from which its graph gives its output at the nodes of panels (§11.2).
//!
//! A law that changes its form at an instant that is known, where a segment, a line or a cell of
//! the LFO ends, ends a stretch there. One whose form depends on something that moves, as the
//! envelopes' speeds do on the pitch, keeps its form as long as that stays in one cell of the law:
//! the series of what moves tells where it first leaves the cell, and the stretch ends there.

use core::ops::ControlFlow;
use std::f64::consts::LOG2_E;

use keptone_math::panel::Eight;
use keptone_math::room::filled;
use keptone_math::series::Series;
use keptone_math::{MinMax, exp2};
use keptone_model::voice::Mode;

use crate::binary64::finite;
use crate::configuration::{AlgorithmScope, Modulation, RateKey, ScalingKey};
use crate::control::{Limited, SATURATION, amplitude_sensitivity, pitch_sensitivity, trembles};
use crate::eg::envelope::{Arrived, Going, Stage};
use crate::eg::{END, PER_HALVING};
use crate::graph::evaluation::Plan;
use crate::graph::evaluation::flow::Waiting;
use crate::graph::evaluation::panels::{
    Feeding, Hint, Loops, Nodes, Panel, Ring, Signal, Stretch, Turns, Weight, is_nothing,
};
use crate::level::FULL_SCALE;
use crate::loop_gain::{self, LoopGain};
use crate::numbers::{Slopes, operator as of, voice as own};
use crate::peg::PitchEnvelope;
use crate::pitch::frequency;
use crate::portamento::Portamento;
use crate::positions::Way;
use crate::time::{Instant, Quantum};

use super::chase::{self, Chase, Chased, Level};
use super::laws::{self, Given};
use super::span::{Shorter, Span, Twice};
use super::{Context, Scale, State, glide, offset_of, retimed};

/// The halvings of a stretch that count for nothing; each more takes one of the panels that a
/// voice has for its quantum.
const HALVINGS: u32 = 8;

/// The octaves beyond which a pitch is out of reach.
const FURTHEST: f64 = 1023.0;

/// What a series of a phase or an exponent may leave out: 2⁻⁵⁶ of a turn or of an octave.
const REST: f64 = f64::from_bits((1023 - 56) << 52);

/// What one of a gain may leave out, of its size: 2⁻⁵⁴.
const GAIN_REST: f64 = f64::from_bits((1023 - 54) << 52);

/// T less that of a gain of 1, 3584 steps, of which 256 are an octave of the gain (MATH §3.4).
const UNITY: f64 = FULL_SCALE - 256.0;

/// The octaves of gain below which an operator is taken as silent: binary64 holds what it gives
/// there as a subnormal number at the most.
const FAINTEST: f64 = -1000.0;

/// The octaves at which a gain is held: a graph's sums of what so loud operators give stay within
/// binary64 (MATH §0.5).
const LOUDEST: f64 = 960.0;

/// The octaves of an operator's amplitude, times samples, that a stretch may lose where its
/// tremolo takes it to nothing: 2⁻⁵⁸.
const FADED: f64 = -58.0;

/// Where a voice's laws are worked out, and what gives its output from them: one for each voice that
/// goes on beside others.
#[derive(Debug, Clone)]
pub struct Desk {
    /// The stretch whose loops wait for steps, none where no voice waits.
    under: Option<Under>,
    /// What each operator does over a stretch.
    signals: Vec<Signal>,
    /// What each edge carries by which loops close, by its place among the plan's.
    feedings: Vec<Feeding>,
    /// What every other carries.
    weights: Vec<Weight>,
    /// How much an operator's output grows at the most over a stretch with one of those that its loops feed back, in
    /// radians.
    most: Vec<f64>,
    /// How much it does over its course, where the loops' gain is worked out.
    grown: Vec<Series>,
    /// That gain.
    gain: LoopGain,
    /// How each envelope goes over it.
    went: Vec<Went>,
    /// What else moves over it.
    moving: Moving,
    /// The graph's.
    nodes: Nodes,
}

impl Desk {
    /// One for voices of so many operators before a kernel so many host samples long on either side, where one of the
    /// engine's samples holds so many of them; none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize, half: f64, division: f64) -> Option<Self> {
        Some(Self {
            under: None,
            signals: filled(operators, Signal::SILENT)?,
            feedings: filled(operators.checked_mul(operators)?, Feeding::NONE)?,
            weights: filled(operators.checked_mul(operators)?, Weight::ONE)?,
            most: filled(operators, 0.0)?,
            grown: filled(operators, Series::ZERO)?,
            gain: LoopGain::new(operators)?,
            went: filled(operators, Went::ALONG)?,
            moving: Moving::NOTHING,
            nodes: Nodes::new(operators, half, division)?,
        })
    }

    /// The flow of the voice's loops, where it waits for steps.
    pub fn waiting(&mut self) -> Option<Waiting<'_>> {
        let stretch = self
            .under
            .as_ref()?
            .stretch((&self.signals, &self.feedings, &self.weights));
        self.nodes.waiting(stretch)
    }

    /// Takes the steps for which the voice waits by themselves.
    pub fn step(&mut self) {
        if let Some(under) = &self.under {
            self.nodes
                .step(under.stretch((&self.signals, &self.feedings, &self.weights)));
        }
    }
}

/// A stretch whose laws are worked out.
#[derive(Debug, Clone, Copy)]
struct Under {
    /// Where it lies.
    span: Span,
    /// What scales the output over it.
    loudness: Series,
    /// The lag of what a loop feeds back late, in samples.
    lag: f64,
}

impl Under {
    /// The same as its graph has it.
    fn stretch<'a>(&self, (signals, feedings, weights): (&'a [Signal], &'a [Feeding], &'a [Weight])) -> Stretch<'a> {
        Stretch {
            half: self.span.half(),
            signals,
            feedings,
            weights,
            lag: self.lag,
        }
    }
}

/// How an operator's envelope goes over a stretch.
#[derive(Debug, Clone, Copy)]
struct Went {
    /// The progress that it makes, where its speed moves or its target does.
    made: Option<f64>,
    /// How it is at the end where its target is on its way (MATH §4.7).
    arrived: Option<Arrived>,
}

impl Went {
    /// Along the piece of law that it is in, at its speed.
    const ALONG: Self = Self {
        made: None,
        arrived: None,
    };
}

/// What the operators keep of their amplitudes over a stretch (MATH §7.2).
#[expect(
    clippy::large_enum_variant,
    reason = "one is on the stack at a time, where a series is what most have"
)]
#[derive(Debug, Clone)]
enum Kept {
    /// All of them.
    All,
    /// Less by so many octaves for each operator that takes them whole.
    Octaves(Series),
    /// Nothing, where their depth goes beyond their amplitudes.
    Nothing,
    /// So little over a part of it, on their way to nothing or from there, that its octaves make
    /// no series: no more than so many.
    Near(f64),
}

impl Kept {
    /// Of what they keep, by its series, none where that is all of it.
    fn of(kept: Option<&Series>, span: &Span) -> Result<Self, Shorter> {
        let Some(kept) = kept else {
            return Ok(Self::All);
        };
        span.holds(kept, f64::MAX)?;
        let middle = kept.middle();
        let around = kept.largest(1.0) - middle.abs();
        if middle + around <= 0.0 {
            return Ok(Self::Nothing);
        }
        if middle - around <= 0.0 && !span.is_brief() {
            // The place at which it comes to nothing, or leaves that.
            let chosen = span.chosen();
            let there = kept.at(chosen);
            let some = there > 0.0 || (there == 0.0 && kept.slope_at(chosen) > 0.0);
            let (low, high) = if some {
                (0.0, f64::INFINITY)
            } else {
                (f64::NEG_INFINITY, 0.0)
            };
            if let Some(s) = kept.leaves(low, high, chosen) {
                span.before_end(s)?;
            }
            if !some {
                return Ok(Self::Nothing);
            }
        }
        Ok(match kept.log2() {
            Some(octaves) if octaves.rest() <= REST => Self::Octaves(octaves),
            _ => Self::Near(keptone_math::log2(middle + around)),
        })
    }
}

/// What moves over a stretch beside the operators' own laws.
#[derive(Debug, Clone)]
struct Moving {
    /// λ in the ratio mode and in the fixed mode, in octaves.
    pitches: [Series; 2],
    /// What the two make of an operator's frequency and of its phase where they move, of a mode that an operator
    /// has.
    bends: [Option<Bend>; 2],
    /// How far the pitch of the note's key lies from where it is at the start, in octaves, where
    /// the key or A4 moves.
    rise: Option<Series>,
    /// The rates' key, where it moves.
    rates: Option<Series>,
    /// The scaling key, where it moves.
    scaling: Option<Series>,
    /// What the operators keep of their amplitudes.
    kept: Kept,
    /// Where the pitch envelope has come to at the stretch's end, where its target or its speed is on its way, and
    /// whether it has met the target.
    pitched: Option<(f64, bool)>,
    /// How far the portamento has come over it where its TIME is on its way, and whether that is its next change
    /// ([`Portamento::carry`]).
    glided: Option<(f64, bool)>,
}

impl Moving {
    /// Nothing.
    const NOTHING: Self = Self {
        pitches: [Series::ZERO; 2],
        bends: [None, None],
        rise: None,
        rates: None,
        scaling: None,
        kept: Kept::All,
        pitched: None,
        glided: None,
    };
}

/// What a pitch that moves over a stretch makes of a frequency.
#[derive(Debug, Clone)]
struct Bend {
    /// 2 to the pitch less the middle's, by which the frequency goes.
    course: Series,
    /// How the phase bends beside a steady one at the middle's pitch, in units of what that advances
    /// in half of the stretch: R(s) − R(−1), R(s) + s the course's integral.
    turns: Series,
}

impl Bend {
    /// Puts that of a pitch in its place, none where it holds still.
    fn put(pitch: &Series, span: &Span, place: &mut Option<Self>) -> Result<(), Shorter> {
        *place = None;
        span.holds(pitch, FURTHEST)?;
        if pitch.holds() {
            return Ok(());
        }
        let course = pitch.raised(-pitch.middle()).exp2();
        let whole = course.integral();
        if !(whole.rest() <= REST || span.is_least()) {
            return Err(Shorter::Half);
        }
        let rest = whole.plus(&Series::line(0.0, -1.0));
        *place = Some(Self {
            course,
            turns: rest.raised(-rest.at(-1.0)),
        });
        Ok(())
    }
}

impl Context<'_> {
    /// Whether the target of the pitch envelope or its speed there is on its way, by their index.
    fn pitches(&self, index: usize) -> bool {
        [own::PITCH_RATES, own::PITCH_LEVELS]
            .iter()
            .any(|place| self.slope(place + index) != 0.0)
    }

    /// One of the voice's own numbers over a stretch, which is so much at its start (MATH §0.8).
    fn over(&self, span: &Span, place: usize, value: f64) -> Series {
        span.line((value, self.slope(place)))
    }

    /// The factor of the edge from an operator to another over a stretch (MATH §8.4).
    fn factor(&self, span: &Span, from: usize, to: usize) -> Weight {
        let place = self.patch.operators.len() * from + to;
        let slope = self.slopes.map_or(0.0, |slopes| slopes.factors[place]);
        Weight::line(span.middled((self.patch.factors[place], slope)))
    }

    /// One of an operator's.
    fn of(&self, span: &Span, k: usize, place: usize, value: f64) -> Series {
        let slope = self.slopes.map_or(0.0, |slopes| slopes.operators[k][place]);
        span.line((value, slope))
    }
}

impl State {
    /// The scaling key of its onset, or that at an instant to which it has come under
    /// `scaling.key = pitch`.
    fn scaled_at(&self, at: Instant, context: &Context<'_>) -> f64 {
        match context.configuration.scaling_key {
            ScalingKey::Pitch => self.pitch_key(self.transposed, at, self.motion, context),
            ScalingKey::Key | ScalingKey::OnsetPitch => self.scaling,
        }
    }

    /// Takes its laws past what ends at a place or before it: the segments of its pitch envelope
    /// and of its operators', its portamento's steps and its offsets' ramps; and its envelopes to
    /// the speed of the rates' key there.
    fn pass(&mut self, quantum: Quantum, start: f64, context: &Context<'_>) {
        let at = quantum.at(start);
        let (patch, configuration) = (context.patch, context.configuration);
        self.motion.pass(quantum, start, context);
        let glide = glide(context);
        for operator in &mut self.operators {
            let over = |end| quantum.place(end) <= start;
            if operator.ramp.is_some_and(|ramp| ramp.end(glide).is_none_or(over)) {
                operator.ramp = None;
            }
        }
        let key = self.rates_key(at, self.motion, context);
        for (k, compiled) in patch.operators.iter().enumerate() {
            let offset = self.offset_at(k, at, self.motion, context).unwrap_or(super::SILENT);
            let envelope = &mut self.operators[k].envelope;
            if compiled.envelope.rate_scaling != 0.0 {
                envelope.rekey(at, key, &compiled.envelope, &configuration.envelope);
            }
            for _ in 0..super::ENDS {
                if !envelope.pass(at, &compiled.envelope, &configuration.envelope, key, || offset) {
                    break;
                }
            }
        }
    }

    /// The first of the instants after a place at which one of its laws changes its form that are
    /// known beforehand: the ends of the ways of what a player moves, the corner of its pitch
    /// envelope, the arrival or the next step of its portamento, the corners of its LFO's fade, and
    /// the ends of its operators' switches and of their offsets' ramps.
    fn known_end(&self, quantum: Quantum, (start, end): (f64, f64), context: &Context<'_>) -> f64 {
        let glide = glide(context);
        let operators = self.operators.iter().flat_map(|operator| {
            [
                operator.switch.end(glide),
                operator.ramp.and_then(|ramp| ramp.end(glide)),
            ]
        });
        // One on its way ends its stretches itself.
        let corner = Some(&self.motion.envelope).filter(|envelope| !context.pitches(envelope.index()));
        let glided = (context.slope(own::PORTAMENTO_TIME) == 0.0).then_some(&self.motion.portamento);
        let motion = [corner.and_then(PitchEnvelope::corner), glided.and_then(Portamento::end)];
        let ways = context.hands().into_iter().flat_map(|hands| {
            let ways = hands.ways;
            let all = ways.part.iter().chain(ways.own).chain([ways.bend, ways.per_note]);
            all.flat_map(Way::ends)
        });
        // A delay of the LFO that is on its way ends its stages itself as well.
        let (at, lfo) = (quantum.at(start), self.lfo(context));
        let fading = lfo.fading(at);
        let fades = [fading.rise, fading.full].into_iter().flatten();
        let fades = fades.filter(|_| lfo.delay(at, Quantum::GRAIN).1 == 0.0);
        let instants = operators.chain(motion).chain(ways).flatten().chain(lfo.ends());
        instants
            .map(|at| quantum.place(at))
            .chain(fades.map(|samples| Quantum::nearest(start + samples)))
            .filter(|&place| place > start)
            .fold(end, f64::at_most)
    }

    /// The keys that the bend and the per-note pitch add to its note over a stretch (MATH §2.4,
    /// §7.1).
    fn bent(&self, span: &Span, context: &Context<'_>) -> Result<Series, Shorter> {
        let Some(hands) = context.hands() else {
            return Ok(Series::still(self.keys(span.quantum.at(span.start), context)));
        };
        let range = context.over(span, own::BEND_RANGE, hands.function.bend_range);
        let step = context.over(span, own::BEND_STEP, hands.function.bend_step);
        Ok(laws::bend(span, &span.way(hands.ways.bend), &range, &step)?.plus(&span.way(hands.ways.per_note)))
    }

    /// What the LFO makes of its pitch over a stretch, σ(PMS)·D·ℓ in octaves (MATH §2.4), and what
    /// it and the controllers leave the operators that take them of their amplitudes (§7.2), none
    /// where that is all of it.
    fn swung(&self, span: &Span, context: &Context<'_>) -> Result<(Series, Option<Series>), Shorter> {
        let (patch, controllers) = (context.patch, context.depths);
        let moves = context.hands().is_some();
        let some = |depth: Limited| depth.value != 0.0 || depth.on_scale != 0.0;
        let sensitivity = context.over(span, own::PITCH_SENSITIVITY, patch.modulation_sensitivity);
        let pitch_depth = context.over(span, own::PITCH_DEPTH, patch.lfo.pitch_depth);
        let swings = sensitivity != Series::ZERO && (moves || pitch_depth != Series::ZERO || some(controllers.pitch));
        let tremolo = context
            .tremolo()
            .map(|depth| context.over(span, own::AMPLITUDE_DEPTH, depth))
            .filter(|depth| {
                let still = trembles(depth.middle(), controllers.amplitude, controllers.bias);
                moves || !depth.holds() || still || some(controllers.bias)
            });
        if !swings && tremolo.is_none() {
            return Ok((Series::ZERO, None));
        }
        let lfo = self.lfo(context);
        let speed = span.line(lfo.speed(span.quantum.at(span.start), span.half()));
        let taken = swings.then_some([&sensitivity, &pitch_depth]);
        span.before_steps(taken.into_iter().flatten().chain(&tremolo).chain([&speed]))?;
        let given = if let Some(hands) = context.hands() {
            let ranges = hands.function.controllers.map(|controller| controller.range);
            let ranges = core::array::from_fn(|j| context.over(span, own::RANGES + j, ranges[j]));
            Given::over(span, &hands, &ranges)?
        } else {
            Given::still(context.depths)
        };
        let fade = laws::fade(span, lfo)?;
        let wave = laws::wave(span, lfo, patch.lfo.wave)?;
        let depth = |depth: &Series, controllers: &Twice| {
            let own = laws::depth(span, depth)?;
            let own = if let Some(fade) = &fade { own.times(fade) } else { own };
            laws::saturated(span, &own.plus(controllers))
        };
        let swung = if swings {
            let depth = depth(&pitch_depth, &given.pitch)?.value();
            let octaves = laws::sensitivity(span, &sensitivity, (7.0, pitch_sensitivity))?;
            depth.times(&octaves).times(&wave)
        } else {
            Series::ZERO
        };
        let Some(tremolo) = tremolo else {
            return Ok((swung, None));
        };
        let depth = depth(&tremolo, &given.amplitude)?;
        // The room that the bias leaves, or the depth's own limit where that is less.
        let room = Series::still(SATURATION).less(&given.bias.on_scale);
        let within = span.is_below(&depth.on_scale.less(&room), 0.0)?;
        let held = if within { depth.on_scale } else { room }.plus(&depth.beyond);
        // 1 − b − m(1 − ℓ)/2.
        let fallen = wave.scaled(-0.5).raised(0.5).times(&held);
        let left = given.bias.value().plus(&fallen).scaled(-1.0).raised(1.0);
        Ok((swung, Some(left)))
    }

    /// What its portamento adds over a stretch: octaves, or the keys through which it takes the
    /// note under `tuning.modulation = keys` (MATH §7.3); and how far it comes where its TIME is on
    /// its way ([`Moving::glided`]).
    fn glided(
        &self,
        through: bool,
        span: &Span,
        context: &Context<'_>,
    ) -> Result<(Series, Option<(f64, bool)>), Shorter> {
        let (at, place, portamento) = (
            span.quantum.at(span.start),
            self.place(context),
            &self.motion.portamento,
        );
        let glide = if through {
            (portamento.reached(at, place), 3.0)
        } else {
            (portamento.octaves(at, place), 0.25)
        };
        if context.slope(own::PORTAMENTO_TIME) == 0.0 {
            return Ok(match portamento {
                Portamento::Still => (Series::ZERO, None),
                Portamento::Glide(moving) => (laws::glide(span, (glide.0, glide.1, moving.rate())), None),
                Portamento::Glissando(_) => (Series::still(glide.0), None),
            });
        }
        // How many keys a glissando goes before its key changes next, 0 for a glide that is under
        // way, and none where nothing is left of either, whatever TIME does.
        let left = match portamento {
            Portamento::Glissando(glissando) => glissando.left(at),
            Portamento::Glide(_) if glide.0 != 0.0 => Some(0.0),
            Portamento::Glide(_) | Portamento::Still => None,
        };
        let Some(left) = left else {
            return Ok((Series::still(glide.0), None));
        };
        let time = context.over(span, own::PORTAMENTO_TIME, context.patch.function.portamento_time);
        let Some(speed) = laws::portamento_speed(span, &time)? else {
            // At a TIME of 0 there is no glide, and what was left of one is over.
            return Ok((Series::ZERO, Some((0.0, true))));
        };
        // What so many times ∫κ dt comes to from the stretch's start, and whether it has come to a
        // number at its end, but for the rounding of that place.
        let progress = |times: f64| {
            let whole = speed
                .scaled(times * span.half() / context.configuration.sample_rate)
                .integral();
            whole.raised(-whole.at(-1.0))
        };
        let near = |series: &Series| (series.slope_at(1.0) / span.half() * Quantum::GRAIN).abs();
        if matches!(portamento, Portamento::Glissando(_)) {
            let made = progress(36.0);
            let short = span.is_below(&made, left)?;
            if !short && !span.is_brief() {
                // Its key changes where the stretch starts.
                return Err(Shorter::To(span.start));
            }
            let changes = !short || made.at(1.0) + near(&made) >= left;
            return Ok((Series::still(glide.0), Some((made.at(1.0), changes))));
        }
        let made = progress(4.0);
        let beyond = glide.1.copysign(glide.0);
        let going = made.scaled(-LOG2_E).exp2().scaled(glide.0 + beyond).raised(-beyond);
        let distance = going.scaled(1.0_f64.copysign(glide.0));
        let over = span.is_below(&distance, 0.0)?;
        let arrives = over || distance.at(1.0) <= near(&distance);
        Ok((if over { Series::ZERO } else { going }, Some((made.at(1.0), arrives))))
    }

    /// Works out what moves over a stretch, where that is kept.
    fn moves(&self, span: &Span, context: &Context<'_>, moving: &mut Moving) -> Result<(), Shorter> {
        let configuration = context.configuration;
        let place = self.place(context);
        let keys = self.bent(span, context)?;
        let (swung, kept) = self.swung(span, context)?;
        moving.kept = Kept::of(kept.as_ref(), span)?;
        let (level, pitched) = self.pitch_envelope(span, context)?;
        // The note's key after transposition, where that moves, how far A4 goes, and the pitch of
        // the key in a tuning of Scala's files where either moves.
        let key = self.shifting(span, context)?;
        let a4 = if context.slope(own::A4) == 0.0 {
            Series::ZERO
        } else {
            let share = context.slope(own::A4) / context.tuning.a4_hz();
            span.line((1.0, share)).log2().ok_or(Shorter::Half)?
        };
        let there = |key: &Series| laws::tuned(span, (context.tuning, &a4), key);
        let either = key.is_some() || !a4.holds();
        let at_key = key.unwrap_or_else(|| Series::still(place.key()));
        let tuned = if either && place.tuning().is_some() {
            Some(there(&at_key)?)
        } else {
            None
        };
        // How far the bend and the per-note pitch take the note, how far they and the portamento
        // do, and how far the portamento alone does.
        let tuned_by_keys = place.tuning().filter(|_| configuration.modulation == Modulation::Keys);
        let (glided, gone) = self.glided(tuned_by_keys.is_some(), span, context)?;
        let (slid, moved, glided) = if let Some(tuning) = tuned_by_keys {
            let from = tuned.unwrap_or_else(|| Series::still(tuning.pitch(place.key())));
            let octaves = |keys: &Series| Ok(there(&keys.plus(&at_key))?.less(&from));
            let slid = octaves(&keys)?;
            if glided == Series::ZERO {
                (slid, slid, Series::ZERO)
            } else {
                (slid, octaves(&keys.plus(&glided))?, octaves(&glided)?)
            }
        } else {
            let slid = keys.scaled(1.0 / 12.0);
            (slid, slid.plus(&glided), glided)
        };
        let ratio = level.plus(&moved).plus(&swung);
        let fixed = slid.plus(&swung);
        // How far the pitch of its key lies from where it is at the start, how far it does from the
        // reference key's, and the key of 12-TET's scale at the key's pitch and so many octaves.
        let (rise, apart) = if !either {
            (None, None)
        } else if let (Some(tuning), Some(tuned)) = (place.tuning(), tuned) {
            let rise = tuned.raised(-tuning.pitch(place.key()));
            let leaning = a4.scaled(tuning.leans(tuning.reference()));
            (Some(rise), Some(rise.less(&leaning)))
        } else {
            let shifted = key.map(|key| key.raised(-place.key()).scaled(1.0 / 12.0));
            (Some(shifted.map_or(a4, |shifted| shifted.plus(&a4))), shifted)
        };
        let measured = |octaves: &Series| {
            let octaves = apart.map_or(*octaves, |apart| octaves.plus(&apart));
            octaves.scaled(12.0).raised(place.measured())
        };
        let going = |key: Series| (!key.holds()).then_some(key);
        let scaling = match configuration.scaling_key {
            ScalingKey::Pitch => going(measured(&ratio)),
            ScalingKey::Key => key.map(|key| key.raised(self.scaling - self.transposed)),
            // As the tuning is there, which moves no scaling of an onset.
            ScalingKey::OnsetPitch => match (&key, place.tuning()) {
                (Some(key), Some(tuning)) => {
                    let own = tuned_by_keys.map_or(0.0, |_| self.own);
                    let there = laws::tuned(span, (tuning, &Series::ZERO), &key.raised(own))?;
                    let away = there.raised(-tuning.pitch(place.key() + own));
                    Some(away.scaled(12.0).raised(self.scaling))
                }
                (key, _) => key.map(|key| key.raised(self.scaling - place.key())),
            },
        };
        let rates = match configuration.rate_key {
            RateKey::Frequency if level.holds() && glided.holds() && apart.is_none_or(|apart| apart.holds()) => None,
            RateKey::Frequency => going(measured(&level.plus(&glided))),
            RateKey::Level => scaling,
        };
        for (mode, pitch, bend) in [(Mode::Ratio, &ratio, 0), (Mode::Fixed, &fixed, 1)] {
            if context.patch.operators.iter().any(|operator| operator.mode == mode) {
                Bend::put(pitch, span, &mut moving.bends[bend])?;
            }
        }
        moving.pitches = [ratio, fixed];
        (moving.rise, moving.rates, moving.scaling) = (rise, rates, scaling);
        (moving.pitched, moving.glided) = (pitched, gone);
        Ok(())
    }

    /// The level of its pitch envelope over a stretch (MATH §5), and where it comes to where its
    /// target or its speed is on its way.
    fn pitch_envelope(&self, span: &Span, context: &Context<'_>) -> Result<(Series, Option<(f64, bool)>), Shorter> {
        let envelope = &self.motion.envelope;
        let (at, index) = (span.quantum.at(span.start), envelope.index());
        if !context.pitches(index) {
            let turn = envelope.corner().map(|corner| span.quantum.place(corner));
            let rises = if turn.is_none_or(|turn| turn > span.start) {
                envelope.slope()
            } else {
                0.0
            };
            return Ok((span.line((envelope.level(at), rises)), None));
        }
        let parameters = &context.patch.pitch_envelope;
        let level = context.over(span, own::PITCH_LEVELS + index, parameters.levels[index]);
        let rate = context.over(span, own::PITCH_RATES + index, parameters.rates[index]);
        let pace = laws::pitch_speed(span, &rate)?.scaled(span.half() / context.configuration.sample_rate);
        let whole = pace.integral();
        let made = whole.raised(-whole.at(-1.0));
        span.holds(&made, FURTHEST)?;
        let (level, met) = chase::pitched(
            span,
            envelope.level(at),
            &laws::pitch_goal(span, &level)?,
            (&made, &pace),
        )?;
        Ok((level, Some((level.at(1.0), met))))
    }

    /// The key of its note after its transposition and its part's note shift over a stretch, none
    /// where that holds still (MATH §2.1, §0.8).
    fn shifting(&self, span: &Span, context: &Context<'_>) -> Result<Option<Series>, Shorter> {
        let transpose = context.over(span, own::TRANSPOSE, context.patch.transpose);
        let shift = context.over(span, own::NOTE_SHIFT, context.note_shift);
        let Some(note) = self.note.filter(|_| !(transpose.holds() && shift.holds())) else {
            return Ok(None);
        };
        let scale = (context.configuration.transpose_octave, context.tuning.period());
        laws::transposed(span, note.key, [&transpose, &shift], scale).map(Some)
    }

    /// An operator's own pitch over a stretch (MATH §2.2, §2.3), beside what moves the voice's, and
    /// its ratio, none where neither moves.
    fn own_pitch(
        &self,
        k: usize,
        moving: &Moving,
        span: &Span,
        context: &Context<'_>,
    ) -> Result<Option<(Series, Series)>, Shorter> {
        let Some(slopes) = context.slopes else {
            return Ok(None);
        };
        let operator = &context.patch.operators[k];
        let moves = slopes.moves(k, of::COARSE..=of::DETUNE);
        let tuned = operator.mode == Mode::Ratio && (slopes.voice[own::MASTER_TUNE] != 0.0 || moving.rise.is_some());
        if !(moves || tuned) {
            return Ok(None);
        }
        let of = |place, value| context.of(span, k, place, value);
        let [coarse, fine] = [(of::COARSE, operator.coarse), (of::FINE, operator.fine)].map(|(n, value)| of(n, value));
        let detune = of(of::DETUNE, operator.detune);
        if operator.mode == Mode::Fixed {
            let pitch = laws::fixed_pitch(span, [&coarse, &fine, &detune], context.configuration.fixed_detune)?;
            return Ok(Some((pitch, Series::still(1.0))));
        }
        let tune = context.over(span, own::MASTER_TUNE, context.master_tune);
        let key = Series::still(context.tuning.pitch(self.transposed));
        let key = moving.rise.map_or(key, |rise| key.plus(&rise));
        let pitch = key.plus(&laws::detune(&detune, &key)).plus(&tune);
        Ok(Some((pitch, laws::ratio(span, &coarse, &fine)?)))
    }

    /// An operator's phase over a stretch.
    fn turns(&self, k: usize, moving: &Moving, span: &Span, context: &Context<'_>) -> Result<Turns, Shorter> {
        let operator = &context.patch.operators[k];
        let rate = context.configuration.sample_rate;
        let (ratio, fixed) = super::rated(operator, rate);
        let start = self.operators[k].phase;
        let (moved, common) = (&moving.pitches[usize::from(fixed)], &moving.bends[usize::from(fixed)]);
        let Some((own, ratio)) = self.own_pitch(k, moving, span, context)? else {
            let speed = frequency(ratio, finite(self.constant(k, context) + moved.middle()));
            let bend = common.as_ref();
            return Ok(Turns {
                start,
                speed: (speed, 0.0),
                bend: bend.map_or(Series::ZERO, |bend| bend.turns.scaled(speed * span.half())),
            });
        };
        let pitch = own.plus(moved);
        span.holds(&pitch, FURTHEST)?;
        span.holds(&ratio, f64::MAX)?;
        // Its frequency by that at the middle's pitch and a ratio of 1.
        let unit = frequency(1.0 / rate, pitch.middle());
        let own = own.raised(-own.middle()).exp2().times(&ratio);
        let course = common.as_ref().map_or(own, |bend| bend.course.times(&own));
        let whole = course.integral();
        if !(whole.rest() <= REST * ratio.largest(1.0) || span.is_least()) {
            return Err(Shorter::Half);
        }
        let bend = whole.plus(&Series::line(0.0, -course.middle()));
        Ok(Turns {
            start,
            speed: (unit * course.middle(), 0.0),
            bend: bend.raised(-bend.at(-1.0)).scaled(unit * span.half()),
        })
    }

    /// An operator's envelope over a stretch: its own part of the level in octaves of gain less
    /// [`UNITY`] and what the gain is multiplied by beside, none where it is silent; and how it
    /// goes.
    fn envelope(
        &self,
        k: usize,
        moving: &Moving,
        span: &Span,
        context: &Context<'_>,
    ) -> Result<(Level, Went), Shorter> {
        let (parameters, settings) = (&context.patch.operators[k].envelope, &context.configuration.envelope);
        let envelope = &self.operators[k].envelope;
        let (at, index) = (span.quantum.at(span.start), envelope.index());
        let (going, from, next) = envelope.going(at);
        let octaves = |level: Series| level.raised(-UNITY).scaled(1.0 / 256.0);
        let still = |level: Option<f64>| level.map(|level| (octaves(Series::still(level)), None));
        let targets = context.moves(k, of::LEVELS + index);
        if let (Going::Still(level), None, false) = (going, next, targets) {
            return Ok((still(level), Went::ALONG));
        }
        let half = span.half();
        // Its speed, where that moves: by its rate and its rate scaling, or by the rates' key.
        let paced = context.moves(k, of::RATES + index) || context.moves(k, of::RATE_SCALING);
        let of = |place, value| context.of(span, k, place, value);
        let scaling = of(of::RATE_SCALING, parameters.rate_scaling);
        let key = moving.rates.filter(|_| scaling != Series::ZERO);
        let (progress, pace, made) = if paced || key.is_some() {
            let key = key.unwrap_or_else(|| Series::still(self.rates_key(at, self.motion, context)));
            let rate = laws::rate(span, &of(of::RATES + index, parameters.rates[index]), &scaling, &key)?;
            let speed = laws::speed(span, &rate, (settings.clock_hz, settings.rate_law))?;
            let pace = speed.scaled(half / settings.sample_rate);
            let whole = pace.integral();
            span.holds(&whole, f64::MAX)?;
            if !(whole.rest() <= REST * whole.largest(1.0).at_least(1.0) || span.is_least()) {
                return Err(Shorter::Half);
            }
            let before = whole.at(-1.0);
            (whole.raised(from - before), pace, Some(whole.at(1.0) - before))
        } else {
            let step = envelope.step();
            let progress = Series::line(step.mul_add(half, from), step * half);
            (progress, Series::still(step * half), None)
        };
        if targets {
            let made = progress.raised(-from);
            let chase = Chase {
                span,
                from: envelope.whereabouts(at, settings),
                goal: laws::goal(span, &of(of::LEVELS + index, parameters.levels[index]))?,
                made: &made,
                pace: &pace,
            };
            let Chased { level, end } = chase.over()?;
            let went = Went {
                made: Some(made.at(1.0)),
                arrived: Some(end),
            };
            return Ok((level.map(|(level, factor)| (octaves(level), factor)), went));
        }
        // A released note's level falls out of reach.
        let next = self
            .silence(k, going, moving, context)
            .filter(|&goal| goal > from)
            .map_or(next, |goal| Some(next.map_or(goal, |next| next.at_most(goal))));
        // Up to where its law changes its form, which the pace takes it to if it goes on so.
        if let Some(goal) = next
            && progress.at(1.0) > goal
            && !span.is_least()
        {
            let s = if progress.terms().len() <= 2 {
                (goal - progress.middle()) / progress.slope_at(0.0)
            } else {
                progress.leaves(f64::NEG_INFINITY, goal, -1.0).unwrap_or(1.0)
            };
            span.before_end(s)?;
        }
        let level = match going {
            Going::Still(level) => still(level),
            Going::Line { level, up } => {
                let sign = if up { 1.0 } else { -1.0 };
                Some((octaves(progress.scaled(sign).raised(level)), None))
            }
            Going::Curve { top, distance } => {
                let falling = progress.scaled(-PER_HALVING).exp2();
                Some((octaves(falling.scaled(-distance).raised(top)), None))
            }
        };
        Ok((level, Went { made, arrived: None }))
    }

    /// The progress at which a released operator's level falls to [`END`]'s, none where it does not
    /// fall or something moves its offset.
    fn silence(&self, k: usize, going: Going, moving: &Moving, context: &Context<'_>) -> Option<f64> {
        let Going::Line { level, up: false } = going else {
            return None;
        };
        let operator = &self.operators[k];
        let released = matches!(operator.envelope.stage(), Stage::Segment(3) | Stage::Resting);
        let places = of::OUTPUT_LEVEL..=of::VELOCITY_SENSITIVITY;
        let moves = context.slopes.is_some_and(|slopes| slopes.moves(k, places));
        if self.held || !released || moves || moving.scaling.is_some() || operator.ramp.is_some() {
            return None;
        }
        let offset = if context.configuration.scaling_key == ScalingKey::Pitch {
            let key = self.pitch_key(self.transposed, Instant::at(0), self.motion, context);
            offset_of(&context.patch.operators[k], key, self.note?.velocity)?
        } else {
            operator.offset?
        };
        Some(level + offset - END)
    }

    /// Whether a released operator's level lies at [`END`]'s at an instant or below it, or it is
    /// silent.
    pub(super) fn falls_silent(&self, k: usize, at: Instant, context: &Context<'_>) -> bool {
        // What the level rounds by there, some 10⁻⁹ steps at the most.
        let near = 1e-9 + self.operators[k].envelope.step() * Quantum::GRAIN;
        let level = self.level(k, &self.operators[k], at, self.motion, context);
        level.is_none_or(|level| level <= END + near)
    }

    /// An operator's offset over a stretch in octaves of gain, with the ramp of a change of it
    /// (MATH §3.2, §4.7), and what its gain is multiplied by beside, none where it is silent.
    fn offset(
        &self,
        k: usize,
        moving: &Moving,
        span: &Span,
        context: &Context<'_>,
    ) -> Result<Option<(Series, Option<Series>)>, Shorter> {
        let at = span.quantum.at(span.start);
        let places = of::OUTPUT_LEVEL..=of::VELOCITY_SENSITIVITY;
        let moves = context.slopes.is_some_and(|slopes| slopes.moves(k, places));
        let law = match self.note {
            Some(note) if moves || moving.scaling.is_some() => {
                let operator = &context.patch.operators[k];
                let of = |place, value| context.of(span, k, place, value);
                let law = laws::Offset {
                    output_level: of(of::OUTPUT_LEVEL, operator.output_level),
                    break_point: of(of::BREAK_POINT, operator.break_point),
                    sides: [
                        (operator.left.curve, of(of::LEFT_DEPTH, operator.left.depth)),
                        (operator.right.curve, of(of::RIGHT_DEPTH, operator.right.depth)),
                    ],
                    sensitivity: of(of::VELOCITY_SENSITIVITY, operator.velocity_sensitivity),
                    velocity: note.velocity,
                };
                law.along(
                    &moving.scaling.unwrap_or(Series::still(self.scaled_at(at, context))),
                    span,
                )?
            }
            _ => self
                .offset_law(k, at, self.motion, context)
                .map(|law| (Series::still(law), None)),
        };
        let Some(ramp) = self.operators[k].ramp else {
            return Ok(law.map(|(law, level)| (law.scaled(1.0 / 256.0), level)));
        };
        // O less (1 − r) times the change's difference, r a line.
        let glide = glide(context);
        let left = span.line((1.0 - ramp.progress(at, glide), -1.0 / glide));
        let target = ramp.silent.map(|silent| (Series::still(silent), None)).or(law);
        Ok(target.map(|(target, level)| (target.plus(&left.scaled(-ramp.difference)).scaled(1.0 / 256.0), level)))
    }

    /// An operator's gain over a stretch where its envelope moves it along a line in the level that does
    /// not end there, or not at all: a power of 2, times what the amplitude modulation leaves, which is
    /// `left` for the next operators that take as much of that. Whether it is that: not where anything else has a
    /// part in it, or where a power of 2 is not near enough.
    fn plain_gain(
        &self,
        k: usize,
        (moving, span): (&Moving, &Span),
        context: &Context<'_>,
        left: &mut Option<(f64, Series)>,
        gain: &mut Series,
    ) -> bool {
        let (operator, compiled) = (&self.operators[k], &context.patch.operators[k]);
        let at = span.quantum.at(span.start);
        let places = of::RATES..=of::AMPLITUDE_SENSITIVITY;
        let moves = context.slopes.is_some_and(|slopes| slopes.moves(k, places)) || moving.scaling.is_some();
        let (factor, slope) = operator.switch.line(at, glide(context), span.half());
        if moves || slope != 0.0 || operator.ramp.is_some() {
            return false;
        }
        let share = taken(compiled.amplitude_sensitivity, context);
        let left = match &moving.kept {
            Kept::All => None,
            _ if share == 0.0 => None,
            Kept::Octaves(kept) if share > 0.0 => {
                if left.as_ref().is_none_or(|(own, _)| own.to_bits() != share.to_bits()) {
                    *left = Some((share, kept.scaled(share).exp2()));
                }
                left.as_ref().map(|(_, left)| left)
            }
            _ => return false,
        };
        let (going, from, next) = operator.envelope.going(at);
        let made = operator.envelope.step() * span.half();
        let (level, slope) = match going {
            Going::Still(level) if next.is_none() => (level, 0.0),
            Going::Line { level, up } if moving.rates.is_none() || compiled.envelope.rate_scaling == 0.0 => {
                let ends = |goal: Option<f64>| goal.is_some_and(|goal| 2.0f64.mul_add(made, from) > goal);
                if ends(next) || ends(self.silence(k, going, moving, context)) {
                    return false;
                }
                let sign: f64 = if up { 1.0 } else { -1.0 };
                (Some(sign.mul_add(from + made, level)), sign * made)
            }
            _ => return false,
        };
        let octaves = level
            .zip(self.offset_law(k, at, self.motion, context))
            .map(|(level, offset)| (level - UNITY + offset) / 256.0);
        // A switch that rests has a factor of 0 or 1.
        let Some(octaves) = octaves.filter(|octaves| *octaves >= FAINTEST && factor != 0.0) else {
            *gain = Series::ZERO;
            return true;
        };
        *gain = Series::power(exp2(octaves.at_most(LOUDEST)), slope / 256.0);
        if let Some(left) = left {
            *gain = gain.times(left);
        }
        octaves + slope.abs() / 256.0 <= LOUDEST && gain.rest() <= GAIN_REST * gain.middle()
    }

    /// An operator's gain over a stretch, 0 where it is silent, into its place; and how its envelope goes.
    fn gain_over(
        &self,
        k: usize,
        (moving, span): (&Moving, &Span),
        context: &Context<'_>,
        left: &mut Option<(f64, Series)>,
        gain: &mut Series,
    ) -> Result<Went, Shorter> {
        if self.plain_gain(k, (moving, span), context, left, gain) {
            return Ok(Went::ALONG);
        }
        *gain = Series::ZERO;
        let (level, went) = self.envelope(k, moving, span, context)?;
        let (Some((level, share)), Some((offset, factor))) = (level, self.offset(k, moving, span, context)?) else {
            return Ok(went);
        };
        let factor = match (share, factor) {
            (Some(share), Some(factor)) => Some(share.times(&factor)),
            (share, factor) => share.or(factor),
        };
        let mut octaves = level.plus(&offset);
        let operator = &context.patch.operators[k];
        let share = if context.moves(k, of::AMPLITUDE_SENSITIVITY) {
            let taken = context.of(span, k, of::AMPLITUDE_SENSITIVITY, operator.modulation_sensitivity);
            laws::sensitivity(span, &taken, (3.0, amplitude_sensitivity))?
        } else {
            Series::still(operator.amplitude_sensitivity)
        };
        let share = share.scaled(taken(1.0, context));
        if share != Series::ZERO {
            let raises = span.is_below(&share, 0.0)?;
            match moving.kept {
                Kept::All => {}
                Kept::Octaves(kept) => octaves = octaves.plus(&kept.times(&share)),
                Kept::Nothing if !raises => return Ok(went),
                // What is left of its amplitude, over so short a time, is lost in the rounding
                // of what it has when it keeps all of it.
                Kept::Near(most) if !raises => {
                    let left = share.middle().mul_add(most, keptone_math::log2(2.0 * span.half()));
                    if left <= FADED || span.is_least() {
                        return Ok(went);
                    }
                    return Err(Shorter::Half);
                }
                // Turned over, it would grow without end.
                Kept::Near(_) if !span.is_least() => return Err(Shorter::Half),
                Kept::Nothing | Kept::Near(_) => octaves = Series::still(LOUDEST),
            }
        }
        let switch = span.line(
            self.operators[k]
                .switch
                .line(span.quantum.at(span.start), glide(context), span.half()),
        );
        let factor = factor.map_or(switch, |level| level.times(&switch));
        if octaves.largest(1.0) > LOUDEST {
            octaves = Series::still(octaves.middle().clamp(-LOUDEST, LOUDEST));
        }
        if octaves.middle() < FAINTEST || (factor.holds() && factor.middle() == 0.0) {
            return Ok(went);
        }
        *gain = octaves.exp2().times(&factor);
        // One that moves too far has a rest without a bound, which its size takes in.
        if (gain.rest() < f64::INFINITY && gain.rest() <= GAIN_REST * gain.largest(1.0)) || span.is_least() {
            return Ok(went);
        }
        Err(Shorter::Half)
    }
}

/// The octaves of gain that an octave of what the amplitude modulation leaves takes of an operator of a
/// sensitivity (MATH §7.2).
fn taken(sensitivity: f64, context: &Context<'_>) -> f64 {
    sensitivity * (context.configuration.am_max_steps / 8.0 / 256.0)
}

/// How large what moves over a stretch is, as far as it keeps its sign.
fn sized(course: &Series, span: &Span) -> Result<Series, Shorter> {
    let chosen = span.chosen();
    let size = if course.at(chosen) < 0.0 {
        course.scaled(-1.0)
    } else {
        *course
    };
    if size.middle() < size.around()
        && !span.is_brief()
        && let Some(s) = size.leaves(0.0, f64::INFINITY, chosen)
    {
        span.before_end(s)?;
    }
    Ok(size)
}

/// What the edges of a voice's graph carry over a stretch (MATH §8.4), and what its loops feed back,
/// from its operators' gains there (§9.5, §9.6): nothing late below the onset, all of it late from a loop
/// gain of 1 on, and between them a share that rises with the loop gain.
fn feed(plan: &Plan, desk: &mut Desk, span: &Span, context: &Context<'_>) -> Result<(), Shorter> {
    // κ by an FB and the factors by theirs on their way (MATH §0.8), where the voice plays its part's graph.
    let patched = context.configuration.algorithm_scope == AlgorithmScope::Patch;
    let moving = (patched && context.slope(own::FEEDBACK) != 0.0)
        .then(|| laws::kappa(span, &context.over(span, own::FEEDBACK, context.patch.feedback)))
        .transpose()?;
    let kappa = moving.unwrap_or(Series::still(plan.kappa()));
    let mut is_held = true;
    for (weight, lead) in desk.weights.iter_mut().zip(plan.edges()) {
        let factor = if patched {
            context.factor(span, lead.from, lead.to)
        } else {
            Weight::line([lead.factor, 0.0])
        };
        *weight = if lead.is_fed {
            Weight::of(&factor.series().times(&kappa))
        } else {
            factor
        };
        is_held &= weight.is_held();
    }
    for ring in plan.loops() {
        let mut feeds = false;
        for closing in ring.closing {
            let at_once = kappa.times(&desk.weights[closing.edge].series());
            feeds |= !is_nothing(&at_once);
            desk.feedings[closing.edge] = Feeding {
                at_once,
                lagged: Series::ZERO,
            };
        }
        if !feeds {
            continue;
        }
        let share = lagging(plan, &ring, desk, span, context)?;
        for closing in ring.closing {
            let feeding = &mut desk.feedings[closing.edge];
            let Feeding { at_once, lagged } = feeding;
            match &share {
                Share::Nothing => {}
                Share::Moving(share) => {
                    *lagged = at_once.times(share);
                    *at_once = at_once.less(lagged);
                }
                Share::All => *lagged = core::mem::replace(at_once, Series::ZERO),
            }
            is_held &= feeding.is_held();
        }
    }
    if is_held { Ok(()) } else { Err(Shorter::Never) }
}

/// How much of what loops feed back lags over a stretch.
#[expect(
    clippy::large_enum_variant,
    reason = "it is asked for once a stretch, and where it is made"
)]
enum Share {
    /// Nothing of it.
    Nothing,
    /// A share that moves with the loops' gain.
    Moving(Series),
    /// All of it.
    All,
}

/// How large the gain of loops is at the most over a stretch that feed back one output, what each edge feeds back
/// being known: by the most of everything that it is made of.
fn most(plan: &Plan, ring: &Ring<'_>, desk: &mut Desk) -> f64 {
    for &k in ring.order {
        let back = ring.closing.iter().filter(|closing| closing.to == k);
        let back = back.map(|closing| desk.feedings[closing.edge].at_once.largest(1.0));
        let heard = plan.modulators(k).filter(|(heard, _)| ring.order.contains(heard));
        let heard = heard.map(|(heard, edge)| desk.weights[edge].largest(1.0) * desk.most[heard]);
        let entered: f64 = back.chain(heard).sum();
        desk.most[k] = core::f64::consts::TAU * (entered * desk.signals[k].gain.largest(1.0));
    }
    ring.sources.first().map_or(0.0, |&source| desk.most[source])
}

/// Works out how much each output that some operators' loops feed back grows with each other one over a stretch,
/// what each edge feeds back being known.
fn grow(plan: &Plan, ring: &Ring<'_>, desk: &mut Desk, span: &Span) -> Result<(), Shorter> {
    let Desk {
        signals,
        feedings,
        weights,
        grown,
        gain: loops,
        ..
    } = desk;
    // Along every way from one that is fed back, by one of its feedback edges first and then along others, each edge
    // by its size.
    let count = ring.sources.len();
    for (column, &source) in ring.sources.iter().enumerate() {
        for &k in ring.order {
            let mut entered = Series::ZERO;
            for closing in ring
                .closing
                .iter()
                .filter(|closing| (closing.from, closing.to) == (source, k))
            {
                entered = entered.plus(&sized(&feedings[closing.edge].at_once, span)?);
            }
            for (heard, edge) in plan.modulators(k).filter(|(heard, _)| ring.order.contains(heard)) {
                let weight = &weights[edge];
                let through = if weight.holds() {
                    grown[heard].scaled(weight.at(0.0).abs())
                } else {
                    grown[heard].times(&sized(&weight.series(), span)?)
                };
                entered = entered.plus(&through);
            }
            grown[k] = entered.times(&signals[k].gain).scaled(core::f64::consts::TAU);
        }
        for (row, &other) in ring.sources.iter().enumerate() {
            loops.set(count, (row, column), grown[other]);
        }
    }
    Ok(())
}

/// The share of what some operators' loops feed back that lags over a stretch, by their gain B (MATH §9.6),
/// what each edge feeds back being known; or a shorter stretch over which it is one of these.
fn lagging(
    plan: &Plan,
    ring: &Ring<'_>,
    desk: &mut Desk,
    span: &Span,
    context: &Context<'_>,
) -> Result<Share, Shorter> {
    let onset = context.configuration.feedback.relaxation_onset;
    let chosen = span.chosen();
    let gain = if let (&[k], [own]) = (ring.order, ring.closing) {
        // An operator that hears itself.
        let entered = sized(&desk.feedings[own.edge].at_once, span)?;
        entered.times(&desk.signals[k].gain).scaled(core::f64::consts::TAU)
    } else if ring.sources.len() == 1 && most(plan, ring, desk) <= onset {
        return Ok(Share::Nothing);
    } else {
        grow(plan, ring, desk, span)?;
        if ring.sources.len() == 1 {
            *desk.gain.first()
        } else {
            match gain_of_several(&mut desk.gain, ring.sources.len(), span, onset)? {
                ControlFlow::Continue(gain) => gain,
                ControlFlow::Break(share) => return Ok(share),
            }
        }
    };
    let most = gain.largest(1.0);
    let size = gain.at(chosen);
    let rises = gain.slope_at(chosen) > 0.0;
    let above = |bound: f64| size > bound || (size >= bound && rises);
    let (low, high) = if above(1.0) {
        (1.0, f64::INFINITY)
    } else if above(onset) {
        (onset, 1.0)
    } else {
        (f64::NEG_INFINITY, onset)
    };
    if !span.is_brief()
        && most > onset
        && let Some(s) = gain.leaves(low, high, chosen)
    {
        span.before_end(s)?;
    }
    Ok(if low >= 1.0 {
        Share::All
    } else if low.is_finite() {
        Share::Moving(gain.raised(-onset).scaled(1.0 / (1.0 - onset)))
    } else {
        Share::Nothing
    })
}

/// The gain of loops that feed back several outputs, from how much each of these grows with each other one over a
/// stretch, or the share that lags where that is known without it.
fn gain_of_several(
    loops: &mut LoopGain,
    count: usize,
    span: &Span,
    onset: f64,
) -> Result<ControlFlow<Share, Series>, Shorter> {
    let chosen = span.chosen();
    // By the most and the least that each grows over the stretch first, as B rises with each of them.
    if loops
        .of(count, |grown| loop_gain::range(grown)[1])
        .is_some_and(|most| most <= onset)
    {
        return Ok(ControlFlow::Break(Share::Nothing));
    }
    if loops.of(count, |grown| loop_gain::range(grown)[0]).is_none() {
        return Ok(ControlFlow::Break(Share::All));
    }
    let minors = loops.minors(count);
    let above = |minor: &Series| {
        let there = minor.at(chosen);
        there > 0.0 || (there == 0.0 && minor.slope_at(chosen) > 0.0)
    };
    if !minors.iter().all(above) {
        // B is 1 until every minor is above 0.
        for minor in minors
            .iter()
            .filter(|minor| minor.largest(1.0) < f64::INFINITY && !span.is_brief())
        {
            let (low, high) = if above(minor) {
                (0.0, f64::INFINITY)
            } else {
                (f64::NEG_INFINITY, 0.0)
            };
            if let Some(s) = minor.leaves(low, high, chosen) {
                span.before_end(s)?;
            }
        }
        return Ok(ControlFlow::Break(Share::All));
    }
    let gain = minors.last().map_or(Series::ZERO, |last| last.scaled(-1.0).raised(1.0));
    Ok(ControlFlow::Continue(gain))
}

/// What scales a voice's output over a stretch: its note's volume, its fade, its part's volume and
/// expression and the output's gain (MATH §14), and what normalises it.
fn loudness(scale: &Scale, plan: &Plan, span: &Span, context: &Context<'_>) -> Series {
    let configuration = context.configuration;
    let squared = |way: &Way| {
        let factor = span.way(way);
        factor.times(&factor)
    };
    let mut loudness = span
        .way(&scale.volume)
        .times(&span.way(context.gains.output))
        .times(&squared(context.gains.volume))
        .times(&squared(context.gains.expression));
    if let Some(start) = scale.fading {
        let glide = glide(context);
        let gone = span.quantum.at(span.start).samples_since(start) / glide;
        loudness = loudness.times(&span.line((1.0 - gone, -1.0 / glide)));
    }
    loudness.scaled(1.0 / super::divisor(plan, configuration.normalization))
}

/// A voice as it goes on over time.
pub(super) struct Course<'a> {
    pub(super) state: &'a mut State,
    pub(super) plan: &'a Plan,
    pub(super) loops: &'a mut Loops,
    pub(super) hint: &'a mut Hint,
    pub(super) scale: &'a Scale,
}

impl State {
    /// Takes what it keeps of its numbers to where they have come on their way (MATH §0.8), over a
    /// stretch from an instant to another that a desk has worked out, or over one that is silent,
    /// which none has: its key after transposition, the scaling key of its onset and its operators'
    /// offsets there, and its envelopes to the targets and the speeds that they have there.
    pub(super) fn follow(
        &mut self,
        (from, to): (Instant, Instant),
        (slopes, context): (&Slopes, &Context<'_>),
        desk: Option<&Desk>,
    ) {
        self.shift(slopes, context);
        let rate = context.configuration.sample_rate;
        let (moved, index) = (slopes.moved_of_voice(), self.motion.envelope.index());
        if moved.any([own::PITCH_RATES + index, own::PITCH_LEVELS + index].into_iter()) {
            let parameters = &context.patch.pitch_envelope;
            match desk.and_then(|desk| desk.moving.pitched) {
                Some(arrived) => self.motion.envelope.arrive(to, arrived, parameters, rate),
                None => self.motion.envelope.change(to, parameters, rate),
            }
        }
        if moved.any(core::iter::once(own::PORTAMENTO_TIME)) {
            let (function, place) = (&context.patch.function, self.place(context));
            let portamento = &mut self.motion.portamento;
            match desk.and_then(|desk| desk.moving.glided) {
                Some(gone) => portamento.carry((from, to), gone, function.portamento_speed, rate, place),
                None => *portamento = retimed(*portamento, to, place, function, context.configuration),
            }
        }
        let (key, settings) = (
            self.rates_key(to, self.motion, context),
            &context.configuration.envelope,
        );
        for (k, compiled) in context.patch.operators.iter().enumerate() {
            let (envelope, parameters) = (&mut self.operators[k].envelope, &compiled.envelope);
            let (moved, index) = (slopes.moved(k), envelope.index());
            let paced = moved.any([of::RATES + index, of::RATE_SCALING].into_iter());
            match desk.map(|desk| desk.went[k]) {
                Some(Went {
                    made: Some(made),
                    arrived: Some(arrived),
                }) => envelope.arrive((from, to), (made, arrived), (parameters, settings, key)),
                Some(_) if paced => envelope.repace(to, key, parameters, settings),
                None if paced || moved.any(core::iter::once(of::LEVELS + index)) => {
                    envelope.change(to, parameters, settings, key);
                }
                _ => {}
            }
        }
    }
}

impl Course<'_> {
    /// Takes the voice over one stretch from a place in a quantum, up to another at the latest:
    /// `give` takes its output at the nodes of each panel, the panel's start in the quantum and
    /// its length. Of the panels that may still be taken so many are left: none where binary64
    /// does not hold what a law of the voice gives. Gives the place that it has come to, none where
    /// its loops wait for steps on the way ([`Desk::waiting`]), after which it goes on from there.
    pub(super) fn go_on(
        &mut self,
        quantum: Quantum,
        (start, until): (f64, f64),
        context: &Context<'_>,
        (desk, left): (&mut Desk, &mut u64),
        give: impl FnMut(&Panel, &[Eight]),
    ) -> Option<f64> {
        let under = match desk.under {
            Some(under) => under,
            None => match self.begin(quantum, (start, until), context, (desk, left)) {
                Some(under) => under,
                None => return Some(start),
            },
        };
        let Desk {
            signals,
            feedings,
            weights,
            nodes,
            ..
        } = &mut *desk;
        let over = self.plan.over(
            &under.stretch((signals, feedings, weights)),
            (start, &under.loudness),
            (self.loops, self.hint),
            nodes,
            left,
            give,
        );
        desk.under = (!over).then_some(under);
        over.then(|| {
            self.end(&under, context, desk);
            under.span.end
        })
    }

    /// Begins a stretch from a place in a quantum, up to another at the latest: its laws and its loops
    /// on the desk. None where binary64 does not hold them.
    fn begin(
        &mut self,
        quantum: Quantum,
        (start, until): (f64, f64),
        context: &Context<'_>,
        (desk, left): (&mut Desk, &mut u64),
    ) -> Option<Under> {
        self.state.pass(quantum, start, context);
        // Where a speed of the LFO's is on its way, its phase follows from every whole step that it
        // has passed since the LFO's own start.
        *left = left.saturating_sub(self.state.lfo(context).passed(quantum.at(start)));
        if *left == 0 {
            return None;
        }
        let end = self.state.known_end(quantum, (start, until), context);
        let end = self.ways_end(quantum, (start, end), context);
        // No longer at first than twice the last, where that was as long as its laws let it be.
        let tried = Quantum::nearest(start + self.hint.length).at_least(start + Quantum::GRAIN);
        let mut span = Span {
            quantum,
            start,
            end: end.at_most(tried),
        };
        let (mut halved, mut halvings) = (tried < end, 0);
        loop {
            match self.work_out(&span, context, desk) {
                Ok(()) => break,
                Err(Shorter::To(end)) => span.end = end.at_least(start + Quantum::GRAIN),
                Err(Shorter::Half) => {
                    halved = true;
                    halvings += 1;
                    *left = left.saturating_sub(u64::from(halvings > HALVINGS));
                    span.end = Quantum::nearest(start + span.half()).at_least(start + Quantum::GRAIN);
                }
                Err(Shorter::Never) => *left = 0,
            }
            if *left == 0 {
                return None;
            }
        }
        self.hint.length = if halved { 4.0 * span.half() } else { f64::INFINITY };
        let under = Under {
            span,
            loudness: loudness(self.scale, self.plan, &span, context),
            lag: context.configuration.feedback.tau_s * context.configuration.sample_rate,
        };
        let stretch = under.stretch((&desk.signals, &desk.feedings, &desk.weights));
        self.plan.begin(&stretch, self.loops, &mut desk.nodes, *left);
        Some(under)
    }

    /// Takes the voice's own laws to the end of a stretch that lies on the desk.
    fn end(&mut self, under: &Under, context: &Context<'_>, desk: &Desk) {
        let (span, key) = (under.span, desk.moving.rates.as_ref().map(|key| key.at(1.0)));
        let (from, to) = (span.quantum.at(span.start), span.quantum.at(span.end));
        let settings = &context.configuration.envelope;
        for (k, operator) in self.state.operators.iter_mut().enumerate().take(desk.signals.len()) {
            let turns = &desk.signals[k].turns;
            operator.phase = turns.end(span.end - span.start);
            operator.step = turns.speed_at_end(span.half());
            // One whose target is on its way goes on from there with its voice's numbers
            // ([`State::follow`]).
            if let Went {
                made: Some(made),
                arrived: None,
            } = desk.went[k]
            {
                let parameters = &context.patch.operators[k].envelope;
                let key = key.unwrap_or(operator.envelope.key());
                operator.envelope.carry((from, to), made, key, (parameters, settings));
            }
        }
    }

    /// The ends of the ways that scale its output after a place.
    fn ways_end(&self, quantum: Quantum, (start, end): (f64, f64), context: &Context<'_>) -> f64 {
        let gains = &context.gains;
        let ways = [&self.scale.volume, gains.volume, gains.expression, gains.output];
        let ways = ways.into_iter().flat_map(Way::ends).flatten();
        let glide = glide(context);
        let fade = self.scale.fading.and_then(|start| start.after(glide));
        ways.chain(fade)
            .map(|at| quantum.place(at))
            .filter(|&place| place > start)
            .fold(end, f64::at_most)
    }

    /// Works out what the voice does over a stretch, into the desk.
    fn work_out(&self, span: &Span, context: &Context<'_>, desk: &mut Desk) -> Result<(), Shorter> {
        let state = &*self.state;
        state.moves(span, context, &mut desk.moving)?;
        let (moving, mut left) = (&desk.moving, None);
        for (k, signal) in desk.signals.iter_mut().enumerate().take(context.patch.operators.len()) {
            desk.went[k] = state.gain_over(k, (moving, span), context, &mut left, &mut signal.gain)?;
            signal.turns = state.turns(k, moving, span, context)?;
            if !signal.is_held(span.half()) {
                return Err(Shorter::Never);
            }
        }
        feed(self.plan, desk, span, context)
    }
}

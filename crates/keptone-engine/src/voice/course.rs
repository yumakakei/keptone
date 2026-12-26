// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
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

use keptone_math::MinMax;
use keptone_math::panel::Values;
use keptone_math::room::filled;
use keptone_math::series::Series;

use crate::binary64::finite;
use crate::configuration::{Modulation, RateKey, ScalingKey};
use crate::control::{Limited, SATURATION, trembles};
use crate::eg::END;
use crate::eg::envelope::{Going, Stage};
use crate::graph::evaluation::Plan;
use crate::graph::evaluation::panels::{Edge, Feeding, Hint, Loops, Nodes, Signal, Stretch, Turns};
use crate::level::{FULL_SCALE, Side};
use crate::pitch::frequency;
use crate::portamento::Portamento;
use crate::positions::{Way, movement};
use crate::time::{Instant, Quantum};

use super::laws::{self, Given};
use super::span::{Shorter, Span, Twice};
use super::{Context, Scale, State, glide, offset_of};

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

/// Where a voice's laws are worked out, and what gives its output from them: one for all voices.
#[derive(Debug, Clone)]
pub struct Desk {
    /// What each operator does over a stretch.
    signals: Vec<Signal>,
    /// What each loop feeds back.
    feedings: Vec<Feeding>,
    /// The progress that each envelope makes over it where the rates' key moves.
    progress: Vec<Option<f64>>,
    /// The graph's.
    nodes: Nodes,
}

impl Desk {
    /// One for voices of so many operators before a kernel so many samples long on either side,
    /// none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize, half: f64) -> Option<Self> {
        Some(Self {
            signals: filled(operators, Signal::SILENT)?,
            feedings: filled(operators, Feeding::NONE)?,
            progress: filled(operators, None)?,
            nodes: Nodes::new(operators, half)?,
        })
    }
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
struct Moving {
    /// λ in the ratio mode and in the fixed mode at the middle, in octaves, and how the phase of
    /// an operator bends about a steady one where it moves ([`bend`]).
    pitches: [(f64, Option<Series>); 2],
    /// The rates' key, where it moves.
    rates: Option<Series>,
    /// The scaling key, where it moves.
    scaling: Option<Series>,
    /// What the operators keep of their amplitudes.
    kept: Kept,
}

/// Of a pitch over a stretch, how the phase bends beside a steady one at the middle's pitch, in
/// units of what that advances in half of the stretch: R(s) − R(−1), R(s) + s the integral of 2 to
/// the pitch less the middle's; none where the pitch holds still.
fn bend(pitch: &Series, span: &Span) -> Result<Option<Series>, Shorter> {
    span.holds(pitch, FURTHEST)?;
    if pitch.holds() {
        return Ok(None);
    }
    let whole = pitch.raised(-pitch.middle()).exp2().integral();
    if !(whole.rest() <= REST || span.is_least()) {
        return Err(Shorter::Half);
    }
    let rest = whole.plus(&Series::line(0.0, -1.0));
    Ok(Some(rest.raised(-rest.at(-1.0))))
}

impl State {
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
        let (glide, movement) = (glide(context), movement(context.configuration));
        let operators = self.operators.iter().flat_map(|operator| {
            [
                operator.switch.end(glide),
                operator.ramp.and_then(|ramp| ramp.end(glide)),
            ]
        });
        let motion = [self.motion.envelope.corner(), self.motion.portamento.end()];
        let ways = context.hands().into_iter().flat_map(|hands| {
            let ways = hands.ways;
            let all = ways.part.iter().chain(ways.own).chain([ways.bend, ways.per_note]);
            all.map(move |way| way.end(movement))
        });
        let at = quantum.at(start);
        let fading = self.lfo(context).fading(at);
        let fades = [fading.rise, fading.full].into_iter().flatten();
        let instants = operators.chain(motion).chain(ways).flatten();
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
        let way = |way: &Way| span.way(way, hands.length);
        let [range, step] = [hands.function.bend_range, hands.function.bend_step].map(Series::still);
        Ok(laws::bend(span, &way(hands.ways.bend), &range, &step)?.plus(&way(hands.ways.per_note)))
    }

    /// What the LFO makes of its pitch over a stretch, σ(PMS)·D·ℓ in octaves (MATH §2.4), and what
    /// it and the controllers leave the operators that take them of their amplitudes (§7.2), none
    /// where that is all of it.
    fn swung(&self, span: &Span, context: &Context<'_>) -> Result<(Series, Option<Series>), Shorter> {
        let (patch, controllers) = (context.patch, context.depths);
        let moves = context.hands().is_some();
        let some = |depth: Limited| depth.value != 0.0 || depth.on_scale != 0.0;
        let swings =
            patch.pitch_sensitivity != 0.0 && (moves || patch.lfo.pitch_depth != 0.0 || some(controllers.pitch));
        let tremolo = context.tremolo().filter(|&depth| {
            moves || some(controllers.bias) || trembles(depth, controllers.amplitude, controllers.bias)
        });
        if !swings && tremolo.is_none() {
            return Ok((Series::ZERO, None));
        }
        let given = context.hands().map_or_else(
            || Ok(Given::still(context.depths)),
            |hands| {
                let ranges = hands
                    .function
                    .controllers
                    .map(|controller| Series::still(controller.range));
                Given::over(span, &hands, &ranges)
            },
        )?;
        let lfo = self.lfo(context);
        let fade = laws::fade(span, &lfo.fading(span.quantum.at(span.start)));
        let wave = laws::wave(span, lfo, patch.lfo.wave)?;
        let depth = |depth: f64, controllers: &Twice| {
            let own = laws::depth(span, &Series::still(depth))?.times(&fade);
            laws::saturated(span, &own.plus(controllers))
        };
        let swung = if swings {
            let depth = depth(patch.lfo.pitch_depth, &given.pitch)?.value();
            depth.scaled(patch.pitch_sensitivity).times(&wave)
        } else {
            Series::ZERO
        };
        let Some(tremolo) = tremolo else {
            return Ok((swung, None));
        };
        let depth = depth(tremolo, &given.amplitude)?;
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
    /// note under `tuning.modulation = keys` (MATH §7.3).
    fn glided(&self, through: bool, span: &Span, context: &Context<'_>) -> Series {
        let (at, place) = (span.quantum.at(span.start), self.place(context));
        match &self.motion.portamento {
            Portamento::Still => Series::ZERO,
            Portamento::Glide(glide) if through => {
                laws::glide(span, (self.motion.portamento.reached(at, place), 3.0, glide.rate()))
            }
            Portamento::Glide(glide) => {
                laws::glide(span, (self.motion.portamento.octaves(at, place), 0.25, glide.rate()))
            }
            Portamento::Glissando(glissando) if through => Series::still(glissando.sounding(place)),
            Portamento::Glissando(glissando) => Series::still(place.octaves(glissando.sounding(place))),
        }
    }

    /// What moves over a stretch.
    fn moving(&self, span: &Span, context: &Context<'_>) -> Result<Moving, Shorter> {
        let configuration = context.configuration;
        let (at, place) = (span.quantum.at(span.start), self.place(context));
        let keys = self.bent(span, context)?;
        let (swung, kept) = self.swung(span, context)?;
        let kept = Kept::of(kept.as_ref(), span)?;
        let envelope = &self.motion.envelope;
        let turn = envelope.corner().map(|corner| span.quantum.place(corner));
        let rises = if turn.is_none_or(|turn| turn > span.start) {
            envelope.slope()
        } else {
            0.0
        };
        let level = span.line((envelope.level(at), rises));
        // How far the bend and the per-note pitch take the note, how far they and the portamento
        // do, and how far the portamento alone does.
        let tuning = place.tuning().filter(|_| configuration.modulation == Modulation::Keys);
        let glided = self.glided(tuning.is_some(), span, context);
        let (slid, moved, glided) = if let Some(tuning) = tuning {
            let from = tuning.pitch(place.key());
            let octaves = |keys: &Series| {
                let there = laws::tuned(span, tuning, &keys.raised(place.key()))?;
                Ok(there.raised(-from))
            };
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
        let measured = |octaves: &Series| octaves.scaled(12.0).raised(place.measured());
        let going = |key: Series| (!key.holds()).then_some(key);
        let scaling = match configuration.scaling_key {
            ScalingKey::Pitch => going(measured(&ratio)),
            ScalingKey::Key | ScalingKey::OnsetPitch => None,
        };
        let rates = match configuration.rate_key {
            RateKey::Frequency => going(measured(&level.plus(&glided))),
            RateKey::Level => scaling,
        };
        Ok(Moving {
            pitches: [
                (ratio.middle(), bend(&ratio, span)?),
                (fixed.middle(), bend(&fixed, span)?),
            ],
            rates,
            scaling,
            kept,
        })
    }

    /// An operator's phase over a stretch.
    fn turns(&self, k: usize, moving: &Moving, span: &Span, context: &Context<'_>) -> Turns {
        let operator = &context.patch.operators[k];
        let (ratio, fixed) = super::rated(operator, context.configuration.sample_rate);
        let (moved, bend) = &moving.pitches[usize::from(fixed)];
        let speed = frequency(ratio, finite(self.constant(k, context) + moved));
        Turns {
            start: self.operators[k].phase,
            speed: (speed, 0.0),
            bend: bend.map_or(Series::ZERO, |bend| bend.scaled(speed * span.half())),
        }
    }

    /// An operator's envelope over a stretch, its own part of the level in octaves of gain less
    /// [`UNITY`], none where it is silent; and the progress that it makes where the rates' key
    /// moves it.
    fn envelope(
        &self,
        k: usize,
        moving: &Moving,
        span: &Span,
        context: &Context<'_>,
    ) -> Result<(Option<Series>, Option<f64>), Shorter> {
        let (parameters, settings) = (&context.patch.operators[k].envelope, &context.configuration.envelope);
        let envelope = &self.operators[k].envelope;
        let (going, from, next) = envelope.going(span.quantum.at(span.start));
        let still = |level: Option<f64>| level.map(|level| Series::still((level - UNITY) / 256.0));
        if let (Going::Still(level), None) = (going, next) {
            return Ok((still(level), None));
        }
        // A released note's level falls out of reach.
        let next = self
            .silence(k, going, moving, context)
            .filter(|&goal| goal > from)
            .map_or(next, |goal| Some(next.map_or(goal, |next| next.at_most(goal))));
        let half = span.half();
        let rates = moving.rates.filter(|_| parameters.rate_scaling != 0.0);
        let (progress, made) = if let Some(key) = rates {
            let (rate, scaling) = envelope.paces(parameters);
            let rate = laws::rate(span, &Series::still(rate), &Series::still(scaling), &key)?;
            let speed = laws::speed(span, &rate, (settings.clock_hz, settings.rate_law))?;
            let whole = speed.scaled(half / settings.sample_rate).integral();
            span.holds(&whole, f64::MAX)?;
            if !(whole.rest() <= REST * whole.largest(1.0).at_least(1.0) || span.is_least()) {
                return Err(Shorter::Half);
            }
            let before = whole.at(-1.0);
            (whole.raised(from - before), Some(whole.at(1.0) - before))
        } else {
            let step = envelope.step();
            (Series::line(step.mul_add(half, from), step * half), None)
        };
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
                Some(progress.scaled(sign / 256.0).raised((level - UNITY) / 256.0))
            }
            Going::Curve { top, distance } => {
                let falling = progress.scaled(-crate::eg::PER_HALVING).exp2();
                Some(falling.scaled(-distance / 256.0).raised((top - UNITY) / 256.0))
            }
        };
        Ok((level, made))
    }

    /// The progress at which a released operator's level falls to [`END`]'s, none where it does not
    /// fall or something moves its offset.
    fn silence(&self, k: usize, going: Going, moving: &Moving, context: &Context<'_>) -> Option<f64> {
        let Going::Line { level, up: false } = going else {
            return None;
        };
        let operator = &self.operators[k];
        let released = matches!(operator.envelope.stage(), Stage::Segment(3) | Stage::Resting);
        if self.held || !released || moving.scaling.is_some() || operator.ramp.is_some() {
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
        let law = match (&moving.scaling, self.note) {
            (Some(key), Some(note)) => {
                let operator = &context.patch.operators[k];
                let side = |side: Side| (side.curve, Series::still(side.depth));
                let law = laws::Offset {
                    output_level: Series::still(operator.output_level),
                    break_point: Series::still(operator.break_point),
                    sides: [side(operator.left), side(operator.right)],
                    sensitivity: Series::still(operator.velocity_sensitivity),
                    velocity: note.velocity,
                };
                law.along(key, span)?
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

    /// An operator's gain over a stretch, 0 where it is silent, and the progress of its envelope
    /// where the rates' key moves it.
    fn gain_over(
        &self,
        k: usize,
        moving: &Moving,
        span: &Span,
        context: &Context<'_>,
    ) -> Result<(Series, Option<f64>), Shorter> {
        let (level, made) = self.envelope(k, moving, span, context)?;
        let (Some(level), Some((offset, factor))) = (level, self.offset(k, moving, span, context)?) else {
            return Ok((Series::ZERO, made));
        };
        let mut octaves = level.plus(&offset);
        let sensitivity = context.patch.operators[k].amplitude_sensitivity;
        let share = context.configuration.am_max_steps / 8.0 * sensitivity / 256.0;
        if share != 0.0 {
            match moving.kept {
                Kept::All => {}
                Kept::Octaves(kept) => octaves = octaves.plus(&kept.scaled(share)),
                Kept::Nothing if share > 0.0 => return Ok((Series::ZERO, made)),
                // What is left of its amplitude, over so short a time, is lost in the rounding
                // of what it has when it keeps all of it.
                Kept::Near(most) if share > 0.0 => {
                    let left = share.mul_add(most, keptone_math::log2(2.0 * span.half()));
                    if left <= FADED || span.is_least() {
                        return Ok((Series::ZERO, made));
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
            return Ok((Series::ZERO, made));
        }
        let gain = octaves.exp2().times(&factor);
        if gain.rest() <= GAIN_REST * gain.largest(1.0) || span.is_least() {
            return Ok((gain, made));
        }
        Err(Shorter::Half)
    }
}

/// What a voice's loops feed back over a stretch, from its operators' gains there (MATH §9.5):
/// nothing late below the onset, all of it late from a loop gain of 1 on, and between them a share
/// that rises with the loop gain.
fn feed(
    plan: &Plan,
    signals: &[Signal],
    feedings: &mut [Feeding],
    span: &Span,
    context: &Context<'_>,
) -> Result<(), Shorter> {
    let onset = context.configuration.feedback.relaxation_onset;
    for Edge { to, order, way, length } in plan.loops() {
        let kappa = span.way(&way, length);
        if kappa == Series::ZERO {
            feedings[to] = Feeding::NONE;
            continue;
        }
        // B, the loop's gain in radians.
        let gain = order.iter().fold(kappa, |product, &k| {
            product.times(&signals[k].gain).scaled(core::f64::consts::TAU)
        });
        let most = gain.largest(1.0);
        let chosen = span.chosen();
        let there = gain.at(chosen);
        let (sign, size) = (if there < 0.0 { -1.0 } else { 1.0 }, there.abs());
        let rises = gain.slope_at(chosen) * sign > 0.0;
        let above = |bound: f64| size > bound || (size >= bound && rises);
        let (low, high) = if above(1.0) {
            (1.0, f64::INFINITY)
        } else if above(onset) {
            (onset, 1.0)
        } else {
            (f64::NEG_INFINITY, onset)
        };
        if !span.is_brief() && most > onset {
            // Between 0 and a bound B may change its sign, which changes nothing there.
            let sized = gain.scaled(sign);
            let least = if low.is_finite() { low } else { -high };
            if let Some(s) = sized.leaves(least, high, chosen) {
                span.before_end(s)?;
            }
        }
        feedings[to] = if low >= 1.0 {
            Feeding {
                at_once: Series::ZERO,
                lagged: kappa,
            }
        } else if low.is_finite() {
            let share = gain.scaled(sign).raised(-onset).scaled(1.0 / (1.0 - onset));
            let lagged = kappa.times(&share);
            Feeding {
                at_once: kappa.plus(&lagged.scaled(-1.0)),
                lagged,
            }
        } else {
            Feeding {
                at_once: kappa,
                lagged: Series::ZERO,
            }
        };
    }
    Ok(())
}

/// What scales a voice's output over a stretch: its note's volume, its fade, its part's volume and
/// expression and the output's gain (MATH §14), and what normalises it.
fn loudness(scale: &Scale, plan: &Plan, span: &Span, context: &Context<'_>) -> Series {
    let configuration = context.configuration;
    let length = movement(configuration);
    let squared = |way: &Way| {
        let factor = span.way(way, length);
        factor.times(&factor)
    };
    let mut loudness = span
        .way(&scale.volume, length)
        .times(&span.way(context.gains.output, glide(context)))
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

impl Course<'_> {
    /// Takes the voice over one stretch from a place in a quantum, up to another at the latest:
    /// `give` takes its output at the nodes of each panel, the panel's start in the quantum and
    /// its length. Of the panels that may still be taken so many are left: none where binary64
    /// does not hold what a law of the voice gives. Gives the place that it has come to.
    pub(super) fn go_on(
        &mut self,
        quantum: Quantum,
        (start, until): (f64, f64),
        context: &Context<'_>,
        (desk, left): (&mut Desk, &mut u64),
        mut give: impl FnMut((f64, f64), &Values),
    ) -> f64 {
        self.state.pass(quantum, start, context);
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
        let moving = loop {
            match self.work_out(&span, context, desk) {
                Ok(moving) => break moving,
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
                return start;
            }
        };
        self.hint.length = if halved { 4.0 * span.half() } else { f64::INFINITY };
        let Desk {
            signals,
            feedings,
            progress,
            nodes,
        } = desk;
        let loudness = loudness(self.scale, self.plan, &span, context);
        let stretch = Stretch {
            half: span.half(),
            signals,
            feedings,
            lag: context.configuration.feedback.tau_s * context.configuration.sample_rate,
        };
        self.plan.over(
            &stretch,
            (start, &loudness),
            (self.loops, self.hint),
            nodes,
            left,
            &mut give,
        );
        // Its laws at the stretch's end.
        let (from, to) = (quantum.at(start), quantum.at(span.end));
        let settings = &context.configuration.envelope;
        for (k, operator) in self.state.operators.iter_mut().enumerate().take(signals.len()) {
            let turns = &signals[k].turns;
            operator.phase = turns.end(span.end - start);
            operator.step = turns.speed_at_end(span.half());
            if let (Some(made), Some(key)) = (progress[k], &moving.rates) {
                let parameters = &context.patch.operators[k].envelope;
                operator
                    .envelope
                    .carry((from, to), made, key.at(1.0), (parameters, settings));
            }
        }
        span.end
    }

    /// The ends of the ways that scale its output and of its loops' κ after a place.
    fn ways_end(&self, quantum: Quantum, (start, end): (f64, f64), context: &Context<'_>) -> f64 {
        let length = movement(context.configuration);
        let gains = &context.gains;
        let ways = [&self.scale.volume, gains.volume, gains.expression];
        let ways = ways.into_iter().filter_map(|way| way.end(length));
        let ways = ways.chain(gains.output.end(glide(context)));
        let loops = self.plan.loops().filter_map(|edge| edge.way.end(edge.length));
        let glide = glide(context);
        let fade = self.scale.fading.and_then(|start| start.after(glide));
        ways.chain(loops)
            .chain(fade)
            .map(|at| quantum.place(at))
            .filter(|&place| place > start)
            .fold(end, f64::at_most)
    }

    /// Works out what the voice does over a stretch, into the desk.
    fn work_out(&self, span: &Span, context: &Context<'_>, desk: &mut Desk) -> Result<Moving, Shorter> {
        let state = &*self.state;
        let moving = state.moving(span, context)?;
        for (k, signal) in desk.signals.iter_mut().enumerate().take(context.patch.operators.len()) {
            let (gain, made) = state.gain_over(k, &moving, span, context)?;
            desk.progress[k] = made;
            *signal = Signal {
                turns: state.turns(k, &moving, span, context),
                gain,
            };
            if !signal.is_held(span.half()) {
                return Err(Shorter::Never);
            }
        }
        feed(self.plan, &desk.signals, &mut desk.feedings, span, context)?;
        if desk.feedings.iter().all(Feeding::is_held) {
            Ok(moving)
        } else {
            Err(Shorter::Never)
        }
    }
}

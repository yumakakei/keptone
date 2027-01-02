// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! One voice of a part (docs/MATH.md §1, §13): the note that it plays, its operators' phases,
//! envelopes, offsets and switches, the pitch envelope and the portamento that move its pitch,
//! its own LFO under `lfo.scope = voice`, and what its graph's loops feed back. A voice is a slot
//! of its part (§13.2): it keeps what its last note leaves, its phases, for the next.
//!
//! Its laws are functions of time, whose numbers it keeps from the instant at which each began.
//! [`Voice::sound`] takes it on in time and gives its output at the nodes of the panels into which
//! that time is cut (the module `course`); an event acts at an instant up to which it has come:
//! [`Voice::key_on`], [`Voice::key_off`], [`Voice::switch`], and [`Voice::change`], a new patch
//! of its part.
//!
//! An operator's gain at an instant is its envelope's level T with its offset O (§3.3), lowered by
//! the amplitude modulation and the EG bias (§7.2), through the gain law (§3.4), and times its
//! switch's factor (§8.5). Its pitch in the ratio mode is the key's with its detune, the bend, the
//! per-note pitch, the master tune, the pitch envelope, the LFO and the portamento (§2.2, §2.4);
//! in the fixed mode, its fixed pitch with the bend, the per-note pitch and the LFO's pitch
//! (§2.3). The bend, the per-note pitch and the portamento are intervals of the pitch under
//! `tuning.modulation = pitch`, and under `keys` they take the note through the keys of its tuning
//! (§2.1), which gives the same in 12-TET.

use keptone_math::MinMax;
use keptone_math::eft::two_product;
use keptone_math::panel::Eight;
use keptone_math::room::filled;
use keptone_model::voice::Mode;

use crate::binary64::{count_f64, finite, same};
use crate::compile::{CompiledFunction, CompiledOperator, CompiledPatch};
use crate::configuration::{
    AlgorithmScope, Configuration, FreePhaseStart, LfoScope, Modulation, Normalization, RateKey, ScalingKey,
};
use crate::control::{kept, lowering, modulation};
use crate::eg::END;
use crate::eg::envelope::{self, ENDS, Envelope, SILENT, Stage};
use crate::graph::evaluation::Plan;
use crate::graph::evaluation::panels::{Hint, Loops, Panel};
use crate::level::{self, distance, gain, keyboard_scaling, offset};
use crate::lfo::Lfo;
use crate::numbers::{Lines, Paths, Slopes, operator as of, voice as own};
use crate::peg::{self, PitchEnvelope};
use crate::pitch::{detune, transposed_key};
use crate::portamento::{Glide, Glissando, Portamento, Unit};
use crate::positions::{Depths, Hands, Pace, Way, Ways};
use crate::random::{self, Streams};
use crate::time::{Instant, Quantum};
use crate::tuning::{Place, Tuning};

mod chase;
mod course;
mod laws;
mod span;
use course::Course;
pub use course::Desk;

/// A phase's increment a sample from which it is a whole number of turns at
/// binary64's precision, 2⁵², at which a phase stands still (MATH §2.2).
const STILL: f64 = 4_503_599_627_370_496.0;

/// The envelope at which a voice that has had no note rests; its first key-on
/// starts its operators' envelopes from the patch's L4 instead (MATH §4.5).
const RESTING: envelope::Parameters = envelope::Parameters {
    rates: [0.0; 4],
    levels: [0.0; 4],
    rate_scaling: 0.0,
};

/// The pitch envelope of a voice that has had no note, at its centre; a
/// key-on starts it from the patch's L4 (MATH §5).
const CENTRED: peg::Parameters = peg::Parameters {
    rates: [0.0; 4],
    levels: [50.0; 4],
};

/// A note that a voice plays (MATH §13.2): its key and velocity as its part
/// takes them, and its per-note pitch kₙₒₜₑ in keys (DESIGN §7.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// The key, before transposition and the part's note shift.
    pub key: f64,
    /// The velocity, 0 to 127 on its scale.
    pub velocity: f64,
    /// The per-note pitch kₙₒₜₑ in keys.
    pub per_note: f64,
}

/// What a voice takes from its part over a sample and at its instant (MATH
/// §13.5): the part's compiled patch, the engine's configuration and tuning,
/// the part's LFO (§6.5), its note shift, the controllers' depths and bias
/// (§7.1), the bend in keys (§2.4), what moves these toward them (§7.1), the master
/// tune in octaves and the part's
/// random streams (§6.3). Each is the value that held over the sample while
/// the voice integrates it, and the value after the events at its instant
/// from then on.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The part's compiled patch.
    pub patch: &'a CompiledPatch,
    /// The engine's configuration.
    pub configuration: &'a Configuration,
    /// The tuning (MATH §2.1), A4 in it where it is on its way (§0.8).
    pub tuning: &'a Tuning,
    /// The part's LFO, which the voice follows under `lfo.scope = part` and
    /// from which its own takes the phase without LFO SYNC under `voice`.
    pub lfo: &'a Lfo,
    /// The part's note shift s (MATH §2.1).
    pub note_shift: f64,
    /// What the controllers give, the depths of those assigned to the pitch and to the
    /// amplitude and the EG bias of those assigned to it (MATH §7.1), where they rest, or
    /// go to while something moves them.
    pub depths: Depths,
    /// The bend in keys (MATH §2.4), where it rests or goes to.
    pub bend: f64,
    /// The ways of the controllers, of the bend and of the note's per-note pitch, by which
    /// the voice takes how far each lies from where it goes (MATH §7.1).
    pub ways: Ways<'a>,
    /// The master tune in octaves (MATH §2.4).
    pub master_tune: f64,
    /// How much the numbers of the patch, the note shift and the two tunes move a sample, none
    /// where each rests (MATH §0.8).
    pub slopes: Option<&'a Slopes>,
    /// Those of them that go along a host's lines, which a note that starts follows (§0.8).
    pub hosted: &'a Paths,
    /// The part's random streams (MATH §6.3).
    pub streams: Streams,
    /// What scales the part's output and all of the engine's (MATH §14).
    pub gains: Gains<'a>,
}

/// The ways of what scales a part's output (MATH §14): the output's gain, and the part's volume
/// and expression, whose product's square it is times.
#[derive(Debug, Clone, Copy)]
pub struct Gains<'a> {
    /// `output.gain`.
    pub output: &'a Way,
    /// The part's volume.
    pub volume: &'a Way,
    /// Its expression.
    pub expression: &'a Way,
}

impl<'a> Context<'a> {
    /// The numbers of a voice that its patch does not hold, by the last places of
    /// [`crate::numbers::voice`].
    pub(crate) const fn others(&self) -> [f64; 3] {
        [self.note_shift, self.master_tune, self.tuning.a4_hz()]
    }

    /// How much one of the voice's own numbers moves a sample.
    fn slope(&self, place: usize) -> f64 {
        self.slopes.map_or(0.0, |slopes| slopes.voice[place])
    }

    /// What moves the controllers, none where each has come to rest and so has what the function
    /// data say of them.
    fn hands(&self) -> Option<Hands<'a>> {
        let reach = own::BEND_RANGE..=own::BEND_STEP;
        let ranges = own::RANGES..own::RANGES + 4;
        let moving = self.ways.moving || reach.chain(ranges).any(|place| self.slope(place) != 0.0);
        moving.then_some(Hands {
            function: &self.patch.function,
            ways: self.ways,
        })
    }

    /// What the controllers give at an instant (MATH §7.1, [`Hands::at`]).
    fn given(&self, at: Instant) -> Depths {
        self.hands().map_or(self.depths, |hands| hands.at(at).0)
    }

    /// AMD, where the LFO's amplitude modulation reaches an operator, whose AMS is not 0
    /// (MATH §7.2).
    fn tremolo(&self) -> Option<f64> {
        let operators = self.patch.operators.iter().enumerate();
        let mut sensitivities = operators
            .map(|(k, operator)| operator.amplitude_sensitivity != 0.0 || self.moves(k, of::AMPLITUDE_SENSITIVITY));
        let reaches = self.configuration.am_max_steps != 0.0 && sensitivities.any(|takes| takes);
        reaches.then_some(self.patch.lfo.amplitude_depth)
    }

    /// Whether a number of an operator is on its way.
    fn moves(&self, operator: usize, place: usize) -> bool {
        self.slopes
            .is_some_and(|slopes| slopes.moves(operator, core::iter::once(place)))
    }
}

/// An operator switch's factor (MATH §8.5): it moves linearly toward 1 or 0
/// over `param.level_glide_s` from where it was when the switch acted.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ramp {
    /// The factor when the switch acted.
    from: f64,
    /// Whether it moves toward 1, the switch on, or toward 0.
    on: bool,
    /// When the switch acted.
    start: Instant,
}

impl Ramp {
    /// A factor that holds at 1 or at 0.
    const fn settled(on: bool, at: Instant) -> Self {
        Self {
            from: if on { 1.0 } else { 0.0 },
            on,
            start: at,
        }
    }

    /// The factor at an instant for a glide of so many samples, at once where
    /// that is 0 or less: from ± Δ/glide toward 1 or 0 and held there, Δ the
    /// samples since the switch acted, within u(|Δ| + 1/2) of the exact count;
    /// the quotient and the sum round within u each.
    fn factor(&self, at: Instant, glide: f64) -> f64 {
        if glide <= 0.0 {
            return if self.on { 1.0 } else { 0.0 };
        }
        let moved = at.samples_since(self.start).at_least(0.0) / glide;
        if self.on {
            (self.from + moved).at_most(1.0)
        } else {
            (self.from - moved).at_least(0.0)
        }
    }

    /// The factor at an instant and its slope a sample from there on, on the side of its ramp's
    /// end on which a place so many samples later lies.
    fn line(&self, at: Instant, glide: f64, middle: f64) -> (f64, f64) {
        let there = self.end(glide).map(|end| end.samples_since(at));
        if there.is_some_and(|there| middle < there) {
            let step = finite(1.0 / glide);
            (self.factor(at, glide), if self.on { step } else { -step })
        } else {
            (if self.on { 1.0 } else { 0.0 }, 0.0)
        }
    }

    /// The instant at which the factor reaches 1 or 0, the end of its ramp, for
    /// a glide of so many samples: the samples from where it was to there
    /// times the glide after the switch acted, the product within u of
    /// itself; none where the switch acts at once or the factor is there
    /// already.
    fn end(&self, glide: f64) -> Option<Instant> {
        let distance = if self.on { 1.0 - self.from } else { self.from };
        if glide <= 0.0 || distance <= 0.0 {
            return None;
        }
        self.start.after(finite(distance * glide))
    }
}

/// A change of an operator's offset O, ramped in T over `param.level_glide_s`
/// (MATH §4.7): O(t) = target − (1 − r)·difference, r rising linearly from 0
/// at the change to 1, the target the new parameters' offset, or, where the
/// operator falls silent, the offset at which its T lay at [`END`]'s level at
/// the change; from r = 1 on, the new parameters' offset.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LevelRamp {
    /// The change's instant.
    start: Instant,
    /// The target less the offset, at the change.
    difference: f64,
    /// The target where the operator falls silent; none where the new
    /// parameters' offset is the target.
    silent: Option<f64>,
}

impl LevelRamp {
    /// r at an instant for a glide of so many samples, 1 where that is 0 or
    /// less: the samples since the change over the glide, within u(|Δ| + 1/2)
    /// of the exact count and the quotient within u; it may round to 1 just
    /// before the ramp is over ([`LevelRamp::over`]).
    fn progress(&self, at: Instant, glide: f64) -> f64 {
        if glide <= 0.0 {
            return 1.0;
        }
        at.samples_since(self.start).at_least(0.0) / glide
    }

    /// The instant at which it ends for a glide of so many samples, its r
    /// reaching 1 there, the glide after the change (MATH §4.7); none where the
    /// glide is 0 or less. The change acting at a sample's instant, r is 1
    /// there exactly: the glide splits exactly into the instant's whole
    /// samples and its fraction, which [`Instant::samples_since`] sums back.
    fn end(&self, glide: f64) -> Option<Instant> {
        if glide <= 0.0 {
            return None;
        }
        self.start.after(glide)
    }

    /// Whether it is over at an instant: from its end on ([`LevelRamp::end`]),
    /// and at once for a glide of 0 or less. At a sample's instant that is
    /// where its r is 1 or more.
    fn over(&self, at: Instant, glide: f64) -> bool {
        glide <= 0.0 || self.end(glide).is_some_and(|end| at >= end)
    }

    /// The ramp that takes an operator's offset from one side of a change to
    /// the other at an instant, its envelope there and the end level given
    /// (MATH §4.7): none where both sides are silent, where the glide is 0 or
    /// less, and where the side that is silent leaves the operator's T at or
    /// below the end level at the change, so that the change acts at once.
    fn between(
        before: Option<f64>,
        after: Option<f64>,
        envelope: &Envelope,
        at: Instant,
        end: f64,
        glide: f64,
    ) -> Option<Self> {
        if glide <= 0.0 {
            return None;
        }
        match (before, after) {
            (Some(before), Some(after)) => Some(Self {
                start: at,
                difference: finite(after - before),
                silent: None,
            }),
            (Some(before), None) => {
                let level = envelope.level(at, before).filter(|&level| level > end)?;
                let target = finite(before + (end - level));
                Some(Self {
                    start: at,
                    difference: finite(target - before),
                    silent: Some(target),
                })
            }
            (None, Some(after)) => {
                let level = envelope.level(at, after).filter(|&level| level > end)?;
                let from = finite(after + (end - level));
                Some(Self {
                    start: at,
                    difference: finite(after - from),
                    silent: None,
                })
            }
            (None, None) => None,
        }
    }
}

/// What a voice keeps of each operator.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Operator {
    /// Its phase θ in turns, reduced, as the sum of two binary64 (MATH §2.5).
    phase: (f64, f64),
    /// Its envelope (MATH §4).
    envelope: Envelope,
    /// Its offset O at the note's onset (MATH §3.2), none where it is silent;
    /// under `scaling.key = pitch` it is taken anew at each instant instead.
    offset: Option<f64>,
    /// The ramp of a change of its offset under way (MATH §4.7).
    ramp: Option<LevelRamp>,
    /// Its switch's factor.
    switch: Ramp,
    /// Its phase's advance a sample where the voice has come to, at which it runs on
    /// once its note has ended (MATH §2.5).
    step: f64,
}

impl Operator {
    /// That of a voice that has had no note, from an instant on: its phase at 0,
    /// its envelope at rest, silent, its switch on.
    fn new(at: Instant) -> Self {
        Self {
            phase: (0.0, 0.0),
            envelope: Envelope::new(&RESTING, SILENT, at),
            offset: None,
            ramp: None,
            switch: Ramp::settled(true, at),
            step: 0.0,
        }
    }
}

/// What moves a voice's pitch: its pitch envelope and its portamento.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Motion {
    /// The pitch envelope (MATH §5).
    envelope: PitchEnvelope,
    /// The portamento (MATH §7.3).
    portamento: Portamento,
}

impl Motion {
    /// That of a voice that has had no note, from an instant on: its pitch
    /// envelope at rest at its centre, and no glide.
    fn new(at: Instant) -> Self {
        Self {
            envelope: PitchEnvelope::new(&CENTRED, at),
            portamento: Portamento::Still,
        }
    }

    /// Its states taken to an instant from where they are: past the ends of the pitch envelope's
    /// segments and the portamento's changes up to there.
    fn at(mut self, at: Instant, context: &Context<'_>) -> Self {
        self.take(|end| end <= at, context);
        self.portamento.advance(at);
        self
    }

    /// Takes its states past what ends at a place in a quantum or before it.
    fn pass(&mut self, quantum: Quantum, place: f64, context: &Context<'_>) {
        self.take(|end| quantum.place(end) <= place, context);
        self.portamento.pass(quantum, place);
    }

    /// Ends the pitch envelope's segments whose ends are over.
    fn take(&mut self, over: impl Fn(Instant) -> bool, context: &Context<'_>) {
        let parameters = &context.patch.pitch_envelope;
        while self.envelope.end().is_some_and(&over) {
            let before = self.envelope.stage();
            self.envelope.next(parameters, context.configuration.sample_rate);
            if self.envelope.stage() == before {
                break;
            }
        }
    }
}

/// What one of a voice's operators gives at an instant, as MATH §16's suites
/// read it through a probe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    /// Its phase θ in turns where the voice has come to, after the events there.
    pub phase: f64,
    /// Its gain g at the instant (MATH §3.4, §7.2, §8.5).
    pub gain: f64,
    /// Its level T at the instant, its offset O included and the amplitude
    /// modulation not, as its envelope's piece of law at the voice's last
    /// instant gives it there, an end of a segment between them not taken;
    /// none where it is silent.
    pub level: Option<f64>,
    /// Its pitch in octaves at the instant, log₂ of its frequency over its
    /// ratio in the ratio mode and of its frequency in the fixed mode (MATH
    /// §2.2, §2.3).
    pub pitch: f64,
    /// Its envelope's stage at the voice's last instant (MATH §4).
    pub stage: Stage,
    /// The instant at which its envelope's piece of law began, by the voice's
    /// last instant: its segment, its hold or its rest, or a change.
    pub since: Instant,
}

/// What an operator of a voice does at an instant, for whoever shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Working {
    /// Its gain g (MATH §3.4, §7.2, §8.5).
    pub gain: f64,
    /// Its level T less the one that its envelope's highest level would give it at the same
    /// offset, E(99) + O − 4256 (MATH §3.3), in steps: −∞ where it is silent.
    pub level: f64,
}

impl Working {
    /// What one does that nobody hears.
    pub const SILENT: Self = Self {
        gain: 0.0,
        level: f64::NEG_INFINITY,
    };
}

/// What moves a voice's pitch at an instant, as MATH §16's suites read it
/// through a probe: its pitch envelope's level, the envelope's stage and the
/// instant at which its piece began (MATH §5), and the wave ℓ and the fade w
/// of the LFO that the voice takes, its part's or its own (§6.2, §6.4, §6.5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controls {
    /// The pitch envelope's level in octaves.
    pub pitch_envelope: f64,
    /// The pitch envelope's stage.
    pub pitch_stage: Stage,
    /// The instant at which the pitch envelope's piece began.
    pub pitch_since: Instant,
    /// ℓ.
    pub wave: f64,
    /// w.
    pub fade: f64,
}

/// The state of a voice that its signals keep: its note, its keys, its
/// operators, and what moves its pitch.
#[derive(Debug, Clone)]
struct State {
    /// The note it plays, none before its first.
    note: Option<Note>,
    /// k′, the note's key after transposition (MATH §2.1).
    transposed: f64,
    /// kₛ at the note's onset: the scaling key under `key` and `onset-pitch`,
    /// and k′ with the per-note pitch, from which it moves, under `pitch`
    /// (MATH §2.6).
    scaling: f64,
    /// The per-note pitch in keys that it had at its onset, from which `onset-pitch` takes
    /// that key.
    own: f64,
    /// Whether its key or the sustain pedal holds it.
    held: bool,
    /// Where its last note ended (MATH §13.3), none while it sounds.
    ended: Option<Instant>,
    /// Its own LFO under `lfo.scope = voice` (MATH §6.5).
    lfo: Option<Lfo>,
    /// Its operators, OP1 first.
    operators: Vec<Operator>,
    /// What moves its pitch.
    motion: Motion,
}

/// An operator's offset O at a scaling key and a velocity (MATH §3.2), none
/// where it is silent.
fn offset_of(operator: &CompiledOperator, key: f64, velocity: f64) -> Option<f64> {
    let scaling = keyboard_scaling(distance(key, operator.break_point), operator.left, operator.right);
    offset(operator.output_level, scaling, operator.velocity_sensitivity, velocity)
}

/// An operator's frequency ratio over the engine's rate and whether it is in
/// the fixed mode, its ratio 1 there.
fn rated(operator: &CompiledOperator, sample_rate: f64) -> (f64, bool) {
    match operator.mode {
        Mode::Ratio => (finite(operator.ratio / sample_rate), false),
        Mode::Fixed => (finite(1.0 / sample_rate), true),
    }
}

/// The scaling key at a note's onset under `scaling.key = onset-pitch` (MATH §2.6): the key of
/// 12-TET's scale at the pitch of k′ with the per-note pitch added, or under
/// `tuning.modulation = keys` at that of k′ and so many keys, the two the same under 12-TET.
fn onset(place: Place<'_>, per_note: f64, configuration: &Configuration) -> f64 {
    match configuration.modulation {
        Modulation::Keys if place.tuning().is_some() => place.moved(per_note).measured(),
        _ => finite(place.measured() + per_note),
    }
}

/// A phase in turns run on for so many samples at a step a sample, reduced to
/// [0, 1) (MATH §2.5): θ + step·Δ, the product formed exactly as the sum of two
/// binary64 by a fused multiply–add and its whole turns taken away, as the
/// LFO's phase is (`crate::lfo`), within 3u + 2u²·|step·Δ| turns of its value
/// at the binary64 step and Δ; a step of 2⁵² turns or more, a whole number of
/// turns, leaves the phase where it is.
fn run_on(turns: f64, step: f64, samples: f64) -> f64 {
    if step.abs() >= STILL {
        return turns;
    }
    let (high, low) = two_product(step, samples.at_least(0.0));
    if !high.is_finite() {
        return turns;
    }
    let whole = high.floor();
    let part = (high - whole) + (low + turns);
    part - part.floor()
}

/// The glide of a switch's factor in samples, `param.level_glide_s` at the
/// engine's rate.
fn glide(context: &Context<'_>) -> f64 {
    finite(context.configuration.level_glide_s * context.configuration.sample_rate)
}

/// A voice's portamento, taken to an instant, after a change there of TIME or
/// of the glissando (MATH §7.3): none where the new TIME makes no glide, the
/// glide taking its target there; a glissando turned on starts its glide and
/// its key at the pitch there, one turned off leaves its glide to start at the
/// key heard, and otherwise the glide is re-anchored there at the new speed,
/// a glissando keeping its progress.
fn retimed(
    portamento: Portamento,
    at: Instant,
    place: Place<'_>,
    function: &CompiledFunction,
    configuration: &Configuration,
) -> Portamento {
    let Some(speed) = function.portamento_speed else {
        return Portamento::Still;
    };
    let rate = configuration.sample_rate;
    match portamento {
        Portamento::Still => Portamento::Still,
        Portamento::Glide(mut glide) if !function.glissando => {
            glide.set_speed(at, speed, rate);
            Portamento::Glide(glide)
        }
        Portamento::Glide(glide) => {
            let keys = Portamento::Glide(glide).reached(at, place);
            Portamento::Glissando(Glissando::new(at, keys, speed, rate))
        }
        Portamento::Glissando(mut glissando) if function.glissando => {
            glissando.set_speed(at, speed, rate, place);
            Portamento::Glissando(glissando)
        }
        Portamento::Glissando(glissando) => {
            let keys = glissando.sounding(place);
            Portamento::Glide(match configuration.modulation {
                Modulation::Pitch => Glide::new(at, place.octaves(keys), speed, Unit::Octaves, rate),
                Modulation::Keys => Glide::new(at, keys, speed, Unit::Keys, rate),
            })
        }
    }
}

impl State {
    /// Whether it holds a context's patch's operators.
    fn holds(&self, context: &Context<'_>) -> bool {
        context.patch.operators.len() <= self.operators.len()
    }

    /// Whether it sounds: it plays a note that has not ended, and holds its
    /// patch's operators.
    fn sounds(&self, context: &Context<'_>) -> bool {
        self.note.is_some() && self.ended.is_none() && self.holds(context)
    }

    /// Takes its operators' phases on by so many samples at their speeds where it is, which is
    /// all of its state that is not a law of the time.
    fn skip(&mut self, samples: f64) {
        for operator in &mut self.operators {
            operator.phase = (run_on(operator.phase.0, operator.step, samples), 0.0);
        }
    }

    /// k′ in the tuning.
    fn place<'c>(&self, context: &Context<'c>) -> Place<'c> {
        Place::new(self.transposed, context.tuning)
    }

    /// The key of its note after a context's transposition, and the scaling key of its onset
    /// moved with it (MATH §2.1, §2.6).
    fn shifted(&self, key: f64, context: &Context<'_>) -> (f64, f64) {
        let configuration = context.configuration;
        let transposed = transposed_key(
            key,
            context.patch.transpose,
            context.note_shift,
            configuration.transpose_octave,
            context.tuning.period(),
        );
        let moved = match configuration.scaling_key {
            ScalingKey::Key | ScalingKey::Pitch => transposed - self.transposed,
            ScalingKey::OnsetPitch => {
                let there = |key: f64| onset(Place::new(key, context.tuning), self.own, configuration);
                there(transposed) - there(self.transposed)
            }
        };
        (transposed, finite(self.scaling + finite(moved)))
    }

    /// Takes its key after transposition, the scaling key of its onset and its operators' offsets to
    /// where its numbers on their way have them ([`State::follow`]).
    fn shift(&mut self, slopes: &Slopes, context: &Context<'_>) {
        let Some(note) = self.note else {
            return;
        };
        let shifts = slopes.moved_of_voice().any(own::TRANSPOSE..=own::NOTE_SHIFT);
        if shifts {
            (self.transposed, self.scaling) = self.shifted(note.key, context);
        }
        for (k, compiled) in context.patch.operators.iter().enumerate() {
            if shifts || slopes.moved(k).any(of::OUTPUT_LEVEL..=of::VELOCITY_SENSITIVITY) {
                self.operators[k].offset = offset_of(compiled, self.scaling, note.velocity);
            }
        }
    }

    /// Takes a note that sounds from one of its part's contexts to another at an instant, at which
    /// its motion comes from one to the other: its keys, its offsets, in ramps, and its envelopes,
    /// re-anchored where their parameters or their rates' key change (MATH §2.1, §2.6, §4.7, §5).
    fn move_between(
        &mut self,
        at: Instant,
        (before, mut after): (Motion, Motion),
        (old, new): (&Context<'_>, &Context<'_>),
    ) {
        let Some(note) = self.note else {
            return;
        };
        let configuration = new.configuration;
        let rate = configuration.sample_rate;
        let (transposed, scaling) = self.shifted(note.key, new);
        if old.patch.pitch_envelope != new.patch.pitch_envelope {
            after.envelope.change(at, &new.patch.pitch_envelope, rate);
        }
        let key = self.rates_key(at, before, old);
        let glide = glide(new);
        for (k, compiled) in new.patch.operators.iter().enumerate() {
            let offset = self.offset_at(k, at, before, old);
            let was = (self.transposed, self.scaling);
            let previous = self.law(&old.patch.operators[k], was, at, before, old);
            let next = self.law(compiled, (transposed, scaling), at, after, new);
            let operator = &mut self.operators[k];
            if next.map(f64::to_bits) != previous.map(f64::to_bits) {
                operator.ramp = LevelRamp::between(offset, next, &operator.envelope, at, END, glide);
            }
            operator.offset = offset_of(compiled, scaling, note.velocity);
        }
        self.motion = after;
        self.transposed = transposed;
        self.scaling = scaling;
        let moved = self.rates_key(at, after, new);
        for (k, compiled) in new.patch.operators.iter().enumerate() {
            if old.patch.operators[k].envelope != compiled.envelope || !same(moved, key) {
                self.operators[k]
                    .envelope
                    .change(at, &compiled.envelope, &configuration.envelope, moved);
            }
        }
        self.pass_ends(at, new);
    }

    /// The keys that the bend and the per-note pitch add to its note at an instant (MATH §2.4,
    /// §7.1).
    fn keys(&self, at: Instant, context: &Context<'_>) -> f64 {
        context.hands().map_or_else(
            || finite(context.bend + self.note.map_or(0.0, |note| note.per_note)),
            |hands| hands.at(at).1,
        )
    }

    /// The LFO that it follows: its own, or its part's.
    fn lfo<'s>(&'s self, context: &Context<'s>) -> &'s Lfo {
        self.lfo.as_ref().unwrap_or(context.lfo)
    }

    /// The LFO's modulation of the pitch at an instant, σ(PMS)·D·ℓ in octaves
    /// (MATH §2.4).
    fn modulated(&self, at: Instant, context: &Context<'_>) -> f64 {
        let (patch, lfo) = (context.patch, self.lfo(context));
        let depth = modulation(patch.lfo.pitch_depth, lfo.fade(at), context.given(at).pitch).value;
        finite(finite(patch.pitch_sensitivity * depth) * lfo.wave(at, patch.lfo.wave))
    }

    /// The constant part c of an operator's pitch over a sample in octaves
    /// (MATH §2.2–§2.4): in the ratio mode the key's pitch, its detune there and the master tune;
    /// in the fixed mode its fixed pitch. Each sum rounds within u of itself.
    fn constant(&self, k: usize, context: &Context<'_>) -> f64 {
        let operator = &context.patch.operators[k];
        match operator.mode {
            Mode::Ratio => {
                let key = context.tuning.pitch(self.transposed);
                finite(finite(key + detune(operator.detune, key)) + context.master_tune)
            }
            Mode::Fixed => operator.fixed_pitch,
        }
    }

    /// An operator's pitch in octaves at an instant (MATH §2.2–§2.5), log₂ of
    /// its frequency over its ratio in the ratio mode and of its frequency in
    /// the fixed mode: its constant c with the bend, the per-note pitch and the LFO's pitch
    /// there and, in the ratio mode, the pitch envelope's level and the portamento's offset
    /// ([`State::moved_at`]), each sum within u of itself.
    fn pitch(&self, k: usize, at: Instant, context: &Context<'_>) -> f64 {
        self.pitch_from(k, at, self.motion, context)
    }

    /// An operator's pitch at an instant (see [`State::pitch`]) from a state
    /// of what moves the pitch at or before it.
    fn pitch_from(&self, k: usize, at: Instant, motion: Motion, context: &Context<'_>) -> f64 {
        self.pitched(k, self.moved_at(at, motion, context), context)
    }

    /// The voice's moving part λ of the pitch at an instant by its laws, from a state of
    /// what moves the pitch at or before it, in the ratio mode and in the fixed mode, which
    /// each of its operators takes beside its constant.
    fn moved_at(&self, at: Instant, motion: Motion, context: &Context<'_>) -> (f64, f64) {
        self.moved_from(self.transposed, at, motion, context)
    }

    /// [`State::moved_at`] of a note at another key after transposition than its own.
    fn moved_from(&self, transposed: f64, at: Instant, motion: Motion, context: &Context<'_>) -> (f64, f64) {
        let modulated = self.modulated(at, context);
        let motion = motion.at(at, context);
        let place = Place::new(transposed, context.tuning);
        let keys = self.keys(at, context);
        let (slid, moved) = match context.configuration.modulation {
            Modulation::Keys if place.tuning().is_some() => {
                let there = finite(keys + motion.portamento.reached(at, place));
                (place.octaves(keys), place.octaves(there))
            }
            _ => {
                let slid = finite(keys / 12.0);
                (slid, finite(slid + motion.portamento.octaves(at, place)))
            }
        };
        let level = motion.envelope.level(at);
        (finite(finite(level + moved) + modulated), finite(slid + modulated))
    }

    /// An operator's pitch at λ in the ratio mode and in the fixed mode.
    fn pitched(&self, k: usize, (ratio, fixed): (f64, f64), context: &Context<'_>) -> f64 {
        let moved = match context.patch.operators[k].mode {
            Mode::Ratio => ratio,
            Mode::Fixed => fixed,
        };
        finite(self.constant(k, context) + moved)
    }

    /// The rates' key kᴿ at an instant (MATH §2.6) from a state of what moves
    /// the pitch there: under `frequency` the key of 12-TET's scale at the pitch of k′
    /// ([`Place::measured`]) and twelve keys an octave of the
    /// pitch envelope's level and the portamento's offset; under `level` the scaling key,
    /// which under `scaling.key = pitch` moves with the pitch.
    fn rates_key(&self, at: Instant, motion: Motion, context: &Context<'_>) -> f64 {
        match context.configuration.rate_key {
            RateKey::Frequency => {
                let place = self.place(context);
                let octaves = finite(motion.envelope.level(at) + motion.portamento.octaves(at, place));
                finite(12.0_f64.mul_add(octaves, place.measured()))
            }
            RateKey::Level if context.configuration.scaling_key == ScalingKey::Pitch => {
                self.pitch_key(self.transposed, at, motion, context)
            }
            RateKey::Level => self.scaling,
        }
    }

    /// The scaling key kₛ at an instant under `scaling.key = pitch` (MATH
    /// §2.6), from a state of what moves the pitch at or before it, of a note at a key after
    /// transposition: the key of 12-TET's scale at the note's pitch there, with all that moves
    /// it but the master tune.
    fn pitch_key(&self, transposed: f64, at: Instant, motion: Motion, context: &Context<'_>) -> f64 {
        let (octaves, _) = self.moved_from(transposed, at, motion, context);
        finite(12.0_f64.mul_add(octaves, Place::new(transposed, context.tuning).measured()))
    }

    /// The offset O that an operator's parameters give at a key after transposition and the
    /// scaling key of its onset and an instant (MATH §3.2, §2.6), none where it is silent: at
    /// that scaling key under `key` and `onset-pitch`, and under `pitch` at the one that moves
    /// with the pitch, from a state of what moves the pitch at or before the instant.
    fn law(
        &self,
        compiled: &CompiledOperator,
        (transposed, scaling): (f64, f64),
        at: Instant,
        motion: Motion,
        context: &Context<'_>,
    ) -> Option<f64> {
        let note = self.note?;
        let key = match context.configuration.scaling_key {
            ScalingKey::Pitch => self.pitch_key(transposed, at, motion, context),
            ScalingKey::Key | ScalingKey::OnsetPitch => scaling,
        };
        offset_of(compiled, key, note.velocity)
    }

    /// The offset O that an operator's parameters give it at an instant (MATH
    /// §3.2, §2.6), none where it is silent: its offset at the note's onset, or
    /// under `scaling.key = pitch` its offset at the scaling key there, from a
    /// state of what moves the pitch at or before it.
    fn offset_law(&self, k: usize, at: Instant, motion: Motion, context: &Context<'_>) -> Option<f64> {
        if context.configuration.scaling_key == ScalingKey::Pitch {
            let key = (self.transposed, self.scaling);
            self.law(context.patch.operators.get(k)?, key, at, motion, context)
        } else {
            self.operators.get(k)?.offset
        }
    }

    /// An operator's offset O at an instant (MATH §3.2, §2.6, §4.7), none where
    /// it is silent: what its parameters give it there ([`State::offset_law`]);
    /// while a change's ramp is under way, that offset less (1 − r) times the
    /// ramp's difference, the ramp's own target standing for it where the
    /// operator falls silent.
    fn offset_at(&self, k: usize, at: Instant, motion: Motion, context: &Context<'_>) -> Option<f64> {
        let law = self.offset_law(k, at, motion, context);
        let Some(ramp) = self.operators.get(k)?.ramp else {
            return law;
        };
        let glide = glide(context);
        if ramp.over(at, glide) {
            return law;
        }
        let target = ramp.silent.or(law)?;
        Some(finite(target - (1.0 - ramp.progress(at, glide)) * ramp.difference))
    }

    /// An operator's level T at an instant from a state of it, its offset O
    /// included (MATH §3.3), none where it is silent.
    fn level(&self, k: usize, operator: &Operator, at: Instant, motion: Motion, context: &Context<'_>) -> Option<f64> {
        let offset = self.offset_at(k, at, motion, context)?;
        operator.envelope.level(at, offset)
    }

    /// An operator's gain at an instant from a state of it (MATH §3.4, §7.2, §8.5): 0 where
    /// it is silent, else the gain of its level lowered by the amplitude modulation and the
    /// EG bias, times its switch's factor.
    fn gain(
        &self,
        k: usize,
        operator: &Operator,
        (at, kept): (Instant, f64),
        motion: Motion,
        context: &Context<'_>,
    ) -> f64 {
        let configuration = context.configuration;
        let Some(level) = self.level(k, operator, at, motion, context) else {
            return 0.0;
        };
        let sensitivity = context.patch.operators[k].amplitude_sensitivity;
        let lowered = lowering(configuration.am_max_steps, sensitivity, kept);
        finite(gain(finite(level - lowered)) * operator.switch.factor(at, glide(context)))
    }

    /// What the LFO's wave at a value and depths of the controllers leave an operator of its
    /// amplitude at an instant (MATH §7.2, [`kept`]), which each of its operators takes by its
    /// own sensitivity.
    fn kept(&self, depths: &Depths, at: Instant, wave: f64, context: &Context<'_>) -> f64 {
        let fade = self.lfo(context).fade(at);
        let depth = modulation(context.patch.lfo.amplitude_depth, fade, depths.amplitude);
        kept(depths.bias, depth, wave)
    }

    /// What the LFO and the controllers leave an operator of its amplitude at an instant.
    fn kept_at(&self, at: Instant, context: &Context<'_>) -> f64 {
        let wave = self.lfo(context).wave(at, context.patch.lfo.wave);
        self.kept(&context.given(at), at, wave, context)
    }

    /// Passes the ends of its operators' segments that an event at an instant, just
    /// acted, has put there, an attack to a target below its jump's level among them
    /// (MATH §4.3, §4.5, §4.7), so that what follows them holds there (§0.3): [`ENDS`] of
    /// each at most. A key-off's segment 3 needs none passed: the rest after it goes on
    /// by its law.
    fn pass_ends(&mut self, at: Instant, context: &Context<'_>) {
        let (patch, configuration) = (context.patch, context.configuration);
        let key = self.rates_key(at, self.motion, context);
        for (k, compiled) in patch.operators.iter().enumerate() {
            let offset = self.offset_at(k, at, self.motion, context).unwrap_or(SILENT);
            let envelope = &mut self.operators[k].envelope;
            for _ in 0..ENDS {
                if !envelope.pass(at, &compiled.envelope, &configuration.envelope, key, || offset) {
                    break;
                }
            }
        }
    }
}

/// What scales a voice's output beside its graph: its note's volume (MATH §14) and the fade of
/// a voice that another part took (§13.2).
#[derive(Debug, Clone, Copy)]
struct Scale {
    /// The note's volume, on the way that the last event gave it (MATH §7.1).
    volume: Way,
    /// Where its fade started, another part having taken it, none since its last note's
    /// key-on.
    fading: Option<Instant>,
}

impl Scale {
    /// None: a volume of 1 and no fade.
    const NONE: Self = Self {
        volume: Way::still(1.0),
        fading: None,
    };
}

/// What `output.carrier_normalization` divides a graph's sum by (MATH §8.2): 1, which
/// leaves it as it is, or its carriers' count or that count's square root, switched off
/// or not.
fn divisor(plan: &Plan, normalization: Normalization) -> f64 {
    let carriers = count_f64(u64::try_from(plan.carriers().len()).unwrap_or(u64::MAX));
    match normalization {
        Normalization::Count if carriers > 0.0 => carriers,
        Normalization::SqrtCount if carriers > 0.0 => carriers.sqrt(),
        Normalization::None | Normalization::Count | Normalization::SqrtCount => 1.0,
    }
}

/// One voice of a part (MATH §13), a slot that keeps what its last note
/// leaves for the next (§13.2).
#[derive(Debug, Clone)]
pub struct Voice {
    /// What its signals keep.
    state: State,
    /// What its loops feed back where it has come to (MATH §9.5, §9.6).
    loops: Loops,
    /// The graph that it plays (MATH §8.3), its room taken when the engine is
    /// prepared: under `graph.algorithm_scope = voice` its part's at its notes'
    /// key-ons, under `patch` its part's at its new notes' and at the changes of
    /// its patch while it plays.
    plan: Plan,
    /// What scales its output beside its graph.
    scale: Scale,
    /// What its last stretch of time says of its next.
    hint: Hint,
    /// Those of its numbers that are on their way to new values (MATH §0.8).
    lines: Lines,
}

impl Voice {
    /// A voice of so many operators that has had no note, from an instant on: its memory
    /// taken now, as the engine is prepared and never on the audio thread (MATH §13.1), or
    /// none where it cannot be had.
    #[must_use]
    pub fn new(operators: usize, at: Instant) -> Option<Self> {
        Some(Self {
            state: State {
                note: None,
                transposed: 0.0,
                scaling: 0.0,
                own: 0.0,
                held: false,
                ended: None,
                lfo: None,
                operators: filled(operators, Operator::new(at))?,
                motion: Motion::new(at),
            },
            loops: Loops::new(operators)?,
            plan: Plan::room(operators)?,
            scale: Scale::NONE,
            hint: Hint::new(operators)?,
            lines: Lines::new(operators)?,
        })
    }

    /// Takes it back to a voice that has had no note, from an instant on, as
    /// [`Voice::new`] gives it (MATH §0.3).
    pub fn reset(&mut self, at: Instant) {
        let Self {
            state,
            loops,
            plan,
            scale,
            hint,
            lines,
        } = self;
        let State {
            note,
            transposed,
            scaling,
            own,
            held,
            ended,
            lfo,
            operators,
            motion,
        } = state;
        *note = None;
        *transposed = 0.0;
        *scaling = 0.0;
        *own = 0.0;
        *held = false;
        *ended = None;
        *lfo = None;
        operators.fill(Operator::new(at));
        *motion = Motion::new(at);
        loops.reset();
        plan.clear();
        *scale = Scale::NONE;
        hint.renew();
        lines.clear();
    }

    /// Takes it on from a place in a quantum to another ([`Voice::go_on`]) by itself.
    pub fn sound(
        &mut self,
        quantum: Quantum,
        (from, until): (f64, f64),
        context: &Context<'_>,
        (desk, left): (&mut Desk, &mut u64),
        mut give: impl FnMut(&Panel, &[Eight]),
    ) {
        let mut place = from;
        while !self.go_on(quantum, (&mut place, until), context, (desk, left), &mut give) {
            desk.step();
        }
    }

    /// Takes it on from a place in a quantum to another, from where it has come: `give` takes
    /// its output at the nodes of each panel of that time, the panel's start in the quantum and
    /// its length. It ends on the way where its note does (MATH §13.3), at the instant at which
    /// its last carrier falls below [`END`]'s level or at which its fade is over, and is silent
    /// from there on. Of the panels that may still be taken in the quantum so many are left: a
    /// stretch of time that asks for more is silent (MATH §11.2), and so is what is left of the
    /// quantum once they are gone, over which its phases go on at their speeds there.
    ///
    /// Whether it has come there. Otherwise its loops wait for steps on its desk ([`Desk::waiting`]),
    /// after which it is to go on.
    pub fn go_on(
        &mut self,
        quantum: Quantum,
        (place, until): (&mut f64, f64),
        context: &Context<'_>,
        (desk, left): (&mut Desk, &mut u64),
        mut give: impl FnMut(&Panel, &[Eight]),
    ) -> bool {
        while *place < until && self.state.sounds(context) {
            if self.scale.fading.is_some() && glide(context) <= 0.0 {
                // It is over where it begins.
                self.end(quantum.at(*place));
                break;
            }
            if *left == 0 {
                self.state.skip(until - *place);
                self.follow((quantum.at(*place), quantum.at(until)), context, None);
                if until >= Quantum::END && self.is_over(quantum, until, context) {
                    self.end(quantum.at(until));
                }
                break;
            }
            let start = *place;
            let end = self.lines.end(quantum, (start, until));
            let mut course = Course {
                state: &mut self.state,
                plan: &self.plan,
                loops: &mut self.loops,
                hint: &mut self.hint,
                scale: &self.scale,
            };
            let own = self.lines.context(context);
            let Some(end) = course.go_on(quantum, (start, end), &own, (desk, left), &mut give) else {
                return false;
            };
            *place = end;
            self.follow((quantum.at(start), quantum.at(end)), context, Some(desk));
            if let Some(lfo) = self.state.lfo.as_mut() {
                lfo.settle(quantum.at(end));
            }
            if self.is_over(quantum, end, context) {
                self.end(quantum.at(end));
            }
        }
        true
    }

    /// Takes its numbers that are on their way to an instant to which it has come from another, and
    /// with them what it keeps of them ([`State::follow`]).
    fn follow(&mut self, (from, at): (Instant, Instant), context: &Context<'_>, desk: Option<&Desk>) {
        if !self.lines.any() {
            return;
        }
        self.lines.take(at, context);
        let (slopes, now) = (self.lines.slopes(), self.lines.context(context));
        self.state.follow((from, at), (slopes, &now), desk);
    }

    /// Whether its note is over at a place in a quantum to which it has come (MATH §13.3): its
    /// fade has come to 0, or no key or pedal holds it, and each carrier of its graph is switched
    /// off, its factor at 0, or in segment 3 or the rest after it with its level, O included and
    /// the amplitude modulation not, at or below [`END`]'s.
    fn is_over(&self, quantum: Quantum, place: f64, context: &Context<'_>) -> bool {
        let (state, glide) = (&self.state, glide(context));
        let context = &self.lines.context(context);
        let faded = |start: Instant| start.after(glide).is_none_or(|end| quantum.place(end) <= place);
        if self.scale.fading.is_some_and(faded) {
            return true;
        }
        let at = quantum.at(place);
        !state.held
            && self.plan.carriers().iter().all(|&carrier| {
                let operator = &state.operators[carrier];
                let off = operator.switch.line(at, glide, 0.0) == (0.0, 0.0);
                let released = matches!(operator.envelope.stage(), Stage::Segment(3) | Stage::Resting);
                off || (released && state.falls_silent(carrier, at, context))
            })
    }

    /// What its loops keep where it has come to (MATH §9.5), as MATH §16's suites read it.
    #[must_use]
    pub const fn loops(&self) -> &Loops {
        &self.loops
    }

    /// The note it plays or played last, none before its first.
    #[must_use]
    pub const fn note(&self) -> Option<Note> {
        self.state.note
    }

    /// k′, the key of its note after transposition and the note shift (MATH
    /// §2.1).
    #[must_use]
    pub const fn transposed(&self) -> f64 {
        self.state.transposed
    }

    /// Whether its key or the sustain pedal holds it.
    #[must_use]
    pub const fn held(&self) -> bool {
        self.state.held
    }

    /// Where its last note ended (MATH §13.3), none while it sounds and before
    /// its first note.
    #[must_use]
    pub const fn ending(&self) -> Option<Instant> {
        self.state.ended
    }

    /// The stage of an operator's envelope, none beyond its operators.
    #[must_use]
    pub fn stage(&self, operator: usize) -> Option<Stage> {
        self.state.operators.get(operator).map(|state| state.envelope.stage())
    }

    /// The level of its pitch envelope in octaves at an instant at or after its
    /// last sample's end (MATH §5).
    #[must_use]
    pub fn pitch_envelope(&self, at: Instant, context: &Context<'_>) -> f64 {
        let motion = self.state.motion.at(at, &self.lines.context(context));
        motion.envelope.level(at)
    }

    /// What moves its pitch at an instant at or after its last sample's end,
    /// before its next sample, as MATH §16's suites read it: its pitch
    /// envelope taken to the instant through the ends of its segments, and the
    /// LFO that it takes there; none before its first note.
    #[must_use]
    pub fn controls(&self, at: Instant, context: &Context<'_>) -> Option<Controls> {
        let (state, context) = (&self.state, &self.lines.context(context));
        if state.note.is_none() || !state.holds(context) {
            return None;
        }
        let envelope = state.motion.at(at, context).envelope;
        let lfo = state.lfo(context);
        Some(Controls {
            pitch_envelope: envelope.level(at),
            pitch_stage: envelope.stage(),
            pitch_since: envelope.start(),
            wave: lfo.wave(at, context.patch.lfo.wave),
            fade: lfo.fade(at),
        })
    }

    /// The pitch of its note at an instant at or after its last sample's end, log₂ of its
    /// frequency in hertz with all that moves it: that of an operator of the ratio 1 without a
    /// detune (MATH §2.2–§2.5); none before its first note.
    #[must_use]
    pub fn pitch(&self, at: Instant, context: &Context<'_>) -> Option<f64> {
        let (state, context) = (&self.state, &self.lines.context(context));
        state.note?;
        let key = finite(context.tuning.pitch(state.transposed) + context.master_tune);
        let (moved, _) = state.moved_at(at, state.motion, context);
        Some(finite(key + moved))
    }

    /// Gives a function what each of its operators does, by its index, at an instant at or after its
    /// last sample's end, before its next sample, the envelopes by their pieces of law at its last
    /// instant: nothing before its first note.
    pub fn working(&self, at: Instant, context: &Context<'_>, mut each: impl FnMut(usize, Working)) {
        let (state, context) = (&self.state, &self.lines.context(context));
        if state.note.is_none() || !state.holds(context) {
            return;
        }
        let (motion, kept) = (state.motion.at(at, context), state.kept_at(at, context));
        for (k, operator) in state.operators.iter().enumerate().take(context.patch.operators.len()) {
            let highest = state.offset_at(k, at, motion, context).zip(level::envelope(99.0));
            let highest = highest.map(|(offset, highest)| level::total(highest, offset));
            let own = state.level(k, operator, at, motion, context).zip(highest);
            let own = Working {
                gain: state.gain(k, operator, (at, kept), motion, context),
                level: own.map_or(f64::NEG_INFINITY, |(own, highest)| finite(own - highest)),
            };
            each(k, own);
        }
    }

    /// What an operator gives at an instant at or after its last sample's end,
    /// before its next sample: its θ and its envelope's stage at its last
    /// instant, and its gain, level and pitch at the instant, the gain and the
    /// level from its envelope's piece of law at its last instant, as MATH
    /// §16's suites read them; none beyond its operators or before its first
    /// note.
    #[must_use]
    pub fn probe(&self, k: usize, at: Instant, context: &Context<'_>) -> Option<Probe> {
        let (state, context) = (&self.state, &self.lines.context(context));
        if state.note.is_none() || !state.holds(context) {
            return None;
        }
        let operator = state.operators.get(k)?;
        context.patch.operators.get(k)?;
        let motion = state.motion.at(at, context);
        Some(Probe {
            phase: operator.phase.0 + operator.phase.1,
            gain: state.gain(k, operator, (at, state.kept_at(at, context)), motion, context),
            level: state.level(k, operator, at, motion, context),
            pitch: state.pitch(k, at, context),
            stage: operator.envelope.stage(),
            since: operator.envelope.start(),
        })
    }

    /// A note's key-on at an instant (MATH §4.5, §2.5, §13.2), the part's m-th
    /// note, from 0: its key after transposition and its scaling key; the
    /// pitch envelope from L4 (§5) and the portamento that the part gives it
    /// (§7.3); under `lfo.scope = voice` its own LFO from there (§6.5); each
    /// operator's offset, its phase as OSC KEY SYNC and `osc.free_phase_start`
    /// say, and its envelope's segment 0 from where it is.
    ///
    /// A voice taken while it sounds goes on from where it is: its envelopes
    /// from their levels, its phases without OSC KEY SYNC, and its feedback
    /// from its state (§9.5). A new voice, whose last note has ended or that
    /// has had none, starts its envelopes from T(L4) at the new offsets, its
    /// phases without OSC KEY SYNC run on from its last note's end at their
    /// last increments, and its feedback anew (§9.5, §9.6), its switches where
    /// its patch has them (§8.5). The note's offsets act at
    /// once, a change's ramp under way ending there (§4.7), and under
    /// `graph.algorithm_scope = voice` the voice takes its part's graph, the
    /// feedback state of each operator whose component that alters starting
    /// anew where it sounds (§8.3). Nothing for a voice without room for the
    /// patch. The numbers that go along a host's lines it has as they are there, and goes
    /// along with them (§0.8).
    pub fn key_on(&mut self, at: Instant, note: Note, portamento: Portamento, nth: u64, context: &Context<'_>) {
        let state = &mut self.state;
        let scoped = context.configuration.algorithm_scope == AlgorithmScope::Voice;
        // A graph is taken under voice scope at every key-on, and under patch
        // scope at a new voice's.
        let takes = scoped || state.note.is_none() || state.ended.is_some();
        if !state.holds(context) || (takes && !self.plan.has_room_for(context.patch.plan.operators())) {
            return;
        }
        self.lines.start(at, context);
        let plan = &context.patch.plan;
        let context = &self.lines.context(context);
        let (patch, configuration) = (context.patch, context.configuration);
        let ended = state.ended.take();
        let fresh = state.note.is_none() || ended.is_some();
        state.transposed = transposed_key(
            note.key,
            patch.transpose,
            context.note_shift,
            configuration.transpose_octave,
            context.tuning.period(),
        );
        state.scaling = match configuration.scaling_key {
            ScalingKey::Key => state.transposed,
            ScalingKey::OnsetPitch | ScalingKey::Pitch => onset(state.place(context), note.per_note, configuration),
        };
        (state.note, state.own) = (Some(note), note.per_note);
        self.scale.fading = None;
        state.held = true;
        state
            .motion
            .envelope
            .key_on(at, &patch.pitch_envelope, configuration.sample_rate);
        state.motion.portamento = portamento;
        state.lfo = (configuration.lfo_scope == LfoScope::Voice).then(|| {
            let lfo = &patch.lfo;
            let own = (lfo.speed, lfo.delay);
            Lfo::of_voice(context.lfo, at, lfo.sync, own, context.streams.voices, nth)
        });
        for (k, (operator, compiled)) in state.operators.iter_mut().zip(&patch.operators).enumerate() {
            operator.offset = offset_of(compiled, state.scaling, note.velocity);
            operator.ramp = None;
            if fresh {
                operator.switch = Ramp::settled(compiled.on, at);
            }
            operator.phase = if patch.key_sync {
                (0.0, 0.0)
            } else {
                match configuration.free_phase_start {
                    FreePhaseStart::Continue => ended.map_or(operator.phase, |end| {
                        let turns = operator.phase.0 + operator.phase.1;
                        (run_on(turns, operator.step, at.samples_since(end)), 0.0)
                    }),
                    FreePhaseStart::Zero => (0.0, 0.0),
                    FreePhaseStart::Random => {
                        let number = u64::try_from(k + 1).unwrap_or(u64::MAX);
                        let stream = Streams::note(context.streams.phases, nth);
                        (random::phase(random::value(stream, number)), 0.0)
                    }
                }
            };
        }
        let key = state.rates_key(at, state.motion, context);
        for (k, compiled) in patch.operators.iter().enumerate() {
            let offset = state.offset_at(k, at, state.motion, context).unwrap_or(SILENT);
            let operator = &mut state.operators[k];
            if fresh {
                operator.envelope = Envelope::new(&compiled.envelope, offset, at);
            }
            operator
                .envelope
                .key_on(at, &compiled.envelope, &configuration.envelope, key, offset);
        }
        state.pass_ends(at, context);
        // What the key-on does to its feedback.
        if takes {
            if !fresh {
                plan.changed(&self.plan, |loops| self.loops.renew(loops));
            }
            self.plan.copy_from(plan);
        }
        if fresh {
            self.loops.reset();
        }
        self.hint.renew();
    }

    /// The note's key-off at an instant, once neither its key nor the sustain
    /// pedal holds it (MATH §4.5): each envelope's segment 3 from where it is,
    /// and the pitch envelope's (§5). Nothing where no key holds it.
    pub fn key_off(&mut self, at: Instant, context: &Context<'_>) {
        let (state, context) = (&mut self.state, &self.lines.context(context));
        if !state.sounds(context) || !state.held {
            return;
        }
        let (patch, configuration) = (context.patch, context.configuration);
        state.held = false;
        let key = state.rates_key(at, state.motion, context);
        for (k, compiled) in patch.operators.iter().enumerate() {
            let offset = state.offset_at(k, at, state.motion, context).unwrap_or(SILENT);
            state.operators[k]
                .envelope
                .key_off(at, &compiled.envelope, &configuration.envelope, key, offset);
        }
        state
            .motion
            .envelope
            .key_off(at, &patch.pitch_envelope, configuration.sample_rate);
    }

    /// An operator switch acting at an instant (MATH §8.5): its factor moves
    /// from where it is toward 1 or 0 over `param.level_glide_s`; a switch to
    /// where it moves already changes nothing.
    pub fn switch(&mut self, at: Instant, operator: usize, on: bool, context: &Context<'_>) {
        let glide = glide(context);
        if let Some(state) = self.state.operators.get_mut(operator)
            && on != state.switch.on
        {
            state.switch = Ramp {
                from: state.switch.factor(at, glide),
                on,
                start: at,
            };
        }
    }

    /// A change of its note's per-note pitch kₙₒₜₑ, in keys (DESIGN §7.3), at the
    /// instant of the sample at which it acts: the operators' pitches take it
    /// from there on (MATH §2.2–§2.4), the phases going on (§4.7), and under
    /// `scaling.key = pitch` the scaling key with it (§2.6), while
    /// `onset-pitch` keeps the one at the onset. Nothing for a voice that does
    /// not sound.
    pub fn set_per_note(&mut self, per_note: f64, context: &Context<'_>) {
        let state = &mut self.state;
        if !state.sounds(context) {
            return;
        }
        if let Some(note) = state.note.as_mut() {
            note.per_note = per_note;
        }
    }

    /// The key of 12-TET's scale at which its pitch lies at an instant, from which a glide of
    /// the part's portamento starts (MATH §2.6, §7.3): that of its key after transposition
    /// ([`Place::measured`]) and twelve keys an octave of its portamento's offset there, its
    /// glide taken to the instant from where it is, as the walk takes it; and under
    /// `tuning.modulation = keys` the key itself that the glide has reached (§2.1);
    /// none before its first note. The fused step rounds within u of itself,
    /// beside the offset's error (`crate::portamento`) and the key's.
    #[must_use]
    pub fn heard(&self, at: Instant, context: &Context<'_>) -> Option<f64> {
        let portamento = self.portamento(at, context)?;
        let place = self.state.place(context);
        Some(finite(match context.configuration.modulation {
            Modulation::Pitch => 12.0_f64.mul_add(portamento.octaves(at, place), place.measured()),
            Modulation::Keys => place.key() + portamento.reached(at, place),
        }))
    }

    /// The LFO of its own that `lfo.scope = voice` gives it from its first note on (MATH §6.5).
    #[must_use]
    pub const fn own_lfo(&self) -> Option<&Lfo> {
        self.state.lfo.as_ref()
    }

    /// What it takes of its part where it has come to: its numbers that are on their way as they
    /// are there (MATH §0.8).
    #[must_use]
    pub fn there<'c>(&'c self, context: &Context<'c>) -> Context<'c> {
        self.lines.context(context)
    }

    /// Its portamento at an instant (MATH §7.3), taken there from where it is,
    /// as the walk takes it, so that a glissando that goes on toward another
    /// target keeps its progress; none before its first note.
    #[must_use]
    pub fn portamento(&self, at: Instant, context: &Context<'_>) -> Option<Portamento> {
        let state = &self.state;
        state.note?;
        Some(state.motion.at(at, &self.lines.context(context)).portamento)
    }

    /// A change of its note's key at an instant without a key event (MATH
    /// §7.3): a poly part's follow, which takes a voice whose key is up toward
    /// another note's pitch, its own per-note pitch kept, and a mono part's
    /// change of its sounding key, which gives the per-note pitch of the key
    /// that sounds now. Its key after transposition becomes the new key's, its
    /// portamento from there on the one given, and its envelopes, its pitch
    /// envelope and its phases go on; under `scaling.key = pitch` its scaling
    /// key moves with its pitch, the other two keeping the onset's (§2.6).
    /// Nothing before its first note.
    pub fn retarget(
        &mut self,
        at: Instant,
        key: f64,
        per_note: Option<f64>,
        portamento: Portamento,
        context: &Context<'_>,
    ) {
        let (state, context) = (&mut self.state, &self.lines.context(context));
        let Some(note) = state.note.as_mut() else {
            return;
        };
        note.key = key;
        if let Some(per_note) = per_note {
            note.per_note = per_note;
        }
        state.transposed = transposed_key(
            key,
            context.patch.transpose,
            context.note_shift,
            context.configuration.transpose_octave,
            context.tuning.period(),
        );
        let mut motion = state.motion.at(at, context);
        motion.portamento = portamento;
        state.motion = motion;
    }

    /// A change of its part's compiled patch at an instant (MATH §0.3, §4.7,
    /// §5, §8.3, §8.5), the part's context before the change, `old`, and after
    /// it, `new`. A voice that has had a note: its switches move toward the
    /// new patch's (§8.5), and its portamento takes a new TIME or glissando
    /// from the pitch there (§7.3). One that sounds besides: its key after
    /// transposition moves with the transpose and the note shift, and its
    /// scaling key with it (§2.1, §2.6), while one that does not keeps the
    /// pitch where it was; each operator whose offset's law changes ramps
    /// from its offset there to the new law's over `param.level_glide_s`, in
    /// T, through [`END`]'s level from or to silence (§4.7); each
    /// envelope whose parameters or rates' key change, and the pitch envelope
    /// where its own do, are re-anchored there (§4.7, §5); its own LFO takes a
    /// new speed or DELAY under `lfo.scope = voice` (§6.1, §6.5); and under
    /// `graph.algorithm_scope = patch` the feedback state of each operator
    /// whose component the new graph alters starts anew, while under `voice`
    /// the voice keeps its graph (§8.3). What was on its way to a new value is there (§0.8).
    /// Nothing for a voice that has had no note, nor for one without room for either patch.
    pub fn change(&mut self, at: Instant, old: &Context<'_>, new: &Context<'_>) {
        self.take_up(at, (old, new), None);
    }

    /// New values of its part's parameters at an instant, or of its note's own, the part's context
    /// before them, `old`, and after them, `new` (MATH §0.8): each number that differs goes to its
    /// new value in a straight line from where it is, and the rest is there at once, as
    /// [`Voice::change`] has it. For a voice that does not sound all of it is.
    pub fn turn(&mut self, at: Instant, old: &Context<'_>, new: &Context<'_>, pace: Pace) {
        self.take_up(at, (old, new), Some(pace));
    }

    /// A change of its part's context at an instant, of its numbers at a pace, or of a whole patch,
    /// which has none.
    fn take_up(&mut self, at: Instant, (old, new): (&Context<'_>, &Context<'_>), pace: Option<Pace>) {
        let mut lines = core::mem::replace(&mut self.lines, Lines::NONE);
        let some = lines.any();
        // Nothing moves of a voice that does not sound.
        let sounds = self.state.sounds(old) && self.state.sounds(new);
        let line = pace.unwrap_or_else(|| Pace::own(new.configuration));
        lines.turn(at, (old, new), sounds.then_some(line), pace.is_none());
        let was = if some { lines.before(old) } else { *old };
        let plans = (&old.patch.plan, &new.patch.plan);
        self.change_between(at, (&was, &lines.context(new)), plans, pace);
        self.lines = lines;
    }

    /// A change between two of its part's contexts at an instant, whose plans come apart, by a
    /// whole patch, with no pace ([`Voice::change`]), or by new values ([`Voice::turn`]).
    fn change_between(
        &mut self,
        at: Instant,
        (old, new): (&Context<'_>, &Context<'_>),
        (old_plan, new_plan): (&Plan, &Plan),
        pace: Option<Pace>,
    ) {
        if self.state.note.is_none() || !self.state.holds(old) || !self.state.holds(new) {
            return;
        }
        for (k, compiled) in new.patch.operators.iter().enumerate() {
            self.switch(at, k, compiled.on, new);
        }
        let state = &mut self.state;
        let configuration = new.configuration;
        let before = state.motion.at(at, old);
        let mut after = before;
        let (from, to) = (&old.patch.function, &new.patch.function);
        if (from.portamento_speed, from.glissando) != (to.portamento_speed, to.glissando) {
            after.portamento = retimed(after.portamento, at, state.place(old), to, configuration);
        }
        if let Portamento::Glissando(glissando) = &mut after.portamento
            && !core::ptr::eq(old.tuning, new.tuning)
        {
            glissando.retune(at, [state.place(old), state.place(new)]);
        }
        if !state.sounds(new) {
            state.motion = after;
            return;
        }
        state.move_between(at, (before, after), (old, new));
        if let Some(lfo) = state.lfo.as_mut() {
            let (was, is) = (&old.patch.lfo, &new.patch.lfo);
            if let Some(pace) = pace {
                if !same(was.speed, is.speed) {
                    lfo.set_speed(at, is.speed, pace);
                }
                if !same(was.delay, is.delay) {
                    lfo.set_delay(at, is.delay, pace);
                }
            } else {
                lfo.take(at, Some(new.lfo), (is.speed, is.delay));
            }
        }
        if configuration.algorithm_scope == AlgorithmScope::Patch
            && old_plan != new_plan
            && self.plan.has_room_for(new_plan.operators())
        {
            // The new graph, and the feedback of each stage that it alters anew.
            new_plan.changed(old_plan, |loops| self.loops.renew(loops));
            self.plan.copy_from(new_plan);
            self.hint.renew();
        }
    }

    /// The graph that it plays (MATH §8.3): its own under
    /// `graph.algorithm_scope = voice`, its part's under `patch`.
    #[must_use]
    pub const fn graph(&self) -> &Plan {
        &self.plan
    }

    /// The level T at an instant of its loudest carrier, its offset O included
    /// and the amplitude modulation not, as `voice.steal = quietest` compares
    /// voices (MATH §13.2); −∞ where every carrier is silent, or for a voice
    /// that does not sound.
    #[must_use]
    pub fn loudest(&self, at: Instant, context: &Context<'_>) -> f64 {
        let (state, context) = (&self.state, &self.lines.context(context));
        if !state.sounds(context) {
            return f64::NEG_INFINITY;
        }
        self.graph()
            .carriers()
            .iter()
            .filter_map(|&carrier| {
                let operator = state.operators.get(carrier)?;
                state.level(carrier, operator, at, state.motion, context)
            })
            .fold(f64::NEG_INFINITY, f64::at_least)
    }

    /// Records the end of its note at an instant (MATH §13.3): it sounds no
    /// more, and its phases run on from there at their last increments until
    /// its next note (§2.5).
    pub fn end(&mut self, at: Instant) {
        self.state.ended = Some(at);
        self.state.held = false;
    }

    /// The volume with which its note starts, or with which a mono part goes on to it, a
    /// factor of its output that is there at once (MATH §14).
    pub const fn set_volume(&mut self, volume: f64) {
        self.scale.volume = Way::still(volume);
    }

    /// Gives its note another volume at an instant, to which it goes in a straight line (MATH
    /// §7.1, §14).
    pub fn move_volume(&mut self, at: Instant, volume: f64, pace: Pace) {
        self.scale.volume.turn(at, volume, pace);
    }

    /// Starts its fade at an instant, another part having taken it (MATH
    /// §13.2): its evaluations from that instant on scale its output by the
    /// fade, until its next note's key-on.
    pub fn fade(&mut self, at: Instant) {
        self.scale.fading = Some(at);
    }
}

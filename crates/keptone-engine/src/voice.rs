// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! One voice of a part (docs/MATH.md §1, §13): the note that it plays, its
//! operators' phases, envelopes, offsets and switches, the pitch envelope and
//! the portamento that move its pitch, its own LFO under `lfo.scope = voice`,
//! and its graph's evaluation at each engine sample. A voice is a slot of its
//! part (§13.2): it keeps what its last note leaves, its phases, for the next.
//!
//! A sample is taken in three steps, as MATH §0.3 orders them.
//! [`Voice::advance`] integrates the sample by the laws that held over it:
//! each operator's phase by its increment over the sample's pieces (§2.5),
//! each envelope run over the sample at the rates' key (§4.7), the pitch
//! envelope and the portamento taken to the sample's end, and the
//! relaxation's lags (§9.6), which take θ and g at instants within the sample
//! from the voice's states at its start run over the part of the sample up to
//! each ([`Voice::within`]). Then the events of the sample's instant act:
//! [`Voice::key_on`], [`Voice::key_off`], [`Voice::switch`], and
//! [`Voice::change`], a new patch of its part. Then
//! [`Voice::output`] gives the voice's output there, its carriers' sum as
//! `output.carrier_normalization` scales it (§14). [`Voice::jets`] gives that
//! output with its first two derivatives in time, which the engine takes just
//! before and just after an event to band-limit the jumps that the event
//! makes (§10.10).
//!
//! An operator's gain at an instant is its envelope's level T with its offset
//! O (§3.3), 0 where that lies below the end level of `eg.end_db` (§4.6,
//! §13.4), lowered by the
//! amplitude modulation and the EG bias (§7.2), through the gain law (§3.4),
//! and times its switch's factor (§8.5). Its pitch in the ratio mode is the
//! key's with its detune, the bend, the per-note pitch, the master tune and
//! the pieces' pitch envelope, LFO and portamento (§2.2, §2.4); in the fixed
//! mode, its fixed pitch with the bend, the per-note pitch and the LFO's
//! pitch (§2.3). The bend, the per-note pitch and the portamento are intervals of
//! the pitch under `tuning.modulation = pitch`, and under `keys` they take the note
//! through the keys of its tuning (§2.1, [`crate::keyed`]), which gives the same in
//! 12-TET. tests/voice.rs checks the voice against the laws that it composes, each of
//! which its own tests check.

use core::cmp::Ordering;
use core::f64::consts::LN_2;
use core::ops::Range;

use keptone_math::MinMax;
use keptone_math::eft::two_product;
use keptone_math::kapteyn::Table;
use keptone_math::room::{each, empty, filled};
use keptone_model::voice::Mode;

use crate::binary64::{count_f64, finite, same};
use crate::compile::{CompiledFunction, CompiledOperator, CompiledPatch};
use crate::configuration::{
    AlgorithmScope, Configuration, Feedback, FeedbackModel, FreePhaseStart, LfoScope, Modulation, Normalization,
    RateKey, ScalingKey,
};
use crate::control::{kept, lowering, lowering_jet, modulation, trembles};
use crate::eg::end_level;
use crate::eg::envelope::{self, CORNERS, Corner, Cut, ENDS, End, Envelope, OffsetRamp, SILENT, Stage};
use crate::graph::evaluation::{Jump, Kapteyn, Lag, Memory, Plan, Recorded, Returned, Room, Sampled, Series};
use crate::jet::Jet;
use crate::keyed::Through;
use crate::level::{Grade, OffsetLaw, gain};
use crate::lfo::Lfo;
use crate::peg::{self, PitchEnvelope};
use crate::pieces::{
    self, Discontinuity, KeyPiece, Keys, Moving, Parts, Portamento, Signals, copied, rates_from, slid,
};
use crate::pitch::phase::Phase;
use crate::pitch::{detune, frequency, transposed_key};
use crate::portamento::{Glide, Glissando, Unit};
use crate::positions::{Depths, Hands, Side, Way, Ways, movement};
use crate::random::{self, Streams};
use crate::slide::{self, Slide, Slides};
use crate::time::Instant;
use crate::tuning::{Place, Tuning};

mod steady;
use steady::Steady;
pub(crate) use steady::{Bench, RUN};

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
    /// How many times an event has changed what a part gives its voices: what a voice
    /// keeps from one sample to the next so as not to compute it again holds while
    /// the count is the one at which it was made, so that a context that differs in
    /// anything else needs another count.
    pub changes: u64,
    /// The part's compiled patch.
    pub patch: &'a CompiledPatch,
    /// The engine's configuration.
    pub configuration: &'a Configuration,
    /// The tuning (MATH §2.1).
    pub tuning: &'a Tuning,
    /// The table of the Kapteyn coefficients, where the band-limited form of
    /// a self-loop can apply (MATH §9.5).
    pub series: Option<&'a Table>,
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
    /// The part's random streams (MATH §6.3).
    pub streams: Streams,
}

impl<'a> Context<'a> {
    /// What moves the controllers, none where each has come to rest.
    fn hands(&self) -> Option<Hands<'a>> {
        let configuration = self.configuration;
        self.ways.moving.then(|| Hands {
            function: &self.patch.function,
            ways: self.ways,
            length: movement(configuration),
        })
    }

    /// What the controllers give at an instant, and the slide there, how far the bend and
    /// the per-note pitch lie from where they go, in octaves (MATH §7.1, [`Hands::at`]).
    #[must_use]
    pub fn given(&self, at: Instant) -> (Depths, f64) {
        self.hands().map_or((self.depths, 0.0), |hands| hands.at(at))
    }

    /// AMD, where the LFO's amplitude modulation reaches an operator, whose AMS is not 0
    /// (MATH §7.2).
    fn tremolo(&self) -> Option<f64> {
        let patch = self.patch;
        let mut sensitivities = patch.operators.iter().map(|operator| operator.amplitude_sensitivity);
        let reaches = self.configuration.am_max_steps != 0.0 && sensitivities.any(|sensitivity| sensitivity != 0.0);
        reaches.then_some(patch.lfo.amplitude_depth)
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

    /// The factor at an instant as a jet on the side after it (MATH §10.10):
    /// its slope ±1/glide while it moves toward 1 or 0, up to its ramp's end
    /// ([`Ramp::end`]), and 0 from there on or where it acts at once. The end's
    /// instant says which, as the factor may round to 1 or 0 just before it.
    /// At the end itself `before` gives the side: the slope ±1/glide on the
    /// side before it and 0 on the side after, the factor's value as it is
    /// there on both.
    fn jet(&self, at: Instant, glide: f64, before: Option<bool>) -> Jet {
        let factor = self.factor(at, glide);
        let moving = before.unwrap_or_else(|| self.end(glide).is_some_and(|end| at < end));
        if !moving {
            return Jet::constant(factor);
        }
        let step = finite(1.0 / glide);
        Jet::line(factor, if self.on { step } else { -step })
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
/// operator falls silent, the offset at which its T lay at the end level of
/// `eg.end_db` at the change; from r = 1 on, the new parameters' offset.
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

/// Which of an operator's laws change at an instant, and for each, on which
/// side of it a jet there is taken (MATH §4.6, §4.7, §8.5, §10.10): of its
/// switch's ramp and of the ramp of its offset that a change made, whether it
/// is the side before the ramp's end, none for a ramp that does not end there,
/// whose side its progress gives; and whether it sounds on the side, its T at
/// or above the end level of `eg.end_db`, as its envelope's corners up to
/// there say, none where they are not found, where T itself decides.
#[derive(Debug, Clone, Copy, Default)]
struct Sides {
    /// Its switch's ramp's (§8.5).
    switch: Option<bool>,
    /// The ramp of its offset that a change made (§4.7).
    offset: Option<bool>,
    /// Whether it sounds (§4.6).
    sounding: Option<bool>,
    /// How its offset goes in its scaling key (§3.2), none where that is not
    /// known, where the key there and the way that it goes say.
    grade: Option<Grade>,
}

/// What a voice keeps of each operator.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Operator {
    /// Its phase θ (MATH §2.5).
    phase: Phase,
    /// Its envelope (MATH §4).
    envelope: Envelope,
    /// Its offset O at the note's onset (MATH §3.2), none where it is silent;
    /// under `scaling.key = pitch` it is taken anew at each instant instead.
    offset: Option<f64>,
    /// The ramp of a change of its offset under way (MATH §4.7).
    ramp: Option<LevelRamp>,
    /// Its switch's factor.
    switch: Ramp,
    /// Its phase's increment over the last sample that the voice integrated,
    /// at which its phase runs on once its note has ended (MATH §2.5).
    step: f64,
}

impl Operator {
    /// That of a voice that has had no note, from an instant on: its phase at 0,
    /// its envelope at rest, silent, its switch on.
    fn new(at: Instant) -> Self {
        Self {
            phase: Phase::ZERO,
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

    /// Its states taken to an instant from where they are, as the walk takes
    /// them within a sample ([`pieces::advance`]).
    fn at(mut self, at: Instant, context: &Context<'_>) -> Self {
        pieces::advance(
            &mut self.envelope,
            &context.patch.pitch_envelope,
            &mut self.portamento,
            at,
            context.configuration.sample_rate,
        );
        self
    }
}

/// What one of a voice's operators gives at an instant, as MATH §16's suites
/// read it through a probe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    /// Its phase θ in turns at the voice's last instant, after the events
    /// there.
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
/// operators now and at the last sample's start, and what moves its pitch.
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
    /// Its operators as they were at the last sample's start.
    saved: Vec<Operator>,
    /// What moves its pitch.
    motion: Motion,
    /// What moved it at the last sample's start.
    saved_motion: Motion,
    /// The last sample's start.
    from: Instant,
    /// The parts of a span of the last sample.
    span_parts: Parts,
    /// The rates' key over it.
    span_keys: Keys,
}

/// The signals that move a voice's pitch, as they are at an instant (MATH
/// §2.4), toward k′ in the tuning and through its keys, where the note goes so, the LFO's
/// the voice's own or its part's, with the highest of the voice's operators' constants.
fn signals<'s>(
    motion: Motion,
    (place, through): (Place<'s>, Option<Through<'s>>),
    lfo: &'s Lfo,
    context: &Context<'s>,
    highest: f64,
) -> Signals<'s> {
    let patch = context.patch;
    Signals {
        pitch_envelope: motion.envelope,
        pitch_parameters: &patch.pitch_envelope,
        portamento: motion.portamento,
        place,
        through,
        lfo,
        wave: patch.lfo.wave,
        sensitivity: patch.pitch_sensitivity,
        depth: patch.lfo.pitch_depth,
        tremolo: context.tremolo(),
        controllers: context.depths,
        hands: context.hands(),
        sample_rate: context.configuration.sample_rate,
        highest,
    }
}

/// The rates' key over a span of so many samples from an instant (MATH §2.6,
/// §4.7), the signals as they are at its start and the scaling key's base, with the bend
/// beside it, given ([`State::base`]): under `frequency` the pitch envelope's and the portamento's pieces
/// from k′ in its tuning; under `level` with
/// `scaling.key = pitch` the pitch's pieces from the base, the LFO's among
/// them; and under `level` otherwise the base, holding still.
fn rates_keys(
    keys: &mut Keys,
    (scaling, bend): (f64, f64),
    from: Instant,
    samples: f64,
    signals: &Signals<'_>,
    context: &Context<'_>,
) {
    let configuration = context.configuration;
    match configuration.rate_key {
        RateKey::Frequency => keys.span(
            from,
            samples,
            signals.place,
            signals.pitch_envelope,
            signals.pitch_parameters,
            signals.portamento,
            configuration.sample_rate,
        ),
        RateKey::Level if configuration.scaling_key == ScalingKey::Pitch => {
            keys.pitch_span(from, samples, scaling, bend, signals);
        }
        RateKey::Level => keys.hold_over(scaling, samples),
    }
}

/// An operator's offset O as a function of its scaling key at a velocity (MATH
/// §3.2).
const fn offset_in_key(operator: &CompiledOperator, velocity: f64) -> OffsetLaw {
    OffsetLaw {
        output_level: operator.output_level,
        break_point: operator.break_point,
        left: operator.left,
        right: operator.right,
        sensitivity: operator.velocity_sensitivity,
        velocity,
    }
}

/// An operator's offset O at a scaling key and a velocity (MATH §3.2), none
/// where it is silent.
fn offset_of(operator: &CompiledOperator, key: f64, velocity: f64) -> Option<f64> {
    offset_in_key(operator, velocity).at(key)
}

/// A side of an instant on which a voice's jets are taken (MATH §10.10): how
/// its pitch moves on it, whether the pitch has a discontinuity at the instant,
/// where its value there is the side's own, and whether it is the side before
/// the instant.
#[derive(Clone, Copy)]
struct Aspect {
    /// The pitch's law on the side.
    moving: Moving,
    /// Whether the side takes the law's own values.
    own: bool,
    /// Whether it is the side before.
    before: bool,
    /// λ in the ratio mode and in the fixed mode, the LFO's wave and fade and what the
    /// controllers give as the side takes them.
    pitches: (f64, f64),
    wave: f64,
    fade: f64,
    depths: Depths,
}

/// An operator's increment in turns over a sample's parts, or a span's (MATH
/// §2.5): in the ratio mode at its ratio over the engine's rate, in the fixed
/// mode at 1 over it, its pitch's constant c beside the parts' λ; the parts'
/// increments summed in their order, each sum within u of itself.
fn increment(parts: &Parts, operator: &CompiledOperator, constant: f64, sample_rate: f64) -> f64 {
    let (ratio, fixed) = rated(operator, sample_rate);
    parts.increment(ratio, constant, fixed)
}

/// An operator's increment in turns over a run of a sample's parts, added to a
/// sum, as [`increment`] sums them all ([`Parts::increment_over`]).
fn increment_over(
    parts: &Parts,
    run: Range<usize>,
    sum: f64,
    operator: &CompiledOperator,
    constant: f64,
    sample_rate: f64,
) -> f64 {
    let (ratio, fixed) = rated(operator, sample_rate);
    parts.increment_over(run, sum, ratio, constant, fixed)
}

/// An operator's frequency ratio over the engine's rate and whether it is in
/// the fixed mode, its ratio 1 there.
fn rated(operator: &CompiledOperator, sample_rate: f64) -> (f64, bool) {
    match operator.mode {
        Mode::Ratio => (finite(operator.ratio / sample_rate), false),
        Mode::Fixed => (finite(1.0 / sample_rate), true),
    }
}

/// The scaling key at a note's onset under `scaling.key = onset-pitch`, and its base under
/// `pitch` without the bend (MATH §2.6): the key of 12-TET's scale at the pitch of k′ with
/// the per-note pitch added, or under `tuning.modulation = keys` at that of k′ and so many
/// keys, the two the same under 12-TET.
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
/// turns, leaves the phase where it is, as [`Phase::advance`] does.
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

    /// k′ in the tuning.
    fn place<'c>(&self, context: &Context<'c>) -> Place<'c> {
        Place::new(self.transposed, context.tuning)
    }

    /// The keys that the bend and the per-note pitch add to its note where they go.
    fn moved(&self, context: &Context<'_>) -> f64 {
        finite(context.bend + self.note.map_or(0.0, |note| note.per_note))
    }

    /// A key after transposition in the tuning, and the note's way from it through the tuning's
    /// keys, where the bend, the per-note pitch and the portamento take it along one (MATH
    /// §2.1).
    fn way<'c>(&self, transposed: f64, context: &Context<'c>) -> (Place<'c>, Option<Through<'c>>) {
        let place = Place::new(transposed, context.tuning);
        let through = Through::new(place, self.moved(context), context.configuration.modulation);
        (place, through)
    }

    /// [`State::way`] from k′.
    fn ways<'c>(&self, context: &Context<'c>) -> (Place<'c>, Option<Through<'c>>) {
        self.way(self.transposed, context)
    }

    /// The scaling key's base and what is added to it beside twelve keys an octave of λ: the
    /// key given and the bend, or where the note goes through its tuning's keys the key of
    /// 12-TET's scale at the pitch where the bend and the per-note pitch go, and nothing.
    fn base(&self, (transposed, scaling): (f64, f64), context: &Context<'_>) -> (f64, f64) {
        let pitch = context.configuration.scaling_key == ScalingKey::Pitch;
        match self.way(transposed, context).1.filter(|_| pitch) {
            Some(through) => (through.rest().measured(), 0.0),
            None => (scaling, context.bend),
        }
    }

    /// The LFO that it follows: its own, or its part's.
    fn lfo<'s>(&'s self, context: &Context<'s>) -> &'s Lfo {
        self.lfo.as_ref().unwrap_or(context.lfo)
    }

    /// The LFO's modulation of the pitch at an instant, σ(PMS)·D·ℓ in octaves
    /// (MATH §2.4), and the slide there, how far the bend and the per-note pitch lie from
    /// where they go (§7.1), in twelfths of a key.
    fn modulated(&self, at: Instant, context: &Context<'_>) -> (f64, f64) {
        let (patch, lfo) = (context.patch, self.lfo(context));
        let (depths, slide) = context.given(at);
        let depth = modulation(patch.lfo.pitch_depth, lfo.fade(at), depths.pitch).value;
        let modulated = finite(finite(patch.pitch_sensitivity * depth) * lfo.wave(at, patch.lfo.wave));
        (modulated, slide)
    }

    /// The constant part c of an operator's pitch over a sample in octaves
    /// (MATH §2.2–§2.4): in the ratio mode the key's pitch with its detune, the
    /// bend, the per-note pitch and the master tune; in the fixed mode its
    /// fixed pitch with the bend and the per-note pitch, the two where they rest or go to,
    /// each twelfths of an octave, or where they take the note through its tuning's keys the
    /// octaves between the key there and its own.
    /// Each sum and the quotient by 12 round within u of themselves.
    fn constant(&self, k: usize, context: &Context<'_>) -> f64 {
        let operator = &context.patch.operators[k];
        let moved = match self.ways(context) {
            (place, Some(_)) => place.octaves(self.moved(context)),
            _ => finite(self.moved(context) / 12.0),
        };
        match operator.mode {
            Mode::Ratio => {
                let key = context.tuning.pitch(self.transposed);
                let detuned = finite(key + detune(operator.detune, key));
                finite(finite(detuned + moved) + context.master_tune)
            }
            Mode::Fixed => finite(operator.fixed_pitch + moved),
        }
    }

    /// An operator's pitch in octaves at an instant (MATH §2.2–§2.5), log₂ of
    /// its frequency over its ratio in the ratio mode and of its frequency in
    /// the fixed mode: its constant c with, in the ratio mode, the pitch
    /// envelope's level and the portamento's offset there, and the LFO's pitch with the
    /// slide there ([`State::moved_at`]), each sum within u of itself.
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
        let (modulated, slide) = self.modulated(at, context);
        let motion = motion.at(at, context);
        let (place, through) = self.way(transposed, context);
        let (porta, slide) = slid(place, through.as_ref(), &motion.portamento, slide, at);
        let fixed = finite(modulated + slide);
        let moved = finite(motion.envelope.level(at) + porta);
        (finite(moved + fixed), fixed)
    }

    /// An operator's pitch at λ in the ratio mode and in the fixed mode.
    fn pitched(&self, k: usize, (ratio, fixed): (f64, f64), context: &Context<'_>) -> f64 {
        let moved = match context.patch.operators[k].mode {
            Mode::Ratio => ratio,
            Mode::Fixed => fixed,
        };
        finite(self.constant(k, context) + moved)
    }

    /// An operator's frequency at an instant in cycles an engine sample, its
    /// sign dropped (MATH §9.5), from a state of what moves the pitch at or
    /// before it: its ratio over the engine's rate, or 1 over it in the fixed
    /// mode, times 2 to its pitch there ([`State::pitch_from`],
    /// `crate::pitch::frequency`).
    fn frequency_from(&self, k: usize, at: Instant, motion: Motion, context: &Context<'_>) -> f64 {
        self.frequency_of(k, self.moved_at(at, motion, context), context)
    }

    /// An operator's frequency at λ in the ratio mode and in the fixed mode
    /// ([`State::frequency_from`]).
    fn frequency_of(&self, k: usize, moved: (f64, f64), context: &Context<'_>) -> f64 {
        let operator = &context.patch.operators[k];
        let rate = context.configuration.sample_rate;
        let ratio = match operator.mode {
            Mode::Ratio => finite(operator.ratio / rate),
            Mode::Fixed => finite(1.0 / rate),
        };
        frequency(ratio, self.pitched(k, moved, context)).abs()
    }

    /// The highest of the operators' constants c over a sample, which the walk
    /// takes to keep whole periods below 1023 octaves (`crate::pieces`).
    fn highest(&self, context: &Context<'_>) -> f64 {
        (0..context.patch.operators.len()).fold(f64::MIN, |highest, k| highest.at_least(self.constant(k, context)))
    }

    /// The rates' key kᴿ at an instant (MATH §2.6) from a state of what moves
    /// the pitch there: under `frequency` the key of 12-TET's scale at the pitch of k′
    /// ([`Place::measured`]) and twelve keys an octave of the
    /// pitch envelope's level and the portamento's offset, as
    /// [`Keys::walk`] takes it; under `level` the scaling key, which under
    /// `scaling.key = pitch` moves with the pitch, as [`Keys::pitch_walk`]
    /// takes it.
    fn rates_key(&self, at: Instant, motion: Motion, context: &Context<'_>) -> f64 {
        match context.configuration.rate_key {
            RateKey::Frequency => {
                let place = self.place(context);
                let octaves = finite(motion.envelope.level(at) + motion.portamento.octaves(at, place));
                finite(12.0_f64.mul_add(octaves, place.measured()))
            }
            RateKey::Level if context.configuration.scaling_key == ScalingKey::Pitch => {
                self.pitch_key((self.transposed, self.scaling), at, motion, context)
            }
            RateKey::Level => self.scaling,
        }
    }

    /// The scaling key kₛ at an instant under `scaling.key = pitch` (MATH
    /// §2.6), from a state of what moves the pitch at or before it, of a note at a key after
    /// transposition with the scaling key's base there: the base, k′
    /// and the per-note pitch, with twelve keys an octave of the pitch
    /// envelope's level, the portamento's offset and the LFO's pitch with the slide, and
    /// the bend ([`State::base`]).
    fn pitch_key(&self, key: (f64, f64), at: Instant, motion: Motion, context: &Context<'_>) -> f64 {
        let (octaves, _) = self.moved_from(key.0, at, motion, context);
        let (base, bend) = self.base(key, context);
        finite(finite(12.0_f64.mul_add(octaves, base)) + bend)
    }

    /// The offset O that an operator's parameters give at a key after transposition and its
    /// scaling key's base and an instant (MATH §3.2, §2.6), none where it is silent: at the base
    /// itself under `key` and `onset-pitch`, and under `pitch` at the scaling
    /// key that moves from it, from a state of what moves the pitch at or
    /// before the instant.
    fn law(
        &self,
        compiled: &CompiledOperator,
        key: (f64, f64),
        at: Instant,
        motion: Motion,
        context: &Context<'_>,
    ) -> Option<f64> {
        let note = self.note?;
        let key = match context.configuration.scaling_key {
            ScalingKey::Pitch => self.pitch_key(key, at, motion, context),
            ScalingKey::Key | ScalingKey::OnsetPitch => key.1,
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

    /// The end level of `eg.end_db` as the corners of an operator's envelope
    /// take it over the sample from an instant (MATH §4.6, §4.7, §10.10), with
    /// the ramp that moves its offset there, where a change's is under way, and
    /// its slides over the sample, where its scaling key moves it; none without
    /// slides where the operator is silent.
    fn cut<'s>(
        &self,
        k: usize,
        from: Instant,
        motion: Motion,
        slides: Option<Slides<'s>>,
        context: &Context<'_>,
    ) -> Option<Cut<'s>> {
        if slides.is_none() {
            self.offset_at(k, from, motion, context)?;
        }
        let glide = glide(context);
        let ramp = self.operators.get(k)?.ramp.filter(|ramp| !ramp.over(from, glide));
        Some(Cut {
            level: end_level(context.configuration.end_db),
            ramp: ramp.map(|ramp| {
                let end = ramp.end(glide);
                let law = self.offset_law(k, end.unwrap_or(from), motion, context);
                OffsetRamp {
                    slope: finite(ramp.difference / glide),
                    left: finite((1.0 - ramp.progress(from, glide)) * ramp.difference),
                    end,
                    target: ramp.silent.or(law).unwrap_or(SILENT),
                    silent: if slides.is_some() {
                        ramp.silent.is_some()
                    } else {
                        law.is_none()
                    },
                }
            }),
            slides,
        })
    }

    /// The scaling key kₛ of `scaling.key = pitch` on a side of an instant as a
    /// jet in keys a sample (MATH §2.6, §10.10): there as the output takes it
    /// ([`State::pitch_key`]), or where the side takes its own values twelve keys
    /// an octave of its λ from the base with the bend, and twelve keys an octave
    /// of λ's slope and curvature on the side.
    fn pitch_key_jet(&self, side: &Aspect, at: Instant, motion: Motion, context: &Context<'_>) -> Jet {
        let moving = &side.moving;
        let key = (self.transposed, self.scaling);
        Jet {
            value: if side.own {
                let (base, bend) = self.base(key, context);
                finite(finite(12.0_f64.mul_add(moving.pitch, base)) + bend)
            } else {
                self.pitch_key(key, at, motion, context)
            },
            slope: finite(12.0 * moving.slope),
            curvature: finite(12.0 * moving.curvature),
        }
    }

    /// The offset O that an operator's parameters give it on a side of an instant
    /// as a jet (MATH §3.2, §10.10), none where it is silent: its offset at the
    /// note's onset, which holds still, or under `scaling.key = pitch` its law in
    /// its key at the scaling key's jet there on the side, with the slopes of the
    /// grade by which it goes there, where that is given ([`OffsetLaw::jet_by`]),
    /// or of the one that the key there and the way that it goes say
    /// ([`OffsetLaw::jet`]).
    fn law_jet(
        &self,
        k: usize,
        at: Instant,
        motion: Motion,
        side: &Aspect,
        grade: Option<Grade>,
        context: &Context<'_>,
    ) -> Option<Jet> {
        if context.configuration.scaling_key != ScalingKey::Pitch {
            return self.operators.get(k)?.offset.map(Jet::constant);
        }
        let key = self.pitch_key_jet(side, at, motion, context);
        let law = offset_in_key(context.patch.operators.get(k)?, self.note?.velocity);
        match grade {
            Some(grade) => law.jet_by(key, &grade),
            None => law.jet(key, side.before),
        }
    }

    /// An operator's offset O on a side of an instant as a jet in T steps a
    /// sample, from a state of it (MATH §4.7, §10.10), none where it is silent:
    /// what its parameters give it there ([`State::law_jet`]), and while a
    /// change's ramp moves on the side, that, or the ramp's own target where the
    /// operator falls silent, less (1 − r) times the ramp's difference, whose
    /// slope is the difference over the glide. `ending` gives how the law goes in
    /// its key on the side, and where the ramp ends at the instant, whether this
    /// is the side before its end: that side takes the ramp's slope with r = 1,
    /// its target's value, and the side after the new parameters' offset alone,
    /// as the output takes it there ([`LevelRamp::over`]).
    fn offset_jet(
        &self,
        (k, operator): (usize, &Operator),
        at: Instant,
        motion: Motion,
        side: &Aspect,
        ending: Sides,
        context: &Context<'_>,
    ) -> Option<Jet> {
        let law = self.law_jet(k, at, motion, side, ending.grade, context);
        let Some(ramp) = operator.ramp else {
            return law;
        };
        let glide = glide(context);
        if !ending.offset.unwrap_or_else(|| !ramp.over(at, glide)) {
            return law;
        }
        let target = ramp.silent.map(Jet::constant).or(law)?;
        let left = if ending.offset.is_some() {
            0.0
        } else {
            (1.0 - ramp.progress(at, glide)) * ramp.difference
        };
        Some(Jet {
            value: finite(target.value - left),
            slope: finite(target.slope + finite(ramp.difference / glide)),
            curvature: target.curvature,
        })
    }

    /// An operator's T on a side of an instant as a jet from its envelope there,
    /// at the offset O there (MATH §10.10): its envelope's ([`Envelope::jet`]), or
    /// where its rates' key moves (§2.6), its envelope's at the speed of that key
    /// on the side ([`Envelope::jet_moving`]): under `scaling.rate_key =
    /// frequency` the key of 12-TET's scale at the pitch of k′ and twelve keys an octave of
    /// the pitch envelope's level and the portamento's offset there, and of their slope, the
    /// glide's in the tuning's keys where the note goes through them ([`rates_from`]), and
    /// under `level` with
    /// `scaling.key = pitch` the scaling key's ([`State::pitch_key_jet`]).
    fn envelope_jet(
        &self,
        (k, operator): (usize, &Operator),
        (at, offset): (Instant, f64),
        motion: Motion,
        side: &Aspect,
        context: &Context<'_>,
    ) -> Option<Jet> {
        let configuration = context.configuration;
        let (key, slope) = match configuration.rate_key {
            RateKey::Frequency if self.ways(context).1.is_some() => {
                let motion = motion.at(at, context);
                let place = self.place(context);
                rates_from(at, place, &motion.envelope, &motion.portamento)
            }
            RateKey::Frequency => (
                finite(12.0_f64.mul_add(side.moving.motion, self.place(context).measured())),
                finite(12.0 * side.moving.moved),
            ),
            RateKey::Level if configuration.scaling_key == ScalingKey::Pitch => {
                let key = self.pitch_key_jet(side, at, motion, context);
                (key.value, key.slope)
            }
            RateKey::Level => return operator.envelope.jet(at, offset),
        };
        let parameters = &context.patch.operators[k].envelope;
        operator.envelope.jet_moving(
            (at, offset),
            parameters,
            &configuration.envelope,
            (key, slope, side.before),
        )
    }

    /// An operator's level T at an instant from a state of it, its offset O
    /// included (MATH §3.3), none where it is silent.
    fn level(&self, k: usize, operator: &Operator, at: Instant, motion: Motion, context: &Context<'_>) -> Option<f64> {
        let offset = self.offset_at(k, at, motion, context)?;
        operator.envelope.level(at, offset)
    }

    /// An operator's gain at an instant from a state of it (MATH §3.4, §4.6,
    /// §7.2, §8.5): 0 where it is silent or its level lies below the end level
    /// of `eg.end_db`, else
    /// the gain of its level lowered by the amplitude modulation and the EG
    /// bias, times its switch's factor.
    fn gain(
        &self,
        k: usize,
        operator: &Operator,
        (at, kept): (Instant, f64),
        motion: Motion,
        context: &Context<'_>,
    ) -> f64 {
        let level = self.level(k, operator, at, motion, context);
        Self::gain_of(k, operator, level, kept, at, context)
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
        self.kept(&context.given(at).0, at, wave, context)
    }

    /// An operator's gain at an instant (see [`State::gain`]) from its level
    /// T there, none where it is silent, and what the LFO and the controllers leave it there
    /// ([`State::kept`]): on either side of an edge of the wave or of
    /// a jump of the level, the value on that side (MATH §10.9).
    fn gain_of(
        k: usize,
        operator: &Operator,
        level: Option<f64>,
        kept: f64,
        at: Instant,
        context: &Context<'_>,
    ) -> f64 {
        let Some(level) = level else {
            return 0.0;
        };
        let configuration = context.configuration;
        if level < end_level(configuration.end_db) {
            return 0.0;
        }
        let sensitivity = context.patch.operators[k].amplitude_sensitivity;
        let lowered = lowering(configuration.am_max_steps, sensitivity, kept);
        finite(gain(finite(level - lowered)) * operator.switch.factor(at, glide(context)))
    }

    /// Runs the operators `operators` over the part of the last sample that it
    /// integrated up to τ samples into it, 0 < τ ≤ 1, from their states at the
    /// sample's start, as the sample itself is walked and run (MATH §2.5,
    /// §4.7), as [`State::within_of`] does: `visit` takes the state, each
    /// operator's index and its state there, the instant, and the phase's
    /// increment over that part. Where `increments` gives each operator's
    /// increment over the part, by its index, as the walk of the part would,
    /// the phases take them and the part is not walked again.
    fn spanned(
        &mut self,
        samples: f64,
        operators: impl IntoIterator<Item = usize>,
        increments: Option<&[f64]>,
        context: &Context<'_>,
        mut visit: impl FnMut(&Self, usize, &Operator, Instant, f64),
    ) {
        let (patch, configuration) = (context.patch, context.configuration);
        let known = patch.operators.len().min(self.operators.len());
        let increments = increments.filter(|increments| increments.len() >= known);
        let rate = configuration.sample_rate;
        let from = self.from;
        let at = from.after(samples).unwrap_or(from);
        let start = self.saved_motion;
        let lfo = self.lfo.as_ref().unwrap_or(context.lfo);
        let moving = signals(start, self.ways(context), lfo, context, self.highest(context));
        if increments.is_none() {
            pieces::span(&mut self.span_parts, from, samples, &moving);
        }
        let base = self.base((self.transposed, self.scaling), context);
        rates_keys(&mut self.span_keys, base, from, samples, &moving, context);
        for k in operators.into_iter().filter(|&k| k < known) {
            let compiled = &patch.operators[k];
            let mut operator = self.saved[k];
            let step = match increments {
                Some(increments) => increments[k],
                None => increment(&self.span_parts, compiled, self.constant(k, context), rate),
            };
            operator.phase.advance(step);
            operator.envelope.run(
                from,
                &self.span_keys,
                &compiled.envelope,
                &configuration.envelope,
                |instant| self.offset_at(k, instant, start, context).unwrap_or(SILENT),
                |_| {},
            );
            visit(self, k, &operator, at, step);
        }
    }

    /// Passes the ends of its operators' segments that an event at an instant, just
    /// acted, has put there, an attack to a target below its jump's level among them
    /// (MATH §4.3, §4.5, §4.7), so that the sample there takes what follows them
    /// (§0.3): [`ENDS`] of each at most, as a sample's run takes them. A key-off's
    /// segment 3 needs none passed: the rest after it goes on by its law.
    fn pass_ends(&mut self, at: Instant, context: &Context<'_>) {
        let (patch, configuration) = (context.patch, context.configuration);
        let key = self.rates_key(at, self.motion, context);
        for (k, compiled) in patch.operators.iter().enumerate() {
            let offset = self.offset_at(k, at, self.motion, context).unwrap_or(SILENT);
            let envelope = &mut self.operators[k].envelope;
            for _ in 0..ENDS {
                if envelope.end().is_none_or(|end| end > at) {
                    break;
                }
                envelope.next(&compiled.envelope, &configuration.envelope, key, offset);
            }
        }
    }

    /// Its operators' θ in turns and their gains g at an instant, into `out` by their indices.
    fn values(&self, out: &mut [(f64, f64)], at: Instant, context: &Context<'_>) {
        let there = (at, self.kept_at(at, context));
        for (k, (slot, operator)) in out.iter_mut().zip(&self.operators).enumerate() {
            let gain = self.gain(k, operator, there, self.motion, context);
            *slot = (operator.phase.turns(), gain);
        }
    }

    /// A side of an instant ([`Aspect`]) on which the pitch moves so: with its own values, or
    /// with those that the voice's laws give there, from a state of what moves the pitch at or
    /// before the instant.
    fn aspect(
        &self,
        (moving, own): (Moving, bool),
        before: bool,
        at: Instant,
        motion: Motion,
        context: &Context<'_>,
    ) -> Aspect {
        let (pitches, wave, fade, depths) = if own {
            (
                (moving.pitch, moving.fixed),
                moving.wave,
                moving.fade,
                moving.lines.depths,
            )
        } else {
            let lfo = self.lfo(context);
            (
                self.moved_at(at, motion, context),
                lfo.wave(at, context.patch.lfo.wave),
                lfo.fade(at),
                context.given(at).0,
            )
        };
        Aspect {
            moving,
            own,
            before,
            pitches,
            wave,
            fade,
            depths,
        }
    }

    /// The voice's moving part of the pitch λ at an instant with its slope, on
    /// the side after the instant (MATH §10.10), from a state of what moves the
    /// pitch at or before it: the first piece of a walk from there
    /// ([`pieces::after`]); none where the LFO's corners and edges within a
    /// sample pass `osc.max_pieces`, or its depth moves at a slope beyond
    /// binary64.
    fn moving(&self, at: Instant, motion: Motion, context: &Context<'_>) -> Option<Moving> {
        let lfo = self.lfo(context);
        let signals = signals(motion, self.ways(context), lfo, context, self.highest(context));
        pieces::after(at, &signals, context.configuration.max_pieces)
    }

    /// An operator's θ in turns and its gain g on a side of an instant as jets
    /// (MATH §10.10), from a state of it and of what moves the pitch at or before
    /// the instant, how the pitch moves on the side ([`Aspect`]), and its level's
    /// jet at its offset there given by `level`: θ as [`State::value`] gives it,
    /// its slope the operator's frequency in cycles a sample with its sign, at
    /// its pitch there by its laws ([`State::pitch_from`]), or at its constant c
    /// and the side's own λ, where the pitch jumps there, its curvature that
    /// times ln 2 times λ's slope, the fixed mode's in the fixed mode; g as
    /// [`State::gain`] gives it, of the level's jet, its envelope's
    /// ([`State::envelope_jet`]) or a corner's side, lowered by the amplitude
    /// modulation's jet ([`lowering_jet`]), through the gain law and times its
    /// switch's factor. The modulation takes the LFO's wave and fade and what the
    /// controllers give at the
    /// instant, as the output does, or the side's own, where the pitch has a
    /// discontinuity there, and their slopes on the side, where the pitch's law says on
    /// which side of the corner at which its depth meets its room it lies
    /// ([`Moving::past`]);
    /// `ending`, where the operator's switch's ramp or the ramp of its offset
    /// that a change made ends at the instant, whether this is the side before
    /// its end ([`Ramp::jet`], [`State::offset_jet`]). T's slope and curvature
    /// take the offset's beside the envelope's, whose law takes the offset as it
    /// was at its segment's start (MATH §4.7), where a change's ramp moves it or
    /// the scaling key does under `scaling.key = pitch`.
    #[expect(
        clippy::too_many_arguments,
        reason = "an operator's jets take the voice's state and its pitch there"
    )]
    fn jets_with(
        &self,
        k: usize,
        operator: &Operator,
        at: Instant,
        motion: Motion,
        (side, ending): (&Aspect, Sides),
        context: &Context<'_>,
        level: impl FnOnce(f64) -> Option<Jet>,
    ) -> (Jet, Jet) {
        let (patch, configuration) = (context.patch, context.configuration);
        let compiled = &patch.operators[k];
        let Aspect {
            moving,
            pitches,
            wave,
            fade,
            depths,
            ..
        } = *side;
        let (slope, ratio) = match compiled.mode {
            Mode::Ratio => (moving.slope, finite(compiled.ratio / configuration.sample_rate)),
            Mode::Fixed => (moving.fixed_slope, finite(1.0 / configuration.sample_rate)),
        };
        let speed = frequency(ratio, self.pitched(k, pitches, context));
        let phase = Jet {
            value: operator.phase.turns(),
            slope: speed,
            curvature: finite(finite(speed * LN_2) * slope),
        };
        let level = self
            .offset_jet((k, operator), at, motion, side, ending, context)
            .and_then(|offset| {
                let level = level(offset.value)?;
                Some(Jet {
                    value: level.value,
                    slope: finite(level.slope + offset.slope),
                    curvature: finite(level.curvature + offset.curvature),
                })
            });
        let sounds = |level: &Jet| {
            ending
                .sounding
                .unwrap_or(level.value >= end_level(configuration.end_db))
        };
        let Some(level) = level.filter(sounds) else {
            return (phase, Jet::ZERO);
        };
        let slopes = moving.lines.slopes;
        let lowered = lowering_jet(
            (configuration.am_max_steps, compiled.amplitude_sensitivity),
            patch.lfo.amplitude_depth,
            ([depths.amplitude, slopes.amplitude], [depths.bias, slopes.bias]),
            (
                [wave, moving.wave_slope, moving.wave_curvature],
                [fade, moving.fade_slope],
            ),
            moving.past,
        );
        let factor = operator.switch.jet(at, glide(context), ending.switch);
        (phase, (level - lowered).gain(configuration.discontinuity_band) * factor)
    }

    /// Its operators' θ and g at τ samples into the last sample that it
    /// integrated, into `out` (see [`Voice::within`]).
    fn within(&mut self, samples: f64, out: &mut [(f64, f64)], context: &Context<'_>) {
        let count = context.patch.operators.len().min(out.len()).min(self.operators.len());
        self.within_of(samples, 0..count, out, &mut [], context);
    }

    /// The θ and g of the operators `operators` at τ samples into the last
    /// sample that it integrated, into `out` in their order: at 0 from their
    /// states at the sample's start, at 1 at its end before its events, and
    /// between them from their states at the start run over the part of the
    /// sample up to τ, as the sample itself is walked and run; there, each
    /// phase's increment over that part into `steps` in the same order, as far
    /// as it reaches.
    fn within_of(
        &mut self,
        samples: f64,
        operators: impl IntoIterator<Item = usize>,
        out: &mut [(f64, f64)],
        steps: &mut [f64],
        context: &Context<'_>,
    ) {
        let (patch, configuration) = (context.patch, context.configuration);
        let known = patch.operators.len().min(self.operators.len());
        let rate = configuration.sample_rate;
        let from = self.from;
        let operators = out.iter_mut().zip(operators).filter(|&(_, k)| k < known);
        let value = |state: &Self, k: usize, operator: &Operator, there: (Instant, f64), motion: Motion| {
            let gain = state.gain(k, operator, there, motion, context);
            (operator.phase.turns(), gain)
        };
        if samples <= 0.0 {
            let there = (from, self.kept_at(from, context));
            for (slot, k) in operators {
                *slot = value(self, k, &self.saved[k], there, self.saved_motion);
            }
            return;
        }
        let at = from.after(samples.at_most(1.0)).unwrap_or(from);
        let there = (at, self.kept_at(at, context));
        if samples >= 1.0 {
            for (slot, k) in operators {
                *slot = value(self, k, &self.operators[k], there, self.motion);
            }
            return;
        }
        let start = self.saved_motion;
        let lfo = self.lfo.as_ref().unwrap_or(context.lfo);
        let moving = signals(start, self.ways(context), lfo, context, self.highest(context));
        pieces::span(&mut self.span_parts, from, samples, &moving);
        let base = self.base((self.transposed, self.scaling), context);
        rates_keys(&mut self.span_keys, base, from, samples, &moving, context);
        for (position, (slot, k)) in operators.enumerate() {
            let compiled = &patch.operators[k];
            let mut operator = self.saved[k];
            let step = increment(&self.span_parts, compiled, self.constant(k, context), rate);
            operator.phase.advance(step);
            if let Some(slot) = steps.get_mut(position) {
                *slot = step;
            }
            operator.envelope.run(
                from,
                &self.span_keys,
                &compiled.envelope,
                &configuration.envelope,
                |instant| self.offset_at(k, instant, start, context).unwrap_or(SILENT),
                |_| {},
            );
            *slot = value(self, k, &operator, there, start);
        }
    }
}

/// What the kernels take of the sample that a voice's state has just run from
/// an instant (MATH §10.1, §10.4), into its record: each phase's increment over
/// it, and under ADAA-1 θ and g at its middle with the increment over its
/// first half and, where the series' table is given, the frequencies there of
/// the self-loops that the band-limited form may take (§10.8), from the state
/// of what moved the pitch at the sample's start.
fn kernels_take<'a>(
    state: &mut State,
    record: &mut Record,
    flight: impl Iterator<Item = &'a Plan>,
    from: Instant,
    context: &Context<'_>,
) {
    let count = context.patch.operators.len();
    for (step, operator) in record.step.iter_mut().zip(&state.operators[..count]) {
        *step = operator.step;
    }
    if context.configuration.kernel.order == 1 {
        state.within_of(
            0.5,
            0..count,
            &mut record.middle[..count],
            &mut record.first[..count],
            context,
        );
        if context.series.is_some() {
            frequencies(
                state,
                flight,
                from.after(0.5).unwrap_or(from),
                state.saved_motion,
                context,
                &mut record.middle_frequencies,
            );
        }
    }
    record.sounded = true;
}

/// The jumps of each operator's gain inside the sample that a voice's state
/// has just run from an instant (MATH §10.9), into its record in their order,
/// each with θ there from the increment of a span of the sample's start: where
/// the LFO's wave has an edge (`pieces::edges`), the amplitude modulation
/// moving some operator's gain, and the gain differs on its two sides, the
/// wave's values there taken into the amplitude modulation and the level from
/// the span's run; and where a segment of an operator's envelope ends and its
/// level differs on its two sides (`ends`), the wave there. Where the edges and
/// an operator's ends would make more parts of the sample than
/// `osc.max_pieces`, the boundaries of that many equal parts instead, as the
/// walk's fallback takes them, the gain at each the same on its two sides.
fn jumps_take(
    state: &mut State,
    record: &mut Record,
    ends: &[[Option<End>; ENDS]],
    from: Instant,
    context: &Context<'_>,
) {
    let count = context.patch.operators.len().min(record.counts.len()).min(ends.len());
    let limit = state.span_parts.limit();
    let pieces = usize::try_from(limit).unwrap_or(usize::MAX);
    let lfo = *state.lfo(context);
    let wave = context.patch.lfo.wave;
    let edges = if moves_gain(context) {
        pieces::edges(&lfo, wave, from, 1.0).take(pieces).count()
    } else {
        0
    };
    let rises = |ended: &[Option<End>; ENDS]| ended.iter().flatten().filter(|end| !same_level(end)).count();
    let most = ends[..count].iter().map(rises).max().unwrap_or(0);
    if edges.saturating_add(most) >= pieces {
        // Past the budget, the walk's equal parts (MATH §10.9).
        for index in 1..limit {
            let samples = count_f64(index) / count_f64(limit);
            state.spanned(samples, 0..count, None, context, |state, k, operator, at, step| {
                let level = state.level(k, operator, at, state.saved_motion, context);
                let gain = State::gain_of(k, operator, level, state.kept_at(at, context), at, context);
                record.push(
                    k,
                    Jump {
                        at: samples,
                        turns: operator.phase.turns(),
                        step,
                        before: gain,
                        after: gain,
                    },
                );
            });
        }
        return;
    }
    if edges > 0 {
        for edge in pieces::edges(&lfo, wave, from, 1.0) {
            state.spanned(edge.samples, 0..count, None, context, |state, k, operator, at, step| {
                let level = state.level(k, operator, at, state.saved_motion, context);
                let depths = context.given(at).0;
                let [before, after] = [edge.before, edge.after].map(|wave| {
                    let kept = state.kept(&depths, at, wave, context);
                    State::gain_of(k, operator, level, kept, at, context)
                });
                if before.to_bits() != after.to_bits() {
                    record.push(
                        k,
                        Jump {
                            at: edge.samples,
                            turns: operator.phase.turns(),
                            step,
                            before,
                            after,
                        },
                    );
                }
            });
        }
    }
    for (k, ended) in ends[..count].iter().enumerate() {
        for end in ended.iter().flatten().filter(|end| !same_level(end)) {
            let samples = end.at.samples_since(from);
            state.spanned(samples, [k], None, context, |state, k, operator, _, step| {
                let kept = state.kept_at(end.at, context);
                let [before, after] =
                    [end.before, end.after].map(|level| State::gain_of(k, operator, level, kept, end.at, context));
                if before.to_bits() != after.to_bits() {
                    record.insert(
                        k,
                        Jump {
                            at: samples,
                            turns: operator.phase.turns(),
                            step,
                            before,
                            after,
                        },
                    );
                }
            });
        }
    }
}

/// Whether an envelope's end leaves its level as it was, the same binary64 on
/// its two sides or silent on both.
fn same_level(end: &End) -> bool {
    match (end.before, end.after) {
        (Some(before), Some(after)) => same(before, after),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// Whether the amplitude modulation may move a gain (MATH §7.2): some operator
/// whose sensitivity is not 0, and an LFO's wave that has a part in what it keeps
/// ([`trembles`]), or controllers that move.
fn moves_gain(context: &Context<'_>) -> bool {
    let Depths { amplitude, bias, .. } = context.depths;
    context
        .tremolo()
        .is_some_and(|depth| context.ways.moving || trembles(depth, amplitude, bias))
}

/// A voice's graphs in flight, from the one that its evaluation takes to the
/// latest that its records gave it, in the ring's order: those that evaluate
/// what it records from then on (MATH §8.3, §10.5).
fn in_flight(plans: &[Plan], evaluating: usize, latest: usize) -> impl Iterator<Item = &Plan> {
    let count = plans.len().max(1);
    let span = (latest + count - evaluating) % count;
    (0..=span).filter_map(move |step| plans.get((evaluating + step) % count))
}

/// The frequencies at an instant of the operators whose self-loops the
/// band-limited form of a graph in flight may take (MATH §9.5, §10.8), in
/// cycles an engine sample, into `out` by their indices, 0 for the others,
/// from a state of what moves the pitch at or before the instant: every graph
/// that evaluates the record that holds them, the evaluation asking for a
/// frequency only where its own graph's loop gain lies below
/// `feedback.series_beta_max`.
fn frequencies<'a>(
    state: &State,
    flight: impl Iterator<Item = &'a Plan>,
    at: Instant,
    motion: Motion,
    context: &Context<'_>,
    out: &mut [f64],
) {
    out.fill(0.0);
    let mut moved = None;
    for plan in flight {
        for (k, _) in plan.series_operators() {
            if let Some(frequency) = out.get_mut(k) {
                let moved = *moved.get_or_insert_with(|| state.moved_at(at, motion, context));
                *frequency = state.frequency_of(k, moved, context);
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

    /// It at an instant.
    fn at(&self, at: Instant, context: &Context<'_>) -> f64 {
        let volume = self.volume.at(at, movement(context.configuration));
        match self.fading {
            Some(start) => finite(volume * faded(start, at, glide(context))),
            None => volume,
        }
    }

    /// It at an instant as a jet on a side of it (MATH §10.10).
    fn jet(&self, at: Instant, side: Side, context: &Context<'_>) -> Jet {
        let volume = self.volume.jet(at, side, movement(context.configuration));
        match self.fading {
            Some(start) => volume * faded_jet(start, at, side, glide(context)),
            None => volume,
        }
    }
}

/// The fade of a voice that another part took, at an instant (MATH §13.2):
/// from 1 at the instant at which it was taken down to 0 over
/// `param.level_glide_s`, linearly, as a switch moves its operator's factor
/// (§8.5), and 0 at once where that is 0.
pub(crate) fn faded(start: Instant, at: Instant, glide: f64) -> f64 {
    if glide <= 0.0 {
        return 0.0;
    }
    (1.0 - at.samples_since(start).at_least(0.0) / glide).at_least(0.0)
}

/// A taken voice's fade at an instant as a jet on a side of it (MATH §10.10): its slope −1/glide
/// where it falls there and 0 from its end on ([`Side::lies_before`]).
fn faded_jet(start: Instant, at: Instant, side: Side, glide: f64) -> Jet {
    let factor = faded(start, at, glide);
    let end = start.after(glide).filter(|_| glide > 0.0);
    if end.is_some_and(|end| side.lies_before(at, end)) {
        Jet::line(factor, finite(-1.0 / glide))
    } else {
        Jet::constant(factor)
    }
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

/// A voice's output as a jet at an instant from its carriers' sum's (MATH
/// §10.10) on a side of it: divided by their count or its square root as
/// `output.carrier_normalization` says, switched off or not, and times what scales it
/// ([`Scale::jet`]).
fn finished(sum: Jet, plan: &Plan, scale: &Scale, (at, side): (Instant, Side), context: &Context<'_>) -> Jet {
    sum / divisor(plan, context.configuration.normalization) * scale.jet(at, side, context)
}

/// Where the run of a voice's operators over a sample puts what it finds of
/// their envelopes' corners inside it (MATH §10.10).
struct Finding<'a> {
    /// The corners, each with its operator's index, within the room there.
    corners: &'a mut Vec<(usize, Corner)>,
    /// Whether each operator sounds at the sample's start, by its index, none
    /// where its corners are not found or it is silent.
    sounds: &'a mut [Option<bool>],
    /// The scaling key's pieces over the sample where it moves with the pitch,
    /// none where its walk gave way.
    scaling: Option<&'a [KeyPiece]>,
    /// Whether that key jumps at the sample's end.
    jumps: bool,
    /// Room for the slides of an operator's offset.
    slides: &'a mut Vec<Slide>,
    /// The bends of the operators' offsets, each with its operator's index,
    /// within the room there.
    bends: &'a mut Vec<(usize, Bend)>,
    /// How each operator's offset goes in its scaling key at the sample's start,
    /// by its index, none where no slides are found.
    grades: &'a mut [Option<Grade>],
}

/// An instant inside a sample at which an operator's offset O starts to go in its
/// scaling key by another grade of its law (MATH §3.2, §10.10), O's slope jumping
/// there, and that grade.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bend {
    /// The instant.
    at: Instant,
    /// The grade from there on.
    grade: Grade,
}

impl Finding<'_> {
    /// Runs an operator's envelope over the sample from an instant, as
    /// [`run_operators`] does, `take` taking its ends, and finds the
    /// corners of its level inside it and the bends of its offset (MATH §10.10):
    /// its offset holding still, or moved by a ramp that a change made, or by its
    /// scaling key where that moves with the pitch, `still` saying whether the
    /// pitch holds still over the sample ([`Finding::slide`]). False, the envelope
    /// left as it was, where the slides of its offset are not found, whose
    /// envelope's corners are not either.
    fn run(
        &mut self,
        (k, envelope): (usize, &mut Envelope),
        (keys, still): (&Keys, bool),
        state: &State,
        from: Instant,
        take: &mut dyn FnMut(End),
        context: &Context<'_>,
    ) -> bool {
        let (compiled, configuration) = (&context.patch.operators[k], context.configuration);
        let start = state.saved_motion;
        let ramp = state.operators[k].ramp;
        let ramped = ramp.is_some_and(|ramp| !ramp.over(from, glide(context)));
        // A key that holds still under a ramp to silence takes its offset from the
        // ramp's end to what its law gives there.
        let keyed = configuration.scaling_key == ScalingKey::Pitch && (ramped || !still);
        let velocity = state.note.map_or(0.0, |note| note.velocity);
        let law = keyed
            .then(|| offset_in_key(compiled, velocity))
            .filter(|law| !law.holds());
        if let Some(law) = &law
            && !self.slide(k, law, from, configuration.max_pieces)
        {
            return false;
        }
        let slides = law.as_ref().map(|law| Slides {
            from,
            to: from.after(1.0).unwrap_or(from),
            jumps: self.jumps,
            law,
            slides: self.slides,
        });
        // Where nothing moves it, its offset at the sample's start holds.
        let still = (law.is_none() && !ramped).then(|| state.offset_at(k, from, start, context));
        let cut = match still {
            Some(offset) => offset.map(|_| Cut {
                level: end_level(configuration.end_db),
                ramp: None,
                slides: None,
            }),
            None => state.cut(k, from, start, slides, context),
        };
        let offset = |at| still.unwrap_or_else(|| state.offset_at(k, at, start, context));
        let (first, corners) = (self.corners.len(), &mut *self.corners);
        let visit = |corner| {
            if corners.len() < corners.capacity() {
                corners.push((k, corner));
            }
        };
        let sounding = envelope.run_with_corners(
            from,
            keys,
            &compiled.envelope,
            &configuration.envelope,
            (offset, cut),
            (take, visit),
        );
        if sounding.is_none() {
            self.corners.truncate(first);
        }
        if let Some(slot) = self.sounds.get_mut(k) {
            *slot = sounding.filter(|_| cut.is_some());
        }
        true
    }

    /// The slides of an operator's offset over the sample from an instant, by its
    /// law in its scaling key (MATH §3.2, §10.10, [`slide::slides`]), and its bends
    /// from one to the next. False where the scaling key's walk gave way or its
    /// slides pass their budget.
    fn slide(&mut self, k: usize, law: &OffsetLaw, from: Instant, limit: u64) -> bool {
        let taken = |pieces| slide::slides(pieces, 1.0, law, limit, self.slides);
        if !self.scaling.is_some_and(taken) {
            return false;
        }
        let mut last = None;
        for slide in &*self.slides {
            match last {
                None => {
                    if let Some(slot) = self.grades.get_mut(k) {
                        *slot = Some(slide.grade);
                    }
                }
                Some(last) if last != slide.grade && self.bends.len() < self.bends.capacity() => {
                    let at = from.after(slide.start).unwrap_or(from);
                    self.bends.push((k, Bend { at, grade: slide.grade }));
                }
                Some(_) => {}
            }
            last = Some(slide.grade);
        }
        true
    }
}

/// Runs a voice's operators over the sample from an instant, from their states
/// at its start and those of what moves the pitch there (MATH §2.5, §4.7): each
/// phase by its increment over the sample's parts, and each envelope over the
/// sample at the rates' key over it, its ends inside the sample into `ends`,
/// which a kernel's jumps take (§10.9); and where `finding` is given, the
/// corners of each envelope that its run finds inside the sample, whose jumps
/// its part band-limits (§10.10), with those of the operators' offsets where the
/// scaling key moves them under `scaling.key = pitch` ([`Finding::run`]).
fn run_operators(
    state: &mut State,
    parts: &Parts,
    keys: &Keys,
    ends: &mut [[Option<End>; ENDS]],
    mut finding: Option<Finding<'_>>,
    from: Instant,
    context: &Context<'_>,
) {
    let (patch, configuration) = (context.patch, context.configuration);
    let (start, rate) = (state.saved_motion, configuration.sample_rate);
    for (k, compiled) in patch.operators.iter().enumerate() {
        let increment = increment(parts, compiled, state.constant(k, context), rate);
        let mut envelope = state.operators[k].envelope;
        let offset = |at| state.offset_at(k, at, start, context).unwrap_or(SILENT);
        let (parameters, settings) = (&compiled.envelope, &configuration.envelope);
        // The ends inside the sample, which a kernel's jumps take.
        let (mut ended, mut count) = ([None; ENDS], 0);
        let mut take = |end| {
            if let Some(slot) = ended.get_mut(count) {
                *slot = Some(end);
                count += 1;
            }
        };
        let found = finding.as_mut().is_some_and(|finding| {
            let over = (keys, parts.still());
            finding.run((k, &mut envelope), over, state, from, &mut take, context)
        });
        if !found {
            envelope.run(from, keys, parameters, settings, offset, take);
        }
        if let Some(slot) = ends.get_mut(k) {
            *slot = ended;
        }
        let operator = &mut state.operators[k];
        operator.phase.advance(increment);
        operator.step = increment;
        operator.envelope = envelope;
    }
}

/// What a voice finds of its output's discontinuities inside the last sample
/// that it integrated (MATH §10.10), with room for the corners that the search
/// of each of its operators' envelopes gives at most, [`CORNERS`] and
/// `osc.max_pieces`, for the bends of each of their offsets, `osc.max_pieces`,
/// for one at each split of its pitch's walk, `osc.max_pieces` and one at the
/// sample's end, for the
/// end of each operator's switch's ramp and of the ramp of its offset that a
/// change made, and for the ends of its volume's way and of its fade, taken when it is
/// made, which a copy keeps.
#[derive(Debug)]
struct Discontinuities {
    /// Whether any was looked for since they were last let go of, as in no sample
    /// of a voice that does not sound.
    used: bool,
    /// The corners of its operators' envelopes inside the sample, each with its
    /// operator's index, an operator's in the order of their instants.
    corners: Vec<(usize, Corner)>,
    /// Whether each operator sounds, its T at or above the end level of
    /// `eg.end_db` (MATH §4.6), at the sample's start and then as its corners
    /// up to an instant say; none where its corners are not found, where T
    /// itself decides.
    sounds: Vec<Option<bool>>,
    /// The scaling key's pieces over the sample where it moves with the pitch and
    /// the rates' key is another (MATH §2.6).
    scaling: Keys,
    /// Room for the slides of an operator's offset over the sample.
    slides: Vec<Slide>,
    /// The bends of its operators' offsets inside the sample, each with its
    /// operator's index, an operator's in the order of their instants.
    bends: Vec<(usize, Bend)>,
    /// How each operator's offset goes in its scaling key at the sample's start
    /// and then as its bends up to an instant say; none where they are not found,
    /// where the key itself decides.
    grades: Vec<Option<Grade>>,
    /// The discontinuities of its pitch inside the sample, and of the depth of its
    /// amplitude modulation, each at its instant ([`pieces::discontinuities`]).
    pitches: Vec<(Instant, Discontinuity)>,
    /// Its operators' θ and g as jets on either side of an instant inside it.
    sides: Vec<[Option<(Jet, Jet)>; 2]>,
    /// Each operator's increment over the sample's parts up to the last
    /// instant at which a piece of its walk started.
    sums: Vec<f64>,
    /// The ends of the operators' switches' ramps inside the sample, each
    /// with its operator's index, in the order of their instants.
    switches: Vec<(usize, Instant)>,
    /// The ends of the ramps of the operators' offsets that changes made
    /// inside the sample, each with its operator's index, in the order of
    /// their instants.
    levels: Vec<(usize, Instant)>,
    /// The end of its volume's way inside the sample.
    volume: Option<Instant>,
    /// The end of the fade of another part's taking inside the sample.
    fade: Option<Instant>,
    /// The end of the way of its graph's κ inside the sample.
    kappa: Option<Instant>,
    /// The jumps of its output there, at their instants in their order.
    found: Vec<(Instant, Jet)>,
}

impl Discontinuities {
    /// Room for a voice of so many operators whose sample's walk takes
    /// `osc.max_pieces` pieces at most, or none where the memory cannot be had.
    fn new(operators: usize, max_pieces: u64) -> Option<Self> {
        let pieces = usize::try_from(max_pieces).ok()?;
        let corners = operators.checked_mul(CORNERS.checked_add(pieces)?)?;
        let bends = operators.checked_mul(pieces)?;
        let pitches = pieces.checked_add(1)?;
        Some(Self {
            used: false,
            corners: empty(corners)?,
            sounds: filled(operators, None)?,
            scaling: Keys::new(max_pieces)?,
            slides: empty(pieces)?,
            bends: empty(bends)?,
            grades: filled(operators, None)?,
            pitches: empty(pitches)?,
            sides: filled(operators, [None; 2])?,
            sums: filled(operators, 0.0)?,
            switches: empty(operators)?,
            levels: empty(operators)?,
            volume: None,
            fade: None,
            kappa: None,
            found: empty(
                corners
                    .checked_add(bends)?
                    .checked_add(pitches)?
                    .checked_add(operators.checked_mul(2)?)?
                    .checked_add(3)?,
            )?,
        })
    }
}

impl Discontinuities {
    /// Lets go of the last sample's, where it held any.
    fn clear(&mut self) {
        if !self.used {
            return;
        }
        self.used = false;
        self.found.clear();
        self.corners.clear();
        self.sounds.fill(None);
        self.bends.clear();
        self.grades.fill(None);
        self.pitches.clear();
        self.switches.clear();
        self.levels.clear();
        self.volume = None;
        self.fade = None;
        self.kappa = None;
    }

    /// Finds a voice's inside the sample from an instant but its envelopes'
    /// corners, which its run finds (MATH §10.10), the signals of its pitch
    /// there given: the discontinuities of its pitch and of the depth of its amplitude
    /// modulation
    /// where the walk took the sample's pieces one by one, not its fallback or
    /// whole periods, a walk that gives way finding none
    /// ([`pieces::discontinuities`]); the ends of its operators'
    /// switches' ramps ([`ramp_ends`]) and of the ramps of their offsets that
    /// changes made ([`level_ends`]); and the ends of its volume's way, of its fade
    /// ([`fade_end`]) and of its graph's κ's way ([`Plan::next_end`]).
    fn find(
        &mut self,
        parts: &Parts,
        (from, moving): (Instant, &Signals<'_>),
        (scale, plan): (&Scale, &Plan),
        operators: &[Operator],
        context: &Context<'_>,
    ) {
        self.used = true;
        if parts.walked() && !parts.summed() {
            let pitches = &mut self.pitches;
            pieces::discontinuities(from, moving, context.configuration.max_pieces, |discontinuity| {
                if pitches.len() < pitches.capacity() {
                    let at = from.after(discontinuity.samples).unwrap_or(from);
                    pitches.push((at, discontinuity));
                }
            });
        }
        ramp_ends(operators, from, context, &mut self.switches);
        level_ends(operators, from, context, &mut self.levels);
        let end = scale.volume.end(movement(context.configuration));
        self.volume = end.filter(|&end| inside(end, from));
        self.fade = scale.fading.and_then(|start| fade_end(start, from, glide(context)));
        self.kappa = plan.next_end(from).filter(|&end| inside(end, from));
    }

    /// Where the run of a voice's operators over the sample from an instant puts
    /// what it finds of their envelopes and their offsets there, with the scaling
    /// key's pieces, whose base with what is added to it ([`State::base`]) and whose signals
    /// there are given, where it moves
    /// with the pitch (MATH §2.6): the rates' key's, where that is the same key,
    /// and else those that a walk of the pitch gives; none where a walk gave way
    /// or the pitch took whole periods of the LFO together, whose corners are not
    /// taken either.
    fn finding<'s>(
        &'s mut self,
        parts: &Parts,
        keys: &'s Keys,
        (from, (scaling, bend), moving): (Instant, (f64, f64), &Signals<'_>),
        context: &Context<'_>,
    ) -> Finding<'s> {
        let configuration = context.configuration;
        let walked = parts.walked() && !parts.summed();
        let pieces = if configuration.scaling_key != ScalingKey::Pitch || !walked {
            None
        } else if configuration.rate_key == RateKey::Level {
            keys.pieces()
        } else {
            self.scaling.pitch_walk(from, scaling, bend, moving);
            self.scaling.pieces()
        };
        Finding {
            corners: &mut self.corners,
            sounds: &mut self.sounds,
            scaling: pieces,
            jumps: self
                .pitches
                .last()
                .is_some_and(|(_, last)| last.samples >= 1.0 && last.split.jumps()),
            slides: &mut self.slides,
            bends: &mut self.bends,
            grades: &mut self.grades,
        }
    }

    /// Whether it holds any inside the last sample.
    fn any(&self) -> bool {
        !self.corners.is_empty()
            || !self.bends.is_empty()
            || !self.pitches.is_empty()
            || !self.switches.is_empty()
            || !self.levels.is_empty()
            || self.volume.is_some()
            || self.fade.is_some()
            || self.kappa.is_some()
    }
}

/// What lies at an instant inside a sample for each of a voice's operators: the
/// corners of their envelopes there, the bends of their offsets and the ends of
/// their switches' ramps and of the ramps of their offsets there, each with its
/// operator's index.
#[derive(Clone, Copy)]
struct Lying<'a> {
    /// The corners.
    corners: &'a [(usize, Corner)],
    /// The bends.
    bends: &'a [(usize, Bend)],
    /// The switches' ramps' ends.
    ramps: &'a [(usize, Instant)],
    /// The offsets' ramps' ends.
    levels: &'a [(usize, Instant)],
}

impl Lying<'_> {
    /// Whether anything lies there.
    const fn any(&self) -> bool {
        !self.corners.is_empty() || !self.bends.is_empty() || !self.ramps.is_empty() || !self.levels.is_empty()
    }
}

impl Clone for Discontinuities {
    fn clone(&self) -> Self {
        Self {
            used: self.used,
            corners: copied(&self.corners, self.corners.capacity()),
            sounds: self.sounds.clone(),
            scaling: self.scaling.clone(),
            slides: copied(&self.slides, self.slides.capacity()),
            bends: copied(&self.bends, self.bends.capacity()),
            grades: self.grades.clone(),
            pitches: copied(&self.pitches, self.pitches.capacity()),
            sides: self.sides.clone(),
            sums: self.sums.clone(),
            switches: copied(&self.switches, self.switches.capacity()),
            levels: copied(&self.levels, self.levels.capacity()),
            volume: self.volume,
            fade: self.fade,
            kappa: self.kappa,
            found: copied(&self.found, self.found.capacity()),
        }
    }
}

/// The jumps of a voice's output at the discontinuities inside the sample that
/// its state has just run (MATH §10.10), the corners of its operators'
/// envelopes and offsets, those of its pitch and of its amplitude modulation's
/// depth, the ends of its operators' ramps, of its volume's way, of its fade and of its
/// graph's κ's way, into `found` in the order of their instants, the sample's parts, its graph and what scales its
/// output given: at each instant at which one or more lie, the
/// voice's state there from a span of the sample up to it
/// ([`State::spanned`]); its operators' θ and g as jets there on either side
/// ([`State::jets_with`]), each operator with a corner there taking T just
/// before its first and just after its last, and the others T from their
/// envelopes there, and where the pitch has a discontinuity there, its λ and
/// slope on each side, each operator's frequency from them; and the jets of
/// its output through its graph ([`Plan::jets`], [`finished`]), the side after
/// less the side before. A discontinuity of the pitch that moves the rates' key
/// bends every envelope whose level moves, a corner of each at the same instant,
/// the walks of the pitch and of the key splitting the sample alike there.
/// Nothing at an instant where the engine does not compute one of them yet,
/// and where they are the same, as at the corners of a silent operator's
/// envelope.
///
/// Each operator sounds or not on a side of every instant as its envelope's
/// last corner before that side says, or as it does at the sample's start
/// ([`Corner::sounds`]), so that its T, which rounds, decides nowhere between
/// two of its corners: the operators' jumps, each at its own instants, add up
/// to the output's move over the sample however near one another those lie, as
/// they do where one change silences several. So does its offset go in its
/// scaling key by the grade that its last bend before that side gave it, or that
/// it had at the sample's start, on whichever side of a corner of its law the key
/// rounds there.
///
/// A discontinuity of the pitch lies where a piece of the sample's walk
/// starts or at the sample's end ([`Parts::prefix`]), where the span's parts
/// are the sample's before it: there each phase's increment over the span is
/// the sum over those parts, carried on from the last such instant, as the
/// span's walk would sum them, so that the work grows as the
/// sample's parts, not as their square. A corner of an envelope that lies
/// within a piece takes its span's walk.
#[expect(
    clippy::too_many_arguments,
    reason = "a voice's jumps take all that its output does there"
)]
fn discontinuities_take(
    state: &mut State,
    parts: &Parts,
    plan: &Plan,
    found: &mut Discontinuities,
    jets: &mut [Jet],
    scale: &Scale,
    mut returning: Returning<'_>,
    context: &Context<'_>,
) {
    returning.memory.enter();
    let Discontinuities {
        corners,
        sounds,
        bends,
        grades,
        pitches,
        sides,
        sums,
        switches,
        levels,
        volume,
        fade,
        kappa,
        found,
        ..
    } = found;
    let mut pending = Pending::sorted(corners, bends, pitches, [*volume, *fade, *kappa], switches, levels);
    let count = context
        .patch
        .operators
        .len()
        .min(state.operators.len())
        .min(sides.len())
        .min(sums.len());
    let (from, motion) = (state.from, state.saved_motion);
    // The sums of the increments over the sample's parts before `reached`.
    sums.fill(0.0);
    let mut reached = 0;
    // The corners at the instant before, which say whether their operators sound
    // from there on.
    let mut passed: &[(usize, Corner)] = &[];
    while let Some(here) = pending.next() {
        for &(k, corner) in passed {
            if let (Some(slot), Some([_, after])) = (sounds.get_mut(k), corner.sounds) {
                *slot = Some(after);
            }
        }
        passed = here.lying.corners;
        let Here { at, pitch, .. } = here;
        let sided = if let Some(discontinuity) = pitch {
            [discontinuity.before, discontinuity.after]
        } else {
            let Some(moving) = state.moving(at, motion, context) else {
                continue;
            };
            [moving, moving]
        };
        let own = pitch.is_some();
        let aspects = [(sided[0], true), (sided[1], false)]
            .map(|(moving, before)| state.aspect((moving, own), before, at, motion, context));
        let samples = at.samples_since(from);
        let increments = carried(state, parts, samples, (&mut sums[..count], &mut reached), context);
        sides_at(
            state,
            (samples, increments),
            (count, here.lying, sounds, grades),
            &aspects,
            motion,
            sides,
            context,
        );
        for &(k, bend) in here.lying.bends {
            if let Some(slot) = grades.get_mut(k) {
                *slot = Some(bend.grade);
            }
        }
        returning.come(plan, samples, sides, context);
        let [before, after] =
            [Side::Before, Side::After].map(|side| returning.jets(plan, (at, side), sides, jets, context));
        if let (Some(before), Some(after)) = (before, after) {
            let jump = finished(after, plan, scale, (at, Side::After), context)
                - finished(before, plan, scale, (at, Side::Before), context);
            if jump != Jet::ZERO && found.len() < found.capacity() {
                found.push((at, jump));
            }
        }
    }
}

/// Records what the relaxation takes of the sample that a voice's state has just
/// run (MATH §9.6): θ and g at its start, those at its end recorded already, each
/// feedback stage's lag, and the stages' operators' θ and g at their substeps'
/// instants.
fn relaxation_takes(state: &mut State, record: &mut Record, plan: &Plan, context: &Context<'_>) {
    let count = context.patch.operators.len();
    state.within(0.0, &mut record.start[..count], context);
    substeps_take(state, record, plan, context);
}

/// Records what the relaxation takes of the sample that a voice's state has just
/// run beside θ and g at its two ends, which are recorded already
/// ([`relaxation_takes`]).
fn substeps_take(state: &mut State, record: &mut Record, plan: &Plan, context: &Context<'_>) {
    let configuration = context.configuration;
    plan.lags(
        state.from,
        [&record.start, &record.end],
        &configuration.feedback,
        configuration.sample_rate,
        &mut record.lags,
    );
    let mut first = 0_usize;
    for (order, lag) in plan.feedback_stages().zip(&record.lags) {
        for j in 1..lag.steps {
            let Some(slots) = first
                .checked_add(order.len())
                .and_then(|last| record.substeps.get_mut(first..last))
            else {
                break;
            };
            first += order.len();
            state.within_of(
                count_f64(j) / count_f64(lag.steps),
                order.iter().copied(),
                slots,
                &mut [],
                context,
            );
        }
    }
    record.used = first;
    record.sounded = true;
}

/// What a voice's loops feed back at the discontinuities inside a sample (MATH
/// §9.6, §9.7, §10.10).
struct Returning<'a> {
    /// Its feedback's memory, at the sample's start.
    memory: &'a mut Memory,
    /// The working room of its loops' jets.
    room: &'a mut Room,
    /// Room for the Kapteyn coefficients of a self-loop's band-limited form.
    terms: &'a mut [f64],
    /// What it recorded of the sample for the relaxation, none under another model.
    sampled: Option<Sampled<'a>>,
    /// Its operators' outputs at the sample's start.
    outputs: &'a [f64],
    /// Whether the memory is the one there, its evaluation having kept up.
    known: bool,
}

impl Returning<'_> {
    /// Comes to an instant inside the sample, so many samples into it, its
    /// operators' θ and g on either side there given: the relaxation's lags taken up
    /// to there ([`Plan::relax`]).
    fn come(&mut self, plan: &Plan, elapsed: f64, sides: &[[Option<(Jet, Jet)>; 2]], context: &Context<'_>) {
        let Some(sampled) = &self.sampled else {
            return;
        };
        let before = |k: usize| {
            let side = sides.get(k).and_then(|side| side[0]);
            side.map_or((0.0, 0.0), |(phase, gain)| (phase.value, gain.value))
        };
        let configuration = context.configuration;
        plan.relax(
            self.memory,
            sampled,
            self.outputs,
            (elapsed, before),
            (&configuration.feedback, configuration.sample_rate),
        );
    }

    /// The voice's carriers' sum as a jet on a side of that instant
    /// ([`Plan::jets`]).
    fn jets(
        &mut self,
        plan: &Plan,
        (at, side): (Instant, Side),
        sides: &[[Option<(Jet, Jet)>; 2]],
        jets: &mut [Jet],
        context: &Context<'_>,
    ) -> Option<Jet> {
        let configuration = context.configuration;
        let feedback = &configuration.feedback;
        let returned = |to: usize| self.memory.inside(to, feedback.model).filter(|_| self.known);
        let values = |k: usize| {
            let [before, after] = *sides.get(k)?;
            match side {
                Side::Before => before,
                Side::After => after,
            }
        };
        plan.jets(
            ((at, side), values),
            returned,
            (feedback, configuration.sample_rate, configuration.discontinuity_band),
            context.series.map(|table| Kapteyn {
                table,
                room: self.terms,
            }),
            self.room,
            jets,
        )
    }
}

/// The discontinuities inside a sample that a voice found, taken instant by
/// instant in their order (MATH §10.10): what is not yet taken of each kind.
struct Pending<'a> {
    /// The corners of its envelopes.
    corners: &'a [(usize, Corner)],
    /// The bends of its offsets.
    bends: &'a [(usize, Bend)],
    /// The discontinuities of its pitch.
    pitches: &'a [(Instant, Discontinuity)],
    /// The ends of its switches' ramps.
    switches: &'a [(usize, Instant)],
    /// The ends of the ramps of its offsets that changes made.
    levels: &'a [(usize, Instant)],
    /// The ends of its volume's way, of its fade and of its κ's way.
    ends: [Option<Instant>; 3],
}

/// What lies at an instant of [`Pending`]'s.
#[derive(Clone, Copy)]
struct Here<'a> {
    /// The instant.
    at: Instant,
    /// The discontinuity of the pitch there.
    pitch: Option<Discontinuity>,
    /// What lies there for each operator.
    lying: Lying<'a>,
}

/// Sorts what a voice found of its operators, their corners or their bends, in
/// place by their instants, those at one instant by their operators' indices, and
/// leaves an operator's at one instant in their order, as its T goes from the
/// first to the last there: by insertion, those of a sample being few and each
/// operator's in order already.
fn sort_found<T>(items: &mut [(usize, T)], at: impl Fn(&T) -> Instant) {
    for placed in 1..items.len() {
        let mut index = placed;
        while index > 0 {
            let ((first, one), (second, other)) = (&items[index - 1], &items[index]);
            let (one, other) = (at(one), at(other));
            if one < other || (one == other && first <= second) {
                break;
            }
            items.swap(index - 1, index);
            index -= 1;
        }
    }
}

impl<'a> Pending<'a> {
    /// A voice's found, each kind sorted by its instants, those of the
    /// operators' at one instant by their operators' indices
    /// ([`sort_found`]).
    fn sorted(
        corners: &'a mut [(usize, Corner)],
        bends: &'a mut [(usize, Bend)],
        pitches: &'a [(Instant, Discontinuity)],
        ends: [Option<Instant>; 3],
        switches: &'a mut [(usize, Instant)],
        levels: &'a mut [(usize, Instant)],
    ) -> Self {
        for ends in [&mut *switches, &mut *levels] {
            ends.sort_unstable_by(|(first, one), (second, other)| {
                one.partial_cmp(other)
                    .unwrap_or(Ordering::Equal)
                    .then(first.cmp(second))
            });
        }
        sort_found(corners, |corner| corner.at);
        sort_found(bends, |bend| bend.at);
        Self {
            corners,
            bends,
            pitches,
            switches,
            levels,
            ends,
        }
    }

    /// What lies at the earliest instant not yet taken, taken; none once
    /// every one is.
    fn next(&mut self) -> Option<Here<'a>> {
        let at = [
            self.corners.first().map(|&(_, corner)| corner.at),
            self.bends.first().map(|&(_, bend)| bend.at),
            self.pitches.first().map(|&(at, _)| at),
            self.switches.first().map(|&(_, end)| end),
            self.levels.first().map(|&(_, end)| end),
        ]
        .into_iter()
        .chain(self.ends)
        .flatten()
        .reduce(|one, other| if other < one { other } else { one })?;
        let there = self.corners.iter().take_while(|(_, corner)| corner.at == at).count();
        let (corners, later) = self.corners.split_at(there);
        self.corners = later;
        let there = self.bends.iter().take_while(|(_, bend)| bend.at == at).count();
        let (bends, later) = self.bends.split_at(there);
        self.bends = later;
        let (ramps, later) = self
            .switches
            .split_at(self.switches.iter().take_while(|&&(_, end)| end == at).count());
        self.switches = later;
        let (levels, later) = self
            .levels
            .split_at(self.levels.iter().take_while(|&&(_, end)| end == at).count());
        self.levels = later;
        let pitch = match self.pitches.split_first() {
            Some((&(instant, discontinuity), tail)) if instant == at => {
                self.pitches = tail;
                Some(discontinuity)
            }
            _ => None,
        };
        let ends = self.ends.contains(&Some(at));
        self.ends = self.ends.map(|end| end.filter(|&end| end != at));
        let lying = Lying {
            corners,
            bends,
            ramps,
            levels,
        };
        let any = pitch.is_some() || ends || lying.any();
        any.then_some(Here { at, pitch, lying })
    }
}

/// Each of a voice's operators' θ and g as jets on either side of an instant
/// inside the sample that its state has just run, into `sides` by its index
/// (MATH §10.10): its state there from a span of the sample up to it, which
/// takes `increments` where they are given ([`State::spanned`]); each operator
/// with a corner of `lying` there taking T just before its first and just
/// after its last and sounding or not as they say, and the others T from their
/// envelopes there, sounding or not as `sounds` says by its index; each
/// operator's offset in its scaling key by the grade that `grades` gives by its
/// index, and from a bend of `lying`'s there on by that one's, the sample's end
/// alone taking on the side after what the key there says; each
/// operator whose switch's ramp or the ramp of its offset that a change made
/// ends there, one of `lying`'s, the ramp's slope on the side before and none
/// after; `laws` the laws of the pitch, the LFO and the controllers on each side
/// ([`Aspect`]). An
/// envelope whose corners were found takes its speed on either side of an
/// instant within the sample from the side after, as wherever its speed or its
/// speed's slope changes there one of its corners lies; at the sample's end,
/// whose corners a walk past it finds for the pitch alone, and where they were
/// not found, each side takes its own ([`State::envelope_jet`]).
fn sides_at(
    state: &mut State,
    (samples, increments): (f64, Option<&[f64]>),
    (count, lying, sounds, grades): (usize, Lying<'_>, &[Option<bool>], &[Option<Grade>]),
    laws: &[Aspect; 2],
    motion: Motion,
    sides: &mut [[Option<(Jet, Jet)>; 2]],
    context: &Context<'_>,
) {
    state.spanned(samples, 0..count, increments, context, |state, k, operator, at, _| {
        let mut corners = lying
            .corners
            .iter()
            .filter(|&&(index, _)| index == k)
            .map(|(_, corner)| corner);
        let first = corners.next();
        let last = corners.next_back().or(first);
        let switching = lying.ramps.iter().any(|&(index, _)| index == k);
        let leveling = lying.levels.iter().any(|&(index, _)| index == k);
        let until = sounds.get(k).copied().flatten();
        let mut bends = lying.bends.iter().filter(|&&(index, _)| index == k);
        let going = grades.get(k).copied().flatten();
        let bent = match bends.next_back() {
            Some((_, bend)) => Some(bend.grade),
            None => going.filter(|_| samples < 1.0),
        };
        let earlier = if until.is_some() && samples < 1.0 {
            &laws[1]
        } else {
            &laws[0]
        };
        let ending = |before: bool| Sides {
            switch: switching.then_some(before),
            offset: leveling.then_some(before),
            sounding: match if before { first } else { last } {
                Some(corner) => corner.sounds.map(|[first, last]| if before { first } else { last }),
                // At the sample's end the pitch may jump, and T there decides.
                None => until.filter(|_| before || samples < 1.0),
            },
            grade: if before { going } else { bent },
        };
        let before = state.jets_with(
            k,
            operator,
            at,
            motion,
            (&laws[0], ending(true)),
            context,
            |offset| match first {
                Some(corner) => corner.before,
                None => state.envelope_jet((k, operator), (at, offset), motion, earlier, context),
            },
        );
        let after = state.jets_with(
            k,
            operator,
            at,
            motion,
            (&laws[1], ending(false)),
            context,
            |offset| match last {
                Some(corner) => corner.after,
                None => state.envelope_jet((k, operator), (at, offset), motion, &laws[1], context),
            },
        );
        if let Some(slot) = sides.get_mut(k) {
            *slot = [Some(before), Some(after)];
        }
    });
}

/// Whether an instant at which a law ends lies inside the sample from another, at the
/// sample's start excluded and at its end included, as a corner of the walk is found.
fn inside(end: Instant, from: Instant) -> bool {
    let samples = end.samples_since(from);
    samples > 0.0 && samples <= 1.0
}

/// The ends of a voice's operators' switches' ramps inside the sample from an
/// instant (MATH §8.5, §10.10), at the sample's start excluded and at its end
/// included, as a corner of the walk is found, each with its operator's index,
/// into `ends`, within its room.
fn ramp_ends(operators: &[Operator], from: Instant, context: &Context<'_>, ends: &mut Vec<(usize, Instant)>) {
    let glide = glide(context);
    for (k, operator) in operators.iter().enumerate().take(context.patch.operators.len()) {
        let Some(end) = operator.switch.end(glide) else {
            continue;
        };
        if inside(end, from) && ends.len() < ends.capacity() {
            ends.push((k, end));
        }
    }
}

/// The ends of the ramps of a voice's operators' offsets that changes made
/// inside the sample from an instant (MATH §4.7, §10.10), at the sample's start
/// excluded and at its end included, as a corner of the walk is found, each with
/// its operator's index, into `ends`, within its room.
fn level_ends(operators: &[Operator], from: Instant, context: &Context<'_>, ends: &mut Vec<(usize, Instant)>) {
    let glide = glide(context);
    for (k, operator) in operators.iter().enumerate().take(context.patch.operators.len()) {
        let Some(end) = operator.ramp.and_then(|ramp| ramp.end(glide)) else {
            continue;
        };
        if inside(end, from) && ends.len() < ends.capacity() {
            ends.push((k, end));
        }
    }
}

/// The end of the fade of a voice that another part took at an instant, where
/// it lies inside the sample from an instant (MATH §13.2, §10.10), at the
/// sample's start excluded and at its end included, as a corner of the walk is
/// found: the glide after the taking, where its factor reaches 0; none where
/// the glide is 0 or less, the fade acting at once. The taking acting at a
/// sample's instant, the factor is 0 there exactly ([`LevelRamp::end`]).
fn fade_end(start: Instant, from: Instant, glide: f64) -> Option<Instant> {
    if glide <= 0.0 {
        return None;
    }
    start.after(glide).filter(|&end| inside(end, from))
}

/// Each of a voice's operators' increments over the sample's parts before so
/// many samples from its start, by its index, where a piece of the sample's
/// walk starts there or the sample ends there ([`Parts::prefix`]), at or after
/// the index `reached`: `sums`, each the sum over the parts before `reached`,
/// carried on over those from there ([`increment_over`]), and `reached` moved
/// to there; none elsewhere.
fn carried<'s>(
    state: &State,
    parts: &Parts,
    samples: f64,
    (sums, reached): (&'s mut [f64], &mut usize),
    context: &Context<'_>,
) -> Option<&'s [f64]> {
    let end = parts.prefix(samples).filter(|&end| end >= *reached)?;
    let rate = context.configuration.sample_rate;
    for (k, sum) in sums.iter_mut().enumerate() {
        let (compiled, constant) = (&context.patch.operators[k], state.constant(k, context));
        *sum = increment_over(parts, *reached..end, *sum, compiled, constant, rate);
    }
    *reached = end;
    Some(sums)
}

/// A voice's operators' outputs under a kernel, into `outputs`, and the
/// carriers' sum, each component at its own instant from the records of a
/// ring that follow the output's instant `at`, `last` the latest recorded, a
/// self-loop by the band-limited form where `series` gives its table
/// ([`Plan::averaged`]): 0, `outputs` set to 0 and nothing that the kernels
/// keep moved, where none of the records that its components take sounds there
/// or sounded over its sample; a record beyond `last` is taken as one where
/// the voice did not sound.
#[expect(
    clippy::too_many_arguments,
    reason = "the evaluation takes the voice's records, its memory and the series' table"
)]
fn averaged(
    plan: &Plan,
    records: &[Record],
    last: Option<u64>,
    at: Instant,
    memory: &mut Memory,
    feedback: &Feedback,
    series: Option<Kapteyn<'_>>,
    outputs: &mut [f64],
) -> f64 {
    let depth = u64::try_from(records.len()).unwrap_or(u64::MAX).max(1);
    let (base, last) = (at.sample(), last.unwrap_or(0));
    let record_at = |j: u64| {
        let sample = base.saturating_add(j);
        (sample <= last).then(|| &records[usize::try_from(sample % depth).unwrap_or(0)])
    };
    let reach = plan.reach().div_ceil(2);
    if !(0..=reach)
        .filter_map(record_at)
        .any(|recorded| recorded.sounds || recorded.sounded)
    {
        memory.idle();
        outputs.fill(0.0);
        return 0.0;
    }
    let recorded = |k: usize, j: u64| record_at(j).map_or_default(|record| record.of(k));
    let jumps = |k: usize, j: u64| record_at(j).map_or(&[][..], |record| record.jumps_of(k));
    plan.averaged(memory, (at, recorded), jumps, feedback, series, outputs)
}

/// What a voice records of an engine sample for its evaluation (MATH §9.6,
/// §10.5), which takes the sample at an instant after its own: the
/// relaxation's record of the sample, its operators' θ and g at its instant
/// after its events and the frequencies there of the self-loops whose
/// band-limited form the series gives, and under ADAA-1 at its middle,
/// whether it sounds there, and what the events did to its evaluation, the
/// stages whose feedback starts anew and the graph that it takes.
#[derive(Debug, Clone)]
struct Record {
    /// Whether the voice sounded over the sample and recorded what its
    /// evaluation takes of it: under the relaxation its record of the sample,
    /// and under a kernel (MATH §10) its operators' θ and g at the sample's end
    /// before its events, in `end`, and their increments.
    sounded: bool,
    /// Its operators' θ and g at the sample's start, after the events there.
    start: Vec<(f64, f64)>,
    /// At its end, before its events.
    end: Vec<(f64, f64)>,
    /// Its graph's feedback stages' lags over it, room for one for each
    /// operator.
    lags: Vec<Lag>,
    /// The stages' operators' θ and g at their substeps' instants, room for
    /// each operator at the most substeps that a sample takes.
    substeps: Vec<(f64, f64)>,
    /// How many of `substeps` it holds.
    used: usize,
    /// Whether the voice sounds at the sample's instant, after its events.
    sounds: bool,
    /// Its operators' θ and g there.
    values: Vec<(f64, f64)>,
    /// Their frequencies there in cycles an engine sample, for the operators
    /// whose self-loops the series can take, 0 for the others.
    frequencies: Vec<f64>,
    /// The operators whose stages' feedback the events start anew, by the
    /// operator that each stage's feedback edge enters.
    renewed: Vec<bool>,
    /// Whether the events start a new voice, whose count of silent samples
    /// starts anew.
    fresh: bool,
    /// The graph that the events give the evaluation, by its index among the
    /// voice's.
    plan: Option<usize>,
    /// What scales the voice's output at its instant, its note's volume (MATH §14) and the
    /// fade of a voice that another part took (§13.2).
    scale: f64,
    /// Each operator's phase increment over the sample.
    step: Vec<f64>,
    /// Under ADAA-1, each operator's θ and g at the sample's middle.
    middle: Vec<(f64, f64)>,
    /// Its phase's increment over the sample's first half.
    first: Vec<f64>,
    /// Its frequency at the middle, as `frequencies` holds them.
    middle_frequencies: Vec<f64>,
    /// Under a kernel, the jumps of each operator's gain inside the sample
    /// (MATH §10.9), `room` for each, in their order.
    jumps: Vec<Jump>,
    /// How many of its room each operator's jumps take.
    counts: Vec<usize>,
    /// The room for each operator's jumps: `osc.max_pieces` boundaries and an
    /// envelope's ends.
    room: usize,
}

impl Record {
    /// What the relaxation takes of its sample, from an instant.
    fn sampled(&self, from: Instant) -> Sampled<'_> {
        Sampled {
            from,
            start: &self.start,
            end: &self.end,
            lags: &self.lags,
            substeps: &self.substeps[..self.used],
        }
    }

    /// A record of a voice of so many operators with room for so many
    /// substeps a sample and for the jumps of a sample of so many pieces at
    /// most, none where its memory cannot be had.
    fn new(operators: usize, steps: u64, pieces: u64) -> Option<Self> {
        let room = usize::try_from(pieces).ok()?.checked_add(ENDS)?;
        Some(Self {
            sounded: false,
            start: filled(operators, (0.0, 0.0))?,
            end: filled(operators, (0.0, 0.0))?,
            lags: filled(operators, Lag::default())?,
            substeps: filled(
                usize::try_from(steps.saturating_sub(1)).ok()?.checked_mul(operators)?,
                (0.0, 0.0),
            )?,
            used: 0,
            sounds: false,
            values: filled(operators, (0.0, 0.0))?,
            frequencies: filled(operators, 0.0)?,
            renewed: filled(operators, false)?,
            fresh: false,
            plan: None,
            scale: 1.0,
            step: filled(operators, 0.0)?,
            middle: filled(operators, (0.0, 0.0))?,
            first: filled(operators, 0.0)?,
            middle_frequencies: filled(operators, 0.0)?,
            jumps: filled(operators.checked_mul(room)?, Jump::default())?,
            counts: filled(operators, 0)?,
            room,
        })
    }

    /// What it holds of operator k as a kernel takes it ([`Recorded`]): its
    /// values after the events where the voice sounds there, and the rest where
    /// it sounded over the sample, each 0 otherwise.
    fn of(&self, k: usize) -> Recorded {
        let (after, frequency) = if self.sounds {
            (
                self.values.get(k).copied().unwrap_or_default(),
                self.frequencies.get(k).copied().unwrap_or(0.0),
            )
        } else {
            ((0.0, 0.0), 0.0)
        };
        if !self.sounded {
            return Recorded {
                after,
                frequency,
                ..Recorded::default()
            };
        }
        Recorded {
            after,
            before: self.end.get(k).copied().unwrap_or_default(),
            step: self.step.get(k).copied().unwrap_or(0.0),
            middle: self.middle.get(k).copied().unwrap_or_default(),
            first: self.first.get(k).copied().unwrap_or(0.0),
            frequency,
            middle_frequency: self.middle_frequencies.get(k).copied().unwrap_or(0.0),
        }
    }

    /// Whether it holds nothing that an evaluation takes: the voice sounds
    /// neither over its sample nor at its instant, and no event there changed
    /// its evaluation. As such it is as good as opened anew.
    fn is_empty(&self) -> bool {
        !(self.sounded || self.sounds || self.fresh || self.plan.is_some() || self.renewed.contains(&true))
    }

    /// Opened for a sample: nothing recorded of it yet.
    fn open(&mut self) {
        self.sounded = false;
        self.used = 0;
        self.counts.fill(0);
        self.sounds = false;
        self.renewed.fill(false);
        self.fresh = false;
        self.plan = None;
        self.scale = 1.0;
    }

    /// The jumps of operator k's gain inside its sample, in their order, none
    /// where the voice did not sound over it.
    fn jumps_of(&self, k: usize) -> &[Jump] {
        let count = if self.sounded {
            self.counts.get(k).copied().unwrap_or(0)
        } else {
            0
        };
        let start = k.saturating_mul(self.room);
        self.jumps.get(start..start.saturating_add(count)).unwrap_or(&[])
    }

    /// Adds a jump of operator k's gain after those that it holds, nothing
    /// where its room is full.
    fn push(&mut self, k: usize, jump: Jump) {
        let Some(&count) = self.counts.get(k) else {
            return;
        };
        if count < self.room {
            self.jumps[k * self.room + count] = jump;
            self.counts[k] = count + 1;
        }
    }

    /// Adds a jump of operator k's gain among those that it holds, in their
    /// order, nothing where its room is full.
    fn insert(&mut self, k: usize, jump: Jump) {
        let Some(&count) = self.counts.get(k) else {
            return;
        };
        if count >= self.room {
            return;
        }
        let start = k * self.room;
        let held = &mut self.jumps[start..=start + count];
        let place = held[..count]
            .iter()
            .position(|other| other.at > jump.at)
            .unwrap_or(count);
        held.copy_within(place..count, place + 1);
        held[place] = jump;
        self.counts[k] = count + 1;
    }
}

/// One voice of a part (MATH §13), a slot that keeps what its last note
/// leaves for the next (§13.2).
#[derive(Debug, Clone)]
pub struct Voice {
    /// What its signals keep.
    state: State,
    /// What its feedback keeps (MATH §9.6, §9.7), at the instant of its last
    /// evaluation.
    memory: Memory,
    /// The graphs that it plays (MATH §8.3), room for each taken when the
    /// engine is prepared: the one that its evaluation takes, and those that
    /// its records in flight give it; under `graph.algorithm_scope = voice`
    /// its part's at its notes' key-ons, under `patch` its part's at its new
    /// notes' and at the changes of its patch while it plays.
    plans: Vec<Plan>,
    /// The latest of them, at the instant of its last record.
    latest: usize,
    /// The one that its evaluation takes.
    evaluating: usize,
    /// What it records of its last samples, a ring of so many that its
    /// evaluation can take the sample that lies sₒᵤₜ before the last.
    records: Vec<Record>,
    /// Its operators' outputs at the instant of its last evaluation.
    outputs: Vec<f64>,
    /// Whether it sounded there.
    sounding: bool,
    /// Room for the Kapteyn coefficients of a self-loop's band-limited form at
    /// an instant (MATH §9.5), as many as the engine's table holds.
    room: Vec<f64>,
    /// The parts of the last sample (MATH §2.5).
    parts: Parts,
    /// The rates' key over it (MATH §4.7).
    keys: Keys,
    /// The ends of its operators' envelopes' segments inside it, with T on
    /// either side, by the operators' indices.
    ends: Vec<[Option<End>; ENDS]>,
    /// The samples, up to its last evaluated, at which every operator's gain
    /// has been 0 since the last at which one was not (MATH §13.4).
    silent: f64,
    /// What scales its output beside its graph.
    scale: Scale,
    /// The sample of its last record and of its last evaluation, none before
    /// the first.
    recorded: Option<u64>,
    /// The sample of its last evaluation.
    evaluated: Option<u64>,
    /// Its operators' outputs as jets at the instant of its last jets
    /// ([`Voice::jets`]).
    jets: Vec<Jet>,
    /// The working room of its loops' jets.
    loops: Room,
    /// What it finds of its output's discontinuities inside the last sample
    /// that it integrated (MATH §10.10).
    discontinuities: Discontinuities,
    /// The stretch of samples in which nothing of its laws changes, where it is in
    /// one.
    steady: Steady,
}

impl Voice {
    /// A voice of so many operators that has had no note, from an instant on,
    /// the budget of a sample's parts `osc.max_pieces`, with room for so many
    /// Kapteyn coefficients, the terms of the engine's table (MATH §9.5), for
    /// its operators' values at so many substeps of a sample, the most that
    /// the relaxation takes ([`crate::configuration::Feedback::steps`]), and
    /// for the records of so many samples, sₒᵤₜ + 1 at least for an
    /// evaluation sₒᵤₜ samples after its record (MATH §10.5), 1 at least: its
    /// memory taken now, as the engine is prepared and never on the audio
    /// thread (MATH §13.1), or none where it cannot be had.
    #[must_use]
    pub fn new(operators: usize, max_pieces: u64, terms: usize, steps: u64, depth: usize, at: Instant) -> Option<Self> {
        let operator = Operator::new(at);
        let motion = Motion::new(at);
        Some(Self {
            state: State {
                note: None,
                transposed: 0.0,
                scaling: 0.0,
                own: 0.0,
                held: false,
                ended: None,
                lfo: None,
                operators: filled(operators, operator)?,
                saved: filled(operators, operator)?,
                motion,
                saved_motion: motion,
                from: at,
                span_parts: Parts::new(max_pieces)?,
                span_keys: Keys::new(max_pieces)?,
            },
            memory: Memory::new(operators, depth.max(1))?,
            plans: each(depth.max(1).checked_add(1)?, || Plan::room(operators))?,
            latest: 0,
            evaluating: 0,
            records: each(depth.max(1), || Record::new(operators, steps, max_pieces))?,
            outputs: filled(operators, 0.0)?,
            sounding: false,
            room: filled(terms, 0.0)?,
            parts: Parts::new(max_pieces)?,
            keys: Keys::new(max_pieces)?,
            ends: filled(operators, [None; ENDS])?,
            silent: 0.0,
            scale: Scale::NONE,
            recorded: None,
            evaluated: None,
            jets: filled(operators, Jet::ZERO)?,
            loops: Room::new(operators)?,
            discontinuities: Discontinuities::new(operators, max_pieces)?,
            steady: Steady::new(operators, steps)?,
        })
    }

    /// Takes it back to a voice that has had no note, from an instant on, as
    /// [`Voice::new`] gives it (MATH §0.3).
    pub fn reset(&mut self, at: Instant) {
        let Self {
            state,
            memory,
            plans,
            latest,
            evaluating,
            records,
            outputs,
            sounding,
            silent,
            scale,
            recorded,
            evaluated,
            discontinuities,
            steady,
            // Working room, written before it is read.
            room: _,
            parts: _,
            keys: _,
            ends: _,
            jets: _,
            loops: _,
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
            saved,
            motion,
            saved_motion,
            from,
            span_parts: _,
            span_keys: _,
        } = state;
        *note = None;
        *transposed = 0.0;
        *scaling = 0.0;
        *own = 0.0;
        *held = false;
        *ended = None;
        *lfo = None;
        operators.fill(Operator::new(at));
        saved.fill(Operator::new(at));
        *motion = Motion::new(at);
        *saved_motion = *motion;
        *from = at;
        memory.reset();
        plans.iter_mut().for_each(Plan::clear);
        *latest = 0;
        *evaluating = 0;
        records.iter_mut().for_each(Record::open);
        outputs.fill(0.0);
        *sounding = false;
        *silent = 0.0;
        *scale = Scale::NONE;
        *recorded = None;
        *evaluated = None;
        discontinuities.clear();
        steady.reset();
    }

    /// The index of an instant's record in its ring.
    fn slot(&self, at: Instant) -> usize {
        let depth = u64::try_from(self.records.len()).unwrap_or(u64::MAX).max(1);
        usize::try_from(at.sample() % depth).unwrap_or(0)
    }

    /// The index among its graphs at which its events give it a graph at an
    /// instant: the one that an earlier event there gave it, or the next.
    fn plan_at(&self, at: Instant) -> usize {
        self.records[self.slot(at)]
            .plan
            .unwrap_or_else(|| (self.latest + 1) % self.plans.len())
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

    /// What it recorded of operator k at an instant that its ring holds, as a
    /// kernel of MATH §10 takes it ([`Recorded`]), as MATH §16's suites read
    /// it: none after its last record or before the first that its ring still
    /// holds.
    #[must_use]
    pub fn recorded(&self, k: usize, at: Instant) -> Option<Recorded> {
        let (last, sample) = (self.recorded?, at.sample());
        let depth = u64::try_from(self.records.len()).ok()?;
        (sample <= last && last - sample < depth).then(|| self.records[self.slot(at)].of(k))
    }

    /// The jumps of operator k's gain inside the sample that ends at an
    /// instant that its ring holds (MATH §10.9, [`Jump`]), in their order, as
    /// it recorded them under a kernel, as MATH §16's suites read them: none
    /// after its last record or before the first that its ring still holds.
    #[must_use]
    pub fn jumps(&self, k: usize, at: Instant) -> Option<&[Jump]> {
        let (last, sample) = (self.recorded?, at.sample());
        let depth = u64::try_from(self.records.len()).ok()?;
        (sample <= last && last - sample < depth).then(|| self.records[self.slot(at)].jumps_of(k))
    }

    /// Its operators' outputs at the instant of its last evaluation, OP1
    /// first.
    #[must_use]
    pub fn outputs(&self) -> &[f64] {
        &self.outputs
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
        self.state.motion.at(at, context).envelope.level(at)
    }

    /// Its moving part of the pitch λ with its slope on the side after an
    /// instant at or after its last sample's end, before its next sample, as
    /// its jets take them (MATH §10.10, [`pieces::after`]); none before its
    /// first note, and none where the walk from there gives way to its
    /// fallback.
    #[must_use]
    pub fn moving(&self, at: Instant, context: &Context<'_>) -> Option<Moving> {
        let state = &self.state;
        state.note?;
        state.moving(at, state.motion, context)
    }

    /// What moves its pitch at an instant at or after its last sample's end,
    /// before its next sample, as MATH §16's suites read it: its pitch
    /// envelope taken to the instant through the ends of its segments, and the
    /// LFO that it takes there; none before its first note.
    #[must_use]
    pub fn controls(&self, at: Instant, context: &Context<'_>) -> Option<Controls> {
        let state = &self.state;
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

    /// What an operator gives at an instant at or after its last sample's end,
    /// before its next sample: its θ and its envelope's stage at its last
    /// instant, and its gain, level and pitch at the instant, the gain and the
    /// level from its envelope's piece of law at its last instant, as MATH
    /// §16's suites read them; none beyond its operators or before its first
    /// note.
    #[must_use]
    pub fn probe(&self, k: usize, at: Instant, context: &Context<'_>) -> Option<Probe> {
        let state = &self.state;
        if state.note.is_none() || !state.holds(context) {
            return None;
        }
        let operator = state.operators.get(k)?;
        context.patch.operators.get(k)?;
        let motion = state.motion.at(at, context);
        Some(Probe {
            phase: operator.phase.turns(),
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
    /// from its state (§9.6). A new voice, whose last note has ended or that
    /// has had none, starts its envelopes from T(L4) at the new offsets, its
    /// phases without OSC KEY SYNC run on from its last note's end at their
    /// last increments, and its feedback anew (§9.6, §9.7); a voice's first
    /// note settles its switches at its patch's. The note's offsets act at
    /// once, a change's ramp under way ending there (§4.7), and under
    /// `graph.algorithm_scope = voice` the voice takes its part's graph, the
    /// feedback state of each operator whose component that alters starting
    /// anew where it sounds (§8.3). Nothing for a voice without room for the
    /// patch.
    pub fn key_on(&mut self, at: Instant, note: Note, portamento: Portamento, nth: u64, context: &Context<'_>) {
        self.steady.end();
        let state = &mut self.state;
        let scoped = context.configuration.algorithm_scope == AlgorithmScope::Voice;
        // A graph is taken under voice scope at every key-on, and under patch
        // scope at a new voice's.
        let takes = scoped || state.note.is_none() || state.ended.is_some();
        if !state.holds(context) || (takes && !self.plans[0].has_room_for(&context.patch.plan)) {
            return;
        }
        let (patch, configuration) = (context.patch, context.configuration);
        let rate = configuration.sample_rate;
        let first = state.note.is_none();
        let ended = state.ended.take();
        let fresh = first || ended.is_some();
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
        state.motion.envelope.key_on(at, &patch.pitch_envelope, rate);
        state.motion.portamento = portamento;
        state.lfo = (configuration.lfo_scope == LfoScope::Voice).then(|| {
            let lfo = &patch.lfo;
            Lfo::of_voice(context.lfo, at, lfo.sync, lfo.delay, rate, context.streams.voices, nth)
        });
        for (k, (operator, compiled)) in state.operators.iter_mut().zip(&patch.operators).enumerate() {
            operator.offset = offset_of(compiled, state.scaling, note.velocity);
            operator.ramp = None;
            if first {
                operator.switch = Ramp::settled(compiled.on, at);
            }
            operator.phase = if patch.key_sync {
                Phase::ZERO
            } else {
                match configuration.free_phase_start {
                    FreePhaseStart::Continue => ended.map_or(operator.phase, |end| {
                        Phase::new(run_on(operator.phase.turns(), operator.step, at.samples_since(end)))
                    }),
                    FreePhaseStart::Zero => Phase::ZERO,
                    FreePhaseStart::Random => {
                        let number = u64::try_from(k + 1).unwrap_or(u64::MAX);
                        let stream = Streams::note(context.streams.phases, nth);
                        Phase::new(random::phase(random::value(stream, number)))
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
        // What the key-on does to the evaluation, which takes it at its instant.
        let (index, slot) = (self.slot(at), self.plan_at(at));
        let record = &mut self.records[index];
        if takes {
            if !fresh {
                patch.plan.changed(&self.plans[self.latest], &mut record.renewed);
            }
            self.plans[slot].copy_from(&patch.plan);
            self.latest = slot;
            record.plan = Some(slot);
        }
        if fresh {
            record.renewed.fill(true);
            record.fresh = true;
        }
    }

    /// The note's key-off at an instant, once neither its key nor the sustain
    /// pedal holds it (MATH §4.5): each envelope's segment 3 from where it is,
    /// and the pitch envelope's (§5). Nothing where no key holds it.
    pub fn key_off(&mut self, at: Instant, context: &Context<'_>) {
        self.steady.end();
        let state = &mut self.state;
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
        self.steady.end();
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
        self.steady.end();
        let state = &mut self.state;
        if !state.sounds(context) {
            return;
        }
        if let Some(note) = state.note.as_mut() {
            note.per_note = per_note;
        }
        if context.configuration.scaling_key == ScalingKey::Pitch {
            state.scaling = onset(state.place(context), per_note, context.configuration);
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

    /// Its portamento at an instant (MATH §7.3), taken there from where it is,
    /// as the walk takes it, so that a glissando that goes on toward another
    /// target keeps its progress; none before its first note.
    #[must_use]
    pub fn portamento(&self, at: Instant, context: &Context<'_>) -> Option<Portamento> {
        let state = &self.state;
        state.note?;
        Some(state.motion.at(at, context).portamento)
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
        self.steady.end();
        let state = &mut self.state;
        let Some(note) = state.note.as_mut() else {
            return;
        };
        note.key = key;
        if let Some(per_note) = per_note {
            note.per_note = per_note;
        }
        let per_note = note.per_note;
        let (patch, configuration) = (context.patch, context.configuration);
        state.transposed = transposed_key(
            key,
            patch.transpose,
            context.note_shift,
            configuration.transpose_octave,
            context.tuning.period(),
        );
        if configuration.scaling_key == ScalingKey::Pitch {
            state.scaling = onset(state.place(context), per_note, context.configuration);
        }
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
    /// T, through the end level of `eg.end_db` from or to silence (§4.7); each
    /// envelope whose parameters or rates' key change, and the pitch envelope
    /// where its own do, are re-anchored there (§4.7, §5); its own LFO takes a
    /// new speed or DELAY under `lfo.scope = voice` (§6.1, §6.5); and under
    /// `graph.algorithm_scope = patch` the feedback state of each operator
    /// whose component the new graph alters starts anew, while under `voice`
    /// the voice keeps its graph (§8.3). Nothing for a voice that has had no
    /// note, nor for one without room for either patch.
    pub fn change(&mut self, at: Instant, old: &Context<'_>, new: &Context<'_>) {
        self.steady.end();
        let Some(note) = self.state.note else {
            return;
        };
        if !self.state.holds(old) || !self.state.holds(new) {
            return;
        }
        for (k, compiled) in new.patch.operators.iter().enumerate() {
            self.switch(at, k, compiled.on, new);
        }
        let state = &mut self.state;
        let configuration = new.configuration;
        let rate = configuration.sample_rate;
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
        let transposed = transposed_key(
            note.key,
            new.patch.transpose,
            new.note_shift,
            configuration.transpose_octave,
            new.tuning.period(),
        );
        let scaling = match configuration.scaling_key {
            ScalingKey::Pitch => onset(Place::new(transposed, new.tuning), note.per_note, configuration),
            ScalingKey::Key => finite(state.scaling + finite(transposed - state.transposed)),
            ScalingKey::OnsetPitch => {
                let there = |key: f64| onset(Place::new(key, new.tuning), state.own, configuration);
                finite(state.scaling + finite(there(transposed) - there(state.transposed)))
            }
        };
        if old.patch.pitch_envelope != new.patch.pitch_envelope {
            after.envelope.change(at, &new.patch.pitch_envelope, rate);
        }
        let key = state.rates_key(at, before, old);
        let end = end_level(configuration.end_db);
        let glide = glide(new);
        for (k, compiled) in new.patch.operators.iter().enumerate() {
            let offset = state.offset_at(k, at, before, old);
            let was = (state.transposed, state.scaling);
            let previous = state.law(&old.patch.operators[k], was, at, before, old);
            let next = state.law(compiled, (transposed, scaling), at, after, new);
            let operator = &mut state.operators[k];
            if next.map(f64::to_bits) != previous.map(f64::to_bits) {
                operator.ramp = LevelRamp::between(offset, next, &operator.envelope, at, end, glide);
            }
            operator.offset = offset_of(compiled, scaling, note.velocity);
        }
        state.motion = after;
        state.transposed = transposed;
        state.scaling = scaling;
        let moved = state.rates_key(at, after, new);
        for (k, compiled) in new.patch.operators.iter().enumerate() {
            if old.patch.operators[k].envelope != compiled.envelope || !same(moved, key) {
                state.operators[k]
                    .envelope
                    .change(at, &compiled.envelope, &configuration.envelope, moved);
            }
        }
        state.pass_ends(at, new);
        if let Some(lfo) = state.lfo.as_mut() {
            let (was, is) = (&old.patch.lfo, &new.patch.lfo);
            if !same(was.speed, is.speed) {
                lfo.set_speed(at, is.speed, rate);
            }
            if !same(was.delay, is.delay) {
                lfo.set_delay(at, is.delay, rate);
            }
        }
        if configuration.algorithm_scope == AlgorithmScope::Patch
            && old.patch.plan != new.patch.plan
            && self.plans[0].has_room_for(&new.patch.plan)
        {
            // The new graph, which the evaluation takes at the change's
            // instant, the feedback of each stage that it alters anew, and the κ of the
            // others on their way.
            let (index, slot) = (self.slot(at), self.plan_at(at));
            let record = &mut self.records[index];
            new.patch.plan.changed(&old.patch.plan, &mut record.renewed);
            if let Ok([next, latest]) = self.plans.get_disjoint_mut([slot, self.latest]) {
                next.copy_ways(latest);
            }
            let graphs = (&old.patch.plan, &new.patch.plan);
            self.plans[slot].succeed(graphs, at, movement(configuration));
            self.latest = slot;
            record.plan = Some(slot);
        }
    }

    /// The graph that it plays (MATH §8.3): its own under
    /// `graph.algorithm_scope = voice`, its part's under `patch`.
    #[must_use]
    pub fn graph(&self) -> &Plan {
        &self.plans[self.latest]
    }

    /// The level T at an instant of its loudest carrier, its offset O included
    /// and the amplitude modulation not, as `voice.steal = quietest` compares
    /// voices (MATH §13.2); −∞ where every carrier is silent, or for a voice
    /// that does not sound.
    #[must_use]
    pub fn loudest(&self, at: Instant, context: &Context<'_>) -> f64 {
        let state = &self.state;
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
        self.steady.end();
        self.state.ended = Some(at);
        self.state.held = false;
    }

    /// Integrates the sample that runs one engine sample from an instant by the
    /// laws that held over it (MATH §0.3), its record opened first: each
    /// operator's phase by its increment over the sample's pieces (§2.5), its
    /// envelope run over the sample at the rates' key (§4.7), and the pitch
    /// envelope and the portamento taken to the sample's end; and under
    /// `relaxation` it records what the relaxation's lags take of the sample
    /// (§9.6, [`Sampled`]), which its evaluation integrates: its operators' θ
    /// and g at the sample's two ends, each feedback stage's lag, and the
    /// stage's operators' θ and g at its substeps' instants, as
    /// [`Voice::within`] gives them. Where the engine's reach R is above 0
    /// under no kernel, it finds the jumps of its output at the corners of its
    /// operators' envelopes and at the discontinuities of its pitch inside the
    /// sample (MATH §10.10, [`Voice::found`]). Nothing more for a voice that
    /// does not sound.
    ///
    /// A sample in which nothing of its laws changes and that follows one that was
    /// walked takes the walk's increments and its levels' closed forms (the module
    /// `steady`) at a small part of the walk's cost, up to the first sample in which a
    /// law may have a corner or an event.
    pub fn advance(&mut self, from: Instant, context: &Context<'_>) {
        if self.steady.holds(from, context) {
            self.run_steadily(from, context);
            return;
        }
        self.walk(from, context);
        // Under a kernel each sample records more than its end's values, and a
        // fade ends within a sample, as the ways of the volume and of κ do.
        let to = from.after(1.0).unwrap_or(from);
        let configuration = context.configuration;
        if configuration.kernel.order == 0 && self.scale.fading.is_none() && self.state.sounds(context) {
            self.steady
                .settle(&self.state, &mut self.parts, &mut self.keys, to, context);
            let volume = self.scale.volume.end(movement(configuration));
            let ends = [volume, self.graph().next_end(to)];
            for end in ends.into_iter().flatten().filter(|&end| end > to) {
                self.steady.stop_before(end);
            }
        }
    }

    /// Integrates a sample of a stretch in which nothing of its laws changes
    /// ([`Steady::run`]), under no kernel, as [`Voice::walk`] does.
    fn run_steadily(&mut self, from: Instant, context: &Context<'_>) {
        let to = from.after(1.0).unwrap_or(from);
        let index = self.slot(to);
        self.discontinuities.clear();
        let (configuration, count) = (context.configuration, context.patch.operators.len());
        let feedback = &configuration.feedback;
        let relaxation = feedback.model == FeedbackModel::Relaxation;
        let record = &mut self.records[index];
        record.open();
        // θ and g at its start, which the sample before left.
        let start = self.steady.values(from, context).map(|values| {
            if relaxation {
                record.start[..count].copy_from_slice(&values[..count]);
            }
        });
        self.steady.run(&mut self.state, &mut self.parts, (from, to), context);
        if !relaxation {
            return;
        }
        if start.is_none() {
            self.state.within(0.0, &mut record.start[..count], context);
        }
        if let Some(values) = self.steady.values(to, context) {
            record.end[..count].copy_from_slice(&values[..count]);
        }
        let plan = &self.plans[self.latest];
        let rate = configuration.sample_rate;
        substeps_take(&mut self.state, record, plan, context);
        if self.evaluated == Some(from.sample()) {
            plan.integrate(&mut self.memory, &record.sampled(from), &self.outputs, feedback, rate);
            record.sounded = false;
        }
    }

    /// How many samples from its last evaluation's instant on it can take at once
    /// ([`Voice::run`]): those left of a stretch in which nothing of its laws changes.
    pub(crate) fn ahead(&self, from: Instant, context: &Context<'_>) -> u64 {
        if self.evaluated == Some(from.sample()) {
            self.steady.left(from, context)
        } else {
            0
        }
    }

    /// Takes the samples after an instant at once, [`Voice::ahead`] and as many as `out`
    /// and `silences` have room for and [`RUN`] at most, their outputs into the one and
    /// whether it is silent at each ([`Voice::silent`]) into the other, and gives how
    /// many they are, as [`Voice::advance`], [`Voice::output`] and [`Voice::flush`] take
    /// them one after another.
    pub(crate) fn run(
        &mut self,
        from: Instant,
        bench: &mut Bench,
        context: &Context<'_>,
        (out, silences): (&mut [f64], &mut [bool]),
    ) -> usize {
        let configuration = context.configuration;
        let ahead = usize::try_from(self.ahead(from, context)).unwrap_or(usize::MAX);
        let count = ahead.min(out.len()).min(silences.len()).min(RUN);
        if count == 0 {
            return 0;
        }
        let operators = context.patch.operators.len();
        for (k, &output) in self.outputs.iter().enumerate().take(operators) {
            bench.rows.outputs.row_mut(k)[0] = output;
        }
        self.discontinuities.clear();
        let series = context.series.is_some() && self.plans[self.evaluating].series_operators().next().is_some();
        let rooms = (&mut self.parts, &mut *bench);
        self.steady
            .run_over(&mut self.state, rooms, (from, count), series, context);
        if series {
            self.frequencies_over(bench, (from, count), context);
        }
        let Bench { rows, starts, .. } = bench;
        let limit = (configuration.idle_s * configuration.sample_rate).ceil();
        for (j, silence) in (1..=count).zip(silences.iter_mut()) {
            *silence = (0..operators).all(|k| rows.gains.row(k)[j] == 0.0);
            self.silent = if *silence { self.silent + 1.0 } else { 0.0 };
            rows.idle[j] = *silence && self.silent >= limit;
        }
        let plan = &self.plans[self.evaluating];
        plan.run(
            &mut self.memory,
            rows,
            (from, count),
            (
                &configuration.feedback,
                configuration.sample_rate,
                configuration.flush_below,
            ),
            context.series.map(|table| Kapteyn {
                table,
                room: &mut self.room,
            }),
            &mut |substep, order, inside| {
                let (rooms, place) = ((&mut self.parts, &starts[..]), (from, substep));
                self.steady.within(&self.state, rooms, place, order, inside, context);
            },
        );
        let divisor = divisor(plan, configuration.normalization);
        for (j, (out, sum)) in out.iter_mut().zip(&rows.sums[1..=count]).enumerate() {
            *out = finite(sum / divisor * self.scale.at(from.later(j + 1), context));
        }
        for (k, output) in self.outputs.iter_mut().enumerate().take(operators) {
            *output = rows.outputs.row(k)[count];
        }
        self.sounding = true;
        self.record(from.later(count), context);
        self.evaluated = self.recorded;
        count
    }

    /// The frequencies over a run of samples from an instant, after which it stands, of
    /// the self-loops that the series can take, into the bench's rows from entry 1 on:
    /// those of its record at the instant where the pitch holds still, and else those of λ
    /// as the run took it.
    fn frequencies_over(&self, bench: &mut Bench, (from, count): (Instant, usize), context: &Context<'_>) {
        let first = &self.records[self.slot(from)];
        for (k, _) in self.plans[self.evaluating].series_operators() {
            let frequencies = &mut bench.rows.frequencies.row_mut(k)[1..=count];
            if !self.steady.moves() {
                frequencies.fill(first.frequencies[k]);
                continue;
            }
            let (ratio, fixed) = rated(&context.patch.operators[k], context.configuration.sample_rate);
            let constant = self.state.constant(k, context);
            if bench.path.frequencies(ratio, constant, fixed, frequencies) {
                continue;
            }
            for (j, frequency) in frequencies.iter_mut().enumerate() {
                *frequency = self
                    .state
                    .frequency_from(k, from.later(j + 1), self.state.motion, context);
            }
        }
    }

    /// Integrates a sample as [`Voice::advance`] says, walking it: its pieces,
    /// its operators over them, and the discontinuities inside it.
    fn walk(&mut self, from: Instant, context: &Context<'_>) {
        let to = from.after(1.0).unwrap_or(from);
        let index = self.slot(to);
        self.records[index].open();
        self.discontinuities.clear();
        let state = &mut self.state;
        if !state.sounds(context) {
            return;
        }
        let (patch, configuration) = (context.patch, context.configuration);
        let count = patch.operators.len();
        let rate = configuration.sample_rate;
        state.from = from;
        state.saved[..count].copy_from_slice(&state.operators[..count]);
        let start = state.motion;
        state.saved_motion = start;
        let lfo = state.lfo.as_ref().unwrap_or(context.lfo);
        let moving = signals(start, state.ways(context), lfo, context, state.highest(context));
        pieces::sample(&mut self.parts, from, &moving);
        // Where R is above 0 under no kernel, the discontinuities inside the
        // sample, whose jumps the part band-limits (MATH §10.10).
        let correcting = configuration.reach > 0 && configuration.kernel.order == 0;
        if correcting {
            let operators = &state.operators;
            let factors = (&self.scale, &self.plans[self.latest]);
            self.discontinuities
                .find(&self.parts, (from, &moving), factors, operators, context);
        }
        let base = state.base((state.transposed, state.scaling), context);
        rates_keys(&mut self.keys, base, from, 1.0, &moving, context);
        let finding = correcting.then(|| {
            self.discontinuities
                .finding(&self.parts, &self.keys, (from, base, &moving), context)
        });
        run_operators(state, &self.parts, &self.keys, &mut self.ends, finding, from, context);
        state.motion = start.at(to, context);
        let plan = &self.plans[self.latest];
        let feedback = &configuration.feedback;
        let order = configuration.kernel.order;
        let relaxation = feedback.model == FeedbackModel::Relaxation;
        let record = &mut self.records[index];
        if relaxation || order > 0 {
            state.within(1.0, &mut record.end[..count], context);
        }
        if relaxation {
            relaxation_takes(state, record, plan, context);
        }
        // Whether its evaluation has kept up with its records, so that its
        // feedback's memory is the one at the sample's start.
        let known = self.evaluated == Some(from.sample());
        if self.discontinuities.any() {
            let returning = Returning {
                memory: &mut self.memory,
                room: &mut self.loops,
                terms: &mut self.room,
                sampled: (relaxation && known).then(|| record.sampled(from)),
                outputs: &self.outputs,
                known,
            };
            discontinuities_take(
                state,
                &self.parts,
                plan,
                &mut self.discontinuities,
                &mut self.jets,
                &self.scale,
                returning,
                context,
            );
        }
        if order > 0 {
            let flight = in_flight(&self.plans, self.evaluating, self.latest);
            kernels_take(state, record, flight, from, context);
            jumps_take(state, record, &self.ends, from, context);
        } else if relaxation && known {
            // Its lags over the sample at once, so that the events at its end find
            // them taken.
            plan.integrate(&mut self.memory, &record.sampled(from), &self.outputs, feedback, rate);
            record.sounded = false;
        }
    }

    /// Its operators' θ in turns and gains g at τ samples into the last sample
    /// that it integrated, into `out` by their indices, as the relaxation takes
    /// them (MATH §9.6): at 0 its states at the sample's start, at 1 at its end
    /// before the events there, and between them its states at the start run
    /// over the part of the sample up to τ, as the sample itself is walked and
    /// run ([`pieces::span`], [`Keys::span`]).
    pub fn within(&mut self, samples: f64, out: &mut [(f64, f64)], context: &Context<'_>) {
        if self.state.holds(context) {
            self.state.within(samples, out, context);
        }
    }

    /// The volume with which its note starts, or with which a mono part goes on to it, a
    /// factor of its output that is there at once (MATH §14).
    pub const fn set_volume(&mut self, volume: f64) {
        self.steady.end();
        self.scale.volume = Way::still(volume);
    }

    /// Gives its note another volume at an instant, to which it goes in a straight line over
    /// so many samples (MATH §7.1, §14).
    pub fn move_volume(&mut self, at: Instant, volume: f64, length: f64) {
        self.steady.end();
        self.scale.volume.turn(at, volume, length);
    }

    /// Ends what it has kept from one sample to the next, its context having changed where
    /// the count of its part's changes has not.
    pub const fn unsettle(&mut self) {
        self.steady.end();
    }

    /// Starts its fade at an instant, another part having taken it (MATH
    /// §13.2): its evaluations from that instant on scale its output by the
    /// fade, until its next note's key-on.
    pub fn fade(&mut self, at: Instant) {
        self.steady.end();
        self.scale.fading = Some(at);
    }

    /// Records what its evaluation takes of an instant after the events there
    /// (MATH §10.5): whether it sounds there, and where it does its operators'
    /// θ and g there and, where the engine's series is given, the frequencies
    /// there of the operators whose self-loops the series takes there (§9.5).
    pub fn record(&mut self, at: Instant, context: &Context<'_>) {
        let index = self.slot(at);
        self.recorded = Some(at.sample());
        let state = &self.state;
        let record = &mut self.records[index];
        record.sounds = state.sounds(context);
        if !record.sounds {
            return;
        }
        record.scale = self.scale.at(at, context);
        let count = context.patch.operators.len();
        // In a stretch that no event has ended, what its last sample left, and the
        // frequencies of the sample before where the pitch holds still, its record
        // being the ring's one.
        let steady = self.steady.values(at, context);
        if let Some(values) = steady {
            record.values[..count].copy_from_slice(&values[..count]);
        } else {
            state.values(&mut record.values[..count], at, context);
        }
        if context.series.is_some() && (steady.is_none() || self.steady.moves()) {
            let flight = in_flight(&self.plans, self.evaluating, self.latest);
            frequencies(state, flight, at, state.motion, context, &mut record.frequencies);
        }
    }

    /// Its output at an instant from its record there (MATH §1, §8.2, §10.5,
    /// §14), an instant whose record its ring still holds: the relaxation's
    /// lags over the sample by the graph that held over it (§9.6); then what
    /// the events there did to its evaluation, the stages whose feedback they
    /// start anew, the graph that they give it and the kernels that the graph
    /// restarts (§10.9); then its operators' outputs through that graph, the
    /// feedback as `feedback.model` says: without a kernel from their θ and g
    /// there, and under one each component at its own instant from the records
    /// that follow, as far as the plan's [`Plan::reach`] goes, which the ring
    /// must hold ([`Plan::averaged`]); and the carriers' sum divided by their
    /// count or its square root as `output.carrier_normalization` says,
    /// switched off or not; 0 where it does not sound there. Its count of
    /// silent samples goes on, and once it reaches ⌈`engine.idle_s`·fₑ⌉ its
    /// feedback's states are set to 0 (§13.4).
    pub fn evaluate(&mut self, at: Instant, context: &Context<'_>) -> f64 {
        let configuration = context.configuration;
        let (feedback, rate) = (&configuration.feedback, configuration.sample_rate);
        self.evaluated = Some(at.sample());
        let record = &self.records[self.slot(at)];
        if record.sounded {
            let sampled = record.sampled(Instant::at(at.sample().saturating_sub(1)));
            self.plans[self.evaluating].integrate(&mut self.memory, &sampled, &self.outputs, feedback, rate);
        }
        self.memory.renew_operators(&record.renewed);
        if record.fresh {
            self.silent = 0.0;
        }
        if let Some(slot) = record.plan {
            self.memory.restart(&self.plans[self.evaluating], &self.plans[slot]);
            self.evaluating = slot;
        }
        self.sounding = record.sounds;
        let plan = &self.plans[self.evaluating];
        let sum = if plan.kernel().order > 0 {
            let series = context.series.map(|table| Kapteyn {
                table,
                room: &mut self.room,
            });
            let sum = averaged(
                plan,
                &self.records,
                self.recorded,
                at,
                &mut self.memory,
                feedback,
                series,
                &mut self.outputs,
            );
            if !record.sounds {
                return 0.0;
            }
            sum
        } else {
            if !record.sounds {
                return 0.0;
            }
            let frequency = |k: usize| record.frequencies.get(k).copied().unwrap_or(0.0);
            let series = context.series.map(|table| Series {
                table,
                room: &mut self.room,
                frequency: &frequency,
            });
            plan.output(
                &mut self.memory,
                (at, |k| record.values[k]),
                feedback,
                series,
                &mut self.outputs,
            )
        };
        let count = context.patch.operators.len().min(record.values.len());
        if record.values[..count].iter().all(|&(_, gain)| gain == 0.0) {
            self.silent += 1.0;
            if self.silent >= (configuration.idle_s * rate).ceil() {
                self.memory.zero();
            }
        } else {
            self.silent = 0.0;
        }
        finite(sum / divisor(plan, configuration.normalization) * record.scale)
    }

    /// Its output at an instant as a jet on the side after the instant, from
    /// its state there (MATH §10.10): its operators' θ and g as jets through
    /// its graph ([`Plan::jets`]), the carriers' sum as
    /// `output.carrier_normalization` scales it, times its fade's factor where
    /// another part has taken it; 0 where it does not sound. Its loops feed back
    /// what they do at the instant that follows its last evaluation's, before the
    /// evaluation there ([`Memory::returned`]), a stage that an event there renews
    /// starting anew. None where a graph with a loop is asked for them at another
    /// instant, and where a walk of its pitch from the instant gives no first piece
    /// ([`pieces::first`]). The engine takes the jets just before and just after
    /// each event that changes the voice at its instant, their difference the jumps
    /// there.
    pub fn jets(&mut self, at: Instant, context: &Context<'_>) -> Option<Jet> {
        let index = self.slot(at);
        let state = &self.state;
        if !state.sounds(context) {
            return Some(Jet::ZERO);
        }
        let plan = &self.plans[self.latest];
        let configuration = context.configuration;
        let feedback = &configuration.feedback;
        let moving = state.moving(at, state.motion, context)?;
        let side = state.aspect((moving, false), false, at, state.motion, context);
        let sum = plan.jets(
            ((at, Side::After), |k| {
                let operator = state.operators.get(k)?;
                Some(state.jets_with(
                    k,
                    operator,
                    at,
                    state.motion,
                    (&side, Sides::default()),
                    context,
                    |offset| state.envelope_jet((k, operator), (at, offset), state.motion, &side, context),
                ))
            }),
            |to| {
                let follows = self
                    .evaluated
                    .is_none_or(|sample| sample.checked_add(1) == Some(at.sample()));
                let returned = self.memory.returned(to, feedback.model).filter(|_| follows)?;
                let renewed = self.records[index].renewed.get(to).copied().unwrap_or(false);
                Some(if renewed {
                    Returned {
                        value: 0.0,
                        lagging: None,
                    }
                } else {
                    returned
                })
            },
            (feedback, configuration.sample_rate, configuration.discontinuity_band),
            context.series.map(|table| Kapteyn {
                table,
                room: &mut self.room,
            }),
            &mut self.loops,
            &mut self.jets,
        )?;
        Some(finished(sum, plan, &self.scale, (at, Side::After), context))
    }

    /// The jumps of its output at the discontinuities inside the last sample
    /// that it integrated, at their instants in their order (MATH §10.10): the
    /// corners of its operators' envelopes there, where the engine's reach R is
    /// above 0 under no kernel and each one's run finds them all
    /// ([`Envelope::run_with_corners`]), the discontinuities of its pitch and of the depth
    /// of its amplitude modulation there
    /// ([`Voice::pitch_discontinuities`]), and the ends of its
    /// switches' ramps, of the ramps of its offsets that changes made and of
    /// its fade there ([`Voice::ramp_ends`], [`Voice::level_ends`],
    /// [`Voice::fade_end`]). The engine adds their
    /// residuals to its part's. None where R is 0, and none at an instant where
    /// the engine does not compute the jets on either side yet.
    #[must_use]
    pub fn found(&self) -> &[(Instant, Jet)] {
        &self.discontinuities.found
    }

    /// The discontinuities of its pitch and of the depth of its amplitude modulation
    /// (MATH §7.2) inside the last sample that it
    /// integrated, each at its instant, in their order (MATH §10.10,
    /// [`pieces::discontinuities`]): where the engine's reach R is above 0
    /// under no kernel and the walk of the sample's pitch took its pieces one
    /// by one, not its fallback's equal parts or the LFO's whole periods
    /// together; one at the sample's end among them, where a change lies
    /// exactly there. None elsewhere.
    #[must_use]
    pub fn pitch_discontinuities(&self) -> &[(Instant, Discontinuity)] {
        &self.discontinuities.pitches
    }

    /// The instants inside the last sample that it integrated at which one of its
    /// operators' offsets starts to go in its scaling key by another grade of its
    /// law, each with the operator's index, in their order (MATH §3.2, §10.10,
    /// [`slide::slides`]): under `scaling.key = pitch`, where the engine's reach R
    /// is above 0 under no kernel and the walk of the sample's pitch took its
    /// pieces one by one; none elsewhere.
    pub fn bends(&self) -> impl Iterator<Item = (usize, Instant)> {
        self.discontinuities.bends.iter().map(|&(k, bend)| (k, bend.at))
    }

    /// The ends of its operators' switches' ramps inside the last sample that
    /// it integrated, each with its operator's index, in the order of their
    /// instants (MATH §8.5, §10.10), where the engine's reach R is above 0
    /// under no kernel; none elsewhere.
    #[must_use]
    pub fn ramp_ends(&self) -> &[(usize, Instant)] {
        &self.discontinuities.switches
    }

    /// The ends of the ramps of its operators' offsets that changes made inside
    /// the last sample that it integrated, each with its operator's index, in
    /// the order of their instants (MATH §4.7, §10.10), where the engine's
    /// reach R is above 0 under no kernel; none elsewhere.
    #[must_use]
    pub fn level_ends(&self) -> &[(usize, Instant)] {
        &self.discontinuities.levels
    }

    /// The end of its fade inside the last sample that it integrated, where
    /// another part took it (MATH §13.2, §10.10) and the engine's reach R is
    /// above 0 under no kernel; none elsewhere.
    #[must_use]
    pub const fn fade_end(&self) -> Option<Instant> {
        self.discontinuities.fade
    }

    /// Its output at an instant after the events there, recorded and evaluated
    /// at once, as the engine evaluates it where sₒᵤₜ is 0: [`Voice::record`],
    /// then [`Voice::evaluate`].
    pub fn output(&mut self, at: Instant, context: &Context<'_>) -> f64 {
        self.record(at, context);
        self.evaluate(at, context)
    }

    /// Whether it is silent at its last evaluation's instant (MATH §13.4): it
    /// did not sound there, or every operator's gain there was 0.
    #[must_use]
    pub fn silent(&self) -> bool {
        !self.sounding || self.silent > 0.0
    }

    /// Whether it sounded at its last evaluation's instant, silent there or not.
    #[must_use]
    pub const fn sounded(&self) -> bool {
        self.sounding
    }

    /// Whether none of the records that its evaluation has yet to take sounds,
    /// so that their evaluations give 0.
    #[must_use]
    pub fn quiet(&self) -> bool {
        let Some(recorded) = self.recorded else {
            return true;
        };
        let first = self.evaluated.map_or(0, |evaluated| evaluated.saturating_add(1));
        (first..=recorded)
            .rev()
            .take(self.records.len())
            .all(|sample| !self.records[self.slot(Instant::at(sample))].sounds)
    }

    /// Takes up its samples again at an instant after a rest, before the events
    /// there ([`Voice::rests`]): nothing that it recorded is left to evaluate, so
    /// that both its last record and its last evaluation are the sample's before,
    /// from which what its loops feed back follows ([`Voice::jets`]).
    pub(crate) const fn wake(&mut self, at: Instant) {
        self.recorded = at.sample().checked_sub(1);
        self.evaluated = self.recorded;
    }

    /// Whether it takes the sample from an instant in a stretch in which nothing
    /// of its laws changes, without a walk ([`Voice::advance`]), as MATH §16's
    /// suites read it.
    #[must_use]
    pub const fn steady(&self, from: Instant, context: &Context<'_>) -> bool {
        self.steady.holds(from, context)
    }

    /// Makes it walk every sample from here on.
    pub(crate) const fn walk_always(&mut self) {
        self.steady.forbid();
    }

    /// Whether each sample from its last evaluation on would leave it as it is
    /// until an event changes it (MATH §13.4): no record of its ring holds
    /// anything that an evaluation takes, as none does once its note has ended,
    /// or it has had none, and its evaluation has come to where it ended, so that
    /// each evaluation gives 0. Its feedback's states then move by nothing but a
    /// flush, once.
    pub(crate) fn rests(&self) -> bool {
        self.records.iter().all(Record::is_empty)
    }

    /// Whether its note has ended at an instant (MATH §13.3): no key or pedal
    /// holds it, and each carrier of its graph is switched off, its factor at
    /// 0, or in segment 3 or the rest after it with its level, O included and
    /// the amplitude modulation not, below the end level of `eg.end_db`. A
    /// voice that does not sound
    /// has ended.
    #[must_use]
    pub fn ended(&self, at: Instant, context: &Context<'_>) -> bool {
        let state = &self.state;
        if !state.sounds(context) {
            return true;
        }
        if state.held {
            return false;
        }
        let end = end_level(context.configuration.end_db);
        let glide = glide(context);
        self.graph().carriers().iter().all(|&carrier| {
            let Some(operator) = state.operators.get(carrier) else {
                return true;
            };
            let off = operator.switch.factor(at, glide) <= 0.0;
            let released = matches!(operator.envelope.stage(), Stage::Segment(3) | Stage::Resting);
            let below = state
                .level(carrier, operator, at, state.motion, context)
                .is_none_or(|level| level < end);
            off || (released && below)
        })
    }

    /// Sets its feedback's states below a threshold in magnitude to 0, as MATH
    /// §13.4 does at every engine sample below `engine.flush_below`.
    pub fn flush(&mut self, below: f64) {
        self.memory.flush(below);
    }

    /// What its feedback keeps from one sample to the next (MATH §9.6, §9.7),
    /// as MATH §16's suites read it.
    #[must_use]
    pub const fn memory(&self) -> &Memory {
        &self.memory
    }
}

#[cfg(test)]
mod tests {
    use super::{Corner, Instant, Ramp, sort_found};
    use crate::jet::Jet;

    /// A switch's factor moves up to its ramp's end and holds from there on, also where it
    /// rounds to 1 or 0 a step of binary64 before that instant, at which another operator may
    /// fall silent as its own ramp takes it to the end level.
    #[test]
    fn a_switch_s_factor_moves_up_to_its_ramp_s_end() {
        let mut rounded = 0;
        for k in 1..=1000_u16 {
            let glide = 9.0 + f64::from(k) / 1009.0;
            for on in [true, false] {
                let ramp = Ramp {
                    from: if on { 0.0 } else { 1.0 },
                    on,
                    start: Instant::at(71),
                };
                let end = ramp.end(glide).expect("an end");
                let before = Instant::new(end.sample(), end.fraction().next_down()).expect("a fraction");
                let slope = if on { 1.0 / glide } else { -1.0 / glide };
                let settled = if on { 1.0 } else { 0.0 };
                let there = ramp.jet(before, glide, None);
                assert_eq!(there, Jet::line(there.value, slope), "{on} over {glide}");
                assert_eq!(ramp.jet(end, glide, None), Jet::constant(settled), "{on} over {glide}");
                assert_eq!(ramp.jet(end, glide, Some(true)), Jet::line(settled, slope));
                rounded += u32::from(there.value.to_bits() == f64::to_bits(settled));
            }
        }
        assert!(rounded > 500, "{rounded}");
    }

    /// Corners are taken by their instants and then by their operators, an
    /// operator's at one instant in the order in which they were found, however
    /// many a sample holds.
    #[test]
    fn corners_at_one_instant_keep_their_order() {
        let corner = |fraction: f64, order: f64| Corner {
            at: Instant::new(7, fraction).expect("a fraction"),
            before: Some(Jet::constant(order)),
            after: None,
            sounds: None,
        };
        // Six operators of nine corners each, in the order of their instants,
        // three at each of three.
        let mut corners = Vec::new();
        for k in 0..6 {
            for (index, order) in (0_u8..9).enumerate() {
                corners.push((k, corner([0.25, 0.5, 0.75][index / 3], f64::from(order))));
            }
        }
        sort_found(&mut corners, |corner| corner.at);
        let got: Vec<_> = corners
            .iter()
            .map(|(k, corner)| (corner.at.fraction(), *k, corner.before.expect("a jet").value))
            .collect();
        let expected: Vec<_> = [(0.25, 0.0), (0.5, 3.0), (0.75, 6.0)]
            .into_iter()
            .flat_map(|(fraction, first)| {
                (0..6).flat_map(move |k| [0.0, 1.0, 2.0].map(move |order| (fraction, k, first + order)))
            })
            .collect();
        assert_eq!(got, expected);
    }
}

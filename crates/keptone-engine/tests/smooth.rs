// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A voice's output between the discontinuities that it finds inside its
//! samples (docs/MATH.md §10.10): with voices drawn so that every law moves
//! their pitch and their gains, their envelopes, their pitch envelope, glides
//! and glissandos, the LFO's waves and its fade in the pitch and in the
//! amplitude, controllers, bends, per-note pitches and volumes on their way, their
//! switches' ramps, the ramps of their offsets that changes
//! make and an end level that they cross, the output between two neighbouring
//! discontinuities is a smooth function of time, whose Chebyshev coefficients
//! fall to its roundings, as they would not were one missed, whichever of its
//! value, its slope and its curvature jumped there; and the jumps found at
//! each are those of the polynomials through it on either side.

mod common;

use core::f64::consts::TAU;
use std::sync::OnceLock;

use common::Random;
use common::hand::Hand;
use common::tunings::uneven_steps;
use keptone_engine::compile::{CompiledPatch, FeedbackEdge};
use keptone_engine::configuration::{Configuration, Feedback, FeedbackModel, Modulation};
use keptone_engine::graph::evaluation::{Kapteyn, Plan, Returned, Room};
use keptone_engine::jet::Jet;
use keptone_engine::lfo::Lfo;
use keptone_engine::pieces::Portamento;
use keptone_engine::portamento::{self, Glide, Glissando, Unit};
use keptone_engine::positions::{Side, Way};
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::tuning::Tuning;
use keptone_engine::voice::{Context, Note, Voice};
use keptone_math::kapteyn::Table;
use keptone_math::{MinMax, cos2pi, exp2};
use keptone_model::function::Function;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Curve, Value as Parameter, Wave};

/// The engine's sample rate.
const RATE: f64 = 48_000.0;

/// u = 2⁻⁵³, binary64's unit roundoff.
const U: f64 = f64::EPSILON / 2.0;

/// The points at which the output is taken between two discontinuities.
const POINTS: usize = 32;

/// The LFO's waves.
const WAVES: [Wave; 6] = [
    Wave::Triangle,
    Wave::SawDown,
    Wave::SawUp,
    Wave::Square,
    Wave::Sine,
    Wave::SampleAndHold,
];

/// A small count as a binary64.
fn count(value: usize) -> f64 {
    f64::from(u32::try_from(value).expect("a small count"))
}

/// A parameter of a scale, or beyond it.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A number drawn between two.
fn between(random: &mut Random, low: f64, high: f64) -> f64 {
    low + (high - low) * random.unit()
}

/// A patch drawn so that everything within its voices moves: an algorithm, no
/// feedback, its operators' envelopes fast and scaled with the key, its pitch
/// envelope on its scale or up to a hundred times faster, and an LFO of any
/// wave up to a third of a turn a sample in the pitch and the amplitude.
fn drawn_patch(random: &mut Random, algorithm: u8, wave: Wave, speed: f64) -> Patch {
    let mut patch = Patch::init();
    let voice = &mut patch.voice;
    voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
    voice.feedback = value(0.0);
    for operator in &mut voice.operators {
        let silent = random.one_in(6);
        operator.output_level = value(if silent { 0.0 } else { between(random, 55.0, 88.0) });
        operator.coarse = value(between(random, 0.5, 4.0).floor());
        operator.fine = value(between(random, 0.0, 60.0));
        operator.rate_scaling = value(between(random, 0.0, 16.0));
        operator.amplitude_sensitivity = value(between(random, 0.0, 3.0).floor());
        operator.envelope.rates = core::array::from_fn(|_| value(between(random, 60.0, 112.0)));
        operator.envelope.levels = core::array::from_fn(|_| value(between(random, 30.0, 99.0)));
    }
    let envelope = &mut voice.pitch_envelope;
    envelope.rates = core::array::from_fn(|_| {
        value(if random.one_in(3) {
            between(random, 80.0, 99.0)
        } else {
            exp2(between(random, 7.0, 13.0))
        })
    });
    envelope.levels = core::array::from_fn(|_| {
        value(if random.one_in(2) {
            50.0
        } else {
            between(random, 25.0, 75.0)
        })
    });
    voice.lfo.wave = wave;
    voice.lfo.speed = value(speed);
    voice.lfo.delay = value(if random.one_in(2) {
        0.0
    } else {
        between(random, 0.0, 12.0)
    });
    voice.lfo.pitch_depth = value(between(random, 0.0, 60.0));
    // Below the depth at which the lowering ΔT = S·log₂(1/r) has its
    // singularity, r = 0, near the wave's trough (MATH §7.2), where no
    // polynomial of 31 degrees comes near its roundings.
    voice.lfo.amplitude_depth = value(between(random, 0.0, 60.0));
    voice.pitch_sensitivity = value(between(random, 0.0, 7.0).floor());
    patch
}

/// Gives a patch's operators keyboard level scalings drawn on their scales and
/// beyond them, at output levels at which they take λ of MATH §3.2 through its
/// limits, and velocity sensitivities that take their offsets to theirs, their
/// envelopes lowered so that no gain is far above 1/2.
fn scale(random: &mut Random, patch: &mut Patch) {
    let curves = [
        Curve::NegativeLinear,
        Curve::NegativeExponential,
        Curve::PositiveExponential,
        Curve::PositiveLinear,
    ];
    for operator in &mut patch.voice.operators {
        operator.envelope.levels = core::array::from_fn(|_| value(between(random, 25.0, 70.0)));
        if random.one_in(6) {
            continue;
        }
        operator.left_curve = curves[random.index(4)];
        operator.right_curve = curves[random.index(4)];
        // Beyond its scale a side that raises the level raises it without bound.
        let depth = |random: &mut Random, curve: Curve| match (random.index(4), curve) {
            (0, _) => 0.0,
            (1, Curve::NegativeLinear | Curve::NegativeExponential) => between(random, 90.0, 300.0),
            (1, _) => between(random, 96.0, 103.0),
            _ => between(random, 0.0, 99.0),
        };
        operator.output_level = value(match random.index(4) {
            0 => between(random, 0.0, 12.0),
            1 => between(random, 95.0, 125.0),
            _ => between(random, 30.0, 99.0),
        });
        let place = between(random, 15.0, 70.0);
        operator.break_point = value(if random.one_in(2) { place.floor() } else { place });
        operator.left_depth = value(depth(random, operator.left_curve));
        operator.right_depth = value(depth(random, operator.right_curve));
        operator.velocity_sensitivity = value(between(random, 0.0, 8.0).floor());
    }
}

/// What moves in the voices of a run beside what always does.
#[derive(Clone, Copy)]
struct Moves {
    /// Whether their levels' scaling key moves with their pitch (MATH §2.6).
    scaled: bool,
    /// The model of their feedback, which their patches then have, none without any
    /// (MATH §9.6).
    feedback: Option<FeedbackModel>,
    /// Whether a self-loop takes its band-limited form (§9.5), their pitches then
    /// holding still, so that no harmonic comes to its taper's ends.
    banded: bool,
    /// Whether events move their controllers, their bend and their per-note pitch (§7.1).
    touched: bool,
    /// The tuning in which they play.
    plays: Plays,
}

/// The tuning in which a run's voices play (MATH §2.1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plays {
    /// 12-TET.
    Equal,
    /// A drawn scale, in most of them through its keys.
    Uneven,
}

/// The table of the Kapteyn coefficients at the settings' defaults (MATH §9.5).
fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::new(0.8, f64::EPSILON / 2.0).expect("a table"))
}

/// The clamp of the loop gain (MATH §9.6), far enough from 1 that a loop's
/// solution is a polynomial of 31 degrees over a sample, to its roundings.
const CLAMP: f64 = 0.5;

/// A voice's part: its settings and patches, which differ in their operators'
/// levels, envelopes and pitch envelopes, its LFO the same in each.
struct Rig {
    configuration: Configuration,
    tuning: Tuning,
    lfo: Lfo,
    patches: Vec<CompiledPatch>,
    streams: Streams,
    hand: Hand,
    banded: bool,
}

impl Rig {
    /// A part drawn from a source.
    fn drawn(random: &mut Random, moves: Moves) -> Self {
        let Moves {
            scaled,
            feedback,
            banded,
            touched,
            plays,
        } = moves;
        let mut settings = Settings::new();
        let choice = |random: &mut Random, one_in: u64| Value::Choice(u8::from(random.one_in(one_in)));
        for (name, value) in [
            ("engine.oversampling", Value::Integer(1)),
            ("adaa.order", Value::Choice(0)),
            ("output.discontinuity_reach", Value::Integer(0)),
            (
                "feedback.series_beta_max",
                Value::Number(if banded { 0.8 } else { 0.0 }),
            ),
            // Half the form's loop gains in its blend, and the series wherever it
            // applies, whatever its tail.
            ("feedback.series_blend", Value::Number(0.4)),
            ("alias.epsilon", Value::Number(-600.0)),
            // Each side of a discontinuity as it moves, whatever its band.
            ("output.discontinuity_band", Value::Number(1e300)),
            ("eg.rate_law", choice(random, 3)),
            ("scaling.rate_key", choice(random, 4)),
            ("tuning.modulation", choice(random, 3)),
            ("lfo.scope", Value::Choice(1)),
            ("eg.end_db", Value::Number(between(random, -110.0, -30.0))),
            ("param.level_glide_s", Value::Number(between(random, 2.0, 40.0) / RATE)),
            ("scaling.key", Value::Choice(if scaled { 2 } else { 0 })),
            ("feedback.beta_clamp", Value::Number(CLAMP)),
            (
                "feedback.model",
                Value::Choice(match feedback {
                    None | Some(FeedbackModel::Relaxation) => 0,
                    Some(FeedbackModel::Dx7Discrete) => 1,
                    Some(FeedbackModel::Clamp) => 2,
                }),
            ),
        ] {
            assert!(
                settings.set(settings::number_of(name).expect("a setting"), value),
                "{name}"
            );
        }
        if plays == Plays::Uneven {
            let modulation = settings::number_of("tuning.modulation").expect("a setting");
            assert!(settings.set(modulation, Value::Choice(u8::from(!random.one_in(6)))));
        }
        let mut configuration = Configuration::new(&settings, RATE).expect("a configuration");
        assert!(feedback.is_none_or(|model| configuration.feedback.model == model));
        configuration.reach = 16;
        let streams = Streams::of(configuration.lfo_seed, 0);
        let algorithm = 1 + u8::try_from(random.index(32)).expect("an algorithm");
        let wave = WAVES[random.index(WAVES.len())];
        // About 0.27 turns a sample at the fastest.
        let speed = exp2(between(random, 4.0, 10.2));
        // The controllers' depths beside the LFO's stay as far from where the lowering has
        // its singularity as the LFO's alone do.
        let hand = if touched {
            configuration.control_glide_s = between(random, 1.3, 30.0) / RATE;
            let length = configuration.control_glide_s * RATE;
            Hand::drawn(random, [50.0, 15.0, 10.0, 12.0], length)
        } else {
            configuration.control_glide_s = 0.0;
            let part = CompiledPatch::new(&Patch::init(), &Function::initial(), &configuration);
            Hand::still(part.function)
        };
        let patches: Vec<CompiledPatch> = (0..3)
            .map(|_| {
                let mut patch = drawn_patch(random, algorithm, wave, speed);
                if touched {
                    patch.voice.lfo.amplitude_depth = value(between(random, 0.0, 35.0));
                }
                if scaled {
                    scale(random, &mut patch);
                }
                if feedback.is_some() {
                    patch.voice.feedback = value(between(random, 0.5, 7.5));
                }
                if banded {
                    patch.voice.feedback = value(between(random, 4.0, 7.0));
                    for operator in &mut patch.voice.operators {
                        operator.output_level = value(between(random, 80.0, 94.0));
                    }
                    patch.voice.pitch_envelope.levels = [value(50.0); 4];
                    patch.voice.lfo.pitch_depth = value(0.0);
                }
                let mut compiled = CompiledPatch::new(&patch, &Function::initial(), &configuration);
                compiled.function.clone_from(&hand.function);
                compiled
            })
            .collect();
        Self {
            tuning: if plays == Plays::Uneven {
                uneven_steps(random)
            } else {
                Tuning::equal(configuration.a4_hz)
            },
            lfo: Lfo::new(Instant::at(0), speed, RATE, streams.part, 0),
            configuration,
            patches,
            streams,
            hand,
            banded,
        }
    }

    /// What a voice takes from it in a configuration while one of its patches
    /// plays.
    fn context<'r>(&'r self, configuration: &'r Configuration, index: usize) -> Context<'r> {
        Context {
            changes: common::changes(),
            patch: &self.patches[index],
            configuration,
            tuning: &self.tuning,
            series: self.banded.then(table),
            lfo: &self.lfo,
            note_shift: 0.0,
            depths: self.hand.depths(),
            ways: self.hand.ways(),
            bend: self.hand.bend_keys(),
            master_tune: 0.0,
            streams: self.streams,
        }
    }
}

/// What acts on a voice at a sample's instant.
enum Act {
    /// A key-on, with none, a glide or a glissando to its key.
    On(Note, Portamento),
    /// A key-off.
    Off,
    /// An operator switched on or off.
    Switch(usize, bool),
    /// Its part's patch changed for another.
    Change(usize),
}

impl Act {
    /// One drawn at an instant.
    fn drawn(random: &mut Random, at: Instant) -> Self {
        match random.index(5) {
            0 => Self::note(random, at),
            1 => Self::Off,
            2 => Self::Switch(random.index(6), random.one_in(2)),
            _ => Self::Change(random.index(3)),
        }
    }

    /// Acts on a voice at an instant after its first note, the n-th sample's, in a
    /// configuration, while one of its part's patches plays.
    fn on(&self, voice: &mut Voice, (at, n): (Instant, u64), rig: &Rig, configuration: &Configuration, current: usize) {
        let context = rig.context(configuration, current);
        match *self {
            Self::On(note, portamento) => {
                let note = Note {
                    per_note: rig.hand.per_note.target(),
                    ..note
                };
                voice.key_on(at, note, portamento, n, &context);
            }
            Self::Off => voice.key_off(at, &context),
            Self::Switch(operator, on) => voice.switch(at, operator, on, &context),
            Self::Change(next) => voice.change(at, &context, &rig.context(configuration, next)),
        }
    }

    /// It, its glide in keys where its part's voices go through those of a scale.
    fn along(self, rig: &Rig, at: Instant) -> Self {
        let keys = rig.configuration.modulation == Modulation::Keys && rig.tuning != Tuning::equal(440.0);
        match self {
            Self::On(note, Portamento::Glide(glide)) if keys => {
                let (offset, speed) = (12.0 * glide.offset(at), glide.rate() * RATE / 4.0);
                Self::On(note, Portamento::Glide(Glide::new(at, offset, speed, Unit::Keys, RATE)))
            }
            other => other,
        }
    }

    /// It, a key-on without a glide where the pitch is to hold still.
    fn held(self, still: bool) -> Self {
        match self {
            Self::On(note, _) if still => Self::On(note, Portamento::Still),
            other => other,
        }
    }

    /// A key-on drawn at an instant.
    fn note(random: &mut Random, at: Instant) -> Self {
        let note = Note {
            key: between(random, 36.0, 84.0).floor(),
            velocity: 120.0,
            // The hand's, once it acts.
            per_note: 0.0,
        };
        let speed = portamento::speed(between(random, 0.02, 3.0)).expect("a glide");
        let offset = between(random, -1.5, 1.5);
        let portamento = match random.index(3) {
            0 => Portamento::Still,
            1 => Portamento::Glide(Glide::new(at, offset, speed, Unit::Octaves, RATE)),
            _ => Portamento::Glissando(Glissando::new(at, 12.0 * offset, speed, RATE)),
        };
        Self::On(note, portamento)
    }
}

/// A voice's output at so many samples into the last sample that it ran, its
/// operators' θ and g there ([`Voice::within`]) through its patch's graph, its
/// loop taking its delay-free solution, or its band-limited form at the frequency
/// that its phase moves at over the sample, or a mean, held over it; times its note's volume
/// there.
fn output_within(voice: &mut Voice, samples: f64, held: &Held<'_>, context: &Context<'_>) -> f64 {
    let mut values = [(0.0, 0.0); 6];
    voice.within(samples, &mut values, context);
    let mut jets = [Jet::ZERO; 6];
    // A phase's motion over the sample, below a turn, where the form asks for it.
    let mut ends = [[(0.0, 0.0); 6]; 2];
    if context.series.is_some() {
        voice.within(0.0, &mut ends[0], context);
        voice.within(1.0, &mut ends[1], context);
    }
    let still = |k: usize| {
        let motion = (ends[1][k].0 - ends[0][k].0).rem_euclid(1.0);
        Some((Jet::line(values[k].0, motion), Jet::constant(values[k].1)))
    };
    let mut terms = vec![0.0; context.series.map_or(0, Table::len)];
    let series = context.series.map(|table| Kapteyn {
        table,
        room: &mut terms,
    });
    let mut room = Room::new(6).expect("memory");
    let feedback = (&context.configuration.feedback, RATE, f64::MAX);
    let returned = |_| {
        Some(Returned {
            value: held.mean,
            lagging: Some(false),
        })
    };
    let at = held.from.after(samples).expect("an instant");
    let sum = voice.graph().jets(
        ((at, Side::After), still),
        returned,
        feedback,
        series,
        &mut room,
        &mut jets,
    );
    sum.expect("a graph's output").value * held.volume.at(at, held.length)
}

/// What a voice's output takes over a sample beside its operators and its context.
struct Held<'a> {
    /// What its loop feeds back, where its model holds it.
    mean: f64,
    /// The sample's start.
    from: Instant,
    /// Its note's volume, and the length of its way.
    volume: &'a Way,
    length: f64,
}

/// The most that a note's volume is ([`Hand`]).
const LOUDEST: f64 = 1.3;

/// cos(πk(2j + 1)/(2N)), Tₖ at the j-th of the [`POINTS`] Chebyshev points of
/// [−1, 1], which for k = 1 is the point.
fn cosine(k: usize, j: usize) -> f64 {
    cos2pi(count(k * (2 * j + 1) % (4 * POINTS)) / count(4 * POINTS))
}

/// The Chebyshev coefficients of a function on an interval from its values at
/// its [`POINTS`] Chebyshev points: cₖ = (2 − δₖ₀)/N·Σⱼ f(xⱼ)·Tₖ(xⱼ).
fn coefficients(function: impl FnMut(f64) -> f64) -> [f64; POINTS] {
    let points: [usize; POINTS] = core::array::from_fn(|j| j);
    let values = points.map(|j| cosine(1, j)).map(function);
    core::array::from_fn(|k| {
        let sum: f64 = points.iter().map(|&j| values[j] * cosine(k, j)).sum();
        sum * if k == 0 { 1.0 } else { 2.0 } / count(POINTS)
    })
}

/// The Chebyshev coefficients of the integral from −1 of the function whose own
/// are given: Cₖ = (cₖ₋₁ − cₖ₊₁)/(2k), c₀ taken twice, and C₀ for a 0 at −1.
fn integral(series: &[f64; POINTS]) -> [f64; POINTS] {
    let of = |k: usize| series.get(k).copied().unwrap_or(0.0) * if k == 0 { 2.0 } else { 1.0 };
    let mut sums: [f64; POINTS] = core::array::from_fn(|k| {
        if k == 0 {
            0.0
        } else {
            (of(k - 1) - of(k + 1)) / (2.0 * count(k))
        }
    });
    let odd = |k: usize| if k % 2 == 1 { 1.0 } else { -1.0 };
    sums[0] = (1..POINTS).map(|k| odd(k) * sums[k]).sum();
    sums
}

/// The value, the slope and the curvature of a Chebyshev series over an interval
/// of a length at its end, or at its start: Tₖ(±1) = (±1)ᵏ, Tₖ′(±1) =
/// (±1)ᵏ⁺¹k² and Tₖ″(±1) = (±1)ᵏk²(k² − 1)/3, by 2/L and its square.
fn edge(coefficients: &[f64; POINTS], length: f64, end: bool) -> [f64; 3] {
    let mut sums = [0.0; 3];
    for (k, coefficient) in coefficients.iter().enumerate() {
        let (square, odd) = (count(k * k), k % 2 == 1 && !end);
        let sign = if odd { -1.0 } else { 1.0 };
        let turn = if end { 1.0 } else { -1.0 };
        sums[0] += sign * coefficient;
        sums[1] += sign * turn * coefficient * square;
        sums[2] += sign * coefficient * square * (square - 1.0) / 3.0;
    }
    let scale = 2.0 / length;
    [sums[0], sums[1] * scale, sums[2] * scale * scale]
}

/// The largest of the last coefficients of a series.
fn tail(series: &[f64; POINTS]) -> f64 {
    series[POINTS - 6..].iter().map(|c| c.abs()).fold(0.0, f64::at_least)
}

/// How far a voice's output may lie from its value for its operators' gains and
/// phases rounding, in units of the roundings of a gain relatively and of a phase
/// in radians, from its operators' θ and g: each operator's output within its g
/// times 1 and its modulators' outputs' own times 2π, the carriers' summed, and
/// four times that where a loop feeds back, whose solution takes its equation's
/// error over 1 − [`CLAMP`]. An algorithm's modulators have the higher indices.
fn magnified(values: &[(f64, f64); 6], context: &Context<'_>) -> f64 {
    let plan = &context.patch.plan;
    let mut errors = [0.0; 6];
    for k in (0..6).rev() {
        let error: f64 = plan.modulators(k).map(|from| errors[from]).sum();
        errors[k] = values[k].1 * (1.0 + TAU * error);
    }
    let size: f64 = plan.carriers().iter().map(|&carrier| errors[carrier]).sum();
    if plan.feedback_edges(Instant::at(0)).any(|edge| edge.kappa != 0.0) {
        4.0 * size
    } else {
        size
    }
}

/// The feedback edge of a compiled patch's algorithm.
fn feedback(patch: &CompiledPatch) -> FeedbackEdge {
    patch
        .plan
        .feedback_edges(Instant::at(0))
        .next()
        .expect("a feedback edge")
}

/// Which law the loop gain of a voice's feedback gives it so many samples into the
/// last sample that it ran, by how many of the loop gains at which one gives way to
/// another it passes: [`CLAMP`] in the clamp's model, the relaxation's onset, and the
/// blend's two ends where a band-limited form is given (MATH §9.5, §9.6).
fn law(voice: &mut Voice, (from, samples): (Instant, f64), context: &Context<'_>) -> usize {
    let feedback = &context.configuration.feedback;
    let limits = match feedback.model {
        FeedbackModel::Clamp => [CLAMP, f64::MAX, f64::MAX],
        FeedbackModel::Relaxation => [
            feedback.relaxation_onset,
            feedback.band.beta_max - feedback.band.blend,
            feedback.band.beta_max,
        ],
        FeedbackModel::Dx7Discrete => return 0,
    };
    let mut values = [(0.0, 0.0); 6];
    voice.within(samples, &mut values, context);
    let (plan, at) = (voice.graph(), from.after(samples).expect("an instant"));
    let gains = plan.feedback_edges(at).map(|edge| {
        // From the operator that the edge enters to the one that it leaves.
        let (mut k, mut gain) = (edge.to, TAU * edge.kappa * values[edge.to].1);
        while k != edge.from {
            let next = (0..6).find(|&next| plan.modulators(next).any(|from| from == k));
            k = next.expect("the loop goes on");
            gain *= TAU * values[k].1;
        }
        gain.abs()
    });
    gains
        .map(|gain| limits.iter().filter(|&&limit| gain > limit).count())
        .sum()
}

/// The Chebyshev coefficients of a voice's output between two instants of the last
/// sample that it ran, where the last of them lie within a bound that the output's
/// size midway gives; and where they do not, those of its halves, the worst that
/// remains after three halvings, by which a smooth function's last coefficients
/// fall by 2⁻³¹ each and those of one that bends or jumps somewhere within do not:
/// the first piece's and the last's, each with its length, and the worst of all
/// over its bound, to which `instants` adds what the roundings of the two instants move
/// the output by beside the jumps there.
fn resolved(
    voice: &mut Voice,
    (a, b): (f64, f64),
    (held, context): (&Held<'_>, &Context<'_>),
    (within, instants): (f64, f64),
    halvings: u32,
) -> Resolved {
    let (middle, length) = (f64::midpoint(a, b), b - a);
    let series = coefficients(|x| output_within(voice, middle + 0.5 * length * x, held, context));
    // The last coefficients of a smooth stretch are its values' roundings
    // averaged.
    let mut values = [(0.0, 0.0); 6];
    voice.within(middle, &mut values, context);
    let size = LOUDEST * magnified(&values, context);
    let worst = tail(&series) / (within * U).mul_add(size.at_least(1e-6), instants);
    if worst <= 1.0 || halvings == 0 {
        return Resolved {
            first: edge(&series, length, false),
            last: edge(&series, length, true),
            length,
            size,
            worst,
            place: (a, b),
        };
    }
    let bounds = (within, instants);
    let one = resolved(voice, (a, middle), (held, context), bounds, halvings - 1);
    let other = resolved(voice, (middle, b), (held, context), bounds, halvings - 1);
    Resolved {
        first: one.first,
        last: other.last,
        length: one.length.at_most(other.length),
        size: one.size.at_least(other.size),
        worst: one.worst.at_least(other.worst),
        place: if one.worst > other.worst {
            one.place
        } else {
            other.place
        },
    }
}

/// A voice's output between two instants, as [`resolved`] has it.
struct Resolved {
    /// Its value, its slope and its curvature at the earlier.
    first: [f64; 3],
    /// Those at the later.
    last: [f64; 3],
    /// The length of the shortest piece that gives them.
    length: f64,
    /// The largest size of its pieces ([`magnified`]).
    size: f64,
    /// The worst last coefficients over their bound.
    worst: f64,
    /// The piece whose they are.
    place: (f64, f64),
}

/// What the test counts: the stretches between discontinuities, those too
/// short to look at, those in which one law of the feedback gives way to
/// another and those in the blend of the band-limited form with the point form, the samples
/// over which κ moves, the
/// times
/// that several discontinuities within a thousandth
/// of a sample are looked at together, the jets compared at samples' instants, the
/// discontinuities compared, and the worst
/// last coefficients and differences of jumps over their bounds.
#[derive(Default)]
struct Tally {
    stretches: usize,
    short: usize,
    edges: usize,
    bent: usize,
    blended: usize,
    turning: usize,
    clusters: usize,
    jumps: [usize; 3],
    worst: f64,
    apart: [f64; 3],
}

impl Tally {
    /// Prints it.
    fn tell(&self) {
        println!(
            "{} stretches between discontinuities, {} jets at samples' instants, {} too short to look at, {} in which one \
             law of the feedback gives way to another, \
             {} times several within a thousandth of a \
             sample, the worst last coefficients {:.3} of their bound; {} jumps of the output, {} of its slope and {} of its \
             curvature above their bounds, the worst apart {:.3}, {:.3} and {:.3} of them",
            self.stretches,
            self.edges,
            self.short,
            self.bent,
            self.clusters,
            self.worst,
            self.jumps[0],
            self.jumps[1],
            self.jumps[2],
            self.apart[0],
            self.apart[1],
            self.apart[2]
        );
    }
}

/// Checks the output of a voice over the last sample that it ran between the
/// discontinuities that it found there and its ends, and at each of them, its
/// operators' gains and phases within so many u of themselves, its loop feeding
/// back a mean, held over the sample, where its model does; and the jets that it
/// gave at the sample's start after its events, `ends`' first, and at its end before
/// those there, its second, against the output beside them (MATH §10.10).
fn checked(
    voice: &mut Voice,
    ends: [Option<Jet>; 2],
    (held, context): (&Held<'_>, &Context<'_>),
    within: f64,
    tally: &mut Tally,
    what: &str,
) {
    let from = held.from;
    let found = voice.found().to_vec();
    // The larger loop gain of a sample's two ends says whether the relaxation lags over all
    // of it (MATH §9.6), whose output is not looked at here.
    let lagged = (0..6).any(|k| voice.memory().lagging(k));
    // The jets at the sample's end are those of the side after what lies there.
    let ends = [
        ends[0],
        ends[1].filter(|_| found.iter().all(|(at, _)| at.samples_since(from) < 1.0)),
    ];
    let mut edges = vec![(0.0, None)];
    for &(at, jump) in &found {
        edges.push((at.samples_since(from), Some(jump)));
    }
    edges.push((1.0, None));
    let mut before: Option<Resolved> = None;
    // The jumps since the last stretch looked at, and the output's jet there taken
    // through them, where they lie close to one another.
    let mut across: Option<([f64; 3], f64, f64)> = None;
    let elapsed = f64::from(u32::try_from(from.sample() + 2).expect("a short run"));
    for pair in edges.windows(2) {
        let [(a, jump), (b, next)] = pair else {
            unreachable!("two")
        };
        if let (Some(jump), Some((jet, last, _))) = (jump, &mut across) {
            let passed = a - *last;
            jet[0] += passed * (jet[1] + 0.5 * passed * jet[2]) + jump.value;
            jet[1] += passed * jet[2] + jump.slope;
            jet[2] += jump.curvature;
            *last = *a;
        }
        // Where the loop gain gives one law of the feedback way to another its output
        // bends, which a voice does not find (MATH §10.10).
        let laws = [a + 1e-9, b - 1e-9].map(|at| law(voice, (from, at), context));
        let bends = laws[0] != laws[1] || lagged;
        tally.blended += usize::from(context.series.is_some() && laws == [1, 1]);
        if b - a < 1e-2 || bends {
            tally.short += usize::from(b > a && !bends);
            tally.bent += usize::from(bends);
            (before, across) = (None, if bends { None } else { across });
            continue;
        }
        // An instant counts its samples from its law's anchor within u of themselves, and the
        // output's slope jumps as far to one side of it as it rounds.
        let slope = [jump, next].map(|jump| jump.map_or(0.0, |jump| jump.slope.abs()));
        let instants = 8.0 * U * elapsed * slope[0].at_least(slope[1]);
        let now = resolved(voice, (*a, *b), (held, context), (within, instants), 3);
        assert!(
            now.worst <= 1.0,
            "{what} from {a} to {b}: last coefficients {} times their bound of {:e}, a discontinuity in {:?} that is not \
             found, {found:?}",
            now.worst,
            now.size,
            now.place
        );
        tally.worst = tally.worst.at_least(now.worst);
        tally.stretches += 1;
        // Across several jumps less than a thousandth of a sample apart in all, the
        // output's value moves by their sum and what its slope and curvature give,
        // but for its third derivative there.
        if before.is_none()
            && let Some((jet, _, first)) = across.filter(|(_, _, first)| a - first < 1e-3)
        {
            let passed = a - first;
            let error = (now.first[0] - jet[0]).abs();
            let bound = 8.0 * within * U * now.size.at_least(1e-3) + 1e3 * passed * passed * passed;
            assert!(
                error <= bound,
                "{what} across {first} to {a}: a value of {:e} against {:e}: {error:e} > {bound:e}, {found:?}",
                now.first[0],
                jet[0]
            );
            tally.clusters += 1;
        }
        across = Some((now.last, *b, *b));
        // A polynomial's edge magnifies its values' errors by N², N⁴ and 4/L² at its
        // derivatives.
        let mut compared = |expected: [f64; 3], got: Jet, (shortest, size): (f64, f64), place: &str| {
            let points = count(POINTS) * count(POINTS);
            let scales = [4.0, 2.0 * points / shortest, points * points / (shortest * shortest)];
            for (part, got) in [got.value, got.slope, got.curvature].into_iter().enumerate() {
                let (error, bound) = (
                    (expected[part] - got).abs(),
                    2.0 * within * U * size.at_least(1e-3) * scales[part],
                );
                assert!(
                    error <= bound,
                    "{what} {place}, part {part}: {got:e} against {:e}: {error:e} > {bound:e}",
                    expected[part]
                );
                tally.apart[part] = tally.apart[part].at_least(error / bound);
                tally.jumps[part] += usize::from(got.abs() > bound);
            }
        };
        if let (Some(jump), Some(before)) = (jump, before) {
            let sizes = (now.length.at_most(before.length), now.size.at_least(before.size));
            let expected = core::array::from_fn(|part| now.first[part] - before.last[part]);
            compared(expected, *jump, sizes, &format!("at {a}, a jump"));
        }
        let mut edges = 0;
        for (jet, edge, there, place) in [
            (ends[0], now.first, *a <= 0.0, "at its start, its jets"),
            (ends[1], now.last, *b >= 1.0, "at its end, its jets"),
        ] {
            if let Some(jet) = jet.filter(|_| there) {
                compared(edge, jet, (now.length, now.size), place);
                edges += 1;
            }
        }
        tally.edges += edges;
        before = Some(now);
    }
}

/// Runs voices drawn from a source, their levels' scaling keys moving with their
/// pitches where `scaled` is set, over 90 samples each with key events, switches
/// and changes among them, and checks each sample ([`checked`]).
fn run(seed: u64, moves: Moves, voices: usize, within: f64) -> Tally {
    let mut random = Random(seed);
    let mut tally = Tally::default();
    for case in 0..voices {
        let mut rig = Rig::drawn(&mut random, moves);
        let voice = Voice::new(
            6,
            rig.configuration.max_pieces,
            if moves.banded { table().len() } else { 0 },
            rig.configuration.feedback.steps(),
            1,
            Instant::at(0),
        )
        .expect("memory");
        // Beside it one that looks for no discontinuity, whose signal is the same: over
        // 90 samples the roundings of the two, some 10⁻¹⁵, would have to be taken up a
        // millionfold to lie as far apart as what is asked for below.
        let reached = rig.configuration;
        let mut unreached = reached;
        unreached.reach = 0;
        let configurations = [&reached, &unreached];
        let mut pair = [voice.clone(), voice];
        let mut current = 0;
        let first = Act::note(&mut random, Instant::at(0))
            .held(moves.banded)
            .along(&rig, Instant::at(0));
        let volume = rig.hand.volume;
        for (voice, configuration) in pair.iter_mut().zip(configurations) {
            first.on(voice, (Instant::at(0), 0), &rig, configuration, current);
            voice.set_volume(volume.at(Instant::at(0), rig.hand.length));
            voice.move_volume(Instant::at(0), volume.target(), rig.hand.length);
            voice.output(Instant::at(0), &rig.context(configuration, current));
        }
        // The output of the operator that the feedback leaves, at the last two
        // samples.
        let edge = feedback(&rig.patches[0]).from;
        let leaving = |voice: &Voice| voice.outputs()[edge];
        let mut last = [leaving(&pair[0]), 0.0];
        // Its jets at the sample's start after its events, before its evaluation.
        let mut ahead = None;
        for n in 1..=90_u64 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            for (voice, configuration) in pair.iter_mut().zip(configurations) {
                voice.advance(from, &rig.context(configuration, current));
            }
            let what = format!("voice {case} at {n}");
            let context = rig.context(&reached, current);
            // The recurrence's mean over the sample, of its loop's two outputs before.
            let mean = f64::midpoint(last[0], last[1]);
            let behind = pair[0].jets(at, &context);
            assert!(behind.is_some(), "{what}: no jets");
            // What lies a rounding after the instant, as the end of a ramp of a whole
            // number of samples may, the jets there may take already.
            let mut next = pair[0].clone();
            next.output(at, &context);
            next.advance(at, &context);
            let close = next
                .found()
                .first()
                .is_some_and(|(there, _)| there.samples_since(at) < 1e-9);
            // A loop that lagged over the sample gives its output at the instant from its
            // lagged value, which the stretches beside it, of its solution, do not.
            let lagged = (0..6).any(|k| pair[0].memory().lagging(k));
            let ends = [ahead, behind.filter(|_| !close && !lagged)];
            let held = Held {
                mean,
                from,
                volume: &rig.hand.volume,
                length: rig.hand.length,
            };
            tally.turning += usize::from(pair[0].graph().next_end(from).is_some());
            checked(&mut pair[0], ends, (&held, &context), within, &mut tally, &what);
            let act = random
                .one_in(25)
                .then(|| Act::drawn(&mut random, at).held(moves.banded).along(&rig, at));
            for (voice, configuration) in pair.iter_mut().zip(configurations) {
                if let Some(act) = &act {
                    act.on(voice, (at, n), &rig, configuration, current);
                }
            }
            if moves.touched && random.one_in(8) {
                rig.hand.touch(&mut random, at);
                for (voice, configuration) in pair.iter_mut().zip(configurations) {
                    voice.set_per_note(rig.hand.per_note.target(), &rig.context(configuration, current));
                    voice.move_volume(at, rig.hand.volume.target(), rig.hand.length);
                }
            }
            if let Some(Act::Change(next)) = act {
                current = next;
            }
            // The recurrence's mean moves at every sample's instant, and holds over the
            // sample from there.
            let holds = moves.feedback != Some(FeedbackModel::Dx7Discrete) && !lagged;
            let context = rig.context(&reached, current);
            ahead = pair[0].jets(at, &context).filter(|_| holds);
            let sums = [0, 1].map(|index| pair[index].output(at, &rig.context(configurations[index], current)));
            let [own, other] = pair.each_ref().map(Voice::outputs);
            let each = own.iter().zip(other).chain([(&sums[0], &sums[1])]);
            let apart = each.map(|(a, b)| (a - b).abs()).fold(0.0, f64::at_least);
            assert!(apart <= 1e-9, "{what}: {apart:e}");
            last = [leaving(&pair[0]), last[0]];
        }
    }
    tally.tell();
    assert!(
        tally.stretches > 80 * voices && tally.jumps.iter().all(|&jumps| jumps > 3 * voices),
        "{} stretches of {voices} voices, jumps {:?}",
        tally.stretches,
        tally.jumps
    );
    tally
}

/// The carriers' sum of a voice's graph at an instant at its operators' θ and g, and the
/// output of the operator that its feedback leaves, a value fed back held.
fn through((graph, at): (&Plan, Instant), values: &[(f64, f64); 6], fed: f64, context: &Context<'_>) -> (f64, f64) {
    let still = |k: usize| Some((Jet::constant(values[k].0), Jet::constant(values[k].1)));
    let held = Feedback {
        model: FeedbackModel::Dx7Discrete,
        ..context.configuration.feedback
    };
    let returned = |_| {
        Some(Returned {
            value: fed,
            lagging: Some(false),
        })
    };
    let (mut room, mut jets) = (Room::new(6).expect("memory"), [Jet::ZERO; 6]);
    let sum = graph.jets(
        ((at, Side::After), still),
        returned,
        (&held, RATE, f64::MAX),
        None,
        &mut room,
        &mut jets,
    );
    let leaving = feedback(context.patch).from;
    (sum.expect("a graph's output").value, jets[leaving].value)
}

/// A voice's output over a stretch of the last sample that it ran, from an instant, while
/// its loop lags (MATH §9.6), τY′ = y − Y, τ so many samples, from Y at the stretch's start:
/// its Chebyshev coefficients, by Picard's iteration on the values at the points,
/// each step the integral of the one before, which converges as the stretch over the
/// lag taken to the steps' count over its factorial; and Y at its end, none where
/// what moves Y does not come to its roundings by its last coefficients, a
/// discontinuity of its operators among them that the carriers do not show.
fn lagged(
    voice: &mut Voice,
    (from, a, b): (Instant, f64, f64),
    (start, lag): (f64, f64),
    context: &Context<'_>,
) -> ([f64; POINTS], Option<f64>) {
    let (middle, half) = (f64::midpoint(a, b), 0.5 * (b - a));
    let instants: [Instant; POINTS] =
        core::array::from_fn(|j| from.after(half.mul_add(cosine(1, j), middle)).expect("an instant"));
    let values: [[(f64, f64); 6]; POINTS] = core::array::from_fn(|j| {
        let mut values = [(0.0, 0.0); 6];
        voice.within(half.mul_add(cosine(1, j), middle), &mut values, context);
        values
    });
    let graph = voice.graph();
    // The points' values by their indices, as `coefficients` calls for them.
    let series_of = |at: &dyn Fn(usize) -> f64| {
        let mut j = 0;
        coefficients(|_| {
            j += 1;
            at(j - 1)
        })
    };
    let mut fed = [start; POINTS];
    for _ in 0..80 {
        let flow = |j: usize| (through((graph, instants[j]), &values[j], fed[j], context).1 - fed[j]) / lag;
        let sums = integral(&series_of(&flow));
        let next: [f64; POINTS] = core::array::from_fn(|j| {
            let sum: f64 = (0..POINTS).map(|k| sums[k] * cosine(k, j)).sum();
            half.mul_add(sum, start)
        });
        let moved = (0..POINTS).map(|j| (next[j] - fed[j]).abs()).fold(0.0, f64::at_least);
        fed = next;
        if moved < 1e-13 {
            let flow = |j: usize| (through((graph, instants[j]), &values[j], fed[j], context).1 - fed[j]) / lag;
            let flows = series_of(&flow);
            let end = half.mul_add(integral(&flows).iter().sum(), start);
            let smooth = tail(&flows) <= 1e-10 * flows[0].abs().at_least(1e-3);
            return (
                series_of(&|j| through((graph, instants[j]), &values[j], fed[j], context).0),
                smooth.then_some(end),
            );
        }
    }
    panic!("Picard's iteration does not converge over {a} to {b}")
}

/// What the test of the lagging loops counts: the jumps and the jets compared, by
/// their part of the output's jet, the worst differences over their bounds, the jets at
/// samples' instants among them, the stretches looked at, the samples left where one was
/// not smooth, those over which κ moves, and the worst difference of Y over its loop's
/// reach.
#[derive(Debug, Default)]
struct Lags {
    jumps: [usize; 3],
    apart: [f64; 3],
    edges: usize,
    stretches: usize,
    rough: usize,
    turning: usize,
    worst: f64,
}

/// Checks the jumps that a voice whose loop lags found inside the last sample that
/// it ran against its output on either side of each, from its Y at the sample's start,
/// the jets that it gave at the sample's two ends against the output beside them, and
/// its Y at the end against its own after the sample: within `within` times the
/// output's size, which its substeps' error takes its Y.
fn checked_lags(
    voice: &mut Voice,
    (from, ends): (Instant, [Option<Jet>; 2]),
    (start, lag): (f64, f64),
    context: &Context<'_>,
    within: f64,
    tally: &mut Lags,
    what: &str,
) {
    let found = voice.found().to_vec();
    let mut edges = vec![(0.0, None)];
    edges.extend(found.iter().map(|&(at, jump)| (at.samples_since(from), Some(jump))));
    edges.push((1.0, None));
    let (mut fed, mut before): (f64, Option<([f64; 3], f64, f64)>) = (start, None);
    // The largest gain of the operator that the feedback leaves, which may sound inside the
    // sample alone.
    let mut reach = 0.0;
    for pair in edges.windows(2) {
        let [(a, jump), (b, _)] = pair else { unreachable!("two") };
        if b <= a {
            before = None;
            continue;
        }
        let (series, end) = lagged(voice, (from, *a, *b), (fed, lag), context);
        let Some(end) = end else {
            tally.rough += 1;
            return;
        };
        fed = end;
        let length = b - a;
        let mut values = [(0.0, 0.0); 6];
        voice.within(f64::midpoint(*a, *b), &mut values, context);
        let size = magnified(&values, context).at_least(1e-3);
        reach = values[feedback(context.patch).from].1.at_least(reach);
        // A stretch over which the series does not come to its roundings is taken
        // no further.
        let smooth = tail(&series) <= 1e-9 * size && length > 0.02;
        let [first, last] = [false, true].map(|end| edge(&series, length, end));
        let mut compared = |expected: [f64; 3], got: Jet, size: f64, place: &str| {
            for (part, got) in [got.value, got.slope, got.curvature].into_iter().enumerate() {
                let bound = within * size * [1.0, 10.0, 100.0][part];
                let error = (expected[part] - got).abs();
                assert!(
                    error <= bound,
                    "{what} {place}, part {part}: {got:e} against {:e}: {error:e} > {bound:e}",
                    expected[part]
                );
                tally.apart[part] = tally.apart[part].at_least(error / bound);
                tally.jumps[part] += usize::from(got.abs() > bound);
            }
        };
        if let (Some(jump), Some((last, other, _)), true) = (jump, before, smooth) {
            let expected = core::array::from_fn(|part| first[part] - last[part]);
            compared(expected, *jump, size.at_least(other), &format!("at {a}, a jump"));
        }
        for (jet, edge, there, place) in [
            (ends[0], first, *a <= 0.0, "at its start, its jets"),
            (ends[1], last, *b >= 1.0, "at its end, its jets"),
        ] {
            if let Some(jet) = jet.filter(|_| there && smooth) {
                compared(edge, jet, size, place);
                tally.edges += 1;
            }
        }
        tally.stretches += usize::from(smooth);
        before = smooth.then_some((last, size, length));
    }
    let entered = feedback(context.patch).to;
    let own = voice.memory().states().nth(entered).expect("Y");
    // A substep across a jump of the loop's output takes it as a line.
    for at in [0.0, 1.0] {
        let mut values = [(0.0, 0.0); 6];
        voice.within(at, &mut values, context);
        reach = values[feedback(context.patch).from].1.at_least(reach);
    }
    let error = (own - fed).abs() / reach.at_least(start.abs()).at_least(1e-3);
    assert!(error <= within, "{what}: Y {own} against {fed}, {found:?}");
    tally.worst = tally.worst.at_least(error);
}

/// So many voices in a release build, whose voices are some twenty times faster
/// than a debug build's, which takes a tenth.
fn voices(count: usize) -> usize {
    if cfg!(debug_assertions) { count / 10 } else { count }
}

#[test]
fn between_its_discontinuities_a_voice_s_output_is_smooth() {
    let moves = Moves {
        scaled: false,
        feedback: None,
        banded: false,
        touched: false,
        plays: Plays::Equal,
    };
    run(0x736d_6f6f_7468, moves, voices(240), 32.0);
}

#[test]
fn between_its_discontinuities_a_voice_whose_controllers_move_is_smooth() {
    // Events that move its controllers' positions, its note's own, its bend, through its
    // steps in half of the voices, and its per-note pitch, each on its way for some samples
    // (MATH §7.1), its scaling key among what moves with the pitch in the second run.
    for (scaled, within) in [(false, 64.0), (true, 512.0)] {
        let moves = Moves {
            scaled,
            feedback: None,
            banded: false,
            touched: true,
            plays: Plays::Equal,
        };
        run(0x0074_6f75_6368, moves, voices(240), within);
    }
}

#[test]
fn between_its_discontinuities_a_voice_that_goes_through_a_scale_s_keys_is_smooth() {
    // Its pitch bends at each key that the bend, the per-note pitch and a glide pass (MATH
    // §2.1), for the fixed operators at those that the first two do, and with it the rates'
    // key, whose curves the envelopes take, and in the second run the scaling key.
    for (scaled, within) in [(false, 64.0), (true, 512.0)] {
        let moves = Moves {
            scaled,
            feedback: None,
            banded: false,
            touched: true,
            plays: Plays::Uneven,
        };
        run(0x006B_6579_6564, moves, voices(240), within);
    }
}

#[test]
fn between_its_discontinuities_a_voice_whose_loop_feeds_back_is_smooth() {
    // Every algorithm's loop at its delay-free solution, κ as it is or scaled to a
    // clamp of the loop gain, and with the recurrence's mean, which holds over each
    // sample (MATH §9.6, §9.7, §10.10); and again with κ on its way from one patch's to the
    // next's, beside the controllers' on theirs (§7.1, §9.1).
    for (model, touched) in [
        (FeedbackModel::Clamp, false),
        (FeedbackModel::Dx7Discrete, false),
        (FeedbackModel::Clamp, true),
        (FeedbackModel::Dx7Discrete, true),
    ] {
        let moves = Moves {
            scaled: false,
            feedback: Some(model),
            banded: false,
            touched,
            plays: Plays::Equal,
        };
        let tally = run(0x6c6f_6f70_6564, moves, voices(240), 256.0);
        println!("κ moves in {} samples", tally.turning);
        assert_eq!(tally.turning > 5 * voices(240), touched, "{}", tally.turning);
        assert!(
            tally.bent < tally.stretches / 20,
            "{} of {} pass the clamp",
            tally.bent,
            tally.stretches
        );
    }
}

#[test]
fn between_its_discontinuities_a_voice_whose_loop_is_band_limited_is_smooth() {
    // Self-loops at loop gains up to and past the band-limited form's largest, whose
    // harmonics' amplitudes move with the gain, some of them in the taper, and which
    // blends into the point form (MATH §9.5, §10.10).
    let moves = Moves {
        scaled: false,
        feedback: Some(FeedbackModel::Relaxation),
        banded: true,
        touched: false,
        plays: Plays::Equal,
    };
    let tally = run(0x6261_6e64_6564, moves, voices(60), 1024.0);
    println!("{} of them in the blend", tally.blended);
    assert!(
        tally.blended > 2 * voices(60),
        "{} of {} in the blend",
        tally.blended,
        tally.stretches
    );
}

#[test]
fn a_voice_whose_loop_lags_jumps_as_its_output_does() {
    // Every algorithm's loop lagging by two samples at any loop gain, its substeps
    // so short that Y's integral lies within some 10⁻⁵ of its own (MATH §9.6,
    // §10.10): the jumps that it finds inside its samples against its output on
    // either side of each, Y taken over the stretches between them.
    const LAG: f64 = 2.0;
    let mut random = Random(0x6c61_6773);
    let mut tally = Lags::default();
    // In the second half κ goes from one patch's to the next's in a line (§9.1).
    let count = 2 * voices(40);
    for case in 0..count {
        let moves = Moves {
            scaled: false,
            feedback: Some(FeedbackModel::Relaxation),
            banded: false,
            touched: 2 * case >= count,
            plays: Plays::Equal,
        };
        let mut rig = Rig::drawn(&mut random, moves);
        rig.configuration.feedback = Feedback {
            tau_s: LAG / RATE,
            relaxation_onset: -1e15,
            substep_factor: 512,
            ..rig.configuration.feedback
        };
        let mut voice = Voice::new(6, 256, 0, rig.configuration.feedback.steps(), 1, Instant::at(0)).expect("memory");
        let mut current = 0;
        let first = Act::note(&mut random, Instant::at(0));
        first.on(&mut voice, (Instant::at(0), 0), &rig, &rig.configuration, current);
        voice.output(Instant::at(0), &rig.context(&rig.configuration, current));
        let mut ahead = None;
        for n in 1..=60_u64 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            let entered = feedback(&rig.patches[current]).to;
            let start = voice.memory().states().nth(entered).expect("Y");
            let context = rig.context(&rig.configuration, current);
            tally.turning += usize::from(voice.graph().next_end(from).is_some());
            voice.advance(from, &context);
            let what = format!("voice {case} at {n}");
            // What lies a rounding after the instant the jets there may take already.
            let behind = voice.jets(at, &context);
            let mut next = voice.clone();
            next.output(at, &context);
            next.advance(at, &context);
            let close = |found: &[(Instant, Jet)], at: Instant| {
                found.first().is_some_and(|(there, _)| there.samples_since(at) < 1e-9)
            };
            let last = voice.found().iter().any(|(there, _)| there.samples_since(from) >= 1.0);
            let ends = [ahead, behind.filter(|_| !last && !close(next.found(), at))];
            checked_lags(
                &mut voice,
                (from, ends),
                (start, LAG),
                &context,
                1e-3,
                &mut tally,
                &what,
            );
            if random.one_in(25) {
                let act = Act::drawn(&mut random, at);
                act.on(&mut voice, (at, n), &rig, &rig.configuration, current);
                if let Act::Change(next) = act {
                    current = next;
                }
            }
            let context = rig.context(&rig.configuration, current);
            ahead = voice.jets(at, &context);
            voice.output(at, &context);
        }
    }
    println!("{tally:?}");
    assert!(
        tally.jumps[0] > 50 * count
            && tally.jumps[1] > 25 * count
            && tally.jumps[2] > 0
            && tally.stretches > 50 * count
            && tally.turning > count,
        "{tally:?}"
    );
}

#[test]
fn between_its_discontinuities_a_voice_whose_scaling_key_moves_is_smooth() {
    // Under `scaling.key = pitch` (MATH §2.6) every operator's offset moves with
    // the pitch through the corners of its keyboard level scaling, its limits and
    // the logarithm to silence below λ = 1 (§3.2), jumping where the pitch does.
    let moves = Moves {
        scaled: true,
        feedback: None,
        banded: false,
        touched: false,
        plays: Plays::Equal,
    };
    let tally = run(0x7363_616c_6564, moves, voices(240), 512.0);
    assert!(
        tally.clusters >= voices(240) / 48,
        "{} times several discontinuities close by",
        tally.clusters
    );
}

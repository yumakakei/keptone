// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The jets of a voice's output and the residuals of its discontinuities
//! (docs/MATH.md §10.10): a graph's jets against `tests/data/jets.txt`, which
//! `scripts/jet_references.py` computes at 60 digits for every algorithm
//! with the bounds of the engine's errors, a feedback edge at κ = 0 changing
//! nothing, and no jets for a loop or for what is missing; a voice's jets,
//! whose value is its output, and whose slope and curvature follow
//! the laws that it composes, its envelope's attack and fall, its frequency and
//! its gain, its pitch moved by its envelope, an LFO or a glide; none where its
//! scaling key moves; its jumps at its envelopes' corners inside samples, which
//! follow the laws that it composes on either side of each, for one carrier,
//! two carriers, and a modulator and its carrier; its jumps where its rates'
//! key moves with its pitch envelope, a glide or a glissando, at its envelopes'
//! corners there and at its pitch's, likewise; its jumps while changes ramp
//! its operators' offsets, at its envelopes' corners, at the crossings of the
//! end level and at the ramps' ends, likewise, and those at the operators that
//! one change silences or brings back, which add up to its output's move; its
//! jumps at the discontinuities of its pitch inside samples, the corners and
//! the edges of its LFO's waves and fade, of its pitch envelope, of glides and
//! of glissandos, which follow the laws that it composes from its pitch on
//! either side, and which it takes where the walk of a sample's pitch takes
//! the sample's pieces one by one; and an engine whose reach R is above 0,
//! under no kernel, whose output is the output at R = 0 with the residuals of
//! its discontinuities added, R samples late, the jumps those of every voice's
//! jets on either side of each event, key events and those that move the
//! pitch of every voice or of one, and those that its voices find inside its
//! samples, at its envelopes' corners and its pitch's.

mod common;

use core::f64::consts::{LN_2, TAU};

use common::{Offset, Random, jets_near, near, pitch_rate};
use keptone_engine::compile::{CompiledOperator, CompiledPart, CompiledPatch, FeedbackEdge};
use keptone_engine::configuration::{Configuration, Normalization, RateKey, ScalingKey};
use keptone_engine::control::{Limited, Source, bias, controllers, lowering_jet};
use keptone_engine::eg::envelope::{self, Corner, Cut, Envelope, Stage};
use keptone_engine::eg::{KNEE, attack_slopes, end_level, rate, speed};
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, To};
use keptone_engine::feedback::{beta, kappa, lag, substeps};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Plan, Room};
use keptone_engine::jet::Jet;
use keptone_engine::level::{OffsetLaw, envelope as envelope_level, gain, total};
use keptone_engine::lfo::Lfo;
use keptone_engine::peg::{self, PitchEnvelope};
use keptone_engine::pieces::{self, Discontinuity, Keys, Moving, Parts, Portamento, Signals, discontinuities, sample};
use keptone_engine::pitch::{TwelveTet, detune, frequency, transposed_key};
use keptone_engine::portamento::{self, Glide, Glissando, Unit};
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::tuning::{Place, Tuning};
use keptone_engine::voice::{Context, Note, Voice};
use keptone_math::bandlimited::corrections;
use keptone_math::{MinMax, cos2pi, sin2pi};
use keptone_model::function::Function;
use keptone_model::graph::{Graph, Kind as EdgeKind};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Curve, Value as Parameter, Wave};

/// A count of the carriers as a binary64, exact below 2⁵³.
fn count(carriers: usize) -> f64 {
    f64::from(u32::try_from(carriers).expect("a few carriers"))
}

/// How far the value of a voice's jets may lie from the output that it gives at the
/// same instant, from the same phases and gains: the roundings of two evaluations of
/// one graph, some u each, taken up by a chain of six operators at gains of up to 2 by
/// at most (4π)⁵, some 3·10⁵ times, and by a loop at `feedback.beta_clamp` by 10³.
const VALUE: f64 = 1e-9;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The engine's rate of these tests.
const RATE: f64 = 48_000.0;

/// The bounds of the references are first order in u; their terms of the order
/// of u² are far below this share of them.
const SECOND_ORDER: f64 = 1.0 + 1e-6;

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

/// A plan of a graph, its feedback edges at a κ.
fn plan_of(graph: &Graph, kappa: f64) -> Plan {
    let feedback: Vec<FeedbackEdge> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Feedback)
        .map(|edge| FeedbackEdge {
            from: edge.from,
            to: edge.to,
            kappa,
        })
        .collect();
    Plan::new(graph, &components(graph), &feedback)
}

/// A graph's jets in a band where none of its loops feeds anything back that it is
/// told of ([`Plan::jets`]).
fn jets_of(plan: &Plan, at: impl Fn(usize) -> Option<(Jet, Jet)>, band: f64, outputs: &mut [Jet]) -> Option<Jet> {
    let feedback = Configuration::new(&settings(&[]), RATE)
        .expect("a configuration")
        .feedback;
    let mut room = Room::new(6).expect("memory");
    plan.jets(at, |_| None, (&feedback, RATE, band), None, &mut room, outputs)
}

/// A jet of the references: each part as its high and low parts and its bound.
type Expected = [(f64, f64, f64); 3];

/// A reference: the algorithm, each operator's θ and g as jets, then each
/// operator's output jet and the sum's.
type Reference = (u8, [(Jet, Jet); 6], [Expected; 7]);

/// The references.
fn references() -> Vec<Reference> {
    include_str!("data/jets.txt")
        .lines()
        .filter(|line| line.starts_with("jets "))
        .map(|line| {
            let words: Vec<&str> = line.split(' ').collect();
            let algorithm: u8 = words[1].parse().expect("an algorithm");
            let x: Vec<f64> = words[2..].iter().map(|word| bits(word)).collect();
            let jet = |at: usize| Jet {
                value: x[at],
                slope: x[at + 1],
                curvature: x[at + 2],
            };
            let inputs = core::array::from_fn(|k| (jet(6 * k), jet(6 * k + 3)));
            let expected = core::array::from_fn(|k| {
                let at = 36 + 9 * k;
                core::array::from_fn(|part| (x[at + 3 * part], x[at + 3 * part + 1], x[at + 3 * part + 2]))
            });
            (algorithm, inputs, expected)
        })
        .collect()
}

/// The parts of a jet.
const fn parts(jet: Jet) -> [f64; 3] {
    [jet.value, jet.slope, jet.curvature]
}

#[test]
fn a_graph_s_jets_lie_within_their_bounds() {
    let (mut cases, mut held, mut worst) = (0, 0, 0.0_f64);
    for (algorithm, inputs, expected) in references() {
        let algorithm = Algorithm::new(algorithm).expect("1 to 32");
        let mut given = Vec::new();
        for feedback in [false, true] {
            let plan = plan_of(&Graph::of_algorithm(algorithm, feedback), 0.0);
            let mut outputs = [Jet::ZERO; 6];
            let sum = jets_of(&plan, |k| Some(inputs[k]), 0.5, &mut outputs).expect("jets at κ = 0");
            for (k, got) in outputs.iter().chain([&sum]).enumerate() {
                for (part, (value, (high, low, bound))) in parts(*got).into_iter().zip(expected[k]).enumerate() {
                    let error = ((value - high) - low).abs();
                    let limit = bound * SECOND_ORDER;
                    assert!(
                        error <= limit,
                        "algorithm {algorithm:?}, output {k}, part {part}: {value:e}, exactly {high:e}: \
                         {error:e} > {limit:e}"
                    );
                    if limit > 0.0 {
                        worst = worst.at_least(error / limit);
                    }
                }
            }
            given.push((outputs, sum));
            // In a band past every phase the sum is that of the outputs themselves.
            let whole = jets_of(&plan, |k| Some(inputs[k]), f64::MAX, &mut outputs).expect("jets");
            let same = |a: Jet, b: Jet| parts(a).into_iter().zip(parts(b)).all(|(a, b)| near(a, b, 256.0));
            assert!(outputs.iter().zip(&given[given.len() - 1].0).all(|(&a, &b)| same(a, b)));
            let carriers = plan.carriers().iter().fold(Jet::ZERO, |sum, &k| sum + outputs[k]);
            assert!(same(whole, carriers), "{whole:?} against {carriers:?}");
            held += usize::from(whole != sum);
        }
        let [(outputs, sum), (others, other)] = [&given[0], &given[1]];
        let same = |a: Jet, b: Jet| parts(a).into_iter().zip(parts(b)).all(|(a, b)| near(a, b, 256.0));
        let alike = outputs.iter().zip(others).all(|(&a, &b)| same(a, b)) && same(*sum, *other);
        assert!(alike, "the feedback edge at κ = 0 changes nothing");
        cases += 1;
    }
    assert!(cases >= 256 && held > 100, "{cases} cases, {held} held");
    println!("{cases} cases, their carriers held in {held}, the worst error {worst:.3} of its bound");
}

#[test]
fn a_loop_that_feeds_nothing_back_and_what_is_missing_give_no_jets() {
    let still = (Jet::constant(0.25), Jet::constant(1.0));
    let graph = Graph::of_algorithm(Algorithm::new(1).expect("1"), true);
    let mut outputs = [Jet::ZERO; 6];
    assert!(jets_of(&plan_of(&graph, 0.25), |_| Some(still), 0.5, &mut outputs).is_none());
    let plan = plan_of(&graph, 0.0);
    assert!(jets_of(&plan, |k| (k != 3).then_some(still), 0.5, &mut outputs).is_none());
    assert!(jets_of(&plan, |_| Some(still), 0.5, &mut [Jet::ZERO; 5]).is_none());
    assert!(jets_of(&plan, |_| Some(still), 0.5, &mut outputs).is_some());
}

/// Settings at their defaults but for point samples at the host's rate, with neither
/// the band-limited form's series nor a reach, a discontinuity's sides moving as they
/// do, in a band past every one of theirs, and for some changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    let plain = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
        ("output.discontinuity_band", Value::Number(1e300)),
    ];
    for &(name, value) in plain.iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// No controller.
const NONE: Limited = Limited {
    value: 0.0,
    on_scale: 0.0,
};

/// What a voice's part gives it.
struct Rig {
    configuration: Configuration,
    tuning: Tuning,
    lfo: Lfo,
    patch: CompiledPatch,
    streams: Streams,
    /// The depth of the controllers assigned to the amplitude.
    amplitude: Limited,
    /// The EG bias.
    bias: Limited,
    /// The bend in keys.
    bend: f64,
}

impl Rig {
    /// A part of a patch in settings changed so.
    fn new(changes: &[(&str, Value)], patch: &Patch) -> Self {
        let configuration = Configuration::new(&settings(changes), RATE).expect("a configuration");
        let streams = Streams::of(configuration.lfo_seed, 0);
        let patch = CompiledPatch::new(patch, &Function::initial(), &configuration);
        let lfo = Lfo::new(Instant::at(0), patch.lfo.speed, RATE, streams.part, 0);
        Self {
            tuning: Tuning::equal(configuration.a4_hz),
            configuration,
            lfo,
            patch,
            streams,
            amplitude: NONE,
            bias: NONE,
            bend: 0.0,
        }
    }

    /// What a voice takes from it.
    fn context(&self) -> Context<'_> {
        Context {
            changes: common::changes(),
            patch: &self.patch,
            configuration: &self.configuration,
            tuning: &self.tuning,
            series: None,
            lfo: &self.lfo,
            note_shift: 0.0,
            pitch_controllers: NONE,
            amplitude_controllers: self.amplitude,
            bias: self.bias,
            bend: self.bend,
            master_tune: 0.0,
            streams: self.streams,
        }
    }

    /// The algorithm of the tests' graphs: 32, six carriers, or 1.
    fn algorithm(&self) -> u8 {
        if self.patch.plan.carriers().len() == 6 { 32 } else { 1 }
    }

    /// A voice of six operators from sample 0 on.
    fn voice(&self) -> Voice {
        Voice::new(
            6,
            self.configuration.max_pieces,
            0,
            self.configuration.feedback.steps(),
            1,
            Instant::at(0),
        )
        .expect("memory")
    }
}

/// VOICE INIT with an algorithm, its operators' ratios, output levels and
/// envelopes changed, its pitch envelope still and its feedback 0.
fn patch(algorithm: u8, levels: [f64; 6], sync: bool) -> Patch {
    let mut patch = Patch::init();
    let voice = &mut patch.voice;
    voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
    voice.feedback = value(0.0);
    voice.oscillator_sync = sync;
    for ((operator, level), k) in voice.operators.iter_mut().zip(levels).zip(0_u8..) {
        let k = f64::from(k);
        operator.output_level = value(level);
        operator.coarse = value(1.0 + k);
        operator.fine = value(7.0 * k);
        operator.envelope.rates = [value(60.0 + 3.0 * k), value(40.0 + k), value(30.0), value(50.0)];
        operator.envelope.levels = [value(99.0), value(80.0 - 4.0 * k), value(70.0), value(0.0)];
    }
    patch
}

/// What acts on a voice at a sample.
#[derive(Debug, Clone, Copy)]
enum Act {
    /// A key-on of a key.
    On(f64),
    /// A key-off.
    Off,
    /// An operator's switch.
    Switch(usize, bool),
    /// A key-on of a key that glides to it from an offset in octaves.
    Glide(f64, f64),
    /// A key-on of a key that a glissando reaches from an offset in keys.
    Glissando(f64, f64),
    /// A key-on of a key that a glissando reaches from an offset in keys at a
    /// speed of its own (MATH §7.3).
    Stepping(f64, f64, f64),
}

/// A voice's scenario: its patch, its settings' changes and what acts on it.
struct Scenario {
    name: &'static str,
    patch: Patch,
    changes: Vec<(&'static str, Value)>,
    acts: Vec<(u64, Act)>,
}

/// Key-ons, key-offs and switches over 4000 samples.
fn acts() -> Vec<(u64, Act)> {
    vec![
        (10, Act::On(60.0)),
        (900, Act::Switch(0, false)),
        (1100, Act::Switch(0, true)),
        (1500, Act::Off),
        (2500, Act::On(60.0)),
        (3500, Act::Off),
    ]
}

/// A patch whose OP1's level its key scales, from the break point 39, raised to
/// its right and lowered to its left, and its rates (MATH §3.2, §4.1).
fn scaled_by_key(patch: &Patch) -> Patch {
    let mut patch = patch.clone();
    let operator = &mut patch.voice.operators[0];
    operator.output_level = value(80.0);
    operator.break_point = value(39.0);
    operator.left_depth = value(70.0);
    operator.left_curve = Curve::NegativeExponential;
    operator.right_depth = value(45.0);
    operator.right_curve = Curve::PositiveLinear;
    operator.rate_scaling = value(7.0);
    patch
}

/// The scenarios of the voice tests: algorithms with modulators and without,
/// with OSC KEY SYNC and without, a negative ratio, a pitch envelope that
/// moves under `scaling.rate_key = level`, a triangle LFO in the pitch with a
/// delay and a sine one, glides under `scaling.rate_key = level`, the scaling
/// key moved by each of them under `scaling.key = pitch`, which moves the
/// operators' offsets, the carriers' normalisations, and an end level that
/// operators fall below while they sound.
fn scenarios() -> Vec<Scenario> {
    let one = patch(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], true);
    let mut negative = one.clone();
    negative.voice.operators[0].fine = value(-150.0);
    let mut moving = one.clone();
    moving.voice.pitch_envelope.rates = [value(45.0), value(30.0), value(60.0), value(50.0)];
    moving.voice.pitch_envelope.levels = [value(70.0), value(35.0), value(55.0), value(50.0)];
    let level = ("scaling.rate_key", Value::Choice(1));
    // The rates' key moves with the pitch envelope under `frequency`, over
    // dozens of keys, and OP1's rate scaling makes its envelope's speed follow
    // it.
    let mut scaled = moving.clone();
    scaled.voice.pitch_envelope.rates = [value(99.0), value(99.0), value(99.0), value(99.0)];
    scaled.voice.pitch_envelope.levels = [value(99.0), value(0.0), value(70.0), value(50.0)];
    scaled.voice.operators[0].rate_scaling = value(7.0);
    // The same under `level`, its key 62, where the rate scaling's q has a
    // slope: the rates' key holds still there.
    let mut raised = scaled.clone();
    raised.voice.transpose = value(26.0);
    let scenario = |name, patch: &Patch, changes: Vec<(&'static str, Value)>| Scenario {
        name,
        patch: patch.clone(),
        changes,
        acts: acts(),
    };
    let lfo = |wave: Wave, speed: f64, depth: f64, sensitivity: f64, delay: f64| {
        let mut lfo = one.clone();
        let voice = &mut lfo.voice;
        voice.lfo.wave = wave;
        voice.lfo.speed = value(speed);
        voice.lfo.pitch_depth = value(depth);
        voice.lfo.delay = value(delay);
        voice.pitch_sensitivity = value(sensitivity);
        lfo
    };
    let triangle = lfo(Wave::Triangle, 70.0, 80.0, 7.0, 25.0);
    let sine = lfo(Wave::Sine, 85.0, 99.0, 6.0, 0.0);
    let six = patch(32, [99.0, 90.0, 80.0, 70.0, 60.0, 50.0], true);
    let stack = patch(1, [99.0, 80.0, 99.0, 75.0, 70.0, 65.0], true);
    let free = patch(5, [99.0, 70.0, 90.0, 72.0, 85.0, 60.0], false);
    let gliding = |name, patch: &Patch, changes| Scenario {
        acts: vec![
            (10, Act::Glide(60.0, -1.5)),
            (1500, Act::Off),
            (2500, Act::Glide(60.0, 0.75)),
            (3500, Act::Off),
        ],
        ..scenario(name, patch, changes)
    };
    let pitch = ("scaling.key", Value::Choice(2));
    let mut faint = scaled_by_key(&sine);
    // λ from 0 up to 3 along the vibrato, silent on part of it.
    faint.voice.operators[0].output_level = value(0.3);
    faint.voice.operators[0].left_depth = value(33.0);
    faint.voice.operators[0].left_curve = Curve::PositiveLinear;
    faint.voice.operators[0].right_curve = Curve::NegativeLinear;
    vec![
        scenario(
            "a moving pitch envelope that scales",
            &scaled_by_key(&scaled),
            vec![pitch],
        ),
        scenario(
            "a moving pitch envelope that scales and rates",
            &scaled_by_key(&scaled),
            vec![pitch, level],
        ),
        scenario("a triangle LFO that scales", &scaled_by_key(&triangle), vec![pitch]),
        scenario(
            "a sine LFO that scales and rates",
            &scaled_by_key(&sine),
            vec![pitch, level],
        ),
        scenario("a sine LFO about silence", &faint, vec![pitch]),
        gliding("a glide that scales", &scaled_by_key(&one), vec![pitch]),
        scenario("one carrier", &one, vec![]),
        scenario("a negative ratio", &negative, vec![]),
        scenario("a moving pitch envelope", &moving, vec![level]),
        scenario("a moving pitch envelope under frequency", &scaled, vec![]),
        scenario("a moving pitch envelope under level at key 62", &raised, vec![level]),
        scenario("a triangle LFO in the pitch", &triangle, vec![]),
        scenario("a sine LFO in the pitch", &sine, vec![]),
        gliding("a glide", &one, vec![level]),
        scenario("six carriers", &six, vec![]),
        scenario(
            "six carriers by their count",
            &six,
            vec![("output.carrier_normalization", Value::Choice(1))],
        ),
        scenario(
            "a stack by the count's root",
            &stack,
            vec![("output.carrier_normalization", Value::Choice(2))],
        ),
        scenario("free phases", &free, vec![]),
        scenario("a tremolo", &tremolo(Wave::Triangle, 70.0, 0.0, (99.0, 3.0)), vec![]),
        scenario(
            "a tremolo's fade",
            &tremolo(Wave::Square, 85.0, 5.0, (99.0, 3.0)),
            vec![("lfo.scope", Value::Choice(1))],
        ),
        scenario(
            "an end level at -30 dB",
            &free,
            vec![("eg.end_db", Value::Number(-30.0))],
        ),
    ]
}

/// A voice driven through a scenario, `visit` taking it at each sample after
/// the sample's acts, before its output there.
fn drive(scenario: &Scenario, mut visit: impl FnMut(&Rig, &mut Voice, u64)) {
    let rig = Rig::new(&scenario.changes, &scenario.patch);
    let context = rig.context();
    let mut voice = rig.voice();
    for n in 1..=4000_u64 {
        let at = Instant::at(n);
        voice.advance(Instant::at(n - 1), &context);
        for &(_, act) in scenario.acts.iter().filter(|(sample, _)| *sample == n) {
            act_on(&mut voice, act, at, n, &context);
        }
        visit(&rig, &mut voice, n);
        voice.output(at, &context);
    }
}

#[test]
fn a_voice_s_jets_take_its_output_s_value() {
    let mut checked = 0;
    for scenario in scenarios() {
        drive(&scenario, |rig, voice, n| {
            let context = rig.context();
            let at = Instant::at(n);
            let jet = voice.jets(at, &context).expect("jets of a graph without a loop");
            let output = voice.clone().output(at, &context);
            assert!((jet.value - output).abs() <= VALUE, "{} at {n}", scenario.name);
            checked += 1;
        });
    }
    println!("{checked} samples");
}

/// OP1's switch's factor at a sample under the scenario's switches, and its
/// slope on the side after it: from 1, each switch moving it from where it is
/// toward 1 or 0 over the glide's samples (MATH §8.5), as the voice does.
fn switched(acts: &[(u64, Act)], n: u64, glide: f64) -> (f64, f64) {
    let (mut from, mut on, mut start) = (1.0_f64, true, 0_u64);
    let factor = |from: f64, on: bool, start: u64, at: u64| {
        let moved = Instant::at(at).samples_since(Instant::at(start)) / glide;
        if on {
            (from + moved).at_most(1.0)
        } else {
            (from - moved).at_least(0.0)
        }
    };
    for &(sample, act) in acts.iter().filter(|(sample, _)| *sample <= n) {
        if let Act::Switch(0, switch) = act
            && switch != on
        {
            from = factor(from, on, start, sample);
            (on, start) = (switch, sample);
        }
    }
    let now = factor(from, on, start, n);
    let moving = if on { now < 1.0 } else { now > 0.0 };
    let slope = if !moving {
        0.0
    } else if on {
        1.0 / glide
    } else {
        -1.0 / glide
    };
    (now, slope)
}

/// Key 60 after transposition under a rig (MATH §2.1).
fn transposed_sixty(rig: &Rig) -> f64 {
    transposed_key(
        60.0,
        rig.patch.transpose,
        0.0,
        rig.configuration.transpose_octave,
        TwelveTet::PERIOD,
    )
}

/// OP1's offset O of a voice that plays key 60 at an instant as a jet on the side
/// after it (MATH §3.2, §10.10), none where it is silent: at its key, holding
/// still, or under `scaling.key = pitch` as its law in its key gives it, the
/// scaling key moving twelve keys an octave of λ.
fn scaled_offset(rig: &Rig, voice: &Voice, at: Instant) -> Option<Jet> {
    let law = offset_law(&rig.patch.operators[0], 100.0);
    let transposed = transposed_sixty(rig);
    if rig.configuration.scaling_key != ScalingKey::Pitch {
        return law.at(transposed).map(Jet::constant);
    }
    let moving = voice.moving(at, &rig.context())?;
    let key = Jet {
        value: 12.0_f64.mul_add(moving.pitch, transposed),
        slope: 12.0 * moving.slope,
        curvature: 12.0 * moving.curvature,
    };
    law.jet(key, false)
}

/// The jets of a voice whose only sounding operator, OP1, is a carrier that
/// nothing modulates (MATH §10.10): from the probe's θ, T and pitch, its
/// frequency f = r·2^p/fₑ with its sign, θ″ = f·ln 2·p′, p′ the slope of the
/// pitch's moving part as the voice's walk gives it (`Voice::moving`, which
/// tests/pieces.rs checks against the signals' laws); its envelope's step
/// ρ/fₑ at the rates' key, 60 or under `scaling.rate_key = frequency` 60 and
/// twelve keys an octave of the pitch envelope's level, and that step's slope
/// in time, ρ's slope in q, C·2^m/4 from 4m to 4m + 4 under the dx7 law, times
/// q's slope between whole keys, times the key's, toward which the key moves
/// (MATH §4.1, §4.7); and its law's slope and curvature in the progress; under
/// `scaling.key = pitch` its offset's slope and curvature beside them, by its
/// law in its key ([`OffsetLaw::jet`], which tests/level.rs checks) as the
/// scaling key moves, 60 and twelve keys an octave of λ, the rates' key then
/// that one under `level` (§2.6); g₀ = 2^(T/256 − 14), g₀′ = g₀·(ln 2/256)·T′ and
/// g₀″ = g₀·((ln 2/256·T′)² + ln 2/256·T″); its switch's factor a and slope a′,
/// g = g₀a, g′ = g₀′a + g₀a′ and g″ = g₀″a + 2g₀′a′; and y′ = g′s + 2πgfc and
/// y″ = g″s + 4πg′fc + 2πgθ″c − 4π²gf²s. Each side computes each term within
/// a few u of its exact value from the same binary64 inputs and its sums within
/// a few more: the two lie within 16u of the terms' magnitudes of each other. An
/// attack's law takes the level that it has at the offset of its start, `onset`,
/// T less the offset's move since, whose roundings, 4u of T and the two offsets
/// at most, move its slope by a 256th of them, and what comes of it beside.
fn expected(
    rig: &Rig,
    voice: &Voice,
    at: Instant,
    (acts, onset): (&[(u64, Act)], Option<f64>),
) -> Option<(Jet, [f64; 3])> {
    let context = rig.context();
    let probe = voice.probe(0, at, &context)?;
    let level = probe.level?;
    let compiled = &rig.patch.operators[0];
    let offset = scaled_offset(rig, voice, at)?;
    let (law, bend) = match probe.stage {
        Stage::Segment(0) => attack_slopes(level - (offset.value - onset?)),
        Stage::Segment(_) => (-1.0, 0.0),
        Stage::Held | Stage::Resting => (0.0, 0.0),
    };
    let index = match probe.stage {
        Stage::Segment(segment) => usize::from(segment),
        Stage::Held => 2,
        Stage::Resting => 3,
    };
    let envelope = &rig.configuration.envelope;
    let moving = voice.moving(at, &context)?;
    let transposed = transposed_sixty(rig);
    let (key, key_slope) = if rig.configuration.rate_key == RateKey::Frequency {
        (12.0_f64.mul_add(moving.motion, transposed), 12.0 * moving.moved)
    } else if rig.configuration.scaling_key == ScalingKey::Pitch {
        (12.0_f64.mul_add(moving.pitch, transposed), 12.0 * moving.slope)
    } else {
        (transposed, 0.0)
    };
    let rated = |key: f64| rate(compiled.envelope.rates[index], compiled.envelope.rate_scaling, key);
    let speed_at = |q: f64| speed(q, envelope.clock_hz, envelope.rate_law);
    let step = (speed_at(rated(key)) / RATE).at_most(f64::MAX);
    let step_slope = if key_slope == 0.0 {
        0.0
    } else {
        let whole = key.floor();
        let low = if key - whole <= 0.0 && key_slope < 0.0 {
            whole - 1.0
        } else {
            whole
        };
        let moved = (rated(low + 1.0) - rated(low)) * key_slope;
        let quarter = (rated(key) / 4.0).floor();
        let quarter = if rated(key) - 4.0 * quarter <= 0.0 && moved < 0.0 {
            quarter - 1.0
        } else {
            quarter
        };
        (speed_at(4.0 * quarter + 4.0) - speed_at(4.0 * quarter)) / 4.0 * moved / RATE
    };
    let slope = law * step + offset.slope;
    let curvature = bend * step * step + law * step_slope + offset.curvature;
    let sizes = [
        (law * step).abs() + offset.slope.abs(),
        (bend * step * step).abs() + (law * step_slope).abs() + offset.curvature.abs(),
    ];
    let tilt = if bend == 0.0 {
        0.0
    } else {
        U * (level.abs() + offset.value.abs() + onset?.abs()) / 64.0
    };
    let slips = [tilt * step, tilt * (step * step / 256.0 + step_slope.abs())];
    let pitch_slope = moving.slope;
    let per = LN_2 / 256.0;
    let base = gain(level);
    let base1 = base * per * slope;
    let base2 = base * ((per * slope) * (per * slope) + per * curvature);
    let (factor, factor1) = switched(acts, at.sample(), rig.configuration.level_glide_s * RATE);
    let g = base * factor;
    let g1 = base1 * factor + base * factor1;
    let g2 = base2 * factor + 2.0 * base1 * factor1;
    let f = frequency(compiled.ratio / RATE, probe.pitch);
    let f1 = f * LN_2 * pitch_slope;
    let (s, c) = (sin2pi(probe.phase), cos2pi(probe.phase));
    let terms1 = [g1 * s, TAU * g * f * c];
    let terms2 = [
        g2 * s,
        2.0 * TAU * g1 * f * c,
        TAU * g * f1 * c,
        -(TAU * f) * (TAU * f) * g * s,
    ];
    let jet = Jet {
        value: g * s,
        slope: terms1.iter().sum(),
        curvature: terms2.iter().sum(),
    };
    let (sine, turning) = (s.abs(), (TAU * f * c).abs());
    let moved = g * per * sizes[0] + base * factor1.abs();
    let curved = g * per * (per * sizes[0] * sizes[0] + sizes[1]) + 2.0 * base * per * sizes[0] * factor1.abs();
    let first = moved * sine + terms1[1].abs();
    let second = curved * sine + 2.0 * moved * turning + terms2[2].abs() + terms2[3].abs();
    let slipped = [
        g * per * slips[0] * sine,
        g * per * (2.0 * per * sizes[0] * slips[0] + slips[1]) * sine + 2.0 * g * per * slips[0] * turning,
    ];
    Some((
        jet,
        [0.0, 16.0 * U * first + slipped[0], 16.0 * U * second + slipped[1]],
    ))
}

#[test]
fn a_voice_s_jets_follow_the_laws_that_it_composes() {
    let (mut checked, mut worst) = (0, 0.0_f64);
    let composed = [
        "one carrier",
        "a negative ratio",
        "a moving pitch envelope",
        "a moving pitch envelope under frequency",
        "a moving pitch envelope under level at key 62",
        "a triangle LFO in the pitch",
        "a sine LFO in the pitch",
        "a glide",
        "a moving pitch envelope that scales",
        "a moving pitch envelope that scales and rates",
        "a triangle LFO that scales",
        "a sine LFO that scales and rates",
        "a sine LFO about silence",
        "a glide that scales",
    ];
    for scenario in scenarios()
        .into_iter()
        .filter(|scenario| composed.contains(&scenario.name))
    {
        let mut onset = None;
        drive(&scenario, |rig, voice, n| {
            let context = rig.context();
            let at = Instant::at(n);
            let starts = |act: &Act| matches!(act, Act::On(_) | Act::Glide(..));
            if scenario.acts.iter().any(|(sample, act)| *sample == n && starts(act)) {
                onset = scaled_offset(rig, voice, at).map(|offset| offset.value);
            }
            assert_eq!(rig.configuration.normalization, Normalization::None);
            let got = voice.jets(at, &context).expect("jets of a graph without a loop");
            if let Some((expected, bounds)) = expected(rig, voice, at, (&scenario.acts, onset)) {
                for ((value, exact), bound) in parts(got).into_iter().zip(parts(expected)).zip(bounds) {
                    let error = (value - exact).abs();
                    assert!(
                        error <= bound,
                        "{} at {n}: {value:e} against {exact:e}: {error:e} > {bound:e}",
                        scenario.name
                    );
                    if bound > 0.0 {
                        worst = worst.at_least(error / bound);
                    }
                }
                checked += 1;
            }
        });
    }
    assert!(checked > 28_000, "{checked} samples");
    println!("{checked} samples, the worst difference {worst:.3} of its bound");
}

/// The attack's slopes at the knee and below it, exact: 1 and 0 at the knee
/// and above, (T* − T)/256 and its −1/256th below.
#[test]
fn the_attack_s_slopes_change_at_the_knee() {
    assert_eq!(attack_slopes(KNEE), (1.0, 0.0));
    assert_eq!(attack_slopes(KNEE + 1000.0), (1.0, 0.0));
    assert_eq!(attack_slopes(KNEE - 1.0), (257.0 / 256.0, -257.0 / 65_536.0));
    assert_eq!(attack_slopes(KNEE - 512.0), (3.0, -3.0 / 256.0));
}

/// The reach R of the tests that correct discontinuities.
const REACH: usize = 16;

/// A mirror of an audible operator's envelope, which the test drives as a
/// voice drives it where the rates' key holds still: made at the voice's first
/// key-on at the operator's offset there, then its key events and its runs
/// over each sample, at the rates' key 60.
struct Mirror {
    envelope: Envelope,
    offset: f64,
}

/// An operator's offset O as a function of its scaling key at a velocity (MATH
/// §3.2).
const fn offset_law(operator: &CompiledOperator, velocity: f64) -> OffsetLaw {
    OffsetLaw {
        output_level: operator.output_level,
        break_point: operator.break_point,
        left: operator.left,
        right: operator.right,
        sensitivity: operator.velocity_sensitivity,
        velocity,
    }
}

/// An operator's offset O at a key and a velocity (MATH §3.2), none where it
/// is silent, as a voice takes it at its key-on.
fn offset_of(operator: &CompiledOperator, key: f64, velocity: f64) -> Option<f64> {
    offset_law(operator, velocity).at(key)
}

/// An operator's output y = g sin 2πΘ as a jet from Θ's jet and g's (MATH
/// §10.10), y′ = g′s + 2πgcΘ′ and y″ = g″s + 4πg′cΘ′ − 4π²gsΘ′² + 2πgcΘ″, with
/// the magnitudes of their terms, Θ's and g's own magnitudes given beside them.
fn output_of(theta: [f64; 3], gain: [f64; 3], magnitudes: [[f64; 3]; 2]) -> ([f64; 3], [f64; 3]) {
    let (s, c) = (sin2pi(theta[0]), cos2pi(theta[0]));
    let [g, g1, g2] = gain;
    let [_, t1, t2] = theta;
    let [[_, m1, m2], [n0, n1, n2]] = magnitudes;
    let terms1 = [g1 * s, TAU * g * c * t1];
    let terms2 = [
        g2 * s,
        2.0 * TAU * g1 * c * t1,
        -(TAU * t1) * (TAU * t1) * g * s,
        TAU * g * c * t2,
    ];
    let value = [g * s, terms1.iter().sum(), terms2.iter().sum()];
    let magnitude = [
        n0,
        n1 + TAU * n0 * m1,
        n2 + 2.0 * TAU * n1 * m1 + TAU * TAU * m1 * m1 * n0 + TAU * n0 * m2,
    ];
    (value, magnitude)
}

/// An operator's gain g as a jet from its level T's (MATH §3.4, §10.10): 0
/// where it does not sound, else g₀ = 2^(T/256 − 14), g′ = g·(ln 2/256)·T′ and
/// g″ = g·((ln 2/256·T′)² + ln 2/256·T″), with their magnitudes.
fn gain_of(level: Option<Jet>) -> ([f64; 3], [f64; 3]) {
    let Some(level) = level else {
        return ([0.0; 3], [0.0; 3]);
    };
    let per = LN_2 / 256.0;
    let g = gain(level.value);
    let (t1, t2) = (per * level.slope, per * level.curvature);
    let value = [g, g * t1, g * (t1 * t1 + t2)];
    (value, [g, (g * t1).abs(), g * (t1 * t1 + t2.abs())])
}

/// An operator on either side of an instant: its θ, frequency and frequency's
/// slope, and its level's jet, none where it does not sound.
type Operating = ([[f64; 3]; 2], [Option<Jet>; 2]);

/// The jets of a voice's output on either side of an instant inside a sample,
/// as the laws compose them (MATH §10.10), for VOICE INIT's graphs of the
/// tests: algorithm 32, the carriers' sum, and algorithm 1, OP2 modulating OP1,
/// the others silent, each operator given on the two sides. Each side with the
/// magnitudes of its terms.
fn composed(algorithm: u8, inputs: &[Operating]) -> [([f64; 3], [f64; 3]); 2] {
    core::array::from_fn(|side| {
        let operator = |k: usize, modulation: ([f64; 3], [f64; 3])| {
            let (thetas, levels) = inputs[k];
            let theta = thetas[side];
            let (gain, gains) = gain_of(levels[side]);
            let summed = core::array::from_fn(|part| theta[part] + modulation.0[part]);
            let magnitude = core::array::from_fn(|part| theta[part].abs() + modulation.1[part]);
            output_of(summed, gain, [magnitude, gains])
        };
        if algorithm == 1 {
            operator(0, operator(1, ([0.0; 3], [0.0; 3])))
        } else {
            inputs
                .iter()
                .enumerate()
                .fold(([0.0; 3], [0.0; 3]), |(sum, magnitude), (k, _)| {
                    let (value, more) = operator(k, ([0.0; 3], [0.0; 3]));
                    (
                        core::array::from_fn(|part| sum[part] + value[part]),
                        core::array::from_fn(|part| magnitude[part] + more[part]),
                    )
                })
        }
    })
}

/// The samples of the tests of corners inside samples.
const CORNER_SAMPLES: u64 = 24_000;

/// A patch whose operators' envelopes are fast, so that their segments end
/// within notes of a few thousand samples, each operator's a little apart.
fn fast(mut patch: Patch) -> Patch {
    for (operator, k) in patch.voice.operators.iter_mut().zip(0_u8..) {
        let k = f64::from(k);
        operator.envelope.rates = [value(80.0 - 2.0 * k), value(72.0 + k), value(66.0), value(78.0)];
    }
    patch
}

/// The scenarios of the corners inside samples, whose segments all end within
/// their notes: one carrier whose attack passes its knee, one whose segments
/// move by less than a step and wait, one whose segment 2 rises from below the
/// jump's level, two carriers whose envelopes differ, and divided by the count
/// of the carriers, and OP2 modulating OP1.
fn corner_scenarios() -> Vec<Scenario> {
    let knee = fast(patch(32, [110.0, 0.0, 0.0, 0.0, 0.0, 0.0], true));
    let mut waits = fast(patch(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], true));
    waits.voice.operators[0].envelope.levels = [value(97.5), value(97.49), value(97.485), value(0.0)];
    let mut jumps = fast(patch(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], true));
    jumps.voice.operators[0].envelope.levels = [value(99.0), value(20.0), value(99.0), value(0.0)];
    let two = fast(patch(32, [99.0, 90.0, 0.0, 0.0, 0.0, 0.0], true));
    let stack = fast(patch(1, [99.0, 85.0, 0.0, 0.0, 0.0, 0.0], true));
    let mut crossed = fast(patch(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], true));
    crossed.voice.operators[0].envelope.levels = [value(99.0), value(40.0), value(70.0), value(0.0)];
    let scenario = |name, patch: Patch| Scenario {
        name,
        patch,
        changes: vec![],
        acts: vec![
            (10, Act::On(60.0)),
            (9000, Act::Off),
            (12_000, Act::On(60.0)),
            (21_000, Act::Off),
        ],
    };
    vec![
        scenario("a knee", knee),
        scenario("waits", waits),
        scenario("a rise that jumps", jumps),
        scenario("two carriers", two.clone()),
        Scenario {
            changes: vec![("output.carrier_normalization", Value::Choice(1))],
            ..scenario("two carriers by their count", two)
        },
        scenario("a stack", stack),
        Scenario {
            changes: vec![("eg.end_db", Value::Number(decibels_at(3000.0)))],
            ..scenario("an end level crossed", crossed)
        },
    ]
}

/// Whether two instants are one corner's, as a voice and a mirror of it find it: within
/// 2⁻²⁴ samples of each other, far more than the roundings of the progress over its speed
/// and far less than two corners lie apart.
fn at_once(one: Instant, other: Instant) -> bool {
    one.samples_since(other).abs() <= 1.0 / 16_777_216.0
}

/// The jump that a voice found at once with an instant, the nearest where it found more.
fn nearest(found: &[(Instant, Jet)], instant: Instant) -> Option<&(Instant, Jet)> {
    let apart = |there: Instant| there.samples_since(instant).abs();
    found
        .iter()
        .filter(|(there, _)| at_once(*there, instant))
        .min_by(|(one, _), (other, _)| apart(*one).total_cmp(&apart(*other)))
}

/// The corners of the audible operators' mirrors inside the sample from an
/// instant, each with its operator's index, from their states at its start.
fn mirrored(rig: &Rig, mirrors: &[Option<Mirror>], from: Instant, keys: &Keys) -> Vec<(usize, Corner)> {
    let mut corners = Vec::new();
    for (k, mirror) in mirrors.iter().enumerate() {
        if let Some(mirror) = mirror {
            let parameters = &rig.patch.operators[k].envelope;
            let settings = &rig.configuration.envelope;
            let offset = mirror.offset;
            let cut = Cut {
                level: end_level(rig.configuration.end_db),
                ramp: None,
                slides: None,
            };
            let (mut run, given) = (mirror.envelope, (|_| Some(offset), Some(cut)));
            let visits = (|_| {}, |corner| corners.push((k, corner)));
            run.run_with_corners(from, keys, parameters, settings, given, visits);
        }
    }
    corners
}

/// The jets that the laws compose on either side of an instant inside the
/// sample from an instant, at which some of the mirrors' corners lie, `group`,
/// with the magnitudes of their terms: each audible operator's θ there from the
/// voice ([`Voice::within`]), its frequency from its pitch, which holds still,
/// and its level on either side, its first corner's before and its last's
/// after, silent or sounding there as they say, or its mirror's run up to
/// there.
fn sides_of(
    rig: &Rig,
    algorithm: u8,
    voice: &mut Voice,
    mirrors: &[Option<Mirror>],
    group: &[(usize, Corner)],
    from: Instant,
) -> [([f64; 3], [f64; 3]); 2] {
    let context = rig.context();
    let at = group[0].1.at;
    let samples = at.samples_since(from);
    let mut values = [(0.0, 0.0); 6];
    voice.within(samples, &mut values, &context);
    let mut span = Keys::new(rig.configuration.max_pieces).expect("memory");
    span.hold_over(60.0, samples);
    let inputs: Vec<Operating> = (0..6)
        .map(|k| {
            let Some(mirror) = &mirrors[k] else {
                return ([[0.0; 3]; 2], [None, None]);
            };
            let probe = voice
                .probe(k, Instant::at(from.sample() + 1), &context)
                .expect("a probe");
            let f = frequency(rig.patch.operators[k].ratio / RATE, probe.pitch);
            let mut own = group.iter().filter(|(index, _)| *index == k).map(|(_, corner)| corner);
            let levels = if let Some(first) = own.next() {
                let last = own.next_back().unwrap_or(first);
                let sounds = [first, last].map(|corner| corner.sounds.expect("an end level"));
                [
                    first.before.filter(|_| sounds[0][0]),
                    last.after.filter(|_| sounds[1][1]),
                ]
            } else {
                let mut there = mirror.envelope;
                let parameters = &rig.patch.operators[k].envelope;
                let settings = &rig.configuration.envelope;
                there.run(from, &span, parameters, settings, |_| mirror.offset, |_| {});
                let end = end_level(rig.configuration.end_db);
                let level = there.jet(at, mirror.offset).filter(|level| level.value >= end);
                [level, level]
            };
            ([[values[k].0, f, 0.0]; 2], levels)
        })
        .collect();
    composed(algorithm, &inputs)
}

/// The kind of a corner whose two sides sound: 0 where its slope changes, 1
/// where its value jumps, 2 at a knee, its slope the same on either side, and 3
/// where its level crosses the end level, the gain jumping.
fn kind(corner: &Corner) -> Option<usize> {
    let (before, after) = (corner.before?, corner.after?);
    let crosses = corner.sounds.is_some_and(|[before, after]| before != after);
    Some(if (before.value - after.value).abs() > 1e-9 {
        1
    } else if crosses {
        3
    } else if near(before.slope, after.slope, 64.0) {
        2
    } else {
        0
    })
}

/// Asserts a voice's jump against the one that the laws compose, each part
/// within its bound; the worst difference over its bound.
fn jump_within(jump: Jet, expected: [f64; 3], bounds: [f64; 3], what: &str) -> f64 {
    let mut worst = 0.0_f64;
    for (part, value) in parts(jump).into_iter().enumerate() {
        let (error, bound) = ((value - expected[part]).abs(), bounds[part]);
        assert!(
            error <= bound,
            "{what}, part {part}: {value:e} against {:e}: {error:e} > {bound:e}",
            expected[part]
        );
        if bound > 0.0 {
            worst = worst.at_least(error / bound);
        }
    }
    worst
}

/// A corner test's mirrors at a key-on or a key-off at an instant: at the first
/// key-on each audible operator's envelope made at its offset there, then its
/// key event at the rates' key 60.
fn mirror_act(rig: &Rig, mirrors: &mut [Option<Mirror>], act: Act, at: Instant) {
    let settings = &rig.configuration.envelope;
    for (k, compiled) in rig.patch.operators.iter().enumerate() {
        let parameters = &compiled.envelope;
        if let Act::On(key) = act
            && mirrors[k].is_none()
            && let Some(offset) = offset_of(compiled, key, 100.0)
        {
            mirrors[k] = Some(Mirror {
                envelope: Envelope::new(parameters, offset, at),
                offset,
            });
        }
        let Some(mirror) = mirrors[k].as_mut() else {
            continue;
        };
        match act {
            Act::On(key) => mirror.envelope.key_on(at, parameters, settings, key, mirror.offset),
            Act::Off => mirror.envelope.key_off(at, parameters, settings, 60.0, mirror.offset),
            Act::Switch(..) | Act::Glide(..) | Act::Glissando(..) | Act::Stepping(..) => {
                unreachable!("no switch or glide in these scenarios")
            }
        }
    }
}

#[test]
fn a_voice_s_jumps_inside_its_samples_follow_the_laws_that_it_composes() {
    let (mut checked, mut still, mut worst) = (0, 0, 0.0_f64);
    // Corners whose slope changes, whose value jumps, knees and crossings of
    // the end level.
    let mut kinds = [0; 4];
    for scenario in corner_scenarios() {
        let algorithm = scenario.patch.voice.algorithm.number();
        let mut rig = Rig::new(&scenario.changes, &scenario.patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        let mut mirrors: Vec<Option<Mirror>> = (0..6).map(|_| None).collect();
        let mut keys = Keys::new(rig.configuration.max_pieces).expect("memory");
        keys.hold(60.0);
        for n in 1..=CORNER_SAMPLES {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            let mut corners = mirrored(&rig, &mirrors, from, &keys);
            corners.sort_by(|(a, one), (b, other)| one.at.partial_cmp(&other.at).expect("instants").then(a.cmp(b)));
            voice.advance(from, &context);
            let found = voice.found().to_vec();
            let mut matched = 0;
            for group in corners.chunk_by(|(_, one), (_, other)| one.at == other.at) {
                let instant = group[0].1.at;
                let [(before, low), (after, high)] = sides_of(&rig, algorithm, &mut voice, &mirrors, group, from);
                let count = match rig.configuration.normalization {
                    Normalization::Count => count(rig.patch.plan.carriers().len()),
                    Normalization::None | Normalization::SqrtCount => 1.0,
                };
                let expected: [f64; 3] = core::array::from_fn(|part| (after[part] - before[part]) / count);
                let got = nearest(&found, instant);
                if expected.iter().all(|&part| part == 0.0) {
                    assert!(got.is_none(), "{} at {}: a jump where none is", scenario.name, n);
                    still += 1;
                    continue;
                }
                let &(_, jump) = got.unwrap_or_else(|| panic!("{}: no jump at {instant:?}", scenario.name));
                for index in group.iter().filter_map(|(_, corner)| kind(corner)) {
                    kinds[index] += 1;
                }
                let bounds = core::array::from_fn(|part| 16.0 * U * (low[part] + high[part]) / count);
                let what = format!("{} at {instant:?}", scenario.name);
                worst = worst.at_least(jump_within(jump, expected, bounds, &what));
                matched += 1;
            }
            assert_eq!(
                matched,
                found.len(),
                "{} at {n}: jumps that no corner gives",
                scenario.name
            );
            checked += matched;
            for (k, mirror) in mirrors.iter_mut().enumerate() {
                if let Some(mirror) = mirror {
                    let parameters = &rig.patch.operators[k].envelope;
                    let offset = mirror.offset;
                    mirror
                        .envelope
                        .run(from, &keys, parameters, &rig.configuration.envelope, |_| offset, |_| {});
                }
            }
            for &(_, act) in scenario.acts.iter().filter(|(sample, _)| *sample == n) {
                mirror_act(&rig, &mut mirrors, act, at);
                act_on(&mut voice, act, at, n, &context);
            }
            voice.output(at, &context);
        }
    }
    assert!(
        checked > 40 && still > 0 && kinds.iter().all(|&count| count > 0),
        "{checked} jumps, {still} corners without one, kinds {kinds:?}"
    );
    println!(
        "{checked} jumps inside samples, at {} kinks, {} jumps of the level, {} knees and {} crossings of the end \
         level, {still} corners without one, the worst difference {worst:.3} of its bound",
        kinds[0], kinds[1], kinds[2], kinds[3]
    );
}

/// The TIME of the portamentos of those scenarios, at which a glide of an
/// octave takes some 170 samples and a glissando a dozen a key.
const DRIVEN_TIME: f64 = 0.1;

/// The number between two at which an instant that comes the earlier the higher
/// the number is lies exactly at a sample's, by bisection and then among the
/// binary64s beside it.
fn exactly(sample: u64, (mut low, mut high): (f64, f64), at: impl Fn(f64) -> Option<Instant>) -> f64 {
    let there = Instant::at(sample);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if at(middle).is_some_and(|at| at > there) {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mut number = low;
    for _ in 0..64 {
        number = number.next_down();
    }
    (0..128)
        .find_map(|_| {
            number = number.next_up();
            (at(number) == Some(there)).then_some(number)
        })
        .expect("a number at which it lies there")
}

/// The scenarios of the corners inside samples over which the rates' key moves,
/// under the default `scaling.rate_key = frequency`: [`fast`]'s envelopes, their
/// rate scaling 7 or beyond, under a pitch envelope a hundred times faster than
/// its scale, which takes the key through ρ's corners, turns it at whole keys,
/// its level 50, and leaves it still between; under glides and glissandos at
/// [`DRIVEN_TIME`], the envelopes moving; one carrier, two, and OP2 modulating
/// OP1; under the exponential law with an end level that a level crosses; and
/// under a pitch envelope that arrives at key 60 exactly at a sample's instant
/// and a glissando whose steps lie at samples' instants, where no corner of an
/// envelope is found but the pitch's own.
fn driven_scenarios() -> Vec<Scenario> {
    let moving = |algorithm, levels, scaling: f64| {
        let mut patch = fast(patch(algorithm, levels, true));
        for operator in &mut patch.voice.operators {
            operator.rate_scaling = value(scaling);
            operator.envelope.levels = [value(99.0), value(45.0), value(70.0), value(0.0)];
        }
        patch.voice.pitch_envelope.rates = [value(16_000.0), value(9000.0), value(30_000.0), value(12_000.0)];
        patch.voice.pitch_envelope.levels = [value(91.0), value(12.5), value(50.0), value(50.0)];
        patch
    };
    let one = moving(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], 7.0);
    let mut still = one.clone();
    still.voice.pitch_envelope.levels = [value(50.0); 4];
    let two = moving(32, [99.0, 90.0, 0.0, 0.0, 0.0, 0.0], 11.5);
    let stack = moving(1, [99.0, 84.0, 0.0, 0.0, 0.0, 0.0], 7.0);
    // A dozen notes of 380 samples, each the act that an index and a share from
    // −1 to 1 give.
    let scenario = |name, patch: &Patch, changes, act: fn(u32, f64) -> Act| Scenario {
        name,
        patch: patch.clone(),
        changes,
        acts: (0..12)
            .flat_map(|index: u32| {
                let start = 10 + 500 * u64::from(index);
                let share = f64::from(index * 7 % 12) / 5.5 - 1.0;
                [(start, act(index, share)), (start + 380, Act::Off)]
            })
            .collect(),
    };
    let on = |_, _| Act::On(60.0);
    let end = ("eg.end_db", Value::Number(decibels_at(2900.0)));
    // From 20 up to 50, key 60, in 64 samples, and on up after it.
    let levels = [50.0, 70.0, 50.0, 20.0];
    let arriving = |rate: f64| {
        let parameters = peg::Parameters {
            rates: [rate, 9000.0, 30_000.0, 12_000.0],
            levels,
        };
        let mut envelope = PitchEnvelope::new(&parameters, Instant::at(0));
        envelope.key_on(Instant::at(0), &parameters, RATE);
        envelope.corner()
    };
    let mut arrives = one.clone();
    arrives.voice.pitch_envelope.rates[0] = value(exactly(64, (99.0, 1e6), arriving));
    arrives.voice.pitch_envelope.levels = levels.map(value);
    // A key every 16 samples.
    let stepping = |speed: f64| Glissando::new(Instant::at(0), -7.5, speed, RATE).end();
    let speed = exactly(16, (1.0, 1e6), stepping);
    let mut steps = scenario("a glissando that steps at samples", &still, vec![], |_, share| {
        Act::Glissando(60.0, 13.25 * share)
    });
    for (_, act) in &mut steps.acts {
        if let Act::Glissando(key, offset) = *act {
            *act = Act::Stepping(key, offset, speed);
        }
    }
    vec![
        steps,
        scenario("a pitch envelope that arrives at a sample", &arrives, vec![], on),
        scenario("a pitch envelope", &one, vec![], on),
        scenario("glides", &still, vec![], |_, share| Act::Glide(60.0, 2.5 * share)),
        scenario("glissandos", &still, vec![], |_, share| {
            Act::Glissando(60.0, 13.25 * share)
        }),
        scenario("a pitch envelope and a portamento", &one, vec![], |index, share| {
            if index % 2 == 0 {
                Act::Glide(60.0, 1.75 * share)
            } else {
                Act::Glissando(60.0, 9.5 * share)
            }
        }),
        scenario("two carriers", &two, vec![], on),
        scenario("a stack", &stack, vec![], on),
        scenario(
            "the exponential law and an end level",
            &one,
            vec![("eg.rate_law", Value::Choice(1)), end],
            on,
        ),
    ]
}

/// What moves a voice's rates' key and its pitch in those scenarios, mirrored:
/// its pitch envelope and its portamento, as they are at a sample's start, and
/// its operators' envelopes ([`Mirror`]).
struct Driven {
    pitch: PitchEnvelope,
    portamento: Portamento,
    mirrors: Vec<Option<Mirror>>,
}

impl Driven {
    /// The signals of the pitch, as a voice takes them.
    fn signals<'r>(&self, rig: &'r Rig) -> Signals<'r> {
        Signals {
            portamento: self.portamento,
            place: Place::from(60.0),
            ..mirrored_signals(rig, self.pitch, 20.0)
        }
    }

    /// The rates' key over a span of the sample from an instant, from key 60.
    fn keys(&self, rig: &Rig, from: Instant, samples: f64) -> Keys {
        let mut keys = Keys::new(rig.configuration.max_pieces).expect("memory");
        let parameters = &rig.patch.pitch_envelope;
        keys.span(from, samples, 60.0, self.pitch, parameters, self.portamento, RATE);
        keys
    }

    /// An act at an instant, as a voice takes it, and the voice's own: a key-on
    /// starts the pitch envelope and its portamento, and the envelopes at the
    /// rates' key there.
    fn act(&mut self, rig: &Rig, voice: &mut Voice, act: Act, (at, n): (Instant, u64)) {
        let parameters = &rig.patch.pitch_envelope;
        let speed = portamento::speed(DRIVEN_TIME).expect("a glide");
        self.portamento = match act {
            Act::On(_) => Portamento::Still,
            Act::Glide(_, offset) => Portamento::Glide(Glide::new(at, offset, speed, Unit::Octaves, RATE)),
            Act::Glissando(_, offset) => Portamento::Glissando(Glissando::new(at, offset, speed, RATE)),
            Act::Stepping(_, offset, speed) => Portamento::Glissando(Glissando::new(at, offset, speed, RATE)),
            Act::Off | Act::Switch(..) => self.portamento,
        };
        let on = !matches!(act, Act::Off);
        if on {
            self.pitch.key_on(at, parameters, RATE);
            let note = Note {
                key: 60.0,
                velocity: 100.0,
                per_note: 0.0,
            };
            voice.key_on(at, note, self.portamento, n, &rig.context());
        } else {
            self.pitch.key_off(at, parameters, RATE);
            voice.key_off(at, &rig.context());
        }
        let key = 12.0_f64.mul_add(
            self.pitch.level(at) + self.portamento.octaves(at, Place::from(60.0)),
            60.0,
        );
        let settings = &rig.configuration.envelope;
        for (mirror, compiled) in self.mirrors.iter_mut().zip(&rig.patch.operators) {
            let parameters = &compiled.envelope;
            if on && mirror.is_none() {
                *mirror = offset_of(compiled, 60.0, 100.0).map(|offset| Mirror {
                    envelope: Envelope::new(parameters, offset, at),
                    offset,
                });
            }
            let Some(Mirror { envelope, offset }) = mirror.as_mut() else {
                continue;
            };
            if on {
                envelope.key_on(at, parameters, settings, key, *offset);
            } else {
                envelope.key_off(at, parameters, settings, key, *offset);
            }
        }
    }

    /// The jets that the laws compose on either side of an instant inside the
    /// sample from an instant, `group` the envelopes' corners there and `moving`
    /// the pitch on either side: each audible operator's θ from the voice, its
    /// frequency and its slope from the pitch on the side, and its level's from
    /// its corners there or from its run up to there at its rates' key's speed,
    /// the same on either side but at the sample's end, whose corners the
    /// envelopes do not find: there each side takes the key's own.
    fn sides(
        &self,
        rig: &Rig,
        voice: &mut Voice,
        (from, at): (Instant, Instant),
        group: &[(usize, Corner)],
        moving: [Moving; 2],
    ) -> [([f64; 3], [f64; 3]); 2] {
        let samples = at.samples_since(from);
        let mut values = [(0.0, 0.0); 6];
        voice.within(samples, &mut values, &rig.context());
        let span = self.keys(rig, from, samples);
        let settings = &rig.configuration.envelope;
        let inputs: Vec<Operating> = (0..6)
            .map(|k| {
                let Some(mirror) = &self.mirrors[k] else {
                    return ([[0.0; 3]; 2], [None, None]);
                };
                let compiled = &rig.patch.operators[k];
                let thetas = moving.map(|side| {
                    let f = frequency(compiled.ratio / RATE, constant(rig, 60.0, k) + side.pitch);
                    [values[k].0, f, f * LN_2 * side.slope]
                });
                let mut own = group.iter().filter(|(index, _)| *index == k).map(|(_, corner)| corner);
                let levels = if let Some(first) = own.next() {
                    let last = own.next_back().unwrap_or(first);
                    let sounds = [first, last].map(|corner| corner.sounds.expect("an end level"));
                    [
                        first.before.filter(|_| sounds[0][0]),
                        last.after.filter(|_| sounds[1][1]),
                    ]
                } else {
                    let (mut there, offset) = (mirror.envelope, mirror.offset);
                    there.run(from, &span, &compiled.envelope, settings, |_| offset, |_| {});
                    let end = end_level(rig.configuration.end_db);
                    let sides = if samples < 1.0 {
                        [(moving[1], false); 2]
                    } else {
                        [(moving[0], true), (moving[1], false)]
                    };
                    sides.map(|(moving, before)| {
                        let key = 12.0_f64.mul_add(moving.motion, 60.0);
                        let key = (key, 12.0 * moving.moved, before);
                        let level = there.jet_moving((at, offset), &compiled.envelope, settings, key);
                        level.filter(|level| level.value >= end)
                    })
                };
                (thetas, levels)
            })
            .collect();
        composed(rig.algorithm(), &inputs)
    }
}

#[test]
fn a_voice_s_jumps_where_its_rates_key_moves_follow_the_laws_that_it_composes() {
    // Voices whose rates' key moves with their pitch envelope, a glide or a
    // glissando under `scaling.rate_key = frequency` (MATH §2.6, §4.7, §10.10):
    // every jump that a voice finds inside its samples, at its envelopes' corners,
    // where the key takes their speed through a corner of ρ among them, and at the
    // corners and the steps of its pitch, those that lie at a sample's end among
    // them, against the laws that it composes there, each part within 16u of the
    // magnitudes of its terms; and none elsewhere.
    let (mut worst, mut counts, mut whole) = (0.0_f64, [0; 4], 0);
    for scenario in driven_scenarios() {
        let mut rig = Rig::new(&scenario.changes, &scenario.patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        let mut driven = Driven {
            pitch: PitchEnvelope::new(&rig.patch.pitch_envelope, Instant::at(0)),
            portamento: Portamento::Still,
            mirrors: (0..6).map(|_| None).collect(),
        };
        let settings = &rig.configuration.envelope;
        for n in 1..=6000_u64 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            let keys = driven.keys(&rig, from, 1.0);
            let mut corners = mirrored(&rig, &driven.mirrors, from, &keys);
            corners.sort_by(|(a, one), (b, other)| one.at.partial_cmp(&other.at).expect("instants").then(a.cmp(b)));
            voice.advance(from, &context);
            let found = voice.found().to_vec();
            let turns = voice.pitch_discontinuities().to_vec();
            let mut instants: Vec<Instant> = corners.iter().map(|(_, corner)| corner.at).collect();
            instants.extend(turns.iter().map(|(at, _)| *at));
            instants.sort_by(|one, other| one.partial_cmp(other).expect("instants"));
            // Corners that lie at once, such as those of two operators where the key passes one
            // of ρ's, may be found at one instant or at several.
            let mut matched = 0;
            for lying in instants.chunk_by(|one, other| at_once(*one, *other)) {
                let of = |at: Instant| lying.iter().any(|&instant| at_once(at, instant));
                let group: Vec<_> = corners.iter().filter(|(_, corner)| of(corner.at)).copied().collect();
                let turn = turns.iter().find(|(at, _)| of(*at)).map(|(_, turn)| *turn);
                let jumps: Vec<_> = found.iter().filter(|(there, _)| of(*there)).collect();
                let instant = jumps.first().map_or(lying[0], |(there, _)| *there);
                let moving = turn.map_or_else(
                    || {
                        let limit = rig.configuration.max_pieces;
                        [pieces::after(instant, &driven.signals(&rig), limit).expect("a pitch"); 2]
                    },
                    |turn| [turn.before, turn.after],
                );
                let [(before, low), (after, high)] = driven.sides(&rig, &mut voice, (from, instant), &group, moving);
                let expected: [f64; 3] = core::array::from_fn(|part| after[part] - before[part]);
                // Between the instants the output moves by less than a hundred times its
                // terms a sample.
                let spread = lying.iter().map(|at| at.samples_since(instant).abs());
                let slack = 100.0_f64.mul_add(spread.fold(0.0, MinMax::at_least), 16.0 * U);
                let bounds: [f64; 3] = core::array::from_fn(|part| slack * (low[part] + high[part]));
                let what = format!("{} at {instant:?}", scenario.name);
                if jumps.is_empty() {
                    let within = expected.iter().zip(bounds).all(|(part, bound)| part.abs() <= bound);
                    assert!(within, "{what}: no jump, but {expected:?}");
                    continue;
                }
                let sum = jumps.iter().fold(Jet::default(), |sum, (_, jump)| Jet {
                    value: sum.value + jump.value,
                    slope: sum.slope + jump.slope,
                    curvature: sum.curvature + jump.curvature,
                });
                worst = worst.at_least(jump_within(sum, expected, bounds, &what));
                counts[match (group.is_empty(), turn) {
                    (false, None) => 0,
                    (false, Some(_)) => 1,
                    (true, Some(turn)) if !turn.split.step => 2,
                    (true, _) => 3,
                }] += 1;
                whole += u32::from(at_once(instant, at));
                matched += jumps.len();
            }
            assert_eq!(
                matched,
                found.len(),
                "{} at {n}: jumps that nothing gives",
                scenario.name
            );
            for (mirror, compiled) in driven.mirrors.iter_mut().zip(&rig.patch.operators) {
                if let Some(Mirror { envelope, offset }) = mirror {
                    let offset = *offset;
                    envelope.run(from, &keys, &compiled.envelope, settings, |_| offset, |_| {});
                }
            }
            let parameters = &rig.patch.pitch_envelope;
            pieces::advance(&mut driven.pitch, parameters, &mut driven.portamento, at, RATE);
            for &(_, act) in scenario.acts.iter().filter(|(sample, _)| *sample == n) {
                driven.act(&rig, &mut voice, act, (at, n));
            }
            voice.output(at, &context);
        }
    }
    println!(
        "{} jumps at envelopes' corners, {} at corners of the pitch where they bend too, {} at corners of the pitch \
         alone and {} at steps alone, {whole} of them at samples' ends, the worst difference {worst:.3} of its bound",
        counts[0], counts[1], counts[2], counts[3]
    );
    assert!(
        counts[0] > 500 && counts.iter().all(|&count| count > 10) && whole > 50,
        "{counts:?} jumps, {whole} at samples' ends"
    );
}

/// One carrier, OP1, whose envelope rises at once to L1 = L2 = L3 = 99 and
/// holds there, so that its gain holds still from the end of its attack, its
/// pitch moved by an LFO of a wave at a speed and a DELAY, PMD 99 and PMS 7.
fn held(wave: Wave, speed: f64, delay: f64) -> Patch {
    let mut patch = patch(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], true);
    let voice = &mut patch.voice;
    let envelope = &mut voice.operators[0].envelope;
    envelope.rates = [value(99.0), value(99.0), value(99.0), value(99.0)];
    envelope.levels = [value(99.0), value(99.0), value(99.0), value(0.0)];
    voice.lfo.wave = wave;
    voice.lfo.speed = value(speed);
    voice.lfo.pitch_depth = value(99.0);
    voice.lfo.delay = value(delay);
    voice.pitch_sensitivity = value(7.0);
    patch
}

/// The samples of the tests of the pitch's discontinuities inside samples.
const PITCH_SAMPLES: u64 = 8000;

/// The scenarios of the pitch's discontinuities inside samples: [`held`]'s
/// carrier, its pitch moved by a triangle LFO, whose corners bend it, by saws,
/// a square and a sample and hold, whose edges make it jump, under the default
/// `scaling.rate_key = frequency`, which takes no LFO; by a triangle whose
/// delay's fade rises within the scenario, the voice's own LFO; under `level`
/// by a pitch envelope, by glides and by glissandos, whose steps make it jump;
/// by glissandos under `frequency`, whose steps move the rates' key, which an
/// envelope that holds still does not follow; and under `scaling.key = pitch` by
/// a square that moves the scaling key of a level that no key scales, and by
/// each of these that of one that its key scales ([`scaled_by_key`]), whose
/// offset jumps at the edges and the steps and bends at the corners, a pitch
/// envelope's among them at which the offset's law has corners of its own, or
/// which falls silent and sounds again at a square's edges, some of them at
/// samples' instants.
fn pitch_scenarios() -> Vec<Scenario> {
    let level = ("scaling.rate_key", Value::Choice(1));
    let pitch = ("scaling.key", Value::Choice(2));
    let lfo = |name, wave, delay: f64, changes| Scenario {
        name,
        patch: held(wave, 200.0, delay),
        changes,
        acts: vec![(10, Act::On(60.0)), (4000, Act::On(67.0))],
    };
    let mut moving = held(Wave::Triangle, 35.0, 0.0);
    moving.voice.lfo.pitch_depth = value(0.0);
    moving.voice.pitch_envelope.rates = [value(45.0), value(30.0), value(60.0), value(50.0)];
    moving.voice.pitch_envelope.levels = [value(70.0), value(35.0), value(55.0), value(50.0)];
    // From key 60 up to 63, down to 54 and up to 66, whole keys at which the
    // groups of the level's scaling start to rise, a hundredth of a key a sample.
    let mut meeting = moving.clone();
    meeting.voice.pitch_envelope.rates = [value(pitch_rate(0.01, RATE)); 4];
    meeting.voice.pitch_envelope.levels = [value(58.0), value(34.0), value(66.0), value(50.0)];
    let mut still = held(Wave::Triangle, 35.0, 0.0);
    still.voice.lfo.pitch_depth = value(0.0);
    let scaling = |name, patch: &Patch, acts| Scenario {
        name,
        patch: scaled_by_key(patch),
        changes: vec![pitch],
        acts,
    };
    let twice = || vec![(10, Act::On(60.0)), (4000, Act::On(67.0))];
    // A carrier that its key silences nine keys up, the square's every other half
    // turn, between samples and at every 32nd of them.
    let silent = |speed: f64| {
        let (mut lowered, _) = silenced(one(5.0));
        lowered.voice.lfo.wave = Wave::Square;
        lowered.voice.lfo.speed = value(speed);
        lowered
    };
    let silencing = |name, speed: f64| Scenario {
        name,
        patch: silent(speed),
        changes: vec![pitch],
        acts: vec![(10, Act::On(60.0)), (4000, Act::On(61.0))],
    };
    vec![
        silencing("a square that silences", 200.0),
        silencing("a square that silences at samples' instants", speed_turning(1.0 / 64.0)),
        scaling("a triangle that scales", &held(Wave::Triangle, 200.0, 0.0), twice()),
        scaling("a saw that scales", &held(Wave::SawUp, 200.0, 0.0), twice()),
        scaling("a square that scales", &held(Wave::Square, 200.0, 0.0), twice()),
        scaling(
            "a sample and hold that scales",
            &held(Wave::SampleAndHold, 200.0, 0.0),
            twice(),
        ),
        scaling("a pitch envelope that scales", &moving, twice()),
        scaling(
            "a pitch envelope that turns at corners of the scaling",
            &meeting,
            twice(),
        ),
        scaling(
            "glissandos that scale",
            &still,
            vec![(10, Act::Glissando(60.0, -7.5)), (4000, Act::Glissando(60.0, 3.25))],
        ),
        lfo("a triangle", Wave::Triangle, 0.0, vec![]),
        lfo("a saw down", Wave::SawDown, 0.0, vec![]),
        lfo("a saw up", Wave::SawUp, 0.0, vec![]),
        lfo("a square", Wave::Square, 0.0, vec![]),
        lfo("a sample and hold", Wave::SampleAndHold, 0.0, vec![]),
        lfo(
            "a triangle's fade",
            Wave::Triangle,
            1.0,
            vec![("lfo.scope", Value::Choice(1))],
        ),
        Scenario {
            name: "a pitch envelope",
            patch: moving,
            changes: vec![level],
            acts: vec![(10, Act::On(60.0)), (4000, Act::On(60.0))],
        },
        Scenario {
            name: "glides",
            patch: still.clone(),
            changes: vec![level],
            acts: vec![(10, Act::Glide(60.0, -1.5)), (4000, Act::Glide(60.0, 0.75))],
        },
        Scenario {
            name: "glissandos",
            patch: still.clone(),
            changes: vec![level],
            acts: vec![(10, Act::Glissando(60.0, -7.5)), (4000, Act::Glissando(60.0, 3.25))],
        },
        Scenario {
            name: "glissandos under frequency",
            patch: still,
            changes: vec![],
            acts: vec![(10, Act::Glissando(60.0, -7.5)), (4000, Act::Glissando(60.0, 3.25))],
        },
        lfo("a square under scaling.key = pitch", Wave::Square, 0.0, vec![pitch]),
    ]
}

/// A voice's act at an instant.
fn act_on(voice: &mut Voice, act: Act, at: Instant, n: u64, context: &Context<'_>) {
    let note = |key| Note {
        key,
        velocity: 100.0,
        per_note: 0.0,
    };
    let speed = portamento::speed(60.0).expect("a glide");
    match act {
        Act::On(key) => voice.key_on(at, note(key), Portamento::Still, n, context),
        Act::Glide(key, offset) => {
            let glide = Glide::new(at, offset, speed, Unit::Octaves, RATE);
            voice.key_on(at, note(key), Portamento::Glide(glide), n, context);
        }
        Act::Glissando(key, offset) => {
            let glissando = Glissando::new(at, offset, speed, RATE);
            voice.key_on(at, note(key), Portamento::Glissando(glissando), n, context);
        }
        Act::Stepping(key, offset, speed) => {
            let glissando = Glissando::new(at, offset, speed, RATE);
            voice.key_on(at, note(key), Portamento::Glissando(glissando), n, context);
        }
        Act::Off => voice.key_off(at, context),
        Act::Switch(operator, on) => voice.switch(at, operator, on, context),
    }
}

/// The constant part c of an operator's pitch for a key under a rig, as a voice
/// computes it (MATH §2.2, §2.4): the transposed key's pitch with its detune and
/// the bend, no per-note pitch or master tune adding to it.
fn constant(rig: &Rig, key: f64, operator: usize) -> f64 {
    let transposed = transposed_key(
        key,
        rig.patch.transpose,
        0.0,
        rig.configuration.transpose_octave,
        TwelveTet::PERIOD,
    );
    let pitch = rig.tuning.pitch(transposed);
    pitch + detune(rig.patch.operators[operator].detune, pitch) + rig.bend / 12.0
}

/// An operator on either side of a discontinuity of its pitch where its envelope
/// holds still, L1 to L3 all 99 (MATH §10.10): from θ there, each side's
/// frequency f = r·2^(c + λ)/fₑ in cycles a sample, the constant c and the side's
/// λ given, with θ″ = f·ln 2·λ′; and its level E(99) + O − 4256, O at the key
/// that it plays, or under `scaling.key = pitch` moving with the side's λ by its
/// law in its key ([`OffsetLaw::jet`]).
fn pitched(rig: &Rig, k: usize, theta: f64, key: f64, sides: [Moving; 2]) -> Operating {
    let compiled = &rig.patch.operators[k];
    let (ratio, constant) = (compiled.ratio / RATE, constant(rig, key, k));
    let law = offset_law(compiled, 100.0);
    let held = envelope_level(99.0).expect("a level");
    let end = end_level(rig.configuration.end_db);
    let thetas = sides.map(|side| {
        let f = frequency(ratio, constant + side.pitch);
        [theta, f, f * LN_2 * side.slope]
    });
    let levels = [(sides[0], true), (sides[1], false)].map(|(side, before)| {
        let offset = if rig.configuration.scaling_key == ScalingKey::Pitch {
            let scaling = Jet {
                value: 12.0_f64.mul_add(side.pitch, key) + rig.bend,
                slope: 12.0 * side.slope,
                curvature: 12.0 * side.curvature,
            };
            law.jet(scaling, before)?
        } else {
            Jet::constant(law.at(key)?)
        };
        let level = Jet {
            value: total(held, offset.value),
            ..offset
        };
        (level.value >= end).then_some(level)
    });
    (thetas, levels)
}

/// Whether an operator's envelope holds still in a stage, its levels L1 to L3
/// all 99.
const fn still(stage: Option<Stage>) -> bool {
    matches!(stage, Some(Stage::Segment(1 | 2) | Stage::Held))
}

/// Checks what a voice of algorithm 32, whose six operators are carriers,
/// found at a discontinuity of its pitch inside the sample from an instant,
/// where the envelopes of those that sound hold still, against the laws, the key
/// that it plays given: the sum of the jumps that the laws compose for each
/// carrier from its θ there and the pitch and its level on either side
/// ([`pitched`], [`composed`]), and none where that is 0. Each part within 16u
/// of the magnitudes of its terms, and 48u more where the scaling key moves the
/// levels: T on each side then rounds within 1.2·10⁴u, the sums of E(99) and
/// two offsets, which moves its gain by 33u. Its kind, 0 where the pitch bends,
/// 1 where it jumps and 2 where neither changes the output, and its difference
/// over its bound.
fn checked_jump(
    rig: &Rig,
    voice: &mut Voice,
    from: Instant,
    (instant, discontinuity): (Instant, Discontinuity),
    key: f64,
    what: &str,
) -> (usize, f64) {
    let got = voice
        .found()
        .iter()
        .find(|(there, _)| at_once(*there, instant))
        .copied();
    let mut values = [(0.0, 0.0); 6];
    voice.within(instant.samples_since(from), &mut values, &rig.context());
    let sides = [discontinuity.before, discontinuity.after];
    let inputs: Vec<Operating> = (0..6).map(|k| pitched(rig, k, values[k].0, key, sides)).collect();
    let [(before, low), (after, high)] = composed(32, &inputs);
    let expected: [f64; 3] = core::array::from_fn(|part| after[part] - before[part]);
    if expected.iter().all(|&part| part == 0.0) {
        assert!(got.is_none(), "{what} at {instant:?}: a jump where none is");
        return (2, 0.0);
    }
    let (_, jump) = got.unwrap_or_else(|| panic!("{what}: no jump at {instant:?}"));
    let share = if rig.configuration.scaling_key == ScalingKey::Pitch {
        64.0
    } else {
        16.0
    };
    let bounds: [f64; 3] = core::array::from_fn(|part| share * U * (low[part] + high[part]));
    let worst = jump_within(jump, expected, bounds, &format!("{what} at {instant:?}"));
    (usize::from((sides[0].pitch - sides[1].pitch).abs() > 1e-12), worst)
}

/// Checks what a voice of algorithm 32 whose only audible operator, OP1, holds
/// its envelope still found where that operator's offset bends in its scaling key
/// and its pitch does not, against the laws (MATH §3.2, §10.10): the key there, by
/// the pitch's moving part from the voice as it was at the sample's start, `earlier`,
/// lies on a corner of the offset's law, across which its level's slope and
/// curvature jump by the law's in the key on either side, times the key's; each
/// part within the bounds of [`checked_jump`] and what the key's rounding moves
/// the gain by. Its difference over its bound.
fn checked_bend(
    rig: &Rig,
    (voice, earlier): (&mut Voice, &Voice),
    from: Instant,
    instant: Instant,
    key: f64,
    what: &str,
) -> f64 {
    let compiled = &rig.patch.operators[0];
    let law = offset_law(compiled, 100.0);
    let mut values = [(0.0, 0.0); 6];
    voice.within(instant.samples_since(from), &mut values, &rig.context());
    let moving = earlier.moving(instant, &rig.context()).expect("a pitch");
    let there = 12.0_f64.mul_add(moving.pitch, key) + rig.bend;
    let corner = law
        .corner(there - 1e-9, there + 1e-9)
        .unwrap_or_else(|| panic!("{what} at {instant:?}: no corner of the law at the key {there}"));
    let (slope, curvature) = (12.0 * moving.slope, 12.0 * moving.curvature);
    let f = frequency(compiled.ratio / RATE, constant(rig, key, 0) + moving.pitch);
    let theta = [values[0].0, f, f * LN_2 * moving.slope];
    let held = total(
        envelope_level(99.0).expect("a level"),
        law.at(corner).expect("an operator that sounds"),
    );
    // The law's grades beside the corner, on whichever side of a limit it rounds.
    let [below, above] =
        [(corner - 1e-6, corner), (corner, corner + 1e-6)].map(|(low, high)| law.grade(low, high, true).slopes(corner));
    let sides = if slope > 0.0 { [below, above] } else { [above, below] };
    let levels = sides.map(|side| {
        let (rise, bend) = side.expect("an operator that sounds");
        Some(Jet {
            value: held,
            slope: rise * slope,
            curvature: bend * slope * slope + rise * curvature,
        })
    });
    let mut inputs = vec![([[0.0; 3]; 2], [None, None]); 6];
    inputs[0] = ([theta; 2], levels);
    let [(before, low), (after, high)] = composed(32, &inputs);
    let expected: [f64; 3] = core::array::from_fn(|part| after[part] - before[part]);
    let got = voice
        .found()
        .iter()
        .find(|(there, _)| at_once(*there, instant))
        .copied();
    let (_, jump) = got.unwrap_or_else(|| panic!("{what}: no jump at {instant:?}"));
    // The voice takes T at the key there, which rounds within 8u of its parts and
    // moves the gain by that times O's slope in the key and ln 2/256.
    let steepest = sides.map(|side| side.map_or(0.0, |(rise, _)| rise.abs()));
    let moved = LN_2 / 256.0 * 8.0 * (key + 64.0) * steepest[0].at_least(steepest[1]);
    let bounds: [f64; 3] = core::array::from_fn(|part| (64.0 + moved) * U * (low[part] + high[part]));
    jump_within(jump, expected, bounds, &format!("{what} at {instant:?}"))
}

/// What the tests of a voice's jumps at its pitch's discontinuities count.
#[derive(Default)]
struct Tally {
    /// The discontinuities checked.
    checked: usize,
    /// Those passed over while the gain moved.
    moving: usize,
    /// The worst difference, a share of its bound.
    worst: f64,
    /// Those where the pitch bends, where it jumps, and where neither changes the
    /// output, as the corners of a triangle whose fade is 0.
    kinds: [usize; 3],
    /// The most found inside one sample.
    most: usize,
    /// The bends of offsets elsewhere.
    bends: usize,
    /// The jumps of the pitch at samples' ends.
    ending: usize,
}

/// A scenario's voice run over so many samples, each jump at a discontinuity
/// of its pitch inside a sample in which its gain holds still checked against
/// the laws that it composes ([`checked_jump`]), and none found elsewhere.
fn checked_pitch(scenario: &Scenario, bend: f64, samples: u64, tally: &mut Tally) {
    let first = tally.checked;
    let mut rig = Rig::new(&scenario.changes, &scenario.patch);
    rig.configuration.reach = REACH;
    rig.bend = bend;
    let context = rig.context();
    // The voice, and another a sample behind it.
    let (mut voice, mut earlier) = (rig.voice(), rig.voice());
    let mut key = 60.0;
    let sounding: Vec<usize> = (0..6)
        .filter(|&k| scenario.patch.voice.operators[k].output_level.get() > 0.0)
        .collect();
    for n in 1..=samples {
        let (from, at) = (Instant::at(n - 1), Instant::at(n));
        let before: Vec<Option<Stage>> = sounding.iter().map(|&k| voice.stage(k)).collect();
        voice.advance(from, &context);
        let discontinuities = voice.pitch_discontinuities().to_vec();
        tally.most = tally.most.max(discontinuities.len());
        // A segment that ends within the sample leaves its level where it was, but
        // for a rounding where its offset moves, which the next comes back from.
        let after: Vec<Option<Stage>> = sounding.iter().map(|&k| voice.stage(k)).collect();
        if before == after && after.iter().all(|&stage| still(stage)) {
            let mut jumps = 0;
            for discontinuity in discontinuities {
                let (kind, ratio) = checked_jump(&rig, &mut voice, from, discontinuity, key, scenario.name);
                tally.ending += usize::from(kind == 1 && discontinuity.1.samples >= 1.0);
                tally.worst = tally.worst.at_least(ratio);
                jumps += usize::from(kind < 2);
                tally.kinds[kind] += 1;
                tally.checked += 1;
            }
            let turns = voice.pitch_discontinuities().to_vec();
            let bends: Vec<Instant> = voice.bends().map(|(_, at)| at).collect();
            for at in bends {
                if turns.iter().all(|(turn, _)| *turn != at) {
                    let ratio = checked_bend(&rig, (&mut voice, &earlier), from, at, key, scenario.name);
                    tally.worst = tally.worst.at_least(ratio);
                    tally.bends += 1;
                    jumps += 1;
                }
            }
            assert_eq!(
                jumps,
                voice.found().len(),
                "{} at {n}: jumps that no discontinuity gives, {:?} of {:?} and {:?}",
                scenario.name,
                voice.found(),
                turns
                    .iter()
                    .map(|(at, d)| (*at, d.split, d.before.pitch, d.after.pitch))
                    .collect::<Vec<_>>(),
                voice.bends().collect::<Vec<_>>()
            );
        } else {
            tally.moving += discontinuities.len();
        }
        for &(_, act) in scenario.acts.iter().filter(|(sample, _)| *sample == n) {
            if let Act::On(number) | Act::Glide(number, _) | Act::Glissando(number, _) | Act::Stepping(number, ..) = act
            {
                key = number;
            }
            act_on(&mut voice, act, at, n, &context);
        }
        voice.output(at, &context);
        earlier.advance(from, &context);
        for &(_, act) in scenario.acts.iter().filter(|(sample, _)| *sample == n) {
            act_on(&mut earlier, act, at, n, &context);
        }
        earlier.output(at, &context);
    }
    assert!(tally.checked > first, "{}: no discontinuity checked", scenario.name);
}

#[test]
fn a_voice_s_jumps_at_its_pitch_s_discontinuities_follow_the_laws_that_it_composes() {
    let mut tally = Tally::default();
    for scenario in pitch_scenarios() {
        checked_pitch(&scenario, 0.0, PITCH_SAMPLES, &mut tally);
        // The bend moves the scaling key too, where it moves with the pitch.
        if scenario.changes.iter().any(|(name, _)| *name == "scaling.key") {
            checked_pitch(&scenario, 1.3125, PITCH_SAMPLES, &mut tally);
        }
    }
    assert!(tally.ending > 100, "{} jumps at samples' ends", tally.ending);
    let Tally {
        checked,
        moving,
        worst,
        kinds,
        bends,
        ..
    } = tally;
    assert!(
        checked > 400 && kinds.iter().all(|&count| count > 0) && bends > 400,
        "{checked} discontinuities, kinds {kinds:?}, {bends} bends of offsets"
    );
    println!(
        "{checked} discontinuities of the pitch inside samples, at {} bends, {} jumps and {} that leave the output \
         as it was, {moving} while the gain moved, and {bends} bends of offsets elsewhere, the worst difference \
         {worst:.3} of its bound",
        kinds[0], kinds[1], kinds[2]
    );
}

#[test]
fn a_voice_s_jumps_at_many_discontinuities_a_sample_follow_the_laws_that_it_composes() {
    // LFOs far beyond their scale, with several corners or edges a sample, a
    // triangle's not taken by whole periods while a glide moves: the voice
    // takes its state at each discontinuity from the increments over the
    // sample's parts before it, carried on from the one before
    // (`Parts::prefix`), as a span of the sample up to there gives it; under
    // `scaling.key = pitch` each edge moves the operators' offsets too.
    let acts = |glide: bool| {
        if glide {
            vec![(10, Act::Glide(60.0, -1.5)), (200, Act::Glide(60.0, 0.75))]
        } else {
            vec![(10, Act::On(60.0)), (200, Act::On(67.0))]
        }
    };
    let fast = |name, wave, turns: f64, changes, glide| Scenario {
        name,
        patch: held(wave, speed_turning(turns), 0.0),
        changes,
        acts: acts(glide),
    };
    let level = ("scaling.rate_key", Value::Choice(1));
    // Six carriers, each held as OP1 is, at ratios 1 to 6 and FINE 7k.
    let mut six = held(Wave::SampleAndHold, speed_turning(3.7), 0.0);
    let first = six.voice.operators[0].envelope;
    for operator in &mut six.voice.operators {
        operator.output_level = value(99.0);
        operator.envelope = first;
    }
    let scenarios = vec![
        fast("a fast sample and hold", Wave::SampleAndHold, 5.3, vec![], false),
        Scenario {
            name: "six carriers under a fast sample and hold",
            patch: six,
            changes: vec![],
            acts: acts(false),
        },
        fast("a fast square", Wave::Square, 0.95, vec![], false),
        fast("a fast triangle under glides", Wave::Triangle, 2.6, vec![level], true),
        Scenario {
            patch: scaled_by_key(&held(Wave::SampleAndHold, speed_turning(4.7), 0.0)),
            ..fast(
                "a fast sample and hold that scales",
                Wave::SampleAndHold,
                4.7,
                vec![("scaling.key", Value::Choice(2))],
                false,
            )
        },
    ];
    let mut tally = Tally::default();
    for scenario in &scenarios {
        checked_pitch(scenario, 0.0, 400, &mut tally);
    }
    let Tally {
        checked,
        worst,
        kinds,
        most,
        ..
    } = tally;
    assert!(
        checked > 3000 && most >= 5 && kinds[0] > 0 && kinds[1] > 0,
        "{checked} discontinuities, kinds {kinds:?}, {most} in a sample at most"
    );
    println!(
        "{checked} discontinuities, {most} in a sample at most, at {} bends and {} jumps, the worst difference \
         {worst:.3} of its bound",
        kinds[0], kinds[1]
    );
}

/// One carrier, OP1, held as [`held`] holds it, its pitch still and its
/// amplitude moved by an LFO of a wave at a speed and a DELAY, at an AMD and
/// OP1's AMS.
fn tremolo(wave: Wave, speed: f64, delay: f64, (depth, sensitivity): (f64, f64)) -> Patch {
    let mut patch = held(wave, speed, delay);
    patch.voice.lfo.pitch_depth = value(0.0);
    patch.voice.pitch_sensitivity = value(0.0);
    patch.voice.lfo.amplitude_depth = value(depth);
    patch.voice.operators[0].amplitude_sensitivity = value(sensitivity);
    patch
}

#[test]
fn a_voice_s_jets_take_its_new_loops_values_where_its_graph_changes() {
    // A patch whose graph feeds back, exchanged every 90 samples with one of another
    // loop, under each model of the feedback: at every sample, those of the changes
    // among them, whose loops start anew (MATH §8.3), the value of the voice's jets is
    // its output's.
    let mut checked = [0; 3];
    for (model, checked) in (0..3).zip(&mut checked) {
        let rigs = [(1, 7.0), (4, 5.0), (6, 7.0)].map(|(algorithm, feedback)| {
            let mut patch = patch(algorithm, [99.0, 90.0, 80.0, 85.0, 80.0, 75.0], true);
            patch.voice.feedback = value(feedback);
            Rig::new(&[("feedback.model", Value::Choice(model))], &patch)
        });
        let mut voice = rigs[0].voice();
        let mut playing = 0;
        for n in 1..=1800_u64 {
            let at = Instant::at(n);
            voice.advance(Instant::at(n - 1), &rigs[playing].context());
            if n == 5 {
                act_on(&mut voice, Act::On(60.0), at, n, &rigs[playing].context());
            } else if n % 90 == 0 {
                let next = (playing + 1) % rigs.len();
                voice.change(at, &rigs[playing].context(), &rigs[next].context());
                playing = next;
            }
            let context = rigs[playing].context();
            let jet = voice.jets(at, &context).expect("jets");
            let output = voice.output(at, &context);
            assert!((jet.value - output).abs() <= VALUE, "model {model} at {n}");
            *checked += usize::from(n % 90 == 0 && output.abs() > 1e-3);
        }
    }
    assert!(checked.iter().all(|&count| count > 15), "{checked:?} changes heard");
}

/// The relaxation's Y so many samples into a sample whose operator's gain holds still
/// (MATH §9.6): from its value at the start by the trapezoidal rule's equal substeps up
/// to the last before there and one from it to there, each solved by Newton's method.
fn lagged(start: f64, (lag, steps): (f64, u64), samples: f64, gain: f64, turns: impl Fn(f64) -> f64) -> f64 {
    let kappa = kappa(7.0);
    let step = 1.0 / f64::from(u32::try_from(steps).expect("a few"));
    let output = |at: f64, fed: f64| gain * sin2pi(kappa.mul_add(fed, turns(at)));
    let (mut at, mut fed) = (0.0, start);
    while at < samples {
        let next = (at + step).at_most(samples);
        let a = (next - at) / (2.0 * lag * RATE);
        let known = a.mul_add(output(at, fed) - fed, fed);
        let mut root = fed;
        for _ in 0..60 {
            let value = (1.0 + a).mul_add(root, -known) - a * output(next, root);
            let slope = 1.0 + a - a * gain * TAU * kappa * cos2pi(kappa.mul_add(root, turns(next)));
            root -= value / slope;
        }
        (at, fed) = (next, root);
    }
    fed
}

#[test]
fn a_lagging_loop_s_jump_takes_what_it_fed_back_just_before() {
    // OP6 feeding itself back at FB 7, held at its full level by its envelope while the
    // LFO's square moves its gain between two, whose loop gains both lag: at each edge
    // the output jumps by the gains' difference times the sine at Y, which the
    // relaxation brings there with the gain before the edge (MATH §9.6, §10.10). And at
    // another instant than the one that follows its last evaluation's a voice whose loop
    // feeds back gives no jets.
    let mut patch = tremolo(Wave::Square, 99.0, 0.0, (99.0, 0.0));
    let voice = &mut patch.voice;
    voice.algorithm = Algorithm::new(32).expect("an algorithm");
    voice.feedback = value(7.0);
    voice.operators[5] = voice.operators[0];
    voice.operators[5].amplitude_sensitivity = value(1.0);
    voice.operators[0].output_level = value(0.0);
    let mut rig = Rig::new(&[], &patch);
    rig.configuration.reach = REACH;
    let context = rig.context();
    let mut voice = rig.voice();
    let feedback = &rig.configuration.feedback;
    let (mut edges, mut early, mut worst) = (0, 0, 0.0_f64);
    for n in 1..=48_000_u64 {
        let at = Instant::at(n);
        let start = voice.memory().states().nth(5).expect("Y");
        voice.advance(Instant::at(n - 1), &context);
        let mut ends = [[(0.0, 0.0); 6]; 2];
        voice.within(0.0, &mut ends[0], &context);
        voice.within(1.0, &mut ends[1], &context);
        let [before, after] = ends.map(|end| end[5].1);
        // Past the attack the gain moves at the edges alone.
        for &(edge, jump) in voice
            .found()
            .iter()
            .filter(|_| n > 500 && (after - before).abs() > 1e-12)
        {
            let samples = edge.samples_since(Instant::at(n - 1));
            assert!(beta(kappa(7.0), before.at_most(after)) > 1.0);
            let loop_gain = beta(kappa(7.0), before.at_least(after));
            let lag = lag(loop_gain, feedback.relaxation_onset, feedback.tau_s);
            let steps = substeps(loop_gain, lag, RATE, feedback.max_substeps) * feedback.substep_factor;
            let mut inside = voice.clone();
            let mut there = [(0.0, 0.0); 6];
            let turns = |sample: f64| {
                let mut values = [(0.0, 0.0); 6];
                voice.clone().within(sample, &mut values, &context);
                values[5].0
            };
            inside.within(samples, &mut there, &context);
            let fed = lagged(start, (lag, steps), samples, before, turns);
            let expected = (after - before) * sin2pi(kappa(7.0).mul_add(fed, there[5].0));
            let error = (jump.value - expected).abs();
            assert!(error <= 1e-12, "at {edge:?}: {:e} for {expected:e}", jump.value);
            worst = worst.at_least(error);
            edges += 1;
            early += usize::from(samples * f64::from(u32::try_from(steps).expect("a few")) < 1.0);
        }
        if n == 1 {
            act_on(&mut voice, Act::On(60.0), at, n, &context);
        } else {
            assert!(voice.jets(at, &context).is_some());
        }
        assert!(voice.clone().jets(Instant::at(n + 1), &context).is_none() || n == 1);
        voice.output(at, &context);
    }
    println!("{edges} edges, {early} of them in a sample's first substep, within {worst:.1e} of their jumps");
    assert!(edges > 90 && early > 20 && early < edges);
}

/// The jets of a lone carrier's output on either side of an instant at which
/// its amplitude modulation has a corner or an edge, its pitch and its level
/// T holding still (MATH §7.2, §10.10): y = g·sin 2πθ, y′ = g′s + 2πgcf and
/// y″ = g″s + 4πg′cf − 4π²gsf², g = 2^((T − ΔT)/256 − 14), ΔT's jet on each side
/// by its law ([`lowering_jet`]) at the wave and the fade given there, `above`
/// the side of its depth's corner where that lies there. The jump, the side
/// after less the side before, and the magnitudes of its terms.
fn tremolo_jump(
    rig: &Rig,
    (theta, level, speed): (f64, f64, f64),
    sides: [([f64; 3], [f64; 2]); 2],
    above: [Option<bool>; 2],
) -> ([f64; 3], [f64; 3]) {
    let compiled = &rig.patch.operators[0];
    let (s, c) = (sin2pi(theta), cos2pi(theta));
    let jets = core::array::from_fn::<_, 2, _>(|side| {
        let lowered = lowering_jet(
            (rig.configuration.am_max_steps, compiled.amplitude_sensitivity),
            (rig.patch.lfo.amplitude_depth, rig.amplitude, rig.bias),
            sides[side],
            above[side],
        );
        let gain = (Jet::constant(level) - lowered).gain(f64::MAX);
        let turn = TAU * speed;
        let terms = [
            gain.value * s,
            gain.slope * s,
            turn * gain.value * c,
            gain.curvature * s,
            2.0 * turn * gain.slope * c,
            -(turn * turn) * gain.value * s,
        ];
        (
            [terms[0], terms[1] + terms[2], terms[3] + terms[4] + terms[5]],
            [
                terms[0].abs(),
                terms[1].abs() + terms[2].abs(),
                terms[3].abs() + terms[4].abs() + terms[5].abs(),
            ],
        )
    });
    let [(before, low), (after, high)] = jets;
    (
        core::array::from_fn(|part| after[part] - before[part]),
        core::array::from_fn(|part| low[part] + high[part]),
    )
}

/// The LFO's wave ℓ, ℓ′ and ℓ″ and its fade w and w′ on a side of an instant,
/// which the amplitude modulation takes.
type Swaying = ([f64; 3], [f64; 2]);

/// An instant inside a sample at which a voice's amplitude modulation has a
/// corner or an edge: the LFO's laws on either side and the sides of its
/// depth's corner where that lies there.
struct Tremor {
    at: Instant,
    sides: [Swaying; 2],
    above: [Option<bool>; 2],
}

/// The scenarios of the amplitude modulation's corners and edges: [`tremolo`]s
/// of every wave with a corner or an edge, at AMD 99 and AMS 3 and below them,
/// rising with the LFO's delay under the depth of a controller, under an EG
/// bias, beyond the scales and with an AMS that raises the level; each with
/// the amplitude's controllers' depth and the bias.
fn tremolo_scenarios() -> Vec<(&'static str, Patch, Limited, Limited)> {
    let wheel = controllers(&[Source {
        position: 0.5,
        range: 60.0,
    }]);
    let leaning = bias(&[Source {
        position: 0.3,
        range: 80.0,
    }]);
    vec![
        (
            "a triangle's tremolo",
            tremolo(Wave::Triangle, 200.0, 0.0, (99.0, 3.0)),
            NONE,
            NONE,
        ),
        (
            "a square's tremolo",
            tremolo(Wave::Square, 200.0, 0.0, (99.0, 3.0)),
            NONE,
            NONE,
        ),
        (
            "a saw's tremolo",
            tremolo(Wave::SawUp, 200.0, 0.0, (80.0, 2.0)),
            NONE,
            NONE,
        ),
        (
            "a sample and hold's tremolo",
            tremolo(Wave::SampleAndHold, 200.0, 0.0, (99.0, 3.0)),
            NONE,
            NONE,
        ),
        (
            "a rising tremolo under a wheel",
            tremolo(Wave::Triangle, 200.0, 5.0, (99.0, 3.0)),
            wheel,
            NONE,
        ),
        (
            "a rising tremolo under a bias",
            tremolo(Wave::SawDown, 200.0, 10.0, (70.0, 2.0)),
            NONE,
            leaning,
        ),
        (
            "a rising tremolo beyond the scales",
            tremolo(Wave::Triangle, 200.0, 5.0, (150.0, 3.5)),
            wheel,
            NONE,
        ),
        (
            "a tremolo that raises the level",
            tremolo(Wave::Square, 200.0, 10.0, (99.0, -1.0)),
            wheel,
            leaning,
        ),
    ]
}

/// The instants inside the last sample that a voice integrated at which its
/// amplitude modulation may bend or jump: the discontinuities of its pitch,
/// which are the walk's splits at the LFO's corners and edges and at the
/// fade's, and the corner of the modulation's depth, the LFO's wave and fade
/// there taken as the voice takes them, at the instant there.
fn tremors(voice: &Voice, context: &Context<'_>) -> Vec<Tremor> {
    let side = |moving: Moving| {
        (
            [moving.wave, moving.wave_slope, moving.wave_curvature],
            [moving.fade, moving.fade_slope],
        )
    };
    let mut tremors: Vec<Tremor> = voice
        .pitch_discontinuities()
        .iter()
        .map(|&(at, discontinuity)| Tremor {
            at,
            sides: [side(discontinuity.before), side(discontinuity.after)],
            above: [None; 2],
        })
        .collect();
    if let Some(at) = voice.amplitude_corner() {
        let moving = voice.moving(at, context).expect("the laws after the corner");
        let controls = voice.controls(at, context).expect("the LFO's wave and fade");
        let laws = (
            [controls.wave, moving.wave_slope, moving.wave_curvature],
            [controls.fade, moving.fade_slope],
        );
        let above = [Some(false), Some(true)];
        match tremors.iter_mut().find(|tremor| tremor.at == at) {
            Some(tremor) => tremor.above = above,
            None => tremors.push(Tremor {
                at,
                sides: [laws; 2],
                above,
            }),
        }
    }
    tremors
}

#[test]
fn a_voice_s_jumps_where_its_amplitude_modulation_bends_or_jumps_follow_the_laws_that_it_composes() {
    // A lone carrier whose pitch holds still and whose amplitude an LFO moves
    // (MATH §7.2): its jumps at the wave's corners and edges inside samples,
    // which are splits of the pitch's walk, at the corners of the fade's
    // rise, and where the depth meets the room that the bias leaves it, on
    // the scales and beyond them, against the laws that it composes, each
    // part within 16u of the magnitudes of its terms, and none elsewhere.
    let (mut checked, mut kinds, mut worst) = (0, [0; 3], 0.0_f64);
    for (name, patch, amplitude, leaning) in &tremolo_scenarios() {
        let first = checked;
        // The voice's own LFO, whose delay begins at its key-on.
        let mut rig = Rig::new(&[("lfo.scope", Value::Choice(1))], patch);
        (rig.amplitude, rig.bias) = (*amplitude, *leaning);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        let ratio = rig.patch.operators[0].ratio / RATE;
        for n in 1..=PITCH_SAMPLES {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            let before = still(voice.stage(0));
            voice.advance(from, &context);
            if before && still(voice.stage(0)) {
                let mut jumps = 0;
                for tremor in tremors(&voice, &context) {
                    let mut values = [(0.0, 0.0); 6];
                    voice.within(tremor.at.samples_since(from), &mut values, &context);
                    let level = voice.probe(0, tremor.at, &context).and_then(|probe| probe.level);
                    let pitch = voice.moving(tremor.at, &context).expect("the laws").pitch;
                    let speed = frequency(ratio, constant(&rig, 60.0, 0) + pitch);
                    let values = (values[0].0, level.expect("a level"), speed);
                    let (expected, magnitudes) = tremolo_jump(&rig, values, tremor.sides, tremor.above);
                    let got = voice
                        .found()
                        .iter()
                        .find(|(there, _)| at_once(*there, tremor.at))
                        .copied();
                    if expected.iter().all(|&part| part == 0.0) {
                        assert!(got.is_none(), "{name} at {:?}: a jump where none is", tremor.at);
                        continue;
                    }
                    let (_, jump) = got.unwrap_or_else(|| panic!("{name}: no jump at {:?}", tremor.at));
                    let bounds = magnitudes.map(|magnitude| 16.0 * U * magnitude);
                    let what = format!("{name} at {:?}", tremor.at);
                    worst = worst.at_least(jump_within(jump, expected, bounds, &what));
                    kinds[usize::from(expected[0] == 0.0) + usize::from(tremor.above[0].is_some())] += 1;
                    jumps += 1;
                    checked += 1;
                }
                assert_eq!(jumps, voice.found().len(), "{name} at {n}: jumps that no corner gives");
            }
            if n == 10 {
                act_on(&mut voice, Act::On(60.0), at, n, &context);
            }
            voice.output(at, &context);
        }
        assert!(checked > first, "{name}: no jump checked");
    }
    assert!(kinds.iter().all(|&count| count > 0), "kinds {kinds:?}");
    println!(
        "{checked} jumps of the amplitude modulation, {} where it jumps, {} where it bends and {} at its depth's \
         corner, the worst difference {worst:.3} of its bound",
        kinds[0], kinds[1], kinds[2]
    );
}

/// The test of the switches' ramps under a glide of so many samples, its acts
/// given in their order: two carriers whose pitch and levels hold still, OP1's
/// switch turned off and on and OP2's left on (MATH §8.5). The jumps where
/// OP1's switch's ramp ends inside a sample, the factor's slope ±1/glide on
/// the side before and 0 after, are checked against the laws that OP1
/// composes, OP2 adding none, each part within 16u of the magnitudes of the
/// terms that the jump's sums take, and none found elsewhere; the ends'
/// instants, in samples from sample 0, and the worst difference over its
/// bound, given.
fn switches_scenario(glide: f64, acts: &[(u64, Act)]) -> (Vec<f64>, f64) {
    let mut lone = held(Wave::Triangle, 35.0, 0.0);
    lone.voice.lfo.pitch_depth = value(0.0);
    let (first, second) = lone.voice.operators.split_at_mut(1);
    second[0].output_level = value(99.0);
    second[0].envelope = first[0].envelope;
    let mut rig = Rig::new(&[("param.level_glide_s", Value::Number(glide / RATE))], &lone);
    rig.configuration.reach = REACH;
    let context = rig.context();
    let mut voice = rig.voice();
    let ratio = rig.patch.operators[0].ratio / RATE;
    let (mut worst, mut on, mut ends) = (0.0_f64, true, Vec::new());
    for n in 1..=2000_u64 {
        let (from, at) = (Instant::at(n - 1), Instant::at(n));
        let before = still(voice.stage(0)) && still(voice.stage(1));
        voice.advance(from, &context);
        if before && still(voice.stage(0)) && still(voice.stage(1)) {
            for (k, end) in voice.ramp_ends().to_vec() {
                assert_eq!(k, 0, "the switch of OP1 alone");
                ends.push(elapsed(end));
                let mut values = [(0.0, 0.0); 6];
                voice.within(end.samples_since(from), &mut values, &context);
                let theta = values[0].0;
                let level = voice.probe(0, end, &context).and_then(|probe| probe.level);
                let gain = gain(level.expect("a level"));
                let pitch = voice.moving(end, &context).expect("the laws").pitch;
                let speed = frequency(ratio, constant(&rig, 60.0, 0) + pitch);
                // OP2's terms, the same on both sides, which the jump's sums
                // take and take away again.
                let (other_theta, other_gain) = values[1];
                let other_speed = frequency(rig.patch.operators[1].ratio / RATE, constant(&rig, 60.0, 1) + pitch);
                let other_turn = TAU * other_speed;
                let others = [
                    2.0 * (other_gain * sin2pi(other_theta)).abs(),
                    2.0 * (other_turn * other_gain * cos2pi(other_theta)).abs(),
                    2.0 * (other_turn * other_turn * other_gain * sin2pi(other_theta)).abs(),
                ];
                // g = G·F, the factor F at its target; g′ = G·F′ before, 0 after.
                let factor = if on { 1.0 } else { 0.0 };
                let slope = if on { 1.0 / glide } else { -1.0 / glide };
                let (s, c) = (sin2pi(theta), cos2pi(theta));
                let turn = TAU * speed;
                let terms = [
                    gain * slope * s,
                    turn * gain * factor * c,
                    2.0 * turn * gain * slope * c,
                    turn * turn * gain * factor * s,
                ];
                let expected = [0.0, -terms[0], -terms[2]];
                let magnitudes = [
                    2.0 * (gain * factor * s).abs() + others[0],
                    terms[0].abs() + 2.0 * terms[1].abs() + others[1],
                    terms[2].abs() + 2.0 * terms[3].abs() + others[2],
                ];
                let got = nearest(voice.found(), end).copied();
                let (_, jump) = got.unwrap_or_else(|| panic!("no jump at {end:?}"));
                let bounds = magnitudes.map(|magnitude| 16.0 * U * magnitude);
                let what = format!("the ramp's end at {end:?}");
                worst = worst.at_least(jump_within(jump, expected, bounds, &what));
            }
            assert_eq!(
                voice.ramp_ends().len(),
                voice.found().len(),
                "at {n}: jumps that no ramp gives"
            );
        }
        for &(_, act) in acts.iter().filter(|(sample, _)| *sample == n) {
            if let Act::Switch(_, switch) = act {
                on = switch;
            }
            act_on(&mut voice, act, at, n, &context);
        }
        voice.output(at, &context);
    }
    (ends, worst)
}

#[test]
fn a_voice_s_jumps_where_its_switches_ramps_end_follow_the_laws_that_it_composes() {
    // Under a glide of 100.37 samples, four ends, a glide after each switch:
    // the ramp from 1250 turns back at 1300, its factor 1 − 50/glide there,
    // and ends 50 samples later, at 1350 within a rounding.
    let glide = 100.37;
    let (ends, worst) = switches_scenario(
        glide,
        &[
            (10, Act::On(60.0)),
            (900, Act::Switch(0, false)),
            (1100, Act::Switch(0, true)),
            (1250, Act::Switch(0, false)),
            (1300, Act::Switch(0, true)),
            (1500, Act::Switch(0, false)),
        ],
    );
    let expected = [900.0 + glide, 1100.0 + glide, 1350.0, 1500.0 + glide];
    assert_eq!(ends.len(), expected.len(), "{ends:?}");
    for (got, expected) in ends.iter().zip(expected) {
        assert!(
            (got - expected).abs() <= 1e-9,
            "a ramp's end at {got} against {expected}"
        );
    }
    // Under a glide of 100 samples, every end lies at a sample's instant,
    // which the sample that ends there finds, before the switch that acts
    // there at 1000, 1100 and 1200: the ramp from 1150, turned back half-way,
    // its factor 1/2 there, ends 50 samples later.
    let (whole, also) = switches_scenario(
        100.0,
        &[
            (10, Act::On(60.0)),
            (900, Act::Switch(0, false)),
            (1000, Act::Switch(0, true)),
            (1100, Act::Switch(0, false)),
            (1150, Act::Switch(0, true)),
            (1200, Act::Switch(0, false)),
            (1400, Act::Switch(0, true)),
        ],
    );
    assert_eq!(whole, [1000.0, 1100.0, 1200.0, 1300.0, 1500.0], "the ramps' ends");
    println!(
        "{} ramps' ends, the worst difference {:.3} of its bound",
        ends.len() + whole.len(),
        worst.at_least(also)
    );
}

/// The `eg.end_db` whose end level is a T exactly (MATH §4.6).
fn decibels_at(level: f64) -> f64 {
    let mut decibels = (level / 256.0 - 14.0) * 20.0 / core::f64::consts::LOG2_10;
    for _ in 0..64 {
        let got = end_level(decibels);
        if got.to_bits() == level.to_bits() {
            return decibels;
        }
        decibels = if got < level {
            decibels.next_up()
        } else {
            decibels.next_down()
        };
    }
    panic!("no end level at {level}");
}

/// The least `eg.end_db` whose end level lies above a T.
fn decibels_above(level: f64) -> f64 {
    let mut decibels = (level / 256.0 - 14.0) * 20.0 / core::f64::consts::LOG2_10;
    while end_level(decibels) > level {
        decibels = decibels.next_down();
    }
    while end_level(decibels) <= level {
        decibels = decibels.next_up();
    }
    decibels
}

/// What a voice of two carriers whose pitch holds still gives at an instant:
/// each operator's sin 2πθ and cos 2πθ, its gain and its turn 2πf a sample.
struct Carriers {
    sines: [f64; 2],
    cosines: [f64; 2],
    gains: [f64; 2],
    turns: [f64; 2],
}

impl Carriers {
    /// Its carriers at an instant inside the sample from an instant, or at
    /// that sample's end, the rig's key 60 given.
    fn at(voice: &mut Voice, (at, from): (Instant, Instant), context: &Context<'_>, rig: &Rig) -> Self {
        let mut values = [(0.0, 0.0); 6];
        voice.within(at.samples_since(from), &mut values, context);
        let pitch = voice.moving(at, context).expect("the laws").pitch;
        let gains = [0, 1].map(|k| {
            voice
                .probe(k, at, context)
                .and_then(|probe| probe.level)
                .map_or(0.0, gain)
        });
        Self {
            sines: [0, 1].map(|k| sin2pi(values[k].0)),
            cosines: [0, 1].map(|k| cos2pi(values[k].0)),
            gains,
            turns: [0, 1].map(|k| TAU * frequency(rig.patch.operators[k].ratio / RATE, constant(rig, 60.0, k) + pitch)),
        }
    }

    /// The terms of the output's value, slope and curvature of an operator
    /// whose gain holds still: g sin, 2πf g cos and (2πf)² g sin.
    fn still(&self, k: usize) -> [f64; 3] {
        let (sine, cosine, gain, turn) = (self.sines[k], self.cosines[k], self.gains[k], self.turns[k]);
        [gain * sine, turn * gain * cosine, turn * turn * gain * sine]
    }

    /// The terms of OP1's gain moving at a slope of T: g sin, g′ sin,
    /// 2πf g cos, g″ sin, 2g′·2πf cos and (2πf)² g sin, of a gain g.
    fn moving(&self, gain: f64, slope: f64) -> [f64; 6] {
        let (sine, cosine, turn) = (self.sines[0], self.cosines[0], self.turns[0]);
        let a = LN_2 / 256.0;
        let (rising, bending) = (gain * a * slope, gain * a * a * slope * slope);
        [
            gain * sine,
            rising * sine,
            turn * gain * cosine,
            bending * sine,
            2.0 * rising * turn * cosine,
            turn * turn * gain * sine,
        ]
    }
}

/// What acts on the voice of the test of the offsets' ramps: a key-on of key
/// 60, one of its three patches, and another part's taking.
#[derive(Clone, Copy)]
enum Acting {
    On,
    Patch(usize),
    Fade,
}

/// A ramp of OP1's offset under way in the test of the offsets' ramps: its
/// start, OP1's T there and at its target, and whether OP1 falls silent.
#[derive(Clone, Copy)]
struct Underway {
    start: u64,
    origin: f64,
    target: f64,
    silent: bool,
}

/// Checks the jump that a voice of two carriers found where its OP1's ramp of
/// its offset ends inside the sample from an instant, the envelopes and the
/// pitch holding still, against the laws (MATH §4.7, §10.10): OP1's gain
/// the same on both sides, its slope and curvature the ramp's before and 0
/// after; or where OP1 falls silent, its gain the end level's before and 0
/// after. Each part within 16u of the magnitudes of the terms that the jump's
/// sums take; the worst difference over its bound.
fn level_end_within(
    voice: &mut Voice,
    (end, from): (Instant, Instant),
    (ramp, glide): (Underway, f64),
    context: &Context<'_>,
    rig: &Rig,
) -> f64 {
    let slope = (ramp.target - ramp.origin) / glide;
    let carriers = Carriers::at(voice, (end, from), context, rig);
    let others = carriers.still(1).map(|term| 2.0 * term.abs());
    let gain = if ramp.silent {
        gain(ramp.target)
    } else {
        carriers.gains[0]
    };
    let terms = carriers.moving(gain, slope);
    let expected = if ramp.silent {
        [-terms[0], -(terms[1] + terms[2]), -(terms[3] + terms[4] - terms[5])]
    } else {
        [0.0, -terms[1], -(terms[3] + terms[4])]
    };
    let magnitudes = [
        2.0 * terms[0].abs() + others[0],
        terms[1].abs() + 2.0 * terms[2].abs() + others[1],
        terms[3].abs() + terms[4].abs() + 2.0 * terms[5].abs() + others[2],
    ];
    let got = nearest(voice.found(), end).copied();
    let (_, jump) = got.unwrap_or_else(|| panic!("no jump at {end:?}"));
    let bounds = magnitudes.map(|magnitude| 16.0 * U * magnitude);
    jump_within(jump, expected, bounds, &format!("the ramp's end at {end:?}"))
}

/// Checks the jump that a voice of two carriers found where its fade ends
/// inside the sample from an instant, its gains and pitch holding still,
/// against the laws (MATH §13.2, §10.10): y = F·S, F 0 at the end on both
/// sides, its slope −1/glide before and 0 after. Each part within 16u of the
/// magnitudes of the terms that the jump's sums take; the worst difference
/// over its bound.
fn fade_end_within(
    voice: &mut Voice,
    (end, from): (Instant, Instant),
    glide: f64,
    context: &Context<'_>,
    rig: &Rig,
) -> f64 {
    let carriers = Carriers::at(voice, (end, from), context, rig);
    let terms = [0, 1].map(|k| carriers.still(k));
    let sum = [0, 1].map(|part| terms[0][part] + terms[1][part]);
    let magnitude = [0, 1].map(|part| terms[0][part].abs() + terms[1][part].abs());
    let expected = [0.0, sum[0] / glide, 2.0 * sum[1] / glide];
    let bounds = [0.0, 2.0 * magnitude[0] / glide, 4.0 * magnitude[1] / glide].map(|m| 16.0 * U * m);
    let got = nearest(voice.found(), end).copied();
    let (_, jump) = got.unwrap_or_else(|| panic!("no jump at {end:?}"));
    jump_within(jump, expected, bounds, &format!("the fade's end at {end:?}"))
}

/// Checks a voice's jets at a sample's instant, its envelopes and pitch
/// holding still and no fade, then gives its output there: their value the
/// output's, their slope and curvature the laws', OP1's T moving
/// at the slope of its offset's ramp where one moves and still elsewhere (MATH
/// §4.7, §10.10), each within 16u of the magnitudes of their terms; the worst
/// difference over its bound.
fn ramp_jets_within(
    voice: &mut Voice,
    (at, from): (Instant, Instant),
    (ramp, glide): (Option<Underway>, f64),
    context: &Context<'_>,
    rig: &Rig,
) -> f64 {
    let slope = ramp.map_or(0.0, |ramp| (ramp.target - ramp.origin) / glide);
    let carriers = Carriers::at(voice, (at, from), context, rig);
    let terms = carriers.moving(carriers.gains[0], slope);
    let other = carriers.still(1);
    let expected = [
        terms[0] + other[0],
        terms[1] + terms[2] + other[1],
        terms[3] + terms[4] - terms[5] - other[2],
    ];
    let magnitudes = [
        terms[0].abs() + other[0].abs(),
        terms[1].abs() + terms[2].abs() + other[1].abs(),
        terms[3].abs() + terms[4].abs() + terms[5].abs() + other[2].abs(),
    ];
    let jets = voice.jets(at, context).expect("jets");
    let output = voice.output(at, context);
    assert!((jets.value - output).abs() <= VALUE, "the jets' value at {at:?}");
    let bounds = magnitudes.map(|magnitude| 16.0 * U * magnitude);
    jump_within(jets, expected, bounds, &format!("the jets at {at:?}"))
}

/// A voice's patch changed at a sample's instant in the test of the offsets'
/// ramps, and the ramp of OP1's offset that the change makes: OP1's T there
/// and at its target, the end level's where OP1 falls silent.
fn changed(voice: &mut Voice, n: u64, (old, new): (&Context<'_>, &Context<'_>), floor: f64) -> Underway {
    let at = Instant::at(n);
    voice.change(at, old, new);
    let level = |at| voice.probe(0, at, new).and_then(|probe| probe.level);
    let later = level(Instant::at(n + 1000));
    Underway {
        start: n,
        origin: level(at).expect("a level at the change"),
        target: later.unwrap_or(floor),
        silent: later.is_none(),
    }
}

/// What the test of the offsets' ramps found in a scenario: the instants of the
/// ends of OP1's ramps and of the fade, in samples from sample 0; the worst
/// differences over their bounds of the jumps there and of the jets checked at
/// the samples' instants; and the count of those jets.
struct Offsets {
    ends: Vec<f64>,
    faded: Vec<f64>,
    worst: f64,
    worst_jets: f64,
    sampled: u32,
}

/// The test of the offsets' ramps under a glide of so many samples, its acts
/// given in their order, a fade the last: a voice of two carriers whose pitch
/// and envelopes hold still, OP1's output level changed by new patches to 99,
/// 80 or silence, and OP2's left at 99, under an `eg.end_db` whose end level
/// is T 3072, a gain of 1/4, so that a ramp to silence ends where its jump
/// shows, every T and offset a whole step. The jumps at the ends that the
/// voice finds inside its samples are checked against the laws that it
/// composes, and none found elsewhere; and its jets at every sample's
/// instant at which its envelopes hold, no act there, from the key-on to the
/// fade, a ramp moving or not.
fn offsets_scenario(glide: f64, acts: &[(u64, Acting)]) -> Offsets {
    let mut lone = held(Wave::Triangle, 35.0, 0.0);
    lone.voice.lfo.pitch_depth = value(0.0);
    let (first, second) = lone.voice.operators.split_at_mut(1);
    second[0].output_level = value(99.0);
    second[0].envelope = first[0].envelope;
    let floor = 3072.0;
    let mut rig = Rig::new(
        &[
            ("param.level_glide_s", Value::Number(glide / RATE)),
            ("eg.end_db", Value::Number(decibels_at(floor))),
        ],
        &lone,
    );
    rig.configuration.reach = REACH;
    let patches = [99.0, 80.0, 0.0].map(|level| {
        let mut patch = lone.clone();
        patch.voice.operators[0].output_level = value(level);
        CompiledPatch::new(&patch, &Function::initial(), &rig.configuration)
    });
    let contexts = patches.each_ref().map(|patch| Context { patch, ..rig.context() });
    let fade = acts.last().map_or(0, |&(sample, _)| sample);
    let mut voice = rig.voice();
    let (mut current, mut ramp) = (0, None::<Underway>);
    let mut found = Offsets {
        ends: Vec::new(),
        faded: Vec::new(),
        worst: 0.0,
        worst_jets: 0.0,
        sampled: 0,
    };
    for n in 1..=fade + 200 {
        let (from, at) = (Instant::at(n - 1), Instant::at(n));
        let context = &contexts[current];
        let before = still(voice.stage(0)) && still(voice.stage(1));
        voice.advance(from, context);
        let held = before && still(voice.stage(0)) && still(voice.stage(1));
        if held {
            for (k, end) in voice.level_ends().to_vec() {
                assert_eq!(k, 0, "the offset of OP1 alone");
                found.ends.push(elapsed(end));
                let ramp = (ramp.expect("a ramp"), glide);
                found.worst = found
                    .worst
                    .at_least(level_end_within(&mut voice, (end, from), ramp, context, &rig));
            }
            if let Some(end) = voice.fade_end() {
                found.faded.push(elapsed(end));
                found.worst = found
                    .worst
                    .at_least(fade_end_within(&mut voice, (end, from), glide, context, &rig));
            }
            assert_eq!(
                voice.found().len(),
                voice.level_ends().len() + usize::from(voice.fade_end().is_some()),
                "at {n}: jumps that no end gives"
            );
        }
        let acting = acts.iter().any(|&(sample, _)| sample == n);
        if held && !acting && (11..fade).contains(&n) {
            let moving = ramp.filter(|ramp| f64::from(u32::try_from(n - ramp.start).expect("short")) < glide);
            let jets = ramp_jets_within(&mut voice, (at, from), (moving, glide), context, &rig);
            found.worst_jets = found.worst_jets.at_least(jets);
            found.sampled += 1;
            continue;
        }
        for &(_, acting) in acts.iter().filter(|(sample, _)| *sample == n) {
            match acting {
                Acting::On => act_on(&mut voice, Act::On(60.0), at, n, &contexts[current]),
                Acting::Patch(next) => {
                    ramp = Some(changed(&mut voice, n, (&contexts[current], &contexts[next]), floor));
                    current = next;
                }
                Acting::Fade => voice.fade(at),
            }
        }
        voice.output(at, &contexts[current]);
    }
    found
}

/// Asserts that a scenario of the offsets' ramps found its ends at the
/// instants given, within 10⁻⁹ samples, and its fade's end at one.
fn assert_ends(found: &Offsets, ends: &[f64], fade: f64) {
    assert_eq!(found.ends.len(), ends.len(), "{:?}", found.ends);
    for (got, expected) in found.ends.iter().zip(ends) {
        assert!(
            (got - expected).abs() <= 1e-9,
            "a ramp's end at {got} against {expected}"
        );
    }
    assert_eq!(found.faded.len(), 1, "{:?}", found.faded);
    assert!(
        (found.faded[0] - fade).abs() <= 1e-9,
        "the fade's end at {:?}",
        found.faded
    );
}

#[test]
fn a_voice_s_jumps_where_its_offsets_ramps_and_its_fade_end_follow_the_laws_that_it_composes() {
    // Two carriers whose pitch and envelopes hold still, OP1's output level
    // changed by new patches and OP2's left as it is (MATH §4.7): the jumps
    // where the ramp of OP1's offset ends inside a sample, a ramp to silence,
    // one from silence and one turned back half-way among them, and where
    // the voice's fade ends, another part having taken it (MATH §13.2),
    // against the laws that the voice composes, and none elsewhere; and while
    // a ramp moves and while none does, the voice's jets on the side after
    // each sample's instant. Under a glide of 100.37 samples, five ends of
    // OP1's ramps, a glide after each change but the one from 1250, which the
    // change at 1300 turned back.
    let glide = 100.37;
    let found = offsets_scenario(
        glide,
        &[
            (10, Acting::On),
            (900, Acting::Patch(1)),
            (1100, Acting::Patch(0)),
            (1250, Acting::Patch(1)),
            (1300, Acting::Patch(0)),
            (1500, Acting::Patch(2)),
            (1700, Acting::Patch(0)),
            (1900, Acting::Fade),
        ],
    );
    let ends = [900.0, 1100.0, 1300.0, 1500.0, 1700.0].map(|start| start + glide);
    assert_ends(&found, &ends, 1900.0 + glide);
    assert!(found.sampled > 1800, "{} jets", found.sampled);
    // Under a glide of 100 samples, every end lies at a sample's instant,
    // which the sample that ends there finds, before the events there: the
    // changes at 1000, 1100 and 1350, at the ends of the ramps before them,
    // that to silence among them.
    let whole = offsets_scenario(
        100.0,
        &[
            (10, Acting::On),
            (900, Acting::Patch(1)),
            (1000, Acting::Patch(0)),
            (1100, Acting::Patch(1)),
            (1250, Acting::Patch(2)),
            (1350, Acting::Patch(0)),
            (1500, Acting::Fade),
        ],
    );
    assert_ends(&whole, &[1000.0, 1100.0, 1200.0, 1350.0, 1450.0], 1600.0);
    assert!(whole.sampled > 1300, "{} jets", whole.sampled);
    println!(
        "12 ends, the worst difference {:.3} of its bound; {} jets, the worst {:.3}",
        found.worst.at_least(whole.worst),
        found.sampled + whole.sampled,
        found.worst_jets.at_least(whole.worst_jets)
    );
}

/// The signals of a voice's pitch over a sample as the voice takes them,
/// for a rig whose voice has its part's LFO, no portamento and no controller:
/// a mirror of its pitch envelope and its operators' highest constant c.
fn mirrored_signals(rig: &Rig, envelope: PitchEnvelope, highest: f64) -> Signals<'_> {
    Signals {
        pitch_envelope: envelope,
        pitch_parameters: &rig.patch.pitch_envelope,
        portamento: Portamento::Still,
        place: Place::from(60.0),
        lfo: &rig.lfo,
        wave: rig.patch.lfo.wave,
        sensitivity: rig.patch.pitch_sensitivity,
        depth: rig.patch.lfo.pitch_depth,
        controllers: NONE,
        sample_rate: RATE,
        highest,
    }
}

/// The LFO's speed at which it turns about so many times an engine sample,
/// by bisection of its law.
fn speed_turning(turns: f64) -> f64 {
    let (mut low, mut high) = (0.0_f64, 1e9_f64);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if keptone_engine::lfo::frequency(middle) / RATE < turns {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

#[test]
fn a_voice_takes_the_discontinuities_of_its_pitch_that_its_walk_takes() {
    // A voice finds the discontinuities of its pitch inside a sample where
    // its reach R is above 0 under no kernel, those that the walk of the
    // sample's pitch finds, where it takes the sample's pieces one by one
    // (MATH §10.10): a triangle LFO and a pitch envelope that move it; none
    // where the walk takes the LFO's whole periods together, as it does where
    // the LFO turns 2.5 times a sample; none where it gives way to its
    // fallback, as it does at each corner of the triangle where its budget is
    // one part; and none at R = 0.
    let mut patch = held(Wave::Triangle, 200.0, 0.0);
    patch.voice.pitch_envelope.rates = [value(45.0), value(30.0), value(60.0), value(50.0)];
    patch.voice.pitch_envelope.levels = [value(70.0), value(35.0), value(55.0), value(50.0)];
    let mut fast = patch.clone();
    fast.voice.lfo.speed = value(speed_turning(2.5));
    let budget = ("osc.max_pieces", Value::Integer(1));
    // The samples with discontinuities that the voice takes, and those that
    // it leaves, in each case.
    let mut counts = [[0; 2]; 4];
    for (case, (patch, changes, reach)) in [
        (&patch, vec![], REACH),
        (&fast, vec![], REACH),
        (&patch, vec![budget], REACH),
        (&patch, vec![], 0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut rig = Rig::new(&changes, patch);
        rig.configuration.reach = reach;
        let context = rig.context();
        let mut voice = rig.voice();
        let limit = rig.configuration.max_pieces;
        let mut parts = Parts::new(limit).expect("memory");
        let key_on = Instant::at(10);
        let mut envelope = PitchEnvelope::new(&rig.patch.pitch_envelope, Instant::at(0));
        envelope.key_on(key_on, &rig.patch.pitch_envelope, RATE);
        let tuned = rig.tuning.pitch(60.0);
        let highest = rig.patch.operators.iter().fold(f64::MIN, |highest, operator| {
            highest.at_least(tuned + detune(operator.detune, tuned))
        });
        for n in 1..=4000_u64 {
            let from = Instant::at(n - 1);
            let signals = mirrored_signals(&rig, envelope, highest);
            sample(&mut parts, from, &signals);
            let mut expected = Vec::new();
            let finished = discontinuities(from, &signals, limit, |discontinuity| {
                expected.push((
                    from.after(discontinuity.samples).expect("within the sample"),
                    discontinuity,
                ));
            });
            voice.advance(from, &context);
            let sounds = n > 10;
            let takes = sounds && reach > 0 && parts.walked() && !parts.summed() && finished;
            if sounds && !expected.is_empty() {
                counts[case][usize::from(!takes)] += 1;
            }
            if !takes {
                expected.clear();
            }
            let found = voice.pitch_discontinuities();
            assert_eq!(found.len(), expected.len(), "case {case} at {n}");
            for ((at, got), (there, wanted)) in found.iter().zip(&expected) {
                assert!(
                    at.samples_since(*there).abs() <= 1e-9 && got.split == wanted.split,
                    "case {case} at {n}: {got:?} against {wanted:?}"
                );
                for (got, wanted) in [(got.before, wanted.before), (got.after, wanted.after)] {
                    assert!((got.pitch - wanted.pitch).abs() <= 1e-9, "case {case} at {n}");
                    assert!((got.slope - wanted.slope).abs() <= 1e-9, "case {case} at {n}");
                }
            }
            pieces::advance(
                &mut envelope,
                &rig.patch.pitch_envelope,
                &mut Portamento::Still,
                Instant::at(n),
                RATE,
            );
            if n == 10 {
                act_on(&mut voice, Act::On(60.0), key_on, n, &context);
            }
            voice.output(Instant::at(n), &context);
        }
    }
    println!("samples with discontinuities taken and left: {counts:?}");
    assert!(
        counts[0][0] > 20 && counts[0][1] == 0 && counts[1][1] > 100 && counts[2][1] > 20 && counts[3][1] > 20,
        "samples with discontinuities taken and left: {counts:?}"
    );
    assert_eq!(counts[3][0], 0, "none at R = 0");
}

#[test]
fn an_engine_adds_the_residuals_of_its_pitch_s_discontinuities_inside_its_samples() {
    // A square LFO that moves the pitch under the default `scaling.rate_key =
    // frequency`, which takes no LFO: its edges inside samples add their
    // jumps' residuals as the events' do.
    let square = held(Wave::Square, 200.0, 0.0);
    let events = [
        (5, on(60, 100.0)),
        (700, on(67, 80.0)),
        (1500, off(60)),
        (1507, off(67)),
    ];
    let jumps = assert_corrected(&square, &events, 2000);
    let inside = jumps.iter().filter(|(at, _)| at.fraction() > 0.0).count();
    assert!(inside > 30, "{inside} jumps inside samples");
    println!("{} jumps, {inside} of them inside samples", jumps.len());
}

/// The samples from sample 0 to an instant.
fn elapsed(at: Instant) -> f64 {
    f64::from(u32::try_from(at.sample()).expect("a short scenario")) + at.fraction()
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// An engine at a reach R, under no kernel, in settings changed so, with one
/// part playing a patch, and that part's other patches compiled, which a
/// [`Kind::Patch`] gives it.
fn engine_in(reach: usize, patch: &Patch, changes: &[(&str, Value)], others: &[Patch]) -> (Engine, Vec<CompiledPart>) {
    let mut configuration = Configuration::new(&settings(changes), RATE).expect("a configuration");
    configuration.reach = reach;
    let compiled = others
        .iter()
        .map(|other| {
            let mut part = Part::initial(true);
            part.patch = other.clone();
            CompiledPart::new(&part, &configuration)
        })
        .collect();
    let mut part = Part::initial(true);
    part.patch = patch.clone();
    (Engine::prepared(configuration, &[part]).expect("an engine"), compiled)
}

/// What acts on a voice in the tests of the changes that ramp its operators'
/// offsets: a key-on of key 60, a key-off, and a new patch of the scenario's.
#[derive(Debug, Clone, Copy)]
enum Change {
    On,
    Off,
    Patch(usize),
}

/// A voice's scenario of changes: its patches, which differ in their output
/// levels alone, the first the one that it starts with; its `eg.end_db` and its
/// glide in samples; how many samples it runs; and what acts on it.
struct Changing {
    name: &'static str,
    patches: Vec<Patch>,
    decibels: f64,
    glide: f64,
    samples: u64,
    acts: Vec<(u64, Change)>,
}

/// A patch with other output levels.
fn leveled(patch: &Patch, levels: [f64; 6]) -> Patch {
    let mut patch = patch.clone();
    for (operator, level) in patch.voice.operators.iter_mut().zip(levels) {
        operator.output_level = value(level);
    }
    patch
}

/// The output levels of a patch of which OP1 alone sounds.
const fn one(level: f64) -> [f64; 6] {
    [level, 0.0, 0.0, 0.0, 0.0, 0.0]
}

/// The scenarios of the changes to one carrier: one whose attack and segments
/// cross the end level while its offset ramps down, up, to silence and from it,
/// turned back half-way and through a key-off; one that falls fast through the
/// end level under a slow ramp to silence; and one whose attack a ramp turns,
/// crossing the end level up and down.
fn moving_scenarios() -> Vec<Changing> {
    let mut moving = fast(patch(32, one(99.0), true));
    moving.voice.operators[0].envelope.levels = [value(99.0), value(60.0), value(80.0), value(0.0)];
    let mut falling = moving.clone();
    falling.voice.operators[0].envelope.rates = [value(99.0), value(80.0), value(99.0), value(99.0)];
    falling.voice.operators[0].envelope.levels = [value(99.0), value(0.0), value(0.0), value(0.0)];
    let mut rising = moving.clone();
    rising.voice.operators[0].envelope.rates = [value(75.0), value(60.0), value(60.0), value(70.0)];
    vec![
        Changing {
            name: "a carrier whose level moves under ramps",
            patches: [99.0, 72.0, 0.0, 85.5]
                .map(|level| leveled(&moving, one(level)))
                .to_vec(),
            decibels: decibels_at(3000.0),
            glide: 250.37,
            samples: 9000,
            acts: vec![
                (10, Change::On),
                (60, Change::Patch(1)),
                (700, Change::Patch(0)),
                (1500, Change::Patch(2)),
                (1600, Change::Patch(3)),
                (2500, Change::Patch(2)),
                (3000, Change::Patch(0)),
                (3500, Change::Patch(1)),
                (3600, Change::Off),
                (3700, Change::Patch(0)),
                (4500, Change::On),
                (4550, Change::Patch(2)),
                (5000, Change::On),
                (5020, Change::Patch(0)),
                (6000, Change::Off),
                (6040, Change::Patch(2)),
            ],
        },
        Changing {
            name: "a fast fall under a slow ramp to silence",
            patches: vec![falling.clone(), leveled(&falling, one(0.0))],
            decibels: decibels_at(3072.0),
            glide: 20_000.37,
            samples: 20_300,
            acts: vec![(10, Change::On), (40, Change::Patch(1))],
        },
        Changing {
            name: "an attack that a ramp turns",
            patches: vec![rising.clone(), leveled(&rising, one(55.0))],
            decibels: decibels_at(2100.0),
            glide: 260.3,
            samples: 2000,
            acts: vec![(10, Change::On), (15, Change::Patch(1)), (1000, Change::Patch(0))],
        },
    ]
}

/// Scenarios whose crossings of the end level lie a rounding from another
/// corner: a carrier whose segment 1 falls so fast to a level just below the end
/// level that the crossing comes at the instant of the segment's end, where the
/// next jumps above it; and one far beyond its scale silenced and brought back
/// at one level after another, whose T falls to the end level at its ramp's end.
fn rounding_scenarios() -> Vec<Changing> {
    let mut landing = patch(32, one(99.0), true);
    let envelope = &mut landing.voice.operators[0].envelope;
    envelope.rates = [value(80.0), value(175.0), value(70.0), value(80.0)];
    envelope.levels = [value(99.0), value(25.0), value(90.0), value(0.0)];
    let rig = Rig::new(&[], &landing);
    let offset = offset_of(&rig.patch.operators[0], 60.0, 100.0).expect("a carrier that sounds");
    let low = total(envelope_level(25.0).expect("a level"), offset);
    let mut lasting = patch(32, one(99.0), true);
    let envelope = &mut lasting.voice.operators[0].envelope;
    envelope.rates = [value(99.0); 4];
    envelope.levels = [value(99.0), value(99.0), value(99.0), value(0.0)];
    let beyond = (0_u8..40).map(|index| leveled(&lasting, one(440.3 + 0.37 * f64::from(index))));
    let mut acts = vec![(10, Change::On)];
    for index in 0..40 {
        let at = 300 + 160 * u64::try_from(index).expect("a few");
        acts.extend([(at, Change::Patch(40)), (at + 80, Change::Patch(index))]);
    }
    vec![
        Changing {
            name: "a fall that lands a rounding below the end level",
            patches: vec![landing],
            decibels: decibels_above(low),
            glide: 100.0,
            samples: 3000,
            acts: vec![(10, Change::On), (2500, Change::Off)],
        },
        Changing {
            name: "a carrier far beyond its scale silenced",
            patches: beyond.chain([leveled(&lasting, one(0.0))]).collect(),
            decibels: -47.3,
            glide: 65.3,
            samples: 6700,
            acts,
        },
    ]
}

/// The scenarios of the changes that silence operators together while they
/// hold: two carriers silenced and brought back, their ramps' ends at samples'
/// instants or between them; and a modulator and its carrier likewise, together
/// and the modulator alone.
fn silenced_scenarios() -> Vec<Changing> {
    let both = |first, second| [first, second, 0.0, 0.0, 0.0, 0.0];
    let held = |algorithm, levels| {
        let mut patch = patch(algorithm, levels, true);
        for (operator, level) in patch
            .voice
            .operators
            .iter_mut()
            .zip([97.0, 91.3, 99.0, 99.0, 99.0, 99.0])
        {
            operator.envelope.rates = [value(99.0); 4];
            operator.envelope.levels = [value(level), value(level), value(level), value(0.0)];
        }
        patch
    };
    let together = |glide| {
        let patch = held(32, both(99.0, 90.0));
        Changing {
            name: "two carriers silenced together",
            patches: vec![patch.clone(), leveled(&patch, one(0.0))],
            decibels: decibels_at(2500.0),
            glide,
            samples: 1400,
            acts: vec![
                (10, Change::On),
                (300, Change::Patch(1)),
                (600, Change::Patch(0)),
                (900, Change::Patch(1)),
                (950, Change::Patch(0)),
            ],
        }
    };
    let stack = held(1, both(99.0, 88.0));
    vec![
        together(100.37),
        together(100.0),
        Changing {
            name: "a stack silenced together, and its modulator alone",
            patches: vec![stack.clone(), leveled(&stack, one(0.0)), leveled(&stack, one(99.0))],
            decibels: decibels_at(2800.0),
            glide: 77.7,
            samples: 1500,
            acts: vec![
                (10, Change::On),
                (300, Change::Patch(1)),
                (600, Change::Patch(0)),
                (900, Change::Patch(2)),
                (1100, Change::Patch(0)),
            ],
        },
    ]
}

/// A mirror of one of a voice's operators, which the test of the changes drives
/// as a voice drives it where the rates' key holds still: its envelope, at an
/// offset of 0 where it is silent, and its offset (MATH §4.7).
struct Shifted {
    envelope: Envelope,
    offset: Offset,
}

impl Shifted {
    /// The offset at an instant, 0 where it is silent.
    fn at(&self, at: Instant) -> f64 {
        self.offset.at(at).unwrap_or(0.0)
    }

    /// T's jets just before an instant inside the sample from an instant and
    /// just after it, `own` its corners there and `sounds` whether it sounds up
    /// to them: none on a side where it does not, its slope its envelope's and
    /// its offset's ramp's.
    fn levels(
        &self,
        (from, at): (Instant, Instant),
        own: &[Corner],
        sounds: Option<bool>,
        (operator, configuration): (&CompiledOperator, &Configuration),
    ) -> [Option<Jet>; 2] {
        let mut there = self.envelope;
        let mut span = Keys::new(configuration.max_pieces).expect("memory");
        span.hold_over(60.0, at.samples_since(from));
        let settings = &configuration.envelope;
        there.run(from, &span, &operator.envelope, settings, |at| self.at(at), |_| {});
        let offsets = [self.offset.before(at), self.offset.at(at)];
        let slopes = self.offset.slopes(at);
        let end = end_level(configuration.end_db);
        core::array::from_fn(|side| {
            let offset = offsets[side]?;
            let corner = if side == 0 { own.first() } else { own.last() };
            let (level, sounds) = match corner {
                Some(corner) => (
                    if side == 0 { corner.before } else { corner.after },
                    corner.sounds.map(|sounds| sounds[side]),
                ),
                None => (there.jet(at, offset), sounds),
            };
            let level = level?;
            sounds.unwrap_or(level.value >= end).then_some(Jet {
                slope: level.slope + slopes[side],
                ..level
            })
        })
    }
}

/// Takes a key-on or a key-off to the mirrors of a voice's operators at an
/// instant, made at the voice's first key-on, the rates' key 60: a key-on ends
/// a ramp, the offset the new note's.
fn key_mirrors(
    mirrors: &mut Vec<Shifted>,
    act: Change,
    at: Instant,
    (operators, settings): (&[CompiledOperator], &envelope::Settings),
) {
    let on = matches!(act, Change::On);
    if on {
        let offset = |operator: &CompiledOperator| Offset {
            still: offset_of(operator, 60.0, 100.0),
            ramp: None,
        };
        if mirrors.is_empty() {
            mirrors.extend(operators.iter().map(|operator| Shifted {
                envelope: Envelope::new(&operator.envelope, offset(operator).still.unwrap_or(0.0), at),
                offset: offset(operator),
            }));
        }
        for (mirror, operator) in mirrors.iter_mut().zip(operators) {
            mirror.offset = offset(operator);
        }
    }
    for (mirror, operator) in mirrors.iter_mut().zip(operators) {
        let (parameters, offset) = (&operator.envelope, mirror.at(at));
        if on {
            mirror.envelope.key_on(at, parameters, settings, 60.0, offset);
        } else {
            mirror.envelope.key_off(at, parameters, settings, 60.0, offset);
        }
    }
}

/// What the test of the changes counts: the jumps checked at crossings of the
/// end level while a ramp moves the offset, at those while none does, at the
/// ends of ramps, and elsewhere; those at two corners of an operator at once; and
/// the worst difference over its bound.
#[derive(Default)]
struct Checked {
    crossings: [usize; 2],
    twice: usize,
    ends: usize,
    others: usize,
    worst: f64,
}

/// Checks the jumps that a voice found inside the sample from an instant,
/// which it has just run, against those that the laws compose from its
/// operators' mirrors: at each instant at which a corner of one or the end of
/// a ramp of its offset lies, and nowhere else.
fn checked_changes(
    voice: &mut Voice,
    mirrors: &[Shifted],
    from: Instant,
    (rig, context, name): (&Rig, &Context<'_>, &str),
    checked: &mut Checked,
) {
    let configuration = &rig.configuration;
    let (to, end) = (from.after(1.0).expect("an instant"), end_level(configuration.end_db));
    let mut keys = Keys::new(configuration.max_pieces).expect("memory");
    keys.hold(60.0);
    let mut sounds = [None; 6];
    let mut corners = Vec::new();
    for (k, mirror) in mirrors.iter().enumerate() {
        let (cut, operator) = (mirror.offset.cut(from, end), &context.patch.operators[k]);
        let (settings, mut run) = (&configuration.envelope, mirror.envelope);
        let visits = (|_| {}, |corner| corners.push((k, corner)));
        sounds[k] = run
            .run_with_corners(
                from,
                &keys,
                &operator.envelope,
                settings,
                (|at| Some(mirror.at(at)), cut),
                visits,
            )
            .filter(|_| cut.is_some());
    }
    let ends: Vec<Instant> = mirrors
        .iter()
        .filter_map(|mirror| mirror.offset.ramp.map(|ramp| ramp.end()))
        .filter(|&end| from < end && end <= to)
        .collect();
    let mut instants: Vec<Instant> = corners
        .iter()
        .map(|(_, corner)| corner.at)
        .chain(ends.clone())
        .collect();
    instants.sort_by(|one, other| one.partial_cmp(other).expect("instants"));
    instants.dedup();
    let found = voice.found().to_vec();
    let mut matched = 0;
    for &at in &instants {
        let mut values = [(0.0, 0.0); 6];
        voice.within(at.samples_since(from), &mut values, context);
        let mut crossed = None;
        let inputs: Vec<Operating> = (0..6)
            .map(|k| {
                let own: Vec<Corner> = corners
                    .iter()
                    .filter(|(index, corner)| *index == k && corner.at == at)
                    .map(|(_, corner)| *corner)
                    .collect();
                let operator = &context.patch.operators[k];
                checked.twice += usize::from(own.len() > 1);
                let levels = mirrors[k].levels((from, at), &own, sounds[k], (operator, configuration));
                for corner in &own {
                    if let Some([before, after]) = corner.sounds {
                        sounds[k] = Some(after);
                        if before != after {
                            crossed = Some(usize::from(!mirrors[k].offset.moving(at)));
                        }
                    }
                }
                let probe = voice.probe(k, to, context).expect("a probe");
                let f = frequency(operator.ratio / RATE, probe.pitch);
                ([[values[k].0, f, 0.0]; 2], levels)
            })
            .collect();
        let algorithm = rig.patch.plan.carriers().len();
        let algorithm = if algorithm == 6 { 32 } else { 1 };
        let [(before, low), (after, high)] = composed(algorithm, &inputs);
        let expected: [f64; 3] = core::array::from_fn(|part| after[part] - before[part]);
        let got = nearest(&found, at);
        if expected.iter().all(|&part| part == 0.0) {
            assert!(got.is_none(), "{name} at {at:?}: a jump where none is");
            continue;
        }
        let &(_, jump) = got.unwrap_or_else(|| panic!("{name}: no jump at {at:?}, {expected:?}"));
        let bounds = core::array::from_fn(|part| 16.0 * U * (low[part] + high[part]));
        let what = format!("{name} at {at:?}");
        checked.worst = checked.worst.at_least(jump_within(jump, expected, bounds, &what));
        matched += 1;
        match crossed {
            Some(still) => checked.crossings[still] += 1,
            None if ends.contains(&at) => checked.ends += 1,
            None => checked.others += 1,
        }
    }
    assert_eq!(matched, found.len(), "{name} after {from:?}: {found:?} at {instants:?}");
}

#[test]
fn a_voice_s_jumps_while_changes_ramp_its_offsets_follow_the_laws_that_it_composes() {
    // Every jump that a voice finds inside its samples while new patches ramp
    // its operators' offsets under envelopes that move and hold (MATH §4.7,
    // §10.10): at the crossings of the end level, falling and rising, while a
    // ramp moves the offset and while none does, at the ramps' ends, at the
    // envelopes' own corners under a ramp, and at the instants of operators that
    // one change silences together, a rounding apart; against the laws that it
    // composes from each operator's state on either side, and none elsewhere.
    let mut checked = Checked::default();
    let scenarios = [moving_scenarios(), rounding_scenarios(), silenced_scenarios()];
    for scenario in scenarios.into_iter().flatten() {
        let changes = [
            ("param.level_glide_s", Value::Number(scenario.glide / RATE)),
            ("eg.end_db", Value::Number(scenario.decibels)),
        ];
        let mut rig = Rig::new(&changes, &scenario.patches[0]);
        rig.configuration.reach = REACH;
        let glide = rig.configuration.level_glide_s * RATE;
        let patches: Vec<CompiledPatch> = scenario
            .patches
            .iter()
            .map(|patch| CompiledPatch::new(patch, &Function::initial(), &rig.configuration))
            .collect();
        let context = |index: usize| Context {
            patch: &patches[index],
            ..rig.context()
        };
        let end = end_level(rig.configuration.end_db);
        let mut voice = rig.voice();
        let mut keys = Keys::new(16).expect("memory");
        keys.hold(60.0);
        let (mut current, mut mirrors) = (0, Vec::<Shifted>::new());
        for n in 1..=scenario.samples {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            voice.advance(from, &context(current));
            if !mirrors.is_empty() {
                let own = (&rig, &context(current), scenario.name);
                checked_changes(&mut voice, &mirrors, from, own, &mut checked);
            }
            for (k, mirror) in mirrors.iter_mut().enumerate() {
                let (parameters, offset) = (&patches[current].operators[k].envelope, mirror.offset);
                let there = |at| offset.at(at).unwrap_or(0.0);
                mirror
                    .envelope
                    .run(from, &keys, parameters, &rig.configuration.envelope, there, |_| {});
            }
            for &(_, act) in scenario.acts.iter().filter(|(sample, _)| *sample == n) {
                let settings = &rig.configuration.envelope;
                if let Change::Patch(next) = act {
                    voice.change(at, &context(current), &context(next));
                    for (k, mirror) in mirrors.iter_mut().enumerate() {
                        let offsets = [current, next].map(|index| offset_of(&patches[index].operators[k], 60.0, 100.0));
                        if offsets[0].map(f64::to_bits) != offsets[1].map(f64::to_bits) {
                            let envelope = mirror.envelope;
                            let level = |offset| envelope.level(at, offset);
                            mirror.offset.change(at, offsets[1], level, (end, glide));
                        }
                    }
                    current = next;
                    continue;
                }
                key_mirrors(&mut mirrors, act, at, (&patches[current].operators, settings));
                let act = if matches!(act, Change::On) {
                    Act::On(60.0)
                } else {
                    Act::Off
                };
                act_on(&mut voice, act, at, n, &context(current));
            }
            voice.output(at, &context(current));
        }
    }
    let Checked {
        crossings,
        twice,
        ends,
        others,
        worst,
    } = checked;
    println!(
        "{} jumps at crossings of the end level under a ramp, {} at others, {ends} at ramps' ends and {others} \
         elsewhere, {twice} at two corners at once, the worst difference {worst:.3} of its bound",
        crossings[0], crossings[1]
    );
    assert!(
        crossings[0] > 6 && crossings[1] > 3 && twice > 0 && ends > 10 && others > 8,
        "crossings {crossings:?}, {twice} twice, {ends} ends, {others} others"
    );
}

/// A voice's output at so many samples into the last sample that it ran, its
/// operators' θ and g there ([`Voice::within`]) through its patch's graph.
fn output_within(voice: &mut Voice, samples: f64, context: &Context<'_>) -> f64 {
    let mut values = [(0.0, 0.0); 6];
    voice.within(samples, &mut values, context);
    let mut jets = [Jet::ZERO; 6];
    let still = |k: usize| Some((Jet::constant(values[k].0), Jet::constant(values[k].1)));
    jets_of(&context.patch.plan, still, f64::MAX, &mut jets)
        .expect("no feedback")
        .value
}

#[test]
fn the_jumps_where_a_change_silences_operators_add_up_to_the_output_s_move() {
    // Six operators that hold, under every algorithm in turn, some of them
    // silenced by one change and brought back by another (MATH §4.7): their T
    // lie at the end level but for roundings at the ends of the ramps to
    // silence and at the change that brings them back, so that each falls
    // silent there or at a crossing a rounding before, and sounds from there or
    // from one a rounding after (§10.10). The jumps found within 10⁻⁷ samples of
    // there add up to the output's move from 10⁻⁷ samples before to 10⁻⁷ after,
    // but for what it moves meanwhile, modulators' and carriers' jumps apart
    // together, none twice and none lost.
    let mut random = Random(0x7375_6d73);
    let (mut unit, mut worst) = (|| random.unit() + random.unit() / 16_777_216.0, 0.0_f64);
    let mut counts = [[0, 0]; 2];
    let near = 1e-7;
    for case in 0..192_u8 {
        let levels = core::array::from_fn(|_| 80.0 + 19.0 * unit());
        let mut lasting = patch(1 + case % 32, levels, true);
        for operator in &mut lasting.voice.operators {
            let level = value(85.0 + 14.0 * unit());
            operator.envelope.rates = [value(99.0); 4];
            operator.envelope.levels = [level, level, level, value(0.0)];
        }
        let silenced: [bool; 6] = core::array::from_fn(|k| unit() < 0.7 || k == usize::from(case % 6));
        let quiet = leveled(
            &lasting,
            core::array::from_fn(|k| if silenced[k] { 0.0 } else { levels[k] }),
        );
        let glide = 20.0 + 50.0 * unit();
        let glide = if case % 2 == 0 { glide.ceil() } else { glide };
        let changes = [
            ("param.level_glide_s", Value::Number(glide / RATE)),
            ("eg.end_db", Value::Number(-60.0 + 18.0 * unit())),
        ];
        let mut rig = Rig::new(&changes, &lasting);
        rig.configuration.reach = REACH;
        let quiet = CompiledPatch::new(&quiet, &Function::initial(), &rig.configuration);
        let contexts = [
            rig.context(),
            Context {
                patch: &quiet,
                ..rig.context()
            },
        ];
        let mut voice = rig.voice();
        // Silenced at 200, silent from the ramps' end on, and back at 300.
        let end = Instant::at(200)
            .after(rig.configuration.level_glide_s * RATE)
            .expect("an instant");
        let (mut current, mut sum) = (0, None);
        for n in 1..=310_u64 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            voice.advance(from, &contexts[current]);
            let close = |edge: Instant, voice: &Voice| {
                let jumps = voice.found().iter();
                let there = jumps.filter(|(at, _)| at.samples_since(edge).abs() <= near);
                there.fold((0.0, 0), |(sum, count), (_, jump)| (sum + jump.value, count + 1))
            };
            let mut check = |got: f64, before: f64, after: f64, crossings: usize, rising: usize| {
                let error = (got - (after - before)).abs();
                assert!(
                    error <= 2e-5,
                    "case {case}: jumps of {got:e} against {:e}",
                    after - before
                );
                worst = worst.at_least(error);
                counts[rising][usize::from(crossings > 1)] += 1;
            };
            if from < end && end <= at {
                let into = end.samples_since(from);
                let before = output_within(&mut voice, into - near, &contexts[1]);
                let (got, count) = close(end, &voice);
                // At a sample's instant, the output's move ends in the next.
                let after = if into + near <= 1.0 {
                    output_within(&mut voice, into + near, &contexts[1])
                } else {
                    output_within(&mut voice, 1.0, &contexts[1])
                };
                check(got, before, after, count, 0);
            }
            if let Some((jump, before)) = sum.take() {
                let (got, count) = close(from, &voice);
                let after = output_within(&mut voice, near, &contexts[0]);
                check(jump + got, before, after, count + 1, 1);
            }
            match n {
                10 => act_on(&mut voice, Act::On(60.0), at, n, &contexts[0]),
                200 => {
                    voice.change(at, &contexts[0], &contexts[1]);
                    current = 1;
                }
                300 => {
                    let before = output_within(&mut voice, 1.0, &contexts[1]);
                    let jets = voice.jets(at, &contexts[1]).expect("jets").value;
                    voice.change(at, &contexts[1], &contexts[0]);
                    current = 0;
                    let jump = voice.jets(at, &contexts[0]).expect("jets").value - jets;
                    sum = Some((jump, before));
                }
                _ => {}
            }
            voice.output(at, &contexts[current]);
        }
    }
    assert!(
        counts[0][1] > 20 && counts[1][1] > 20,
        "ends and starts at one instant and at several: {counts:?}"
    );
    println!(
        "ends of the ramps to silence at one instant and at several: {:?}; starts of the ramps from it at the change \
         alone and after it too: {:?}; the output's move within {worst:.1e} of the jumps' sum",
        counts[0], counts[1]
    );
}

#[test]
fn an_engine_adds_the_residuals_where_its_operators_cross_the_end_level() {
    // Two carriers under an end level that their attacks, their segments and
    // their releases cross inside samples (MATH §4.6, §10.10), while their
    // offsets hold still and while new patches ramp them (§4.7), one through
    // the attack, one that silences the first and one that brings it back: the
    // engine's output the one at reach 0 with the residuals of its voices'
    // jumps added, those at the crossings among them.
    let mut crossed = fast(patch(32, [99.0, 90.0, 0.0, 0.0, 0.0, 0.0], true));
    crossed.voice.operators[0].envelope.levels = [value(99.0), value(40.0), value(70.0), value(0.0)];
    let others = [[70.0, 95.0], [0.0, 95.0], [99.0, 60.0]].map(|[first, second]| {
        let mut other = crossed.clone();
        other.voice.operators[0].output_level = value(first);
        other.voice.operators[1].output_level = value(second);
        other
    });
    let changes = [
        ("eg.end_db", Value::Number(decibels_at(3000.0))),
        ("param.level_glide_s", Value::Number(150.37 / RATE)),
    ];
    let change = |index| Kind::Patch { part: 0, index };
    let still = [(5, on(60, 100.0)), (900, off(60)), (1000, on(64, 90.0))];
    let ramped = [
        (5, on(60, 100.0)),
        (60, change(0)),
        (500, change(1)),
        (600, change(2)),
        (900, off(60)),
        (1000, on(64, 90.0)),
        (1030, change(0)),
    ];
    let counts = [&still[..], &ramped[..]].map(|events| {
        let jumps = assert_corrected_in(&crossed, events, (&changes, &others), 2000);
        jumps.iter().filter(|(at, _)| at.fraction() > 0.0).count()
    });
    assert!(counts[0] > 4 && counts[1] > 8, "{counts:?} jumps inside samples");
}

#[test]
fn an_engine_adds_the_residuals_of_the_changes_that_ramp_the_offsets() {
    // A part's new patches that change a carrier's output level while its
    // envelopes move (MATH §4.7): the jumps of the changes, where each ramp of
    // an offset starts, a ramp to silence and one from it among them, and
    // those where the ramps end inside samples, but the ramp to silence's,
    // which ends at the end level of −200 dB, below which its envelope has
    // fallen since the change.
    let lone = fast(patch(32, [99.0, 90.0, 0.0, 0.0, 0.0, 0.0], true));
    let others = [80.0, 0.0, 99.0].map(|level| {
        let mut other = lone.clone();
        other.voice.operators[0].output_level = value(level);
        other
    });
    let glide = 100.37;
    let changes = [("param.level_glide_s", Value::Number(glide / RATE))];
    let change = |index| Kind::Patch { part: 0, index };
    // 99, then 80, silent and 99 again: each change takes the part's patch from
    // its slot and leaves the one that it played there.
    let events = [
        (5, on(60, 100.0)),
        (300, change(0)),
        (500, change(1)),
        (700, change(2)),
        (1200, off(60)),
    ];
    let jumps = assert_corrected_in(&lone, &events, (&changes, &others), 2000);
    for start in [300_u64, 500, 700] {
        assert!(
            jumps
                .iter()
                .any(|&(at, jump)| at == Instant::at(start) && jump != Jet::ZERO),
            "no jump where the change at {start} starts its ramp"
        );
        if start == 500 {
            continue;
        }
        let end = f64::from(u32::try_from(start).expect("short")) + glide;
        assert!(
            jumps.iter().any(|&(at, _)| (elapsed(at) - end).abs() <= 1e-9),
            "no jump where the ramp from {start} ends"
        );
    }
}

/// The output of an engine over so many samples, one sample a block, and the
/// jumps of its voices at their instants, in the order in which the engine
/// adds their residuals: at each sample those that each voice finds inside the
/// sample that ends there, slot by slot ([`Voice::found`]), then those of the
/// events there, each voice's jets just after them in its part's context then
/// less those just before in its context before them.
fn rendered(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    samples: u64,
) -> (Vec<f64>, Vec<(Instant, Jet)>) {
    let (mut out, mut jumps) = (Vec::new(), Vec::new());
    for n in 0..samples {
        let here: Vec<Event> = events
            .iter()
            .filter(|(at, _)| *at == n)
            .map(|&(_, kind)| Event { offset: 0, kind })
            .collect();
        // Each voice that has had a note taken over the sample, and its jets at
        // its end before the events there, in its slot's context before them.
        let at = Instant::at(n);
        let before: Vec<Option<(Voice, Option<Jet>)>> = (0..16)
            .map(|slot| {
                let context = engine.context_of(0, slot)?;
                let voice = engine.voice(0, slot)?;
                voice.heard(at, &context)?;
                let mut voice = voice.clone();
                if let Some(from) = n.checked_sub(1) {
                    voice.advance(Instant::at(from), &context);
                }
                let jets = voice.jets(at, &context);
                Some((voice, jets))
            })
            .collect();
        let mut left = [0.0];
        let mut right = [0.0];
        engine.render(&here, patches, &mut [&mut left, &mut right]);
        out.push(left[0]);
        for (voice, _) in before.iter().flatten() {
            jumps.extend_from_slice(voice.found());
        }
        if here.is_empty() {
            continue;
        }
        for (slot, voice) in before.into_iter().enumerate() {
            let (Some(after), Some(context)) = (engine.voice(0, slot), engine.context_of(0, slot)) else {
                continue;
            };
            // One that had no note before them gave 0.
            let before = voice.map_or(Jet::ZERO, |(_, jets)| jets.expect("jets"));
            let mut after = after.clone();
            let jump = after.jets(at, &context).expect("jets") - before;
            if jump != Jet::ZERO {
                jumps.push((at, jump));
            }
        }
    }
    (out, jumps)
}

/// A note's key-on on channel 0.
fn on(number: u8, velocity: f64) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: key(number),
        velocity,
        id: None,
    }
}

/// A note's key-off on channel 0.
fn off(number: u8) -> Kind {
    Kind::NoteOff {
        notes: Notes::on(0, key(number)),
    }
}

/// Asserts that an engine at a reach R of 16 under no kernel gives the output
/// at R = 0 with the residuals of its voices' jumps added, R samples late, within
/// the bound of two such outputs, to the samples within R of each jump, the window
/// being 0 at R (MATH §10.10), those before the render's first among them, which the
/// output's first R samples take; and that at R = 0 its voices find no jump inside a
/// sample; the jumps.
fn assert_corrected(patch: &Patch, events: &[(u64, Kind)], samples: u64) -> Vec<(Instant, Jet)> {
    assert_corrected_in(patch, events, (&[], &[]), samples)
}

/// [`assert_corrected`] in settings changed so, the part's other patches,
/// which a [`Kind::Patch`] gives it, given.
fn assert_corrected_in(
    patch: &Patch,
    events: &[(u64, Kind)],
    (changes, others): (&[(&str, Value)], &[Patch]),
    samples: u64,
) -> Vec<(Instant, Jet)> {
    let (mut unreaching, mut patches) = engine_in(0, patch, changes, others);
    let (plain, unreached) = rendered(&mut unreaching, (events, &mut patches), samples);
    assert!(
        unreached.iter().all(|(at, _)| at.fraction() == 0.0),
        "no jump found inside a sample at R = 0"
    );
    let (mut reached, mut patches) = engine_in(REACH, patch, changes, others);
    assert_eq!(reached.latency(), 16);
    let (corrected, jumps) = rendered(&mut reached, (events, &mut patches), samples);
    // Each at the sample of the output that takes it, R after its own.
    let mut residuals = vec![0.0; usize::try_from(samples).expect("short")];
    let mut entries = [[0.0; 3]; 2 * REACH];
    for &(at, jump) in &jumps {
        corrections(at.fraction(), &mut entries);
        let within = if at.fraction() > 0.0 { REACH } else { REACH - 1 };
        for (j, entry) in entries.iter().enumerate().take(REACH + within) {
            let taken = usize::try_from(at.sample()).expect("short") + 1 + j;
            // Those past the render's end are not in it.
            let Some(slot) = residuals.get_mut(taken) else {
                continue;
            };
            let residual = jump
                .value
                .mul_add(entry[0], jump.slope.mul_add(entry[1], jump.curvature * entry[2]));
            *slot += residual;
        }
    }
    let gain = rig_gain();
    for (n, (&value, &residual)) in corrected.iter().zip(&residuals).enumerate() {
        let played = n.checked_sub(REACH).map_or(0.0, |n| plain[n] / gain);
        assert!((value - gain * (played + residual)).abs() <= VALUE, "at {n}");
    }
    assert!(
        residuals.iter().any(|&residual| residual != 0.0),
        "the discontinuities leave residuals"
    );
    jumps
}

#[test]
fn an_engine_adds_the_residuals_of_its_discontinuities() {
    let patch = fast(patch(1, [99.0, 80.0, 99.0, 75.0, 70.0, 65.0], true));
    let events = [
        (5, on(60, 100.0)),
        (700, on(67, 80.0)),
        (1200, off(60)),
        (1207, off(67)),
    ];
    let jumps = assert_corrected(&patch, &events, 2000);
    let inside = jumps.iter().filter(|(at, _)| at.fraction() > 0.0).count();
    assert_eq!(jumps.len() - inside, 4, "{jumps:?}");
    assert!(inside > 10, "{inside} jumps inside samples");
    println!("{} jumps, {inside} of them inside samples", jumps.len());
}

#[test]
fn an_engine_adds_the_residuals_of_the_events_that_move_the_pitch() {
    // A triangle LFO in the pitch, whose sync restarts the part's LFO at a
    // key-on under the voice that sounds already; the bend, the modulation
    // wheel assigned to the pitch and the master tune, which move every
    // voice's pitch; and a note's own pitch, its own position of the wheel and
    // its volume, which move one: with the scaling key the key, and with it
    // moving with the pitch, OP1's offset with it, under `scaling.key = pitch`.
    let mut patch = fast(patch(1, [99.0, 80.0, 99.0, 75.0, 70.0, 65.0], true));
    patch.voice.lfo.wave = Wave::Triangle;
    patch.voice.lfo.speed = value(60.0);
    patch.voice.lfo.pitch_depth = value(70.0);
    patch.voice.lfo.sync = true;
    patch.voice.pitch_sensitivity = value(6.0);
    let events = [
        (5, on(60, 100.0)),
        (700, on(67, 80.0)),
        (
            900,
            Kind::Bend {
                to: To::Channel(0),
                position: 0.3,
            },
        ),
        (
            1000,
            Kind::Controller {
                to: To::Channel(0),
                controller: Controller::Wheel,
                position: 0.1,
            },
        ),
        (1100, Kind::MasterTune { cents: 30.0 }),
        (
            1150,
            Kind::PerNote {
                notes: Notes::on(0, key(67)),
                keys: 0.5,
            },
        ),
        (
            1160,
            Kind::NoteController {
                notes: Notes::on(0, key(67)),
                controller: Controller::Wheel,
                position: 0.1,
            },
        ),
        (
            1170,
            Kind::Volume {
                notes: Notes::on(0, key(60)),
                volume: 0.7,
            },
        ),
        (1200, off(60)),
        (1207, off(67)),
    ];
    let moving = ("scaling.key", Value::Choice(2));
    for (patch, changes) in [(patch.clone(), vec![]), (scaled_by_key(&patch), vec![moving])] {
        let jumps = assert_corrected_in(&patch, &events, (&changes, &[]), 2000);
        let at = |sample: u64| {
            jumps
                .iter()
                .filter(|(at, _)| at.fraction() == 0.0 && at.sample() == sample)
                .count()
        };
        let counts = [700, 900, 1000, 1100, 1150, 1160, 1170].map(at);
        assert_eq!(
            counts,
            [2, 2, 2, 2, 1, 1, 1],
            "the voices that each event moves, {changes:?}"
        );
    }
}

/// `output.gain` at its default, 1/2, which scales exactly.
fn rig_gain() -> f64 {
    Configuration::new(&settings(&[]), RATE)
        .expect("a configuration")
        .output_gain
}

#[test]
fn the_latency_takes_the_reach() {
    for (oversampling, filter, reach, delay) in [(1, 0, 16, 16), (1, 0, 5, 5), (2, 0, 16, 16), (2, 0, 15, 16)] {
        let mut configuration = Configuration::new(
            &settings(&[
                ("engine.oversampling", Value::Integer(oversampling)),
                ("resample.filter", Value::Choice(filter)),
            ]),
            RATE,
        )
        .expect("a configuration");
        configuration.reach = reach;
        let engine = Engine::prepared(configuration, &[]).expect("an engine");
        assert_eq!(engine.design().delay(), delay, "M = {oversampling}, R = {reach}");
    }
}

#[test]
fn an_engine_adds_the_residuals_where_its_rates_key_moves() {
    // Two carriers whose rates' key their pitch envelope moves under the default
    // `scaling.rate_key = frequency` (MATH §2.6, §10.10), through ρ's corners and
    // its own, while their segments move: the engine's output the one at reach 0
    // with the residuals of its voices' jumps added, those inside samples over
    // which the key moves among them.
    let mut driven = fast(patch(32, [99.0, 90.0, 0.0, 0.0, 0.0, 0.0], true));
    for operator in &mut driven.voice.operators {
        operator.rate_scaling = value(9.0);
        operator.envelope.levels = [value(99.0), value(45.0), value(70.0), value(0.0)];
    }
    driven.voice.pitch_envelope.rates = [value(16_000.0), value(9000.0), value(30_000.0), value(12_000.0)];
    driven.voice.pitch_envelope.levels = [value(91.0), value(12.5), value(50.0), value(50.0)];
    let mut still = driven.clone();
    still.voice.pitch_envelope.levels = [value(50.0); 4];
    let events = [
        (5, on(60, 100.0)),
        (400, on(67, 90.0)),
        (700, off(60)),
        (900, off(67)),
        (1000, on(64, 100.0)),
    ];
    let counts = [&driven, &still].map(|patch| {
        let jumps = assert_corrected(patch, &events, 1500);
        jumps.iter().filter(|(at, _)| at.fraction() > 0.0).count()
    });
    assert!(
        counts[0] > 2 * counts[1] && counts[1] > 0,
        "{counts:?} jumps inside samples, the key moving and still"
    );
}

#[test]
fn an_engine_adds_the_residuals_where_its_offsets_move_with_its_pitch() {
    // Two carriers whose levels their keys scale, one of them about silence, under
    // `scaling.key = pitch` (MATH §2.6, §3.2, §10.10), a triangle LFO taking the
    // scaling key through the corners of their offsets' laws and the second
    // through the end level: the engine's output the one at reach 0 with the
    // residuals of its voices' jumps added, more of them than where the scaling
    // key is the key.
    let mut patch = fast(patch(32, [99.0, 90.0, 0.0, 0.0, 0.0, 0.0], true));
    patch.voice.lfo.wave = Wave::Triangle;
    patch.voice.lfo.speed = value(80.0);
    patch.voice.lfo.pitch_depth = value(90.0);
    patch.voice.pitch_sensitivity = value(7.0);
    let mut patch = scaled_by_key(&patch);
    let second = &mut patch.voice.operators[1];
    // λ 20 at its break point and below 0 from nine keys above.
    second.output_level = value(5.0);
    second.break_point = value(39.0);
    second.right_depth = value(99.0);
    second.right_curve = Curve::NegativeLinear;
    let events = [(5, on(60, 100.0)), (400, on(67, 90.0)), (900, off(60)), (2000, off(67))];
    let counts = [2, 0].map(|key| {
        let changes = [("scaling.key", Value::Choice(key))];
        let jumps = assert_corrected_in(&patch, &events, (&changes, &[]), 3000);
        let inside = jumps.iter().filter(|(at, _)| at.fraction() > 0.0);
        let leaps = inside.clone().filter(|(_, jump)| jump.value != 0.0).count();
        [inside.count(), leaps]
    });
    assert!(
        counts[0][0] > counts[1][0] + 20 && counts[0][1] > counts[1][1],
        "{counts:?} jumps inside samples and of the output's value, the scaling key moving and still"
    );
}

#[test]
fn a_voice_finds_none_of_the_corners_of_an_envelope_past_its_budget() {
    // A glide that takes the rates' key over some 50 keys within a sample, whose
    // envelope's progress outruns a budget of 8 pieces and takes the rule on
    // equal parts (MATH §4.7, §10.10): the voice finds none of the envelope's
    // corners there, those that its search came to before the budget ran out
    // among them, and with the default budget it finds them all.
    let mut patch = patch(32, one(99.0), true);
    let operator = &mut patch.voice.operators[0];
    operator.rate_scaling = value(7.0);
    operator.envelope.rates = [value(300.0), value(300.0), value(60.0), value(150.0)];
    operator.envelope.levels = [value(99.0), value(98.0), value(50.0), value(0.0)];
    let counts = [8, 256].map(|pieces| {
        let mut rig = Rig::new(&[("osc.max_pieces", Value::Integer(pieces))], &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        let note = Note {
            key: 100.0,
            velocity: 100.0,
            per_note: 0.0,
        };
        let glide = Portamento::Glide(Glide::new(Instant::at(0), -80.0, 12_000.0, Unit::Keys, RATE));
        voice.key_on(Instant::at(0), note, glide, 0, &context);
        voice.advance(Instant::at(0), &context);
        voice.found().len()
    });
    assert!(counts[0] == 0 && counts[1] > 10, "{counts:?} jumps");
}

#[test]
fn a_ramp_of_an_offset_moves_it_beside_what_its_scaling_key_moves() {
    // One carrier whose envelope holds still, its offset moved by a sine LFO under
    // `scaling.key = pitch`, given another level scaling and then one that leaves
    // it silent at its key then, each ramped over 96.37 samples (MATH §4.7,
    // §10.10): its T moves by the new law in its key and the ramp's difference
    // over the glide while it ramps, and by the ramp alone, down to the end level,
    // where it falls silent, though its key comes to where the law sounds again
    // before the ramp's end. Each part of its output's jet lies within 64u of the
    // magnitudes of its terms, T's roundings among them.
    let glide = 96.37;
    let first = scaled_by_key(&held(Wave::Sine, 150.0, 0.0));
    let mut second = first.clone();
    second.voice.operators[0].output_level = value(40.0);
    second.voice.operators[0].break_point = value(9.0);
    second.voice.operators[0].right_depth = value(60.0);
    // Silent below key 51.875: λ = 1 from key 52 to 54 and −7 from 49 to 51.
    let mut silent = first.clone();
    silent.voice.operators[0].output_level = value(60.0);
    silent.voice.operators[0].break_point = value(69.0);
    silent.voice.operators[0].left_depth = value(99.0);
    silent.voice.operators[0].left_curve = Curve::NegativeLinear;
    let changes = [
        ("scaling.key", Value::Choice(2)),
        ("param.level_glide_s", Value::Number(glide / RATE)),
    ];
    let rigs = [&first, &second, &silent].map(|patch| Rig::new(&changes, patch));
    let mut voice = rigs[0].voice();
    act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &rigs[0].context());
    let (mut current, mut ramp) = (0, Jet::ZERO);
    let (mut checked, mut moved, mut sounding, mut worst) = (0, 0, 0, 0.0_f64);
    for n in 1..=2300_u64 {
        let (from, at) = (Instant::at(n - 1), Instant::at(n));
        voice.advance(from, &rigs[current].context());
        if n == 1000 || n == 2000 {
            let (old, new) = (&rigs[current], &rigs[current + 1]);
            let before = scaled_offset(old, &voice, at).expect("an offset");
            let level = voice
                .probe(0, at, &old.context())
                .and_then(|probe| probe.level)
                .expect("a level");
            // The ramp's difference, from the old offset to the new or to the one
            // at which T lies at the end level.
            let after = scaled_offset(new, &voice, at);
            assert_eq!(after.is_none(), current == 1, "at {n}");
            let difference = after.map_or(end_level(old.configuration.end_db) - level, |after| {
                after.value - before.value
            });
            ramp = Jet::line(difference, difference / glide);
            voice.change(at, &old.context(), &new.context());
            current += 1;
        }
        let context = rigs[current].context();
        let since = match current {
            0 => f64::INFINITY,
            1 => at.samples_since(Instant::at(1000)),
            _ => at.samples_since(Instant::at(2000)),
        };
        let probe = voice.probe(0, at, &context).expect("a note");
        let moving = voice.moving(at, &context).expect("a pitch");
        if since < glide {
            let law = scaled_offset(&rigs[current], &voice, at);
            if current == 1 {
                moved += usize::from(law.is_some_and(|law| law.slope != 0.0 && law.curvature != 0.0));
            } else {
                sounding += usize::from(law.is_some());
            }
            // A ramp to silence goes its own way whatever the law says.
            let law = law.filter(|_| current == 1);
            let level = Jet {
                value: probe.level.expect("a level"),
                slope: law.map_or(0.0, |law| law.slope) + ramp.slope,
                curvature: law.map_or(0.0, |law| law.curvature),
            };
            let f = frequency(rigs[current].patch.operators[0].ratio / RATE, probe.pitch);
            let theta = [probe.phase, f, f * LN_2 * moving.slope];
            let mut inputs = vec![([[0.0; 3]; 2], [None, None]); 6];
            inputs[0] = ([theta; 2], [Some(level); 2]);
            let [_, (expected, magnitude)] = composed(32, &inputs);
            let got = parts(voice.jets(at, &context).expect("jets"));
            for part in 0..3 {
                let (error, bound) = ((got[part] - expected[part]).abs(), 64.0 * U * magnitude[part]);
                assert!(
                    error <= bound,
                    "part {part} at {n}: {:e} against {:e}, {error:e} > {bound:e}",
                    got[part],
                    expected[part]
                );
                worst = worst.at_least(error / bound);
            }
            checked += 1;
        }
        voice.output(at, &context);
    }
    assert_eq!(checked, 2 * 97, "the samples under a ramp");
    assert!(
        moved > 20 && sounding > 0,
        "{moved} at which the law moves, {sounding} at which the silent one sounds"
    );
    println!(
        "{checked} samples under a ramp, {moved} of them where its law moves too and {sounding} where a ramp to \
         silence passes it by, the worst difference {worst:.3} of its bound"
    );
}

#[test]
fn a_voice_finds_the_corners_of_all_its_operators_however_many_a_sample() {
    // Six carriers alike, whose releases fall while the pitch envelope takes
    // their rates' key down by 96 keys within a sample, through some sixty
    // corners of ρ, more in all than the corners of their segments that a
    // sample may hold (MATH §4.7, §10.10): the voice finds each operator's, so
    // that its jumps are six times those of one of the carriers alone, within
    // the roundings of their sums.
    let jumps = [one(99.0), [99.0; 6]].map(|levels| {
        let mut patch = patch(32, levels, true);
        for operator in &mut patch.voice.operators {
            operator.coarse = value(1.0);
            operator.fine = value(0.0);
            operator.rate_scaling = value(7.0);
            operator.envelope.rates = [value(99.0), value(99.0), value(99.0), value(60.0)];
            operator.envelope.levels = [value(99.0), value(99.0), value(99.0), value(0.0)];
        }
        // From four octaves above to nearly four below at 100 keys a sample.
        patch.voice.pitch_envelope.rates = [value(pitch_rate(100.0, RATE)); 4];
        patch.voice.pitch_envelope.levels = [value(99.0), value(99.0), value(99.0), value(1.0)];
        let mut rig = Rig::new(&[], &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &context);
        for n in 1..=1000 {
            voice.advance(Instant::at(n - 1), &context);
        }
        act_on(&mut voice, Act::Off, Instant::at(1000), 1000, &context);
        voice.advance(Instant::at(1000), &context);
        voice.found().to_vec()
    });
    let [alone, together] = &jumps;
    assert!(alone.len() > 45, "{} jumps of one carrier", alone.len());
    assert_eq!(alone.len(), together.len());
    for (&(at, one), &(there, six)) in alone.iter().zip(together) {
        assert!(at.samples_since(there).abs() <= 1e-9, "{at:?} against {there:?}");
        for (one, six) in [(one.slope, six.slope), (one.curvature, six.curvature)] {
            let error = (six - 6.0 * one).abs();
            assert!(error <= 1e-12 * six.abs(), "at {at:?}: {six} for six times {one}");
        }
    }
}

/// A patch whose carriers' levels their keys lower to silence nine keys above key
/// 60, their pitches moved by a triangle LFO about an octave either way in some 600
/// samples (MATH §3.2), and the settings under which their scaling keys move so.
fn silenced(levels: [f64; 6]) -> (Patch, [(&'static str, Value); 1]) {
    let mut patch = held(Wave::Triangle, 100.0, 0.0);
    let first = patch.voice.operators[0].envelope;
    for (operator, level) in patch.voice.operators.iter_mut().zip(levels) {
        operator.output_level = value(level);
        operator.coarse = value(1.0);
        operator.fine = value(0.0);
        operator.envelope = first;
        operator.break_point = value(39.0);
        operator.right_depth = value(99.0);
        operator.right_curve = Curve::NegativeLinear;
    }
    (patch, [("scaling.key", Value::Choice(2))])
}

#[test]
fn a_voice_finds_each_of_its_operators_that_fall_silent_together() {
    // Six carriers alike, whose offsets the LFO takes down to silence and back at
    // one instant each time under `scaling.key = pitch` (MATH §3.2, §4.6, §10.10):
    // each falls silent and sounds again once, so that the jumps of their output
    // are six times those of one of them alone, however their crossings round.
    let found = [one(5.0), [5.0; 6]].map(|levels| {
        let (patch, changes) = silenced(levels);
        let mut rig = Rig::new(&changes, &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &context);
        let mut found = Vec::new();
        for n in 1..=4000 {
            voice.advance(Instant::at(n - 1), &context);
            found.extend_from_slice(voice.found());
        }
        found
    });
    let [alone, together] = &found;
    let leaps = alone.iter().filter(|(_, jump)| jump.value != 0.0).count();
    assert!(leaps > 8, "{leaps} jumps of the value of one carrier");
    let mut rest = together.iter().peekable();
    for &(at, jump) in alone {
        let mut sums = [0.0; 3];
        while let Some((_, other)) = rest.next_if(|(there, _)| there.samples_since(at) < 1e-9) {
            for (sum, part) in sums.iter_mut().zip(parts(*other)) {
                *sum += part;
            }
        }
        for (sum, part) in sums.into_iter().zip(parts(jump)) {
            let error = (sum - 6.0 * part).abs();
            assert!(
                error <= 1e-9 * part.abs() + 1e-15,
                "at {at:?}: {sum} for six times {part}"
            );
        }
    }
    assert!(rest.next().is_none(), "jumps that one carrier alone has not");
}

#[test]
fn a_voice_finds_the_jump_of_a_saw_that_silences_it_at_a_sample_s_end() {
    // A carrier that its key silences nine keys up, under saws that wrap at every
    // 64th sample's instant, down to where it sounds and from there to where it is
    // silent, and the other way round: its key moves through the sample that ends
    // there and jumps at its end (MATH §3.2, §10.10), up to which it sounds, or from
    // which.
    for wave in [Wave::SawDown, Wave::SawUp] {
        let (mut patch, changes) = silenced(one(5.0));
        patch.voice.lfo.wave = wave;
        patch.voice.lfo.speed = value(speed_turning(1.0 / 64.0));
        let mut rig = Rig::new(&changes, &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &context);
        let mut wraps = 0;
        for n in 1..=8000 {
            let from = Instant::at(n - 1);
            voice.advance(from, &context);
            if !still(voice.stage(0)) {
                continue;
            }
            for wrap in voice.pitch_discontinuities().to_vec() {
                let (kind, _) = checked_jump(&rig, &mut voice, from, wrap, 60.0, "a saw that silences");
                assert_eq!(kind, 1, "{wrap:?}");
                wraps += usize::from(wrap.1.samples >= 1.0);
            }
        }
        assert!(wraps > 50, "{wraps} wraps at samples' ends");
    }
}

#[test]
fn a_ramp_to_silence_gives_way_where_its_law_sounds_again() {
    // A change that silences an operator at its scaling key there, under
    // `scaling.key = pitch`, whose pitch envelope then takes that key to where the
    // new law sounds, and rests there before the ramp ends (MATH §4.7, §10.10): its
    // offset goes along the ramp alone to the end level, and from the ramp's end,
    // inside a sample over which its key holds still, by the law, so that its
    // output jumps there from the end level's to the law's, or to 0 where the law's
    // level lies below the end level, one 30 dB below full scale.
    for (end_db, sounds) in [(-200.0, true), (-30.0, false)] {
        let glide = 400.3;
        let (mut first, mut changes) = (held(Wave::Triangle, 0.0, 0.0), vec![("scaling.key", Value::Choice(2))]);
        changes.push(("param.level_glide_s", Value::Number(glide / RATE)));
        changes.push(("eg.end_db", Value::Number(end_db)));
        first.voice.lfo.pitch_depth = value(0.0);
        // Nine keys up in 300 samples.
        first.voice.pitch_envelope.rates = [value(pitch_rate(0.03, RATE)); 4];
        first.voice.pitch_envelope.levels = [value(74.0), value(74.0), value(74.0), value(50.0)];
        // λ of MATH §3.2 5 from key 67 on, −2 from 64 to 66 and lower below.
        let mut second = first.clone();
        let operator = &mut second.voice.operators[0];
        operator.output_level = value(1.0);
        operator.break_point = value(50.0);
        operator.left_depth = value(99.0);
        operator.left_curve = Curve::NegativeLinear;
        let mut rigs = [&first, &second].map(|patch| Rig::new(&changes, patch));
        for rig in &mut rigs {
            rig.configuration.reach = REACH;
        }
        let mut voice = rigs[0].voice();
        act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &rigs[0].context());
        let change = Instant::at(100);
        let end = change.after(glide).expect("a short ramp");
        for n in 1..=end.sample() + 1 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            let rig = &rigs[usize::from(n > change.sample())];
            voice.advance(from, &rig.context());
            if at == change {
                voice.change(at, &rigs[0].context(), &rigs[1].context());
            }
            voice.output(at, &rig.context());
        }
        let (rig, from) = (&rigs[1], Instant::at(end.sample()));
        let found = voice.found().to_vec();
        let law = offset_law(&rig.patch.operators[0], 100.0);
        assert_eq!(law.at(60.0 + 12.0 * 3.0 / 300.0), None, "silent at the change");
        let heard = total(
            envelope_level(99.0).expect("a level"),
            law.at(69.0).expect("it sounds in the end"),
        );
        let mut values = [(0.0, 0.0); 6];
        voice.within(end.samples_since(from), &mut values, &rig.context());
        let f = frequency(rig.patch.operators[0].ratio / RATE, constant(rig, 60.0, 0) + 0.75);
        let theta = [values[0].0, f, 0.0];
        let level = end_level(rig.configuration.end_db);
        assert_eq!(heard >= level, sounds, "T {heard} against {level}");
        let old = offset_law(&rigs[0].patch.operators[0], 100.0)
            .at(60.0)
            .expect("an offset");
        let falling = (level - total(envelope_level(99.0).expect("a level"), old)) / glide;
        let mut inputs = vec![([[0.0; 3]; 2], [None, None]); 6];
        inputs[0] = (
            [theta; 2],
            [
                Some(Jet::line(level, falling)),
                (heard >= level).then_some(Jet::constant(heard)),
            ],
        );
        let [(before, low), (after, high)] = composed(32, &inputs);
        let [(at, jump)] = found[..] else {
            panic!("one jump at the ramp's end, not {found:?}")
        };
        assert!(at.samples_since(end).abs() < 1e-9, "{at:?} for {end:?}");
        let expected: [f64; 3] = core::array::from_fn(|part| after[part] - before[part]);
        // The voice's ramp has its level at the end level within some tens of u of the
        // offsets that make it, and its own glide a few u of this one.
        let bounds: [f64; 3] = core::array::from_fn(|part| 1024.0 * U * (low[part] + high[part]));
        jump_within(jump, expected, bounds, "at the ramp's end");
        assert!(expected[0].abs() > 1e-6, "{expected:?}");
    }
}

#[test]
fn a_copy_of_a_voice_finds_what_the_voice_does() {
    // A copy made before any note keeps the room for what a voice finds inside its
    // samples (MATH §10.10), the bends of its offsets and its scaling key's pieces
    // among it.
    let (patch, changes) = silenced([99.0, 5.0, 50.0, 99.0, 5.0, 80.0]);
    let mut rig = Rig::new(&changes, &patch);
    rig.configuration.reach = REACH;
    let context = rig.context();
    let mut voice = rig.voice();
    let mut copy = voice.clone();
    for voice in [&mut voice, &mut copy] {
        act_on(voice, Act::On(60.0), Instant::at(0), 0, &context);
    }
    let mut bends = 0;
    for n in 1..=1000 {
        voice.advance(Instant::at(n - 1), &context);
        copy.advance(Instant::at(n - 1), &context);
        let (own, copied) = (voice.found(), copy.found());
        assert_eq!(own.len(), copied.len(), "at {n}");
        let mut pairs = own.iter().zip(copied);
        let alike = pairs.all(|(a, b)| a.0.samples_since(b.0).abs() <= 1e-9 && jets_near(a.1, b.1, VALUE));
        assert!(alike, "at {n}: {own:?} against {copied:?}");
        bends += voice.bends().count();
    }
    assert!(bends > 50, "{bends} bends");
}

#[test]
fn a_voice_finds_no_bend_of_an_offset_past_its_budget() {
    // A glide that takes the scaling key over some 50 keys within a sample, through
    // two corners of an offset's law a group of three, more than a budget of 8
    // pieces takes (MATH §2.5, §3.2, §10.10): the voice finds none of the offset's
    // bends there, and with the default budget it finds them all.
    let (patch, changes) = silenced(one(99.0));
    let counts = [8, 256].map(|pieces| {
        let mut rig = Rig::new(&[changes[0], ("osc.max_pieces", Value::Integer(pieces))], &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        let note = Note {
            key: 100.0,
            velocity: 100.0,
            per_note: 0.0,
        };
        let glide = Portamento::Glide(Glide::new(Instant::at(0), -80.0, 12_000.0, Unit::Keys, RATE));
        voice.key_on(Instant::at(0), note, glide, 0, &context);
        voice.advance(Instant::at(0), &context);
        voice.bends().count()
    });
    assert!(counts[0] == 0 && counts[1] > 15, "{counts:?} bends");
}

#[test]
fn a_voice_goes_on_by_the_last_of_the_bends_of_its_offset_at_one_instant() {
    // A saw of 0.4 turns a sample whose wrap takes the scaling key from some 27.5,
    // where the offset rises with it, to a rounding or a few below key 3, whence it
    // moves up at 10 keys a sample: the offset holds still below that key and rises
    // above it (MATH §3.2), some 10⁻¹⁷ of a sample later, the wrap's own instant
    // where that rounds, so that T just after the wrap moves as above it.
    let (mut patch, changes) = silenced(one(99.0));
    let operator = &mut patch.voice.operators[0];
    operator.break_point = value(0.0);
    operator.left_depth = value(99.0);
    operator.left_curve = Curve::NegativeLinear;
    patch.voice.lfo.wave = Wave::SawUp;
    patch.voice.lfo.speed = value(speed_turning(0.4));
    patch.voice.lfo.pitch_depth = value(101.0);
    let mut rig = Rig::new(&changes, &patch);
    rig.configuration.reach = REACH;
    // The key that a wrap comes to, as the voice's pitch gives it.
    let landing = |after: Moving, bend: f64| 12.0_f64.mul_add(after.pitch, 15.0) + bend;
    let mut together = 0;
    let mut start = None;
    for steps in -6..=6 {
        rig.bend = start.map_or(0.0, |bend: f64| bend + f64::from(steps) * 4.0 * U);
        let context = rig.context();
        let mut voice = rig.voice();
        act_on(&mut voice, Act::On(15.0), Instant::at(0), 0, &context);
        for n in 1..=1500 {
            let from = Instant::at(n - 1);
            voice.advance(from, &context);
            if n < 1000 {
                continue;
            }
            let wraps = voice.pitch_discontinuities().to_vec();
            for (at, wrap) in wraps.into_iter().filter(|(_, wrap)| wrap.split.edge) {
                start.get_or_insert(3.0 - landing(wrap.after, 0.0));
                if voice.bends().filter(|&(_, bend)| bend == at).count() < 2 {
                    continue;
                }
                let mut values = [(0.0, 0.0); 6];
                voice.within(at.samples_since(from), &mut values, &context);
                let mut sides = [wrap.before, wrap.after];
                let key = landing(wrap.after, rig.bend);
                assert!(key < 3.0 && key > 3.0 - 1e-14, "{key}");
                sides[1].pitch += 1e-12;
                let inputs: Vec<Operating> = (0..6).map(|k| pitched(&rig, k, values[k].0, 15.0, sides)).collect();
                let [(before, low), (after, high)] = composed(32, &inputs);
                let (_, jump) = voice
                    .found()
                    .iter()
                    .find(|(there, _)| at_once(*there, at))
                    .expect("a jump");
                let (slope, size) = (after[1] - before[1], low[1] + high[1]);
                assert!(
                    (jump.slope - slope).abs() <= 1e-9 * size,
                    "at {n}: {} for {slope}",
                    jump.slope
                );
                together += 1;
            }
        }
    }
    assert!(together > 20, "{together} wraps with two bends at their instants");
}

#[test]
fn a_voice_finds_nothing_in_samples_whose_periods_of_the_lfo_are_taken_together() {
    // A triangle in the pitch, whose key takes a carrier down to silence and back
    // each period, at 1.9 turns a sample, whose pieces the walk takes one by one,
    // and at 2.5, two of which it takes together (MATH §2.5): in those the voice
    // finds neither a discontinuity of its pitch nor a bend of its offset nor a
    // corner of its envelope (§10.10).
    for (turns, together) in [(1.9, false), (2.5, true)] {
        let (mut patch, changes) = silenced(one(5.0));
        patch.voice.lfo.speed = value(speed_turning(turns));
        let mut rig = Rig::new(&changes, &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &context);
        let mut samples = 0;
        for n in 1..=1200 {
            voice.advance(Instant::at(n - 1), &context);
            if n > 1000 {
                let found = [
                    voice.pitch_discontinuities().len(),
                    voice.bends().count(),
                    voice.found().len(),
                ];
                assert!(
                    found.iter().all(|&count| (count == 0) == together),
                    "at {n}, {turns} turns a sample: {found:?}"
                );
                samples += 1;
            }
        }
        assert_eq!(samples, 200);
    }
}

/// The rate of a pitch envelope that comes from its rest to its first target, ten
/// keys above, so many samples after a key-on at sample 0, by bisection.
fn arriving(samples: f64) -> f64 {
    let (mut low, mut high) = (1.0, 1e6);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        let parameters = peg::Parameters {
            rates: [middle, 99.0, 99.0, 99.0],
            levels: [60.0, 60.0, 60.0, 50.0],
        };
        let mut envelope = PitchEnvelope::new(&parameters, Instant::at(0));
        envelope.key_on(Instant::at(0), &parameters, RATE);
        let arrival = envelope
            .corner()
            .map_or(f64::INFINITY, |at| at.samples_since(Instant::at(0)));
        if arrival > samples {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

#[test]
fn a_voice_finds_its_envelopes_corners_in_a_sample_in_which_its_scaling_key_moves() {
    // The end of an attack in a sample in which the pitch envelope arrives before
    // it, the rates' key moving with it: a voice finds it there, and no other
    // corner of its envelope up to there, where the scaling key is the key, where
    // it moves with the pitch and no key scales the level, and where the key
    // scales it and moves its offset as the attack goes on (MATH §2.6, §10.10).
    let mut plain = patch(32, one(99.0), true);
    plain.voice.operators[0].envelope.rates = [value(80.0), value(60.0), value(60.0), value(60.0)];
    let mut scaled = scaled_by_key(&plain);
    scaled.voice.operators[0].rate_scaling = value(0.0);
    for (key, mut patch) in [(0, plain.clone()), (2, plain), (2, scaled)] {
        let compiled = Rig::new(&[], &patch);
        let parameters = &compiled.patch.operators[0].envelope;
        let still = offset_of(&compiled.patch.operators[0], 60.0, 100.0).expect("an offset");
        let mut mirror = Envelope::new(parameters, still, Instant::at(0));
        let settings = &compiled.configuration.envelope;
        mirror.key_on(Instant::at(0), parameters, settings, 60.0, still);
        let end = mirror.end().expect("the attack ends");
        // Half-way from the sample's start to the attack's end.
        let rate = arriving(end.samples_since(Instant::at(0)) - 0.5 * end.fraction());
        patch.voice.pitch_envelope.rates = [value(rate), value(99.0), value(99.0), value(99.0)];
        patch.voice.pitch_envelope.levels = [value(60.0), value(60.0), value(60.0), value(50.0)];
        let mut rig = Rig::new(&[("scaling.key", Value::Choice(key))], &patch);
        rig.configuration.reach = REACH;
        let context = rig.context();
        let mut voice = rig.voice();
        act_on(&mut voice, Act::On(60.0), Instant::at(0), 0, &context);
        let mut later = 0;
        for n in 1..=end.sample() + 20_000 {
            voice.advance(Instant::at(n - 1), &context);
            let (found, what) = (voice.found(), format!("scaling.key {key}, at {n}"));
            if n > end.sample() + 1 {
                later += found.len();
                continue;
            }
            // Its run there, along a key that moves, ends the attack a few
            // roundings from where the closed form does.
            let there = |at: Instant| at.samples_since(end).abs() < 1e-9;
            assert_eq!(
                found.iter().any(|&(at, _)| there(at)),
                n == end.sample() + 1,
                "{what}: {found:?}"
            );
            let turns = voice.pitch_discontinuities();
            let bends: Vec<Instant> = voice.bends().map(|(_, at)| at).collect();
            assert!(
                found
                    .iter()
                    .all(|&(at, _)| there(at) || bends.contains(&at) || turns.iter().any(|(turn, _)| *turn == at)),
                "{what}: {found:?}"
            );
        }
        assert!(later > 0, "scaling.key {key}: none after the pitch envelope's arrival");
    }
}

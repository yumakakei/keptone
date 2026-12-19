// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The jets of a voice's output and the residuals of its discontinuities
//! (docs/MATH.md §10.10): a graph's jets against `tests/data/jets.txt`, which
//! `scripts/jet_references.py` computes at 60 digits for every algorithm
//! with the bounds of the engine's errors, a feedback edge at κ = 0 changing
//! nothing, and no jets for a loop or for what is missing; a voice's jets,
//! whose value is its output bit for bit, and whose slope and curvature follow
//! the laws that it composes, its envelope's attack and fall, its frequency and
//! its gain; and an engine whose reach R is above 0, under no kernel, whose
//! output is the output at R = 0 with the residuals of its key events added,
//! R samples late, the jumps those of its voices' jets on either side of each
//! event, bit for bit.

use core::f64::consts::{LN_2, TAU};

use keptone_engine::compile::{CompiledPatch, FeedbackEdge};
use keptone_engine::configuration::{Configuration, Normalization};
use keptone_engine::control::Limited;
use keptone_engine::eg::envelope::Stage;
use keptone_engine::eg::{KNEE, attack_slopes, rate, speed};
use keptone_engine::engine::{Engine, Event, Key, Kind};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::Plan;
use keptone_engine::jet::Jet;
use keptone_engine::level::gain;
use keptone_engine::lfo::Lfo;
use keptone_engine::peg;
use keptone_engine::pieces::Portamento;
use keptone_engine::pitch::{TwelveTet, frequency};
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::voice::{Context, Note, Voice};
use keptone_math::bandlimited::corrections;
use keptone_math::{MinMax, cos2pi, sin2pi};
use keptone_model::function::Function;
use keptone_model::graph::{Graph, Kind as EdgeKind};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter};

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
    let (mut cases, mut worst) = (0, 0.0_f64);
    for (algorithm, inputs, expected) in references() {
        let algorithm = Algorithm::new(algorithm).expect("1 to 32");
        let mut given = Vec::new();
        for feedback in [false, true] {
            let plan = plan_of(&Graph::of_algorithm(algorithm, feedback), 0.0);
            let mut outputs = [Jet::ZERO; 6];
            let sum = plan.jets(|k| Some(inputs[k]), &mut outputs).expect("jets at κ = 0");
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
        }
        assert_eq!(given[0], given[1], "the feedback edge at κ = 0 changes nothing");
        cases += 1;
    }
    assert!(cases >= 256, "{cases} cases");
    println!("{cases} cases, the worst error {worst:.3} of its bound");
}

#[test]
fn a_loop_and_what_is_missing_give_no_jets() {
    let still = (Jet::constant(0.25), Jet::constant(1.0));
    let graph = Graph::of_algorithm(Algorithm::new(1).expect("1"), true);
    let mut outputs = [Jet::ZERO; 6];
    assert!(plan_of(&graph, 0.25).jets(|_| Some(still), &mut outputs).is_none());
    let plan = plan_of(&graph, 0.0);
    assert!(plan.jets(|k| (k != 3).then_some(still), &mut outputs).is_none());
    assert!(plan.jets(|_| Some(still), &mut [Jet::ZERO; 5]).is_none());
    assert!(plan.jets(|_| Some(still), &mut outputs).is_some());
}

/// Settings at their defaults but for the three that `keptone-tools render`
/// sets to M3's values (DESIGN §16), and for some changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    let m3 = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
    ];
    for &(name, value) in m3.iter().chain(changes) {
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
    tuning: TwelveTet,
    lfo: Lfo,
    patch: CompiledPatch,
    streams: Streams,
}

impl Rig {
    /// A part of a patch in settings changed so.
    fn new(changes: &[(&str, Value)], patch: &Patch) -> Self {
        let configuration = Configuration::new(&settings(changes), RATE).expect("a configuration");
        let streams = Streams::of(configuration.lfo_seed, 0);
        let patch = CompiledPatch::new(patch, &Function::initial(), &configuration);
        let lfo = Lfo::new(Instant::at(0), patch.lfo.speed, RATE, streams.part, 0);
        Self {
            tuning: TwelveTet::new(configuration.a4_hz),
            configuration,
            lfo,
            patch,
            streams,
        }
    }

    /// What a voice takes from it.
    const fn context(&self) -> Context<'_> {
        Context {
            patch: &self.patch,
            configuration: &self.configuration,
            tuning: &self.tuning,
            series: None,
            lfo: &self.lfo,
            note_shift: 0.0,
            pitch_controllers: NONE,
            amplitude_controllers: NONE,
            bias: NONE,
            bend: 0.0,
            master_tune: 0.0,
            streams: self.streams,
        }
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

/// The scenarios of the voice tests: algorithms with modulators and without,
/// with OSC KEY SYNC and without, a negative ratio, a pitch envelope that
/// moves under `scaling.rate_key = level`, the carriers' normalisations, and
/// an end level that operators fall below while they sound.
fn scenarios() -> Vec<Scenario> {
    let one = patch(32, [99.0, 0.0, 0.0, 0.0, 0.0, 0.0], true);
    let mut negative = one.clone();
    negative.voice.operators[0].fine = value(-150.0);
    let mut moving = one.clone();
    moving.voice.pitch_envelope.rates = [value(45.0), value(30.0), value(60.0), value(50.0)];
    moving.voice.pitch_envelope.levels = [value(70.0), value(35.0), value(55.0), value(50.0)];
    let level = ("scaling.rate_key", Value::Choice(1));
    let scenario = |name, patch: &Patch, changes: Vec<(&'static str, Value)>| Scenario {
        name,
        patch: patch.clone(),
        changes,
        acts: acts(),
    };
    let six = patch(32, [99.0, 90.0, 80.0, 70.0, 60.0, 50.0], true);
    let stack = patch(1, [99.0, 80.0, 99.0, 75.0, 70.0, 65.0], true);
    let free = patch(5, [99.0, 70.0, 90.0, 72.0, 85.0, 60.0], false);
    vec![
        scenario("one carrier", &one, vec![]),
        scenario("a negative ratio", &negative, vec![]),
        scenario("a moving pitch envelope", &moving, vec![level]),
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
            match act {
                Act::On(key) => {
                    let note = Note {
                        key,
                        velocity: 100.0,
                        per_note: 0.0,
                    };
                    voice.key_on(at, note, Portamento::Still, n, &context);
                }
                Act::Off => voice.key_off(at, &context),
                Act::Switch(operator, on) => voice.switch(at, operator, on, &context),
            }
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
            let jet = voice
                .jets(at, &context)
                .expect("jets where nothing moves the pitch's key");
            let output = voice.clone().output(at, &context);
            assert_eq!(jet.value.to_bits(), output.to_bits(), "{} at {n}", scenario.name);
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

/// The jets of a voice whose only sounding operator, OP1, is a carrier that
/// nothing modulates (MATH §10.10): from the probe's θ, T and pitch, its
/// frequency f = r·2^p/fₑ with its sign, θ″ = f·ln 2·p′, p′ the pitch
/// envelope's step toward its target while it moves; its envelope's step
/// ρ/fₑ at the key and its law's slope and curvature in the progress;
/// g₀ = 2^(T/256 − 14), g₀′ = g₀·(ln 2/256)·T′ and
/// g₀″ = g₀·((ln 2/256·T′)² + ln 2/256·T″); its switch's factor a and slope a′,
/// g = g₀a, g′ = g₀′a + g₀a′ and g″ = g₀″a + 2g₀′a′; and y′ = g′s + 2πgfc and
/// y″ = g″s + 4πg′fc + 2πgθ″c − 4π²gf²s. Each side computes each term within
/// a few u of its exact value from the same binary64 inputs and its sums within
/// a few more: the two lie within 16u of the terms' magnitudes of each other.
fn expected(rig: &Rig, voice: &Voice, at: Instant, acts: &[(u64, Act)]) -> Option<(Jet, [f64; 3])> {
    let context = rig.context();
    let probe = voice.probe(0, at, &context)?;
    let level = probe.level?;
    let compiled = &rig.patch.operators[0];
    let (law, bend) = match probe.stage {
        Stage::Segment(0) => attack_slopes(level),
        Stage::Segment(_) => (-1.0, 0.0),
        Stage::Held | Stage::Resting => (0.0, 0.0),
    };
    let index = match probe.stage {
        Stage::Segment(segment) => usize::from(segment),
        Stage::Held => 2,
        Stage::Resting => 3,
    };
    let envelope = &rig.configuration.envelope;
    let step = (speed(
        rate(compiled.envelope.rates[index], compiled.envelope.rate_scaling, 60.0),
        envelope.clock_hz,
        envelope.rate_law,
    ) / RATE)
        .at_most(f64::MAX);
    let (slope, curvature) = (law * step, bend * step * step);
    let controls = voice.controls(at, &context)?;
    let pitch_slope = match controls.pitch_stage {
        Stage::Segment(segment) => {
            let target = peg::level(rig.patch.pitch_envelope.levels[usize::from(segment)]);
            let speed = peg::speed(rig.patch.pitch_envelope.rates[usize::from(segment)]) / RATE;
            if target > controls.pitch_envelope {
                speed
            } else if target < controls.pitch_envelope {
                -speed
            } else {
                0.0
            }
        }
        Stage::Held | Stage::Resting => 0.0,
    };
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
    let parts = [
        base1 * factor * s,
        base * factor1 * s,
        base2 * factor * s,
        base1 * factor1 * s,
    ];
    let magnitude = |terms: &[f64]| terms.iter().chain(&parts).map(|term| term.abs()).sum::<f64>();
    Some((jet, [0.0, 16.0 * U * magnitude(&terms1), 16.0 * U * magnitude(&terms2)]))
}

#[test]
fn a_voice_s_jets_follow_the_laws_that_it_composes() {
    let (mut checked, mut worst) = (0, 0.0_f64);
    for scenario in scenarios().into_iter().take(3) {
        drive(&scenario, |rig, voice, n| {
            let context = rig.context();
            let at = Instant::at(n);
            assert_eq!(rig.configuration.normalization, Normalization::None);
            let got = voice
                .jets(at, &context)
                .expect("jets where nothing moves the pitch's key");
            if let Some((expected, bounds)) = expected(rig, voice, at, &scenario.acts) {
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
    assert!(checked > 6000, "{checked} samples");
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

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// An engine at a reach R, under no kernel, with one part playing a patch.
fn engine(reach: usize, patch: &Patch) -> Engine {
    let mut configuration = Configuration::new(&settings(&[]), RATE).expect("a configuration");
    configuration.reach = reach;
    let mut part = Part::initial(true);
    part.patch = patch.clone();
    Engine::prepared(configuration, &[part]).expect("an engine")
}

/// The output of an engine over so many samples, one sample a block, and the
/// jumps of its voices at the events, each voice's jets just after an event
/// less those just before, at the event's sample.
fn rendered(engine: &mut Engine, events: &[(u64, Kind)], samples: u64) -> (Vec<f64>, Vec<(u64, Jet)>) {
    let (mut out, mut jumps) = (Vec::new(), Vec::new());
    for n in 0..samples {
        let here: Vec<Event> = events
            .iter()
            .filter(|(at, _)| *at == n)
            .map(|&(_, kind)| Event { offset: 0, kind })
            .collect();
        let before: Vec<Option<Voice>> = (0..16)
            .map(|slot| {
                let context = engine.context(0)?;
                let mut voice = engine.voice(0, slot)?.clone();
                if let Some(from) = n.checked_sub(1) {
                    voice.advance(Instant::at(from), &context);
                }
                Some(voice)
            })
            .collect();
        let mut left = [0.0];
        let mut right = [0.0];
        engine.render(&here, &mut [], &mut [&mut left, &mut right]);
        out.push(left[0]);
        if here.is_empty() {
            continue;
        }
        let at = Instant::at(n);
        let context = engine.context(0).expect("a part");
        for (slot, voice) in before.into_iter().enumerate() {
            let (Some(mut before), Some(after)) = (voice, engine.voice(0, slot)) else {
                continue;
            };
            let mut after = after.clone();
            let jump = after.jets(at, &context).expect("jets") - before.jets(at, &context).expect("jets");
            if jump != Jet::ZERO {
                jumps.push((n, jump));
            }
        }
    }
    (out, jumps)
}

#[test]
fn an_engine_adds_the_residuals_of_its_key_events() {
    const REACH: usize = 16;
    let patch = patch(1, [99.0, 80.0, 99.0, 75.0, 70.0, 65.0], true);
    let events = [
        (
            5,
            Kind::NoteOn {
                channel: 0,
                key: key(60),
                velocity: 100.0,
                id: None,
            },
        ),
        (
            700,
            Kind::NoteOn {
                channel: 0,
                key: key(67),
                velocity: 80.0,
                id: None,
            },
        ),
        (
            1200,
            Kind::NoteOff {
                channel: 0,
                key: key(60),
                id: None,
            },
        ),
        (
            1207,
            Kind::NoteOff {
                channel: 0,
                key: key(67),
                id: None,
            },
        ),
    ];
    let samples = 2000;
    let (plain, _) = rendered(&mut engine(0, &patch), &events, samples);
    let mut reached = engine(REACH, &patch);
    assert_eq!(reached.latency(), 16);
    let (corrected, jumps) = rendered(&mut reached, &events, samples);
    assert_eq!(jumps.len(), 4, "{jumps:?}");
    // The residuals as the engine adds them, in the order of the events.
    let mut residuals = vec![0.0; usize::try_from(samples).expect("short")];
    let mut entries = [[0.0; 3]; 2 * REACH];
    corrections(0.0, &mut entries);
    for &(at, jump) in &jumps {
        for (j, entry) in entries.iter().enumerate() {
            let Some(sample) = (usize::try_from(at).expect("short") + 1 + j).checked_sub(REACH) else {
                continue;
            };
            let residual = jump
                .value
                .mul_add(entry[0], jump.slope.mul_add(entry[1], jump.curvature * entry[2]));
            residuals[sample] += residual;
        }
    }
    let gain = rig_gain();
    for (n, &value) in corrected.iter().enumerate().skip(REACH) {
        let sum = plain[n - REACH] / gain + residuals[n - REACH];
        assert_eq!(value.to_bits(), (gain * sum).to_bits(), "at {n}");
    }
    assert!(corrected[..REACH].iter().all(|&value| value == 0.0));
    assert!(
        residuals.iter().any(|&residual| residual != 0.0),
        "the key events leave residuals"
    );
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

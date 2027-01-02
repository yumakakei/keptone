// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine's configuration and a part's compiled patch: every setting that
//! the engine takes read into its field, each choice to its own value; the
//! settings whose values it does not compute yet refused by name, in MATH §17's
//! order, and a host rate that is no rate refused; and a compiled patch's
//! every value the law's at the patch's parameters: the DX7's VOICE INIT,
//! patches drawn at random on the scales and beyond them, every algorithm
//! with its feedback edge, and the loops of algorithms 4 and 6; and parts
//! compiled one after another into the same room, as each is compiled anew.

mod common;

use common::{assert_alike, drawn_graph, near};
use keptone_engine::compile::{CompiledPart, CompiledPatch, Compiler};
use keptone_engine::configuration::{
    AlgorithmScope, Channels, Configuration, FreePhaseStart, FunctionSource, LfoScope, Modulation, Normalization,
    RateKey, Refusal, Retrigger, ScalingKey, Steal,
};
use keptone_engine::control::{amplitude_sensitivity, pitch_sensitivity};
use keptone_engine::eg::RateLaw;
use keptone_engine::feedback::kappa;
use keptone_engine::graph::evaluation::Plan;
use keptone_engine::numbers::{operator, voice};
use keptone_engine::pitch::{FixedDetune, TransposeOctave, fixed_pitch, ratio};
use keptone_engine::portamento;
use keptone_model::dx7ii::Index;
use keptone_model::function::Function;
use keptone_model::graph::Graph;
use keptone_model::part::{NoteShift, Part};
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Curve, Mode, Value as Parameter, Wave};

/// Settings at their defaults.
fn settings() -> Settings {
    Settings::new()
}

/// Sets a setting by its name.
fn set(settings: &mut Settings, name: &str, value: Value) -> bool {
    settings.set(settings::number_of(name).expect("a setting"), value)
}

/// The configuration of settings at 48 kHz.
fn configured(settings: &Settings) -> Configuration {
    Configuration::new(settings, 48_000.0).expect("a configuration")
}

/// The engine's own rate is the host's over the largest power of 2 that leaves 40 kHz, where a quantum of 16 of its
/// samples is no longer than half the output's kernel, and a host's slower one itself.
#[test]
fn the_engine_counts_time_at_a_rate_that_a_power_of_2_divides() {
    for (rate, division) in [
        (1e-3, 1),
        (8000.0, 1),
        (44_100.0, 1),
        (48_000.0, 1),
        (79_999.0, 1),
        (80_000.0, 2),
        (88_200.0, 2),
        (96_000.0, 2),
        (176_400.0, 4),
        (192_000.0, 4),
        (384_000.0, 8),
        (705_600.0, 16),
        (768_000.0, 16),
        (1e300, 1 << 56),
    ] {
        let configuration = Configuration::new(&settings(), rate).expect("a configuration");
        let (own, host) = (configuration.sample_rate, configuration.host_rate());
        assert_eq!((configuration.division, host), (division, rate));
        assert_eq!(configuration.envelope.sample_rate, own);
        assert!(own <= rate && (rate < 40_000.0 || rate > 1e200 || (40_000.0..80_000.0).contains(&own)));
    }
    // By half a kernel's length in the host's samples, which is never less than 45.8.
    for (half, rate, division) in [
        (3840.0, 768_000.0, 16),
        (255.0, 768_000.0, 8),
        (64.1, 768_000.0, 4),
        (63.9, 768_000.0, 2),
        (1.0, 768_000.0, 2),
        (1.0, 1e300, 2),
        (1000.0, 1e300, 32),
        (1.0, 48_000.0, 1),
    ] {
        let mut settings = settings();
        assert!(set(&mut settings, "output.kernel_s", Value::Number(half / rate)));
        let configuration = Configuration::new(&settings, rate).expect("a configuration");
        assert_eq!(configuration.division, division, "{half} at {rate}");
    }
}

#[test]
fn the_configuration_reads_every_setting_it_takes() {
    let configuration = configured(&settings());
    assert_eq!((configuration.sample_rate, configuration.division), (48_000.0, 1));
    assert_eq!(configuration.a4_hz, 440.0);
    assert_eq!(configuration.envelope.sample_rate, 48_000.0);
    assert_eq!(configuration.envelope.clock_hz, 49_096.0);
    assert!(configuration.envelope.attack_jump);
    assert_eq!(configuration.level_glide_s, 0.002);
    assert_eq!(configuration.control_glide_s, 0.01);
    assert_eq!(configuration.lfo_seed, 0);
    assert_eq!(configuration.am_max_steps, 2048.0);
    assert_eq!(configuration.feedback.tau_s, 1.5 / 49_096.0);
    assert_eq!(configuration.feedback.relaxation_onset, 0.9);
    assert_eq!(configuration.max_panels, 1_048_576);
    assert_eq!(configuration.kernel_s, 0.005);
    assert_eq!(configuration.operators, 6);
    assert_eq!(configuration.voice_count, 16);
    assert_eq!(configuration.part_count, 2);
    assert_eq!(configuration.output_gain, 0.5);
    // Numbers and counts other than their defaults.
    let mut changed = settings();
    for (name, value) in [
        ("tuning.a4_hz", Value::Number(432.0)),
        ("eg.clock_hz", Value::Number(50_000.0)),
        ("eg.attack_jump", Value::Switch(false)),
        ("param.level_glide_s", Value::Number(0.004)),
        ("control.glide_s", Value::Number(0.02)),
        ("lfo.seed", Value::Integer(u64::MAX)),
        ("am.max_steps", Value::Number(-1000.0)),
        ("feedback.tau_s", Value::Number(1e-5)),
        ("feedback.relaxation_onset", Value::Number(-0.25)),
        ("voice.max_panels", Value::Integer(u64::MAX)),
        ("output.kernel_s", Value::Number(0.001)),
        ("voice.count", Value::Integer(5)),
        ("part.count", Value::Integer(7)),
        ("output.gain", Value::Number(-1.5)),
    ] {
        assert!(set(&mut changed, name, value), "{name}");
    }
    let configuration = configured(&changed);
    assert_eq!(configuration.a4_hz, 432.0);
    assert_eq!(configuration.envelope.clock_hz, 50_000.0);
    assert!(!configuration.envelope.attack_jump);
    assert_eq!(configuration.level_glide_s, 0.004);
    assert_eq!(configuration.control_glide_s, 0.02);
    assert_eq!(configuration.lfo_seed, u64::MAX);
    assert_eq!(configuration.am_max_steps, -1000.0);
    assert_eq!(configuration.feedback.tau_s, 1e-5);
    assert_eq!(configuration.feedback.relaxation_onset, -0.25);
    assert_eq!(configuration.max_panels, u64::MAX);
    assert_eq!(configuration.kernel_s, 0.001);
    assert_eq!(configuration.voice_count, 5);
    assert_eq!(configuration.part_count, 7);
    assert_eq!(configuration.output_gain, -1.5);
}

/// Asserts that each choice of a setting, by its index in MATH §17's order of
/// its values, is read into a field as its own value.
fn choices<T: PartialEq + core::fmt::Debug>(name: &str, field: impl Fn(&Configuration) -> T, expected: &[T]) {
    for (index, expected) in expected.iter().enumerate() {
        let mut changed = settings();
        let index = u8::try_from(index).expect("an index");
        assert!(set(&mut changed, name, Value::Choice(index)), "{name} {index}");
        assert_eq!(&field(&configured(&changed)), expected, "{name} {index}");
    }
}

#[test]
fn the_configuration_reads_every_choice() {
    choices(
        "tuning.transpose_octave",
        |c| c.transpose_octave,
        &[TransposeOctave::Keys, TransposeOctave::Period],
    );
    choices(
        "tuning.modulation",
        |c| c.modulation,
        &[Modulation::Pitch, Modulation::Keys],
    );
    choices(
        "osc.fixed_detune",
        |c| c.fixed_detune,
        &[FixedDetune::Msfa, FixedDetune::Symmetric, FixedDetune::None],
    );
    choices(
        "osc.free_phase_start",
        |c| c.free_phase_start,
        &[FreePhaseStart::Continue, FreePhaseStart::Zero, FreePhaseStart::Random],
    );
    choices(
        "eg.rate_law",
        |c| c.envelope.rate_law,
        &[RateLaw::Dx7, RateLaw::Exponential],
    );
    choices("eg.static_segments", |c| c.envelope.waits, &[true, false]);
    choices(
        "scaling.key",
        |c| c.scaling_key,
        &[ScalingKey::Key, ScalingKey::OnsetPitch, ScalingKey::Pitch],
    );
    choices(
        "scaling.rate_key",
        |c| c.rate_key,
        &[RateKey::Frequency, RateKey::Level],
    );
    choices("lfo.scope", |c| c.lfo_scope, &[LfoScope::Part, LfoScope::Voice]);
    choices(
        "graph.algorithm_scope",
        |c| c.algorithm_scope,
        &[AlgorithmScope::Patch, AlgorithmScope::Voice],
    );
    choices(
        "voice.steal",
        |c| c.steal,
        &[Steal::Dx7, Steal::Oldest, Steal::Quietest, Steal::ReleasedFirst],
    );
    choices(
        "voice.retrigger",
        |c| c.retrigger,
        &[Retrigger::SameVoice, Retrigger::NewVoice],
    );
    choices(
        "part.function_source",
        |c| c.function_source,
        &[FunctionSource::Patch, FunctionSource::Part],
    );
    choices(
        "output.carrier_normalization",
        |c| c.normalization,
        &[Normalization::None, Normalization::Count, Normalization::SqrtCount],
    );
    choices("output.channels", |c| c.channels, &[Channels::Stereo, Channels::Mono]);
    // The defaults.
    let configuration = configured(&settings());
    assert_eq!(configuration.retrigger, Retrigger::NewVoice);
    assert_eq!(configuration.rate_key, RateKey::Frequency);
}

#[test]
fn the_configuration_refuses_what_the_engine_does_not_compute_yet() {
    // The defaults themselves are taken.
    assert!(Configuration::new(&Settings::new(), 48_000.0).is_ok());
    let (name, value) = ("tuning.source", Value::Choice(2));
    let mut refused = settings();
    assert!(set(&mut refused, name, value));
    assert_eq!(
        Configuration::new(&refused, 48_000.0),
        Err(Refusal::Setting { name, value })
    );
    // Any number of operators for which there is memory: one, and not as many as no address space holds, be it by
    // their pairs alone or by themselves.
    for (operators, is_taken) in [
        (1, true),
        (40, true),
        (1 << 23, false),
        (1 << 40, false),
        (1 << 62, false),
        (u64::MAX, false),
    ] {
        let mut settings = settings();
        assert!(set(&mut settings, "graph.operators", Value::Integer(operators)));
        let taken = Configuration::new(&settings, 48_000.0).map(|own| own.operators);
        let expected = usize::try_from(operators).ok().filter(|_| is_taken);
        assert_eq!(taken, expected.ok_or(Refusal::Memory), "{operators}");
    }
    // A tuning of Scala's files is taken whether the bend and the glides move the pitch or
    // the note value.
    let mut scala = settings();
    assert!(set(&mut scala, "tuning.source", Value::Choice(1)));
    for modulation in [Modulation::Pitch, Modulation::Keys] {
        let choice = u8::from(modulation == Modulation::Keys);
        assert!(set(&mut scala, "tuning.modulation", Value::Choice(choice)));
        assert_eq!(configured(&scala).modulation, modulation);
    }
    // Every pair of the two scalings' keys is taken, the rates' key of the
    // level's with the level's key at the voice's pitch, which the LFO moves,
    // among them.
    for (rate_key, key) in [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)] {
        let mut pair = settings();
        assert!(set(&mut pair, "scaling.rate_key", Value::Choice(rate_key)));
        assert!(set(&mut pair, "scaling.key", Value::Choice(key)));
        let configuration = Configuration::new(&pair, 48_000.0);
        assert!(configuration.is_ok(), "scaling.rate_key {rate_key}, scaling.key {key}");
    }
    for rate in [0.0, -48_000.0, f64::NAN, f64::INFINITY, -0.0] {
        assert!(
            matches!(Configuration::new(&settings(), rate), Err(Refusal::HostRate(_))),
            "{rate}"
        );
    }
    assert!(Configuration::new(&settings(), 8000.0).is_ok());
}

#[test]
fn the_voice_init_compiles_as_the_laws_take_it() {
    let configuration = configured(&settings());
    let compiled = CompiledPatch::new(&Patch::init(), &Function::initial(), &configuration);
    assert_eq!(compiled.operators.len(), 6);
    for (k, operator) in compiled.operators.iter().enumerate() {
        assert_eq!(operator.envelope.rates, [99.0; 4]);
        assert_eq!(operator.envelope.levels, [99.0, 99.0, 99.0, 0.0]);
        assert_eq!(operator.envelope.rate_scaling, 0.0);
        assert_eq!(operator.output_level, if k == 0 { 99.0 } else { 0.0 });
        assert_eq!(operator.break_point, 0.0);
        assert_eq!((operator.left.depth, operator.right.depth), (0.0, 0.0));
        assert_eq!(operator.velocity_sensitivity, 0.0);
        assert_eq!(operator.amplitude_sensitivity, 0.0);
        assert_eq!(operator.mode, Mode::Ratio);
        assert_eq!(operator.ratio, 1.0);
        assert_eq!(operator.detune, 7.0);
        assert!(operator.on);
    }
    // Algorithm 1 with FB 0: its self-loop on OP6 at κ 0 (MATH §8.1, §9.1).
    assert_eq!(looped(&compiled.plan), (vec![5], 0.0));
    assert_eq!(compiled.pitch_envelope.rates, [99.0; 4]);
    assert_eq!(compiled.pitch_envelope.levels, [50.0; 4]);
    assert_eq!(compiled.lfo.speed, 35.0);
    assert_eq!(compiled.lfo.delay, 0.0);
    assert_eq!((compiled.lfo.pitch_depth, compiled.lfo.amplitude_depth), (0.0, 0.0));
    assert!(compiled.lfo.sync);
    assert_eq!(compiled.lfo.wave, Wave::Triangle);
    assert_eq!(compiled.pitch_sensitivity, 33.0 / 256.0);
    assert!(compiled.key_sync);
    assert_eq!(compiled.transpose, 24.0);
    // Keptone's function data: poly, a bend of 2 without steps, retain with no
    // time, which glides not at all, and the wheel to the pitch at 99.
    let function = compiled.function;
    assert!(!function.mono && !function.follow && !function.glissando);
    assert_eq!((function.bend_range, function.bend_step), (2.0, 0.0));
    assert_eq!(function.portamento_speed, None);
    assert_eq!(function.controllers[0].range, 99.0);
    assert!(function.controllers[0].pitch && !function.controllers[0].amplitude);
    for controller in &function.controllers[1..] {
        assert_eq!(controller.range, 0.0);
        assert!(!controller.pitch && !controller.amplitude && !controller.eg_bias);
    }
}

/// `SplitMix64`, as the references' scripts have it.
struct Random(u64);

impl Random {
    /// The next output.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A whole number below `count`.
    fn below(&mut self, count: u8) -> u8 {
        u8::try_from(self.next() % u64::from(count)).expect("a small number")
    }

    /// A value of a scale of 0 to `end`: whole, between the steps, or beyond.
    fn parameter(&mut self, end: f64) -> f64 {
        let unit = f64::from(u32::try_from(self.next() >> 40).expect("24 bits")) / 16_777_216.0;
        match self.next() % 4 {
            0 => (unit * (end + 1.0)).floor(),
            1 => unit * end,
            2 => unit.mul_add(1.4 * end + 4.0, -0.2 * end - 2.0),
            _ => (unit * end).round(),
        }
    }
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A patch and function data drawn at random: their parameters whole, between
/// the steps and beyond the scales, the switches and choices drawn; one in four plays a graph that a user has
/// drawn.
fn drawn(random: &mut Random) -> (Patch, Function) {
    let curves = [
        Curve::NegativeLinear,
        Curve::NegativeExponential,
        Curve::PositiveExponential,
        Curve::PositiveLinear,
    ];
    let mut patch = Patch::init();
    let mut function = Function::initial();
    let voice = &mut patch.voice;
    for operator in &mut voice.operators {
        operator.coarse = value(random.parameter(31.0));
        operator.fine = value(random.parameter(99.0));
        operator.detune = value(random.parameter(14.0));
        operator.amplitude_sensitivity = value(random.parameter(3.0));
        operator.output_level = value(random.parameter(99.0));
        operator.break_point = value(random.parameter(99.0));
        operator.left_depth = value(random.parameter(99.0));
        operator.right_curve = curves[usize::try_from(random.next() % 4).expect("an index")];
        operator.left_curve = curves[usize::try_from(random.next() % 4).expect("an index")];
        operator.right_depth = value(random.parameter(99.0));
        operator.velocity_sensitivity = value(random.parameter(7.0));
        operator.envelope.levels[2] = value(random.parameter(99.0));
        operator.mode = if random.next().is_multiple_of(2) {
            Mode::Ratio
        } else {
            Mode::Fixed
        };
        operator.on = !random.next().is_multiple_of(4);
        operator.envelope.rates[1] = value(random.parameter(99.0));
        operator.rate_scaling = value(random.parameter(7.0));
    }
    let number = u8::try_from(1 + random.next() % 32).expect("an algorithm");
    voice.algorithm = Algorithm::new(number).expect("an algorithm");
    voice.feedback = value(if random.next().is_multiple_of(3) {
        0.0
    } else {
        random.parameter(7.0)
    });
    voice.pitch_sensitivity = value(random.parameter(7.0));
    voice.transpose = value(random.parameter(48.0));
    voice.lfo.speed = value(random.parameter(99.0));
    function.portamento_time = value(random.parameter(99.0));
    function.pitch_bend_step = value(random.parameter(12.0));
    function.pitch_bend_range = value(random.parameter(12.0));
    function.glissando = random.next().is_multiple_of(2);
    for controller in [
        &mut function.modulation_wheel,
        &mut function.foot_controller,
        &mut function.breath_controller,
        &mut function.aftertouch,
    ] {
        controller.range = value(random.parameter(99.0));
        let step = u8::try_from(random.next() % 8).expect("a step");
        controller.assign = keptone_model::function::Assign::from_step(step).expect("an assignment");
    }
    voice.oscillator_sync = random.next().is_multiple_of(2);
    for edge in (0..6).flat_map(|from| (0..6).map(move |to| (from, to))) {
        assert!(patch.factors.set(edge, random.parameter(2.0) - 1.0));
    }
    if random.next().is_multiple_of(4) {
        let graph = drawn_graph(&mut common::Random(random.next()), 4, 6);
        assert!(patch.user_graph.draw(&graph));
        patch.play_user_graph();
    }
    (patch, function)
}

/// Asserts that a compiled patch's every value is the law's at the patch's and
/// the function data's parameters.
fn checked(compiled: &CompiledPatch, patch: &Patch, function: &Function) {
    let voice = &patch.voice;
    for (compiled, operator) in compiled.operators.iter().zip(&voice.operators) {
        let (coarse, fine, detune) = (operator.coarse.get(), operator.fine.get(), operator.detune.get());
        assert!(near(compiled.ratio, ratio(coarse, fine), 8.0));
        let fixed = fixed_pitch(coarse, fine, detune, FixedDetune::Msfa);
        assert!(near(compiled.fixed_pitch, fixed, 16.0));
        assert_eq!(compiled.detune, detune);
        let alpha = amplitude_sensitivity(operator.amplitude_sensitivity.get());
        assert!(near(compiled.amplitude_sensitivity, alpha, 8.0));
        assert_eq!(compiled.output_level, operator.output_level.get());
        assert_eq!(compiled.break_point, operator.break_point.get());
        assert_eq!(compiled.left.depth, operator.left_depth.get());
        assert_eq!(compiled.right.curve, operator.right_curve);
        assert_eq!(compiled.left.curve, operator.left_curve);
        assert_eq!(compiled.right.depth, operator.right_depth.get());
        assert_eq!(compiled.velocity_sensitivity, operator.velocity_sensitivity.get());
        assert_eq!(compiled.envelope.levels[2], operator.envelope.levels[2].get());
        assert_eq!(compiled.mode, operator.mode);
        assert_eq!(compiled.on, operator.on);
        assert_eq!(compiled.envelope.rates[1], operator.envelope.rates[1].get());
        assert_eq!(compiled.envelope.rate_scaling, operator.rate_scaling.get());
    }
    // The graph that it plays, an algorithm's with its one feedback edge at every FB (MATH §8.1), each of its edges
    // with its factor.
    let graph = patch.graph();
    let mut plan = Plan::new(&graph).expect("memory");
    plan.set_kappa(kappa(voice.feedback.get()));
    for lead in compiled.plan.edges() {
        assert_eq!(lead.factor, patch.factors.get(lead.from, lead.to));
    }
    plan.set_factors(|from, to| patch.factors.get(from, to));
    assert_alike(&compiled.plan, &plan, "a plan");
    // An operator hears along every edge but those by which loops close.
    let closing = plan.loops().flat_map(|ring| ring.closing);
    let closing: Vec<(usize, usize)> = closing.map(|own| (own.from, own.to)).collect();
    for k in 0..6 {
        let edges = graph.edges_to(k).iter();
        let modulators = edges.filter(|edge| !closing.contains(&(edge.from, edge.to)));
        let heard = compiled.plan.modulators(k).map(|(from, _)| from);
        assert!(heard.eq(modulators.map(|edge| edge.from)));
    }
    let sigma = pitch_sensitivity(voice.pitch_sensitivity.get());
    assert!(near(compiled.pitch_sensitivity, sigma, 8.0));
    assert_eq!(compiled.transpose, voice.transpose.get());
    assert_eq!(compiled.lfo.speed, voice.lfo.speed.get());
    let speed = portamento::speed(function.portamento_time.get());
    assert_eq!(compiled.function.portamento_speed.is_some(), speed.is_some());
    let speeds = compiled.function.portamento_speed.zip(speed);
    assert!(speeds.is_none_or(|(a, b)| near(a, b, 16.0)));
    assert_eq!(compiled.function.bend_step, function.pitch_bend_step.get());
    assert_eq!(compiled.function.bend_range, function.pitch_bend_range.get());
    assert_eq!(compiled.function.glissando, function.glissando);
    assert_eq!(compiled.key_sync, voice.oscillator_sync);
    let given = [
        function.modulation_wheel,
        function.foot_controller,
        function.breath_controller,
        function.aftertouch,
    ];
    for (compiled, given) in compiled.function.controllers.iter().zip(given) {
        assert_eq!(compiled.range, given.range.get());
        assert_eq!(
            (compiled.pitch, compiled.amplitude, compiled.eg_bias),
            (given.assign.pitch, given.assign.amplitude, given.assign.eg_bias)
        );
    }
}

#[test]
fn patches_compile_as_the_laws_take_their_parameters() {
    let configuration = configured(&settings());
    let mut random = Random(0x0063_6f6d_7069_6c65);
    for _ in 0..500 {
        let (patch, function) = drawn(&mut random);
        checked(
            &CompiledPatch::new(&patch, &function, &configuration),
            &patch,
            &function,
        );
    }
}

/// A compiled patch that is given another value of one of its numbers has that in its place, the
/// others as they were, and what follows from them as the laws have it.
#[test]
fn a_patch_takes_another_value_of_each_of_its_numbers() {
    let configuration = configured(&settings());
    let mut random = Random(0x006e_756d_6265_7273);
    let elsewhere = [voice::NOTE_SHIFT, voice::MASTER_TUNE, voice::A4];
    for _ in 0..40 {
        let (patch, function) = drawn(&mut random);
        let old = CompiledPatch::new(&patch, &function, &configuration);
        for (k, operator) in old.operators.iter().enumerate() {
            for place in 0..operator::COUNT {
                let mut numbers = operator.numbers();
                numbers[place] = random.parameter(99.0);
                let mut new = *operator;
                new.set_number(place, numbers[place], FixedDetune::Msfa);
                assert_eq!(new.numbers(), numbers, "OP{}, {place}", k + 1);
                let [coarse, fine, detune] = [operator::COARSE, operator::FINE, operator::DETUNE].map(|n| numbers[n]);
                assert!(near(new.ratio, ratio(coarse, fine), 8.0));
                let fixed = fixed_pitch(coarse, fine, detune, FixedDetune::Msfa);
                assert!(near(new.fixed_pitch, fixed, 16.0));
                let alpha = amplitude_sensitivity(numbers[operator::AMPLITUDE_SENSITIVITY]);
                assert!(near(new.amplitude_sensitivity, alpha, 8.0));
            }
        }
        for place in (0..voice::COUNT).filter(|place| !elsewhere.contains(place)) {
            let mut numbers = old.numbers([0.0; 3]);
            numbers[place] = random.parameter(99.0);
            let mut new = old.clone();
            new.set_number(place, numbers[place]);
            assert_eq!(new.numbers([0.0; 3]), numbers, "{place}");
            let sigma = pitch_sensitivity(numbers[voice::PITCH_SENSITIVITY]);
            assert!(near(new.pitch_sensitivity, sigma, 8.0));
            let speed = portamento::speed(numbers[voice::PORTAMENTO_TIME]);
            let speeds = new.function.portamento_speed.zip(speed);
            assert_eq!(new.function.portamento_speed.is_some(), speed.is_some());
            assert!(speeds.is_none_or(|(a, b)| near(a, b, 16.0)));
        }
    }
}

/// The operators on loops of an algorithm's plan, in their order, from the one that its feedback edge enters to the one
/// that this leaves, and its κ.
fn looped(plan: &Plan) -> (Vec<usize>, f64) {
    let loops: Vec<_> = plan.loops().collect();
    let [ring] = loops[..] else {
        panic!("{loops:?}");
    };
    let [closing] = ring.closing else {
        panic!("{ring:?}");
    };
    assert_eq!(ring.sources, [closing.from]);
    assert_eq!(
        (ring.order.first(), ring.order.last()),
        (Some(&closing.to), Some(&closing.from))
    );
    let lead = plan.edges().nth(closing.edge).expect("an edge");
    assert_eq!((lead.from, lead.to, lead.is_fed), (closing.from, closing.to, false));
    (ring.order.to_vec(), plan.kappa())
}

#[test]
fn the_feedback_edges_and_the_loops_compile() {
    let configuration = configured(&settings());
    let mut patch = Patch::init();
    for number in 1..=32 {
        patch.voice.algorithm = Algorithm::new(number).expect("an algorithm");
        for fb in [0.0, 0.5, 7.0, -1.0] {
            patch.voice.feedback = value(fb);
            let compiled = CompiledPatch::new(&patch, &Function::initial(), &configuration);
            // A feedback edge at every FB, κ 0 at FB 0 (MATH §8.1).
            let (order, given) = looped(&compiled.plan);
            // The edges from OP4 and from OP5 to OP6 close the loops of
            // algorithms 4 and 6 at every FB; every other has a self-loop.
            let expected = match number {
                4 => vec![5, 4, 3],
                6 => vec![5, 4],
                _ => vec![order[0]],
            };
            assert_eq!(order, expected, "algorithm {number}, FB {fb}");
            assert!(near(given, kappa(fb), 8.0));
        }
    }
    // A negative FB inverts the feedback (MATH §9.1).
    patch.voice.feedback = value(-1.0);
    let compiled = CompiledPatch::new(&patch, &Function::initial(), &configuration);
    assert_eq!(looped(&compiled.plan).1, -1.0 / 128.0);
}

#[test]
fn a_part_compiles_into_the_room_of_another() {
    // Parts of random patches, of every algorithm, each compiled where the one before was:
    // as a part compiled anew, the operators at the same place in memory.
    let mut random = Random(0x696e_746f_2072_6f6f);
    let configuration = configured(&settings());
    let mut compiler = Compiler::new(&configuration);
    let mut into = CompiledPart::new(&Part::initial(false), &configuration);
    let place = into.patch.operators.as_ptr();
    let mut algorithms = [false; 32];
    for _ in 0..2000 {
        let mut part = Part::initial(random.below(2) == 0);
        (part.patch, part.function) = drawn(&mut random);
        part.channel = Index::new(random.below(16)).expect("a channel");
        part.lowest_key = Index::new(random.below(128)).expect("a key");
        part.note_shift = NoteShift::new(f64::from(random.below(49)) - 24.0).expect("a number of keys");
        if !part.patch.user_graph.is_played() {
            algorithms[usize::from(part.patch.voice.algorithm.step())] = true;
        }
        assert!(compiler.compile(&part, &mut into));
        let anew = CompiledPart::new(&part, &configuration);
        assert_alike(&into, &anew, "a part in another's room");
        assert_eq!(into.patch.operators.as_ptr(), place);
    }
    assert_eq!(algorithms, [true; 32]);
}

#[test]
fn a_part_without_the_room_stays_as_it_was() {
    // One whose plan has room for five operators.
    let configuration = configured(&settings());
    let mut compiler = Compiler::new(&configuration);
    let part = Part::initial(true);
    let mut small = CompiledPart::new(&part, &configuration);
    small.patch.plan = Plan::new(&Graph::new(5, [], [0]).expect("a graph")).expect("memory");
    let mut into = small.clone();
    assert!(!compiler.compile(&part, &mut into));
    assert_eq!(into, small);
    // Nor has a part whose operators' room is gone.
    let mut bare = CompiledPart::new(&part, &configuration);
    bare.patch.operators = Vec::new();
    let mut into = bare.clone();
    assert!(!compiler.compile(&part, &mut into));
    assert_eq!(into, bare);
}

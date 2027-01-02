// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! One voice (docs/MATH.md §1, §13) against the laws that it composes, each
//! of which its own tests check against its references: its phases against
//! its operators' frequencies of §2.2–§2.4 in the ratio and the fixed mode,
//! within a bound from rounding analysis, and against OSC KEY SYNC and each
//! `osc.free_phase_start` at its key-ons; the amplitude modulation and the EG
//! bias from its part's LFO and from its own under `lfo.scope = voice`, and
//! its switches' factors; its end (§13.3); a voice taken while it sounds and a new one, its
//! envelopes and its feedback; what a change of its patch does to its levels, its key, its
//! switches and its LFO (§4.7, §8.3); and the carriers' normalization (§14). Its output is asked of
//! `tests/signal.rs`.

mod common;

use core::cell::RefCell;
use core::f64::consts::LOG10_2;

use common::roundings::STEPS;
use common::{levels_near, near, on_circle};
use keptone_engine::compile::CompiledPatch;
use keptone_engine::configuration::Configuration;
use keptone_engine::control::{Limited, amplitude_sensitivity, kept, lowering, modulation};
use keptone_engine::eg::envelope::{Envelope, Stage};
use keptone_engine::eg::{END, rate, speed};
use keptone_engine::level::{distance, envelope as envelope_level, gain, keyboard_scaling, offset, total};
use keptone_engine::lfo::{Clock, Lfo};
use keptone_engine::numbers::Paths;
use keptone_engine::peg;
use keptone_engine::pitch::{TwelveTet, detune, transposed_key};
use keptone_engine::portamento::Portamento;
use keptone_engine::positions::{Depths, Pace, Way, Ways};
use keptone_engine::random::{self, Streams};
use keptone_engine::time::{Instant, Quantum};
use keptone_engine::tuning::Tuning;
use keptone_engine::voice::{Context, Desk, Gains, Note, Voice};
use keptone_math::eft::two_product;
use keptone_math::{MinMax, exp2, log2, sin2pi};
use keptone_model::function::Function;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Curve, Mode, Value as Parameter, Wave};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The engine's rate of these tests.
const RATE: f64 = 48_000.0;

/// What an engine at that rate says of its LFOs at the defaults.
const CLOCK: Clock = Clock {
    sample_rate: RATE,
    steps: 1 << 20,
};

/// Settings at their defaults but for positions that are there at once, and for some changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    let plain = [("control.glide_s", Value::Number(0.0))];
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

/// A count of samples below 2³² as a binary64.
fn count(samples: u64) -> f64 {
    f64::from(u32::try_from(samples).expect("a short test"))
}

/// The distance between two phases on the circle, in turns.
fn apart(a: f64, b: f64) -> f64 {
    let difference = a - b;
    (difference - difference.round()).abs()
}

/// The fraction of n·step, from the exact product: within 2u of it.
fn fraction(step: f64, samples: u64) -> f64 {
    let (high, low) = two_product(step, count(samples));
    let part = (high - high.floor()) + low;
    part - part.floor()
}

/// No number of a part's that goes along a host's line.
static RESTING: Paths = Paths::NONE;

/// Gains of 1 that hold still.
const STILL: Gains<'static> = Gains {
    output: &Way::still(1.0),
    volume: &Way::still(1.0),
    expression: &Way::still(1.0),
};

/// A voice over time by whole samples.
trait Along {
    /// Takes it on over a sample from one.
    fn advance(&mut self, from: Instant, context: &Context<'_>);

    /// Whether its note is over by an instant.
    fn ended(&self, at: Instant) -> bool;

    /// The sum of its carriers at the instant to which it has come, from the operators' probes,
    /// each modulated by those with higher numbers, without feedback.
    fn output(&self, at: Instant, context: &Context<'_>) -> f64;
}

impl Along for Voice {
    fn advance(&mut self, from: Instant, context: &Context<'_>) {
        thread_local! {
            static DESK: RefCell<Desk> = RefCell::new(Desk::new(6, 240.0, 1.0).expect("memory"));
        }
        let quantum = Quantum::of(from.sample());
        let place = quantum.place(from);
        let mut left = u64::MAX;
        DESK.with_borrow_mut(|desk| {
            self.sound(quantum, (place, place + 1.0), context, (desk, &mut left), |_, _| {});
        });
    }

    fn ended(&self, at: Instant) -> bool {
        self.ending().is_some_and(|end| end <= at)
    }

    fn output(&self, at: Instant, context: &Context<'_>) -> f64 {
        let plan = self.graph();
        let mut outputs = [0.0; 6];
        for k in (0..6).rev() {
            let probe = self.probe(k, at, context).expect("a probe");
            let heard = plan.modulators(k);
            let turns = heard.fold(probe.phase, |sum, (from, _)| sum + outputs[from]);
            outputs[k] = probe.gain * sin2pi(turns);
        }
        plan.carriers().iter().map(|&k| outputs[k]).sum()
    }
}

/// What a voice's part gives it, the part's LFO from sample 0 on.
struct Rig {
    configuration: Configuration,
    tuning: Tuning,
    lfo: Lfo,
    patch: CompiledPatch,
    streams: Streams,
    note_shift: f64,
    bend: f64,
    master_tune: f64,
    depths: Depths,
}

impl Rig {
    /// A part of a patch in settings changed so.
    fn new(changes: &[(&str, Value)], patch: &Patch) -> Self {
        let configuration = Configuration::new(&settings(changes), RATE).expect("a configuration");
        let streams = Streams::of(configuration.lfo_seed, 0);
        let patch = CompiledPatch::new(patch, &Function::initial(), &configuration);
        let lfo = Lfo::new(
            Instant::at(0),
            (patch.lfo.speed, patch.lfo.delay),
            CLOCK,
            streams.part,
            0,
        );
        Self {
            tuning: Tuning::equal(configuration.a4_hz),
            configuration,
            lfo,
            patch,
            streams,
            note_shift: 0.0,
            bend: 0.0,
            master_tune: 0.0,
            depths: Depths::NONE,
        }
    }

    /// What a voice takes from it.
    fn context(&self) -> Context<'_> {
        Context {
            patch: &self.patch,
            configuration: &self.configuration,
            tuning: &self.tuning,
            gains: STILL,
            lfo: &self.lfo,
            note_shift: self.note_shift,
            depths: self.depths,
            ways: Ways::STILL,
            bend: self.bend,
            master_tune: self.master_tune,
            streams: self.streams,
            slopes: None,
            hosted: &RESTING,
        }
    }

    /// The key k′ of a key (MATH §2.1).
    fn transposed(&self, key: f64) -> f64 {
        transposed_key(
            key,
            self.patch.transpose,
            self.note_shift,
            self.configuration.transpose_octave,
            TwelveTet::PERIOD,
        )
    }

    /// An operator's offset at a scaling key and a velocity (MATH §3.2).
    fn offset(&self, k: usize, key: f64, velocity: f64) -> Option<f64> {
        let operator = &self.patch.operators[k];
        let scaling = keyboard_scaling(distance(key, operator.break_point), operator.left, operator.right);
        offset(operator.output_level, scaling, operator.velocity_sensitivity, velocity)
    }
}

/// A note.
const fn note(key: f64, velocity: f64, per_note: f64) -> Note {
    Note {
        key,
        velocity,
        per_note,
    }
}

/// A voice of six operators from sample 0 on.
fn new_voice() -> Voice {
    Voice::new(6, Instant::at(0)).expect("memory")
}

/// Takes a voice on over the sample up to n.
fn step(voice: &mut Voice, context: &Context<'_>, n: u64) {
    voice.advance(Instant::at(n - 1), context);
}

/// A bound of the difference between a phase after n samples and n times the
/// increment that the test computes, step: each of the two pitches, the
/// voice's and the test's, sums at most five terms whose partial sums lie
/// within M of 0, each rounding within u·M, log₂ 440's 0.504 ulp and 12-TET's
/// twelfth within 3u·M more, so within 8u·M each; their exponentials differ
/// by ln 2·16u·M < 12u·M relatively, beside the voice's increment's 12u
/// (`linear_increment`), its ratio's quotient by the rate, u, and the test's
/// exp2, product and quotient, 4u: within (12M + 17)u·step a sample. The
/// phase's two-sums keep the voice's sum within 2⁻⁵³ + n·2⁻¹⁰⁵ of the sum of
/// its increments, and the test's fraction lies within 2u of n·step.
fn phase_bound(step: f64, samples: u64, magnitude: f64) -> f64 {
    count(samples) * step * (12.0 * magnitude + 17.0) * U + 4.0 * U
}

#[test]
fn the_phases_run_at_their_operators_frequencies() {
    let mut patch = Patch::init();
    patch.voice.transpose = value(26.0);
    patch.voice.pitch_envelope.levels = [value(60.0); 4];
    patch.voice.algorithm = Algorithm::new(1).expect("an algorithm");
    let ratio_operator = &mut patch.voice.operators[0];
    ratio_operator.coarse = value(2.0);
    ratio_operator.fine = value(50.0);
    ratio_operator.detune = value(10.0);
    let fixed_operator = &mut patch.voice.operators[1];
    fixed_operator.mode = Mode::Fixed;
    fixed_operator.coarse = value(1.0);
    fixed_operator.fine = value(30.0);
    fixed_operator.output_level = value(60.0);
    let mut rig = Rig::new(&[], &patch);
    rig.note_shift = -1.0;
    rig.bend = 1.5;
    rig.master_tune = 0.02;
    let context = rig.context();
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note(60.0, 100.0, 0.25), Portamento::Still, 0, &context);
    let samples = 4800;
    for n in 1..=samples {
        step(&mut voice, &context, n);
    }
    // k′ = 60 + 2 − 1; the bend and the per-note pitch in octaves.
    assert_eq!(voice.transposed(), 61.0);
    let key = log2(440.0) + (61.0 - 69.0) / 12.0;
    let moved = (1.5 + 0.25) / 12.0;
    let ratio_pitch = key + detune(10.0, key) + moved + 0.02 + peg::level(60.0);
    let fixed_pitch = rig.patch.operators[1].fixed_pitch + moved;
    let at = Instant::at(samples);
    for (k, ratio, pitch) in [(0, 3.0, ratio_pitch), (1, 1.0, fixed_pitch)] {
        let step = ratio * exp2(pitch) / RATE;
        let probe = voice.probe(k, at, &context).expect("a probe");
        let magnitude = log2(440.0).at_least(pitch.abs()) + 1.0;
        let error = apart(probe.phase, fraction(step, samples));
        let bound = phase_bound(step, samples, magnitude);
        println!("operator {k}'s phase: {:.3} of its bound", error / bound);
        assert!(error <= bound, "operator {k}: {error:e} > {bound:e}");
        // The probe's pitch: the same sums in two orders.
        assert!(
            (probe.pitch - pitch).abs() <= 16.0 * U * magnitude,
            "operator {k}'s pitch"
        );
    }
}

/// A patch whose OP1 holds its level after a fast attack and falls fast after
/// its key-off, with OSC KEY SYNC as given.
fn held(sync: bool) -> Patch {
    let mut patch = Patch::init();
    patch.voice.oscillator_sync = sync;
    for operator in &mut patch.voice.operators {
        operator.output_level = value(90.0);
        operator.envelope.rates = [value(99.0); 4];
        operator.envelope.levels = [value(99.0), value(99.0), value(99.0), value(0.0)];
    }
    patch
}

/// Runs a voice from sample `from` up to and with `to`, or up to the sample by which it has ended
/// where it ends, which it gives.
fn run(voice: &mut Voice, context: &Context<'_>, from: u64, to: u64) -> Option<u64> {
    for n in from..=to {
        step(voice, context, n);
        if voice.ended(Instant::at(n)) {
            return Some(n);
        }
    }
    None
}

#[test]
fn a_key_on_starts_the_phases_as_key_sync_and_the_free_start_say() {
    let note = note(69.0, 100.0, 0.0);
    // OSC KEY SYNC on: 0 at every key-on, a sounding voice's too.
    let rig = Rig::new(&[], &held(true));
    let context = rig.context();
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note, Portamento::Still, 0, &context);
    run(&mut voice, &context, 1, 100);
    voice.key_on(Instant::at(100), note, Portamento::Still, 1, &context);
    for k in 0..6 {
        assert_eq!(voice.probe(k, Instant::at(100), &context).expect("a probe").phase, 0.0);
    }
    // Off, `continue`: 0 at the first note, on from where it is for a voice taken
    // while it sounds, and run on from its end at its last speed.
    let rig = Rig::new(&[], &held(false));
    let context = rig.context();
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note, Portamento::Still, 0, &context);
    assert_eq!(voice.probe(0, Instant::at(0), &context).expect("a probe").phase, 0.0);
    run(&mut voice, &context, 1, 100);
    let sounding = voice.probe(0, Instant::at(100), &context).expect("a probe").phase;
    assert!(sounding.abs() > 0.0);
    voice.key_on(Instant::at(100), note, Portamento::Still, 1, &context);
    let phase = voice.probe(0, Instant::at(100), &context).expect("a probe").phase;
    assert!(on_circle(phase, sounding) <= f64::EPSILON);
    run(&mut voice, &context, 101, 200);
    voice.key_off(Instant::at(200), &context);
    let end = run(&mut voice, &context, 201, 2000).expect("an end");
    let ending = voice.ending().expect("an end");
    let last = voice.probe(0, Instant::at(end), &context).expect("a probe").phase;
    // An ended voice does not move.
    run(&mut voice, &context, end + 1, end + 50);
    let phase = voice.probe(0, Instant::at(end), &context).expect("a probe").phase;
    assert!(on_circle(phase, last) <= f64::EPSILON);
    let gap = 12_345;
    voice.key_on(Instant::at(end + gap), note, Portamento::Still, 2, &context);
    let phase = voice.probe(0, Instant::at(end + gap), &context).expect("a probe").phase;
    let step = 440.0 / RATE;
    // The run-on's own error, 3u + 2u²·step·gap, and the increment's against
    // the test's, as phase_bound derives it, over the gap.
    let bound = phase_bound(step, gap, log2(440.0) + 1.0) + 4.0 * U;
    let error = apart(phase, last + step * Instant::at(end + gap).samples_since(ending));
    println!("the run-on: {:.3} of its bound", error / bound);
    assert!(error <= bound);
    // `zero` and `random`.
    for (start, choice) in [("zero", 1), ("random", 2)] {
        let rig = Rig::new(&[("osc.free_phase_start", Value::Choice(choice))], &held(false));
        let context = rig.context();
        let mut voice = new_voice();
        for (nth, at) in [(0, 0), (7, 100)] {
            voice.key_on(Instant::at(at), note, Portamento::Still, nth, &context);
            for k in 0..6 {
                let phase = voice.probe(k, Instant::at(at), &context).expect("a probe").phase;
                let expected = if choice == 1 {
                    0.0
                } else {
                    let stream = Streams::note(rig.streams.phases, nth);
                    random::phase(random::value(stream, u64::try_from(k + 1).expect("an operator")))
                };
                let apart = on_circle(phase, expected);
                assert!(apart <= f64::EPSILON, "{start}, note {nth}, operator {k}");
            }
            run(&mut voice, &context, at + 1, at + 100);
        }
    }
}

/// A patch whose OP1 moves through every segment with a rate scaling, a
/// keyboard scaling on both sides and a velocity sensitivity, under a pitch
/// envelope that moves its rates' key and an LFO that moves its pitch.
fn scaled() -> Patch {
    let mut patch = Patch::init();
    patch.voice.transpose = value(27.0);
    patch.voice.pitch_envelope.rates = [value(70.0), value(60.0), value(50.0), value(80.0)];
    patch.voice.pitch_envelope.levels = [value(60.0), value(40.0), value(55.0), value(50.0)];
    patch.voice.lfo.speed = value(50.0);
    patch.voice.lfo.pitch_depth = value(40.0);
    let operator = &mut patch.voice.operators[0];
    operator.envelope.rates = [value(60.0), value(40.0), value(50.0), value(70.0)];
    operator.envelope.levels = [value(99.0), value(70.0), value(80.0), value(0.0)];
    operator.rate_scaling = value(5.0);
    operator.break_point = value(50.0);
    operator.left_depth = value(40.0);
    operator.left_curve = Curve::NegativeExponential;
    operator.right_depth = value(60.0);
    operator.right_curve = Curve::PositiveLinear;
    operator.velocity_sensitivity = value(4.0);
    operator.output_level = value(95.0);
    patch
}

/// The velocity of the notes that the scaled patch plays.
const VELOCITY: f64 = 80.0;

/// A patch with the amplitude modulation on OP1, its LFO at a speed, a delay
/// and a wave.
fn modulated(delay: f64, wave: Wave, sync: bool) -> Patch {
    let mut patch = held(true);
    patch.voice.lfo.speed = value(60.0);
    patch.voice.lfo.delay = value(delay);
    patch.voice.lfo.wave = wave;
    patch.voice.lfo.sync = sync;
    patch.voice.lfo.amplitude_depth = value(70.0);
    patch.voice.operators[0].amplitude_sensitivity = value(3.0);
    patch
}

/// OP1's gain against its level lowered by the amplitude modulation and the
/// EG bias from an LFO's fade and wave at each instant.
fn modulation_follows(rig: &Rig, voice: &mut Voice, from: u64, to: u64, lfo: impl Fn(Instant) -> (f64, f64)) {
    let context = rig.context();
    let patch = &rig.patch;
    for n in from..=to {
        step(voice, &context, n);
        let at = Instant::at(n);
        let probe = voice.probe(0, at, &context).expect("a probe");
        let (fade, wave) = lfo(at);
        let depth = modulation(patch.lfo.amplitude_depth, fade, rig.depths.amplitude);
        let kept = kept(rig.depths.bias, depth, wave);
        let lowered = lowering(rig.configuration.am_max_steps, amplitude_sensitivity(3.0), kept);
        let expected = gain(probe.level.expect("a level") - lowered);
        assert!((probe.gain - expected).abs() <= 2e-9 * expected, "sample {n}");
    }
}

#[test]
fn the_amplitude_modulation_follows_the_part_s_lfo_or_the_voice_s() {
    let note = note(64.0, 100.0, 0.0);
    // The part's LFO.
    let mut rig = Rig::new(&[], &modulated(0.0, Wave::Triangle, true));
    rig.depths.amplitude = Limited {
        value: 0.1,
        on_scale: 0.1,
    };
    rig.depths.bias = Limited {
        value: 0.2,
        on_scale: 0.2,
    };
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note, Portamento::Still, 0, &rig.context());
    modulation_follows(&rig, &mut voice, 1, 2000, |at| {
        (rig.lfo.fade(at), rig.lfo.wave(at, Wave::Triangle))
    });
    // The voice's own, with LFO SYNC: from phase 0 and the delay's start at each
    // key-on, its values from the note's own stream from the voices'; DELAY 5
    // waits 2200 samples and rises over 2200 more, which the windows pass.
    let scope = [("lfo.scope", Value::Choice(1))];
    for wave in [Wave::Triangle, Wave::SampleAndHold] {
        let rig = Rig::new(&scope, &modulated(5.0, wave, true));
        let mut voice = new_voice();
        for (nth, from) in [(0_u64, 0_u64), (5, 8000)] {
            let at = Instant::at(from);
            voice.key_on(at, note, Portamento::Still, nth, &rig.context());
            let stream = Streams::note(rig.streams.voices, nth);
            let mut own = Lfo::new(at, (rig.patch.lfo.speed, 5.0), CLOCK, stream, 0);
            own.key_on(at, false);
            modulation_follows(&rig, &mut voice, from + 1, from + 7999, |at| {
                (own.fade(at), own.wave(at, wave))
            });
        }
    }
    // Without it: the part's phase, its values counted from the key-on in the
    // note's own stream, the delay from the key-on.
    for wave in [Wave::Triangle, Wave::SampleAndHold] {
        let rig = Rig::new(&scope, &modulated(5.0, wave, false));
        let mut voice = new_voice();
        // At sample 30 000 the part's LFO has drawn six values.
        let (nth, from) = (3, 30_000);
        let at = Instant::at(from);
        assert_eq!(rig.lfo.draws(at), 6);
        // The voice's LFO starts only at its key-on.
        run(&mut voice, &rig.context(), 1, from);
        voice.key_on(at, note, Portamento::Still, nth, &rig.context());
        let mut fade = Lfo::new(at, (0.0, 5.0), CLOCK, 0, 0);
        fade.key_on(at, false);
        let first = rig.lfo.draws(at);
        let lfo = |instant: Instant| {
            let shape = if wave == Wave::SampleAndHold {
                let draws = rig.lfo.draws(instant).wrapping_sub(first);
                random::sample_hold(random::value(Streams::note(rig.streams.voices, nth), draws + 1))
            } else {
                rig.lfo.wave(instant, wave)
            };
            (fade.fade(instant), shape)
        };
        modulation_follows(&rig, &mut voice, from + 1, from + 8000, lfo);
    }
}

#[test]
fn switches_ramp_their_operators_gains() {
    // Algorithm 16's one carrier, OP1, falls slowly after its key-off.
    let mut patch = held(true);
    patch.voice.algorithm = Algorithm::new(16).expect("an algorithm");
    patch.voice.operators[0].envelope.rates[3] = value(30.0);
    let rig = Rig::new(&[], &patch);
    let context = rig.context();
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note(60.0, 100.0, 0.0), Portamento::Still, 0, &context);
    run(&mut voice, &context, 1, 100);
    // Off over param.level_glide_s, 96 samples at 48 kHz, from 1.
    let glide = rig.configuration.level_glide_s * RATE;
    voice.switch(Instant::at(100), 0, false, &context);
    let factor = |voice: &Voice, n: u64| {
        let probe = voice.probe(0, Instant::at(n), &context).expect("a probe");
        let expected = gain(probe.level.expect("a level"));
        (probe.gain, expected)
    };
    for n in 101..=140 {
        step(&mut voice, &context, n);
        let (actual, full) = factor(&voice, n);
        assert_eq!(
            actual,
            full * (1.0 - count(n - 100) / glide).at_least(0.0),
            "sample {n}"
        );
    }
    // On again from where it is; a switch to where it moves changes nothing.
    voice.switch(Instant::at(140), 0, true, &context);
    let from = (1.0 - 40.0 / glide).at_least(0.0);
    for n in 141..=300 {
        step(&mut voice, &context, n);
        if n == 150 {
            voice.switch(Instant::at(n), 0, true, &context);
        }
        let (actual, full) = factor(&voice, n);
        assert_eq!(
            actual,
            full * (from + count(n - 140) / glide).at_most(1.0),
            "sample {n}"
        );
    }
    // A held voice does not end, though its carrier is off, its factor at 0;
    // released, it ends where the factor reaches 0, its envelope still far above the level at
    // which a note is over.
    voice.switch(Instant::at(300), 0, false, &context);
    for n in 301..=500 {
        step(&mut voice, &context, n);
        assert!(!voice.ended(Instant::at(n)), "sample {n}");
        let (actual, full) = factor(&voice, n);
        assert_eq!(
            actual,
            full * (1.0 - count(n - 300) / glide).at_least(0.0),
            "sample {n}"
        );
    }
    voice.switch(Instant::at(500), 0, true, &context);
    run(&mut voice, &context, 501, 700);
    voice.switch(Instant::at(700), 0, false, &context);
    voice.key_off(Instant::at(710), &context);
    for n in 701..=900 {
        step(&mut voice, &context, n);
        let off = n >= 796;
        assert_eq!(voice.ended(Instant::at(n)), off, "sample {n}");
    }
    // An operator switched off in its patch is off from its voice's first note.
    let mut patch = held(true);
    patch.voice.operators[0].on = false;
    let rig = Rig::new(&[("param.level_glide_s", Value::Number(0.0))], &patch);
    let context = rig.context();
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note(60.0, 100.0, 0.0), Portamento::Still, 0, &context);
    for n in 1..=50 {
        step(&mut voice, &context, n);
        assert_eq!(voice.probe(0, Instant::at(n), &context).expect("a probe").gain, 0.0);
        assert!(voice.probe(1, Instant::at(n), &context).expect("a probe").gain > 0.0);
    }
    // With no glide, a switch acts at once.
    voice.switch(Instant::at(50), 0, true, &context);
    let probe = voice.probe(0, Instant::at(50), &context).expect("a probe");
    assert!(near(probe.gain, gain(probe.level.expect("a level")), 1024.0));
}

#[test]
fn a_voice_ends_once_its_carriers_have_ended() {
    // Algorithm 5's carriers OP1, OP3 and OP5 fall after the key-off at rates that differ, OP5
    // the slowest; the voice ends at the instant at which that one's level comes to 320 dB below
    // a gain of 1 (MATH §13.3), from full scale at its speed.
    let mut patch = held(true);
    patch.voice.algorithm = Algorithm::new(5).expect("an algorithm");
    for (k, rate) in [(0, 80.0), (2, 70.0), (4, 60.0)] {
        patch.voice.operators[k].envelope.rates[3] = value(rate);
    }
    let rig = Rig::new(&[], &patch);
    let context = rig.context();
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note(60.0, 100.0, 0.0), Portamento::Still, 0, &context);
    run(&mut voice, &context, 1, 1000);
    let from = voice
        .probe(4, Instant::at(1000), &context)
        .and_then(|probe| probe.level)
        .expect("a level");
    voice.key_off(Instant::at(1000), &context);
    let ended = run(&mut voice, &context, 1001, 1_000_000).expect("an end");
    let settings = &rig.configuration.envelope;
    let a_sample = speed(rate(60.0, 0.0, 60.0), settings.clock_hz, settings.rate_law) / RATE;
    let expected = (from - 256.0 * (14.0 - 320.0 / (20.0 * LOG10_2))) / a_sample;
    let ending = voice.ending().expect("an end").samples_since(Instant::at(1000));
    // The level's and the constant's roundings, some 10⁻¹¹ steps, over the speed, and a place of a
    // quantum.
    assert!(
        (ending - expected).abs() <= 1e-10 / a_sample,
        "{ending}, not {expected}"
    );
    assert!(ended > 2000, "{ended}");
}

/// An envelope that falls toward silence goes on far below the DX7's floor, and one whose target
/// is then a level just above 0 rises to it from there by the law of an attack, where
/// `eg.attack_jump` is off (MATH §4.3, §4.6): however little a gain that is, down to the least that
/// binary64 holds, a quantum on its way takes no more panels than one for every few octaves that it
/// moves by, which are some hundreds where it comes up from the lowest.
#[test]
fn a_rise_from_far_below_the_floor_takes_no_more_panels_than_another() {
    // OP1 sounds throughout, and OP2 falls to silence from the key-off on.
    let mut patch = held(true);
    patch.voice.algorithm = Algorithm::new(32).expect("an algorithm");
    patch.voice.operators[0].envelope.levels[3] = value(99.0);
    for operator in &mut patch.voice.operators[2..] {
        operator.on = false;
    }
    let jumps = [("eg.attack_jump", Value::Switch(false))];
    let rig = Rig::new(&jumps, &patch);
    let silent = rig.context();
    let offset = rig.offset(1, 60.0, 100.0).expect("an offset");
    let mut desk = Desk::new(6, 240.0, 1.0).expect("memory");
    let mut lowest = 0.0_f64;
    for (down, target) in [(70, 1e-9), (100, 1e-12), (400, 1e-60), (1000, 1e-150), (1200, 1e-290)] {
        patch.voice.operators[1].envelope.levels[3] = value(target);
        let faint = Rig::new(&jumps, &patch);
        let faint = faint.context();
        let mut voice = new_voice();
        voice.key_on(Instant::at(0), note(60.0, 100.0, 0.0), Portamento::Still, 0, &silent);
        let (released, changed) = (20, 20 + down);
        let level = |voice: &Voice, at: Instant| voice.probe(1, at, &faint).and_then(|probe| probe.level);
        for number in 0..changed + 100 {
            let at = Instant::at(number * Quantum::LENGTH);
            if number == released {
                voice.key_off(at, &silent);
            }
            if number == changed {
                let from = level(&voice, at).expect("a level");
                lowest = lowest.at_most(from);
                voice.change(at, &silent, &faint);
                let to = total(envelope_level(target).expect("a level"), offset);
                assert!(from < to - 256.0, "{down}: {from} from {to}");
            }
            let context = if number < changed { &silent } else { &faint };
            let mut left = 1000;
            let whole = (0.0, Quantum::END);
            voice.sound(
                Quantum::of(at.sample()),
                whole,
                context,
                (&mut desk, &mut left),
                |_, _| {},
            );
            let taken = 1000 - left;
            assert!(taken <= 200, "{down} quanta down, quantum {number}: {taken} panels");
        }
    }
    assert!(lowest < -256.0 * 900.0, "{lowest}");
}

#[test]
fn the_carriers_sum_is_normalised_by_their_count() {
    let mut patch = held(true);
    patch.voice.algorithm = Algorithm::new(5).expect("an algorithm");
    let mut outputs = Vec::new();
    for choice in 0..3 {
        let rig = Rig::new(&[("output.carrier_normalization", Value::Choice(choice))], &patch);
        let context = rig.context();
        let mut voice = new_voice();
        voice.key_on(Instant::at(0), note(57.0, 100.0, 0.0), Portamento::Still, 0, &context);
        // What it gives at the nodes of its panels, the same ones under each choice.
        let mut desk = Desk::new(6, 240.0, 1.0).expect("memory");
        let (mut given, mut left) = (Vec::new(), u64::MAX);
        for first in (0..160).step_by(16) {
            let whole = (0.0, Quantum::END);
            voice.sound(
                Quantum::of(first),
                whole,
                &context,
                (&mut desk, &mut left),
                |_, values| {
                    given.extend_from_slice(values.as_flattened());
                },
            );
        }
        outputs.push(given);
    }
    let carriers: f64 = 3.0;
    for ((none, count), sqrt) in outputs[0].iter().zip(&outputs[1]).zip(&outputs[2]) {
        assert!((count - none / carriers).abs() <= 1e-9);
        assert!((sqrt - none / carriers.sqrt()).abs() <= 1e-9);
    }
    assert!(outputs[0].iter().any(|output| output.abs() > 0.5));
}

/// The held patch with FB 7, whose loop at OP6 lags, and OP6 holding its level after its
/// key-off, while the carriers OP1 and OP3 fall fast.
fn fed_back() -> Patch {
    let mut patch = held(true);
    patch.voice.feedback = value(7.0);
    patch.voice.operators[5].envelope.levels[3] = value(99.0);
    patch
}

#[test]
fn a_voice_taken_while_it_sounds_goes_on_and_a_new_one_starts_anew() {
    // OP6's loop lags (MATH §9.5): it takes κ times the Y that its lag has come to.
    let rig = Rig::new(&[], &fed_back());
    let context = rig.context();
    let note = note(60.0, 100.0, 0.0);
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), note, Portamento::Still, 0, &context);
    run(&mut voice, &context, 1, 200);
    // Taken while it sounds: its levels go on from where they are, and OP6's
    // feedback from its Y, its phase 0 by OSC KEY SYNC.
    let at = Instant::at(200);
    let lagged = voice.loops().lagged(5).expect("OP6's loop");
    assert!(lagged.abs() > 0.01, "{lagged}");
    let levels: Vec<_> = (0..6)
        .map(|k| voice.probe(k, at, &context).expect("a probe").level)
        .collect();
    voice.key_on(at, note, Portamento::Still, 1, &context);
    for (k, level) in levels.iter().enumerate() {
        let after = voice.probe(k, at, &context).expect("a probe").level;
        assert!(levels_near(after, *level, STEPS), "operator {k}");
    }
    assert_eq!(voice.loops().lagged(5), Some(lagged));
    // Ended while OP6 still sounds, then a new voice: its envelopes from T(L4)
    // at their offsets, as envelopes driven apart start, and OP6's feedback
    // anew.
    voice.key_off(Instant::at(300), &context);
    let ended = run(&mut voice, &context, 201, 100_000).expect("an end");
    assert!(voice.loops().lagged(5).is_some_and(|lagged| lagged.abs() > 0.01));
    let at = Instant::at(ended + 10);
    voice.key_on(at, note, Portamento::Still, 2, &context);
    let key = rig.transposed(60.0);
    for k in 0..6 {
        let parameters = &rig.patch.operators[k].envelope;
        let offset = rig.offset(k, key, 100.0).expect("an offset");
        let mut envelope = Envelope::new(parameters, offset, at);
        envelope.key_on(at, parameters, &rig.configuration.envelope, key, offset);
        let level = voice.probe(k, at, &context).expect("a probe").level;
        assert!(levels_near(level, envelope.level(at, offset), STEPS), "operator {k}");
    }
    assert_eq!(voice.loops().lagged(5), Some(0.0));
}

#[test]
fn a_voice_without_room_for_its_patch_does_nothing() {
    assert!(Voice::new(usize::MAX, Instant::at(0)).is_none());
    let rig = Rig::new(&[], &held(true));
    let context = rig.context();
    let mut voice = Voice::new(5, Instant::at(0)).expect("memory");
    voice.key_on(Instant::at(0), note(60.0, 100.0, 0.0), Portamento::Still, 0, &context);
    assert!(voice.note().is_none() && !voice.held());
    let mut given = 0;
    let (mut desk, mut left) = (Desk::new(6, 240.0, 1.0).expect("memory"), u64::MAX);
    let whole = (0.0, Quantum::END);
    voice.sound(Quantum::of(0), whole, &context, (&mut desk, &mut left), |_, _| {
        given += 1;
    });
    assert_eq!(given, 0);
    assert!(voice.probe(0, Instant::at(1), &context).is_none());
}

#[test]
fn a_per_note_pitch_moves_the_pitch_and_under_pitch_the_scaling() {
    // OP1 under the scaled patch with its pitch envelope and LFO still: a
    // per-note pitch of 12 keys given in its hold moves its pitch by an octave
    // under every scaling.key, and its level by the offset's change between
    // the scaling keys k′ and k′ + 12, on the right of the break point, under
    // `pitch` alone, the other two keeping the onset's scaling key (MATH §2.6).
    let mut patch = scaled();
    patch.voice.pitch_envelope.levels = [value(50.0); 4];
    patch.voice.lfo.pitch_depth = value(0.0);
    // At output level 60 the scaling stays below the level's limit (§0.7).
    patch.voice.operators[0].output_level = value(60.0);
    for choice in 0..3 {
        let rig = Rig::new(&[("scaling.key", Value::Choice(choice))], &patch);
        let context = rig.context();
        let mut voice = new_voice();
        voice.key_on(
            Instant::at(0),
            note(80.0, VELOCITY, 0.0),
            Portamento::Still,
            0,
            &context,
        );
        run(&mut voice, &context, 1, 3000);
        let at = Instant::at(3000);
        let before = voice.probe(0, at, &context).expect("a probe");
        voice.set_per_note(12.0, &context);
        let after = voice.probe(0, at, &context).expect("a probe");
        assert!(
            (after.pitch - before.pitch - 1.0).abs() <= 32.0 * U * after.pitch.abs(),
            "{choice}"
        );
        let (before, after) = (before.level.expect("a level"), after.level.expect("a level"));
        if choice == 2 {
            let key = rig.transposed(80.0);
            let moved = rig.offset(0, key + 12.0, VELOCITY).expect("an offset")
                - rig.offset(0, key, VELOCITY).expect("an offset");
            assert!(moved != 0.0);
            // Each level rounds within u of itself, and so do the differences.
            assert!((after - before - moved).abs() <= 4.0 * U * after.abs().at_least(before.abs()));
        } else {
            assert!((after - before).abs() <= STEPS, "{choice}");
        }
    }
}

/// The held patch with OP1's output level at a value.
fn leveled(level: f64) -> Patch {
    let mut patch = held(true);
    patch.voice.operators[0].output_level = value(level);
    patch
}

/// A bound of the difference between a level T that a ramp moves and the
/// test's sum: the ramp's difference d and its share (1 − r)d, its target's
/// sum and the level's two sums round within u each of magnitudes below M, r
/// within 2u of itself, and the test's own sum and product within 2u·M:
/// within 9u·M.
fn ramp_bound(magnitude: f64) -> f64 {
    9.0 * U * magnitude
}

#[test]
fn a_change_ramps_each_operator_s_offset_in_t() {
    // OP1 held at L3, its envelope's own level still, under param.level_glide_s
    // of 0.01 s, 480 samples. From OL 90 to 70 its T moves linearly from the
    // one to the other; a change of its rates in the middle leaves the ramp as
    // it was; to OL 0, at which it falls silent, from where the ramp had come
    // linearly to the level at which a note is over, silent from that ramp's end on;
    // and back to OL 90 from the end level.
    // The rigs of OL 90, 70, 70 with R4 at 50, 0 and 90.
    let rigs_in = |changes: &[(&str, Value)]| -> Vec<Rig> {
        [90.0, 70.0, 70.0, 0.0, 90.0]
            .iter()
            .enumerate()
            .map(|(k, &level)| {
                let mut patch = leveled(level);
                if k == 2 {
                    patch.voice.operators[0].envelope.rates[3] = value(50.0);
                }
                Rig::new(changes, &patch)
            })
            .collect()
    };
    let rigs = rigs_in(&[("param.level_glide_s", Value::Number(0.01))]);
    let context = |k: usize| Context {
        patch: &rigs[k].patch,
        ..rigs[0].context()
    };
    let glide = 0.01 * RATE;
    let end = END;
    let mut voice = new_voice();
    voice.key_on(
        Instant::at(0),
        note(60.0, 100.0, 0.0),
        Portamento::Still,
        0,
        &context(0),
    );
    run(&mut voice, &context(0), 1, 1000);
    assert_eq!(voice.stage(0), Some(Stage::Held));
    let level = |voice: &Voice, k: usize, n: u64| {
        voice
            .probe(0, Instant::at(n), &context(k))
            .and_then(|probe| probe.level)
    };
    let held = level(&voice, 0, 1000).expect("a level");
    let offsets = [0, 1].map(|k| rigs[k].offset(0, 60.0, 100.0).expect("an offset"));
    let moved = offsets[1] - offsets[0];
    let share = |from: u64, n: u64| (count(n - from) / glide).at_most(1.0);
    let check =
        |voice: &mut Voice, k: usize, range: core::ops::RangeInclusive<u64>, expected: &dyn Fn(u64) -> Option<f64>| {
            for n in range {
                if n > 1000 {
                    step(voice, &context(k), n);
                }
                match (level(voice, k, n), expected(n)) {
                    (Some(actual), Some(expected)) => assert!(
                        (actual - expected).abs() <= ramp_bound(4400.0),
                        "sample {n}: {actual} against {expected}"
                    ),
                    (actual, expected) => assert_eq!(actual, expected, "sample {n}"),
                }
            }
        };
    voice.change(Instant::at(1000), &context(0), &context(1));
    check(&mut voice, 1, 1000..=1100, &|n| Some(held + share(1000, n) * moved));
    voice.change(Instant::at(1100), &context(1), &context(2));
    check(&mut voice, 2, 1101..=1240, &|n| Some(held + share(1000, n) * moved));
    let reached = held + share(1000, 1240) * moved;
    voice.change(Instant::at(1240), &context(2), &context(3));
    check(&mut voice, 3, 1240..=1719, &|n| {
        Some(reached + share(1240, n) * (end - reached))
    });
    check(&mut voice, 3, 1720..=2000, &|_| None);
    voice.change(Instant::at(2000), &context(3), &context(4));
    check(&mut voice, 4, 2000..=2600, &|n| {
        Some(end + share(2000, n) * (held - end))
    });
    // With no glide, a change acts at once; a change to silence from below the
    // end level, too.
    let rigs = rigs_in(&[("param.level_glide_s", Value::Number(0.0))]);
    let context = |k: usize| Context {
        patch: &rigs[k].patch,
        ..rigs[0].context()
    };
    let mut voice = new_voice();
    voice.key_on(
        Instant::at(0),
        note(60.0, 100.0, 0.0),
        Portamento::Still,
        0,
        &context(0),
    );
    run(&mut voice, &context(0), 1, 1000);
    voice.change(Instant::at(1000), &context(0), &context(1));
    let probe = voice.probe(0, Instant::at(1000), &context(1)).expect("a probe");
    assert!((probe.level.expect("a level") - (held + moved)).abs() <= ramp_bound(4400.0));
    voice.change(Instant::at(1000), &context(1), &context(3));
    assert_eq!(
        voice.probe(0, Instant::at(1000), &context(3)).expect("a probe").level,
        None
    );
}

#[test]
fn a_sample_takes_what_follows_the_segments_that_its_events_end() {
    // Levels below the attack's jump, T 1716, which a rise takes at once (MATH §4.3):
    // at OL 99, T is 1344, 1664, 1984 and 768 at L 20, 30, 40 and 10. At a key-on the
    // segments to 20 and to 30 are over at its instant, and the one to 40 starts at
    // the jump; at a key-off from there the fall to 10 starts; at a change to L4 25,
    // T 1472, once the level lies at 10, the segment to it is over at the change's
    // instant. The sample at each instant takes what follows them (§0.3).
    let patch = |levels: [f64; 4]| {
        let mut patch = leveled(99.0);
        for operator in &mut patch.voice.operators {
            operator.envelope.rates = [value(99.0); 4];
            operator.envelope.levels = levels.map(value);
        }
        patch
    };
    let rigs = [[20.0, 30.0, 40.0, 10.0], [20.0, 30.0, 40.0, 25.0]].map(|levels| Rig::new(&[], &patch(levels)));
    let [first, second] = &rigs;
    let level =
        |voice: &Voice, rig: &Rig, n: u64| voice.probe(0, Instant::at(n), &rig.context()).expect("a probe").level;
    let target = |level: f64| total(envelope_level(level).expect("a level"), 4064.0);
    assert_eq!(
        [20.0, 30.0, 40.0, 10.0, 25.0].map(target),
        [1344.0, 1664.0, 1984.0, 768.0, 1472.0]
    );
    let mut voice = new_voice();
    voice.key_on(
        Instant::at(0),
        note(60.0, 100.0, 0.0),
        Portamento::Still,
        0,
        &first.context(),
    );
    assert_eq!(level(&voice, first, 0), Some(1716.0));
    step(&mut voice, &first.context(), 1);
    assert!(level(&voice, first, 1) > Some(1716.0));
    run(&mut voice, &first.context(), 2, 2000);
    assert_eq!(level(&voice, first, 2000), Some(1984.0));
    voice.key_off(Instant::at(2000), &first.context());
    assert_eq!(level(&voice, first, 2000), Some(1984.0));
    run(&mut voice, &first.context(), 2001, 4000);
    assert_eq!(level(&voice, first, 4000), Some(768.0));
    voice.change(Instant::at(4000), &first.context(), &second.context());
    assert_eq!(level(&voice, second, 4000), Some(1472.0));
    assert_eq!(voice.stage(0), Some(Stage::Resting));
}

#[test]
fn a_change_moves_the_key_and_the_offset_with_it() {
    // A transpose 12 keys up moves k′ and the operators' pitches an octave up at
    // once, the phases going on, and the scaling key with them, whose offset
    // the level ramps to (MATH §2.1, §4.7); OP1's rate scaling at 0, so that
    // its rates do not move with the key.
    // Under scaling.key = key and pitch alike, the pitch envelope and the LFO
    // holding the pitch still, so that kₛ is k′.
    for choice in [0, 2] {
        moves_the_key(&[("scaling.key", Value::Choice(choice))]);
    }
}

/// The transpose test of [`a_change_moves_the_key_and_the_offset_with_it`]
/// in settings changed so.
fn moves_the_key(adjusted: &[(&str, Value)]) {
    let mut flat = scaled();
    flat.voice.operators[0].rate_scaling = value(0.0);
    flat.voice.pitch_envelope.levels = [value(50.0); 4];
    flat.voice.lfo.pitch_depth = value(0.0);
    let mut up = flat.clone();
    up.voice.transpose = value(39.0);
    let rigs = [Rig::new(adjusted, &flat), Rig::new(adjusted, &up)];
    let context = |k: usize| Context {
        patch: &rigs[k].patch,
        ..rigs[0].context()
    };
    let mut voice = new_voice();
    voice.key_on(
        Instant::at(0),
        note(52.0, VELOCITY, 0.0),
        Portamento::Still,
        0,
        &context(0),
    );
    run(&mut voice, &context(0), 1, 500);
    let at = Instant::at(500);
    let before = voice.probe(0, at, &context(0)).expect("a probe");
    voice.change(at, &context(0), &context(1));
    let after = voice.probe(0, at, &context(1)).expect("a probe");
    assert_eq!(voice.transposed(), rigs[0].transposed(52.0) + 12.0);
    assert!(on_circle(after.phase, before.phase) <= f64::EPSILON);
    // Each pitch sums at most five terms below 16 in magnitude, each rounding
    // within u·16, and 12-TET's twelfth within u·16 more: within 6u·16 each.
    assert!((after.pitch - before.pitch - 1.0).abs() <= 12.0 * U * 16.0);
    assert!(levels_near(after.level, before.level, STEPS));
    // The ramp of param.level_glide_s, 96 samples, is over by sample 700.
    let n = 700;
    assert!(rigs[0].configuration.level_glide_s * RATE < 200.0);
    run(&mut voice, &context(1), 501, n);
    let moved = rigs[1].offset(0, voice.transposed(), VELOCITY).expect("an offset")
        - rigs[0]
            .offset(0, voice.transposed() - 12.0, VELOCITY)
            .expect("an offset");
    assert!(moved.abs() > 1.0);
    let mut unchanged = new_voice();
    unchanged.key_on(
        Instant::at(0),
        note(52.0, VELOCITY, 0.0),
        Portamento::Still,
        0,
        &context(0),
    );
    run(&mut unchanged, &context(0), 1, n);
    let level = |voice: &Voice, k: usize| {
        voice
            .probe(0, Instant::at(n), &context(k))
            .and_then(|probe| probe.level)
    };
    let (changed, kept) = (
        level(&voice, 1).expect("a level"),
        level(&unchanged, 0).expect("a level"),
    );
    assert!(
        (changed - kept - moved).abs() <= ramp_bound(4400.0),
        "{changed} {kept} {moved}"
    );
}

#[test]
fn the_scaling_keys_follow_a_note_through_its_tuning_s_keys() {
    // Under tuning.modulation = keys in a scale whose keys differ in width, a note with a
    // pitch of its own at its onset, whose part bends it: the level at its hold is that of
    // the scaling key that MATH §2.6 gives, the key of 12-TET's scale at the pitch of
    // k′ + k_note at the onset or at that of k′ + k_note + k_bend; and that of the new k′ in
    // place of the old after a transpose, its own pitch still that of its onset.
    let mut patch = scaled();
    patch.voice.operators[0].rate_scaling = value(0.0);
    patch.voice.operators[0].envelope.rates = [value(99.0); 4];
    patch.voice.operators[0].output_level = value(60.0);
    patch.voice.pitch_envelope.levels = [value(50.0); 4];
    patch.voice.lfo.pitch_depth = value(0.0);
    let mut up = patch.clone();
    up.voice.transpose = value(patch.voice.transpose.get() + 5.0);
    let tuning = common::tunings::uneven_steps(&mut common::Random(0x006F_6E73_6574));
    let (own, bend) = (3.7, 1.5);
    for choice in 0..3 {
        let changes = [
            ("scaling.key", Value::Choice(choice)),
            ("tuning.modulation", Value::Choice(1)),
        ];
        let mut rigs = [&patch, &up].map(|patch| Rig::new(&changes, patch));
        for rig in &mut rigs {
            (rig.tuning, rig.bend) = (tuning.clone(), bend);
        }
        let mut voice = new_voice();
        voice.key_on(
            Instant::at(0),
            note(80.0, VELOCITY, own),
            Portamento::Still,
            0,
            &rigs[0].context(),
        );
        // Its own pitch goes elsewhere after the onset.
        voice.set_per_note(own - 2.25, &rigs[0].context());
        run(&mut voice, &rigs[0].context(), 1, 3000);
        assert_eq!(voice.stage(0), Some(Stage::Held));
        let expected = |rig: &Rig| {
            let key = rig.transposed(80.0);
            let scaling = match choice {
                0 => key,
                1 => tuning.measured(key + own),
                _ => tuning.measured(key + own - 2.25 + bend),
            };
            rig.offset(0, scaling, VELOCITY).expect("an offset")
        };
        let level = |voice: &Voice, rig: &Rig, n: u64| {
            let probe = voice.probe(0, Instant::at(n), &rig.context()).expect("a probe");
            probe.level.expect("a level")
        };
        let envelope = level(&voice, &rigs[0], 3000) - expected(&rigs[0]);
        voice.change(Instant::at(3000), &rigs[0].context(), &rigs[1].context());
        run(&mut voice, &rigs[1].context(), 3001, 3400);
        let moved = level(&voice, &rigs[1], 3400) - expected(&rigs[1]);
        assert!((expected(&rigs[1]) - expected(&rigs[0])).abs() > 1.0, "{choice}");
        // The envelope's own part of the level, the same whatever the scaling key: E of L3
        // but for the sums' roundings.
        for (name, part) in [("at its hold", envelope), ("after the transpose", moved)] {
            let error = (part - keptone_engine::level::envelope(80.0).expect("a level") + 4256.0).abs();
            assert!(error <= ramp_bound(4400.0), "{choice}, {name}: {error:e}");
        }
    }
}

#[test]
fn a_change_moves_the_switches_and_the_voice_s_own_lfo() {
    // A switch that the change turns off ramps as one that acts by itself.
    let mut off = held(true);
    off.voice.operators[1].on = false;
    let rigs = [Rig::new(&[], &held(true)), Rig::new(&[], &off)];
    let context = |k: usize| Context {
        patch: &rigs[k].patch,
        ..rigs[0].context()
    };
    let mut changed = new_voice();
    changed.key_on(
        Instant::at(0),
        note(60.0, 100.0, 0.0),
        Portamento::Still,
        0,
        &context(0),
    );
    run(&mut changed, &context(0), 1, 300);
    let mut switched = changed.clone();
    changed.change(Instant::at(300), &context(0), &context(1));
    switched.switch(Instant::at(300), 1, false, &context(0));
    for n in 301..=500 {
        step(&mut changed, &context(1), n);
        step(&mut switched, &context(0), n);
        let changed_out = changed.output(Instant::at(n), &context(1));
        let switched_out = switched.output(Instant::at(n), &context(0));
        assert!((changed_out - switched_out).abs() <= 1e-9, "sample {n}");
    }
    // Under lfo.scope = voice its own LFO takes the new speed and DELAY: the
    // amplitude modulation against an LFO changed so apart.
    let scope = [("lfo.scope", Value::Choice(1))];
    let mut faster = modulated(5.0, Wave::Triangle, true);
    faster.voice.lfo.speed = value(80.0);
    faster.voice.lfo.delay = value(10.0);
    let rigs = [
        Rig::new(&scope, &modulated(5.0, Wave::Triangle, true)),
        Rig::new(&scope, &faster),
    ];
    let mut voice = new_voice();
    let at = Instant::at(0);
    voice.key_on(at, note(64.0, 100.0, 0.0), Portamento::Still, 0, &rigs[0].context());
    let mut own = Lfo::new(at, (rigs[0].patch.lfo.speed, 5.0), CLOCK, rigs[0].streams.voices, 0);
    own.key_on(at, false);
    run(&mut voice, &rigs[0].context(), 1, 3000);
    let change = Instant::at(3000);
    let new = Context {
        patch: &rigs[1].patch,
        ..rigs[0].context()
    };
    voice.change(change, &rigs[0].context(), &new);
    own.set_speed(change, rigs[1].patch.lfo.speed, Pace::AT_ONCE);
    own.set_delay(change, rigs[1].patch.lfo.delay, Pace::AT_ONCE);
    modulation_follows(&rigs[1], &mut voice, 3001, 9000, |at| {
        (own.fade(at), own.wave(at, Wave::Triangle))
    });
}

#[test]
fn a_ramp_gives_way_to_a_note_and_to_levels_below_the_end_level() {
    // Under param.level_glide_s of 0.01 s: a key-on during a ramp from OL 90 to
    // 70 takes the new law's offset at once; OL 10⁻¹³, λ so far below 1 that
    // its held T lies below the end level, falls silent at once at OL 0, and
    // comes back from it at once.
    let changes = [("param.level_glide_s", Value::Number(0.01))];
    let rigs: Vec<Rig> = [90.0, 70.0, 1e-13, 0.0]
        .iter()
        .map(|&level| Rig::new(&changes, &leveled(level)))
        .collect();
    let context = |k: usize| Context {
        patch: &rigs[k].patch,
        ..rigs[0].context()
    };
    let end = END;
    let level = |voice: &Voice, k: usize, n: u64| {
        voice
            .probe(0, Instant::at(n), &context(k))
            .and_then(|probe| probe.level)
    };
    let mut voice = new_voice();
    let tune = note(60.0, 100.0, 0.0);
    voice.key_on(Instant::at(0), tune, Portamento::Still, 0, &context(0));
    run(&mut voice, &context(0), 1, 1000);
    let held = level(&voice, 0, 1000).expect("a level");
    let moved = rigs[1].offset(0, 60.0, 100.0).expect("an offset") - rigs[0].offset(0, 60.0, 100.0).expect("an offset");
    voice.change(Instant::at(1000), &context(0), &context(1));
    run(&mut voice, &context(1), 1001, 1100);
    voice.key_on(Instant::at(1100), tune, Portamento::Still, 1, &context(1));
    for n in [1100, 1101, 1200] {
        if n > 1100 {
            step(&mut voice, &context(1), n);
        }
        let actual = level(&voice, 1, n).expect("a level");
        assert!(
            (actual - (held + moved)).abs() <= ramp_bound(4400.0),
            "sample {n}: {actual}"
        );
    }
    let mut voice = new_voice();
    voice.key_on(Instant::at(0), tune, Portamento::Still, 0, &context(2));
    run(&mut voice, &context(2), 1, 1000);
    let low = level(&voice, 2, 1000).expect("a level");
    assert!(low < end, "{low} against {end}");
    voice.change(Instant::at(1000), &context(2), &context(3));
    assert_eq!(level(&voice, 3, 1000), None);
    run(&mut voice, &context(3), 1001, 1100);
    voice.change(Instant::at(1100), &context(3), &context(2));
    assert_eq!(level(&voice, 2, 1100), Some(low));
}

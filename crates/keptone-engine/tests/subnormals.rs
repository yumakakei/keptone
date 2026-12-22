// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Subnormals (docs/MATH.md §13.4, §16): no voice's feedback state keeps a
//! subnormal number from one sample to the next, each lying at 0 or at least
//! 2⁻⁵⁰⁰ in magnitude after every sample, for parts, settings and input drawn
//! as the finiteness suite draws them, and for inputs that drive the states
//! toward the subnormals: the relaxation's lag, the DX7's recurrence's two
//! outputs before and a loop's last solution, under each model of
//! `feedback.model`, every phase standing at 0 after a key-on; where the gains
//! lie on the scales, no gain and no operator's output is subnormal, through
//! those decays and through a decay to level 0 under the deepest amplitude
//! modulation on the scales; and a voice's states are 0 from the sample at
//! which it has been silent for ⌈`engine.idle_s`·fₑ⌉ samples, counted afresh
//! each time that it falls silent.

mod common;

use common::{Drawn, drawn};
use keptone_engine::compile::CompiledPart;
use keptone_engine::engine::{Engine, Event, Key, Kind};
use keptone_engine::time::Instant;
use keptone_math::MinMax;
use keptone_model::part::Part;
use keptone_model::settings::{self, Kind as SettingKind, SPECS, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter, Wave};

/// 2⁻⁵⁰⁰, below which MATH §13.4 sets a state to 0.
const TINY: f64 = f64::from_bits((1023 - 500) << 52);

/// The least gain on the scales at the default end level, 10⁻¹⁰, −200 dB
/// below g = 1, lowered by the deepest amplitude modulation on the scales,
/// 2048 steps at the default `am.max_steps`, 8 octaves (MATH §7.2, §13.4).
/// The end level, T and the modulation's ΔT round within some 10⁴u steps and
/// the gain within 1.86u of itself (§3.4, §4.6), some 10⁻¹⁴ of it in all:
/// 10⁻¹² of margin.
const LEAST_GAIN: f64 = 1e-10 / 256.0 * (1.0 - 1e-12);

/// Settings at their defaults but for point samples at the host's rate, with
/// neither the band-limited form's series nor the discontinuities' residuals, and
/// for some changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    let plain = [
        ("engine.oversampling", Value::Integer(1)),
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
    ];
    for &(name, value) in plain.iter().chain(changes) {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A setting's choice by its name.
fn choice(setting: &str, name: &str) -> Value {
    let number = settings::number_of(setting).expect("a setting");
    let SettingKind::Choice(names) = SPECS[usize::from(number)].kind else {
        panic!("{setting} is a choice");
    };
    let index = names.iter().position(|&each| each == name).expect("a choice");
    Value::Choice(u8::try_from(index).expect("a choice"))
}

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// Key 60 pressed on channel 0 at full velocity, or released.
fn note(on: bool) -> Kind {
    let key = Key::new(60).expect("a key");
    if on {
        Kind::NoteOn {
            channel: 0,
            key,
            velocity: 127.0,
            id: None,
        }
    } else {
        Kind::NoteOff {
            channel: 0,
            key,
            id: None,
        }
    }
}

/// Renders so many samples from the engine's next, one at a time, the events
/// at absolute samples with the compiled parts given, and calls `check` with
/// the engine and the sample after each.
fn each_sample(
    engine: &mut Engine,
    (events, patches): (&[(u64, Kind)], &mut [CompiledPart]),
    samples: u64,
    mut check: impl FnMut(&Engine, u64),
) {
    let start = engine.sample();
    for n in start..start + samples {
        let within: Vec<Event> = events
            .iter()
            .filter(|&&(at, _)| at == n)
            .map(|&(_, kind)| Event { offset: 0, kind })
            .collect();
        let (mut left, mut right) = ([0.0], [0.0]);
        engine.render(&within, patches, &mut [&mut left, &mut right]);
        check(engine, n);
    }
}

/// Every feedback state of every voice, after the engine's last sample.
fn states(engine: &Engine) -> Vec<f64> {
    let configuration = engine.configuration();
    let mut states = Vec::new();
    for part in 0..configuration.part_count {
        for slot in 0..configuration.voice_count {
            if let Some(voice) = engine.voice(part, slot) {
                states.extend(voice.memory().states());
            }
        }
    }
    states
}

/// Asserts that every feedback state lies at 0 or at least 2⁻⁵⁰⁰ in
/// magnitude, so that none is subnormal (MATH §13.4).
fn assert_flushed(engine: &Engine, n: u64, label: &str) {
    for state in states(engine) {
        assert!(
            state == 0.0 || state.abs() >= TINY,
            "{label}, sample {n}: a state of {state:e}"
        );
    }
}

/// Asserts that every operator of the voice in part 0's first slot has a gain
/// of 0 or at least [`LEAST_GAIN`] and an output that is not subnormal, and
/// gives the least of its gains above 0.
fn assert_normal(engine: &Engine, n: u64, label: &str) -> f64 {
    let (Some(voice), Some(context)) = (engine.voice(0, 0), engine.context(0)) else {
        return f64::INFINITY;
    };
    let at = Instant::new(n, 0.0).expect("an instant");
    let mut least = f64::INFINITY;
    for (k, &output) in voice.outputs().iter().enumerate() {
        assert!(
            !output.is_subnormal(),
            "{label}, sample {n}, operator {k}: an output of {output:e}"
        );
        if let Some(probe) = voice.probe(k, at, &context) {
            let gain = probe.gain;
            assert!(
                gain == 0.0 || gain >= LEAST_GAIN,
                "{label}, sample {n}, operator {k}: a gain of {gain:e}"
            );
            if gain > 0.0 {
                least = least.at_most(gain);
            }
        }
    }
    least
}

/// Drawn renders, rendered sample by sample: after each sample, no feedback
/// state lies between 0 and 2⁻⁵⁰⁰.
fn drawn_render(seed: u64, samples: u64) {
    let Drawn {
        mut engine,
        mut patches,
        events,
        label,
        ..
    } = drawn(seed, samples);
    each_sample(&mut engine, (&events, &mut patches), samples, |engine, n| {
        assert_flushed(engine, n, &label);
    });
}

#[test]
fn no_drawn_render_keeps_a_subnormal_state() {
    for seed in 1..=20 {
        drawn_render(seed, 3000);
    }
}

#[test]
fn no_further_drawn_render_keeps_a_subnormal_state() {
    for seed in 21..=40 {
        drawn_render(seed, 3000);
    }
}

/// VOICE INIT on an algorithm with a feedback, every operator at an output
/// level and its envelope's four levels at a level, so that a release and a
/// key-on leave its gains where they are, its phases moving, or, where
/// `standing`, standing still: FINE −100, beyond its scale, takes every ratio
/// to 0 (MATH §2.2).
fn feedback_part(algorithm: u8, feedback: f64, output_level: f64, level: f64, standing: bool) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
    voice.feedback = value(feedback);
    for operator in &mut voice.operators {
        operator.output_level = value(output_level);
        operator.envelope.levels = [value(level); 4];
        operator.fine = value(if standing { -100.0 } else { 0.0 });
    }
    part
}

/// A feedback driven toward the subnormals.
struct Decay {
    /// `feedback.model`.
    model: &'static str,
    /// The algorithm.
    algorithm: u8,
    /// FB.
    feedback: f64,
    /// Every operator's output level.
    output_level: f64,
    /// Every level of its envelope.
    level: f64,
    /// The host rate.
    rate: f64,
    /// Whether its states must fall through [2⁻⁵⁰⁰, 2⁻⁴⁰⁰] on their way to
    /// 0, and whether through [2⁻⁵⁰⁰, 2⁻⁴⁹⁹), which a fall by less than half
    /// a sample does.
    through: (bool, bool),
}

/// Plays key 60 on one voice of a part as [`feedback_part`] gives it, takes
/// its phases to standing at sample 1000, releases the key at 1100 and
/// presses it again at 1200, so that the note takes its voice as it sounds,
/// keeping its feedback's states, and OSC KEY SYNC sets every phase to 0
/// (MATH §2.5, §13.2): from there the states fall toward 0. After every
/// sample, no state lies between 0 and 2⁻⁵⁰⁰ and, the gains lying on the
/// scales, no gain and no operator's output is subnormal; the states reach 0.
fn decay(case: &Decay, samples: u64) {
    let label = format!(
        "{} on algorithm {} at FB {}, OL {}, L {}, {} Hz",
        case.model, case.algorithm, case.feedback, case.output_level, case.level, case.rate
    );
    let changes = [
        ("feedback.model", choice("feedback.model", case.model)),
        ("voice.count", Value::Integer(1)),
    ];
    let moving = feedback_part(case.algorithm, case.feedback, case.output_level, case.level, false);
    let standing = feedback_part(case.algorithm, case.feedback, case.output_level, case.level, true);
    let mut engine = Engine::new(&settings(&changes), case.rate, &[moving]).expect("an engine");
    let mut patches = [CompiledPart::new(&standing, engine.configuration())];
    let events = [
        (0, note(true)),
        (1000, Kind::Patch { part: 0, index: 0 }),
        (1100, note(false)),
        (1200, note(true)),
    ];
    let (mut deepest, mut faintest, mut least) = (f64::INFINITY, f64::INFINITY, f64::INFINITY);
    each_sample(&mut engine, (&events, &mut patches), samples, |engine, n| {
        assert_flushed(engine, n, &label);
        least = least.at_most(assert_normal(engine, n, &label));
        if n >= 1200 {
            for state in states(engine) {
                if state != 0.0 {
                    deepest = deepest.at_most(state.abs());
                    if state.abs() < 2.0 * TINY {
                        faintest = faintest.at_most(state.abs());
                    }
                }
            }
        }
    });
    assert!(least >= LEAST_GAIN && least.is_finite(), "{label}: the gains {least:e}");
    assert!(
        states(&engine).iter().all(|&state| state == 0.0),
        "{label}: the states reach 0"
    );
    let (deep, faint) = case.through;
    assert!(
        !deep || deepest <= f64::from_bits((1023 - 400) << 52),
        "{label}: {deepest:e}"
    );
    assert!(!faint || faintest < 2.0 * TINY, "{label}: {faintest:e}");
}

#[test]
fn the_feedback_s_states_fall_to_0_with_the_phases_standing_and_never_reach_a_subnormal() {
    let cases = [
        // The DX7's recurrence at FB 1 and gains of 10⁻⁹: its outputs fall by
        // some 2⁻¹⁷ a sample, from 10⁻⁹ to 2⁻⁵⁰⁰ within 30 samples, where a
        // flush at every 64th sample would leave them to the subnormals.
        Decay {
            model: "dx7-discrete",
            algorithm: 1,
            feedback: 1.0,
            output_level: 1.0,
            level: 1.0,
            rate: 48_000.0,
            through: (true, false),
        },
        Decay {
            model: "dx7-discrete",
            algorithm: 1,
            feedback: 7.0,
            output_level: 60.0,
            level: 99.0,
            rate: 48_000.0,
            through: (true, false),
        },
        Decay {
            model: "dx7-discrete",
            algorithm: 4,
            feedback: 1.0,
            output_level: 1.0,
            level: 1.0,
            rate: 8000.0,
            through: (true, false),
        },
        // The relaxation's lag just above its onset, β or the loop's gain B
        // from 0.93 to 0.95: Y falls by 0.87 to 0.97 a sample, through every
        // binade on its way, the last above 2⁻⁵⁰⁰ among them.
        Decay {
            model: "relaxation",
            algorithm: 1,
            feedback: 7.0,
            output_level: 77.0,
            level: 99.0,
            rate: 48_000.0,
            through: (true, true),
        },
        Decay {
            model: "relaxation",
            algorithm: 1,
            feedback: 7.0,
            output_level: 77.0,
            level: 99.0,
            rate: 192_000.0,
            through: (true, true),
        },
        Decay {
            model: "relaxation",
            algorithm: 6,
            feedback: 7.0,
            output_level: 73.5,
            level: 99.0,
            rate: 48_000.0,
            through: (true, true),
        },
        Decay {
            model: "relaxation",
            algorithm: 4,
            feedback: 7.0,
            output_level: 72.25,
            level: 99.0,
            rate: 48_000.0,
            through: (true, true),
        },
        // Delay-free: a self-loop's Kepler solution is 0 at once; a loop's
        // Newton iteration falls from its last solution.
        Decay {
            model: "relaxation",
            algorithm: 1,
            feedback: 1.0,
            output_level: 1.0,
            level: 1.0,
            rate: 48_000.0,
            through: (false, false),
        },
        Decay {
            model: "clamp",
            algorithm: 4,
            feedback: 7.0,
            output_level: 70.0,
            level: 99.0,
            rate: 48_000.0,
            through: (false, false),
        },
    ];
    for case in &cases {
        decay(case, 12_000);
    }
}

#[test]
fn the_flush_takes_its_threshold_from_engine_flush_below() {
    // The DX7's recurrence at FB 1 and gains of 10⁻⁹, its outputs falling by
    // some 2⁻¹⁷ a sample once its phases stand at 0, as the first decay plays
    // it: at `engine.flush_below` 0 its states fall through the subnormals to
    // 0, which the default's flush spares them, and at 2⁻¹⁰⁰ no state lies
    // between 0 and that after any sample (MATH §13.4).
    let low = f64::from_bits((1023 - 100) << 52);
    for (below, through) in [(0.0, true), (low, false)] {
        let changes = [
            ("feedback.model", choice("feedback.model", "dx7-discrete")),
            ("voice.count", Value::Integer(1)),
            ("engine.flush_below", Value::Number(below)),
        ];
        let moving = feedback_part(1, 1.0, 1.0, 1.0, false);
        let standing = feedback_part(1, 1.0, 1.0, 1.0, true);
        let mut engine = Engine::new(&settings(&changes), 48_000.0, &[moving]).expect("an engine");
        let mut patches = [CompiledPart::new(&standing, engine.configuration())];
        let events = [
            (0, note(true)),
            (1000, Kind::Patch { part: 0, index: 0 }),
            (1100, note(false)),
            (1200, note(true)),
        ];
        let mut subnormal = false;
        each_sample(&mut engine, (&events, &mut patches), 3000, |engine, n| {
            for state in states(engine) {
                assert!(
                    state == 0.0 || state.abs() >= below,
                    "{below:e}, sample {n}: a state of {state:e}"
                );
                subnormal |= state != 0.0 && state.abs() < f64::MIN_POSITIVE;
            }
        });
        assert_eq!(subnormal, through, "{below:e}");
        assert!(states(&engine).iter().all(|&state| state == 0.0), "{below:e}");
    }
}

#[test]
fn a_decay_to_level_0_under_the_deepest_amplitude_modulation_reaches_no_subnormal() {
    // The voice ends some 0.96 s after its key-on.
    for (rate, samples) in [(8000.0, 9000), (48_000.0, 50_000)] {
        let mut part = Part::initial(true);
        let voice = &mut part.patch.voice;
        voice.algorithm = Algorithm::new(32).expect("an algorithm");
        voice.feedback = value(7.0);
        voice.lfo.amplitude_depth = value(99.0);
        voice.lfo.speed = value(35.0);
        voice.lfo.wave = Wave::Triangle;
        for operator in &mut voice.operators {
            operator.output_level = value(99.0);
            operator.amplitude_sensitivity = value(3.0);
            operator.envelope.rates[3] = value(60.0);
        }
        let label = format!("{rate} Hz");
        let mut engine = Engine::new(&settings(&[]), rate, &[part]).expect("an engine");
        let events = [(0, note(true)), (100, note(false))];
        let mut least = f64::INFINITY;
        let mut ended = None;
        each_sample(&mut engine, (&events, &mut []), samples, |engine, n| {
            assert_flushed(engine, n, &label);
            least = least.at_most(assert_normal(engine, n, &label));
            if ended.is_none() && engine.voice(0, 0).is_some_and(|voice| voice.ending().is_some()) {
                ended = Some(n);
            }
        });
        assert!(ended.is_some(), "{label}: the voice ends");
        assert!(
            least < 1e-10,
            "{label}: the modulation takes the gains below 10⁻¹⁰, {least:e}"
        );
    }
}

/// Plays key 60 under a model, switches every operator off at once at sample
/// 500, on again at 600 and off at 700, with `engine.idle_s` at so many
/// samples, and gives whether the states were all 0 at each of those
/// samples, and at each after them.
fn silent(model: &str, idle: f64) -> [(bool, bool); 2] {
    let rate = 48_000.0;
    let changes = [
        ("feedback.model", choice("feedback.model", model)),
        ("param.level_glide_s", Value::Number(0.0)),
        ("engine.idle_s", Value::Number(idle / rate)),
    ];
    let sounding = feedback_part(1, 7.0, 99.0, 99.0, false);
    let mut off = sounding.clone();
    for operator in &mut off.patch.voice.operators {
        operator.on = false;
    }
    let mut engine = Engine::new(&settings(&changes), rate, &[sounding]).expect("an engine");
    let mut patches = [CompiledPart::new(&off, engine.configuration())];
    let events = [
        (0, note(true)),
        (500, Kind::Patch { part: 0, index: 0 }),
        (600, Kind::Patch { part: 0, index: 0 }),
        (700, Kind::Patch { part: 0, index: 0 }),
    ];
    let mut zero = [(false, false); 2];
    each_sample(&mut engine, (&events, &mut patches), 800, |engine, n| {
        let all = states(engine).iter().all(|&state| state == 0.0);
        match n {
            499 | 699 => assert!(!all, "{model} at {idle}: sounding at {n}"),
            500 => zero[0].0 = all,
            501 => zero[0].1 = all,
            700 => zero[1].0 = all,
            701 => zero[1].1 = all,
            _ => {}
        }
    });
    zero
}

#[test]
fn a_voice_s_states_are_0_once_it_has_been_silent_for_engine_idle_s() {
    // A voice whose gains have all fallen to 0 has its states at 0 from the
    // next sample on, by its own recurrence or lag; at the first silent
    // sample, the DX7's recurrence keeps its output before and the
    // relaxation's lag what the sample's start gave it, which only the count
    // of `engine.idle_s` sets to 0, there where ⌈engine.idle_s·fₑ⌉ is at
    // most 1, counted afresh each time that the voice falls silent.
    for model in ["dx7-discrete", "relaxation"] {
        for (idle, at_once) in [(0.0, true), (0.5, true), (1.5, false), (24_000.0, false)] {
            assert_eq!(silent(model, idle), [(at_once, true); 2], "{model} at {idle} samples");
        }
    }
}

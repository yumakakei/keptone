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
//! amplitude, their switches' ramps, the ramps of their offsets that changes
//! make and an end level that they cross, the output between two neighbouring
//! discontinuities is a smooth function of time, whose Chebyshev coefficients
//! fall to its roundings, as they would not were one missed, whichever of its
//! value, its slope and its curvature jumped there; and the jumps found at
//! each are those of the polynomials through it on either side.

mod common;

use common::Random;
use keptone_engine::compile::CompiledPatch;
use keptone_engine::configuration::Configuration;
use keptone_engine::control::Limited;
use keptone_engine::jet::Jet;
use keptone_engine::lfo::Lfo;
use keptone_engine::pieces::Portamento;
use keptone_engine::pitch::TwelveTet;
use keptone_engine::portamento::{self, Glide, Glissando, Unit};
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::voice::{Context, Note, Voice};
use keptone_math::{MinMax, cos2pi, exp2};
use keptone_model::function::Function;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter, Wave};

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

/// A voice's part: its settings and patches, which differ in their operators'
/// levels, envelopes and pitch envelopes, its LFO the same in each.
struct Rig {
    configuration: Configuration,
    tuning: TwelveTet,
    lfo: Lfo,
    patches: Vec<CompiledPatch>,
    streams: Streams,
    bias: Limited,
}

impl Rig {
    /// A part drawn from a source.
    fn drawn(random: &mut Random) -> Self {
        let mut settings = Settings::new();
        let choice = |random: &mut Random, one_in: u64| Value::Choice(u8::from(random.one_in(one_in)));
        for (name, value) in [
            ("engine.oversampling", Value::Integer(1)),
            ("adaa.order", Value::Choice(0)),
            ("feedback.series_beta_max", Value::Number(0.0)),
            ("eg.rate_law", choice(random, 3)),
            ("scaling.rate_key", choice(random, 4)),
            ("tuning.modulation", choice(random, 3)),
            ("lfo.scope", Value::Choice(1)),
            ("eg.end_db", Value::Number(between(random, -110.0, -30.0))),
            ("param.level_glide_s", Value::Number(between(random, 2.0, 40.0) / RATE)),
        ] {
            assert!(
                settings.set(settings::number_of(name).expect("a setting"), value),
                "{name}"
            );
        }
        let mut configuration = Configuration::new(&settings, RATE).expect("a configuration");
        configuration.reach = 16;
        let streams = Streams::of(configuration.lfo_seed, 0);
        let algorithm = 1 + u8::try_from(random.index(32)).expect("an algorithm");
        let wave = WAVES[random.index(WAVES.len())];
        // About 0.27 turns a sample at the fastest.
        let speed = exp2(between(random, 4.0, 10.2));
        let patches: Vec<CompiledPatch> = (0..3)
            .map(|_| {
                let patch = drawn_patch(random, algorithm, wave, speed);
                CompiledPatch::new(&patch, &Function::initial(), &configuration)
            })
            .collect();
        Self {
            tuning: TwelveTet::new(configuration.a4_hz),
            lfo: Lfo::new(Instant::at(0), speed, RATE, streams.part, 0),
            configuration,
            patches,
            streams,
            bias: Limited {
                value: 0.0,
                on_scale: 0.0,
            },
        }
    }

    /// What a voice takes from it while one of its patches plays.
    fn context(&self, index: usize) -> Context<'_> {
        Context {
            patch: &self.patches[index],
            configuration: &self.configuration,
            tuning: &self.tuning,
            series: None,
            lfo: &self.lfo,
            note_shift: 0.0,
            pitch_controllers: self.bias,
            amplitude_controllers: self.bias,
            bias: self.bias,
            bend: 0.0,
            master_tune: 0.0,
            streams: self.streams,
        }
    }
}

/// A key-on, with none, a glide or a glissando to its key.
fn key_on(voice: &mut Voice, at: Instant, random: &mut Random, nth: u64, context: &Context<'_>) {
    let note = Note {
        key: between(random, 36.0, 84.0).floor(),
        velocity: 100.0,
        per_note: 0.0,
    };
    let speed = portamento::speed(between(random, 0.02, 3.0)).expect("a glide");
    let offset = between(random, -1.5, 1.5);
    let portamento = match random.index(3) {
        0 => Portamento::Still,
        1 => Portamento::Glide(Glide::new(at, offset, speed, Unit::Octaves, RATE)),
        _ => Portamento::Glissando(Glissando::new(at, 12.0 * offset, speed, RATE)),
    };
    voice.key_on(at, note, portamento, nth, context);
}

/// A voice's output at so many samples into the last sample that it ran, its
/// operators' θ and g there ([`Voice::within`]) through its patch's graph.
fn output_within(voice: &mut Voice, samples: f64, context: &Context<'_>) -> f64 {
    let mut values = [(0.0, 0.0); 6];
    voice.within(samples, &mut values, context);
    let mut jets = [Jet::ZERO; 6];
    let still = |k: usize| Some((Jet::constant(values[k].0), Jet::constant(values[k].1)));
    context.patch.plan.jets(still, &mut jets).expect("no feedback").value
}

/// The Chebyshev coefficients of a function on an interval from its values at
/// its [`POINTS`] Chebyshev points: cₖ = (2 − δₖ₀)/N·Σⱼ f(xⱼ)·cos(πk(2j +
/// 1)/(2N)), xⱼ = cos(π(2j + 1)/(2N)) on [−1, 1].
fn coefficients(function: impl FnMut(f64) -> f64) -> [f64; POINTS] {
    let points: [usize; POINTS] = core::array::from_fn(|j| j);
    let angle = |k: usize, j: usize| cos2pi(count(k * (2 * j + 1) % (4 * POINTS)) / count(4 * POINTS));
    let values = points.map(|j| angle(1, j)).map(function);
    core::array::from_fn(|k| {
        let sum: f64 = points.iter().map(|&j| values[j] * angle(k, j)).sum();
        sum * if k == 0 { 1.0 } else { 2.0 } / count(POINTS)
    })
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

/// Where a voice's output bends or jumps between two instants of the last
/// sample that it ran, for a message: the half whose last coefficients are the
/// larger, again and again, while they stand out.
fn located(voice: &mut Voice, (mut a, mut b): (f64, f64), context: &Context<'_>) -> (f64, f64) {
    while b - a > 1e-6 {
        let middle = f64::midpoint(a, b);
        let [left, right] = [(a, middle), (middle, b)].map(|(a, b)| {
            let (center, half) = (f64::midpoint(a, b), 0.5 * (b - a));
            tail(&coefficients(|x| {
                output_within(voice, half.mul_add(x, center), context)
            }))
        });
        if left.at_least(right) < 1e-15 {
            break;
        }
        (a, b) = if left > right { (a, middle) } else { (middle, b) };
    }
    (a, b)
}

/// What the test counts: the stretches between discontinuities and those too
/// short to look at, the discontinuities compared, and the worst last
/// coefficients and differences of jumps over their bounds.
#[derive(Default)]
struct Tally {
    stretches: usize,
    short: usize,
    jumps: [usize; 3],
    worst: f64,
    apart: [f64; 3],
}

/// Checks the output of a voice over the last sample that it ran between the
/// discontinuities that it found there and its ends, and at each of them.
fn checked(voice: &mut Voice, from: Instant, context: &Context<'_>, tally: &mut Tally, what: &str) {
    let found = voice.found().to_vec();
    let mut edges = vec![(0.0, None)];
    for &(at, jump) in &found {
        edges.push((at.samples_since(from), Some(jump)));
    }
    edges.push((1.0, None));
    let mut before: Option<([f64; 3], f64)> = None;
    for pair in edges.windows(2) {
        let [(a, jump), (b, _)] = pair else { unreachable!("two") };
        let length = b - a;
        if length < 1e-2 {
            tally.short += usize::from(length > 0.0);
            before = None;
            continue;
        }
        let middle = f64::midpoint(*a, *b);
        let series = coefficients(|x| output_within(voice, middle + 0.5 * length * x, context));
        // The operators' θ and g lie within some tens of u of themselves, and a
        // modulator's error reaches the next by its index, 2πg below 3 here; the
        // last coefficients of a smooth stretch are such roundings averaged.
        let mut values = [(0.0, 0.0); 6];
        voice.within(middle, &mut values, context);
        let size: f64 = values.iter().map(|(_, gain)| gain).sum();
        let (last, bound) = (tail(&series), 32.0 * U * size.at_least(1e-6));
        assert!(
            last <= bound,
            "{what} from {a} to {b}: last coefficients {last:e} > {bound:e} of {size:e}, a discontinuity in {:?} that \
             is not found, {found:?}",
            located(voice, (*a, *b), context)
        );
        tally.worst = tally.worst.at_least(last / bound);
        tally.stretches += 1;
        if let (Some(jump), Some((last, shortest))) = (jump, before) {
            // A polynomial's edge magnifies its values' errors by N², N⁴ and
            // 4/L² at its derivatives.
            let (first, shortest) = (edge(&series, length, false), shortest.at_most(length));
            let points = count(POINTS) * count(POINTS);
            let scales = [4.0, 2.0 * points / shortest, points * points / (shortest * shortest)];
            let got = [jump.value, jump.slope, jump.curvature];
            for part in 0..3 {
                let (error, bound) = (
                    (first[part] - last[part] - got[part]).abs(),
                    64.0 * U * size.at_least(1e-3) * scales[part],
                );
                assert!(
                    error <= bound,
                    "{what} at {a}, part {part}: a jump of {:e} against {:e}: {error:e} > {bound:e}",
                    got[part],
                    first[part] - last[part]
                );
                tally.apart[part] = tally.apart[part].at_least(error / bound);
                tally.jumps[part] += usize::from(got[part].abs() > bound);
            }
        }
        before = Some((edge(&series, length, true), length));
    }
}

#[test]
fn between_its_discontinuities_a_voice_s_output_is_smooth() {
    let mut random = Random(0x736d_6f6f_7468);
    let mut tally = Tally::default();
    // A debug build's voices are some twenty times slower.
    let voices = if cfg!(debug_assertions) { 24 } else { 240 };
    for case in 0..voices {
        let rig = Rig::drawn(&mut random);
        let mut voice = Voice::new(
            6,
            rig.configuration.max_pieces,
            0,
            rig.configuration.feedback.steps(),
            1,
            Instant::at(0),
        )
        .expect("memory");
        let mut current = 0;
        key_on(&mut voice, Instant::at(0), &mut random, 0, &rig.context(current));
        voice.output(Instant::at(0), &rig.context(current));
        for n in 1..=90_u64 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            voice.advance(from, &rig.context(current));
            checked(
                &mut voice,
                from,
                &rig.context(current),
                &mut tally,
                &format!("voice {case} at {n}"),
            );
            if random.one_in(25) {
                match random.index(5) {
                    0 => key_on(&mut voice, at, &mut random, n, &rig.context(current)),
                    1 => voice.key_off(at, &rig.context(current)),
                    2 => {
                        let (operator, on) = (random.index(6), random.one_in(2));
                        voice.switch(at, operator, on, &rig.context(current));
                    }
                    _ => {
                        let next = random.index(3);
                        voice.change(at, &rig.context(current), &rig.context(next));
                        current = next;
                    }
                }
            }
            voice.output(at, &rig.context(current));
        }
    }
    println!(
        "{} stretches between discontinuities, {} too short to look at, the worst last coefficients {:.3} of their \
         bound; {} jumps of the output, {} of its slope and {} of its curvature above their bounds, the worst apart \
         {:.3}, {:.3} and {:.3} of them",
        tally.stretches,
        tally.short,
        tally.worst,
        tally.jumps[0],
        tally.jumps[1],
        tally.jumps[2],
        tally.apart[0],
        tally.apart[1],
        tally.apart[2]
    );
    assert!(
        tally.stretches > 80 * voices && tally.jumps.iter().all(|&jumps| jumps > 3 * voices),
        "{} stretches of {voices} voices, jumps {:?}",
        tally.stretches,
        tally.jumps
    );
}

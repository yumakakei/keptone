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

use core::f64::consts::TAU;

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
use keptone_model::graph::Kind;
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
    /// A part drawn from a source, its levels' scaling key moving with its pitch
    /// where `scaled` is set (MATH §2.6).
    fn drawn(random: &mut Random, scaled: bool) -> Self {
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
            ("scaling.key", Value::Choice(if scaled { 2 } else { 0 })),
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
                let mut patch = drawn_patch(random, algorithm, wave, speed);
                if scaled {
                    scale(random, &mut patch);
                }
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

    /// What a voice takes from it in a configuration while one of its patches
    /// plays.
    fn context<'r>(&'r self, configuration: &'r Configuration, index: usize) -> Context<'r> {
        Context {
            patch: &self.patches[index],
            configuration,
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
            Self::On(note, portamento) => voice.key_on(at, note, portamento, n, &context),
            Self::Off => voice.key_off(at, &context),
            Self::Switch(operator, on) => voice.switch(at, operator, on, &context),
            Self::Change(next) => voice.change(at, &context, &rig.context(configuration, next)),
        }
    }

    /// A key-on drawn at an instant.
    fn note(random: &mut Random, at: Instant) -> Self {
        let note = Note {
            key: between(random, 36.0, 84.0).floor(),
            velocity: 120.0,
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

/// How far a voice's output may lie from its value for its operators' gains and
/// phases rounding, in units of the roundings of a gain relatively and of a phase
/// in radians, from its operators' θ and g: each operator's output within its g
/// times 1 and its modulators' outputs' own times 2π, the carriers' summed. An
/// algorithm's modulators have the higher indices.
fn magnified(values: &[(f64, f64); 6], context: &Context<'_>) -> f64 {
    let graph = &context.patch.graph;
    let mut errors = [0.0; 6];
    for k in (0..6).rev() {
        let modulators = graph.edges_to(k).iter().filter(|edge| edge.kind == Kind::Modulation);
        let error: f64 = modulators.map(|edge| errors[edge.from]).sum();
        errors[k] = values[k].1 * (1.0 + TAU * error);
    }
    graph.carriers().iter().map(|&carrier| errors[carrier]).sum()
}

/// The Chebyshev coefficients of a voice's output between two instants of the last
/// sample that it ran, where the last of them lie within a bound that the output's
/// size midway gives; and where they do not, those of its halves, the worst that
/// remains after three halvings, by which a smooth function's last coefficients
/// fall by 2⁻³¹ each and those of one that bends or jumps somewhere within do not:
/// the first piece's and the last's, each with its length, and the worst of all
/// over its bound.
fn resolved(voice: &mut Voice, (a, b): (f64, f64), context: &Context<'_>, within: f64, halvings: u32) -> Resolved {
    let (middle, length) = (f64::midpoint(a, b), b - a);
    let series = coefficients(|x| output_within(voice, middle + 0.5 * length * x, context));
    // The last coefficients of a smooth stretch are its values' roundings
    // averaged.
    let mut values = [(0.0, 0.0); 6];
    voice.within(middle, &mut values, context);
    let size = magnified(&values, context);
    let worst = tail(&series) / (within * U * size.at_least(1e-6));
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
    let one = resolved(voice, (a, middle), context, within, halvings - 1);
    let other = resolved(voice, (middle, b), context, within, halvings - 1);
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

/// What the test counts: the stretches between discontinuities and those too
/// short to look at, the times that several discontinuities within a thousandth
/// of a sample are looked at together, the jets compared at samples' instants, the
/// discontinuities compared, and the worst
/// last coefficients and differences of jumps over their bounds.
#[derive(Default)]
struct Tally {
    stretches: usize,
    short: usize,
    edges: usize,
    clusters: usize,
    jumps: [usize; 3],
    worst: f64,
    apart: [f64; 3],
}

/// Checks the output of a voice over the last sample that it ran between the
/// discontinuities that it found there and its ends, and at each of them, its
/// operators' gains and phases within so many u of themselves; and the jets that it
/// gave at the sample's start after its events, `ends`' first, and at its end before
/// those there, its second, against the output beside them (MATH §10.10).
fn checked(
    voice: &mut Voice,
    (from, ends): (Instant, [Option<Jet>; 2]),
    context: &Context<'_>,
    within: f64,
    tally: &mut Tally,
    what: &str,
) {
    let found = voice.found().to_vec();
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
    for pair in edges.windows(2) {
        let [(a, jump), (b, _)] = pair else { unreachable!("two") };
        if let (Some(jump), Some((jet, last, _))) = (jump, &mut across) {
            let passed = a - *last;
            jet[0] += passed * (jet[1] + 0.5 * passed * jet[2]) + jump.value;
            jet[1] += passed * jet[2] + jump.slope;
            jet[2] += jump.curvature;
            *last = *a;
        }
        if b - a < 1e-2 {
            tally.short += usize::from(b > a);
            before = None;
            continue;
        }
        let now = resolved(voice, (*a, *b), context, within, 3);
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
fn run(seed: u64, scaled: bool, voices: usize, within: f64) -> Tally {
    let mut random = Random(seed);
    let mut tally = Tally::default();
    for case in 0..voices {
        let rig = Rig::drawn(&mut random, scaled);
        let voice = Voice::new(
            6,
            rig.configuration.max_pieces,
            0,
            rig.configuration.feedback.steps(),
            1,
            Instant::at(0),
        )
        .expect("memory");
        // Beside it one that looks for no discontinuity, which sounds the same, bit
        // for bit.
        let mut unreached = rig.configuration;
        unreached.reach = 0;
        let configurations = [&rig.configuration, &unreached];
        let mut pair = [voice.clone(), voice];
        let mut current = 0;
        let first = Act::note(&mut random, Instant::at(0));
        for (voice, configuration) in pair.iter_mut().zip(configurations) {
            first.on(voice, (Instant::at(0), 0), &rig, configuration, current);
            voice.output(Instant::at(0), &rig.context(configuration, current));
        }
        // Its jets at the sample's start after its events.
        let mut ahead = None;
        for n in 1..=90_u64 {
            let (from, at) = (Instant::at(n - 1), Instant::at(n));
            for (voice, configuration) in pair.iter_mut().zip(configurations) {
                voice.advance(from, &rig.context(configuration, current));
            }
            let what = format!("voice {case} at {n}");
            let context = rig.context(&rig.configuration, current);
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
            let ends = [ahead, behind.filter(|_| !close)];
            checked(&mut pair[0], (from, ends), &context, within, &mut tally, &what);
            let act = random.one_in(25).then(|| Act::drawn(&mut random, at));
            for (voice, configuration) in pair.iter_mut().zip(configurations) {
                if let Some(act) = &act {
                    act.on(voice, (at, n), &rig, configuration, current);
                }
            }
            if let Some(Act::Change(next)) = act {
                current = next;
            }
            ahead = pair[0].jets(at, &rig.context(&rig.configuration, current));
            let outputs = [0, 1].map(|index| {
                let output = pair[index].output(at, &rig.context(configurations[index], current));
                let each: Vec<u64> = pair[index].outputs().iter().map(|output| output.to_bits()).collect();
                (output.to_bits(), each)
            });
            assert_eq!(outputs[0], outputs[1], "{what}");
        }
    }
    println!(
        "{} stretches between discontinuities, {} jets at samples' instants, {} too short to look at, {} times \
         several within a thousandth of a \
         sample, the worst last coefficients {:.3} of their bound; {} jumps of the output, {} of its slope and {} of its \
         curvature above their bounds, the worst apart {:.3}, {:.3} and {:.3} of them",
        tally.stretches,
        tally.edges,
        tally.short,
        tally.clusters,
        tally.worst,
        tally.jumps[0],
        tally.jumps[1],
        tally.jumps[2],
        tally.apart[0],
        tally.apart[1],
        tally.apart[2]
    );
    assert!(
        tally.stretches > 80 * voices
            && tally.edges > 150 * voices
            && tally.jumps.iter().all(|&jumps| jumps > 3 * voices),
        "{} stretches of {voices} voices, jumps {:?}",
        tally.stretches,
        tally.jumps
    );
    tally
}

/// So many voices in a release build, whose voices are some twenty times faster
/// than a debug build's, which takes a tenth.
fn voices(count: usize) -> usize {
    if cfg!(debug_assertions) { count / 10 } else { count }
}

#[test]
fn between_its_discontinuities_a_voice_s_output_is_smooth() {
    run(0x736d_6f6f_7468, false, voices(240), 32.0);
}

#[test]
fn between_its_discontinuities_a_voice_whose_scaling_key_moves_is_smooth() {
    // Under `scaling.key = pitch` (MATH §2.6) every operator's offset moves with
    // the pitch through the corners of its keyboard level scaling, its limits and
    // the logarithm to silence below λ = 1 (§3.2), jumping where the pitch does.
    let tally = run(0x7363_616c_6564, true, voices(240), 512.0);
    assert!(
        tally.clusters >= voices(240) / 48,
        "{} times several discontinuities close by",
        tally.clusters
    );
}

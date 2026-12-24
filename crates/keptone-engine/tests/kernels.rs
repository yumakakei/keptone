// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels of docs/MATH.md §10 in a voice, at orders 1 and 2, through the
//! configuration's kernel, which the tests set after the configuration is
//! built, the engine taking none yet (DESIGN §16): a steady carrier's output is
//! its value at the output's instant times sincʳ of its frequency over the
//! engine's rate, a modulator's average is stamped at the instant of the
//! operator that it modulates (§10.5), and a key-on's average takes the gain
//! before it, 0 for a new voice, on its side and the gain that it starts on the
//! other (§10.9), each within a bound from rounding analysis; what the voice
//! records is its values at each instant; and for every built-in algorithm,
//! both orders and both `adaa.modulators`, through a key-on, a key pressed
//! again, two changes of algorithm, a key-off, an end and a new voice, under
//! both scopes of the graph, and for drawn graphs of six operators, some of
//! whose operators are needed at two instants or take outputs given samples
//! before, each operator's output is the one that §10.1–§10.5, §10.8 and §10.9
//! at the samples' instants give from what the voice recorded at the instants
//! of the graph's alignment, within the roundings of two evaluations of one
//! graph; and so with feedback, at FB 3 and
//! above for every built-in algorithm and at κ 2⁻⁵ for the drawn graphs, under
//! the relaxation, dx7-discrete and clamp, through changes of algorithm and of
//! FB: a self-loop's delay-free solution averaged in Θ (§10.8), its solution
//! from `keptone_math::kepler`, and a stage that lags, loops or recurs averaged
//! on the solved phase that its memory gives, which its value at the instant
//! checks; and with the series' table, at FB 5 for every built-in algorithm, a
//! self-loop's band-limited form at its kernel's stamp and at its instant
//! (§9.5, §10.8), the averaged point form where a jump lies in the kernel's
//! support, from the frequencies that the voice records, which its probes
//! check.

mod common;

use std::sync::OnceLock;

use common::{near, on_circle};
use keptone_engine::compile::{CompiledPatch, FeedbackEdge};
use keptone_engine::configuration::Configuration;
use keptone_engine::control::Limited;
use keptone_engine::feedback::{Band, band_limited};
use keptone_engine::graph::alignment::{Alignment, Input, Kernel, need};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Jump, Plan, Recorded};
use keptone_engine::lfo::Lfo;
use keptone_engine::pieces::Portamento;
use keptone_engine::pitch::frequency;
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::tuning::Tuning;
use keptone_engine::voice::{Context, Note, Voice};
use keptone_math::kapteyn::Table;
use keptone_math::{adaa, kepler, sin2pi, sinc};
use keptone_model::function::Function;
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Mode, Value as Parameter, Wave};

/// The engine's rate.
const RATE: f64 = 48_000.0;

/// The unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// 2π.
const TAU: f64 = std::f64::consts::TAU;

/// No controller.
const NONE: Limited = Limited {
    value: 0.0,
    on_scale: 0.0,
};

/// The table of the band-limited form at the defaults,
/// `feedback.series_beta_max` 0.8 and `feedback.series_epsilon` 2⁻⁵³, which the
/// engine builds from them too (MATH §9.5), built once for the tests that
/// share it.
fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::new(0.8, U).expect("the table of the defaults"))
}

/// The series at its default, which the settings here leave out.
const SERIES: (&str, Value) = ("feedback.series_beta_max", Value::Number(0.8));

/// Settings that the configuration takes, changed as given.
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

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A part of a patch under a kernel, its LFO from sample 0 on, and the
/// series' table where its settings take the band-limited form (MATH §9.5).
struct Rig {
    configuration: Configuration,
    tuning: Tuning,
    lfo: Lfo,
    patch: CompiledPatch,
    /// The graph that the patch plays, with its feedback edges and their κ.
    graph: Graph,
    feedback: Vec<FeedbackEdge>,
    streams: Streams,
    series: Option<&'static Table>,
}

impl Rig {
    /// A part of a patch in settings changed so, under a kernel.
    fn new(changes: &[(&str, Value)], kernel: Kernel, patch: &Patch) -> Self {
        let mut configuration = Configuration::new(&settings(changes), RATE).expect("a configuration");
        configuration.kernel = kernel;
        let streams = Streams::of(configuration.lfo_seed, 0);
        let graph = Graph::of_algorithm(patch.voice.algorithm, true);
        let patch = CompiledPatch::new(patch, &Function::initial(), &configuration);
        let feedback = patch.plan.feedback_edges().collect();
        let lfo = Lfo::new(Instant::at(0), patch.lfo.speed, RATE, streams.part, 0);
        let series = (configuration.feedback.band.beta_max > 0.0).then(table);
        Self {
            tuning: Tuning::equal(configuration.a4_hz),
            configuration,
            lfo,
            patch,
            graph,
            feedback,
            streams,
            series,
        }
    }

    /// What a voice takes from it.
    fn context(&self) -> Context<'_> {
        Context {
            changes: common::changes(),
            patch: &self.patch,
            configuration: &self.configuration,
            tuning: &self.tuning,
            series: self.series,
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

    /// A voice of six operators from sample 0 on, with the records of so many
    /// samples and room for the series' coefficients, as the engine gives it.
    fn voice(&self, depth: u64) -> Voice {
        Voice::new(
            6,
            self.configuration.max_pieces,
            self.series.map_or(0, Table::len),
            self.configuration.feedback.steps(),
            usize::try_from(depth).expect("a depth"),
            Instant::at(0),
        )
        .expect("memory")
    }
}

/// sₒᵤₜ in engine samples at the least that a kernel needs for graphs of six
/// operators: ⌈6r/2⌉ where it averages the outputs that modulate, else ⌈r/2⌉
/// (MATH §10.5).
fn lag(kernel: Kernel) -> u64 {
    let r = u64::from(kernel.order);
    if kernel.modulators { 6 * r } else { r }.div_ceil(2)
}

/// A note.
const fn note(key: f64) -> Note {
    Note {
        key,
        velocity: 100.0,
        per_note: 0.0,
    }
}

/// A patch of fixed operators that hold their levels: OP1 at 1000 Hz and
/// level 99 and OP2 at 100 Hz and `modulator`, the others silent, under
/// algorithm 1, where OP2 modulates OP1.
fn steady(modulator: f64) -> Patch {
    let mut patch = Patch::init();
    for (k, operator) in patch.voice.operators.iter_mut().enumerate() {
        operator.mode = Mode::Fixed;
        operator.envelope.rates = [value(99.0); 4];
        operator.envelope.levels = [value(99.0), value(99.0), value(99.0), value(0.0)];
        operator.output_level = value(match k {
            0 => 99.0,
            1 => modulator,
            _ => 0.0,
        });
    }
    patch.voice.operators[0].coarse = value(3.0);
    patch.voice.operators[1].coarse = value(2.0);
    patch
}

/// Each order, `adaa.modulators` and feedback model, the relaxation and
/// dx7-discrete.
fn cases() -> impl Iterator<Item = (u8, bool, u8)> {
    [1, 2].into_iter().flat_map(|order| {
        [true, false]
            .into_iter()
            .flat_map(move |modulators| [0, 1].map(move |model| (order, modulators, model)))
    })
}

/// sincʳ of a frequency over the engine's rate, the kernel of order r's
/// response there (MATH §10).
fn shrunk(frequency: f64, order: u8) -> f64 {
    let once = sinc(frequency / RATE);
    if order == 2 { once * once } else { once }
}

/// A bound of a kernel's output against g sincʳ(Δ) sin 2πθ for a steady
/// operator whose phase moves by Δ a sample and is θ at the stamp: the kernel
/// within 13.3u of its exact value at its binary64 inputs, 9u for ADAA-1
/// (MATH §10.2, §10.3); its midpoints within 4u turns of those of the exact
/// line through θ, the phase's two-sums keeping it within 2⁻⁵³ of the sum of
/// its increments, each within 12u of Δ (`linear_increment`), and each
/// midpoint rounding once, which moves the sine by 2π times that; and the
/// test's sinc, sine and products within 8u: g(K + 8πu + 8u).
fn steady_bound(order: u8, gain: f64) -> f64 {
    let kernel = if order == 1 { 9.0 * U } else { 13.3 * U };
    gain * (kernel + 8.0 * std::f64::consts::PI * U + 8.0 * U)
}

/// The steady patch's voice under a kernel and a feedback model, by its index
/// in `feedback.model`, keyed at sample 0 and evaluated sₒᵤₜ after each record
/// from 2000 to 2100, `check` given the voice and the output's instant after
/// each evaluation.
fn steadily(kernel: Kernel, modulator: f64, model: u8, mut check: impl FnMut(&Voice, u64, f64)) {
    let rig = Rig::new(&[("feedback.model", Value::Choice(model))], kernel, &steady(modulator));
    let context = rig.context();
    let lag = lag(kernel);
    let mut voice = rig.voice(lag + 1);
    for n in 0..=2100_u64 {
        let at = Instant::at(n);
        if n > 0 {
            voice.advance(Instant::at(n - 1), &context);
        } else {
            voice.key_on(at, note(60.0), Portamento::Still, 0, &context);
        }
        voice.record(at, &context);
        let Some(out) = n.checked_sub(lag) else {
            continue;
        };
        let output = voice.evaluate(Instant::at(out), &context);
        if out >= 2000 {
            check(&voice, out, output);
        }
    }
}

#[test]
fn a_steady_carrier_is_averaged_about_the_output_s_instant() {
    // OP1 alone at 1000 Hz: the kernel of order r takes its line of phase
    // about the output's instant, its own D_r before it (MATH §10.5), so that
    // its output is g sincʳ(f/fₑ) sin 2πθ there, under the relaxation and
    // under dx7-discrete, whose voices record no relaxation.
    for (order, modulators, model) in cases() {
        let kernel = Kernel { order, modulators };
        let shrink = shrunk(1000.0, order);
        steadily(kernel, 0.0, model, |voice, out, output| {
            let recorded = voice.recorded(0, Instant::at(out)).expect("a record");
            let (phase, gain) = recorded.after;
            let expected = gain * shrink * sin2pi(phase);
            assert!(
                (output - expected).abs() <= steady_bound(order, gain),
                "order {order}, sample {out}: {output} against {expected}"
            );
            assert!(gain > 0.5);
        });
    }
}

#[test]
fn a_modulator_s_average_is_stamped_at_its_carrier_s_instant() {
    // OP2 at 100 Hz modulates OP1. Where the kernel averages the outputs that
    // modulate, OP2's average is stamped at OP1's instant, D_r after the
    // output's, a whole sample for ADAA-2 and half of one for ADAA-1; where it
    // does not, OP2 is evaluated at OP1's instant and its average, which only
    // the probe reads, is stamped D_r before it, at the output's (MATH §10.5).
    for (order, modulators, model) in cases() {
        let kernel = Kernel { order, modulators };
        let shrink = shrunk(100.0, order);
        steadily(kernel, 75.0, model, |voice, out, _| {
            let phase = if !modulators {
                voice.recorded(1, Instant::at(out)).expect("a record").after.0
            } else if order == 2 {
                voice.recorded(1, Instant::at(out + 1)).expect("a record").after.0
            } else {
                voice.recorded(1, Instant::at(out + 1)).expect("a record").middle.0
            };
            let gain = voice.recorded(1, Instant::at(out)).expect("a record").after.1;
            let expected = gain * shrink * sin2pi(phase);
            let averaged = voice.outputs()[1];
            assert!(
                (averaged - expected).abs() <= steady_bound(order, gain),
                "order {order}, modulators {modulators}, sample {out}: {averaged} against {expected}"
            );
            assert!(gain > 0.01);
        });
    }
}

#[test]
fn a_key_on_is_averaged_as_it_jumps() {
    // A new voice keyed at sample 500, OP1 alone: before its first note its
    // gain is 0 (MATH §10.9). At the output's instant 499 the kernels lie
    // before the key-on and give 0. At 500 the key-on is at their centre:
    // under ADAA-2 the tent's later half, ∫₀¹ (1 − t) sin 2π(θ + tΔ) dt with θ
    // the phase that the key-on sets and Δ the next sample's increment, times
    // the gain that the key-on starts; under ADAA-1 the box's later half, over
    // half a sample, times that gain. Each is §10.9's part, which
    // `adaa::part` gives within u|L|(7.92|w| + 3.11|γL|), and the voice's own
    // forms within 8u more: within 16u of the gain.
    for order in [1, 2] {
        let kernel = Kernel {
            order,
            modulators: false,
        };
        let rig = Rig::new(&[], kernel, &steady(0.0));
        let context = rig.context();
        let lag = lag(kernel);
        let mut voice = rig.voice(lag + 1);
        for n in 0..=510_u64 {
            let at = Instant::at(n);
            if n > 0 {
                voice.advance(Instant::at(n - 1), &context);
            }
            if n == 500 {
                voice.key_on(at, note(60.0), Portamento::Still, 0, &context);
            }
            voice.record(at, &context);
            let Some(out) = n.checked_sub(lag) else {
                continue;
            };
            let output = voice.evaluate(Instant::at(out), &context);
            if out == 499 {
                assert_eq!(output, 0.0, "order {order}");
            }
            if out == 500 {
                let start = voice.recorded(0, Instant::at(500)).expect("a record").after;
                let next = voice.recorded(0, Instant::at(501)).expect("a record");
                let expected = if order == 2 {
                    adaa::part(0.5_f64.mul_add(next.step, start.0), next.step, 1.0, 0.5, -1.0)
                } else {
                    adaa::part(0.5_f64.mul_add(next.first, start.0), next.first, 0.5, 1.0, 0.0)
                };
                let expected = start.1 * expected;
                assert!(
                    (output - expected).abs() <= 16.0 * U * start.1,
                    "order {order}: {output} against {expected}"
                );
                assert!(start.1 > 0.0 && output.abs() > 0.0);
            }
        }
    }
}

#[test]
fn a_voice_records_its_values_at_each_instant() {
    // What a voice records of each sample is its values there: after the
    // events its probe's, before them its probe's before them, at the
    // sample's middle what `Voice::within` gives there, and the increments
    // within 2⁻⁵² of the differences of the phases on the circle, which the
    // phase's two-sums keep within 2⁻⁵³ of the sum of the increments; and, at
    // the instant and at the middle, the frequency of each operator that a
    // self-loop enters by a graph in flight, its ratio over the rate times 2 to
    // its probe's pitch there, and 0 for the others: OP6's under algorithm 5,
    // and OP2's under algorithm 2, to which the patch changes at sample 300,
    // where the voice's evaluation, two samples behind, takes the new graph
    // after its record of sample 302 and before its advance to 303.
    let kernel = Kernel {
        order: 1,
        modulators: true,
    };
    let changes = [("graph.algorithm_scope", Value::Choice(0)), SERIES];
    let rigs = [
        Rig::new(&changes, kernel, &mirrored_patch(5, true, 5.0)),
        Rig::new(&changes, kernel, &mirrored_patch(2, true, 5.0)),
    ];
    let looped: Vec<usize> = rigs
        .iter()
        .map(|rig| {
            rig.feedback
                .iter()
                .find(|edge| edge.from == edge.to)
                .expect("a self-loop")
                .to
        })
        .collect();
    assert_eq!(looped, [5, 1], "OP6's and OP2's self-loops");
    // The operators whose frequencies a record holds at sample n, at its
    // instant or at its middle.
    let held = |k: usize, n: u64, middle: bool| (k == 5 && n < 303) || (k == 1 && n >= if middle { 301 } else { 300 });
    let mut voice = rigs[0].voice(4);
    let mut previous = [0.0; 6];
    let mut recorded_frequencies = 0;
    let mut part = 0;
    for n in 0..400_u64 {
        let at = Instant::at(n);
        let context = rigs[part].context();
        let mut before = [(0.0, 0.0); 6];
        let mut middle = [(0.0, 0.0); 6];
        let mut pitches = [0.0; 6];
        if n > 0 {
            voice.advance(Instant::at(n - 1), &context);
            voice.within(0.5, &mut middle, &context);
            let half = Instant::at(n - 1).after(0.5).expect("an instant");
            for (k, slot) in before.iter_mut().enumerate() {
                let probe = voice.probe(k, at, &context).expect("a probe");
                *slot = (probe.phase, probe.gain);
                pitches[k] = voice.probe(k, half, &context).expect("a probe").pitch;
            }
        }
        if n == 0 || n == 200 {
            voice.key_on(at, note(64.0), Portamento::Still, n, &context);
        }
        if n == 300 {
            voice.change(at, &rigs[0].context(), &rigs[1].context());
            part = 1;
        }
        let context = rigs[part].context();
        let frequency_of = |k: usize, pitch: f64| frequency(rigs[part].patch.operators[k].ratio / RATE, pitch).abs();
        voice.record(at, &context);
        for k in 0..6 {
            let recorded = voice.recorded(k, at).expect("a record");
            let probe = voice.probe(k, at, &context).expect("a probe");
            assert!(
                there(recorded.after, (probe.phase, probe.gain)),
                "sample {n}, operator {k}"
            );
            let wanted = if held(k, n, false) {
                frequency_of(k, probe.pitch)
            } else {
                0.0
            };
            assert!(near(recorded.frequency, wanted, 64.0), "sample {n}, operator {k}");
            recorded_frequencies += usize::from(wanted > 0.0);
            if n > 0 {
                assert!(there(recorded.before, before[k]), "sample {n}, operator {k}");
                assert!(there(recorded.middle, middle[k]), "sample {n}, operator {k}");
                let wanted = if held(k, n, true) {
                    frequency_of(k, pitches[k])
                } else {
                    0.0
                };
                assert!(
                    near(recorded.middle_frequency, wanted, 64.0),
                    "sample {n}, operator {k}, the middle"
                );
                let around = |turns: f64| turns - turns.round_ties_even();
                let whole = around(before[k].0 - previous[k] - recorded.step);
                let half = around(middle[k].0 - previous[k] - recorded.first);
                assert!(whole.abs() <= 2.0 * f64::EPSILON && half.abs() <= 2.0 * f64::EPSILON);
            }
            previous[k] = probe.phase;
        }
        voice.evaluate(Instant::at(n.saturating_sub(2)), &context);
    }
    assert_eq!(recorded_frequencies, 303 + 100, "frequencies recorded");
}

/// A patch of six operators under an algorithm, in the ratio mode at
/// different ratios and levels, the LFO moving their pitch, OSC KEY SYNC on
/// and an FB, OP2 to OP6 switched on or off.
fn mirrored_patch(algorithm: u8, on: bool, feedback: f64) -> Patch {
    let mut patch = Patch::init();
    patch.voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
    patch.voice.feedback = value(feedback);
    patch.voice.oscillator_sync = true;
    patch.voice.lfo.speed = value(75.0);
    patch.voice.lfo.pitch_depth = value(30.0);
    patch.voice.lfo.wave = Wave::Triangle;
    patch.voice.lfo.sync = false;
    patch.voice.pitch_sensitivity = value(6.0);
    let coarse = [1.0, 2.0, 3.0, 1.0, 5.0, 2.0];
    let levels = [96.0, 78.0, 90.0, 82.0, 74.0, 86.0];
    for (k, operator) in patch.voice.operators.iter_mut().enumerate() {
        operator.coarse = value(coarse[k]);
        operator.output_level = value(levels[k]);
        operator.envelope.rates = [value(99.0), value(70.0), value(99.0), value(90.0)];
        operator.envelope.levels = [value(99.0), value(92.0), value(92.0), value(0.0)];
        operator.on = k == 0 || on;
    }
    patch
}

/// What MATH §10 gives each operator of a voice from what the voice recorded,
/// mirrored from §10.1–§10.5, §10.8 at κ = 0 and §10.9 at the samples'
/// instants, in the arithmetic that MATH's forms name, which the voice's
/// evaluation also takes: each component evaluated at the instants of the
/// graph's alignment, which tests/alignment.rs checks against a walk of its
/// own, and each evaluation's kernel and outputs by its slot, 2k at a whole
/// sample's instant and 2k + 1 at a half sample's, the outputs of each sample
/// kept for those taken samples later.
struct Reference {
    /// The kernel.
    kernel: Kernel,
    /// `feedback.model` by its index: 0 the relaxation, 1 dx7-discrete, 2
    /// clamp, whose β is held at `feedback.beta_clamp`'s default.
    model: u8,
    /// The κ of the edge that closes the component of each operator that it
    /// enters, 0 elsewhere.
    kappas: Vec<f64>,
    /// Each slot's β at its last evaluation, for a self-loop's operator.
    beta: [f64; 12],
    /// Its κ there.
    kappa: [f64; 12],
    /// Its μ there without the feedback edge's term.
    outer: [f64; 12],
    /// The output's offset in half samples, the need of graphs of six
    /// operators.
    output: u64,
    /// The samples that the voice's history keeps, sₒᵤₜ and one.
    depth: usize,
    /// The graph at the output's instant, none before the first.
    graph: Option<Graph>,
    /// Its alignment.
    alignment: Option<Alignment>,
    /// Each operator's component.
    component_of: Vec<usize>,
    /// The edges that close their components, a self-loop's and a loop's one
    /// feedback edge, whose terms are κ's, 0 here (MATH §9.1).
    closing: Vec<(usize, usize)>,
    /// Each component's operators in their order of evaluation, none for a
    /// loop that no model solves, closed by other than one feedback edge or
    /// whose other edges leave a loop, which gives nothing (MATH §9.7).
    orders: Vec<Option<Vec<usize>>>,
    /// Each slot's μ at its last evaluation.
    mu: [f64; 12],
    /// Its x there, reduced.
    start: [f64; 12],
    /// The side of the triangular kernel that it took last.
    side: [(f64, f64); 12],
    /// Whether its kernel restarts at its next evaluation.
    restart: [bool; 12],
    /// Its value at its instant.
    points: [f64; 12],
    /// Each sample's averages and values by slot.
    history: Vec<[(f64, f64); 12]>,
    /// Each operator's average at its last evaluation.
    outputs: [f64; 6],
    /// The settings of the band-limited form where the voice takes its table
    /// (MATH §9.5, §10.8).
    band: Option<Band>,
    /// Whether nothing jumped at each slot's last instant, a whole sample's,
    /// for a self-loop's operator.
    steady: [bool; 12],
    /// Room for the series' coefficients.
    room: Vec<f64>,
    /// The averages that the band-limited form changed.
    banded: usize,
    /// The values at an instant that it changed.
    pointed: usize,
    /// Under ADAA-2, whether the sample that ended at each slot's last
    /// instant was split at jumps of its gain (MATH §10.9).
    split: [bool; 12],
    /// Then its parts but the last as the tent's earlier side, each times the
    /// gain at its end from its own side.
    partial: [f64; 12],
    /// And its last part as the earlier side.
    ending: [f64; 12],
    /// The samples split at jumps.
    parted: usize,
    /// The kernels split about a centre where the gain jumps: under ADAA-2
    /// the tents whose two sides were split, and under ADAA-1 the boxes at a
    /// half sample's instant.
    centred: usize,
    /// The kernels restarted after a sample that was split.
    restarted: usize,
    /// The samples of a delay-free self-loop split in Θ at its gain's jumps.
    looped: usize,
    /// Those of a self-loop that another operator modulates.
    modulated: usize,
    /// The averages for which the averaged point form stood for the
    /// band-limited one because a jump lay inside a sample of the support.
    gave: usize,
}

/// A part of a sample between the jumps inside it (MATH §10.9): its start and
/// end in samples from the sample's start, x at its midpoint and x's increment
/// over it, or Θ's of a self-loop's delay-free solution, with β over it.
type Part = (f64, f64, f64, f64, Option<f64>);

/// The parts of a window of a sample between the jumps inside it, x linear
/// on each (MATH §10.9), from x at the window's start, the window's ends as
/// the samples from the sample's start and the phase's increments from there,
/// the phase's increments to the jumps, and μ's rate over the window, μ linear
/// in time.
fn parts_of(start: f64, window: [(f64, f64); 2], rate: f64, jumps: &[Jump]) -> Vec<Part> {
    let [(origin, first), end] = window;
    (0..=jumps.len())
        .map(|index| {
            let (from, before) = if index == 0 {
                (origin, first)
            } else {
                (jumps[index - 1].at, jumps[index - 1].step)
            };
            let (to, after) = jumps.get(index).map_or(end, |jump| (jump.at, jump.step));
            let increment = (after - before) + (to - from) * rate;
            let at_start = (start + (before - first)) + (from - origin) * rate;
            (from, to, 0.5_f64.mul_add(increment, at_start), increment, None)
        })
        .collect()
}

/// Kepler's equation's solution at a phase in turns and a β, a negative β's
/// half a turn away: Θ − Φ in turns, and sin Θ.
fn solve(phase: f64, beta: f64) -> (f64, f64) {
    let (at, magnitude) = if beta < 0.0 {
        (phase - 0.5, -beta)
    } else {
        (phase, beta)
    };
    let solution = kepler::solve(at, magnitude, 16);
    let sine = sin2pi(solution.turns);
    (
        solution.turns - (at - at.round_ties_even()),
        if beta < 0.0 { -sine } else { sine },
    )
}

/// A window of a sample of a self-loop's delay-free solution (MATH §10.9): Θ
/// at its start, its ends as [`parts_of`] takes them, Θ's increment to its end
/// and β at its two ends, μ at its start with the feedback edge's term, μ's
/// other terms at its start and their rate a sample, and κ over it.
struct Window {
    start: f64,
    bounds: [(f64, f64); 2],
    increment: f64,
    betas: (f64, f64),
    mu: f64,
    outer: (f64, f64),
    kappa: f64,
}

/// A part's integral under a kernel's weight: 0 ADAA-1's box, 1 the tent's
/// later side, 1 − t, and 2 its earlier side, t; a self-loop's by §10.8's B
/// and C of its two Θs, L(wB − γLC/(2π)).
fn integral((from, to, midpoint, increment, beta): Part, weight: u8) -> f64 {
    let length = to - from;
    let middle = 0.5_f64.mul_add(length, from);
    let (at, slope) = match weight {
        0 => (1.0, 0.0),
        1 => (1.0 - middle, -1.0),
        _ => (middle, 1.0),
    };
    match beta {
        None => adaa::part(midpoint, increment, length, at, slope),
        Some(beta) => {
            let (average, slopes) = adaa::kepler_side(midpoint, increment, beta);
            length * (at * average - slope * length * slopes / TAU)
        }
    }
}

/// x reduced to [−½, ½].
fn reduced(x: f64) -> f64 {
    x - x.round_ties_even()
}

/// The slot of an operator's evaluation at a lead.
fn slot(k: usize, lead: u64) -> usize {
    2 * k + usize::from(!lead.is_multiple_of(2))
}

impl Reference {
    /// Before a voice's first graph.
    fn new(kernel: Kernel, model: u8) -> Self {
        Self {
            kernel,
            model,
            kappas: Vec::new(),
            beta: [0.0; 12],
            kappa: [0.0; 12],
            outer: [0.0; 12],
            output: need(6, kernel).expect("a need"),
            depth: usize::try_from(lag(kernel) + 1).expect("a depth"),
            graph: None,
            alignment: None,
            component_of: Vec::new(),
            closing: Vec::new(),
            orders: Vec::new(),
            mu: [0.0; 12],
            start: [0.0; 12],
            side: [(0.0, 0.0); 12],
            restart: [false; 12],
            points: [0.0; 12],
            history: Vec::new(),
            outputs: [0.0; 6],
            band: None,
            steady: [false; 12],
            room: vec![0.0; table().len()],
            banded: 0,
            pointed: 0,
            split: [false; 12],
            partial: [0.0; 12],
            ending: [0.0; 12],
            parted: 0,
            centred: 0,
            restarted: 0,
            looped: 0,
            modulated: 0,
            gave: 0,
        }
    }

    /// With the band-limited form's settings, the voice taking its table.
    const fn with_series(mut self, band: Band) -> Self {
        self.band = Some(band);
        self
    }

    /// Whether an evaluation or the output takes operator k's average, or, where
    /// `average` is false, its value at its instant.
    fn taken_as(alignment: &Alignment, k: usize, average: bool) -> bool {
        alignment
            .inputs()
            .iter()
            .chain(alignment.outputs())
            .any(|input| input.from == k && input.averaged == average)
    }

    /// An operator's modulators: each edge's source, whether it closes its
    /// component and whether it lies within the operator's component.
    fn modulators(
        graph: &Graph,
        component_of: &[usize],
        closing: &[(usize, usize)],
        k: usize,
    ) -> Vec<(usize, bool, bool)> {
        graph
            .edges_to(k)
            .iter()
            .map(|edge| {
                (
                    edge.from,
                    closing.contains(&(edge.from, edge.to)),
                    component_of[edge.from] == component_of[k],
                )
            })
            .collect()
    }

    /// The lead of operator k's evaluation in a class, 0 for whole samples'
    /// instants and 1 for half samples', in an alignment of components.
    fn lead_of(&self, alignment: &Alignment, component_of: &[usize], k: usize, class: usize) -> Option<u64> {
        alignment
            .evaluations()
            .iter()
            .map(|evaluation| (evaluation.component, self.output - evaluation.offset))
            .find(|&(component, lead)| component == component_of[k] && slot(k, lead) == 2 * k + class)
            .map(|(_, lead)| lead)
    }

    /// The graph that the record at the output's instant gives: each
    /// operator's component and its order within it, each after its
    /// modulators there but the feedback edge's, and the graph's alignment;
    /// the kernel of each evaluation whose operator takes other modulators or
    /// an instant that the old graph did not evaluate it at restarts, but at
    /// the voice's first graph (MATH §10.9).
    fn take(&mut self, rig: &Rig) {
        let graph = &rig.graph;
        let found = components(graph);
        let count = graph.operators();
        let mut component_of = vec![0; count];
        for (index, component) in found.iter().enumerate() {
            for &k in component.operators() {
                component_of[k] = index;
            }
        }
        // A self-loop's edge closes it, and so does a loop's one feedback edge.
        let mut closing = Vec::new();
        for (index, component) in found.iter().enumerate() {
            let inner: Vec<(usize, usize)> = graph
                .edges()
                .iter()
                .filter(|edge| {
                    edge.kind == Kind::Feedback && component_of[edge.from] == index && component_of[edge.to] == index
                })
                .map(|edge| (edge.from, edge.to))
                .collect();
            match component.operators() {
                &[k] => closing.extend(graph.edges_to(k).iter().filter(|edge| edge.from == k).map(|_| (k, k))),
                _ if inner.len() == 1 => closing.extend(inner),
                _ => {}
            }
        }
        let orders: Vec<Option<Vec<usize>>> = found
            .iter()
            .enumerate()
            .map(|(index, component)| {
                let closed = closing
                    .iter()
                    .filter(|&&(from, to)| component_of[from] == index && component_of[to] == index)
                    .count();
                if component.operators().len() > 1 && closed != 1 {
                    return None;
                }
                let mut left = component.operators().to_vec();
                let mut order = Vec::new();
                while !left.is_empty() {
                    let ready = left
                        .iter()
                        .copied()
                        .filter(|&k| {
                            graph.edges_to(k).iter().all(|edge| {
                                closing.contains(&(edge.from, edge.to))
                                    || component_of[edge.from] != component_of[k]
                                    || order.contains(&edge.from)
                            })
                        })
                        .max()?;
                    order.push(ready);
                    left.retain(|&k| k != ready);
                }
                Some(order)
            })
            .collect();
        let alignment = Alignment::new(graph, &found, self.kernel, self.output).expect("aligned");
        if let (Some(old), Some(was)) = (&self.graph, &self.alignment) {
            for index in 0..2 * count {
                let (k, class) = (index / 2, index % 2);
                if let Some(lead) = self.lead_of(&alignment, &component_of, k, class) {
                    self.restart[index] |= self.lead_of(was, &self.component_of, k, class) != Some(lead)
                        || Self::modulators(old, &self.component_of, &self.closing, k)
                            != Self::modulators(graph, &component_of, &closing, k);
                }
            }
        }
        self.kappas = vec![0.0; count];
        for edge in &rig.feedback {
            if closing.contains(&(edge.from, edge.to)) {
                self.kappas[edge.to] = edge.kappa;
            }
        }
        self.graph = Some(graph.clone());
        self.alignment = Some(alignment);
        self.component_of = component_of;
        self.closing = closing;
        self.orders = orders;
    }

    /// An output that an evaluation takes, from the history.
    fn taken(&self, alignment: &Alignment, input: &Input, pass: usize) -> f64 {
        let giver = &alignment.evaluations()[input.evaluation];
        let index = slot(input.from, self.output - giver.offset);
        let back = usize::try_from(input.back).expect("a few samples");
        let (averaged, point) = pass
            .checked_sub(back)
            .map_or((0.0, 0.0), |sample| self.history[sample][index]);
        if input.averaged { averaged } else { point }
    }

    /// The carriers' sum at the output's instant `at`, each evaluation's
    /// averages and values taken from what the voice recorded.
    fn evaluate(&mut self, voice: &Voice, at: u64) -> f64 {
        let graph = self.graph.clone().expect("a graph");
        let alignment = self.alignment.clone().expect("an alignment");
        let recorded = |k: usize, j: u64| voice.recorded(k, Instant::at(at + j)).unwrap_or_default();
        let jumps = |k: usize, j: u64| voice.jumps(k, Instant::at(at + j)).map_or_default(<[Jump]>::to_vec);
        let pass = self.history.len();
        self.history.push([(0.0, 0.0); 12]);
        self.outputs = [0.0; 6];
        for evaluation in alignment.evaluations() {
            let lead = self.output - evaluation.offset;
            let Some(order) = self.orders[evaluation.component].clone() else {
                // A loop that no model solves gives nothing.
                for k in found_operators(&graph, &self.component_of, evaluation.component) {
                    let own = slot(k, lead);
                    self.points[own] = 0.0;
                    self.history[pass][own] = (0.0, 0.0);
                }
                continue;
            };
            // A feedback stage at κ other than 0: a self-loop whose solution
            // is delay-free (§10.8) is mirrored in Θ, and every other operator
            // of a stage takes its solved phase from the voice's memory.
            let kappa = order
                .iter()
                .map(|&k| self.kappas[k])
                .fold(0.0, |sum, kappa| sum + kappa);
            let single = order.len() == 1;
            for k in order {
                let inputs = &alignment.inputs()[evaluation.inputs.clone()];
                let fed = if kappa == 0.0 {
                    Fed::Plain
                } else if single && self.model != 1 && !voice.memory().lagging(k) {
                    Fed::Kepler(voice.memory().evaluated(slot(k, lead)).expect("an evaluation"))
                } else {
                    Fed::Read(voice.memory().evaluated(slot(k, lead)).expect("an evaluation"))
                };
                self.average(&graph, &alignment, inputs, k, lead, pass, (&recorded, &jumps), fed);
            }
        }
        alignment
            .outputs()
            .iter()
            .fold(0.0, |sum, input| sum + self.taken(&alignment, input, pass))
    }

    /// μ of operator k at an evaluation, the term of the edge that closes its
    /// component `closing`.
    fn mu_of(
        &self,
        graph: &Graph,
        alignment: &Alignment,
        inputs: &[Input],
        (k, class, pass): (usize, usize, usize),
        closing: f64,
    ) -> f64 {
        graph.edges_to(k).iter().fold(0.0, |sum, edge| {
            let term = if self.closing.contains(&(edge.from, edge.to)) {
                closing
            } else if self.component_of[edge.from] == self.component_of[k] {
                self.points[2 * edge.from + class]
            } else {
                inputs
                    .iter()
                    .find(|input| input.to == k && input.from == edge.from)
                    .map_or(0.0, |input| self.taken(alignment, input, pass))
            };
            sum + term
        })
    }

    /// The parts of a window of a self-loop's sample between the jumps of its
    /// gain inside it, in Θ (MATH §10.9): Θ solved anew on either side of
    /// each jump, at θ plus μ's other terms there, taken linearly, and β of
    /// the gain on that side; each part's β the mean of β at its ends.
    fn kepler_parts_of(&self, window: &Window, jumps: &[Jump]) -> Vec<Part> {
        let [(origin, first), (end, _)] = window.bounds;
        let side = |jump: &Jump, gain: f64| {
            let outer = window.outer.0 + (jump.at - origin) * window.outer.1;
            let beta = self.beta(window.kappa, gain);
            let (offset, _) = solve(jump.turns + outer, beta);
            ((jump.step - first) + ((outer + offset) - window.mu), beta)
        };
        (0..=jumps.len())
            .map(|index| {
                let (from, (low, low_beta)) = if index == 0 {
                    (origin, (0.0, window.betas.0))
                } else {
                    let jump = &jumps[index - 1];
                    (jump.at, side(jump, jump.after))
                };
                let (to, (high, high_beta)) = jumps
                    .get(index)
                    .map_or((end, (window.increment, window.betas.1)), |jump| {
                        (jump.at, side(jump, jump.before))
                    });
                let increment = high - low;
                (
                    from,
                    to,
                    0.5_f64.mul_add(increment, window.start + low),
                    increment,
                    Some(f64::midpoint(low_beta, high_beta)),
                )
            })
            .collect()
    }

    /// β = 2πκg of a self-loop, held at `feedback.beta_clamp`'s default under
    /// clamp (MATH §9.1, §9.6).
    fn beta(&self, kappa: f64, gain: f64) -> f64 {
        let beta = TAU * (kappa * gain);
        if self.model == 2 {
            beta.clamp(-0.999, 0.999)
        } else {
            beta
        }
    }

    /// Operator k's average and value at an evaluation of a lead (MATH
    /// §10.1–§10.4, §10.8, §10.9 at the samples' instants).
    #[expect(
        clippy::too_many_arguments,
        reason = "an evaluation's operator takes all that it depends on"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "the mirror of an operator's kernel, read from top to bottom"
    )]
    fn average(
        &mut self,
        graph: &Graph,
        alignment: &Alignment,
        inputs: &[Input],
        k: usize,
        lead: u64,
        pass: usize,
        (recorded, jumps): (&impl Fn(usize, u64) -> Recorded, &impl Fn(usize, u64) -> Vec<Jump>),
        fed: Fed,
    ) {
        let own = slot(k, lead);
        let class = own - 2 * k;
        let index = lead.div_ceil(2);
        let values = if lead.is_multiple_of(2) {
            recorded(k, index).after
        } else {
            recorded(k, index).middle
        };
        let kappa = self.kappas[k];
        let outer = self.mu_of(graph, alignment, inputs, (k, class, pass), 0.0);
        let beta = self.beta(kappa, values.1);
        let (mu, point) = match fed {
            Fed::Plain => (outer, values.1 * sin2pi(values.0 + outer)),
            Fed::Kepler(_) => {
                let (offset, sine) = solve(values.0 + outer, beta);
                (
                    self.mu_of(graph, alignment, inputs, (k, class, pass), offset),
                    values.1 * sine,
                )
            }
            Fed::Read((mu, point)) => {
                // The value at the instant is the stage's output there, of the
                // solved phase θ + μ.
                assert!(same(point, values.1 * sin2pi(values.0 + mu)), "operator {k}");
                (mu, point)
            }
        };
        let kepler = matches!(fed, Fed::Kepler(_));
        // A self-loop that nothing else modulates takes §9.5's form at its
        // instant where an operator takes its value, at the frequency that the
        // voice recorded there, and at its kernel's stamp where one takes its
        // average (§10.8).
        let banded = kepler && graph.edges_to(k).iter().all(|edge| edge.from == k);
        let point = match self.band {
            Some(band) if banded && Self::taken_as(alignment, k, false) => {
                let nu = if lead.is_multiple_of(2) {
                    recorded(k, index).frequency
                } else {
                    recorded(k, index).middle_frequency
                };
                let form = band_limited(
                    point,
                    values.0 + outer,
                    values.1,
                    beta,
                    nu,
                    0,
                    &band,
                    table(),
                    &mut self.room,
                );
                self.pointed += usize::from(form.to_bits() != point.to_bits());
                form
            }
            _ => point,
        };
        let restart = core::mem::replace(&mut self.restart[own], false);
        let last = self.mu[own];
        let (beta_last, kappa_last) = (self.beta[own], self.kappa[own]);
        let increment = |step: f64| step + (mu - last);
        let (averaged, x) = if lead.is_multiple_of(2) {
            let now = recorded(k, lead / 2);
            let x = reduced(now.after.0 + mu);
            let (start, delta) = if restart {
                (x, 0.0)
            } else {
                (self.start[own], increment(now.step))
            };
            // A delay-free self-loop's side: Θ at the sample's end before its
            // events, solved anew where θ, g or κ jump there, and β at its end.
            let (delta, end) = if !kepler || restart {
                (delta, None)
            } else if now.before.0.to_bits() == now.after.0.to_bits()
                && now.before.1.to_bits() == now.after.1.to_bits()
                && kappa_last.to_bits() == kappa.to_bits()
            {
                (delta, Some(beta))
            } else {
                let end = self.beta(kappa_last, now.before.1);
                let (offset, _) = solve(now.before.0 + outer, end);
                let mu = self.mu_of(graph, alignment, inputs, (k, class, pass), offset);
                (now.step + (mu - last), Some(end))
            };
            let mean = end.map(|end| f64::midpoint(beta_last, end));
            let side = mean.map_or_else(
                || adaa::side(0.5_f64.mul_add(delta, start), delta),
                |mean| adaa::kepler_side(0.5_f64.mul_add(delta, start), delta, mean),
            );
            // A sample whose gain jumps inside it, in parts, each part's gain
            // at its instant nearest the kernel's centre from its own side
            // (MATH §10.9), a self-loop's in Θ; not a restarted kernel's.
            let parted = if restart { Vec::new() } else { jumps(k, lead / 2) };
            self.parted += usize::from(!parted.is_empty() && end.is_none());
            self.looped += usize::from(!parted.is_empty() && end.is_some());
            self.modulated +=
                usize::from(!parted.is_empty() && end.is_some() && graph.edges_to(k).iter().any(|edge| edge.from != k));
            let parts = match end {
                Some(end) => self.kepler_parts_of(
                    &Window {
                        start,
                        bounds: [(0.0, 0.0), (1.0, now.step)],
                        increment: delta,
                        betas: (beta_last, end),
                        mu: last,
                        outer: (self.outer[own], outer - self.outer[own]),
                        kappa: kappa_last,
                    },
                    &parted,
                ),
                None => parts_of(start, [(0.0, 0.0), (1.0, now.step)], mu - last, &parted),
            };
            let averaged = if self.kernel.order == 2 {
                // The tent's two sides, each times the gain at the centre
                // from its own side.
                let centre = recorded(k, lead / 2 - 1);
                let earlier = if restart { side } else { self.side[own] };
                let split = self.split[own] && !restart;
                self.side[own] = side;
                let (before, after) = (centre.before.1, centre.after.1);
                self.restarted += usize::from(restart && self.split[own]);
                self.centred += usize::from(split && !parted.is_empty() && before.to_bits() != after.to_bits());
                let averaged = if parted.is_empty() && !split {
                    if before.to_bits() == after.to_bits() {
                        after * adaa::tent(side, earlier)
                    } else {
                        before * 0.5_f64.mul_add(earlier.0, -earlier.1 / TAU)
                            + after * 0.5_f64.mul_add(side.0, side.1 / TAU)
                    }
                } else {
                    // The earlier sample's parts as it left them, its last
                    // times the gain before the centre's events; the later's,
                    // its first times the gain after them and each other times
                    // the gain after the jump that starts it.
                    let early = if split {
                        self.partial[own] + before * self.ending[own]
                    } else {
                        before * 0.5_f64.mul_add(earlier.0, -earlier.1 / TAU)
                    };
                    let late = if parted.is_empty() {
                        after * 0.5_f64.mul_add(side.0, side.1 / TAU)
                    } else {
                        parts.iter().enumerate().fold(0.0, |sum, (index, &part)| {
                            let gain = if index == 0 { after } else { parted[index - 1].after };
                            sum + gain * integral(part, 1)
                        })
                    };
                    early + late
                };
                self.split[own] = !parted.is_empty();
                if !parted.is_empty() {
                    self.partial[own] = parts
                        .iter()
                        .zip(&parted)
                        .fold(0.0, |sum, (&part, jump)| sum + jump.before * integral(part, 2));
                    self.ending[own] = integral(parts[parted.len()], 2);
                }
                averaged
            } else if parted.is_empty() {
                // The sample's box times the gain at its middle, a self-loop's
                // in Θ.
                match mean {
                    Some(mean) => now.middle.1 * adaa::kepler_side(0.5_f64.mul_add(delta, start), delta, mean).0,
                    None => now.middle.1 * adaa::first_order(start, delta),
                }
            } else {
                // The box's parts, each times the gain at its instant nearest
                // the sample's middle.
                parts.iter().enumerate().fold(0.0, |sum, (index, &part)| {
                    let (from, to, _, _, _) = part;
                    let gain = if to <= 0.5 {
                        parted[index].before
                    } else if from >= 0.5 {
                        parted[index - 1].after
                    } else {
                        now.middle.1
                    };
                    sum + gain * integral(part, 0)
                })
            };
            (averaged, x)
        } else {
            let (now, previous) = (recorded(k, index), recorded(k, index - 1));
            let x = reduced(now.middle.0 + mu);
            let (before, after) = (previous.before, previous.after);
            let averaged = if restart {
                let value = sin2pi(x);
                if before.1.to_bits() == after.1.to_bits() {
                    after.1 * value
                } else {
                    0.5 * before.1 * value + 0.5 * after.1 * value
                }
            } else {
                let start = self.start[own];
                let second = previous.step - previous.first;
                let jumped = before.0.to_bits() != after.0.to_bits() || before.1.to_bits() != after.1.to_bits();
                // The jumps inside the box, after the middle of the sample
                // before and before the middle of its own.
                let (early, late): (Vec<Jump>, Vec<Jump>) = (
                    jumps(k, index - 1).into_iter().filter(|jump| jump.at > 0.5).collect(),
                    jumps(k, index).into_iter().filter(|jump| jump.at < 0.5).collect(),
                );
                let jumping = !early.is_empty() || !late.is_empty();
                // A jump at the box's end, the middle of its own sample.
                let ending = jumps(k, index)
                    .into_iter()
                    .find(|jump| jump.at.to_bits() == 0.5_f64.to_bits());
                let parted = !kepler && jumping;
                self.parted += usize::from(parted);
                self.centred += usize::from(parted && before.1.to_bits() != after.1.to_bits());
                self.looped += usize::from(kepler && jumping);
                self.modulated += usize::from(kepler && jumping && graph.edges_to(k).iter().any(|edge| edge.from != k));
                if kepler && !jumped && kappa_last.to_bits() == kappa.to_bits() && !jumping && ending.is_none() {
                    // One box in Θ, β the mean at its ends.
                    let delta = increment(second + now.first);
                    let mean = f64::midpoint(beta_last, beta);
                    after.1 * adaa::kepler_side(0.5_f64.mul_add(delta, start), delta, mean).0
                } else if kepler {
                    // Two halves in Θ, Θ at the sample's instant solved on
                    // either side of its jump, μ's other terms linear.
                    let middle = f64::midpoint(self.outer[own], outer);
                    let early_beta = self.beta(kappa_last, before.1);
                    let late_beta = self.beta(kappa, after.1);
                    let early_mu = middle + solve(before.0 + middle, early_beta).0;
                    let late_mu = middle + solve(after.0 + middle, late_beta).0;
                    // Θ at the box's end on its own side: where the gain jumps
                    // there, solved anew with β before the jump.
                    let (end_mu, end_beta) = ending.map_or((mu, beta), |jump| {
                        let end = self.beta(kappa, jump.before);
                        (outer + solve(now.middle.0 + outer, end).0, end)
                    });
                    let early_increment = second + (early_mu - last);
                    let late_increment = now.first + (end_mu - late_mu);
                    let joined = reduced(after.0 + late_mu);
                    if jumping {
                        // Each half's parts in Θ, each times the gain at its
                        // instant nearest the sample's instant between the
                        // halves from its own side.
                        let a = Window {
                            start,
                            bounds: [(0.5, previous.first), (1.0, previous.step)],
                            increment: early_increment,
                            betas: (beta_last, early_beta),
                            mu: last,
                            outer: (self.outer[own], 2.0 * (middle - self.outer[own])),
                            kappa: kappa_last,
                        };
                        let a = self
                            .kepler_parts_of(&a, &early)
                            .iter()
                            .enumerate()
                            .fold(0.0, |sum, (index, &part)| {
                                let gain = early.get(index).map_or(before.1, |jump| jump.before);
                                sum + gain * integral(part, 0)
                            });
                        let b = Window {
                            start: joined,
                            bounds: [(0.0, 0.0), (0.5, now.first)],
                            increment: late_increment,
                            betas: (late_beta, end_beta),
                            mu: late_mu,
                            outer: (middle, 2.0 * (outer - middle)),
                            kappa,
                        };
                        let b = self
                            .kepler_parts_of(&b, &late)
                            .iter()
                            .enumerate()
                            .fold(0.0, |sum, (index, &part)| {
                                let gain = if index == 0 { after.1 } else { late[index - 1].after };
                                sum + gain * integral(part, 0)
                            });
                        a + b
                    } else {
                        let a = adaa::kepler_side(
                            0.5_f64.mul_add(early_increment, start),
                            early_increment,
                            f64::midpoint(beta_last, early_beta),
                        );
                        let b = adaa::kepler_side(
                            0.5_f64.mul_add(late_increment, joined),
                            late_increment,
                            f64::midpoint(late_beta, end_beta),
                        );
                        before.1 * (0.5 * a.0) + after.1 * (0.5 * b.0)
                    }
                } else if parted {
                    // The halves' parts, each times the gain at its instant
                    // nearest the sample's instant between the halves from its
                    // own side.
                    let middle = f64::midpoint(last, mu);
                    let joined = reduced(after.0 + middle);
                    let window = [(0.5, previous.first), (1.0, previous.step)];
                    let a = parts_of(start, window, 2.0 * (middle - last), &early)
                        .iter()
                        .enumerate()
                        .fold(0.0, |sum, (index, &part)| {
                            let gain = early.get(index).map_or(before.1, |jump| jump.before);
                            sum + gain * integral(part, 0)
                        });
                    let b = parts_of(joined, [(0.0, 0.0), (0.5, now.first)], 2.0 * (mu - middle), &late)
                        .iter()
                        .enumerate()
                        .fold(0.0, |sum, (index, &part)| {
                            let gain = if index == 0 { after.1 } else { late[index - 1].after };
                            sum + gain * integral(part, 0)
                        });
                    a + b
                } else if jumped {
                    // The box's two halves, on either side of the sample's
                    // instant, μ linear between the instants.
                    let middle = f64::midpoint(last, mu);
                    let early = second + (middle - last);
                    let late = now.first + (mu - middle);
                    let joined = reduced(after.0 + middle);
                    let a = adaa::part(0.5_f64.mul_add(early, start), early, 0.5, 1.0, 0.0);
                    let b = adaa::part(0.5_f64.mul_add(late, joined), late, 0.5, 1.0, 0.0);
                    before.1 * a + after.1 * b
                } else {
                    after.1 * adaa::first_order(start, increment(second + now.first))
                }
            };
            (averaged, x)
        };
        // The stamp: under ADAA-2 the centre, the last evaluation's instant,
        // where nothing jumped there; under ADAA-1 at a whole sample's instant
        // the sample's middle; and at a half sample's the instant between the
        // box's ends, where nothing jumps there; nowhere where the kernel
        // restarts.
        let stamp = if self.kernel.order == 2 {
            self.steady[own].then(|| {
                let centre = recorded(k, lead / 2 - 1);
                (centre.after, centre.frequency)
            })
        } else if lead.is_multiple_of(2) {
            let now = recorded(k, lead / 2);
            Some((now.middle, now.middle_frequency))
        } else {
            let between = recorded(k, index - 1);
            let still = between.before.0.to_bits() == between.after.0.to_bits()
                && between.before.1.to_bits() == between.after.1.to_bits()
                && kappa_last.to_bits() == kappa.to_bits();
            still.then_some((between.after, between.frequency))
        };
        // A jump of the gain inside a sample of the support, where the
        // averaged point form stands for the band-limited one: under ADAA-2 in
        // either of the tent's samples, under ADAA-1 in the box's sample or in
        // either of its halves.
        let inside = if self.kernel.order == 2 {
            !jumps(k, lead / 2 - 1).is_empty() || !jumps(k, lead / 2).is_empty()
        } else if lead.is_multiple_of(2) {
            !jumps(k, lead / 2).is_empty()
        } else {
            jumps(k, index - 1).iter().any(|jump| jump.at > 0.5) || jumps(k, index).iter().any(|jump| jump.at < 0.5)
        };
        let applies = banded && !restart && Self::taken_as(alignment, k, true);
        self.gave += usize::from(applies && inside && self.band.is_some() && stamp.is_some());
        let averaged = match (self.band, stamp) {
            (Some(band), Some(((phase, gain), nu))) if applies && !inside => {
                let beta = self.beta(kappa_last, gain);
                let order = self.kernel.order;
                let form = band_limited(averaged, phase, gain, beta, nu, order, &band, table(), &mut self.room);
                self.banded += usize::from(form.to_bits() != averaged.to_bits());
                form
            }
            _ => averaged,
        };
        if let Fed::Kepler((given, value)) = fed {
            // The memory gives μ with the edge's term and the value that the
            // operators that take it take, §9.5's form only where one does.
            assert!(same(given, mu), "operator {k}: μ");
            assert!(same(value, point), "operator {k}: {value} against {point}");
        }
        self.outputs[k] = averaged;
        self.points[own] = point;
        // A self-loop's operator keeps its β, κ and μ without its edge's term,
        // and whether nothing jumped at its instant, a whole sample's.
        if kappa != 0.0 && graph.edges_to(k).iter().any(|edge| edge.from == k) {
            let now = recorded(k, index);
            self.steady[own] = !restart
                && lead.is_multiple_of(2)
                && now.before.0.to_bits() == now.after.0.to_bits()
                && now.before.1.to_bits() == now.after.1.to_bits()
                && self.kappa[own].to_bits() == kappa.to_bits();
            self.beta[own] = beta;
            self.kappa[own] = kappa;
            self.outer[own] = outer;
        }
        // A restart holds x still before it: the outputs taken of it from
        // samples before are its first.
        let held = if restart { self.depth } else { 1 };
        for sample in (0..held).filter_map(|j| pass.checked_sub(j)) {
            self.history[sample][own] = (averaged, point);
        }
        self.start[own] = x;
        self.mu[own] = mu;
    }
}

/// How a component gives its operators their μ's feedback term (MATH
/// §10.8): none at κ = 0, a self-loop's delay-free solution's Θ − Φ, or the
/// solved phase's μ and the value at the instant that the voice's memory
/// gives for the other stages.
#[derive(Debug, Clone, Copy)]
enum Fed {
    /// κ = 0.
    Plain,
    /// A self-loop's delay-free solution, with the μ and the value at its
    /// instant that the voice's memory gives, which the reference checks.
    Kepler((f64, f64)),
    /// μ and the value that the voice's memory gives.
    Read((f64, f64)),
}

/// The operators of a component, ascending.
fn found_operators(graph: &Graph, component_of: &[usize], component: usize) -> Vec<usize> {
    (0..graph.operators())
        .filter(|&k| component_of[k] == component)
        .collect()
}

/// Whether two evaluations of one graph from the same recorded values give one output,
/// within their roundings: some u for each operator, which a loop at the clamp takes up
/// by at most 10³ and the operators after it by 4π each at gains of up to 2, some 10⁶
/// times in all.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-8
}

/// Whether two readings of an operator's phase and gain are of one instant.
fn there(a: (f64, f64), b: (f64, f64)) -> bool {
    on_circle(a.0, b.0) <= 1e-13 && near(a.1, b.1, 64.0)
}

/// The settings of the scenario under a scope of the graph: the end level at
/// −40 dB, so that voices end soon, and `param.level_glide_s` 0, so that a
/// switch moves its gain at once.
fn scenario(scope: u8) -> [(&'static str, Value); 3] {
    [
        ("graph.algorithm_scope", Value::Choice(scope)),
        ("eg.end_db", Value::Number(-40.0)),
        ("param.level_glide_s", Value::Number(0.0)),
    ]
}

/// One voice under a kernel and a scope of the graph against the reference,
/// its part changing between the patches of two rigs, the second's OP2 to OP6
/// switched off: a key-on at 0, a change to the second at 100, so that gains
/// jump there while the voice sounds, the key pressed again at 200 with OSC
/// KEY SYNC, a change back at 300, the key-off at 350, the end and a new voice
/// 40 samples after it, the voice idle between them, the reference under a
/// feedback model by its index in `feedback.model`, the rigs' own; the number of
/// evaluations at which an output was above 10⁻³.
fn mirrored(kernel: Kernel, rigs: &[Rig; 2], (scope, model): (u8, u8), label: &str) -> usize {
    mirror(kernel, rigs, (scope, model), label).heard
}

/// What a mirrored scenario saw.
struct Seen {
    /// The evaluations at which an output was above 10⁻³.
    heard: usize,
    /// The averages that the band-limited form changed.
    banded: usize,
    /// The values at an instant that it changed.
    pointed: usize,
    /// The samples that the reference split at jumps of a gain.
    parted: usize,
    /// The kernels split about a jump at their centre.
    centred: usize,
    /// The kernels restarted after a split sample.
    restarted: usize,
    /// A delay-free self-loop's samples split in Θ.
    looped: usize,
    /// Those of a self-loop that another operator modulates.
    modulated: usize,
    /// The averages that the band-limited form left to the averaged point
    /// form at a jump inside a sample.
    gave: usize,
}

/// [`mirrored`]'s scenario, and what it saw: the reference takes the
/// band-limited form where the rigs take the series' table.
fn mirror(kernel: Kernel, rigs: &[Rig; 2], (scope, model): (u8, u8), label: &str) -> Seen {
    // The scope's index: 0 is the patch's (MATH §17).
    let patch_scope = scope == 0;
    let lag = lag(kernel);
    let mut voice = rigs[0].voice(lag + 1);
    let mut reference = Reference::new(kernel, model);
    if rigs[0].series.is_some() {
        reference = reference.with_series(rigs[0].configuration.feedback.band);
    }
    let (mut part, mut held, mut end, mut heard) = (0, 0, None, 0);
    // The instants at which a record gives the voice a graph, and which.
    let mut given: Vec<(u64, usize)> = Vec::new();
    for n in 0..900_u64 {
        let at = Instant::at(n);
        let context = rigs[part].context();
        if n > 0 {
            voice.advance(Instant::at(n - 1), &context);
        }
        if end.is_none() && n > 350 && voice.ended(at, &context) {
            end = Some(n);
            voice.end(at);
        }
        let fresh = n == 0 || end.is_some_and(|end| n == end + 40);
        match n {
            100 | 300 => {
                let to = 1 - part;
                voice.change(at, &rigs[part].context(), &rigs[to].context());
                part = to;
                if patch_scope {
                    given.push((n, part));
                    held = part;
                }
            }
            200 => voice.key_on(at, note(64.0), Portamento::Still, 1, &context),
            350 => voice.key_off(at, &context),
            _ if fresh => voice.key_on(at, note(64.0), Portamento::Still, n, &context),
            _ => {}
        }
        // A key-on gives the voice its part's graph under the voice's scope,
        // and a new voice under the patch's.
        if (n == 200 && !patch_scope) || fresh {
            if n == 0 || held != part {
                given.push((n, part));
            }
            held = part;
        }
        let context = rigs[part].context();
        voice.record(at, &context);
        let Some(out) = n.checked_sub(lag) else {
            continue;
        };
        if let Some(&(_, index)) = given.iter().find(|&&(instant, _)| instant == out) {
            reference.take(&rigs[index]);
        }
        let output = voice.evaluate(Instant::at(out), &context);
        let averaged = reference.evaluate(&voice, out);
        // From its end until its next note the voice gives 0, whatever its
        // kernels still hold of the samples before its end, as a voice taken
        // by another part gives 0 from its fade's end (MATH §13.3): those
        // samples hold jumps of its gains only where an end comes soon after
        // an edge of the LFO's wave.
        let expected = if end.is_some_and(|end| (end..end + 40).contains(&out)) {
            0.0
        } else {
            averaged
        };
        let label = format!(
            "{label}, order {}, modulators {}, scope {scope}, sample {out}",
            kernel.order, kernel.modulators
        );
        assert!(same(output, expected), "{label}: {output} against {expected}");
        for (k, (&got, &wanted)) in voice.outputs().iter().zip(&reference.outputs).enumerate() {
            assert!(same(got, wanted), "{label}, operator {k}: {got} against {wanted}");
        }
        heard += usize::from(output.abs() > 1e-3);
    }
    assert!(end.is_some_and(|end| end + 40 < 900), "{label}: an end");
    Seen {
        heard,
        banded: reference.banded,
        pointed: reference.pointed,
        parted: reference.parted,
        centred: reference.centred,
        restarted: reference.restarted,
        looped: reference.looped,
        modulated: reference.modulated,
        gave: reference.gave,
    }
}

/// Each order and `adaa.modulators`.
const KERNELS: [(u8, bool); 4] = [(1, true), (1, false), (2, true), (2, false)];

#[test]
fn every_operator_s_output_is_its_kernel_s_from_what_the_voice_recorded() {
    for (order, modulators) in KERNELS {
        let kernel = Kernel { order, modulators };
        for algorithm in 1..=32 {
            for scope in [0, 1] {
                let changes = scenario(scope);
                let rigs = [
                    Rig::new(&changes, kernel, &mirrored_patch(algorithm, true, 0.0)),
                    Rig::new(&changes, kernel, &mirrored_patch(algorithm % 32 + 1, false, 0.0)),
                ];
                let label = format!("algorithm {algorithm}");
                assert!(mirrored(kernel, &rigs, (scope, 0), &label) > 100, "{label}: heard");
            }
        }
    }
}

#[test]
fn every_feedback_operator_s_output_is_its_kernel_s_from_what_the_voice_recorded() {
    // Feedback at FB 3 and FB 4, its β below the relaxation's onset, where a
    // self-loop's solution is delay-free, through changes of algorithm and of
    // switches under the relaxation and dx7-discrete; and FB 3 changed to FB 6
    // within an algorithm, so that κ jumps where the graph does not change and
    // the relaxation lags at the louder gains, under the relaxation and clamp.
    for (order, modulators) in KERNELS {
        let kernel = Kernel { order, modulators };
        for algorithm in 1..=32 {
            for (model, scopes, next, on, later) in [
                (0, [0, 1].as_slice(), algorithm % 32 + 1, false, 4.0),
                (1, [0, 1].as_slice(), algorithm % 32 + 1, false, 4.0),
                (0, [0].as_slice(), algorithm, true, 6.0),
                (2, [0].as_slice(), algorithm, true, 6.0),
            ] {
                for &scope in scopes {
                    let mut changes = scenario(scope).to_vec();
                    changes.push(("feedback.model", Value::Choice(model)));
                    let rigs = [
                        Rig::new(&changes, kernel, &mirrored_patch(algorithm, true, 3.0)),
                        Rig::new(&changes, kernel, &mirrored_patch(next, on, later)),
                    ];
                    let label = format!("algorithm {algorithm} then {next} at FB {later}, model {model}");
                    assert!(mirrored(kernel, &rigs, (scope, model), &label) > 100, "{label}: heard");
                }
            }
        }
    }
}

/// A patch with its operators at ratios from 4 to 7.
fn brighter(mut patch: Patch) -> Patch {
    for (operator, coarse) in patch.voice.operators.iter_mut().zip([4.0, 5.0, 6.0, 4.0, 7.0, 6.0]) {
        operator.coarse = value(coarse);
    }
    patch
}

#[test]
fn every_self_loop_takes_its_band_limited_form_at_its_kernel_s_stamp() {
    // The series at its defaults and FB 5, where β = 2πκg stays below
    // `feedback.series_beta_max` at every gain of a level on its scale, under
    // the relaxation, whose solution is then delay-free, and clamp: through a
    // change of algorithm with OP2 to OP6 switched off, so that gains jump at
    // the stamps, and of FB 5 to FB 4 within an algorithm, so that κ jumps
    // there, the key pressed again with OSC KEY SYNC, so that the phase jumps
    // while the gain goes on, and an end and a new voice; the operators at
    // ratios from 4 to 7, so that the series' tail beyond the taper's start
    // lies above the alias amplitude at the self-loop's loop gains, near 0.4
    // where the key is pressed again; and, every operator's gain moved by the
    // LFO's square at SPEED 600, an edge some 9 samples apart, past jumps
    // inside samples, where the averaged point form stands for the series. A self-loop takes its
    // value at its instant where `adaa.modulators = false` has an operator
    // take it, and its average where one takes that or the output does (MATH
    // §10.8).
    for (order, modulators) in KERNELS {
        let kernel = Kernel { order, modulators };
        let (mut banded, mut pointed, mut gave) = (0, 0, 0);
        for algorithm in 1..=32 {
            for (model, next, on, later, jumping) in [
                (0, algorithm % 32 + 1, false, 5.0, false),
                (2, algorithm % 32 + 1, false, 5.0, false),
                (0, algorithm, true, 4.0, false),
                (0, algorithm, true, 4.0, true),
            ] {
                let mut changes = scenario(0).to_vec();
                changes.extend([("feedback.model", Value::Choice(model)), SERIES]);
                let patch = |algorithm, on, feedback| {
                    brighter(if jumping {
                        jumping_patch(algorithm, on, 600.0, feedback)
                    } else {
                        mirrored_patch(algorithm, on, feedback)
                    })
                };
                let rigs = [
                    Rig::new(&changes, kernel, &patch(algorithm, true, 5.0)),
                    Rig::new(&changes, kernel, &patch(next, on, later)),
                ];
                let label = format!(
                    "algorithm {algorithm} then {next} at FB {later}, model {model}, the series, jumping {jumping}"
                );
                let seen = mirror(kernel, &rigs, (0, model), &label);
                assert!(seen.heard > 100, "{label}: heard");
                banded += seen.banded;
                pointed += seen.pointed;
                gave += seen.gave;
            }
        }
        // The form changes averages wherever the self-loop's average is taken,
        // under `adaa.modulators = false` the carriers' alone, and values at an
        // instant only where an operator takes the value.
        println!(
            "order {order}, modulators {modulators}: {banded} averages and {pointed} values banded, {gave} left to \
             the averaged point form at a jump inside a sample"
        );
        assert!(
            gave > 50,
            "order {order}, modulators {modulators}: {gave} averages left at a jump"
        );
        assert!(
            banded > 500,
            "order {order}, modulators {modulators}: {banded} averages banded"
        );
        assert_eq!(pointed > 1000, !modulators, "order {order}: {pointed} values banded");
    }
}

/// [`mirrored_patch`] at a feedback with every operator's amplitude moved by
/// the LFO's square at AMD 99 and sensitivity 3, the LFO past its scale at a
/// speed, so that their gains jump inside samples (MATH §10.9); with OP2 to
/// OP6 switched off, OP1 at OL 90, so that its gain also jumps at a change
/// while the voice sounds.
fn jumping_patch(algorithm: u8, on: bool, speed: f64, feedback: f64) -> Patch {
    let mut patch = mirrored_patch(algorithm, on, feedback);
    if !on {
        patch.voice.operators[0].output_level = value(90.0);
    }
    patch.voice.lfo.amplitude_depth = value(99.0);
    patch.voice.lfo.speed = value(speed);
    patch.voice.lfo.wave = Wave::Square;
    for operator in &mut patch.voice.operators {
        operator.amplitude_sensitivity = value(3.0);
    }
    patch
}

#[test]
fn every_operator_s_jumps_split_its_kernel_as_the_voice_recorded() {
    // The scenario of every built-in algorithm, both orders and both
    // `adaa.modulators` and both scopes, every gain jumping at the LFO's
    // edges: each operator's kernel split at the jumps inside its samples, at
    // a whole sample's instant and at a half sample's, each part's gain the
    // one at its instant nearest the kernel's centre from its own side, the
    // tent's earlier side as its sample left it (MATH §10.9), every output
    // the reference's. At SPEED
    // 200 an edge comes every 80 samples, at FB 0; at SPEED 1500 most samples
    // hold one, so that OP1's jumps at the changes, its level changing with
    // the patch, and the kernels' restarts meet split samples, at FB 3, so
    // that a self-loop's samples have jumps too, which split them in Θ.
    for (order, modulators) in KERNELS {
        let kernel = Kernel { order, modulators };
        for (speed, feedback) in [(200.0, 0.0), (1500.0, 3.0)] {
            let mut seen = [0; 4];
            for algorithm in 1..=32 {
                for scope in [0, 1] {
                    let changes = scenario(scope);
                    let rigs = [
                        Rig::new(&changes, kernel, &jumping_patch(algorithm, true, speed, feedback)),
                        Rig::new(
                            &changes,
                            kernel,
                            &jumping_patch(algorithm % 32 + 1, false, speed, feedback),
                        ),
                    ];
                    let label = format!("algorithm {algorithm}, its gains jumping at SPEED {speed}, FB {feedback}");
                    let mirrored = mirror(kernel, &rigs, (scope, 0), &label);
                    assert!(mirrored.heard > 100, "{label}: heard");
                    for (sum, count) in
                        seen.iter_mut()
                            .zip([mirrored.parted, mirrored.centred, mirrored.restarted, mirrored.looped])
                    {
                        *sum += count;
                    }
                }
            }
            let [parted, centred, restarted, looped] = seen;
            println!(
                "order {order}, modulators {modulators}, SPEED {speed}: {parted} samples split, {centred} kernels \
                 split about a jump, {restarted} restarts after a split, {looped} self-loops' samples split in Θ"
            );
            assert!(
                parted > 500,
                "order {order}, modulators {modulators}: {parted} samples split"
            );
            assert_eq!(looped > 0, feedback > 0.0, "{looped} self-loops' samples split in Θ");
            if feedback > 0.0 {
                assert!(centred > 0, "{centred} kernels split about a jump");
                assert!(order == 1 || restarted > 0, "{restarted} restarts after a split");
            }
        }
    }
}

/// The source of the drawn graphs, `SplitMix64`.
struct Random(u64);

impl Random {
    /// The next of its numbers.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A whole number of [0, n).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A graph of six operators, each edge from a higher operator to a lower one
/// there in one case in three and a feedback edge from a lower one to a higher
/// one in one in ten, which closes a loop where a path leads back, a
/// self-loop in one in four, and each operator a carrier in one case in three,
/// one at least.
fn drawn(random: &mut Random) -> Graph {
    let mut edges = Vec::new();
    for from in 0..6 {
        for to in 0..from {
            if random.below(3) == 0 {
                edges.push(Edge {
                    from,
                    to,
                    kind: Kind::Modulation,
                });
            }
        }
        for to in from + 1..6 {
            if random.below(10) == 0 {
                edges.push(Edge {
                    from,
                    to,
                    kind: Kind::Feedback,
                });
            }
        }
        if random.below(4) == 0 {
            edges.push(Edge {
                from,
                to: from,
                kind: Kind::Feedback,
            });
        }
    }
    let mut carriers: Vec<usize> = (0..6).filter(|_| random.below(3) == 0).collect();
    if carriers.is_empty() {
        carriers.push(usize::try_from(random.below(6)).expect("few"));
    }
    Graph::new(6, edges, carriers).expect("a graph")
}

/// A rig whose patch plays a drawn graph, its feedback edges at a κ.
fn drawn_rig(changes: &[(&str, Value)], kernel: Kernel, graph: &Graph, on: bool, kappa: f64) -> Rig {
    graph_rig(changes, kernel, graph, &mirrored_patch(1, on, 0.0), kappa)
}

/// A rig whose patch plays a graph in place of its algorithm's, every
/// feedback edge at a κ.
fn graph_rig(changes: &[(&str, Value)], kernel: Kernel, graph: &Graph, patch: &Patch, kappa: f64) -> Rig {
    let mut rig = Rig::new(changes, kernel, patch);
    let found = components(graph);
    let feedback: Vec<FeedbackEdge> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == Kind::Feedback)
        .map(|edge| FeedbackEdge {
            from: edge.from,
            to: edge.to,
            kappa,
        })
        .collect();
    rig.patch.plan = Plan::aligned(graph, &found, &feedback, kernel, 6);
    rig.graph = graph.clone();
    rig.feedback = feedback;
    rig
}

#[test]
fn drawn_graphs_evaluate_their_operators_at_their_instants() {
    // Drawn graphs of six operators have operators that modulate two of
    // different stamps, carriers that modulate and outputs taken samples
    // after they were given (MATH §10.5): each component evaluated at the
    // instants of its alignment, at two under ADAA-1, against the reference,
    // their feedback edges at κ 0, and at κ 2⁻⁵ under the relaxation, where a
    // self-loop's solution is delay-free and stages take outputs from outside
    // them, and under dx7-discrete.
    let mut random = Random(0x6b65_726e_656c_7321);
    let (mut twice, mut back, mut heard, mut runs) = (0, 0, 0, 0);
    for _ in 0..16 {
        let graphs = [drawn(&mut random), drawn(&mut random)];
        for (order, modulators) in KERNELS {
            let kernel = Kernel { order, modulators };
            for graph in &graphs {
                let alignment = Alignment::new(graph, &components(graph), kernel, need(6, kernel).expect("a need"))
                    .expect("aligned");
                let evaluated: Vec<usize> = alignment.evaluations().iter().map(|e| e.component).collect();
                twice += usize::from(evaluated.windows(2).any(|pair| pair[0] == pair[1]));
                back += usize::from(alignment.back() > 0);
            }
            for (kappa, model, scopes) in [
                (0.0, 0, [0, 1].as_slice()),
                (0.031_25, 0, [0, 1].as_slice()),
                (0.031_25, 1, [0].as_slice()),
            ] {
                for &scope in scopes {
                    let mut changes = scenario(scope).to_vec();
                    changes.push(("feedback.model", Value::Choice(model)));
                    let rigs = [
                        drawn_rig(&changes, kernel, &graphs[0], true, kappa),
                        drawn_rig(&changes, kernel, &graphs[1], false, kappa),
                    ];
                    let label = format!("κ {kappa}, model {model}, {graphs:?}");
                    heard += usize::from(mirrored(kernel, &rigs, (scope, model), &label) > 0);
                    runs += 1;
                }
            }
        }
    }
    println!("{twice} graphs evaluating a component twice, {back} taking outputs back, {heard} of {runs} runs heard");
    // A drawn pair whose carriers lie on loops that no model solves gives
    // nothing.
    assert!(2 * heard > runs, "{heard} of {runs} runs heard");
    assert!(
        twice > 4 && back > 4,
        "{twice} graphs evaluated twice, {back} taking outputs back"
    );
}

#[test]
fn drawn_graphs_split_their_self_loops_at_the_jumps_of_their_gains() {
    // Drawn graphs at κ 2⁻⁵ under the relaxation, every operator's gain
    // moved by the LFO's square at SPEED 1500, so that most samples hold a
    // jump: their self-loops' samples split in Θ against the reference, those
    // that other operators modulate among them, μ's other terms taken
    // linearly over each window (MATH §10.9).
    let mut random = Random(0x6c6f_6f70_6564_2121);
    let (mut looped, mut modulated) = (0, 0);
    for _ in 0..8 {
        let graphs = [drawn(&mut random), drawn(&mut random)];
        for (order, modulators) in KERNELS {
            let kernel = Kernel { order, modulators };
            let changes = scenario(0);
            let rigs = [
                graph_rig(
                    &changes,
                    kernel,
                    &graphs[0],
                    &jumping_patch(1, true, 1500.0, 0.0),
                    0.031_25,
                ),
                graph_rig(
                    &changes,
                    kernel,
                    &graphs[1],
                    &jumping_patch(1, false, 1500.0, 0.0),
                    0.031_25,
                ),
            ];
            let label = format!("jumping, {graphs:?}");
            let seen = mirror(kernel, &rigs, (0, 0), &label);
            looped += seen.looped;
            modulated += seen.modulated;
        }
    }
    println!("{looped} self-loops' samples split in Θ, {modulated} of a self-loop that another operator modulates");
    assert!(modulated > 100, "{modulated} modulated self-loops' samples split");
}

#[test]
fn a_modulator_that_outlives_its_carrier_is_taken_back_as_its_graph_says() {
    // OP3 modulates OP1 and OP2, and OP2 modulates OP1, the carrier: under
    // ADAA-2 with the modulators averaged OP3 is evaluated at OP2's instant,
    // and its output to OP1 is taken a sample after it was given (MATH §10.5).
    // OP3 releases slowly, so that it still sounds where OP1 ends and the
    // voice with it, which is then idle until its new note: every output is
    // the reference's. An output taken back is stamped at its taker's instant
    // and was given at a later one, so that none given while the voice is
    // idle is taken with a gain above 0.
    let edges = [(1, 0), (2, 0), (2, 1)].map(|(from, to)| Edge {
        from,
        to,
        kind: Kind::Modulation,
    });
    let graph = Graph::new(6, edges, [0]).expect("a graph");
    for (order, modulators) in KERNELS {
        let kernel = Kernel { order, modulators };
        for scope in [0, 1] {
            let changes = scenario(scope);
            let patches = [true, false].map(|on| {
                let mut patch = mirrored_patch(1, on, 0.0);
                patch.voice.operators[2].envelope.rates[3] = value(30.0);
                patch
            });
            let rigs = patches.map(|patch| graph_rig(&changes, kernel, &graph, &patch, 0.0));
            assert!(mirrored(kernel, &rigs, (scope, 0), "OP3 slow") > 100);
        }
    }
}

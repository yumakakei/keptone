// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! One voice (docs/MATH.md §1, §13) against the laws that it composes, each

//! The kernels of docs/MATH.md §10 in a voice, at orders 1 and 2, through the
//! configuration's kernel, which the tests set after the configuration is
//! built, the engine taking none until the feedback stages' kernels come: a
//! steady carrier's output is its value at the output's instant times sincʳ of
//! its frequency over the engine's rate, a modulator's average is stamped at
//! the instant of the operator that it modulates (§10.5), and a key-on's
//! average takes the gain before it, 0 for a new voice, on its side and the
//! gain that it starts on the other (§10.9), each within a bound from rounding
//! analysis; what the voice records is its values at each instant; and for
//! every built-in algorithm, both orders and both `adaa.modulators`, through a
//! key-on, a key pressed again, two changes of algorithm, a key-off, an end and
//! a new voice, under both scopes of the graph, each operator's output is the
//! one that §10.1–§10.5, §10.8 at κ = 0 and §10.9 at the samples' instants give
//! from what the voice recorded, each operator's instant found here from the
//! graph, bit for bit.

use keptone_engine::compile::CompiledPatch;
use keptone_engine::configuration::Configuration;
use keptone_engine::control::Limited;
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::Recorded;
use keptone_engine::lfo::Lfo;
use keptone_engine::pieces::Portamento;
use keptone_engine::pitch::TwelveTet;
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::voice::{Context, Note, Voice};
use keptone_math::{adaa, sin2pi, sinc};
use keptone_model::function::Function;
use keptone_model::graph::{Graph, Kind};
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

/// Settings that the configuration takes, changed as given.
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

/// A part of a patch under a kernel, its LFO from sample 0 on.
struct Rig {
    configuration: Configuration,
    tuning: TwelveTet,
    lfo: Lfo,
    patch: CompiledPatch,
    streams: Streams,
}

impl Rig {
    /// A part of a patch in settings changed so, under a kernel.
    fn new(changes: &[(&str, Value)], kernel: Kernel, patch: &Patch) -> Self {
        let mut configuration = Configuration::new(&settings(changes), RATE).expect("a configuration");
        configuration.kernel = kernel;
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

    /// A voice of six operators from sample 0 on, with the records of so many
    /// samples.
    fn voice(&self, depth: u64) -> Voice {
        Voice::new(
            6,
            self.configuration.max_pieces,
            0,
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
    // phase's two-sums keep within 2⁻⁵³ of the sum of the increments.
    let kernel = Kernel {
        order: 1,
        modulators: true,
    };
    let rig = Rig::new(&[], kernel, &mirrored_patch(5, true));
    let context = rig.context();
    let mut voice = rig.voice(4);
    let mut previous = [0.0; 6];
    for n in 0..400_u64 {
        let at = Instant::at(n);
        let mut before = [(0.0, 0.0); 6];
        let mut middle = [(0.0, 0.0); 6];
        if n > 0 {
            voice.advance(Instant::at(n - 1), &context);
            voice.within(0.5, &mut middle, &context);
            for (k, slot) in before.iter_mut().enumerate() {
                let probe = voice.probe(k, at, &context).expect("a probe");
                *slot = (probe.phase, probe.gain);
            }
        }
        if n == 0 || n == 200 {
            voice.key_on(at, note(64.0), Portamento::Still, n, &context);
        }
        voice.record(at, &context);
        for k in 0..6 {
            let recorded = voice.recorded(k, at).expect("a record");
            let probe = voice.probe(k, at, &context).expect("a probe");
            assert_eq!(recorded.after, (probe.phase, probe.gain), "sample {n}, operator {k}");
            if n > 0 {
                assert_eq!(recorded.before, before[k], "sample {n}, operator {k}");
                assert_eq!(recorded.middle, middle[k], "sample {n}, operator {k}");
                let around = |turns: f64| turns - turns.round_ties_even();
                let whole = around(before[k].0 - previous[k] - recorded.step);
                let half = around(middle[k].0 - previous[k] - recorded.first);
                assert!(whole.abs() <= 2.0 * f64::EPSILON && half.abs() <= 2.0 * f64::EPSILON);
            }
            previous[k] = probe.phase;
        }
        voice.evaluate(Instant::at(n.saturating_sub(2)), &context);
    }
}

/// A patch of six operators under an algorithm, in the ratio mode at
/// different ratios and levels, the LFO moving their pitch, OSC KEY SYNC on
/// and FB 0, OP2 to OP6 switched on or off.
fn mirrored_patch(algorithm: u8, on: bool) -> Patch {
    let mut patch = Patch::init();
    patch.voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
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
/// its instants found here from its graph, mirrored from §10.1–§10.5, §10.8
/// at κ = 0 and §10.9 at the samples' instants, in the arithmetic that MATH's
/// forms name, which the voice's evaluation also takes.
struct Reference {
    /// The kernel.
    kernel: Kernel,
    /// The graph at the output's instant, none before the first.
    graph: Option<Graph>,
    /// Each operator's component.
    component_of: Vec<usize>,
    /// Each component's operators in their order of evaluation.
    orders: Vec<Vec<usize>>,
    /// Each operator's lead in half samples after the output's instant.
    leads: Vec<u64>,
    /// Each operator's μ at its last evaluation.
    mu: [f64; 6],
    /// Its x there, reduced.
    start: [f64; 6],
    /// The side of the triangular kernel that it took last.
    side: [(f64, f64); 6],
    /// Whether its kernel restarts at its next evaluation.
    restart: [bool; 6],
    /// Its values at its instant.
    points: [f64; 6],
    /// Its averages.
    outputs: [f64; 6],
}

/// x reduced to [−½, ½].
fn reduced(x: f64) -> f64 {
    x - x.round_ties_even()
}

impl Reference {
    /// Before a voice's first graph.
    const fn new(kernel: Kernel) -> Self {
        Self {
            kernel,
            graph: None,
            component_of: Vec::new(),
            orders: Vec::new(),
            leads: Vec::new(),
            mu: [0.0; 6],
            start: [0.0; 6],
            side: [(0.0, 0.0); 6],
            restart: [false; 6],
            points: [0.0; 6],
            outputs: [0.0; 6],
        }
    }

    /// An operator's modulators: each edge's source, whether it is a
    /// feedback edge and whether it lies within the operator's component.
    fn modulators(graph: &Graph, component_of: &[usize], k: usize) -> Vec<(usize, bool, bool)> {
        graph
            .edges_to(k)
            .iter()
            .map(|edge| {
                (
                    edge.from,
                    edge.kind == Kind::Feedback,
                    component_of[edge.from] == component_of[k],
                )
            })
            .collect()
    }

    /// The graph that the record at the output's instant gives: each
    /// operator's component, its order within it, each after its modulators
    /// there but the feedback edge's, and its lead from the output back, a
    /// carrier's r and a modulator's its taker's, r more where the kernel
    /// averages the outputs that modulate (MATH §10.5); the kernels of the
    /// operators whose modulators or leads change restart, but at the
    /// voice's first graph (§10.9).
    fn take(&mut self, graph: &Graph) {
        let found = components(graph);
        let count = graph.operators();
        let mut component_of = vec![0; count];
        for (index, component) in found.iter().enumerate() {
            for &k in component.operators() {
                component_of[k] = index;
            }
        }
        let orders: Vec<Vec<usize>> = found
            .iter()
            .map(|component| {
                let mut left = component.operators().to_vec();
                let mut order = Vec::new();
                while !left.is_empty() {
                    let ready = left
                        .iter()
                        .copied()
                        .filter(|&k| {
                            graph.edges_to(k).iter().all(|edge| {
                                edge.kind == Kind::Feedback
                                    || component_of[edge.from] != component_of[k]
                                    || order.contains(&edge.from)
                            })
                        })
                        .max()
                        .expect("an order");
                    order.push(ready);
                    left.retain(|&k| k != ready);
                }
                order
            })
            .collect();
        let r = u64::from(self.kernel.order);
        let hop = if self.kernel.modulators { r } else { 0 };
        let mut leads: Vec<Option<u64>> = vec![None; count];
        for (index, component) in found.iter().enumerate().rev() {
            let mut lead = None;
            for &k in component.operators() {
                if graph.carriers().contains(&k) {
                    lead = lead.max(Some(r));
                }
                for edge in graph.edges() {
                    if edge.from == k && component_of[edge.to] != index {
                        lead = lead.max(leads[edge.to].map(|taker| taker + hop));
                    }
                }
            }
            for &k in component.operators() {
                leads[k] = lead;
            }
        }
        let leads: Vec<u64> = leads.into_iter().map(|lead| lead.unwrap_or(0)).collect();
        for k in 0..count {
            let moved = self.graph.as_ref().is_some_and(|old| {
                self.leads.get(k) != leads.get(k)
                    || Self::modulators(old, &self.component_of, k) != Self::modulators(graph, &component_of, k)
            });
            self.restart[k] |= moved;
        }
        self.graph = Some(graph.clone());
        self.component_of = component_of;
        self.orders = orders;
        self.leads = leads;
    }

    /// The carriers' sum at the output's instant `at`, each operator's
    /// average and value taken from what the voice recorded.
    fn evaluate(&mut self, voice: &Voice, at: u64) -> f64 {
        let graph = self.graph.clone().expect("a graph");
        let recorded = |k: usize, j: u64| voice.recorded(k, Instant::at(at + j)).unwrap_or_default();
        for order in self.orders.clone() {
            for k in order {
                self.average(&graph, k, &recorded);
            }
        }
        graph
            .carriers()
            .iter()
            .fold(0.0, |sum, &carrier| sum + self.outputs[carrier])
    }

    /// Operator k's average and value (MATH §10.1–§10.4, §10.8 at κ = 0,
    /// §10.9 at the samples' instants).
    fn average(&mut self, graph: &Graph, k: usize, recorded: &impl Fn(usize, u64) -> Recorded) {
        let averaging = self.kernel.order > 0 && self.kernel.modulators;
        let mu = graph.edges_to(k).iter().fold(0.0, |sum, edge| {
            let term = if edge.kind == Kind::Feedback {
                0.0
            } else if self.component_of[edge.from] == self.component_of[k] || !averaging {
                self.points[edge.from]
            } else {
                self.outputs[edge.from]
            };
            sum + term
        });
        let lead = self.leads[k];
        let restart = core::mem::replace(&mut self.restart[k], false);
        let last = self.mu[k];
        let increment = |step: f64| step + (mu - last);
        let (averaged, point, x) = if lead.is_multiple_of(2) {
            let now = recorded(k, lead / 2);
            let turns = now.after.0 + mu;
            let x = reduced(turns);
            let point = now.after.1 * sin2pi(turns);
            let (start, delta) = if restart {
                (x, 0.0)
            } else {
                (self.start[k], increment(now.step))
            };
            let averaged = if self.kernel.order == 2 {
                // The tent's two sides, each times the gain at the centre
                // from its own side.
                let centre = recorded(k, lead / 2 - 1);
                let side = adaa::side(0.5_f64.mul_add(delta, start), delta);
                let earlier = if restart { side } else { self.side[k] };
                self.side[k] = side;
                let (before, after) = (centre.before.1, centre.after.1);
                if before.to_bits() == after.to_bits() {
                    after * adaa::tent(side, earlier)
                } else {
                    before * 0.5_f64.mul_add(earlier.0, -earlier.1 / TAU)
                        + after * 0.5_f64.mul_add(side.0, side.1 / TAU)
                }
            } else {
                // The sample's box times the gain at its middle.
                now.middle.1 * adaa::first_order(start, delta)
            };
            (averaged, point, x)
        } else {
            let index = lead.div_ceil(2);
            let (now, previous) = (recorded(k, index), recorded(k, index - 1));
            let turns = now.middle.0 + mu;
            let x = reduced(turns);
            let point = now.middle.1 * sin2pi(turns);
            let (before, after) = (previous.before, previous.after);
            let averaged = if restart {
                let value = sin2pi(x);
                if before.1.to_bits() == after.1.to_bits() {
                    after.1 * value
                } else {
                    0.5 * before.1 * value + 0.5 * after.1 * value
                }
            } else {
                let start = self.start[k];
                let second = previous.step - previous.first;
                let jumps = before.0.to_bits() != after.0.to_bits() || before.1.to_bits() != after.1.to_bits();
                if jumps {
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
            (averaged, point, x)
        };
        self.outputs[k] = averaged;
        self.points[k] = point;
        self.start[k] = x;
        self.mu[k] = mu;
    }
}

/// Whether two outputs are the same, 0 of either sign alike.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a == 0.0 && b == 0.0)
}

/// One voice under a kernel, an algorithm and a scope of the graph against
/// the reference: a key-on at 0, a change at 100 to the next algorithm with
/// OP2 to OP6 switched off, at `param.level_glide_s` 0, so that their gains
/// jump there while the voice sounds, the key pressed again at 200 with OSC
/// KEY SYNC, a change back at 300, the key-off at 350, the end and a new voice
/// five samples after it; the number of evaluations at which an output was
/// above 10⁻³.
fn mirrored(kernel: Kernel, algorithm: u8, scope: u8) -> usize {
    let changes = [
        ("graph.algorithm_scope", Value::Choice(scope)),
        ("eg.end_db", Value::Number(-40.0)),
        ("param.level_glide_s", Value::Number(0.0)),
    ];
    let next = algorithm % 32 + 1;
    let rigs = [
        Rig::new(&changes, kernel, &mirrored_patch(algorithm, true)),
        Rig::new(&changes, kernel, &mirrored_patch(next, false)),
    ];
    // The scope's index: 0 is the patch's (MATH §17).
    let patch_scope = scope == 0;
    let lag = lag(kernel);
    let mut voice = rigs[0].voice(lag + 1);
    let mut reference = Reference::new(kernel);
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
        let fresh = n == 0 || end.is_some_and(|end| n == end + 5);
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
            reference.take(&rigs[index].patch.graph);
        }
        let output = voice.evaluate(Instant::at(out), &context);
        let expected = reference.evaluate(&voice, out);
        let label = format!(
            "order {}, modulators {}, algorithm {algorithm}, scope {scope}, sample {out}",
            kernel.order, kernel.modulators
        );
        assert!(same(output, expected), "{label}: {output} against {expected}");
        for (k, (&got, &wanted)) in voice.outputs().iter().zip(&reference.outputs).enumerate() {
            assert!(same(got, wanted), "{label}, operator {k}: {got} against {wanted}");
        }
        heard += usize::from(output.abs() > 1e-3);
    }
    assert!(end.is_some_and(|end| end + 5 < 900), "algorithm {algorithm}: an end");
    heard
}

#[test]
fn every_operator_s_output_is_its_kernel_s_from_what_the_voice_recorded() {
    for (order, modulators) in [(1, true), (1, false), (2, true), (2, false)] {
        let kernel = Kernel { order, modulators };
        for algorithm in 1..=32 {
            for scope in [0, 1] {
                assert!(mirrored(kernel, algorithm, scope) > 100, "algorithm {algorithm}: heard");
            }
        }
    }
}

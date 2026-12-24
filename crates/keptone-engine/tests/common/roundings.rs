// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How far apart two renders of one signal may lie, each within the bound of its
//! own roundings of the exact one (docs/MATH.md §0.2, §16), for the suites that ask
//! which notes sound, when, and through what. A note that starts a sample late, that
//! takes another's patch or that keeps a state it should have lost lies far beyond
//! this bound; whether what sounds is right is asked of the suites that hold the
//! engine against exact values, `tests/rate.rs` before all.

use core::f64::consts::TAU;
use core::ops::RangeInclusive;

use keptone_engine::configuration::Configuration;
use keptone_engine::feedback::kappa;
use keptone_engine::graph::components;
use keptone_engine::level::{self, OffsetLaw, Side};
use keptone_engine::pitch;
use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::part::Part;
use keptone_model::voice::{Mode, Operator, Voice as VoiceData};

/// The highest frequency of an operator at a ratio of 1 or in the fixed mode, in
/// hertz: 2¹⁴, above the pitch of key 127 and the fixed mode's 9772 Hz, and above any
/// that the suites' notes reach with their bends and their LFOs.
const HIGHEST_HZ: f64 = 16_384.0;

/// The share of itself within which each increment of a phase lies for a part on the
/// instruments' scales: 512u. The documented errors of the pitch's constant sum to at
/// most 100u of an octave, those of the pitch envelope's level, at most four octaves,
/// to 200u and those of the LFO's pitch, at most an octave, to 30u; ln 2 of their sum,
/// 14.25u of the sample's integral and 5u of the ratio and the rate make less than
/// 300u, and the edges of the LFO's wave that lie inside the samples less than 30u more:
/// each is placed within 5u/s samples, s the LFO's turns a sample, and so moves the
/// phase by three increments of that length at most, and n samples hold 2(ns + 1) of
/// them.
const INCREMENT: f64 = 256.0 * f64::EPSILON;

/// The part of [`INCREMENT`]'s last term that no sample adds, in increments, 30u/s:
/// below 2⁻²⁷ for the slowest LFO of the scales at engine rates up to 128 kHz.
const EDGES: f64 = f64::EPSILON * 33_554_432.0;

/// The share of itself within which a gain lies: 2⁻³⁰. The level's own roundings are
/// some 10⁻¹² of a step (§3.4); a segment that ends inherits them as an error of its
/// end's instant, which the next one's speed takes up, by at most 2¹⁷ for rates that
/// differ by no more than R 10 from R 99, to 10⁻⁷ of a step, and g changes by
/// ln 2/256 of itself a step.
pub const GAIN: f64 = f64::EPSILON * 4_194_304.0;

/// How far apart two readings of one pitch may lie, in octaves: each within the 330u
/// that [`INCREMENT`] counts.
pub const OCTAVES: f64 = 512.0 * f64::EPSILON;

/// [`OCTAVES`] in keys.
pub const KEYS: f64 = 12.0 * OCTAVES;

/// How far apart two readings of one level may lie, in its steps: each as far as moves
/// its gain by [`GAIN`] of itself.
pub const STEPS: f64 = 2.0 * GAIN * 256.0 / core::f64::consts::LN_2;

/// The keys at which a note may take its keyboard scalings, whatever moves them: those
/// of MIDI and five octaves on either side.
pub const ANY_KEY: RangeInclusive<i16> = -60..=187;

/// An operator's largest gain, at an envelope level of 99, a velocity of 127 and the key
/// of its keyboard scaling that gives it most (§3.2, §3.4).
fn peak(operator: &Operator, keys: RangeInclusive<i16>) -> f64 {
    let law = OffsetLaw {
        output_level: operator.output_level.get(),
        break_point: operator.break_point.get(),
        left: Side {
            curve: operator.left_curve,
            depth: operator.left_depth.get(),
        },
        right: Side {
            curve: operator.right_curve,
            depth: operator.right_depth.get(),
        },
        sensitivity: operator.velocity_sensitivity.get(),
        velocity: 127.0,
    };
    let envelope = level::envelope(99.0).expect("a level");
    keys.filter_map(|key| law.at(f64::from(key)))
        .map(|offset| level::gain(level::total(envelope, offset)))
        .fold(0.0, f64::at_least)
}

/// The bound of each operator's phase in turns after so many host samples of a patch.
pub fn turns(voice: &VoiceData, configuration: &Configuration, samples: u64) -> Vec<f64> {
    let factor = configuration.sample_rate / configuration.host_rate;
    let taken = f64::from(u32::try_from(samples).expect("a short render")) * factor;
    let bound = |operator: &Operator| {
        let ratio = match operator.mode {
            Mode::Ratio => pitch::ratio(operator.coarse.get(), operator.fine.get()),
            Mode::Fixed => 1.0,
        };
        let increment = ratio * HIGHEST_HZ / configuration.sample_rate;
        increment * taken.mul_add(INCREMENT, EDGES) + f64::EPSILON
    };
    voice.operators.iter().map(bound).collect()
}

/// What the roundings of a graph's evaluation come to in each of its operators' outputs,
/// from the errors of the operators' phases, in turns, and of their gains, a share of
/// each, at gains up to the operators' peaks.
///
/// An output errs by g(2π(the phase's error and its modulators') + the gain's share), and
/// what a loop feeds back by 1/(1 − B) times what goes once round it, B its loop gain at
/// the peaks, below 1, the sum over its paths; infinitely where that can reach 1.
/// Where the relaxation lags (§9.6), a substep of length
/// 2τa passes the error of Z = (1 + a)Y − ay on by (1 − c)/(1 + c), c = a(1 − s) with s the
/// loop's slope, within ±B: below 1 in magnitude at every a, and for a up to 1, τ from a
/// quarter of a sample on at the defaults, with the same sum 1/(1 − B) in Y. A gain that
/// passes the onset goes through the larger a, which damp less, within a few samples.
pub fn outputs(graph: &Graph, kappa: impl Fn(&Edge) -> f64, (peaks, turns, share): (&[f64], &[f64], f64)) -> Vec<f64> {
    let mut errors = vec![0.0; peaks.len()];
    for component in components(graph) {
        // From the operator that the feedback enters to the one that it leaves.
        let mut order = component.operators().to_vec();
        order.sort_unstable_by(|a, b| b.cmp(a));
        let closes =
            |edge: &&Edge| edge.kind == Kind::Feedback && [edge.from, edge.to].iter().all(|k| order.contains(k));
        let closing: Vec<&Edge> = graph.edges().iter().filter(closes).collect();
        let taken = |k: usize| graph.edges_to(k).iter().filter(|edge| !closing.contains(edge));
        let own = |k: usize, errors: &[f64], fed: f64| {
            let modulators: f64 = taken(k).map(|edge| errors[edge.from]).sum();
            peaks[k] * TAU.mul_add(turns[k] + modulators + fed, share)
        };
        for &k in &order {
            errors[k] = own(k, &errors, 0.0);
        }
        // A loop that two edges close, which has no solution here, gives nothing.
        let [edge] = closing[..] else {
            continue;
        };
        let kappa = kappa(edge).abs();
        let loop_gain = kappa * loop_slope(graph, edge, peaks);
        let fed = if loop_gain < 1.0 {
            kappa * errors[edge.from] / (1.0 - loop_gain)
        } else {
            f64::INFINITY
        };
        for &k in &order {
            errors[k] = own(k, &errors, if k == edge.to { fed } else { 0.0 });
        }
    }
    errors
}

/// The largest slope of the output that a loop feeds back in the phase of the operator
/// that the feedback enters, in turns, over the graph's paths from the one down to the
/// other, each operator at its peak: 1/κ of the loop's gain.
pub fn loop_slope(graph: &Graph, closing: &Edge, peaks: &[f64]) -> f64 {
    let mut slopes = vec![0.0; peaks.len()];
    for k in (closing.from..=closing.to).rev() {
        let paths = if k == closing.to {
            1.0
        } else {
            let modulators = graph.edges_to(k).iter().filter(|edge| edge.kind == Kind::Modulation);
            modulators.map(|edge| slopes[edge.from]).sum()
        };
        slopes[k] = TAU * peaks[k] * paths;
    }
    slopes[closing.from]
}

/// The largest gain that each operator of a voice takes at any key of a range.
fn peaks(voice: &VoiceData, keys: &RangeInclusive<i16>) -> Vec<f64> {
    let operators = voice.operators.iter();
    operators.map(|operator| peak(operator, keys.clone())).collect()
}

/// The κ at which a voice's loop has a loop gain of 1 with its operators at their largest
/// gains at any key.
pub fn whole_loop(voice: &VoiceData) -> f64 {
    let graph = Graph::of_algorithm(voice.algorithm, true);
    let closing = graph.edges().iter().find(|edge| edge.kind == Kind::Feedback);
    1.0 / loop_slope(&graph, closing.expect("a loop"), &peaks(voice, &ANY_KEY))
}

/// The bound of a voice's roundings in its carriers' sum, and in any of its operators'
/// outputs, after so many host samples ([`outputs`]).
fn voice(voice: &VoiceData, configuration: &Configuration, samples: u64, keys: &RangeInclusive<i16>) -> f64 {
    let graph = Graph::of_algorithm(voice.algorithm, true);
    let peaks = peaks(voice, keys);
    let turns = turns(voice, configuration, samples);
    let kappa = |_: &Edge| kappa(voice.feedback.get());
    let errors = outputs(&graph, kappa, (&peaks, &turns, GAIN));
    let carriers: f64 = graph.carriers().iter().map(|&carrier| errors[carrier]).sum();
    errors.into_iter().fold(carriers, f64::at_least)
}

/// How far apart two renders of one signal may lie at each of so many samples, where
/// each part given has a voice that sounds: the sum of the two renders' bounds, each
/// twice its voices', for the residuals that band-limit an output's jumps, which take
/// up to half of a jump's error at a sample (§10.2), and for the output's filters.
pub fn between_renders<'a>(
    parts: impl IntoIterator<Item = &'a Part>,
    configuration: &Configuration,
    samples: u64,
) -> f64 {
    let voices = parts.into_iter().map(|part| &part.patch.voice);
    2.0 * configuration.output_gain.abs() * between_voices(voices, configuration, samples)
}

/// How far apart two voices of one signal may lie, in the output of each and of any of
/// their operators and in what their loops keep, where each patch given has a turn.
pub fn between_voices<'a>(
    patches: impl IntoIterator<Item = &'a VoiceData>,
    configuration: &Configuration,
    samples: u64,
) -> f64 {
    let voices = patches.into_iter();
    voices
        .map(|patch| between_voices_at(patch, configuration, samples, &ANY_KEY))
        .sum()
}

/// How far apart two voices of one patch may lie, as [`between_voices`], whose keyboard
/// scalings take keys of a range.
pub fn between_voices_at(
    patch: &VoiceData,
    configuration: &Configuration,
    samples: u64,
    keys: &RangeInclusive<i16>,
) -> f64 {
    2.0 * voice(patch, configuration, samples, keys)
}

/// Asserts that each sample of one render lies within a bound of the other's, and that
/// the bound is one that tells something: finite, and below a thousandth.
#[track_caller]
pub fn assert_renders(actual: &[f64], expected: &[f64], bound: f64, label: &str) {
    assert!(bound < 1e-3, "{label}: a bound of {bound:e} tells nothing");
    assert_eq!(actual.len(), expected.len(), "{label}");
    for (n, (a, b)) in actual.iter().zip(expected).enumerate() {
        let difference = (a - b).abs();
        assert!(
            difference <= bound,
            "{label}, sample {n}: {a:e} against {b:e}, {difference:e} > {bound:e}"
        );
    }
}

/// Whether two renders lie further apart than a bound at some sample.
pub fn differ(a: &[f64], b: &[f64], bound: f64) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > bound)
}

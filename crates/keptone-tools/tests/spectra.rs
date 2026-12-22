// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Spectra across rates (docs/MATH.md §16.2, and the spectrum of §16's
//! sample-rate row): one note, its events on the grid of 1/300 s, measured by
//! the alias metric (§16.1) at 44.1, 48, 96 and 192 kHz (44.1 and 48 kHz alone
//! in a debug build), and the spectra of its renders and references compared
//! by `keptone_tools::spectra`: every two rates within §16.2's bounds, with the
//! bounds of every quantity's error beside; the window, the bins, the spectra's
//! bounds, the distances and the pairs' bounds those that the module's
//! documentation gives, as the test forms them from the renders; and the
//! comparison refused where a rate is no multiple of 300 Hz, where the renders
//! differ in their channels, and where a sample is not finite.

use std::ffi::OsString;
use std::sync::OnceLock;

use keptone_math::{MinMax, fft};
use keptone_model::syx::{self, Channel};
use keptone_model::voice::{Algorithm, Value as Parameter, Voice};
use keptone_tools::alias::{self, Measured};
use keptone_tools::render::{self, Frames, Source};
use keptone_tools::spectra::{self, Comparison, Error};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The four rates of MATH §16's sample-rate row; in a debug build 44.1 and
/// 48 kHz alone, the pair whose passbands and decimators differ the most, as
/// the references at 128 times 192 kHz take minutes there.
const RATES: &[u32] = if cfg!(debug_assertions) {
    &[44_100, 48_000]
} else {
    &[44_100, 48_000, 96_000, 192_000]
};

/// A count below 2³² as binary64.
fn real(n: usize) -> f64 {
    f64::from(u32::try_from(n).expect("below 2³²"))
}

/// A bright FM note: OP2, at three times OP1's frequency and at OL 90,
/// modulating OP1 on algorithm 1, every envelope released at once.
fn bright() -> Vec<u8> {
    let mut voice = Voice::init();
    for operator in &mut voice.operators {
        operator.envelope.rates[3] = Parameter::new(99.0).expect("a value");
    }
    voice.algorithm = Algorithm::new(1).expect("algorithm 1");
    let modulator = &mut voice.operators[1];
    modulator.output_level = Parameter::new(90.0).expect("a value");
    modulator.coarse = Parameter::new(3.0).expect("a value");
    syx::write_voice(&voice, Channel::new(0).expect("a channel"), syx::Export::default()).0
}

/// The note's alias metric at a rate with the renders that gave it, mono,
/// its key held 50 ms, 15/300 s, the default oversampling and decimators, and
/// `feedback.series_beta_max` at 0 (the voice has no feedback).
fn measured(source: &[u8], rate: u32) -> Measured {
    let rate = rate.to_string();
    let words: Vec<OsString> = [
        "in.syx",
        "--rate",
        rate.as_str(),
        "--hold",
        "0.05",
        "--max-seconds",
        "1",
        "--set",
        "output.channels=mono",
        "--set",
        "feedback.series_beta_max=0",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let options = render::parse_options(&words).expect("options");
    alias::measured(Source::Syx(source), &options).expect("a metric")
}

/// The note measured at every rate of [`RATES`], once for every test.
fn every_rate() -> &'static [Measured] {
    static MEASURED: OnceLock<Vec<Measured>> = OnceLock::new();
    MEASURED.get_or_init(|| {
        let source = bright();
        RATES.iter().map(|&rate| measured(&source, rate)).collect()
    })
}

/// The comparison of measured renders.
fn compared(all: &[Measured]) -> Result<Comparison, Error> {
    let refs: Vec<&Measured> = all.iter().collect();
    spectra::compare(&refs)
}

/// a·conj(b)/|b|², as the alias metric forms it.
fn quotient(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let size = b.0.mul_add(b.0, b.1 * b.1);
    let top = (a.0.mul_add(b.0, -(a.1 * -b.1)), a.0.mul_add(-b.1, a.1 * b.0));
    (top.0 / size, top.1 / size)
}

/// A channel of frames zero-padded to a length, those before the latency at
/// the end (MATH §16.1).
fn placed(frames: &Frames, channel: usize, length: usize) -> Vec<f64> {
    let channels = usize::from(frames.channels);
    let mut padded = vec![0.0; length];
    for (n, &sample) in frames.samples.iter().skip(channel).step_by(channels).enumerate() {
        padded[(n + length - frames.latency) % length] = sample;
    }
    padded
}

/// A spectrum's values at each channel and the bound of their error.
type Mirrored = (Vec<Vec<(f64, f64)>>, f64);

/// A spectrum and the bound of its error as the module's documentation gives
/// them, formed here in the module's order of operations: each bin divided by
/// the response at k/L and by the rate; the bound (E/min hₖ + ‖w·|X̂|‖ +
/// max wₖ·E + 6.9u‖|X̂|/h‖)/f a channel, raised by 2(K + 16)u, summed over the
/// channels.
fn mirrored(frames: &Frames, length: usize, bins: usize) -> Mirrored {
    let (design, rate) = (&frames.design, frames.configuration.host_rate);
    let slope = design.response_slope();
    let responses: Vec<((f64, f64), f64, f64)> = (0..bins)
        .map(|k| {
            let turns = real(k) / real(length);
            let beta = slope.mul_add(1.01 * U * turns, design.response_bound(turns));
            let h = design.response(turns);
            let low = h.0.abs().at_least(h.1.abs());
            assert!(low > beta, "at {turns}: {low} against {beta}");
            (h, low, beta / (low * (low - beta)))
        })
        .collect();
    let least = responses
        .iter()
        .fold(f64::INFINITY, |least, &(_, low, _)| least.at_most(low));
    let most = responses
        .iter()
        .fold(0.0_f64, |most, &(_, _, weight)| most.at_least(weight));
    let mut channels = Vec::new();
    let mut bound = 0.0;
    for channel in 0..usize::from(frames.channels) {
        let transform = fft::real_bins(&placed(frames, channel, length), bins).expect("bins");
        let (mut weighted, mut scaled) = (0.0_f64, 0.0_f64);
        let mut values = Vec::new();
        for (&x, &(h, low, weight)) in transform.values.iter().zip(&responses) {
            let q = quotient(x, h);
            values.push((q.0 / rate, q.1 / rate));
            let magnitude = x.0.abs() + x.1.abs();
            let (by_weight, by_size) = (weight * magnitude, magnitude / low);
            weighted = by_weight.mul_add(by_weight, weighted);
            scaled = by_size.mul_add(by_size, scaled);
        }
        let error = transform.bound;
        let total = (error / least + weighted.sqrt() + most * error + 6.9 * U * scaled.sqrt()) / rate;
        bound += total.mul_add(2.0 * (real(bins) + 16.0) * U, total);
        channels.push(values);
    }
    (channels, bound)
}

/// The 2-norm of a − b over every channel and bin, bin by bin.
fn distance(a: &[Vec<(f64, f64)>], b: &[Vec<(f64, f64)>]) -> f64 {
    let mut sum = 0.0_f64;
    for (x, y) in a.iter().zip(b) {
        for (p, q) in x.iter().zip(y) {
            let d = (p.0 - q.0, p.1 - q.1);
            sum += d.0.mul_add(d.0, d.1 * d.1);
        }
    }
    sum.sqrt()
}

/// Whether two numbers agree within 8u of the larger.
fn agree(got: f64, expected: f64) -> bool {
    (got - expected).abs() <= 8.0 * U * got.abs().at_least(expected.abs())
}

#[test]
fn spectra_across_rates_lie_within_their_bounds() {
    let all = every_rate();
    let comparison = compared(all).expect("a comparison");
    println!("T {} s, {} bins", comparison.seconds, comparison.bins);
    for rated in &comparison.rates {
        println!(
            "{} Hz at {} times: ‖r‖ {:.3e}, ‖e‖ {:.3e}, ‖reference‖ {:.3e}, bounds {:.3e}, {:.3e}, {:.3e}",
            rated.rate,
            rated.factor,
            rated.r.0,
            rated.e.0,
            rated.reference,
            rated.bounds[0],
            rated.bounds[1],
            rated.bounds[2]
        );
    }
    assert_eq!(comparison.pairs.len(), RATES.len() * (RATES.len() - 1) / 2);
    for pair in &comparison.pairs {
        println!(
            "{} Hz against {} Hz: the references {:.3e} within {:.3e}, the renders {:.3e} within {:.3e}",
            pair.rates.0, pair.rates.1, pair.references.0, pair.references.1, pair.renders.0, pair.renders.1
        );
        assert!(pair.holds(), "{pair:?}");
    }
    assert!(comparison.holds());
}

#[test]
fn the_comparison_is_the_one_its_documentation_gives() {
    let all = every_rate();
    let comparison = compared(all).expect("a comparison");
    // T, the least multiple of 1/300 s that holds every render at every rate,
    // and the bins up to the least of 20 kHz, the passbands and half the rates.
    let steps: Vec<usize> = RATES
        .iter()
        .map(|&rate| usize::try_from(rate / 300).expect("a step"))
        .collect();
    let periods = all
        .iter()
        .zip(&steps)
        .flat_map(|(each, &step)| {
            [&each.render, &each.reference, &each.fine]
                .map(|frames| (frames.samples.len() / usize::from(frames.channels)).div_ceil(step))
        })
        .fold(1, usize::max);
    let top = all.iter().fold(20_000.0_f64, |top, each| {
        let configuration = &each.render.configuration;
        top.at_most(configuration.passband_hz)
            .at_most(0.5 * configuration.host_rate)
    });
    let bins = (top * real(periods) / 300.0).floor() + 1.0;
    assert_eq!(comparison.seconds.to_bits(), (real(periods) / 300.0).to_bits());
    assert_eq!(real(comparison.bins).to_bits(), bins.to_bits());
    let count = comparison.bins;
    let share = 2.0 * (real(count) + 8.0) * U;
    let spectra: Vec<[Mirrored; 3]> = all
        .iter()
        .zip(&steps)
        .map(|(each, &step)| {
            [&each.render, &each.reference, &each.fine].map(|frames| mirrored(frames, periods * step, count))
        })
        .collect();
    for (rated, [render, reference, fine]) in comparison.rates.iter().zip(&spectra) {
        for (got, expected) in rated.bounds.iter().zip([render.1, reference.1, fine.1]) {
            assert!(
                agree(*got, expected),
                "{} Hz: a bound {got:e} against {expected:e}",
                rated.rate
            );
        }
        let (r, e) = (distance(&render.0, &reference.0), distance(&reference.0, &fine.0));
        for (got, expected) in [
            (rated.r.0, r),
            (rated.r.1, share.mul_add(r, render.1 + reference.1)),
            (rated.e.0, e),
            (rated.e.1, share.mul_add(e, reference.1 + fine.1)),
            (
                rated.reference,
                distance(
                    &reference.0,
                    &reference
                        .0
                        .iter()
                        .map(|channel| vec![(0.0, 0.0); channel.len()])
                        .collect::<Vec<_>>(),
                ),
            ),
        ] {
            assert!(agree(got, expected), "{} Hz: {got:e} against {expected:e}", rated.rate);
        }
    }
    let margin = f64::from_bits((1023 - 40) << 52);
    let mut pairs = comparison.pairs.iter();
    for (i, (a, [render_a, reference_a, _])) in comparison.rates.iter().zip(&spectra).enumerate() {
        for (b, [render_b, reference_b, _]) in comparison.rates.iter().zip(&spectra).skip(i + 1) {
            let pair = pairs.next().expect("a pair");
            let (errors, slack) = (2.0 * (a.e.0 + b.e.0), 2.0 * (a.e.1 + b.e.1));
            let references = distance(&reference_a.0, &reference_b.0);
            let allowed = errors + slack + share.mul_add(references, reference_a.1 + reference_b.1);
            let renders = distance(&render_a.0, &render_b.0);
            let allowed_renders =
                (a.r.0 + b.r.0) + (a.r.1 + b.r.1) + errors + slack + share.mul_add(renders, render_a.1 + render_b.1);
            for (got, expected) in [
                (pair.references.0, references),
                (pair.references.1, allowed.mul_add(margin, allowed)),
                (pair.renders.0, renders),
                (pair.renders.1, allowed_renders.mul_add(margin, allowed_renders)),
            ] {
                assert!(agree(got, expected), "{:?}: {got:e} against {expected:e}", pair.rates);
            }
            assert_eq!(
                (pair.rates.0.to_bits(), pair.rates.1.to_bits()),
                (a.rate.to_bits(), b.rate.to_bits())
            );
        }
    }
    assert!(pairs.next().is_none());
}

#[test]
fn spectra_are_compared_only_where_their_bins_and_bounds_can_be() {
    let all = every_rate();
    // A rate that is no whole multiple of 300 Hz.
    let mut off = all.to_vec();
    off[0].render.configuration.host_rate = 44_000.0;
    assert_eq!(compared(&off), Err(Error::Rate(44_000.0)));
    // Renders that differ in their channels.
    let mut channels = all.to_vec();
    channels[1].fine.channels = 2;
    assert_eq!(compared(&channels), Err(Error::Channels));
    // A sample that is not finite, whose transform has no bound.
    let mut nan = all.to_vec();
    nan[1].reference.samples[100] = f64::NAN;
    assert_eq!(compared(&nan), Err(Error::Unbounded));
    // One rate alone: its spectra and no pair.
    let alone = compared(&all[..1]).expect("a comparison");
    assert_eq!((alone.rates.len(), alone.pairs.len()), (1, 0));
    assert!(alone.holds());
}

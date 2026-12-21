// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Spectra across rates (docs/MATH.md §16.2, and the spectrum of §16's
//! sample-rate row): one note, its events on the grid of 1/300 s, rendered at
//! 44.1, 48, 96 and 192 kHz (44.1 and 48 kHz alone in a debug build), each with
//! the alias metric's references at 64 and 128 times its rate (§16.1); every
//! render's frames from its first output sample, those before the latency at
//! the negative times that they stand for, zero-padded to T·f samples, T the
//! least multiple of 1/300 s that holds them all, so that bin k lies at k/T at
//! every rate; each transform taken by its definition at the bins below 20 kHz
//! and below every rate's passband, as T·f is no power of two at 44.1 and 48
//! kHz together, and divided by its rate and by its render's response. The
//! references of any two rates differ by at most twice the sum of their
//! differences from the ones at 128 times, and the renders by their differences
//! from their references and that, as §16.2 bounds them, with the transforms'
//! and the responses' roundings beside.

use std::ffi::OsString;

use keptone_math::{MinMax, cos2pi, sin2pi};
use keptone_model::syx::{self, Channel};
use keptone_model::voice::{Algorithm, Value as Parameter, Voice};
use keptone_tools::render::{self, Frames, Source};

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

/// γ(n) = nu/(1 − nu), the bound of n roundings in a row.
fn gamma(n: f64) -> f64 {
    n * U / (1.0 - n * U)
}

/// A whole number below 2³² as binary64.
fn real(n: usize) -> f64 {
    f64::from(u32::try_from(n).expect("below 2³²"))
}

/// a·b, with no fused operation.
fn times(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

/// 1/b as b̄/|b|², with no fused operation.
fn reciprocal(b: (f64, f64)) -> (f64, f64) {
    let size = b.0 * b.0 + b.1 * b.1;
    (b.0 / size, -b.1 / size)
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

/// The note's frames at a rate, mono, its key held 50 ms, 15/300 s, the
/// default oversampling and decimators, `feedback.series_beta_max` at 0 (the
/// voice has no feedback), and the settings given after those.
fn frames(source: &[u8], rate: u32, more: &[&str]) -> Frames {
    let rate = rate.to_string();
    let base = [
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
    ];
    let words: Vec<OsString> = base.iter().chain(more).map(OsString::from).collect();
    let options = render::parse_options(&words).expect("options");
    render::frames(Source::Syx(source), &options).expect("frames")
}

/// The renders at a rate: its own, and the references at 64 and 128 times it
/// as the alias metric renders them (MATH §16.1).
struct Renders {
    /// The host's rate.
    rate: u32,
    /// The render.
    render: Frames,
    /// The reference at 64 times.
    reference: Frames,
    /// The reference at 128 times.
    fine: Frames,
}

/// A rate's render and its references, each rendered to its own end.
fn renders(source: &[u8], rate: u32) -> Renders {
    let render = frames(source, rate, &[]);
    assert!(render.ended, "{rate} Hz: the render ends");
    let stopband = format!("resample.stopband_db={}", render.configuration.stopband_db + 20.0);
    let referenced = |factor: &str| {
        let more = [
            "--set",
            factor,
            "--set",
            "adaa.order=0",
            "--set",
            "resample.filter=fir",
            "--set",
            stopband.as_str(),
        ];
        let frames = frames(source, rate, &more);
        assert!(frames.ended, "{rate} Hz: the reference ends");
        frames
    };
    Renders {
        rate,
        reference: referenced("engine.oversampling=64"),
        fine: referenced("engine.oversampling=128"),
        render,
    }
}

/// A render's transform at the bins 0 to K, its samples zero-padded to N, by
/// its definition, Xₖ = Σₙ xₙ e^(−2πikn/N), each twiddle from cos2pi and
/// sin2pi at kn mod N over N, the terms summed in the order of n, divided by
/// the rate and by the render's response at k/N cycles a host sample; and
/// the bound of the transform's error in the 2-norm over the bins, divided
/// alike: each bin within √2(6u + γ(L))‖x‖₁ before the division, L the
/// samples, the twiddle's argument rounding within u/2 of itself and the
/// twiddle within 1.46u, each product within u.
fn spectrum(frames: &Frames, length: usize, bins: usize, rate: u32) -> (Vec<(f64, f64)>, f64) {
    let size = real(length);
    let x = &frames.samples;
    let twiddles: Vec<(f64, f64)> = (0..length)
        .map(|j| (cos2pi(real(j) / size), sin2pi(real(j) / size)))
        .collect();
    let rate = f64::from(rate);
    let mut smallest = f64::INFINITY;
    let spectrum = (0..=bins)
        .map(|k| {
            let mut sum = (0.0, 0.0);
            for (n, &value) in x.iter().enumerate() {
                // The frames before the latency at the negative times that
                // they stand for, circularly.
                let place = (n + length - frames.latency) % length;
                let (c, s) = twiddles[(k * place) % length];
                sum.0 += value * c;
                sum.1 -= value * s;
            }
            let response = frames.design.response(real(k) / size);
            let magnitude = response.0.mul_add(response.0, response.1 * response.1).sqrt();
            smallest = smallest.at_most(magnitude);
            let divided = times(sum, reciprocal(response));
            (divided.0 / rate, divided.1 / rate)
        })
        .collect();
    let one: f64 = x.iter().map(|value| value.abs()).sum();
    let bound = (2.0 * real(bins + 1)).sqrt() * (6.0 * U + gamma(real(x.len()))) * one / (rate * smallest);
    (spectrum, bound)
}

/// The 2-norm of a − b over the bins.
fn distance(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let d = (x.0 - y.0, x.1 - y.1);
            d.0.mul_add(d.0, d.1 * d.1)
        })
        .sum::<f64>()
        .sqrt()
}

/// The 2-norm of a over the bins.
fn norm(a: &[(f64, f64)]) -> f64 {
    a.iter().map(|x| x.0.mul_add(x.0, x.1 * x.1)).sum::<f64>().sqrt()
}

/// What a rate's renders give at the bins: the spectra of the render, of the
/// reference and of the reference at 128 times, each with the bound of its
/// error, and r and e, the render's and the reference's differences from the
/// next, with theirs.
struct Measured {
    /// The rate.
    rate: u32,
    /// The render's spectrum and its error's bound.
    render: (Vec<(f64, f64)>, f64),
    /// The reference's.
    reference: (Vec<(f64, f64)>, f64),
    /// ‖r‖ and the bound of its error.
    r: (f64, f64),
    /// ‖e‖ and the bound of its error.
    e: (f64, f64),
}

/// A spectrum's error bound with the responses' allowance: each response's
/// quotient lies within 1.2·10⁻¹³ of itself (`resample::Design::response`'s
/// cascades, 40 sections at most here, each within 24.2u, and the quotient's
/// own roundings), so that 10⁻¹² of the spectrum's norm holds it, with the
/// sums of squares' γ(K + 2) beside.
fn allowance(spectrum: &(Vec<(f64, f64)>, f64)) -> f64 {
    spectrum.1 + (1e-12 + gamma(real(spectrum.0.len() + 2))) * norm(&spectrum.0)
}

#[test]
fn spectra_across_rates_lie_within_their_bounds() {
    let source = bright();
    let all: Vec<Renders> = RATES.iter().map(|&rate| renders(&source, rate)).collect();
    // T, the least multiple of 1/300 s that holds every render, in 300ths.
    let longest = all
        .iter()
        .flat_map(|r| [&r.render, &r.reference, &r.fine].map(|f| real(f.samples.len()) / f64::from(r.rate)))
        .fold(0.0_f64, MinMax::at_least);
    let periods = (1..=300_000)
        .find(|&m| real(m) / 300.0 >= longest)
        .expect("a window below 1000 s");
    let seconds = real(periods) / 300.0;
    // The bins below 20 kHz and below every rate's passband.
    let top = all
        .iter()
        .map(|r| r.render.configuration.passband_hz)
        .fold(20_000.0_f64, MinMax::at_most);
    let bins = (0..=periods * 100)
        .take_while(|&k| real(k) / seconds <= top)
        .last()
        .expect("bins");
    let measured: Vec<Measured> = all
        .iter()
        .map(|r| {
            let length = periods * usize::try_from(r.rate).expect("a rate") / 300;
            let render = spectrum(&r.render, length, bins, r.rate);
            let reference = spectrum(&r.reference, length, bins, r.rate);
            let fine = spectrum(&r.fine, length, bins, r.rate);
            let (bound_s, bound_r, bound_f) = (allowance(&render), allowance(&reference), allowance(&fine));
            Measured {
                rate: r.rate,
                r: (distance(&render.0, &reference.0), bound_s + bound_r),
                e: (distance(&reference.0, &fine.0), bound_r + bound_f),
                render,
                reference,
            }
        })
        .collect();
    for (i, a) in measured.iter().enumerate() {
        println!(
            "{} Hz: ‖r‖ {:.3e}, ‖e‖ {:.3e}, ‖reference‖ {:.3e}",
            a.rate,
            a.r.0,
            a.e.0,
            norm(&a.reference.0)
        );
        for b in &measured[i + 1..] {
            let label = format!("{} Hz against {} Hz", a.rate, b.rate);
            let errors = 2.0 * (a.e.0 + b.e.0);
            let slack = 2.0 * (a.e.1 + b.e.1);
            let references = distance(&a.reference.0, &b.reference.0);
            let bound = errors + slack + allowance(&a.reference) + allowance(&b.reference);
            assert!(
                references <= bound,
                "{label}: the references differ by {references:e}, beyond {bound:e}"
            );
            let renders = distance(&a.render.0, &b.render.0);
            let bound = a.r.0 + b.r.0 + errors + a.r.1 + b.r.1 + slack + allowance(&a.render) + allowance(&b.render);
            assert!(
                renders <= bound,
                "{label}: the renders differ by {renders:e}, beyond {bound:e}"
            );
            println!("{label}: the references {references:.3e} within {errors:.3e}, the renders {renders:.3e}");
        }
    }
}

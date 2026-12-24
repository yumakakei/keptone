// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The alias metric (docs/MATH.md §16.1; DESIGN §11.6): its ρ and ρ′ those
//! that the test computes by their definition; a bright FM note at an 8 kHz
//! host aliasing less as the engine's oversampling rises, each metric
//! resolved by its reference; a metric the same whatever the render's blocks;
//! a sine's metric below the FM note's and resolved; a render cut short by
//! `--max-seconds`, a render under `dx7-discrete` and a silent one having
//! none; and the binary printing it and exiting as it says.

use core::f64::consts::{LN_2, LN_10, LOG10_2};
use std::ffi::OsString;

use keptone_math::{MinMax, cos2pi, log2, sin2pi};
use keptone_model::syx::{self, Channel};
use keptone_model::voice::{Algorithm, Value as Parameter, Voice};
use keptone_tools::alias::{self, Error, Metric};
use keptone_tools::render::{self, Frames, Options, Source};

/// The arguments as the binary takes them.
fn arguments(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The options of a render of a .syx file at 8 kHz, a note of 20 ms, and more.
fn options(more: &[&str]) -> Options {
    let base = ["in.syx", "--rate", "8000", "--hold", "0.02", "--max-seconds", "1"];
    render::parse_options(&arguments(&[&base[..], more].concat())).expect("options")
}

/// The options of [`options`] with `feedback.series_beta_max` at 0, which
/// spares the renders of a voice with no self-loop the table of the Kapteyn
/// coefficients (MATH §9.5), and more.
fn plain(more: &[&str]) -> Options {
    let base = [
        "in.syx",
        "--rate",
        "8000",
        "--hold",
        "0.02",
        "--max-seconds",
        "1",
        "--set",
        "feedback.series_beta_max=0",
    ];
    render::parse_options(&arguments(&[&base[..], more].concat())).expect("options")
}

/// A voice's single dump.
fn single(voice: &Voice) -> Vec<u8> {
    syx::write_voice(voice, Channel::new(0).expect("a channel"), syx::Export::default()).0
}

/// VOICE INIT with every envelope's release at once, so that its render ends
/// soon after the key's release.
fn quick() -> Voice {
    let mut voice = Voice::init();
    for operator in &mut voice.operators {
        operator.envelope.rates[3] = Parameter::new(99.0).expect("a value");
    }
    voice
}

/// A bright FM note: OP2, at three times OP1's frequency and at OL 90,
/// modulating OP1 on algorithm 1.
fn bright() -> Voice {
    let mut voice = quick();
    voice.algorithm = Algorithm::new(1).expect("algorithm 1");
    let modulator = &mut voice.operators[1];
    modulator.output_level = Parameter::new(90.0).expect("a value");
    modulator.coarse = Parameter::new(3.0).expect("a value");
    voice
}

/// The metric of a voice's note, as [`plain`] options say.
fn metric(voice: &Voice, more: &[&str]) -> Result<Metric, Error> {
    alias::metric(Source::Syx(&single(voice)), &plain(more))
}

/// The unit roundoff of binary64, 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// γ(n) = nu/(1 − nu), the bound of n roundings in a row \[HIGHAM\].
fn gamma(n: f64) -> f64 {
    n * U / (1.0 - n * U)
}

/// A whole number below 2³² as binary64.
fn real(n: u64) -> f64 {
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

/// The transform of x zero-padded to N = `length`, a power of two, at the
/// bins 0 to `bins` − 1, by its definition: Xₖ = Σₙ xₙ e^(−2πikn/N), its
/// first `early` samples at n − N, the negative times that they stand for
/// (MATH §16.1), each twiddle from cos2pi and sin2pi at the exact kn mod N over
/// N, the terms summed in the order of the samples.
fn transform(x: &[f64], early: u64, length: u64, bins: u64) -> Vec<(f64, f64)> {
    let size = real(length);
    let twiddles: Vec<(f64, f64)> = (0..length)
        .map(|j| (cos2pi(real(j) / size), sin2pi(real(j) / size)))
        .collect();
    (0..bins)
        .map(|k| {
            let mut sum = (0.0, 0.0);
            for (n, &value) in (0_u64..).zip(x) {
                let place = (n + length - early) & (length - 1);
                let (c, s) = twiddles[usize::try_from((k * place) & (length - 1)).expect("an index")];
                sum.0 += value * c;
                sum.1 -= value * s;
            }
            sum
        })
        .collect()
}

/// 10 log₁₀ of Σ|w₁A − w₂B|²/Σ|w₂B|² at the passband's bins of two renders'
/// transforms, every channel, A and B zero-padded to N, the least power of
/// two at least twice the longer render, as MATH §16.1 defines ρ and ρ′, the
/// transforms by their definition; and the bound in decibels within which the
/// same quantity lies wherever its transforms are keptone-math's FFT's and its
/// weights, products, differences and sums binary64's. A bin's transform by
/// the definition errs by at most √2(3u + γ(L))‖x‖₁, L the samples, its
/// twiddles within 1.46u, and the FFT's whole spectrum by 4.47·t·u·√N·‖x‖₂ in
/// the 2-norm, t = log₂ N; a weight computed apart from the other's errs by
/// at most 10u of it, a product by 4.4u and a difference by u, 16u of the
/// terms; and each sum of the K·C squares, K bins and C channels, by
/// γ(KC + 4). Each sum's square root then lies within those errors' 2-norm of
/// the exact one, in both computations, which bounds the logarithm of their
/// quotient; 4u of each decibel value adds their logarithms' rounding.
fn by_definition(
    first: &Frames,
    second: &Frames,
    weight_a: impl Fn(f64) -> (f64, f64),
    weight_b: impl Fn(f64) -> (f64, f64),
) -> (f64, f64) {
    let width = usize::from(first.channels);
    let longest = (first.samples.len() / width).max(second.samples.len() / width).max(1);
    let length = u64::try_from(2 * longest).expect("a length").next_power_of_two();
    let size = real(length);
    let (host, passband) = (first.configuration.host_rate, first.configuration.passband_hz);
    let count = (0..=length / 2)
        .take_while(|&k| real(k) / size * host <= passband)
        .count();
    let bins = u64::try_from(count).expect("bins");
    let weights: Vec<((f64, f64), (f64, f64))> = (0..bins)
        .map(|k| (weight_a(real(k) / size), weight_b(real(k) / size)))
        .collect();
    let magnitude = |w: (f64, f64)| (w.0 * w.0 + w.1 * w.1).sqrt() * (1.0 + 4.0 * U);
    let largest_a = weights.iter().fold(0.0_f64, |m, w| m.at_least(magnitude(w.0)));
    let largest_b = weights.iter().fold(0.0_f64, |m, w| m.at_least(magnitude(w.1)));
    let (mut residual, mut total, mut power_a, mut power_b) = (0.0, 0.0, 0.0, 0.0);
    let (mut sum_a, mut sum_b, mut energy_a, mut energy_b) = (0.0, 0.0, 0.0, 0.0);
    for channel in 0..width {
        let samples =
            |frames: &Frames| -> Vec<f64> { frames.samples.iter().skip(channel).step_by(width).copied().collect() };
        let (xa, xb) = (samples(first), samples(second));
        let (one_a, one_b) = (
            xa.iter().map(|x| x.abs()).sum::<f64>(),
            xb.iter().map(|x| x.abs()).sum::<f64>(),
        );
        sum_a += one_a * one_a;
        sum_b += one_b * one_b;
        energy_a += xa.iter().map(|x| x * x).sum::<f64>();
        energy_b += xb.iter().map(|x| x * x).sum::<f64>();
        let early = |frames: &Frames| u64::try_from(frames.latency).expect("a latency");
        let (ya, yb) = (
            transform(&xa, early(first), length, bins),
            transform(&xb, early(second), length, bins),
        );
        for ((&(wa, wb), &za), &zb) in weights.iter().zip(&ya).zip(&yb) {
            let (pa, pb) = (times(wa, za), times(wb, zb));
            let difference = (pa.0 - pb.0, pa.1 - pb.1);
            residual += difference.0 * difference.0 + difference.1 * difference.1;
            total += pb.0 * pb.0 + pb.1 * pb.1;
            power_a += za.0 * za.0 + za.1 * za.1;
            power_b += zb.0 * zb.0 + zb.1 * zb.1;
        }
    }
    let (bin_count, channel_count, samples) = (
        real(bins),
        real(u64::from(first.channels)),
        real(u64::try_from(longest).expect("a length")),
    );
    let up = |x: f64, n: f64| x * (1.0 + gamma(n));
    let definition = |sum: f64| (2.0 * bin_count).sqrt() * (3.0 * U + gamma(samples)) * up(sum.sqrt(), samples + 4.0);
    let fft =
        |energy: f64| 4.47 * f64::from(length.trailing_zeros()) * U * size.sqrt() * up(energy.sqrt(), samples + 4.0);
    let (spread_a, spread_b) = (definition(sum_a) + fft(energy_a), definition(sum_b) + fft(energy_b));
    let norm_a = up(power_a.sqrt(), bin_count * channel_count + 4.0) + definition(sum_a);
    let norm_b = up(power_b.sqrt(), bin_count * channel_count + 4.0) + definition(sum_b);
    let rounding = 16.0 * U * largest_a.mul_add(norm_a, largest_b * norm_b);
    let error_residual = largest_a.mul_add(spread_a, largest_b * spread_b) + 2.0 * rounding;
    let error_total = largest_b * spread_b + 2.0 * 16.0 * U * largest_b * norm_b;
    let sums = gamma(bin_count * channel_count + 4.0);
    let logarithm = |x: f64, error: f64| -> f64 {
        let low = ((x / (1.0 + sums).sqrt() - error) * (1.0 - sums).sqrt()) / x;
        let high = ((x / (1.0 - sums).sqrt() + error) * (1.0 + sums).sqrt()) / x;
        assert!(low > 0.0, "the errors' bound {error:e} reaches the value {x:e}");
        (-log2(low)).at_least(log2(high)) * LN_2
    };
    let spread =
        2.0 * logarithm(residual.sqrt(), error_residual) + 2.0 * logarithm(total.sqrt(), error_total) + 2.01 * U;
    let decibels = 10.0 * LOG10_2 * log2(residual / total);
    (
        decibels,
        (10.0 / LN_10).mul_add(spread, 8.0 * U * (decibels.abs() + 1.0)) * 1.001,
    )
}

/// The frames of a voice's note, as [`plain`] options say.
fn frames(voice: &Voice, more: &[&str]) -> Frames {
    render::frames(Source::Syx(&single(voice)), &plain(more)).expect("frames")
}

/// MATH §16.1's ρ and ρ′ of a render's options against the references at
/// `factor` and twice it, which the test computes apart from the metric: the
/// render and the references rendered with the settings that §16.1 gives
/// them, after the render's own, their transforms by their definition, and
/// ρ = Σ|Y − (H/H′)Y′|²/Σ|(H/H′)Y′|² and ρ′ = Σ|Y′/H′ − Y″/H″|²/Σ|Y″/H″|² at the
/// passband's bins, every channel, H, H′ and H″ the renders' designs'
/// responses, each with the bound that its roundings give (`by_definition`).
fn pair(words: &[&str], factor: u64) -> ((f64, f64), (f64, f64)) {
    let render = frames(&bright(), words);
    let reference_stopband = format!("resample.stopband_db={}", render.configuration.stopband_db + 20.0);
    let referenced = |factor: u64| {
        let oversampling = format!("engine.oversampling={factor}");
        let mut more = words.to_vec();
        more.extend([
            "--set",
            oversampling.as_str(),
            "--set",
            "adaa.order=0",
            "--set",
            "resample.filter=fir",
        ]);
        more.extend(["--set", reference_stopband.as_str()]);
        frames(&bright(), &more)
    };
    let (reference, fine) = (referenced(factor), referenced(2 * factor));
    let measured = by_definition(
        &render,
        &reference,
        |_| (1.0, 0.0),
        |turns| {
            times(
                render.design.response(turns),
                reciprocal(reference.design.response(turns)),
            )
        },
    );
    let check = by_definition(
        &reference,
        &fine,
        |turns| reciprocal(reference.design.response(turns)),
        |turns| reciprocal(fine.design.response(turns)),
    );
    (measured, check)
}

/// The metric is MATH §16.1's ρ and ρ′ in decibels at the reference's factor
/// that it took, within the bound that their roundings give, and the measure
/// where the reference resolves it and the reference's 20 dB above it
/// otherwise. A bright FM note at M = 2 from 8 kHz, at the default stopband
/// and at 40 dB, where the reference's own stopband, 60 dB, and its passband's
/// ripple, 10⁻³, move ρ by far more than the bound, which the reference at 64
/// times resolves; and at M = 64 under `fir`, which lies within the reference
/// at 64 times and is resolved only at a finer one, the pair before it not
/// resolving it and its ρ′ above the one taken.
#[test]
fn the_metric_is_its_definition() {
    let cases: [&[&str]; 3] = [
        &["--set", "engine.oversampling=2"],
        &["--set", "engine.oversampling=2", "--set", "resample.stopband_db=40"],
        &["--set", "engine.oversampling=64", "--set", "resample.filter=fir"],
    ];
    for words in cases {
        let metric = metric(&bright(), words).expect("a metric");
        let ((rho, bound), (check, check_bound)) = pair(words, metric.factor);
        let label = format!("{words:?}");
        assert!(
            (metric.measured - rho).abs() <= bound,
            "{label}: {metric:?} against ρ {rho} ± {bound:e}"
        );
        assert!(
            (metric.reference - check).abs() <= check_bound,
            "{label}: {metric:?} against ρ′ {check} ± {check_bound:e}"
        );
        assert!(metric.reference <= metric.measured - 20.0, "{label}: {metric:?}");
        assert_eq!(metric.decibels, metric.measured, "{label}");
        if metric.factor > 64 {
            // The pair before it: its reference did not resolve the render,
            // and lay above the one taken, so that the doubling went on.
            let ((before, _), (before_check, _)) = pair(words, metric.factor / 2);
            assert!(before_check > before - 20.0, "{label}: {before} {before_check}");
            assert!(before_check > metric.reference, "{label}: {before_check}");
        }
        println!(
            "{label}: at {} times, ρ {} dB, by definition {rho} dB ± {bound:.1e}; ρ′ {} dB, by definition {check} dB ± {check_bound:.1e}",
            metric.factor, metric.measured, metric.reference
        );
    }
    assert_eq!(metric(&bright(), cases[0]).map(|metric| metric.factor), Ok(64));
    assert!(
        metric(&bright(), cases[2])
            .map(|metric| metric.factor > 64)
            .expect("a metric")
    );
}

#[test]
fn more_oversampling_aliases_less() {
    let mut before = f64::INFINITY;
    for factor in ["1", "2", "4"] {
        let set = format!("engine.oversampling={factor}");
        let metric = metric(&bright(), &["--set", &set]).expect("a metric");
        assert!(metric.decibels < before, "M = {factor}: {metric:?}");
        assert!(metric.reference <= metric.measured - 20.0, "M = {factor}: {metric:?}");
        assert_eq!(metric.decibels, metric.measured);
        before = metric.decibels;
        println!("M = {factor}: {} dB", metric.decibels);
    }
}

/// OP6 alone on algorithm 32, its own modulator at FB 3, so that |β|, at most
/// 2π·2⁻⁵ times its gain of 2 at OL 99, 0.39, stays below the blend of
/// `feedback.series_beta_max`, the envelope rising and falling at R 70, so
/// that its own steps fold little.
fn self_loop() -> Voice {
    let mut voice = Voice::init();
    voice.operators[5].envelope.rates[0] = Parameter::new(70.0).expect("a rate");
    voice.operators[5].envelope.rates[3] = Parameter::new(70.0).expect("a rate");
    voice.algorithm = Algorithm::new(32).expect("algorithm 32");
    voice.feedback = Parameter::new(3.0).expect("a feedback");
    for (k, operator) in voice.operators.iter_mut().enumerate() {
        let level = if k == 5 { 99.0 } else { 0.0 };
        operator.output_level = Parameter::new(level).expect("a level");
    }
    voice
}

#[test]
fn the_series_aliases_less_than_the_point_form() {
    // A self-loop at C5, 523 Hz, at an 8 kHz host and M = 1: its point form
    // folds the harmonics above 4 kHz onto the passband, the ninth at
    // 4.71 kHz onto 3.29 kHz, 2J₉(9β)/(9β) of g, near −72 dB, where the
    // band-limited form of MATH §9.5 has none, so that what remains of the
    // latter's metric, near −87 dB, is what the rest of the note folds.
    let source = single(&self_loop());
    let measured = |more: &[&str]| {
        let words = [
            &["--note", "72", "--hold", "0.1", "--set", "engine.oversampling=1"][..],
            more,
        ]
        .concat();
        alias::metric(Source::Syx(&source), &options(&words)).expect("a metric")
    };
    let series = measured(&[]);
    let point = measured(&["--set", "feedback.series_beta_max=0"]);
    println!(
        "the series {} dB, the point form {} dB",
        series.decibels, point.decibels
    );
    assert!(series.decibels < point.decibels - 10.0, "{series:?} against {point:?}");
    assert!(series.reference <= series.measured - 20.0, "{series:?}");
}

#[test]
fn the_metric_does_not_depend_on_the_blocks() {
    let whole = metric(&bright(), &["--set", "engine.oversampling=2"]).expect("a metric");
    let split = metric(&bright(), &["--set", "engine.oversampling=2", "--blocks", "random:5"]).expect("a metric");
    // Within what a metric may lie above its baseline (MATH §16.1), and the reference's
    // error, which lies far lower, within a decibel.
    assert!(
        (whole.decibels - split.decibels).abs() <= 0.01,
        "{whole:?} against {split:?}"
    );
    assert!(
        (whole.reference - split.reference).abs() <= 1.0,
        "{whole:?} against {split:?}"
    );
}

#[test]
fn a_sine_aliases_less_than_fm() {
    // A single sine at 440 Hz folds only what the steps of its envelope, at
    // its attack and its release, give: its metric lies below the FM note's,
    // and its reference resolves it.
    let sine = metric(&quick(), &["--set", "engine.oversampling=2"]).expect("a metric");
    let fm = metric(&bright(), &["--set", "engine.oversampling=2"]).expect("a metric");
    assert!(sine.decibels < fm.decibels, "{sine:?} against {fm:?}");
    assert!(sine.reference <= sine.measured - 20.0, "{sine:?}");
}

#[test]
fn what_has_no_metric() {
    // A release that runs for seconds, cut by --max-seconds.
    let mut slow = bright();
    for operator in &mut slow.operators {
        operator.envelope.rates[3] = Parameter::new(30.0).expect("a value");
    }
    assert_eq!(metric(&slow, &["--max-seconds", "0.05"]), Err(Error::Unended));
    assert_eq!(
        metric(&bright(), &["--set", "feedback.model=dx7-discrete"]),
        Err(Error::Discrete)
    );
    let mut silent = quick();
    silent.operators[0].output_level = Parameter::new(0.0).expect("a value");
    assert_eq!(metric(&silent, &[]), Err(Error::Silent));
    assert!(matches!(
        metric(&bright(), &["--set", "adaa.order=1"]),
        Err(Error::Render(render::Error::Refused(_)))
    ));
    for error in [Error::Discrete, Error::Unended, Error::Silent, Error::Memory] {
        assert_ne!(error.to_string(), "");
    }
}

#[test]
fn the_binary_prints_the_metric() {
    let binary = env!("CARGO_BIN_EXE_keptone-tools");
    let directory = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let input = directory.join("alias-test-voice.syx");
    std::fs::write(&input, single(&bright())).expect("a file");
    let run = |words: &[&str]| {
        let mut command = std::process::Command::new(binary);
        command.arg("alias").arg(&input).args(words);
        command.output().expect("the binary")
    };
    let printed = run(&["--rate", "8000", "--hold", "0.02", "--set", "engine.oversampling=2"]);
    assert_eq!(printed.status.code(), Some(0));
    let expected = metric(&bright(), &["--set", "engine.oversampling=2"]).expect("a metric");
    let text = String::from_utf8(printed.stdout).expect("text");
    assert_eq!(
        text,
        format!(
            "{} dB (the render against the reference at {} times {} dB, that reference against the one at {} {} dB)\n",
            expected.decibels,
            expected.factor,
            expected.measured,
            2 * expected.factor,
            expected.reference
        )
    );
    assert_eq!(run(&["--bogus"]).status.code(), Some(2));
    assert_eq!(run(&["--set", "feedback.model=dx7-discrete"]).status.code(), Some(1));
    let usage = std::process::Command::new(binary)
        .args(["alias", "--help"])
        .output()
        .expect("the binary");
    assert_eq!(usage.status.code(), Some(0));
}

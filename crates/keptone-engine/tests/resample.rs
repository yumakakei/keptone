// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The decimators' running stages (docs/MATH.md §11.2, §13.4) against the
//! cascades that `scripts/resample_references.py` ran at 60 digits
//! (`tests/data/resample.txt`): elliptic stages of the coefficients that
//! 150 dB asks for at the default passband and of random ones, near 0 and 1
//! among them, and Kaiser-windowed stages of Kaiser's estimates and of random
//! taps, one to three of them, on inputs drawn uniform, an impulse, of
//! magnitudes from 2⁻²⁰ to 2²⁰ and a constant, every output within the bound
//! that MATH §11.2 gives its running form; the cascades of `keptone-math`'s
//! designs at the defaults, whose steady response to a cosine is the one that
//! their designs give; and the flush of their tiny states, their states set to
//! 0 with their phases kept, and the cascade at M = 1.

mod common;

use common::Random;
use keptone_engine::resample::Decimators;
use keptone_math::{MinMax, cos2pi, halfband, kaiser, sin2pi};

/// A case of the references: its kind, its stages, its input and its outputs
/// with the bound of their error.
struct Case {
    /// "iir" or "fir".
    kind: String,
    /// Each stage's coefficients or taps.
    stages: Vec<Vec<f64>>,
    /// Its input at the engine's rate.
    input: Vec<f64>,
    /// The bound of every output's error.
    bound: f64,
    /// Each output, exact, as a double-double.
    outputs: Vec<(f64, f64)>,
}

/// A binary64 uniform on [low, high), on the grid of 2⁻⁵² of the interval, as
/// `scripts/binary64.py` draws it, its product and its sum each rounded.
fn uniform(random: &mut Random, low: f64, high: f64) -> f64 {
    low + (high - low) * (f64::from_bits(0x3ff0_0000_0000_0000 | (random.next() >> 12)) - 1.0)
}

/// A binary64 of random sign whose binade, 2^low to 2^high, and mantissa are
/// uniform, as `scripts/binary64.py` draws it.
fn binades(random: &mut Random, low: i64, high: i64) -> f64 {
    let span = u64::try_from(high - low + 1).expect("a span");
    let exponent = u64::try_from(1023 + low).expect("an exponent") + random.next() % span;
    let magnitude = f64::from_bits((exponent << 52) | (random.next() & ((1 << 52) - 1)));
    if random.next() & 1 == 1 { -magnitude } else { magnitude }
}

/// The input of a case, as the script draws it from its seed.
fn input(kind: u64, length: usize, seed: u64) -> Vec<f64> {
    let mut random = Random(seed);
    match kind {
        0 => (0..length).map(|_| uniform(&mut random, -1.0, 1.0)).collect(),
        1 => {
            let at = random.next() % u64::try_from(length).expect("a length");
            (0..length)
                .map(|n| {
                    if u64::try_from(n).expect("an index") == at {
                        1.0
                    } else {
                        0.0
                    }
                })
                .collect()
        }
        2 => (0..length).map(|_| binades(&mut random, -20, 20)).collect(),
        _ => vec![1.0; length],
    }
}

/// The cases of the references.
fn cases() -> Vec<Case> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    let mut out: Vec<Case> = Vec::new();
    for line in include_str!("data/resample.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let mut words = line.split(' ');
        match words.next() {
            Some("case") => {
                let kind = words.next().expect("a kind").to_owned();
                let fields: Vec<u64> = words.map(|word| word.parse().expect("a number")).collect();
                let length = usize::try_from(fields[1]).expect("a length");
                out.push(Case {
                    kind,
                    stages: Vec::new(),
                    input: input(fields[2], length, fields[3]),
                    bound: 0.0,
                    outputs: Vec::new(),
                });
            }
            Some("stage") => out.last_mut().expect("a case").stages.push(words.map(number).collect()),
            Some("bound") => out.last_mut().expect("a case").bound = number(words.next().expect("a bound")),
            Some("output") => {
                let pair: Vec<f64> = words.map(number).collect();
                out.last_mut().expect("a case").outputs.push((pair[0], pair[1]));
            }
            _ => panic!("an unknown line: {line}"),
        }
    }
    out
}

/// The decimators of a case's stages.
fn decimators(case: &Case) -> Decimators {
    if case.kind == "iir" {
        Decimators::elliptic(&case.stages).expect("memory")
    } else {
        Decimators::taps(case.stages.iter().map(Vec::as_slice)).expect("memory")
    }
}

/// |y − (hi + lo)|: y − hi is exact where the two are close (Sterbenz), and
/// the subtraction of lo rounds at the order of u² of the result.
fn error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

#[test]
fn running_stages_within_their_bounds() {
    let (mut outputs, mut worst) = (0, 0.0_f64);
    let cases = cases();
    for (index, case) in cases.iter().enumerate() {
        let mut decimators = decimators(case);
        let given: Vec<f64> = case.input.iter().filter_map(|&x| decimators.push(x)).collect();
        assert_eq!(given.len(), case.outputs.len(), "case {index}: the count of outputs");
        for (k, (&y, &(hi, lo))) in given.iter().zip(&case.outputs).enumerate() {
            // A case whose outputs are all exactly 0, an impulse beyond their
            // reach, has a bound of 0.
            let wrong = error(y, hi, lo);
            let ratio = if wrong == 0.0 { 0.0 } else { wrong / case.bound };
            assert!(
                ratio <= 1.0,
                "case {index} ({}), output {k}: {y:e} against {hi:e}, {ratio}",
                case.kind
            );
            worst = worst.at_least(ratio);
            outputs += 1;
        }
    }
    assert!(
        cases.len() >= 60 && outputs > 6000,
        "{} cases, {outputs} outputs",
        cases.len()
    );
    println!(
        "{} cases, {outputs} outputs, the worst at {worst:.3} of its bound",
        cases.len()
    );
}

/// The steady output of decimators to a cosine of t cycles a host sample, at
/// host samples from 4096 on, where the elliptic stages' transients have
/// fallen below 10⁻⁷⁰ of the input (0.96⁴⁰⁹⁶ at the largest coefficient of the
/// defaults), against Re(H e^(2πitk)) from the design's response H.
fn steady(decimators: &mut Decimators, factor: u32, turns: f64, response: (f64, f64)) -> f64 {
    let rate = f64::from(factor);
    let mut worst = 0.0_f64;
    for n in 0..(6144 * factor) {
        let phase = (turns / rate) * f64::from(n);
        let Some(y) = decimators.push(cos2pi(phase)) else {
            continue;
        };
        let k = n / factor;
        if k >= 4096 {
            let at = turns * f64::from(k);
            let expected = response.0.mul_add(cos2pi(at), -(response.1 * sin2pi(at)));
            worst = worst.at_least((y - expected).abs());
        }
    }
    worst
}

/// The decimators of `keptone-math`'s designs at the defaults, from 44.1 kHz,
/// 48 kHz and 96 kHz at M = 2 and 4, under `iir` and `fir`, take a cosine in
/// the passband and beyond it as their designs' responses say. The tolerance,
/// 10⁻⁹, lies far above the rounding of the running stages and of the
/// responses, below 10⁻¹² at these signals, and far below what a path's
/// coefficients taken in the other's place, or a sample's misalignment, would
/// change, at least 10⁻³ at these frequencies.
#[test]
fn designs_run_as_their_responses_say() {
    for host in [44100.0, 48000.0, 96000.0] {
        let passband = 20000.0_f64.at_most(0.45 * host);
        for stages in [1, 2] {
            let factor = 1_u32 << stages;
            let elliptic = halfband::cascade(host, stages, passband, 150.0).expect("a design");
            let windowed = kaiser::cascade(host, stages, passband, 150.0).expect("a design");
            for frequency in [1000.0, 0.8 * passband, 0.75 * host] {
                let turns = frequency / host;
                let mut iir = Decimators::elliptic(&elliptic.stages).expect("memory");
                let worst = steady(&mut iir, factor, turns, elliptic.response(turns));
                assert!(
                    worst < 1e-9,
                    "iir at {host} Hz, M = {factor}, {frequency} Hz: {worst:e}"
                );
                let mut fir = Decimators::windowed(&windowed.stages).expect("memory");
                let worst = steady(&mut fir, factor, turns, windowed.response(turns));
                assert!(
                    worst < 1e-9,
                    "fir at {host} Hz, M = {factor}, {frequency} Hz: {worst:e}"
                );
            }
        }
    }
}

#[test]
fn tiny_states_are_flushed_to_zero() {
    let elliptic = halfband::cascade(48000.0, 2, 20000.0, 150.0).expect("a design");
    let windowed = kaiser::cascade(48000.0, 2, 20000.0, 150.0).expect("a design");
    for mut decimators in [
        Decimators::elliptic(&elliptic.stages).expect("memory"),
        Decimators::windowed(&windowed.stages).expect("memory"),
    ] {
        assert!(decimators.holds_zero());
        decimators.push(1.0);
        assert!(!decimators.holds_zero());
        // The elliptic stages' states fall by 0.934 a sample of the last stage
        // at least, at the largest coefficient, four engine samples: below
        // 2⁻⁵⁰⁰ within about 25 000 engine samples, its ten sections' powers
        // of the sample's index counted, where the flush takes them to 0,
        // never through the subnormals.
        let mut count = 0;
        while !decimators.holds_zero() {
            if let Some(y) = decimators.push(0.0) {
                assert!(y == 0.0 || y.abs() >= f64::MIN_POSITIVE, "a subnormal output: {y:e}");
            }
            count += 1;
            assert!(count < 1 << 16, "states still not 0 after {count} samples");
        }
        for _ in 0..64 {
            assert!(decimators.push(0.0).is_none_or(|y| y == 0.0));
        }
    }
    // At a threshold of 0 the elliptic stages' states decay on through the
    // subnormals, which the default's flush spares them, and a windowed stage
    // keeps an input of any size; at binary64's largest every state is 0 once
    // its sample's output is given.
    let mut elliptic_kept = Decimators::elliptic(&elliptic.stages)
        .expect("memory")
        .flushing_below(0.0);
    elliptic_kept.push(1.0);
    let mut subnormal = false;
    for _ in 0..(1 << 16) {
        if let Some(y) = elliptic_kept.push(0.0) {
            subnormal |= y != 0.0 && y.abs() < f64::MIN_POSITIVE;
        }
    }
    assert!(subnormal, "no output reached the subnormals");
    let faint = f64::MIN_POSITIVE / 4.0;
    let mut windowed_kept = Decimators::windowed(&windowed.stages)
        .expect("memory")
        .flushing_below(0.0);
    windowed_kept.push(faint);
    assert!(!windowed_kept.holds_zero());
    let mut windowed_flushed = Decimators::windowed(&windowed.stages).expect("memory");
    windowed_flushed.push(faint);
    assert!(windowed_flushed.holds_zero());
    for mut decimators in [
        Decimators::elliptic(&elliptic.stages)
            .expect("memory")
            .flushing_below(f64::MAX),
        Decimators::windowed(&windowed.stages)
            .expect("memory")
            .flushing_below(f64::MAX),
    ] {
        decimators.push(1.0);
        decimators.push(0.0);
        assert!(decimators.holds_zero());
    }
}

/// An input below 2⁻⁵⁰⁰ leaves no state: the elliptic stages' sections and
/// the windowed stages' rings keep it as 0 once its sample's output is given
/// (MATH §13.4).
#[test]
fn tiny_inputs_leave_no_state() {
    let elliptic = halfband::cascade(48000.0, 2, 20000.0, 150.0).expect("a design");
    let windowed = kaiser::cascade(48000.0, 2, 20000.0, 150.0).expect("a design");
    for mut decimators in [
        Decimators::elliptic(&elliptic.stages).expect("memory"),
        Decimators::windowed(&windowed.stages).expect("memory"),
    ] {
        for x in [f64::from_bits((1023 - 501) << 52), -f64::from_bits(1), 1e-160] {
            assert!(decimators.push(x).is_none_or(|y| y.abs() <= x.abs()));
            assert!(decimators.holds_zero(), "{x:e} kept");
        }
    }
}

/// An input just above 2⁻⁵⁰⁰ stays, so that the flush takes no state that
/// could still be heard; and a stage of one coefficient, whose path 1 has no
/// section, keeps its odd input itself until its next output.
#[test]
fn what_stays_is_held() {
    let elliptic = halfband::cascade(48000.0, 2, 20000.0, 150.0).expect("a design");
    let windowed = kaiser::cascade(48000.0, 2, 20000.0, 150.0).expect("a design");
    for mut decimators in [
        Decimators::elliptic(&elliptic.stages).expect("memory"),
        Decimators::windowed(&windowed.stages).expect("memory"),
    ] {
        decimators.push(f64::from_bits((1023 - 499) << 52));
        assert!(!decimators.holds_zero());
    }
    let mut decimators = Decimators::elliptic(&[vec![0.5]]).expect("memory");
    assert_eq!(decimators.push(0.0), Some(0.0));
    assert_eq!(decimators.push(1.0), None);
    assert!(!decimators.holds_zero(), "the odd input is held");
    assert_eq!(decimators.push(0.0), Some(0.5));
}

#[test]
fn zero_keeps_each_stage_phase() {
    let elliptic = halfband::cascade(44100.0, 3, 19845.0, 150.0).expect("a design");
    let windowed = kaiser::cascade(44100.0, 3, 19845.0, 150.0).expect("a design");
    for mut decimators in [
        Decimators::elliptic(&elliptic.stages).expect("memory"),
        Decimators::windowed(&windowed.stages).expect("memory"),
    ] {
        let mut random = Random(0x7a65_726f);
        for n in 0_u32..1000 {
            if n == 333 || n == 501 {
                decimators.zero();
                assert!(decimators.holds_zero());
            }
            let given = decimators.push(uniform(&mut random, -1.0, 1.0));
            assert_eq!(given.is_some(), n % 8 == 0, "sample {n}");
        }
    }
}

#[test]
fn no_stage_passes_every_sample() {
    let mut decimators = Decimators::elliptic(&[]).expect("memory");
    let mut random = Random(1);
    for _ in 0..100 {
        let x = binades(&mut random, -1000, 1000);
        assert_eq!(decimators.push(x).map(f64::to_bits), Some(x.to_bits()));
    }
    assert!(decimators.holds_zero());
    let mut decimators = Decimators::windowed(&[]).expect("memory");
    assert_eq!(decimators.push(0.5), Some(0.5));
}

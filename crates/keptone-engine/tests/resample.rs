// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The decimators' running stages (docs/MATH.md §11.2, §13.4) against the
//! cascades that `scripts/resample_references.py` ran at 60 digits
//! (`tests/data/resample.txt`): stages of the taps of Kaiser's estimates and of
//! random ones, one to three of them, on inputs drawn uniform, an impulse, of
//! magnitudes from 2⁻²⁰ to 2²⁰ and a constant, every output within the bound
//! that MATH §11.2 gives its running form; the cascades of `keptone-math`'s
//! designs at the defaults, whose steady response to a cosine is the one that
//! their designs give; and the flush of their tiny states, their states set to
//! 0 with their phases kept, and the cascade at M = 1.

mod common;

use common::Random;
use keptone_engine::resample::Decimators;
use keptone_math::kaiser::{Cascade, cascade};
use keptone_math::{MinMax, cos2pi, sin2pi};

/// A case of the references: its stages, its input and its outputs
/// with the bound of their error.
struct Case {
    /// Each stage's taps.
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
                let fields: Vec<u64> = words.map(|word| word.parse().expect("a number")).collect();
                let length = usize::try_from(fields[1]).expect("a length");
                out.push(Case {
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
    Decimators::taps(case.stages.iter().map(Vec::as_slice)).expect("memory")
}

/// The decimators' design at the defaults, 2ᵐ times a host's rate.
fn designed(host: f64, stages: u32) -> Cascade {
    cascade(host, stages, 0.45 * host, 150.0).expect("a design")
}

/// The decimators of a design.
fn running(design: &Cascade) -> Decimators {
    Decimators::new(&design.stages).expect("memory")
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
            assert!(ratio <= 1.0, "case {index}, output {k}: {y:e} against {hi:e}, {ratio}");
            worst = worst.at_least(ratio);
            outputs += 1;
        }
    }
    assert!(
        cases.len() >= 40 && outputs > 5000,
        "{} cases, {outputs} outputs",
        cases.len()
    );
    println!(
        "{} cases, {outputs} outputs, the worst at {worst:.3} of its bound",
        cases.len()
    );
}

/// The steady output of decimators to a cosine of t cycles a host sample, at
/// host samples from 512 on, beyond the length of every design here,
/// against Re(H e^(2πitk)) from the design's response H.
fn steady(decimators: &mut Decimators, factor: u32, turns: f64, response: (f64, f64)) -> f64 {
    let rate = f64::from(factor);
    let mut worst = 0.0_f64;
    for n in 0..(2560 * factor) {
        let phase = (turns / rate) * f64::from(n);
        let Some(y) = decimators.push(cos2pi(phase)) else {
            continue;
        };
        let k = n / factor;
        if k >= 512 {
            let at = turns * f64::from(k);
            let expected = response.0.mul_add(cos2pi(at), -(response.1 * sin2pi(at)));
            worst = worst.at_least((y - expected).abs());
        }
    }
    worst
}

/// The decimators of `keptone-math`'s designs at the defaults, from 44.1 kHz,
/// 48 kHz and 768 kHz at M = 2 and 4, take a cosine in
/// the passband and beyond it as their designs' responses say. The tolerance,
/// 10⁻⁹, lies far above the rounding of the running stages and of the
/// responses, below 10⁻¹² at these signals, and far below what a sample's
/// misalignment would change, at least 10⁻³ at these frequencies.
#[test]
fn designs_run_as_their_responses_say() {
    for host in [44_100.0, 48_000.0, 768_000.0] {
        for stages in [1, 2] {
            let factor = 1_u32 << stages;
            let design = designed(host, stages);
            assert!(design.stages.iter().all(|stage| stage.taps.len() < 512));
            for turns in [1.0 / 48.0, 0.36, 0.45, 0.75] {
                let worst = steady(&mut running(&design), factor, turns, design.response(turns));
                assert!(
                    worst < 1e-9,
                    "{host} Hz, M = {factor}, {turns} cycles a sample: {worst:e}"
                );
            }
        }
    }
}

#[test]
fn tiny_states_are_flushed_to_zero() {
    let design = designed(48_000.0, 2);
    let mut decimators = running(&design);
    assert!(decimators.holds_zero());
    decimators.push(1.0);
    assert!(!decimators.holds_zero());
    // A stage holds its input for its length, and what the first gives reaches the second.
    let mut count = 0;
    while !decimators.holds_zero() {
        if let Some(y) = decimators.push(0.0) {
            assert!(y == 0.0 || y.abs() >= f64::MIN_POSITIVE, "a subnormal output: {y:e}");
        }
        count += 1;
        assert!(count < 1 << 12, "states still not 0 after {count} samples");
    }
    assert!(count > 200, "{count}");
    for _ in 0..64 {
        assert!(decimators.push(0.0).is_none_or(|y| y == 0.0));
    }
    // At a threshold of 0 a stage keeps an input of any size; at binary64's largest every
    // state is 0 once its sample's output is given.
    let faint = f64::MIN_POSITIVE / 4.0;
    let mut kept = running(&design).flushing_below(0.0);
    kept.push(faint);
    assert!(!kept.holds_zero());
    let mut flushed = running(&design);
    flushed.push(faint);
    assert!(flushed.holds_zero());
    let mut never = running(&design).flushing_below(f64::MAX);
    never.push(1.0);
    never.push(0.0);
    assert!(never.holds_zero());
}

/// An input below 2⁻⁵⁰⁰ leaves no state: the stages' rings keep it as 0 once its
/// sample's output is given (MATH §13.4).
#[test]
fn tiny_inputs_leave_no_state() {
    let mut decimators = running(&designed(48_000.0, 2));
    for x in [f64::from_bits((1023 - 501) << 52), -f64::from_bits(1), 1e-160] {
        assert!(decimators.push(x).is_none_or(|y| y.abs() <= x.abs()));
        assert!(decimators.holds_zero(), "{x:e} kept");
    }
}

/// An input just above 2⁻⁵⁰⁰ stays.
#[test]
fn what_stays_is_held() {
    let mut decimators = running(&designed(48_000.0, 2));
    decimators.push(f64::from_bits((1023 - 499) << 52));
    assert!(!decimators.holds_zero());
}

#[test]
fn zero_keeps_each_stage_phase() {
    let mut decimators = running(&designed(44_100.0, 3));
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

#[test]
fn no_stage_passes_every_sample() {
    let mut decimators = Decimators::none();
    let mut random = Random(1);
    for _ in 0..100 {
        let x = binades(&mut random, -1000, 1000);
        assert_eq!(decimators.push(x).map(f64::to_bits), Some(x.to_bits()));
    }
    assert!(decimators.holds_zero());
    let mut decimators = Decimators::new(&[]).expect("memory");
    assert_eq!(decimators.push(0.5), Some(0.5));
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The elliptic halfbands' nome and order against mpmath (docs/MATH.md §11.2,
//! §16): the nome of every passband of `tests/data/halfband.txt`, which
//! `scripts/halfband_references.py` computes from the exact selectivity, within
//! the bound that `halfband::nome` documents, MATH's sweep of 600 transitions
//! among them; the order of the binary64 nome for attenuations from 10⁻³ to
//! 10⁶ dB the least odd number of the exact condition, the defaults' among them;
//! the coefficients against mpmath's through sn, each within the bound that the
//! script writes beside it from rounding analysis, and the stages' delays at 0
//! Hz, the defaults' as MATH §11.2 gives them; and the response of the designs'
//! coefficients rounded to binary64 against mpmath's, at their stopbands' peaks
//! too, every design's stopband attenuated as its order asks, and the stages
//! power complementary; and the cascades' stages and delays, the defaults' as
//! MATH §11.2 gives them, and their responses against their exact designs'.

use std::collections::BTreeMap;

use keptone_math::halfband::{Cascade, cascade, coefficients, delay, nome, order, response};
use keptone_math::{MinMax, log2, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// e^(−π), the nome of 1/√2: below it the nome is the selectivity's own, above
/// it the complement's gives it.
const SWITCH: f64 = 0.043_213_918_263_772_25;

/// The nome's bound: 36.81u of q relatively up to e^(−π), and 2⁻¹⁰⁷⁴ where q
/// is subnormal; ln 2 · |log₂ q| · 6.14u + 1.86u above it; and the larger of
/// the two within 10⁻⁹ of e^(−π), where the selectivity's rounding may take
/// either form.
fn bound(q: f64) -> f64 {
    if q < f64::MIN_POSITIVE {
        return f64::from_bits(1);
    }
    let own = 36.81 * U * q;
    let complement = (core::f64::consts::LN_2 * log2(q).abs()).mul_add(6.14 * U, 1.86 * U) * q;
    if (q - SWITCH).abs() <= 1e-9 * SWITCH {
        own.at_least(complement)
    } else if q < SWITCH {
        own
    } else {
        complement
    }
}

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

fn lines(kind: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    include_str!("data/halfband.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(move |words| words[0] == kind)
}

#[test]
fn nomes_within_their_bound() {
    for kind in ["nome", "sweep"] {
        let (mut worst, mut at, mut largest) = (0.0_f64, 0.0, 0.0_f64);
        let mut count = 0;
        for words in lines(kind) {
            let p = bits(words[1]);
            let reference = (bits(words[2]), bits(words[3]));
            let q = nome(p).expect("a passband of (0, 1/4)");
            let error = ((q - reference.0) - reference.1).abs();
            let limit = bound(reference.0);
            assert!(
                error <= limit,
                "p = {p:e}: q = {q:e} errs by {error:e}, beyond {limit:e}"
            );
            if error / limit > worst {
                (worst, at) = (error / limit, p);
            }
            if reference.0 >= f64::MIN_POSITIVE {
                largest = largest.at_least(error / reference.0);
            }
            count += 1;
        }
        println!(
            "{kind}: the worst {worst:.3} of the bound, at p = {at:e}; the largest relative error {largest:.2e}, over {count}"
        );
    }
}

#[test]
fn orders_are_the_least_odd_numbers() {
    let mut count = 0;
    for words in lines("order") {
        let (p, attenuation) = (bits(words[1]), bits(words[2]));
        let exact: u64 = words[3].parse().expect("an order");
        let distance = bits(words[4]);
        let n = order(nome(p).expect("a passband"), attenuation).expect("an order");
        // Where the exact bound lies within its roundings of an odd number, the
        // order may be that number or the next.
        assert!(
            n == exact || (distance < 1e-10 && n.abs_diff(exact) == 2),
            "p = {p:e}, A = {attenuation}: N = {n}, exactly {exact}"
        );
        count += 1;
    }
    assert!(count >= 100, "{count} orders");
    // The defaults' last stages at 150 dB (MATH §11.2): 25 from 44.1 kHz, 21
    // from 48 kHz, 11 from 96 kHz and 9 from 192 kHz.
    for (passband, rate, expected) in [
        (19845.0, 88200.0, 25),
        (20000.0, 96000.0, 21),
        (20000.0, 192_000.0, 11),
        (20000.0, 384_000.0, 9),
    ] {
        let q = nome(passband / rate).expect("a passband");
        assert_eq!(order(q, 150.0), Some(expected), "{passband} at {rate}");
    }
}

#[test]
fn domains() {
    for p in [0.0, -0.1, 0.25, 0.3, f64::NAN, f64::INFINITY] {
        assert_eq!(nome(p), None, "p = {p}");
    }
    assert_eq!(nome(f64::from_bits(1)), Some(0.0), "k is 0");
    for (q, attenuation) in [
        (1.0, 150.0),
        (-0.1, 150.0),
        (0.5, 0.0),
        (0.5, -3.0),
        (0.5, f64::NAN),
        (f64::NAN, 150.0),
    ] {
        assert_eq!(order(q, attenuation), None, "q = {q}, A = {attenuation}");
    }
    assert_eq!(order(0.0, 150.0), Some(1), "a nome of 0");
    assert_eq!(order(0.5, 1e-300), Some(1), "an attenuation near 0");
    assert_eq!(order(0.5, 1e308), None, "an order beyond 2⁶⁴");
    assert_eq!(order(0.5, f64::MAX), None, "an order beyond 2⁶⁴");
}

/// A coefficient's reference: a, its low part, and its bound in u relatively.
type Reference = (f64, f64, f64);

/// The references' coefficients by design, (p's bits, N).
type Designs = BTreeMap<(u64, u64), Vec<Reference>>;

/// The references' coefficients by design.
fn designs() -> Designs {
    let mut out = Designs::new();
    for words in lines("coefficient") {
        let key = (bits(words[1]).to_bits(), words[2].parse().expect("an order"));
        let index: usize = words[3].parse().expect("an index");
        let entry = out.entry(key).or_default();
        assert_eq!(entry.len() + 1, index, "the coefficients come in order");
        entry.push((bits(words[4]), bits(words[5]), bits(words[6])));
    }
    out
}

#[test]
fn coefficients_within_their_bounds() {
    let (mut worst, mut at) = (0.0_f64, (0.0, 0, 0));
    let mut count = 0;
    for ((p, n), references) in designs() {
        let p = f64::from_bits(p);
        let computed = coefficients(p, n).expect("a design");
        assert_eq!(computed.len(), references.len(), "p = {p}, N = {n}");
        for (c, (&a, &(reference, low, factor))) in computed.iter().zip(&references).enumerate() {
            assert!((0.0..1.0).contains(&a), "p = {p}, N = {n}: a{} = {a}", c + 1);
            let error = ((a - reference) - low).abs();
            let bound = factor * U * reference;
            assert!(
                error <= bound,
                "p = {p}, N = {n}: a{} = {a} errs by {error:e}, beyond {bound:e}",
                c + 1
            );
            if error / bound > worst {
                (worst, at) = (error / bound, (p, n, c + 1));
            }
            count += 1;
        }
    }
    println!(
        "coefficients: the worst {worst:.3} of the bound, at p = {}, N = {}, a{}, over {count}",
        at.0, at.1, at.2
    );
}

#[test]
fn delays_at_zero() {
    let designs = designs();
    let mut count = 0;
    for words in lines("delay") {
        let (p, n): (f64, u64) = (bits(words[1]), words[2].parse().expect("an order"));
        let (reference, low) = (bits(words[3]), bits(words[4]));
        let computed = coefficients(p, n).expect("a design");
        let got = delay(&computed);
        // Each coefficient's error moves its section's delay 2(1 − a)/(1 + a) by
        // 4/(1 + a)² times it, and the mean halves them; the delay's own
        // roundings are within its terms' number and 3 times u of it.
        let mut bound = 0.0;
        for (&(a, _, factor), _) in designs[&(p.to_bits(), n)].iter().zip(&computed) {
            bound += 2.0 * factor * U * a / ((1.0 + a) * (1.0 + a));
        }
        let terms = f64::from(u32::try_from(computed.len()).expect("small"));
        bound += (terms + 3.0) * U * reference;
        let error = ((got - reference) - low).abs();
        assert!(
            error <= bound,
            "p = {p}, N = {n}: delay {got} errs by {error:e}, beyond {bound:e}"
        );
        count += 1;
    }
    assert!(count >= 12, "{count} delays");
    // MATH §11.2: at the defaults (M = 2) the stage delays by 2.75 host samples
    // at 0 Hz from 44.1 kHz, 2.57 from 48 kHz, 1.69 from 96 kHz and 1.43 from 192
    // kHz, each half of its delay in input samples.
    for (passband, rate, n, expected) in [
        (19845.0, 88200.0, 25, 2.75),
        (20000.0, 96000.0, 21, 2.57),
        (20000.0, 192_000.0, 11, 1.69),
        (20000.0, 384_000.0, 9, 1.43),
    ] {
        let host = 0.5 * delay(&coefficients(passband / rate, n).expect("a design"));
        assert!((host - expected).abs() <= 0.005, "{passband} at {rate}: {host}");
    }
}

#[test]
fn coefficient_domains() {
    for (p, n) in [
        (0.2, 2),
        (0.2, 4),
        (0.2, 24),
        (0.2, 0),
        (0.25, 25),
        (0.0, 25),
        (-0.1, 25),
        (f64::NAN, 25),
    ] {
        assert_eq!(coefficients(p, n), None, "p = {p}, N = {n}");
    }
    assert_eq!(coefficients(0.2, 3).map(|c| c.len()), Some(1));
    // N = 1: no section, (1 + z⁻¹)/2, whose stopband's peak, at its edge, is
    // sin² πp, below the condition's 4√q/(1 + 4√q) by some 4q relatively. The
    // search takes the edge 1/2 − p within u/2 of itself relatively, 0.2u at
    // p = 0.1, which moves the power by π sin 2πp times that, 0.4u; the
    // response's 2.73u moves it by 2|H| times that, 1.7u, twice with the bound
    // added to the root; the sums of squares and the root add 0.3u, and
    // sin2pi's 1.46u and the square 0.4u: within 6u of sin² πp.
    assert_eq!(coefficients(0.2, 1), Some(Vec::new()));
    let q = nome(0.1).expect("a passband");
    assert_eq!(order(q, 1.0), Some(1));
    let edge = sin2pi(0.05) * sin2pi(0.05);
    let root = peak(&[], 0.1).sqrt() + response_bound(0);
    assert!(
        (root * root - edge).abs() <= 6.0 * U,
        "{:e} against {edge:e}",
        root * root
    );
    assert!(edge <= 4.0 * q.sqrt() / (1.0 + 4.0 * q.sqrt()));
    assert_eq!(coefficients(0.2, u64::MAX), None, "a design whose memory cannot be had");
    // Δ = 2⁻⁵³: the last coefficient lies within u/2 of 1 and is taken below it.
    let narrowest = coefficients(0.249_999_999_999_999_94, 301).expect("a design");
    assert_eq!(narrowest.last().copied(), Some(1.0 - U), "the last coefficient below 1");
    // Where k² is below binary64's least number the nome is 0 and x = sin z′.
    for (p, n) in [(f64::from_bits(1), 3_u64), (1e-200, 9)] {
        let a = coefficients(p, n).expect("a design");
        assert!(a.iter().all(|a| (0.0..1.0).contains(a)), "p = {p:e}: {a:?}");
    }
    assert_eq!(delay(&[]), 0.5, "path 1's one sample, halved");
}

/// [`response`]'s bound for n coefficients: ((σ + 2)n + 5.46)u/2, σ = 24.2.
fn response_bound(n: usize) -> f64 {
    let n = f64::from(u32::try_from(n).expect("small"));
    26.2_f64.mul_add(n, 5.46) * U / 2.0
}

/// The designs' coefficients as the references round them to binary64,
/// within [0, 1 − u] as `coefficients` keeps them.
fn rounded(designs: &Designs, p: f64, n: u64) -> Vec<f64> {
    designs[&(p.to_bits(), n)]
        .iter()
        .map(|r| r.0.at_most(1.0 - U))
        .collect()
}

#[test]
fn responses_within_their_bound() {
    let designs = designs();
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in lines("response") {
        let (p, n): (f64, u64) = (bits(words[1]), words[2].parse().expect("an order"));
        let a = rounded(&designs, p, n);
        let turns = bits(words[3]);
        let (re, re_lo, im, im_lo) = (bits(words[4]), bits(words[5]), bits(words[6]), bits(words[7]));
        let h = response(&a, turns);
        let error = ((h.0 - re) - re_lo).hypot((h.1 - im) - im_lo);
        let bound = response_bound(a.len());
        assert!(
            error <= bound,
            "p = {p}, N = {n}, t = {turns}: H errs by {error:e}, beyond {bound:e}"
        );
        worst = worst.at_least(error / bound);
        count += 1;
    }
    assert!(count >= 100, "{count} responses");
    println!("responses: the worst {worst:.3} of the bound, over {count}");
}

#[test]
fn stopband_peaks() {
    let designs = designs();
    let mut count = 0;
    for words in lines("peak") {
        let (p, n): (f64, u64) = (bits(words[1]), words[2].parse().expect("an order"));
        let a = rounded(&designs, p, n);
        let (at, power) = (bits(words[3]), bits(words[4]) + bits(words[5]));
        // At the exact peak, |H| is the peak's root within the response's bound.
        let h = response(&a, at);
        let error = (h.0.hypot(h.1) - power.sqrt()).abs();
        assert!(
            error <= response_bound(a.len()),
            "p = {p}, N = {n}: |H| = {} at the peak",
            h.0.hypot(h.1)
        );
        count += 1;
    }
    assert!(count >= 12, "{count} peaks");
}

/// The stopband's peak power of these coefficients over [1/2 − p, 1/2]: a grid
/// of 64 points a coefficient, then a golden-section search of 80 steps about
/// each of its four largest interior points.
fn peak(a: &[f64], p: f64) -> f64 {
    let power = |t: f64| {
        let h = response(a, t);
        h.0.mul_add(h.0, h.1 * h.1)
    };
    let (low, width) = (0.5 - p, p);
    let grid = 64 * a.len() + 64;
    let step = width / f64::from(u32::try_from(grid).expect("small"));
    let values: Vec<f64> = (0..=grid)
        .map(|j| power(step.mul_add(f64::from(u32::try_from(j).expect("small")), low)))
        .collect();
    let mut best = values.iter().copied().fold(0.0, f64::at_least);
    let mut order: Vec<usize> = (1..grid).collect();
    order.sort_by(|&i, &j| values[j].total_cmp(&values[i]));
    let golden = (5.0_f64.sqrt() - 1.0) / 2.0;
    for &j in order.iter().take(4) {
        let index = f64::from(u32::try_from(j).expect("small"));
        let (mut left, mut right) = (step.mul_add(index - 1.0, low), step.mul_add(index + 1.0, low));
        for _ in 0..80 {
            let (c1, c2) = (
                golden.mul_add(-(right - left), right),
                golden.mul_add(right - left, left),
            );
            if power(c1) > power(c2) {
                right = c2;
            } else {
                left = c1;
            }
        }
        best = best.at_least(power(f64::midpoint(left, right)));
    }
    best
}

#[test]
fn designs_meet_their_attenuation() {
    let mut count = 0;
    for p in [
        19845.0 / 88200.0,
        20000.0 / 96000.0,
        20000.0 / 192_000.0,
        20000.0 / 384_000.0,
        0.01,
        0.249,
    ] {
        for attenuation in [20.0, 60.0, 100.0, 150.0, 200.0] {
            let n = order(nome(p).expect("a passband"), attenuation).expect("an order");
            let a = coefficients(p, n).expect("a design");
            let root = peak(&a, p).sqrt() + response_bound(a.len());
            let limit = 10.0_f64.powf(-attenuation / 10.0);
            assert!(
                root * root <= limit,
                "p = {p}, A = {attenuation}: N = {n}, peak {:e}",
                root * root
            );
            count += 1;
        }
    }
    println!("designs: {count} meet their attenuation");
}

#[test]
fn power_complementary() {
    // |H(t)|² + |H(1/2 − t)|² = 1 for any real coefficients, the paths being
    // allpass: within 2δ(|H(t)| + |H(1/2 − t)|) + 2δ², δ the response's bound,
    // and 6u for the sum's own roundings, hypot's 1 ulp a size twice and two.
    for (passband, size) in [(19845.0 / 88200.0, 25), (0.25 - 1e-6, 99)] {
        let design = coefficients(passband, size).expect("a design");
        let delta = response_bound(design.len());
        for step in 0..=200 {
            let turns = 0.25 * f64::from(step) / 200.0;
            let (low, high) = (response(&design, turns), response(&design, 0.5 - turns));
            let (lower, upper) = (low.0.hypot(low.1), high.0.hypot(high.1));
            let sum = lower.mul_add(lower, upper * upper);
            let bound = 2.0 * delta * (lower + upper) + 2.0 * delta * delta + 6.0 * U;
            assert!((sum - 1.0).abs() <= bound, "p = {passband}, t = {turns}: {sum}");
        }
    }
}

#[test]
fn cascades() {
    let mut count = 0;
    for words in lines("cascade") {
        let stages: u32 = words[1].parse().expect("a number of stages");
        let (rate, passband, attenuation) = (bits(words[2]), bits(words[3]), bits(words[4]));
        let (reference, low, bound) = (bits(words[5]), bits(words[6]), bits(words[7]));
        let orders: Vec<usize> = words[8..].iter().map(|w| w.parse().expect("an order")).collect();
        let design = cascade(rate, stages, passband, attenuation).expect("a cascade");
        let sizes: Vec<usize> = design.stages.iter().map(|a| 2 * a.len() + 1).collect();
        assert_eq!(sizes, orders, "{rate} Hz, {stages} stages");
        let error = ((design.delay - reference) - low).abs();
        assert!(
            error <= bound,
            "{rate} Hz, {stages} stages: delay {} errs by {error:e}, beyond {bound:e}",
            design.delay
        );
        count += 1;
    }
    assert!(count >= 9, "{count} cascades");
    // MATH §11.2: at the defaults (M = 2) the decimators delay by 3, 3, 2 and 1
    // whole host samples from 44.1, 48, 96 and 192 kHz.
    for (rate, passband, whole) in [
        (44100.0, 19845.0, 3.0),
        (48000.0, 20000.0, 3.0),
        (96000.0, 20000.0, 2.0),
        (192_000.0, 20000.0, 1.0),
    ] {
        let design = cascade(rate, 1, passband, 150.0).expect("a cascade");
        assert_eq!(
            design.whole_delay().to_bits(),
            f64::to_bits(whole),
            "{rate} Hz: {}",
            design.delay
        );
    }
    // No stage: an empty cascade without delay; a passband at or above half the
    // host's rate refused where there is a stage.
    let empty = cascade(48000.0, 0, 30000.0, 150.0).expect("no stage");
    assert!(empty.stages.is_empty() && empty.delay == 0.0);
    for passband in [24000.0, 30000.0] {
        assert_eq!(cascade(48000.0, 1, passband, 150.0), None, "{passband}");
    }
    assert_eq!(cascade(48000.0, 2, 20000.0, 0.0), None, "no attenuation");
    // A tie goes to the even whole number.
    for (value, whole) in [(2.5, 2.0), (3.5, 4.0), (-0.5, -0.0)] {
        let tie = Cascade {
            stages: Vec::new(),
            delay: value,
        };
        assert_eq!(tie.whole_delay().to_bits(), f64::to_bits(whole), "{value}");
    }
}

#[test]
fn cascade_responses() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in lines("cascaderesponse") {
        let stages: u32 = words[1].parse().expect("a number of stages");
        let (rate, passband, attenuation) = (bits(words[2]), bits(words[3]), bits(words[4]));
        let turns = bits(words[5]);
        let (re, re_lo, im, im_lo) = (bits(words[6]), bits(words[7]), bits(words[8]), bits(words[9]));
        let tolerance = bits(words[10]);
        let h = cascade(rate, stages, passband, attenuation)
            .expect("a cascade")
            .response(turns);
        let error = ((h.0 - re) - re_lo).hypot((h.1 - im) - im_lo);
        assert!(
            error <= tolerance,
            "{rate} Hz, {stages} stages, t = {turns}: errs by {error:e}, beyond {tolerance:e}"
        );
        worst = worst.at_least(error / tolerance);
        count += 1;
    }
    assert!(count >= 63, "{count} responses");
    println!("cascades' responses: the worst {worst:.3} of the tolerance, over {count}");
    let none = cascade(48000.0, 0, 20000.0, 150.0).expect("no stage").response(0.3);
    assert_eq!(
        (none.0.to_bits(), none.1.to_bits()),
        (1.0_f64.to_bits(), 0.0_f64.to_bits()),
        "no stage"
    );
}

/// The bound of a product of stages' responses (MATH §11.2), as this test forms
/// it from the stages' responses as computed and their bounds: the product of
/// the Mⱼ = |Ĥⱼ| + bⱼ, |Ĥⱼ| taken at most |re| + |im|, times the sum of bⱼ over
/// Mⱼ and (m − 1)p, times 1 + 2mp, raised by 2(4m + 8)u.
fn product_bound(factors: &[((f64, f64), f64)]) -> f64 {
    let product = 2.01 * U;
    let sizes: Vec<f64> = factors.iter().map(|&(h, b)| h.0.abs() + h.1.abs() + b).collect();
    let most: f64 = sizes.iter().product();
    let share: f64 = factors.iter().zip(&sizes).map(|(&(_, b), &m)| b / m).sum();
    let count = f64::from(u32::try_from(factors.len()).expect("few stages"));
    most * (share + (count - 1.0) * product) * (1.0 + 2.0 * count * product) * (1.0 + 2.0 * (4.0 * count + 8.0) * U)
}

#[test]
fn a_cascade_of_one_stage_bounds_its_response() {
    // Each response of the references as a cascade of its one stage, at twice
    // the frequency, which the cascade halves for its last stage: the same
    // bits as the stage's, within the cascade's bound.
    let designs = designs();
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in lines("response") {
        let (p, n): (f64, u64) = (bits(words[1]), words[2].parse().expect("an order"));
        let a = rounded(&designs, p, n);
        let turns = bits(words[3]);
        let (re, re_lo, im, im_lo) = (bits(words[4]), bits(words[5]), bits(words[6]), bits(words[7]));
        let single = Cascade {
            stages: vec![a.clone()],
            delay: 0.0,
        };
        let h = single.response(2.0 * turns);
        let alone = response(&a, turns);
        assert_eq!((h.0.to_bits(), h.1.to_bits()), (alone.0.to_bits(), alone.1.to_bits()));
        let error = ((h.0 - re) - re_lo).hypot((h.1 - im) - im_lo);
        let bound = single.bound(2.0 * turns);
        assert!(
            error <= bound && bound >= response_bound(a.len()),
            "p = {p}, N = {n}, t = {turns}: {error:e} beyond {bound:e}"
        );
        worst = worst.at_least(error / bound);
        count += 1;
    }
    assert!(count >= 100, "{count} responses");
    println!("one stage's cascades: the worst {worst:.3} of the bound, over {count}");
}

#[test]
fn a_cascade_s_bound_is_the_one_math_gives() {
    for (rate, stages, passband) in [
        (44_100.0, 1, 19_845.0),
        (48_000.0, 2, 20_000.0),
        (96_000.0, 3, 20_000.0),
        (8_000.0, 5, 3_600.0),
    ] {
        let c = cascade(rate, stages, passband, 150.0).expect("a cascade");
        for frequency in [0.0, 1000.0, 0.8 * passband, 0.3 * rate, 0.75 * rate] {
            let turns = frequency / rate;
            let mut scale = 0.5;
            let factors: Vec<((f64, f64), f64)> = c
                .stages
                .iter()
                .rev()
                .map(|stage| {
                    let h = response(stage, turns * scale);
                    scale *= 0.5;
                    (h, response_bound(stage.len()))
                })
                .collect();
            let expected = product_bound(&factors);
            let got = c.bound(turns);
            assert!(
                (got - expected).abs() <= 8.0 * U * expected,
                "{rate} Hz, {stages} stages, {frequency} Hz: {got:e} against {expected:e}"
            );
        }
    }
    let none = cascade(48_000.0, 0, 20_000.0, 150.0).expect("no stage");
    assert_eq!(none.bound(0.3).to_bits(), 0.0_f64.to_bits());
}

/// A cascade's slope (MATH §11.2), as this test forms it: the sum over its
/// stages, the last at half the host's frequency and each before it at half
/// the next's, of π(1 + Σ 2(1 + |a|)/|1 − |a||), raised by 2cu, c = 8 +
/// Σ(n + 8).
fn slope_of(stages: &[Vec<f64>]) -> f64 {
    let (mut total, mut scale, mut count) = (0.0, 0.5, 8.0);
    for stage in stages.iter().rev() {
        let delays: f64 = stage
            .iter()
            .map(|&a| 2.0 * (1.0 + a.abs()) / (1.0 - a.abs()).abs())
            .sum();
        total += scale * core::f64::consts::PI * (1.0 + delays);
        scale *= 0.5;
        count += f64::from(u32::try_from(stage.len()).expect("few coefficients")) + 8.0;
    }
    total * (1.0 + 2.0 * count * U)
}

#[test]
fn a_cascade_s_slope_is_the_one_math_gives() {
    for (rate, stages, passband) in [
        (44_100.0, 1, 19_845.0),
        (48_000.0, 2, 20_000.0),
        (96_000.0, 3, 20_000.0),
        (8_000.0, 5, 3_600.0),
    ] {
        let c = cascade(rate, stages, passband, 150.0).expect("a cascade");
        let (got, expected) = (c.slope(), slope_of(&c.stages));
        assert!(
            (got - expected).abs() <= 8.0 * U * expected,
            "{rate} Hz, {stages} stages: {got:e} against {expected:e}"
        );
    }
    // Coefficients beyond the designs': a section of |a| above 1 is still
    // allpass on the circle, and one of |a| = 1 has no bound.
    let wide = Cascade {
        stages: vec![vec![0.5, -1.5, 3.0], vec![]],
        delay: 0.0,
    };
    let (got, expected) = (wide.slope(), slope_of(&wide.stages));
    assert!(
        (got - expected).abs() <= 8.0 * U * expected,
        "{got:e} against {expected:e}"
    );
    for a in [1.0, -1.0, f64::NAN, f64::INFINITY] {
        let edge = Cascade {
            stages: vec![vec![0.5, a]],
            delay: 0.0,
        };
        assert_eq!(edge.slope(), f64::INFINITY, "{a}");
    }
    let none = cascade(48_000.0, 0, 20_000.0, 150.0).expect("no stage");
    assert_eq!(none.slope().to_bits(), 0.0_f64.to_bits());
}

#[test]
fn a_cascade_s_slope_bounds_its_response_s_differences() {
    // Over steps of h = 2⁻²⁰ of a turn from dyadic frequencies, so that t + h
    // is exact: |Ĥ(t + h) − Ĥ(t)| at most h times the slope and both
    // responses' bounds, at every 64th of a turn and in the transition band,
    // where the group delay peaks.
    let step = f64::from_bits((1023 - 20) << 52);
    let mut closest = 0.0_f64;
    for (rate, stages, passband) in [
        (44_100.0, 1, 19_845.0),
        (48_000.0, 2, 20_000.0),
        (96_000.0, 3, 20_000.0),
    ] {
        let c = cascade(rate, stages, passband, 150.0).expect("a cascade");
        let slope = c.slope();
        for i in 0..2048_u32 {
            let turns = f64::from(i) / 4096.0;
            let (a, b) = (c.response(turns), c.response(turns + step));
            let moved = (b.0 - a.0).hypot(b.1 - a.1);
            let allowed = step.mul_add(slope, c.bound(turns) + c.bound(turns + step));
            assert!(moved <= allowed, "{rate} Hz at {turns}: {moved:e} beyond {allowed:e}");
            closest = closest.at_least(moved / (step * slope));
        }
    }
    println!("the responses' differences reach {closest:.3} of the slopes");
}

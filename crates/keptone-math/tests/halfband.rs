// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The elliptic halfbands' nome and order against mpmath (docs/MATH.md §11.2,
//! §16): the nome of every passband of `tests/data/halfband.txt`, which
//! `scripts/halfband_references.py` computes from the exact selectivity, within
//! the bound that `halfband::nome` documents, MATH's sweep of 600 transitions
//! among them; the order of the binary64 nome for attenuations from 10⁻³ to
//! 10⁶ dB the least odd number of the exact condition, the defaults' among them;
//! and the coefficients against mpmath's through sn, each within the bound that
//! the script writes beside it from rounding analysis, and the stages' delays at
//! 0 Hz, the defaults' as MATH §11.2 gives them.

use std::collections::BTreeMap;

use keptone_math::halfband::{coefficients, delay, nome, order};
use keptone_math::log2;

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
        own.max(complement)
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
                largest = largest.max(error / reference.0);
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
    assert_eq!(order(0.0, 150.0), Some(3), "a nome of 0");
    assert_eq!(order(0.5, 1e-300), Some(3), "an attenuation near 0");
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
        (0.2, 1),
        (0.2, 0),
        (0.25, 25),
        (0.0, 25),
        (-0.1, 25),
        (f64::NAN, 25),
    ] {
        assert_eq!(coefficients(p, n), None, "p = {p}, N = {n}");
    }
    assert_eq!(coefficients(0.2, 3).map(|c| c.len()), Some(1));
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

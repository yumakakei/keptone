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
//! among them; and the order of the binary64 nome for attenuations from 10⁻³ to
//! 10⁶ dB the least odd number of the exact condition, the defaults' among them.

use keptone_math::halfband::{nome, order};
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

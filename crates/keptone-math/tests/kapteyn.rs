// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The Kapteyn coefficients against mpmath (docs/MATH.md §16): for n up to
//! 2000 and β on a grid, within 10⁻¹⁵ absolute of aₙ(β) = 2Jₙ(nβ)/(nβ), as
//! `scripts/kapteyn_references.py` computes it (`tests/data/kapteyn.txt`). The
//! DFT is measured up to β = 0.95, and the table of the defaults
//! (`feedback.series_beta_max` = 0.8, `feedback.series_epsilon` = 2⁻⁵³) at
//! points of its domain between those it was built from and at its end. The
//! same references hold Kapteyn's inequality and the tail bound to account.
//!
//! The sums of sines of [`series`] are measured against mpmath's
//! (`tests/data/series.txt`, from the same script) within their bound, and the
//! series of the table, summed so, against the point form of §9.4 (MATH §16,
//! "Series vs point solution").

mod common;

use core::f64::consts::TAU;
use std::collections::BTreeMap;

use common::{SplitMix64, ulp};
use keptone_math::kapteyn::{Table, coefficients, omega, series, tail_bound, terms};
use keptone_math::kepler::{DEFAULT_MAX_ITERATIONS, solve};
use keptone_math::{MinMax, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// ε = 2⁻⁵³, the default of `feedback.series_epsilon`.
const EPSILON: f64 = f64::EPSILON / 2.0;

/// The largest n of the references.
const LARGEST: usize = 2000;

/// The references by β: aₙ for n from 1, those below 10⁻²⁰ left out, as 0.
fn references() -> BTreeMap<u64, Vec<f64>> {
    let mut by_beta: BTreeMap<u64, Vec<f64>> = BTreeMap::new();
    let bits = |word: &str| u64::from_str_radix(word, 16).expect("hexadecimal bits");
    for line in include_str!("data/kapteyn.txt").lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        let n: usize = words[1].parse().expect("n");
        let values = by_beta.entry(bits(words[0])).or_default();
        assert_eq!(values.len() + 1, n, "the references come in order of n");
        values.push(f64::from_bits(bits(words[2])));
    }
    by_beta
}

/// The largest |computed − reference| over n up to 2000, and the n.
fn worst(computed: &[f64], reference: &[f64]) -> (f64, usize) {
    let mut worst = (0.0_f64, 0);
    for n in 0..LARGEST {
        let expected = reference.get(n).copied().unwrap_or(0.0);
        let got = computed.get(n).copied().unwrap_or(0.0);
        let error = (got - expected).abs();
        if error > worst.0 {
            worst = (error, n + 1);
        }
    }
    worst
}

#[test]
fn tables_refuse_only_what_no_memory_holds() {
    // β ≥ 1, where the tail does not shrink, and ε ≤ 0, which asks for every term.
    assert!(Table::new(1.0, EPSILON).is_none());
    assert!(Table::new(0.5, 0.0).is_none());
    // Just below 1 the terms pass the largest u64, and a DFT of 2⁶³ phases
    // asks for more memory than any address space holds.
    assert!(Table::new(1.0 - EPSILON, EPSILON).is_none());
    assert!(coefficients(0.5, u64::MAX, 8).is_none());
    assert!(coefficients(0.5, 1, 1 << 63).is_none());
    // The DFT takes four phases a term at least, however few points are asked.
    let [few, all] = [8, 400].map(|points| coefficients(0.5, 100, points).expect("coefficients"));
    assert!(few.len() == all.len() && few.iter().zip(&all).all(|(a, b)| (a - b).abs() <= 1e-15));
}

#[test]
fn dft_within_1e_15() {
    let count = u64::try_from(LARGEST).expect("small");
    for (bits, reference) in references() {
        let beta = f64::from_bits(bits);
        let needed = terms(beta, EPSILON).expect("β < 1");
        let points = needed.max(2000) * 4;
        let computed = coefficients(beta, count, points).expect("the DFT");
        let (error, n) = worst(&computed, &reference);
        println!("DFT at beta = {beta}: N_K {needed}, worst error {error:.3e} at n = {n}");
        assert!(error <= 1e-15, "beta = {beta}: {error:e} at n = {n}");
    }
}

#[test]
fn the_table_s_derivatives_satisfy_bessel_s_equation() {
    // u = Jₙ(nβ) = (nβ/2)aₙ(β) satisfies β²u″ + βu′ + n²(β² − 1)u = 0, so
    // that β²aₙ″ + 3βaₙ′ + aₙ + n²(β² − 1)aₙ = 0; and aₙ′ is the slope of aₙ. The
    // coefficients of the table's series carry errors of some 10⁻¹⁸ (docs/MATH.md
    // §9.5), which the derivatives weigh by their index squared and by its fourth
    // power.
    let table = Table::new(0.8, 0.5 * f64::EPSILON).expect("the defaults");
    let mut out = vec![0.0; table.len()];
    let mut worst = [0.0_f64; 2];
    for step in 1..=79_u32 {
        let beta = f64::from(step) / 100.0;
        table.coefficients(beta, &mut out).expect("within the table");
        for (n, &value) in (1..=table.len()).zip(&out) {
            let [a, slope, curvature] = table.derivatives(n, beta).expect("within the table");
            assert_eq!(a.to_bits(), value.to_bits(), "a{n} at {beta}");
            let square = f64::from(u32::try_from(n * n).expect("a small square"));
            let terms = [
                beta * beta * curvature,
                3.0 * beta * slope,
                a,
                square * (beta * beta - 1.0) * a,
            ];
            let size: f64 = terms.iter().map(|term| term.abs()).sum();
            let rest = terms.iter().sum::<f64>().abs();
            worst[0] = worst[0].at_least(rest);
            assert!(rest <= 1e-10 + 1e-10 * size, "a{n} at {beta}: {rest:e} of {size:e}");
            if step % 10 == 5 {
                let near = [beta - 1e-4, beta + 1e-4].map(|beta| table.derivatives(n, beta).expect("within")[0]);
                let error = ((near[1] - near[0]) / 2e-4 - slope).abs();
                // The difference's third derivative, h²aₙ‴/6, and its roundings.
                let bound = 1e-8 * square.sqrt() * (1.0 + slope.abs()) + 1e-10;
                worst[1] = worst[1].at_least(error / bound);
                assert!(error <= bound, "a{n}'s slope at {beta}: {error:e} > {bound:e}");
            }
        }
    }
    println!(
        "the equation within {:e}, the slopes within {:.3} of their bound",
        worst[0], worst[1]
    );
    assert!(table.derivatives(0, 0.5).is_none() && table.derivatives(table.len() + 1, 0.5).is_none());
    assert!(table.derivatives(1, 0.81).is_none() && table.derivatives(1, -0.1).is_none());
    // a₁ is 1 at β = 0, where every other aₙ is 0, and flat.
    let first = table.derivatives(1, 0.0).expect("a₁");
    assert!((first[0] - 1.0).abs() < 1e-15 && first[1].abs() < 1e-12, "{first:?}");
}

#[test]
fn table_within_1e_15() {
    let table = Table::new(0.8, EPSILON).expect("the table of the defaults");
    println!(
        "the table of the defaults: {} coefficients, {} Chebyshev coefficients",
        table.len(),
        table.size()
    );
    let mut out = vec![0.0; LARGEST];
    for (bits, reference) in references() {
        let beta = f64::from_bits(bits);
        if beta > table.beta_max() {
            assert_eq!(table.coefficients(beta, &mut out), None, "beta = {beta} is outside");
            continue;
        }
        let held = table.coefficients(beta, &mut out).expect("in the domain");
        let (error, n) = worst(&out, &reference);
        println!("table at beta = {beta}: {held} coefficients, worst error {error:.3e} at n = {n}");
        assert!(error <= 1e-15, "beta = {beta}: {error:e} at n = {n}");
    }
}

#[test]
fn kapteyn_inequality_and_the_tail_bound() {
    for (bits, reference) in references() {
        let beta = f64::from_bits(bits);
        let bound_omega = omega(beta);
        let mut power = 1.0;
        for (k, &a) in reference.iter().enumerate() {
            power *= bound_omega;
            let n = f64::from(u32::try_from(k + 1).expect("small"));
            assert!(
                a.abs() <= 2.0 * power / (n * beta),
                "Kapteyn's inequality at beta = {beta}, n = {n}"
            );
        }
        // The tail beyond n, from the references; those left out add below 10⁻²⁰ each.
        let left_out = 1e-20 * f64::from(u32::try_from(LARGEST - reference.len()).expect("small"));
        for n in [0_usize, 1, 2, 5, 10, 50, 100, 300] {
            if n >= reference.len() {
                break;
            }
            let tail: f64 = reference[n..].iter().map(|a| a.abs()).sum::<f64>() + left_out;
            let bound = tail_bound(beta, u64::try_from(n).expect("small"));
            assert!(tail <= bound, "beta = {beta}, n = {n}: tail {tail:e} > bound {bound:e}");
        }
    }
    // N_K of the defaults: 366, as the same bound gives it at 40 digits in mpmath.
    assert_eq!(terms(0.8, EPSILON), Some(366));
}

/// [`series`]'s bound for these coefficients: u(8.8A + 3.5B) and (N + 1)·2⁻¹⁰⁷⁴,
/// above its (N + 1)·2⁻¹⁰⁷⁵ for the underflows, with A = Σ n|cₙ| and B = Σ|cₙ|
/// raised by 2⁻⁴⁰ of themselves for their own roundings here, below Nu of them
/// for the N of these tests.
fn series_bound(c: &[f64]) -> f64 {
    let (mut a, mut b) = (0.0_f64, 0.0_f64);
    for (n, &x) in (1_u32..).zip(c) {
        a = f64::from(n).mul_add(x.abs(), a);
        b += x.abs();
    }
    let count = f64::from(u32::try_from(c.len()).expect("small"));
    U * 8.8_f64.mul_add(a, 3.5 * b) * (1.0 + 2.0_f64.powi(-40)) + (count + 1.0) * f64::from_bits(1)
}

/// The N coefficients as `scripts/kapteyn_references.py`'s
/// `series_coefficients` makes them: vₙ uniform on [−1, 1) from `SplitMix64`, of random sign (kind 0),
/// positive (1) or of alternating signs from + (2), times decayⁿ⁻¹, each power
/// and product rounded.
fn sum_coefficients(seed: u64, count: usize, kind: u32, decay: f64) -> Vec<f64> {
    let mut random = SplitMix64(seed);
    let mut scale = 1.0;
    (1..=count)
        .map(|n| {
            let v = -1.0 + 2.0 * random.unit();
            let v = match kind {
                0 => v,
                1 => v.abs(),
                _ if n % 2 == 1 => v.abs(),
                _ => -v.abs(),
            };
            let c = v * scale;
            scale *= decay;
            c
        })
        .collect()
}

#[test]
fn sums_of_sines_within_their_bound() {
    let bits = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    let (mut worst, mut at, mut count) = (0.0_f64, String::new(), 0_u32);
    for line in include_str!("data/series.txt").lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        let seed: u64 = words[0].parse().expect("a seed");
        let size: usize = words[1].parse().expect("N");
        let kind: u32 = words[2].parse().expect("a kind");
        let (decay, turns) = (bits(words[3]), bits(words[4]));
        let (high, low) = (bits(words[5]), bits(words[6]));
        let c = sum_coefficients(seed, size, kind, decay);
        let sum = series(&c, turns);
        let error = ((sum - high) - low).abs();
        let bound = series_bound(&c);
        assert!(error <= bound, "{line}: {sum:e} errs by {error:e}, beyond {bound:e}");
        if error / bound > worst {
            (worst, at) = (error / bound, line.to_owned());
        }
        // Exact where the sum is: without coefficients, or at a multiple of a
        // half turn.
        let r = turns - turns.round_ties_even();
        if size == 0 || (2.0 * r).fract() == 0.0 {
            assert_eq!(sum, 0.0, "{line}");
        }
        count += 1;
    }
    println!("sums of sines: the worst {worst:.3} of the bound, at {at}, over {count} references");
}

/// MATH §16, "Series vs point solution": the series of the table of the
/// defaults, summed to its N by [`series`] without a taper, against §9.4's
/// point form, at the references' βs up to 0.8, of both signs, and at Φ on a
/// grid and at random. A negative β sums the coefficients (−1)ⁿ⁺¹aₙ(|β|) and
/// takes −sin Θ half a turn away (§9.5). The bound: the table's errors against
/// `kapteyn.txt` and the references' own, half an ulp and 10⁻²⁰ for each
/// coefficient they leave out; the tail beyond N ([`tail_bound`]); the sum's
/// ([`series`]); and the point form's, Kepler's residual 4u max(1, |Φ|) over
/// 1 − β, the least slope of Θ − β sin Θ, and sin2pi's 1.46u.
#[test]
fn the_series_is_the_point_form() {
    let table = Table::new(0.8, EPSILON).expect("the table of the defaults");
    let mut out = vec![0.0; table.len()];
    let mut random = SplitMix64(0x7365_7269_6573);
    let mut phases: Vec<f64> = (-32..=32).map(|k| f64::from(k) / 64.0).collect();
    phases.extend((0..16).map(|_| random.unit() - 0.5));
    let (mut worst, mut at, mut count) = (0.0_f64, (0.0, 0.0), 0_u32);
    for (bits, reference) in references() {
        let beta = f64::from_bits(bits);
        if beta > table.beta_max() {
            continue;
        }
        let held = table.coefficients(beta, &mut out).expect("in the domain");
        let ours = &out[..held];
        let alternating: Vec<f64> = ours
            .iter()
            .zip([1.0, -1.0].iter().cycle())
            .map(|(a, s)| a * s)
            .collect();
        let mut table_error = 0.0;
        for (n, &a) in ours.iter().enumerate() {
            let (expected, own) = reference.get(n).map_or((0.0, 1e-20), |&r| (r, 0.5 * ulp(r)));
            table_error += (a - expected).abs() + own;
        }
        let tail = tail_bound(beta, u64::try_from(held).expect("small"));
        let sum = series_bound(ours);
        for &phi in &phases {
            for (coefficients, shift, sign) in [(ours, 0.0, 1.0), (&alternating[..], 0.5, -1.0)] {
                let point = sign * sin2pi(solve(phi - shift, beta, DEFAULT_MAX_ITERATIONS).turns);
                let r = (phi - shift) - (phi - shift).round_ties_even();
                let kepler = 4.0 * U * (TAU * r.abs()).at_least(1.0) / (1.0 - beta) + 1.46 * U;
                let bound = table_error + tail + sum + kepler;
                let difference = (series(coefficients, phi) - point).abs();
                assert!(
                    difference <= bound,
                    "beta = {}, phi = {phi}: {difference:e} beyond {bound:e}",
                    sign * beta
                );
                if difference / bound > worst {
                    (worst, at) = (difference / bound, (sign * beta, phi));
                }
                count += 1;
            }
        }
    }
    println!(
        "the series against the point form: the worst {worst:.3} of the bound, at beta = {}, phi = {}, over \
         {count} points",
        at.0, at.1
    );
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The discrete Fourier transform against mpmath (docs/MATH.md §12.6, §16):
//! real and complex inputs from N = 1 to 2¹⁶ within ((1 + η)ᵗ − 1)‖y‖₂ in
//! the 2-norm, the bins that `scripts/fft_references.py` computes at 200 bits
//! (`tests/data/fft.txt`), every one up to N = 1024 and 64 beyond, whose error
//! is then a part of the whole's; and the transforms that are exact. And the
//! first bins of a transform of any length (§12.7) against the plain sum in
//! mpmath at 200 bits (`tests/data/bins.txt`), within the bound they come with;
//! real data's bins those of their complex form within both bounds; a power of two's
//! within both bounds of the transform's; the bound the one MATH gives, from
//! the transforms of the chirped input and of the chirp recomputed here; and
//! the inputs and counts that give nothing, or no bound.

mod common;

use common::SplitMix64;
use keptone_math::fft::{bins, real, real_bins, transform};
use keptone_math::{MinMax, cos2pi, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// η of MATH §12.6, a stage's rounding relative to its result in the 2-norm:
/// 4.457u, as `scripts/rounding_bounds.py` computes it, raised.
const ETA: f64 = 4.01 * U;

/// x₀ to x_(N − 1) as `scripts/fft_references.py` makes them: uniform on
/// [−1, 1) from `SplitMix64`, real (kind 0) or complex (1), the real part of
/// each drawn before its imaginary part.
fn inputs(seed: u64, n: usize, kind: u32) -> Vec<(f64, f64)> {
    let mut random = SplitMix64(seed);
    (0..n)
        .map(|_| {
            let re = -1.0 + 2.0 * random.unit();
            let im = if kind == 1 { -1.0 + 2.0 * random.unit() } else { 0.0 };
            (re, im)
        })
        .collect()
}

/// One input of the references: its seed, N, kind, the 2-norm of its
/// transform, and its bins as k, the real and the imaginary part, each a
/// double-double.
struct Case {
    seed: u64,
    n: usize,
    kind: u32,
    norm: f64,
    bins: Vec<(usize, [f64; 4])>,
}

fn cases() -> Vec<Case> {
    let bits = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    let mut out: Vec<Case> = Vec::new();
    for line in include_str!("data/fft.txt").lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        if words[0] == "input" {
            out.push(Case {
                seed: words[1].parse().expect("a seed"),
                n: words[2].parse().expect("N"),
                kind: words[3].parse().expect("a kind"),
                norm: bits(words[4]) + bits(words[5]),
                bins: Vec::new(),
            });
        } else {
            let k = words[0].parse().expect("a bin");
            let parts = [bits(words[1]), bits(words[2]), bits(words[3]), bits(words[4])];
            out.last_mut().expect("an input first").bins.push((k, parts));
        }
    }
    out
}

#[test]
fn transforms_within_their_bound() {
    let (mut worst, mut at) = (0.0_f64, 0_usize);
    let mut count = 0;
    for case in cases() {
        let data = inputs(case.seed, case.n, case.kind);
        let y = transform(&data).expect("a power of two");
        // The norm of a transform's errors at the bins that it gives.
        let error_of = |y: &[(f64, f64)]| {
            let mut squares = 0.0;
            for &(k, [re, re_lo, im, im_lo]) in case.bins.iter().filter(|(k, _)| *k < y.len()) {
                let (dr, di) = ((y[k].0 - re) - re_lo, (y[k].1 - im) - im_lo);
                squares += dr.mul_add(dr, di * di);
            }
            f64::sqrt(squares)
        };
        let t = f64::from(case.n.trailing_zeros());
        let bound = t * ETA / (1.0 - t * ETA) * case.norm;
        let error = error_of(&y);
        assert!(
            error <= bound,
            "N = {}, kind {}: {error:e} beyond {bound:e}",
            case.n,
            case.kind
        );
        if bound > 0.0 && error / bound > worst {
            (worst, at) = (error / bound, case.n);
        }
        if case.kind == 0 {
            let half = real(&data.iter().map(|x| x.0).collect::<Vec<_>>()).expect("a power of two");
            assert_eq!(half.len(), case.n / 2 + 1, "N = {}", case.n);
            let error = error_of(&half);
            assert!(error <= bound, "N = {}, real: {error:e} beyond {bound:e}", case.n);
        }
        count += 1;
    }
    assert_eq!(count, 34, "two kinds of input at N = 2⁰ to 2¹⁶");
    println!("transforms: the worst {worst:.3} of the bound, at N = {at}, over {count} inputs");
}

#[test]
fn exact_transforms() {
    // One number is its own transform.
    assert_eq!(transform(&[(0.3, -0.7)]), Some(vec![(0.3, -0.7)]));
    assert_eq!(real(&[0.3]), Some(vec![(0.3, 0.0)]));
    for t in 1..=12 {
        let n = 1_usize << t;
        // An impulse at 0: every bin 1.
        let mut impulse = vec![(0.0, 0.0); n];
        impulse[0] = (1.0, 0.0);
        let y = transform(&impulse).expect("a power of two");
        assert!(
            y.iter().all(|&(re, im)| (re - 1.0).hypot(im) <= 1e-14),
            "the impulse at N = {n}"
        );
        // A constant c: N c at 0, 0 elsewhere.
        let c = (0.375, -1.25);
        let y = transform(&vec![c; n]).expect("a power of two");
        let size = f64::from(u32::try_from(n).expect("small"));
        let apart = (y[0].0 - size * c.0).hypot(y[0].1 - size * c.1);
        assert!(apart <= 1e-14 * size, "the constant at N = {n}");
        assert!(
            y[1..].iter().all(|&(re, im)| re.hypot(im) <= 1e-14 * size),
            "the constant at N = {n}"
        );
    }
    // Only powers of two.
    for n in [0, 3, 5, 6, 7, 12, 1000] {
        assert_eq!(transform(&vec![(1.0, 0.0); n]), None, "N = {n}");
        assert_eq!(real(&vec![1.0; n]), None, "N = {n}");
    }
}

/// One input of the first bins' references: its seed, N, kind, K, and the
/// bins written as k and the real and the imaginary part, each a
/// double-double.
struct BinCase {
    seed: u64,
    n: usize,
    kind: u32,
    count: usize,
    bins: Vec<(usize, [f64; 4])>,
}

fn bin_cases() -> Vec<BinCase> {
    let bits = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    let mut out: Vec<BinCase> = Vec::new();
    for line in include_str!("data/bins.txt").lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        if words[0] == "input" {
            out.push(BinCase {
                seed: words[1].parse().expect("a seed"),
                n: words[2].parse().expect("N"),
                kind: words[3].parse().expect("a kind"),
                count: words[4].parse().expect("K"),
                bins: Vec::new(),
            });
        } else {
            let k = words[0].parse().expect("a bin");
            let parts = [bits(words[1]), bits(words[2]), bits(words[3]), bits(words[4])];
            out.last_mut().expect("an input first").bins.push((k, parts));
        }
    }
    out
}

/// The real parts of the numbers.
fn reals(data: &[(f64, f64)]) -> Vec<f64> {
    data.iter().map(|x| x.0).collect()
}

#[test]
fn bins_within_their_bound() {
    let (mut worst, mut at) = (0.0_f64, (0_usize, 0_usize));
    let mut count = 0;
    for case in bin_cases() {
        let data = inputs(case.seed, case.n, case.kind);
        let got = if case.kind == 0 {
            real_bins(&reals(&data), case.count)
        } else {
            bins(&data, case.count)
        }
        .expect("bins");
        assert_eq!(got.values.len(), case.count, "N = {}, K = {}", case.n, case.count);
        assert!(got.bound.is_finite(), "N = {}, K = {}", case.n, case.count);
        let mut squares = 0.0;
        for &(k, [re, re_lo, im, im_lo]) in &case.bins {
            let (dr, di) = ((got.values[k].0 - re) - re_lo, (got.values[k].1 - im) - im_lo);
            squares += dr.mul_add(dr, di * di);
        }
        let error = squares.sqrt();
        assert!(
            error <= got.bound,
            "N = {}, K = {}, kind {}: {error:e} beyond {:e}",
            case.n,
            case.count,
            case.kind,
            got.bound
        );
        if error / got.bound > worst {
            (worst, at) = (error / got.bound, (case.n, case.count));
        }
        count += 1;
    }
    assert_eq!(count, 58, "two kinds of input at 29 lengths and counts");
    println!(
        "bins: the worst {worst:.4} of the bound, at N = {}, K = {}, over {count} inputs",
        at.0, at.1
    );
}

#[test]
fn real_bins_are_those_of_their_complex_form() {
    for (seed, n, count) in [(1, 1, 3), (2, 7, 7), (3, 100, 203), (4, 441, 221), (5, 1024, 513)] {
        let data = inputs(seed, n, 0);
        let real = real_bins(&reals(&data), count).expect("bins");
        let complex = bins(&data, count).expect("bins");
        assert!((real.bound - complex.bound).abs() <= 1e-9 * complex.bound, "N = {n}");
        for (k, (a, b)) in real.values.iter().zip(&complex.values).enumerate() {
            let apart = (a.0 - b.0).hypot(a.1 - b.1);
            assert!(apart <= real.bound + complex.bound, "N = {n}, k = {k}: {apart:e}");
        }
    }
}

#[test]
fn bins_of_a_power_of_two_lie_within_both_bounds_of_the_transform() {
    for t in 0..=12_u32 {
        let n = 1_usize << t;
        let data = inputs(0x7032_0000 + u64::from(t), n, 1);
        let y = transform(&data).expect("a power of two");
        let got = bins(&data, n).expect("bins");
        // The transform's bound, tη/(1 − tη)‖y‖₂, ‖y‖₂ = √N‖x‖₂ exactly, the
        // computed norms raised by 2⁻⁴⁰ for their roundings.
        let squares: f64 = data.iter().map(|x| x.0.mul_add(x.0, x.1 * x.1)).sum();
        let size = f64::from(u32::try_from(n).expect("small"));
        let level = f64::from(t);
        let transformed = level * ETA / (1.0 - level * ETA) * (size * squares).sqrt() * (1.0 + 2e-12);
        let distance = y
            .iter()
            .zip(&got.values)
            .map(|(a, b)| (a.0 - b.0).mul_add(a.0 - b.0, (a.1 - b.1) * (a.1 - b.1)))
            .sum::<f64>()
            .sqrt();
        assert!(
            distance <= got.bound + transformed,
            "N = {n}: {distance:e} beyond {:e} + {transformed:e}",
            got.bound
        );
    }
}

#[test]
fn inputs_and_counts_that_give_nothing_or_no_bound() {
    // No input: K zeros, exactly; no bins asked for: none.
    let none = bins(&[], 5).expect("zeros");
    assert!(none.values.iter().all(|&(re, im)| re == 0.0 && im == 0.0) && none.values.len() == 5);
    assert_eq!(none.bound.to_bits(), 0.0_f64.to_bits());
    let empty = real_bins(&[1.0, 2.0], 0).expect("no bins");
    assert_eq!(empty.values, Vec::<(f64, f64)>::new());
    assert_eq!(empty.bound.to_bits(), 0.0_f64.to_bits());
    // N + K − 1 past the largest usize, or its power of two.
    assert!(bins(&[(1.0, 0.0)], usize::MAX).is_none());
    assert!(real_bins(&[1.0, 2.0], usize::MAX).is_none());
    assert!(real_bins(&[1.0, 2.0], (usize::MAX >> 1) + 1).is_none());
    // An input that is not finite gives no bound.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let got = bins(&[(1.0, 0.0), (bad, 0.5)], 2).expect("bins");
        assert_eq!(got.bound, f64::INFINITY, "{bad}");
    }
}

/// χ of MATH §12.7, a chirp's error, πu + μ(1 + πu) = 4.599u, raised.
const CHIRP: f64 = 4.15 * U;

/// p of MATH §12.7, a complex product's error over the product of the sizes,
/// (2 + u)u, raised.
const PRODUCT: f64 = 2.01 * U;

/// wₘ = e^(−πim²/N) for m below `count`, as MATH §12.7 has the transform take
/// them: the phase from the integer m² mod 2N over 2N, in [−1/2, 1/2].
fn chirp(n: usize, count: usize) -> Vec<(f64, f64)> {
    let period = 2 * u128::try_from(n).expect("small");
    let real = |k: u128| f64::from(u32::try_from(k).expect("small"));
    (0..count)
        .map(|m| {
            let m = u128::try_from(m).expect("small");
            let rest = m * m % period;
            let turns = if rest > period / 2 {
                -(real(period - rest) / real(period))
            } else {
                real(rest) / real(period)
            };
            (cos2pi(turns), -sin2pi(turns))
        })
        .collect()
}

/// a·b, two fused steps a part.
fn times(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.mul_add(b.0, -(a.1 * b.1)), a.0.mul_add(b.1, a.1 * b.0))
}

/// The largest |re| + |im|.
fn largest(values: &[(f64, f64)]) -> f64 {
    values
        .iter()
        .fold(0.0, |most, &(re, im)| most.at_least(re.abs() + im.abs()))
}

#[test]
fn the_bound_is_the_one_math_gives() {
    // MATH §12.7's bound, from Â and B̂ as this test computes them by the
    // transform of §12.6, the same numbers as the transform's own, and ‖x‖₂
    // from its sum of squares in the transform's order: the bound that the
    // bins come with is this one within a few roundings of its own terms, 16u
    // of it, where raising ‖x‖₂ by (N + 4)u moves it by more.
    for (seed, n, count, kind) in [
        (11, 1, 3, 0),
        (12, 5, 13, 1),
        (13, 300, 151, 0),
        (14, 997, 499, 1),
        (15, 4800, 257, 0),
    ] {
        let data = inputs(seed, n, kind);
        let got = bins(&data, count).expect("bins");
        let taps = n + count - 1;
        let size = taps.next_power_of_two();
        let w = chirp(n, n.max(count));
        let mut a = vec![(0.0, 0.0); size];
        for (slot, (&x, &v)) in a.iter_mut().zip(data.iter().zip(&w)) {
            *slot = times(x, v);
        }
        let mut b = vec![(0.0, 0.0); size];
        for m in 0..count {
            b[m] = (w[m].0, -w[m].1);
        }
        for m in 1..n {
            b[size - m] = (w[m].0, -w[m].1);
        }
        let a_most = largest(&transform(&a).expect("a power of two"));
        let b_most = largest(&transform(&b).expect("a power of two"));
        let real = |k: usize| f64::from(u32::try_from(k).expect("small"));
        let squares = data
            .iter()
            .fold(0.0, |sum, &(re, im)| re.mul_add(re, im.mul_add(im, sum)));
        let norm = (squares + real(n) * f64::from_bits(2)).sqrt() * (1.0 + (real(n) + 4.0) * U);
        let level = f64::from(size.trailing_zeros());
        let epsilon = level * ETA / (1.0 - level * ETA);
        let sigma = CHIRP + PRODUCT * (1.0 + CHIRP);
        let delta = sigma + epsilon * (1.0 + sigma);
        let delta_prime = CHIRP + epsilon * (1.0 + CHIRP);
        let rho = delta + PRODUCT * (1.0 + delta) + epsilon * (1.0 + PRODUCT) * (1.0 + delta);
        let convolution = norm * (rho * b_most + delta * delta_prime * (real(size) * real(taps)).sqrt())
            + delta_prime * real(taps).sqrt() * a_most;
        let whole = (real(n) * real(count.div_ceil(n))).sqrt() * norm;
        let underflow = f64::from_bits(16) * real(size).sqrt() * (1.0 + a_most + b_most);
        let bound = (convolution + sigma * (whole + convolution) + underflow) * (1.0 + 2.0_f64.powi(-40));
        assert!(
            (got.bound - bound).abs() <= 16.0 * U * bound,
            "N = {n}, K = {count}: {:e} against {bound:e}",
            got.bound
        );
    }
}

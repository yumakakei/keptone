// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The discrete Fourier transform against mpmath (docs/MATH.md §12.6, §16):
//! real and complex inputs from N = 1 to 2¹⁶ within ((1 + η)ᵗ − 1)‖y‖₂ in
//! the 2-norm, the bins that `scripts/fft_references.py` computes at 200 bits
//! (`tests/data/fft.txt`), every one up to N = 1024 and 64 beyond, whose error
//! is then a part of the whole's; and the transforms that are exact.

mod common;

use common::SplitMix64;
use keptone_math::fft::{real, transform};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// η of MATH §12.6, a stage's rounding relative to its result in the 2-norm:
/// 4.457u, as `scripts/rounding_bounds.py` computes it, raised.
const ETA: f64 = 4.46 * U;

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
        let mut squares = 0.0;
        for &(k, [re, re_lo, im, im_lo]) in &case.bins {
            let (dr, di) = ((y[k].0 - re) - re_lo, (y[k].1 - im) - im_lo);
            squares += dr.mul_add(dr, di * di);
        }
        let t = f64::from(case.n.trailing_zeros());
        let bound = t * ETA / (1.0 - t * ETA) * case.norm;
        let error = squares.sqrt();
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
            for (k, (a, b)) in half.iter().zip(&y).enumerate() {
                assert_eq!(
                    (a.0.to_bits(), a.1.to_bits()),
                    (b.0.to_bits(), b.1.to_bits()),
                    "N = {}, k = {k}",
                    case.n
                );
            }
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
            y.iter().all(|&(re, im)| re.to_bits() == 1.0_f64.to_bits() && im == 0.0),
            "the impulse at N = {n}"
        );
        // A constant c: N c at 0, 0 elsewhere.
        let c = (0.375, -1.25);
        let y = transform(&vec![c; n]).expect("a power of two");
        let size = f64::from(u32::try_from(n).expect("small"));
        assert_eq!(y[0], (size * c.0, size * c.1), "the constant at N = {n}");
        assert!(
            y[1..].iter().all(|&(re, im)| re == 0.0 && im == 0.0),
            "the constant at N = {n}"
        );
    }
    // Only powers of two.
    for n in [0, 3, 5, 6, 7, 12, 1000] {
        assert_eq!(transform(&vec![(1.0, 0.0); n]), None, "N = {n}");
        assert_eq!(real(&vec![1.0; n]), None, "N = {n}");
    }
}

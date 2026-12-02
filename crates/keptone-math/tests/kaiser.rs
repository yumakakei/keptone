// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The Kaiser-windowed halfbands' taps against mpmath (docs/MATH.md §11.2,
//! §16): every tap of `tests/data/kaiser.txt`, which
//! `scripts/kaiser_references.py` computes at 60 digits, within the bound that
//! `kaiser::taps` documents, for windows from β = 0 to just below where I₀(β)
//! leaves binary64; and the taps' exact values and their refusals.

use std::collections::BTreeMap;

use keptone_math::kaiser::taps;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The taps' bound: (5|β| + 6.3)u of a tap relatively, and 2⁻¹⁰⁷³ where it is
/// subnormal.
fn bound(beta: f64, tap: f64) -> f64 {
    5.0_f64.mul_add(beta.abs(), 6.3) * U * tap.abs() + f64::from_bits(1 << 1)
}

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

/// A design's references: each tap's n and value as a double-double.
type Taps = Vec<(usize, f64, f64)>;

/// The references, by design: d and β's bits, then the design's taps.
fn references() -> BTreeMap<(u64, u64), Taps> {
    let mut out: BTreeMap<(u64, u64), Taps> = BTreeMap::new();
    for words in include_str!("data/kaiser.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "tap")
    {
        let half: u64 = words[1].parse().expect("d");
        let n: usize = words[2].parse().expect("n");
        let beta = bits(words[3]);
        out.entry((half, beta.to_bits()))
            .or_default()
            .push((n, bits(words[4]), bits(words[5])));
    }
    out
}

#[test]
fn taps_within_their_bound() {
    let (mut worst, mut at) = (0.0_f64, (0, 0.0, 0));
    let mut count = 0;
    for ((half, beta), expected) in references() {
        let beta = f64::from_bits(beta);
        let h = taps(half, beta).expect("a design whose norm is finite");
        for (n, high, low) in expected {
            let error = ((h[n] - high) - low).abs();
            let limit = bound(beta, high);
            assert!(
                error <= limit,
                "d = {half}, β = {beta:e}, n = {n}: {:e} errs by {error:e}, beyond {limit:e}",
                h[n]
            );
            if error / limit > worst {
                (worst, at) = (error / limit, (half, beta, n));
            }
            count += 1;
        }
    }
    assert!(count >= 2000, "{count} taps");
    println!(
        "the worst {worst:.3} of the bound, at d = {}, β = {:e}, n = {}; over {count} taps",
        at.0, at.1, at.2
    );
}

#[test]
fn taps_are_exact_where_they_are_whole_or_zero() {
    for ((half, beta), _) in references() {
        let beta = f64::from_bits(beta);
        let h = taps(half, beta).expect("a design");
        assert_eq!(h.len(), usize::try_from(half).expect("d") + 1, "d + 1 taps");
        assert_eq!(h[0], 0.5, "h₀ = 1/2");
        for (n, &tap) in h.iter().enumerate().skip(1) {
            if n % 2 == 0 {
                assert_eq!(tap.to_bits(), 0, "d = {half}, β = {beta:e}: h{n} = {tap:e}, even");
            } else {
                // The sign of sin(πn/2), and the window at most 1 but for the
                // taps' rounding.
                let ideal = core::f64::consts::FRAC_1_PI / f64::from(u32::try_from(n).expect("n"));
                let size = if n % 4 == 1 { tap } else { -tap };
                assert!(
                    size >= 0.0 && size <= ideal + bound(beta, ideal),
                    "d = {half}, β = {beta:e}: h{n} = {tap:e}"
                );
            }
        }
    }
}

#[test]
fn windows_of_no_width_are_the_ideal_halfband() {
    for half in [1, 2, 7, 64, 1001] {
        let h = taps(half, 0.0).expect("a design");
        let negative = taps(half, -0.0).expect("a design");
        assert_eq!(h, negative);
        for (n, &tap) in h.iter().enumerate().skip(1).step_by(2) {
            let exact = core::f64::consts::FRAC_1_PI / f64::from(u32::try_from(n).expect("n"));
            assert!((tap.abs() - exact).abs() <= 3.0 * U * exact, "h{n} = {tap:e}");
        }
    }
}

#[test]
fn windows_are_even_in_beta() {
    for (half, beta) in [(11, 2.5), (101, 14.579_34), (4999, 700.0)] {
        assert_eq!(taps(half, beta), taps(half, -beta), "d = {half}, β = {beta}");
    }
}

#[test]
fn designs_beyond_binary64_are_refused() {
    assert_eq!(taps(0, 1.0), None, "no taps but h₀");
    for beta in [714.0, 1e10, 1e300, f64::MAX, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert_eq!(taps(5, beta), None, "β = {beta}");
    }
    // I₀(β) reaches binary64's largest at β = 713.98690854…
    assert!(taps(5, 713.98).is_some(), "I₀(713.98) is below binary64's largest");
    assert_eq!(taps(5, 713.99), None, "I₀(713.99) is beyond it");
    assert_eq!(taps(u64::MAX, 1.0), None, "memory that cannot be had");
}

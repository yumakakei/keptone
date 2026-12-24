// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The Kaiser-windowed halfbands against mpmath (docs/MATH.md §11.2, §16):
//! every tap of `tests/data/kaiser.txt`, which `scripts/kaiser_references.py`
//! computes at 60 digits, within the bound that `kaiser::taps` documents, for
//! windows from β = 0 to just below where I₀(β) leaves binary64, and the taps'
//! exact values and their refusals; the bound of every stopband that the
//! script measures at 30 digits at least its largest magnitude, and within
//! 0.17 dB of it but for the bound's own rounding; Kaiser's estimates; and the
//! designs: the defaults' as MATH §11.2 gives them, and every design meeting
//! its condition first on its way up from its start, the floor's attenuation
//! where the attenuation asked for lies beyond the floor; the responses of the
//! script's halfbands at fourteen frequencies within the bound that
//! `kaiser::response` documents; and the cascades, their delays, the
//! defaults' as MATH §11.2 gives them, and their responses; and the points of
//! the bound against the script's λ, each placed within 6.92u of its place,
//! for counts up to the largest that the bound takes.

use std::collections::BTreeMap;

use keptone_math::kaiser::{
    ATTESTED, Bound, Cascade, Design, beta, bound, cascade, design, half_length, point, response, taps,
};
use keptone_math::{MinMax, cos2pi, exp2, log2, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The taps' bound: (5|β| + 6.3)u of a tap relatively, and 2⁻¹⁰⁷³ where it is
/// subnormal.
fn tap_bound(beta: f64, tap: f64) -> f64 {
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
            let limit = tap_bound(beta, high);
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
                    size >= 0.0 && size <= ideal + tap_bound(beta, ideal),
                    "d = {half}, β = {beta:e}: h{n} = {tap:e}"
                );
            }
        }
    }
}

/// Whether two ways of one value lie within so many u of each other, relatively to
/// the larger.
fn near(a: f64, b: f64, units: f64) -> bool {
    (a - b).abs() <= units * U * a.abs().at_least(b.abs())
}

/// Whether two sets of taps are of one window of a β: as many, each within its bound of
/// the exact one.
fn alike(a: &[f64], b: &[f64], beta: f64) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(&a, &b)| (a - b).abs() <= 2.0 * tap_bound(beta, a))
}

/// Whether two designs are of one stage: their taps', their attenuations and their
/// bounds alike.
fn same(a: &Design, b: &Design) -> bool {
    alike(&a.taps, &b.taps, a.beta) && near(a.attenuation, b.attenuation, 4.0) && near(a.bound, b.bound, 1e7)
}

#[test]
fn windows_of_no_width_are_the_ideal_halfband() {
    for half in [1, 2, 7, 64, 1001] {
        let h = taps(half, 0.0).expect("a design");
        let negative = taps(half, -0.0).expect("a design");
        assert!(alike(&h, &negative, 0.0), "d = {half}");
        for (n, &tap) in h.iter().enumerate().skip(1).step_by(2) {
            let exact = core::f64::consts::FRAC_1_PI / f64::from(u32::try_from(n).expect("n"));
            assert!((tap.abs() - exact).abs() <= 3.0 * U * exact, "h{n} = {tap:e}");
        }
    }
}

#[test]
fn windows_are_even_in_beta() {
    for (half, beta) in [(11, 2.5), (101, 14.579_34), (4999, 700.0)] {
        let [right, left] = [beta, -beta].map(|beta| taps(half, beta).expect("a design"));
        assert!(alike(&right, &left, beta), "d = {half}, β = {beta}");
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

/// The references of a stopband: d, p, β, its largest magnitude as a
/// double-double and the taps' sum.
fn peaks() -> Vec<(u64, f64, f64, f64, f64, f64)> {
    include_str!("data/kaiser.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "peak")
        .map(|words| {
            let half: u64 = words[1].parse().expect("d");
            (
                half,
                bits(words[2]),
                bits(words[3]),
                bits(words[4]),
                bits(words[5]),
                bits(words[6]),
            )
        })
        .collect()
}

#[test]
fn bounds_hold_their_stopbands() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for (half, passband, beta, high, low, sum) in peaks() {
        let h = taps(half, beta).expect("a design");
        // The taps are those whose stopband the script measured, but for their roundings,
        // which the bound's own `rounding` holds.
        let largest = h.iter().map(|tap| 2.0 * tap_bound(beta, tap.abs())).sum::<f64>();
        assert!(
            (h.iter().sum::<f64>() - sum).abs() <= largest + 1e-15,
            "d = {half}, β = {beta}"
        );
        let Bound {
            value,
            rounding,
            divisor,
        } = bound(&h, passband).expect("a bound");
        let peak = high + low;
        assert!(
            value >= peak,
            "d = {half}, p = {passband}: the bound {value:e} below {peak:e}"
        );
        // The points may lie just beyond the stopband's edge, where the
        // response rises at most Σk|cₖ| ≤ E/(4.9u) times the 8u of θ there.
        let slack = (peak + 4.0 * rounding) / divisor * 8.0_f64.mul_add(U, 1.0);
        assert!(value <= slack, "d = {half}, p = {passband}: {value:e} beyond {slack:e}");
        if rounding < 1e-6 * peak {
            worst = worst.at_least(20.0 * log2(value / peak) / core::f64::consts::LOG2_10);
        }
        count += 1;
    }
    assert!(count >= 60, "{count} stopbands");
    assert!(worst <= 0.17, "the bound {worst} dB above the largest magnitude");
    println!("bounds at most {worst:.4} dB above their stopbands' largest magnitudes, over {count}");
}

/// (αx + γ) times the polynomial of these Chebyshev coefficients, cut at degree
/// 9: x Tₖ = (Tₖ₋₁ + Tₖ₊₁)/2 for k ≥ 1, x T₀ = T₁.
fn affine(alpha: f64, gamma: f64, q: &[f64; 10]) -> [f64; 10] {
    let mut x = [0.0; 10];
    for (k, &c) in q.iter().enumerate() {
        if k == 0 {
            x[1] += c;
        } else {
            x[k - 1] += c / 2.0;
            if k + 1 < 10 {
                x[k + 1] += c / 2.0;
            }
        }
    }
    let mut out = [0.0; 10];
    for k in 0..10 {
        out[k] = alpha.mul_add(x[k], gamma * q[k]);
    }
    out
}

/// Taps of d = 9 whose stopband, in the bound's own ψ, cos θ = (1 − S) +
/// S cos ψ with S = sin² πp as `kaiser::bound` takes it, is
/// H̃(ψ) = cos 8ψ − ε(1 − (cos ψ − cos(π/8))²/4), whose envelope lies in
/// [0, 1] on [−1, 1]: of the Chebyshev series of
/// P(x) = H̃ at cos ψ = y = (x − (1 − S))/S, cₖ, the taps h₀ = c₀ and
/// hₖ = (−1)ᵏcₖ/2.
fn extremal(passband: f64, epsilon: f64) -> Vec<f64> {
    let sine = sin2pi(0.5 * passband);
    let s = (sine * sine) * 8.0_f64.mul_add(U, 1.0);
    let (alpha, gamma) = (1.0 / s, -(1.0 - s) / s);
    let mut one = [0.0; 10];
    one[0] = 1.0;
    let (mut previous, mut current) = (one, affine(alpha, gamma, &one));
    for _ in 2..=8 {
        let twice = affine(alpha, gamma, &current);
        let mut next = [0.0; 10];
        for k in 0..10 {
            next[k] = 2.0_f64.mul_add(twice[k], -previous[k]);
        }
        (previous, current) = (current, next);
    }
    let peak = cos2pi(1.0 / 16.0);
    let mut shifted = affine(alpha, gamma, &one);
    shifted[0] -= peak;
    let mut square = affine(alpha, gamma, &shifted);
    for k in 0..10 {
        square[k] = (-peak).mul_add(shifted[k], square[k]);
    }
    (0..10)
        .map(|k| {
            let c = epsilon.mul_add(0.25_f64.mul_add(square[k], -one[k]), current[k]);
            if k == 0 {
                c
            } else if k % 2 == 0 {
                c / 2.0
            } else {
                -c / 2.0
            }
        })
        .collect()
}

#[test]
fn bounds_hold_a_stopband_of_szegos_extreme() {
    // H̃'s largest magnitude, 1 + ε, lies at ψ = π/8 alone: on the point i = 9
    // of J = 8d = 72, and midway between two of 36, where cos 8ψ has fallen to
    // cos(π/9) = 0.940. The even peaks, 1 − ε times the envelope, lie on the
    // points of both, so that half the points would bound H̃ by about
    // (0.940 + ε)/0.981 = 1.06, below 1 + ε = 1.1.
    let epsilon = 0.1;
    for passband in [0.24, 0.2] {
        let h = extremal(passband, epsilon);
        let at = bound(&h, passband).expect("a bound");
        assert!(
            at.value >= 1.0 + epsilon - 1e-6,
            "p = {passband}: the bound {} below 1 + ε",
            at.value
        );
        let most = ((1.0 + epsilon) * (1.0 + 1e-6) + 2.0 * at.rounding) / at.divisor;
        assert!(at.value <= most, "p = {passband}: the bound {} beyond {most}", at.value);
    }
}

#[test]
fn bounds_refuse_what_they_cannot_attest() {
    let h = taps(5, 3.0).expect("a design");
    for passband in [0.0, -0.1, 0.25, 0.3, f64::NAN] {
        assert_eq!(bound(&h, passband), None, "p = {passband}");
    }
    assert_eq!(bound(&[0.5], 0.1), None, "h₀ alone");
    assert_eq!(bound(&[], 0.1), None, "no taps");
    let mut wrong = h.clone();
    wrong[3] = f64::NAN;
    assert_eq!(bound(&wrong, 0.1), None, "a tap not finite");
    assert!(bound(&[0.5, 0.0, 0.0], 0.1).is_some());
}

/// Each point of the bound against the script's λ: the error of the term that
/// places it, |λ| up to the middle point and the term beyond it, within 6.92u
/// of that term, and 2⁻¹⁰⁷¹ where an operation underflows (MATH §11.2), so
/// that, where nothing underflows, the error divided by |dλ/dψ| places the
/// point within 6.92u of iπ/J; the first point and the last exact.
#[test]
fn points_lie_within_their_bound() {
    let (mut worst, mut placed, mut count) = (0.0_f64, 0.0_f64, 0);
    for words in include_str!("data/kaiser.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "point")
    {
        let points: u64 = words[1].parse().expect("J");
        let i: u64 = words[2].parse().expect("i");
        let (stop, high, low, term, slope) = (
            bits(words[3]),
            bits(words[4]),
            bits(words[5]),
            bits(words[6]),
            bits(words[7]),
        );
        let (lambda, rest) = point(i, points, stop);
        assert!(
            rest.abs() <= U * lambda.abs(),
            "J = {points}, i = {i}: ({lambda:e}, {rest:e}) is no two-sum's"
        );
        let error = ((lambda - high) + (rest - low)).abs();
        if i == 0 || i == points {
            assert_eq!(
                error, 0.0,
                "J = {points}, i = {i}, S = {stop:e}: the end errs by {error:e}"
            );
        }
        let limit = 6.92 * U * term + f64::from_bits(1 << 3);
        assert!(
            error <= limit,
            "J = {points}, i = {i}, S = {stop:e}: λ errs by {error:e}, beyond {limit:e}"
        );
        worst = worst.at_least(error / limit);
        if term >= f64::MIN_POSITIVE && slope > 0.0 {
            let place = error / slope / U;
            assert!(
                place <= 6.92,
                "J = {points}, i = {i}, S = {stop:e}: placed within {place}u"
            );
            placed = placed.at_least(place);
        }
        count += 1;
    }
    assert!(count >= 130, "{count} points");
    eprintln!("{count} points, worst {worst:.3} of the bound, placed within {placed:.3}u");
}

#[test]
fn kaiser_estimates() {
    // β against its formula at 40 digits; the power through exp2 and log2.
    for (attenuation, exact) in [
        (150.0, 15.571_26),
        (50.0, 4.533_514_120_981_248),
        (30.0, 2.116_624_861_140_98),
        (21.5, 0.482_170_809_077_687_3),
    ] {
        let got = beta(attenuation);
        assert!(
            (got - exact).abs() <= 4.0 * U * exact,
            "β({attenuation}) = {got}, exactly {exact}"
        );
    }
    assert_eq!(beta(21.0), 0.0);
    assert_eq!(beta(20.9), 0.0);
    assert_eq!(beta(f64::NAN), 0.0);
    // (142.05)/(2.285 · 2π · 0.05) + 1 = 198.88…: L = 199, d = 99.
    assert_eq!(half_length(150.0, 0.05), Some(99));
    // 196.88… + 1 and so 200, then 203: d = 101.
    assert_eq!(half_length(152.0, 0.05), Some(101));
    assert_eq!(half_length(0.0, 0.4), Some(1), "L at least 3");
    assert_eq!(half_length(f64::NAN, 0.1), None);
    assert_eq!(half_length(150.0, 0.0), None, "no transition");
    for (attenuation, transition) in [(60.0, 0.3), (100.0, 0.01), (151.0, 0.0833), (200.0, 0.002)] {
        let half = half_length(attenuation, transition).expect("a length");
        assert_eq!(half % 2, 1, "L = 2d + 1 one less than a multiple of 4");
    }
    let exact = 20.0 * 53.0 * core::f64::consts::LOG10_2;
    assert!((ATTESTED - exact).abs() <= 2.0 * U * exact, "20 log₁₀ 2⁵³");
}

/// The bound and the floor of Kaiser's estimates for a design attenuation, as
/// `kaiser::design` takes them.
fn stage(passband: f64, attenuation: f64) -> (f64, f64) {
    let b = beta(attenuation);
    let h = taps(half_length(attenuation, 0.5 - 2.0 * passband).expect("d"), b).expect("taps");
    let at = bound(&h, passband).expect("a bound");
    let weight: f64 = h.iter().skip(1).map(|x| 2.0 * x.abs()).sum();
    let half = f64::from(u32::try_from(h.len() - 1).expect("d"));
    let changed = 5.0_f64.mul_add(b.abs(), 6.3) * U * weight + half * f64::from_bits(4);
    (at.value, 4.0 * (at.rounding + changed) / at.divisor)
}

#[test]
fn designs_meet_their_condition_first_on_their_way() {
    let mut count = 0;
    for passband in [0.225, 20000.0 / 96000.0, 0.15, 0.1, 0.05, 0.01] {
        for attenuation in [20.0, 60.0, 120.0, 150.0, 200.0, 250.0, 300.0, 1000.0] {
            let Design {
                taps: h,
                attenuation: chosen,
                beta: b,
                bound: value,
                floor,
            } = design(passband, attenuation).expect("a design");
            let target = exp2(-(attenuation * core::f64::consts::LOG2_10) / 20.0);
            assert!(value <= target.at_least(floor), "p = {passband}, A = {attenuation}");
            assert!(near(b, beta(chosen), 8.0));
            let expected = taps(half_length(chosen, 0.5 - 2.0 * passband).expect("d"), b).expect("taps");
            assert!(alike(&h, &expected, b), "p = {passband}, A = {attenuation}");
            // Its start: A, or the floor's attenuation of the design for A, or
            // for ATTESTED above it.
            let (_, probe) = stage(passband, attenuation.at_most(ATTESTED));
            let start = if target < probe {
                -(20.0 / core::f64::consts::LOG2_10) * log2(probe)
            } else {
                attenuation
            };
            let steps = chosen - start;
            assert!(
                steps >= 0.0 && steps.fract() == 0.0,
                "p = {passband}, A = {attenuation}: {chosen} from {start}"
            );
            if steps >= 1.0 {
                let (value, floor) = stage(passband, chosen - 1.0);
                assert!(
                    value > target.at_least(floor),
                    "p = {passband}, A = {attenuation}: {} met",
                    chosen - 1.0
                );
            }
            if target < probe {
                assert!(
                    chosen < attenuation.at_most(ATTESTED),
                    "the floor's design below the probe's"
                );
            }
            count += 1;
        }
    }
    assert_eq!(count, 48);
}

#[test]
fn designs_at_the_defaults() {
    // The last stage at any M and the two before it, the passband 0.45 fₛ
    // (MATH §11.2), and last stages of passbands of 5/12, 5/24 and 5/48 of fₛ.
    for (passband, attenuation, length) in [
        (0.225, 152.0, 203),
        (0.1125, 152.0, 39),
        (0.056_25, 153.0, 31),
        (5.0 / 24.0, 152.0, 123),
        (5.0 / 48.0, 152.0, 39),
        (5.0 / 96.0, 156.0, 31),
    ] {
        let d = design(passband, 150.0).expect("a design");
        assert_eq!(d.attenuation, attenuation, "{passband}");
        assert_eq!(2 * d.taps.len() - 1, length, "{passband}");
        assert!(d.bound <= 3.162_277_660_168_379e-8, "{passband}: {}", d.bound);
    }
}

#[test]
fn designs_beyond_the_floor_are_alike() {
    let passband = 19_845.0 / 88_200.0;
    let at = design(passband, ATTESTED).expect("a design");
    for attenuation in [ATTESTED + 1.0, 1e4, 1e300, f64::INFINITY] {
        let beyond = design(passband, attenuation).expect("a design");
        assert!(same(&beyond, &at), "A = {attenuation}");
    }
    assert!(
        at.bound <= at.floor && at.taps.len() < 200,
        "{} taps",
        2 * at.taps.len() - 1
    );
    for (passband, attenuation) in [(0.0, 150.0), (0.25, 150.0), (0.1, 0.0), (0.1, -1.0), (0.1, f64::NAN)] {
        assert_eq!(design(passband, attenuation), None, "p = {passband}, A = {attenuation}");
    }
}

#[test]
fn responses_within_their_bound() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in include_str!("data/kaiser.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "response")
    {
        let half: u64 = words[1].parse().expect("d");
        let (turns, beta) = (bits(words[2]), bits(words[3]));
        let (real, imaginary) = (bits(words[4]) + bits(words[5]), bits(words[6]) + bits(words[7]));
        let h = taps(half, beta).expect("a design");
        let (a, b) = h.iter().enumerate().fold((0.0_f64, 0.0_f64), |(a, b), (k, &x)| {
            let c = if k == 0 { x.abs() } else { 2.0 * x.abs() };
            (f64::from(u32::try_from(k).expect("k")).mul_add(c, a), b + c)
        });
        let size = real.mul_add(real, imaginary * imaginary).sqrt();
        let limit = U * (8.8_f64.mul_add(a, 3.5 * b) + 5.6 * size);
        let got = response(&h, turns);
        let error = (got.0 - real).abs().at_least((got.1 - imaginary).abs());
        assert!(
            error <= limit,
            "d = {half}, t = {turns}: {got:?} errs by {error:e}, beyond {limit:e}"
        );
        worst = worst.at_least(error / limit);
        count += 1;
    }
    assert!(count >= 140, "{count} responses");
    println!("responses: the worst {worst:.3} of the bound, over {count}");
    assert_eq!(response(&[], 0.1), (0.0, 0.0), "no tap");
}

#[test]
fn cascades_at_the_defaults() {
    // The decimator's delay at M = 2, in host samples, the same at every rate
    // (MATH §11.2).
    for host in [44_100.0, 48_000.0, 96_000.0, 192_000.0, 768_000.0] {
        let passband = 0.45 * host;
        let Cascade { stages, delay: got } = cascade(host, 1, passband, 150.0).expect("a cascade");
        assert_eq!(got, 50.5, "{host} Hz");
        let expected = design(passband / (2.0 * host), 150.0).expect("a design");
        assert!(stages.len() == 1 && same(&stages[0], &expected), "{host} Hz");
    }
}

#[test]
fn cascades_take_their_stages_designs() {
    let empty = cascade(48_000.0, 0, 30_000.0, 150.0).expect("no stage");
    assert_eq!(empty.stages, Vec::new());
    assert_eq!(empty.delay, 0.0);
    assert_eq!(empty.response(0.3), (1.0, 0.0));
    for stages in [1_u32, 2, 3, 6] {
        let c = cascade(48_000.0, stages, 20_000.0, 120.0).expect("a cascade");
        assert_eq!(c.stages.len(), usize::try_from(stages).expect("m"));
        let mut delay = 0.0;
        for (j, stage) in (1..=stages).zip(&c.stages) {
            let ratio = f64::from(1_u32 << (stages - j + 1));
            let expected = design(20_000.0 / (48_000.0 * ratio), 120.0).expect("a design");
            assert!(same(stage, &expected), "stage {j}");
            delay += f64::from(u32::try_from(stage.taps.len() - 1).expect("d")) / ratio;
        }
        assert_eq!(c.delay, delay, "m = {stages}");
        // The product of the stages' responses from the last, each at its own
        // input's frequency.
        for turns in [0.0, 0.05, 0.2, 0.4, 0.5] {
            let mut out = (1.0_f64, 0.0_f64);
            for (index, stage) in c.stages.iter().enumerate().rev() {
                let j = u32::try_from(index).expect("j") + 1;
                let h = response(&stage.taps, turns / f64::from(1_u32 << (stages - j + 1)));
                out = (out.0.mul_add(h.0, -(out.1 * h.1)), out.0.mul_add(h.1, out.1 * h.0));
            }
            let got = c.response(turns);
            let apart = (got.0 - out.0).hypot(got.1 - out.1);
            assert!(apart <= 2.0 * c.bound(turns), "m = {stages}, t = {turns}: {apart:e}");
        }
        // The passband passes within the stopbands' ripples.
        let pass = c.response(0.1);
        let size = pass.0.mul_add(pass.0, pass.1 * pass.1).sqrt();
        assert!((size - 1.0).abs() <= 1e-5, "m = {stages}: |H| = {size}");
    }
    assert_eq!(cascade(48_000.0, 1, 24_000.0, 150.0), None, "a passband at fₛ/2");
    assert_eq!(cascade(48_000.0, 2, 30_000.0, 150.0), None, "a passband above fₛ/2");
}

/// [`response`]'s bound at a response Ĥ as computed, as `Cascade::bound` takes
/// it: u(8.8A + 3.5B) + 5.6u(|Ĥ| + that), |Ĥ| taken at most |re| + |im|, A and
/// B raised by (d + 2)u for their sums' roundings.
fn stage_bound(h: &[f64], at: (f64, f64)) -> f64 {
    let (a, b) = h.iter().enumerate().fold((0.0_f64, 0.0_f64), |(a, b), (k, &x)| {
        let c = if k == 0 { x.abs() } else { 2.0 * x.abs() };
        (f64::from(u32::try_from(k).expect("k")).mul_add(c, a), b + c)
    });
    let raise = f64::from(u32::try_from(h.len()).expect("d")).mul_add(U, 1.0 + U);
    let zero_phase = U * 8.8_f64.mul_add(a, 3.5 * b) * raise;
    zero_phase + 5.6 * U * (at.0.abs() + at.1.abs() + zero_phase)
}

/// The bound of a product of stages' responses (MATH §11.2), as this test forms
/// it: the product of the Mⱼ = |Ĥⱼ| + bⱼ, |Ĥⱼ| taken at most |re| + |im|, times
/// the sum of bⱼ over Mⱼ and (m − 1)p, times 1 + 2mp, raised by 2(4m + 8)u.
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
    // values as the stage's, the cascade's first product turning a zero's sign
    // to +0, and its size's error within the cascade's bound.
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in include_str!("data/kaiser.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "response")
    {
        let half: u64 = words[1].parse().expect("d");
        let (turns, beta) = (bits(words[2]), bits(words[3]));
        let (real, imaginary) = (bits(words[4]) + bits(words[5]), bits(words[6]) + bits(words[7]));
        let h = taps(half, beta).expect("a design");
        let single = Cascade {
            stages: vec![Design {
                taps: h.clone(),
                attenuation: 0.0,
                beta,
                bound: 0.0,
                floor: 0.0,
            }],
            delay: 0.0,
        };
        let got = single.response(2.0 * turns);
        let alone = response(&h, turns);
        assert!(
            got.0 - alone.0 == 0.0 && got.1 - alone.1 == 0.0,
            "d = {half}, t = {turns}: {got:?} against {alone:?}"
        );
        let error = (got.0 - real).hypot(got.1 - imaginary);
        let bound = single.bound(2.0 * turns);
        assert!(
            error <= bound,
            "d = {half}, t = {turns}: {got:?} errs by {error:e}, beyond {bound:e}"
        );
        worst = worst.at_least(error / bound);
        count += 1;
    }
    assert!(count >= 140, "{count} responses");
    println!("one stage's cascades: the worst {worst:.3} of the bound, over {count}");
}

#[test]
fn a_cascade_s_bound_is_the_one_math_gives() {
    for (rate, stages, passband, attenuation) in [
        (44_100.0, 1, 19_845.0, 150.0),
        (48_000.0, 2, 20_000.0, 170.0),
        (96_000.0, 3, 20_000.0, 150.0),
        (44_100.0, 6, 19_845.0, 170.0),
    ] {
        let c = cascade(rate, stages, passband, attenuation).expect("a cascade");
        for frequency in [0.0, 1000.0, 0.8 * passband, 0.3 * rate, 0.75 * rate] {
            let turns = frequency / rate;
            let mut scale = 0.5;
            let factors: Vec<((f64, f64), f64)> = c
                .stages
                .iter()
                .rev()
                .map(|stage| {
                    let h = response(&stage.taps, turns * scale);
                    scale *= 0.5;
                    (h, stage_bound(&stage.taps, h))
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

/// A = Σk|cₖ| and B = Σ|cₖ| of these taps, c₀ = h₀ and cₖ = 2hₖ.
fn moments(taps: &[f64]) -> (f64, f64) {
    taps.iter().enumerate().fold((0.0, 0.0), |(a, b), (k, &tap)| {
        let c = if k == 0 { tap.abs() } else { 2.0 * tap.abs() };
        (a + f64::from(u32::try_from(k).expect("few taps")) * c, b + c)
    })
}

/// The count of roundings for which a cascade's peak and slope are raised,
/// 8 + Σ(2L + 8), L the count of a stage's taps.
fn count_of(c: &Cascade) -> f64 {
    c.stages
        .iter()
        .map(|stage| 2.0 * f64::from(u32::try_from(stage.taps.len()).expect("few taps")) + 8.0)
        .sum::<f64>()
        + 8.0
}

/// A cascade's peak and slope (MATH §11.2), as this test forms them: the
/// product of the Bⱼ, and Σ 2^(−(m−j+1))·2π(Aⱼ + dⱼBⱼ) times the product of
/// the other stages' B, each raised by 2cu.
fn peak_and_slope(c: &Cascade) -> (f64, f64) {
    let sums: Vec<(f64, f64)> = c.stages.iter().map(|stage| moments(&stage.taps)).collect();
    let peak: f64 = sums.iter().map(|&(_, b)| b).product();
    let mut slope = 0.0;
    let mut scale = 0.5;
    for (j, stage) in c.stages.iter().enumerate().rev() {
        let half = f64::from(u32::try_from(stage.taps.len() - 1).expect("few taps"));
        let others: f64 = sums
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != j)
            .map(|(_, &(_, b))| b)
            .product();
        slope += scale * core::f64::consts::TAU * (sums[j].0 + half * sums[j].1) * others;
        scale *= 0.5;
    }
    let raise = 1.0 + 2.0 * count_of(c) * U;
    (peak * raise, slope * raise)
}

#[test]
fn a_cascade_s_peak_and_slope_are_the_ones_math_gives() {
    for (rate, stages, passband, attenuation) in [
        (44_100.0, 1, 19_845.0, 150.0),
        (48_000.0, 2, 20_000.0, 170.0),
        (96_000.0, 3, 20_000.0, 150.0),
        (44_100.0, 6, 19_845.0, 170.0),
    ] {
        let c = cascade(rate, stages, passband, attenuation).expect("a cascade");
        let (peak, slope) = peak_and_slope(&c);
        assert!(
            (c.peak() - peak).abs() <= 8.0 * U * peak && (c.slope() - slope).abs() <= 8.0 * U * slope,
            "{rate} Hz, {stages} stages: {} and {} against {peak:e} and {slope:e}",
            c.peak(),
            c.slope()
        );
    }
    let none = cascade(48_000.0, 0, 20_000.0, 150.0).expect("no stage");
    assert_eq!(
        (none.peak().to_bits(), none.slope().to_bits()),
        (1.0_f64.to_bits(), 0.0_f64.to_bits())
    );
}

#[test]
fn a_cascade_s_peak_and_slope_bound_its_response() {
    // At every 4096th of half a turn and over steps of h = 2⁻²⁰ of a turn
    // from there, so that t + h is exact: |Ĥ(t)| at most the peak and the
    // response's bound, and |Ĥ(t + h) − Ĥ(t)| at most h times the slope and
    // both responses' bounds.
    let step = f64::from_bits((1023 - 20) << 52);
    let (mut highest, mut closest) = (0.0_f64, 0.0_f64);
    for (rate, stages, passband, attenuation) in [
        (44_100.0, 1, 19_845.0, 150.0),
        (48_000.0, 2, 20_000.0, 170.0),
        (96_000.0, 3, 20_000.0, 150.0),
    ] {
        let c = cascade(rate, stages, passband, attenuation).expect("a cascade");
        let (peak, slope) = (c.peak(), c.slope());
        for i in 0..2048_u32 {
            let turns = f64::from(i) / 4096.0;
            let (a, b) = (c.response(turns), c.response(turns + step));
            let (bound_a, bound_b) = (c.bound(turns), c.bound(turns + step));
            let size = a.0.hypot(a.1);
            assert!(size <= peak + bound_a, "{rate} Hz at {turns}: |H| {size} beyond {peak}");
            let moved = (b.0 - a.0).hypot(b.1 - a.1);
            let allowed = step.mul_add(slope, bound_a + bound_b);
            assert!(moved <= allowed, "{rate} Hz at {turns}: {moved:e} beyond {allowed:e}");
            highest = highest.at_least(size / peak);
            closest = closest.at_least(moved / (step * slope));
        }
    }
    println!("the responses reach {highest:.3} of the peaks, their differences {closest:.3} of the slopes");
}

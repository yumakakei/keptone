// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The phase (docs/MATH.md §2.5): the increments over pieces on which the pitch
//! moves linearly, in closed form, and smoothly, by the n-point Gauss–Legendre
//! rules, against their exact values at binary64 inputs, which
//! `scripts/phase_references.py` computed with mpmath (`tests/data/phase.txt`),
//! within the bounds that their functions document; and the phase against the
//! exact sum of its increments, which integers hold.

use core::f64::consts::{LN_2, PI};

use keptone_engine::pitch::phase::{Phase, gauss_increment, gauss_instants, linear_increment};
use keptone_math::MinMax;
use keptone_math::quadrature::Rule;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The bounds below are first order in u; their terms of the order of u² are
/// far below this share of them.
const SECOND_ORDER: f64 = 1.0 + 1e-9;

/// 2⁵².
const BIG: f64 = 4_503_599_627_370_496.0;

/// The references: each line's kind and its numbers, the inputs and then the
/// exact values as double-doubles.
fn references(kind: &str) -> Vec<Vec<f64>> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/phase.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut words = line.split(' ');
            (words.next() == Some(kind)).then(|| words.map(number).collect())
        })
        .collect()
}

/// |y − (hi + lo)|: y − hi is exact where the two are close (Sterbenz), and
/// the subtraction of lo rounds at the order of u² of the result.
fn error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

/// Two steps of the subnormals, beside a relative bound, for a result below
/// the normal range, where the last product rounds at a fixed step.
const SUBNORMAL: f64 = f64::from_bits(2);

#[test]
fn linear_increments_within_their_bound() {
    let (mut checked, mut worst) = (0, 0.0_f64);
    for x in references("linear") {
        let [ratio, pitch, slope, length, hi, lo] = x[..] else {
            panic!("six numbers")
        };
        let y = linear_increment(ratio, pitch, slope, length);
        assert!(y.is_finite(), "{x:?}: {y}");
        // The conditions of the bound: the parts of the exponents exact, no
        // product on the way overflowing or leaving the normal range.
        let rise = slope * length;
        let mean = if rise == 0.0 {
            1.0
        } else {
            1.0 / (rise.abs() * LN_2).at_least(1.0)
        };
        if pitch.abs() >= BIG
            || rise.abs() >= BIG
            || (ratio * length).abs() >= f64::MAX / 4.0
            || (ratio * length * mean).abs() < f64::MIN_POSITIVE * 4.0
        {
            continue;
        }
        let end = slope.mul_add(length, pitch);
        let bound = if (pitch <= 1023.0) == (end <= 1023.0) {
            12.0 * U
        } else {
            // The crossing's instant within 2u of itself: the integrand being
            // continuous there, the split errs by r·2¹⁰²³·|b| ln 2·δτ², at most
            // 8u²(w² + w) of the increment, w = |b|τ ln 2, beside the parts' 12u
            // and the sum's rounding.
            let w = ((1023.0 - pitch) / slope * slope).abs() * LN_2;
            13.0 * U + 8.0 * U * U * w.mul_add(w, w)
        };
        let limit = bound * hi.abs() * SECOND_ORDER + SUBNORMAL;
        let e = error(y, hi, lo);
        assert!(
            e <= limit,
            "linear{x:?}: {y:e}, exactly {hi:e}, error {e:e} > {limit:e}"
        );
        worst = worst.at_least(e / limit);
        checked += 1;
    }
    assert!(
        checked > 1000,
        "only {checked} references within the bound's conditions"
    );
    println!("linear: {checked} references, the worst error {worst:.3} of its bound");
}

#[test]
fn increments_whose_intermediates_leave_binary64_keep_their_values() {
    // r·h beyond binary64 with the increment within it, and falls bh beyond
    // binary64, against their exact values, which mpmath computed at 400 bits,
    // rounded to binary64: within linear_increment's 12u and 6u, and u/2 more
    // for the references' rounding. The first two were taken at binary64's
    // largest number before r·h was formed last, the last two at 0 before a
    // fall beyond binary64 was taken in closed form.
    for (ratio, pitch, slope, length, exact, bound) in [
        (1e300, 0.0, -1e5, 1e10, 0x7d36_96ce_b8db_3557, 12.5),
        (1e300, 0.0, -2e-7, 1e10, 0x7fa4_8b6e_cb54_67f0, 12.5),
        (1.0, 0.0, -1e300, 1e10, 0x01ae_eacd_d224_25a7, 6.5),
        (2.0, 3.25, -1e300, 1e10, 0x01f2_622b_acf7_f9e1, 6.5),
    ] {
        let exact = f64::from_bits(exact);
        let increment = linear_increment(ratio, pitch, slope, length);
        let error = ((increment - exact) / exact).abs() / U;
        assert!(
            error <= bound,
            "{ratio:e}, {pitch}, {slope:e}, {length:e}: {increment:e}, {error} u"
        );
    }
}

/// A rule's order as the references write it, a binary64.
fn rule_of(order: f64) -> Rule {
    let mut n = 0;
    while f64::from(u32::try_from(n).expect("a small order")) < order {
        n += 1;
    }
    Rule::new(n).expect("a rule's order")
}

/// The Touchard polynomial Tₘ(c) = Σₖ S(m, k)cᵏ, S the Stirling numbers of the
/// second kind, by their recurrence S(m + 1, k) = k·S(m, k) + S(m, k − 1).
fn touchard(m: usize, c: f64) -> f64 {
    let mut stirling = vec![1.0];
    for _ in 0..m {
        let mut next = vec![0.0; stirling.len() + 1];
        for (k, value) in stirling.iter().enumerate() {
            next[k] += f64::from(u32::try_from(k).expect("small")) * value;
            next[k + 1] += value;
        }
        stirling = next;
    }
    stirling.iter().rev().fold(0.0, |sum, value| sum.mul_add(c, *value))
}

#[test]
fn gauss_increments_within_their_bound() {
    let (mut checked, mut worst) = (0, 0.0_f64);
    let mut orders = [0; 14];
    for x in references("gauss") {
        let [ratio, length, speed, depth, _, _, order] = x[..7] else {
            panic!("seven numbers first")
        };
        let rule = rule_of(order);
        let n = rule.order();
        let pitches = &x[7..7 + n];
        let [hi, lo] = x[7 + n..] else { panic!("the value last") };
        let y = gauss_increment(ratio, length, rule, pitches);
        // The rule errs by h^(2n+1)/K times a 2n-th derivative of 2^p at an
        // instant of the piece, K the rule's constant. With p = a + A sin(ωt +
        // φ), 2^p = 2^a·e^(c sin x), c = A ln 2, x = ωt + φ, whose 2n-th
        // derivative in x is e^(c sin x) times the complete Bell polynomial of
        // the derivatives of c sin x, each at most c in magnitude (Faà di
        // Bruno), so at most e^c·T₂ₙ(c), T₂ₙ the Touchard polynomial. The
        // integral is at least h·2^a·e^(−c): relatively, (hω)²ⁿ·T₂ₙ(c)·e^(2c)/K.
        let c = depth.abs() * LN_2;
        let turn = length * 2.0 * PI * speed;
        let power = (0..2 * n).fold(1.0, |power, _| power * turn);
        let truncation = power * touchard(2 * n, c) * keptone_math::exp2(2.0 * depth.abs()) / rule.constant();
        // The rule's own rounding, (⌈n/2⌉ + 6.25)u, and the pitches' at the
        // instants, each rounded once from its exact value: ln 2·u of the
        // largest at most.
        let largest = pitches.iter().fold(0.0_f64, |most, pitch| most.at_least(pitch.abs()));
        let own = f64::from(u32::try_from(n.div_ceil(2)).expect("small")) + 6.25;
        let rounding = own * U + LN_2 * U * largest;
        let limit = (rounding + truncation) * hi.abs() * SECOND_ORDER;
        let e = error(y, hi, lo);
        assert!(e <= limit, "gauss{x:?}: {y:e}, exactly {hi:e}, error {e:e} > {limit:e}");
        worst = worst.at_least(e / limit);
        checked += 1;
        orders[n - 3] += 1;
    }
    assert_eq!(checked, 500);
    assert!(orders.iter().all(|count| *count >= 35), "{orders:?}");
    println!("gauss: {checked} references, the worst error {worst:.3} of its bound");
}

#[test]
fn the_gauss_instants_within_2u() {
    let mut checked = 0;
    for x in references("instants") {
        let rule = rule_of(x[0]);
        let instants = gauss_instants(rule, x[1]);
        for (i, instant) in instants.into_iter().take(rule.order()).enumerate() {
            let (hi, lo) = (x[2 + 2 * i], x[3 + 2 * i]);
            assert!(error(instant, hi, lo) <= 2.0 * U * hi, "{x:?}: instant {i} {instant:e}");
        }
        assert!(instants[rule.order()..].iter().all(|instant| *instant == 0.0));
        checked += 1;
    }
    assert_eq!(checked, 7 * 3 * 14);
}

#[test]
fn increments_at_these_points() {
    // A still pitch: r·h·2^p, the frequency times the length.
    assert_eq!(linear_increment(1.0, 0.0, 0.0, 0.5), 0.5);
    assert_eq!(linear_increment(3.0, 4.0, 0.0, 0.25), 12.0);
    // A rise of one octave over the piece: (2 − 1)/ln 2 of the start's.
    let octave = linear_increment(1.0, 0.0, 1.0, 1.0);
    assert!((octave - 1.0 / LN_2).abs() <= 12.0 * U * octave);
    // The pitch held at 1023 octaves, finite beyond.
    assert_eq!(linear_increment(1.0, 2000.0, 0.0, 0.5), f64::from_bits(2045 << 52));
    assert_eq!(linear_increment(4.0, 1023.0, 1e300, 1.0), f64::MAX);
    assert!(linear_increment(1.0, -1e300, 1e300, 1.0).is_finite());
    // A constant pitch integrates under every rule as its weights sum, within
    // (⌈n/2⌉ + 6.25)u, a ratio of 0 stands still, and the pitch is held at
    // 1023 octaves.
    for rule in Rule::all() {
        let n = rule.order();
        let own = f64::from(u32::try_from(n.div_ceil(2)).expect("small")) + 6.25;
        let still = gauss_increment(1.0, 0.5, rule, &[3.0; 16][..n]);
        assert!((still - 4.0).abs() <= own * U * 4.0, "{n}: {still}");
        assert_eq!(gauss_increment(0.0, 0.5, rule, &[3.0, 4.0, 5.0, 6.0][..3]), 0.0);
        let held = gauss_increment(1.0, 1.0, rule, &[5000.0; 16][..n]);
        let top = f64::from_bits(2046 << 52);
        assert!(held.is_finite() && (held - top).abs() <= own * U * top, "{n}: {held}");
    }
}

/// A binary64 of magnitude below 2³⁰ and a multiple of 2⁻⁸⁰ as that multiple.
fn units(x: f64) -> i128 {
    if x == 0.0 {
        return 0;
    }
    let bits = x.to_bits();
    let exponent = i32::try_from((bits >> 52) & 0x7ff).expect("eleven bits") - 1075 + 80;
    let mantissa = i128::from((bits & 0x000f_ffff_ffff_ffff) | (1 << 52));
    let magnitude = if exponent >= 0 {
        mantissa << exponent
    } else {
        assert_eq!(mantissa & ((1 << -exponent) - 1), 0, "{x:e} is not a multiple of 2^-80");
        mantissa >> -exponent
    };
    if bits >> 63 == 1 { -magnitude } else { magnitude }
}

/// One turn, in units of 2⁻⁸⁰.
const TURN: i128 = 1 << 80;

/// A count of units of 2⁻⁸⁰ below 2⁵³ in magnitude, in turns, exactly.
fn turns_of(units: i128) -> f64 {
    let magnitude = units.unsigned_abs();
    let high = u32::try_from(magnitude >> 32).expect("below 2^64");
    let low = u32::try_from(magnitude & 0xffff_ffff).expect("32 bits");
    let value = f64::from(high).mul_add(f64::from_bits((1023 + 32) << 52), f64::from(low));
    value * f64::from_bits((1023 - 80) << 52) * if units < 0 { -1.0 } else { 1.0 }
}

/// How far a phase lies from an exact one on the circle, in turns. Every
/// increment here is a multiple of 2⁻⁸⁰ of magnitude 2⁻²⁸ or more, and so is
/// every sum that a phase rounds, the sums below 2⁻²⁸ being exact, and every
/// part that the two-sums keep: each phase is a multiple of 2⁻⁸⁰, and the
/// distance is exact.
fn distance(turns: f64, exact: i128) -> f64 {
    let d = (units(turns) - exact).rem_euclid(TURN);
    turns_of(d.min(TURN - d))
}

/// Advances a phase by these increments, and beside it a sum rounded once a
/// sample, θ + Δ then θ − ⌊θ⌋, as MATH §2.5 measures it against the phase's
/// two-sums; checks the phase against the exact sum of the increments, within
/// what its two-sums keep beside it, 2⁻⁵⁴ at most, and the roundings of their
/// small parts, N·4u² at most, none here, all of them exact; and checks the
/// rounded sum within N·2⁻⁵³. Gives both distances, in turns.
fn accumulate(start: f64, increments: impl Iterator<Item = f64>) -> (f64, f64) {
    let mut phase = Phase::new(start);
    let mut rounded = start;
    let mut exact = units(start);
    let mut count = 0_u32;
    for increment in increments {
        phase.advance(increment);
        let sum = rounded + increment;
        rounded = sum - sum.floor();
        if rounded >= 1.0 {
            rounded = 0.0;
        }
        exact += units(increment);
        count += 1;
        assert!((0.0..1.0).contains(&phase.turns()));
    }
    let n = f64::from(count);
    let error = distance(phase.turns(), exact);
    let rounded_error = distance(rounded, exact);
    assert!(error <= U + n * 4.0 * U * U, "{error:e} after {count}");
    assert!(
        rounded_error <= n * 2.0 * U,
        "rounded once a sample: {rounded_error:e} after {count}"
    );
    println!("{count} increments: {error:e} turns from the exact phase, {rounded_error:e} rounded once a sample");
    (error, rounded_error)
}

#[test]
fn steady_tones_run_at_the_frequency_of_their_increments() {
    // 20 s of a steady tone: rounded once a sample, the roundings of the same
    // increment add up rather than cancel, an error of the frequency that the
    // phase runs at, which the two-sums do not make (MATH §2.5).
    for (rate, frequency) in [
        (48_000_u32, 4.8),
        (48_000, 55.0),
        (48_000, 440.0),
        (48_000, 3520.0),
        (192_000, 4.8),
        (192_000, 440.0),
    ] {
        let step = frequency / f64::from(rate);
        let samples = 20 * rate;
        let (error, rounded) = accumulate(
            0.0,
            std::iter::repeat_n(step, usize::try_from(samples).expect("a count")),
        );
        let turns = step * f64::from(samples);
        println!(
            "{rate} Hz, a tone of {frequency} Hz: an error of the frequency of {:.1}u, and of {:.1}u rounded once a \
             sample",
            error / turns / U,
            rounded / turns / U
        );
    }
}

#[test]
fn the_phase_against_the_exact_sum() {
    // A note at 440 Hz for 20 s at 48 kHz, in steps of 440/48000 turns.
    let step = 440.0 / 48_000.0;
    accumulate(0.0, std::iter::repeat_n(step, 960_000));
    // Random increments of either sign below 1 turn, multiples of 2⁻⁸⁰.
    let mut state = 0x6163_6375_6d75_6c61_u64;
    let mut next = move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let increments: Vec<f64> = (0..200_000)
        .map(|_| {
            let r = next();
            // A mantissa of 52 bits at an exponent from 2⁻²⁸ up to 2⁻¹.
            let exponent = 1023 - 28 + (r % 28);
            let magnitude = f64::from_bits((exponent << 52) | (next() >> 12));
            if r & (1 << 40) == 0 { magnitude } else { -magnitude }
        })
        .collect();
    accumulate(0.25, increments.into_iter());
}

#[test]
fn a_phase_stays_within_a_turn() {
    for turns in [0.0, 0.5, 1.0, -0.25, 2.75, -1e-20, 1e15 + 0.5] {
        let phase = Phase::new(turns);
        assert!((0.0..1.0).contains(&phase.turns()), "{turns}: {}", phase.turns());
    }
    assert_eq!(Phase::new(-0.25).turns(), 0.75);
    assert_eq!(Phase::new(-1e-20).turns(), 0.0);
    // Just below a whole turn, 1 − 2⁻⁶⁰, a sum rounds to 1, which is 0, and
    // −2⁻⁶⁰ is kept beside it; an increment of 0 then brings the phase below
    // 0, and a turn added brings it back.
    let tiny = f64::from_bits((1023 - 60) << 52);
    let mut phase = Phase::new(tiny);
    phase.advance(-2.0 * tiny);
    assert_eq!(phase.turns(), 0.0);
    phase.advance(0.0);
    assert_eq!(phase.turns(), 0.0);
    phase.advance(0.5);
    assert_eq!(phase.turns(), 0.5);
    // An increment of 2⁵² turns or more, a whole number of turns, leaves the
    // phase as it was.
    for big in [BIG, 1e20, f64::MAX] {
        let mut phase = Phase::new(0.25);
        phase.advance(big);
        assert_eq!(phase.turns(), 0.25, "{big:e}");
    }
}

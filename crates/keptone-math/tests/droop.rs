// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The droop equaliser's fit against mpmath (docs/MATH.md §10.7, §16): the
//! target of every line of `tests/data/droop.txt`, which
//! `scripts/droop_references.py` computes at 60 digits, within the bound that
//! `droop::target` documents, for orders 1 to 3 and caps from the least
//! subnormal binary64 to the largest finite one; the function fitted above the
//! passband within its bound; the DCT-I's coefficients within theirs, and the
//! series interpolating its values; the curvature at least the error's second
//! derivative, and the check's bound at least the error, at 129 points of the
//! passbands of 22 designs, for the fits themselves, for series that their
//! check's points could not see between them and for goals from 1 neper down;
//! the fits: the defaults' terms, each fit the first to meet its goal, and the
//! floor's place where the tolerance lies below it; the flattened series'
//! convergence against the target's own; and the refusals.

use core::f64::consts::LN_2;
use keptone_math::droop::{
    Fit, attest, check, coefficients, curvature, design, fit, fitted, needed, response, series, tail, taps, target,
};
use keptone_math::log2;
use keptone_math::{MinMax, cos2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// ln 10/20, the nepers of a decibel.
const NEPERS: f64 = core::f64::consts::LN_10 / 20.0;

/// The defaults' passband, min(20 kHz, 0.45 fₛ), over the engine's rate.
fn passband(host: f64, factor: f64) -> f64 {
    f64::at_most(20000.0, 0.45 * host) / (host * factor)
}

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

/// The lines of the references of this kind, split into words.
fn lines(kind: &str) -> Vec<Vec<&'static str>> {
    include_str!("data/droop.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == kind)
        .collect()
}

/// Whether two ways of one value lie within so many u of each other, relatively to
/// the larger.
fn near(a: f64, b: f64, units: f64) -> bool {
    (a - b).abs() <= units * U * a.abs().at_least(b.abs())
}

/// Whether two fits are of one series: as many terms, each within some u of the
/// target's largest value, 6 dB, and their bounds alike.
fn alike(a: &Fit, b: &Fit) -> bool {
    let mut terms = a.coefficients.iter().zip(&b.coefficients);
    a.coefficients.len() == b.coefficients.len()
        && terms.all(|(a, b)| (a - b).abs() <= 1e-14)
        && (a.bound - b.bound).abs() <= 1e-12
}

/// The target's bound: 7ur and 2⁻¹⁰⁷².
fn target_bound(order: u32) -> f64 {
    7.0 * U * f64::from(order) + f64::from_bits(4)
}

/// The function fitted's bound: 14ur and 2⁻¹⁰⁷².
fn fitted_bound(order: u32) -> f64 {
    14.0 * U * f64::from(order) + f64::from_bits(4)
}

/// The series' rounding, u(8.8A + 3.5B) + (N + 1)2⁻¹⁰⁷⁴.
fn evaluation(c: &[f64]) -> f64 {
    let (mut weighted, mut plain) = (0.0_f64, 0.0_f64);
    for (k, &value) in (0_u32..).zip(c) {
        let size = if k == 0 { value.abs() } else { 2.0 * value.abs() };
        weighted += f64::from(k) * size;
        plain += size;
    }
    U * 8.8_f64.mul_add(weighted, 3.5 * plain) + f64::from(u32::try_from(c.len()).expect("a count")) * f64::from_bits(1)
}

/// A design of the references: r, p, C, and at t = min(p, 1/2)(i/128), L and
/// L″ in ω, each a double-double.
struct Design {
    order: u32,
    passband: f64,
    cap: f64,
    dense: Vec<(f64, f64, f64, f64)>,
}

fn designs() -> Vec<Design> {
    let mut out: Vec<Design> = Vec::new();
    for words in lines("design") {
        out.push(Design {
            order: words[2].parse().expect("r"),
            passband: bits(words[3]),
            cap: bits(words[4]),
            dense: Vec::new(),
        });
    }
    for words in lines("dense") {
        let number: usize = words[1].parse().expect("a design's number");
        out[number]
            .dense
            .push((bits(words[3]), bits(words[4]), bits(words[5]), bits(words[6])));
    }
    assert_eq!(out.len(), 22);
    out
}

/// t of the dense point i of a design.
fn dense_turns(design: &Design, i: usize) -> f64 {
    design.passband.at_most(0.5) * (f64::from(u32::try_from(i).expect("an index")) / 128.0)
}

/// The values of the function fitted, or of the target where `flatten` is
/// false, at the N + 1 points j/(2N).
fn values(n: u32, design: &Design, flatten: bool) -> Vec<f64> {
    (0..=n)
        .map(|j| {
            let t = f64::from(j) / f64::from(2 * n);
            if flatten {
                fitted(t, design.passband, design.order, design.cap)
            } else {
                target(t, design.order, design.cap)
            }
        })
        .collect()
}

/// The largest |T̂ − L| of a series at a design's dense points, the series as
/// binary64 sums it.
fn dense_error(c: &[f64], design: &Design) -> f64 {
    let mut worst = 0.0_f64;
    for (i, &(high, low, _, _)) in design.dense.iter().enumerate() {
        let error = ((series(c, dense_turns(design, i)) - high) - low).abs();
        worst = worst.at_least(error);
    }
    worst
}

#[test]
fn targets_within_their_bound() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in lines("target") {
        let order: u32 = words[1].parse().expect("r");
        let (cap, t, high, low) = (bits(words[2]), bits(words[3]), bits(words[4]), bits(words[5]));
        let value = target(t, order, cap);
        let error = ((value - high) - low).abs();
        let limit = target_bound(order);
        assert!(
            error <= limit,
            "r = {order}, C = {cap:e}, t = {t:e}: {value:e} errs by {error:e}, beyond {limit:e}"
        );
        worst = worst.at_least(error / limit);
        count += 1;
    }
    assert!(count >= 2000, "{count} targets");
    println!("the worst {worst:.3} of the bound over {count} targets");
}

#[test]
fn targets_rise_from_zero_to_the_cap() {
    for order in 1..=3 {
        for cap in [f64::from_bits(1), 1e-300, 1e-6, 0.01, 1.0, 6.0, 20.0, 1e300] {
            assert_eq!(target(0.0, order, cap).to_bits(), 0, "r = {order}, C = {cap:e}");
            let top = cap * NEPERS * (1.0 + 3.4e-4 / 8.0) + target_bound(order);
            let mut previous = 0.0;
            for i in 1..=512 {
                let t = f64::from(i) / 1024.0;
                let value = target(t, order, cap);
                assert!(
                    value <= top,
                    "r = {order}, C = {cap:e}, t = {t}: {value:e} above the cap"
                );
                assert!(
                    value >= previous - 2.0 * target_bound(order),
                    "r = {order}, C = {cap:e}, t = {t}: {value:e} falls"
                );
                previous = value;
            }
        }
    }
}

#[test]
fn fitted_within_their_bound() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for words in lines("fitted") {
        let order: u32 = words[1].parse().expect("r");
        let (p, cap, t, high, low) = (
            bits(words[2]),
            bits(words[3]),
            bits(words[4]),
            bits(words[5]),
            bits(words[6]),
        );
        let value = fitted(t, p, order, cap);
        let error = ((value - high) - low).abs();
        let limit = fitted_bound(order);
        assert!(
            error <= limit,
            "r = {order}, p = {p:e}, C = {cap:e}, t = {t:e}: {value:e} errs by {error:e}, beyond {limit:e}"
        );
        worst = worst.at_least(error / limit);
        count += 1;
    }
    assert!(count >= 200, "{count} values");
    println!("the worst {worst:.3} of the bound over {count} values above the passbands");
}

#[test]
fn fitted_is_the_target_up_to_the_passband() {
    for design in designs() {
        for (i, _) in design.dense.iter().enumerate() {
            let t = dense_turns(&design, i);
            let apart = fitted(t, design.passband, design.order, design.cap) - target(t, design.order, design.cap);
            assert!(apart.abs() <= fitted_bound(design.order) + target_bound(design.order));
        }
    }
    for i in 0..=64 {
        let t = f64::from(i) / 128.0;
        assert!((fitted(t, 0.68, 2, 6.0) - target(t, 2, 6.0)).abs() <= fitted_bound(2) + target_bound(2));
    }
    let p = passband(48000.0, 2.0);
    let at = (0.5 - p).mul_add(93.0 / 128.0, p);
    // `at` within 2u of its place, where the target rises by less than 40 nepers a cycle.
    let apart = (fitted(0.5, p, 2, 6.0) - target(at, 2, 6.0)).abs();
    assert!(apart <= fitted_bound(2) + target_bound(2) + 80.0 * U);
}

/// A DCT-I case of the references: N, its values, and the exact coefficients
/// as double-doubles.
type Dct = (u32, Vec<f64>, Vec<(f64, f64)>);

fn dcts() -> Vec<Dct> {
    let mut out: Vec<Dct> = Vec::new();
    for words in lines("dct") {
        let values = words[2..].iter().map(|word| bits(word)).collect();
        out.push((words[1].parse().expect("N"), values, Vec::new()));
    }
    for words in lines("coefficient") {
        let n: u32 = words[1].parse().expect("N");
        let case = out.iter_mut().find(|case| case.0 == n).expect("its values");
        case.2.push((bits(words[3]), bits(words[4])));
    }
    out
}

#[test]
fn coefficients_within_their_bound() {
    let mut worst = 0.0_f64;
    for (n, values, expected) in dcts() {
        assert_eq!(values.len(), expected.len());
        let c = coefficients(&values).expect("N a power of two");
        let largest = values.iter().fold(0.0_f64, |most, v| most.at_least(v.abs()));
        let steps = f64::from(n + 3) * U;
        let gamma = steps / (1.0 - steps);
        for (k, (&value, &(high, low))) in c.iter().zip(&expected).enumerate() {
            let error = ((value - high) - low).abs();
            let limit = if k == expected.len() - 1 {
                gamma * largest / 2.0
            } else {
                gamma * largest
            };
            assert!(
                error <= limit,
                "N = {n}, k = {k}: {value:e} errs by {error:e}, beyond {limit:e}"
            );
            worst = worst.at_least(error / limit);
        }
        for (j, &value) in (0_u32..).zip(&values) {
            let t = f64::from(j) / f64::from(2 * n);
            let error = (series(&c, t) - value).abs();
            let limit = evaluation(&c) + f64::from(2 * n + 1) * gamma * largest;
            assert!(
                error <= limit,
                "N = {n}, j = {j}: the series errs by {error:e} at its point"
            );
        }
    }
    println!("the worst {worst:.3} of the bound over the coefficients");
}

#[test]
fn coefficients_refuse_what_is_not_a_power_of_two() {
    assert_eq!(coefficients(&[]), None);
    assert_eq!(coefficients(&[1.0]), None);
    assert_eq!(coefficients(&[1.0, 2.0, 3.0, 4.0]), None);
    assert_eq!(coefficients(&[1.0; 7]), None);
    assert_eq!(coefficients(&[1.0, 1.0]), Some(vec![1.0, 0.0]));
    assert_eq!(coefficients(&[3.0, 3.0, 3.0]), Some(vec![3.0, 0.0, 0.0]));
}

/// T̂″ in ω of a series at t: −2Σₖ k²cₖ cos 2πkt.
fn second(c: &[f64], t: f64) -> (f64, f64) {
    let (mut sum, mut size) = (0.0_f64, 0.0_f64);
    for (k, &value) in (0_u32..).zip(c).skip(1) {
        let weight = 2.0 * f64::from(k) * f64::from(k) * value;
        sum -= weight * cos2pi(f64::from(k) * t);
        size += weight.abs();
    }
    (sum, size)
}

/// The coefficient vectors that the checks are tried on, for a design: the
/// series of no term, its series of 8, 16 and 32 terms, flattened and not, and
/// these with ripples at k = N/2 and N, of 10⁻³ and 10⁻¹ nepers.
fn series_of(design: &Design) -> Vec<Vec<f64>> {
    let mut out = vec![vec![0.0]];
    for n in [8_u32, 16, 32] {
        for flatten in [true, false] {
            let c = coefficients(&values(n, design, flatten)).expect("a series");
            for (k, size) in [(n / 2, 1e-3), (n, 1e-3), (n / 2, 1e-1), (n, 1e-1)] {
                let mut rippled = c.clone();
                rippled[usize::try_from(k).expect("an index")] += size;
                out.push(rippled);
            }
            out.push(c);
        }
    }
    out
}

#[test]
fn curvatures_hold_the_errors_second_derivative() {
    let mut worst = 0.0_f64;
    for design in designs() {
        for c in series_of(&design) {
            let bound = curvature(&c, design.passband, design.order);
            let slack = f64::from(4 * u32::try_from(c.len()).expect("a count") + 64) * U;
            for (i, &(_, _, high, low)) in design.dense.iter().enumerate() {
                let (value, size) = second(&c, dense_turns(&design, i));
                let error = ((value - high) - low).abs() - slack * size;
                assert!(
                    error <= bound,
                    "r = {}, p = {:e}, C = {:e}, i = {i}: |E''| = {error:e} beyond {bound:e}",
                    design.order,
                    design.passband,
                    design.cap
                );
                worst = worst.at_least(error / bound);
            }
        }
    }
    println!("the worst |E''| at the dense points, {worst:.3} of the curvature");
}

#[test]
fn curvatures_hold_the_target_at_its_knees() {
    let mut worst = 0.0_f64;
    let mut count = 0;
    for words in lines("knee") {
        let order: u32 = words[1].parse().expect("r");
        let (p, cap, high, low) = (bits(words[2]), bits(words[3]), bits(words[5]), bits(words[6]));
        let size = (high + low).abs();
        let bound = curvature(&[0.0], p, order);
        assert!(
            size <= bound,
            "r = {order}, p = {p:e}, C = {cap:e}: |L''| = {size:e} beyond {bound:e}"
        );
        worst = worst.at_least(size / bound);
        count += 1;
    }
    assert_eq!(count, 15);
    println!("the knees' |L''|, at most {worst:.3} of the curvature");
}

#[test]
fn checks_hold_the_error_at_the_dense_points() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for design in designs() {
        for c in series_of(&design) {
            for goal in [1.0, 1e-2, 1e-3, 1e-4, 1e-5] {
                let checked = check(&c, design.passband, design.order, design.cap, goal).expect("a check");
                let error = dense_error(&c, &design) - evaluation(&c);
                assert!(
                    error <= checked.bound,
                    "r = {}, p = {:e}, C = {:e}, N = {}, goal {goal:e}: the error {error:e} beyond the bound {:e}",
                    design.order,
                    design.passband,
                    design.cap,
                    c.len() - 1,
                    checked.bound
                );
                worst = worst.at_least(error / checked.bound);
                count += 1;
            }
        }
    }
    assert!(count >= 3000, "{count} checks");
    println!("the worst error at the dense points, {worst:.3} of its check's bound, over {count} checks");
}

#[test]
fn fits_at_the_defaults() {
    for (host, factor, terms) in [
        (44100.0, 2.0, 8),
        (48000.0, 2.0, 8),
        (96000.0, 2.0, 8),
        (192_000.0, 2.0, 8),
        (44100.0, 1.0, 16),
        (48000.0, 1.0, 16),
        (96000.0, 1.0, 8),
        (192_000.0, 1.0, 8),
        (44100.0, 4.0, 8),
        (48000.0, 4.0, 8),
        (96000.0, 4.0, 8),
        (192_000.0, 4.0, 8),
    ] {
        let made = fit(passband(host, factor), 2, 6.0, 0.01).expect("a fit");
        assert_eq!(made.coefficients.len() - 1, terms, "{host} Hz, M = {factor}");
        let half = 0.5 * (0.01 * NEPERS) * 4.0_f64.mul_add(-U, 1.0);
        assert!(near(made.goal, half, 4.0), "{host} Hz, M = {factor}: the goal");
        assert!(made.bound <= made.goal && made.floor < 1e-12);
    }
}

#[test]
fn fits_are_the_first_to_meet_their_goal() {
    let mut count = 0;
    for design in designs() {
        // A passband that reaches 1/2 holds the kink that the series sees
        // there, which it meets with 8192 terms at 10⁻⁴ dB; one just below
        // flattens over a narrow band, with 2048 terms at 10⁻⁶ dB.
        let tolerances: &[f64] = match design.passband {
            p if p >= 0.5 => &[1.0, 0.01],
            p if p > 0.49 => &[1.0, 0.01, 1e-4],
            _ => &[1.0, 0.01, 1e-4, 1e-6],
        };
        for &tolerance in tolerances {
            let made = fit(design.passband, design.order, design.cap, tolerance).expect("a fit");
            let n = made.coefficients.len() - 1;
            assert!(n >= 8 && n.is_power_of_two());
            let half = 0.5 * (tolerance * NEPERS) * 4.0_f64.mul_add(-U, 1.0);
            assert!(near(made.goal, half.at_least(made.floor), 4.0));
            assert!(made.bound <= made.goal);
            let error = dense_error(&made.coefficients, &design) - evaluation(&made.coefficients);
            assert!(
                error <= made.bound,
                "tolerance {tolerance:e}: {error:e} beyond {:e}",
                made.bound
            );
            let again = check(&made.coefficients, design.passband, design.order, design.cap, made.goal);
            let again = again.expect("a check");
            assert!((again.bound - made.bound).abs() <= made.floor && again.points == made.points);
            if n > 8 && made.goal > made.floor {
                let fewer = coefficients(&values(u32::try_from(n / 2).expect("N"), &design, true)).expect("a series");
                let before = check(&fewer, design.passband, design.order, design.cap, made.goal).expect("a check");
                assert!(
                    before.bound > made.goal,
                    "tolerance {tolerance:e}: N = {} would have met it",
                    n / 2
                );
            }
            count += 1;
        }
    }
    assert_eq!(count, 85);
}

#[test]
fn tolerances_below_the_floor_take_it() {
    let p = passband(48000.0, 2.0);
    let made = fit(p, 2, 6.0, 1e-12).expect("a fit");
    assert!(made.goal > 0.5 * 1e-12 * NEPERS);
    assert!(near(made.goal, made.floor, 4.0));
    assert!(made.bound <= made.floor);
    assert_eq!(made.coefficients.len() - 1, 128);
    for tolerance in [1e-14, 1e-100, f64::from_bits(1)] {
        let same = fit(p, 2, 6.0, tolerance).is_some_and(|fit| alike(&fit, &made));
        assert!(same, "tolerance {tolerance:e}");
    }
    println!(
        "48 kHz, M = 2: N = {} and the floor {:e} dB",
        made.coefficients.len() - 1,
        made.floor / NEPERS
    );
}

#[test]
fn passbands_beyond_half_are_half() {
    for (order, beyond) in [(2, 0.68), (1, f64::MAX)] {
        let [beyond, half] = [beyond, 0.5].map(|passband| fit(passband, order, 6.0, 0.01).expect("a fit"));
        assert!(alike(&beyond, &half), "r = {order}");
    }
}

#[test]
fn the_flattened_series_converges_faster() {
    let wanted = (passband(48000.0, 2.0).to_bits(), 6.0_f64.to_bits(), 2);
    let design = designs()
        .into_iter()
        .find(|d| (d.passband.to_bits(), d.cap.to_bits(), d.order) == wanted);
    let design = design.expect("48 kHz at M = 2");
    let decibels = |n: u32, flatten: bool| {
        dense_error(&coefficients(&values(n, &design, flatten)).expect("a series"), &design) / NEPERS
    };
    let (flat16, flat64, plain16, plain64) = (
        decibels(16, true),
        decibels(64, true),
        decibels(16, false),
        decibels(64, false),
    );
    println!("N = 16: {flat16:.3e} dB flattened, {plain16:.3e} as it is; N = 64: {flat64:.3e}, {plain64:.3e}");
    assert!(flat16 < 1.8e-6 && flat64 < 1.8e-9, "{flat16:e}, {flat64:e}");
    assert!(plain16 > 8.0e-4 && plain64 > 6.0e-5, "{plain16:e}, {plain64:e}");
}

#[test]
fn refusals() {
    let p = passband(48000.0, 2.0);
    assert!(fit(p, 2, 6.0, 0.01).is_some());
    assert_eq!(fit(p, 0, 6.0, 0.01), None);
    for cap in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(fit(p, 2, cap, 0.01), None, "C = {cap}");
    }
    for tolerance in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(fit(p, 2, 6.0, tolerance), None, "tolerance {tolerance}");
    }
    for bad in [-1.0, -0.0001, f64::NAN] {
        assert_eq!(fit(bad, 2, 6.0, 0.01), None, "p = {bad}");
    }
    let c = fit(p, 2, 6.0, 0.01).expect("a fit").coefficients;
    assert!(check(&c, p, 2, 6.0, 1e-3).is_some());
    assert_eq!(check(&[], p, 2, 6.0, 1e-3), None);
    assert_eq!(check(&[1.0, f64::NAN], p, 2, 6.0, 1e-3), None);
    assert_eq!(check(&c, p, 0, 6.0, 1e-3), None);
    assert_eq!(check(&c, p, 2, 0.0, 1e-3), None);
    assert_eq!(check(&c, f64::NAN, 2, 6.0, 1e-3), None);
    for goal in [0.0, -1.0, f64::NAN, 1e-300] {
        assert_eq!(check(&c, p, 2, 6.0, goal), None, "goal {goal:e}");
    }
    assert_eq!(
        check(&c, p, 2, 6.0, f64::INFINITY).map(|checked| checked.points),
        Some(1)
    );
    assert_eq!(check(&c, 0.0, 2, 6.0, 1e-3).map(|checked| checked.points), Some(1));
}

/// A series of the references: its coefficients, its exact taps as
/// double-doubles, and the exact sums of |hₙ| beyond M.
struct Series {
    coefficients: Vec<f64>,
    taps: Vec<(f64, f64)>,
    tails: Vec<(usize, f64, f64)>,
}

fn all_series() -> Vec<Series> {
    let mut out: Vec<Series> = Vec::new();
    for words in lines("series") {
        out.push(Series {
            coefficients: words[2..].iter().map(|word| bits(word)).collect(),
            taps: Vec::new(),
            tails: Vec::new(),
        });
    }
    for words in lines("tap") {
        let number: usize = words[1].parse().expect("a series' number");
        out[number].taps.push((bits(words[3]), bits(words[4])));
    }
    for words in lines("tail") {
        let number: usize = words[1].parse().expect("a series' number");
        let last: usize = words[2].parse().expect("M");
        out[number].tails.push((last, bits(words[3]), bits(words[4])));
    }
    assert_eq!(out.len(), 10);
    out
}

#[test]
fn taps_within_their_bounds() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for case in all_series() {
        let last = case.taps.len() - 1;
        let made = taps(&case.coefficients, last).expect("taps");
        assert_eq!((made.values.len(), made.errors.len()), (last + 1, last + 1));
        for (n, (&value, &(high, low))) in made.values.iter().zip(&case.taps).enumerate() {
            let error = ((value - high) - low).abs();
            let limit = made.errors[n];
            assert!(
                error <= limit,
                "N = {}, n = {n}: {value:e} errs by {error:e}, beyond {limit:e}",
                case.coefficients.len() - 1
            );
            if limit > 0.0 {
                worst = worst.at_least(error / limit);
            }
            count += 1;
        }
    }
    assert!(count >= 400, "{count} taps");
    println!("the worst {worst:.3} of the bound over {count} taps");
}

#[test]
fn tails_hold_the_taps_left_out() {
    let (mut loosest, mut count) = (0.0_f64, 0);
    for case in all_series() {
        for &(last, high, low) in &case.tails {
            let bound = tail(&case.coefficients, last);
            let exact = high + low;
            assert!(
                exact <= bound,
                "N = {}, M = {last}: the tail {exact:e} beyond the bound {bound:e}",
                case.coefficients.len() - 1
            );
            if exact > 0.0 && bound.is_finite() {
                loosest = loosest.at_least(bound / exact);
            }
            count += 1;
        }
    }
    assert!(count >= 30, "{count} tails");
    println!("the bounds at most {loosest:.3e} times their tails, over {count}");
}

#[test]
fn responses_within_their_bound() {
    let mut filters: Vec<Vec<f64>> = Vec::new();
    for words in lines("filter") {
        filters.push(words[2..].iter().map(|word| bits(word)).collect());
    }
    let mut worst = 0.0_f64;
    for words in lines("response") {
        let taps: &[f64] = &filters[words[1].parse::<usize>().expect("a filter's number")];
        let (turns, real, imaginary) = (
            bits(words[2]),
            bits(words[3]) + bits(words[4]),
            bits(words[5]) + bits(words[6]),
        );
        let (weighted, plain) = (0_u32..).zip(taps).fold((0.0_f64, 0.0_f64), |(a, b), (n, h)| {
            (f64::from(n).mul_add(h.abs(), a), b + h.abs())
        });
        let limit = U * 8.8_f64.mul_add(weighted, 3.5 * plain)
            + f64::from(u32::try_from(taps.len()).expect("a count")) * f64::from_bits(1);
        let (re, im) = response(taps, turns);
        for (value, exact) in [(re, real), (im, imaginary)] {
            let error = (value - exact).abs();
            assert!(
                error <= limit,
                "M = {}, t = {turns}: {value:e} errs by {error:e}",
                taps.len() - 1
            );
            worst = worst.at_least(error / limit);
        }
    }
    assert_eq!(response(&[], 0.3), (0.0, 0.0));
    println!("the worst {worst:.3} of the bound over the responses");
}

/// The tolerances a design is tried at: fewer where its passband reaches 1/2.
fn tolerances(design: &Design) -> &'static [f64] {
    if design.passband > 0.49 {
        &[1.0, 0.01]
    } else {
        &[1.0, 0.01, 1e-4]
    }
}

#[test]
fn designs_attest_their_responses() {
    let (mut worst, mut count) = (0.0_f64, 0);
    for case in designs() {
        for &tolerance in tolerances(&case) {
            let made = design(case.passband, case.order, case.cap, tolerance).expect("a design");
            let check = made.attest;
            assert!(check.bound <= check.goal);
            let whole = (tolerance * NEPERS) * 4.0_f64.mul_add(-U, 1.0);
            assert!(near(check.goal, whole.at_least(made.fit.bound + check.floor), 4.0));
            let taps = &made.taps.values;
            let (weighted, plain) = (0_u32..).zip(taps).fold((0.0_f64, 0.0_f64), |(a, b), (n, h)| {
                (f64::from(n).mul_add(h.abs(), a), b + h.abs())
            });
            let evaluation = U * 8.8_f64.mul_add(weighted, 3.5 * plain)
                + f64::from(u32::try_from(taps.len()).expect("a count")) * f64::from_bits(1);
            for (i, &(high, low, _, _)) in case.dense.iter().enumerate() {
                let (re, im) = response(taps, dense_turns(&case, i));
                let square = re.mul_add(re, im * im);
                let size = square.sqrt();
                let log = 0.5 * LN_2 * log2(square);
                let slack = 4.0 * evaluation / size + 16.0 * U * (1.0 + log.abs());
                let error = ((log - high) - low).abs();
                assert!(
                    error <= check.bound + slack,
                    "p = {:e}, C = {:e}, tolerance {tolerance:e}, i = {i}: {error:e} beyond {:e}",
                    case.passband,
                    case.cap,
                    check.bound
                );
                worst = worst.at_least(error / check.bound);
                count += 1;
            }
        }
    }
    println!("the worst error at the dense points, {worst:.3} of its design's bound, over {count} points");
}

#[test]
fn designs_take_the_fewest_taps() {
    for case in designs() {
        for &tolerance in tolerances(&case) {
            let made = design(case.passband, case.order, case.cap, tolerance).expect("a design");
            let last = made.taps.values.len() - 1;
            let again = attest(&made.fit, &made.taps, tolerance).expect("an attest");
            for (again, made) in [
                (again.bound, made.attest.bound),
                (again.floor, made.attest.floor),
                (again.goal, made.attest.goal),
            ] {
                assert!((again - made).abs() <= 1e-9 * made, "{again:e} against {made:e}");
            }
            if last > 0 {
                let fewer = taps(&made.fit.coefficients, last - 1).expect("taps");
                // Each tap within its error of the exact one, whatever comes after it.
                for (n, &tap) in fewer.values.iter().enumerate() {
                    let errors = fewer.errors[n] + made.taps.errors[n];
                    assert!((tap - made.taps.values[n]).abs() <= errors, "h{n}");
                }
                let before = attest(&made.fit, &fewer, tolerance).expect("an attest");
                assert!(
                    before.bound > before.goal,
                    "p = {:e}: {last} taps would have met it",
                    case.passband
                );
            }
        }
    }
}

#[test]
fn designs_at_the_defaults() {
    for (host, factor, terms, count) in [
        (44100.0, 2.0, 8, 11),
        (48000.0, 2.0, 8, 10),
        (96000.0, 2.0, 8, 8),
        (192_000.0, 2.0, 8, 7),
        (44100.0, 1.0, 16, 19),
        (48000.0, 1.0, 16, 19),
        (48000.0, 4.0, 8, 8),
    ] {
        let made = design(passband(host, factor), 2, 6.0, 0.01).expect("a design");
        assert_eq!(
            (made.fit.coefficients.len() - 1, made.taps.values.len()),
            (terms, count),
            "{host} Hz, M = {factor}"
        );
        assert!(made.attest.bound <= 0.01 * NEPERS);
        assert!(needed(passband(host, factor), 2, 0.01));
    }
}

#[test]
fn auto_takes_the_equaliser_where_the_droop_exceeds_the_tolerance() {
    let p = passband(48000.0, 2.0);
    let droop = -2.0 * LN_2 * log2(keptone_math::sinc(p)) / NEPERS;
    assert!(droop > 1.25 && droop < 1.27, "{droop}");
    assert!(needed(p, 2, droop * 0.999));
    assert!(!needed(p, 2, droop * 1.001));
    assert!(!needed(p, 0, 0.01));
    assert!(!needed(0.0, 2, 1e-300));
    assert!(
        needed(0.68, 1, 3.9),
        "a passband beyond 1/2 is 1/2: r ln(π/2) is 3.92 dB"
    );
    assert!(!needed(0.68, 1, 3.93));
}

#[test]
fn designs_below_the_floor_take_it() {
    let p = passband(48000.0, 2.0);
    let made = design(p, 2, 6.0, 1e-14).expect("a design");
    let check = made.attest;
    assert!(check.goal > 1e-14 * NEPERS, "{:e}", check.goal);
    assert!(near(check.goal, made.fit.bound + check.floor, 4.0));
    assert!(check.bound <= check.goal);
    let below = design(p, 2, 6.0, 1e-100).expect("a design");
    assert!(alike(&below.fit, &made.fit) && below.taps.values.len() == made.taps.values.len());
}

#[test]
fn a_target_all_but_flat_takes_one_tap() {
    let made = design(passband(48000.0, 2.0), 2, 1e-300, 0.01).expect("a design");
    assert_eq!(made.taps.values.len(), 1);
    assert!(made.attest.bound <= made.attest.goal);
}

#[test]
fn designs_refuse_what_fits_refuse() {
    let p = passband(48000.0, 2.0);
    assert_eq!(design(p, 0, 6.0, 0.01), None);
    assert_eq!(design(p, 2, f64::NAN, 0.01), None);
    assert_eq!(design(p, 2, 6.0, 0.0), None);
    assert_eq!(taps(&[], 3), None);
    assert_eq!(taps(&[1.0, f64::NAN], 3), None);
    assert_eq!(taps(&[0.0], 0).map(|made| made.values), Some(vec![1.0]));
    assert_eq!(tail(&[0.5], 0), 0.0_f64.at_least(tail(&[0.5], 0)));
}

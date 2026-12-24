// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The feedback (docs/MATH.md §9) against the exact values of its laws at
//! binary64 inputs that `scripts/feedback_references.py` computed
//! (`tests/data/feedback.txt`): κ, β, the point solution and the clamped one
//! within the bounds that their functions document; the DX7's recurrence and
//! the relaxation's samples, in the order of their time, within the bounds of
//! their errors that the script followed through them; the relaxation's order
//! 2 as its substeps double; and the values that they give exactly.

use std::f64::consts::TAU;

use keptone_engine::feedback::{Discrete, Relaxation, beta, clamped, kappa, lag, point, substeps};
use keptone_math::{MinMax, cos2pi, exp2, sin2pi};

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The bounds below are first order in u; their terms of the order of u² are
/// far below this share of them.
const SECOND_ORDER: f64 = 1.0 + 1e-6;

/// Two steps of the subnormals, beside a bound, for values in the subnormal
/// range.
const SUBNORMAL: f64 = f64::from_bits(2);

/// `feedback.max_iterations`'s default (MATH §17).
const ITERATIONS: u64 = 16;

/// 2⁻⁵⁰⁰, `engine.flush_below`'s default (MATH §17).
const TINY: f64 = f64::from_bits(0x20b0_0000_0000_0000);

/// The default of `feedback.tau_s`, 1.5/49096 s (MATH §17).
const TAU_S: f64 = 1.5 / 49_096.0;

/// The lines of the references: each a word and its numbers.
fn lines() -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/feedback.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let word = words.next().expect("a word").to_owned();
            (word, words.map(number).collect())
        })
        .collect()
}

/// |y − (hi + lo)|: y − hi is exact where the two are close (Sterbenz), and
/// the subtraction of lo rounds at the order of u² of the result.
fn error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

/// A whole count of substeps from a line.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [1, 64] converts exactly"
)]
fn count(value: f64) -> u64 {
    assert!(
        (1.0..=64.0).contains(&value) && value.fract() == 0.0,
        "a count: {value}"
    );
    value as u64
}

/// Asserts that a value lies within its bound, and gives its share of it.
fn within(name: &str, y: f64, hi: f64, lo: f64, bound: f64) -> f64 {
    let limit = bound * SECOND_ORDER + SUBNORMAL;
    let e = error(y, hi, lo);
    assert!(e <= limit, "{name}: {y:e}, exactly {hi:e}: {e:e} > {limit:e}");
    e / limit
}

#[test]
fn the_laws_within_their_bounds() {
    let (mut counted, mut worst) = ([0_usize; 4], [0.0_f64; 4]);
    for (word, x) in lines() {
        let (index, share) = match word.as_str() {
            "kappa" => (0, within("kappa", kappa(x[0]), x[1], x[2], x[3])),
            "beta" => (1, within("beta", beta(x[0], x[1]), x[2], x[3], x[4])),
            "point" => (
                2,
                within("point", point(x[0], x[1], x[2], ITERATIONS), x[3], x[4], x[5]),
            ),
            "clamped" => {
                let y = clamped(x[0], x[1], x[2], x[3], ITERATIONS);
                (3, within("clamped", y, x[4], x[5], x[6]))
            }
            _ => continue,
        };
        counted[index] += 1;
        worst[index] = worst[index].at_least(share);
    }
    assert!(counted.iter().all(|&n| n >= 400), "{counted:?}");
    println!("κ, β, point and clamped: {counted:?} lines, the worst errors {worst:.3?} of their bounds");
}

/// A scenario's state as the test drives it.
enum Run {
    /// The DX7's recurrence at a κ.
    Discrete(Discrete, f64),
    /// The relaxation at κ, τ and the engine's rate.
    Relaxation(Relaxation, f64, f64, f64),
}

#[test]
fn the_recurrence_and_the_relaxation_run_as_the_references_do() {
    let (mut steps, mut samples, mut worst_step, mut worst_output, mut worst_lag) = (0, 0, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut run: Option<Run> = None;
    for (word, x) in lines() {
        match word.as_str() {
            "kappa" | "beta" | "point" | "clamped" => {}
            "discrete" => run = Some(Run::Discrete(Discrete::new(), x[0])),
            "relaxation" => run = Some(Run::Relaxation(Relaxation::new(), x[0], x[1], x[2])),
            "step" => {
                let Some(Run::Discrete(state, kappa)) = run.as_mut() else {
                    panic!("a recurrence first");
                };
                let y = state.output(x[0], x[1], *kappa);
                worst_step = worst_step.at_least(within("step", y, x[2], x[3], x[4]));
                steps += 1;
            }
            "sample" => {
                let Some(Run::Relaxation(state, kappa, tau, rate)) = run.as_mut() else {
                    panic!("a relaxation first");
                };
                let m = count(x[0]);
                let end = 1 + 2 * (usize::try_from(m).expect("a count") + 1);
                let pairs = &x[1..end];
                let at = |j: u64| {
                    let j = usize::try_from(j).expect("an index");
                    (pairs[2 * j], pairs[2 * j + 1])
                };
                let y = state.output(at, m, *kappa, *tau, *rate, ITERATIONS);
                let rest = &x[end..];
                worst_output = worst_output.at_least(within("output", y, rest[0], rest[1], rest[2]));
                worst_lag = worst_lag.at_least(within("lag", state.lagged(), rest[3], rest[4], rest[5]));
                samples += 1;
            }
            other => panic!("a line of {other}"),
        }
    }
    assert!(steps >= 700 && samples >= 500, "{steps} steps, {samples} samples");
    println!(
        "{steps} steps of the recurrence, {samples} samples of the relaxation; the worst errors {worst_step:.3}, {worst_output:.3} and {worst_lag:.3} of their bounds"
    );
}

/// The relaxation's Y after a count of samples at a phase rising at a
/// frequency and a gain falling at a slope, with each sample in a count of
/// substeps.
fn relaxed(samples: u32, substeps: u64, frequency: f64, gain: f64, slope: f64, kappa: f64) -> f64 {
    let rate = 48_000.0;
    let mut state = Relaxation::new();
    for n in 1..=samples {
        let at = |j: u64| {
            let small = |count: u64| f64::from(u32::try_from(count).expect("a few"));
            let t = (f64::from(n - 1) + small(j) / small(substeps)) / rate;
            ((0.125 + frequency * t).fract(), gain + slope * t)
        };
        state.output(at, substeps, kappa, TAU_S, rate, ITERATIONS);
    }
    state.lagged()
}

#[test]
fn the_relaxation_converges_with_the_order_two() {
    // Halving the substeps' length divides the trapezoidal rule's error by 4:
    // the differences of solutions with 1, 2, 4 and 8 substeps fall so, as
    // MATH §16 asks, at loop gains on either side of 1.
    for (frequency, gain, kappa) in [
        (110.0, 1.0, 0.15),
        (110.0, 1.2, 0.15),
        (220.0, 1.0, 0.2),
        (55.0, 1.6, 0.11),
    ] {
        let solutions: Vec<f64> = [1, 2, 4, 8]
            .into_iter()
            .map(|m| relaxed(1500, m, frequency, gain, -2.0, kappa))
            .collect();
        let differences: Vec<f64> = solutions.windows(2).map(|pair| (pair[0] - pair[1]).abs()).collect();
        for pair in differences.windows(2) {
            let order = pair[0] / pair[1];
            assert!(
                (3.5..=4.6).contains(&order),
                "{frequency} Hz, β {}: order {order}",
                TAU * kappa * gain
            );
        }
        println!(
            "{frequency} Hz at β {:.2}: differences {differences:?}",
            TAU * kappa * gain
        );
    }
}

#[test]
fn the_feedback_gives_these_exactly() {
    // κ: 2^(FB − 8) at the steps from 1, linear between them from 0 at FB 0, and
    // along its first step below 0; binary64's largest finite number far
    // beyond the scale.
    assert_eq!(kappa(0.0), 0.0);
    assert_eq!(kappa(1.0), 1.0 / 128.0);
    assert_eq!(kappa(7.0), 0.5);
    assert_eq!(kappa(8.0), 1.0);
    assert_eq!(kappa(0.5), 1.0 / 256.0);
    assert_eq!(kappa(1.5), 1.5 / 128.0);
    assert_eq!(kappa(6.5), 0.375);
    assert_eq!(kappa(-1.0), -1.0 / 128.0);
    assert_eq!(kappa(2000.0), f64::MAX);
    // β at full scale, g = 2: FB 7 gives 2π.
    assert_eq!(beta(0.5, 2.0), TAU);
    // The point solution: 0 at a phase of 0 and of a half turn, the sine without
    // feedback, a negative β half a turn away.
    assert_eq!(point(0.0, 1.5, 0.8, ITERATIONS), 0.0);
    assert_eq!(point(0.5, 1.5, 0.8, ITERATIONS).abs(), 0.0);
    assert_eq!(point(0.25, 1.5, 0.0, ITERATIONS), 1.5);
    for phase in [0.1, 0.3, 0.77, 0.9] {
        assert_eq!(
            point(phase, 1.5, -0.6, ITERATIONS),
            -point(phase - 0.5, 1.5, 0.6, ITERATIONS)
        );
    }
    assert_eq!(
        clamped(0.2, 1.0, 5.0, 0.999, ITERATIONS),
        point(0.2, 1.0, 0.999, ITERATIONS)
    );
    assert_eq!(
        clamped(0.2, 1.0, -5.0, 0.999, ITERATIONS),
        point(0.2, 1.0, -0.999, ITERATIONS)
    );
    // The recurrence starts from no earlier outputs, then feeds back the mean of
    // the two before.
    let mut discrete = Discrete::new();
    let first = discrete.output(0.1, 1.0, 0.25);
    assert_eq!(first, sin2pi(0.1));
    let second = discrete.output(0.2, 1.0, 0.25);
    assert_eq!(second, sin2pi(0.25f64.mul_add(first / 2.0, 0.2)));
    // The lag: none up to the onset, τ from |β| = 1 on, linear between.
    assert_eq!(lag(0.5, 0.9, TAU_S), 0.0);
    assert_eq!(lag(0.9, 0.9, TAU_S), 0.0);
    assert_eq!(lag(1.0, 0.9, TAU_S), TAU_S);
    assert_eq!(lag(1.05, 0.9, TAU_S), TAU_S);
    assert_eq!(lag(-3.0, 0.9, TAU_S), TAU_S);
    assert!((lag(0.95, 0.9, TAU_S) - TAU_S / 2.0).abs() <= 8.0 * U * TAU_S);
    assert_eq!(lag(-0.95, 0.9, TAU_S), lag(0.95, 0.9, TAU_S));
    // The substeps: one at a loop gain of 1 and below, the fewest shorter than
    // 2τ/(β − 1) above, and the cap.
    let rate = 48_000.0;
    assert_eq!(substeps(0.5, TAU_S, rate, 64), 1);
    assert_eq!(substeps(1.0, TAU_S, rate, 64), 1);
    assert_eq!(substeps(3.0, TAU_S, rate, 64), 1);
    assert_eq!(substeps(20.0, TAU_S, rate, 64), 7);
    assert_eq!(substeps(-20.0, TAU_S, rate, 64), 7);
    assert_eq!(substeps(1e6, TAU_S, rate, 64), 64);
    assert_eq!(substeps(1e6, 0.0, rate, 64), 1);
    // Beyond 2³² as they are needed, and at most as many as asked: at τ = 1/2
    // and 1 Hz the count is ⌊|β| − 1⌋ + 1 exactly.
    assert_eq!(substeps(1_099_511_627_776.5, 0.5, 1.0, u64::MAX), 1 << 40);
    assert_eq!(substeps(1_099_511_627_776.5, 0.5, 1.0, (1 << 40) + 1), 1 << 40);
    assert_eq!(substeps(1_099_511_627_776.5, 0.5, 1.0, 1 << 33), 1 << 33);
    // With no lag the relaxation is the point solution, and Y follows it.
    let mut relaxation = Relaxation::new();
    assert_eq!(relaxation.lagged(), 0.0);
    let y = relaxation.output(|_| (0.3, 1.2), 1, 0.05, 0.0, rate, ITERATIONS);
    assert_eq!(y, point(0.3, 1.2, beta(0.05, 1.2), ITERATIONS));
    assert_eq!(relaxation.lagged(), y);
    // Without feedback the lag follows the output: from Y = 0 one substep of the
    // trapezoidal rule takes Y to a(y₀ + y₁)/(1 + a).
    let mut plain = Relaxation::new();
    let output = plain.output(
        |j| if j == 0 { (0.1, 1.0) } else { (0.2, 1.0) },
        1,
        0.0,
        TAU_S,
        rate,
        ITERATIONS,
    );
    assert_eq!(output, sin2pi(0.2));
    let a = 1.0 / (2.0 * TAU_S * rate);
    let expected = a * (sin2pi(0.1) + sin2pi(0.2)) / (1.0 + a);
    assert!((plain.lagged() - expected).abs() <= 8.0 * U);
    // States below the threshold, `engine.flush_below`, are flushed to 0; at a
    // threshold of 0, or one no larger than they are, they stay.
    let mut tiny = Relaxation::new();
    tiny.output(|_| (0.25, 1e-200), 1, 0.0, TAU_S, rate, ITERATIONS);
    assert!(tiny.lagged() > 0.0);
    tiny.output(|_| (0.25, 0.0), 1, 0.0, TAU_S, rate, ITERATIONS);
    let mut kept = tiny;
    kept.flush(0.0);
    kept.flush(kept.lagged());
    assert_eq!(kept.lagged().to_bits(), tiny.lagged().to_bits());
    tiny.flush(TINY);
    assert_eq!(tiny.lagged(), 0.0);
    let mut faint = Discrete::new();
    faint.output(0.25, 1e-160, 0.0);
    faint.output(0.25, 1e-160, 0.0);
    let mut stays = faint;
    faint.flush(TINY);
    stays.flush(0.0);
    // κ large enough that the outputs before turn the phase by a quarter where
    // they stay.
    let after = faint.output(0.25, 1.0, 2.5e159);
    assert_eq!(after, sin2pi(0.25));
    let turned = stays.output(0.25, 1.0, 2.5e159);
    assert_eq!(turned, sin2pi(0.5));
}

#[test]
fn a_clamp_of_0_leaves_the_plain_operator_and_one_of_1_the_cusp() {
    // MATH §9.6: `feedback.beta_clamp` 0 leaves no feedback, the plain
    // operator, and 1 takes the cusp's solution, §9.4's at β = ±1,
    // wherever |β| reaches 1; with no iteration the solution is Markley's
    // starter, within his relative 2.8·10⁻⁴ of Θ, so that y lies within
    // 2.8·10⁻⁴·π|g| of its solution.
    for phase in [0.0, 1e-300, 0.03, 0.25, -0.31, 0.5, 12.6] {
        for gain in [1.0, -0.3, 3.7e5] {
            let plain = gain * sin2pi(phase);
            for beta in [0.0, 0.5, -0.9, 1.0, -3.0, 1e300, f64::MIN] {
                let given = clamped(phase, gain, beta, 0.0, ITERATIONS);
                let apart = (given - plain).abs();
                assert!(apart <= 8.0 * U * gain.abs(), "θ {phase}, g {gain}, β {beta}");
            }
            for (beta, cusp) in [(1.0, 1.0), (3.0, 1.0), (f64::MAX, 1.0), (-1.0, -1.0), (f64::MIN, -1.0)] {
                let given = clamped(phase, gain, beta, 1.0, ITERATIONS);
                let expected = point(phase, gain, cusp, ITERATIONS);
                assert!(given.is_finite(), "θ {phase}, g {gain}, β {beta}");
                // At these phases 1 − β cos Θ is at least 0.5, or Θ is far below u.
                let apart = (given - expected).abs();
                assert!(apart <= 64.0 * U * gain.abs(), "θ {phase}, g {gain}, β {beta}");
            }
            for beta in [0.5, -0.9, 0.999, 1.0] {
                let started = point(phase, gain, beta, 0);
                let solved = point(phase, gain, beta, ITERATIONS);
                assert!(
                    (started - solved).abs() <= 2.8e-4 * std::f64::consts::PI * gain.abs(),
                    "θ {phase}, g {gain}, β {beta}: {started} against {solved}"
                );
            }
        }
    }
    // An onset below 0 lags every β, 0 included, by τ's share
    // (|β| − onset)/(1 − onset), within 4u.
    for (beta, onset, expected) in [
        (0.0, -0.5, 1.0 / 3.0),
        (0.5, -1.0, 0.75),
        (0.0, f64::MIN, 1.0),
        (0.9, -1e300, 1.0),
    ] {
        let given = lag(beta, onset, 3.0);
        assert!(
            (given / 3.0 - expected).abs() <= 4.0 * U,
            "β {beta}, onset {onset}: {given}"
        );
    }
    assert!((lag(1.5, -0.5, 3.0) - 3.0).abs() <= 12.0 * U);
}

#[test]
fn the_loop_gain_keeps_what_binary64_holds() {
    // β = 2πκg forms κg first: at κ = 2¹⁰²², within a factor 2π of binary64's
    // largest number, and g = 2⁻⁴⁰, κg = 2⁹⁸² is exact and β the rounded 2π
    // times it, exactly, where 2πκ would pass the largest number on the way;
    // at κ there and g = 0 it is 0, and where κg passes it, β takes it.
    let power = |k: u64| f64::from_bits((1023 + k) << 52);
    let tiny = f64::from_bits((1023 - 40) << 52);
    let expected = TAU * power(982);
    assert!((beta(power(1022), tiny) / expected - 1.0).abs() <= 4.0 * U);
    assert_eq!(beta(f64::MAX, 0.0), 0.0);
    assert_eq!(beta(f64::MAX, 2.0), f64::MAX);
    assert_eq!(beta(-f64::MAX, 2.0), -f64::MAX);
}

#[test]
fn the_feedback_stays_within_binary64_at_its_edge() {
    // At gains near binary64's largest number, where the sums of two outputs,
    // the relaxation's bracket and its width, and a bracket's width of a
    // loop, leave binary64 unheld, and at κg beyond binary64, where κY + θ
    // does: every output of the relaxation and of the recurrence and every Y
    // stay finite, each output a sine times g, under loop gains of 0.5, 2 and
    // 9 and τ whose a is 1/20, 1 and 50, over 64 samples whose phase moves.
    let rate = 48_000.0;
    let small = |count: u64| f64::from(u32::try_from(count).expect("a few"));
    for (gain, kappa_of) in [
        (0.9 * f64::MAX, None),
        (f64::MAX, None),
        (1e300, Some(1e300)),
        (f64::MAX, Some(f64::MAX)),
    ] {
        for loop_gain in [0.5, 2.0, 9.0] {
            let kappa = kappa_of.unwrap_or(loop_gain / TAU / gain);
            for a in [0.05, 1.0, 50.0] {
                let tau = 1.0 / (2.0 * a * rate * 4.0);
                let mut relaxation = Relaxation::new();
                for n in 0..64 {
                    let at = |j: u64| ((0.013 * (small(n) + small(j) / 4.0)).fract(), gain);
                    let y = relaxation.output(at, 4, kappa, tau, rate, ITERATIONS);
                    assert!(
                        y.is_finite() && y.abs() <= gain && relaxation.lagged().is_finite(),
                        "g {gain:e}, κ {kappa:e}, a {a}, sample {n}: y {y:e}, Y {:e}",
                        relaxation.lagged()
                    );
                }
            }
            let mut discrete = Discrete::new();
            for n in 0..64 {
                let y = discrete.output((0.013 * small(n)).fract(), gain, kappa);
                assert!(
                    y.is_finite() && y.abs() <= gain,
                    "g {gain:e}, κ {kappa:e}, sample {n}: y {y:e}"
                );
            }
        }
    }
}

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    /// From one number to another.
    fn within(&mut self, low: f64, high: f64) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let unit = f64::from(u32::try_from((z ^ (z >> 31)) >> 32).expect("32 bits")) / 4_294_967_296.0;
        unit.mul_add(high - low, low)
    }
}

#[test]
fn the_relaxation_solves_its_substeps_at_any_loop_gain() {
    // Sequences of one substep a sample, whose equation Y = d·Yₖ + c·(yₖ + g sin 2π(θ + κY))
    // each Y satisfies: at c·β below 1, where it has one root, and near 1, where the root
    // moves far with what the equation is given, as with the fewest substeps; and above 1,
    // where it can have several, as `feedback.max_substeps` allows. What is left of the
    // equation is at most what its evaluation rounds (Relaxation) with this check's, which is
    // no more; what the iteration may leave, 2u·max(1/(2π), |θ + κY|)/κ; and F′/(1 + a), at
    // most 1 + c·β, times what Y itself rounds.
    let mut random = Random(0x7374_6565);
    let rate = 48_000.0;
    let sequences = if cfg!(debug_assertions) { 4000 } else { 40_000 };
    let mut worst: f64 = 0.0;
    for drawn in 0..sequences {
        let meeting = random.within(0.0, 0.247);
        let steep = match drawn % 4 {
            0 => random.within(0.0, 1.0),
            1 => 1.0 - random.within(0.0, 0.05),
            2 => 1.0 - random.within(0.0, 0.001),
            // Where cos Φ = 1/(c·β), Φ in turns from 0 on.
            _ => 1.0 / cos2pi(meeting),
        };
        let a = exp2(random.within(-3.0, 3.0));
        let gain = exp2(random.within(-6.0, 2.0));
        let (c, d) = (a / (1.0 + a), (1.0 - a) / (1.0 + a));
        let kappa = steep / (c * TAU * gain);
        let tau = 1.0 / (2.0 * a * rate);
        let mut relaxation = Relaxation::new();
        let mut start = random.within(0.0, 1.0);
        for _ in 0..8 {
            let from = relaxation.lagged();
            // Half of the sequences come next to where a root moves farthest with what the
            // equation Φ - c·β sin Φ = M is given, M the phase that the start leaves: to an M of 0
            // at c·β up to 1, and above 1 to where two roots meet.
            let end = if drawn / 4 % 2 == 0 {
                let given = kappa * d.mul_add(from, c * gain * sin2pi(kappa.mul_add(from, start)));
                let aside = exp2(random.within(-24.0, -4.0));
                let there = if steep > 1.0 {
                    meeting - steep * sin2pi(meeting) / TAU + aside
                } else if random.within(0.0, 1.0) < 0.5 {
                    aside
                } else {
                    -aside
                };
                (given.round() - given) + there
            } else {
                random.within(0.0, 1.0)
            };
            let output = relaxation.output(|j| (if j == 0 { start } else { end }, gain), 1, kappa, tau, rate, 64);
            let lagged = relaxation.lagged();
            let turns = [kappa.mul_add(from, start), kappa.mul_add(lagged, end)];
            let [before, after] = turns.map(|turns| gain * sin2pi(turns));
            let left = lagged - d.mul_add(from, c * (before + after));
            let rounded = 3.0 * lagged.abs()
                + 4.0 * (d * from).abs()
                + 5.5 * c * before.abs()
                + 6.5 * c * gain
                + TAU * c * gain * (turns[0].abs() + turns[1].abs())
                + 3.0 * (lagged - from).abs() / (1.0 + a);
            let reduced = (turns[1] - turns[1].round()).abs();
            let iteration = 2.0 * if reduced * TAU > 1.0 { reduced } else { 1.0 / TAU } / kappa;
            let bound = U * 2.0f64.mul_add(rounded, (1.0 + steep).mul_add(lagged.abs(), iteration));
            worst = if left.abs() / bound > worst {
                left.abs() / bound
            } else {
                worst
            };
            assert!(
                left.abs() <= bound,
                "sequence {drawn}: a {a}, g {gain}, c·β {steep}, θ {start}, {end}: Y {lagged} from {from}, left {left:e} of {bound:e}"
            );
            // And the output is the operator's there: the phase of either rounds within u of
            // itself, and Y's sum with the last step, whose error moves the phase as above; the
            // sines and their products within 4u.
            let apart = (output - after).abs();
            let phases = 2.0f64.mul_add(turns[1].abs() + reduced, kappa * lagged.abs());
            let bound = U * gain * TAU.mul_add(phases, 6.0);
            assert!(
                apart <= bound,
                "sequence {drawn}: {output} against {after}, {apart:e} of {bound:e}"
            );
            start = end;
        }
    }
    println!("the substeps' equations: {worst:.3} of what they may leave");
}

#[test]
fn the_relaxation_solves_its_substep_at_binary64_s_edge() {
    // One substep from Y = 0 at gains near binary64's largest number and a
    // loop gain of 1/2, where y₀ + G(Y) and the bracket's top leave binary64
    // though the root, within 2c·g, does not: the Y returned satisfies
    // Y = c·(y₀ + g sin 2π(θ₁ + κY)), here
    // computed at a quarter of its scale, within 128u·g, at a quarter 32u·g:
    // the root lies within E/|F′| and the stopping rule's step of the exact
    // one, E = u(3|Y| + 5.5c|y₀| + 6.5c·g) + 2πc·g·u|θ| for each sine and
    // 3u|Y|/(1 + a) (Relaxation), at most 28.5c·u·g with |Y| ≤ 2c·g and |θ|
    // below 1/2, over |F′|/(1 + a) ≥ 1/2, and the step within u/κ = 4πu·g:
    // 70u·g; the equation's value moves by 3/2 of that at most, and this
    // check's roundings add 7u·g.
    let rate = 48_000.0;
    for (a, gain) in [
        (1.0, 0.9 * f64::MAX),
        (1.0, f64::MAX),
        (50.0, 0.45 * f64::MAX),
        (50.0, 0.5 * f64::MAX),
    ] {
        let kappa = 0.5 / TAU / gain;
        let tau = 1.0 / (2.0 * a * rate);
        let c = a / (1.0 + a);
        for (start, end) in [(0.25, 0.2), (0.25, 0.25), (0.3, 0.25), (0.2, 0.3)] {
            let mut relaxation = Relaxation::new();
            let at = |j: u64| (if j == 0 { start } else { end }, gain);
            relaxation.output(at, 1, kappa, tau, rate, ITERATIONS);
            let lagged = relaxation.lagged();
            let quarter = 0.25 * gain;
            let before = quarter * sin2pi(start);
            let residual = 0.25 * lagged - c * (before + quarter * sin2pi(kappa.mul_add(lagged, end)));
            assert!(
                residual.abs() <= 32.0 * U * gain,
                "g {gain:e}, a {a}, θ {start}, {end}: Y {lagged:e}, residual at a quarter {residual:e}"
            );
        }
    }
}

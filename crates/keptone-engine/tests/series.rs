// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The band-limited form of a self-loop (docs/MATH.md §9.5, §16): the taper's
//! and the blend's weights, exact at their ends and raised cosines between; the
//! form against its law, the point form where |β| is at or above
//! `feedback.series_beta_max`, where the frequency is 0 and where the tail
//! beyond the taper's start lies below the alias amplitude, and elsewhere the
//! table's series, its harmonics from the second tapered and its fundamental
//! whole, which the test sums term by term, blended with the point form; the
//! two signs of β half a turn apart; the form continuous within
//! its roundings as the frequency takes a harmonic into the taper and out at
//! the Nyquist frequency and as |β| passes the blend's ends, stepping by no
//! more than the tail's bound where the frequency passes the choice of the
//! form, its slope and its curvature in time (§10.10) its differences', and tending to the plain operator as β falls to 0, at every frequency,
//! and under the kernels of orders 1 and 2 (§10.8) each harmonic weighted by
//! sincʳ of its frequency, the form tending to the plain operator's average as
//! β falls to 0; a self-loop that another operator modulates kept to its point
//! form, and one at κ 0 a plain operator; the engine's table, refused where its
//! sizes pass the largest u64; and a voice's self-loop, under `relaxation` and
//! `clamp`, its ratio 2 and its pitch moved by the LFO, the form at each
//! sample, its θ, g, β and frequency the voice's there, and its state the point
//! form's; and over runs of samples in which the pitch sweeps by octaves or the
//! gain rises, as sample after sample, and while a change of FB moves its κ to 0 or from it.

mod common;

use std::sync::OnceLock;

use common::roundings::{assert_renders, between_renders};
use common::{Random, jets_near, near};

use keptone_engine::compile::CompiledPart;
use keptone_engine::compile::FeedbackEdge;
use keptone_engine::configuration::{Feedback, FeedbackModel, Refusal};
use keptone_engine::engine::{Engine, Event, Key, Kind, Notes};
use keptone_engine::feedback::{Band, band_limited, band_limited_jet, beta, blend, kappa, point, taper};
use keptone_engine::graph::components;
use keptone_engine::graph::evaluation::{Memory, Plan, Series};
use keptone_engine::jet::Jet;
use keptone_engine::pitch::frequency;
use keptone_engine::time::Instant;
use keptone_math::kapteyn::{Table, tail_bound, terms};
use keptone_math::{MinMax, exp2, sin2pi};
use keptone_model::graph::{Edge, Graph, Kind as EdgeKind};
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter, Wave};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// `feedback.max_iterations` at its default.
const ITERATIONS: u64 = 16;

/// The table of the defaults, `feedback.series_beta_max` 0.8 and
/// `feedback.series_epsilon` 2⁻⁵³, which the engine builds from them too,
/// built once for the tests that share it.
fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::new(0.8, U).expect("the table of the defaults"))
}

/// γ(n) = nu/(1 − nu), the bound of n roundings in a row.
fn gamma(n: f64) -> f64 {
    n * U / (1.0 - n * U)
}

/// A whole number as binary64, exactly below 2⁵³.
fn real(n: usize) -> f64 {
    f64::from(u32::try_from(n).expect("below 2³²"))
}

/// ⌊x⌋ as a count, 0 below 1 and the largest u64 from 2⁶⁴ on.
fn count(x: f64) -> u64 {
    if x >= 18_446_744_073_709_551_616.0 {
        u64::MAX
    } else if x >= 1.0 {
        format!("{}", x.floor()).parse().expect("a whole number")
    } else {
        0
    }
}

/// The band of `feedback.series_beta_max` 0.8 with a taper, a blend and an
/// alias amplitude.
const fn band(taper: f64, blend: f64, alias: f64) -> Band {
    Band {
        beta_max: 0.8,
        taper,
        blend,
        alias,
    }
}

#[test]
fn the_taper_and_the_blend_are_raised_cosines() {
    for tau in [0.0, 0.1, 0.4, 0.999] {
        let start = 0.5 * (1.0 - tau);
        for x in [0.0, 1e-300, 0.5 * start, start] {
            assert_eq!(taper(x, tau).to_bits(), 1.0_f64.to_bits(), "τ {tau}, x {x}");
        }
        // With no taper, the Nyquist frequency itself keeps its weight of 1.
        let nyquist = if tau > 0.0 { 0.0_f64 } else { 1.0 };
        assert_eq!(taper(0.5, tau).to_bits(), nyquist.to_bits(), "τ {tau} at 1/2");
        for x in [0.500_000_000_000_1, 0.75, 1e300] {
            assert_eq!(taper(x, tau).to_bits(), 0.0_f64.to_bits(), "τ {tau}, x {x}");
        }
    }
    // (1 + cos 2πs)/2 at s = 1/8, 1/4, 3/8 and 1/3, where the argument is
    // (nearly) exact, within the 8u that the weight documents.
    for (x, tau, expected) in [
        (0.3125, 0.5, 0.853_553_390_593_273_8),
        (0.375, 0.5, 0.5),
        (0.4375, 0.5, 0.146_446_609_406_726_24),
        (0.375, 0.75, 0.25),
    ] {
        let given = taper(x, tau);
        assert!((given - expected).abs() <= 8.0 * U, "τ {tau}, x {x}: {given}");
    }
    // A taper of 1 or more falls from x = 0 or below it (MATH §9.5).
    for (x, tau, expected) in [
        (0.0, 1.0, 1.0),
        (0.25, 1.0, 0.5),
        (0.0, 2.0, 0.5),
        (0.125, 2.0, 0.308_658_283_817_455_1),
        (0.25, f64::MAX, 0.0),
    ] {
        let given = taper(x, tau);
        assert!((given - expected).abs() <= 8.0 * U, "τ {tau}, x {x}: {given}");
    }
    // Symmetric about the middle of the taper, and falling across it.
    let mut before = 1.0;
    for j in 1..64 {
        let tau = 0.1;
        let start = 0.5 * (1.0 - tau);
        let s = 0.5 * tau * real(j) / 64.0;
        let sum = taper(start + s, tau) + taper(0.5 - s, tau);
        assert!((sum - 1.0).abs() <= 16.0 * U, "s {s}: {sum}");
        let given = taper(start + s, tau);
        assert!(given <= before, "s {s}");
        before = given;
    }
    for (beta_max, b) in [
        (0.8, 0.05),
        (0.8, 0.0),
        (0.03, 0.05),
        (0.5, 0.5),
        (0.8, 1.6),
        (0.8, f64::MAX),
    ] {
        let start = beta_max - b;
        for magnitude in [0.0, start.at_least(0.0), 0.5 * start.at_least(0.0)] {
            if magnitude <= start && magnitude < beta_max {
                assert_eq!(blend(magnitude, beta_max, b).to_bits(), 1.0_f64.to_bits());
            }
        }
        for magnitude in [beta_max, 0.9, 1.0, 1e300] {
            assert_eq!(blend(magnitude, beta_max, b).to_bits(), 0.0_f64.to_bits());
        }
    }
    // (1 + cos πs)/2 at s = 1/4 and 1/2.
    for (magnitude, expected) in [(0.7625, 0.853_553_390_593_273_8), (0.775, 0.5)] {
        let given = blend(magnitude, 0.8, 0.05);
        assert!((given - expected).abs() <= 16.0 * U, "|β| {magnitude}: {given}");
    }
    // A blend at or beyond βₘₐₓ falls from |β| = 0 or below it.
    for (magnitude, b, expected) in [(0.0, 0.8, 1.0), (0.4, 0.8, 0.5), (0.0, 1.6, 0.5), (0.4, f64::MAX, 0.0)] {
        let given = blend(magnitude, 0.8, b);
        assert!((given - expected).abs() <= 16.0 * U, "|β| {magnitude}, b {b}: {given}");
    }
}

/// Σ cₙ sin 2πnr term by term, r the phase reduced exactly to [−1/2, 1/2],
/// and the bound of the difference between that sum and the form's own,
/// Reinsch's: each term within |cₙ|(2πn|r| + 1.46)u, its argument's rounding
/// and the sine's, the sum within γ(N) of its terms' magnitudes, and Reinsch's
/// within u(8.8A + 3.5B), A = Σ n|cₙ| and B = Σ|cₙ| (`keptone_math::kapteyn`).
fn sum_of_sines(coefficients: &[f64], turns: f64) -> (f64, f64) {
    let r = turns - turns.round_ties_even();
    let (mut sum, mut terms, mut weighted, mut magnitudes) = (0.0, 0.0, 0.0, 0.0);
    for (n, &c) in coefficients.iter().enumerate() {
        let n = real(n + 1);
        sum += c * sin2pi(n * r);
        terms += c.abs() * (std::f64::consts::TAU * n * r.abs() + 1.46) * U;
        weighted += n * c.abs();
        magnitudes += c.abs();
    }
    let reinsch = U * 8.8f64.mul_add(weighted, 3.5 * magnitudes);
    let bound = terms + gamma(real(coefficients.len())) * magnitudes + reinsch;
    (sum, bound * (1.0 + 1e-6))
}

/// sinc t = sin πt/(πt) for t > 0 as the test computes it, independently of
/// `keptone_math::sinc`: sin 2π(t/2), within 1.46u relatively, over the
/// product of π, within 0.35u of π, and t, which rounds within u, the quotient
/// rounding within u: within 3.81u of sinc t relatively.
fn sinc_of(t: f64) -> f64 {
    sin2pi(0.5 * t) / (std::f64::consts::PI * t)
}

/// What MATH §9.5 gives at a phase, a gain, a β and a frequency in cycles an
/// engine sample, from the point form there, under a kernel of an order, 0
/// at an instant (§10.8), as the test computes it, and the bound of the form's
/// difference from it: the point form itself, exactly, where |β| is at or above
/// βₘₐₓ, where the frequency is 0 and where the tail beyond
/// Nₜ = max(⌊(1 − τ)/(2ν)⌋, 1) lies below the alias amplitude; elsewhere the
/// table's coefficients to max(⌊1/(2ν)⌋, 1) times g, the fundamental's whole
/// and the others' times the taper's weights, and under a kernel of order r
/// each times sincʳ(nν), summed by [`sum_of_sines`] half a turn away for a
/// negative β, and blended with the point form, the blend's arithmetic within
/// 2u of its result and u of the difference that it weights. The form's sinc
/// and the test's, at the same rounded nν, lie within 2.46u and 3.81u of
/// sinc(nν), a square within twice that and u, and each side's products with
/// the taper's weight and with gaₙ round within u, so that a coefficient
/// differs from the test's by (8.3r + 2)u of itself at most.
fn expected(point: f64, phase: f64, gain: f64, beta: f64, nu: f64, band: &Band, order: u8) -> (f64, f64) {
    let magnitude = beta.abs();
    if !(magnitude < band.beta_max && nu.abs() > 0.0) {
        return (point, 0.0);
    }
    let nu = nu.abs();
    if tail_bound(magnitude, count(0.5 * (1.0 - band.taper) / nu).max(1)) < band.alias {
        return (point, 0.0);
    }
    let harmonics = usize::try_from(count(0.5 / nu))
        .unwrap_or(usize::MAX)
        .max(1)
        .min(table().len());
    let mut coefficients = vec![0.0; harmonics];
    table()
        .coefficients(magnitude, &mut coefficients)
        .expect("in the domain");
    let scale = if beta < 0.0 { -gain } else { gain };
    for (n, c) in coefficients.iter_mut().enumerate() {
        let harmonic = real(n + 1) * nu;
        let weight = if n == 0 { 1.0 } else { taper(harmonic, band.taper) };
        let weight = match order {
            0 => weight,
            1 => weight * sinc_of(harmonic),
            _ => weight * (sinc_of(harmonic) * sinc_of(harmonic)),
        };
        *c = (scale * *c) * weight;
    }
    let turns = if beta < 0.0 { phase - 0.5 } else { phase };
    let (sum, bound) = sum_of_sines(&coefficients, turns);
    let weights = (8.3 * f64::from(order) + 2.0) * U * coefficients.iter().map(|c| c.abs()).sum::<f64>();
    let bound = if order == 0 { bound } else { bound + weights };
    let weight = blend(magnitude, band.beta_max, band.blend);
    let value = weight.mul_add(sum - point, point);
    let rounding = 2.0 * U * value.abs() + U * weight * (sum - point).abs();
    (value, weight * bound + rounding)
}

/// The form at a phase, a gain, a β and a frequency, from the point form there.
fn form(phase: f64, gain: f64, beta: f64, nu: f64, band: &Band) -> (f64, f64) {
    let solution = point(phase, gain, beta, ITERATIONS);
    (kernel_form(solution, phase, gain, beta, nu, band, 0), solution)
}

/// The form under a kernel of an order, 0 at an instant, from the form that
/// stands for it, `standing`.
fn kernel_form(standing: f64, phase: f64, gain: f64, beta: f64, nu: f64, band: &Band, order: u8) -> f64 {
    let mut room = vec![0.0; table().len()];
    band_limited(standing, phase, gain, beta, nu, order, band, table(), &mut room)
}

#[test]
fn the_form_is_its_law() {
    // At an instant and under the kernels of orders 1 and 2 (MATH §10.8).
    let (mut worst, mut series, mut points) = (0.0_f64, 0_u32, 0_u32);
    for (order, &(taper, b, alias)) in [0, 1, 2].into_iter().flat_map(|order| {
        [
            (0.1, 0.05, 1e-9),
            (0.1, 0.05, 0.0),
            (0.0, 0.0, 0.0),
            (0.4, 0.3, 1e-6),
            (1.0, 0.8, 0.0),
            (3.0, 2.0, 1e-9),
            (0.1, 0.05, 1.0),
            (f64::MAX, f64::MAX, f64::MAX),
        ]
        .iter()
        .map(move |band| (order, band))
    }) {
        let band = band(taper, b, alias);
        for beta in [
            0.0,
            1e-12,
            -3e-10,
            0.1,
            -0.3,
            0.5,
            -0.76,
            0.79,
            0.799_999_999,
            0.8,
            -0.95,
        ] {
            for nu in [0.0, 1e-6, 0.003, 0.02, 0.1, 0.3, 0.46, 0.49, 0.5, 0.6, 3.7, -0.02] {
                for gain in [1.0, 0.3, -9.536_743_164_062_5e-7, 3.7e5] {
                    for phase in [0.0, 0.03, 0.25, -0.31, 0.5, 0.77, 12.6] {
                        let solution = point(phase, gain, beta, ITERATIONS);
                        let given = kernel_form(solution, phase, gain, beta, nu, &band, order);
                        let (value, bound) = expected(solution, phase, gain, beta, nu, &band, order);
                        if bound == 0.0 {
                            assert!(near(given, value, 4.0), "β {beta}, ν {nu}: the point form");
                            points += 1;
                        } else {
                            let error = (given - value).abs();
                            assert!(
                                error <= bound,
                                "order {order}, β {beta}, ν {nu}, g {gain}, θ {phase}, τ {taper}, b {b}: {given} \
                                 against {value} ± {bound:e}"
                            );
                            worst = worst.at_least(error / bound);
                            series += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(series > 1000 && points > 1000, "{series} series, {points} point forms");
    println!("{series} series within {worst:.3} of their bounds, {points} point forms");
}

#[test]
fn the_signs_of_beta_lie_half_a_turn_apart() {
    let band = band(0.1, 0.05, 0.0);
    for beta in [0.1, 0.5, 0.77, 0.799] {
        for nu in [0.001, 0.02, 0.3, 0.47] {
            for phase in [0.0, 0.1, 0.375, 0.6, 0.9] {
                let (negative, _) = form(phase, 0.7, -beta, nu, &band);
                let (positive, _) = form(phase - 0.5, 0.7, beta, nu, &band);
                // Two sums of up to some hundreds of terms, within their roundings.
                let apart = (negative + positive).abs();
                assert!(
                    apart <= 1e-12,
                    "β {beta}, ν {nu}, θ {phase}: {negative} against {positive}"
                );
            }
        }
    }
}

#[test]
fn a_gain_beyond_2_900_scales_the_form_by_its_power_of_two() {
    // A gain beyond 2⁹⁰⁰ is taken down by a power of two before the series is
    // summed, and the sum up by it again: the form at 1.5·2¹⁰²³ is 2¹²⁴ times
    // the form at 1.5·2⁸⁹⁹, at an instant and under both
    // kernels, where the sum's recurrence at the gain itself leaves binary64
    // and gives 0 times ∞ at a phase of 0, whose λ is 0; and at binary64's
    // largest gain the form stays finite.
    let band = band(0.1, 0.05, 0.0);
    let power = |k: u64| f64::from_bits((1023 + k) << 52);
    let (low, high) = (1.5 * power(899), 1.5 * power(1023));
    for beta in [0.395, 0.77, -0.77, 0.799] {
        for nu in [0.000_1, 0.003_755_562_170_582_609_7, 0.02, 0.3] {
            for phase in [0.0, 0.000_001, 0.1, 0.375, 0.5, 0.9] {
                for order in 0..=2 {
                    let (standing, higher) = (low * sin2pi(phase), high * sin2pi(phase));
                    let at_low = kernel_form(standing, phase, low, beta, nu, &band, order);
                    let at_high = kernel_form(higher, phase, high, beta, nu, &band, order);
                    assert!(
                        (at_high / high - at_low / low).abs() <= 1e-12,
                        "β {beta}, ν {nu}, θ {phase}, order {order}: {at_high:e} against {at_low:e}"
                    );
                    let largest = kernel_form(f64::MAX * sin2pi(phase), phase, f64::MAX, beta, nu, &band, order);
                    assert!(largest.is_finite(), "β {beta}, ν {nu}, θ {phase}: {largest:e}");
                }
            }
        }
    }
}

/// The bound of a change of the form between two arguments one ulp apart: twice
/// its own roundings' bound, 12.3u|g|/(1 − |β|) for the sum and the point
/// form's, and |g|/(1 − |β|) times the change of the argument times the
/// steepest that the weights make the form there, π/τ for the taper.
fn step_bound(gain: f64, beta: f64, change: f64, steepness: f64) -> f64 {
    let scale = gain.abs() / (1.0 - beta.abs());
    2.0 * 16.0 * U * scale + scale * change * steepness
}

#[test]
fn the_form_is_continuous_in_the_frequency_and_in_beta() {
    let gain = 0.9;
    for &(taper, b) in &[(0.1, 0.05), (0.3, 0.2)] {
        let band = band(taper, b, 0.0);
        for beta in [0.3, 0.6, 0.78] {
            for phase in [0.1, 0.3, 0.45] {
                // A harmonic n from the second reaching the Nyquist frequency,
                // where it leaves the sum at a weight of 0, and the taper's
                // start, where its weight leaves 1; and the fundamental at
                // those frequencies, which it passes at its weight of 1.
                for n in [1_u32, 2, 7, 31] {
                    for edge in [0.5 / f64::from(n), 0.5 * (1.0 - taper) / f64::from(n)] {
                        let above = edge.next_up();
                        let (at, _) = form(phase, gain, beta, edge, &band);
                        let (after, _) = form(phase, gain, beta, above, &band);
                        let bound = step_bound(gain, beta, above - edge, f64::from(n) * std::f64::consts::PI / taper);
                        assert!(
                            (at - after).abs() <= bound,
                            "β {beta}, harmonic {n} at ν {edge}: {at} against {after}"
                        );
                    }
                }
                // |β| through the blend's ends.
                for edge in [0.8 - b, 0.8] {
                    let below = edge.next_down();
                    let (at, _) = form(phase, gain, edge, 0.02, &band);
                    let (before, _) = form(phase, gain, below, 0.02, &band);
                    let bound = step_bound(gain, edge, edge - below, 1.0 + std::f64::consts::PI / b);
                    assert!(
                        (at - before).abs() <= bound,
                        "|β| through {edge}: {before} against {at}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_form_steps_by_no_more_than_the_tail_where_its_choice_turns() {
    // At the alias amplitude of the defaults, 10⁻⁹, the frequency at which Nₜ
    // reaches the least N whose tail lies below it: there the point form, and
    // one ulp above it the series, which differ by no more than the tail
    // beyond N − 1, below 10⁻⁹/Ω of g, and the two forms' roundings.
    let alias = 1e-9;
    for (taper, beta) in [(0.1, 0.3), (0.1, 0.6), (0.1, 0.7), (0.4, 0.5)] {
        let band = band(taper, 0.05, alias);
        let mut n = 1_u64;
        while tail_bound(beta, n) >= alias {
            n += 1;
        }
        let edge = 0.5 * (1.0 - taper) / f64::from(u32::try_from(n).expect("small"));
        assert!(count(0.5 * (1.0 - taper) / edge) >= n, "the edge's Nₜ");
        let above = edge.next_up();
        assert!(count(0.5 * (1.0 - taper) / above) < n, "the series above the edge");
        for phase in [0.05, 0.2, 0.4] {
            let (at, solution) = form(phase, 1.0, beta, edge, &band);
            assert!(near(at, solution, 4.0), "the point form at the edge");
            let (after, _) = form(phase, 1.0, beta, above, &band);
            let bound = tail_bound(beta, n - 1) + step_bound(1.0, beta, 0.0, 0.0);
            let step = (at - after).abs();
            assert!(step <= bound, "β {beta}, N {n}: a step of {step:e} beyond {bound:e}");
            assert!(step <= alias / 0.5, "β {beta}: {step:e}");
        }
    }
}

#[test]
fn the_form_tends_to_the_plain_operator_as_beta_falls_to_0() {
    // The fundamental keeps its weight of 1 at every frequency (MATH §9.5), in
    // the taper and past the Nyquist frequency too, so that as β falls to 0
    // the form tends to the plain operator, g sin 2πθ, which κ 0 gives (§9.1,
    // §10.8). The operator itself, g sin Θ with Θ − 2πθ = β sin Θ, lies within
    // |g||β| of it, and the form within |g| times the tail beyond the
    // fundamental of the operator, Σ over n ≥ 2 of |aₙ| ≤ tail_bound(|β|, 1),
    // the taper's weights lying in [0, 1]. Beside them lie the table's
    // coefficients, each within 1.2·10⁻¹⁶ of aₙ (§9.5's measure of the
    // defaults' table), and the roundings: the coefficients' 10u, the sum's
    // 12.3u and the blend's 3u times |g|/(1 − |β|), or the point form's
    // 5πu|g|/(1 − |β|) + 2.5u|g| (`feedback::point`), and the plain
    // operator's sine and product, 2.5u|g|: within 32u|g|/(1 − |β|) in all.
    // Under a kernel of order r (§10.8) the plain operator's average of a
    // steady tone is g sincʳ(ν) sin 2πθ, which the test gives the form as the
    // averaged point form that stands for it, and the fundamental's weight,
    // sincʳ(ν), adds (8.3r)u|g| beside the test's own (see [`expected`]).
    let mut worst = 0.0_f64;
    for order in [0_u8, 1, 2] {
        for &(taper, b, alias) in &[(0.1, 0.05, 1e-9), (0.1, 0.05, 0.0), (0.0, 0.0, 0.0), (0.4, 0.3, 1e-6)] {
            let band = band(taper, b, alias);
            for beta in [1e-3, -1e-3, 1e-6, -2e-8, 1e-12] {
                for nu in [0.01, 0.3, 0.46, 0.47, 0.49, 0.5, 0.500_000_1, 0.6, 3.7] {
                    let terms = usize::try_from(count(0.5 / nu))
                        .expect("a count")
                        .max(1)
                        .min(table().len());
                    let shrink = match order {
                        0 => 1.0,
                        1 => sinc_of(nu),
                        _ => sinc_of(nu) * sinc_of(nu),
                    };
                    for (phase, gain) in [(0.3, 1.5), (0.71, 0.2), (0.125, -1.0)] {
                        let plain = gain * (shrink * sin2pi(phase));
                        let given = if order == 0 {
                            form(phase, gain, beta, nu, &band).0
                        } else {
                            kernel_form(plain, phase, gain, beta, nu, &band, order)
                        };
                        let distance = beta.abs() + tail_bound(beta.abs(), 1);
                        let roundings =
                            real(terms) * 1.2e-16 + 8.3f64.mul_add(f64::from(order), 32.0) * U / (1.0 - beta.abs());
                        let bound = gain.abs() * (distance + roundings);
                        let error = (given - plain).abs();
                        assert!(
                            error <= bound,
                            "order {order}, β {beta}, ν {nu}, θ {phase}, τ {taper}: {given} against {plain} ± \
                             {bound:e}"
                        );
                        worst = worst.at_least(error / (gain.abs() * distance));
                    }
                }
            }
        }
    }
    println!("the form within {worst:.3} of |g|(|β| + the tail beyond the fundamental) of the plain operator");
}

/// A self-loop whose θ, g, β and ν move along jets.
struct Moving {
    phase: Jet,
    gain: Jet,
    beta: Jet,
    nu: Jet,
}

impl Moving {
    /// One drawn, its harmonics below the Nyquist frequency moving by half a turn a
    /// sample at the most.
    fn drawn(random: &mut Random) -> Self {
        let mut between = |low: f64, high: f64| (high - low).mul_add(random.unit(), low);
        let nu = exp2(between(-9.0, -0.6));
        let sign = if between(0.0, 1.0) < 0.5 { -1.0 } else { 1.0 };
        let beta = sign * between(0.05, 0.79);
        let phase = Jet {
            value: between(0.0, 1.0),
            slope: sign * nu * between(0.5, 1.0),
            curvature: 0.1 * nu,
        };
        let mut moving = |value: f64, share: f64| Jet {
            value,
            slope: value * between(-share, share),
            curvature: value * between(-share, share),
        };
        Self {
            phase,
            gain: moving(1.0, 0.02),
            beta: moving(beta, 0.05),
            nu: moving(nu, 0.1),
        }
    }

    /// The point form and the band-limited form so many samples after the instant.
    fn after(&self, t: f64, band: &Band) -> [f64; 2] {
        let at = |jet: Jet| t.mul_add(0.5 * jet.curvature * t + jet.slope, jet.value);
        let [phase, gain, beta, nu] = [self.phase, self.gain, self.beta, self.nu].map(at);
        let point = point(phase, gain, beta, ITERATIONS);
        let mut room = vec![0.0; table().len()];
        [
            point,
            band_limited(point, phase, gain, beta, nu, 0, band, table(), &mut room),
        ]
    }
}

#[test]
fn the_form_s_jets_are_its_derivatives() {
    // The band-limited form of self-loops whose θ, g, β and ν move: its slope and its
    // curvature against its central differences over two steps, extrapolated to none, as
    // the point form's that it takes are, at both signs of β, with harmonics in the
    // taper, β in the blend and the fundamental itself in the taper's band; away from
    // the ends of both, where the curvature jumps, and from the frequencies that take a
    // harmonic past the Nyquist frequency; and where the tail lies below the alias
    // amplitude the point form's own. The extrapolated differences err by some
    // H⁴/30 of the fifth and H⁴/90 of the sixth derivative, whose terms move by π a
    // sample at the most, a taper's by some 3 more, and by some twenty roundings over
    // H and over H².
    const H: f64 = 1.0 / 1024.0;
    let mut random = Random(0x666f_726d);
    let [mut checked, mut tapered, mut blended, mut high, mut standing] = [0; 5];
    let mut worst = [0.0_f64; 2];
    while checked < 1500 {
        let moving = Moving::drawn(&mut random);
        let band = band([0.1, 0.4][checked % 2], 0.4, [0.0, 0.0, 0.03, 0.03][checked % 4]);
        let start = 0.5 * (1.0 - band.taper);
        let (nu, magnitude) = (moving.nu.value, moving.beta.value.abs());
        let harmonics = real(usize::try_from(count(0.5 / nu)).expect("a few").max(1));
        let beside = |x: f64, end: f64| (x - end).abs() < 0.004;
        let first = (start / nu).ceil().at_least(1.0);
        if beside(harmonics * nu, 0.5)
            || beside((harmonics + 1.0) * nu, 0.5)
            || beside(first * nu, start)
            || beside((first - 1.0) * nu, start)
            || beside(magnitude, 0.4)
            || beside(magnitude, 0.8)
        {
            continue;
        }
        let taken = [-2.0, -1.0, 0.0, 1.0, 2.0].map(|step| moving.after(step * H, &band));
        let stands = taken.map(|[point, form]| point.to_bits() == form.to_bits());
        if stands.contains(&true) && stands.contains(&false) {
            continue;
        }
        // The slope and the curvature of the point form and of the form.
        let derivatives = [0, 1].map(|form| {
            let [early, before, middle, after, late] = taken.map(|values| values[form]);
            Jet {
                value: middle,
                slope: (4.0 * (after - before) / (2.0 * H) - (late - early) / (4.0 * H)) / 3.0,
                curvature: (4.0 * (after - 2.0 * middle + before) / (H * H)
                    - (late - 2.0 * middle + early) / (4.0 * H * H))
                    / 3.0,
            }
        });
        let given = band_limited_jet(
            (derivatives[1].value, derivatives[0]),
            moving.phase,
            (moving.gain, moving.beta),
            moving.nu,
            &band,
            table(),
        );
        assert!(near(given.value, derivatives[1].value, 4.0));
        if stands[0] {
            assert!(jets_near(given, derivatives[0], 1e-12), "the point form stands");
            standing += 1;
        }
        let errors = [
            given.slope - derivatives[1].slope,
            given.curvature - derivatives[1].curvature,
        ];
        for (worst, error) in worst.iter_mut().zip(errors) {
            *worst = worst.at_least(error.abs());
        }
        assert!(
            errors[0].abs() <= 1e-8 && errors[1].abs() <= 1e-7,
            "ν {nu}, β {}: {given:?} for {:?}",
            moving.beta.value,
            derivatives[1]
        );
        checked += 1;
        tapered += usize::from(first <= harmonics && first > 1.0);
        blended += usize::from(magnitude > 0.4);
        high += usize::from(nu > start);
    }
    println!(
        "{checked} forms within {worst:?} of their differences, {tapered} tapered, {blended} blended, {high} above, \
         {standing} the point form's"
    );
    assert!(tapered > 100 && blended > 400 && high > 40 && standing > 100);
}

#[test]
fn a_self_loop_that_another_operator_modulates_keeps_its_point_form() {
    // Operator 0 feeds back to itself, as the 32 algorithms' self-loops do,
    // and operator 1 modulates it too, as a graph of M8b's may: MATH §9.5's
    // series is for an operator that nothing else modulates, so that it takes
    // its point form, at θ + μ, while operator 1's own self-loop takes the
    // series.
    let edges = [
        Edge {
            from: 0,
            to: 0,
            kind: EdgeKind::Feedback,
        },
        Edge {
            from: 1,
            to: 0,
            kind: EdgeKind::Modulation,
        },
        Edge {
            from: 1,
            to: 1,
            kind: EdgeKind::Feedback,
        },
    ];
    let graph = Graph::new(2, edges, [0]).expect("a graph");
    let kappa = 0.05;
    let feedback: Vec<FeedbackEdge> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Feedback)
        .map(|edge| FeedbackEdge {
            from: edge.from,
            to: edge.to,
            kappa,
        })
        .collect();
    let plan = Plan::new(&graph, &components(&graph), &feedback);
    let settings = Feedback {
        model: FeedbackModel::Clamp,
        tau_s: 1.5 / 49_096.0,
        beta_clamp: 0.999,
        max_iterations: ITERATIONS,
        relaxation_onset: 0.9,
        max_substeps: 64,
        substep_factor: 2,
        series_epsilon: U,
        band: band(0.1, 0.05, 0.0),
    };
    let (gains, phases, nu) = ([1.5, 2.0], [0.3, 0.1], 0.07);
    let mut memory = Memory::new(2, 1).expect("memory");
    let mut room = vec![0.0; table().len()];
    let frequency = |_: usize| nu;
    let series = Series {
        table: table(),
        room: &mut room,
        frequency: &frequency,
    };
    let mut outputs = [0.0; 2];
    let sum = plan.output(
        &mut memory,
        (Instant::at(0), |k| (phases[k], gains[k])),
        &settings,
        Some(series),
        &mut outputs,
    );
    let (one, _) = form(phases[1], gains[1], beta(kappa, gains[1]), nu, &settings.band);
    assert!((outputs[1] - one).abs() <= 1e-12, "operator 1's series");
    let modulated = point(phases[0] + outputs[1], gains[0], beta(kappa, gains[0]), ITERATIONS);
    assert!((outputs[0] - modulated).abs() <= 1e-12, "operator 0's point form");
    assert!(near(sum, outputs[0], 2.0));
}

#[test]
fn a_self_loop_at_kappa_0_is_a_plain_operator() {
    // FB 0 keeps its self-loop at κ 0 (MATH §8.1), where the operator's output
    // is the plain one, g sin 2πθ, under every model, the
    // band-limited form given or not (§10.8): at frequencies below the taper,
    // in it and past the Nyquist frequency.
    let graph = Graph::new(
        1,
        [Edge {
            from: 0,
            to: 0,
            kind: EdgeKind::Feedback,
        }],
        [0],
    )
    .expect("a graph");
    let feedback = [FeedbackEdge {
        from: 0,
        to: 0,
        kappa: 0.0,
    }];
    let plan = Plan::new(&graph, &components(&graph), &feedback);
    // Three phases and gains of their own, and 64 across two turns with gains
    // of either sign: at β 0 the form sums the table's coefficients there, 1
    // and the others below 10⁻¹⁷, which give the plain output within its
    // roundings but not always its bits.
    let cases: Vec<(f64, f64)> = [(0.3, 1.5), (0.71, 0.2), (0.0, 1.0)]
        .into_iter()
        .chain((0..64_u32).map(|k| (f64::from(k) / 32.0 - 0.9961, 1.5 - 0.7 * f64::from(k % 5))))
        .collect();
    for model in [
        FeedbackModel::Relaxation,
        FeedbackModel::Dx7Discrete,
        FeedbackModel::Clamp,
    ] {
        let settings = Feedback {
            model,
            tau_s: 1.5 / 49_096.0,
            beta_clamp: 0.999,
            max_iterations: ITERATIONS,
            relaxation_onset: 0.9,
            max_substeps: 64,
            substep_factor: 2,
            series_epsilon: U,
            band: band(0.1, 0.05, 0.0),
        };
        for nu in [0.01, 0.47, 0.6] {
            for &(phase, gain) in &cases {
                let mut memory = Memory::new(1, 1).expect("memory");
                let mut room = vec![0.0; table().len()];
                let frequency = |_: usize| nu;
                let series = Series {
                    table: table(),
                    room: &mut room,
                    frequency: &frequency,
                };
                let mut outputs = [0.0];
                plan.output(
                    &mut memory,
                    (Instant::at(0), |_| (phase, gain)),
                    &settings,
                    Some(series),
                    &mut outputs,
                );
                let expected = gain * sin2pi(phase);
                let apart = (outputs[0] - expected).abs();
                assert!(apart <= 8.0 * U * gain.abs(), "{model:?}, ν {nu}, θ {phase}");
            }
        }
    }
    // And modulated by another operator, at θ + μ.
    let edges = [
        Edge {
            from: 0,
            to: 0,
            kind: EdgeKind::Feedback,
        },
        Edge {
            from: 1,
            to: 0,
            kind: EdgeKind::Modulation,
        },
    ];
    let graph = Graph::new(2, edges, [0]).expect("a graph");
    let plan = Plan::new(&graph, &components(&graph), &feedback);
    let settings = Feedback {
        model: FeedbackModel::Clamp,
        tau_s: 1.5 / 49_096.0,
        beta_clamp: 0.999,
        max_iterations: ITERATIONS,
        relaxation_onset: 0.9,
        max_substeps: 64,
        substep_factor: 2,
        series_epsilon: U,
        band: band(0.1, 0.05, 0.0),
    };
    let mut memory = Memory::new(2, 1).expect("memory");
    let mut outputs = [0.0; 2];
    let (phases, gains) = ([0.3, 0.2], [1.5, 0.8]);
    plan.output(
        &mut memory,
        (Instant::at(0), |k| (phases[k], gains[k])),
        &settings,
        None,
        &mut outputs,
    );
    let modulator = gains[1] * sin2pi(phases[1]);
    assert!((outputs[1] - modulator).abs() <= 8.0 * U);
    let expected = gains[0] * sin2pi(phases[0] + modulator);
    assert!((outputs[0] - expected).abs() <= 128.0 * U);
}

/// Settings at their defaults but those given, `adaa.order` at 0 and
/// `engine.oversampling` at 1.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    for &(name, value) in [
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("engine.oversampling", Value::Integer(1)),
        ("output.gain", Value::Number(1.0)),
    ]
    .iter()
    .chain(changes)
    {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

#[test]
fn the_engine_takes_its_table_where_it_can_be_made() {
    // A table that no system can hold: at βₘₐₓ a step of binary64 below 1 and
    // ε = 1e-300 the table's sizes pass the largest u64 (its terms, or the
    // DFT's phases, four a term and a power of two, kapteyn::coefficients), so
    // that it is refused before it asks for any memory. A table that memory
    // alone refuses would depend on the system's policy: Linux's heuristic
    // overcommit and Windows' commit limit refuse such a request at once,
    // while macOS grants it, and the table's work then runs until the system
    // stops the process.
    let (beta_max, epsilon) = (1.0_f64.next_down(), 1e-300);
    assert!(
        terms(beta_max, epsilon)
            .and_then(|count| count.checked_mul(4))
            .and_then(u64::checked_next_power_of_two)
            .is_none()
    );
    let parts = [Part::initial(true)];
    let huge = [
        ("feedback.series_beta_max", Value::Number(beta_max)),
        ("feedback.series_epsilon", Value::Number(epsilon)),
    ];
    assert_eq!(
        Engine::new(&settings(&huge), 48_000.0, &parts).err(),
        Some(Refusal::Series)
    );
    let discrete = [huge[0], huge[1], ("feedback.model", Value::Choice(1))];
    assert!(Engine::new(&settings(&discrete), 48_000.0, &parts).is_ok());
    let none = [("feedback.series_beta_max", Value::Number(0.0))];
    assert!(Engine::new(&settings(&none), 48_000.0, &parts).is_ok());
    assert!(Engine::new(&settings(&[]), 48_000.0, &parts).is_ok());
}

/// A part whose voice is OP6 alone, its own modulator at a FB, on algorithm
/// 32, the others silent, at twice the key's frequency, COARSE 2, its pitch
/// moved by the LFO's sine at SPEED 60 and PMD 40: its envelope rising at once
/// to L1 = 99, falling at R2 = 45 to L2 = 75, held there, and released at
/// R4 = 60.
fn self_loop(feedback: f64) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(32).expect("algorithm 32");
    voice.feedback = Parameter::new(feedback).expect("a feedback");
    voice.operators[5].coarse = Parameter::new(2.0).expect("a coarse");
    voice.lfo.wave = Wave::Sine;
    voice.lfo.speed = Parameter::new(60.0).expect("a speed");
    voice.lfo.pitch_depth = Parameter::new(40.0).expect("a depth");
    for (k, operator) in voice.operators.iter_mut().enumerate() {
        let level = if k == 5 { 99.0 } else { 0.0 };
        operator.output_level = Parameter::new(level).expect("a level");
    }
    let envelope = &mut voice.operators[5].envelope;
    for (j, (rate, level)) in [(99.0, 99.0), (45.0, 75.0), (99.0, 75.0), (60.0, 0.0)]
        .into_iter()
        .enumerate()
    {
        envelope.rates[j] = Parameter::new(rate).expect("a rate");
        envelope.levels[j] = Parameter::new(level).expect("a level");
    }
    part
}

/// Runs of samples over which the pitch envelope sweeps by more than half an octave each, up
/// and down past the frequencies at which the point form ceases to stand for the band-limited
/// one, or over which the gain rises past the loop gain at which it does, take the form at each
/// sample that needs it, wherever in its run it lies, as a render sample after sample does:
/// with an alias amplitude of 10⁻³, by which the two forms then differ, some thousands of times
/// what two renders of one signal may.
#[test]
fn a_self_loop_on_its_way_takes_the_form_over_runs() {
    for (model, fb, sweeps) in [
        (0_u8, 3.0, true),
        (2, 3.0, true),
        (2, 3.5, true),
        (0, 4.0, false),
        (2, 3.8, false),
    ] {
        let mut part = self_loop(fb);
        let voice = &mut part.patch.voice;
        if sweeps {
            let envelope = &mut voice.pitch_envelope;
            envelope.rates = [Parameter::new(10_000.0).expect("a rate"); 4];
            envelope.levels = [0.0, 99.0, 0.0, 50.0].map(|level| Parameter::new(level).expect("a level"));
        } else {
            voice.operators[5].envelope.rates[0] = Parameter::new(70.0).expect("a rate");
        }
        // The rates' key does not follow the envelope, so that the voice goes in runs.
        let settings = settings(&[
            ("feedback.model", Value::Choice(model)),
            ("alias.epsilon", Value::Number(-60.0)),
            ("scaling.rate_key", Value::Choice(1)),
        ]);
        let on = Event {
            offset: 0,
            kind: Kind::NoteOn {
                channel: 0,
                key: Key::new(if sweeps { 60 } else { 84 }).expect("a key"),
                velocity: 100.0,
                id: None,
            },
        };
        let render = |block: usize| {
            let mut engine = Engine::new(&settings, 48_000.0, std::slice::from_ref(&part)).expect("an engine");
            let (mut left, mut right) = (vec![0.0; 4096], vec![0.0; 4096]);
            for (n, (left, right)) in left.chunks_mut(block).zip(right.chunks_mut(block)).enumerate() {
                let events = if n == 0 { &[on][..] } else { &[] };
                engine.render(events, &mut [], &mut [left, right]);
            }
            (left, between_renders([&part], engine.configuration(), 4096))
        };
        let ((runs, bound), (samples, _)) = (render(4096), render(1));
        assert_renders(&runs, &samples, bound, &format!("model {model}, FB {fb}"));
    }
}

#[test]
fn a_self_loop_whose_feedback_comes_and_goes_takes_the_form_on_its_way() {
    // A part's patch exchanged for one of another FB, 0 on one side: κ goes from one to the
    // other in a line (MATH §7.1, §9.1), and the form, or the point form that stands for it,
    // is taken at each sample at the κ there, from the way's first to its last.
    const GLIDE: u64 = 480;
    let rate = 48_000.0;
    let settings = settings(&[("control.glide_s", Value::Number(0.01))]);
    let mut room = vec![0.0; table().len()];
    for (from, to) in [(4.0, 0.0), (0.0, 4.0), (2.5, 4.0)] {
        let parts = [from, to].map(self_loop);
        let mut engine = Engine::new(&settings, rate, &parts[..1]).expect("an engine");
        let mut patches = [CompiledPart::new(&parts[1], engine.configuration())];
        let band = engine.configuration().feedback.band;
        let on = Kind::NoteOn {
            channel: 0,
            key: Key::new(84).expect("a key"),
            velocity: 100.0,
            id: None,
        };
        let (start, mut series) = (100, 0);
        for n in 0..start + 2 * GLIDE {
            let kind = match n {
                0 => Some(on),
                _ if n == start => Some(Kind::Patch { part: 0, index: 0 }),
                _ => None,
            };
            let events: Vec<Event> = kind.map(|kind| Event { offset: 0, kind }).into_iter().collect();
            let (mut left, mut right) = ([0.0], [0.0]);
            engine.render(&events, &mut patches, &mut [&mut left, &mut right]);
            let context = engine.context(0).expect("a part");
            let voice = engine.voice(0, 0).expect("a voice");
            let probe = voice.probe(5, Instant::at(n), &context).expect("a note");
            let gone = f64::from(u32::try_from(n.saturating_sub(start).min(GLIDE)).expect("a count"));
            let share = gone / f64::from(u32::try_from(GLIDE).expect("a count"));
            let there = kappa(from) + (kappa(to) - kappa(from)) * share;
            let nu = frequency(context.patch.operators[5].ratio / rate, probe.pitch).abs();
            let loop_gain = beta(there, probe.gain);
            let solution = point(probe.phase, probe.gain, loop_gain, ITERATIONS);
            let expected = band_limited(
                solution,
                probe.phase,
                probe.gain,
                loop_gain,
                nu,
                0,
                &band,
                table(),
                &mut room,
            );
            assert!(
                (left[0] - expected).abs() <= 1e-11,
                "FB {from} to {to}, sample {n}: {} against {expected}, the point form {solution}",
                left[0]
            );
            let on_its_way = n > start && n < start + GLIDE;
            series += usize::from(on_its_way && (expected - solution).abs() > 1e-9);
        }
        assert!(
            series > 50,
            "FB {from} to {to}: {series} samples of the series on its way"
        );
    }
}

#[test]
fn a_self_loop_takes_the_form_at_each_sample() {
    let rate = 48_000.0;
    for (model, fb, key, clamp) in [
        (0_u8, 5.0, 84_u8, 0.999),
        (2, 6.0, 84, 0.999),
        (2, 6.0, 84, 0.5),
        (0, 5.0, 60, 0.999),
        (2, 6.0, 36, 0.999),
    ] {
        let changes = [
            ("feedback.model", Value::Choice(model)),
            ("feedback.beta_clamp", Value::Number(clamp)),
        ];
        let configuration_settings = settings(&changes);
        let mut engine = Engine::new(&configuration_settings, rate, &[self_loop(fb)]).expect("an engine");
        let band = engine.configuration().feedback.band;
        let clamp = engine.configuration().feedback.beta_clamp;
        let on = Kind::NoteOn {
            channel: 0,
            key: Key::new(key).expect("a key"),
            velocity: 100.0,
            id: None,
        };
        let off = Kind::NoteOff {
            notes: Notes::on(0, Key::new(key).expect("a key")),
        };
        let mut room = vec![0.0; table().len()];
        let (mut forms, mut blended, mut points) = (0_u32, 0_u32, 0_u32);
        let mut before = f64::INFINITY;
        for n in 0..9000_u64 {
            let events: Vec<Event> = match n {
                0 => vec![Event { offset: 0, kind: on }],
                7000 => vec![Event { offset: 0, kind: off }],
                _ => Vec::new(),
            };
            let (mut left, mut right) = ([0.0], [0.0]);
            engine.render(&events, &mut [], &mut [&mut left, &mut right]);
            let context = engine.context(0).expect("a part");
            let voice = engine.voice(0, 0).expect("a voice");
            let Some(probe) = voice.probe(5, Instant::at(n), &context) else {
                continue;
            };
            let ratio = context.patch.operators[5].ratio;
            let nu = frequency(ratio / rate, probe.pitch).abs();
            let full = beta(kappa(fb), probe.gain);
            let loop_gain = if model == 2 { full.clamp(-clamp, clamp) } else { full };
            let lags = before.at_least(loop_gain.abs()) > engine.configuration().feedback.relaxation_onset;
            before = loop_gain.abs();
            if model == 0 && lags {
                // The relaxation lags where |β| passes its onset at either end
                // of the sample (MATH §9.6).
                continue;
            }
            let solution = point(probe.phase, probe.gain, loop_gain, ITERATIONS);
            let expected = band_limited(
                solution,
                probe.phase,
                probe.gain,
                loop_gain,
                nu,
                0,
                &band,
                table(),
                &mut room,
            );
            // The relaxation's Y, and the clamp's state, is the point form still.
            let state = voice.memory().states().nth(5).expect("OP6's state");
            assert!((state - solution).abs() <= 1e-11, "model {model}, sample {n}: Y");
            assert!(
                (left[0] - expected).abs() <= 1e-11,
                "model {model}, FB {fb}, key {key}, sample {n}: {} against {expected}",
                left[0]
            );
            let weight = blend(loop_gain.abs(), band.beta_max, band.blend);
            if expected.to_bits() == solution.to_bits() {
                points += 1;
            } else if weight < 1.0 {
                blended += 1;
            } else {
                forms += 1;
            }
        }
        println!(
            "model {model}, FB {fb}, key {key}, clamp {clamp}: {forms} series, {blended} blended, {points} point forms"
        );
        if key == 84 && clamp > 0.8 {
            assert!(
                forms > 100 && blended > 10,
                "model {model}: {forms} series, {blended} blended"
            );
        }
        if clamp < 0.8 {
            assert!(forms > 1000, "a clamp of {clamp}: {forms} series");
        }
        if key == 36 {
            assert!(points > 1000, "model {model}, key {key}: {points} point forms");
        }
    }
}

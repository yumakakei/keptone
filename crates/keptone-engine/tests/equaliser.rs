// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The equaliser in the engine (docs/MATH.md §10.7, §14): the equaliser that a
//! configuration takes as `adaa.droop_eq` and its kernel's order ask, the
//! design of `droop::design`, the defaults' counts of taps and the refusal of
//! one that cannot be designed; each part's running filter against the
//! convolution of its taps within its bound, an impulse giving its taps, none
//! giving each sample as it is, and its inputs below `engine.flush_below` kept
//! as 0.

mod common;

use common::Random;
use keptone_engine::configuration::{Configuration, DroopEq, Refusal};
use keptone_engine::engine::Engine;
use keptone_engine::equaliser::{self, Equaliser};
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::resample::Design;
use keptone_math::eft::{two_product, two_sum};
use keptone_math::{MinMax, droop};
use keptone_model::settings::{self, Settings, Value};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// Settings that the engine takes, changed as given.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    for &(name, value) in [
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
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

/// The configuration of settings at a host rate, its kernel of an order set
/// after `Configuration::new`, which refuses the orders above 0 until the
/// engine computes them (DESIGN §16).
fn configured(changes: &[(&str, Value)], host: f64, order: u8) -> Configuration {
    let mut configuration = Configuration::new(&settings(changes), host).expect("a configuration");
    configuration.kernel = Kernel {
        order,
        modulators: true,
    };
    configuration
}

/// An index as a binary64.
fn real(index: usize) -> f64 {
    f64::from(u32::try_from(index).expect("a small index"))
}

/// 2ᵏ for k of binary64's normal exponents, from its bits.
fn power(k: i32) -> f64 {
    f64::from_bits(u64::try_from(1023 + k).expect("a normal exponent") << 52)
}

#[test]
fn a_configuration_takes_the_equaliser_that_its_mode_and_kernel_ask_for() {
    // Under `on` wherever the kernel has an order above 0, under `auto` where
    // the droop at the passband's edge exceeds the tolerance, under `off`
    // never, and at order 0 under none (MATH §10.7): the design that
    // `droop::design` gives for tₚ = fₚ/fₑ, the order, the cap and the
    // tolerance, at the default cap and at one of 0.5 dB, which the droop
    // passes at M = 1, and each part's filter of its taps.
    let (mut designed, mut automatic) = (0, [0, 0]);
    for host in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for factor in [1_u64, 2] {
            for (mode, index) in [(DroopEq::Auto, 0), (DroopEq::On, 1), (DroopEq::Off, 2)] {
                for (tolerance, cap) in [(0.01, 6.0), (1.0, 6.0), (3.0, 6.0), (0.01, 0.5)] {
                    for order in 0..=2_u8 {
                        let changes = [
                            ("engine.oversampling", Value::Integer(factor)),
                            ("adaa.droop_eq", Value::Choice(index)),
                            ("adaa.droop_eq_tolerance_db", Value::Number(tolerance)),
                            ("adaa.droop_eq_max_db", Value::Number(cap)),
                        ];
                        let configuration = configured(&changes, host, order);
                        assert_eq!(configuration.droop_eq, mode);
                        let passband = configuration.passband_hz / configuration.sample_rate;
                        let r = u32::from(order);
                        let wanted = order > 0
                            && match mode {
                                DroopEq::Auto => droop::needed(passband, r, tolerance),
                                DroopEq::On => true,
                                DroopEq::Off => false,
                            };
                        let expected = wanted.then(|| droop::design(passband, r, cap, tolerance).expect("a design"));
                        let label =
                            format!("{host} Hz, M = {factor}, {mode:?}, {tolerance} dB, cap {cap} dB, order {order}");
                        assert_eq!(
                            equaliser::design(&configuration).expect("designed").as_ref(),
                            expected.as_ref(),
                            "{label}"
                        );
                        let design = Design::new(&configuration).expect("a design");
                        assert_eq!(design.equalisation(), expected.as_ref(), "{label}");
                        let filter = design.equaliser().expect("an equaliser");
                        assert_eq!(
                            filter.taps(),
                            expected.as_ref().map(|design| design.taps.values.as_slice()),
                            "{label}"
                        );
                        designed += usize::from(wanted);
                        if mode == DroopEq::Auto && order > 0 {
                            automatic[usize::from(wanted)] += 1;
                        }
                    }
                }
            }
        }
    }
    println!(
        "{designed} equalisers designed, {} automatic ones taken and {} left",
        automatic[1], automatic[0]
    );
    assert!(automatic[0] > 0 && automatic[1] > 0);
}

#[test]
fn the_defaults_take_the_taps_that_math_gives() {
    // MATH §10.7: under ADAA-2 at the defaults, 11, 10, 8 and 7 taps at M = 2
    // from 44.1, 48, 96 and 192 kHz, and 19 at M = 1 from 44.1 and 48 kHz, each
    // response attested within the tolerance of 0.01 dB.
    for (host, factor, taps) in [
        (44_100.0, 2_u64, 11),
        (48_000.0, 2, 10),
        (96_000.0, 2, 8),
        (192_000.0, 2, 7),
        (44_100.0, 1, 19),
        (48_000.0, 1, 19),
    ] {
        let configuration = configured(&[("engine.oversampling", Value::Integer(factor))], host, 2);
        assert_eq!(configuration.droop_eq, DroopEq::Auto);
        let design = Design::new(&configuration).expect("a design");
        let equaliser = design.equalisation().expect("an equaliser at the defaults");
        assert_eq!(equaliser.taps.values.len(), taps, "{host} Hz, M = {factor}");
        assert!(equaliser.attest.bound <= 0.01 * core::f64::consts::LN_10 / 20.0);
    }
}

#[test]
fn an_equaliser_that_cannot_be_designed_is_refused_by_name() {
    // A tolerance of 0, which the settings' bounds never give, leaves the
    // design nothing to meet.
    let mut configuration = configured(&[("adaa.droop_eq", Value::Choice(1))], 48_000.0, 2);
    configuration.droop_eq_tolerance_db = 0.0;
    assert!(matches!(equaliser::design(&configuration), Err(Refusal::Equaliser)));
    assert!(matches!(Design::new(&configuration), Err(Refusal::Equaliser)));
    assert!(matches!(Engine::prepared(configuration, &[]), Err(Refusal::Equaliser)));
}

/// The convolution Σₖ hₖxₖ as a double-double, each product split by a
/// two-product and each high part added by a two-sum, the low parts and the
/// two-sums' errors summed apart and added last: for n terms, each low part
/// within u of its product and each two-sum's error within u of the sum
/// before it, at most uΣ|hₖxₖ|(1 + u), so that the 2n low terms, summed with
/// 2n roundings, err by at most γ₂ₙ(n + 1)u(1 + u)²Σ|hₖxₖ|, below
/// 4n(n + 1)u²Σ|hₖxₖ| for n below 2⁴⁰; and the last addition rounds once, u
/// of the result. Every product here lies between 2⁻²⁰⁰ and 2²⁰⁰ in magnitude
/// or is 0, so that no two-product underflows.
fn convolution(taps: &[f64], inputs: &[f64]) -> f64 {
    let (mut high, mut low) = (0.0_f64, 0.0_f64);
    for (&tap, &input) in taps.iter().zip(inputs) {
        let (product, error) = two_product(tap, input);
        let (sum, rounding) = two_sum(high, product);
        high = sum;
        low += rounding + error;
    }
    high + low
}

/// The equaliser's sum as MATH §10.7 orders it: each term fused into the sum
/// from the last tap to the first.
fn fused(taps: &[f64], inputs: &[f64]) -> f64 {
    taps.iter()
        .zip(inputs)
        .rev()
        .fold(0.0, |sum, (&tap, &input)| tap.mul_add(input, sum))
}

#[test]
fn an_equaliser_convolves_its_taps_within_its_bound() {
    // Random taps, J + 1 of 1 to 48, of magnitudes from 2⁻¹⁰⁰ to 2¹⁰⁰ and
    // either sign, and random inputs alike, zeros among them: each output
    // the fused sum in MATH §10.7's order, bit for bit, and within
    // γ_{J+1}Σₖ|hₖ||xₙ₋ₖ| of the convolution, against the double-double one
    // within u of itself and 4n(n + 1)u²Σₖ|hₖ||xₙ₋ₖ|, n = J + 1, with nothing
    // flushed.
    let mut random = Random(0x6571_7561_6c69_7365);
    let drawn = |random: &mut Random| {
        if random.one_in(8) {
            0.0
        } else {
            let sign = if random.one_in(2) { -1.0 } else { 1.0 };
            let exponent = i32::try_from(random.below(201)).expect("small") - 100;
            sign * (1.0 + random.unit()) * power(exponent)
        }
    };
    let (mut worst, mut outputs) = (0.0_f64, 0);
    for _ in 0..400 {
        let count = 1 + random.index(48);
        let taps: Vec<f64> = (0..count).map(|_| drawn(&mut random)).collect();
        let Some(built) = Equaliser::of(&taps) else {
            panic!("an equaliser of {count} taps");
        };
        let mut equaliser = built.flushing_below(0.0);
        let mut inputs = vec![0.0; count];
        for _ in 0..(3 * count) {
            let x = drawn(&mut random);
            inputs.rotate_right(1);
            inputs[0] = x;
            let y = equaliser.push(x);
            assert_eq!(y.to_bits(), fused(&taps, &inputs).to_bits(), "{count} taps");
            let exact = convolution(&taps, &inputs);
            let n = real(count);
            // Σₖ|hₖ||xₙ₋ₖ| taken up by the products' roundings and the sum's.
            let magnitude =
                taps.iter().zip(&inputs).map(|(h, x)| (h * x).abs()).sum::<f64>() * (2.0 * (n + 1.0)).mul_add(U, 1.0);
            let gamma = n * U / (1.0 - n * U);
            let bound = gamma.mul_add(magnitude, U * exact.abs()) + 4.0 * n * (n + 1.0) * U * U * magnitude;
            let error = (y - exact).abs();
            assert!(
                error <= bound,
                "{count} taps: {y:e} against {exact:e}, {error:e} > {bound:e}"
            );
            if bound > 0.0 {
                worst = worst.at_least(error / bound);
            }
            outputs += 1;
        }
    }
    println!("{outputs} outputs, the worst {worst:.3} of their bounds");
}

#[test]
fn an_impulse_gives_the_taps_and_none_gives_each_sample() {
    // y = h at each sample after an impulse of 1, then 0: every other product
    // is of an input of 0, and the impulse's own exact. With no equaliser
    // each sample comes back as it is, zeros of either sign alike.
    let taps = [1.0625, -0.0625, 2.5e-3, -1.5e-4, 7.0e-6];
    let mut equaliser = Equaliser::of(&taps).expect("an equaliser");
    let mut given = Vec::new();
    for n in 0..8 {
        given.push(equaliser.push(if n == 0 { 1.0 } else { 0.0 }));
    }
    let bits = |values: &[f64]| values.iter().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let expected: Vec<f64> = taps.iter().copied().chain([0.0; 3]).collect();
    assert_eq!(bits(&given), bits(&expected));
    let mut none = Equaliser::none();
    assert!(none.taps().is_none() && none.holds_zero());
    for x in [0.0, -0.0, 1.0e-310, -3.5, f64::MAX, -f64::MIN_POSITIVE] {
        assert_eq!(none.push(x).to_bits(), x.to_bits());
    }
    assert!(Equaliser::of(&[]).is_none());
}

#[test]
fn an_equaliser_keeps_no_input_below_its_threshold() {
    // At the default 2⁻⁵⁰⁰ an input of 2⁻⁵⁰¹ reaches the output that it is
    // given with, and is then kept as 0; one of 2⁻⁵⁰⁰ is kept; at a threshold
    // of 0 none is set to 0. Zeroing sets every kept input to 0 (MATH §13.4).
    // A design's filters take the configuration's `engine.flush_below`.
    let taps = [1.0, 0.5, 0.25];
    let tiny = f64::from_bits((1023 - 501) << 52);
    let mut flushing = Equaliser::of(&taps).expect("an equaliser");
    assert_eq!(flushing.push(tiny).to_bits(), tiny.to_bits());
    assert!(flushing.holds_zero());
    assert_eq!(flushing.push(0.0).to_bits(), 0.0_f64.to_bits());
    let kept = 2.0 * tiny;
    assert_eq!(flushing.push(kept).to_bits(), kept.to_bits());
    assert!(!flushing.holds_zero());
    assert_eq!(flushing.push(0.0).to_bits(), tiny.to_bits());
    let mut keeping = Equaliser::of(&taps).expect("an equaliser").flushing_below(0.0);
    keeping.push(tiny);
    assert_eq!(keeping.push(0.0).to_bits(), (0.5 * tiny).to_bits());
    assert!(!keeping.holds_zero());
    keeping.zero();
    assert!(keeping.holds_zero());
    assert_eq!(keeping.push(0.0).to_bits(), 0.0_f64.to_bits());
    let changes = [
        ("adaa.droop_eq", Value::Choice(1)),
        ("engine.flush_below", Value::Number(1.0)),
    ];
    let design = Design::new(&configured(&changes, 48_000.0, 2)).expect("a design");
    let mut designed = design.equaliser().expect("an equaliser");
    assert!(designed.taps().is_some_and(|taps| taps.len() > 1));
    designed.push(0.5);
    assert!(designed.holds_zero());
}

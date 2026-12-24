// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An envelope segment's progress over a piece of a sample on which its rates'
//! key moves (docs/MATH.md §4.7): the progress over the piece and the instant
//! at which it reaches a target, under both rate laws, for keys that a line
//! and a glide move across ρ's corners, and the LFO's swing beside them, on the
//! scales and beyond them, against their exact values at binary64 inputs,
//! which `scripts/progress_references.py` computed with fractions and mpmath
//! (`tests/data/progress.txt`, `tests/data/progress_swung.txt`), within the
//! bounds that the functions document; a later key's law; the stretches that a
//! walk shows as it takes them, and those between the corners of another law; and
//! the budget of parts that a piece spends.

use core::f64::consts::LN_2;

mod common;

use common::near;
use keptone_engine::eg::RateLaw;
use keptone_engine::eg::progress::{Key, Rates, Reach, Stretch, Swing, advance, advance_by, split};
use keptone_engine::pieces::{Budget, Shape};
use keptone_math::MinMax;

/// The references: each line's kind and its numbers.
fn references() -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/progress.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let kind = words.next().expect("a kind").to_owned();
            (kind, words.map(number).collect())
        })
        .collect()
}

/// The rates, key and length of a line's first ten numbers.
fn inputs(x: &[f64]) -> (Rates, Key, f64) {
    let [
        law,
        rate,
        sensitivity,
        clock_hz,
        sample_rate,
        key,
        slope,
        glide,
        glide_rate,
        length,
    ] = x[..10]
    else {
        panic!("ten inputs")
    };
    let rates = Rates {
        rate,
        sensitivity,
        clock_hz,
        law: if law == 0.0 { RateLaw::Dx7 } else { RateLaw::Exponential },
        sample_rate,
    };
    let key = Key {
        key,
        slope,
        glide,
        beyond: Key::BEYOND,
        rate: glide_rate,
        swing: None,
    };
    (rates, key, length)
}

/// |y − (hi + lo)|.
fn error(y: f64, hi: f64, lo: f64) -> f64 {
    ((y - hi) - lo).abs()
}

#[test]
fn progresses_within_their_bound() {
    let (mut checked, mut worst, mut split) = (0, 0.0_f64, 0);
    for (kind, x) in references().into_iter().filter(|(kind, _)| kind == "progress") {
        let (rates, key, length) = inputs(&x);
        let [hi, lo, bound] = x[10..] else {
            panic!("{kind}: thirteen numbers")
        };
        let mut budget = Budget::of(1_000_000_000);
        let Some(Reach::Beyond(progress)) = advance(&rates, &key, length, None, &mut budget) else {
            panic!("{x:?}: no progress within the budget")
        };
        let e = error(progress, hi, lo);
        assert!(
            e <= bound,
            "{x:?}: {progress:e}, exactly {hi:e}, error {e:e} > {bound:e}"
        );
        worst = worst.at_least(e / bound);
        checked += 1;
        if budget.evaluations() < 3_000_000_000 - 3 {
            split += 1;
        }
    }
    assert!(checked > 600 && split > 150, "{checked} pieces, {split} split");
    println!("progress: {checked} pieces, {split} of them split, the worst error {worst:.3} of its bound");
}

#[test]
fn reaches_within_their_bound() {
    let (mut checked, mut worst) = (0, 0.0_f64);
    for (_, x) in references().into_iter().filter(|(kind, _)| kind == "reach") {
        let (rates, key, length) = inputs(&x);
        let [target, hi, lo, bound] = x[10..] else {
            panic!("fourteen numbers")
        };
        let mut budget = Budget::of(1_000_000_000);
        let Some(Reach::Within(at)) = advance(&rates, &key, length, Some(target), &mut budget) else {
            panic!("{x:?}: the target not reached")
        };
        let e = error(at, hi, lo);
        assert!(e <= bound, "{x:?}: {at:e}, exactly {hi:e}, error {e:e} > {bound:e}");
        worst = worst.at_least(e / bound);
        checked += 1;
    }
    assert!(checked > 600, "{checked} targets");
    println!("reach: {checked} targets, the worst error {worst:.3} of its bound");
}

#[test]
fn a_piece_spends_its_budget() {
    // A key across the ramps of keys 23 to 114 at KRS 7 under the dx7 law:
    // a stretch for each ramp's bends and for each multiple of 4 that q
    // crosses, and none past the budget.
    let rates = Rates {
        rate: 50.0,
        sensitivity: 7.0,
        clock_hz: 49_096.0,
        law: RateLaw::Dx7,
        sample_rate: 48_000.0,
    };
    let key = Key {
        key: 10.0,
        slope: 120.0,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: None,
    };
    let mut budget = Budget::of(1_000_000_000);
    let Some(Reach::Beyond(whole)) = advance(&rates, &key, 1.0, None, &mut budget) else {
        panic!("within the budget")
    };
    let spent = 3_000_000_000 - budget.evaluations();
    assert!(spent > 120 && spent.is_multiple_of(3), "{spent} evaluations");
    let mut short = Budget::of_evaluations(spent - 1);
    assert_eq!(advance(&rates, &key, 1.0, None, &mut short), None);
    let mut exact = Budget::of_evaluations(spent);
    let again = advance(&rates, &key, 1.0, None, &mut exact);
    assert!(matches!(again, Some(Reach::Beyond(got)) if near(got, whole, 64.0)));
    assert_eq!(exact, Budget::of(0));
    // Under the exponential law a glide's stretch takes the rule's parts, each
    // n/3 of the budget for the n-point rule.
    let exponential = Rates {
        law: RateLaw::Exponential,
        ..rates
    };
    let glide = Key {
        key: 60.0,
        slope: 0.0,
        glide: 20.0,
        beyond: Key::BEYOND,
        rate: 2.0,
        swing: None,
    };
    let mut budget = Budget::of(1_000_000_000);
    assert!(advance(&exponential, &glide, 0.5, None, &mut budget).is_some());
    let spent = 3_000_000_000 - budget.evaluations();
    assert!(spent > 30 && !spent.is_multiple_of(3), "{spent} evaluations");
    let mut short = Budget::of_evaluations(spent - 1);
    assert_eq!(advance(&exponential, &glide, 0.5, None, &mut short), None);
    // The instant at which the glide's progress reaches a target is solved by
    // the rule over parts of the stretch that holds it, which the budget paid
    // for with the stretch: the same however little of the budget is left.
    let mut budget = Budget::of(1_000_000_000);
    let Some(Reach::Beyond(over)) = advance(&exponential, &glide, 0.5, None, &mut budget) else {
        panic!("within the budget")
    };
    let mut ample = Budget::of(1_000_000_000);
    let reached = advance(&exponential, &glide, 0.5, Some(0.6 * over), &mut ample);
    let Some(Reach::Within(at)) = reached else {
        panic!("{reached:?}")
    };
    assert!(at > 0.0 && at < 0.5, "{at}");
    let mut exact = Budget::of_evaluations(3_000_000_000 - ample.evaluations());
    assert_eq!(
        advance(&exponential, &glide, 0.5, Some(0.6 * over), &mut exact),
        reached
    );
    assert_eq!(exact, Budget::of(0));
    // A key that holds still takes one stretch, and the target at 0 at once.
    let mut budget = Budget::of(2);
    let still = Key::still(60.0);
    let Some(Reach::Beyond(steady)) = advance(&rates, &still, 1.0, None, &mut budget) else {
        panic!("one stretch")
    };
    assert_eq!((steady, budget), (rates.step(60.0), Budget::of(1)));
    let mut budget = Budget::of(2);
    assert_eq!(
        advance(&rates, &still, 1.0, Some(0.0), &mut budget),
        Some(Reach::Within(0.0))
    );
    // A piece of no length makes no progress.
    let mut budget = Budget::of(0);
    assert_eq!(advance(&rates, &key, 0.0, None, &mut budget), Some(Reach::Beyond(0.0)));
}

#[test]
fn a_walk_whose_intermediates_leave_binary64_keeps_its_values() {
    let u = f64::EPSILON / 2.0;
    // A key across ρ's corners at 10³⁰⁸ keys a sample under KRS 1000 and the
    // exponential law: stretches of some 10⁻³⁰⁸ samples, over which ρ's slope
    // in time leaves binary64 though the octaves that ρ moves do not, then
    // the key past the last group, where ρ holds still. The piece's progress
    // is ρ there over the piece but for the 10⁻³⁰⁶ samples before it, which
    // binary64 cannot tell: within 4u of it, the last stretch's product and
    // the sums.
    let rates = Rates {
        rate: 50.0,
        sensitivity: 1000.0,
        clock_hz: 49_096.0,
        law: RateLaw::Exponential,
        sample_rate: 48_000.0,
    };
    let key = Key {
        key: 30.5,
        slope: 1e308,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: None,
    };
    let last = rates.step(200.0);
    assert_eq!(rates.step(150.0), last);
    let mut budget = Budget::of(1_000_000);
    let Some(Reach::Beyond(whole)) = advance(&rates, &key, 1.0, None, &mut budget) else {
        panic!("within the budget")
    };
    assert!(((whole - last) / last).abs() <= 4.0 * u, "{whole:e} against {last:e}");
    // Under the dx7 law at R and KRS 1000, whose progress a sample, beyond
    // 2⁵¹², leaves binary64 when squared: a still key reaches a target at
    // target/ρ, which the root takes exactly, and a key falling down the ramp
    // of keys 62 to 63, where 2ρ′t leaves binary64 too, at an instant over
    // which its progress is the target within the roundings of the root
    // (seven) and of the progress (a few), 16u, and twice ρ's error, as the
    // progress over the instant takes ρ at its end where the root took the
    // stretch's line: 2.75u and a quarter of q's error in octaves, q within
    // 41uM of itself, M = 41·1000/64 + 1000·31/8 the largest of its terms.
    let huge = Rates {
        rate: 1000.0,
        law: RateLaw::Dx7,
        ..rates
    };
    let still = Key::still(60.0);
    let rho = huge.step(60.0);
    assert!(rho > 1e160, "{rho:e}");
    let mut budget = Budget::of(10);
    assert_eq!(
        advance(&huge, &still, 1.0, Some(0.3 * rho), &mut budget),
        Some(Reach::Within(0.3 * rho / rho))
    );
    let falling = Key {
        key: 62.9,
        slope: -0.8,
        ..still
    };
    assert!(huge.step(62.1) < 1e-6 * huge.step(62.9));
    let mut budget = Budget::of(1_000_000);
    let Some(Reach::Beyond(over)) = advance(&huge, &falling, 1.0, None, &mut budget) else {
        panic!("within the budget")
    };
    let target = 0.5 * over;
    let mut budget = Budget::of(1_000_000);
    let reached = advance(&huge, &falling, 1.0, Some(target), &mut budget);
    let Some(Reach::Within(at)) = reached else {
        panic!("{reached:?}")
    };
    let mut budget = Budget::of(1_000_000);
    let Some(Reach::Beyond(made)) = advance(&huge, &falling, at, None, &mut budget) else {
        panic!("within the budget")
    };
    let rho_error = 2.75 * u + 41.0 * (41.0 * 1000.0 / 64.0 + 1000.0 * 31.0 / 8.0) * u * LN_2 / 4.0;
    let bound = 16.0 * u + 2.0 * rho_error;
    assert!(((made - target) / target).abs() <= bound, "{made:e} against {target:e}");
    // Progress beyond binary64: a sample's at its largest number where the
    // speed over the engine's rate leaves it, and a key across corners or a
    // glide of many parts over four samples at a sample's largest progress,
    // whose sums leave binary64 and are taken at its largest number: the
    // glide rising up the ramp of keys 62 to 63, whose ρ the rule takes from
    // the stretch's start, a sample's largest progress, up by the octaves of
    // q′(kᴿ − kᴿ₀)/4.
    let fastest = Rates {
        rate: 10_000.0,
        sample_rate: 1.0,
        ..huge
    };
    assert_eq!(
        Rates {
            sample_rate: 0.05,
            ..fastest
        }
        .step(60.0),
        f64::MAX
    );
    assert_eq!((fastest.step(30.0), fastest.step(100.0)), (f64::MAX, f64::MAX));
    let across = Key {
        key: 30.0,
        slope: 17.5,
        ..still
    };
    let mut budget = Budget::of(1_000_000);
    assert_eq!(
        advance(&fastest, &across, 4.0, None, &mut budget),
        Some(Reach::Beyond(f64::MAX))
    );
    let gliding = Key {
        key: 62.9,
        slope: 0.0,
        glide: -0.8,
        beyond: Key::BEYOND,
        rate: 0.5,
        swing: None,
    };
    let exponential = Rates {
        law: RateLaw::Exponential,
        ..fastest
    };
    let mut budget = Budget::of(1_000_000);
    assert_eq!(
        advance(&exponential, &gliding, 4.0, None, &mut budget),
        Some(Reach::Beyond(f64::MAX))
    );
}

#[test]
fn a_speed_beyond_binary64_is_its_largest_number_over_a_stretch() {
    // At KRS 10⁴⁰ ρ lies beyond binary64 at the keys of the last groups, and is binary64's
    // largest finite number there (MATH §0.5, §4.1): a key that moves among them, on a line, and
    // under the dx7 law by a glide or with the LFO too, makes the progress of that speed over a
    // stretch, whatever the octaves that q passes, and reaches a target at its share of it. And
    // where ρ comes to that number inside the stretch, no more.
    let u = f64::EPSILON / 2.0;
    let fastest = f64::MAX / 48_000.0;
    let swing = Swing {
        depth: 0.2,
        depth_slope: 0.0,
        shape: Shape::Sine { turns: 0.1, step: 0.3 },
    };
    for law in [RateLaw::Dx7, RateLaw::Exponential] {
        let rates = Rates {
            rate: 50.0,
            sensitivity: 1e40,
            clock_hz: 49_096.0,
            law,
            sample_rate: 48_000.0,
        };
        for (key, slope, glide, swing) in [
            (110.2, 0.3, 0.0, None),
            (110.8, -0.3, 0.0, None),
            (110.5, 0.0, 0.3, None),
            (110.5, 0.0, 0.0, Some(swing)),
        ] {
            if law == RateLaw::Exponential && (glide != 0.0 || swing.is_some()) {
                // Its rule would take more parts than any budget.
                continue;
            }
            let key = Key {
                key,
                slope,
                glide,
                beyond: Key::BEYOND,
                rate: 2.0,
                swing,
            };
            assert!((rates.step(key.at(0.0)) - fastest).abs() <= u * fastest);
            for length in [1.0, 0.25] {
                let mut budget = Budget::of(1_000_000);
                let Some(Reach::Beyond(progress)) = advance(&rates, &key, length, None, &mut budget) else {
                    panic!("{law:?}, {key:?}: within the budget")
                };
                let exact = fastest * length;
                assert!(
                    (progress - exact).abs() <= 8.0 * u * exact,
                    "{law:?}, {key:?}: {progress:e}, not {exact:e}"
                );
                let mut budget = Budget::of(1_000_000);
                let reached = advance(&rates, &key, length, Some(0.5 * exact), &mut budget);
                let Some(Reach::Within(at)) = reached else {
                    panic!("{law:?}, {key:?}: {reached:?}")
                };
                assert!((at - 0.5 * length).abs() <= 32.0 * u * length, "{law:?}, {key:?}: {at}");
            }
        }
        // A key that comes to the last group from below, where ρ is 0.
        let rising = Key {
            key: 21.5,
            slope: 100.0,
            glide: 0.0,
            beyond: Key::BEYOND,
            rate: 0.0,
            swing: None,
        };
        let mut budget = Budget::of(1_000_000);
        let Some(Reach::Beyond(progress)) = advance(&rates, &rising, 1.0, None, &mut budget) else {
            panic!("{law:?}: within the budget")
        };
        assert!(
            progress > 0.9 * fastest && progress <= fastest * (1.0 + 8.0 * u),
            "{law:?}: {progress:e}"
        );
    }
}

#[test]
fn a_later_key_follows_the_same_law() {
    // From any instant of a piece on, the key's law is the same: a piece that
    // starts τ samples in takes kᴿ(τ) at its start, and kᴿ(τ + σ)
    // at σ within the bound below; a glide keeps its sign until it arrives,
    // and then leaves a key that holds its line.
    let u = f64::EPSILON / 2.0;
    let keys = [
        Key::still(60.0),
        Key {
            key: 60.0,
            slope: 0.01,
            glide: 0.0,
            beyond: Key::BEYOND,
            rate: 0.0,
            swing: None,
        },
        Key {
            key: 60.0,
            slope: 0.0,
            glide: 12.0,
            beyond: Key::BEYOND,
            rate: 0.001,
            swing: None,
        },
        Key {
            key: 60.0,
            slope: 0.0,
            glide: -12.0,
            beyond: Key::BEYOND,
            rate: 0.001,
            swing: None,
        },
        Key {
            key: 40.0,
            slope: -0.002,
            glide: -7.5,
            beyond: Key::BEYOND,
            rate: 0.0003,
            swing: None,
        },
        Key {
            key: 90.0,
            slope: 0.003,
            glide: 24.0,
            beyond: Key::BEYOND,
            rate: 0.01,
            swing: None,
        },
    ];
    for key in keys {
        assert_eq!(key.later(0.0), key);
        for tau in [0.5, 10.0, 300.0, 1e4] {
            let later = key.later(tau);
            assert!(near(later.at(0.0), key.at(tau), 8.0), "{key:?} at {tau}");
            assert!(near(later.slope, key.slope, 4.0));
            assert!(
                later.glide == 0.0 || later.glide.signum() == key.glide.signum(),
                "{key:?} at {tau}: {later:?}"
            );
            // Every glide here arrives before 10⁴ samples.
            if tau >= 1e4 {
                assert_eq!((later.glide, later.rate), (0.0, 0.0), "{key:?} at {tau}");
            }
            for sigma in [0.25, 1.0, 100.0, 2e4] {
                // Key::at rounds within u(|k| + |b|t) + 4.35u(|d| + 3) + u|kᴿ|,
                // t the instant. The later key's start rounds within u(|k| +
                // |b|τ) and 4.35u(|d| + 3), which its glide's law carries at a
                // factor e^(−ρσ) ≤ 1, before its own evaluation; and τ + σ
                // rounds within u(τ + σ), which moves kᴿ by at most u(|b|t +
                // 0.37(|d| + 3)). Their sum lies below 3u|k| + 4u|b|t +
                // 17.8u(|d| + 3) + 2u|kᴿ|.
                let t = tau + sigma;
                let (a, b) = (later.at(sigma), key.at(t));
                let bound = 20.0 * u * (key.key.abs() + key.slope.abs() * t + key.glide.abs() + 3.0 + b.abs());
                assert!((a - b).abs() <= bound, "{key:?} at {tau} + {sigma}: {a} against {b}");
            }
        }
    }
}

/// The swinging keys' references: each line's kind and its numbers.
fn swung_references() -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/progress_swung.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let kind = words.next().expect("a kind").to_owned();
            (kind, words.map(number).collect())
        })
        .collect()
}

/// The rates, key and length of a swinging key's line's first fifteen
/// numbers: its line and glide as [`inputs`] reads them, and its swing.
fn swung_inputs(x: &[f64]) -> (Rates, Key, f64) {
    let [wave, depth, depth_slope, first, second, length] = x[9..15] else {
        panic!("fifteen inputs")
    };
    let mut line = x[..10].to_vec();
    line[9] = length;
    let (rates, key, _) = inputs(&line);
    let shape = if wave == 0.0 {
        Shape::Sine {
            turns: first,
            step: second,
        }
    } else {
        Shape::Linear {
            value: first,
            slope: second,
        }
    };
    let swing = Swing {
        depth,
        depth_slope,
        shape,
    };
    (
        rates,
        Key {
            swing: Some(swing),
            ..key
        },
        length,
    )
}

#[test]
fn swinging_keys_progress_and_reach_within_their_bounds() {
    // Keys that the LFO swings beside a line and a glide, as it moves the
    // level's key under `scaling.key = pitch`: the progress over the piece and
    // the instant at which it reaches a target, against their exact values at
    // binary64 inputs, within the relative bound that holds for any stretches
    // that the sweep takes (`scripts/progress_references.py`). The first eight
    // turn past a corner of ρ with both their ends below it, under each law:
    // one whose swing's depth a fade moves from 0 and one whose glide turns
    // it, which only the whole bound of their curvature finds, the second
    // again with the corner 10⁻⁶ keys below its peak, which no halving
    // reaches, so that only a range widened by all but the key's own rounding
    // holds the corner, and a sine turned against its line, which only the
    // sine's slope of the right sign finds.
    let (mut progresses, mut reaches, mut halved) = (0, 0, 0);
    let (mut worst_progress, mut worst_reach) = (0.0_f64, 0.0_f64);
    for (kind, x) in swung_references() {
        let (rates, key, length) = swung_inputs(&x);
        let mut budget = Budget::of(1_000_000_000);
        if kind == "progress" {
            let [hi, lo, bound] = x[15..] else {
                panic!("eighteen numbers")
            };
            let Some(Reach::Beyond(progress)) = advance(&rates, &key, length, None, &mut budget) else {
                panic!("{x:?}: no progress within the budget")
            };
            let e = error(progress, hi, lo);
            assert!(
                e <= bound,
                "{x:?}: {progress:e}, exactly {hi:e}, error {e:e} > {bound:e}"
            );
            worst_progress = worst_progress.at_least(e / bound);
            progresses += 1;
            if budget.evaluations() < 3_000_000_000 - 6 {
                halved += 1;
            }
        } else {
            let [target, hi, lo, bound] = x[15..] else {
                panic!("nineteen numbers")
            };
            let Some(Reach::Within(at)) = advance(&rates, &key, length, Some(target), &mut budget) else {
                panic!("{x:?}: the target not reached")
            };
            let e = error(at, hi, lo);
            assert!(e <= bound, "{x:?}: {at:e}, exactly {hi:e}, error {e:e} > {bound:e}");
            worst_reach = worst_reach.at_least(e / bound);
            reaches += 1;
        }
    }
    assert!(
        progresses == 252 && reaches > 200 && halved > 40,
        "{progresses}, {reaches}, {halved}"
    );
    println!(
        "swinging keys: {progresses} pieces, {halved} of them in more than two stretches, the worst error \
         {worst_progress:.3} of its bound; {reaches} targets, the worst {worst_reach:.3}"
    );
}

#[test]
fn a_stretch_bounds_its_speed_between_two_instants() {
    // The largest progress a sample between two instants of a stretch, and a bound
    // of its slope in time there, which the search for the crossings of an end
    // level takes (MATH §4.7, §10.10): no less than the speed and the slope at any
    // instant between them, on every stretch of the references' pieces, their keys
    // moved along lines and glides and swung by the LFO, and the speed's no more
    // than what the key's bend lets it pass its larger value at the two.
    let (mut stretches, mut swung, mut tight) = (0, 0, 0);
    let steady = references().into_iter().map(|(_, x)| inputs(&x));
    let pieces = steady.chain(swung_references().into_iter().map(|(_, x)| swung_inputs(&x)));
    for (rates, key, length) in pieces {
        let mut found = Vec::new();
        let mut budget = Budget::of(10_000);
        let whole = advance_by(&rates, &key, length, None, &mut budget, &mut |stretch| {
            found.push(*stretch);
        });
        if whole.is_none() {
            continue;
        }
        for stretch in found {
            let span = stretch.end - stretch.start;
            for (from, to) in [(0.0, 1.0), (0.0, 0.5), (0.25, 0.75), (0.9, 1.0)] {
                let [a, b] = [from, to].map(|share: f64| share.mul_add(span, stretch.start).at_most(stretch.end));
                let (speed, slope) = stretch.largest(a, b);
                let mut most = [0.0_f64; 2];
                for part in 0..=16 {
                    let at = (f64::from(part) / 16.0).mul_add(b - a, a).at_most(b);
                    let (there, moving) = stretch.step(at);
                    // Each rounds within some tens of u of itself.
                    let slack = 1.0 + 256.0 * f64::EPSILON;
                    assert!(there <= speed * slack, "{key:?} at {at}: {there:e} above {speed:e}");
                    assert!(
                        moving.abs() <= slope * slack,
                        "{key:?} at {at}: a slope of {moving:e} above {slope:e}"
                    );
                    most = [most[0].at_least(there), most[1].at_least(moving.abs())];
                }
                tight += usize::from(speed <= most[0] * 1.5 && slope <= most[1] * 3.0);
                swung += usize::from(key.swing.is_some());
                stretches += 1;
            }
        }
    }
    println!("{stretches} spans of stretches, {swung} of them swung, {tight} whose bounds are near");
    assert!(
        swung > 2000 && stretches > 2 * swung && 10 * tight > 8 * stretches,
        "{stretches}, {swung}, {tight}"
    );
}

#[test]
fn a_later_swing_follows_the_same_law() {
    // A swinging key from τ samples on: kᴿ(τ) at its start, and
    // kᴿ(τ + σ) at σ within the bound below.
    let u = f64::EPSILON / 2.0;
    let swing = |shape: Shape, depth: f64, depth_slope: f64| Swing {
        depth,
        depth_slope,
        shape,
    };
    let keys = [
        (
            60.0,
            0.0,
            swing(
                Shape::Sine {
                    turns: 0.3,
                    step: 0.001,
                },
                12.0,
                0.0,
            ),
        ),
        (40.0, 0.002, swing(Shape::Sine { turns: 0.9, step: 0.25 }, -30.0, 0.01)),
        (
            70.0,
            -0.01,
            swing(
                Shape::Linear {
                    value: -0.5,
                    slope: 0.004,
                },
                6.0,
                0.002,
            ),
        ),
    ];
    for (start, slope, swing) in keys {
        let key = Key {
            key: start,
            slope,
            glide: 0.0,
            beyond: Key::BEYOND,
            rate: 0.0,
            swing: Some(swing),
        };
        assert_eq!(key.later(0.0), key);
        for tau in [0.5, 10.0, 300.0] {
            let later = key.later(tau);
            assert!(near(later.at(0.0), key.at(tau), 8.0), "{key:?} at {tau}");
            for sigma in [0.25, 1.0, 100.0] {
                // Each phase lies within u(3 + st) turns of its place, so that
                // the two sines lie within 2π·2u(3 + st)|A| of each other with
                // their own 1.46u|A| each; their depths within 2u(|A| + |A′|t);
                // and the line's parts as Key::at's: within 20u(|k| + |b|t +
                // |kᴿ|) for the line and 8u|A|(2π(3 + st) + 3) + 4u|A′|t for
                // the swing, |A| at most |A₀| + |A′|t.
                let t = tau + sigma;
                let (a, b) = (later.at(sigma), key.at(t));
                let turns = match swing.shape {
                    Shape::Sine { step, .. } => step.abs() * t,
                    _ => 0.0,
                };
                let depth = swing.depth.abs() + swing.depth_slope.abs() * t;
                let bound = 20.0 * u * (start.abs() + slope.abs() * t + b.abs())
                    + 8.0 * u * depth * (core::f64::consts::TAU * (3.0 + turns) + 3.0)
                    + 4.0 * u * swing.depth_slope.abs() * t;
                assert!((a - b).abs() <= bound, "{key:?} at {tau} + {sigma}: {a} against {b}");
            }
        }
    }
}

#[test]
fn a_halving_takes_a_part_of_the_budget() {
    // k = K₀ − 0.05·sin 2πτ over a sample at KRS 7 and rate 50, where q is 42
    // at key 59 and 43 at 60, ρ's corners at 59 and 60 between: its curvature
    // is at most M = 0.05·(2π)², 1.97. At K₀ = 59.9 the piece's range, its
    // ends' 59.9 widened by M/8, 0.247, holds the corner at 60, and its slope
    // at the middle, 0.31, lies below M, so the sweep halves it; each half's
    // range, widened by M/32, 0.062, holds no corner, and each is taken whole:
    // a halving and two stretches, three parts. At K₀ = 59.5 the whole piece's
    // widened range holds none: one part.
    let rates = Rates {
        rate: 50.0,
        sensitivity: 7.0,
        clock_hz: 49_096.0,
        law: RateLaw::Dx7,
        sample_rate: 48_000.0,
    };
    let key = |start: f64| Key {
        key: start,
        slope: 0.0,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: Some(Swing {
            depth: 0.05,
            depth_slope: 0.0,
            shape: Shape::Sine { turns: 0.0, step: 1.0 },
        }),
    };
    for (start, parts) in [(59.9, 3), (59.5, 1)] {
        let mut budget = Budget::of(10);
        assert!(advance(&rates, &key(start), 1.0, None, &mut budget).is_some());
        assert_eq!(Budget::of(10 - parts), budget, "at {start}");
        let mut short = Budget::of_evaluations(3 * u128::from(parts) - 1);
        assert_eq!(advance(&rates, &key(start), 1.0, None, &mut short), None, "at {start}");
    }
}

#[test]
fn a_split_takes_a_part_of_the_budget_for_each_stretch_and_each_halving() {
    // A line of a key from 60.25 to 64.75, a law's corners at the whole keys: five
    // stretches, from one to the next, and five parts of the budget; and the swing
    // of [`a_halving_takes_a_part_of_the_budget`] about 59.9, whose corner at 60 is
    // the law's: a halving and two stretches, neither of which comes to it.
    let corner = |from: f64, to: f64| {
        let whole = if to > from {
            from.floor() + 1.0
        } else {
            from.ceil() - 1.0
        };
        let within = if to > from { whole < to } else { whole > to };
        within.then_some(whole)
    };
    let line = Key {
        key: 60.25,
        slope: 4.5,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: None,
    };
    let swing = Key {
        key: 59.9,
        slope: 0.0,
        swing: Some(Swing {
            depth: 0.05,
            depth_slope: 0.0,
            shape: Shape::Sine { turns: 0.0, step: 1.0 },
        }),
        ..line
    };
    for (key, stretches, parts) in [(line, 5, 5), (swing, 2, 3)] {
        for short in [false, true] {
            let mut budget = Budget::of(if short { parts - 1 } else { parts });
            let mut taken: Vec<((f64, f64), (f64, f64))> = Vec::new();
            let whole = split(&key, 1.0, corner, &mut budget, |span, keys| {
                taken.push((span, keys));
                true
            });
            assert_eq!(
                (whole, budget.evaluations()),
                (!short, 0),
                "{parts} parts, short {short}"
            );
            assert_eq!(taken.len(), if short { stretches - 1 } else { stretches });
            for (index, &((from, to), (first, last))) in taken.iter().enumerate() {
                let before = if index == 0 { 0.0 } else { taken[index - 1].0.1 };
                assert!(from.to_bits() == before.to_bits() && from < to, "{taken:?}");
                for (at, there) in [(from, first), (to, last)] {
                    assert!((key.at(at) - there).abs() <= 1e-13, "{there} at {at}");
                }
            }
            if !short {
                assert_eq!(taken[stretches - 1].0.1.to_bits(), 1.0_f64.to_bits());
            }
        }
    }
    let mut keys = Vec::new();
    let mut budget = Budget::of(5);
    assert!(split(&line, 1.0, corner, &mut budget, |_, (_, last)| {
        keys.push(last);
        true
    }));
    assert_eq!(keys, [61.0, 62.0, 63.0, 64.0, 64.75]);
}

#[test]
fn a_split_ends_where_the_key_passes_corners_in_no_time() {
    // A key that goes further in binary64's least time than all of a law's corners lie apart,
    // the corners a step of binary64 from one to the next: none of them leaves a stretch
    // behind it, and each takes a part of the budget, so that the split gives way once none is
    // left, where a law of no more corners than that leaves the last stretch whole.
    let key = Key {
        slope: f64::MAX,
        ..Key::still(0.0)
    };
    let length = 1e-300;
    let dense = |from: f64, to: f64| Some(from.next_up()).filter(|&key| key < to);
    let mut budget = Budget::of(1000);
    assert!(!split(&key, length, dense, &mut budget, |_, _| true));
    assert_eq!(budget.evaluations(), 0);
    let few = |from: f64, to: f64| dense(from, to).filter(|&key| key <= 7.0 * f64::from_bits(1));
    let mut taken = Vec::new();
    let mut budget = Budget::of(8);
    assert!(split(&key, length, few, &mut budget, |span, _| {
        taken.push(span);
        true
    }));
    assert_eq!((taken, budget.evaluations()), (vec![(0.0, length)], 0));
}

#[test]
fn a_swing_s_sweep_spends_its_budget() {
    // A fast sine swinging the key over a few groups at KRS 7 crosses ρ's
    // corners many times within the piece: a stretch for each, and halvings
    // where it turns near them; past the budget, none.
    let rates = Rates {
        rate: 50.0,
        sensitivity: 7.0,
        clock_hz: 49_096.0,
        law: RateLaw::Dx7,
        sample_rate: 48_000.0,
    };
    let key = Key {
        key: 60.0,
        slope: 0.0,
        glide: 0.0,
        beyond: Key::BEYOND,
        rate: 0.0,
        swing: Some(Swing {
            depth: 7.0,
            depth_slope: 0.0,
            shape: Shape::Sine { turns: 0.1, step: 3.0 },
        }),
    };
    let mut budget = Budget::of(1_000_000_000);
    let Some(Reach::Beyond(whole)) = advance(&rates, &key, 1.0, None, &mut budget) else {
        panic!("progress within the budget")
    };
    let spent = 3_000_000_000 - budget.evaluations();
    assert!(spent > 150 && whole > 0.0, "{spent} evaluations, {whole}");
    let mut short = Budget::of_evaluations(spent - 1);
    assert_eq!(advance(&rates, &key, 1.0, None, &mut short), None);
}

#[test]
fn the_step_s_slope_follows_the_rate_law_on_either_side_of_an_instant() {
    // The step ρ/fₑ at a key and its slope in time where the key moves (MATH
    // §4.1, §4.7, §10.10): ρ's slope in q, C·2^m/4 from 4m to 4m + 4 under the
    // dx7 law and ρ·ln 2/4 under the exponential, times q's slope between whole
    // keys, times the key's slope, over fₑ; at a whole key, and at a multiple
    // of 4 of q, the side toward which the key moves after the instant, and the
    // one from which it comes before it, which a key that moves back the way it
    // came would take after it: the slope's opposite. Whole rates
    // and sensitivities make q whole at whole keys.
    use keptone_engine::eg::{rate, speed};
    let clock = 49_096.0;
    let rate_of = |law, r: f64, sensitivity: f64| Rates {
        rate: r,
        sensitivity,
        clock_hz: clock,
        law,
        sample_rate: 48_000.0,
    };
    let (mut sides, mut quarters, mut turned) = (0, 0, 0);
    for law in [RateLaw::Dx7, RateLaw::Exponential] {
        for (r, sensitivity) in [(50.0, 7.0), (33.0, 3.0), (80.0, 5.0)] {
            let rates = rate_of(law, r, sensitivity);
            let q = |key: f64| rate(r, sensitivity, key);
            for tenth in 0..=1270 {
                let key = f64::from(tenth) / 10.0;
                for slope in [1.5, -1.5, 0.0] {
                    let (step, got) = rates.step_jet(key, slope, false);
                    let (before, back) = (rates.step_jet(key, slope, true), rates.step_jet(key, -slope, false));
                    assert!(
                        near(before.0, back.0, 16.0) && near(before.1, -back.1, 16.0),
                        "the side before {key} moving {slope}"
                    );
                    let whole_or_quarter = !near(before.1, got, 1e6);
                    turned += u32::from(whole_or_quarter);
                    assert!(near(step, rates.step(key), 16.0), "the step at {key}");
                    let whole = key.floor();
                    let low = if key - whole <= 0.0 && slope < 0.0 {
                        whole - 1.0
                    } else {
                        whole
                    };
                    let moving = (q(low + 1.0) - q(low)) * slope;
                    let expected = if moving == 0.0 {
                        0.0
                    } else {
                        let at = q(key);
                        let speed_slope = match law {
                            RateLaw::Dx7 => {
                                let mut quarter = (at / 4.0).floor();
                                if at - 4.0 * quarter <= 0.0 && moving < 0.0 {
                                    quarter -= 1.0;
                                    quarters += 1;
                                }
                                (speed(4.0 * quarter + 4.0, clock, law) - speed(4.0 * quarter, clock, law)) / 4.0
                            }
                            RateLaw::Exponential => speed(at, clock, law) * (LN_2 / 4.0),
                        };
                        speed_slope * moving / 48_000.0
                    };
                    assert!(near(got, expected, 64.0), "the slope at {key} moving {slope}");
                    let bends = (q(whole + 1.0) - 2.0 * q(whole) + q(whole - 1.0)).abs() > 1e-9;
                    if key - whole <= 0.0 && slope != 0.0 && bends {
                        sides += 1;
                    }
                }
            }
        }
    }
    assert!(
        sides > 0 && quarters > 0 && turned > 0,
        "{sides} bends of q at whole keys, {quarters} multiples of 4, {turned} slopes that differ on the sides"
    );
}

#[test]
fn a_walk_shows_the_stretches_that_it_takes() {
    // A walk that shows its stretches gives what one that does not gives, within
    // some roundings, over the references' pieces, whole and up to their targets
    // (MATH §4.7): its stretches follow one another from the piece's start to its end
    // or to where the progress reaches the target, each from the end and the
    // progress of the one before. On each, the progress rises from what was made
    // by its start to what by its end, reaches a value where it has it, and is
    // made at the speed of the key there, whose slope in time is the side's that
    // a key moves toward within a cell of ρ, and which the largest of the
    // stretch bounds.
    let u = f64::EPSILON / 2.0;
    let (mut shown, mut worst, mut split) = (0, 0.0_f64, 0);
    for (kind, x) in references() {
        let (rates, key, length) = inputs(&x);
        let target = (kind == "reach").then(|| x[10]);
        let plain = advance(&rates, &key, length, target, &mut Budget::of(4096));
        let mut stretches: Vec<Stretch> = Vec::new();
        let mut visit = |stretch: &Stretch| stretches.push(*stretch);
        let given = advance_by(&rates, &key, length, target, &mut Budget::of(4096), &mut visit);
        // The same progress whether it is watched or not, but for some roundings.
        let alike = match (given, plain) {
            (Some(Reach::Beyond(a)), Some(Reach::Beyond(b))) | (Some(Reach::Within(a)), Some(Reach::Within(b))) => {
                near(a, b, 64.0)
            }
            _ => false,
        };
        assert!(alike, "{key:?}: {given:?} against {plain:?}");
        let (mut end, mut done) = (0.0_f64, 0.0_f64);
        for stretch in &stretches {
            assert_eq!(
                (stretch.start.to_bits(), stretch.made.to_bits()),
                (end.to_bits(), done.to_bits()),
                "{stretch:?}"
            );
            (end, done) = (stretch.end, stretch.done);
            let last = if stretch.start < stretch.end {
                stretch.progress(stretch.start) <= stretch.progress(stretch.end)
            } else {
                stretch.start.to_bits() == stretch.end.to_bits()
            };
            assert!(last, "{stretch:?}");
            let (mut before, span) = (stretch.made, stretch.end - stretch.start);
            let [first, final_step] = [stretch.start, stretch.end].map(|samples| stretch.step(samples).0);
            let (fastest, quickest) = stretch.largest(stretch.start, stretch.end);
            for share in [0.1_f64, 0.35, 0.5, 0.85] {
                let samples = share.mul_add(span, stretch.start);
                let progress = stretch.progress(samples);
                assert!(
                    before <= progress && progress <= stretch.done,
                    "{stretch:?} at {samples}"
                );
                before = progress;
                // The progress and the instant, each within some tens of u of the
                // progress and the instants that they come from.
                let again = stretch.reaches(progress);
                let slowest = first.at_most(final_step);
                let bound = 64.0 * u * (stretch.end + stretch.done / slowest);
                if slowest > 0.0 {
                    let error = (again - samples).abs();
                    assert!(
                        error <= bound,
                        "{stretch:?} at {samples}, again {again}: {error:e} > {bound:e}"
                    );
                    worst = worst.at_least(error / bound);
                }
                let (at, slope) = stretch.key_at(samples);
                let step = stretch.step(samples);
                assert!(near(at, key.at(samples), 8.0));
                assert!(near(step.0, rates.step(at), 16.0));
                if span > 1e-6 {
                    let expected = rates.step_jet(at, slope, false);
                    assert!(
                        near(step.0, expected.0, 16.0) && near(step.1, expected.1, 64.0),
                        "{stretch:?} at {samples}"
                    );
                }
                // Beside the roundings of q, some thousands of u of the speed
                // beyond its scale at most, which the search's 2⁻⁴⁰ covers.
                let margin = 1.0 + 1.0 / 1_099_511_627_776.0;
                assert!(
                    step.0 <= fastest * margin && step.1.abs() <= quickest * margin,
                    "{stretch:?} at {samples}: {step:?} against {fastest:e} and {quickest:e}"
                );
            }
            shown += 1;
        }
        split += usize::from(stretches.len() > 1);
        match given {
            Some(Reach::Beyond(progress)) => {
                assert!(near(end, length, 4.0) && near(done, progress, 64.0));
            }
            Some(Reach::Within(samples)) => {
                assert!(near(end, samples, 4.0));
                assert!(near(done, target.expect("a target"), 64.0));
            }
            None => unreachable!("a budget of 4096 parts"),
        }
    }
    assert!(
        shown > 4000 && split > 300,
        "{shown} stretches, {split} walks of several"
    );
    println!("{shown} stretches of {split} walks of several, the instants again {worst:.3} of their bound");
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The lesser and the greater of two numbers (docs/MATH.md §0.2): zeros of
//! either sign ordered −0 below +0; a NaN giving the other, of every payload
//! and sign, quiet or signaling; every two numbers as their total order gives
//! them; and every two values but two zeros or two NaNs as Rust's `f64::min`
//! and `f64::max` give them, bit for bit, so that taking `MinMax` in their
//! place changes nothing but the sign of a zero where +0 and −0 meet.

mod common;

use common::SplitMix64;
use keptone_math::MinMax;

/// Numbers at the edges of the comparisons: zeros, infinities, the least and
/// the greatest subnormal and normal magnitudes, and ordinary numbers, of
/// either sign.
const NUMBERS: [f64; 16] = [
    0.0,
    -0.0,
    f64::INFINITY,
    f64::NEG_INFINITY,
    5e-324,
    -5e-324,
    f64::MIN_POSITIVE,
    -f64::MIN_POSITIVE,
    f64::from_bits(0x000f_ffff_ffff_ffff),
    -f64::from_bits(0x000f_ffff_ffff_ffff),
    f64::MAX,
    f64::MIN,
    1.0,
    -1.0,
    0.5,
    -1.5,
];

/// NaNs: quiet and signaling, of either sign, with and without a payload.
const NANS: [u64; 6] = [
    0x7ff8_0000_0000_0000,
    0xfff8_0000_0000_0000,
    0x7ff8_0000_0000_0123,
    0x7ff0_0000_0000_0001,
    0xfff0_0000_0000_0001,
    0x7fff_ffff_ffff_ffff,
];

/// Pairs of every two of `NUMBERS` and of a NaN with each of them, both ways,
/// then 10⁶ of numbers over every binade, the second equal to the first, its
/// neighbour, its negation or drawn alike.
fn pairs() -> Vec<(f64, f64)> {
    let nans = NANS.map(f64::from_bits);
    let values: Vec<f64> = NUMBERS.iter().chain(&nans).copied().collect();
    let mut pairs: Vec<(f64, f64)> = values
        .iter()
        .flat_map(|&a| values.iter().map(move |&b| (a, b)))
        .collect();
    let mut random = SplitMix64(0x6d69_6e6d_6178);
    for _ in 0..1_000_000 {
        let a = random.binades(2046);
        let b = match random.below(4) {
            0 => a,
            1 => f64::from_bits(a.to_bits() ^ 1),
            2 => -a,
            _ => random.binades(2046),
        };
        pairs.push((a, b));
    }
    pairs
}

/// The bits of a value, in hexadecimal, for messages.
fn bits(x: f64) -> String {
    format!("{:016x}", x.to_bits())
}

#[test]
fn zeros_order_minus_below_plus() {
    for (a, b, least, greatest) in [
        (0.0_f64, 0.0, 0.0_f64, 0.0_f64),
        (0.0, -0.0, -0.0, 0.0),
        (-0.0, 0.0, -0.0, 0.0),
        (-0.0, -0.0, -0.0, -0.0),
    ] {
        assert_eq!(bits(a.at_most(b)), bits(least), "at_most({a:?}, {b:?})");
        assert_eq!(bits(a.at_least(b)), bits(greatest), "at_least({a:?}, {b:?})");
    }
}

#[test]
fn a_nan_gives_the_other() {
    for nan in NANS.map(f64::from_bits) {
        for x in NUMBERS {
            for (a, b) in [(nan, x), (x, nan)] {
                assert_eq!(bits(a.at_most(b)), bits(x), "at_most({}, {})", bits(a), bits(b));
                assert_eq!(bits(a.at_least(b)), bits(x), "at_least({}, {})", bits(a), bits(b));
            }
        }
        for other in NANS.map(f64::from_bits) {
            assert!(nan.at_most(other).is_nan(), "at_most({}, {})", bits(nan), bits(other));
            assert!(nan.at_least(other).is_nan(), "at_least({}, {})", bits(nan), bits(other));
        }
    }
}

#[test]
fn numbers_take_their_total_order() {
    let mut compared = 0_usize;
    for (a, b) in pairs() {
        if a.is_nan() || b.is_nan() {
            continue;
        }
        let order = a.total_cmp(&b);
        let least = if order.is_le() { a } else { b };
        let greatest = if order.is_ge() { a } else { b };
        assert_eq!(bits(a.at_most(b)), bits(least), "at_most({a:e}, {b:e})");
        assert_eq!(bits(a.at_least(b)), bits(greatest), "at_least({a:e}, {b:e})");
        compared += 1;
    }
    assert!(compared > 1_000_000, "{compared} pairs compared");
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test compares MinMax with Rust's own min and max"
)]
fn as_rust_but_where_zeros_or_nans_meet() {
    let mut compared = 0_usize;
    for (a, b) in pairs() {
        if (a == 0.0 && b == 0.0) || (a.is_nan() && b.is_nan()) {
            continue;
        }
        assert_eq!(bits(a.at_most(b)), bits(a.min(b)), "at_most({}, {})", bits(a), bits(b));
        assert_eq!(
            bits(a.at_least(b)),
            bits(a.max(b)),
            "at_least({}, {})",
            bits(a),
            bits(b)
        );
        compared += 1;
    }
    assert!(compared > 1_000_000, "{compared} pairs compared");
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The elementary functions against mpmath (`scripts/elementary_references.py`): each binary64
//! result is the binary64 nearest to the exact value, either of the two beside a midpoint where the
//! value lies within 2⁻⁹⁰ of one, and each double-double result lies within its documented bound of
//! the exact value; and their special points.

use mutos_math::dd::DoubleDouble;
use mutos_math::elementary::{
    cos_sin_2pi, cos_sin_2pi_dd, cos2pi, exp2, exp2_dd, exp2m1, exp2m1_dd, log2, log2_dd, log2p1, sin2pi,
};

/// u² = 2⁻¹⁰⁶.
const U2: f64 = f64::from_bits((1023 - 106) << 52);

/// One reference: the function's name, its argument, the exact value as a double-double, and
/// whether it lies near a midpoint.
struct Reference {
    name: &'static str,
    x: f64,
    value: DoubleDouble,
    near: bool,
}

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("a binary64 in hexadecimal"))
}

fn references() -> Vec<Reference> {
    include_str!("data/elementary.txt")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let words: Vec<&'static str> = line.split_whitespace().collect();
            Reference {
                name: words[0],
                x: bits(words[1]),
                value: DoubleDouble {
                    hi: bits(words[2]),
                    lo: bits(words[3]),
                },
                near: words[4] == "1",
            }
        })
        .collect()
}

/// Whether `got` is the binary64 that the reference's value rounds to, or, near a midpoint, the
/// one on the other side of it.
fn rounds(reference: &Reference, got: f64) -> bool {
    let want = reference.value.hi;
    if want.is_nan() {
        return got.is_nan();
    }
    if got.to_bits() == want.to_bits() {
        return true;
    }
    if !reference.near {
        return false;
    }
    let other = if reference.value.lo > 0.0 {
        want.next_up()
    } else {
        want.next_down()
    };
    got.to_bits() == other.to_bits()
}

#[test]
fn binary64_results_are_rounded_once() {
    let mut count = 0;
    for reference in references() {
        let got = match reference.name {
            "exp2" => exp2(reference.x),
            "exp2m1" => exp2m1(reference.x),
            "log2" => log2(reference.x),
            "log2p1" => log2p1(reference.x),
            "sin2pi" => sin2pi(reference.x),
            "cos2pi" => cos2pi(reference.x),
            // Those of signals alone, which tests/signals.rs has.
            "exp" | "db_to_gain" | "gain_to_db" | "tanpi" | "tanh" | "ln_cosh" => continue,
            name => panic!("an unknown function {name}"),
        };
        assert!(
            rounds(&reference, got),
            "{}({:e} = {:#x}) = {got:e} ({:#x}), want {:e} ({:#x})",
            reference.name,
            reference.x,
            reference.x.to_bits(),
            got.to_bits(),
            reference.value.hi,
            reference.value.hi.to_bits(),
        );
        count += 1;
    }
    assert!(count > 5000, "the references were read");
}

/// Whether a double-double lies within `bound`·u² of a reference's value, relatively, the
/// reference's own rounding of its second part, u²/2, added.
fn within(reference: &Reference, got: DoubleDouble, bound: f64) -> bool {
    let difference = got - reference.value;
    difference.hi.abs() <= (bound + 0.5) * U2 * reference.value.hi.abs()
}

#[test]
fn double_double_results_lie_within_their_bounds() {
    for reference in references() {
        let x = DoubleDouble::from_f64(reference.x);
        let value = reference.value.hi.abs();
        // Where both parts of the result are normal numbers, and for log₂ its argument's.
        let normal = (2.0_f64.powi(-969)..2.0_f64.powi(1023)).contains(&value);
        let (got, bound) = match reference.name {
            "exp2" if normal => (exp2_dd(x), 17.0),
            "exp2m1" if normal => (exp2m1_dd(x), 61.0),
            "log2" if reference.x >= f64::MIN_POSITIVE => (log2_dd(x), 39.0),
            "sin2pi" if normal => (cos_sin_2pi_dd(x).1, 51.0),
            "cos2pi" if normal => (cos_sin_2pi_dd(x).0, 71.0),
            _ => continue,
        };
        assert!(
            within(&reference, got, bound),
            "{}({:e}) = {:e} + {:e}, want {:e} + {:e}",
            reference.name,
            reference.x,
            got.hi,
            got.lo,
            reference.value.hi,
            reference.value.lo,
        );
    }
}

#[test]
fn special_points() {
    assert!(exp2(f64::NAN).is_nan() && exp2m1(f64::NAN).is_nan());
    assert!(log2(f64::NAN).is_nan() && log2p1(f64::NAN).is_nan());
    assert!(sin2pi(f64::NAN).is_nan() && cos2pi(f64::INFINITY).is_nan() && sin2pi(f64::NEG_INFINITY).is_nan());
    assert_eq!(exp2(f64::INFINITY), f64::INFINITY);
    assert_eq!(exp2(f64::NEG_INFINITY).to_bits(), 0);
    assert_eq!(exp2(1024.0), f64::INFINITY);
    assert_eq!(exp2(0.0), 1.0);
    assert_eq!(exp2(-0.0), 1.0);
    assert_eq!(exp2(-1074.0).to_bits(), 1);
    assert_eq!(exp2(-1075.0).to_bits(), 0, "2^-1075 ties to the even 0");
    assert_eq!(exp2m1(f64::NEG_INFINITY), -1.0);
    assert_eq!(exp2m1(f64::INFINITY), f64::INFINITY);
    assert_eq!(exp2m1(-0.0).to_bits(), 0, "a zero is +0");
    assert_eq!(exp2m1(1.0), 1.0);
    assert!(log2(-1.0).is_nan() && log2(f64::NEG_INFINITY).is_nan());
    assert_eq!(log2(0.0), f64::NEG_INFINITY);
    assert_eq!(log2(-0.0), f64::NEG_INFINITY);
    assert_eq!(log2(f64::INFINITY), f64::INFINITY);
    assert_eq!(log2(1.0).to_bits(), 0);
    assert_eq!(log2(f64::from_bits(1)), -1074.0);
    assert!(log2p1(-1.5).is_nan());
    assert_eq!(log2p1(-1.0), f64::NEG_INFINITY);
    assert_eq!(log2p1(f64::INFINITY), f64::INFINITY);
    assert_eq!(log2p1(-0.0).to_bits(), 0);
    assert_eq!(log2p1(1.0), 1.0);
    for x in [0.0, -0.0, 0.5, -0.5, 1.0, 2.0_f64.powi(53), 1e300] {
        assert_eq!(sin2pi(x).to_bits(), 0, "sin 2π·{x} is +0");
    }
    for (x, cosine) in [(0.25, 0.0_f64), (-0.25, 0.0), (0.5, -1.0), (0.0, 1.0), (1e300, 1.0)] {
        assert_eq!(cos2pi(x).to_bits(), cosine.to_bits(), "cos 2π·{x}");
    }
    assert_eq!(cos_sin_2pi(0.125).0, cos_sin_2pi(0.125).1, "cos π/4 = sin π/4");
}

/// An elementary function of binary64.
type Function = fn(f64) -> f64;

#[test]
fn functions_are_monotonic_across_their_seams() {
    // The forms change at ±1/2 (exp2m1), at √2 (log2's mantissa), at 2⁻⁹⁰⁰ and at each eighth.
    let seams: [(f64, Function); 8] = [
        (0.5, exp2m1),
        (-0.5, exp2m1),
        (2.0_f64.powi(-900), exp2m1),
        (core::f64::consts::SQRT_2, log2),
        (2.0_f64.powi(-900), log2p1),
        (-(2.0_f64.powi(-900)), log2p1),
        (0.125, sin2pi),
        (0.375, cos2pi),
    ];
    for (seam, function) in seams {
        let mut x = seam;
        for _ in 0..40 {
            x = x.next_down();
        }
        let increasing = function(seam.next_up()) >= function(seam.next_down());
        let mut last = function(x);
        for _ in 0..80 {
            x = x.next_up();
            let value = function(x);
            assert!(
                if increasing { value >= last } else { value <= last },
                "monotonic at {x:e} beside {seam:e}"
            );
            last = value;
        }
    }
}

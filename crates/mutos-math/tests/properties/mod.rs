// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the functions of signals keep at every argument, for the tests, which draw arguments, and for the fuzz target,
//! which is given any: each result lies within its function's bound of the exact value (docs/ALGORITHMS.md §2.9), one
//! number at a time and in slices of any length, at every level of instruction set that the processor has.
//!
//! The exact values come in double-double, through the functions for plans, within 2⁻⁸⁰ of themselves; the tests hold
//! them against the references of mpmath.

#![allow(dead_code, reason = "the fuzz target and each file of tests take what they need")]

use mutos_math::dd::{DoubleDouble, LN_2, LOG2_10, LOG2_E, PI, power_of_two};
use mutos_math::eft::two_sum;
use mutos_math::elementary::{cos_sin_2pi_dd, exp2_dd, exp2m1_dd, log2_dd};
use mutos_math::level::Level;
use mutos_math::slices;

/// A value times 2^lift, so that both of its parts are normal numbers though the value is not.
#[derive(Clone, Copy, Debug)]
pub struct Exact {
    pub value: DoubleDouble,
    pub lift: i32,
}

impl From<DoubleDouble> for Exact {
    fn from(value: DoubleDouble) -> Self {
        Self { value, lift: 0 }
    }
}

/// A function of signals: by itself, on slices, and exactly; and the most that a result errs by, in units in the last
/// place of the exact value, or of 2⁻¹⁰⁷⁴ where it is no normal number.
#[derive(Clone, Copy, Debug)]
pub struct Function {
    pub name: &'static str,
    pub one: fn(f64) -> f64,
    pub slice: fn(Level, &mut [f64]),
    pub exact: fn(f64) -> Exact,
    pub bound: f64,
    /// The bound where the exact value is below 2⁻⁹⁰⁰ in size, which leaves the second parts of double-doubles no room.
    pub bound_of_least: f64,
}

/// Every function of signals; the sine and the cosine together are two of them.
pub fn functions() -> [Function; 14] {
    let function = |name, one, slice, exact, bound, bound_of_least| Function {
        name,
        one,
        slice,
        exact,
        bound,
        bound_of_least,
    };
    [
        function("sin2pi", mutos_math::sin2pi, slices::sin2pi, sine, 0.503, 1.0),
        function("cos2pi", mutos_math::cos2pi, slices::cos2pi, cosine, 0.503, 1.0),
        function(
            "sine of both",
            |x| mutos_math::sin_cos_2pi(x).0,
            sines,
            sine,
            0.503,
            1.0,
        ),
        function(
            "cosine of both",
            |x| mutos_math::sin_cos_2pi(x).1,
            cosines,
            cosine,
            0.503,
            1.0,
        ),
        function("tanpi", mutos_math::tanpi, slices::tanpi, tangent, 0.506, 4.0),
        function("exp2", mutos_math::exp2, slices::exp2, power_of_2, 0.505, 0.505),
        function("exp", mutos_math::exp, slices::exp, power_of_e, 0.506, 0.506),
        function(
            "db_to_gain",
            mutos_math::db_to_gain,
            slices::db_to_gain,
            gain,
            0.507,
            0.507,
        ),
        function("exp2m1", mutos_math::exp2m1, slices::exp2m1, power_less_one, 0.504, 1.0),
        function("log2", mutos_math::log2, slices::log2, logarithm, 0.504, 0.504),
        function(
            "gain_to_db",
            mutos_math::gain_to_db,
            slices::gain_to_db,
            level,
            0.506,
            0.506,
        ),
        function(
            "log2p1",
            mutos_math::log2p1,
            slices::log2p1,
            logarithm_of_one_more,
            0.507,
            1.0,
        ),
        function("tanh", mutos_math::tanh, slices::tanh, hyperbolic_tangent, 0.504, 1.0),
        function("ln_cosh", mutos_math::ln_cosh, slices::ln_cosh, log_cosh, 0.504, 2.0),
    ]
}

/// The sines of a slice of phases, by the function of both.
fn sines(level: Level, values: &mut [f64]) {
    let turns = values.to_vec();
    slices::sin_cos_2pi(level, &turns, values, &mut vec![0.0; turns.len()]);
}

/// The cosines, likewise.
fn cosines(level: Level, values: &mut [f64]) {
    let turns = values.to_vec();
    slices::sin_cos_2pi(level, &turns, &mut vec![0.0; turns.len()], values);
}

impl Function {
    /// How far a result lies from the exact value at x, in units in the last place of this; 0 where the value is not
    /// finite and the result is the same.
    ///
    /// # Panics
    ///
    /// If the one is finite and the other is not, or they are infinite with different signs.
    pub fn error(&self, x: f64, exact: Exact, result: f64) -> f64 {
        let Exact { value, lift } = exact;
        let told = || {
            format!(
                "{}({x:e} = {:#018x}) = {result:e}, not {:e}",
                self.name,
                x.to_bits(),
                value.hi
            )
        };
        if value.hi.is_nan() {
            assert!(result.is_nan(), "{}", told());
            return 0.0;
        }
        if value.hi.is_infinite() {
            assert_eq!(result, value.hi, "{}", told());
            return 0.0;
        }
        // Beside 2¹⁰²⁴, a value may round to an infinity.
        if result.is_infinite() && value.hi.abs() > f64::MAX * (1.0 - f64::EPSILON) {
            return 0.0;
        }
        assert!(result.is_finite(), "{}", told());
        let result = of(result).scaled(lift).hi;
        of((result - value.hi) - value.lo).scaled(-last_place(value, lift)).hi
    }

    /// Holds a result to the function's bound, and tells how far it lies from the exact value.
    ///
    /// # Panics
    ///
    /// If it lies beyond the bound.
    pub fn check(&self, x: f64, exact: Exact, result: f64) -> f64 {
        let error = self.error(x, exact, result).abs();
        let least = exponent(exact.value.hi) - exact.lift < -900;
        let bound = if least { self.bound_of_least } else { self.bound };
        assert!(
            error <= bound,
            "{}({x:e} = {:#018x}) = {result:e} errs by {error} units in the last place, more than {bound}",
            self.name,
            x.to_bits()
        );
        error
    }
}

/// ⌊log₂ |x|⌋ of a normal number, and −1023 of 0 and the subnormal ones.
fn exponent(x: f64) -> i32 {
    i32::try_from(x.to_bits() >> 52 & 0x7FF).expect("an exponent of 11 bits") - 1023
}

/// The exponent of the unit in the last place of a value, at least −1074, and lift added to it as to the value's. Where
/// the first part is a power of 2 and the second takes the value below it, the unit is that below.
fn last_place(value: DoubleDouble, lift: i32) -> i32 {
    let below = value.hi.to_bits() << 12 == 0 && value.lo != 0.0 && (value.lo < 0.0) == (value.hi > 0.0);
    let last = exponent(value.hi) - i32::from(below) - lift - 52;
    last.max(-1074) + lift
}

/// The numbers of a slice, each by the function of one number and by that of slices at every level, held to the bound.
///
/// # Panics
///
/// If a result lies beyond the bound.
pub fn check_all(function: &Function, arguments: &[f64]) {
    let values: Vec<Exact> = arguments.iter().map(|&x| (function.exact)(x)).collect();
    for (&x, &exact) in arguments.iter().zip(&values) {
        function.check(x, exact, (function.one)(x));
    }
    for level in Level::available() {
        let mut results = arguments.to_vec();
        (function.slice)(level, &mut results);
        for ((&x, &exact), &result) in arguments.iter().zip(&values).zip(&results) {
            function.check(x, exact, result);
        }
    }
}

/// The property that the fuzz target holds: the first byte names a function, and each eight after it are the bits of an
/// argument, in one slice.
pub fn signals(bytes: &[u8]) {
    let Some((&first, rest)) = bytes.split_first() else {
        return;
    };
    let functions = functions();
    let function = &functions[usize::from(first) % functions.len()];
    let arguments: Vec<f64> = rest
        .as_chunks::<8>()
        .0
        .iter()
        .map(|eight| f64::from_le_bytes(*eight))
        .collect();
    check_all(function, &arguments);
}

/// 2⁻⁵⁰⁰, below which the first term of a function's series is all of it that counts, and that by which such an argument
/// is lifted.
const TINY: f64 = f64::from_bits((1023 - 500) << 52);
const LIFT: i32 = 540;

fn of(x: f64) -> DoubleDouble {
    DoubleDouble::from_f64(x)
}

/// A tiny argument times a rate, lifted.
fn first_term(x: f64, rate: DoubleDouble) -> Exact {
    Exact {
        value: rate.mul_f64(x * power_of_two(LIFT)),
        lift: LIFT,
    }
}

fn not_a_number() -> Exact {
    of(f64::NAN).into()
}

fn sine(x: f64) -> Exact {
    if !x.is_finite() {
        return not_a_number();
    }
    if x.abs() < TINY {
        return first_term(x, PI.scaled(1));
    }
    cos_sin_2pi_dd(of(x)).1.into()
}

fn cosine(x: f64) -> Exact {
    if !x.is_finite() {
        return not_a_number();
    }
    if x.abs() < TINY {
        return of(1.0).into();
    }
    cos_sin_2pi_dd(of(x)).0.into()
}

fn tangent(x: f64) -> Exact {
    if !x.is_finite() {
        return not_a_number();
    }
    if x.abs() < TINY {
        return first_term(x, PI);
    }
    // x less its nearest whole number is exact, and half of it too.
    let within = x - x.round_ties_even();
    let (cosine, sine) = cos_sin_2pi_dd(of(0.5 * within));
    if cosine.hi == 0.0 {
        return of(f64::INFINITY.copysign(within)).into();
    }
    (sine / cosine).into()
}

/// 2 to the power of a number of octaves, below −900 lifted.
fn power(octaves: DoubleDouble) -> Exact {
    if octaves.hi.is_nan() {
        return not_a_number();
    }
    // 2¹⁰²⁴ itself may come as the first part of a little less.
    if octaves.hi > 1024.0 || (octaves - of(1024.0)).hi >= 0.0 {
        return of(f64::INFINITY).into();
    }
    if octaves.hi < -1200.0 {
        return of(0.0).into();
    }
    let lift = if octaves.hi < -900.0 { 400 } else { 0 };
    Exact {
        value: exp2_dd(octaves + of(f64::from(lift))),
        lift,
    }
}

fn power_of_2(x: f64) -> Exact {
    power(of(x))
}

fn power_of_e(x: f64) -> Exact {
    power(LOG2_E.mul_f64(x.clamp(-1e5, 1e5)))
}

fn gain(x: f64) -> Exact {
    power(LOG2_10.div_f64(20.0).mul_f64(x.clamp(-1e5, 1e5)))
}

fn power_less_one(x: f64) -> Exact {
    if x.abs() < TINY {
        return first_term(x, LN_2);
    }
    if x.is_nan() || x >= 1024.0 {
        return power(of(x));
    }
    exp2m1_dd(of(x.max(-1000.0))).into()
}

fn logarithm(x: f64) -> Exact {
    if x.is_nan() || x < 0.0 {
        return not_a_number();
    }
    if x == 0.0 {
        return of(f64::NEG_INFINITY).into();
    }
    if x == f64::INFINITY {
        return of(x).into();
    }
    if x < f64::MIN_POSITIVE {
        return (log2_dd(of(x * power_of_two(100))) - of(100.0)).into();
    }
    log2_dd(of(x)).into()
}

fn level(x: f64) -> Exact {
    let logarithm = logarithm(x);
    if logarithm.value.hi.is_finite() {
        (logarithm.value * (of(20.0) / LOG2_10)).into()
    } else {
        logarithm
    }
}

fn logarithm_of_one_more(x: f64) -> Exact {
    if x.abs() < TINY {
        return first_term(x, LOG2_E);
    }
    if x.is_nan() || x <= -1.0 || x == f64::INFINITY {
        return logarithm(1.0 + x);
    }
    let (hi, lo) = two_sum(1.0, x);
    log2_dd(DoubleDouble { hi, lo }).into()
}

/// eᵃ − 1 for a from 0 to 700.
fn growth(a: f64) -> DoubleDouble {
    exp2m1_dd(LOG2_E.mul_f64(a))
}

fn hyperbolic_tangent(x: f64) -> Exact {
    if x.is_nan() {
        return not_a_number();
    }
    if x.abs() < TINY {
        return first_term(x, of(1.0));
    }
    let growth = growth(2.0 * x.abs().min(300.0));
    let value = growth / (growth + of(2.0));
    if x < 0.0 { -value } else { value }.into()
}

fn log_cosh(x: f64) -> Exact {
    let a = x.abs();
    if a.is_nan() || a.is_infinite() {
        return of(a).into();
    }
    if a < TINY {
        // a²/2, lifted twice.
        let lifted = of(a * power_of_two(LIFT));
        return Exact {
            value: (lifted * lifted).scaled(-1),
            lift: 2 * LIFT,
        };
    }
    if a < power_of_two(-14) {
        // a²/2 (1 − a²/6 + 2a⁴/45 − 17a⁶/1260 + ⋯), the next term below 2⁻¹¹⁸.
        let square = of(a) * of(a);
        let sum = of(-17.0).div_f64(1260.0) * square + of(2.0).div_f64(45.0);
        let sum = (sum * square - of(1.0).div_f64(6.0)) * square + of(1.0);
        return (square.scaled(-1) * sum).into();
    }
    if a > 300.0 {
        return (of(a) - LN_2).into();
    }
    let growth = growth(a);
    let more = growth * growth / (growth + of(1.0)).scaled(1);
    (log2_dd(of(1.0) + more) * LN_2).into()
}

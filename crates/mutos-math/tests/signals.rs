// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The functions of signals: each result against mpmath's (`scripts/elementary_references.py`) and against the functions
//! for plans at drawn arguments, within the bound that the analysis of its roundings gives (`scripts/math_bounds.py`);
//! the root mean square of the errors; the special arguments; and slices of every length.

mod properties;

use mutos_math::dd::DoubleDouble;
use mutos_math::level::Level;
use mutos_math::slices;
use properties::{Exact, Function, check_all, functions};

/// SplitMix64 (Steele, Lea and Flood, "Fast Splittable Pseudorandom Number Generators", OOPSLA 2014): the same numbers
/// from the same seed on every machine.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform on [0, 1).
    fn uniform(&mut self) -> f64 {
        f64::from_bits(0x3FF0_0000_0000_0000 | self.next() >> 12) - 1.0
    }
}

/// Where arguments are drawn from: evenly between two numbers, or by sizes, of either sign, evenly between two powers
/// of 2; and evenly where the function is a straight line but for what vanishes, so that all its results are rounded by
/// about the same part of a unit.
#[derive(Clone, Copy, Debug)]
enum Domain {
    Even(f64, f64),
    Sizes(f64, f64),
    Line(f64, f64),
}

impl Domain {
    fn draw(self, random: &mut Random) -> f64 {
        match self {
            Self::Even(low, high) | Self::Line(low, high) => low + (high - low) * random.uniform(),
            Self::Sizes(low, high) => {
                let size = mutos_math::elementary::exp2(low + (high - low) * random.uniform());
                let size = size * (1.0 + random.uniform() * 0.01);
                if random.next() & 1 == 0 { size } else { -size }
            }
        }
    }
}

/// The domains of a function: where its results lie near 0, whole and wide ones, and those at its ends.
fn domains(name: &str) -> Vec<Domain> {
    use Domain::{Even, Line, Sizes};
    match name {
        "exp2" => vec![
            Even(-1.0, 1.0),
            Even(-1080.0, 1024.0),
            Even(1021.0, 1024.0),
            Even(-1076.0, -1020.0),
        ],
        "exp" => vec![
            Even(-1.0, 1.0),
            Even(-745.0, 709.7),
            Even(706.0, 709.7),
            Even(-745.0, -707.0),
        ],
        "db_to_gain" => vec![
            Even(-120.0, 24.0),
            Even(-6470.0, 6165.0),
            Even(6140.0, 6165.0),
            Even(-6470.0, -6140.0),
        ],
        "exp2m1" => vec![
            Even(-0.02, 0.02),
            Even(-1.0, 1.0),
            Even(-60.0, 60.0),
            Even(51.0, 1024.0),
            Even(1021.0, 1024.0),
            Sizes(-80.0, 0.0),
        ],
        "log2" | "gain_to_db" => vec![
            Even(0.98, 1.02),
            Even(0.5, 2.0),
            Sizes(-1022.0, 1023.0),
            Sizes(-1074.0, -1020.0),
        ],
        "log2p1" => vec![
            Even(-0.02, 0.02),
            Even(-1.0, 1.0),
            Sizes(-80.0, 0.0),
            Sizes(0.0, 1023.0),
            // Where 1 is about the last place of x.
            Sizes(44.0, 64.0),
            Even(-1.0, -0.999),
        ],
        "tanh" => vec![Even(-1.0, 1.0), Even(-23.0, 23.0), Even(17.0, 20.0), Sizes(-80.0, 0.0)],
        "ln_cosh" => vec![
            Even(-1.0, 1.0),
            Even(-12.0, 12.0),
            Line(12.0, 40.0),
            Line(12.0, 1000.0),
            Sizes(-80.0, 0.0),
        ],
        _ => vec![
            Even(-0.5, 0.5),
            Even(0.24, 0.26),
            Even(0.49, 0.51),
            Even(-1000.0, 1000.0),
            Sizes(-80.0, 0.0),
            Sizes(0.0, 60.0),
        ],
    }
}

/// Runs `work` for every function, each on a thread.
fn for_each_function(work: impl Fn(&Function) + Sync) {
    let work = &work;
    std::thread::scope(|scope| {
        for function in functions() {
            scope.spawn(move || work(&function));
        }
    });
}

/// How many arguments are drawn from each domain.
const DRAWN: u32 = 1 << 18;

#[test]
fn errors_lie_within_the_bounds_and_are_as_those_of_one_rounding() {
    for_each_function(|function| {
        for (index, domain) in (0..).zip(domains(function.name)) {
            let mut random = Random(0x5EED + index);
            let arguments: Vec<f64> = (0..DRAWN).map(|_| domain.draw(&mut random)).collect();
            let values: Vec<Exact> = arguments.iter().map(|&x| (function.exact)(x)).collect();
            // One by one, and in slices at every level.
            let mut forms = vec![arguments.iter().map(|&x| (function.one)(x)).collect::<Vec<f64>>()];
            for level in Level::available() {
                let mut results = arguments.clone();
                (function.slice)(level, &mut results);
                forms.push(results);
            }
            for results in forms {
                let square: f64 = arguments
                    .iter()
                    .zip(&values)
                    .zip(&results)
                    .map(|((&x, &exact), &result)| function.check(x, exact, result).powi(2))
                    .sum();
                // 1/√12 of a unit, if the roundings fall evenly. So many draws bring it within 0.1 % of that at one
                // standard deviation, 4/5 its square's variance over their number and half of that.
                let mean = (square / f64::from(DRAWN)).sqrt();
                assert!(
                    mean < 0.2887 * 1.01 || matches!(domain, Domain::Line(..)),
                    "{} on {domain:?}: {mean}",
                    function.name
                );
            }
        }
    });
}

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("a binary64 in hexadecimal"))
}

#[test]
fn results_lie_within_the_bounds_of_mpmath() {
    let functions = functions();
    let mut counts = [0_u32; 14];
    for line in include_str!("data/elementary.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (x, value) = (
            bits(words[1]),
            DoubleDouble {
                hi: bits(words[2]),
                lo: bits(words[3]),
            },
        );
        for (function, count) in functions.iter().zip(&mut counts) {
            let same = match function.name {
                "sine of both" => "sin2pi",
                "cosine of both" => "cos2pi",
                name => name,
            };
            if words[0] != same {
                continue;
            }
            *count += 1;
            // The exact values that the other tests take: within 2⁻⁸⁰ of mpmath's, where this has room for its parts.
            let exact = (function.exact)(x);
            if exact.lift == 0 && value.hi.abs() > 1e-270 && value.hi.is_finite() {
                let difference = ((exact.value.hi - value.hi) + (exact.value.lo - value.lo)).abs();
                assert!(
                    difference <= value.hi.abs() * 2.0_f64.powi(-80),
                    "{}({x:e}) in double-double: {exact:?}, not {value:?}",
                    function.name
                );
            }
            let mut results = vec![(function.one)(x)];
            for level in Level::available() {
                // By the kernels, and what is left of a slice after whole vectors.
                let mut slice = [x; 9];
                (function.slice)(level, &mut slice);
                results.extend([slice[0], slice[8]]);
            }
            for result in results {
                function.check(x, exact, result);
                // And of mpmath's own number, to which the check above holds only through ours.
                let unit = value.hi.abs().max(f64::MIN_POSITIVE) * f64::EPSILON;
                if value.hi.is_finite() {
                    let difference = ((result - value.hi) - value.lo).abs();
                    assert!(
                        difference <= function.bound.max(function.bound_of_least) * unit,
                        "{}({x:e}) = {result:e}, not {:e}",
                        function.name,
                        value.hi
                    );
                }
            }
        }
    }
    assert!(
        counts.iter().all(|&count| count > 500),
        "the references were read: {counts:?}"
    );
}

/// The result of a function at an argument, by itself and in a slice, exactly; NaN stands for any NaN, and 0 for ±0.
#[expect(clippy::float_cmp, reason = "these results are exact")]
fn is(name: &str, x: f64, exact: f64) {
    let functions = functions();
    let function = functions
        .iter()
        .find(|function| function.name == name)
        .expect("a function");
    let mut results = vec![(function.one)(x)];
    for level in Level::available() {
        for place in [1, 8] {
            let mut slice = [0.25; 9];
            slice[place] = x;
            (function.slice)(level, &mut slice);
            results.push(slice[place]);
        }
    }
    for result in results {
        assert!(
            result == exact || result.is_nan() && exact.is_nan(),
            "{name}({x:e}) = {result:e}"
        );
    }
}

/// At the ends of the intervals that have a row each, and next to them: 16 in each octave of |x| for ln cosh x, and of
/// |x| + 1/4 for tanh x.
#[test]
fn hyperbolic_functions_across_their_rows() {
    let ends = (0x3F90_u64..0x4050).map(|upper| f64::from_bits(upper << 48));
    let beside = |x: f64| [x.next_down(), x, x.next_up(), -x];
    for function in functions() {
        let shift = match function.name {
            "tanh" => 0.25,
            "ln_cosh" => 0.0,
            _ => continue,
        };
        let arguments: Vec<f64> = ends.clone().flat_map(|end| beside(end - shift)).collect();
        check_all(&function, &arguments);
    }
}

#[test]
fn special_arguments() {
    let infinity = f64::INFINITY;
    for function in functions() {
        is(function.name, f64::NAN, f64::NAN);
    }
    for name in ["sin2pi", "cos2pi", "sine of both", "cosine of both", "tanpi"] {
        is(name, infinity, f64::NAN);
        is(name, -infinity, f64::NAN);
    }
    // The quarters of a turn, exactly, as far as binary64 has them, and the largest numbers, which are whole.
    for whole in [0.0, -0.0, 1.0, -1.0, 3.0, 1e6, -(2.0_f64.powi(40)), 2.0_f64.powi(50)] {
        for (part, sine, cosine) in [(0.0, 0.0, 1.0), (0.25, 1.0, 0.0), (0.5, 0.0, -1.0), (0.75, -1.0, 0.0)] {
            for name in ["sin2pi", "sine of both"] {
                is(name, whole + part, sine);
            }
            for name in ["cos2pi", "cosine of both"] {
                is(name, whole + part, cosine);
            }
        }
        is("tanpi", whole, 0.0);
    }
    for whole in [2.0_f64.powi(53), -1e300, f64::MAX] {
        is("sin2pi", whole, 0.0);
        is("cos2pi", whole, 1.0);
        is("tanpi", whole, 0.0);
    }
    // The poles of the tangent, up to where the whole turns are taken away first and beyond.
    for even in [
        0.0,
        2.0,
        -2.0,
        1e6,
        2.0_f64.powi(40) - 2.0,
        2.0_f64.powi(40),
        -(2.0_f64.powi(41)),
        2.0_f64.powi(50),
    ] {
        is("tanpi", even + 0.5, infinity);
        is("tanpi", even + 1.5, -infinity);
    }
    is("tanpi", 0.25, 1.0);
    for (name, end) in [
        ("exp2", 1024.0),
        ("exp", 709.79),
        ("db_to_gain", 6165.1),
        ("exp2m1", 1024.0),
    ] {
        for x in [end, 1e10, f64::MAX, infinity] {
            is(name, x, infinity);
        }
    }
    for (name, end) in [("exp2", -1075.0), ("exp", -745.14), ("db_to_gain", -6472.3)] {
        for x in [end, -1e10, f64::MIN, -infinity] {
            is(name, x, 0.0);
        }
        is(name, 0.0, 1.0);
        is(name, -0.0, 1.0);
    }
    for x in [-54.0, -1e10, f64::MIN, -infinity] {
        is("exp2m1", x, -1.0);
    }
    for name in ["exp2m1", "log2p1", "tanh", "ln_cosh"] {
        is(name, 0.0, 0.0);
        is(name, -0.0, 0.0);
    }
    for k in -1074..=1023 {
        let power = mutos_math::elementary::exp2(f64::from(k));
        is("exp2", f64::from(k), power);
        is("log2", power, f64::from(k));
    }
    for name in ["log2", "gain_to_db"] {
        is(name, 0.0, -infinity);
        is(name, -0.0, -infinity);
        is(name, 1.0, 0.0);
        is(name, infinity, infinity);
        for x in [-f64::from_bits(1), -1.0, f64::MIN, -infinity] {
            is(name, x, f64::NAN);
        }
    }
    is("gain_to_db", 10.0, 20.0);
    is("db_to_gain", 20.0, 10.0);
    is("log2p1", -1.0, -infinity);
    is("log2p1", 1.0, 1.0);
    is("log2p1", infinity, infinity);
    for x in [(-1.0_f64).next_down(), -2.0, f64::MIN, -infinity] {
        is("log2p1", x, f64::NAN);
    }
    is("tanh", infinity, 1.0);
    is("tanh", -infinity, -1.0);
    is("tanh", f64::MAX, 1.0);
    is("ln_cosh", infinity, infinity);
    is("ln_cosh", -infinity, infinity);
    is("ln_cosh", f64::MIN, f64::MAX);
}

#[test]
fn slices_of_every_length_hold_special_numbers_beside_others() {
    for_each_function(|function| {
        let mut random = Random(77);
        for length in 0..=140 {
            let arguments: Vec<f64> = (0..length)
                .map(|_| match random.next() % 64 {
                    7 => f64::MAX,
                    0 => f64::NAN,
                    1 => f64::INFINITY,
                    2 => f64::NEG_INFINITY,
                    3 => 0.0,
                    4 => -0.0,
                    5 => f64::from_bits(random.next()),
                    6 => f64::from_bits(random.next() >> 12),
                    _ => 3.0 * random.uniform() - 1.0,
                })
                .collect();
            check_all(function, &arguments);
        }
    });
}

#[test]
#[should_panic(expected = "as many sines and cosines as phases")]
fn fewer_sines_than_phases_are_refused() {
    slices::sin_cos_2pi(Level::best(), &[0.0; 3], &mut [0.0; 2], &mut [0.0; 3]);
}

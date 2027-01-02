// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Power series with their bounds (docs/MATH.md §12.10, §16): functions drawn by nesting sums,
//! products, powers of 2, logarithms, sines and integrals of lines, exponentials and sines, against
//! the same functions computed at each point, within the bound that each comes with and its
//! rounding; the bounds small where the functions are tame, and never finite and wrong where
//! they are not; and the sizes on wider discs against values on them.

mod common;

use std::f64::consts::TAU;

use common::SplitMix64;
use keptone_math::series::{ORDER, Series, horner};
use keptone_math::{MinMax, exp2, log2, log2p1, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// A function computed at a point, beside the series that stands for it: its value, and a size by
/// which its own roundings and the series' are measured.
type Direct = Box<dyn Fn(f64) -> (f64, f64)>;

/// A drawn function and its series, none where a logarithm has none.
fn drawn(random: &mut SplitMix64, depth: u32, wildness: f64) -> Option<(Series, Direct)> {
    let mut number = |scale: f64| scale * 2.0_f64.mul_add(random.unit(), -1.0);
    if depth == 0 {
        let [a, b, turns, step] = [number(2.0), number(wildness), number(3.0), number(0.3 * wildness)];
        return Some(match random.below(4) {
            0 => (
                Series::line(a, b),
                Box::new(move |s| (b.mul_add(s, a), a.abs() + b.abs())),
            ),
            1 => (
                Series::power(a, b),
                Box::new(move |s| {
                    let value = a * exp2(b * s);
                    (value, value.abs() * (1.0 + b.abs()))
                }),
            ),
            2 => (
                Series::line(turns, step).waves().0,
                Box::new(move |s| (sin2pi(step.mul_add(s, turns)), 1.0 + TAU * (turns.abs() + step.abs()))),
            ),
            _ => (
                Series::line(turns, step).waves().1,
                Box::new(move |s| {
                    (
                        sin2pi(step.mul_add(s, turns + 0.25)),
                        1.0 + TAU * (turns.abs() + step.abs()),
                    )
                }),
            ),
        });
    }
    let (kind, quarter) = (random.below(6), 0.25 * f64::from(random.below(2) == 0));
    let (one, first) = drawn(random, depth - 1, wildness)?;
    Some(match kind {
        0 => {
            let (two, second) = drawn(random, depth - 1, wildness)?;
            (
                one.plus(&two),
                Box::new(move |s| {
                    let ((a, size), (b, more)) = (first(s), second(s));
                    (a + b, size + more)
                }),
            )
        }
        1 => {
            let (two, second) = drawn(random, depth - 1, wildness)?;
            let (large, small) = (one.largest(1.0), two.largest(1.0));
            (
                one.times(&two),
                Box::new(move |s| {
                    let ((a, size), (b, more)) = (first(s), second(s));
                    (a * b, 4.0 * large * small + size * small + more * large)
                }),
            )
        }
        2 => {
            let largest = exp2(one.largest(1.0));
            (
                one.exp2(),
                Box::new(move |s| {
                    let (a, size) = first(s);
                    (exp2(a), largest * (8.0 + 2.0 * size))
                }),
            )
        }
        3 => {
            // Something above 0: 1 and more beside a function no larger than a third.
            let share = 0.3 / one.largest(1.0).at_least(1e-3);
            let raised = one.scaled(share).raised(1.0);
            (
                raised.log2()?,
                Box::new(move |s| {
                    let (a, size) = first(s);
                    (log2(share.mul_add(a, 1.0)), 16.0 + 4.0 * share * size)
                }),
            )
        }
        4 => {
            // Its sine, or its cosine.
            let waves = one.waves();
            (
                if quarter == 0.0 { waves.0 } else { waves.1 },
                Box::new(move |s| {
                    let (a, size) = first(s);
                    (sin2pi(a + quarter), 8.0 + 2.0 * TAU * size)
                }),
            )
        }
        _ => (
            one.scaled(-0.75).raised(0.5),
            Box::new(move |s| {
                let (a, size) = first(s);
                ((-0.75_f64).mul_add(a, 0.5), size + 1.0)
            }),
        ),
    })
}

#[test]
fn a_series_lies_within_its_bound_of_its_function() {
    let mut random = SplitMix64(0x7365_7269_6573);
    let (mut seen, mut tame, mut wild, mut endless) = (0, 0, 0, 0);
    let mut worst = 0.0_f64;
    for case in 0..12_000 {
        let wildness = [0.01, 0.3, 1.5, 6.0][case % 4];
        let depth = u32::try_from(case % 5).expect("a small depth");
        let Some((series, function)) = drawn(&mut random, depth, wildness) else {
            continue;
        };
        if !series.rest().is_finite() || !series.largest(1.0).is_finite() {
            endless += 1;
            continue;
        }
        seen += 1;
        assert!(series.terms().len() <= ORDER + 1);
        let size = series.largest(1.0);
        if series.rest() <= 1e-15 * size {
            tame += 1;
        } else {
            wild += 1;
        }
        for _ in 0..8 {
            let s = 2.0_f64.mul_add(random.unit(), -1.0);
            let (value, rounding) = function(s);
            let error = (series.at(s) - value).abs();
            let bound = series.rest() + 6.0 * U * (rounding + 8.0 * size);
            if !bound.is_finite() {
                continue;
            }
            assert!(
                error <= bound,
                "case {case} at {s}: {} for {value}, off by {error} beyond {bound}, its rest {}",
                series.at(s),
                series.rest()
            );
            worst = worst.at_least(error / bound);
        }
    }
    println!(
        "{seen} series, {tame} with a rest below 1e-15 of their size, {wild} above, {endless} without a bound; worst {worst:.3}"
    );
    assert!(tame > 6000 && wild > 300 && endless > 100);
}

/// A tame function's rest lies below the rounding of binary64: what a law of a voice is over 16
/// samples, an exponential of a line and a sine of a slow LFO in an exponent among them.
#[test]
fn the_laws_of_a_voice_leave_out_less_than_a_rounding() {
    let (sine, _) = Series::line(0.2, 0.017).waves();
    let kept = sine.scaled(0.45).raised(0.55);
    let logarithm = kept.log2().expect("a logarithm");
    let gain = logarithm.scaled(0.7).plus(&Series::line(-1.5, 0.02)).exp2();
    let pitch = sine.scaled(0.9).plus(&Series::line(0.1, 0.05)).exp2();
    let turns = pitch.scaled(0.4).integral();
    for (name, series) in [
        ("kept", kept),
        ("its logarithm", logarithm),
        ("gain", gain),
        ("pitch", pitch),
        ("turns", turns),
    ] {
        println!(
            "{name}: {} terms, a rest of {:.1e}",
            series.terms().len(),
            series.rest()
        );
        assert!(
            series.rest() < 0.1 * U * series.largest(1.0).at_least(1.0),
            "{name}: {}",
            series.rest()
        );
        assert!(series.terms().len() <= 16);
    }
}

/// What a series leaves out falls with how far its function moves over the stretch, by w in its
/// exponent, its turns or its operand. Terms that go into the rest lie below 2⁻⁶⁴ and, from the
/// second power on, below (2πw)²: no more than 2⁻³¹ · 2πw, and those after them add no more than
/// they do; and what goes there beside lies below 25 · 2⁻⁶⁴w: below 2⁻²⁸w together. Below 2⁻⁶⁰ the
/// first power goes there too, with twice 2πw at the most. So a law of which such a function is a
/// part finds a stretch on which that leaves out as little of the whole as the law asks for.
#[test]
fn a_function_that_hardly_moves_leaves_hardly_anything_out() {
    for halvings in 4..=1000 {
        let way = f64::from_bits((1023 - halvings) << 52);
        let most = if halvings <= 60 {
            way / 268_435_456.0
        } else {
            13.0 * way
        };
        for sign in [1.0, -1.0] {
            let logarithm = Series::line(1.0, sign * way).log2().expect("a logarithm");
            let (sine, cosine) = Series::line(0.1, sign * way).waves();
            for (name, series) in [
                ("2 to it", Series::line(1.0, sign * way).exp2()),
                ("a power of 2", Series::power(1.0, sign * way)),
                ("its logarithm", logarithm),
                ("its sine", sine),
                ("its cosine", cosine),
            ] {
                assert!(
                    series.rest() <= most,
                    "{name} over 2^-{halvings}: {:e} of {most:e}",
                    series.rest()
                );
            }
        }
    }
}

/// What moves by its cube alone has terms of 0 before others that are not, which its functions keep.
#[test]
fn a_function_that_moves_by_its_cube_alone_keeps_what_comes_after() {
    let line = Series::line(0.0, 1.0);
    for way in [0.005, 1e-4] {
        let cube = line.times(&line).times(&line).scaled(way);
        let logarithm = cube.raised(1.0).log2().expect("a logarithm");
        let (sine, cosine) = cube.raised(0.1).waves();
        for s in [-1.0_f64, -0.6, 0.35, 0.9, 1.0] {
            let x = way * s * s * s;
            for (name, series, exact) in [
                ("2 to it", cube.exp2(), exp2(x)),
                ("its logarithm", logarithm, log2p1(x)),
                ("its sine", sine, sin2pi(0.1 + x)),
                ("its cosine", cosine, sin2pi(0.35 + x)),
            ] {
                let error = (series.at(s) - exact).abs();
                assert!(
                    error <= series.rest() + 1e-15 && series.rest() < 1e-6,
                    "{name} over {way} at {s}: {error:e} of {:e}",
                    series.rest()
                );
            }
        }
    }
}

#[test]
fn an_integral_is_its_function_s() {
    let mut random = SplitMix64(0x696e_7465);
    for _ in 0..500 {
        let (turns, step) = (random.unit(), random.unit());
        let (sine, cosine) = Series::line(turns, step).waves();
        let integral = cosine.integral();
        let s = 2.0_f64.mul_add(random.unit(), -1.0);
        let exact = (sin2pi(step.mul_add(s, turns)) - sin2pi(turns)) / (TAU * step);
        let error = (integral.at(s) - exact).abs();
        assert!(
            error <= integral.rest() + 8.0 * U * (1.0 + 1.0 / (TAU * step)),
            "{turns}, {step} at {s}: {error}"
        );
        assert_eq!(integral.middle(), 0.0);
        assert!((sine.at(0.0) - sin2pi(turns)).abs() <= U);
    }
}

/// Sums, differences and multiples of series are those of their terms, with what either leaves out, and have nothing
/// after their last term; and a factor that is no finite number leaves nothing that a bound tells of.
#[test]
fn sums_and_multiples_are_those_of_the_terms() {
    let mut random = SplitMix64(0x7375_6d73);
    let term = |series: &Series, k: usize| series.terms().get(k).copied().unwrap_or(0.0);
    let full = Series::power(1.0, 8.0);
    assert_eq!(full.terms().len(), ORDER + 1);
    for _ in 0..300 {
        let (long, _) = Series::line(random.unit(), 0.3_f64.mul_add(random.unit(), 0.1)).waves();
        let short = Series::power(random.unit() + 0.1, 0.01_f64.mul_add(random.unit(), 0.01));
        let by = 4.0_f64.mul_add(random.unit(), -2.0);
        assert!(long.terms().len() > short.terms().len() && long.rest() > 0.0 && short.rest() > 0.0);
        for (one, other) in [(&long, &short), (&short, &long)] {
            let (sum, difference) = (one.plus(other), one.less(other));
            let (raised, scaled) = (one.raised(by), one.scaled(by));
            for k in 0..=ORDER {
                assert_eq!(term(&sum, k), term(one, k) + term(other, k));
                assert_eq!(term(&difference, k), term(one, k) - term(other, k));
                assert_eq!(term(&raised, k), term(one, k) + if k == 0 { by } else { 0.0 });
                assert_eq!(term(&scaled, k), by * term(one, k));
            }
            let count = one.terms().len();
            assert_eq!(
                [&sum, &difference].map(|series| series.terms().len()),
                [long.terms().len(); 2]
            );
            assert_eq!([&raised, &scaled].map(|series| series.terms().len()), [count; 2]);
            assert_eq!([sum.rest(), difference.rest()], [one.rest() + other.rest(); 2]);
            assert_eq!([raised.rest(), scaled.rest()], [one.rest(), by.abs() * one.rest()]);
            // Beside one that has them all a term after the last would show.
            for series in [&raised, &scaled] {
                let beside = series.plus(&full);
                assert_eq!(beside.terms()[count..], full.terms()[count..]);
            }
        }
    }
    let beyond = Series::line(1e300, 1e300).scaled(1e300);
    assert_eq!(beyond.largest(1.0), f64::INFINITY);
    assert_eq!(beyond.scaled(0.0), Series::ZERO);
    for by in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let nothing = Series::line(1.0, 1.0).scaled(by);
        assert_eq!((nothing.rest(), nothing.holds()), (f64::INFINITY, true), "{by}");
        assert_eq!(nothing.plus(&full).terms()[1..], full.terms()[1..], "{by}");
    }
}

/// What bends has three terms, a line two and a number one.
#[test]
fn a_bend_has_as_many_terms_as_it_needs() {
    assert_eq!(Series::bent([2.0, 0.0, 0.0]), Series::still(2.0));
    assert_eq!(Series::bent([2.0, -1.0, 0.0]), Series::line(2.0, -1.0));
    for terms in [[2.0, -1.0, 0.5], [0.0, 0.0, 0.5]] {
        let bent = Series::bent(terms);
        assert_eq!((bent.terms(), bent.rest(), bent.holds()), (&terms[..], 0.0, false));
    }
}

/// The values at several places side by side as at each of them; and the sizes: no larger than `largest` on a disc, and the
/// steepest course no smaller than a difference's.
#[test]
fn sizes_hold_on_discs() {
    let mut random = SplitMix64(0x7369_7a65);
    for _ in 0..300 {
        let (sine, cosine) = Series::line(random.unit(), 0.4 * random.unit()).waves();
        let series = sine.times(&Series::power(1.0, random.unit())).plus(&cosine);
        let places: [f64; 8] = std::array::from_fn(|_| 2.0_f64.mul_add(random.unit(), -1.0));
        for (s, value) in places.iter().zip(horner(series.terms(), &places)) {
            assert!((value - series.at(*s)).abs() <= 4.0 * U * series.largest(1.0));
        }
        for radius in [0.25, 1.0, 2.0] {
            let turns = random.unit();
            // The value at a complex point, by its real and its imaginary part.
            let (x, y) = (radius * sin2pi(turns + 0.25), radius * sin2pi(turns));
            let (mut real, mut imaginary) = (0.0_f64, 0.0_f64);
            for term in series.terms().iter().rev() {
                (real, imaginary) = (real * x - imaginary * y + term, real * y + imaginary * x);
            }
            let magnitude = real.hypot(imaginary);
            assert!(
                magnitude <= series.largest(radius) * (1.0 + 8.0 * U),
                "{radius}: {magnitude}"
            );
            // The imaginary part is no larger than the height times the steepest course.
            assert!(imaginary.abs() <= y.abs() * series.steepest(radius) * (1.0 + 8.0 * U) + 1e-300);
        }
    }
}

#[test]
fn what_has_no_series_says_so() {
    assert_eq!(Series::still(0.0).log2(), None);
    assert_eq!(Series::still(-1.0).log2(), None);
    assert_eq!(Series::still(f64::NAN).log2(), None);
    // One that may reach 0 has none, and one that comes near it has no bound.
    assert_eq!(Series::line(1.0, 0.6).log2(), None);
    let near = Series::line(1.0, 0.4).log2().expect("a logarithm");
    assert!(near.rest() > 1e-14, "{}", near.rest());
    // What turns too fast to be told apart from its terms.
    assert!(Series::line(0.0, 4.0).waves().0.rest() > 1.0);
    assert!(!Series::line(0.0, 40.0).waves().1.rest().is_finite());
    assert!(!Series::power(1.0, 40.0).rest().is_finite());
    assert!(Series::line(0.0, 40.0).exp2().rest() > 1.0);
    // Numbers stay numbers, as large as they are on either side of 0.
    for value in [-2.5, 0.0, 2.5] {
        let number = Series::still(value);
        assert_eq!((number.largest(0.5), number.largest(2.0)), (value.abs(), value.abs()));
    }
    assert!(Series::still(3.0).exp2().holds() && Series::still(8.0).log2() == Some(Series::still(3.0)));
    assert!(Series::power(2.0, 0.0).holds() && Series::line(0.1, 0.0).waves().1.holds());
    assert_eq!(Series::line(1.0, 0.5).times(&Series::ZERO), Series::ZERO);
    // What nothing is known of but its terms stays so in a product, even with what is 0 in the
    // middle and has no rest.
    let steep = Series::line(0.0, 2000.0).exp2();
    assert_eq!(steep.rest(), f64::INFINITY);
    for other in [Series::line(0.0, 1.0), Series::line(1.0, 1.0)] {
        assert_eq!(other.times(&steep).rest(), f64::INFINITY);
        assert_eq!(steep.times(&other).rest(), f64::INFINITY);
    }
}

/// How far a series has gone since −1 rounds by how far that is: it takes nothing from the size of
/// what it starts at, and has twice what the series leaves out, at the place and at −1.
#[test]
fn what_a_series_has_moved_by_is_told_beside_any_size() {
    let mut random = SplitMix64(0x6d6f_7665);
    for case in 0..500 {
        let (sine, cosine) = Series::line(random.unit(), 0.5 * random.unit()).waves();
        let series = sine.times(&Series::line(random.unit(), random.unit())).plus(&cosine);
        let moved = series.since_start();
        assert_eq!(
            (moved.at(-1.0), moved.rest()),
            (0.0, 2.0 * series.rest()),
            "case {case}"
        );
        assert_eq!(series.raised(1e9).since_start(), moved, "case {case}");
        for s in [-0.75, -0.1, 0.4, 1.0] {
            let expected = series.at(s) - series.at(-1.0);
            let bound = 16.0 * U * series.largest(1.0);
            assert!((moved.at(s) - expected).abs() <= bound, "case {case} at {s}");
        }
    }
    assert_eq!(Series::still(7.0).since_start(), Series::ZERO);
}

/// Where a series first lies outside of a cell between two numbers, from a place on: it stays
/// inside up to there, and it is outside right after, or it touches the end there.
fn assert_leaves(series: &Series, low: f64, high: f64, from: f64, expected: Option<f64>) {
    let found = series.leaves(low, high, from);
    let size = series.largest(1.0).at_least(high.abs()).at_least(low.abs());
    let until = found.unwrap_or(1.0);
    for step in 0..=400 {
        let s = (until - from).mul_add(f64::from(step) / 400.0, from);
        let value = series.at(s);
        assert!(
            low - 16.0 * U * size <= value && value <= high + 16.0 * U * size,
            "outside of [{low}, {high}] at {s} by {value}, before {found:?}"
        );
    }
    match (found, expected) {
        (None, None) => {}
        (Some(place), Some(expected)) => assert!(
            place <= expected + 1e-15 && expected - place <= 4e-8,
            "{place:e} for {expected:e}"
        ),
        _ => panic!("{found:?} for {expected:?}"),
    }
}

/// The first place at which a series leaves a cell, where it crosses an end, where it only
/// touches one, where it turns back before it, where it lies at one from the start, and where a
/// crossing hides behind a longer way in the other direction.
#[test]
fn a_series_leaves_its_cell_where_it_first_meets_an_end() {
    let line = |value: f64, slope: f64| Series::line(value, slope);
    // A line up and one down, and one that does not get there.
    assert_leaves(&line(0.0, 0.5), -1.0, 0.25, -1.0, Some(0.5));
    assert_leaves(&line(0.0, -0.5), -0.25, 1.0, -1.0, Some(0.5));
    assert_leaves(&line(0.0, 0.5), -1.0, 0.6, -1.0, None);
    // From a place past an earlier crossing on.
    let wave = Series::line(0.0, 0.45).waves().0;
    let crossing = 1.0 / 12.0 / 0.45;
    assert_leaves(&wave, -1.5, 0.5, 0.0, Some(crossing));
    // A parabola 1 − s² that touches 1 in its middle, one that stops short of it by a millionth
    // of a millionth, and one that passes it by as much.
    let bowl = |top: f64| line(0.0, 1.0).times(&line(0.0, -1.0)).raised(top);
    assert_leaves(&bowl(1.0), -1.0, 1.0, -1.0, Some(0.0));
    assert_leaves(&bowl(1.0 - 1e-12), -1.0, 1.0, -1.0, None);
    assert_leaves(&bowl(1.0 + 1e-12), -1.0, 1.0, -1.0, Some(-1e-6));
    // At an end from the start: moving inward it stays, up to the other end, and moving outward
    // it is out at once; and standing still there.
    assert_leaves(&line(0.5, -0.5), -1.0, 1.0, -1.0, None);
    assert_leaves(&line(0.5, -0.5), 0.25, 1.0, -1.0, Some(0.5));
    assert_leaves(&line(0.5, 0.5), -1.0, 0.0, -1.0, Some(-1.0));
    assert_leaves(&Series::still(0.25), -1.0, 0.25, -1.0, None);
    assert_leaves(&Series::still(0.0), -1.0, 1.0, -1.0, None);
    // So does the sum of a line up and one down as fast, which has a slope of 0, at either end.
    let level = line(0.25, 0.5).plus(&line(0.0, -0.5));
    assert_eq!(level.terms(), [0.25, 0.0]);
    assert_leaves(&level, -1.0, 0.25, -1.0, None);
    assert_leaves(&level, 0.25, 1.0, -1.0, None);
}

/// A line that has come to an end of its cell, as its values are rounded, or past it leaves at the
/// place asked from, and not at one a rounding further on, at which a stretch that starts there
/// would end again and again.
#[test]
fn a_line_at_an_end_leaves_at_the_place_asked_from() {
    let mut random = SplitMix64(0x6174_656e);
    for case in 0..10_000 {
        let line = Series::line(8.0f64.mul_add(random.unit(), -4.0), 4.0f64.mul_add(random.unit(), -2.0));
        let from = 2.0f64.mul_add(random.unit(), -1.0);
        let end = line.at(from);
        // How far past the end it lies: not at all, and by a part of a millionth.
        for past in [0.0, 1e-6 * random.unit()] {
            let (low, high) = if line.terms()[1] > 0.0 {
                (end - 9.0, end - past)
            } else {
                (end + past, end + 9.0)
            };
            assert_eq!(
                line.leaves(low, high, from),
                Some(from),
                "case {case}: {line:?} from {from}"
            );
        }
    }
}

/// Series drawn at random against cells drawn about them: no place before the one found lies
/// outside, and right behind it one does, or the series touches the end there; and the slope at
/// a place is that of the values on either side of it.
#[test]
fn drawn_series_leave_their_cells_where_their_values_do() {
    let mut random = SplitMix64(0x6c65_6176);
    let (mut left, mut stayed) = (0, 0);
    for case in 0..2000 {
        let (sine, cosine) = Series::line(random.unit(), 0.8 * random.unit()).waves();
        let bent = Series::line(random.unit(), 2.0f64.mul_add(random.unit(), -1.0));
        let series = sine.times(&bent).plus(&cosine);
        let start = series.at(-1.0);
        let (low, high) = (start - 3.0 * random.unit(), start + 3.0 * random.unit());
        let found = series.leaves(low, high, -1.0);
        let places = (0..=2000).map(|step| (f64::from(step) / 1000.0) - 1.0);
        let outside = places.clone().find(|s| {
            let value = series.at(*s);
            value < low || value > high
        });
        match (found, outside) {
            (Some(place), Some(outside)) => {
                assert!(place <= outside, "case {case}: {place} behind {outside}");
                assert!(outside - place <= 1.1e-3, "case {case}: {place} long before {outside}");
                let value = series.at(place);
                let gap = (value - low).abs().at_most((high - value).abs());
                assert!(gap <= 1e-14, "case {case}: {gap:e} from an end");
                left += 1;
            }
            (None, None) => stayed += 1,
            // It passes an end between two of the places looked at, and comes back.
            (Some(place), None) => {
                let value = series.at(place);
                assert!(
                    (value - low).abs().at_most((high - value).abs()) <= 1e-14,
                    "case {case}"
                );
                left += 1;
            }
            (None, Some(outside)) => panic!("case {case}: {outside} is passed over"),
        }
        let (s, h) = (1.8f64.mul_add(random.unit(), -0.9), 1.0 / 1024.0);
        // The difference of the values on either side, off by h²/6 of the third derivative.
        let difference = (series.at(s + h) - series.at(s - h)) / (2.0 * h);
        assert!(
            (series.slope_at(s) - difference).abs() <= 1e-4,
            "case {case}: {} for {difference}",
            series.slope_at(s)
        );
        assert!(
            series.slope_at(s).abs() <= series.steepest(1.0) * (1.0 + 8.0 * U),
            "case {case}"
        );
    }
    assert!(left > 500 && stayed > 200, "{left} left, {stayed} stayed");
    println!("{left} left their cells, {stayed} stayed");
}

/// What no term holds, s²⁶ made as the square of s¹³, goes through every operation in the rest:
/// each function at the ends of the stretch, where that is largest, within the rest that its
/// series comes with, which nothing else would reach.
#[test]
fn what_the_terms_cannot_hold_goes_into_the_rest() {
    let s = Series::line(0.0, 1.0);
    let powers: Vec<Series> = (0..14)
        .scan(Series::still(1.0), |power, _| {
            let this = *power;
            *power = power.times(&s);
            Some(this)
        })
        .collect();
    let hidden = powers[13].times(&powers[13]);
    assert_eq!((hidden.terms(), hidden.rest()), (&[0.0][..], 1.0));
    assert_eq!(hidden.largest(1.0), 1.0);
    // a + bs + cs²⁶ at 1 and −1, and what an operation makes of it there.
    let with = |a: f64, b: f64, c: f64| Series::line(a, b).plus(&hidden.scaled(c));
    let within = |series: &Series, at_1: f64, at_minus_1: f64| {
        for (s, value) in [(1.0, at_1), (-1.0, at_minus_1)] {
            let error = (series.at(s) - value).abs();
            assert!(error > 1e-3, "{error}: the terms hold it");
            assert!(
                error <= series.rest() * (1.0 + 1e-12),
                "{error} beyond {}",
                series.rest()
            );
        }
    };
    within(&with(1.0, 0.5, 0.1).exp2(), exp2(1.6), exp2(0.6));
    within(&with(1.0, 0.0, 0.1).exp2(), exp2(1.1), exp2(1.1));
    within(&with(1.0, 0.2, 0.1).log2().expect("a logarithm"), log2(1.3), log2(0.9));
    within(&with(1.0, 0.0, 0.1).log2().expect("a logarithm"), log2(1.1), log2(1.1));
    within(
        &with(2.0, 0.5, 0.1).times(&with(1.0, 0.25, -0.2)),
        2.6 * 1.05,
        1.6 * 0.55,
    );
    within(&with(2.0, 0.5, 0.1).scaled(-3.0), -7.8, -4.8);
    // Its integral from 0 is as + bs²/2 + cs²⁷/27.
    within(&with(1.0, 0.5, 0.1).integral(), 1.25 + 0.1 / 27.0, -0.75 - 0.1 / 27.0);
    // Of s²⁴, the last power that the terms hold, the integral is the first that they do not.
    let last = powers[12].times(&powers[12]);
    assert_eq!((last.terms().len(), last.rest()), (25, 0.0));
    within(&last.integral(), 0.04, -0.04);
    // What a last term below 2⁻⁶⁴ of the others leaves as it goes.
    let tiny = 2.0_f64.powi(-70);
    let short = Series::line(1.0, tiny).times(&Series::line(1.0, 0.5));
    assert_eq!((short.terms().len(), short.rest()), (2, 0.5 * tiny));
}

/// The terms of an exponential and of a wave after the last that they keep add up to no more than
/// their rest, and to no less than a tenth of the first's, whose terms fall by at least a half each, and
/// a hundredth of the second's, which is Cauchy's estimate on the best of four discs, but for what the
/// terms that end a wave early may leave.
#[test]
fn the_rest_bounds_the_terms_after_the_last() {
    let mut random = SplitMix64(0x7461_696c);
    for _ in 0..2000 {
        // The base of the powers, b ln 2 of 2^(bs), up to where the terms fall from the 24th on, and a
        // third of it for 2πb of sin 2π(θ + bs).
        let base = 11.9 * random.unit();
        let tail = |base: f64, kept: usize, [even, odd]: [f64; 2]| {
            let mut term = 1.0;
            let mut sum = 0.0;
            for k in 1..=80_u32 {
                term *= base / f64::from(k);
                if usize::try_from(k).expect("a small count") >= kept {
                    sum += term * if k % 2 == 0 { even } else { odd };
                }
            }
            sum
        };
        let power = Series::power(-3.0, base / core::f64::consts::LN_2);
        let left = 3.0 * tail(base, power.terms().len(), [1.0; 2]);
        assert!(
            left <= power.rest() * (1.0 + 1e-9),
            "2 to it, {base}: {left} beyond {}",
            power.rest()
        );
        assert!(
            power.rest() <= 10.0 * left,
            "2 to it, {base}: {} for {left}",
            power.rest()
        );
        let turned = base / 3.0;
        let middle = random.unit();
        let (sine, cosine) = Series::line(middle, turned / TAU).waves();
        // The terms of either are the sine and the cosine in the middle by turns.
        let parts = [sin2pi(middle).abs(), sin2pi(middle + 0.25).abs()];
        for (wave, parts) in [(sine, parts), (cosine, [parts[1], parts[0]])] {
            let left = tail(turned, wave.terms().len(), parts);
            assert!(
                left <= wave.rest() * (1.0 + 1e-9),
                "a wave, {turned}: {left} beyond {}",
                wave.rest()
            );
            let most = 100.0_f64.mul_add(tail(turned, wave.terms().len(), [1.0; 2]), 2e-18);
            assert!(wave.rest() <= most, "a wave, {turned}: {} for {left}", wave.rest());
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The output's kernel against mpmath (docs/MATH.md §12.9, §16): the spreading's weights; the
//! kernel that the taps and the weights make together, against h itself, at half lengths from
//! the shortest that leaves a band; its response, 1 within the band and 0 from the Nyquist
//! frequency on, up to a thousand times it, within the bound that it gives with it; and sines
//! below and above the Nyquist frequency taken through panels, the grid and the taps, the first
//! coming out as they are and the others not at all.

mod common;

use std::f64::consts::{LN_2, PI, TAU};

use common::SplitMix64;
use keptone_math::kernel::{Cell, Kernel, POINTS, Refusal, Run, WIDTH};
use keptone_math::panel::RULES;
use keptone_math::{MinMax, cos2pi, eft, room, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The references of a kind, each line's numbers.
fn references(kind: &str) -> Vec<Vec<f64>> {
    include_str!("data/kernel.txt")
        .lines()
        .filter_map(|line| line.strip_prefix(kind)?.strip_prefix(' '))
        .map(|line| {
            line.split(' ')
                .map(|word| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits")))
                .collect()
        })
        .collect()
}

/// A count as a binary64.
fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a small count"))
}

/// The sum of the magnitudes of the taps.
fn size(kernel: &Kernel) -> f64 {
    kernel.taps().iter().map(|tap| tap.abs()).sum()
}

/// The place on the grid of a value at x steps: the point below it, and where it lies between that
/// point and the next.
fn placed(x: f64) -> (f64, f64) {
    let below = x.floor();
    (below, 2.0 * (x - below) - 1.0)
}

/// The weights with which a value at a place between two points is spread: the first of eight, whose others
/// go to a cell that there is not.
fn spread(between: f64) -> [f64; WIDTH] {
    let (mut cell, mut points) = (Cell::EMPTY, [0.0; WIDTH]);
    let which = std::array::from_fn(|i| i.min(1));
    Cell::add_to(std::slice::from_mut(&mut cell), &which, &[between; 8], &[1.0; 8]);
    cell.spread(&mut points);
    points
}

#[test]
fn a_value_s_weights_are_the_spreading_s() {
    let mut worst = 0.0_f64;
    for line in references("weights") {
        let given = spread(line[0]);
        assert_eq!(line.len(), 1 + WIDTH);
        for (weight, exact) in given.iter().zip(&line[1..]) {
            let error = (weight - exact).abs();
            assert!(
                error <= 2.1 * U + 0.5 * U * exact,
                "at {}: {weight}, not {exact}",
                line[0]
            );
            worst = worst.at_least(error / U);
        }
    }
    println!("the weights lie within {worst:.2} u of the spreading");
}

/// Many values between the same two points, by eights in cells of their own or in a run beside one: at each
/// point the sum of what each of them gives alone.
#[test]
fn many_values_are_spread_as_each_of_them() {
    let mut random = SplitMix64(0x72_756e);
    let mut worst = 0.0_f64;
    for count in 1..=16 {
        let eights: Vec<[[f64; 8]; 2]> = (0..count)
            .map(|_| {
                let places = std::array::from_fn(|_| 2.0_f64.mul_add(random.unit(), -1.0));
                [places, std::array::from_fn(|_| 2.0_f64.mul_add(random.unit(), -1.0))]
            })
            .collect();
        let (mut run, mut cells) = (Run::EMPTY, [Cell::EMPTY; 3]);
        for (n, [places, values]) in eights.iter().enumerate() {
            if n % 2 == 0 {
                run.add(places, values);
            } else {
                // Each to one of two cells, of which the second is told apart below.
                let which = std::array::from_fn(|i| 1 + i % 2);
                Cell::add_to(&mut cells, &which, places, values);
            }
        }
        cells[0].add_run(&run);
        let mut given = [[0.0; WIDTH]; 3];
        for (cell, points) in cells.iter().zip(&mut given) {
            cell.spread(points);
        }
        let (mut exact, mut sizes) = ([[(0.0, 0.0); WIDTH]; 3], [0.0; 3]);
        for (n, [places, values]) in eights.iter().enumerate() {
            for (i, (place, value)) in places.iter().zip(values).enumerate() {
                let own = if n % 2 == 0 { 0 } else { 1 + i % 2 };
                sizes[own] += value.abs();
                for ((sum, rest), weight) in exact[own].iter_mut().zip(spread(*place)) {
                    let (product, less) = eft::two_product(*value, weight);
                    let (next, error) = eft::two_sum(*sum, product);
                    (*sum, *rest) = (next, *rest + error + less);
                }
            }
        }
        // Each value's weight within 2.1u alone and beside the others, and the sums' own roundings: of
        // at most 16 additions, and of 2 more for a run.
        for ((given, exact), size) in given.iter().zip(&exact).zip(sizes) {
            for (given, (sum, rest)) in given.iter().zip(exact) {
                let error = (given - sum - rest).abs();
                let bound = (2.0 * 2.6 + 18.0) * U * size;
                assert!(error <= bound, "{count}: {error} beyond {bound}");
                worst = worst.at_least(if size > 0.0 { error / bound } else { 0.0 });
            }
        }
    }
    println!("runs of up to 128 values within {worst:.3} of the bound");
}

/// What the taps and the weights make of a value at t before an output's instant: Σ qₘφ(4t − m),
/// which is h(t).
fn made(kernel: &Kernel, t: f64) -> f64 {
    let (below, between) = placed(4.0 * t);
    let middle = f64::from(u32::try_from(kernel.reach()).expect("a small reach"));
    spread(between)
        .iter()
        .enumerate()
        .map(|(point, weight)| {
            let tap = middle + below + real(point) - 7.0;
            let index = (0.0..=2.0 * middle)
                .contains(&tap)
                .then(|| format!("{tap}").parse::<usize>().expect("a whole number"));
            index.map_or(0.0, |index| kernel.taps()[index] * weight)
        })
        .sum()
}

#[test]
fn the_taps_and_the_weights_make_the_kernel() {
    let mut worst = 0.0_f64;
    let lines = references("kernel");
    for lines in lines.chunk_by(|a, b| a[0].to_bits() == b[0].to_bits()) {
        let kernel = Kernel::new(lines[0][0]).expect("a kernel");
        // An error of the response of e at every frequency of the grid's own band, 4 cycles a
        // sample wide, is one of 4e of h at most; the weights' and the sum's roundings are the
        // taps' about it.
        let bound = 4.0 * kernel.error() + 4.0 * U * size(&kernel);
        for line in lines {
            let error = (made(&kernel, line[1]) - line[2]).abs();
            assert!(
                error <= bound,
                "half length {}, {}: {error} beyond {bound}",
                line[0],
                line[1]
            );
            worst = worst.at_least(error / U);
        }
    }
    println!("{} instants, within {worst:.2} u of h", lines.len());
}

/// The response at f cycles a sample of the spreading, `spreading` a quarter of its own at f/4 cycles
/// a step, and the taps after it: a sum of cosines, each at its exact phase and within 1.5u, carried
/// with its roundings.
fn response(kernel: &Kernel, f: f64, spreading: f64) -> f64 {
    let middle = real(kernel.reach());
    let (mut sum, mut rest) = (0.0_f64, 0.0_f64);
    for (index, tap) in kernel.taps().iter().enumerate() {
        let (turns, left) = eft::two_product(0.25 * f, real(index) - middle);
        let cosine = (TAU * left).mul_add(-sin2pi(turns), cos2pi(turns));
        let (term, less) = eft::two_product(*tap, cosine);
        let (next, lost) = eft::two_sum(sum, term);
        (sum, rest) = (next, rest + (less + lost));
    }
    spreading * (sum + rest)
}

#[test]
fn the_response_is_1_within_the_band_and_0_beyond() {
    let spreading = references("spreading");
    let mut halves: Vec<f64> = references("kernel").iter().map(|line| line[0]).collect();
    halves.dedup();
    let (mut worst_within, mut worst_beyond, mut largest) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut counts = (0, 0, 0);
    for half in halves {
        let kernel = Kernel::new(half).expect("a kernel");
        assert_eq!(kernel.half(), half);
        assert!((kernel.passband() - (0.5 - 36.0 / (PI * half))).abs() <= 4.0 * U);
        // The bound is what the taps' size and that of h at the grid's points make it.
        let sampled: f64 = (0..=kernel.reach())
            .map(|m| made(&kernel, 0.25 * real(m)).abs() * if m > 0 { 2.0 } else { 1.0 })
            .sum();
        let bound = U * 0.7623_f64.mul_add(size(&kernel), 0.75_f64.mul_add(sampled, 1.0));
        assert!(
            (kernel.error() / bound - 1.0).abs() < 0.002,
            "half length {half}: {bound}"
        );
        largest = largest.at_least(kernel.error());
        for line in &spreading {
            let (f, given) = (line[0], response(&kernel, line[0], line[1]));
            // The cosines and the spreading's response rounded.
            let rounding = 1.6 * line[1].abs() * size(&kernel) * U + U;
            if f <= kernel.passband() {
                worst_within = worst_within.at_least((given - 1.0).abs());
                assert!(
                    (given - 1.0).abs() <= kernel.error() + rounding,
                    "half length {half}: {given} at {f}"
                );
                counts.0 += 1;
            } else if f >= 0.5 {
                worst_beyond = worst_beyond.at_least(given.abs());
                assert!(
                    given.abs() <= kernel.error() + rounding,
                    "half length {half}: {given} at {f}"
                );
                counts.1 += 1;
            } else {
                assert!(
                    given > -1e-14 && given < 1.0 + 1e-14,
                    "half length {half}: {given} at {f}"
                );
                counts.2 += 1;
            }
        }
    }
    println!(
        "{counts:?} responses: within {:.2} u of 1 in the band and {:.2} u of 0 beyond, the largest bound {:.1} u",
        worst_within / U,
        worst_beyond / U,
        largest / U
    );
    assert!(counts.0 > 200 && counts.1 > 1000);
    // The bound adds up each rounding's largest; the taps, computed with two binary64 a number and
    // rounded once, lie far within it at every half length.
    assert!(worst_within < 4.0 * U && worst_beyond < 2.0 * U);
}

/// Between the band and the Nyquist frequency the response falls as the window's transform has it.
#[test]
fn the_transition_is_the_window_s() {
    let lines = references("response");
    let spreading = |f: f64| {
        // A quarter of the spreading's response at f/4 cycles a step, sinh by powers of 2: its few
        // hundred units in the last place do for a transition.
        let root = (43.0_f64 * 43.0 - (PI * 4.0 * f) * (PI * 4.0 * f)).sqrt();
        let grown = |x: f64| keptone_math::exp2(x / LN_2);
        0.762_268_843_174_835 * 43.0 / root * (grown(root - 43.0) - grown(-root - 43.0))
    };
    let mut worst = 0.0_f64;
    for line in &lines {
        let kernel = Kernel::new(line[0]).expect("a kernel");
        let error = (response(&kernel, line[1], spreading(line[1])) - line[2]).abs();
        assert!(error <= 2e-13, "half length {}, {}: {error}", line[0], line[1]);
        worst = worst.at_least(error);
    }
    println!("{} responses in the transition, within {worst:.1e}", lines.len());
    assert!(lines.len() > 40);
}

/// Sines of any frequency through panels of 8 host samples and more, the grid and the taps: each
/// phase as the exact sum of what the panel's start and the node have, taken modulo 1, so that the
/// values are within u or two of the sine's.
#[test]
fn sines_come_through_the_grid_as_the_response_has_them() {
    let mut random = SplitMix64(0x6772_6964);
    let kernel = Kernel::new(40.0).expect("a kernel");
    let reach = kernel.reach();
    // Outputs of 32 samples, and before and after them what the taps and the spreading reach.
    let margin = (reach / POINTS + WIDTH).next_multiple_of(16);
    let samples = 2 * margin + 32;
    let (mut errors, mut beyond) = ((0.0_f64, 0.0_f64), 0.0_f64);
    let grain = f64::from_bits((1023 - 24) << 52);
    let rule = RULES
        .iter()
        .find(|rule| rule.count() == 32)
        .expect("a rule of 32 nodes");
    let [nodes, rests, weights] = [rule.nodes, rule.rests, rule.weights].map(<[_]>::as_flattened);
    for case in 0..60 {
        let within = case % 2 == 0;
        let f = if within {
            kernel.passband() * random.unit()
        } else {
            2.0_f64.mul_add(random.unit(), 0.5)
        };
        // A frequency and a phase whose products with whole samples are exact.
        let (f, phase) = ((f / grain).floor() * grain, (random.unit() / grain).floor() * grain);
        let length = if within { 8 } else { 2 };
        let mut grid = vec![0.0; POINTS * samples + 2 * WIDTH];
        for panel in 0..samples / length {
            let start = real(panel * length);
            for i in 0..rule.count() {
                let (step, less) = eft::two_product(f * real(length), nodes[i]);
                let turns = (f.mul_add(start, phase) % 1.0 + step % 1.0) + f.mul_add(real(length) * rests[i], less);
                let value = real(length) * weights[i] * sin2pi(turns);
                let (below, between) = placed(real(POINTS * length) * nodes[i]);
                let between = between + 2.0 * real(POINTS * length) * rests[i];
                let first = POINTS * panel * length + format!("{below}").parse::<usize>().expect("a point") + WIDTH - 7;
                for (point, weight) in grid[first..first + WIDTH].iter_mut().zip(spread(between)) {
                    *point = weight.mul_add(value, *point);
                }
            }
        }
        for sample in margin..margin + 32 {
            let middle = POINTS * sample + WIDTH;
            let given = kernel.output(&grid[middle - reach..=middle + reach]);
            let exact = if within {
                sin2pi(f.mul_add(real(sample), phase))
            } else {
                0.0
            };
            let error = (given - exact).abs();
            // The kernel's own bound, and the roundings of the values, of the weights and of the
            // sums, a few u each of the taps' size.
            let bound = kernel.error() + 12.0 * U * size(&kernel);
            assert!(error <= bound, "{f} cycles a sample: {given}, not {exact}");
            if within {
                errors = (errors.0 + error * error, errors.1.at_least(error));
            } else {
                beyond = beyond.at_least(error);
            }
        }
    }
    let root = (errors.0 / (30.0 * 32.0)).sqrt();
    println!(
        "sines come out within {:.2} u in the band, {:.2} u at the root of the mean square, and as {:.2} u at most beyond",
        errors.1 / U,
        root / U,
        beyond / U
    );
    assert!(root < 1.5 * U, "{root}");
}

#[test]
fn an_output_is_the_taps_times_the_grid() {
    let mut random = SplitMix64(0x0064_6f74);
    for half in [11.5, 12.25, 19.5, 27.0, 31.9] {
        let kernel = Kernel::new(half).expect("a kernel");
        let taps = kernel.taps();
        assert_eq!(taps.len(), 2 * kernel.reach() + 1);
        assert_eq!(Kernel::reach_at(kernel.half()), Some(kernel.reach()));
        assert!(
            taps.iter()
                .zip(taps.iter().rev())
                .all(|(tap, other)| tap.to_bits() == other.to_bits()),
            "half length {half}"
        );
        let grid: Vec<f64> = (0..taps.len() + 5).map(|_| random.unit() - 0.5).collect();
        let plain: f64 = taps.iter().zip(&grid).map(|(tap, value)| tap * value).sum();
        let given = kernel.output(&grid[..taps.len()]);
        assert!(
            (given - plain).abs() <= 1e-14,
            "half length {half}: {given}, not {plain}"
        );
        for length in [taps.len() + 5, taps.len() - 1, 33, 7, 0] {
            assert_eq!(
                kernel.output(&grid[..length]),
                0.0,
                "half length {half}, {length} values"
            );
        }
    }
}

#[test]
fn a_kernel_without_a_band_or_without_memory_is_refused() {
    let shortest = 36.0 / PI;
    for half in [
        f64::NAN,
        f64::NEG_INFINITY,
        -1.0,
        0.0,
        -0.0,
        5e-324,
        1.0,
        shortest * (1.0 - 8.0 * U),
        f64::INFINITY,
    ] {
        assert_eq!(Kernel::new(half), Err(Refusal::Short), "{half}");
    }
    for half in [1e300, 1e19, 4e18] {
        assert_eq!(Kernel::new(half), Err(Refusal::Memory), "{half}");
    }
    let bytes = |count: u64| room::within(Some(count), || Kernel::new(240.0).map(|_| ()));
    // 961 values of h as pairs and 976 taps on either side of the middle.
    let needed = 961 * 16 + (2 * 976 + 1) * 8;
    assert_eq!((bytes(needed), bytes(needed - 1)), (Ok(()), Err(Refusal::Memory)));
    // The shortest kernel that has a cut above 0 is had, with a band below none.
    let kernel = Kernel::new(11.5).expect("a kernel");
    assert!(kernel.passband() < 0.0 && kernel.taps().iter().all(|tap| tap.is_finite()));
}

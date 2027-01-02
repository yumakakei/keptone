// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! An operator at a panel's nodes (docs/MATH.md §8.2, §12.1, docs/DESIGN.md §10) at every level of instructions that the
//! processor has, against double-double arithmetic.

use keptone_kernels::operator::{Operator, outputs};
use keptone_kernels::{Eight, Level};
use mutos_math::dd::DoubleDouble;
use mutos_math::eft::two_product;
use mutos_math::elementary::cos_sin_2pi_dd;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The units in an output's last place by which it may lie from the gain times the sine of the phase that it has: the kernel
/// for AVX-512 has a table of other rows.
fn units(level: Level) -> f64 {
    if level.name().starts_with("avx512") { 0.78 } else { 0.51 }
}

/// The outputs of a `SplitMix64` generator as numbers of [0, 1).
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let z = z ^ (z >> 31);
        let [high, low] = [z >> 32, z & 0xffff_ffff].map(|half| f64::from(u32::try_from(half).expect("32 bits")));
        high / 4_294_967_296.0 + (low / 2_097_152.0).floor() * U * 2.0
    }

    /// A number of [−1, 1).
    fn signed(&mut self) -> f64 {
        2.0f64.mul_add(self.unit(), -1.0)
    }

    /// As many eights.
    fn eights(&mut self, count: usize, mut of: impl FnMut(&mut Self) -> f64) -> Vec<Eight> {
        (0..count).map(|_| std::array::from_fn(|_| of(self))).collect()
    }

    /// As many terms of a series, each of them about a third of the one before.
    fn terms(&mut self, count: usize, first: f64) -> Vec<f64> {
        let mut size = 3.0 * first;
        let next = |_| {
            size /= 3.0;
            size * self.signed()
        };
        (0..count).map(next).collect()
    }
}

/// The distance of the numbers of binary64 at one.
fn spacing(x: f64) -> f64 {
    let exponent = (x.to_bits() >> 52) & 0x7ff;
    let place = i32::try_from(exponent.max(1)).expect("eleven bits") - 1023 - 52;
    let half = place / 2;
    2.0f64.powi(half) * 2.0f64.powi(place - half)
}

/// A rule's places and what an operator hears there.
struct Given {
    nodes: Vec<Eight>,
    rests: Vec<Eight>,
    places: Vec<Eight>,
    heard: Vec<Eight>,
}

impl Given {
    fn of(eights: usize, heard: f64, random: &mut Random) -> Self {
        let nodes = random.eights(eights, Random::unit);
        let rests = nodes
            .iter()
            .map(|nodes| nodes.map(|node| 0.5 * random.signed() * U * node))
            .collect();
        Self {
            nodes,
            rests,
            places: random.eights(eights, Random::signed),
            heard: random.eights(eights, |random| heard * random.signed()),
        }
    }
}

/// Σ cₖsᵏ.
fn series(terms: &[f64], s: f64) -> DoubleDouble {
    terms.iter().rev().fold(DoubleDouble::default(), |sum, term| {
        sum * DoubleDouble::from_f64(s) + DoubleDouble::from_f64(*term)
    })
}

/// The sizes of a series' terms, added up.
fn size(terms: &[f64]) -> f64 {
    terms.iter().map(|term| term.abs()).sum()
}

/// What lies beside the outputs, where nothing is to be written.
const MARK: Eight = [7.0; 8];

/// The outputs, with a marked eight on either side that stays as it is.
fn given(level: Level, operator: &Operator<'_>) -> Vec<Eight> {
    let count = operator.nodes.len();
    let mut all = vec![MARK; count + 2];
    outputs(level, operator, &mut all[1..=count]);
    assert!(
        all[0] == MARK && all[count + 1] == MARK,
        "{} writes beside the outputs",
        level.name()
    );
    all[1..=count].to_vec()
}

/// The largest share of its bound by which an output lies from g sin 2πθ.
fn checked(level: Level, operator: &Operator<'_>) -> f64 {
    let Operator {
        nodes,
        rests,
        places,
        start,
        step,
        bend,
        heard,
        gain,
    } = *operator;
    let out = given(level, operator);
    let [nodes, rests, places] = [nodes, rests, places].map(<[Eight]>::as_flattened);
    let heard = heard.map(<[Eight]>::as_flattened);
    let counted = |terms: &[f64]| f64::from(u32::try_from(terms.len()).expect("a few"));
    let mut worst = 0.0;
    for (i, out) in out.as_flattened().iter().enumerate() {
        let (whole, less) = two_product(step.0, nodes[i]);
        let turns = DoubleDouble { hi: whole, lo: less }
            + DoubleDouble::from_f64(step.0 * rests[i])
            + DoubleDouble::from_f64(step.1 * nodes[i])
            + DoubleDouble::from_f64(start.1)
            + DoubleDouble::from_f64(start.0)
            + series(bend, places[i])
            + DoubleDouble::from_f64(heard.map_or(0.0, |heard| heard[i]));
        let (_, sine) = cos_sin_2pi_dd(turns);
        let loudness = series(gain, places[i]);
        let exact = loudness * sine;
        // The phase's distance from the exact one, whose whole turns say nothing.
        let sizes = 1.0 + size(bend) + heard.map_or(0.0, |heard| heard[i].abs());
        let apart = U * (counted(bend) + 4.0).mul_add(size(bend), 2.0 + sizes);
        let error = (DoubleDouble::from_f64(*out) - exact).to_f64().abs();
        let phase = std::f64::consts::TAU * apart * loudness.to_f64().abs();
        let bound = units(level) * spacing(*out) + phase + counted(gain) * U * size(gain) * sine.to_f64().abs();
        assert!(
            error <= 1.000_001 * bound,
            "{}: {error} beyond {bound} for {turns:?}",
            level.name()
        );
        if error / bound > worst {
            worst = error / bound;
        }
    }
    worst
}

/// Rules of 8 nodes up to more than go together, slow operators and fast ones, still pitches and gains and moving ones of up
/// to more terms than a kernel takes, with and without anything heard.
#[test]
fn outputs_lie_within_their_bounds() {
    let mut random = Random(0x6f70_6572);
    for level in Level::available() {
        let (mut worst, mut count) = (0.0, 0);
        for eights in 1..=20 {
            for (n, step) in [0.0, 0.003, 0.49, -0.5, 0.501, -7.3, 1e5].into_iter().enumerate() {
                let turn = eights + n;
                let heard = [0.0, 0.2, 40.0][turn % 3];
                let given = Given::of(eights, heard, &mut random);
                let bend = random.terms([0, 1, 2, 3, 5, 25, 40][turn % 7], [0.01, 2.0][turn % 2]);
                let gain = random.terms([1, 1, 2, 4, 25, 40][turn % 6], 1.0);
                let operator = Operator {
                    nodes: &given.nodes,
                    rests: &given.rests,
                    places: &given.places,
                    start: (0.5 * random.signed(), 1e-9 * random.signed()),
                    step: (step, 1e-9 * random.signed()),
                    bend: &bend,
                    heard: (heard > 0.0).then_some(&given.heard[..]),
                    gain: &gain,
                };
                let share = checked(level, &operator);
                if share > worst {
                    worst = share;
                }
                count += 8 * eights;
            }
        }
        println!("{}: {count} outputs within {worst:.3} of their bounds", level.name());
    }
}

/// The phases that the others give alone are exact, and so an output lies within a little more than half a unit in its last
/// place of its gain times their sine: for phases of any size up to 2⁴⁴ turns, beside the multiples of a 32nd and of a 256th
/// of a turn, where the tables' rows change, and as close to half turns as the numbers get.
#[test]
fn an_output_is_rounded_once() {
    let mut random = Random(0x6f6e_6365);
    let largest = 17_592_186_044_416.0;
    for level in Level::available() {
        let (mut worst, mut count) = (0.0, 0);
        let mut check = |heard: &[Eight], gain: f64| {
            let none = vec![[0.0; 8]; heard.len()];
            let operator = Operator {
                nodes: &none,
                rests: &none,
                places: &none,
                start: (0.0, 0.0),
                step: (0.0, 0.0),
                bend: &[],
                heard: Some(heard),
                gain: &[gain],
            };
            let out = given(level, &operator);
            for (out, turns) in out.as_flattened().iter().zip(heard.as_flattened()) {
                let (_, sine) = cos_sin_2pi_dd(DoubleDouble::from_f64(*turns));
                let error = (DoubleDouble::from_f64(*out) - sine.mul_f64(gain)).to_f64().abs();
                let apart = error / spacing(*out);
                assert!(
                    apart <= units(level),
                    "{}: {apart} units at {turns:e} turns, {gain} loud",
                    level.name()
                );
                if apart > worst {
                    worst = apart;
                }
                count += 1;
            }
        };
        for size in [1e-300, 1e-20, 1e-9, 0.004, 0.5, 0.5, 0.5, 0.5, 3.0, 700.0, 1e9, largest] {
            check(&random.eights(160, |random| size * random.signed()), 1.0);
            check(
                &random.eights(160, |random| size * random.signed()),
                0.01 + random.unit(),
            );
        }
        for parts in [32.0, 256.0] {
            let beside = |random: &mut Random| {
                let point = (parts * random.signed()).floor() / parts;
                point + [0.0, 1.0, -1.0, 3.0][usize::from(random.unit() < 0.5)] * U * random.signed()
            };
            check(&random.eights(160, beside), 1.0);
        }
        // Whole and half turns, and the numbers on either side of these.
        let mut ends = Vec::new();
        for half in [-5.0, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 4096.5] {
            ends.push([
                half,
                f64::next_up(half),
                f64::next_down(half),
                f64::next_up(f64::next_up(half)),
                -half,
                half + 0.25,
                half - 0.25,
                half + 0.125,
            ]);
        }
        check(&ends, 1.0);
        println!("{}: {count} outputs within {worst:.4} units", level.name());
    }
}

/// Half turns and whole ones give nothing at all, and a gain of 0 neither.
#[test]
fn a_half_turn_is_silent() {
    for level in Level::available() {
        for (turns, gain) in [(0.0, 1.0), (0.5, 1.0), (-0.5, 3.0), (17.0, 1.0), (0.3, 0.0)] {
            let none = [[0.0; 8]];
            let operator = Operator {
                nodes: &none,
                rests: &none,
                places: &none,
                start: (0.0, 0.0),
                step: (0.0, 0.0),
                bend: &[],
                heard: Some(&[[turns; 8]]),
                gain: &[gain],
            };
            assert!(
                given(level, &operator)[0].iter().all(|out| out.abs() == 0.0),
                "{}: {turns}",
                level.name()
            );
        }
    }
}

/// Whatever the numbers are, nothing beside the outputs is written to.
#[test]
fn no_number_leads_beside_the_outputs() {
    let numbers = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        1e-310,
        3.0e9,
        1e17,
        -1e300,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    for level in Level::available() {
        for (n, number) in numbers.into_iter().enumerate() {
            for other in numbers {
                let eights: [Eight; 3] =
                    std::array::from_fn(|k| std::array::from_fn(|i| numbers[(5 * k + 7 * i + n) % numbers.len()]));
                let terms: [f64; 4] = std::array::from_fn(|k| numbers[(n + 3 * k) % numbers.len()]);
                let operator = Operator {
                    nodes: &eights,
                    rests: &eights,
                    places: &eights,
                    start: (number, other),
                    step: (other, number),
                    bend: &terms[..n % 5],
                    heard: (n % 2 == 0).then_some(&eights[..]),
                    gain: &terms[..n % 4],
                };
                given(level, &operator);
            }
        }
    }
}

/// Of slices of several lengths as many nodes are taken as the shortest has, and a series without a term is 0.
#[test]
fn the_shortest_slice_says_how_many_there_are() {
    let mut random = Random(0x7368_6f72);
    let Given {
        nodes,
        rests,
        places,
        heard,
    } = Given::of(40, 0.3, &mut random);
    for level in Level::available() {
        for count in [0, 1, 16, 17, 33] {
            for short in 0..5 {
                let cut = |own: usize| if own == short { count } else { 40 };
                let operator = Operator {
                    nodes: &nodes[..cut(0)],
                    rests: &rests[..cut(1)],
                    places: &places[..cut(2)],
                    start: (0.1, 0.0),
                    step: (0.7, 0.0),
                    bend: &[0.0, 0.1],
                    heard: Some(&heard[..cut(3)]),
                    gain: &[0.5, 0.1],
                };
                let mut out = vec![MARK; 41];
                outputs(level, &operator, &mut out[..cut(4)]);
                assert!(out[count..].iter().all(|out| *out == MARK), "{}", level.name());
                assert!(
                    out[..count].iter().flatten().all(|out| out.abs() < 0.7),
                    "{}",
                    level.name()
                );
                outputs(level, &Operator { gain: &[], ..operator }, &mut out[..cut(4)]);
                assert!(
                    out[..count].iter().flatten().all(|out| out.abs() == 0.0),
                    "{}",
                    level.name()
                );
            }
        }
    }
}

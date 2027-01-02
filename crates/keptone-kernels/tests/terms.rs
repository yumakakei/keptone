// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The terms of a loop's operators (docs/MATH.md §9.5, docs/DESIGN.md §10) at every level of instructions that the processor
//! has, for one flow, four and eight, against the same recurrence in double-double arithmetic.

use std::f64::consts::TAU;

use keptone_kernels::Level;
use keptone_kernels::terms::{ORDER, Rows, Side, Waves};
use mutos_math::dd::DoubleDouble;
use mutos_math::elementary::cos_sin_2pi_dd;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// The outputs of a `SplitMix64` generator as numbers of [−1, 1).
struct Random(u64);

impl Random {
    fn number(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        f64::from(u32::try_from((z ^ (z >> 31)) >> 33).expect("31 bits")) / f64::from(1 << 30) - 1.0
    }

    /// So many terms that fall by a factor of up to `ratio` from one to the next, and zeros after them.
    fn rows<const W: usize>(&mut self, count: usize, ratio: f64) -> Rows<W> {
        let mut size = 1.0;
        std::array::from_fn(|n| {
            size *= ratio;
            std::array::from_fn(|_| if n < count { size * self.number() } else { 0.0 })
        })
    }
}

/// A number, and how far from it what is computed may lie, in u.
#[derive(Clone, Copy, Default)]
struct Near {
    value: DoubleDouble,
    error: f64,
}

impl Near {
    fn size(self) -> f64 {
        self.value.to_f64().abs()
    }

    /// The product, whose own rounding counts where it is added.
    fn times(self, other: Self) -> Self {
        Self {
            value: self.value * other.value,
            error: self.size() * other.error + self.error * other.size(),
        }
    }

    fn of(value: f64) -> Self {
        Self {
            value: DoubleDouble::from_f64(value),
            error: 0.0,
        }
    }
}

/// Σ of some products, each of which so many roundings reach.
fn summed(products: impl Iterator<Item = Near>, roundings: f64) -> Near {
    products.fold(Near::default(), |sum, product| Near {
        value: sum.value + product.value,
        error: sum.error + product.error + roundings * product.size(),
    })
}

fn whole(n: usize) -> f64 {
    f64::from(u8::try_from(n).expect("a few"))
}

/// The output's terms for a phase and a gain of one flow, the phase's each in two parts that come one after the other.
fn exact(phases: &[[f64; 2]], gains: &[f64]) -> Vec<Near> {
    let turn = DoubleDouble {
        hi: TAU,
        lo: 2.449_293_598_294_706_4e-16,
    };
    let (cosine, sine) = cos_sin_2pi_dd(DoubleDouble::from_f64(phases[0][0]));
    // The constant terms that the waves start from, rounded.
    let (mut c, mut s) = (vec![Near::of(cosine.to_f64())], vec![Near::of(sine.to_f64())]);
    let (mut a, mut sizes) = (vec![Near::default()], vec![s[0].size()]);
    for n in 1..=ORDER {
        // 2πn and its product round, and the sum of the parts.
        let parts = phases[n].map(|part| {
            let value = turn.mul_f64(whole(n)).mul_f64(part);
            let error = 3.0 * value.to_f64().abs();
            Near { value, error }
        });
        a.push(summed(parts.into_iter(), 1.0));
        // Half as many products reach each sum as there are, and after them the two sums, 1/n, its product, the phase's
        // first part and its second; the n-th product is that of two numbers that were rounded, once for each part.
        let products = |wave: &[Near]| -> Vec<Near> {
            let before = (1..n).map(|j| a[j].times(wave[n - j]));
            before.chain(parts.map(|part| part.times(wave[0]))).collect()
        };
        let over = |products: &[Near], sign: f64| {
            let sum = summed(products.iter().copied(), 0.5 * whole(n) + 7.0);
            Near {
                value: sum.value.div_f64(sign * whole(n)),
                error: sum.error / whole(n),
            }
        };
        let (to_cosine, to_sine) = (products(&s), products(&c));
        sizes.push(to_sine.iter().map(|product| product.size()).sum::<f64>() / whole(n));
        c.push(over(&to_cosine, -1.0));
        s.push(over(&to_sine, 1.0));
    }
    let output = |n: usize| {
        let products = (0..=n).map(|j| Near::of(gains[j]).times(s[n - j]));
        let Near { value, error } = summed(products, whole(n) + 2.0);
        // The sine's n-th term is no larger than its parts before it is whole.
        let error = error + (whole(n) + 2.0) * gains[0].abs() * sizes[n];
        Near { value, error }
    };
    (0..=ORDER).map(output).collect()
}

/// The largest share of its bound by which a term lies from the exact one, where the phase's terms come whole or in two parts.
fn checked<const W: usize>(level: Level, gains: usize, random: &mut Random) -> f64 {
    let (phases, gain): (Rows<W>, Rows<W>) = (random.rows(ORDER + 1, 0.8), random.rows(gains, 0.7));
    let more: Rows<W> = random.rows(ORDER + 1, 0.5);
    let waves = |parts: bool| {
        let mut waves = Waves::<W>::NONE;
        // A loop's terms come where those of its last step still stand, here ones of no number.
        waves.start(&[f64::NAN; W], &[f64::NAN; W]);
        for n in 1..=ORDER {
            waves.go_on(level, n, &[f64::NAN; W]);
        }
        (waves.gain.rows, waves.gain.count) = (gain, gains);
        let [mut sines, mut cosines] = [[0.0; W]; 2];
        for ((sine, cosine), phase) in sines.iter_mut().zip(&mut cosines).zip(&phases[0]) {
            let (c, s) = cos_sin_2pi_dd(DoubleDouble::from_f64(*phase));
            (*sine, *cosine) = (s.to_f64(), c.to_f64());
        }
        waves.start(&sines, &cosines);
        for n in 1..=ORDER {
            if parts {
                let before: Side<W> = std::array::from_fn(|i| phases[n][i] - more[n][i]);
                waves.go_on(level, n, &before);
                waves.add(n, &more[n]);
            } else {
                waves.go_on(level, n, &phases[n]);
            }
        }
        waves
    };
    let [once, parts] = [waves(false), waves(true)];
    let mut worst = 0.0;
    for (i, (waves, parts)) in (0..W).flat_map(|i| [(i, (&once, false)), (i, (&parts, true))]) {
        let own = phases.iter().zip(&more).enumerate();
        let own = own.map(|(n, (whole, more))| {
            if parts && n > 0 {
                [whole[i] - more[i], more[i]]
            } else {
                [whole[i], 0.0]
            }
        });
        let output = exact(&own.collect::<Vec<_>>(), &gain.map(|row| row[i]));
        for (n, near) in output.iter().enumerate() {
            let error = (DoubleDouble::from_f64(waves.output()[n][i]) - near.value)
                .to_f64()
                .abs();
            let bound = 1.000_001 * U * near.error;
            assert!(
                error <= bound,
                "{}, {W} flows, {gains} terms, {n}: {error} beyond {bound}",
                level.name()
            );
            if bound > 0.0 && error / bound > worst {
                worst = error / bound;
            }
        }
    }
    worst
}

#[test]
fn terms_lie_within_their_bounds() {
    let mut random = Random(0x7465_726d);
    for level in Level::available() {
        let mut worst = 0.0_f64;
        for _ in 0..40 {
            for gains in [1, 2, 3, 8, ORDER, ORDER + 1] {
                for share in [
                    checked::<1>(level, gains, &mut random),
                    checked::<4>(level, gains, &mut random),
                    checked::<8>(level, gains, &mut random),
                ] {
                    if share > worst {
                        worst = share;
                    }
                }
            }
        }
        println!("{}: terms within {worst:.3} of their bounds", level.name());
    }
}

/// Each flow's numbers are its own: one of no number, and what follows from it, leaves the others as they are.
#[test]
fn flows_stay_apart() {
    for level in Level::available() {
        for lost in 0..8 {
            let terms = |spoilt: f64| {
                let mut waves = Waves::<8>::NONE;
                (waves.gain.rows[0], waves.gain.rows[1], waves.gain.count) = ([0.7; 8], [0.1; 8], 2);
                waves.start(&[0.6; 8], &[0.8; 8]);
                for n in 1..=ORDER {
                    let phases = std::array::from_fn(|i| if i == lost && n == 3 { spoilt } else { 0.1 / whole(n) });
                    waves.go_on(level, n, &phases);
                }
                *waves.output()
            };
            let (whole, spoilt) = (terms(0.0), terms(f64::NAN));
            for (n, (whole, spoilt)) in whole.iter().zip(&spoilt).enumerate() {
                for (i, (whole, spoilt)) in whole.iter().zip(spoilt).enumerate() {
                    if i == lost {
                        assert_eq!(spoilt.is_nan(), n >= 3, "{}", level.name());
                    } else {
                        assert!((whole - spoilt).abs() == 0.0, "{}", level.name());
                    }
                }
            }
        }
    }
}

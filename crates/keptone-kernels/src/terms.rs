// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The power series of a loop's operators about an instant (docs/MATH.md §9.5), of several flows side by side: an operator's
//! phase φ gives its cosine, its sine and its output, whose terms all wait for those before them.
//!
//! With c and s the cosine and the sine of 2πφ, c′ = −2πφ′s and s′ = 2πφ′c, so that of their n-th terms
//!
//! ncₙ = −Σ aⱼsₙ₋ⱼ and nsₙ = Σ aⱼcₙ₋ⱼ with aⱼ = 2πjφⱼ and j from 1 to n,
//!
//! of which the last product alone has the phase's n-th term.
//!
//! On an i7-1360P's performance core an operator's term takes 8.2 ns for eight flows with the kernel for AVX2 where the
//! portable form takes 9.3, and 5.5 for 6.2 for four (two operators by turns, the least of several runs at
//! some 4.9 GHz). Where no machine at hand tells the times, the instructions for 24 terms are counted: for eight flows
//! AVX-512's kernel takes 2411, where AVX2's takes 3638 and the compiler's code for x86-64-v4 2523, and NEON's 7565 where the
//! compiler's takes 8200, and for four NEON's takes 4073 where the compiler's takes 4797.

use crate::{Level, arch};

/// The number of the last term.
pub const ORDER: usize = 24;

/// A number of each flow.
pub type Side<const W: usize> = [f64; W];

/// The terms of a power series of each flow, from the constants up.
pub type Rows<const W: usize> = [Side<W>; ORDER + 1];

/// The terms of a function of each flow's.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
pub struct Terms<const W: usize> {
    /// The terms.
    pub rows: Rows<W>,
    /// How many there are from the constants on, 1 at least: in every flow those after them are 0.
    pub count: usize,
}

impl<const W: usize> Terms<W> {
    /// 0.
    pub const NONE: Self = Self {
        rows: [[0.0; W]; ORDER + 1],
        count: 1,
    };

    /// The n-th terms of its product with a function of others, but for what its constant terms give.
    #[inline]
    #[must_use]
    pub fn beside(&self, n: usize, others: &Rows<W>) -> Side<W> {
        let mut sum = [0.0; W];
        for j in (1..self.count.min(n + 1)).rev() {
            sum = fused(&self.rows[j], &others[n - j], &sum);
        }
        sum
    }
}

/// An operator's waves in each flow, whose terms come one after another.
#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
pub struct Waves<const W: usize> {
    /// 2πn times the n-th term of its phase.
    pub(crate) slopes: Rows<W>,
    /// Its cosine's terms and its sine's.
    pub(crate) cosines: Rows<W>,
    pub(crate) sines: Rows<W>,
    /// Its output's.
    pub(crate) output: Rows<W>,
    /// Its gain's.
    pub gain: Terms<W>,
    /// What a term of its phase gives the same term of its cosine, of its sine and of its output.
    pub(crate) turned: [Side<W>; 3],
}

impl<const W: usize> Waves<W> {
    /// Those of an operator that gives nothing.
    pub const NONE: Self = Self {
        slopes: [[0.0; W]; ORDER + 1],
        cosines: [[0.0; W]; ORDER + 1],
        sines: [[0.0; W]; ORDER + 1],
        output: [[0.0; W]; ORDER + 1],
        gain: Terms::NONE,
        turned: [[0.0; W]; 3],
    };

    /// Takes the sines and the cosines of the phases at the instant, which give the constant terms with the gains that stand
    /// there.
    pub fn start(&mut self, sines: &Side<W>, cosines: &Side<W>) {
        let gain = &self.gain.rows[0];
        (self.sines[0], self.cosines[0]) = (*sines, *cosines);
        self.output[0] = times(gain, sines);
        self.turned = [
            scaled(sines, -core::f64::consts::TAU),
            scaled(cosines, core::f64::consts::TAU),
            scaled(&times(gain, cosines), core::f64::consts::TAU),
        ];
    }

    /// The terms of its output, those that have been worked out.
    #[must_use]
    pub const fn output(&self) -> &Rows<W> {
        &self.output
    }

    /// The same, the constant terms to be looked for.
    pub const fn constants(&mut self) -> &mut Side<W> {
        &mut self.output[0]
    }

    /// What a term of its phase gives the same term of its output.
    #[must_use]
    pub const fn slope(&self) -> &Side<W> {
        &self.turned[2]
    }

    /// The n-th terms, n from 1 to [`ORDER`], from the phases' and from those before them.
    #[inline]
    pub fn go_on(&mut self, level: Level, n: usize, phases: &Side<W>) {
        if !arch::go_on(level, self, n, phases) {
            self.in_rust(n, phases);
        }
    }

    /// The portable form of [`Waves::go_on`].
    #[inline]
    fn in_rust(&mut self, n: usize, phases: &Side<W>) {
        let [sine, cosine] = folded(&self.slopes, [&self.cosines, &self.sines], n);
        let inverse = INVERSES[n];
        let sine = scaled(&sine, inverse);
        self.sines[n] = fused(&self.turned[1], phases, &sine);
        self.cosines[n] = core::array::from_fn(|i| self.turned[0][i].mul_add(phases[i], -(inverse * cosine[i])));
        self.slopes[n] = scaled(phases, TURNS[n]);
        self.output[n] = fused(&self.gain.rows[0], &self.sines[n], &self.gain.beside(n, &self.sines));
    }

    /// Adds what so much more of the phases' n-th terms gives the n-th terms: to the output's what it returns.
    #[inline]
    pub fn add(&mut self, n: usize, phases: &Side<W>) -> Side<W> {
        let [cosine, sine, output] = &self.turned;
        let given = times(output, phases);
        self.cosines[n] = fused(cosine, phases, &self.cosines[n]);
        self.sines[n] = fused(sine, phases, &self.sines[n]);
        self.slopes[n] = core::array::from_fn(|i| phases[i].mul_add(TURNS[n], self.slopes[n][i]));
        self.output[n] = added(&self.output[n], &given);
        given
    }
}

/// 1/n for n from 1 to 24, and 0 for 0.
pub static INVERSES: [f64; ORDER + 1] = {
    let (mut inverses, mut n, mut whole) = ([0.0; ORDER + 1], 1, 1.0);
    while n <= ORDER {
        inverses[n] = 1.0 / whole;
        (n, whole) = (n + 1, whole + 1.0);
    }
    inverses
};

/// 2πn.
pub(crate) static TURNS: [f64; ORDER + 1] = {
    let (mut turns, mut n, mut whole) = ([0.0; ORDER + 1], 1, 1.0);
    while n <= ORDER {
        turns[n] = core::f64::consts::TAU * whole;
        (n, whole) = (n + 1, whole + 1.0);
    }
    turns
};

/// ab + c.
#[inline]
fn fused<const W: usize>(a: &Side<W>, b: &Side<W>, c: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| a[i].mul_add(b[i], c[i]))
}

/// a + b.
#[inline]
fn added<const W: usize>(a: &Side<W>, b: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| a[i] + b[i])
}

/// ab.
#[inline]
fn times<const W: usize>(a: &Side<W>, b: &Side<W>) -> Side<W> {
    core::array::from_fn(|i| a[i] * b[i])
}

/// A number times each.
#[inline]
fn scaled<const W: usize>(a: &Side<W>, by: f64) -> Side<W> {
    a.map(|a| by * a)
}

/// The terms before the n-th, but for the first and for the middle one of an odd number of them: those
/// below the middle and those above it.
#[inline]
fn halves<const W: usize>(terms: &Rows<W>, n: usize) -> (&[Side<W>], &[Side<W>]) {
    let half = n.saturating_sub(1) / 2;
    (&terms[1..=half], &terms[n - half..n])
}

/// Σ aⱼcₙ₋ⱼ and Σ aⱼsₙ₋ⱼ for j from 1 to n − 1, each in two sums side by side from the middle outwards, so
/// that the products that take the (n − 1)-th terms come last and what lies before them is there when
/// these are.
#[inline]
fn folded<const W: usize>(a: &Rows<W>, [cosines, sines]: [&Rows<W>; 2], n: usize) -> [Side<W>; 2] {
    let middle = |wave: &Rows<W>| {
        if n > 0 && n.is_multiple_of(2) {
            times(&a[n / 2], &wave[n / 2])
        } else {
            [0.0; W]
        }
    };
    let (mut c0, mut s0, mut c1, mut s1) = (middle(cosines), middle(sines), [0.0; W], [0.0; W]);
    let [(low, high), cosines, sines] = [a, cosines, sines].map(|terms| halves(terms, n));
    let lows = low.iter().zip(cosines.0).zip(sines.0).rev();
    let highs = high.iter().zip(cosines.1).zip(sines.1);
    for (((a, c), s), ((b, d), t)) in lows.zip(highs) {
        c0 = fused(a, d, &c0);
        c1 = fused(b, c, &c1);
        s0 = fused(a, t, &s0);
        s1 = fused(b, s, &s1);
    }
    [added(&c0, &c1), added(&s0, &s1)]
}

#[cfg(test)]
mod tests {
    use super::{ORDER, Waves};
    use crate::Level;

    /// The kernels run here with a look at the registers that they have to give back.
    fn taken<const W: usize>() {
        for level in Level::available() {
            for gains in [1, 2, ORDER + 1] {
                let mut waves = Waves::<W>::NONE;
                waves.gain.count = gains;
                waves.gain.rows[0] = [1.0; W];
                waves.start(&[0.0; W], &[1.0; W]);
                for n in 1..=ORDER {
                    waves.go_on(level, n, &[if n == 1 { 1.0 / core::f64::consts::TAU } else { 0.0 }; W]);
                }
                // The sine of the time itself: 1, −1/6, 1/120 and so on.
                let output = waves.output();
                for (n, term) in [(1, 1.0), (2, 0.0), (3, -1.0 / 6.0), (5, 1.0 / 120.0)] {
                    assert!(
                        output[n].iter().all(|given| (given - term).abs() < 1e-15),
                        "{}",
                        level.name()
                    );
                }
            }
        }
    }

    #[test]
    fn kernels_keep_what_is_not_theirs() {
        taken::<1>();
        taken::<4>();
        taken::<8>();
    }
}

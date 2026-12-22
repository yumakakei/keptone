// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Jets: a quantity's value and its first two derivatives in time at an
//! instant, on one side of it, which the jumps of a voice's output at a
//! discontinuity take (MATH §10.10): each law gives its own jet there, an
//! operator's gain and phase take them, the graph carries its operators'
//! outputs to the voice's, and each jump is the jet of the side after less
//! that of the side before. Time counts engine samples, so that a slope is per
//! sample and a curvature per sample squared. A gain and a carrier's sine move on a
//! side by no more than a signal within a band does, `output.discontinuity_band`,
//! beyond which the residuals of the jumps would grow without bound ([`most`]). Each
//! operation's result beyond binary64's largest finite number is taken at it with
//! its sign (MATH §0.5).

use core::f64::consts::{LN_2, TAU};
use core::ops::{Add, Div, Mul, Neg, Sub};

use keptone_math::{MinMax, cos2pi, sin2pi};

use crate::binary64::finite;
use crate::level::gain;

/// ln 2/256, exact in binary64 beside ln 2's own rounding: the gain's slope
/// over itself per DX7 step of level (MATH §3.4).
const PER_STEP: f64 = LN_2 / 256.0;

/// The most that a factor of a carrier's output is taken to move in a sample on a
/// side of a discontinuity, over its size, by `output.discontinuity_band`, B cycles a
/// sample: 2πB, by which a sine of that frequency does, and its curvature by at most
/// the square (MATH §10.10).
#[must_use]
pub fn most(band: f64) -> f64 {
    product(TAU, band)
}

/// A number held within a bound of it, 0 or more, on either side.
fn held(x: f64, bound: f64) -> f64 {
    x.at_least(-bound).at_most(bound)
}

/// A quantity's value, slope and curvature in time.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Jet {
    /// Its value.
    pub value: f64,
    /// Its first derivative, per engine sample.
    pub slope: f64,
    /// Its second derivative, per engine sample squared.
    pub curvature: f64,
}

/// The product of two numbers, held at binary64's largest.
fn product(a: f64, b: f64) -> f64 {
    finite(a * b)
}

impl Jet {
    /// 0, still.
    pub const ZERO: Self = Self::constant(0.0);

    /// A value that holds still.
    #[must_use]
    pub const fn constant(value: f64) -> Self {
        Self {
            value,
            slope: 0.0,
            curvature: 0.0,
        }
    }

    /// A value that moves at a slope that holds still, as a linear ramp does.
    #[must_use]
    pub const fn line(value: f64, slope: f64) -> Self {
        Self {
            value,
            slope,
            curvature: 0.0,
        }
    }

    /// sin 2πx and cos 2πx of this x, each a jet: sin′ = 2πx′·cos and
    /// sin″ = 2πx″·cos − (2πx′)²·sin, the cosine's alike with −sin and −cos.
    #[must_use]
    pub fn sine_and_cosine(self) -> (Self, Self) {
        let (sine, cosine) = (sin2pi(self.value), cos2pi(self.value));
        let turn = product(TAU, self.slope);
        let bend = product(TAU, self.curvature);
        let square = product(turn, turn);
        (
            Self {
                value: sine,
                slope: product(turn, cosine),
                curvature: finite(product(bend, cosine) - product(square, sine)),
            },
            Self {
                value: cosine,
                slope: -product(turn, sine),
                curvature: finite(-product(bend, sine) - product(square, cosine)),
            },
        )
    }

    /// sin 2πx of this x as [`Jet::sine_and_cosine`] gives it, and as a carrier's
    /// output takes it on a side of a discontinuity (MATH §10.10): x moving by at most
    /// `band` turns a sample, and the sine bending by at most (2π·`band`)², as one of
    /// that frequency does at its peaks; the same, bit for bit, where x and the sine
    /// move by less.
    #[must_use]
    pub fn sines(self, band: f64) -> (Self, Self) {
        let (sine, cosine) = self.sine_and_cosine();
        let turn = product(TAU, held(self.slope, band));
        let quickening = product(TAU, self.curvature);
        let square = product(turn, turn);
        let bent = finite(product(quickening, cosine.value) - product(square, sine.value));
        (
            sine,
            Self {
                value: sine.value,
                slope: product(turn, cosine.value),
                curvature: held(bent, product(most(band), most(band))),
            },
        )
    }

    /// The gain of this level x in DX7 steps, 2^(x/256 − 14) (MATH §3.4), its
    /// value as `level::gain` gives it: g′ = g·(ln 2/256)·x′ and
    /// g″ = g·((ln 2/256·x′)² + ln 2/256·x″), its logarithm moving by at most
    /// [`most`] of a band a sample and g″ at most its square times g (MATH §10.10).
    #[must_use]
    pub fn gain(self, band: f64) -> Self {
        let value = gain(self.value);
        let most = most(band);
        let rate = held(product(PER_STEP, self.slope), most);
        let curve = held(
            finite(product(rate, rate) + product(PER_STEP, self.curvature)),
            product(most, most),
        );
        Self {
            value,
            slope: product(value, rate),
            curvature: product(value, curve),
        }
    }
}

impl Add for Jet {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            value: finite(self.value + other.value),
            slope: finite(self.slope + other.slope),
            curvature: finite(self.curvature + other.curvature),
        }
    }
}

impl Sub for Jet {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        self + -other
    }
}

impl Neg for Jet {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            value: -self.value,
            slope: -self.slope,
            curvature: -self.curvature,
        }
    }
}

/// The product of two jets: (ab)′ = a′b + ab′ and (ab)″ = a″b + 2a′b′ + ab″.
impl Mul for Jet {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        let cross = product(2.0, product(self.slope, other.slope));
        Self {
            value: product(self.value, other.value),
            slope: finite(product(self.slope, other.value) + product(self.value, other.slope)),
            curvature: finite(
                finite(product(self.curvature, other.value) + cross) + product(self.value, other.curvature),
            ),
        }
    }
}

/// A jet scaled by a number that holds still.
impl Mul<f64> for Jet {
    type Output = Self;

    fn mul(self, factor: f64) -> Self {
        Self {
            value: product(self.value, factor),
            slope: product(self.slope, factor),
            curvature: product(self.curvature, factor),
        }
    }
}

/// A jet divided by a number that holds still.
impl Div<f64> for Jet {
    type Output = Self;

    fn div(self, divisor: f64) -> Self {
        Self {
            value: finite(self.value / divisor),
            slope: finite(self.slope / divisor),
            curvature: finite(self.curvature / divisor),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Jet;

    /// Jets of polynomials in time, whose products and sums are exact at small
    /// integers: (1 + 2t + 3t²)(4 − t + t²) at t = 0 has value 4, slope
    /// 2·4 + 1·(−1) = 7 and curvature 6·4 + 2·2·(−1) + 1·2 = 22.
    #[test]
    fn products_and_sums_follow_their_rules() {
        let a = Jet {
            value: 1.0,
            slope: 2.0,
            curvature: 6.0,
        };
        let b = Jet {
            value: 4.0,
            slope: -1.0,
            curvature: 2.0,
        };
        assert_eq!(
            a * b,
            Jet {
                value: 4.0,
                slope: 7.0,
                curvature: 22.0
            }
        );
        assert_eq!(
            a + b,
            Jet {
                value: 5.0,
                slope: 1.0,
                curvature: 8.0
            }
        );
        assert_eq!(
            a - b,
            Jet {
                value: -3.0,
                slope: 3.0,
                curvature: 4.0
            }
        );
        assert_eq!(
            a * 2.0,
            Jet {
                value: 2.0,
                slope: 4.0,
                curvature: 12.0
            }
        );
    }

    /// sin 2πx of x = t/4 + t²/8 at t = 0: value 0, slope 2π/4 and curvature
    /// 2π/4 (x″ = 1/4, cos 0 = 1, sin 0 = 0); its cosine 1, 0 and −(2π/4)².
    #[test]
    fn the_sine_of_a_jet() {
        let x = Jet {
            value: 0.0,
            slope: 0.25,
            curvature: 0.25,
        };
        let (sine, cosine) = x.sine_and_cosine();
        let quarter = core::f64::consts::TAU / 4.0;
        assert_eq!(
            sine,
            Jet {
                value: 0.0,
                slope: quarter,
                curvature: quarter
            }
        );
        assert_eq!(
            cosine,
            Jet {
                value: 1.0,
                slope: -0.0,
                curvature: -(quarter * quarter)
            }
        );
    }

    /// sin 2πx and cos 2πx at a quarter turn moving at 1/8 turn a sample:
    /// sin 1, its slope 2π/8·cos = 0 and curvature −(2π/8)²; cos 0 within its
    /// rounding, its slope −2π/8·sin = −2π/8.
    #[test]
    fn the_cosine_of_a_jet() {
        let (sine, cosine) = Jet::line(0.25, 0.125).sine_and_cosine();
        let eighth = core::f64::consts::TAU / 8.0;
        assert_eq!(sine.value, 1.0);
        assert_eq!(sine.curvature, -(eighth * eighth));
        assert!(cosine.value.abs() <= 2.0 * f64::EPSILON);
        assert_eq!(cosine.slope, -eighth);
    }

    /// A jet divided by a number divides each of its parts.
    #[test]
    fn a_quotient_divides_each_part() {
        let jet = Jet {
            value: 6.0,
            slope: -3.0,
            curvature: 12.0,
        };
        assert_eq!(
            jet / 3.0,
            Jet {
                value: 2.0,
                slope: -1.0,
                curvature: 4.0
            }
        );
    }

    /// The gain of a level at full scale, 3840 steps, 2^(15 − 14) = 2, moving
    /// at 256 steps a sample with no curvature: slope 2 ln 2 and curvature
    /// 2 (ln 2)².
    #[test]
    fn the_gain_of_a_jet() {
        let ln2 = core::f64::consts::LN_2;
        let level = Jet::line(3840.0, 256.0);
        let gained = level.gain(0.5);
        assert_eq!(gained.value, 2.0);
        assert!((gained.slope - 2.0 * ln2).abs() <= 4.0 * f64::EPSILON);
        assert!((gained.curvature - 2.0 * ln2 * ln2).abs() <= 4.0 * f64::EPSILON);
    }

    /// In a band of half a cycle a sample a carrier's sine is the sine itself while its
    /// phase moves by at most half a turn a sample and it bends by at most π²; past
    /// them it moves as a sine of half a turn a sample, and bends by π²; in a band of 0
    /// it holds still, and in one past every phase it is the sine.
    #[test]
    fn a_carrier_s_sine_moves_as_one_in_its_band() {
        for (value, slope, curvature) in [(0.1, 0.49, 0.0), (0.3, -0.5, 0.1), (0.9, 0.2, -1.0), (0.0, 0.0, 1.5)] {
            let (sine, carried) = Jet {
                value,
                slope,
                curvature,
            }
            .sines(0.5);
            assert_eq!(sine, carried, "{value}, {slope}, {curvature}");
        }
        for slope in [0.51, 8.0, 1e300, f64::MAX] {
            let (_, still) = Jet::line(0.1, 0.5).sines(0.5);
            let (sine, carried) = Jet::line(0.1, slope).sines(0.5);
            assert_eq!(carried, still, "{slope}");
            assert!(sine.slope > carried.slope);
            assert_eq!(Jet::line(0.1, -slope).sines(0.5).1.slope, -still.slope);
            let (sine, carried) = Jet::line(0.1, slope).sines(f64::MAX);
            assert_eq!(sine, carried);
            let (sine, carried) = Jet::line(0.1, slope).sines(0.0);
            assert_eq!(
                [carried.value, carried.slope, carried.curvature],
                [sine.value, 0.0, 0.0]
            );
        }
        let bent = |curvature: f64| {
            let (_, carried) = Jet {
                value: 0.0,
                slope: 0.25,
                curvature,
            }
            .sines(0.5);
            carried.curvature
        };
        let square = core::f64::consts::PI * core::f64::consts::PI;
        assert_eq!([bent(1.6), bent(-1.6), bent(1e308)], [square, -square, square]);
        assert!(bent(1.5) < square);
    }

    /// In a band of half a cycle a sample a gain's logarithm moves by at most π a
    /// sample, 1160 steps of level, and its curvature by at most π² times the gain.
    #[test]
    fn a_gain_moves_as_one_in_its_band() {
        let [pi, ln2] = [core::f64::consts::PI, core::f64::consts::LN_2];
        let most = 256.0 * pi / ln2;
        let below = Jet::line(3840.0, 0.999 * most).gain(0.5);
        assert!((below.slope - 2.0 * 0.999 * pi).abs() < 1e-14);
        for slope in [1.001 * most, 1e6, f64::MAX] {
            let [rising, falling] = [slope, -slope].map(|slope| Jet::line(3840.0, slope).gain(0.5));
            assert_eq!([rising.value, rising.slope], [2.0, 2.0 * pi]);
            assert_eq!([falling.slope, falling.curvature], [-2.0 * pi, 2.0 * (pi * pi)]);
        }
        let bent = Jet {
            value: 3840.0,
            slope: 0.0,
            curvature: -1e9,
        };
        assert_eq!(bent.gain(0.5).curvature, -2.0 * (pi * pi));
        assert_eq!(bent.gain(1e300).curvature, 2.0 * (-1e9 * (ln2 / 256.0)));
    }

    /// Products beyond binary64's largest finite number are taken at it.
    #[test]
    fn what_passes_binary64_is_held() {
        let big = Jet::constant(f64::MAX) * 2.0;
        assert_eq!(big.value, f64::MAX);
        let (sine, _) = Jet::line(0.0, f64::MAX).sine_and_cosine();
        assert_eq!(sine.slope, f64::MAX);
    }
}

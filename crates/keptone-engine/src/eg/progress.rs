// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The progress of an operator envelope's segment over a piece of a sample on
//! which its rates' key moves (docs/MATH.md §4.7): ∫ρ dt as the key kᴿ moves
//! with the pitch envelope and the portamento, split where ρ has a corner as a
//! function of the key, in closed form between the corners, and the instant at
//! which it reaches a target, the progress left in the segment, where the
//! segment ends.
//!
//! A piece is the caller's: a sample split where kᴿ has a corner or a jump
//! (MATH §2.5), on which kᴿ is a line with a glide's law beside it, and, where
//! the rates' key is the level's under `scaling.key = pitch`, the LFO's part
//! of the pitch beside them (MATH §2.6), which can turn kᴿ many times within a
//! piece. Such a piece is halved until each stretch either holds no corner of
//! ρ within kᴿ's range there or has kᴿ monotone (MATH §4.7). Between two of ρ's
//! corners a piece's stretch is a part of the budget of `osc.max_pieces`, and
//! so are each halving and each corner that kᴿ passes in no time; under the
//! exponential law with a glide or the LFO each part of §2.5's n-point rule on
//! a stretch takes n/3 of it, the rule's order chosen as a piece's is
//! (`crate::pieces`).
//!
//! The stretches that a walk takes can be shown as it takes them
//! ([`advance_by`], [`Stretch`]), for what depends on the progress within a
//! piece and on the speed there: the corners of an envelope's level (MATH
//! §10.10), at which its law bends at a progress or its speed at an instant.
//!
//! Each function documents its error against the law's exact value at its
//! binary64 inputs; tests/progress.rs measures each against exact values
//! (`scripts/progress_references.py`).

use core::f64::consts::{LN_2, LOG2_E, PI, TAU};

use keptone_math::eft::two_sum;
use keptone_math::quadrature;
use keptone_math::{MinMax, cos2pi, exp2, exp2m1, log2, log2p1, sin2pi, sinc, sinc_prime};

use super::{RateLaw, rate, speed};
use crate::binary64::{count_f64, finite};
use crate::pieces::{Budget, ORDERS, Shape, Sizing, sizing, turns_after};
use crate::pitch::phase::{gauss_increment, gauss_instants, linear_increment};

/// The whole keys between which q's group of keys moves (MATH §4.1): q holds
/// still below the first and above the last, where the group holds its
/// bounds.
const LOWEST: f64 = 23.0;
const HIGHEST: f64 = 114.0;

/// Below this the mean of e⁻ˣ over [0, x] is 1 − x/2 within x²/6, below u/700.
const SMALL: f64 = 1.0 / 1_073_741_824.0;

/// 2⁻³⁰ of a key, by which a way without a corner of ρ ([`Pace::along`]) stops before the
/// next one, so that no rounding of the key decides.
const EARLY: f64 = 1.0 / 1_073_741_824.0;

/// The most iterations of a bracketed search: each takes Newton's step where
/// the step falls strictly inside the bracket, and the bracket's middle
/// otherwise, as where the step stalls at one of its ends; the bracket's ends
/// move to each point taken, Newton's steps converging quadratically near the
/// root, and 1100 halvings alone take any bracket of binary64 to one of its
/// steps.
const SEARCH: u32 = 1100;

/// The most halvings of a piece on which the LFO moves kᴿ: a stretch 2⁻⁶⁰ of
/// the piece long that is neither free of ρ's corners nor monotone is taken as
/// monotone, its crossing found within it.
const HALVINGS: usize = 60;

/// u = 2⁻⁵³, binary64's unit roundoff.
const U: f64 = f64::EPSILON / 2.0;

/// 1 + 2⁻⁴⁰, by which a bound of kᴿ's curvature is taken larger, so that the
/// roundings of its terms, a few u of each, never make it smaller than the
/// curvature.
const MARGIN: f64 = 1.0 + 1.0 / 1_099_511_627_776.0;

/// The LFO's part of the rates' key on a piece where it moves the key other
/// than along a line (MATH §2.6, §4.7), A(τ)ℓ(τ) in keys, τ the samples since
/// the piece's start: A = A₀ + A′τ the depth of the LFO's pitch in keys and ℓ
/// the LFO's wave on the piece (`crate::pieces`), a sine, or a triangle or a
/// saw whose depth a fade moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swing {
    /// A₀, A at the piece's start, in keys.
    pub depth: f64,
    /// A′, in keys a sample.
    pub depth_slope: f64,
    /// ℓ on the piece.
    pub shape: Shape,
}

impl Swing {
    /// A at τ, within u|A| and |A′| times τ's own error.
    fn depth_at(&self, samples: f64) -> f64 {
        finite(self.depth_slope.mul_add(samples, self.depth))
    }

    /// ℓ at τ and its slope ℓ′ a sample: exact where it holds still and
    /// within u where it is linear; for a sine −sin 2πφ within 21u, its phase
    /// within 3u turns of its place and sin2pi within 1.46u (`crate::pieces`),
    /// and −2πs·cos 2πφ within u(22 + |2πs|) of itself relatively to 2πs.
    fn wave_at(&self, samples: f64) -> (f64, f64) {
        match self.shape {
            Shape::Constant(value) => (value, 0.0),
            Shape::Linear { value, slope } => (slope.mul_add(samples, value), slope),
            Shape::Sine { turns, step } => {
                let phase = turns_after(turns, step, samples);
                (-sin2pi(phase), finite(finite(-TAU * step) * cos2pi(phase)))
            }
        }
    }

    /// A·ℓ at τ: within u|A|(2 + e), e = 0, 1 or 21 the wave's error, |ℓ|
    /// being at most 1.
    fn at(&self, samples: f64) -> f64 {
        finite(self.depth_at(samples) * self.wave_at(samples).0)
    }

    /// (Aℓ)′ = A′ℓ + Aℓ′ at τ, in keys a sample.
    fn slope_at(&self, samples: f64) -> f64 {
        let (wave, wave_slope) = self.wave_at(samples);
        finite(finite(self.depth_slope * wave) + finite(self.depth_at(samples) * wave_slope))
    }

    /// The swing's law from τ samples on, as a piece that starts there takes
    /// it: A there, and the wave's value or phase there.
    fn later(&self, samples: f64) -> Self {
        let shape = match self.shape {
            Shape::Constant(value) => Shape::Constant(value),
            Shape::Linear { value, slope } => Shape::Linear {
                value: slope.mul_add(samples, value),
                slope,
            },
            Shape::Sine { turns, step } => Shape::Sine {
                turns: turns_after(turns, step, samples),
                step,
            },
        };
        Self {
            depth: self.depth_at(samples),
            depth_slope: self.depth_slope,
            shape,
        }
    }

    /// The largest |A| on [a, b], at one of its ends.
    fn largest_depth(&self, a: f64, b: f64) -> f64 {
        self.depth_at(a).abs().at_least(self.depth_at(b).abs())
    }

    /// Bounds of |(Aℓ)⁽ᵏ⁾| on [a, b], k = 1 to m, m at most 32, the rest 0, by
    /// Leibniz's rule with A linear: Aₘωᵏ + k|A′|ωᵏ⁻¹ for a sine, ω = 2π|s|;
    /// |A′|ℓₘ + Aₘ|ℓ′| and 2|A′ℓ′| for a linear wave; |A′ℓ| for one that holds
    /// still; Aₘ and ℓₘ the largest |A| and |ℓ| at the ends. Each within a few
    /// u of itself.
    fn bounds(&self, a: f64, b: f64, orders: usize) -> [f64; ORDERS] {
        let depth = self.largest_depth(a, b);
        let depth_slope = self.depth_slope.abs();
        let mut bounds = [0.0; ORDERS];
        match self.shape {
            Shape::Constant(value) => bounds[0] = finite(depth_slope * value.abs()),
            Shape::Linear { value, slope } => {
                let wave = slope.mul_add(a, value).abs().at_least(slope.mul_add(b, value).abs());
                bounds[0] = finite(finite(depth_slope * wave) + finite(depth * slope.abs()));
                bounds[1] = 2.0 * finite(depth_slope * slope.abs());
            }
            Shape::Sine { step, .. } => {
                let omega = finite(TAU * step.abs());
                let (mut power, mut below) = (omega, 1.0);
                for (order, bound) in (1_u32..).zip(bounds.iter_mut().take(orders.min(ORDERS))) {
                    *bound = finite(finite(depth * power) + finite(f64::from(order) * finite(depth_slope * below)));
                    below = power;
                    power = finite(power * omega);
                }
            }
        }
        bounds
    }

    /// The mean of A·ℓ over [a, b], about its middle c and with L = b − a:
    /// A(c)·v for a wave v that holds still; A(c)ℓ(c) + A′ℓ′L²/12 for a linear
    /// one; and for a sine −A(c)·sin 2πφ(c)·sinc(sL) + (L/2)·A′·cos 2πφ(c)·
    /// sinc′(sL)/π, the integrals of A(c)·ℓ and A′(τ − c)·ℓ about c, which keep
    /// their accuracy however few or many turns the sine makes on [a, b]
    /// (MATH §4.7, §12.2).
    ///
    /// For the sine, φ(c) lies within u(3 + sb) turns of its place, c rounding
    /// within u·c, so that sin and cos lie within u(2π(3 + sb) + 1.46) of
    /// theirs; sinc within 2u and its argument's rounding within 4u more,
    /// |x·sinc′(x)| being at most 2; sinc′ within 9u absolutely and its
    /// argument's rounding within 7u more; and the products and the sum within
    /// u each: the mean within u(|A|(30 + 2π·sb) + |A′|(b + L(8 + 1.4sb)) +
    /// |mean|), |A| the largest at the ends. For the linear wave within
    /// u(3|A| + |A′|b + 6|A′ℓ′|L²/12 + |A|·|ℓ′|b), and for one that holds
    /// still within u(2|A| + |A′|b).
    fn mean(&self, a: f64, b: f64) -> f64 {
        let length = b - a;
        let middle = f64::midpoint(a, b);
        let depth = self.depth_at(middle);
        match self.shape {
            Shape::Constant(value) => finite(depth * value),
            Shape::Linear { value, slope } => {
                let wave = slope.mul_add(middle, value);
                let curve = finite(finite(self.depth_slope * slope) * finite(length * length)) / 12.0;
                finite(depth.mul_add(wave, curve))
            }
            Shape::Sine { turns, step } => {
                let phase = turns_after(turns, step, middle);
                let span = finite(step * length);
                let first = finite(finite(-depth * sin2pi(phase)) * sinc(span));
                let half = finite(finite(0.5 * length) * self.depth_slope);
                let second = finite(finite(half * cos2pi(phase)) * sinc_prime(span)) / PI;
                finite(first + second)
            }
        }
    }
}

/// The rates' key kᴿ on a piece of a sample (MATH §2.6), τ the samples since
/// its start: k + bτ + G(τ) + S(τ), G a glide's offset from its target in
/// keys, d + (d + q·sgn d)·(e^(−ρτ) − 1) from its offset d at the start, as a
/// glide in keys moves (MATH §7.3), q being 3 where its keys are 12-TET's
/// ([`Key::BEYOND`]) and as many more as the tuning puts between two of its keys
/// elsewhere (§2.1), up to its arrival, where the piece ends, and S the LFO's part of the key, a [`Swing`], where it moves it other than
/// along a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    /// k at the start, the key without the glide's offset.
    pub key: f64,
    /// b, in keys a sample.
    pub slope: f64,
    /// d, the glide's offset in keys at the start; 0 where there is no glide.
    pub glide: f64,
    /// q, by how many keys the glide's asymptote lies beyond its target.
    pub beyond: f64,
    /// ρ = 4κ/fₑ, the rate of the glide's law a sample.
    pub rate: f64,
    /// S, none where the LFO does not move the key or moves it along a line,
    /// which `key` and `slope` then hold.
    pub swing: Option<Swing>,
}

impl Key {
    /// q of a glide in 12-TET's keys, a quarter of an octave.
    pub const BEYOND: f64 = 3.0;

    /// A key that holds still.
    #[must_use]
    pub const fn still(key: f64) -> Self {
        Self {
            key,
            slope: 0.0,
            glide: 0.0,
            beyond: Self::BEYOND,
            rate: 0.0,
            swing: None,
        }
    }

    /// Whether a glide moves it.
    fn glides(&self) -> bool {
        self.glide != 0.0 && self.rate > 0.0
    }

    /// Whether anything moves it: a slope, a glide or the LFO.
    #[must_use]
    pub fn moves(&self) -> bool {
        self.slope != 0.0 || self.glides() || self.swing.is_some()
    }

    /// The glide's amplitude d + q·sgn d, its distance from the glide's
    /// asymptote.
    fn amplitude(&self) -> f64 {
        finite(self.glide + self.beyond.copysign(self.glide))
    }

    /// kᴿ at τ samples into the piece.
    ///
    /// k + bτ rounds within u|k + bτ|, the glide's offset within u((|d| +
    /// q)(2.24|m| + 3x·e^(−x)) + |G|), x = ρτ and m = e^(−x) − 1, as a glide's
    /// offset does (`crate::portamento`), 4.35u(|d| + q) at most, and the sum
    /// within u|kᴿ|; the swing's part as [`Swing`]'s does, u|A|(2 + e), and its
    /// sum within u|kᴿ| more.
    #[must_use]
    pub fn at(&self, samples: f64) -> f64 {
        let line = self.slope.mul_add(samples, self.key);
        let key = if self.glide == 0.0 {
            line
        } else {
            let from = self.glide.abs();
            let falling = exp2m1(-(self.rate * samples) * LOG2_E);
            let offset = (from + self.beyond)
                .mul_add(falling, from)
                .at_least(0.0)
                .copysign(self.glide);
            finite(line + offset)
        };
        match self.swing {
            None => key,
            Some(swing) => finite(key + swing.at(samples)),
        }
    }

    /// How far it has gone by τ samples into the piece, without a swing: kᴿ(τ) − kᴿ(0) =
    /// bτ + g(e^(−ρτ) − 1), g the glide's amplitude, and the integral of that from 0 to
    /// τ, τ²(b/2 − gρH(ρτ)) ([`second_mean`]).
    ///
    /// Each term within a few u of itself: exp2m1 keeps its accuracy where the key has
    /// hardly moved, so that both lie within 10u of |b|τ + |g|ρτ, and of τ/2 times that,
    /// however long the way.
    pub(crate) fn gone(&self, samples: f64) -> Gone {
        let line = finite(self.slope * samples);
        if !self.glides() {
            return Gone {
                samples,
                keys: line,
                sum: finite(line * samples / 2.0),
            };
        }
        let x = self.rate * samples;
        let falling = finite(self.rate * self.amplitude());
        let half = (-falling).mul_add(second_mean(x), self.slope / 2.0);
        Gone {
            samples,
            keys: finite(self.amplitude().mul_add(exp2m1(-x * LOG2_E), line)),
            sum: finite(half * samples * samples),
        }
    }

    /// The key's law from τ samples into the piece on, as a piece that starts
    /// there takes it: the line moved by bτ, the glide's offset there with
    /// its rate, its law being the same from any of its instants, and the
    /// swing from there. The line rounds within u|k + bτ| and the offset as
    /// [`Key::at`]'s does.
    #[must_use]
    pub fn later(&self, samples: f64) -> Self {
        let glide = if self.glide == 0.0 {
            0.0
        } else {
            let from = self.glide.abs();
            let falling = exp2m1(-(self.rate * samples) * LOG2_E);
            (from + self.beyond)
                .mul_add(falling, from)
                .at_least(0.0)
                .copysign(self.glide)
        };
        Self {
            key: self.slope.mul_add(samples, self.key),
            slope: self.slope,
            glide,
            beyond: self.beyond,
            rate: if glide == 0.0 { 0.0 } else { self.rate },
            swing: self.swing.map(|swing| swing.later(samples)),
        }
    }

    /// The instant within (0, L) at which kᴿ′ = b − ρg·e^(−ρτ) vanishes and
    /// kᴿ turns, g its amplitude: e^(−ρτ) = b/(ρg), which only a slope and a
    /// glide of one sign reach, b below ρg; none elsewhere. The quotient, its
    /// logarithm and the product round within a few u, and the stretches on
    /// either side of the turn take its instant as their bound.
    pub(crate) fn turn(&self, length: f64) -> Option<f64> {
        if !self.glides() {
            return None;
        }
        let ratio = self.slope / finite(self.rate * self.amplitude());
        if !(ratio > 0.0 && ratio < 1.0) {
            return None;
        }
        let samples = -log2(ratio) * LN_2 / self.rate;
        (samples > 0.0 && samples < length).then_some(samples)
    }

    /// The glide's amplitude at τ, g·e^(−ρτ): what is left of it from there.
    fn amplitude_at(&self, samples: f64) -> f64 {
        finite(self.amplitude() * exp2(-(self.rate * samples) * LOG2_E))
    }

    /// kᴿ′ at τ in keys a sample: b − ρg·e^(−ρτ) with a glide, b without, and
    /// the swing's slope beside it.
    pub(crate) fn derivative(&self, samples: f64) -> f64 {
        let moved = if self.glides() {
            finite(self.slope - finite(self.rate * self.amplitude_at(samples)))
        } else {
            self.slope
        };
        match self.swing {
            None => moved,
            Some(swing) => finite(moved + swing.slope_at(samples)),
        }
    }

    /// A bound of |kᴿ″| on [a, b]: the glide's |g(a)|ρ², at a, where it is
    /// largest, and the swing's second bound ([`Swing::bounds`]), taken 1 +
    /// 2⁻⁴⁰ times larger than they round.
    pub(crate) fn curvature(&self, a: f64, b: f64) -> f64 {
        let glide = if self.glides() {
            finite(finite(self.amplitude_at(a).abs() * self.rate) * self.rate)
        } else {
            0.0
        };
        let swing = self.swing.map_or(0.0, |swing| swing.bounds(a, b, 2)[1]);
        finite(finite(glide + swing) * MARGIN)
    }

    /// A bound of kᴿ's own rounding at the ends of [a, b], as [`Key::at`]
    /// documents it: u(4K + 5(|d| + q) + 24A), K the larger |kᴿ| there, d the
    /// glide's offset at the piece's start and A the swing's largest depth.
    fn tolerance(&self, key_a: f64, key_b: f64, a: f64, b: f64) -> f64 {
        let glide = if self.glide == 0.0 {
            0.0
        } else {
            5.0 * (self.glide.abs() + self.beyond)
        };
        let swing = self.swing.map_or(0.0, |swing| 24.0 * swing.largest_depth(a, b));
        finite(finite(finite(4.0 * key_a.abs().at_least(key_b.abs())) + glide) + swing) * U
    }

    /// The mean of kᴿ over [a, b], about its middle c and with L = b − a: the
    /// line at c, the glide's G(a) − g(a)·x·H(x), x = ρL and g(a) its
    /// amplitude at a, as ∫G over [a, b] is L·G(a) − g(a)∫(1 − e^(−ρσ)) dσ
    /// from 0 to L, and the swing's mean ([`Swing::mean`]).
    ///
    /// The line within u(|k + bc| + |b|c); the glide's within 19u(|d| + q),
    /// G(a) as [`Key::at`]'s offset, g(a) within 2u, H within 8u and the
    /// products within u each, x·H(x) being at most 1; the swing's as it
    /// documents; and the two sums within u|mean| each.
    fn mean(&self, a: f64, b: f64) -> f64 {
        let length = b - a;
        let middle = f64::midpoint(a, b);
        let line = self.slope.mul_add(middle, self.key);
        let glide = if self.glide == 0.0 {
            0.0
        } else {
            let from = self.glide.abs();
            let falling = exp2m1(-(self.rate * a) * LOG2_E);
            let start = (from + self.beyond)
                .mul_add(falling, from)
                .at_least(0.0)
                .copysign(self.glide);
            if self.glides() {
                let x = finite(self.rate * length);
                finite(start - finite(finite(self.amplitude_at(a) * x) * second_mean(x)))
            } else {
                start
            }
        };
        let swing = self.swing.map_or(0.0, |swing| swing.mean(a, b));
        finite(finite(line + glide) + swing)
    }

    /// Bounds of |kᴿ⁽ᵏ⁾| on [a, b], k = 1 to m, m at most 32, the rest 0: the
    /// line's |b|, the glide's |g(a)|ρᵏ and the swing's ([`Swing::bounds`]).
    fn bounds(&self, a: f64, b: f64, orders: usize) -> [f64; ORDERS] {
        let mut bounds = self.swing.map_or([0.0; ORDERS], |swing| swing.bounds(a, b, orders));
        if self.glides() {
            let mut term = self.amplitude_at(a).abs();
            for bound in bounds.iter_mut().take(orders.min(ORDERS)) {
                term = finite(term * self.rate);
                *bound = finite(*bound + term);
            }
        }
        bounds[0] = finite(bounds[0] + self.slope.abs());
        bounds
    }
}

/// How far the rates' key has gone from the start of a way ([`Key::gone`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Gone {
    /// The samples from the start.
    samples: f64,
    /// By how many keys it has moved.
    keys: f64,
    /// The integral of that over the samples.
    sum: f64,
}

/// The most octaves that a speed goes through along a way under the exponential law
/// ([`Pace::along`]), as many as a power of two of binary64 takes.
const OCTAVES: f64 = 1000.0;

/// The speed of a segment along a way of the rates' key on which ρ has no corner (MATH
/// §4.7): there ρ is linear in the key under the dx7 law, and its logarithm under the
/// exponential one, so that the progress from the way's start follows in closed form from
/// how far the key has gone, which is the same for every operator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pace {
    /// `eg.rate_law`.
    law: RateLaw,
    /// The progress a sample at the way's start, ρ/fₑ.
    step: f64,
    /// What a key adds to it under the dx7 law, and the octaves of ρ a key under the
    /// exponential one.
    rise: f64,
    /// The largest progress a sample on the way.
    pub(crate) most: f64,
}

impl Pace {
    /// One that makes no progress.
    pub(crate) const NONE: Self = Self {
        law: RateLaw::Dx7,
        step: 0.0,
        rise: 0.0,
        most: 0.0,
    };

    /// The pace of a segment's rates along a key, and for how many samples from the key's
    /// start on, `length` at the most, it holds: up to the key's turn, or 2⁻³⁰ of a key
    /// before the first corner of ρ. None where the LFO swings the key; where a glide
    /// moves it under the exponential law, whose progress has no closed form; where ρ
    /// lies at its largest number, which holds it; and under the exponential law, whose
    /// speeds are the way's first times powers of two, where one of its ends' is no normal
    /// number or they lie more than [`OCTAVES`] apart.
    ///
    /// The rise is that between the way's two ends, each speed within ε of itself
    /// ([`Rates::step`]): what it adds where the key has gone a part of the way lies
    /// within that part of 2ε of the larger speed.
    pub(crate) fn along(rates: &Rates, key: &Key, length: f64) -> Option<(Self, f64)> {
        if key.swing.is_some() || key.glides() && rates.law == RateLaw::Exponential {
            return None;
        }
        let length = key.turn(length).unwrap_or(length);
        let (from, to) = (key.at(0.0), key.at(length));
        let clear = match knot(rates, from, to) {
            None => length,
            Some(corner) => {
                let early = corner - EARLY.copysign(to - from);
                if (early > from) == (to > from) {
                    crossing(key, early, 0.0, length)
                } else {
                    0.0
                }
            }
        };
        let rate = [from, key.at(clear)].map(|key| rates.q(key));
        let [step, last] = rate.map(|rate| rates.step_of(rate));
        let most = step.at_least(last);
        if most >= rates.fastest() {
            return None;
        }
        let risen = match rates.law {
            RateLaw::Dx7 => last - step,
            RateLaw::Exponential => (rate[1] - rate[0]) / 4.0,
        };
        let normal = step.at_most(last) >= f64::MIN_POSITIVE;
        if rates.law == RateLaw::Exponential && !(normal && risen.abs() <= OCTAVES) {
            return None;
        }
        let keys = key.gone(clear).keys;
        let rise = if keys == 0.0 { 0.0 } else { risen / keys };
        let pace = Self {
            law: rates.law,
            step,
            rise,
            most,
        };
        rise.is_finite().then_some((pace, clear))
    }

    /// The progress from the way's start to where the key has gone so far, and the
    /// progress a sample there: under the dx7 law ρ₀τ + r∫(kᴿ − kᴿ(0)) and ρ₀ + r(kᴿ −
    /// kᴿ(0)), whose terms, ρ varying by less than an octave between two corners, cancel
    /// by less than a half; under the exponential one ρ₀∫2^(r(kᴿ − kᴿ(0))) dτ along a
    /// line ([`linear_increment`]) and ρ₀2^(r(kᴿ − kᴿ(0))). Within 3ε and 30u of
    /// themselves, ε the bound of [`Rates::step`], however long the way.
    pub(crate) fn over(&self, gone: &Gone) -> (f64, f64) {
        let moved = finite(self.rise * gone.keys);
        match self.law {
            RateLaw::Dx7 => (
                finite(self.step.mul_add(gone.samples, finite(self.rise * gone.sum))),
                finite(self.step + moved),
            ),
            RateLaw::Exponential => (
                linear_increment(finite(self.step * gone.samples), 0.0, moved, 1.0),
                finite(self.step * exp2(moved)),
            ),
        }
    }
}

/// A segment's rates (MATH §4.1): its rate R and the operator's rate scaling
/// KRS, with `eg.clock_hz`, `eg.rate_law` and the engine's rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    /// R, of the segment's stage.
    pub rate: f64,
    /// KRS.
    pub sensitivity: f64,
    /// `eg.clock_hz`.
    pub clock_hz: f64,
    /// `eg.rate_law`.
    pub law: RateLaw,
    /// The engine's rate fₑ.
    pub sample_rate: f64,
}

/// The keys between two of ρ's corners (MATH §4.7): from a whole key to the
/// next, between which q is linear, and under the dx7 law those at which q lies
/// from 4m to 4m + 4, between which ρ is linear in it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cell {
    /// The whole key.
    ramp: f64,
    /// m.
    quarter: f64,
}

impl Rates {
    /// q at a key, as [`super::rate`] gives it.
    fn q(&self, key: f64) -> f64 {
        rate(self.rate, self.sensitivity, key)
    }

    /// The progress a sample at a key, ρ(q)/fₑ: [`super::speed`]'s error, 2.5u
    /// relatively under the dx7 law and 2.86u under the exponential, a
    /// quarter of q's error more relatively, the speed's slope in q being at
    /// most a quarter of the speed, and u for the quotient.
    #[must_use]
    pub fn step(&self, key: f64) -> f64 {
        self.step_of(self.q(key))
    }

    /// The progress a sample at a key, as [`Rates::step`] gives it, with its
    /// slope in time at an instant at which the key moves at a slope of so many
    /// keys a sample (MATH §4.1, §4.7, §10.10), on the side after the instant
    /// or, where `before` is set, on the side before it: ρ's slope in q times
    /// q's in the key times the key's, over fₑ. q is linear between whole
    /// keys, and ρ under the dx7 law between multiples of 4 of q, C·2^m/4 its
    /// slope from 4m to 4m + 4; at a whole key or a multiple of 4 itself each
    /// slope is the one toward which the key goes after the instant, and the
    /// one from which it comes before it. Under the exponential law ρ's slope
    /// is ρ·ln 2/4. A key that holds still leaves the step still.
    ///
    /// q's slope is the difference of its values at two whole keys, within
    /// 24uM of itself where those lie within M (their 12uM each); ρ's under the
    /// dx7 law a difference of two speeds, 2^m C and 2^(m+1) C each within u,
    /// exact where they are normal, so within 4.5u; under the exponential law
    /// ρ's error and two roundings; the products and the quotient a rounding
    /// each.
    #[must_use]
    pub fn step_jet(&self, key: f64, slope: f64, before: bool) -> (f64, f64) {
        let q = self.q(key);
        let step = self.step_of(q);
        if slope == 0.0 {
            return (step, 0.0);
        }
        let whole = key.floor();
        // The side on which the key lies above its value there, where it moves
        // up on the side after and down on the side before.
        let above = (slope > 0.0) != before;
        let ramp = if key - whole <= 0.0 && !above {
            whole - 1.0
        } else {
            whole
        };
        let rise = self.rise(ramp);
        let quarter = (q / 4.0).floor();
        let falls = if above { rise < 0.0 } else { rise > 0.0 };
        let quarter = if q - 4.0 * quarter <= 0.0 && falls {
            quarter - 1.0
        } else {
            quarter
        };
        (step, self.step_slope(Cell { ramp, quarter }, q, slope))
    }

    /// q's rise from a whole key to the next, its slope between them.
    fn rise(&self, ramp: f64) -> f64 {
        finite(self.q(ramp + 1.0) - self.q(ramp))
    }

    /// The cell that holds a key within it, between two corners of ρ.
    fn cell(&self, inside: f64) -> Cell {
        Cell {
            ramp: inside.floor(),
            quarter: (self.q(inside) / 4.0).floor(),
        }
    }

    /// The slope in time of the progress a sample on a cell, where q is `q` and
    /// the key moves at a slope of so many keys a sample ([`Rates::step_jet`]).
    fn step_slope(&self, cell: Cell, q: f64, slope: f64) -> f64 {
        let moving = finite(self.rise(cell.ramp) * slope);
        if moving == 0.0 {
            return 0.0;
        }
        let speed_slope = match self.law {
            RateLaw::Dx7 => {
                let start = 4.0 * cell.quarter;
                let [low, high] = [start, start + 4.0].map(|q| speed(q, self.clock_hz, self.law));
                finite(high - low) / 4.0
            }
            RateLaw::Exponential => finite(speed(q, self.clock_hz, self.law) * (LN_2 / 4.0)),
        };
        finite(finite(speed_slope * moving) / self.sample_rate)
    }

    /// The progress a sample at the fastest speed, binary64's largest finite number, at
    /// which one beyond it is taken (MATH §4.1, §0.5).
    fn fastest(&self) -> f64 {
        finite(f64::MAX / self.sample_rate)
    }

    /// The progress a sample at a q.
    fn step_of(&self, q: f64) -> f64 {
        finite(speed(q, self.clock_hz, self.law) / self.sample_rate)
    }

    /// Whether q's slope in the key changes at a whole key: its differences on
    /// either side differ.
    fn bends(&self, whole: f64) -> bool {
        let (below, at, above) = (self.q(whole - 1.0), self.q(whole), self.q(whole + 1.0));
        finite(finite(above - at) - finite(at - below)) != 0.0
    }

    /// The whole m whose 4m are corners of ρ under the dx7 law where ρ is
    /// finite and above 0 around them: from −1077 − log₂ C to 1025 − log₂ C, C
    /// = `eg.clock_hz`/4096, a step beyond the speeds that binary64 holds on
    /// either side, where ρ holds still at 0 or at its largest finite number.
    fn multiples(&self) -> (f64, f64) {
        let log = log2(self.clock_hz / 4096.0);
        ((-1077.0 - log).ceil(), (1025.0 - log).floor())
    }
}

/// The first key strictly beyond `start` toward `to`, on the ramp from the
/// whole key `ramp` to the next, at which q crosses a multiple of 4 (MATH
/// §4.7), where ρ is finite and above 0: 4m's key on the ramp, ramp + (4m −
/// q(ramp))/(q(ramp + 1) − q(ramp)), q being linear on it; none where q holds
/// still on it or crosses none before `to`.
fn quarter(rates: &Rates, ramp: f64, start: f64, to: f64) -> Option<f64> {
    let (low, high) = (rates.q(ramp), rates.q(ramp + 1.0));
    let slope = finite(high - low);
    if slope == 0.0 {
        return None;
    }
    let up = to > start;
    let end = if up { to.at_most(ramp + 1.0) } else { to.at_least(ramp) };
    let (from_q, to_q) = (rates.q(start), rates.q(end));
    let rising = to_q > from_q;
    let (least, most) = rates.multiples();
    let mut m = if rising {
        ((from_q / 4.0).floor() + 1.0).at_least(least)
    } else {
        ((from_q / 4.0).ceil() - 1.0).at_most(most)
    };
    // A start at a crossing that rounds before it takes the next multiple.
    for _ in 0..2 {
        if !(least..=most).contains(&m) || (rising && 4.0 * m >= to_q) || (!rising && 4.0 * m <= to_q) {
            return None;
        }
        let key = finite(ramp + finite(4.0 * m - low) / slope);
        if (up && key > start && key < to) || (!up && key < start && key > to) {
            return Some(key);
        }
        m += if rising { 1.0 } else { -1.0 };
    }
    None
}

/// The first key strictly beyond `from` toward `to`, strictly before `to`, at
/// which ρ has a corner as a function of the key (MATH §4.7): a whole key
/// from 23 to 114 at which q's slope changes, and, under the dx7 law, a key
/// at which q crosses a multiple of 4 while ρ is finite and above 0 around it;
/// none where there is none. q holds still below 23 and above 114, and a scan
/// passes at most the 92 ramps between them.
fn knot(rates: &Rates, from: f64, to: f64) -> Option<f64> {
    if to - from == 0.0 {
        return None;
    }
    let up = to > from;
    let (low, high) = if up { (from, to) } else { (to, from) };
    if high <= LOWEST || low >= HIGHEST {
        return None;
    }
    let quarters = rates.law == RateLaw::Dx7;
    let (mut start, mut ramp) = if up {
        if from < LOWEST - 1.0 {
            (LOWEST - 1.0, LOWEST - 1.0)
        } else {
            (from, from.floor())
        }
    } else if from > HIGHEST + 1.0 {
        (HIGHEST + 1.0, HIGHEST)
    } else {
        (from, from.ceil() - 1.0)
    };
    loop {
        if quarters
            && (LOWEST..HIGHEST).contains(&ramp)
            && let Some(key) = quarter(rates, ramp, start, to)
        {
            return Some(key);
        }
        let whole = if up { ramp + 1.0 } else { ramp };
        if (up && whole >= to) || (!up && whole <= to) {
            return None;
        }
        if (LOWEST..=HIGHEST).contains(&whole) && rates.bends(whole) {
            return Some(whole);
        }
        if (up && whole >= HIGHEST) || (!up && whole <= LOWEST) {
            return None;
        }
        start = whole;
        ramp += if up { 1.0 } else { -1.0 };
    }
}

/// The instant within [a, b] at which a monotone kᴿ reaches a key between its
/// values there: (K − kᴿ(0))/b where kᴿ is a line, and by Newton's
/// iteration within the bracket [a, b] where a glide or the LFO moves it,
/// bisecting where a step leaves the bracket, until the bracket is one of
/// binary64's steps or kᴿ there rounds to the key. The line's instant rounds
/// within u of the difference and u of the quotient; the iteration's lies
/// within the bracket at its end, where kᴿ lies within its own error of the
/// key.
pub(crate) fn crossing(key: &Key, target: f64, a: f64, b: f64) -> f64 {
    if !key.glides() && key.swing.is_none() {
        let offset = if key.glide == 0.0 { 0.0 } else { key.glide };
        return (finite(target - finite(key.key + offset)) / key.slope).clamp(a, b);
    }
    let rising = key.at(b) > key.at(a);
    let (mut low, mut high) = (a, b);
    let mut samples = f64::midpoint(a, b);
    for _ in 0..SEARCH {
        let error = key.at(samples) - target;
        if error == 0.0 {
            return samples;
        }
        if (error < 0.0) == rising {
            low = samples;
        } else {
            high = samples;
        }
        let middle = f64::midpoint(low, high);
        if middle <= low || middle >= high {
            break;
        }
        let next = samples - error / key.derivative(samples);
        samples = if next > low && next < high { next } else { middle };
    }
    f64::midpoint(low, high)
}

/// The mean of e^(−σ) over σ from 0 to x ≥ 0, F(x) = (1 − e⁻ˣ)/x, 1 at 0:
/// below 2⁻³⁰ 1 − x/2, within 1.002u, and above −exp2m1(−x log₂ e)/x, within
/// 4.24u relatively.
fn mean_of_falling(x: f64) -> f64 {
    if x < SMALL {
        (-0.5_f64).mul_add(x, 1.0)
    } else {
        -exp2m1(-x * LOG2_E) / x
    }
}

/// H(x) = (x − 1 + e⁻ˣ)/x² = (1 − F(x))/x for x ≥ 0, 1/2 at 0: below 1/2 its
/// series Σ (−x)ⁿ/(n + 2)! to n = 17, whose truncation lies below u/2⁴⁰ and
/// whose roundings, Horner's, within 2u relatively; above, (x + exp2m1(−x
/// log₂ e))/x², whose difference loses at most 3 bits of exp2m1's 0.62 ulp:
/// within 8u relatively.
fn second_mean(x: f64) -> f64 {
    /// 1/(n + 2)! for n from 0 to 17.
    const TERMS: [f64; 18] = {
        let (mut terms, mut factorial, mut next, mut n) = ([0.0; 18], 1.0, 2.0, 0);
        while n < terms.len() {
            factorial *= next;
            terms[n] = 1.0 / factorial;
            next += 1.0;
            n += 1;
        }
        terms
    };
    if x < 0.5 {
        TERMS.iter().rev().fold(0.0, |sum, term| (-x).mul_add(sum, *term))
    } else {
        (x + exp2m1(-x * LOG2_E)) / (x * x)
    }
}

/// The mean place of kᴿ on a stretch [a, b] where a glide moves it, the
/// share m of its rise at which ρ is taken on average: ∫(kᴿ − kᴿ(a)) dτ
/// over the stretch divided by the stretch's length and kᴿ's change on it,
/// (b/2 − g₀ρH(x))/(b − g₀ρF(x)), x = ρ(b − a) and g₀ the glide's
/// amplitude at a, 1/2 without a glide; held from 0 to 1, as kᴿ is monotone
/// on the stretch, and 1/2 where kᴿ does not change. Each factor within a
/// few u relatively: m within 16u.
fn mean_place(key: &Key, a: f64, b: f64) -> f64 {
    if !key.glides() {
        return 0.5;
    }
    let x = key.rate * (b - a);
    let left = finite(key.rate * key.amplitude_at(a));
    let above = (-left).mul_add(second_mean(x), key.slope / 2.0);
    let below = (-left).mul_add(mean_of_falling(x), key.slope);
    let mean = above / below;
    if mean.is_finite() { mean.clamp(0.0, 1.0) } else { 0.5 }
}

/// What a walk over a stretch of a piece leaves: the walk going on past it,
/// the target reached within it, or the budget spent.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Taken {
    /// On to the next stretch.
    On,
    /// The target reached, or the piece's end.
    At(Reach),
    /// The budget spent.
    Spent,
}

/// Where a piece's progress reaches a target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reach {
    /// At so many samples into the piece.
    Within(f64),
    /// Not within the piece, whose whole progress is this, below the target.
    Beyond(f64),
}

/// The law of a segment's progress over a piece: its rates and its key.
#[derive(Clone, Copy)]
struct Law<'a> {
    rates: &'a Rates,
    key: &'a Key,
}

impl Law<'_> {
    /// The bounds of the derivatives of ln ρ(kᴿ(τ)) on a stretch [a, b] under
    /// the exponential law, where ln ρ is ln 2·q′·kᴿ/4 and its constant: the
    /// line's slope, the glide's ρᵏ·|g₀| and the swing's ([`Key::bounds`]),
    /// times ln 2·|q′|/4.
    fn bounds(&self, a: f64, b: f64, slope: f64, orders: usize) -> [f64; ORDERS] {
        let factor = finite(LN_2 * slope.abs() / 4.0);
        if self.key.swing.is_some() {
            return self.key.bounds(a, b, orders).map(|bound| finite(bound * factor));
        }
        let mut bounds = [0.0; ORDERS];
        let mut term = self.key.amplitude_at(a).abs();
        for bound in bounds.iter_mut().take(orders.min(ORDERS)) {
            term = finite(term * self.key.rate);
            *bound = term;
        }
        bounds[0] = finite(bounds[0] + self.key.slope.abs());
        bounds.map(|bound| finite(bound * factor))
    }

    /// q's slope in the key on a stretch between ρ's corners: q's difference
    /// across the ramp that holds the stretch's middle key, 0 outside 23 to
    /// 114, where q holds still.
    fn q_slope(&self, key_a: f64, key_b: f64) -> f64 {
        let middle = f64::midpoint(key_a, key_b);
        if !(LOWEST..HIGHEST).contains(&middle) {
            return 0.0;
        }
        let whole = middle.floor();
        finite(self.rates.q(whole + 1.0) - self.rates.q(whole))
    }

    /// The progress over the stretch [a, b] of the piece, on which ρ has no
    /// corner, from kᴿ's values at its ends, `sized` the rule's sizing and q′
    /// there as [`Law::sized`] gives them.
    ///
    /// Under the dx7 law ρ is linear in kᴿ there, and the progress is
    /// (b − a)·(ρ₀ + m·(ρ₁ − ρ₀)), m kᴿ's mean place ([`mean_place`]),
    /// 1/2 for a line: the trapezoid's; where the LFO moves kᴿ, it is (b − a)
    /// times ρ at kᴿ's mean over the stretch ([`Key::mean`]), the same where ρ
    /// is affine in kᴿ. Under the exponential law it is
    /// ρ₀∫2^((q₁ − q₀)τ/(4(b − a))) dτ where kᴿ is a line, in closed form
    /// (`linear_increment`), and with a glide or the LFO the rule on its parts
    /// at q′(kᴿ − kᴿ(a))/4 octaves of ρ; and no more than at the fastest speed that ρ takes.
    fn integral(&self, a: f64, b: f64, key_a: f64, key_b: f64, sized: Option<(Sizing, f64)>) -> f64 {
        let length = b - a;
        let (rho_a, q_a) = {
            let q = self.rates.q(key_a);
            (self.rates.step_of(q), q)
        };
        let fastest = self.rates.fastest();
        if rho_a >= fastest && self.rates.step(key_b) >= fastest {
            // At the fastest speed at both ends, and so between them.
            return finite(fastest * length);
        }
        let progress = match self.rates.law {
            RateLaw::Dx7 if self.key.swing.is_some() => finite(self.rates.step(self.key.mean(a, b)) * length),
            RateLaw::Dx7 => {
                let rho_b = self.rates.step(key_b);
                let mean = mean_place(self.key, a, b);
                finite(mean.mul_add(finite(rho_b - rho_a), rho_a) * length)
            }
            RateLaw::Exponential if !self.key.glides() && self.key.swing.is_none() => {
                let q_b = self.rates.q(key_b);
                let rise = finite(q_b - q_a) / 4.0;
                let slope = rise / length;
                if slope.is_finite() {
                    linear_increment(rho_a, 0.0, slope, length)
                } else {
                    // A stretch so short that ρ's slope over it leaves
                    // binary64, or of no length: the same integral with the
                    // stretch as the unit of time, ρ₀(b − a)·∫₀¹ 2^(Δτ) dτ,
                    // Δ = (q₁ − q₀)/4 the octaves that ρ moves (MATH §0.5).
                    linear_increment(finite(rho_a * length), 0.0, rise, 1.0)
                }
            }
            RateLaw::Exponential => {
                let (sizing, q_slope) = sized.unwrap_or_else(|| self.sizing(a, b, key_a, key_b));
                self.rule(a, b, key_a, q_slope, sizing)
            }
        };
        // The forms go on beyond the fastest speed where ρ comes to it (MATH §0.5).
        progress.at_most(finite(fastest * length))
    }

    /// The rule's sizing on the stretch [a, b] and q′ there, where its
    /// progress takes the rule: under the exponential law with a glide or the
    /// LFO; none where it is in closed form.
    fn sized(&self, a: f64, b: f64, key_a: f64, key_b: f64) -> Option<(Sizing, f64)> {
        let ruled = matches!(self.rates.law, RateLaw::Exponential) && (self.key.glides() || self.key.swing.is_some());
        ruled.then(|| self.sizing(a, b, key_a, key_b))
    }

    /// The rule's sizing on the stretch [a, b] from the bounds of ln ρ's
    /// derivatives there, and q′.
    fn sizing(&self, a: f64, b: f64, key_a: f64, key_b: f64) -> (Sizing, f64) {
        let q_slope = self.q_slope(key_a, key_b);
        (sizing(|orders| self.bounds(a, b, q_slope, orders), b - a), q_slope)
    }

    /// The sizing's rule on its equal parts of [a, b], ρ₀·2^(q′(kᴿ − kᴿ(a))/4)
    /// at its instants, the parts' boundaries a + (b − a)j/n and their
    /// differences, which tile the stretch exactly, as a piece's parts do
    /// (`crate::pieces`).
    fn rule(&self, a: f64, b: f64, key_a: f64, q_slope: f64, sizing: Sizing) -> f64 {
        let length = b - a;
        let rho_a = self.rates.step(key_a);
        // A stretch whose parts the budget took has a count, and so has one
        // that starts where it does and ends before, whose bounds are its.
        let count = sizing.count().unwrap_or(1).max(1);
        let boundary = |index: u64| {
            if index >= count {
                length
            } else {
                length * count_f64(index) / count_f64(count)
            }
        };
        let (mut high, mut low) = (0.0, 0.0);
        for index in 0..count {
            let start = boundary(index);
            let part = boundary(index + 1) - start;
            let mut exponents = [0.0; quadrature::HIGHEST];
            let instants = gauss_instants(sizing.rule, part);
            for (exponent, instant) in exponents.iter_mut().zip(instants).take(sizing.rule.order()) {
                *exponent = q_slope * finite(self.key.at(a + start + instant) - key_a) / 4.0;
            }
            let increment = gauss_increment(rho_a, part, sizing.rule, &exponents[..sizing.rule.order()]);
            let (sum, error) = two_sum(high, increment);
            if sum.is_finite() {
                high = sum;
                low += error;
            } else {
                high = finite(sum);
                low = 0.0;
            }
        }
        finite(high + low)
    }

    /// The samples into the stretch [a, b] at which its progress reaches a
    /// target from 0 to the stretch's whole: a quadratic's root where ρ is
    /// linear in time, 2t/(ρ₀ + √(ρ₀² + 2ρ′t)), a logarithm where it is
    /// exponential, (t/ρ₀)·ln(1 + y)/y with y = t·c·ln 2/ρ₀, and elsewhere
    /// Newton's iteration within the bracket [0, b − a] on the stretch's
    /// progress, bisecting where a step leaves it, until the bracket is one
    /// of binary64's steps or the progress rounds to the target.
    fn solve(&self, a: f64, b: f64, key_a: f64, key_b: f64, target: f64) -> f64 {
        let length = b - a;
        if target <= 0.0 {
            return 0.0;
        }
        let rho_a = self.rates.step(key_a);
        if !self.key.glides() && self.key.swing.is_none() {
            let root = match self.rates.law {
                RateLaw::Dx7 => {
                    let slope = finite(self.rates.step(key_b) - rho_a) / length;
                    let square = rho_a * rho_a + 2.0 * finite(slope * target);
                    if square.is_finite() {
                        2.0 * target / (rho_a + square.at_least(0.0).sqrt())
                    } else {
                        // ρ₀² or 2ρ′t beyond binary64: the same root with ρ₀
                        // taken out of the square root (MATH §0.5).
                        let ratio = finite(finite(slope / rho_a) * finite(target / rho_a));
                        2.0 * (target / rho_a) / (1.0 + 2.0_f64.mul_add(ratio, 1.0).at_least(0.0).sqrt())
                    }
                }
                RateLaw::Exponential => {
                    let fastest = self.rates.fastest();
                    let c = if rho_a >= fastest && self.rates.step(key_b) >= fastest {
                        // ρ held at both ends, and so between them.
                        0.0
                    } else {
                        finite(self.rates.q(key_b) - self.rates.q(key_a)) / 4.0 / length
                    };
                    let y = finite(target * c * LN_2) / rho_a;
                    let share = if y.abs() < SMALL {
                        (-0.5_f64).mul_add(y, 1.0)
                    } else {
                        log2p1(y) * LN_2 / y
                    };
                    target / rho_a * share
                }
            };
            return if root.is_finite() {
                root.clamp(0.0, length)
            } else {
                length
            };
        }
        let (mut low, mut high) = (0.0, length);
        let mut samples = (target / rho_a).clamp(0.0, length);
        for _ in 0..SEARCH {
            let at = a + samples;
            let key_at = self.key.at(at);
            let progress = self.integral(a, at, key_a, key_at, self.sized(a, at, key_a, key_at));
            let error = progress - target;
            if error == 0.0 {
                return samples;
            }
            if error < 0.0 {
                low = samples;
            } else {
                high = samples;
            }
            let middle = f64::midpoint(low, high);
            if middle <= low || middle >= high {
                break;
            }
            let next = samples - error / self.rates.step(self.key.at(at));
            samples = if next > low && next < high { next } else { middle };
        }
        f64::midpoint(low, high)
    }
}

/// A stretch of a piece of the rates' key on which ρ has no corner, as a walk
/// of a segment's progress over the piece takes it (MATH §4.7, §10.10): from an
/// instant to a later one, both in samples from the piece's start, with the
/// progress that the segment has made over the piece by each. It ends where ρ
/// has its next corner, where a glide turns the key, where the piece ends, or
/// where the segment does, its progress reaching the walk's target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    /// Its start.
    pub start: f64,
    /// Its end.
    pub end: f64,
    /// The progress made over the piece by its start, as the walk's sums have
    /// it.
    pub made: f64,
    /// The progress made by its end: the walk's sums' or the target.
    pub done: f64,
    /// The segment's rates.
    rates: Rates,
    /// The piece's key.
    key: Key,
    /// Where the law on it ends, at or after its end.
    bound: f64,
    /// kᴿ at its start and at its bound, a corner's own key where one lies there.
    keys: (f64, f64),
}

impl Stretch {
    /// The law of the progress on it.
    const fn law(&self) -> Law<'_> {
        Law {
            rates: &self.rates,
            key: &self.key,
        }
    }

    /// The progress made over the piece by an instant from its start to its end:
    /// what was made by its start and its own up to there, as the walk computes a
    /// stretch's ([`advance`]), within its error there and u more.
    #[must_use]
    pub fn progress(&self, samples: f64) -> f64 {
        if samples <= self.start {
            return self.made;
        }
        if samples >= self.end {
            return self.done;
        }
        let (law, key) = (self.law(), self.key.at(samples));
        let sized = law.sized(self.start, samples, self.keys.0, key);
        finite(self.made + law.integral(self.start, samples, self.keys.0, key, sized)).at_most(self.done)
    }

    /// The instant from its start to its end at which the progress over the
    /// piece reaches a value from what was made by its start to what by its end,
    /// as the walk finds a target's ([`advance`]).
    #[must_use]
    pub fn reaches(&self, progress: f64) -> f64 {
        let left = finite(progress - self.made);
        let samples = self.law().solve(self.start, self.bound, self.keys.0, self.keys.1, left);
        finite(self.start + samples).at_most(self.end)
    }

    /// kᴿ at an instant from its start to its end, with its slope a sample
    /// there.
    #[must_use]
    pub fn key_at(&self, samples: f64) -> (f64, f64) {
        (self.key.at(samples), self.key.derivative(samples))
    }

    /// The progress a sample at an instant from its start to its end, as
    /// [`Rates::step`] gives it at kᴿ there, with its slope in time by the
    /// stretch's own law (MATH §4.1, §10.10), as [`Rates::step_jet`] gives it
    /// between two corners: the cell of ρ is the one that holds the key midway
    /// between those at its start and its bound, so that at either end the slope
    /// is the stretch's, whichever side of a corner the key there rounds to.
    #[must_use]
    pub fn step(&self, samples: f64) -> (f64, f64) {
        let (key, slope) = self.key_at(samples);
        let q = self.rates.q(key);
        let moving = if slope == 0.0 {
            0.0
        } else {
            self.rates.step_slope(self.cell(), q, slope)
        };
        (self.rates.step_of(q), moving)
    }

    /// The cell of ρ on it.
    fn cell(&self) -> Cell {
        self.rates.cell(f64::midpoint(self.keys.0, self.keys.1))
    }

    /// The largest progress a sample between two instants of it, or a bound of
    /// it, and a bound of its slope in time there. ρ rises with q, which is
    /// linear in kᴿ on it. Without a swing kᴿ is monotone on it, and the slope of
    /// a line with a glide lies between those at the two, so that the largest lie
    /// at one of them each; with one, kᴿ lies within M·L²/8 of the line between
    /// its values at the two, M a bound of |kᴿ″| and L the samples between them,
    /// so that q passes its larger value there by that times q′ at most, and |kᴿ′|
    /// has a bound of its own.
    #[must_use]
    pub fn largest(&self, a: f64, b: f64) -> (f64, f64) {
        let [(first, slope), (last, other)] = [a, b].map(|samples| self.key_at(samples));
        let mut q = self.rates.q(first).at_least(self.rates.q(last));
        let mut moved = slope.abs().at_least(other.abs());
        let cell = self.cell();
        if self.key.swing.is_some() {
            let span = b - a;
            let reach = finite(finite(self.key.curvature(a, b) * span) * span) / 8.0;
            q = finite(q + finite(self.rates.rise(cell.ramp).abs() * reach));
            moved = finite(self.key.bounds(a, b, 1)[0] * MARGIN);
        }
        let slope = if moved == 0.0 {
            0.0
        } else {
            self.rates.step_slope(cell, q, moved).abs()
        };
        (self.rates.step_of(q), slope)
    }
}

/// What a walk over a piece of a key takes its stretches by (MATH §4.7, §10.10):
/// a law in the key, at whose corners the walk splits the piece, and what is
/// made of each stretch between two of them.
trait Walker<'a> {
    /// The piece's key.
    fn key(&self) -> &'a Key;

    /// The first corner of the law strictly beyond a key toward another, and
    /// strictly before it.
    fn corner(&self, from: f64, to: f64) -> Option<f64>;

    /// Takes the stretch [start, end] of the piece, on which the law has no
    /// corner, the key there from `key_start` to `key_stop`.
    fn take(&mut self, span: (f64, f64), keys: (f64, f64)) -> Taken;

    /// Takes a part of the budget for what is no stretch, a halving or a corner that the key
    /// passes in no time, false where none is left.
    fn spend(&mut self) -> bool;

    /// The stretch [a, b] of the piece, on which the key is monotone, split at
    /// the keys where the law has a corner (MATH §4.7) and each part taken
    /// ([`Walker::take`]). Where the key arrives at a corner, or at the end, as soon as at
    /// the corner before, no stretch lies between the two, and it takes a part of the budget
    /// by itself ([`Walker::spend`]), so that the walk ends whatever the key and the law's
    /// corners are.
    fn through(&mut self, a: f64, b: f64) -> Taken {
        let key = self.key();
        let (mut start, mut key_start) = (a, key.at(a));
        let key_end = key.at(b);
        loop {
            let corner = self.corner(key_start, key_end);
            let (end, key_stop) = match corner {
                Some(corner) => (crossing(key, corner, start, b), corner),
                None => (b, key_end),
            };
            if end > start {
                let taken = self.take((start, end), (key_start, key_stop));
                if taken != Taken::On {
                    return taken;
                }
            } else if !self.spend() {
                return Taken::Spent;
            }
            if corner.is_none() {
                return Taken::On;
            }
            start = end;
            key_start = key_stop;
        }
    }

    /// A piece on which the LFO moves the key (MATH §4.7), from its start on,
    /// halved until each stretch [a, b] either holds no corner of the law within
    /// the key's range there, taken whole, or has the key monotone, taken through
    /// its corners: the key lies within M·L²/8 of the line between its values at
    /// the ends, M ([`Key::curvature`]) bounding |k″| and L = b − a, and that
    /// reach less the key's own rounding ([`Key::tolerance`]) widens their range;
    /// and k′ does not vanish on [a, b] where |k′| at the middle exceeds M·L,
    /// twice what M lets it lose there, which covers its roundings. A range that
    /// passes a corner by no more than the key's rounding is so taken as holding
    /// none, which moves what the law gives there as an error of twice that
    /// rounding in the key would. Each halving takes a part of the budget, and a
    /// stretch halved [`HALVINGS`] times is taken as monotone.
    fn sweep(&mut self, length: f64) -> Taken {
        let key = self.key();
        let mut ends = [0.0; HALVINGS];
        let mut depth = 0;
        let (mut a, mut b) = (0.0, length);
        loop {
            let (key_a, key_b) = (key.at(a), key.at(b));
            let span = b - a;
            let curvature = key.curvature(a, b);
            let chord = finite(finite(curvature * span) * span) / 8.0;
            let reach = (chord - key.tolerance(key_a, key_b, a, b)).at_least(0.0);
            let (low, high) = (
                finite(key_a.at_most(key_b) - reach),
                finite(key_a.at_least(key_b) + reach),
            );
            let taken = if self.corner(low, high).is_none() {
                self.take((a, b), (key_a, key_b))
            } else if depth >= HALVINGS || key.derivative(f64::midpoint(a, b)).abs() > finite(curvature * span) {
                self.through(a, b)
            } else {
                if !self.spend() {
                    return Taken::Spent;
                }
                ends[depth] = b;
                depth += 1;
                b = f64::midpoint(a, b);
                continue;
            };
            if taken != Taken::On || depth == 0 {
                return taken;
            }
            depth -= 1;
            a = b;
            b = ends[depth];
        }
    }

    /// The piece of so many samples, its stretches taken in their order until one
    /// is the last: as [`Walker::sweep`] takes them where the LFO moves the key,
    /// and else on either side of the instant at which a glide turns it
    /// ([`Key::turn`]), where the key is monotone.
    fn over(&mut self, length: f64) -> Taken {
        let key = self.key();
        if key.swing.is_some() {
            return self.sweep(length);
        }
        let turn = key.turn(length).unwrap_or(length);
        for (a, b) in [(0.0, turn), (turn, length)] {
            if b <= a {
                continue;
            }
            let taken = self.through(a, b);
            if taken != Taken::On {
                return taken;
            }
        }
        Taken::On
    }
}

/// A walk over a piece: its law, its progress so far as a sum and what the sums
/// have rounded away, the budget of parts it spends, and what it shows each
/// stretch that it takes, if anything.
struct Walk<'a, 'b> {
    law: Law<'a>,
    /// The piece's length in samples.
    length: f64,
    /// The progress at which it ends, where it is given one.
    target: Option<f64>,
    high: f64,
    low: f64,
    budget: &'a mut Budget,
    visit: Option<&'b mut dyn FnMut(&Stretch)>,
}

impl Walk<'_, '_> {
    /// Shows a stretch that it has taken, where anything takes them.
    fn show(&mut self, stretch: &Stretch) {
        if let Some(visit) = self.visit.as_mut() {
            visit(stretch);
        }
    }
}

impl<'a> Walker<'a> for Walk<'a, '_> {
    fn key(&self) -> &'a Key {
        self.law.key
    }

    fn corner(&self, from: f64, to: f64) -> Option<f64> {
        knot(self.law.rates, from, to)
    }

    fn spend(&mut self) -> bool {
        self.budget.take_part()
    }

    /// The stretch taken into the progress: the budget spent where it does not
    /// hold its parts, and where its progress reaches the target, the instant in
    /// the piece at which it does.
    fn take(&mut self, (start, end): (f64, f64), (key_start, key_stop): (f64, f64)) -> Taken {
        let law = self.law;
        let sized = law.sized(start, end, key_start, key_stop);
        let paid = match sized {
            Some((sizing, _)) => self.budget.take_sizing(sizing).is_some(),
            None => self.budget.take_part(),
        };
        if !paid {
            return Taken::Spent;
        }
        let progress = law.integral(start, end, key_start, key_stop, sized);
        let done = finite(self.high + self.low);
        let stretch = Stretch {
            start,
            end,
            made: done,
            done,
            rates: *law.rates,
            key: *law.key,
            bound: end,
            keys: (key_start, key_stop),
        };
        if let Some(target) = self.target
            && finite(done + progress) >= target
        {
            let left = finite(target - done).at_least(0.0);
            let samples = law.solve(start, end, key_start, key_stop, left);
            let reached = finite(start + samples).at_most(self.length);
            self.show(&Stretch {
                end: reached,
                done: target,
                ..stretch
            });
            return Taken::At(Reach::Within(reached));
        }
        let (sum, error) = two_sum(self.high, progress);
        if sum.is_finite() {
            self.high = sum;
            self.low += error;
        } else {
            self.high = finite(sum);
            self.low = 0.0;
        }
        self.show(&Stretch {
            done: finite(self.high + self.low),
            ..stretch
        });
        Taken::On
    }
}

/// The progress of a segment over a piece of `length` samples on which its
/// rates' key moves as `key` says (MATH §4.7): ∫ρ(kᴿ(τ))/fₑ dτ over the
/// piece, or, given a target, the progress left in the segment, the instant
/// at which the progress reaches it, where the segment ends; none where the
/// piece would take more parts than the budget leaves, which it spends, each
/// stretch between two of ρ's corners one, each halving and each corner passed
/// in no time one, and under the exponential law with a glide or a swing each of
/// the n-point rule's parts on it n/3.
///
/// The piece is split at the instant at which a glide turns kᴿ ([`Key`]),
/// and each monotone stretch at the keys where ρ has a corner (MATH §4.7):
/// whole keys from 23 to 114 at which q's slope changes, and under the dx7 law
/// q's multiples of 4 while ρ is finite and above 0. The corners' instants
/// round within u of themselves, and as ρ is continuous there, a stretch's
/// bound moved by δ changes the progress by the second order of δ alone. On a
/// stretch, ρ at its ends lies within ε = 3.5u + δq/4 of itself relatively,
/// δq q's error ([`super::rate`]), and the progress within 2u + ε more of
/// the stretch's law at them, a line's trapezoid, and 16u·|ρ₁ − ρ₀|(b − a)
/// more where a glide moves kᴿ; the closed form of the exponential law within
/// 12u, and the n-point rule within (⌈n/2⌉ + 6.25)u, 14.25u at most, and its
/// truncation's 2⁻⁶⁰; and their sum,
/// kept by two-sums, within u of itself. A target's instant lies within the
/// progress's error over ρ there, beside the roundings of the root's formula,
/// a few u of it, or the search's bracket.
///
/// A piece with a swing is halved until each stretch either holds no corner
/// of ρ within kᴿ's range or has kᴿ monotone (`Walk::sweep`), the monotone
/// ones split at their corners as above. Under the dx7 law a stretch's
/// progress is then its length times ρ at kᴿ's mean there ([`Key`]'s mean),
/// within ε + 3u of itself relatively with |q′|/4 times the mean's error and
/// twice kᴿ's rounding, by which a stretch may pass a corner, beside it; and
/// under the exponential law the rule's, within ε + 15.25u + 2⁻⁶⁰ with ln 2·|q′|/4
/// times twice kᴿ's rounding at the rule's instants and twice that by which a
/// stretch may pass a corner: a relative bound that holds whatever stretches
/// the halving takes.
pub fn advance(rates: &Rates, key: &Key, length: f64, target: Option<f64>, budget: &mut Budget) -> Option<Reach> {
    walked(Law { rates, key }, length, target, budget, None)
}

/// The progress of a segment over a piece, as [`advance`] gives it,
/// calling `visit` with each stretch that it takes on the way, in their order,
/// each from the end of the one before; the last ends where the piece does, or
/// where the progress reaches the target. Where it gives none, it has shown
/// those that it had taken before the budget ran out.
pub fn advance_by(
    rates: &Rates,
    key: &Key,
    length: f64,
    target: Option<f64>,
    budget: &mut Budget,
    visit: &mut dyn FnMut(&Stretch),
) -> Option<Reach> {
    walked(Law { rates, key }, length, target, budget, Some(visit))
}

/// [`advance`], showing each stretch that it takes to `visit`, where it is
/// given.
fn walked(
    law: Law<'_>,
    length: f64,
    target: Option<f64>,
    budget: &mut Budget,
    visit: Option<&mut dyn FnMut(&Stretch)>,
) -> Option<Reach> {
    if length.is_nan() || length <= 0.0 {
        return Some(Reach::Beyond(0.0));
    }
    let mut walk = Walk {
        law,
        length,
        target,
        high: 0.0,
        low: 0.0,
        budget,
        visit,
    };
    match walk.over(length) {
        Taken::On => Some(Reach::Beyond(finite(walk.high + walk.low))),
        Taken::At(reach) => Some(reach),
        Taken::Spent => None,
    }
}

/// A walk over a piece of a key that shows its stretches between the corners of a
/// law in the key ([`split`]).
struct Splitting<'a, 'b, C, V> {
    key: &'a Key,
    corner: C,
    budget: &'b mut Budget,
    visit: V,
}

impl<'a, C: Fn(f64, f64) -> Option<f64>, V: FnMut((f64, f64), (f64, f64)) -> bool> Walker<'a>
    for Splitting<'a, '_, C, V>
{
    fn key(&self) -> &'a Key {
        self.key
    }

    fn corner(&self, from: f64, to: f64) -> Option<f64> {
        (self.corner)(from, to)
    }

    fn spend(&mut self) -> bool {
        self.budget.take_part()
    }

    fn take(&mut self, span: (f64, f64), keys: (f64, f64)) -> Taken {
        if self.budget.take_part() && (self.visit)(span, keys) {
            Taken::On
        } else {
            Taken::Spent
        }
    }
}

/// Splits a piece of a key, so many samples long, at the instants at which the key
/// crosses the corners of a law in it, `corner` the first of them strictly beyond
/// one key toward another and strictly before it, as [`advance`] splits a
/// segment's at the corners of ρ (MATH §4.7, §10.10): `visit` takes each stretch
/// between two of them, in samples from the piece's start, with the key at its
/// ends, a corner's own key where one lies there. False where the piece would
/// take more parts than the budget leaves, each stretch one, each halving one and
/// each corner passed in no time one, or where `visit` does not take a stretch.
pub fn split(
    key: &Key,
    length: f64,
    corner: impl Fn(f64, f64) -> Option<f64>,
    budget: &mut Budget,
    visit: impl FnMut((f64, f64), (f64, f64)) -> bool,
) -> bool {
    if length.is_nan() || length <= 0.0 {
        return true;
    }
    let mut walk = Splitting {
        key,
        corner,
        budget,
        visit,
    };
    walk.over(length) == Taken::On
}

#[cfg(test)]
mod tests {
    use core::f64::consts::LN_2;

    use keptone_math::{MinMax, log2};

    use super::{EARLY, Key, Pace, Rates, Reach, Swing, advance, knot};
    use crate::eg::RateLaw;
    use crate::pieces::{Budget, Shape};
    use crate::random;

    /// u = 2⁻⁵³, the unit roundoff of binary64.
    const U: f64 = f64::EPSILON / 2.0;

    /// The outputs of a `SplitMix64` generator, one after another.
    struct Random {
        seed: u64,
        drawn: u64,
    }

    impl Random {
        fn next(&mut self) -> u64 {
            self.drawn += 1;
            random::value(self.seed, self.drawn)
        }

        fn pick<T: Copy>(&mut self, of: &[T]) -> T {
            of[usize::try_from(self.next() % u64::try_from(of.len()).expect("a length")).expect("an index")]
        }

        fn within(&mut self, low: f64, high: f64) -> f64 {
            let unit = f64::from(u32::try_from(self.next() >> 32).expect("32 bits")) / 4_294_967_296.0;
            unit.mul_add(high - low, low)
        }
    }

    /// The share of itself within which a progress lies whose speeds are taken at q up to
    /// so much and at keys of so much: three times ε, 2.86u and a quarter of q's error, at
    /// most 12u of q's own magnitude and the slope of the rate scaling, KRS/7 of 1.6 a key,
    /// times the key's few u; and 30u.
    fn share(rates: &Rates, key: &Key) -> f64 {
        let reach = key.key.abs() + 5.0 * key.glide.abs() + 150.0;
        let q = rates.rate.abs() + rates.sensitivity.abs() * 5.0;
        3.0f64.mul_add(q, rates.sensitivity.abs() * reach).mul_add(3.0, 40.0) * U
    }

    /// The progresses of tests/data/progress.txt over a piece on which ρ has no corner and
    /// the key does not turn: the pace's closed form lies within the bound of the exact
    /// value that the walk's documented errors give, and its own share of it.
    #[test]
    fn a_pace_lies_within_its_bound_of_the_exact_progress() {
        let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
        let lines = include_str!("../../tests/data/progress.txt").lines();
        let (mut count, mut glides, mut worst) = (0, 0, 0.0_f64);
        for line in lines.filter(|line| line.starts_with("progress ")) {
            let x: Vec<f64> = line.split(' ').skip(1).map(number).collect();
            let rates = Rates {
                law: if x[0] == 0.0 {
                    RateLaw::Dx7
                } else {
                    RateLaw::Exponential
                },
                rate: x[1],
                sensitivity: x[2],
                clock_hz: x[3],
                sample_rate: x[4],
            };
            let key = Key {
                key: x[5],
                slope: x[6],
                glide: x[7],
                beyond: Key::BEYOND,
                rate: x[8],
                swing: None,
            };
            let (length, exact, bound) = (x[9], x[10], x[12]);
            let Some((pace, clear)) = Pace::along(&rates, &key, length) else {
                continue;
            };
            if clear < length {
                continue;
            }
            let (progress, _) = pace.over(&key.gone(length));
            let error = ((progress - exact) - x[11]).abs();
            let bound = bound + share(&rates, &key) * exact.abs();
            assert!(error <= bound, "{line}: {progress:e}, {error:e} > {bound:e}");
            count += 1;
            glides += u32::from(key.glide != 0.0);
            worst = worst.at_least(error / bound);
        }
        println!("{count} progresses, {glides} along glides, the worst {worst:.3} of its bound");
        assert!(count > 100 && glides > 20, "{count}, {glides}");
    }

    /// A key that the LFO swings is not followed, whatever moves it besides, since its
    /// speed has corners where its wave turns.
    #[test]
    fn a_swinging_key_has_no_pace() {
        let rates = Rates {
            rate: 40.0,
            sensitivity: 7.0,
            clock_hz: 49_096.0,
            law: RateLaw::Dx7,
            sample_rate: 48_000.0,
        };
        let key = Key {
            slope: 1.0e-3,
            ..Key::still(60.25)
        };
        assert!(Pace::along(&rates, &key, 64.0).is_some());
        let swing = Swing {
            depth: 0.5,
            depth_slope: 0.0,
            shape: Shape::Sine {
                turns: 0.125,
                step: 1.0e-3,
            },
        };
        let other = Key {
            swing: Some(swing),
            ..key
        };
        assert!(Pace::along(&rates, &other, 64.0).is_none());
    }

    /// A sensitivity far beyond its scale takes the speed through thousands of octaves
    /// within a key. The exponential law's pace, a power of two of the way's first speed,
    /// then begins at no speed that binary64 holds as 0 or as a subnormal number, nor goes
    /// further than its powers do; and each way that it takes goes at the speeds of its keys.
    #[test]
    fn a_pace_goes_from_a_normal_speed_through_no_more_octaves_than_a_power_has() {
        let (mut taken, mut lost, mut far) = (0, 0, 0);
        for step in 0..400 {
            let rates = Rates {
                // From a first speed some 1500 octaves below one to as far above it.
                rate: -245_000.0 + 50.0 * f64::from(step),
                sensitivity: 100_000.0,
                clock_hz: 49_096.0,
                law: RateLaw::Exponential,
                sample_rate: 48_000.0,
            };
            for (slope, length) in [(0.001, 60.0), (0.01, 60.0), (-0.01, 15.0)] {
                let key = Key {
                    slope,
                    ..Key::still(59.25)
                };
                let [first, end] = [0.0, length].map(|samples| rates.step(key.at(samples)));
                let Some((pace, clear)) = Pace::along(&rates, &key, length) else {
                    lost += u32::from(first.at_most(end) < f64::MIN_POSITIVE);
                    far += u32::from(first.at_most(end) >= f64::MIN_POSITIVE && end < rates.fastest());
                    continue;
                };
                assert!(clear >= length && first >= f64::MIN_POSITIVE, "{rates:?}, {key:?}");
                for part in [0.25, 0.5, 1.0] {
                    let gone = key.gone(part * length);
                    let (progress, speed) = pace.over(&gone);
                    let expected = rates.step(key.at(part * length));
                    // The speeds' logarithms lie within the roundings of q, some 4·10⁵.
                    assert!((speed - expected).abs() <= 1.0e-9 * expected, "{speed:e}, {expected:e}");
                    assert!(progress > 0.0 && progress <= part * length * first.at_least(end) * (1.0 + 1e-9));
                }
                taken += 1;
            }
        }
        assert!(taken > 200 && lost > 40 && far > 40, "{taken}, {lost}, {far}");
    }

    /// A key that moves along a line, a glide or both, from slower than any on the scales
    /// to a key in a few samples.
    fn key(random: &mut Random) -> Key {
        let speed = random.pick(&[1.0e-12, 1.0e-6, 1.0e-4, 0.01, 0.3]) * random.within(0.5, 2.0);
        let base = random.within(18.0, 120.0);
        // Some from a whole key, where the law on one side of it is not the other's.
        let base = Key::still(if random.next().is_multiple_of(4) {
            base.floor()
        } else {
            base
        });
        let slope = random.pick(&[-1.0, 1.0]) * speed;
        let gliding = Key {
            glide: random.within(-30.0, 30.0),
            rate: speed,
            ..base
        };
        match random.next() % 3 {
            0 => Key { slope, ..base },
            1 => gliding,
            // A slope of a part of the glide's or more, so that many turn.
            _ => Key {
                slope: slope * random.within(0.0, 40.0),
                ..gliding
            },
        }
    }

    /// Over the samples for which a pace holds, the walk finds no corner, its progress
    /// from the key's start on lies beside the pace's within both ways' bounds, however
    /// long the way, and no speed passes the largest that the pace names; and the samples
    /// end where a corner of the speed lies or where the key turns.
    #[test]
    fn a_pace_holds_as_far_as_the_speed_has_no_corner() {
        let mut random = Random {
            seed: 0x7061_6365,
            drawn: 0,
        };
        // The ways along a line, along a glide and along both, and those that a corner and
        // that a turn ended.
        let (mut lines, mut glides, mut both, mut ended, mut turned) = (0, 0, 0, 0, 0);
        for drawn in 0..if cfg!(debug_assertions) { 2000 } else { 20_000 } {
            let rates = Rates {
                rate: random.pick(&[0.0, 30.0, 45.0, 77.0, 99.0, 45.5, -3.0, 130.0, -6500.0, 6500.0]),
                sensitivity: random.pick(&[0.0, 1.0, 3.0, 7.0, 7.0, 2.5, 12.0]),
                clock_hz: random.pick(&[49_096.0, 20_000.0, 1.0e-12]),
                law: random.pick(&[RateLaw::Dx7, RateLaw::Dx7, RateLaw::Exponential]),
                sample_rate: random.pick(&[44_100.0, 96_000.0]),
            };
            let key = key(&mut random);
            let label = format!("{drawn}: {rates:?}, {key:?}");
            // As far as the glide takes to arrive.
            let far = if key.glide == 0.0 {
                1024.0
            } else {
                (log2(1.0 + key.glide.abs() / 3.0) * LN_2 / key.rate - 1.0).clamp(0.0, 1024.0)
            };
            let Some((pace, clear)) = Pace::along(&rates, &key, far) else {
                let exponential = rates.law == RateLaw::Exponential;
                let first = rates.step(key.at(0.0));
                let lost = exponential && first < 2.0 * f64::MIN_POSITIVE;
                let ruled = exponential && key.glide != 0.0;
                assert!(ruled || lost || first >= rates.fastest(), "{label}");
                continue;
            };
            assert!((0.0..=far).contains(&clear), "{label}: {clear}");
            let turn = key.turn(far);
            let end = turn.unwrap_or(far);
            if clear < end {
                let corner = knot(&rates, key.at(0.0), key.at(end)).expect("a corner");
                assert!(
                    (key.at(clear) - corner).abs() < 4.0 * EARLY,
                    "{label}: {clear}, {corner}"
                );
                ended += 1;
            } else {
                turned += u32::from(turn.is_some());
            }
            let share = 2.0 * share(&rates, &key);
            for samples in [1.0, random.within(0.01, 0.99), random.within(0.0, clear), clear] {
                if samples > clear {
                    continue;
                }
                assert_eq!(knot(&rates, key.at(0.0), key.at(samples)), None, "{label}, {samples}");
                let (progress, step) = pace.over(&key.gone(samples));
                let mut budget = Budget::of(1);
                let Some(Reach::Beyond(walked)) = advance(&rates, &key, samples, None, &mut budget) else {
                    panic!("{label}, {samples}: no walk");
                };
                assert!(
                    (progress - walked).abs() <= share * walked + f64::MIN_POSITIVE,
                    "{label}, {samples}: {progress:e} against {walked:e}"
                );
                let at = rates.step(key.at(samples));
                assert!(
                    (step - at).abs() <= share * at + f64::MIN_POSITIVE,
                    "{label}, {samples}: {step:e} against {at:e}"
                );
                assert!(
                    step <= pace.most * (1.0 + share) + f64::MIN_POSITIVE,
                    "{label}, {samples}: {step:e} past the most"
                );
            }
            lines += u32::from(key.glide == 0.0);
            glides += u32::from(key.slope == 0.0);
            both += u32::from(key.glide != 0.0 && key.slope != 0.0);
        }
        let least = if cfg!(debug_assertions) { 200 } else { 2000 };
        assert!(
            lines > least && glides > least && both > least,
            "{lines}, {glides}, {both}"
        );
        assert!(ended > least / 2 && turned > least / 20, "{ended}, {turned}");
    }
}

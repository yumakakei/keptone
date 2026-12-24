// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The pieces of an engine sample (docs/MATH.md §2.5): the signals that move a
//! voice's pitch within it, its pitch envelope, its portamento and its LFO,
//! split at every instant where one of them has a corner or a jump, and the
//! parts on which each operator's phase increment is integrated: in closed form
//! where the pitch moves linearly, and elsewhere by the n-point Gauss–Legendre
//! rule, n from 3 to 16, on as many equal parts as keep its truncation below
//! 2⁻⁶⁰ of each part's integral, the order whose parts take the fewest
//! evaluations of the pitch. Where the LFO turns twice or more on a stretch on
//! which nothing else has a corner or a jump and no glide moves, its whole
//! periods are taken together, as one period whose pitch takes the periods'
//! geometric series ([`Periods`]), so that the work does not grow with them.
//! A sample whose pieces would take more of the rules' work than
//! `osc.max_pieces` parts of the 3-point rule, or whose LFO has more corners
//! and edges in it than that where its periods are not taken together, is
//! integrated instead by the 3-point rule on that many equal parts of the
//! sample, each signal taken at the rule's instants by its own law.
//!
//! An operator's pitch is c + λ(τ), τ the samples since the piece's start: c
//! is the operator's own and holds still within a sample, the key's pitch with
//! the detune, the bend, the per-note pitch and the master tune in the ratio
//! mode (MATH §2.2, §2.4), the fixed pitch with the bend and the per-note pitch
//! in the fixed mode (§2.3), all of which change only at the events of a
//! sample's instant (§0.3), the bend and the per-note pitch as they are where
//! they go; λ is the voice's, the pitch envelope, the portamento and the LFO's
//! pitch in the ratio mode, and the LFO's pitch alone in the fixed mode, and in
//! both the slide, how far the bend and the per-note pitch lie from where they
//! go while an event's line takes them there (§7.1, `crate::positions`), as it
//! takes the controllers' depth of the LFO's pitch. The bend, the per-note pitch
//! and the portamento move the
//! pitch in octaves; a glissando, which moves in keys, moves it by the intervals that
//! the tuning puts between them (`crate::tuning::Place`), a twelfth of an octave a key
//! under 12-TET, where a glide in keys does so too and `tuning.modulation`'s two modes
//! are the same (§2.1). Under `tuning.modulation = keys` in another tuning all three move
//! the note through its keys (`crate::keyed`), and the walk splits a sample at each whole
//! key that it passes too, the pitch being a line in the key between two.
//!
//! The rates' key of the operators' envelopes over a sample, [`Keys`], is
//! split likewise where the pitch envelope reaches its target and where the
//! portamento changes, the LFO taking no part in it under `scaling.rate_key =
//! frequency` (MATH §2.6), each piece a line with a glide's law beside it
//! (`crate::eg::progress::Key`); where the rates' key is the level's under
//! `scaling.key = pitch`, it is split as the pitch is, the LFO's part of it
//! beside the line and the glide. Past the budget, it is the key at the
//! rule's instants of `osc.max_pieces` equal parts of the sample, as the
//! phase's fallback takes the pitch.
//!
//! A piece gives λ with its slope at each of its instants ([`Piece::jet`]), and
//! the first piece of the walk from an instant the signals' laws on the side
//! after it ([`first`], [`after`]), which a voice's jets take (MATH §10.10).
//!
//! The pieces' signals are those of `crate::peg`, `crate::portamento`,
//! `crate::lfo` and `crate::control`, each within the error that its laws
//! document; the forms here document theirs, and tests/pieces.rs measures the
//! increments of every kind of piece against mpmath's quadrature of its exact
//! law (`scripts/pieces_references.py`) and the walk's parts against the
//! signals' own laws.

use core::f64::consts::{LN_2, LOG2_E, PI, TAU};
use core::ops::Range;

mod path;

use keptone_math::eft::two_product;
use keptone_math::quadrature::{HIGHEST, Rule};
use keptone_math::room::empty;
use keptone_math::{MinMax, cos2pi, exp2, exp2m1, lanes, log2, sin2pi};
use keptone_model::voice::Wave;

use crate::binary64::{count_f64, finite, floor_count};
use crate::control::{Limited, SATURATION, modulation, swell};
use crate::eg::progress::{Key, Swing};
use crate::keyed::{Along, Bent, Through, along};
use crate::lfo::{Fading, Lfo, shape};
use crate::peg::{self, PitchEnvelope};
use crate::pitch::HIGHEST_PITCH;
use crate::pitch::phase::{gauss_increment, gauss_instants, linear_increment};
use crate::portamento::{Glide, Glissando, Unit};
use crate::positions::{Course, Depths, Hands, Lines, Stretch, crossing, steps};
use crate::time::Instant;
use crate::tuning::Place;

pub(crate) use path::Path;
use path::Starts;

/// 2⁻⁶⁰, the share of a part's integral below which the rule's truncation on
/// it stays (MATH §2.5): the n-point rule's truncation on a part of length h is
/// h^(2n+1)|f⁽²ⁿ⁾| over the rule's constant K (`Rule::constant`), and its parts
/// are short enough where h²ⁿB₂ₙe^(a₁h) is at most 2⁻⁶⁰K, 2016000·2⁻⁶⁰ for the
/// 3-point rule.
const TARGET: f64 = 1.0 / 1_152_921_504_606_846_976.0;

/// A share below 1 of the part's length that the rule's sizing takes, so that
/// the roundings of its bounds, a few u of them, never lengthen a part past
/// its bound.
const SAFETY: f64 = 0.999;

/// The orders of the derivatives whose bounds the rules' sizing takes: 2n for
/// the 16-point rule.
pub(crate) const ORDERS: usize = 2 * HIGHEST;

/// Below this, a part's share e^(−x) of its first length (`share`) lies
/// within x² of the longest that meets its bound, and is taken as it is.
const NEWTON: f64 = 1.0 / 256.0;

/// 1.94, above √((π/4 − ln cos(π/4))² + (π/2)²) = 1.936: the bound of the
/// logarithm of the periods' series on Cauchy's disk ([`Piece`]'s bounds).
const CAUCHY: f64 = 1.94;

/// Nz above which log₂ S is taken without 2^(Nz), which could overflow
/// ([`log2_periods`]).
const LARGE: f64 = 512.0;

/// log₂ S(z), S(z) = Σ 2^(jz) over j from 0 to N − 1 = (2^(Nz) − 1)/(2^z −
/// 1), the geometric series of N whole periods (MATH §2.5): log₂ N at z = 0;
/// log₂ of exp2m1(Nz)/exp2m1(z) where Nz is at most 512, of either sign; and
/// beyond, where 2^(Nz) could overflow, (N − 1)z + L, L = −log₂(1 − 2^(−z))
/// with 1 − 2^(−z) = −exp2m1(−z), which leaves out log₂(1 − 2^(−Nz)), below
/// 2⁻⁵¹¹ in magnitude, of a sum above (N − 1)z ≥ Nz/2 > 256.
///
/// Up to 512, each exp2m1 is within 1 ulp, 2u, and the quotient within u: the
/// logarithm within 7.3u + 2u|log₂ S| absolutely; Nz rounds within u|Nz|,
/// which moves the result by u(|Nz| + 1.45) at most, ∂log₂ S/∂(Nz) being at
/// most 1 + 1/(|Nz| ln 2). Beyond, (N − 1)z rounds within u(N − 1)z, L within
/// 2.9u + 1.62u·L, and their sum, log₂ S, within u log₂ S, both terms being
/// positive: within u(2.9 + 2.62 log₂ S), at most u(9 + 2 log₂ S + Nz), as L
/// is below 46 where N is below 2⁵³. Within u(9 + 2|log₂ S| + |Nz|) in all,
/// and z's own error, δ relatively, moves it by δ(|Nz| + 1.45) more.
fn log2_periods(count: f64, z: f64) -> f64 {
    if z == 0.0 {
        return log2(count);
    }
    let total = finite(count * z);
    if total > LARGE {
        finite(finite((count - 1.0) * z) - log2(-exp2m1(-z)))
    } else {
        log2(exp2m1(total) / exp2m1(z))
    }
}

/// 2⁵³ turns a sample, from which the LFO's phase stands still (MATH §6.1).
const STILL: f64 = 9_007_199_254_740_992.0;

/// The LFO's wave on a piece (MATH §6.2), τ the samples since its start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// ℓ holding still: the square, the sample and hold, and a wave whose phase
    /// stands still.
    Constant(f64),
    /// ℓ₀ + ℓ′τ, the triangle and the saws between their corners and edges.
    Linear {
        /// ℓ at the piece's start.
        value: f64,
        /// Its slope a sample.
        slope: f64,
    },
    /// −sin 2π(φ₀ + sτ).
    Sine {
        /// The phase φ₀ at the piece's start, in turns.
        turns: f64,
        /// The phase's advance s a sample.
        step: f64,
    },
}

/// The voice's moving part of the pitch on a piece of a sample, in octaves, τ
/// the samples since its start: λ(τ) = P + bτ + G(τ) + A(τ)ℓ(τ) + S(τ) in the ratio
/// mode and A(τ)ℓ(τ) + S(τ) in the fixed mode, P the pitch envelope's level with the
/// glissando's key heard, b the pitch envelope's slope, G the glide's offset
/// from its target, d + (d + sgn(d)/4)·(e^(−ρτ) − 1) from its offset d at the
/// start (MATH §7.3), A = σ(PMS)·D the depth of the LFO's pitch, linear in τ,
/// ℓ the LFO's wave (§2.4), and S the slide of the bend and the per-note pitch,
/// linear in τ (§7.1). A piece with a glide ends at or before the
/// glide reaches its target, ln(1 + 4|d|)/ρ samples on, as the walk ends it
/// there: its law past that instant is not the glide's. A piece of the first
/// of N whole periods of the LFO ([`Periods`]) stands for all N of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    /// Its length in samples.
    pub length: f64,
    /// P at its start.
    pub pitch: f64,
    /// b, in octaves a sample.
    pub slope: f64,
    /// The glide's offset d from its target at its start, in octaves; 0 where
    /// there is no glide.
    pub glide: f64,
    /// q, how far the glide's asymptote lies beyond its target in octaves: a quarter, or
    /// where the glide moves the note through a tuning's keys three keys' octaves there
    /// (MATH §2.1, §7.3).
    pub beyond: f64,
    /// ρ = 4κ/fₑ, the rate of the glide's law a sample.
    pub rate: f64,
    /// A at its start, in octaves.
    pub depth: f64,
    /// A's slope a sample on it, the line through the depths at its two ends,
    /// which its parts take.
    pub depth_slope: f64,
    /// A's slope a sample by its law, σ times that of D, the fade's and the
    /// controllers' (MATH §0.7, §6.4, §7.1), which its
    /// jets take ([`Piece::jet`]): the line through the depths at its ends lies
    /// within 2u(|A(0)| + |A(L)|)/L of it, beside the depths' own errors, more
    /// than its own rounding on a short piece, such as the walk's first piece
    /// of a sample or its last.
    pub depth_rate: f64,
    /// The LFO's fade w at its start, by the law of the stage that holds its
    /// middle, which the amplitude modulation takes (MATH §6.4, §7.2).
    pub fade: f64,
    /// w's slope a sample on it: 1 over the rise's length within the rise, and
    /// 0 outside it.
    pub fade_slope: f64,
    /// What the controllers give, from its start on: the slide S, and the depths
    /// and the bias that the amplitude modulation takes (MATH §7.1, §7.2).
    pub lines: Lines,
    /// Whether the depth of the amplitude modulation lies past the room that the
    /// EG bias leaves it on the piece, by its second evaluation (MATH §7.2),
    /// where the signals have one ([`Signals::tremolo`]).
    pub past: bool,
    /// ℓ.
    pub shape: Shape,
    /// The LFO's whole periods that it stands for, none where it stands for
    /// itself.
    pub periods: Option<Periods>,
}

/// The voice's moving part of the pitch λ at an instant, with its slope, on a
/// side of the instant (MATH §10.10): in the ratio mode and in the fixed mode,
/// in octaves and octaves a sample, the ratio mode's with its curvature, by
/// which the scaling key moves under `scaling.key = pitch` (§2.6); the pitch
/// envelope's level with the portamento's offset apart, which the rates' key
/// follows under `scaling.rate_key = frequency`; the LFO's wave ℓ and its
/// fade w there with their slopes, and what the controllers give, which the
/// amplitude modulation takes (§7.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moving {
    /// λ in the ratio mode.
    pub pitch: f64,
    /// Its slope.
    pub slope: f64,
    /// Its curvature, a sample squared.
    pub curvature: f64,
    /// λ in the fixed mode, the LFO's pitch with the slide.
    pub fixed: f64,
    /// Its slope.
    pub fixed_slope: f64,
    /// P + G, the pitch envelope's level with the portamento's offset.
    pub motion: f64,
    /// b + G′, its slope.
    pub moved: f64,
    /// ℓ.
    pub wave: f64,
    /// Its slope a sample.
    pub wave_slope: f64,
    /// Its curvature, a sample squared.
    pub wave_curvature: f64,
    /// w.
    pub fade: f64,
    /// Its slope a sample.
    pub fade_slope: f64,
    /// What the controllers give from there on.
    pub lines: Lines,
    /// Whether the amplitude modulation's depth lies past its room on the side
    /// ([`Piece::past`]).
    pub past: bool,
}

/// The LFO's whole periods that a piece stands for (MATH §2.5): the piece lies
/// within the first of N whole periods of a stretch of the sample on which no
/// signal but the LFO's wave has a corner or a jump and no glide moves, so
/// that from one period to the next λ goes on by T(b + S′ + A′ℓ), T the period, at
/// the same place of each; its pitch is then λ + log₂ S(T(b + S′ + A′ℓ)), S(z)
/// = Σ 2^(jz) over j from 0 to N − 1, the geometric series of the N periods,
/// and its integral theirs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Periods {
    /// N, at least 2.
    pub count: f64,
    /// The LFO's step s a sample, 1/T.
    pub step: f64,
}

/// A part of a sample on which an operator's increment is integrated (MATH
/// §2.5): in closed form where λ is linear on it, and by the n-point rule at
/// its n instants elsewhere, for the ratio mode and the fixed mode.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a part is a value in passing: `Parts` holds a ruled part's pitches apart, n of them"
)]
pub enum Part {
    /// λ linear on the part.
    Linear {
        /// Its length in samples.
        length: f64,
        /// λ at its start in the ratio mode.
        pitch: f64,
        /// λ's slope a sample in the ratio mode.
        slope: f64,
        /// λ at its start in the fixed mode.
        fixed_pitch: f64,
        /// λ's slope a sample in the fixed mode.
        fixed_slope: f64,
        /// The LFO's whole periods that it stands for, 1 where it stands for
        /// itself ([`Periods`]).
        periods: f64,
    },
    /// λ at the rule's instants of the part.
    Rule {
        /// Its length in samples.
        length: f64,
        /// The rule.
        rule: Rule,
        /// λ at the instants in the ratio mode, the first n of them.
        pitches: [f64; HIGHEST],
        /// λ at the instants in the fixed mode, the first n of them.
        fixed: [f64; HIGHEST],
        /// The LFO's whole periods that it stands for, 1 where it stands for
        /// itself.
        periods: f64,
    },
}

impl Part {
    /// An operator's increment over the part, in turns, for its frequency
    /// ratio over the engine's rate, r/fₑ, its pitch's constant c and its mode:
    /// r/fₑ·∫2^(c + λ) dτ, the pitch held at 1023 octaves (MATH §2.2). c + λ
    /// rounds within u/2 of itself, which moves the increment by ln 2·u/2·|c +
    /// λ| relatively, beside the closed form's or the rule's errors
    /// (`crate::pitch::phase`), and is held at binary64's largest finite
    /// number, with its sign, where it would pass it (MATH §0.5).
    #[must_use]
    pub fn increment(&self, ratio: f64, constant: f64, fixed: bool) -> f64 {
        match *self {
            Self::Linear {
                length,
                pitch,
                slope,
                fixed_pitch,
                fixed_slope,
                ..
            } => linear_part(ratio, constant, fixed, length, [pitch, slope, fixed_pitch, fixed_slope]),
            Self::Rule {
                length,
                rule,
                pitches,
                fixed: fixed_pitches,
                ..
            } => {
                let pitches = if fixed { fixed_pitches } else { pitches };
                rule_part(ratio, constant, length, rule, &pitches)
            }
        }
    }

    /// Its length in samples.
    #[must_use]
    pub const fn length(&self) -> f64 {
        match *self {
            Self::Linear { length, .. } | Self::Rule { length, .. } => length,
        }
    }

    /// The LFO's whole periods that it stands for, 1 where it stands for
    /// itself: the part takes so many times its length of the sample.
    #[must_use]
    pub const fn periods(&self) -> f64 {
        match *self {
            Self::Linear { periods, .. } | Self::Rule { periods, .. } => periods,
        }
    }
}

/// A linear part's increment: the closed form at λ's start and slope in the
/// operator's mode, c + λ held within binary64.
fn linear_part(ratio: f64, constant: f64, fixed: bool, length: f64, line: [f64; 4]) -> f64 {
    let [pitch, slope, fixed_pitch, fixed_slope] = line;
    let (pitch, slope) = if fixed {
        (fixed_pitch, fixed_slope)
    } else {
        (pitch, slope)
    };
    linear_increment(ratio, finite(constant + pitch), slope, length)
}

/// A ruled part's increment: the rule at c + λ at its instants, the first n
/// of `pitches`, each sum held within binary64.
fn rule_part(ratio: f64, constant: f64, length: f64, rule: Rule, pitches: &[f64]) -> f64 {
    let mut shifted = [0.0; HIGHEST];
    for (shifted, pitch) in shifted.iter_mut().zip(pitches).take(rule.order()) {
        *shifted = finite(constant + pitch);
    }
    gauss_increment(ratio, length, rule, &shifted)
}

/// The rule and the count of equal parts on which a piece is integrated (MATH
/// §2.5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizing {
    /// The rule.
    pub rule: Rule,
    /// The count of equal parts, at least 1, which may be beyond every
    /// integer, or +∞, where the piece's signals move far beyond their scales.
    pub parts: f64,
}

impl Sizing {
    /// One part of the 3-point rule, the sizing of a piece that takes the
    /// closed form.
    pub const ONE: Self = Self {
        rule: Rule::THREE,
        parts: 1.0,
    };

    /// The evaluations of the pitch that its parts take, n a part.
    #[must_use]
    pub fn evaluations(&self) -> f64 {
        self.parts * count_of(self.rule.order())
    }

    /// The share of the budget of `osc.max_pieces` that its parts take: the
    /// work of as many parts of the 3-point rule, n/3 a part (MATH §2.5); one
    /// for a part of the 3-point rule or of the closed form.
    #[must_use]
    pub fn cost(&self) -> f64 {
        self.evaluations() / 3.0
    }

    /// Its parts as a count, none where they lie beyond every u64.
    #[must_use]
    pub fn count(&self) -> Option<u64> {
        (self.parts < 18_446_744_073_709_551_616.0).then(|| floor_count(self.parts))
    }
}

/// The budget of a sample's walk (MATH §2.5): `osc.max_pieces` parts of the
/// 3-point rule's work, counted in its evaluations of the pitch, three a part,
/// so that it is spent exactly whatever its size: a part of the n-point rule
/// takes n, and a part in closed form, a halving or a stretch's progress in
/// closed form three. The parts that it pays for keep within the room that
/// [`Parts`] and [`Keys`] hold for as many: each takes three evaluations at
/// least, and as many of the room's pitches as it takes evaluations at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// The evaluations left.
    evaluations: u128,
}

impl Budget {
    /// The work of so many parts of the 3-point rule.
    #[must_use]
    pub fn of(parts: u64) -> Self {
        Self {
            evaluations: u128::from(parts) * 3,
        }
    }

    /// A budget of so many evaluations.
    #[must_use]
    pub const fn of_evaluations(evaluations: u128) -> Self {
        Self { evaluations }
    }

    /// The evaluations left.
    #[must_use]
    pub const fn evaluations(&self) -> u128 {
        self.evaluations
    }

    /// Takes so many evaluations where they are left, and says whether they
    /// were; where they are not, it takes none.
    pub fn take(&mut self, evaluations: u128) -> bool {
        match self.evaluations.checked_sub(evaluations) {
            Some(left) => {
                self.evaluations = left;
                true
            }
            None => false,
        }
    }

    /// Takes a part of the 3-point rule's work.
    pub fn take_part(&mut self) -> bool {
        self.take(3)
    }

    /// Takes the work of a sizing's parts, n evaluations each, and gives
    /// their count; none, taking nothing, where it is not left.
    pub fn take_sizing(&mut self, sizing: Sizing) -> Option<u64> {
        let count = sizing.count()?;
        let order = u128::try_from(sizing.rule.order()).ok()?;
        let evaluations = u128::from(count).checked_mul(order)?;
        self.take(evaluations).then_some(count)
    }
}

/// A rule's order as a binary64.
fn count_of(order: usize) -> f64 {
    f64::from(u32::try_from(order).unwrap_or(u32::MAX))
}

/// The complete Bell polynomial B₆ of bounds of the first six derivatives,
/// each product saturated, so that an infinite bound gives the largest finite
/// number and never a NaN: by Faà di Bruno, the sixth derivative of e^g is
/// e^g·B₆(g′, …, g⁽⁶⁾), and B₆'s coefficients are all positive.
fn bell(bounds: [f64; 6]) -> f64 {
    let [x1, x2, x3, x4, x5, x6] = bounds;
    let product = |factors: &[f64]| factors.iter().fold(1.0, |product, factor| finite(product * factor));
    let terms = [
        product(&[x1, x1, x1, x1, x1, x1]),
        15.0 * product(&[x1, x1, x1, x1, x2]),
        20.0 * product(&[x1, x1, x1, x3]),
        45.0 * product(&[x1, x1, x2, x2]),
        15.0 * product(&[x1, x1, x4]),
        60.0 * product(&[x1, x2, x3]),
        6.0 * product(&[x1, x5]),
        15.0 * product(&[x2, x2, x2]),
        15.0 * product(&[x2, x4]),
        10.0 * product(&[x3, x3]),
        x6,
    ];
    terms.into_iter().fold(0.0, |sum, term| finite(sum + term))
}

/// The complete Bell polynomials B₀ … B₃₂ of bounds of the first 32
/// derivatives, by the recurrence Bₘ₊₁ = Σₖ C(m, k)·aₖ₊₁·Bₘ₋ₖ, k from 0 to m,
/// whose terms are all positive and whose binomials are exact, each product
/// and sum saturated as [`bell`]'s are.
fn bells(bounds: &[f64; ORDERS]) -> [f64; ORDERS + 1] {
    let mut bells = [0.0; ORDERS + 1];
    bells[0] = 1.0;
    for order in 0..ORDERS {
        let (mut sum, mut binomial) = (0.0, 1.0);
        for k in 0..=order {
            sum = finite(sum + finite(binomial * finite(bounds[k] * bells[order - k])));
            binomial = binomial * count_of(order - k) / count_of(k + 1);
        }
        bells[order + 1] = sum;
    }
    bells
}

/// The share r of a part's first length h₀ that meets its bound, h₀ =
/// (2⁻⁶⁰K/B₂ₙ)^(1/(2n)) and x = a₁h₀/(2n): the part h₀r meets h²ⁿB₂ₙe^(a₁h) ≤
/// 2⁻⁶⁰K where r·e^(xr) ≤ 1. From r = e^(−x), two steps of Newton's
/// iteration on ln r + xr, a concave function that rises through 0 at the
/// longest share, so that each step lands below that share and nearer to it;
/// below 2⁻⁸, e^(−x) as it is, within x² of it. x is at most
/// (2⁻⁶⁰K)^(1/(2n))/(2n), B₂ₙ being at least a₁²ⁿ: below 0.002 for the
/// 3-point rule and 0.43 for the 16-point one.
fn share(x: f64) -> f64 {
    let mut share = exp2(-x * LOG2_E);
    if x > NEWTON && share > 0.0 {
        for _ in 0..2 {
            let residual = log2(share).mul_add(LN_2, x * share);
            share -= share * residual / x.mul_add(share, 1.0);
        }
    }
    share
}

/// The equal parts of a piece of so many samples on which an n-point rule's
/// truncation stays below 2⁻⁶⁰ of each part's integral (MATH §2.5), B₂ₙ the
/// complete Bell polynomial of bounds of the first 2n derivatives of ln f and
/// a₁ the first: the fewest on which h²ⁿB₂ₙe^(a₁h) ≤ 2⁻⁶⁰K, or 0.3 % more at
/// most; 1 where B₂ₙ is 0, the rule being exact there, and beyond every
/// integer, or +∞, where the bounds are.
fn parts_of_rule(rule: Rule, bell: f64, first_bound: f64, length: f64) -> f64 {
    if bell <= 0.0 {
        return 1.0;
    }
    let orders = 2.0 * count_of(rule.order());
    let first = exp2(log2(TARGET * rule.constant() / bell) / orders) * SAFETY;
    let part = first * share(first_bound * first / orders);
    (length / part).ceil().at_least(1.0)
}

/// The rule and the equal parts of a piece of so many samples on which the
/// rule's truncation stays below 2⁻⁶⁰ of each part's integral (MATH §2.5),
/// its integrand f smooth on it and `bounds(m)` bounds of the first m
/// derivatives of ln f there, the rest 0: of the n-point rules, n from 3 to
/// 16, the one whose parts take the fewest evaluations, n a part, the lower
/// order where two take as many; each on the fewest parts on which
/// h²ⁿB₂ₙe^(a₁h) ≤ 2⁻⁶⁰K, or 0.3 % more at most. The 3-point rule is sized
/// first, from six bounds, and taken where one part of it suffices, as it does
/// wherever the signals move on their scales.
pub(crate) fn sizing(bounds: impl Fn(usize) -> [f64; ORDERS], length: f64) -> Sizing {
    let three = three_parts(&bounds(6), length);
    if three <= 1.0 {
        return Sizing::ONE;
    }
    let all = bounds(ORDERS);
    let bells = bells(&all);
    let higher = Rule::all().skip(1).map(|rule| Sizing {
        rule,
        parts: higher_parts(rule, &all, &bells, length),
    });
    fewest(
        Sizing {
            rule: Rule::THREE,
            parts: three,
        },
        higher,
    )
}

/// The 3-point rule's parts from six bounds ([`parts_of_rule`]), beyond every
/// integer where a bound or B₆ passes binary64's largest finite number, at
/// which they are held: a bound so held is less than it is, and the parts that
/// it would give fewer than the rule needs.
fn three_parts(six: &[f64; ORDERS], length: f64) -> f64 {
    let bell = bell([six[0], six[1], six[2], six[3], six[4], six[5]]);
    if six[..6].iter().any(|bound| *bound >= f64::MAX) || bell >= f64::MAX {
        return f64::INFINITY;
    }
    parts_of_rule(Rule::THREE, bell, six[0], length)
}

/// An n-point rule's parts from the bounds and their Bell polynomials
/// ([`parts_of_rule`]), beyond every integer where one of the first 2n
/// bounds, or of B₀ … B₂ₙ, passes binary64's largest finite number, as
/// [`three_parts`] has it.
fn higher_parts(rule: Rule, bounds: &[f64; ORDERS], bells: &[f64; ORDERS + 1], length: f64) -> f64 {
    let orders = 2 * rule.order();
    if bounds[..orders]
        .iter()
        .chain(&bells[..=orders])
        .any(|value| *value >= f64::MAX)
    {
        return f64::INFINITY;
    }
    parts_of_rule(rule, bells[orders], bounds[0], length)
}

/// Of sizings in ascending order of their rules, the one whose parts take the
/// fewest evaluations, the first of those that take as many, so that a tie
/// takes the lower order.
fn fewest(first: Sizing, rest: impl Iterator<Item = Sizing>) -> Sizing {
    rest.fold(first, |best, next| {
        if next.evaluations() < best.evaluations() {
            next
        } else {
            best
        }
    })
}

/// The phase φ₀ + sτ, reduced to [0, 1): the product formed exactly as the sum
/// of two binary64 numbers (two-product), its whole turns taken away exactly,
/// and the rest summed with φ₀ in two roundings, within u(3 + |lo|) turns of
/// the exact phase, lo the product's low part, at most u·sτ, as the LFO's own
/// phase is (`crate::lfo`).
pub(crate) fn turns_after(turns: f64, step: f64, samples: f64) -> f64 {
    let (high, low) = two_product(step, samples);
    let whole = high.floor();
    let part = (high - whole) + (low + turns);
    let reduced = part - part.floor();
    if reduced < 1.0 { reduced } else { 0.0 }
}

impl Piece {
    /// A piece of so many samples that stands for itself.
    fn of(moved: Moved, swelling: Swelling, lines: Lines, shape: Shape, length: f64) -> Self {
        Self {
            length,
            pitch: moved.pitch,
            slope: moved.slope,
            glide: moved.glide,
            beyond: moved.beyond,
            rate: moved.rate,
            depth: swelling.depth,
            depth_slope: swelling.slope,
            depth_rate: swelling.rate,
            fade: swelling.fade,
            fade_slope: swelling.fade_slope,
            lines,
            past: swelling.past,
            shape,
            periods: None,
        }
    }

    /// The largest magnitude of a linear quantity over the piece, at one of its
    /// ends.
    fn ends(&self, start: f64, slope: f64) -> f64 {
        start.abs().at_least(finite(slope.mul_add(self.length, start)).abs())
    }

    /// λ as P + bτ where it is linear on the piece, in the ratio mode and in the
    /// fixed mode: (λ(0), its slope, λ(0) in the fixed mode, its slope), none
    /// where a glide moves it or the LFO's depth and wave both move, or the
    /// wave is a sine that moves.
    ///
    /// A glide that does not move, ρ being 0, adds its offset. The LFO's pitch
    /// A·ℓ at the start and its slope, A′ℓ or Aℓ′, round within u each, and
    /// their sums with the slide's and with P's and b's within u each: λ(0) within
    /// u(|A₀ℓ₀| + |A₀ℓ₀ + S| + |λ(0)|),
    /// and the slope within u(|A′ℓ₀| + |Aℓ′| + |A′ℓ₀ + Aℓ′ + S′| + |λ′|).
    ///
    /// For whole periods ([`Periods`]) the line takes their shift
    /// ([`Piece::shifts`]), which holds still with the wave or, where the wave
    /// moves, with the depth, which then holds still and takes no wave.
    fn linear(&self) -> Option<[f64; 4]> {
        let pitch = if self.glide == 0.0 {
            self.pitch
        } else if self.rate <= 0.0 {
            finite(self.pitch + self.glide)
        } else {
            return None;
        };
        let (lfo, lfo_slope) = self.lfo_line()?;
        let held = match self.shape {
            Shape::Constant(value) => value,
            Shape::Sine { turns, step: 0.0 } => -sin2pi(turns),
            Shape::Linear { .. } | Shape::Sine { .. } => 0.0,
        };
        let (shift, fixed_shift) = self.shifts(held);
        let Lines { slide, slide_slope, .. } = self.lines;
        let (fixed, fixed_slope) = (finite(lfo + slide), finite(lfo_slope + slide_slope));
        Some([
            finite(finite(pitch + fixed) + shift),
            finite(self.slope + fixed_slope),
            finite(fixed + fixed_shift),
            fixed_slope,
        ])
    }

    /// The shifts of the pitch that whole periods take at a value ℓ of the
    /// wave, in the ratio mode and in the fixed mode: log₂ S(z) at z = (b + S′ +
    /// A′ℓ)/s and at z = (S′ + A′ℓ)/s ([`log2_periods`]), each z within 4u of the
    /// magnitudes that it sums;
    /// 0 where the piece stands for itself.
    fn shifts(&self, wave: f64) -> (f64, f64) {
        let Some(periods) = self.periods else {
            return (0.0, 0.0);
        };
        let moved = finite(finite(self.depth_slope * wave) + self.lines.slide_slope);
        let ratio = finite(finite(self.slope + moved) / periods.step);
        let fixed = finite(moved / periods.step);
        (log2_periods(periods.count, ratio), log2_periods(periods.count, fixed))
    }

    /// The LFO's pitch A·ℓ as a line where it is linear on the piece, its
    /// value at the start and its slope a sample: where A and ℓ do not both
    /// move and the wave is not a sine that moves; none elsewhere.
    fn lfo_line(&self) -> Option<(f64, f64)> {
        if self.depth == 0.0 && self.depth_slope == 0.0 {
            return Some((0.0, 0.0));
        }
        match self.shape {
            Shape::Constant(value) => Some((finite(self.depth * value), finite(self.depth_slope * value))),
            Shape::Sine { turns, step: 0.0 } => {
                let value = -sin2pi(turns);
                Some((finite(self.depth * value), finite(self.depth_slope * value)))
            }
            Shape::Linear { value, slope } if self.depth_slope == 0.0 => {
                Some((finite(self.depth * value), finite(self.depth * slope)))
            }
            Shape::Linear { .. } | Shape::Sine { .. } => None,
        }
    }

    /// The rates' key on the piece where it is the level's under `scaling.key
    /// = pitch` (MATH §2.6), in keys: a base, the scaling key's base, plus 12
    /// keys an octave of the ratio mode's λ, plus the bend where it goes, as the voice's
    /// scaling key takes them. The glide's offset, d in octaves, is 12d keys,
    /// and its law's q likewise; the LFO's pitch joins the line
    /// where it is linear on the piece ([`Piece::lfo_line`]) and is the key's
    /// swing elsewhere, its depth 12A keys. Each product by 12 and each sum
    /// rounds within u of itself, and is held within binary64 where it would
    /// pass its largest number, a key far beyond the rate scaling's last group
    /// (MATH §4.1), whose rate it leaves as it is.
    fn key(&self, base: f64, bend: f64) -> Key {
        let (lfo, lfo_slope, swing) = match self.lfo_line() {
            Some((value, slope)) => (value, slope, None),
            None => (
                0.0,
                0.0,
                Some(Swing {
                    depth: finite(12.0 * self.depth),
                    depth_slope: finite(12.0 * self.depth_slope),
                    shape: self.shape,
                }),
            ),
        };
        let held = if self.glide != 0.0 && self.rate <= 0.0 {
            self.glide
        } else {
            0.0
        };
        let Lines { slide, slide_slope, .. } = self.lines;
        let octaves = finite(finite(self.pitch + held) + finite(lfo + slide));
        let moving = self.glide != 0.0 && self.rate > 0.0;
        Key {
            key: finite(finite(12.0_f64.mul_add(octaves, base)) + bend),
            slope: finite(12.0 * finite(self.slope + finite(lfo_slope + slide_slope))),
            glide: if moving { finite(12.0 * self.glide) } else { 0.0 },
            beyond: finite(12.0 * self.beyond),
            rate: if moving { self.rate } else { 0.0 },
            swing,
        }
    }

    /// Bounds a₁ … aₘ of the first m derivatives of λ ln 2 on the piece, m
    /// from 1 to 32, the rest 0, in the ratio mode, which bound the fixed
    /// mode's too: |b| for the pitch envelope and |S′| for the slide; (|d| + q)ρᵏ
    /// for the glide;
    /// for the LFO's pitch A·ℓ, with Aₘ and ℓₘ the largest |A| and |ℓ| at the
    /// piece's ends, |A′ℓ| for a constant wave, |A′|ℓₘ + Aₘ|ℓ′| and 2|A′ℓ′| for
    /// a linear one, and Aₘωᵏ + k|A′|ωᵏ⁻¹ for a sine, ω = 2πs (Leibniz); each
    /// times ln 2. They are computed within a few u of themselves, which
    /// [`SAFETY`] covers.
    fn bounds(&self, orders: usize) -> [f64; ORDERS] {
        let orders = orders.min(ORDERS);
        let mut bounds = [0.0; ORDERS];
        bounds[0] = finite(self.slope.abs() + self.lines.slide_slope.abs());
        if self.glide != 0.0 && self.rate > 0.0 {
            let mut term = self.glide.abs() + self.beyond;
            for bound in bounds.iter_mut().take(orders) {
                term = finite(term * self.rate);
                *bound = finite(*bound + term);
            }
        }
        let depth = self.ends(self.depth, self.depth_slope);
        let depth_slope = self.depth_slope.abs();
        match self.shape {
            Shape::Constant(value) => bounds[0] = finite(bounds[0] + finite(depth_slope * value.abs())),
            Shape::Linear { value, slope } => {
                let wave = self.ends(value, slope);
                bounds[0] = finite(bounds[0] + finite(depth_slope * wave) + finite(depth * slope.abs()));
                bounds[1] = finite(bounds[1] + 2.0 * finite(depth_slope * slope.abs()));
            }
            Shape::Sine { step, .. } => {
                let omega = finite(TAU * step.abs());
                let (mut power, mut below) = (omega, 1.0);
                for (order, bound) in (1_u32..).zip(bounds.iter_mut().take(orders)) {
                    let term = finite(finite(depth * power) + finite(f64::from(order) * finite(depth_slope * below)));
                    *bound = finite(*bound + term);
                    below = power;
                    power = finite(power * omega);
                }
            }
        }
        let mut bounds = bounds.map(|bound| finite(bound * LN_2));
        if let Some(periods) = self.periods {
            let shift = self.periods_bounds(periods, orders);
            for (bound, term) in bounds.iter_mut().zip(shift) {
                *bound = finite(*bound + term);
            }
        }
        bounds
    }

    /// Bounds of the first m derivatives of ln S(t(σ)) on the piece, the
    /// periods' shift in nepers, t = T ln 2·(b + S′ + A′ℓ): by Faà di Bruno, the
    /// k-th derivative is Σₘ K⁽ᵐ⁾(t)·Bₖ,ₘ(t′, t″, …), K = ln S as a function of
    /// t, whose m-th derivative is the m-th cumulant of the periods' index j
    /// from 0 to L = N − 1 weighed by e^(jt): its mean, from 0 to L, for m = 1,
    /// and for m ≥ 2 at most 1.94·m!·(2L/π)ᵐ, Cauchy's estimate on a disk of
    /// radius π/(2L) about t, where e^(w(j − L/2)) keeps a real part of at
    /// least e^(−π/4)·cos(π/4) and a modulus of at most e^(π/4), so that the
    /// logarithm of its mean stays within √((π/4 − ln cos(π/4))² + (π/2)²) <
    /// 1.94. With |t⁽ⁱ⁾| ≤ αωⁱ for a sine, α = T ln 2·|A′| and ω = 2πs, Bₖ,ₘ
    /// is at most αᵐωᵏS(k, m), S the Stirling numbers of the second kind; for
    /// a linear wave t is linear, t′ = T ln 2·A′ℓ′, and only K⁽ᵏ⁾t′ᵏ is left;
    /// for a wave that holds still, or a depth that does, t holds still and
    /// every derivative is 0.
    fn periods_bounds(&self, periods: Periods, orders: usize) -> [f64; ORDERS] {
        let orders = orders.min(ORDERS);
        let mut bounds = [0.0; ORDERS];
        let spread = finite(periods.count - 1.0);
        let scale = finite(2.0 * spread / PI);
        let alpha = finite(LN_2 * self.depth_slope.abs() / periods.step);
        // The m-th cumulant's bound times x^m.
        let cumulant = |order: usize, x: f64| {
            if order == 1 {
                return finite(spread * x);
            }
            let mut term = CAUCHY;
            for m in 1..=order {
                term = finite(finite(term * count_of(m)) * finite(scale * x));
            }
            term
        };
        match self.shape {
            Shape::Constant(_) => {}
            Shape::Linear { slope, .. } => {
                let first = finite(alpha * slope.abs());
                for (order, bound) in (1..).zip(bounds.iter_mut().take(orders)) {
                    *bound = cumulant(order, first);
                }
            }
            Shape::Sine { step, .. } => {
                let omega = finite(TAU * step.abs());
                // S(k, m) for k up to the orders, row by row.
                let mut stirling = [0.0; ORDERS + 1];
                stirling[0] = 1.0;
                let mut power = 1.0;
                for (order, bound) in (1..).zip(bounds.iter_mut().take(orders)) {
                    for m in (1..=order).rev() {
                        stirling[m] = finite(count_of(m).mul_add(stirling[m], stirling[m - 1]));
                    }
                    stirling[0] = 0.0;
                    power = finite(power * omega);
                    let sum = (1..=order).fold(0.0, |sum, m| finite(sum + finite(stirling[m] * cumulant(m, alpha))));
                    *bound = finite(sum * power);
                }
            }
        }
        bounds
    }

    /// The rule and the parts on which the piece is integrated (MATH §2.5):
    /// one part where λ is linear on it, the closed form taking it whole;
    /// elsewhere the n-point rule, n from 3 to 16, on equal parts no longer
    /// than a length h on which h²ⁿB₂ₙe^(a₁h) ≤ 2⁻⁶⁰K, B₂ₙ the complete Bell
    /// polynomial of the bounds a₁ … a₂ₙ of λ ln 2's derivatives and K the
    /// rule's constant, so that the rule's truncation on each, h^(2n+1)|f⁽²ⁿ⁾|/K
    /// with |f⁽²ⁿ⁾| ≤ B₂ₙ·max f and max f ≤ e^(a₁h)·min f on the part, stays
    /// below 2⁻⁶⁰ of the part's integral; of the rules the one whose parts take
    /// the fewest evaluations of the pitch, the lower order where two take as
    /// many. h is 0.999·h₀r, h₀ = (2⁻⁶⁰K/B₂ₙ)^(1/(2n)) and r the share that
    /// `share` gives, which meets the bound however its bounds round, and lies
    /// within 0.3 % of the longest length that does: the count passes the
    /// fewest by 0.3 % at most. A count, at least 1, which may be beyond every
    /// integer, or +∞, where the piece's signals move far beyond their
    /// scales, and an order of which one of the first 2n bounds or of B₀ …
    /// B₂ₙ passes binary64's largest finite number takes none, its bounds
    /// being held there below what they are.
    #[must_use]
    pub fn sizing(&self) -> Sizing {
        if self.linear().is_some() {
            return Sizing::ONE;
        }
        sizing(|orders| self.bounds(orders), self.length)
    }

    /// The parts on which one rule alone would integrate the piece, as
    /// [`Piece::sizing`] sizes each rule: 1 where λ is linear on it.
    #[must_use]
    pub fn parts(&self, rule: Rule) -> f64 {
        if self.linear().is_some() {
            return 1.0;
        }
        if rule == Rule::THREE {
            return three_parts(&self.bounds(6), self.length);
        }
        let all = self.bounds(ORDERS);
        higher_parts(rule, &all, &bells(&all), self.length)
    }

    /// The pitch envelope's level with the portamento's offset at τ samples into
    /// the piece, P + bτ + G(τ) ([`Piece::at`]).
    fn motion(&self, samples: f64) -> f64 {
        self.motion_from((self.pitch, self.glide), samples, self.falling(samples))
    }

    /// What the glide's law takes from its offset by τ samples into the piece,
    /// e^(−ρτ) − 1 of |d| + 1/4, 0 where there is no glide.
    fn falling(&self, samples: f64) -> f64 {
        if self.glide == 0.0 {
            0.0
        } else {
            exp2m1(-(self.rate * samples) * LOG2_E)
        }
    }

    /// [`Piece::motion`] of a piece that is this one but for P and the glide's
    /// offset at its start, the glide having fallen so far.
    fn motion_from(&self, (pitch, glide): (f64, f64), samples: f64, falling: f64) -> f64 {
        let envelope = self.slope.mul_add(samples, pitch);
        let from = glide.abs();
        let glide = (from + self.beyond)
            .mul_add(falling, from)
            .at_least(0.0)
            .copysign(glide);
        finite(envelope + glide)
    }

    /// The voice's λ at τ samples into the piece, in the ratio mode and in the
    /// fixed mode.
    ///
    /// P + bτ rounds within u|P + bτ|; G within u((|d| + 1/4)(2.24|m| +
    /// 3x·e^(−x)) + |G|), x = ρτ and m = e^(−x) − 1, as a glide's offset does
    /// (`crate::portamento`), 4.35u(|d| + 1/4) at most; A within u|A|; ℓ is
    /// exact where it holds still, within u where it is linear, and within 21u
    /// where it is a sine, its phase within 3u turns and sin2pi within 1.46u
    /// of itself; A·ℓ within u|Aℓ|; S within u|S|; and the three sums within u of
    /// themselves each: the fixed mode's λ, Aℓ + S, within u(|A|(2 + e) + |S| +
    /// |Aℓ + S|), e = 0, 1 or 21 the wave's and |ℓ| at most 1, and the ratio mode's
    /// within u(|P + bτ| + 4.35(|d| + 1/4) + |P + bτ + G| + |λ|) more.
    #[must_use]
    pub fn at(&self, samples: f64) -> (f64, f64) {
        let motion = self.motion(samples);
        let depth = finite(self.depth_slope.mul_add(samples, self.depth));
        let wave = match self.shape {
            Shape::Constant(value) => value,
            Shape::Linear { value, slope } => slope.mul_add(samples, value),
            Shape::Sine { turns, step } => -sin2pi(turns_after(turns, step, samples)),
        };
        let fixed = finite(finite(depth * wave) + self.lines.slide_at(samples));
        let pitch = finite(motion + fixed);
        if self.periods.is_none() {
            return (pitch, fixed);
        }
        let (shift, fixed_shift) = self.shifts(wave);
        (finite(pitch + shift), finite(fixed + fixed_shift))
    }

    /// The voice's λ at τ samples into the piece, as [`Piece::at`] gives it, with
    /// its slope a sample there (MATH §10.10): in the ratio mode
    /// λ′ = b + G′ + A′ℓ + Aℓ′ + S′, and A′ℓ + Aℓ′ + S′ in the fixed mode, and P + G with
    /// its slope b + G′ apart, the glide's G′ = −ρ(|d| + 1/4)e^(−ρτ) toward its
    /// target, the depth's A′ by its law ([`Piece::depth_rate`]) and the wave's
    /// slope ℓ′, a sine's being −2πs·cos 2π(φ₀ + sτ); the ratio mode's curvature
    /// λ″ = −ρG′ + 2A′ℓ′ + Aℓ″, A being a line; and the wave ℓ with its
    /// slope and curvature, a sine's ℓ″ being (2πs)²·sin 2π(φ₀ + sτ) and a
    /// line's 0, the fade w with its slope, w + w′τ, and what the controllers give
    /// from there on. A piece that stands for
    /// whole periods gives its first period's λ with their shift, as its parts
    /// take it, which is no instant's own.
    ///
    /// e^(−ρτ) is within 2^(1.5u) of itself, its exponent within u of its own
    /// besides; each product and sum rounds within u of itself, and the
    /// sine's cosine within 1.46u, its phase within 3u turns; so that each
    /// term of the slope lies within a few u of itself, and the slope within
    /// a few u of the terms' magnitudes; the fade's fused step within u of it.
    #[must_use]
    pub fn jet(&self, samples: f64) -> Moving {
        let (pitch, fixed) = self.at(samples);
        let glide = if self.glide == 0.0 || self.rate <= 0.0 {
            0.0
        } else {
            let decay = exp2(-(self.rate * samples) * LOG2_E);
            -finite(finite((self.glide.abs() + self.beyond) * self.rate) * decay).copysign(self.glide)
        };
        let depth = finite(self.depth_slope.mul_add(samples, self.depth));
        let (wave, wave_slope, wave_curvature) = match self.shape {
            Shape::Constant(value) => (value, 0.0, 0.0),
            Shape::Linear { value, slope } => (slope.mul_add(samples, value), slope, 0.0),
            Shape::Sine { turns, step } => {
                let turns = turns_after(turns, step, samples);
                let (sine, speed) = (sin2pi(turns), finite(TAU * step));
                (-sine, finite(-TAU * step) * cos2pi(turns), finite(speed * speed) * sine)
            }
        };
        let lfo = finite(finite(self.depth_rate * wave) + finite(depth * wave_slope));
        let fixed_slope = finite(lfo + self.lines.slide_slope);
        let moved = finite(self.slope + glide);
        let turning = 2.0 * finite(self.depth_rate * wave_slope);
        let turning = finite(turning + finite(depth * wave_curvature));
        Moving {
            pitch,
            slope: finite(moved + fixed_slope),
            curvature: finite(turning - finite(self.rate * glide)),
            fixed,
            fixed_slope,
            motion: self.motion(samples),
            moved,
            wave,
            wave_slope,
            wave_curvature,
            fade: finite(self.fade_slope.mul_add(samples, self.fade)),
            fade_slope: self.fade_slope,
            lines: self.lines.on(samples),
            past: self.past,
        }
    }

    /// λ in either mode at τ samples into pieces that are this one but for what
    /// [`Starts`] holds, as [`Piece::at`] gives it:
    /// `line` the wave's line in its phase on the pieces' cell ([`line_of`]), where it is
    /// one.
    fn over(
        &self,
        samples: f64,
        line: Option<(f64, f64)>,
        starts: Starts<'_>,
        (ratio, fixed): (&mut [f64], &mut [f64]),
    ) {
        let Starts {
            levels,
            glides,
            turns,
            depths,
            slides,
        } = starts;
        // ℓ, and then A·ℓ.
        match (self.shape, line) {
            _ if self.depth == 0.0 && self.depth_rate == 0.0 => fixed.fill(0.0),
            (Shape::Linear { slope, .. }, Some((rise, start))) => {
                for (fixed, &turns) in fixed.iter_mut().zip(turns) {
                    *fixed = slope.mul_add(samples, rise.mul_add(turns, start));
                }
            }
            (Shape::Constant(value) | Shape::Linear { value, .. }, _) => fixed.fill(value),
            (Shape::Sine { step, .. }, _) => {
                for (fixed, &turns) in fixed.iter_mut().zip(turns) {
                    *fixed = turns_after(turns, step, samples);
                }
                lanes::sin2pi(fixed);
                for fixed in fixed.iter_mut() {
                    *fixed = -*fixed;
                }
            }
        }
        for (fixed, &depth) in fixed.iter_mut().zip(depths) {
            *fixed = finite(finite(self.depth_rate.mul_add(samples, depth)) * *fixed);
        }
        for (fixed, &slide) in fixed.iter_mut().zip(slides.unwrap_or_default()) {
            *fixed = finite(*fixed + finite(self.lines.slide_slope.mul_add(samples, slide)));
        }
        // The glides fall by one factor, from wherever they are.
        let falling = self.falling(samples);
        let starts = levels.iter().zip(glides);
        for ((ratio, fixed), (&level, &glide)) in ratio.iter_mut().zip(fixed.iter()).zip(starts) {
            *ratio = finite(self.motion_from((level, glide), samples, falling) + fixed);
        }
    }

    /// The index-th of `count` parts of the piece under a rule, from 0: the
    /// whole piece in closed form where λ is linear on it, and elsewhere the
    /// part from L·index/count to L·(index + 1)/count, the last ending at L,
    /// with λ at the rule's instants (`crate::pitch::phase::gauss_instants`).
    /// Each boundary rounds within 2u·L of itself, and a part's length, the
    /// difference of two boundaries within a factor of 2 of each other, is
    /// exact (Sterbenz), so that the parts tile the piece exactly; an instant
    /// lies within u·L + u·h of its place, h the part's length, which moves λ
    /// there by its slope times that.
    #[must_use]
    pub fn part(&self, rule: Rule, count: u64, index: u64) -> Part {
        let periods = self.periods.map_or(1.0, |periods| periods.count);
        if let Some([pitch, slope, fixed_pitch, fixed_slope]) = self.linear() {
            return Part::Linear {
                length: self.length,
                pitch,
                slope,
                fixed_pitch,
                fixed_slope,
                periods,
            };
        }
        let count = count.max(1);
        let boundary = |index: u64| {
            if index >= count {
                self.length
            } else {
                self.length * count_f64(index) / count_f64(count)
            }
        };
        let start = boundary(index);
        let length = boundary(index.saturating_add(1)) - start;
        let (mut pitches, mut fixed) = ([0.0; HIGHEST], [0.0; HIGHEST]);
        let instants = gauss_instants(rule, length);
        for ((pitch, fixed), instant) in pitches.iter_mut().zip(&mut fixed).zip(instants).take(rule.order()) {
            (*pitch, *fixed) = self.at(start + instant);
        }
        Part::Rule {
            length,
            rule,
            pitches,
            fixed,
            periods,
        }
    }
}

/// A part as [`Parts`] holds it: a ruled part's pitches beside the others'.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Held {
    /// A linear part: its length and λ's start and slope in the two modes.
    Linear {
        /// Its length in samples.
        length: f64,
        /// λ at its start and its slope, in the ratio mode and the fixed mode.
        line: [f64; 4],
        /// The LFO's whole periods that it stands for.
        periods: f64,
    },
    /// A ruled part: its length, its rule and where its pitches begin.
    Rule {
        /// Its length in samples.
        length: f64,
        /// The rule.
        rule: Rule,
        /// The place of its first pitch.
        first: usize,
        /// The LFO's whole periods that it stands for.
        periods: f64,
    },
}

/// The parts of a sample, at most `osc.max_pieces` of them and as many of the
/// rules' evaluations as the budget's work allows, three a part of it (MATH
/// §2.5), held in memory that the engine takes when it is prepared, so that
/// the audio thread never allocates (DESIGN §5).
#[derive(Debug, PartialEq)]
pub struct Parts {
    /// The parts.
    held: Vec<Held>,
    /// The ruled parts' pitches in the ratio mode, n of them each.
    pitches: Vec<f64>,
    /// Their pitches in the fixed mode.
    fixed: Vec<f64>,
    /// The most that it holds, `osc.max_pieces`.
    limit: u64,
    /// Whether the walk gave the last sample's parts, not its fallback.
    walked: bool,
    /// Whether they take the LFO's whole periods together.
    summed: bool,
    /// Where the walk gave them, each of its pieces' start, the samples from
    /// the span's start to it, with the index of the piece's first part.
    starts: Vec<(f64, usize)>,
    /// The samples of the span that gave them.
    length: f64,
}

/// A copy of a vector's values with room for as many as the vector has room
/// for, taken now, so that the copy holds what the original would without
/// allocating later: a derived clone takes only the room that the values
/// fill, and the pushes that keep within their room would then drop values.
pub(crate) fn copied<T: Clone>(values: &[T], room: usize) -> Vec<T> {
    let mut copy = Vec::with_capacity(room.max(values.len()));
    copy.extend_from_slice(values);
    copy
}

impl Clone for Parts {
    fn clone(&self) -> Self {
        Self {
            held: copied(&self.held, self.held.capacity()),
            pitches: copied(&self.pitches, self.pitches.capacity()),
            fixed: copied(&self.fixed, self.fixed.capacity()),
            limit: self.limit,
            walked: self.walked,
            summed: self.summed,
            starts: copied(&self.starts, self.starts.capacity()),
            length: self.length,
        }
    }
}

impl Parts {
    /// Room for so many parts, at least 1, and three times as many pitches,
    /// or none where the memory cannot be had.
    #[must_use]
    pub fn new(limit: u64) -> Option<Self> {
        let limit = limit.max(1);
        let count = usize::try_from(limit).ok()?;
        let pitches = count.checked_mul(3)?;
        Some(Self {
            held: empty(count)?,
            pitches: empty(pitches)?,
            fixed: empty(pitches)?,
            limit,
            walked: false,
            summed: false,
            starts: empty(count)?,
            length: 0.0,
        })
    }

    /// Whether the pitch holds still over the span that gave them: its walk took
    /// one piece, on which λ is a line at a slope of 0 in either mode.
    #[must_use]
    pub fn still(&self) -> bool {
        let line = |part| matches!(part, Part::Linear { slope, fixed_slope, .. } if slope == 0.0 && fixed_slope == 0.0);
        self.walked && self.len() == 1 && self.get(0).is_some_and(line)
    }

    /// Whether the walk gave the last sample's parts, not its fallback (MATH
    /// §2.5).
    #[must_use]
    pub const fn walked(&self) -> bool {
        self.walked
    }

    /// The count of the parts that lie before so many samples from the span's
    /// start, where a piece of the walk that gave them starts there or the
    /// span ends there: the parts that a walk of the span up to there gives,
    /// which takes the same pieces before it (MATH §2.5), but where a stretch
    /// of that shorter span lets its walk take whole periods together that
    /// this walk, nearer the highest pitch on its longer stretch, did not
    /// ([`Periods`]). None where the walk fell back or no piece starts there.
    #[must_use]
    #[expect(
        clippy::float_cmp,
        reason = "a piece that starts at these samples, or a span that ends there, exactly"
    )]
    pub fn prefix(&self, samples: f64) -> Option<usize> {
        if !self.walked {
            return None;
        }
        if samples == self.length {
            return Some(self.held.len());
        }
        let index = self.starts.partition_point(|&(start, _)| start < samples);
        self.starts
            .get(index)
            .filter(|&&(start, _)| start == samples)
            .map(|&(_, first)| first)
    }

    /// Whether the last sample's parts take the LFO's whole periods together
    /// ([`Periods`]).
    #[must_use]
    pub const fn summed(&self) -> bool {
        self.summed
    }

    /// The count of the last sample's parts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.held.len()
    }

    /// Whether the last sample has no parts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The index-th part of the last sample.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<Part> {
        let held = self.held.get(index)?;
        Some(match *held {
            Held::Linear { length, line, periods } => {
                let [pitch, slope, fixed_pitch, fixed_slope] = line;
                Part::Linear {
                    length,
                    pitch,
                    slope,
                    fixed_pitch,
                    fixed_slope,
                    periods,
                }
            }
            Held::Rule {
                length,
                rule,
                first,
                periods,
            } => {
                let (mut pitches, mut fixed) = ([0.0; HIGHEST], [0.0; HIGHEST]);
                let last = first + rule.order();
                pitches[..rule.order()].copy_from_slice(&self.pitches[first..last]);
                fixed[..rule.order()].copy_from_slice(&self.fixed[first..last]);
                Part::Rule {
                    length,
                    rule,
                    pitches,
                    fixed,
                    periods,
                }
            }
        })
    }

    /// The parts of the last sample, in their order.
    pub fn iter(&self) -> impl Iterator<Item = Part> + '_ {
        (0..self.held.len()).filter_map(|index| self.get(index))
    }

    /// The most parts that it holds.
    #[must_use]
    pub const fn limit(&self) -> u64 {
        self.limit
    }

    /// An operator's increment over the parts, in turns, for its frequency
    /// ratio over the engine's rate, its pitch's constant and its mode: the
    /// parts' increments ([`Part::increment`]) summed in their order, each sum
    /// within u of itself.
    #[must_use]
    pub fn increment(&self, ratio: f64, constant: f64, fixed: bool) -> f64 {
        self.increment_over(0..self.held.len(), 0.0, ratio, constant, fixed)
    }

    /// An operator's increment over a run of the parts, in turns, added to a
    /// sum, as [`Parts::increment`] sums them: the parts' increments added to
    /// it in their order, so that a sum over the parts before an index, carried
    /// on over those from it, is the sum over both. An index
    /// beyond the parts takes none.
    #[must_use]
    pub fn increment_over(&self, run: Range<usize>, sum: f64, ratio: f64, constant: f64, fixed: bool) -> f64 {
        self.held.get(run).unwrap_or_default().iter().fold(sum, |sum, held| {
            let increment = match *held {
                Held::Linear { length, line, .. } => linear_part(ratio, constant, fixed, length, line),
                Held::Rule {
                    length, rule, first, ..
                } => {
                    let pitches = if fixed { &self.fixed } else { &self.pitches };
                    rule_part(ratio, constant, length, rule, &pitches[first..first + rule.order()])
                }
            };
            finite(sum + increment)
        })
    }

    /// Lets go of the last sample's parts.
    fn clear(&mut self) {
        self.held.clear();
        self.pitches.clear();
        self.fixed.clear();
        self.walked = false;
        self.summed = false;
        self.starts.clear();
        self.length = 0.0;
    }

    /// Holds a part more, where it has room, which the walk's budget keeps.
    fn push(&mut self, part: &Part) {
        if self.held.len() >= self.held.capacity() {
            return;
        }
        match *part {
            Part::Linear {
                length,
                pitch,
                slope,
                fixed_pitch,
                fixed_slope,
                periods,
            } => self.held.push(Held::Linear {
                length,
                line: [pitch, slope, fixed_pitch, fixed_slope],
                periods,
            }),
            Part::Rule {
                length,
                rule,
                pitches,
                fixed,
                periods,
            } => {
                let first = self.pitches.len();
                if first + rule.order() > self.pitches.capacity() {
                    return;
                }
                self.pitches.extend_from_slice(&pitches[..rule.order()]);
                self.fixed.extend_from_slice(&fixed[..rule.order()]);
                self.held.push(Held::Rule {
                    length,
                    rule,
                    first,
                    periods,
                });
            }
        }
    }
}

/// A voice's portamento as its pitch takes it (MATH §7.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Portamento {
    /// None: the voice sounds its note's own pitch.
    Still,
    /// A glide, in octaves or in keys.
    Glide(Glide),
    /// A glissando, in keys.
    Glissando(Glissando),
}

impl Portamento {
    /// The instant of its next change: a glide's arrival or a glissando's next
    /// step.
    fn end(&self) -> Option<Instant> {
        match self {
            Self::Still => None,
            Self::Glide(glide) => glide.end(),
            Self::Glissando(glissando) => glissando.end(),
        }
    }

    /// Its changes at or before an instant: a glide's arrival, and a
    /// glissando's steps in closed form (`Glissando::advance`).
    pub fn advance(&mut self, to: Instant) {
        match self {
            Self::Still => {}
            Self::Glide(glide) => {
                if glide.end().is_some_and(|end| end <= to) {
                    glide.next();
                }
            }
            Self::Glissando(glissando) => glissando.advance(to),
        }
    }

    /// A glide's offset at an instant in octaves and its rate, none where there
    /// is no glide: under 12-TET a key is a twelfth of an octave.
    fn glide(&self, at: Instant) -> Option<(f64, f64)> {
        match self {
            Self::Glide(glide) => {
                let offset = glide.offset(at);
                let octaves = match glide.unit() {
                    Unit::Octaves => offset,
                    Unit::Keys => offset / 12.0,
                };
                Some((octaves, glide.rate()))
            }
            Self::Still | Self::Glissando(_) => None,
        }
    }

    /// Its offset at an instant in keys of 12-TET's scale, twelve to an octave (MATH §2.6):
    /// a glide's and its rate, that of a glide in keys being the tuning's at the key that it
    /// has reached, or that of a glissando's key that sounds, toward the key of a place.
    fn keys(&self, at: Instant, place: Place<'_>) -> (f64, Option<f64>) {
        match self {
            Self::Still => (0.0, None),
            Self::Glide(glide) => {
                let offset = glide.offset(at);
                let keys = match glide.unit() {
                    Unit::Octaves => finite(12.0 * offset),
                    Unit::Keys => place.semitones(offset),
                };
                (keys, Some(glide.rate()))
            }
            Self::Glissando(glissando) => (place.semitones(glissando.sounding(place)), None),
        }
    }

    /// Its offset at an instant in octaves, once [`Portamento::advance`] has
    /// taken it there: a glide's, that of a glide in keys being the tuning's at the key that
    /// it has reached, or that of a glissando's key that sounds, toward the key of a place.
    #[must_use]
    pub fn octaves(&self, at: Instant, place: Place<'_>) -> f64 {
        match self {
            Self::Still => 0.0,
            Self::Glide(glide) if glide.unit() == Unit::Keys => place.octaves(glide.offset(at)),
            Self::Glide(glide) => glide.offset(at),
            Self::Glissando(glissando) => place.octaves(glissando.sounding(place)),
        }
    }

    /// How many keys from the key of a place it has its note at an instant, once
    /// [`Portamento::advance`] has taken it there: those of a glide in keys and of a
    /// glissando, and those at which the pitch of a glide in octaves lies ([`Place::keys`]).
    #[must_use]
    pub fn reached(&self, at: Instant, place: Place<'_>) -> f64 {
        match self {
            Self::Still => 0.0,
            Self::Glide(glide) if glide.unit() == Unit::Keys => glide.offset(at),
            Self::Glide(glide) => place.keys(glide.offset(at)),
            Self::Glissando(glissando) => glissando.sounding(place),
        }
    }

    /// The keys that it adds to its note at an instant where it moves the note through the
    /// tuning's: a glissando's, which hold still, and a glide's offset with its rate.
    fn through(&self, at: Instant, place: Place<'_>) -> (f64, (f64, f64)) {
        match self {
            Self::Still => (0.0, (0.0, 0.0)),
            Self::Glide(glide) => (0.0, (self.reached(at, place), glide.rate())),
            Self::Glissando(glissando) => (glissando.sounding(place), (0.0, 0.0)),
        }
    }
}

/// The signals that move a voice's pitch within a sample (MATH §2.4), as they
/// are at the sample's start.
#[derive(Debug, Clone, Copy)]
pub struct Signals<'a> {
    /// The voice's pitch envelope.
    pub pitch_envelope: PitchEnvelope,
    /// Its parameters.
    pub pitch_parameters: &'a peg::Parameters,
    /// The voice's portamento.
    pub portamento: Portamento,
    /// The voice's key after transposition k′ in its tuning, toward which the portamento
    /// goes (MATH §2.1).
    pub place: Place<'a>,
    /// The note's way through its tuning's keys, where the bend, the per-note pitch and the
    /// portamento take it along one (MATH §2.1), none where they move its pitch.
    pub through: Option<Through<'a>>,
    /// The LFO that the voice takes, its part's or its own (MATH §6.5).
    pub lfo: &'a Lfo,
    /// The LFO's wave.
    pub wave: Wave,
    /// σ(PMS), in octaves (`crate::control::pitch_sensitivity`).
    pub sensitivity: f64,
    /// PMD, the depth of the LFO's pitch modulation.
    pub depth: f64,
    /// AMD, the depth of the LFO's amplitude modulation, where an operator takes it:
    /// the walk then splits where the modulation's depth meets the room that the EG
    /// bias leaves it (MATH §7.2, §10.10).
    pub tremolo: Option<f64>,
    /// What the controllers give where they rest, or go to while `hands` move them.
    pub controllers: Depths,
    /// What moves the controllers, none where each has come to rest (MATH §7.1).
    pub hands: Option<Hands<'a>>,
    /// The engine's rate fₑ.
    pub sample_rate: f64,
    /// The highest of the voice's operators' constants c, in octaves (MATH
    /// §2.2, §2.3): whole periods are taken together only where c, λ's largest
    /// magnitude on them and log₂ N sum to 1023 octaves at most, as the pitch
    /// is held there ([`Periods`]).
    pub highest: f64,
}

impl Signals<'_> {
    /// A = σ(PMS)·D at a fade and a depth of the controllers, D the depth of the LFO's
    /// pitch modulation, the first evaluation of `crate::control::modulation`'s: within
    /// u|A| of σ times D as it rounds.
    fn depth_at(&self, fade: f64, controllers: Limited) -> f64 {
        finite(self.sensitivity * modulation(self.depth, fade, controllers).value)
    }

    /// λ at an instant by the signals' own laws, in the ratio mode and in the fixed mode, as
    /// the fallbacks take it, the pitch envelope and the portamento taken there.
    fn moved_at(&self, envelope: &PitchEnvelope, portamento: &Portamento, at: Instant) -> (f64, f64) {
        let (depths, slide) = self.hands.map_or((self.controllers, 0.0), |hands| hands.at(at));
        let depth = self.depth_at(self.lfo.fade(at), depths.pitch);
        let lfo = finite(depth * self.lfo.wave(at, self.wave));
        let level = envelope.level(at);
        let (ratio, slide) = self.slid(portamento, slide, at);
        let fixed = finite(lfo + slide);
        (finite(finite(level + ratio) + fixed), fixed)
    }

    /// What the portamento adds to λ in the ratio mode at an instant beside the slide, and
    /// the slide, from one in twelfths of a key: these are octaves of pitch, but where they
    /// take the note through its tuning's keys.
    pub(crate) fn slid(&self, portamento: &Portamento, slide: f64, at: Instant) -> (f64, f64) {
        slid(self.place, self.through.as_ref(), portamento, slide, at)
    }

    /// What moves λ from an instant on, τ samples into a walk, the pitch envelope and the
    /// portamento taken there: they, the slide, and up to where these hold, an end at the
    /// latest.
    fn moving(
        &self,
        (envelope, portamento): (&PitchEnvelope, &Portamento),
        given: Lines,
        at: Instant,
        (samples, end): (f64, f64),
    ) -> (Moved, Lines, f64) {
        let Some(bent) = self.bent(portamento, &given, at, (samples, end)) else {
            return (moving_at(envelope, portamento, self.place, at), given, end);
        };
        let lines = Lines {
            slide: bent.slide,
            slide_slope: bent.slide_slope,
            ..given
        };
        let moved = self.moving_on(envelope, portamento, Some(&bent), 0.0, at);
        (moved, lines, (samples + bent.length).at_most(end))
    }

    /// What the bend, the per-note pitch and the portamento make of the pitch from an instant
    /// on, τ samples into a walk and up to an end at the latest, where they take the note
    /// through its tuning's keys.
    fn bent(&self, portamento: &Portamento, given: &Lines, at: Instant, (samples, end): (f64, f64)) -> Option<Bent> {
        let through = self.through?;
        let (held, glide) = portamento.through(at, self.place);
        let keys = [given.slide, given.slide_slope].map(|slide| finite(12.0 * slide));
        Some(through.over(keys, held, glide, (samples, end - samples)))
    }

    /// What moves the pitch but the LFO at an instant so many samples after the one from
    /// which the note's way through its tuning's keys is given, if it takes one.
    fn moving_on(
        &self,
        envelope: &PitchEnvelope,
        portamento: &Portamento,
        bent: Option<&Bent>,
        gone: f64,
        at: Instant,
    ) -> Moved {
        let Some(bent) = bent else {
            return moving_at(envelope, portamento, self.place, at);
        };
        let (_, (offset, rate)) = portamento.through(at, self.place);
        let glide = finite(bent.per_key * offset);
        let slope = if envelope.moves(at) { envelope.slope() } else { 0.0 };
        let beside = finite(bent.beside_slope.mul_add(gone, bent.beside));
        Moved {
            pitch: finite(envelope.level(at) + beside),
            slope: finite(slope + bent.beside_slope),
            glide,
            beyond: finite(Key::BEYOND * bent.per_key.abs()),
            rate: if glide == 0.0 { 0.0 } else { rate },
        }
    }

    /// The samples from an instant to where the rates' key under `scaling.rate_key =
    /// frequency` leaves the line of the tuning on which a glide has it, up to an end.
    fn rates_leave(&self, at: Instant, end: f64) -> f64 {
        if self.through.is_none() {
            return end;
        }
        let (_, (offset, rate)) = self.portamento.through(at, self.place);
        gliding(self.place, (offset, rate), (0.0, end)).length.at_most(end)
    }

    /// What moves the controllers from an instant on, in the samples from there.
    fn course(&self, from: Instant) -> Option<Course> {
        self.hands.map(|hands| hands.course(from))
    }

    /// What the controllers give from τ samples into a walk on, up to an end at the latest
    /// before which the LFO's fade keeps to one stage: up to where one of their laws changes
    /// ([`Course::stretch`]), the second evaluation of the depth of the LFO's pitch meets
    /// its limit (MATH §0.7), or that of its amplitude the room that the EG bias leaves
    /// it, 255/256 − b₂ (§7.2), where an operator takes it.
    ///
    /// Each corner lies where a line of a few terms of magnitude 1 at most on the scales
    /// meets 255/256: within a few u of those over the line's slope. The depths are
    /// continuous there, so that a part of the pitch split near one errs by the second order
    /// of the distance.
    fn stretch(&self, course: Option<&Course>, fade: &Fade, samples: f64, end: f64) -> Stretch {
        let still = || Stretch {
            lines: Lines::still(self.controllers),
            end,
            stairs: 0.0,
        };
        let mut stretch = course.map_or_else(still, |course| course.stretch(samples, end));
        let middle = middle(samples, stretch.end);
        let fades = [fade.at(samples, middle), fade.slope(middle)];
        let Lines { depths, slopes, .. } = stretch.lines;
        // A second evaluation at τ and its slope, with a bias of its own.
        let length = stretch.end - samples;
        let meeting = |parameter: f64, controllers: [Limited; 2], bias: [f64; 2]| {
            let [value, slope] = [0, 1].map(|n| swell(parameter, fades[n], controllers[n]).on_scale + bias[n]);
            crossing((value, slope), SATURATION, 2.0 + value.abs() + bias[0].abs(), length)
        };
        let saturates = meeting(self.depth, [depths.pitch, slopes.pitch], [0.0; 2]);
        let meets = self.tremolo.and_then(|tremolo| {
            let bias = [depths.bias.on_scale, slopes.bias.on_scale];
            meeting(tremolo, [depths.amplitude, slopes.amplitude], bias)
        });
        for corner in [saturates, meets].into_iter().flatten() {
            let corner = samples + corner;
            if corner > samples && corner < stretch.end {
                stretch.end = corner;
            }
        }
        stretch
    }
}

/// What a portamento adds to λ in the ratio mode at an instant beside the slide, and the
/// slide, one in twelfths of a key given ([`Signals::slid`]).
pub(crate) fn slid(
    place: Place<'_>,
    through: Option<&Through<'_>>,
    portamento: &Portamento,
    slide: f64,
    at: Instant,
) -> (f64, f64) {
    let Some(through) = through else {
        return (portamento.octaves(at, place), slide);
    };
    let keys = finite(12.0 * slide);
    let fixed = through.octaves(keys);
    let ratio = through.octaves(finite(keys + portamento.reached(at, place)));
    (finite(ratio - fixed), fixed)
}

/// The way of a note's key along its tuning that a glide has it take toward the key of a
/// place from so many keys away at a rate, τ samples into a walk and over so many at most.
fn gliding(place: Place<'_>, (offset, rate): (f64, f64), over: (f64, f64)) -> Along {
    let way = Key {
        glide: offset,
        rate: if offset == 0.0 { 0.0 } else { rate },
        ..Key::still(place.key())
    };
    along(place, &way, over)
}

/// The rates' key under `scaling.rate_key = frequency` at an instant and its slope a sample
/// on the side after it, where the note goes through its tuning's keys (MATH §2.1, §2.6): the
/// key of 12-TET's scale at the pitch of the key that a glide in keys has reached, and twelve
/// keys an octave of the pitch envelope's level, the pitch envelope and the portamento taken
/// to the instant.
pub(crate) fn rates_from(
    at: Instant,
    place: Place<'_>,
    envelope: &PitchEnvelope,
    portamento: &Portamento,
) -> (f64, f64) {
    let (_, (offset, rate)) = portamento.through(at, place);
    let way = gliding(place, (offset, rate), (0.0, 1.0));
    let falling = if offset == 0.0 {
        0.0
    } else {
        -finite(rate * finite(offset.abs() + Key::BEYOND)).copysign(offset)
    };
    let slope = if envelope.moves(at) { envelope.slope() } else { 0.0 };
    let octaves = finite(envelope.level(at) + portamento.octaves(at, place));
    (
        finite(12.0_f64.mul_add(octaves, place.measured())),
        finite(12.0 * finite(slope + finite(way.per_key * falling))),
    )
}

/// The middle of a stretch between two instants, or an instant in it where it has no end.
fn middle(samples: f64, end: f64) -> f64 {
    if end.is_finite() {
        samples + (end - samples) / 2.0
    } else {
        samples + 1.0
    }
}

/// The LFO's grid of corners and edges within a sample: half a turn for the
/// triangle and the square, a turn for the saws and the sample and hold, and
/// none for the sine or a phase that stands still (MATH §6.2).
#[derive(Debug, Clone, Copy)]
struct Grid {
    /// The phase φ at the sample's start, in [0, 1).
    turns: f64,
    /// Its advance s a sample, 0 where it stands still.
    step: f64,
    /// The cells' width in turns, 1/2 or 1, or 0 where there are none.
    width: f64,
    /// The draws that the LFO had made by the sample's start.
    draws: u64,
}

impl Grid {
    /// The grid of an LFO's wave at an instant.
    fn new(lfo: &Lfo, wave: Wave, at: Instant) -> Self {
        let raw = lfo.step();
        let step = if raw < STILL { raw } else { 0.0 };
        let width = match wave {
            _ if step <= 0.0 => 0.0,
            Wave::Triangle | Wave::Square => 0.5,
            Wave::SawDown | Wave::SawUp | Wave::SampleAndHold => 1.0,
            Wave::Sine => 0.0,
        };
        Self {
            turns: lfo.turns(at),
            step,
            width,
            draws: lfo.draws(at),
        }
    }

    /// The fraction of its period at which the cell of the sample's start begins, 0 for
    /// a wave without cells.
    fn first(&self) -> f64 {
        self.cell(0.0) * self.width
    }

    /// The samples from the sample's start to the start of cell k, where the
    /// phase φ + sτ, counted on from φ without its whole turns taken away,
    /// reaches k·w, w the cells' width: (k·w − φ)/s, rounding within u of the
    /// difference and u of the quotient, non-decreasing in k, and at or below
    /// 0 for the cell that holds φ.
    fn start_of(&self, cell: f64) -> f64 {
        finite(cell * self.width - self.turns) / self.step
    }

    /// The cell that holds the instant just after τ samples from the sample's
    /// start: the last whose start lies at or before τ, found from the phase
    /// there, ⌊(φ + sτ)/w⌋, and checked against the cells' starts as
    /// [`Grid::start_of`] gives them, so that the walk's pieces meet the grid
    /// exactly. The walk takes a grid only where a sample holds fewer cells
    /// than its budget of parts, s/w below 2³², where the phase there lies
    /// within u·sτ of itself, far less than a cell, and the estimate within
    /// one cell of the cell that the starts give.
    fn cell(&self, samples: f64) -> f64 {
        if self.width <= 0.0 {
            return 0.0;
        }
        let (high, low) = two_product(self.step, samples);
        let mut cell = (((high + low) + self.turns) / self.width).floor().at_least(0.0);
        if cell > 0.0 && self.start_of(cell) > samples {
            cell -= 1.0;
        }
        if self.start_of(cell + 1.0) <= samples {
            cell += 1.0;
        }
        cell
    }

    /// The samples from the sample's start to the start of the cell after one.
    fn next(&self, cell: f64) -> Option<f64> {
        (self.width > 0.0).then(|| self.start_of(cell + 1.0))
    }

    /// The cells that a sample holds, about: s/w, 0 where there are none.
    fn cells(&self) -> f64 {
        if self.width > 0.0 { self.step / self.width } else { 0.0 }
    }

    /// The wave on a cell from τ samples on (MATH §6.2): its value there from
    /// the phase within the cell's period, f = φ + sτ less the period's start,
    /// held within the cell, and its slope; the sample and hold's value of the
    /// draws made by the cell; and the sine's phase.
    fn shape(&self, lfo: &Lfo, wave: Wave, cell: f64, samples: f64) -> Shape {
        if self.step <= 0.0 {
            let held = if wave == Wave::SampleAndHold {
                lfo.held(self.draws)
            } else {
                0.0
            };
            return Shape::Constant(shape(wave, self.turns, held));
        }
        let period = (cell * self.width).floor();
        let (high, low) = two_product(self.step, samples);
        let within = ((high - period) + low) + self.turns;
        let (first, last) = if self.width < 1.0 {
            let half = cell * self.width - period;
            (half, half + 0.5)
        } else {
            (0.0, 1.0)
        };
        let f = within.clamp(first, last);
        let s = self.step;
        if let Some((rise, start)) = line_of(wave, first) {
            return Shape::Linear {
                value: rise.mul_add(f, start),
                slope: rise * s,
            };
        }
        match wave {
            Wave::Square => Shape::Constant(if first < 0.5 { -1.0 } else { 1.0 }),
            Wave::SampleAndHold => Shape::Constant(lfo.held(self.draws.wrapping_add(whole(cell)))),
            Wave::Triangle | Wave::SawDown | Wave::SawUp | Wave::Sine => Shape::Sine {
                turns: turns_after(self.turns, s, samples),
                step: s,
            },
        }
    }
}

/// The line that a wave takes in its phase f on a cell that begins at a fraction of its
/// period (MATH §6.2): its rise a turn and its value at f = 0; none for the waves that
/// take none.
fn line_of(wave: Wave, first: f64) -> Option<(f64, f64)> {
    match wave {
        Wave::Triangle if first < 0.5 => Some((-4.0, 1.0)),
        Wave::Triangle => Some((4.0, -3.0)),
        Wave::SawDown => Some((-2.0, 1.0)),
        Wave::SawUp => Some((2.0, -1.0)),
        Wave::Square | Wave::Sine | Wave::SampleAndHold => None,
    }
}

/// An edge of the LFO's wave inside a span of a sample (MATH §6.2, §10.9): the
/// samples from the span's start to it, and the wave's value ℓ just before it
/// and from it on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// The samples from the span's start to it, above 0 and below the span's
    /// length.
    pub samples: f64,
    /// ℓ just before it.
    pub before: f64,
    /// ℓ from it on.
    pub after: f64,
}

/// The edges of the LFO's wave inside a span of a sample from an instant, in
/// their order (MATH §6.2, §10.9): the square's at each half turn, a saw's and
/// the sample and hold's at each wrap, where the walk's grid puts the start of
/// its cell, as the walk splits a sample there; none for the triangle and the
/// sine, whose waves have no edge, nor for a phase that stands still. ℓ on
/// either side is the wave on the cell before the edge and on the cell after
/// it, taken at the edge and held within its cell, as the walk takes the wave
/// on a cell: the square's two values, a saw's ends, and the values that the
/// sample and hold drew before the edge and at it.
pub fn edges(lfo: &Lfo, wave: Wave, from: Instant, length: f64) -> impl Iterator<Item = Edge> + '_ {
    let grid = Grid::new(lfo, wave, from);
    let edged = matches!(wave, Wave::Square | Wave::SawDown | Wave::SawUp | Wave::SampleAndHold) && grid.width > 0.0;
    let first = edged.then(|| grid.cell(0.0) + 1.0);
    core::iter::successors(first, |cell| Some(cell + 1.0))
        .map(move |cell| (cell, grid.start_of(cell)))
        .take_while(move |&(_, samples)| samples < length)
        .map(move |(cell, samples)| Edge {
            samples,
            before: value_of(grid.shape(lfo, wave, cell - 1.0, samples)),
            after: value_of(grid.shape(lfo, wave, cell, samples)),
        })
}

/// ℓ at a piece's start: its constant, its line's value, or its sine's.
fn value_of(shape: Shape) -> f64 {
    match shape {
        Shape::Constant(value) | Shape::Linear { value, .. } => value,
        Shape::Sine { turns, .. } => -sin2pi(turns),
    }
}

/// A whole count of cells as a u64 modulo 2⁶⁴, as the random source takes its
/// indices (MATH §6.3): a binary64 at or beyond 2⁶⁴ is a multiple of 2¹², and
/// its remainder by 2⁶⁴, cell − 2⁶⁴⌊cell/2⁶⁴⌋, is exact, the quotient, the
/// floor and the product being exact and the difference a multiple of the
/// cell's own step below 2⁶⁴.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly"
)]
fn whole(cell: f64) -> u64 {
    (cell - TWO_TO_64 * (cell / TWO_TO_64).floor()) as u64
}

/// 2⁶⁴.
const TWO_TO_64: f64 = 18_446_744_073_709_551_616.0;

/// Where the fade of the LFO's delay is within a sample (MATH §6.4): w as a
/// line from an anchor, 0 before its rise and 1 after it.
#[derive(Debug, Clone, Copy)]
struct Fade {
    /// The samples from the sample's start to the rise's start, at or below 0
    /// where it had begun.
    rise: f64,
    /// The samples to where it is full, +∞ where it never is within any time.
    full: f64,
    /// The rise's length in samples.
    length: f64,
    /// w at the rise's anchor: 0 at its start, or w at the sample's start
    /// where it rises there.
    from: f64,
}

impl Fade {
    /// The fade of an LFO from an instant on.
    fn new(fading: Fading) -> Self {
        match (fading.rise, fading.full) {
            (Some(rise), full) => Self {
                rise,
                full: full.unwrap_or(f64::INFINITY),
                length: fading.length,
                from: 0.0,
            },
            (None, Some(full)) => Self {
                rise: 0.0,
                full,
                length: fading.length,
                from: fading.depth,
            },
            (None, None) => Self {
                rise: f64::NEG_INFINITY,
                full: f64::NEG_INFINITY,
                length: 0.0,
                from: 1.0,
            },
        }
    }

    /// w at τ samples by the law of the stage that holds a piece's middle, so
    /// that a piece takes its stage's line at both its ends: 0 before the rise,
    /// the rise's line, and 1 once full. The rise's line rounds within u of
    /// the difference and u of the quotient and u of the sum.
    fn at(&self, samples: f64, middle: f64) -> f64 {
        if middle >= self.full {
            1.0
        } else if middle < self.rise {
            0.0
        } else {
            self.from + (samples - self.rise) / self.length
        }
    }

    /// w's slope a sample on a piece whose middle lies so many samples on: 1
    /// over the rise's length within the rise, and 0 outside it, the stage
    /// taken as [`Fade::at`] takes it.
    fn slope(&self, middle: f64) -> f64 {
        if middle >= self.full || middle < self.rise || self.length <= 0.0 {
            0.0
        } else {
            finite(1.0 / self.length)
        }
    }
}

/// What moves the pitch but the LFO at an instant, as a piece from there takes it: the
/// pitch envelope's level with a glissando's key that sounds, its slope while its segment
/// moves, and a glide's offset with its law's rate, 0 where there is none.
#[derive(Debug, Clone, Copy)]
struct Moved {
    /// P.
    pitch: f64,
    /// b.
    slope: f64,
    /// d.
    glide: f64,
    /// q.
    beyond: f64,
    /// ρ.
    rate: f64,
}

/// [`Moved`] at an instant at which the envelope's and the portamento's own ends before
/// it are passed, toward the key of a place.
fn moving_at(envelope: &PitchEnvelope, portamento: &Portamento, place: Place<'_>, at: Instant) -> Moved {
    let (glide, rate) = portamento
        .glide(at)
        .filter(|(offset, _)| *offset != 0.0)
        .unwrap_or((0.0, 0.0));
    let held = match portamento {
        Portamento::Glissando(glissando) => place.octaves(glissando.sounding(place)),
        Portamento::Still | Portamento::Glide(_) => 0.0,
    };
    Moved {
        pitch: finite(envelope.level(at) + held),
        slope: if envelope.moves(at) { envelope.slope() } else { 0.0 },
        glide,
        beyond: Unit::Octaves.quarter(),
        rate,
    }
}

/// The LFO's depths over a piece: the pitch's at its start, the slope of the line through
/// its ends and the slope by its law; its fade there with its slope; and whether the
/// amplitude's lies past its room.
#[derive(Debug, Clone, Copy)]
struct Swelling {
    /// A.
    depth: f64,
    /// A's line's slope a sample, which may lie beyond binary64.
    slope: f64,
    /// A's slope a sample by its law.
    rate: f64,
    /// w.
    fade: f64,
    /// w's slope a sample.
    fade_slope: f64,
    /// Whether the second evaluation of the amplitude modulation's depth lies past the room
    /// that the EG bias leaves it.
    past: bool,
}

impl Swelling {
    /// Those over a piece between two instants of a sample, so many samples from its
    /// start, in the stage of the fade that holds the piece's middle, the controllers as
    /// `lines` give them from its start on. A's slope by its law is σ·(d₁w′ + c₁′) where the
    /// middle's depth lies below its limit, and σ times what the two evaluations' slopes
    /// differ by past it (MATH §0.7, [`Limited::slope`]).
    fn over(signals: &Signals<'_>, fade: &Fade, lines: &Lines, samples: f64, next: f64) -> Self {
        let length = next - samples;
        let half = length / 2.0;
        let middle = samples + half;
        let (start, slope) = (fade.at(samples, middle), fade.slope(middle));
        let depth = signals.depth_at(start, lines.depths.pitch);
        let depth_end = signals.depth_at(fade.at(next, middle), lines.depths_at(length).pitch);
        // On which side of their limits the depths lie, by their second evaluations there.
        let (there, depths) = (fade.at(middle, middle), lines.depths_at(half));
        let saturated = swell(signals.depth, there, depths.pitch).on_scale > SATURATION;
        let past = signals.tremolo.is_some_and(|tremolo| {
            swell(tremolo, there, depths.amplitude).on_scale + depths.bias.on_scale > SATURATION
        });
        let rate = swell(signals.depth, slope, lines.slopes.pitch).slope(0.0, saturated);
        Self {
            depth,
            slope: (depth_end - depth) / length,
            rate: finite(signals.sensitivity * rate),
            fade: start,
            fade_slope: slope,
            past,
        }
    }
}

/// What the controllers give from an instant to where a walk from there splits next, whatever
/// the split moves: at a corner of the pitch envelope, a change of the portamento,
/// a corner or an edge of the LFO's wave, a stage of its fade, a corner of what the
/// controllers give or of its depths ([`Signals::stretch`], MATH §2.5), or a key that the note
/// passes on its way through its tuning's, and its glide without the bend, as the rates' key
/// goes (§2.6); its end infinity where it never does.
pub(crate) fn until_split(from: Instant, signals: &Signals<'_>) -> Stretch {
    let grid = Grid::new(signals.lfo, signals.wave, from);
    let fade = Fade::new(signals.lfo.fading(from));
    let since = |instant: Option<Instant>| instant.map(|instant| instant.samples_since(from));
    let window = earliest(
        0.0,
        f64::INFINITY,
        [
            since(signals.pitch_envelope.corner()),
            since(signals.portamento.end()),
            grid.next(grid.cell(0.0)),
            Some(fade.rise),
            Some(fade.full),
        ],
    );
    let mut stretch = signals.stretch(signals.course(from).as_ref(), &fade, 0.0, window);
    if let Some(bent) = signals.bent(&signals.portamento, &stretch.lines, from, (0.0, stretch.end)) {
        let end = signals.rates_leave(from, bent.length);
        if end < stretch.end {
            stretch.end = end;
        }
    }
    stretch
}

/// The parts of the sample that runs one engine sample from an instant, as the
/// walk or the fallback gives them (MATH §2.5); the signals' own states are
/// left as they are, which [`advance`] then takes to the sample's end.
pub fn sample(parts: &mut Parts, from: Instant, signals: &Signals<'_>) {
    span(parts, from, 1.0, signals);
}

/// The parts of a span of a sample, so many samples from an instant, as
/// [`sample`] gives a whole sample's: walked through the same corners and
/// jumps, or past the budget on `osc.max_pieces` equal parts of the span; the
/// part of a sample up to an instant within it at which the relaxation takes
/// θ and g (MATH §9.6). A span of 1 is the sample.
pub fn span(parts: &mut Parts, from: Instant, length: f64, signals: &Signals<'_>) {
    let walked = walk(parts, from, length, signals);
    if !walked {
        fallback(parts, from, length, signals);
    }
    parts.walked = walked;
    parts.length = length;
}

/// The first piece of the walk from an instant over a sample, the signals
/// taken to it as the walk takes them, whole periods not taken together: the
/// signals' laws on the side after the instant (MATH §10.10); none where the
/// LFO's wave has as many corners and edges within a sample as `limit`, or the
/// depth of its pitch moves at a slope beyond binary64, where the walk gives
/// way to its fallback.
#[must_use]
pub fn first(at: Instant, signals: &Signals<'_>, limit: u64) -> Option<Piece> {
    let mut first = None;
    pieces_of(at, 1.0, signals, (count_f64(limit), false, true), |_, piece, _| {
        first = Some(*piece);
        false
    });
    first
}

/// The voice's λ and its slope on the side after an instant (MATH §10.10): its
/// first piece's from there ([`first`]) at its start ([`Piece::jet`]).
#[must_use]
pub fn after(at: Instant, signals: &Signals<'_>, limit: u64) -> Option<Moving> {
    first(at, signals, limit).map(|piece| piece.jet(0.0))
}

/// The signals' own states taken to an instant: the pitch envelope's segments
/// that end at or before it ended, and the portamento's changes made, as the
/// walk takes them within a sample.
pub fn advance(
    pitch_envelope: &mut PitchEnvelope,
    parameters: &peg::Parameters,
    portamento: &mut Portamento,
    to: Instant,
    sample_rate: f64,
) {
    while pitch_envelope.end().is_some_and(|end| end <= to) {
        let before = pitch_envelope.stage();
        pitch_envelope.next(parameters, sample_rate);
        if pitch_envelope.stage() == before {
            break;
        }
    }
    portamento.advance(to);
}

/// The instant τ samples after the start of a sample, exactly for τ from 0 to 1.
fn instant_after(from: Instant, samples: f64) -> Instant {
    from.after(samples).unwrap_or(from)
}

/// The instant τ samples into a span from its start: a change of the pitch
/// envelope's or the portamento's that lies τ samples on, its own instant, so
/// that the walk takes the change there however the samples since the span's
/// start round, which they do where the span starts within a sample; elsewhere
/// [`instant_after`].
#[expect(
    clippy::float_cmp,
    reason = "the change whose samples since the span's start are these, exactly"
)]
fn landing(from: Instant, samples: f64, changes: [Option<Instant>; 2]) -> Instant {
    changes
        .into_iter()
        .flatten()
        .find(|change| change.samples_since(from) == samples)
        .unwrap_or_else(|| instant_after(from, samples))
}

/// The least of the changes after τ, and of the span's end.
fn earliest<const N: usize>(samples: f64, end: f64, changes: [Option<f64>; N]) -> f64 {
    changes
        .into_iter()
        .flatten()
        .filter(|change| *change > samples)
        .fold(end, f64::at_most)
}

/// The walk over a span of a sample: its pieces between the instants where a
/// signal has a corner or a jump, and their parts, while the budget of
/// `osc.max_pieces` parts of the 3-point rule's work lasts, a part of the
/// n-point rule taking n/3 of it and a piece one at least ([`Sizing::cost`]);
/// false where it does not, and at once where the LFO's wave has more corners
/// and edges in the span than the budget, each of which would take a piece.
/// The budget keeps the parts within the room of [`Parts`]: each takes one of
/// it at least, and three of its pitches at most for each one.
fn walk(parts: &mut Parts, from: Instant, length: f64, signals: &Signals<'_>) -> bool {
    parts.clear();
    let mut budget = Budget::of(parts.limit);
    pieces_of(
        from,
        length,
        signals,
        (count_f64(parts.limit), true, true),
        |samples, piece, _| {
            let sizing = piece.sizing();
            let Some(count) = budget.take_sizing(sizing) else {
                return false;
            };
            if parts.starts.len() < parts.starts.capacity() {
                parts.starts.push((samples, parts.held.len()));
            }
            parts.summed |= piece.periods.is_some();
            for index in 0..count {
                parts.push(&piece.part(sizing.rule, count, index));
            }
            true
        },
    )
}

/// The pieces of a span of a sample's pitch between the instants where a
/// signal has a corner or a jump (MATH §2.5), each given to `visit` with the
/// samples from the span's start to its start, while `visit` takes it: false
/// where it does not, and at once where the LFO's wave has as many corners
/// and edges in the span as `limit`, each of which would take a piece, and
/// its periods are not taken together, or, with `lines`, where the depth of
/// the LFO's pitch changes over a piece at a slope that binary64 does not
/// hold, which only the rule at the instants that the fallback takes, at which
/// each signal is taken by its own law, keeps: the parts and the key's swing
/// take the depth's line through its values at a piece's ends, and the jets
/// its slope by its law ([`Piece::depth_rate`]), so that without `lines` such
/// a line is held at binary64's largest (MATH §0.5). With `periods`, the walk takes the
/// LFO's whole periods together where it turns twice or more on a stretch on
/// which nothing else has a corner or a jump and no glide moves
/// ([`whole_periods`]): it gives the first period's pieces, which stand for
/// the N ([`Periods`]), and goes on from the stretch's start plus N/s.
fn pieces_of(
    from: Instant,
    length: f64,
    signals: &Signals<'_>,
    (limit, periods, lines): (f64, bool, bool),
    mut visit: impl FnMut(f64, &Piece, Split) -> bool,
) -> bool {
    let grid = Grid::new(signals.lfo, signals.wave, from);
    let summable = periods && grid.step > 0.0 && signals.wave != Wave::SampleAndHold;
    if !summable && grid.cells() * length >= limit {
        return false;
    }
    let mut envelope = signals.pitch_envelope;
    let mut portamento = signals.portamento;
    let fade = Fade::new(signals.lfo.fading(from));
    let course = signals.course(from);
    let mut samples = 0.0;
    // The first of N whole periods, while the walk is within it: where it
    // ends, where the walk goes on after the N, and the periods.
    let mut whole: Option<(f64, f64, Periods)> = None;
    // What λ does where the piece about to start begins, and the bend's staircase before it.
    let mut split = Split::default();
    let mut climbed: Option<f64> = None;
    let edged = matches!(
        signals.wave,
        Wave::Square | Wave::SawDown | Wave::SawUp | Wave::SampleAndHold
    );
    while samples < length {
        let at = landing(from, samples, [envelope.corner(), portamento.end()]);
        advance(
            &mut envelope,
            signals.pitch_parameters,
            &mut portamento,
            at,
            signals.sample_rate,
        );
        let since = |instant: Option<Instant>| instant.map(|instant| instant.samples_since(from));
        let cell = grid.cell(samples);
        let window = earliest(
            samples,
            length,
            [
                since(envelope.corner()),
                since(portamento.end()),
                Some(fade.rise),
                Some(fade.full),
            ],
        );
        let Stretch {
            lines: given,
            end: window,
            stairs,
        } = signals.stretch(course.as_ref(), &fade, samples, window);
        split.slide = climbed.replace(stairs).is_some_and(|before| steps(before, stairs));
        let (moved, given, window) = signals.moving((&envelope, &portamento), given, at, (samples, window));
        if summable && whole.is_none() && moved.rate <= 0.0 {
            // λ's largest magnitude over the window: its pitch with a glide
            // that holds still and its line at the start, and the depth and the
            // slide at the ends, between which they are linear.
            let span = window - samples;
            let largest = [0.0, span].map(|gone| {
                let fade = fade.at(samples + gone, samples + span / 2.0);
                let depth = signals.depth_at(fade, given.depths_at(gone).pitch);
                finite(depth.abs() + given.slide_at(gone).abs())
            });
            let line = finite(finite(moved.pitch + moved.glide).abs() + finite(moved.slope.abs() * span));
            let largest = finite(line + largest[0].at_least(largest[1]));
            whole = whole_periods(samples, window, grid.step, finite(signals.highest + largest));
        }
        let end = whole.map_or(window, |(end, _, _)| end);
        let next = earliest(samples, end, [grid.next(cell)]);
        let mut swelling = Swelling::over(signals, &fade, &given, samples, next);
        if !swelling.slope.is_finite() {
            if lines {
                return false;
            }
            swelling.slope = finite(swelling.slope);
        }
        let shape = grid.shape(signals.lfo, signals.wave, cell, samples);
        let piece = Piece {
            periods: whole.map(|(_, _, periods)| periods),
            ..Piece::of(moved, swelling, given, shape, next - samples)
        };
        if !visit(samples, &piece, split) {
            return false;
        }
        // The piece ends where the LFO's cell does or the glissando steps where that lies
        // after its start and at or before its end, the end being the least of the changes
        // after the start; the bend has stepped where the next stretch's staircase is another.
        let ends = |change: f64| change > samples && change <= next;
        split = Split {
            edge: edged && grid.next(cell).is_some_and(ends),
            step: matches!(portamento, Portamento::Glissando(_)) && since(portamento.end()).is_some_and(ends),
            slide: false,
        };
        samples = next;
        if let Some((end, after, _)) = whole
            && next >= end
        {
            samples = after;
            whole = None;
        }
    }
    true
}

/// What λ does at the start of a piece of the walk (MATH §10.10): its value
/// jumps there where it is an edge of the LFO's square, saws or sample and
/// hold, a glissando's step, or a step of the bend on its way (§2.4, §7.1), and is
/// continuous at every other split; the fixed mode's, which no glissando moves, jumps at an
/// edge and at a bend's step alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Split {
    /// An edge of the LFO's wave.
    pub edge: bool,
    /// A glissando's step.
    pub step: bool,
    /// A step of the bend.
    pub slide: bool,
}

impl Split {
    /// Whether the ratio mode's λ jumps there.
    #[must_use]
    pub const fn jumps(self) -> bool {
        self.edge || self.step || self.slide
    }
}

/// A discontinuity of the voice's pitch inside a sample (MATH §10.10): the
/// samples from the sample's start to it, above 0 and at most 1, what λ does
/// there, and λ with its slope on either side of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Discontinuity {
    /// The samples from the sample's start to it.
    pub samples: f64,
    /// What λ does there.
    pub split: Split,
    /// λ and its slope just before it, with the LFO's wave and fade.
    pub before: Moving,
    /// λ and its slope just after it, with the LFO's wave and fade.
    pub after: Moving,
}

/// How far past a sample's end the walk that finds its discontinuities goes,
/// so that one that lies at the sample's end is a split of it like the others.
const BEYOND: f64 = 1.0 / 1024.0;

/// The discontinuities of the voice's pitch inside the sample that runs one
/// engine sample from an instant, in their order (MATH §10.10), calling
/// `visit` with each: the walk's splits after the sample's start and up to its
/// end, where a signal's law changes, at the pitch envelope's corners, a
/// glide's arrival, a glissando's steps, the LFO's corners and edges, the
/// corners of its fade and of its depths, and those of what the controllers give on their
/// way; λ and its slope on either side, the
/// law of the piece before at its end and the law of the piece after at its
/// start ([`Piece::jet`]), the value of the side after on both sides where λ
/// does not jump there ([`Split`]), P + G's where no glissando steps there, and
/// the LFO's wave and fade likewise, the wave's value the side after's but at an
/// edge, and the fade's and the depths' that the controllers give everywhere. The walk goes
/// on 1/1024 of a sample past the
/// sample's end, so that a discontinuity at its end is found as the others are,
/// whole periods not taken together. It takes no depth's line, which its jets
/// do not take, so that a line beyond binary64 within the sample or past its
/// end is held at binary64's largest and stops nothing; false, having found
/// none, where it gives way to its fallback at once, the LFO's wave having as
/// many corners and edges within the walk as `limit`. The caller takes none
/// where the phase's walk of the sample fell back or took whole periods
/// together ([`Parts::walked`], [`Parts::summed`]): where it walked, the pieces
/// that start within the sample are its own but for the last, which goes on
/// past the sample's end, and their lines within binary64.
pub fn discontinuities(from: Instant, signals: &Signals<'_>, limit: u64, mut visit: impl FnMut(Discontinuity)) -> bool {
    let mut before: Option<Piece> = None;
    let mut covered = false;
    let walked = pieces_of(
        from,
        1.0 + BEYOND,
        signals,
        (count_f64(limit), false, false),
        |samples, piece, split| {
            if samples > 1.0 {
                covered = true;
                return false;
            }
            if let Some(left) = before {
                let after = piece.jet(0.0);
                let mut ending = left.jet(left.length);
                if !split.jumps() {
                    ending.pitch = after.pitch;
                }
                // A step of the bend moves what a portamento adds to a note that goes through
                // its tuning's keys, whose intervals lie elsewhere then.
                if !(split.step || split.slide && signals.through.is_some()) {
                    ending.motion = after.motion;
                }
                if !(split.edge || split.slide) {
                    ending.fixed = after.fixed;
                }
                if !split.edge {
                    ending.wave = after.wave;
                }
                ending.fade = after.fade;
                ending.lines.depths = after.lines.depths;
                visit(Discontinuity {
                    samples,
                    split,
                    before: ending,
                    after,
                });
            }
            before = Some(*piece);
            true
        },
    );
    walked || covered
}

/// The LFO's whole periods within a window of a span, from τ samples to the
/// window's end, on which no signal but the LFO's wave has a corner or a jump
/// and no glide moves (MATH §2.5): N, the whole turns that the LFO's phase
/// makes on the window, which N/s keeps within it; where N is 2 at least and
/// the voice's highest pitch over the window, its highest constant and λ's
/// largest magnitude there, `highest`, lies log₂ N or more below 1023
/// octaves, so that no operator's pitch reaches 1023 octaves on the periods,
/// their shift included: the first period's end, τ + 1/s, the instant after
/// the N, τ + N/s, and the periods.
fn whole_periods(samples: f64, window: f64, step: f64, highest: f64) -> Option<(f64, f64, Periods)> {
    if step <= 0.0 {
        return None;
    }
    let mut count = finite((window - samples) * step).floor();
    while count >= 2.0 && samples + count / step > window {
        count -= 1.0;
    }
    if count < 2.0 || finite(highest + log2(count)) > HIGHEST_PITCH {
        return None;
    }
    Some((samples + 1.0 / step, samples + count / step, Periods { count, step }))
}

/// The fallback past the budget (MATH §2.5): the 3-point rule on
/// `osc.max_pieces` equal parts of the span, each signal taken at the rule's
/// instants by its own law, whatever its corners and jumps, across which a
/// higher order would gain nothing.
fn fallback(parts: &mut Parts, from: Instant, length: f64, signals: &Signals<'_>) {
    parts.clear();
    let count = parts.limit;
    let boundary = |index: u64| {
        if index >= count {
            length
        } else {
            length * count_f64(index) / count_f64(count)
        }
    };
    let mut envelope = signals.pitch_envelope;
    let mut portamento = signals.portamento;
    for index in 0..count {
        let start = boundary(index);
        let length = boundary(index + 1) - start;
        let (mut pitches, mut fixed) = ([0.0; HIGHEST], [0.0; HIGHEST]);
        let instants = gauss_instants(Rule::THREE, length);
        for ((pitch, fixed), instant) in pitches.iter_mut().zip(&mut fixed).zip(instants).take(3) {
            let at = instant_after(from, start + instant);
            advance(
                &mut envelope,
                signals.pitch_parameters,
                &mut portamento,
                at,
                signals.sample_rate,
            );
            (*pitch, *fixed) = signals.moved_at(&envelope, &portamento, at);
        }
        parts.push(&Part::Rule {
            length,
            rule: Rule::THREE,
            pitches,
            fixed,
            periods: 1.0,
        });
    }
}

/// A piece of a sample of the rates' key kᴿ (MATH §2.6, §4.7): where it starts
/// in the sample, its length, and the key's law on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyPiece {
    /// The samples from the sample's start to its start.
    pub start: f64,
    /// Its length in samples.
    pub length: f64,
    /// The key's law on it, from its start.
    pub key: Key,
    /// Whether the key jumps at its start, at an edge of the LFO's wave or a
    /// glissando's step, and is not merely bent there.
    pub jumps: bool,
}

/// The rates' key kᴿ over a sample (MATH §2.6, §4.7): its pieces between the
/// instants where the pitch envelope and the portamento give it a corner or a
/// jump, and, where it is the level's key under `scaling.key = pitch`, the
/// LFO too; or, past the budget of `osc.max_pieces`, the key at the rule's
/// three instants of that many equal parts of the sample (MATH §2.5), held in
/// memory that the engine takes when it is prepared.
#[derive(Debug, PartialEq)]
pub struct Keys {
    /// The pieces, where the walk takes them.
    pieces: Vec<KeyPiece>,
    /// The key at the rule's instants of each equal part, past the budget.
    nodes: Vec<[f64; 3]>,
    /// `osc.max_pieces`.
    limit: u64,
    /// Whether the walk took the pieces.
    walked: bool,
    /// The length of the span that they cover, 1 for a sample.
    length: f64,
}

impl Clone for Keys {
    fn clone(&self) -> Self {
        Self {
            pieces: copied(&self.pieces, self.pieces.capacity()),
            nodes: copied(&self.nodes, self.nodes.capacity()),
            limit: self.limit,
            walked: self.walked,
            length: self.length,
        }
    }
}

impl Keys {
    /// Room for so many pieces and parts, at least 1, or none where the memory
    /// cannot be had.
    #[must_use]
    pub fn new(limit: u64) -> Option<Self> {
        let limit = limit.max(1);
        let count = usize::try_from(limit).ok()?;
        let (pieces, nodes) = (empty(count)?, empty(count)?);
        Some(Self {
            pieces,
            nodes,
            limit,
            walked: true,
            length: 1.0,
        })
    }

    /// The most pieces or parts that it holds, `osc.max_pieces`.
    #[must_use]
    pub const fn limit(&self) -> u64 {
        self.limit
    }

    /// The length in samples of the span that the last walk covered, 1 for a
    /// whole sample.
    #[must_use]
    pub const fn length(&self) -> f64 {
        self.length
    }

    /// The pieces of the last sample, where the walk took them, and none where
    /// it took the rule's equal parts.
    #[must_use]
    pub fn pieces(&self) -> Option<&[KeyPiece]> {
        self.walked.then_some(self.pieces.as_slice())
    }

    /// The key at the rule's three instants of each equal part of the last
    /// sample, where the walk took them.
    #[must_use]
    pub fn nodes(&self) -> &[[f64; 3]] {
        &self.nodes
    }

    /// The key over the last span where it held still there, one piece over
    /// the whole span with neither a slope, a glide that moves nor a swing.
    #[must_use]
    pub fn still(&self) -> Option<f64> {
        match self.pieces() {
            Some([piece])
                if piece.length >= self.length
                    && piece.key.slope == 0.0
                    && (piece.key.glide == 0.0 || piece.key.rate <= 0.0)
                    && piece.key.swing.is_none() =>
            {
                Some(piece.key.at(0.0))
            }
            _ => None,
        }
    }

    /// A key that holds still over the sample, as the level's key does under
    /// `scaling.rate_key = level` (MATH §2.6).
    pub fn hold(&mut self, key: f64) {
        self.hold_over(key, 1.0);
    }

    /// A key that holds still over a span of so many samples.
    pub fn hold_over(&mut self, key: f64, length: f64) {
        self.pieces.clear();
        self.nodes.clear();
        self.walked = true;
        self.length = length;
        self.pieces.push(KeyPiece {
            start: 0.0,
            length,
            key: Key::still(key),
            jumps: false,
        });
    }

    /// The pieces of kᴿ over the sample that runs one engine sample from an
    /// instant, under `scaling.rate_key = frequency` (MATH §2.6): the key of 12-TET's
    /// scale at the pitch of k′, the key after transposition in its tuning, `key`, plus
    /// 12 keys an octave of the pitch envelope's level and the portamento's offset;
    /// split where the pitch envelope reaches its target and where the
    /// portamento changes, a glide's arrival or a glissando's step, each piece
    /// a part of the budget; past it, the key at the rule's instants of
    /// `osc.max_pieces` equal parts, each signal by its own law there. The
    /// signals' own states are left as they are.
    pub fn walk<'p>(
        &mut self,
        from: Instant,
        key: impl Into<Place<'p>>,
        pitch_envelope: PitchEnvelope,
        parameters: &peg::Parameters,
        portamento: Portamento,
        sample_rate: f64,
    ) {
        self.span(from, 1.0, key, pitch_envelope, parameters, portamento, sample_rate);
    }

    /// The pieces of kᴿ over a span of a sample, so many samples from an
    /// instant, as [`Keys::walk`] gives a whole sample's; past the budget, the
    /// key at the rule's instants of `osc.max_pieces` equal parts of the span.
    #[expect(
        clippy::too_many_arguments,
        reason = "a span's key takes all the signals that move it"
    )]
    pub fn span<'p>(
        &mut self,
        from: Instant,
        length: f64,
        key: impl Into<Place<'p>>,
        pitch_envelope: PitchEnvelope,
        parameters: &peg::Parameters,
        portamento: Portamento,
        sample_rate: f64,
    ) {
        let key = key.into();
        self.length = length;
        self.walked = self.walk_pieces(from, length, key, pitch_envelope, parameters, portamento, sample_rate);
        if !self.walked {
            self.walk_nodes(from, length, key, pitch_envelope, parameters, portamento, sample_rate);
        }
    }

    /// The walk's pieces, while the budget lasts; false where it does not.
    #[expect(
        clippy::too_many_arguments,
        reason = "a span's key takes all the signals that move it"
    )]
    fn walk_pieces(
        &mut self,
        from: Instant,
        length: f64,
        key: Place<'_>,
        pitch_envelope: PitchEnvelope,
        parameters: &peg::Parameters,
        portamento: Portamento,
        sample_rate: f64,
    ) -> bool {
        self.pieces.clear();
        self.nodes.clear();
        let (mut envelope, mut portamento) = (pitch_envelope, portamento);
        let most = usize::try_from(self.limit)
            .unwrap_or(usize::MAX)
            .min(self.pieces.capacity());
        let measured = key.measured();
        let (mut samples, mut jumps) = (0.0, false);
        while samples < length {
            if self.pieces.len() >= most {
                return false;
            }
            let at = landing(from, samples, [envelope.corner(), portamento.end()]);
            advance(&mut envelope, parameters, &mut portamento, at, sample_rate);
            let since = |instant: Option<Instant>| instant.map(|instant| instant.samples_since(from));
            let next = earliest(
                samples,
                length,
                [
                    since(envelope.corner()),
                    since(portamento.end()),
                    None,
                    None,
                    None,
                    None,
                ],
            );
            let moving = envelope.moves(at);
            // A glide in keys goes along the tuning's lines, and leaves one where it passes a
            // key.
            let tuned = match portamento {
                Portamento::Glide(glide) if glide.unit() == Unit::Keys => key.tuning().map(|_| {
                    let offset = glide.offset(at);
                    (
                        offset,
                        glide.rate(),
                        gliding(key, (offset, glide.rate()), (samples, next - samples)),
                    )
                }),
                _ => None,
            };
            let mut next = next;
            let (glide, beyond, rate, heard) = if let Some((offset, rate, way)) = tuned {
                next = (samples + way.length).at_most(next);
                let [glide, beyond] = [offset, Key::BEYOND].map(|keys| finite(12.0 * finite(way.per_key * keys)));
                let rate = if glide == 0.0 { 0.0 } else { rate };
                (glide, beyond.abs(), rate, finite(12.0 * way.value))
            } else {
                let (offset, rate) = portamento.keys(at, key);
                match rate {
                    Some(rate) if offset != 0.0 => (offset, Key::BEYOND, rate, 0.0),
                    Some(_) => (0.0, Key::BEYOND, 0.0, 0.0),
                    None => (0.0, Key::BEYOND, 0.0, offset),
                }
            };
            self.pieces.push(KeyPiece {
                start: samples,
                length: next - samples,
                key: Key {
                    key: finite(finite(12.0_f64.mul_add(envelope.level(at), measured)) + heard),
                    slope: if moving { finite(12.0 * envelope.slope()) } else { 0.0 },
                    glide,
                    beyond,
                    rate,
                    swing: None,
                },
                jumps,
            });
            // The piece ends at the glissando's step, as the pitch's walk has it.
            jumps = matches!(portamento, Portamento::Glissando(_))
                && since(portamento.end()).is_some_and(|change| change > samples && change <= next);
            samples = next;
        }
        true
    }

    /// The key at the rule's instants of `osc.max_pieces` equal parts of the
    /// span, each signal taken there by its own law.
    #[expect(
        clippy::too_many_arguments,
        reason = "a span's key takes all the signals that move it"
    )]
    fn walk_nodes(
        &mut self,
        from: Instant,
        length: f64,
        key: Place<'_>,
        pitch_envelope: PitchEnvelope,
        parameters: &peg::Parameters,
        portamento: Portamento,
        sample_rate: f64,
    ) {
        self.pieces.clear();
        self.nodes.clear();
        let count = self.limit;
        let boundary = |index: u64| {
            if index >= count {
                length
            } else {
                length * count_f64(index) / count_f64(count)
            }
        };
        let (mut envelope, mut portamento) = (pitch_envelope, portamento);
        let measured = key.measured();
        for index in 0..count {
            let start = boundary(index);
            let length = boundary(index + 1) - start;
            let mut nodes = [0.0; 3];
            for (node, instant) in nodes.iter_mut().zip(gauss_instants(Rule::THREE, length)) {
                let at = instant_after(from, start + instant);
                advance(&mut envelope, parameters, &mut portamento, at, sample_rate);
                let (offset, _) = portamento.keys(at, key);
                *node = finite(finite(12.0_f64.mul_add(envelope.level(at), measured)) + offset);
            }
            if self.nodes.len() < self.nodes.capacity() {
                self.nodes.push(nodes);
            }
        }
    }

    /// The pieces of kᴿ over a span of a sample, so many samples from an
    /// instant, where it is the level's key under `scaling.key = pitch`
    /// (MATH §2.6): a base, the scaling key's base, plus 12 keys an octave of
    /// the voice's pitch that the pitch envelope, the portamento and the LFO
    /// move, plus the bend, under 12-TET; on the pieces of the pitch (MATH
    /// §2.5), split where any of them has a corner or a jump, each a part of
    /// the budget, its key's law the piece's pitch in keys: a line, a glide and
    /// the LFO's part, a swing where that does not move along a line (`Key`).
    /// Past the budget, the key at the rule's instants of `osc.max_pieces`
    /// equal parts of the span, each signal by its own law there. The
    /// signals' own states are left as they are.
    pub fn pitch_span(&mut self, from: Instant, length: f64, base: f64, bend: f64, signals: &Signals<'_>) {
        self.length = length;
        self.pieces.clear();
        self.nodes.clear();
        let most = usize::try_from(self.limit)
            .unwrap_or(usize::MAX)
            .min(self.pieces.capacity());
        let pieces = &mut self.pieces;
        self.walked = pieces_of(
            from,
            length,
            signals,
            (count_f64(self.limit), false, true),
            |start, piece, split| {
                if pieces.len() >= most {
                    return false;
                }
                pieces.push(KeyPiece {
                    start,
                    length: piece.length,
                    key: piece.key(base, bend),
                    jumps: split.jumps(),
                });
                true
            },
        );
        if !self.walked {
            self.pitch_nodes(from, length, base, bend, signals);
        }
    }

    /// The pieces of kᴿ over a sample where it is the level's key under
    /// `scaling.key = pitch`, as [`Keys::pitch_span`] gives a span's.
    pub fn pitch_walk(&mut self, from: Instant, base: f64, bend: f64, signals: &Signals<'_>) {
        self.pitch_span(from, 1.0, base, bend, signals);
    }

    /// The level's key under `scaling.key = pitch` at the rule's instants of
    /// `osc.max_pieces` equal parts of the span: the base plus 12 keys an
    /// octave of the pitch envelope's level, the portamento's offset and the
    /// LFO's pitch there, each by its own law, as the phase's fallback takes
    /// the pitch, plus the bend.
    fn pitch_nodes(&mut self, from: Instant, length: f64, base: f64, bend: f64, signals: &Signals<'_>) {
        self.pieces.clear();
        self.nodes.clear();
        let count = self.limit;
        let boundary = |index: u64| {
            if index >= count {
                length
            } else {
                length * count_f64(index) / count_f64(count)
            }
        };
        let mut envelope = signals.pitch_envelope;
        let mut portamento = signals.portamento;
        for index in 0..count {
            let start = boundary(index);
            let length = boundary(index + 1) - start;
            let mut nodes = [0.0; 3];
            for (node, instant) in nodes.iter_mut().zip(gauss_instants(Rule::THREE, length)) {
                let at = instant_after(from, start + instant);
                advance(
                    &mut envelope,
                    signals.pitch_parameters,
                    &mut portamento,
                    at,
                    signals.sample_rate,
                );
                let (octaves, _) = signals.moved_at(&envelope, &portamento, at);
                *node = finite(finite(12.0_f64.mul_add(octaves, base)) + bend);
            }
            if self.nodes.len() < self.nodes.capacity() {
                self.nodes.push(nodes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use keptone_math::quadrature::Rule;

    use super::{Budget, Sizing, TWO_TO_64, fewest, whole};

    #[test]
    fn a_count_of_cells_is_taken_modulo_2_64() {
        // Below 2⁶⁴ the count itself; at and beyond, its remainder by 2⁶⁴,
        // which every binary64 there, a multiple of 2¹², has exactly.
        let largest_below = TWO_TO_64 - 2048.0;
        assert_eq!(whole(0.0), 0);
        assert_eq!(whole(12_345.0), 12_345);
        assert_eq!(whole(largest_below), u64::MAX - 2047);
        assert_eq!(whole(TWO_TO_64), 0);
        assert_eq!(whole(TWO_TO_64 + 4096.0), 4096);
        assert_eq!(whole(3.0 * TWO_TO_64 + 8192.0), 8192);
        assert_eq!(whole(TWO_TO_64 * TWO_TO_64), 0);
    }

    /// A sizing of so many parts of the n-point rule.
    fn of(order: usize, parts: f64) -> Sizing {
        Sizing {
            rule: Rule::new(order).expect("a rule"),
            parts,
        }
    }

    #[test]
    fn a_budget_is_spent_exactly_at_any_size() {
        let all = 3 * u128::from(u64::MAX);
        let mut budget = Budget::of(u64::MAX);
        assert_eq!(budget.evaluations(), all);
        assert!(budget.take(all - 2));
        assert!(!budget.take(3) && !budget.take_part(), "two left");
        assert_eq!(budget.evaluations(), 2);
        assert!(budget.take(2));
        assert_eq!(budget, Budget::of(0));
        // A sizing's parts at n evaluations each, and nothing taken where they
        // are not left or are beyond every count.
        let mut budget = Budget::of(10);
        assert_eq!(budget.take_sizing(of(4, 7.0)), Some(7));
        assert_eq!(budget.evaluations(), 2);
        assert_eq!(budget.take_sizing(of(3, 1.0)), None);
        assert_eq!(budget.evaluations(), 2);
        let mut budget = Budget::of(u64::MAX);
        assert_eq!(budget.take_sizing(of(3, f64::INFINITY)), None);
        assert_eq!(budget.take_sizing(of(3, 18_446_744_073_709_551_616.0)), None);
        let most = 18_446_744_073_709_549_568_u64;
        assert_eq!(budget.take_sizing(of(3, 18_446_744_073_709_549_568.0)), Some(most));
        assert_eq!(budget.evaluations(), all - 3 * u128::from(most));
    }

    #[test]
    fn the_fewest_evaluations_and_a_tie_to_the_lower_order() {
        // 12 evaluations by 4 parts of 3, 3 of 4, 2 of 6 and 1 of 12: the
        // 3-point rule's; and where a higher order takes fewer, that one.
        let tied = [of(4, 3.0), of(5, 3.0), of(6, 2.0), of(12, 1.0)];
        assert_eq!(fewest(of(3, 4.0), tied.into_iter()), of(3, 4.0));
        assert_eq!(fewest(of(3, 5.0), tied.into_iter()), of(4, 3.0));
        let fewer = [of(4, 2.0), of(8, 1.0), of(16, 1.0)];
        assert_eq!(fewest(of(3, 9.0), fewer.into_iter()), of(4, 2.0));
        // A count beyond every integer is never the fewest.
        assert_eq!(
            fewest(of(3, f64::INFINITY), [of(5, f64::INFINITY), of(7, 9.0)].into_iter()),
            of(7, 9.0)
        );
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The phase of an operator (docs/MATH.md §2.5): its increment over a piece of
//! a sample, in closed form where the pitch moves linearly and by the
//! Gauss–Legendre rule where it moves smoothly, and the phase that the
//! increments advance, in turns.
//!
//! A piece is the caller's: a sample split at every corner and every jump of
//! the pitch (MATH §2.5). Each increment is r·∫2^p(τ) dτ over the piece, the
//! pitch held at 1023 octaves, a frequency ratio r times the pitch's frequency
//! integrated, and documents its error against the exact value at its binary64
//! inputs; tests/phase.rs measures each against mpmath's
//! (`scripts/phase_references.py`). An increment of 2⁵² turns or more is a
//! whole number of turns at binary64's precision, and needs no more than to be
//! finite.

use core::f64::consts::LN_2;

use keptone_math::eft::{two_product, two_sum};
use keptone_math::quadrature::{HIGHEST, Rule};
use keptone_math::{MinMax, exp2, exp2m1, lanes};

use super::HIGHEST_PITCH;
use crate::binary64::{finite, same, scaled, split};

/// Below this the mean of 2⁻ˣ over [0, w] is 1 − w ln 2/2 within u/2500.
const SMALL: f64 = 1.0 / 1_073_741_824.0;

/// F(w) = (1 − 2⁻ʷ)/(w ln 2) for w ≥ 0, the mean of 2⁻ˣ over x from 0 to w,
/// F(0) = 1: from 1 down toward 1/(w ln 2), and 0 at w = +∞.
///
/// Below 2⁻³⁰ it is 1 − w·(ln 2/2), whose truncation, (w ln 2)²/6, is below
/// 0.0004u, and whose roundings are u of the product's small term and u of the
/// difference: within 1.001u. Above, −exp2m1(−w)/(w ln 2), exp2m1 within
/// 0.62 ulp, 1.24u, ln 2 and the product u each, and the division u: within
/// 4.24u relatively, but for terms of the order of u².
fn mean_of_falling(w: f64) -> f64 {
    if w < SMALL {
        (-w).mul_add(LN_2 / 2.0, 1.0)
    } else {
        -exp2m1(-w) / (w * LN_2)
    }
}

/// What the slopes of lines over whole samples give their increments
/// ([`linear_increments`]), each b's F(|b|) and the octaves that a rise adds, split
/// into whole ones and what is left ([`closed`]).
#[derive(Debug, Clone)]
pub(crate) struct Falls {
    /// F(|b|).
    means: Vec<f64>,
    /// The whole octaves of max(b, 0).
    wholes: Vec<f64>,
    /// What is left of it.
    parts: Vec<f64>,
}

/// A row of so many numbers, none where its memory cannot be had.
fn row(count: usize) -> Option<Vec<f64>> {
    let mut values = Vec::new();
    values.try_reserve_exact(count).ok()?;
    values.resize(count, 0.0);
    Some(values)
}

impl Falls {
    /// Room for so many lines.
    pub(crate) fn new(count: usize) -> Option<Self> {
        Some(Self {
            means: row(count)?,
            wholes: row(count)?,
            parts: row(count)?,
        })
    }

    /// Takes the slopes of lines.
    pub(crate) fn take(&mut self, slopes: &[f64]) {
        let mut last = None;
        for (j, &slope) in slopes.iter().enumerate() {
            // The slope of one line is that of the next on most of a wave.
            let (mean, (whole, part)) = match last {
                Some((of, fall)) if same(of, slope) => fall,
                _ => (mean_of_falling(slope.abs()), split(slope.at_least(0.0))),
            };
            last = Some((slope, (mean, (whole, part))));
            (self.means[j], self.wholes[j], self.parts[j]) = (mean, whole, part);
        }
    }
}

/// Working room for the increments of so many samples at once.
#[derive(Debug, Clone)]
pub(crate) struct Work {
    /// Exponents of 2, for a rule's instants an instant's after another's.
    exponents: Vec<f64>,
    /// Whole octaves.
    octaves: Vec<f64>,
    /// A rule's sums.
    sums: Vec<f64>,
}

impl Work {
    /// Room for so many samples, none where the memory cannot be had.
    pub(crate) fn new(count: usize) -> Option<Self> {
        Some(Self {
            exponents: row(count.checked_mul(HIGHEST)?)?,
            octaves: row(count)?,
            sums: row(count)?,
        })
    }
}

/// The increments over whole samples on which the pitch is a line, one line a sample,
/// each from its pitch at its slope with a constant added to the pitch: those of
/// [`linear_increment`] at one ratio over a length of 1, within its bound, the samples
/// side by side.
pub(crate) fn linear_increments(
    ratio: f64,
    constant: f64,
    (pitches, slopes, falls): (&[f64], &[f64], &Falls),
    out: &mut [f64],
    work: &mut Work,
) {
    let count = out.len();
    let (exponents, octaves) = (&mut work.exponents[..count], &mut work.octaves[..count]);
    let (pitches, slopes) = (&pitches[..count], &slopes[..count]);
    let (wholes, parts) = (&falls.wholes[..count], &falls.parts[..count]);
    let mut common = ratio.is_finite();
    for j in 0..count {
        let pitch = finite(constant + pitches[j]);
        let (whole, part) = split(pitch);
        exponents[j] = part + parts[j];
        octaves[j] = whole + wholes[j];
        // Within the powers of 2 that one factor takes; the parts that were split off being
        // 1/2 at the most each, the pitch then stays below the highest throughout.
        common &= octaves[j].abs() <= 1022.0;
    }
    if !common {
        for (j, out) in out.iter_mut().enumerate() {
            *out = linear_increment(ratio, finite(constant + pitches[j]), slopes[j], 1.0);
        }
        return;
    }
    lanes::exp2(exponents);
    lanes::exp2(octaves);
    let means = &falls.means[..count];
    for (j, out) in out.iter_mut().enumerate() {
        *out = finite(ratio * means[j] * exponents[j] * octaves[j]);
    }
}

/// The increments over whole samples by a rule: the pitches at its instants from `nodes`,
/// an instant's for each sample after another's, `stride` apart, with a constant added to
/// each: those of [`gauss_increment`] at one ratio over a length of 1, within its bound,
/// the samples side by side.
pub(crate) fn gauss_increments(
    ratio: f64,
    constant: f64,
    (rule, nodes, stride): (Rule, &[f64], usize),
    out: &mut [f64],
    work: &mut Work,
) {
    let (count, order) = (out.len(), rule.order());
    let Work { exponents, sums, .. } = work;
    let sums = &mut sums[..count];
    let mut common = ratio.is_finite();
    for (node, exponents) in exponents.chunks_exact_mut(count).enumerate().take(order) {
        for (exponent, pitch) in exponents.iter_mut().zip(&nodes[node * stride..][..count]) {
            *exponent = finite(constant + pitch);
            // Within ±1000 a sum of the powers of 2 lies among the normal numbers.
            common &= exponent.abs() <= 1000.0;
        }
    }
    if !common {
        for (j, out) in out.iter_mut().enumerate() {
            let mut pitches = [0.0; HIGHEST];
            for (pitch, node) in pitches.iter_mut().zip(0..order) {
                *pitch = exponents[node * count + j];
            }
            *out = gauss_increment(ratio, 1.0, rule, &pitches);
        }
        return;
    }
    // The rule's sum of each sample's values, from the outermost pair in ([`Rule::sum`]).
    lanes::exp2(&mut exponents[..order * count]);
    sums.fill(0.0);
    let weights = rule.weights();
    for (low, weight) in weights.iter().enumerate().take(order / 2) {
        let high = order - 1 - low;
        let pair = exponents[low * count..][..count]
            .iter()
            .zip(&exponents[high * count..][..count]);
        for (sum, (low, high)) in sums.iter_mut().zip(pair) {
            *sum = weight.mul_add(low + high, *sum);
        }
    }
    if order % 2 == 1 {
        let middle = order / 2;
        for (sum, value) in sums.iter_mut().zip(&exponents[middle * count..][..count]) {
            *sum = weights[middle].mul_add(*value, *sum);
        }
    }
    for (out, sum) in out.iter_mut().zip(sums.iter()) {
        *out = finite(ratio * sum);
    }
}

/// The increment over a piece of `length` seconds on which the pitch moves
/// linearly, from `pitch` octaves at `slope` octaves a second, times `ratio`
/// (MATH §2.5): r·∫₀ʰ 2^(p + bτ) dτ = r·h·2^p·E(bh), E(z) = (2^z − 1)/(z ln 2),
/// in closed form, which keeps its accuracy however slowly the pitch moves; the
/// pitch held at 1023 octaves, the piece split where it crosses them.
///
/// E is taken as 2^(max(z, 0))·F(|z|), F the mean of 2⁻ˣ from 0 to |z|, so that
/// nothing overflows on the way: z = bh is formed exactly as a double-double
/// (two-product), its low part z′ entering 2^z as 1 + z′ ln 2 where the pitch
/// rises, rounded once, u/2, and moving F by u/2 at most; p and max(z, 0) are
/// split
/// exactly into integers and parts within 1/2, the integers summed exactly
/// and the parts' sum rounded once, 0.69u of the result; and the product,
/// r·h·F·2^(parts)·(1 + z′ ln 2), four roundings, is scaled by 2 to the sum
/// of the integers exactly in the normal range. With F's 4.24u and exp2's
/// 1.86u, the increment is within 12u of the exact relatively, where it and
/// r·h·F lie in the normal range, |p| below 2⁵² and |bh| below 2⁵² or beyond
/// binary64. Where r·h leaves binary64, h·F·2^(parts)·(1 + z′ ln 2) is formed
/// first and r times it, the same roundings in another order; where bh falls
/// beyond binary64, F is 1/(|bh| ln 2) and the increment r·2^p/(|b| ln 2),
/// within 6u: −b ln 2, the quotient, exp2 of p's part and the product. Where the pitch crosses 1023 octaves
/// within the piece, the instant τ of the crossing rounds within 2u of
/// itself, the integrand being continuous there, and the two parts' sum
/// once: within 13u + 8u²(w² + w) then, w = |b|τ ln 2.
#[must_use]
pub fn linear_increment(ratio: f64, pitch: f64, slope: f64, length: f64) -> f64 {
    let end = slope.mul_add(length, pitch);
    if pitch <= HIGHEST_PITCH && end <= HIGHEST_PITCH {
        return closed(ratio, pitch, slope, length);
    }
    if pitch >= HIGHEST_PITCH && end >= HIGHEST_PITCH {
        return scaled(ratio * length, HIGHEST_PITCH);
    }
    let crossing = (HIGHEST_PITCH - pitch) / slope;
    let sum = if slope > 0.0 {
        closed(ratio, pitch, slope, crossing) + scaled(ratio * (length - crossing), HIGHEST_PITCH)
    } else {
        scaled(ratio * crossing, HIGHEST_PITCH) + closed(ratio, HIGHEST_PITCH, slope, length - crossing)
    };
    finite(sum)
}

/// The closed form of [`linear_increment`] where the pitch stays at or below
/// 1023 octaves.
fn closed(ratio: f64, pitch: f64, slope: f64, length: f64) -> f64 {
    let (rise, rise_lo) = two_product(slope, length);
    if rise == f64::NEG_INFINITY {
        // A fall of more octaves than binary64 holds: F(|bh|) is 1/(|bh| ln 2)
        // there, 2^(bh) being 0, so that h·F is 1/(|b| ln 2) and the increment
        // r·2^p/(|b| ln 2), which no product beyond binary64 then reaches.
        let (whole, part) = split(pitch);
        return scaled(finite(ratio / finite(-slope * LN_2)) * exp2(part), whole);
    }
    let mean = mean_of_falling(rise.abs());
    let correction = if rise > 0.0 { LN_2.mul_add(rise_lo, 1.0) } else { 1.0 };
    let (whole, part) = split(pitch);
    let (rise_whole, rise_part) = split(rise.at_least(0.0));
    let scale = ratio * length;
    let product = if scale.is_finite() {
        scale * mean * exp2(part + rise_part) * correction
    } else {
        // Where r·h leaves binary64, h·F·2^(parts)·(1 + z′ ln 2) first and r
        // times it, the same roundings in another order (MATH §0.5).
        finite(ratio * finite(length * (mean * exp2(part + rise_part) * correction)))
    };
    scaled(product, whole + rise_whole)
}

/// The instants of a piece of `length` seconds, from its start, at which the
/// n-point Gauss–Legendre rule takes the pitch ([`gauss_increment`]): h·xᵢ, xᵢ
/// the rule's nodes on [0, 1] (`keptone_math::quadrature`), each within u of
/// its value relatively and the product within u more, so that each instant is
/// within 2u of the exact one relatively. The first n entries are the
/// instants, in ascending order, and the rest 0.
#[must_use]
pub fn gauss_instants(rule: Rule, length: f64) -> [f64; HIGHEST] {
    let mut instants = [0.0; HIGHEST];
    for (instant, node) in instants.iter_mut().zip(rule.nodes()) {
        *instant = length * node;
    }
    instants
}

/// The increment over a piece of `length` seconds on which the pitch moves
/// smoothly, as a sine LFO moves it, times `ratio`, by the n-point
/// Gauss–Legendre rule (MATH §2.5): r·h·Σwᵢ2^pᵢ, from the pitches at the
/// [`gauss_instants`], the first n of `pitches`, each held at 1023 octaves.
///
/// The rule integrates a polynomial of degree 2n − 1 exactly, and errs by
/// h^(2n+1) times a 2n-th derivative of the integrand at some instant of the
/// piece over the rule's constant ([`Rule::constant`]); it is for pieces short
/// enough beside the pitch's movement that this is far below binary64's
/// resolution (MATH §16). Of the rounding: the pitches are taken relative to
/// the integer nearest the highest, each within 0.37u of the sum at most, the
/// integer's difference being exact where the pitches lie within a factor of 2
/// of it and rounding a little otherwise; exp2 within 1.86u; the weighted sum,
/// every term positive, within (⌈n/2⌉ + 2)u ([`Rule::sum`]); the products by r
/// and h two; and the scaling exact in the normal range: within
/// (⌈n/2⌉ + 6.25)u of the rule's exact value relatively, 8.25u for the 3-point
/// rule, where the increment and r·h times the weighted sum lie in the normal
/// range, and r·h below binary64's largest by a factor of 2.
#[must_use]
pub fn gauss_increment(ratio: f64, length: f64, rule: Rule, pitches: &[f64]) -> f64 {
    let count = rule.order().min(pitches.len());
    let highest = pitches[..count].iter().fold(f64::MIN, |highest, pitch| {
        highest.at_least(pitch.at_most(HIGHEST_PITCH))
    });
    let (whole, _) = split(highest);
    let mut terms = [0.0; HIGHEST];
    for (term, pitch) in terms.iter_mut().zip(&pitches[..count]) {
        *term = exp2(pitch.at_most(HIGHEST_PITCH) - whole);
    }
    scaled(ratio * length * rule.sum(&terms[..count]), whole)
}

/// An operator's phase in turns, in [0, 1) (MATH §2.5), and what its sums have
/// rounded away, which is kept beside it.
///
/// The phase is summed by two-sums, so that it runs at the frequency that its
/// increments give: a sum rounded once a sample would be within N·2⁻⁵³ turns
/// of the exact phase after N samples only, the roundings of a steady
/// increment adding up rather than cancelling, an error of the frequency of
/// hundreds of u at low frequencies (MATH §2.5).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Phase {
    /// The phase, in [0, 1).
    turns: f64,
    /// What the sums have rounded away, a step of 2⁻⁵³ at most.
    low: f64,
}

impl Phase {
    /// The phase 0, that of a key-on with OSC KEY SYNC on (MATH §2.5).
    pub const ZERO: Self = Self { turns: 0.0, low: 0.0 };

    /// A phase of so many turns, taken modulo 1: the nearest binary64 of
    /// [0, 1) on the circle, 1 itself being 0.
    #[must_use]
    pub fn new(turns: f64) -> Self {
        Self {
            turns: wrapped(turns - turns.floor()),
            low: 0.0,
        }
    }

    /// The phase in turns, in [0, 1).
    #[must_use]
    pub fn turns(self) -> f64 {
        self.turns
    }

    /// The phase after an increment of so many turns, the whole turns taken
    /// away: θ ← θ + Δ, then θ ← θ − ⌊θ⌋ (MATH §2.5).
    ///
    /// θ + Δ, the whole turns' removal and what earlier sums rounded away are
    /// summed by two-sums, which lose only the roundings of the small parts'
    /// sums, of the order of 2⁻¹⁰⁶ a sample, and what is rounded away is
    /// folded into the phase as far as binary64 holds it: within 2⁻⁵³ turns of
    /// the exact sum of the increments, and N·2⁻¹⁰⁵ more after N samples at
    /// most. A sum that rounds to 1 is 0, the nearer on the circle. An
    /// increment of 2⁵² turns or more, a whole number of turns at binary64's
    /// precision, leaves the phase as it was, exactly.
    pub fn advance(&mut self, increment: f64) {
        let (sum, error) = two_sum(self.turns, increment);
        let whole = sum.floor();
        let (rest, removal) = two_sum(sum, -whole);
        let (mut turns, mut low) = two_sum(rest, (error + removal) + self.low);
        if turns < 0.0 {
            let (up, up_error) = two_sum(turns, 1.0);
            turns = up;
            low += up_error;
        }
        if turns >= 1.0 {
            let (down, down_error) = two_sum(turns, -1.0);
            turns = down;
            low += down_error;
        }
        *self = Self { turns, low };
    }
}

/// A phase in [0, 1]: 1, which a rounding reaches from just below it, is 0.
fn wrapped(turns: f64) -> f64 {
    if turns >= 1.0 { 0.0 } else { turns }
}

#[cfg(test)]
mod tests {
    use super::{Falls, Work, linear_increment, linear_increments};
    use crate::random;

    /// Lines side by side, whose slopes differ or go on from one to the next, have the
    /// increments that each has alone: either lies within 13u of the exact one, but for
    /// the terms of u² that a pitch passing the highest brings, which none here does.
    #[test]
    fn lines_side_by_side_have_slopes_of_their_own() {
        let (mut falls, mut work) = (Falls::new(32).expect("room"), Work::new(32).expect("room"));
        for drawn in 0..500 {
            let unit = |index: u64| {
                f64::from(u32::try_from(random::value(drawn, index) >> 32).expect("32 bits")) / 4_294_967_296.0
            };
            let mut pitches = [0.0; 32];
            let mut slopes = [0.0; 32];
            for (j, (pitch, slope)) in (0..).zip(pitches.iter_mut().zip(&mut slopes)) {
                *pitch = 24.0 * unit(1000 + j) - 8.0;
                // Three lines of one slope after another's.
                let steepness =
                    [0.0, 0.01, 3.0, 40.0][usize::try_from(random::value(drawn, 1 + j / 3) % 4).expect("a place")];
                *slope = steepness * (unit(100 + j / 3) - 0.5);
            }
            falls.take(&slopes);
            let mut out = [f64::NAN; 32];
            linear_increments(0.37, 8.5, (&pitches, &slopes, &falls), &mut out, &mut work);
            for ((given, pitch), slope) in out.into_iter().zip(pitches).zip(slopes) {
                let alone = linear_increment(0.37, 8.5 + pitch, slope, 1.0);
                assert!(
                    (given - alone).abs() <= 13.0 * f64::EPSILON * alone.abs(),
                    "{drawn}: {pitch} at {slope}: {given:e} against {alone:e}"
                );
            }
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The band-limited residuals that each part adds about a discontinuity of
//! its voices' output under point sampling (docs/MATH.md §10.10, §12.8): the
//! truncated powers band-limited to the engine's Nyquist frequency, P₀(x) =
//! 1/2 + S(x), P₁(x) = x/2 + xS(x) + cos(πx)/π² and P₂(x) = x²/4 + x²S(x)/2 +
//! x cos(πx)/(2π²) + sin(πx)/(2π³), S(x) = Si(πx)/π the integral of sinc from
//! 0, less the truncated powers 1 (from x = 0 on), x₊ and x₊²/2; and the
//! residuals under Hann's window at every sample within a reach of a
//! discontinuity.
//!
//! Below |x| = 16 the residuals come from S, summed a unit at a time by the
//! 10-point Gauss–Legendre rule ([`crate::quadrature`]) with compensated sums,
//! through T(y) = 1/2 − S(y) for y = |x|: E₀ = −T, E₁ = −yT + cos(πy)/π² and
//! E₂ = −(y²/2)T + y cos(πy)/(2π²) + sin(πy)/(2π³) at x = y, and E₀(−y) =
//! −E₀(y), E₁(−y) = E₁(y), E₂(−y) = −E₂(y) below 0. From 16 on they come from
//! the asymptotic series of the sine integral's auxiliary functions f and g
//! (DLMF 6.12.3, 6.12.4), in A = 1 − zf(z) and D = 1 − z²g(z), z = πy, which
//! leave no cancellation: E₀ = −((1 − A) cos z + (1 − D) sin z/z)/(πz), E₁ =
//! (zA cos z − (1 − D) sin z)/(π²z) and E₂ = (zA cos z + D sin z)/(2π³). The
//! bounds of their errors are [`residuals`]'s; `scripts/rounding_bounds.py`
//! computes their constants.

use core::f64::consts::{FRAC_1_PI, PI};

use crate::eft::two_sum;
use crate::quadrature::Rule;
use crate::{cos2pi, sin2pi, sinc};

/// The count of points of the rule by which S is summed a unit at a time.
const ORDER: usize = 10;

/// The 10-point Gauss–Legendre rule: its truncation on a unit, (n!)⁴/((2n +
/// 1)((2n)!)³) times sinc's 2n-th derivative, which is at most π^(2n)/(2n +
/// 1), is below 2.4 · 10⁻²².
const RULE: Rule = match Rule::new(ORDER) {
    Some(rule) => rule,
    None => Rule::THREE,
};

/// From y = 16 on, z = πy ≥ 50.2, the residuals take the asymptotic series,
/// whose least terms lie there within 0.03u and 0.51u of their first.
const FAR: f64 = 16.0;

/// 1/π², the binary64 nearest to it.
const FRAC_1_PI_2: f64 = 0.101_321_183_642_337_78;
/// 1/(2π²), the binary64 nearest to it.
const FRAC_1_2PI_2: f64 = 0.050_660_591_821_168_89;
/// 1/(2π³), the binary64 nearest to it.
const FRAC_1_2PI_3: f64 = 0.016_125_767_216_599_744;

/// 2⁻⁶², below which a term of the asymptotic series is left out.
const NEGLIGIBLE: f64 = f64::from_bits((1023 - 62) << 52);

/// The most ratios that an asymptotic series takes: 32, more than the 25 at
/// most that it takes from y = 16 on.
const TERMS: usize = 32;

/// ∫₀^(c + k) sinc for k from 0 to `last`, c in [0, 1], each given to `visit`
/// with k as a sum and its correction: [0, c] by the rule, its values of one
/// sign, then each unit [c + k, c + k + 1] by the rule at the nodes â + k, â
/// the node c + xₘ rounded, whose sine (−1)ᵏ sin(πâ) is exact in k, so that
/// each node's sine is taken once; the units summed by two-sums.
fn walk(c: f64, last: usize, mut visit: impl FnMut(usize, f64, f64)) {
    let nodes = RULE.nodes();
    let mut values = [0.0_f64; ORDER];
    for (value, &x) in values.iter_mut().zip(nodes) {
        *value = sinc(c * x);
    }
    let (mut high, mut low) = (c * RULE.sum(&values), 0.0_f64);
    visit(0, high, low);
    let (mut at, mut sines) = ([0.0_f64; ORDER], [0.0_f64; ORDER]);
    for ((a, s), &x) in at.iter_mut().zip(sines.iter_mut()).zip(nodes) {
        *a = c + x;
        *s = sin2pi(0.5 * *a);
    }
    let mut shift = 0.0_f64;
    for k in 0..last {
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        for ((value, &a), &s) in values.iter_mut().zip(&at).zip(&sines) {
            *value = sign * s / (PI * (a + shift));
        }
        let (sum, error) = two_sum(high, RULE.sum(&values));
        high = sum;
        low += error;
        shift += 1.0;
        visit(k + 1, high, low);
    }
}

/// The count of whole units in y, 0 ≤ y < 16.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 16) converts exactly"
)]
const fn units(y: f64) -> usize {
    y as usize
}

/// A count as a binary64: exact below 2⁵³, the nearest above.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
const fn real(count: usize) -> f64 {
    count as f64
}

/// The residuals at y, 0 ≤ y < 16, from S at y + `offset` as a sum and its
/// correction: T(y) is T(y + offset) + sinc(y)·offset, which errs by 0.7e²
/// at most for an offset e, sinc's slope being at most 1.37.
fn near(y: f64, high: f64, low: f64, offset: f64) -> [f64; 3] {
    let (c, s) = (cos2pi(0.5 * y), sin2pi(0.5 * y));
    let t = (0.5 - high) - low;
    let t = if offset == 0.0 { t } else { sinc(y).mul_add(offset, t) };
    let half = 0.5 * y * y;
    [
        -t,
        (-y).mul_add(t, FRAC_1_PI_2 * c),
        (-half).mul_add(t, y.mul_add(FRAC_1_2PI_2 * c, FRAC_1_2PI_3 * s)),
    ]
}

/// Σⱼ tⱼ of an asymptotic series whose terms' ratios are −(2j + a)(2j + b)r,
/// t₀ = 1, as 1 − ρ₁(1 − ρ₂(…)) from the inside out, ρⱼ = (2j + a − 2)(2j +
/// b − 2)r: to the term before its least, or before its first below 2⁻⁶²,
/// the term left out bounding the rest (DLMF 6.12).
fn series(r: f64, a: f64, b: f64) -> f64 {
    let mut ratios = [0.0_f64; TERMS];
    let (mut count, mut term) = (0, 1.0_f64);
    for (j, ratio) in (0_u32..).zip(ratios.iter_mut()) {
        let m = f64::from(2 * j);
        *ratio = (m + a) * (m + b) * r;
        let after = (m + 2.0 + a) * (m + 2.0 + b) * r;
        term *= *ratio;
        if term <= NEGLIGIBLE || after >= 1.0 {
            break;
        }
        count += 1;
    }
    ratios
        .iter()
        .take(count)
        .rev()
        .fold(1.0_f64, |inner, &ratio| (-ratio).mul_add(inner, 1.0))
}

/// The residuals at y ≥ 16 by A = 1 − zf(z) and D = 1 − z²g(z), z = πy, from
/// w = 1/z = (1/π)(1/y), which no y overflows: zA = 2w Σ, A = (zA)w and D =
/// 6w² Σ, their series 1 − 12/z² + 360/z⁴ − … and 1 − 20/z² + 840/z⁴ − ….
fn far(y: f64) -> [f64; 3] {
    let w = FRAC_1_PI * (1.0 / y);
    let squared = w * w;
    let za = 2.0 * w * series(squared, 3.0, 4.0);
    let a_term = za * w;
    let d_term = 6.0 * squared * series(squared, 4.0, 5.0);
    let (cosine, sine) = (cos2pi(0.5 * y), sin2pi(0.5 * y));
    [
        -((1.0 - a_term) * cosine + (1.0 - d_term) * sine * w) * w * FRAC_1_PI,
        za.mul_add(cosine, -((1.0 - d_term) * sine)) * w * FRAC_1_PI_2,
        za.mul_add(cosine, d_term * sine) * FRAC_1_2PI_3,
    ]
}

/// The residuals E₀(x) = P₀(x) − 1, or P₀(x) below 0, E₁(x) = P₁(x) − x₊ and
/// E₂(x) = P₂(x) − x₊²/2 (MATH §10.10, §12.8), the sample at the
/// discontinuity, x = 0 or −0, taking the value after it.
///
/// Below |x| = 16, with y = |x| and ε = (21.7 + 6.4 ln(1 + y))u, u = 2⁻⁵³,
/// the bound of S(y)'s error, E₀ is within ε + 0.63u, E₁ within y(ε + 0.63u) +
/// 0.39u and E₂ within (y²/2)(ε + 1.13u) + (0.2y + 0.08)u of their values.
/// S's: the first unit, [0, c], its values sinc(c·xₘ) of one sign, each
/// within sinc's 2.46u of itself and its slope, at most 1.37, times the
/// roundings of xₘ and c·xₘ, the rule's sum within 7u, (⌈n/2⌉ + 2)u, and the
/// product by c a rounding: 7.54u; each later unit's values, the sine within
/// 1.46u, π, the shifted node, the product and the quotient a rounding each,
/// within 4.81u of sinc at â + k, which lies within u(c + 2xₘ) of the node
/// it stands for, where sinc's slope is at most 1.37 and, from 1 on, (1 +
/// 1/π)/v, their sum within 7u of their magnitudes' sum: the unit after c
/// within 7.75u and unit k ≥ 1, where |sinc| ≤ 1/(πk), within 6.4u/k, the
/// sum of 1/k to ⌊y⌋ − 1 being at most 1 + ln(1 + y); the two-sums and the
/// rule's truncation, below 2.4 · 10⁻²² a unit, add no more than 0.01u. T =
/// (1/2 − S) − its correction rounds within 0.63u, and the forms' products,
/// constants and fused steps add the rest.
///
/// From 16 on, with w = 1/(πy) ≤ 1/(16π), E₀ is within 9.9uw/π, E₁ within
/// 9.9uw/π² and E₂ within 18.3uw/(2π³), and each within 2⁻¹⁰⁷² more where it
/// falls below binary64's normal numbers: w within 2.56u of itself and w²
/// 6.12u, each series within 1.07u and 1.57u of its sum, the term left out
/// included, zA within 4.63u, A 8.19u and D 9.69u, |zA| ≤ 2w, A ≤ 2w² and D
/// ≤ 6w², cos z and sin z within 1.46u, and the forms' products and sums a
/// rounding each.
///
/// NaN gives NaN; ±∞ gives 0.
#[must_use]
pub fn residuals(x: f64) -> [f64; 3] {
    let y = x.abs();
    let right = if y < FAR {
        let whole = y.floor();
        let last = units(whole);
        let mut out = [0.0; 3];
        walk(y - whole, last, |k, high, low| {
            if k == last {
                out = near(y, high, low, 0.0);
            }
        });
        out
    } else if y.is_finite() {
        far(y)
    } else if y.is_nan() {
        return [f64::NAN; 3];
    } else {
        return [0.0; 3];
    };
    if x < 0.0 { mirrored(right) } else { right }
}

/// The residuals at −y from those at y > 0, E₀ and E₂ odd and E₁ even.
const fn mirrored(right: [f64; 3]) -> [f64; 3] {
    [-right[0], right[1], -right[2]]
}

/// Hann's window over (−1, 1), w(v) = (1 + cos πv)/2 = cos²(πv/2), as the
/// square of cos(2π · v/4), which leaves no cancellation near ±1: within
/// 3.92u of itself, the cosine within 1.46u. 0 at and beyond ±1; NaN gives
/// NaN.
fn hann(v: f64) -> f64 {
    if v.abs() < 1.0 {
        let c = cos2pi(0.25 * v);
        c * c
    } else if v.is_nan() {
        f64::NAN
    } else {
        0.0
    }
}

/// The windowed residuals about a discontinuity at t₀ = (n + φ)h, φ = `phi`,
/// at the 2R samples n + 1 − R … n + R, R = ⌊len/2⌋ of `out` (MATH §10.10):
/// entry j holds w(x/R)·Eₘ(x) for m = 0, 1, 2, w Hann's window and x the
/// sample's distance from t₀, j + 1 − R − φ samples, as binary64 forms it:
/// for φ in [0, 1), −(φ + (R − 1 − j)) before t₀ and ((1 − φ) + (j − R)) after
/// it, and for any other φ, (j + 1 − R) − φ, each operation rounding once,
/// within u|x| and, after t₀, u/2 more of the distance; an odd entry left over
/// is 0. For φ in [0, 1) a walk takes the residuals on each side, S summed a
/// unit at a time and moved to each rounded distance by sinc there, so that
/// the work grows as R; any other φ takes each entry apart, as [`residuals`]
/// does.
///
/// Each entry lies within the bound of its residual at |x| ([`residuals`]) and
/// 5.83u|Eₘ(x)| of w(x/R)Eₘ(x): the window within 3.92u of itself, the
/// rounding of its argument x/R, which moves it by 0.91u at most, and the
/// product a rounding. R and j are taken as binary64, exact below 2⁵³. It
/// allocates nothing.
pub fn corrections(phi: f64, out: &mut [[f64; 3]]) {
    let reach = out.len() / 2;
    if let Some(last) = out.get_mut(2 * reach) {
        *last = [0.0; 3];
    }
    if reach == 0 {
        return;
    }
    let size = real(reach);
    if !(0.0..1.0).contains(&phi) {
        for (j, entry) in out.iter_mut().take(2 * reach).enumerate() {
            let x = (real(j) + 1.0 - size) - phi;
            *entry = windowed(x, residuals(x), size);
        }
        return;
    }
    // Before t₀: x = −(φ + k) at entry R − 1 − k, x = 0 itself taking the
    // value after the discontinuity; after it: x = (1 − φ) + k at entry R + k.
    sequence(phi, reach, |k, y, right| {
        let left = if y == 0.0 { right } else { mirrored(right) };
        if let Some(entry) = out.get_mut(reach - 1 - k) {
            *entry = windowed(-y, left, size);
        }
    });
    sequence(1.0 - phi, reach, |k, y, right| {
        if let Some(entry) = out.get_mut(reach + k) {
            *entry = windowed(y, right, size);
        }
    });
}

/// The residuals at y = c + k rounded, for k from 0 to count − 1, c in [0, 1],
/// each given to `visit` with k and y: by the walk below 16, S moved from c +
/// k to y by the part of c + k that y leaves out, and by the asymptotic series
/// from there on.
fn sequence(c: f64, count: usize, mut visit: impl FnMut(usize, f64, [f64; 3])) {
    let mut walked = 0;
    while walked < count && c + real(walked) < FAR {
        walked += 1;
    }
    if walked > 0 {
        walk(c, walked - 1, |k, high, low| {
            let (y, offset) = two_sum(c, real(k));
            visit(k, y, near(y, high, low, offset));
        });
    }
    for k in walked..count {
        let y = c + real(k);
        visit(k, y, far(y));
    }
}

/// w(x/R) times each residual.
fn windowed(x: f64, residuals: [f64; 3], size: f64) -> [f64; 3] {
    let w = hann(x / size);
    residuals.map(|value| w * value)
}

#[cfg(test)]
mod tests {
    use super::{FRAC_1_PI, series};

    fn bits(word: &str) -> f64 {
        f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
    }

    /// Each asymptotic series, A z²/2 and D z²/6, at w² as `far` forms it,
    /// against `scripts/bandlimited_references.py`'s sums from x = 16 on,
    /// within the 1.07u and 1.57u that `residuals` documents for them at 16,
    /// their largest: the roundings of w² and of the series' steps, and the
    /// term left out.
    #[test]
    fn the_series_within_their_bounds() {
        let u = f64::EPSILON / 2.0;
        let mut count = 0;
        for words in include_str!("../tests/data/bandlimited.txt")
            .lines()
            .map(|line| line.split(' ').collect::<Vec<_>>())
            .filter(|words| words[0] == "series")
        {
            let y = bits(words[1]);
            let w = FRAC_1_PI * (1.0 / y);
            let squared = w * w;
            for (sum, (high, low), bound) in [
                (series(squared, 3.0, 4.0), (bits(words[2]), bits(words[3])), 1.07),
                (series(squared, 4.0, 5.0), (bits(words[4]), bits(words[5])), 1.57),
            ] {
                let error = ((sum - high) - low).abs();
                assert!(error <= bound * u * high, "y = {y}: {sum:e} errs by {error:e}");
            }
            count += 1;
        }
        assert!(count > 50, "{count} references");
    }
}

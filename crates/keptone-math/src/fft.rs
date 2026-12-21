// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The discrete Fourier transform of N = 2ᵗ numbers (docs/MATH.md §12.6),
//! yₖ = Σⱼ xⱼ e^(−2πijk/N), by radix-2 decimation in time: the spectra of the
//! alias metric (§16.1), which the offline tools compute; and the first bins
//! of a transform of any length, by Bluestein's chirp z-transform through it
//! (§12.7), with a bound of their error: the spectra across rates (§16.2). It
//! allocates, so the audio path never takes it.

use crate::minmax::MinMax;
use crate::trig::{cos2pi, sin2pi};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// η of MATH §12.6, a stage's rounding relative to its result in the 2-norm:
/// 4.457u, as `scripts/rounding_bounds.py` computes it, raised.
const ETA: f64 = 4.46 * U;

/// A chirp's error: its phase rounded once within u of itself, at most 1/2,
/// turns it by at most πu, and [`cos2pi`] and [`sin2pi`] add μ = 1.457u of
/// it: πu + μ(1 + πu) = 4.599u, as `scripts/rounding_bounds.py` computes it,
/// raised.
const CHIRP: f64 = 4.61 * U;

/// A product of two complex numbers, two fused steps a part as a butterfly's,
/// within (2 + u)u of the product of their sizes, raised.
const PRODUCT: f64 = 2.01 * U;

/// 2⁻¹⁰⁷⁰, the bound's allowance for results below binary64's normal numbers,
/// times √L(1 + Â∞ + B̂∞).
const UNDERFLOW: f64 = f64::from_bits(16);

/// 2⁻⁴⁰, of which the bound is raised for its own roundings.
const MARGIN: f64 = f64::from_bits((1023 - 40) << 52);

/// The first bins of a transform of any length (MATH §12.7) and a bound of
/// their error.
#[derive(Debug, Clone)]
pub struct Bins {
    /// Xₖ = Σₙ xₙ e^(−2πikn/N) for k from 0 to K − 1.
    pub values: Vec<(f64, f64)>,
    /// A bound of the 2-norm, over those bins, of their difference from their
    /// exact values: +∞ where its analysis does not hold.
    pub bound: f64,
}

/// The transform of `data`, N complex numbers as (real, imaginary) pairs, N a
/// power of two: yₖ = Σⱼ xⱼ e^(−2πijk/N) for k from 0 to N − 1, or `None` for
/// any other length or where its memory cannot be had. The numbers are taken in bit-reversed order, then t
/// stages, t = log₂ N, join pairs of transforms of N/2ˢ numbers by butterflies
/// (a, b) → (a + wb, a − wb), w = e^(−2πik/N) from [`cos2pi`] and [`sin2pi`] at
/// the exact k/N, each product's two parts fused; every operation is in one
/// order for one N, so that the transform is the same number wherever its
/// input is.
///
/// Each stage maps its input to √2 times a unitary map of it, so that, with
/// each stage's roundings within η of its result in the 2-norm, the transform
/// is within ((1 + η)ᵗ − 1)‖y‖₂ ≤ 4.47·t·u·‖y‖₂ of its exact value: the form
/// of \[HIGHAM\] Theorem 24.2, which bounds it by tη/(1 − tη) with
/// η = μ + γ₄(√2 + μ) for products not fused. Here a butterfly's product errs
/// by at most (2u + u²)|w||b| and the twiddle by μ = 1.46u, the errors of
/// cos2pi and sin2pi, and its two sums round each part once, so that
/// η = μ + 3u + O(u²), below 4.46u, as `scripts/rounding_bounds.py` computes: a
/// stage's error as \[BRISEBARRE-FFT\] Theorem 7 has it for fused products.
/// The bound takes each k/N exactly, as binary64 holds it for N up to 2⁵³;
/// beyond, k/N rounds, and the transform is binary64's without it.
/// The transform is finite wherever Σⱼ|xⱼ| is below half of binary64's largest
/// number.
#[must_use]
pub fn transform(data: &[(f64, f64)]) -> Option<Vec<(f64, f64)>> {
    let n = data.len();
    if !n.is_power_of_two() {
        return None;
    }
    let bits = n.trailing_zeros();
    let mut out = Vec::new();
    out.try_reserve_exact(n).ok()?;
    out.resize(n, (0.0, 0.0));
    for (i, &x) in data.iter().enumerate() {
        out[reversed(i, bits)] = x;
    }
    let size = exact(n);
    let mut twiddles = Vec::new();
    twiddles.try_reserve_exact(n / 2).ok()?;
    twiddles.extend((0..n / 2).map(|k| {
        let turns = exact(k) / size;
        (cos2pi(turns), -sin2pi(turns))
    }));
    let mut half = 1;
    while half < n {
        let stride = n / (2 * half);
        for block in out.chunks_exact_mut(2 * half) {
            let (low, high) = block.split_at_mut(half);
            for (j, (a, b)) in low.iter_mut().zip(high.iter_mut()).enumerate() {
                let (wr, wi) = twiddles[j * stride];
                let re = wr.mul_add(b.0, -(wi * b.1));
                let im = wr.mul_add(b.1, wi * b.0);
                *b = (a.0 - re, a.1 - im);
                *a = (a.0 + re, a.1 + im);
            }
        }
        half *= 2;
    }
    Some(out)
}

/// The first N/2 + 1 bins of the transform of N real numbers, N a power of
/// two: yₖ for k from 0 to N/2, the others being their conjugates,
/// y_(N−k) = ȳₖ. They are [`transform`]'s of the numbers with no imaginary
/// part, bit for bit, within its bound; `None` for any other length or where
/// its memory cannot be had.
#[must_use]
pub fn real(data: &[f64]) -> Option<Vec<(f64, f64)>> {
    let mut complex = Vec::new();
    complex.try_reserve_exact(data.len()).ok()?;
    complex.extend(data.iter().map(|&x| (x, 0.0)));
    let mut out = transform(&complex)?;
    out.truncate(data.len() / 2 + 1);
    Some(out)
}

/// The first `count` bins of the transform of `data`, N complex numbers as
/// (real, imaginary) pairs, N any length: Xₖ = Σₙ xₙ e^(−2πikn/N) for k from
/// 0 to K − 1, K = `count`, those beyond N being the bins of k mod N, with a
/// bound of their error (MATH §12.7); K zeros where N is 0. `None` where
/// N + K − 1 or its power of two passes the largest usize or where its memory
/// cannot be had.
///
/// By Bluestein's identity kn = (k² + n² − (k − n)²)/2 \[BLUESTEIN\], with the
/// chirp wₘ = e^(−πim²/N), Xₖ = wₖcₖ for the convolution cₖ = Σₙ aₙw̄ₖ₋ₙ of
/// aₙ = xₙwₙ, which takes J = N + K − 1 values of w̄: three of [`transform`]'s
/// transforms of length L, the least power of two at least J, take it, A of
/// the aₙ padded with zeros, B of w̄ₘ for m from −(N − 1) to K − 1 placed at
/// m mod L, and c the conjugate of the transform of the conjugates of the
/// products of Aⱼ and Bⱼ, divided by L, exactly. Each wₘ takes its phase
/// m²/(2N) mod 1 from the integer m² mod 2N, exact, over 2N, as a number in
/// [−1/2, 1/2] rounded once, so that it errs by at most
/// χ = πu + μ(1 + πu), below 4.61u, μ = 1.457u the error of [`cos2pi`] and
/// [`sin2pi`]; each product of two complex numbers is two fused steps a part,
/// within p = (2 + u)u of the product of their sizes.
///
/// The bound is a posteriori. With ε = ℓη/(1 − ℓη) the bound of [`transform`]
/// at length L = 2^ℓ, σ = χ + p(1 + χ) the error of a product by a chirp,
/// δ = σ + ε(1 + σ) and δ′ = χ + ε(1 + χ), A and B are within √L‖x‖₂δ and
/// √(LJ)δ′ of their exact values in the 2-norm, and the products within
/// ‖Â − A‖₂ max|B̂ⱼ| + max|Aⱼ| ‖B̂ − B‖₂ + p‖Â‖₂ max|B̂ⱼ|, so that the
/// convolution is within
///
/// E = ‖x‖₂(ρB̂∞ + δδ′√(LJ)) + δ′√J Â∞,
///
/// ρ = δ + p(1 + δ) + ε(1 + p)(1 + δ), Â∞ and B̂∞ the largest |Âⱼ| and |B̂ⱼ| as
/// computed, each |z| taken at most |re| + |im|; and the bins are within
/// E + σ(√(N⌈K/N⌉)‖x‖₂ + E), their exact values' 2-norm being at most
/// √(N⌈K/N⌉)‖x‖₂ by Parseval's identity. The largest |Bⱼ|, a sum of a chirp's
/// J values, is some 2.2√N, where ‖w̄‖₁ = J would overstate it by √N; the
/// largest |Aⱼ| is a few ‖x‖₂ for an input that does not follow the chirp.
/// ‖x‖₂ is taken from its computed sum of squares, raised by (N + 4)u and by
/// the squares that underflow; results below binary64's normal numbers add at
/// most 2⁻¹⁰⁷⁰√L(1 + Â∞ + B̂∞); and the bound is raised by 2⁻⁴⁰ of itself for
/// its own roundings. It is +∞ where (N + 4)u passes 2⁻¹⁰, beyond which its
/// analysis does not hold, and where the input is not finite. The values are
/// finite wherever Σₙ|xₙ| is below binary64's largest number over 2LJ.
#[must_use]
pub fn bins(data: &[(f64, f64)], count: usize) -> Option<Bins> {
    let n = data.len();
    if n == 0 || count == 0 {
        let mut values = Vec::new();
        values.try_reserve_exact(count).ok()?;
        values.resize(count, (0.0, 0.0));
        return Some(Bins { values, bound: 0.0 });
    }
    let taps = n.checked_add(count)? - 1;
    let size = taps.checked_next_power_of_two()?;
    let chirp = chirp(n, n.max(count))?;
    let mut a = zeros(size)?;
    for (slot, (&x, &w)) in a.iter_mut().zip(data.iter().zip(&chirp)) {
        *slot = times(x, w);
    }
    let a = transform(&a)?;
    let mut b = zeros(size)?;
    for (slot, &w) in b.iter_mut().zip(&chirp[..count]) {
        *slot = conjugate(w);
    }
    for (m, &w) in chirp.iter().enumerate().take(n).skip(1) {
        b[size - m] = conjugate(w);
    }
    let b = transform(&b)?;
    let mut c = zeros(size)?;
    for (slot, (&x, &y)) in c.iter_mut().zip(a.iter().zip(&b)) {
        *slot = conjugate(times(x, y));
    }
    let c = transform(&c)?;
    // 1/L, a power of two, exactly.
    let scale = 1.0 / exact(size);
    let mut values = Vec::new();
    values.try_reserve_exact(count).ok()?;
    values.extend(
        chirp[..count]
            .iter()
            .zip(&c)
            .map(|(&w, &(re, im))| times(w, (re * scale, -im * scale))),
    );
    let bound = bound(data, count, taps, size, largest(&a), largest(&b));
    Some(Bins { values, bound })
}

/// The first `count` bins of the transform of N real numbers, N any length:
/// [`bins`]'s of the numbers with no imaginary part, bit for bit, with its
/// bound; `None` where it gives none.
#[must_use]
pub fn real_bins(data: &[f64], count: usize) -> Option<Bins> {
    let mut complex = Vec::new();
    complex.try_reserve_exact(data.len()).ok()?;
    complex.extend(data.iter().map(|&x| (x, 0.0)));
    bins(&complex, count)
}

/// wₘ = e^(−πim²/N) for m from 0 to `count` − 1: the phase m²/(2N) mod 1 from
/// the integer m² mod 2N, exact, over 2N, as a number in [−1/2, 1/2] rounded
/// once (exactly the quotient's rounding while 2N is below 2⁵³).
fn chirp(n: usize, count: usize) -> Option<Vec<(f64, f64)>> {
    let period = u128::try_from(n).ok()?.checked_mul(2)?;
    let size = wide(period);
    let mut out = Vec::new();
    out.try_reserve_exact(count).ok()?;
    for m in 0..count {
        let m = u128::try_from(m).ok()?;
        let rest = (m * m) % period;
        let turns = if rest > period / 2 {
            -(wide(period - rest) / size)
        } else {
            wide(rest) / size
        };
        out.push((cos2pi(turns), -sin2pi(turns)));
    }
    Some(out)
}

/// [`bins`]'s bound of the error of its bins, from the input, the count, J, the
/// transforms' length, and the largest |Âⱼ| and |B̂ⱼ| as computed.
fn bound(data: &[(f64, f64)], count: usize, taps: usize, size: usize, a: f64, b: f64) -> f64 {
    let n = data.len();
    let samples = exact(n);
    if (samples + 4.0) * U > 1.0 / 1024.0 {
        return f64::INFINITY;
    }
    let squares = data
        .iter()
        .fold(0.0, |sum, &(re, im)| re.mul_add(re, im.mul_add(im, sum)));
    // Each fused step rounds once, its terms are not negative, and those that
    // underflow lose at most half of the least subnormal each.
    let norm = samples.mul_add(f64::from_bits(2), squares).sqrt() * (samples + 4.0).mul_add(U, 1.0);
    let levels = f64::from(size.trailing_zeros());
    let epsilon = levels * ETA / (1.0 - levels * ETA);
    let sigma = CHIRP + PRODUCT * (1.0 + CHIRP);
    let delta = sigma + epsilon * (1.0 + sigma);
    let delta_prime = CHIRP + epsilon * (1.0 + CHIRP);
    let rho = delta + PRODUCT * (1.0 + delta) + epsilon * (1.0 + PRODUCT) * (1.0 + delta);
    let taps = exact(taps);
    let length = exact(size);
    let convolution =
        norm * rho.mul_add(b, delta * delta_prime * (length * taps).sqrt()) + delta_prime * taps.sqrt() * a;
    // Parseval's identity: Σ over k below N of |Xₖ|² = N‖x‖₂², K/N rounds up.
    let exact_norm = (samples * exact(count.div_ceil(n))).sqrt() * norm;
    let underflow = UNDERFLOW * length.sqrt() * (1.0 + a + b);
    let total = sigma.mul_add(exact_norm + convolution, convolution) + underflow;
    let raised = total.mul_add(MARGIN, total);
    if raised.is_finite() { raised } else { f64::INFINITY }
}

/// The largest |re| + |im| of the values as computed: at least the largest of
/// their sizes but for the sum's rounding, within u of itself, which the
/// bound's own 2⁻⁴⁰ covers.
fn largest(values: &[(f64, f64)]) -> f64 {
    values
        .iter()
        .fold(0.0, |most, &(re, im)| most.at_least(re.abs() + im.abs()))
}

/// a·b, two fused steps a part, as a butterfly's product.
fn times(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.mul_add(b.0, -(a.1 * b.1)), a.0.mul_add(b.1, a.1 * b.0))
}

/// The conjugate of z.
fn conjugate(z: (f64, f64)) -> (f64, f64) {
    (z.0, -z.1)
}

/// `count` zeros, or `None` where their memory cannot be had.
fn zeros(count: usize) -> Option<Vec<(f64, f64)>> {
    let mut out = Vec::new();
    out.try_reserve_exact(count).ok()?;
    out.resize(count, (0.0, 0.0));
    Some(out)
}

/// i with its `bits` low bits in reverse order.
fn reversed(i: usize, bits: u32) -> usize {
    if bits == 0 {
        0
    } else {
        i.reverse_bits() >> (usize::BITS - bits)
    }
}

/// k as binary64, exact below 2⁵³ and rounded once beyond.
fn exact(k: usize) -> f64 {
    let k = u64::try_from(k).unwrap_or(u64::MAX);
    let high = u32::try_from(k >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(k & 0xffff_ffff).unwrap_or(u32::MAX);
    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

/// k as binary64, exact below 2⁵³; beyond, within a few roundings of k, where
/// no bound is kept.
fn wide(k: u128) -> f64 {
    let high = usize::try_from(k >> 64).unwrap_or(usize::MAX);
    let low = usize::try_from(k & u128::from(u64::MAX)).unwrap_or(usize::MAX);
    exact(high).mul_add(18_446_744_073_709_551_616.0, exact(low))
}

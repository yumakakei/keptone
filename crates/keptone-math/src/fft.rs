// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! The discrete Fourier transform of N = 2ᵗ numbers (docs/MATH.md §12.6),
//! yₖ = Σⱼ xⱼ e^(−2πijk/N), by radix-2 decimation in time: the spectra of the
//! alias metric (§16.1), which the offline tools compute. It allocates, so the
//! audio path never takes it.

use crate::trig::{cos2pi, sin2pi};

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

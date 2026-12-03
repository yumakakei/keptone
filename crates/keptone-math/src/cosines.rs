// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: GPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// General Public License, version 3 or any later version
// (LICENSES/GPL-3.0-or-later.txt).

//! Sums of cosines Σ cₖ cos kθ by Reinsch's modification of Clenshaw's
//! recurrence, which the decimators' Kaiser-windowed halfbands (docs/MATH.md
//! §11.2) and the droop equaliser's fit (MATH §10.7) share.

use crate::{cos2pi, sin2pi};

/// Σ cₖ cos kθ, c₀ = h₀ and cₖ = 2hₖ, or 2(−1)ᵏhₖ where `alternate`, at
/// λ = −4 sin²(θ/2) = `lambda`, by Reinsch's modification of Clenshaw's
/// recurrence (MATH §11.2): δₖ = λbₖ₊₁ + cₖ + δₖ₊₁ and bₖ = δₖ + bₖ₊₁ from the
/// last coefficient down, and the sum (λ/2)b₁ + c₀ + δ₁. `halves` holds h₀ at
/// least.
pub(crate) fn sum(halves: &[f64], lambda: f64, alternate: bool) -> f64 {
    let (mut b, mut delta) = (0.0_f64, 0.0_f64);
    for (k, &h) in halves.iter().enumerate().skip(1).rev() {
        let c = if alternate && k % 2 == 1 { -2.0 * h } else { 2.0 * h };
        delta += lambda.mul_add(b, c);
        b += delta;
    }
    (0.5 * lambda).mul_add(b, halves[0] + delta)
}

/// The zero-phase sum Σ cₖ cos 2πkt, c₀ = h₀ and cₖ = 2hₖ, at t = `turns`
/// (MATH §10.7, §11.2): t is reduced exactly to r in [−1/2, 1/2]; where
/// |r| ≤ 1/4 the sum is [`sum`]'s from λ = −4 sin² πr, and elsewhere from
/// λ = −4 cos² πr for the coefficients (−1)ᵏcₖ, the same sum at 1/2 − |r|, so
/// that neither form meets the cancellation of 2 − 2 cos 2πr or of
/// 2 + 2 cos 2πr. With A = Σ k|cₖ| and B = Σ|cₖ| it is within u(8.8A + 3.5B)
/// of its value, the 3.92u of λ counting as a change of the frequency, of
/// 3.92u tan(πr) at most, and (n + 1)2⁻¹⁰⁷⁴ more where its terms reach the
/// subnormals, n + 1 the coefficients' count, as `scripts/rounding_bounds.py`
/// computes. With no coefficient it is 0.
pub(crate) fn zero_phase(halves: &[f64], turns: f64) -> f64 {
    if halves.is_empty() {
        return 0.0;
    }
    let r = turns - turns.round_ties_even();
    if r.abs() <= 0.25 {
        let s = sin2pi(0.5 * r);
        sum(halves, -4.0 * (s * s), false)
    } else {
        let c = cos2pi(0.5 * r);
        sum(halves, -4.0 * (c * c), true)
    }
}

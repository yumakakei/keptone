// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The bound of a product of complex numbers, each within a bound of its
//! value, as the decimators' cascades form their responses (docs/MATH.md
//! §11.2), and the raise of a bound computed in binary64 by its own
//! roundings.

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// p = (2 + u)u, a product of two complex numbers, two fused steps a part,
/// over the product of their sizes, raised.
pub(crate) const PRODUCT: f64 = 2.01 * U;

/// A bound of the error of the product of the `factors`, each its value as
/// computed and a bound of that value's error, formed as the cascades form
/// it: the first factor taken as it is, each later one multiplied in by a
/// fused product. With Ĥⱼ a factor as computed, bⱼ its bound and
/// Mⱼ = |Ĥⱼ| + bⱼ, at least |Ĥⱼ| and the exact factor's size, |Ĥⱼ| taken at
/// most |re| + |im|, the exact factors' product lies within the product of
/// the Mⱼ times the sum of bⱼ over Mⱼ of the computed factors', by the
/// telescoping sum of their differences; each of the m − 1 products rounds
/// within p of the product of its factors' sizes, at most the product of the
/// Mⱼ times (1 + p)ᵐ, and (1 + p)ᵐ is at most 1 + 2mp: the product is within
/// ΠMⱼ(Σbⱼ/Mⱼ + (m − 1)p)(1 + 2mp). Computed in binary64, it takes at most
/// 4m + 6 roundings of nonnegative quantities along each of its terms' ways,
/// three for each factor's size and its share of the product and one for its
/// share of the sum, and so is [`raised`] for 4m + 8. 0 with no factor; +∞
/// where the bound is not finite or its raise passes 1/4.
pub(crate) fn bound(factors: impl IntoIterator<Item = ((f64, f64), f64)>) -> f64 {
    let (mut most, mut share, mut count) = (1.0_f64, 0.0_f64, 0.0_f64);
    for ((re, im), error) in factors {
        let size = re.abs() + im.abs() + error;
        most *= size;
        share += error / size;
        count += 1.0;
    }
    if count == 0.0 {
        return 0.0;
    }
    let total = most * (count - 1.0).mul_add(PRODUCT, share) * (2.0 * count).mul_add(PRODUCT, 1.0);
    raised(total, 4.0_f64.mul_add(count, 8.0))
}

/// A bound `total` computed in binary64 from nonnegative quantities by at most
/// `count` roundings along the way of each of its terms, each within u of its
/// value, so that it lies within γ(count) = cu/(1 − cu) of the exact bound,
/// c = `count`, raised by 2cu of itself: while cu is at most 1/8, γ(c)/(1 −
/// γ(c)) = cu/(1 − 2cu) is at most 4cu/3, and 2cu leaves 2cu/3, at least 16u/3
/// where c is at least 8, for the raise's own rounding. +∞ where 2cu passes
/// 1/4 or the raised bound is not finite.
pub(crate) fn raised(total: f64, count: f64) -> f64 {
    let share = 2.0 * count * U;
    let out = total.mul_add(share, total);
    if share <= 0.25 && out.is_finite() {
        out
    } else {
        f64::INFINITY
    }
}

#[cfg(test)]
mod tests {
    use super::{U, raised};

    #[test]
    fn a_bound_is_raised_by_twice_its_count_of_roundings() {
        assert_eq!(raised(1.0, 8.0).to_bits(), 16.0_f64.mul_add(U, 1.0).to_bits());
        // 2cu = 1/4 exactly at c = 2⁵⁰, the last count taken; one more refused.
        let quarter = f64::from_bits((1023 + 50) << 52);
        assert_eq!(raised(4.0, quarter).to_bits(), 5.0_f64.to_bits());
        assert_eq!(raised(4.0, quarter + 1.0), f64::INFINITY);
        assert_eq!(raised(f64::NAN, 8.0), f64::INFINITY);
        assert_eq!(raised(f64::MAX, 8.0), f64::INFINITY);
        assert_eq!(raised(0.0, 8.0).to_bits(), 0.0_f64.to_bits());
    }
}

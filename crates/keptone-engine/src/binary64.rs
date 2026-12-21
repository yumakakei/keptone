// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the laws share of binary64: a number split exactly into an integer and
//! a part, or into its significand and its exponent, a scaling by a power of two
//! that is exact in the normal range, and the largest finite number taken for a
//! result beyond it (docs/MATH.md §0.5).

use keptone_math::exp2;

/// 2¹⁰²³ and 2⁻⁹⁶⁹, the steps of [`scaled`] above and below the normal range's
/// exponents, the second 2⁻¹⁰²²·2⁵³ as musl's scalbn takes it.
const TWO_TO_1023: f64 = f64::from_bits(2046 << 52);
const TWO_TO_MINUS_969: f64 = f64::from_bits(54 << 52);

/// 2⁶⁴, by which [`normalized`] takes a subnormal into the normal range exactly.
const TWO_TO_64: f64 = f64::from_bits((1023 + 64) << 52);

/// A number as the integer nearest it, ties to even, and the part within 1/2
/// that is left, exactly: Sterbenz's lemma where the integer is not 0, and the
/// number itself where it is.
pub(crate) fn split(value: f64) -> (f64, f64) {
    let whole = value.round_ties_even();
    (whole, value - whole)
}

/// A number as m·2^e, 1 ≤ |m| < 2 and e an integer, both exact, for a finite
/// number other than 0, and a zero as itself and 0; a subnormal is taken into
/// the normal range by 2⁶⁴ first, exactly.
pub(crate) fn normalized(value: f64) -> (f64, f64) {
    if value == 0.0 {
        return (value, 0.0);
    }
    let (value, shift) = if value.abs() < f64::MIN_POSITIVE {
        (value * TWO_TO_64, -64.0)
    } else {
        (value, 0.0)
    };
    let bits = value.to_bits();
    let exponent = u16::try_from((bits >> 52) & 0x7ff).unwrap_or(0);
    let significand = f64::from_bits((bits & !(0x7ff << 52)) | (1023 << 52));
    (significand, f64::from(exponent) - 1023.0 + shift)
}

/// value·2^k for an integral k, exactly where the result is normal: 2^k is
/// applied in steps of 2¹⁰²³ above the normal range's exponents and of 2⁻⁹⁶⁹
/// below them, two at most, as musl's scalbn takes them, so that a result in
/// the normal range is never rounded on the way and a subnormal one is
/// rounded within two steps of the subnormals; a result beyond binary64's
/// largest finite number is taken at it, with its sign (MATH §0.5).
pub(crate) fn scaled(value: f64, octaves: f64) -> f64 {
    let (mut value, mut octaves) = (value, octaves);
    for _ in 0..2 {
        if octaves > 1023.0 {
            value *= TWO_TO_1023;
            octaves -= 1023.0;
        }
        if octaves < -1022.0 {
            value *= TWO_TO_MINUS_969;
            octaves += 969.0;
        }
    }
    finite(value * exp2(octaves.clamp(-1022.0, 1023.0)))
}

/// A result beyond binary64's largest finite number, taken at it with its sign
/// (MATH §0.5).
pub(crate) fn finite(value: f64) -> f64 {
    value.clamp(-f64::MAX, f64::MAX)
}

/// Whether two values are the same binary64, as a change compares a
/// parameter's values before and after it.
pub(crate) fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

/// A count as binary64: exact below 2⁵³, rounded to the nearest beyond.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³ and rounded once beyond"
)]
pub(crate) fn count_f64(count: u64) -> f64 {
    count as f64
}

/// ⌊x⌋ as a count: 0 below 1 and for NaN, and the largest u64 from 2⁶⁴ on.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Rust's conversion of a binary64 to a u64 saturates, and takes NaN to 0"
)]
pub(crate) fn floor_count(x: f64) -> u64 {
    x.floor() as u64
}

#[cfg(test)]
mod tests {
    use super::{normalized, scaled};

    #[test]
    fn a_number_is_its_significand_times_its_power_of_two() {
        let least = f64::from_bits(1);
        let cases = [
            (1.0, 1.0, 0.0),
            (-0.75, -1.5, -1.0),
            (3.0, 1.5, 1.0),
            (f64::MAX, 2.0 - f64::EPSILON, 1023.0),
            (f64::MIN_POSITIVE, 1.0, -1022.0),
            (least, 1.0, -1074.0),
            (-least, -1.0, -1074.0),
            (f64::from_bits(0x000f_ffff_ffff_ffff), 2.0 - 2.0 * f64::EPSILON, -1023.0),
        ];
        for (value, significand, exponent) in cases {
            assert_eq!(normalized(value), (significand, exponent), "{value:e}");
        }
        for value in [1e-300, -1e300, 0.1, f64::from_bits(0x0000_0000_dead_beef), -7.0e-310] {
            let (m, e) = normalized(value);
            assert!((1.0..2.0).contains(&m.abs()) && e.fract() == 0.0, "{value:e}");
            assert_eq!(scaled(m, e).to_bits(), value.to_bits(), "{value:e}");
        }
        assert_eq!(normalized(-0.0).0.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(normalized(0.0), (0.0, 0.0));
    }
}

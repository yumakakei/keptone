// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Double-double arithmetic: a number held as the unevaluated sum `hi + lo` of two binary64, `hi`
//! the sum rounded to nearest and `lo` what that rounding left, about 106 bits in all. Plans use it
//! where binary64 would round too much while they are made (the twiddles of the FFT, the designs of
//! filters, through the elementary functions of [`crate::elementary`]), and the tests use it for
//! references that binary64 can be measured against.
//!
//! Each operation is within a bound of its exact result relatively, u = 2⁻⁵³, as long as nothing
//! overflows or underflows. The sum of two double-doubles is within 3u²/(1 − 4u) (`+`, Algorithm 6
//! of Joldes, Muller and Popescu, "Tight and Rigorous Error Bounds for Basic Building Blocks of
//! Double-Word Arithmetic", *ACM Transactions on Mathematical Software* 44(2), 2017), and their
//! product within 5u²/(1 + u)² (`*`, their Algorithm 11, whose bound Muller and Rideau proved
//! formally in "Formalization of Double-Word Arithmetic", *ACM Transactions on Mathematical
//! Software* 48(1), 2022). The product by a binary64 is within 2u²
//! ([`DoubleDouble::mul_f64`], Algorithm 9 of Joldes, Muller and Popescu) and the quotient by one
//! within 3u² ([`DoubleDouble::div_f64`], their Algorithm 15). The quotient of two double-doubles
//! is within 10u² + 2u³ (`/`), and the square root within 6u² ([`DoubleDouble::sqrt`]), as their
//! own documentation derives.

use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::eft::{fast_two_sum, two_product, two_sum};

/// A double-double: the number `hi + lo`, with `hi` that sum rounded to nearest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DoubleDouble {
    /// The number rounded to binary64.
    pub hi: f64,
    /// What the rounding left, at most half a unit in the last place of `hi`.
    pub lo: f64,
}

/// π/4 as a double-double: 0x3FE921FB54442D18 + 0x3C81A62633145C07. Each constant here is the
/// nearest binary64 and the nearest binary64 to what that leaves, within 2⁻¹⁰⁷ of its value
/// relatively.
pub const QUARTER_PI: DoubleDouble = DoubleDouble {
    hi: f64::from_bits(0x3FE9_21FB_5444_2D18),
    lo: f64::from_bits(0x3C81_A626_3314_5C07),
};

/// π as a double-double: 0x400921FB54442D18 + 0x3CA1A62633145C07.
pub const PI: DoubleDouble = DoubleDouble {
    hi: f64::from_bits(0x4009_21FB_5444_2D18),
    lo: f64::from_bits(0x3CA1_A626_3314_5C07),
};

/// ln 2 as a double-double: 0x3FE62E42FEFA39EF + 0x3C7ABC9E3B39803F.
pub const LN_2: DoubleDouble = DoubleDouble {
    hi: f64::from_bits(0x3FE6_2E42_FEFA_39EF),
    lo: f64::from_bits(0x3C7A_BC9E_3B39_803F),
};

/// log₂ e = 1/ln 2 as a double-double: 0x3FF71547652B82FE + 0x3C7777D0FFDA0D24.
pub const LOG2_E: DoubleDouble = DoubleDouble {
    hi: f64::from_bits(0x3FF7_1547_652B_82FE),
    lo: f64::from_bits(0x3C77_77D0_FFDA_0D24),
};

/// log₂ 10 as a double-double: 0x400A934F0979A371 + 0x3CA7F2495FB7FA6D.
pub const LOG2_10: DoubleDouble = DoubleDouble {
    hi: f64::from_bits(0x400A_934F_0979_A371),
    lo: f64::from_bits(0x3CA7_F249_5FB7_FA6D),
};

/// 1/π as a double-double: 0x3FD45F306DC9C883 + 0xBC76B01EC5417056.
pub const FRAC_1_PI: DoubleDouble = DoubleDouble {
    hi: f64::from_bits(0x3FD4_5F30_6DC9_C883),
    lo: f64::from_bits(0xBC76_B01E_C541_7056),
};

impl DoubleDouble {
    /// The double-double of one binary64, exactly.
    #[must_use]
    pub const fn from_f64(x: f64) -> Self {
        Self { hi: x, lo: 0.0 }
    }

    /// The quotient `numerator/denominator` of two integers below 2⁵³, which binary64 holds
    /// exactly, within 3u² of itself.
    ///
    /// # Panics
    ///
    /// If either integer is 2⁵³ or more, or the denominator is 0.
    #[must_use]
    pub fn ratio(numerator: u64, denominator: u64) -> Self {
        assert!(denominator > 0, "a ratio with a denominator");
        Self::from_f64(exact_f64(numerator)).div_f64(exact_f64(denominator))
    }

    /// The number rounded to binary64: `hi`, as `hi` is the sum rounded to nearest.
    #[must_use]
    pub const fn to_f64(self) -> f64 {
        self.hi
    }

    /// self·y, within 2u² of itself (Joldes, Muller and Popescu's Algorithm 9).
    #[must_use]
    pub fn mul_f64(self, y: f64) -> Self {
        let (product, error) = two_product(self.hi, y);
        let (hi, lo) = fast_two_sum(product, self.lo.mul_add(y, error));
        Self { hi, lo }
    }

    /// self/y, within 3u² of itself (Joldes, Muller and Popescu's Algorithm 15): the remainder
    /// hi − q·y of the quotient q rounded, which binary64 holds and the two-product and the
    /// subtraction give exactly, plus lo, rounded once and divided by y.
    #[must_use]
    pub fn div_f64(self, y: f64) -> Self {
        let quotient = self.hi / y;
        let (product, error) = two_product(quotient, y);
        let rest = ((self.hi - product) - error) + self.lo;
        let (hi, lo) = fast_two_sum(quotient, rest / y);
        Self { hi, lo }
    }

    /// The integer `n` below 2¹⁰⁶ as a double-double, exactly: its bits above the 53 lowest and
    /// those 53, each a binary64 exactly, summed without error.
    ///
    /// # Panics
    ///
    /// If `n` is 2¹⁰⁶ or more.
    #[must_use]
    pub fn from_u128(n: u128) -> Self {
        assert!(n < 1 << 106, "an integer below 2^106");
        let high = u64::try_from(n >> 53).expect("the high bits of an integer below 2^106");
        let low = u64::try_from(n & ((1 << 53) - 1)).expect("the 53 low bits of an integer");
        let (hi, lo) = fast_two_sum(exact_f64(high) * 9_007_199_254_740_992.0, exact_f64(low));
        Self { hi, lo }
    }

    /// self·2ᵏ, k from −2044 to 2046: exact unless it overflows or its parts fall below binary64's
    /// normal numbers.
    #[must_use]
    pub fn scaled(self, k: i32) -> Self {
        Self {
            hi: scale(self.hi, k),
            lo: scale(self.lo, k),
        }
    }

    /// |self|.
    #[must_use]
    pub fn abs(self) -> Self {
        if self.hi < 0.0 { -self } else { self }
    }

    /// The square root of self, within 6u² of itself where self is positive and nothing overflows
    /// or underflows; +0 at ±0 and NaN below 0. With s = √hi rounded, ρ = (hi − s² + lo)/s² lies
    /// within 3.01u of 0, and the result is s + t, t the remainder hi − s², taken by a fused
    /// operation, plus lo, rounded once, over 2s, rounded once: it leaves out −ρ²/8 + ⋯ of
    /// s√(1 + ρ), below 1.14u², and the three roundings of the remainder's part, each u of a value
    /// below 1.51u of s, add at most 4.55u².
    #[must_use]
    pub fn sqrt(self) -> Self {
        if self.hi <= 0.0 {
            return Self::from_f64(self.hi.sqrt() + 0.0);
        }
        let root = self.hi.sqrt();
        let rest = (-root).mul_add(root, self.hi) + self.lo;
        let (hi, lo) = fast_two_sum(root, rest / (2.0 * root));
        Self { hi, lo }
    }
}

/// x·2ᵏ, k from −2044 to 2046, in two steps by powers that binary64 holds: exact unless the
/// result overflows, or falls below binary64's normal numbers, where it lies within 2⁻¹⁰⁷⁴ of
/// x·2ᵏ, the second step scaling the first's rounding down.
fn scale(x: f64, k: i32) -> f64 {
    let first = k / 2;
    x * power_of_two(first) * power_of_two(k - first)
}

/// 2ᵏ for k from −1022 to 1023, from its bits.
///
/// # Panics
///
/// If k lies outside that range.
#[must_use]
pub fn power_of_two(k: i32) -> f64 {
    let biased = u64::try_from(k + 1023).expect("a power of two within binary64's normal exponents");
    assert!(
        (1..=2046).contains(&biased),
        "a power of two within binary64's normal exponents"
    );
    f64::from_bits(biased << 52)
}

/// `n` as a binary64, exactly.
///
/// # Panics
///
/// If `n` is 2⁵³ or more, beyond the integers that binary64 holds all of.
#[must_use]
pub fn exact_f64(n: u64) -> f64 {
    assert!(n < 1 << 53, "an integer below 2^53");
    let high = u32::try_from(n >> 32).expect("the high half of a 64-bit integer");
    let low = u32::try_from(n & 0xFFFF_FFFF).expect("the low half of a 64-bit integer");
    // Both halves are exact, the product by 2³² too, and so is their sum, below 2⁵³.
    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

impl Neg for DoubleDouble {
    type Output = Self;

    /// −self, exactly.
    fn neg(self) -> Self {
        Self {
            hi: -self.hi,
            lo: -self.lo,
        }
    }
}

impl Add for DoubleDouble {
    type Output = Self;

    /// self + other, within 3u²/(1 − 4u) of itself (Joldes, Muller and Popescu's Algorithm 6).
    fn add(self, other: Self) -> Self {
        let (sum_hi, sum_lo) = two_sum(self.hi, other.hi);
        let (tail_hi, tail_lo) = two_sum(self.lo, other.lo);
        let (hi, lo) = fast_two_sum(sum_hi, sum_lo + tail_hi);
        let (hi, lo) = fast_two_sum(hi, tail_lo + lo);
        Self { hi, lo }
    }
}

impl Sub for DoubleDouble {
    type Output = Self;

    /// self − other, as the sum of self and −other.
    fn sub(self, other: Self) -> Self {
        self + -other
    }
}

impl Mul for DoubleDouble {
    type Output = Self;

    /// self·other, within 5u²/(1 + u)² of itself (Joldes, Muller and Popescu's Algorithm 11, whose
    /// bound Muller and Rideau proved): hi·hi as a two-product, hi·lo′ rounded, lo·hi′ added by a
    /// fused operation, the sum of the two-product's error and that, rounded, and a fast two-sum.
    fn mul(self, other: Self) -> Self {
        let (product, error) = two_product(self.hi, other.hi);
        let tails = self.hi * other.lo;
        let tails = self.lo.mul_add(other.hi, tails);
        let (hi, lo) = fast_two_sum(product, error + tails);
        Self { hi, lo }
    }
}

impl Div for DoubleDouble {
    type Output = Self;

    /// self/other, within 10u² + 2u³ of itself: self over other's high part h, within 3u²
    /// ([`DoubleDouble::div_f64`]), times 1 − ê, ê the quotient e = l/h of other's parts rounded,
    /// |e| ≤ u, held exactly by a fast two-sum. (1 − ê)(1 + e) = 1 − e(ê/e − 1) − eê lies within
    /// 2u² + u³ of 1, and the product rounds within 5u²; their product lies within 10u² + 2u³ of 1
    /// for u = 2⁻⁵³.
    fn div(self, other: Self) -> Self {
        let quotient = self.div_f64(other.hi);
        let (hi, lo) = fast_two_sum(1.0, -(other.lo / other.hi));
        quotient * Self { hi, lo }
    }
}

/// A complex number of double-doubles, for the poles and zeros of designs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Complex {
    /// The real part.
    pub re: DoubleDouble,
    /// The imaginary part.
    pub im: DoubleDouble,
}

impl Complex {
    /// re + i·im.
    #[must_use]
    pub const fn new(re: DoubleDouble, im: DoubleDouble) -> Self {
        Self { re, im }
    }

    /// A real number.
    #[must_use]
    pub const fn real(re: DoubleDouble) -> Self {
        Self {
            re,
            im: DoubleDouble::from_f64(0.0),
        }
    }

    /// The conjugate.
    #[must_use]
    pub fn conj(self) -> Self {
        Self {
            re: self.re,
            im: -self.im,
        }
    }

    /// |self|², re² + im².
    #[must_use]
    pub fn norm(self) -> DoubleDouble {
        self.re * self.re + self.im * self.im
    }

    /// |self|.
    #[must_use]
    pub fn abs(self) -> DoubleDouble {
        self.norm().sqrt()
    }

    /// self·y for a double-double y.
    #[must_use]
    pub fn scale(self, y: DoubleDouble) -> Self {
        Self {
            re: self.re * y,
            im: self.im * y,
        }
    }

    /// The principal square root: √((|z| + re)/2) and im over twice that where re ≥ 0, and else
    /// |im| over twice √((|z| − re)/2) and that with the sign of im, so that no part cancels.
    #[must_use]
    pub fn sqrt(self) -> Self {
        let zero = DoubleDouble::from_f64(0.0);
        if self.re.hi == 0.0 && self.im.hi == 0.0 {
            return Self::real(zero);
        }
        let size = self.abs();
        if self.re.hi >= 0.0 {
            let root = (size + self.re).scaled(-1).sqrt();
            Self::new(root, self.im / root.scaled(1))
        } else {
            let root = (size - self.re).scaled(-1).sqrt();
            let im = if self.im.hi < 0.0 { -root } else { root };
            Self::new(self.im.abs() / root.scaled(1), im)
        }
    }
}

impl Neg for Complex {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            re: -self.re,
            im: -self.im,
        }
    }
}

impl Add for Complex {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            re: self.re + other.re,
            im: self.im + other.im,
        }
    }
}

impl Sub for Complex {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self {
            re: self.re - other.re,
            im: self.im - other.im,
        }
    }
}

impl Mul for Complex {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        Self {
            re: self.re * other.re - self.im * other.im,
            im: self.re * other.im + self.im * other.re,
        }
    }
}

impl Div for Complex {
    type Output = Self;

    /// self/other, as self times other's conjugate over |other|².
    fn div(self, other: Self) -> Self {
        let size = other.norm();
        let product = self * other.conj();
        Self {
            re: product.re / size,
            im: product.im / size,
        }
    }
}

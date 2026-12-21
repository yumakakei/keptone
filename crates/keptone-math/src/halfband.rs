// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The decimators' elliptic halfbands (docs/MATH.md §11.2): two-path
//! polyphase allpass filters \[VALENZUELA\] designed at activation by
//! \[HIIR\]'s formulas, with the nome computed exactly from Jacobi's λ of the
//! selectivity or of its complement, whichever gives the smaller nome. Here
//! are a stage's nome, the order that an attenuation asks of it, its
//! coefficients, its delay at 0 Hz and its response, and the cascade of
//! stages from the engine's rate to the host's, with its delay, its
//! response, and the bounds of its response's error and slope.

use core::f64::consts::{FRAC_1_SQRT_2, LOG2_10, PI};

use crate::MinMax;
use crate::exponential::{exp2, exp2m1};
use crate::logarithm::{log2, log2p1};
use crate::products;
use crate::trig::{cos2pi, sin2pi};

/// (π log₂ e)², correctly rounded: log₂ q · log₂ q′ for the nomes q and q′ of
/// a modulus and of its complement, ln q · ln q′ being π².
const PI_LOG2_E_SQUARED: f64 = 20.542_288_455_223_82;

/// The nome q = e^(−πK(k′)/K(k)) \[DLMF-22.2 (22.2.1)\] of the elliptic
/// halfband stage that passes [0, p] cycles per input sample, p = `passband`,
/// and stops [1/2 − p, 1/2] (MATH §11.2), or `None` unless p is in (0, 1/4).
///
/// The selectivity is k = tan² πp, from [`sin2pi`] and [`cos2pi`] of p/2, and
/// k′ = √(1 − k²) is taken as √(sin πΔ)/cos² πp with Δ = 1/2 − 2p, which equals
/// it and does not cancel as Δ falls. The nome of k′, q′ = e^(−πK(k)/K(k′)),
/// has ln q · ln q′ = π², and the smaller of the two is at most e^(−π): q where
/// k ≤ 1/√2, q′ elsewhere. It comes from Jacobi's λ = ½(1 − √k′)/(1 + √k′),
/// or ½(1 − √k)/(1 + √k) for q′: √k′ being θ₄(0, q)/θ₃(0, q)
/// \[DLMF-22.2 (22.2.2)\], the series of θ₃ ± θ₄ \[DLMF-20.2\] give
/// λ = (q + q⁹ + q²⁵ + ⋯)/(1 + 2q⁴ + 2q¹⁶ + ⋯), and so q = λ(1 + 2q⁴ + 2q¹⁶ +
/// ⋯)/(1 + q⁸ + q²⁴ + ⋯), which three steps of q ← λ(1 + 2q⁴)/(1 + q⁸) from
/// q = λ solve within 1.5 · 10⁻¹⁹ of q. λ is taken as k²/(2(1 + k′)(1 + √k′)²),
/// free of the cancellation of 1 − √k′, and the complement's as ½ tan(πΔ/2),
/// √k being tan πp; where k > 1/√2, q = 2^((π log₂ e)²/log₂ q′).
///
/// k is within 8.83u of its value and k′ within 7.15u, relatively, so that
/// where k ≤ 1/√2 λ is within 32.80u and q within 36.81u; elsewhere the
/// complement's λ is within 3.92u, q′ within 7.92u, log₂ q′ within 11.43u +
/// 1.62u · |log₂ q′| and so within 4.14u of itself, log₂ q within 6.14u, and q
/// within ln 2 · |log₂ q| · 6.14u + 1.86u of its value, at most 21.15u, as
/// `scripts/rounding_bounds.py` computes; and within 2⁻¹⁰⁷⁴ where it is
/// subnormal. Where p is so small that k² is below binary64's least number,
/// q, below k²/16, rounds to 0 as it is computed.
#[must_use]
pub fn nome(passband: f64) -> Option<f64> {
    let stage = stage(passband)?;
    Some(if stage.complementary {
        exp2(PI_LOG2_E_SQUARED / log2(stage.nome))
    } else {
        stage.nome
    })
}

/// What a stage's design takes of its passband p: the smaller of the nomes of
/// k and of k′, as [`nome`] computes it, and whether it is k′'s; and k′/√k =
/// 2√(sin πΔ)/sin 2πp, the factor of its coefficients' cn·dn, within 4.69u of
/// its value relatively: the square root of [`nome`]'s sin πΔ, within 2.46u,
/// then within 2.23u, sin2pi's 1.46u and the division. k′/√k is +∞ where
/// sin 2πp is subnormal, where the coefficients do not take it.
struct Stage {
    nome: f64,
    complementary: bool,
    complement_over_root: f64,
}

/// [`Stage`] for p in (0, 1/4), as [`nome`] computes it.
fn stage(passband: f64) -> Option<Stage> {
    if !(passband > 0.0 && passband < 0.25) {
        return None;
    }
    let half = 0.5 * passband;
    let (sine, cosine) = (sin2pi(half), cos2pi(half));
    let tangent = sine / cosine;
    let k = tangent * tangent;
    let transition = 0.5 - 2.0 * passband;
    let root = sin2pi(0.5 * transition).sqrt();
    let complement_over_root = 2.0 * root / sin2pi(passband);
    if k > FRAC_1_SQRT_2 {
        let quarter = 0.25 * transition;
        return Some(Stage {
            nome: jacobi(0.5 * sin2pi(quarter) / cos2pi(quarter)),
            complementary: true,
            complement_over_root,
        });
    }
    let complement = root / (cosine * cosine);
    let sum = 1.0 + complement.sqrt();
    Some(Stage {
        nome: jacobi(0.5 * (k * k) / ((1.0 + complement) * (sum * sum))),
        complementary: false,
        complement_over_root,
    })
}

/// The nome q of Jacobi's λ ≤ 0.04322, the λ of moduli up to 1/√2: the root of
/// q = λ(1 + 2q⁴ + 2q¹⁶ + ⋯)/(1 + q⁸ + q²⁴ + ⋯) by three steps of
/// q ← λ(1 + 2q⁴)/(1 + q⁸) from q = λ, which is within 2q⁴ < 7 · 10⁻⁶ of it.
/// Each step contracts by at most 8q⁴ < 2.8 · 10⁻⁵, so that three leave
/// 1.5 · 10⁻¹⁹ of q, and the terms left out are below 2.1q¹⁶ < 3.2 · 10⁻²² of
/// it; the last step's roundings add 4u to λ's error. These are Jacobi's series
/// q = λ + 2λ⁵ + 15λ⁹ + ⋯, of which HIIR takes four terms at every λ, up to
/// 1/2.
fn jacobi(lambda: f64) -> f64 {
    let mut q = lambda;
    for _ in 0..3 {
        let fourth = (q * q) * (q * q);
        q = lambda * 2.0_f64.mul_add(fourth, 1.0) / fourth.mul_add(fourth, 1.0);
    }
    q
}

/// The coefficients a₁, …, a_((N−1)/2) of the elliptic halfband stage that
/// passes [0, p] cycles per input sample, p = `passband`, of order N =
/// `order` (MATH §11.2): the odd-numbered of path 0 and the even-numbered of
/// path 1, each in [0, 1 − u], u = 2⁻⁵³: none for N = 1, the halfband
/// (1 + z⁻¹)/2. `None` unless p is in (0, 1/4) and N is odd, or where their
/// memory cannot be had.
///
/// MATH's w = √k sn(2cK/N, k) gives x = √((1 − kw²)(1 − w²/k))/(1 + w²) =
/// dn·cn/(1 + w²), which the theta functions of the nome give \[DLMF-22.2\]
/// at z′ = π/2 − cπ/N = π(N − 2c)/(2N), θ₂, θ₃ and θ₄ of cπ/N being θ₁, θ₄
/// and θ₃ of z′, as
///
/// x = (k′/√k) θ₁(z′)θ₄(z′)/(θ₃(z′)² + θ₂(z′)²),
///
/// so that 1 − w²/k = cn² and 1 − kw² = dn², which cancel as sn nears 1, are
/// never formed. Where k ≤ 1/√2, so that the nome q is at most e^(−π), the
/// theta functions are its series \[DLMF-20.2\]: θ₁ and θ₂ are 2q^(1/4) s₁ and
/// 2q^(1/4) s₂, s₁ = Σ (−1)ᵐ q^(m(m+1)) sin (2m + 1)z′ and
/// s₂ = Σ q^(m(m+1)) cos (2m + 1)z′, and θ₃ and θ₄ are 1 + 2 Σ (±1)ᵐ q^(m²)
/// cos 2mz′; and k′/√k = θ₄(0)²/(θ₃(0)θ₂(0)) \[DLMF-22.2 (22.2.2)\] takes
/// 2q^(1/4) out of the quotient:
///
/// x = G s₁θ₄/(θ₃² + 4√q s₂²), G = θ₄(0)²/(θ₃(0) s₂(0)).
///
/// Where k > 1/√2, q nears 1 as the transition narrows, and its series would
/// cancel; Jacobi's imaginary transformation \[DLMF-20.7 (20.7.30–20.7.33)\]
/// takes θ₁, θ₂, θ₃ and θ₄ of z′ to −iθ₁, θ₄, θ₃ and θ₂ of iy′, y′ = z′/T with
/// T = K(k′)/K(k), in the nome of k′, q′ = e^(−π/T), below e^(−π), each times
/// one factor, so that
///
/// x = (k′/√k) S C/(θ₃(iy′)² + θ₄(iy′)²),
///
/// S = −iθ₁(iy′) = Σ (−1)ᵐ (2^(−E′Aₘ) − 2^(−E′Bₘ)) and C = θ₂(iy′) =
/// Σ (2^(−E′Aₘ) + 2^(−E′Bₘ)), θ₃ and θ₄ of iy′ being 1 + Σ (±1)ᵐ (2^(−E′Pₘ) +
/// 2^(−E′Qₘ)), with E′ = −log₂ q′ and Aₘ = (2m + 1)((2m + 1)N − 2(N − 2c))/(4N),
/// Bₘ = Aₘ + Dₘ, Dₘ = (2m + 1)(N − 2c)/N, Pₘ = m((m − 1)N + 2c)/N and
/// Qₘ = m((m + 1)N − 2c)/N, each a whole number divided by a whole number
/// once; S's differences as −2^(−E′Aₘ)(2^(−E′Dₘ) − 1) through [`exp2m1`]; and
/// k′/√k as 2√(sin πΔ)/sin 2πp. q and q′ are those that [`nome`] takes from
/// Jacobi's λ, and the powers of q are 2^(−Ee), E = −log₂ q. In both forms each
/// sum of terms of both signs falls by a factor of at most 3e^(−π) < 0.13 from
/// its first term to its second, so that it does not cancel, but for θ₄(iy′),
/// which nears 0 as z′ nears π/2 and only adds its square to θ₃(iy′)², at
/// least 1. Each series is summed from m = 0 until its terms fall below 2⁻⁸⁰
/// of its first, within 6 terms; no quantity leaves binary64 at any passband,
/// the powers of q being 0 where q is, which leaves x = sin z′. Then
/// a = (1 − x)/(1 + x).
///
/// Each coefficient is within the bound that `scripts/halfband_references.py`
/// writes beside it from rounding analysis at its exact values: E within
/// 53.12u + 1.62u · E and E′ within 11.43u + 1.62u · E′, q being within 36.81u
/// and q′ within 7.92u and log2 within 0.81 ulp; a power 2^(−EX) or 2^(−E′X)
/// within ln 2 times X's share of that and 2u · EX, X and the product rounding
/// once each, and exp2's 1.86u; 2^(−Y) − 1 within its share of Y's error and
/// exp2m1's 1.24u; a sine or cosine within 1.46u and its angle's rounding; each
/// addition within u of its sum, the products and quotients each u, and k′/√k
/// within 4.69u; and a = (1 − x)/(1 + x) taking x's error times 2x/(1 − x²)
/// and 3u. At the defaults' last stages the bounds are at most 1420u, where
/// the first coefficient lies near 0, and 3240u as Δ falls to 2⁻⁵³. a is
/// taken within [0, 1 − u], the exact one lying in (0, 1), so that a
/// coefficient within u/2 of 1, which would round to 1 and put its section's
/// poles on the unit circle, is 1 − u.
#[must_use]
pub fn coefficients(passband: f64, order: u64) -> Option<Vec<f64>> {
    let stage = stage(passband)?;
    if order.is_multiple_of(2) {
        return None;
    }
    let count = usize::try_from((order - 1) / 2).ok()?;
    let mut out = Vec::new();
    out.try_reserve_exact(count).ok()?;
    let size = u128::from(order);
    let exponent = -log2(stage.nome);
    let factor = if stage.complementary {
        stage.complement_over_root
    } else {
        gain(exponent)
    };
    for index in 1..=u128::try_from(count).ok()? {
        let (numerator, denominator) = if stage.complementary {
            far(exponent, index, size)
        } else {
            near(exponent, index, size)
        };
        out.push(coefficient(factor * numerator / denominator));
    }
    Some(out)
}

/// a = (1 − x)/(1 + x), taken within [0, 1 − u]: the exact a lies in (0, 1),
/// but x within u/4 of 0 would round it to 1, and x rounded above 1 below 0.
fn coefficient(x: f64) -> f64 {
    ((1.0 - x) / (1.0 + x)).clamp(0.0, BELOW_ONE)
}

/// G = θ₄(0)²/(θ₃(0) s₂(0)) = 2q^(1/4) k′/√k in the nome q = 2^(−E), its
/// series summed until their terms fall below 2⁻⁸⁰.
fn gain(exponent: f64) -> f64 {
    let (mut odd_sum, mut t3, mut t4) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut term: u128 = 0;
    loop {
        let odd = power(exponent, term * (term + 1));
        let square = power(exponent, term * term);
        if term > 0 && odd < TINY && square < TINY {
            break;
        }
        odd_sum += odd;
        if term > 0 {
            t3 += square;
            t4 += if term.is_multiple_of(2) { square } else { -square };
        }
        term += 1;
    }
    let (theta3, theta4) = (2.0_f64.mul_add(t3, 1.0), 2.0_f64.mul_add(t4, 1.0));
    theta4 * theta4 / (theta3 * odd_sum)
}

/// s₁θ₄ and θ₃² + 4√q s₂² at z′ = π(N − 2c)/(2N) in the nome q = 2^(−E), for
/// c = `index` and N = `size`.
fn near(exponent: f64, index: u128, size: u128) -> (f64, f64) {
    let gap = size - 2 * index;
    let (mut s1, mut s2, mut t3, mut t4) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut term: u128 = 0;
    loop {
        let odd = power(exponent, term * (term + 1));
        let square = power(exponent, term * term);
        if term > 0 && odd * whole_f64(2 * term + 1) < TINY && square < TINY {
            break;
        }
        let sign = if term.is_multiple_of(2) { 1.0 } else { -1.0 };
        // (2m + 1)z′ and 2mz′ in turns: (2m + 1)(N − 2c)/(4N) and m(N − 2c)/(2N),
        // reduced.
        let angle = quotient((2 * term + 1) * gap % (4 * size), 4 * size);
        s1 = (sign * odd).mul_add(sin2pi(angle), s1);
        s2 = odd.mul_add(cos2pi(angle), s2);
        if term > 0 {
            let cosine = cos2pi(quotient(term * gap % (2 * size), 2 * size));
            t3 = square.mul_add(cosine, t3);
            t4 = (sign * square).mul_add(cosine, t4);
        }
        term += 1;
    }
    let (theta3, theta4) = (2.0_f64.mul_add(t3, 1.0), 2.0_f64.mul_add(t4, 1.0));
    let root = exp2(-0.5 * exponent);
    (s1 * theta4, theta3.mul_add(theta3, 4.0 * (root * (s2 * s2))))
}

/// S·C and θ₃(iy′)² + θ₄(iy′)² in the nome q′ = 2^(−E′), E′ = `exponent`, for
/// c = `index` and N = `size`: the terms of S and C are 2^(−E′Aₘ) times
/// 1 − 2^(−E′Dₘ) and 1 + 2^(−E′Dₘ), and those of θ₃ and θ₄ are
/// 2^(−E′Pₘ) + 2^(−E′Qₘ), until 2q′^(m(m−1)) and (2m + 1)q′^(m²), which bound
/// them beside their first, fall below 2⁻⁸⁰.
fn far(exponent: f64, index: u128, size: u128) -> (f64, f64) {
    let gap = size - 2 * index;
    let (mut sinh_sum, mut cosh_sum, mut t3, mut t4) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut term: u128 = 0;
    loop {
        if term > 1
            && 2.0 * power(exponent, term * (term - 1)) < TINY
            && power(exponent, term * term) * whole_f64(2 * term + 1) < TINY
        {
            break;
        }
        let sign = if term.is_multiple_of(2) { 1.0 } else { -1.0 };
        // Aₘ: (2m + 1)((2m + 1)N − 2(N − 2c)) over 4N, below 0 only at m = 0
        // where 4c < N.
        let (odd, double) = (2 * term + 1, 2 * gap);
        let rising = if odd * size >= double {
            quotient(odd * (odd * size - double), 4 * size)
        } else {
            -quotient(odd * (double - odd * size), 4 * size)
        };
        let rising = exp2(-(exponent * rising));
        let falling = exp2m1(-(exponent * quotient(odd * gap, size)));
        sinh_sum = (sign * rising).mul_add(-falling, sinh_sum);
        cosh_sum = rising.mul_add(2.0 + falling, cosh_sum);
        if term > 0 {
            let lower = quotient(term * ((term - 1) * size + 2 * index), size);
            let upper = quotient(term * ((term + 1) * size - 2 * index), size);
            let pair = exp2(-(exponent * lower)) + exp2(-(exponent * upper));
            t3 += pair;
            t4 += sign * pair;
        }
        term += 1;
    }
    let (theta3, theta4) = (1.0 + t3, 1.0 + t4);
    (sinh_sum * cosh_sum, theta3.mul_add(theta3, theta4 * theta4))
}

/// The group delay at 0 Hz of the elliptic halfband stage of these
/// coefficients, in its input samples (MATH §11.2): the mean of its paths'
/// delays there, a section delaying by 2(1 − a)/(1 + a) and path 1 by one
/// sample more than its sections, so that the mean is half of all the
/// sections' delays and that sample, whichever path each section is in. Each
/// section's delay is within 3u of its value, their sum, of positive terms,
/// within the number of its terms times u of itself, and the last addition and
/// the halving add u.
#[must_use]
pub fn delay(coefficients: &[f64]) -> f64 {
    let sections: f64 = coefficients.iter().map(|&a| 2.0 * (1.0 - a) / (1.0 + a)).sum();
    f64::midpoint(sections, 1.0)
}

/// A cascade of elliptic halfband stages decimating by 2ᵐ from the engine's
/// rate to the host's (MATH §11.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Cascade {
    /// Each stage's coefficients, from the engine's rate down: stage j, from
    /// 1, takes its input at 2^(m−j+1) times the host's rate.
    pub stages: Vec<Vec<f64>>,
    /// The cascade's group delay at 0 Hz in host samples, each stage's
    /// [`delay`] in its input samples over 2^(m−j+1), summed from stage 1.
    pub delay: f64,
}

impl Cascade {
    /// The delay that the output's latency takes (MATH §10.5, §11.2): the
    /// cascade's delay at 0 Hz rounded to the nearest whole host sample, a tie
    /// to the even one.
    #[must_use]
    pub fn whole_delay(&self) -> f64 {
        self.delay.round_ties_even()
    }

    /// The cascade's response at t = `turns` cycles per host sample, the
    /// decimators' response that the alias metric takes (MATH §16.1): the
    /// product of its stages' [`response`]s from its last stage, stage j at
    /// t/2^(m−j+1) cycles per its input sample, as (real, imaginary) parts, 1
    /// where there is no stage, the first stage's response taken as it is and
    /// each later one multiplied in by a fused product; [`Cascade::bound`]
    /// bounds its error. It allocates nothing.
    #[must_use]
    pub fn response(&self, turns: f64) -> (f64, f64) {
        let mut out = (1.0_f64, 0.0_f64);
        let mut scale = 0.5;
        for stage in self.stages.iter().rev() {
            let h = response(stage, turns * scale);
            out = (out.0.mul_add(h.0, -(out.1 * h.1)), out.0.mul_add(h.1, out.1 * h.0));
            scale *= 0.5;
        }
        out
    }

    /// A bound of the error of [`Cascade::response`] at t = `turns` (MATH
    /// §11.2): with each stage's response Ĥⱼ as computed, its bound bⱼ,
    /// ((σ + 2)n + 5.46)u/2 for its n coefficients as [`response`] has it, and
    /// Mⱼ = |Ĥⱼ| + bⱼ, at least |Ĥⱼ| and |Hⱼ|, the m stages' product is within
    /// ΠMⱼ(Σbⱼ/Mⱼ + (m − 1)p)(1 + 2mp), p = (2 + u)u a fused product's error,
    /// raised by 2(4m + 8)u of itself for the bound's own roundings: 0 with no
    /// stage, +∞ where the bound is not finite or that raise passes 1/4. It
    /// allocates nothing.
    #[must_use]
    pub fn bound(&self, turns: f64) -> f64 {
        let mut scale = 0.5;
        products::bound(self.stages.iter().rev().map(|stage| {
            let h = response(stage, turns * scale);
            scale *= 0.5;
            (h, response_bound(stage.len()))
        }))
    }

    /// A bound of the size of the response's derivative in t, |dH/dt| a turn,
    /// at every frequency (MATH §11.2), so that the response at a frequency
    /// rounded by δ lies within δ times it of the response at the frequency
    /// itself. A stage is the mean of two allpass paths, one a sample later
    /// than the other, each section (a + z⁻²)/(1 + az⁻²) delaying by at most
    /// 2(1 + |a|)/|1 − |a|| samples at any frequency, so that the stage's
    /// response is at most 1 in size and its derivative at most
    /// π(1 + Σ 2(1 + |a|)/|1 − |a||) a turn at its input; the cascade's is the
    /// sum of its stages', each halved once for each stage from the last, as
    /// their frequencies are. Computed in binary64, of nonnegative quantities,
    /// its terms rounded at most n + m + 7 times along their ways, n a stage's
    /// coefficients and m the stages, it is raised by 2cu of itself, c = 8 +
    /// Σ(n + 8), for its own roundings; where a stage's frequency underflows,
    /// its term moves by at most 2⁻¹⁰⁷⁴, far below that raise. 0 with no
    /// stage; +∞ where a coefficient is ±1 or not finite, or where the bound is
    /// not finite or 2cu passes 1/4. It allocates nothing.
    #[must_use]
    pub fn slope(&self) -> f64 {
        let (mut total, mut scale, mut count) = (0.0_f64, 0.5_f64, 8.0_f64);
        for stage in self.stages.iter().rev() {
            let delays = stage
                .iter()
                .fold(0.0_f64, |sum, &a| sum + 2.0 * (1.0 + a.abs()) / (1.0 - a.abs()).abs());
            total = (scale * PI).mul_add(1.0 + delays, total);
            scale *= 0.5;
            count += whole_f64(u128::try_from(stage.len()).unwrap_or(u128::MAX)) + 8.0;
        }
        products::raised(total, count)
    }
}

/// [`response`]'s bound for n coefficients, ((σ + 2)n + 5.46)u/2, σ = 24.2,
/// as `scripts/rounding_bounds.py` computes it: n as binary64, exact below
/// 2⁵³.
fn response_bound(n: usize) -> f64 {
    let n = whole_f64(u128::try_from(n).unwrap_or(u128::MAX));
    26.2_f64.mul_add(n, 5.46) * (f64::EPSILON / 4.0)
}

/// The cascade of m = `stages` elliptic halfbands from 2ᵐfₛ to fₛ, fₛ =
/// `host_rate`, each passing [0, fₚ], fₚ = `passband`, and stopping the band
/// that its decimation folds onto it by A = `attenuation` decibels (MATH
/// §11.2): stage j's passband is fₚ/Rⱼ cycles per input sample, Rⱼ =
/// 2^(m−j+1)fₛ, and its coefficients are [`coefficients`] of the [`order`] of
/// its [`nome`]. With no stage the cascade is empty and its delay 0.
///
/// `None` where a stage's passband is not in (0, 1/4) of its rate, as a
/// passband at or above fₛ/2 is where m is at least 1, which MATH refuses, or
/// where an order or its coefficients' memory cannot be had. The delay is
/// within the sum of its stages' bounds, each over 2^(m−j+1), and m u of
/// itself for the sum.
#[must_use]
pub fn cascade(host_rate: f64, stages: u32, passband: f64, attenuation: f64) -> Option<Cascade> {
    let mut out = Cascade {
        stages: Vec::new(),
        delay: 0.0,
    };
    out.stages.try_reserve_exact(usize::try_from(stages).ok()?).ok()?;
    for j in 1..=stages {
        let ratio = exp2(f64::from(stages - j + 1));
        let p = passband / (host_rate * ratio);
        let a = coefficients(p, order(nome(p)?, attenuation)?)?;
        out.delay += delay(&a) / ratio;
        out.stages.push(a);
    }
    Some(out)
}

/// The response H = (A₀(z²) + z⁻¹A₁(z²))/2 at z = e^(2πit), t = `turns` cycles
/// per input sample, of the elliptic halfband stage of these coefficients
/// (MATH §11.2), each path the product of its sections (a + z⁻²)/(1 + az⁻²), as
/// (real, imaginary) parts. A section is
///
/// ((2(1 + a²) cos²ω − (1 − a)²) − i sin 2ω (1 − a)(1 + a))/((1 − a)² + 4a cos²ω)
///
/// at ω = 2πt, the plain form's 2a + cos 2ω (1 + a²) and 1 + 2a cos 2ω + a²
/// written so that they do not cancel where cos 2ω nears −1 and a nears 1,
/// which the halfband's middle and its last coefficients bring together: each
/// term is at most twice the denominator, so that a section, of size 1, errs
/// by at most σ = 24.2u; each fused product of a path's sections adds σ and 2u,
/// z⁻¹ errs by sin2pi's 1.46u, and the sum of the paths rounds each part once,
/// so that H is within ((σ + 2)n + 5.46)u/2 ≤ 13.1nu + 2.73u of its value
/// absolutely, n the coefficients' number, as `scripts/rounding_bounds.py`
/// computes. It allocates nothing.
#[must_use]
pub fn response(coefficients: &[f64], turns: f64) -> (f64, f64) {
    let (cosine, sine) = (cos2pi(turns), sin2pi(turns));
    let double = sin2pi(2.0 * turns);
    let mut paths = [(1.0_f64, 0.0_f64); 2];
    for (c, &a) in coefficients.iter().enumerate() {
        let below = 1.0 - a;
        let square = below * below;
        let real = (2.0 * a.mul_add(a, 1.0) * cosine).mul_add(cosine, -square);
        let imaginary = -(double * (below * (1.0 + a)));
        let denominator = (4.0 * a * cosine).mul_add(cosine, square);
        let section = (real / denominator, imaginary / denominator);
        let path = &mut paths[c % 2];
        *path = (
            path.0.mul_add(section.0, -(path.1 * section.1)),
            path.0.mul_add(section.1, path.1 * section.0),
        );
    }
    let [first, second] = paths;
    // z⁻¹A₁ with z⁻¹ = cos ω − i sin ω.
    let later = (
        cosine.mul_add(second.0, sine * second.1),
        cosine.mul_add(second.1, -(sine * second.0)),
    );
    (f64::midpoint(first.0, later.0), f64::midpoint(first.1, later.1))
}

/// 1 − 2⁻⁵³, the largest binary64 below 1, above which no coefficient is
/// taken, so that every section keeps its poles inside the unit circle.
const BELOW_ONE: f64 = 0.999_999_999_999_999_9;

/// 2⁻⁸⁰, below which a theta series' terms are left out.
const TINY: f64 = 8.271_806_125_530_277e-25;

/// q^e = 2^(−E·e) for a whole e: 1 for e = 0, whatever E is, and 0 where it
/// is below binary64.
fn power(exponent: f64, e: u128) -> f64 {
    if e == 0 {
        return 1.0;
    }
    exp2(-(exponent * whole_f64(e)))
}

/// numerator/denominator, both whole and at most 2⁵³, rounded once.
fn quotient(numerator: u128, denominator: u128) -> f64 {
    whole_f64(numerator) / whole_f64(denominator)
}

/// A whole number as binary64, rounded where it is beyond 2⁵³.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count's binary64, exact below 2⁵³, where every one of these is"
)]
fn whole_f64(value: u128) -> f64 {
    value as f64
}

/// The order N of the elliptic halfband stage of nome q = `nome` whose
/// stopband's peak power is at most 10^(−A/10), A = `attenuation` in decibels:
/// the least odd number for which 4q^(N/2)/(1 + 4q^(N/2)) is
/// (MATH §11.2), so that N ≥ 2(log₂ ε − 2 − log₂(1 − ε))/log₂ q with ε =
/// 10^(−A/10), log₂ ε = −A log₂ 10/10, taken through logarithms so that it is
/// finite for every A. It is the least odd number at least that bound as
/// binary64 computes it, within a few u of its value: where the
/// bound lies that close above an odd number, N may be that odd number, and
/// the stopband's peak then lies above 10^(−A/10) by a relative few u times
/// ln 10^(A/10).
///
/// `None` unless q is in [0, 1) and A above 0, or where N exceeds 2⁶⁴; a nome
/// of 0 takes N = 1, the halfband (1 + z⁻¹)/2, whose stopband's peak power
/// k/(1 + k) = sin² πp is the condition's at N = 1.
#[must_use]
pub fn order(nome: f64, attenuation: f64) -> Option<u64> {
    if !((0.0..1.0).contains(&nome) && attenuation > 0.0) {
        return None;
    }
    let power = -(attenuation * LOG2_10) / 10.0;
    let rest = log2p1(-exp2(power));
    let bound = 2.0 * ((power - 2.0) - rest) / log2(nome);
    if bound.is_nan() || bound >= 18_446_744_073_709_551_616.0 {
        return None;
    }
    let whole = whole(bound.at_least(1.0).ceil());
    Some(if whole.is_multiple_of(2) { whole + 1 } else { whole })
}

/// A whole binary64 of [0, 2⁶⁴) as an integer.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly"
)]
fn whole(value: f64) -> u64 {
    value as u64
}

#[cfg(test)]
mod tests {
    use super::{BELOW_ONE, coefficient};

    #[test]
    fn coefficients_stay_within_their_range() {
        assert_eq!(coefficient(0.5), 1.0 / 3.0);
        assert_eq!(coefficient(1e-17), BELOW_ONE, "x within u/4 of 0");
        assert_eq!(coefficient(1.0 + f64::EPSILON), 0.0, "x rounded above 1");
        assert_eq!(BELOW_ONE, 1.0 - f64::EPSILON / 2.0);
    }
}

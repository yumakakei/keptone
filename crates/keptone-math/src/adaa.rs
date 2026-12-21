// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Antiderivative antialiasing of the sine of a phase (docs/MATH.md §10): the
//! average of sin 2πx over one sample, x moving linearly between samples, in
//! the closed forms of the first order \[PARKER-ADAA\] and of the second, the
//! triangular kernel, the tent of two samples in time; the average over a part
//! of a sample, where a jump splits it (MATH §10.9); and a sample's box and
//! slope for a feedback stage's delay-free solution, sin Θ with Θ − β sin Θ = Φ
//! (MATH §10.8).
//!
//! The inputs are the phase at the previous sample, x = xₙ₋₁ in turns, and the
//! increments of the phase over the sample and over the one before it,
//! Δₙ = xₙ − xₙ₋₁ and Δₙ₋₁ = xₙ₋₁ − xₙ₋₂, which the engine computes directly
//! (MATH §10.1). [`first_order`] and [`triangular`] first reduce x exactly to
//! r = x − round(x), |r| ≤ 1/2, so that their errors do not grow with |x|. The
//! bounds are absolute, an output being an average of a sine, at most 1 in
//! size, and u is 2⁻⁵³; `scripts/rounding_bounds.py` computes their constants
//! from the bounds of sin2pi, cos2pi, sinc and sinc′.

use core::f64::consts::{PI, TAU};

use crate::kepler;
use crate::quadrature::{self, Rule};
use crate::sinc::{sinc, sinc_prime};
use crate::trig::{cos2pi, sin2pi};

/// 2⁵², from which every binary64 is an integer.
const INTEGERS_FROM: f64 = 4_503_599_627_370_496.0;

/// ADAA-1 (MATH §10.2): ∫₀¹ sin 2π(x + τΔ) dτ = sinc(Δ) sin 2π(x + Δ/2), with
/// x = xₙ₋₁ and Δ = Δₙ, within 9 · 2⁻⁵³ absolute.
///
/// The midpoint r + Δ/2 rounds once, by at most u/2 where |Δ| < 1, and the
/// sine moves by at most 2π that far; sinc's relative error is below 2.46u,
/// sin2pi's below 1.46u, and the product rounds once: error ≤ πu + 4.92u =
/// 8.06u where |Δ| < 1. From |Δ| = 1 on, |sinc Δ| ≤ 1/(π|Δ|) shrinks both
/// parts, to at most 2.4u. Δ = 0 gives sin2pi(x).
#[must_use]
pub fn first_order(x: f64, delta: f64) -> f64 {
    let r = x - x.round_ties_even();
    sinc(delta) * sin2pi(0.5_f64.mul_add(delta, r))
}

/// ADAA-2 by the triangular kernel (MATH §10.3): the tent of two samples about
/// xₙ₋₁ = x, ∫₋₁¹ (1 − |t|) sin 2πx(t) dt with x linear on each side, in
/// closed form,
///
/// ½(sinc Δ′ sin 2πm′ + sinc Δ sin 2πm) + (cos 2πm sinc′Δ − cos 2πm′ sinc′Δ′)/(2π),
///
/// with r the reduced x, m = r + Δ/2 and m′ = r − Δ′/2, Δ = Δₙ and Δ′ = Δₙ₋₁:
/// [`tent`] of the two [`side`]s, within 13.3u absolute (1.5 · 10⁻¹⁵) as
/// [`tent`] says, and finite for every finite input. A still phase,
/// Δ = Δ′ = 0, gives sin2pi(x).
#[must_use]
pub fn triangular(x: f64, delta: f64, previous: f64) -> f64 {
    let r = x - x.round_ties_even();
    tent(
        side(0.5_f64.mul_add(delta, r), delta),
        side((-0.5_f64).mul_add(previous, r), previous),
    )
}

/// One side of the triangular kernel, the sample on which the phase moves by
/// Δ about its midpoint m (MATH §10.3): its box sinc Δ sin 2πm, ADAA-1's
/// average over it, and its slope cos 2πm sinc′Δ, which the tent's weights
/// take. The engine computes each sample's side once, the later side of one
/// sample being the earlier of the next.
#[must_use]
pub fn side(midpoint: f64, delta: f64) -> (f64, f64) {
    (sinc(delta) * sin2pi(midpoint), cos2pi(midpoint) * sinc_prime(delta))
}

/// The triangular kernel from its later and its earlier [`side`], each a box
/// and a slope: ½(later box + earlier box) + (later slope − earlier slope)/(2π)
/// (MATH §10.3).
///
/// Where each side's midpoint has been rounded once from its exact value, the
/// result is within 13.3u absolute of the kernel. Each side errs by at most
/// 5.11u of it, at |Δ| = 1/2: the rounding of its midpoint, which moves the
/// sine and cosine by at most 2π times half an ulp of m; sinc's relative 2.46u,
/// sin2pi's and cos2pi's 1.46u, sinc′'s two ulp below 1/2 and 9 · 2⁻⁵³
/// absolute from 1/2 on; and the products. The sum of the boxes, the
/// difference of the slopes, the division by 2π and the fused step that adds
/// them round by at most 3.03u more. Beyond |Δ| = 64, sinc and sinc′ shrink as
/// 1/|Δ| while the midpoint's rounding grows as |Δ|, so that their product,
/// and the error, stay below the bound; `scripts/rounding_bounds.py` computes
/// the constants.
#[must_use]
pub fn tent(later: (f64, f64), earlier: (f64, f64)) -> f64 {
    0.5_f64.mul_add(later.0 + earlier.0, (later.1 - earlier.1) / TAU)
}

/// A part of a sample (MATH §10.9): the integral over a part of length L of
/// (w + γs) sin 2π(m + sδ/L), s running over [−L/2, L/2] from the part's
/// midpoint, in closed form,
///
/// L(w sinc δ sin 2πm − γL cos 2πm sinc′δ/(2π)),
///
/// with m = `midpoint`, the phase at the part's midpoint, δ = `increment`, the
/// phase's increment over the part, L = `length`, w = `weight`, the kernel's
/// weight at the midpoint, and γ = `slope`, the weight's slope over the
/// sample: w = 1 and γ = 0 for ADAA-1's box, w = ½ and γ = −1 for the later
/// side of the triangular kernel and γ = 1 for the earlier. The inputs taken
/// as exact, within u|L|(7.92|w| + 3.11|γL|) absolute: the box's three factors,
/// sinc's relative 2.46u and sin2pi's 1.46u; the slope's four factors and the
/// division by 2π, cos2pi's 1.46u and sinc′'s error; and the difference and
/// the product by L, as `scripts/rounding_bounds.py` computes them. Finite for
/// every finite m and δ where L, w and γ are at most 1 in size.
#[must_use]
pub fn part(midpoint: f64, increment: f64, length: f64, weight: f64, slope: f64) -> f64 {
    let average = weight * sinc(increment) * sin2pi(midpoint);
    let correction = slope * length * cos2pi(midpoint) * sinc_prime(increment) / TAU;
    length * (average - correction)
}

/// A sample's box and slope for a feedback stage's delay-free solution,
/// sin Θ with Θ − β sin Θ = Φ, Φ linear over the sample (MATH §10.8): with σ
/// and δ the half-sum and the half-difference of the sample's two Θs, in
/// turns `midpoint` = σ/(2π) and `increment` = 2δ/(2π), unwrapped, S(z) =
/// sin z/z and D = 1 − β cos σ S(δ),
///
/// B = S(δ) sin σ (1 − β cos σ cos δ)/D, the average of sin Θ over the
/// sample, ADAA-1's, and
///
/// C = (π/(2D²))(2 cos σ S′(δ) − β cos 2σ S′(2δ) + β(1 − S(2δ))/δ
/// − (β²/2) S(δ)² sin δ (cos σ + cos 3σ/3)),
///
/// for which ½B + C/(2π) and ½B − C/(2π) are the integrals over the sample of
/// 1 − t and of t times sin Θ, t its time from its start: so [`tent`] of two
/// such sides is the triangular kernel of the stage; and a part of a sample,
/// of length L, on which the kernel weighs by w at its middle and its weight
/// moves by γ a sample, contributes L(wB − γL·C/(2π)), B and C of the part's
/// own two Θs, as [`part`] does for a plain operator. At β = 0 they are
/// [`side`]'s, bit for bit. β is at most 1 in size.
///
/// Where β cos σ < 0, D is at least 1 − 0.22|β|, nothing cancels, and B and C
/// are taken as written above: B within u(5.92 + 9.10|β|)/D + 2u
/// and C within u(12.2 + 44.8|β| + 13.0β²)/D² + 6.3u. A negative β elsewhere
/// is taken half a turn away, as the solver takes it (MATH §9.4): Θ = Ψ + π
/// with Ψ − |β| sin Ψ = Φ − π, so that B and C are those of |β| at σ − π,
/// negated, the reduction exact as |σ| is at least a quarter turn there.
/// Where β cos σ ≥ 0 the cusp at σ = δ = 0, β = 1, at which D vanishes, is
/// near: B's two factors that vanish there are taken as sums that do not
/// cancel, and C, where D lies below 1/2, as its integral by a Gauss–Legendre
/// rule. So B is within 23.1u and C within 195u everywhere, as
/// `scripts/rounding_bounds.py` computes them.
#[must_use]
pub fn kepler_side(midpoint: f64, increment: f64, beta: f64) -> (f64, f64) {
    let r = midpoint - midpoint.round_ties_even();
    let u = increment;
    if beta == 0.0 {
        return side(r, u);
    }
    let cosine = cos2pi(r);
    if beta * cosine < 0.0 {
        return written(r, u, beta, cosine);
    }
    if beta < 0.0 {
        // |r| is at least 1/4 here, so that r ∓ 1/2 is exact.
        let across = if r > 0.0 { r - 0.5 } else { r + 0.5 };
        let (average, slopes) = cusped(across, u, -beta, cos2pi(across));
        return (-average, -slopes);
    }
    cusped(r, u, beta, cosine)
}

/// [`kepler_side`] as its formulas are written, the reduced phase r, its
/// cosine and β given: B = S(δ)(sin σ − (β/2) sin 2σ cos δ)/D and C the
/// closed form, its numerator over D².
///
/// In turns S(δ) is sinc of the increment u and S′(δ) its sinc′ over π, and
/// (1 − S(2δ))/(2δ/π) = (1 − sinc 2u)/(2u), which cancels as u shrinks, is
/// u·Q(u²)/(4π) below a quarter turn, Q(τ²) = (2πτ − sin 2πτ)/τ³ the
/// polynomial of the Kepler solver's cusp; above, 1 − sinc 2u is far from 0.
/// Every factor is bounded and none cancels, so that B is within
/// u(5.92 + 9.10|β|)/D + 2u absolute and C within
/// u(12.2 + 44.8|β| + 13.0β²)/D² + 6.3u, as `scripts/rounding_bounds.py`
/// computes them from the bounds of sin2pi, cos2pi, sinc and sinc′.
fn written(r: f64, u: f64, beta: f64, cosine: f64) -> (f64, f64) {
    let s0 = sinc(u);
    let d = (-beta * cosine).mul_add(s0, 1.0);
    let average = s0 * (-0.5 * beta * sin2pi(2.0 * r)).mul_add(cos2pi(0.5 * u), sin2pi(r)) / d;
    (average, closed(r, u, beta, cosine, s0) / (d * d))
}

/// The numerator of C's closed form over D², π/2 times its bracket, as
/// [`written`] says.
fn closed(r: f64, u: f64, beta: f64, cosine: f64, s0: f64) -> f64 {
    let s1 = sinc_prime(u);
    // From 2⁵² on, twice the increment is an even integer, where sinc is 0 and
    // sinc′ is 1/(2u): it is not formed, as near binary64's largest number it
    // would leave binary64 (MATH §0.5).
    let (s0_double, s1_double) = if u.abs() < INTEGERS_FROM {
        (sinc(2.0 * u), sinc_prime(2.0 * u))
    } else {
        (0.0, 0.5 / u)
    };
    let cosine_double = cos2pi(2.0 * r);
    let cosine_triple = cos2pi(3.0 * r);
    let half_sine = sin2pi(0.5 * u);
    let lean = if u.abs() < kepler::CUSP_BELOW {
        0.25 * u * kepler::excess_over_cube(u) / PI
    } else {
        0.5 * ((1.0 - s0_double) / u)
    };
    let quadratic = 0.25 * PI * beta * beta * s0 * s0 * half_sine * cosine_triple.mul_add(1.0 / 3.0, cosine);
    cosine.mul_add(
        s1,
        beta.mul_add(lean, (-0.5 * beta * cosine_double).mul_add(s1_double, -quadratic)),
    )
}

/// 2⁻⁵⁰⁰, below which D is taken as 0 near the cusp.
const VANISHING: f64 = f64::from_bits((1023 - 500) << 52);

/// u/4 = 2⁻⁵⁵, which the bound of the rule's truncation is to meet.
const TRUNCATION: f64 = f64::from_bits((1023 - 55) << 52);

/// π/2 taken up by 2⁻⁴⁰, which covers the roundings of the truncation's bound
/// as binary64 computes it.
const FRONT: f64 = core::f64::consts::FRAC_PI_2 * (1.0 + 1.0 / 1_099_511_627_776.0);

/// [`kepler_side`] near the cusp, β in (0, 1] and cos σ ≥ 0, the reduced phase
/// r and its cosine given.
///
/// D = (1 − β) + β(2 sin²(σ/2) + cos σ (1 − S(δ))) and B's factor
/// 1 − β cos σ cos δ = (1 − β) + β(2 sin²(σ/2) + 2 cos σ sin²(δ/2)), sums of
/// terms that are not negative, 1 − β exact for β of at least 1/2, and
/// 1 − S(δ) = 1 − sinc u from the cusp's polynomial below half a turn,
/// (u/2)²Q((u/2)²)/(2π), and as written above it: D within 8.81u and B within
/// 23.1u relatively, so within 23.1u absolute, |B| being at most 1.
///
/// Where D is at least 1/2, C is the closed form of [`written`] over the D
/// above, within u(12.2 + 13.9|β| + 13.0β²)/D² + 30.8u, at most 187u. Below,
/// its terms cancel as the cusp nears, and C is its integral form
///
/// C = −(π/(2δD²)) ∫₋₁¹ f(δy)g(δy) dy,
///
/// f(x) = (1 − β)x + β((x − sin x) + 2 sin²(σ/2) sin x
/// − 2 sin σ sin((δ + x)/2) sin((δ − x)/2)), Φ(σ + x) less Φ's mean over the
/// sample, and g(x) = sin(σ + x)((1 − β) + 2β sin²((σ + x)/2)), sin Θ times
/// dΦ/dΘ, by the n-point Gauss–Legendre rule ([`Rule`]), n the least from 3 to
/// 16 whose bound of the truncation, (π/(2D²))(2^(2n+1)/Kₙ)δ^(2n−1)M₂ₙ, meets
/// u/4, with M₂ₙ = δD(1 + 2^(2n−1)) + 4n(1 + 2^(2n−2)) + 2^(2n) + 3^(2n)/2,
/// which bounds (fg)⁽²ⁿ⁾ as |f| ≤ δD, |f′| ≤ 2, f's higher derivatives are at
/// most 1 and g's j-th at most 1 + 2^(j−1). Each node's f and g are within
/// 11.4u of the sum of f's terms' magnitudes F and 10.4u of |g|, and the
/// rule's sum within 10u of Σwᵢ|fᵢgᵢ|, which Λ = Σwᵢ Fᵢ|gᵢ|/(|u|D²) over the
/// nodes bounds; each node's x lies within 2δu of its place, the node's and
/// τ's roundings, and where |σ + x| passes a quarter turn, so that δ passes
/// π/6, the rounding of σ + x moves g's sine by at most 1.48u, which
/// Λ′ = Σwᵢ δ(Pᵢ²|sᵢ| + Fᵢ(Pᵢ + sᵢ²))/(|u|D²) bounds with (fg)′, s =
/// sin(σ + x) and P = (1 − β) + 2β sin²((σ + x)/2); and the quotient adds
/// 20.7u of |C| ≤ π/2. C is within u(32.8Λ + 4.9Λ′ + 20.7|C|) + u/4, and a
/// search over the region finds Λ at most 2.82 and Λ′ at most 14.5, so that C
/// is within 195u. A still phase, u = 0, gives C = 0; and where D lies below
/// 2⁻⁵⁰⁰, |σ| and δ lie below 2⁻²⁴⁷, and B and C below 2⁻²⁴⁴ in size, which
/// are taken as 0.
fn cusped(r: f64, u: f64, beta: f64, cosine: f64) -> (f64, f64) {
    let rest = 1.0 - beta;
    let half = sin2pi(0.5 * r);
    let swing = 2.0 * (half * half);
    let lag = if u.abs() < 2.0 * kepler::CUSP_BELOW {
        let t = 0.5 * u;
        (t * t) * kepler::excess_over_cube(t) / TAU
    } else {
        1.0 - sinc(u)
    };
    let quarter = sin2pi(0.25 * u);
    let d = beta.mul_add(cosine.mul_add(lag, swing), rest);
    if d < VANISHING {
        return (0.0, 0.0);
    }
    let factor = beta.mul_add((2.0 * cosine).mul_add(quarter * quarter, swing), rest);
    let (s0, sine) = (sinc(u), sin2pi(r));
    let average = (s0 * sine) * (factor / d);
    if u == 0.0 {
        return (average, 0.0);
    }
    let slopes = if d >= 0.5 {
        closed(r, u, beta, cosine, s0) / (d * d)
    } else {
        ruled(r, u, beta, d, swing, sine)
    };
    (average, slopes)
}

/// The rule that takes C near the cusp at δ and D (MATH §10.8): the least of
/// 3 to 16 points whose bound of the truncation,
/// (π/(2D²))(2^(2n+1)/Kₙ)δ^(2n−1)M₂ₙ, Kₙ the rule's constant and
/// M₂ₙ = δD(1 + 2^(2n−1)) + 4n(1 + 2^(2n−2)) + 2^(2n) + 3^(2n)/2 a bound of
/// (fg)^(2n), meets u/4, the bound taken up by 2⁻⁴⁰ for its own rounding;
/// the highest where none does, which the region of [`ruled`] never asks.
fn order(delta: f64, denominator: f64) -> Rule {
    let square = delta * delta;
    let ratio = square / denominator;
    let (mut power, mut two, mut three) = (delta, 64.0_f64, 729.0_f64);
    for rule in Rule::all() {
        let count = whole(rule.order());
        let most = (delta * denominator).mul_add(
            0.5_f64.mul_add(two, 1.0),
            (4.0 * count).mul_add(0.25_f64.mul_add(two, 1.0), two),
        ) + 0.5 * three;
        let bound = FRONT * (2.0 * two) / rule.constant() * most * power * (ratio * ratio);
        if bound <= TRUNCATION {
            return rule;
        }
        power *= square;
        two *= 4.0;
        three *= 9.0;
    }
    Rule::new(quadrature::HIGHEST).unwrap_or(Rule::THREE)
}

/// C by the rule near the cusp, as [`cusped`] says, D below 1/2 and β above
/// 1/2, so that |u| is below 0.61 and δ²/D at most 29.2.
fn ruled(r: f64, u: f64, beta: f64, denominator: f64, swing: f64, sine: f64) -> f64 {
    let rest = 1.0 - beta;
    let chosen = order(PI * u.abs(), denominator);
    let nodes = chosen.nodes();
    let mut values = [0.0_f64; quadrature::HIGHEST];
    for (value, &node) in values.iter_mut().zip(nodes) {
        let tau = u * (node - 0.5);
        let gap = if tau.abs() < kepler::CUSP_BELOW {
            (tau * tau * tau) * kepler::excess_over_cube(tau)
        } else {
            TAU.mul_add(tau, -sin2pi(tau))
        };
        let sweep = (2.0 * sine) * (sin2pi(0.5 * u * node) * sin2pi(0.5 * u * (1.0 - node)));
        let bend = swing.mul_add(sin2pi(tau), gap) - sweep;
        let f = rest.mul_add(TAU * tau, beta * bend);
        let at = r + tau;
        let lift = sin2pi(0.5 * at);
        let g = sin2pi(at) * beta.mul_add(2.0 * (lift * lift), rest);
        *value = f * g;
    }
    // Σwᵢfᵢgᵢ is at most δD(1 + β) ≤ 2π|u|D in size, so that its quotient by
    // u is formed first, and D² is at least 2⁻¹⁰⁰⁰: neither leaves binary64,
    // where u·D² could fall to 0 at a subnormal u.
    -(chosen.sum(&values[..nodes.len()]) / u) / (denominator * denominator)
}

/// A count of at most 16 as a binary64.
fn whole(count: usize) -> f64 {
    f64::from(u8::try_from(count).unwrap_or(u8::MAX))
}

#[cfg(test)]
mod tests {
    use super::{first_order, kepler_side, order, part, triangular};
    use crate::sin2pi;

    #[test]
    fn a_still_phase_gives_its_sine() {
        for x in [0.0, 0.1, 0.25, -0.3, 0.5, 0.75, 12.375, -1.0e6 - 0.125] {
            let sine = sin2pi(x);
            assert_eq!(first_order(x, 0.0), sine, "first_order({x}, 0)");
            assert_eq!(triangular(x, 0.0, 0.0), sine, "triangular({x}, 0, 0)");
        }
    }

    /// The bound of the truncation of MATH §10.8 at n points, δ and D, its
    /// powers and factorials formed anew: Kₙ = (2n + 1)((2n)!)³/(n!)⁴.
    fn truncation(n: i32, delta: f64, d: f64) -> f64 {
        let factorial = |k: i32| (1..=k).map(f64::from).product::<f64>();
        let constant = f64::from(2 * n + 1) * factorial(2 * n).powi(3) / factorial(n).powi(4);
        let most = delta * d * (1.0 + 2.0_f64.powi(2 * n - 1))
            + f64::from(4 * n) * (1.0 + 2.0_f64.powi(2 * n - 2))
            + 2.0_f64.powi(2 * n)
            + 3.0_f64.powi(2 * n) / 2.0;
        core::f64::consts::FRAC_PI_2 * (1.0 + 2.0_f64.powi(-40)) * 2.0_f64.powi(2 * n + 1) / constant
            * most
            * delta.powi(2 * n - 1)
            / (d * d)
    }

    #[test]
    fn the_cusp_s_rule_is_the_least_whose_truncation_meets_u_over_4() {
        // Over the region of the rule, δ up to 1.92 and D from δ²/29.2 to 1/2,
        // the rule that the side takes against the least n whose bound, formed
        // anew, meets u/4, and some n meeting it everywhere; a bound within
        // 10⁻⁹ of u/4, which the two ways of forming it may round to either
        // side of, is passed over.
        let target = 2.0_f64.powi(-55);
        let (mut checked, mut orders) = (0, [0_u32; 17]);
        for i in 0..=480 {
            let delta = 1.92 * (1.0e-9_f64 / 1.92).powf(f64::from(i) / 480.0);
            let least = delta * delta / 29.2;
            for j in 0..=48 {
                let d = least * (0.5 / least).powf(f64::from(j) / 48.0);
                if d >= 0.5 {
                    continue;
                }
                let bounds: Vec<f64> = (3..=16).map(|n| truncation(n, delta, d)).collect();
                if bounds.iter().any(|bound| (bound / target - 1.0).abs() < 1.0e-9) {
                    continue;
                }
                let expected = bounds.iter().position(|&bound| bound <= target).map(|k| k + 3);
                assert_eq!(
                    expected,
                    Some(order(delta, d).order()),
                    "at δ {delta:e}, D {d:e}: bounds {bounds:?}"
                );
                orders[order(delta, d).order()] += 1;
                checked += 1;
            }
        }
        println!("{checked} points of the region, each order taken at {orders:?}");
        assert!(checked > 20_000, "{checked} checked");
        assert!(orders[3] > 0 && orders[16] == 0, "{orders:?}");
    }

    #[test]
    fn non_finite_inputs_give_nan() {
        assert!(first_order(f64::NAN, 0.1).is_nan() && first_order(f64::INFINITY, 0.1).is_nan());
        assert!(triangular(0.1, f64::NAN, 0.1).is_nan() && triangular(f64::INFINITY, 0.1, 0.1).is_nan());
    }

    /// `SplitMix64`'s next output (MATH §6.3).
    fn next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (*state ^ (*state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A finite binary64 of either sign, its bits drawn evenly, or one of the
    /// extremes.
    fn finite(state: &mut u64) -> f64 {
        let bits = next(state);
        match bits % 8 {
            0 => f64::MAX,
            1 => -f64::MAX,
            _ => f64::from_bits(((bits >> 1) % 0x7ff0_0000_0000_0000) | ((bits & 1) << 63)),
        }
    }

    #[test]
    fn every_finite_input_gives_a_finite_output() {
        let mut state = 0x6164_6161_2066_696e;
        for _ in 0..200_000 {
            let (x, delta, previous) = (finite(&mut state), finite(&mut state), finite(&mut state));
            let y = first_order(x, delta);
            assert!(y.is_finite(), "first_order({x:e}, {delta:e}) = {y}");
            let y = triangular(x, delta, previous);
            assert!(y.is_finite(), "triangular({x:e}, {delta:e}, {previous:e}) = {y}");
            // A part's length, weight and slope at most 1 in size.
            let unit = |bits: u64| f64::from(u32::try_from(bits >> 40).expect("24 bits")) / 8_388_608.0 - 1.0;
            let (length, weight, slope) = (
                unit(next(&mut state)).abs(),
                unit(next(&mut state)),
                unit(next(&mut state)),
            );
            let y = part(x, delta, length, weight, slope);
            assert!(
                y.is_finite(),
                "part({x:e}, {delta:e}, {length}, {weight}, {slope}) = {y}"
            );
            // A feedback stage's side, β below 1 in size.
            let beta = unit(next(&mut state)) * 0.999_999;
            let (average, slope) = kepler_side(x, delta, beta);
            assert!(
                average.is_finite() && slope.is_finite(),
                "kepler_side({x:e}, {delta:e}, {beta}) = ({average}, {slope})"
            );
        }
    }
}

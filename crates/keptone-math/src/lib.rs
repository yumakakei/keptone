// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone's reference functions, scalar and in binary64.
//!
//! The numerical methods that docs/MATH.md specifies, each a function in plain
//! Rust that the engine, the editor and the tests share: those of milestones M1
//! and M3 (docs/DESIGN.md §16). The elementary functions of MATH §12, which the
//! engine and the tools take in place of the system's libm:
//!
//! - [`sin2pi`] and [`cos2pi`], the sine and cosine of a phase in turns, within
//!   1 ulp of the correctly rounded result, and [`sin_cos2pi`], both from one
//!   reduction;
//! - [`sinc`], within 2 ulp, and its derivative [`sinc_prime`], within 2 ulp
//!   where |u| < 1/2 and within an absolute 9 · 2⁻⁵³ elsewhere;
//! - [`exp2`], the exponential of base 2, and [`exp2m1`], 2^z − 1 without the
//!   cancellation near 0, each within 1 ulp;
//! - [`log2`], the logarithm of base 2, and [`log2p1`], log₂(1 + x) without the
//!   rounding of 1 + x, each within 1 ulp;
//!
//! the closed forms of antiderivative antialiasing of MATH §10, in [`adaa`]:
//! [`adaa::first_order`], within 9 · 2⁻⁵³ absolute, and the triangular
//! kernel, [`adaa::triangular`], within 13.3 · 2⁻⁵³ absolute; and the
//! feedback operator of MATH §9: the solver of Kepler's equation,
//! [`kepler::solve`], whose residual is within 4u max(1, |Φ|), and
//! the coefficients of its Fourier series, the Kapteyn series, by a DFT and in
//! tables of Chebyshev series in β, with the bounds of their tail, and the
//! series' sum by Reinsch's modification of Clenshaw's recurrence, in
//! [`kapteyn`]; the error-free transformations that these are built on and
//! that the engine shares, in [`eft`]; and the n-point Gauss–Legendre rules on
//! which the engine integrates the phase and the envelopes' progress where the
//! pitch moves smoothly (MATH §2.5, §4.7), for n from 3 to 16, in
//! [`quadrature`]; the discrete Fourier transform of the alias metric's
//! spectra, and the first bins of a transform of any length, with a bound of
//! their error, for the spectra across rates (MATH §12.6, §12.7, §16), in
//! [`fft`]; and the nome, the order, the coefficients, the delay and the
//! response of the decimators' elliptic halfbands and their cascade, with the
//! bounds of the cascade's response and of its slope (MATH §11.2), in
//! [`halfband`], and the taps, the stopband's bound, the design and the
//! response of their Kaiser-windowed halfbands and their cascade, with the same
//! bounds and one of its response's size, in [`kaiser`]; and the
//! equaliser of the kernels' droop (MATH §10.7), its target, the function it
//! fits, its coefficients and the check that attests them, its taps with the
//! bounds of their rounding and of those left out, its design and its response,
//! and the rule by which `auto` takes it, in [`droop`]; the band-limited
//! residuals of a discontinuity, alone and under Hann's window at every sample
//! within a reach of it (MATH §10.10, §12.8), in [`bandlimited`]; the sine, the
//! exponential and the solver of Kepler's equation at many values at once, within the
//! bounds of the functions of one value (§12), in [`lanes`]; and the
//! lesser and the greater of two numbers with −0 below +0, which every crate
//! takes in place of `f64::min` and `f64::max`, in [`MinMax`]. And the memory that
//! its tables and designs take, and the voices of the engine, within what a preparation
//! may have, in [`room`].
//!
//! These are the portable forms, which every vector form in `keptone-kernels`
//! must agree with to within its accuracy contract (MATH §0.2). They use
//! `f64::mul_add` where a fused operation is the more accurate, and fixed orders
//! of summation, and they never change the floating-point environment. Their
//! polynomials were designed by Sollya with binary64 coefficients and their
//! approximation errors certified ([`coefficients`] says by how much), so that
//! what remains of each contract is the rounding of the evaluation, which each
//! function's documentation bounds to first order in u = 2⁻⁵³ (Horner's scheme
//! with fused steps as in \[HIGHAM\] §5.1), with the constants that
//! `scripts/rounding_bounds.py` computes from the coefficients. The tests
//! compare them with CORE-MATH's correctly rounded functions and with references
//! computed by mpmath.
#![forbid(unsafe_code)]

pub mod adaa;
pub mod bandlimited;
pub mod coefficients;
mod cosines;
pub mod droop;
pub mod eft;
mod exponential;
pub mod fft;
mod gauss_legendre;
pub mod halfband;
pub mod kaiser;
pub mod kapteyn;
pub mod kepler;
pub mod lanes;
mod logarithm;
pub mod minmax;
mod products;
pub mod quadrature;
pub mod room;
mod sinc;
mod trig;

pub use exponential::{exp2, exp2m1};
pub use logarithm::{log2, log2p1};
pub use minmax::MinMax;
pub use sinc::{sinc, sinc_prime};
pub use trig::{cos2pi, sin_cos2pi, sin2pi};

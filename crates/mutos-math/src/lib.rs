// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The elementary functions of MUTOS (docs/ALGORITHMS.md §2.9), the lowest layer of its computing: every plan and every
//! signal goes through them.
//!
//! **For signals**, the functions at the crate's root, of one number, which are inlined where they are called, and those
//! of [`slices`], of many at once. Each errs by at most a little more than half a unit in the last place of the exact
//! value, the least that a rounding can:
//!
//! | Function | Value | Error at most, in units in the last place |
//! | --- | --- | --- |
//! | [`sin2pi`], [`cos2pi`], [`sin_cos_2pi`] | sin 2πx, cos 2πx, and both | 0.503 |
//! | [`tanpi`] | tan πx | 0.506 |
//! | [`exp2`] | 2ˣ | 0.505 |
//! | [`exp`] | eˣ | 0.506 |
//! | [`db_to_gain`] | 10^(x/20) | 0.507 |
//! | [`exp2m1`] | 2ˣ − 1 | 0.504 |
//! | [`log2`] | log₂ x | 0.504 |
//! | [`gain_to_db`] | 20 log₁₀ x | 0.506 |
//! | [`log2p1`] | log₂(1 + x) | 0.507 |
//! | [`tanh`] | tanh x | 0.504 |
//! | [`ln_cosh`] | ln cosh x | 0.504 |
//!
//! `scripts/math_bounds.py` derives these from what each function's formula leaves out and from its roundings, and the
//! tests hold every form to them.
//! The exponentials keep theirs below the normal numbers too, where the unit is 2⁻¹⁰⁷⁴. Where the result of another is
//! below 2⁻⁹⁰⁰ in size, as only arguments of about that size give it, it errs by up to 2 units, or by 4·2⁻¹⁰⁷⁴. NaN gives
//! NaN. The sign of a result of 0 is not promised.
//!
//! **For plans**, those of [`elementary`], in double-double, for what is computed once and chained.
//!
//! [`eft`] and [`dd`] are the error-free transformations and the double-double arithmetic on which the plans, exact sums
//! and the references of the tests rest. libm takes no part in any of these: its errors differ from one system to the
//! next, and its accuracy is not specified.
//!
//! [`level`] tells the levels of instruction set that kernels are written for, here and in the crates above.
//!
//! There is no dependency: the crate's folder alone builds anywhere. Unsafe code is denied but where the processor is asked
//! what it is, and where the kernels are and are called.
#![deny(unsafe_code)]

#[expect(unsafe_code, reason = "kernels in assembly and their calls")]
mod arch;
pub mod dd;
pub mod eft;
pub mod elementary;
mod exponential;
mod hyperbolic;
pub mod level;
mod logarithm;
mod numbers;
mod parts;
pub mod slices;
mod tables;
mod turns;

pub use exponential::{db_to_gain, exp, exp2, exp2m1};
pub use hyperbolic::{ln_cosh, tanh};
pub use logarithm::{gain_to_db, log2, log2p1};
use parts::{SHIFT, SHIFT_STEPS, SHIFT_TURNS, by_pairs, fused_sum, horner, quotient, row};
pub use turns::{cos2pi, sin_cos_2pi, sin2pi, tanpi};

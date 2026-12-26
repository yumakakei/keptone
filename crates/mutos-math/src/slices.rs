// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The functions of signals of many numbers at once, in place: each is the function of the same name at the crate's
//! root for every number of a slice, within the same bounds.
//!
//! Each takes a level of instruction set, which is chosen once, off the audio thread ([`Level::best`]). Where the level has
//! kernels, these take the slice in batches; the portable forms are loops that the compiler takes in vectors where it finds
//! that these pay.
//!
//! The slices may have any length, and none is too short. No function allocates, waits or calls the system, so that the
//! audio thread may call them.

use crate::arch::Kernels;
use crate::exponential::{
    db_to_gain_is_near, db_to_gain_near, exp_is_near, exp_near, exp2_is_near, exp2_near, exp2m1_is_near, exp2m1_near,
};
use crate::hyperbolic::{ln_cosh_of_each, tanh_of_each};
use crate::level::Level;
use crate::logarithm::{gain_to_db_near, is_normal, log2_near, log2p1_is_near, log2p1_near};
use crate::turns::{cos2pi_near, sin_cos_2pi_near, sin2pi_near, tangent, tangent_parts, within_a_turn};

/// How many numbers most of the portable forms look at before the function's own loop over them, and the room for what tan
/// πx keeps of them.
const PASS: usize = 64;

/// Each value by `near`, the function without the arguments at its ends, in passes; a pass that has one of these, by the
/// function for all.
#[inline]
fn each(values: &mut [f64], is_near: impl Fn(f64) -> bool, near: impl Fn(f64) -> f64, every: impl Fn(f64) -> f64) {
    for pass in values.chunks_mut(PASS) {
        if pass.iter().fold(true, |all, &x| all & is_near(x)) {
            for value in pass {
                *value = near(*value);
            }
        } else {
            for value in pass {
                *value = every(*value);
            }
        }
    }
}

/// A function of a slice: by the kernel of its name, or in its portable form.
macro_rules! of_a_slice {
    ($($name:ident: |$values:ident| $portable:expr;)+) => {$(
        #[doc = concat!("[`crate::", stringify!($name), "`] of each value.")]
        pub fn $name(level: Level, $values: &mut [f64]) {
            if let Some(kernels) = Kernels::of(level, $values.len()) {
                kernels.run(|kernels| kernels.$name, $values, crate::$name);
            } else {
                $portable;
            }
        }
    )+};
}

of_a_slice! {
    exp2: |values| each(values, exp2_is_near, exp2_near, crate::exp2);
    exp: |values| each(values, exp_is_near, exp_near, crate::exp);
    exp2m1: |values| each(values, exp2m1_is_near, exp2m1_near, crate::exp2m1);
    db_to_gain: |values| each(values, db_to_gain_is_near, db_to_gain_near, crate::db_to_gain);
    log2: |values| each(values, is_normal, log2_near, crate::log2);
    log2p1: |values| each(values, log2p1_is_near, log2p1_near, crate::log2p1);
    gain_to_db: |values| each(values, is_normal, gain_to_db_near, crate::gain_to_db);
    sin2pi: |values| of_each(values, |x| sin2pi_near(within_a_turn(x)));
    cos2pi: |values| of_each(values, |x| cos2pi_near(within_a_turn(x)));
    tanpi: |values| tangents(values);
    tanh: |values| tanh_of_each(values);
    ln_cosh: |values| ln_cosh_of_each(values);
}

/// A function of each value.
#[inline]
fn of_each(values: &mut [f64], function: impl Fn(f64) -> f64) {
    for value in values {
        *value = function(*value);
    }
}

/// tan πx, in two loops, the first of which looks into the table and the second divides: the compiler may find one that does
/// both too dear in vectors.
fn tangents(values: &mut [f64]) {
    let [mut n, mut n_lo, mut d, mut d_lo] = [[0.0; PASS]; 4];
    for pass in values.chunks_mut(PASS) {
        let numerators = n.iter_mut().zip(&mut n_lo);
        let denominators = d.iter_mut().zip(&mut d_lo);
        for ((&mut value, n), d) in pass.iter_mut().zip(numerators).zip(denominators) {
            [(*n.0, *n.1), (*d.0, *d.1)] = tangent_parts(within_a_turn(value));
        }
        let numerators = n.iter().zip(&n_lo);
        let denominators = d.iter().zip(&d_lo);
        for ((value, n), d) in pass.iter_mut().zip(numerators).zip(denominators) {
            *value = tangent((*n.0, *n.1), (*d.0, *d.1));
        }
    }
}

/// [`crate::sin_cos_2pi`] of each of the phases, in turns: the sines and the cosines, in their order.
///
/// # Panics
///
/// If there are not as many sines and cosines as phases.
pub fn sin_cos_2pi(level: Level, turns: &[f64], sines: &mut [f64], cosines: &mut [f64]) {
    assert!(
        sines.len() == turns.len() && cosines.len() == turns.len(),
        "as many sines and cosines as phases"
    );
    if let Some(kernels) = Kernels::of(level, turns.len()) {
        kernels.both(turns, sines, cosines);
        return;
    }
    for ((&x, sine), cosine) in turns.iter().zip(sines).zip(cosines) {
        (*sine, *cosine) = sin_cos_2pi_near(within_a_turn(x));
    }
}

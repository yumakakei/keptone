// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The feedback's strength κ (docs/MATH.md §9.1) against its law, 2^(FB − 8) at whole steps
//! from 1 on and linear between them and below 1, which binary64 gives with one rounding.
//! What a loop gives is asked of `tests/stretches.rs`.

use keptone_engine::feedback::kappa;
use keptone_math::exp2;

#[test]
fn the_feedback_s_strength_is_its_law() {
    assert_eq!(kappa(0.0), 0.0);
    for step in -1000_i32..1000 {
        for part in 0..32 {
            let within = f64::from(part) / 32.0;
            let feedback = f64::from(step) + within;
            // From 1 on (1 + f)·2^(n − 8), f of the way from step n to the next, and FB/128
            // below: each a binary64.
            let expected = if step >= 1 {
                (1.0 + within) * exp2(f64::from(step - 8))
            } else {
                feedback / 128.0
            };
            assert_eq!(kappa(feedback), expected, "{feedback}");
        }
    }
    // Between two of those, one rounding of each of a sum and a product.
    for feedback in [1e-300_f64, 0.1, 1.7, 3.3, 6.99, 11.1, -0.3, -1e10] {
        let step = feedback.floor();
        let expected = if step >= 1.0 {
            (1.0 + (feedback - step)) * exp2(step - 8.0)
        } else {
            feedback / 128.0
        };
        assert!(
            (kappa(feedback) - expected).abs() <= f64::EPSILON * expected.abs(),
            "{feedback}"
        );
    }
    // Far beyond the scale binary64's largest finite number.
    assert_eq!(kappa(2000.0), f64::MAX);
    assert_eq!(kappa(f64::MAX), f64::MAX);
}

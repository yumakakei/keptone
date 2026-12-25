// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! sinc against references that mpmath computed well past binary64
//! (`tests/data/sinc.txt`, written by `scripts/sinc_references.py`), within 2 ulp of
//! the correctly rounded result (docs/MATH.md §12.2, §16).
//!
//! Each reference is the correctly rounded result, so that an error in ulp is
//! measured as `oracle.rs` measures it against CORE-MATH. Where the function is
//! exactly 0, at the integers, the result must be +0, as it documents.

mod common;

use common::ulp_error;
use keptone_math::sinc;

/// One line of the references: u and sinc u.
struct Reference {
    u: f64,
    sinc: f64,
}

fn references() -> Vec<Reference> {
    let text = include_str!("data/sinc.txt");
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let words: Vec<f64> = line.split(' ').map(number).collect();
            Reference {
                u: words[0],
                sinc: words[1],
            }
        })
        .collect()
}

/// The largest error found, and the input it was found at.
#[derive(Debug, Default)]
struct Worst {
    error: f64,
    input: f64,
}

impl Worst {
    fn take(&mut self, error: f64, input: f64) {
        if error > self.error {
            *self = Self { error, input };
        }
    }
}

#[test]
fn sinc_within_2_ulp() {
    let references = references();
    let mut worst = Worst::default();
    for reference in &references {
        let y = sinc(reference.u);
        if reference.sinc == 0.0 {
            assert_eq!(y.to_bits(), 0, "sinc({:e}) = {y:e}, not +0", reference.u);
        } else {
            worst.take(ulp_error(y, reference.sinc), reference.u);
        }
    }
    println!(
        "sinc: worst {:.4} ulp at {:e}, over {} references",
        worst.error,
        worst.input,
        references.len()
    );
    assert!(worst.error <= 2.0, "sinc: {worst:?}");
}

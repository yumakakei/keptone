// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The band-limited residuals against mpmath (docs/MATH.md §10.10, §12.8,
//! §16): the residuals of `tests/data/bandlimited.txt`, which
//! `scripts/bandlimited_references.py` computes at 60 digits, from the least
//! subnormal to the largest binary64 and on either side of 16, where their
//! method changes, within the bounds that `bandlimited::residuals` documents;
//! their parity, the value at the discontinuity and what is not finite; and the
//! residuals under Hann's window, for reaches from 1 to 1000 and offsets on and
//! off [0, 1), within those bounds and the window's, against the script's and
//! against the residuals taken entry by entry, and the slices that hold no
//! entry or one left over.

use std::collections::BTreeMap;
use std::f64::consts::{LN_2, PI};

use keptone_math::bandlimited::{corrections, residuals};
use keptone_math::{MinMax, cos2pi, log2p1};

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// 2⁻¹⁰⁷², the room that the far forms leave below binary64's normal numbers.
const FLOOR: f64 = f64::from_bits(1 << 2);

fn bits(word: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"))
}

/// The bound of each residual at y = |x| that `residuals` documents, raised by
/// 2⁻⁴⁰ of itself for the test's own roundings.
fn bounds(y: f64) -> [f64; 3] {
    let raised = 1.0 + f64::from_bits((1023 - 40) << 52);
    let out = if y < 16.0 {
        let epsilon = 6.4_f64.mul_add(LN_2 * log2p1(y), 21.7) * U;
        [
            epsilon + 0.63 * U,
            y.mul_add(epsilon + 0.63 * U, 0.39 * U),
            (0.5 * y * y).mul_add(epsilon + 1.13 * U, 0.2_f64.mul_add(y, 0.08) * U),
        ]
    } else {
        let w = 1.0 / (PI * y);
        [
            9.9 * U * w / PI + FLOOR,
            9.9 * U * w / (PI * PI) + FLOOR,
            18.3 * U * w / (2.0 * PI * PI * PI) + FLOOR,
        ]
    };
    out.map(|bound| bound * raised)
}

/// A reference: x and each residual as a double-double.
type Residual = (f64, [(f64, f64); 3]);

fn references() -> Vec<Residual> {
    include_str!("data/bandlimited.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "residual")
        .map(|words| {
            (
                bits(words[1]),
                [
                    (bits(words[2]), bits(words[3])),
                    (bits(words[4]), bits(words[5])),
                    (bits(words[6]), bits(words[7])),
                ],
            )
        })
        .collect()
}

/// A correction's references: each entry's j, x and windowed residuals.
type Entries = Vec<(usize, f64, [(f64, f64); 3])>;

/// The corrections' references, by R and φ's bits.
fn corrections_references() -> BTreeMap<(usize, u64), Entries> {
    let mut out: BTreeMap<(usize, u64), Entries> = BTreeMap::new();
    for words in include_str!("data/bandlimited.txt")
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>())
        .filter(|words| words[0] == "correction")
    {
        let reach: usize = words[1].parse().expect("R");
        let j: usize = words[2].parse().expect("j");
        let phi = bits(words[3]);
        out.entry((reach, phi.to_bits())).or_default().push((
            j,
            bits(words[4]),
            [
                (bits(words[5]), bits(words[6])),
                (bits(words[7]), bits(words[8])),
                (bits(words[9]), bits(words[10])),
            ],
        ));
    }
    out
}

#[test]
fn residuals_within_their_bounds() {
    let mut worst = [[0.0_f64; 3]; 2];
    let mut count = 0;
    for (x, expected) in references() {
        let got = residuals(x);
        let limits = bounds(x.abs());
        for m in 0..3 {
            let (high, low) = expected[m];
            let error = ((got[m] - high) - low).abs();
            assert!(
                error <= limits[m],
                "x = {x:e}: E{m} = {:e} errs by {error:e}, beyond {:e}",
                got[m],
                limits[m]
            );
            let region = usize::from(x.abs() >= 16.0);
            worst[region][m] = worst[region][m].at_least(error / limits[m]);
        }
        count += 1;
    }
    assert!(count > 1000, "{count} references");
    println!(
        "{count} residuals; worst of the bounds below 16 {:?}, from 16 on {:?}",
        worst[0], worst[1]
    );
}

#[test]
fn the_residuals_are_odd_even_and_odd() {
    for (x, _) in references() {
        let (right, left) = (residuals(x.abs()), residuals(-x.abs()));
        // At 0 both are the residuals after the discontinuity.
        let expected = if x == 0.0 {
            right
        } else {
            [-right[0], right[1], -right[2]]
        };
        let limits = bounds(x.abs());
        for m in 0..3 {
            let apart = (left[m] - expected[m]).abs();
            assert!(apart <= 2.0 * limits[m], "x = {x:e}: E{m}");
        }
    }
}

#[test]
fn the_sample_at_the_discontinuity_takes_the_value_after_it() {
    let after = [-0.5, 1.0 / (PI * PI), 0.0];
    for x in [0.0, -0.0] {
        let given = residuals(x).into_iter().zip(after);
        assert!(
            given.map(|(a, b)| (a - b).abs()).all(|apart| apart <= f64::EPSILON),
            "x = {x:e}"
        );
    }
}

#[test]
fn what_is_not_finite_gives_nan_or_nothing() {
    assert!(residuals(f64::NAN).iter().all(|value| value.is_nan()));
    for x in [f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            residuals(x).map(f64::to_bits),
            [0.0_f64; 3].map(f64::to_bits),
            "x = {x:e}"
        );
    }
}

/// The room of an entry beside its residual's bound: the window's 5.83u of
/// |Eₘ(x)|, which the entry's own residual bounds with its bound.
fn entry_bounds(x: f64) -> [f64; 3] {
    let (limits, values) = (bounds(x.abs()), residuals(x));
    let mut out = [0.0; 3];
    for m in 0..3 {
        out[m] = 5.83_f64.mul_add(U * (values[m].abs() + limits[m]), limits[m]);
    }
    out
}

#[test]
fn corrections_within_their_bounds() {
    let mut worst = 0.0_f64;
    let mut count = 0;
    for ((reach, phi), expected) in corrections_references() {
        let phi = f64::from_bits(phi);
        let mut out = vec![[f64::NAN; 3]; 2 * reach];
        corrections(phi, &mut out);
        for (j, x, values) in expected {
            let limits = entry_bounds(x);
            for m in 0..3 {
                let (high, low) = values[m];
                let error = ((out[j][m] - high) - low).abs();
                assert!(
                    error <= limits[m],
                    "R = {reach}, φ = {phi:e}, j = {j}, x = {x:e}: {m} = {:e} errs by {error:e}, beyond {:e}",
                    out[j][m],
                    limits[m]
                );
                worst = worst.at_least(error / limits[m]);
            }
            count += 1;
        }
    }
    assert!(count > 2000, "{count} entries");
    println!("{count} entries, worst {worst:.3} of their bounds");
}

/// The distance of entry j, as `corrections` forms it.
fn distance(reach: usize, phi: f64, j: usize) -> f64 {
    let size = f64::from(u32::try_from(reach).expect("a small reach"));
    let place = f64::from(u32::try_from(j).expect("a small entry"));
    if (0.0..1.0).contains(&phi) {
        if j < reach {
            -(phi + (size - 1.0 - place))
        } else {
            (1.0 - phi) + (place - size)
        }
    } else {
        (place + 1.0 - size) - phi
    }
}

#[test]
fn a_walk_takes_what_each_entry_apart_takes() {
    let mut state = 0x7761_6C6B_u64;
    let mut worst = 0.0_f64;
    for reach in [1, 2, 4, 5, 7, 15, 16, 31, 64, 100] {
        for draw in 0..12 {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            let phi = match draw {
                0 => 0.0,
                1 => 1.0 - U,
                _ => f64::from_bits(0x3FF0_0000_0000_0000 | ((z ^ (z >> 31)) >> 12)) - 1.0,
            };
            let mut out = vec![[0.0; 3]; 2 * reach];
            corrections(phi, &mut out);
            let size = f64::from(u32::try_from(reach).expect("a small reach"));
            for (j, entry) in out.iter().enumerate() {
                let x = distance(reach, phi, j);
                let c = cos2pi(0.25 * (x / size));
                let window = if (x / size).abs() < 1.0 { c * c } else { 0.0 };
                let apart = residuals(x).map(|value| window * value);
                let limits = entry_bounds(x);
                for m in 0..3 {
                    let difference = (entry[m] - apart[m]).abs();
                    assert!(
                        difference <= 2.0 * limits[m],
                        "R = {reach}, φ = {phi:e}, j = {j}: {m} {:e} against {:e}",
                        entry[m],
                        apart[m]
                    );
                    worst = worst.at_least(difference / (2.0 * limits[m]));
                }
            }
        }
    }
    println!("worst {worst:.3} of twice the bounds");
}

#[test]
fn an_offset_of_minus_zero_is_one_of_zero() {
    for reach in [1, 3, 16, 20] {
        let (mut plus, mut minus) = (vec![[0.0; 3]; 2 * reach], vec![[0.0; 3]; 2 * reach]);
        corrections(0.0, &mut plus);
        corrections(-0.0, &mut minus);
        for (a, b) in plus.iter().flatten().zip(minus.iter().flatten()) {
            assert!((a - b).abs() <= 1e-14, "R = {reach}");
        }
    }
}

#[test]
fn slices_that_hold_no_entry_or_one_left_over() {
    let mut none: [[f64; 3]; 0] = [];
    corrections(0.5, &mut none);
    let mut one = [[f64::NAN; 3]; 1];
    corrections(0.5, &mut one);
    assert_eq!(one[0].map(f64::to_bits), [0.0_f64; 3].map(f64::to_bits));
    let (mut odd, mut even) = ([[f64::NAN; 3]; 7], [[f64::NAN; 3]; 6]);
    corrections(0.375, &mut odd);
    corrections(0.375, &mut even);
    assert_eq!(odd[6].map(f64::to_bits), [0.0_f64; 3].map(f64::to_bits));
    for (a, b) in odd.iter().flatten().zip(even.iter().flatten()) {
        assert!((a - b).abs() <= 1e-14);
    }
}

#[test]
fn offsets_that_are_not_finite() {
    let mut out = [[0.0; 3]; 8];
    corrections(f64::NAN, &mut out);
    assert!(out.iter().flatten().all(|value| value.is_nan()));
    for phi in [f64::INFINITY, f64::NEG_INFINITY] {
        corrections(phi, &mut out);
        assert!(out.iter().flatten().all(|&value| value == 0.0), "φ = {phi:e}");
    }
}

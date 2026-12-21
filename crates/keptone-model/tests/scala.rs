// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A Scala scale's ratios, of integers of any length, against the references
//! that `scripts/scala_references.py` writes into `tests/data/scala.txt` with
//! Python's integers and checks in fractions: each ratio rounded once to
//! binary64, to nearest and to even at a tie, and refused where it rounds to 0
//! or lies beyond binary64's largest finite number (docs/DESIGN.md §11.4).

use keptone_model::scala::{self, Error, Pitch};

/// The ratios, each with its binary64's bits or "refused", a line each after
/// the comments.
const REFERENCES: &str = include_str!("data/scala.txt");

/// The number of ratios the script writes: 45 designed and 1000 drawn.
const RATIOS: usize = 1045;

#[test]
fn ratios_are_rounded_once() {
    let mut ratios = 0;
    for line in REFERENCES.lines().filter(|line| !line.starts_with('#')) {
        let [numerator, denominator, expected] = line.split(' ').collect::<Vec<_>>()[..] else {
            panic!("a line of three fields: {line}");
        };
        let file = format!("ratios of any length\n1\n{numerator}/{denominator}\n");
        let read = scala::parse_scl(file.as_bytes());
        if expected == "refused" {
            let refused = Error {
                line: 3,
                message: "a ratio outside binary64's range",
            };
            assert_eq!(read, Err(refused), "{numerator}/{denominator}");
        } else {
            let bits = u64::from_str_radix(expected, 16).expect("16 hexadecimal digits");
            let pitches = read.expect("a scale").pitches;
            assert!(
                matches!(pitches[..], [Pitch::Ratio(ratio)] if ratio.get().to_bits() == bits),
                "{numerator}/{denominator}: {pitches:?}, where the ratio rounds to {:e}",
                f64::from_bits(bits)
            );
        }
        ratios += 1;
    }
    assert_eq!(ratios, RATIOS);
}

#[test]
fn digits_of_0_before_a_part_change_nothing() {
    for (written, ratio) in [("0003/0002", 1.5_f64), ("00000000000000000000000081/64", 81.0 / 64.0)] {
        let file = format!("leading zeros\n1\n{written}\n");
        let pitches = scala::parse_scl(file.as_bytes()).expect("a scale").pitches;
        assert!(matches!(pitches[..], [Pitch::Ratio(read)] if read.get().to_bits() == ratio.to_bits()));
    }
    let zeros = format!("a part of 0\n1\n{}/1\n", "0".repeat(1000));
    let refused = Error {
        line: 3,
        message: "a ratio with a part of 0",
    };
    assert_eq!(scala::parse_scl(zeros.as_bytes()), Err(refused));
}

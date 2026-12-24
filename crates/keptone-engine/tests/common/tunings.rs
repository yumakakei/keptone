// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Tunings of drawn files (docs/MATH.md §2.1).

use super::Random;
use keptone_engine::tuning::Tuning;
use keptone_model::scala::{Mapping, Scale, parse_kbm, parse_scl};

/// A scale of the pitches that its file writes.
pub fn scale(pitches: &[&str]) -> Scale {
    let text = format!("a scale\n{}\n{}\n", pitches.len(), pitches.join("\n"));
    parse_scl(text.as_bytes()).expect("a scale")
}

/// A mapping of the values that its file writes.
pub fn mapping(values: &str) -> Mapping {
    parse_kbm(values.replace(' ', "\n").as_bytes()).expect("a mapping")
}

/// A scale of so many equal steps of some cents each, key 69 at 440 Hz: twelve of 100 are
/// 12-TET as a scale's file has it, whose keys the engine takes as it takes any other scale's.
pub fn equal_steps(count: u32, cents: u32) -> Tuning {
    let steps: Vec<String> = (1..=count).map(|step| format!("{}.0", cents * step)).collect();
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    Tuning::scala(Some(&scale(&steps)), None, 440.0)
}

/// A scale of twelve steps an octave near 12-TET's, each pitch up to 90 cents off its own, so
/// that a key is up to some three twelfths of an octave wide and one in a few falls.
pub fn uneven_steps(random: &mut Random) -> Tuning {
    let steps: Vec<String> = (1..=12)
        .map(|step| {
            let off = if step == 12 { 0.0 } else { 180.0 * random.unit() - 90.0 };
            format!("{:.6}", 100.0 * f64::from(step) + off)
        })
        .collect();
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    Tuning::scala(Some(&scale(&steps)), None, 440.0)
}

/// A tuning of drawn files ([`drawn_tuning`]) whose every key has a pitch that 12-TET gives one of
/// MIDI's or so, between 4 Hz and 16 kHz, for which the bounds of two renders' roundings hold
/// ([`super::beside`]).
pub fn audible_tuning(random: &mut Random) -> Tuning {
    loop {
        let tuning = drawn_tuning(random, false);
        if (0..128).all(|key| (2.0..14.0).contains(&tuning.pitch(f64::from(key)))) {
            break tuning;
        }
    }
}

/// A tuning of drawn files: a scale of up to some thirty pitches, on a mapping of drawn
/// keys whose pattern leaves some of them without a pitch; with `wild`, their numbers of any
/// magnitude that a file can write, and else within some octaves.
pub fn drawn_tuning(random: &mut Random, wild: bool) -> Tuning {
    let digits = |random: &mut Random, count: u64| -> String {
        (0..count)
            .map(|_| char::from(b'0' + u8::try_from(random.below(10)).expect("a digit")))
            .collect()
    };
    let mut pitches = Vec::new();
    for _ in 0..random.below(30) {
        let far = wild && random.one_in(4);
        pitches.push(match random.below(4) {
            0 => {
                let count = 1 + random.below(if far { 290 } else { 2 });
                let [above, below] = [(); 2].map(|()| format!("1{}", digits(random, count)));
                format!("{above}/{below}")
            }
            1 if far => format!("{:.1}", random.wild(1200.0)),
            1 => format!("-{}.{}", random.below(900), digits(random, 4)),
            _ => format!("{}.{}", random.below(1400), digits(random, 6)),
        });
    }
    let lines: Vec<&str> = pitches.iter().map(String::as_str).collect();
    let scale = (!random.one_in(6)).then(|| scale(&lines));
    // Drawn again where it leaves its reference key unmapped, which the format refuses.
    let mapping = (!random.one_in(4)).then(|| {
        loop {
            let size = random.below(14);
            let (middle, reference) = (random.below(128), random.below(128));
            let frequency = 20 + random.below(1500);
            let mut text = format!(
                "{size}\n0\n127\n{middle}\n{reference}\n{frequency}.0\n{}\n",
                random.below(20)
            );
            for index in 0..size {
                let far = wild && random.one_in(8);
                let entry = match random.below(5) {
                    0 => "x".to_owned(),
                    1 if far => format!("-{}", digits(random, 25)),
                    _ => format!("{index}"),
                };
                text.push_str(&entry);
                text.push('\n');
            }
            if let Ok(mapping) = parse_kbm(text.as_bytes()) {
                break mapping;
            }
        }
    });
    Tuning::scala(scale.as_ref(), mapping.as_ref(), 440.0)
}

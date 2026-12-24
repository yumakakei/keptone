// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plugin takes any calls: inputs of bytes made at random, which say what a host calls and
//! with what (`properties::drive`), and those made by changing the fuzz target's seeds
//! (fuzz/seeds/plugin/), do what the plugin promises, by the property that the fuzz target of
//! fuzz/libfuzzer checks as well. The inputs that once broke a promise are kept in
//! fuzz/regressions/plugin/, and driven on every run.

mod properties;
mod simulator;

use std::path::Path;

use properties::drive;

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        let count = u64::try_from(count).expect("a small count");
        usize::try_from(self.next() % count).expect("below a small count")
    }

    fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[0]
    }
}

/// The inputs that a directory of fuzz/ keeps for the target, none where there are none.
fn kept(directory: &str) -> Vec<Vec<u8>> {
    let fuzz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz");
    let Ok(entries) = std::fs::read_dir(fuzz.join(directory).join("plugin")) else {
        return Vec::new();
    };
    entries
        .map(|entry| std::fs::read(entry.expect("a directory entry").path()).expect("an input"))
        .collect()
}

#[test]
fn a_plugin_takes_calls_of_any_bytes() {
    let mut random = Random(0x616e_7963);
    for _ in 0..if cfg!(debug_assertions) { 60 } else { 600 } {
        let input: Vec<u8> = (0..random.below(600)).map(|_| random.byte()).collect();
        drive(&input);
    }
    for input in kept("regressions") {
        drive(&input);
    }
}

#[test]
fn a_plugin_takes_calls_near_the_seeds() {
    let mut random = Random(0x6e65_6172);
    let seeds = kept("seeds");
    assert!(!seeds.is_empty(), "no seeds");
    for seed in &seeds {
        drive(seed);
        for _ in 0..if cfg!(debug_assertions) { 12 } else { 120 } {
            let mut input = seed.clone();
            for _ in 0..=random.below(6) {
                let at = random.below(input.len() + 1);
                match random.below(4) {
                    0 | 1 if at < input.len() => input[at] ^= 1 << random.below(8),
                    2 => input.insert(at, random.byte()),
                    _ => input.truncate(at.max(input.len() / 2)),
                }
            }
            drive(&input);
        }
    }
}

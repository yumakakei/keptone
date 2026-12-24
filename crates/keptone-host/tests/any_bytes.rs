// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The host's decoders take any bytes: inputs of messages made at random, and those made by
//! changing the fuzz targets' seeds (fuzz/seeds/), do what the decoders promise, by the
//! property that the fuzz targets of fuzz/libfuzzer check as well (`properties`). The inputs
//! that once made a decoder fail are kept in fuzz/regressions/<target>/, and read on every run.

mod properties;

use std::path::Path;

use properties::play_midi;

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

    /// One of a few bytes.
    fn of(&mut self, bytes: &[u8]) -> u8 {
        bytes[self.below(bytes.len())]
    }
}

/// The inputs that a directory of fuzz/ keeps for a target, none where there are none.
fn kept(directory: &str, target: &str) -> Vec<Vec<u8>> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz")
        .join(directory)
        .join(target);
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    entries
        .map(|entry| std::fs::read(entry.expect("a directory entry").path()).expect("an input"))
        .collect()
}

/// A message of a channel's, most often one that MPE's zones are made of.
fn message(random: &mut Random) -> [u8; 4] {
    let group = random.of(&[0, 0, 1]);
    let channel = random.byte() & 15;
    let [first, second] = [random.byte() & 127, random.byte() & 127];
    let [status, first, second] = match random.below(9) {
        0 => [random.byte(), random.byte(), random.byte()],
        1 => [0x90, first, second],
        2 => [0x80, first, second],
        3 => [0xe0, first, second],
        4 => [0xd0, first, second],
        5 => [0xb0, 74, second],
        6 => [0xb0, random.of(&[100, 101]), random.of(&[0, 0, 6])],
        7 => [0xb0, random.of(&[6, 38]), second & 31],
        _ => [0xb0, first, second],
    };
    // Half of them on the channels of the zones' managers.
    let channel = if random.below(2) == 0 {
        random.of(&[0, 15])
    } else {
        channel
    };
    [
        group,
        if status == 0xb0 {
            status | channel
        } else {
            status ^ channel
        },
        first,
        second,
    ]
}

#[test]
fn midi_takes_any_bytes() {
    let mut random = Random(0x6D69_6469);
    for _ in 0..if cfg!(debug_assertions) { 200 } else { 2000 } {
        let mut input = [
            random.byte(),
            random.byte(),
            random.of(&[0, 0, 3, 15, 200]),
            random.of(&[0, 0, 7]),
        ]
        .to_vec();
        for _ in 0..random.below(2000) {
            input.extend(message(&mut random));
        }
        play_midi(&input);
    }
    let seeds = kept("seeds", "midi");
    assert!(!seeds.is_empty(), "no seeds");
    for seed in &seeds {
        play_midi(seed);
        for _ in 0..if cfg!(debug_assertions) { 2000 } else { 20_000 } {
            let mut input = seed.clone();
            for _ in 0..=random.below(4) {
                let at = random.below(input.len() + 1);
                match random.below(4) {
                    0 if at < input.len() => input[at] ^= 1 << random.below(8),
                    1 => input.insert(at, random.byte()),
                    2 => input.truncate(at),
                    _ => {
                        let message = message(&mut random);
                        input.splice(at..at, message);
                    }
                }
            }
            play_midi(&input);
        }
    }
    for input in kept("regressions", "midi") {
        play_midi(&input);
    }
}

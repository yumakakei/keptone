// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Random numbers for the tests.

/// `SplitMix64` \[STEELE\].
#[derive(Debug)]
pub struct Random(pub u64);

impl Random {
    /// The next 64 bits.
    pub fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from one to another.
    pub fn between(&mut self, from: f64, to: f64) -> f64 {
        let share = f64::from(u32::try_from(self.bits() >> 32).unwrap()) / 4_294_967_296.0;
        (to - from).mul_add(share, from)
    }

    /// A whole number below another.
    pub fn below(&mut self, count: u64) -> usize {
        usize::try_from(self.bits() % count).unwrap()
    }
}

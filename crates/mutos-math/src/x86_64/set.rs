// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The sets of instructions that kernels are written for on x86-64, and which of them a processor has.

#[expect(unsafe_code, reason = "the instruction that tells what a processor is")]
#[path = "wide.rs"]
mod wide;

use wide::{Narrow, Wide};

/// The sets of instructions of x86-64, and the kinds of processors that have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Set {
    /// None that kernels are written for: the portable forms.
    Portable,
    /// x86-64-v3's AVX2 and FMA.
    Avx2,
    /// The same instructions, for processors whose shuffles across the halves of a vector take the units of products,
    /// AMD's Zen 3: sums are better additions there than fused steps with a factor of 1.
    Avx2Zen3,
    /// x86-64-v4's AVX-512 F, BW, CD, DQ and VL besides, for processors that gain by vectors of 512 bits.
    Avx512,
    /// The same instructions, for processors that run such vectors in halves, AMD's Zen 4 and some of Zen 5: vectors of
    /// 256 bits serve them as well where those of 512 take more shuffles for as much arithmetic.
    Avx512Halves,
    /// The same instructions, for processors that take shuffles of 512 bits at one port alone, Intel's from Sapphire
    /// Rapids on.
    Avx512Intel,
    /// The same instructions and their 32 registers on vectors of 256 bits alone, for processors on which those of 512
    /// have a price, Intel's before Sapphire Rapids.
    Avx512Vl,
}

impl Set {
    /// The sets that this processor has, the one for its kind last. The macro asks the system too, whether it keeps the
    /// registers that a set takes.
    pub fn available() -> impl Iterator<Item = Self> {
        let v3 = is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma");
        let v4 = v3
            && is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512cd")
            && is_x86_feature_detected!("avx512dq")
            && is_x86_feature_detected!("avx512vl");
        Self::preferred(v3, v4.then(Wide::here), Narrow::here()).iter().copied()
    }

    /// The sets of a processor that has x86-64-v3 or not, and x86-64-v4 with vectors of 512 bits of a kind or not,
    /// the most preferred last, and, without x86-64-v4, vectors of 256 bits of a kind. All sets for AVX2 serve wherever
    /// one does, and all for AVX-512 too, so that every processor that has them can test and time them all.
    fn preferred(v3: bool, v4: Option<Wide>, narrow: Narrow) -> &'static [Self] {
        match v4 {
            None if v3 && narrow == Narrow::Products => &[Self::Portable, Self::Avx2, Self::Avx2Zen3],
            None if v3 => &[Self::Portable, Self::Avx2Zen3, Self::Avx2],
            None => &[Self::Portable],
            Some(Wide::Whole) => &[
                Self::Portable,
                Self::Avx2Zen3,
                Self::Avx2,
                Self::Avx512Vl,
                Self::Avx512Halves,
                Self::Avx512Intel,
                Self::Avx512,
            ],
            Some(Wide::FewShuffles) => &[
                Self::Portable,
                Self::Avx2Zen3,
                Self::Avx2,
                Self::Avx512Vl,
                Self::Avx512Halves,
                Self::Avx512,
                Self::Avx512Intel,
            ],
            Some(Wide::Halves) => &[
                Self::Portable,
                Self::Avx2Zen3,
                Self::Avx2,
                Self::Avx512Vl,
                Self::Avx512Intel,
                Self::Avx512,
                Self::Avx512Halves,
            ],
            Some(Wide::Dear) => &[
                Self::Portable,
                Self::Avx2Zen3,
                Self::Avx2,
                Self::Avx512Halves,
                Self::Avx512Intel,
                Self::Avx512,
                Self::Avx512Vl,
            ],
        }
    }

    /// The set's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Portable => "portable",
            Self::Avx2 => "avx2",
            Self::Avx2Zen3 => "avx2-zen3",
            Self::Avx512 => "avx512",
            Self::Avx512Halves => "avx512-halves",
            Self::Avx512Intel => "avx512-intel",
            Self::Avx512Vl => "avx512vl",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Narrow, Set, Wide};

    #[test]
    fn the_most_preferred_set_is_the_one_for_the_processor() {
        for narrow in [Narrow::Products, Narrow::Others] {
            for (v3, v4, best) in [
                (false, None, Set::Portable),
                (
                    true,
                    None,
                    if narrow == Narrow::Products {
                        Set::Avx2Zen3
                    } else {
                        Set::Avx2
                    },
                ),
                (true, Some(Wide::Whole), Set::Avx512),
                (true, Some(Wide::FewShuffles), Set::Avx512Intel),
                (true, Some(Wide::Halves), Set::Avx512Halves),
                (true, Some(Wide::Dear), Set::Avx512Vl),
            ] {
                let sets = Set::preferred(v3, v4, narrow);
                assert_eq!(sets.first(), Some(&Set::Portable), "the reference comes first");
                assert_eq!(
                    sets.last(),
                    Some(&best),
                    "with x86-64-v3 {v3}, x86-64-v4 {v4:?} and {narrow:?}"
                );
                assert_eq!(sets.len(), 1 + 2 * usize::from(v3) + 4 * usize::from(v4.is_some()));
            }
        }
    }
}

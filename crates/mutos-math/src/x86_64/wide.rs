// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How a processor runs its vectors, of 512 bits and of 256, by which the kernels that take the least time differ.

use core::arch::asm;
use std::sync::LazyLock;

/// How a processor with AVX-512 runs vectors of 512 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    /// In units enough that are as wide, at a clock that hardly falls for them: most of AMD's Zen 5, in desktops, in
    /// servers and in Strix Halo.
    Whole,
    /// The same, but that one port alone takes shuffles of 512 bits, and additions go to the same two as products: Intel's
    /// processors from Sapphire Rapids on.
    FewShuffles,
    /// In two halves, one after the other, so that they do no more arithmetic in a cycle than vectors of 256 bits: AMD's
    /// Zen 4, and Zen 5 in Strix Point, Krackan Point and Gorgon Point.
    Halves,
    /// At a price: Intel's processors before Sapphire Rapids. Those for servers do it at a clock that falls, by a fifth on
    /// Ice Lake, for all else that runs beside too, and those for clients have only one unit for it, where
    /// there are two for 256 bits.
    Dear,
}

/// How a processor without AVX-512 runs vectors of 256 bits, by the units that take the shuffles across their halves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Narrow {
    /// Those of products, which fused steps with a factor of 1 take too, so that sums lose as such steps: AMD's Zen 3.
    Products,
    /// Others: Intel's processors and AMD's Zen 2 and Zen 4, which take those shuffles beside additions, so that sums gain as
    /// such steps, and those that nothing tells apart, as Zen 1 and Zen+, which no machine for timing has.
    Others,
}

/// The models of AMD's Zen 3 and Zen 3+ in family 0x19, as LLVM's table of host processors has them, a list that will not
/// grow: 0x00 to 0x0F (Genesis, which is Milan, and Chagall), 0x20 to 0x2F (Vermeer), 0x30 to 0x3F (Badami), 0x40 to 0x4F
/// (Rembrandt) and 0x50 to 0x5F (Cezanne). Zen 4, in the same family, has 0x10 to 0x1F, 0x60 to 0x7F and 0xA0 to 0xAF, by
/// which it is told also where a virtual machine hides its AVX-512; a model that neither has is told as one of the others.
const ZEN_3: [core::ops::RangeInclusive<u32>; 2] = [0x00..=0x0F, 0x20..=0x5F];

impl Narrow {
    /// How this processor does.
    pub fn here() -> Self {
        static HERE: LazyLock<Narrow> = LazyLock::new(|| Narrow::of(cpuid(1)));
        *HERE
    }

    /// By the family and the model in the processor's signature, which leaf 1 tells.
    fn of(signature: u32) -> Self {
        if family(signature) == 0x19 && ZEN_3.iter().any(|models| models.contains(&model(signature))) {
            Self::Products
        } else {
            Self::Others
        }
    }
}

/// The family in a processor's signature: the base one, and the extended one added where the base one is 15.
fn family(signature: u32) -> u32 {
    let base = signature >> 8 & 0xF;
    if base == 0xF {
        base + (signature >> 20 & 0xFF)
    } else {
        base
    }
}

/// The model in a processor's signature, the extended one its high bits.
fn model(signature: u32) -> u32 {
    signature >> 12 & 0xF0 | signature >> 4 & 0xF
}

/// The leaf of CPUID that tells how wide AMD's processors are inside, "Performance Optimization Identifiers".
const IDENTIFIERS: u32 = 0x8000_001A;

/// Intel's processors with AVX-512 from before Sapphire Rapids, by their models in family 6. None is to come. What a
/// processor can do does not tell them so well from those after them, as virtual machines hide some of it: some
/// of those on Emerald Rapids have no AVX-VNNI.
///
/// Skylake-X with Cascade Lake and Cooper Lake, Cannon Lake, Ice Lake in servers, in clients and for inference, Tiger
/// Lake twice, and Rocket Lake.
const BEFORE: [u32; 10] = [0x55, 0x66, 0x6A, 0x6C, 0x7D, 0x7E, 0x9D, 0x8C, 0x8D, 0xA7];

impl Wide {
    /// How this processor does.
    pub fn here() -> Self {
        // In a virtual machine, CPUID takes as long as leaving it and coming back does.
        static HERE: LazyLock<Wide> = LazyLock::new(|| {
            let identifiers = if cpuid(0x8000_0000) >= IDENTIFIERS {
                cpuid(IDENTIFIERS)
            } else {
                0
            };
            Wide::of(identifiers, cpuid(1))
        });
        *HERE
    }

    /// By what [`IDENTIFIERS`] tells, 0 where a processor has no such leaf, as Intel's have none: its bit 3, FP512,
    /// stands for units of 512 bits, and its bit 2, FP256, for those of 256. And, where neither is set, by the
    /// family and the model in the processor's signature, which leaf 1 tells.
    fn of(identifiers: u32, signature: u32) -> Self {
        if identifiers & 1 << 3 != 0 {
            Self::Whole
        } else if identifiers & 1 << 2 != 0 {
            Self::Halves
        } else if family(signature) == 6 && BEFORE.contains(&model(signature)) {
            Self::Dear
        } else {
            Self::FewShuffles
        }
    }
}

/// What a leaf of CPUID, or the first part of one that has several, tells in EAX.
fn cpuid(leaf: u32) -> u32 {
    let told: u32;
    // SAFETY: every processor for x86-64 has the instruction, which writes these four registers and nothing else, and
    // RBX, which the compiler does not give away, gets back what it held.
    unsafe {
        asm!(
            "mov {held}, rbx",
            "cpuid",
            "mov rbx, {held}",
            held = out(reg) _,
            inlateout("eax") leaf => told,
            inlateout("ecx") 0 => _,
            lateout("edx") _,
            options(nomem, nostack, preserves_flags),
        );
    }
    told
}

#[cfg(test)]
mod tests {
    use super::{Narrow, Wide};

    #[test]
    fn zen_3_is_told_by_its_family_and_models() {
        // The signatures as public records of CPUID have them.
        for (processor, signature, narrow) in [
            ("Zen 3, Milan", 0x00A0_0F11, Narrow::Products),
            ("Zen 3, Chagall", 0x00A0_0F82, Narrow::Products),
            ("Zen 3, Vermeer", 0x00A2_0F10, Narrow::Products),
            ("Zen 3, Badami, its first model", 0x00A3_0F00, Narrow::Products),
            ("Zen 3+, Rembrandt", 0x00A4_0F41, Narrow::Products),
            ("Zen 3, Cezanne", 0x00A5_0F00, Narrow::Products),
            ("Zen 4, Genoa", 0x00A1_0F11, Narrow::Others),
            ("Zen 4, Raphael", 0x00A6_0F12, Narrow::Others),
            ("Zen 4, Phoenix", 0x00A7_0F41, Narrow::Others),
            ("Zen 4, Phoenix 2", 0x00A7_0F80, Narrow::Others),
            ("Zen 4c, Bergamo", 0x00AA_0F01, Narrow::Others),
            (
                "family 0x19, a model that neither list has",
                0x00A9_0F00,
                Narrow::Others,
            ),
            ("Zen, Summit Ridge", 0x0080_0F11, Narrow::Others),
            ("Zen, Raven Ridge", 0x0081_0F10, Narrow::Others),
            ("Zen+, Pinnacle Ridge", 0x0080_0F82, Narrow::Others),
            ("Zen+, Picasso", 0x0081_0F81, Narrow::Others),
            ("Zen 2, Rome", 0x0083_0F10, Narrow::Others),
            ("Zen 2, Renoir", 0x0086_0F01, Narrow::Others),
            ("Zen 2, Matisse", 0x0087_0F10, Narrow::Others),
            ("Zen 2, Van Gogh", 0x0089_0F02, Narrow::Others),
            ("Hygon Dhyana", 0x0090_0F02, Narrow::Others),
            ("Zen 5, Granite Ridge", 0x00B4_0F40, Narrow::Others),
            ("Alder Lake", 0x0009_0672, Narrow::Others),
            ("Raptor Lake, mobile", 0x000B_06A2, Narrow::Others),
        ] {
            assert_eq!(Narrow::of(signature), narrow, "{processor}");
        }
    }

    #[test]
    fn each_kind_of_processor_is_told_by_its_numbers() {
        // The identifiers and the signatures as public records of CPUID have them.
        for (processor, identifiers, signature, wide) in [
            ("Zen 4", 0x6, 0x00A6_0F12, Wide::Halves),
            ("Zen 5, Strix Point", 0x6, 0x00B2_0F40, Wide::Halves),
            ("Zen 5, Strix Halo", 0xA, 0x00B7_0F00, Wide::Whole),
            ("Zen 5, Granite Ridge", 0xA, 0x00B4_0F40, Wide::Whole),
            ("Zen 5, Turin", 0xA, 0x00B0_0F21, Wide::Whole),
            ("Cascade Lake", 0, 0x0005_0657, Wide::Dear),
            ("Ice Lake in a server", 0, 0x0006_06A6, Wide::Dear),
            ("Tiger Lake", 0, 0x0008_06C1, Wide::Dear),
            ("Rocket Lake", 0, 0x000A_0671, Wide::Dear),
            ("Sapphire Rapids", 0, 0x0008_06F8, Wide::FewShuffles),
            ("Emerald Rapids", 0, 0x000C_06F2, Wide::FewShuffles),
            ("Granite Rapids", 0, 0x000A_06D1, Wide::FewShuffles),
        ] {
            assert_eq!(Wide::of(identifiers, signature), wide, "{processor}");
        }
    }
}

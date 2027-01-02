// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The next terms of an operator's waves ([`crate::terms::Waves::go_on`]).
//!
//! rdi is what the kernel is given, then the waves, and rcx the rows of the n-th terms. The products aⱼcₙ₋ⱼ, aⱼsₙ₋ⱼ, aₙ₋ⱼcⱼ and
//! aₙ₋ⱼsⱼ of each j below n/2 are a block of code, and a branch to the block of the largest j leaves out those that there are not: the
//! products that take the (n − 1)-th terms come last, and what lies before them is there when these are. The branches are
//! direct ones, since one to a place that was computed took longer than the blocks that it leaves out.

use core::arch::naked_asm;
use core::mem::offset_of;

use super::super::GoOn;
use crate::terms::{Terms, Waves};

/// The blocks of j from 11 to 1, a label before each.
macro_rules! blocks {
    ($kind:ident $v:literal) => {
        blocks!(@each $kind $v "11" "31" "10" "30" "9" "29" "8" "28" "7" "27" "6" "26" "5" "25" "4" "24" "3" "23" "2" "22" "1" "21")
    };
    (@each $kind:ident $v:literal $($j:literal $label:literal)*) => { concat!($($label, ":\n", blocks!(@$kind $v $j)),*) };
    // A vector a row: the four sums in 0 to 3.
    (@one $v:literal $j:literal) => {
        concat!(
            "vmovapd ", $v, "4, [rdi + {row}*", $j, "]\nvmovapd ", $v, "5, [rcx - {row}*", $j, "]\n",
            "vfmadd231pd ", $v, "0, ", $v, "4, [rcx - {row}*", $j, " + {cosines}]\n",
            "vfmadd231pd ", $v, "1, ", $v, "4, [rcx - {row}*", $j, " + {sines}]\n",
            "vfmadd231pd ", $v, "2, ", $v, "5, [rdi + {row}*", $j, " + {cosines}]\n",
            "vfmadd231pd ", $v, "3, ", $v, "5, [rdi + {row}*", $j, " + {sines}]\n",
        )
    };
    // Two a row: the sums in 0 to 7.
    (@two $v:literal $j:literal) => {
        concat!(
            "vmovapd ymm8, [rdi + {row}*", $j, "]\nvmovapd ymm9, [rdi + {row}*", $j, " + 32]\n",
            "vmovapd ymm10, [rcx - {row}*", $j, "]\nvmovapd ymm11, [rcx - {row}*", $j, " + 32]\n",
            "vfmadd231pd ymm0, ymm8, [rcx - {row}*", $j, " + {cosines}]\n",
            "vfmadd231pd ymm1, ymm9, [rcx - {row}*", $j, " + {cosines} + 32]\n",
            "vfmadd231pd ymm2, ymm8, [rcx - {row}*", $j, " + {sines}]\n",
            "vfmadd231pd ymm3, ymm9, [rcx - {row}*", $j, " + {sines} + 32]\n",
            "vfmadd231pd ymm4, ymm10, [rdi + {row}*", $j, " + {cosines}]\n",
            "vfmadd231pd ymm5, ymm11, [rdi + {row}*", $j, " + {cosines} + 32]\n",
            "vfmadd231pd ymm6, ymm10, [rdi + {row}*", $j, " + {sines}]\n",
            "vfmadd231pd ymm7, ymm11, [rdi + {row}*", $j, " + {sines} + 32]\n",
        )
    };
}

/// What is given: the phases' terms in rsi, n in rax and 1/n and 2πn in the registers `$inverse` and `$turns`. Where n is
/// even, rdx is the row of its half.
macro_rules! given {
    ($v:literal; $inverse:literal $turns:literal) => {
        concat!(
            "mov rsi, [rdi + 8]\nmov rax, [rdi + 16]\n",
            "vbroadcastsd ",
            $v,
            $inverse,
            ", [rdi + 24]\nvbroadcastsd ",
            $v,
            $turns,
            ", [rdi + 32]\n",
            "mov rdi, [rdi]\n",
            "imul rcx, rax, {row}\nmov rdx, rcx\nshr rdx, 1\nadd rdx, rdi\nadd rcx, rdi\n",
        )
    };
}

/// To the block of the largest j below n/2, and those after it.
macro_rules! summed {
    ($kind:ident $v:literal) => {
        concat!(
            "lea r8, [rax - 1]\nshr r8, 1\ncmp r8d, 6\njb 4f\nje 26f\n",
            "cmp r8d, 7\nje 27f\ncmp r8d, 8\nje 28f\ncmp r8d, 9\nje 29f\ncmp r8d, 10\nje 30f\njmp 31f\n",
            "4:\n",
            "cmp r8d, 5\nje 25f\ncmp r8d, 4\nje 24f\ncmp r8d, 3\nje 23f\ncmp r8d, 2\nje 22f\ncmp r8d, 1\nje 21f\njmp 3f\n",
            blocks!($kind $v),
            "3:\n",
        )
    };
}

/// The products of the gain's terms from the first one on with the sine's, added to the output by `$product`.
macro_rules! gained {
    ($product:expr) => {
        concat!(
            "mov r8, [rdi + {count}]\nsub r8, 1\njbe 5f\n",
            "cmp r8, rax\ncmova r8, rax\n",
            "lea r9, [rdi + {gain} + {row}]\nlea r10, [rcx + {sines} - {row}]\n",
            ".p2align 4\n4:\n",
            $product,
            "add r9, {row}\nsub r10, {row}\nsub r8, 1\njnz 4b\n",
            "5:\n",
        )
    };
}

/// A kernel for rows of one vector.
macro_rules! one {
    ($(#[$about:meta])* $name:ident $v:literal $flows:literal) => {
        $(#[$about])*
        #[unsafe(naked)]
        pub unsafe extern "sysv64" fn $name(given: *const GoOn) {
            naked_asm!(
                given!($v; "6" "7"),
                "vxorpd xmm2, xmm2, xmm2\nvxorpd xmm3, xmm3, xmm3\n",
                "vxorpd xmm0, xmm0, xmm0\nvxorpd xmm1, xmm1, xmm1\n",
                "test al, 1\njnz 2f\n",
                concat!("vmovapd ", $v, "4, [rdx]\n"),
                concat!("vmulpd ", $v, "0, ", $v, "4, [rdx + {cosines}]\nvmulpd ", $v, "1, ", $v, "4, [rdx + {sines}]\n"),
                "2:\n",
                summed!(one $v),
                // Σ aⱼcₙ₋ⱼ and Σ aⱼsₙ₋ⱼ over n, and with the phase's term the sine's and the cosine's.
                concat!("vaddpd ", $v, "0, ", $v, "0, ", $v, "2\nvaddpd ", $v, "1, ", $v, "1, ", $v, "3\n"),
                concat!("vmulpd ", $v, "0, ", $v, "0, ", $v, "6\nvmulpd ", $v, "1, ", $v, "1, ", $v, "6\n"),
                concat!("vmovupd ", $v, "4, [rsi]\n"),
                concat!("vfmadd231pd ", $v, "0, ", $v, "4, [rdi + {turned} + {row}]\n"),
                concat!("vfmsub231pd ", $v, "1, ", $v, "4, [rdi + {turned}]\n"),
                concat!("vmulpd ", $v, "5, ", $v, "4, ", $v, "7\n"),
                concat!("vmulpd ", $v, "2, ", $v, "0, [rdi + {gain}]\n"),
                concat!("vmovapd [rcx], ", $v, "5\nvmovapd [rcx + {cosines}], ", $v, "1\n"),
                concat!("vmovapd [rcx + {sines}], ", $v, "0\n"),
                gained!(concat!("vmovapd ", $v, "4, [r9]\nvfmadd231pd ", $v, "2, ", $v, "4, [r10]\n")),
                concat!("vmovapd [rcx + {output}], ", $v, "2\n"),
                "vzeroupper\nret\n",
                row = const 8 * $flows,
                cosines = const offset_of!(Waves<$flows>, cosines),
                sines = const offset_of!(Waves<$flows>, sines),
                output = const offset_of!(Waves<$flows>, output),
                gain = const offset_of!(Waves<$flows>, gain),
                count = const offset_of!(Waves<$flows>, gain) + offset_of!(Terms<$flows>, count),
                turned = const offset_of!(Waves<$flows>, turned),
            )
        }
    };
}

one!(
    /// With AVX2, for four flows.
    avx2_four "ymm" 4
);
one!(
    /// With AVX-512, for eight.
    avx512_eight "zmm" 8
);

/// With AVX2, for eight flows: two vectors a row.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn avx2_eight(given: *const GoOn) {
    naked_asm!(
        given!("ymm"; "12" "13"),
        "vxorpd xmm4, xmm4, xmm4\nvxorpd xmm5, xmm5, xmm5\nvxorpd xmm6, xmm6, xmm6\nvxorpd xmm7, xmm7, xmm7\n",
        "vxorpd xmm0, xmm0, xmm0\nvxorpd xmm1, xmm1, xmm1\nvxorpd xmm2, xmm2, xmm2\nvxorpd xmm3, xmm3, xmm3\n",
        "test al, 1\njnz 2f\n",
        "vmovapd ymm8, [rdx]\nvmovapd ymm9, [rdx + 32]\n",
        "vmulpd ymm0, ymm8, [rdx + {cosines}]\nvmulpd ymm1, ymm9, [rdx + {cosines} + 32]\n",
        "vmulpd ymm2, ymm8, [rdx + {sines}]\nvmulpd ymm3, ymm9, [rdx + {sines} + 32]\n",
        "2:\n",
        summed!(two "ymm"),
        "vaddpd ymm0, ymm0, ymm4\nvaddpd ymm1, ymm1, ymm5\nvaddpd ymm2, ymm2, ymm6\nvaddpd ymm3, ymm3, ymm7\n",
        "vmulpd ymm0, ymm0, ymm12\nvmulpd ymm1, ymm1, ymm12\nvmulpd ymm2, ymm2, ymm12\nvmulpd ymm3, ymm3, ymm12\n",
        "vmovupd ymm10, [rsi]\nvmovupd ymm11, [rsi + 32]\n",
        "vfmadd231pd ymm0, ymm10, [rdi + {turned} + 64]\nvfmadd231pd ymm1, ymm11, [rdi + {turned} + 96]\n",
        "vfmsub231pd ymm2, ymm10, [rdi + {turned}]\nvfmsub231pd ymm3, ymm11, [rdi + {turned} + 32]\n",
        "vmulpd ymm8, ymm10, ymm13\nvmulpd ymm9, ymm11, ymm13\n",
        "vmulpd ymm6, ymm0, [rdi + {gain}]\nvmulpd ymm7, ymm1, [rdi + {gain} + 32]\n",
        "vmovapd [rcx], ymm8\nvmovapd [rcx + 32], ymm9\n",
        "vmovapd [rcx + {cosines}], ymm2\nvmovapd [rcx + {cosines} + 32], ymm3\n",
        "vmovapd [rcx + {sines}], ymm0\nvmovapd [rcx + {sines} + 32], ymm1\n",
        gained!(concat!(
            "vmovapd ymm4, [r9]\nvmovapd ymm5, [r9 + 32]\n",
            "vfmadd231pd ymm6, ymm4, [r10]\nvfmadd231pd ymm7, ymm5, [r10 + 32]\n",
        )),
        "vmovapd [rcx + {output}], ymm6\nvmovapd [rcx + {output} + 32], ymm7\n",
        "vzeroupper\nret\n",
        row = const 64,
        cosines = const offset_of!(Waves<8>, cosines),
        sines = const offset_of!(Waves<8>, sines),
        output = const offset_of!(Waves<8>, output),
        gain = const offset_of!(Waves<8>, gain),
        count = const offset_of!(Waves<8>, gain) + offset_of!(Terms<8>, count),
        turned = const offset_of!(Waves<8>, turned),
    )
}

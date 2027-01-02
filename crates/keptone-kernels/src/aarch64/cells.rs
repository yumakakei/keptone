// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Values into the cells of the grid ([`crate::grid::into_cells`]), as on x86-64: a pass that works out of each node its
//! cell and its products, and one that adds them up in two sets of registers by turns, as long as the nodes lie in one cell.

use core::arch::naked_asm;

use super::super::IntoCells;

/// An instruction on three vectors of two numbers, told by theirs.
macro_rules! on {
    ($name:literal $d:literal, $a:literal, $b:literal) => {
        concat!($name, " v", $d, ".2d, v", $a, ".2d, v", $b, ".2d\n")
    };
}

/// A node: v and vs, vs² and vs³, s⁴ and s⁸; and the first two vectors times s⁴.
macro_rules! node {
    () => {
        concat!(
            "ldp q0, q1, [x10], #32\nldr q2, [x11], #16\n",
            "fmul v3.2d, v0.2d, v2.d[0]\nfmul v4.2d, v1.2d, v2.d[0]\n",
        )
    };
}

/// It to the eight vectors of a set of sums: the four products' vectors, and those times s⁸.
macro_rules! to {
    ($a:literal $b:literal $c:literal $d:literal $e:literal $f:literal $g:literal $h:literal) => {
        concat!(
            node!(),
            on!("fadd" $a, $a, "0"),
            on!("fadd" $b, $b, "1"),
            on!("fadd" $c, $c, "3"),
            on!("fadd" $d, $d, "4"),
            "fmla v", $e, ".2d, v0.2d, v2.d[1]\n",
            "fmla v", $f, ".2d, v1.2d, v2.d[1]\n",
            "fmla v", $g, ".2d, v3.2d, v2.d[1]\n",
            "fmla v", $h, ".2d, v4.2d, v2.d[1]\n",
            "ldr w12, [x9, #8]!\ncmp w12, w13\n",
        )
    };
}

/// With NEON. x1 is the memory: the cells' numbers in the lowest 32 bits of its first row of numbers, 1088 bytes on s⁴ and s⁸
/// of each node, and 3136 bytes on its four products.
#[unsafe(naked)]
pub unsafe extern "C" fn neon(given: *const IntoCells) {
    naked_asm!(
        "ldp x2, x3, [x0]\nldp x4, x5, [x0, #16]\nldr x6, [x0, #32]\nldp x7, x8, [x0, #40]\nldr x1, [x0, #56]\n",
        "ldp d25, d24, [x0, #64]\nldp d26, d27, [x0, #80]\n",
        "dup v25.2d, v25.d[0]\ndup v24.2d, v24.d[0]\ndup v26.2d, v26.d[0]\ndup v27.2d, v27.d[0]\n",
        "add x11, x1, #1088\nadd x10, x1, #3136\nmov x9, #0\n",
        ".p2align 4\n2:\n",
        "ldr q1, [x2, x9]\n",
        "mov v0.16b, v24.16b\n",
        on!("fmla" "0", "25", "1"),
        on!("fadd" "0", "0", "27"),
        on!("fsub" "2", "0", "27"),
        "str q0, [x1, x9]\n",
        on!("fsub" "2", "24", "2"),
        on!("fmla" "2", "25", "1"),
        "ldr q3, [x3, x9]\nldr q4, [x4, x9]\nldr q5, [x5, x9]\n",
        on!("fmla" "2", "25", "3"), // s
        on!("fmul" "4", "4", "26"),
        on!("fmul" "4", "4", "5"), // v
        on!("fmul" "5", "4", "2"), // vs
        on!("fmul" "2", "2", "2"), // s²
        on!("fmul" "6", "4", "2"), // vs²
        on!("fmul" "7", "5", "2"), // vs³
        on!("fmul" "2", "2", "2"), // s⁴
        on!("fmul" "3", "2", "2"), // s⁸
        on!("zip1" "16", "4", "5"),
        on!("zip2" "17", "4", "5"),
        on!("zip1" "18", "6", "7"),
        on!("zip2" "19", "6", "7"),
        on!("zip1" "20", "2", "3"),
        on!("zip2" "21", "2", "3"),
        "stp q16, q18, [x10], #32\nstp q17, q19, [x10], #32\nstp q20, q21, [x11], #32\n",
        "add x9, x9, #16\ncmp x9, x6\nb.lo 2b\n",
        // The second pass: x9 goes over the nodes up to x6, x7 are the cells, w8 the last one's number, w13 the one at hand.
        "mov w12, #-1\nstr w12, [x1, x6]\nadd x6, x1, x6\n",
        "add x11, x1, #1088\nadd x10, x1, #3136\nmov x9, x1\nldr w12, [x9]\n",
        ".p2align 4\n3:\n",
        "mov w13, w12\ncmp w13, w8\ncsel w14, w8, w13, hi\nadd x14, x7, x14, lsl #7\n",
        "ldp q16, q17, [x14]\nldp q18, q19, [x14, #32]\nldp q20, q21, [x14, #64]\nldp q22, q23, [x14, #96]\n",
        to!("16" "17" "18" "19" "20" "21" "22" "23"),
        "b.ne 6f\n",
        node!(),
        "mov v24.16b, v0.16b\nmov v25.16b, v1.16b\nmov v26.16b, v3.16b\nmov v27.16b, v4.16b\n",
        "fmul v28.2d, v0.2d, v2.d[1]\nfmul v29.2d, v1.2d, v2.d[1]\n",
        "fmul v30.2d, v3.2d, v2.d[1]\nfmul v31.2d, v4.2d, v2.d[1]\n",
        "ldr w12, [x9, #8]!\ncmp w12, w13\nb.ne 5f\n",
        ".p2align 4\n4:\n",
        to!("16" "17" "18" "19" "20" "21" "22" "23"),
        "b.ne 5f\n",
        to!("24" "25" "26" "27" "28" "29" "30" "31"),
        "b.eq 4b\n",
        "5:\n",
        on!("fadd" "16", "16", "24"),
        on!("fadd" "17", "17", "25"),
        on!("fadd" "18", "18", "26"),
        on!("fadd" "19", "19", "27"),
        on!("fadd" "20", "20", "28"),
        on!("fadd" "21", "21", "29"),
        on!("fadd" "22", "22", "30"),
        on!("fadd" "23", "23", "31"),
        "6:\n",
        "stp q16, q17, [x14]\nstp q18, q19, [x14, #32]\nstp q20, q21, [x14, #64]\nstp q22, q23, [x14, #96]\n",
        "cmp x9, x6\nb.lo 3b\n",
        "ret\n",
    )
}

// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An operator at a panel's nodes ([`crate::operator::outputs`]), two nodes at a time.
//!
//! x0 is what the kernel is given and x1 its memory. First the bend and the gain are worked out at every node, where they are
//! more than a number, which stands in memory once. The bend, the turns that others add and the gain are read along with the
//! nodes, each from one vector to the next by a number of bytes of its own, 0 or 16, in x5, x7 and x9.

use core::arch::naked_asm;

use super::super::Outputs;

/// An instruction on three vectors of two numbers, told by theirs.
macro_rules! on {
    ($name:literal $d:literal, $a:literal, $b:literal) => {
        concat!($name, " v", $d, ".2d, v", $a, ".2d, v", $b, ".2d\n")
    };
}
/// A copy of a register.
macro_rules! copy {
    ($d:literal, $a:literal) => {
        concat!("mov v", $d, ".16b, v", $a, ".16b\n")
    };
}

/// Σ cₖsᵏ at every node by Horner's rule, or a number, from register `$at` on, and by how many bytes it is to be read on
/// in `$step`. [x0 + `$terms`] is where the terms stand, with their number beside it, and [x0 + `$first`] the first one, which
/// needs not be that of memory. x3 are the places, x2
/// the nodes' bytes.
macro_rules! series {
    ($terms:literal $first:literal; $at:literal $step:literal) => {
        concat!(
            "ldp x13, x14, [x0, #", $terms, "]\n",
            "add x15, x0, #", $first, "\nld1r {{v5.2d}}, [x15]\n",
            "cmp x14, #1\nb.ne 2f\n",
            "mov ", $step, ", #0\nstr q5, [", $at, "]\nb 5f\n",
            "2:\n",
            "mov ", $step, ", #16\nmov x11, #0\nmov x17, #-8\n",
            // A step is nine instructions long.
            "add x13, x13, x14, lsl #3\nsub x13, x13, #8\n",
            "mov x16, #32\nsub x14, x16, x14\nadr x15, 4f\nmov x16, #36\nmadd x15, x14, x16, x15\n",
            ".p2align 4\n3:\n",
            "add x12, x3, x11\nldp q2, q3, [x12]\nldp q6, q7, [x12, #32]\n",
            // In both sets of four vectors, each of which the steps read by turns.
            "mov x16, x13\nld1r {{v4.2d}}, [x16], x17\n",
            copy!("0", "4"), copy!("1", "4"), copy!("16", "4"), copy!("17", "4"),
            copy!("18", "4"), copy!("19", "4"), copy!("20", "4"), copy!("21", "4"),
            "br x15\n",
            "4:\n",
            series!(@pairs 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1),
            series!(@step "5"; "18" "19" "20" "21"; "0" "1" "16" "17"),
            "add x12, ", $at, ", x11\nstp q18, q19, [x12]\nstp q20, q21, [x12, #32]\n",
            "add x11, x11, #64\ncmp x11, x2\nb.lo 3b\n",
            "5:\n",
        )
    };
    (@pairs $($one:literal)*) => {
        concat!($(
            series!(@next $one), series!(@step "4"; "18" "19" "20" "21"; "0" "1" "16" "17"),
            series!(@next $one), series!(@step "4"; "0" "1" "16" "17"; "18" "19" "20" "21"),
        )*)
    };
    (@next $one:literal) => { "ld1r {{v4.2d}}, [x16], x17\n" };
    (@step $c:literal; $a:literal $b:literal $d:literal $e:literal; $k:literal $l:literal $m:literal $n:literal) => {
        concat!(
            copy!($a, $c), on!("fmla" $a, $k, "2"),
            copy!($b, $c), on!("fmla" $b, $l, "3"),
            copy!($d, $c), on!("fmla" $d, $m, "6"),
            copy!($e, $c), on!("fmla" $e, $n, "7"),
        )
    };
}

/// Two phases into v0. A share of a step of more than half a turn is taken as the sum of two and less its nearest whole
/// number.
macro_rules! phases {
    (near) => {
        concat!(
            phases!(@small),
            on!("fmla" "0", "17", "1"),
            on!("fadd" "0", "0", "16"),
            phases!(@others),
        )
    };
    (far) => {
        concat!(
            phases!(@small),
            on!("fmul" "2", "17", "1"),
            "fneg v3.2d, v2.2d\n",
            on!("fmla" "3", "17", "1"),
            on!("fadd" "0", "0", "3"),
            "frintn v3.2d, v2.2d\n",
            on!("fsub" "2", "2", "3"),
            on!("fadd" "2", "2", "16"),
            on!("fadd" "0", "0", "2"),
            phases!(@others),
        )
    };
    (@small) => {
        concat!(
            "ldr q1, [x2, x11]\nldr q2, [x3, x11]\nld1 {{v0.2d}}, [x4], x5\n",
            on!("fmla" "0", "18", "1"),
            on!("fmla" "0", "17", "2"),
        )
    };
    (@others) => { concat!("ld1 {{v2.2d}}, [x6], x7\n", on!("fadd" "0", "0", "2")) };
}

/// The sines of the two phases in v0 from their rows of the table, as on x86-64, times the gain.
macro_rules! sines {
    () => {
        concat!(
            on!("fadd" "1", "0", "19"),
            on!("fsub" "2", "1", "19"),
            on!("fsub" "0", "0", "2"),
            "fmov x13, d1\nmov x14, v1.d[1]\n",
            "and x13, x13, #127\nand x14, x14, #127\n",
            "add x13, x12, x13, lsl #5\nadd x14, x12, x14, lsl #5\n",
            "ldp q2, q3, [x13]\nldp q4, q5, [x14]\n",
            on!("zip1" "6", "2", "4"), // S
            on!("zip2" "2", "2", "4"),
            on!("zip1" "7", "3", "5"), // D
            on!("zip2" "3", "3", "5"),
            on!("fmul" "1", "0", "0"),
            copy!("4", "21"),
            on!("fmla" "4", "22", "1"),
            copy!("5", "20"),
            on!("fmla" "5", "4", "1"), // the cosine's polynomial
            copy!("4", "24"),
            on!("fmla" "4", "25", "1"),
            copy!("28", "23"),
            on!("fmla" "28", "4", "1"), // the sine's
            on!("fmla" "2", "3", "0"),
            on!("fmul" "5", "5", "6"),
            copy!("29", "6"),
            on!("fmla" "6", "7", "0"),
            on!("fsub" "29", "29", "6"),
            on!("fmls" "5", "29", "28"),
            on!("fmla" "29", "7", "0"),
            on!("fmla" "2", "5", "1"),
            on!("fadd" "2", "2", "29"),
            "ld1 {{v30.2d}}, [x8], x9\n",
            on!("fmul" "2", "2", "30"),
            on!("fmla" "2", "6", "30"),
            "str q2, [x10, x11]\n",
            "add x11, x11, #16\ncmp x11, x15\n",
        )
    };
}

/// With NEON, in one pass.
#[unsafe(naked)]
pub unsafe extern "C" fn neon(given: *const Outputs) {
    naked_asm!(
        "ldp x2, x1, [x0, #40]\nldr x3, [x0, #16]\n",
        "add x8, x1, #3072\nadd x4, x1, #2048\n",
        series!("80" "144"; "x8" "x9"),
        series!("64" "128"; "x4" "x5"),
        "mov x15, x2\n",
        "ldp x2, x3, [x0]\nldr x6, [x0, #24]\nldr x7, [x0, #136]\nlsl x7, x7, #4\nldr x10, [x0, #32]\nldr x12, [x0, #56]\n",
        "add x13, x0, #104\nld1r {{v16.2d}}, [x13]\nadd x13, x0, #112\nld1r {{v17.2d}}, [x13]\n",
        "add x13, x0, #120\nld1r {{v18.2d}}, [x13]\n",
        "ldr q19, [x12]\n",
        "ldr q22, [x12, #64]\nldr q21, [x12, #96]\nldr q20, [x12, #128]\n",
        "ldr q25, [x12, #160]\nldr q24, [x12, #192]\nldr q23, [x12, #224]\n",
        "add x12, x12, #256\n",
        "ldr x13, [x0, #96]\nmov x11, #0\ncbnz x13, 7f\n",
        ".p2align 4\n6:\n",
        phases!(near),
        sines!(),
        "b.lo 6b\nret\n",
        ".p2align 4\n7:\n",
        phases!(far),
        sines!(),
        "b.lo 7b\nret\n",
    )
}

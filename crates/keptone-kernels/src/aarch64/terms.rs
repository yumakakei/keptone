// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The next terms of an operator's waves ([`crate::terms::Waves::go_on`]), of four flows at a time.
//!
//! x0 is what the kernel is given, then the waves, and x1 the rows of the n-th terms. The products aⱼcₙ₋ⱼ, aⱼsₙ₋ⱼ, aₙ₋ⱼcⱼ and
//! aₙ₋ⱼsⱼ of each j below n/2 are a block of code, and a branch to the block of the largest j leaves out those that there are
//! not, as on x86-64.

use core::arch::naked_asm;
use core::mem::offset_of;

use super::super::GoOn;
use crate::terms::{Terms, Waves};

/// The blocks of j from 11 to 1: aⱼ is beside x0 and aₙ₋ⱼ beside x1, and the cosine's terms and the sine's beside x3, x4, x5 and
/// x6 in the same way. The sums are in v0 to v7.
macro_rules! blocks {
    ($($j:literal $label:literal)*) => {
        concat!($(
            $label, ":\n",
            "ldp q16, q17, [x0, #({row}*", $j, ")]\nldp q18, q19, [x1, #(-{row}*", $j, ")]\n",
            "ldp q20, q21, [x5, #(-{row}*", $j, ")]\nldp q22, q23, [x6, #(-{row}*", $j, ")]\n",
            "ldp q24, q25, [x3, #({row}*", $j, ")]\nldp q26, q27, [x4, #({row}*", $j, ")]\n",
            "fmla v0.2d, v16.2d, v20.2d\nfmla v1.2d, v17.2d, v21.2d\n",
            "fmla v2.2d, v16.2d, v22.2d\nfmla v3.2d, v17.2d, v23.2d\n",
            "fmla v4.2d, v18.2d, v24.2d\nfmla v5.2d, v19.2d, v25.2d\n",
            "fmla v6.2d, v18.2d, v26.2d\nfmla v7.2d, v19.2d, v27.2d\n",
        )*)
    };
}

/// A kernel for so many flows, in `$halves` rounds of four.
macro_rules! neon {
    ($(#[$about:meta])* $name:ident $flows:literal $halves:literal) => {
        $(#[$about])*
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name(given: *const GoOn) {
            naked_asm!(
                "ldp x7, x8, [x0, #8]\n", // the phases' terms, n
                "add x9, x0, #24\nld1r {{v28.2d}}, [x9]\nadd x9, x0, #32\nld1r {{v29.2d}}, [x9]\n", // 1/n, 2πn
                "ldr x0, [x0]\n",
                "mov x9, #{row}\nmul x10, x8, x9\nadd x1, x0, x10\nadd x2, x0, x10, lsr #1\n",
                "mov x9, #{cosines}\nadd x3, x0, x9\nadd x5, x1, x9\nadd x11, x2, x9\n",
                "mov x9, #{sines}\nadd x4, x0, x9\nadd x6, x1, x9\nadd x12, x2, x9\n",
                "mov x13, #{turned}\nadd x13, x0, x13\nmov x17, #{count}\nldr x17, [x0, x17]\n",
                "sub x9, x8, #1\nlsr x9, x9, #1\n",
                concat!("mov x10, #", $halves, "\n"),
                "2:\n",
                "movi v0.2d, #0\nmovi v1.2d, #0\nmovi v2.2d, #0\nmovi v3.2d, #0\n",
                "movi v4.2d, #0\nmovi v5.2d, #0\nmovi v6.2d, #0\nmovi v7.2d, #0\n",
                "tbnz x8, #0, 3f\n",
                "ldp q16, q17, [x2]\nldp q20, q21, [x11]\nldp q22, q23, [x12]\n",
                "fmul v0.2d, v16.2d, v20.2d\nfmul v1.2d, v17.2d, v21.2d\n",
                "fmul v2.2d, v16.2d, v22.2d\nfmul v3.2d, v17.2d, v23.2d\n",
                "3:\n",
                "cmp x9, #6\nb.lo 5f\nb.eq 26f\n",
                "cmp x9, #7\nb.eq 27f\ncmp x9, #8\nb.eq 28f\ncmp x9, #9\nb.eq 29f\ncmp x9, #10\nb.eq 30f\nb 31f\n",
                "5:\n",
                "cmp x9, #5\nb.eq 25f\ncmp x9, #4\nb.eq 24f\ncmp x9, #3\nb.eq 23f\ncmp x9, #2\nb.eq 22f\ncbnz x9, 21f\nb 4f\n",
                blocks!("11" "31" "10" "30" "9" "29" "8" "28" "7" "27" "6" "26" "5" "25" "4" "24" "3" "23" "2" "22" "1" "21"),
                "4:\n",
                "fadd v0.2d, v0.2d, v4.2d\nfadd v1.2d, v1.2d, v5.2d\nfadd v2.2d, v2.2d, v6.2d\nfadd v3.2d, v3.2d, v7.2d\n",
                "fmul v0.2d, v0.2d, v28.2d\nfmul v1.2d, v1.2d, v28.2d\nfmul v2.2d, v2.2d, v28.2d\nfmul v3.2d, v3.2d, v28.2d\n",
                "ldp q16, q17, [x7]\n",
                "ldp q18, q19, [x13]\nldp q20, q21, [x13, #{row}]\n",
                "fmla v0.2d, v16.2d, v20.2d\nfmla v1.2d, v17.2d, v21.2d\n", // the sine's
                "fneg v2.2d, v2.2d\nfneg v3.2d, v3.2d\n",
                "fmla v2.2d, v16.2d, v18.2d\nfmla v3.2d, v17.2d, v19.2d\n", // the cosine's
                "fmul v4.2d, v16.2d, v29.2d\nfmul v5.2d, v17.2d, v29.2d\n",
                "stp q4, q5, [x1]\nstp q2, q3, [x5]\nstp q0, q1, [x6]\n",
                "mov x14, #{gain}\nadd x14, x0, x14\nldp q16, q17, [x14]\n",
                "fmul v6.2d, v0.2d, v16.2d\nfmul v7.2d, v1.2d, v17.2d\n",
                // The gain's terms from the first one on with the sine's.
                "subs x15, x17, #1\nb.ls 6f\n",
                "cmp x15, x8\ncsel x15, x15, x8, ls\nsub x16, x6, #{row}\n",
                "5:\n",
                "add x14, x14, #{row}\nldp q16, q17, [x14]\nldp q20, q21, [x16]\nsub x16, x16, #{row}\n",
                "fmla v6.2d, v16.2d, v20.2d\nfmla v7.2d, v17.2d, v21.2d\n",
                "subs x15, x15, #1\nb.ne 5b\n",
                "6:\n",
                "mov x14, #{output}\nadd x14, x1, x14\nstp q6, q7, [x14]\n",
                // The other four, whose numbers stand 32 bytes on.
                "subs x10, x10, #1\nb.eq 7f\n",
                "add x0, x0, #32\nadd x1, x1, #32\nadd x2, x2, #32\nadd x3, x3, #32\nadd x4, x4, #32\n",
                "add x5, x5, #32\nadd x6, x6, #32\nadd x7, x7, #32\nadd x11, x11, #32\nadd x12, x12, #32\n",
                "add x13, x13, #32\nb 2b\n",
                "7:\n",
                "ret\n",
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

neon!(
    /// Of four flows.
    four 4 "1"
);
neon!(
    /// Of eight.
    eight 8 "2"
);

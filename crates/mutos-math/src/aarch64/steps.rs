// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the kernels for AArch64 are written with: instructions on vectors of two numbers, and the steps that several
//! functions share.
//!
//! As on x86-64, a kernel takes its values in batches, here of up to sixteen vectors, and a batch in several passes, each of
//! which goes over all its vectors and leaves in memory what the next one takes.
//!
//! x0 is the end of a batch's values, whose place the results take, and x1 how many bytes of values come after it; x2 the
//! numbers ([`Numbers`](crate::numbers::Numbers)); x7 to x12 the ends of six rows of memory of a batch's length each, and
//! x17 that of the second one, 8 bytes on; x6 how far the vector at hand lies from these ends, below 0, and x15 how far the
//! first one. x16 is a table, and x13 and x14 tell its rows. The kernel of both the sine and the cosine writes to x4 and x5.
//! v16 to v31 hold constants.

/// An instruction on three vectors, told by their numbers.
macro_rules! on {
    ($name:literal $d:literal, $a:literal, $b:literal) => {
        concat!($name, " v", $d, ".2d, v", $a, ".2d, v", $b, ".2d\n")
    };
}

/// One on two, one on two and a number of places, and one on the bits of two or three.
macro_rules! of {
    ($name:literal $d:literal, $a:literal) => {
        concat!($name, " v", $d, ".2d, v", $a, ".2d\n")
    };
}
macro_rules! shift {
    ($name:literal $d:literal, $a:literal, $n:literal) => {
        concat!($name, " v", $d, ".2d, v", $a, ".2d, #", $n, "\n")
    };
}
macro_rules! bits {
    ($name:literal $d:literal, $a:literal $(, $b:literal)?) => {
        concat!($name, " v", $d, ".16b, v", $a, ".16b" $(, ", v", $b, ".16b")?, "\n")
    };
}
macro_rules! copy {
    ($d:literal, $a:literal) => { bits!("mov" $d, $a) };
}

/// Constants into registers, each by its place among those of the numbers.
macro_rules! constants {
    ($($d:literal: $k:literal),+ $(,)?) => { concat!($("ldr q", $d, ", [x2, #32*", $k, "]\n"),+) };
}

/// The values at hand into a register, and results into their place.
macro_rules! values {
    ($d:literal) => {
        concat!("ldr q", $d, ", [x0, x6]\n")
    };
}
macro_rules! results {
    ($d:literal) => {
        concat!("str q", $d, ", [x0, x6]\n")
    };
}

/// A register into one of the rows of memory, and back.
macro_rules! row {
    (0) => {
        "x7"
    };
    (1) => {
        "x8"
    };
    (2) => {
        "x9"
    };
    (3) => {
        "x10"
    };
    (4) => {
        "x11"
    };
    (5) => {
        "x12"
    };
}
macro_rules! keep {
    ($row:tt, $a:literal) => {
        concat!("str q", $a, ", [", row!($row), ", x6]\n")
    };
}
macro_rules! take {
    ($d:literal, $row:tt) => {
        concat!("ldr q", $d, ", [", row!($row), ", x6]\n")
    };
}

/// A kernel: its first pass over a batch, and those after it. Where the first is followed by a constant in brackets, it has
/// gathered in v31 the largest numbers of 32 bits, and where one in the upper half of a lane is above the constant's, the
/// kernel ends before the batch. It gives back how many bytes of values are left.
macro_rules! in_passes {
    ($($both:ident)?; $first:expr $(, [$limit:literal])?; $($pass:expr),+ $(,)?) => {
        concat!(
            "add x7, x3, #256\nadd x8, x3, #512\nadd x9, x3, #768\nadd x10, x3, #1024\nadd x11, x3, #1280\n",
            "add x12, x3, #1536\nadd x17, x8, #8\n",
            "4:\n",
            "mov x15, #256\ncmp x1, x15\ncsel x15, x1, x15, lo\n",
            "add x0, x0, x15\nsub x1, x1, x15\n",
            $(in_passes!(@ $both),)?
            "neg x15, x15\nmov x6, x15\n",
            $first,
            "adds x6, x6, #16\nb.ne 2b\n",
            $(
                "ldr q30, [x2, #32*", $limit, "]\n",
                on!("cmgt" 31, 31, 30),
                "addp d31, v31.2d\nfmov x13, d31\ncbnz x13, 5f\n",
            )?
            $("mov x6, x15\n", $pass, "adds x6, x6, #16\nb.ne 2b\n",)+
            "cbnz x1, 4b\n",
            "mov x0, #0\nret\n",
            $("5:\nsub x0, x1, x15\nret\n", "// ", $limit, "\n",)?
        )
    };
    (@ both) => { "add x4, x4, x15\nadd x5, x5, x15\n" };
}

/// Where a pass's loop begins, after its constants.
macro_rules! pass {
    ($constants:expr; $($step:expr),+ $(,)?) => { concat!($constants, ".p2align 4\n2:\n", $($step),+) };
}

/// c₀ + c₁x + c₂x² + ⋯, the coefficients given from the last to the first, by their places among the numbers but for the
/// last, which is in a register. `$p` and `$q` take turns, and the sum ends in `$p`.
macro_rules! horner {
    ($p:literal $q:literal of $x:literal; $last:literal [$a:literal $b:literal $c:literal $d:literal $e:literal $f:literal]) => {
        concat!(horner!($p $q of $x; $last [$a $b $c $d]), horner!($p $q of $x; $p [$e $f]))
    };
    ($p:literal $q:literal of $x:literal; $last:literal [$a:literal $b:literal $c:literal $d:literal]) => {
        concat!(horner!($p $q of $x; $last [$a $b]), horner!($p $q of $x; $p [$c $d]))
    };
    ($p:literal $q:literal of $x:literal; $last:literal [$a:literal $b:literal $c:literal]) => {
        concat!(horner!($p $q of $x; $last [$a]), horner!($p $q of $x; $p [$b $c]))
    };
    ($p:literal $q:literal of $x:literal; $last:literal [$a:literal $b:literal]) => {
        concat!(horner!($q $p of $x; $last [$a]), horner!($p $q of $x; $q [$b]))
    };
    ($p:literal $q:literal of $x:literal; $last:literal [$a:literal]) => {
        concat!(constants!($p: $a), on!("fmla" $p, $last, $x))
    };
}

/// `$hi`, a + bc rounded, and `$lo`, what that leaves (`parts::fused_sum`).
macro_rules! fused_sum {
    ($hi:literal $lo:literal = $a:literal + $b:literal * $c:literal) => {
        concat!(
            copy!($hi, $a),
            on!("fmla" $hi, $b, $c),
            on!("fsub" $lo, $a, $hi),
            on!("fmla" $lo, $b, $c),
        )
    };
}

/// The two columns of the table at x16 at the rows that the lowest seven bits of the lanes of row 1 tell.
macro_rules! rows_of_two {
    ($first:literal $second:literal; $t:literal) => {
        concat!(
            "ldrb w13, [x8, x6]\nldrb w14, [x17, x6]\n",
            "and x13, x13, #127\nand x14, x14, #127\n",
            "ldr q", $first, ", [x16, x13, lsl #4]\nldr q", $t, ", [x16, x14, lsl #4]\n",
            on!("zip2" $second, $first, $t),
            on!("zip1" $first, $first, $t),
        )
    };
}

/// The four columns of a table of four, or the first three, at the rows in x13 and x14, `$more` bytes on.
macro_rules! rows_of_four {
    ($a:literal $b:literal $c:literal $d:literal, $more:literal; $t:literal $u:literal) => {
        concat!(
            "ldp q", $a, ", q", $c, ", [x13, #", $more, "]\nldp q", $t, ", q", $u, ", [x14, #", $more, "]\n",
            on!("zip2" $b, $a, $t),
            on!("zip1" $a, $a, $t),
            on!("zip2" $d, $c, $u),
            on!("zip1" $c, $c, $u),
        )
    };
    ($a:literal $b:literal $c:literal, $more:literal; $t:literal $u:literal) => {
        concat!(
            "ldp q", $a, ", q", $c, ", [x13, #", $more, "]\nldp q", $t, ", q", $u, ", [x14, #", $more, "]\n",
            on!("zip2" $b, $a, $t),
            on!("zip1" $a, $a, $t),
            on!("zip1" $c, $c, $u),
        )
    };
}

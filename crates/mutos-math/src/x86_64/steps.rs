// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the kernels for x86-64 are written with: instructions on vectors of 256 bits or of 512, and the steps that several
//! functions share. One text serves both widths, `ymm` with AVX2 and FMA and `zmm` with AVX-512.
//!
//! A kernel takes its values in batches of up to eight vectors, and a batch in several passes, each of which goes over all
//! its vectors and leaves in memory what the next one takes. In one pass, what waits for the numbers of a table would fill
//! the processor's schedulers, while units that could compute stand idle.
//!
//! rdi is the end of a batch's values, whose place the results take, and rsi how many bytes of values come after it; rdx
//! the numbers ([`Numbers`](crate::numbers::Numbers)); rcx the end of the first of six rows of memory of a batch's
//! length each; and r8 how far the vector at hand lies from these ends, below 0. rax, r9, r10 and r11 tell rows of a table.

/// An instruction on registers of the vectors `$v`, told by their numbers. The last may be a constant in brackets, told by
/// its place among those of the numbers.
macro_rules! on {
    ($v:ident $name:literal $d:literal, $a:literal, $b:literal) => {
        concat!(
            $name,
            " ",
            stringify!($v),
            $d,
            ", ",
            stringify!($v),
            $a,
            ", ",
            stringify!($v),
            $b,
            "\n"
        )
    };
    (ymm $name:literal $d:literal, $a:literal, [$k:literal]) => {
        concat!($name, " ymm", $d, ", ymm", $a, ", [rdx + 32*", $k, "]\n")
    };
    (zmm $name:literal $d:literal, $a:literal, [$k:literal]) => {
        concat!(
            $name,
            " zmm",
            $d,
            ", zmm",
            $a,
            ", qword ptr [rdx + 32*",
            $k,
            "]{{1to8}}\n"
        )
    };
}

/// A shift by `$n` places.
macro_rules! shift {
    ($v:ident $name:literal $d:literal, $a:literal, $n:literal) => {
        concat!($name, " ", stringify!($v), $d, ", ", stringify!($v), $a, ", ", $n, "\n")
    };
}

/// A register or a constant, copied.
macro_rules! copy {
    ($v:ident $d:literal, $a:literal) => {
        concat!("vmovapd ", stringify!($v), $d, ", ", stringify!($v), $a, "\n")
    };
    ($v:ident $d:literal, [$k:literal]) => {
        concat!("vbroadcastsd ", stringify!($v), $d, ", [rdx + 32*", $k, "]\n")
    };
}

/// Several constants, each into a register.
macro_rules! constants {
    ($v:ident $($d:literal: $k:literal),+ $(,)?) => { concat!($(copy!($v $d, [$k])),+) };
}

/// The values at hand into a register, and results into their place.
macro_rules! values {
    ($v:ident $d:literal) => {
        concat!("vmovupd ", stringify!($v), $d, ", [rdi + r8]\n")
    };
}
macro_rules! results {
    ($v:ident $d:literal) => {
        concat!("vmovupd [rdi + r8], ", stringify!($v), $d, "\n")
    };
}

/// A register into one of the rows of memory, and back.
macro_rules! keep {
    (ymm $row:literal, $a:literal) => {
        concat!("vmovapd [rcx + r8 + 256*", $row, "], ymm", $a, "\n")
    };
    (zmm $row:literal, $a:literal) => {
        concat!("vmovapd [rcx + r8 + 512*", $row, "], zmm", $a, "\n")
    };
}
macro_rules! take {
    (ymm $d:literal, $row:literal) => {
        concat!("vmovapd ymm", $d, ", [rcx + r8 + 256*", $row, "]\n")
    };
    (zmm $d:literal, $row:literal) => {
        concat!("vmovapd zmm", $d, ", [rcx + r8 + 512*", $row, "]\n")
    };
}

/// A kernel: its first pass over a batch, and those after it. Where the first is followed by a constant in brackets, it has
/// gathered in register 15 the largest numbers of 32 bits, and where one in the upper half of a lane is above the
/// constant's, the kernel ends before the batch. It gives back how many bytes of values are left.
///
/// The kernel of `both` the sine and the cosine takes r8 and r9 as where the results go, in rbx and rbp.
macro_rules! in_passes {
    ($v:ident $($both:ident)?; $first:expr $(, [$limit:literal])?; $($pass:expr),+ $(,)?) => {
        concat!(
            "add rcx, ", span!($v), "\n",
            in_passes!(@begin $v $($both)?),
            "4:\n",
            "mov eax, ", span!($v), "\ncmp rsi, rax\ncmovb rax, rsi\n",
            "add rdi, rax\nsub rsi, rax\n",
            in_passes!(@next $($both)?),
            "neg rax\nmov [rcx + 5*", span!($v), "], rax\nmov r8, rax\n",
            $first,
            "add r8, ", width!($v), "\njnz 2b\n",
            $(above!($v 15, $limit),)?
            $(
                "mov r8, [rcx + 5*", span!($v), "]\n",
                $pass,
                "add r8, ", width!($v), "\njnz 2b\n",
            )+
            "test rsi, rsi\njnz 4b\n",
            "xor eax, eax\n",
            in_passes!(@end $v $($both)?),
            $("5:\n", "sub rsi, [rcx + 5*", span!($v), "]\nmov rax, rsi\nvzeroupper\nret\n", "# ", $limit, "\n",)?
        )
    };
    (@begin $v:ident) => { "" };
    (@begin $v:ident both) => {
        concat!(
            "mov [rcx + 5*", span!($v), " + 8], rbx\nmov [rcx + 5*", span!($v), " + 16], rbp\n",
            "mov rbx, r8\nmov rbp, r9\n",
        )
    };
    (@next) => { "" };
    (@next both) => { "add rbx, rax\nadd rbp, rax\n" };
    (@end $v:ident) => { "vzeroupper\nret\n" };
    (@end $v:ident both) => {
        concat!(
            "mov rbx, [rcx + 5*", span!($v), " + 8]\nmov rbp, [rcx + 5*", span!($v), " + 16]\nvzeroupper\nret\n",
        )
    };
}

/// How many bytes a vector has, and how many a batch.
macro_rules! width {
    (ymm) => {
        "32"
    };
    (zmm) => {
        "64"
    };
}
macro_rules! span {
    (ymm) => {
        "256"
    };
    (zmm) => {
        "512"
    };
}

/// Where a pass's loop begins, after its constants.
macro_rules! pass {
    ($constants:expr; $($step:expr),+ $(,)?) => { concat!($constants, ".p2align 5\n2:\n", $($step),+) };
}

/// On to `5:` where a register has a number in the upper halves of its lanes above that of a constant.
macro_rules! above {
    (ymm $a:literal, $k:literal) => {
        concat!(
            "vpcmpgtd ymm",
            $a,
            ", ymm",
            $a,
            ", [rdx + 32*",
            $k,
            "]\nvmovmskpd eax, ymm",
            $a,
            "\ntest eax, eax\njnz 5f\n"
        )
    };
    (zmm $a:literal, $k:literal) => {
        concat!(
            "vpcmpgtq k1, zmm",
            $a,
            ", qword ptr [rdx + 32*",
            $k,
            "]{{1to8}}\nkortestb k1, k1\njnz 5f\n"
        )
    };
}

/// x less the nearest whole number, in place; `$t` takes that number.
macro_rules! within_a_turn {
    (ymm $x:literal, $t:literal) => {
        concat!("vroundpd ymm", $t, ", ymm", $x, ", 8\n", on!(ymm "vsubpd" $x, $x, $t))
    };
    (zmm $x:literal, $t:literal) => {
        concat!("vrndscalepd zmm", $t, ", zmm", $x, ", 8\n", on!(zmm "vsubpd" $x, $x, $t))
    };
}

/// c₀ + c₁x + c₂x² + ⋯, the coefficients given from the last to the first.
macro_rules! horner {
    ($v:ident $p:literal of $x:literal; $last:tt $($c:tt)+) => {
        concat!(copy!($v $p, $last), $(on!($v "vfmadd213pd" $p, $x, $c),)+)
    };
}

/// `$hi`, a + bc rounded, and `$lo`, what that leaves (`parts::fused_sum`).
macro_rules! fused_sum {
    ($v:ident $hi:literal $lo:literal = $a:literal + $b:literal * $c:tt) => {
        concat!(
            copy!($v $hi, $a),
            on!($v "vfmadd231pd" $hi, $b, $c),
            on!($v "vsubpd" $lo, $a, $hi),
            on!($v "vfmadd231pd" $lo, $b, $c),
        )
    };
}

/// The places of the rows of a table for four lanes from the `$at`th on, from the row of memory `$row`, where the vector
/// lies that has them: units that read memory have time to spare, and those that take a vector apart are those that compute.
macro_rules! places {
    // In the lowest byte, as a multiple of 2, for rows of two numbers.
    ($v:ident byte $row:literal, $at:literal) => { places!(@ $v "byte", $row, $at, "0", "") };
    // In the lowest 16 bits, for rows of four.
    ($v:ident word $row:literal, $at:literal) => { places!(@ $v "word", $row, $at, "0", "") };
    // From bit 45 on, for rows of four, as the first bits of a mantissa.
    ($v:ident mantissa $row:literal, $at:literal) => {
        places!(@ $v "word", $row, $at, "5", "and eax, 0xFE0\nand r9d, 0xFE0\nand r10d, 0xFE0\nand r11d, 0xFE0\n")
    };
    // In the upper 32 bits, in bytes.
    ($v:ident dword $row:literal, $at:literal) => {
        concat!(
            "mov eax, [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 4]\n",
            "mov r9d, [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 12]\n",
            "mov r10d, [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 20]\n",
            "mov r11d, [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 28]\n",
        )
    };
    (@ $v:ident $size:literal, $row:literal, $at:literal, $byte:literal, $mask:literal) => {
        concat!(
            "movzx eax, ", $size, " ptr [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + ", $byte, "]\n",
            "movzx r9d, ", $size, " ptr [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 8 + ", $byte, "]\n",
            "movzx r10d, ", $size, " ptr [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 16 + ", $byte, "]\n",
            "movzx r11d, ", $size, " ptr [rcx + r8 + ", $row, "*", span!($v), " + 8*", $at, " + 24 + ", $byte, "]\n",
            $mask,
        )
    };
}

/// Two numbers of each of four rows, in the lower lanes and the upper ones of two vectors of 256 bits.
macro_rules! halves {
    ($a:literal $b:literal, $scale:literal, $table:literal, $more:literal) => {
        concat!(
            "vmovupd xmm",
            $a,
            ", [rdx + rax*",
            $scale,
            " + ",
            $table,
            " + ",
            $more,
            "]\n",
            "vmovupd xmm",
            $b,
            ", [rdx + r9*",
            $scale,
            " + ",
            $table,
            " + ",
            $more,
            "]\n",
            "vinsertf128 ymm",
            $a,
            ", ymm",
            $a,
            ", [rdx + r10*",
            $scale,
            " + ",
            $table,
            " + ",
            $more,
            "], 1\n",
            "vinsertf128 ymm",
            $b,
            ", ymm",
            $b,
            ", [rdx + r11*",
            $scale,
            " + ",
            $table,
            " + ",
            $more,
            "], 1\n",
        )
    };
}

/// The two columns of the table of powers at the rows whose places are the lowest bytes of a row of memory.
macro_rules! rows_of_two {
    (ymm $first:literal $second:literal, $row:literal; $t:literal) => {
        concat!(
            places!(ymm byte $row, 0),
            halves!($first $t, 8, "2304", 0),
            on!(ymm "vunpckhpd" $second, $first, $t),
            on!(ymm "vunpcklpd" $first, $first, $t),
        )
    };
    (zmm $first:literal $second:literal, $row:literal; $t:literal) => {
        concat!(
            places!(zmm byte $row, 0),
            halves!($first $t, 8, "2304", 0),
            places!(zmm byte $row, 4),
            "vinsertf64x2 zmm", $first, ", zmm", $first, ", [rdx + rax*8 + 2304], 2\n",
            "vinsertf64x2 zmm", $t, ", zmm", $t, ", [rdx + r9*8 + 2304], 2\n",
            "vinsertf64x2 zmm", $first, ", zmm", $first, ", [rdx + r10*8 + 2304], 3\n",
            "vinsertf64x2 zmm", $t, ", zmm", $t, ", [rdx + r11*8 + 2304], 3\n",
            on!(zmm "vunpckhpd" $second, $first, $t),
            on!(zmm "vunpcklpd" $first, $first, $t),
        )
    };
}

/// The four columns of a table of four, or the first three of them, at the rows whose places are in a row of memory, as
/// `places!` says; with vectors of 256 bits, `again` takes the places that were found last.
macro_rules! rows_of_four {
    (ymm $a:literal $b:literal $c:literal $d:literal, $how:ident $row:literal $table:literal; $t:literal) => {
        concat!(
            rows_of_four!(@ $a $b, $how $row $table; $t),
            halves!($c $t, 1, $table, 16),
            on!(ymm "vunpckhpd" $d, $c, $t),
            on!(ymm "vunpcklpd" $c, $c, $t),
        )
    };
    (ymm $a:literal $b:literal $c:literal, $how:ident $row:literal $table:literal; $t:literal $u:literal) => {
        concat!(
            rows_of_four!(@ $a $b, $how $row $table; $t),
            halves!($c $t, 1, $table, 16),
            on!(ymm "vunpcklpd" $c, $c, $t),
        )
    };
    (@ $a:literal $b:literal, $how:ident $row:literal $table:literal; $t:literal) => {
        concat!(
            rows_of_four!(@places $how $row),
            halves!($a $t, 1, $table, 0),
            on!(ymm "vunpckhpd" $b, $a, $t),
            on!(ymm "vunpcklpd" $a, $a, $t),
        )
    };
    (@places again $row:literal) => { "" };
    (@places $how:ident $row:literal) => { places!(ymm $how $row, 0) };
    (zmm $a:literal $b:literal $c:literal $d:literal, $how:ident $row:literal $table:literal; $t:literal) => {
        concat!(
            rows_of_four!(@@ $a $b $c $d, $how $row $table; $t),
            "vshuff64x2 zmm", $d, ", zmm", $b, ", zmm", $c, ", 0xDD\n",
            "vshuff64x2 zmm", $b, ", zmm", $b, ", zmm", $c, ", 0x88\n",
            "vshuff64x2 zmm", $c, ", zmm", $t, ", zmm", $a, ", 0xDD\n",
            "vshuff64x2 zmm", $a, ", zmm", $t, ", zmm", $a, ", 0x88\n",
        )
    };
    (zmm $a:literal $b:literal $c:literal, $how:ident $row:literal $table:literal; $t:literal $u:literal) => {
        concat!(
            rows_of_four!(@@ $a $b $c $u, $how $row $table; $t),
            "vshuff64x2 zmm", $b, ", zmm", $b, ", zmm", $c, ", 0x88\n",
            "vshuff64x2 zmm", $c, ", zmm", $t, ", zmm", $a, ", 0xDD\n",
            "vshuff64x2 zmm", $a, ", zmm", $t, ", zmm", $a, ", 0x88\n",
        )
    };
    (@@ $a:literal $b:literal $c:literal $d:literal, again $row:literal $table:literal; $t:literal) => {
        rows_of_four!(@@ $a $b $c $d, word $row $table; $t)
    };
    // The odd columns of rows 0 to 3 end in `$b`, those of 4 to 7 in `$c`, and the even ones in `$t` and `$a`.
    (@@ $a:literal $b:literal $c:literal $d:literal, $how:ident $row:literal $table:literal; $t:literal) => {
        concat!(
            places!(zmm $how $row, 0),
            "vmovupd ymm", $b, ", [rdx + rax + ", $table, "]\n",
            "vmovupd ymm", $a, ", [rdx + r9 + ", $table, "]\n",
            "vinsertf64x4 zmm", $b, ", zmm", $b, ", [rdx + r10 + ", $table, "], 1\n",
            "vinsertf64x4 zmm", $a, ", zmm", $a, ", [rdx + r11 + ", $table, "], 1\n",
            places!(zmm $how $row, 4),
            "vmovupd ymm", $c, ", [rdx + rax + ", $table, "]\n",
            "vmovupd ymm", $d, ", [rdx + r9 + ", $table, "]\n",
            "vinsertf64x4 zmm", $c, ", zmm", $c, ", [rdx + r10 + ", $table, "], 1\n",
            "vinsertf64x4 zmm", $d, ", zmm", $d, ", [rdx + r11 + ", $table, "], 1\n",
            on!(zmm "vunpcklpd" $t, $b, $a),
            on!(zmm "vunpckhpd" $b, $b, $a),
            on!(zmm "vunpcklpd" $a, $c, $d),
            on!(zmm "vunpckhpd" $c, $c, $d),
        )
    };
}

/// The numbers by which `sums_of_rows!` puts together what two vectors have of four rows, in the order in which it reads d
/// from the memory: the parts that d does not multiply and those that it does, into registers 13 and 14.
macro_rules! orders {
    () => {
        concat!(
            "mov rax, 0x0B0A030209080100\nvmovq xmm13, rax\nvpmovzxbq zmm13, xmm13\n",
            "mov rax, 0x0F0E07060D0C0504\nvmovq xmm14, rax\nvpmovzxbq zmm14, xmm14\n",
        )
    };
}

/// For the rows of a hyperbolic function whose places are in row 1, vectors of 512 bits: with `$rows`, c, the value and the
/// slope into 2, 3 and 4, and the slope's half, where the rows have one, into 5; with `$terms`, the coefficients, all eight
/// of a row by one read, two rows side by side: those of d², d⁶, d³ and d⁷ of each two into 16, 18, 20 and 22, and those of
/// d⁴, d⁸, d⁵ and d⁹ into 17, 19, 21 and 23.
macro_rules! rows_of_both {
    ($([$rows:literal $($half:ident)?])? $([[$terms:literal]])?) => {
        concat!(
            places!(zmm dword 1, 0),
            $(rows_of_both!(@ 2 3, $rows),)?
            $(rows_of_both!(@@ 24 25 26 27, $terms),)?
            places!(zmm dword 1, 4),
            $(rows_of_both!(@ 4 5, $rows),)?
            $(rows_of_both!(@@ 28 29 30 31, $terms), rows_of_both!(@@@ 24 25 26 27 28 29 30 31),)?
            $(
                on!(zmm "vunpcklpd" 8, 2, 3),
                on!(zmm "vunpckhpd" 9, 2, 3),
                on!(zmm "vunpcklpd" 10, 4, 5),
                on!(zmm "vunpckhpd" 11, 4, 5),
                "vshuff64x2 zmm2, zmm8, zmm10, 0x88\nvshuff64x2 zmm3, zmm8, zmm10, 0xDD\n",
                $(rows_of_both!($half),)?
                "vshuff64x2 zmm4, zmm9, zmm11, 0xDD\n",
            )?
        )
    };
    (half) => { "vshuff64x2 zmm5, zmm9, zmm11, 0x88\n" };
    (@ $a:literal $b:literal, $rows:literal) => {
        concat!(
            "vmovupd ymm", $a, ", [rdx + rax + ", $rows, "]\nvmovupd ymm", $b, ", [rdx + r9 + ", $rows, "]\n",
            "vinsertf64x4 zmm", $a, ", zmm", $a, ", [rdx + r10 + ", $rows, "], 1\n",
            "vinsertf64x4 zmm", $b, ", zmm", $b, ", [rdx + r11 + ", $rows, "], 1\n",
        )
    };
    (@@ $a:literal $b:literal $c:literal $d:literal, $terms:literal) => {
        concat!(
            "vmovupd zmm", $a, ", [rdx + rax*2 + ", $terms, "]\nvmovupd zmm", $b, ", [rdx + r9*2 + ", $terms, "]\n",
            "vmovupd zmm", $c, ", [rdx + r10*2 + ", $terms, "]\nvmovupd zmm", $d, ", [rdx + r11*2 + ", $terms, "]\n",
        )
    };
    (@@@ $a:literal $b:literal $c:literal $d:literal $e:literal $f:literal $g:literal $h:literal) => {
        concat!(
            on!(zmm "vunpcklpd" 16, $a, $b), on!(zmm "vunpckhpd" 17, $a, $b),
            on!(zmm "vunpcklpd" 18, $c, $d), on!(zmm "vunpckhpd" 19, $c, $d),
            on!(zmm "vunpcklpd" 20, $e, $f), on!(zmm "vunpckhpd" 21, $e, $f),
            on!(zmm "vunpcklpd" 22, $g, $h), on!(zmm "vunpckhpd" 23, $g, $h),
        )
    };
}

/// For rows whose coefficients are c₀, c₂, c₄, c₆ and c₁, c₃, c₅, c₇, and d and its square s in 0 and 1:
/// c₀ + c₁d + s(c₂ + c₃d) and c₄ + c₅d + s(c₆ + c₇d), as 0 and 2; registers 1, 6 and 7 stay.
///
/// With vectors of 256 bits, the products with d are taken in the order of the rows, before the lanes take the place of
/// these; d and s are in rows 2 and 3 of the memory too, from which a lane is taken several times over, and the places of the
/// rows still in their registers.
macro_rules! pairs_of_rows {
    ($terms:literal) => {
        concat!(
            "vbroadcastsd ymm8, [rcx + r8 + 2*256]\nvbroadcastsd ymm9, [rcx + r8 + 2*256 + 8]\n",
            "vbroadcastsd ymm10, [rcx + r8 + 2*256 + 16]\nvbroadcastsd ymm11, [rcx + r8 + 2*256 + 24]\n",
            "vmovupd ymm2, [rdx + rax*2 + ", $terms, " + 32]\nvfmadd213pd ymm8, ymm2, [rdx + rax*2 + ", $terms, "]\n",
            "vmovupd ymm3, [rdx + r9*2 + ", $terms, " + 32]\nvfmadd213pd ymm9, ymm3, [rdx + r9*2 + ", $terms, "]\n",
            "vmovupd ymm4, [rdx + r10*2 + ", $terms, " + 32]\nvfmadd213pd ymm10, ymm4, [rdx + r10*2 + ", $terms, "]\n",
            "vmovupd ymm5, [rdx + r11*2 + ", $terms, " + 32]\nvfmadd213pd ymm11, ymm5, [rdx + r11*2 + ", $terms, "]\n",
            on!(ymm "vunpcklpd" 2, 8, 9),
            on!(ymm "vunpckhpd" 8, 8, 9),
            on!(ymm "vunpcklpd" 3, 10, 11),
            on!(ymm "vunpckhpd" 10, 10, 11),
            // The squares of two lanes, twice.
            "vbroadcastf128 ymm4, [rcx + r8 + 3*256]\nvbroadcastf128 ymm5, [rcx + r8 + 3*256 + 16]\n",
            on!(ymm "vfmadd231pd" 2, 8, 4),
            on!(ymm "vfmadd231pd" 3, 10, 5),
            "vinsertf128 ymm0, ymm2, xmm3, 1\nvperm2f128 ymm2, ymm2, ymm3, 0x31\n",
        )
    };
}

/// The same sums with vectors of 512 bits, of the coefficients as `rows_of_both!` leaves them, whose products with s come
/// first: they lie so that s is needed two lanes at a time, and two rows are put side by side within the lanes of 128 bits,
/// for which processors have more units than for shuffles across them.
///
/// `by_shuffles` takes the lanes of d and s from their registers, and `by_reads` from rows 2 and 3 of the memory, with the
/// numbers of `orders!`: a pass before has to have written them, long enough ago.
macro_rules! sums_of_rows {
    (by_shuffles) => {
        concat!(
            sums_of_rows!(@ 16 17 "vshuff64x2 zmm12, zmm1, zmm1, 0x00"),
            sums_of_rows!(@ 18 19 "vshuff64x2 zmm12, zmm1, zmm1, 0x55"),
            sums_of_rows!(@ 20 21 "vshuff64x2 zmm12, zmm1, zmm1, 0xAA"),
            sums_of_rows!(@ 22 23 "vshuff64x2 zmm12, zmm1, zmm1, 0xFF"),
            "vshuff64x2 zmm2, zmm16, zmm18, 0x44\nvshuff64x2 zmm8, zmm16, zmm18, 0xEE\n",
            "vshuff64x2 zmm3, zmm20, zmm22, 0x44\nvshuff64x2 zmm10, zmm20, zmm22, 0xEE\n",
            "vshuff64x2 zmm4, zmm0, zmm0, 0x50\nvshuff64x2 zmm5, zmm0, zmm0, 0xFA\n",
            on!(zmm "vfmadd231pd" 2, 8, 4),
            on!(zmm "vfmadd231pd" 3, 10, 5),
            "vshuff64x2 zmm0, zmm2, zmm3, 0x88\nvshuff64x2 zmm2, zmm2, zmm3, 0xDD\n",
        )
    };
    (by_reads) => {
        concat!(
            sums_of_rows!(@ 16 17 "vbroadcastf64x2 zmm12, [rcx + r8 + 3*512]"),
            sums_of_rows!(@ 18 19 "vbroadcastf64x2 zmm12, [rcx + r8 + 3*512 + 16]"),
            sums_of_rows!(@ 20 21 "vbroadcastf64x2 zmm12, [rcx + r8 + 3*512 + 32]"),
            sums_of_rows!(@ 22 23 "vbroadcastf64x2 zmm12, [rcx + r8 + 3*512 + 48]"),
            copy!(zmm 2, 13),
            on!(zmm "vpermi2pd" 2, 16, 18),
            on!(zmm "vpermt2pd" 16, 14, 18),
            copy!(zmm 3, 13),
            on!(zmm "vpermi2pd" 3, 20, 22),
            on!(zmm "vpermt2pd" 20, 14, 22),
            "vbroadcastf64x4 zmm4, [rcx + r8 + 2*512]\nvbroadcastf64x4 zmm5, [rcx + r8 + 2*512 + 32]\n",
            on!(zmm "vfmadd231pd" 2, 16, 4),
            on!(zmm "vfmadd231pd" 3, 20, 5),
            "vshuff64x2 zmm0, zmm2, zmm3, 0x44\nvshuff64x2 zmm2, zmm2, zmm3, 0xEE\n",
        )
    };
    // The coefficients of a lower power, and those of the one two above it times s, whose lanes this brings.
    (@ $a:literal $b:literal $lanes:literal) => { concat!($lanes, "\n", on!(zmm "vfmadd231pd" $a, $b, 12)) };
}

/// `$a` where a vector is above a constant, and `$b` elsewhere, into `$d`; or, `zero`, where it is 0.
macro_rules! where_ {
    (ymm $d:literal = $x:literal above [$k:literal]; $a:literal, $b:literal; $t:literal) => {
        concat!(
            "vcmppd ymm", $t, ", ymm", $x, ", [rdx + 32*", $k, "], 14\n",
            "vblendvpd ymm", $d, ", ymm", $b, ", ymm", $a, ", ymm", $t, "\n",
        )
    };
    (zmm $d:literal = $x:literal above [$k:literal]; $a:literal, $b:literal; $t:literal) => {
        concat!(
            "vcmppd k1, zmm", $x, ", qword ptr [rdx + 32*", $k, "]{{1to8}}, 14\n",
            "vblendmpd zmm", $d, "{{k1}}, zmm", $b, ", zmm", $a, "\n",
        )
    };
    (ymm $d:literal = $x:literal zero; $a:literal, $b:literal; $t:literal) => {
        concat!(
            on!(ymm "vxorpd" $t, $t, $t),
            "vcmppd ymm", $t, ", ymm", $x, ", ymm", $t, ", 0\n",
            "vblendvpd ymm", $d, ", ymm", $b, ", ymm", $a, ", ymm", $t, "\n",
        )
    };
    (zmm $d:literal = $x:literal zero; $a:literal, $b:literal; $t:literal) => {
        concat!(
            on!(zmm "vxorpd" $t, $t, $t),
            "vcmppd k1, zmm", $x, ", zmm", $t, ", 0\n",
            "vblendmpd zmm", $d, "{{k1}}, zmm", $b, ", zmm", $a, "\n",
        )
    };
}

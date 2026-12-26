// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The functions of signals as kernels for x86-64, each in one text for vectors of 256 bits and of 512 (`steps`): the
//! operations of the portable forms on the same tables.
//!
//! The tables lie 2304, 4352 and 8448 bytes on among the numbers. Row 1 of the memory always has the places of a table's
//! rows.

/// 2^(n/128) for n of the first pass, twice which is in row 1: `$s` rounded, and `$t` how much more it is relatively.
macro_rules! power {
    ($v:ident $s:literal $t:literal; $u:literal) => {
        concat!(
            rows_of_two!($v $s $t, 1; $u),
            take!($v $u, 1),
            shift!($v "vpsllq" $u, $u, 44),
            on!($v "vpaddq" $s, $s, $u),
        )
    };
}

/// The exponentials' second pass: s + s·p, p = r times the rate, or r itself, + r²·q(r) + t, r in row 0.
macro_rules! grown {
    ($v:ident $rate:tt; [$a:literal $b:literal $c:literal $d:literal]) => {
        pass!(constants!($v 11: $a, 12: $b, 13: $c, 14: $d);
            take!($v 0, 0),
            power!($v 4 5; 3),
            horner!($v 6 of 0; 11 12 13 14),
            on!($v "vmulpd" 7, 0, 0),
            on!($v "vfmadd213pd" 6, 7, 5),
            grown!(@ $v $rate),
            on!($v "vfmadd213pd" 6, 4, 4),
            results!($v 6))
    };
    (@ $v:ident itself) => { on!($v "vaddpd" 6, 6, 0) };
    (@ $v:ident $rate:tt) => { on!($v "vfmadd231pd" 6, 0, $rate) };
}

/// The larger, in register 15, of its numbers of 32 bits and those of a vector.
macro_rules! gather {
    ($v:ident $a:literal) => { on!($v "vpmaxsd" 15, 15, $a) };
}

/// x = n/128 + r, r and twice n into rows 0 and 1; 0 has x, and 8 the shift.
macro_rules! split_in_steps {
    ($v:ident) => {
        concat!(
            on!($v "vaddpd" 1, 0, 8),
            on!($v "vsubpd" 2, 1, 8),
            on!($v "vsubpd" 0, 0, 2),
            on!($v "vpaddq" 1, 1, 1),
            keep!($v 0, 0),
            keep!($v 1, 1),
        )
    };
}

/// 2ˣ.
macro_rules! exp2 {
    ($v:ident) => {
        in_passes!($v;
            pass!(constants!($v 8: 0, 10: 2, 15: 4);
                values!($v 0), on!($v "vandpd" 1, 0, 10), gather!($v 1), split_in_steps!($v)), [7];
            grown!($v [8]; [12 11 10 9]))
    };
}

/// A power in steps that are no power of 2: how many steps 1 is, a step in two parts, and what the second pass takes.
macro_rules! in_other_steps {
    ($v:ident $limit:literal; $per:literal $step:literal $rest:literal; $($grown:tt)+) => {
        in_passes!($v;
            pass!(constants!($v 8: 1, 10: 2, 12: $per, 13: $step, 14: $rest, 15: 4);
                values!($v 0),
                on!($v "vandpd" 1, 0, 10),
                gather!($v 1),
                copy!($v 1, 12),
                on!($v "vfmadd213pd" 1, 0, 8),
                on!($v "vsubpd" 2, 1, 8),
                on!($v "vfnmadd231pd" 0, 2, 13),
                on!($v "vfnmadd231pd" 0, 2, 14),
                on!($v "vpaddq" 1, 1, 1),
                keep!($v 0, 0),
                keep!($v 1, 1)), [$limit];
            grown!($v $($grown)+))
    };
}
macro_rules! exp {
    ($v:ident) => { in_other_steps!($v 13; 14 15 16; itself; [20 19 18 17]) };
}
macro_rules! db_to_gain {
    ($v:ident) => { in_other_steps!($v 21; 22 23 24; [25]; [29 28 27 26]) };
}

/// 2ˣ − 1.
macro_rules! exp2m1 {
    ($v:ident) => {
        in_passes!($v;
            pass!(constants!($v 8: 0, 10: 30, 15: 4);
                // The larger of −60 and each value, and NaN for NaN, which is the second operand.
                concat!("vmaxpd ", stringify!($v), "0, ", stringify!($v), "10, [rdi + r8]\n"),
                gather!($v 0),
                split_in_steps!($v)), [31];
            pass!(constants!($v 8: 33, 9: 34, 10: 35, 11: 36, 12: 8, 13: 32, 14: 5, 15: 37);
                take!($v 0, 0),
                power!($v 4 5; 3),
                // r ln 2 as 2 and what that leaves, with the terms of the table's rest and of r² on, as 3.
                on!($v "vmulpd" 2, 0, 12),
                copy!($v 3, 0),
                on!($v "vfmsub213pd" 3, 12, 2),
                on!($v "vfmadd231pd" 3, 0, 13),
                on!($v "vfmadd231pd" 3, 5, 2),
                on!($v "vaddpd" 3, 3, 5),
                horner!($v 6 of 0; 15 11 10 9 8),
                on!($v "vmulpd" 7, 0, 0),
                on!($v "vfmadd231pd" 3, 6, 7),
                // s − 1 as 7 and 6.
                on!($v "vsubpd" 7, 4, 14),
                on!($v "vaddpd" 6, 7, 14),
                on!($v "vsubpd" 6, 4, 6),
                fused_sum!($v 0 1 = 7 + 4 * 2),
                on!($v "vaddpd" 1, 1, 6),
                on!($v "vfmadd231pd" 1, 4, 3),
                on!($v "vaddpd" 0, 0, 1),
                results!($v 0)))
    };
}

/// The constants of the logarithms' first step (`place!`).
macro_rules! places_of_logarithms {
    ($v:ident) => { constants!($v 10: 40, 12: 41, 13: 42, 14: 43) };
}

/// Where the positive normal number `$x` lies: its bits less those of the first mantissa into row 1, its exponent into
/// row 2, and that in its place as `$e`; `$t` is lost.
macro_rules! place {
    ($v:ident $x:literal; $e:literal $t:literal) => {
        concat!(
            on!($v "vpsubq" $t, $x, 10),
            keep!($v 1, $t),
            on!($v "vandpd" $e, $t, 12),
            shift!($v "vpsrlq" $t, $t, 52),
            on!($v "vxorpd" $t, $t, 13),
            on!($v "vsubpd" $t, $t, 14),
            keep!($v 2, $t),
        )
    };
}

/// The logarithms' first pass: the mantissas into row 0.
macro_rules! mantissas {
    ($v:ident) => {
        pass!(concat!(places_of_logarithms!($v), constants!($v 8: 38, 15: 4));
            values!($v 0),
            on!($v "vpaddq" 1, 0, 8),
            gather!($v 1),
            place!($v 0; 2 1),
            on!($v "vpsubq" 0, 0, 2),
            keep!($v 0, 0))
    };
}

/// The constants of `logarithm!`: a row's rest times r and the polynomial.
macro_rules! constants_of_logarithms {
    ($v:ident) => { constants!($v 8: 5, 9: 47, 10: 48, 11: 49, 12: 50, 13: 51, 14: 52, 15: 44) };
}

/// K + r log₂ e + (r²·q(r) + what the sum and r leave), K in `$k`, r in `$r` and what it leaves, if anything, in `$s`, and a
/// row's rest in `$l`: the first two terms into `$hi`, and the others into `$lo`.
macro_rules! logarithm {
    ($v:ident $hi:literal $lo:literal = $k:literal $l:literal $r:literal $($s:literal)?; $t:literal $u:literal) => {
        concat!(
            fused_sum!($v $hi $lo = $k + $r * 15),
            on!($v "vaddpd" $lo, $lo, $l),
            $(on!($v "vfmadd231pd" $lo, $s, 15),)?
            on!($v "vfmadd231pd" $lo, $r, [45]),
            horner!($v $t of $r; 14 13 12 11 10 9 [46]),
            on!($v "vmulpd" $u, $r, $r),
            on!($v "vfmadd231pd" $lo, $t, $u),
        )
    };
}

/// log₂ of the mantissas and their exponents, as 2 and 3.
macro_rules! log2_parts {
    ($v:ident) => {
        concat!(
            rows_of_four!($v 3 4 5, mantissa 1 "4352"; 6 16),
            take!($v 0, 0),
            on!($v "vfmsub213pd" 0, 5, 8),
            take!($v 1, 2),
            on!($v "vaddpd" 1, 1, 3),
            logarithm!($v 2 3 = 1 4 0; 5 6),
        )
    };
}

/// log₂ x.
macro_rules! log2 {
    ($v:ident) => {
        in_passes!($v; mantissas!($v), [39];
            pass!(constants_of_logarithms!($v); log2_parts!($v), on!($v "vaddpd" 2, 2, 3), results!($v 2)))
    };
}

/// 20 log₁₀ x.
macro_rules! gain_to_db {
    ($v:ident) => {
        in_passes!($v; mantissas!($v), [39];
            pass!(constants_of_logarithms!($v);
                log2_parts!($v),
                scaled!($v 4 5 = 2 3 * [53] [54]),
                results!($v 4)))
    };
}

/// A sum of two parts, `$a` and `$b`, times a constant in two parts, rounded, into `$d`.
macro_rules! scaled {
    ($v:ident $d:literal $t:literal = $a:literal $b:literal * $c:tt $rest:tt) => {
        concat!(
            on!($v "vmulpd" $d, $a, $c),
            copy!($v $t, $a),
            on!($v "vfmsub132pd" $t, $d, $c),
            on!($v "vfmadd231pd" $t, $a, $rest),
            on!($v "vfmadd231pd" $t, $b, $c),
            on!($v "vaddpd" $d, $d, $t),
        )
    };
}

/// 1 + x of 0 as its rounded sum s and what that leaves, into rows 0 and 3, and where s lies (`place!`), the exponent in its
/// place into row 4; 8 has 1, and 1 is left with s.
macro_rules! one_more {
    ($v:ident) => {
        concat!(
            on!($v "vaddpd" 1, 0, 8),
            on!($v "vsubpd" 2, 1, 8),
            on!($v "vsubpd" 2, 0, 2),
            keep!($v 0, 1),
            keep!($v 3, 2),
            place!($v 1; 2 3),
            keep!($v 4, 2),
        )
    };
}

/// log₂ of the sums of `one_more!`, as 1 and 2.
macro_rules! log2_of_one_more {
    ($v:ident) => {
        concat!(
            rows_of_four!($v 4 5 6, mantissa 1 "4352"; 7 16),
            take!($v 0, 4),
            on!($v "vpsubq" 6, 6, 0),
            take!($v 1, 0),
            on!($v "vfmsub213pd" 1, 6, 8),
            take!($v 0, 2),
            on!($v "vaddpd" 0, 0, 4),
            take!($v 2, 3),
            fused_sum!($v 3 4 = 1 + 6 * 2),
            logarithm!($v 1 2 = 0 5 3 4; 6 7),
        )
    };
}

/// log₂(1 + x).
macro_rules! log2p1 {
    ($v:ident) => {
        in_passes!($v;
            pass!(concat!(places_of_logarithms!($v), constants!($v 8: 5, 9: 55, 15: 4));
                values!($v 0),
                one_more!($v),
                on!($v "vpaddq" 1, 1, 9),
                gather!($v 1)), [56];
            pass!(constants_of_logarithms!($v);
                log2_of_one_more!($v), on!($v "vaddpd" 1, 1, 2), results!($v 1)))
    };
}

/// The phases' first pass: what is left beside a row into row 0, and the rows' places into row 1.
macro_rules! turned {
    ($v:ident $($half:literal)?) => {
        pass!(constants!($v 8: 70);
            values!($v 0),
            within_a_turn!($v 0, 1),
            $(on!($v "vmulpd" 0, 0, [$half]),)?
            on!($v "vaddpd" 1, 0, 8),
            on!($v "vsubpd" 2, 1, 8),
            on!($v "vsubpd" 0, 0, 2),
            shift!($v "vpsllq" 1, 1, 5),
            keep!($v 0, 0),
            keep!($v 1, 1))
    };
}

/// The sine at a row, whose numbers S, its second part, D and its second part are in `$s` to `$e`, and x beside it, in 0:
/// `$s`, and `$l` the rest. 1 has the square of x, and 6 and 7 the polynomials of the sine and the cosine.
macro_rules! sine {
    ($v:ident $s:literal $l:literal $d:literal $e:literal; $t:literal) => {
        concat!(
            on!($v "vfmadd231pd" $l, $e, 0),
            on!($v "vmulpd" $e, 7, $s),
            copy!($v $t, $s),
            on!($v "vfmadd231pd" $s, $d, 0),
            // −D·x, but for what the sum's rounding leaves.
            on!($v "vsubpd" $t, $t, $s),
            on!($v "vfnmadd231pd" $e, $t, 6),
            on!($v "vfmadd231pd" $t, $d, 0),
            on!($v "vfmadd231pd" $l, $e, 1),
            on!($v "vaddpd" $l, $l, $t),
        )
    };
}

/// The sine or, a quarter of a turn on, the cosine.
macro_rules! of_a_turn {
    ($v:ident $table:literal) => {
        in_passes!($v; turned!($v);
            pass!(constants!($v 8: 65, 9: 64, 10: 63, 11: 68, 12: 67, 13: 66);
                take!($v 0, 0),
                rows_of_four!($v 2 3 4 5, word 1 $table; 6),
                on!($v "vmulpd" 1, 0, 0),
                horner!($v 6 of 1; 8 9 10),
                horner!($v 7 of 1; 11 12 13),
                sine!($v 2 3 4 5; 14),
                on!($v "vaddpd" 2, 2, 3),
                results!($v 2)))
    };
}
macro_rules! sin2pi {
    ($v:ident) => { of_a_turn!($v "8448") };
}
macro_rules! cos2pi {
    ($v:ident) => { of_a_turn!($v "9472") };
}

/// The sine and the cosine as 2 and 3, and 9 and 10.
macro_rules! sine_and_cosine {
    ($v:ident) => {
        concat!(
            take!($v 0, 0),
            rows_of_four!($v 2 3 4 5, word 1 "8448"; 6),
            rows_of_four!($v 9 10 11 12, again 1 "9472"; 6),
            on!($v "vmulpd" 1, 0, 0),
            horner!($v 6 of 1; 13 14 [63]),
            horner!($v 7 of 1; 15 [67] [66]),
            sine!($v 2 3 4 5; 8),
            sine!($v 9 10 11 12; 8),
        )
    };
}
macro_rules! constants_of_both {
    ($v:ident) => { constants!($v 13: 65, 14: 64, 15: 68) };
}

/// Both at once.
macro_rules! sin_cos_2pi {
    ($v:ident) => {
        in_passes!($v both; turned!($v);
            pass!(constants_of_both!($v);
                sine_and_cosine!($v),
                on!($v "vaddpd" 2, 2, 3),
                on!($v "vaddpd" 9, 9, 10),
                concat!("vmovupd [rbx + r8], ", stringify!($v), "2\nvmovupd [rbp + r8], ", stringify!($v), "9\n")))
    };
}

/// The quotient of `$n` and `$d`, each with a second part, into `$y`, rounded, with its rest times `$d` in `$r` and the
/// inverse of `$d` in `$i`; 8 has 1.
macro_rules! quotient {
    ($v:ident $y:literal $r:literal $i:literal = $n:literal $n_lo:literal / $d:literal $d_lo:literal) => {
        concat!(
            on!($v "vdivpd" $i, 8, $d),
            on!($v "vmulpd" $y, $n, $i),
            copy!($v $r, $n),
            on!($v "vfnmadd231pd" $r, $y, $d),
            on!($v "vaddpd" $r, $r, $n_lo),
            on!($v "vfnmadd231pd" $r, $y, $d_lo),
        )
    };
}

/// tan πx.
macro_rules! tanpi {
    ($v:ident) => {
        in_passes!($v; turned!($v 69);
            pass!(constants_of_both!($v);
                sine_and_cosine!($v), keep!($v 0, 2), keep!($v 2, 3), keep!($v 3, 9), keep!($v 4, 10)),
            pass!(constants!($v 8: 5);
                take!($v 2, 0),
                take!($v 3, 2),
                take!($v 9, 3),
                take!($v 10, 4),
                on!($v "vaddpd" 4, 9, 10),
                on!($v "vsubpd" 5, 4, 9),
                on!($v "vsubpd" 5, 10, 5),
                quotient!($v 0 1 6 = 2 3 / 4 5),
                on!($v "vfmadd213pd" 1, 6, 0),
                // Where the cosine is 0, the quotient is infinite, and what is left of it no number.
                where_!($v 0 = 4 zero; 0, 1; 7),
                results!($v 0)))
    };
}

/// A hyperbolic function: its first pass, which leaves the arguments in row 0 and in row 1 the places of their rows, 32 bytes
/// each, and what its last one takes and ends with.
///
/// Vectors of 256 bits take d = a − c in a pass of its own, so that what waits for it does not fill the schedulers. Those of
/// 512, whose coefficients come eight at a time, take one pass for all the rest where a processor has two units for
/// shuffles, as AMD's do. Intel's have one, and gain by polynomials `apart`, in a pass of their own, which reads the lanes
/// of d and its square from the memory, where the pass before left them, in place of shuffling them.
macro_rules! hyperbolic {
    (ymm $([$limit:literal])?; $first:expr; $rows:literal $terms:literal $($half:ident)?; $constants:expr; $($last:expr),+) => {
        in_passes!(ymm; $first $(, [$limit])?;
            pass!(""; differences!($rows $($half)?)),
            pass!($constants; by_rows!(ymm $rows $terms $($half)?), $($last),+))
    };
    (zmm $([$limit:literal])?; $first:expr; $rows:literal $terms:literal $($half:ident)?; $constants:expr; $($last:expr),+) => {
        in_passes!(zmm; $first $(, [$limit])?;
            pass!($constants; by_rows!(zmm $rows $terms $($half)?), $($last),+))
    };
    (zmm apart $([$limit:literal])?; $first:expr; $rows:literal $terms:literal $($half:ident)?; $constants:expr; $($last:expr),+) => {
        in_passes!(zmm; $first $(, [$limit])?;
            pass!(""; rows_of_both!([$rows $($half)?]), by_rows!(@first $($half)?),
                keep!(zmm 2, 0), keep!(zmm 3, 1), keep!(zmm 4, 6), keep!(zmm 5, 7)),
            pass!(concat!(orders!(), $constants); rows_of_both!([[$terms]]), take!(zmm 1, 3), sums_of_rows!(by_reads),
                on!(zmm "vmulpd" 4, 1, 1),
                on!(zmm "vfmadd231pd" 0, 2, 4),
                "vfmadd213pd zmm0, zmm1, [rcx + r8 + 5*512]\nvaddpd zmm0, zmm0, [rcx + r8 + 4*512]\n",
                $($last),+))
    };
}

/// d = a − c of a row 0 and the rows of row 1, and its square, into rows 2 and 3; and into row 4, where the rows have a `half`,
/// this times d.
macro_rules! differences {
    ($rows:literal $($half:ident)?) => {
        concat!(
            places!(ymm dword 1, 0),
            halves!(2 3, 1, $rows, 0),
            $(differences!(@ $half),)?
            on!(ymm "vunpcklpd" 2, 2, 3),
            take!(ymm 0, 0),
            on!(ymm "vsubpd" 0, 0, 2),
            on!(ymm "vmulpd" 1, 0, 0),
            keep!(ymm 2, 0),
            keep!(ymm 3, 1),
            $(differences!(@@ $half),)?
        )
    };
    (@ half) => { on!(ymm "vunpckhpd" 4, 2, 3) };
    (@@ half) => { concat!(on!(ymm "vmulpd" 4, 4, 0), keep!(ymm 4, 4)) };
}

/// f(c) + f′(c)·d + d²·q(d) of a row, the first two terms as a rounded sum and what that leaves, into register 0. Where the
/// rows are those of ln cosh x, the slope has a `half` of d more, which is 0 in all of them but the first.
macro_rules! by_rows {
    (ymm $rows:literal $terms:literal $($half:ident)?) => {
        concat!(
            places!(ymm dword 1, 0),
            halves!(2 3, 1, $rows, 16),
            on!(ymm "vunpckhpd" 4, 2, 3),
            on!(ymm "vunpcklpd" 3, 2, 3),
            take!(ymm 0, 2),
            take!(ymm 1, 3),
            $(by_rows!(@ymm $half),)?
            fused_sum!(ymm 6 7 = 3 + 4 * 0),
            pairs_of_rows!($terms),
            by_rows!(@ ymm),
        )
    };
    (zmm $rows:literal $terms:literal $($half:ident)?) => {
        concat!(
            rows_of_both!([$rows $($half)?] [[$terms]]),
            by_rows!(@first $($half)?),
            sums_of_rows!(by_shuffles),
            by_rows!(@ zmm),
        )
    };
    // d and its square into 0 and 1, and the sum of the first two terms and what it leaves into 6 and 7.
    (@first $($half:ident)?) => {
        concat!(
            take!(zmm 0, 0),
            on!(zmm "vsubpd" 0, 0, 2),
            $(by_rows!(@zmm $half),)?
            on!(zmm "vmulpd" 1, 0, 0),
            fused_sum!(zmm 6 7 = 3 + 4 * 0),
        )
    };
    (@ymm half) => { "vaddpd ymm4, ymm4, [rcx + r8 + 4*256]\n" };
    (@zmm half) => { on!(zmm "vfmadd231pd" 4, 5, 0) };
    (@ $v:ident) => {
        concat!(
            on!($v "vmulpd" 4, 1, 1),
            on!($v "vfmadd231pd" 0, 2, 4),
            on!($v "vfmadd213pd" 0, 1, 7),
            on!($v "vaddpd" 0, 0, 6),
        )
    };
}

/// tanh x: `|x|`, or 20, and its row by 1/4 more; NaN has the last row, and stays itself.
macro_rules! tanh {
    ($v:ident $($apart:ident)?) => {
        hyperbolic!($v $($apart)?;
            pass!(constants!($v 8: 57, 9: 58, 10: 2, 11: 59);
                values!($v 0),
                on!($v "vandpd" 0, 0, 10),
                // Each gives its second operand where one is NaN.
                on!($v "vminpd" 1, 0, 8),
                on!($v "vminpd" 0, 8, 0),
                on!($v "vaddpd" 1, 1, 9),
                on!($v "vpmaddwd" 1, 1, 11),
                keep!($v 0, 0),
                keep!($v 1, 1));
            "13600 - 32*0x3FD0" "16832 - 64*0x3FD0";
            constants!($v 15: 3);
            signed!($v),
            results!($v 0))
    };
}

/// The sign of the value, by its bit in register 15, to that in register 0, which has none.
macro_rules! signed {
    (ymm) => { concat!(values!(ymm 1), on!(ymm "vandpd" 1, 1, 15), on!(ymm "vorpd" 0, 0, 1)) };
    (zmm) => { "vpternlogq zmm0, zmm15, [rdi + r8], 0xF8\n" };
}

/// ln cosh x: `|x|`, and its row by the same, but no less than the first row has nor more than the last.
macro_rules! ln_cosh {
    ($v:ident $($apart:ident)?) => {
        hyperbolic!($v $($apart)? [62];
            pass!(constants!($v 8: 60, 9: 61, 10: 2, 11: 59, 15: 4);
                values!($v 0),
                on!($v "vandpd" 0, 0, 10),
                gather!($v 0),
                on!($v "vmaxpd" 1, 0, 8),
                on!($v "vminpd" 1, 1, 9),
                on!($v "vpmaddwd" 1, 1, 11),
                keep!($v 0, 0),
                keep!($v 1, 1));
            "33728 - 32*0x3F9F" "23296 - 64*0x3F9F" half;
            "";
            results!($v 0))
    };
}

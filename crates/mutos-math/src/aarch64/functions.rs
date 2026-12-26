// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The functions of signals as kernels for AArch64 (`steps`): the operations of the portable forms on the same tables.
//!
//! The tables lie 2304, 4352 and 8448 bytes on among the numbers. Row 1 of the memory always has the numbers whose bits
//! tell a table's rows.

/// The table at so many bytes among the numbers, into x16.
macro_rules! table {
    ($bytes:literal) => {
        concat!("mov x16, #", $bytes, "\nadd x16, x2, x16\n")
    };
}

/// 2^(n/128) for n in the lowest bits of the numbers in row 1: `$s` rounded, and `$t` how much more it is relatively.
macro_rules! power {
    ($s:literal $t:literal; $u:literal) => {
        concat!(
            rows_of_two!($s $t; $u),
            take!($u, 1),
            shift!("shl" $u, $u, 45),
            on!("add" $s, $s, $u),
        )
    };
}

/// The exponentials' second pass: s + s·p, p = r times the rate, or r itself, + r²·q(r) + t, r in row 0.
macro_rules! grown {
    ($rate:tt; $last:literal [$($c:literal)+]) => {
        pass!(concat!(table!(2304), constants!(16: $last), grown!(@constant $rate));
            take!(0, 0),
            power!(4 5; 3),
            horner!(6 2 of 0; 16 [$($c)+]),
            on!("fmul" 7, 0, 0),
            on!("fmla" 5, 6, 7),
            grown!(@ $rate),
            on!("fmla" 4, 4, 5),
            results!(4))
    };
    (@constant itself) => { "" };
    (@constant $rate:literal) => { constants!(17: $rate) };
    (@ itself) => { on!("fadd" 5, 5, 0) };
    (@ $rate:literal) => { on!("fmla" 5, 0, 17) };
}

/// The larger, in v31, of its numbers of 32 bits and those of a vector.
macro_rules! gather {
    ($a:literal) => {
        concat!("smax v31.4s, v31.4s, v", $a, ".4s\n")
    };
}

/// x = n/128 + r, r and a number with n in its lowest bits into rows 0 and 1; 0 has x, and 16 the shift.
macro_rules! split_in_steps {
    () => {
        concat!(
            on!("fadd" 1, 0, 16),
            on!("fsub" 2, 1, 16),
            on!("fsub" 0, 0, 2),
            keep!(0, 0),
            keep!(1, 1),
        )
    };
}

/// 2ˣ.
macro_rules! exp2 {
    () => {
        in_passes!(;
            pass!(constants!(16: 0, 31: 4); values!(0), of!("fabs" 1, 0), gather!(1), split_in_steps!()), [7];
            grown!(8; 12 [11 10 9]))
    };
}

/// A power in steps that are no power of 2: how many steps 1 is, a step in two parts, and what the second pass takes.
macro_rules! in_other_steps {
    ($limit:literal; $per:literal $step:literal $rest:literal; $($grown:tt)+) => {
        in_passes!(;
            pass!(constants!(16: 1, 17: $per, 18: $step, 19: $rest, 31: 4);
                values!(0),
                of!("fabs" 1, 0),
                gather!(1),
                copy!(1, 16),
                on!("fmla" 1, 0, 17),
                on!("fsub" 2, 1, 16),
                on!("fmls" 0, 2, 18),
                on!("fmls" 0, 2, 19),
                keep!(0, 0),
                keep!(1, 1)), [$limit];
            grown!($($grown)+))
    };
}
macro_rules! exp {
    () => { in_other_steps!(13; 14 15 16; itself; 20 [19 18 17]) };
}
macro_rules! db_to_gain {
    () => { in_other_steps!(21; 22 23 24; 25; 29 [28 27 26]) };
}

/// 2ˣ − 1.
macro_rules! exp2m1 {
    () => {
        in_passes!(;
            pass!(constants!(16: 0, 17: 30, 31: 4);
                values!(0),
                on!("fmax" 0, 0, 17),
                gather!(0),
                split_in_steps!()), [31];
            pass!(concat!(table!(2304), constants!(16: 37, 17: 8, 18: 32, 19: 5));
                take!(0, 0),
                power!(4 5; 3),
                // r ln 2 as 2, and what that leaves, with the terms of the table's rest and of r² on, as 5; 3 has its opposite.
                on!("fmul" 2, 0, 17),
                copy!(3, 2),
                on!("fmls" 3, 0, 17),
                on!("fmls" 3, 0, 18),
                on!("fmls" 3, 5, 2),
                on!("fsub" 5, 5, 3),
                horner!(6 3 of 0; 16 [36 35 34 33]),
                on!("fmul" 7, 0, 0),
                on!("fmla" 5, 6, 7),
                // s − 1 as 7 and 6.
                on!("fsub" 7, 4, 19),
                on!("fadd" 6, 7, 19),
                on!("fsub" 6, 4, 6),
                fused_sum!(0 1 = 7 + 4 * 2),
                on!("fadd" 1, 1, 6),
                on!("fmla" 1, 4, 5),
                on!("fadd" 0, 0, 1),
                results!(0)))
    };
}

/// The constants of the logarithms' first step (`place!`).
macro_rules! places_of_logarithms {
    () => { constants!(20: 40, 21: 41) };
}

/// Where the positive normal number `$x` lies: its bits less those of the first mantissa into row 1, its exponent into
/// row 2, and that in its place as `$e`; `$t` is lost.
macro_rules! place {
    ($x:literal; $e:literal $t:literal) => {
        concat!(
            on!("sub" $t, $x, 20),
            keep!(1, $t),
            bits!("and" $e, $t, 21),
            shift!("sshr" $t, $t, 52),
            of!("scvtf" $t, $t),
            keep!(2, $t),
        )
    };
}

/// The logarithms' first pass: the mantissas into row 0.
macro_rules! mantissas {
    () => {
        pass!(concat!(places_of_logarithms!(), constants!(16: 38, 31: 4));
            values!(0),
            on!("add" 1, 0, 16),
            gather!(1),
            place!(0; 2 1),
            on!("sub" 0, 0, 2),
            keep!(0, 0))
    };
}

/// The constants of `logarithm!` and the table: log₂ e, its rest and the polynomial's last coefficient.
macro_rules! constants_of_logarithms {
    () => { concat!(table!(4352), constants!(16: 44, 17: 45, 18: 52)) };
}

/// The rows of the logarithms' table that row 1 tells, by its bits from 45 on.
macro_rules! rows_of_logarithms {
    ($log:literal $rest:literal $c:literal; $t:literal $u:literal) => {
        concat!(
            "ldr x13, [x8, x6]\nldr x14, [x17, x6]\n",
            "ubfx x13, x13, #45, #7\nubfx x14, x14, #45, #7\n",
            "add x13, x16, x13, lsl #5\nadd x14, x16, x14, lsl #5\n",
            rows_of_four!($log $rest $c, 0; $t $u),
        )
    };
}

/// K + r log₂ e + (r²·q(r) + what the sum and r leave), K in `$k`, r in `$r` and what it leaves, if anything, in `$s`, and a
/// row's rest in `$l`: the first two terms into `$hi`, and the others into `$lo`.
macro_rules! logarithm {
    ($hi:literal $lo:literal = $k:literal $l:literal $r:literal $($s:literal)?; $t:literal $u:literal) => {
        concat!(
            fused_sum!($hi $lo = $k + $r * 16),
            on!("fadd" $lo, $lo, $l),
            $(on!("fmla" $lo, $s, 16),)?
            on!("fmla" $lo, $r, 17),
            horner!($t $u of $r; 18 [51 50 49 48 47 46]),
            on!("fmul" $u, $r, $r),
            on!("fmla" $lo, $t, $u),
        )
    };
}

/// log₂ of the mantissas and their exponents, as 2 and 3.
macro_rules! log2_parts {
    () => {
        concat!(
            rows_of_logarithms!(3 4 5; 6 7),
            take!(1, 0),
            constants!(0: 71),
            on!("fmla" 0, 1, 5),
            take!(1, 2),
            on!("fadd" 1, 1, 3),
            logarithm!(2 3 = 1 4 0; 5 6),
        )
    };
}

/// log₂ x.
macro_rules! log2 {
    () => {
        in_passes!(; mantissas!(), [39];
            pass!(constants_of_logarithms!(); log2_parts!(), on!("fadd" 2, 2, 3), results!(2)))
    };
}

/// A sum of two parts, `$a` and `$b`, times a constant in two parts, rounded, into `$d`.
macro_rules! scaled {
    ($d:literal $t:literal = $a:literal $b:literal * $c:literal $rest:literal) => {
        concat!(
            on!("fmul" $d, $a, $c),
            // The opposite of what that leaves, and of the smaller products.
            copy!($t, $d),
            on!("fmls" $t, $a, $c),
            on!("fmls" $t, $a, $rest),
            on!("fmls" $t, $b, $c),
            on!("fsub" $d, $d, $t),
        )
    };
}

/// 20 log₁₀ x.
macro_rules! gain_to_db {
    () => {
        in_passes!(; mantissas!(), [39];
            pass!(concat!(constants_of_logarithms!(), constants!(19: 53, 20: 54));
                log2_parts!(),
                scaled!(4 5 = 2 3 * 19 20),
                results!(4)))
    };
}

/// 1 + x of 0 as its rounded sum s and what that leaves, into rows 0 and 3, and where s lies (`place!`), the exponent in its
/// place into row 4; 16 has 1, and 1 is left with s.
macro_rules! one_more {
    () => {
        concat!(
            on!("fadd" 1, 0, 16),
            on!("fsub" 2, 1, 16),
            on!("fsub" 2, 0, 2),
            keep!(0, 1),
            keep!(3, 2),
            place!(1; 2 3),
            keep!(4, 2),
        )
    };
}

/// log₂ of the sums of `one_more!`, as 1 and 2.
macro_rules! log2_of_one_more {
    () => {
        concat!(
            rows_of_logarithms!(4 5 6; 7 0),
            take!(0, 4),
            on!("sub" 6, 6, 0),
            take!(0, 0),
            constants!(1: 71),
            on!("fmla" 1, 0, 6),
            take!(0, 2),
            on!("fadd" 0, 0, 4),
            take!(2, 3),
            fused_sum!(3 4 = 1 + 6 * 2),
            logarithm!(1 2 = 0 5 3 4; 6 7),
        )
    };
}

/// log₂(1 + x).
macro_rules! log2p1 {
    () => {
        in_passes!(;
            pass!(concat!(places_of_logarithms!(), constants!(16: 5, 17: 55, 31: 4));
                values!(0),
                one_more!(),
                on!("add" 1, 1, 17),
                gather!(1)), [56];
            pass!(constants_of_logarithms!();
                log2_of_one_more!(), on!("fadd" 1, 1, 2), results!(1)))
    };
}

/// The phases' first pass: what is left beside a row into row 0, and a number that tells the row into row 1.
macro_rules! turned {
    ($($half:literal)?) => {
        pass!(constants!(16: 70 $(, 17: $half)?);
            values!(0),
            of!("frintn" 1, 0),
            on!("fsub" 0, 0, 1),
            $(turned!(@ $half),)?
            on!("fadd" 1, 0, 16),
            on!("fsub" 2, 1, 16),
            on!("fsub" 0, 0, 2),
            keep!(0, 0),
            keep!(1, 1))
    };
    (@ $half:literal) => { on!("fmul" 0, 0, 17) };
}

/// The rows that row 1 tells, by its lowest eight bits.
macro_rules! rows_of_turns {
    () => {
        concat!(
            "ldrb w13, [x8, x6]\nldrb w14, [x17, x6]\n",
            "add x13, x16, x13, lsl #5\nadd x14, x16, x14, lsl #5\n",
        )
    };
}

/// The sine at a row, whose numbers S, its second part, D and its second part are in `$s` to `$e`, and x beside it, in 0:
/// `$s`, and `$l` the rest. 1 has the square of x, and 6 and 7 the polynomials of the sine and the cosine.
macro_rules! sine {
    ($s:literal $l:literal $d:literal $e:literal; $t:literal) => {
        concat!(
            on!("fmla" $l, $e, 0),
            on!("fmul" $e, 7, $s),
            copy!($t, $s),
            on!("fmla" $s, $d, 0),
            // −D·x, but for what the sum's rounding leaves.
            on!("fsub" $t, $t, $s),
            on!("fmls" $e, $t, 6),
            on!("fmla" $t, $d, 0),
            on!("fmla" $l, $e, 1),
            on!("fadd" $l, $l, $t),
        )
    };
}

/// The polynomials of the sine and the cosine in the square of x, 1, as 6 and 7.
macro_rules! polynomials_of_turns {
    ($t:literal) => {
        concat!(horner!(6 $t of 1; 16 [64 63]), horner!(7 $t of 1; 17 [67 66]))
    };
}

/// The sine or, a quarter of a turn on, the cosine.
macro_rules! of_a_turn {
    ($more:literal) => {
        in_passes!(; turned!();
            pass!(concat!(table!(8960), constants!(16: 65, 17: 68));
                take!(0, 0),
                rows_of_turns!(),
                rows_of_four!(2 3 4 5, $more; 6 7),
                on!("fmul" 1, 0, 0),
                polynomials_of_turns!(18),
                sine!(2 3 4 5; 18),
                on!("fadd" 2, 2, 3),
                results!(2)))
    };
}
macro_rules! sin2pi {
    () => {
        of_a_turn!("-512")
    };
}
macro_rules! cos2pi {
    () => {
        of_a_turn!("512")
    };
}

/// The sine and the cosine as 2 and 3, and 20 and 21.
macro_rules! sine_and_cosine {
    () => {
        concat!(
            take!(0, 0),
            rows_of_turns!(),
            rows_of_four!(2 3 4 5, "-512"; 6 7),
            rows_of_four!(20 21 22 23, "512"; 6 7),
            on!("fmul" 1, 0, 0),
            polynomials_of_turns!(18),
            sine!(2 3 4 5; 18),
            sine!(20 21 22 23; 18),
        )
    };
}

/// Both at once.
macro_rules! sin_cos_2pi {
    () => {
        in_passes!(both; turned!();
            pass!(concat!(table!(8960), constants!(16: 65, 17: 68));
                sine_and_cosine!(),
                on!("fadd" 2, 2, 3),
                on!("fadd" 20, 20, 21),
                "str q2, [x4, x6]\nstr q20, [x5, x6]\n"))
    };
}

/// The quotient of `$n` and `$d`, each with a second part, into `$y`, rounded, with its rest times `$d` in `$r` and the
/// inverse of `$d` in `$i`; 16 has 1.
macro_rules! quotient {
    ($y:literal $r:literal $i:literal = $n:literal $n_lo:literal / $d:literal $d_lo:literal) => {
        concat!(
            on!("fdiv" $i, 16, $d),
            on!("fmul" $y, $n, $i),
            copy!($r, $n),
            on!("fmls" $r, $y, $d),
            on!("fadd" $r, $r, $n_lo),
            on!("fmls" $r, $y, $d_lo),
        )
    };
}

/// tan πx.
macro_rules! tanpi {
    () => {
        in_passes!(; turned!(69);
            pass!(concat!(table!(8960), constants!(16: 65, 17: 68));
                sine_and_cosine!(), keep!(0, 2), keep!(2, 3), keep!(3, 20), keep!(4, 21)),
            pass!(constants!(16: 5);
                take!(2, 0),
                take!(3, 2),
                take!(6, 3),
                take!(7, 4),
                on!("fadd" 4, 6, 7),
                on!("fsub" 5, 4, 6),
                on!("fsub" 5, 7, 5),
                quotient!(0 1 6 = 2 3 / 4 5),
                // Where the cosine is 0, the quotient is infinite, and what is left of it no number.
                concat!("fcmeq v7.2d, v4.2d, #0.0\n"),
                bits!("bic" 1, 1, 7),
                bits!("bic" 6, 6, 7),
                on!("fmla" 0, 1, 6),
                results!(0)))
    };
}

/// Where the rows of a hyperbolic function and their coefficients would begin if the first had the place 0, `$rows` and
/// `$terms` bytes before the numbers, each given by its lower 16 bits and those above, into x16 and x17; and where the upper 16
/// bits of the two lanes of row 1 are, into x4 and x5.
macro_rules! rows_and_terms {
    ($rows:literal $rows_above:literal, $terms:literal $terms_above:literal) => {
        concat!(
            "mov x16, #",
            $rows,
            "\nmovk x16, #",
            $rows_above,
            ", lsl #16\nsub x16, x2, x16\n",
            "mov x17, #",
            $terms,
            "\nmovk x17, #",
            $terms_above,
            ", lsl #16\nsub x17, x2, x17\n",
            "add x4, x8, #6\nadd x5, x8, #14\n",
        )
    };
}

/// The hyperbolic functions' second pass, whose results are in v0: a of row 0, the numbers of the rows that the upper 16 bits
/// of row 1 tell, d = a − c, and f(c) + f′(c)·d + d²·q(d), the first two terms as a rounded sum and what that leaves. Where
/// the rows are those of ln cosh x, the slope has a `half` of d more, which is 0 in all but the first.
macro_rules! by_rows {
    ($($half:ident)?) => {
        concat!(
            "ldrh w13, [x4, x6]\nldrh w14, [x5, x6]\n",
            "add x15, x16, x13, lsl #5\nldp q2, q3, [x15]\n",
            "add x15, x16, x14, lsl #5\nldp q6, q7, [x15]\n",
            "add x13, x17, x13, lsl #6\nadd x14, x17, x14, lsl #6\n",
            $(by_rows!(@ $half),)?
            on!("zip1" 2, 2, 6),
            on!("zip2" 4, 3, 7),
            on!("zip1" 3, 3, 7),
            take!(0, 0),
            on!("fsub" 0, 0, 2),
            $(by_rows!(@@ $half),)?
            on!("fmul" 1, 0, 0),
            fused_sum!(6 7 = 3 + 4 * 0),
            // The coefficients of even powers, and with them d times those of the odd ones, a row at once.
            "ldp q16, q17, [x13]\nldp q18, q19, [x13, #32]\n",
            "ldp q20, q21, [x14]\nldp q22, q23, [x14, #32]\n",
            "fmla v16.2d, v18.2d, v0.d[0]\nfmla v17.2d, v19.2d, v0.d[0]\n",
            "fmla v20.2d, v22.2d, v0.d[1]\nfmla v21.2d, v23.2d, v0.d[1]\n",
            on!("zip1" 2, 16, 20),
            on!("zip2" 3, 16, 20),
            on!("zip1" 4, 17, 21),
            on!("zip2" 5, 17, 21),
            on!("fmla" 2, 3, 1),
            on!("fmla" 4, 5, 1),
            on!("fmul" 0, 1, 1),
            on!("fmla" 2, 4, 0),
            on!("fmla" 7, 2, 1),
            on!("fadd" 0, 6, 7),
        )
    };
    (@ half) => { on!("zip2" 5, 2, 6) };
    (@@ half) => { on!("fmla" 4, 5, 0) };
}

/// tanh x: `|x|`, or 20, and a number that tells its row, 1/4 more.
macro_rules! tanh {
    () => {
        in_passes!(;
            pass!(constants!(16: 57, 17: 58, 31: 4);
                values!(0),
                of!("fabs" 0, 0),
                gather!(0),
                on!("fmin" 0, 0, 16),
                on!("fadd" 1, 0, 17),
                keep!(0, 0),
                keep!(1, 1)), [62];
            pass!(concat!(rows_and_terms!("0xC4E0" "0x7", "0xB240" "0xf"), constants!(24: 3));
                by_rows!(),
                values!(1),
                bits!("bit" 0, 1, 24),
                results!(0)))
    };
}

/// ln cosh x: `|x|`, and a number that tells its row, itself but no less than those of the first nor more than the last's.
macro_rules! ln_cosh {
    () => {
        in_passes!(;
            pass!(constants!(16: 60, 17: 61, 31: 4);
                values!(0),
                of!("fabs" 0, 0),
                gather!(0),
                on!("fmax" 1, 0, 16),
                on!("fmin" 1, 1, 17),
                keep!(0, 0),
                keep!(1, 1)), [62];
            pass!(rows_and_terms!("0x7020" "0x7", "0x8CC0" "0xf"); by_rows!(half), results!(0)))
    };
}

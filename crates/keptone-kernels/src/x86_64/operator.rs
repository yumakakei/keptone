// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An operator at a panel's nodes ([`crate::operator::outputs`]).
//!
//! rdi is what the kernel is given, by the places of [`Outputs`], and rsi its memory: the gain at each node from 3072 on,
//! and from 4096 on a few numbers of its own. A number in the place of a series, and the turns that others add where
//! there are none, stand there or elsewhere once, for eight nodes, and are read again for each eight.

use core::arch::naked_asm;

use super::super::Outputs;

/// The steps of Horner's rule from the 31st term down to the second, as many as a series of 32 terms takes between its last
/// and its first, each of the same number of bytes: a jump to `$from` and so many steps on leaves out those that a shorter
/// one has not. `$terms` is 128 bytes beyond the first term, so that each place is told by a byte.
macro_rules! steps {
    ($kind:ident $terms:literal) => {
        steps!(@each $kind $terms "112" "104" "96" "88" "80" "72" "64" "56" "48" "40" "32" "24" "16" "8" "0" "-8" "-16" "-24"
            "-32" "-40" "-48" "-56" "-64" "-72" "-80" "-88" "-96" "-104" "-112" "-120")
    };
    (@each $kind:ident $terms:literal $($at:literal)*) => { concat!($(steps!(@$kind $terms $at)),*) };
    // Sixteen nodes, whose places are in 8 to 11, and 32 bytes.
    (@sixteen $terms:literal $at:literal) => {
        concat!(
            "vbroadcastsd ymm4, [", $terms, " + ", $at, "]\n",
            "vfmadd213pd ymm0, ymm8, ymm4\nvfmadd213pd ymm1, ymm9, ymm4\n",
            "vfmadd213pd ymm2, ymm10, ymm4\nvfmadd213pd ymm3, ymm11, ymm4\n",
            ".p2align 5\n",
        )
    };
    // Eight, in 2 and 3, and 16 bytes.
    (@eight $terms:literal $at:literal) => {
        concat!(
            "vbroadcastsd ymm4, [", $terms, " + ", $at, "]\n",
            "vfmadd213pd ymm0, ymm2, ymm4\nvfmadd213pd ymm1, ymm3, ymm4\n",
            ".p2align 4\n",
        )
    };
    // The same in the wide registers 8 and 9, and 16 bytes.
    (@wide_sixteen $terms:literal $at:literal) => {
        concat!(
            "vfmadd213pd zmm0, zmm8, qword ptr [", $terms, " + ", $at, "]{{1to8}}\n",
            "vfmadd213pd zmm1, zmm9, qword ptr [", $terms, " + ", $at, "]{{1to8}}\n",
            ".p2align 4\n",
        )
    };
    // In 2, and 8 bytes.
    (@wide_eight $terms:literal $at:literal) => {
        concat!("vfmadd213pd zmm0, zmm2, qword ptr [", $terms, " + ", $at, "]{{1to8}}\n.p2align 3\n")
    };
}

/// The gain at every node, and at 4112 by how many bytes it is to be read on from one eight to the next, 0 for a number. Sixteen nodes go
/// together, at rax and at rdx; where there is an odd number of eights, the first eight stand for both. It leaves the nodes'
/// bytes in rcx.
#[rustfmt::skip]
macro_rules! gains {
    ($v:ident) => {
        concat!(
            "mov rcx, [rdi + 40]\nmov rsi, [rdi + 48]\n",
            "mov r10, [rdi + 88]\n",
            "vbroadcastsd ", stringify!($v), "15, [rdi + 144]\n",
            "xor eax, eax\n",
            "cmp r10, 1\njne 2f\n",
            "mov [rsi + 4112], rax\n",
            gains!(@number $v),
            "jmp 5f\n",
            "2:\n",
            "mov qword ptr [rsi + 4112], 64\n",
            "mov r8, [rdi + 16]\nmov r9, [rdi + 80]\n",
            "vbroadcastsd ", stringify!($v), "14, [r9 + 8*r10 - 8]\nsub r9, -128\n",
            "neg r10\nadd r10, 32\nlea rdx, [rip + 4f]\n", gains!(@far $v), "add r10, rdx\n",
            "mov edx, ecx\nand edx, 64\nxor edx, 64\n",
            ".p2align 4\n3:\n",
            gains!(@sixteen $v),
            "lea rax, [rdx + 64]\nadd rdx, 128\ncmp rax, rcx\njb 3b\n",
            "5:\n",
        )
    };
    (@number ymm) => { "vmovapd [rsi + 3072], ymm15\nvmovapd [rsi + 3104], ymm15\n" };
    // At every node, as the kernel has no register left by which to read it again.
    (@number zmm) => { "6:\nvmovapd [rsi + rax + 3072], zmm15\nadd rax, 64\ncmp rax, rcx\njb 6b\n" };
    (@far ymm) => { "shl r10, 5\n" };
    (@far zmm) => { "shl r10, 4\n" };
    (@sixteen ymm) => {
        concat!(
            "vmovupd ymm8, [r8 + rax]\nvmovupd ymm9, [r8 + rax + 32]\n",
            "vmovupd ymm10, [r8 + rdx]\nvmovupd ymm11, [r8 + rdx + 32]\n",
            "vmovapd ymm0, ymm14\nvmovapd ymm1, ymm14\nvmovapd ymm2, ymm14\nvmovapd ymm3, ymm14\n",
            "jmp r10\n.p2align 5\n4:\n",
            steps!(sixteen "r9"),
            "vfmadd213pd ymm0, ymm8, ymm15\nvfmadd213pd ymm1, ymm9, ymm15\n",
            "vfmadd213pd ymm2, ymm10, ymm15\nvfmadd213pd ymm3, ymm11, ymm15\n",
            "vmovapd [rsi + rax + 3072], ymm0\nvmovapd [rsi + rax + 3104], ymm1\n",
            "vmovapd [rsi + rdx + 3072], ymm2\nvmovapd [rsi + rdx + 3104], ymm3\n",
        )
    };
    (@sixteen zmm) => {
        concat!(
            "vmovupd zmm8, [r8 + rax]\nvmovupd zmm9, [r8 + rdx]\n",
            "vmovapd zmm0, zmm14\nvmovapd zmm1, zmm14\n",
            "jmp r10\n.p2align 4\n4:\n",
            steps!(wide_sixteen "r9"),
            "vfmadd213pd zmm0, zmm8, zmm15\nvfmadd213pd zmm1, zmm9, zmm15\n",
            "vmovapd [rsi + rax + 3072], zmm0\nvmovapd [rsi + rdx + 3072], zmm1\n",
        )
    };
}

/// What the phases take: their start in 8, the step in 9 and its rest in 10, the bend's first term in 15 and its last in 14;
/// the nodes at r8, the rests at r9, the places at rdi, the turns that others add at r10, and at 4104 by how many bytes
/// these are to be read on, and 128 bytes beyond the bend's terms rdx.
#[rustfmt::skip]
macro_rules! begun {
    ($v:ident) => {
        concat!(
            "mov r8, [rdi]\nmov r9, [rdi + 8]\nmov r10, [rdi + 24]\n",
            "mov rax, [rdi + 136]\nshl rax, 6\nmov [rsi + 4104], rax\n",
            "vbroadcastsd ", stringify!($v), "8, [rdi + 104]\n",
            "vbroadcastsd ", stringify!($v), "9, [rdi + 112]\n",
            "vbroadcastsd ", stringify!($v), "10, [rdi + 120]\n",
            "vbroadcastsd ", stringify!($v), "15, [rdi + 128]\n",
            "mov rdx, [rdi + 64]\nmov rax, [rdi + 72]\n",
            "vbroadcastsd ", stringify!($v), "14, [rdx + 8*rax - 8]\n",
            "sub rdx, -128\n",
        )
    };
}

/// The bend at eight nodes, in 0 and where that is not enough in 1: for a number, which has no steps, from `$number` on.
/// `$steps` is where the steps begin; r11 is to be so many of `$bytes` further as there are to be left out.
#[rustfmt::skip]
macro_rules! bent {
    ($kind:ident; $steps:literal $number:literal) => {
        concat!(bent!(@begin $kind), "jmp r11\n.p2align 4\n", $steps, ":\n", bent!(@end $kind), $number, ":\n")
    };
    (@begin eight) => {
        "vmovupd ymm2, [rdi + rax]\nvmovupd ymm3, [rdi + rax + 32]\nvmovapd ymm0, ymm14\nvmovapd ymm1, ymm14\n"
    };
    (@begin wide_eight) => { "vmovupd zmm2, [rdi + rax]\nvmovapd zmm0, zmm14\n" };
    (@end eight) => {
        concat!(steps!(eight "rdx"), "vfmadd213pd ymm0, ymm2, ymm15\nvfmadd213pd ymm1, ymm3, ymm15\n")
    };
    (@end wide_eight) => { concat!(steps!(wide_eight "rdx"), "vfmadd213pd zmm0, zmm2, zmm15\n") };
}

/// Where [`bent`] is to begin, for a bend of rax terms; 14 is then what it begins with, for a number that itself.
#[rustfmt::skip]
macro_rules! entered {
    ($v:literal $shift:literal; $steps:literal $number:literal) => {
        concat!(
            "cmp rax, 1\njne 2f\n",
            "lea r11, [rip + ", $number, "f]\nvmovapd ", $v, "14, ", $v, "15\njmp 4f\n",
            "2:\n",
            "neg rax\nadd rax, 32\nshl rax, ", $shift, "\n",
            "lea r11, [rip + ", $steps, "f]\nadd r11, rax\n",
            "4:\n",
            "mov rdi, [rdi + 16]\nxor eax, eax\n",
        )
    };
}

/// The phases of the nodes `$at` bytes on from rax, in `$p` where the bend is: 5 to 7 are lost. A share of a step of more
/// than half a turn is taken as the sum of two and less its nearest whole number.
#[rustfmt::skip]
macro_rules! phases {
    ($v:literal $p:literal $at:literal near) => {
        concat!(
            phases!(@small $v $p $at),
            "vfmadd231pd ", $v, $p, ", ", $v, "9, ", $v, "5\n",
            phases!(@others $v $p $at),
        )
    };
    ($v:literal $p:literal $at:literal far by $round:literal) => {
        concat!(
            phases!(@small $v $p $at),
            "vmulpd ", $v, "6, ", $v, "9, ", $v, "5\n",
            "vfmsub213pd ", $v, "5, ", $v, "9, ", $v, "6\n",
            "vaddpd ", $v, $p, ", ", $v, $p, ", ", $v, "5\n",
            $round, " ", $v, "7, ", $v, "6, 8\n",
            "vsubpd ", $v, "6, ", $v, "6, ", $v, "7\n",
            "vaddpd ", $v, $p, ", ", $v, $p, ", ", $v, "6\n",
            phases!(@others $v $p $at),
        )
    };
    (@small $v:literal $p:literal $at:literal) => {
        concat!(
            "vmovupd ", $v, "5, [r8 + rax + ", $at, "]\n",
            "vfmadd231pd ", $v, $p, ", ", $v, "10, ", $v, "5\n",
            "vfmadd231pd ", $v, $p, ", ", $v, "9, [r9 + rax + ", $at, "]\n",
        )
    };
    (@others $v:literal $p:literal $at:literal) => {
        concat!(
            "vaddpd ", $v, $p, ", ", $v, $p, ", ", $v, "8\n",
            "vaddpd ", $v, $p, ", ", $v, $p, ", [r10 + ", $at, "]\n",
        )
    };
}

/// The sine beside a row of the table whose numbers S, its rest, D and its rest are in `$s`, `$l`, `$d` and `$e`: t is in 0, its
/// square in 1, and the polynomials of the cosine and of the sine in `$c` and `$q`. The rounded sum goes into `$s` and what is
/// left into `$l`; `$t` is lost.
#[rustfmt::skip]
macro_rules! sine {
    ($v:literal; $s:literal $l:literal $d:literal $e:literal; $c:literal $q:literal; $t:literal) => {
        concat!(
            "vfmadd231pd ", $v, $l, ", ", $v, $e, ", ", $v, "0\n",
            "vmulpd ", $v, $c, ", ", $v, $c, ", ", $v, $s, "\n",
            "vmovapd ", $v, $t, ", ", $v, $s, "\n",
            "vfmadd231pd ", $v, $s, ", ", $v, $d, ", ", $v, "0\n",
            // −D·t, but for what the sum's rounding leaves.
            "vsubpd ", $v, $t, ", ", $v, $t, ", ", $v, $s, "\n",
            "vfnmadd231pd ", $v, $c, ", ", $v, $t, ", ", $v, $q, "\n",
            "vfmadd231pd ", $v, $t, ", ", $v, $d, ", ", $v, "0\n",
            "vfmadd231pd ", $v, $l, ", ", $v, $c, ", ", $v, "1\n",
            "vaddpd ", $v, $l, ", ", $v, $l, ", ", $v, $t, "\n",
        )
    };
}

/// Four phases in `$p` to what they are beside their 128th of a turn, `$at` bytes on from rax in the memory, and to 32 times
/// that one's number 1024 bytes further.
#[rustfmt::skip]
macro_rules! split {
    ($p:literal $at:literal) => {
        concat!(
            "vaddpd ymm5, ", $p, ", ymm11\n",
            "vsubpd ymm6, ymm5, ymm11\n",
            "vpsllq ymm5, ymm5, 5\n",
            "vsubpd ", $p, ", ", $p, ", ymm6\n",
            "vpand ymm5, ymm5, ymm12\n",
            "vmovapd [rsi + rax + ", $at, "], ", $p, "\nvmovapd [rsi + rax + ", $at, " + 1024], ymm5\n",
        )
    };
}

/// The outputs of four nodes, `$at` bytes on from rcx, by the rows that their phases lead to, four numbers each, which become
/// the lanes of four vectors.
#[rustfmt::skip]
macro_rules! rows {
    ($at:literal) => {
        concat!(
            "mov eax, [rsi + rcx + ", $at, " + 1024]\nmov r9d, [rsi + rcx + ", $at, " + 1032]\n",
            "mov r10d, [rsi + rcx + ", $at, " + 1040]\nmov r11d, [rsi + rcx + ", $at, " + 1048]\n",
            "vmovapd ymm0, [rsi + rcx + ", $at, "]\n",
            "vmovapd xmm2, [rdx + rax + 256]\nvmovapd xmm3, [rdx + r9 + 256]\n",
            "vinsertf128 ymm2, ymm2, [rdx + r10 + 256], 1\nvinsertf128 ymm3, ymm3, [rdx + r11 + 256], 1\n",
            "vmovapd xmm4, [rdx + rax + 272]\nvmovapd xmm5, [rdx + r9 + 272]\n",
            "vinsertf128 ymm4, ymm4, [rdx + r10 + 272], 1\nvinsertf128 ymm5, ymm5, [rdx + r11 + 272], 1\n",
            "vmulpd ymm1, ymm0, ymm0\n",
            "vunpcklpd ymm6, ymm2, ymm3\nvunpckhpd ymm3, ymm2, ymm3\n",
            "vunpcklpd ymm7, ymm4, ymm5\nvunpckhpd ymm5, ymm4, ymm5\n",
            "vmovapd ymm4, ymm8\nvfmadd213pd ymm4, ymm1, ymm9\nvfmadd213pd ymm4, ymm1, ymm10\n",
            "vmovapd ymm2, ymm11\nvfmadd213pd ymm2, ymm1, ymm12\nvfmadd213pd ymm2, ymm1, ymm13\n",
            sine!("ymm"; "6" "3" "7" "5"; "4" "2"; "14"),
            "vmovapd ymm15, [rdi + ", $at, "]\n",
            "vmulpd ymm3, ymm3, ymm15\n",
            "vfmadd231pd ymm3, ymm6, ymm15\n",
            "vmovupd [r8 + rcx + ", $at, "], ymm3\n",
        )
    };
}

/// With AVX2: a pass over the nodes for the phases, and one for what the table has for each. In one pass what waits for the
/// memory would fill the processor's schedulers.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn avx2(given: *const Outputs) {
    naked_asm!(
        gains!(ymm),
        "mov r11, [rdi + 56]\nmov [rsi + 4120], r11\nmov r11, [rdi + 32]\nmov [rsi + 4128], r11\n",
        begun!(ymm),
        "mov r11, [rsi + 4120]\nvmovapd ymm11, [r11]\nvmovapd ymm12, [r11 + 32]\n",
        "cmp qword ptr [rdi + 96], 0\njne 6f\n",
        entered!("ymm" "4"; "22" "23"),
        ".p2align 4\n3:\n",
        bent!(eight; "22" "23"),
        phases!("ymm" "0" "0" near),
        phases!("ymm" "1" "32" near),
        split!("ymm0" "0"),
        split!("ymm1" "32"),
        "add r10, [rsi + 4104]\nadd rax, 64\ncmp rax, rcx\njb 3b\njmp 8f\n",
        "6:\n",
        entered!("ymm" "4"; "24" "25"),
        ".p2align 4\n3:\n",
        bent!(eight; "24" "25"),
        phases!("ymm" "0" "0" far by "vroundpd"),
        phases!("ymm" "1" "32" far by "vroundpd"),
        split!("ymm0" "0"),
        split!("ymm1" "32"),
        "add r10, [rsi + 4104]\nadd rax, 64\ncmp rax, rcx\njb 3b\n",
        "8:\n",
        "mov rdx, [rsi + 4120]\nmov r8, [rsi + 4128]\nmov [rsi + 4120], rcx\nlea rdi, [rsi + 3072]\n",
        "vmovapd ymm8, [rdx + 64]\nvmovapd ymm9, [rdx + 96]\nvmovapd ymm10, [rdx + 128]\n",
        "vmovapd ymm11, [rdx + 160]\nvmovapd ymm12, [rdx + 192]\nvmovapd ymm13, [rdx + 224]\n",
        "xor ecx, ecx\n",
        ".p2align 5\n9:\n",
        rows!("0"),
        rows!("32"),
        "add rdi, [rsi + 4112]\nadd rcx, 64\ncmp rcx, [rsi + 4120]\njb 9b\n",
        "vzeroupper\nret\n",
    )
}

/// The outputs of the eight phases in 0: the table has the 16ths of a turn, which registers hold, and the polynomials two
/// terms more than those beside a 128th, of which the memory has one.
#[rustfmt::skip]
macro_rules! sixteenths {
    () => {
        concat!(
            "vaddpd zmm2, zmm0, zmm11\nvsubpd zmm3, zmm2, zmm11\nvsubpd zmm0, zmm0, zmm3\n",
            // The lowest four bits say which of the sixteen numbers of two registers each lane takes.
            "vmovapd zmm3, zmm2\nvpermi2pd zmm3, zmm16, zmm17\n",
            "vmovapd zmm4, zmm2\nvpermi2pd zmm4, zmm18, zmm19\n",
            "vmovapd zmm5, zmm2\nvpermi2pd zmm5, zmm20, zmm21\n",
            "vpermi2pd zmm2, zmm22, zmm23\n",
            "vmulpd zmm1, zmm0, zmm0\n",
            "vmovapd zmm6, zmm28\nvfmadd213pd zmm6, zmm1, zmm27\nvfmadd213pd zmm6, zmm1, zmm26\n",
            "vfmadd213pd zmm6, zmm1, zmm25\nvfmadd213pd zmm6, zmm1, zmm24\n",
            "vmovapd zmm7, zmm13\nvfmadd213pd zmm7, zmm1, qword ptr [rsi + 4128]{{1to8}}\n",
            "vfmadd213pd zmm7, zmm1, zmm31\nvfmadd213pd zmm7, zmm1, zmm30\nvfmadd213pd zmm7, zmm1, zmm29\n",
            sine!("zmm"; "3" "4" "5" "2"; "6" "7"; "12"),
            "vmovapd zmm5, [rsi + rax + 3072]\n",
            "vmulpd zmm4, zmm4, zmm5\n",
            "vfmadd231pd zmm4, zmm3, zmm5\n",
            "vmovupd [rcx + rax], zmm4\n",
            "add r10, [rsi + 4104]\nadd rax, 64\ncmp rax, [rsi + 4120]\n",
        )
    };
}

/// With AVX-512, in one pass: no lane waits for the memory.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn avx512(given: *const Outputs) {
    naked_asm!(
        gains!(zmm),
        "mov [rsi + 4120], rcx\n",
        "mov r11, [rdi + 56]\n",
        "vmovapd zmm16, [r11 + 4352]\nvmovapd zmm17, [r11 + 4416]\nvmovapd zmm18, [r11 + 4480]\nvmovapd zmm19, [r11 + 4544]\n",
        "vmovapd zmm20, [r11 + 4608]\nvmovapd zmm21, [r11 + 4672]\nvmovapd zmm22, [r11 + 4736]\nvmovapd zmm23, [r11 + 4800]\n",
        "vbroadcastsd zmm24, [r11 + 4864]\nvbroadcastsd zmm25, [r11 + 4872]\nvbroadcastsd zmm26, [r11 + 4880]\n",
        "vbroadcastsd zmm27, [r11 + 4888]\nvbroadcastsd zmm28, [r11 + 4896]\nvbroadcastsd zmm29, [r11 + 4904]\n",
        "vbroadcastsd zmm30, [r11 + 4912]\nvbroadcastsd zmm31, [r11 + 4920]\n",
        "mov rax, [r11 + 4928]\nmov [rsi + 4128], rax\n",
        "vbroadcastsd zmm13, [r11 + 4936]\nvbroadcastsd zmm11, [r11 + 4944]\n",
        begun!(zmm),
        "mov rcx, [rdi + 32]\n",
        "cmp qword ptr [rdi + 96], 0\njne 6f\n",
        entered!("zmm" "3"; "22" "23"),
        ".p2align 4\n3:\n",
        bent!(wide_eight; "22" "23"),
        phases!("zmm" "0" "0" near),
        sixteenths!(),
        "jb 3b\njmp 8f\n",
        "6:\n",
        entered!("zmm" "3"; "24" "25"),
        ".p2align 4\n3:\n",
        bent!(wide_eight; "24" "25"),
        phases!("zmm" "0" "0" far by "vrndscalepd"),
        sixteenths!(),
        "jb 3b\n",
        "8:\n",
        "vzeroupper\nret\n",
    )
}

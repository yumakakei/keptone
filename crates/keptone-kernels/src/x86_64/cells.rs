// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Values into the cells of the grid ([`crate::grid::into_cells`]).
//!
//! A first pass over the nodes, a vector of them at a time, works out of each one its cell, its value and what the value's
//! products take; a second one goes over them one by one. Nodes of one cell follow one another, and its sums stay in
//! registers until the next node lies elsewhere, since to write them and to read them again at the next node takes longer
//! than all else that it asks for. They stay there twice, for the nodes by turns: a sum waits for the one before it, and two
//! sets of them keep the processor's units busy. A mark after the last node, which is no cell's number, ends its cell too.

use core::arch::naked_asm;

use super::super::IntoCells;

/// What both kernels begin with: the pointers, and how the first pass takes the nodes and the cells' middles. rcx is how
/// many bytes of nodes there are, rsi the memory, whose first row of numbers has the cells' numbers in their lowest 32
/// bits; register 9 is the nodes' slope, 8 from where they start, 10 the share, 12 what rounds. 2 is left with each node's
/// place, 4 with its value.
macro_rules! nodes {
    ($v:literal $bytes:literal; $($step:expr),+ $(,)?) => {
        concat!(
            "mov r8, [rdi]\nmov r9, [rdi + 8]\nmov r10, [rdi + 16]\nmov r11, [rdi + 24]\n",
            "mov rcx, [rdi + 32]\nmov rsi, [rdi + 56]\n",
            "vbroadcastsd ", $v, "9, [rdi + 64]\nvbroadcastsd ", $v, "8, [rdi + 72]\n",
            "vbroadcastsd ", $v, "10, [rdi + 80]\nvbroadcastsd ", $v, "12, [rdi + 88]\n",
            "xor eax, eax\n",
            ".p2align 4\n2:\n",
            "vmovupd ", $v, "1, [r8 + rax]\n",
            "vmovapd ", $v, "0, ", $v, "8\n",
            "vfmadd231pd ", $v, "0, ", $v, "9, ", $v, "1\n",
            "vaddpd ", $v, "0, ", $v, "0, ", $v, "12\n",
            "vsubpd ", $v, "2, ", $v, "0, ", $v, "12\n",
            "vmovapd [rsi + rax], ", $v, "0\n",
            "vsubpd ", $v, "2, ", $v, "8, ", $v, "2\n",
            "vfmadd231pd ", $v, "2, ", $v, "9, ", $v, "1\n",
            "vfmadd231pd ", $v, "2, ", $v, "9, [r9 + rax]\n",
            "vmulpd ", $v, "4, ", $v, "10, [r10 + rax]\n",
            "vmulpd ", $v, "4, ", $v, "4, [r11 + rax]\n",
            $($step,)+
            "add rax, ", $bytes, "\ncmp rax, rcx\njb 2b\n",
            // The second pass: rsi goes over the nodes up to rcx, rdi are the cells, r11d the last one's number.
            "mov dword ptr [rsi + rcx], -1\n",
            "add rcx, rsi\n",
            "mov r11, [rdi + 48]\nmov rdi, [rdi + 40]\n",
        )
    };
}

/// Goes over the nodes' cells: takes a cell, its first node, its second one into the other set of sums, and the others by
/// turns, until the next node's number is another; then gives both sets, or the first one alone, back to the cell, whose
/// place is rax and its number r8d. A node past the last cell goes into that.
macro_rules! cells {
    ($cell:expr; $first:expr; $second:expr; $other:expr; $both:expr; $back:expr) => {
        concat!(
            ".p2align 4\n3:\n",
            "mov r8d, [rsi]\nmov eax, r8d\ncmp eax, r11d\ncmova eax, r11d\nshl rax, 7\nadd rax, rdi\n",
            $cell,
            $first,
            "cmp r8d, [rsi]\njne 6f\n",
            $second,
            "cmp r8d, [rsi]\njne 5f\n",
            ".p2align 4\n4:\n",
            $first,
            "cmp r8d, [rsi]\njne 5f\n",
            $other,
            "cmp r8d, [rsi]\nje 4b\n",
            "5:\n",
            $both,
            "6:\n",
            $back,
            "cmp rsi, rcx\njb 3b\n",
            "vzeroupper\nret\n",
        )
    };
}

/// A node with AVX2: v, vs, vs² and vs³ side by side, s⁴ and s⁸. To four sums each: the products, those times s⁴, times s⁸,
/// and times both.
macro_rules! of_four {
    ($a:literal $b:literal $c:literal $d:literal) => {
        concat!(
            "vmovapd ymm0, [rdx]\nvbroadcastsd ymm1, [rsi + 1088]\nvbroadcastsd ymm2, [rsi + 2112]\n",
            "vmulpd ymm3, ymm0, ymm1\n",
            "vaddpd ymm",
            $a,
            ", ymm",
            $a,
            ", ymm0\n",
            "vfmadd231pd ymm",
            $b,
            ", ymm0, ymm1\n",
            "vfmadd231pd ymm",
            $c,
            ", ymm0, ymm2\n",
            "vfmadd231pd ymm",
            $d,
            ", ymm3, ymm2\n",
            "add rsi, 8\nadd rdx, 32\n",
        )
    };
    () => {
        concat!(
            "vmovapd ymm12, [rdx]\nvbroadcastsd ymm1, [rsi + 1088]\nvbroadcastsd ymm2, [rsi + 2112]\n",
            "vmulpd ymm13, ymm12, ymm1\n",
            "vmulpd ymm14, ymm12, ymm2\n",
            "vmulpd ymm15, ymm13, ymm2\n",
            "add rsi, 8\nadd rdx, 32\n",
        )
    };
}

/// With AVX2. The first pass turns the four products of four nodes, a vector each, into a vector for each node.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn avx2(given: *const IntoCells) {
    naked_asm!(
        nodes!("ymm" "32";
            "vmulpd ymm5, ymm4, ymm2\n",  // vs
            "vmulpd ymm2, ymm2, ymm2\n",  // s²
            "vmulpd ymm6, ymm4, ymm2\n",  // vs²
            "vmulpd ymm7, ymm5, ymm2\n",  // vs³
            "vmulpd ymm3, ymm2, ymm2\n",  // s⁴
            "vmulpd ymm11, ymm3, ymm3\n", // s⁸
            "vmovapd [rsi + rax + 1088], ymm3\nvmovapd [rsi + rax + 2112], ymm11\n",
            "vunpcklpd ymm0, ymm4, ymm5\nvunpckhpd ymm1, ymm4, ymm5\n",
            "vunpcklpd ymm2, ymm6, ymm7\nvunpckhpd ymm3, ymm6, ymm7\n",
            "vinsertf128 ymm4, ymm0, xmm2, 1\nvinsertf128 ymm5, ymm1, xmm3, 1\n",
            "vperm2f128 ymm0, ymm0, ymm2, 0x31\nvperm2f128 ymm1, ymm1, ymm3, 0x31\n",
            "vmovapd [rsi + 4*rax + 3136], ymm4\nvmovapd [rsi + 4*rax + 3136 + 32], ymm5\n",
            "vmovapd [rsi + 4*rax + 3136 + 64], ymm0\nvmovapd [rsi + 4*rax + 3136 + 96], ymm1\n"),
        "lea rdx, [rsi + 3136]\n",
        cells!(
            "vmovapd ymm8, [rax]\nvmovapd ymm9, [rax + 32]\nvmovapd ymm10, [rax + 64]\nvmovapd ymm11, [rax + 96]\n";
            of_four!("8" "9" "10" "11");
            of_four!();
            of_four!("12" "13" "14" "15");
            "vaddpd ymm8, ymm8, ymm12\nvaddpd ymm9, ymm9, ymm13\nvaddpd ymm10, ymm10, ymm14\nvaddpd ymm11, ymm11, ymm15\n";
            "vmovapd [rax], ymm8\nvmovapd [rax + 32], ymm9\nvmovapd [rax + 64], ymm10\nvmovapd [rax + 96], ymm11\n"),
    )
}

/// A node with AVX-512: v to vs⁷ into register 0, from v everywhere by s, by s² and by s⁴ in the lanes whose numbers have
/// that bit; and to eight sums each, these and these times s⁸.
macro_rules! of_eight {
    (@) => {
        concat!(
            "vbroadcastsd zmm0, [rsi + 1088]\n",
            "vmulpd zmm0{{k1}}, zmm0, qword ptr [rsi + 2112]{{1to8}}\n",
            "vmulpd zmm0{{k2}}, zmm0, qword ptr [rsi + 3136]{{1to8}}\n",
            "vmulpd zmm0{{k3}}, zmm0, qword ptr [rsi + 4160]{{1to8}}\n",
        )
    };
    ($a:literal $b:literal) => {
        concat!(
            of_eight!(@),
            "vaddpd zmm", $a, ", zmm", $a, ", zmm0\n",
            "vfmadd231pd zmm", $b, ", zmm0, qword ptr [rsi + 5184]{{1to8}}\n",
            "add rsi, 8\n",
        )
    };
    () => {
        concat!(
            of_eight!(@),
            "vmovapd zmm10, zmm0\n",
            "vmulpd zmm11, zmm0, qword ptr [rsi + 5184]{{1to8}}\n",
            "add rsi, 8\n",
        )
    };
}

/// With AVX-512. The first pass leaves each node's v, s, s², s⁴ and s⁸.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn avx512(given: *const IntoCells) {
    naked_asm!(
        "mov eax, 0xAA\nkmovb k1, eax\nmov eax, 0xCC\nkmovb k2, eax\nmov eax, 0xF0\nkmovb k3, eax\n",
        nodes!("zmm" "64";
            "vmovapd [rsi + rax + 1088], zmm4\nvmovapd [rsi + rax + 2112], zmm2\n",
            "vmulpd zmm2, zmm2, zmm2\nvmovapd [rsi + rax + 3136], zmm2\n",
            "vmulpd zmm2, zmm2, zmm2\nvmovapd [rsi + rax + 4160], zmm2\n",
            "vmulpd zmm2, zmm2, zmm2\nvmovapd [rsi + rax + 5184], zmm2\n"),
        cells!(
            "vmovapd zmm8, [rax]\nvmovapd zmm9, [rax + 64]\n";
            of_eight!("8" "9");
            of_eight!();
            of_eight!("10" "11");
            "vaddpd zmm8, zmm8, zmm10\nvaddpd zmm9, zmm9, zmm11\n";
            "vmovapd [rax], zmm8\nvmovapd [rax + 64], zmm9\n"),
    )
}

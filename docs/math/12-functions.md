<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: GPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU General Public License, version 3 or any later version
(LICENSES/GPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 12. Elementary functions (`keptone-math`)

All are portable Rust (the reference) with optional vector forms (DESIGN §10). The engine and the tools compute every elementary function with these, never with the system's libm, whose results differ between systems and versions (§0.2). Their tests compare against [CORE-MATH]'s correctly rounded functions, and sinc, sinc′ and the discrete Fourier transform of §12.6, which CORE-MATH does not have, against references computed with mpmath (§16).

### 12.1 sin and cos of turns

$`\mathrm{sin2pi}(x) = \sin\,2\pi x`$.

1. $`r = x - \mathrm{round}(x)`$ (exact), giving $`r \in [-1/2, 1/2]`$.
2. Reduce by octant symmetry to $`[0, 1/8]`$.
3. Evaluate minimax polynomials for $`\sin\,2\pi r`$ and $`\cos\,2\pi r`$, designed with [SOLLYA], with certified bounds in the comments.

Target: ≤ 1 ulp against `cr_sinpi(2r)` (2r is exact). `cos2pi` is analogous.

### 12.2 sinc and its derivative

- For $`\left|u\right| \ge 2^{-6}`$: $`\mathrm{sinc}(u) = \mathrm{sin2pi}(u/2)/(\pi u)`$, with $`\pi u`$ as a double-double.
- Below: an even Taylor polynomial to degree 12, exact to < 1 ulp on that range.
- For $`\left|u\right| \ge 1/2`$: $`\mathrm{sinc}'(u) = (\cos\,\pi u - \mathrm{sinc}\,u)/u`$. Below: an odd minimax polynomial. The formula cancels as $`u \to 0`$, and near the zeros of sinc′ ($`u \approx 1.4303, 2.4590, \ldots`$) no error bound relative to the result can hold, so from 1/2 on its bound is absolute, which is what ADAA-2 needs of it (§10.3).

Targets: sinc ≤ 2 ulp; sinc′ ≤ 2 ulp for $`\left|u\right| \lt 1/2`$, and within $`9 \cdot 2^{-53}`$ absolute from 1/2 on.

### 12.3 Exponentials

$`\exp_2(z)`$: split $`z = k + r`$ with $`r \in [-1/2, 1/2]`$, evaluate a minimax polynomial for $`2^r`$, and scale exactly by building $`2^k`$ from exponent bits. On the scales and at the defaults, gains are bounded away from subnormals (§13.4). $`\mathrm{e}^{-x} = \exp_2(-x\,\log_2\,\mathrm{e})`$. Target ≤ 1 ulp against `cr_exp2`.

### 12.4 Logarithms

$`\log_2\,x`$: split $`x = 2^{k} m`$ from the exponent bits, exactly, with $`m \in [1/\sqrt{2}, \sqrt{2})`$, and evaluate $`\log_2\,m`$ from $`t = m - 1`$, which Sterbenz's lemma makes exact, by a minimax approximation of $`\log_2(1 + t)/t`$ designed with [SOLLYA], with certified bounds in the comments, so that the result keeps its relative accuracy where x is near 1. $`\mathrm{log2p1}(x) = \log_2(1 + x)`$ takes x itself where it is small, so that a ratio near 1, as §4.3's, written as 1 plus its small part, loses nothing to its rounding. $`\ln\,x = \log_2\,x\cdot\ln\,2`$. Targets: ≤ 1 ulp against `cr_log2` and `cr_log2p1`.

### 12.5 exp2m1

$`\mathrm{exp2m1}(z) = 2^{z} - 1`$, computed without the cancellation of $`\exp_2(z) - 1`$ near 0, from a minimax approximation of $`(2^{z} - 1)/z`$ there, designed with [SOLLYA], and with extra precision where the subtraction would round the result more than once. It gives §2.5's closed form. Target ≤ 1 ulp against `cr_exp2m1`.

### 12.6 The discrete Fourier transform

$`y_k = \sum_{j=0}^{N-1} x_j\,\mathrm{e}^{-2\pi\mathrm{i}jk/N}`$ for $`N = 2^t`$, which the alias metric's spectra take (§16.1), by radix-2 decimation in time: the inputs in bit-reversed order, then $`t`$ stages of butterflies $`(a, b) \to (a + wb, a - wb)`$, with $`w = \mathrm{e}^{-2\pi\mathrm{i}k/N}`$ from `cos2pi` and `sin2pi` at the exact $`k/N`$ and each part of a product $`wb`$ one fused step. Every operation is in one order for one $`N`$, so that the transform is the same number wherever its input is (§0.2). Each stage maps its input to $`\sqrt{2}`$ times a unitary map of it, so that where each stage's roundings are within η of its result in the 2-norm, the transform is within $`((1 + \eta)^t - 1)\left\|y\right\|_2`$ of its exact value, below $`t\eta\left\|y\right\|_2/(1 - t\eta)`$ where $`t\eta \lt 1`$, as [HIGHAM] Theorem 24.2 bounds it with $`\eta = \mu + \gamma_4(\sqrt{2} + \mu)`$, $`\gamma_4 = 4u/(1 - 4u)`$, for products not fused. Here a product errs by at most $`(2u + u^2)\left|w\right|\left|b\right|`$, the twiddle by μ, the error of `cos2pi` and `sin2pi`, at most $`1.46u`$, and each part of the two sums rounds once, so that $`\eta = \mu + 3u`$ to first order, a stage's error as [BRISEBARRE-FFT] Theorem 7 has it for fused products, below $`4.46u`$, and the bound is below $`4.47tu\left\|y\right\|_2`$. Real data take the transform of their complex form, and its bins up to $`N/2`$.

Previous: [11. Internal oversampling](11-oversampling.md) · Next: [13. Voices](13-voices.md)

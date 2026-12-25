<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 12. Elementary functions (`keptone-math`)

All are portable Rust (the reference) with optional vector forms (DESIGN §10). The engine and the tools compute every elementary function with these, never with the system's libm, whose results differ between systems and versions (§0.2). Their tests compare against [CORE-MATH]'s correctly rounded functions, and sinc, sinc′, the discrete Fourier transforms of §12.6 and §12.7 and the residuals of §12.8, which CORE-MATH does not have, against references computed with mpmath (§16).

The engine takes the sine, $`2^z`$ and §9.4's solutions of Kepler's equation at many values at once as well (`keptone_math::lanes`), side by side in the processor's vectors: both sides of each choice are computed and one of them taken, by the kernels of the functions of one value. Each value's result meets the contract of the function of one value, wherever it lies and whatever lies beside it.

### 12.1 sin and cos of turns

$`\mathrm{sin2pi}(x) = \sin\,2\pi x`$.

1. $`r = x - \mathrm{round}(x)`$ (exact), giving $`r \in [-1/2, 1/2]`$.
2. Reduce by octant symmetry to $`[0, 1/8]`$.
3. Evaluate minimax polynomials for $`\sin\,2\pi r`$ and $`\cos\,2\pi r`$, designed with [SOLLYA], with certified bounds in the comments.

Target: ≤ 1 ulp against `cr_sinpi(2r)` (2r is exact). `cos2pi` is analogous.

### 12.2 sinc and its derivative

- For $`\left|u\right| \ge 2^{-6}`$: $`\mathrm{sinc}(u) = \mathrm{sin2pi}(u/2)/(\pi u)`$, with $`\pi u`$ as a double-double.
- Below: an even Taylor polynomial to degree 12, exact to < 1 ulp on that range.
- For $`\left|u\right| \ge 1/2`$: $`\mathrm{sinc}'(u) = (\cos\,\pi u - \mathrm{sinc}\,u)/u`$. Below: an odd minimax polynomial. The formula cancels as $`u \to 0`$, and near the zeros of sinc′ ($`u \approx 1.4303, 2.4590, \ldots`$) no error bound relative to the result can hold, so from 1/2 on its bound is absolute.

Targets: sinc ≤ 2 ulp; sinc′ ≤ 2 ulp for $`\left|u\right| \lt 1/2`$, and within $`9 \cdot 2^{-53}`$ absolute from 1/2 on.

### 12.3 Exponentials

$`\exp_2(z)`$: split $`z = k + r`$ with $`r \in [-1/2, 1/2]`$, evaluate a minimax polynomial for $`2^r`$, and scale exactly by building $`2^k`$ from exponent bits. On the scales and at the defaults, gains are bounded away from subnormals (§13.4). $`\mathrm{e}^{-x} = \exp_2(-x\,\log_2\,\mathrm{e})`$. Target ≤ 1 ulp against `cr_exp2`.

### 12.4 Logarithms

$`\log_2\,x`$: split $`x = 2^{k} m`$ from the exponent bits, exactly, with $`m \in [1/\sqrt{2}, \sqrt{2})`$, and evaluate $`\log_2\,m`$ from $`t = m - 1`$, which Sterbenz's lemma makes exact, by a minimax approximation of $`\log_2(1 + t)/t`$ designed with [SOLLYA], with certified bounds in the comments, so that the result keeps its relative accuracy where x is near 1. $`\mathrm{log2p1}(x) = \log_2(1 + x)`$ takes x itself where it is small, so that a ratio near 1, as §4.3's, written as 1 plus its small part, loses nothing to its rounding. $`\ln\,x = \log_2\,x\cdot\ln\,2`$. Targets: ≤ 1 ulp against `cr_log2` and `cr_log2p1`.

### 12.5 exp2m1

$`\mathrm{exp2m1}(z) = 2^{z} - 1`$, computed without the cancellation of $`\exp_2(z) - 1`$ near 0, from a minimax approximation of $`(2^{z} - 1)/z`$ there, designed with [SOLLYA], and with extra precision where the subtraction would round the result more than once. It gives §2.5's closed form. Target ≤ 1 ulp against `cr_exp2m1`.

### 12.6 The discrete Fourier transform

$`y_k = \sum_{j=0}^{N-1} x_j\,\mathrm{e}^{-2\pi\mathrm{i}jk/N}`$ for $`N = 2^t`$, which the alias metric's spectra take (§16.1), by radix-2 decimation in time: the inputs in bit-reversed order, then $`t`$ stages of butterflies $`(a, b) \to (a + wb, a - wb)`$, with $`w = \mathrm{e}^{-2\pi\mathrm{i}k/N}`$ from `cos2pi` and `sin2pi` at the exact $`k/N`$ and each part of a product $`wb`$ one fused step. Every operation is in one order for one $`N`$, so that the transform is the same number wherever its input is (§0.2). Each stage maps its input to $`\sqrt{2}`$ times a unitary map of it, so that where each stage's roundings are within η of its result in the 2-norm, the transform is within $`((1 + \eta)^t - 1)\left\|y\right\|_2`$ of its exact value, below $`t\eta\left\|y\right\|_2/(1 - t\eta)`$ where $`t\eta \lt 1`$, as [HIGHAM] Theorem 24.2 bounds it with $`\eta = \mu + \gamma_4(\sqrt{2} + \mu)`$, $`\gamma_4 = 4u/(1 - 4u)`$, for products not fused. Here a product errs by at most $`(2u + u^2)\left|w\right|\left|b\right|`$, the twiddle by μ, the error of `cos2pi` and `sin2pi`, at most $`1.46u`$, and each part of the two sums rounds once, so that $`\eta = \mu + 3u`$ to first order, a stage's error as [BRISEBARRE-FFT] Theorem 7 has it for fused products, below $`4.46u`$, and the bound is below $`4.47tu\left\|y\right\|_2`$. Real data take the transform of their complex form, and its bins up to $`N/2`$.

### 12.7 The discrete Fourier transform of any length

$`X_k = \sum_{n=0}^{N-1} x_n\,\mathrm{e}^{-2\pi\mathrm{i}kn/N}`$ for $`k`$ from 0 to $`K - 1`$, for any $`N`$ and any $`K`$, those beyond $`N`$ being the bins of $`k \bmod N`$, which the spectra across rates take (§16.2), by Bluestein's identity $`kn = (k^2 + n^2 - (k - n)^2)/2`$ [BLUESTEIN]: with the chirp $`w_m = \mathrm{e}^{-\pi\mathrm{i}m^2/N}`$, $`X_k = w_k c_k`$ for the convolution $`c_k = \sum_n a_n\overline{w_{k-n}}`$ of $`a_n = x_n w_n`$, which takes $`J = N + K - 1`$ values of $`\overline{w}`$. Three transforms of §12.6 of length $`L`$, the least power of two at least $`J`$, take it: $`A`$ of the $`a_n`$ padded with zeros, $`B`$ of $`\overline{w_m}`$ for $`m`$ from $`-(N - 1)`$ to $`K - 1`$ placed at $`m \bmod L`$, and $`c`$ the conjugate of the transform of the conjugates of the products $`A_j B_j`$, divided by $`L`$, exactly. Each $`w_m`$ takes its phase $`m^2/(2N) \bmod 1`$ from the integer $`m^2 \bmod 2N`$, exact, over $`2N`$, as a number in $`[-1/2, 1/2]`$ rounded once, so that it errs by at most $`\chi = \pi u + \mu(1 + \pi u)`$, below $`4.61u`$, μ the error of `cos2pi` and `sin2pi` (§12.6); each product of two complex numbers is two fused steps a part, within $`p = (2 + u)u`$ of the product of their sizes. Every operation is in one order for one $`N`$ and $`K`$, so that the bins are the same numbers wherever their input is (§0.2). Real data take the bins of their complex form.

The transform gives a bound of its bins' error with them, a posteriori. With $`\varepsilon = \ell\eta/(1 - \ell\eta)`$ the bound of §12.6 at length $`L = 2^\ell`$, $`\sigma = \chi + p(1 + \chi)`$ the error of a product by a chirp, $`\delta = \sigma + \varepsilon(1 + \sigma)`$ and $`\delta' = \chi + \varepsilon(1 + \chi)`$, $`A`$ and $`B`$ are within $`\sqrt{L}\left\|x\right\|_2\delta`$ and $`\sqrt{LJ}\,\delta'`$ of their exact values in the 2-norm, and their products within $`\left\|\hat{A} - A\right\|_2 \mathrm{max}\lvert\hat{B}_j\rvert + \mathrm{max}\lvert A_j\rvert\left\|\hat{B} - B\right\|_2 + p\left\|\hat{A}\right\|_2 \mathrm{max}\lvert\hat{B}_j\rvert`$, so that the convolution is within

```math
E = \left\|x\right\|_2(\rho\hat{B}_\infty + \delta\delta'\sqrt{LJ}) + \delta'\sqrt{J}\,\hat{A}_\infty,\qquad \rho = \delta + p(1 + \delta) + \varepsilon(1 + p)(1 + \delta),
```

$`\hat{A}_\infty`$ and $`\hat{B}_\infty`$ the largest $`\lvert\hat{A}_j\rvert`$ and $`\lvert\hat{B}_j\rvert`$ as the transform computes them, each $`\lvert z\rvert`$ taken at most $`\lvert\mathrm{Re}\,z\rvert + \lvert\mathrm{Im}\,z\rvert`$, and the bins are within $`E + \sigma(\sqrt{N\lceil K/N\rceil}\left\|x\right\|_2 + E)`$ of their exact values in the 2-norm, whose own is at most $`\sqrt{N\lceil K/N\rceil}\left\|x\right\|_2`$ by Parseval's identity. The largest $`\lvert B_j\rvert`$, a sum of a chirp's $`J`$ values, is some $`2.2\sqrt{N}`$, where $`\left\|\overline{w}\right\|_1 = J`$ would overstate it by $`\sqrt{N}`$, and the largest $`\lvert A_j\rvert`$ is a few $`\left\|x\right\|_2`$ for an input that does not follow the chirp: for $`N`$ from 1000 to 768 000 and $`K`$ a tenth of it, the bound lies between $`565u`$ and $`1079u`$ of $`\sqrt{N}\left\|x\right\|_2`$, the 2-norm of the whole transform. $`\left\|x\right\|_2`$ is taken from its computed sum of squares, raised by $`(N + 4)u`$ and by the squares that underflow; results below binary64's normal numbers add at most $`2^{-1070}\sqrt{L}(1 + \hat{A}_\infty + \hat{B}_\infty)`$; the bound is raised by $`2^{-40}`$ of itself for its own roundings; and it is $`+\infty`$ where $`(N + 4)u`$ passes $`2^{-10}`$, beyond which its analysis does not hold, and where the input is not finite. The bins are finite wherever $`\sum_n\lvert x_n\rvert`$ is below binary64's largest number over $`2LJ`$.

### 12.8 Band-limited residuals

The residuals of §10.2, $`E_m(x) = P_m(x) - x_+^m/m!`$ for $`m`$ from 0 to 2, and Hann's window, in `keptone-math::bandlimited`. With $`y = \lvert x\rvert`$, $`S(y) = \mathrm{Si}(\pi y)/\pi`$, the integral of sinc from 0 to $`y`$, and $`T = 1/2 - S`$, at $`x = y`$

```math
E_0 = -T,\qquad E_1 = -yT + \frac{\cos\,\pi y}{\pi^2},\qquad E_2 = -\frac{y^2}{2}\,T + \frac{y\,\cos\,\pi y}{2\pi^2} + \frac{\sin\,\pi y}{2\pi^3}
```

the sample at $`x = 0`$ taking the value after the discontinuity, and $`E_0`$ and $`E_2`$ are odd and $`E_1`$ even.

- Below $`y = 16`$, S is the 10-point Gauss–Legendre rule's sum (§2.5) on $`[0, c]`$, $`c = y - \lfloor y\rfloor`$, and on each unit $`[c + k, c + k + 1]`$ after it, summed by two-sums. A unit's values are $`(-1)^k\sin(\pi\hat{a})/(\pi(\hat{a} + k))`$ at the nodes $`\hat{a} + k`$, $`\hat{a}`$ the node $`c + x_i`$ rounded, so that each node's sine is taken once. The rule leaves out less than $`2.4\cdot 10^{-22}`$ a unit, sinc's $`2n`$-th derivative being at most $`\pi^{2n}/(2n + 1)`$ in size, and the roundings of the units' values and sums fall as $`1/k`$ with sinc, so that S is within $`\varepsilon = (21.7 + 6.4\,\ln(1 + y))u`$. $`E_0`$ is within $`\varepsilon + 0.63u`$, $`E_1`$ within $`y(\varepsilon + 0.63u) + 0.39u`$ and $`E_2`$ within $`(y^2/2)(\varepsilon + 1.13u) + (0.2y + 0.08)u`$, which grow with $`y`$ as the forms cancel.
- From $`y = 16`$ on, $`z = \pi y \ge 50.2`$, they come from the sine integral's auxiliary functions f and g, $`\mathrm{Si}(z) = \pi/2 - \mathrm{f}(z)\cos\,z - \mathrm{g}(z)\sin\,z`$ [DLMF-6.2 (6.2.19)], through $`A = 1 - z\,\mathrm{f}(z)`$ and $`D = 1 - z^2\mathrm{g}(z)`$, which cancel nothing:

  $`\displaystyle E_0 = -\frac{(1 - A)\cos\,z + (1 - D)\sin\,z/z}{\pi z},\qquad E_1 = \frac{zA\cos\,z - (1 - D)\sin\,z}{\pi^2 z},\qquad E_2 = \frac{zA\cos\,z + D\sin\,z}{2\pi^3}`$

  A and D are their asymptotic series [DLMF-6.12 (6.12.3), (6.12.4)], $`A = (2/z^2)(1 - 12/z^2 + 360/z^4 - \cdots)`$ and $`D = (6/z^2)(1 - 20/z^2 + 840/z^4 - \cdots)`$, each summed to the term before its least or before its first below $`2^{-62}`$: the remainder lies below the first term left out, at most $`0.03u`$ and $`0.51u`$ of the series' first, at $`y = 16`$. With $`w = 1/z`$, $`E_0`$ is within $`9.9uw/\pi`$, $`E_1`$ within $`9.9uw/\pi^2`$ and $`E_2`$ within $`18.3uw/(2\pi^3)`$, and each within $`2^{-1072}`$ more where it falls below binary64's normal numbers.
- Hann's window is $`\cos^2(\pi v/2)`$, `cos2pi` of $`v/4`$ squared, within $`3.92u`$ of itself, which leaves no cancellation near $`\pm 1`$. A discontinuity's $`2R`$ windowed residuals, at the distances $`x = j + 1 - R - \varphi`$ of §10.2 as binary64 forms them, $`-(\varphi + k)`$ and $`(1 - \varphi) + k`$ for $`\varphi`$ in $`[0, 1)`$, each operation rounding once, take a walk on each side of $`t_0`$, which sums S a unit at a time and moves it to each rounded distance by sinc there, so that the work grows as R. Each entry lies within its residual's bound at $`\lvert x\rvert`$ and $`5.83u\lvert E_m(x)\rvert`$.

`scripts/rounding_bounds.py` computes the bounds' constants.

### 12.9 The rule of a panel

A panel is an interval inside which a function is analytic. Its integral over the panel is taken from its values at the 32 Gauss–Legendre nodes $`x_j`$, moved to $`[0, 1]`$, with their weights $`w_j`$ (`keptone-math::panel`),

```math
\int_0^1 f\,\mathrm{d}x \approx \sum_j w_j f(x_j),
```

which is exact for polynomials of degree 63 at most. The weights are the binary64 nearest to their values, and each node is the sum of two, the nearest to it and the nearest to the rest (`scripts/panel_rule.py`): on a panel of 16 samples a node's rounding alone would move it by up to $`8u`$ of a sample, and an integral by as much times its integrand's slope.

What the rule leaves out of another function follows from how large it is off the real line. Let $`\lvert f\rvert \le M`$ inside the ellipse with foci at 0 and 1 whose semiaxes sum to $`\rho/2`$, $`\rho \gt 1`$: it reaches $`(\rho + 1/\rho)/4`$ from 1/2 along the real line and $`(\rho - 1/\rho)/4`$ across it. Then $`f`$'s Chebyshev coefficients on the panel are at most $`2M\rho^{-k}`$ in size [TREFETHEN-GAUSS (4.7)], and the rule takes $`T_k`$ exactly for $`k \lt 64`$ and for odd $`k`$, and errs by at most $`2 + 2/(k^2 - 1)`$ of the others on $`[-1, 1]`$ [TREFETHEN-GAUSS (5.6)]. So the integral over the panel errs by at most

```math
\left(2 + \frac{2}{4095}\right)\frac{M\rho^{-64}}{1 - \rho^{-2}}.
```

Any $`\rho`$ gives a bound, and the least of several is taken: a larger ellipse makes the power smaller and $`M`$ larger.

### 12.10 The output's kernel

What a host's band holds of a signal $`S`$ is $`x[n] = \int h(n - \tau)\,S(\tau)\,\mathrm{d}\tau`$, time in host samples, for the response $`h`$ of an ideal low-pass filter under a Kaiser window [KAISER],

```math
h(t) = 2c\,\mathrm{sinc}(2ct)\,\frac{\mathrm{I}_0(\beta\sqrt{1 - (t/\ell)^2})}{\mathrm{I}_0(\beta)}\quad(\left|t\right| \le \ell),\qquad \beta = 36,\qquad c = \frac{1}{2} - \frac{18}{\pi\ell},
```

whose half length $`\ell`$ is the one choice (`keptone-math::kernel`). The window's transform is $`\sinh(r)/r`$, $`r = \sqrt{\beta^2 - (2\pi\ell\nu)^2}`$, but for a factor [BARNETT-NUFFT (6)], and the response of $`h`$ at $`\nu`$ cycles a sample is what the filter's band takes of it, $`1 - E(2\pi\ell(c - \nu)) - E(2\pi\ell(c + \nu))`$, $`E(y)`$ the share of the transform beyond $`y`$. From $`y = \beta`$ on the transform is a sine under a falling envelope, so that $`E`$ is an alternating sum of lobes that fall and is nowhere larger than $`E(\beta) = (\mathrm{I}_0(\beta) - \mathrm{L}_0(\beta))/(2\,\mathrm{I}_0(\beta)) = 3.1\cdot 10^{-17}`$, $`\mathrm{L}_0`$ Struve's modified function. So the response is within $`2^{-53}`$ of 1 up to $`1/2 - 36/(\pi\ell)`$, falls from there to the Nyquist frequency, and is within $`2^{-53}`$ of 0 from it on, however high: what lies beyond the Nyquist frequency does not come back into the band. A half length whose cut $`c`$ would be 0 or below, $`\ell \le 36/\pi`$, has no kernel and is refused.

The integral's nodes $`t_i`$ (§12.9) lie anywhere between the outputs' instants, and each output takes those within $`\ell`$ of it, so that $`h`$ is not computed for every pair. Each value, with its weight $`W_i`$, is spread onto a grid of 4 points a sample [BARNETT-NUFFT], and an output is a sum over the grid:

```math
G_j = \sum_i W_i S(t_i)\,\varphi(j - 4t_i),\qquad \varphi(s) = \frac{\mathrm{I}_0(43\sqrt{1 - (s/8)^2})}{\mathrm{I}_0(43)}\quad(\left|s\right| \le 8),\qquad x[n] = \sum_m q_m\,G_{4n - m}.
```

The taps are $`q_m = \sum_j d_j\,h((m - j)/4)`$, $`d`$ the filter of 14 steps either side whose response is that of $`1/\hat{\varphi}`$ within $`2^{-62}`$ of itself over the band of $`h`$, an eighth of the grid's rate, and with $`\hat{\varphi}`$ nowhere more than 1, so that $`\sum_m q_m\varphi(s - m) = h(s/4)`$ but for the images of the band about the multiples of the grid's rate, of which $`\hat{\varphi}`$ leaves less than $`2^{-58}`$ of the band's own. φ between two points of the grid is a polynomial of degree 15 for each of the 16 points that it reaches, within $`2^{-62}`$ of it (`scripts/spreading.py`). The taps go to the first multiple of 16 steps at least 8 past the window's end, beyond which they add up to less than $`2^{-60}`$.

- **Rounding.** The taps are computed with two binary64 a number, $`\mathrm{I}_0`$ by its power series, and rounded once. With each $`h(m/4)`$ within $`3u`$ of itself and each tap within $`u`$, the response of the whole lies within $`u(1 + 0.75\sum\lvert h(m/4)\rvert + 0.763\sum\lvert q_m\rvert)`$ of 1 in the band and of 0 beyond the Nyquist frequency, a bound that comes with the kernel: $`13u`$ at $`\ell = 240`$, where the response of the taps as they are, taken in exact arithmetic, lies within $`0.5u`$.
- **The grid's step.** The filter $`d`$ raises the band's edge over 0 Hz by $`\hat{\varphi}(0)/\hat{\varphi}(1/8) = 1.6`$ and the grid's own roundings with it; on a grid of 2 points a sample it would raise them by 15. A sine through panels of 16 samples, the grid and the taps came out within $`0.66u`$ of itself at the root of the mean square on this grid, within $`2.6u`$ on that one.
- **The order of the sum.** Each side of an output's sum is taken from its end to the middle, in 16 sums, so that the many small terms are added up first.

### 12.11 Power series

Over a stretch of time a law made of others is taken as a polynomial, with a bound of what the polynomial leaves out (`keptone-math::series`): a function on $`[-1, 1]`$, the time from the stretch's middle in halves of its length, as its terms $`c_k s^k`$ up to $`s^{24}`$ and a number $`r`$ that the rest of it passes nowhere there.

- **Numbers, lines, exponentials and waves.** A number and a line leave nothing out. $`a\,2^{bs}`$ has the terms $`a(b\,\ln\,2)^k/k!`$, and $`\sin\,2\pi(\theta + bs)`$ and its cosine $`(2\pi b)^k/k!`$ times one of the two at $`s = 0`$. The terms end at the first that is below $`2^{-64}`$ of the function's size and whose index passes twice $`\left|b\,\ln\,2\right|`$ or $`\left|2\pi b\right|`$: each after it is at most half of the one before, so that $`r`$ is twice its size.
- **Sums, products and integrals** are those of the terms. What a product has beyond $`s^{24}`$ goes into $`r`$ by its size, with the rest of each factor times the largest size of the other; and the rest of an integral from 0 is no larger than that of the function, as $`\left|s\right| \le 1`$.
- **Powers of 2 and logarithms** come from their derivatives. The terms $`e_n`$ of $`2^q`$ and $`l_n`$ of $`\log_2 m`$ follow from those before them,

```math
n\,e_n = \ln 2\sum_{j=1}^{n} j\,q_j\,e_{n-j},\qquad n\,l_n\,m_0 = n\,m_n\log_2\mathrm{e} - \sum_{j=1}^{n-1} (n - j)\,l_{n-j}\,m_j,
```

  and what is left out follows from how large the function is on a wider disc. Where it is at most $`M`$ in size for $`\left|s\right| \le R`$, its $`n`$-th term is at most $`MR^{-n}`$ (Cauchy's estimate), and all of them from $`s^{25}`$ on add up to at most $`MR^{-25}/(1 - 1/R)`$. For $`2^{q - q_0}`$ that size is $`2`$ to $`\sum_{j \ge 1}\left|q_j\right|R^j`$; for $`\log_2(m/m_0)`$ it is 1 where $`\sum_{j \ge 1}\left|m_j\right|R^j \le m_0/2`$. The least over $`R`$ = 4, 8, 16 and 32 is taken. The operand's own rest $`r`$ adds the power's largest size times $`r`$, for $`r \le 1`$, and $`2r\log_2\mathrm{e}/m_0`$ to the logarithm.
- **Where nothing can be said** the bound is infinite: a power of 2 that moves too far, a logarithm of what comes within half of its middle value of 0. The stretch is then halved. Each halving takes the $`n`$-th term down by $`2^n`$ and what is left out by $`2^{25}`$, so that a few of them are enough for any law on its scale.
- **Sizes on wider discs.** $`\sum\left|c_k\right|R^k`$ and $`\sum k\left|c_k\right|R^{k-1}`$ bound the polynomial and its slope for $`\left|s\right| \le R`$: from them come the bounds of a panel (§12.9).

Previous: [11. Internal oversampling](11-oversampling.md) · Next: [13. Voices](13-voices.md)

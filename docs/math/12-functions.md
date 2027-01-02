<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 12. Elementary functions (`mutos-math`, `keptone-math`)

The sine and cosine of turns, the exponentials and the logarithms, §12.1 and §12.3 to §12.5, are those of `mutos-math`, MUTOS's crate of elementary functions, which the repository holds as MUTOS has it (`docs/DEPENDENCIES.md`); the rest is `keptone-math`'s own. The engine and the tools compute every elementary function with these, never with the system's libm (§0.2).

| Function | Error at most, in ulp | Error at most, relatively |
| --- | --- | --- |
| `sin2pi`, `cos2pi` | 0.503 | $`1.006u`$ |
| `exp2` | 0.505 | $`1.01u`$ |
| `exp2m1`, `log2` | 0.504 | $`1.008u`$ |
| `log2p1` | 0.507 | $`1.014u`$ |

These are bounds of the distance from the exact value, of which rounding alone may take half an ulp: they follow from what each formula leaves out and from its roundings (MUTOS's `scripts/math_bounds.py`). A result below $`2^{-900}`$ in size, which only an argument of about that size gives, may be 2 ulp or $`4\cdot2^{-1074}`$ off instead, but for $`2^z`$, whose bound holds in units of $`2^{-1074}`$ down to 0; and a result of 0 may have either sign. The tests hold the functions to [CORE-MATH]'s correctly rounded ones, and sinc and the discrete Fourier transforms of §12.6 and §12.7, which CORE-MATH does not have, to references computed with mpmath (§16).

Each function takes its argument apart, exactly, into a place of a table and a rest so small that a polynomial of a few terms gives what it adds. The table has the function's value at the place as two binary64, and the largest terms are taken as their rounded sum and what that leaves: only the last sum of all rounds at the size of the result, and what comes before it errs by a few thousandths of that.

The engine takes the sine at many values at once as well, by kernels in assembly for the instructions that the processor has (DESIGN §10), and §9.4's sine that hears itself, for which the compiler sets the values side by side in the processor's vectors, both sides of each choice computed and one of them taken (`keptone_math::lanes`). Each value's result meets the function's bound, wherever it lies and whatever lies beside it.

### 12.1 sin and cos of turns

$`\mathrm{sin2pi}(x) = \sin\,2\pi x`$. x less its nearest whole number is $`i/128 + t`$ with $`\left|t\right| \le 1/256`$, exactly. With $`S = \sin(2\pi i/128)`$ and $`D = 2\pi\cos(2\pi i/128)`$ from the table,

```math
\sin\,2\pi x = S + Dt + \left(S\,(\cos\,2\pi t - 1) + Dt\left(\frac{\sin\,2\pi t}{2\pi t} - 1\right)\right),
```

whose last bracket, two polynomials of three terms in $`t^2`$, is at most 0.0003 in size. `cos2pi` is the sine a quarter of a turn on, and one reduction serves where both are asked for.

### 12.2 sinc

- For $`\left|u\right| \ge 2^{-6}`$: $`\mathrm{sinc}(u) = \mathrm{sin2pi}(u/2)/(\pi u)`$, with $`\pi u`$ as a double-double.
- Below: an even Taylor polynomial to degree 12, exact to < 1 ulp on that range.

Target: ≤ 2 ulp.

### 12.3 Exponentials

$`\exp_2(z) = 2^z`$. $`z = n/128 + r`$, n a whole number and $`\left|r\right| \le 1/256`$, exactly, and $`2^{n/128} = s(1 + \delta)`$, s the nearest binary64, from a table of 128 whose exponent takes the rest of n. With $`2^r - 1 = r\ln\,2 + r^2 q(r)`$, q a polynomial of four terms, the result is $`s + sp`$, one fused operation, with $`p = r\ln\,2 + r^2 q(r) + \delta`$, at most 0.0028 in size. On the scales and at the defaults, gains are bounded away from subnormals (§13.4). $`\mathrm{e}^{-x} = \exp_2(-x\,\log_2\,\mathrm{e})`$.

### 12.4 Logarithms

$`\log_2\,x`$. $`x = 2^{k} z`$ from the exponent bits, exactly, z from 0.6855 to 1.371 in one of 128 intervals, for each of which the table has a number c of few bits, nearly the inverse of all numbers in it. So $`r = zc - 1`$ is exact and at most 0.0053 in size, and $`\log_2\,x = (k - \log_2\,c) + r\log_2\,\mathrm{e} + r^2 q(r)`$, q a polynomial of seven terms. c is 1 for the interval about 1, so that the result keeps its relative accuracy where x is near 1. $`\mathrm{log2p1}(x) = \log_2(1 + x)`$ takes $`1 + x`$ as its rounded sum and what that leaves, so that a ratio near 1, as §4.3's, written as 1 plus its small part, loses nothing to its rounding. $`\ln\,x = \log_2\,x\cdot\ln\,2`$.

### 12.5 exp2m1

$`\mathrm{exp2m1}(z) = 2^{z} - 1`$, without the cancellation of $`\exp_2(z) - 1`$ near 0: $`s - 1`$ and $`sp`$ of §12.3 are summed exactly, up to the last sum of all. It gives the closed forms of §4.3 and §7.3.

### 12.6 The discrete Fourier transform

$`y_k = \sum_{j=0}^{N-1} x_j\,\mathrm{e}^{-2\pi\mathrm{i}jk/N}`$ for $`N = 2^t`$, which the measures of §16 take, by radix-2 decimation in time: the inputs in bit-reversed order, then $`t`$ stages of butterflies $`(a, b) \to (a + wb, a - wb)`$, with $`w = \mathrm{e}^{-2\pi\mathrm{i}k/N}`$ from `cos2pi` and `sin2pi` at the exact $`k/N`$ and each part of a product $`wb`$ one fused step. Every operation is in one order for one $`N`$, so that the transform is the same number wherever its input is (§0.2). Each stage maps its input to $`\sqrt{2}`$ times a unitary map of it, so that where each stage's roundings are within η of its result in the 2-norm, the transform is within $`((1 + \eta)^t - 1)\left\|y\right\|_2`$ of its exact value, below $`t\eta\left\|y\right\|_2/(1 - t\eta)`$ where $`t\eta \lt 1`$, as [HIGHAM] Theorem 24.2 bounds it with $`\eta = \mu + \gamma_4(\sqrt{2} + \mu)`$, $`\gamma_4 = 4u/(1 - 4u)`$, for products not fused. Here a product errs by at most $`(2u + u^2)\left|w\right|\left|b\right|`$, the twiddle by μ, the error of `cos2pi` and `sin2pi`, at most $`1.006u`$, and each part of the two sums rounds once, so that $`\eta = \mu + 3u`$ to first order, a stage's error as [BRISEBARRE-FFT] Theorem 7 has it for fused products, below $`4.01u`$, and the bound is below $`4.02tu\left\|y\right\|_2`$. Real data take the transform of their complex form, and its bins up to $`N/2`$.

### 12.7 The discrete Fourier transform of any length

$`X_k = \sum_{n=0}^{N-1} x_n\,\mathrm{e}^{-2\pi\mathrm{i}kn/N}`$ for $`k`$ from 0 to $`K - 1`$, for any $`N`$ and any $`K`$, those beyond $`N`$ being the bins of $`k \bmod N`$, which the measure between two rates takes (§16.1), by Bluestein's identity $`kn = (k^2 + n^2 - (k - n)^2)/2`$ [BLUESTEIN]: with the chirp $`w_m = \mathrm{e}^{-\pi\mathrm{i}m^2/N}`$, $`X_k = w_k c_k`$ for the convolution $`c_k = \sum_n a_n\overline{w_{k-n}}`$ of $`a_n = x_n w_n`$, which takes $`J = N + K - 1`$ values of $`\overline{w}`$. Three transforms of §12.6 of length $`L`$, the least power of two at least $`J`$, take it: $`A`$ of the $`a_n`$ padded with zeros, $`B`$ of $`\overline{w_m}`$ for $`m`$ from $`-(N - 1)`$ to $`K - 1`$ placed at $`m \bmod L`$, and $`c`$ the conjugate of the transform of the conjugates of the products $`A_j B_j`$, divided by $`L`$, exactly. Each $`w_m`$ takes its phase $`m^2/(2N) \bmod 1`$ from the integer $`m^2 \bmod 2N`$, exact, over $`2N`$, as a number in $`[-1/2, 1/2]`$ rounded once, so that it errs by at most $`\chi = \pi u + \mu(1 + \pi u)`$, below $`4.15u`$, μ the error of `cos2pi` and `sin2pi` (§12.6); each product of two complex numbers is two fused steps a part, within $`p = (2 + u)u`$ of the product of their sizes. Every operation is in one order for one $`N`$ and $`K`$, so that the bins are the same numbers wherever their input is (§0.2). Real data take the bins of their complex form.

The transform gives a bound of its bins' error with them, a posteriori. With $`\varepsilon = \ell\eta/(1 - \ell\eta)`$ the bound of §12.6 at length $`L = 2^\ell`$, $`\sigma = \chi + p(1 + \chi)`$ the error of a product by a chirp, $`\delta = \sigma + \varepsilon(1 + \sigma)`$ and $`\delta' = \chi + \varepsilon(1 + \chi)`$, $`A`$ and $`B`$ are within $`\sqrt{L}\left\|x\right\|_2\delta`$ and $`\sqrt{LJ}\,\delta'`$ of their exact values in the 2-norm, and their products within $`\left\|\hat{A} - A\right\|_2 \mathrm{max}\lvert\hat{B}_j\rvert + \mathrm{max}\lvert A_j\rvert\left\|\hat{B} - B\right\|_2 + p\left\|\hat{A}\right\|_2 \mathrm{max}\lvert\hat{B}_j\rvert`$, so that the convolution is within

```math
E = \left\|x\right\|_2(\rho\hat{B}_\infty + \delta\delta'\sqrt{LJ}) + \delta'\sqrt{J}\,\hat{A}_\infty,\qquad \rho = \delta + p(1 + \delta) + \varepsilon(1 + p)(1 + \delta),
```

$`\hat{A}_\infty`$ and $`\hat{B}_\infty`$ the largest $`\lvert\hat{A}_j\rvert`$ and $`\lvert\hat{B}_j\rvert`$ as the transform computes them, each $`\lvert z\rvert`$ taken at most $`\lvert\mathrm{Re}\,z\rvert + \lvert\mathrm{Im}\,z\rvert`$, and the bins are within $`E + \sigma(\sqrt{N\lceil K/N\rceil}\left\|x\right\|_2 + E)`$ of their exact values in the 2-norm, whose own is at most $`\sqrt{N\lceil K/N\rceil}\left\|x\right\|_2`$ by Parseval's identity. The largest $`\lvert B_j\rvert`$, a sum of a chirp's $`J`$ values, is some $`2.2\sqrt{N}`$, where $`\left\|\overline{w}\right\|_1 = J`$ would overstate it by $`\sqrt{N}`$, and the largest $`\lvert A_j\rvert`$ is a few $`\left\|x\right\|_2`$ for an input that does not follow the chirp: for $`N`$ from 1000 to 768 000 and $`K`$ a tenth of it, the bound lies between $`490u`$ and $`970u`$ of $`\sqrt{N}\left\|x\right\|_2`$, the 2-norm of the whole transform. $`\left\|x\right\|_2`$ is taken from its computed sum of squares, raised by $`(N + 4)u`$ and by the squares that underflow; results below binary64's normal numbers add at most $`2^{-1070}\sqrt{L}(1 + \hat{A}_\infty + \hat{B}_\infty)`$; the bound is raised by $`2^{-40}`$ of itself for its own roundings; and it is $`+\infty`$ where $`(N + 4)u`$ passes $`2^{-10}`$, beyond which its analysis does not hold, and where the input is not finite. The bins are finite wherever $`\sum_n\lvert x_n\rvert`$ is below binary64's largest number over $`2LJ`$.

### 12.8 The rules of a panel

A panel is an interval inside which a function is analytic. Its integral over the panel is taken from its values at $`n`$ nodes $`x_j`$ on $`[0, 1]`$ with weights $`w_j`$ (`keptone-math::panel`),

```math
\int_0^1 f\,\mathrm{d}x \approx \sum_j w_j f(x_j).
```

- **Up to 56 nodes**, $`n = 8, 16, \ldots, 56`$, they are Gauss–Legendre's: $`x_j = (1 + t_j)/2`$ with the roots $`t_j`$ of the Legendre polynomial $`P_n`$, and with the weights by which polynomials of degree $`2n - 1`$ at most are integrated exactly.
- **From 64 on**, $`n = 64, 72, 80, 96, 112, 128`$, a polynomial takes them inwards [HALE-TREFETHEN (4.3)]: $`x_j = (1 + g(t_j))/2`$, each weight times $`g'(t_j)`$, with arcsin's series up to $`t^9`$ scaled to give 1 at 1,

```math
g(t) = \frac{40320\,t + 6720\,t^3 + 3024\,t^5 + 1800\,t^7 + 1225\,t^9}{53089}.
```

  Gauss–Legendre's nodes crowd toward a panel's ends and lie $`\pi/2`$ times as far apart in its middle as even ones would, where a wave needs them as much as anywhere; moved, they lie no more than 1.2 times as far apart.

The weights are the binary64 nearest to their values, and each node is the sum of two, the nearest to it and the nearest to the rest (`scripts/panel_rule.py`): on a panel of 16 samples a node's rounding alone would move it by up to $`8u`$ of a sample, and an integral by as much times its integrand's slope.

What a rule leaves out of another function follows from how large it is off the real line. Let $`\lvert f\rvert \le M`$ inside the ellipse with foci at 0 and 1 whose semiaxes sum to $`\rho/2`$, $`\rho \gt 1`$: it reaches $`(\rho + 1/\rho)/4`$ from 1/2 along the real line and $`(\rho - 1/\rho)/4`$ across it. Then $`f`$'s Chebyshev coefficients on the panel are at most $`2M\rho^{-k}`$ in size [TREFETHEN-GAUSS (4.7)], and Gauss–Legendre's rule takes $`T_k`$ exactly for $`k \lt 2n`$ and for odd $`k`$, and errs by at most $`2 + 2/(k^2 - 1)`$ of the others on $`[-1, 1]`$ [TREFETHEN-GAUSS (5.6)]. So the integral over the panel errs by at most

```math
\varepsilon M,\qquad \varepsilon = \gamma\left(2 + \frac{2}{4n^2 - 1}\right)\frac{\rho^{-2n}}{1 - \rho^{-2}},
```

$`\gamma = 1`$. A rule whose nodes $`g`$ moves is Gauss–Legendre's for $`f((1 + g(t))/2)\,g'(t)`$ [HALE-TREFETHEN (Theorem 2.2)]. So the same holds of it with the ρ of an ellipse and with $`M`$ the size of $`f`$ on what $`g`$ makes of that ellipse, $`\gamma`$ being the largest that $`\lvert g'\rvert`$ is there. What $`g`$ makes of the ellipse $`53089/40320 = 1.317`$ times as high as $`h`$ lies within $`h`$ of the real line and within $`1/2 + 3.6h^2`$ of the panel's middle along it, for the heights $`h`$ that are taken, 0.11, 0.14 and 0.18 of the panel's length, and $`\gamma \le 2.56`$: the script checks it at points of the ellipses as close to one another as $`g`$'s slope asks for. Of a function that grows fast off the real line, as a deeply modulated wave does, a region so low so tells as much as an ellipse 1.3 times as high.

Any region gives a bound. A higher one makes the power of ρ smaller and $`M`$ larger. Of a sine by itself the rule of 128 nodes leaves out less than $`2^{-53}`$ up to 69 turns on a panel, by these bounds, and as many nodes that stay would up to 60.

### 12.9 The output's kernel

What a host's band holds of a signal $`S`$ is $`x[n] = \int h(n - \tau)\,S(\tau)\,\mathrm{d}\tau`$, time in host samples, for the response $`h`$ of an ideal low-pass filter under a Kaiser window [KAISER],

```math
h(t) = 2c\,\mathrm{sinc}(2ct)\,\frac{\mathrm{I}_0(\beta\sqrt{1 - (t/\ell)^2})}{\mathrm{I}_0(\beta)}\quad(\left|t\right| \le \ell),\qquad \beta = 36,\qquad c = \frac{1}{2} - \frac{18}{\pi\ell},
```

whose half length $`\ell`$ is the one choice (`keptone-math::kernel`). The window's transform is $`\sinh(r)/r`$, $`r = \sqrt{\beta^2 - (2\pi\ell\nu)^2}`$, but for a factor [BARNETT-NUFFT (6)], and the response of $`h`$ at $`\nu`$ cycles a sample is what the filter's band takes of it, $`1 - E(2\pi\ell(c - \nu)) - E(2\pi\ell(c + \nu))`$, $`E(y)`$ the share of the transform beyond $`y`$. From $`y = \beta`$ on the transform is a sine under a falling envelope, so that $`E`$ is an alternating sum of lobes that fall and is nowhere larger than $`E(\beta) = (\mathrm{I}_0(\beta) - \mathrm{L}_0(\beta))/(2\,\mathrm{I}_0(\beta)) = 3.1\cdot 10^{-17}`$, $`\mathrm{L}_0`$ Struve's modified function. So the response is within $`2^{-53}`$ of 1 up to $`1/2 - 36/(\pi\ell)`$, falls from there to the Nyquist frequency, and is within $`2^{-53}`$ of 0 from it on, however high: what lies beyond the Nyquist frequency does not come back into the band. A half length whose cut $`c`$ would be 0 or below, $`\ell \le 36/\pi`$, has no kernel and is refused.

The integral's nodes $`t_i`$ (§12.8) lie anywhere between the outputs' instants, and each output takes those within $`\ell`$ of it, so that $`h`$ is not computed for every pair. Each value, with its weight $`W_i`$, is spread onto a grid of 4 points a sample [BARNETT-NUFFT], and an output is a sum over the grid:

```math
G_j = \sum_i W_i S(t_i)\,\varphi(j - 4t_i),\qquad \varphi(s) = \frac{\mathrm{I}_0(43\sqrt{1 - (s/8)^2})}{\mathrm{I}_0(43)}\quad(\left|s\right| \le 8),\qquad x[n] = \sum_m q_m\,G_{4n - m}.
```

The taps are $`q_m = \sum_j d_j\,h((m - j)/4)`$, $`d`$ the filter of 14 steps either side whose response is that of $`1/\hat{\varphi}`$ within $`2^{-62}`$ of itself over the band of $`h`$, an eighth of the grid's rate, and with $`\hat{\varphi}`$ nowhere more than 1, so that $`\sum_m q_m\varphi(s - m) = h(s/4)`$ but for the images of the band about the multiples of the grid's rate, of which $`\hat{\varphi}`$ leaves less than $`2^{-58}`$ of the band's own. φ between two points of the grid is a polynomial of degree 15 for each of the 16 points that it reaches, within $`2^{-62}`$ of it (`scripts/spreading.py`), so that all the values between two points go onto the grid at once, by the 16 sums of their products with the powers of their places there; what one gives a point lies within $`2.1u`$ of its size of the exact product. The taps go to the first multiple of 16 steps at least 8 past the window's end, beyond which they add up to less than $`2^{-60}`$.

- **Rounding.** The taps are computed with two binary64 a number, $`\mathrm{I}_0`$ by its power series, and rounded once. With each $`h(m/4)`$ within $`3u`$ of itself and each tap within $`u`$, the response of the whole lies within $`u(1 + 0.75\sum\lvert h(m/4)\rvert + 0.763\sum\lvert q_m\rvert)`$ of 1 in the band and of 0 beyond the Nyquist frequency, a bound that comes with the kernel: $`13u`$ at $`\ell = 240`$, where the response of the taps as they are, taken in exact arithmetic, lies within $`0.5u`$.
- **The grid's step.** The filter $`d`$ raises the band's edge over 0 Hz by $`\hat{\varphi}(0)/\hat{\varphi}(1/8) = 1.6`$ and the grid's own roundings with it; on a grid of 2 points a sample it would raise them by 15. A sine through panels of 16 samples, the grid and the taps came out within $`0.66u`$ of itself at the root of the mean square on this grid, within $`2.6u`$ on that one.
- **The sum over the grid** (`keptone-math::sums`) grows with the kernel's length, and so with the square of the host's rate. So only the 129 taps within 16 samples of an output's instant, beyond which the kernel is a fiftieth of its largest value at the most, are multiplied one by one, from either end to the middle in 16 sums, so that the small terms are added up first. The others are taken for a block of $`K`$ points at a time, a power of 2 from 64 on, which gives $`K/4`$ outputs. With the block's points $`g_j`$ and those $`g'_j`$ of the block before it, and with the taps in runs $`q_j`$ of $`K`$,

```math
G(z) = \sum_{j=0}^{K-1}(g_j - \mathrm{i}g'_j)\,z^j,\qquad Q(z) = \sum_{j=0}^{K-1} q_j z^j,\qquad G(z)\,Q(z) \equiv \sum_{j=0}^{K-1}(s_j + \mathrm{i}t_j)\,z^j\pmod{z^K - \mathrm{i}},
```

  and $`s_j`$ is what the run gives at the point $`j`$, $`\sum_m q_m g_{j-m}`$ with $`g'_{K+j-m}`$ where $`j \lt m`$, since $`z^{-K} = -\mathrm{i}`$ takes the block before to where it lies. So the values of $`G`$ at the $`K`$ roots of $`z^K = \mathrm{i}`$ are computed once for each block and kept, each run's values are multiplied by those of the block that lies as many blocks back, and the products are added up. The taps' runs are shifted by three points, so that the outputs are the coefficients of $`z^0`$, $`z^4`$, … of the sum. These are those of a polynomial in $`z^4`$, whose values are a quarter of the sums over the four roots with the same fourth power, so that the way back is one of $`K/4`$ points.
- **The transform.** The rest of a polynomial $`a + z^m b`$ modulo $`z^{2m} - w^2 = (z^m - w)(z^m + w)`$ goes over into its rests $`a + wb`$ and $`a - wb`$ modulo the two factors, from $`z^K - \mathrm{i}`$ down to the roots in $`\log_2 K`$ stages; the blocks of a stage each have a $`w`$ of their own. After three stages the eight blocks lie side by side in the processor's vectors.
- **Its rounding.** A stage adds no more than §12.6's $`\eta = 4.01u`$ to the relative error in the 2-norm, a product with its root $`3.1u`$, and the sum over $`P`$ runs, each of four complex products by two fused steps a part in one of two sums, $`5.7Pu`$. So an output lies within $`(12.1\,\log_2 K + 5.7P)\,u\sum_p \lVert g_p\rVert_2 \lVert q_p\rVert_2`$ of its exact sum, $`g_p`$ the $`2K`$ points that the run $`q_p`$ meets, and the near taps are 0 in the runs. In effect: sines of any frequency came out within $`0.6u`$ of their amplitude at the root of the mean square and within $`2.7u`$ of it at the most, with blocks of 64 points at 48 kHz and with those of 1024 at 768 kHz.

### 12.10 Power series

Over a stretch of time a law made of others is taken as a polynomial, with a bound of what the polynomial leaves out (`keptone-math::series`): a function on $`[-1, 1]`$, the time from the stretch's middle in halves of its length, as its terms $`c_k s^k`$ up to $`s^{24}`$ and a number $`r`$ that the rest of it passes nowhere there.

- **Numbers, lines and exponentials.** A number and a line leave nothing out. $`a\,2^{bs}`$ has the terms $`a(b\,\ln\,2)^k/k!`$, which end at the first that is below $`2^{-64}`$ of the function's size and whose index passes twice $`\left|b\,\ln\,2\right|`$: each after it is at most half of the one before, so that $`r`$ is twice its size.
- **Sums, products and integrals** are those of the terms. What a product has beyond $`s^{24}`$ goes into $`r`$ by its size, with the rest of each factor times the largest size of the other; and the rest of an integral from 0 is no larger than that of the function, as $`\left|s\right| \le 1`$.
- **Powers of 2, logarithms and waves** come from their derivatives. The terms $`e_n`$ of $`2^q`$, $`l_n`$ of $`\log_2 m`$, and $`s_n`$ and $`c_n`$ of $`\sin\,2\pi q`$ and $`\cos\,2\pi q`$ follow from those before them,

```math
n\,e_n = \ln 2\sum_{j=1}^{n} j\,q_j\,e_{n-j},\qquad n\,l_n\,m_0 = n\,m_n\log_2\mathrm{e} - \sum_{j=1}^{n-1} (n - j)\,l_{n-j}\,m_j,
```

```math
n\,s_n = 2\pi\sum_{j=1}^{n} j\,q_j\,c_{n-j},\qquad n\,c_n = -2\pi\sum_{j=1}^{n} j\,q_j\,s_{n-j},
```

  and what is left out follows from how large the function is on a wider disc. Where it is at most $`M`$ in size for $`\left|s\right| \le R`$, its $`n`$-th term is at most $`MR^{-n}`$ (Cauchy's estimate), and all of them from $`s^{25}`$ on add up to at most $`MR^{-25}/(1 - 1/R)`$. For $`2^{q - q_0} - 1`$ that size is $`2`$ to $`\sum_{j \ge 1}\left|q_j\right|R^j`$, less 1, and for what the two waves move by $`\mathrm{e}`$ to $`2\pi`$ times that sum, less 1; for $`\log_2(m/m_0)`$ it is $`2x`$ where $`\sum_{j \ge 1}\left|m_j\right|R^j = xm_0`$ and $`x \le 1/2`$. The least over $`R`$ = 4, 8, 16 and 32 is taken. The terms end once as many as their sums look back on lie below $`2^{-64}`$ of how far the function moves, or of its size where it moves further than that. So a function that hardly moves leaves hardly anything out, however short the stretch, and one of which it is a small part finds a stretch that is short enough. The operand's own rest $`r`$ adds the power's largest size times $`r`$, for $`r \le 1`$, $`2r\log_2\mathrm{e}/m_0`$ to the logarithm and $`2\pi r`$ to a wave.
- **Where nothing can be said** the bound is infinite: a power of 2 that moves too far, a logarithm of what comes within half of its middle value of 0. The stretch is then halved (§11.3). Each halving takes the $`n`$-th term down by $`2^n`$ and what is left out by $`2^{25}`$, so that a few of them are enough for any law on its scale.
- **Sizes on wider discs.** $`\sum\left|c_k\right|R^k`$ and $`\sum k\left|c_k\right|R^{k-1}`$ bound the polynomial and its slope for $`\left|s\right| \le R`$: from them come the bounds of the panels (§11.2).

### 12.11 Minors of a matrix of series

How far loops are from a gain of 1 (§9.6) is told by the leading principal minors of $`I - M`$, $`M`$ a matrix of up to as many rows as operators are fed back, whose entries are functions over a stretch (§12.10). A quotient of such functions may leave nothing that can be said of it, so that they are found without one (`keptone-engine::loop_gain`), by Samuelson's way, which Berkowitz took for its want of divisions [BERKOWITZ]. The first $`r`$ rows and columns of $`M`$ are those before them, $`A`$, with a column $`C`$ on the right, a row $`R`$ below and a corner $`m`$; and the coefficients of their characteristic polynomial, from the highest power on, are those of $`A`$'s times the matrix of $`r + 1`$ rows and $`r`$ columns each of whose columns is

```math
1,\quad -m,\quad -RC,\quad -RAC,\quad -RA^2C,\quad \ldots,\quad -RA^{r-2}C
```

from its diagonal down. At 1 the polynomial is the minor, $`\det(I - M)`$ of these rows and columns. Each is a sum of products along closed ways through the matrix, none of which is large where the loops' gain is below 1, so that their roundings are some $`u`$ times as many as there are of them; and each has the bound of what it leaves out as every series does.

Of numbers the same is found by elimination, which needs no exchange of rows: the minors are the products of its pivots, and as soon as one of these is not above 0 the largest eigenvalue is not below 1. So a stretch over which the largest of the entries leave $`B`$ below the onset, or the least of them already have an eigenvalue of 1 or more, as $`B`$ rises with each of them, asks for no series.

Previous: [11. The output as an integral](11-output-integral.md) · Next: [13. Voices](13-voices.md)

<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: GPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU General Public License, version 3 or any later version
(LICENSES/GPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 10. Antialiasing of phase modulation (`keptone-math::adaa`, `keptone-engine::graph`)

Antiderivative antialiasing averages each operator's output, $`\sin\,2\pi x(t)`$ with $`x`$ linear between samples, against a kernel in time: for the order $`r`$, the cardinal B-spline of order $`r`$, a box of one sample convolved with itself $`r - 1`$ times, centred $`D_r`$ before the operator's instant (§10.5). So it filters $`x(t)`$ by that kernel exactly, and its response is $`\mathrm{sinc}^r(f/f_{\mathrm{e}})`$ for every partial whose $`x`$ is linear, whatever the increments, as the equaliser (§10.7) and the alias metric (§16.1) take it. Each sample contributes the integrals over it of $`t^k\,\sin\,2\pi x(t)`$, $`k \lt r`$, which every kernel that covers the sample shares, each in closed form in the sample's increment and with bounded weights, so that a stalled or reversing phase cancels nothing: ADAA-1 is the box (§10.2) and ADAA-2 the tent (§10.3), and a higher order adds the integrals of higher powers of $`t`$. A feedback stage's operators (§10.8) and the parts of a sample that a jump splits (§10.9) take the same integrals.

### 10.1 Input

For operator $`k`$ at engine sample $`n`$:

```math
x_n = \theta_k(t_n - s_k) + \mu_k[n]
```

- $`s_k`$ is the evaluation offset of §10.5.
- The **unwrapped** increment $`\Delta_n = x_n - x_{n-1}`$ is computed directly as (phase increment) + (difference of $`\mu`$). It is never the difference of wrapped values. Where the phase jumps inside a kernel's support, the increment is taken on each side of the jump, as §10.9 says.

### 10.2 First order (ADAA-1)

ADAA-1 [PARKER-ADAA] interpolates $`x`$ linearly between samples, applies $`\sin\,2\pi(\cdot)`$ in continuous time, and averages over one sample. For the sine this has a **closed form**:

```math
\hat y_n = \int_0^1 \sin\,2\pi(x_{n-1} + \tau\Delta_n)\,\mathrm{d}\tau = \frac{\cos\,2\pi x_{n-1} - \cos\,2\pi x_n}{2\pi\Delta_n} = \mathrm{sinc}(\Delta_n)\,\sin(2\pi(x_n - \Delta_n/2))
```

Here $`\mathrm{sinc}\,u = \sin(\pi u)/(\pi u)`$.

- The 0/0 of the general formula disappears: sinc is evaluated stably (§12.2).
- The delay is ½ sample. The frequency response is $`\mathrm{sinc}(f/f_{\mathrm{e}})`$.
- The kernel takes $`x_{n-1}`$ and $`\Delta_n`$, and reduces $`x_{n-1}`$ exactly to $`[-1/2, 1/2]`$ first (§12.1). Target: within $`9 \cdot 2^{-53}`$ absolute (§16).

### 10.3 Second order (ADAA-2, default)

ADAA-2 averages $`\sin\,2\pi x(t)`$ against the tent of two samples about $`x_{n-1}`$, ADAA-1's box convolved with itself: with $`r`$ the reduced $`x_{n-1}`$, $`m = r + \Delta_n/2`$ and $`m' = r - \Delta_{n-1}/2`$, in closed form,

```math
\hat y_n = \frac{1}{2}\left(\mathrm{sinc}\,\Delta_{n-1}\,\sin\,2\pi m' + \mathrm{sinc}\,\Delta_n\,\sin\,2\pi m\right) + \frac{\cos\,2\pi m\,\mathrm{sinc}'\Delta_n - \cos\,2\pi m'\,\mathrm{sinc}'\Delta_{n-1}}{2\pi}
```

the mean of the two samples' boxes, each about its own midpoint, and a correction by their slopes, each half the integral of §10.9 over one sample.

- It needs neither $`h`$ nor $`\tau_2`$ and divides by no quantity that can vanish; sinc and sinc′ are taken as §12.2 takes them. It costs about what one divided difference costs: each half a sine and cosine of its midpoint and the pair sinc, sinc′, the half of sample $`n - 1`$ computed once, at $`n - 1`$.
- The delay is 1 sample, and the response $`\mathrm{sinc}^2(f/f_{\mathrm{e}})`$ for every partial whose $`x`$ is linear, whatever its increments (§10.7).
- Check: a still phase gives $`\hat y = \sin\,2\pi x`$.
- A first-order analysis bounds each half by $`5.11u`$, at $`\left|\Delta\right| = 1/2`$, its midpoint rounded once, and the kernel by $`13.3u \approx 1.5 \cdot 10^{-15}`$; its target is derived as the other kernels' are (§16).

`adaa.order2_kernel = bilbao | triangular`, default `triangular`, the tent above. `bilbao` takes instead, for a plain operator, [BILBAO-ADAA]'s twice the second divided difference of $`F_2(x) = -\sin(2\pi x)/(4\pi^2)`$:

```math
\hat y_n = 2\,\frac{F_2[x_n, x_{n-1}] - F_2[x_{n-1}, x_{n-2}]}{x_n - x_{n-2}},\qquad F_2[a,b] = -\frac{\cos\,\pi(a+b)\,\mathrm{sinc}(a-b)}{2\pi}
```

- The two first differences are well conditioned in closed form. Only the outer quotient can cancel, when $`h = x_n - x_{n-2}`$ is small (a stalled or reversing phase in through-zero FM).
- When $`\left|h\right| \lt`$ `adaa.tau2` (default $`2^{-10}`$ turns, at most ¼, so that the expansion's remainder below stays under $`1.1 \cdot 10^{-3}`$ and its terms within binary64), use the symmetric expansion about $`a = (x_n + x_{n-2})/2`$, $`b = x_{n-1}`$:

  $`\displaystyle \hat y_n \approx 2\left(\partial_a F_2[a,b] + \frac{h^2}{24}\,\partial_a^3 F_2[a,b]\right),\qquad \partial_a F_2[a,b] = \frac{1}{2}\,\sin\,\pi(a+b)\,\mathrm{sinc}(a-b) - \frac{\cos\,\pi(a+b)\,\mathrm{sinc}'(a-b)}{2\pi}`$

  With $`d = a - b`$, the CAS of `scripts/adaa_derivatives.py` gives, and checks numerically:

  $`\displaystyle \partial_a^3 F_2[a,b] = \sin\,\pi(a+b)\cdot\left(\frac{3}{2}\,\mathrm{sinc}''(d) - \frac{\pi^2}{2}\,\mathrm{sinc}(d)\right) + \cos\,\pi(a+b)\cdot\left(\frac{3\pi}{2}\,\mathrm{sinc}'(d) - \frac{\mathrm{sinc}'''(d)}{2\pi}\right)`$

  sinc″ and sinc‴ come from their Taylor series below $`\left|d\right| = 1/4`$, and from $`u\,\mathrm{sinc}'' + 2\,\mathrm{sinc}' + \pi^2 u\,\mathrm{sinc} = 0`$ and its derivative above. The remainder of the expansion is at most $`(2\pi)^4 h^4/5760 \le 0.271h^4`$, which a still phase at a quarter turn reaches.
- Measured while writing this spec (`scripts/verify_spec_math.py`, in numpy, without the exact reduction of §12.1), against a 40-digit reference of the quotient:
  - The quotient alone errs 6·10⁻¹³ at $`\left|h\right| = 10^{-3}`$ and 7·10⁻⁸ at $`10^{-8}`$.
  - The expansion without the $`h^2`$ term errs 8·10⁻⁹ at $`10^{-4}`$.
  - With the $`h^2`$ term it errs 3·10⁻¹³ at $`10^{-3}`$. The crossover near $`2^{-10}`$ keeps the worst case about 3·10⁻¹³.
- Check: three equal points give $`\hat y = \sin\,2\pi x`$.
- The kernel takes $`x_{n-1}`$, $`\Delta_n`$ and $`\Delta_{n-1}`$, so that $`h = \Delta_n + \Delta_{n-1}`$, and reduces $`x_{n-1}`$ exactly first. Its quantities are formed so that none leaves binary64 where the result does not (§0.5): the expansion's half-difference as $`0.5\Delta_n - 0.5\Delta_{n-1}`$, which $`\Delta_n - \Delta_{n-1}`$ would take past binary64's largest number where the two lie near it with opposite signs, and $`h`$ as its half, $`0.5\Delta_n + 0.5\Delta_{n-1}`$, the quotient divided by that half and then by 2π, so that neither $`h`$ nor $`\pi h`$ leaves binary64 where the two lie near it with the same sign. Above the subnormals the halvings are exact, so that each sum rounds as the plain one does. Target: within $`\mathrm{max}(4.81u/\tau_2 + 4.35u,\ 0.271\tau_2^4 + 14u)`$ absolute, with $`u = 2^{-53}`$ and $`\tau_2`$ = `adaa.tau2`: $`5.5 \cdot 10^{-13}`$ for the default (§16). The first part bounds the quotient, whose rounding the division by $`\pi h`$ amplifies; the second, the expansion's remainder and rounding.
- The delay is 1 sample. For a steady partial (constant $`\Delta`$) the response is $`\mathrm{sinc}^2(f/f_{\mathrm{e}})`$.
- The formula is [BILBAO-ADAA]'s. It equals the triangular-kernel filtering of the piecewise-linear $`x(t)`$ **only when $`\Delta`$ is the same over both samples**. By the Hermite–Genocchi formula it is the integral of $`\sin\,2\pi\xi`$ against the hat B-spline on the knots $`x_{n-2}`$, $`x_{n-1}`$, $`x_n`$: a kernel in the phase, which a change of the increment reshapes and a reversal of the phase moves off $`x_{n-1}`$, where the triangular kernel is the tent of two samples in time. The two agree exactly where $`\Delta_n = \Delta_{n-1}`$ and differ elsewhere, most where the phase reverses: at $`\Delta_n = 0.3`$ and $`\Delta_{n-1} = -0.1`$ from a quarter turn, the triangular kernel gives 0.852 and Bilbao's 0.621.

A feedback stage (§10.8) and a sample whose support holds a jump (§10.9) take the tent under either setting: Bilbao's divided difference has no parts for a jump, and for the Kepler operator no closed form of the expansion that a reversing phase needs, where the tent's sides are integrals with bounded weights, in closed form at every speed. The alias metric measures `bilbao` beside the tent (§16.1), which decides whether the option stays.

### 10.4 Envelope gain

The output is $`\hat y_n \cdot g_k(t)`$, with $`g_k`$ evaluated at the kernel's centre: $`t_n - s_k - 1/(2f_{\mathrm{e}})`$ for ADAA-1, $`t_n - s_k - 1/f_{\mathrm{e}}`$ for ADAA-2. The EG's closed form evaluates at fractional times exactly (§4). Where the gain jumps inside the kernel's support, §10.9 says which value each part of it takes.

### 10.5 Delay alignment without delay lines

A kernel of order $`r`$ averages its operator's output about an instant $`D_r`$ before the one at which the operator is evaluated, $`D_1 = 1/(2f_{\mathrm{e}})`$ and $`D_2 = 1/f_{\mathrm{e}}`$ [WERNER-ADAA], and an operator that no kernel averages has $`D = 0`$: operator $`k`$, evaluated at $`t_n - s_k`$, outputs the signal at $`t_n - s_k - D_k`$, its stamp. For an edge $`j \to k`$ the modulator's stamp is the instant at which $`k`$ is evaluated, and every carrier stamps the output's instant $`t_n - s_{\mathrm{out}}`$:

```math
s_j = s_k - D_j,\qquad s_c = s_{\mathrm{out}} - D_c\ \text{for every carrier}\ c
```

The operators of a feedback SCC, solved together at one instant (§9), share one $`s`$; the outputs that leave the SCC are averaged as any operator's are (§10.8), with $`D = D_r`$.

$`s_{\mathrm{out}}`$ is fixed at activation, the same for every graph of `graph.operators` $`= N`$ operators, so that no patch, algorithm or part moves the output in time: the least whole number of engine samples, at least $`N D_r`$, or $`D_r`$ where `adaa.modulators` is false, for which $`s_{\mathrm{out}} f_{\mathrm{s}}`$ plus the decimators' delay (§11.2) is a whole number $`N_{\mathrm{lat}}`$ of host samples. No path to the output passes more than $`N`$ operators, so no $`s`$ is below 0. $`N_{\mathrm{lat}}`$ is the output's latency, which the host is told (DESIGN §7.1) and the offline renderer leaves out (DESIGN §11.5). At the defaults, ADAA-2 at $`M = 2`$, $`s_{\mathrm{out}}`$ is 6 engine samples, 3 host samples, to which the decimators' delay adds.

An operator takes every law and every event as they were at its own instant (§0.3): its phase, its gain and every other law of its patch, which are functions of time (§2.5, §4–§7), and its modulators' outputs, which are stamped there; the graph that joins them is the one at the output's instant (§8.3). It integrates its sample, the phase's increment and the relaxation's lag (§2.5, §9.6), between its own instants. The alignment so delays no signal and approximates nothing.

In a general graph (§8.4) an operator can be needed at several instants: one that modulates two operators whose paths to the output delay differently, a carrier that also modulates, or a component whose outputs reach operators of different stamps. Such an operator is evaluated once at the latest of its instants that lie whole engine samples apart, and an instant $`m`$ samples before that takes the output that the evaluation gave $`m`$ samples before: the same law at the same instant, exactly. Instants half a sample apart, which $`D_1`$ makes, are evaluated each, with what modulates them; an operator that is a carrier and, under `adaa.modulators = false`, a modulator gives the output its kernel's average and the operators it modulates its point value. So an operator is evaluated at most twice in a sample, and once under ADAA-2, whose instants lie whole samples apart; a carrier that modulates under `adaa.modulators = false` gives both its outputs from the same evaluation there. Every path from an operator of a built-in algorithm (§8.1) to the output has the same delay, at most $`4D_r`$, so that each of their operators is evaluated once. An operator on no path to the output has no instant and is not evaluated: nothing takes its outputs.

### 10.6 Limits

ADAA assumes $`x`$ is linear between samples. A modulator well above $`f_{\mathrm{e}}/4`$ bends it, and the residual alias then grows with the modulation index. `adaa.interp = linear | cubic`; `cubic` follows [ZB-INTERP] (later milestone). ADAA also does not remove aliasing already present in $`\mu`$. ADAA on modulators is on by default (`adaa.modulators = true`). Its kernel filters a modulator's output as it filters a carrier's (§10.7), so that a modulator's index falls by $`\mathrm{sinc}^r`$ of its frequency over $`f_{\mathrm{e}}`$, which no equaliser of the output undoes: a modulator of 10 kHz under ADAA-2 loses 4.2 % of its index at $`f_{\mathrm{e}}`$ = 88.2 kHz, 3.5 % at 96 kHz and 0.9 % at 192 kHz, a timbre that changes with the rate in the audible band (§0.3). The tests bound it across the rates, and the alias metric and the spectra across the rates choose the default (§16).

### 10.7 Passband droop

The response is $`\mathrm{sinc}^r(f/f_{\mathrm{e}})`$: at 20 kHz, −0.6 dB per order at $`f_{\mathrm{e}}`$ = 96 kHz and −3.2 dB per order at 44.1 kHz. The kernel of order $`r`$ is a box of one sample convolved with itself $`r - 1`$ times, so that where $`x`$ is linear between samples it filters the operator's output at each of its frequencies by $`\mathrm{sinc}^r`$, a response that an equaliser of the carriers' sum undoes, up to the error of that interpolation; a modulator's droop changes its index instead (§10.6). `adaa.droop_eq = auto | on | off`.

- `on`: each part's equaliser, a minimum-phase FIR at $`f_{\mathrm{e}}`$ (§14), keeps its response within `adaa.droop_eq_tolerance_db` (default 0.01 dB) of a target up to `output.passband_hz` (default min(20 kHz, 0.45 $`f_{\mathrm{s}}`$)). The target's boost is $`B(f) = -20r\,\log_{10}\mathrm{sinc}(f/f_{\mathrm{e}})`$ decibels taken through a soft minimum with the cap $`C`$ = `adaa.droop_eq_max_db` (default 6 dB), with $`w = C/8`$:

  $`\displaystyle S(B) = w\,\ln\frac{1 + \mathrm{e}^{-C/w}}{\mathrm{e}^{-B/w} + \mathrm{e}^{-C/w}} = \mathrm{min}(B, C) + w\cdot(\ln(1 + \mathrm{e}^{-8}) - \ln(1 + \mathrm{e}^{-\left|B - C\right|/w}))`$

  0 at 0 Hz, within $`w\,\mathrm{e}^{(B - C)/w}`$ of $`B`$ below the cap (0.0014 dB at the default 20 kHz, ADAA-2 and 96 kHz) and tending to the cap above it: a function of $`f`$ analytic over the band, where a cap's kink in the passband would leave its fit to converge as the reciprocal of its terms. At $`M = 1`$ the cap acts within the band: under ADAA-2 at 44.1 kHz the inverse reaches +6 dB at 19.53 kHz. The equaliser is designed at activation, without an FFT, the fit of its log magnitude within half the tolerance and its taps within the rest; the design is refused by name where its memory cannot be had.
  - **The target in binary64.** In nepers, with $`t = f/f_{\mathrm{e}}`$, $`b = -r\ln\,\mathrm{sinc}\,t`$, $`C' = C\ln\,10/20`$ and $`w' = C'/8`$, the target is $`L = \mathrm{min}(b, C') + w'\cdot(\ln(1 + \mathrm{e}^{-8}) - \ln(1 + \mathrm{e}^{-y}))`$, $`y = \left|C' - b\right|/w'`$. Below the cap it is taken as $`b - w'\ln(1 + k(\mathrm{e}^{b/w'} - 1))`$, $`k = \mathrm{e}^{-8}/(1 + \mathrm{e}^{-8})`$, through exp2m1 and log2p1 (§12.4, §12.5), so that its correction is formed relative to $`b`$: the form above takes it as the difference of two terms of $`w'`$'s size, which a cap far above $`b`$ makes far larger than $`b`$. Above the cap it is taken as written, through exp2 and log2p1. $`b`$ is within $`5.03ur`$ of its value; $`L`$'s slope in $`b`$ lies in (0, 1) and its slope in $`C'`$ is at most $`1.0001\,\mathrm{min}(b, C')/C'`$ in size, so that $`b`$'s error and $`C'`$'s, $`1.64u`$ relatively, reach it by at most themselves; and its own roundings add at most $`2.55ub`$ below the cap and $`1.42uC'`$ above it, $`b`$ and $`C'`$ being at most $`r\ln(\pi/2)`$ there. So $`L`$ is within $`\varepsilon_L = 7ur`$ of its value, and $`2^{-1072}`$ more where $`w'`$ is subnormal (`scripts/rounding_bounds.py`).
  - **The function fitted.** A cosine series in $`\omega = 2\pi t`$ fits the even extension, about $`\omega = \pi`$, of what it fits, and $`L`$ bends there ($`L' \ne 0`$), so that its own series converges only as $`N^{-2}`$ over the passband. The function fitted is therefore $`L`$ up to $`t_{\mathrm{p}} = \mathrm{min}(f_{\mathrm{p}}/f_{\mathrm{e}}, 1/2)`$, $`f_{\mathrm{p}}`$ = `output.passband_hz`, and above it

    $`\displaystyle T(t) = L(t_{\mathrm{p}} + (1/2 - t_{\mathrm{p}})\,s(x)),\qquad x = \frac{t - t_{\mathrm{p}}}{1/2 - t_{\mathrm{p}}}`$

    $`\displaystyle s(x) = V(1) - V(1 - x),\qquad V(y) = \frac{35}{32}y^2 - \frac{35}{64}y^4 + \frac{7}{32}y^6 - \frac{5}{128}y^8`$

    so that $`s'(x) = v(1 - x)`$ with $`v'(y) = (35/16)(1 - y^2)^3`$ and $`v(1) = 1`$: $`s'`$ is 1 at $`x = 0`$ and its next three derivatives are 0 there, so that $`T`$ meets $`L`$ with four continuous derivatives, and $`V`$ is even, so that $`T`$ is even about $`t = 1/2`$ and its extension smooth there. Its series converges as $`N^{-5}`$: at $`M = 2`$ from 48 kHz under ADAA-2 it is within about $`1.8 \cdot 10^{-6}`$ dB of $`L`$ at $`N = 16`$ and $`1.7 \cdot 10^{-9}`$ dB at 64, where $`L`$'s own series is within about $`9 \cdot 10^{-4}`$ and $`6 \cdot 10^{-5}`$ dB. Above the passband the equaliser follows $`T`$, which takes $`L`$'s values from $`t_{\mathrm{p}}`$ to $`t_{\mathrm{p}} + (93/128)(1/2 - t_{\mathrm{p}})`$. Where the passband reaches $`f_{\mathrm{e}}/2`$ nothing is flattened and the bend lies in the passband, where the series converges only as the reciprocal of its terms: under ADAA-2 at $`M = 1`$ from 44.1 kHz it takes 128 terms at the default tolerance and 8192 at $`10^{-4}`$ dB. In binary64 $`x`$ is within $`3u`$ of its value relatively and $`1 - x`$ within $`3u`$, $`V`$ is summed by Horner's fused steps in $`y^2`$, and the point $`t_{\mathrm{p}} + (1/2 - t_{\mathrm{p}})\,s`$ is one fused step, within $`3.25u`$ of its place in turns, which $`L`$'s slope in $`t`$, at most $`2r`$, makes $`6.5ur`$: the function fitted is within $`\varepsilon_T = 14ur`$ of its value, and $`2^{-1072}`$ more where $`w'`$ is subnormal.
  - **The fit.** $`\hat T(t) = c_0 + 2\sum_{k=1}^{N}c_k\cos\,2\pi kt`$ interpolates $`T`$ at $`t_j = j/(2N)`$, $`j = 0, \ldots, N`$, its coefficients a DCT-I of the values,

    $`\displaystyle c_k = \frac{1}{N}\sum_{j=0}^{N}\eta_j T(t_j)\,\cos\,\frac{\pi jk}{N}`$

    for $`k \lt N`$ and half that for $`k = N`$, with $`\eta_0 = \eta_N = 1/2`$ and $`\eta_j = 1`$ otherwise. $`N`$ is a power of two from 8, doubled until the check below attests $`\hat T`$ within the fit's goal, the larger of half the tolerance in nepers, taken down by $`4u`$, and four times its floor. In binary64 each cosine is one of the $`2N`$ values $`\cos(\pi m/N)`$, $`m = jk`$ modulo $`2N`$, from cos2pi of $`m/(2N)`$, which is exact, and each sum is fused term by term from $`j = 0`$, so that each $`c_k`$ is within $`\gamma_{N+3}\,\mathrm{max}_j\left|T(t_j)\right|`$ of the DCT-I of the values as they are, $`\gamma_n = nu/(1 - nu)`$ [HIGHAM]. At the defaults $`N`$ is 16 at $`M = 1`$ from 44.1 and 48 kHz, and 8 elsewhere.
  - **The check.** Over the passband, in ω, the error $`E = \hat T - L`$ is bounded from its values at $`Q + 1`$ points $`\omega_i = i\omega_{\mathrm{p}}/Q`$, $`\omega_{\mathrm{p}} = 2\pi t_{\mathrm{p}}`$, by the remainder of linear interpolation between them:

    $`\displaystyle \left|E\right| \le \mathrm{max}_i\left|E(\omega_i)\right| + \frac{h^2}{8}D_2,\qquad D_2 = 2\sum_{k=1}^{N}k^2\left|c_k\right| + \left(4 + \frac{2}{\mathrm{e}}\right)rG_1,\qquad G_1 = \frac{1 + t_{\mathrm{p}}^2}{12(1 - t_{\mathrm{p}}^2)^2}`$

    with $`h = \omega_{\mathrm{p}}/Q`$, $`D_2`$ being at least $`\left|E''\right|`$ there for every cap. Its first term bounds $`\hat T''`$. With $`\varphi(\omega) = -\ln\,\mathrm{sinc}(\omega/2\pi)`$, $`b = r\varphi`$, and $`\varphi' = 1/\omega - \cot(\omega/2)/2 = \sum_{n \ge 1}2\omega/(4n^2\pi^2 - \omega^2)`$ [DLMF-4.22 (4.22.3)] and $`\varphi'' = \sum_{n \ge 1}2(4n^2\pi^2 + \omega^2)/(4n^2\pi^2 - \omega^2)^2`$ rise with ω, the second at most $`G_1`$ on the passband since $`\sum_n 1/n^2 = \pi^2/6`$ [DLMF-25.6 (25.6.1)]. $`L'' = \sigma b'' - \sigma(1 - \sigma)b'^2/w'`$, with σ the soft minimum's slope in $`b`$, $`1/(1 + \mathrm{e}^{-z})`$ at $`z = (C' - b)/w'`$, is the difference of two terms that are not negative, the first at most $`rG_1`$. As $`\varphi \ge 0`$ and $`\varphi'' \le G_1`$ on $`[0, \omega]`$, Taylor's theorem at a step $`\varphi'/G_1`$ back, which stays in $`[0, \omega]`$, gives $`\varphi'^2 \le 2G_1\varphi`$, so that the second term is at most $`2rG_1\sigma(1 - \sigma)\,b/w' = 2rG_1\sigma(1 - \sigma)(8 - z)`$, and $`\sigma(1 - \sigma)(8 - z)`$ is at most 2 where $`z \ge 0`$ and $`2 + \left|z\right|\mathrm{e}^{z} \le 2 + \mathrm{e}^{-1}`$ where $`z \lt 0`$. So $`D_2`$ does not grow as the cap shrinks, as $`b'^2/(4w')`$ would. $`Q = \lceil\omega_{\mathrm{p}}(D_2/(2\varepsilon))^{1/2}\rceil`$, ε the goal, makes the second term at most ε/4. In binary64 the points are $`t_{\mathrm{p}}`$ times the rounded $`i/Q`$, within $`2ut_{\mathrm{p}}`$ of their places, so that $`h`$ is taken as $`\omega_{\mathrm{p}}(1/Q + 4u)`$; each point's $`\hat T`$ is summed as §11.2's response is, by Reinsch's recurrence in one of its two forms, within $`u(8.8A + 3.5B) + (N + 1)2^{-1074}`$, $`A = 2\sum_k k\left|c_k\right|`$ and $`B = \left|c_0\right| + 2\sum_k\left|c_k\right|`$, and its $`L`$ within $`\varepsilon_L`$; and $`D_2`$ is taken up by $`2(N + 32)u`$ of itself, a point's error by $`2u`$ and the bound by $`4u`$, which cover their own roundings. So the bound is at least $`\left|E\right|`$ over the passband for the coefficients as they are in binary64 (`keptone-math::droop::check`).
  - **The floor.** The fit's own rounding moves $`\hat T`$ by at most $`2N(\gamma_{N+4}\,\mathrm{max}_j\left|T(t_j)\right| + \varepsilon_T)`$, its coefficients' errors and its values' summed over its terms; with the points' rounding, $`u(8.8A + 3.5B) + (N + 1)2^{-1074} + \varepsilon_L`$, it makes the floor ρ, and the goal is at least 4ρ. As the series converges the bound falls toward 2ρ at most, while ρ rises as $`N^2`$, so that the doubling ends: tolerances below about $`10^{-10}`$ dB take the floor at $`M = 2`$ from 48 kHz under ADAA-2, with $`N = 128`$.
  - **The taps** are the first $`J + 1`$ of $`H = \exp(c_0 + 2\sum_{k=1}^{N} c_k z^{-k})`$: $`\ln H`$ is analytic outside the unit circle, so that $`H`$ has no zero there and is minimum-phase, and on the circle $`\left|H\right| = \mathrm{e}^{\hat T}`$. With $`w_k = 2k\,c_k`$ and $`K = \mathrm{min}(n, N)`$, $`h_0 = \mathrm{e}^{c_0}`$ and $`n h_n = \sum_{k=1}^{K} w_k h_{n-k}`$, from $`H' = (\ln H)'H`$. In binary64 $`\mathrm{e}^{c_0}`$ is exp2 of $`c_0\log_2\mathrm{e}`$ and each sum is fused term by term from $`k = 1`$, so that each tap errs by at most $`e_n = (\sum_k\left|w_k\right|e_{n-k} + \gamma_{K+2}\sum_k\left|w_k\right|\left|\hat h_{n-k}\right|)/n`$, the earlier taps' errors carried by the recurrence and the rounding of its sum, of each $`w_k`$ and of its division, whose $`u\left|\hat h_n\right|`$ is at most $`u/n`$ of the sum that $`\gamma_{K+2}`$ holds, with $`e_0 = (1.2\left|c_0\right| + 2.1)u\hat h_0`$, each taken up by $`2(K + 4)u`$ of itself. $`H`$ is entire in $`z^{-1}`$, so that by Cauchy's estimate the taps left out sum to at most $`\exp(c_0 + 2\sum_k\left|c_k\right|\rho^k)\rho^{-(J+1)}/(1 - 1/\rho)`$ for every $`\rho \gt 1`$, of which the least is taken over $`\rho = 2^s`$, $`s = 2^e`$ and $`1.5 \cdot 2^e`$ for $`e`$ from −24 to 8, so that every $`ks`$ is exact and ρ comes near 1 where $`N`$ is large, each in base 2 and taken up. On the passband $`\left|H\right| \ge \mathrm{e}^{-\varepsilon}`$, ε the fit's bound, since $`\hat T \ge L - \varepsilon \ge -\varepsilon`$, so that taps that differ from $`H`$'s by Δ in all, the sum $`R`$ of the $`e_n`$ and the bound of those left out, change the log magnitude by at most $`-\ln(1 - \Delta\mathrm{e}^{\varepsilon})`$: the response is attested within $`\varepsilon - \ln(1 - \Delta\mathrm{e}^{\varepsilon})`$ of the target, and $`J`$ is the least from 0 at which that is at most the larger of τ, taken down by $`4u`$, and the floor $`\varepsilon - 4\ln(1 - R\,\mathrm{e}^{\varepsilon})`$. The bound of the taps left out falls as $`J`$ grows, so that the response's bound falls toward $`\varepsilon - \ln(1 - R\,\mathrm{e}^{\varepsilon})`$ and the loop ends; the design is refused where $`R\,\mathrm{e}^{\varepsilon}`$ reaches 1 (`keptone-math::droop::design`). At the defaults the equaliser has 11, 10, 8 and 7 taps at $`M = 2`$ from 44.1, 48, 96 and 192 kHz, and 19 at $`M = 1`$ from 44.1 and 48 kHz, its response attested within 0.0047 to 0.0093 dB of the target.
  - **The response** $`H_{\mathrm{EQ}} = \sum_n h_n\mathrm{e}^{-2\pi\mathrm{i}nt}`$, $`t = f/f_{\mathrm{e}}`$, which the alias metric's output stage takes (§16.1), is the cosine sum $`h_0 + \sum_n h_n\cos\,2\pi nt`$ by Reinsch's recurrence, as §11.2's response takes it, and the sine sum $`-\sum_n h_n\sin\,2\pi nt`$ as §9.5's series is summed, each within $`u(8.8A + 3.5B) + (J + 1)2^{-1074}`$ of its value, $`A = \sum_n n\left|h_n\right|`$ and $`B = \sum_n\left|h_n\right|`$ (`keptone-math::droop::response`).
- `auto` (default): `on` where `adaa.order` is above 0 and the droop at `output.passband_hz` exceeds the tolerance, as it does at the defaults (ADAA-2 at $`M = 2`$ leaves −1.26 dB at 20 kHz from a 48 kHz host, −1.47 dB at 19.845 kHz from 44.1 kHz); `off` otherwise. The droop is $`b(t_{\mathrm{p}})`$, taken as the target takes $`b`$, within $`5.03ur`$ of its value, so that where it lies that near the tolerance either answer keeps the response within the tolerance to that (`keptone-math::droop::needed`).
- With `adaa.order = 0` there is no droop, and no equaliser runs.

The tests measure the residual (§16).

### 10.8 Feedback operators

A feedback stage (§9) solves its operators together at its instant, the fed-back terms within it point values there, and passes on the outputs that leave it averaged by the kernel of order $`r`$, as any operator's are, with $`D = D_r`$ (§10.5). So every output reaches the operators it modulates and the output with the same delay and the same response, whatever the model of §9.6 and the form of §9.5: a change of method changes nothing but the aliasing, and the equaliser of §10.7 is right for every carrier.

A self-loop that takes its delay-free solution (§9.4: `relaxation` below its onset, `clamp`) gives $`g\,\sin\,\Theta`$, a function of its phase $`\Phi = 2\pi(\theta + \mu)`$, which the kernel takes as linear between instants as it takes $`x`$ (§10.1). Its average then has a closed form in $`\Theta`$: since $`\mathrm{d}\Phi = (1 - \beta\,\cos\,\Theta)\,\mathrm{d}\Theta`$, the antiderivatives of $`\sin\,\Theta`$ in $`\Phi`$ are

```math
F_1 = -\cos\,\Theta - \frac{\beta}{2}\,\sin^2\,\Theta,\qquad F_2 = \frac{\beta\Theta}{4} + \frac{3\beta}{8}\,\sin\,2\Theta + \frac{\beta^2}{6}\,\sin^3\,\Theta - \sin\,\Theta
```

and ADAA-1's average over a sample is

```math
\hat y_n = \frac{F_1(\Theta_n) - F_1(\Theta_{n-1})}{\Phi_n - \Phi_{n-1}} = \frac{\mathrm{sinc}(\delta/\pi)\,(\sin\,\sigma - (\beta/2)\,\sin\,2\sigma\,\cos\,\delta)}{1 - \beta\,\cos\,\sigma\,\mathrm{sinc}(\delta/\pi)}
```

with $`\sigma = (\Theta_n + \Theta_{n-1})/2`$ and $`\delta = (\Theta_n - \Theta_{n-1})/2`$, the second form free of the first's cancellation near a still phase, where $`\mathrm{sinc}(\delta/\pi)`$ tends to 1 and $`\hat y_n`$ to $`\sin\,\sigma`$, and defined at every δ, its denominator at least $`1 - \left|\beta\right|`$. ADAA-2 takes the tent of §10.3 under either `adaa.order2_kernel`. Each sample's side, the integrals over it of $`1 - t`$ and of $`t`$ times $`\sin\,\Theta`$, would by parts be differences of $`F_1`$ and $`F_2`$ over the sample's $`\Phi_n - \Phi_{n-1}`$ and its square, which cancel as the phase slows. It is taken instead in Θ, where the substitution makes the integrand a sum of sines and cosines of multiples of Θ and of their products with Θ, in closed form in the half-sum and the half-difference of the sample's two Θs: it cancels nothing at any speed, and at β = 0 it is §10.3's side. With $`S(z) = \sin\,z/z`$ and $`D = 1 - \beta\,\cos\,\sigma\,S(\delta)`$, at least $`1 - \left|\beta\right|`$, a sample's box $`B`$, the quotient above, and its slope $`C`$, for which $`B/2 + C/(2\pi)`$ and $`B/2 - C/(2\pi)`$ are the integrals over it of $`1 - t`$ and of $`t`$ times $`\sin\,\Theta`$, as §10.3's sides are, are

```math
B = \frac{S(\delta)\,(\sin\,\sigma - (\beta/2)\,\sin\,2\sigma\,\cos\,\delta)}{D},\qquad C = \frac{\pi}{2D^2}\,\left(2\,\cos\,\sigma\,S'(\delta) - \beta\,\cos\,2\sigma\,S'(2\delta) + \beta\,\frac{1 - S(2\delta)}{\delta} - \frac{\beta^2}{2}\,S(\delta)^2\,\sin\,\delta\,(\cos\,\sigma + \cos\,3\sigma/3)\right)
```

In turns $`S(\delta)`$ and $`S'(\delta)`$ are §12.2's sinc and sinc′ of the sample's increment of Θ over 2π, the latter over π, and $`(1 - S(2\delta))/\delta`$, which cancels as δ shrinks, is taken below a quarter turn from the polynomial of $`2\pi\tau - \sin\,2\pi\tau`$ that the solver's cusp takes (§9.4); every factor is bounded and none cancels. The average needs no solution beyond the point form's: $`\Theta`$ at each instant is the one §9.4 finds there.

- **Any other stage**, a self-loop under `relaxation` with a lag or under `dx7-discrete`, or a loop through several operators (§9.6, §9.7), is averaged as an operator of §10.1 whose $`x`$ is its solved phase, $`\theta + \mu`$ with the fed-back term in $`\mu`$, taken as linear between instants.
- **The band-limited form** (§9.5) weights each harmonic $`n`$ by $`\mathrm{sinc}^r(nf/f_{\mathrm{e}})`$, the kernel's response at its frequency, and is evaluated at the stamp, $`D_r`$ before the stage's instant, so that it differs from the averaged point form by the aliasing alone.
- **At κ = 0** (FB 0, §9.1) a stage's solution is its operators' plain outputs, $`\Theta = \Phi`$, and its average §10.2's or §10.3's: the edge then changes nothing, and a feedback grows from 0 continuously, in its delay and its response as in its value.

### 10.9 Jumps inside a kernel

The phase jumps where a key-on resets it (§2.5: OSC KEY SYNC, or `osc.free_phase_start` at `zero` or `random`), and the gain where an attack starts at $`T_{\text{jump}}`$ (§4.3), where the amplitude modulation's square or sample and hold steps (§6.2, §7.2), where a switch or a fade moves at `param.level_glide_s` 0 (§8.5, §13.2), and where a voice starts (§13.2). Where such a jump falls inside a kernel's support, between the instants of the samples that it averages, the kernel is split there into parts, and the signal is averaged as it jumps:

- On each part $`x`$ is linear, from its value at the part's start to its value at the part's end: the phase on the part's own side of the jump, and $`\mu`$ taken linearly between its samples, so that the part's increment is the phase's there plus $`\mu`$'s difference.
- Each part takes the gain at its instant nearest the kernel's centre: the centre itself in the part that holds it, and the jump, from the part's own side, in any other. Where the centre is itself a jump's instant, as each sample's instant is where events act there, the centres of ADAA-2 and of ADAA-1 at half samples among them, each of the two parts that meet there takes the gain there from its own side: the part before a key-on the gain before it, and the part after it the gain that the key-on starts. Before a voice's first note the gain is 0.

A part $`[a, b]`$ of a sample, on which $`x = x_0 + t\Delta`$ and the kernel weighs by $`\alpha + \gamma t`$, 1 for ADAA-1's box and $`t`$ or $`1 - t`$ for the halves of the triangular kernel (§10.3), contributes

```math
\int_a^b (\alpha + \gamma t)\,\sin\,2\pi(x_0 + t\Delta)\,\mathrm{d}t = L\left(w\,\mathrm{sinc}\,\delta\,\sin\,2\pi m - \gamma L\,\frac{\cos\,2\pi m\,\mathrm{sinc}'\delta}{2\pi}\right)
```

with $`L = b - a`$, $`\delta = L\Delta`$, and $`m`$ and $`w`$ the phase and the weight at the part's midpoint; the kernel's average is the sum of its parts', each times its gain. Over a whole sample it is §10.2's and §10.3's own form, so that a sample where nothing jumps is one part. A self-loop's delay-free solution (§10.8), whose $`\Phi`$ is linear on each part, takes the same integral with $`\sin\,\Theta`$ for the sine, in Θ as §10.8 takes a sample's side: with §10.8's $`B`$ and $`C`$ of the part's two Θs, the part contributes $`L(wB - \gamma LC/(2\pi))`$, and for ADAA-1's box $`LB`$, $`L`$ times §10.8's quotient over the part.

Bilbao's divided difference has no parts: it takes $`x_{n-1}`$ as one value, which a jump of the phase makes two. A sample whose support holds a jump is averaged by the triangular kernel under `adaa.order2_kernel = bilbao` too. A change of graph that gives an operator other modulators or other instants (§8.3, §10.5) restarts its kernel at the output's instant of the change: the samples before it take the operator's $`x`$ there, held still, so that its first average after the change is its point value, and an output of it that an evaluation takes from samples before the change (§10.5) is its first after it.

Previous: [9. Feedback](09-feedback.md) · Next: [11. Internal oversampling](11-oversampling.md)

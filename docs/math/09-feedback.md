<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 9. Feedback (`keptone-engine::feedback`, `keptone-math::kepler`)

### 9.1 The DX7's recurrence

```math
y[n] = g\,\sin\left(2\pi\left(\theta[n] + \kappa\,\frac{y[n-1] + y[n-2]}{2}\right)\right),\qquad \kappa = 2^{\text{FB} - 8}\ \text{turns per unit},\ \text{FB} = 1\dots 7
```

FB = 0 means no feedback: κ = 0, the edge staying in the graph (§8.1), so that the operator's output is a plain operator's (§10.8). Between the steps κ is interpolated (§0.6), from 0 at FB 0, so that a feedback grows from nothing; above 7 the steps go on as the formula gives them, and below 0 along the first step, so that κ falls below 0 and the feedback is inverted. Where a change of the patch reaches a sounding voice and keeps the edge of its feedback (§8.3), κ moves to its new value in a straight line over `control.glide_s` (§7.1). The mean of the last two outputs is Tomisawa's anti-hunting filter, which the OPS forms in an adder of its own and scales by a power of two for each step of FB [SHIRRIFF-ALG, LEVIEN-HW, AJXS-ANALYSIS, MSFA `compute_fb`]; the scale of κ, MSFA's, is provisional (VERIFICATION V17). In radians the loop gain is

```math
\beta = 2\pi\kappa g
```

At full scale, $`g = 2`$:

| FB | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| β | 0.098 | 0.196 | 0.393 | 0.785 | 1.571 | 3.142 | 6.283 |

β is proportional to the operator's *current* gain, so it moves with the envelope during a note. Where κ is below 0, so is β: the regimes and the models of §9.3 to §9.7 take β by its magnitude, and §9.4 solves the operator half a turn away.

### 9.2 The ideal operator

As the sample rate goes to infinity, the delay vanishes. The ideal feedback operator is the delay-free fixed point

```math
y = g\,\sin(2\pi(\theta + \kappa y))
```

Put $`\Theta = 2\pi(\theta + \kappa y)`$ and $`\Phi = 2\pi\theta`$. Then

```math
\Theta - \beta\,\sin\,\Theta = \Phi,\qquad y = g\,\sin\,\Theta
```

This is Kepler's equation with eccentricity β [KEPLER]. It is also exactly how Tomisawa's feedback patent states the operator: an address $`y = x + \beta\,\sin\,y`$ [TOMISAWA]. The DX7's two-sample delay and averaging are its hardware realisation.

### 9.3 Regimes

$`h(\Theta) = \Theta - \beta\,\sin\,\Theta`$ has $`h' = 1 - \beta\,\cos\,\Theta`$.

- **β < 1**: $`h`$ is strictly increasing, so the solution is unique. The recurrence of §9.1 is a fixed-point iteration with contraction factor $`\left|\beta\,\cos\,\Theta\right| \lt 1`$, and it converges to that solution as $`f_{\mathrm{e}} \to \infty`$. The ideal is the DX7's continuous limit.
- **β = 1**: the solution is unique, but there is a cusp at Θ ≡ 0 where $`h' = 0`$.
- **β > 1**: $`h`$ is not monotone, so the fixed point is multivalued. The DX7's delayed loop picks a branch, hunts or turns chaotic depending on the sample rate [LEVIEN-FM]. No delay-free ideal exists, so §9.6 makes it a setting.

### 9.4 Solving β < 1 (default whenever β < 1)

Safeguarded Newton on $`h(\Theta) - \Phi`$:

- Reduce Φ to $`[-\pi, \pi]`$. The solution keeps Φ's sign, by odd symmetry: solve for $`\left|\Phi\right|`$ and give the sign back.
- Bracket: for $`\Phi \ge 0`$, $`\Theta \in [\Phi, \mathrm{min}(\Phi + \beta, \pi)]`$, since $`0 \le \sin\,\Theta \le 1`$ there. On it $`h`$ is increasing and convex, so a Newton step from a point where $`h(\Theta) \gt \Phi`$ goes down to the root and no further.
- Start every sample from [MARKLEY]'s starter, his equations (5), (9), (10), (14), (15) and (20), within a relative 2.8·10⁻⁴ of the solution; the solver keeps no state. At β = 1, where q of his equation (9) is $`-\Phi^2`$, the terms of his cubic fall below binary64's normal numbers for Φ below 10⁻¹⁵⁴; the starter there is $`\sqrt[3]{6\Phi}`$, within a relative $`(6\Phi)^{2/3}/60`$ of the solution, below 10⁻¹⁰⁴. Continuation from the previous sample's Θ advanced by the change in Φ, specified here first, took up to 11 iterations near the cusp in measurements made while the solver was written, where the starter takes at most 4.
- If a Newton step leaves the bracket, take the bracket's top instead while it is still $`\mathrm{min}(\Phi + \beta, \pi)`$, from which Newton converges monotonically, and bisect otherwise [ODELL-GOODING]. Bisection alone, specified here first, crept up to the top linearly where $`\Theta \approx \pi/2`$, the root then lying within about 10⁻¹² of $`\Phi + \beta`$, and took up to 14 iterations on the grid of §16.
- Near the cusp $`h(\Theta) - \Phi`$ cancels. Evaluate it as $`(1 - \beta)\Theta + \beta\cdot(\Theta - \sin\,\Theta) - \Phi`$, with $`\Theta - \sin\,\Theta`$ from its own Taylor polynomial below $`\Theta = \pi/2`$, and $`h'`$ as $`1 - \beta + 2\beta\,\sin^2(\Theta/2)`$ [MARKLEY], so that the residual errs by less than $`u\left|\Phi\right|`$ and the stopping rule can be met.
- Stop when $`\left|\text{step}\right| \le 2u\,\mathrm{max}(1, \left|\Theta\right|)`$, with $`u = 2^{-53}`$, or after `feedback.max_iterations` (default 16); at 0 the solution is [MARKLEY]'s starter, and an equation of §9.6 or §9.7, which stops so, keeps its starting value.
- β = 1, which `clamp` takes where `feedback.beta_clamp` is 1 (§9.6), is solved so too: its solution is unique (§9.3), the residual's form holds there, and $`h' = 2\,\sin^2(\Theta/2)`$ vanishes only at the cusp, which Φ = 0 gives exactly.
- A negative β (§9.1) is solved as its magnitude half a turn away: $`\Theta = \Psi + \pi`$, with $`\Psi - \left|\beta\right|\sin\,\Psi = \Phi - \pi`$, so that $`y = -g\,\sin\,\Psi`$.
- `keptone-math::kepler` works in turns, $`\Theta = 2\pi\tau`$ and $`\Phi = 2\pi\varphi`$, where sin2pi and cos2pi reduce exactly; Newton's iteration and the stopping rule carry over as they are.
- The tests record the distribution of iteration counts and fail if any case in the test grid needs more than 8.

### 9.5 Band-limited form

For a feedback operator that nothing else modulates, $`\Phi`$ advances uniformly between pitch changes. Then [KAPTEYN]:

```math
y(t) = g\,\frac{2}{\beta}\sum_{n=1}^{\infty}\frac{J_n(n\beta)}{n}\,\sin(2\pi n\theta(t))
```

This is the operator's exact Fourier series. Cut at the engine's Nyquist frequency, it gives the signal **free of aliasing** at the engine rate, from which the decimators remove the band from $`f_{\mathrm{s}}/2`$ to $`f_{\mathrm{e}}/2`$ (§11.2); a fundamental beyond that frequency, which the taper keeps (below), aliases as a plain operator's does. Passed on, it takes the kernel's response and delay, as §10.8 says. Where β is below 0 (§9.1), the operator is the series of $`\left|\beta\right|`$ half a turn away, $`y = -g\sum a_n(\left|\beta\right|)\,\sin\,2\pi n(\theta - 1/2)`$, so that $`a_n(\beta) = (-1)^{n+1}a_n(\left|\beta\right|)`$.

- **Coefficients.** $`a_n(\beta) = 2J_n(n\beta)/(n\beta)`$ are the Fourier sine coefficients of $`\sin\,\Theta(\Phi)`$.
  - Compute them by a real DFT of $`\sin\,\Theta(\Phi_m)`$ on $`K`$ equispaced Φ, using §9.4's solver at each point, to its stopping rule, which it meets within 8 iterations (§16), whatever cap `feedback.max_iterations` sets on the engine's own solutions, so that the coefficients are the operator's own. For a periodic analytic function this converges geometrically [TW-TRAP]. Bessel's integral at large $`n`$ is ill-conditioned [BOOST-TRAP]; this DFT is not, because every sample it sums is bounded by 1.
  - Take $`K \ge 4 N_{\mathrm{K}}`$ (below).
  - Tabulate $`a_n`$ on a grid of β in $`[0, \beta_{\text{series,max}}]`$ (`feedback.series_beta_max`, see Cost below) at activation, in a Chebyshev basis in β per $`n`$. Evaluate by Clenshaw.
  - The engine builds the table when it is prepared, where the form can apply: `feedback.series_beta_max` above 0 and `feedback.model` other than `dx7-discrete`. Where its memory cannot be had, or its sizes pass the largest u64, as a `feedback.series_beta_max` near 1 with a small `feedback.series_epsilon` asks, the engine refuses the settings.
  - Checked while writing this spec: with $`K = 4096`$ the DFT agrees with mpmath's $`J_n(n\beta)`$ to 10⁻¹⁶ for $`n \le 10`$ at β = 0.3, 0.785 and 0.95.
  - `keptone-math::kapteyn` takes $`K`$ the least power of two at least $`4N_{\mathrm{K}}`$, so that the phases $`m/K`$ and $`nm/K`$ are exact in turns while $`K`$ is at most $`2^{53}`$, rounded once beyond, and sums each DFT in double-double. The grid is the $`M + 1`$ Chebyshev–Lobatto points of $`[0, \beta_{\text{series,max}}]`$, $`M`$ a power of two from 16, doubled, keeping every point, until the upper half of each $`a_n`$'s Chebyshev coefficients lies below $`\mathrm{max}(\varepsilon/M, \nu)`$, with ε = `feedback.series_epsilon` and ν four times the noise a coefficient takes from its values (the DFT's average of the solver's errors, and their rounding). Each series is then cut after its last coefficient above that floor. For the defaults the table holds $`N_{\mathrm{K}} = 366`$ series of 9891 coefficients in all, within 1.2·10⁻¹⁶ of mpmath's $`a_n`$ for $`n \le 2000`$ on $`[0, 0.8]`$; the DFT alone is within 1.4·10⁻¹⁷ for $`2 \le n \le 2000`$ up to β = 0.95, and within an ulp for $`a_1`$. The jets of §10.10 take $`a_n`$'s first two derivatives in β, which the derivatives of the same series give.
- **Truncation.** Kapteyn's inequality [DLMF-10.14 (10.14.8)] gives $`\left|a_n\right| \le 2\Omega(\beta)^n/(n\beta)`$ with $`\Omega(\beta) = \beta\mathrm{e}^{\sqrt{1-\beta^2}}/(1 + \sqrt{1-\beta^2}) \lt 1`$. Let $`N_{\mathrm{K}}`$ be the least $`n`$ at which the geometric tail falls below `feedback.series_epsilon` (default $`2^{-53}`$), and let $`N_{\text{Ny}} = \lfloor (f_{\mathrm{e}}/2)/\left|f\right|\rfloor`$ for the operator's frequency $`f`$ at the instant at which the series is evaluated (§10.8): its ratio times 2 to its pitch there, or 2 to its pitch in the fixed mode (§2.2–§2.4), nothing but its own output modulating it. A still operator, $`f = 0`$, takes the point form.
- **Where it applies.** The series is the delay-free solution's, so a stage takes it only where it takes that solution: under `relaxation` below its onset, where its lag is 0, and under `clamp`, at $`\mathrm{min}(\left|\beta\right|, \texttt{feedback.beta\_clamp})`$; never under `dx7-discrete`, whose operator is not Kepler's (§9.6). While it applies, the relaxation's $`Y`$ is the point solution, as below the onset.
- **The taper.** Harmonic $`n \ge 2`$ is weighted by $`w(nf)`$, 1 up to $`(1 - \tau_{\mathrm{w}})f_{\mathrm{e}}/2`$ and falling as a raised cosine to 0 at $`f_{\mathrm{e}}/2`$, with $`\tau_{\mathrm{w}}`$ = `feedback.series_taper`, default 0.1, with $`\tau_{\mathrm{w}} = 0`$ 1 up to $`f_{\mathrm{e}}/2`$ and at it, and with $`\tau_{\mathrm{w}}`$ of 1 or more falling from 0 Hz or below, so that it weighs down every harmonic from the second: a harmonic that the pitch moves past the Nyquist frequency then fades instead of stopping, so that the sum is continuous in $`f`$, where cutting it would step by $`g a_n`$ (at β = 0.8, $`a_n`$ lies 40 dB below $`g`$ at $`n = 12`$). At the defaults the taper lies above 21.6 kHz at a 48 kHz host and $`M = 1`$, and above the host's band at $`M \ge 2`$. The fundamental keeps the weight 1 at every frequency, past $`f_{\mathrm{e}}/2`$ too: it is $`g a_1(\beta)\,\sin\,2\pi\theta`$, with $`a_1 = 2J_1(\beta)/\beta`$ tending to 1 as β falls to 0, so that the form tends to the plain operator that κ = 0 gives (§9.1, §10.8), the feedback growing from 0 continuously; weighted by $`w(f)`$, it would step from $`g w(f)`$ to $`g`$ there, by $`0.35g`$ at $`0.47f_{\mathrm{e}}`$ under the default taper and by the whole of $`g`$ past $`f_{\mathrm{e}}/2`$.
- **Choosing the form.**
  - Where the tail bound beyond the taper's start, $`N_{\mathrm{t}} = \mathrm{max}(\lfloor(1 - \tau_{\mathrm{w}})(f_{\mathrm{e}}/2)/\left|f\right|\rfloor, 1)`$, the fundamental never tapered, Kapteyn's $`\sum_{n \gt N_{\mathrm{t}}} 2\Omega^n/(n\left|\beta\right|) \le 2\Omega^{N_{\mathrm{t}}+1}/((N_{\mathrm{t}} + 1)\left|\beta\right|(1 - \Omega))`$, is below `alias.epsilon` (default −180 dB, an amplitude of $`10^{-9}`$ of $`g`$, as its decibels give, $`10^{\epsilon/20}`$), the two forms differ by less than that: use the point solution of §9.4.
  - Otherwise sum the series, tapered, to $`\mathrm{min}(\mathrm{max}(N_{\text{Ny}}, 1), N_{\mathrm{K}})`$, by Clenshaw's recurrence for $`\sum a_n\,\sin(n x)`$ with Reinsch's modification: $`\theta`$ reduced exactly to $`r \in [-1/2, 1/2]`$; for $`\left|r\right| \le 1/4`$, $`\lambda = -4\,\sin^2\,\pi r`$, $`d_k = \lambda b_{k+1} + a_k + d_{k+1}`$ and $`b_k = d_k + b_{k+1}`$; otherwise $`\mu' = 4\,\cos^2\,\pi r`$, $`e_k = \mu' b_{k+1} + a_k - e_{k+1}`$ and $`b_k = e_k - b_{k+1}`$; the sum is $`b_1\,\sin\,2\pi r`$. The switch is the exact test on $`r`$, and the products are fused. Rounding analysis bounds its error for any $`N`$ coefficients $`c_n`$, $`N`$ below $`2^{40}`$, by $`u(8.8\sum n\left|c_n\right| + 3.5\sum\left|c_n\right|)`$, the roundings reaching the sum through the recurrence's solutions $`\sin\,kx`$ and their differences, the error of λ or μ' moving $`x`$, and the product by $`\sin\,2\pi r`$ (`keptone-math::kapteyn::series`), its terms of the second order, below $`(2.67N + 7.8)u`$ of it, lying within its constants' rounding up there; beyond $`2^{40}`$ terms, which only a table of more than 8 TB holds, the sum is taken as binary64 gives it, its bound unstated (§0.2); for the table's coefficients, every $`a_n`$ positive, $`\sum n a_n = 1/(1 - \beta)`$, which Kapteyn's sum $`\sum J_n(n\beta) = \beta/(2(1 - \beta))`$ gives (checked while writing this spec to $`10^{-22}`$ at β = 0.95), so that the sum is within $`12.3u/(1 - \beta)`$ of $`g`$ under any taper.
  - **The blend.** Between $`\beta_{\text{series,max}} - b`$ and $`\beta_{\text{series,max}}`$, with $`b`$ = `feedback.series_blend`, default 0.05, the stage passes from the series to the averaged point form, $`y = y_{\text{point}} + w_\beta\,(y_{\text{series}} - y_{\text{point}})`$, with $`w_\beta`$ a raised cosine from 1 to 0 across the band, with $`b = 0`$ the series below `feedback.series_beta_max` and the point form from it on, and with $`b`$ at or beyond $`\beta_{\text{series,max}}`$ a band that begins at β = 0 or below, so that no β takes the series whole: a β that moves past `feedback.series_beta_max`, as an envelope decaying from FB 5's 1.57 does, changes the aliasing alone and gradually, where switching the form would step by as much as the harmonics beyond $`N_{\text{Ny}}`$ sum to, up to $`0.042g`$ where $`N_{\text{Ny}} = 12`$ at β = 0.8.
  - **Cost.** The series is needed only while $`N_{\mathrm{t}}`$ is below $`N_{\text{alias}}(\beta) = \ln(10^{\epsilon/20})/\ln\,\Omega(\beta)`$, so that is the worst case in terms per sample. Computed while writing this spec, for −180 dB, at an engine rate of 48 kHz, where the frequencies double at the default $`M = 2`$ with a 48 kHz host:

    | β | 0.39 (FB 3) | 0.5 | 0.6 | 0.7 | 0.785 (FB 4) | 0.9 | 0.95 |
    | --- | --- | --- | --- | --- | --- | --- | --- |
    | Ω | 0.513 | 0.637 | 0.742 | 0.834 | 0.901 | 0.969 | 0.989 |
    | terms | 32 | 46 | 70 | 115 | 199 | 664 | 1922 |
    | series needed above, at 48 kHz and the default taper | 695 Hz | 470 Hz | 311 Hz | 189 Hz | 109 Hz | 32.6 Hz | 11.2 Hz |

    The cost grows without bound as β → 1. Above `feedback.series_beta_max` (default **0.8**, revised from 0.98 by this table), use the point solution and leave the remaining alias to the oversampling of §11. The choice is measured by the alias metric with the series and without it, and by the series' cost a sample (§16).
- β changes with $`g(t)`$, so coefficients are evaluated per sample from the table, at the instant at which the series is evaluated. The pitch can change too. The series is exact for uniform Φ and quasi-static otherwise; its error under modulation is measured against the reference renderer (§16).

### 9.6 `feedback.model`

Where β ≥ 1 no delay-free ideal exists (§9.3), and `feedback.model` says what the operator does. `dx7-discrete` and `clamp` act at every β, and `relaxation` lets its lag grow from below β = 1, so that nothing switches where β crosses 1.

| Model | Definition | Rate-independent |
| --- | --- | --- |
| `relaxation` (default) | A first-order lag in continuous time of the fed-back signal alone: $`\tau\dot Y = -Y + y`$, the operator's output $`y = g\,\sin(2\pi(\theta + \kappa Y))`$ taking the lagged $`Y`$ in place of itself. `feedback.tau_s` defaults to 1.5/49096 s, the hardware loop's effective delay (the mean of samples n−1 and n−2). The lag grows with β: τ is 0 up to β = `feedback.relaxation_onset`, default 0.9, where the operator is §9.4's solution, and rises linearly to `feedback.tau_s` at β = 1 and on, an onset below 0 lagging every β, so that the output moves into the lag and out of it continuously. Each engine sample is integrated by the trapezoidal rule in equal substeps, by the laws that held over it (§0.3), the fewest for which a substep is shorter than $`2\tau/(\beta - 1)`$, so that each substep's implicit equation has one root, and at most `feedback.max_substeps`, default 64, beyond which the iteration from where it starts picks the root; that count, the fewest that keep each root unique, is then multiplied by `feedback.substep_factor`, default 2. A factor shortens every substep by itself and divides the integration's error, of order 2 in the substeps' length, by about its square (§16): the fewest leave Y's transients where β lies well above 1, of time scale $`\tau/(\beta - 1)`$, to one substep or two, where the output can stray by as much as its amplitude at a few samples a period, and the default takes three quarters of that error for as many substeps again, where a second doubling would take only three sixteenths more for twice as many again. τ and the substeps are taken at the larger of $`\left\|\beta\right\|`$ at the sample's two ends, the instant before and its own. θ, g and, while a change of FB moves it (§7.1), κ are taken at the substeps' instants from their closed forms, the part of the sample up to each instant walked as a sample is (§2.5, §4.7), and each equation is solved from where Y goes with the output as it was at the substep's start, inside the bracket that the output's bound g gives, bisecting where a step leaves it [ODELL-GOODING]: by Halley's iteration, since one sine and one cosine give the equation and its first two derivatives, until a step, whose error is of the third order in it, leaves no more of the equation than the phase itself rounds, and the output at the root by its Taylor polynomial there; the equation taken over its largest coefficient, $`1 + h/(2\tau)`$ for a substep of length $`h`$, so that none of its terms leaves binary64 where the outputs and Y lie within it (§0.5). The output at the sample's instant takes θ, g and κ there, after the events there, with the Y that the substeps reached. A new voice starts with Y = 0. | to within the integration's error, which §16 measures |
| `dx7-discrete` | §9.1 at the engine rate, at every β. A new voice starts with its two earlier outputs at 0. | **no**: the timbre changes with $`f_{\mathrm{e}}`$ (documented) |
| `clamp` | §9.4 with β replaced by min(β, `feedback.beta_clamp`), default 0.999, at every β: 0 leaves no feedback, the plain operator, and 1 takes the cusp's solution, unique as every solution up to β = 1 is (§9.3) | yes |

Under `relaxation` a voice records each sample's operators' θ and $`g`$ at its two ends, and each feedback stage's operators' at its substeps' instants, from which the stage's integration takes the laws that held over the sample (§0.3). The voice takes room for them when it is allocated (§13.1), `feedback.max_substeps` times `feedback.substep_factor` instants for each operator, and the engine refuses its settings where that room cannot be had.

The default is provisional. Decide it by listening tests with patches that use FB 6–7 (DESIGN §15).

### 9.7 Multi-operator loops (algorithms 4 and 6)

The loop's ideal is the delay-free system $`y = G(y)`$, with $`G`$ the composed operators. Its gain is bounded by $`B = \prod_j 2\pi\kappa_j g_j`$ over the loop's operators, $`\kappa_j`$ the feedback edge's κ for the operator it enters and 1 for the others. The models of §9.6 act on the loop as on a self-loop, B in place of β and at every B, so that nothing switches where B crosses 1: `relaxation` lags the fed-back $`y_{\mathrm{b}}`$, the output of the operator that the feedback edge leaves, as §9.6 lags y, its lag growing from `feedback.relaxation_onset`; `dx7-discrete` feeds back §9.1's mean of $`y_{\mathrm{b}}`$'s two previous samples; and `clamp` scales κ so that B is at most `feedback.beta_clamp`. The loop's operators are evaluated from the one the feedback enters to the one it leaves. Where the loop takes its delay-free solution, below the onset under `relaxation` and at every B under `clamp`, B ≤ 1, so that $`y_{\mathrm{b}} - G(y_{\mathrm{b}})`$, whose slope is at least $`1 - B`$ and 0 at most at isolated points, rises strictly and has one root on $`[-g_{\mathrm{b}}, g_{\mathrm{b}}]`$, the system contracting there where B < 1: it is solved as one equation in $`y_{\mathrm{b}}`$ by Newton inside that bracket, bisecting where a step leaves it, from the previous sample's value, 0 for a new voice, stopped as §9.4 stops and after `feedback.max_iterations`. The series form is not used for loops. A component that one feedback edge does not close, one that modulation edges alone close or that holds more than one feedback edge, which no built-in algorithm has, is silent: its law comes with the user graphs that can make one (§8.4, DESIGN §16).

Previous: [8. Operators and algorithms](08-algorithms.md) · Next: [10. Antialiasing of phase modulation](10-antialiasing.md)

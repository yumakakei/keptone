<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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

FB = 0 means no feedback: κ = 0, the edge staying in the graph (§8.1), so that the operator's output is a plain operator's. Between the steps κ is interpolated (§0.6), from 0 at FB 0, so that a feedback grows from nothing; above 7 the steps go on as the formula gives them, and below 0 along the first step, so that κ falls below 0 and the feedback is inverted. Where a change of the patch reaches a sounding voice and keeps the edge of its feedback (§8.3), FB goes to its new value in a straight line over `control.glide_s` and κ with it (§0.8). The mean of the last two outputs is Tomisawa's anti-hunting filter, which the OPS forms in an adder of its own and scales by a power of two for each step of FB [SHIRRIFF-ALG, LEVIEN-HW, AJXS-ANALYSIS, MSFA `compute_fb`]; the scale of κ, MSFA's, is provisional (VERIFICATION V17). In radians the loop gain is

```math
\beta = 2\pi\kappa g
```

At full scale, $`g = 2`$:

| FB | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| β | 0.098 | 0.196 | 0.393 | 0.785 | 1.571 | 3.142 | 6.283 |

β is proportional to the operator's *current* gain, so it moves with the envelope during a note. Where κ is below 0, so is β: §9.3 to §9.6 take β by its magnitude, and §9.4 solves the operator half a turn away. The recurrence itself is not computed: what it gives follows the rate at which it runs, and at $`\beta = 2\pi`$ (FB 7 at full level) a difference in the last place of one output grew past a tenth of the signal within 41 to 238 samples at 69 of 75 notes and rates tried, from 33 Hz to 2.1 kHz at 48, 96 and 192 kHz.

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

- **β < 1**: $`h`$ is strictly increasing, so the solution is unique. The recurrence of §9.1 is a fixed-point iteration with contraction factor $`\left|\beta\,\cos\,\Theta\right| \lt 1`$, and it converges to that solution as the rate at which it runs grows without end. The ideal is the DX7's continuous limit.
- **β = 1**: the solution is unique, but there is a cusp at Θ ≡ 0 where $`h' = 0`$.
- **β > 1**: $`h`$ is not monotone, so the fixed point is multivalued. The DX7's delayed loop picks a branch, hunts or turns chaotic depending on the sample rate [LEVIEN-FM]. No delay-free ideal exists, so that the feedback takes the time that the hardware's loop takes (§9.5): an equation of one unknown, whose solutions from two starts never cross, so that the delayed loop's chaos is not in it.

### 9.4 Solving β < 1 (default whenever β < 1)

Safeguarded Newton on $`h(\Theta) - \Phi`$:

- Reduce Φ to $`[-\pi, \pi]`$. The solution keeps Φ's sign, by odd symmetry: solve for $`\left|\Phi\right|`$ and give the sign back.
- Bracket: for $`\Phi \ge 0`$, $`\Theta \in [\Phi, \mathrm{min}(\Phi + \beta, \pi)]`$, since $`0 \le \sin\,\Theta \le 1`$ there. On it $`h`$ is increasing and convex, so a Newton step from a point where $`h(\Theta) \gt \Phi`$ goes down to the root and no further.
- Start every sample from [MARKLEY]'s starter, his equations (5), (9), (10), (14), (15) and (20), within a relative 2.8·10⁻⁴ of the solution; the solver keeps no state. At β = 1, where q of his equation (9) is $`-\Phi^2`$, the terms of his cubic fall below binary64's normal numbers for Φ below 10⁻¹⁵⁴; the starter there is $`\sqrt[3]{6\Phi}`$, within a relative $`(6\Phi)^{2/3}/60`$ of the solution, below 10⁻¹⁰⁴. Continuation from the previous sample's Θ advanced by the change in Φ, specified here first, took up to 11 iterations near the cusp in measurements made while the solver was written, where the starter takes at most 4.
- If a Newton step leaves the bracket, take the bracket's top instead while it is still $`\mathrm{min}(\Phi + \beta, \pi)`$, from which Newton converges monotonically, and bisect otherwise [ODELL-GOODING]. Bisection alone, specified here first, crept up to the top linearly where $`\Theta \approx \pi/2`$, the root then lying within about 10⁻¹² of $`\Phi + \beta`$, and took up to 14 iterations on the grid of §16.
- Near the cusp $`h(\Theta) - \Phi`$ cancels. Evaluate it as $`(1 - \beta)\Theta + \beta\cdot(\Theta - \sin\,\Theta) - \Phi`$, with $`\Theta - \sin\,\Theta`$ from its own Taylor polynomial below $`\Theta = \pi/2`$, and $`h'`$ as $`1 - \beta + 2\beta\,\sin^2(\Theta/2)`$ [MARKLEY], so that the residual errs by less than $`u\left|\Phi\right|`$ and the stopping rule can be met.
- Stop when $`\left|\text{step}\right| \le 2u\,\mathrm{max}(1, \left|\Theta\right|)`$, with $`u = 2^{-53}`$. Every step narrows the bracket, so that the search ends at any input, at the latest where no number is left inside it; no setting cuts it short, which would leave a solution as far off as its starter.
- β = 1 is solved so too: its solution is unique (§9.3), the residual's form holds there, and $`h' = 2\,\sin^2(\Theta/2)`$ vanishes only at the cusp, which Φ = 0 gives exactly.
- A negative β (§9.1) is solved as its magnitude half a turn away: $`\Theta = \Psi + \pi`$, with $`\Psi - \left|\beta\right|\sin\,\Psi = \Phi - \pi`$, so that $`y = -g\,\sin\,\Psi`$.
- `keptone-math::kepler` works in turns, $`\Theta = 2\pi\tau`$ and $`\Phi = 2\pi\varphi`$, whose reduction is exact; Newton's iteration and the stopping rule carry over as they are. The sines and the cosine on the way are §12.1's.
- The tests record the distribution of iteration counts and fail if any case in the test grid needs more than 8.

**At many phases at once**, a panel's nodes, the engine wants not Θ but the sine $`y = \sin\,\Theta`$, which hears itself β radians deep: $`y = \sin(\Phi + \beta y)`$ (`keptone-math::lanes`). With $`\delta = \Theta - \Phi = \beta y`$ the equation is

```math
f(\delta) = \delta - \beta\,\sin(\Phi + \delta) = 0,\qquad \left|\delta\right| \le \left|\beta\right|,
```

for a β of either sign. The sine and the cosine of Φ are taken once, by §12.1; those of $`\Phi + \delta`$ follow from them and from those of δ, whose Taylor polynomials up to $`\delta^{17}`$ and $`\delta^{18}`$ leave out less than $`0.04u`$ for $`\left|\delta\right| \le 0.95`$. The first δ is Halley's step from 0, $`x/(1 + x^2/2)`$ with $`x = \beta\,\sin\,\Phi/(1 - \beta\,\cos\,\Phi)`$; where a $`\left|\beta\right|`$ is above 0.17, a second one from there follows, $`t\,(1 - at/2)`$ in the terms of what comes next, by the polynomials' terms up to $`\delta^5`$ and $`\delta^4`$ alone, as what it is off by the next step makes good. Each step after it is that of the inverse function's series in Newton's $`t = -f/f'`$,

```math
t\left(1 - \frac{a}{2}\,t + \left(\frac{a^2}{2} - \frac{b}{6}\right)t^2\right),\qquad a = \frac{f''}{f'},\quad b = \frac{f'''}{f'},
```

which asks for no other sine: $`f' = 1 - \beta\,\cos\,\Theta`$, $`f'' = \beta\,\sin\,\Theta`$ and $`f''' = \beta\,\cos\,\Theta`$. For $`\left|\beta\right| \le 0.95`$ a step leaves at most 9.3 times its own fourth power, so that one of $`2^{-14}`$ or less is the last: the first where $`\left|\beta\right|`$ is up to 0.7, the second up to 0.94 and the third beyond that, wherever it was tried. The sine at the last step's end follows from that at its start. What is left of the equation there, $`y - \sin(\Phi + \beta y)`$, is at most $`8.8u`$ (`scripts/rounding_bounds.py`), and $`y`$ errs by that over $`1 - \beta\,\cos\,\Theta`$. A β beyond 0.95, which only a `feedback.relaxation_onset` (§9.5) above that feeds back at once, takes the solver above, and leaves $`17u`$ at most.

### 9.5 The lag of the feedback

Where β ≥ 1 no delay-free ideal exists (§9.3). What makes the hardware's loop definite there is the time that it takes to feed back, and Keptone keeps that time, in continuous time and at every rate the same: a first-order lag of what is fed back, its relaxation toward the operator's output. A share $`w`$ of the fed-back signal lags, and the rest is there at once:

```math
y = g\,\sin(2\pi(\theta + \kappa((1 - w)\,y + w\,Y))),\qquad \tau\dot Y = y - Y,\qquad w = \mathrm{min}\left(1,\ \mathrm{max}\left(0,\ \frac{\left|\beta\right| - \beta_0}{1 - \beta_0}\right)\right)
```

`feedback.tau_s` is τ, by default 1.5/49096 s, the hardware loop's effective delay (the mean of samples n−1 and n−2). $`\beta_0`$ is `feedback.relaxation_onset`, 0.9 by default: up to it nothing lags and the operator is §9.4's solution, and from $`\left|\beta\right| = 1`$ on all of the feedback does, an onset below 0 leaving a share of every feedback to lag. So the operator moves into its lag and out of it continuously, and what it hears at once has a loop gain of its own, $`(1 - w)\left|\beta\right|`$, that is never above $`\beta_0`$, or above 1/2 where $`\beta_0`$ lies below that: the equation for $`y`$ has one solution at every $`Y`$ (§9.3). A lag of the whole feedback whose time rose from 0 at the onset would do as much, but no computation of it would end near the onset, as an equation whose time scale falls to 0 asks for steps that do.

While nothing lags, $`Y`$ is the operator's output, at a κ of 0 too, so that a lag begins from the solution that it leaves. A new voice starts with $`Y = 0`$.

- **The flow.** Over a stretch (§11.3) the operators of a loop, those that modulate them and $`Y`$ itself are analytic functions of the time, and from $`Y`$ at an instant the terms of all their power series there follow, one order after another, up to the 24th (`keptone-engine::graph::evaluation::flow`). With $`\theta_n`$ the terms of an operator's whole phase, those of its sine and its cosine are $`s_n = (2\pi/n)\sum_j j\theta_j c_{n-j}`$ and $`c_n = -(2\pi/n)\sum_j j\theta_j s_{n-j}`$, its output's are the product's of the sine and the gain, and $`Y`$'s are $`Y_n = (y_{n-1} - Y_{n-1})/(n\tau)`$. What is fed back at once puts $`y_n`$ into $`\theta_n`$ in proportion, so that it is solved for, by the loop's slope at the instant.
- **The loops that it takes.** Those of which a share lags; those through several operators wherever they feed anything back (§9.6); and an operator that hears itself at once with a loop gain above 1/2, or by a share that moves over the stretch, though nothing of it lags and $`Y`$ has no part in it. For at a gain $`\beta`$ below 1 §9.4's solution is singular where $`\cos\,\Theta = 1/\beta`$, which lies $`\mathrm{arcosh}(1/\beta) - \sqrt{1 - \beta^2}`$ radians of $`\Phi`$ off the real line, 0.45 at a gain of 1/2 and 0.031 at 0.9, above the one phase at which the output is steepest. A bound of the panels that knows nothing of where in its turn the loop is (§11.2) has them grow short with that distance all along, while the flow's steps are short near that phase alone. In all other loops the sum's panels take the solution of §9.4 at their nodes.
- **Its steps.** A step goes as far as the last two terms of every output leave $`2^{-56}`$ of its operator's largest gain over the stretch, and $`Y`$ at its end starts the next. Between its ends the series give the operators' outputs at the panels' nodes (§11.2). Off the real line, where they converge up to about five times the step's length, the sizes of their terms bound an output that the carriers' sum or another operator takes, $`\left|\sum_n a_n z^n\right| \le \sum_n \left|a_n\right|\left|z\right|^n`$, and those of its slope's terms how far it goes from what it is in a panel's middle, along the line and across it. For a region about a panel (§11.2) each step that the panel comes over is asked at the furthest point from its start that the region has above it, and the first and the last of them beyond the panel's ends as well; a point more than 4.3 times a step's length from its start says that nothing is known there. A panel is so no longer than 31 of the shortest steps under it. A stretch's steps come before its panels, 64 of them at once at the most; as many again follow once panels have passed over them. The step is a method of order 24 for an equation that is not stiff, its time scale $`\tau/(1 + \left|\beta\right|)`$ being that of the outputs themselves.

### 9.6 Multi-operator loops (algorithms 4 and 6)

The loop's ideal is the delay-free system $`y = G(y)`$, with $`G`$ the composed operators. Its gain is bounded by $`B = \prod_j 2\pi\kappa_j g_j`$ over the loop's operators, $`\kappa_j`$ the feedback edge's κ for the operator it enters and 1 for the others. The lag of §9.5 acts on the loop as on a self-loop, B in place of β: it lags the share $`w`$ of what the feedback edge carries, $`y_{\mathrm{b}}`$, the output of the operator that the edge leaves, and grows from `feedback.relaxation_onset`, so that nothing switches where B crosses 1. The loop's operators are evaluated from the one the feedback enters to the one it leaves. The gain of what it feeds back at once is below 1, so that at every $`Y`$ the equation $`y_{\mathrm{b}} = G(y_{\mathrm{b}})`$ of what is there at once has one root on $`[-g_{\mathrm{b}}, g_{\mathrm{b}}]`$, $`y_{\mathrm{b}} - G(y_{\mathrm{b}})`$ rising strictly. The flow takes the loop wherever it feeds anything back (§9.5): at the start of each step the equation is solved in $`y_{\mathrm{b}}`$ by Newton inside that bracket, bisecting where a step leaves it, from the solution at the step before, and stopped as §9.4 stops, and the terms after the first follow from the loop's slope there. A component that one feedback edge does not close, one that modulation edges alone close or that holds more than one feedback edge, which no built-in algorithm has, is silent: its law comes with the user graphs that can make one (§8.4, DESIGN §16).

Previous: [8. Operators and algorithms](08-algorithms.md) · Next: [10. Antialiasing](10-antialiasing.md)

<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 11. The output as an integral (`keptone-engine::{engine, voice, graph}`)

### 11.1 The integral

With time in host samples, counted from the engine's first, the output at sample $`n`$ is

```math
x[n] = \int h(n - N_{\mathrm{lat}} - \tau)\,S(\tau)\,\mathrm{d}\tau,
```

$`S`$ the signal: what every voice's carriers give at the instant $`\tau`$ by the laws of §2 to §9, scaled as §14 scales it, and 0 before the engine's first sample; $`h`$ the kernel of §12.9, $`\ell`$ = `output.kernel_s` · $`f_{\mathrm{s}}`$ samples long on either side, 5 ms by default; and $`N_{\mathrm{lat}}`$ the output's latency, which the host is told. Every part's voices, the volumes, the fades and the output's gain are inside the integral, so that a gain that moves is as exact as a pitch that does.

- **The band.** The kernel passes what lies below $`f_{\mathrm{s}}/2 - 36/(\pi\cdot\texttt{output.kernel\_s})`$ within $`2^{-53}`$ of itself, every frequency with the same delay, and nothing from half the host's rate on; between the two its response falls. At the default that fall is 2.3 kHz wide at every rate, so that the band goes up to 19.8 kHz at 44.1 kHz, to 21.7 kHz at 48 kHz, to 45.7 kHz at 96 kHz and to 381.7 kHz at 768 kHz. A longer kernel makes the fall narrower, the latency longer, and each output a longer sum. One of $`72/\pi`$ samples or less on either side, 23, passes no frequency whole. Where `output.kernel_s` comes to that, by a short setting or at a rate as low as 4.6 kHz at the default, the kernel is $`144/\pi`$ samples long on either side, which leaves half of the band, so that the engine plays at every rate and by every setting.
- **Quanta.** The engine computes time in quanta of 16 host samples, which begin at the multiples of 16 of its samples' count. An event acts at its sample's instant, so that what happens in a quantum is known once its last sample has come. Then each voice is taken to the quantum's end, what the voices give there goes onto the grid of §12.9, and the 16 outputs are given that the grid holds whole from then on. The latency is therefore $`N_{\mathrm{lat}} = 16 + r/4`$ for the $`r`$ taps on either side of the kernel's middle, 260 samples at 48 kHz with the default, 5.4 ms. A quantum is no block of the host's: whatever the blocks are, the quanta are the same (§0.3).
- **Events inside a quantum.** Before an event acts on a voice, that voice is taken up to the event's instant by the laws as they were; the voices that it does not reach are left where they are, to be taken on together at the quantum's end.
- **Places.** A place in a quantum is a whole multiple of $`2^{-49}`$ of a sample, so that the distance between two of them is exact, and an instant at which a law ends lies at the place nearest to it, at most $`2^{-50}`$ of a sample away.

### 11.2 Panels

Over a stretch of time in which no law changes its form (§11.3), each operator's phase and gain, each loop's κ and what scales the voice's output are analytic functions of the time, known as the power series of §12.10. The stretch is cut into panels, and a rule of §12.8 takes the integral over each from the signal's values at its nodes, 8 to 64 of them. The nodes' values come from the operators in the order of §8.2: an operator's phase is the one at the stretch's start plus its frequency times the time since, that product formed without a rounding and reduced to its last turn, plus what a moving pitch adds; the sines, and the solutions of the operators that hear themselves (§9.4), are computed at all nodes of a panel at once. The operators of the loops that the flow takes, and those that such a loop hears, come from the series of its steps (§9.5).

How long a panel may be follows from how large the integrand is off the real line (§12.8). On an ellipse about the panel, $`b`$ samples high, the phase of operator $`k`$ lies at most $`d_k`$ radians from the real line, and the imaginary part of its output is at most $`I_k`$:

```math
d_k = 2\pi\left(b f_k + \sum_j I_j\right),\qquad I_k = g_k\,\sinh\,d_k + b g'_k\,\cosh\,d_k,
```

with the sum over the operators that modulate it, and $`f_k`$, $`g_k`$ and $`g'_k`$ the largest sizes that its frequency in turns a sample, its gain and its gain's slope have on the disc about the stretch's middle that holds the ellipse, by the magnitudes of their series' terms (§12.10). Its output is at most $`g_k\,\cosh\,d_k`$ there. So the bounds go from the modulators on to the carriers, whatever the phases are. An operator that hears itself at once has $`2\pi\kappa x`$ radians more where $`x`$ bounds the imaginary part of its output: that bound is the least $`x`$ that it gives itself, found by secants, as what it gives is convex in $`x`$, and an ellipse on which there is none tells nothing. The operators that the flow gives take their bounds from its steps (§9.5), each step's at the largest height that the ellipse has above it.

The kernel on the ellipse is at most $`\cosh(\pi b)\,\mathrm{e}^{18(b/\ell)^2}\,\mathrm{min}(1, 1/(\pi\left|z\right|))`$ at a distance $`z`$ from the output's instant. So panels of a length $`L`$ side by side leave out of one output, over all of them together, at most

```math
\varepsilon(\rho)\left(2a + L + \frac{2}{\pi}(1 + \ln\,\pi\ell)\right)\cosh(\pi b)\,\mathrm{e}^{18(b/\ell)^2}\sum_c g_c\,\cosh\,d_c,
```

$`a`$ the ellipse's half width, the sum over the carriers, and $`\varepsilon(\rho) = (2 + 2/(4n^2 - 1))\,\rho^{-2n}/(1 - \rho^{-2})`$ of §12.8 for the rule of $`n`$ nodes. This is held to $`2^{-50}`$ of the sum of the carriers' largest gains. All of it but $`\varepsilon`$ is the same for every rule, so that one ellipse tells of each of them whether it does.

A panel twice as long takes fewer than twice as many nodes. So a stretch in which the flow takes no loop is cut into the fewest equal panels for which a rule of up to 64 nodes does, and they take the rule with the fewest nodes that does: one as short as those between the corners of laws whose numbers move (§11.3) takes 8, 16 or 24. A stretch with a loop that it takes is cut in the same way into panels one after another, each as long as 64 nodes let it be and as the steps of its flow that there is room for reach (§9.5). In the number of nodes the depth and the speed of the modulation tell, and the accuracy asked for hardly.

Any ellipse gives a bound, and how high the one is that tells the most hangs on the voice, on how fast its operators turn and on how deeply they modulate one another, and on whether the panel takes many nodes or few, but hardly on its length by itself. So a voice goes on from the two heights, one for either, by which its last panels were bounded, and from what the bounds said, which tells how long the next may be; and one panel in a few is bounded by a height a little above it or below, which stays where fewer nodes would do by it. A panel so short that such a height is more than ten times its length asks for lower ones of its own. No panel is taken whose own bound does not hold, so that the search tells in how many nodes are taken and never in what they leave out.

- **The work** has no limit that the accuracy would pay for: a patch takes the panels that it asks for. Their number grows as the operators' frequency, and with the depth of the modulation: in a quantum at 44.1 kHz, six operators side by side ask for some 15 for each megahertz of it, a stack of four at the full output level for 82 000. So that no number, however far beyond its scale, can keep the engine for ever, `voice.max_panels` says how many a voice may take in a quantum, a step of the flow (§9.5) counting as one, and so each whole SPEED or DELAY that the LFO's pass on their way (§6.1). Its default, $`2^{20}`$, is some seconds' work for these 16 samples, and leaves that stack room up to 12 MHz, some sixteen times as high as the highest key and the highest ratio take an operator. What asks for more than a few hundred plays offline rather than live. A stretch that asks for more than are left is silent, and so is the voice until the quantum's end, its phases and its envelopes going on; one with a loop that the flow takes is silent from where its panels have come once its steps leave none, or could leave none even if each were sixteen times as long as the last.
- **What binary64 does not hold** (§0.5) is silent as well: a stretch in which an operator turns more than $`2^{46}`$ times a sample, so that a node's phase would be lost in the rounding of its place, one in which a pitch lies more than 1023 octaves from 1 Hz, and one in which what a loop feeds back is multiplied by more than $`2^{1000}`$. An operator's level beyond a gain of $`2^{960}`$ gives that gain, and an output at a node is held at $`2^{1000}`$ in size, so that no sum of them leaves binary64.

### 11.3 Stretches

A voice is taken over time in stretches, each as long as no law of it changes its form (`keptone-engine::voice::course`).

- **Laws that end at a known instant** end a stretch there: a segment of the pitch envelope (§5), a glide's arrival and a glissando's steps (§7.3); a line in which a position, a volume, κ or the output's gain moves (§7.1, §14); a switch's ramp, a change's and a fade's (§8.5, §4.7, §13.2); the two corners of the LFO's delay (§6.4); and, where the rates' key holds still, an envelope's segment, its arrival at a level and its passing of the attack's knee (§4). A jump there splits the integral, and nothing of it is smoothed.
- **Laws that follow something that moves** keep their form as long as it stays in one of their cells, between two whole steps (§0.6) or on one side of a limit (§0.7): the depths and the bend while positions move (§7.1, §2.4), a tuning between two of its keys (§2.1), the LFO's wave between two of its corners or edges (§6.2), an envelope's rate between two whole keys and ρ, under `eg.rate_law = dx7`, between two of the rates at which its slope changes (§4.1), and the offset between two groups of keys, two of the curves' steps and the limits of λ and $`O`$ (§3.2). So a law is worked out over a stretch as its section has it, its lines and its limits taken of the series of what moves (`keptone-engine::voice::laws`), each in the cell that holds just after the stretch's start, and the stretch ends where one of them first leaves its cell. That is found from the series: from a place where it lies a distance $`q`$ from the cell's end, moving toward it at the speed $`v`$, with $`w`$ no smaller than its second derivative anywhere on the stretch, the next place is the one at which $`vs + ws^2/2 = q`$, before which it cannot have got there. So no crossing is passed over, and a crossing is met as fast as the square of what is left.
- **The series.** The pitch that a stretch adds to an operator's own is a line, the pitch envelope's and the positions', plus a glide's exponential (§7.3), plus the LFO's depth, a line, times its wave, a line, a sine or a constant (§6). $`2`$ to it, and that function's integral, are worked out once for the operators in the ratio mode and once for those in the fixed mode, and scaled by each one's frequency; an operator whose own ratio or pitch is on its way (§0.8) takes the integral of that function times its own. A gain is $`2`$ to its level less full scale, in octaves, so that a level near full scale loses nothing to the size of $`T`$; the level is the envelope's law (§4) at the progress $`\int\rho\,\mathrm{d}t`$, which is a line where the rates' key holds still and the integral of ρ's own series where it moves, plus the offset's, plus the amplitude modulation's logarithm (§7.2).
- **How long.** A stretch over which the rest of a series passes $`2^{-56}`$ of a turn or of an octave, or $`2^{-54}`$ of a gain, is halved, and so on. From the ninth halving of one stretch on each counts as a panel does (§11.2).

Previous: [10. Antialiasing](10-antialiasing.md) · Next: [12. Reference functions](12-functions.md)

<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 4. Operator envelope (`keptone-engine::eg`)

State: the segment index $`i \in \{0, 1, 2, 3\}`$ (targets L1…L4), the segment's start, an instant $`(n_0, \eta_0)`$ (§0.1), and the start level $`T_0`$. During a segment, $`T`$ at the engine sample $`n`$ is the closed form below evaluated at $`t = (n - n_0 - \eta_0)/f_{\mathrm{e}}`$, the time since the start. It is never an accumulated sum (§0.3). A segment ends where its level, as the DX7 takes it, has reached its target and its wait is over (§4.4, §4.6), and the next starts at that instant, between two samples where it falls there.

### 4.1 Rate

```math
q_i = \mathrm{min}(63, \lfloor 41 R_i / 64\rfloor + \text{RS}(k_{\mathrm{R}})),\qquad \text{RS}(k_{\mathrm{R}}) = \lfloor \text{KRS} \cdot \mathrm{clamp}(\lfloor k_{\mathrm{R}}/3\rfloor - 7, 0, 31)/8 \rfloor
```

[LEVIEN-EG, MSFA `ScaleRate`; verify]. Between integers of $`R_i`$, of the key and of KRS, $`q_i`$ is interpolated (§0.6), so that a rate between steps is continuous. $`k_{\mathrm{R}}`$ is the key of the rates (§2.6). The bounds of the group of keys and of $`q_i`$ are limits of the instrument (§0.7): a rate above 99 or a sensitivity above 7 speeds the envelope past $`q_i = 63`$, while the group, which only keys and positions reach, holds its bounds wherever the key lies. $`q_i`$ takes its bound at whole rates, keys and sensitivities, before it is interpolated; with a rate or a sensitivity beyond its scale, it is $`q_i`$ at their scales' nearer ends, its bound taken, plus the difference that they make to $`\lfloor 41 R_i/64\rfloor + \text{RS}(k_{\mathrm{R}})`$, each interpolated (§0.7).

**verify** (VERIFICATION V20). The DX7's firmware writes only the rate scaling's sensitivity to the EGS, which scales the rates itself [AJXS-ROM `PATCH_ACTIVATE_OPERATOR_KBD_SCALING_RATE`]: RS is the EGS's law, as [MSFA] gives it, with a variant that moves some of its steps by one (`SUPER_PRECISE`). The EGS determines the rates from its frequency and rate scaling buffers [DX7-SERVICE], whence §2.6's $`k_{\mathrm{R}}`$; when it reads them is not given, and Keptone follows $`k_{\mathrm{R}}`$ at each sample.

**Decay speed** (steps per second):

```math
\rho(q) = C\cdot 2^{\lfloor q/4\rfloor}\cdot(1 + (q - 4\lfloor q/4\rfloor)/4),\qquad C = \texttt{eg.clock\_hz}/4096
```

- $`\rho`$ is continuous in real $`q`$: it interpolates $`2^{q/4}`$ linearly between multiples of 4.
- `eg.clock_hz` is the default 49 096. At $`q = 0`$ the level then falls by one step every 4096 samples of the hardware clock, 0.2819 dB/s [LEVIEN-EG].
- The DX7's sample clock is 49 096 Hz, its OPS taking 96 operators every 20.368 μs [DX7-SERVICE]. MSFA's envelope applies the same increments at every sample of its own rate [MSFA `env.cc`], so that at 44.1 kHz its speeds are 44 100/49 096 ≈ 0.898 of these: an effect of its sample rate, not a measurement (VERIFICATION V7). `eg.clock_hz = 44100` gives MSFA's speeds.
- `eg.rate_law = dx7 | exponential`. `exponential` uses $`C\cdot 2^{q/4}`$.

### 4.2 Decay (target below current)

```math
T(t) = T_0 - \rho t,\quad\text{until } T = T_{\text{target}}
```

The DX7's decays are exponential in amplitude, so they are linear in $`T`$ [LEVIEN-EG, MRG-EG].

### 4.3 Attack (target above current)

**Jump.** Whenever a segment rises, at its start or where a change re-anchors it (§4.7), a level below $`T_{\text{jump}} = 1716`$, 1700 steps above the DX7's floor (§4.6), jumps to $`T_{\text{jump}}`$ [LEVIEN-EG; MSFA's `jumptarget`], as MSFA tests it at every sample of a rise; a target below $`T_{\text{jump}}`$ is then taken at once, as MSFA takes it [MSFA `Env::getsample`]. Where a segment that an event starts or re-anchors is over at the event's instant, its target taken at once or its level there already, the sample at that instant takes what follows it (§0.3). `eg.attack_jump = true` by default; with `false`, a rise follows the law below from where it starts.

**Law.**

```math
\frac{\mathrm{d}T}{\mathrm{d}t} = \rho\cdot\mathrm{max}\left(1,\ 2 + \frac{T_{\text{full}} - T}{256}\right)
```

Up to $`T_{\text{full}} + 256`$, where the multiplier comes down to 1, the level follows

```math
T(t) = T^{\ast} - (T^{\ast} - T_0)\mathrm{e}^{-\rho t/256},\qquad T^{\ast} = T_{\text{full}} + 512
```

and above it rises at the speed $`\rho`$, so that it reaches every target. A target up to $`T_{\text{full}} + 256`$ is reached at

```math
t^{\ast} = \frac{256}{\rho}\,\ln\,\frac{T^{\ast} - T_0}{T^{\ast} - T_{\text{target}}}
```

It is computed as $`(256\ln\,2/\rho)\,\mathrm{log2p1}((T_{\text{target}} - T_0)/(T^{\ast} - T_{\text{target}}))`$ (§12.4), which keeps its accuracy where the start is near the target.

- The hardware uses the integer multiplier $`2 + \lfloor (T_{\text{full}} - T)/256\rfloor`$ [LEVIEN-EG], which changes the attack's speed in bands of 256 steps; the law above is the continuous one that the bands step (§15).
- The DX7's targets stay below $`T_{\text{full}} + 256`$: the largest it reaches is $`4032 + 4240 - 4256 = 4016`$, in the band whose multiplier is 1. A level beyond the scale can lie above (§0.5), and there the speed stays that band's, where the formula's would fall to 0 at $`T^{\ast}`$ and never reach a target there.

### 4.4 Segments that do not move

A segment that does not move, its target being the level it starts at, both as the DX7 takes them (§4.6), waits before it ends; patches use this as a delay. It waits as long as it would take to move $`W = 480`$ steps at its speed, $`W/\rho(q_i)`$, and in segment 0 a twentieth of that [MSFA `ACCURATE_ENVELOPE`; verify]: MSFA's waits, measured on two TF1s for rates below 77, are 40 s at rate 0 and lie within −6 % and +10 % of this law (VERIFICATION V8). A segment that moves by $`m`$ steps, less than one, waits $`(1 - m)\,W/\rho(q_i)`$ from its start while it moves, and ends once both are done: the DX7's levels are whole steps at its parameters' steps, so that two that differ do so by a step at least, and between the steps the wait vanishes continuously (§0.6). A key-off ends a wait (§4.5). `eg.static_segments = dx7 | none`, default `dx7`; with `none`, no segment waits. A wait ends at its instant (§0.3).

### 4.5 Key events

- **Key-on:** segment 0 starts from the level the voice is at, as the DX7's firmware has the EGS start it, with a key-off and then a key-on [AJXS-ROM `VOICE_ADD_POLY`]: from where its envelope is, for a voice taken while it sounds (§13.2), and from $`T(L_4)`$, for a voice whose note has ended or that has had none. A mono part's legato note sends no key event, and the envelopes go on [AJXS-ROM `VOICE_ADD_MONO`] (§7.3).
- **Hold:** after segment 2 the level holds at L3 while the key is down or the sustain pedal holds the note [AJXS-ROM `VOICE_REMOVE`].
- **Key-off:** once neither the key nor the pedal holds the note, segment 3 (target L4) starts from the current $`T`$, by the rise or the fall law as its direction says; a key-off during a wait ends the wait.
- After segment 3 the level holds at L4. A non-zero L4 sustains after release (DX7 behaviour, kept).

### 4.6 The floor

The DX7 holds an operator's level no lower than its floor $`T_{\mathrm{F}} = 16`$, 90 dB below full scale [MSFA `Env::advance`, LEVIEN-EG]: a segment whose target lies below $`T_{\mathrm{F}}`$ ends where its level reaches $`T_{\mathrm{F}}`$, one that starts there toward a target there waits (§4.4), and a decayed operator rests there until its voice is stolen.

Keptone removes the floor from the level and keeps its timing. A segment starts, waits and ends where the DX7's would, with its level and its target each taken no lower than $`T_{\mathrm{F}}`$; the level itself goes on below $`T_{\mathrm{F}}`$ toward the target of the segment it is in, by that segment's law (§4.2, §4.3), and stays where it reaches it; and a segment that rises, as the DX7 takes it, starts its level from $`\mathrm{max}(T, T_{\mathrm{F}})`$. So $`\mathrm{max}(T, T_{\mathrm{F}})`$ is the DX7's level at every instant: a patch's segments keep the DX7's times, and below the floor the level falls on toward its target instead of resting (§15).

An EG level of 0 targets $`-\infty`$, toward which the level falls at its segment's speed. A level between 0 and 1 is interpolated in the gain $`g`$ (§3.4), from 0 at level 0 to the gain of level 1, so that its target falls continuously to $`-\infty`$ (§0.6), and a level at or below 0 is silent. An operator whose $`T`$ lies below $`T_{\text{end}}`$ (`eg.end_db`, default −200 dB relative to $`g = 1`$) has gain 0, until a segment or a change's ramp (§4.7) takes $`T`$ up to it; at 0 dB or above, `eg.end_db` silences every operator below unity gain.

### 4.7 Live parameter changes

A change to a rate or level during a segment re-anchors the closed form at the change's instant (§0.3), from the $`T`$ there, toward the new target at the new speed; a change to the pitch envelope's re-anchors it in the same way (§5). A re-anchored segment keeps what its wait has counted: the wait counts the progress $`\int\rho\,\mathrm{d}t`$ from the segment's start, at each moment's speed, and the segment ends once its re-anchored move is done and that progress has reached the wait that the move leaves, $`W(1 - m)`$ for a move of $`m`$ steps from the level at the change, as the DX7 takes them (§4.4); so a rate that the host automates through a wait still ends it. The envelope's own state is $`E`$, its part of $`T = E + O - 4256`$ (§3.3): each segment goes from $`E`$ where it starts to its target's, and $`T`$ is the sum with the offset there, taken last, so that an offset however large takes nothing from what the envelope does (§0.5). A change to the output level, the scaling or the velocity sensitivity moves $`O`$, and with it $`T`$ and every target, and leaves the envelope's segments where they were; `param.level_glide_s`, default 0.002, ramps such a change linearly in $`T`$ over that time, so that host automation does not click, and 0 makes it at once: $`O(t) = O_{\text{new}}(t) - (1 - r(t))\,(O_{\text{new}}(t_0) - O(t_0))`$, $`r`$ rising linearly from 0 at the change's instant $`t_0`$ to 1 after that time, $`O_{\text{new}}`$ the new parameters' offset, which follows $`k_{\mathrm{s}}`$, and $`O(t_0)`$ the offset there, the one that a ramp under way has reached where a change comes during it. Where an operator's offset gives it no level on one side of the change, its $`\lambda`$ at or below 0 (§3.2), that side's offset is the one at which its $`T`$ lies at the end level of `eg.end_db` at the change, below which it gives nothing (§4.6): an operator falling silent ramps to that offset and is silent from the ramp's end on, one rising from silence ramps from it, and where its $`T`$ lies below that level at the change the change acts at once. The laws that depend on $`T`$ within a segment, the attack's speed (§4.3), the floor (§4.6) and the wait (§4.4), take $`O`$ as it was at the segment's start. Under `scaling.key = pitch`, $`O`$ follows $`k_{\mathrm{s}}`$ at every instant (§2.6), without the glide. Wherever the rates' key $`k_{\mathrm{R}}`$ moves within a segment, as the pitch envelope and the portamento move it under `scaling.rate_key = frequency`, the default, a segment's laws take $`\int\rho\,\mathrm{d}t`$ in place of $`\rho t`$, evaluated as §2.5 evaluates the phase. The integral is split where $`k_{\mathrm{R}}`$ has a corner or a jump, as §2.5 splits the pitch, and where $`\rho`$ has a corner as a function of $`k_{\mathrm{R}}`$: where $`k_{\mathrm{R}}`$ crosses a whole key from 23 to 114 at which $`q_i`$'s slope in the key changes, $`q_i`$ being linear between whole keys and holding still below 23 and above 114, where the group of keys holds its bounds (§4.1), and, under `eg.rate_law = dx7`, where $`q_i`$ crosses a multiple of 4, while $`\rho`$ is finite and above 0 there. Between two such instants $`\rho`$ is linear in $`k_{\mathrm{R}}`$ under `dx7`, so that its integral is in closed form: the trapezoid's where $`k_{\mathrm{R}}`$ is linear in time, and with a glide (§7.3) one that the glide's law integrates; under `exponential`, $`\rho`$ is an exponential of $`k_{\mathrm{R}}`$, in closed form where $`k_{\mathrm{R}}`$ is linear (§2.5's $`E`$) and integrated by §2.5's rule on the parts that its truncation needs elsewhere. With a glide, $`k_{\mathrm{R}}`$ is monotone on either side of the one instant at which its derivative can vanish, and each crossing is found there by Newton's iteration within its bracket. Under `scaling.rate_key = level` with `scaling.key = pitch`, $`k_{\mathrm{R}}`$ is the scaling key, which the bend, the per-note pitch and the LFO move too (§2.6), and on a piece of the pitch (§2.5) a sine, or a triangle or a saw whose depth a fade or a controller moves, can turn it many times: such a piece is halved until each part either holds no corner of $`\rho`$ within $`k_{\mathrm{R}}`$'s range there, which lies within $`ML^2/8`$ of its values at the part's ends, $`M`$ a bound of $`\left|k_{\mathrm{R}}''\right|`$ on the part and $`L`$ its length, or has $`k_{\mathrm{R}}`$ monotone, its slope at the part's middle beyond $`ML`$, where each crossing is found by Newton's iteration within its bracket. A range that passes a corner by no more than $`k_{\mathrm{R}}`$'s own rounding is taken as holding none, which moves the progress as an error of twice that rounding in $`k_{\mathrm{R}}`$ would, and a part halved 60 times is taken as monotone. On a part without a corner, under `dx7`, the progress is the part's length times $`\rho`$ at $`k_{\mathrm{R}}`$'s mean over it, $`\rho`$ being affine in $`k_{\mathrm{R}}`$ there; the mean is in closed form, the sine's part of it through sinc and its derivative (§12.2), its depth linear on the piece, so that it keeps its accuracy however few or many turns the sine makes on the part; under `exponential`, §2.5's rule integrates it. A segment ends at the instant where its progress reaches its end (§4.4), found from the same forms: a quadratic's root where $`\rho`$ is linear in time, a logarithm where it is exponential, and Newton's iteration within its bracket elsewhere. Over the samples on which $`k_{\mathrm{R}}`$ moves, a segment's progress is summed from each sample's by two-sums, as §2.5 sums the phase, and where $`k_{\mathrm{R}}`$ holds still over a sample at its key at the last sample's end, the closed form $`\rho t`$ goes on from there. A sample whose rates' key or progress would take more pieces than `osc.max_pieces` integrates the progress instead by the 3-point rule on that many equal parts of the sample, from the sample's start, $`\rho`$ taken at the rule's instants, and a segment that ends within such a part ends where its progress, taken as even across the part, reaches its end. A change to a pitch parameter (§2) acts at once, the phases going on (§2.5); one that moves $`k_{\mathrm{s}}`$ or $`k_{\mathrm{R}}`$, as the transpose does, moves $`O`$ as a change to the scaling does and the rates at once.

Previous: [3. Levels](03-levels.md) · Next: [5. Pitch envelope](05-pitch-envelope.md)

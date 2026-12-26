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

State: the segment index $`i \in \{0, 1, 2, 3\}`$ (targets L1…L4), the segment's start, an instant $`(n_0, \eta_0)`$ (§0.1), and the start level $`T_0`$. During a segment, $`T`$ is the closed form below of the progress that the segment has made since its start, $`\rho t`$ where its speed holds still. A segment ends where its level, as the DX7 takes it, has reached its target and its wait is over (§4.4, §4.6), and the next starts at that instant, between two samples where it falls there.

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

An EG level of 0 targets $`-\infty`$, toward which the level falls at its segment's speed. A level between 0 and 1 is interpolated in the gain $`g`$ (§3.4), from 0 at level 0 to the gain of level 1, so that its target falls continuously to $`-\infty`$ (§0.6), and a level at or below 0 is silent. Nothing cuts a level off on its way there: the gain falls with it for as long as its voice sounds (§13.3).

### 4.7 Live parameter changes

The laws of §4.1 to §4.6 hold at each instant with the parameters that there are then, whose numbers go to new values in lines (§0.8), and with the key of the rates $`k_{\mathrm{R}}`$ and the scaling key $`k_{\mathrm{s}}`$ as they move (§2.6).

- **Speed.** A segment's laws take its progress $`\Phi = \int\rho\,\mathrm{d}t`$ in the place of $`\rho t`$, at each instant at the speed that the rate, the rate scaling and $`k_{\mathrm{R}}`$ give there. The integral is split where one of the three has a corner or a jump, as §2.5 splits the pitch, and where $`\rho`$ has one as a function of them: where a rate or the rate scaling crosses a whole step, where $`k_{\mathrm{R}}`$ crosses a whole key from 23 to 114 at which $`q_i`$'s slope in the key changes, $`q_i`$ being linear between whole keys and holding still below 23 and above 114, where the group of keys holds its bounds (§4.1), and, under `eg.rate_law = dx7`, where $`q_i`$ crosses a multiple of 4. The first such crossing on a stretch of time is found from the series of what moves (§11.3). Between two of them $`q_i`$ is a series in time, and $`\rho`$ linear in it under `dx7` and an exponential of it under `exponential`, so that it is a series as well, and its integral another (§12.10).
- **Target.** The level goes toward the target that there is at each instant, by its segment's law: down at the speed $`\rho`$ from above it (§4.2), and up by the law of the attack from below it (§4.3), a rise that starts from below $`T_{\text{jump}}`$ jumping there, or to its target if that is lower. Once it has met the target it goes with it, for as long as that falls no faster than $`\rho`$ and, above $`T_{\text{jump}}`$, rises no faster than the attack does from there; a faster one it follows at its own pace until it meets it again. So the level follows L3 while the key is held after segment 2, and L4 after segment 3.
- **A segment's end.** A segment ends at the instant at which its level has met its target, both as the DX7 takes them (§4.6), and its wait is over. The wait is $`W(1 - m)`$ of its progress $`\Phi`$ (§4.4), $`m`$ the steps by which that level has moved since the segment's start, whichever way, as long as they are fewer than one; so a segment that a new rate finds waiting waits on at that rate, one whose target sets out from where the level rests goes with it, and ends once the two have gone a step together or the wait is over, and one that starts with a jump of a step or more to its target (§4.3) is over there and then, however fast the target goes on.
- **Offset.** The envelope's own state is $`E`$, its part of $`T = E + O - 4256`$ (§3.3): each segment goes from $`E`$ where it starts to its target's, and $`T`$ is the sum with the offset there, taken last, so that an offset however large takes nothing from what the envelope does (§0.5). The output level, the scaling and the velocity sensitivity move $`O`$, and with it $`T`$ and every target, and leave the envelope's segments where they were; under `scaling.key = pitch`, $`O`$ follows $`k_{\mathrm{s}}`$ at every instant (§2.6). The laws that depend on $`T`$ within a segment, the attack's speed (§4.3), the floor (§4.6) and the wait (§4.4), take $`O`$ as it was at the segment's start, and for an operator that is silent there one at which every level lies below the floor.
- **At once.** What changes at an instant, a patch as a whole or another curve of the scaling, takes the segment on from the $`T`$ there toward the new target at the new speed. A new offset ramps linearly in $`T`$ over `param.level_glide_s`, default 0.002, so that it does not click, and 0 makes it at once: $`O(t) = O_{\text{new}}(t) - (1 - r(t))\,(O_{\text{new}}(t_0) - O(t_0))`$, $`r`$ rising linearly from 0 at the change's instant $`t_0`$ to 1 after that time, $`O_{\text{new}}`$ the new parameters' offset, which follows $`k_{\mathrm{s}}`$ and their numbers' lines, and $`O(t_0)`$ the offset there, the one that a ramp under way has reached where a change comes during it. Where an operator's offset gives it no level on one side of the change, its $`\lambda`$ at or below 0 (§3.2), that side's offset is the one at which its $`T`$ lies at the level at which a voice ends (§13.3), a gain of −320 dB, at the change: an operator falling silent ramps to that offset and is silent from the ramp's end on, one rising from silence ramps from it, and where its $`T`$ lies below that level at the change the change acts at once.

A change to a pitch parameter (§2) leaves the phases going on (§2.5); one that moves $`k_{\mathrm{s}}`$ or $`k_{\mathrm{R}}`$, as the transpose does, moves $`O`$ and the rates with it, in its line too.

Previous: [3. Levels](03-levels.md) · Next: [5. Pitch envelope](05-pitch-envelope.md)

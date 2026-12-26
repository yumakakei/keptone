<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 6. LFO (`keptone-engine::lfo`)

### 6.1 Frequency

The DX7's firmware advances the LFO's phase, 16 bits, at every interrupt of its timer, the one that runs the pitch envelope at every second (§5), $`f_{\text{tick}} = 9.4265\,\text{MHz}/(8\cdot 3165) \approx 372.3`$ Hz [AJXS-ROM `HANDLER_OCF`, `LFO_GET_AMPLITUDE`; VDX7, DX7-SERVICE], by an increment that it computes from the speed $`S`$ [AJXS-ROM `PATCH_ACTIVATE_SCALE_LFO_SPEED`]:

```math
f_{\text{LFO}} = \frac{f_{\text{tick}}}{65536}\cdot\begin{cases} 11\,\mathrm{max}(1, a) & a \lt 160 \\ a\cdot(11 + \lfloor (a - 160)/4\rfloor) & a \ge 160 \end{cases},\qquad a = \lfloor 165S/64\rfloor
```

so that speed 0 has a period of 16 s and speed 99 a frequency of 49.25 Hz. MSFA's measured table lies within 0.3 % of this law at every speed [MSFA `lfo.cc`] (VERIFICATION V10). A fractional speed interpolates in $`\log\,f`$ between the steps around it (§0.6). Below 0 the speed goes on along its first step, halving at each, and above 99 the law goes on as written, however many of the LFO's periods a sample then holds: the host's rate says what the output holds of the sidebands that the LFO makes (§11.1), and does not bound the LFO. Each corner and edge of its wave splits the output's integral (§11.3), so that a voice that takes an LFO of some thousands of periods a sample asks for more panels than `voice.max_panels` lets it have, and is silent (§11.2). Where a sample's advance of the phase, $`f_{\text{LFO}}/f_{\mathrm{s}}`$, reaches $`2^{53}`$ turns, beyond binary64's resolution of a turn, the phase stands still, as an operator's does (§2.2), and a frequency beyond binary64's largest number is taken at that number. The LFO's phase is in turns, $`\phi = \phi_0 + f_{\text{LFO}}\cdot(t - t_0)`$ in closed form from its last start $`t_0`$, an instant (§0.1): the engine's first sample, where $`\phi = 0`$, a key-on that resets it (§6.5), or a change of speed at once, which carries the phase over without a jump. The product $`f_{\text{LFO}}\cdot(t - t_0)`$ is formed exactly, as the sum of two binary64 numbers with a fused multiply–add (§0.2), and reduced to its fraction, so that the phase keeps its precision however long the LFO runs.

While SPEED goes to a new value (§0.8), the phase is the integral of the frequency that it has at each instant. Between two whole speeds $`\log\,f`$ goes in a line, so that a stretch of $`t`$ seconds from a frequency $`f_0`$ on, over which it moves by $`x`$ octaves, makes

```math
f_0\,t\,\frac{2^x - 1}{x\,\ln\,2}
```

turns, and a line that passes whole speeds adds up what it makes between each two of them. Each speed that it passes in a quantum counts as a panel of `voice.max_panels` (§11.2), and an LFO whose line passes more of them in a quantum than that, as SPEED does from tens of millions beyond its scale, stands still over it.

### 6.2 Waveforms, $`\ell \in [-1, 1]`$

| Wave | $`\ell`$ at a phase $`\phi`$ taken in [0, 1) |
| --- | --- |
| triangle | $`\left\|4\phi - 2\right\| - 1`$: +1 at 0, −1 at ½ |
| saw down | $`1 - 2\phi`$ |
| saw up | $`2\phi - 1`$ |
| square | −1 below ½, +1 from ½ on |
| sine | $`-\sin\,2\pi\phi`$ |
| sample & hold | a new value at each wrap of the phase and at each reset (§6.5), held until the next |

The phase is counted from where the firmware's key sync puts it, half a turn into the firmware's own [AJXS-ROM `LFO_GET_AMPLITUDE`, `VOICE_ADD_POLY`] (VERIFICATION V11): the firmware's triangle has its minimum at its phase 0, its saws jump at half a turn, where its square turns from +1 to −1 and its S&H draws a new value, and its key sync sets its phase just below half a turn, so that its waves start where these start at 0. Waveform edges are not band-limited: the LFO is a control signal, a function of continuous time whose corners and edges split the phase's integral (§2.5); at an edge it takes its new value from the edge's instant on.

### 6.3 Random source

SplitMix64, the generator KIRAL's tests use, read at counters, so that a value needs no history: a stream seeded with $`x`$ gives as its value of index $`i \ge 1`$ SplitMix64's $`i`$-th output from the state $`x`$, its finaliser applied to $`x + i\gamma`$ modulo $`2^{64}`$, $`\gamma`$ = 0x9E3779B97F4A7C15. A part $`j`$, 0 for the first, has three streams, seeded with the outputs $`3j + 1`$, $`3j + 2`$ and $`3j + 3`$ of SplitMix64 from `lfo.seed`: the S&H values of the part's LFO, its $`c`$-th value since the engine's first sample, from 0, taking index $`c + 1`$; those of its voices' LFOs under `lfo.scope = voice`; and the random phases of §2.5. A note draws from streams of its own, seeded from the second and the third: the part's $`m`$-th note, from 0, takes their values of index $`m + 1`$ as its two seeds, the $`c`$-th value of its LFO, from 0, taking index $`c + 1`$ of the first, and the phase of its operator $`k`$ index $`k`$ of the second. A part's values thus depend on its own input alone, and every note draws values of its own, however many values its LFO draws and however many operators it has. Of an output $`x`$, an S&H value is $`2\lfloor x/2^{11}\rfloor \cdot 2^{-53} - 1`$, in $`[-1, 1)`$, and a phase $`\lfloor x/2^{11}\rfloor \cdot 2^{-53}`$, in $`[0, 1)`$.

### 6.4 Delay fade $`w(t)`$

At every interrupt of §6.1 the firmware adds to a 16-bit counter the increment $`i_{\mathrm{d}} = (16 + (a \bmod 16))\cdot 2^{2 + \lfloor a/16\rfloor}`$, $`a = 99 - \text{DELAY}`$; once the counter overflows, it raises an 8-bit fade by $`\mathrm{max}(1, \lfloor i_{\mathrm{d}}/256\rfloor)`$ at every interrupt, up to 255, and scales the LFO's depths by it (§2.4, §7.2) [AJXS-ROM `PATCH_ACTIVATE_SCALE_LFO_DELAY`, `LFO_GET_AMPLITUDE`, `MOD_PITCH_LOAD_TO_EGS`, `MOD_AMP_LOAD_TO_EGS`]. So:

- Stage 1 lasts $`t_1 = 2^{16}/(i_{\mathrm{d}}f_{\text{tick}})`$ s, with $`w = 0`$.
- Stage 2 lasts $`t_2 = 256/(\mathrm{max}(1, \lfloor i_{\mathrm{d}}/256\rfloor)f_{\text{tick}})`$ s, with $`w`$ rising linearly from 0 to 1.
- DELAY 99 gives 2.75 s and 0.69 s, and DELAY 1 38 ms each. With DELAY 0 there is no delay, $`w \equiv 1`$: the firmware restarts no delay of a patch whose DELAY is 0 [AJXS-ROM `VOICE_ADD_POLY`].
- Between the steps of DELAY, $`t_1`$ and $`t_2`$ are interpolated (§0.6). At or below 0 there is no delay, and above 99 the law goes on as written, with Euclid's division for $`a`$ below 0, so that $`t_1`$ doubles every 16 steps and $`t_2`$ stays 0.69 s.
- While DELAY goes to a new value (§0.8), the share of a stage that has passed grows at each instant by the inverse of the length that the stage has there. Between two whole DELAYs that length goes in a line, so that $`t`$ seconds from a length $`t_0`$ on, over which it grows by $`l`$ a second, make $`\ln(1 + lt/t_0)/l`$ of the stage; the whole DELAYs that a line passes count as SPEED's do (§6.1).

MSFA's constant 25 190 424 s⁻¹, which its comment takes from a period of 15.5 s at speed 0, is $`2^{16}f_{\text{tick}}`$ for a tick 3.2 % faster than the firmware's; the firmware's tick, which gives speed 0 the 16 s of MSFA's own table, replaces it (VERIFICATION V12).

### 6.5 Sync and scope

- Every key-on of a poly part, and every key-on of a mono part but a legato one, which another held key precedes, restarts the LFO's delay and, with LFO SYNC, resets its phase to 0, where the S&H draws a new value [AJXS-ROM `VOICE_ADD_POLY`, `VOICE_ADD_MONO`].
- A new DELAY leaves the share of its stage that has passed as it is, and what is left goes by at the length that the stage has from there on (§6.4), as a new speed leaves the phase where it is (§6.1); where DELAY comes to 0 the delay is over.
- The DX7 has one LFO shared by all voices, and each part has one shared by its voices (§13.5). `lfo.scope = part | voice`, default `part`. With `part`, a key-on restarts the part's LFO for all its voices. With `voice`, each voice has an LFO of its own, whose delay starts at its key-on and whose phase, with LFO SYNC, starts at 0 there; without LFO SYNC, every voice takes the part's phase, which no key-on resets, and the way of the part's SPEED with it, while the DELAY of a voice's own, and with LFO SYNC its SPEED, are there from its start, or go along a host's line from where that is there (§0.8).

Previous: [5. Pitch envelope](05-pitch-envelope.md) · Next: [7. Controllers and amplitude modulation](07-controllers.md)

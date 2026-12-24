<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 14. Output (`keptone-engine::mix`)

A part's sum at engine sample $`n`$ is its voices' carriers at the output's instant $`t_n - s_{\mathrm{out}}`$ (§10.5), mono (§13.5):

```math
S[n] = \sum_{\text{voices}}\sum_{c\in\text{carriers}} y_c[n]
```

its voices taken in the order of the part's slots (§13.2), and each voice's carriers in the order of their numbers (§8.2), their sum multiplied by the note's own volume, a factor that is 1 until an expression gives it (DESIGN §7.3) and that moves as §7.1 says. Each part has filters of its own: where ADAA's droop is equalised (§10.7), its equaliser takes $`S`$ at $`f_{\mathrm{e}}`$, and its decimators then take it to the host's rate (§11.2), so that host sample $`i`$ of the part's sum comes after them; at $`M = 1`$ there are no decimators.

- The output is one port. With `output.channels = stereo`, the default, it has two channels, and each part's sum, at the host's rate and after its filters, goes to both, scaled by its level and placed by its pan, as $`((\texttt{output.gain}\cdot S)\cdot v)\cdot q`$ for the part's sum $`S`$, its level $`v`$ and the pan's gain $`q`$ for the channel: at the centre, the pan's default, $`q = 1`$ on both. With `mono` it has one channel, which takes every part's sum, scaled by its level, without its pan. The port adds the parts in the order of their indices. `output.gain`, the levels and the pans act after the filters, so that no gain, however small, takes a filter's state toward the flush of §13.4. The pan's law and per-operator pan are later settings; outputs beyond these are the host's, another instance on another track (DESIGN §1).
- A part's level is $`v = (V\cdot E)^2`$, with $`V`$ its volume and $`E`$ its expression, two controllers of the part from 0 to 1, each 1 at rest: the law that MIDI recommends for its controllers 7 and 11, $`40\log_{10}\,V + 40\log_{10}\,E`$ decibels [MIDI-CC-PROFILE], where the DX7 takes controller 7 in eight steps of an analog volume behind its converter (§15). The two move as the part's other controllers do (§7.1), and beyond their ends the law holds as it is written (§0.5). A part's own volume, a number of its data, comes with M9b (§13.5) as a factor beside them.
- `output.gain` defaults to 0.5, which puts one full-scale carrier at 0 dBFS; below 0 it inverts the output. A change of it while the output sounds moves it in a straight line from where it is to the new value over `param.level_glide_s`, as a switch moves its operator's factor (§8.5). Host sample $`i`$ takes the gain, and each part's level, of the instant that its output stands for, $`N_{\mathrm{lat}}`$ host samples before it (§10.5), so that a change reaches the sound with the notes of its own instant.
- `output.carrier_normalization = none | count | sqrt-count`, default `none` (DX7): `count` divides a voice's sum by the number of its graph's carriers, switched off or not, and `sqrt-count` by that number's square root.
- When the host offers 64-bit ports, the output stays binary64. Otherwise it is rounded to nearest binary32 with no dither: the signal's own floor is far below binary32's resolution. A magnitude below binary32's least normal number, $`2^{-126}`$, some −759 dB, is given as 0: as a note ends, the output falls through binary32's subnormals with its filters' states, on their way to the flush of §13.4, and neither the host nor what it sends the signal on to should have to compute with them. Each product and sum of the output is taken no further than the format's largest finite number, so that a gain, a level or a pan beyond its scale gives no infinity, and so no NaN.
- There is no limiter or soft clip; that is the host's business.

Previous: [13. Voices](13-voices.md) · Next: [15. What is removed, and what is kept](15-removed.md)

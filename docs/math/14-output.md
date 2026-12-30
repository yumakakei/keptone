<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 14. Output (`keptone-engine::{engine, voice}`)

The signal whose integral the output is (§11.1) is the sum of what every part's voices give at an instant,

```math
S(t) = \texttt{output.gain}\cdot\sum_{\text{parts}} v\,q\sum_{\text{voices}} \frac{a}{N_{\mathrm{c}}}\sum_{c\,\in\,\text{carriers}} y_c,
```

each voice's carriers added in the order of their numbers (§8.2) and the voices in any, as each order keeps to the same bound of its roundings (§0.2), $`N_{\mathrm{c}}`$ what normalises them, and $`a`$ the note's own volume, a factor that is 1 until an expression gives it (DESIGN §7.3) and that moves as §7.1 says, times the fade of a voice that another part has taken or that is choked (§13.2, §13.3); $`v`$ the part's level and $`q`$ its pan's gain. Every factor is taken at the instant of what it scales, inside the integral, so that one that moves adds nothing of its own to the output, and a change reaches the sound with the notes of its own instant.

- The output is one port. With `output.channels = stereo`, the default, it has two channels, and each part's sum goes to both, placed by its pan: at the centre, the pan's default, $`q = 1`$ on both. With `mono` it has one channel, which takes every part's sum without its pan. The pan's law and per-operator pan are later settings; outputs beyond these are the host's, another instance on another track (DESIGN §1).
- A part's level is $`v = (V\cdot E)^2`$, with $`V`$ its volume and $`E`$ its expression, two controllers of the part from 0 to 1, each 1 at rest: the law that MIDI recommends for its controllers 7 and 11, $`40\log_{10}\,V + 40\log_{10}\,E`$ decibels [MIDI-CC-PROFILE], where the DX7 takes controller 7 in eight steps of an analog volume behind its converter (§15). The two move as the part's other controllers do (§7.1), and beyond their ends the law holds as it is written (§0.5). A part's own volume, a number of its data, comes with M9b (§13.5) as a factor beside them.
- `output.gain` defaults to 0.5, which puts one full-scale carrier at 0 dBFS; below 0 it inverts the output. A change of it while a note sounds moves it in a straight line from where it is to the new value over `param.level_glide_s`, as a switch moves its operator's factor (§8.5); where none does it is there at once; and along a host's line it goes in either case (§0.8).
- `output.carrier_normalization = none | count | sqrt-count` gives $`N_{\mathrm{c}}`$: 1 with `none`, the default (DX7); the number of the graph's carriers, switched off or not, with `count`; and that number's square root with `sqrt-count`.
- When the host offers 64-bit ports, the output stays binary64. Otherwise it is rounded to nearest binary32 with no dither: the signal's own floor is far below binary32's resolution. A magnitude below binary32's least normal number, $`2^{-126}`$, some −759 dB, is given as 0: as the output's kernel leaves a note's end behind, it falls through binary32's subnormals, and neither the host nor what it sends the signal on to should have to compute with them. Each product and sum of the output is taken no further than the format's largest finite number, so that a gain, a level or a pan beyond its scale gives no infinity, and so no NaN.
- There is no limiter or soft clip; that is the host's business.

Previous: [13. Voices](13-voices.md) · Next: [15. What is removed, and what is kept](15-removed.md)

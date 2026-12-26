<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 5. Pitch envelope (`keptone-engine::peg`)

```math
P_{\text{EG}} \in [-4, +4]\ \text{octaves},\qquad \text{level}(L) = \text{pt}[L]/32
```

- pt and pr are MSFA's `pitchtab` and `ratetab` [MSFA `pitchenv.cc`], which are the firmware's values as well [AJXS-ROM `PITCH_EG_PROCESS`]: pt = (−128, −116, −104, −95, −85, −76, −68, −61, −56, −52, −49, −46, −43, −41, −39, −37, −35, −33, −32, −31, −30, −29, −28, −27, −26, −25, −24, −23, −22, −21, −20, −19, −18, −17, −16, −15, −14, −13, −12, −11, −10, −9, −8, −7, −6, −5, −4, −3, −2, −1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 38, 40, 43, 46, 49, 53, 58, 65, 73, 82, 92, 103, 115, 127), and pr = (1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 16, 16, 17, 18, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 30, 31, 33, 34, 36, 37, 38, 39, 41, 42, 44, 46, 47, 49, 51, 53, 54, 56, 58, 60, 62, 64, 66, 68, 70, 72, 74, 76, 79, 82, 85, 88, 91, 94, 98, 102, 106, 110, 115, 120, 125, 130, 135, 141, 147, 153, 159, 165, 171, 178, 185, 193, 202, 211, 232, 243, 254, 255).
- The speed is $`\text{pr}[R]\,f_{\text{tick}}/8192`$ octaves per second, pr[R]/22.004, $`f_{\text{tick}} = 9.4265\,\text{MHz}/(8\cdot 3165) \approx 372.3`$ Hz being the rate of the firmware's timer: the firmware moves the level by pr[R]/4096 octave at every second interrupt of its timer, whose period is 3140 cycles of the CPU's clock, 9.4265 MHz/8 [VDX7, DX7-SERVICE], and the cycles until the interrupt's handler resets the counter, some 25 [AJXS-ROM `HANDLER_OCF`], where MSFA took pr[R]/21.3. The LFO (§6.1), its delay (§6.4) and the portamento (§7.3) run on the same timer and take the same $`f_{\text{tick}}`$.
- Linear in pitch, in both directions.
- Starts at L4 at every key-on of a voice, but for a mono part's legato key-on, which another held key precedes; moves to L1, L2 and L3, holds at L3 while the key or the sustain pedal holds the note, and goes to L4 at key-off [AJXS-ROM `VOICE_ADD_POLY`, `VOICE_ADD_MONO`, `PITCH_EG_PROCESS`]. A segment whose target is the level it starts at ends at once: the pitch envelope has no waits (§4.4 is the operators').
- Closed form per segment, like §4. Where its levels or rates are on their way to new values (§0.8), it goes toward the target that there is at each instant, at the speed that there is, up or down alike, and once it has met the target with it, for as long as that goes no faster; and a segment ends where its level has met its target (§4.7).
- Fractional L and R interpolate the tables. Beyond their scales pt goes on along its end steps, and pr along its last step above 99 and, below 0, halving at each step and between the steps in its logarithm, $`\text{pr}(R) = 2^R`$, as the LFO's speed does (§6.1), so that no speed falls to 0 or below (§0.5).

Previous: [4. Operator envelope](04-envelope.md) · Next: [6. LFO](06-lfo.md)

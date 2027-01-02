<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 1. Overview of a voice

A voice holds six operators $`k = 1 \dots 6`$, the DX7's OP1…OP6 (the number of operators is a setting for user graphs, §8.4). Operator $`k`$ outputs

```math
y_k(t) = g_k(t)\,\sin(2\pi[\theta_k(t) + \mu_k(t)]),\qquad \theta_k(t) = \theta_k(t_0) + \int_{t_0}^{t} f_k(\tau)\,\mathrm{d}\tau,\qquad \mu_k(t) = \sum_{j \to k} c_{kj}(t)\,y_j(t)
```

- $`g_k`$ is the envelope gain (§3, §4).
- $`f_k`$ is the instantaneous frequency (§2).
- $`\mu_k`$ is the phase modulation, in turns, from the operators that modulate $`k`$ in the algorithm (§8), each edge with a factor $`c_{kj}`$, 1 in the DX7's voices (§8.4). Modulator amplitude $`1`$ deviates the phase by $`1`$ turn there. Full-scale gain is $`g = 2`$, so the full-scale index is 2 turns = $`4\pi`$ rad [MSFA `exp2.cc`, `fm_op_kernel.cc`] (VERIFICATION V1): the OPS turns the EGS's 12-bit level $`x`$, in 1/256 of an octave, into an amplitude of $`2^{x/256 - 2}`$ of its output's least step [SHIRRIFF-EXP, LEVIEN-HW], $`x`$ being $`T`$ within 16 steps where the EGS gives the top of its 12 bits for no attenuation (§3.3), and adds the modulation to the index of its sine table, $`2^{12}`$ steps a turn [SHIRRIFF-1, SHIRRIFF-SIN]. A modulator's amplitude in turns is then the gain $`g = 2^{T/256 - 14}`$ of §3.4, where the modulation's least step is the index's.
- Feedback, where the algorithm has it, is §9.
- The voice output is the sum of its carriers (§14).

Previous: [0. Conventions](00-conventions.md) · Next: [2. Pitch and frequency](02-pitch.md)

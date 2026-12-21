<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 8. Operators and algorithms (`keptone-model::graph`, `keptone-engine::graph`)

### 8.1 Algorithm data

The 32 algorithms are data: edges $`j \to k`$, the carrier set, and the feedback edges, each algorithm a graph of six operators like any other (§8.4). They are transcribed from the chart printed on the instruments' panels [DX7-PANEL] and checked against two independent encodings, [SHIRRIFF-ALG] and [MSFA]'s `FmCore::algorithms` (VERIFICATION V16). A test asserts that all three agree in one canonical form, each algorithm's edges, each of unit gain, its carriers and its feedback edges, into which `scripts/algorithm_sources.py` decodes MSFA's flags and the OPS's control bits that [SHIRRIFF-ALG] reads. Algorithms 4 and 6 have feedback loops that span several operators, closed by the edges from OP4 and from OP5 to OP6 [DX7-PANEL, SHIRRIFF-ALG, MSFA]. The rest have at most a self-loop. A feedback edge is in the graph at every FB, its κ 0 at FB 0 (§9.1), so that FB never changes an algorithm's components.

### 8.2 Evaluation order

1. Decompose the graph into strongly connected components (SCCs). An SCC is one operator without feedback, one operator with a self-loop, or a multi-operator loop.
2. Topologically order the SCCs.
3. In each sample, evaluate the SCCs in that order, because phase modulation uses the *same-instant* output of the modulator.
4. Solve each SCC that contains feedback by §9. Every output that leaves its SCC, to another operator or to the output, is averaged by §10's kernel, a feedback stage's as §10.8 says, or taken as a point sample where `adaa.order = 0`, or for a modulator where `adaa.modulators` is false.
5. An operator's $`\mu_k`$ adds its modulators' outputs in the order of their operators' numbers, OP1 first, and a voice adds its carriers in that order (§14), so that each sum's order is fixed (§0.2).

### 8.3 Per-voice algorithm

The OPS can run a different algorithm in each voice; the DX7 does not use this [SHIRRIFF-REG]. A voice plays its part's compiled patch (DESIGN §6.2), and a patch that changes while it sounds (§0.3) acts on it from the change's instant: its phases and its envelopes go on, re-anchored as §4.7 says, and an operator whose strongly connected component the change alters, as a new algorithm does (a feedback to or from 0 does not, its edge staying, §8.1), starts its feedback state anew there, as a new voice's starts (§9.6). The graph, which operators modulate which and the instants at which §10.5 evaluates them, changes at the output's instant: the output at a sample whose instant lies at or after the change's takes the new graph, while every other law of the new patch reaches each operator at its own instant (§10.5). `graph.algorithm_scope = patch | voice`, default `patch`. With `voice`, a sounding voice keeps the graph that it started with, its algorithm and its feedback edges with their gains $`\kappa`$, which come with a graph (§8.4), and takes the rest of the new patch; a note that takes a sounding voice gives it the part's graph then, the feedback state of each operator whose component that alters starting anew as above.

### 8.4 User graphs

Any directed graph over $`N`$ operators (`graph.operators`, default 6) is accepted: an edge joins any operator to any other, in either direction, or to itself, loops of any length and in any number are allowed, and each edge is a modulation or a feedback edge, as in §8.1. The rules above apply unchanged. A graph comes with its own feedback gains and carrier set (DESIGN §11.2).

### 8.5 Operator switches

An operator switched off (parameter 155 [DX7-MANUAL]) gives nothing, as a carrier or as a modulator, while its envelope and its phase go on, so that switched on again it goes on from where they are; a voice's end does not wait for a carrier switched off (§13.3). A switch acts at once: the operator's gain is multiplied by a factor that moves linearly between 0 and 1 over `param.level_glide_s` (§4.7), so that switching does not click. The DX7's firmware gives a switched-off operator the attenuation 0xFF at its voice's key-on [AJXS-ROM `VOICE_ADD_LOAD_OPERATOR_DATA_TO_EGS`], so that a switch reaches a sounding note at its next key-on; Keptone's reaches it at once.

Previous: [7. Controllers and amplitude modulation](07-controllers.md) · Next: [9. Feedback](09-feedback.md)

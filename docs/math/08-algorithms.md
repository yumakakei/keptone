<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 8. Operators and algorithms (`keptone-model::graph`, `keptone-engine::graph`)

### 8.1 Algorithm data

The 32 algorithms are data: edges $`j \to k`$, the carrier set, and the feedback edges, each algorithm a graph of six operators like any other (§8.4). They are transcribed from the chart printed on the instruments' panels [DX7-PANEL] and checked against two independent encodings, [SHIRRIFF-ALG] and [MSFA]'s `FmCore::algorithms` (VERIFICATION V16). A test asserts that all three agree in one canonical form, each algorithm's edges, its carriers and its feedback edges, into which `scripts/algorithm_sources.py` decodes MSFA's flags and the OPS's control bits that [SHIRRIFF-ALG] reads. Algorithms 4 and 6 have feedback loops that span several operators, closed by the edges from OP4 and from OP5 to OP6 [DX7-PANEL, SHIRRIFF-ALG, MSFA]. The rest have at most a self-loop. A feedback edge is in the graph at every FB, its κ 0 at FB 0 (§9.1), so that FB never changes an algorithm's components. Beside the edges each algorithm has the places in which the chart draws its operators, a column and a row each, for the editor (UI.md §3.4).

### 8.2 Evaluation order

1. Decompose the graph into strongly connected components (SCCs). An SCC is one operator without feedback, one operator with a self-loop, or several operators on loops among them.
2. Topologically order the SCCs.
3. At each instant at which the signal is taken (§11.2), evaluate the SCCs in that order, because phase modulation uses the *same-instant* output of the modulator.
4. Solve each SCC that contains feedback by §9.
5. An operator's $`\mu_k`$ adds its modulators' outputs, each times its edge's factor (§8.4), in the order of their operators' numbers, OP1 first, and a voice adds its carriers in that order (§14), so that each sum's order is fixed (§0.2).

### 8.3 Per-voice algorithm

The OPS can run a different algorithm in each voice; the DX7 does not use this [SHIRRIFF-REG]. A voice plays its part's compiled patch (DESIGN §6.2), and a patch that changes while it sounds (§0.3) acts on it from the change's instant: its phases and its envelopes go on, re-anchored as §4.7 says, and an operator whose strongly connected component the change alters, as a new algorithm does (a feedback to or from 0 does not, its edge staying, §8.1), starts its feedback state anew there, as a new voice's starts (§9.5). The graph, which operators modulate which, changes at that instant as well. `graph.algorithm_scope = patch | voice`, default `patch`. With `voice`, a sounding voice keeps the graph that it started with, an algorithm's or a user's, its κ and its edges' factors, which come with a graph (§8.4), and takes the rest of the new patch; a note that takes a sounding voice gives it the part's graph then, the feedback state of each operator whose component that alters starting anew as above.

### 8.4 User graphs and the factors of the edges

Any directed graph over $`N`$ operators (`graph.operators`, default 6) is accepted whose loops each have a feedback edge: an edge joins any operator to any other, in either direction, or to itself, loops of any length and in any number are allowed, and each edge is a modulation or a feedback edge, as in §8.1. Round a loop of modulation edges alone nothing would lag where its gain passes 1 (§9.5), and no FB would take it below, so that such a graph is none; any one of the loop's edges as a feedback edge makes it one. The rules above apply unchanged, with §9.6 for operators on any loops. A graph comes with its own carrier set. A patch has one of a user's beside its voice's algorithm, and plays the one or the other (DESIGN §7.4).

**The operators of a patch** are the six of its voice and any number after them, of which there is no last: each that nobody has given anything is as the DX7's VOICE INIT has its second to sixth (§13.5), at the output level 0, by which nobody hears it. Of these the first $`N`$ are played. One after them is none, whatever the patch says of it: no edge goes to it or from it, and it is no carrier, in a user's graph as in an algorithm's, whose operators are the first six. The patch keeps what it says of them, so that they are there again with a larger $`N`$.

Each ordered pair of operators has a **factor** $`f_{kj}`$, a number of the patch, which the edge from operator $`j`$ to operator $`k`$ takes where the graph has one, one of the 32 algorithms' as any other. A unit of operator $`j`$'s output so adds $`c_{kj}`$ turns to operator $`k`$'s phase:

```math
c_{kj} = \begin{cases} f_{kj} & \text{along a modulation edge,} \\ \kappa\,f_{kj} & \text{along a feedback edge (§9.1).} \end{cases}
```

Every factor is 1 unless the patch has another, as in every voice of the DX7, whose edges have none. Its scale goes from −1 to 1 (§0.5). One below 0 inverts what its edge carries; one of 0 lets nothing through, and its edge stays in the graph as a feedback edge does at FB 0 (§8.1), so that no factor changes a component; and that of a pair that no edge joins does nothing. A new value reaches the notes that sound in a line (§0.8).

### 8.5 Operator switches

An operator switched off (parameter 155 [DX7-MANUAL]) gives nothing, as a carrier or as a modulator, while its envelope and its phase go on, so that switched on again it goes on from where they are; a voice's end does not wait for a carrier switched off (§13.3). A switch acts at once: the operator's gain is multiplied by a factor that moves linearly between 0 and 1 over `param.level_glide_s` (§4.7), so that switching does not click, and a note that starts on a silent voice has its operators on or off from its start. The DX7's firmware gives a switched-off operator the attenuation 0xFF at its voice's key-on [AJXS-ROM `VOICE_ADD_LOAD_OPERATOR_DATA_TO_EGS`], so that a switch reaches a sounding note at its next key-on; Keptone's reaches it at once.

Previous: [7. Controllers and amplitude modulation](07-controllers.md) · Next: [9. Feedback](09-feedback.md)

<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: GPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU General Public License, version 3 or any later version
(LICENSES/GPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 13. Voices (`keptone-engine::voice`)

### 13.1 Polyphony

`voice.count`, default 16, from 1 up to what memory allows. Voices are allocated at activation and never on the audio thread. Every part takes its voices from this one pool, into slots of its own (§13.2, §13.5).

### 13.2 Allocation and stealing

A part keeps `voice.count` slots of its own, in an order, and a note it takes goes into one of them; the pool of §13.1 only counts the voices that sound. A slot keeps what its last note leaves, its phases (§2.5), and a part's voices are summed in the order of its slots (§14). So, while the pool has a voice to spare, what a part plays depends on its own input alone.

A note goes to the part's first slot, after the one it gave last, whose voice has ended (§13.3), while the pool has a voice to spare. Otherwise it takes a voice as `voice.steal = dx7 | oldest | quietest | released-first` says, of the part's own first and of every part's after:

- `dx7`, the default: the first voice whose key is up, sounding or not, after the one last given, as the DX7 takes its voices; a voice held by the sustain pedal alone counts as one whose key is up, and where every key is held the note takes none [AJXS-ROM `VOICE_ADD_POLY`].
- `oldest`: the voice whose note started first, the input's order breaking a tie.
- `quietest`: the voice whose loudest carrier has the lowest level $`T`$ at the note's instant, with $`O`$ and without amplitude modulation (§4, §7.2), the oldest breaking a tie.
- `released-first`: of the voices whose key is up, the one released first; where every key is held, the oldest.

The parts that take a note (§13.5) are served in the order of their indices. A note is known by its part, its channel and its key before the note shift, or by its identifier where the host gives one, and its note-off goes to the voices that its note-on started. A voice taken while it sounds goes on from where it is: its envelopes from their levels (§4.5), its phases as §2.5 says, and its feedback from its state (§9.6, §9.7), as the DX7's EGS and OPS go on. A new voice, one whose last note has ended (§13.3) or that has had none, starts its envelopes from $`T(L_4)`$ (§4.5) and its feedback anew (§9.6, §9.7). A voice that a note takes from another part fades its carriers' gains linearly to 0 over `param.level_glide_s` from the note's instant, each at its own instant (§10.5), as a switch moves its operator's factor (§8.5), and then ends (§13.3), no longer counted by the pool from the note's instant and no longer its note's, so that no event of its part reaches it; the note starts as a new voice in a slot of its own part, as one does while the pool has a voice to spare, so that the voice's sound stops without a click and no part's states mix with another's. A key pressed again while its voice sounds is as `voice.retrigger = same-voice | new-voice` says: with `new-voice`, the default, the note takes a voice as above, and the voice already there, released if its key was still held, goes on to its end, as on the DX7 [AJXS-ROM `VOICE_ADD_POLY`]; with `same-voice`, the note restarts that voice.

### 13.3 End of a voice

A voice ends when no key or sustain holds it and every carrier of its graph has ended: switched off, its factor at 0 (§8.5), or in segment 3 or the hold after it, with its envelope's level, $`O`$ included and the amplitude modulation not (§4.7, §7.2), below $`T_{\text{end}}`$. Its end is reported to the host (CLAP note-end). It is tested at every engine sample, so that a voice ends at the same sample whatever the blocks (§0.3), and before the sample's events act, so that a voice whose end falls between two samples is free for the notes of the first sample after it: a note at an instant that several rates share finds the same voices free at each (§0.3, §13.2). The test takes the laws at the sample's own instant, not at the output's (§10.5): an end means that every carrier's gain is 0 from then on. The voice is then free for a note at once, at the same sample whatever $`s_{\mathrm{out}}`$, and is evaluated on until the output's instant reaches its end, so that its output ends where its carriers do; a note that takes it meanwhile reaches its operators at their own instants, after what they still give. A voice taken by another part (§13.2) ends once its fade has reached 0 at the output's instant, its output 0 from there.

### 13.4 Subnormals and stopping

No recursive state is allowed to decay into subnormals:

- A gain is 0 where its envelope's level lies below $`T_{\text{end}}`$ (§4.6), and at least $`10^{-10}`$ above it at the default, before amplitude modulation lowers it, on the scales by at most $`A_{\mathrm{max}}`$ steps, 8 octaves at the default (§7.2): on the scales and at the defaults, a gain is 0 or at least $`10^{-10}/256`$, except where a switch's ramp takes it down (§8.5).
- The feedback's states (§9.6, §9.7) are set to exact zero when their voice has been silent at their stage's own instant (§10.5) for $`\lceil\texttt{engine.idle\_s}\cdot f_{\mathrm{e}}\rceil`$ engine samples, and a part's filters' states (§10.7, §11.2) when the part has been silent at the output's instant for as many, `engine.idle_s` 0.5 s by default, each counted from the first sample at which it is silent there: a voice is silent where every operator's gain is 0 (§4.6, §8.5), and a part where each of its voices is silent or has ended.
- In addition, at every engine sample, after its output, each of these states whose magnitude is below $`2^{-500}`$ is set to zero, so that none keeps a subnormal from one sample to the next, however fast it decays; a decimator's stage that runs at a lower rate is flushed at each of its own samples. The rule is a function of the state alone, so block independence (§0.3) holds. The kernels of §10 keep the inputs of their last samples, not states that decay, and are not flushed.

A state of at least $`2^{-500}`$ in magnitude stays normal times any factor of at least $`2^{-522}`$. Where the phases lie at 0, as a key-on with OSC KEY SYNC sets them (§2.5) and a frequency of 0 keeps them, an operator's output is its gain times $`\sin\,2\pi\mu`$, near $`2\pi g\mu`$, so that a state reaches the outputs along a chain of modulators times about $`2\pi g\kappa`$ at the fed-back operator and $`2\pi g`$ at each below it: at least $`2^{-46}`$ and $`2^{-39}`$ for an FB of 1 or more and gains on the scales, which keep the outputs normal along the five links that six operators can make.

Every other value is computed as IEEE 754 gives it. An operation takes a subnormal operand only where a value that it is given is itself that small, or near enough to become so: a parameter just above its scale's 0, as an FB below $`2^{-1015}`$ gives κ (§9.1); a gain that a setting or a parameter takes there, as an `eg.end_db` below about −5800 dB or an amplitude modulation deeper than the scales give, by `am.max_steps` or by an AMS beyond its scale, can (§7.2); a switch's or a fade's factor near the end of a very long `param.level_glide_s` (§8.5, §13.2); a gain far below those of the scales on a chain whose phases lie at 0; or a small `output.gain` (§14). The operation's result is then IEEE 754's, at its cost in time, and no state keeps it from one sample to the next.

### 13.5 Parts

A part plays one patch on the notes it takes (DESIGN §6.4). There are `part.count` of them, default 2, the A and B of the DX1 and the DX7II, fixed at activation. With the first part alone on, as it is by default, this document reads as it is written for the DX7.

- **The notes a part takes.** A note event goes to every part that takes it: the part receives the event's channel, or every channel; the key lies between the part's lowest key and its highest, both included; and the part's key filter, every key, the odd ones or the even ones [DX7II-MANUAL], lets it through. The part plays the key shifted by its note shift, −24 to +24, which adds to the patch's transpose (§2.1) [TX802-MANUAL]. A part that is off takes no note, as a tone generator of the TX802 switched off takes none [TX802-MANUAL]; the first part is on by default, and every other off. The DX7II's split is two parts on one channel whose ranges meet at the split point, and its dual two parts on every key.
- **Alternate groups.** The parts of an alternate group, adjacent and on one channel, take its notes in turn, each new note the next part's, within the range of the group's first part [TX802-MANUAL].
- **Voices.** Every part takes its voices from the one pool of §13.1, into slots of its own (§13.2). A part's note limit, where it has one (by default it has none), caps how many of them it holds; a note beyond it takes the voice of the part's own that §13.2 picks. A note that several parts take starts a voice in each. While the pool has voices to spare, a part plays the same whatever the other parts play: its voices, its LFO, its controllers and its random streams are its own (§6.3), and the events that reach it are those of its channels and its keys, its own new patches, and the master tune, which every part takes (§2.4).
- **Changes while it plays.** A part's new compiled patch (§0.3) carries its own parameters too: a change of its channel, its keys, its key filter, its note limit or whether it is on acts on the notes that come after it, the notes that it took before going on to their releases, and a change of its note shift acts at once, as one of the transpose does (§4.7).
- **What a part's voices share**: the LFO (§6.5), the portamento and the mono or poly state (§7.3), and the controllers (§7.1). Parts on one channel hear the same controller messages.
- **The function data and the supplement.** A supplement holds for its voice what the function data holds for the instrument: the poly or mono, the pitch bend, the portamento and the controllers [DX7II-MANUAL]. Where a part's patch has one, the part plays the supplement's, as the DX7II does; with `part.function_source = part`, it plays its own function data. `part.function_source = patch | part`, default `patch`. Until the supplement's laws are written (M9a, DESIGN §16), a part plays its own function data, whatever `part.function_source` says.
- **Output.** A part sums its voices as §14 sums them, scales the sum by its volume, 1 by default, and its pan, the centre by default, places it in the output (§14).
- **What a part starts with.** Its patch is the DX7's VOICE INIT, the voice its firmware 1.8 sets up for one to be made [AJXS-ROM]: every operator's envelope at rates 99, 99, 99, 99 and levels 99, 99, 99, 0, its break point, depths, curves, rate scaling, sensitivities and fine frequency 0, its detune 7, which is none, its coarse frequency 1 in the ratio mode, and its output level 0 but OP1's, 99; the pitch envelope at rates 99 and levels 50; algorithm 1, no feedback, and the oscillators' key sync on; the LFO at speed 35, with no delay and no depths, a triangle, its key sync on; a pitch sensitivity of 3, and the transpose at 24, which is none; the name INIT VOICE; and no supplement and no fractional scaling. Its function data is Keptone's own, the DX7 having none but what its battery keeps, which its firmware checks at power-up and does not set [AJXS-ROM]: poly, a pitch bend of 2 semitones without steps, the portamento retaining with no time and no glissando, and the modulation wheel at its range of 99 to the pitch, no other controller assigned. It receives every channel, takes every key without a filter, a note shift or a note limit, and alternates with none.
- The rest of a part's laws, its detune, volume and pan, its alternate group, EG forced damp, and what a supplement, unison and micro tunings do, are written here as Keptone's own, with the milestones that give them sound (DESIGN §16). Until then a part plays its patch as a DX7 voice, at a volume of 1 and at the centre, and alternates with none.

Previous: [12. Elementary functions](12-functions.md) · Next: [14. Output](14-output.md)

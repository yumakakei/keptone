<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 13. Voices (`keptone-engine::voice`)

### 13.1 Polyphony

`voice.count`, default 16, from 1 up to what memory allows. Voices are allocated at activation and never on the audio thread. Every part takes its voices from this one pool, into slots of its own (§13.2, §13.5).

### 13.2 Allocation and stealing

A part keeps `voice.count` slots of its own, in an order, and as many more behind them, and a note it takes goes into one of them; the pool of §13.1 only counts the voices that sound, and not one that fades out (below, §13.3) in its slot. A slot keeps what its last note leaves, its phases (§2.5), and a part's voices are summed in the order of its slots (§14). So, while the pool has a voice to spare, what a part plays depends on its own input alone.

A note goes to the first of the `voice.count` slots, after the one of them given last, whose voice has ended (§13.3), or, where voices fade out in so many that there is none, to the first such behind them, while the pool has a voice to spare. Otherwise it takes a voice as `voice.steal = dx7 | oldest | quietest | released-first` says, of the part's own first and of every part's after:

- `dx7`, the default: the first voice whose key is up, sounding or not, after the one last given, as the DX7 takes its voices; a voice held by the sustain pedal alone counts as one whose key is up, and where every key is held the note takes none [AJXS-ROM `VOICE_ADD_POLY`].
- `oldest`: the voice whose note started first, the input's order breaking a tie.
- `quietest`: the voice whose loudest carrier has the lowest level $`T`$ at the note's instant, with $`O`$ and without amplitude modulation (§4, §7.2), the oldest breaking a tie.
- `released-first`: of the voices whose key is up, the one released first; where every key is held, the oldest.

The parts that take a note (§13.5) are served in the order of their indices. A note is known by its channel, its key before the note shift and, where the host gives one, its identifier. An event addressed to notes, a release, a choke (§13.3) or what changes a note while it sounds, names a channel, a key, an identifier, several of these or none, and reaches the voices of every note that has all those it names: a release that names a channel and a key alone, as MIDI's does, reaches every note of that key. An event may name the notes alone whose keys are down, as what moves a note of an MPE zone does, which ends for the note as its key comes up, though the pedal holds it or its release sounds. A voice taken while it sounds goes on from where it is: its envelopes from their levels (§4.5), its phases as §2.5 says, and its feedback from its state (§9.5, §9.6), as the DX7's EGS and OPS go on. A new voice, one whose last note has ended (§13.3) or that has had none, starts its envelopes from $`T(L_4)`$ (§4.5) and its feedback anew (§9.5, §9.6). A voice that a note takes from another part fades linearly to 0 over `param.level_glide_s` from the note's instant, as a switch moves its operator's factor (§8.5), and then ends (§13.3), no longer counted by the pool from the note's instant and no longer its note's, so that no event of its part reaches it; the note starts as a new voice in a slot of its own part, as one does while the pool has a voice to spare, so that the voice's sound stops without a click and no part's states mix with another's. Two notes of one channel and one key are one key pressed again, unless each has an identifier and the two differ: a host that layers a note sends it several times, each time with an identifier of its own, and each has a voice of its own. A key pressed again while its voice sounds is as `voice.retrigger = same-voice | new-voice` says: with `new-voice`, the default, the note takes a voice as above, and the voice already there, released if its key was still held, goes on to its end, as on the DX7 [AJXS-ROM `VOICE_ADD_POLY`]; with `same-voice`, the note restarts that voice.

### 13.3 End of a voice

A voice ends when no key or sustain holds it and every carrier of its graph has ended: switched off, its factor at 0 (§8.5), or in segment 3 or the hold after it, with its envelope's level, $`O`$ included and the amplitude modulation not (§4.7, §7.2), at or below $`T_{\text{end}} = 256(14 - 16/\log_{10}\,2) \approx -10\,022.6`$, a gain of −320 dB. What the voice would still give from there on, less and less, is $`10^{-16}`$ of a carrier at $`g = 1`$ at the most, below what binary64 resolves of an output of that size. It ends at the instant at which that comes to be so, which its laws give as they give every other (§11.3), whatever the blocks (§0.3), and from that instant on it is free for a note, one at the same instant included. A voice taken by another part (§13.2) ends where its fade reaches 0.

A note ends once each voice that it started, one in each part that took it, has ended or plays another note, and no mono part holds its key (§7.3); one that no part takes ends where it starts. Its end is reported to the host with the channel, the key and the identifier that the note came with, once the engine has taken its voices there (§11.1): at the last sample of the quantum in which it ends, or at that of an event which finds it ended before that. So a host that modulates each note by itself keeps the note's modulation until then.

A choke stops a note at once: each of its voices fades out and ends as one that another part takes does (§13.2), and a mono part lets its key go, playing the next of the keys that it holds, where there is one, as after a release (§7.3).

### 13.4 Subnormals and rest

What a voice keeps from one instant to the next are its phases, its envelopes' levels and what its loops feed back late (§9.5). None of it decays into subnormals: a voice's released carriers fall no further than −320 dB before it ends (§13.3), and with it what its loops keep. An operator whose gain lies below $`2^{-1000}`$, as one that a silent level or a depth beyond its scale takes there can, gives 0.

Once every voice of every part has ended, and the last of what they gave has gone through the output's kernel, no state moves but the count of the samples: the LFO's phase, its draws and the phases that an ended note leaves are closed forms of the instant (§0.3, §2.5, §6). The engine passes over such a stretch at once, up to the next event, and gives zeros, as computing each of its samples would.

Every other value is computed as IEEE 754 gives it. An operation takes a subnormal operand only where a value that it is given is itself that small, or near enough to become so: a parameter just above its scale's 0, as an FB below $`2^{-1015}`$ gives κ (§9.1); or a small `output.gain` (§14). The operation's result is then IEEE 754's, at its cost in time, and no state keeps it from one stretch to the next.

### 13.5 Parts

A part plays one patch on the notes it takes (DESIGN §6.4). There are `part.count` of them, default 2, the A and B of the DX1 and the DX7II, fixed at activation. With the first part alone on, as it is by default, this document reads as it is written for the DX7.

- **The notes a part takes.** A note event goes to every part that takes it: the part receives the event's channel, or every channel; the key, or the whole key nearest to the one that a note's own pitch gives it (§2.1), at most 127, lies between the part's lowest key and its highest, both included; and the part's key filter, every key, the odd ones or the even ones [DX7II-MANUAL], lets it through. The part plays the key shifted by its note shift, −24 to +24, which adds to the patch's transpose (§2.1) [TX802-MANUAL]. A part that is off takes no note, as a tone generator of the TX802 switched off takes none [TX802-MANUAL]; the first part is on by default, and every other off. The DX7II's split is two parts on one channel whose ranges meet at the split point, and its dual two parts on every key.
- **Alternate groups.** A part that alternates belongs to the alternate group of the part before it, as a tone generator of the TX802 joins the one at its left. The parts of a group, on one channel, take its notes in turn, each new note the next part's, within the range of the group's first part [TX802-MANUAL] [TX802-DUMPS].
- **Voices.** Every part takes its voices from the one pool of §13.1, into slots of its own (§13.2). A part's note limit, where it has one (by default it has none), caps how many of them it holds; a note beyond it takes the voice of the part's own that §13.2 picks. A note that several parts take starts a voice in each. While the pool has voices to spare, a part plays the same whatever the other parts play: its voices, its LFO, its controllers and its random streams are its own (§6.3), and the events that reach it are those of its channels and its keys, its own new patches, and the master tune, which every part takes (§2.4).
- **Changes while it plays.** A part's new compiled patch (§0.3) carries its own parameters too: a change of its channel, its keys, its key filter, its note limit or whether it is on acts on the notes that come after it, the notes that it took before going on to their releases, and a change of its note shift moves their keys as one of the transpose does (§0.8).
- **What a part's voices share**: the LFO (§6.5), the portamento and the mono or poly state (§7.3), and the controllers (§7.1). Parts on one channel hear the same controller messages; a host moves the controllers of each part by itself as well, as the part's parameters (DESIGN §7.4).
- **The function data and the supplement.** A supplement holds for its voice what the function data holds for the instrument: the poly or mono, the pitch bend, the portamento and the controllers [DX7II-MANUAL]. Where a part's patch has one, the part plays the supplement's, as the DX7II does; with `part.function_source = part`, it plays its own function data. `part.function_source = patch | part`, default `patch`. Until the supplement's laws are written (M9a, DESIGN §16), a part plays its own function data, whatever `part.function_source` says.
- **Output.** A part sums its voices as §14 sums them, scales the sum by its volume, 1 by default, and its pan, the centre by default, places it in the output (§14).
- **What a part starts with.** Its patch is the DX7's VOICE INIT, the voice its firmware 1.8 sets up for one to be made [AJXS-ROM]: every operator's envelope at rates 99, 99, 99, 99 and levels 99, 99, 99, 0, its break point, depths, curves, rate scaling, sensitivities and fine frequency 0, its detune 7, which is none, its coarse frequency 1 in the ratio mode, and its output level 0 but OP1's, 99; the pitch envelope at rates 99 and levels 50; algorithm 1, no feedback, and the oscillators' key sync on; the LFO at speed 35, with no delay and no depths, a triangle, its key sync on; a pitch sensitivity of 3, and the transpose at 24, which is none; the name INIT VOICE; and no supplement and no fractional scaling. Its function data is Keptone's own, the DX7 having none but what its battery keeps, which its firmware checks at power-up and does not set [AJXS-ROM]: poly, a pitch bend of 2 semitones without steps, the portamento retaining with no time and no glissando, and the modulation wheel at its range of 99 to the pitch, no other controller assigned. It receives every channel, takes every key without a filter, a note shift or a note limit, and alternates with none.
- The rest of a part's laws, its detune, volume and pan, its alternate group, EG forced damp, and what a supplement, unison and micro tunings do, are written here as Keptone's own, with the milestones that give them sound (DESIGN §16). Until then a part plays its patch as a DX7 voice, at a volume of 1 and at the centre, and alternates with none.

Previous: [12. Elementary functions](12-functions.md) · Next: [14. Output](14-output.md)

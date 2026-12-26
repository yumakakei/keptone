<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 7. Controllers and amplitude modulation (`keptone-engine::control`)

### 7.1 Controller routing

Function parameters 70–77 set range and assign for four controllers: mod wheel, foot, breath, aftertouch. The assign bits route to pitch, amplitude and EG bias [DEXED-SYSEX, DX7-MANUAL]. A controller at position $`x`$, from 0 at rest to 1 at its far end, contributes the depth $`x\cdot r`$, its range scaled as the LFO's depths are, $`r = \lfloor 165\,\text{RANGE}/64\rfloor/256`$ [AJXS-ROM `MOD_CALCULATE_SOURCE_SCALED_INPUT`, `PATCH_ACTIVATE_SCALE_VALUE`]. The depths of the controllers assigned to a destination add, the sum saturating at 255/256 [AJXS-ROM `MOD_PITCH_SUM_MOD_SOURCE`, `MOD_AMP_SUM_MOD_SOURCE`]: $`d_{\text{ctrl}}`$ of the pitch (§2.4) and of the amplitude (§7.2), to which the LFO's depth is then added. The EG bias is $`b = \mathrm{max}(0,\ \mathrm{min}(255/256,\ \sum_c r_c) - \sum_c x_c r_c)`$ over the controllers assigned to it: a bias controller at rest attenuates by its whole range and at its far end not at all [AJXS-ROM `MOD_PROCESS_INPUT_SOURCES`]. The saturations and the bias's least, 0, are limits of the instrument (§0.7), which a range beyond its scale passes.

**Positions.** A part has one position of each controller, which the messages of its channel move, and which a host moves as the part's own parameter (DESIGN §7.4). Each of its notes has one of its own beside it, 0 until something addressed to the note moves it (DESIGN §7.3). A controller acts on a note at the sum of the two, at most 1, the controller's far end, so that a touch on one key does to its note what the part's controller does to all of them, by the ranges and the assignments of the part's function data.

**How a position moves.** An event that gives a position a new value moves it there in a straight line from where it is, over `control.glide_s` from the event's instant, or along a host's line, beside which what is left of its way before goes on (§0.8). One that gives it the value toward which it goes already leaves it on its way. The bend's position (§2.4), the part's volume and its expression (§14), a note's per-note pitch (§2.1), a note's volume (§14) and the numbers of the part's parameters (§0.8) move in the same way. At 0 each takes its new value at once, as the DX7 does. MIDI 1.0 divides a controller's way into 127 steps, so that a movement of it reaches the note as steps of its level, its pitch or its timbre, which put partials beside the note's at multiples of the rate at which they come: zipper noise, which §16.2 measures. Where the events of a steady movement come no further apart than `control.glide_s`, the position follows the movement in one line, that time behind it, without steps.

The setting is 10 ms by default, which that measure and what a line costs a quick movement choose between them. The 127 steps of a movement from end to end within 1.27 s come no more than 10 ms apart, and the note goes with it without them; where they come 16 ms apart, they leave 5 to 9 dB less of it than steps taken at once, at −57 dB in place of −48 dB of a carrier's level and at −64 dB in place of −59 dB of the bend. A longer line would take the steps from slower movements, and more from quick ones: a movement given in fine steps passes through the lines as through a first-order lag of `control.glide_s`, so that a vibrato of 6 Hz made by hand keeps all but 0.6 dB of its depth and comes 9.6 ms late, where 20 ms would take 2.0 dB of it.

While positions move, $`d_{\text{ctrl}}`$ and $`b`$ move in straight lines between the instants at which a line begins or ends, a sum of positions reaches 1 or a sum of depths its limit, and so does the pitch that the bend gives, but for a STEP other than 0, whose staircase the bend's position climbs or descends on its line, step by step (§2.4). The output's integral is split at all of these instants (§11.3).

### 7.2 Amplitude modulation and EG bias

The DX7's firmware gives the EGS one value for the amplitude modulation and the EG bias together [AJXS-ROM `MOD_AMP_LOAD_TO_EGS`]. The depths of the LFO and of the controllers, $`a = \mathrm{min}(255/256,\ d_{\text{AMD}}w + d_{\text{ctrl}})`$ (§6.4, §7.1), are kept within the room that the bias $`b`$ of §7.1 leaves and scaled by the LFO's wave, and the bias is added, so that the operator keeps the part of its amplitude

```math
r(t) = 1 - b - \mathrm{min}(a,\ 255/256 - b)\cdot \frac{1 - \ell(t)}{2}
```

never less than 1/256 on the scales. The firmware gives the EGS $`r`$ as its logarithm, $`-32\log_2\,r`$ in units of 1/32 of an octave, through a table of its ROM; Keptone takes the logarithm itself (§0.4). The operator's level is lowered by

```math
\Delta T_{\text{AM}}(t) = \frac{A_{\mathrm{max}}}{8}\cdot \alpha_{\text{AMS}}\cdot \log_2\frac{1}{r(t)}
```

so that, with $`A_{\mathrm{max}}`$ at its default and $`\alpha_{\text{AMS}}`$ at 1, the operator keeps the amplitude $`r`$, the tremolo and the bias linear in amplitude; the deepest on the scales, $`r = 1/256`$, lowers the level by $`A_{\mathrm{max}}\alpha_{\text{AMS}}`$ steps. On the scales, with $`A_{\mathrm{max}}`$ above 0, for AMS above 0 they only attenuate, and an operator whose AMS is 0 takes neither. They lower the operator's level and not its envelope: they move neither the envelope's timing (§4.6) nor a voice's end (§13.3).

The saturation of $`a`$ and its room are limits of the instrument (§0.7), the room's bound being the second evaluation's $`255/256 - b`$. A depth or a range beyond its scale passes them, and can take $`r`$ to 0 and below, where the operator keeps none of its amplitude: there $`\Delta T_{\text{AM}}`$ takes the value it tends to as $`r`$ falls to 0, so that the operator is silent where $`A_{\mathrm{max}}\alpha_{\text{AMS}}`$ lies above 0, at the largest gain (§3.4) where it lies below 0, and keeps its level where it is 0.

- $`d_{\text{AMD}} = \lfloor 165\,\text{AMD}/64\rfloor/256`$ [AJXS-ROM `PATCH_ACTIVATE_SCALE_VALUE`].
- $`\alpha_{\text{AMS}} = (0, 66, 109, 255)/255`$ [MSFA `ampmodsenstab`; verify]: the firmware writes the AMS to the EGS beside the rate scaling's sensitivity [AJXS-ROM `PATCH_ACTIVATE_OPERATOR_KBD_SCALING_RATE`], and the EGS scales the value by it. Between the steps $`\alpha`$ is interpolated (§0.6), and beyond them it goes on along its end steps (§0.5), so that below 0 the modulation and the bias raise the level instead.
- $`A_{\mathrm{max}}`$ = `am.max_steps`, provisional default 2048, the firmware's 8 octaves taken whole at AMS 3 [verify] (VERIFICATION V14), with a test that fails once a verified value replaces it; below 0 it raises the level where it would lower it, as an AMS below 0 does.

### 7.3 Portamento and voice modes

The function parameters are mono or poly (64), the portamento mode (67), 0 for retain, which a mono part takes as fingered, and 1 for follow, full time in mono, the glissando (68) and the time (69) [DEXED-SYSEX]. The portamento's foot switch, MIDI's controller 65, is off until it is pressed, as on the DX7 with its pedal up [AJXS-ROM `MAIN_PORTA_SUS_PDL_STATE_UPDATE`].

**The glide.** At every second interrupt of its timer, as it moves the pitch envelope (§5), the DX7's firmware moves each voice's pitch toward its target by $`\text{pr}[99 - \text{TIME}]/4096`$ octave times $`1 + \lfloor 4d\rfloor`$, $`d`$ the distance left in octaves, and with glissando by three times that step without the factor [AJXS-ROM `PORTA_COMPUTE_RATE_VALUE`, `PORTA_PROCESS`]. Keptone moves it continuously, by the law that the bands of that factor step (§15):

```math
\frac{\mathrm{d}d}{\mathrm{d}t} = -\kappa\,(1 + 4d),\qquad \kappa = \text{pr}[99 - \text{TIME}]\,f_{\text{tick}}/8192\ \text{octaves per second}
```

so that $`d(t) = ((1 + 4d_0)\,\mathrm{e}^{-4\kappa t} - 1)/4`$: the glide slows toward its target and reaches it at $`t^{\ast} = \ln(1 + 4d_0)/(4\kappa)`$, computed as $`(\ln\,2/(4\kappa))\,\mathrm{log2p1}(4d_0)`$ (§12.4). Under `tuning.modulation = keys` it moves the note value by the same law, 12 keys to an octave (§2.1).

- With glissando, the glide runs in keys at the constant speed $`36\,\text{pr}[99 - \text{TIME}]\,f_{\text{tick}}/8192`$ keys per second, and the voice sounds the key that it has reached, its start moved by every whole key that the glide has passed, at that key's pitch in the tuning (§2.1), as the firmware steps its pitch a semitone each time the glide is a semitone past it [AJXS-ROM `PORTA_PROCESS`]. It runs so under either `tuning.modulation`. A key to which the tuning gives no pitch is passed over, the one before it sounding on.
- pr is §5's table [AJXS-ROM `TABLE_PITCH_EG_RATE`], between and beyond its steps as §5 takes it. TIME 0 makes no glide, as the firmware takes its fastest rate [AJXS-ROM `VOICE_ADD_POLY`]; between 0 and 1 the glide's time scale $`1/\kappa`$ falls linearly to 0, and at or below 0 there is no glide.
- While TIME goes to a new value (§0.8), a glide goes at the speed that it gives at each instant, $`\int\kappa\,\mathrm{d}t`$ in the place of $`\kappa t`$ in its law, and takes its target where TIME comes to 0 or below. A change of the glissando or of a target re-anchors it at the change's instant, from the pitch there (§0.3), and so does one of TIME at once. A glissando keeps its progress: its glide goes on from where it lies between keys, at the new speed or toward the new target, and the key heard steps a whole key toward that glide each time the glide lies a whole key from it, as the firmware moves its glissando's pitch a semitone toward its glide's [AJXS-ROM `PORTA_PROCESS`], and takes the target when the glide reaches it; so a re-anchored glissando keeps what it has made, as a re-anchored segment keeps its wait (§4.7). A glissando turned on during a glide starts its glide and its key at the pitch there, and one turned off leaves its glide to start at the key heard. A new tuning (§2.1) leaves a glissando its glide and the key that it has reached, which sounds from there on if the new tuning gives it a pitch; if not, the key that sounded goes on, at the pitch interpolated there, until the glissando reaches one that has a pitch. Under `tuning.modulation = pitch` that pitch belongs to a key, a real number, at which the tuning, interpolated between its keys, takes it: the one nearest to the target on the side from which the glide comes. There is one, as the tuning is continuous between its keys and is 12-TET's far enough on either side. Under `keys` the glide itself has come to a key. The foot switch acts at the key events below alone: a glide that has begun goes on.

**Poly.** A key-on glides where the foot switch is on and TIME is not 0 [AJXS-ROM `VOICE_ADD_POLY`]:

- With retain, the new note glides from the pitch of the part's previous key-on, and the voices that the sustain pedal holds keep their pitches.
- With follow, every voice of the part whose key is up, whether the pedal holds it, it releases or it is silent, glides to the new note's pitch, and the new note glides from where its voice's glide has left it.
- Without a glide, the new note starts at its own pitch. A part that has had no key-on, and a voice that has had no note, have no pitch to glide from, and the note starts at its own pitch then too. A change of the transpose or of the note shift (§4.7) moves the pitch of each voice that sounds and leaves where they were the pitches from which glides start, the part's previous key-on's and a voice's whose note has ended, as the firmware keeps their frequencies [AJXS-ROM `VOICE_ADD_POLY`].

**Mono.** A mono part plays in one voice, in its first slot (§13.2), or, from a key on that comes while the voice there fades out, taken by another part or choked (§13.2, §13.3), in the next slot that is free; and it holds every key it is given, of every channel, where the DX7 holds 16 [AJXS-ROM `VOICE_ADD_MONO`], a key pressed again while it is held being held once, as the last pressed, and sounding on as the new note where it is the one that sounds:

- A key pressed with none held sounds, and starts the voice's envelopes (§4.5, §5, §6.5). A second key sounds and sets the legato's direction, up where it lies at or above the first and down where it lies below, and a further key sounds where it lies at or above the sounding one while the direction is up, and below it while it is down [AJXS-ROM `VOICE_ADD_MONO_MULTIPLE_VOICES`]. When a key is released and others are held, the highest of them sounds where the direction is up and the lowest where it is down; of equal keys, which come from different channels or from notes with pitches of their own, the last pressed where it is up and the first pressed where it is down, as the firmware's searches go through its keys, the one found replaced by a key at or above it, or below it [AJXS-ROM `VOICE_REMOVE_MONO_FIND_HIGHEST_KEY`, `VOICE_REMOVE_MONO_FIND_LOWEST_KEY`]. The last key's release, or the sustain pedal's after it, releases the voice [AJXS-ROM `VOICE_ADD_MONO`, `VOICE_REMOVE`].
- A key whose note has a pitch of its own lies where the tuning has that pitch as the event comes (§2.1): one that moves while it is held and silent sounds nothing until the next event, which then finds it where it has come to.
- A change of the sounding key while keys are held sends no key event: the envelopes go on (§4.5).
- With fingered, such a change glides, whatever the foot switch, and a key pressed with none held does not; with full time, every change glides, the first key's from the voice's last pitch, while the foot switch is on [AJXS-ROM `VOICE_ADD_MONO`, `VOICE_REMOVE`].
- A change between poly and mono while the part plays releases its voices, as their keys' releases would, the sustain pedal holding those that it holds, and the part forgets the keys that it holds and the legato's direction: a key sounds in the new mode once it is pressed again. The DX7's firmware stops every voice at once at such a change [AJXS-ROM `MIDI_RX_CC_126_MODE_MONO`, `VOICE_RESET`], which would click.

### 7.4 Performances of the DX1 and the TX7

A performance of the DX1 or the TX7 gives each side, A and B, the function data of §7.1 and §7.3, but with each controller's sensitivity $`s`$ from 0 to 15 where the DX7's range $`r`$ runs from 0 to 99 [TX7-MANUAL] (DESIGN §11.2). The range is in proportion:

```math
r = \frac{99s}{15}
```

so that 15 gives 99 and the steps between give values between the range's steps, where the DX7's firmware takes $`\lfloor 53s/8\rfloor`$, up to 0.8 below it [AJXS-ROM]. A range written as a sensitivity is $`15r/99`$, which a dump rounds to the nearest step, so that a range that a step gave comes back to it.

Previous: [6. LFO](06-lfo.md) · Next: [8. Operators and algorithms](08-algorithms.md)

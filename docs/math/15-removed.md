<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 15. What is removed, and what is kept

**Removed** (sources: DX7-SERVICE, AJXS-ANALYSIS, LEVIEN-HW, SHIRRIFF-*):

- The 12-bit DAC with its ×1/2/4/8 exponent scaling, the sample-and-hold, the 16 kHz output filter, and the 16-voice time multiplexing.
- The log-sine and exponential ROM quantisation.
- The 12-bit EG and its clocked increment patterns.
- The Q10 log frequency and its 1/4096 linear steps within an octave.
- The finite phase accumulator.
- The residual output that some algorithms (16–18) never let fall to zero [PLOGUE-OPS7 discussion].
- The 49 096 Hz sampling and its aliasing.
- The key after transposition held in a byte: the firmware clamps a key above 127 to 127, and a key below 0, which wraps around, to 127 as well [AJXS-ROM `VOICE_ADD`].
- The steps of the parameters, between which every law moves continuously (§0.6).
- The 8 bits in which the firmware combines the amplitude modulation and the EG bias, and the steps of the table of its ROM that takes their logarithm [AJXS-ROM `MOD_AMP_LOAD_TO_EGS`].
- The 8 bits in which the firmware multiplies the LFO's depth, its wave and its sensitivity, with their floors and a wave from −128 to 127 [AJXS-ROM `MOD_PITCH_LOAD_TO_EGS`].
- The LFO's steps at the firmware's 372 Hz, its 16-bit phase and 8-bit wave with the 64 steps of its sine's quarter, the 8-bit linear congruential generator of its sample and hold, and the 8-bit fade of its delay, which stops at 255/256 [AJXS-ROM `LFO_GET_AMPLITUDE`].
- The pitch envelope's steps at the firmware's 186 Hz, and the runs of it and of the portamento that the firmware skips while MIDI data wait to be read [AJXS-ROM `HANDLER_OCF`].
- The portamento's steps at 186 Hz, which take half of the voices at each interrupt, its speed in bands of a quarter octave of its distance, rounded one way for a glide up and another for one down, and the mono part's 16 keys [AJXS-ROM `PORTA_PROCESS`, `VOICE_ADD_MONO`].
- The DX7's 32 levels of velocity [VDX7 FAQ; AJXS-ROM `MIDI_PROCESS_RECEIVED_DATA`].
- The irregularities of the scaling's tables: key 0 in key 1's group, by the key code's floor; the linear curve's 178 at $`u = 22`$, where the laws of §3.2 give 176; and the curves' reading past their last step, $`u = 35`$, into the bytes after them, which break points 0 to 4 reach at keys above 123 and 92 to 99 at keys below 10 [AJXS-ROM `TABLE_MIDI_KEY_TO_LOG_F`, `TABLE_KBD_SCALING_CURVE_LIN`, `PATCH_ACTIVATE_OPERATOR_KBD_SCALING_LEVEL`].
- The attack's integer multiplier, which changes its speed in bands of 256 steps [LEVIEN-EG].
- The floor at which the DX7 holds an operator's level, 90 dB below full scale, until its voice is stolen, and the least offset, 224, that the firmware's largest attenuation gives, which lies beneath it: the level falls on below both, and the envelope keeps the floor's timing (§3.2, §4.6).
- The bend's 7 bits and the dead zone at its centre [AJXS-ROM `PITCH_BEND_PARSE`].
- The eight steps in which the firmware takes MIDI's volume, the three highest bits of controller 7, for the analog volume behind the converter [AJXS-ROM `MIDI_LOAD_VOLUME`].
- The operator switches' reaching a sounding note at its next key-on alone [AJXS-ROM `VOICE_ADD_LOAD_OPERATOR_DATA_TO_EGS`] (§8.5).
- The block-rate control and the 1024-point sine table of MSFA-based emulators.

**Kept** (they define patches): every law and table in §2–§9, the limits of the instrument on the scales (§0.7), the attack jump, the static segment delays, the envelope's timing at the floor, sustain after release with L4 > 0, the shared LFO, and the DX7's keyboard scaling, velocity and rate scaling curves. The attack jump, the static segments and the shared LFO each have a setting that lets the user step away from them.

Previous: [14. Output](14-output.md) · Next: [16. Tests and tolerances](16-tests.md)

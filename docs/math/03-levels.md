<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 3. Levels (`keptone-engine::level`)

### 3.1 The 0–99 to level-curve map

```math
s(L) = \begin{cases} [0, 5, 9, 13, 17, 20, 23, 25, 27, 29, 31, 33, 35, 37, 39, 41, 42, 43, 45, 46]_L & L \lt 20 \\ 28 + L & L \ge 20 \end{cases}
```

[MSFA `scaleoutlevel`, LEVIEN-EG], the firmware's values as well, whose table holds $`127 - s(L)`$ [AJXS-ROM `TABLE_LOG`]. Between integers, $`s`$ is interpolated linearly (§0.6), and an envelope's level, which takes $`\lfloor s/2\rfloor`$, is interpolated as a whole (§3.3).

### 3.2 Operator offset from output level, key scaling and velocity

```math
O = \mathrm{min}(4240,\ 32\,\mathrm{min}(127, \lambda) + V)\quad(\lambda \ge 1),\qquad \lambda = s(\text{OL}) \pm c
```

$`\lambda`$ is the operator's level before its velocity, its output level raised by the keyboard scaling's $`c`$ where a positive curve applies and lowered where a negative one does, 0 to 127 on the DX7 [AJXS-ROM `PATCH_ACTIVATE_OPERATOR_KBD_SCALING_LEVEL`]. The firmware gives the EGS the attenuation $`A = 2(127 - \lambda) + a_{\mathrm{V}}`$, in units of 16 steps, $`a_{\mathrm{V}}`$ being the velocity's part, and takes it from 4 to 255 [AJXS-ROM `VOICE_ADD_LOAD_OPERATOR_DATA_TO_EGS`]: $`O = 4304 - 16A`$, from 224 to 4240. The ceiling is the DX7's, by which a velocity raises a full level by 176 steps at most. At the other end, the attenuation 255, which an operator whose $`\lambda`$ is 0 reaches at any velocity and which the firmware gives one switched off, puts the operator below the envelope's floor $`T_{\mathrm{F}}`$ at every level (§3.3), where the DX7 holds it (§4.6): Keptone, which removes that floor from the level, takes $`O`$ on below 224 by the same law. It makes an operator silent where $`\lambda`$ is at or below 0, so that an output level of 0 is off where the scaling does not raise it and sounds where a positive curve does, and between $`\lambda = 0`$ and 1 interpolates the level in the gain (§3.4), from silence at 0 to the gain at 1: $`O = O_1 + 256\log_2\,\lambda`$, with $`O_1`$ the offset at $`\lambda = 1`$. The bounds of $`C`$, $`c`$, $`\lambda`$ and $`O`$ are limits of the instrument (§0.7): a depth above 99 takes $`c`$ past 127, an output level above 99 takes $`\lambda`$ past 127, and a velocity sensitivity above 7 takes a loud note's $`O`$ past 4240, while the bound of $`C`$, which only the key and the break point reach, holds wherever they lie. Then:

- **Keyboard level scaling** [AJXS-ROM `PATCH_ACTIVATE_OPERATOR_KBD_SCALING_LEVEL`, `VOICE_ADD_LOAD_OPERATOR_DATA_TO_EGS`] (VERIFICATION V5).
  - The firmware groups the keys by three on the DX7's key code, $`G(x) = \lfloor (x - 1)/3\rfloor`$ for the key $`x`$ [AJXS-ROM `TABLE_MIDI_KEY_TO_LOG_F`], groups fixed on the keyboard, and places the break point BP, 0 to 99, in the group of key BP + 20. The break point is a position on the keyboard, as the key is (§0.7). With $`k_{\mathrm{s}}`$ the key of the level's scaling (§2.6) and $`\xi = G(k_{\mathrm{s}}) + 1 - G(\text{BP} + 20)`$, the right curve applies at $`u = \xi`$ where $`\xi \ge 1`$, with the right depth, and the left at $`u = -\xi`$ where $`\xi \le 0`$, with the left depth: the group below the break point's takes no scaling, and the break point's own takes the right curve's first step. BP 39, C3, lies in the group of keys 58 to 60, so that keys 55 to 57 take none.
  - $`c = \mathrm{min}(127, \lfloor C(u)\cdot\lfloor 165D/64\rfloor/256\rfloor)`$ for the curve $`C`$ and the depth $`D`$ of the side, the depth scaled as the LFO's depths are (§2.4) [AJXS-ROM `PATCH_ACTIVATE_SCALE_VALUE`]; $`\lambda = s(\text{OL}) + c`$ with +LIN and +EXP, and $`s(\text{OL}) - c`$ with −LIN and −EXP.
  - The linear curve is $`C(u) = \mathrm{min}(255, 8u)`$, and the exponential $`C(u) = u`$ up to $`u = 9`$ and $`\mathrm{min}(255,\ 2.094\cdot 2^{u/4})`$ from $`u = 10`$ on: Keptone's laws for the firmware's two tables, which the linear gives exactly but at $`u = 22`$, where its table holds 178, and the exponential within 1.4 at every step [AJXS-ROM `TABLE_KBD_SCALING_CURVE_LIN`, `TABLE_KBD_SCALING_CURVE_EXP`]. MSFA's exponential table agrees with the firmware's up to $`u = 14`$ and lies below it at most steps above, by up to 65 at $`u = 28`$ [MSFA `ScaleCurve`]. The laws hold at every $`u \ge 0`$: past $`u = 35`$, where the firmware's tables end and it reads the bytes after them, they stay at 255 (§15).
  - Between integers, $`G`$ is interpolated linearly in its key, and the scaling $`\pm c`$ in $`\xi`$ and in the depth (§0.6), so that it is continuous in the key, the break point and the depth, and at whole ones is the DX7's. $`c`$ takes its bound at whole distances and depths, before it is interpolated, and $`\lambda`$ and $`O`$ take theirs on the values that the interpolations give. With a depth beyond its scale, $`c`$ is the scaling at the scale's nearer end, its bound taken, plus $`\lfloor C(u)\cdot\lfloor 165D/64\rfloor/256\rfloor`$ at the depth less its value at that end, interpolated in the depth (§0.7).
- **Velocity** [AJXS-ROM `MIDI_PROCESS_RECEIVED_DATA`, `PATCH_ACTIVATE_OPERATOR_KBD_VEL_SENS`, `VOICE_ADD_LOAD_OPERATOR_DATA_TO_EGS`] (VERIFICATION V6): $`V = 16(2\,\text{KVS} - \lfloor\text{KVS}\cdot B(v)/8\rfloor)`$, from the velocity's part of the attenuation, $`a_{\mathrm{V}} = 15 - 2\,\text{KVS} + \lfloor\text{KVS}\cdot B(v)/8\rfloor`$.
  - $`B(v)`$ is the firmware's velocity curve, which it composes from two tables of its ROM and takes in 32 levels, from 128 at the softest to 0 from $`v = 116`$ on [AJXS-ROM `TABLE_MIDI_VEL`, `TABLE_OP_VOLUME_VELOCITY_SCALE`]. Keptone's runs linearly between 128 at $`v = 0`$, 104 at 28, 60 at 56, 30 at 88 and 0 at 116, is 0 above, and below 0, which no source gives, goes on along its first step. At KVS 7, before rounding down, the level it gives lies within 1.3 dB of the firmware's at the middle of each of the firmware's 32 levels, and within 1.8 dB at every velocity.
  - So a velocity from 116 on raises the level by $`32\,\text{KVS}`$ steps, up to the ceiling, and the softest lowers it by up to 1568 at KVS 7, where MSFA's table lowered it by 3344 [MSFA `ScaleVelocity`]. At whole KVS and velocities $`V`$ rounds down as the firmware's does, and between them it is interpolated (§0.6).
  - Sources of $`v`$: MIDI's velocity 0–127, each of its 128 steps, where the DX7 takes 32 of them (§15); CLAP's real-valued velocity $`x`$, as $`v = 127x`$, and MIDI 2.0's 16-bit velocity $`w`$, as $`v = 127w/65535`$, values of $`v`$ between its steps (§0.6).

### 3.3 Total level of an EG level

```math
T(L) = E(L) + O - 4256,\qquad E(L) = 64\lfloor s(L)/2\rfloor
```

[MSFA `Env::advance`, LEVIEN-EG]. $`E`$ is the envelope's part of $`T`$, and $`\lfloor s/2\rfloor`$ the level that the firmware gives the EGS, as the attenuation $`63 - \lfloor s/2\rfloor`$, its table's $`127 - s`$ halved [AJXS-ROM `PATCH_ACTIVATE_OPERATOR_EG_LEVEL`]. At an integer L, $`E`$ is the DX7's, and between integers it is interpolated as a whole (§0.6), not through an interpolated $`s`$, whose floor would keep the steps. Full scale (L = OL = 99, no scaling or velocity) is $`T_{\text{full}} = 4032 + 4064 - 4256 = 3840`$. Velocity can push $`T`$ above $`T_{\text{full}}`$, by up to 176 steps with its sensitivity on its scale (§3.2). A level below 1 is interpolated in the gain, and one at or below 0 is silent (§4.6). The DX7 holds $`T`$ no lower than its floor $`T_{\mathrm{F}} = 16`$, 90 dB below full scale; Keptone keeps the floor's timing and removes it from the level (§4.6, §15).

### 3.4 Gain

```math
g = 2^{T/256 - 14}
```

[MSFA `exp2.cc`: `Exp2::lookup(level − 14·2²⁴)`; LEVIEN-HW: "linear gain is 2^(value/256)"]. At $`T_{\text{full}}`$, $`g = 2`$. Amplitude modulation and the EG bias (§7.2) subtract from $`T`$ before the exponential. A gain beyond binary64's largest finite number, from $`T = 256 \cdot 1038`$ on, is taken at that number, and each sum and product of the engine is held within binary64 as §0.5 says.

Previous: [2. Pitch and frequency](02-pitch.md) · Next: [4. Operator envelope](04-envelope.md)

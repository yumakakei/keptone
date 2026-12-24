<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 2. Pitch and frequency (`keptone-engine::pitch`)

### 2.1 Key to frequency

The note number after transposition is

```math
k' = k + \tau(\text{TRANSPOSE} - 24) + \tau(s)
```

where TRANSPOSE (0–48 on its scale; 24 means none) is the voice's, which the DX7's firmware adds to the key before it takes the key's pitch [AJXS-ROM `VOICE_ADD`, DEXED-SYSEX], $`s`$ is the note shift of the part that plays the note (§13.5), and $`\tau`$ takes a shift in keys or in the tuning's octaves (below). $`k'`$ is a real number and is never clamped (§15). Its pitch is

```math
p_{\text{key}}(k') = \text{tuning}(k')
```

By default `tuning` is 12-TET with A4 = `tuning.a4_hz` = 440 Hz: $`p = \log_2\,440 + (k' - 69)/12`$. A change of `tuning.a4_hz` while notes sound acts at once on every pitch that it gives, the phases going on (§2.5), as one of the master tune does (§2.4). Alternatives: a Scala `.scl` + `.kbm` pair [SCALA-SCL, SCALA-KBM], or MTS-ESP [MTS-ESP] (optional, off by default). Under Scala, a key from the keyboard mapping's first key to its last takes the pitch of the scale's degree $`g(k)`$ that the mapping gives it, measured from the reference key $`k_{\mathrm{r}}`$, which sounds at the mapping's frequency $`f_{\mathrm{r}}`$ [SCALA-SCL, SCALA-KBM]:

```math
\text{tuning}(k) = \log_2\,f_{\mathrm{r}} + P(g(k)) - P(g(k_{\mathrm{r}})),\qquad P(g) = \lfloor g/N\rfloor P_N + P_{g \bmod N},\qquad g(k) = e_{(k - c) \bmod m} + d\lfloor (k - c)/m\rfloor
```

with $`P_j`$ the scale's $`j`$-th pitch in octaves, $`P_0 = 0`$ and $`P_N`$ its last, its period, $`N`$ its count; $`m`$ the mapping's size, $`c`$ its middle key, $`e_j`$ its entries and $`d`$ its formal octave, a degree, $`N`$ where the mapping gives 0; and $`g(k) = k - c`$ for a linear mapping, of size 0. A key whose entry is unmapped has no pitch. A key outside the first and the last takes 12-TET's pitch, and a scale given without a mapping is mapped linearly on each of MIDI's 128 keys, degree 0 at key 60 and key 69 at `tuning.a4_hz`; a scale without a pitch, whose period is 0, sounds its 1/1 on every key that it is mapped on; a mapping given without a scale maps twelve equal steps of an octave. Under MTS-ESP a key takes the pitch that the master gives it, and beyond keys 0 and 127 the pitch goes on from theirs in 12-TET's semitones. Between two keys, as a bend or a glide under `tuning.modulation = keys` makes a note value, the pitch is interpolated linearly between those of the nearest keys on either side that have one.

The key whose pitch a note takes is the one after transposition, $`k'`$. Where $`k'`$ is a whole number and that key has no pitch, the note does not sound; where it lies between two keys, as a TRANSPOSE between its steps puts it, the note sounds at the pitch interpolated there. A note that sounds goes on wherever a change of the transpose, of the note shift or of the tuning takes its $`k'`$, at the interpolated pitch where its key has none. A new scale or a new mapping acts at once on every pitch, the phases going on (§2.5).

A note may come with a pitch $`p`$ of its own in the place of its key's, as MIDI 2.0 gives one (DESIGN §7.5). Its key then only names it, and $`k`$ is the key at which the tuning has that pitch, a real number: under 12-TET $`69 + 12(p - \log_2\,f_{\mathrm{A}})`$, with A4 at $`f_{\mathrm{A}}`$, `tuning.a4_hz`; and under Scala the key nearest to that one that has the pitch, between two keys too, on the side on which $`p`$ lies from the pitch there. Everything that goes by a note's key goes by this one, and the note sounds though its $`k'`$ be a key without a pitch. A pitch that comes while the note sounds moves its per-note pitch, by $`12(p - \text{tuning}(k))`$ semitones.

A tuning is a function from real note values to pitch. `tuning.modulation` says where the bend, the portamento and the per-note pitch (DESIGN §7.3) move a note, each a number $`k_{\text{bend}}`$, $`k_{\text{porta}}`$ and $`k_{\text{note}}`$ of semitones or keys. With `pitch`, the default, they are intervals added to its pitch, $`p_{\text{bend}}`$, $`p_{\text{porta}}`$ and $`p_{\text{note}}`$ of §2.4, each its number over 12 in octaves, so that a bend's range is in semitones under any tuning and a glide runs in pitch between two notes' pitches (§7.3), as the DX7 adds its bend apart from the key's pitch [AJXS-ROM]. With `keys` they are keys added to the note before the tuning, $`p_{\text{key}} = \text{tuning}(k' + k_{\text{bend}} + k_{\text{porta}} + k_{\text{note}})`$, and their intervals in §2.4 are 0, so that a bend's range is in the tuning's keys and a glide moves through the note values between two keys. Under 12-TET the two are the same.

A shift is in keys. With `tuning.transpose_octave = keys`, the default, $`\tau(\sigma) = \sigma`$, as on the DX7. With `period`, each whole octave of a shift, twelve keys, moves by the tuning's period instead, so that an octave of transposition spans the tuning's period, as it does under 12-TET:

```math
\tau(\sigma) = \sigma + (P - 12)\,\mathrm{trunc}(\sigma/12)
```

where trunc takes the integer part, toward 0, and $`P`$ is the period in keys: 12 under 12-TET; under Scala, the keyboard mapping's size, or the scale's count of pitches where the mapping is linear [SCALA-KBM]; and under MTS-ESP, the size of its master's keyboard mapping, or 12 where the master gives none [MTS-ESP]. $`\tau`$ splits the transpose and the note shift each into its own octaves and keys.

### 2.2 Operator frequency, ratio mode (OSC MODE = 0)

```math
f_k = r\cdot 2^{p_{\text{key}} + \delta + p_{\text{mod}}(t)},\qquad r = \rho(\text{COARSE})\cdot(1 + \text{FINE}/100)
```

- $`\rho(n) = n`$ for $`n \ge 1`$ and $`(1 + n)/2`$ below, so that $`\rho(0) = 1/2`$: the DX7's ratios at its steps, 0.5 and 1 to 31 [MSFA `coarsemul`, DX7-MANUAL], linear in the ratio between them, the ratio being what a coarse frequency means, and beyond them on either side; FINE scales the ratio linearly, as $`1 + \text{FINE}/100`$ does at its steps. A ratio at or below 0 makes the frequency 0 or negative, the operator's phase standing still or running backwards (§0.5). Where the pitch $`p_{\text{key}} + \delta + p_{\text{mod}}`$ exceeds 1023 octaves it is taken at 1023, where a sample's increment is a whole number of turns and the phase stands still, and a frequency below binary64's least is 0.
- The detune law [MSFA `osc_freq`; verify]: $`\delta = 0.0209\,\mathrm{e}^{-0.396p}p\cdot(\text{DETUNE} - 7)/7`$ octaves at the key's pitch without its modulation, $`p = \text{tuning}(k')`$, which MSFA takes once a note and which keeps §2.1's two modes alike under 12-TET; DETUNE 0–14, 7 the centre. The DX7's detune is a nearly constant offset in Hz at low pitches, not a constant number of cents; the law models that. It was measured at the pitches of 12-TET's keys 0 to 127 at A4 = 440 Hz, and holds as written at every other pitch (§0.5): above them it falls on toward 0, and below them it is largest at $`p = 1/0.396`$, about 5.8 Hz, is 0 at 1 Hz and turns the other way below 1 Hz, without bound, a δ beyond binary64's largest finite number taken at it with its sign.
- $`p_{\text{mod}}(t)`$ is §2.4.

### 2.3 Operator frequency, fixed mode (OSC MODE = 1)

```math
p_k = \log_2\,10\cdot(\varphi(\text{COARSE}) + \text{FINE}/100) + \delta_{\text{fixed}} + p_{\text{bend}}(t) + p_{\text{LFO}}(t) + p_{\text{note}}(t)
```

So 1, 10, 100 and 1000 Hz, each times $`10^{\text{FINE}/100}`$ [MSFA, DX7-MANUAL]. $`\varphi(C)`$ is $`C \bmod 4`$ at an integer C, the remainder of Euclid's division, and between two integers it is interpolated between their values (§0.6), so that from 3 to 4 it falls from 3 to 0. Where $`p_k`$ exceeds 1023 octaves it is taken at 1023, as in §2.2.

- $`\delta_{\text{fixed}}`$ [MSFA; verify]: under `osc.fixed_detune = msfa` $`13457 \cdot 2^{-24}(\text{DETUNE} - 7)`$ octaves for DETUNE > 7 and 0 below, under `symmetric` the same on both sides, and under `none` 0. The DX7 writes the detune as a sign and a magnitude [AJXS-ROM `PATCH_ACTIVATE_OPERATOR_DETUNE`], so the asymmetry is the EGS's if it is anyone's (VERIFICATION V3).
- A fixed operator follows the bend, the LFO and the per-note pitch, and neither the key, the portamento, the pitch envelope nor the master tune. The firmware gives the EGS the bend and the LFO in one register and the key, the portamento, the pitch envelope and the master tune in another [AJXS-ROM `MOD_PITCH_LOAD_TO_EGS`, `VOICE_ADD_LOAD_FREQ_TO_EGS`], so a fixed operator of the DX7 follows all of a register or none of it; which the EGS gives it is yet to be measured, and this rule is provisional (VERIFICATION V3), where MSFA has a fixed operator follow the bend and the master tune. Under `tuning.modulation = keys`, $`p_{\text{bend}} + p_{\text{note}}`$ there is the interval that the bend and the per-note pitch give the voice's key, $`\text{tuning}(k' + k_{\text{bend}} + k_{\text{note}}) - \text{tuning}(k')`$ (§2.1).

### 2.4 Pitch modulation (ratio-mode operators)

```math
p_{\text{mod}}(t) = P_{\text{EG}}(t) + p_{\text{LFO}}(t) + p_{\text{bend}}(t) + p_{\text{note}}(t) + p_{\text{tune}} + p_{\text{porta}}(t)
```

- $`P_{\text{EG}}`$: the pitch EG (§5).
- $`p_{\text{LFO}}(t) = \sigma_{\text{PMS}}\cdot D(t)\cdot \ell(t)`$, with the depth $`D = \mathrm{min}(255/256,\ d_{\text{PMD}}w + d_{\text{ctrl}})`$: the firmware adds the controllers' depth to the LFO's and saturates the sum [AJXS-ROM `MOD_PITCH_LOAD_TO_EGS`], where MSFA takes the larger of the two:
  - $`\ell \in [-1, 1]`$ is the LFO waveform and $`w \in [0, 1]`$ its delay fade (§6).
  - $`d_{\text{PMD}} = \lfloor 165\,\text{PMD}/64\rfloor/256`$ [AJXS-ROM `PATCH_ACTIVATE_SCALE_VALUE`].
  - $`\sigma_{\text{PMS}} = \text{pmstab}[\text{PMS}]/256`$ octaves with pmstab = (0, 10, 20, 33, 55, 92, 153, 255) [MSFA `pitchmodsenstab`, `Dx7Note::compute`], the firmware's values as well [AJXS-ROM].
  - $`d_{\text{ctrl}}`$ is the depth of the controllers assigned to the pitch (§7.1).
  - The saturation is a limit of the instrument (§0.7), which a depth or a range above 99 passes.
- $`p_{\text{bend}}`$: the bend, $`k_{\text{bend}}/12`$ octaves, and 0 under `tuning.modulation = keys` (§2.1). With STEP (66) at 0, the default, $`k_{\text{bend}} = x\cdot\text{RANGE}`$ semitones (function parameter 65, 0–12), $`x`$ the bend's position from −1 to 1: a value $`v`$ of $`m`$ bits gives $`(v - 2^{m-1})/2^{m-1}`$ below its centre and $`(v - 2^{m-1})/(2^{m-1} - 1)`$ above, so that both ends reach the range, where the DX7 reads 7 bits with a dead zone at the centre [AJXS-ROM `PITCH_BEND_PARSE`] (§15). With STEP $`s \gt 0`$, whatever RANGE says, the bend takes $`n = \mathrm{min}(N, \lfloor\left|x\right|\cdot(N + 1/2)\rfloor)`$ whole steps of $`s`$ semitones, $`N = \lfloor 12/s\rfloor`$, toward the side x is on, as the DX7's does, whose steps begin within 1.5 % of the bend's travel from these [AJXS-ROM `PITCH_BEND_PARSE`]: a staircase by design, which §0.6 does not smooth in $`x`$. A STEP above 12 bends by nothing. Between whole STEPs the bend is interpolated (§0.6), and below 0 it goes on along its first step, away from the steps of a semitone: $`k_{\text{bend}}(s) = k_{\text{bend}}(0) + s\cdot(k_{\text{bend}}(1) - k_{\text{bend}}(0))`$.
- $`p_{\text{note}}`$: the per-note pitch, $`k_{\text{note}}/12`$ (DESIGN §7.3), and 0 under `keys` (§2.1).
- $`p_{\text{porta}}`$: portamento (§7.3), and 0 under `keys` (§2.1).
- $`p_{\text{tune}}`$: the master tune, $`c/1200`$ octaves for $`c`$ cents, 0 by default: a value of Keptone's system set-up, the same for every part and every tuning. The master tune $`v`$ that the data of the TX7, the DX7II and the TX802 carry, 0 to 127 [TX7-MANUAL, DX7II-MANUAL, TX802-SYSEX], sets it to $`(v - 64)/1024`$ octaves, 1.171875 cents a step and 0 at 64: the TX7 shows it from −64 to +63, 1.2 cents a step and ±75 cents in all [TX7-MANUAL p. 13], and the DX7's firmware adds $`4v - 256`$ of its units of 1/4096 octave for a value $`v`$ that MIDI gives it, the DX7's ±75 cents [AJXS-ROM `MASTER_TUNE_SET`, `VOICE_ADD_LOAD_FREQ_TO_EGS`, DX7-MANUAL]. MIDI's own tuning messages set it as well, in cents. It moves every operator in the ratio mode, and neither one in the fixed mode (§2.3) nor a scaling (§2.6).

### 2.5 Phase

Each operator keeps $`\theta_k \in [0, 1)`$ in binary64. Per engine sample: $`\theta \leftarrow \theta + \Delta`$, then $`\theta \leftarrow \theta - \lfloor\theta\rfloor`$. The increment is

```math
\Delta = \int_{t_{n-1}}^{t_n} f_k\,\mathrm{d}\tau
```

computed for $`p_{\text{mod}}`$ as the functions of continuous time that §2.4 sums, between the samples too. The integral is split at every instant inside the sample where one of them has a corner or a jump: a corner of the pitch envelope, a corner or an edge of the LFO's wave (§6.2) and a value that its sample and hold draws, the end of a stage of the LFO's delay (§6.4) and the fade at which the depth of the pitch modulation saturates (§2.4), the end of a glide and a step of a glissando (§7.3), the instants at which the line of a controller's position, of the bend's or of the per-note pitch begins, ends or takes a depth to its limit (§7.1), a step of STEP that a moving bend takes (§2.4), and, under `tuning.modulation = keys`, a key that the note passes at which the tuning's slope changes (§2.1). On a piece where the pitch is linear in time, as the pitch envelope makes it (§5), the integral of $`2^{p}`$ is in closed form, $`\int_0^{h} 2^{a + b\tau}\,\mathrm{d}\tau = 2^{a}h\cdot E(bh)`$ for a piece of length $`h`$ that starts at the pitch $`a`$ with the slope $`b`$, where $`E(z) = \mathrm{exp2m1}(z)/(z\ln\,2)`$ and $`E(0) = 1`$ (§12.5), which keeps its accuracy however slowly the pitch moves; on any other piece, as a sine LFO, a fade that moves the depth of a triangle or a saw, or a glide makes it, the $`n`$-point Gauss–Legendre rule is used on equal parts of the piece, $`n`$ from 3 to 16, as many parts as keep its truncation below $`2^{-60}`$ of each part's integral, far below binary64's resolution (§16), and of the orders the one whose parts take the fewest evaluations of the pitch, $`n`$ a part, the lower order where two take as many. The $`n`$-point rule errs by $`h^{2n+1} f^{(2n)}(\xi)/K_n`$ on a part of length $`h`$, at an instant $`\xi`$ of it, with $`K_n = (2n + 1)((2n)!)^3/(n!)^4`$, 2016000 for $`n = 3`$ [DLMF-3.5], and the $`2n`$-th derivative of $`f = 2^{p}`$ is at most $`B_{2n}(a_1, \dots, a_{2n})`$ times the largest $`f`$ there, $`B_{2n}`$ being the complete Bell polynomial and $`a_k`$ a bound of the $`k`$-th derivative of $`p\ln\,2`$ on the piece (Faà di Bruno), while the largest $`f`$ on the part is at most $`\mathrm{e}^{a_1 h}`$ times its least; so a part is short enough where $`h^{2n} B_{2n}\,\mathrm{e}^{a_1 h} \le K_n\cdot 2^{-60}`$. The rules' nodes and weights are mpmath's, each rounded to the nearest binary64 (`scripts/gauss_legendre.py`). At the LFO's top speed on its scale and a depth of an octave, one part of the 3-point rule errs over a whole sample by $`0.007u`$, $`u = 2^{-53}`$, at 44.1 kHz and by less at higher rates, by $`0.44u`$ at 22.05 kHz and by $`191u`$ at 8 kHz: its bound would split such a sample into two parts at 44.1 kHz, three at 22.05 kHz and eight at 8 kHz, where one part of the 4-point rule meets it at 44.1 kHz and 22.05 kHz and one of the 5-point rule at 8 kHz, 4, 4 and 5 evaluations of the pitch in place of 6, 9 and 24, and from 96 kHz on one part of the 3-point rule meets it. An order of which one of the first $`2n`$ bounds, or one of $`B_0, \dots, B_{2n}`$, passes binary64's largest finite number takes no part, the bound being taken there below what it is. However many of the LFO's periods a sample holds, the integral stays as exact, and the work does not grow with them. Where the LFO's phase turns twice or more on a stretch of the sample on which no other signal has a corner or a jump and no glide moves, the stretch's $`N`$ whole periods from its start are integrated together: from one period to the next $`\lambda`$ goes on by $`z = T(b + A'\ell)`$ at the same place of each, $`T = 1/s`$ the LFO's period, $`b`$ the pitch envelope's slope and $`A'`$ the slope of the depth that a fade moves (§6.4), so that their integral is that of one period with the pitch $`\lambda + \log_2\,S_N(z)`$, $`S_N(z) = \sum_{j=0}^{N-1} 2^{jz} = (2^{Nz} - 1)/(2^z - 1)`$ the geometric series of the periods. That period is split at the wave's corners and edges as a sample is, and its pieces integrated as a sample's are: in closed form where the depth or the wave holds still, $`z`$ then holding still, and by the rule elsewhere, whose bounds take, beside $`\lambda`$'s, those of the derivatives of $`\ln\,S_N(z(\sigma))`$, from the cumulants of the periods' index $`j`$ weighed by $`2^{jz}`$: their mean, from 0 to $`N - 1`$, and for $`m \ge 2`$ at most $`1.94\,m!\,(2(N - 1)/\pi)^m`$, Cauchy's estimate on a disk of radius $`\pi/(2(N - 1))`$ about $`z\ln\,2`$. The walk goes on from the stretch's start plus $`N/s`$. The periods are taken so only where the voice's highest pitch over the stretch, its operators' highest constant with $`\lambda`$'s largest magnitude there, lies $`\log_2 N`$ or more below 1023 octaves, so that no operator's pitch reaches 1023 octaves on them, the periods' shift included (§2.2). A glide makes the periods differ by its exponential, and its stretches are walked by the wave's corners and edges, within the budget below; the sample and hold, whose every period has a value of its own, adds a piece for each of its values in the sample. A sample whose pieces would take more of the rules' work than `osc.max_pieces` parts of the 3-point rule, 256 by default, a part of the $`n`$-point rule counting as $`n/3`$ of them and each piece as one at least, or one of whose pieces moves the depth of the LFO's pitch at a slope beyond binary64's largest finite number, which no line in binary64 can stand for (§0.5), is integrated instead by the 3-point rule on that many equal parts of the sample, each signal taken at the rule's instants by its own law, whatever its corners and jumps, across which a higher order would gain nothing: a bound on the work that only parameters far beyond their scales reach, as a sample and hold that draws hundreds of values in a sample, a glissando over hundreds of keys in one or a modulation of the pitch hundreds of octaves deep. A signal that jumps takes its new value from the jump's instant on. The phase is also evaluated at **fractional** times $`t_n - s`$ for delay alignment (§10.5), from the same closed forms.

The phase is summed by two-sums, which keep each rounding of the sum beside the phase: within $`2^{-53}`$ turns of the exact sum of its increments but for $`N\cdot 2^{-105}`$ after $`N`$ samples, so that the phase runs at the frequency that the increments give, within their own rounding. A sum rounded once a sample would drift by up to $`N\cdot 2^{-53}`$ turns after $`N`$ samples of increments below a turn, $`8\cdot 10^{-8}`$ turns in an hour at 192 kHz, and the roundings of a steady increment add up rather than cancel, an error of the frequency: over 20 s, of $`7.3u`$ at 440 Hz, $`133u`$ at 55 Hz and $`843u`$ at 4.8 Hz at 48 kHz, and of $`71u`$ and $`9045u`$ at 440 Hz and 4.8 Hz at 192 kHz, where the increment's own rounding is below $`0.5u`$ (§16).

**Initial phase** (OSC KEY SYNC, parameter 136). On: $`\theta_k = 0`$ at key-on. Off: each operator's phase continues from the last note of the part's slot that the note takes (§13.2), from where it is if that note still sounds, and otherwise run on since that note ended (§13.3) at the operator's last frequency, its increment over the last sample that it sounded, a sample, as the DX7's operators run theirs on, the key sync being the OPS's [AJXS-ROM `PATCH_ACTIVATE_ALG_MODE`]; a slot that has played no note starts at 0. `osc.free_phase_start = continue | zero | random`; `random` takes each operator's phase from the part's stream of phases (§6.3).

### 2.6 Keys of the keyboard scalings

The keyboard scaling of the level (§3.2) takes a key $`k_{\mathrm{s}}`$, a real number on the scale of 12-TET's keys, which `scaling.key` gives:

- `key`, the default: the key after transposition, $`k_{\mathrm{s}} = k'`$. The DX7's firmware takes the level scaling from the transposed key's pitch, once at key-on and before the pitch envelope and the master tune reach it [AJXS-ROM `VOICE_ADD`]. Neither the tuning nor the voice's pitch modulation moves a scaling.
- `onset-pitch`: the pitch that the tuning gives the key with its per-note pitch at key-on, measured in 12-TET's semitones from the tuning's reference key $`k_{\mathrm{r}}`$: $`k_{\mathrm{s}} = k_{\mathrm{r}} + 12(p_0 - \text{tuning}(k_{\mathrm{r}}))`$, where $`p_0`$ is $`\text{tuning}(k') + p_{\text{note}}`$ at key-on, or $`\text{tuning}(k' + k_{\text{note}})`$ under `tuning.modulation = keys` (§2.1). $`k_{\mathrm{r}}`$ is the key whose pitch the tuning fixes: 69 under 12-TET, the reference key of the keyboard mapping under Scala [SCALA-KBM], and under MTS-ESP its master's reference key, or 69 where the master gives none [MTS-ESP]. So neither `tuning.a4_hz` nor the master tune moves a scaling, and under 12-TET without a per-note pitch $`k_{\mathrm{s}} = k'`$.
- `pitch`: the voice's pitch at each sample, measured in the same way, $`k_{\mathrm{s}}(t) = k_{\mathrm{r}} + 12(p_{\text{key}}(t) + p_{\text{mod}}(t) - p_{\text{tune}} - \text{tuning}(k_{\mathrm{r}}))`$: the pitch that §2.2 gives a ratio-mode operator, without its frequency ratio, its detune and the master tune, $`p_{\text{key}}`$ and $`p_{\text{mod}}`$ as §2.1 and §2.4 give them. The level's scaling then follows the bend, the portamento, the pitch envelope, the LFO and the per-note pitch, and the offset $`O`$ moves with them, as §4.7 says of a live change.

The keyboard scaling of the rates (§4.1) takes a key $`k_{\mathrm{R}}`$ of its own, which `scaling.rate_key` gives:

- `frequency`, the default: the pitch of the key after transposition with its portamento and the pitch envelope, at each sample, measured as `pitch` measures it, $`k_{\mathrm{R}}(t) = k_{\mathrm{r}} + 12(p_{\mathrm{f}}(t) - \text{tuning}(k_{\mathrm{r}}))`$, where $`p_{\mathrm{f}} = \text{tuning}(k') + p_{\text{porta}}(t) + P_{\text{EG}}(t)`$, or $`\text{tuning}(k' + k_{\text{porta}}(t)) + P_{\text{EG}}(t)`$ under `tuning.modulation = keys` (§2.1, §2.4). The DX7's EGS determines the rates from its frequency buffer, which holds the key code, the pitch envelope and the transposition [DX7-SERVICE], and to which the firmware adds the portamento and the master tune, while the LFO and the bend go to another register [AJXS-ROM `VOICE_ADD_LOAD_FREQ_TO_EGS`, `PORTA_PROCESS`] (VERIFICATION V20). So the rates follow the pitch envelope and the portamento, and neither the master tune nor the tuning's reference moves them, as neither moves the level; the rates move with $`k_{\mathrm{R}}`$ as §4.7 says.
- `level`: the level's key, $`k_{\mathrm{R}} = k_{\mathrm{s}}`$.

$`k_{\mathrm{s}}`$ and $`k_{\mathrm{R}}`$ are the voice's, the same for each of its operators, those in the fixed mode included, as the DX7's firmware takes one key for all six and gives the EGS one frequency for each voice [AJXS-ROM `VOICE_ADD`, `VOICE_ADD_LOAD_FREQ_TO_EGS`].

Previous: [1. Overview of a voice](01-voice.md) · Next: [3. Levels](03-levels.md)

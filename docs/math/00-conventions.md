<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 0. Conventions

### 0.1 Units and symbols

| Quantity | Unit | Symbol |
| --- | --- | --- |
| time | seconds | $`t`$ |
| host sample rate | Hz | $`f_{\mathrm{s}}`$ |
| sample index at the host's rate, from the engine's first | integer, `u64` | $`n`$, $`t_n = n / f_{\mathrm{s}}`$ |
| the engine's rate, at which its laws count time: the host's over $`D`$, the largest power of 2 by which a quantum of 16 of the engine's samples lasts no longer than `engine.quantum_s` and is no longer than half the output's kernel (§11.1), or 1 | Hz | $`f_{\mathrm{e}} = f_{\mathrm{s}}/D`$ |
| instant | a sample at the engine's rate and a binary64 fraction of one | $`(m, \eta)`$, $`t = (m + \eta)/f_{\mathrm{e}}`$, $`0 \le \eta \lt 1`$; $`t_n`$ exactly, by $`m = \lfloor n/D \rfloor`$ and $`\eta = n/D - m`$ |
| frequency | Hz | $`f`$ |
| pitch | octaves (log₂ Hz) | $`p = \log_2\,f`$ |
| phase | **turns** (1 turn = 2π rad), binary64 | $`\theta`$ |
| level | **steps** of the DX7 log-gain scale, 1 step = $`20\,\log_{10}\,2/256 \approx 0.023\,52`$ dB | $`T`$ |
| linear gain | dimensionless | $`g = 2^{T/256 - 14}`$ (§3.4) |

"Turns" is the natural unit of the hardware phase and makes range reduction exact: $`x - \mathrm{round}(x)`$ is exact in binary64.

### 0.2 Arithmetic

- Every signal and control value is binary64. No binary32 anywhere in the audio path. Integers are used only for counts, indices, sample positions and identifiers. The one conversion out of binary64 is to the host's buffer type when the host asks for 32-bit audio (§14).
- What is guaranteed is accuracy, and nothing else. A result that lies nearer the exact value is the more correct one, whatever another way of computing it gives, or gave before.
  - **Accuracy contracts.** Every kernel (a function of §9 or §12, the integral over a panel, the output's filter) has a stated error bound against a high-precision reference: so many ulp, or an absolute bound derived from rounding analysis. Every way of computing it meets that bound, the portable form, each vector form, and whatever takes many samples at once, and each is measured against the reference itself. The bound holds whatever the host and the machine decide: how time is split into blocks (§0.3), which values are taken together, and when the threads run. The fastest form that the processor runs is taken; no setting chooses, since each meets the bound.
  - **Equal results are not asked for.** A specification, a test, a baseline or a review MUST NOT [RFC2119] ask two ways of computing, two builds, two processors, two versions or two runs for the same results, nor for the same bits. Results that agree show that two behave alike, not that either is right: an error that both share passes, and a difference may be the better one's. To ask for them is to keep a sequence of rounded operations, its association, its fusions (`a*b + c` rounds twice, `fma(a,b,c)` once), its polynomials and its order of reduction across SIMD lanes, whether or not another is faster, or more accurate. A way of computing may reassociate sums, use Estrin's scheme instead of Horner's, fuse or split multiply–adds, or use another polynomial or another formula, as long as it meets the contract.
  - **Elementary functions** are `mutos-math`'s (§12), each within a bound that is hardly more than the half ulp of a rounding, on every system. Those of the systems' libraries, whose accuracy nobody specifies and which differ from one system to the next, take no part.
- The portable form uses `f64::mul_add` where an FMA improves accuracy. The supported x86-64 baseline (v3) and every AArch64 have FMA in hardware (DESIGN §10.1), so this is fast everywhere.
- binary64 is the whole arithmetic, with error-free transformations, two-sums, two-products and constants held as two binary64, only where a section's accuracy contract needs them. A rounding analysis bounds a sum or a recurrence of $`n`$ terms while $`nu`$ stays well below 1, as $`\gamma_n = nu/(1 - nu)`$ does [HIGHAM]; where a count that a setting or an input sets can pass that, the section says up to where its bound holds. Beyond it binary64 bounds the result by no analysis of this kind, and no wider arithmetic takes over: the result is computed as binary64 gives it, and its bound says nothing, as that of a transform's bins is infinite there (§12.7).
- The lesser and the greater of two numbers are keptone-math's `MinMax`, which orders −0 below +0, as IEEE 754-2019's minimumNumber and maximumNumber do [IEEE-754], and gives the other of the two where one is a NaN. Rust's own `f64::min` and `f64::max` may give either of two inputs that compare equal [RUST-F64], and where +0 and −0 meet, processors and builds differ: for the lesser of −0 and +0, AArch64 gives −0 where x86-64 gives +0 in a release build. A zero's sign shows wherever a later operation divides by it, multiplies it by a negative number or adds it to a zero of the other sign, and in the output's bits, so clippy refuses `f64::min` and `f64::max` in every crate (DESIGN §4).
- Code never changes the floating-point environment (rounding mode, FTZ/DAZ, exception masks). In Rust that is undefined behaviour unless it is done inside a single `asm!` block that restores the state before it ends [RUST-SETCSR]. Subnormals are kept out structurally instead (§13.4).
- Constants are the binary64 nearest to their value, written with their derivation in a comment, for example `/* 49096 / 4096 */`.

### 0.3 What the implementation guarantees of rates and of blocks

1. **One signal, at every rate.** Every law below is written in seconds and hertz, so that a patch and its input define one signal in continuous time, into which no rate enters. A render at a host rate is that signal without what lies above the band that the host's rate holds: it is right up to that band's end at every rate, up to 384 kHz where the host runs at 768 kHz, as far as its output's kernel passes it (§11.1), and no error of it is stated for a part of the band alone, nor by what can be heard. An error is a number, within the tolerances of §16, and one that can be avoided is. Renders at two rates therefore differ, the higher one holding what the lower one cannot, and nothing of either is given up to make them alike. The signal is taken as that function of continuous time up to the output's integral (§11.1), and a segment starts where the one before it ends (item 2), so that at an instant that two rates share they agree to within the rounding of their evaluation.
2. **Block independence.** No law depends on how the host splits time into blocks. The engine's input is a stream of timed events, each at a host sample and in an order: notes, controllers, the bend, the sustain pedal, per-note pitch, changes of parameters, of the master tune and of the two settings that may change while notes sound (§17), and a part's new compiled patch (DESIGN §5). The events of a sample act at its instant, in their order: a law that they change has its old form up to that instant and its new one from there on. What is addressed to a note after its start but at the same sample, its per-note pitch, its expression or its modulation (DESIGN §7.3, §7.4), belongs to the start: the note's voices start with it, and nothing glides to it. So does a value that the host sets or modulates at that sample, whichever of the two comes first (DESIGN §7.4). The output at a sample stands for an instant a latency before it (§11.1), so that an event reaches the output when the output's instant reaches the event's. No quantity is updated once per block, and nothing happens at a block's boundary: what happens of its own accord, a voice's end (§13.3), happens at the instant that its laws give. Every law that runs in segments, the envelopes (§4, §5), the LFO's delay and phase (§6) and the portamento (§7.3), is evaluated in closed form from its segment's start, an instant (§0.1): a segment that ends between two samples starts the next at the instant it ends, and from that instant on the new segment holds. In blocks of any lengths a render lies within the same bounds of the ideal signal (§16). A reset takes the engine back to where its preparation left it, its first sample to come, every controller at rest, with the patches, the tuning and the settings as they are, so that what follows a reset is what follows a preparation.

### 0.4 Provenance and the duty to verify

Each constant or law carries one tag:

- **[DX7-MANUAL]**, **[DEXED-SYSEX]**: published specifications.
- **[LEVIEN-…]**, **[MRG-EG]**: measurements of real hardware.
- **[MSFA]**: values in Raph Levien's engine, partly measured, partly fitted.
- **verify**: provisional. Before a milestone that uses the value is closed, check it against an independent source ([AJXS-ROM], a published analysis of the hardware, or a measurement). Record the outcome in `docs/VERIFICATION.md`: the source consulted, what it says, whether the value changed. Where two sources disagree, the code keeps the value of the stronger source and the disagreement stays documented; a value that the stronger source refutes is dropped, not kept as a choice, and a setting that is a number keeps the verified value as its default. Where no independent source can settle a value, it stays provisional: its row says so and why, and a test pins it, so that it fails once a verified value is entered.

Read [AJXS-ROM] as documentation and write independent code. Never transcribe it. Where the firmware computes a law from a table of its ROM, Keptone writes the law as it behaves, in a form of its own, and copies no table of the ROM's (DESIGN §14).

### 0.5 The values of parameters

A parameter that is a number takes any finite binary64 (DESIGN §7.4): a value on its instrument's scale, such as 0–99, between the scale's steps, or beyond its ends, so that the user is free to take it where the instruments could not, whatever it means there. The scale is the range of the instrument's data, the steps its dumps hold, and the range that the editor and a host show; it is not a limit. A value is held as itself, in the unit of its scale: binary64 holds 53 significant bits at every magnitude, so that a value held scaled, larger or smaller, would be no finer. The laws of §2–§14 are written for the scales, and beyond them each continues by default so: a law written as a formula continues as written, a table continues linearly along its first and its last steps, and a limit of the instrument acts on what the parameters give on their scales and lets the rest pass (§0.7). A section that continues otherwise says so. Where a result would leave binary64, as a frequency beyond its largest number, a section may say what it is instead; where none does, an operation whose result would lie beyond binary64's largest finite number gives that number, with the result's sign, so that no value gives an infinity, and so no NaN, and every output stays finite. That number stands only for what binary64 cannot hold: a value that binary64 holds is computed so that no operation on its way leaves binary64, the operations ordered and the equations scaled to keep each step within it, as β is formed as $`2\pi(\kappa g)`$ (§9.1) and a loop's solution beyond $`2^{1020}`$ is found at an eighth of its scale (§9.6). A stretch of time over which binary64 holds no operator's phase, a pitch or a gain too large for it, is silent (§11.2). A sum whose terms each lie beyond binary64 and cancel loses what they held, each term taken at the largest number. Enumerations, switches, counts and indices keep their ranges: they name things, and outside their ranges they name nothing. A setting of §17 takes every value that its law defines, not only those near its default, and refuses only what its method cannot take or what means nothing there; its row gives the values it takes.

### 0.6 Between the steps

The DX7 computes many of its laws from its parameters' steps alone, by tables and by integer arithmetic with floors. Keptone takes each such law at the steps as the DX7 computes it, its floors included, and between steps interpolates it linearly from its values at the steps around it: in each input that lies between integers, and multilinearly where several do. Where a law first computes one integer from several inputs, as the keyboard level scaling computes the distance of a key's group from the break point's (§3.2), it interpolates in that integer. So a patch of steps plays as the DX7's laws say, and a value between steps, of a parameter, a key or a velocity, moves each law continuously. Where a section interpolates otherwise, as the LFO's speed in $`\log\,f`$ (§6.1), it says so; a law that a section writes for real values, as $`\rho`$ (§4.1), takes its formula.

### 0.7 Limits of the instrument

A limit of the instrument is a bound at which one of its laws stops with its parameters on their scales: a sum that saturates, or a level held at its largest or its least. It belongs to the instrument's sound on the scales, and what a parameter's part beyond its scale changes passes it, continuously from the scale's end. Keptone evaluates a law that has limits twice: with its parameters as they are, and with each parameter that lies beyond its scale taken at the scale's nearer end; keys, velocities, the controllers' positions, the LFO and every other input that is not a parameter are the same in both, and so are the parameters that are positions on the keyboard: the break point (§3.2), TRANSPOSE and the note shift (§2.1). The DX7's laws take these only through the key that they shift or through a key's distance from them, as the keyboard scaling takes a key and its break point only through the distance between their groups (§3.2); beyond its scale such a parameter acts as a key that far away does, and a bound that only keys and positions reach, the curve's or that of the rate scaling's group of keys, holds for it as for that key. Were it taken at its scale's end in the second evaluation, one distance would give two scalings: key 0 lies 46 groups below a break point of 120, as key −22 does below one of 99, and the exponential curve, which holds the second at 255, would take the first 4262 past it. At each limit, the second evaluation takes the limit's value, as the instrument does, and the first takes that value plus the difference between the two evaluations at the limit's input. A bound that parameters set, as the bias sets the room of the amplitude modulation (§7.2), is the second evaluation's. So a law is the instrument's on the scales, continuous at their ends, and the law without its limits wherever its second evaluation reaches none of them. Each evaluation interpolates between steps as §0.6 says. The limits are these:

| Limit | Bound | § |
| --- | --- | --- |
| The depth $`D`$ of the pitch modulation | at most 255/256 | 2.4 |
| The keyboard scaling's curve $`C(u)`$ | at most 255 | 3.2 |
| The keyboard scaling $`c`$ | at most 127 | 3.2 |
| The operator's level $`\lambda`$ | 0 to 127 | 3.2 |
| The operator's offset $`O`$ | at most 4240 | 3.2 |
| The rate scaling's group of keys | 0 to 31 | 4.1 |
| The rate $`q_i`$ | at most 63 | 4.1 |
| The controllers' depth $`d_{\text{ctrl}}`$, of the pitch and of the amplitude | at most 255/256 | 7.1 |
| The sum of the EG bias's ranges | at most 255/256 | 7.1 |
| The EG bias $`b`$ | at least 0 | 7.1 |
| The depth $`a`$ of the amplitude modulation | at most 255/256 | 7.2 |
| The room that the bias leaves that depth | at most $`255/256 - b`$ | 7.2 |

Every other bound in §2–§14 belongs to its law and is no limit, as the attack's multiplier (§4.3), the LFO's least increment (§6.1), the bend's steps (§2.4) and the waits (§4.4), and each section says how its law continues; nor are the DX7's floor of the level (§4.6) and its largest attenuation (§3.2), which Keptone removes from the level.

### 0.8 A parameter's new value

Most of a part's parameters are numbers on a scale (§0.5). The others take steps: the algorithm, the curves, the modes, the wave, the switches and what the controllers are assigned to.

- **A number's new value** reaches the notes that sound in a straight line on the parameter's scale, from where the number is to its new value, over `control.glide_s` (§7.1) from the event's instant. A new value toward which it goes already leaves it on its way. A note that starts at that sample or after it has the new value from its start (§0.3). So a knob that is turned while a chord is held moves the chord without steps, and the next note is what the knob says.
- **A host's line.** Some hosts say how a number goes and not only where: the curve that is drawn for a parameter comes as lines from one instant to the next. Such a new value comes with the number of samples over which it is reached, and its line is the part's, not one of each note's own: it begins where the host has the number then, at the value that it gave last or on the way of a line to that, and every note goes along it, one that starts on the way from where the line is there. So a note follows the curve itself, however far apart the instants lie at which a host tells of it.
- **What is left of a way.** A note's number may not be there yet where a host's line begins, as after a jump with which the curve begins, which the note follows in a line of its own. It then lies some $`d`$ apart from the line's beginning and would have been there after $`L`$ samples more. What is left of its way goes on beside the line: after $`t`$ samples the number lies $`d\,(1 - t/L)`$ apart from the line, and from $`t = L`$ on it is on it. So the number comes to the curve at the instant at which it would have come to rest, and goes the same way into however many lines a host cuts the curve, as most cut it at the ends of their blocks.
- **The end of a host's lines** is a new value that comes without one, or a patch as a whole: the notes that sound go on from where the number is, as above, and a note that starts from there on has what is new from its start.
- **The laws** take a number on its way as it is at each instant, and nothing of them is said anew: a frequency follows COARSE as it follows any COARSE between two steps (§0.6, §2.2), an operator's offset follows OL along the curve of §3.1 and through the limits of §3.2 and §0.7, an envelope goes toward a level on its way as toward one that rests, at the speed that its rate has there (§4.7), and the LFO, its delay and a glide go at the speeds that SPEED, DELAY and TIME have there (§6.1, §6.4, §7.3). Under `graph.algorithm_scope = voice` a voice keeps its κ (§9.1) as it keeps its graph (§8.3).
- **The tunes** are numbers like the others, though of no part: the master tune goes in cents (§2.4) and `tuning.a4_hz` in hertz (§2.1).
- **The part's LFO** (§6.5) is every note's, and has one SPEED and one DELAY: they go in lines where a note of the part sounds, and are there at once where none does, but along a host's line in either case. A note that starts while they are on their way finds them so.
- **At once**, at the event's instant, comes the new value of what takes steps.
- **A patch as a whole**, which a program change, the dump of a voice or a state brings, is there at once with whatever else changes at the same instant, the notes that sound going on in it: what is on its way in a line comes to its end there, but for FB, which goes to its new value in a line all the same (§9.1), and the tunes, which are no patch's.

Next: [1. Overview of a voice](01-voice.md)

<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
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
| engine sample rate | Hz | $`f_{\mathrm{e}} = M f_{\mathrm{s}}`$ (§11; $`M`$ is `engine.oversampling`, 2 by default) |
| sample index at the engine rate | integer, `u64` | $`n`$, $`t_n = n / f_{\mathrm{e}}`$ |
| instant | an engine sample and a binary64 fraction of one | $`(n, \eta)`$, $`t = (n + \eta)/f_{\mathrm{e}}`$, $`0 \le \eta \lt 1`$ |
| frequency | Hz | $`f`$ |
| pitch | octaves (log₂ Hz) | $`p = \log_2\,f`$ |
| phase | **turns** (1 turn = 2π rad), binary64 | $`\theta`$ |
| level | **steps** of the DX7 log-gain scale, 1 step = $`20\,\log_{10}\,2/256 \approx 0.023\,52`$ dB | $`T`$ |
| linear gain | dimensionless | $`g = 2^{T/256 - 14}`$ (§3.4) |

"Turns" is the natural unit of the hardware phase and makes range reduction exact: $`x - \mathrm{round}(x)`$ is exact in binary64.

### 0.2 Arithmetic

- Every signal and control value is binary64. No binary32 anywhere in the audio path. Integers are used only for counts, indices, sample positions and identifiers. The one conversion out of binary64 is to the host's buffer type when the host asks for 32-bit audio (§14).
- What is guaranteed is accuracy, and nothing else. A result that lies nearer the exact value is the more correct one, whatever another way of computing it gives, or gave before.
  - **Accuracy contracts.** Every kernel (a function of §9, §10 or §12; an operator update; a filter) has a stated error bound against a high-precision reference: so many ulp, or an absolute bound derived from rounding analysis. Every way of computing it meets that bound, the portable form, each vector form, and whatever takes many samples at once, and each is measured against the reference itself. The bound holds whatever the host and the machine decide: how time is split into blocks (§0.3), which samples are taken together, and when the threads run. `engine.kernels` (§17) chooses among the forms, `auto` the fastest that the processor runs and `portable` the portable form alone.
  - **Equal results are not asked for.** A specification, a test, a baseline or a review MUST NOT [RFC2119] ask two ways of computing, two builds, two processors, two versions or two runs for the same results, nor for the same bits. Results that agree show that two behave alike, not that either is right: an error that both share passes, and a difference may be the better one's. To ask for them is to keep a sequence of rounded operations, its association, its fusions (`a*b + c` rounds twice, `fma(a,b,c)` once), its polynomials and its order of reduction across SIMD lanes, whether or not another is faster, or more accurate. A way of computing may reassociate sums, use Estrin's scheme instead of Horner's, fuse or split multiply–adds, or use another polynomial or another formula, as long as it meets the contract.
  - **Functions of the system.** An elementary function of keptone-math's own stands where it is more accurate or faster than those of the systems' libraries, and nowhere else (§12).
- Where the feedback operator is chaotic (β > 1, §9.3), any difference in the last bit grows exponentially. Two correct forms then produce different waveforms with the same statistics. The tests compare spectra and statistics there, not samples (§16).
- The portable form uses `f64::mul_add` where an FMA improves accuracy. The supported x86-64 baseline (v3) and every AArch64 have FMA in hardware (DESIGN §10.1), so this is fast everywhere.
- binary64 is the whole arithmetic, with error-free transformations, two-sums, two-products and constants held as two binary64, only where a section's accuracy contract needs them. A rounding analysis bounds a sum or a recurrence of $`n`$ terms while $`nu`$ stays well below 1, as $`\gamma_n = nu/(1 - nu)`$ does [HIGHAM]; where a count that a setting or a design sets can pass that, the section says up to where its bound holds. Beyond it binary64 bounds the result by no analysis of this kind, and no wider arithmetic takes over: where a guarantee rests on the bound, as the windowed decimators' designs are attested by theirs (§11.2), there is no such result; elsewhere the result is computed as binary64 gives it, its bound unstated, as Reinsch's sum of the band-limited form is beyond $`2^{40}`$ terms (§9.5).
- The lesser and the greater of two numbers are keptone-math's `MinMax`, which orders −0 below +0, as IEEE 754-2019's minimumNumber and maximumNumber do [IEEE-754], and gives the other of the two where one is a NaN. Rust's own `f64::min` and `f64::max` may give either of two inputs that compare equal [RUST-F64], and where +0 and −0 meet, processors and builds differ: for the lesser of −0 and +0, AArch64 gives −0 where x86-64 gives +0 in a release build. A zero's sign shows wherever a later operation divides by it, multiplies it by a negative number or adds it to a zero of the other sign, and in the output's bits, so clippy refuses `f64::min` and `f64::max` in every crate (DESIGN §4).
- Code never changes the floating-point environment (rounding mode, FTZ/DAZ, exception masks). In Rust that is undefined behaviour unless it is done inside a single `asm!` block that restores the state before it ends [RUST-SETCSR]. Subnormals are kept out structurally instead (§13.4).
- Constants are the binary64 nearest to their value, written with their derivation in a comment, for example `/* 49096 / 4096 */`.

### 0.3 Two independences the implementation guarantees

1. **Sample-rate independence.** Every law below is written in seconds and hertz. Rendering one input at 44.1, 48, 96 or 192 kHz gives signals that agree in the audible band, each without its latency (§10.5), to within the tolerances of §16. The control signals are functions of continuous time, between the samples as well (§2.5), and a segment starts where the one before it ends (item 2), so that at the instants two rates share they agree to within the rounding of their evaluation. The exceptions are a setting documented as rate-dependent (for example `feedback.model = dx7-discrete`, §9.6) and the index that ADAA on modulators lowers by a share that the rate sets (§10.6).
2. **Block independence.** No law depends on how the host splits time into blocks. The engine's input is a stream of timed events, each at an engine sample and in an order: notes, controllers, the bend, the sustain pedal, per-note pitch, changes of parameters, of the master tune and of the two settings that may change while notes sound (§17), and a part's new compiled patch (DESIGN §5). The events of a sample act at its instant, in their order, before the sample there is computed: a law they change takes its new form from that instant on. What is addressed to a note after its start but at the same sample, its per-note pitch, its expression or its modulation (DESIGN §7.3, §7.4), belongs to the start: the note's voices start with it, and nothing glides to it. An operator that a kernel averages is evaluated at an instant before the sample's, and the output at a sample is the voices' at an instant before it (§10.5): each operator takes every law and every event as they were at its own instant, so that an event reaches an operator when the operator's instant reaches the event's, and the output when the output's does. No quantity is updated once per block, and nothing happens at a block's boundary: what the engine tests and resets of its own accord, a voice's end (§13.3), idleness and the flush of tiny states (§13.4), happens at engine samples that the input and the count of samples since the engine's first fix, a voice's end before the sample's events and the flush after its output. Every law that runs in segments, the envelopes (§4, §5), the LFO's delay and phase (§6) and the portamento (§7.3), is evaluated in closed form from its segment's start, an instant (§0.1): a segment that ends between two samples starts the next at the instant it ends, and a sample at or after that instant takes the new segment. In blocks of any lengths a render lies within the same bounds of the ideal signal (§16). A reset takes the engine back to where its preparation left it, its first sample to come, every controller at rest, with the patches, the tuning and the settings as they are, so that what follows a reset is what follows a preparation.

### 0.4 Provenance and the duty to verify

Each constant or law carries one tag:

- **[DX7-MANUAL]**, **[DEXED-SYSEX]**: published specifications.
- **[LEVIEN-…]**, **[MRG-EG]**: measurements of real hardware.
- **[MSFA]**: values in Raph Levien's engine, partly measured, partly fitted.
- **verify**: provisional. Before a milestone that uses the value is closed, check it against an independent source ([AJXS-ROM], a published analysis of the hardware, or a measurement). Record the outcome in `docs/VERIFICATION.md`: the source consulted, what it says, whether the value changed. Where two sources disagree, the code keeps the value of the stronger source and the disagreement stays documented; a value that the stronger source refutes is dropped, not kept as a choice, and a setting that is a number keeps the verified value as its default. Where no independent source can settle a value, it stays provisional: its row says so and why, and a test pins it, so that it fails once a verified value is entered.

Read [AJXS-ROM] as documentation and write independent code. Never transcribe it. Where the firmware computes a law from a table of its ROM, Keptone writes the law as it behaves, in a form of its own, and copies no table of the ROM's (DESIGN §14).

### 0.5 The values of parameters

A parameter that is a number takes any finite binary64 (DESIGN §7.4): a value on its instrument's scale, such as 0–99, between the scale's steps, or beyond its ends, so that the user is free to take it where the instruments could not, whatever it means there. The scale is the range of the instrument's data, the steps its dumps hold, and the range that the editor and a host show; it is not a limit. A value is held as itself, in the unit of its scale: binary64 holds 53 significant bits at every magnitude, so that a value held scaled, larger or smaller, would be no finer. The laws of §2–§14 are written for the scales, and beyond them each continues by default so: a law written as a formula continues as written, a table continues linearly along its first and its last steps, and a limit of the instrument acts on what the parameters give on their scales and lets the rest pass (§0.7). A section that continues otherwise says so. Where a result would leave binary64, as a frequency beyond its largest number, a section may say what it is instead; where none does, an operation whose result would lie beyond binary64's largest finite number gives that number, with the result's sign, so that no value gives an infinity, and so no NaN, and every output stays finite. That number stands only for what binary64 cannot hold: a value that binary64 holds is computed so that no operation on its way leaves binary64, the operations ordered and the equations scaled to keep each step within it, as β is formed as $`2\pi(\kappa g)`$ (§9.1) and a substep of the relaxation solves its equation over its largest coefficient (§9.6); and where a method's own quantity would leave binary64, as a depth's slope over a piece too short to divide by, the method gives way to one that needs none (§2.5). A sum whose terms each lie beyond binary64 and cancel loses what they held, each term taken at the largest number. Enumerations, switches, counts and indices keep their ranges: they name things, and outside their ranges they name nothing. A setting of §17 takes every value that its law defines, not only those near its default, and refuses only what its method cannot take or what means nothing there; its row gives the values it takes.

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

Next: [1. Overview of a voice](01-voice.md)

<!--
SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# The native state

This document specifies the native state: what Keptone saves of itself, in a host's project or in a file, and reads back (DESIGN §11.1); and the text of a patch by itself (§12). `keptone_model::state` reads and writes both. It is Keptone's own format, binary64 throughout; the data of the DX7's family are formats of compatibility (DESIGN §11.2). The names of its members and the numbers of its parameters, which their IDs hold (§8), are fixed from Keptone's first release on: from then, none is given to another parameter or taken back, and what comes later takes names and numbers not yet given.

## 1. The text

A state is a JSON text [RFC8259] in UTF-8, which a writer writes without a byte order mark and in which a reader passes over one at the text's start, as RFC 8259 §8.1 lets it, counting lines and columns from after it; it is of the subset that `keptone_model::json` reads: no name given twice in an object, and arrays and objects nested no deeper than `json.max_depth` (MATH §17), 64 by default; a state nests four deep. It is an object of ten members:

| Member | Value |
| --- | --- |
| `format` | `"keptone-state"` |
| `version` | the version of the format, an integer above 0; this document's is 1 (§10) |
| `settings` | an object of every setting (§3) |
| `tuning` | an object of the tuning's Scala files (§4) |
| `system` | an object of the system set-up (§6) |
| `parts` | an array of the parts, as many as `part.count` says (§5) |
| `memory` | an array of the memory of voices, as many as the user has put there (§7.1) |
| `performances` | an array of the memory of performances, as many as the user has put there (§7.2) |
| `performance` | an object of the performance that the parts were given last, or `null` (§7.3) |
| `setup` | an object of the system set-up that an instrument sent last, or `null` (§7.3) |

Keptone writes the members of each object in the order this document gives them, each on a line of its own and indented two spaces a level; an array that holds nothing but numbers, strings, `true`, `false` and `null` on one line, a comma and a space between its values; and a line feed at the end. A reader takes the members in any order, with any white space that JSON allows.

## 2. Values

- A number is a binary64. Keptone writes it as ECMAScript writes it [ECMA-262] §6.1.6.1.20, which RFC 8785 takes for its canonical form [RFC8785] §3.2.2.3: the fewest significant digits that read back as the binary64, of those the nearest to it, and of two as near the even; in fixed notation from 10⁻⁶ to below 10²¹, as `0.000001` and `100000000000000000000`, and beyond with an exponent and its sign, as `1e-7` and `1e+21`. A reader takes any number that JSON allows, as the binary64 nearest to it, ties to even: one beyond binary64's range is infinite, which no member takes. −0 is taken as 0.
- A parameter's number is any finite binary64 where its values are given as a scale, as 0 to 99: on the scale, between its steps or beyond its ends, the scale being the range of the instrument's data and what the editor and a host show (MATH §0.5). It is an integer of its range where its values are given as integers (DESIGN §7.4).
- A setting's integer, a count, a power of two or a seed, is written in digits alone, and read exactly, up to 2⁶⁴ − 1.
- A choice is a string, one of its names, and a switch `true` or `false`.
- A string is written with a quotation mark, a backslash and each control character, U+0000 to U+001F, escaped, as `\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t` or `\u00xx` in small letters, and every other character as it is.

## 3. Settings

`settings` holds every setting of MATH §17 by its name, in the order of MATH's table, which gives each one's default. A setting's number is its place in that table, and its ID's (§8).

| Number | Name | Written as |
| --- | --- | --- |
| 0 | `tuning.a4_hz` | a number above 0 |
| 1 | `tuning.source` | `"12-tet"`, `"scala"`, `"mts-esp"` |
| 2 | `osc.fixed_detune` | `"msfa"`, `"symmetric"`, `"none"` |
| 3 | `osc.free_phase_start` | `"continue"`, `"zero"`, `"random"` |
| 4 | `eg.clock_hz` | a number above 0 |
| 5 | `eg.rate_law` | `"dx7"`, `"exponential"` |
| 6 | `eg.attack_jump` | `true`, `false` |
| 7 | `eg.static_segments` | `"dx7"`, `"none"` |
| 8 | `param.level_glide_s` | a number of at least 0 |
| 9 | `lfo.scope` | `"part"`, `"voice"` |
| 10 | `lfo.seed` | an integer from 0 to 18446744073709551615 |
| 11 | `am.max_steps` | any number |
| 12 | `graph.algorithm_scope` | `"patch"`, `"voice"` |
| 13 | `graph.operators` | an integer of at least 1 |
| 14 | `feedback.tau_s` | a number above 0 |
| 15 | `output.kernel_s` | a number above 0 |
| 16 | `voice.max_panels` | an integer of at least 1 |
| 17 | `voice.count` | an integer of at least 1 |
| 18 | `voice.steal` | `"dx7"`, `"oldest"`, `"quietest"`, `"released-first"` |
| 19 | `voice.retrigger` | `"same-voice"`, `"new-voice"` |
| 20 | `part.count` | an integer of at least 1 |
| 21 | `part.function_source` | `"patch"`, `"part"` |
| 22 | `output.gain` | any number |
| 23 | `output.carrier_normalization` | `"none"`, `"count"`, `"sqrt-count"` |
| 24 | `output.channels` | `"stereo"`, `"mono"` |
| 25 | `syx.accept_bad_checksum` | `true`, `false` |
| 26 | `syx.out_of_range` | `"clamp"`, `"reject"`, `"keep"` |
| 27 | `json.max_depth` | an integer of at least 0 |
| 28 | `tuning.transpose_octave` | `"keys"`, `"period"` |
| 29 | `scaling.key` | `"key"`, `"onset-pitch"`, `"pitch"` |
| 30 | `tuning.modulation` | `"pitch"`, `"keys"` |
| 31 | `feedback.relaxation_onset` | a number below 1 |
| 32 | `scaling.rate_key` | `"frequency"`, `"level"` |
| 33 | `syx.export_out_of_range` | `"keep"`, `"clamp"` |
| 34 | `control.glide_s` | a number of at least 0 |
| 35 | `expression.pressure` | `"none"`, `"modulation-wheel"`, `"foot-controller"`, `"breath-controller"`, `"aftertouch"` |
| 36 | `expression.brightness` | `"none"`, `"modulation-wheel"`, `"foot-controller"`, `"breath-controller"`, `"aftertouch"` |
| 37 | `expression.vibrato` | `"none"`, `"modulation-wheel"`, `"foot-controller"`, `"breath-controller"`, `"aftertouch"` |
| 38 | `expression.expression` | `"none"`, `"modulation-wheel"`, `"foot-controller"`, `"breath-controller"`, `"aftertouch"` |
| 39 | `midi.mpe_lower` | an integer of at least 0 |
| 40 | `midi.mpe_upper` | an integer of at least 0 |
| 41 | `expression.notes` | an integer of at least 0 |
| 42 | `syx.report_bytes` | an integer of at least 0 |

## 4. Tuning

`tuning` holds the Scala files that the tuning takes where `tuning.source` is `scala` (MATH §2.1): `scale`, the text of a `.scl` file [SCALA-SCL], and then `keyboard_mapping`, the text of a `.kbm` file [SCALA-KBM], each kept as it was given, or `null` for none. Each must be a file that `keptone_model::scala` reads, as DESIGN §11.4 says it reads them.

## 5. Parts

Each part (MATH §13.5) is an object of its members in this order: what the part has of its own (§5.5), where its controllers stand (§5.6), its function data (§5.2), its patch's voice and the voice's name (§5.1), the patch's supplement (§5.3) and its fractional scaling (§5.4) where it has them, its operators after the sixth (§5.9) where it says anything of any, the factors of its graph's edges (§5.7) that are not 1, the graph that a user has drawn (§5.8) where there is one, and the patch's digest (§9). A part has every member below, but the supplement's, the fractional scaling's, a user's graph's and those of operators after the sixth where its patch has none, and a factor that is 1. "As a part starts" gives the member's value in the state that Keptone starts in (MATH §13.5), where the first part is on and the others are off. A parameter's number is its number in its area, and its ID's (§8).

### 5.1 The voice

The voice's area is 1, and its numbers are the DX7's [DEXED-SYSEX]. An operator's 21 parameters are named `voice.opN.` and the name below, for N from 1 to 6, and numbered 21 (6 − N) and the place below, so that OP6's are 0 to 20 and OP1's 105 to 125:

| Place | Name | Values | As a part starts |
| --- | --- | --- | --- |
| 0 | `eg.rate.1` | 0 to 99 | 99 |
| 1 | `eg.rate.2` | 0 to 99 | 99 |
| 2 | `eg.rate.3` | 0 to 99 | 99 |
| 3 | `eg.rate.4` | 0 to 99 | 99 |
| 4 | `eg.level.1` | 0 to 99 | 99 |
| 5 | `eg.level.2` | 0 to 99 | 99 |
| 6 | `eg.level.3` | 0 to 99 | 99 |
| 7 | `eg.level.4` | 0 to 99 | 0 |
| 8 | `break_point` | 0 to 99 | 0 |
| 9 | `left_depth` | 0 to 99 | 0 |
| 10 | `right_depth` | 0 to 99 | 0 |
| 11 | `left_curve` | `"-lin"`, `"-exp"`, `"+exp"`, `"+lin"` | `"-lin"` |
| 12 | `right_curve` | `"-lin"`, `"-exp"`, `"+exp"`, `"+lin"` | `"-lin"` |
| 13 | `rate_scaling` | 0 to 7 | 0 |
| 14 | `amplitude_sensitivity` | 0 to 3 | 0 |
| 15 | `velocity_sensitivity` | 0 to 7 | 0 |
| 16 | `output_level` | 0 to 99 | 99 for OP1, 0 for the others |
| 17 | `mode` | `"ratio"`, `"fixed"` | `"ratio"` |
| 18 | `coarse` | 0 to 31 | 1 |
| 19 | `fine` | 0 to 99 | 0 |
| 20 | `detune` | 0 to 14 | 7 |

The voice's own follow, the algorithm by its number rather than the DX7's step, or `"user"`, by which the patch plays the graph that a user has drawn (§5.8), and then each operator's switch:

| Number | Name | Values | As a part starts |
| --- | --- | --- | --- |
| 126 | `voice.pitch_eg.rate.1` | 0 to 99 | 99 |
| 127 | `voice.pitch_eg.rate.2` | 0 to 99 | 99 |
| 128 | `voice.pitch_eg.rate.3` | 0 to 99 | 99 |
| 129 | `voice.pitch_eg.rate.4` | 0 to 99 | 99 |
| 130 | `voice.pitch_eg.level.1` | 0 to 99 | 50 |
| 131 | `voice.pitch_eg.level.2` | 0 to 99 | 50 |
| 132 | `voice.pitch_eg.level.3` | 0 to 99 | 50 |
| 133 | `voice.pitch_eg.level.4` | 0 to 99 | 50 |
| 134 | `voice.algorithm` | integers 1 to 32, `"user"` | 1 |
| 135 | `voice.feedback` | 0 to 7 | 0 |
| 136 | `voice.oscillator_sync` | `true`, `false` | `true` |
| 137 | `voice.lfo.speed` | 0 to 99 | 35 |
| 138 | `voice.lfo.delay` | 0 to 99 | 0 |
| 139 | `voice.lfo.pitch_depth` | 0 to 99 | 0 |
| 140 | `voice.lfo.amplitude_depth` | 0 to 99 | 0 |
| 141 | `voice.lfo.sync` | `true`, `false` | `true` |
| 142 | `voice.lfo.wave` | `"triangle"`, `"saw-down"`, `"saw-up"`, `"square"`, `"sine"`, `"sample-hold"` | `"triangle"` |
| 143 | `voice.pitch_sensitivity` | 0 to 7 | 3 |
| 144 | `voice.transpose` | 0 to 48 | 24 |
| 155 | `voice.op1.on` | `true`, `false` | `true` |
| 156 | `voice.op2.on` | `true`, `false` | `true` |
| 157 | `voice.op3.on` | `true`, `false` | `true` |
| 158 | `voice.op4.on` | `true`, `false` | `true` |
| 159 | `voice.op5.on` | `true`, `false` | `true` |
| 160 | `voice.op6.on` | `true`, `false` | `true` |

`voice.name` is the voice's name, which has no number (DESIGN §7.4): a string of any characters and any length. A name read from a dump is its ten codes of seven bits, each the character of its code, and a dump holds a name fitted to them (DESIGN §11.2). As a part starts it is `"INIT VOICE"`.

### 5.2 The function data

The function data's area is 2, and its numbers follow the order of the model's fields (`keptone_model::function`):

| Number | Name | Values | As a part starts |
| --- | --- | --- | --- |
| 0 | `function.polyphony` | `"poly"`, `"mono"` | `"poly"` |
| 1 | `function.pitch_bend_range` | 0 to 12 | 2 |
| 2 | `function.pitch_bend_step` | 0 to 12 | 0 |
| 3 | `function.portamento_mode` | `"retain"`, `"follow"` | `"retain"` |
| 4 | `function.glissando` | `true`, `false` | `false` |
| 5 | `function.portamento_time` | 0 to 99 | 0 |
| 6 | `function.modulation_wheel.range` | 0 to 99 | 99 |
| 7 | `function.modulation_wheel.assign.pitch` | `true`, `false` | `true` |
| 8 | `function.modulation_wheel.assign.amplitude` | `true`, `false` | `false` |
| 9 | `function.modulation_wheel.assign.eg_bias` | `true`, `false` | `false` |
| 10 | `function.foot_controller.range` | 0 to 99 | 0 |
| 11 | `function.foot_controller.assign.pitch` | `true`, `false` | `false` |
| 12 | `function.foot_controller.assign.amplitude` | `true`, `false` | `false` |
| 13 | `function.foot_controller.assign.eg_bias` | `true`, `false` | `false` |
| 14 | `function.breath_controller.range` | 0 to 99 | 0 |
| 15 | `function.breath_controller.assign.pitch` | `true`, `false` | `false` |
| 16 | `function.breath_controller.assign.amplitude` | `true`, `false` | `false` |
| 17 | `function.breath_controller.assign.eg_bias` | `true`, `false` | `false` |
| 18 | `function.aftertouch.range` | 0 to 99 | 0 |
| 19 | `function.aftertouch.assign.pitch` | `true`, `false` | `false` |
| 20 | `function.aftertouch.assign.amplitude` | `true`, `false` | `false` |
| 21 | `function.aftertouch.assign.eg_bias` | `true`, `false` | `false` |

### 5.3 The supplement

The supplement's area is 3. Its members are there where the patch has a supplement, the DX7II's (DESIGN §11.2), and not as a part starts. An operator's two are named `supplement.opN.` and the name below, for N from 1 to 6, and numbered 2 (N − 1) and the place below:

| Place | Name | Values |
| --- | --- | --- |
| 0 | `scaling_mode` | `"normal"`, `"fractional"` |
| 1 | `amplitude_sensitivity` | 0 to 7 |

The supplement's own follow. `supplement.pitch_eg_range` is the range of the pitch envelope in octaves, the span between the pitches of its lowest level and its highest: the DX7II's ranges are 8, 4, 1 and 0.5, 0 holds the pitch still, and a range below 0 turns the envelope upside down (DESIGN §11.2):

| Number | Name | Values |
| --- | --- | --- |
| 12 | `supplement.pitch_eg_range` | 0 to 8 |
| 13 | `supplement.lfo_trigger` | `"single"`, `"multi"` |
| 14 | `supplement.pitch_eg_velocity` | `true`, `false` |
| 15 | `supplement.polyphony` | `"poly"`, `"mono"` |
| 16 | `supplement.unison` | `true`, `false` |
| 17 | `supplement.pitch_bend_range` | 0 to 12 |
| 18 | `supplement.pitch_bend_step` | 0 to 12 |
| 19 | `supplement.pitch_bend_mode` | `"normal"`, `"lowest"`, `"highest"`, `"key-on"` |
| 20 | `supplement.random_pitch` | 0 to 7 |
| 21 | `supplement.portamento_mode` | `"retain"`, `"follow"` |
| 22 | `supplement.portamento_step` | 0 to 12 |
| 23 | `supplement.portamento_time` | 0 to 99 |
| 24 | `supplement.modulation_wheel.pitch` | 0 to 99 |
| 25 | `supplement.modulation_wheel.amplitude` | 0 to 99 |
| 26 | `supplement.modulation_wheel.eg_bias` | 0 to 99 |
| 27 | `supplement.foot_controller_1.pitch` | 0 to 99 |
| 28 | `supplement.foot_controller_1.amplitude` | 0 to 99 |
| 29 | `supplement.foot_controller_1.eg_bias` | 0 to 99 |
| 30 | `supplement.foot_controller_1_volume` | 0 to 99 |
| 31 | `supplement.breath_controller.pitch` | 0 to 99 |
| 32 | `supplement.breath_controller.amplitude` | 0 to 99 |
| 33 | `supplement.breath_controller.eg_bias` | 0 to 99 |
| 34 | `supplement.breath_controller_pitch_bias` | 0 to 100 |
| 35 | `supplement.aftertouch.pitch` | 0 to 99 |
| 36 | `supplement.aftertouch.amplitude` | 0 to 99 |
| 37 | `supplement.aftertouch.eg_bias` | 0 to 99 |
| 38 | `supplement.aftertouch_pitch_bias` | 0 to 100 |
| 39 | `supplement.pitch_eg_rate_scaling` | 0 to 7 |
| 40 | `supplement.foot_controller_2.pitch` | 0 to 99 |
| 41 | `supplement.foot_controller_2.amplitude` | 0 to 99 |
| 42 | `supplement.foot_controller_2.eg_bias` | 0 to 99 |
| 43 | `supplement.foot_controller_2_volume` | 0 to 99 |
| 44 | `supplement.midi_control.pitch` | 0 to 99 |
| 45 | `supplement.midi_control.amplitude` | 0 to 99 |
| 46 | `supplement.midi_control.eg_bias` | 0 to 99 |
| 47 | `supplement.midi_control_volume` | 0 to 99 |
| 48 | `supplement.unison_detune` | 0 to 7 |
| 49 | `supplement.foot_controller_1_as_slider` | `true`, `false` |

### 5.4 The fractional scaling

A fractional scaling's members are there where the patch has one, the DX7II's [DX7II-MANUAL] p. Add-15, and not as a part starts. They are data, not parameters, and have no numbers (DESIGN §7.4). For each operator, N from 1 to 6:

| Name | Values |
| --- | --- |
| `fractional_scaling.opN.offset` | −128 to 127: the offset, which may lie between the integers and beyond the scale, as the levels may; a dump's byte holds an integer of it in two's complement (DESIGN §11.2) |
| `fractional_scaling.opN.levels` | an array of 40 numbers, each 0 to 255: the levels of the groups of keys, the lowest group's first |

### 5.5 What a part has of its own

The area of what a part has of its own is 4. `part.note_limit` is a count of voices, 0 for no limit: any whole number that binary64 holds below 2⁶⁴, as a host gives a parameter's value as a binary64 and the state writes it as one, every integer to 2⁵³ and beyond them the multiples of binary64's step there, the largest 18446744073709549568, 2⁶⁴ − 2048.

| Number | Name | Values | As a part starts |
| --- | --- | --- | --- |
| 0 | `part.on` | `true`, `false` | `true` for the first part, `false` for the others |
| 1 | `part.omni` | `true`, `false` | `true` |
| 2 | `part.group` | integers 0 to 15 | 0 |
| 3 | `part.channel` | integers 0 to 15 | 0 |
| 4 | `part.lowest_key` | integers 0 to 127 | 0 |
| 5 | `part.highest_key` | integers 0 to 127 | 127 |
| 6 | `part.key_filter` | `"all"`, `"odd"`, `"even"` | `"all"` |
| 7 | `part.note_shift` | −24 to 24 | 0 |
| 8 | `part.note_limit` | integers 0 to 18446744073709549568 that binary64 holds | 0 |
| 9 | `part.alternate` | `true`, `false` | `false` |

After them stands `part.program`, which is no parameter and has no ID: the place in the memory of voices (§7.1), from 0, that a program change or a performance has selected last for the part's patch (DESIGN §11.7), an integer in digits alone, or `null` where none has, as a part starts.

### 5.6 Where a part's controllers stand

The area of the controllers is 6. They are what the messages of the part's channel move while it plays, and a host as the part's parameters (DESIGN §7.4): the four of the DX7, whose effect the function data say (MATH §7.1), and the aftertouch among them, from 0 at rest to 1 at the far end; the bend, about its centre (MATH §2.4); the pedals; and the channel's volume and its expression, 1 the full one (MATH §14).

| Number | Name | Values | As a part starts |
| --- | --- | --- | --- |
| 0 | `controller.modulation_wheel` | 0 to 1 | 0 |
| 1 | `controller.foot_controller` | 0 to 1 | 0 |
| 2 | `controller.breath_controller` | 0 to 1 | 0 |
| 3 | `controller.aftertouch` | 0 to 1 | 0 |
| 4 | `controller.bend` | −1 to 1 | 0 |
| 5 | `controller.sustain` | `true`, `false` | `false` |
| 6 | `controller.portamento` | `true`, `false` | `false` |
| 7 | `controller.volume` | 0 to 1 | 1 |
| 8 | `controller.expression` | 0 to 1 | 1 |

### 5.7 The factors of a graph's edges

The graph's area is 7. A patch has a factor for each ordered pair of operators, which the edge from the one to the other has where the graph has one (MATH §8.4), 1 as a part starts; a state has those that are not 1, and a pair whose member it lacks has 1. The member of the edge from operator N to operator M, both among those that the patch has (§5.9), is:

| Member | Values |
| --- | --- |
| `graph.opN.to.opM` | −1 to 1 |

Its number is 512 (N − 1) + (M − 1). There are numbers, and members, for the edges between the first 512 operators.

### 5.8 The graph that a user has drawn

Beside its voice's algorithm a patch has a graph of its own (MATH §8.4), which it plays where `voice.algorithm` is `"user"`, and keeps where that is a number. As a part starts it is algorithm 1's, with that one's feedback edge, and is not played. Its members are data, not parameters, and have no numbers (DESIGN §7.4). A state has them where the graph is another than that, where it is played, or where a user has moved one of its operators: the first three together, and the last where its operators have been moved.

| Member | Values |
| --- | --- |
| `graph.modulations` | an array of the modulation edges, each an array of the numbers of two operators that the patch has (§5.9), from 1 on: of the one that modulates and then of the one modulated |
| `graph.feedbacks` | an array of the feedback edges, each written so |
| `graph.carriers` | an array of the numbers of the carriers |
| `graph.places` | an array of arrays of two numbers, one for each operator from OP1 on as far as a user has put them: its column, from 0 on the left, and its row, from 0 at the bottom, where the editor draws it (UI.md §3.4) |

One edge at the most goes from an operator to another, or to itself, and every loop has a feedback edge (MATH §8.4): edges that make no such graph are refused. An edge that is written twice is there once. Keptone writes the edges in the order of the operators modulated and then of those that modulate, and the carriers in theirs.

### 5.9 The operators after the sixth

A patch has any number of operators after the six of its voice (MATH §8.4), and each has what these have: the 21 parameters of §5.1's first table and its switch. A state has them up to the last one of which the patch says anything: which has another value than it starts with, has a line or a place in the graph that a user has drawn (§5.8), or from which or to which an edge has a factor of its own (§5.7). Of an operator that it has any member of it has them all, and so of those before that one. Each starts as OP2 to OP6 do (§5.1), and every one that a state does not have is so.

OP7's members are `voice.op7.eg.rate.1` to `voice.op7.detune`, in the order of their places in §5.1's table, and `voice.op7.on`. For N from 7 on, those of operator N have the numbers from 1024 + 32 (N − 7) on, the switch's 21 more than the first one's, as far as there are numbers (§8).

## 6. The system set-up

`system` holds what belongs to the whole of Keptone rather than to a part (DESIGN §6.4), in the order below. Its area is 5. The master tune is in cents (MATH §2.4). While `system.memory_protect` is `true` the memories and the system set-up take no dump, and while `system.program_change` is `false` no program change selects anything (DESIGN §11.2, §11.7). `system.program_select` says whether one selects a voice for a part or a performance for all of them, and `system.performance_channel` on which channel it selects a performance: 0 for every channel, or 1 to 256, 16 to each group of MIDI 2.0. A block is 32 places of the memory of voices, by its number from 0: the one to which a dump of 32 voices gives them, and the one with which a request for 32 is answered.

| Number | Name | Values | As Keptone starts |
| --- | --- | --- | --- |
| 0 | `system.master_tune` | −100 to 100 | 0 |
| 1 | `system.memory_protect` | `true`, `false` | `false` |
| 2 | `system.program_change` | `true`, `false` | `true` |
| 3 | `system.program_select` | `"voice"`, `"performance"` | `"voice"` |
| 4 | `system.performance_channel` | integers 0 to 256 | 0 |
| 5 | `system.receive_block` | integers 0 to 18446744073709549568 that binary64 holds | 0 |
| 6 | `system.transmit_block` | integers 0 to 18446744073709549568 that binary64 holds | 0 |

## 7. The memories, and what is kept of an instrument

### 7.1 Voices

`memory` holds the voices from which program changes select, the first program's first (DESIGN §11.2), none as Keptone starts. Each is an object of the members that belong to a part's patch, in a part's order: the voice and its name (§5.1), its supplement (§5.3) and its fractional scaling (§5.4) where it has them, its operators after the sixth (§5.9) where it says anything of any, the factors of its graph's edges (§5.7) that are not 1, the graph that a user has drawn (§5.8) where there is one, and its digest (§9).

### 7.2 Performances

`performances` holds the performances from which program changes select, the first program's first (DESIGN §11.7), none as Keptone starts. Each is an object of two members: `format`, the name of the form in which its data are, and then `data`, its bytes as they came from the instrument, each as two hexadecimal digits, the high one first, which Keptone writes in small letters and a reader takes in capitals as well.

| Format | Bytes | Whose data they are |
| --- | --- | --- |
| `"dx1"` | 94 | the DX1's, the DX5's or the TX7's dump of one performance |
| `"dx1-packed"` | 64 | one performance of their dump of 64 |
| `"dx7ii"` | 51 | the DX7II's or the DX7s's performance, `8973PE`, or one of the DX7II's 32, `8973PM` |
| `"tx802"` | 116 | the TX802's performance, `8952PE`, as the bytes that the dump's digits write |
| `"tx802-packed"` | 84 | one performance of the TX802's memory, `8952PM`, likewise |

A byte is 0 to 127, as a message holds it, and in the TX802's two formats 0 to 255.

### 7.3 What is kept

`performance` holds the performance that the parts were given last, and `setup` the system set-up that an instrument sent last (DESIGN §11.7), each `null` where there is none, as Keptone starts. The performance is an object as one of `performances` is, with a third member, `place`: the place in the memory of performances, from 0, from which a program change gave it, an integer in digits alone, or `null`. The system set-up is an object of `format` and `data` alone, each byte 0 to 127, in one of these formats:

| Format | Bytes | Whose data they are |
| --- | --- | --- |
| `"dx7ii"` | 102 | the DX7II's, `8973S ` |
| `"dx7s"` | 85 | the DX7s's, `8973S ` as well |
| `"tx802"` | 263 | the TX802's, `8952S ` |

## 8. IDs

A host knows each parameter by an ID of 32 bits (DESIGN §7.4, `keptone_model::id::ParameterId`): its area in bits 31 to 28, the index of its part in bits 27 to 18, 0 for the first part and for what belongs to none, and its number in bits 17 to 0. The settings' area is 0, the voice's 1, the function data's 2, the supplement's 3, that of what a part has of its own 4, the system set-up's 5, that of a part's controllers 6 and that of its graph's edges 7. So `tuning.a4_hz` is `0x00000000`, and `voice.op6.eg.rate.1` of the second part `0x10040000`.

## 9. The patch's digest

`patch.sha256` is the SHA-256 [FIPS-180-4] of the patch, a part's or the memory's, in 64 hexadecimal digits in small letters: of an object of the members beside it whose names begin `voice.`, `supplement.`, `fractional_scaling.`, `graph.` or `patch.`, but `patch.sha256` itself, those of a later version among them (§10), written in the canonical form of RFC 8785 [RFC8785]: without white space, the members in the order of their names' UTF-16 code units, and each number and string as §2 writes them. Every member that a later version adds to the patch begins so, and no other member does. The digest identifies the patch whatever order its members are in and however its numbers are written: the VOICE INIT's, the patch a part starts with, is `a4c71bc06d4cc4139834b78878df821a6e32fac8073b233bfe9ec2336892efaf`. A reader that finds another digest than its patch's members have reports it and reads the state all the same, and Keptone writes the state with theirs.

## 10. Versions

A later version of the format adds members, and changes no member's name, number, kind or meaning. A reader takes a state of any version: it requires the members of the earlier of the two versions, its own and the state's, and takes those of a later version that it knows wherever they are there. A member that a reader does not know, at any level, is kept as it was read, the text of its numbers and all, and written back after the members that it knows, in the order read, so that a state passes through an older Keptone whole; a part that a smaller `part.count` takes away goes with what it kept, and so does a patch, a performance or a system set-up that another takes the place of. Keptone writes the version that it knows, 1.

## 11. What is refused

A state is read whole or not at all; where it is refused, the plugin is left unchanged and the refusal reported (DESIGN §11.1). A text is refused where it is not JSON of §1's subset, or where:

- `format` is not `"keptone-state"`, or `version` is not an integer above 0;
- a member that the state's version has is not there, among them a member of a supplement or a fractional scaling where another of its members is;
- a value is of another kind than its member's, or one that its member does not take: a number that is not finite, a setting's value beyond its bounds, or an integer beyond its range or with a fraction;
- `parts` holds another count of parts than `part.count` says;
- a Scala file is not one that `keptone_model::scala` reads;
- the format of a performance or of an instrument's system set-up is not one of §7's, or its data are not as many bytes as the format has, or a byte of them is beyond those that it takes.

The refusal gives the line and the column of the name of the member that it refuses, or of the opening brace of the object that lacks one, and the member's place as a JSON Pointer [RFC6901], as `/settings/lfo.seed` and `/parts/0/voice.op6.eg.rate.1`.

## 12. A patch by itself

A patch may stand by itself, in a file of its own or in what one program gives another. It is a text of §1's form: an object of `format`, which is `"keptone-patch"`, of `version`, as a state has it, and then of the members that a voice of the memory has (§7.1), among them its digest, which is that of the same patch in a state. What §10 says of versions and of members that a reader does not know, and §11 of what is refused and how, holds for it as it does for a state. `/voice.op6.eg.rate.1` is the place of a member in it. Neither of the two is read as the other one.

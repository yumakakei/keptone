<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 17. Settings index

Every setting is stored in the plugin's state. Two of them, `output.gain` and `tuning.a4_hz`, have a host parameter and may change while notes sound; a change of any other holds from the plugin's next activation on, for which it asks the host (DESIGN §5, §7.4). Defaults are chosen for the main use (playing DX7 patches cleanly). Anything else is the user's choice. A setting's row is its number, which its ID holds (DESIGN §7.4): from Keptone's first release on, a setting added later takes the next row, whatever its section, and none is taken away.

| Setting | Default | Values | § |
| --- | --- | --- | --- |
| `tuning.a4_hz` | 440 | > 0 | 2.1 |
| `tuning.source` | 12-tet | 12-tet / scala / mts-esp | 2.1 |
| `osc.fixed_detune` | msfa | msfa / symmetric / none | 2.3 |
| `osc.free_phase_start` | continue | continue / zero / random | 2.5 |
| `eg.clock_hz` | 49096 | > 0 | 4.1 |
| `eg.rate_law` | dx7 | dx7 / exponential | 4.1 |
| `eg.attack_jump` | true | bool | 4.3 |
| `eg.static_segments` | dx7 | dx7 / none | 4.4 |
| `eg.end_db` | −200 | any | 4.6 |
| `param.level_glide_s` | 0.002 | ≥ 0 | 4.7 |
| `lfo.scope` | part | part / voice | 6.5 |
| `lfo.seed` | 0 | u64 | 6.3 |
| `am.max_steps` | 2048 (provisional) | any | 7.2 |
| `graph.algorithm_scope` | patch | patch / voice | 8.3 |
| `graph.operators` | 6 | ≥ 1 | 8.4 |
| `feedback.model` | relaxation (provisional) | relaxation / dx7-discrete / clamp | 9.6 |
| `feedback.tau_s` | 1.5/49096 | > 0 | 9.6 |
| `feedback.beta_clamp` | 0.999 | [0, 1] | 9.6 |
| `feedback.max_iterations` | 16 | ≥ 0 | 9.4 |
| `feedback.series_beta_max` | 0.8 | [0, 1) | 9.5 |
| `feedback.series_epsilon` | 2⁻⁵³ | > 0 | 9.5 |
| `alias.epsilon` | −180 dB | any | 9.5 |
| `adaa.order` | 0 | 0 / 1 / 2 | 10 |
| `adaa.modulators` | true | bool | 10.6 |
| `adaa.interp` | linear | linear / cubic | 10.6 |
| `adaa.droop_eq` | auto | auto / on / off | 10.7 |
| `output.passband_hz` | min(20000, 0.45 $`f_{\mathrm{s}}`$) | > 0 | 10.7, 11.2 |
| `engine.oversampling` | 2 | 1, 2, 4, … | 11 |
| `engine.kernels` | auto | auto / portable | 0.2 |
| `resample.filter` | iir | iir / fir | 11.2 |
| `resample.stopband_db` | 150 | > 0 | 11.2 |
| `voice.count` | 16 | ≥ 1 | 13.1 |
| `voice.steal` | dx7 | dx7 / oldest / quietest / released-first | 13.2 |
| `voice.retrigger` | new-voice | same-voice / new-voice | 13.2 |
| `engine.idle_s` | 0.5 | ≥ 0 | 13.4 |
| `part.count` | 2 | ≥ 1 | 13.5 |
| `part.function_source` | patch | patch / part | 13.5 |
| `output.gain` | 0.5 | any | 14 |
| `output.carrier_normalization` | none | none / count / sqrt-count | 14 |
| `output.channels` | stereo | stereo / mono | 14 |
| `syx.accept_bad_checksum` | true | bool | DESIGN §11.2 |
| `syx.out_of_range` | keep | clamp / reject / keep | DESIGN §11.2 |
| `syx.export_rounding` | nearest | nearest / floor | DESIGN §7.4 |
| `syx.performance_sensitivity` | linear | linear / firmware | 7.4 |
| `json.max_depth` | 64 | ≥ 0 | DESIGN §11.1 |
| `tuning.transpose_octave` | keys | keys / period | 2.1 |
| `scaling.key` | key | key / onset-pitch / pitch | 2.6 |
| `tuning.modulation` | pitch | pitch / keys | 2.1 |
| `feedback.max_substeps` | 64 | ≥ 1 | 9.6 |
| `feedback.relaxation_onset` | 0.9 | < 1 | 9.6 |
| `scaling.rate_key` | frequency | frequency / level | 2.6 |
| `osc.max_pieces` | 256 | ≥ 1 | 2.5 |
| `feedback.substep_factor` | 2 | ≥ 1 | 9.6 |
| `feedback.series_taper` | 0.1 | ≥ 0 | 9.5 |
| `feedback.series_blend` | 0.05 | ≥ 0 | 9.5 |
| `adaa.droop_eq_max_db` | 6 | > 0 | 10.7 |
| `adaa.droop_eq_tolerance_db` | 0.01 | > 0 | 10.7 |
| `engine.flush_below` | 2⁻⁵⁰⁰ | ≥ 0 | 13.4 |
| `syx.export_out_of_range` | keep | keep / clamp | DESIGN §7.4 |
| `output.discontinuity_reach` | 16 | ≥ 0 | 10.10 |
| `output.discontinuity_band` | 0.5 | ≥ 0 | 10.10 |
| `control.glide_s` | 0.01 | ≥ 0 | 7.1 |
| `expression.pressure` | aftertouch | none / modulation-wheel / foot-controller / breath-controller / aftertouch | 7.1, DESIGN §7.3 |
| `expression.brightness` | foot-controller | none / modulation-wheel / foot-controller / breath-controller / aftertouch | 7.1, DESIGN §7.3 |
| `expression.vibrato` | modulation-wheel | none / modulation-wheel / foot-controller / breath-controller / aftertouch | 7.1, DESIGN §7.3 |
| `expression.expression` | breath-controller | none / modulation-wheel / foot-controller / breath-controller / aftertouch | 7.1, DESIGN §7.3 |
| `midi.mpe_lower` | 0 | ≥ 0 | DESIGN §7.5 |
| `midi.mpe_upper` | 0 | ≥ 0 | DESIGN §7.5 |
| `expression.notes` | 256 | ≥ 0 | DESIGN §7.3 |
| `syx.report_bytes` | 262144 | ≥ 0 | DESIGN §5 |

Previous: [16. Tests and tolerances](16-tests.md)

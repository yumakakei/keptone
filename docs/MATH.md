<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

# The mathematics of Keptone

This document is the only statement of the model and of the algorithms. The code follows it; it does not follow the code. A change in behaviour is made here first, in the same commit as the code and its tests. Each section names the module that implements it. Every value given here as a default is a setting (§17): the default applies when nothing else is chosen.

Keptone computes an **ideal DX7**: the continuous-time signal that the DX7's parameters describe, without the quantisation, noise and multiplexing of the 1983 hardware. It is computed in binary64 at the host's sample rate. Section 15 lists what is removed. Everything else (laws, tables, curves) is kept, because it is what a DX7 patch means.

Its sections are files of their own:

- [0. Conventions](math/00-conventions.md)
- [1. Overview of a voice](math/01-voice.md)
- [2. Pitch and frequency](math/02-pitch.md) (`keptone-engine::pitch`)
- [3. Levels](math/03-levels.md) (`keptone-engine::level`)
- [4. Operator envelope](math/04-envelope.md) (`keptone-engine::eg`)
- [5. Pitch envelope](math/05-pitch-envelope.md) (`keptone-engine::peg`)
- [6. LFO](math/06-lfo.md) (`keptone-engine::lfo`)
- [7. Controllers and amplitude modulation](math/07-controllers.md) (`keptone-engine::control`)
- [8. Operators and algorithms](math/08-algorithms.md) (`keptone-model::graph`, `keptone-engine::graph`)
- [9. Feedback](math/09-feedback.md) (`keptone-engine::feedback`, `keptone-math::kepler`)
- [10. Antialiasing of phase modulation](math/10-antialiasing.md) (`keptone-math::adaa`, `keptone-engine::graph`)
- [11. Internal oversampling](math/11-oversampling.md) (`keptone-engine::resample`)
- [12. Elementary functions](math/12-functions.md) (`keptone-math`)
- [13. Voices](math/13-voices.md) (`keptone-engine::voice`)
- [14. Output](math/14-output.md) (`keptone-engine::mix`)
- [15. What is removed, and what is kept](math/15-removed.md)
- [16. Tests and tolerances](math/16-tests.md)
- [17. Settings index](math/17-settings.md)

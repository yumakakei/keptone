<!--
SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
SPDX-License-Identifier: AGPL-3.0-or-later

This file is part of Keptone. The SPDX lines name its copyright
holder and its license, in the machine-readable form of the REUSE
specification: the GNU Affero General Public License, version 3 or any later version
(LICENSES/AGPL-3.0-or-later.txt).
-->

[The mathematics of Keptone](../MATH.md)

## 10. Antialiasing

What a voice gives has no end in frequency. The sidebands of phase modulation go on for ever, and so do the harmonics of an operator that feeds back into itself; and the spectra of the jumps and corners that the laws give a gain or a pitch fall slowly, as $`1/f`$ and as $`1/f^2`$. Of a signal that is sampled, all that lies beyond half of the rate folds back into the band, however high the rate is.

So Keptone samples nothing before its output. The output at a host sample is the integral over time of the signal, as its laws have it in continuous time, times the impulse response of a low-pass filter about the sample's instant (§11.1). What the host's rate cannot hold is taken out of the signal itself, and nothing folds, whatever the rate, the frequencies and the depths of the modulation. What is left is the error of the laws' own computation and of the integral, each with its bound (§11.2, §12.8, §12.9). A jump or a corner needs no band-limited form of its own: the integral ends one of its pieces there and begins the next (§11.3).

The ways of taking samples with less folding all leave some of it, and none has a place here (DESIGN §15): a higher rate inside with a filter that decimates it, an operator's output averaged over a short kernel in closed form, a band-limited residual added about each jump, and a self-loop's Fourier series cut at the Nyquist frequency.

Previous: [9. Feedback](09-feedback.md) · Next: [11. The output as an integral](11-output-integral.md)

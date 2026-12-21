#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of a self-loop's kernels for keptone-engine's tests.

    python3 scripts/looped_references.py

A self-loop whose delay-free solution docs/MATH.md §9.4 takes, y = g sin Theta with
Theta - beta sin Theta = Phi, holds a steady tone when its phase moves by D turns a
sample and its gain g and beta = 2 pi kappa g stand still: sin Theta is then the
series sum over n of a_n(beta) sin n Phi, a_n(beta) = 2 J_n(n beta)/(n beta), the
Kapteyn coefficients of MATH §9.5, and a kernel of MATH §10 of order r, ADAA-1's box
or ADAA-2's tent about an instant at which the phase is theta, averages it to

    g * sum over n of a_n(beta) sinc^r(n D) sin 2 pi n theta,

each harmonic weighted by the kernel's response at its frequency. This script
computes that sum with mpmath at 40 digits, the Bessel functions by mpmath's
besselj and the series to a term below 10^-40, at the instants of steady tones
whose phases, theta_m = theta_0 + m D, are binary64 numbers exactly, beta being
the engine's binary64 product fl(fl(2 pi) fl(kappa g)), clamped at
feedback.beta_clamp's default under clamp, which none of these tones reaches. It writes
crates/keptone-engine/tests/data/looped.txt, every number as the 16 hexadecimal
digits of its binary64, so that the file is the same every time.
"""

import math
from fractions import Fraction
from pathlib import Path

import mpmath

from binary64 import double_double, line

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "looped.txt"
# feedback.beta_clamp's default (MATH §17).
CLAMP = 0.999
# The first instant checked, once a kernel's memory holds its samples, and the
# instants of each tone.
FIRST = 8
INSTANTS = 48

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/looped_references.py with mpmath; do not edit.
# Each line: the kernel's order r, the model (0 the relaxation, 2 clamp), kappa,
# g, theta_0, D, the instant m, and the kernel's average at theta_0 + m D as a
# double-double, every number the binary64 bits in hexadecimal.
"""

# The tones: order, model, kappa, g, theta_0, D. Slow, middling and fast phases;
# beta of either sign, small and up to 0.785, the series converging within a
# thousand terms; under the relaxation and under clamp, which both take the
# delay-free solution there.
TONES = [
    (order, model, kappa, gain, theta, step)
    for order in (1, 2)
    for (model, kappa, gain) in (
        (0, 2.0**-5, 1.0),
        (0, 2.0**-4, 1.5),
        (0, -(2.0**-6), 1.25),
        (2, 2.0**-3, 1.0),
        (2, -(2.0**-4), 1.5),
    )
    for (theta, step) in ((0.0625, 2.0**-12), (-0.4375, 2.0**-6), (0.21875, 0.1875))
]


def beta_of(kappa: float, gain: float, model: int) -> float:
    """The engine's binary64 beta, fl(fl(2 pi) fl(kappa g)), clamped under clamp."""
    beta = (2.0 * math.pi) * (kappa * gain)
    return max(-CLAMP, min(CLAMP, beta)) if model == 2 else beta


def coefficients(beta: float) -> list[mpmath.mpf]:
    """a_n(beta) = 2 J_n(n beta)/(n beta) from n = 1 until a term lies below 10^-40."""
    b = mpmath.mpf(beta)
    out = []
    n = 1
    while True:
        value = 2 * mpmath.besselj(n, n * b) / (n * b)
        out.append(value)
        if abs(value) < mpmath.mpf(10) ** -40 and n > 8:
            return out
        n += 1


def sinc(x: mpmath.mpf) -> mpmath.mpf:
    """sin(pi x)/(pi x), 1 at 0."""
    return mpmath.mpf(1) if x == 0 else mpmath.sinpi(x) / (mpmath.pi * x)


def main() -> None:
    mpmath.mp.dps = 40
    lines = [HEADER.rstrip("\n")]
    for order, model, kappa, gain, theta, step in TONES:
        beta = beta_of(kappa, gain, model)
        a = coefficients(beta)
        weights = [sinc(mpmath.mpf(n) * mpmath.mpf(step)) ** order for n in range(1, len(a) + 1)]
        for m in range(FIRST, FIRST + INSTANTS):
            # theta_0 + m D, exact, reduced to [-1/2, 1/2] as the records hold it.
            exact = Fraction(theta) + m * Fraction(step)
            phase = float(exact - round(exact))
            if Fraction(phase) != exact - round(exact):
                message = f"theta_0 + {m} D is not a binary64"
                raise ValueError(message)
            terms = enumerate(zip(a, weights, strict=True), 1)
            total = mpmath.fsum(c * w * mpmath.sinpi(2 * n * mpmath.mpf(phase)) for n, (c, w) in terms)
            inputs = [float(order), float(model), kappa, gain, theta, step, float(m)]
            lines.append(line([*inputs, *double_double(gain * total)]))
    OUTPUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines) - 1} references to {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

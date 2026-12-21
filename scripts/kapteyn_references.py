#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the Kapteyn coefficients and of sums of sines for keptone-math's tests.

    python3 scripts/kapteyn_references.py

The feedback operator's output, sin Theta for Theta - beta sin Theta = Phi, has the Fourier series
sum over n >= 1 of a_n(beta) sin n Phi with a_n(beta) = 2 J_n(n beta)/(n beta) (docs/MATH.md §9.5). This
script computes a_n with mpmath's besselj at 40 digits, for n from 1 to 2000 and beta on a grid -- below
and up to feedback.series_beta_max's default of 0.8, between and on the points of keptone-math's tables,
and beyond it, at 0.9 and 0.95 -- and writes crates/keptone-math/tests/data/kapteyn.txt: on each line beta
and a_n as the 16 hexadecimal digits of their binary64, and n in decimal, for every a_n of size 10^-20 or
more; the tests take the others to be 0, which they are within 10^-20.

It also writes crates/keptone-math/tests/data/series.txt, the references of kapteyn::series, the sum over n
from 1 to N of c_n sin 2 pi n theta: on each line a seed, N, a kind and a decay, from which the tests make the
coefficients as series_coefficients() does, then theta and the sum at 256 bits as a double-double, every binary64
in hexadecimal. The coefficients are uniform on [-1, 1) from SplitMix64 -- of random signs, positive, or of
alternating signs, as the Kapteyn coefficients are at beta of either sign -- times the decay's powers, each
product rounded, so that both languages make them bit for bit; theta takes special points (0, tiny, on either side
of the quarter turn where the sum's form changes and of the half turn, large) and random ones.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import double_double, line, neighbours, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "kapteyn.txt"
SERIES = ROOT / "crates" / "keptone-math" / "tests" / "data" / "series.txt"
BETAS = (0.01, 0.05, 0.1234, 0.3, 0.5, 0.6543, 0.7, 0.785, 0.7999, 0.8, 0.9, 0.95)
LARGEST = 2000
SMALLEST = mpmath.mpf(10) ** -20

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/kapteyn_references.py with mpmath; do not edit.
# beta, n (decimal), a_n = 2 J_n(n beta)/(n beta): binary64 bits in hexadecimal, a_n of size 1e-20 or more.
"""

# The head of the series' references, likewise.
SERIES_HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/kapteyn_references.py with mpmath; do not edit.
# seed, N, kind (decimal), decay, theta, the sum of c_n sin 2 pi n theta (high, low): binary64 bits in hexadecimal.
"""

# The number of coefficients of the sums, the kinds of their signs, and their decays.
COUNTS = (0, 1, 2, 3, 5, 8, 32, 100, 366, 2000)
KINDS = (0, 1, 2)
DECAYS = (1.0, 0.9, 0.99, 0.5, 0.95)


def coefficient(n: int, beta: float) -> mpmath.mpf:
    """a_n(beta) = 2 J_n(n beta)/(n beta) for beta > 0."""
    b = mpmath.mpf(beta)
    return 2 * mpmath.besselj(n, n * b) / (n * b)


def series_coefficients(seed: int, count: int, kind: int, decay: float) -> list[float]:
    """c_1 to c_N: v_n uniform on [-1, 1) from SplitMix64, of random sign (kind 0), positive (1) or of alternating
    signs from + (2), times decay^(n - 1), each power and product rounded to binary64."""
    randoms = splitmix64(seed)
    out, scale = [], 1.0
    for n in range(1, count + 1):
        v = uniform(randoms, -1.0, 1.0)
        if kind == 1:
            v = abs(v)
        elif kind == 2:
            v = abs(v) if n % 2 else -abs(v)
        out.append(v * scale)
        scale *= decay
    return out


def sine_sum(coefficients: list[float], turns: float) -> mpmath.mpf:
    """The sum over n of c_n sin 2 pi n theta at 256 bits, theta and each c_n exact."""
    with mpmath.workprec(256):
        theta = mpmath.mpf(turns)
        return mpmath.fsum(mpmath.mpf(c) * mpmath.sinpi(2 * n * theta) for n, c in enumerate(coefficients, 1))


def series_turns(seed: int) -> list[float]:
    """The thetas of a sum: special points, then random ones."""
    special = [0.0, 2.0**-1074, 1e-300, 2.0**-40, 2.0**-20, 1e-6, 0.01, 0.1, 0.125, 0.2, *neighbours(0.25, 1)]
    special += [0.3, 0.4, 0.45, *neighbours(0.5, 1), 0.7, 1.0, 1.0e6 + 0.125, 2.0**51 + 0.5, 2.0**52 + 1, 1e300]
    special += [-x for x in (0.1, *neighbours(0.25, 1), 0.4, *neighbours(0.5, 1))]
    special += [-(2.0**50 + 0.25), 12345.678]
    # Near the half turn, where the first form would err far more than the second, and far out near whole turns,
    # where the second would err more than the first.
    special += [s * r for s in (1.0, -1.0) for r in (0.47, 0.49, 0.495, 0.499)]
    special += [1.0e6 + 0.001, 1.0e6 + 0.01, -(2.0**40 + 0.001), -(2.0**40 + 0.02)]
    randoms = splitmix64(seed ^ 0x7468657461)
    return special + [uniform(randoms, -0.5, 0.5) for _ in range(8)]


def series_references() -> list[str]:
    """The lines of series.txt."""
    lines = []
    for i, (count, kind) in enumerate((c, k) for c in COUNTS for k in KINDS):
        seed, decay = 0x7365726965730000 + i, DECAYS[i % len(DECAYS)]
        coefficients = series_coefficients(seed, count, kind, decay)
        for turns in series_turns(seed):
            with mpmath.workprec(256):
                value = double_double(sine_sum(coefficients, turns))
            hexadecimal = line([decay, turns, *value]).split(" ")
            lines.append(f"{seed} {count} {kind} {' '.join(hexadecimal)}")
    return lines


def main() -> int:
    """Write the references."""
    mpmath.mp.dps = 40
    lines = []
    for beta in BETAS:
        for n in range(1, LARGEST + 1):
            value = coefficient(n, beta)
            if abs(value) < SMALLEST:
                break
            hexadecimal = line([beta, float(value)]).split(" ")
            lines.append(f"{hexadecimal[0]} {n} {hexadecimal[1]}")
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} references to {OUTPUT.relative_to(ROOT)}")
    lines = series_references()
    SERIES.write_text(SERIES_HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} references to {SERIES.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

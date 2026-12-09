#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of a kernel's average across jumps of a gain for keptone-engine's tests.

    python3 scripts/jump_references.py

An operator whose phase moves by D turns a sample from theta_0 at time 0,
theta(t) = theta_0 + D t, and whose gain g(t) holds still between jumps at given
instants, inside samples and at samples' instants, where events change it, is
averaged by a kernel of docs/MATH.md §10 split at the jumps inside samples
(§10.9): each part takes the gain at its instant nearest the kernel's centre
from its own side, which for a gain that holds still between the jumps is the
gain on the part, the gain before the events at the centre on the earlier side
and after them on the later, so that the average is the integral of
K(t) g(t) sin 2 pi theta(t), K ADAA-1's box over the sample (m, m + 1] at a
sample's instant, ADAA-2's tent over [m, m + 2] about m + 1, or ADAA-1's box
over [m - 1/2, m + 1/2] about m at a half sample's instant, its two halves split
at the jumps inside them. This script computes that integral with mpmath at 40
digits, split at the jumps and at the kernel's centre, where the integrand is
smooth, for tones whose phases at every instant, half instant and jump are
binary64 numbers exactly, and for every m from 2 to 13. The first line of the
file holds the gains and the jumps: g_0, then each jump's instant and the gain
from it on. It writes crates/keptone-engine/tests/data/jumps.txt, every number
as the 16 hexadecimal digits of its binary64, so that the file is the same every
time.
"""

from fractions import Fraction
from itertools import pairwise
from pathlib import Path

import mpmath

from binary64 import double_double, line

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "jumps.txt"

HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/jump_references.py with mpmath; do not edit.
# The first line: g_0, then each jump's instant and the gain from it on. Each
# line after it: the kernel, 1 ADAA-1's box at a sample's instant, 2 ADAA-2's
# tent and 3 ADAA-1's box at a half sample's instant, D, theta_0, the output
# m, and the kernel's average across the jumps as a double-double, every
# number the binary64 bits in hexadecimal.
"""

# The gain before the first jump, and the jumps: their instants, two inside one
# sample, one at a sample's middle, three at samples' instants, one of them
# between two samples that jumps split, and the gains from them on.
FIRST = 1.25
JUMPS = [
    (3.25, 0.5),
    (3.75, 2.0),
    (5.5, 0.75),
    (7.125, 0.0),
    (8.0, 1.25),
    (9.0, 1.75),
    (9.875, 1.5),
    (10.0, 0.25),
    (10.4375, 1.0),
]

# The tones: theta_0 and D, slow, middling, fast, and past half a turn a sample.
TONES = [(0.21875, 2.0**-5), (-0.40625, 0.1875), (0.0625, 0.4375), (0.34375, 0.6875)]

# The kernels: 1 ADAA-1's box at a sample's instant, 2 ADAA-2's tent, 3
# ADAA-1's box at a half sample's instant.
KERNELS = (1, 2, 3)
OUTPUTS = range(2, 14)


def gain(t: mpmath.mpf) -> mpmath.mpf:
    """g at an instant, the gain from the latest jump at or before it on."""
    value = FIRST
    for instant, after in JUMPS:
        if t >= instant:
            value = after
    return mpmath.mpf(value)


def average(kernel: int, step: float, theta: float, m: int) -> mpmath.mpf:
    """The kernel's average of g(t) sin 2 pi theta(t) for the output m."""
    low, high, centre = {1: (m, m + 1, m + 1), 2: (m, m + 2, m + 1), 3: (m - 0.5, m + 0.5, m)}[kernel]
    inside = {instant for instant, _ in JUMPS if low < instant < high}
    points = [mpmath.mpf(point) for point in sorted({low, high, centre, *inside})]

    def integrand(t: mpmath.mpf) -> mpmath.mpf:
        weight = 1 - abs(t - centre) if kernel == 2 else mpmath.mpf(1)
        return weight * gain(t) * mpmath.sinpi(2 * (mpmath.mpf(theta) + mpmath.mpf(step) * t))

    total = mpmath.mpf(0)
    for start, end in pairwise(points):
        # The gain holds still inside each piece, the integrand smooth there.
        total += mpmath.quad(integrand, [start, end])
    return total


def exact(value: Fraction) -> float:
    """A rational that binary64 holds exactly."""
    out = float(value)
    if Fraction(out) != value:
        message = f"{value} is not a binary64"
        raise ValueError(message)
    return out


def main() -> None:
    mpmath.mp.dps = 40
    lines = [HEADER.rstrip("\n")]
    schedule = [FIRST]
    for instant, after in JUMPS:
        schedule += [instant, after]
    lines.append(line(schedule))
    for kernel in KERNELS:
        for theta, step in TONES:
            # The phases that the test's records hold, exact.
            for t in [Fraction(n, 2) for n in range(0, 40)] + [Fraction(instant) for instant, _ in JUMPS]:
                exact(Fraction(theta) + Fraction(step) * t)
            for m in OUTPUTS:
                value = average(kernel, step, theta, m)
                lines.append(line([float(kernel), step, theta, float(m), *double_double(value)]))
    OUTPUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines) - 2} references to {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

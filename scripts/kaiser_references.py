#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of the decimators' Kaiser-windowed halfbands for keptone-math's tests.

    python3 scripts/kaiser_references.py

A Kaiser-windowed halfband of 2d + 1 taps and window beta has h_0 = 1/2, 0 at every other even n, and at odd n h_n =
sin(pi n/2)/(pi n) I_0(beta sqrt(1 - (n/d)^2))/I_0(beta) (docs/MATH.md §11.2). This script computes those taps at 60
digits with mpmath's I_0, for designed pairs of d and beta -- d from 1 to 4999, beta from 0 and the least subnormal to
713.9, just below where I_0(beta) leaves binary64 at about 713.99 -- and for random ones, at the first odd taps, the
last, the middle one and random ones. It writes crates/keptone-math/tests/data/kaiser.txt: lines "tap" with d and n in
decimal and beta and h_n as a double-double, every binary64 in hexadecimal.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "kaiser.txt"
HALVES = (1, 2, 3, 4, 5, 7, 11, 31, 51, 101, 175, 1001, 4999)
BETAS = (0.0, 2.0**-1074, 1e-300, 0.5, 2.1, 5.65326, 14.57934, 15.58, -14.57934, 27.7, 34.2, 100.0, 500.0, 713.9)

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/kaiser_references.py with mpmath; do not edit.
# tap, d and n in decimal, beta and h_n (high, low) as binary64 bits in hexadecimal.
"""


def tap(half: int, beta: float, n: int) -> mpmath.mpf:
    """h_n of the halfband of 2d + 1 taps under the window of beta, n odd, at 60 digits."""
    with mpmath.workdps(60):
        x = mpmath.mpf(beta) * mpmath.sqrt(mpmath.mpf((half - n) * (half + n))) / half
        window = mpmath.besseli(0, x) / mpmath.besseli(0, mpmath.mpf(beta))
        sign = 1 if n % 4 == 1 else -1
        return +(sign * window / (mpmath.pi * n))


def chosen(half: int, randoms: object) -> list[int]:
    """The odd taps of a design that the references take: the first three, the last two, the middle one and
    four at random."""
    last = half if half % 2 == 1 else half - 1
    picks = {1, 3, 5, last, last - 2, (half // 2) | 1}
    picks |= {2 * int(uniform(randoms, 0.0, (half + 1) / 2)) + 1 for _ in range(4)}
    return sorted(n for n in picks if 1 <= n <= half)


def drawn(randoms: object, low: float, high: float) -> tuple[int, float]:
    """A random design: d of a uniform binade up to 4096, and beta uniform on [low, high)."""
    return max(1, int(abs(binades(randoms, 0, 12)))), uniform(randoms, low, high)


def main() -> int:
    """Write the references."""
    randoms = splitmix64(0x6B6169736572)
    pairs = [(half, beta) for half in HALVES for beta in BETAS]
    pairs += [drawn(randoms, 0.0, 50.0) for _ in range(150)]
    pairs += [drawn(randoms, 50.0, 713.9) for _ in range(50)]
    out = [HEADER]
    for half, beta in pairs:
        for n in chosen(half, randoms):
            high, low = double_double(tap(half, beta, n))
            out.append(f"tap {half} {n} " + line([beta, high, low]) + "\n")
    OUTPUT.write_text("".join(out), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}, {len(out) - 1} lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())

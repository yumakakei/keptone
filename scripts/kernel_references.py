#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the output's kernel for keptone-math's tests.

    python3 scripts/kernel_references.py

Computes with mpmath at 50 digits, from the laws of docs/MATH.md section 12.10 alone, and writes to
crates/keptone-math/tests/data/kernel.txt

  weights: where a value lies between two points of the grid, and phi at the 16 points about it;
  spreading: a frequency in cycles a host sample, and a quarter of phi's response at a quarter of it, in cycles a step;
  kernel: a half length and an instant in host samples, and h there;
  response: a half length and a frequency within the transition, and the kernel's response there, its window's
  transform summed over the filter's band by quadrature.

Every input is a binary64 and every value the binary64 nearest to it, as the 16 hexadecimal digits of its bits. The
inputs come from SplitMix64 with a fixed seed, so the file is the same every time.
"""

from pathlib import Path

import mpmath

from binary64 import line, splitmix64
from spreading import POINTS, WIDTH, WINDOW, phi, transform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "kernel.txt"
SEED = 0x6B65726E656C
HALVES = [11.5, 13.0, 23.5, 40.0, 220.5, 240.0, 240.37, 3840.0]

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/kernel_references.py with mpmath; do not edit.
# Binary64 bits in hexadecimal. weights: between, phi at 16 points; spreading: f, phi's response at f/4 over 4;
# kernel: half length, t, h(t); response: half length, f, the kernel's response at f.
"""


def cut_of(half: float) -> mpmath.mpf:
    """The filter's cut in cycles a sample, as the binary64 that the kernel takes."""
    return mpmath.mpf(0.5 - 0.5 * WINDOW * float(1 / mpmath.pi) / half)


def kernel(half: float, t: mpmath.mpf) -> mpmath.mpf:
    """h at t host samples."""
    inside = 1 - (t / half) ** 2
    if inside < 0:
        return mpmath.mpf(0)
    cut = cut_of(half)
    window = mpmath.besseli(0, WINDOW * mpmath.sqrt(inside)) / mpmath.besseli(0, WINDOW)
    return 2 * cut * mpmath.sinc(2 * mpmath.pi * cut * t) * window


def response(half: float, f: float) -> mpmath.mpf:
    """The transform of h at f: the window's over the filter's band about f."""
    cut = cut_of(half)

    def window(nu: mpmath.mpf) -> mpmath.mpf:
        square = WINDOW**2 - (2 * mpmath.pi * half * nu) ** 2
        root = mpmath.sqrt(abs(square))
        shape = mpmath.sinh(root) if square > 0 else mpmath.sin(root)
        return 2 * half * (shape / root if root else 1) / mpmath.besseli(0, WINDOW)

    lobe = WINDOW / (2 * mpmath.pi * half)
    ends = [f - cut, f + cut]
    points = sorted({ends[0], ends[1], *[x for k in range(-8, 9) if ends[0] < (x := k * lobe / 8) < ends[1]]})
    with mpmath.workdps(25):
        return mpmath.quad(window, points)


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = 50
    draws = splitmix64(SEED)

    def unit() -> float:
        return (next(draws) >> 11) * 2.0**-53

    lines = []
    for between in [-1.0, 0.0, 1.0 - 2.0**-53, -0.5, 0.25, *(2 * unit() - 1 for _ in range(40))]:
        weights = [phi(point + 1 - WIDTH // 2 - (mpmath.mpf(between) + 1) / 2) for point in range(WIDTH)]
        lines.append("weights " + line([between, *map(float, weights)]))
    frequencies = [k / 64 for k in range(33)] + [0.5 + k / 32 for k in range(1, 145)] + [unit() / 2 for _ in range(40)]
    lines.extend(
        "spreading " + line([f, float(transform(mpmath.mpf(f) / POINTS) / POINTS)])
        for f in [*frequencies, 10.25, 1000.4]
    )
    for half in HALVES:
        instants = [0.0, half, -half, 0.5, half * (1 - 2.0**-20), *(half * (2 * unit() - 1) for _ in range(40))]
        instants += [8 * unit() - 4 for _ in range(20)]
        lines.extend("kernel " + line([half, t, float(kernel(half, mpmath.mpf(t)))]) for t in instants)
        cut = float(cut_of(half))
        width = WINDOW / float(mpmath.pi) / half
        for k in range(1, 8):
            f = cut + (k / 8 - 0.5) * width
            if f > 0:
                lines.append("response " + line([half, f, float(response(half, f))]))
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}: {len(lines)} lines")


if __name__ == "__main__":
    main()

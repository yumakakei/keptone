#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of sinc for keptone-math's tests.

    python3 scripts/sinc_references.py

Computes sinc u = sin(pi u)/(pi u) with mpmath's sinpi, which reduces the argument exactly, so that sinc is exactly 0
at the integers however large, for the special points of docs/MATH.md §12.2 (the threshold 2^-6, integers and
half-integers) and for random inputs, and writes crates/keptone-math/tests/data/sinc.txt: on each line the input and
the binary64 nearest to the reference, each as the 16 hexadecimal digits of its binary64. The inputs come from
SplitMix64 with a fixed seed, so the file is the same every time.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import from_bits, line, neighbours, splitmix64

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "sinc.txt"
SEED = 0x73696E63
RANDOM = 5000

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/sinc_references.py with mpmath; do not edit.
# u, sinc u: binary64 bits in hexadecimal.
"""


def inputs() -> list[float]:
    """The special points, then the random inputs: three quarters of them
    spread over the binades from 2^-40 to 2^12, a quarter uniform on (-4, 4)."""
    special = [0.0, 2.0**-1074, 2.0**-1022, 2.0**-60, 2.0**-30, 1e-10, 0.1, 0.3, 0.75, 1.5, 7.25, 1e3, 1e6, 2.0**40]
    special += neighbours(2.0**-6, 4) + neighbours(0.5, 4)
    for n in range(1, 17):
        special += [*neighbours(float(n), 2), n + 0.5, n - 0.25, n + 0.25]
    special += [2.0**52 - 0.5, 2.0**52, 2.0**53]
    randoms = splitmix64(SEED)
    out = []
    for _ in range(RANDOM):
        r = next(randoms)
        if r % 4 == 3:
            u = (from_bits(0x3FF0000000000000 | (next(randoms) >> 12)) - 1.0) * 8.0 - 4.0
        else:
            exponent = 1023 - 40 + next(randoms) % 53
            u = from_bits((exponent << 52) | (next(randoms) & ((1 << 52) - 1)))
            u = -u if r & 8 else u
        out.append(u)
    return special + [-x for x in special] + out


def reference(u: float) -> mpmath.mpf:
    """sinc u to well over 40 digits."""
    with mpmath.workdps(60):
        return mpmath.sinpi(u) / (mpmath.pi * u) if u != 0 else mpmath.mpf(1)


def main() -> int:
    """Write the references."""
    lines = [line([u, float(reference(u))]) for u in inputs()]
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} references to {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of keptone-math's discrete Fourier transform.

    python3 scripts/fft_references.py

The transform y_k = sum over j of x_j e^(-2 pi i j k/N), N = 2^t (docs/MATH.md §12.6), of inputs that the tests
make alike from SplitMix64 -- real, x_j uniform on [-1, 1), or complex, the real and the imaginary part of each
so in turn -- for t from 0 to 16, by the same radix-2 recurrence in mpmath at 200 bits, after checking it against
the plain sum up to N = 64. It writes crates/keptone-math/tests/data/fft.txt: for each input a line "input" with
its seed, N and kind (0 real, 1 complex) and the 2-norm of its transform, then its bins, every bin up to
N = 1024 and 64 of them beyond, each as k and its real and imaginary parts, the norm and the parts as
double-doubles, every binary64 in hexadecimal.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "fft.txt"
LARGEST = 16
WHOLE = 1024
SHOWN = 64

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/fft_references.py with mpmath; do not edit.
# input, seed, N, kind (decimal), the 2-norm (high, low); then k (decimal), the bin's real and imaginary parts
# (each high, low): binary64 bits in hexadecimal.
"""


def inputs(seed: int, n: int, kind: int) -> list[complex]:
    """x_0 to x_(N - 1): uniform on [-1, 1) from SplitMix64, real (kind 0) or complex (1), as the tests make them."""
    randoms = splitmix64(seed)
    out = []
    for _ in range(n):
        re = uniform(randoms, -1.0, 1.0)
        im = uniform(randoms, -1.0, 1.0) if kind == 1 else 0.0
        out.append(complex(re, im))
    return out


def transform(values: list[complex]) -> list[mpmath.mpc]:
    """The radix-2 transform in mpmath at the working precision: the inputs in bit-reversed order, then the
    butterflies (a, b) -> (a + w b, a - w b), w = e^(-2 pi i k/N)."""
    n = len(values)
    t = n.bit_length() - 1
    out = [mpmath.mpc(values[int(format(i, f"0{t}b")[::-1], 2) if t else 0]) for i in range(n)]
    twiddles = [mpmath.expjpi(-2 * mpmath.mpf(k) / n) for k in range(n // 2)]
    half = 1
    while half < n:
        stride = n // (2 * half)
        for start in range(0, n, 2 * half):
            for j in range(half):
                a, b = out[start + j], twiddles[j * stride] * out[start + j + half]
                out[start + j], out[start + j + half] = a + b, a - b
        half *= 2
    return out


def plain(values: list[complex]) -> list[mpmath.mpc]:
    """The transform as its plain sum."""
    n = len(values)
    return [
        mpmath.fsum(mpmath.mpc(x) * mpmath.expjpi(-2 * mpmath.mpf(j * k) / n) for j, x in enumerate(values))
        for k in range(n)
    ]


def shown(n: int) -> list[int]:
    """The bins written: every one up to N = 1024, and beyond, one in each of 64 blocks, at a place that moves."""
    if n <= WHOLE:
        return list(range(n))
    block = n // SHOWN
    return [i * block + (7 * i) % block for i in range(SHOWN)]


def main() -> int:
    """Write the references."""
    mpmath.mp.prec = 200
    tolerance = mpmath.mpf(2) ** -180
    lines = []
    for kind in (0, 1):
        for t in range(LARGEST + 1):
            n = 1 << t
            seed = 0x6666740000 + 2 * t + kind
            values = inputs(seed, n, kind)
            y = transform(values)
            if n <= SHOWN:
                error = max(abs(a - b) for a, b in zip(y, plain(values), strict=True))
                if error > tolerance * n:
                    raise ValueError(f"the recurrence errs by {error} from the plain sum at N = {n}")
            norm = mpmath.sqrt(mpmath.fsum(abs(v) ** 2 for v in y))
            hexadecimal = line([*double_double(norm)]).split(" ")
            lines.append(f"input {seed} {n} {kind} {' '.join(hexadecimal)}")
            for k in shown(n):
                parts = [*double_double(y[k].real), *double_double(y[k].imag)]
                lines.append(f"{k} {line(parts)}")
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} lines to {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

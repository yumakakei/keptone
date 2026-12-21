#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of keptone-math's discrete Fourier transforms.

    python3 scripts/fft_references.py

The transform y_k = sum over j of x_j e^(-2 pi i j k/N), N = 2^t (docs/MATH.md §12.6), of inputs that the tests
make alike from SplitMix64 -- real, x_j uniform on [-1, 1), or complex, the real and the imaginary part of each
so in turn -- for t from 0 to 16, by the same radix-2 recurrence in mpmath at 200 bits, after checking it against
the plain sum up to N = 64. It writes crates/keptone-math/tests/data/fft.txt: for each input a line "input" with
its seed, N and kind (0 real, 1 complex) and the 2-norm of its transform, then its bins, every bin up to
N = 1024 and 64 of them beyond, each as k and its real and imaginary parts, the norm and the parts as
double-doubles, every binary64 in hexadecimal.

And the first K bins of the transform of N numbers of any length (§12.7), X_k for k from 0 to K - 1, those beyond N
being the bins of k mod N, of inputs made alike, by the plain sum in mpmath at 200 bits, its twiddles
e^(-2 pi i j/N) for j below N taken at (k n mod N): N from 1 to 31 and 100 with K = N and 2N + 3, N from 300 to
1323 with K = N/2 + 1, N from 4410 to 30000 with K = 257, and N = 64, 1024 and 4096 with K = N/2 + 1. It writes
crates/keptone-math/tests/data/bins.txt: for each input a line "input" with its seed, N, kind and K, then its
bins, every one up to K = 512 and 128 of them beyond, each as k and its parts as double-doubles.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "fft.txt"
BINS_OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "bins.txt"
LARGEST = 16
WHOLE = 1024
SHOWN = 64
BINS_WHOLE = 512
BINS_SHOWN = 128

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/fft_references.py with mpmath; do not edit.
# input, seed, N, kind (decimal), the 2-norm (high, low); then k (decimal), the bin's real and imaginary parts
# (each high, low): binary64 bits in hexadecimal.
"""


BINS_HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/fft_references.py with mpmath; do not edit.
# input, seed, N, kind, K (decimal); then k (decimal), the bin's real and imaginary parts (each high, low):
# binary64 bits in hexadecimal.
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


def bins_cases() -> list[tuple[int, int]]:
    """N and K of each input of the first bins, for each kind."""
    cases = []
    for n in (1, 2, 3, 5, 7, 12, 31, 100):
        cases += [(n, n), (n, 2 * n + 3)]
    cases += [(n, n // 2 + 1) for n in (300, 441, 480, 997, 1000, 1323)]
    cases += [(n, 257) for n in (4410, 4800, 9973, 30000)]
    cases += [(n, n // 2 + 1) for n in (64, 1024, 4096)]
    return cases


def bins_shown(count: int) -> list[int]:
    """The first bins written: every one up to K = 512, and beyond, one in each of 128 blocks, at a place that
    moves."""
    if count <= BINS_WHOLE:
        return list(range(count))
    block = count // BINS_SHOWN
    return [i * block + (7 * i) % block for i in range(BINS_SHOWN)]


def plain_bins(values: list[complex], shown: list[int]) -> list[mpmath.mpc]:
    """The bins k of the transform of any length as their plain sum, the twiddle of k n taken mod N."""
    n = len(values)
    twiddles = [mpmath.expjpi(-2 * mpmath.mpf(j) / n) for j in range(n)]
    xs = [mpmath.mpc(x.real, x.imag) for x in values]
    out = []
    for k in shown:
        total = mpmath.mpc(0)
        for j, x in enumerate(xs):
            total += x * twiddles[(k * j) % n]
        out.append(total)
    return out


def write_bins() -> int:
    """Write the references of the first bins; the number of lines."""
    lines = []
    index = 0
    for kind in (0, 1):
        for n, count in bins_cases():
            seed = 0x62696E0000 + index
            index += 1
            values = inputs(seed, n, kind)
            shown = bins_shown(count)
            lines.append(f"input {seed} {n} {kind} {count}")
            for k, x in zip(shown, plain_bins(values, shown), strict=True):
                parts = [*double_double(x.real), *double_double(x.imag)]
                lines.append(f"{k} {line(parts)}")
    BINS_OUTPUT.write_text(BINS_HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    return len(lines)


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
    count = write_bins()
    print(f"wrote {count} lines to {BINS_OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

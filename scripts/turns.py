#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the tables of the sine for keptone-kernels: at 128ths of a turn, and at 16ths.

    python3 scripts/turns.py

With t what a phase in turns is beside the nearest n/N of a turn, S = sin(2 pi n/N) and D = 2 pi cos(2 pi n/N),

    sin(2 pi (n/N + t)) = S + D t + (S (cos 2 pi t - 1) + D t (sin(2 pi t)/(2 pi t) - 1)),

the brackets t^2 times polynomials in t^2 (docs/MATH.md section 12.1). This writes S and D as the sum of two binary64
each, for N = 128 by rows and for N = 16 by columns, and the coefficients of both polynomials over |t| <= 1/(2N), by
Remez's exchange for the largest |t^2 (p(t^2) - f(t^2))|, which is what the sine errs by relatively where S is 0, and
beside S elsewhere. Each coefficient is the binary64 nearest to its value, and the error given is that of the
polynomial as it is. It writes crates/keptone-kernels/src/turns.rs, the same every time.
"""

import struct
import sys
from collections.abc import Callable
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-kernels" / "src" / "turns.rs"
mpmath.mp.prec = 300

HEADER = """\
// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/turns.py with mpmath; do not edit.

//! The sine's tables (docs/MATH.md §12.1): sin 2πn/N and 2π cos 2πn/N, each as the sum of two binary64, and the
//! polynomials in t² of what a phase t turns beside n/N takes of them more than these, t² (c₀ + c₁t² + ⋯) for
//! cos 2πt \u2212 1 and for sin(2πt)/(2πt) \u2212 1 over |t| ≤ 1/(2N).
"""

Number = mpmath.mpf


def bits(value: float) -> str:
    """A binary64 in Rust by its bits."""
    digits = f"{struct.unpack('>Q', struct.pack('>d', value))[0]:016x}"
    return "f64::from_bits(0x" + "_".join(digits[i : i + 4] for i in range(0, 16, 4)) + ")"


def pair(value: Number) -> tuple[float, float]:
    """A number as the sum of two binary64."""
    high = float(value)
    return high, float(value - high)


def row(n: int, count: int) -> list[float]:
    """sin 2 pi n/count and 2 pi cos 2 pi n/count, two binary64 each."""
    sine, cosine = mpmath.sinpi(mpmath.mpf(2 * n) / count), mpmath.cospi(mpmath.mpf(2 * n) / count)
    return [*pair(sine), *pair(2 * mpmath.pi * cosine)]


def cosine_rest(w: Number) -> Number:
    """(cos 2 pi t - 1)/t^2 at w = t^2."""
    return -2 * mpmath.pi**2 if w == 0 else -2 * mpmath.sinpi(mpmath.sqrt(w)) ** 2 / w


def sine_rest(w: Number) -> Number:
    """(sin(2 pi t)/(2 pi t) - 1)/t^2 at w = t^2."""
    if w == 0:
        return -((2 * mpmath.pi) ** 2) / 6
    turn = 2 * mpmath.pi * mpmath.sqrt(w)
    return (mpmath.sin(turn) / turn - 1) / w


def polynomial(f: Callable[[Number], Number], count: int, top: Number) -> tuple[list[float], Number]:
    """The polynomial of so many terms on [0, top] for which the largest |w (p(w) - f(w))| is the least, its
    coefficients rounded, and that."""
    points = [top * (1 - mpmath.cospi(mpmath.mpf(2 * k + 1) / (2 * count + 2))) / 2 for k in range(count + 1)]
    grid = [top * k / 2000 for k in range(1, 2001)]
    values = [f(w) for w in grid]
    for _ in range(12):
        system = mpmath.matrix(count + 1, count + 1)
        right = mpmath.matrix(count + 1, 1)
        for i, w in enumerate(points):
            for j in range(count):
                system[i, j] = w**j
            system[i, count] = (-1) ** i / w
            right[i] = f(w)
        solved = mpmath.lu_solve(system, right)
        terms = [solved[j] for j in range(count)]
        errors = [w * (mpmath.polyval(terms[::-1], w) - value) for w, value in zip(grid, values, strict=True)]
        # The largest error of each run of one sign.
        peaks, start = [], 0
        for i in range(1, len(grid) + 1):
            if i == len(grid) or (errors[i] > 0) != (errors[start] > 0):
                peaks.append(max(range(start, i), key=lambda k: abs(errors[k])))
                start = i
        if len(peaks) != count + 1:
            raise ValueError(f"{len(peaks)} extrema, not {count + 1}")
        points = [grid[k] for k in peaks]
    rounded = [float(term) for term in terms]
    exact = [mpmath.mpf(term) for term in rounded][::-1]
    return rounded, max(abs(w * (mpmath.polyval(exact, w) - value)) for w, value in zip(grid, values, strict=True))


def tail(name: str, what: str, f: Callable[[Number], Number], count: int, steps: int) -> list[str]:
    """A polynomial's constants."""
    terms, error = polynomial(f, count, mpmath.mpf(1) / (2 * steps) ** 2)
    mantissa, exponent = mpmath.nstr(error * mpmath.mpf("1.01"), 3).split("e")
    return [
        f"/// {what} over |t| ≤ 1/{2 * steps}, within {mantissa}·10^{int(exponent)}.",
        f"pub const {name}: [f64; {count}] = [",
        *(f"    {bits(term)}," for term in terms),
        "];",
        "",
    ]


def main() -> int:
    """Write the module."""
    lines = [
        "/// For each n from 0 to 127 sin 2πn/128, the rest of it, 2π cos 2πn/128 and the rest of that.",
        "pub const ROWS: [[f64; 4]; 128] = [",
    ]
    for n in range(128):
        lines += ["    [", *(f"        {bits(value)}," for value in row(n, 128)), "    ],"]
    lines += ["];", ""]
    lines += tail("COSINE", "cos 2πt \u2212 1", cosine_rest, 3, 128)
    lines += tail("SINE", "sin(2πt)/(2πt) \u2212 1", sine_rest, 3, 128)
    lines += [
        "/// The same four of n/16 for n from 0 to 15, each by itself: as many as two registers of AVX-512 hold.",
        "pub const SIXTEENTHS: [[f64; 16]; 4] = [",
    ]
    for column in zip(*(row(n, 16) for n in range(16)), strict=True):
        lines += ["    [", *(f"        {bits(value)}," for value in column), "    ],"]
    lines += ["];", ""]
    lines += tail("COSINE_16", "cos 2πt \u2212 1", cosine_rest, 5, 16)
    lines += tail("SINE_16", "sin(2πt)/(2πt) \u2212 1", sine_rest, 5, 16)
    OUTPUT.write_text(HEADER + "\n" + "\n".join(lines[:-1]) + "\n", encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

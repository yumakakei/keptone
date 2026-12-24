#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the decimators' running stages for keptone-engine's tests.

    python3 scripts/resample_references.py

A cascade of m halfband stages decimates its input by 2^m (docs/MATH.md §11.2): a stage of taps h_0, ..., h_d is
sum_m h_|m - d| z^-m and gives its output at its even input samples. This script runs cascades at 60 digits on inputs
that SplitMix64 draws from a seed, as the tests draw them. And it computes the bound of MATH §11.2 on the error of the
running stages in binary64: a stage's pairs and fused steps round each by u of themselves, and its input error reaches
it times the sum of its taps' magnitudes, at the exact values, and up by 2^-20.

It writes crates/keptone-engine/tests/data/resample.txt: for each case a line "case" with its number of stages, its
input's length in engine samples, its input's kind and its seed in decimal; a line "stage" for each stage with its
taps; a line "bound" with the bound of every output's error; and a line "output" with each output as a double-double,
every binary64 in hexadecimal. The cases are cascades of Kaiser's estimates at the default's transition and wider ones,
and of random taps.
"""

import sys
from pathlib import Path

import mpmath

import kaiser_references
from binary64 import binades, double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "resample.txt"
U = 2.0**-53
DIGITS = 60

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/resample_references.py with mpmath; do not edit.
# case, its stages, its input's length, the input's kind (0 uniform on [-1, 1), 1 an impulse,
# 2 binades from 2^-20 to 2^20, 3 a constant 1) and its seed, in decimal; stage, its taps from
# h_0; bound, the bound of every output's error; output, each output (high, low): binary64 bits in hexadecimal.
"""


def inputs(kind: int, length: int, seed: int) -> list[float]:
    """The input of a case, as the tests draw it from SplitMix64."""
    randoms = splitmix64(seed)
    if kind == 0:
        return [uniform(randoms, -1.0, 1.0) for _ in range(length)]
    if kind == 1:
        at = next(randoms) % length
        return [1.0 if n == at else 0.0 for n in range(length)]
    if kind == 2:
        return [binades(randoms, -20, 20) for _ in range(length)]
    return [1.0] * length


def windowed(taps: list[float], x: list[mpmath.mpf], error_in: float) -> tuple[list[mpmath.mpf], float]:
    """A stage's outputs at 60 digits, summed in the running form's order, and the bound of that form's
    error: its pairs' and fused steps' roundings at the exact values, and its input's error times the sum of its
    taps' magnitudes."""
    half = len(taps) - 1
    out, rounding = [], 0.0
    for n in range(0, len(x), 2):

        def at(m: int, n: int = n) -> mpmath.mpf:
            return x[n - m] if n - m >= 0 else mpmath.mpf(0)

        total, local = mpmath.mpf(0), mpmath.mpf(0)
        for j in range(half, 0, -2):
            pair = at(half - j) + at(half + j)
            total = taps[j] * pair + total
            local += abs(taps[j] * pair) + abs(total)
        total = taps[0] * at(half) + total
        local += abs(total)
        out.append(total)
        rounding = max(rounding, float(local))
    weight = abs(taps[0]) + 2 * sum(abs(h) for h in taps[1:])
    return out, weight * error_in + U * rounding


def run(stages: list[list[float]], x: list[float]) -> tuple[list[mpmath.mpf], float]:
    """A cascade's outputs at 60 digits and the bound of its last stage's error, each stage's input error the
    bound of the stage before."""
    signal, bound = [mpmath.mpf(value) for value in x], 0.0
    for stage in stages:
        signal, bound = windowed(stage, signal, bound)
    return signal, bound * (1 + 2.0**-20)


def kaiser_taps(attenuation: float, transition: float) -> list[float]:
    """The taps of Kaiser's estimates for an attenuation and a transition, as keptone-math computes them."""
    half = kaiser_references.kaiser_half(attenuation, transition)
    return kaiser_references.binary64_taps(half, kaiser_references.kaiser_beta(attenuation))


def random_taps(randoms: object) -> list[float]:
    """Taps h_0 = 1/2 and odd ones that fall as 1/(pi j) times a random factor, d odd."""
    half = (1, 3, 5, 11, 31, 61)[next(randoms) % 6]
    signs = [0.0 if j % 2 == 0 else (-1.0) ** ((j - 1) // 2) for j in range(1, half + 1)]
    return [0.5] + [
        sign * uniform(randoms, 0.0, 1.0) / (3.14159 * j) if sign else 0.0 for j, sign in enumerate(signs, 1)
    ]


def cases() -> list[tuple[list[list[float]], int, int, int]]:
    """The cases: stages, input length, input kind and seed."""
    randoms = splitmix64(0x7265_7361_6D70)
    out = []
    for transition, attenuation in ((0.05, 152.0), (0.0833, 152.0), (0.292, 152.0), (0.396, 156.0), (0.25, 60.0)):
        designed = [kaiser_taps(attenuation, transition)]
        out.extend((designed, 512, kind, next(randoms)) for kind in range(4))
    out.append(([kaiser_taps(152.0, 0.275), kaiser_taps(152.0, 0.05)], 1024, 0, next(randoms)))
    for _ in range(24):
        stages = 1 + next(randoms) % 3
        drawn = [random_taps(randoms) for _ in range(stages)]
        out.append((drawn, 64 << (next(randoms) % 4), next(randoms) % 4, next(randoms)))
    return out


def main() -> int:
    """Write the references."""
    out = [HEADER]
    with mpmath.workdps(DIGITS):
        for stages, length, input_kind, seed in cases():
            outputs, bound = run(stages, inputs(input_kind, length, seed))
            out.append(f"case {len(stages)} {length} {input_kind} {seed}\n")
            out.extend("stage " + line(stage) + "\n" for stage in stages)
            out.append("bound " + line([bound]) + "\n")
            out.extend("output " + line(list(double_double(y))) + "\n" for y in outputs)
    OUTPUT.write_text("".join(out), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}, {len(out) - 1} lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())

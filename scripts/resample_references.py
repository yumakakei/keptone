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

A cascade of m halfband stages decimates its input by 2^m (docs/MATH.md §11.2): an elliptic stage of coefficients
a_1, ..., a_n is H(z) = (A_0(z^2) + z^-1 A_1(z^2))/2, the odd-numbered coefficients' sections (a + z^-2)/(1 + a z^-2)
in A_0 and the even-numbered in A_1, and a Kaiser-windowed stage of taps h_0, ..., h_d is sum_m h_|m - d| z^-m; each
gives H's output at its even input samples. This script runs cascades of both kinds at 60 digits on inputs that
SplitMix64 draws from a seed, as the tests draw them: each elliptic stage both as H at its input's rate and as its two
paths at half that rate, which must agree, and each windowed stage as its sum. And it computes the bound of MATH §11.2
on the error of the running stages in binary64: an elliptic section's rounding, at most u(a|x - y_1| + |y|), reaches
the stage's output through 1/(1 + a z^-1), the sections after it and the halving, and the stage's input error through
its paths; a windowed stage's pairs and fused steps round each by u of themselves, and its input error reaches it
times the sum of its taps' magnitudes. The 1-norms of those responses are summed in binary64 until they stop moving,
and taken up by 10^-4; the rest of the bound is taken at the exact values, and up by 2^-20.

It writes crates/keptone-engine/tests/data/resample.txt: for each case a line "case" with its kind, iir or fir, its
number of stages, its input's length in engine samples, its input's kind and its seed in decimal; a line "stage" for
each stage with its coefficients or taps; a line "bound" with the bound of every output's error; and a line "output"
with each output as a double-double, every binary64 in hexadecimal. The cases are cascades of the elliptic stages that
150 dB asks for at the default passband from 44.1, 48, 96 and 192 kHz, of Kaiser's estimates at the defaults' design
attenuations, and of random coefficients and taps, some near 0 and near 1.
"""

import sys
from pathlib import Path

import mpmath

import halfband_references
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
# case, its kind (iir or fir), its stages, its input's length, the input's kind (0 uniform on [-1, 1), 1 an impulse,
# 2 binades from 2^-20 to 2^20, 3 a constant 1) and its seed, in decimal; stage, its coefficients or its taps from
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


def norm(sections: list[float], pole: float) -> float:
    """The 1-norm of the response of these sections, in their order, to (-pole)^k from k = 0, an impulse where the
    pole is 0: of a path where it is, and of what a section's rounding error gives through 1/(1 + a z^-1), a = pole,
    and the sections after it. Summed in binary64 until the input and every state lie below 10^-22 of the sum, and
    taken up by 10^-4, which holds the tail and the sum's roundings."""
    states = [[0.0, 0.0] for _ in sections]
    total, k = 0.0, 0
    while True:
        x = (-pole) ** k
        for state, a in zip(states, sections, strict=True):
            y = a * (x - state[1]) + state[0]
            state[0], state[1] = x, y
            x = y
        total += abs(x)
        k += 1
        size = abs(pole) ** k + sum(abs(s[0]) + abs(s[1]) for s in states)
        if k > 8 and size < 1e-22 * total:
            return total * (1 + 1e-4)


def path_norms(path: list[float]) -> tuple[float, list[float]]:
    """A path's ||A||_1 and, for each section s, ||G_s||_1, G_s = 1/(1 + a_s z^-1) times the sections after it."""
    return norm(path, 0.0), [norm(path[s + 1 :], a) for s, a in enumerate(path)]


def elliptic(coefficients: list[float], x: list[mpmath.mpf], error_in: float) -> tuple[list[mpmath.mpf], float]:
    """An elliptic stage's outputs at 60 digits, by its two paths at half its input's rate, checked against H at
    its input's rate, and the bound of its running form's error."""
    paths = (coefficients[0::2], coefficients[1::2])
    states = [[[mpmath.mpf(0), mpmath.mpf(0)] for _ in path] for path in paths]
    peaks = [[[0.0, 0.0] for _ in path] for path in paths]
    out, pending = [], mpmath.mpf(0)
    for n, value in enumerate(x):
        which = n % 2
        signal = value
        for s, a in enumerate(paths[which]):
            state = states[which][s]
            difference = signal - state[1]
            y = a * difference + state[0]
            peaks[which][s][0] = max(peaks[which][s][0], float(abs(difference)))
            peaks[which][s][1] = max(peaks[which][s][1], float(abs(y)))
            state[0], state[1] = signal, y
            signal = y
        if which:
            pending = signal
        else:
            out.append((signal + pending) / 2)
    check_full_rate(coefficients, x, out)
    bound = 0.0
    for path, peak in zip(paths, peaks, strict=True):
        whole, sections = path_norms(path)
        bound += whole * error_in
        for a, factor, (difference, size) in zip(path, sections, peak, strict=True):
            bound += factor * U * (a * difference + size)
    largest = max((float(abs(y)) for y in out), default=0.0)
    return out, bound / 2 + U * largest


def check_full_rate(coefficients: list[float], x: list[mpmath.mpf], out: list[mpmath.mpf]) -> None:
    """Raise unless H(z) = (A_0(z^2) + z^-1 A_1(z^2))/2 at the input's rate gives these outputs at its even
    samples."""

    def path(sections: list[float]) -> list[mpmath.mpf]:
        signal = list(x)
        for a in sections:
            result = []
            for n, value in enumerate(signal):
                before = signal[n - 2] if n >= 2 else mpmath.mpf(0)
                earlier = result[n - 2] if n >= 2 else mpmath.mpf(0)
                result.append(a * value + before - a * earlier)
            signal = result
        return signal

    zero, one = path(coefficients[0::2]), path(coefficients[1::2])
    for k, y in enumerate(out):
        full = (zero[2 * k] + (one[2 * k - 1] if k > 0 else 0)) / 2
        if abs(full - y) > mpmath.mpf(10) ** -50 * (1 + abs(y)):
            raise ValueError(f"the paths and H disagree at output {k}")


def windowed(taps: list[float], x: list[mpmath.mpf], error_in: float) -> tuple[list[mpmath.mpf], float]:
    """A windowed stage's outputs at 60 digits, summed in the running form's order, and the bound of that form's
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


def run(kind: str, stages: list[list[float]], x: list[float]) -> tuple[list[mpmath.mpf], float]:
    """A cascade's outputs at 60 digits and the bound of its last stage's error, each stage's input error the
    bound of the stage before."""
    signal, bound = [mpmath.mpf(value) for value in x], 0.0
    for stage in stages:
        if kind == "iir":
            signal, bound = elliptic(stage, signal, bound)
        else:
            signal, bound = windowed(stage, signal, bound)
    return signal, bound * (1 + 2.0**-20)


def default_elliptic(host_rate: float, stages: int) -> list[list[float]]:
    """The coefficients of the cascade that 150 dB asks for at the default passband, each the binary64 nearest
    its value at 100 digits."""
    passband = min(20000.0, 0.45 * host_rate)
    out = []
    for j in range(1, stages + 1):
        p = passband / (host_rate * 2.0 ** (stages - j + 1))
        order, _ = halfband_references.order(halfband_references.nome(p), 150.0)
        out.append([float(a) for a, _ in halfband_references.coefficient_references(p, order)])
    return out


def kaiser_taps(attenuation: float, transition: float) -> list[float]:
    """The taps of Kaiser's estimates for an attenuation and a transition, as keptone-math computes them."""
    half = kaiser_references.kaiser_half(attenuation, transition)
    return kaiser_references.binary64_taps(half, kaiser_references.kaiser_beta(attenuation))


def random_coefficient(randoms: object) -> float:
    """A coefficient in (0, 1): uniform, or near 1, or near 0."""
    pick = next(randoms) % 8
    if pick == 0:
        return 1.0 - 2.0 ** -(1 + next(randoms) % 10)
    if pick == 1:
        return 2.0 ** -(1 + next(randoms) % 40)
    while True:
        a = uniform(randoms, 0.0, 1.0)
        if a > 0.0:
            return a


def random_taps(randoms: object) -> list[float]:
    """Taps h_0 = 1/2 and odd ones that fall as 1/(pi j) times a random factor, d odd."""
    half = (1, 3, 5, 11, 31, 61)[next(randoms) % 6]
    signs = [0.0 if j % 2 == 0 else (-1.0) ** ((j - 1) // 2) for j in range(1, half + 1)]
    return [0.5] + [
        sign * uniform(randoms, 0.0, 1.0) / (3.14159 * j) if sign else 0.0 for j, sign in enumerate(signs, 1)
    ]


def cases() -> list[tuple[str, list[list[float]], int, int, int]]:
    """The cases: kind, stages, input length, input kind and seed."""
    randoms = splitmix64(0x7265_7361_6D70)
    out = []
    for rate, stages in ((44100.0, 1), (44100.0, 2), (48000.0, 2), (96000.0, 1), (192000.0, 3)):
        designed = default_elliptic(rate, stages)
        out.extend(("iir", designed, 512, kind, next(randoms)) for kind in range(4))
    for transition, attenuation in ((0.05, 152.0), (0.0833, 152.0), (0.292, 152.0), (0.396, 156.0), (0.25, 60.0)):
        designed = [kaiser_taps(attenuation, transition)]
        out.extend(("fir", designed, 512, kind, next(randoms)) for kind in range(4))
    out.append(("fir", [kaiser_taps(152.0, 0.45), kaiser_taps(152.0, 0.05)], 1024, 0, next(randoms)))
    for _ in range(24):
        stages = 1 + next(randoms) % 3
        drawn = [[random_coefficient(randoms) for _ in range(1 + next(randoms) % 12)] for _ in range(stages)]
        out.append(("iir", drawn, 64 << (next(randoms) % 4), next(randoms) % 4, next(randoms)))
    for _ in range(16):
        stages = 1 + next(randoms) % 3
        drawn = [random_taps(randoms) for _ in range(stages)]
        out.append(("fir", drawn, 64 << (next(randoms) % 4), next(randoms) % 4, next(randoms)))
    return out


def main() -> int:
    """Write the references."""
    out = [HEADER]
    with mpmath.workdps(DIGITS):
        for kind, stages, length, input_kind, seed in cases():
            outputs, bound = run(kind, stages, inputs(input_kind, length, seed))
            out.append(f"case {kind} {len(stages)} {length} {input_kind} {seed}\n")
            out.extend("stage " + line(stage) + "\n" for stage in stages)
            out.append("bound " + line([bound]) + "\n")
            out.extend("output " + line(list(double_double(y))) + "\n" for y in outputs)
    OUTPUT.write_text("".join(out), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}, {len(out) - 1} lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())

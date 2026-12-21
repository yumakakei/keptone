#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the droop equaliser's fit for keptone-math's tests.

    python3 scripts/droop_references.py

The equaliser's target in nepers (docs/math/10-antialiasing.md §10.7) is the soft minimum
L(t) = min(b, C') + w (ln(1 + e^-8) - ln(1 + e^-y)), b = -r ln sinc t, C' = C ln 10/20, w = C'/8 and
y = |C' - b|/w, which this script computes at 60 digits with mpmath, below the cap as b - w ln(1 + k(e^(b/w) - 1)),
k = e^-8/(1 + e^-8), the same function, free of the cancellation that the first form meets where the cap lies far
above b; above the passband p the function fitted is L(p + (1/2 - p) s(x)), x = (t - p)/(1/2 - p),
s(x) = 93/128 - V(1 - x), V(y) = (35/32)y^2 - (35/64)y^4 + (7/32)y^6 - (5/128)y^8, exactly. It writes
crates/keptone-math/tests/data/droop.txt: lines "target" with r in decimal and C, t and L as a double-double, for
orders 1 to 3, caps from the least subnormal binary64 to the largest finite one, and points from 0 to 1/2, those
about the cap's knee among them; lines "fitted" with r, p, C, t and the function fitted above the passband; lines
"dct" with N and the N + 1 values, random, of a DCT-I, and "coefficient" with N, k and its exact c_k as a
double-double; and, for 22 designs, a line "design" with its number, r, p and C, and lines "dense" with its number,
i, and L and its second derivative in omega = 2 pi t at t = min(p, 1/2)(i/128), the points as binary64 computes
them, each as a double-double: L'' = sigma b'' - sigma (1 - sigma) b'^2/w, sigma = 1/(1 + e^-z) and
z = (C' - b)/w, b' = r(1/omega - cot(omega/2)/2) and b'' = r(-1/omega^2 + 1/(4 sin^2(omega/2))), 0 and r/12 at
omega = 0; and lines "knee" with r, p, C, and the point of [0, p] where |L''| is largest and L'' there, for caps
whose knee lies at the middle of the passband, where |L''| comes nearest the bound of MATH 10.7's check; for ten
series of coefficients c_k, eight drawn as fits' fall or larger and two of large c_0, lines "series" with the
coefficients, "tap" with the exact taps h_n of H = exp(c_0 + 2 sum c_k z^-k), h_0 = e^(c_0) and
n h_n = sum 2k c_k h_(n - k), and "tail" with the exact sum of |h_n| over n > M, the taps taken on until they fall
below 10^-45 of the largest; and for five filters of random taps, lines "filter" with the taps and "response" with t
and sum h_n e^(-2 pi i n t) at eleven frequencies. Every binary64 is in hexadecimal.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, neighbours, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "droop.txt"
DENSE = 128
DIGITS = 60

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/droop_references.py with mpmath; do not edit.
# target, r in decimal, C, t, L (high, low); fitted, r in decimal, p, C, t, T (high, low); dct, N in decimal and
# the N + 1 values; coefficient, N and k in decimal, c_k (high, low); design, its number and r in decimal, p, C;
# dense, the design's number and i in decimal, L (high, low) and L'' (high, low); knee, r in decimal, p, C, t and
# L'' (high, low); series, its number in decimal and c_0 ... c_N; tap, the series' number and n in decimal and h_n
# (high, low); tail, the series' number and M in decimal and the sum of |h_n| over n > M (high, low); filter, its
# number in decimal and its taps; response, the filter's number in decimal, t and H (real high, low, imaginary
# high, low): binary64 bits in hexadecimal.
"""

# The defaults' passband, min(20 kHz, 0.45 fs), at a host's rate, as binary64 computes it.
HOSTS = (44100.0, 48000.0, 96000.0, 192000.0)


def target(t: mpmath.mpf, r: int, cap: float) -> mpmath.mpf:
    """L(t) in nepers for the order r and the cap C decibels."""
    with mpmath.workdps(DIGITS):
        t = mpmath.mpf(t)
        cn = mpmath.mpf(cap) * mpmath.log(10) / 20
        w = cn / 8
        b = boost(t, r)
        if b <= cn:
            knee = mpmath.exp(-8) / (1 + mpmath.exp(-8))
            return +(b - w * mpmath.log1p(knee * mpmath.expm1(b / w)))
        soft = mpmath.log1p(mpmath.exp(-8))
        return +(cn + w * (soft - mpmath.log1p(mpmath.exp(-(b - cn) / w))))


def boost(t: mpmath.mpf, r: int) -> mpmath.mpf:
    """b = -r ln sinc t."""
    if t == 0:
        return mpmath.mpf(0)
    return -r * mpmath.log(mpmath.sinpi(t) / (mpmath.pi * t))


def curvature(t: mpmath.mpf, r: int, cap: float) -> mpmath.mpf:
    """L'' in omega = 2 pi t."""
    with mpmath.workdps(DIGITS):
        t = mpmath.mpf(t)
        omega = 2 * mpmath.pi * t
        if t == 0:
            slope, bend = mpmath.mpf(0), mpmath.mpf(r) / 12
        else:
            slope = r * (1 / omega - mpmath.cot(omega / 2) / 2)
            bend = r * (-1 / omega**2 + 1 / (4 * mpmath.sin(omega / 2) ** 2))
        cn = mpmath.mpf(cap) * mpmath.log(10) / 20
        w = cn / 8
        z = (cn - boost(t, r)) / w
        sigma = 1 / (1 + mpmath.exp(-z))
        return +(sigma * bend - sigma * (1 - sigma) * slope**2 / w)


def flattened(t: float, p: float, r: int, cap: float) -> mpmath.mpf:
    """The function fitted above the passband p."""
    with mpmath.workdps(DIGITS):
        top, span = mpmath.mpf(p), mpmath.mpf(0.5) - mpmath.mpf(p)
        y = 1 - (mpmath.mpf(t) - top) / span
        v = mpmath.mpf(35) / 32 * y**2 - mpmath.mpf(35) / 64 * y**4 + mpmath.mpf(7) / 32 * y**6
        v -= mpmath.mpf(5) / 128 * y**8
        return target(top + span * (mpmath.mpf(93) / 128 - v), r, cap)


def knee(r: int, cap: float) -> list[float]:
    """The binary64 points nearest where b reaches C', and two on either side, where it does below 1/2."""
    with mpmath.workdps(DIGITS):
        cn = mpmath.mpf(cap) * mpmath.log(10) / 20
        if not 0 < cn < boost(mpmath.mpf(0.5), r):
            return []
        low, high = mpmath.mpf(0), mpmath.mpf(0.5)
        for _ in range(200):
            middle = (low + high) / 2
            if boost(middle, r) < cn:
                low = middle
            else:
                high = middle
        return [x for x in neighbours(float(low), 2) if 0 <= x <= 0.5]


def designs() -> list[tuple[int, float, float]]:
    """r, p and C of the designs whose passbands the dense lines cover."""
    out = []
    for m in (1.0, 2.0, 4.0):
        out += [(2, min(20000.0, 0.45 * fs) / (fs * m), 6.0) for fs in HOSTS]
    out += [(1, min(20000.0, 0.45 * 44100.0) / 44100.0, 6.0), (1, 20000.0 / 96000.0, 6.0)]
    out += [(2, 20000.0 / 96000.0, cap) for cap in (0.01, 1e-6, 20.0, 100.0, 1e300)]
    out += [(2, 30000.0 / 44100.0, 6.0), (2, 22000.0 / 44100.0, 6.0), (2, 1.0 / 192000.0, 6.0)]
    return out


def knees() -> list[tuple[int, float, float]]:
    """r, p and C of the targets whose knee, where b reaches C', lies at the middle of the passband p."""
    out = []
    for r in (1, 2, 3):
        for p in (1.0 / 192000.0, 1e-3, 0.05, 20000.0 / 96000.0, 0.45):
            with mpmath.workdps(DIGITS):
                out.append((r, p, float(boost(mpmath.mpf(p) / 2, r) * 20 / mpmath.log(10))))
    return out


def steepest(r: int, p: float, cap: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The point of [0, p] where |L''| is largest, and L'' there: a grid of 4096 points refined by golden sections
    about its largest."""
    with mpmath.workdps(DIGITS):
        top, size = mpmath.mpf(p), 4096
        values = [abs(curvature(top * j / size, r, cap)) for j in range(size + 1)]
        best = max(range(size + 1), key=lambda j: values[j])
        low, high = top * max(best - 1, 0) / size, top * min(best + 1, size) / size
        golden = (mpmath.sqrt(5) - 1) / 2
        for _ in range(100):
            left, right = high - golden * (high - low), low + golden * (high - low)
            if abs(curvature(left, r, cap)) > abs(curvature(right, r, cap)):
                high = right
            else:
                low = left
        middle = (low + high) / 2
        return middle, curvature(middle, r, cap)


def exact_taps(coefficients: list[float], count: int) -> list[mpmath.mpf]:
    """h_0 ... h_(count - 1) of H = exp(c_0 + 2 sum c_k z^-k): h_0 = e^(c_0) and n h_n = sum 2k c_k h_(n - k)."""
    with mpmath.workdps(DIGITS):
        c = [mpmath.mpf(x) for x in coefficients]
        h = [mpmath.exp(c[0])]
        for n in range(1, count):
            h.append(sum(2 * k * c[k] * h[n - k] for k in range(1, min(n, len(c) - 1) + 1)) / n)
        return h


def exact_tail(coefficients: list[float], last: int) -> mpmath.mpf:
    """The sum of |h_n| over n > last, the taps taken on until N + 8 in a row lie below 10^-45 of the largest."""
    with mpmath.workdps(DIGITS):
        c = [mpmath.mpf(x) for x in coefficients]
        terms = len(c) - 1
        h = [mpmath.exp(c[0])]
        largest, quiet, total = abs(h[0]), 0, mpmath.mpf(0)
        for n in range(1, 50000):
            value = sum(2 * k * c[k] * h[n - k] for k in range(1, min(n, terms) + 1)) / n
            h.append(value)
            largest = max(largest, abs(value))
            if n > last:
                total += abs(value)
            quiet = quiet + 1 if abs(value) < mpmath.mpf(10) ** -45 * largest else 0
            if n > last and quiet > terms + 8:
                return +total
        raise ValueError("the taps did not fall away")


def exact_response(taps: list[float], turns: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The sum of h_n e^(-2 pi i n t), as (real, imaginary)."""
    with mpmath.workdps(DIGITS):
        t = mpmath.mpf(turns)
        real = sum(mpmath.mpf(h) * mpmath.cospi(2 * n * t) for n, h in enumerate(taps))
        imaginary = -sum(mpmath.mpf(h) * mpmath.sinpi(2 * n * t) for n, h in enumerate(taps))
        return +real, +imaginary


def drawn_series(randoms: object, terms: int, size: float) -> list[float]:
    """c_0 uniform on [-1, 1), and c_k on [-size/k^2, size/k^2), as fits' coefficients fall."""
    return [uniform(randoms, -1.0, 1.0)] + [uniform(randoms, -size, size) / (k * k) for k in range(1, terms + 1)]


def series_lines(randoms: object) -> list[str]:
    """The lines of ten series of coefficients, their exact taps and the sums of those left out: eight drawn, and two
    of large c_0, whose exponential's rounding grows with it."""
    series = [drawn_series(randoms, terms, 0.6) for terms in (0, 1, 2, 8, 16, 64)]
    series += [[uniform(randoms, -2.0, 2.0) for _ in range(5)], drawn_series(randoms, 8, 3.0)]
    series += [[25.3, 0.3, -0.1, 0.05], [-30.7, 0.2, 0.1]]
    out = []
    for number, c in enumerate(series):
        out.append(f"series {number} " + line(c) + "\n")
        count = 3 * (len(c) - 1) + 24
        out.extend(
            f"tap {number} {n} " + line(list(double_double(h))) + "\n" for n, h in enumerate(exact_taps(c, count))
        )
        lasts = sorted({0, len(c) - 1, 2 * (len(c) - 1) + 5, count - 1})
        out.extend(f"tail {number} {last} " + line(list(double_double(exact_tail(c, last)))) + "\n" for last in lasts)
    return out


def filter_lines(randoms: object) -> list[str]:
    """The lines of five filters of random taps and their exact responses at eleven frequencies."""
    out = []
    for number, length in enumerate((1, 2, 7, 31, 200)):
        taps = [uniform(randoms, -1.0, 1.0) / (n + 1) for n in range(length)]
        out.append(f"filter {number} " + line(taps) + "\n")
        for turns in (0.0, 0.01, 0.1, 0.25 - 2.0**-40, 0.25, 0.3, 0.49, 0.5, -0.2, 1.7, 37.25):
            real, imaginary = exact_response(taps, turns)
            out.append(f"response {number} " + line([turns, *double_double(real), *double_double(imaginary)]) + "\n")
    return out


def main() -> int:
    """Write the references."""
    randoms = splitmix64(0x64726F6F70)
    out = [HEADER]
    caps = [6.0, 1.0, 0.01, 1e-6, 20.0, 100.0, 1e300, 1e-300, 1e-310, 1.7976931348623157e308]
    caps += [abs(binades(randoms, -40, 20)) for _ in range(20)]
    fixed = [0.0, 2.0**-1074, 1e-300, 1e-8, 2.0**-30, 0.01, 0.1, 0.25, 0.45, 0.5, 0.5 - 2.0**-54]
    for r in (1, 2, 3):
        for cap in caps:
            points = fixed + knee(r, cap) + [uniform(randoms, 0.0, 0.5) for _ in range(12)]
            for t in points:
                high, low = double_double(target(mpmath.mpf(t), r, cap))
                out.append(f"target {r} " + line([cap, t, high, low]) + "\n")
    for r, p, cap in designs():
        if p >= 0.5:
            continue
        above = [p + (0.5 - p) / 2, 0.5] + [x for x in neighbours(p, 1) if x > p]
        above += [uniform(randoms, p, 0.5) for _ in range(8)]
        for t in above:
            high, low = double_double(flattened(t, p, r, cap))
            out.append(f"fitted {r} " + line([p, cap, t, high, low]) + "\n")
    for n in (1, 2, 4, 8, 16, 64, 256):
        values = [uniform(randoms, -1.0, 1.0) for _ in range(n + 1)]
        out.append(f"dct {n} " + line(values) + "\n")
        with mpmath.workdps(DIGITS):
            for k in range(n + 1):
                total = sum(
                    (mpmath.mpf(1) / 2 if j in (0, n) else 1) * mpmath.mpf(v) * mpmath.cospi(mpmath.mpf(j * k) / n)
                    for j, v in enumerate(values)
                )
                c = total / (2 * n) if k == n else total / n
                out.append(f"coefficient {n} {k} " + line(list(double_double(c))) + "\n")
    for number, (r, p, cap) in enumerate(designs()):
        out.append(f"design {number} {r} " + line([p, cap]) + "\n")
        top = min(p, 0.5)
        for i in range(DENSE + 1):
            t = top * (i / DENSE)
            numbers = [*double_double(target(mpmath.mpf(t), r, cap)), *double_double(curvature(mpmath.mpf(t), r, cap))]
            out.append(f"dense {number} {i} " + line(numbers) + "\n")
    for r, p, cap in knees():
        t, second = steepest(r, p, cap)
        out.append(f"knee {r} " + line([p, cap, float(t), *double_double(second)]) + "\n")
    out += series_lines(randoms)
    out += filter_lines(randoms)
    OUTPUT.write_text("".join(out), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}, {len(out) - 1} lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())

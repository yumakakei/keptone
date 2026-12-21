#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the decimators' Kaiser-windowed halfbands for keptone-math's tests.

    python3 scripts/kaiser_references.py

A Kaiser-windowed halfband of 2d + 1 taps and window beta has h_0 = 1/2, 0 at every other even n, and at odd n h_n =
sin(pi n/2)/(pi n) I_0(beta sqrt(1 - (n/d)^2))/I_0(beta) (docs/MATH.md §11.2). This script computes those taps at 60
digits with mpmath's I_0, for designed pairs of d and beta -- d from 1 to 4999, beta from 0 and the least subnormal to
713.9, just below where I_0(beta) leaves binary64 at about 713.99 -- and for random ones, at the first odd taps, the
last, the middle one and random ones. And for halfbands of Kaiser's estimates of d and beta at attenuations from 20 to
262 dB, the defaults' stages among them, and random ones, it computes the taps as keptone-math does in binary64, whose
operations Python's floats round alike, and their stopband's largest magnitude at 30 digits, from a grid of 40 points a
tap refined by golden sections about its four largest. It writes crates/keptone-math/tests/data/kaiser.txt: lines "tap"
with d and n in decimal and beta and h_n as a double-double, and lines "peak" with d in decimal, the passband p in
cycles per sample, beta, the largest magnitude as a double-double and the taps' sum in order, by which the tests know
that their taps are these; and the response of the first ten of those halfbands at fourteen frequencies, e^(-2 pi i t d)
sum c_k cos 2 pi k t with c_0 = h_0 and c_k = 2 h_k, at 30 digits, lines "response" with d in decimal, t, beta and the
real and imaginary parts as double-doubles; and the points of the stopband's bound, the lambda = -4 S sin^2(i pi/(2J))
of point i of J = 8d, for counts up to the largest that the bound takes, at the first points, the middle ones, the last
ones and random ones, and S from 2^-1074 to sin^2(pi/4) taken up by 8u, at 60 digits, lines "point" with J and i in
decimal, S, lambda as a double-double, the term whose rounding places the point (|lambda| up to i = J/2, 4 S
sin^2((J - i) pi/(2J)) beyond) and |d lambda/d psi| = 2 S sin(i pi/J); every binary64 in hexadecimal.
"""

import math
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
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/kaiser_references.py with mpmath; do not edit.
# tap, d and n in decimal, beta and h_n (high, low); peak, d in decimal, p, beta, the stopband's largest magnitude
# (high, low) and the taps' sum; response, d in decimal, t, beta and H (real high, low, imaginary high, low); point,
# J and i in decimal, S, lambda (high, low), the term that places the point and |d lambda/d psi|: binary64 bits in
# hexadecimal.
"""

# Rust's FRAC_1_PI, the binary64 nearest 1/pi, and 2^-56, where the binary64 taps' series ends.
FRAC_1_PI = float.fromhex("0x1.45f306dc9c883p-2")
TINY = 2.0**-56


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


def two_sum(a: float, b: float) -> tuple[float, float]:
    """a + b as the rounded sum and its error, Knuth's two-sum."""
    s = a + b
    a_part = s - b
    b_part = s - a_part
    return s, (a - a_part) + (b - b_part)


def bessel_i0(q: float) -> float:
    """I_0(2 sqrt q) as keptone-math's kaiser::taps sums it, in binary64."""
    total, low, term, j = 1.0, 0.0, 1.0, 1.0
    while True:
        term *= q / (j * j)
        total, error = two_sum(total, term)
        low += error
        following = j + 1.0
        if term <= TINY * total and 2.0 * q <= following * following:
            return total + low
        j = following


def binary64_taps(half: int, beta: float) -> list[float]:
    """keptone-math's kaiser::taps(d, beta), operation for operation in binary64."""
    norm = bessel_i0(0.25 * (beta * beta))
    scale = beta / (2.0 * float(half))
    square = scale * scale
    out = [0.5]
    for n in range(1, half + 1):
        if n % 2 == 0:
            out.append(0.0)
            continue
        h = bessel_i0(square * float((half - n) * (half + n))) / norm * FRAC_1_PI / float(n)
        out.append(h if n % 4 == 1 else -h)
    return out


def plain_sum(values: list[float]) -> float:
    """The values added from the first, each sum rounded, as Rust's iterator sums them; Python's own sum carries
    the roundings."""
    total = 0.0
    for value in values:
        total += value
    return total


def kaiser_beta(attenuation: float) -> float:
    """Kaiser's beta for an attenuation in decibels."""
    if attenuation > 50.0:
        return 0.1102 * (attenuation - 8.7)
    if attenuation >= 21.0:
        return 0.5842 * (attenuation - 21.0) ** 0.4 + 0.07886 * (attenuation - 21.0)
    return 0.0


def kaiser_half(attenuation: float, transition: float) -> int:
    """d of Kaiser's length, L = 2d + 1 one less than a multiple of 4 and at least 3."""
    length = max(3, math.ceil((attenuation - 7.95) / (2.285 * 2 * math.pi * transition) + 1))
    length += (7 - length % 4) % 4
    return (length - 1) // 2


def stopband_peak(taps: list[float], p: float) -> mpmath.mpf:
    """The largest |sum c_k cos k theta| over theta in [0, 2 pi p], c_0 = h_0 and c_k = 2 (-1)^k h_k, at 30
    digits: a grid of 40 points a tap, refined by golden sections about its four largest local maxima."""
    with mpmath.workdps(30):
        c = [mpmath.mpf(taps[0])] + [2 * mpmath.mpf(h) * (1 if k % 2 == 0 else -1) for k, h in enumerate(taps) if k]
        top = 2 * mpmath.pi * mpmath.mpf(p)

        def magnitude(theta: mpmath.mpf) -> mpmath.mpf:
            x = mpmath.cos(theta)
            b1 = b2 = mpmath.mpf(0)
            for ck in reversed(c[1:]):
                b1, b2 = ck + 2 * x * b1 - b2, b1
            return abs(c[0] + x * b1 - b2)

        size = 40 * len(taps)
        values = [magnitude(top * j / size) for j in range(size + 1)]
        peaks = [j for j in range(size + 1) if values[j] >= max(values[max(j - 1, 0)], values[min(j + 1, size)])]
        best = max(values)
        golden = (mpmath.sqrt(5) - 1) / 2
        for j in sorted(peaks, key=lambda j: -values[j])[:4]:
            a, b = top * max(j - 1, 0) / size, top * min(j + 1, size) / size
            for _ in range(80):
                left, right = b - golden * (b - a), a + golden * (b - a)
                if magnitude(left) > magnitude(right):
                    b = right
                else:
                    a = left
            best = max(best, magnitude((a + b) / 2))
        return +best


def stage_response(taps: list[float], turns: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """e^(-2 pi i t d) sum c_k cos 2 pi k t, c_0 = h_0 and c_k = 2 h_k, at 30 digits."""
    with mpmath.workdps(30):
        t = mpmath.mpf(turns)
        zero = mpmath.mpf(taps[0]) + sum(2 * mpmath.mpf(h) * mpmath.cospi(2 * k * t) for k, h in enumerate(taps) if k)
        angle = -2 * t * (len(taps) - 1)
        return +(zero * mpmath.cospi(angle)), +(zero * mpmath.sinpi(angle))


def frequencies(p: float) -> list[float]:
    """Where the references take a stage's response: its passband, the forms' switch at a quarter turn and either
    side of it, its stopband, and beyond a turn."""
    return [0.0, 0.01, p / 2, p, 0.25 - 2.0**-40, 0.25, 0.25 + 2.0**-40, 0.5 - p, 0.45, 0.5, -0.3, -0.25, 1.2, 37.25]


def peak_cases(randoms: object) -> list[tuple[int, float, float]]:
    """The halfbands whose stopbands the references measure: d, p and beta."""
    cases = [
        (101, 19845.0 / 88200.0, kaiser_beta(152.0)),
        (61, 20000.0 / 96000.0, kaiser_beta(152.0)),
        (19, 20000.0 / 192000.0, kaiser_beta(152.0)),
        (15, 20000.0 / 384000.0, kaiser_beta(156.0)),
        (179, 19845.0 / 88200.0, kaiser_beta(262.09179540382007)),
    ]
    for attenuation in (20.0, 60.0, 100.0, 150.0, 200.0):
        for p in (0.225, 0.2, 0.1, 0.05, 0.01, 0.24, 0.249):
            half = kaiser_half(attenuation, 0.5 - 2.0 * p)
            if half <= 400:
                cases.append((half, p, kaiser_beta(attenuation)))
    while len(cases) < 60:
        p, attenuation = uniform(randoms, 0.001, 0.249), uniform(randoms, 20.0, 250.0)
        half = kaiser_half(attenuation, 0.5 - 2.0 * p)
        if half <= 400:
            cases.append((half, p, kaiser_beta(attenuation)))
    return cases


# The counts of the bound's points, J = 8d: small ones, those of 4999 and 2^20 + 1 taps a half, and on to the largest
# that the bound takes, d = floor((2^52 - 8)/6); and the S of the points beside random ones: sin^2(pi/4) taken up by 8u,
# the bound's largest, and small ones down to the least subnormal, where the points' lambda underflow.
COUNTS = (8, 16, 24, 248, 8 * 4999, 8 * (2**20 + 1), 8 * 2**30, 8 * (2**49 + 3), 8 * ((2**52 - 8) // 6))
STOPS = (0.5 * (1 + 2.0**-50), 2.0**-900, 1e-300, 2.0**-1060, 2.0**-1074)


def points(randoms: object) -> list[str]:
    """The points' lines: for each count, its first four points, the three about its middle, its last four and six at
    random, each with an S of STOPS in turn or at random."""
    out = []
    stops = iter(STOPS * 200)
    for count in COUNTS:
        picks = {0, 1, 2, 3, count // 2 - 1, count // 2, count // 2 + 1, count - 3, count - 2, count - 1, count}
        picks |= {min(count, int(uniform(randoms, 0.0, count + 1.0))) for _ in range(6)}
        for i in sorted(picks):
            stop = next(stops) if i % 3 == 0 else uniform(randoms, 0.0, 0.5)
            with mpmath.workdps(60):
                big = mpmath.mpf(stop)
                lam = -4 * big * mpmath.sin(mpmath.pi * i / (2 * count)) ** 2
                beyond = 4 * big * mpmath.sin(mpmath.pi * (count - i) / (2 * count)) ** 2
                term = abs(lam) if 2 * i <= count else beyond
                slope = 2 * big * mpmath.sin(mpmath.pi * i / count)
                high, low = double_double(lam)
                out.append(f"point {count} {i} " + line([stop, high, low, float(term), float(abs(slope))]) + "\n")
    return out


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
    cases = peak_cases(randoms)
    for half, p, beta in cases:
        taps = binary64_taps(half, beta)
        high, low = double_double(stopband_peak(taps, p))
        out.append(f"peak {half} " + line([p, beta, high, low, plain_sum(taps)]) + "\n")
    for half, p, beta in cases[:10]:
        taps = binary64_taps(half, beta)
        for turns in frequencies(p):
            real, imaginary = stage_response(taps, turns)
            numbers = [turns, beta, *double_double(real), *double_double(imaginary)]
            out.append(f"response {half} " + line(numbers) + "\n")
    out += points(splitmix64(0x706F696E7473))
    OUTPUT.write_text("".join(out), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}, {len(out) - 1} lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())

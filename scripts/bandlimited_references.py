#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the band-limited residuals for keptone-math's tests.

    python3 scripts/bandlimited_references.py

The truncated powers band-limited to half the sampling rate, P_0(x) = 1/2 + S(x), P_1(x) = x/2 + x S(x) + cos(pi
x)/pi^2 and P_2(x) = x^2/4 + x^2 S(x)/2 + x cos(pi x)/(2 pi^2) + sin(pi x)/(2 pi^3), S(x) = Si(pi x)/pi, less the
truncated powers 1 (from x = 0 on), x_+ and x_+^2/2, are the residuals E_0, E_1 and E_2 that each part adds about a
discontinuity of its output (docs/MATH.md §10.10, §12.8). This script computes them at 60 digits: below |x| = 64
from mpmath's Si, through T = 1/2 - S(|x|), the forms cancelling at most four digits there, and from 64 on from A = 1
- z f(z) and D = 1 - z^2 g(z), z = pi |x|, which leave no cancellation, by mpmath's quadrature of their Laplace
integrals, A = int e^(-s) s^2/(z^2 + s^2) ds and D = int e^(-s) s^3/(z^2 + s^2) ds over [0, inf), checking the two
against each other from 16 to 64. It takes x at designed points, the switch at 16 among them, from the least
subnormal to the largest binary64, and at random ones, and writes lines "residual" with x and the three residuals as
double-doubles. And for reaches R and offsets phi it writes the residuals under Hann's window, w(x/R) E_m(x), at the
2R distances x of keptone-math's corrections as they form them in binary64, whose operations Python's floats round
alike: lines "correction" with R and j in decimal, phi, x and the three windowed residuals as double-doubles; every
binary64 in hexadecimal. The sample at a discontinuity, x = 0, takes the value after it. And from x = 16 on it writes
lines "series" with x and the sums of A's and D's asymptotic series, A z^2/2 and D z^2/6, as double-doubles, by the
same integrals.
"""

import math
import sys
from collections.abc import Iterator
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "bandlimited.txt"
mpmath.mp.dps = 60

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/bandlimited_references.py with mpmath; do not edit.
# residual, x and E_0, E_1, E_2 (each high, low); correction, R and j in decimal, phi, x and w(x/R) E_0, E_1, E_2
# (each high, low); series, x and A z^2/2, D z^2/6 (each high, low): binary64 bits in hexadecimal.
"""

# Below this |x|, the residuals come from Si; from it on, from the auxiliary functions' Laplace integrals.
SWITCH = 64
REACHES = (1, 2, 3, 8, 16, 17, 24)
WALKED = (0.0, -0.0, 2.0**-1074, 1e-300, 2.0**-53, 0.25, 0.5, 0.5 + 2.0**-53, 0.75, 1 - 2.0**-53)
APART = (1.0, 1.25, -0.25, -(2.0**-1074), 3.5, 1e3)


def from_si(y: mpmath.mpf) -> list[mpmath.mpf]:
    """E_0, E_1 and E_2 at y > 0 from Si, through T = 1/2 - S(y)."""
    pi = mpmath.pi
    t = mpmath.mpf(1) / 2 - mpmath.si(pi * y) / pi
    c, s = mpmath.cospi(y), mpmath.sinpi(y)
    return [-t, -y * t + c / pi**2, -(y**2 / 2) * t + y * c / (2 * pi**2) + s / (2 * pi**3)]


def laplace(z: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """A z^2 and D z^2 by their Laplace integrals, int e^(-s) s^2/(1 + (s/z)^2) ds and int e^(-s) s^3/(1 + (s/z)^2) ds
    over [0, inf), whose integrands z^2 leaves of the order of 1, so that the quadrature's test of its own error holds
    at any z: integrands of the order of z^-2 end it too early beyond z^2 = 10^60."""
    a = mpmath.quad(lambda s: mpmath.exp(-s) * s**2 / (1 + (s / z) ** 2), [0, 1, mpmath.inf])
    d = mpmath.quad(lambda s: mpmath.exp(-s) * s**3 / (1 + (s / z) ** 2), [0, 1, mpmath.inf])
    return a, d


def from_laplace(y: mpmath.mpf) -> list[mpmath.mpf]:
    """E_0, E_1 and E_2 at y > 0 from A and D by their Laplace integrals."""
    pi = mpmath.pi
    z = pi * y
    a, d = (value / z**2 for value in laplace(z))
    c, s = mpmath.cospi(y), mpmath.sinpi(y)
    return [
        -((1 - a) * c + (1 - d) * s / z) / (pi * z),
        (z * a * c - (1 - d) * s) / (pi**2 * z),
        (z * a * c + d * s) / (2 * pi**3),
    ]


CACHE: dict[float, list[mpmath.mpf]] = {}


def residuals(x: float) -> list[mpmath.mpf]:
    """E_0, E_1 and E_2 at x, x = 0 taking the value after the discontinuity: E_0 and E_2 odd and E_1 even."""
    y = abs(x)
    if y not in CACHE:
        if y == 0:
            CACHE[y] = [-mpmath.mpf(1) / 2, 1 / mpmath.pi**2, mpmath.mpf(0)]
        elif y < SWITCH:
            CACHE[y] = from_si(mpmath.mpf(y))
        else:
            CACHE[y] = from_laplace(mpmath.mpf(y))
    e0, e1, e2 = CACHE[y]
    return [-e0, e1, -e2] if x < 0 else [e0, e1, e2]


def check_forms() -> None:
    """The two forms against each other from 16 to 64, within 10^-45 of the residuals' scale there; and A z^2/2 and D
    z^2/6 from 1000 on between their asymptotic series' sums to the second and the third term, which bracket them, the
    series alternating with remainders below their first term left out and of its sign (DLMF 6.12), to within 10^-50,
    the quadrature's own precision."""
    for y in (16, 16.5, 23.25, 31.75, 48.125, 63.5):
        near, far = from_si(mpmath.mpf(y)), from_laplace(mpmath.mpf(y))
        for m in range(3):
            if abs(near[m] - far[m]) > mpmath.mpf(10) ** -45 / y:
                raise ValueError((y, m, near[m], far[m]))
    for y in (1e3, 1e10, 1e30, 1e100, 1e300, sys.float_info.max):
        z = mpmath.pi * mpmath.mpf(y)
        r = 1 / z**2
        a, d = laplace(z)
        for value, first, second in ((a / 2, 12, 360), (d / 6, 20, 840)):
            room = mpmath.mpf(10) ** -50
            if not 1 - first * r - room <= value <= 1 - first * r + second * r**2 + room:
                raise ValueError((y, value))


def designed() -> list[float]:
    """The designed points, each of both signs, 0 and -0 among them."""
    points = [2.0**-1074, 2.0**-1022, 1e-300, 2.0**-60, 2.0**-30, 1e-8, 1e-4, 0.01, 0.1, 0.25, 0.3, 0.5, 0.75, 0.9]
    points += [1 - 2.0**-53, 1.0, 1 + 2.0**-52, 1.25, 1.5]
    points += [k / 2 for k in range(4, 32)]
    points += [math.nextafter(16.0, 0.0), 16.0, math.nextafter(16.0, 32.0), 16.25, 16.5, 17.0, 17.5, 18.0, 20.0]
    points += [24.0, 31.5, 32.0, 48.0, 63.75, 64.0, 64.25, 100.0, 128.5, 1000.0, 1e4, 1e5, 1e6, 2.0**30 + 0.5]
    points += [1e10, 2.0**52 - 0.5, 2.0**52, 2.0**52 + 1, 2.0**53, 1e17, 1e30, 1e100, 1e200]
    points += [2.0**1000, 2.0**1015, 2.0**1020, 1.4e307, 2.0**1022, 1e308, sys.float_info.max]
    return [0.0, -0.0] + [sign * p for p in points for sign in (1, -1)]


def signed(randoms: Iterator[int], magnitude: float) -> float:
    """The magnitude with a random sign."""
    return magnitude if next(randoms) & 1 else -magnitude


def drawn() -> list[float]:
    """Random points: on either side of 16, across binades and across binary64's normal numbers."""
    randoms = splitmix64(0x7265736964756531)
    points = [signed(randoms, uniform(randoms, 0.0, 16.0)) for _ in range(400)]
    points += [signed(randoms, uniform(randoms, 16.0, 32.0)) for _ in range(200)]
    points += [binades(randoms, -40, 62) for _ in range(300)]
    points += [binades(randoms, -1022, 1023) for _ in range(100)]
    return points


def distances(reach: int, phi: float) -> list[float]:
    """The 2R distances of keptone-math's corrections, as they form them in binary64."""
    out = [0.0] * (2 * reach)
    if 0.0 <= phi < 1.0:
        for k in range(reach):
            out[reach - 1 - k] = -(phi + float(k))
        after = 1.0 - phi
        for k in range(reach):
            out[reach + k] = after + float(k)
    else:
        for j in range(2 * reach):
            out[j] = (float(j) + 1.0 - float(reach)) - phi
    return out


def window(x: float, reach: int) -> mpmath.mpf:
    """Hann's window at x/R, 0 at and beyond |x/R| = 1."""
    v = mpmath.mpf(x) / reach
    return (1 + mpmath.cospi(v)) / 2 if abs(v) < 1 else mpmath.mpf(0)


def corrections(reach: int, phi: float, entries: list[int]) -> list[str]:
    """The lines of the windowed residuals at the entries given."""
    lines = []
    xs = distances(reach, phi)
    for j in entries:
        x = xs[j]
        w = window(x, reach)
        values = [w * e for e in residuals(x)]
        numbers = [x, *(part for value in values for part in double_double(value))]
        lines.append(f"correction {reach} {j} {line([phi])} {line(numbers)}")
    return lines


def main() -> int:
    """Write the file."""
    check_forms()
    lines = []
    for x in designed() + drawn():
        values = residuals(x)
        lines.append("residual " + line([x, *(part for value in values for part in double_double(value))]))
    randoms = splitmix64(0x636F727265637431)
    phis = list(WALKED) + [uniform(randoms, 0.0, 1.0) for _ in range(3)]
    for reach in REACHES:
        for phi in phis + list(APART):
            lines += corrections(reach, phi, list(range(2 * reach)))
    big = 1000
    sampled = list(range(40)) + list(range(big - 20, big + 20)) + list(range(2 * big - 40, 2 * big))
    for phi in (0.3, 0.9999, uniform(randoms, 0.0, 1.0)):
        lines += corrections(big, phi, sampled)
    spots = [16.0, 16.25, 16.5, 17.0, 17.5, 18.0, 20.0, 24.0, 32.0, 64.0, 1e3, 1e6, 1e30]
    for y in spots + [uniform(randoms, 16.0, 24.0) for _ in range(50)]:
        z = mpmath.pi * mpmath.mpf(y)
        a, d = laplace(z)
        lines.append("series " + line([y, *double_double(a / 2), *double_double(d / 6)]))
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of ADAA-1, ADAA-2 and the derivatives of sinc for keptone-math's tests.

    python3 scripts/adaa_references.py

Computes with mpmath, the binary64 inputs taken as exact and sums of them formed exactly:

- ADAA-1 (docs/MATH.md §10.2): sinc(D) sin 2 pi (x + D/2), with x the phase at the previous sample and D the
  increment;
- ADAA-2 (§10.3): twice the second divided difference of F2(x) = -sin(2 pi x)/(4 pi^2) at x + D, x and x - P,
  P the increment before, as the difference of the first differences -cos pi (a + b) sinc(a - b)/(2 pi) over
  D + P, at a precision raised by the bits that difference cancels, and its limit, the derivative of the first
  difference, where D + P = 0;
- sinc'' and sinc''' (the expansion of §10.3), from their closed forms at a precision raised as u nears 0;

with mpmath's sinpi and cospi, which reduce their arguments exactly. The inputs are special points -- a still
phase, constant increments, a reversing phase, D + P on either side of the settings 2^-12, 2^-10 and 2^-8 of
adaa.tau2, large phases -- random inputs from SplitMix64 with fixed seeds, so that the files are the same every
time, and, last, increments up to binary64's largest, opposite and alike; and

- the triangular kernel of ADAA-2 (§10.3), the boxes' mean and the slopes' difference over 2 pi, and a part of
  a sample (§10.9), L (w sinc d sin 2 pi m - gamma L cos 2 pi m sinc'(d)/(2 pi)), both checked against mpmath's
  quadrature of the integrals they stand for, at their special points and random ones.

On each line are the inputs and the reference as a double-double, every number the 16 hexadecimal digits of its
binary64, in crates/keptone-math/tests/data/: adaa1.txt (x, D), adaa2.txt (x, D, P), sinc_derivatives.txt
(u, sinc'' u, sinc''' u), triangular.txt (x, D, P) and parts.txt (m, d, L, w, gamma).
"""

import math
import sys
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, neighbours, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "crates" / "keptone-math" / "tests" / "data"
THRESHOLDS = (2.0**-12, 2.0**-10, 2.0**-8)
PHASES = (0.0, 0.1, 0.25, 0.375, -0.3, 0.5, 0.75, 1.0e6 + 0.125, -12.3456)
EXTREMES = (2.0**52 - 0.5, 2.0**60, 1.0e154, 1.0e300, sys.float_info.max)
GUARD = 160

# The head of each file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/adaa_references.py with mpmath; do not edit.
"""


def span(*values: float) -> int:
    """The bits that hold every sum of the values exactly, and a guard."""
    exponents = [math.frexp(v)[1] for v in values if v != 0]
    if not exponents:
        return GUARD
    return max(exponents) - min(exponents) + 53 + GUARD


def sinc(v: mpmath.mpf) -> mpmath.mpf:
    """sinc v = sin(pi v)/(pi v), sinc 0 = 1."""
    return mpmath.mpf(1) if v == 0 else mpmath.sinpi(v) / (mpmath.pi * v)


def adaa1(x: float, delta: float) -> mpmath.mpf:
    """sinc(D) sin 2 pi (x + D/2) = sinc(D) sinpi(2x + D)."""
    with mpmath.workprec(span(x, delta)):
        xs, d = mpmath.mpf(x), mpmath.mpf(delta)
        return +(sinc(d) * mpmath.sinpi(2 * xs + d))


def adaa2(x: float, delta: float, previous: float) -> mpmath.mpf:
    """2 F2[x + D, x, x - P], or 2 dF2[a, b]/da at a = x + D where D + P = 0."""
    exact = span(x, delta, previous)
    with mpmath.workprec(exact):
        xs, d1, d2 = mpmath.mpf(x), mpmath.mpf(delta), mpmath.mpf(previous)
        h = d1 + d2
    if h == 0:
        d = d1
        cancelled = 2 * max(0, -math.frexp(delta)[1]) if delta != 0 else 0
        with mpmath.workprec(exact + cancelled):
            prime = mpmath.mpf(0) if d == 0 else (mpmath.cospi(d) - sinc(d)) / d
            return +(mpmath.sinpi(2 * xs + d) * sinc(d) - mpmath.cospi(2 * xs + d) * prime / mpmath.pi)
    with mpmath.workprec(exact + max(0, -int(mpmath.floor(mpmath.log(abs(h), 2))))):
        later = mpmath.cospi(2 * xs + d1) * sinc(d1)
        earlier = mpmath.cospi(2 * xs - d2) * sinc(d2)
        return +((earlier - later) / (mpmath.pi * h))


def lost(v: float) -> int:
    """The bits that sinc'(v) = (cos pi v - sinc v)/v cancels near 0: about twice v's binade below 1."""
    return 2 * max(0, -math.frexp(v)[1]) if v != 0 else 0


def sinc_prime(v: mpmath.mpf) -> mpmath.mpf:
    """sinc' v = (cos pi v - sinc v)/v, sinc' 0 = 0, at the working precision."""
    return mpmath.mpf(0) if v == 0 else (mpmath.cospi(v) - sinc(v)) / v


def triangular(x: float, delta: float, previous: float) -> mpmath.mpf:
    """The tent about x of the sides D and P (MATH 10.3): the boxes' mean and the slopes' difference over 2 pi."""
    with mpmath.workprec(span(x, delta, previous) + max(lost(delta), lost(previous))):
        xs, d, p = mpmath.mpf(x), mpmath.mpf(delta), mpmath.mpf(previous)
        later, earlier = 2 * xs + d, 2 * xs - p
        boxes = sinc(p) * mpmath.sinpi(earlier) + sinc(d) * mpmath.sinpi(later)
        slopes = mpmath.cospi(later) * sinc_prime(d) - mpmath.cospi(earlier) * sinc_prime(p)
        return +(boxes / 2 + slopes / (2 * mpmath.pi))


def part(midpoint: float, increment: float, length: float, weight: float, slope: float) -> mpmath.mpf:
    """A part of a sample (MATH 10.9): L (w sinc d sin 2 pi m - gamma L cos 2 pi m sinc'(d)/(2 pi))."""
    with mpmath.workprec(span(midpoint, increment, length, weight, slope) + lost(increment)):
        m, d, span_, w, b = (mpmath.mpf(v) for v in (midpoint, increment, length, weight, slope))
        correction = b * span_ * mpmath.cospi(2 * m) * sinc_prime(d) / (2 * mpmath.pi)
        return +(span_ * (w * sinc(d) * mpmath.sinpi(2 * m) - correction))


def tent(x: float, delta: float, previous: float) -> mpmath.mpf:
    """The triangular kernel's integral by mpmath's quadrature, at 30 digits."""

    def integrand(t: mpmath.mpf) -> mpmath.mpf:
        return (1 - abs(t)) * mpmath.sinpi(2 * (x + t * (delta if t >= 0 else previous)))

    return mpmath.quad(integrand, [-1, 0, 1])


def weighted(midpoint: float, increment: float, length: float, weight: float, slope: float) -> mpmath.mpf:
    """A part's integral by mpmath's quadrature, at 30 digits."""

    def integrand(s: mpmath.mpf) -> mpmath.mpf:
        return (weight + slope * s) * mpmath.sinpi(2 * (midpoint + s * increment / length))

    return mpmath.quad(integrand, [-length / 2, length / 2])


def check_against_quadrature() -> None:
    """The closed forms against mpmath's quadrature of the integrals they stand for, a few of each."""
    with mpmath.workdps(30):
        tolerance = mpmath.mpf(10) ** -25
        for row in ((0.25, 0.3, -0.1), (-0.3, 0.5, 0.5), (0.7, 1.5, -0.25), (0.1, 0.01, 0.02)):
            error = abs(tent(*row) - triangular(*row))
            if error > tolerance:
                raise ValueError(f"the triangular kernel at {row} errs {error} from its integral")
        for row in ((0.1, 0.3, 0.4, 0.7, -1.0), (-0.4, 1.7, 0.6, 0.2, 0.5), (0.25, 0.02, 1.0, 0.5, 1.0)):
            error = abs(weighted(*row) - part(*row))
            if error > tolerance:
                raise ValueError(f"a part at {row} errs {error} from its integral")
    # Where beta is negative and the sample long, Theta moves fast near pi, where 1 - beta cos Theta is least, and
    # the quadrature takes 50 digits to reach the tolerance.
    with mpmath.workdps(50):
        tolerance = mpmath.mpf(10) ** -25
        for row in ((0.05, 0.1, 0.5), (-0.16, 0.19, 0.8), (0.48, 0.064, 0.95), (0.33, 0.87, -0.8), (0.1, 1e-6, 0.3)):
            box, slope = kepler_side(*row)
            later, average = feedback_sides(*row)
            error = max(abs(box - average), abs(box / 2 + slope / (2 * mpmath.pi) - later))
            if error > tolerance:
                raise ValueError(f"a feedback stage's side at {row} errs {error} from its integrals")


def kepler_side(midpoint: float, increment: float, beta: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """A feedback stage's box and slope over a sample (MATH 10.8), sigma = 2 pi midpoint and delta = pi increment
    the half-sum and half-difference of its two Thetas: B = S(d)(sin s - (beta/2) sin 2s cos d)/D and
    C = (pi/(2 D^2))(2 cos s S'(d) - beta cos 2s S'(2d) + beta (1 - S(2d))/d - (beta^2/2) S(d)^2 sin d (cos s +
    cos 3s/3)), D = 1 - beta cos s S(d), at a precision raised by the bits that (1 - S(2d))/d cancels."""
    with mpmath.workprec(span(midpoint, increment, beta) + 2 * lost(increment)):
        s, d, b = 2 * mpmath.pi * mpmath.mpf(midpoint), mpmath.pi * mpmath.mpf(increment), mpmath.mpf(beta)
        small = mpmath.sin(d) / d if d != 0 else mpmath.mpf(1)
        double = mpmath.sin(2 * d) / (2 * d) if d != 0 else mpmath.mpf(1)
        prime = (mpmath.cos(d) - small) / d if d != 0 else mpmath.mpf(0)
        prime_double = (mpmath.cos(2 * d) - double) / (2 * d) if d != 0 else mpmath.mpf(0)
        lean = (1 - double) / d if d != 0 else mpmath.mpf(0)
        denominator = 1 - b * mpmath.cos(s) * small
        box = small * (mpmath.sin(s) - b / 2 * mpmath.sin(2 * s) * mpmath.cos(d)) / denominator
        bracket = 2 * mpmath.cos(s) * prime - b * mpmath.cos(2 * s) * prime_double + b * lean
        bracket -= b**2 / 2 * small**2 * mpmath.sin(d) * (mpmath.cos(s) + mpmath.cos(3 * s) / 3)
        return +box, +(mpmath.pi / (2 * denominator**2) * bracket)


def feedback_sides(midpoint: float, increment: float, beta: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The integral of (1 - t) sin Theta and the average of sin Theta over a sample on which Phi = Theta - beta sin
    Theta runs linearly between the two Thetas of kepler_side, by mpmath's quadrature, Theta found by bisection."""
    s, d, b = 2 * mpmath.pi * mpmath.mpf(midpoint), mpmath.pi * mpmath.mpf(increment), mpmath.mpf(beta)
    start, end = s - d, s + d
    phi_start, phi_end = start - b * mpmath.sin(start), end - b * mpmath.sin(end)

    def theta(t: mpmath.mpf) -> mpmath.mpf:
        target = phi_start + t * (phi_end - phi_start)
        low, high = min(start, end) - 2, max(start, end) + 2
        for _ in range(160):
            middle = (low + high) / 2
            low, high = (middle, high) if middle - b * mpmath.sin(middle) < target else (low, middle)
        return (low + high) / 2

    later = mpmath.quad(lambda t: (1 - t) * mpmath.sin(theta(t)), [0, mpmath.mpf(1) / 2, 1])
    average = mpmath.quad(lambda t: mpmath.sin(theta(t)), [0, mpmath.mpf(1) / 2, 1])
    return later, average


def sinc_derivatives(u: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """sinc'' u = pi^2 f''(pi u) and sinc''' u = pi^3 f'''(pi u), f(z) = sin z / z."""
    if u == 0:
        return -(mpmath.pi**2) / 3, mpmath.mpf(0)
    lost = 4 * max(0, -math.frexp(u)[1])
    with mpmath.workprec(GUARD + 53 + lost):
        v = mpmath.mpf(u)
        z = mpmath.pi * v
        sine, cosine = mpmath.sinpi(v), mpmath.cospi(v)
        second = (-(z**2) * sine - 2 * z * cosine + 2 * sine) / z**3
        third = (-(z**3) * cosine + 3 * z**2 * sine + 6 * z * cosine - 6 * sine) / z**4
        return +(mpmath.pi**2 * second), +(mpmath.pi**3 * third)


def first_order_inputs() -> list[tuple[float, float]]:
    """The special points of ADAA-1, then random ones: one phase in eight large."""
    increments = [0.0, 2.0**-1074, 1e-300, 2.0**-40, 2.0**-20, *neighbours(2.0**-6, 1), 0.01, 0.1, 0.25, 0.5]
    increments += [0.99, 1.0, 1.01, 1.5, 2.5, 10.3, 1000.37]
    special = [(x, s * d) for x in PHASES for d in increments for s in (1.0, -1.0)]
    randoms = splitmix64(0x61646161_31)
    out = []
    for _ in range(1500):
        large = next(randoms) % 8 == 0
        x = uniform(randoms, -1.0e6, 1.0e6) if large else uniform(randoms, -4.0, 4.0)
        out.append((x, binades(randoms, -40, 6)))
    return special + out + [(x, s * d) for x in PHASES for d in EXTREMES for s in (1.0, -1.0)]


def second_order_inputs() -> list[tuple[float, float, float]]:
    """The special points of ADAA-2, then random ones, a third of them with D + P near a threshold."""
    special = []
    constants = [0.0, 2.0**-1074, 1e-300, 2.0**-40, 2.0**-20, 1e-3, 0.01, 0.1, 0.25, 0.5, 1.0, 1.5, 3.7]
    for t in THRESHOLDS:
        constants += neighbours(t / 2, 2)
    special += [(x, s * d, s * d) for x in PHASES for d in constants for s in (1.0, -1.0)]
    gaps = [0.0, 1e-300, 1e-12, 1e-6, 2.0**-9, 0.01]
    for t in THRESHOLDS:
        gaps += [t * (1 - 2.0**-50), t, t * (1 + 2.0**-50)]
    for q in (2.0**-20, 0.3, 0.7, 1.25, 4.5):
        special += [(x, q, -q + e) for x in (0.1, -0.3, 1.0e6 + 0.125) for e in gaps]
    special += [(x, 2.0**-12, 3 * 2.0**-12) for x in PHASES] + [(x, 0.1, 0.3) for x in PHASES]
    special += [(x, 0.3, -0.1) for x in PHASES] + [(x, -0.25, 0.75) for x in PHASES]
    randoms = splitmix64(0x61646161_32)
    out = []
    for k in range(2800):
        large = next(randoms) % 8 == 0
        x = uniform(randoms, -1.0e6, 1.0e6) if large else uniform(randoms, -2.0, 2.0)
        delta = binades(randoms, -30, 2)
        if k % 3 == 0:
            out.append((x, delta, binades(randoms, -30, 2)))
            continue
        if k % 3 == 1:
            t = THRESHOLDS[next(randoms) % 3]
            h = t * 2.0 ** uniform(randoms, -2.0, 2.0)
        else:
            h = abs(binades(randoms, -60, -14))
        h = -h if next(randoms) & 1 else h
        out.append((x, delta, h - delta))
    return special + out + extreme_second_order_inputs()


def extreme_second_order_inputs() -> list[tuple[float, float, float]]:
    """Increments up to binary64's largest: opposite, so that h is small or 0 and the expansion's half-difference
    lies near the largest; and alike, so that h would pass it."""
    out = []
    for x in PHASES:
        for d in EXTREMES:
            for gap in (0.0, 2.0**-12, 0.1):
                out += [(x, d, -d + gap), (x, -d, d - gap)]
            out += [(x, d, d), (x, -d, -d), (x, d, 0.75 * d), (x, d, 0.3)]
    return out


def derivative_inputs() -> list[float]:
    """The special points of sinc'' and sinc''', the threshold 1/4 of their series among them, then random ones."""
    special = [0.0, 2.0**-1074, 1e-300, 1e-20, 1e-10, 1e-3, 0.1, 0.2, *neighbours(0.25, 2), 0.3, 0.5, 0.7]
    special += [1.0, 1.4303, 2.5, 7.0, 100.0, 1.0e6 + 0.5]
    randoms = splitmix64(0x61646161_33)
    return special + [-u for u in special] + [binades(randoms, -30, 7) for _ in range(400)]


def triangular_inputs() -> list[tuple[float, float, float]]:
    """The special points of the triangular kernel -- still, equal and differing increments, reversals, |D| at
    2^-6, 1/2, 2^60 and binary64's largest -- then random ones, a third with equal increments and a third
    reversing."""
    sizes = [0.0, 2.0**-1074, 2.0**-40, *neighbours(2.0**-6, 1), 0.1, *neighbours(0.5, 1), 1.0, 1.5, 3.7]
    sizes += list(EXTREMES)
    special = [(x, s * d, s * d) for x in PHASES for d in sizes for s in (1.0, -1.0)]
    special += [(x, d, -d) for x in PHASES for d in sizes]
    special += [(x, 0.3, -0.1) for x in PHASES] + [(x, 0.5, 2.0**-6) for x in PHASES]
    special += [(x, d, 0.25) for x in PHASES for d in EXTREMES]
    randoms = splitmix64(0x61646161_34)
    out = []
    for k in range(2400):
        large = next(randoms) % 8 == 0
        x = uniform(randoms, -1.0e6, 1.0e6) if large else uniform(randoms, -2.0, 2.0)
        delta = binades(randoms, -30, 6)
        previous = delta if k % 3 == 0 else -delta if k % 3 == 1 else binades(randoms, -30, 6)
        out.append((x, delta, previous))
    return special + out


def part_inputs() -> list[tuple[float, float, float, float, float]]:
    """The special points of a part -- the box (w 1, gamma 0), the triangular kernel's halves (w 1/2, gamma -1 and 1),
    parts short and whole, increments at 2^-6, 1/2, 2^60 and binary64's largest -- then random ones, the length in
    (0, 1], the weight in [0, 1] and the slope in [-1, 1]."""
    increments = [0.0, 2.0**-1074, 2.0**-40, *neighbours(2.0**-6, 1), 0.1, *neighbours(0.5, 1), 1.0, 2.5]
    increments += list(EXTREMES)
    shapes = ((1.0, 0.0), (0.5, -1.0), (0.5, 1.0), (0.0, 1.0))
    lengths = (2.0**-30, 0.25, 0.5, 1.0)
    special = [(m, d, length, w, b) for m in PHASES for d in increments for length in lengths for w, b in shapes]
    randoms = splitmix64(0x61646161_35)
    out = []
    for _ in range(2400):
        large = next(randoms) % 8 == 0
        m = uniform(randoms, -1.0e6, 1.0e6) if large else uniform(randoms, -1.0, 1.0)
        length = uniform(randoms, 0.0, 1.0) or 1.0
        out.append((m, binades(randoms, -30, 6), length, uniform(randoms, 0.0, 1.0), uniform(randoms, -1.0, 1.0)))
    return special + out


def kepler_side_inputs() -> list[tuple[float, float, float]]:
    """The special points of a feedback stage's side -- still, slow, a quarter turn on either side, half a turn and
    beyond a turn, beta 0, of both signs and near the cusp -- then random ones, and increments up to binary64's
    largest."""
    midpoints = (0.0, 0.1, 0.25, 0.375, -0.3, 0.5)
    increments = [0.0, 2.0**-1074, 1e-300, 2.0**-40, 2.0**-20, 0.01, *neighbours(0.25, 1), 0.1, 0.5, 1.0, 1.5]
    increments += [3.7, 64.3]
    betas = (0.0, 0.3, -0.3, 0.8, -0.8, 0.95, -0.95, 0.999, -0.999)
    special = [(m, s * u, b) for m in midpoints for u in increments for s in (1.0, -1.0) for b in betas]
    randoms = splitmix64(0x61646161_36)
    out = []
    for _ in range(2000):
        m = uniform(randoms, -0.5, 0.5)
        out.append((m, binades(randoms, -30, 6), uniform(randoms, -0.999, 0.999)))
    extreme = [(m, s * u, b) for m in midpoints for u in EXTREMES for s in (1.0, -1.0) for b in (0.5, -0.8)]
    return special + out + extreme


def write(name: str, header: str, lines: list[str]) -> None:
    """One reference file, its header naming the copyright holder and license as every file does."""
    (DATA / name).write_text(HEADER + f"# {header}\n" + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} references to {(DATA / name).relative_to(ROOT)}")


def main() -> int:
    """Write the three files."""
    DATA.mkdir(parents=True, exist_ok=True)
    lines = [line([x, d, *double_double(adaa1(x, d))]) for x, d in first_order_inputs()]
    write("adaa1.txt", "x, D, ADAA-1 (high, low): binary64 bits in hexadecimal.", lines)
    lines = [line([x, d, p, *double_double(adaa2(x, d, p))]) for x, d, p in second_order_inputs()]
    write("adaa2.txt", "x, D, P, ADAA-2 (high, low): binary64 bits in hexadecimal.", lines)
    lines = []
    for u in derivative_inputs():
        second, third = sinc_derivatives(u)
        lines.append(line([u, *double_double(second), *double_double(third)]))
    write(
        "sinc_derivatives.txt", "u, sinc'' u (high, low), sinc''' u (high, low): binary64 bits in hexadecimal.", lines
    )
    check_against_quadrature()
    lines = [line([x, d, p, *double_double(triangular(x, d, p))]) for x, d, p in triangular_inputs()]
    write("triangular.txt", "x, D, P, the triangular kernel (high, low): binary64 bits in hexadecimal.", lines)
    lines = [line([*row, *double_double(part(*row))]) for row in part_inputs()]
    write("parts.txt", "m, d, L, w, gamma, the part (high, low): binary64 bits in hexadecimal.", lines)
    lines = []
    for row in kepler_side_inputs():
        box, slope = kepler_side(*row)
        lines.append(line([*row, *double_double(box), *double_double(slope)]))
    write(
        "kepler_sides.txt",
        "midpoint, increment, beta, the box (high, low), the slope (high, low): binary64 bits in hexadecimal.",
        lines,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())

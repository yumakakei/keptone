#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of the decimators' elliptic halfbands for keptone-math's tests.

    python3 scripts/halfband_references.py

A stage that passes [0, p] cycles per input sample and stops [1/2 - p, 1/2] has the selectivity k = tan^2 pi p,
the nome q = e^(-pi K(k')/K(k)), and for an attenuation of A decibels the order N, the least odd number, at least
3, for which 4 q^(N/2)/(1 + 4 q^(N/2)) <= 10^(-A/10) (docs/MATH.md §11.2). This script computes q as
exp(-pi AGM(1, k')/AGM(1, k)) at 100 digits from the exact k of each binary64 p -- special points down to 2^-1074
and up to just below 1/4, the passbands of the defaults' last stages, the 600 transitions of MATH §11.2's sweep,
and random ones -- checked against mpmath's qfrom at 300 digits, whose own form cancels as k falls, so that at 60
digits it errs by 10^-11 at p = 2^-46; and N exactly from those nomes for attenuations from 10^-3 to 10^6 dB. It
writes crates/keptone-math/tests/data/halfband.txt: lines "nome", or "sweep" for MATH's sweep, with p and q as a
double-double, and lines "order" with p, A, N in decimal and the relative distance of the bound
2(log2 e - 2 - log2(1 - e))/log2 q from the nearest odd number, every binary64 in hexadecimal. It also writes,
for twenty designs, each coefficient a_c through mpmath's sn at 100 digits, lines "coefficient" with p, N and c in
decimal, a_c as a double-double and its bound in u, which rounding analysis gives at its exact values as
halfband::coefficients computes it, in the nome of k or of k'; each design's delay at 0 Hz from them, lines "delay";
and, with the coefficients rounded to binary64 within [0, 1 - u], at 50 digits, its response at ten frequencies,
lines "response", and its stopband's peak power and where it lies, lines "peak", each peak checked against the exact
design's k1/(1 + k1) within what rounding the coefficients can change. Last, it writes cascades of stages from the
engine's rate to the host's, lines "cascade" with the number of stages in decimal, the host's rate, the passband and
the attenuation, the delay at 0 Hz in host samples as a double-double and its bound, and each stage's order in
decimal; and each cascade's response, lines "cascaderesponse", that of its exact design at seven frequencies with its
tolerance in binary64.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "halfband.txt"
ATTENUATIONS = (1e-3, 0.5, 20.0, 60.0, 100.0, 150.0, 170.0, 200.0, 300.0, 1000.0, 1e4, 1e6)

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/halfband_references.py with mpmath; do not edit.
# nome or sweep, p, q (high, low); order, p, A, N (decimal), the bound's relative distance from the nearest odd number:
# binary64 bits in hexadecimal.
"""


def passbands() -> list[float]:
    """The passbands of the references: special points, the defaults' last stages and random ones."""
    out = [2.0**-j for j in range(3, 61)] + [1e-100, 1e-150, 1e-160, 1e-200, 1e-300, 2.0**-1074]
    out += [0.25 - 2.0**-j for j in range(3, 56)]
    out += [19845.0 / 88200.0, 20000.0 / 96000.0, 20000.0 / 192000.0, 20000.0 / 384000.0]
    randoms = splitmix64(0x68616C66)
    out += [uniform(randoms, 0.0, 0.25) for _ in range(200)]
    out += [abs(binades(randoms, -60, -3)) for _ in range(200)]
    return [p for p in out if 0.0 < p < 0.25]


def sweep() -> list[float]:
    """The passbands of MATH 11.2's 600 transitions, log-spaced from 1e-12 to 0.25 and linear to 0.4999."""
    deltas = [10 ** (-12 + 11.4 * i / 299) for i in range(300)] + [0.25 + 0.2499 * i / 299 for i in range(300)]
    return [(0.5 - d) / 2 for d in deltas]


def nome(p: float) -> mpmath.mpf:
    """q = exp(-pi AGM(1, k')/AGM(1, k)) from the exact k = tan^2 pi p and k' = sqrt(1 - k^2), at 100 digits, of
    which 1 - k^2 cancels at most 17 just below p = 1/4."""
    with mpmath.workdps(100):
        k = mpmath.tan(mpmath.pi * mpmath.mpf(p)) ** 2
        return +mpmath.exp(-mpmath.pi * mpmath.agm(1, mpmath.sqrt(1 - k * k)) / mpmath.agm(1, k))


def check(ps: list[float]) -> None:
    """The nomes against mpmath's qfrom at 300 digits."""
    for p in ps:
        with mpmath.workdps(300):
            exact = mpmath.qfrom(k=mpmath.tan(mpmath.pi * mpmath.mpf(p)) ** 2)
        error = abs(nome(p) / exact - 1) if exact != 0 else abs(nome(p))
        if error > mpmath.mpf(10) ** -60:
            raise ValueError(f"the nome at p = {p} errs by {error} from qfrom's")


def order(q: mpmath.mpf, attenuation: float) -> tuple[int, mpmath.mpf]:
    """The least odd N >= 3 of the condition, and the bound's relative distance from the nearest odd number."""
    epsilon = mpmath.power(10, -mpmath.mpf(attenuation) / 10)
    bound = 2 * (mpmath.log(epsilon, 2) - 2 - mpmath.log(1 - epsilon, 2)) / mpmath.log(q, 2)
    n = max(3, int(mpmath.ceil(bound)))
    if n % 2 == 0:
        n += 1
    nearest = 2 * mpmath.floor((bound - 1) / 2 + mpmath.mpf(1) / 2) + 1
    return n, abs(bound - nearest) / abs(bound) if bound != 0 else mpmath.mpf(1)


U = mpmath.mpf(2) ** -53
SINE = mpmath.mpf("1.457")  # sin2pi's and cos2pi's relative error, at most, in u (scripts/rounding_bounds.py)
TINY = mpmath.mpf(2) ** -80


LOG2 = mpmath.log(2)
EXP2 = mpmath.mpf("1.86")  # exp2's relative error, at most, in u: 0.93 ulp
EXP2M1 = mpmath.mpf("1.24")  # exp2m1's: 0.62 ulp
OWN = mpmath.mpf("36.81")  # q's relative error where k <= 1/sqrt 2 (halfband::nome, scripts/rounding_bounds.py)
OTHER = mpmath.mpf("7.92")  # q''s where k > 1/sqrt 2
LOGARITHM = mpmath.mpf("1.62")  # log2's 0.81 ulp, relative


def power_error(scale: mpmath.mpf, x: mpmath.mpf, error: mpmath.mpf, rounded: int) -> mpmath.mpf:
    """The relative error, in u, of 2^(-E x) as exp2 of the rounded product of E and x: E within `error`u, x's
    `rounded` roundings and the product's, each u of E x, and exp2's own; where 2^(-E x) is below 2^-1000, where
    the error of E as binary64 holds it is beyond the analysis, its whole size twice over."""
    value = mpmath.power(2, -scale * x)
    if x == 0:
        return mpmath.mpf(0)
    if value < mpmath.mpf(2) ** -1000:
        return 2 / U
    return LOG2 * (abs(x) * error + abs(scale * x) * (rounded + 1)) + EXP2


def near_bound(scale: mpmath.mpf, n: int, c: int) -> mpmath.mpf:
    """x's relative error, in u, as halfband::coefficients computes it in the nome q = 2^-E, E = `scale`, at
    z' = pi (N - 2c)/(2N): G s1 theta4/(theta3^2 + 4 sqrt(q) s2^2), G = theta4(0)^2/(theta3(0) s2(0))."""
    error = OWN / LOG2 + LOGARITHM * scale
    gap = n - 2 * c
    s1 = s2 = t3 = t4 = mpmath.mpf(0)
    e1 = e2 = e3 = e4 = mpmath.mpf(0)
    first = None
    m = 0
    while True:
        odd_e, square_e = m * (m + 1), m * m
        odd, square = mpmath.power(2, -scale * odd_e), mpmath.power(2, -scale * square_e)
        if m > 0 and odd * (2 * m + 1) < TINY and square < TINY:
            break
        sign = 1 if m % 2 == 0 else -1
        theta = mpmath.mpf((2 * m + 1) * gap % (4 * n)) / (4 * n)
        sine, cosine = mpmath.sin(2 * mpmath.pi * theta), mpmath.cos(2 * mpmath.pi * theta)
        if first is None:
            first = (abs(sine), abs(cosine))
        p_odd = power_error(scale, mpmath.mpf(odd_e), error, 0)
        e1 += abs(odd * sine) * (p_odd + SINE) + odd * 2 * mpmath.pi * theta * abs(cosine)
        s1 += sign * odd * sine
        e1 += abs(s1)
        e2 += abs(odd * cosine) * (p_odd + SINE) + odd * 2 * mpmath.pi * theta * abs(sine)
        s2 += odd * cosine
        e2 += abs(s2)
        if m > 0:
            phi = mpmath.mpf(m * gap % (2 * n)) / (2 * n)
            c2, s_2 = mpmath.cos(2 * mpmath.pi * phi), mpmath.sin(2 * mpmath.pi * phi)
            p_square = power_error(scale, mpmath.mpf(square_e), error, 0)
            term = abs(square * c2) * (p_square + SINE) + square * 2 * mpmath.pi * phi * abs(s_2)
            t3 += square * c2
            e3 += term + abs(t3)
            t4 += sign * square * c2
            e4 += term + abs(t4)
        m += 1
    e1 += 2 * TINY * first[0] / U
    e2 += 2 * TINY * first[1] / U
    e3 += 2 * TINY / U
    e4 += 2 * TINY / U
    theta3, theta4 = 1 + 2 * t3, 1 + 2 * t4
    d3, d4 = 2 * e3 + abs(theta3), 2 * e4 + abs(theta4)
    root = mpmath.power(2, -scale / 2)
    root_error = power_error(scale, mpmath.mpf(1) / 2, error, -1)
    squares = 4 * root * s2 * s2
    e_squares = 2 * e2 / abs(s2) + root_error + 2
    denominator = theta3**2 + squares
    e_denominator = (2 * abs(theta3) * d3 + squares * e_squares + denominator) / denominator
    e_numerator = e1 / abs(s1) + d4 / abs(theta4) + 1
    return gain_error(scale, error) + e_numerator + 1 + e_denominator + 1


def gain_error(scale: mpmath.mpf, error: mpmath.mpf) -> mpmath.mpf:
    """G's relative error, in u: theta4(0)^2/(theta3(0) s2(0)) from its series in q = 2^-E, summed plainly."""
    total = t3 = t4 = mpmath.mpf(0)
    e0 = e3 = e4 = mpmath.mpf(0)
    m = 0
    while True:
        odd_e, square_e = m * (m + 1), m * m
        odd, square = mpmath.power(2, -scale * odd_e), mpmath.power(2, -scale * square_e)
        if m > 0 and odd < TINY and square < TINY:
            break
        total += odd
        e0 += odd * power_error(scale, mpmath.mpf(odd_e), error, 0) + total
        if m > 0:
            term = square * power_error(scale, mpmath.mpf(square_e), error, 0)
            t3 += square
            e3 += term + t3
            t4 += square if m % 2 == 0 else -square
            e4 += term + abs(t4)
        m += 1
    e0 += 2 * TINY / U
    e3 += 2 * TINY / U
    e4 += 2 * TINY / U
    theta3, theta4 = 1 + 2 * t3, 1 + 2 * t4
    d3, d4 = (2 * e3 + theta3) / theta3, (2 * e4 + abs(theta4)) / abs(theta4)
    return 2 * d4 + d3 + e0 / total + 3


def pair_term(scale: mpmath.mpf, n: int, c: int, m: int, error: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """theta3(iy')'s and theta4(iy')'s term m >= 1, 2^(-E' P) + 2^(-E' Q), and its error in u, the sum rounding."""
    lower = mpmath.mpf(m * ((m - 1) * n + 2 * c)) / n
    upper = mpmath.mpf(m * ((m + 1) * n - 2 * c)) / n
    p1, p2 = mpmath.power(2, -scale * lower), mpmath.power(2, -scale * upper)
    pair = p1 + p2
    return pair, p1 * power_error(scale, lower, error, 1) + p2 * power_error(scale, upper, error, 1) + pair


def far_bound(scale: mpmath.mpf, n: int, c: int) -> mpmath.mpf:
    """x's relative error, in u, as halfband::coefficients computes it in the nome q' = 2^-E', E' = `scale`:
    (k'/sqrt k) S C/(theta3(iy')^2 + theta4(iy')^2)."""
    error = OTHER / LOG2 + LOGARITHM * scale
    gap = n - 2 * c
    s = big_c = t3 = t4 = mpmath.mpf(0)
    es = ec = e3 = e4 = mpmath.mpf(0)
    first = None
    m = 0
    while True:
        if (
            m > 1
            and 2 * mpmath.power(2, -scale * m * (m - 1)) < TINY
            and mpmath.power(2, -scale * m * m) * (2 * m + 1) < TINY
        ):
            break
        sign = 1 if m % 2 == 0 else -1
        odd = 2 * m + 1
        a = mpmath.mpf(odd * (odd * n - 2 * gap)) / (4 * n)
        rising = mpmath.power(2, -scale * a)
        e_rising = power_error(scale, a, error, 1)
        d = mpmath.mpf(odd * gap) / n
        x = -scale * d
        falling = mpmath.power(2, x) - 1
        share = LOG2 * mpmath.power(2, x) / (1 - mpmath.power(2, x))
        e_falling = share * (d * error + 2 * scale * d) + EXP2M1
        term = sign * rising * (-falling)
        if first is None:
            first = (abs(term), abs(rising * (2 + falling)))
        es += abs(term) * (e_rising + e_falling)
        s += term
        es += abs(s)
        two = 2 + falling
        e_two = (abs(falling) * e_falling + abs(two)) / abs(two)
        ec += abs(rising * two) * (e_rising + e_two)
        big_c += rising * two
        ec += abs(big_c)
        if m > 0:
            pair, e_pair = pair_term(scale, n, c, m, error)
            t3 += pair
            e3 += e_pair + abs(t3)
            t4 += sign * pair
            e4 += e_pair + abs(t4)
        m += 1
    es += 2 * TINY * first[0] / U
    ec += 2 * TINY * first[1] / U
    e3 += 2 * TINY / U
    e4 += 2 * TINY / U
    theta3, theta4 = 1 + t3, 1 + t4
    d3, d4 = e3 + abs(theta3), e4 + abs(theta4)
    denominator = theta3**2 + theta4**2
    e_denominator = (2 * abs(theta3) * d3 + 2 * abs(theta4) * d4 + theta4**2 + denominator) / denominator
    e_numerator = es / abs(s) + ec / abs(big_c) + 1
    return mpmath.mpf("4.69") + e_numerator + 1 + e_denominator + 1


def coefficient_references(p: float, n: int) -> list[tuple[mpmath.mpf, mpmath.mpf]]:
    """Each coefficient a_c of the stage of passband p and order N through sn, at 100 digits, and its bound in u
    from rounding analysis at its exact values, as halfband::coefficients computes it: in the nome of k where
    k <= 1/sqrt 2, in that of k' elsewhere, and the larger of the two within 10^-12 of 1/sqrt 2, where k's
    rounding may take either."""
    with mpmath.workdps(100):
        pp = mpmath.mpf(p)
        k = mpmath.tan(mpmath.pi * pp) ** 2
        m = k * k
        big_k = mpmath.ellipk(m)
        scale = -mpmath.log(nome(p), 2)
        other = mpmath.pi**2 / (LOG2**2 * scale)
        switch = 1 / mpmath.sqrt(2)
        out = []
        for c in range(1, (n - 1) // 2 + 1):
            w = mpmath.sqrt(k) * mpmath.ellipfun("sn", 2 * c * big_k / n, m=m)
            x = mpmath.sqrt((1 - k * w * w) * (1 - w * w / k)) / (1 + w * w)
            a = (1 - x) / (1 + x)
            if abs(k - switch) < mpmath.mpf(10) ** -12:
                ex = max(near_bound(scale, n, c), far_bound(other, n, c))
            elif k <= switch:
                ex = near_bound(scale, n, c)
            else:
                ex = far_bound(other, n, c)
            out.append((a, ex * 2 * x / abs(1 - x * x) + 3))
        return out


def response(coefficients: list[float], turns: mpmath.mpf) -> mpmath.mpc:
    """H = (A0(z^2) + z^-1 A1(z^2))/2 at z = e^(2 pi i t), the paths the products of their sections, odd-numbered
    in path 0, at the working precision."""
    z2 = mpmath.expjpi(-4 * turns)
    paths = [mpmath.mpc(1), mpmath.mpc(1)]
    for c, a in enumerate(coefficients):
        paths[c % 2] *= (a + z2) / (1 + a * z2)
    return (paths[0] + mpmath.expjpi(-2 * turns) * paths[1]) / 2


def peak(coefficients: list[float], p: float) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The stopband's peak power over [1/2 - p, 1/2] and where it lies: a grid of 64 points a coefficient, then a
    golden-section search, 80 steps, about each of its four largest interior points."""
    low, high = mpmath.mpf(1) / 2 - mpmath.mpf(p), mpmath.mpf(1) / 2
    grid = 64 * len(coefficients) + 64
    values = [abs(response(coefficients, low + (high - low) * j / grid)) ** 2 for j in range(grid + 1)]
    best = max((v, low + (high - low) * j / grid) for j, v in enumerate(values))
    golden = (mpmath.sqrt(5) - 1) / 2
    for j in sorted(range(1, grid), key=lambda i: -values[i])[:4]:
        a, b = low + (high - low) * (j - 1) / grid, low + (high - low) * (j + 1) / grid
        for _ in range(80):
            c1, c2 = b - golden * (b - a), a + golden * (b - a)
            if abs(response(coefficients, c1)) > abs(response(coefficients, c2)):
                b = c2
            else:
                a = c1
        middle = (a + b) / 2
        best = max(best, (abs(response(coefficients, middle)) ** 2, middle))
    return best


def stopband_theory(p: float, n: int) -> mpmath.mpf:
    """k1/(1 + k1), k1 = theta2(0, q^N)^2/theta3(0, q^N)^2, the exact design's stopband peak power."""
    q1 = nome(p) ** n
    k1 = (mpmath.jtheta(2, 0, q1) / mpmath.jtheta(3, 0, q1)) ** 2
    return k1 / (1 + k1)


def cascade_references() -> list[str]:
    """The cascades' lines: the defaults' at M = 2, more stages at 48 kHz and 44.1 kHz, and a passband of 10^-300 Hz,
    whose selectivity's square binary64 holds as 0; each stage's passband f_p/R_j as binary64 divides it, its exact
    order, coefficients and delay, and the cascade's delay in host samples with the bound that its stages'
    coefficients' bounds and its roundings give."""
    lines = []
    cascades = [(44100.0, 1, 19845.0, 150.0), (48000.0, 1, 20000.0, 150.0), (96000.0, 1, 20000.0, 150.0)]
    cascades += [(192000.0, 1, 20000.0, 150.0), (48000.0, 2, 20000.0, 150.0), (48000.0, 6, 20000.0, 150.0)]
    cascades += [(48000.0, 7, 20000.0, 150.0), (44100.0, 2, 19845.0, 100.0), (44100.0, 2, 19845.0, 200.0)]
    cascades += [(48000.0, 1, 1e-300, 150.0)]
    for fs, m, fp, a in cascades:
        total, bound, orders, designs = mpmath.mpf(0), mpmath.mpf(0), [], []
        for j in range(1, m + 1):
            ratio = 2.0 ** (m - j + 1)
            pj = fp / (fs * ratio)
            n, distance = order(nome(pj), a)
            if distance < 1e-10:
                raise ValueError(f"the order at f_s = {fs}, stage {j} lies too near an odd number")
            orders.append(n)
            references = coefficient_references(pj, n)
            designs.append((ratio, references))
            stage = (sum(2 * (1 - c) / (1 + c) for c, _ in references) + 1) / 2
            moved = sum(2 * factor * U * c / (1 + c) ** 2 for c, factor in references)
            total += stage / ratio
            bound += (moved + (len(references) + 3) * U * stage) / ratio
        bound += m * U * total
        numbers = line([fs, fp, a, *double_double(total), float(bound)])
        lines.append(f"cascade {m} {numbers} {' '.join(str(n) for n in orders)}")
        lines += cascade_responses(fs, m, fp, a, designs)
    return lines


def cascade_responses(fs: float, m: int, fp: float, a: float, designs: list) -> list[str]:
    """The cascade's response, the product of its stages' at t/2^(m-j+1), of its exact coefficients at seven
    frequencies, and its tolerance in binary64: each coefficient's bound moving its stage by at most its change over
    (1 - a)^2, each stage's evaluation within ((sigma + 2) n + 5.46)u/2, sigma = 24.2, and 2u each product."""
    out = []
    moved = sum(sum(factor * U * c / (1 - c) ** 2 for c, factor in references) for _, references in designs)
    evaluation = sum((mpmath.mpf("26.2") * len(references) + mpmath.mpf("5.46")) * U / 2 for _, references in designs)
    tolerance = moved + evaluation + 2 * U * max(m - 1, 0)
    with mpmath.workdps(50):
        for t in (0.0, 0.05, 0.2, 0.3, fp / fs, 0.49, 0.5):
            h = mpmath.mpc(1)
            for ratio, references in designs:
                h *= response([c for c, _ in references], mpmath.mpf(t) / ratio)
            numbers = line([fs, fp, a, t, *double_double(h.real), *double_double(h.imag), float(tolerance)])
            out.append(f"cascaderesponse {m} {numbers}")
    return out


def main() -> int:
    """Write the references."""
    mpmath.mp.dps = 60
    lines = []
    ps = passbands()
    check([2.0**-3, 2.0**-46, 1e-100, 0.25 - 2.0**-20, 0.25 - 2.0**-55, 19845.0 / 88200.0])
    nomes = {}
    for kind, values in (("nome", ps), ("sweep", sweep())):
        for p in values:
            q = nome(p)
            nomes[p] = q
            lines.append(f"{kind} " + line([p, *double_double(q)]))
    chosen = [2.0**-3, 2.0**-10, 2.0**-40, 0.25 - 2.0**-20, 0.25 - 2.0**-50]
    chosen += [19845.0 / 88200.0, 20000.0 / 96000.0, 20000.0 / 192000.0, 20000.0 / 384000.0]
    chosen += ps[-400::40]
    for p in chosen:
        q = nomes[p] if p in nomes else nome(p)
        for a in ATTENUATIONS:
            n, distance = order(q, a)
            hexadecimal = line([p, a]).split(" ")
            lines.append(f"order {hexadecimal[0]} {hexadecimal[1]} {n} {line([float(distance)])}")
    designs = [(19845.0 / 88200.0, 25), (20000.0 / 96000.0, 21), (20000.0 / 192000.0, 11), (20000.0 / 384000.0, 9)]
    designs += [(19845.0 / 88200.0, 7), (19845.0 / 88200.0, 41), (0.01, 3), (0.01, 9), (2.0**-20, 3)]
    designs += [(0.25 - 2.0**-10, 61), (0.25 - 1e-6, 99), (0.25 - 2.0**-40, 199)]
    designs += [(0.2225, 15), (0.2226, 15), (0.25 - 2.0**-54, 301), (1e-80, 9), (1e-100, 9), (2.0**-520, 5)]
    designs += [(2.0**-600, 5), (2.0**-1074, 3)]
    for p, n in designs:
        delay = mpmath.mpf(0)
        for c, (a, bound) in enumerate(coefficient_references(p, n), 1):
            lines.append(f"coefficient {line([p])} {n} {c} {line([*double_double(a), float(bound)])}")
            delay += 2 * (1 - a) / (1 + a)
        lines.append(f"delay {line([p])} {n} {line([*double_double((delay + 1) / 2)])}")
        exact = [a for a, _ in coefficient_references(p, n)]
        # Rounded to binary64 and kept within [0, 1 - u], as halfband::coefficients keeps them.
        rounded = [min(float(a), 1 - 2.0**-53) for a in exact]
        # Rounding a coefficient moves H by at most its change over (1 - a)^2, a section's derivative in a being
        # (1 - z^-4)/(1 + a z^-2)^2, of size at most 2/(1 - a)^2, and H halving it.
        moved = sum(abs(a - mpmath.mpf(r)) / (1 - a) ** 2 for a, r in zip(exact, rounded, strict=True))
        with mpmath.workdps(50):
            turns = [mpmath.mpf(x) for x in (0.0, p / 2, p, 0.125, 0.25 - 2.0**-30, 0.25, 0.3, 0.5 - p, 0.45, 0.5)]
            for x in turns:
                h = response(rounded, x)
                lines.append(
                    f"response {line([p])} {n} {line([float(x), *double_double(h.real), *double_double(h.imag)])}"
                )
            power, where = peak(rounded, p)
            theory = stopband_theory(p, n)
            if abs(mpmath.sqrt(power) - mpmath.sqrt(theory)) > moved * (1 + mpmath.mpf(10) ** -6):
                raise ValueError(f"the stopband's peak at p = {p}, N = {n}: {power} against k1/(1 + k1) = {theory}")
            lines.append(f"peak {line([p])} {n} {line([float(where), *double_double(power)])}")
    lines += cascade_references()
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} references to {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

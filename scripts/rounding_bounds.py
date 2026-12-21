#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Print the constants of the rounding analyses in keptone-math's documentation.

    python3 scripts/rounding_bounds.py

The documentation of each kernel of crates/keptone-math bounds its error to
first order in u = 2^-53: Horner's scheme with fused steps, in which a term is
rounded once for each step it passes through ([HIGHAM] §5.1), the roundings
around it, and the double-doubles, which keep their parts exact but for terms
of the order of u^2. Those bounds take a few numbers from the polynomials: how
large the tail of each is beside the result, how much Horner's steps can lose
relative to the value, and their products. This script computes them from the
coefficients in crates/keptone-math/src/coefficients.rs, each the largest over
4096 points of its interval and the interval's ends, where each of them is
largest, and the bounds that follow; the documentation rounds them up.
"""

import math
import re
import struct
import sys
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
COEFFICIENTS = ROOT / "crates" / "keptone-math" / "src" / "coefficients.rs"
POINTS = 4096
mpmath.mp.dps = 40
U = mpmath.mpf(2) ** -53

Coefficients = dict[str, mpmath.mpf]


def coefficients() -> Coefficients:
    """The constants of coefficients.rs, by name."""
    text = COEFFICIENTS.read_text(encoding="utf-8")
    found = {}
    for name, bits in re.findall(r"const (\w+): f64 = f64::from_bits\(0x([0-9a-f_]+)\)", text):
        found[name] = mpmath.mpf(struct.unpack("<d", struct.pack("<Q", int(bits.replace("_", ""), 16)))[0])
    return found


def horner(cs: list[mpmath.mpf], x: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf, mpmath.mpf]:
    """The polynomial's value at x; the bound of Horner's fused steps on its error, and the error a rounding of x
    by u brings, both in u relative to the value."""
    steps = len(cs) - 1
    value = sum(c * x**k for k, c in enumerate(cs))
    rounding = sum(abs(c) * abs(x) ** k * min(k + 1, steps) for k, c in enumerate(cs))
    slope = abs(sum(k * c * x**k for k, c in enumerate(cs)))
    return value, rounding / abs(value), slope / abs(value)


def grid(low: mpmath.mpf, high: mpmath.mpf) -> list[mpmath.mpf]:
    """POINTS + 1 evenly spaced points from low to high."""
    return [low + (high - low) * mpmath.mpf(i) / POINTS for i in range(POINTS + 1)]


def half_ulp(v: mpmath.mpf) -> mpmath.mpf:
    """Half the spacing of binary64 at |v|."""
    return mpmath.mpf(2) ** (mpmath.floor(mpmath.log(abs(v), 2)) - 53)


def show(what: str, value: mpmath.mpf) -> None:
    """One line of the report."""
    print(f"  {what}: {mpmath.nstr(value, 4)}")


def sine(c: Coefficients) -> tuple[mpmath.mpf, mpmath.mpf]:
    """sin2pi's kernel, c1 t + t^3 P(t^2) for |t| <= 1/8; its error in ulp and its relative error in u."""
    cs = [c[f"SIN_2PI_{k}"] for k in range(3, 16, 2)]
    c1 = c["SIN_2PI_1_HI"] + c["SIN_2PI_1_LO"]
    tail = steps = error = mpmath.mpf(0)
    for t in grid(mpmath.mpf(0), mpmath.mpf(1) / 8)[1:]:
        p, rounding, slope = horner(cs, t * t)
        ratio = abs(t**3 * p / (c1 * t + t**3 * p))
        tail, steps = max(tail, ratio), max(steps, rounding + slope)
        error = max(error, ratio * (rounding + slope + 3))
    print("sin 2 pi t, |t| <= 1/8:")
    show("the tail t^3 P beside the result, at most", tail)
    show("P from Horner's steps, the rounding of t^2 included, within (u)", steps)
    show("the tail, with t^2 and the two fused steps that add it, within (u)", steps + 3)
    show("the error of the tail beside the result, at most (u)", error)
    show("error, at most (ulp)", error + mpmath.mpf(0.5))
    show("relative error, at most (u)", error + 1)
    return error + mpmath.mpf(0.5), error + 1


def cosine(c: Coefficients) -> tuple[mpmath.mpf, mpmath.mpf]:
    """sin2pi's other kernel, 1 + c2 t^2 + t^4 Q(t^2) for |t| <= 1/8; its error in ulp and its relative error in u."""
    cs = [c[f"COS_2PI_{k}"] for k in range(4, 17, 2)]
    fourth = steps = error = mpmath.mpf(0)
    for t in grid(mpmath.mpf(0), mpmath.mpf(1) / 8):
        q, rounding, slope = horner(cs, t * t)
        size = abs(t**4 * q)
        fourth, steps = max(fourth, size), max(steps, rounding + slope)
        error = max(error, size * (rounding + slope + 4))
    additions = 2 * half_ulp(fourth) / U
    total = error + additions
    least = mpmath.cos(mpmath.pi / 4)
    print("cos 2 pi t, |t| <= 1/8:")
    show("t^4 Q, at most", fourth)
    show("Q from Horner's steps, the rounding of t^2 included, within (u)", steps)
    show("t^4 Q, with t^2 rounded and squared and the two products, within (u)", steps + 4)
    show("its error, at most (u)", error)
    show("the two additions below 2^-6, at most (u)", additions)
    show("before the final addition, at most (u)", total)
    show("error, the result being at least cos(pi/4), at most (ulp)", total + mpmath.mpf(0.5))
    show("relative error, at most (u)", (total + mpmath.mpf(0.5)) / least)
    return total + mpmath.mpf(0.5), (total + mpmath.mpf(0.5)) / least


def exponential(c: Coefficients) -> None:
    """exp2's kernel, 1 + c1 r + r^2 Q(r) for |r| <= 1/2, r exact."""
    cs = [c[f"EXP2_{k}"] for k in range(2, 13)]
    second = steps = error = mpmath.mpf(0)
    for r in grid(mpmath.mpf(-1) / 2, mpmath.mpf(1) / 2):
        q, rounding, _ = horner(cs, r)
        size = abs(r * r * q)
        second, steps = max(second, size), max(steps, rounding)
        error = max(error, size * (rounding + 2))
    bound = second * (steps + 2)
    total = bound + 2 * half_ulp(second) / U
    print("2^r, |r| <= 1/2:")
    show("r^2 Q, at most", second)
    show("Q from Horner's steps, within (u)", steps)
    show("r^2 Q, with r^2 and the product, within (u)", steps + 2)
    show("its error, at most (u; the product of the two above, which the documentation takes)", bound)
    show("its error, where it is largest (u)", error)
    show("with the two additions below 1/8, before the final addition, at most (u)", total)
    show("error below 1, at most (ulp)", total + mpmath.mpf(0.5))
    show("error from 1 on, at most (ulp)", total / 2 + mpmath.mpf(0.5))
    show("the error of 2^r at k = -1022, in the subnormal ulp", (total + mpmath.mpf(0.5)) / 2)
    show("error of a subnormal result, at most (ulp)", (total + mpmath.mpf(0.5)) / 2 + mpmath.mpf(0.5))


def sinc_series(c: Coefficients) -> None:
    """sinc's Taylor polynomial, 1 + u^2 P(u^2) for |u| < 2^-6."""
    cs = [c[f"SINC_TAYLOR_{k}"] for k in range(2, 13, 2)]
    size = error = mpmath.mpf(0)
    for v in grid(mpmath.mpf(0), mpmath.mpf(2) ** -6):
        p, rounding, slope = horner(cs, v * v)
        size = max(size, abs(v * v * p))
        error = max(error, abs(v * v * p) * (rounding + slope + 1))
    print("sinc u, |u| < 2^-6:")
    show("u^2 P, at most", size)
    show("its error, at most (u)", error)


def sinc_derivative(c: Coefficients) -> mpmath.mpf:
    """sinc' 's polynomial, c1 u + u^3 R(u^2) for |u| < 1/2; its error in ulp."""
    cs = [c[f"SINC_PRIME_{k}"] for k in range(3, 20, 2)]
    c1 = c["SINC_PRIME_1_HI"] + c["SINC_PRIME_1_LO"]
    tail = steps = error = mpmath.mpf(0)
    for v in grid(mpmath.mpf(0), mpmath.mpf(1) / 2)[1:]:
        r, rounding, slope = horner(cs, v * v)
        ratio = abs(v**3 * r / (c1 * v + v**3 * r))
        tail, steps = max(tail, ratio), max(steps, rounding + slope)
        error = max(error, ratio * (rounding + slope + 3))
    print("sinc' u, |u| < 1/2:")
    show("the tail u^3 R beside the result, at most", tail)
    show("R from Horner's steps, the rounding of u^2 included, within (u)", steps)
    show("the tail, with u^2 and the two fused steps that add it, within (u)", steps + 3)
    show("the error of the tail beside the result, at most (u)", error)
    show("error, at most (ulp)", error + mpmath.mpf(0.5))
    return error + mpmath.mpf(0.5)


def sinc_and_closed_form(sine_ulp: mpmath.mpf, sine_relative: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """sinc from |u| = 2^-6 on, and sinc' from 1/2 on, from the bounds of sin2pi and cos2pi; sinc's relative error
    in u, its last rounding included, and the absolute bound of sinc' in 2^-53."""
    sinc_ulp = sine_relative + mpmath.mpf(0.5)
    print("sinc u, |u| >= 2^-6:")
    show("the sine's relative error, at most (u)", sine_relative)
    show("error, at most (ulp)", sinc_ulp)

    def derivative(v: mpmath.mpf) -> mpmath.mpf:
        return (mpmath.cospi(v) - mpmath.sinpi(v) / (mpmath.pi * v)) / v

    peak = mpmath.findroot(lambda v: mpmath.diff(derivative, v), mpmath.mpf(0.66))
    sampled = max(abs(derivative(v)) for v in grid(mpmath.mpf(1) / 2, mpmath.mpf(8)))
    numerator = sine_ulp + sinc_ulp + 1
    print("sinc' u, |u| >= 1/2, absolute:")
    show("|sinc' u|, at most, at u", peak)
    show("|sinc' u|, at most", max(abs(derivative(peak)), sampled))
    show("|sinc u|, at most (2/pi)", 2 / mpmath.pi)
    show("the numerator, at most (2^-53)", numerator)
    show("error, at most (2^-53)", 2 * numerator + 1)
    return sine_relative + 1, 2 * numerator + 1


def ulps(v: mpmath.mpf) -> mpmath.mpf:
    """The spacing of binary64 at |v|, in u."""
    return mpmath.mpf(2) ** (mpmath.floor(mpmath.log(abs(v), 2)) - 52) / U


def sinc_values(v: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """sinc v and sinc' v for v > 0."""
    s0 = mpmath.sinpi(v) / (mpmath.pi * v)
    return s0, (mpmath.cospi(v) - s0) / v


def adaa(sine_relative: mpmath.mpf, sinc_relative: mpmath.mpf) -> None:
    """ADAA-1 (keptone-math's adaa), from the bounds of the functions it takes."""
    pi = mpmath.pi
    product = sinc_relative + sine_relative + 1
    far = max(abs(sinc_values(v)[0]) * (product + pi * ulps(mpmath.mpf(0.5) + v / 2)) for v in grid(1, 1024))
    print("ADAA-1, absolute:")
    show("sinc, sin2pi and their product, at most (u)", product)
    show("with the midpoint's rounding, |D| < 1, at most (u)", product + pi)
    show("from |D| = 1 on, at most (u)", far)


def triangular(
    sine_relative: mpmath.mpf, sinc_relative: mpmath.mpf, prime_ulp: mpmath.mpf, prime_absolute: mpmath.mpf
) -> None:
    """ADAA-2's triangular kernel and the parts of MATH 10.9 (keptone-math's adaa), from the bounds of the
    functions they take: each side's box sinc(D) sin 2 pi m and slope cos 2 pi m sinc'(D), m = r + D/2 rounded
    once, and the parts' L (w sinc d sin 2 pi m - gamma L cos 2 pi m sinc'(d)/(2 pi)) from exact inputs."""
    pi = mpmath.pi
    tau = 1 + abs(2 * mpmath.mpf(math.pi) - 2 * pi) / (2 * pi) / U
    side = box_most = slope_most = mpmath.mpf(0)
    at = mpmath.mpf(0)
    weights = slopes = mpmath.mpf(0)
    for v in grid(mpmath.mpf(0), mpmath.mpf(64)):
        s0, s1 = sinc_values(v) if v > 0 else (mpmath.mpf(1), mpmath.mpf(0))
        e1 = (prime_ulp * ulps(s1) if s1 != 0 else 0) if v < mpmath.mpf(1) / 2 else prime_absolute
        half_m = ulps(mpmath.mpf(0.5) + v / 2) / 2
        box = abs(s0) * (sinc_relative + sine_relative + 1) + 2 * pi * abs(s0) * half_m
        slope = e1 + abs(s1) * (sine_relative + 1) + 2 * pi * abs(s1) * half_m
        this = box / 2 + slope / (2 * pi)
        if this > side:
            side, at = this, v
        box_most, slope_most = max(box_most, abs(s0)), max(slope_most, abs(s1))
        weights = max(weights, abs(s0) * (sinc_relative + sine_relative + 2 + 2))
        slopes = max(slopes, (e1 + abs(s1) * (sine_relative + 3 + tau + 2)) / (2 * pi))
    final = box_most + (1 + tau) * 2 * slope_most / (2 * pi) + 1
    print("ADAA-2's triangular kernel, absolute:")
    show("each side, its midpoint's rounding included, at most (u)", side)
    show("at |D|", at)
    show("the sum, the difference, the division by 2 pi and the fused step, at most (u)", final)
    show("in all, at most (u)", 2 * side + final)
    print("A part of MATH 10.9, its inputs exact, absolute, in units of u |L|:")
    show("the coefficient of |w|", weights)
    show("the coefficient of |gamma L|", slopes)


def kepler_sides(
    sine_relative: mpmath.mpf, sinc_relative: mpmath.mpf, prime_ulp: mpmath.mpf, prime_absolute: mpmath.mpf
) -> None:
    """A feedback stage's box and slope (keptone-math's kepler_side, MATH 10.8), inputs exact, trigonometric values
    at their largest: the box s0 (sin - (beta/2) sin 2 sigma cos delta)/D, D = 1 - beta cos s0, and the slope's
    numerator cos s1 + beta lean - (beta/2) cos 2 sigma s1(2u) - (pi/4) beta^2 s0^2 sin(pi u) (cos + cos 3 sigma/3)
    over D^2, each error a polynomial in |beta| whose coefficients are the largest over the increment u."""
    pi = mpmath.pi
    pi_error = abs(mpmath.mpf(math.pi) - pi) / pi / U
    # The box: the inner fused step sin - (beta/2) sin 2 sigma cos delta, its terms' errors and its rounding of at
    # most 1 + |beta|/2; times s0, s0's error and the product; and D's error, which the quotient takes as |B| <= 1.
    inner = (sine_relative + 1, (1 + 2 * sine_relative) / 2 + mpmath.mpf(1) / 2)
    times = sinc_relative + 1
    box_one = inner[0] + times
    box_beta = inner[1] + times / 2
    d_error = 1 + sine_relative + sinc_relative
    print("A feedback stage's box and slope, absolute, inputs exact (u):")
    show("the box: the coefficient of 1/D", box_one)
    show("the box: the coefficient of |beta|/D", box_beta + d_error)
    show("the box: and a constant, D's rounding and the division", 2)
    worst = [mpmath.mpf(0)] * 3
    lean_most = mpmath.mpf(0)
    points = [*grid(mpmath.mpf(2) ** -20, mpmath.mpf(1)), *grid(mpmath.mpf(1), mpmath.mpf(64))]
    points += [mpmath.mpf(1) / 4 * (1 + s * mpmath.mpf(2) ** -40) for s in (-1, 1)]
    for v in points:
        s0, s1 = sinc_values(v)
        d0, d1 = sinc_values(2 * v)
        e1 = prime_ulp * ulps(s1) if v < mpmath.mpf(1) / 2 else prime_absolute
        e1d = prime_ulp * ulps(d1) if 2 * v < mpmath.mpf(1) / 2 else prime_absolute
        lean = (1 - d0) / (2 * v)
        if v < mpmath.mpf(1) / 4:
            # u Q(u^2)/(4 pi): Q within 2u, the product, the division, and pi.
            e_lean = abs(lean) * (2 + 1 + 1 + pi_error)
        else:
            # (1 - sinc 2u)/(2u): sinc's error, the subtraction and the division.
            e_lean = (sinc_relative * abs(d0) + abs(1 - d0)) / (2 * v) + abs(lean)
        lean_most = max(lean_most, abs(lean))
        # (pi/4) beta^2 s0^2 sin(pi u) w, w = cos 3 sigma/3 + cos sigma: six products and pi; s0 twice, the sine;
        # and w's own error: cos 3 sigma's, 3r's rounding (u |3r| <= 3u/2, 2 pi times it), 1/3's, cos's, its step.
        size = pi / 4 * s0**2 * abs(mpmath.sinpi(v))
        w_error = (sine_relative + 3 * pi) / 3 + mpmath.mpf(1) / 3 + sine_relative + mpmath.mpf(4) / 3
        quadratic = size * mpmath.mpf(4) / 3
        e_quadratic = size * ((6 + pi_error + 2 * sinc_relative + sine_relative) * mpmath.mpf(4) / 3 + w_error)
        # The innermost step rounds at most (|beta|/2)|s1(2u)| + |T4|, the next |beta| |lean| more, the outer |s1|
        # more: so |s1(2u)|/2 and |T4| round three times, |lean| twice and |s1| once.
        zero = e1 + sine_relative * abs(s1) + abs(s1)
        one = (sine_relative + 1) * abs(d1) / 2 + e1d / 2 + e_lean + 3 * abs(d1) / 2 + 2 * abs(lean)
        two = e_quadratic + 3 * quadratic
        worst = [max(w, c) for w, c in zip(worst, (zero, one, two), strict=True)]
    # C = numerator/(D D): the product and the quotient round, and D's relative error twice, |C| <= pi/2:
    # (pi/2)(2 u (d_error |beta|/D + 1) + 2u), the term in |beta|/D taken over D^2 as D <= 2.
    show("|lean| = |(1 - sinc 2u)/(2u)|, at most", lean_most)
    show("the slope: the coefficient of 1/D^2", worst[0])
    show("the slope: the coefficient of |beta|/D^2", worst[1] + 2 * pi * d_error)
    show("the slope: the coefficient of |beta|/D^2 without D's error", worst[1])
    show("the slope: the coefficient of beta^2/D^2", worst[2])
    show("the slope: and a constant", 2 * pi)


def legendre_rule(n: int) -> list[tuple[mpmath.mpf, mpmath.mpf]]:
    """The n-point Gauss-Legendre rule on [0, 1], its nodes and weights at the working precision, by Newton's
    method on P_n from Chebyshev's guesses."""
    pairs = []
    for i in range(1, n + 1):
        x = mpmath.cos(mpmath.pi * (i - mpmath.mpf(1) / 4) / (n + mpmath.mpf(1) / 2))
        for _ in range(100):
            p0, p1 = mpmath.mpf(1), x
            for k in range(2, n + 1):
                p0, p1 = p1, ((2 * k - 1) * x * p1 - (k - 1) * p0) / k
            derivative = n * (x * p1 - p0) / (x * x - 1)
            step = p1 / derivative
            x -= step
            if abs(step) < mpmath.mpf(10) ** (-mpmath.mp.dps + 2):
                break
        pairs.append(((1 - x) / 2, 1 / ((1 - x * x) * derivative * derivative)))
    return sorted(pairs)


def cusp_factors(beta: mpmath.mpf, r: mpmath.mpf, u: mpmath.mpf, rules: dict) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The largest over the rules of 3 to 16 points of Lambda = sum w F |g|/(|u| D^2) and Lambda' = sum w delta
    (P^2 |s| + F (P + s^2))/(|u| D^2) at a phase r, an increment u, both in turns, and beta, 0 where D >= 1/2."""
    sigma, delta = 2 * mpmath.pi * r, mpmath.pi * abs(u)
    d = 1 - beta * mpmath.cos(sigma) * mpmath.sinc(delta)
    if d >= mpmath.mpf(1) / 2:
        return mpmath.mpf(0), mpmath.mpf(0)
    scale = abs(u) * d * d
    most = [mpmath.mpf(0), mpmath.mpf(0)]
    for pairs in rules.values():
        lam, prime = mpmath.mpf(0), mpmath.mpf(0)
        for t, w in pairs:
            x = delta * (2 * t - 1)
            terms = [
                (1 - beta) * abs(x),
                beta * abs(x - mpmath.sin(x)),
                beta * 2 * mpmath.sin(sigma / 2) ** 2 * abs(mpmath.sin(x)),
                2 * beta * abs(mpmath.sin(sigma) * mpmath.sin((delta + x) / 2) * mpmath.sin((delta - x) / 2)),
            ]
            f = sum(terms)
            s = abs(mpmath.sin(sigma + x))
            p = (1 - beta) + 2 * beta * mpmath.sin((sigma + x) / 2) ** 2
            lam += w * f * s * p
            prime += w * delta * (p * p * s + f * (p + s * s))
        most = [max(most[0], lam / scale), max(most[1], prime / scale)]
    return most[0], most[1]


def kepler_cusp(sine_relative: mpmath.mpf, sinc_relative: mpmath.mpf) -> None:
    """A feedback stage's side near the cusp, beta cos sigma >= 0 (keptone-math's kepler_side, MATH 10.8): the box
    B = s0 sin (N/D) with D and N as sums that do not cancel, relatively; C's closed form over that D where D >= 1/2;
    and C by the Gauss-Legendre rule where D < 1/2: each node's f and g, the rule's sum, the quotient, and the factors
    Lambda and Lambda' by a search over beta in [1/2, 1], |r| <= 1/6 and 0 < |u| < 0.61."""
    tau_error = abs(mpmath.mpf(2 * math.pi) - 2 * mpmath.pi) / (2 * mpmath.pi) / U
    print("A feedback stage's side near the cusp (u):")
    swing = 2 * sine_relative + 1
    # 1 - sinc u: (u/2)^2 Q/(2 pi) below |u| = 1/2, the square, Q's 2u, the product, 2 pi's and the quotient; above,
    # sinc's error times |sinc| <= 2/pi over 1 - 2/pi, and the subtraction.
    lag = max(1 + 2 + 1 + tau_error + 1, sinc_relative * (2 / mpmath.pi) / (1 - 2 / mpmath.pi) + 1)
    inner_d = max(sine_relative + lag, swing) + 1
    d_error = inner_d + 1
    inner_n = max(3 * sine_relative + 1, swing) + 1
    n_error = inner_n + 1
    box = (sinc_relative + sine_relative + 1) + (n_error + d_error + 1) + 1
    show("D, relatively", d_error)
    show("1 - beta cos sigma cos delta, relatively", n_error)
    show("the box, relatively and so absolutely", box)
    # C's closed form over this D, D >= 1/2: kepler_sides' numerator's coefficients, and D's error twice, the product
    # and the quotient times |C| <= pi/2.
    show("the slope over this D: and a constant", mpmath.pi / 2 * (2 * d_error + 2))
    # The rule: f = rest (2 pi tau) + beta ((x - sin x) + swing sin x - sweep), each term's relative error, the
    # fused steps' and the subtraction's roundings; g = sin(2 pi at) (rest + 2 beta lift^2).
    first = tau_error + 1
    gap = max(5, (tau_error * 2 * mpmath.pi * mpmath.mpf("0.31") + sine_relative) / (mpmath.pi / 2 - 1) + 1)
    third = swing + sine_relative
    fourth = sine_relative + (sine_relative + mpmath.mpf(1) / 2) + (sine_relative + mpmath.mpf(3) / 2) + 2
    bend = max(max(third, gap) + 1 + 1, fourth + 1) + 1
    f_error = max(first, bend) + 1
    g_error = (sine_relative + 1) + (2 * (sine_relative + 1) + 1 + 1) + 1
    product = f_error + g_error + 1
    summed = product + 10
    quotient = 1 + (2 * d_error + 1) + 1
    # The nodes' places: each node within u/2 of its value, and tau = u (node - 1/2) within |u| 2^-55 and u/2 of
    # itself, so that x = 2 pi tau lies within 2 delta u of its place; and where |at| = |r + tau| exceeds 1/4, so
    # that |u| > 1/6 and delta > pi/6, at's rounding moves g's sine by at most pi u |at| <= pi u (1/6 + 0.305) in
    # angle, which the term F (P + s^2) of Lambda' bounds once divided by delta.
    place = 2 + mpmath.pi * (mpmath.mpf(1) / 6 + mpmath.mpf("0.305")) / (mpmath.pi / 6)
    show("f, of F", f_error)
    show("g, relatively", g_error)
    show("the coefficient of Lambda", summed)
    show("the coefficient of Lambda'", place)
    show("the coefficient of |C|", quotient)
    with mpmath.workdps(20):
        lam, prime = cusp_search()
    show(
        "the slope by the rule, with |C| <= pi/2 and the truncation's u/4",
        summed * lam + place * prime + quotient * mpmath.pi / 2 + mpmath.mpf(1) / 4,
    )


def cusp_search() -> tuple[mpmath.mpf, mpmath.mpf]:
    """kepler_cusp's search of Lambda and Lambda' over the rule's region, on a grid and then by steps from its
    largest, at 20 digits."""
    rules = {n: legendre_rule(n) for n in range(3, 17)}
    best = [(mpmath.mpf(0), None), (mpmath.mpf(0), None)]
    for beta in [0.5, 0.6, 0.75, 0.9, 0.97, 0.99, 0.999, 1.0]:
        for r in [-0.16, -0.12, -0.08, -0.05, -0.02, -0.005, 0.0, 0.005, 0.02, 0.05, 0.08, 0.12, 0.16]:
            for e in range(-14, 1):
                u = 0.6 * mpmath.mpf(2) ** (mpmath.mpf(e) / 2)
                values = cusp_factors(mpmath.mpf(beta), mpmath.mpf(r), u, rules)
                for k in (0, 1):
                    if values[k] > best[k][0]:
                        best[k] = (values[k], (mpmath.mpf(beta), mpmath.mpf(r), u))
    for k, name in ((0, "Lambda"), (1, "Lambda'")):
        value, (beta, r, u) = best[k]
        steps = [mpmath.mpf("0.02"), mpmath.mpf("0.01"), u / 10]
        for _ in range(40):
            improved = False
            for i in range(3):
                for sign in (1, -1):
                    trial = [beta, r, u]
                    trial[i] += sign * steps[i]
                    trial[0] = min(mpmath.mpf(1), max(mpmath.mpf(1) / 2, trial[0]))
                    trial[1] = min(mpmath.mpf(1) / 6, max(-mpmath.mpf(1) / 6, trial[1]))
                    trial[2] = min(mpmath.mpf("0.61"), max(mpmath.mpf(10) ** -12, trial[2]))
                    candidate = cusp_factors(*trial, rules)[k]
                    if candidate > value:
                        value, (beta, r, u), improved = candidate, trial, True
            if not improved:
                steps = [s / 2 for s in steps]
        show(f"{name}, the largest the search finds", value)
        print(f"  at beta {float(beta):.6f}, r {float(r):.6f}, u {float(u):.6f}")
        best[k] = (value, (beta, r, u))
    return best[0][0], best[1][0]


def kapteyn_series(sine_relative: mpmath.mpf) -> None:
    """Reinsch's sum of sum c_n sin(n x), n from 1 to N (keptone-math's kapteyn::series, MATH 9.5), in units of
    u A and u B, A = sum n |c_n| and B = sum |c_n|, with x' = min(|x|, pi - |x|) <= pi/2 and t = tan(x'/2) <= 1;
    the second form is the first at x' for the coefficients (-1)^(n+1) c_n, its roundings the same.

    The computed d_k and b_k are the exact values of the recurrence at the computed lambda, with each step's
    roundings added: rho_k in d_k, at most u (|lambda b_{k+1} + c_k| + |d_k|), and sigma_k in b_k, at most u |b_k|.
    The recurrence's matrix has trace 2 cos x and determinant 1, its powers U_{m-1} A - U_{m-2}, so that rho_k
    reaches the sum times sin x U_{k-1}(cos x) = sin kx, at most 1, and sigma_k times sin kx - sin (k - 1) x, at most
    2 sin(x/2). As |U_m| <= 1/sin x and |U_m - U_{m-1}| <= sec(x/2), |lambda b_{k+1}| sums to at most 2 t A, |d_k|
    to sec(x/2) A, |c_k| to B, and 2 sin(x/2) |b_k| to sec(x/2) A. lambda's relative error e moves x by e t and the
    sum by at most e (k t + (1 - t^2)/2) |c_k| <= e k |c_k|; the product by sin x adds (sine + 1) |S| <= (sine + 1) B.
    Each term grows with t, so that the largest is at t = 1.

    Second order: the propagated errors e_k of the computed b_k and d_k are sums over j >= k of rho_j and sigma_j
    times entries of the matrix's powers, which the factors |lambda|, 1 and 2 sin(x/2) of the first-order terms
    multiply into at most 2 t + 2 sec(x/2) for rho_j and (4 + 4 sqrt 2) sin(x/2) for sigma_j; summed over the k <= j,
    at most N times, with sum |rho_j| <= u ((2 t + sec) A + B) and sum |sigma_j| sin(x/2) <= u sec A/2. And without
    N: the product by sin x on the first-order error, (sine + 1) times it; sin x/sin x^ within e/2 of 1 on the steps'
    terms; the fused step's (1 + u) on its own; and the change of x to second order, below e^2 times its first."""
    root2 = mpmath.sqrt(2)
    lam = 2 * sine_relative + 1
    first_a = 2 + 2 * root2 + lam
    first_b = 1 + sine_relative + 1
    rho_a, rho_b = 2 + root2, mpmath.mpf(1)
    second_a = (2 + 2 * root2) * rho_a + (4 + 4 * root2) * root2 / 2
    second_b = (2 + 2 * root2) * rho_b
    print("Reinsch's sum of a series of sines, absolute, A = sum n |c_n|, B = sum |c_n|:")
    show("lambda's relative error (u)", lam)
    show("the coefficient of u A", first_a)
    show("the coefficient of u B", first_b)
    show("second order: the coefficient of N u^2 A", second_a)
    show("second order: the coefficient of N u^2 B", second_b)
    show("second order over the first, at most (N u)", max(second_a / first_a, second_b / first_b))
    rest_a = (sine_relative + 1) * first_a + lam / 2 * (2 + 2 * root2) + rho_a + lam**2
    rest_b = (sine_relative + 1) * first_b + lam / 2 + rho_b + lam**2
    show("second order without N: the coefficient of u^2 A", rest_a)
    show("second order without N: the coefficient of u^2 B", rest_b)
    show("second order without N over the first, at most (u)", max(rest_a / first_a, rest_b / first_b))


def fourier(sine_relative: mpmath.mpf) -> None:
    """A stage of keptone-math's radix-2 transform (MATH 12.6), relative to its result in the 2-norm, in u. The
    twiddle w is within mu = sine u of its value, cos2pi's and sin2pi's relative errors on parts whose squares sum to
    1; each part of the product w b is one product and one fused step, within u of its part and u (1 + u) of the
    product's other term, (2 + u) u |w| |b| in all; and each part of the two sums rounds once, within u of the sum.
    With kappa = mu + (2 + u) u (1 + mu), the butterfly (a, b) -> (a + w b, a - w b) errs by at most
    sqrt 2 kappa |b| + sqrt 2 u (1 + kappa) |(a, b)|, and its result's norm is sqrt 2 |(a, b)|: eta = kappa + u (1 +
    kappa). Over t stages the errors grow as ((1 + eta)^t - 1) |y|, each stage being sqrt 2 times a unitary map."""
    u = mpmath.mpf(2) ** -53
    mu = sine_relative * u
    kappa = mu + (2 + u) * u * (1 + mu)
    eta = kappa + u * (1 + kappa)
    print("The discrete Fourier transform, a stage, relative in the 2-norm:")
    show("eta (u)", eta / u)
    show("((1 + eta)^t - 1)/t at t = 64 (u)", ((1 + eta) ** 64 - 1) / 64 / u)


def bluestein(sine_relative: mpmath.mpf) -> None:
    """The chirp and the products of keptone-math's transform of any length (MATH 12.7), in u. A chirp's phase
    m^2/(2N) mod 1, taken in [-1/2, 1/2] from the exact integer m^2 mod 2N over 2N, rounds once, within u of
    itself, so that the rotation turns by at most 2 pi u/2 = pi u; cos2pi and sin2pi add mu = sine u of the
    rotated value, of size 1 + pi u at most: pi u + mu (1 + pi u). A product of two complex numbers, each part one
    product and one fused step, is within (2 + u) u of the product of their sizes, as a butterfly's."""
    u = mpmath.mpf(2) ** -53
    mu = sine_relative * u
    chirp = mpmath.pi * u + mu * (1 + mpmath.pi * u)
    print("The transform of any length, a chirp and a product:")
    show("a chirp's error (u)", chirp / u)
    show("a product's error over the product of the sizes (u)", (2 + u) * u / u)


def relative_error(value: float, exact: mpmath.mpf) -> mpmath.mpf:
    """The relative error of a binary64 constant, in u."""
    return abs(mpmath.mpf(value) - exact) / abs(exact) / U


def series_terms(z: mpmath.mpf, a: int, b: int) -> tuple[int, mpmath.mpf, mpmath.mpf]:
    """The asymptotic series 1 - rho_1 (1 - rho_2 (...)), rho_j = (2j + a - 2)(2j + b - 2)/z^2, as keptone-math's
    bandlimited sums it: the count of its ratios taken, each while the term it makes exceeds 2^-62 and the ratio
    after it is below 1, the first term left out, which bounds the rest (DLMF 6.12), and the sum of the terms'
    magnitudes after the first."""
    r = 1 / z**2
    term, magnitudes = mpmath.mpf(1), mpmath.mpf(0)
    for j in range(64):
        ratio = (2 * j + a) * (2 * j + b) * r
        after = (2 * j + 2 + a) * (2 * j + 2 + b) * r
        if term * ratio <= mpmath.mpf(2) ** -62 or after >= 1:
            return j, term * ratio, magnitudes
        term *= ratio
        magnitudes += term
    raise ValueError


def residual_constants() -> dict[str, mpmath.mpf]:
    """The relative errors, in u, of the residuals' constants in binary64: pi, 1/pi, 1/pi^2, 1/(2 pi^2), 1/(2 pi^3)."""
    pi = mpmath.pi
    return {
        "pi": relative_error(math.pi, pi),
        "1/pi": relative_error(float.fromhex("0x1.45f306dc9c883p-2"), 1 / pi),
        "1/pi^2": relative_error(0.101_321_183_642_337_78, 1 / pi**2),
        "1/(2 pi^2)": relative_error(0.050_660_591_821_168_89, 1 / (2 * pi**2)),
        "1/(2 pi^3)": relative_error(0.016_125_767_216_599_744, 1 / (2 * pi**3)),
    }


def unit_sinc(v: mpmath.mpf) -> mpmath.mpf:
    """sinc v, 1 at 0."""
    return mpmath.sinpi(v) / (mpmath.pi * v) if v != 0 else mpmath.mpf(1)


def residuals_near(sine_relative: mpmath.mpf, sinc_relative: mpmath.mpf, errors: dict[str, mpmath.mpf]) -> None:
    """The band-limited residuals below y = |x| = 16 (keptone-math's bandlimited, MATH 12.8), absolute, in u.

    S(y), the integral of sinc from 0 to y, is the 10-point Gauss-Legendre rule's sum on [0, c], c = y - floor(y),
    and on the unit pieces [c + k, c + k + 1] after it, summed by two-sums. The first piece's values sinc(c x_m), of
    one sign, are within sinc's relative error and its slope, at most s, times the roundings of the node x_m and of
    c x_m, 2u c x_m; the rule's sum is within (ceil(n/2) + 2) u = 7u of it and the product by c a rounding. A later
    piece's values (-1)^k sin(pi a)/(pi (a + k)), a = c + x_m rounded, within u (c + 2 x_m) of c + x_m, are within
    the sine's, pi's, the product's, the quotient's and, from k = 1, the sum a + k's relative errors of sinc at a + k,
    which lies within u (c + 2 x_m) of its node, where sinc's slope is at most s, and from 1 on at most (1 + 1/pi)/v;
    their sum is within 7u of their magnitudes' sum, which from k = 1 is at most 1/(pi k). The rule errs by (n!)^4
    pi^(2n)/((2n + 1)^2 ((2n)!)^3) at most a piece, |sinc^(2n)| being at most pi^(2n)/(2n + 1). So S is within eps(y)
    = (A + B ln(1 + y)) u, B the later pieces' coefficient of 1/k, the sum of 1/k to floor(y) - 1 being at most 1 +
    ln(1 + y). T = (1/2 - S) - the correction, and the step that moves S from c + k to y rounded, round thrice,
    within u/4, u/4 and u/8."""
    pi = mpmath.pi

    def prime(v: mpmath.mpf) -> mpmath.mpf:
        return (mpmath.cospi(v) - unit_sinc(v)) / v

    slope = abs(prime(mpmath.findroot(lambda v: mpmath.diff(prime, v), mpmath.mpf(0.66))))
    n = 10
    rule = legendre_rule(n)
    truncation = mpmath.factorial(n) ** 4 * pi ** (2 * n) / ((2 * n + 1) ** 2 * mpmath.factorial(2 * n) ** 3) / U
    value_first = sine_relative + errors["pi"] + 2
    first = max(
        (sinc_relative + 7 + 1) * mpmath.quad(unit_sinc, [0, c]) + slope * c**2
        for c in grid(mpmath.mpf(0), mpmath.mpf(1))
    )
    after = max(
        sum(w * ((value_first + 7) * abs(unit_sinc(c + x)) + slope * (c + 2 * x)) for x, w in rule)
        for c in grid(mpmath.mpf(0), mpmath.mpf(1))[::16]
    )
    later = (value_first + 1 + 7) / pi + 2 * (1 + 1 / pi)
    accumulation = mpmath.mpf(16 * 16) * mpmath.mpf(0.59) * U
    rounding = mpmath.mpf(5) / 8
    ys = [mpmath.mpf(i) / 8 for i in range(16 * 8)]

    def residual(y: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
        t = mpmath.mpf(1) / 2 - mpmath.quad(unit_sinc, [0, y])
        e1 = -y * t + mpmath.cospi(y) / pi**2
        e2 = -(y**2 / 2) * t + y * mpmath.cospi(y) / (2 * pi**2) + mpmath.sinpi(y) / (2 * pi**3)
        return abs(e1), abs(e2)

    values = [residual(y) for y in ys]
    most_e1, most_e2 = max(v[0] for v in values), max(v[1] for v in values)
    print("The band-limited residuals, below y = 16, absolute:")
    show("|sinc'|, at most", slope)
    show("the first piece, at most (u)", first)
    show("the piece after it, at most (u)", after)
    show("a later piece k, at most over k (u)", later)
    show("the rule's truncation, a piece (u)", truncation)
    show("eps(y) = A + B ln(1 + y): A (u)", first + after + later + 18 * truncation + accumulation)
    show("eps(y): B (u)", later)
    show("|E1|, at most", most_e1)
    show("|E2|, at most", most_e2)
    show("E0: eps + this (u)", rounding)
    show("E1: y (eps + 0.625) + this (u)", (errors["1/pi^2"] + sine_relative + 1) / pi**2 + most_e1)
    show("E2: (y^2/2)(eps + 1.125) + this y (u)", (errors["1/(2 pi^2)"] + sine_relative + 2) / (2 * pi**2))
    show("E2: and this (u)", (errors["1/(2 pi^3)"] + sine_relative + 2) / (2 * pi**3) + most_e2)


def residuals_far(sine_relative: mpmath.mpf, errors: dict[str, mpmath.mpf]) -> None:
    """The band-limited residuals from y = |x| = 16 on (keptone-math's bandlimited, MATH 12.8), absolute, in u, with
    w = 1/(pi y) at most 1/(16 pi): A = 1 - z f(z) and D = 1 - z^2 g(z), z = pi y, by their asymptotic series, each
    to the term before its least or to its first below 2^-62, within that term of their sums; w = (1/pi)(1/y), r =
    w^2, zA = 2 w Sigma_A, A = zA w and D = (6r) Sigma_D, each a rounding; |zA| <= 2w, A <= 2w^2 and D <= 6w^2."""
    w = 1 / (16 * mpmath.pi)
    count_a, left_a, magnitudes_a = series_terms(1 / w, 3, 4)
    count_d, left_d, magnitudes_d = series_terms(1 / w, 4, 5)
    w_error = errors["1/pi"] + 2
    r_error = 2 * w_error + 1
    za = w_error + 1 + (r_error + 2) * magnitudes_a + left_a / U + 1
    d_error = 1 + r_error + 1 + (r_error + 2) * magnitudes_d + left_d / U + 1
    one_a = 1 + (za + w_error + 1) * 2 * w**2 / (1 - 2 * w**2)
    one_d = 1 + d_error * 6 * w**2 / (1 - 6 * w**2)
    e0 = (one_a + sine_relative + 2) + (one_d + sine_relative + w_error + 3) * w
    e0 += (w_error + errors["1/pi"] + 2) * (1 + w)
    e1 = (za + sine_relative) * 2 * w + one_d + sine_relative + 1 + (2 * w + 1)
    e1 += (w_error + errors["1/pi^2"] + 2) * (2 * w + 1)
    e2 = (za + sine_relative) * 2 * w + (d_error + sine_relative + 1) * 6 * w**2 + (2 * w + 6 * w**2)
    e2 += (errors["1/(2 pi^3)"] + 1) * (2 * w + 6 * w**2)
    print("The band-limited residuals, from y = 16 on, absolute, w = 1/(pi y) at most 1/(16 pi):")
    show("A's series: ratios taken at y = 16", mpmath.mpf(count_a))
    show("A's series: the term left out at y = 16 (u)", left_a / U)
    show("D's series: ratios taken at y = 16", mpmath.mpf(count_d))
    show("D's series: the term left out at y = 16 (u)", left_d / U)
    show("zA, relative (u)", za)
    show("A, relative (u)", za + w_error + 1)
    show("D, relative (u)", d_error)
    show("E0: this u w/pi", e0)
    show("E1: this u w/pi^2", e1)
    show("E2: this u w/(2 pi^3)", e2 / w)
    most = max(
        series_terms(mpmath.pi * mpmath.mpf(y) / 64, a, a + 1)[0] for y in range(16 * 64, 64 * 64) for a in (3, 4)
    )
    show("ratios taken from y = 16 on, at most", mpmath.mpf(most))


def residuals_window(sine_relative: mpmath.mpf) -> None:
    """Hann's window cos^2(pi v/2), cos2pi of v/4 squared, and an entry of the corrections, w(x/R) E_m(x): the
    window's relative error, its slope times the rounding of x/R, and the product's rounding."""
    edge = max(mpmath.pi / 2 * abs(v * mpmath.sinpi(v)) for v in grid(mpmath.mpf(0), mpmath.mpf(1)))
    print("Hann's window and the corrections:")
    show("the window's relative error (u)", 2 * sine_relative + 1)
    show("its slope times its argument's rounding, at most (u)", edge)
    show("an entry: its residual's bound and this |E_m| (u)", 2 * sine_relative + 2 + edge)


def halfband_nome(sine_relative: mpmath.mpf) -> None:
    """The nome of an elliptic halfband stage (keptone-math's halfband::nome, MATH 11.2), relative, in u, inputs
    exact. tan pi p is sin2pi over cos2pi of p/2, k its square; Delta = 1/2 - 2p rounds once, which moves sin pi Delta
    by at most u of itself (|x cot x| <= 1 below pi/2), sin2pi adds its own, the square root halves them and rounds,
    and k' divides it by the rounded square of the cosine. Where k <= 1/sqrt 2, lambda = (k k)/2 over (1 + k')
    (1 + sqrt k')^2: 1 + k' takes at most half of k''s error and rounds, as 1 + sqrt k' does of the root's, the
    square doubles its error and rounds, and the product and the quotient round. Elsewhere Delta is exact, 2p lying in
    [1/4, 1], and the complement's lambda is half of sin2pi over cos2pi of Delta/4. Jacobi's last step
    q <- lambda (1 + 2q^4)/(1 + q^8) adds 4u, its fused steps, product and quotient rounding once each, q^4's error
    weighing 2q^4 < 7e-6 of its sum, and the steps' residue and the terms left out below 1.5e-19 and 3.2e-22 of q.
    log2 q' errs by q''s error over ln 2 and by its own 0.81 ulp, at most 1.62u of itself, |log2 q'| being at least
    pi log2 e; (pi log2 e)^2, correctly rounded, and the quotient add 2u; and q = 2^(log2 q) errs by ln 2 |log2 q|
    times that and by exp2's 0.93 ulp, 1.86u."""
    s = sine_relative
    tangent = 2 * s + 1
    k = 2 * tangent + 1
    sine = 1 + s
    complement = sine / 2 + 1 + (2 * s + 1) + 1
    root = complement / 2 + 1
    denominator = (complement / 2 + 1) + (2 * (root / 2 + 1) + 1) + 1
    lam = (2 * k + 1) + denominator + 1
    q = mpmath.exp(-mpmath.pi)
    fourth = 4 * (lam + 5) + 3
    rest = 2 * q**4 * fourth + mpmath.mpf("1.5e-19") / U + mpmath.mpf("3.2e-22") / U
    step = 4 + rest
    complement_lambda = 2 * s + 1
    complement_q = complement_lambda + step
    log_absolute = complement_q / mpmath.log(2)
    log_relative = log_absolute / (mpmath.pi / mpmath.log(2)) + mpmath.mpf("1.62")
    exponent = log_relative + 2
    print("The nome of an elliptic halfband stage, relative:")
    show("k (u)", k)
    show("k' (u)", complement)
    show("lambda, k <= 1/sqrt 2 (u)", lam)
    show("q, k <= 1/sqrt 2 (u)", lam + step)
    show("the complement's lambda (u)", complement_lambda)
    show("q' (u)", complement_q)
    show("log2 q', absolute, beside 1.62u |log2 q'| (u)", log_absolute)
    show("log2 q', relative, at most (u)", log_relative)
    show("log2 q, relative (u)", exponent)
    show("q at e^-pi, k > 1/sqrt 2 (u)", mpmath.log(2) * (mpmath.pi / mpmath.log(2)) * exponent + mpmath.mpf("1.86"))


def halfband_response(sine_relative: mpmath.mpf) -> None:
    """The response of an elliptic halfband stage (keptone-math's halfband::response, MATH 11.2), absolute, in u,
    the coefficients exact and in (0, 1). A section's real part's numerator 2(1 + a^2) cos^2 - (1 - a)^2 takes
    1 + a^2 (u), the products by cos (u and the cosine's error each), the fused step (u) and (1 - a)^2 (3u); its
    terms are at most 2 and 1 times the denominator 4a cos^2 + (1 - a)^2, which errs by at most 4.91u of itself
    (its two positive terms' errors and its rounding); the imaginary part's -sin 2w (1 - a)(1 + a) errs by 4u and
    the sine's. So a section, of size 1, errs in its real part by 2 (2 + 2s) + 3 plus its size times the
    denominator's error and the quotient's u, and in its imaginary part by its size times 4 + s, the denominator's
    and the quotient's; sigma bounds their Euclidean sum on the unit circle. Each fused complex product of a path
    adds sigma of its section and 2u of its own; z^-1 errs by s; the sum rounds each part once; the halving is
    exact. So H errs by at most ((sigma + 2) n + s + 4)/2."""
    s = sine_relative
    denominator = max(1 + 2 * s, mpmath.mpf(3)) + 1
    real_fixed = 2 * (2 + 2 * s) + 3
    real_scaled = denominator + 2
    imaginary_scaled = 4 + s + denominator + 1
    sigma = real_fixed + max(real_scaled, imaginary_scaled)
    print("The response of an elliptic halfband stage, absolute:")
    show("the denominator, relatively (u)", denominator)
    show("a section, sigma (u)", sigma)
    show("H: the coefficient of n (u)", (sigma + 2) / 2)
    show("H: the constant (u)", (s + 4) / 2)


def kaiser_taps() -> None:
    """The taps of a Kaiser-windowed halfband (keptone-math's kaiser::taps, MATH 11.2), relative, in u, beta and d
    exact. A tap's q = (beta/(2d))^2 (d - n)(d + n): the quotient rounds once, 2d being exact for d below 2^52, its
    square doubles that and rounds, the product (d - n)(d + n) rounds once beyond 2^53, and the last product once;
    the norm's q = beta^2/4 rounds once. Each term of I_0's series is the one before times q/j^2, j^2 exact, so that
    the j-th errs by j (e + 2) for q's error e; the terms' j averages sqrt(q) I_1/I_0 < sqrt(q) = x/2; the two-sum
    keeps the additions' errors, so that the sum rounds once at the end, and the terms left out weigh at most 2^-56
    = 1/8 of u. The quotient of the two sums, 1/pi's representation, the product and the division by n round once
    each. With x at most |beta|, a tap is within (coefficient |beta| + constant) u; the terms of second order are
    below 10^-24 of it for |beta| below 714, where the norm stays finite."""
    tap_q = 1 + 2 * 1 + 1 + 1
    norm_q = mpmath.mpf(1)
    series = 1 + mpmath.mpf(1) / 8
    coefficient = (tap_q + 2) / 2 + (norm_q + 2) / 2
    constant = 2 * series + 4
    print("The taps of a Kaiser-windowed halfband, relative:")
    show("a tap's q (u)", tap_q)
    show("I_0: the coefficient of x/2 (u), the tap's", tap_q + 2)
    show("I_0: the constant (u)", series)
    show("a tap: the coefficient of |beta| (u)", coefficient)
    show("a tap: the constant (u)", constant)


def kaiser_bound(sine_relative: mpmath.mpf) -> None:
    """The bound of a Kaiser-windowed halfband's stopband (keptone-math's kaiser::bound, MATH 11.2).

    A point's sum of c_k cos k theta, theta at most pi/2, t = tan(theta/2) at most 1 and s = sec(theta/2) at most
    sqrt 2, at the point's lambda, which may be two binary64, absolute, in units of u A and u B, A = sum k |c_k| and
    B = sum |c_k|. A rounding r_j in delta_j, at most u (|lambda b_{j+1}| + 2 |c_j| + |delta_j|), the second binary64's
    fused product rounding c_j once more, reaches the sum times cos j theta, at most 1, and a rounding s_j in b_j, at
    most u |b_j|, times cos j theta - cos (j - 1) theta, at most 2 sin(theta/2). With b_k = sum over j >= k of
    c_j U_{j-k}(cos theta), |U_m| <= 1/sin theta and |U_m - U_{m-1}| <= s, |lambda b_{k+1}| sums to at most 2 t A,
    |delta_k| to s A and 2 sin(theta/2) |b_k| to s A; the last step rounds lambda's second binary64 halved times b_1
    plus c_0, at most |c_0|, then c_0 + delta_1, at most |c_0| + s B, and the fused step, at most |H| <= B. So at the
    exact b_k and delta_k the roundings reach the sum by at most u ((2 t + 2 s) A + (3 + s) B), largest at t = 1.

    The computed b_k and delta_k carry the roundings before them: r_j moves b_m by r_j U_{j-m} and delta_m by
    r_j (U_{j-m} - U_{j-m-1}), and s_j moves b_m by s_j (U_{j-m} - U_{j-m-1}) and delta_m by s_j times U's second
    difference, at most 2 t, at each of at most N = d + 1 levels m. With X = sum |r_j| and Y = 2 sin(theta/2)
    sum |s_j|, the excess of the roundings over their first-order bounds, u (|lambda| |e^b_{m+1}| + |e^delta_m|) in
    each r_m and u |e^b_m| in each s_m, sums to at most u N (2 t + s)(X + Y) in X and u N s (X + Y) in Y, so that
    X + Y is at most u_1 Z_0/(1 - (2 t + 2 s) N u_1), Z_0 the first order's sum and u_1 = u (1 + 2u); the last step's
    roundings of the computed values add terms of the second order without N. A and B as binary64 sums them, each
    term a product and at most d additions, lie within gamma_{d+2} of themselves. With w = (6d + 8) u at most 1/2,
    (2 + 2 sqrt 2) N u_1 + gamma_{d+2} is at most w and 1/(1 - w) at most 1 + 2w; 4.9 and 4.5, the first order's
    coefficients rounded up, cover the terms without N and E's own roundings; and the steps' underflows, at most
    2^-1075 at each fused product (an addition never underflows inexactly), (d + 1) 2^-1074 in all, lie within
    (d + 1) 2^-1073 with that factor too. So E = (u (4.9 A + 4.5 B) + (d + 1) 2^-1073)(1 + 2w).

    The points: sin2pi of the rounded i/(4J), or of (J - i)/(4J) beyond psi_i = pi/2, is within (1 + s)u of
    sin(psi_i/2), or of sin(psi'/2), psi' = pi - psi_i, the argument's rounding moving the sine by at most its own
    share as |x cot x| <= 1; its square adds a rounding, and the product by S another, so that sin^2(psi_i/2) S, or
    sin^2(psi'/2) S, is within rho = 2(1 + s) + 2 of its value relatively: up to pi/2, lambda/(-4); beyond,
    lambda = -4 S + 4 sin^2(psi'/2) S, its sum exact as two binary64. A relative change rho of sin^2(x/2) moves x by at
    most rho tan(x/2)/sqrt((1 - rho u)(1 - rho u tan^2(x/2))), x at most pi/2: at most the coefficient below times
    u, whatever d. S = sin2pi(p/2)^2 is within 2s + 1 of sin^2 pi p, which 8u covers; the divisor's cos2pi errs by s,
    and its turns' rounding by less than 0.1u. w reaches 1/2 at d = (2^52 - 8)/6, cos(pi/16 + 6.92 u d) 0 beyond."""
    root2 = mpmath.sqrt(2)
    first_a = 2 + 2 * root2
    first_b = 3 + root2
    growth = (2 + 2 * root2) * (1 + 2 * U)
    gamma = 1 / (1 - mpmath.mpf(1) / 12 - 2 * U)
    rho = 2 * (1 + sine_relative) + 2
    place = rho / (1 - rho * U)
    print("The bound of a Kaiser-windowed halfband's stopband:")
    show("a point's sum: the coefficient of u A", first_a)
    show("a point's sum: the coefficient of u B", first_b)
    show("the factor's coefficient of d u, at most", growth + gamma)
    show("the factor's constant term, in u, at most", growth + 2 * gamma)
    show("a point's sin^2, relatively (u)", rho)
    show("a point's place: the coefficient of u", place)
    show("d where w reaches 1/2", (2**52 - 8) / mpmath.mpf(6))
    show("d where the divisor reaches 0", 7 * mpmath.pi / 16 / (mpmath.mpf("6.92") * U))
    show("sin^2 pi p, relatively (u)", 2 * sine_relative + 1)


def kaiser_response(sine_relative: mpmath.mpf) -> None:
    """The response of a Kaiser-windowed halfband (keptone-math's kaiser::response, MATH 11.2), absolute, in u.
    The zero-phase sum is kaiser_bound's at theta = 2 pi |r| or pi - 2 pi |r|, at most pi/2, with lambda's error now
    a change of the frequency: sin2pi or cos2pi of r/2, the halving exact, within s, its square 2s + 1, which moves
    the sum by at most that times t A, as kapteyn_series has it. The phase r d is a two-product, its whole part
    taken off exactly and its parts added once, within u/2 of a turn, pi u of an angle; cos2pi and sin2pi err by s
    relatively, and the two products by u, which, on the unit circle, add (pi + s + 1)|H|."""
    root2 = mpmath.sqrt(2)
    lam = 2 * sine_relative + 1
    print("The response of a Kaiser-windowed halfband, absolute:")
    show("the zero-phase sum: the coefficient of u A", 2 + 2 * root2 + lam)
    show("the zero-phase sum: the coefficient of u B", 2 + root2)
    show("the phase and the products: the coefficient of u |H|", mpmath.pi + sine_relative + 1)


def droop_errors() -> dict[str, mpmath.mpf]:
    """The relative errors, in u, of the droop equaliser's constants in binary64: ln 2, log2 e, ln 10/20 as binary64
    computes it, and K = ln(1 + e^-8) and k = e^-8/(1 + e^-8) correctly rounded."""
    log2 = mpmath.log(2)
    nepers = mpmath.log(10) / 20
    soft = mpmath.log(1 + mpmath.exp(-8))
    knee = mpmath.exp(-8) / (1 + mpmath.exp(-8))
    return {
        "ln2": abs(binary64("0x1.62e42fefa39efp-1") - log2) / log2 / U,
        "log2e": abs(binary64("0x1.71547652b82fep0") - 1 / log2) * log2 / U,
        "nepers": abs(mpmath.mpf(float.fromhex("0x1.26bb1bbb55516p1") / 20.0) - nepers) / nepers / U,
        "K": abs(mpmath.mpf(float(soft)) - soft) / soft / U,
        "k": abs(mpmath.mpf(float(knee)) - knee) / knee / U,
    }


def droop_cap_slope(rho: mpmath.mpf) -> mpmath.mpf:
    """|dF/dC'| C'/min(b, C') at b = rho C', F the soft minimum."""
    k = mpmath.log(1 + mpmath.exp(-8))
    y = 8 * abs(1 - rho)
    s = mpmath.exp(-y) / (1 + mpmath.exp(-y))
    q = k - mpmath.log(1 + mpmath.exp(-y))
    if rho <= 1:
        return abs(q / 8 + s * rho) / rho
    return abs(1 + q / 8 - s * rho)


def droop_below(z: mpmath.mpf, errors: dict[str, mpmath.mpf]) -> mpmath.mpf:
    """The target's local roundings below the cap, over u b, at z = b/w."""
    e = mpmath.expm1(z)
    a = mpmath.exp(-8) / (1 + mpmath.exp(-8)) * e
    share = a / ((1 + a) * mpmath.log1p(a))
    growth = z * mpmath.exp(z) / e
    relative = 2 + share * (errors["k"] + 1 + 2 + growth * (2 + errors["log2e"])) + errors["ln2"] + 1
    return mpmath.log1p(a) / z * relative + 1


def droop_above(y: mpmath.mpf, errors: dict[str, mpmath.mpf]) -> mpmath.mpf:
    """The target's local roundings above the cap, over u C', at y = (b - C')/w."""
    k = mpmath.log(1 + mpmath.exp(-8))
    s = mpmath.exp(-y) / (1 + mpmath.exp(-y))
    soft = mpmath.log(1 + mpmath.exp(-y))
    inner = s * (2 + y * (3 + errors["log2e"])) + soft * (2 + errors["ln2"]) + abs(k - soft) + errors["K"] * k
    return inner / 8 + (1 + k / 8)


def droop_map(y: mpmath.mpf) -> mpmath.mpf:
    """The error of the place t' = t_p + (1/2 - t_p) s, over u in turns, at y = 1 - x, for 1/2 - t_p at most 1/2."""
    cs = [mpmath.mpf(35) / 32, -mpmath.mpf(35) / 64, mpmath.mpf(7) / 32, -mpmath.mpf(5) / 128]
    y2 = y * y
    h1 = cs[2] + cs[3] * y2
    h2 = cs[1] + h1 * y2
    h3 = cs[0] + h2 * y2
    v = h3 * y2
    horner = (abs(h1) * y2 * y2 + abs(h2) * y2 + abs(h3)) * y2 + abs(v)
    dv_dy2 = cs[0] + 2 * cs[1] * y2 + 3 * cs[2] * y2**2 + 4 * cs[3] * y2**3
    slope_y = (35 * y - 35 * y**3 + 21 * y**5 - 5 * y**7) / 16
    s = mpmath.mpf(93) / 128 - v
    return (slope_y * 3 + abs(dv_dy2) * y2 + horner + abs(s) + s) / 2 + mpmath.mpf(1) / 2


def droop() -> None:
    """The droop equaliser's target and the function fitted (keptone-math's droop::target and droop::fitted, MATH
    10.7), absolute, in units of u r, to first order; sinc within 1.96 ulp of its value, log2, log2p1, exp2 and
    exp2m1 within 1 ulp, so 2u relatively, and every operation's rounding u.

    The boost b = -(r ln 2) log2 sinc t: sinc t in [2/pi, 1) within 1.96u moves log2 by 1.96u/(s ln 2), log2 adds 2u
    of itself, and ln 2's representation, the product r ln 2 and the product by the logarithm add theirs, so that b
    is within u(1.96/s + b_max (4 + d2)) r, b at most b_max r = r ln(pi/2). The cap C' = C fl(ln 10/20) errs by
    (dN + 1)u relatively. The soft minimum F(b, C') = min(b, C') + (C'/8)(K - ln(1 + e^-y)), y = |C' - b|/(C'/8) and
    K = ln(1 + e^-8), has slopes dF/db in (0, 1) and |dF/dC'| at most (1 + K/8) min(b, C')/C', which the sweep
    below confirms, so that b's error reaches F by at most itself and C''s by at most (dN + 1)(1 + K/8) b_max r.

    Below the cap, with z = b/w at most 8, w = C'/8: F = b - w ln(1 + k e^z - k), k = e^-8/(1 + e^-8), from b/w
    and the product by log2 e (2u and log2 e's representation, which reach exp2m1's result times z e^z/(e^z - 1)),
    exp2m1 (2u), k's representation and the product by it, log2p1 (2u of itself, and its argument's error times
    A/((1 + A) ln(1 + A))), and the product by ln 2, each relative to w ln(1 + A) <= b ln(1 + A)/z; the fused step
    adds u|F|, at most u b. Above it, with y = (b - C')/w: F = C' + w(K - ln(1 + e^-y)), from b - C', the division
    and the product by log2 e (3u and log2 e's, which reach exp2's result times y), exp2 (2u), log2p1 (2u of itself
    and its argument's error times e^-y/(1 + e^-y)), ln 2's and K's representations and the fused step (u|q|), all
    times w, and the last fused step, u|F| <= u C'(1 + K/8), C' below b. Either is at most b_max r times its sup.

    The function fitted above the passband, T(t) = L(t_p + (1/2 - t_p) s(x)): x from t - t_p and 1/2 - t_p within
    3u relatively, y = 1 - x within 3u, V(y) by Horner's fused steps in y^2 after y^2's rounding, s = 93/128 - V and
    t' from one fused step, within the sup below of t' in turns; L's slope in t is at most 2 pi r g(pi) = 2r."""
    errors = droop_errors()
    k = mpmath.log(1 + mpmath.exp(-8))
    b_max = mpmath.log(mpmath.pi / 2)
    s_min = 2 / mpmath.pi - mpmath.mpf("1.96") * U
    db = mpmath.mpf("1.96") / s_min + b_max * (4 + errors["ln2"])
    steps = [mpmath.mpf(i) / 512 for i in range(1, 512 * 8 + 1)]
    slope = max(*(droop_cap_slope(mpmath.mpf(r) / 64) for r in range(1, 64 * 8 + 1)), 1 + k / 8)
    dc = (errors["nepers"] + 1) * slope
    local_below = max(droop_below(z, errors) for z in steps)
    far = [mpmath.mpf(2) ** j for j in range(4, 11)]
    local_above = max(droop_above(y, errors) for y in [mpmath.mpf(0), *steps, *far])
    target = db + b_max * (dc + max(local_below, local_above))
    shift = max(droop_map(mpmath.mpf(i) / 4096) for i in range(4097))
    print("The droop equaliser's target, absolute, in u r (MATH 10.7):")
    show("ln 2's representation, relatively (u)", errors["ln2"])
    show("log2 e's", errors["log2e"])
    show("ln 10/20's", errors["nepers"])
    show("K = ln(1 + e^-8)'s", errors["K"])
    show("k = e^-8/(1 + e^-8)'s", errors["k"])
    knee = mpmath.exp(-8) / (1 + mpmath.exp(-8))
    nepers = float.fromhex("0x1.26bb1bbb55516p1") / 20.0
    print(f"  K and k in binary64: {float(k).hex()}, {float(knee).hex()}; ln 10/20: {nepers.hex()}")
    show("b, the coefficient of u r", db)
    show("|dF/dC'| C'/min(b, C'), at most", slope)
    show("the cap's error through F, over u b_max r", dc)
    show("below the cap, the local roundings over u b", local_below)
    show("above it, over u C'", local_above)
    show("the target: the coefficient of u r", target)
    show("t' in turns, at most (u)", shift)
    show("the function fitted: the coefficient of u r", target + 2 * shift)


def droop_taps(exponential_below: mpmath.mpf) -> None:
    """The equaliser's first tap, e^(c_0) as keptone-math's droop::taps takes it, exp2 of c_0 log2 e, relatively, in
    u: the product and log2 e's representation move the exponent by (1 + d_e)u of c_0 log2 e, which 2^x's slope
    ln 2 makes (1 + d_e)u |c_0|, and exp2 adds its own error, at most its error in ulp below 1, twice that
    relatively."""
    log2 = mpmath.log(2)
    de = abs(binary64("0x1.71547652b82fep0") - 1 / log2) * log2 / U
    print("The droop equaliser's first tap, relatively (u):")
    show("the coefficient of |c_0|", 1 + de)
    show("exp2's own", 2 * exponential_below)


def binary64(text: str) -> mpmath.mpf:
    """A binary64 written as a hexadecimal float, as mpmath's."""
    return mpmath.mpf(float.fromhex(text))


def ulp_in_u(v: mpmath.mpf) -> mpmath.mpf:
    """The spacing of binary64 at |v|, in u, for v normal."""
    return 2 * mpmath.mpf(2) ** mpmath.floor(mpmath.log(abs(v), 2))


def kernel_bound(cs: list[mpmath.mpf], c0: mpmath.mpf, c1: mpmath.mpf, points: list[mpmath.mpf]) -> tuple:
    """A kernel t (c0 + c1 t + t^2 Q(t)), c0 + c1 t a double-double and t^2 Q rounded: the largest |t^2 Q| beside
    the sum, the least sum, Horner's bound on Q, and the error of the sum relative to it (u): t^2 Q within Horner's
    bound and 2u (t^2 and the product), and the one addition that brings it in, u."""
    ratio = steps = relative = mpmath.mpf(0)
    least = mpmath.inf
    for t in points:
        q, rounding, _ = horner(cs, t)
        second = abs(t * t * q)
        total = abs(c0 + c1 * t + t * t * q)
        least = min(least, total)
        ratio, steps = max(ratio, second / total), max(steps, rounding)
        relative = max(relative, second * (rounding + 3) / total)
    return ratio, least, steps, relative


def logarithm(c: Coefficients) -> None:
    """log2's kernel, t (c0 + c1 t + t^2 Q(t)) for fl(sqrt 2)/2 - 1 <= t < fl(sqrt 2) - 1, t exact."""
    cs = [c[f"LOG2_{k}"] for k in range(2, 23)]
    c0, c1 = c["LOG2_0_HI"] + c["LOG2_0_LO"], c["LOG2_1_HI"] + c["LOG2_1_LO"]
    root = binary64("0x1.6a09e667f3bcdp0")
    ratio, least, steps, relative = kernel_bound(cs, c0, c1, grid(root / 2 - 1, root - 1))
    approximation = mpmath.mpf("2.19e-19") / U
    kernel = relative + approximation
    print("log2(1 + t), fl(sqrt 2)/2 - 1 <= t < fl(sqrt 2) - 1:")
    show("t^2 Q beside the sum, at most", ratio)
    show("the sum, at least", least)
    show("Q from Horner's steps, within (u)", steps)
    show("the sum, within (u, relative)", relative)
    show("with the polynomial's own bound (u, relative)", kernel)
    # The result is the kernel's double-double rounded once (k = 0), or k plus it, summed exactly but for terms of
    # the order of u^2 and rounded once. |log2(1 + t)| is at most log2(fl(sqrt 2)), a little above 1/2, and
    # |k + log2(1 + t)| at least 1 - log2(fl(sqrt 2)), a little below: the kernel's error is at most its own
    # relative error times |log2(1 + t)| u, beside an ulp of the result of at least u/2 there.
    top = mpmath.log(root, 2)
    show("|log2(1 + t)|, at most", top)
    show("log2 and log2p1, error at most (ulp)", kernel * max(1, top / (ulp_in_u(1 - top) / 1)) + mpmath.mpf(0.5))


def exponential_minus_one(c: Coefficients) -> None:
    """exp2m1's kernel, r (c0 + c1 r + r^2 Q(r)) for |r| <= 1/2, r exact."""
    cs = [c[f"EXP2M1_{k}"] for k in range(2, 12)]
    c0, c1 = c["EXP2M1_0_HI"] + c["EXP2M1_0_LO"], c["EXP2M1_1_HI"] + c["EXP2M1_1_LO"]
    ratio, least, steps, relative = kernel_bound(cs, c0, c1, grid(mpmath.mpf(-1) / 2, mpmath.mpf(1) / 2))
    approximation = mpmath.mpf("2.41e-19") / U
    kernel = relative + approximation
    print("2^r - 1, |r| <= 1/2:")
    show("r^2 Q beside the sum, at most", ratio)
    show("the sum, at least", least)
    show("Q from Horner's steps, within (u)", steps)
    show("the sum, within (u, relative)", relative)
    show("with the polynomial's own bound (u, relative)", kernel)
    show("for |z| <= 1/2, error at most (ulp)", kernel + mpmath.mpf(0.5))
    # Beyond, the result is (2^k - 1) + 2^k D, D = 2^r - 1, summed exactly but for terms of the order of u^2 and
    # rounded once: D's error is at most its relative error times 2^k |D| u, beside an ulp of the result.
    worst, at = mpmath.mpf(0), None
    for k in range(-54, 61):
        for r in grid(mpmath.mpf(-1) / 2, mpmath.mpf(1) / 2):
            if k == 0 or (k == 1 and r == mpmath.mpf(-1) / 2) or (k == -1 and r == mpmath.mpf(1) / 2):
                continue
            d = mpmath.power(2, r) - 1
            result = mpmath.power(2, k) * (1 + d) - 1
            ratio_here = mpmath.power(2, k) * abs(d) / ulp_in_u(result)
            if ratio_here > worst:
                worst, at = ratio_here, (k, r)
    show(f"2^k |D| beside an ulp of the result, at most (u; at k = {at[0]}, r = {mpmath.nstr(at[1], 3)})", worst)
    show("beyond, error at most (ulp)", kernel * worst + mpmath.mpf(0.5))


def main() -> int:
    """Print the report."""
    c = coefficients()
    sin_ulp, sin_relative = sine(c)
    cos_ulp, cos_relative = cosine(c)
    print("sin2pi and cos2pi, either kernel:")
    show("error, at most (ulp)", max(sin_ulp, cos_ulp))
    show("relative error, at most (u)", max(sin_relative, cos_relative))
    exponential(c)
    exponential_minus_one(c)
    logarithm(c)
    sinc_series(c)
    prime_ulp = sinc_derivative(c)
    sine_relative = max(sin_relative, cos_relative)
    sinc_relative, prime_absolute = sinc_and_closed_form(max(sin_ulp, cos_ulp), sine_relative)
    adaa(sine_relative, sinc_relative)
    triangular(sine_relative, sinc_relative, prime_ulp, prime_absolute)
    kepler_sides(sine_relative, sinc_relative, prime_ulp, prime_absolute)
    kepler_cusp(sine_relative, sinc_relative)
    kapteyn_series(sine_relative)
    fourier(sine_relative)
    bluestein(sine_relative)
    errors = residual_constants()
    residuals_near(sine_relative, sinc_relative, errors)
    residuals_far(sine_relative, errors)
    residuals_window(sine_relative)
    halfband_nome(sine_relative)
    halfband_response(sine_relative)
    kaiser_taps()
    kaiser_bound(sine_relative)
    kaiser_response(sine_relative)
    droop()
    droop_taps(mpmath.mpf("0.8559"))
    return 0


if __name__ == "__main__":
    sys.exit(main())

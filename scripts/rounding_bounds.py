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


def sinc_beyond(sine_relative: mpmath.mpf) -> None:
    """sinc from |u| = 2^-6 on, from the bound of sin2pi."""
    print("sinc u, |u| >= 2^-6:")
    show("the sine's relative error, at most (u)", sine_relative)
    show("error, at most (ulp)", sine_relative + mpmath.mpf(0.5))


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
    sine_relative = max(sin_relative, cos_relative)
    sinc_beyond(sine_relative)
    fourier(sine_relative)
    bluestein(sine_relative)
    return 0


if __name__ == "__main__":
    sys.exit(main())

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
    """The sine of Kepler's solver, c1 t + t^3 P(t^2) for |t| <= 1/8: its error in ulp, and relative in u."""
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
    """Its cosine, 1 + c2 t^2 + t^4 Q(t^2) for |t| <= 1/8: its error in ulp, and relative in u."""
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


def main() -> int:
    """Print the report."""
    c = coefficients()
    sin_ulp, sin_relative = sine(c)
    cos_ulp, cos_relative = cosine(c)
    print("The sine and the cosine of the solver of Kepler's equation, either kernel:")
    show("error, at most (ulp)", max(sin_ulp, cos_ulp))
    show("relative error, at most (u)", max(sin_relative, cos_relative))
    sinc_series(c)
    # What follows takes sin2pi and cos2pi, mutos-math's, within 0.503 ulp of their exact values, at
    # most 1.006u of them.
    sine_relative = mpmath.mpf("1.006")
    sinc_beyond(sine_relative)
    fourier(sine_relative)
    bluestein(sine_relative)
    return 0


if __name__ == "__main__":
    sys.exit(main())

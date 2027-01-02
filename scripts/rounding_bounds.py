#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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
SPREADING = ROOT / "crates" / "keptone-math" / "src" / "spreading.rs"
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


def show(what: str, value: mpmath.mpf) -> None:
    """One line of the report."""
    print(f"  {what}: {mpmath.nstr(value, 4)}")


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


def fed(sine_relative: mpmath.mpf, largest: float = 0.95) -> None:
    """The sine that hears itself (lanes.rs): what is left of its equation at a result, y - sin(phase + beta y), over
    the phases and the differences delta = beta y that |beta| up to a number has."""
    sines = [mpmath.mpf((-1) ** k) / mpmath.factorial(2 * k + 1) for k in range(1, 9)]
    cosines = [mpmath.mpf((-1) ** k) / mpmath.factorial(2 * k) for k in range(1, 10)]
    points, worst = 256, mpmath.mpf(0)
    for i in range(points + 1):
        delta = mpmath.mpf(largest) * i / points
        square, turned, fallen = delta**2, mpmath.sin(delta), mpmath.cos(delta) - 1
        value, rounding, moved = horner(sines, square)
        # delta^3 P by two products and P's own, and the sum with delta; delta^2 Q by P's like and a product.
        of_turned = abs(delta * square * value) * (2 + rounding + moved) + turned
        value, rounding, moved = horner(cosines, square)
        of_fallen = abs(fallen) * (2 + rounding + moved)
        for j in range(points):
            sine, cosine = mpmath.sin(2 * mpmath.pi * j / points), mpmath.cos(2 * mpmath.pi * j / points)
            total = sine * mpmath.cos(delta) + cosine * turned
            if delta > largest * abs(total):
                continue
            given = [sine_relative * abs(x) for x in (sine, cosine)]
            error = given[0] * mpmath.cos(delta) + given[1] * turned + abs(cosine) * of_turned
            error += abs(sine) * of_fallen + abs(sine * fallen) + abs(total - sine) + abs(total)
            # The last step's sum, and what it leaves out: 9.3 (2^-14)^4 and (2^-14)^4/24.
            last = abs(total) + (mpmath.mpf("9.3") + mpmath.mpf(1) / 24) / 8
            worst = max(worst, error + (1 + largest) * last)
    print(f"The sine that hears itself, |beta| <= {largest}, in u:")
    show("what is left of its equation", worst)


def spreading() -> None:
    """What a value at a place s from -1 to 1 of its cell gives a point of the grid, whose weight is a polynomial in s:
    its even powers and its odd ones by fused steps of their own from the highest down, and the sum or the difference of
    the two. v s^m is within m u of itself, each coefficient within half a unit in its last place, and each step's sum
    rounds by as much; beside the largest weight, 1 (keptone-math's kernel)."""
    text = SPREADING.read_text(encoding="utf-8")
    text = text[text.index("static SPREAD") : text.index("static UNDOING")]
    found = [
        struct.unpack("<d", struct.pack("<Q", int(bits.replace("_", ""), 16)))[0]
        for bits in re.findall(r"from_bits\(0x([0-9a-f_]+)\)", text)
    ]
    rows = [found[row : row + 8] for row in range(0, len(found), 8)]

    def half(x: float) -> float:
        """Half a unit in the last place, in u."""
        return 2.0 ** (math.frexp(x)[1] - 1) if x else 0.0

    worst = 0.0
    for point in range(8):
        for step in range(-POINTS, POINTS + 1):
            s, sums, error = step / POINTS, [0.0, 0.0], 0.0
            for m in reversed(range(16)):
                c = rows[m][point]
                sums[m % 2] += c * s**m
                error += (m * abs(c) + half(c)) * abs(s) ** m + half(sums[m % 2])
            worst = max(worst, error + max(half(sums[0] + sums[1]), half(sums[0] - sums[1])))
    print("The spreading of the output's kernel:")
    show("what a value gives a point, beside its size (u)", mpmath.mpf(worst))


def outputs() -> None:
    """An operator's output g (h + l) beside g sin of its phase, h the rounded S + D t and l all else: what the product
    of S and the cosine's polynomial errs by, and that of the sine's and h - S, and the roundings of l and of g l. A
    polynomial's last step rounds by u of it, as its first coefficient does; the others, t^2 times smaller, give a tenth
    of that at the most."""
    print("An operator's output, beside that of its phase, in units of its last place:")
    for count, points in ((128, 64), (16, 512)):
        worst = 0.0
        for n in range(count):
            angle = 2 * math.pi * n / count
            sine, slope = math.sin(angle), 2 * math.pi * math.cos(angle)
            for k in range(-points, points + 1):
                t = k / points / (2 * count)
                if t == 0.0 or (n % (count // 2) == 0 and k == 0):
                    continue
                turn = 2 * math.pi * t
                even, odd = abs(sine * (math.cos(turn) - 1)), abs(slope * t * (math.sin(turn) / turn - 1))
                # A product's polynomial 2.1, t^2 1, the product 1, their sum 1/2 each and that of l 1.
                rest = 5.6 * (even + odd)
                small = abs(sine * (math.cos(turn) - 1) + slope * t * (math.sin(turn) / turn - 1))
                worst = max(worst, (rest + small) / abs(math.sin(angle + turn)))
        show(f"by a table of {count} parts of a turn", mpmath.mpf(0.5 + worst))


def main() -> int:
    """Print the report."""
    c = coefficients()
    sinc_series(c)
    # What follows takes sin2pi and cos2pi, mutos-math's, within 0.503 ulp of their exact values, at
    # most 1.006u of them.
    sine_relative = mpmath.mpf("1.006")
    sinc_beyond(sine_relative)
    fourier(sine_relative)
    bluestein(sine_relative)
    fed(sine_relative)
    spreading()
    outputs()
    return 0


if __name__ == "__main__":
    sys.exit(main())

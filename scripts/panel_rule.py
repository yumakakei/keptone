#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the rules of the output's panels for keptone-math: 8 to 128 nodes on [0, 1] and their weights, and the regions
about a panel by which what they leave out is bounded.

    python3 scripts/panel_rule.py

The nodes of the rule of n are the roots t of the Legendre polynomial P_n and the weights the integrals over [-1, 1] of
the polynomials of degree n - 1 that are 1 at one of them and 0 at the others, taken from [-1, 1] to [0, 1]. Those
of 64 and more have t moved by a polynomial g before that, arcsin's series up to t^9 scaled to give 1 at 1, and the
weights times its slope g'(t) (docs/MATH.md section 12.8). Each node is written as two binary64.

The roots, and the weights 2/((1 - t^2) P_n'(t)^2) at them, come from Newton's iteration at 120 digits from Chebyshev's
estimates of the roots, and are checked against mpmath's own rules; and each rule by the monomials that it integrates
exactly, up to degree (2n - d)/d for a g of degree d, which is 1 where the nodes stay. Every number is the binary64
nearest to its value at 120 digits, every one of which lies farther from a tie than 2^-100 of itself, which the script
checks, so that the rounding is the correct one.

A region is an ellipse for the rules whose nodes stay, and for the others a rectangle that holds what g makes of one:
the script checks that at points of the ellipse as close as g's slope asks for, since g's real and imaginary parts and
the size of its slope are the largest on the ellipse itself. With each go its height, how wide it is and what each rule
leaves out of the integral of a function that is no larger than 1 inside it, every number the least binary64 that is
not below its value.

It writes crates/keptone-math/src/panel_rule.rs, the same every time.
"""

import math
import struct
from fractions import Fraction
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "src" / "panel_rule.rs"
# The counts of nodes, and whether they are moved, the fewest first.
KINDS = (*((n, False) for n in range(8, 57, 8)), *((n, True) for n in (64, 72, 80, 96, 112, 128)))
# The terms of what moves them, from t on every second one.
TERMS = (40320, 6720, 3024, 1800, 1225)
# The largest slope of what moves them on the ellipses that the regions of those rules hold, and how far these reach
# from the panel's middle, 1/2 + WIDER h^2 where they are h lengths of the panel high.
SLOPE, WIDER = Fraction(256, 100), Fraction(36, 10)
# The regions, by how high they are in lengths of the panel and whether they tell of the rules whose nodes are moved.
MOVED, STILL = (0.11, 0.14, 0.18), (0.11, 0.14, 0.18, 0.25, 0.35, 0.5, 0.75, 1.2, 2.5)
REGIONS = (*((h, True) for h in MOVED), *((h, False) for h in STILL))

DIGITS = 120
TOLERANCE = mpmath.mpf(10) ** (-DIGITS + 10)

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/panel_rule.py with mpmath; do not edit.

//! The rules of the output's panels, as [`crate::panel`] takes them: the nodes on
//! [0, 1], what each leaves of its value, and the weights, by eights, every number the
//! binary64 nearest to its value.

use crate::panel::{Region, Rule};
"""


def legendre(n: int, t: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """P_n(t) and P_n'(t), by the three-term recurrence."""
    below, value = mpmath.mpf(1), t
    for k in range(2, n + 1):
        below, value = value, ((2 * k - 1) * t * value - (k - 1) * below) / k
    derivative = n * (t * value - below) / (t * t - 1)
    return value, derivative


def gauss(n: int) -> list[tuple[mpmath.mpf, mpmath.mpf]]:
    """The roots of P_n and their weights on [-1, 1], in ascending order of the roots, checked against mpmath's."""
    pairs = []
    for i in range(1, n + 1):
        t = mpmath.cos(mpmath.pi * (i - mpmath.mpf(1) / 4) / (n + mpmath.mpf(1) / 2))
        for _ in range(100):
            value, derivative = legendre(n, t)
            step = value / derivative
            t -= step
            if abs(step) < mpmath.mpf(10) ** (-DIGITS + 5):
                break
        _, derivative = legendre(n, t)
        pairs.append((t, 2 / ((1 - t * t) * derivative**2)))
    pairs.sort()
    theirs = sorted(zip(*mpmath.gauss_quadrature(n, "legendre"), strict=True))
    for (root, weight), (t, w) in zip(pairs, theirs, strict=True):
        if abs(root - t) > TOLERANCE or abs(weight - w) > TOLERANCE:
            raise ValueError(f"rule {n}: a root or its weight differs from mpmath's")
    return pairs


def rule(n: int, *, moved_ones: bool) -> list[tuple[mpmath.mpf, mpmath.mpf]]:
    """The rule's nodes and weights on [0, 1], in ascending order of the nodes, checked by monomials."""
    terms = TERMS if moved_ones else (1,)
    pairs = []
    for t, w in gauss(n):
        moved = mpmath.fsum(term * t ** (2 * j + 1) for j, term in enumerate(terms)) / sum(terms)
        slope = mpmath.fsum((2 * j + 1) * term * t ** (2 * j) for j, term in enumerate(terms)) / sum(terms)
        pairs.append(((1 + moved) / 2, w * slope / 2))
    highest = 2 * len(terms) - 1
    for degree in range((2 * n - highest) // highest + 1):
        integral = sum(weight * node**degree for node, weight in pairs)
        if abs(integral - mpmath.mpf(1) / (degree + 1)) > TOLERANCE:
            raise ValueError(f"rule {n}: degree {degree} is not integrated exactly")
    return pairs


def exactly(value: mpmath.mpf | Fraction) -> Fraction:
    """A value as an exact fraction."""
    if isinstance(value, Fraction):
        return value
    mantissa, exponent = mpmath.mpf(value).man_exp
    magnitude = Fraction(mantissa) * Fraction(2) ** exponent
    return -magnitude if value < 0 else magnitude


def nearest(value: mpmath.mpf | Fraction) -> float:
    """The binary64 nearest to a value, which must lie farther from a tie than 2^-100 of itself."""
    exact = exactly(value)
    if exact < 0:
        return -nearest(-exact)
    rounded = float(exact)
    if exact >= Fraction(rounded):
        room = Fraction(math.ulp(rounded)) / 2 - (exact - Fraction(rounded))
    else:
        room = (Fraction(rounded) - Fraction(math.nextafter(rounded, 0.0))) / 2 - (Fraction(rounded) - exact)
    if room <= abs(exact) / 2**100:
        raise ValueError(f"{float(exact)!r} lies too near a tie")
    return rounded


def least(value: mpmath.mpf) -> float:
    """The least binary64 that is not below a value from 0 on."""
    rounded = float(value)
    return rounded if mpmath.mpf(rounded) >= value else math.nextafter(rounded, math.inf)


def check_moved(height: float) -> None:
    """Whether what g makes of an ellipse sum(TERMS)/TERMS[0] times as high lies in the region so high, and g's slope
    within SLOPE on it.

    Between two of the points of the ellipse x = a cos s + i b sin s that it takes, g goes no further from its value at
    the nearer than SLOPE a times half their distance in s, and its slope no further than its own largest slope there
    times as much; |x| is a at the most. They are taken in binary64, whose rounding is far less than what is left.
    """
    total = sum(TERMS)
    b = 2 * height * total / TERMS[0]
    a = math.sqrt(1 + b * b)
    points = 1 << 18
    half_step = math.pi / 4 / points
    slope, wide = float(SLOPE), 1 + 2 * float(WIDER) * height**2
    second = sum((2 * j + 1) * 2 * j * term * a ** (2 * j - 1) for j, term in enumerate(TERMS) if j) / total
    # By its symmetry a quarter of the ellipse says all.
    for k in range(points + 1):
        x = a * math.cos(2 * half_step * k) + 1j * b * math.sin(2 * half_step * k)
        square = x * x
        value = derivative = 0j
        for j in reversed(range(len(TERMS))):
            value = value * square + TERMS[j] / total
            derivative = derivative * square + (2 * j + 1) * TERMS[j] / total
        value *= x
        gone = slope * a * half_step
        steepest = abs(derivative) + second * a * half_step
        if value.imag + gone > 2 * height or value.real + gone > wide or steepest > slope:
            raise ValueError(f"a region {height} high does not hold what the nodes' moving makes of its ellipse")


def region(height: float, *, moved_ones: bool) -> tuple[float, float, list[float]]:
    """Half the width of a region in lengths of the panel, the nodes an octave, and what each rule leaves out."""
    h = mpmath.mpf(height)
    slope, across = mpmath.mpf(1), 2 * h
    half_width = mpmath.sqrt(1 + 4 * h**2) / 2
    if moved_ones:
        check_moved(height)
        slope = mpmath.mpf(SLOPE.numerator) / SLOPE.denominator
        across *= mpmath.mpf(sum(TERMS)) / TERMS[0]
        half_width = mpmath.mpf(1) / 2 + mpmath.mpf(WIDER.numerator) / WIDER.denominator * h**2
    ratio = across + mpmath.sqrt(1 + across**2)
    left_out = []
    for n, moved in KINDS:
        factor = 2 + mpmath.mpf(2) / (4 * n * n - 1)
        rest = slope * factor * ratio ** (-2 * n) / (1 - ratio**-2)
        left_out.append(least(rest) if moved == moved_ones else math.inf)
    return least(half_width), float(1 / (2 * mpmath.log(ratio, 2))), left_out


def bits(value: float) -> str:
    """The binary64's bits in hexadecimal, grouped by four as the Rust source writes them."""
    text = f"{struct.unpack('>Q', struct.pack('>d', value))[0]:016x}"
    return "_".join(text[i : i + 4] for i in range(0, 16, 4))


def render() -> str:
    """The Rust source."""
    lines = [HEADER, "/// The rules, the fewest nodes first.", f"pub static RULES: [Rule; {len(KINDS)}] = ["]
    for n, moved_ones in KINDS:
        pairs = rule(n, moved_ones=moved_ones)
        nodes, weights = [x for x, _ in pairs], [w for _, w in pairs]
        left = [x - mpmath.mpf(nearest(x)) for x in nodes]
        lines.append("    Rule {")
        lines.append(f"        moved: {str(moved_ones).lower()},")
        for name, values in (("nodes", nodes), ("rests", left), ("weights", weights)):
            lines.append(f"        {name}: &[")
            for eight in (values[first : first + 8] for first in range(0, n, 8)):
                lines.append("            [")
                lines.extend(f"                f64::from_bits(0x{bits(nearest(x))})," for x in eight)
                lines.append("            ],")
            lines.append("        ],")
        lines.append("    },")
    lines.append("];")
    lines.append("")
    lines.append("/// The regions, those of the rules whose nodes are moved first, and of each kind the lowest first.")
    lines.append(f"pub static REGIONS: [Region; {len(REGIONS)}] = [")
    for height, moved_ones in REGIONS:
        half_width, nodes, left_out = region(height, moved_ones=moved_ones)
        lines.append("    Region {")
        lines.append(f"        height: f64::from_bits(0x{bits(height)}),")
        lines.append(f"        half_width: f64::from_bits(0x{bits(half_width)}),")
        lines.append(f"        nodes: f64::from_bits(0x{bits(nodes)}),")
        lines.append(f"        moved: {str(moved_ones).lower()},")
        lines.append("        left_out: [")
        lines.extend(f"            f64::from_bits(0x{bits(x)})," for x in left_out)
        lines.append("        ],")
        lines.append(f"        least: f64::from_bits(0x{bits(min(left_out))}),")
        lines.append("    },")
    lines.append("];")
    return "\n".join(lines) + "\n"


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = DIGITS
    OUTPUT.write_text(render(), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

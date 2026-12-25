#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the n-point Gauss-Legendre rules on [0, 1] for keptone-math.

    python3 scripts/gauss_legendre.py

For n from 3 to 16, the rule's nodes, the roots of the Legendre polynomial P_n moved from [-1, 1] to [0, 1], and its
weights, 1/((1 - t^2) P_n'(t)^2) there, by Newton's iteration at 120 digits from Chebyshev's estimates of the roots,
checked against mpmath's own rule and by the monomials of degree up to 2n - 1, which the rule integrates exactly; and
the reciprocal of the constant of its truncation, (2n + 1)((2n)!)^3/(n!)^4, so that the rule errs by h^(2n+1) times a
2n-th derivative of the integrand divided by it on an interval of length h (docs/MATH.md section 2.5). Each number is
rounded to the nearest binary64 from its exact or 120-digit value, every one of which lies farther from a tie than
2^-100 of itself, which the script checks, so that the rounding is the correct one. It writes
crates/keptone-math/src/gauss_legendre.rs, the same every time.
"""

import math
import struct
from fractions import Fraction
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "src" / "gauss_legendre.rs"
LOWEST, HIGHEST = 3, 16
DIGITS = 120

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
// Written by scripts/gauss_legendre.py with mpmath; do not edit.

//! The n-point Gauss\u2013Legendre rules on [0, 1] for n from 3 to 16, as
//! [`crate::quadrature`] takes them: each rule's nodes in ascending order and
//! its weights, every one the binary64 nearest to its value, and the
//! reciprocal of the constant of its truncation, (2n + 1)((2n)!)³/(n!)⁴, the
//! binary64 nearest to it.
"""


def legendre(n: int, t: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """P_n(t) and P_n'(t), by the three-term recurrence."""
    below, value = mpmath.mpf(1), t
    for k in range(2, n + 1):
        below, value = value, ((2 * k - 1) * t * value - (k - 1) * below) / k
    derivative = n * (t * value - below) / (t * t - 1)
    return value, derivative


def rule(n: int) -> list[tuple[mpmath.mpf, mpmath.mpf]]:
    """The rule's nodes and weights on [0, 1], in ascending order of the nodes."""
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
        weight = 2 / ((1 - t * t) * derivative**2)
        pairs.append(((1 + t) / 2, weight / 2))
    return sorted(pairs)


def check(n: int, pairs: list[tuple[mpmath.mpf, mpmath.mpf]]) -> None:
    """Checks the rule against mpmath's and by the monomials it integrates exactly."""
    tolerance = mpmath.mpf(10) ** (-DIGITS + 10)
    theirs = sorted(zip(*mpmath.gauss_quadrature(n, "legendre"), strict=True))
    for (node, weight), (t, w) in zip(pairs, theirs, strict=True):
        if abs(node - (1 + t) / 2) > tolerance or abs(weight - w / 2) > tolerance:
            raise ValueError(f"rule {n}: a node or weight differs from mpmath's")
    for degree in range(2 * n):
        integral = sum(weight * node**degree for node, weight in pairs)
        if abs(integral - mpmath.mpf(1) / (degree + 1)) > tolerance:
            raise ValueError(f"rule {n}: degree {degree} is not integrated exactly")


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


def bits(value: float) -> str:
    """The binary64's bits in hexadecimal, grouped by four as the Rust source writes them."""
    text = f"{struct.unpack('>Q', struct.pack('>d', value))[0]:016x}"
    return "_".join(text[i : i + 4] for i in range(0, 16, 4))


def render() -> str:
    """The Rust source."""
    nodes, weights, constants = [], [], []
    for n in range(LOWEST, HIGHEST + 1):
        pairs = rule(n)
        check(n, pairs)
        nodes.append([nearest(node) for node, _ in pairs])
        weights.append([nearest(weight) for _, weight in pairs])
        constants.append(nearest(Fraction((2 * n + 1) * math.factorial(2 * n) ** 3, math.factorial(n) ** 4)))
    lines = [HEADER]

    def table(name: str, doc: str, rows: list[list[float]]) -> None:
        lines.append(doc)
        lines.append(f"pub(crate) const {name}: [&[f64]; {HIGHEST - LOWEST + 1}] = [")
        for n, row in zip(range(LOWEST, HIGHEST + 1), rows, strict=True):
            lines.append(f"    // n = {n}")
            lines.append("    &[")
            lines.extend(f"        f64::from_bits(0x{bits(x)}), // {x.hex()}" for x in row)
            lines.append("    ],")
        lines.append("];")
        lines.append("")

    table("NODES", "/// Each rule's nodes on [0, 1], ascending.", nodes)
    table("WEIGHTS", "/// Each rule's weights, whose exact values sum to 1.", weights)
    lines.append("/// Each rule's (2n + 1)((2n)!)³/(n!)⁴, the reciprocal of its truncation's constant.")
    lines.append(f"pub(crate) const CONSTANTS: [f64; {HIGHEST - LOWEST + 1}] = [")
    lines.extend(
        f"    f64::from_bits(0x{bits(x)}), // n = {n}: {x.hex()}"
        for n, x in zip(range(LOWEST, HIGHEST + 1), constants, strict=True)
    )
    lines.append("];")
    return "\n".join(lines) + "\n"


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = DIGITS
    OUTPUT.write_text(render(), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

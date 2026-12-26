#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the rules of the output's panels for keptone-math: 8 to 64 Gauss-Legendre nodes on [0, 1] and their weights.

    python3 scripts/panel_rule.py

The nodes of the rule of n are the roots of the Legendre polynomial P_n moved from [-1, 1] to [0, 1], each as two
binary64, and the weights the integrals over [0, 1] of the polynomials of degree n - 1 that are 1 at one node and 0 at
the others (docs/MATH.md section 12.8).

The nodes, and the weights 1/((1 - t^2) P_n'(t)^2) at them, come from Newton's iteration at 120 digits from Chebyshev's
estimates of the roots, and are checked against mpmath's own rules and by the monomials up to degree 2n - 1, which each
integrates exactly. Every number is the binary64 nearest to its value at 120 digits, every one of which lies farther
from a tie than 2^-100 of itself, which the script checks, so that the rounding is the correct one. It writes
crates/keptone-math/src/panel_rule.rs, the same every time.
"""

import math
import struct
from fractions import Fraction
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "src" / "panel_rule.rs"
SIZES = range(8, 65, 8)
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
// Written by scripts/panel_rule.py with mpmath; do not edit.

//! The rules of the output's panels, as [`crate::panel`] takes them: 8 to 64
//! Gauss\u2013Legendre nodes on [0, 1] and their weights, every one the binary64
//! nearest to its value.

use crate::panel::Rule;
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
    lines = [HEADER]
    for n in SIZES:
        pairs = rule(n)
        check(n, pairs)
        nodes, weights = [x for x, _ in pairs], [w for _, w in pairs]
        left = [x - mpmath.mpf(nearest(x)) for x in nodes]
        lines.append(f"/// The rule of {n} nodes.")
        lines.append(f"pub static OF_{n}: Rule<{n}> = Rule {{")
        for name, values in (("nodes", nodes), ("rests", left), ("weights", weights)):
            lines.append(f"    {name}: [")
            lines.extend(f"        f64::from_bits(0x{bits(nearest(x))})," for x in values)
            lines.append("    ],")
        lines.extend(["};", ""])
    return "\n".join(lines).rstrip("\n") + "\n"


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = DIGITS
    OUTPUT.write_text(render(), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

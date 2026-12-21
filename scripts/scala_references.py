#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of a Scala scale's ratios for keptone-model's tests.

    python3 scripts/scala_references.py

A ratio of a .scl file is two integers above 0 of any length, rounded once to binary64, to nearest and to even at a
tie, and refused where it rounds to 0 or lies beyond binary64's largest finite number (keptone_model::scala, docs/
DESIGN.md §11.4). This script rounds ratios so with Python's integers, whose true division rounds once, and checks each
against the two binary64 numbers beside it in exact fractions: none lies nearer the ratio, and at a tie the one taken is
even. The ratios are designed ones, at the ties of every kind, either side of them, at the least subnormal, the least
normal and the largest finite numbers and between them, with parts beyond binary64, and with limbs of 32 bits alike
where a subtraction of the long division borrows past them; and draws of SplitMix64 from a fixed seed, of parts from
1 to 400 digits, so that the file is the same every time. It writes
crates/keptone-model/tests/data/scala.txt: on each line the numerator and the denominator in decimal, as a file writes
them, and the binary64 as its 16 hexadecimal digits, or "refused".
"""

import math
import struct
import sys
from collections.abc import Iterator
from fractions import Fraction
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates/keptone-model/tests/data/scala.txt"

HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/scala_references.py: on each line a ratio's numerator and
# denominator in decimal, and the ratio rounded once to binary64, to nearest and
# to even at a tie, as its 16 hexadecimal digits, or "refused" where it rounds
# to 0 or lies beyond binary64's largest finite number.
"""

MASK = (1 << 64) - 1
LARGEST = (2**53 - 1) * 2**971
LEAST = Fraction(1, 2**1074)


class SplitMix64:
    """SplitMix64, the generator of the draws."""

    def __init__(self, seed: int) -> None:
        """A generator from its seed."""
        self.state = seed & MASK

    def next(self) -> int:
        """The next output, 64 bits."""
        self.state = (self.state + 0x9E3779B97F4A7C15) & MASK
        z = self.state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
        return z ^ (z >> 31)

    def below(self, bound: int) -> int:
        """A draw from 0 to bound - 1."""
        return self.next() % bound


def bits(value: float) -> int:
    """The bits of a binary64."""
    return int.from_bytes(struct.pack(">d", value))


def rounded(numerator: int, denominator: int) -> float | None:
    """The ratio rounded once to binary64, checked in fractions; None where it rounds to 0 or lies beyond binary64."""
    exact = Fraction(numerator, denominator)
    try:
        value = numerator / denominator
    except OverflowError:
        if exact < LARGEST + Fraction(2**970):
            raise ValueError(f"{numerator}/{denominator} overflows below the tie above the largest number") from None
        return None
    if value == 0.0:
        if exact > LEAST / 2:
            raise ValueError(f"{numerator}/{denominator} rounds to 0 above half the least subnormal")
        return None
    distance = abs(Fraction(value) - exact)
    below = Fraction(math.nextafter(value, 0.0))
    above = Fraction(math.nextafter(value, math.inf)) if value < LARGEST else Fraction(2**1024)
    for other in (below, above):
        nearer = abs(other - exact)
        if nearer < distance or (nearer == distance and bits(value) % 2):
            raise ValueError(f"{numerator}/{denominator} is not rounded to {value!r}")
    return value


def designed() -> Iterator[tuple[int, int]]:
    """Ratios at the ties, either side of them, and at binary64's ends."""
    yield from [(3, 2), (81, 64), (10, 20), (1, 3), (2, 3), (1, 10), (7, 6), (3**52, 2**82), (2**82, 3**52)]
    # Ties between two normal numbers, to the even one below and above, and either side of them.
    for whole in (2**53 + 1, 2**53 + 3, 2**60 + 2**7, 2**60 + 3 * 2**7):
        yield whole, 1
        yield 2 * whole - 1, 2
        yield 2 * whole + 1, 2
    # The largest finite number, the tie above it, which rounds to 2^1024, and either side of that tie.
    half = 2**970
    yield LARGEST, 1
    yield LARGEST + half - 1, 1
    yield LARGEST + half, 1
    yield 2 * (LARGEST + half) - 1, 2
    yield 2 * (LARGEST + half) + 1, 2
    yield 10**308, 1
    yield 10**309, 1
    # The least subnormal number, the tie below it, which rounds to 0, either side of that tie, and the numbers
    # between the two least subnormals.
    yield 1, 2**1074
    yield 1, 2**1075
    yield 2**60 + 1, 2**1135
    yield 2**60 - 1, 2**1135
    yield 3, 2**1076
    yield 3, 2**1075
    yield 5, 2**1076
    yield 1, 10**324
    yield 1, 10**323
    # The least normal number, and the tie below it, between the largest subnormal and it, which rounds to it.
    yield 1, 2**1022
    yield 2**53 - 1, 2**1075
    yield 2**53 - 3, 2**1075
    # Ratios whose parts pass binary64 while the ratio does not.
    yield 10**400 + 1, 10**399
    yield 7**500, 7**499 * 3
    yield 2**3000 + 1, 2**3000
    # Limbs of 32 bits alike in the two parts, past which the long division's first subtraction borrows.
    yield 6 * 2**64 + 7 * 2**32, 5 * 2**64 + 7 * 2**32 + 1
    yield 9 * 2**128 + 3 * 2**64 + 2**32, 8 * 2**128 + 3 * 2**64 + 2**32 + 1


def drawn(random: SplitMix64, count: int) -> Iterator[tuple[int, int]]:
    """Ratios of random parts, each of 1 to 400 digits, its length drawn so that short ones are common."""
    for _ in range(count):
        parts = []
        for _ in range(2):
            length = 1 + random.below(random.below(400) + 1)
            digits = "".join(str(random.below(10)) for _ in range(length))
            parts.append(max(1, int(digits)))
        yield parts[0], parts[1]


def main() -> None:
    """Write the references."""
    sys.set_int_max_str_digits(0)
    lines = [HEADER]
    for numerator, denominator in [*designed(), *drawn(SplitMix64(0x5CA1AB1E), 1000)]:
        value = rounded(numerator, denominator)
        written = "refused" if value is None else f"{bits(value):016x}"
        lines.append(f"{numerator} {denominator} {written}\n")
    OUTPUT.write_text("".join(lines))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of a graph's jets for keptone-engine's tests.

    python3 scripts/jet_references.py

A jet is a quantity's value and its first two derivatives in time at an instant (docs/MATH.md §10.10). Through a
graph without feedback, or whose feedback edge's kappa is 0, each operator's output is y = g sin 2 pi (theta + mu), mu
the sum of its modulators' outputs: its jet follows from the jets of theta and g by the rules of the derivatives of
sums, products and the sine, and the output's from the carriers'. This script draws, for each of the 32 algorithms
of crates/keptone-model/tests/data/algorithms.txt, the jets of theta and g of every operator, binary64 from
SplitMix64 with a fixed seed, at the scales of an operator's phase, frequency and gain and beyond them, computes the
operators' and the carriers' sum's jets exactly at 60 digits, and beside each a bound on keptone-engine's error, first
order in u = 2^-53, which it follows through the engine's operations in their order (Plan::jets, Jet): each sum and
product a rounding, 2 pi as binary64 within 0.36u, sin2pi and cos2pi within 1.46u of their values, the argument's
error moving them by 2 pi times the other. It writes crates/keptone-engine/tests/data/jets.txt, lines "jets" with the
algorithm's number, each operator's theta, theta', theta'', g, g' and g'', then each operator's output jet and the
sum's, each value as a double-double and the bound of its error, every number as the 16 hexadecimal digits of its
binary64.
"""

from __future__ import annotations

import math
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, splitmix64, uniform
from evaluation_references import read_algorithms

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "jets.txt"
SEED = 0x6A657473
CASES = 8
mpmath.mp.dps = 60

# The head of the file written, which names its copyright holder and license as every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/jet_references.py with mpmath; do not edit.
# jets, the algorithm's number, each operator's theta, theta', theta'', g, g', g'', then each operator's output's
# value, slope and curvature and the sum's, each as high, low and the bound of its error: binary64 bits in hexadecimal.
"""

U = mpmath.mpf(2) ** -53
# The bound of sin2pi's and cos2pi's relative errors (scripts/rounding_bounds.py).
SINE = mpmath.mpf("1.46") * U
# The relative error of 2 pi as binary64.
TAU_ERROR = abs(mpmath.mpf(2 * math.pi) - 2 * mpmath.pi) / (2 * mpmath.pi)


@dataclass
class Tracked:
    """An exact value and the bound of the engine's error in it."""

    value: mpmath.mpf
    error: mpmath.mpf

    @staticmethod
    def exact(value: float | mpmath.mpf) -> Tracked:
        """A value the engine holds exactly."""
        return Tracked(mpmath.mpf(value), mpmath.mpf(0))

    def __add__(self, other: Tracked) -> Tracked:
        """A sum, rounded once."""
        value = self.value + other.value
        return Tracked(value, self.error + other.error + U * abs(value))

    def __sub__(self, other: Tracked) -> Tracked:
        """A difference, rounded once."""
        value = self.value - other.value
        return Tracked(value, self.error + other.error + U * abs(value))

    def __mul__(self, other: Tracked) -> Tracked:
        """A product, rounded once."""
        value = self.value * other.value
        error = self.error * abs(other.value) + abs(self.value) * other.error + U * abs(value)
        return Tracked(value, error)

    def twice(self) -> Tracked:
        """Twice it, exactly."""
        return Tracked(2 * self.value, 2 * self.error)


@dataclass
class Jet:
    """A value, its slope and its curvature, each tracked."""

    value: Tracked
    slope: Tracked
    curvature: Tracked

    @staticmethod
    def exact(value: float, slope: float, curvature: float) -> Jet:
        """A jet of binary64 inputs, exact."""
        return Jet(Tracked.exact(value), Tracked.exact(slope), Tracked.exact(curvature))

    @staticmethod
    def zero() -> Jet:
        """0, still."""
        return Jet.exact(0.0, 0.0, 0.0)

    def __add__(self, other: Jet) -> Jet:
        """A sum, each part rounded once."""
        return Jet(self.value + other.value, self.slope + other.slope, self.curvature + other.curvature)

    def __mul__(self, other: Jet) -> Jet:
        """A product as Jet's: (ab)' = a'b + ab', (ab)'' = (a''b + 2a'b') + ab''."""
        cross = (self.slope * other.slope).twice()
        return Jet(
            self.value * other.value,
            self.slope * other.value + self.value * other.slope,
            (self.curvature * other.value + cross) + self.value * other.curvature,
        )

    def sine(self) -> Jet:
        """sin 2 pi x as Jet::sine_and_cosine gives it: turn = 2 pi x', bend = 2 pi x'', square = turn^2,
        slope turn cos, curvature bend cos - square sin."""
        x = self.value.value
        s, c = mpmath.sin(2 * mpmath.pi * x), mpmath.cos(2 * mpmath.pi * x)
        # The argument's error moves each by 2 pi times the other's size.
        sine = Tracked(s, SINE * abs(s) + 2 * mpmath.pi * abs(c) * self.value.error)
        cosine = Tracked(c, SINE * abs(c) + 2 * mpmath.pi * abs(s) * self.value.error)

        def by_tau(t: Tracked) -> Tracked:
            value = 2 * mpmath.pi * t.value
            return Tracked(value, 2 * mpmath.pi * t.error + (TAU_ERROR + U) * abs(value))

        turn, bend = by_tau(self.slope), by_tau(self.curvature)
        square = turn * turn
        return Jet(sine, turn * cosine, bend * cosine - square * sine)


def order(modulators: list[list[int]]) -> list[int]:
    """An order in which each operator comes after its modulators."""
    done: list[int] = []
    while len(done) < len(modulators):
        k = next(k for k in range(len(modulators)) if k not in done and all(j in done for j in modulators[k]))
        done.append(k)
    return done


def outputs(algorithm: tuple, inputs: list[tuple[Jet, Jet]]) -> tuple[list[Jet], Jet]:
    """Each operator's output jet and the carriers' sum, the feedback edge adding nothing at kappa 0."""
    modulations, _, carriers = algorithm
    modulators = [sorted(j for j, k in modulations if k == operator) for operator in range(6)]
    out = [Jet.zero() for _ in range(6)]
    for k in order(modulators):
        phase, gain = inputs[k]
        mu = Jet.zero()
        for j in modulators[k]:
            mu = mu + out[j]
        out[k] = gain * (phase + mu).sine()
    total = Jet.zero()
    for carrier in sorted(carriers):
        total = total + out[carrier]
    return out, total


def drawn(randoms: Iterator[int], case: int) -> list[tuple[Jet, Jet]]:
    """Each operator's theta and g as jets: on the scales of a phase, a frequency and a gain in the first cases,
    beyond them in the last."""
    inputs = []
    for _ in range(6):
        theta = uniform(randoms, 0.0, 1.0)
        if case < CASES - 2:
            speed = uniform(randoms, -0.5, 0.5)
            bend = uniform(randoms, -(2.0**-10), 2.0**-10)
            gain = uniform(randoms, 0.0, 3.0)
            slope = gain * uniform(randoms, -(2.0**-8), 2.0**-8)
            curvature = gain * uniform(randoms, -(2.0**-14), 2.0**-14)
        else:
            speed, bend = binades(randoms, -30, 10), binades(randoms, -40, 10)
            gain, slope, curvature = (
                abs(binades(randoms, -20, 20)),
                binades(randoms, -30, 10),
                binades(randoms, -40, 10),
            )
        inputs.append((Jet.exact(theta, speed, bend), Jet.exact(gain, slope, curvature)))
    return inputs


def tracked(jet: Jet) -> list[float]:
    """A jet's parts, each as a double-double and its bound."""
    return [
        number
        for part in (jet.value, jet.slope, jet.curvature)
        for number in (*double_double(part.value), float(part.error))
    ]


def main() -> None:
    """Writes the file."""
    randoms = splitmix64(SEED)
    lines = []
    for number, algorithm in enumerate(read_algorithms(), 1):
        for case in range(CASES):
            inputs = drawn(randoms, case)
            out, total = outputs(algorithm, inputs)
            numbers = [
                float(x.value)
                for phase, gain in inputs
                for jet in (phase, gain)
                for x in (jet.value, jet.slope, jet.curvature)
            ]
            numbers += [x for jet in [*out, total] for x in tracked(jet)]
            lines.append(f"jets {number} {line(numbers)}")
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

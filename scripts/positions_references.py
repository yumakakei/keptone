#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of what the controllers give a voice while they move, for
keptone-engine's tests.

    python3 scripts/positions_references.py

A scenario is a part's function data, the ranges and the assignments of its four controllers
and the bend's RANGE and STEP, and the ways of the part's four positions, of its note's own
four, of the bend and of the per-note pitch (docs/MATH.md §7.1): each a straight line from one
value to another over so many samples from a sample on. At drawn instants it computes with
fractions, at the binary64 inputs, what the positions give there, each sum of a part's
position and its note's at most 1: the depths of the controllers assigned to the pitch and to
the amplitude and the EG bias, in the two evaluations of MATH §0.7; and the slide, how far the
bend of §2.4 and the per-note pitch lie from where they go, in octaves. Beside each value it
writes the bound of keptone-engine's error, followed from those that `Way::at` and
`keptone_engine::control` document, first order in u = 2^-53: NaN for the slide where the
bend's position lies within its error of a step.

Its inputs are drawn from SplitMix64 with a fixed seed. It writes
crates/keptone-engine/tests/data/positions.txt, every number as the 16 hexadecimal digits of its
binary64, so that the file is the same every time.
"""

import math
from collections.abc import Iterator
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path

import mpmath

import control_references as control
from binary64 import splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "positions.txt"
SEED = 0x706F736974696F6E
SCENARIOS = 160
INSTANTS = 6
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/positions_references.py; do not edit.
# Every number the binary64 bits in hexadecimal. A scenario's line, and then a line for each of
# its instants:
#   hands R p a b ... (four controllers: range, and 1 where it is assigned to the pitch, the
#     amplitude and the EG bias) RANGE STEP G, then s x0 x1 for each way: the part's four, the
#     note's four, the bend's and the per-note pitch's
#   at n eta, then the pitch's depth, the amplitude's and the bias, each in its two evaluations,
#     and the slide, each value as a double-double and its bound
"""


@dataclass
class Way:
    """A way from one value to another from a sample on."""

    start: int
    before: float
    after: float

    def at(self, instant: Fraction, length: float) -> tuple[Fraction, mpmath.mpf]:
        """Where it is at an instant, and the bound of the engine's error there (`Way::at`)."""
        gone = max(instant - self.start, Fraction(0))
        if gone >= Fraction(length) or self.before == self.after:
            return Fraction(self.after), mpmath.mpf(0)
        whole = Fraction(self.after) - Fraction(self.before)
        value = Fraction(self.before) + whole * gone / Fraction(length)
        u = control.ulps()
        most = abs(control.exact(whole))
        return value, u * (3 * most + abs(control.exact(value)) + most / (2 * mpmath.mpf(length)))


@dataclass
class Scenario:
    """A part's function data and the ways of what moves its controllers."""

    ranges: list[float]
    assigned: list[list[bool]]
    bend_range: float
    bend_step: float
    length: float
    ways: list[Way]

    def words(self) -> list[float]:
        """Its line's numbers."""
        numbers = []
        for range_, assigned in zip(self.ranges, self.assigned, strict=True):
            numbers += [range_, *(float(flag) for flag in assigned)]
        numbers += [self.bend_range, self.bend_step, self.length]
        for way in self.ways:
            numbers += [float(way.start), way.before, way.after]
        return numbers


def positions(scenario: Scenario, instant: Fraction) -> list[tuple[Fraction, mpmath.mpf]]:
    """The four sums of a part's position and its note's, at most 1, and their errors."""
    given = []
    for part, own in zip(scenario.ways[:4], scenario.ways[4:8], strict=True):
        (x, x_error), (y, y_error) = part.at(instant, scenario.length), own.at(instant, scenario.length)
        total = x + y
        error = x_error + y_error + control.ulps() * abs(control.exact(total))
        given.append((min(total, Fraction(1)), error))
    return given


def moved(pairs: list[tuple[Fraction, mpmath.mpf]], ranges: list[float], *, clamp: bool) -> mpmath.mpf:
    """What the positions' errors move a sum of depths by."""
    scaled = [abs(control.exact(control.depth(control.nearer(r) if clamp else r))) for r in ranges]
    return sum((error * r for (_, error), r in zip(pairs, scaled, strict=True)), mpmath.mpf(0))


def depths(scenario: Scenario, instant: Fraction) -> list[tuple[Fraction, mpmath.mpf]]:
    """The pitch's depth, the amplitude's and the bias in their two evaluations, with bounds."""
    values = []
    given = positions(scenario, instant)
    for place in range(3):
        chosen = [j for j in range(4) if scenario.assigned[j][place]]
        pairs, ranges = [given[j] for j in chosen], [scenario.ranges[j] for j in chosen]
        law = control.bias if place == 2 else control.controllers
        value, on_scale, error, on_scale_error = law(
            [(control.exact(x), range_) for (x, _), range_ in zip(pairs, ranges, strict=True)]
        )
        # The laws take their positions as rationals.
        value, on_scale = exactly(place, pairs, ranges)
        second = moved(pairs, ranges, clamp=True)
        values.append((value, error + 2 * moved(pairs, ranges, clamp=False) + 2 * second))
        values.append((on_scale, on_scale_error + second))
    return values


def exactly(place: int, pairs: list[tuple[Fraction, mpmath.mpf]], ranges: list[float]) -> tuple[Fraction, Fraction]:
    """A depth's or the bias' two evaluations (MATH §7.1, §0.7), exactly."""
    full = [control.depth(r) for r in ranges]
    near = [control.depth(control.nearer(r)) for r in ranges]
    first = sum((x * r for (x, _), r in zip(pairs, full, strict=True)), Fraction(0))
    second = sum((x * r for (x, _), r in zip(pairs, near, strict=True)), Fraction(0))
    if place < 2:
        limit = min(second, control.SATURATION)
        return limit + first - second, limit
    within = min(sum(near, Fraction(0)), control.SATURATION)
    left = within + sum(full, Fraction(0)) - sum(near, Fraction(0)) - first
    left2 = within - second
    limit = max(left2, Fraction(0))
    return limit + left - left2, limit


def bent(x: Fraction, range_: float, step: float) -> Fraction:
    """k_bend of MATH §2.4 at a rational position."""
    if step < 0:
        below = control.bend_at(x, Fraction(range_), 0)
        return below + Fraction(step) * (control.bend_at(x, Fraction(range_), 1) - below)
    whole = math.floor(step)
    below = control.bend_at(x, Fraction(range_), whole)
    part = Fraction(step) - whole
    return below + part * (control.bend_at(x, Fraction(range_), whole + 1) - below)


def slide(scenario: Scenario, instant: Fraction) -> tuple[Fraction, mpmath.mpf]:
    """The slide in octaves and its bound, NaN within the position's error of a step."""
    u = control.ulps()
    bend, keys = scenario.ways[8:]
    range_, step = scenario.bend_range, scenario.bend_step
    (x, x_error), (n, n_error) = bend.at(instant, scenario.length), keys.at(instant, scenario.length)
    here, there = bent(x, range_, step), bent(Fraction(bend.after), range_, step)
    moved_keys = n - Fraction(keys.after)
    value = (here - there + moved_keys) / 12
    if step != 0 and x_error:
        for most in {12 // max(math.floor(step), 1), 12 // (max(math.floor(step), 0) + 1)}:
            place = abs(control.exact(x)) * (most + mpmath.mpf(1) / 2)
            if abs(place - mpmath.nint(place)) <= 4 * (x_error * (most + 1) + u * (place + 1)):
                return value, mpmath.nan
    linear = max(1 - step, 0.0) * range_
    exact = control.exact
    errors = [control.bend(float(x), range_, step)[1], control.bend(bend.after, range_, step)[1]]
    error = sum(errors, mpmath.mpf(0)) + abs(mpmath.mpf(linear)) * x_error + n_error
    error += u * (abs(exact(here - there)) + abs(exact(moved_keys)) + 2 * abs(exact(12 * value)))
    return value, error / 12


def draw_way(randoms: Iterator[int], low: float, high: float) -> Way:
    """A way between two values of a range, its ends among them, or a value at rest."""
    draw = [lambda: low, lambda: high, lambda: 0.0, lambda: uniform(randoms, low, high)]
    before, after = control.pick(randoms, draw), control.pick(randoms, draw)
    if next(randoms) % 4 == 0:
        after = before
    return Way(100 + next(randoms) % 40, before, after)


def draw_scenario(randoms: Iterator[int]) -> Scenario:
    """A scenario drawn on the scales and beyond them."""
    ranges = [min(max(control.parameter(randoms, 99), -150.0), 300.0) for _ in range(4)]
    assigned = [[next(randoms) % 2 == 0 for _ in range(3)] for _ in range(4)]
    bend_range = control.pick(randoms, [lambda: 2.0, lambda: 12.0, lambda: uniform(randoms, -3.0, 15.0)])
    bend_step = control.pick(
        randoms, [lambda: 0.0, lambda: 0.0, lambda: 1.0, lambda: 5.0, lambda: uniform(randoms, -0.5, 13.0)]
    )
    length = control.pick(randoms, [lambda: uniform(randoms, 0.2, 4.0), lambda: uniform(randoms, 4.0, 400.0)])
    ways = [draw_way(randoms, 0.0, 1.0) for _ in range(4)]
    # A note's own positions rest at 0 in half of the scenarios.
    if next(randoms) % 2:
        ways += [Way(0, 0.0, 0.0) for _ in range(4)]
    else:
        ways += [draw_way(randoms, 0.0, 1.0) for _ in range(4)]
    ways += [draw_way(randoms, -1.0, 1.0), draw_way(randoms, -48.0, 48.0)]
    return Scenario(ranges, assigned, bend_range, bend_step, length, ways)


def main() -> None:
    """Writes the file."""
    mpmath.mp.prec = 400
    randoms = splitmix64(SEED)
    out = [HEADER.rstrip("\n")]
    for _ in range(SCENARIOS):
        scenario = draw_scenario(randoms)
        out.append(control.words("hands", scenario.words()))
        for _ in range(INSTANTS):
            sample = 140 + math.floor(uniform(randoms, 0.0, 1.0) * min(scenario.length * 1.2, 420.0))
            fraction = control.pick(randoms, [lambda: 0.0, lambda: uniform(randoms, 0.0, 1.0)])
            instant = sample + Fraction(fraction)
            numbers = [float(sample), fraction]
            for value, bound in [*depths(scenario, instant), slide(scenario, instant)]:
                error = [math.nan] if mpmath.isnan(bound) else control.errors(bound)
                numbers += [*control.double_double(value), *error]
            out.append(control.words("at", numbers))
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

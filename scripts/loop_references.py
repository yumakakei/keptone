#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the exact integrals of graphs whose operators lie on loops that several feedback edges close (docs/MATH.md
§9.6), over stretches on which each operator's phase bends and its gain moves, for keptone-engine's tests.

The graphs are random ones of six operators: modulations along an order of them, and feedback edges against it, every
one of which closes a loop, each graph with four cases after one another. What each of these edges carries at once and
late moves as well, the former small enough for the outputs to have one solution at any phases (§9.6): the largest
eigenvalue of the sizes of what the outputs make of one another lies below 0.9. The outputs are Taylor series of 48
terms in whole numbers of 2^-160, step after step, as those of scripts/stretch_references.py, whose parts this script
takes: the terms of one order of those outputs that are fed back solve as many linear equations, and the outputs at a
step's start are found by Newton's method, from where plain iterations lead. Each course of which nothing lags is held
against the equations themselves at places of its own, and the integrals are Gauss-Legendre rules on so many panels that
more change nothing.

It writes crates/keptone-engine/tests/data/loops.txt, every number as the 16 hexadecimal digits of its binary64, so
that the file is the same every time.
"""

import math
from collections.abc import Callable, Iterator
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from pathlib import Path

import mpmath

from binary64 import double_double, splitmix64, to_bits, uniform
from stretch_references import (
    ONE,
    ORDER,
    PLACES,
    TWO_PI,
    Number,
    fixed,
    folded,
    horner,
    integrals,
    number,
)

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "loops.txt"
SEED = 0x6C6F6F7073
GRAPHS, EACH = 20, 4
OPERATORS = 6

HEADER = """\
# SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/loop_references.py; do not edit.
# Every number is the binary64 bits in hexadecimal:
#   case length lag: a stretch of so many samples, and the lag of what is fed back late,
#   operator theta speed bend size rate, six of them: its phase theta + speed x + bend x^2 and its gain
#     size 2^(rate s), x the time from the stretch's start and s the place in it from -1 to 1,
#   modulation from to factor slope: an edge between operators from 0 on that carries factor + slope s,
#   feedback from to at_once slope late slope: one that closes loops,
#   carriers and the operators,
#   lagged and a number for each operator that feedback edges leave, ascending: what is fed back late of it at the
#     start,
#   integral value rest, three of them: the carriers' sum times cos(2 pi f x) over the stretch for f = 0, 0.2 and 0.45,
#     as a sum of two numbers,
#   end operator output rest lagged rest: each such operator's output at the end, and what is fed back late of it there
"""

type Line = tuple[float, float]


@dataclass
class Case:
    """A case, all in binary64."""

    length: float
    lag: float
    operators: list[tuple[float, float, float, float, float]]
    modulations: list[tuple[int, int, Line]]
    feedback: list[tuple[int, int, Line, Line]]
    carriers: list[int]
    lagged: list[float]

    def sources(self) -> list[int]:
        """The operators that feedback edges leave."""
        return sorted({giver for giver, _, _, _ in self.feedback})

    def lines(self) -> Iterator[str]:
        """What it is, as its lines write it."""

        def bits(*numbers: float) -> str:
            return " ".join(f"{to_bits(value):016x}" for value in numbers)

        yield f"case {bits(self.length, self.lag)}"
        for laws in self.operators:
            yield f"operator {bits(*laws)}"
        for giver, taker, factor in self.modulations:
            yield f"modulation {giver} {taker} {bits(*factor)}"
        for giver, taker, at_once, late in self.feedback:
            yield f"feedback {giver} {taker} {bits(*at_once, *late)}"
        yield f"carriers {' '.join(map(str, self.carriers))}"
        yield f"lagged {bits(*self.lagged)}"


def order_of(modulations: list[tuple[int, int, Line]]) -> list[int]:
    """The operators, each after those that modulate it."""
    order: list[int] = []
    while len(order) < OPERATORS:
        waits = {taker for giver, taker, _ in modulations if giver not in order}
        order.append(max(k for k in range(OPERATORS) if k not in order and k not in waits))
    return order


def solve(rows: list[list[Number]], given: list[Number]) -> list[Number]:
    """The x of Ax = b by elimination."""
    return list(mpmath.lu_solve(mpmath.matrix(rows), mpmath.matrix(given)))


class Course:
    """A case's outputs over its stretch as Taylor series, step after step."""

    def __init__(self, case: Case) -> None:
        self.case, self.order, self.sources = case, order_of(case.modulations), case.sources()
        self.length = Number(case.length)
        self.steps: list[tuple[Number, Number, Number, list[list[int]]]] = []
        start, unit = Number(0), Number(1) / 16
        lagged = [Number(value) for value in case.lagged]
        given = [0.0] * len(self.sources)
        goal = fixed(Number(10) ** -32)
        while start < self.length:
            outputs, returned, given = self.expand(start, lagged, unit, given)
            most = max(max(abs(terms[n]) for n in (ORDER - 1, ORDER)) for terms in [*outputs, *returned])
            reach = mpmath.power(Number(goal) / max(most, 1), Number(1) / ORDER)
            if reach < Number(1) / 2 or most > ONE << 40:
                unit /= 4
                continue
            end = min(start + min(reach, 2) * unit, self.length)
            self.steps.append((start, end, unit, outputs))
            place = fixed((end - start) / unit)
            lagged = [number(horner(terms, place)) for terms in returned]
            given = [float(number(horner(outputs[k], place))) for k in self.sources]
            start = end
            unit *= min(max(reach, Number(1) / 2), 2)
        self.lagged = lagged

    def s(self, x: Number) -> Number:
        """The place in the stretch from -1 to 1."""
        return 2 * x / self.length - 1

    def laws(self, x: Number) -> tuple[list[Number], list[Number], list[list[Number]], list[list[Number]], list]:
        """At a place: the operators' own phases and gains, and what each edge carries: a modulation's factor, and what
        a feedback edge feeds back at once and late, each by the operator that it enters and the one that it leaves."""
        case, s = self.case, self.s(x)
        phases = [Number(a) + x * (Number(b) + x * Number(c)) for a, b, c, _, _ in case.operators]
        gains = [Number(size) * mpmath.power(2, Number(rate) * s) for _, _, _, size, rate in case.operators]
        factors, at_once, late = ([[Number(0)] * OPERATORS for _ in range(OPERATORS)] for _ in range(3))
        for giver, taker, (value, slope) in case.modulations:
            factors[taker][giver] = Number(value) + Number(slope) * s
        for giver, taker, own, lagging in case.feedback:
            at_once[taker][giver] = Number(own[0]) + Number(own[1]) * s
            late[taker][giver] = Number(lagging[0]) + Number(lagging[1]) * s
        return phases, gains, factors, at_once, late

    def outputs_at(self, x: Number, lagged: list[Number], start: list[float]) -> list[Number]:
        """Every operator's output at a place where so much is fed back late: by plain iterations in binary64, which
        come nearer by the largest eigenvalue each time, and then by Newton's method."""
        phases, gains, factors, at_once, late = self.laws(x)
        sources = self.sources
        back = [sum((late[k][j] * lagged[i] for i, j in enumerate(sources)), phases[k]) for k in range(OPERATORS)]

        def through(given: list, sine: Callable, tau: Number | float, laws: tuple) -> list:
            own, sizes, edges, returned = laws
            outputs = [given[0] * 0] * OPERATORS
            for k in self.order:
                turns = own[k] + sum(edges[k][m] * outputs[m] for m in range(OPERATORS) if edges[k][m] != 0)
                turns += sum(returned[k][j] * given[i] for i, j in enumerate(sources))
                outputs[k] = sizes[k] * sine(tau * turns)
            return outputs

        def rough(rows: list) -> list:
            return [[float(value) for value in row] for row in rows]

        near = ([float(turns) for turns in back], [float(gain) for gain in gains], rough(factors), rough(at_once))
        given = list(start)
        for _ in range(4000):
            outputs = through(given, math.sin, 2 * math.pi, near)
            moved = max(abs(outputs[j] - given[i]) for i, j in enumerate(sources))
            given = [outputs[j] for j in sources]
            if moved < 1e-15:
                break
        exact = (back, gains, factors, at_once)
        found = [Number(value) for value in given]
        for _ in range(12):
            outputs = through(found, mpmath.sin, TWO_PI, exact)
            left = [outputs[j] - found[i] for i, j in enumerate(sources)]
            if max(abs(rest) for rest in left) < Number(10) ** -37:
                break
            # The derivatives along the chain, one column after another.
            columns = []
            for column, _ in enumerate(sources):
                slopes = [Number(0)] * OPERATORS
                for k in self.order:
                    turns = back[k] + sum(factors[k][m] * outputs[m] for m in range(OPERATORS))
                    turns += sum(at_once[k][j] * found[i] for i, j in enumerate(sources))
                    entered = at_once[k][sources[column]]
                    entered += sum(factors[k][m] * slopes[m] for m in range(OPERATORS))
                    slopes[k] = TWO_PI * gains[k] * mpmath.cos(TWO_PI * turns) * entered
                columns.append([slopes[j] for j in sources])
            count = range(len(sources))
            rows = [[(1 if r == c else 0) - columns[c][r] for c in count] for r in count]
            found = [value + step for value, step in zip(found, solve(rows, left), strict=True)]
        else:
            raise ValueError("no solution")
        return through(found, mpmath.sin, TWO_PI, exact)

    def expand(
        self, start: Number, lagged: list[Number], unit: Number, near: list[float]
    ) -> tuple[list[list[int]], list[list[int]], list[float]]:
        """The terms of every operator's output and of what is fed back late of each source in (x - start)/unit, and the
        sources' outputs at the start."""
        case, sources = self.case, self.sources

        def line(law: Line) -> list[int]:
            value, slope = Number(law[0]), Number(law[1])
            return [fixed(value + slope * self.s(start)), fixed(2 * slope * unit / self.length)]

        factors = [(giver, taker, line(factor)) for giver, taker, factor in case.modulations]
        feedback = [
            (sources.index(giver), giver, taker, line(own), line(late)) for giver, taker, own, late in case.feedback
        ]
        phases, gains = [], []
        for a, b, c, size, rate in case.operators:
            theta, speed, bend = Number(a), Number(b), Number(c)
            whole = [theta + start * (speed + start * bend), (speed + 2 * bend * start) * unit, bend * unit**2]
            phases.append([fixed(term) for term in whole])
            logarithm = 2 * Number(rate) * unit / self.length * mpmath.log(2)
            gain = [Number(size) * mpmath.power(2, Number(rate) * self.s(start))]
            for n in range(1, ORDER + 1):
                gain.append(gain[-1] * logarithm / n)
            gains.append([fixed(term) for term in gain])
        turn, lag = fixed(TWO_PI), fixed(unit / Number(case.lag))
        sines, cosines, slopes, outputs = ([[0] * (ORDER + 1) for _ in range(OPERATORS)] for _ in range(4))
        returned = [[fixed(value)] + [0] * ORDER for value in lagged]
        there = self.outputs_at(start, lagged, near)

        def take(k: int, n: int, turns: int) -> None:
            if n == 0:
                angle = TWO_PI * number(turns)
                sines[k][0], cosines[k][0] = fixed(mpmath.sin(angle)), fixed(mpmath.cos(angle))
            else:
                slopes[k][n] = n * turn * turns >> PLACES
                sines[k][n] = folded(slopes[k], cosines[k], n, 1) // n
                cosines[k][n] = -folded(slopes[k], sines[k], n, 1) // n
            outputs[k][n] = folded(gains[k], sines[k], n)

        def around(n: int, back: list[int], given: list[int]) -> list[int]:
            """The sources' n-th terms from what these are taken for."""
            for k in self.order:
                turns = phases[k][n] if n < 3 else 0
                turns += sum(folded(factor, outputs[m], n) for m, taker, factor in factors if taker == k)
                for (i, _, taker, own, _), came in zip(feedback, back, strict=True):
                    if taker == k:
                        turns += came + (own[0] * given[i] >> PLACES)
                take(k, n, turns)
            return [outputs[j][n] for j in sources]

        count = range(len(sources))
        rows = []
        for n in range(ORDER + 1):
            back = [folded(late, returned[i], n) + folded(own, outputs[j], n, 1) for i, j, _, own, late in feedback]
            if n == 0:
                around(0, back, [fixed(there[j]) for j in sources])
            else:
                own = around(n, back, [0 for _ in count])
                if n == 1:
                    # How much the terms of one order grow with what they are taken for, the same for every one.
                    columns = [around(n, back, [ONE if i == c else 0 for i in count]) for c in count]
                    rows = [[Number(r == c) - number(columns[c][r] - own[r]) for c in count] for r in count]
                around(n, back, [fixed(value) for value in solve(rows, [number(value) for value in own])])
            if n < ORDER:
                for i, j in enumerate(sources):
                    returned[i][n + 1] = ((outputs[j][n] - returned[i][n]) * lag >> PLACES) // (n + 1)
        return outputs, returned, [float(there[j]) for j in sources]

    def at(self, x: Number) -> list[Number]:
        """Every operator's output at a place."""
        for start, end, unit, outputs in self.steps:
            if x <= end:
                place = fixed((x - start) / unit)
                return [number(horner(terms, place)) for terms in outputs]
        raise ValueError(f"{x} lies beyond the stretch")

    def fastest(self) -> float:
        """A bound of the turns a sample that a carrier makes."""
        case = self.case
        speeds = [0.0] * OPERATORS
        sizes = [size * 2.0 ** abs(rate) for _, _, _, size, rate in case.operators]
        edges = [(giver, taker, abs(a) + abs(b)) for giver, taker, (a, b) in case.modulations]
        edges += [(giver, taker, sum(map(abs, [*own, *late]))) for giver, taker, own, late in case.feedback]
        for _ in range(3):
            for k in self.order:
                heard = sum(size * sizes[giver] * speeds[giver] for giver, taker, size in edges if taker == k)
                speeds[k] = abs(case.operators[k][1]) * 1.5 + 2.0 * math.pi * heard
        return max(speeds[k] for k in case.carriers)


def lines(case: Case) -> list[str]:
    """A case's lines with its exact values."""
    course = Course(case)
    # Where nothing lags the equations say at every place by themselves what the outputs are.
    if all(late == (0.0, 0.0) for _, _, _, late in case.feedback):
        for share in (Number(1) / 3, Number(7) / 8):
            x = share * course.length
            there = course.at(x)
            direct = course.outputs_at(x, course.lagged, [float(there[j]) for j in course.sources])
            if max(abs(a - b) for a, b in zip(there, direct, strict=True)) > Number(10) ** -26:
                raise ValueError("the series leave the equations")

    def total(x: Number) -> Number:
        there = course.at(x)
        return sum(there[k] for k in case.carriers)

    panels = max(1, math.ceil(case.length * min(course.fastest(), 2.0) / 2.5))
    found = integrals(total, course.length, panels)
    while True:
        panels += (panels + 1) // 2
        finer = integrals(total, course.length, panels)
        if max(abs(a - b) for a, b in zip(found, finer, strict=True)) < Number(10) ** -26:
            break
        found = finer

    def pair(value: Number) -> str:
        return " ".join(f"{to_bits(part):016x}" for part in double_double(value))

    ends = course.at(course.length)
    written = list(case.lines())
    written += [f"integral {pair(value)}" for value in finer]
    for j, lagged in zip(course.sources, course.lagged, strict=True):
        written.append(f"end {j} {pair(ends[j])} {pair(lagged)}")
    return written


def eigenvalue(matrix: list[list[float]]) -> float:
    """The largest eigenvalue of a matrix of no negative entry, as the limit of a power's growth."""
    vector, grown = [1.0] * len(matrix), 0.0
    for _ in range(400):
        moved = [
            sum(a * b for a, b in zip(row, vector, strict=True)) + 1e-3 * own
            for row, own in zip(matrix, vector, strict=True)
        ]
        grown = max(moved)
        vector = [value / grown for value in moved]
    return grown - 1e-3


type Pairs = list[tuple[int, int]]


def graph(randoms: Iterator[int], index: int) -> tuple[Pairs, Pairs, list[int]]:
    """A random graph: its modulations, its feedback edges and its carriers."""

    def draw() -> float:
        return uniform(randoms, 0.0, 1.0)

    while True:
        # An order of the operators, modulations along it and feedback against it.
        along = sorted(range(OPERATORS), key=lambda _: draw())
        pairs = [(a, b) for i, a in enumerate(along) for b in along[i + 1 :]]
        modulated = [pair for pair in pairs if draw() < 0.4]
        against = [(b, a) for a, b in pairs] + [(k, k) for k in range(OPERATORS)]
        fed = [pair for pair in against if draw() < 0.2]
        heard = {(a, b) for a, b in modulated + fed}
        for m in range(OPERATORS):
            heard |= {(a, b) for a in range(OPERATORS) for b in range(OPERATORS) if (a, m) in heard and (m, b) in heard}
        closes = all((b, a) in heard for a, b in fed)
        if closes and 2 <= len(fed) <= 5 and len({a for a, _ in fed}) >= 1 + index % 3:
            carriers = [k for k in range(OPERATORS) if draw() < 0.4] or [along[-1]]
            return modulated, sorted(fed), carriers


def drawn(randoms: Iterator[int], index: int, of: tuple[Pairs, Pairs, list[int]]) -> Case:
    """The case of an index on a graph: one of which nothing lags, of which all does or of which a share does."""
    modulated, fed, carriers = of

    def draw(low: float, high: float) -> float:
        return uniform(randoms, low, high)

    length = [16.0, 16.0, draw(1.0, 16.0), draw(0.05, 4.0)][index % 4]
    centre = 0.25 * 2.0 ** draw(-9.0, -2.0)
    operators = []
    for _ in range(OPERATORS):
        speed = min(centre * draw(0.5, 8.0), 0.45)
        bend = draw(-1.0, 1.0) * 0.02 * speed / 16.0 if index % 3 == 0 else 0.0
        operators.append((draw(-0.5, 0.5), speed, bend, 2.0 ** draw(-5.0, 0.5), draw(-0.1, 0.05)))
    sizes = [2.0 * math.pi * size * 2.0 ** abs(rate) for _, _, _, size, rate in operators]
    modulations = []
    for giver, taker in modulated:
        factor = draw(-1.2, 1.2)
        modulations.append((giver, taker, (factor, 0.2 * factor * draw(-1.0, 1.0) if index % 2 else 0.0)))

    def grown(of: list[float]) -> float:
        """The largest eigenvalue of what the operators make of one another where the feedback edges carry so much."""
        matrix = [[0.0] * OPERATORS for _ in range(OPERATORS)]
        for giver, taker, (a, b) in modulations:
            matrix[taker][giver] = sizes[taker] * (abs(a) + abs(b))
        for (giver, taker), size in zip(fed, of, strict=True):
            matrix[taker][giver] = sizes[taker] * size
        return eigenvalue(matrix)

    def scaled(of: list[float], goal: float) -> float:
        """How many times that much takes the eigenvalue to a number."""
        low, high = 0.0, 1.0
        while grown([high * size for size in of]) < goal:
            high *= 2.0
        for _ in range(40):
            middle = (low + high) / 2.0
            low, high = (middle, high) if grown([middle * size for size in of]) < goal else (low, middle)
        return low

    kind = index % 4
    shares = [2.0 ** draw(-1.5, 1.5) for _ in fed]
    signs = [1.0 if draw(0.0, 1.0) < 0.6 else -1.0 for _ in fed]
    once = scaled(shares, draw(0.3, 0.85)) if kind != 1 else 0.0
    late = scaled(shares, draw(0.5, 3.0)) if kind != 0 else 0.0
    feedback = []
    for (giver, taker), share, sign in zip(fed, shares, signs, strict=True):
        own = once * share * sign / 1.1
        lagging = late * share * sign
        slopes = (0.1 * own * draw(-1.0, 1.0), 0.1 * lagging * draw(-1.0, 1.0))
        feedback.append((giver, taker, (own, slopes[0]), (lagging, slopes[1])))
    case = Case(length, 1.4665146651465146 * 2.0 ** draw(-0.5, 2.0), operators, modulations, feedback, carriers, [])
    case.lagged = [draw(-1.0, 1.0) * operators[j][3] for j in case.sources()]
    return case


def main() -> None:
    """Write the file."""
    randoms = splitmix64(SEED)
    graphs = [graph(randoms, index) for index in range(GRAPHS)]
    cases = [drawn(randoms, index, of) for of in graphs for index in range(EACH)]
    with ProcessPoolExecutor() as pool:
        found = list(pool.map(lines, cases, chunksize=1))
    OUTPUT.write_text(HEADER + "\n".join(line for own in found for line in own) + "\n", encoding="utf-8")
    print(f"{len(found)} cases in {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of a voice's graph over stretches of time for keptone-engine's tests.

    python3 scripts/stretch_references.py

Takes the DX7's 32 algorithms, as crates/keptone-model/tests/data/algorithms.txt gives them, over stretches of
up to 16 samples in which each operator's phase is a quadratic in time and its gain an exponential, and what a
loop feeds back at once and late goes in lines (docs/MATH.md §8.2, §9.4, §9.5, §9.6, §11), and in some of them
the factors of the edges as well, which are 1 in the others (§8.4). For each it computes
with mpmath at 40 digits the integral over the stretch of the carriers' sum times cos 2 pi nu x at three
frequencies nu, by Gauss-Legendre rules of 40 nodes on so many panels that half as many again change it by less
than 10^-26; a loop's delay-free solution at every node by secants; and a lagging loop's course by its Taylor
series of 48 terms in whole numbers of 2^-160, whose steps leave less than 10^-32 of it. Its inputs are drawn from
SplitMix64 with a fixed seed.

It writes crates/keptone-engine/tests/data/stretches.txt, every number as the 16 hexadecimal digits of its
binary64, so that the file is the same every time.
"""

import math
import operator
from collections.abc import Callable, Iterator
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from pathlib import Path

import mpmath

import binary64
from binary64 import double_double, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
ALGORITHMS = ROOT / "crates" / "keptone-model" / "tests" / "data" / "algorithms.txt"
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "stretches.txt"
SEED = 0x67726170685F3332
STILL, CLOSED, LAGGING = 64, 48, 48
# As many again of each kind, their edges with factors of their own.
FACTORED = 0x666163746F7273
EDGES = 6
FREQUENCIES = (0.0, 0.2, 0.45)
ORDER = 48
PLACES = 160
ONE = 1 << PLACES
NODES = 40

HEADER = """\
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/stretch_references.py with mpmath; do not edit.
# A line a case, every number the binary64 bits in hexadecimal: the algorithm from 0 on, the length of the
# stretch in samples and the lag in samples; for each of six operators theta0, speed and bend, its phase in
# turns theta0 + speed x + bend x^2 at x samples, and size and rate, its gain size 2^(rate s) at s = 2x/length - 1;
# what the loop feeds back, a unit of its output a0 + a1 s turns at once and a unit of its lagged output
# b0 + b1 s, and the lagged output at the start; for each of six places f0, f1 and f2, the factor
# f0 + f1 s + f2 s^2 of one of the algorithm's modulations, in the ascending order of the operator modulated and
# then of the one that modulates, and 1, 0 and 0 past the last; then the three integrals over the stretch of the
# carriers' sum times cos 2 pi nu x at nu = 0, 0.2 and 0.45, and the loop's output and its lagged output at the
# end, each hi lo; and how much the loop's output there moves with the phases of its operators and of those that
# these hear, one after another, in its gains a turn.
"""

mpmath.mp.dps = 40
TWO_PI = 2 * mpmath.pi
Number = mpmath.mpf


def read_algorithms() -> list[tuple[list[tuple[int, int]], tuple[int, int], list[int]]]:
    """The 32 algorithms of the file that keptone-model's tests read: each algorithm's modulations and feedback
    edge, from and to, and its carriers, by 0-based operator indices."""
    algorithms = []
    for line in ALGORITHMS.read_text(encoding="utf-8").splitlines():
        if not line.startswith("msfa "):
            continue
        _, rest = line.split(": ", 1)
        modulations, feedback, carriers = (part.strip() for part in rest.split("|"))

        def pairs(text: str) -> list[tuple[int, int]]:
            edges = [] if text == "-" else text.split()
            return [(int(edge.split(">")[0]) - 1, int(edge.split(">")[1]) - 1) for edge in edges]

        (edge,) = pairs(feedback)
        algorithms.append((pairs(modulations), edge, [int(c) - 1 for c in carriers.split()]))
    if len(algorithms) != 32:
        raise SystemExit(f"{len(algorithms)} algorithms in {ALGORITHMS}")
    return algorithms


# What an edge carries on a stretch, f0 + f1 s + f2 s^2, by these three.
Factor = tuple[float, float, float]


@dataclass
class Case:
    """A case: its algorithm, the stretch and the operators' laws, all in binary64."""

    algorithm: int
    length: float
    lag: float
    operators: list[tuple[float, float, float, float, float]]
    at_once: tuple[float, float]
    late: tuple[float, float]
    lagged: float
    factors: list[Factor]

    def numbers(self) -> list[float]:
        """Its numbers as its line writes them."""
        operators = [number for operator in self.operators for number in operator]
        factors = [number for factor in self.factors for number in factor]
        loop = [*self.at_once, *self.late, self.lagged]
        return [float(self.algorithm), self.length, self.lag, *operators, *loop, *factors]


class Graph:
    """An algorithm's operators in an order in which each comes after its modulators, but for the loop's edge."""

    def __init__(self, algorithm: tuple[list[tuple[int, int]], tuple[int, int], list[int]]) -> None:
        modulations, (self.giver, self.taker), self.carriers = algorithm
        # Each operator's modulators, with the places of their edges.
        edges = sorted(modulations, key=lambda edge: (edge[1], edge[0]))
        self.modulators = [[(a, place) for place, (a, b) in enumerate(edges) if b == k] for k in range(6)]
        self.order: list[int] = []
        while len(self.order) < 6:
            ready = [k for k in range(6) if k not in self.order and all(m in self.order for m, _ in self.modulators[k])]
            self.order.append(max(ready))
        # The loop's operators, those before them and those that hear them.
        reached, leads = {self.taker}, {self.giver}
        for k in self.order:
            if any(m in reached for m, _ in self.modulators[k]):
                reached.add(k)
        for k in reversed(self.order):
            if any(k == m for j in leads for m, _ in self.modulators[j]):
                leads.add(k)
        self.loop = [k for k in self.order if k in reached and k in leads]
        self.beyond = [k for k in self.order if k in reached and k not in leads]
        self.before = [k for k in self.order if k not in reached]
        # The places of the edges within it.
        self.within = [place for k in self.loop for m, place in self.modulators[k] if m in self.loop]

    def fastest(self, case: Case) -> float:
        """A bound of the turns a sample that a carrier makes."""
        speeds = [0.0] * 6
        gains = [size * 2.0 ** abs(rate) for _, _, _, size, rate in case.operators]
        share = sum(abs(x) for x in (*case.at_once, *case.late))
        for _ in range(6 if self.loop else 1):
            for k in self.order:
                heard = sum(
                    gains[m] * (speeds[m] * largest(case.factors[i]) + steepest(case.factors[i], case.length))
                    for m, i in self.modulators[k]
                )
                if k == self.taker:
                    heard += share * gains[self.giver] * speeds[self.giver]
                speeds[k] = abs(case.operators[k][1]) * 1.5 + 2.0 * math.pi * heard
        return max(speeds[k] for k in self.carriers)


def largest(factor: Factor) -> float:
    """A bound of a factor's size over a stretch."""
    return sum(abs(x) for x in factor)


def steepest(factor: Factor, length: float) -> float:
    """A bound of its slope's, a sample of a stretch of so many."""
    _, slope, bend = factor
    return 2.0 * (abs(slope) + 2.0 * abs(bend)) / length


class Laws:
    """The laws of a case at 40 digits."""

    def __init__(self, case: Case) -> None:
        self.case = case
        self.length = Number(case.length)
        self.operators = [tuple(Number(x) for x in operator) for operator in case.operators]
        self.at_once = tuple(Number(x) for x in case.at_once)
        self.late = tuple(Number(x) for x in case.late)
        self.factors = [tuple(Number(x) for x in factor) for factor in case.factors]

    def s(self, x: Number) -> Number:
        """The place in the stretch from -1 to 1."""
        return 2 * x / self.length - 1

    def phase(self, k: int, x: Number) -> Number:
        """An operator's own phase in turns."""
        theta, speed, bend, _, _ = self.operators[k]
        return theta + x * (speed + x * bend)

    def factor(self, place: int, x: Number) -> Number:
        """What an edge carries."""
        first, slope, bend = self.factors[place]
        s = self.s(x)
        return first + s * (slope + s * bend)

    def gain(self, k: int, x: Number) -> Number:
        """An operator's gain."""
        _, _, _, size, rate = self.operators[k]
        return size * mpmath.power(2, rate * self.s(x))


def fixed(value: Number) -> int:
    """A number in whole numbers of 2^-160."""
    return int(mpmath.nint(mpmath.ldexp(value, PLACES)))


def number(value: int) -> Number:
    """The number that so many of 2^-160 are."""
    return mpmath.ldexp(Number(value), -PLACES)


def folded(a: list[int], b: list[int], n: int, first: int = 0) -> int:
    """The sum of a_j b_(n - j) for j from `first` to n, as far as both go."""
    last = min(n, len(a) - 1)
    first = max(first, n - len(b) + 1)
    if first > last:
        return 0
    return sum(map(operator.mul, a[first : last + 1], b[n - last : n - first + 1][::-1], strict=True)) >> PLACES


class Course:
    """The course of a lagging loop over a stretch as its Taylor series, step after step."""

    def __init__(self, graph: Graph, laws: Laws) -> None:
        self.steps: list[tuple[Number, Number, Number, list[list[int]]]] = []
        self.graph, self.laws = graph, laws
        start, lagged, unit = Number(0), Number(laws.case.lagged), Number(1) / 16
        goal = fixed(Number(10) ** -32)
        while start < laws.length:
            outputs, returned = self.expand(start, lagged, unit)
            # How far the last terms allow a step to go, in units.
            largest = max(max(abs(terms[n]) for n in (ORDER - 1, ORDER)) for terms in [*outputs, returned])
            reach = mpmath.power(Number(goal) / max(largest, 1), Number(1) / ORDER)
            if reach < Number(1) / 2 or largest > ONE << 40:
                unit /= 4
                continue
            end = min(start + min(reach, 2) * unit, laws.length)
            self.steps.append((start, end, unit, outputs))
            lagged = number(horner(returned, fixed((end - start) / unit)))
            start = end
            unit *= min(max(reach, Number(1) / 2), 2)
        self.lagged = lagged

    def expand(self, start: Number, lagged: Number, unit: Number) -> tuple[list[list[int]], list[int]]:
        """The terms of every operator's output and of the lagged output in (x - start)/unit."""
        laws, graph = self.laws, self.graph
        shares = [
            [fixed(first + slope * laws.s(start)), fixed(2 * slope * unit / laws.length)]
            for first, slope in (laws.at_once, laws.late)
        ]
        own, gains = [], []
        for theta, speed, bend, size, rate in laws.operators:
            whole = [theta + start * (speed + start * bend), (speed + 2 * bend * start) * unit, bend * unit**2]
            own.append([fixed(term) for term in whole])
            logarithm = 2 * rate * unit / laws.length * mpmath.log(2)
            gain = [size * mpmath.power(2, rate * laws.s(start))]
            for n in range(1, ORDER + 1):
                gain.append(gain[-1] * logarithm / n)
            gains.append([fixed(term) for term in gain])
        # How far along the stretch a unit goes.
        pace = 2 * unit / laws.length
        factors = [
            [
                fixed(laws.factor(place, start)),
                fixed((slope + 2 * bend * laws.s(start)) * pace),
                fixed(bend * pace**2),
            ]
            for place, (_, slope, bend) in enumerate(laws.factors)
        ]
        turn = fixed(TWO_PI)
        lag = fixed(unit / Number(laws.case.lag))
        sines, cosines, slopes, outputs = ([[0] * (ORDER + 1) for _ in range(6)] for _ in range(4))
        returned = [fixed(lagged)] + [0] * ORDER

        def take(k: int, n: int, turns: int) -> None:
            if n == 0:
                angle = TWO_PI * number(turns)
                sines[k][0], cosines[k][0] = fixed(mpmath.sin(angle)), fixed(mpmath.cos(angle))
            else:
                slopes[k][n] = n * turn * turns >> PLACES
                sines[k][n] = folded(slopes[k], cosines[k], n, 1) // n
                cosines[k][n] = -folded(slopes[k], sines[k], n, 1) // n
            outputs[k][n] = folded(gains[k], sines[k], n)

        def turns_of(k: int, n: int) -> int:
            heard = sum(folded(factors[i], outputs[m], n) for m, i in graph.modulators[k])
            return (own[k][n] if n < 3 else 0) + heard

        for n in range(ORDER + 1):
            for k in graph.before:
                take(k, n, turns_of(k, n))
            back = folded(shares[1], returned, n) + folded(shares[0], outputs[graph.giver], n, 1)

            def around(given: int, n: int = n, back: int = back) -> int:
                """The loop's n-th term from what its own n-th term is taken for."""
                for k in graph.loop:
                    fed = back + (shares[0][0] * given >> PLACES) if k == graph.taker else 0
                    take(k, n, turns_of(k, n) + fed)
                return outputs[graph.giver][n]

            zero = around(0)
            if shares[0][0]:
                if n == 0:
                    found = solution(lambda given: number(around(fixed(given))), number(gains[graph.giver][0]))
                    around(fixed(found))
                else:
                    # The n-th term is a line in what it is taken for.
                    around((zero << PLACES) // (ONE - (around(ONE) - zero)))
            for k in graph.beyond:
                take(k, n, turns_of(k, n))
            if n < ORDER:
                returned[n + 1] = ((outputs[graph.giver][n] - returned[n]) * lag >> PLACES) // (n + 1)
        return outputs, returned

    def at(self, x: Number) -> list[Number]:
        """Every operator's output at a place."""
        for start, end, unit, outputs in self.steps:
            if x <= end:
                place = fixed((x - start) / unit)
                return [number(horner(terms, place)) for terms in outputs]
        raise ValueError(f"{x} lies beyond the stretch")


def horner(terms: list[int], x: int) -> int:
    """The value of a polynomial in whole numbers of 2^-160."""
    value = 0
    for term in reversed(terms):
        value = (value * x >> PLACES) + term
    return value


def swayed(graph: Graph, laws: Laws, course: Course | None) -> Number:
    """How much the loop's output at the stretch's end moves with its operators' phases there, one after another, in its
    gains a turn."""
    small = Number(10) ** -18

    def given() -> Number:
        if course is None:
            return outputs_at(graph, laws, laws.length)[graph.giver]
        outputs, _ = course.expand(laws.length, course.lagged, Number(1) / 1024)
        return number(outputs[graph.giver][0])

    there, whole = given(), Number(0)
    for k, kept in enumerate(laws.operators):
        laws.operators[k] = (kept[0] + small, *kept[1:])
        whole += abs(given() - there) / small
        laws.operators[k] = kept
    return whole / laws.gain(graph.giver, laws.length)


def solution(around: Callable[[Number], Number], bound: Number) -> Number:
    """The value that a loop gives back of itself, the only one, by a few halvings and then by secants."""
    low, high = -abs(bound), abs(bound)
    for _ in range(6):
        middle = (low + high) / 2
        if around(middle) > middle:
            low = middle
        else:
            high = middle
    before, value = low, high
    first, second = around(before) - before, around(value) - value
    for _ in range(16):
        if second in (0, first) or abs(second) < Number(10) ** -38:
            break
        before, value = value, value - second * (value - before) / (second - first)
        first, second = second, around(value) - value
    if abs(second) > Number(10) ** -34 * (1 + abs(bound)):
        raise ValueError(f"no solution: {second}")
    return value


def outputs_at(graph: Graph, laws: Laws, x: Number) -> list[Number]:
    """Every operator's output at a place where nothing lags."""
    outputs = [Number(0)] * 6
    gains = [laws.gain(k, x) for k in range(6)]
    phases = [laws.phase(k, x) for k in range(6)]
    share = laws.at_once[0] + laws.at_once[1] * laws.s(x)
    factors = [laws.factor(place, x) for place in range(EDGES)]

    def take(k: int, fed: Number) -> None:
        turns = sum((factors[i] * outputs[m] for m, i in graph.modulators[k]), phases[k] + fed)
        outputs[k] = gains[k] * mpmath.sin(TWO_PI * turns)

    def through(given: Number) -> Number:
        for k in graph.loop:
            take(k, share * given if k == graph.taker else Number(0))
        return outputs[graph.giver]

    for k in graph.before:
        take(k, Number(0))
    through(solution(through, gains[graph.giver]) if share != 0 else Number(0))
    for k in graph.beyond:
        take(k, Number(0))
    return outputs


RULE = None


def rule() -> tuple[list[Number], list[Number]]:
    """The nodes on [0, 1] and the weights of the Gauss-Legendre rule of 40 nodes."""
    global RULE  # noqa: PLW0603 -- made once in each process
    if RULE is None:
        nodes, weights = [], []
        for i in range(NODES):
            x = mpmath.cos(mpmath.pi * (i + Number(3) / 4) / (NODES + Number(1) / 2))
            for _ in range(8):
                x -= mpmath.legendre(NODES, x) / slope(x)
            nodes.append((1 + x) / 2)
            weights.append(1 / ((1 - x * x) * slope(x) ** 2))
        RULE = nodes, weights
    return RULE


def slope(x: Number) -> Number:
    """The derivative of Legendre's polynomial of degree 40."""
    return NODES * (x * mpmath.legendre(NODES, x) - mpmath.legendre(NODES - 1, x)) / (x * x - 1)


def integrals(at: Callable[[Number], Number], length: Number, panels: int) -> list[Number]:
    """The three integrals over so many panels of one length."""
    nodes, weights = rule()
    width = length / panels
    sums = [Number(0)] * len(FREQUENCIES)
    for panel in range(panels):
        for node, weight in zip(nodes, weights, strict=True):
            x = width * (panel + node)
            value = at(x) * weight * width
            for i, frequency in enumerate(FREQUENCIES):
                sums[i] += value * mpmath.cos(TWO_PI * Number(frequency) * x)
    return sums


def line(case: Case) -> str:
    """A case's line."""
    graph, laws = Graph(read_algorithms()[case.algorithm]), Laws(case)
    course = None if case.late == (0.0, 0.0) else Course(graph, laws)
    if course is None:
        outputs, lagged = (lambda x: outputs_at(graph, laws, x)), None
    else:
        outputs, lagged = course.at, course.lagged

    def total(x: Number) -> Number:
        there = outputs(x)
        return sum(there[k] for k in graph.carriers)

    panels = max(1, math.ceil(case.length * min(graph.fastest(case), 2.0) / 2.5))
    found = integrals(total, laws.length, panels)
    while True:
        panels += (panels + 1) // 2
        finer = integrals(total, laws.length, panels)
        if max(abs(a - b) for a, b in zip(found, finer, strict=True)) < Number(10) ** -26:
            break
        found = finer
    given = outputs(laws.length)[graph.giver]
    values = [*finer, given, given if lagged is None else lagged]
    numbers = [*case.numbers(), *(part for value in values for part in double_double(value))]
    return binary64.line([*numbers, float(swayed(graph, laws, course))])


def factor_of(draw: Callable[[float, float], float], number: int, *, within: bool) -> Factor:
    """The factor of an edge: one that holds still, one that goes along a line, perhaps through 0, one that bends, as
    the product of two that go along lines does, or for an edge outside of the loop 0 itself, always or in the middle
    alone."""
    first = draw(-1.5, 1.5)
    if within:
        first = math.copysign(max(abs(first), 0.2), first)
    elif draw(0.0, 1.0) < 0.1:
        return 0.0, 0.0, 0.0
    size = 0.3 if within else 1.0
    slope = draw(-0.5, 0.5) * size if number % 2 else 0.0
    if number % 4 == 1 and not within:
        first = 0.0
    return first, slope, draw(-0.4, 0.4) * size if number % 3 == 1 else 0.0


def drawn(randoms: Iterator[int], number: int, *, factored: bool) -> Case:
    """The case of a number: without a loop's feedback, with one that is solved at once, or with one that lags."""

    def draw(low: float, high: float) -> float:
        return uniform(randoms, low, high)

    kind = 0 if number < STILL else 1 if number < STILL + CLOSED else 2
    loops = [3, 5]  # Algorithms 4 and 6, whose loops go through three operators and two.
    algorithm = number % 32 if kind == 0 or number % 4 else loops[number // 4 % 2]
    length = [16.0, 16.0, draw(1.0, 16.0), draw(0.05, 4.0)][number % 4]
    # From some hundred hertz to a quarter of the rate, the ratios of a patch about it.
    centre = 0.25 * 2.0 ** draw(-9.0, -1.0)
    operators = []
    for _ in range(6):
        speed = min(centre * draw(0.5, 8.0), 0.45)
        bend = draw(-1.0, 1.0) * 0.02 * speed / 16.0 if number % 3 == 0 else 0.0
        size = 2.0 ** draw(-6.0, 1.0)
        rate = draw(-0.05, 0.05) if number % 5 else draw(-1.0, 0.2)
        operators.append((draw(-0.5, 0.5), speed, bend, size, rate))
    at_once, late, lagged, lag = (0.0, 0.0), (0.0, 0.0), 0.0, 1.4665146651465146
    graph = Graph(read_algorithms()[algorithm])
    count = sum(len(modulators) for modulators in graph.modulators)
    factors = [(1.0, 0.0, 0.0)] * EDGES
    if factored:
        factors[:count] = [factor_of(draw, number, within=place in graph.within) for place in range(count)]
    if kind:
        # The turns that take the loop's gain to a number of radians.
        gain = math.prod(2.0 * math.pi * operators[k][3] * 2.0 ** abs(operators[k][4]) for k in graph.loop)
        gain *= math.prod(largest(factors[place]) for place in graph.within)
        if kind == 1:
            share = draw(-0.85, 0.85) / gain
            at_once = (share, 0.05 * share * draw(-1.0, 1.0))
        else:
            share = draw(0.92, 6.0) * (1.0 if draw(0.0, 1.0) < 0.8 else -1.0) / gain
            weight = 1.0 if number % 2 else draw(0.1, 0.9)
            at_once = (0.0, 0.0) if weight == 1.0 else (min(1.0, 0.8 / abs(share * gain)) * (1.0 - weight) * share, 0.0)
            late = (weight * share, 0.05 * share * draw(-1.0, 1.0))
            lagged = draw(-1.0, 1.0) * operators[graph.giver][3]
            lag *= 2.0 ** draw(-0.5, 2.0)
    return Case(algorithm, length, lag, operators, at_once, late, lagged, factors)


def main() -> None:
    """Write the file."""
    count = STILL + CLOSED + LAGGING
    cases = []
    for seed, factored in [(SEED, False), (FACTORED, True)]:
        randoms = splitmix64(seed)
        cases += [drawn(randoms, number, factored=factored) for number in range(count)]
    with ProcessPoolExecutor() as pool:
        lines = list(pool.map(line, cases, chunksize=1))
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"{len(lines)} cases in {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

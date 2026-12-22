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

At another kappa the loop of the algorithm's feedback edge gives its own jets (MATH §9.6, §9.7, §10.10): the value fed
back is the delay-free solution, kappa as it is or scaled to a clamp of the loop gain; the relaxation's Y, which moves
toward the loop's output by its lag; or a mean that holds still. The jets are computed as keptone-engine computes them
(Plan::looped), with the bound of its error followed through its operations and its solvers' own, and checked against
their definition: the loop's output at the instant and 10^-20 of a sample on either side of it, theta and g along their
jets, the delay-free solution solved anew at each and Y along its own law, whose differences give its derivatives. Lines
"loop" with the algorithm's number, the model (0 delay-free, 1 clamp, 2 a lag, 3 a mean), kappa, the value returned, the
lag in engine samples and the clamp, then as the lines "jets".
"""

from __future__ import annotations

import math
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, splitmix64, uniform
from evaluation_references import read_algorithms

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "jets.txt"
SEED = 0x6A657473
CASES = 8
LOOP_SEED = 0x6C6F6F70
# The models, and how many loops of each are drawn for each algorithm.
SOLVED, CLAMPED, LAGGED, MEAN = range(4)
LOOPS = (SOLVED, SOLVED, SOLVED, CLAMPED, CLAMPED, LAGGED, LAGGED, LAGGED, MEAN, MEAN)
mpmath.mp.dps = 60
# The part of a sample over which a derivative's definition is checked.
STEP = mpmath.mpf(10) ** -20

# The head of the file written, which names its copyright holder and license as every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/jet_references.py with mpmath; do not edit.
# jets, the algorithm's number, each operator's theta, theta', theta'', g, g', g'', then each operator's output's
# value, slope and curvature and the sum's, each as high, low and the bound of its error: binary64 bits in hexadecimal.
# loop, the algorithm's number and its feedback's model, kappa, the value returned, the lag in samples and the clamp,
# and then the same.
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

    def __truediv__(self, other: Tracked) -> Tracked:
        """A quotient, rounded once."""
        value = self.value / other.value
        error = (self.error + abs(value) * other.error) / abs(other.value) + U * abs(value)
        return Tracked(value, error)

    def held(self, most: mpmath.mpf) -> Tracked:
        """It held within a bound on either side, 1/2 or pi^2, the latter within 3u of itself in binary64."""
        if abs(self.value) + self.error < most * (1 - 4 * U):
            return self
        return Tracked(max(-most, min(most, self.value)), self.error + 3 * U * most)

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

    def sine(self, *, carried: bool = False) -> Jet:
        """sin 2 pi x as Jet::sine_and_cosine gives it: turn = 2 pi x', bend = 2 pi x'', square = turn^2,
        slope turn cos, curvature bend cos - square sin; and `carried`, as a carrier's sum takes it (Jet::sines), x'
        held within 1/2 and the curvature within pi^2."""
        x = self.value.value
        s, c = mpmath.sin(2 * mpmath.pi * x), mpmath.cos(2 * mpmath.pi * x)
        # The argument's error moves each by 2 pi times the other's size.
        sine = Tracked(s, SINE * abs(s) + 2 * mpmath.pi * abs(c) * self.value.error)
        cosine = Tracked(c, SINE * abs(c) + 2 * mpmath.pi * abs(s) * self.value.error)

        def by_tau(t: Tracked) -> Tracked:
            value = 2 * mpmath.pi * t.value
            return Tracked(value, 2 * mpmath.pi * t.error + (TAU_ERROR + U) * abs(value))

        turn, bend = by_tau(self.slope.held(mpmath.mpf(1) / 2) if carried else self.slope), by_tau(self.curvature)
        square = turn * turn
        curvature = bend * cosine - square * sine
        return Jet(sine, turn * cosine, curvature.held(mpmath.pi**2) if carried else curvature)


@dataclass
class Loop:
    """How an algorithm's loop feeds back: its model, its edge's kappa, the value returned, the lag in samples and the
    clamp of the loop gain."""

    model: int
    kappa: float
    returned: float
    lag: float
    clamp: float


TAU = Tracked(2 * mpmath.pi, TAU_ERROR * 2 * mpmath.pi)


def loop_order(algorithm: tuple) -> list[int]:
    """The operators of an algorithm's loop from the one that its feedback edge enters to the one that it leaves."""
    modulations, (last, first), _ = algorithm
    chain = [first]
    while chain[-1] != last:
        chain.append(next(k for j, k in modulations if j == chain[-1] and (k == last or first != last)))
    return chain


def loop_gain(chain: list[int], gains: list[Tracked], kappa: float) -> Tracked:
    """The loop gain as Plan::gain forms it: 2 pi (kappa g) of the operator entered, times 2 pi g of each other."""
    product = Tracked.exact(1.0)
    for place, k in enumerate(chain):
        factor = TAU * (Tracked.exact(kappa) * gains[k]) if place == 0 else TAU * gains[k]
        product = product * factor
    return product


def chained(
    modulators: list[list[int]], chain: list[int], inputs: list[tuple[Jet, Jet]], out: list[Jet], term: Tracked
) -> tuple[Tracked, Tracked]:
    """The loop's output with a term of its feedback edge in mu, and its slope in that term, as Plan::chain forms
    them, the operators outside it given."""
    values: dict[int, Tracked] = {}
    slopes: dict[int, Tracked] = {}
    for place, k in enumerate(chain):
        phase, gain = inputs[k][0].value, inputs[k][1].value
        mu, slope = Tracked.exact(0.0), Tracked.exact(1.0 if place == 0 else 0.0)
        for j in modulators[k]:
            mu = mu + (values[j] if j in values else out[j].value)
            slope = slope + slopes[j] if j in slopes else slope
        if place == 0:
            mu = mu + term
        x = phase + mu
        sine = Jet(x, Tracked.exact(0.0), Tracked.exact(0.0)).sine().value
        c = mpmath.cos(2 * mpmath.pi * x.value)
        cosine = Tracked(c, SINE * abs(c) + 2 * mpmath.pi * abs(sine.value) * x.error)
        values[k] = gain * sine
        slopes[k] = (gain * TAU) * cosine * slope
    return values[chain[-1]], slopes[chain[-1]]


def root(evaluate: Callable[[mpmath.mpf], tuple[mpmath.mpf, mpmath.mpf]], start: mpmath.mpf) -> mpmath.mpf:
    """The root of y = G(y), whose slope lies below 1, by Newton from a start, `evaluate` giving G and its slope."""
    y = start
    for _ in range(200):
        value, slope = evaluate(y)
        step = (value - y) / (1 - slope)
        y += step
        if abs(step) <= mpmath.mpf(10) ** -(mpmath.mp.dps - 5) * (1 + abs(y)):
            return y
    raise ValueError("a loop's solution does not converge")


def scaled_kappa(chain: list[int], inputs: list[tuple[Jet, Jet]], loop: Loop) -> Jet:
    """The loop's kappa as a jet, scaled to the clamp of its loop gain where that passes it, as Plan::scaled_kappa forms
    it."""
    there = loop_gain(chain, [gain.value for _, gain in inputs], loop.kappa)
    if loop.model != CLAMPED or abs(there.value) <= loop.clamp:
        return Jet.exact(loop.kappa, 0.0, 0.0)
    share = Jet.exact(1.0, 0.0, 0.0)
    for k in chain:
        gain = inputs[k][1]
        share = share * Jet(gain.value / gain.value, gain.slope / gain.value, gain.curvature / gain.value)
    square = share.slope * share.slope
    scale = Tracked.exact(loop.kappa) * (Tracked.exact(loop.clamp) / Tracked(abs(there.value), there.error))
    falls = Tracked(-share.slope.value, share.slope.error)
    still = Tracked.exact(0.0)
    return Jet(Tracked.exact(1.0), falls, square.twice() - share.curvature) * Jet(scale, still, still)


@dataclass
class Feeding:
    """An algorithm's loop with its operators' theta and g, and the operators' outputs so far."""

    modulators: list[list[int]]
    chain: list[int]
    inputs: list[tuple[Jet, Jet]]
    kappa: Jet
    out: list[Jet]
    carried: list[Jet]

    def evaluated(self, fed: Jet) -> Jet:
        """The loop's operators with a value fed back, and its output."""
        first, last = self.chain[0], self.chain[-1]
        term = self.kappa * fed
        for k in self.chain:
            mu = Jet.zero()
            for j in sorted([*self.modulators[k], *([last] if k == first else [])]):
                mu = mu + (term if k == first and j == last else self.out[j])
            phase, gain = self.inputs[k]
            self.out[k], self.carried[k] = (gain * (phase + mu).sine(carried=held) for held in (False, True))
        return self.out[last]

    def through(self, term: Tracked) -> tuple[Tracked, Tracked]:
        """The loop's output with a term of its feedback edge in mu, and its slope in that term."""
        return chained(self.modulators, self.chain, self.inputs, self.out, term)

    def solution(self) -> Tracked:
        """The delay-free solution, with the error of its solver, which stops within the rounding of the loop's
        equation: its residual over the equation's slope."""
        kappa = self.kappa.value

        def evaluate(y: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
            value, slope = self.through(Tracked.exact(kappa.value * y))
            return value.value, slope.value * kappa.value

        y = root(evaluate, mpmath.mpf(0))
        value, slope = self.through(kappa * Tracked.exact(y))
        first, last = (abs(self.inputs[k][1].value.value) for k in (self.chain[0], self.chain[-1]))
        residual = value.error + 8 * U * (last + abs(y) + 2 * mpmath.pi * first)
        return Tracked(y, residual / (1 - slope.value * kappa.value))

    def fed(self, loop: Loop) -> Jet:
        """The value that the loop feeds back as a jet, by its model."""
        still = Tracked.exact(0.0)
        value = Tracked.exact(loop.returned) if loop.model in (LAGGED, MEAN) else self.solution()
        if loop.model == MEAN:
            return Jet(value, still, still)
        there = self.evaluated(Jet(value, still, still))
        if loop.model == LAGGED:
            lag = Tracked.exact(loop.lag)
            slope = (there.value - value) / lag
            return Jet(value, slope, (self.evaluated(Jet(value, slope, still)).slope - slope) / lag)
        rest = Tracked.exact(1.0) - self.through(self.kappa.value * value)[1] * self.kappa.value
        slope = there.slope / rest
        return Jet(value, slope, self.evaluated(Jet(value, slope, still)).curvature / rest)


def looped(algorithm: tuple, inputs: list[tuple[Jet, Jet]], loop: Loop) -> tuple[list[Jet], Jet]:
    """Each operator's output jet and the carriers' sum, the loop's as Plan::looped forms them."""
    modulations, _, carriers = algorithm
    modulators = [sorted(j for j, k in modulations if k == operator) for operator in range(6)]
    chain = loop_order(algorithm)
    outside = {j for k in chain for j in modulators[k]} - set(chain)
    kappa = scaled_kappa(chain, inputs, loop)
    feeding = Feeding(modulators, chain, inputs, kappa, *([Jet.zero() for _ in range(6)] for _ in range(2)))
    out, carried = feeding.out, feeding.carried
    done: list[int] = []
    while len(done) < 6:
        if chain[0] not in done and all(j in done for j in outside):
            feeding.evaluated(feeding.fed(loop))
            done += chain
            continue
        k = next(k for k in range(6) if k not in [*done, *chain] and all(j in done for j in modulators[k]))
        mu = Jet.zero()
        for j in modulators[k]:
            mu = mu + out[j]
        phase, gain = inputs[k]
        out[k], carried[k] = (gain * (phase + mu).sine(carried=held) for held in (False, True))
        done.append(k)
    total = Jet.zero()
    for carrier in sorted(carriers):
        total = total + carried[carrier]
    return out, total


def defined(algorithm: tuple, inputs: list[tuple[Jet, Jet]], loop: Loop) -> list[tuple[mpmath.mpf, ...]]:
    """Each operator's output, its slope and its curvature by their definition: its values at the instant and a step on
    either side of it, theta and g along their jets."""
    modulations, _, _ = algorithm
    modulators = [sorted(j for j, k in modulations if k == operator) for operator in range(6)]
    chain = loop_order(algorithm)
    first, last = chain[0], chain[-1]

    def along(jet: Jet, t: mpmath.mpf) -> mpmath.mpf:
        return jet.value.value + jet.slope.value * t + jet.curvature.value * t * t / 2

    def at(t: mpmath.mpf, fed: Callable[[mpmath.mpf], mpmath.mpf] | None) -> list[mpmath.mpf]:
        """The outputs t samples after the instant, `fed` giving the value fed back there or none the solution."""
        kappa = mpmath.mpf(loop.kappa)
        if loop.model == CLAMPED:
            product = 2 * mpmath.pi * kappa * along(inputs[first][1], t)
            for k in chain[1:]:
                product *= 2 * mpmath.pi * along(inputs[k][1], t)
            if abs(product) > loop.clamp:
                kappa *= mpmath.mpf(loop.clamp) / abs(product)

        def through(y: mpmath.mpf) -> list[mpmath.mpf]:
            out: dict[int, mpmath.mpf] = {}
            while len(out) < 6:
                for k in range(6):
                    if k in out or not all(j in out for j in modulators[k]):
                        continue
                    mu = sum((out[j] for j in modulators[k]), mpmath.mpf(0)) + (kappa * y if k == first else 0)
                    out[k] = along(inputs[k][1], t) * mpmath.sin(2 * mpmath.pi * (along(inputs[k][0], t) + mu))
            return [out[k] for k in range(6)]

        if fed is not None:
            return through(fed(t))
        y = mpmath.mpf(0)
        for _ in range(100):
            value = through(y)[last]
            slope = (through(y + STEP)[last] - through(y - STEP)[last]) / (2 * STEP)
            step = (value - y) / (1 - slope)
            y += step
            if abs(step) <= mpmath.mpf(10) ** -90:
                break
        return through(y)

    if loop.model in (SOLVED, CLAMPED):
        fed = None
    elif loop.model == MEAN:

        def fed(_: mpmath.mpf) -> mpmath.mpf:
            return mpmath.mpf(loop.returned)

    else:
        start, lag = mpmath.mpf(loop.returned), mpmath.mpf(loop.lag)
        slope = (at(mpmath.mpf(0), lambda _: start)[last] - start) / lag
        ends = [at(t, lambda t: start + slope * t)[last] for t in (-STEP, STEP)]
        bend = ((ends[1] - ends[0]) / (2 * STEP) - slope) / lag

        def fed(t: mpmath.mpf) -> mpmath.mpf:
            return start + slope * t + bend * t * t / 2

    before, there, after = (at(t, fed) for t in (-STEP, mpmath.mpf(0), STEP))
    return [
        (there[k], (after[k] - before[k]) / (2 * STEP), (after[k] - 2 * there[k] + before[k]) / STEP**2)
        for k in range(6)
    ]


def drawn_loop(randoms: Iterator[int], algorithm: tuple, model: int) -> tuple[list[tuple[Jet, Jet]], Loop]:
    """A loop of a model with its operators' theta and g: kappa at an FB of the scale, the loop's gains scaled to a loop
    gain below the relaxation's onset, below or above the clamp, or up to FB 7's at full level."""
    inputs = drawn(randoms, 0)
    chain = loop_order(algorithm)
    kappa = 2.0 ** uniform(randoms, -7.0, -1.0) * (-1.0 if next(randoms) % 4 == 0 else 1.0)
    clamp = uniform(randoms, 0.3, 0.999)
    wanted = {
        SOLVED: lambda: uniform(randoms, 0.05, 0.89),
        CLAMPED: lambda: uniform(randoms, 0.1, 4.0),
        LAGGED: lambda: uniform(randoms, 1.01, 6.3),
        MEAN: lambda: uniform(randoms, 0.05, 6.3),
    }[model]()
    size = 2 * math.pi * abs(kappa)
    for place, k in enumerate(chain):
        size *= inputs[k][1].value.value * (2 * math.pi if place > 0 else 1)
    share = float((wanted / size) ** (mpmath.mpf(1) / len(chain)))
    for k in chain:
        phase, gain = inputs[k]
        inputs[k] = (
            phase,
            Jet.exact(*(float(part.value * share) for part in (gain.value, gain.slope, gain.curvature))),
        )
    reach = float(inputs[chain[-1]][1].value.value)
    returned = 0.0 if model in (SOLVED, CLAMPED) else reach * uniform(randoms, -1.0, 1.0)
    return inputs, Loop(model, kappa, returned, uniform(randoms, 1.0, 6.0), clamp)


def loops() -> Iterator[str]:
    """The lines of the loops, each checked against its definition."""
    randoms = splitmix64(LOOP_SEED)
    for number, algorithm in enumerate(read_algorithms(), 1):
        for model in LOOPS:
            inputs, loop = drawn_loop(randoms, algorithm, model)
            out, total = looped(algorithm, inputs, loop)
            with mpmath.workdps(100):
                for jet, parts in zip(out, defined(algorithm, inputs, loop), strict=True):
                    for tracked_part, part in zip((jet.value, jet.slope, jet.curvature), parts, strict=True):
                        if abs(tracked_part.value - part) > mpmath.mpf(10) ** -25 * (1 + abs(part)):
                            raise ValueError(f"algorithm {number}, model {model}: {tracked_part.value} for {part}")
            numbers = [loop.kappa, loop.returned, loop.lag, loop.clamp, *flat(inputs)]
            numbers += [x for jet in [*out, total] for x in tracked(jet)]
            yield f"loop {number} {model} {line(numbers)}"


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
    out, carried = ([Jet.zero() for _ in range(6)] for _ in range(2))
    for k in order(modulators):
        phase, gain = inputs[k]
        mu = Jet.zero()
        for j in modulators[k]:
            mu = mu + out[j]
        out[k], carried[k] = (gain * (phase + mu).sine(carried=held) for held in (False, True))
    total = Jet.zero()
    for carrier in sorted(carriers):
        total = total + carried[carrier]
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


def flat(inputs: list[tuple[Jet, Jet]]) -> list[float]:
    """Each operator's theta and g as their jets' six numbers."""
    return [
        float(x.value) for phase, gain in inputs for jet in (phase, gain) for x in (jet.value, jet.slope, jet.curvature)
    ]


def main() -> None:
    """Writes the file."""
    randoms = splitmix64(SEED)
    lines = []
    for number, algorithm in enumerate(read_algorithms(), 1):
        for case in range(CASES):
            inputs = drawn(randoms, case)
            out, total = outputs(algorithm, inputs)
            numbers = flat(inputs) + [x for jet in [*out, total] for x in tracked(jet)]
            lines.append(f"jets {number} {line(numbers)}")
    lines += loops()
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

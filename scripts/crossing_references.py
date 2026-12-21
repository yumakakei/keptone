#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of an operator's crossings of the end level for keptone-engine's tests.

    python3 scripts/crossing_references.py

Finds every instant at which an operator's T crosses the end level of eg.end_db (docs/MATH.md §4.6, §10.10) while its
envelope runs through a few thousand samples and changes ramp its offset (§4.7), with mpmath at 400 bits, at binary64
inputs: the envelope as scripts/envelope_references.py runs it, exactly, and the offset the target less (1 - r) times
the ramp's difference, r the time since the change over the glide, up to the ramp's end, and the target or silence from
there on. Between a segment's ends, the key events, the changes, the ramps' ends and the corners of the segment's law,
its knee, its arrival and, while a ramp lowers the offset of an attack, the instant at which T turns, T is monotone:
where it lies on either side of the end level at two of these that follow each other, the one instant between them at
which it meets it is found by bisection and Newton's iteration. The scenarios are designed, two crossings in one sample
on either side of where T turns among them, and drawn from SplitMix64 with a fixed seed, their end level near a T that
they reach; one is drawn again where T lies at one of those instants within the errors of the end level, where
keptone-engine may take it on the other side, or where a crossing's bound is too wide to test it.

Beside each instant it gives a bound on keptone-engine's error, first order in u = 2^-53: the errors of T that
scripts/envelope_references.py follows through every piece of law and those of the offset, at the crossing and at the
instants of the sample between which keptone-engine finds it, over T's slope there, and the roundings of the instant;
and T just before and just after the crossing as the envelope's corners there have them. It writes
crates/keptone-engine/tests/data/crossing.txt, every number as the 16 hexadecimal digits of its binary64, so that the
file is the same every time.
"""

import itertools
import math
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

import mpmath

from binary64 import splitmix64, to_bits, uniform
from envelope_references import (
    ASYMPTOTE,
    KNEE,
    Envelope,
    attack_progress,
    double_double,
    exact,
    key_of,
    parameters_of,
    pick,
    ulps,
    whole,
)

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "crossing.txt"
SEED = 0x63726F7373696E67
SCENARIOS = 160
SAMPLES = 3000
# An end level that no T reaches.
UNREACHED = 1e9

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/crossing_references.py with mpmath; do not edit.
# Crossings of the end level, every number the binary64 bits in hexadecimal, a
# scenario's lines in the order of its time:
#   scenario rate clock law(0 dx7, 1 exponential) jump(0, 1) waits(0, 1)
#     R1 R2 R3 R4 L1 L2 L3 L4 KRS key offset end samples
#   key_on sample | key_off sample
#   ramp sample target difference glide silent(0, 1), a change of the offset
#   crossing way(0 falling, 1 rising), then its instant in samples as a
#     double-double and the bound of its error, and T just before and just
#     after it, each as ten numbers: 1, then T, its slope and its curvature in
#     time but for the offset's slope, each as a double-double and the bound of
#     its error
"""

type Line = list[str | float]
type Bounded = tuple[mpmath.mpf, mpmath.mpf]


class DoubtfulError(Exception):
    """A scenario in which keptone-engine may take T on the other side of the end level."""


@dataclass
class Ramp:
    """A change of the offset (MATH §4.7): its sample, its target, the target less the offset there, its glide in
    samples, and whether the operator falls silent at its end."""

    start: int
    target: float
    difference: float
    glide: float
    silent: bool

    def end(self) -> mpmath.mpf:
        """The instant at which it ends, which keptone-engine takes exactly."""
        return self.start + exact(self.glide)

    def slope(self) -> mpmath.mpf:
        """The slope of the offset up to there."""
        return exact(self.difference) / exact(self.glide)


@dataclass
class Offset:
    """An operator's offset: still at first, and then as its last ramp has it."""

    still: float
    ramp: Ramp | None = None

    def moving(self, at: mpmath.mpf) -> Ramp | None:
        """The ramp that moves it from an instant on, None where none does."""
        return self.ramp if self.ramp is not None and at < self.ramp.end() else None

    def silent(self, at: mpmath.mpf) -> bool:
        """Whether the operator is silent from an instant on."""
        return self.ramp is not None and self.ramp.silent and at >= self.ramp.end()

    def at(self, at: mpmath.mpf) -> Bounded:
        """The offset at an instant with the bound of keptone-engine's error, 0 where it is silent: on a ramp r within
        u(2D + 1/2)/glide for D samples since the change, 1 - r, its product with the difference and the sum within u
        each; at its end its target exactly."""
        zero = mpmath.mpf(0)
        ramp = self.ramp
        if ramp is None:
            return exact(self.still), zero
        if at >= ramp.end():
            return (zero if ramp.silent else exact(ramp.target)), zero
        u = ulps()
        since, glide, difference = at - ramp.start, exact(ramp.glide), exact(ramp.difference)
        left = 1 - since / glide
        value = exact(ramp.target) - left * difference
        error = abs(difference) * (u * (2 * since + mpmath.mpf(1) / 2) / glide + 2 * u * left) + u * abs(value)
        return value, error

    def before(self, at: mpmath.mpf) -> Bounded:
        """The offset just before an instant: at a ramp's end its target."""
        ramp = self.ramp
        return (exact(ramp.target), mpmath.mpf(0)) if ramp is not None and at == ramp.end() else self.at(at)


@dataclass
class Stop:
    """An instant between which and the next T is monotone, with the bound of the error of keptone-engine's."""

    at: mpmath.mpf
    error: mpmath.mpf
    # Whether T may turn or change its slope there, or a side of it end.
    turns: bool


class Run:
    """An envelope whose offset moves, over a stretch of its time without an event."""

    def __init__(self, scenario: dict) -> None:
        """The envelope of a scenario, resting at sample 0."""
        parameters, settings = scenario["parameters"], scenario["settings"]
        self.envelope = Envelope(parameters, settings, scenario["key"], scenario["offset"])
        self.offset = Offset(scenario["offset"])
        # What the errors of the offsets at the segments' starts add to T's.
        self.carried = mpmath.mpf(0)

    def value(self, at: mpmath.mpf, *, before: bool = False) -> Bounded | None:
        """T at an instant, or just before it, with the bound of keptone-engine's error, None where it is silent: the
        envelope's, those of the offset there and of its segments' starts (started()), and the roundings of the offset's
        move since the segment's start and of its target."""
        if self.offset.silent(at) and not (before and self.offset.ramp is not None and at == self.offset.ramp.end()):
            return None
        offset, error = self.offset.before(at) if before else self.offset.at(at)
        level, level_error = self.envelope.level(at, offset)
        rounding = ulps() * (abs(offset - self.envelope.offset) + abs(self.envelope.offset))
        return None if level is None else (level, level_error + error + self.carried + rounding)

    def started(self, error: mpmath.mpf) -> None:
        """Takes the error of the offset at the start of a segment that has just started. It moves the level at which
        the segment starts and its target as it does the offset from which the move since is counted, so that a fall's
        or a still level's T keeps none of it; an attack, whose asymptote it does not move, or that starts at the jump's
        level, keeps a share of it, all at most, but for one that starts at its target within the arithmetic's own
        roundings."""
        law = self.envelope.law
        if law.kind == "rise" and law.to[0] - law.start[0] > mpmath.mpf(10) ** -60:
            self.carried += error

    def slope(self, at: mpmath.mpf) -> mpmath.mpf:
        """T's slope just after an instant at which it is not silent."""
        _, (slope, _), _ = self.envelope.jet(at, self.offset.at(at)[0])
        ramp = self.offset.moving(at)
        return slope + (ramp.slope() if ramp is not None else 0)

    def turn(self) -> Bounded | None:
        """The progress at which T turns in an attack below its knee while a ramp lowers its offset, with the bound of
        its error, None elsewhere."""
        law, ramp = self.envelope.law, self.offset.ramp
        step = self.envelope.step[0]
        if law.kind != "rise" or ramp is None or ramp.difference >= 0 or step == 0:
            return None
        level = ASYMPTOTE + 256 * ramp.slope() / step
        if not law.start[0] < level < min(law.to[0], KNEE):
            return None
        progress = attack_progress(law.start[0], level)
        return progress, 16 * ulps() * (progress + 1) + law.start[1]

    def stops(self, after: mpmath.mpf, until: Bounded) -> list[Stop]:
        """The instants from one to another between which T is monotone, within its piece of law."""
        envelope, law = self.envelope, self.envelope.law
        zero = mpmath.mpf(0)
        found = [Stop(after, zero, turns=True), Stop(*until, turns=True)]
        ramp = self.offset.ramp
        if ramp is not None and after < ramp.end() < until[0]:
            found.append(Stop(ramp.end(), zero, turns=True))
        knee = law.knee() if law.kind == "rise" and law.to[0] > KNEE else None
        for corner, turns in ((self.turn(), True), (knee, False), (law.arrival(), True)):
            if corner is None or corner[0] <= 0:
                continue
            if envelope.end_progress is not None and corner[0] >= envelope.end_progress[0]:
                continue
            instant = envelope.instant_of(corner)
            if instant is not None and after < instant[0] < until[0]:
                found.append(Stop(*instant, turns=turns))
        return sorted(found, key=lambda stop: stop.at)

    def bound(self, at: mpmath.mpf, slope: mpmath.mpf, stops: list[Stop]) -> mpmath.mpf:
        """The bound of the error of keptone-engine's instant of a crossing at which T has a slope: the largest error of
        its T at the crossing and at the instants of the sample next to it, those of the stops within it with the
        progress that the error of their instants makes, and the roundings of Newton's residual there, over the slope;
        and 8u of a sample, the roundings of the instant found from the first of the two."""
        u = ulps()
        first = mpmath.floor(at)
        near = [Stop(max(first, stops[0].at), mpmath.mpf(0), turns=False)]
        near.append(Stop(min(first + 1, stops[-1].at), mpmath.mpf(0), turns=False))
        near += [stop for stop in stops if first < stop.at < first + 1]
        largest = self.value(at)[1]
        for stop in near:
            value = self.value(stop.at, before=True)
            if value is not None:
                fastest = max(1, (ASYMPTOTE - self.envelope.law.start[0]) / 256) if self.envelope.law.start[0] else 1
                largest = max(largest, value[1] + fastest * self.envelope.step[0] * stop.error)
        level = self.envelope.law.level(*self.envelope.progress(at))[0]
        ramp = self.offset.moving(at)
        moved = self.offset.at(at)[0] - self.envelope.offset
        rounding = u * (abs(moved) + 4 * abs(level) + (4 * abs(ramp.slope()) if ramp is not None else 0))
        return (largest + rounding) / abs(slope) + 8 * u

    def meets(self, low: mpmath.mpf, high: mpmath.mpf, level: mpmath.mpf) -> mpmath.mpf:
        """The one instant between two at which T meets a level, T monotone between them."""
        rises = self.value(high, before=True)[0] > level
        a, b = low, high
        for _ in range(60):
            middle = (a + b) / 2
            if (self.value(middle)[0] > level) == rises:
                b = middle
            else:
                a = middle
        at = (a + b) / 2
        for _ in range(8):
            at -= (self.value(at)[0] - level) / self.slope(at)
        if not (low < at < high and abs(self.value(at)[0] - level) < mpmath.mpf(10) ** -80):
            raise ValueError(f"no crossing between {low} and {high}")
        return at

    def crossings(self, after: mpmath.mpf, until: Bounded, end: float) -> list[Line]:
        """The crossings of the end level within its piece of law from one instant to another."""
        level, stops, found = exact(end), self.stops(after, until), []
        for stop in stops:
            for before in (True, False):
                value = self.value(stop.at, before=before)
                slack = self.envelope.step[0] * stop.error
                if stop.turns and value is not None and abs(value[0] - level) <= 16 * (value[1] + 16 * slack):
                    raise DoubtfulError
        for low, high in itertools.pairwise(stops):
            first, last = self.value(low.at), self.value(high.at, before=True)
            if first is None or last is None or (first[0] > level) == (last[0] > level):
                continue
            at = self.meets(low.at, high.at, level)
            slope = self.slope(at)
            bound = self.bound(at, slope, stops)
            # T's bend over the bound, an attack's at most (T* - 16)/256^2 of the step's square, moves its slope by
            # less than 10^-6 of itself; and a bound is worth its test, where the instants of waits' ends, whose errors
            # are 480 times those of their levels, leave it below 10^-7 of a sample.
            bend = bound * self.envelope.step[0] ** 2 / 15
            if bend > mpmath.mpf(10) ** -6 * abs(slope) or bound > mpmath.mpf(10) ** -7:
                raise DoubtfulError
            way = 1.0 if slope > 0 else 0.0
            found.append(["crossing", way, *double_double(at), float(bound), *self.sides(at, bound)])
        return found

    def sides(self, at: mpmath.mpf, bound: mpmath.mpf) -> list[float]:
        """T just before and just after a crossing as the envelope's corners there have it, its slope and curvature
        without the offset's slope, its value within what the instant's error and the offset's add."""
        envelope = self.envelope
        progress, error = envelope.progress(at)
        offset, offset_error = self.offset.at(at)
        ramp = self.offset.moving(at)
        numbers = []
        for before in (True, False):
            side = envelope.law.side(progress, error + envelope.step[0] * bound, before=before)
            line = envelope.timed(side, offset)
            rounding = ulps() * (abs(offset - envelope.offset) + abs(envelope.offset))
            moved = abs(ramp.slope()) * bound if ramp is not None else 0
            line[3] = float(line[3] + offset_error + self.carried + rounding + moved)
            numbers += line
        return numbers

    def up_to(self, after: mpmath.mpf, sample: int, end: float) -> list[Line]:
        """The crossings from one event to the next, its segments ending on the way."""
        lines: list[Line] = []
        while (ending := self.envelope.end()) is not None and ending[0] <= sample:
            instant, error = ending
            ramp = self.offset.ramp
            near = [mpmath.mpf(sample), after] + ([ramp.end()] if ramp is not None else [])
            if any(0 < abs(instant - other) < max(mpmath.mpf(10) ** -6, 10 * error) for other in near):
                raise DoubtfulError
            if instant > after:
                lines += self.crossings(after, (instant, error), end)
            offset, offset_error = self.offset.at(instant)
            moving = self.offset.moving(instant)
            self.envelope.next(offset)
            self.started(offset_error + (abs(moving.slope()) * error if moving is not None else 0))
            after = instant
        if after < sample:
            lines += self.crossings(after, (mpmath.mpf(sample), mpmath.mpf(0)), end)
        return lines

    def act(self, event: Line) -> Line:
        """An event at its sample, and its line: a key event, or a change that ramps the offset from where it is, or
        from a start of its own where the operator is silent, to its target."""
        name, sample, *rest = event
        at = mpmath.mpf(sample)
        offset, error = self.offset.at(at)
        if name == "ramp":
            target, glide, silent, start = rest
            origin = exact(start) if self.offset.silent(at) else offset
            difference = float(exact(target) - origin)
            self.offset = Offset(target, Ramp(int(sample), target, difference, glide, silent=silent > 0))
            return ["ramp", sample, target, difference, glide, silent]
        if name == "key_on":
            self.envelope.key_on(at, offset)
        else:
            self.envelope.key_off(at, offset)
        self.started(error)
        return [name, sample]


def play(state: Run, events: list[Line], until: int, end: float) -> Iterator[Line]:
    """The lines of a scenario's events up to a sample and of the crossings between them, as they pass: a segment that
    ends at the sample of events ends after them all, as keptone-engine ends one that an event starts there and that
    does not last."""
    last = 0
    for event in events:
        sample = int(event[1])
        if sample > last:
            yield from state.up_to(mpmath.mpf(last), sample, end)
        yield state.act(event)
        last = sample
    if until > last:
        yield from state.up_to(mpmath.mpf(last), until, end)


def run(scenario: dict, end: float) -> list[Line]:
    """A scenario's lines with an end level."""
    settings, parameters = scenario["settings"], scenario["parameters"]
    head = [settings["rate"], settings["clock"], settings["law"], settings["jump"], settings["waits"]]
    head += [*parameters["rates"], *parameters["levels"], parameters["scaling"], scenario["key"], scenario["offset"]]
    lines: list[Line] = [["scenario", *map(float, head), end, float(SAMPLES)]]
    return lines + list(play(Run(scenario), scenario["events"], SAMPLES, end))


def level_at(scenario: dict, sample: int) -> float | None:
    """T at a sample of a scenario, None where it is silent there."""
    state = Run(scenario)
    # With an end level that nothing reaches.
    list(play(state, [event for event in scenario["events"] if event[1] <= sample], sample, UNREACHED))
    value = state.value(mpmath.mpf(sample))
    return None if value is None else float(value[0])


def ramp_from(randoms: Iterator[int], sample: int, octaves: tuple[float, float]) -> Line:
    """A ramp of the offset from a sample, its glide of so many octaves of samples, one in three whole, one in four to
    silence."""
    glide = 2.0 ** uniform(randoms, *octaves)
    if next(randoms) % 3 == 0:
        glide = float(math.ceil(glide))
    silent = float(next(randoms) % 4 == 0)
    target, start = uniform(randoms, 0.0, 4500.0), uniform(randoms, 0.0, 4500.0)
    return ["ramp", float(sample), target, glide, silent, start]


def drawn(randoms: Iterator[int], *, attacks: bool) -> tuple[dict, float]:
    """A scenario whose segments move within its samples, with ramps of its offset, and an end level near a T that it
    reaches: a note or two with up to four ramps, or attacks, each with a ramp over it that bends its T."""
    settings = {
        "rate": pick(randoms, [lambda: 44100.0, lambda: 48000.0, lambda: 96000.0, lambda: 88200.0]),
        "clock": 49096.0,
        "law": int(next(randoms) % 4 == 0),
        "jump": int(next(randoms) % 4 != 0),
        "waits": int(next(randoms) % 4 != 0),
    }
    parameters = parameters_of(randoms)
    parameters["rates"] = [
        pick(
            randoms,
            [
                lambda: whole(randoms, 45, 99),
                lambda: whole(randoms, 70, 99),
                lambda: uniform(randoms, 50.0, 99.0),
                lambda: uniform(randoms, 90.0, 130.0),
            ],
        )
        for _ in range(4)
    ]
    events: list[Line] = [["key_on", 0.0]]
    if attacks:
        parameters["rates"][0] = uniform(randoms, 85.0, 145.0)
        for start in range(0, SAMPLES, 500):
            events += [["key_on", float(start)]] if start else []
            events.append(ramp_from(randoms, start + next(randoms) % 12, (1.0, 6.0)))
        near = 500 * (next(randoms) % (SAMPLES // 500)) + 1 + next(randoms) % 25
    else:
        released = 200 + next(randoms) % 2500
        events.append(["key_off", float(released)])
        if next(randoms) % 3 == 0:
            events.append(["key_on", float(min(released + 1 + next(randoms) % 600, SAMPLES - 1))])
        sample = 0
        for _ in range(1 + next(randoms) % 4):
            sample += 5 + next(randoms) % 700
            events.append(ramp_from(randoms, sample, (2.0, 10.0)))
        near = 1 + next(randoms) % (SAMPLES - 1)
    events.sort(key=lambda event: event[1])
    scenario = {
        "settings": settings,
        "parameters": parameters,
        "key": key_of(randoms),
        "offset": uniform(randoms, 2000.0, 4500.0),
        "events": events,
    }
    level = level_at(scenario, near)
    if level is None:
        raise DoubtfulError
    return scenario, level + pick(randoms, [lambda: 0.0, lambda: uniform(randoms, -200.0, 200.0)])


def turning(scenario: dict) -> mpmath.mpf:
    """T where it turns after a scenario's last event: in its attack, or where its segment ends."""
    state = Run(scenario)
    list(play(state, scenario["events"], 0, UNREACHED))
    turn = state.turn()
    instant = state.envelope.instant_of(turn) if turn is not None else state.envelope.end()
    return state.value(instant[0], before=True)[0]


def second_end(scenario: dict) -> mpmath.mpf:
    """The instant at which a scenario's segment 1 ends, which no ramp of its offset moves."""
    state = Run(scenario)
    state.act(scenario["events"][0])
    state.envelope.next(state.envelope.offset)
    return state.envelope.end()[0]


def designed() -> list[tuple[dict, float]]:
    """Scenarios that each pass through a part of the laws that random ones seldom reach, each with its end level:
    attacks that a falling offset turns, crossing an end level 0.02 or 0.001 below their peak on either side of it, and
    falls that end under a rising offset, crossing one 0.3 above their lowest, each two crossings within a sample or
    two; a hold whose T ramps alone move, down and up, turned back half-way, to silence and from it; and attacks that
    pass their knee and arrive within one sample under a ramp, one ending within that sample, and one so steep that T
    would turn past the knee were the attack's law below it to go on; and a ramp that ends just before a segment does,
    whose next crosses the end level within that sample, or that silences the operator there."""
    dx7 = {"rate": 48000.0, "clock": 49096.0, "law": 0, "jump": 1, "waits": 1}

    def scenario(rates: list[float], levels: list[float], offset: float, *ramps: Line) -> dict:
        parameters = {"rates": rates, "levels": levels, "scaling": 0.0}
        events = [["key_on", 0.0], *(["ramp", *ramp] for ramp in ramps)]
        return {"settings": dx7, "parameters": parameters, "key": 60.0, "offset": offset, "events": events}

    fast, full, short = [99.0, 60.0, 60.0, 90.0], [99.0, 99.0, 99.0, 0.0], [150.0, 60.0, 60.0, 90.0]
    peaks = [scenario(fast, full, 4064.0, [1.0, 564.0, glide, 0.0, 0.0]) for glide in (50.0, 51.3, 53.7, 55.1)]
    falling = ([99.0] * 4, [99.0, 60.0, 60.0, 0.0], 4064.0)
    troughs = [scenario(*falling, [100.0, 4164.0, glide, 0.0, 0.0]) for glide in (50.5, 60.0, 71.3)]
    margins = (mpmath.mpf(1) / 50, mpmath.mpf(1) / 1000) * 2
    made = [(peak, float(turning(peak) - margin)) for peak, margin in zip(peaks, margins, strict=True)]
    made += [(trough, float(turning(trough) + mpmath.mpf(3) / 10)) for trough in troughs]
    still = scenario(
        fast,
        full,
        4064.0,
        [400.0, 3000.0, 300.37, 0.0, 0.0],
        [900.0, 4000.0, 250.0, 0.0, 0.0],
        [1200.0, 2500.0, 400.9, 0.0, 0.0],
        [1400.0, 4300.0, 77.7, 0.0, 0.0],
        [2000.0, 1000.0, 200.2, 1.0, 0.0],
        [2500.0, 4000.0, 100.1, 0.0, 2600.0],
    )
    made.append((still, 3500.0))
    made.append((scenario(short, full, 4500.0, [0.0, 4480.0, 10.3, 0.0, 0.0]), 3000.0))
    made.append((scenario(short, full, 4500.0, [0.0, 4400.0, 0.7, 0.0, 0.0]), 4175.0))
    made.append((scenario(short, full, 4500.0, [0.0, 2406.0, 1.0, 0.0, 0.0]), 3840.0))
    # Segment 2 rises from below the jump's level across the end level within the sample in which segment 1 ends.
    late = ([99.0, 90.0, 150.0, 90.0], [99.0, 20.0, 99.0, 0.0], 4064.0)
    glide = float(second_end(scenario(*late)) - 40 - mpmath.mpf(1) / 64)
    made += [(scenario(*late, [40.0, 3700.0, glide, silent, 0.0]), 3000.0) for silent in (0.0, 1.0)]
    return made


def scenarios(randoms: Iterator[int]) -> Iterator[Line]:
    """The scenarios' lines, the designed ones first, each random one drawn again until none of its crossings is
    doubtful and one at least is there."""
    for scenario, end in designed():
        yield from run(scenario, end)
    made = 0
    while made < SCENARIOS:
        try:
            lines = run(*drawn(randoms, attacks=made % 2 == 1))
        except DoubtfulError:
            continue
        if any(line[0] == "crossing" for line in lines):
            yield from lines
            made += 1


def main() -> None:
    """Writes the file."""
    mpmath.mp.prec = 400
    out = [HEADER.rstrip("\n")]
    crossings: list[list[int]] = []
    for name, *numbers in scenarios(splitmix64(SEED)):
        out.append(" ".join([str(name), *(f"{to_bits(x):016x}" for x in numbers)]))
        if name == "scenario":
            crossings.append([])
        elif name == "crossing":
            crossings[-1].append(math.floor(numbers[1]))
    # The two crossings of the attacks that turn and of the falls that end under a ramp, in one sample in some of each.
    for kind in (crossings[:4], crossings[4:7]):
        if not any(len(samples) != len(set(samples)) for samples in kind):
            raise ValueError("no two crossings in one sample")
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

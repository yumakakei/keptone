#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the operator envelope for keptone-engine's tests.

    python3 scripts/envelope_references.py

Runs the envelope of docs/MATH.md §4 as keptone-engine runs it, in exact
arithmetic, with fractions and with mpmath at 400 bits, at binary64 inputs: an
operator's segments toward L1 to L4, timed by the DX7's levels, max(T, 16),
while the level itself goes on below the floor (§4.6); the attack, with its
jump, and the decay (§4.2, §4.3); the waits of segments that move by less than
a step (§4.4); key-ons, key-offs and the holds after segments 2 and 3 (§4.5);
and changes of the rates, the levels, the rate scaling, the key of the rates
and the offset during a segment, the waits keeping what they have counted
(§4.7). Each scenario draws an operator's parameters, the settings, a key, an
offset and an engine rate, and events at whole samples, from SplitMix64 with a
fixed seed, on the scales, between their steps and beyond them. It records
the instants at which segments end and the corners of the level within its
pieces of law, where a fall or an attack reaches its target and where an
attack passes its knee, with T on either side of each (§10.10), and the levels
at whole samples between them, none nearer an end or a corner than 10^-6 of a
sample or ten times the bound of its error; it draws a scenario again where an
end or a corner lies that near an event, or where a corner lies within the
errors of where keptone-engine decides otherwise, so that it may find it or
not.

Beside each value it gives a bound on keptone-engine's error, first order in
u = 2^-53: it follows the errors that keptone-engine's functions document, of
a target, a rate, a speed, the progress, each law, the jump, the wait, a
segment's end and its instant, through every piece of law of the scenario, as
keptone-engine computes each from the one before. A level is given as T at its
segment's offset, with the bound of the error of the envelope's own part of
it, T less that offset, which is what keptone-engine keeps; T at an offset is
that part and the offset, rounded once (total()). It writes
crates/keptone-engine/tests/data/envelope.txt, every number as the 16
hexadecimal digits of its binary64, so that the file is the same every time.
"""

import itertools
import math
from collections.abc import Callable, Iterator
from fractions import Fraction
from pathlib import Path

import mpmath

from binary64 import splitmix64, to_bits, uniform
from eg_references import ASYMPTOTE, KNEE, below_knee, rate_law, to_knee
from level_references import envelope as level_envelope

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "envelope.txt"
SEED = 0x7365676D656E7473
SCENARIOS = 120

FLOOR = 16
JUMP = 1716
WAIT = 480

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/envelope_references.py with mpmath; do not edit.
# Scenarios of the operator envelope, every number the binary64 bits in
# hexadecimal, a scenario's lines in the order of its time:
#   scenario rate clock law(0 dx7, 1 exponential) jump(0, 1) waits(0, 1)
#     R1 R2 R3 R4 L1 L2 L3 L4 KRS key offset
#   key_on sample | key_off sample | offset sample offset
#   change sample R1 R2 R3 R4 L1 L2 L3 L4 KRS key
#   end segment, then the instant in samples as a double-double and the bound
#     of its error, and T just before and just after it
#   corner, then the instant of a corner of the level within its piece of law
#     in samples as a double-double and the bound of its error, and T just
#     before and just after it
#   level sample, then T as a double-double and the bound of its error, and
#     its slope and its curvature in time on the side after the sample, each
#     as a double-double and the bound of its error
#   silent sample
# T on a side of an end or a corner is ten numbers: 1, then T, its slope and
#   its curvature in time, each as a double-double and the bound of its error;
#   or 0 and nine zeros where it is silent.
"""

type Line = list[str | float]
type Level = tuple[mpmath.mpf | None, mpmath.mpf]


def exact(value: float | Fraction) -> mpmath.mpf:
    """A binary64 or a rational as an mpf, exactly where its bits fit."""
    value = Fraction(value)
    return mpmath.mpf(value.numerator) / value.denominator


def double_double(value: mpmath.mpf) -> list[float]:
    """value as hi + lo, hi the nearest binary64 and lo the nearest to the rest."""
    hi = float(value)
    return [hi, float(value - mpmath.mpf(hi))]


def ulps() -> mpmath.mpf:
    """u = 2^-53."""
    return mpmath.mpf(2) ** -53


def total(level: Level, moved: mpmath.mpf) -> Level:
    """T where the offset has moved since a level's segment began, with the bound of its error: the
    level's own part and the offset, rounded once."""
    value, error = level
    return (None, mpmath.mpf(0)) if value is None else (value + moved, error + ulps() * abs(value + moved))


def target(level: float, offset: mpmath.mpf) -> Level:
    """T(L) = E(L) + O - 4256 with the bound of the error of its own part E(L) - 4256, (None, 0) for L at
    or below 0: E(L) within u of itself, and 415u|log2 L| more below 1, and the difference within u."""
    part = level_envelope(level)
    if part is None:
        return None, mpmath.mpf(0)
    part = exact(part) if isinstance(part, Fraction) else part
    u = ulps()
    error = u * abs(part) + (415 * u * abs(mpmath.log(exact(level), 2)) if level < 1 else 0)
    return part + offset - 4256, error + u * abs(part - 4256)


def speed(rate: Fraction, clock: float, law: int) -> mpmath.mpf:
    """rho(q) of MATH §4.1 at an exact rate."""
    base = exact(clock) / 4096
    if law == 0:
        quarter = math.floor(rate / 4)
        return base * mpmath.mpf(2) ** quarter * exact(1 + (rate - 4 * quarter) / 4)
    return base * mpmath.power(2, exact(rate) / 4)


def attack(start: mpmath.mpf, progress: mpmath.mpf) -> mpmath.mpf:
    """The level of an attack from a start after a progress (MATH §4.3)."""
    if start >= KNEE:
        return start + progress
    knee = to_knee(start)
    if progress >= knee:
        return KNEE + (progress - knee)
    return below_knee(start, progress)


def attack_progress(start: mpmath.mpf, target_level: mpmath.mpf) -> mpmath.mpf:
    """The progress at which an attack from a start reaches a target."""
    if target_level <= start:
        return mpmath.mpf(0)
    if start >= KNEE:
        return target_level - start
    if target_level <= KNEE:
        return 256 * mpmath.log((ASYMPTOTE - start) / (ASYMPTOTE - target_level))
    return to_knee(start) + (target_level - KNEE)


def jump(start: Level, to: Level, offset: mpmath.mpf) -> Level:
    """The level from which a rising segment starts at an offset, with its error, that of the level it
    is, the jump's less the offset within u."""
    if start[0] < JUMP and start[0] < to[0]:
        return (mpmath.mpf(JUMP), ulps() * abs(JUMP - offset)) if to[0] > JUMP else to
    return start


def shown(level: Level, offset: mpmath.mpf) -> Level:
    """A level as the DX7 takes it at an offset, no lower than its floor, with its error, the floor
    less the offset within u."""
    if level[0] is None or level[0] < FLOOR:
        return mpmath.mpf(FLOOR), ulps() * abs(FLOOR - offset) + (mpmath.mpf(0) if level[0] is None else level[1])
    return level


class Law:
    """A piece's law, its level a function of its progress: still, a fall or a rise."""

    def __init__(self, kind: str, start: Level, to: Level, offset: mpmath.mpf) -> None:
        """The law of its kind from a level to a target, with their errors, at its segment's offset."""
        self.kind, self.start, self.to, self.offset = kind, start, to, offset

    def level(self, progress: mpmath.mpf, error: mpmath.mpf) -> Level:
        """The level after a progress, with the bound of the error that keptone-engine's own part
        makes from the progress's error: a fall within u of that part beside its start's and the
        progress's errors, an attack within u of it, 5.24u of what it has climbed and 4.62uPhi
        beside its start's, the progress's times its slope at its start and the rounding of T at its
        start, by which it climbs, each stopping at its target, within the larger error there."""
        u = ulps()
        if self.kind == "still":
            return self.start
        value, start_error = self.start
        if self.kind == "fall":
            fallen = value - progress
            moved = (fallen, start_error + error + u * abs(fallen - self.offset))
            if self.to[0] is not None and fallen <= self.to[0]:
                return self.to[0], max(moved[1], self.to[1])
            return moved
        risen = attack(value, progress)
        slope = max(1, (ASYMPTOTE - value) / 256)
        climbed = 5.24 * u * abs(risen - value) + 4.62 * u * progress + u * abs(value)
        moved_error = start_error + slope * error + u * abs(risen - self.offset) + climbed
        if risen >= self.to[0]:
            return self.to[0], max(moved_error, self.to[1])
        return risen, moved_error

    def jet(self, progress: mpmath.mpf, error: mpmath.mpf) -> tuple[Level, Level, Level]:
        """The level after a progress, as level() gives it, with its slope and its curvature in the
        progress on the side after it and the bounds of keptone-engine's errors (MATH §10.10): a
        fall's -1 and 0 above its target and 0 and 0 at it; an attack's (T* - T)/256 and
        -(T* - T)/256^2 below the knee, the difference within u and the quotients exact, 1 and 0
        from the knee on, and 0 and 0 at its target; a still level's 0 and 0. Where the level
        lies within its error of the target or of the knee, where the slope or the curvature
        changes, the bound takes either side. The slope takes T at the segment's offset, rounded once."""
        u = ulps()
        zero = (mpmath.mpf(0), mpmath.mpf(0))
        level = self.level(progress, error)
        if self.kind == "still" or level[0] is None:
            return level, zero, zero
        spread = level[1]
        if self.kind == "fall":
            fallen = self.start[0] - progress
            at_target = self.to[0] is not None and fallen <= self.to[0]
            slope = mpmath.mpf(0) if at_target else mpmath.mpf(-1)
            near = self.to[0] is not None and abs(fallen - self.to[0]) <= spread
            return level, (slope, mpmath.mpf(1) if near else mpmath.mpf(0)), zero
        risen = attack(self.start[0], progress)
        below = (ASYMPTOTE - risen) / 256
        below_error = (spread + u * abs(risen)) / 256 + u * abs(below)
        if risen >= self.to[0]:
            slope, curvature = zero, zero
        elif risen >= KNEE:
            slope, curvature = (mpmath.mpf(1), mpmath.mpf(0)), zero
        else:
            slope, curvature = (below, below_error), (-below / 256, below_error / 256)
        if abs(risen - self.to[0]) <= spread:
            slope = (slope[0], slope[1] + abs(below) + below_error + 1)
            curvature = (curvature[0], curvature[1] + (abs(below) + below_error) / 256)
        if abs(risen - KNEE) <= spread:
            curvature = (curvature[0], curvature[1] + (abs(below) + below_error) / 256)
        return level, slope, curvature

    def arrival(self) -> tuple[mpmath.mpf, mpmath.mpf] | None:
        """The progress at which the law reaches its target, with the bound of keptone-engine's
        error, None where it holds still or falls on toward -inf: a fall's T0 - Tt within u of
        itself beside its levels' errors, an attack's within 6.62u of itself, the knee's 4.62u
        beyond the knee, and its levels' errors and the roundings of T at the two, its slopes in
        them at most 1."""
        u = ulps()
        if self.kind == "still" or self.to[0] is None:
            return None
        value, error = self.start
        if self.kind == "fall":
            arrival = value - self.to[0]
            return arrival, error + self.to[1] + u * abs(arrival)
        arrival = attack_progress(value, self.to[0])
        beyond = u * abs(self.to[0] - KNEE) + 4.62 * u * to_knee(value) if self.to[0] > KNEE else 0
        roundings = u * (abs(value) + abs(self.to[0]))
        return arrival, 6.62 * u * arrival + beyond + error + self.to[1] + roundings

    def knee(self) -> tuple[mpmath.mpf, mpmath.mpf] | None:
        """The progress at which an attack from below its knee passes it, with the bound of
        keptone-engine's error, 4.62u of itself and its start's error, T there rounded, its slope in it at most 1;
        None for a fall, a still level and an attack from the knee or above."""
        if self.kind != "rise" or self.start[0] >= KNEE:
            return None
        knee = to_knee(self.start[0])
        return knee, 4.62 * ulps() * knee + self.start[1] + ulps() * abs(self.start[0])

    def side(self, progress: mpmath.mpf, error: mpmath.mpf, *, before: bool) -> tuple[Level, Level, Level]:
        """The level at a progress, as level() gives it, with its slope and its curvature in the
        progress on a side of it and the bounds of keptone-engine's errors (MATH §10.10), the
        progress that of one of the law's corners or of a segment's end: just before its arrival the
        law that leads there and just after it 0 and 0, and an attack's law below its knee up to
        it and 1 and 0 from it, each decided as keptone-engine decides it, by the progress against
        the law's own; where the two lie within their errors of each other and are not the same,
        the bound takes either side."""
        u = ulps()
        zero = (mpmath.mpf(0), mpmath.mpf(0))
        level = self.level(progress, error)
        if self.kind == "still" or level[0] is None:
            return level, zero, zero

        def reached(corner: tuple[mpmath.mpf, mpmath.mpf] | None) -> tuple[bool, bool]:
            if corner is None:
                return False, False
            hit = progress > corner[0] if before else progress >= corner[0]
            return hit, progress != corner[0] and abs(progress - corner[0]) <= error + corner[1]

        arrived, near_arrival = reached(self.arrival())
        if self.kind == "fall":
            slope = (mpmath.mpf(0) if arrived else mpmath.mpf(-1), mpmath.mpf(1) if near_arrival else mpmath.mpf(0))
            return level, slope, zero
        below = (ASYMPTOTE - level[0]) / 256
        below_error = (level[1] + u * abs(level[0])) / 256 + u * abs(below)
        past_knee, near_knee = reached(self.knee())
        if arrived:
            slope, curvature = zero, zero
        elif self.start[0] < KNEE and not past_knee:
            slope, curvature = (below, below_error), (-below / 256, below_error / 256)
        else:
            slope, curvature = (mpmath.mpf(1), mpmath.mpf(0)), zero
        if near_arrival:
            slope = (slope[0], slope[1] + abs(below) + below_error + 1)
            curvature = (curvature[0], curvature[1] + (abs(below) + below_error) / 256)
        if near_knee:
            curvature = (curvature[0], curvature[1] + (abs(below) + below_error) / 256)
        return level, slope, curvature


def own_law(start: Level, to: Level, offset: mpmath.mpf, *, jumps: bool) -> Law:
    """The law of a segment that the DX7 does not see rise: its own level's, toward its own target."""
    none = (None, mpmath.mpf(0))
    if start[0] is None:
        return Law("still", to if jumps and to[0] is not None else none, none, offset)
    if to[0] is None or to[0] < start[0]:
        return Law("fall", start, to, offset)
    if to[0] > start[0]:
        return Law("rise", jump(start, to, offset) if jumps else start, to, offset)
    return Law("still", start, none, offset)


class Envelope:
    """keptone-engine's envelope (MATH §4), in exact arithmetic, with the bounds of the errors
    of keptone-engine's: its stage, its piece of law from an instant at a step a sample, the
    progress at which its segment ends, its segment's offset and what its wait has counted."""

    def __init__(self, parameters: dict, settings: dict, key: float, offset: float) -> None:
        """An envelope resting at L4 at an offset, from sample 0."""
        self.parameters, self.settings, self.key = parameters, settings, key
        self.offset = exact(offset)
        self.stage = 3
        self.resting = True
        self.held = False
        to = target(parameters["levels"][3], self.offset)
        self.law = Law("still", to, (None, mpmath.mpf(0)), self.offset)
        self.start = (mpmath.mpf(0), mpmath.mpf(0))
        self.step = (mpmath.mpf(0), mpmath.mpf(0))
        self.end_progress = None
        self.counted = (mpmath.mpf(0), mpmath.mpf(0))

    def progress(self, at: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
        """The progress at an instant, with its error: the step's relative error and 2u more
        of the samples and the product, u/2 of a step, and a step for each sample of the
        start's error."""
        u = ulps()
        samples = max(at - self.start[0], 0)
        step, step_error = self.step
        value = step * samples
        return value, value * (step_error + 2 * u) + step * (u / 2 + self.start[1])

    def level(self, at: mpmath.mpf, offset: mpmath.mpf) -> Level:
        """T at an instant at an offset, with its error."""
        return total(self.law.level(*self.progress(at)), offset - self.offset)

    def jet(self, at: mpmath.mpf, offset: mpmath.mpf) -> tuple[Level, Level, Level]:
        """T at an instant at an offset, as level() gives it, with its slope and its curvature in
        time on the side after the instant and their errors (MATH §10.10)."""
        return self.in_time(self.law.jet(*self.progress(at)), offset)

    def timed(self, side: tuple[Level, Level, Level], offset: mpmath.mpf) -> list[float]:
        """A side of a corner, the law's level, slope and curvature in the progress there, as a
        line's ten numbers: 1, then T at an offset and its slope and curvature in time, each as a
        double-double and the bound of its error, as in_time() gives them; 0 and nine zeros where
        it is silent."""
        level, slope, curvature = self.in_time(side, offset)
        if level[0] is None:
            return [0.0] * 10
        return [
            1.0,
            *double_double(level[0]),
            float(level[1]),
            *double_double(slope[0]),
            float(slope[1]),
            *double_double(curvature[0]),
            float(curvature[1]),
        ]

    def in_time(self, jet: tuple[Level, Level, Level], offset: mpmath.mpf) -> tuple[Level, Level, Level]:
        """A level of the law with its slope and its curvature in the progress, as T at an offset
        with its slope and its curvature in time and their errors: the law's times the step and
        the step's square, the step within its relative error, its square and each product within
        u more."""
        u = ulps()
        level, slope, curvature = jet
        zero = (mpmath.mpf(0), mpmath.mpf(0))
        if level[0] is None:
            return level, zero, zero
        level = total(level, offset - self.offset)
        step, step_error = self.step
        in_time = slope[0] * step
        slope_error = slope[1] * step + abs(in_time) * (step_error + u)
        squared = curvature[0] * step * step
        curvature_error = curvature[1] * step * step + abs(squared) * (2 * step_error + 2 * u)
        return level, (in_time, slope_error), (squared, curvature_error)

    def end(self) -> tuple[mpmath.mpf, mpmath.mpf] | None:
        """The instant at which the segment ends, with its error, or None."""
        if self.end_progress is None:
            return None
        return self.instant_of(self.end_progress)

    def inside(self, after: mpmath.mpf, until: mpmath.mpf, offset: mpmath.mpf) -> tuple[list[tuple], bool]:
        """The corners of the piece's law at instants after one and up to another, as
        keptone-engine finds them (MATH §10.10): where an attack from below its knee passes it
        before it reaches its target, and where a fall or an attack reaches its target, each at a
        progress above 0 and below the segment's end's; each with its instant and its error and T
        on either side, and whether one of them lies within the errors of where keptone-engine
        decides otherwise, the segment's end's progress, the other corner or the instant after
        which they are taken, so that it may find it or not."""
        law = self.law
        arrival = law.arrival()
        knee = law.knee() if law.kind == "rise" and law.to[0] > KNEE else None
        doubtful = knee is not None and arrival is not None and arrival[0] - knee[0] <= arrival[1] + knee[1]
        found = []
        for corner in (knee, arrival):
            if corner is None or corner[0] <= 0:
                continue
            if self.end_progress is not None:
                end = self.end_progress
                doubtful |= corner[0] != end[0] and abs(corner[0] - end[0]) <= corner[1] + end[1]
                if corner[0] >= end[0]:
                    continue
            instant = self.instant_of(corner)
            if instant is None or not after < instant[0] <= until:
                continue
            doubtful |= instant[0] - after <= instant[1]
            sides = [self.timed(law.side(*corner, before=before), offset) for before in (True, False)]
            found.append((instant, sides))
        return found, doubtful

    def instant_of(self, progress: tuple[mpmath.mpf, mpmath.mpf]) -> tuple[mpmath.mpf, mpmath.mpf] | None:
        """The instant at which the piece's progress reaches a progress, with its error, as
        keptone-engine finds it: the progress over the step from the piece's start, or None."""
        progress, progress_error = progress
        if progress <= 0:
            return self.start
        step, step_error = self.step
        if step == 0:
            return None
        instant = self.start[0] + progress / step
        error = self.start[1] + (progress_error + progress * (step_error + 2 * ulps())) / step
        return instant, error + ulps() * (instant - mpmath.floor(self.start[0]) + 1)

    def next(self, offset: mpmath.mpf) -> None:
        """Ends the segment at its end and starts what follows."""
        end = self.end()
        if end is None:
            return
        if self.stage < 2:
            self.begin(self.stage + 1, end, self.end_progress, offset)
        elif self.stage == 2:
            self.held, self.end_progress = True, None
        else:
            self.resting, self.end_progress = True, None

    def key_on(self, at: mpmath.mpf, offset: mpmath.mpf) -> None:
        """A key-on: segment 0 from the level there."""
        self.begin(0, (at, mpmath.mpf(0)), self.progress(at), offset)

    def key_off(self, at: mpmath.mpf, offset: mpmath.mpf) -> None:
        """A key-off: segment 3 from the level there, but where segment 3 has begun."""
        if self.stage == 3:
            return
        self.begin(3, (at, mpmath.mpf(0)), self.progress(at), offset)

    def change(self, at: mpmath.mpf, parameters: dict, key: float) -> None:
        """A change of the parameters or the key: the law re-anchored, the wait keeping its count."""
        progress = self.progress(at)
        level = self.law.level(*progress)
        if not (self.held or self.resting):
            self.counted = (self.counted[0] + progress[0], self.counted[1] + progress[1] + ulps() * self.counted[0])
        self.parameters, self.key = parameters, key
        self.anchor((at, mpmath.mpf(0)), level)

    def begin(
        self,
        segment: int,
        at: tuple[mpmath.mpf, mpmath.mpf],
        progress: tuple[mpmath.mpf, mpmath.mpf],
        offset: mpmath.mpf,
    ) -> None:
        """Starts a segment at an instant from the level at a progress, at an offset: from the own part of it."""
        value, error = self.law.level(*progress)
        start = (None if value is None else value + (offset - self.offset), error)
        self.stage, self.held, self.resting = segment, False, False
        self.offset = offset
        self.counted = (mpmath.mpf(0), mpmath.mpf(0))
        self.anchor(at, start)

    def anchor(self, at: tuple[mpmath.mpf, mpmath.mpf], start: Level) -> None:
        """Anchors the law at an instant from a level, and the segment's end."""
        u = ulps()
        index = 2 if self.held else self.stage
        to = target(self.parameters["levels"][index], self.offset)
        rate = self.parameters["rates"][index]
        scaling = self.parameters["scaling"]
        q, largest, slack = rate_law(rate, scaling, self.key)
        on_scales = 0 <= rate <= 99 and 0 <= scaling <= 7
        rate_error = (12 if on_scales else 41) * u * largest + exact(slack)
        rho = speed(q, self.settings["clock"], self.settings["law"])
        speed_error = (mpmath.mpf("2.86") if self.settings["law"] else mpmath.mpf("2.5")) * u + rate_error / 4
        self.step = (rho / exact(self.settings["rate"]), speed_error + u)
        shown_start, shown_to = shown(start, self.offset), shown(to, self.offset)
        if shown_to[0] > shown_start[0]:
            self.law = own_law(shown_start, shown_to, self.offset, jumps=bool(self.settings["jump"]))
            moved = self.law.arrival()
        else:
            moved_value = shown_start[0] - shown_to[0]
            moved = (moved_value, shown_start[1] + shown_to[1] + u * moved_value)
            self.law = own_law(start, to, self.offset, jumps=bool(self.settings["jump"]))
        distance = abs(shown_to[0] - shown_start[0])
        if self.settings["waits"] and distance < 1:
            waited_value = WAIT * (1 - distance) / (20 if index == 0 else 1)
            distance_error = shown_start[1] + shown_to[1] + u * distance
            waited = (waited_value, WAIT * distance_error + 3 * u * waited_value)
        else:
            waited = (mpmath.mpf(0), mpmath.mpf(0))
        self.start = at
        if self.held or self.resting:
            self.end_progress = None
            return
        rest = waited[0] - self.counted[0]
        rest_error = waited[1] + self.counted[1] + u * abs(rest)
        self.end_progress = (max(moved[0], rest), max(moved[1], rest_error))


def logarithmic(randoms: Iterator[int], octaves: int) -> int:
    """A whole count of samples from 1 up to 2^octaves, of each octave as likely, uniform within it."""
    octave = next(randoms) % octaves
    return int(2**octave * (1 + uniform(randoms, 0.0, 1.0)))


def pick(randoms: Iterator[int], choices: list[Callable[[], float]]) -> float:
    """One of the ways of drawing an input, each as likely."""
    return choices[next(randoms) % len(choices)]()


def whole(randoms: Iterator[int], low: int, high: int) -> float:
    """A whole input of [low, high]."""
    return float(low + next(randoms) % (high - low + 1))


def parameters_of(randoms: Iterator[int]) -> dict:
    """An operator's envelope parameters: whole, between the steps, and beyond the scales."""
    rates = [
        pick(
            randoms,
            [
                lambda: whole(randoms, 0, 99),
                lambda: whole(randoms, 0, 99),
                lambda: uniform(randoms, 0.0, 99.0),
                lambda: uniform(randoms, -10.0, 120.0),
            ],
        )
        for _ in range(4)
    ]
    levels = [
        pick(
            randoms,
            [
                lambda: whole(randoms, 0, 99),
                lambda: whole(randoms, 0, 99),
                lambda: uniform(randoms, 0.0, 99.0),
                lambda: uniform(randoms, 0.0, 1.0),
                lambda: uniform(randoms, -5.0, 110.0),
            ],
        )
        for _ in range(4)
    ]
    scaling = pick(
        randoms, [lambda: whole(randoms, 0, 7), lambda: whole(randoms, 0, 7), lambda: uniform(randoms, 0.0, 9.0)]
    )
    return {"rates": rates, "levels": levels, "scaling": scaling}


def key_of(randoms: Iterator[int]) -> float:
    """A key of the rates: whole, or between keys and beyond the keyboard."""
    return pick(
        randoms,
        [lambda: whole(randoms, 0, 127), lambda: whole(randoms, 0, 127), lambda: uniform(randoms, -10.0, 140.0)],
    )


def offset_of(randoms: Iterator[int]) -> float:
    """An offset: a whole one of the DX7's, a multiple of 16, or any between and beyond them."""
    return pick(randoms, [lambda: 16.0 * whole(randoms, 0, 265), lambda: uniform(randoms, -1500.0, 4500.0)])


def drawn(randoms: Iterator[int]) -> tuple[list[float], dict, dict, list[Line]]:
    """A scenario's head, parameters and settings, and its events in their order."""
    settings = {
        "rate": pick(
            randoms,
            [lambda: 44100.0, lambda: 48000.0, lambda: 96000.0, lambda: 192000.0, lambda: 8000.0, lambda: 88200.0],
        ),
        "clock": pick(randoms, [lambda: 49096.0, lambda: 49096.0, lambda: 44100.0]),
        "law": int(next(randoms) % 4 == 0),
        "jump": int(next(randoms) % 4 != 0),
        "waits": int(next(randoms) % 4 != 0),
    }
    parameters = parameters_of(randoms)
    key, offset = key_of(randoms), offset_of(randoms)
    events: list[Line] = [["key_on", 0.0]]
    released = logarithmic(randoms, 21)
    events.append(["key_off", float(released)])
    if next(randoms) % 3 == 0:
        events.append(["key_on", float(released + logarithmic(randoms, 20))])
    if next(randoms) % 2 == 0:
        changed = parameters_of(randoms)
        merged = {name: changed[name] if next(randoms) % 2 else parameters[name] for name in parameters}
        events.append(
            [
                "change",
                float(logarithmic(randoms, 21)),
                *merged["rates"],
                *merged["levels"],
                merged["scaling"],
                key_of(randoms),
            ]
        )
    if next(randoms) % 3 == 0:
        events.append(["offset", float(logarithmic(randoms, 21)), offset_of(randoms)])
    events.sort(key=lambda event: event[1])
    head = [
        settings["rate"],
        settings["clock"],
        float(settings["law"]),
        float(settings["jump"]),
        float(settings["waits"]),
    ]
    head += [*parameters["rates"], *parameters["levels"], parameters["scaling"], key, offset]
    return head, parameters, settings, events


def run(
    scenario: tuple[list[float], dict, dict, list[Line]], evaluations: list[int]
) -> tuple[list[Line], list[tuple], list[tuple], bool]:
    """A scenario's lines, its ends as (instant, error, instantaneous) and its corners inside the
    pieces of law as (instant, error), and whether one of these lies where keptone-engine may
    find it or not; its levels taken at the evaluations' samples after the ends and the events
    there, the corners found at each end, event and level, those up to it."""
    head, parameters, settings, events = scenario
    key, offset = head[-2], exact(head[-1])
    envelope = Envelope(parameters, settings, key, head[-1])
    lines: list[Line] = [["scenario", *head]]
    ends: list[tuple] = []
    corners: list[tuple] = []
    doubtful = False
    checked = mpmath.mpf(0)
    points = sorted({int(event[1]) for event in events} | set(evaluations))

    def corners_up_to(until: mpmath.mpf) -> None:
        nonlocal checked, doubtful
        found, doubt = envelope.inside(checked, until, offset)
        doubtful |= doubt
        for (instant, error), (before, after) in found:
            lines.append(["corner", *double_double(instant), float(error), *before, *after])
            corners.append((instant, error))
        checked = until

    def end_up_to(sample: int) -> None:
        while (end := envelope.end()) is not None and end[0] <= sample:
            corners_up_to(end[0])
            progress, stage = envelope.end_progress, envelope.stage
            before = envelope.timed(envelope.law.side(*progress, before=True), offset)
            ends.append((end[0], end[1], progress[0] <= 0))
            envelope.next(offset)
            after_progress = (mpmath.mpf(0), mpmath.mpf(0)) if stage < 2 else progress
            after = envelope.timed(envelope.law.side(*after_progress, before=False), offset)
            lines.append(["end", float(stage), *double_double(end[0]), float(end[1]), *before, *after])
        corners_up_to(mpmath.mpf(sample))

    for sample in points:
        end_up_to(sample)
        for event in (event for event in events if int(event[1]) == sample):
            lines.append(event)
            at = mpmath.mpf(sample)
            if event[0] == "key_on":
                envelope.key_on(at, offset)
            elif event[0] == "key_off":
                envelope.key_off(at, offset)
            elif event[0] == "offset":
                offset = exact(event[2])
            else:
                changed = {"rates": event[2:6], "levels": event[6:10], "scaling": event[10]}
                envelope.change(at, changed, event[11])
        end_up_to(sample)
        if sample in evaluations:
            (value, error), slope, curvature = envelope.jet(mpmath.mpf(sample), offset)
            lines.append(
                ["silent", float(sample)]
                if value is None
                else [
                    "level",
                    float(sample),
                    *double_double(value),
                    float(error),
                    *double_double(slope[0]),
                    float(slope[1]),
                    *double_double(curvature[0]),
                    float(curvature[1]),
                ]
            )
    return lines, ends, corners, doubtful


def designed() -> list[tuple[list[float], dict, dict, list[Line]]]:
    """Scenarios that each pass through a part of the laws that random ones seldom reach: silence,
    segments that do not move and their waits, moves of less than a step, a change during a wait,
    a key-off during one, a retrigger in the release, a change of the offset, levels between 0 and
    1, a rise below the floor, attacks that pass their knee, falls below the floor that reach
    their targets in the hold and the rest, and each setting's other choice."""
    made = []

    def add(settings: tuple, rates: list, levels: list, rest: tuple, events: list[Line]) -> None:
        rate, clock, law, jumps, waits = settings
        scaling, key, offset = rest
        head = [rate, clock, float(law), float(jumps), float(waits), *rates, *levels, scaling, key, offset]
        parameters = {"rates": rates, "levels": levels, "scaling": scaling}
        named = {"rate": rate, "clock": clock, "law": law, "jump": jumps, "waits": waits}
        made.append((head, parameters, named, events))

    dx7 = (48000.0, 49096.0, 0, 1, 1)
    full = (0.0, 60.0, 4064.0)
    still = [99.0, 40.0, 40.0, 60.0]
    add(dx7, [50.0] * 4, [0.0] * 4, full, [["key_on", 0.0], ["key_off", 3000.0]])
    add(dx7, still, [99.0, 99.0, 99.0, 0.0], full, [["key_on", 0.0], ["key_off", 120000.0]])
    add(dx7, still, [98.0, 97.99, 97.98, 0.0], full, [["key_on", 0.0], ["key_off", 90000.0]])
    add(
        dx7,
        still,
        [99.0, 99.0, 99.0, 0.0],
        full,
        [
            ["key_on", 0.0],
            ["change", 9000.0, 99.0, 70.0, 20.0, 60.0, 99.0, 99.0, 99.0, 0.0, 0.0, 60.0],
            ["key_off", 200000.0],
        ],
    )
    add(dx7, still, [99.0, 99.0, 99.0, 0.0], full, [["key_on", 0.0], ["key_off", 7000.0], ["key_off", 8000.0]])
    add(dx7, still, [99.0] * 4, full, [["key_on", 0.0], ["key_off", 60000.0], ["key_off", 61000.0]])
    add(
        dx7,
        [80.0, 50.0, 40.0, 30.0],
        [99.0, 80.0, 70.0, 0.0],
        full,
        [["key_on", 0.0], ["key_off", 30000.0], ["key_on", 60000.0], ["key_off", 200000.0]],
    )
    add(
        dx7,
        [70.0, 50.0, 40.0, 60.0],
        [99.0, 80.0, 70.0, 10.0],
        full,
        [["key_on", 0.0], ["offset", 20000.0, 3200.5], ["key_off", 80000.0]],
    )
    add(dx7, [70.0, 60.0, 50.0, 60.0], [0.5, 0.25, 0.75, 0.125], full, [["key_on", 0.0], ["key_off", 50000.0]])
    add(
        dx7,
        [99.0, 99.0, 99.0, 99.0],
        [99.0, 99.0, 99.0, 0.0],
        (0.0, 60.0, 3600.0),
        [
            ["key_on", 0.0],
            ["key_off", 200.0],
            ["change", 30000.0, 99.0, 99.0, 99.0, 99.0, 5.0, 5.0, 5.0, 0.0, 0.0, 60.0],
            ["key_on", 40000.0],
            ["key_on", 50000.0],
            ["change", 50000.0, 99.0, 99.0, 99.0, 99.0, 5.0, 5.0, 5.0, 0.0, 0.0, 60.0],
            ["key_off", 90000.0],
        ],
    )
    add(
        dx7,
        [30.0, 40.0, 30.0, 40.0],
        [99.0, 60.0, 99.0, 0.0],
        (0.0, 60.0, 4500.0),
        [["key_on", 0.0], ["key_off", 200000.0]],
    )
    add(
        dx7,
        [80.0, 50.0, 45.0, 35.0],
        [99.0, 90.0, 1.5, 0.75],
        full,
        [["key_on", 0.0], ["key_off", 400000.0]],
    )
    add(
        (96000.0, 44100.0, 1, 0, 0),
        [60.0, 40.0, 30.0, 50.0],
        [99.0, 70.0, 60.0, 0.0],
        (3.0, 90.5, 3000.0),
        [["key_on", 0.0], ["key_off", 150000.0]],
    )
    add(
        (44100.0, 49096.0, 0, 0, 1),
        [75.0, 99.0, 30.0, 45.0],
        [60.0, 99.0, 99.0, 40.0],
        (7.0, 100.0, 2500.0),
        [["key_on", 0.0], ["key_off", 100000.0]],
    )
    return made


def scenarios(randoms: Iterator[int]) -> Iterator[Line]:
    """The scenarios' lines, the designed ones first: each run once for its ends, its evaluations
    chosen between them, and run again; a random one drawn again where an end lies near an event."""
    made = 0
    queue = designed()
    while made < SCENARIOS + len(designed()):
        scenario = queue.pop(0) if queue else drawn(randoms)
        samples = sorted({int(event[1]) for event in scenario[3]})
        horizon = samples[-1] + 2**20
        _, ends, corners, doubtful = run(scenario, [horizon])
        margins = [
            (instant, max(mpmath.mpf(10) ** -6, 10 * error)) for instant, error, instant_end in ends if not instant_end
        ]
        margins += [(instant, max(mpmath.mpf(10) ** -6, 10 * error)) for instant, error in corners]
        if doubtful or any(abs(instant - sample) < margin for instant, margin in margins for sample in samples):
            if made < len(designed()):
                raise ValueError(f"a designed scenario's end lies near an event: {scenario[0]}")
            continue
        points = sorted(
            [*(mpmath.mpf(sample) for sample in samples), *(instant for instant, _ in margins), mpmath.mpf(horizon)]
        )
        evaluations = set(samples)
        for low, high in itertools.pairwise(points):
            inside = [int(mpmath.floor(low)) + 1, int(mpmath.floor((low + high) / 2)), int(mpmath.ceil(high)) - 1]
            evaluations |= {n for n in inside if low < n < high}
        evaluations = {n for n in evaluations if all(abs(instant - n) >= margin for instant, margin in margins)}
        lines, *_ = run(scenario, sorted(evaluations))
        yield from lines
        made += 1


def main() -> None:
    """Writes the file."""
    mpmath.mp.prec = 400
    out = [HEADER.rstrip("\n")]
    for name, *numbers in scenarios(splitmix64(SEED)):
        out.append(" ".join([str(name), *(f"{to_bits(x):016x}" for x in numbers)]))
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

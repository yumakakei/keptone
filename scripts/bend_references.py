#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the corners of an envelope whose rates' key moves for keptone-engine's tests.

    python3 scripts/bend_references.py

Finds every corner of an operator envelope's level (docs/MATH.md §10.10) inside the samples of scenarios in which its
rates' key k_R moves with the pitch envelope and a glide under scaling.rate_key = frequency (§2.6, §4.7), with mpmath
at 50 digits, at binary64 inputs: the pitch envelope as scripts/peg_references.py runs it and the glide as
scripts/portamento_references.py does, the key's pieces between their corners, and the segment's progress on each
stretch between rho's corners as scripts/progress_references.py and scripts/drive_references.py have it. A corner is
the end of a segment; where a fall or an attack reaches its target or an attack passes its knee, at the instant at
which the progress reaches the law's own; where the speed rho/f_e or its slope in time changes, the key turning,
stopping or crossing a corner of rho; and where T crosses the end level of eg.end_db (§4.6) while its offset holds
still or while a change's ramp moves it (§4.7), T's turns on a stretch found where its slope changes its sign between
two of 24 instants of it, and each crossing by bisection and Newton's iteration between two of them. Each scenario
draws an envelope, a pitch envelope, a glide or none, a key, the settings, an engine rate, ramps of the offset and an
end level near a T that it reaches from SplitMix64 with a seed of its own. One is drawn again where two corners lie
within 10^-6 samples of each other, of a sample's instant or of a ramp's end, where T lies at one of the instants
between which it is monotone within the errors of the end level, or where the bound of a corner's instant is too wide
to test.

Beside each corner's instant it gives a bound on keptone-engine's error, first order in u = 2^-53, and T just before
and just after it, its slope and its curvature in time but for the offset's slope, with theirs: the errors that
keptone-engine's functions document, of the pitch envelope and the glide, which move the key that the engine takes, of
each stretch's progress and speed at that key, of the envelope's laws and of the offset, followed through every
sample. It writes crates/keptone-engine/tests/data/bend.txt, every number as the 16 hexadecimal digits of its
binary64, so that the file is the same every time.
"""

import itertools
from collections.abc import Iterator
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from fractions import Fraction
from functools import cache
from pathlib import Path

import mpmath

import peg_references
import portamento_references
from binary64 import splitmix64, to_bits, uniform
from crossing_references import DoubtfulError, Offset, Ramp
from drive_references import Driven
from envelope_references import KNEE, double_double, exact, pick, ulps, whole
from progress_references import Key, Rates, stretch_error

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "bend.txt"
SEED = 0x62656E6473
SCENARIOS = 120
# The kinds of corners.
KINDS = ("end", "knee", "arrival", "bend", "crossing")
# An end level that no T reaches.
UNREACHED = -1e9
# The least distance in samples between two corners, and from one to a sample's instant or to a ramp's end; and the
# widest bound of a corner's instant that is worth its test.
APART = mpmath.mpf(10) ** -6
WIDEST = mpmath.mpf(10) ** -8

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/bend_references.py with mpmath; do not edit.
# Corners of a level that a moving rates' key drives, every number the binary64
# bits in hexadecimal, a scenario's lines in the order of its time:
#   scenario rate clock law(0 dx7, 1 exponential) jump(0, 1) waits(0, 1) key
#     offset end samples, then the envelope's rates, levels and rate scaling, the
#     pitch envelope's rates and levels, and the glide's offset in octaves and
#     its TIME (0 and 0 for none)
#   key_off sample
#   ramp sample target difference glide silent(0, 1), a change of the offset
#   end, knee, arrival, bend or crossing: a corner, its instant in samples as a
#     double-double and the bound of its error, whether the operator sounds just
#     before it and just after it (0, 1), and T just before it and just after it,
#     each as ten numbers: 1, then T, its slope and its curvature in time but for
#     the offset's slope, each as a double-double and the bound of its error
"""

type Line = list[str | float]
type Bounded = tuple[mpmath.mpf, mpmath.mpf]


@dataclass
class Piece:
    """A piece of the rates' key inside a sample: its start and its stop after the sample's start, the key's law from
    its start on, and the bounds of the errors of keptone-engine's key and its slope on it and of its start."""

    start: mpmath.mpf
    stop: mpmath.mpf
    key: Key
    key_error: mpmath.mpf
    slope_error: mpmath.mpf
    start_error: mpmath.mpf


class Signals:
    """What moves the rates' key: the pitch envelope and a glide, keyed on at sample 0."""

    def __init__(self, pitch: dict, key: float, glide: tuple[float, float], rate: float) -> None:
        """The signals of a scenario, the glide's offset in octaves and its TIME, 0 for none."""
        self.key = exact(key)
        self.pitch = peg_references.Envelope(pitch, rate)
        self.pitch.key_on(mpmath.mpf(0))
        self.glide = None
        if glide[0] != 0:
            start = (exact(glide[0]), mpmath.mpf(0))
            speed = portamento_references.speed_value(glide[1])
            self.glide = portamento_references.Glide(0, start, speed, Fraction(1, 4), rate)

    def come_to(self, at: mpmath.mpf) -> None:
        """Makes the changes at or before an instant."""
        while (corner := self.pitch.end()) is not None and corner[0] <= at:
            self.pitch.next()
        if self.glide is not None and (arrival := self.glide.end()) is not None and arrival[0] <= at:
            self.glide.next()

    def pieces(self, sample: int) -> list[Piece]:
        """The pieces of k_R = k' + 12(P_EG + p_porta) over the sample from sample - 1 to sample, between the pitch
        envelope's corners and the glide's arrival."""
        u, zero = ulps(), mpmath.mpf(0)
        start, end = mpmath.mpf(sample - 1), mpmath.mpf(sample)
        at, at_error, out = start, zero, []
        while at < end:
            self.come_to(at)
            corner = self.pitch.end()
            arrival = self.glide.end() if self.glide is not None else None
            stop, stop_error = min(
                [(end, zero), *(change for change in (corner, arrival) if change is not None and at < change[0] < end)]
            )
            level, level_error = self.pitch.level(at)
            moving = corner is not None and corner[0] > at
            step, step_error = self.pitch.step
            slope = 12 * (step if self.pitch.to[0] >= self.pitch.source[0] else -step) if moving else zero
            value = self.key + 12 * level
            corner_error = corner[1] if corner is not None else zero
            error = 12 * level_error + 2 * u * abs(value) + abs(slope) * (step_error + corner_error + 2 * u)
            slope_error = abs(slope) * (step_error + 4 * u)
            offset, rate = zero, zero
            if self.glide is not None:
                offset, offset_error = self.glide.value(at)
                offset, rate = 12 * offset, self.glide.rate if offset != 0 else zero
                share = self.glide.rate_error + 12 * u
                amplitude = abs(offset) + 3 if offset != 0 else zero
                error += 12 * offset_error + amplitude * share + u * abs(offset)
                slope_error += rate * (12 * offset_error + amplitude * share)
            out.append(Piece(at - start, stop - start, Key(value, slope, offset, rate), error, slope_error, at_error))
            at, at_error = stop, stop_error
        self.come_to(end)
        return out


@cache
def rule() -> tuple[list[mpmath.mpf], list[mpmath.mpf]]:
    """The nodes and weights of the 40-point Gauss-Legendre rule on [0, 1]: P40's roots by Newton's iteration."""
    order, nodes, weights = 40, [], []
    for index in range(order):
        x = mpmath.cos(mpmath.pi * (4 * index + 3) / (4 * order + 2))
        for _ in range(8):
            before, value = mpmath.mpf(1), x
            for n in range(2, order + 1):
                before, value = value, ((2 * n - 1) * x * value - (n - 1) * before) / n
            slope = order * (x * value - before) / (x * x - 1)
            x -= value / slope
        nodes.append((1 + x) / 2)
        weights.append(1 / ((1 - x * x) * slope**2))
    return nodes, weights


@dataclass
class Speed:
    """The progress a sample at an instant with its slope in time, each with the bound of keptone-engine's error."""

    value: Bounded
    slope: Bounded


def crossing(key: Key, knot: mpmath.mpf, a: mpmath.mpf, b: mpmath.mpf) -> mpmath.mpf:
    """The instant between two at which a monotone k_R reaches a key: the line's, or by bisection and then Newton's
    iteration with a glide."""
    if not key.glides():
        return (knot - key.key - key.glide) / key.slope
    rising, low, high = key.at(b) > key.at(a), a, b
    for _ in range(30):
        middle = (low + high) / 2
        low, high = (middle, high) if (key.at(middle) < knot) == rising else (low, middle)
    t = (low + high) / 2
    for _ in range(4):
        t -= (key.at(t) - knot) / (key.slope - key.rate * key.amplitude() * mpmath.exp(-key.rate * t))
    return t


def stretches(rates: Rates, key: Key, length: mpmath.mpf) -> list[tuple]:
    """A piece's stretches between rho's corners, as scripts/progress_references.py splits it: their instants and k_R at
    them, the corners' keys exact."""
    turn = key.turn(length)
    bounds = [mpmath.mpf(0), *([turn] if turn is not None else []), length]
    out = []
    for a, b in itertools.pairwise(bounds):
        start, key_start = a, key.at(a)
        for knot in rates.knots(key.at(a), key.at(b)):
            end = crossing(key, knot, a, b)
            out.append((start, end, key_start, knot))
            start, key_start = end, knot
        out.append((start, b, key_start, key.at(b)))
    return out


class Stretch:
    """A stretch of a sample between two corners of rho: the segment's rates, the key's law from its zero on, what the
    engine's key errs by, and the progress that the envelope has made by its start."""

    def __init__(self, rates: Rates, piece: Piece, along: tuple[Key, tuple], zero: mpmath.mpf, made: Bounded) -> None:
        """A stretch of a piece's key, the key's law and its part of it (stretches), its times counted from an instant,
        zero, with the progress made by its start."""
        key, part = along
        self.rates, self.piece, self.key, self.part, self.zero = rates, piece, key, part, zero
        self.start, self.stop = part[0], part[1]
        self.made = made
        middle = (part[2] + part[3]) / 2
        self.q_slope = rates.slope(middle)
        quarter = mpmath.floor(rates.q(middle) / 4)
        base = mpmath.mpf(rates.clock) / 4096 / mpmath.mpf(rates.sample_rate)
        self.quarter_slope = base * mpmath.power(2, quarter) / 4
        self.whole = self.made_by(self.stop)
        slack = self.whole * abs(self.q_slope) * piece.key_error / 4
        self.error = stretch_error(rates, key, part, self.whole) + slack

    def key_slope(self, t: mpmath.mpf) -> mpmath.mpf:
        """k_R' at an instant."""
        slope = mpmath.mpf(self.key.slope)
        if self.key.glides():
            rate = mpmath.mpf(self.key.rate)
            slope -= rate * self.key.amplitude() * mpmath.exp(-rate * t)
        return slope

    def speed(self, t: mpmath.mpf, slack: mpmath.mpf) -> Speed:
        """The progress a sample at an instant and its slope in time by the stretch's own law, with their errors where
        keptone-engine's instant errs by a slack."""
        rates, u = self.rates, ulps()
        ramp = int(mpmath.floor((self.part[2] + self.part[3]) / 2))
        value = rates.rho(exact(rates.whole(ramp)[0]) + self.q_slope * (self.key.at(t) - ramp))
        in_key = self.q_slope * (self.quarter_slope if rates.law == 0 else value * mpmath.log(2) / 4)
        moving = self.key_slope(t)
        slope = in_key * moving
        largest = max(rates.whole(ramp + d)[1] for d in (0, 1))
        value_error = value * rates.quarter_error() + abs(in_key) * self.piece.key_error + abs(slope) * slack
        relative = 16 * u + 2 * rates.quarter_error()
        slope_error = abs(slope) * relative + abs(in_key) * self.piece.slope_error
        if self.q_slope != 0:
            slope_error += abs(slope / self.q_slope) * 24 * u * largest
        bending = abs(self.q_slope * moving / 4) * abs(slope)
        if self.key.glides():
            bending += abs(in_key) * mpmath.mpf(self.key.rate) * abs(moving - mpmath.mpf(self.key.slope))
        return Speed((value, value_error), (slope, slope_error + bending * slack))

    def progress(self, t: mpmath.mpf) -> mpmath.mpf:
        """The progress made by an instant."""
        if t <= self.start:
            return self.made[0]
        return self.made[0] + (self.whole if t >= self.stop else self.made_by(t))

    def made_by(self, t: mpmath.mpf) -> mpmath.mpf:
        """The progress made on the stretch by an instant: rho affine in k_R under the dx7 law, whose line and glide
        integrate in closed form; an exponential's integral under the exponential law, or with a glide the
        Gauss-Legendre rule's of 40 points, exact to the working precision on a sample."""
        a, _, key_a, _ = self.part
        span, rate, slope = t - a, self.key.rate, self.key.slope
        first = self.rates.step(key_a)
        if self.rates.law == 0:
            moved = slope * span**2 / 2
            if self.key.glides():
                left = self.key.amplitude() * mpmath.exp(-rate * a)
                moved -= left * (span + mpmath.expm1(-rate * span) / rate)
            return first * span + self.q_slope * self.quarter_slope * moved
        octaves = self.q_slope * mpmath.log(2) / 4
        if not self.key.glides():
            bend = octaves * slope
            return first * span if bend == 0 else first * mpmath.expm1(bend * span) / bend
        nodes, weights = rule()
        values = (mpmath.exp(octaves * (self.key.at(a + span * node) - key_a)) for node in nodes)
        return first * span * mpmath.fsum(weight * value for weight, value in zip(weights, values, strict=True))

    def when(self, progress: mpmath.mpf) -> mpmath.mpf:
        """The instant at which the progress made reaches one that it makes on the stretch."""
        low, high = self.start, self.stop
        t = low + (high - low) * (progress - self.made[0]) / self.whole
        for _ in range(200):
            value = self.progress(t) - progress
            if abs(value) <= mpmath.mpf(10) ** -42 * (1 + abs(progress)):
                return t
            low, high = (t, high) if value < 0 else (low, t)
            step = t - value / self.rates.step(self.key.at(t))
            t = step if low < step < high else (low + high) / 2
        return t


@dataclass
class Corner:
    """A corner of the level: its kind, its instant with the bound of its error, whether the operator sounds on either
    side, and T on either side as a line's ten numbers."""

    kind: str
    at: mpmath.mpf
    error: mpmath.mpf
    sounds: tuple[bool, bool]
    sides: list[list[float]]

    def line(self) -> Line:
        """Its line."""
        numbers = [*double_double(self.at), float(self.error), *map(float, self.sounds)]
        return [self.kind, *numbers, *self.sides[0], *self.sides[1]]


class Run:
    """A scenario's envelope with its offset and its key, taken from sample to sample, and its corners."""

    def __init__(self, scenario: dict, end: float) -> None:
        """A scenario from its key-on at sample 0, with an end level."""
        settings = scenario["settings"]
        self.driven = Driven(scenario["envelope"], settings, scenario["offset"])
        self.driven.key_on()
        self.offset = Offset(scenario["offset"])
        self.signals = Signals(scenario["pitch"], scenario["key"], scenario["glide"], settings["rate"])
        self.end = exact(end)
        # What the errors of the offsets at the segments' starts add to T's.
        self.carried = mpmath.mpf(0)
        self.speed: Speed | None = None
        self.sounds = False
        self.corners: list[Corner] = []
        self.rates = [
            Rates(rate, scenario["envelope"]["scaling"], settings["clock"], settings["law"], settings["rate"])
            for rate in scenario["envelope"]["rates"]
        ]

    def stage(self, *, following: bool = False) -> Rates:
        """The rates of its stage, or of the one that follows its segment: segment 2's in the hold and 3's at rest."""
        stage = 2 if self.driven.held else self.driven.stage
        return self.rates[min(stage + 1, 2) if following and stage < 3 else stage]

    def value(self, progress: Bounded, at: mpmath.mpf, *, before: bool = False) -> Bounded | None:
        """T where the envelope has made a progress, at an instant's offset or the one just before it, with the bound
        of keptone-engine's error; None where it is silent."""
        if self.offset.silent(at) and not (before and at == self.offset.ramp.end()):
            return None
        offset, error = self.offset.before(at) if before else self.offset.at(at)
        level, level_error = self.driven.law.level(*progress)
        if level is None:
            return None
        moved = offset - self.driven.offset
        rounding = ulps() * (abs(moved) + abs(self.driven.offset) + abs(level + moved))
        return level + moved, level_error + error + self.carried + rounding

    def side(self, progress: Bounded, speed: Speed, at: mpmath.mpf, *, before: bool) -> list[float]:
        """T on a side of a corner where the envelope has made a progress, as a line's ten numbers: the law's level,
        slope and curvature in the progress there, the offset's move since the segment's start added to the level, and
        in time the slope times the speed, and the curvature times its square beside the slope times its slope."""
        level, rising, bending = self.driven.law.side(*progress, before=before)
        value = self.value(progress, at, before=before)
        if value is None or level[0] is None:
            return [0.0] * 10
        u, (rate, rate_error), (quick, quick_error) = ulps(), speed.value, speed.slope
        slope = rising[0] * rate
        slope_error = rising[1] * rate + abs(rising[0]) * rate_error + 2 * u * abs(slope)
        square, moved = bending[0] * rate**2, rising[0] * quick
        error = bending[1] * rate**2 + 2 * abs(bending[0]) * rate * rate_error
        error += rising[1] * abs(quick) + abs(rising[0]) * quick_error + 4 * u * (abs(square) + abs(moved))
        numbers = ((value[0], value[1]), (slope, slope_error), (square + moved, error))
        return [1.0, *(x for number in numbers for x in (*double_double(number[0]), float(number[1] * (1 + APART))))]

    def give(self, kind: str, at: Bounded, sounds: tuple[bool, bool], sides: list[list[float]]) -> None:
        """Takes a corner."""
        self.corners.append(Corner(kind, *at, sounds, sides))

    def bend(self, stretch: Stretch, at: Bounded) -> None:
        """The corner at the start of a stretch, where the speed or its slope is not the one before while T moves."""
        now = stretch.speed(stretch.start, at[1])
        before, self.speed = self.speed, None
        progress = (stretch.made[0], stretch.made[1] + now.value[0] * at[1])
        _, rising, bending = self.driven.law.side(*progress, before=False)
        if before is None or (rising[0] == 0 and bending[0] == 0) or self.offset.silent(at[0]):
            return
        changed = abs(before.value[0] - now.value[0]) + abs(before.slope[0] - now.slope[0])
        if changed > mpmath.mpf(10) ** -30:
            jumps = abs(before.value[0] - now.value[0]) > mpmath.mpf(10) ** -30
            if jumps and at[1] > 0:
                raise ValueError("a speed that jumps, though the key does not")
            sides = [self.side(progress, speed, at[0], before=False) for speed in (before, now)]
            self.give("bend", at, (self.sounds, self.sounds), sides)

    def instant(self, stretch: Stretch, t: mpmath.mpf, error: mpmath.mpf) -> Bounded:
        """An instant of a stretch at which the progress errs by so much, with the bound of its error."""
        rate = stretch.speed(t, mpmath.mpf(0)).value[0]
        return stretch.zero + t, error / rate + 8 * ulps() * (1 + abs(t))

    def laws(self, stretch: Stretch, until: mpmath.mpf | None) -> list[tuple[str, mpmath.mpf, Bounded]]:
        """The corners of the envelope's law on a stretch, before the progress at which its segment ends there if it
        does: their kinds, their instants and their progresses."""
        law, out = self.driven.law, []
        stop = stretch.made[0] + stretch.whole if until is None else until
        knee = law.knee() if law.kind == "rise" and law.to[0] > KNEE else None
        end = self.driven.end_progress
        for kind, corner in (("knee", knee), ("arrival", law.arrival())):
            if corner is None or not stretch.made[0] < corner[0] <= stop:
                continue
            if end is not None and corner[0] >= end[0]:
                continue
            if end is not None and end[0] - corner[0] < APART:
                raise DoubtfulError
            out.append((kind, stretch.when(corner[0]), corner))
        return out

    def rises(self, stretch: Stretch, t: mpmath.mpf) -> mpmath.mpf:
        """T's slope in time at an instant between two corners of its law, the offset's with it."""
        progress = stretch.progress(t)
        _, rising, _ = self.driven.law.side(progress, mpmath.mpf(0), before=False)
        ramp = self.offset.moving(stretch.zero + t)
        moved = ramp.slope() if ramp is not None else 0
        return rising[0] * stretch.rates.step(stretch.key.at(t)) + moved

    def turns(self, stretch: Stretch, low: mpmath.mpf, high: mpmath.mpf) -> list[mpmath.mpf]:
        """The instants between two at which T turns while a ramp moves its offset: where its slope changes its sign
        between two of 24 of them, by bisection."""
        if self.offset.moving(stretch.zero + low) is None:
            return []
        inset = (high - low) * mpmath.mpf(10) ** -20
        grid = [low + inset + (high - low - 2 * inset) * k / 23 for k in range(24)]
        slopes = [self.rises(stretch, t) for t in grid]
        out = []
        for (a, one), (b, other) in itertools.pairwise(zip(grid, slopes, strict=True)):
            if (one > 0) == (other > 0):
                continue
            left, right = a, b
            for _ in range(150):
                middle = (left + right) / 2
                if (self.rises(stretch, middle) > 0) == (one > 0):
                    left = middle
                else:
                    right = middle
            out.append((left + right) / 2)
        return out

    def lies(self, stretch: Stretch, t: mpmath.mpf, error: mpmath.mpf, *, before: bool) -> bool:
        """Whether T lies above the end level at an instant of a stretch, where it does not lie within the errors of
        it."""
        value = self.value(
            (stretch.progress(t), stretch.made[1] + stretch.error + error), stretch.zero + t, before=before
        )
        if value is None:
            return False
        if abs(value[0] - self.end) <= 64 * value[1] + mpmath.mpf(10) ** -9:
            raise DoubtfulError
        return value[0] > self.end

    def crossings(self, stretch: Stretch, low: mpmath.mpf, high: mpmath.mpf) -> None:
        """The crossings of the end level between two instants of a stretch between which no corner of the law and no
        end of a ramp lies."""
        if self.offset.silent(stretch.zero + low):
            self.sounds = False
            return
        for a, b in itertools.pairwise([low, *self.turns(stretch, low, high), high]):
            first, last = (self.lies(stretch, t, mpmath.mpf(0), before=t == b) for t in (a, b))
            if first == last:
                continue
            left, right = a, b
            for _ in range(60):
                middle = (left + right) / 2
                above = self.value((stretch.progress(middle), mpmath.mpf(0)), stretch.zero + middle)[0] > self.end
                left, right = (middle, right) if above == first else (left, middle)
            t = (left + right) / 2
            for _ in range(8):
                gap = self.value((stretch.progress(t), mpmath.mpf(0)), stretch.zero + t)[0] - self.end
                t -= gap / self.rises(stretch, t)
            slope = self.rises(stretch, t)
            progress_error = stretch.made[1] + stretch.error
            error = self.value((stretch.progress(t), progress_error), stretch.zero + t)[1]
            error = (error + 4 * ulps() * abs(self.end)) / abs(slope) + 8 * ulps()
            speed = stretch.speed(t, error)
            if error > WIDEST or error * (abs(speed.slope[0]) + speed.value[0] ** 2) > abs(slope) / 1000:
                raise DoubtfulError
            progress = (stretch.progress(t), progress_error + speed.value[0] * error)
            sides = [self.side(progress, speed, stretch.zero + t, before=before) for before in (True, False)]
            ramp = self.offset.moving(stretch.zero + t)
            for side in sides:
                side[3] += float(abs(ramp.slope()) * error) if ramp is not None else 0.0
            self.give("crossing", (stretch.zero + t, error), (first, last), sides)
            self.sounds = last

    def within(self, stretch: Stretch, until: mpmath.mpf | None) -> None:
        """The corners within a stretch, up to the instant at which its segment ends there if it does."""
        stop = stretch.stop if until is None else stretch.when(until)
        found = self.laws(stretch, until)
        ramp = self.offset.ramp
        marks = [(t, kind, progress) for kind, t, progress in found]
        if ramp is not None and stretch.start < ramp.end() - stretch.zero < stop:
            marks.append((ramp.end() - stretch.zero, "ramp", None))
        left = stretch.start
        for t, kind, progress in sorted(marks, key=lambda mark: mark[0]):
            self.crossings(stretch, left, t)
            left = t
            if kind == "ramp":
                self.sounds = self.sounds and not self.offset.silent(ramp.end())
                continue
            if self.offset.silent(stretch.zero + t):
                continue
            error = stretch.made[1] + stretch.error + progress[1]
            at = self.instant(stretch, t, error)
            speed = stretch.speed(t, at[1])
            sides = [self.side((progress[0], error), speed, at[0], before=before) for before in (True, False)]
            self.give(kind, at, (self.sounds, self.sounds), sides)
        self.crossings(stretch, left, stop)

    def finish(self, stretch: Stretch, t: mpmath.mpf, after: Speed, at: Bounded, error: mpmath.mpf) -> None:
        """Ends the segment at an instant of a stretch, and gives the corner there."""
        driven, u = self.driven, ulps()
        progress = (driven.end_progress[0], error)
        silent = self.offset.silent(at[0])
        first = self.side(progress, stretch.speed(t, at[1]), at[0], before=True)
        offset, offset_error = self.offset.at(at[0])
        ramp = self.offset.moving(at[0])
        if driven.stage < 2:
            level = driven.law.level(*driven.end_progress)
            if level[0] is not None:
                moved = level[0] + (offset - driven.offset)
                level = (moved, level[1] + u * (abs(moved) + abs(offset - driven.offset)))
            driven.offset = offset
            driven.begin(driven.stage + 1, level)
            self.carried += offset_error + (abs(ramp.slope()) * at[1] if ramp is not None else 0)
            driven.progress = (mpmath.mpf(0), after.value[0] * at[1])
        else:
            driven.finish()
            driven.progress = progress
        sounded, self.sounds = self.sounds, False
        value = self.value(driven.progress, at[0])
        if value is not None:
            if abs(value[0] - self.end) <= 64 * value[1] + mpmath.mpf(10) ** -9:
                raise DoubtfulError
            self.sounds = value[0] > self.end
        if not silent:
            last = self.side(driven.progress, after, at[0], before=False)
            self.give("end", at, (sounded, self.sounds), [first, last])

    def sample(self, number: int) -> list[Corner]:
        """The corners inside the sample that ends at an instant."""
        start, driven, u = mpmath.mpf(number - 1), self.driven, ulps()
        self.corners, self.speed = [], None
        value = self.value(driven.progress, start)
        self.sounds = value is not None and value[0] > self.end
        for piece in self.signals.pieces(number):
            done = mpmath.mpf(0)
            zero_error = piece.start_error
            while done < piece.stop - piece.start:
                key = Key(
                    piece.key.key + piece.key.slope * done,
                    piece.key.slope,
                    piece.key.at(done) - piece.key.key - piece.key.slope * done,
                    piece.key.rate,
                )
                zero = start + piece.start + done
                parts = stretches(self.stage(), key, piece.stop - piece.start - done)
                ended = False
                for part in parts:
                    if part[1] <= part[0]:
                        continue
                    stretch = Stretch(self.stage(), piece, (key, part), zero, driven.progress)
                    crossed = zero_error
                    if part[0] > 0:
                        moving = abs(stretch.key_slope(part[0]))
                        crossed = (piece.key_error + 4 * u * abs(part[2])) / moving + 8 * u if moving > 0 else 0
                    self.bend(stretch, (zero + part[0], mpmath.mpf(crossed)))
                    end = driven.end_progress
                    if end is not None and driven.progress[0] + stretch.whole >= end[0]:
                        t = stretch.when(end[0])
                        self.within(stretch, end[0])
                        error = driven.progress[1] + stretch.error + end[1] + u * end[0]
                        at = self.instant(stretch, t, error)
                        self.end_at(stretch, t, at, error)
                        done += t
                        zero_error = at[1]
                        ended = True
                        break
                    self.within(stretch, None)
                    driven.progress = (driven.progress[0] + stretch.whole, driven.progress[1] + stretch.error)
                    self.speed = stretch.speed(part[1], mpmath.mpf(0))
                if not ended:
                    break
        return self.corners

    def end_at(self, stretch: Stretch, t: mpmath.mpf, at: Bounded, error: mpmath.mpf) -> None:
        """Ends the segment at an instant of a stretch: the speed just after it is that of the next segment's rates,
        the key moving on from there."""
        key, following = stretch.key, self.stage(following=True)
        rest = Key(key.key + key.slope * t, key.slope, key.at(t) - key.key - key.slope * t, key.rate)
        ahead = stretches(following, rest, mpmath.mpf(1) / 1000)[0]
        after = Stretch(following, stretch.piece, (rest, ahead), stretch.zero + t, self.driven.progress)
        self.finish(stretch, t, after.speed(mpmath.mpf(0), at[1]), at, error)
        self.speed = None


def play(scenario: dict, end: float) -> Iterator[tuple[int, Run, list[Line]]]:
    """A scenario's samples with an end level: each with the run there after its events, and its lines, its corners
    and then its events."""
    run = Run(scenario, end)
    events = {int(event[1]): event for event in scenario["events"]}
    for sample in range(1, scenario["samples"] + 1):
        corners = sorted(run.sample(sample), key=lambda corner: corner.at)
        ramp = run.offset.ramp
        fixed = [mpmath.mpf(sample - 1), mpmath.mpf(sample)] + ([ramp.end()] if ramp is not None else [])
        for corner in corners:
            if corner.error > WIDEST or any(abs(corner.at - other) < APART for other in fixed):
                raise DoubtfulError
        if any(other.at - one.at < APART for one, other in itertools.pairwise(corners)):
            raise DoubtfulError
        lines = [corner.line() for corner in corners]
        event = events.get(sample)
        if event is not None and event[0] == "ramp":
            _, _, target, glide, silent = event
            at = mpmath.mpf(sample)
            offset, error = run.offset.at(at)
            if run.offset.silent(at):
                raise DoubtfulError
            difference = float(exact(target) - offset)
            run.offset = Offset(target, Ramp(sample, target, difference, glide, silent=silent > 0))
            run.carried += error
            lines.append(["ramp", float(sample), target, difference, glide, silent])
        elif event is not None:
            offset, error = run.offset.at(mpmath.mpf(sample))
            run.signals.pitch.key_off(mpmath.mpf(sample))
            driven = run.driven
            if driven.stage != 3:
                level = driven.level()
                if level[0] is not None:
                    moved = level[0] + (offset - driven.offset)
                    level = (moved, level[1] + ulps() * (abs(moved) + abs(offset - driven.offset)))
                driven.offset = offset
                driven.begin(3, level)
                run.carried += error
            lines.append(["key_off", float(sample)])
        yield sample, run, lines


def drawn(randoms: Iterator[int]) -> dict:
    """A scenario whose rates' key crosses corners of rho while its segments move: rates fast enough to end segments
    within it and a rate scaling that makes its speed follow the key, a pitch envelope on its scale or up to a thousand
    times faster than it, a glide in one of three, and ramps of the offset in two of three."""
    settings = {
        "rate": pick(randoms, [lambda: 44100.0, lambda: 48000.0, lambda: 96000.0, lambda: 192000.0]),
        "clock": pick(randoms, [lambda: 49096.0, lambda: 44100.0]),
        "law": int(next(randoms) % 3 == 0),
        "jump": next(randoms) % 4 != 0,
        "waits": next(randoms) % 4 != 0,
    }

    def level() -> float:
        return pick(randoms, [lambda: whole(randoms, 0, 99), lambda: uniform(randoms, 0.0, 99.0)])

    def rate() -> float:
        return pick(
            randoms,
            [
                lambda: whole(randoms, 60, 99),
                lambda: uniform(randoms, 70.0, 99.0),
                lambda: uniform(randoms, 90.0, 125.0),
            ],
        )

    def pitch_rate() -> float:
        fast = [lambda: 10.0 ** uniform(randoms, 2.5, 4.0), lambda: 10.0 ** uniform(randoms, 4.0, 5.3)]
        return pick(randoms, [lambda: whole(randoms, 85, 99), *fast, *fast])

    samples = int(whole(randoms, 100, 250))
    envelope = {
        "rates": [rate() for _ in range(4)],
        "levels": [level() for _ in range(4)],
        "scaling": pick(randoms, [lambda: whole(randoms, 3, 7), lambda: uniform(randoms, 2.0, 20.0)]),
    }
    offset = uniform(randoms, 3000.0, 4500.0)
    kind = next(randoms) % 4
    if kind == 0:
        # An attack past the knee, 4096, at once.
        offset = uniform(randoms, 4400.0, 4700.0)
        envelope["levels"][0], envelope["rates"][0] = uniform(randoms, 96.0, 99.0), uniform(randoms, 95.0, 130.0)
    elif kind == 1:
        # Segments 1 and 2 of less than a step, a 32nd of a level, which reach their targets and wait, their rates fast
        # enough to end within the scenario.
        settings["waits"], first = True, uniform(randoms, 60.0, 97.0)
        less = [uniform(randoms, 0.002, 0.03) for _ in range(2)]
        envelope["levels"][:3] = [first, first - less[0], first - less[0] + less[1] * (1 - 2 * (next(randoms) % 2))]
        envelope["rates"][:3] = [uniform(randoms, 100.0, 130.0) for _ in range(3)]
    elif kind == 2:
        # A hold that goes on below the DX7's floor and reaches its level there.
        envelope["levels"][2], offset = uniform(randoms, 2.0, 12.0), uniform(randoms, 3000.0, 3600.0)
        envelope["rates"][:3] = [uniform(randoms, 100.0, 130.0) for _ in range(3)]
    pitch = {"rates": [pitch_rate() for _ in range(4)], "levels": [level() for _ in range(4)]}
    glide = (0.0, 0.0)
    if next(randoms) % 3 == 0:
        away = uniform(randoms, 0.2, 2.5) * (1 if next(randoms) % 2 == 0 else -1)
        glide = (away, 10.0 ** uniform(randoms, -3.0, 0.0))
    events: list[Line] = [["key_off", float(samples // 2 + next(randoms) % (samples // 3))]]
    for _ in range(next(randoms) % 3):
        glided = 2.0 ** uniform(randoms, 1.0, 7.0)
        silent = float(next(randoms) % 6 == 0)
        events.append(["ramp", whole(randoms, 2, samples - 2), uniform(randoms, 2500.0, 4500.0), glided, silent])
    if len({event[1] for event in events}) != len(events):
        events = events[:1]
    return {
        "settings": settings,
        "envelope": envelope,
        "pitch": pitch,
        "glide": glide,
        "key": pick(randoms, [lambda: whole(randoms, 36, 96), lambda: uniform(randoms, 30.0, 100.0)]),
        "offset": offset,
        "events": events,
        "samples": samples,
    }


def head(scenario: dict, end: float) -> Line:
    """A scenario's head."""
    settings, envelope, pitch = scenario["settings"], scenario["envelope"], scenario["pitch"]
    numbers = [settings["rate"], settings["clock"], settings["law"], settings["jump"], settings["waits"]]
    numbers += [scenario["key"], scenario["offset"], end, scenario["samples"]]
    numbers += [*envelope["rates"], *envelope["levels"], envelope["scaling"], *pitch["rates"], *pitch["levels"]]
    return ["scenario", *map(float, numbers), *scenario["glide"]]


def level_at(scenario: dict, sample: int) -> float | None:
    """T at a sample of a scenario, None where it is silent there."""
    for number, run, _ in play(scenario, UNREACHED):
        if number == sample:
            value = run.value(run.driven.progress, mpmath.mpf(sample))
            return None if value is None else float(value[0])
    return None


def scenario_lines(index: int) -> list[Line]:
    """A scenario's lines from a random stream of its own, drawn again until none of its corners is doubtful and it has
    a few."""
    mpmath.mp.dps = 50
    randoms = splitmix64(SEED + index)
    while True:
        scenario = drawn(randoms)
        near = 1 + next(randoms) % (scenario["samples"] - 1)
        away = pick(randoms, [lambda: uniform(randoms, -3.0, 3.0), lambda: uniform(randoms, -300.0, 300.0)])
        try:
            level = level_at(scenario, near)
            if level is None:
                continue
            end = level + away
            lines = [head(scenario, end), *(line for _, _, lines in play(scenario, end) for line in lines)]
        except DoubtfulError:
            continue
        if sum(line[0] in KINDS for line in lines) > 4:
            return lines


def main() -> None:
    """Writes the file, its scenarios drawn side by side."""
    out, counts = [HEADER.rstrip("\n")], dict.fromkeys(KINDS, 0)
    with ProcessPoolExecutor() as pool:
        for lines in pool.map(scenario_lines, range(SCENARIOS)):
            for name, *numbers in lines:
                out.append(" ".join([str(name), *(f"{to_bits(float(x)):016x}" for x in numbers)]))
                if name in counts:
                    counts[name] += 1
    if min(counts.values()) < 20:
        raise ValueError(f"too few corners of a kind: {counts}")
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

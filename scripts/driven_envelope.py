#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""An operator envelope driven by a moving rates' key, in exact arithmetic, for scripts/rate_references.py.

An envelope of docs/MATH.md §4 whose rates' key k_R moves with the pitch envelope under scaling.rate_key = frequency
(§2.6, §4.7), at binary64 inputs: the pitch envelope as scripts/peg_references.py runs it, k_R = k' + 12 P_EG on the
pieces of each sample between its corners; on each piece the segment's progress, the integral of rho over the key's law,
split at the whole keys from 23 to 114 at which q's slope changes and, under the dx7 law, at q's multiples of 4, a
glide's crossings found by bisection and Newton's iteration on its law; the instant at which a segment's progress
reaches its end, where the next segment starts; and the envelope's laws as scripts/envelope_references.py has them.

Beside each value it gives a bound of keptone-engine's error, first order in u = 2^-53: the errors that its functions
document, of the pitch envelope's level and slope and its corners' instants, which move the key that the engine takes,
of each stretch's progress at that key, of the instants at which segments end, and of the envelope's laws, followed
through every sample.
"""

import itertools
from dataclasses import dataclass, field
from fractions import Fraction

import mpmath

import peg_references
from eg_references import rate_law
from envelope_references import WAIT, Law, exact, own_law, shown, target, total, ulps

LOWEST, HIGHEST = 23, 114
U = 2.0**-53


def mp(value: Fraction | float) -> mpmath.mpf:
    """A rational or a binary64 as an mpf of the working precision."""
    if isinstance(value, Fraction):
        return mpmath.mpf(value.numerator) / value.denominator
    return mpmath.mpf(value)


@dataclass
class Rates:
    """A segment's rates, exactly."""

    rate: float
    sensitivity: float
    clock: float
    law: int
    sample_rate: float
    cache: dict = field(default_factory=dict)

    def on_scale(self) -> bool:
        """Whether its rate and sensitivity lie on their scales."""
        return 0 <= self.rate <= 99 and 0 <= self.sensitivity <= 7

    def whole(self, key: int) -> tuple[Fraction, int]:
        """q at a whole key, exactly, and the largest magnitude of the values that it interpolates."""
        if key not in self.cache:
            value, largest, slack = rate_law(self.rate, self.sensitivity, float(key))
            if slack != 0:
                message = "floors that keptone-engine computes exactly"
                raise ValueError(message)
            self.cache[key] = (value, largest)
        return self.cache[key]

    def q(self, key: mpmath.mpf) -> mpmath.mpf:
        """q at a key, linear between whole keys."""
        whole = int(mpmath.floor(key))
        low, high = mp(self.whole(whole)[0]), mp(self.whole(whole + 1)[0])
        return low + (high - low) * (key - whole)

    def slope(self, key: mpmath.mpf) -> mpmath.mpf:
        """q's slope in the key on the ramp that holds a key."""
        whole = int(mpmath.floor(key))
        return mp(self.whole(whole + 1)[0] - self.whole(whole)[0])

    def rho(self, q: mpmath.mpf) -> mpmath.mpf:
        """The progress a sample at a q, rho(q)/f_e."""
        base = mpmath.mpf(self.clock) / 4096
        if self.law == 0:
            quarter = mpmath.floor(q / 4)
            value = base * mpmath.power(2, quarter) * (1 + (q - 4 * quarter) / 4)
        else:
            value = base * mpmath.power(2, q / 4)
        return value / mpmath.mpf(self.sample_rate)

    def step(self, key: mpmath.mpf) -> mpmath.mpf:
        """The progress a sample at a key."""
        return self.rho(self.q(key))

    def bends(self, key: int) -> bool:
        """Whether q's slope changes at a whole key."""
        below, at, above = (self.whole(key + d)[0] for d in (-1, 0, 1))
        return above - at != at - below

    def knots(self, start: mpmath.mpf, end: mpmath.mpf) -> list[mpmath.mpf]:
        """The keys strictly between two at which rho has a corner, in the order from the first to the second."""
        low, high = min(start, end), max(start, end)
        out = [mpmath.mpf(k) for k in range(LOWEST, HIGHEST + 1) if low < k < high and self.bends(k)]
        if self.law == 0:
            for k in range(LOWEST, HIGHEST):
                if high <= k or low >= k + 1:
                    continue
                q_low, q_high = self.whole(k)[0], self.whole(k + 1)[0]
                if q_low == q_high:
                    continue
                left, right = max(low, mpmath.mpf(k)), min(high, mpmath.mpf(k + 1))
                q_left, q_right = sorted([self.q(left), self.q(right)])
                m = int(mpmath.floor(q_left / 4)) + 1
                while 4 * m < q_right:
                    key = k + (4 * m - mp(q_low)) / mp(q_high - q_low)
                    if low < key < high:
                        out.append(key)
                    m += 1
        return sorted(out, reverse=end < start)

    def quarter_error(self) -> mpmath.mpf:
        """The relative error of rho at a key that keptone-engine's functions document: speed's 2.5u or 2.01u,
        the quotient's u, and a quarter of q's error, 12uM on the scales and 41uM beyond them, M the largest
        magnitude of the values at whole inputs that q interpolates."""
        largest = max(self.whole(k)[1] for k in (0, 23, 60, 114, 140))
        q_error = (12 if self.on_scale() else 41) * U * largest
        return mpmath.mpf((2.5 if self.law == 0 else 2.01) * U + U + q_error / 4)


@dataclass(frozen=True)
class Key:
    """The rates' key on a piece, its numbers binary64."""

    key: float
    slope: float
    glide: float
    rate: float

    def glides(self) -> bool:
        """Whether a glide moves it."""
        return self.glide != 0 and self.rate > 0

    def amplitude(self) -> mpmath.mpf:
        """The glide's amplitude d + 3 sgn d."""
        return mpmath.mpf(self.glide) + (3 if self.glide > 0 else -3)

    def at(self, t: mpmath.mpf) -> mpmath.mpf:
        """k_R at t samples, exactly."""
        line = mpmath.mpf(self.key) + mpmath.mpf(self.slope) * t
        if self.glide == 0:
            return line
        return line + mpmath.mpf(self.glide) + self.amplitude() * mpmath.expm1(-mpmath.mpf(self.rate) * t)

    def turn(self, length: float) -> mpmath.mpf | None:
        """The instant within the piece at which its derivative vanishes."""
        if not self.glides():
            return None
        ratio = mpmath.mpf(self.slope) / (mpmath.mpf(self.rate) * self.amplitude())
        if not 0 < ratio < 1:
            return None
        t = -mpmath.log(ratio) / mpmath.mpf(self.rate)
        return t if 0 < t < length else None

    def crossing(self, target: mpmath.mpf, a: mpmath.mpf, b: mpmath.mpf) -> mpmath.mpf:
        """The instant within [a, b] at which a monotone k_R reaches a key."""
        if not self.glides():
            return (target - (mpmath.mpf(self.key) + mpmath.mpf(self.glide))) / mpmath.mpf(self.slope)
        rising = self.at(b) > self.at(a)
        low, high = a, b
        with mpmath.workdps(120):
            for _ in range(420):
                middle = (low + high) / 2
                if (self.at(middle) < target) == rising:
                    low = middle
                else:
                    high = middle
        return (low + high) / 2


def stretches(rates: Rates, key: Key, length: float) -> list[tuple[mpmath.mpf, mpmath.mpf, mpmath.mpf, mpmath.mpf]]:
    """The piece's stretches between rho's corners: their instants and k_R at them, the knots' keys exact."""
    turn = key.turn(length)
    bounds = [mpmath.mpf(0), *([turn] if turn is not None else []), mpmath.mpf(length)]
    out = []
    for a, b in itertools.pairwise(bounds):
        start, key_start = a, key.at(a)
        for knot in rates.knots(key.at(a), key.at(b)):
            end = key.crossing(knot, a, b)
            out.append((start, end, key_start, knot))
            start, key_start = end, knot
        out.append((start, b, key_start, key.at(b)))
    return out


def stretch_progress(rates: Rates, key: Key, stretch: tuple) -> mpmath.mpf:
    """The progress over a stretch, exactly."""
    a, b, key_a, key_b = stretch
    if b <= a:
        return mpmath.mpf(0)
    if not key.glides():
        if rates.law == 0:
            return (b - a) * (rates.step(key_a) + rates.step(key_b)) / 2
        c = (rates.q(key_b) - rates.q(key_a)) / 4 / (b - a)
        rho = rates.step(key_a)
        if c == 0:
            return rho * (b - a)
        return rho * mpmath.expm1(c * (b - a) * mpmath.log(2)) / (c * mpmath.log(2))
    return mpmath.quad(lambda t: rates.step(key.at(t)), [a, b])


def partial(rates: Rates, key: Key, stretch: tuple, t: mpmath.mpf) -> mpmath.mpf:
    """The progress over a stretch from its start to an instant within it."""
    a, b, key_a, key_b = stretch
    if not key.glides():
        # k_R is a line: the stretch's law to t is the same law over [a, t].
        key_t = key_a + (key_b - key_a) * (t - a) / (b - a)
        return stretch_progress(rates, key, (a, t, key_a, key_t))
    return mpmath.quad(lambda s: rates.step(key.at(s)), [a, t])


def key_within(key: Key, stretch: tuple, t: mpmath.mpf) -> mpmath.mpf:
    """k_R at an instant of a stretch: its law with a glide, and the line between the stretch's ends without."""
    a, b, key_a, key_b = stretch
    if key.glides():
        return key.at(t)
    return key_a + (key_b - key_a) * (t - a) / (b - a)


def reach(rates: Rates, key: Key, pieces: list[tuple], target: mpmath.mpf) -> tuple[mpmath.mpf, int]:
    """The instant at which the progress reaches a target, and the stretch where it does: Newton's iteration within
    the stretch's bracket, from the share of the stretch that the target leaves, until the progress lies within
    10^-36 of the target relatively."""
    done = mpmath.mpf(0)
    for index, stretch in enumerate(pieces):
        progress = stretch_progress(rates, key, stretch)
        if done + progress >= target:
            left = target - done
            a, b = stretch[0], stretch[1]
            low, high = a, b
            t = a + (b - a) * left / progress if progress > 0 else a
            for _ in range(100):
                value = partial(rates, key, stretch, t) - left
                if abs(value) <= mpmath.mpf(10) ** -36 * target:
                    break
                if value < 0:
                    low = t
                else:
                    high = t
                step = t - value / rates.step(key_within(key, stretch, t))
                t = step if low < step < high else (low + high) / 2
            return t, index
        done += progress
    message = "a target within the piece"
    raise AssertionError(message)


def stretch_error(rates: Rates, key: Key, stretch: tuple, progress: mpmath.mpf) -> mpmath.mpf:
    """The bound of keptone-engine's error over a stretch: rho's relative error at its ends, with the error of k_R
    there times a quarter of q's slope, and the stretch's law's roundings."""
    a, b, key_a, key_b = stretch
    if b <= a:
        return mpmath.mpf(0)
    u = mpmath.mpf(U)
    slope = abs(rates.slope((key_a + key_b) / 2)) if LOWEST < (key_a + key_b) / 2 < HIGHEST else mpmath.mpf(0)
    key_error = u * max(abs(key_a), abs(key_b))
    if key.glide != 0:
        key_error += mpmath.mpf("4.12") * u * (abs(mpmath.mpf(key.glide)) + 3)
    relative = rates.quarter_error() + slope * key_error / 4
    if not key.glides():
        if rates.law == 0:
            return progress * (relative + 3 * u)
        change = abs(rates.q(key_b) - rates.q(key_a))
        return progress * (relative + 12 * u + u * change)
    if rates.law == 0:
        change = abs(rates.step(key_b) - rates.step(key_a)) * (b - a)
        return progress * (relative + 2 * u) + 16 * u * change
    return progress * (relative + mpmath.mpf("14.25") * u + mpmath.mpf(2) ** -60)


type Level = tuple[mpmath.mpf | None, mpmath.mpf]


class Driven:
    """keptone-engine's envelope (MATH §4) driven by a moving rates' key, in exact arithmetic, with the bounds of the
    errors of keptone-engine's: its stage, its law, the progress at which its segment ends, what its wait has counted
    and its piece's progress so far."""

    def __init__(self, parameters: dict, settings: dict, offset: float) -> None:
        """An envelope resting at L4 at an offset."""
        self.parameters, self.settings = parameters, settings
        self.offset = exact(offset)
        self.stage, self.resting, self.held = 3, True, False
        to = target(parameters["levels"][3], self.offset)
        self.law = Law("still", to, (None, mpmath.mpf(0)), self.offset)
        self.end_progress: tuple[mpmath.mpf, mpmath.mpf] | None = None
        self.counted = (mpmath.mpf(0), mpmath.mpf(0))
        self.progress = (mpmath.mpf(0), mpmath.mpf(0))

    def rates(self) -> Rates:
        """The rates of its stage."""
        index = 2 if self.held else self.stage
        return Rates(
            self.parameters["rates"][index],
            self.parameters["scaling"],
            self.settings["clock"],
            self.settings["law"],
            self.settings["rate"],
        )

    def own(self) -> Level:
        """T at its piece's progress, with the error of its own part."""
        value, error = self.progress
        return self.law.level(value, error + ulps() * abs(value))

    def level(self) -> Level:
        """T at its piece's progress, with its error."""
        return total(self.own(), mpmath.mpf(0))

    def key_on(self) -> None:
        """A key-on: segment 0 from the level there."""
        self.begin(0, self.own())

    def key_off(self) -> None:
        """A key-off: segment 3 from the level there, but where segment 3 has begun."""
        if self.stage == 3:
            return
        self.begin(3, self.own())

    def begin(self, segment: int, start: Level) -> None:
        """Starts a segment from a level."""
        self.stage, self.held, self.resting = segment, False, False
        self.counted = (mpmath.mpf(0), mpmath.mpf(0))
        self.anchor(start)

    def anchor(self, start: Level) -> None:
        """Anchors the law from a level, and the segment's end, as scripts/envelope_references.py does."""
        u = ulps()
        index = 2 if self.held else self.stage
        to = target(self.parameters["levels"][index], self.offset)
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
        self.progress = (mpmath.mpf(0), mpmath.mpf(0))
        if self.held or self.resting:
            self.end_progress = None
            return
        rest = waited[0] - self.counted[0]
        rest_error = waited[1] + self.counted[1] + u * abs(rest)
        self.end_progress = (max(moved[0], rest), max(moved[1], rest_error))

    def finish(self) -> None:
        """Ends the segment where its progress reaches its end, and starts what follows."""
        if self.stage < 2:
            level = self.law.level(*self.end_progress)
            self.begin(self.stage + 1, level)
        elif self.stage == 2:
            self.held, self.end_progress = True, None
        else:
            self.resting, self.end_progress = True, None

    def drive(self, pieces: list[tuple], start: mpmath.mpf, ends: list[tuple[mpmath.mpf, mpmath.mpf]]) -> None:
        """Runs it over a sample's pieces of the key from the sample's start, recording each segment's end."""
        u = ulps()
        for offset, length, key, key_error in pieces:
            done = mpmath.mpf(0)
            while True:
                rates = self.rates()
                here = Key(key.key + key.slope * done, key.slope, 0.0, 0.0)
                parts = stretches(rates, here, length - done)
                progresses = [stretch_progress(rates, here, part) for part in parts]
                errors = [
                    stretch_error(rates, here, part, progress) + progress * slope_of(rates, part) * key_error / 4
                    for part, progress in zip(parts, progresses, strict=True)
                ]
                total = sum(progresses, mpmath.mpf(0))
                value, error = self.progress
                if self.end_progress is not None and value + total >= self.end_progress[0]:
                    left = self.end_progress[0] - value
                    t, index = reach(rates, here, parts, left)
                    rho = rates.step(here.at(t))
                    before = error + self.end_progress[1] + sum(errors[: index + 1], mpmath.mpf(0)) + u * left
                    instant = start + offset + done + t
                    instant_error = before / rho + 8 * u * abs(t) + u * abs(instant)
                    ends.append((instant, instant_error))
                    self.finish()
                    self.progress = (mpmath.mpf(0), self.rates().step(here.at(t)) * instant_error)
                    if self.held or self.resting:
                        self.progress = (value + left, error + before)
                    done += t
                    continue
                self.progress = (value + total, error + sum(errors, mpmath.mpf(0)))
                break


def slope_of(rates: Rates, part: tuple) -> mpmath.mpf:
    """q's slope in the key on a stretch, 0 where q holds still."""
    middle = (part[2] + part[3]) / 2
    return abs(rates.slope(middle)) if LOWEST < middle < HIGHEST else mpmath.mpf(0)


def key_pieces(
    pitch: peg_references.Envelope, sample: int, key: float
) -> list[tuple[mpmath.mpf, mpmath.mpf, Key, mpmath.mpf]]:
    """The pieces of k_R = k' + 12 P_EG over the sample from sample - 1 to sample, between the pitch envelope's
    corners, with the bound of the error of the key that keptone-engine takes on each: twelve times the pitch
    envelope's level's and slope's errors, its corners' instants' times its slope, and the key's rounding."""
    u = ulps()
    start, end = mpmath.mpf(sample - 1), mpmath.mpf(sample)
    t = start
    out = []
    while t < end:
        while (corner := pitch.end()) is not None and corner[0] <= t:
            pitch.next()
        level, level_error = pitch.level(t)
        corner = pitch.end()
        stop = min(end, corner[0]) if corner is not None and corner[0] > t else end
        moving = corner is not None and corner[0] > t
        step, step_error = pitch.step
        slope = (step if pitch.to[0] >= pitch.source[0] else -step) if moving else mpmath.mpf(0)
        value = exact(key) + 12 * level
        corner_error = corner[1] if corner is not None else mpmath.mpf(0)
        error = 12 * level_error + u * abs(value) + 12 * abs(slope) * (step_error + corner_error + u)
        out.append((t - start, stop - t, Key(value, 12 * slope, 0.0, 0.0), error))
        t = stop
    while (corner := pitch.end()) is not None and corner[0] <= end:
        pitch.next()
    return out

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the tunings of Scala's files for keptone-engine's tests.

    python3 scripts/tuning_references.py

Draws scales and keyboard mappings, some designed and the rest from SplitMix64 at a
fixed seed, writes each as the text of its file, and computes the tuning of
docs/MATH.md §2.1 from what the text says, in exact integers and fractions but for the
logarithms, which are mpmath's at 400 bits: the pitch of keys, whole, between two, without
a pitch of their own and beyond MIDI's; whether a note of a key sounds; the key of
12-TET's scale at a key's pitch (§2.6); the interval between two keys; the nearest key that
lies an interval from another (§7.3); and the period in keys. It writes
crates/keptone-engine/tests/data/tuning.txt, each value as a double-double with the bound
of the engine's error, from the rounding analysis that keptone-engine's tuning.rs gives
beside each function, at the exact values; every number is the 16 hexadecimal digits of
its binary64, and every text the hexadecimal digits of its bytes, so that the file is the
same every time.
"""

import sys
from collections.abc import Iterator
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

import mpmath

from binary64 import splitmix64, to_bits

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "tuning.txt"
SEED = 0x74756E696E67
RANDOM = 90
U = Fraction(1, 2**53)
# What the terms of second order may add to a bound.
MARGIN = 1 + Fraction(1, 2**40)
# Reading a number rounds it within u of itself, which moves its logarithm by log2(e) u.
READ = Fraction(145, 100)
# log2 is within 0.504 ulp of its value, at most 1.01u of it.
LOG = Fraction(101, 100)

HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/tuning_references.py with mpmath; do not edit.
# Each "tuning" line begins one: tuning.a4_hz, its period in keys, and the texts of its
# scale and of its mapping in hexadecimal, "-" where it has none. The lines after it:
#   pitch key, sounds key, measured key, octaves key keys, keys key octaves
# each with its value: 1 or 0 for "sounds", and else a double-double (high, low) and the
# bound of the engine's error. Every number is the binary64 bits in hexadecimal.
"""

Exact = Fraction | mpmath.mpf


def mp(value: Exact) -> mpmath.mpf:
    """An exact value at the working precision."""
    if isinstance(value, Fraction):
        return mpmath.mpf(value.numerator) / value.denominator
    return mpmath.mpf(value)


@dataclass(frozen=True)
class Pitch:
    """A pitch of a scale: its text, its value in octaves, and the bound of the engine's error in it."""

    text: str
    octaves: mpmath.mpf
    error: mpmath.mpf


def cents(text: str) -> Pitch:
    """A pitch in cents, a decimal with its period: read and divided by 1200, each within u."""
    octaves = mp(Fraction(text if text[-1] != "." else text + "0") / 1200)
    return Pitch(text, octaves, 2 * mp(U) * abs(octaves))


def ratio(numerator: int, denominator: int) -> Pitch:
    """A pitch as a ratio."""
    text = str(numerator) if denominator == 1 else f"{numerator}/{denominator}"
    octaves = mpmath.log(mpmath.mpf(numerator) / denominator, 2)
    return Pitch(text, octaves, mp(U) * (mp(READ) + mp(LOG) * abs(octaves)))


@dataclass(frozen=True)
class Mapping:
    """A keyboard mapping as its file says it."""

    size: int
    first: int
    last: int
    middle: int
    reference: int
    frequency: str
    octave: int
    entries: list[int | None] = field(default_factory=list)

    def text(self) -> str:
        """Its file's text."""
        head = [self.size, self.first, self.last, self.middle, self.reference, self.frequency, self.octave]
        entries = ["x" if entry is None else entry for entry in self.entries]
        return "! a mapping\n" + "".join(f"{value}\n" for value in head + entries)

    def degree(self, key: int, count: int) -> int | None:
        """The degree that a key plays of a scale of so many pitches, none where it is unmapped."""
        distance = key - self.middle
        if self.size == 0:
            return distance
        entry = distance % self.size
        if entry >= len(self.entries) or self.entries[entry] is None:
            return None
        return self.entries[entry] + (self.octave or count) * (distance // self.size)


LINEAR = Mapping(0, 0, 127, 60, 69, "440", 0)


@dataclass(frozen=True)
class Value:
    """An exact value and the bound of the engine's error in it."""

    exact: mpmath.mpf
    error: mpmath.mpf


class Tuning:
    """The tuning of MATH §2.1 that a scale and a mapping give, exactly, with the engine's bounds."""

    def __init__(self, a4: float, scale: list[Pitch] | None, mapping: Mapping | None) -> None:
        """Its keys from -1 to 128."""
        self.a4 = a4
        self.log_a4 = mpmath.log(mpmath.mpf(a4), 2)
        self.scale = scale
        self.mapping = mapping
        given = mapping or LINEAR
        steps = scale if scale is not None else [cents(f"{100 * step}.0") for step in range(1, 13)]
        self.count = len(steps)
        self.reference = given.reference
        self.period = given.size or max(self.count, 1)
        if mapping is None:
            anchor = Value(self.log_a4, mp(U) * mp(LOG) * abs(self.log_a4))
        else:
            log = mpmath.log(mp(Fraction(mapping.frequency)), 2)
            anchor = Value(log, mp(U) * (mp(READ) + mp(LOG) * abs(log)))
        start = given.degree(given.reference, self.count)
        if start is None:
            raise ValueError("a mapping whose reference key is unmapped")
        self.whole: dict[int, Value | None] = {}
        for key in range(-1, 129):
            if key < given.first or key > given.last:
                self.whole[key] = self.equal(Fraction(key))
                continue
            degree = given.degree(key, self.count)
            self.whole[key] = None if degree is None else self.scaled(steps, anchor, degree, start)

    def equal(self, key: Fraction) -> Value:
        """12-TET's pitch, with the bound of `TwelveTet::pitch`."""
        exact = self.log_a4 + mp((key - 69) / 12)
        bound = abs(exact) + mp(LOG) * abs(self.log_a4) + mp(abs(key - 69) / 6)
        return Value(exact, mp(U * MARGIN) * bound)

    def scaled(self, steps: list[Pitch], anchor: Value, degree: int, start: int) -> Value:
        """The pitch of a degree, the reference key's at the anchor."""
        if self.count == 0:
            return Value(anchor.exact, anchor.error + mp(U) * abs(anchor.exact))
        none = Pitch("", mpmath.mpf(0), mpmath.mpf(0))
        within = [none, *steps]
        (to, j), (of, r) = divmod(degree, self.count), divmod(start, self.count)
        periods = to - of
        difference = within[j].octaves - within[r].octaves
        interval = periods * steps[-1].octaves + difference
        exact = anchor.exact + interval
        error = anchor.error + abs(periods) * steps[-1].error + within[j].error + within[r].error
        rounding = abs(exact) + abs(interval) + abs(difference)
        if abs(periods) > 2**53:
            rounding += abs(periods * steps[-1].octaves)
        return Value(exact, (error + mp(U) * rounding) * mp(MARGIN))

    def around(self, key: Fraction) -> tuple[int, int]:
        """The whole keys with a pitch on either side of a key from -1 to 128, the same one where it is one."""
        below = above = key.numerator // key.denominator
        above += key != below
        while self.whole[below] is None:
            below -= 1
        while self.whole[above] is None:
            above += 1
        return below, above

    def pitch(self, key: Fraction) -> Value:
        """The pitch of a key."""
        if key <= -1 or key >= 128:
            return self.equal(key)
        below, above = self.around(key)
        low, high = self.whole[below], self.whole[above]
        if below == above:
            return low
        part = mp(Fraction(key - below, above - below))
        exact = low.exact + part * (high.exact - low.exact)
        largest = max(abs(low.exact), abs(high.exact))
        return Value(exact, max(low.error, high.error) + 8 * mp(U * MARGIN) * largest)

    def sounds(self, key: Fraction) -> bool:
        """Whether a note of a key sounds: but where it is whole and has no pitch."""
        return key.denominator != 1 or not 0 <= key <= 127 or self.whole[int(key)] is not None

    def measured(self, key: Fraction) -> Value:
        """The key of 12-TET's scale at a key's pitch."""
        here, there = self.pitch(key), self.pitch(Fraction(self.reference))
        interval = here.exact - there.exact
        exact = self.reference + 12 * interval
        return Value(exact, 12 * (here.error + there.error) + mp(U * MARGIN) * (12 * abs(interval) + abs(exact)))

    def octaves(self, key: Fraction, keys: Fraction) -> Value:
        """The interval from a key to the one that lies some keys from it."""
        here, there = self.pitch(key), self.pitch(key + keys)
        exact = there.exact - here.exact
        return Value(exact, here.error + there.error + mp(U * MARGIN) * abs(exact))

    def keys(self, key: Fraction, octaves: Fraction) -> Value | None:
        """How many keys from a key the nearest lies on the side of an interval that has its pitch.

        None where the pitch lies so near one at which the search turns, at a whole key or at the
        start, that a rounding could choose another cell.
        """
        start = self.pitch(key)
        goal = start.exact + mp(octaves)
        wanted = start.error + mp(U * MARGIN) * abs(goal)
        up = octaves > 0
        position, pitch = key, start
        while True:
            whole = position.numerator // position.denominator
            step = whole + 1 if up else -((-position.numerator) // position.denominator) - 1
            next_key = Fraction(max(step, -1) if up else min(step, 128))
            if not -1 <= next_key <= 128:
                exact = 69 + 12 * (goal - self.log_a4)
                error = abs(exact) + 12 * abs(goal - self.log_a4) + 12 * mp(LOG) * abs(self.log_a4)
                error = 12 * wanted + mp(U * MARGIN) * (error + abs(exact - mp(key)))
                return Value(exact - mp(key), error)
            there = self.pitch(next_key)
            errors = 2 * (wanted + pitch.error + there.error) + 8 * mp(U) * max(abs(pitch.exact), abs(there.exact))
            if abs(there.exact - goal) < 4 * errors or abs(pitch.exact - goal) < 4 * errors:
                return None
            if (there.exact > goal) == up:
                slope = (there.exact - pitch.exact) / mp(next_key - position)
                exact = mp(position) + (goal - pitch.exact) / slope
                rounding = abs(exact) + abs(exact - mp(key)) + mp(abs(position)) + 4 * mp(next_key - position)
                return Value(exact - mp(key), errors / abs(slope) + mp(U * MARGIN) * abs(rounding))
            position, pitch = next_key, there


class Draws:
    """Draws of SplitMix64."""

    def __init__(self, seed: int) -> None:
        """A generator from its seed."""
        self.outputs = splitmix64(seed)

    def below(self, bound: int) -> int:
        """A draw from 0 to bound - 1."""
        return next(self.outputs) % bound

    def between(self, low: int, high: int) -> int:
        """A draw from low to high."""
        return low + self.below(high - low + 1)

    def digits(self, count: int) -> str:
        """So many decimal digits."""
        return "".join(str(self.below(10)) for _ in range(count))

    def pitch(self) -> Pitch:
        """A pitch of a scale, in cents or a ratio, near an octave's or far from it."""
        kind = self.below(8)
        if kind < 3:
            return cents(f"{self.between(0, 1300)}.{self.digits(self.below(20))}")
        if kind == 3:
            return cents(f"-{self.between(0, 5000)}.{self.digits(self.below(6))}")
        if kind == 4:
            return ratio(int("1" + self.digits(self.below(40))), int("1" + self.digits(self.below(40))))
        return ratio(self.between(1, 64), self.between(1, 48))

    def scale(self) -> list[Pitch] | None:
        """A scale of up to some thirty pitches, or none."""
        if self.below(8) == 0:
            return None
        return [self.pitch() for _ in range(self.below(32) if self.below(3) else self.between(5, 13))]

    def mapping(self) -> Mapping | None:
        """A mapping, linear or of a pattern whose entries may be any degree or none, or none."""
        if self.below(4) == 0:
            return None
        first, last = sorted((self.below(128), self.below(128)))
        if self.below(2):
            first, last = 0, 127
        middle, reference = self.below(128), self.below(128)
        frequency = f"{self.between(1, 2000)}.{self.digits(self.below(12))}"
        if self.below(3) == 0:
            return Mapping(0, first, last, middle, reference, frequency, self.below(20))
        size = self.between(1, 24)
        entries: list[int | None] = []
        for index in range(size if self.below(3) else self.below(size + 1)):
            kind = self.below(8)
            if kind < 2:
                entries.append(None)
            elif kind == 2:
                entries.append(self.between(-60, 60) * (10**20 if self.below(8) == 0 else 1))
            else:
                entries.append(index)
        octave = self.between(-30, 40) if self.below(2) else 0
        mapping = Mapping(size, first, last, middle, reference, frequency, octave, entries)
        # A mapping that leaves its reference key unmapped is refused as it is read.
        return mapping if mapping.degree(reference, 12) is not None else self.mapping()


def designed() -> Iterator[tuple[float, list[Pitch] | None, Mapping | None]]:
    """The tunings that the laws of MATH §2.1 single out."""
    just = [ratio(9, 8), ratio(5, 4), ratio(4, 3), ratio(3, 2), ratio(5, 3), ratio(15, 8), ratio(2, 1)]
    whites = [0, None, 1, None, 2, 3, None, 4, None, 5, None, 6]
    yield 440.0, just, Mapping(12, 0, 127, 60, 69, "440.0", 7, whites)
    yield 440.0, just, None
    yield 442.0, [cents(f"{100 * step}.") for step in range(1, 13)], None
    yield 415.0, None, Mapping(12, 21, 108, 60, 60, "261.6255653", 12, list(range(12)))
    # A scale of no pitch, one of a single pitch, and one whose period falls.
    yield 440.0, [], None
    yield 440.0, [ratio(3, 2)], Mapping(0, 10, 117, 60, 64, "300", 0)
    yield 432.0, [cents("700.0"), cents("-100.5")], None
    # A pattern that leaves most of its keys, those at its ends among them, unmapped.
    yield 440.0, just, Mapping(24, 0, 127, 64, 64, "333.", 7, [0, *[None] * 22, 5])
    # Keys that share one pitch, and a formal octave that turns the keyboard round.
    yield 440.0, just, Mapping(5, 0, 127, 60, 60, "260", -7, [0, 0, 0, 4, 2])


def tunings() -> Iterator[tuple[float, list[Pitch] | None, Mapping | None]]:
    """The designed tunings and the drawn ones."""
    yield from designed()
    draws = Draws(SEED)
    for _ in range(RANDOM):
        scale, mapping = draws.scale(), draws.mapping()
        a4 = 440.0 if draws.below(2) else 380.0 + draws.below(1 << 20) / (1 << 14)
        if scale is not None or mapping is not None:
            yield a4, scale, mapping


def fields(*numbers: Fraction | int) -> str:
    """Exact numbers of binary64's as its bits."""
    return " ".join(f"{to_bits(float(number)):016x}" for number in numbers)


def answer(value: Value) -> str:
    """A value as a double-double and its bound."""
    high = float(value.exact)
    low = float(value.exact - mpmath.mpf(high))
    return f"{to_bits(high):016x} {to_bits(low):016x} {to_bits(float(value.error)):016x}"


def text(content: str | None) -> str:
    """A file's text in hexadecimal, or none."""
    return "-" if content is None else content.encode().hex()


def lines(draws: Draws, tuning: Tuning) -> Iterator[str]:
    """The lines of one tuning."""
    scale = None
    if tuning.scale is not None:
        scale = f"a scale\n{len(tuning.scale)}\n" + "".join(f"{pitch.text}\n" for pitch in tuning.scale)
    mapping = None if tuning.mapping is None else tuning.mapping.text()
    yield f"tuning {fields(Fraction(tuning.a4), tuning.period)} {text(scale)} {text(mapping)}"

    def real() -> Fraction:
        """A key on a grid on which the sums below are exact, some beyond MIDI's."""
        return Fraction(draws.between(-12 << 20, 140 << 20), 1 << 20)

    ends = [-2, -1, 0, 127, 128, 129, tuning.reference]
    whole = [Fraction(key) for key in [*ends, *(draws.below(128) for _ in range(17))]]
    for key in [*whole, *(real() for _ in range(12))]:
        yield f"pitch {fields(key)} {answer(tuning.pitch(key))}"
        yield f"sounds {fields(key)} {int(tuning.sounds(key))}"
    for key in [*whole[5:12], *(real() for _ in range(3))]:
        yield f"measured {fields(key)} {answer(tuning.measured(key))}"
    for _ in range(8):
        key = Fraction(draws.below(128)) if draws.below(2) else real()
        keys = Fraction(draws.between(-40, 40)) if draws.below(2) else real() - 64
        yield f"octaves {fields(key, keys)} {answer(tuning.octaves(key, keys))}"
    for _ in range(12):
        key = Fraction(draws.below(128)) if draws.below(2) else real()
        octaves = Fraction(draws.between(-6 << 20, 6 << 20), 1 << (20 + draws.below(12)))
        found = tuning.keys(key, octaves) if octaves else None
        if found is not None:
            yield f"keys {fields(key, octaves)} {answer(found)}"


def main() -> None:
    """Write the file."""
    mpmath.mp.prec = 400
    draws = Draws(SEED + 1)
    count = 0
    with OUTPUT.open("w", encoding="utf-8") as file:
        file.write(HEADER)
        for a4, scale, mapping in tunings():
            for line in lines(draws, Tuning(a4, scale, mapping)):
                file.write(line + "\n")
                count += 1
    sys.stdout.write(f"{count} lines\n")


if __name__ == "__main__":
    main()

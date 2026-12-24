#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of notes that go through the keys of a tuning, for keptone-engine's
tests.

    python3 scripts/keyed_references.py

Under `tuning.modulation = keys` (docs/MATH.md §2.1) the bend, the per-note pitch and the
portamento are keys added to a note before its tuning. A scenario is a tuning of Scala's
files, whose laws scripts/tuning_references.py takes, and a note of a whole key that glides to
it from another (§7.3), while its bend, through the steps of a STEP in some of them (§2.4),
and its own pitch go in lines from one value to the next over a time (§7.1). With mpmath, at
the binary64 inputs, it computes at samples the pitch of an operator in the ratio mode, the
tuning's at the note's key there, and of one in the fixed mode, 100 Hz moved by the interval
between the note's own key and that to which the bend and the per-note pitch take it (§2.3);
and the turns of each one's phase since the note's start, the integral of its frequency
(§2.5): between the instants at which a line starts, ends or steps, at which the glide
arrives, and at which the note's key passes a whole one, found by bisection on either side of
where it turns, in closed form where the pitch is a line, and elsewhere by mpmath's quadrature.

Its inputs are drawn from SplitMix64 with a fixed seed. It writes
crates/keptone-engine/tests/data/keyed.txt, every number as the 16 hexadecimal digits of its
binary64, so that the file is the same every time.
"""

import itertools
import math
import sys
from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

import mpmath

import control_references as control
import tuning_references as tunings
from binary64 import to_bits
from portamento_references import kappa
from tuning_references import Draws, Mapping, Pitch, Tuning, cents, mp

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "keyed.txt"
SEED = 0x6B65796564
SCENARIOS = 60
INSTANTS = 10
# How far beyond its target a glide's asymptote lies, in keys (MATH §7.3).
BEYOND = 3
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/keyed_references.py with mpmath; do not edit.
# Every number the binary64 bits in hexadecimal. A scenario's lines, in the order of its time:
#   note a4, the scale's and the mapping's texts in hexadecimal or -, then the engine's rate,
#     control.glide_s, the key, the one that it glides from, TIME, RANGE, STEP and its start's
#     sample
#   bend n x | own n keys, the bend's position and the note's own pitch from a sample on
#   at n, then of the operator in the ratio mode and of the one in the fixed mode the pitch as a
#     double-double, the phase's part of a turn as one, and its turns since the start
"""

# A way that rests at 0 from long before the first sample on.
REST = (-(1 << 40), Fraction(0), Fraction(0))

type Law = Callable[[mpmath.mpf], mpmath.mpf]


@dataclass
class Way:
    """What an event gives another value, which it reaches in a line over so many samples."""

    length: Fraction
    # Each event's sample, the value there and where it goes, 0 before the first.
    turns: list[tuple[int, Fraction, Fraction]] = field(default_factory=lambda: [REST])

    def turn(self, sample: int, value: float) -> None:
        """Turns it toward a value from a sample on, where that is another than it goes to."""
        if Fraction(value) != self.turns[-1][2]:
            self.turns.append((sample, self.at(Fraction(sample)), Fraction(value)))

    def on(self, instant: Fraction) -> tuple[int, Fraction, Fraction]:
        """The event whose line holds from an instant on."""
        return next(turn for turn in reversed(self.turns) if turn[0] <= instant)

    def at(self, instant: Fraction) -> Fraction:
        """Its value at an instant."""
        sample, before, after = self.on(instant)
        gone = min((instant - sample) / self.length, Fraction(1))
        return before + (after - before) * gone

    def slope(self, instant: Fraction) -> Fraction:
        """Its slope a sample from an instant on."""
        sample, before, after = self.on(instant)
        return (after - before) / self.length if instant < sample + self.length else Fraction(0)

    def corners(self) -> Iterator[Fraction]:
        """Where its lines start and end."""
        for sample, _, _ in self.turns[1:]:
            yield Fraction(sample)
            yield sample + self.length


@dataclass
class Note:
    """A note that goes through the keys of a tuning."""

    tuning: Tuning
    rate: float
    glide_s: float
    key: int
    before: int
    time: float
    bend_range: float
    bend_step: int
    start: int
    bend: Way
    own: Way

    def bent(self, position: Fraction) -> Fraction:
        """k_bend of MATH §2.4."""
        return control.bend_at(position, Fraction(self.bend_range), self.bend_step)

    def steps(self) -> Iterator[Fraction]:
        """The instants at which the bend passes a step of its STEP."""
        if self.bend_step == 0:
            return
        most = 12 // self.bend_step
        for index, (sample, before, after) in enumerate(self.bend.turns[1:], start=1):
            until = Fraction(self.bend.turns[index + 1][0]) if index + 1 < len(self.bend.turns) else None
            for count in range(-most, most + 1):
                position = Fraction(count) / (most + Fraction(1, 2))
                if count and before != after and min(before, after) < position < max(before, after):
                    instant = sample + self.bend.length * (position - before) / (after - before)
                    if until is None or instant < until:
                        yield instant

    def moved(self, instant: Fraction) -> tuple[Fraction, Fraction]:
        """The keys that the bend and its own pitch add from an instant on, and their slope."""
        # A step holds from its instant on: its side is told by the line's middle after it.
        position, rise = self.bend.at(instant), self.bend.slope(instant)
        after = position + rise * Fraction(1, 1 << 200)
        if self.bend_step:
            keys, slope = self.bent(after), Fraction(0)
        else:
            keys, slope = self.bent(position), Fraction(self.bend_range) * rise
        return keys + self.own.at(instant), slope + self.own.slope(instant)

    def arrival(self) -> mpmath.mpf:
        """The samples from its start to where its glide arrives."""
        distance = abs(self.before - self.key)
        return mpmath.log(1 + mpmath.mpf(distance) / BEYOND) / self.fall()

    def fall(self) -> mpmath.mpf:
        """rho = 4 kappa over the rate."""
        return 4 * kappa(self.time) / mp(Fraction(self.rate))


@dataclass(frozen=True)
class Line:
    """A note's key that moves in a line from an instant on."""

    key: mpmath.mpf
    slope: mpmath.mpf
    begun: mpmath.mpf

    def __call__(self, at: mpmath.mpf) -> mpmath.mpf:
        """The key at an instant."""
        return self.key + self.slope * (at - self.begun)

    def turn(self) -> mpmath.mpf | None:
        """None, as it goes one way."""


@dataclass(frozen=True)
class Glide:
    """Such a key with what is left there of a glide beside it, from the glide's start on."""

    line: Line
    offset: mpmath.mpf
    fall: mpmath.mpf
    start: mpmath.mpf

    def left(self, at: mpmath.mpf) -> mpmath.mpf:
        """The keys left to its target: ((|d| + 3) e^(-rho t) - 3) with d's sign, down to 0."""
        gone = (abs(self.offset) + BEYOND) * mpmath.exp(-self.fall * (at - self.start)) - BEYOND
        return mpmath.sign(self.offset) * max(gone, 0)

    def __call__(self, at: mpmath.mpf) -> mpmath.mpf:
        """The key at an instant."""
        return self.line(at) + self.left(at)

    def turn(self) -> mpmath.mpf | None:
        """Where the line's slope is what the glide falls by, if it is anywhere."""
        share = self.line.slope / (self.fall * (abs(self.offset) + BEYOND) * mpmath.sign(self.offset))
        return self.start - mpmath.log(share) / self.fall if share > 0 else None


def pitch(tuning: Tuning, key: mpmath.mpf) -> mpmath.mpf:
    """The tuning's pitch at a key that need not be rational."""
    if key <= -1 or key >= 128:
        return tuning.log_a4 + (key - 69) / 12
    low = int(mpmath.floor(key))
    here, there = tuning.pitch(Fraction(low)).exact, tuning.pitch(Fraction(low + 1)).exact
    return here + (there - here) * (key - low)


def bisected(law: Law, target: int, low: mpmath.mpf, high: mpmath.mpf) -> mpmath.mpf:
    """Where a law that goes one way between two instants reaches a target there."""
    rising = law(high) > law(low)
    for _ in range(mpmath.mp.prec):
        middle = (low + high) / 2
        if (law(middle) < target) == rising:
            low = middle
        else:
            high = middle
    return (low + high) / 2


def crossings(law: Line | Glide, start: mpmath.mpf, end: mpmath.mpf) -> list[mpmath.mpf]:
    """Where a key passes whole ones between two instants, and turns between them, if it does."""
    turn = law.turn()
    stops = [start, end] if turn is None or not start < turn < end else [start, turn, end]
    found = stops[1:-1]
    for low, high in itertools.pairwise(stops):
        first, last = sorted((law(low), law(high)))
        for whole in range(max(math.floor(first) + 1, -1), min(math.ceil(last), 129)):
            found.append(bisected(law, whole, low, high))
    return sorted(found)


def integral(tuning: Tuning, law: Line | Glide, start: mpmath.mpf, end: mpmath.mpf) -> mpmath.mpf:
    """The integral of 2^p between two instants between which the key passes no whole one: in
    closed form where it moves in a line."""
    if isinstance(law, Glide):
        return mpmath.quad(lambda at: mpmath.power(2, pitch(tuning, law(at))), [start, end])
    low = pitch(tuning, law(start))
    rise = (pitch(tuning, law(end)) - low) * mpmath.ln(2)
    mean = mpmath.expm1(rise) / rise if rise else mpmath.mpf(1)
    return mpmath.power(2, low) * mean * (end - start)


def turned(tuning: Tuning, law: Line | Glide, start: mpmath.mpf, end: mpmath.mpf) -> mpmath.mpf:
    """The integral of 2^p between two instants."""
    stops = [start, *crossings(law, start, end), end]
    parts = [integral(tuning, law, a, b) for a, b in itertools.pairwise(stops) if b > a]
    return sum(parts, mpmath.mpf(0))


def phases(note: Note, instants: list[int]) -> Iterator[tuple[int, list[tuple[mpmath.mpf, mpmath.mpf]]]]:
    """At each instant the pitch and the turns since the start of the two operators."""
    start, arrival = mpmath.mpf(note.start), note.start + note.arrival()
    offset, fall = mpmath.mpf(note.before - note.key), note.fall()
    # 100 Hz at the note's own key.
    fixed = mpmath.log(100, 2) - pitch(note.tuning, mpmath.mpf(note.key))
    corners = [*note.bend.corners(), *note.own.corners(), *note.steps(), *(Fraction(n) for n in instants)]
    totals = [mpmath.mpf(0), mpmath.mpf(0)]
    begun = Fraction(note.start)
    for corner in sorted({corner for corner in corners if note.start < corner <= instants[-1]}):
        keys, slope = note.moved(begun)
        line = Line(note.key + mp(keys), mp(slope), mp(begun))
        glide = Glide(line, offset, fall, start) if offset else line
        # A glide goes up to its arrival, and the line on from there.
        middle = min(max(arrival, mp(begun)), mp(corner)) if offset else mp(begun)
        ratio = turned(note.tuning, glide, mp(begun), middle) + turned(note.tuning, line, middle, mp(corner))
        rate = mp(Fraction(note.rate))
        totals[0] += ratio / rate
        totals[1] += mpmath.power(2, fixed) * turned(note.tuning, line, mp(begun), mp(corner)) / rate
        begun = corner
        if corner.denominator == 1 and int(corner) in instants:
            keys, _ = note.moved(corner)
            line = Line(note.key + mp(keys), mpmath.mpf(0), mp(corner))
            at = line(mp(corner))
            there = at + Glide(line, offset, fall, start).left(mp(corner)) if offset else at
            pitches = [pitch(note.tuning, there), fixed + pitch(note.tuning, at)]
            yield int(corner), list(zip(pitches, totals, strict=True))


def draw_tuning(draws: Draws, place: int) -> Tuning:
    """A tuning whose keys lie within some octaves: the designed ones of the tunings' script but
    for its extremes, or twelve steps near the equal ones, whose keys differ in width and
    of which some fall."""
    just = list(tunings.designed())
    if place % 5 == 0:
        return Tuning(*just[[0, 1, 2, 3, 7][place // 5 % 5]])
    steps: list[Pitch] = []
    for step in range(1, 13):
        off = 0 if step == 12 else draws.between(-90, 90)
        steps.append(cents(f"{100 * step + off}.{draws.digits(6)}" if step < 12 else "1200.0"))
    pattern: list[int | None] = [None if draws.below(6) == 0 and entry != 9 else entry for entry in range(12)]
    mapping = Mapping(12, 0, 127, 60, 69, "440.0", 12, pattern) if draws.below(2) else None
    return Tuning(440.0, steps, mapping)


def draw_note(draws: Draws, place: int) -> tuple[Note, list[tuple[int, str, float]]]:
    """A note of drawn keys and ways, and its events."""

    def pick(choices: list[float]) -> float:
        return choices[draws.below(len(choices))]

    tuning = draw_tuning(draws, place)
    rate, glide_s = pick([44_100.0, 48_000.0, 96_000.0]), pick([0.01, 0.002, 0.03, 0.0005])
    length = Fraction(glide_s) * Fraction(rate)
    keys = [key for key in range(48, 85) if tuning.whole[key] is not None]
    note = Note(
        tuning=tuning,
        rate=rate,
        glide_s=glide_s,
        key=keys[draws.below(len(keys))],
        before=keys[draws.below(len(keys))],
        time=pick([1.0, 15.0, 30.0, 45.5]),
        bend_range=pick([2.0, 7.0, 12.0]),
        bend_step=int(pick([0.0, 0.0, 1.0, 5.0])),
        start=100 + draws.below(50),
        bend=Way(length),
        own=Way(length),
    )
    events = []
    at = 20
    while at < 3000:
        if draws.below(2) or at <= note.start:
            value = pick([1.0, -1.0, draws.between(-1000, 1000) / 1024])
            note.bend.turn(at, value)
            events.append((at, "bend", value))
        else:
            value = pick([3.0, -2.0, draws.between(-5000, 5000) / 1024])
            note.own.turn(at, value)
            events.append((at, "own", value))
        at += 1 + draws.below(700)
    return note, events


def lines(draws: Draws, place: int) -> Iterator[str]:
    """A scenario's lines."""
    note, events = draw_note(draws, place)
    tuning = note.tuning
    scale = None
    if tuning.scale is not None:
        scale = f"a scale\n{len(tuning.scale)}\n" + "".join(f"{pitch.text}\n" for pitch in tuning.scale)
    mapping = None if tuning.mapping is None else tuning.mapping.text()
    numbers = [note.rate, note.glide_s, note.key, note.before, note.time, note.bend_range, note.bend_step, note.start]
    head = " ".join(f"{to_bits(float(number)):016x}" for number in numbers)
    yield f"note {to_bits(tuning.a4):016x} {tunings.text(scale)} {tunings.text(mapping)} {head}"
    instants = sorted({note.start + 1 + draws.below(3200) for _ in range(INSTANTS)})
    after = [(n, 1, f"at {n} {shown(values)}") for n, values in phases(note, instants)]
    before = [(n, 0, f"{name} {n} {to_bits(value):016x}") for n, name, value in events]
    for _, _, line in sorted(before + after):
        yield line


def shown(values: list[tuple[mpmath.mpf, mpmath.mpf]]) -> str:
    """The pitches and the phases of an instant's line."""
    words: list[float] = []
    for level, turns in values:
        part = turns - mpmath.floor(turns)
        for number in (level, part):
            words += [float(number), float(number - mpmath.mpf(float(number)))]
        words.append(float(turns))
    return " ".join(f"{to_bits(word):016x}" for word in words)


def main() -> None:
    """Write the file."""
    mpmath.mp.prec = 160
    draws = Draws(SEED)
    count = 0
    with OUTPUT.open("w", encoding="utf-8") as file:
        file.write(HEADER)
        for place in range(SCENARIOS):
            for line in lines(draws, place):
                file.write(line + "\n")
                count += 1
    sys.stdout.write(f"{count} lines\n")


if __name__ == "__main__":
    main()

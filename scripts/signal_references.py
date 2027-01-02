#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of a part's output, for keptone-engine's tests.

    python3 scripts/signal_references.py [<scenario>...]

Runs scenarios of a part and its input, its events at any samples, and computes the output at samples drawn at random:
the integral of the signal times the output's kernel (docs/MATH.md §11.1). The signal is computed as the laws of
MATH §2 to §9, §13.3 and §14 have it in continuous time, by itself and not as keptone-engine computes it: time goes in
steps of 32 Gauss-Legendre nodes, over each of which every law is taken at the nodes, a phase or an envelope's progress
is the integral of the polynomial through them, and what a loop feeds back late solves its equation at all of them at
once. A step ends where a law gives way to another, at an instant known beforehand or found by halving, and is itself
halved until the last terms of the polynomial of everything in it lie below 10^-17 of the first, or below what the
roundings of an envelope's progress and of a loop's gain near 1 leave there.

The numbers are x86-64's of 64 bits of precision, 2^11 times as fine as binary64's; the laws' constants come exactly
from the scripts of the laws' own references. A scenario is run thirteen times at once, with each operator's pitch and
each one's level moved by 2^-40 of an octave in turn: what that does to an output, times the roundings that
keptone-engine's pitches and levels may have, eight of numbers of up to 16 octaves, is the bound of its error, with
2^-47 of the carriers' gains beside it for its panels, its lag and its kernel. Where a segment waits that has moved by
less than a step, whose wait takes those steps 480 times into its progress (MATH §4.4), the scenario is run once more
with them off by 2^-24 of one, and the bound takes in what that does, for as many roundings of a level.

It writes crates/keptone-engine/tests/data/signal.txt, every number as the 16 hexadecimal digits of its binary64, so
that the file is the same every time; or, given scenarios' names, prints their lines.
"""

import bisect
import itertools
import math
import sys
from collections.abc import Callable, Iterator
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass, field
from fractions import Fraction
from functools import cache
from pathlib import Path
from typing import NamedTuple

import mpmath
import numpy as np

import eg_references
import level_references
from binary64 import splitmix64, to_bits
from control_references import amplitude_sensitivity, depth, pitch_sensitivity
from lfo_references import frequency, sample_hold, stages, streams
from lfo_references import value as drawn_value
from peg_references import level as pitch_level
from peg_references import speed as pitch_speed
from pitch_references import FIXED_DETUNE_STEP
from stretch_references import read_algorithms

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "signal.txt"
SEED = 0x7369676E616C
RATES = (44100, 48000, 96000)
HIGH_RATES = (384000, 768000)
CHECKS = 20
# How many operators a voice has, and the setting that says how many are played.
OPERATORS = 6
PLAYED = "graph.operators"
NODES = 32
MOVED = 2.0**-40
ROUNDINGS = 8 * 16 * 2.0**-53
SLIP = 2.0**-24
SMALL = 2.0**-47
# A gain below which nothing of an operator is looked at.
NOTHING = 2.0**-200

Real = np.longdouble
type Array = np.ndarray
TAIL = 1e-17
LEAST = Real(2.0**-40)
# The longest step, over which the rule still integrates the kernel's sine beside the signal.
LONGEST = Real(8)
NEVER = Real("inf")
# The shares of a stretch at which a corner is looked for in it at once.
SHARES = np.arange(1, 32, dtype=Real) / 32
LIMIT = Fraction(255, 256)

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/signal_references.py; do not edit.
# Every number but a sample or a choice is the binary64 bits in hexadecimal:
#   scenario name rate samples: a part of VOICE INIT, but for
#   setting name choice or count, or setting name =number: a setting,
#   with name number: a parameter of the part,
#   graph modulations / feedback edges / carriers: a graph of the part's own in its algorithm's place,
#   patch: the part again, but for the lines that follow, which an event brings in,
#   event sample kind numbers: its input,
#   output sample value bound: the output that stands for an instant, a latency after it, as the
#     binary64 nearest to its exact value, and the bound of keptone-engine's error
"""


@cache
def real(value: float | Fraction | mpmath.mpf) -> Real:
    """A number to 64 bits."""
    if isinstance(value, Real):
        return value
    if isinstance(value, Fraction):
        value = mpmath.mpf(value.numerator) / value.denominator
    return Real(mpmath.nstr(mpmath.mpf(value), 25))


def rule() -> tuple[Array, Array, Array, Array, Array]:
    """The Gauss-Legendre rule's nodes and weights; the integrals from -1 to each node of the polynomials that are 1 at
    one node and 0 at the others; those polynomials at 1; and what gives the Legendre coefficients of the polynomial
    through values at the nodes."""
    with mpmath.workdps(40):
        found = []
        for i in range(NODES):
            x = mpmath.cos(mpmath.pi * (i + mpmath.mpf(3) / 4) / (NODES + mpmath.mpf(1) / 2))
            for _ in range(8):
                p, q = mpmath.legendre(NODES, x), mpmath.legendre(NODES - 1, x)
                x -= p * (x * x - 1) / (NODES * (x * p - q))
            found.append(x)
        nodes = sorted(found)
        table = [[mpmath.legendre(n, x) for n in range(NODES + 1)] for x in nodes]
        weights = [2 * (1 - x * x) / (NODES * p[NODES - 1]) ** 2 for x, p in zip(nodes, table, strict=True)]
        terms = [
            [(2 * n + 1) / mpmath.mpf(2) * w * p[n] for w, p in zip(weights, table, strict=True)] for n in range(NODES)
        ]

        def integral(n: int, p: list) -> mpmath.mpf:
            return p[1] + 1 if n == 0 else (p[n + 1] - p[n - 1]) / (2 * n + 1)

        until = [[mpmath.fsum(terms[n][j] * integral(n, p) for n in range(NODES)) for j in range(NODES)] for p in table]
        last = [mpmath.fsum(terms[n][j] for n in range(NODES)) for j in range(NODES)]
    each = np.vectorize(real, otypes=[Real])
    return tuple(each(np.array(part, dtype=object)) for part in (nodes, weights, until, last, terms))


mpmath.mp.prec = 200
X, W, UNTIL, LAST, TERMS = rule()
TAU = real(2 * mpmath.pi)
LOG2_10 = real(mpmath.log(10, 2))
# The law of the ratio mode's detune (MATH §2.2).
DETUNE = (real(Fraction(209, 70000)), real(Fraction(-396, 1000)))


def tail(values: Array, sizes: Array | float = 0) -> float:
    """How large the last four Legendre coefficients of functions given at the nodes are beside their largest, or beside
    the sizes that they can have, the most of all of them."""
    terms = np.abs(values @ TERMS.T)
    most = np.maximum(terms.max(axis=-1), sizes)
    share = terms[..., -4:].max(axis=-1) / np.where(most > 0, most, 1)
    return float(share.max())


def legendre(x: Real) -> list[Real]:
    """The Legendre polynomials at a point, up to the order of the rule."""
    found = [Real(1), x]
    for n in range(1, NODES):
        found.append(((2 * n + 1) * x * found[n] - n * found[n - 1]) / (n + 1))
    return found


def halved(holds: Callable[[Real], bool], low: Real, high: Real) -> Real:
    """The least number between two, from above, at which something holds that holds at the second alone."""
    for _ in range(80):
        middle = (low + high) / 2
        if not low < middle < high:
            break
        low, high = (low, middle) if holds(middle) else (middle, high)
    return high


def between(keys: Array, at: Callable[[int], Real]) -> Array:
    """A law of whole keys at any, in lines between them (MATH §0.6)."""
    place = np.floor(keys)
    if (place == place[0]).all():
        below, above = (at(int(place[0]) + side) for side in (0, 1))
        return below + (above - below) * (keys - place)
    whole, which = np.unique(place, return_inverse=True)
    below, above = (np.array([at(int(key) + side) for key in whole], dtype=Real)[which] for side in (0, 1))
    return below + (above - below) * (keys - place)


@cache
def depth_at(step: int) -> Real:
    """A depth at a whole step (MATH §7.1)."""
    return real(depth(step))


@cache
def curve_at(step: int) -> Real:
    """s(L) at a whole level (MATH §3.1)."""
    return real(level_references.curve(Fraction(step)))


@cache
def group_at(key: int) -> Real:
    """The group of a whole key (MATH §3.2)."""
    return Real(level_references.group_at(key))


@cache
def scaling_at(curve: int, distance: int, given: int) -> Real:
    """The scaling of a side's curve at a whole distance and a whole depth (MATH §3.2). The curves are in the order of
    their steps: -LIN, -EXP, +EXP, +LIN."""
    most = min(127, level_references.unbounded(level_references.scaling_curve(curve, abs(distance)), given))
    return Real(most if curve >= 2 else -most)


@cache
def velocity_at(sensitivity: int, velocity: int) -> Real:
    """V at a whole sensitivity and a whole velocity (MATH §3.2)."""
    return real(level_references.velocity_at(sensitivity, velocity))


@cache
def pace_at(rate: int, scaling: int, key: int) -> Real:
    """q at a whole rate, rate scaling and key (MATH §4.1), which a rate beyond its scale takes past 63 (§0.7)."""
    whole, on_scale = (eg_references.unbounded(each, scaling, key) for each in (rate, min(rate, 99)))
    return Real(min(63, on_scale) + whole - on_scale)


@cache
def target_at(level: int) -> Real:
    """E(L) - 4256 at a whole level from 1 on (MATH §3.3)."""
    return real(level_references.envelope(float(level)) - 4256)


@cache
def pitch_level_at(level: int) -> Real:
    """The pitch envelope's level at a whole one, in octaves (MATH §5)."""
    return real(pitch_level(float(level)))


@cache
def pitch_speed_at(rate: int) -> Real:
    """Its speed at a whole rate, in octaves a second (MATH §5)."""
    return real(pitch_speed(float(rate)))


@cache
def swings_at(step: int) -> Real:
    """sigma at a whole PMS (MATH §2.4)."""
    return real(pitch_sensitivity(step))


@cache
def lowers_at(step: int) -> Real:
    """A_max/8 alpha at a whole AMS, A_max at its default (MATH §7.2)."""
    return real(256 * amplitude_sensitivity(step))


@cache
def kappa_at(step: int) -> Real:
    """kappa at a whole FB of 0 or more (MATH §9.1)."""
    return Real(2.0 ** (step - 8)) if step > 0 else Real(0)


@dataclass(frozen=True)
class Pace:
    """Over how many samples a number goes to a new value, and whether the line is a host's (MATH §0.8)."""

    samples: Real
    hosted: bool = False


@dataclass(frozen=True)
class Left:
    """What is left of a way beside a host's line that has begun: how far it is, and the samples after which it is gone
    in a straight line."""

    apart: Real
    samples: Real


NONE_LEFT = Left(Real(0), Real(0))


class Way:
    """A number that moves in straight lines (MATH §7.1), along a host's from where the host had it, beside which what
    is left of its own way there goes on (MATH §0.8)."""

    def __init__(self, start: float) -> None:
        """One at rest."""
        self.pieces = [(-NEVER, real(start), real(start), Real(0))]
        # Of each piece, whether a host draws it, and what is left beside it of the one before.
        self.hosted = [False]
        self.left = [NONE_LEFT]

    def turn(self, at: Real, to: float | Fraction, pace: Pace) -> None:
        """Has it go to a number from an instant on, but where it goes there already."""
        to = real(to)
        start, _, high, length = self.pieces[-1]
        if high == to:
            return
        low, left = self.at(np.array([at], dtype=Real), Real(at))[0], NONE_LEFT
        if pace.hosted:
            drawn = self.line(Real(at)) if self.hosted[-1] else high
            over = start + (self.left[-1].samples if self.hosted[-1] else length) - at
            low, left = drawn, Left(low - drawn, over) if over > 0 else NONE_LEFT
        self.pieces.append((Real(at), low, to, pace.samples))
        self.hosted.append(pace.hosted)
        self.left.append(left)

    def line(self, at: Real) -> Real:
        """Where its last line is at an instant."""
        start, low, high, length = self.pieces[-1]
        return high if length == 0 or at >= start + length else low + (high - low) * ((at - start) / length)

    def joined(self, at: Real) -> Way:
        """What a note that starts there takes of it: a host's line as it goes on, of any other where it goes."""
        found = self.until(at)
        if not found.hosted[-1]:
            return Way(found.pieces[-1][2])
        found.left[-1] = NONE_LEFT
        return found

    def on(self, middle: Real) -> int:
        """The place of the piece that holds an instant."""
        return max(place for place, piece in enumerate(self.pieces) if piece[0] <= middle)

    def at(self, times: Array, middle: Real) -> Array:
        """It at times on the line that holds an instant."""
        place = self.on(middle)
        (start, low, high, length), left = self.pieces[place], self.left[place]
        if length == 0 or middle >= start + length:
            line = np.full_like(times, high)
        else:
            line = low + (high - low) * ((times - start) / length)
        if middle >= start + left.samples:
            return line
        return line + left.apart * (1 - (times - start) / left.samples)

    def slope(self, middle: Real) -> Real:
        """How much it moves a sample about an instant."""
        place = self.on(middle)
        (start, low, high, length), left = self.pieces[place], self.left[place]
        slope = Real(0) if length == 0 or middle >= start + length else (high - low) / length
        return slope if middle >= start + left.samples else slope - left.apart / left.samples

    def until(self, at: Real) -> Way:
        """It as it is up to an instant."""
        found = Way(0.0)
        found.pieces = [piece for piece in self.pieces if piece[0] <= at]
        found.hosted, found.left = self.hosted[: len(found.pieces)], self.left[: len(found.pieces)]
        return found

    def course(self, at: Real) -> tuple[Real, Real]:
        """Its value at an instant and its slope a sample from there on, on its last line."""
        start, low, high, length = self.pieces[-1]
        slope, left = Real(0), self.left[-1]
        if length == 0 or at >= start + length:
            value = high
        else:
            slope = (high - low) / length
            value = low + slope * (at - start)
        if at < start + left.samples:
            slope = slope - left.apart / left.samples
            value = value + left.apart * (1 - (at - start) / left.samples)
        elif slope == 0:
            return high, Real(0)
        # One that lies at a whole step but for its last places is there.
        near = np.rint(value)
        return (near if abs(value - near) <= 1e-16 * max(1, abs(near)) else value), slope

    def corners(self, place: int) -> list[Real]:
        """The instants at which a piece's two parts end."""
        (start, _, _, length), left = self.pieces[place], self.left[place]
        return [start + samples for samples in (length, left.samples) if samples > 0]

    def next_step(self, at: Real) -> Real | None:
        """The next instant after one at which its last line comes to a whole step or to its end."""
        corners = [corner for corner in self.corners(-1) if corner > at]
        if not corners:
            return None
        value, slope = self.course(at)
        if slope == 0:
            return min(corners)
        step = np.floor(value) + 1 if slope > 0 else np.ceil(value) - 1
        if self.left[-1].samples == 0:
            start, low, _, _ = self.pieces[-1]
            return min(start + (step - low) / slope, *corners)
        return min(at + (step - value) / slope, *corners)

    def cuts(self) -> list[Real]:
        """The instants at which a line begins or ends."""
        return [
            instant
            for place, (start, _, _, length) in enumerate(self.pieces[1:], 1)
            for instant in (start, start + length, start + self.left[place].samples)
        ]

    def crossings(self, values: list[Fraction]) -> list[Real]:
        """The instants at which it passes some values."""
        found = []
        for place, (start, *_) in enumerate(self.pieces[1:], 1):
            end = max([start, *self.corners(place)])
            if place + 1 < len(self.pieces):
                end = min(end, self.pieces[place + 1][0])
            corners = sorted({start, end, *(corner for corner in self.corners(place) if corner < end)})
            for first, last in itertools.pairwise(corners):
                ends = np.array([first, last], dtype=Real)
                low, high = self.at(ends, (first + last) / 2)
                if low == high:
                    continue
                for value in values:
                    instant = first + (last - first) * ((real(value) - low) / (high - low))
                    if first < instant < last:
                        found.append(instant)
        return found


CONTROLLERS = {
    "wheel": "function.modulation_wheel",
    "pedal": "function.foot_controller",
    "breath": "function.breath_controller",
    "aftertouch": "function.aftertouch",
}


def edge(giver: int, taker: int) -> str:
    """The parameter that holds the factor of the edge between two operators (MATH §8.2)."""
    return f"graph.op{giver + 1}.to.op{taker + 1}"


@cache
def initial(operators: int) -> dict[str, float]:
    """The parameters that the laws here take, as VOICE INIT and Keptone's own function data have them, of so many
    operators, those after the sixth as the second; and how many of them are played."""
    part = {f"voice.pitch_eg.rate.{i}": 99.0 for i in (1, 2, 3, 4)}
    part |= {f"voice.pitch_eg.level.{i}": 50.0 for i in (1, 2, 3, 4)}
    part |= {"voice.algorithm": 1.0, "voice.feedback": 0.0, "voice.pitch_sensitivity": 3.0, "voice.transpose": 24.0}
    part |= {"part.note_shift": 0.0}
    part |= {"voice.lfo.speed": 35.0, "voice.lfo.delay": 0.0, "voice.lfo.pitch_depth": 0.0}
    part |= {"voice.lfo.amplitude_depth": 0.0, "voice.lfo.sync": 1.0, "voice.lfo.wave": 0.0}
    part |= {"function.pitch_bend_range": 2.0, "function.pitch_bend_step": 0.0, "function.portamento_time": 0.0}
    for name in CONTROLLERS.values():
        part |= {f"{name}.range": 0.0, f"{name}.assign.pitch": 0.0, f"{name}.assign.amplitude": 0.0}
        part |= {f"{name}.assign.eg_bias": 0.0}
    part |= {"function.modulation_wheel.range": 99.0, "function.modulation_wheel.assign.pitch": 1.0}
    zeros = ("break_point", "left_depth", "right_depth", "left_curve", "right_curve", "rate_scaling", "mode", "fine")
    count = max(operators, OPERATORS)
    for k in range(1, count + 1):
        name = f"voice.op{k}"
        part |= {f"{name}.eg.rate.{i}": 99.0 for i in (1, 2, 3, 4)}
        part |= {f"{name}.eg.level.{i}": 99.0 if i < 4 else 0.0 for i in (1, 2, 3, 4)}
        part |= {f"{name}.{zero}": 0.0 for zero in (*zeros, "amplitude_sensitivity", "velocity_sensitivity")}
        part |= {f"{name}.output_level": 99.0 if k == 1 else 0.0, f"{name}.coarse": 1.0, f"{name}.detune": 7.0}
        part |= {f"{name}.on": 1.0}
        part |= {edge(k - 1, taker): 1.0 for taker in range(count)}
    return part | {PLAYED: operators}


SETTINGS: dict[str, float] = {
    PLAYED: OPERATORS,
    "eg.rate_law": 0,
    "eg.attack_jump": 1,
    "param.level_glide_s": 0.002,
    "control.glide_s": 0.01,
    "lfo.scope": 0,
    "scaling.key": 0,
    "scaling.rate_key": 0,
    "output.gain": 0.5,
    "output.carrier_normalization": 0,
    "output.kernel_s": 0.005,
}
CHOICES = {"eg.rate_law", "lfo.scope", "scaling.key", "scaling.rate_key", "output.carrier_normalization", PLAYED}
SWITCHES = {"eg.attack_jump"}

type Event = tuple[int, str, tuple[float, ...]]


@dataclass
class Scenario:
    """A part's parameters where they are not VOICE INIT's, those of the patches that its events bring in, the settings
    where they are not at their defaults, and its input."""

    name: str
    rate: int
    length: int
    part: dict[str, float]
    events: list[Event]
    settings: dict[str, float] = field(default_factory=dict)
    patches: list[dict[str, float]] = field(default_factory=list)

    def lines(self) -> Iterator[str]:
        """The scenario's lines."""
        yield f"scenario {self.name} {self.rate} {self.length}"
        for name, value in self.settings.items():
            if name in SWITCHES:
                yield f"setting {name} {'on' if value else 'off'}"
            else:
                yield f"setting {name} {int(value)}" if name in CHOICES else f"setting {name} ={to_bits(value):016x}"

        def own(part: dict) -> Iterator[str]:
            for name, value in part.items():
                if name == GRAPH:
                    words = [" ".join(f"{a + 1}>{b + 1}" for a, b in pairs) for pairs in value[:2]]
                    yield f"{GRAPH} {words[0]} / {words[1]} / {' '.join(str(k + 1) for k in value[2])}"
                else:
                    yield f"with {name} {to_bits(float(value)):016x}"

        yield from own(self.part)
        for patch in self.patches:
            yield "patch"
            yield from own(patch)
        for sample, kind, numbers in self.events:
            yield " ".join([f"event {sample} {kind}", *(f"{to_bits(float(x)):016x}" for x in numbers)])


class Operator:
    """What an operator has of a patch beside the numbers that a new value moves (MATH §0.8), and the laws of its
    envelope."""

    def __init__(self, part: dict[str, float], k: int) -> None:
        """Operator k's, from 0 on."""

        def get(name: str) -> float:
            return part[f"voice.op{k + 1}.{name}"]

        self.fixed = get("mode") == 1
        self.rates = [int(get(f"eg.rate.{i}")) for i in (1, 2, 3, 4)]
        self.targets = []
        for i in (1, 2, 3, 4):
            level = get(f"eg.level.{i}")
            self.targets.append(real(level_references.envelope(level) - 4256) if level > 0 else -NEVER)
        self.rate_scaling = int(get("rate_scaling"))
        self.curves = [int(get(f"{side}_curve")) for side in ("left", "right")]
        self.on = get("on") == 1

    def speeds(self, paces: Array, law: int) -> Array:
        """rho at q, in steps a second (MATH §4.1)."""
        base = Real(49096) / 4096
        if law == 1:
            return base * np.exp2(paces / 4)
        quarter = np.floor(paces / 4)
        return base * np.exp2(quarter) * (1 + (paces - 4 * quarter) / 4)


class Slip:
    """By how much the steps that waiting segments have moved are off, and whether any has moved by less than one."""

    def __init__(self, by: float) -> None:
        """So much of a step."""
        self.by, self.met = Real(by), False

    def of(self, moved: Array) -> Array:
        """Those that a wait takes for those moved."""
        some = (moved > 0) & (moved < 1)
        self.met = self.met or bool(np.any(some))
        return np.where(some, moved + self.by, moved)


class Envelope:
    """An operator's envelope (MATH §4), its own part of the level by the progress that it has made."""

    def __init__(self, operator: Operator, offset: Real, jump: Real, slip: Slip, rests: Callable[[int], bool]) -> None:
        """One that starts its first segment from L4's level, whose rises from below a level jump there, and which is
        told whether the target of a segment rests from where its voice is on."""
        self.operator, self.jump, self.slip, self.rests = operator, jump, slip, rests
        self.begin(0, operator.targets[3], offset)

    def begin(self, stage: int, own: Real, offset: Real) -> None:
        """Starts a segment from a level."""
        self.stage, self.goes, self.counted = stage, True, Real(0)
        # That of a silent operator is one at which every level lies below the floor.
        self.offset = offset if np.isfinite(offset) else Real(0)
        self.path, self.free = Real(0), None
        if self.rests(stage):
            self.anchor(own)
        else:
            # Toward one on its way it sets out with that ([`Chase`]).
            self.free, self.ended = (own, Real(0), Real(0)), False

    def shown(self, own: Array) -> Array:
        """A level as the DX7 takes it, no lower than its floor (MATH §4.6)."""
        return np.maximum(own + self.offset, 16)

    def anchor(self, own: Real) -> None:
        """Sets out from a level toward the segment's target (MATH §4.2 to §4.4, §4.6)."""
        target, offset = self.operator.targets[self.stage], self.offset
        here, there = own + offset, target + offset
        seen, goal = max(here, Real(16)), max(there, Real(16))
        self.made, self.target, self.knee = Real(0), target, None
        rises = goal > seen or (goal == seen and there > here)
        if rises:
            start = seen if goal > seen else here
            if start < self.jump:
                start = min(there, self.jump)
            self.start = start - offset
            self.arrival = Real(0)
            if there > start:
                self.knee = Real(0) if start >= 4096 else 256 * np.log((4352 - start) / 256)
                self.arrival = self.knee + there - max(start, Real(4096))
                if there <= 4096:
                    self.arrival = 256 * np.log((4352 - start) / (4352 - there))
            move = self.arrival if goal > seen else Real(0)
        else:
            self.start = own
            self.arrival = own - target if np.isfinite(target) and np.isfinite(own) else NEVER
            move = seen - goal
        self.rises = rises
        self.origin = seen
        waits = self.wait() * max(Real(0), 1 - self.slip.of(self.path + abs(goal - seen))) - self.counted
        self.end = max(move, waits, Real(0)) if self.goes else None

    def wait(self) -> Real:
        """The progress for which its segment waits where it does not move (MATH §4.4)."""
        return Real(24 if self.stage == 0 else 480)

    def loose(self) -> tuple[Real, Real, Real]:
        """Where it is, whatever its target: its own level, the progress that its segment has made, and the steps by
        which its level as the DX7 takes it has moved since that began."""
        if self.free is not None:
            return self.free
        own = self.level()
        return own, self.counted + self.made, self.path + abs(self.shown(own) - self.origin)

    def settle(self) -> None:
        """Goes on toward a target that rests, from where it is."""
        if self.free is not None:
            (own, self.counted, self.path), self.free = self.free, None
            self.anchor(own)

    def levels(self, progress: Array) -> Array:
        """Its own level at progresses."""
        if not self.rises:
            if not np.isfinite(self.start):
                return np.full_like(progress, -NEVER)
            return np.maximum(self.start - progress, self.target)
        if self.arrival == 0:
            return np.full_like(progress, self.start)
        start = self.start + self.offset
        curve = 4352 - (4352 - start) * np.exp(-progress / 256) if start < 4096 else np.zeros_like(progress)
        line = max(start, Real(4096)) + (progress - self.knee)
        return np.minimum(np.where(progress < self.knee, curve, line) - self.offset, self.target)

    def level(self) -> Real:
        """Its own level where it is."""
        if self.free is not None:
            return self.free[0]
        return self.levels(np.array([self.made], dtype=Real))[0]

    def goals(self) -> list[Real]:
        """The progresses to come at which its level changes its form, or its segment ends."""
        found = [self.end, self.knee, self.arrival]
        return [goal for goal in found if goal is not None and self.made < goal < NEVER]

    def over(self) -> bool:
        """Whether its segment is over; one with a target on its way says so itself."""
        return self.goes and (self.ended if self.free is not None else self.made >= self.end)

    def finish(self, offset: Callable[[], Real]) -> None:
        """Goes on past the ends that its progress has come to."""
        while self.over():
            if self.stage < 2:
                self.begin(self.stage + 1, self.level(), offset())
            else:
                self.goes, self.end, self.ended = False, None, False

    def release(self, offset: Real) -> None:
        """A key-off."""
        if self.stage != 3:
            self.begin(3, self.level(), offset)

    def change(self, operator: Operator) -> None:
        """New parameters (MATH §4.7)."""
        own, self.counted, self.path = self.loose()
        self.operator, self.free = operator, None
        self.anchor(own)


class Chase:
    """An operator's envelope that goes toward a target on its way (MATH §4.7), over a step from an instant on."""

    # How near a level and its target lie where they have met, in steps, and what the two round by.
    MET, ROUNDED = 1e-10, 1e-14

    def __init__(self, voice: Voice, k: int, middle: Real) -> None:
        """The form that it goes in from the voice's instant on, by what holds about the middle of a step."""
        self.voice, self.k, self.middle = voice, k, middle
        self.envelope = envelope = voice.envelopes[k]
        self.own, self.counted, self.moved = envelope.loose()
        self.start, self.offset = voice.now, envelope.offset
        now = np.array([self.start], dtype=Real)
        there = self.target(now)[0]
        steep, pace = self.steepness(now)[0], voice.pace(k, now, middle)[0]
        jump, floor = envelope.jump - self.offset, 16 - self.offset
        if there > self.own + self.MET and self.own < jump:
            to = min(there, jump)
            self.moved, self.own = self.moved + envelope.shown(to) - envelope.shown(self.own), to
        elif there > floor > self.own and there > self.own + self.MET:
            # The DX7 has it start from its floor.
            self.own = floor
        self.form = "falls" if self.own > there else "rises"
        self.meets = self.own == there or abs(self.own - there) <= self.MET
        if not np.isfinite(self.own) and not np.isfinite(jump):
            return  # From silence a rise that does not jump never leaves it.
        if self.meets:
            self.own = there
            climb = NEVER if there < jump else pace * max(Real(1), (4352 - there - self.offset) / 256)
            self.form = "falls" if steep < -pace else "rises" if steep > climb else "rides"

    def target(self, times: Array) -> Array:
        """Its target's own level."""
        levels = self.voice.number(self.name, times, self.middle)
        with np.errstate(divide="ignore", invalid="ignore"):
            faint = target_at(1) + 256 * np.log2(np.maximum(levels, 0))
        return np.where(levels >= 1, between(np.maximum(levels, 1), target_at), faint)

    def share(self, times: Array) -> Array:
        """The target's number where it rides on one below 1, whose gain goes with it, and 1 elsewhere."""
        if self.form != "rides":
            return np.ones_like(times)
        return np.clip(self.voice.number(self.name, times, self.middle), 0, 1)

    @property
    def name(self) -> str:
        """The target's."""
        return f"voice.op{self.k + 1}.eg.level.{self.envelope.stage + 1}"

    def steepness(self, times: Array) -> Array:
        """How fast that goes, in steps a sample."""
        way, cell = self.voice.lines[self.name], np.array([self.middle], dtype=Real)
        slope = way.slope(self.middle)
        level = way.at(cell, self.middle)[0]
        if level <= 0:
            return np.zeros_like(times)
        if level < 1:
            return slope * 256 / np.log(Real(2)) / np.maximum(way.at(times, self.middle), Real("1e-300"))
        whole = int(np.floor(level))
        return np.full_like(times, slope * (target_at(whole + 1) - target_at(whole)))

    def levels(self, progress: Array, times: Array) -> Array:
        """Its own level after a progress from the step's start, at times."""
        if self.form == "rides":
            return self.target(times)
        if not np.isfinite(self.own):
            return np.full_like(times, -NEVER)
        if self.form == "falls":
            return self.own - progress
        if self.own + self.offset >= 4096:
            return self.own + progress
        top = 4352 - self.offset
        return top - (top - self.own) * np.exp(-progress / 256)

    def met(self, times: Array) -> Array:
        """Whether its level as the DX7 takes it has met its target's."""
        return np.full(len(times), self.form == "rides") | (self.envelope.shown(self.target(times)) == 16)

    def path(self, own: Array) -> Array:
        """The steps that it has moved where its own level is so much."""
        return self.moved + np.abs(self.envelope.shown(own) - self.envelope.shown(self.own))

    def left(self, progress: Array, own: Array) -> Array:
        """The progress that its wait still asks for, below 0 where that is over."""
        return self.envelope.wait() * np.maximum(1 - self.envelope.slip.of(self.path(own)), 0) - self.counted - progress

    def cells(self, times: Array) -> list[Array]:
        """What tells the pieces of its law apart."""
        progress = self.voice.gone(self.k, times, self.middle)
        own, there = self.levels(progress, times), self.target(times)
        jump = self.envelope.jump
        rows = [own + self.offset > 16, there + self.offset > 16, own + self.offset > 4096, there + self.offset > jump]
        if self.form == "rides":
            steep, pace = self.steepness(times), self.voice.pace(self.k, times, self.middle)
            climb = pace * np.maximum(1, (4352 - there - self.offset) / 256)
            rows.extend([steep < -pace, (steep > climb) & (there + self.offset > jump)])
        else:
            # One that the target leaves behind sets out from it, and meets it from its own side.
            beside = -self.ROUNDED if self.form == "falls" else self.ROUNDED
            with np.errstate(invalid="ignore"):
                rows.append(own - there > beside)
        if self.envelope.goes:
            shown = (own + self.offset <= 16) & (there + self.offset <= 16) | (self.form == "rides")
            rows.append(shown & (self.left(progress, own) <= 0))
        return rows

    def over(self) -> bool:
        """Whether its segment is over where the step starts: one that has met its target there is, once it has waited,
        whatever the target does from there on."""
        if not self.envelope.goes:
            return False
        waits = self.left(np.zeros(1, dtype=Real), np.array([self.own], dtype=Real))[0] > 0
        return bool((self.meets and not waits) or self.cells(np.array([self.start + LEAST / 16], dtype=Real))[-1][0])

    def arrive(self, progress: Real, end: Real) -> None:
        """Leaves the envelope where it has come to at the step's end."""
        times, envelope = np.array([end], dtype=Real), self.envelope
        own = self.levels(np.array([progress], dtype=Real), times)
        there = self.target(times)
        shown = envelope.shown(own)[0] == envelope.shown(there)[0] or abs(own[0] - there[0]) <= self.MET
        left = self.left(np.array([progress], dtype=Real), own)[0]
        envelope.ended = bool(envelope.goes and shown and left <= 1e-9)
        envelope.free = own[0], self.counted + progress, self.path(own)[0]


class PitchEnvelope:
    """The pitch envelope (MATH §5): straight lines between its levels."""

    def __init__(self, part: dict[str, float], at: Real, rate: int) -> None:
        """One at its first key-on."""
        self.rate, self.free = rate, None
        self.take(part)
        self.begin(0, at, self.levels[3])

    def take(self, part: dict[str, float]) -> None:
        """Where a patch's numbers go."""
        self.levels = [real(pitch_level(part[f"voice.pitch_eg.level.{i}"])) for i in (1, 2, 3, 4)]
        self.speeds = [real(pitch_speed(part[f"voice.pitch_eg.rate.{i}"])) / self.rate for i in (1, 2, 3, 4)]

    def begin(self, stage: int, at: Real, level: Real) -> None:
        """A segment from a level, and those after it that end at once."""
        self.goes = True
        self.go(stage, at, level)

    def go(self, stage: int, at: Real, level: Real) -> None:
        """Toward the level of a stage from another."""
        self.stage, self.start, self.level = stage, Real(at), level
        distance = self.levels[stage] - level
        self.slope = np.sign(distance) * self.speeds[stage]
        self.end = self.start + abs(distance) / self.speeds[stage]
        if self.end <= self.start:
            self.finish()

    def finish(self) -> None:
        """What follows where its level has come to its stage's."""
        if self.goes and self.stage < 2:
            self.begin(self.stage + 1, self.end, self.levels[self.stage])
        else:
            self.level, self.start, self.slope = self.levels[self.stage], self.end, Real(0)
            self.goes, self.end = False, NEVER

    def pass_to(self, at: Real) -> None:
        """Goes on past its ends up to an instant."""
        while self.free is None and self.end <= at:
            self.finish()

    def at(self, times: Array) -> Array:
        """Its level at times on the line that it is on."""
        return self.level + self.slope * (times - self.start)

    def here(self, at: Real) -> Real:
        """Its level where it is, whatever its target."""
        return self.at(np.array([at], dtype=Real))[0] if self.free is None else self.free

    def settle(self, at: Real) -> None:
        """Goes on from where it is toward levels that rest."""
        if self.free is not None:
            level, self.free = self.free, None
            self.go(self.stage, at, level)

    def release(self, at: Real) -> None:
        """A key-off."""
        if self.stage != 3 and self.free is None:
            self.begin(3, at, self.here(at))
        elif self.stage != 3:
            self.stage, self.goes = 3, True


class PitchChase:
    """The pitch envelope where its levels or its rates are on their way (MATH §4.7, §5), over a step from an instant
    on."""

    # How near a level and its target lie where they have met, in octaves, and what the two round by.
    MET, ROUNDED = 1e-15, 1e-17

    def __init__(self, voice: Voice, middle: Real) -> None:
        """The form that it goes in from the voice's instant on, by what holds about the middle of a step."""
        self.voice, self.middle, self.start = voice, middle, voice.now
        self.pitch, now = voice.pitch, np.array([voice.now], dtype=Real)
        self.level = self.pitch.here(voice.now)
        # A segment whose level has met its target is over.
        while self.pitch.goes and abs(self.level - self.target(now)[0]) <= self.MET:
            if self.pitch.stage < 2:
                self.pitch.stage += 1
            else:
                self.pitch.goes = False
        away = self.level - self.target(now)[0]
        self.sign, self.rides = Real(-1 if away > 0 else 1), False
        if abs(away) <= self.MET:
            steep = self.steepness()
            self.sign, self.rides = Real(-1 if steep < 0 else 1), abs(steep) <= self.speed(now)[0]

    def target(self, times: Array) -> Array:
        """The level that it goes toward."""
        levels = self.voice.number(f"voice.pitch_eg.level.{self.pitch.stage + 1}", times, self.middle)
        return between(levels, pitch_level_at)

    def speed(self, times: Array) -> Array:
        """How fast it goes, in octaves a sample."""
        rates = self.voice.number(f"voice.pitch_eg.rate.{self.pitch.stage + 1}", times, self.middle)
        return between(rates, pitch_speed_at) / self.pitch.rate

    def steepness(self) -> Real:
        """How fast its target goes, in octaves a sample, a line within a step."""
        near = np.array([self.middle, self.middle + Real("0.0009765625")], dtype=Real)
        levels = self.voice.number(f"voice.pitch_eg.level.{self.pitch.stage + 1}", near, self.middle)
        whole = int(np.floor(levels[0]))
        return (levels[1] - levels[0]) * 1024 * (pitch_level_at(whole + 1) - pitch_level_at(whole))

    def at(self, times: Array) -> Array:
        """Its level at times. Its speed is a line there, whose mean is that in the middle."""
        if self.rides:
            return self.target(times)
        return self.level + self.sign * (times - self.start) * self.speed((self.start + times) / 2)

    def cells(self, times: Array) -> list[Array]:
        """What tells the pieces of its law apart."""
        if self.rides:
            return [np.abs(self.steepness()) > self.speed(times)]
        return [self.sign * (self.at(times) - self.target(times)) > self.ROUNDED]

    def arrive(self, end: Real) -> None:
        """Leaves the envelope where it has come to at the step's end."""
        times = np.array([end], dtype=Real)
        level, there = self.at(times)[0], self.target(times)[0]
        self.pitch.free = there if abs(level - there) <= self.MET else level


@dataclass(frozen=True)
class Turning:
    """A stretch of an LFO's phase (MATH §6.1): from an instant on so many turns and values drawn, at a frequency a
    sample that grows by a share a sample."""

    start: Real
    turns: Real
    draws: int
    step: Real
    grows: Real

    def at(self, times: Array) -> Array:
        """The turns at times."""
        gone = times - self.start
        if self.grows == 0:
            return self.turns + self.step * gone
        return self.turns + self.step * np.expm1(self.grows * gone) / self.grows

    def when(self, turns: Real) -> Real:
        """The instant at which they are so many."""
        left = (turns - self.turns) / self.step
        return self.start + (left if self.grows == 0 else np.log1p(self.grows * left) / self.grows)


@dataclass(frozen=True)
class Fading:
    """A stretch of the fade of an LFO's delay (MATH §6.4): from an instant on in a stage, so much of whose share has
    passed, which takes so many samples there, more by so many a sample."""

    start: Real
    stage: int
    passed: Real
    length: Real
    grows: Real

    def at(self, times: Array) -> Array:
        """The share that has passed at times."""
        gone = (times - self.start) / self.length
        return self.passed + (gone if self.grows == 0 else np.log1p(self.grows * gone) / self.grows)

    def over(self) -> Real:
        """The instant at which all of it has."""
        left = 1 - self.passed
        return self.start + self.length * (left if self.grows == 0 else np.expm1(self.grows * left) / self.grows)


class Swing:
    """An LFO (MATH §6): its phase and its fade, in stretches from sample 0 on, each at a speed and at a DELAY that rest
    or that lie between two whole steps on their way (§0.8)."""

    # How far apart in turns each wave's corners or edges lie, from its start on.
    WIDTHS = (Real("0.5"), Real(1), Real(1), Real("0.5"), None, Real(1))

    def __init__(self, part: dict[str, float], rate: int, seed: int) -> None:
        """A part's, from sample 0 on."""
        self.wave, self.rate, self.seed, self.base = int(part["voice.lfo.wave"]), rate, seed, 0
        self.sync = part["voice.lfo.sync"] == 1
        self.speed, self.delay = Way(part["voice.lfo.speed"]), Way(part["voice.lfo.delay"])
        self.phases = [self.turning(Real(0), Real(0), 0)]
        self.fades = [Fading(Real(0), 2, Real(1), Real(1), Real(0))]

    def turning(self, at: Real, turns: Real, draws: int) -> Turning:
        """Its phase from an instant on, up to where its speed comes to a whole step or to rest."""
        speed, slope = self.speed.course(at)
        whole = int(np.floor(speed)) - int(slope < 0 and speed == np.floor(speed))
        low, high = (real(frequency(float(step))) / self.rate for step in (whole, whole + 1))
        octaves = np.log(high / low)
        return Turning(at, turns, draws, low * np.exp(octaves * (speed - whole)), octaves * slope)

    def fading(self, at: Real, stage: int, passed: Real) -> Fading:
        """Its fade from an instant on in a stage, up to where its DELAY comes to a whole step or to rest, or to 0,
        from where on there is none."""
        delay, slope = self.delay.course(at)
        whole = int(np.floor(delay)) - int(slope < 0 and delay == np.floor(delay))
        if stage == 2 or whole < 0 or (whole == 0 and delay == 0 and slope == 0):
            return Fading(at, 2, Real(1), Real(1), Real(0))
        low, high = (
            real(stages(float(step))[0][stage]) * self.rate if step > 0 else Real(0) for step in (whole, whole + 1)
        )
        return Fading(at, stage, passed, low + (high - low) * (delay - whole), (high - low) * slope)

    def go(self, end: Real) -> None:
        """Has it known up to an instant."""
        while (cut := self.speed.next_step(self.phases[-1].start)) is not None and cut < end:
            self.phases.append(self.turning(cut, *self.turned(cut)))
        while True:
            last = self.fades[-1]
            cut = self.delay.next_step(last.start) if last.stage < 2 else None
            over = last.over() if last.stage < 2 else None
            if over is not None and over <= min(end, NEVER if cut is None else cut):
                self.fades.append(self.fading(over, last.stage + 1, Real(0)))
            elif cut is not None and cut < end:
                self.fades.append(self.fading(cut, last.stage, last.at(cut)))
            else:
                return

    def turned(self, at: Real) -> tuple[Real, int]:
        """Its turns below 1 and the values that it has drawn at the end of what is known of it."""
        last = self.phases[-1]
        turns = last.at(at)
        whole = int(np.floor(turns))
        return turns - whole, last.draws + whole

    def change(self, at: Real, part: dict[str, float], pace: Pace) -> None:
        """New values of its speed and its DELAY."""
        self.go(at)
        there, last = self.turned(at), self.fades[-1]
        self.speed.turn(at, part["voice.lfo.speed"], pace)
        self.delay.turn(at, part["voice.lfo.delay"], pace)
        self.phases.append(self.turning(at, *there))
        self.fades.append(self.fading(at, last.stage, last.at(at)))

    def key_on(self, at: Real) -> None:
        """A key-on of its part's, or of the voice's whose own it is."""
        self.go(at)
        if self.sync:
            self.phases.append(self.turning(at, Real(0), self.turned(at)[1] + 1))
        self.fades.append(self.fading(at, 0, Real(0)))

    def own(self, at: Real, seed: int, changes: list[tuple[Real, dict[str, float], Pace]]) -> Swing:
        """That of a voice that starts there under `lfo.scope = voice`, which takes changes after its start."""
        voice = Swing.__new__(Swing)
        voice.__dict__.update(self.__dict__)
        voice.seed, voice.speed, voice.delay = seed, self.speed.until(at), self.delay.until(at)
        voice.phases = [each for each in self.phases if each.start <= at]
        voice.fades = [Fading(Real(0), 2, Real(1), Real(1), Real(0))]
        if self.sync:
            voice.speed = self.speed.joined(at)
            voice.phases = [voice.turning(at, Real(0), 0)]
        voice.base = 0 if self.sync else -voice.turned(at)[1]
        voice.delay = self.delay.joined(at)
        voice.fades.append(voice.fading(at, 0, Real(0)))
        for change in changes:
            voice.change(*change)
        return voice

    def phase(self, middle: Real) -> Turning:
        """The stretch of its phase that holds an instant."""
        return next(each for each in reversed(self.phases) if each.start <= middle)

    def shape(self, times: Array, middle: Real) -> Array:
        """Its wave at times about an instant within a cell of it."""
        phase = self.phase(middle)
        whole = np.floor(phase.at(middle))
        turns = phase.at(times) - whole
        first = phase.at(middle) - whole < 0.5
        if self.wave == 0:
            return 1 - 4 * turns if first else 4 * turns - 3
        if self.wave in (1, 2):
            return (2 * turns - 1) * (1 if self.wave == 2 else -1)
        if self.wave == 4:
            return -np.sin(TAU * turns)
        if self.wave == 3:
            return np.full_like(times, -1 if first else 1)
        output = drawn_value(self.seed, (self.base + phase.draws + int(whole) + 1) % 2**64)
        return np.full_like(times, real(sample_hold(output)))

    def fade(self, times: Array, middle: Real) -> Array:
        """w at times about an instant."""
        last = next(each for each in reversed(self.fades) if each.start <= middle)
        if last.stage == 1:
            return last.at(times)
        return np.zeros_like(times) if last.stage == 0 else np.ones_like(times)

    def cuts(self, end: Real) -> list[Real]:
        """The instants at which its wave or its fade changes its form, all of it known up to one."""
        self.go(end)
        found = [each.start for each in [*self.phases, *self.fades]]
        width = self.WIDTHS[self.wave]
        for k, phase in enumerate(self.phases if width is not None else []):
            until = self.phases[k + 1].start if k + 1 < len(self.phases) else end
            first, last = int(np.floor(phase.turns / width)) + 1, int(np.floor(phase.at(until) / width))
            found.extend(phase.when(m * width) for m in range(first, last + 1))
        return found


# A graph of a part's own in the place of an algorithm's: its modulations, its feedback edges and its carriers.
GRAPH = "graph"
type Pair = tuple[int, int]


def loop_gain(sizes: Array) -> Real | None:
    """The loop gain B of how much outputs that are fed back grow with one another (MATH §9.6), none where the largest
    eigenvalue of that is not below 1: by elimination, whose pivots are all above 0 where it is."""
    less = np.eye(len(sizes), dtype=Real) - np.abs(sizes)
    left = Real(1)
    for pivot in range(len(less)):
        over = less[pivot, pivot]
        if not over > 0:
            return None
        left *= over
        less[pivot + 1 :] -= np.outer(less[pivot + 1 :, pivot] / over, less[pivot])
    return 1 - left


@dataclass(frozen=True)
class Round:
    """Operators that hear one another round loops (MATH §9.6): in an order in which each comes after those that it
    hears but along feedback edges, with the feedback edges by which the loops close and the operators that these
    leave."""

    order: tuple[int, ...]
    closing: tuple[Pair, ...]
    sources: tuple[int, ...]


class Graph:
    """What a part's operators make of one another (MATH §8): what modulates each, which of them lie on loops and which
    are carriers, among those that are played (§8.4)."""

    def __init__(self, part: dict) -> None:
        """Its algorithm's, or its own."""
        if GRAPH in part:
            modulations, fed, carriers = part[GRAPH]
        else:
            modulations, closing, carriers = read_algorithms()[int(part["voice.algorithm"]) - 1]
            fed = [closing]
        count = int(part.get(PLAYED, OPERATORS))
        modulations, self.fed = ([pair for pair in pairs if max(pair) < count] for pairs in (modulations, fed))
        self.carriers = [k for k in carriers if k < count]
        self.edges = [*modulations, *self.fed]
        reach = np.zeros((count, count), dtype=bool)
        for a, b in self.edges:
            reach[a, b] = True
        for k in range(count):
            reach |= np.outer(reach[:, k], reach[k])
        self.closing = {(a, b) for a, b in self.fed if reach[b, a] or a == b}
        self.modulators = [[a for a, b in self.edges if b == k and (a, b) not in self.closing] for k in range(count)]
        # From the highest operator down, each after those that it hears: a round where its first one comes.
        placed: list[int] = []
        while len(placed) < count:
            waits = (k for k in range(count) if k not in placed)
            placed.append(max(k for k in waits if all(j in placed for j in self.modulators[k])))
        self.order: list[int | Round] = []
        for k in placed:
            among = tuple(j for j in placed if j == k or (reach[j, k] and reach[k, j]))
            closing = tuple(sorted(pair for pair in self.closing if pair[0] in among and pair[1] in among))
            if not closing:
                self.order.append(k)
            elif all(not (isinstance(item, Round) and k in item.order) for item in self.order):
                self.order.append(Round(among, closing, tuple(sorted({a for a, _ in closing}))))

    def rounds(self) -> list[Round]:
        """Those that lie on loops."""
        return [item for item in self.order if isinstance(item, Round)]

    def along(self, round_: Round) -> list[int] | None:
        """The operators of a round that one feedback edge closes and through which one way leads, from the one that the
        edge enters to the one that it leaves; none of another."""
        if len(round_.closing) != 1:
            return None
        ((leaves, enters),) = round_.closing
        inside = [[j for j in self.modulators[k] if j in round_.order] for k in round_.order]
        ways = round_.order[0] == enters and round_.order[-1] == leaves
        one = all(before == [round_.order[n]] for n, before in enumerate(inside[1:]))
        return list(round_.order) if ways and one else None

    def grown(self, round_: Round, gains: Array, factors: dict[Pair, Array]) -> Array:
        """How much the outputs of a round that are fed back grow with one another in radians at the most at each place,
        a row for each and a column for each (MATH §9.6): each edge by its size, or with its sign where one way alone
        leads round."""
        size = np.abs if self.along(round_) is None else lambda of: of
        count, places = len(round_.sources), gains.shape[1:]
        sizes = np.zeros((count, count, *places), dtype=Real)
        for column, source in enumerate(round_.sources):
            grown: dict[int, Array] = {}
            for k in round_.order:
                entered = np.zeros(places, dtype=Real)
                if (source, k) in round_.closing:
                    entered = entered + size(factors[source, k])
                for j in self.modulators[k]:
                    if j in round_.order:
                        entered = entered + size(factors[j, k]) * grown[j]
                grown[k] = TAU * size(gains[k]) * entered
            for row, other in enumerate(round_.sources):
                sizes[row, column] = grown[other]
        return sizes


@dataclass
class Step:
    """What a step gives: its nodes, each variant's output there, and at its end the phases, what is fed back late of
    each operator and the envelopes' progresses; and how large its carriers' gains are."""

    times: Array
    outputs: Array
    turns: Array
    lagged: Array
    progress: list[Real]
    largest: float


class Work(NamedTuple):
    """What a step works out at its nodes: each variant's phases of the operators but for what they hear, their gains
    and their outputs as far as they are known, what each edge of the graph carries, and half of the step's length."""

    own: Array
    gains: Array
    outputs: Array
    factors: dict[Pair, Array]
    half: Real


class Several:
    """Operators on loops that several ways close at a step's nodes, where a share of what is fed back lags: the search
    for the outputs that are fed back (MATH §9.6)."""

    def __init__(self, graph: Graph, round_: Round, late: Array, work: Work) -> None:
        """Of a round of a graph, by the share that lags at each node."""
        self.graph, self.round, self.late, self.work = graph, round_, late, work
        self.count = len(round_.sources)
        # How large they are at the most, by which the search ends.
        self.size = np.maximum(max(np.abs(work.gains[:, k]).max() for k in round_.sources), NOTHING)

    def through(self, heard: Array) -> tuple[Array, Array]:
        """What they give where so much is heard of them, and how much that grows with it: as many rows of as many
        columns at each node."""
        own, gains, outputs, factors, _ = self.work
        modulators, sources = self.graph.modulators, self.round.sources
        slopes: dict[int, Array] = {}
        for k in self.round.order:
            turns = own[:, k] + sum(factors[j, k] * outputs[:, j] for j in modulators[k])
            entered = sum((factors[j, k] * slopes[j] for j in modulators[k] if j in slopes), np.zeros_like(heard))
            for n, source in enumerate(sources):
                if (source, k) in self.round.closing:
                    turns = turns + factors[source, k] * heard[:, n]
                    entered[:, n] += factors[source, k]
            turns = TAU * (turns - np.rint(turns))
            outputs[:, k] = gains[:, k] * np.sin(turns)
            slopes[k] = (TAU * gains[:, k] * np.cos(turns))[:, None] * entered
        return (
            np.stack([outputs[:, k] for k in sources], axis=1),
            np.stack([slopes[k] for k in sources], axis=1),
        )

    def over(self, rows: Array, given: Array) -> Array:
        """The x of (1 - (1 - late) A)x = b at each node, A given row by row: to binary64, which a step of a search asks
        for."""
        at_once = (np.moveaxis(rows, 3, 1) * (1 - self.late)[None, :, None, None]).astype(float)
        matrix = np.eye(self.count) - at_once
        return np.moveaxis(np.linalg.solve(matrix, np.moveaxis(given, -1, 1).astype(float)), 1, -1)

    def solve(self, back: Array, there: Array) -> tuple[Array, Array] | None:
        """What they give where so much of them is fed back late, and how much that grows with what is heard: by
        Newton's steps at every node, each halved where it does not come nearer."""
        late = self.late
        value, slopes = self.through((1 - late) * there + late * back)
        left = np.abs(there - value).max(axis=1)
        for _ in range(200):
            if (left <= 4e-18 * self.size).all():
                return there, slopes
            step = self.over(slopes, (value - there)[:, :, None, :])[:, :, 0, :]
            share = np.ones_like(left)
            for _ in range(60):
                tried = there + share[:, None] * step
                value, slopes = self.through((1 - late) * tried + late * back)
                now = np.abs(tried - value).max(axis=1)
                worse = (now >= left) & (left > 4e-18 * self.size)
                if not worse.any():
                    break
                share = np.where(worse, share / 2, share)
            else:
                return (there, slopes) if (left <= 1e-16 * self.size).all() else None
            if now.max() > left.max() / 2 and now.max() <= 1e-16 * self.size:
                return tried, slopes
            there, left = tried, now
        return None


class Voice:
    """A note as it goes on."""

    def __init__(self, model: Model, at: int, key: float, velocity: float) -> None:
        """Its key-on (MATH §13.2)."""
        self.model, self.key, self.velocity, self.now = model, key, velocity, Real(at)
        self.keys, self.volume = Way(0.0), Way(1.0)
        self.own = {name: Way(0.0) for name in CONTROLLERS}
        self.lfo = model.swing
        self.swung: list[Real] = []
        if model.settings["lfo.scope"] == 1:
            changes = [change for change in model.changes if change[0] > at]
            self.lfo = model.swing.own(self.now, drawn_value(streams(0, 0)[1], model.notes + 1), changes)
            self.swung = sorted(self.lfo.cuts(model.end))
        # The numbers that go along a host's lines it has as they are there, and goes along with them.
        self.lines = {name: way.joined(self.now) for name, way in model.hosted.items()}
        self.tune, self.a4 = model.tune.joined(self.now), model.a4.joined(self.now)
        self.take(model.part)
        here = np.array([self.now], dtype=Real)
        there = model.part | {name: float(way.at(here, self.now)[0]) for name, way in self.lines.items()}
        self.began = self.key + Fraction(there["voice.transpose"]) - 24 + Fraction(there["part.note_shift"])
        self.pitch = PitchEnvelope(there, self.now, model.rate)
        self.glide = None
        glides = there["function.portamento_time"] > 0
        if model.foot and glides and model.previous not in (None, self.began):
            self.glide = (self.now, real(model.previous - self.began) / 12)
        self.turns = np.zeros_like(model.pitched)
        self.lagged = np.zeros_like(model.pitched)
        self.ramps: list[tuple[Real, Real] | None] = [None] * model.count
        self.switches = [Way(float(op.on)) for op in self.operators]
        self.fading, self.released = None, False
        self.pitch.pass_to(self.now)
        self.chases: dict[int, Chase] = {}
        self.bends: PitchChase | None = None
        jump = Real(1716) if model.settings["eg.attack_jump"] else -NEVER
        self.envelopes = [
            Envelope(
                Operator(there, k), self.offset(k), jump, model.slip, lambda stage, k=k: self.target_rests(k, stage)
            )
            for k in range(model.count)
        ]
        for envelope, op in zip(self.envelopes, self.operators, strict=True):
            envelope.operator = op
        self.pitch.free = None if self.steady() else self.pitch.here(self.now)
        self.pitch.take(model.part)
        self.pass_ends()

    def take(self, part: dict[str, float]) -> None:
        """A patch's laws."""
        before, self.part, self.graph = self.__dict__.get("graph"), part, Graph(part)
        # Loops that were not there start anew (MATH §8.3).
        kept = [round_.sources for round_ in self.graph.rounds() if before is not None and round_ in before.rounds()]
        for k in set(range(self.model.count)).difference(*kept):
            if before is not None:
                self.lagged[:, k] = 0
        self.operators = [Operator(part, k) for k in range(self.model.count)]
        self.transposed = self.key + Fraction(part["voice.transpose"]) - 24 + Fraction(part["part.note_shift"])

    def number(self, name: str, times: Array, middle: Real) -> Array:
        """One of its numbers at times, on its line where one takes it to a new value (MATH §0.8)."""
        way = self.lines.get(name)
        return np.full_like(times, real(self.part[name])) if way is None else way.at(times, middle)

    def shifted(self, times: Array, middle: Real) -> Array:
        """Its key after its transposition and the note shift (MATH §2.1)."""
        shifts = [self.number(name, times, middle) for name in ("voice.transpose", "part.note_shift")]
        return self.key + shifts[0] - 24 + shifts[1]

    def frequencies(self, times: Array, middle: Real) -> Array:
        """Its operators' frequencies in hertz, but for what moves its pitch as a whole (MATH §2.2, §2.3)."""
        key = np.log2(self.a4.at(times, middle)) + (self.shifted(times, middle) - 69) / 12
        found = []
        for k, op in enumerate(self.operators):
            coarse, fine, detune = (
                self.number(f"voice.op{k + 1}.{name}", times, middle) for name in ("coarse", "fine", "detune")
            )
            if op.fixed:
                decades = between(coarse, lambda step: Real(step % 4)) + fine / 100
                found.append(np.exp2(LOG2_10 * decades + real(FIXED_DETUNE_STEP) * np.maximum(detune - 7, 0)))
                continue
            ratio = np.where(coarse >= 1, coarse, (1 + coarse) / 2) * (1 + fine / 100)
            bent = DETUNE[0] * np.exp(DETUNE[1] * key) * key * (detune - 7)
            found.append(np.exp2(key + bent + self.tune.at(times, middle)) * ratio)
        return np.stack(found)

    def target_rests(self, k: int, stage: int) -> bool:
        """Whether the target of a segment of an operator's rests from where it is on."""
        return self.rests(f"voice.op{k + 1}.eg.level.{stage + 1}", self.now)

    def rests(self, name: str, at: Real) -> bool:
        """Whether one of its numbers rests from an instant on."""
        way = self.lines.get(name)
        return way is None or all(end <= at for end in way.cuts())

    def rate(self, k: int, times: Array, middle: Real) -> Array:
        """q of an operator's segment at times (MATH §4.1), linear in its rate, its rate scaling and the rates' key
        between their whole steps."""
        stage, name = self.envelopes[k].stage, f"voice.op{k + 1}"
        keys = self.rated(times, middle)
        keys = np.full_like(times, real(self.transposed)) if keys is None else keys
        given = [self.number(f"{name}.eg.rate.{stage + 1}", times, middle)]
        given += [self.number(f"{name}.rate_scaling", times, middle), keys]
        places = [np.floor(each) for each in given]
        parts = [each - place for each, place in zip(given, places, strict=True)]
        # The cells of whole steps that they lie in, few of them.
        cells = np.stack(places).astype(np.int64)
        if (cells == cells[:, :1]).all():
            cells, which = cells[:, :1], np.zeros(len(times), dtype=np.int64)
        else:
            cells, which = np.unique(cells, axis=1, return_inverse=True)
        found = np.zeros_like(times)
        for corner in itertools.product((0, 1), repeat=3):
            share = np.ones_like(times)
            for part, side in zip(parts, corner, strict=True):
                share = share * (part if side else 1 - part)
            if share.any():
                at = [pace_at(*(int(step) + side for step, side in zip(cell, corner, strict=True))) for cell in cells.T]
                found = found + share * np.array(at, dtype=Real)[which.ravel()]
        return found

    def pace(self, k: int, times: Array, middle: Real) -> Array:
        """How fast an operator's envelope goes at times, in steps a sample."""
        return self.operators[k].speeds(self.rate(k, times, middle), self.model.law) / self.model.rate

    def gone(self, k: int, times: Array, middle: Real) -> Array:
        """The progress that it makes from the voice's instant up to times."""
        name = f"voice.op{k + 1}"
        paced = (f"{name}.eg.rate.{self.envelopes[k].stage + 1}", f"{name}.rate_scaling")
        if self.rated(times[:1], middle) is None and all(self.rests(number, self.now) for number in paced):
            return self.pace(k, times[:1], middle)[0] * (times - self.now)
        half = (times - self.now) / 2
        nodes = self.now + half[:, None] * (1 + X[None])
        return half * (self.pace(k, nodes.ravel(), middle).reshape(nodes.shape) @ W)

    def levels(self, k: int, keys: Array, times: Array, middle: Real) -> tuple[Array, Array, Array]:
        """An operator's s(OL) and scaling at keys, before lambda's limits; 32 lambda and the velocity's part, before
        O's limit; and the distance from its break point (MATH §3.2)."""
        op, name = self.operators[k], f"voice.op{k + 1}"

        def number(what: str) -> Array:
            return self.number(f"{name}.{what}", times, middle)

        distance = between(keys, group_at) + 1 - between(number("break_point") + 20, group_at)
        depths = [number("left_depth"), number("right_depth")]
        place, scaling = np.floor(distance), np.zeros_like(times)
        for n in {*place.tolist()}:
            ends = []
            for away in (int(n), int(n) + 1):
                side = 1 if away >= 1 else 0
                ends.append(between(depths[side], lambda d, a=away, s=side: scaling_at(op.curves[s], a, d)))
            scaling = np.where(place == n, ends[0] + (ends[1] - ends[0]) * (distance - n), scaling)
        level = between(number("output_level"), curve_at) + scaling
        moved = between(number("velocity_sensitivity"), lambda step: velocity_at(step, int(self.velocity)))
        return level, 32 * np.clip(level, 1, 127) + moved, distance

    def laws(self, k: int, keys: Array, times: Array, middle: Real) -> tuple[Array, Array]:
        """An operator's O at keys (MATH §3.2), minus infinity where it is silent, and the share of the gain at lambda =
        1 that it has where lambda lies below that."""
        level, total, _ = self.levels(k, keys, times, middle)
        share = np.clip(level, 0, 1)
        with np.errstate(divide="ignore"):
            return np.minimum(total, 4240) + 256 * np.log2(share), share

    # What moves it.

    def glide_speed(self, times: Array, middle: Real) -> Array:
        """4 kappa of its portamento a sample (MATH §7.3), without end at a TIME of 0."""
        numbers = self.number("function.portamento_time", times, middle)
        with np.errstate(divide="ignore"):
            below = np.where(numbers > 0, pitch_speed_at(98) / np.maximum(numbers, 0), NEVER)
        return 4 * np.where(numbers < 1, below, between(99 - numbers, pitch_speed_at)) / self.model.rate

    def glide_made(self, start: Real, times: Array, middle: Real) -> Array:
        """The integral of that from an instant to times. Where TIME is 1 or more it is a line within a step, whose mean
        is that in the middle; and below that one over a line, whose mean is the logarithm's difference quotient."""
        lapse, name = times - start, "function.portamento_time"
        if self.number(name, np.array([middle], dtype=Real), middle)[0] >= 1:
            return lapse * self.glide_speed((start + times) / 2, middle)
        here, there = self.number(name, np.array([start], dtype=Real), middle), self.number(name, times, middle)
        with np.errstate(divide="ignore", invalid="ignore"):
            moved = np.maximum(there / here - 1, -1)
            mean = np.where(moved == 0, 1, np.log1p(moved) / np.where(moved == 0, 1, moved))
        return lapse * mean * self.glide_speed(np.array([start], dtype=Real), middle)

    def timed(self) -> bool:
        """Whether its portamento's TIME is on its way from where it is on."""
        return not self.rests("function.portamento_time", self.now)

    def arrives(self) -> Real:
        """Where its glide is over, at the speed that it has there."""
        start, offset = self.glide
        here = np.array([self.now], dtype=Real)
        return start + np.log(1 + 4 * abs(offset)) / self.glide_speed(here, self.now)[0]

    def glided(self, times: Array, middle: Real) -> Array:
        """What the portamento adds in octaves (MATH §7.3)."""
        if self.glide is None or (not self.timed() and middle >= self.arrives()):
            return np.zeros_like(times)
        start, offset = self.glide
        gone = self.glide_made(start, times, middle)
        return np.sign(offset) * np.maximum((abs(offset) + Real("0.25")) * np.exp(-gone) - Real("0.25"), 0)

    def anchor(self, end: Real) -> None:
        """Has its glide go on from where it has come to, where its speed moves."""
        if self.glide is not None and self.timed():
            offset = self.glided(np.array([end], dtype=Real), end - LEAST / 2)[0]
            self.glide = (end, offset) if offset != 0 else None

    def depths(self, goal: str, times: Array, middle: Real) -> tuple[Array, Array]:
        """What the controllers assigned to a goal give, and what they give at their far ends (MATH §7.1)."""
        total, ranges = np.zeros_like(times), np.zeros_like(times)
        for name, function in CONTROLLERS.items():
            if self.part[f"{function}.assign.{goal}"] == 1:
                scale = between(self.number(f"{function}.range", times, middle), depth_at)
                position = self.model.positions[name].at(times, middle) + self.own[name].at(times, middle)
                total, ranges = total + scale * np.minimum(position, 1), ranges + scale
        return total, ranges

    def swing(self, times: Array, middle: Real) -> Array:
        """The depth of the LFO's pitch before its limit (MATH §2.4)."""
        controlled = np.minimum(self.depths("pitch", times, middle)[0], real(LIMIT))
        given = between(self.number("voice.lfo.pitch_depth", times, middle), depth_at)
        return given * self.lfo.fade(times, middle) + controlled

    def moved(self, times: Array, middle: Real) -> tuple[Array, Array]:
        """What is added to an operator's constant pitch in the ratio mode beside what a fixed operator takes, and
        that (MATH §2.3, §2.4)."""
        slide = (self.bent(times, middle) + self.keys.at(times, middle)) / 12
        swung = np.minimum(self.swing(times, middle), real(LIMIT)) * self.lfo.shape(times, middle)
        swung = between(self.number("voice.pitch_sensitivity", times, middle), swings_at) * swung
        level = self.pitch.at(times) if self.bends is None else self.bends.at(times)
        return level + self.glided(times, middle), slide + swung

    def stairs(self, step: int, middle: Real) -> int:
        """The steps that the bend's position lies up or down a whole STEP's staircase (MATH §2.4)."""
        most, there = 12 // step, self.model.bend.at(np.array([middle], dtype=Real), middle)[0]
        steps = min(most, math.floor(abs(there) * (most + Real("0.5"))))
        return int(np.sign(there)) * steps

    def bent(self, times: Array, middle: Real) -> Array:
        """The keys that the bend adds (MATH §2.4)."""
        position = self.model.bend.at(times, middle)
        ranges, step = (self.number(f"function.pitch_bend_{name}", times, middle) for name in ("range", "step"))
        whole = math.floor(self.number("function.pitch_bend_step", np.array([middle], dtype=Real), middle)[0])

        def at(step: int) -> Array:
            return np.full_like(times, self.stairs(step, middle) * step) if step else position * ranges

        return at(whole) + (at(whole + 1) - at(whole)) * (step - whole)

    def scaled(self, times: Array, middle: Real) -> Array:
        """The key of the level's scaling (MATH §2.6)."""
        key = self.shifted(times, middle)
        return key if self.model.settings["scaling.key"] != 2 else key + 12 * sum(self.moved(times, middle))

    def rated(self, times: Array, middle: Real) -> Array | None:
        """The key of the rates, none where it holds still at k' (MATH §2.6)."""
        shifts = "voice.transpose" in self.lines or "part.note_shift" in self.lines
        if self.model.settings["scaling.rate_key"] == 1:
            return self.scaled(times, middle) if shifts or self.model.settings["scaling.key"] == 2 else None
        still = self.pitch.free is None and self.pitch.slope == 0 and self.pitch.level == 0
        if still and not shifts and (self.glide is None or (not self.timed() and middle >= self.arrives())):
            return None
        return self.shifted(times, middle) + 12 * self.moved(times, middle)[0]

    def offsets(self, k: int, times: Array, middle: Real) -> tuple[Array, Array]:
        """An operator's offsets, a change's ramp in them (MATH §4.7), and its share of the gain at lambda = 1."""
        found, share = self.laws(k, self.scaled(times, middle), times, middle)
        if self.ramps[k] is not None and middle < self.ramps[k][0] + self.model.level_glide:
            start, moved = self.ramps[k]
            found = found - (1 - (times - start) / self.model.level_glide) * moved
        return found, share

    def offset(self, k: int) -> Real:
        """An operator's offset where it is."""
        return self.offsets(k, np.array([self.now], dtype=Real), self.now)[0][0]

    def attenuated(self, times: Array, middle: Real) -> tuple[Array, Array, Array, Array]:
        """The amplitude modulation's depth before its limits, that of its controllers, the EG bias before its least and
        the wave (MATH §7.2)."""
        controlled = self.depths("amplitude", times, middle)[0]
        swung = between(self.number("voice.lfo.amplitude_depth", times, middle), depth_at)
        swung = swung * self.lfo.fade(times, middle)
        given, ranges = self.depths("eg_bias", times, middle)
        return swung, controlled, np.minimum(real(LIMIT), ranges) - given, self.lfo.shape(times, middle)

    def cells(self, times: Array, middle: Real) -> Array:
        """What tells the pieces of its laws apart at times: where a row changes, a law has a corner."""
        limit = real(LIMIT)
        rows = [self.swing(times, middle) > limit]
        rows.extend(
            self.model.positions[name].at(times, middle) + way.at(times, middle) > 1
            for name, way in self.own.items()
            if len(way.pieces) > 1
        )
        rows.extend(self.depths(goal, times, middle)[0] > limit for goal in ("pitch", "amplitude"))
        swung, controlled, bias, _ = self.attenuated(times, middle)
        held = swung + np.minimum(controlled, limit)
        rows.extend([held > limit, bias < 0, held > limit - np.maximum(bias, 0)])
        rated = self.rated(times, middle)
        if rated is not None:
            rows.append(np.floor(rated))
        if self.model.law == 0 and (rated is not None or self.lines):
            # One that rests at a whole quarter lies there but for its last places.
            rates = (self.rate(k, times, middle) for k in range(self.model.count))
            rows.extend(np.floor(rate / 4 + Real("1e-15")) for rate in rates)
        for chase in [*self.chases.values(), *([] if self.bends is None else [self.bends])]:
            rows.extend(chase.cells(times))
        if self.glide is not None and self.timed():
            rows.append(self.glided(times, middle) == 0)
        if self.lines:
            rows.extend(self.stepped(times, middle))
        if self.lines or self.model.settings["scaling.key"] == 2:
            keys = self.scaled(times, middle)
            rows.append(np.floor(keys))
            for k in range(self.model.count):
                level, total, distance = self.levels(k, keys, times, middle)
                rows.extend([level > 127, level > 1, level > 0, total > 4240, np.floor(distance)])
        return np.stack([row.astype(float) for row in rows])

    def stepped(self, times: Array, middle: Real) -> list[Array]:
        """The whole steps that its numbers on their lines pass, and what else their laws turn at."""
        found = []
        for name, way in self.lines.items():
            values, last = way.at(times, middle), name.rsplit(".", 1)[-1]
            if last == "break_point":
                values = values + 20
            if last == "detune":
                found.append(values > 7)
            elif last not in ("fine", "pitch_bend_range", "transpose", "note_shift"):
                found.append(np.floor(values))
            if last == "ratio":
                found.append(values > 1)
        return found

    def corner(self, start: Real, end: Real, middle: Real) -> Real | None:
        """The first corner of its laws within a step, or one that is known to lie there."""
        if self.pitch.free is None and start < self.pitch.end < end - LEAST:
            return self.pitch.end
        edge = LEAST / 16
        times = np.concatenate([[start + edge], middle + (end - start) / 2 * X, [end - edge]])
        found = self.cells(times, middle)
        changes = np.nonzero((found[:, 1:] != found[:, :-1]).any(axis=0))[0]
        if not len(changes):
            return None
        first = int(changes[0])
        before, low, high = found[:, first : first + 1], times[first], times[first + 1]
        # The least instant at which a row is another one, among many between the two at a time.
        for _ in range(20):
            between_them = low + (high - low) * SHARES
            between_them = between_them[(between_them > low) & (between_them < high)]
            if not len(between_them):
                break
            others = np.nonzero((self.cells(between_them, middle) != before).any(axis=0))[0]
            place = int(others[0]) if len(others) else len(between_them)
            low = between_them[place - 1] if place > 0 else low
            high = between_them[place] if place < len(between_them) else high
        return high

    # Its events.

    def pass_ends(self) -> None:
        """Goes on past the ends of the laws that it has come to."""
        self.pitch.pass_to(self.now)
        for k, envelope in enumerate(self.envelopes):
            envelope.finish(lambda k=k: self.offset(k))

    def act(self, kind: str, numbers: tuple[float, ...]) -> None:
        """An event that reaches it, at the instant to which it has come."""
        kind, numbers, pace = self.model.taken(kind, numbers)
        if kind in ("patch", "values"):
            self.change(self.model.patched(int(numbers[0])), pace, whole=kind == "patch")
        elif kind == "tune":
            self.tune.turn(self.now, Fraction(numbers[0]) / 1200, pace)
        elif kind == "a4":
            self.a4.turn(self.now, numbers[0], pace)
        elif numbers[0] != self.key:
            return
        elif kind == "off" and not self.released:
            self.released = True
            self.pitch.release(self.now)
            for k, envelope in enumerate(self.envelopes):
                envelope.release(self.offset(k))
        elif kind == "choke" and self.fading is None:
            self.fading = self.now
        elif kind == "per-note":
            self.keys.turn(self.now, numbers[1], pace)
        elif kind == "volume":
            self.volume.turn(self.now, numbers[1], pace)
        elif kind.startswith("own-"):
            self.own[kind[4:]].turn(self.now, numbers[1], pace)
        self.pass_ends()

    def change(self, part: dict[str, float], pace: Pace, *, whole: bool) -> None:
        """A new patch of its part's (MATH §4.7, §8.3, §8.5, §9.1), or new values of the part's parameters, whose
        numbers go to them in straight lines (§0.8)."""
        here = np.array([self.now], dtype=Real)
        if self.glide is not None:
            offset = self.glided(here, self.now)[0]
            self.glide = (self.now, offset) if offset != 0 else None
        every = range(self.model.count)
        before = [self.offset(k) for k in every]
        laws = [self.laws(k, self.scaled(here, self.now), here, self.now)[0][0] for k in every]
        if whole:
            self.lines = {name: way for name, way in self.lines.items() if name == "voice.feedback"}
        for name, value in part.items():
            if value != self.part[name] and (name == "voice.feedback" or (in_lines(name) and not whole)):
                self.lines.setdefault(name, Way(self.part[name])).turn(self.now, value, pace)
        self.take(part)
        self.pitch.free = self.pitch.here(self.now)
        self.pitch.take(part)
        if self.steady():
            self.pitch.settle(self.now)
        for k, op in enumerate(self.operators):
            law = self.laws(k, self.scaled(here, self.now), here, self.now)[0][0]
            if law != laws[k]:
                self.ramps[k] = (self.now, law - before[k])
            switch, on = self.switches[k], float(op.on)
            # Its factor takes the whole glide from 0 to 1 (MATH §8.5).
            switch.turn(self.now, on, Pace(self.model.level_glide * abs(on - switch.at(here, self.now)[0])))
            if whole:
                self.envelopes[k].change(op)
            self.envelopes[k].operator = op

    def next_cut(self) -> Real:
        """The next instant at which one of its laws changes its form, as far as that is known."""
        after = [self.pitch.end] if self.pitch.free is None else []
        if self.glide is not None and not self.timed():
            after.append(self.arrives())
        after.extend(ramp[0] + self.model.level_glide for ramp in self.ramps if ramp is not None)
        ways = [self.keys, self.volume, self.tune, self.a4, *self.own.values(), *self.switches]
        ways.extend(self.lines.values())
        after.extend(cut for way in ways for cut in way.cuts())
        after.extend(self.swung[bisect.bisect_right(self.swung, self.now + LEAST) :][:1])
        if self.fading is not None:
            after.append(self.fading + self.model.level_glide)
        still = np.array([self.now + LEAST], dtype=Real)
        if self.rated(still, still[0]) is None:
            for k, envelope in enumerate(self.envelopes):
                name = f"voice.op{k + 1}"
                numbers = (f"{name}.eg.rate.{envelope.stage + 1}", f"{name}.rate_scaling")
                if envelope.free is None and all(self.rests(number, self.now) for number in numbers):
                    speed = self.pace(k, still, still[0])[0]
                    after.extend(self.now + (goal - envelope.made) / speed for goal in envelope.goals())
        return min((cut for cut in after if cut > self.now + LEAST), default=NEVER)

    # Its steps.

    def step(self, end: Real) -> Step | Real | None:
        """A step up to an instant; or the instant within it at which a law has a corner; or none where the step is too
        long."""
        model, start = self.model, self.now
        half, middle = (end - start) / 2, (start + end) / 2
        times, short = middle + half * X, end - start <= LEAST
        self.set_out(middle)
        found = None if short else self.corner(start, end, middle)
        if found is not None:
            return found
        steady, slide = self.moved(times, middle)
        lam = np.stack([slide if op.fixed else steady + slide for op in self.operators])
        speeds = self.frequencies(times, middle) * np.exp2(lam) / model.rate
        progress, checks = [], []
        for k, envelope in enumerate(self.envelopes):
            paces = self.pace(k, times, middle)
            chased = k in self.chases
            before = Real(0) if chased else envelope.made
            made, last = before + half * (UNTIL @ paces), before + half * (W @ paces)
            for goal in () if chased else envelope.goals():
                if not short and last - goal > 1e-13 * max(goal, 1):
                    return start + half * (1 + self.meeting(envelope.made, goal, half * paces))
            progress.append((made, last))
            checks.append(paces)
        gains, sizes = self.gains(times, middle, [made for made, _ in progress])

        def shaken(law: Array) -> Array:
            """The sizes whose last places are what the last places of the instants move a law by, which no shorter step
            lowers."""
            return 4 * np.finfo(Real).eps * middle * np.ptp(law, axis=-1) / (end - start) / TAIL

        # A gain so small counts for nothing, and its own last places for less.
        sizes = np.maximum(sizes, np.maximum(shaken(gains), NOTHING))
        own = self.turns[:, :, None] + half * model.pitched[:, :, None] * (speeds @ UNTIL.T)[None]
        factors = self.factors(times, middle)
        fed = self.fed(gains, factors)
        edge = None if short else self.turned(factors)
        edge = self.onset(fed) if edge is None and not short else edge
        if edge is not None:
            return start + half * (1 + edge)
        work = Work(own, model.louder[:, :, None] * gains[None], np.zeros_like(own), factors, half)
        sounded = self.sound(work, fed)
        if sounded is None:
            return None
        outputs, lagged, more = sounded
        carriers = outputs[:, self.graph.carriers].sum(axis=1)
        tails = [tail(check) for check in checks] + [tail(speeds, shaken(speeds)), tail(gains, sizes)]
        tails.append(tail(lam, np.maximum(shaken(lam), 1)))
        heard = [tail(outputs[0], sizes)] + [tail(each, sizes[k]) for k, each in more]
        # The roundings of an envelope's progress, in octaves of its gain, which no shorter step lowers.
        least = max(TAIL, float(np.finfo(Real).eps * max(last for _, last in progress)) / 64)
        if not short and (max(tails) > least or max(heard) > least * self.sharpness(fed)):
            return None
        loud = self.loudness(times, middle)
        ends = self.turns + half * model.pitched * (speeds @ W)[None]
        largest = float(np.abs(gains[self.graph.carriers]).max(axis=1).sum() * np.abs(loud).max())
        return Step(times, carriers * loud, ends - np.floor(ends), lagged, [last for _, last in progress], largest)

    def steady(self) -> bool:
        """Whether every number of its pitch envelope rests from where it is on."""
        return all(
            self.rests(f"voice.pitch_eg.{name}.{i}", self.now) for name in ("rate", "level") for i in (1, 2, 3, 4)
        )

    def set_out(self, middle: Real) -> None:
        """Has each envelope whose target is on its way about an instant go toward it from where it is, and the others
        toward their own."""
        self.bends = None if self.steady() else PitchChase(self, middle)
        if self.bends is None:
            self.pitch.settle(self.now)
        self.chases = {}
        for k, envelope in enumerate(self.envelopes):
            while not self.target_rests(k, envelope.stage):
                self.chases[k] = chase = Chase(self, k, middle)
                if not chase.over():
                    break
                # One that jumps to its target, and is over there, makes way for the next at once.
                envelope.free, envelope.ended = (chase.own, chase.counted, chase.moved), True
                envelope.finish(lambda k=k: self.offset(k))
            else:
                self.chases.pop(k, None)
                envelope.settle()

    @staticmethod
    def meeting(made: Real, goal: Real, paces: Array) -> Real:
        """The place on a step, from -1 to 1, at which a progress comes to a goal, by the polynomial of its speed."""
        terms = TERMS @ paces

        def at(x: Real) -> Real:
            p = legendre(x)
            return (
                made + terms[0] * (x + 1) + sum(terms[n] * (p[n + 1] - p[n - 1]) / (2 * n + 1) for n in range(1, NODES))
            )

        return halved(lambda x: at(x) >= goal, Real(-1), Real(1))

    def gains(self, times: Array, middle: Real, progress: list[Array]) -> tuple[Array, Array]:
        """The operators' gains (MATH §3.4, §7.2, §8.5), and the size whose last places each has: the most that it comes
        to while it is switched on, and for a lambda below 1, a difference of numbers of up to 127, and for the level
        of a target below 1 on its way, that of so large a one."""
        limit = real(LIMIT)
        swung, controlled, bias, wave = self.attenuated(times, middle)
        bias = np.maximum(bias, 0)
        depths = np.minimum(np.minimum(swung + np.minimum(controlled, limit), limit), limit - bias)
        kept = np.log2(1 - bias - depths * (1 - wave) / 2)
        found, sizes, switched = [], [], []
        for k, envelope in enumerate(self.envelopes):
            chase = self.chases.get(k)
            own = envelope.levels(progress[k]) if chase is None else chase.levels(progress[k], times)
            offset, share = self.offsets(k, times, middle)
            level = own + offset
            taken = between(self.number(f"voice.op{k + 1}.amplitude_sensitivity", times, middle), lowers_at)
            if taken.any():
                level = level + taken * kept
            found.append(np.exp2(level / 256 - 14))
            size = found[-1]
            for part in [share] if chase is None else [share, chase.share(times)]:
                size = np.where(part < 1, 127 * size / np.where(part > 0, part, 1), size)
            sizes.append(size.max())
            switched.append(self.switches[k].at(times, middle))
        return np.stack(found) * np.stack(switched), np.array(sizes, dtype=Real)

    def loudness(self, times: Array, middle: Real) -> Array:
        """What scales its output (MATH §13.3, §14)."""
        model = self.model
        level = model.volume.at(times, middle) * model.expression.at(times, middle)
        loud = self.volume.at(times, middle) * model.gain.at(times, middle) * level * level
        if self.fading is not None:
            loud = loud * (1 - (times - self.fading) / model.level_glide)
        count = Real(len(self.graph.carriers))
        return loud / [Real(1), count, np.sqrt(count)][int(model.settings["output.carrier_normalization"])]

    def factors(self, times: Array, middle: Real) -> dict[Pair, Array]:
        """What each edge of its graph carries at times: its factor (MATH §8.2), and along a feedback edge kappa times
        that (§9.1)."""
        kappa = between(self.number("voice.feedback", times, middle), kappa_at)
        found = {pair: self.number(edge(*pair), times, middle) for pair in self.graph.edges}
        return found | {pair: kappa * found[pair] for pair in self.graph.fed}

    def fed(self, gains: Array, factors: dict[Pair, Array]) -> list[tuple[Round, Array] | None]:
        """Its rounds, each with how much the outputs that are fed back grow with one another at the nodes; none of one
        that feeds nothing back."""
        rounds = self.graph.rounds()
        feeds = [any(factors[pair].any() for pair in round_.closing) for round_ in rounds]
        return [
            (round_, self.graph.grown(round_, gains, factors)) if fed else None
            for round_, fed in zip(rounds, feeds, strict=True)
        ]

    def cell(self, sizes: Array) -> tuple[int, Real]:
        """Of how much outputs that are fed back grow with one another: whether nothing lags, a share does or all of it,
        and the loop gain, 1 from where it is not below that."""
        gain = loop_gain(sizes)
        return (2, Real(1)) if gain is None else (int(gain > self.model.onset), gain)

    def shares(self, sizes: Array) -> Array:
        """The share that lags at the nodes."""
        gains = np.array([self.cell(sizes[:, :, n])[1] for n in range(NODES)], dtype=Real)
        return np.clip((gains - self.model.onset) / (1 - self.model.onset), 0, 1)

    def sharpness(self, fed: list[tuple[Round, Array] | None]) -> float:
        """How many times a rounding comes back out of what the loops feed back at once, 1/(1 - their gain) at the most:
        ten times where all of a gain at the onset does, by which the outputs' last terms never fall below 1e-17."""
        most = 1.0
        for of in fed:
            if of is not None:
                _, sizes = of
                late = self.shares(sizes)
                left = [1 - self.cell(sizes[:, :, n] * (1 - late[n]))[1] for n in range(NODES)]
                most = max(most, float(1 / min(left)))
        return most

    def onset(self, fed: list[tuple[Round, Array] | None]) -> Real | None:
        """The first place on a step at which a loop gain passes the onset of the lag or 1, by the polynomials of how
        much the outputs grow with one another; or at which one of these is without its sign, where several of them
        are."""
        edge = Real(1e-9)
        places = [edge - 1, *X, 1 - edge]
        found = []
        for of in fed:
            if of is None:
                continue
            _, sizes = of
            terms = sizes @ TERMS.T

            def cell(x: Real, terms: Array = terms) -> int:
                p = np.array(legendre(x)[:NODES], dtype=Real)
                return self.cell(terms @ p)[0]

            at = [self.cell(sizes[:, :, n])[0] for n in range(NODES)]
            cells = [cell(places[0]), *at, cell(places[-1])]
            for k, (one, other) in enumerate(itertools.pairwise(cells)):
                if one != other:
                    found.append(halved(lambda x, one=one, cell=cell: cell(x) != one, places[k], places[k + 1]))
                    break
        return min(found, default=None)

    def turned(self, factors: dict[Pair, Array]) -> Real | None:
        """The first place on a step at which what an edge carries changes its sign where that has a corner in a loop
        gain: on a round of more than one way."""
        found = []
        for round_ in self.graph.rounds():
            if self.graph.along(round_) is not None:
                continue
            within = [pair for pair in self.graph.edges if pair[0] in round_.order and pair[1] in round_.order]
            for pair in within:
                values = factors[pair]
                if values.min() < 0 < values.max():
                    terms = TERMS @ values

                    def sign(x: Real, terms: Array = terms) -> bool:
                        return bool(terms @ np.array(legendre(x)[:NODES], dtype=Real) > 0)

                    first = bool(values[0] > 0)
                    found.append(halved(lambda x, first=first, sign=sign: sign(x) != first, Real(-1), Real(1)))
        return min(found, default=None)

    def sound(
        self, work: Work, fed: list[tuple[Round, Array] | None]
    ) -> tuple[Array, Array, list[tuple[int, Array]]] | None:
        """Every operator's output at the nodes (MATH §8.2, §9), and what is fed back late of each at the end; none
        where that is not found."""
        graph, more, lagged = self.graph, [], self.lagged.copy()
        own, gains, outputs, factors, _ = work
        rounds = iter(fed)
        for item in graph.order:
            of = next(rounds) if isinstance(item, Round) else None
            if of is None:
                for k in item.order if isinstance(item, Round) else [item]:
                    turns = own[:, k] + sum(factors[j, k] * outputs[:, j] for j in graph.modulators[k])
                    outputs[:, k] = gains[:, k] * np.sin(TAU * (turns - np.rint(turns)))
                if isinstance(item, Round):
                    for k in item.sources:
                        lagged[:, k] = outputs[:, k] @ LAST
                continue
            round_, sizes = of
            loop = self.graph.along(round_)
            found = self.joined(round_, self.shares(sizes), work) if loop is None else self.closed(loop, work)
            if found is None:
                return None
            for k, (ended, checks) in zip(round_.sources, found, strict=True):
                lagged[:, k] = ended
                more.extend((k, check) for check in checks)
        return outputs, lagged, more

    def joined(self, round_: Round, late: Array, work: Work) -> list[tuple[Array, list[Array]]] | None:
        """The outputs of operators on loops that several ways close, where such a share of what is fed back lags: what
        is fed back late of each of its sources at the end, with what is to be told of its course by polynomials (MATH
        §9.5, §9.6)."""
        several, count = Several(self.graph, round_, late, work), len(round_.sources)
        lagged = self.lagged[:, list(round_.sources)]
        back = np.repeat(lagged[:, :, None], NODES, axis=2)
        solved = several.solve(back, back.copy())
        pace, variants = work.half / self.model.lag, len(work.own)
        for _ in range(60):
            if solved is None:
                return None
            there, slopes = solved
            if not late.any():
                return [(there[:, n] @ LAST, [there[:1, n]]) for n in range(count)]
            residual = lagged[:, :, None] + pace * ((there - back) @ UNTIL.T) - back
            # How much each output grows with what is fed back late of another, and by it each residual.
            grown = several.over(slopes, slopes * late[None, None, None, :])
            rises = grown - np.eye(count)[None, :, :, None]
            blocks = np.einsum("ab,vijb->viajb", float(pace) * UNTIL.astype(float), rises)
            matrix = np.eye(count * NODES)[None] - blocks.reshape(variants, count * NODES, count * NODES)
            move = np.linalg.solve(matrix, residual.astype(float).reshape(variants, count * NODES, 1))
            back = back + move.reshape(variants, count, NODES)
            solved, most = several.solve(back, there), float(np.abs(move).max())
            if solved is not None and most <= 1e-14 * max(float(several.size), 1e-30):
                there, _ = solved
                ended = lagged + pace * ((there - back) @ W)
                return [(ended[:, n], [there[:1, n], back[:1, n]]) for n in range(count)]
            if most > 8:
                return None
        return None

    def closed(self, loop: list[int], work: Work) -> list[tuple[Array, list[Array]]] | None:
        """The outputs of a loop of one way and what is fed back late of it at the end, with what is to be told of its
        course by polynomials: the share that lies above the onset of the lag is fed back late, the rest at once (MATH
        §9.4, §9.5, §9.6)."""
        own, gains, outputs, factors, half = work
        graph, model, (enters, leaves) = self.graph, self.model, (loop[0], loop[-1])
        given = factors[leaves, enters]

        def chain(turned: Array) -> tuple[Array, Array]:
            """What the loop gives where so many turns are fed back, and its slope in them."""
            slopes: dict[int, Array] = {}
            for k in loop:
                turns = own[:, k] + sum(factors[j, k] * outputs[:, j] for j in graph.modulators[k])
                slopes_in = (factors[j, k] * slopes[j] for j in graph.modulators[k] if j in slopes)
                slope = sum(slopes_in, np.zeros_like(turned))
                if k == enters:
                    turns, slope = turns + turned, slope + 1
                turns = TAU * (turns - np.rint(turns))
                outputs[:, k] = gains[:, k] * np.sin(turns)
                slopes[k] = TAU * gains[:, k] * np.cos(turns) * slope
            return outputs[:, leaves].copy(), slopes[leaves]

        size = np.abs(gains[:, leaves])
        within = np.prod([given, *(factors[pair] for pair in itertools.pairwise(loop))], axis=0)
        whole = np.abs(within) * np.prod([TAU * np.abs(gains[:, k]) for k in loop], axis=0)
        late = np.clip((whole - model.onset) / (1 - model.onset), 0, 1)
        at_once, share = given * (1 - late), given * late

        def solve(back: Array, there: Array) -> tuple[Array, Array] | None:
            """The loop's output where so much is fed back late, and its slope in that, by Newton's method in a bracket
            that holds it."""
            low, high = -size, size
            for _ in range(200):
                value, slope = chain(at_once * there + share * back)
                excess = there - value
                low, high = np.where(excess <= 0, there, low), np.where(excess >= 0, there, high)
                found = there - excess / (1 - slope * at_once)
                found = np.where((found >= low) & (found <= high), found, (low + high) / 2)
                move, there = np.abs(found - there), found
                if (move <= 1e-15 * np.maximum(size, NOTHING)).all():
                    value, slope = chain(at_once * there + share * back)
                    return value, slope * share / (1 - slope * at_once)
            return None

        lagged = self.lagged[:, leaves]
        back = np.repeat(lagged[:, None], NODES, axis=1)
        there = np.zeros_like(back)
        pace = half / model.lag
        for _ in range(40):
            solved = solve(back, there)
            if solved is None:
                return None
            there, slope = solved
            if not late.any():
                return [(there @ LAST, [there[:1]])]
            residual = lagged[:, None] + pace * ((there - back) @ UNTIL.T) - back
            rises = (slope - 1).astype(float)
            matrix = np.eye(NODES)[None] - float(pace) * UNTIL.astype(float)[None] * rises[:, None, :]
            move = np.linalg.solve(matrix, residual.astype(float)[:, :, None])[:, :, 0]
            back = back + move
            most = float(np.abs(move).max())
            if most <= 1e-14 * max(float(size.max()), 1e-30):
                solved = solve(back, there)
                if solved is None:
                    return None
                return [(lagged + pace * ((solved[0] - back) @ W), [solved[0][:1], back[:1]])]
            if most > 8:
                return None
        return None


def in_lines(name: str) -> bool:
    """Whether a new value of a parameter reaches a sounding note in a line (MATH §0.8)."""
    last = name.rsplit(".", 1)[-1]
    # The LFO holds those of its own.
    steps = (GRAPH, "algorithm", "wave", "sync", "mode", "on", "left_curve", "right_curve", "speed", "delay")
    return not ("assign" in name or last in steps)


class Model:
    """A part as MATH has it."""

    def __init__(self, scenario: Scenario, slip: float = 0) -> None:
        """One before its input, by itself where the steps moved by those that wait are off."""
        self.scenario, self.rate, self.slip = scenario, scenario.rate, Slip(slip)
        self.settings = SETTINGS | scenario.settings
        self.count = int(self.settings[PLAYED])
        self.half = Real(self.settings["output.kernel_s"]) * self.rate
        self.end = scenario.length + self.half + 1
        self.part = initial(self.count) | scenario.part
        self.law = int(self.settings["eg.rate_law"])
        self.control_glide = Real(self.settings["control.glide_s"]) * self.rate
        self.level_glide = Real(self.settings["param.level_glide_s"]) * self.rate
        self.onset, self.lag = Real(0.9), Real(1.5 / 49096.0) * self.rate
        self.swing = Swing(self.part, self.rate, streams(0, 0)[0])
        self.positions = {name: Way(0.0) for name in CONTROLLERS}
        self.bend, self.tune, self.a4 = Way(0.0), Way(0.0), Way(440.0)
        self.volume, self.expression, self.gain = Way(1.0), Way(1.0), Way(self.settings["output.gain"])
        self.foot, self.previous, self.notes = False, None, 0
        self.changes: list[tuple[Real, dict[str, float], Pace]] = []
        # The numbers that go along a host's lines, which every note follows (MATH §0.8).
        self.hosted: dict[str, Way] = {}
        # Of each variant, what moves each operator's pitch and its level, as factors.
        self.pitched = np.ones((1 if slip else 1 + 2 * self.count, self.count), dtype=Real)
        self.louder = np.ones_like(self.pitched)
        for k in range(0 if slip else self.count):
            self.pitched[1 + k, k] = self.louder[1 + self.count + k, k] = np.exp2(Real(MOVED))

    def patched(self, index: int) -> dict[str, float]:
        """The part with one of the scenario's patches."""
        return initial(self.count) | self.scenario.part | self.scenario.patches[index]

    def taken(self, kind: str, numbers: tuple[float, ...]) -> tuple[str, tuple[float, ...], Pace]:
        """An event's kind and its numbers, and how what it gives new values goes to them: along a host's line, whose
        samples come first, or in one of the notes' own."""
        if kind.startswith("line "):
            return kind.removeprefix("line "), numbers[1:], Pace(Real(numbers[0]), hosted=True)
        return kind, numbers, Pace(self.level_glide if kind == "gain" else self.control_glide)

    def moves(self, at: Real, kind: str, numbers: tuple[float, ...]) -> None:
        """An event of the part's own."""
        kind, numbers, pace = self.taken(kind, numbers)
        ways = {"bend": self.bend, "part-volume": self.volume, "expression": self.expression, **self.positions}
        if kind in ways | {"gain": self.gain}:
            (ways | {"gain": self.gain})[kind].turn(at, numbers[0], pace)
        elif kind == "on":
            self.swing.key_on(at)
        elif kind in ("patch", "values"):
            # A note sounds that started before, or the line is a host's, or the LFO has them at once.
            sounds = any(other == "on" and start < at for start, other, _ in self.scenario.events)
            glides = kind == "values" and (sounds or pace.hosted)
            self.changes.append((at, self.patched(int(numbers[0])), pace if glides else Pace(Real(0))))
            self.swing.change(*self.changes[-1])

    def take(self, at: Real, kind: str, numbers: tuple[float, ...]) -> None:
        """What an event leaves of the part for the notes that start after it."""
        kind, numbers, pace = self.taken(kind, numbers)
        if kind == "foot":
            self.foot = numbers[0] != 0
        elif kind == "tune":
            self.tune.turn(at, Fraction(numbers[0]) / 1200, pace)
        elif kind == "a4":
            self.a4.turn(at, numbers[0], pace)
        elif kind in ("patch", "values"):
            part = self.patched(int(numbers[0]))
            if kind == "patch":
                self.hosted = {}
            for name in [name for name, value in part.items() if value != self.part[name] and in_lines(name)]:
                if pace.hosted:
                    self.hosted.setdefault(name, Way(self.part[name])).turn(at, part[name], pace)
                else:
                    self.hosted.pop(name, None)
            self.part = part

    def sums(self, checks: list[int]) -> tuple[Array, float]:
        """The outputs that stand for samples in each variant, and the most that the carriers' gains come to."""
        voices = self.voices()
        cuts = sorted(self.cuts())
        sums = np.zeros((len(self.pitched), len(checks)), dtype=Real)
        most = sum(self.follow(voice, events, cuts, (np.array(checks, dtype=Real), sums)) for voice, events in voices)
        return sums, most

    def outputs(self, checks: list[int]) -> list[tuple[float, float]]:
        """The outputs that stand for samples and their bounds."""
        sums, most = self.sums(checks)
        slopes = np.abs(sums[1:] - sums[0]).sum(axis=0) / MOVED
        if self.slip.met:
            late, _ = Model(self.scenario, SLIP).sums(checks)
            slopes += 256 * np.abs(late[0] - sums[0]) / SLIP
        return [(float(sums[0, n]), float(slopes[n] * ROUNDINGS + SMALL * most)) for n in range(len(checks))]

    def voices(self) -> list[tuple[Voice, list[Event]]]:
        """Its notes, each with the events after its start; what moves the part is worked out first, as it moves the
        same for all of them."""
        events = self.scenario.events
        for sample, kind, numbers in events:
            self.moves(Real(sample), kind, numbers)
        voices = []
        for place, (sample, kind, numbers) in enumerate(events):
            self.take(Real(sample), kind, numbers)
            if kind == "on":
                voice = Voice(self, sample, int(numbers[0]), numbers[1])
                voices.append((voice, events[place + 1 :]))
                self.previous, self.notes = voice.began, self.notes + 1
        return voices

    def cuts(self) -> list[Real]:
        """The instants at which what moves the part changes its form."""
        ways = [*self.positions.values(), self.bend, self.volume, self.expression, self.gain]
        found = [cut for way in ways for cut in way.cuts()] + self.swing.cuts(self.end)
        patches = (self.patched(index) for index in range(len(self.scenario.patches)))
        parts = [initial(self.count) | self.scenario.part, *patches]
        steps = [part["function.pitch_bend_step"] for part in parts]
        for step in {*range(1, math.ceil(max(steps)) + 1)}:
            most = 12 // step
            values = [Fraction(sign * 2 * n, 2 * most + 1) for n in range(1, most + 1) for sign in (-1, 1)]
            found.extend(self.bend.crossings(values))
        return found

    def follow(self, voice: Voice, events: list[Event], cuts: list[Real], into: tuple[Array, Array]) -> float:
        """Takes a note from its start to where its last output needs it, into the sums of the outputs at instants; the
        most that its carriers' gains come to."""
        instants, sums = into
        length, most, until = Real(1), 0.0, instants[-1] + self.half
        waiting = [event for event in events if Real(event[0]) <= until]
        while voice.now < until:
            while waiting and Real(waiting[0][0]) <= voice.now:
                voice.act(waiting[0][1], waiting[0][2])
                waiting.pop(0)
            over = NEVER if voice.fading is None else voice.fading + self.level_glide
            if voice.now >= over - LEAST:
                break
            after = bisect.bisect_right(cuts, voice.now + LEAST)
            limit = min(until, voice.next_cut(), cuts[after] if after < len(cuts) else until)
            if waiting:
                limit = min(limit, Real(waiting[0][0]))
            end = min(voice.now + min(length, LONGEST), limit)
            step = voice.step(end)
            while not isinstance(step, Step):
                end = voice.now + (end - voice.now) / 2 if step is None else max(step, voice.now + LEAST)
                step = voice.step(end)
            half = (end - voice.now) / 2
            near = np.nonzero(np.abs(instants - step.times[0]) < self.half + 2 * half)[0]
            if len(near):
                away = instants[near][:, None] - step.times[None]
                sums[:, near] += half * np.einsum("cn,vn->vc", kernel(away, self.half) * W, step.outputs)
            most, length = max(most, step.largest), 2 * (end - voice.now)
            voice.anchor(end)
            if voice.bends is not None:
                voice.bends.arrive(end)
            voice.now, voice.turns, voice.lagged = end, step.turns, step.lagged
            for k, (envelope, made) in enumerate(zip(voice.envelopes, step.progress, strict=True)):
                if k in voice.chases:
                    voice.chases[k].arrive(made, end)
                    continue
                close = (goal for goal in envelope.goals() if abs(goal - made) <= 1e-12 * max(goal, 1))
                envelope.made = next(close, made)
            voice.pass_ends()
        return most


def kernel(away: Array, half: Real) -> Array:
    """The output's kernel at times from an output's instant (MATH §12.9)."""
    turned = 2 * (Real("0.5") - 18 / (TAU / 2 * half)) * away
    inside = np.maximum(1 - (away / half) ** 2, 0)
    with np.errstate(divide="ignore", invalid="ignore"):
        wave = np.where(turned == 0, Real(1), np.sin(TAU / 2 * turned) / (TAU / 2 * turned))
    window = bessel(324 * inside) / bessel(np.array([324], dtype=Real))[0]
    return np.where(inside > 0, (1 - 36 / (TAU / 2 * half)) * wave * window, 0)


def bessel(quarter: Array) -> Array:
    """I0(z) of z^2/4, by its power series."""
    term, total = np.ones_like(quarter), np.ones_like(quarter)
    for k in range(1, 100):
        term = term * quarter / (k * k)
        total = total + term
    return total


class Drawn:
    """Numbers drawn at random."""

    def __init__(self, randoms: Iterator[int]) -> None:
        """Those of a source."""
        self.randoms = randoms

    def whole(self, low: int, high: int) -> int:
        """A whole number from one to another."""
        return low + next(self.randoms) % (high - low + 1)

    def share(self) -> float:
        """A number from 0 to 1 in 2^-20."""
        return self.whole(0, 2**20) / 2**20

    def pick(self, choices: list) -> object:
        """One of some things."""
        return choices[self.whole(0, len(choices) - 1)]

    def operators(
        self, levels: tuple[int, int], *, scaled: bool, numbers: range = range(1, OPERATORS + 1)
    ) -> dict[str, float]:
        """Operators of some numbers, a voice's six where none are given, their output levels between two."""
        part: dict[str, float] = {}
        for k in numbers:
            name = f"voice.op{k}"
            part |= {f"{name}.eg.rate.{i}": self.whole(45, 99) if i < 4 else self.whole(30, 70) for i in (1, 2, 3, 4)}
            part |= {f"{name}.eg.level.{i}": self.whole(60, 99) for i in (1, 2, 3)}
            part |= {f"{name}.output_level": self.whole(*levels), f"{name}.velocity_sensitivity": self.whole(0, 3)}
            part |= {f"{name}.coarse": self.whole(0, 5), f"{name}.fine": self.whole(0, 40)}
            part |= {f"{name}.detune": self.whole(0, 14)}
            if self.whole(0, 7) == 0:
                part |= {f"{name}.mode": 1, f"{name}.coarse": self.whole(1, 3)}
            if scaled:
                part |= {f"{name}.break_point": self.whole(25, 60), f"{name}.rate_scaling": self.whole(0, 7)}
                part |= {f"{name}.{side}_depth": self.whole(0, 99) for side in ("left", "right")}
                part |= {f"{name}.{side}_curve": self.whole(0, 3) for side in ("left", "right")}
        return part

    def notes(self, length: int, count: int) -> list[Event]:
        """Notes, the first at the start, some of them released."""
        events: list[Event] = []
        keys: list[int] = []
        for n in range(count):
            key = self.whole(40, 64)
            while key in keys:
                key += 1
            keys.append(key)
            at = 0 if n == 0 else self.whole(1, length // 2)
            events.append((at, "on", (key, self.whole(40, 127))))
            if self.whole(0, 2):
                events.append((self.whole(at + 1, length), "off", (key,)))
        return events


class Draft(Scenario):
    """A scenario in the making."""

    def __init__(self, drawn: Drawn, kind: str, number: int) -> None:
        """What every kind has: six operators, a feedback below the lag, a note or two and an algorithm."""
        part = drawn.operators((40, 78), scaled=kind in ("rates", "scaling", "rides"))
        part |= {"voice.algorithm": drawn.whole(1, 32), "voice.feedback": drawn.whole(0, 4)}
        rate, length = drawn.pick(list(RATES)), drawn.whole(1600, 2600)
        super().__init__(f"{kind}-{number}", rate, length, part, drawn.notes(length, drawn.whole(1, 2)))
        self.drawn, self.number = drawn, number
        glides = drawn.pick([None, None, None, 0.0, 0.0021])
        if glides is not None:
            self.settings["control.glide_s"] = glides
        if drawn.whole(0, 3) == 0:
            self.settings["output.kernel_s"] = 0.002
        self.first = int(self.events[0][2][0])
        getattr(self, kind)()
        self.events.sort(key=lambda event: event[0])

    def at(self) -> int:
        """A sample of its input."""
        return self.drawn.whole(0, self.length)

    def move(self, kind: str, *numbers: float) -> None:
        """An event at a sample drawn at random."""
        self.events.append((self.at(), kind, numbers))

    def swinging(self) -> None:
        """An LFO, its waves in turn, with and without a delay, a key sync and a voice's own."""
        drawn = self.drawn
        self.part |= {"voice.lfo.speed": drawn.whole(60, 99), "voice.lfo.wave": self.number % 6}
        self.part |= {"voice.lfo.sync": drawn.whole(0, 1), "voice.lfo.delay": drawn.whole(0, 2) * drawn.whole(0, 10)}
        self.settings["lfo.scope"] = drawn.whole(0, 1)

    def tremolo(self) -> None:
        """An amplitude modulation and an EG bias, under the LFO and the controllers."""
        drawn = self.drawn
        self.swinging()
        self.part["voice.lfo.amplitude_depth"] = drawn.whole(20, 99)
        self.part |= {f"voice.op{k}.amplitude_sensitivity": drawn.whole(0, 3) for k in range(1, 7)}
        for name, goal in (("breath", "amplitude"), ("aftertouch", "eg_bias"), ("pedal", "eg_bias")):
            self.part |= {f"{CONTROLLERS[name]}.range": drawn.whole(0, 60), f"{CONTROLLERS[name]}.assign.{goal}": 1}
        for name in ("breath", "aftertouch", "pedal", "breath"):
            self.move(name, drawn.share())
        self.move("own-aftertouch", self.first, drawn.share())

    def vibrato(self) -> None:
        """A pitch that the LFO and the modulation wheel move."""
        drawn = self.drawn
        self.swinging()
        self.part |= {"voice.lfo.pitch_depth": drawn.whole(10, 99), "voice.pitch_sensitivity": drawn.whole(2, 7)}
        self.move("wheel", drawn.share())
        self.move("wheel", drawn.share())
        self.move("own-wheel", self.first, drawn.share())

    def glides(self) -> None:
        """A portamento, bends, a per-note pitch and the master tune."""
        drawn = self.drawn
        self.part |= {"function.portamento_time": drawn.whole(10, 45), "function.pitch_bend_range": drawn.whole(1, 12)}
        self.part |= {"function.pitch_bend_step": drawn.whole(0, 1) * drawn.whole(1, 6)}
        self.events = [(0, "foot", (1,)), *self.events, (drawn.whole(20, 700), "on", (70, 100))]
        for _ in range(3):
            self.move("bend", 2 * drawn.share() - 1)
        self.move("per-note", self.first, 4 * drawn.share() - 2)
        self.move("tune", drawn.whole(-90, 90))

    def rates(self) -> None:
        """A pitch envelope that moves the key of the envelopes' rates."""
        drawn = self.drawn
        self.part |= {f"voice.pitch_eg.rate.{i}": drawn.whole(70, 99) for i in (1, 2, 3, 4)}
        self.part |= {f"voice.pitch_eg.level.{i}": drawn.whole(38, 62) for i in (1, 2, 3, 4)}
        self.settings["eg.rate_law"] = self.number % 2

    def scaling(self) -> None:
        """A level scaling, and at times the rates', whose key is the whole pitch as it moves."""
        drawn = self.drawn
        self.rates()
        self.settings |= {"scaling.key": 2, "scaling.rate_key": drawn.whole(0, 1)}
        self.part["function.pitch_bend_range"] = 7
        self.move("bend", 2 * drawn.share() - 1)
        self.move("per-note", self.first, 6 * drawn.share() - 3)

    def lag(self) -> None:
        """Loops of one to three operators whose gain passes 1, and a new feedback."""
        drawn = self.drawn
        self.part["voice.algorithm"] = (32, 4, 6, 1, 5, 17)[self.number % 6]
        self.part["voice.feedback"] = drawn.whole(5, 7)
        self.part |= {f"voice.op{k}.output_level": drawn.whole(82, 96) for k in (4, 5, 6)}
        self.part |= {f"voice.op{k}.coarse": drawn.whole(0, 2) for k in (4, 5, 6)}
        self.patches = [{"voice.feedback": drawn.whole(0, 7)}]
        self.move("patch", 0)

    def ends(self) -> None:
        """Short notes that end by themselves or are choked, with silences between them."""
        drawn = self.drawn
        self.part |= {f"voice.op{k}.eg.rate.4": drawn.whole(88, 99) for k in range(1, 7)}
        self.events, start = [], drawn.whole(0, 40)
        for key in (50, 57, 45):
            stop = start + drawn.whole(1, 500)
            self.events += [(start, "on", (key, 100)), (stop, drawn.pick(["off", "choke"]), (key,))]
            start = stop + drawn.whole(1, 900)
        self.length = start + 300

    def volumes(self) -> None:
        """What scales the output: the part's volume and expression, a note's volume and the output's gain."""
        drawn = self.drawn
        self.settings["output.carrier_normalization"] = drawn.whole(0, 2)
        for kind in ("part-volume", "expression", "part-volume"):
            self.move(kind, drawn.share())
        self.move("volume", self.first, 2 * drawn.share())
        self.move("gain", 2 * drawn.share() - 1)
        self.move("gain", drawn.share())

    def changes(self) -> None:
        """New patches while notes sound: their levels, switches, rates, feedback and ratios."""
        drawn = self.drawn
        for index in range(2):
            patch = {f"voice.op{k}.output_level": drawn.whole(40, 78) for k in range(1, 7)}
            patch |= {f"voice.op{k}.on": min(1, drawn.whole(0, 3)) for k in range(1, 7)}
            patch |= {f"voice.op{drawn.whole(1, 6)}.eg.rate.{i}": drawn.whole(40, 99) for i in (1, 2, 3)}
            patch |= {f"voice.op{drawn.whole(1, 6)}.eg.level.3": drawn.whole(50, 99)}
            patch |= {"voice.feedback": drawn.whole(0, 4), f"voice.op{drawn.whole(1, 6)}.fine": drawn.whole(0, 99)}
            self.patches.append(patch)
            self.move("patch", index)

    def fast(self) -> None:
        """Envelopes whose rates lie beyond their scales, so that a segment takes some samples or less than one."""
        drawn = self.drawn
        self.part |= {f"voice.op{k}.eg.rate.{i}": drawn.whole(110, 150) for k in range(1, 7) for i in (1, 2, 3, 4)}
        self.part |= {f"voice.op{k}.eg.level.{i}": drawn.whole(50, 99) for k in range(1, 7) for i in (1, 2, 3)}

    def share(self) -> None:
        """Loops whose gain stays between the onset of the lag and 1, so that a share of the feedback lags."""
        drawn = self.drawn
        self.part["voice.algorithm"] = (5, 3, 22)[self.number]
        # At OL 85 operator 6 gives 0.594 of a turn, and kappa at FB 6 is 1/4: a loop gain of 0.934.
        self.part["voice.feedback"] = 6 + drawn.whole(0, 60) / 1024
        self.part |= {f"voice.op6.{name}": 0 for name in ("left_depth", "right_depth", "rate_scaling")}
        self.part |= {"voice.op6.velocity_sensitivity": 0, "voice.op6.output_level": 85}
        self.part |= {f"voice.op6.eg.level.{i}": (99, 98, 98.5)[i - 1] for i in (1, 2, 3)}
        self.part |= {f"voice.op6.eg.rate.{i}": (99, 40, 50)[i - 1] for i in (1, 2, 3)}

    def rides(self) -> None:
        """Glides that take the key of the envelopes' rates along, and at times the level's."""
        self.glides()
        self.settings |= {"scaling.key": 2 * (self.number % 2), "scaling.rate_key": 0}

    def numbers(self) -> None:
        """New values of any of the part's numbers while notes sound, a few at a time, some while others are on their
        way."""
        drawn = self.drawn
        self.swinging()
        self.part |= {"voice.lfo.amplitude_depth": drawn.whole(20, 99), "voice.lfo.pitch_depth": drawn.whole(10, 60)}
        self.part |= {f"voice.op{k}.amplitude_sensitivity": drawn.whole(0, 3) for k in range(1, 7)}
        self.part |= {"function.breath_controller.range": 40, "function.breath_controller.assign.amplitude": 1}
        self.part |= {"function.pitch_bend_range": drawn.whole(1, 12), "voice.feedback": drawn.whole(0, 5)}
        self.settings |= {"scaling.key": drawn.pick([0, 0, 2]), "control.glide_s": drawn.pick([0.002, 0.005, 0.01])}
        ends = dict.fromkeys(("break_point", "left_depth", "right_depth", "fine"), (0, 99))
        ends |= {"output_level": (0, 90), "velocity_sensitivity": (0, 7), "amplitude_sensitivity": (0, 3)}
        ends |= {"coarse": (0, 5), "detune": (0, 14)}
        own = {"voice.transpose": (12, 36), "part.note_shift": (-12, 12), "voice.feedback": (0, 6)}
        own |= {"voice.pitch_sensitivity": (0, 7), "function.pitch_bend_range": (0, 12)}
        own |= {f"voice.lfo.{name}_depth": (0, 99) for name in ("pitch", "amplitude")}
        own |= {f"function.{name}.range": (0, 99) for name in ("modulation_wheel", "breath_controller")}
        if self.number % 3 == 2:
            own["function.pitch_bend_step"] = (0, 5)
        for index in range(4):
            last = self.patches[-1] if self.patches else {}
            taken = [f"voice.op{drawn.whole(1, 6)}.{drawn.pick(list(ends))}" for _ in range(3)]
            taken += [drawn.pick(list(own)) for _ in range(2)]
            patch = dict(last)
            for name in taken:
                low, high = own.get(name) or ends[name.rsplit(".", 1)[-1]]
                patch[name] = drawn.whole(low, high) if drawn.whole(0, 1) else low + (high - low) * drawn.share()
            self.patches.append(patch)
            self.move("values", index)
        # The input takes them in their order.
        samples = sorted(event[0] for event in self.events if event[1] == "values")
        self.events = [event for event in self.events if event[1] != "values"]
        self.events += [(sample, "values", (index,)) for index, sample in enumerate(samples)]
        self.move("wheel", drawn.share())
        self.move("breath", drawn.share())
        self.move("bend", 2 * drawn.share() - 1)
        self.move("tune", drawn.whole(-90, 90))
        self.move("a4", 430 + 20 * drawn.share())

    def targets(self) -> None:
        """New values of the envelopes' rates, levels and rate scalings while notes sound, in every segment, while they
        hold and at rest, some while others are on their way, and at times another patch among them."""
        drawn = self.drawn
        self.settings |= {"eg.rate_law": self.number % 2, "scaling.rate_key": drawn.whole(0, 1)}
        self.settings["control.glide_s"] = drawn.pick([0.002, 0.005, 0.01])
        if self.number % 4 == 1:
            self.settings["eg.attack_jump"] = 0
        if self.number % 3 == 0:
            self.part |= {f"voice.pitch_eg.rate.{i}": drawn.whole(60, 90) for i in (1, 2, 3, 4)}
            self.part |= {f"voice.pitch_eg.level.{i}": drawn.whole(40, 60) for i in (1, 2, 3, 4)}
        self.part |= {f"voice.op{k}.eg.rate.{i}": drawn.whole(65, 99) for k in range(1, 7) for i in (1, 2, 3, 4)}
        self.part |= {f"voice.op{k}.eg.level.4": drawn.pick([0, 0, 40, 60]) for k in range(1, 7)}
        for index in range(5):
            patch = dict(self.patches[-1]) if self.patches else {}
            if self.number % 3 == 0:
                kind = drawn.pick(["level", "level", "rate"])
                patch[f"voice.pitch_eg.{kind}.{drawn.whole(1, 4)}"] = 40 + 20 * drawn.share() if kind == "level" else 70
            for _ in range(5):
                name, i = f"voice.op{drawn.whole(1, 6)}", drawn.whole(1, 4)
                if drawn.whole(0, 3) == 0:
                    patch[f"{name}.eg.rate.{i}"] = drawn.whole(50, 110)
                elif drawn.whole(0, 6) == 0:
                    patch[f"{name}.rate_scaling"] = 7 * drawn.share()
                elif drawn.whole(0, 6) == 0:
                    patch[f"{name}.output_level"] = drawn.whole(50, 90)
                else:
                    patch[f"{name}.eg.level.{i}"] = drawn.pick(
                        [99 * drawn.share(), drawn.whole(40, 99), drawn.share(), 0]
                    )
            self.patches.append(patch)
            self.move("patch" if index == 3 and self.number % 4 == 1 else "values", index)
        samples = sorted(event[0] for event in self.events if event[1] in ("values", "patch"))
        kinds = [event[1] for event in self.events if event[1] in ("values", "patch")]
        self.events = [event for event in self.events if event[1] not in ("values", "patch")]
        self.events += [(at, kind, (index,)) for index, (at, kind) in enumerate(zip(samples, kinds, strict=True))]

    def rested(self, k: int, beside: float = 0.25) -> float:
        """A level a quarter of a step above the DX7's floor, or as far beside it as is said, of an operator that the
        velocity does not move."""
        self.part[f"voice.op{k}.velocity_sensitivity"] = 0
        offset = 4304 - 16 * (15 + 2 * (127 - float(curve_at(int(self.part[f"voice.op{k}.output_level"])))))
        found = {step: float(target_at(step)) + offset for step in range(1, 100)}
        low = next(step for step in range(1, 99) if found[step] <= 16 < found[step + 1])
        return low + (16 + beside - found[low]) / (found[low + 1] - found[low])

    def waits(self) -> None:
        """Segments that move by less than a step and wait, some of them down to the DX7's floor, or that go on below
        it, before one that is heard, and some that rise and are over where they meet their target, their targets and
        their rates set out on lines meanwhile, some by less than a step again and some by a few, with a jump at a
        rise's start and without."""
        drawn = self.drawn
        self.settings |= {"eg.rate_law": self.number % 2, "scaling.rate_key": drawn.whole(0, 1)}
        self.settings |= {"eg.attack_jump": int(self.number % 3 > 0)}
        self.settings["control.glide_s"] = drawn.pick([0.002, 0.005, 0.01])
        steps = [0, 0, 0.005, -0.005, 0.02, -0.02]
        for k in range(1, 7):
            name, low, high = f"voice.op{k}.eg", drawn.whole(3, 24), drawn.whole(60, 97)
            beside = [level + drawn.pick(steps) for level in (low, high)]
            floor = self.rested(k) if drawn.whole(0, 2) == 0 else None
            levels = drawn.pick(
                [
                    [high, beside[1], low, 0],
                    [low, beside[0], high, low],
                    [high, low, beside[0], high],
                    [high, beside[1]] * 2,
                    [low, high, beside[0], high],
                    [low, high, beside[0], high],
                ]
            )
            if floor is not None:
                levels = [floor, max(floor - drawn.whole(1, 3), 0), high, floor]
            self.part |= {f"{name}.level.{i}": level for i, level in enumerate(levels, 1)}
            self.part |= {f"{name}.rate.{i}": drawn.whole(70, 90) for i in (1, 2, 3, 4)}
        for index in range(6):
            patch = dict(self.patches[-1]) if self.patches else {}
            for _ in range(4):
                name, i = f"voice.op{drawn.whole(1, 6)}.eg", drawn.pick([1, 2, 2, 2, 3, 4])
                if drawn.whole(0, 3) == 0:
                    patch[f"{name}.rate.{i}"] = drawn.whole(60, 99)
                else:
                    level = patch.get(f"{name}.level.{i}", self.part[f"{name}.level.{i}"])
                    patch[f"{name}.level.{i}"] = max(level + drawn.pick([*steps, 1, -1, 2, -2, 8, -8]), 0)
            self.patches.append(patch)
            self.move("values", index)
        samples = sorted(event[0] for event in self.events if event[1] == "values")
        self.events = [event for event in self.events if event[1] != "values"]
        self.events += [(at, "values", (index,)) for index, at in enumerate(samples)]

    def faint(self, k: int) -> tuple[list[float], list[float]]:
        """The first three levels of an operator and how far they go, below a level of 1: of one that waits about the
        DX7's floor, where only the loudest have such a level, or that holds one that goes to silence, or comes from
        there or from near it."""
        drawn, course = self.drawn, (k // 2 + self.number) % 3
        self.part |= {f"voice.op{k}.output_level": 99, f"voice.op{k}.velocity_sensitivity": 7}
        if course == 0:
            low, high = (2 ** ((16 + beside - 4240 - float(target_at(1))) / 256) for beside in (-0.25, 0.25))
            up = self.number % 2
            return [high, low if up else high, 80], [0, (2 * up - 1) * high * drawn.share(), 0]
        level = 1 - drawn.share() / 2 if course == 1 else (1 - self.number % 2) / 1024
        way = -level if course == 1 else 1 - drawn.share() / 2
        # Without the jump none leaves silence, not even where its target sets out from there.
        still = level == 0 and self.settings["eg.attack_jump"] == 0
        return [level] * 3, [0, way, 0] if still else [0, 0, way]

    def about_the_floor(
        self, k: int, course: str, last: float, patch: dict[str, float]
    ) -> tuple[list[float], list[float], float]:
        """The first two levels of an operator and how far they go, and its last, of segments that come down to the
        DX7's floor, a level or less from above it or from within a step, or that wait there for a target that rises
        through it; without the jump from below it, at a rate on its way."""
        drawn, jumps, floor = self.drawn, self.settings["eg.attack_jump"], self.rested(k)
        levels = [floor + (drawn.share() if course == "beside" else 0), max(floor - 2, 1)]
        ways = [0 if jumps else -drawn.share(), -drawn.share()]
        last = last if jumps else drawn.whole(1, 9)
        if course == "past":
            levels[1], ways[1], last = self.rested(k, -0.25), 2 * drawn.share(), 0 if jumps else last
        if not jumps:
            patch[f"voice.op{k}.eg.rate.1"] = drawn.whole(50, 99)
            levels[0] = self.rested(k, -0.25) if course == "down" else levels[0]
        return levels, ways, last

    def meets(self) -> None:
        """Segments that come to targets on their way, some hundreds of steps from where they start or by less than one,
        and are over there, or wait at the DX7's floor before one that is heard: every level of every operator sets out
        at once, for so long that all of them are on their way to the end. Some rise by the jump alone, some come to
        that floor by a few steps, wait there for a target that rises through it or rise below it for longer than they
        wait, and at times the first operator, a carrier in every algorithm, is so loud that its attack passes its knee.
        In the last ones every other operator has levels below 1. The levels of some pitch envelopes go as well."""
        drawn = self.drawn
        jumps = self.number % 3 > 0
        self.settings |= {"eg.rate_law": self.number % 2, "scaling.rate_key": drawn.whole(0, 1)}
        self.settings |= {"eg.attack_jump": int(jumps), "control.glide_s": drawn.pick([0.03, 0.05])}
        if self.number > 8:
            self.settings["control.glide_s"] = 0.01
        patch: dict[str, float] = {}
        for k in range(1, 7):
            name, top = f"voice.op{k}.eg", drawn.whole(72, 92)
            levels = [top, top + drawn.pick([-7, -5, -3, -2, 2, 4]), top + drawn.whole(-7, 5), drawn.pick([0, 50, 90])]
            ways = [drawn.whole(-6, 5) + drawn.share() for _ in levels]
            course = drawn.pick(["far"] * 3 + ["near"] * 2 + ["down", "past", "beside"])
            if self.number > 8 and k % 2:
                levels[:3], ways[:3] = self.faint(k)
                # From silence, where the first are of a level of 0.
                levels[3], ways[3] = (levels[3], ways[3]) if levels[0] > 0 else (0, 0)
            elif k == 1 and self.number % 2 == 0:
                self.part |= {f"voice.op{k}.output_level": 99, f"voice.op{k}.velocity_sensitivity": 0}
                levels[0], ways[0] = 112, -4 * drawn.share()
            elif course == "near":
                # Between an odd level and the next lie 64 steps.
                way = drawn.share() / 4
                levels[:2], ways[:2] = [top | 1, (top | 1) + (1 + 3 * drawn.share()) / 256], [way, way]
            elif course != "far":
                levels[:2], ways[:2], levels[3] = self.about_the_floor(k, course, levels[3], patch)
            slow = k == 2 and self.number > 8 and not jumps
            if slow:
                # One whose target leaves it behind on its way up, though that lies below the jump's level.
                levels, ways = [50] * 4, [45, 0, 0, 0]
            own = {1: 50} if slow else {2: 80} if levels[0] == 0 and not jumps else {}
            for i, (level, way) in enumerate(zip(levels, ways, strict=True), 1):
                self.part[f"{name}.level.{i}"], patch[f"{name}.level.{i}"] = level, max(level + way, 0)
                rate = 99 if levels[0] < 1 and i < 3 else drawn.whole(66, 92)
                self.part[f"{name}.rate.{i}"] = own.get(i, rate)
        if self.number % 3 == 2:
            # The pitch envelope's too, which come to levels near one another, some going faster than it does.
            for i in range(1, 5):
                name = f"voice.pitch_eg.level.{i}"
                self.part |= {f"voice.pitch_eg.rate.{i}": 99, name: 50 + 2 * drawn.share()}
                patch[name] = 50 + drawn.pick([3, 20]) * (2 * drawn.share() - 1)
        self.patches.append(patch)
        if self.number > 8:
            self.events = [(at, kind, (*on[:1], 127) if kind == "on" else on) for at, kind, on in self.events]
        self.events.append((drawn.whole(1 if self.number < 9 else 3, 120 if jumps else 4), "values", (0,)))

    def speeds(self) -> None:
        """New values of the LFO's speed and its delay and of the portamento's TIME, while a wave, a fade and a glide
        are under way, and some while others are on their way; in some a glide so short that it comes to its target
        meanwhile."""
        drawn, short = self.drawn, self.number % 3 == 2
        self.swinging()
        self.part |= {"voice.lfo.speed": drawn.whole(40, 99), "voice.lfo.delay": drawn.whole(0, 6)}
        self.part |= {"voice.lfo.pitch_depth": drawn.whole(20, 80), "voice.pitch_sensitivity": drawn.whole(2, 6)}
        self.part |= {"voice.lfo.amplitude_depth": drawn.whole(0, 80), "function.portamento_time": drawn.whole(10, 60)}
        self.part |= {f"voice.op{k}.amplitude_sensitivity": drawn.whole(0, 3) for k in range(1, 7)}
        self.part |= {"function.portamento_time": 1} if short else {}
        self.settings |= {"control.glide_s": drawn.pick([0.002, 0.005, 0.01])}
        self.settings |= {"scaling.rate_key": drawn.whole(0, 1), "scaling.key": 2 * drawn.whole(0, 1)}
        second = (drawn.whole(20, 500), "on", (51 if short else 70, 90))
        self.events = [(0, "foot", (1,)), (0, "on", (48, 100)), second]
        if drawn.whole(0, 1):
            self.events.append((drawn.whole(900, 1500), "off", (48,)))
        ends = {"voice.lfo.speed": (0, 99), "voice.lfo.delay": (0, 12)}
        ends["function.portamento_time"] = (0, 2) if short else (1, 80)
        samples = sorted(drawn.whole(1, self.length) for _ in range(5))
        for index, sample in enumerate(samples):
            patch = dict(self.patches[-1]) if self.patches else {}
            for name, (low, high) in ends.items():
                if drawn.whole(0, 2):
                    patch[name] = drawn.whole(low, high) if drawn.whole(0, 1) else low + (high - low) * drawn.share()
            self.patches.append(patch)
            whole = index == 3 and self.number % 4 == 1
            self.events.append((sample, "patch" if whole else "values", (index,)))

    def hosted(self) -> None:
        """The same three kinds of new values, most of them along a host's lines, each as long as the host says, and a
        note that starts while they are on their way."""
        getattr(self, ("numbers", "targets", "speeds")[self.number % 3])()
        drawn, moved = self.drawn, ("values", "wheel", "breath", "bend", "tune", "a4")
        for place, (sample, kind, numbers) in enumerate(self.events):
            if kind in moved and drawn.whole(0, 3):
                samples = drawn.whole(40, 1200) if drawn.whole(0, 2) else 40 + 1000 * drawn.share()
                self.events[place] = (sample, f"line {kind}", (samples, *numbers))
        first = min(sample for sample, kind, _ in self.events if kind == "line values")
        self.events.append((first + drawn.whole(1, 300), "on", (75, 110)))
        self.move("gain", 0.2 + drawn.share())
        self.events[-1] = (self.events[-1][0], "line gain", (drawn.whole(40, 900), *self.events[-1][2]))

    def joins(self) -> None:
        """The same three kinds, each of its own value first and then, while that is on its way, of a host's curve from
        one point to the next; the wheel, the bend, the tunes and the gain as well, and notes that start meanwhile."""
        getattr(self, ("numbers", "targets", "speeds")[self.number % 3])()
        drawn = self.drawn
        self.settings["control.glide_s"] = drawn.pick([0.005, 0.01, 0.02])
        ends = {"wheel": (0, 1), "bend": (-1, 1), "tune": (-100, 100), "a4": (430, 450), "gain": (0.2, 1)}
        self.events = [event for event in self.events if event[1] not in ("values", "patch", *ends)]
        for kind in ("values", *ends):
            at = drawn.whole(100, 700)
            for index in range(len(self.patches)):
                low, high = ends.get(kind, (0, 0))
                numbers = (index,) if kind == "values" else (low + (high - low) * drawn.share(),)
                if index == 0:
                    self.events.append((at, kind, numbers))
                    at += drawn.whole(0, 150)
                    continue
                over = drawn.whole(1, 500)
                self.events.append((at, f"line {kind}", (over, *numbers)))
                at += over
        self.events += [(drawn.whole(100, 1500), "on", (drawn.whole(40, 80), 100)) for _ in range(2)]

    def factors(self) -> None:
        """Edges with factors of their own, a loop's among them, which new values move past 0 and beyond 1 while notes
        sound, in lines of the notes' own or a host's; the factor of an edge that there is not; and at times another
        patch, whose factors are there at once."""
        drawn = self.drawn
        algorithm = (4, 6, 22, 19, 1, 16, 12, 30, 5, 2)[self.number]
        self.part |= {"voice.algorithm": algorithm, "voice.feedback": drawn.whole(3, 5)}
        self.settings["control.glide_s"] = drawn.pick([0.002, 0.005, 0.01])
        if self.number in {2, 8}:
            # Its loop's gain is 1.76 where its factor is 1.
            self.part["voice.feedback"] = 6
            self.part |= {f"voice.op6.{name}": 0 for name in ("left_depth", "right_depth", "velocity_sensitivity")}
            self.part["voice.op6.output_level"] = 92
        edges = [edge(*pair) for pair in Graph(self.part).edges]
        self.part |= {name: 2 * drawn.share() - 1 for name in edges if drawn.whole(0, 2)}
        self.part[edge(0, 5)] = 0.25
        for index in range(4):
            patch = dict(self.patches[-1]) if self.patches else {}
            for _ in range(3):
                patch[drawn.pick(edges)] = drawn.pick([0, 1, -1, *(3 * drawn.share() - 1.5 for _ in range(4))])
            if index == 3 and self.number % 5 == 4:
                patch["voice.algorithm"] = drawn.whole(1, 32)
            self.patches.append(patch)
        samples = sorted(self.at() for _ in self.patches)
        for index, sample in enumerate(samples):
            if index == 3 and self.number % 5 == 4:
                self.events.append((sample, "patch", (index,)))
            elif self.number % 3 == 1:
                self.events.append((sample, "line values", (drawn.whole(40, 900), index)))
            else:
                self.events.append((sample, "values", (index,)))

    def own_graph(self, number: int) -> tuple[tuple[Pair, ...], tuple[Pair, ...], tuple[int, ...]]:
        """A random graph: modulations along an order of its operators, and feedback edges against it, two at the least
        that close loops with one another; for some numbers loops apart from one another, or a feedback edge that
        closes none."""
        drawn = self.drawn
        while True:
            along = sorted(range(OPERATORS), key=lambda _: drawn.share())
            pairs = [(a, b) for i, a in enumerate(along) for b in along[i + 1 :]]
            modulations = tuple(pair for pair in pairs if drawn.share() < 0.35)
            against = [(b, a) for a, b in pairs] + [(k, k) for k in range(OPERATORS)]
            fed = tuple(pair for pair in against if drawn.share() < 0.2)
            carriers = tuple(k for k in range(OPERATORS) if drawn.share() < 0.4) or (along[-1],)
            graph = Graph({GRAPH: (modulations, fed, carriers)})
            several = [round_ for round_ in graph.rounds() if graph.along(round_) is None]
            open_ones = len(fed) - len(graph.closing)
            if several and len(fed) <= 5 and len(graph.rounds()) >= 1 + number % 2 and open_ones == (number % 5 == 4):
                return modulations, fed, carriers

    def loops(self) -> None:
        """Graphs of a part's own whose loops several feedback edges close, their gain passing the onset of the lag and
        1 as the envelopes go; with new values of FB and of the edges' factors, and at times another graph."""
        drawn = self.drawn
        self.settings["control.glide_s"] = drawn.pick([0.002, 0.005, 0.01])
        self.part[GRAPH] = self.own_graph(self.number)
        for k in range(1, OPERATORS + 1):
            name = f"voice.op{k}"
            still = ("left_depth", "right_depth", "velocity_sensitivity", "rate_scaling")
            self.part |= {f"{name}.{number}": 0 for number in still}
            self.part |= {f"{name}.output_level": drawn.whole(62, 90), f"{name}.eg.level.1": 99}
        graph = Graph(self.part)
        edges = [edge(*pair) for pair in graph.edges]
        self.part |= {name: 2 * drawn.share() - 1 for name in edges if drawn.whole(0, 1)}
        # The FB at which the loops' largest gain is between 1 and 2 at the operators' loudest.
        levels = [int(self.part[f"voice.op{k}.output_level"]) for k in range(1, OPERATORS + 1)]
        gains = np.array([2 * np.exp2(Real(curve_at(level) - 127) / 8) for level in levels], dtype=Real)
        factors = {pair: np.asarray(self.part.get(edge(*pair), 1.0), dtype=Real) for pair in graph.edges}

        def lags(kappa: Real) -> bool:
            """Whether a loop gain is 1 where kappa is so much."""
            fed = {pair: kappa * factor if pair in graph.fed else factor for pair, factor in factors.items()}
            return any(loop_gain(graph.grown(round_, gains, fed)) is None for round_ in graph.rounds())

        low, high = Real(0), Real(1)
        for _ in range(40):
            middle = (low + high) / 2
            low, high = (low, middle) if lags(middle) else (middle, high)
        self.part["voice.feedback"] = min(float(np.log2(high * (1 + drawn.share()))) + 8, 8.0)
        for index in range(4):
            patch = dict(self.patches[-1]) if self.patches else {}
            for _ in range(2):
                patch[drawn.pick(edges)] = drawn.pick([0, 1, -1, *(2 * drawn.share() - 1 for _ in range(3))])
            patch["voice.feedback"] = self.part["voice.feedback"] + drawn.share() - 0.5
            if index == 3 and self.number % 4 == 3:
                patch[GRAPH] = self.own_graph(0)
            self.patches.append(patch)
        samples = sorted(self.at() for _ in self.patches)
        for index, sample in enumerate(samples):
            self.events.append((sample, "patch" if GRAPH in self.patches[index] else "values", (index,)))

    def any_graph(self, count: int) -> tuple[tuple[Pair, ...], tuple[Pair, ...], tuple[int, ...]]:
        """A random graph of so many operators: modulations along an order of them, about as many as these are, and some
        feedback edges against it or from an operator to itself."""
        drawn = self.drawn
        along = sorted(range(count), key=lambda _: drawn.share())
        pairs = [(a, b) for i, a in enumerate(along) for b in along[i + 1 :]]
        modulations = tuple(pair for pair in pairs if drawn.share() < 2 / count)
        against = [(b, a) for a, b in pairs] + [(k, k) for k in range(count)]
        fed = tuple(pair for pair in against if drawn.share() < 1 / count**1.5)
        carriers = tuple(k for k in range(count) if drawn.share() < 0.3) or (along[-1],)
        return modulations, fed, carriers

    def more(self) -> None:
        """Fewer operators than a voice has, and more, which a part has of its own, in an algorithm, of which the lines
        between those are left that are played, and in graphs of its own; with new values of their numbers and of the
        edges' factors, and at times another graph."""
        drawn, count = self.drawn, (8, 4, 12, 7, 2, 9, 5, 16)[self.number]
        self.settings |= {PLAYED: count, "control.glide_s": drawn.pick([0.002, 0.005, 0.01])}
        self.part |= drawn.operators((40, 74), scaled=self.number % 2 == 0, numbers=range(OPERATORS + 1, count + 1))
        self.swinging()
        self.part["voice.lfo.amplitude_depth"] = drawn.whole(20, 80)
        self.part |= {f"voice.op{k}.amplitude_sensitivity": drawn.whole(0, 3) for k in range(1, count + 1)}
        if self.number not in {1, 4}:
            self.part[GRAPH] = self.any_graph(max(count, OPERATORS))
        if self.number % 4 == 3:
            # Loops, where there are any, whose gain comes near to 1 or passes it.
            self.part["voice.feedback"] = 7
            self.part |= {f"voice.op{k}.output_level": drawn.whole(70, 88) for k in range(1, count + 1)}
        edges = [edge(*pair) for pair in Graph(self.part | {PLAYED: count}).edges]
        ends = {"output_level": (30, 74), "fine": (0, 99), "detune": (0, 14), "velocity_sensitivity": (0, 7)}
        for index in range(3):
            patch = dict(self.patches[-1]) if self.patches else {}
            for _ in range(3):
                name = drawn.pick(list(ends))
                low, high = ends[name]
                patch[f"voice.op{drawn.whole(1, count)}.{name}"] = low + (high - low) * drawn.share()
            if edges:
                patch[drawn.pick(edges)] = 2 * drawn.share() - 1
            if index == 2 and self.number in {0, 5}:
                patch[GRAPH] = self.any_graph(count)
            self.patches.append(patch)
        samples = sorted(self.at() for _ in self.patches)
        for index, sample in enumerate(samples):
            self.events.append((sample, "patch" if GRAPH in self.patches[index] else "values", (index,)))

    def high(self) -> None:
        """Every law that moves a voice at the highest rates, in turn, over as long a time as at the others, so that a
        sample is a small part of whatever moves and the kernel is thousands of them long."""
        drawn = self.drawn
        self.rate = HIGH_RATES[self.number % 2]
        self.length *= self.rate // 48000
        self.events = drawn.notes(self.length, 2)
        self.first = int(self.events[0][2][0])
        getattr(self, ("vibrato", "tremolo", "numbers", "lag", "hosted", "targets", "glides", "speeds")[self.number])()


KINDS = ("tremolo", "vibrato", "glides", "rates", "scaling", "lag", "ends", "volumes", "changes")


def run(scenario: Scenario) -> list[str]:
    """A scenario's lines."""
    mpmath.mp.prec = 200
    drawn = Drawn(splitmix64(SEED ^ sum(ord(letter) * 131**k for k, letter in enumerate(scenario.name)) % 2**64))
    after = {min(event[0] + drawn.whole(0, 90), scenario.length) for event in scenario.events}
    checks = sorted({drawn.whole(0, scenario.length) for _ in range(CHECKS)} | after)
    lines = list(scenario.lines())
    for sample, (value, bound) in zip(checks, Model(scenario).outputs(checks), strict=True):
        lines.append(f"output {sample} {to_bits(value):016x} {to_bits(bound):016x}")
    return lines


def drafts() -> list[Scenario]:
    """Every scenario."""
    drawn = Drawn(splitmix64(SEED))
    scenarios: list[Scenario] = [Draft(drawn, kind, number) for number in range(6) for kind in KINDS]
    scenarios += [Draft(drawn, kind, number) for kind in ("fast", "share", "rides") for number in range(3)]
    scenarios += [Draft(drawn, "numbers", number) for number in range(12)]
    scenarios += [Draft(drawn, "targets", number) for number in range(12)]
    scenarios += [Draft(drawn, "waits", number) for number in range(12)]
    # Drawn apart, so that they leave the others as they are.
    others = Drawn(splitmix64(SEED ^ 1))
    scenarios += [Draft(others, "meets", number) for number in range(13)]
    scenarios += [Draft(drawn, "speeds", number) for number in range(12)]
    others = Drawn(splitmix64(SEED ^ 2))
    scenarios += [Draft(others, "hosted", number) for number in range(12)]
    others = Drawn(splitmix64(SEED ^ 3))
    scenarios += [Draft(others, "high", number) for number in range(8)]
    others = Drawn(splitmix64(SEED ^ 4))
    scenarios += [Draft(others, "joins", number) for number in range(9)]
    others = Drawn(splitmix64(SEED ^ 5))
    scenarios += [Draft(others, "factors", number) for number in range(10)]
    others = Drawn(splitmix64(SEED ^ 6))
    scenarios += [Draft(others, "loops", number) for number in range(10)]
    others = Drawn(splitmix64(SEED ^ 7))
    scenarios += [Draft(others, "more", number) for number in range(8)]
    for scenario in scenarios:
        del scenario.drawn
    return scenarios


def main() -> None:
    """Write the file, or the lines of the scenarios that are named."""
    scenarios, names = drafts(), sys.argv[1:]
    with ProcessPoolExecutor(max_workers=4) as pool:
        found = pool.map(run, [scenario for scenario in scenarios if not names or scenario.name in names])
        text = HEADER + "\n".join(itertools.chain.from_iterable(found)) + "\n"
    if names:
        sys.stdout.write(text)
    else:
        OUTPUT.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()

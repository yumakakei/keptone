#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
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
2^-47 of the carriers' gains beside it for its panels, its lag and its kernel.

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
from pathlib import Path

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
from pitch_references import detune_of, fixed_detune, phi, ratio_of
from portamento_references import kappa as glide_speed
from stretch_references import read_algorithms

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "signal.txt"
SEED = 0x7369676E616C
RATES = (44100, 48000, 96000)
CHECKS = 20
OPERATORS = 6
NODES = 32
VARIANTS = 1 + 2 * OPERATORS
MOVED = 2.0**-40
ROUNDINGS = 8 * 16 * 2.0**-53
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
LIMIT = Fraction(255, 256)

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/signal_references.py; do not edit.
# Every number but a sample or a choice is the binary64 bits in hexadecimal:
#   scenario name rate samples: a part of VOICE INIT, but for
#   setting name choice, or setting name =number: a setting,
#   with name number: a parameter of the part,
#   patch: the part again, but for the lines "with" that follow, which an event brings in,
#   event sample kind numbers: its input,
#   output sample value bound: the output that stands for an instant, a latency after it, as the
#     binary64 nearest to its exact value, and the bound of keptone-engine's error
"""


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
LOG2_A4 = mpmath.log(440, 2)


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
    ends = {int(key): (at(int(key)), at(int(key) + 1)) for key in {*place.tolist()}}
    below, above = (np.array([ends[int(key)][side] for key in place], dtype=Real) for side in (0, 1))
    return below + (above - below) * (keys - place)


class Way:
    """A number that moves in straight lines (MATH §7.1)."""

    def __init__(self, start: float) -> None:
        """One at rest."""
        self.pieces = [(-NEVER, real(start), real(start), Real(0))]

    def turn(self, at: Real, to: float | Fraction, length: Real) -> None:
        """Has it go to a number from an instant on, but where it goes there already."""
        to = real(to)
        if self.pieces[-1][2] == to:
            return
        self.pieces.append((Real(at), self.at(np.array([at], dtype=Real), Real(at))[0], to, length))

    def at(self, times: Array, middle: Real) -> Array:
        """It at times on the line that holds an instant."""
        start, low, high, length = next(piece for piece in reversed(self.pieces) if piece[0] <= middle)
        if length == 0 or middle >= start + length:
            return np.full_like(times, high)
        return low + (high - low) * ((times - start) / length)

    def cuts(self) -> list[Real]:
        """The instants at which a line begins or ends."""
        return [instant for start, _, _, length in self.pieces[1:] for instant in (start, start + length)]

    def crossings(self, values: list[Fraction]) -> list[Real]:
        """The instants at which it passes some values."""
        found = []
        for k, (start, low, high, length) in enumerate(self.pieces[1:], 1):
            end = start + length
            if k + 1 < len(self.pieces):
                end = min(end, self.pieces[k + 1][0])
            for value in values:
                if length > 0 and high != low:
                    instant = start + length * ((real(value) - low) / (high - low))
                    if start < instant < end:
                        found.append(instant)
        return found


CONTROLLERS = {
    "wheel": "function.modulation_wheel",
    "pedal": "function.foot_controller",
    "breath": "function.breath_controller",
    "aftertouch": "function.aftertouch",
}


def initial() -> dict[str, float]:
    """The parameters that the laws here take, as VOICE INIT and Keptone's own function data have them."""
    part = {f"voice.pitch_eg.rate.{i}": 99.0 for i in (1, 2, 3, 4)}
    part |= {f"voice.pitch_eg.level.{i}": 50.0 for i in (1, 2, 3, 4)}
    part |= {"voice.algorithm": 1.0, "voice.feedback": 0.0, "voice.pitch_sensitivity": 3.0, "voice.transpose": 24.0}
    part |= {"voice.lfo.speed": 35.0, "voice.lfo.delay": 0.0, "voice.lfo.pitch_depth": 0.0}
    part |= {"voice.lfo.amplitude_depth": 0.0, "voice.lfo.sync": 1.0, "voice.lfo.wave": 0.0}
    part |= {"function.pitch_bend_range": 2.0, "function.pitch_bend_step": 0.0, "function.portamento_time": 0.0}
    for name in CONTROLLERS.values():
        part |= {f"{name}.range": 0.0, f"{name}.assign.pitch": 0.0, f"{name}.assign.amplitude": 0.0}
        part |= {f"{name}.assign.eg_bias": 0.0}
    part |= {"function.modulation_wheel.range": 99.0, "function.modulation_wheel.assign.pitch": 1.0}
    zeros = ("break_point", "left_depth", "right_depth", "left_curve", "right_curve", "rate_scaling", "mode", "fine")
    for k in range(1, OPERATORS + 1):
        name = f"voice.op{k}"
        part |= {f"{name}.eg.rate.{i}": 99.0 for i in (1, 2, 3, 4)}
        part |= {f"{name}.eg.level.{i}": 99.0 if i < 4 else 0.0 for i in (1, 2, 3, 4)}
        part |= {f"{name}.{zero}": 0.0 for zero in (*zeros, "amplitude_sensitivity", "velocity_sensitivity")}
        part |= {f"{name}.output_level": 99.0 if k == 1 else 0.0, f"{name}.coarse": 1.0, f"{name}.detune": 7.0}
        part |= {f"{name}.on": 1.0}
    return part


INIT = initial()
SETTINGS: dict[str, float] = {
    "eg.rate_law": 0,
    "param.level_glide_s": 0.002,
    "control.glide_s": 0.01,
    "lfo.scope": 0,
    "scaling.key": 0,
    "scaling.rate_key": 0,
    "output.gain": 0.5,
    "output.carrier_normalization": 0,
    "output.kernel_s": 0.005,
}
CHOICES = {"eg.rate_law", "lfo.scope", "scaling.key", "scaling.rate_key", "output.carrier_normalization"}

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
            yield f"setting {name} {int(value)}" if name in CHOICES else f"setting {name} ={to_bits(value):016x}"
        for name, value in self.part.items():
            yield f"with {name} {to_bits(float(value)):016x}"
        for patch in self.patches:
            yield "patch"
            for name, value in patch.items():
                yield f"with {name} {to_bits(float(value)):016x}"
        for sample, kind, numbers in self.events:
            yield " ".join([f"event {sample} {kind}", *(f"{to_bits(float(x)):016x}" for x in numbers)])


class Operator:
    """An operator's laws at a patch's parameters, as far as they hold still."""

    def __init__(self, part: dict[str, float], k: int, tuned: mpmath.mpf) -> None:
        """Operator k's, from 0 on, at the pitch that the tuning gives the key."""

        def get(name: str) -> float:
            return part[f"voice.op{k + 1}.{name}"]

        coarse, fine = Fraction(get("coarse")), Fraction(get("fine"))
        self.fixed = get("mode") == 1
        if self.fixed:
            spread = phi(coarse) + fine / 100
            bent = fixed_detune(Fraction(get("detune")), "msfa")
            pitch = mpmath.log(10, 2) * (mpmath.mpf(spread.numerator) / spread.denominator)
            self.pitch = pitch + mpmath.mpf(bent.numerator) / bent.denominator
        else:
            ratio = ratio_of(coarse, fine)
            self.pitch = tuned + detune_of(get("detune"), float(tuned))
            self.pitch += mpmath.log(mpmath.mpf(ratio.numerator) / ratio.denominator, 2)
        self.rates = [int(get(f"eg.rate.{i}")) for i in (1, 2, 3, 4)]
        self.targets = []
        for i in (1, 2, 3, 4):
            level = get(f"eg.level.{i}")
            self.targets.append(real(level_references.envelope(level) - 4256) if level > 0 else -NEVER)
        self.rate_scaling, self.velocity = int(get("rate_scaling")), int(get("velocity_sensitivity"))
        self.output_level, self.break_point = Fraction(get("output_level")), int(get("break_point"))
        self.sides = [(int(get(f"{side}_curve")), int(get(f"{side}_depth"))) for side in ("left", "right")]
        # A_max/8 alpha, A_max at its default.
        self.amplitude = real(256 * amplitude_sensitivity(get("amplitude_sensitivity")))
        self.on = get("on") == 1
        self.known: dict[int, Real] = {}
        self.known_paces: dict[tuple[int, int], Real] = {}

    def level_at(self, key: int) -> Real:
        """s(OL) and the scaling at a whole key, before lambda's limits (MATH §3.2)."""
        if key not in self.known:
            distance = level_references.group_at(key) + 1 - level_references.group_at(self.break_point + 20)
            curve, given = self.sides[1] if distance >= 1 else self.sides[0]
            scaling = Fraction(level_references.scaling_curve(curve, abs(distance)))
            most = min(127, math.floor(scaling * ((165 * given) // 64) / 256))
            # The curves in the order of their steps: -LIN, -EXP, +EXP, +LIN.
            level = level_references.curve(self.output_level) + (most if curve >= 2 else -most)
            self.known[key] = real(level)
        return self.known[key]

    def scaled(self, keys: Array) -> Array:
        """That at any keys, in lines between the whole ones (MATH §0.6)."""
        return between(keys, self.level_at)

    def total(self, keys: Array, velocity: float) -> tuple[Array, Array]:
        """32 lambda and the velocity's part at keys, before O's limit, and lambda before its own."""
        level = self.scaled(keys)
        moved = real(level_references.velocity_at(self.velocity, int(velocity)))
        return 32 * np.clip(level, 1, 127) + moved, level

    def offset(self, keys: Array, velocity: float) -> Array:
        """O at keys (MATH §3.2), minus infinity where the operator is silent."""
        total, level = self.total(keys, velocity)
        with np.errstate(divide="ignore"):
            return np.minimum(total, 4240) + 256 * np.log2(np.clip(level, 0, 1))

    def paces(self, stage: int, keys: Array) -> Array:
        """q of a segment's rate at keys (MATH §4.1), which a rate beyond its scale takes past 63 (§0.7)."""

        def at(key: int) -> Real:
            if (stage, key) not in self.known_paces:
                rate = self.rates[stage]
                whole, on_scale = (
                    eg_references.unbounded(each, self.rate_scaling, key) for each in (rate, min(rate, 99))
                )
                q = min(63, on_scale) + whole - on_scale
                self.known_paces[stage, key] = Real(q)
            return self.known_paces[stage, key]

        return between(keys, at)

    def speeds(self, stage: int, keys: Array, law: int) -> Array:
        """rho at keys of the rates in steps a second (MATH §4.1)."""
        q, base = self.paces(stage, keys), Real(49096) / 4096
        if law == 1:
            return base * np.exp2(q / 4)
        quarter = np.floor(q / 4)
        return base * np.exp2(quarter) * (1 + (q - 4 * quarter) / 4)


class Envelope:
    """An operator's envelope (MATH §4), its own part of the level by the progress that it has made."""

    def __init__(self, operator: Operator, offset: Real) -> None:
        """One that starts its first segment from L4's level."""
        self.operator = operator
        self.begin(0, operator.targets[3], offset)

    def begin(self, stage: int, own: Real, offset: Real) -> None:
        """Starts a segment from a level."""
        self.stage, self.goes, self.counted, self.offset = stage, True, Real(0), offset
        self.anchor(own)

    def anchor(self, own: Real) -> None:
        """Sets out from a level toward the segment's target (MATH §4.2 to §4.4, §4.6)."""
        target, offset = self.operator.targets[self.stage], self.offset
        here, there = own + offset, target + offset
        seen, goal = max(here, Real(16)), max(there, Real(16))
        self.made, self.target, self.knee = Real(0), target, None
        rises = goal > seen or (goal == seen and there > here)
        if rises:
            start = seen if goal > seen else here
            if start < 1716:
                start = min(there, Real(1716))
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
        waits = Real(24 if self.stage == 0 else 480) * max(Real(0), 1 - abs(goal - seen)) - self.counted
        self.end = max(move, waits, Real(0)) if self.goes else None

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
        return self.levels(np.array([self.made], dtype=Real))[0]

    def goals(self) -> list[Real]:
        """The progresses to come at which its level changes its form, or its segment ends."""
        found = [self.end, self.knee, self.arrival]
        return [goal for goal in found if goal is not None and self.made < goal < NEVER]

    def finish(self, offset: Callable[[], Real]) -> None:
        """Goes on past the ends that its progress has come to."""
        while self.goes and self.made >= self.end:
            if self.stage < 2:
                self.begin(self.stage + 1, self.level(), offset())
            else:
                self.goes, self.end = False, None

    def release(self, offset: Real) -> None:
        """A key-off."""
        if self.stage != 3:
            self.begin(3, self.level(), offset)

    def change(self, operator: Operator) -> None:
        """New parameters (MATH §4.7)."""
        own = self.level()
        self.operator, self.counted = operator, self.counted + self.made
        self.anchor(own)


class PitchEnvelope:
    """The pitch envelope (MATH §5): straight lines between its levels."""

    def __init__(self, part: dict[str, float], at: Real, rate: int) -> None:
        """One at its first key-on."""
        self.levels = [real(pitch_level(part[f"voice.pitch_eg.level.{i}"])) for i in (1, 2, 3, 4)]
        self.speeds = [real(pitch_speed(part[f"voice.pitch_eg.rate.{i}"])) / rate for i in (1, 2, 3, 4)]
        self.begin(0, at, self.levels[3])

    def begin(self, stage: int, at: Real, level: Real) -> None:
        """A segment from a level, and those after it that end at once."""
        self.stage, self.start, self.level, self.goes = stage, Real(at), level, True
        distance = self.levels[stage] - level
        self.slope = np.sign(distance) * self.speeds[stage]
        self.end = self.start + abs(distance) / self.speeds[stage]
        if self.end <= self.start:
            self.finish()

    def finish(self) -> None:
        """What follows a segment's end."""
        if self.stage < 2:
            self.begin(self.stage + 1, self.end, self.levels[self.stage])
        else:
            self.level, self.start, self.slope = self.levels[self.stage], self.end, Real(0)
            self.goes, self.end = False, NEVER

    def pass_to(self, at: Real) -> None:
        """Goes on past its ends up to an instant."""
        while self.goes and self.end <= at:
            self.finish()

    def at(self, times: Array) -> Array:
        """Its level at times on the line that it is on."""
        return self.level + self.slope * (times - self.start)

    def release(self, at: Real) -> None:
        """A key-off."""
        if self.stage != 3:
            self.begin(3, at, self.at(np.array([at], dtype=Real))[0])


class Swing:
    """An LFO (MATH §6): its phase from its starts on, and its fades."""

    # How far apart in turns each wave's corners or edges lie, from its start on.
    WIDTHS = (Real("0.5"), Real(1), Real(1), Real("0.5"), None, Real(1))

    def __init__(self, part: dict[str, float], rate: int, seed: int) -> None:
        """A part's, from sample 0 on."""
        self.wave, self.rate, self.seed, self.base = int(part["voice.lfo.wave"]), rate, seed, 0
        self.sync, self.delay = part["voice.lfo.sync"] == 1, part["voice.lfo.delay"]
        self.step = real(frequency(part["voice.lfo.speed"])) / rate
        self.starts: list[tuple[Real, int]] = [(Real(0), 0)]
        self.fades: list[tuple[Real, list[Real] | None]] = []

    def fade_from(self, at: Real) -> None:
        """Starts its delay."""
        found = stages(self.delay)
        self.fades.append((Real(at), None if found is None else [real(stage) * self.rate for stage in found[0]]))

    def key_on(self, at: Real) -> None:
        """A key-on of its part's."""
        self.fade_from(at)
        if self.sync:
            self.starts.append((Real(at), self.draws(Real(at)) + 1))

    def own(self, at: Real, seed: int) -> Swing:
        """That of a voice that starts there under `lfo.scope = voice`."""
        voice = Swing.__new__(Swing)
        voice.__dict__.update(self.__dict__)
        voice.seed, voice.fades = seed, []
        voice.starts, voice.base = ([(Real(at), 0)], 0) if self.sync else (self.starts[:1], -self.draws(Real(at)))
        voice.fade_from(at)
        return voice

    def started(self, middle: Real) -> tuple[Real, int]:
        """Its last start by an instant."""
        return next(start for start in reversed(self.starts) if start[0] <= middle)

    def draws(self, at: Real) -> int:
        """The values that it has drawn since its first by an instant."""
        start, drawn = self.started(at)
        return drawn + int(np.floor(self.step * (at - start)))

    def shape(self, times: Array, middle: Real) -> Array:
        """Its wave at times about an instant within a cell of it."""
        start, _ = self.started(middle)
        whole = np.floor(self.step * (middle - start))
        turns = self.step * (times - start) - whole
        first = self.step * (middle - start) - whole < 0.5
        if self.wave == 0:
            return 1 - 4 * turns if first else 4 * turns - 3
        if self.wave in (1, 2):
            return (2 * turns - 1) * (1 if self.wave == 2 else -1)
        if self.wave == 4:
            return -np.sin(TAU * turns)
        if self.wave == 3:
            return np.full_like(times, -1 if first else 1)
        output = drawn_value(self.seed, (self.base + self.draws(middle) + 1) % 2**64)
        return np.full_like(times, real(sample_hold(output)))

    def fade(self, times: Array, middle: Real) -> Array:
        """w at times about an instant."""
        begun = [fade for fade in self.fades if fade[0] <= middle]
        if not begun or begun[-1][1] is None:
            return np.ones_like(times)
        start, (wait, rise) = begun[-1]
        if middle >= start + wait + rise:
            return np.ones_like(times)
        return np.zeros_like(times) if middle <= start + wait else (times - start - wait) / rise

    def cuts(self, end: Real) -> list[Real]:
        """The instants at which its wave or its fade changes its form."""
        found = [instant for start, stage in self.fades if stage for instant in (start + stage[0], start + sum(stage))]
        width = self.WIDTHS[self.wave]
        for k, (start, _) in enumerate(self.starts):
            until = self.starts[k + 1][0] if k + 1 < len(self.starts) else end
            count = 0 if width is None else int((until - start) * self.step / width)
            found.extend(start + (m + 1) * width / self.step for m in range(count))
        return found


class Graph:
    """An algorithm (MATH §8): what modulates each operator, the loop that its feedback edge closes and its
    carriers."""

    def __init__(self, algorithm: int) -> None:
        """An algorithm's, from 1 on."""
        modulations, (self.leaves, self.enters), self.carriers = read_algorithms()[algorithm - 1]
        self.modulators = [[a for a, b in modulations if b == k] for k in range(OPERATORS)]
        # From the operator that the feedback enters down to the one that it leaves.
        self.loop = list(range(self.enters, self.leaves - 1, -1))


@dataclass
class Step:
    """What a step gives: its nodes, each variant's output there, and at its end the phases, what the loop feeds back
    late and the envelopes' progresses; and how large its carriers' gains are."""

    times: Array
    outputs: Array
    turns: Array
    lagged: Array
    progress: list[Real]
    largest: float


class Voice:
    """A note as it goes on."""

    def __init__(self, model: Model, at: int, key: float, velocity: float) -> None:
        """Its key-on (MATH §13.2)."""
        self.model, self.key, self.velocity, self.now = model, key, velocity, Real(at)
        self.keys, self.volume = Way(0.0), Way(1.0)
        self.own = {name: Way(0.0) for name in CONTROLLERS}
        self.pitch = PitchEnvelope(model.part, self.now, model.rate)
        self.lfo = model.swing
        self.swung: list[Real] = []
        if model.settings["lfo.scope"] == 1:
            self.lfo = model.swing.own(self.now, drawn_value(streams(0, 0)[1], model.notes + 1))
            self.swung = sorted(self.lfo.cuts(model.end))
        self.take(model.part)
        self.glide = None
        if model.foot and model.glide_rate is not None and model.previous not in (None, self.transposed):
            self.glide = (self.now, Real(model.previous - self.transposed) / 12)
        self.turns = np.zeros((VARIANTS, OPERATORS), dtype=Real)
        self.lagged = np.zeros(VARIANTS, dtype=Real)
        self.kappa = Way(kappa(model.part))
        self.ramps: list[tuple[Real, Real] | None] = [None] * OPERATORS
        self.switches = [Way(float(op.on)) for op in self.operators]
        self.fading, self.released = None, False
        self.pitch.pass_to(self.now)
        self.envelopes = [Envelope(op, self.offset(k)) for k, op in enumerate(self.operators)]
        self.pass_ends()

    def take(self, part: dict[str, float]) -> None:
        """A patch's laws."""
        self.part, self.graph = part, Graph(int(part["voice.algorithm"]))
        self.transposed = self.key + int(part["voice.transpose"]) - 24
        tuned = LOG2_A4 + (mpmath.mpf(self.transposed) - 69) / 12
        self.operators = [Operator(part, k, tuned) for k in range(OPERATORS)]
        self.speeds = np.array([real(mpmath.power(2, op.pitch)) for op in self.operators], dtype=Real)
        self.pitch_depth = real(pitch_sensitivity(part["voice.pitch_sensitivity"]))

    # What moves it.

    def arrives(self) -> Real:
        """Where its glide is over."""
        start, offset = self.glide
        return start + np.log(1 + 4 * abs(offset)) / (4 * self.model.glide_rate)

    def glided(self, times: Array, middle: Real) -> Array:
        """What the portamento adds in octaves (MATH §7.3)."""
        if self.glide is None or middle >= self.arrives():
            return np.zeros_like(times)
        (start, offset), rate = self.glide, 4 * self.model.glide_rate
        return np.sign(offset) * ((abs(offset) + Real("0.25")) * np.exp(-rate * (times - start)) - Real("0.25"))

    def depths(self, goal: str, times: Array, middle: Real) -> tuple[Array, Real]:
        """What the controllers assigned to a goal give, and what they give at their far ends (MATH §7.1)."""
        total, ranges = np.zeros_like(times), Real(0)
        for name, function in CONTROLLERS.items():
            if self.part[f"{function}.assign.{goal}"] == 1:
                scale = real(depth(self.part[f"{function}.range"]))
                position = self.model.positions[name].at(times, middle) + self.own[name].at(times, middle)
                total, ranges = total + scale * np.minimum(position, 1), ranges + scale
        return total, ranges

    def swing(self, times: Array, middle: Real) -> Array:
        """The depth of the LFO's pitch before its limit (MATH §2.4)."""
        controlled = np.minimum(self.depths("pitch", times, middle)[0], real(LIMIT))
        return real(depth(self.part["voice.lfo.pitch_depth"])) * self.lfo.fade(times, middle) + controlled

    def moved(self, times: Array, middle: Real) -> tuple[Array, Array]:
        """What is added to an operator's constant pitch in the ratio mode beside what a fixed operator takes, and
        that (MATH §2.3, §2.4)."""
        slide = (self.model.bent(self.part, times, middle) + self.keys.at(times, middle)) / 12
        swung = np.minimum(self.swing(times, middle), real(LIMIT)) * self.lfo.shape(times, middle)
        return self.pitch.at(times) + self.glided(times, middle), slide + self.pitch_depth * swung

    def scaled(self, times: Array, middle: Real) -> Array:
        """The key of the level's scaling (MATH §2.6)."""
        if self.model.settings["scaling.key"] != 2:
            return np.full_like(times, self.transposed)
        return self.transposed + 12 * sum(self.moved(times, middle))

    def rated(self, times: Array, middle: Real) -> Array | None:
        """The key of the rates, none where it holds still at k' (MATH §2.6)."""
        if self.model.settings["scaling.rate_key"] == 1:
            return self.scaled(times, middle) if self.model.settings["scaling.key"] == 2 else None
        still = self.pitch.slope == 0 and self.pitch.level == 0
        if still and (self.glide is None or middle >= self.arrives()):
            return None
        return self.transposed + 12 * self.moved(times, middle)[0]

    def offsets(self, k: int, times: Array, middle: Real) -> Array:
        """An operator's offsets, a change's ramp in them (MATH §4.7)."""
        found = self.operators[k].offset(self.scaled(times, middle), self.velocity)
        if self.ramps[k] is not None and middle < self.ramps[k][0] + self.model.level_glide:
            start, moved = self.ramps[k]
            found = found - (1 - (times - start) / self.model.level_glide) * moved
        return found

    def offset(self, k: int) -> Real:
        """An operator's offset where it is."""
        return self.offsets(k, np.array([self.now], dtype=Real), self.now)[0]

    def attenuated(self, times: Array, middle: Real) -> tuple[Array, Array, Array, Array]:
        """The amplitude modulation's depth before its limits, that of its controllers, the EG bias before its least and
        the wave (MATH §7.2)."""
        controlled = self.depths("amplitude", times, middle)[0]
        swung = real(depth(self.part["voice.lfo.amplitude_depth"])) * self.lfo.fade(times, middle)
        given, ranges = self.depths("eg_bias", times, middle)
        return swung, controlled, min(real(LIMIT), ranges) - given, self.lfo.shape(times, middle)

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
            if self.model.law == 0:
                both = zip(self.operators, self.envelopes, strict=True)
                rows.extend(np.floor(op.paces(envelope.stage, rated) / 4) for op, envelope in both)
        if self.model.settings["scaling.key"] == 2:
            keys = self.scaled(times, middle)
            rows.append(np.floor(keys))
            for op in self.operators:
                total, level = op.total(keys, self.velocity)
                rows.extend([level > 127, level > 1, level > 0, total > 4240])
        return np.stack([row.astype(float) for row in rows])

    def corner(self, start: Real, end: Real, middle: Real) -> Real | None:
        """The first corner of its laws within a step."""
        edge = LEAST / 16
        times = np.concatenate([[start + edge], middle + (end - start) / 2 * X, [end - edge]])
        found = self.cells(times, middle)
        changes = np.nonzero((found[:, 1:] != found[:, :-1]).any(axis=0))[0]
        if not len(changes):
            return None
        first = int(changes[0])
        before = found[:, first]
        return halved(
            lambda at: bool((self.cells(np.array([at], dtype=Real), middle)[:, 0] != before).any()),
            times[first],
            times[first + 1],
        )

    # Its events.

    def pass_ends(self) -> None:
        """Goes on past the ends of the laws that it has come to."""
        self.pitch.pass_to(self.now)
        for k, envelope in enumerate(self.envelopes):
            envelope.finish(lambda k=k: self.offset(k))

    def act(self, kind: str, numbers: tuple[float, ...]) -> None:
        """An event that reaches it, at the instant to which it has come."""
        glide = self.model.control_glide
        if kind == "patch":
            self.change(self.model.patched(int(numbers[0])))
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
            self.keys.turn(self.now, numbers[1], glide)
        elif kind == "volume":
            self.volume.turn(self.now, numbers[1], glide)
        elif kind.startswith("own-"):
            self.own[kind[4:]].turn(self.now, numbers[1], glide)
        self.pass_ends()

    def change(self, part: dict[str, float]) -> None:
        """A new patch of its part's (MATH §4.7, §8.3, §8.5, §9.1)."""
        old, here = self.operators, np.array([self.now], dtype=Real)
        before = [self.offset(k) for k in range(OPERATORS)]
        self.take(part)
        self.kappa.turn(self.now, kappa(part), self.model.control_glide)
        for k, (was, op) in enumerate(zip(old, self.operators, strict=True)):
            keys = self.scaled(here, self.now)
            law = op.offset(keys, self.velocity)[0]
            if law != was.offset(keys, self.velocity)[0]:
                self.ramps[k] = (self.now, law - before[k])
            switch, on = self.switches[k], float(op.on)
            # Its factor takes the whole glide from 0 to 1 (MATH §8.5).
            switch.turn(self.now, on, self.model.level_glide * abs(on - switch.at(here, self.now)[0]))
            if (was.rates, was.rate_scaling, was.targets) != (op.rates, op.rate_scaling, op.targets):
                self.envelopes[k].change(op)

    def next_cut(self) -> Real:
        """The next instant at which one of its laws changes its form, as far as that is known."""
        after = [self.pitch.end]
        if self.glide is not None:
            after.append(self.arrives())
        after.extend(ramp[0] + self.model.level_glide for ramp in self.ramps if ramp is not None)
        ways = [self.keys, self.volume, self.kappa, *self.own.values(), *self.switches]
        after.extend(cut for way in ways for cut in way.cuts())
        after.extend(self.swung[bisect.bisect_right(self.swung, self.now + LEAST) :][:1])
        if self.fading is not None:
            after.append(self.fading + self.model.level_glide)
        still = np.array([self.now + LEAST], dtype=Real)
        if self.rated(still, still[0]) is None:
            keys = np.full(1, self.transposed, dtype=Real)
            for op, envelope in zip(self.operators, self.envelopes, strict=True):
                speed = op.speeds(envelope.stage, keys, self.model.law)[0] / self.model.rate
                after.extend(self.now + (goal - envelope.made) / speed for goal in envelope.goals())
        return min((cut for cut in after if cut > self.now + LEAST), default=NEVER)

    # Its steps.

    def step(self, end: Real) -> Step | Real | None:
        """A step up to an instant; or the instant within it at which a law has a corner; or none where the step is too
        long."""
        model, start = self.model, self.now
        half, middle = (end - start) / 2, (start + end) / 2
        times, short = middle + half * X, end - start <= LEAST
        found = None if short else self.corner(start, end, middle)
        if found is not None:
            return found
        steady, slide = self.moved(times, middle)
        lam = np.stack([slide if op.fixed else steady + slide for op in self.operators])
        tuned = np.array([0 if op.fixed else 1 for op in self.operators], dtype=Real)
        tuned = tuned * model.tune.at(times[:1], middle)[0]
        speeds = (self.speeds * np.exp2(tuned))[:, None] * np.exp2(lam) / model.rate
        key = self.rated(times, middle)
        progress, checks = [], [speeds]
        for op, envelope in zip(self.operators, self.envelopes, strict=True):
            keys = np.full_like(times, self.transposed) if key is None else key
            paces = op.speeds(envelope.stage, keys, model.law) / model.rate
            made, last = envelope.made + half * (UNTIL @ paces), envelope.made + half * (W @ paces)
            for goal in envelope.goals():
                if not short and last - goal > 1e-13 * max(goal, 1):
                    return start + half * (1 + self.meeting(envelope.made, goal, half * paces))
            progress.append((made, last))
            checks.append(paces)
        gains, sizes = self.gains(times, middle, [made for made, _ in progress])
        # A gain so small counts for nothing, and its own last places for less.
        sizes = np.maximum(sizes, NOTHING)
        own = self.turns[:, :, None] + half * model.pitched[:, :, None] * (speeds @ UNTIL.T)[None]
        fed = self.fed(gains, times, middle)
        if fed is not None and not short:
            edge = self.onset(fed[1])
            if edge is not None:
                return start + half * (1 + edge)
        sounded = self.sound(own, gains, fed, half)
        if sounded is None:
            return None
        outputs, lagged, more = sounded
        carriers = outputs[:, self.graph.carriers].sum(axis=1)
        tails = [tail(check) for check in checks] + [tail(lam, 1), tail(gains, sizes)]
        heard = [tail(outputs[0], sizes)] + [tail(each, sizes[self.graph.leaves]) for each in more]
        # The roundings of an envelope's progress, in octaves of its gain, which no shorter step lowers.
        least = max(TAIL, float(np.finfo(Real).eps * max(last for _, last in progress)) / 64)
        if not short and (max(tails) > least or max(heard) > least * self.sharpness(fed)):
            return None
        loud = self.loudness(times, middle)
        ends = self.turns + half * model.pitched * (speeds @ W)[None]
        largest = float(np.abs(gains[self.graph.carriers]).max(axis=1).sum() * np.abs(loud).max())
        return Step(times, carriers * loud, ends - np.floor(ends), lagged, [last for _, last in progress], largest)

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
        """The operators' gains (MATH §3.4, §7.2, §8.5), and the most that each comes to while it is switched on."""
        limit = real(LIMIT)
        swung, controlled, bias, wave = self.attenuated(times, middle)
        bias = np.maximum(bias, 0)
        depths = np.minimum(np.minimum(swung + np.minimum(controlled, limit), limit), limit - bias)
        kept = np.log2(1 - bias - depths * (1 - wave) / 2)
        found, switched = [], []
        for k, (op, envelope) in enumerate(zip(self.operators, self.envelopes, strict=True)):
            level = envelope.levels(progress[k]) + self.offsets(k, times, middle)
            if op.amplitude != 0:
                level = level + op.amplitude * kept
            found.append(np.exp2(level / 256 - 14))
            switched.append(self.switches[k].at(times, middle))
        gains = np.stack(found)
        return gains * np.stack(switched), gains.max(axis=1)

    def loudness(self, times: Array, middle: Real) -> Array:
        """What scales its output (MATH §13.3, §14)."""
        model = self.model
        level = model.volume.at(times, middle) * model.expression.at(times, middle)
        loud = self.volume.at(times, middle) * model.gain.at(times, middle) * level * level
        if self.fading is not None:
            loud = loud * (1 - (times - self.fading) / model.level_glide)
        count = Real(len(self.graph.carriers))
        return loud / [Real(1), count, np.sqrt(count)][int(model.settings["output.carrier_normalization"])]

    def fed(self, gains: Array, times: Array, middle: Real) -> tuple[Array, Array] | None:
        """kappa and the loop's gain at the nodes (MATH §9.1, §9.6), none where nothing is fed back."""
        found = self.kappa.at(times, middle)
        if not found.any():
            return None
        return found, np.abs(found) * np.prod([TAU * np.abs(gains[k]) for k in self.graph.loop], axis=0)

    def sharpness(self, fed: tuple[Array, Array] | None) -> float:
        """How many times a rounding comes back out of what the loop feeds back at once, 1/(1 - its gain) at the most:
        ten times where all of a gain at the onset does, by which the outputs' last terms never fall below 1e-17."""
        if fed is None:
            return 1.0
        late = np.clip((fed[1] - self.model.onset) / (1 - self.model.onset), 0, 1)
        return float(1 / (1 - (fed[1] * (1 - late)).max()))

    def onset(self, whole: Array) -> Real | None:
        """The place on a step at which the loop's gain passes the onset of the lag or 1, by its polynomial."""
        terms = TERMS @ whole

        def cell(x: Real) -> tuple[bool, bool]:
            p = legendre(x)
            gain = sum(terms[n] * p[n] for n in range(NODES))
            return bool(gain > self.model.onset), bool(gain > 1)

        edge = Real(1e-9)
        places = [edge - 1, *X, 1 - edge]
        cells = [cell(places[0]), *((bool(at > self.model.onset), bool(at > 1)) for at in whole), cell(places[-1])]
        for k, (one, other) in enumerate(itertools.pairwise(cells)):
            if one != other:
                return halved(lambda x, one=one: cell(x) != one, places[k], places[k + 1])
        return None

    def sound(
        self, own: Array, gains: Array, fed: tuple[Array, Array] | None, half: Real
    ) -> tuple[Array, Array, list[Array]] | None:
        """Every operator's output at the nodes (MATH §8.2, §9), and the loop's lagged output at the end; none where
        that is not found."""
        graph, model = self.graph, self.model
        outputs, more = np.zeros_like(own), []
        lagged = None
        gains = model.louder[:, :, None] * gains[None]
        for k in range(OPERATORS - 1, -1, -1):
            if fed is not None and k in graph.loop:
                if k == graph.enters:
                    found = self.closed(own, gains, outputs, fed[0], half)
                    if found is None:
                        return None
                    lagged, more = found
                continue
            turns = own[:, k] + sum(outputs[:, j] for j in graph.modulators[k])
            outputs[:, k] = gains[:, k] * np.sin(TAU * (turns - np.rint(turns)))
        if lagged is None:
            lagged = outputs[:, graph.leaves] @ LAST
        return outputs, lagged, more

    def closed(
        self, own: Array, gains: Array, outputs: Array, given: Array, half: Real
    ) -> tuple[Array, list[Array]] | None:
        """The loop's outputs, written to `outputs`: the share that lies above the onset of the lag is fed back late,
        the rest at once (MATH §9.4, §9.5, §9.6)."""
        graph, model = self.graph, self.model

        def chain(turned: Array) -> tuple[Array, Array]:
            """What the loop gives where so many turns are fed back, and its slope in them."""
            slopes: dict[int, Array] = {}
            for k in graph.loop:
                turns = own[:, k] + sum(outputs[:, j] for j in graph.modulators[k])
                slope = sum((slopes[j] for j in graph.modulators[k] if j in slopes), np.zeros_like(turned))
                if k == graph.enters:
                    turns, slope = turns + turned, slope + 1
                turns = TAU * (turns - np.rint(turns))
                outputs[:, k] = gains[:, k] * np.sin(turns)
                slopes[k] = TAU * gains[:, k] * np.cos(turns) * slope
            return outputs[:, graph.leaves].copy(), slopes[graph.leaves]

        size = np.abs(gains[:, graph.leaves])
        whole = np.abs(given) * np.prod([TAU * np.abs(gains[:, k]) for k in graph.loop], axis=0)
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

        back = np.repeat(self.lagged[:, None], NODES, axis=1)
        there = np.zeros_like(back)
        pace = half / model.lag
        for _ in range(40):
            solved = solve(back, there)
            if solved is None:
                return None
            there, slope = solved
            if not late.any():
                return there @ LAST, [there[:1]]
            residual = self.lagged[:, None] + pace * ((there - back) @ UNTIL.T) - back
            rises = (slope - 1).astype(float)
            matrix = np.eye(NODES)[None] - float(pace) * UNTIL.astype(float)[None] * rises[:, None, :]
            move = np.linalg.solve(matrix, residual.astype(float)[:, :, None])[:, :, 0]
            back = back + move
            most = float(np.abs(move).max())
            if most <= 1e-14 * max(float(size.max()), 1e-30):
                solved = solve(back, there)
                if solved is None:
                    return None
                return self.lagged + pace * ((solved[0] - back) @ W), [solved[0][:1], back[:1]]
            if most > 8:
                return None
        return None


def kappa(part: dict[str, float]) -> float:
    """kappa at a patch's FB (MATH §9.1)."""
    fb = part["voice.feedback"]
    step = math.floor(fb)
    return (1 + (fb - step)) * 2.0 ** (step - 8) if fb >= 1 else fb / 128


class Model:
    """A part as MATH has it."""

    def __init__(self, scenario: Scenario) -> None:
        """One before its input."""
        self.scenario, self.rate = scenario, scenario.rate
        self.settings = SETTINGS | scenario.settings
        self.half = Real(self.settings["output.kernel_s"]) * self.rate
        self.end = scenario.length + self.half + 1
        self.part = INIT | scenario.part
        self.law = int(self.settings["eg.rate_law"])
        self.control_glide = Real(self.settings["control.glide_s"]) * self.rate
        self.level_glide = Real(self.settings["param.level_glide_s"]) * self.rate
        self.onset, self.lag = Real(0.9), Real(1.5 / 49096.0) * self.rate
        found = glide_speed(self.part["function.portamento_time"])
        self.glide_rate = None if found is None else real(found) / self.rate
        self.swing = Swing(self.part, self.rate, streams(0, 0)[0])
        self.positions = {name: Way(0.0) for name in CONTROLLERS}
        self.bend, self.tune = Way(0.0), Way(0.0)
        self.volume, self.expression, self.gain = Way(1.0), Way(1.0), Way(self.settings["output.gain"])
        self.foot, self.previous, self.notes = False, None, 0
        # Of each variant, what moves each operator's pitch and its level, as factors.
        self.pitched = np.ones((VARIANTS, OPERATORS), dtype=Real)
        self.louder = np.ones((VARIANTS, OPERATORS), dtype=Real)
        for k in range(OPERATORS):
            self.pitched[1 + k, k] = self.louder[1 + OPERATORS + k, k] = np.exp2(Real(MOVED))

    def patched(self, index: int) -> dict[str, float]:
        """The part with one of the scenario's patches."""
        return INIT | self.scenario.part | self.scenario.patches[index]

    def bent(self, part: dict[str, float], times: Array, middle: Real) -> Array:
        """The keys that the bend adds (MATH §2.4)."""
        position, step = self.bend.at(times, middle), int(part["function.pitch_bend_step"])
        if step == 0:
            return position * Real(part["function.pitch_bend_range"])
        most, there = 12 // step, self.bend.at(np.array([middle], dtype=Real), middle)[0]
        steps = min(most, math.floor(abs(there) * (most + Real("0.5"))))
        return np.full_like(times, np.sign(there) * steps * step)

    def moves(self, at: Real, kind: str, numbers: tuple[float, ...]) -> None:
        """An event of the part's own."""
        ways = {"bend": self.bend, "part-volume": self.volume, "expression": self.expression, **self.positions}
        if kind in ways:
            ways[kind].turn(at, numbers[0], self.control_glide)
        elif kind == "gain":
            self.gain.turn(at, numbers[0], self.level_glide)
        elif kind == "tune":
            self.tune.turn(at, Fraction(numbers[0]) / 1200, Real(0))

    def outputs(self, checks: list[int]) -> list[tuple[float, float]]:
        """The outputs that stand for samples and their bounds."""
        voices = self.voices()
        cuts = sorted(self.cuts())
        sums = np.zeros((VARIANTS, len(checks)), dtype=Real)
        most = sum(self.follow(voice, events, cuts, (np.array(checks, dtype=Real), sums)) for voice, events in voices)
        slopes = np.abs(sums[1:] - sums[0]).sum(axis=0) / MOVED
        return [(float(sums[0, n]), float(slopes[n] * ROUNDINGS + SMALL * most)) for n in range(len(checks))]

    def voices(self) -> list[tuple[Voice, list[Event]]]:
        """Its notes, each with the events after its start; what moves the part is worked out first, as it moves the
        same for all of them."""
        events = self.scenario.events
        for sample, kind, numbers in events:
            self.moves(Real(sample), kind, numbers)
            if kind == "on":
                self.swing.key_on(Real(sample))
        voices = []
        for place, (sample, kind, numbers) in enumerate(events):
            if kind == "foot":
                self.foot = numbers[0] != 0
            elif kind == "patch":
                self.part = self.patched(int(numbers[0]))
            elif kind == "on":
                voice = Voice(self, sample, int(numbers[0]), numbers[1])
                voices.append((voice, events[place + 1 :]))
                self.previous, self.notes = voice.transposed, self.notes + 1
        return voices

    def cuts(self) -> list[Real]:
        """The instants at which what moves the part changes its form."""
        ways = [*self.positions.values(), self.bend, self.tune, self.volume, self.expression, self.gain]
        found = [cut for way in ways for cut in way.cuts()] + self.swing.cuts(self.end)
        parts = [INIT | self.scenario.part, *(self.patched(index) for index in range(len(self.scenario.patches)))]
        for step in {int(part["function.pitch_bend_step"]) for part in parts} - {0}:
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
            voice.now, voice.turns, voice.lagged = end, step.turns, step.lagged
            for envelope, made in zip(voice.envelopes, step.progress, strict=True):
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

    def operators(self, levels: tuple[int, int], *, scaled: bool) -> dict[str, float]:
        """Six operators, their output levels between two."""
        part: dict[str, float] = {}
        for k in range(1, OPERATORS + 1):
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


def main() -> None:
    """Write the file, or the lines of the scenarios that are named."""
    drawn = Drawn(splitmix64(SEED))
    scenarios: list[Scenario] = [Draft(drawn, kind, number) for number in range(6) for kind in KINDS]
    scenarios += [Draft(drawn, kind, number) for kind in ("fast", "share", "rides") for number in range(3)]
    names = sys.argv[1:]
    for scenario in scenarios:
        del scenario.drawn
    with ProcessPoolExecutor(max_workers=4) as pool:
        found = pool.map(run, [scenario for scenario in scenarios if not names or scenario.name in names])
        text = HEADER + "\n".join(itertools.chain.from_iterable(found)) + "\n"
    if names:
        sys.stdout.write(text)
    else:
        OUTPUT.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()

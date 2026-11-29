#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of a part's output and its voices' phases at four rates for keptone-engine's tests.

    python3 scripts/audio_references.py

Runs scenarios of a part of six operators and its input, every event on the grid of 1/300 s that 44.1, 48, 96 and
192 kHz share (docs/MATH.md §0.3, §16), at each of the four rates as keptone-engine runs them, where no law is
integrated step by step: each operator's feedback is the delay-free solution of §9.4 and §9.7, under `feedback.model
= relaxation` with the loop gain below `feedback.relaxation_onset` at every operator's largest gain or under `clamp`
(§9.6); the envelopes' rates take the key k' (§2.6); and every level of the envelopes lies above 0, so that no
operator falls to the end level of `eg.end_db` and no voice ends. Each voice's pitch moves with its pitch envelope,
the LFO, the bend, the modulation wheel, its per-note pitch and the master tune, and each operator's level with its
envelope, as scripts/rate_references.py runs them, imported from it. Each operator's phase is the integral of its
frequency from its key-on, at which OSC KEY SYNC sets it to 0 (§2.5): in closed form where the pitch is linear in
time and by mpmath's quadrature at 40 digits where a sine LFO moves it, the integral split at every end of a pitch
envelope's segment and every corner and jump of the LFO's wave. The voice's operators are evaluated at the instant
from their phases and gains as scripts/evaluation_references.py evaluates them (§8, §9), and the output is
`output.gain`, 1/2, times the sum of the voices in the order of their slots (§14). It records the output at every
instant of the grid and at three samples of each rate's own, and each voice's phases at every third instant of the
grid and at those samples.

Beside each value it gives a bound on keptone-engine's error, first order in u = 2^-53, from the errors that
keptone-engine's functions document:

- A phase: its two-sums' sum within 2^-53 turns of the exact sum of its increments and N 2^-105 more after N samples
  (Phase::advance). Each sample's increment r/fe times the integral of 2^(c + lambda) over the sample's parts: r/fe
  within 5u, the ratio's 4u and the quotient's u, or 1/fe within u in the fixed mode; each part's form within 14.25u
  of its exact value, the closed form's 12u or the n-point rule's (ceil(n/2) + 6.25)u at most, and its truncation
  within 2^-60 of it; the parts' sum within (m - 1)u of m parts; and ln 2 times the error of its pitch: the
  constant c's, which scripts/rate_references.py follows, c + lambda's own rounding u/2|c + lambda|, and lambda's at
  the rule's nodes, at most the pitch envelope's and the LFO's pitch's documented errors at the node's instant plus
  the roundings of Piece::at, u(|P + b tau| twice + |lambda| + |A|(2 + e)), e the wave's 0, 1 or 21, the LFO's phase
  taken on within 3u more turns, |A| w' 3u, w' the wave's slope in the phase, and u|P| of the pitch envelope's start
  taken at the piece's start. Where the wave jumps within a sample, the walk places the jump within (eps + 2u)/s + u
  samples of its instant, eps the LFO's phase's error and s its step a sample, which moves the phase by the
  increment's change across the jump, at most the sample's largest increment times |2^(A dl) - 1|, times that.
  A piece that a sine LFO moves takes at most as many parts as MATH §2.5's sizing gives the 3-point rule on a whole
  sample, no order taking more, which the script finds from the bounds of the pitch's derivatives; every other
  piece is one part of the closed form. A corner's misplacement where the wave does not jump moves the phase by the
  square of its error alone.
- A gain: g = 2^(T/256 - 14) within g(ln 2/256 dT + 1.86u), dT the level's bound (§3.4).
- An operator's output: as scripts/evaluation_references.py follows it at the engine's binary64 inputs, with its
  phase's and its gain's errors beside: 2 pi g |cos| times the phase's error and |sin| times the gain's, through
  Kepler's equation and a loop's fixed point, whose loop gain takes the gain's error too.
- The output: the voices' bounds and the roundings of their sum, halved.

The exact values are the same at every rate where the instant is: so are the rates at the instants they share,
within the sum of their bounds. It writes crates/keptone-engine/tests/data/audio.txt, every number as the 16
hexadecimal digits of its binary64, so that the file is the same every time.
"""

import copy
import math
from collections.abc import Iterator
from dataclasses import dataclass, field
from fractions import Fraction
from itertools import pairwise
from pathlib import Path

import mpmath

import rate_references
from binary64 import splitmix64, to_bits
from control_references import bend, controllers, modulation, pitch_sensitivity, pitch_sensitivity_error
from envelope_references import target as operator_target
from evaluation_references import Graph, bracketed, read_algorithms
from level_references import offset as level_offset
from lfo_references import Lfo
from peg_references import Envelope
from pitch_references import MEASURED_HIGHEST, MEASURED_LOWEST, ratio_of
from rate_references import (
    GRID,
    LevelPart,
    LevelScenario,
    Part,
    Scenario,
    Voice,
    detuned,
    draw,
    exact,
    fixed_pitch,
    key_pitch,
    pick,
    ulps,
    wave_error,
    wave_of,
    whole,
)

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "audio.txt"
SEED = 0x617564696F
RANDOM = 4
RATES = (44100, 48000, 96000, 192000)
LENGTH = 60
OPERATORS = 6
RELAXATION, CLAMP = 0, 2
ONSET, BETA_CLAMP = 0.9, 0.999
FITTED = 0.85
SINE = 4

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/audio_references.py with mpmath; do not edit.
# Every number the binary64 bits in hexadecimal:
#   audio scope algorithm FB model rate_key law, R1..R4 L1..L4 of the pitch
#     envelope, the LFO's speed wave sync PMD PMS, TRANSPOSE, the bend's range
#     and step, the modulation wheel's range, then for OP1 to OP6 its mode (0
#     ratio, 1 fixed) COARSE FINE DETUNE R1..R4 L1..L4 RATE SCALING OUTPUT
#     LEVEL VELOCITY SENSITIVITY, and the length in steps of 1/300 s; then its
#     events, each at a step of 1/300 s: on step key velocity | off step key |
#     wheel step position | bend step position | per-note step key keys |
#     tune step cents
#   rate fe, then its checks: output sample, the output and its bound; phases
#     sample slot, then for OP1 to OP6 its phase in turns, of [0, 1], and its
#     bound: each value the binary64 nearest to the exact one, within u/2 of
#     it, which the bound leaves out
"""

type Line = list[str | float]
type Value = tuple[mpmath.mpf, mpmath.mpf]
type Inputs = tuple[mpmath.mpf, mpmath.mpf, mpmath.mpf, mpmath.mpf]

# Piece::at's rounding of the LFO's wave in u, e, and the wave's slope in its
# phase, w', by MATH §6.2's numbering: triangle, the two saws, square, sine and
# sample and hold.
WAVE_ROUNDING = {0: 1, 1: 1, 2: 1, 3: 0, SINE: 21, 5: 0}


def wave_slope(wave: int) -> mpmath.mpf:
    """w': the wave's largest slope in its phase, a turn."""
    if wave == SINE:
        return 2 * mpmath.pi
    return mpmath.mpf({0: 4, 1: 2, 2: 2, 3: 0, 5: 0}[wave])


def gain(level: mpmath.mpf) -> mpmath.mpf:
    """g = 2^(T/256 - 14) of MATH §3.4."""
    return mpmath.mpf(2) ** (level / 256 - 14)


def kappa_of(feedback: float) -> Fraction:
    """kappa of MATH §9.1 at an FB of 0 to 1 or a whole one, where keptone-engine's is exact: FB 2^-7 below 1,
    2^(FB - 8) at the whole ones."""
    if feedback <= 1:
        return Fraction(feedback) / 128
    if feedback != math.floor(feedback):
        message = f"an FB whose kappa is not exact: {feedback}"
        raise ValueError(message)
    return Fraction(2) ** (int(feedback) - 8)


def operator(numbers: list[float]) -> dict:
    """An operator's parameters from its numbers as the head writes them: its mode, COARSE, FINE, DETUNE, R1..R4,
    L1..L4, RATE SCALING, OUTPUT LEVEL and VELOCITY SENSITIVITY."""
    return {
        "mode": int(numbers[0]),
        "coarse": numbers[1],
        "fine": numbers[2],
        "detune": numbers[3],
        "rates": numbers[4:8],
        "levels": numbers[8:12],
        "scaling": numbers[12],
        "output": numbers[13],
        "sensitivity": numbers[14],
    }


@dataclass
class AudioScenario:
    """A part's patch and function data, and its input on the grid."""

    scope: int
    algorithm: int
    feedback: float
    model: int
    rate_key: int
    law: int
    pitch_rates: list[float]
    pitch_levels: list[float]
    speed: float
    wave: int
    sync: int
    pmd: float
    pms: float
    transpose: float
    bend_range: float
    bend_step: float
    wheel: float
    operators: list[dict]
    length: int = LENGTH
    events: list[Line] = field(default_factory=list)

    def head(self) -> Line:
        """The scenario's line."""
        numbers = [float(self.scope), float(self.algorithm), self.feedback, float(self.model)]
        numbers += [float(self.rate_key), float(self.law), *self.pitch_rates, *self.pitch_levels]
        numbers += [self.speed, float(self.wave), float(self.sync), self.pmd, self.pms, self.transpose]
        numbers += [self.bend_range, self.bend_step, self.wheel]
        for op in self.operators:
            numbers += [float(op["mode"]), op["coarse"], op["fine"], op["detune"], *op["rates"], *op["levels"]]
            numbers += [op["scaling"], op["output"], op["sensitivity"]]
        return ["audio", *numbers, float(self.length)]

    def pitch(self) -> Scenario:
        """The scenario as scripts/rate_references.py's pitch takes it, the LFO without a delay and the portamento
        off; its detune and fixed pitch, which are OP1's and OP2's there, are each operator's here."""
        return Scenario(
            self.scope,
            self.pitch_rates,
            self.pitch_levels,
            self.speed,
            0.0,
            self.wave,
            self.sync,
            self.pmd,
            self.pms,
            self.transpose,
            7.0,
            (1.0, 0.0, 7.0),
            self.bend_range,
            self.bend_step,
            self.wheel,
            0.0,
            self.length,
        )

    def levels(self) -> LevelScenario:
        """The scenario as scripts/rate_references.py's levels take it, its rates' key still."""
        keys = ("rates", "levels", "scaling", "output", "sensitivity")
        operators = [{key: op[key] for key in keys} for op in self.operators]
        return LevelScenario(
            0, self.rate_key, self.law, self.pitch_rates, self.pitch_levels, self.transpose, operators, self.length
        )


def operator_constant(part: Part, voice: Voice, op: dict) -> Value:
    """An operator's pitch constant c with the bound of keptone-engine's error, as the voice forms it: in the
    ratio mode the key's pitch with its detune, the bend, the per-note pitch and the master tune; in the fixed mode
    its fixed pitch with the bend and the per-note pitch (MATH §2.2-§2.4)."""
    u = ulps()
    scenario = part.scenario
    bent, bent_error = bend(part.position, scenario.bend_range, scenario.bend_step)
    moved = exact(bent + voice.per_note)
    moved_error = bent_error + u * abs(moved)
    moved, moved_error = moved / 12, moved_error / 12 + u * abs(moved / 12)
    if op["mode"] == 0:
        tune = exact(Fraction(part.cents)) / 1200
        key, key_error = detuned(op["detune"], key_pitch(voice.transposed))
        sum_ = key + moved
        total = sum_ + tune
        return total, key_error + moved_error + u * abs(sum_) + u * abs(tune) + u * abs(total)
    fixed, fixed_error = fixed_pitch(op["coarse"], op["fine"], op["detune"])
    total = fixed + moved
    return total, fixed_error + moved_error + u * abs(total)


@dataclass
class Depth:
    """The LFO's pitch depth A = sigma D of MATH §2.4 at the full fade, its two factors and their errors."""

    sigma: mpmath.mpf
    sigma_error: mpmath.mpf
    depth: mpmath.mpf
    depth_error: mpmath.mpf

    @staticmethod
    def of(part: Part) -> Depth:
        """The part's, at its modulation wheel's position."""
        scenario = part.scenario
        first, second, first_error, second_error = controllers([(part.wheel, scenario.wheel)])
        found = modulation(scenario.pmd, 1.0, first, second)
        sigma = exact(pitch_sensitivity(scenario.pms))
        return Depth(
            sigma,
            pitch_sensitivity_error(scenario.pms) * abs(sigma),
            exact(found[0]),
            found[2] + first_error + second_error,
        )

    def value(self) -> mpmath.mpf:
        """A."""
        return self.sigma * self.depth

    def error(self, wave: int, turns_error: mpmath.mpf) -> mpmath.mpf:
        """The bound of the LFO's pitch A l at |l| = 1, as the probe forms it, the phase within an error."""
        u = ulps()
        value_error = wave_error(wave, mpmath.mpf(1), turns_error)
        a = abs(self.value())
        return a * value_error + abs(self.sigma) * self.depth_error + self.sigma_error * abs(self.depth) + 2 * u * a


def linear_integral(start: mpmath.mpf, slope: mpmath.mpf, length: mpmath.mpf) -> mpmath.mpf:
    """The integral of 2^(start + slope tau) for tau from 0 to length."""
    if slope == 0:
        return mpmath.mpf(2) ** start * length
    rate = slope * mpmath.log(2)
    return mpmath.mpf(2) ** start * mpmath.expm1(rate * length) / rate


@dataclass
class Stretch:
    """What a voice's pitch does from one sample to another: the integrals of 2^lambda over it in samples, in the
    ratio mode and in the fixed mode, and what bounds keptone-engine's errors on it."""

    ratio: mpmath.mpf
    fixed: mpmath.mpf
    peg_error: mpmath.mpf
    highest: mpmath.mpf
    largest: mpmath.mpf
    corners: int
    jumps: list[Value]
    turns_error: mpmath.mpf
    parts: int


def total_turns(lfo: Lfo, at: mpmath.mpf) -> mpmath.mpf:
    """The LFO's phase at an instant, its whole turns since its start kept."""
    return lfo.turns[0] + lfo.step * (at - lfo.start)


def lfo_corners(lfo: Lfo, wave: int, a: mpmath.mpf, b: mpmath.mpf) -> list[mpmath.mpf]:
    """The instants of [a, b] at which the wave has a corner or a jump: every half turn for the triangle and the
    square, every turn for the saws and the sample and hold, none for the sine (MATH §6.2)."""
    if wave == SINE or lfo.step == 0:
        return []
    width = mpmath.mpf(1) / 2 if wave in (0, 3) else mpmath.mpf(1)
    first = int(mpmath.ceil(total_turns(lfo, a) / width))
    last = int(mpmath.floor(total_turns(lfo, b) / width))
    return [lfo.start + (m * width - lfo.turns[0]) / lfo.step for m in range(first, last + 1)]


def line_of(lfo: Lfo, wave: int, at: mpmath.mpf) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The wave's value at an instant within a piece on which it is linear, and its slope a sample there."""
    turns = lfo.phase(at)[0]
    value = wave_of(wave, turns, lfo.held(at))
    if wave == 0:
        slope = (4 if turns >= mpmath.mpf(1) / 2 else -4) * lfo.step
    elif wave in (1, 2):
        slope = (-2 if wave == 1 else 2) * lfo.step
    else:
        slope = mpmath.mpf(0)
    return value, slope


@dataclass
class Peg:
    """A voice's pitch envelope from one instant to another: its lines, each from an instant to another, its level
    at the first and its slope a sample, and over them the largest bound of its level's error, its highest level and
    its largest magnitude."""

    lines: list[tuple[mpmath.mpf, mpmath.mpf, mpmath.mpf, mpmath.mpf]]
    error: mpmath.mpf
    highest: mpmath.mpf
    largest: mpmath.mpf

    @staticmethod
    def of(envelope: Envelope, start: mpmath.mpf, finish: mpmath.mpf) -> Peg:
        """The pitch envelope's lines from start to finish, a copy of it taken through its segments' ends, at each
        of which the error is the largest of its segment, growing with the progress."""
        envelope = copy.copy(envelope)
        peg = Peg([], mpmath.mpf(0), -mpmath.inf, mpmath.mpf(0))
        at = start
        while True:
            end = envelope.end()
            to = finish if end is None or end[0] >= finish else end[0]
            first, last = envelope.level(at)[0], envelope.level(to)
            slope = (last[0] - first) / (to - at) if to > at else mpmath.mpf(0)
            peg.lines.append((at, to, first, slope))
            peg.error = max(peg.error, last[1])
            peg.highest = max(peg.highest, first, last[0])
            peg.largest = max(peg.largest, abs(first), abs(last[0]))
            if to == finish:
                return peg
            envelope.next()
            at = to


def wave_jumps(lfo: Lfo, wave: int, corners: list[mpmath.mpf]) -> list[Value]:
    """Each jump of the wave at its corners, the saws' and the sample and hold's at a wrap and the square's at every
    half turn: the bound of the error of the instant at which the walk places it, (eps + 2u)/s + u samples, and the
    jump's size."""
    u = ulps()
    if wave not in (1, 2, 3, 5):
        return []
    jumps = []
    for instant in corners:
        if wave == 5:
            half = 1 / (2 * lfo.step)
            jump = abs(exact(lfo.held(instant + half)) - exact(lfo.held(instant - half)))
        else:
            jump = mpmath.mpf(2)
        jumps.append(((lfo.phase(instant)[2] + 2 * u) / lfo.step + u, jump))
    return jumps


def integrals(
    lines: list, inside: list[mpmath.mpf], lfo: Lfo, wave: int, amplitude: mpmath.mpf
) -> tuple[mpmath.mpf, mpmath.mpf]:
    """The integrals of 2^lambda in samples over the pitch envelope's lines, in the ratio mode and in the fixed mode,
    split where the wave has a corner or a jump: in closed form where lambda is linear, and by mpmath's quadrature
    at 40 digits where a sine LFO moves it, each piece split at the sine's quarter turns."""
    splits = sorted({*(line[1] for line in lines[:-1]), *inside})
    points = [lines[0][0], *splits, lines[-1][1]]
    ratio, fixed = mpmath.mpf(0), mpmath.mpf(0)
    for s, e in pairwise(points):
        if e <= s:
            continue
        line = next(line for line in lines if line[0] <= (s + e) / 2 <= line[1])
        pitch, slope = line[2] + line[3] * (s - line[0]), line[3]
        if wave == SINE and amplitude != 0:
            with mpmath.workdps(40):
                quarters = sine_points(lfo, s, e)
                ratio += mpmath.quad(
                    lambda tau, p=pitch, b=slope, s=s: (
                        mpmath.mpf(2) ** (p + b * (tau - s) - amplitude * sine(lfo, tau))
                    ),
                    quarters,
                )
                fixed += mpmath.quad(lambda tau: mpmath.mpf(2) ** (-amplitude * sine(lfo, tau)), quarters)
            continue
        middle = (s + e) / 2
        value, wave_slope_value = line_of(lfo, wave, middle) if amplitude != 0 else (mpmath.mpf(0), mpmath.mpf(0))
        wave_start = value + wave_slope_value * (s - middle)
        ratio += linear_integral(pitch + amplitude * wave_start, slope + amplitude * wave_slope_value, e - s)
        fixed += linear_integral(amplitude * wave_start, amplitude * wave_slope_value, e - s)
    return ratio, fixed


class Run:
    """A scenario at a rate as keptone-engine runs it: the part's pitch and its operators' levels, and each voice's
    phases, their exact turns since its key-on and the bounds of keptone-engine's errors."""

    def __init__(self, scenario: AudioScenario, rate: int, algorithms: list, cache: dict) -> None:
        """A part with no note yet."""
        self.scenario, self.rate, self.cache = scenario, rate, cache
        self.part = Part(scenario.pitch(), rate)
        self.levels = LevelPart(scenario.levels(), rate)
        self.starts: list[int] = []
        self.turns: list[list[mpmath.mpf]] = []
        self.errors: list[list[mpmath.mpf]] = []
        self.graph = Graph.of(algorithms[scenario.algorithm - 1], feedback=scenario.feedback != 0)
        self.kappa = exact(kappa_of(scenario.feedback))
        self.ends: list[mpmath.mpf] = []

    def act(self, sample: int, event: Line) -> None:
        """An event at a sample: a new voice's phases at 0."""
        self.part.act(sample, event)
        if event[0] == "on":
            self.levels.key_on(sample, int(event[2]), float(event[3]))
            self.starts.append(sample)
            self.turns.append([mpmath.mpf(0)] * OPERATORS)
            self.errors.append([mpmath.mpf(0)] * OPERATORS)
        elif event[0] == "off":
            self.levels.key_off(sample, int(event[2]))

    def settle(self, sample: int) -> None:
        """Takes the pitch envelopes' and the operators' envelopes' ends up to a sample."""
        for voice in self.part.voices:
            voice.settle(sample, self.ends)
        self.levels.settle(sample)

    def stretch(self, slot: int, voice: Voice, a: int, b: int) -> Stretch:
        """A voice's pitch from sample a, after its events, to sample b, its integrals the same at every rate where
        the instants are, which the cache keeps in seconds."""
        wave = self.scenario.wave
        lfo = voice.lfo if voice.lfo is not None else self.part.lfo
        amplitude = Depth.of(self.part).value()
        start, finish = mpmath.mpf(a), mpmath.mpf(b)
        peg = Peg.of(voice.envelope, start, finish)
        corners = lfo_corners(lfo, wave, start, finish) if amplitude != 0 else []
        inside = [instant for instant in corners if start < instant < finish]
        key = (slot, Fraction(a, self.rate), Fraction(b, self.rate))
        if key not in self.cache:
            ratio, fixed = integrals(peg.lines, inside, lfo, wave, amplitude)
            self.cache[key] = (ratio / self.rate, fixed / self.rate)
        ratio, fixed = self.cache[key]
        return Stretch(
            ratio * self.rate,
            fixed * self.rate,
            peg.error,
            peg.highest,
            peg.largest,
            len(peg.lines) - 1 + len(inside),
            wave_jumps(lfo, wave, corners),
            lfo.phase(finish)[2],
            rule_parts(lfo, amplitude, peg.lines) if wave == SINE and amplitude != 0 else 1,
        )

    def advance(self, a: int, b: int) -> None:
        """Each voice's phases from sample a, after its events, to sample b."""
        u = ulps()
        scenario = self.scenario
        for slot, voice in enumerate(self.part.voices):
            stretch = self.stretch(slot, voice, a, b)
            depth = Depth.of(self.part)
            amplitude = abs(depth.value())
            lfo_error = depth.error(scenario.wave, stretch.turns_error)
            rounding = WAVE_ROUNDING[scenario.wave] + 3 * wave_slope(scenario.wave)
            for k, op in enumerate(scenario.operators):
                constant, constant_error = operator_constant(self.part, voice, op)
                if op["mode"] == 0:
                    ratio = exact(ratio_of(Fraction(op["coarse"]), Fraction(op["fine"])))
                    integral, ratio_error = stretch.ratio, 5 * u
                    swing = stretch.largest + amplitude
                    lam_error = stretch.peg_error + lfo_error
                    lam_error += u * (3 * stretch.largest + swing + amplitude * (2 + rounding))
                    top = constant + stretch.highest + amplitude
                else:
                    ratio, integral, ratio_error = mpmath.mpf(1), stretch.fixed, u
                    swing = amplitude
                    lam_error = lfo_error + u * amplitude * (2 + rounding)
                    top = constant + amplitude
                pitch_error = constant_error + lam_error + u / 2 * (abs(constant) + swing)
                relative = mpmath.log(2) * pitch_error + mpmath.mpf("14.25") * u + mpmath.mpf(2) ** -60 + ratio_error
                relative += (stretch.parts - 1) * u
                increment = ratio * mpmath.mpf(2) ** constant * integral / self.rate
                most = ratio * mpmath.mpf(2) ** top / self.rate
                error = relative * increment + stretch.corners * u * most
                for placed, jump in stretch.jumps:
                    error += most * (mpmath.mpf(2) ** (amplitude * jump) - 1) * placed
                self.turns[slot][k] += increment
                self.errors[slot][k] += error

    def inputs(self, sample: int, slot: int) -> list[Inputs]:
        """A voice's operators' phases in turns, reduced to [0, 1), and their gains at a sample, each with the bound
        of keptone-engine's error."""
        u = ulps()
        voice = self.levels.voices[slot]
        values = []
        for k in range(OPERATORS):
            turns = self.turns[slot][k]
            reduced = turns - mpmath.floor(turns)
            error = self.errors[slot][k] + mpmath.mpf(2) ** -53 + (sample - self.starts[slot]) * mpmath.mpf(2) ** -105
            envelope = voice.envelopes[k]
            if envelope is None:
                values.append((reduced, error, mpmath.mpf(0), mpmath.mpf(0)))
                continue
            level, level_error = envelope.level(mpmath.mpf(sample), voice.offsets[k])
            if level is None:
                values.append((reduced, error, mpmath.mpf(0), mpmath.mpf(0)))
                continue
            g = gain(level)
            values.append((reduced, error, g, g * (mpmath.log(2) / 256 * level_error + mpmath.mpf("1.86") * u)))
        return values

    def output(self, sample: int) -> Value:
        """The output at a sample, after its events: half the voices' sum in the order of their slots."""
        u = ulps()
        total, total_error = mpmath.mpf(0), mpmath.mpf(0)
        for slot in range(len(self.part.voices)):
            evaluation = Operators(self.graph, self.kappa, self.scenario.model, self.inputs(sample, slot))
            value, error = evaluation.voice()
            total += value
            total_error += error + (u * abs(total) if slot > 0 else 0)
        return total / 2, total_error / 2


def rule_parts(lfo: Lfo, amplitude: mpmath.mpf, lines: list) -> int:
    """The most parts that MATH §2.5's sizing takes on a piece of a sample that a sine LFO moves: the 3-point rule's,
    which no other order exceeds, its parts taking the fewest evaluations, on h0 = (2016000 2^-60/(B6 e^a1))^(1/6)
    at least, which meets h^6 B6 e^(a1 h) <= 2016000 2^-60 for h up to 1, B6 the complete Bell polynomial of the
    bounds of the derivatives of lambda ln 2, a1 = (|b| + A omega) ln 2 and am = A omega^m ln 2, omega = 2 pi s; the
    sizing's lengths, within 0.3 % and 0.999 of the longest, taken as 0.99 of h0."""
    omega = 2 * mpmath.pi * lfo.step
    slope = max(abs(line[3]) for line in lines)
    bounds = [mpmath.log(2) * (slope + abs(amplitude) * omega)]
    bounds += [mpmath.log(2) * abs(amplitude) * omega**m for m in range(2, 7)]
    x1, x2, x3, x4, x5, x6 = bounds
    bell = x1**6 + 15 * x1**4 * x2 + 20 * x1**3 * x3 + 45 * x1**2 * x2**2 + 15 * x1**2 * x4
    bell += 60 * x1 * x2 * x3 + 6 * x1 * x5 + 15 * x2**3 + 15 * x2 * x4 + 10 * x3**2 + x6
    longest = (2016000 * mpmath.mpf(2) ** -60 / (bell * mpmath.exp(x1))) ** (mpmath.mpf(1) / 6)
    return max(1, int(mpmath.ceil(1 / (mpmath.mpf("0.99") * longest))))


def sine(lfo: Lfo, at: mpmath.mpf) -> mpmath.mpf:
    """sin 2 pi phi of the LFO's phase at an instant, the sine wave's l being its negative."""
    return mpmath.sinpi(2 * total_turns(lfo, at))


def sine_points(lfo: Lfo, s: mpmath.mpf, e: mpmath.mpf) -> list[mpmath.mpf]:
    """A piece of a sine LFO split at its quarter turns, for the quadrature."""
    quarter = mpmath.mpf(1) / 4
    first = int(mpmath.floor(total_turns(lfo, s) / quarter)) + 1
    last = int(mpmath.ceil(total_turns(lfo, e) / quarter)) - 1
    inner = [lfo.start + (m * quarter - lfo.turns[0]) / lfo.step for m in range(first, last + 1)]
    return [s, *(t for t in inner if s < t < e), e]


class Operators:
    """A voice's operators at an instant: each one's exact output from the exact phases and gains, and the bound of
    keptone-engine's error, as scripts/evaluation_references.py follows it with the inputs' errors beside."""

    def __init__(self, graph: Graph, kappa: mpmath.mpf, model: int, inputs: list[Inputs]) -> None:
        self.graph, self.kappa, self.model, self.inputs = graph, kappa, model, inputs
        self.outputs: dict[int, Value] = {}

    @staticmethod
    def summed(terms: list[Value]) -> Value:
        """Terms added in their order, each sum within u of itself."""
        u = ulps()
        total, error = mpmath.mpf(0), mpmath.mpf(0)
        for index, (value, term_error) in enumerate(terms):
            total += value
            error += term_error + (u * abs(total) if index > 0 else 0)
        return total, error

    def operator(self, k: int, fed: Value | None = None) -> None:
        """Operator k's output: mu its modulators' outputs and the feedback edge's kappa times the value fed back,
        none where it is given none, and g sin 2 pi (theta + mu)."""
        u = ulps()
        fed = fed if fed is not None else (mpmath.mpf(0), mpmath.mpf(0))
        theta, theta_error, g, g_error = self.inputs[k]
        terms = []
        for j in self.graph.modulators[k]:
            if self.graph.feedback == (j, k):
                value = self.kappa * fed[0]
                terms.append((value, abs(self.kappa) * fed[1] + u * abs(value)))
            else:
                terms.append(self.outputs[j])
        mu, mu_error = self.summed(terms)
        turns = theta + mu
        sine_value, cosine = mpmath.sinpi(2 * turns), mpmath.cospi(2 * turns)
        y = g * sine_value
        bound = g * 2 * mpmath.pi * abs(cosine) * (mu_error + u * abs(turns) + theta_error)
        bound += mpmath.mpf("2.46") * u * abs(y) + abs(sine_value) * g_error
        self.outputs[k] = (y, bound)

    def kepler(self) -> None:
        """A self-loop's delay-free solution, y = g sin Theta, Theta - beta sin Theta = Phi, beta = 2 pi kappa g
        below 1 or clamped (MATH §9.4, §9.6), and the bound that keptone-engine's point documents, the phase's and
        the gain's errors beside, the latter also in beta."""
        u = ulps()
        (k,) = self.graph.stage
        theta, theta_error, g, g_error = self.inputs[k]
        terms = [self.outputs[j] for j in self.graph.modulators[k] if (j, k) != self.graph.feedback]
        mu, mu_error = self.summed(terms)
        phase = theta + mu
        phase_error = mu_error + u * abs(phase) + theta_error
        beta = 2 * mpmath.pi * self.kappa * g
        beta_error = 3 * u * abs(beta) + 2 * mpmath.pi * abs(self.kappa) * g_error
        if self.model == RELAXATION and beta >= ONSET:
            message = f"a loop gain {beta} beyond the relaxation's onset"
            raise ValueError(message)
        if self.model == CLAMP and beta > mpmath.mpf(BETA_CLAMP):
            beta = mpmath.mpf(BETA_CLAMP)
        r = phase - mpmath.nint(phase)
        root = bracketed(
            lambda x: x - beta * mpmath.sin(x) - 2 * mpmath.pi * r,
            2 * mpmath.pi * r - beta - mpmath.mpf(2) ** -300,
            2 * mpmath.pi * r + beta + mpmath.mpf(2) ** -300,
        )
        y = g * mpmath.sin(root)
        residual = 4 * u * max(1, abs(2 * mpmath.pi * r))
        slope = 1 - beta * mpmath.cos(root)
        root_error = (residual + 2 * mpmath.pi * phase_error + beta_error * abs(mpmath.sin(root))) / slope
        bound = g * (abs(mpmath.cos(root)) * root_error + mpmath.mpf("1.46") * u * abs(mpmath.sin(root)))
        self.outputs[k] = (y, bound + u * abs(y) + abs(mpmath.sin(root)) * g_error)

    def stage_with(self, fed: Value) -> None:
        """The feedback stage's operators with a value fed back."""
        for k in self.graph.stage:
            self.operator(k, fed)

    def g_of(self, fed: mpmath.mpf) -> mpmath.mpf:
        """G(fed): the stage's last operator's output with a value fed back, exactly."""
        saved = dict(self.outputs)
        self.stage_with((fed, mpmath.mpf(0)))
        value = self.outputs[self.graph.stage[-1]][0]
        self.outputs = saved
        return value

    def derivative(self, fed: mpmath.mpf) -> mpmath.mpf:
        """G'(fed)."""
        slope: dict[int, mpmath.mpf] = {}
        outputs: dict[int, mpmath.mpf] = {}
        for k in self.graph.stage:
            theta, _, g, _ = self.inputs[k]
            mu, d = mpmath.mpf(0), mpmath.mpf(0)
            for j in self.graph.modulators[k]:
                if self.graph.feedback == (j, k):
                    mu += self.kappa * fed
                    d += self.kappa
                elif j in outputs:
                    mu += outputs[j]
                    d += slope[j]
                else:
                    mu += self.outputs[j][0]
            turns = theta + mu
            outputs[k] = g * mpmath.sinpi(2 * turns)
            slope[k] = g * 2 * mpmath.pi * mpmath.cospi(2 * turns) * d
        return slope[self.graph.stage[-1]]

    def entering(self, fed: mpmath.mpf) -> mpmath.mpf:
        """theta + mu of the operator that the feedback enters, reduced to a half turn."""
        to = self.graph.stage[0]
        mu = mpmath.mpf(0)
        for j in self.graph.modulators[to]:
            mu += self.kappa * fed if self.graph.feedback == (j, to) else self.outputs[j][0]
        turns = self.inputs[to][0] + mu
        return turns - mpmath.nint(turns)

    def fixed(self) -> None:
        """A loop's delay-free solution y_b = G(y_b), its loop gain below 1, and the bound of keptone-engine's
        error: G's at y_b and the residual's rounding over 1 - G', and the stopping rule's step, after which the
        stage's operators take it."""
        u = ulps()
        frm = self.graph.stage[-1]
        loop = self.kappa * mpmath.mpf(2 * mpmath.pi) ** len(self.graph.stage)
        for k in self.graph.stage:
            loop *= self.inputs[k][2]
        if loop >= ONSET:
            message = f"a loop gain {loop} beyond the relaxation's onset"
            raise ValueError(message)
        reach = abs(self.inputs[frm][2])
        root = bracketed(lambda y: y - self.g_of(y), -reach - mpmath.mpf(2) ** -300, reach + mpmath.mpf(2) ** -300)
        saved = dict(self.outputs)
        self.stage_with((root, mpmath.mpf(0)))
        g_error = self.outputs[frm][1]
        self.outputs = saved
        stop = 2 * u * max(1 / (2 * mpmath.pi), abs(self.entering(root))) / abs(self.kappa)
        error = (g_error + 2 * u * abs(root)) / abs(1 - self.derivative(root)) + stop
        self.stage_with((root, error))

    def voice(self) -> Value:
        """The carriers' sum, the feedback stage first, then the others in the plan's order (MATH §8.2)."""
        if self.graph.stage:
            if len(self.graph.stage) == 1:
                self.kepler()
            else:
                if self.model != RELAXATION:
                    message = "a loop of several operators under clamp"
                    raise ValueError(message)
                self.fixed()
        for k in self.graph.rest:
            self.operator(k)
        return self.summed([self.outputs[c] for c in self.graph.carriers])


def peak_gains(scenario: AudioScenario) -> list[mpmath.mpf]:
    """Each operator's largest gain over the scenario's notes: at the largest of its levels' targets, at its offset
    at each note's velocity, which its envelope never rises above."""
    peaks = [mpmath.mpf(0)] * OPERATORS
    for event in scenario.events:
        if event[0] != "on":
            continue
        for k, op in enumerate(scenario.operators):
            found = level_offset([op["output"], 0.0, 0.0, op["sensitivity"], float(event[3])])
            if found is None:
                continue
            for level in op["levels"]:
                value = operator_target(level, exact(found[0]))[0]
                if value is not None:
                    peaks[k] = max(peaks[k], gain(value))
    return peaks


def fit(scenario: AudioScenario, algorithms: list) -> None:
    """Under relaxation, lowers FB until the loop gain at every operator's largest gain lies below 0.85, short of
    the onset, 0.9: whole FBs down to 1, then FB times 2^-k below 1."""
    if scenario.model != RELAXATION or scenario.feedback == 0:
        return
    graph = Graph.of(algorithms[scenario.algorithm - 1], feedback=True)
    peaks = peak_gains(scenario)

    def loop(feedback: float) -> mpmath.mpf:
        value = exact(kappa_of(feedback)) * (2 * mpmath.pi) ** len(graph.stage)
        for k in graph.stage:
            value *= peaks[k]
        return value

    while loop(scenario.feedback) >= FITTED:
        scenario.feedback = scenario.feedback - 1 if scenario.feedback > 1 else scenario.feedback / 2


def check_samples(scenario: AudioScenario, rate: int, randoms: Iterator[int]) -> tuple[set[int], set[int]]:
    """The samples at which a rate's output is checked, every instant of the grid and three of the rate's own drawn
    at random, and those at which its phases are, every third instant of the grid and those three."""
    end = scenario.length * rate // GRID
    drawn = {int(next(randoms) % end) for _ in range(3)}
    every = {step * rate // GRID for step in range(scenario.length + 1)}
    third = {step * rate // GRID for step in range(0, scenario.length + 1, 3)}
    return every | drawn, third | drawn


def run(scenario: AudioScenario, rate: int, algorithms: list, cache: dict, randoms: Iterator[int]) -> list[Line]:
    """A scenario's checks at a rate."""
    outputs, phases = check_samples(scenario, rate, randoms)
    events = {}
    for event in scenario.events:
        events.setdefault((int(event[1]) * rate) // GRID, []).append(event)
    state = Run(scenario, rate, algorithms, cache)
    lines: list[Line] = [["rate", float(rate)]]
    previous = 0
    for sample in sorted(outputs | phases | set(events)):
        if sample > previous:
            state.advance(previous, sample)
        state.settle(sample)
        for event in events.get(sample, []):
            state.act(sample, event)
        state.settle(sample)
        previous = sample
        if sample in outputs:
            value, bound = state.output(sample)
            lines.append(["output", float(sample), float(value), float(bound)])
        if sample in phases:
            for slot in range(len(state.part.voices)):
                numbers: list[float] = [float(sample), float(slot)]
                for turns, error, _, _ in state.inputs(sample, slot):
                    numbers += [float(turns), float(error)]
                lines.append(["phases", *numbers])
    return lines


def designed() -> list[AudioScenario]:
    """Scenarios by hand: three pairs under relaxation with a triangle LFO, its sync and a moving pitch envelope,
    the rates' key the level's; six carriers under clamp at FB 7 with a deep sine LFO, the pitch envelope at rest
    and the exponential rate law; a loop of two with each voice's saw LFO; a loop of three with the sample and hold;
    a chain with a square LFO and the bend's steps; and five modulators of one carrier with each voice's sine LFO
    and a fast pitch envelope; each with notes that overlap and the controllers that move the pitch."""
    pairs = [
        operator([0, 1.0, 0.0, 7.0, 95.0, 60.0, 40.0, 30.0, 99.0, 80.0, 70.0, 60.0, 2.0, 99.0, 2.0]),
        operator([0, 2.0, 0.0, 9.0, 90.0, 50.0, 30.0, 30.0, 90.0, 50.0, 40.0, 30.0, 3.0, 80.0, 0.0]),
        operator([0, 3.0, 50.0, 5.0, 99.0, 70.0, 50.0, 20.0, 99.0, 70.0, 60.0, 50.0, 0.0, 90.0, 4.0]),
        operator([0, 0.5, 25.0, 7.0, 85.0, 75.0, 65.0, 40.0, 95.0, 60.0, 45.0, 20.0, 5.0, 70.0, 1.0]),
        operator([1, 2.0, 40.0, 10.0, 99.0, 80.0, 60.0, 25.0, 99.0, 85.0, 70.0, 40.0, 1.0, 85.0, 3.0]),
        operator([0, 7.0, 0.0, 7.0, 97.0, 55.0, 45.0, 35.0, 92.0, 66.0, 33.0, 11.0, 4.0, 75.0, 6.0]),
    ]
    carriers = [
        operator([0, 1.0, 0.0, 7.0, 90.0, 70.0, 50.0, 30.0, 99.0, 90.0, 80.0, 70.0, 1.0, 90.0, 0.0]),
        operator([1, 1.0, 50.0, 7.0, 80.0, 60.0, 40.0, 20.0, 95.0, 75.0, 65.0, 55.0, 2.0, 80.0, 3.0]),
        operator([0, 2.0, 30.0, 3.0, 99.0, 50.0, 60.0, 40.0, 99.0, 60.0, 80.0, 30.0, 3.0, 75.0, 5.0]),
        operator([1, 3.0, 10.0, 12.0, 70.0, 80.0, 90.0, 10.0, 80.0, 99.0, 50.0, 45.0, 0.0, 70.0, 7.0]),
        operator([0, 0.0, 0.0, 0.0, 99.0, 99.0, 99.0, 50.0, 99.0, 40.0, 99.0, 1.0, 7.0, 60.0, 2.0]),
        operator([0, 5.0, 75.0, 14.0, 60.0, 65.0, 70.0, 75.0, 99.0, 85.0, 90.0, 60.0, 2.0, 99.0, 4.0]),
    ]
    loops = [
        operator([0, 1.0, 0.0, 7.0, 88.0, 66.0, 44.0, 30.0, 99.0, 77.0, 55.0, 33.0, 2.0, 95.0, 1.0]),
        operator([0, 1.0, 1.0, 8.0, 80.0, 70.0, 60.0, 30.0, 85.0, 70.0, 55.0, 40.0, 3.0, 80.0, 2.0]),
        operator([0, 2.0, 0.0, 6.0, 92.0, 72.0, 52.0, 30.0, 99.0, 60.0, 70.0, 50.0, 1.0, 88.0, 0.0]),
        operator([0, 3.0, 0.0, 7.0, 75.0, 85.0, 65.0, 30.0, 90.0, 80.0, 60.0, 40.0, 4.0, 72.0, 3.0]),
        operator([0, 1.0, 0.0, 10.0, 99.0, 60.0, 50.0, 40.0, 99.0, 50.0, 70.0, 30.0, 2.0, 80.0, 1.0]),
        operator([0, 1.5, 0.0, 4.0, 70.0, 75.0, 80.0, 30.0, 95.0, 85.0, 75.0, 65.0, 6.0, 85.0, 5.0]),
    ]
    notes: list[Line] = [
        ["on", 0.0, 60.0, 100.0],
        ["on", 12.0, 67.0, 80.0],
        ["wheel", 18.0, 0.625],
        ["bend", 24.0, 0.5],
        ["off", 30.0, 60.0],
        ["per-note", 36.0, 67.0, 0.25],
        ["tune", 42.0, -20.0],
        ["off", 50.0, 67.0],
    ]
    chords: list[Line] = [
        ["on", 0.0, 48.0, 127.0],
        ["on", 9.0, 55.0, 90.0],
        ["on", 20.0, 72.0, 50.0],
        ["bend", 28.0, -0.75],
        ["off", 33.0, 48.0],
        ["wheel", 40.0, 1.0],
        ["tune", 45.0, 30.0],
        ["off", 52.0, 55.0],
    ]
    sines = [
        operator([0, 1.0, 0.0, 7.0, 90.0, 75.0, 60.0, 30.0, 99.0, 85.0, 75.0, 65.0, 3.0, 99.0, 2.0]),
        operator([0, 3.0, 0.0, 5.0, 85.0, 65.0, 55.0, 30.0, 92.0, 70.0, 50.0, 40.0, 2.0, 70.0, 4.0]),
        operator([1, 1.0, 20.0, 9.0, 95.0, 70.0, 80.0, 30.0, 99.0, 60.0, 80.0, 45.0, 0.0, 65.0, 1.0]),
        operator([0, 2.0, 50.0, 7.0, 80.0, 80.0, 70.0, 30.0, 88.0, 77.0, 66.0, 55.0, 5.0, 75.0, 3.0]),
        operator([0, 0.5, 0.0, 11.0, 99.0, 60.0, 40.0, 30.0, 95.0, 50.0, 60.0, 35.0, 4.0, 80.0, 6.0]),
        operator([0, 4.0, 0.0, 7.0, 75.0, 85.0, 65.0, 30.0, 90.0, 70.0, 80.0, 60.0, 1.0, 72.0, 0.0]),
    ]
    peg = [80.0, 70.0, 60.0, 50.0]
    still = [50.0, 50.0, 50.0, 50.0]
    return [
        scenario_of(
            [0, 5, 3.0, RELAXATION, 1, 0],
            [*peg, 62.0, 40.0, 56.0, 50.0],
            [60.0, 0, 1, 50.0, 4.0, 24.0, 2.0, 0.0, 50.0],
            pairs,
            notes,
        ),
        scenario_of(
            [0, 32, 7.0, CLAMP, 0, 1],
            [*peg, *still],
            [75.0, SINE, 0, 99.0, 6.0, 24.0, 7.0, 0.0, 99.0],
            carriers,
            chords,
        ),
        scenario_of(
            [1, 6, 1.0, RELAXATION, 1, 1],
            [70.0, 60.0, 90.0, 40.0, 45.0, 60.0, 50.0, 50.0],
            [80.0, 1, 1, 70.0, 5.0, 26.0, 12.0, 0.0, 30.0],
            loops,
            notes,
        ),
        scenario_of(
            [0, 4, 1.0, RELAXATION, 0, 0],
            [*peg, *still],
            [90.0, 5, 0, 60.0, 3.0, 24.0, 4.0, 0.0, 70.0],
            loops,
            chords,
        ),
        scenario_of(
            [0, 1, 2.0, RELAXATION, 1, 0],
            [99.0, 80.0, 99.0, 60.0, 70.0, 30.0, 55.0, 50.0],
            [45.0, 3, 1, 80.0, 7.0, 24.0, 12.0, 2.0, 99.0],
            pairs,
            notes,
        ),
        scenario_of(
            [1, 16, 3.0, RELAXATION, 1, 1],
            [99.0, 85.0, 95.0, 70.0, 80.0, 25.0, 60.0, 50.0],
            [85.0, SINE, 1, 75.0, 5.0, 22.0, 3.0, 0.0, 60.0],
            sines,
            chords,
        ),
    ]


def scenario_of(
    settings: list[float], pitch: list[float], controls: list[float], operators: list[dict], events: list[Line]
) -> AudioScenario:
    """A scenario from its head's numbers as the file writes them: its scope, algorithm, FB, model, rates' key and
    law; its pitch envelope's R1..R4 and L1..L4; its LFO's speed, wave, sync, PMD and PMS, its TRANSPOSE, and its
    bend's range and step and modulation wheel's range; its operators and its events."""
    scope, algorithm, feedback, model, rate_key, law = settings
    speed, wave, sync, pmd, pms, *function = controls
    return AudioScenario(
        int(scope),
        int(algorithm),
        feedback,
        int(model),
        int(rate_key),
        int(law),
        pitch[:4],
        pitch[4:],
        speed,
        int(wave),
        int(sync),
        pmd,
        pms,
        *function,
        operators,
        LENGTH,
        events,
    )


def events_of(randoms: Iterator[int], length: int) -> list[Line]:
    """Random input over so many steps: one to three notes at whole velocities and their releases, the modulation
    wheel, the bend, per-note pitches and the master tune."""
    events: list[Line] = [["on", 0.0, float(whole(randoms, 36, 84)), float(whole(randoms, 1, 127))]]
    held = [int(events[0][2])]
    played = list(held)
    notes = 1
    for step in range(1, length):
        roll = next(randoms) % 16
        if roll == 0 and notes < 3:
            key = whole(randoms, 36, 84)
            if key in played:
                continue
            held.append(key)
            played.append(key)
            notes += 1
            events.append(["on", float(step), float(key), float(whole(randoms, 1, 127))])
        elif roll == 1 and held:
            key = held.pop(int(next(randoms) % len(held)))
            events.append(["off", float(step), float(key)])
        elif roll == 2:
            events.append(["wheel", float(step), draw(randoms, 0.0, 1.0)])
        elif roll == 3:
            events.append(["bend", float(step), draw(randoms, -1.0, 1.0)])
        elif roll == 4:
            key = played[int(next(randoms) % len(played))]
            events.append(["per-note", float(step), float(key), draw(randoms, -2.0, 2.0)])
        elif roll == 5:
            events.append(["tune", float(step), draw(randoms, -50.0, 50.0)])
    return events


def drawn(randoms: Iterator[int], algorithms: list) -> AudioScenario:
    """A scenario drawn at random: its algorithm, its feedback, under relaxation fitted below the onset or under
    clamp, its operators' frequencies, envelopes, levels and sensitivities, its LFO and its pitch envelope, at rest
    where the rates' key is the frequency's."""

    def rate() -> float:
        return pick(randoms, [lambda: draw(randoms, 20.0, 99.0), lambda: float(whole(randoms, 40, 99))])

    def level() -> float:
        return pick(randoms, [lambda: draw(randoms, 1.0, 99.0), lambda: float(whole(randoms, 1, 99))])

    def one() -> dict:
        mode = float(next(randoms) % 5 == 0)
        coarse = pick(randoms, [lambda: float(whole(randoms, 0, 31)), lambda: draw(randoms, 0.0, 31.0)])
        tuning = [mode, coarse, draw(randoms, 0.0, 99.0), draw(randoms, 0.0, 14.0)]
        envelope = [rate() for _ in range(4)] + [level() for _ in range(4)]
        return operator([*tuning, *envelope, *(float(whole(randoms, 0, n)) for n in (7, 99, 7))])

    algorithm = whole(randoms, 1, 32)
    model = CLAMP if algorithm not in (4, 6) and next(randoms) & 1 else RELAXATION
    feedback = pick(randoms, [lambda: float(whole(randoms, 0, 7)), lambda: draw(randoms, 0.0, 1.0)])
    rate_key = int(next(randoms) & 1)
    pitch_levels = [level() for _ in range(4)] if rate_key == 1 else [50.0] * 4
    scenario = AudioScenario(
        scope=int(next(randoms) & 1),
        algorithm=algorithm,
        feedback=feedback,
        model=model,
        rate_key=rate_key,
        law=int(next(randoms) & 1),
        pitch_rates=[rate() for _ in range(4)],
        pitch_levels=pitch_levels,
        speed=draw(randoms, 0.0, 99.0),
        wave=whole(randoms, 0, 5),
        sync=int(next(randoms) & 1),
        pmd=draw(randoms, 0.0, 99.0),
        pms=pick(randoms, [lambda: float(whole(randoms, 0, 7)), lambda: draw(randoms, 0.0, 7.0)]),
        transpose=float(whole(randoms, 12, 36)),
        bend_range=draw(randoms, 0.0, 12.0),
        bend_step=pick(randoms, [lambda: 0.0, lambda: float(whole(randoms, 1, 12))]),
        wheel=draw(randoms, 0.0, 99.0),
        operators=[one() for _ in range(OPERATORS)],
    )
    scenario.events = events_of(randoms, scenario.length)
    fit(scenario, algorithms)
    return scenario


def lines() -> Iterator[Line]:
    """Each scenario's lines: its head, its events, and its checks at each rate."""
    algorithms = read_algorithms()
    randoms = splitmix64(SEED)
    scenarios = designed()
    for scenario in scenarios:
        fit(scenario, algorithms)
    scenarios += [drawn(randoms, algorithms) for _ in range(RANDOM)]
    for scenario in scenarios:
        yield scenario.head()
        yield from scenario.events
        cache: dict = {}
        for rate in RATES:
            yield from run(scenario, rate, algorithms, cache, randoms)


def main() -> None:
    """Writes the file."""
    mpmath.mp.prec = 400
    rate_references.LOG2_A4 = mpmath.log(440, 2)
    rate_references.LOWEST = mpmath.mpf(MEASURED_LOWEST)
    rate_references.HIGHEST = mpmath.mpf(MEASURED_HIGHEST)
    out = [HEADER.rstrip("\n")]
    for name, *numbers in lines():
        out.append(" ".join([str(name), *(f"{to_bits(float(x)):016x}" for x in numbers)]))
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of a part's output under everything that moves its voices, for keptone-engine's tests.

    python3 scripts/signal_references.py

Runs scenarios of a part of six operators and its input, each at one rate, its events at any samples, as
scripts/audio_references.py runs its own, whose laws, solutions and bounds it takes, and with what those leave out
(docs/MATH.md §2.5, §4.7, §6.4, §7): the LFO's delay and its fade, a tremolo with a sensitivity of each operator, the
breath controller on it and aftertouch on the EG bias, a glide from the key before under retain while the
portamento's foot switch is on, a pitch envelope that moves the key of the envelopes' rates under
`scaling.rate_key = frequency`, whose envelopes it drives over each sample as scripts/drive_references.py does, and
notes that end, their operators falling to the end level of `eg.end_db`, from which their gains are 0 (§4.6, §13.3),
with silences between them through which the LFO runs on. Every range and depth lies on its scale. It records the
output at samples drawn at random, half of them soon after an event, at each event's sample and at the one after it.

A phase is the integral of its frequency from its key-on, as there; where the fade or a glide moves the pitch, by
mpmath's Gauss-Legendre quadrature at 40 digits between every instant at which a law of the pitch gives way to
another. The bounds of keptone-engine's errors are those that audio_references.py follows, and beside them:

- lambda's at the rule's nodes: the glide's documented error, and the fade's times the depth that it moves; and a
  sample whose fade or glide moves takes at most `osc.max_pieces` parts, 256, whose sum lies within 255u of itself.
- A level's: that of the amplitude modulation, Delta T = S log2(1/r), S = (A_max/8) alpha: its own 3.62u of itself
  and alpha's, and S/(r ln 2) times r's, which is what `kept` documents, its slopes times the errors of the bias, of
  the depth and of the wave.

A sample that lies so near a jump of the wave, a boundary of the fade or an operator's crossing of the end level that
keptone-engine may take either side of it is left out. It writes crates/keptone-engine/tests/data/signal.txt, every
number as the 16 hexadecimal digits of its binary64, so that the file is the same every time.
"""

import itertools
import math
from collections.abc import Iterator
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

import mpmath

import audio_references
import rate_references
from audio_references import (
    CLAMP,
    OPERATORS,
    RELAXATION,
    SINE,
    WAVE_ROUNDING,
    AudioScenario,
    Depth,
    Inputs,
    Peg,
    Run,
    fit,
    gain,
    integrals,
    lfo_corners,
    operator_constant,
    rule_parts,
    sine_points,
    wave_jumps,
    wave_slope,
)
from binary64 import splitmix64, to_bits
from control_references import (
    amplitude_sensitivity,
    amplitude_sensitivity_error,
    bias,
    controllers,
    depth,
    modulation,
    pitch_sensitivity,
)
from evaluation_references import read_algorithms
from lfo_references import Lfo
from pitch_references import ratio_of
from portamento_references import Glide
from rate_references import (
    LevelScenario,
    Scenario,
    Voice,
    draw,
    exact,
    jumps,
    pick,
    ulps,
    wave_error,
    wave_of,
    whole,
)

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "signal.txt"
SEED = 0x7369676E616C
RATES = (44100, 48000, 88200, 96000)
CHECKS = 96
AFTER = 600
SATURATION = Fraction(255, 256)
MAX_STEPS = 2048
PIECES = 256
END_DB = -200

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/signal_references.py with mpmath; do not edit.
# Every number the binary64 bits in hexadecimal:
#   signal rate length, then scope algorithm FB model rate_key law, R1..R4
#     L1..L4 of the pitch envelope, the LFO's speed wave sync PMD PMS,
#     TRANSPOSE, the bend's range and step, the modulation wheel's range, then
#     for OP1 to OP6 its mode (0 ratio, 1 fixed) COARSE FINE DETUNE R1..R4
#     L1..L4 RATE SCALING OUTPUT LEVEL VELOCITY SENSITIVITY, as audio.txt has
#     them; then the LFO's DELAY and AMD, OP1's to OP6's AMS, the ranges of the
#     breath controller, on the amplitude, and of aftertouch, on the EG bias,
#     and the portamento's TIME; the length and the events in samples: on
#     sample key velocity | off sample key | wheel sample position | bend
#     sample position | per-note sample key keys | tune sample cents | foot
#     sample on | breath sample position | aftertouch sample position
#   output sample, the output and its bound: the binary64 nearest to the exact
#     value, within u/2 of it, which the bound leaves out
"""

type Line = list[str | float]


@dataclass
class Signal(AudioScenario):
    """A part's patch and function data with what moves its voices beside, its rate, and its input at samples."""

    rate: int = 48000
    delay: float = 0.0
    amd: float = 0.0
    ams: list[float] = field(default_factory=lambda: [0.0] * OPERATORS)
    breath: float = 0.0
    aftertouch: float = 0.0
    time: float = 0.0

    def line(self) -> Line:
        """The scenario's line."""
        numbers = self.head()[1:-1]
        more = [self.delay, self.amd, *self.ams, self.breath, self.aftertouch, self.time]
        return ["signal", float(self.rate), float(self.length), *numbers, *more]

    def pitch(self) -> Scenario:
        """The scenario's pitch, with its delay and its portamento."""
        scenario = super().pitch()
        scenario.delay, scenario.time = self.delay, self.time
        return scenario

    def driven(self) -> bool:
        """Whether the pitch envelope moves the key of the envelopes' rates."""
        return self.rate_key == 0 and any(level != 50.0 for level in self.pitch_levels)

    def levels(self) -> LevelScenario:
        """The scenario's levels, its envelopes driven where the key of their rates moves."""
        scenario = super().levels()
        scenario.driven = int(self.driven())
        return scenario


@dataclass
class Pitch:
    """What a voice's pitch does from one sample to another: the integrals of 2^lambda over it in samples in the
    ratio mode and in the fixed mode, and what bounds keptone-engine's errors on it, as audio_references.Stretch."""

    ratio: mpmath.mpf
    fixed: mpmath.mpf
    moved_error: mpmath.mpf
    highest: mpmath.mpf
    largest: mpmath.mpf
    corners: int
    jumps: list
    turns_error: mpmath.mpf
    depth_error: mpmath.mpf
    parts: int


def quadrature(function: object, points: list[mpmath.mpf]) -> mpmath.mpf:
    """An integral over consecutive pieces at 40 digits."""
    with mpmath.workdps(40):
        return mpmath.quad(function, points, method="gauss-legendre")


def fade_corners(lfo: Lfo, saturated: mpmath.mpf | None) -> list[mpmath.mpf]:
    """The instants at which the LFO's fade begins to rise, meets the depth's saturation and is over."""
    if lfo.fade_stage == "full":
        return []
    if lfo.fade_stage != "waiting":
        message = "a fade carried over"
        raise ValueError(message)
    start = lfo.fade_start + exact(lfo.wait[0])
    corners = [start, start + exact(lfo.rise[0])]
    if saturated is not None and 0 < saturated < 1:
        corners.insert(1, start + saturated * exact(lfo.rise[0]))
    return corners


def fade_at(lfo: Lfo, at: mpmath.mpf) -> mpmath.mpf:
    """w at any instant."""
    if lfo.fade_stage == "full":
        return mpmath.mpf(1)
    start = lfo.fade_start + exact(lfo.wait[0])
    return min(max((at - start) / exact(lfo.rise[0]), mpmath.mpf(0)), mpmath.mpf(1))


class Moved(Run):
    """A scenario as keptone-engine runs it, as audio_references.Run, with what moves its voices beside."""

    def __init__(self, scenario: Signal, algorithms: list) -> None:
        """A part with no note yet."""
        super().__init__(scenario, scenario.rate, algorithms, {})
        self.scenario: Signal = scenario
        self.breath, self.aftertouch, self.driven_to = 0.0, 0.0, 0
        self.end_level = 256 * (14 + mpmath.mpf(END_DB) * mpmath.log(10, 2) / 20)
        self.crossing = False
        self.over: set[int] = set()

    def act(self, sample: int, event: Line) -> None:
        """An event at a sample."""
        if event[0] == "breath":
            self.breath = float(event[2])
        elif event[0] == "aftertouch":
            self.aftertouch = float(event[2])
        else:
            super().act(sample, event)

    def settle(self, sample: int) -> None:
        """Takes the envelopes up to a sample, driven over every sample where their rates' key moves."""
        for voice in self.part.voices:
            voice.settle(sample, self.ends)
        if self.scenario.driven():
            for n in range(self.driven_to + 1, sample + 1):
                self.levels.drive(n)
            self.driven_to = max(self.driven_to, sample)
        else:
            self.levels.settle(sample)

    def lfo_of(self, voice: Voice) -> Lfo:
        """The LFO that a voice takes."""
        return voice.lfo if voice.lfo is not None else self.part.lfo

    def stretch(self, slot: int, voice: Voice, a: int, b: int) -> Pitch:
        """A voice's pitch from sample a, after its events, to sample b."""
        del slot
        scenario, lfo = self.scenario, self.lfo_of(voice)
        wave = scenario.wave
        start, finish = mpmath.mpf(a), mpmath.mpf(b)
        peg = Peg.of(voice.envelope, start, finish)
        first = controllers([(self.part.wheel, scenario.wheel)])[0]
        sigma, whole_depth = exact(pitch_sensitivity(scenario.pms)), exact(depth(scenario.pmd))
        limit, held = exact(SATURATION), exact(first)
        saturated = (limit - held) / whole_depth if whole_depth > 0 else None

        def amplitude(at: mpmath.mpf) -> mpmath.mpf:
            """A = sigma min(255/256, d w + the controllers' depth)."""
            return sigma * min(limit, whole_depth * fade_at(lfo, at) + held)

        glide = voice.glide
        gliding = glide is not None and not glide.arrived
        fading = [corner for corner in fade_corners(lfo, saturated) if start < corner < finish]
        moves = sigma != 0 and whole_depth != 0 and amplitude(start) != amplitude(finish)
        sounds = sigma != 0 and max(amplitude(start), amplitude(finish)) != 0
        corners = lfo_corners(lfo, wave, start, finish) if sounds else []
        inside = [instant for instant in corners if start < instant < finish]
        arrival = []
        if gliding:
            end = glide.end()
            arrival = [end[0]] if end is not None and start < end[0] < finish else []
        if gliding or moves:
            splits = sorted({*(line[1] for line in peg.lines[:-1]), *inside, *fading, *arrival})
            ratio, fixed = self.moved(voice, [start, *splits, finish], peg, amplitude, glide if gliding else None)
        else:
            ratio, fixed = integrals(peg.lines, inside, lfo, wave, amplitude(start))
        glide_error, glide_size = mpmath.mpf(0), mpmath.mpf(0)
        if gliding:
            (d, e), (_, e2) = glide.value(a), glide.value(min(b, math.floor(glide.end()[0])))
            glide_error, glide_size = max(e, e2) + 2 * ulps() * abs(d), abs(d)
        at_end = mpmath.mpf(0)
        if moves:
            fade_error = max(lfo.fade(a)[0][1], lfo.fade(b)[0][1], 8 * ulps())
            at_end = abs(sigma) * whole_depth * fade_error
        most_parts = rule_parts(lfo, amplitude(finish), peg.lines) if wave == SINE and sounds else 1
        return Pitch(
            ratio,
            fixed,
            peg.error + glide_error,
            peg.highest + max(glide_size, 0),
            peg.largest + glide_size,
            len(peg.lines) - 1 + len(inside) + len(fading) + len(arrival),
            wave_jumps(lfo, wave, corners),
            lfo.phase(b)[2],
            at_end,
            PIECES if gliding or moves else most_parts,
        )

    def moved(
        self, voice: Voice, points: list[mpmath.mpf], peg: Peg, amplitude: object, glide: Glide | None
    ) -> tuple[mpmath.mpf, mpmath.mpf]:
        """The integrals of 2^lambda where the fade or a glide moves the pitch, between consecutive points, at each of
        which one of its laws gives way to another."""
        lfo, wave = self.lfo_of(voice), self.scenario.wave
        ratio, fixed = mpmath.mpf(0), mpmath.mpf(0)
        for s, e in itertools.pairwise(points):
            if e <= s:
                continue
            middle = (s + e) / 2
            line = next(line for line in peg.lines if line[0] <= middle <= line[1])
            turned = mpmath.floor(audio_references.total_turns(lfo, middle))
            held = lfo.held(middle) if wave == 5 else Fraction(0)
            gone = glide is None or (end := glide.end()) is None or middle >= end[0]

            def swing(at: mpmath.mpf, turned: mpmath.mpf = turned, held: Fraction = held) -> mpmath.mpf:
                """The LFO's pitch on the piece, its turns from the piece's own whole turn."""
                return amplitude(at) * wave_of(wave, audio_references.total_turns(lfo, at) - turned, held)

            def sum_of(at: mpmath.mpf, line: tuple = line, *, gone: bool = gone) -> mpmath.mpf:
                """Lambda in the ratio mode."""
                offset = mpmath.mpf(0) if gone else glide.value(at)[0]
                return line[2] + line[3] * (at - line[0]) + offset + swing(at)

            cuts = sine_points(lfo, s, e) if wave == SINE else [s, e]
            ratio += quadrature(lambda at, law=sum_of: mpmath.mpf(2) ** law(at), cuts)
            fixed += quadrature(lambda at, law=swing: mpmath.mpf(2) ** law(at), cuts)
        return ratio, fixed

    def advance(self, a: int, b: int) -> None:
        """Each voice's phases from sample a, after its events, to sample b, and the bounds of keptone-engine's."""
        u = ulps()
        scenario = self.scenario
        for slot, voice in enumerate(self.part.voices):
            if slot in self.over:
                continue
            stretch = self.stretch(slot, voice, a, b)
            full = Depth.of(self.part)
            amplitude = abs(full.value())
            lfo_error = full.error(scenario.wave, stretch.turns_error) + stretch.depth_error
            rounding = WAVE_ROUNDING[scenario.wave] + 3 * wave_slope(scenario.wave)
            for k, op in enumerate(scenario.operators):
                constant, constant_error = operator_constant(self.part, voice, op)
                swing, lam_error = amplitude, lfo_error + u * amplitude * (2 + rounding)
                ratio, integral, ratio_error, top = mpmath.mpf(1), stretch.fixed, u, constant + amplitude
                if op["mode"] == 0:
                    ratio = exact(ratio_of(Fraction(op["coarse"]), Fraction(op["fine"])))
                    integral, ratio_error = stretch.ratio, 5 * u
                    swing += stretch.largest
                    lam_error += stretch.moved_error + u * (3 * stretch.largest + swing)
                    top += stretch.highest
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

    def near(self, sample: int) -> bool:
        """Whether a sample whose output has been taken lies so near a jump of the wave, a boundary of the fade or an
        operator's crossing of the end level that keptone-engine may take either side of it."""
        lfos = [self.lfo_of(voice) for voice in self.part.voices]
        return self.crossing or any(jumps(self.scenario.wave, lfo, sample) or lfo.fade(sample)[1] for lfo in lfos)

    def output(self, sample: int) -> tuple[mpmath.mpf, mpmath.mpf]:
        """The output at a sample, whether an operator crosses the end level there taken anew."""
        self.crossing = False
        return super().output(sample)

    def ended(self, sample: int) -> None:
        """Marks the voices whose keys are up and whose carriers have all fallen below the end level, which give nothing
        from there on."""
        for slot, voice in enumerate(self.levels.voices):
            if slot in self.over or self.scenario.driven() or any(e is None for e in voice.envelopes):
                continue
            levels = [voice.envelopes[c].level(mpmath.mpf(sample), voice.offsets[c])[0] for c in self.graph.carriers]
            released = all(e.stage == 3 or e.resting for e in voice.envelopes)
            if released and all(level is None or level < self.end_level - 1 for level in levels):
                self.over.add(slot)

    def kept(self, sample: int, lfo: Lfo) -> tuple[mpmath.mpf, mpmath.mpf]:
        """r of MATH §7.2 at a sample, with the bound of keptone-engine's error."""
        u = ulps()
        scenario = self.scenario
        turns, _, turns_error = lfo.phase(sample)
        ell = wave_of(scenario.wave, turns, lfo.held(sample))
        ell_error = wave_error(scenario.wave, ell, turns_error)
        (fade, fade_error), _ = lfo.fade(sample)
        first, second, first_error, second_error = controllers([(self.breath, scenario.breath)])
        found = modulation(scenario.amd, fade, first, second)
        a, a_error = exact(found[1]), found[3] + second_error + first_error
        a_error += exact(depth(scenario.amd)) * fade_error
        left = bias([(self.aftertouch, scenario.aftertouch)])
        b, b_error = exact(left[0]), left[2] + left[3]
        room = exact(SATURATION) - b
        held = min(a, room)
        h = (1 - ell) / 2
        r = 1 - b - held * h
        error = u * (abs(1 - b) + h * (abs(room) + 2 * abs(held)) + abs(r))
        error += b_error * (1 + h) + h * a_error + held / 2 * ell_error
        return r, error

    def inputs(self, sample: int, slot: int) -> list[Inputs]:
        """A voice's operators' phases and gains at a sample, the amplitude modulation in the gains, each with the
        bound of keptone-engine's error."""
        u = ulps()
        voice, levels = self.part.voices[slot], self.levels.voices[slot]
        r, r_error = self.kept(sample, self.lfo_of(voice))
        values = []
        for k in range(OPERATORS):
            turns = self.turns[slot][k]
            reduced = turns - mpmath.floor(turns)
            error = self.errors[slot][k] + mpmath.mpf(2) ** -53 + (sample - self.starts[slot]) * mpmath.mpf(2) ** -105
            envelope = levels.envelopes[k]
            level, level_error = None, mpmath.mpf(0)
            if envelope is not None:
                if self.scenario.driven():
                    level, level_error = envelope.level()
                else:
                    level, level_error = envelope.level(mpmath.mpf(sample), levels.offsets[k])
            if level is not None and abs(level - self.end_level) <= 10 * level_error:
                self.crossing = True
            if level is None or level < self.end_level:
                values.append((reduced, error, mpmath.mpf(0), mpmath.mpf(0)))
                continue
            ams = self.scenario.ams[k]
            scale = MAX_STEPS / 8 * exact(amplitude_sensitivity(ams))
            lowered = -scale * mpmath.log(r, 2)
            level_error += (amplitude_sensitivity_error(ams) + mpmath.mpf("3.62") * u) * abs(lowered)
            level_error += scale / (r * mpmath.log(2)) * r_error + u * abs(level - lowered)
            g = gain(level - lowered)
            values.append((reduced, error, g, g * (mpmath.log(2) / 256 * level_error + mpmath.mpf("1.86") * u)))
        return values


def checks_of(scenario: Signal, randoms: Iterator[int]) -> set[int]:
    """The samples that a scenario checks: half of them drawn at random, half within so many after an event drawn at
    random, and each event's and the one after it."""
    end = scenario.length - 1
    at = [int(event[1]) for event in scenario.events]
    drawn = {int(next(randoms) % (end + 1)) for _ in range(CHECKS // 2)}
    drawn |= {at[int(next(randoms) % len(at))] + int(next(randoms) % AFTER) for _ in range(CHECKS // 2)}
    return {n for n in (*drawn, *at, *(n + 1 for n in at)) if n <= end}


def run(scenario: Signal, checks: set[int]) -> list[Line]:
    """A scenario's lines."""
    mpmath.mp.prec = 400
    rate_references.LOG2_A4 = mpmath.log(440, 2)
    algorithms = read_algorithms()
    events: dict[int, list[Line]] = {}
    for event in scenario.events:
        events.setdefault(int(event[1]), []).append(event)
    state = Moved(scenario, algorithms)
    lines: list[Line] = [scenario.line(), *scenario.events]
    previous = 0
    for sample in sorted(checks | set(events)):
        if sample > previous:
            state.advance(previous, sample)
        state.settle(sample)
        for event in events.get(sample, []):
            state.act(sample, event)
        if not scenario.driven():
            state.settle(sample)
        previous = sample
        if sample in checks:
            value, bound = state.output(sample)
            if not state.near(sample):
                lines.append(["output", float(sample), float(value), float(bound)])
        state.ended(sample)
    return lines


def events_of(randoms: Iterator[int], scenario: Signal) -> list[Line]:
    """Random input: up to three notes at whole velocities and their releases, the controllers, the bend, per-note
    pitches, the master tune and the portamento's foot switch, some at one sample."""
    events: list[Line] = []
    if scenario.time > 0:
        events.append(["foot", 0.0, 1.0])
    events.append(["on", 0.0, float(whole(randoms, 36, 84)), float(whole(randoms, 1, 127))])
    played = [int(events[-1][2])]
    held = list(played)
    at = 0
    while (at := at + whole(randoms, 0, scenario.length // 10)) < scenario.length:
        roll = next(randoms) % 9
        if roll in (0, 1) and len(played) < 3:
            key = whole(randoms, 36, 84)
            if key not in played:
                held.append(key)
                played.append(key)
                events.append(["on", float(at), float(key), float(whole(randoms, 1, 127))])
        elif roll == 2 and held:
            events.append(["off", float(at), float(held.pop(int(next(randoms) % len(held))))])
        elif roll == 3:
            events.append(["wheel", float(at), draw(randoms, 0.0, 1.0)])
        elif roll == 4:
            events.append(["bend", float(at), draw(randoms, -1.0, 1.0)])
        elif roll == 5:
            key = played[int(next(randoms) % len(played))]
            events.append(["per-note", float(at), float(key), draw(randoms, -2.0, 2.0)])
        elif roll == 6:
            events.append(["breath", float(at), draw(randoms, 0.0, 1.0)])
        elif roll == 7:
            events.append(["aftertouch", float(at), draw(randoms, 0.0, 1.0)])
        else:
            events.append(["tune", float(at), draw(randoms, -50.0, 50.0)])
    return events


def silences(randoms: Iterator[int]) -> tuple[list[Line], int]:
    """Short notes that end, each some samples to some thousands after the one before, some before that has ended, and
    the length that holds them."""
    events: list[Line] = []
    at = whole(randoms, 0, 3000)
    keys: list[int] = []
    for _ in range(6):
        key = whole(randoms, 36, 84)
        while key in keys:
            key = 36 + (key - 35) % 49
        keys.append(key)
        released = at + whole(randoms, 1, 900)
        events.append(["on", float(at), float(key), float(whole(randoms, 40, 127))])
        events.append(["off", float(released), float(key)])
        at = released + pick(randoms, [lambda: whole(randoms, 1, 1500), lambda: whole(randoms, 3000, 9000)])
        if next(randoms) & 1:
            events.append(["bend", float(whole(randoms, released, at)), draw(randoms, -1.0, 1.0)])
    return sorted(events, key=lambda event: event[1]), at


def drawn(randoms: Iterator[int], kind: int, algorithms: list) -> Signal:
    """A scenario drawn at random, of one of the kinds that share the laws out: a tremolo and an EG bias; a vibrato
    whose fade rises after a delay; glides from key to key; a pitch envelope that moves the rates' key; a tremolo
    and a vibrato together with a pitch envelope or a glide; and notes that end, with silences between them."""

    def rate() -> float:
        return pick(randoms, [lambda: draw(randoms, 40.0, 99.0), lambda: float(whole(randoms, 50, 99))])

    def level() -> float:
        return pick(randoms, [lambda: draw(randoms, 1.0, 99.0), lambda: float(whole(randoms, 1, 99))])

    def one() -> dict:
        mode = float(next(randoms) % 6 == 0)
        coarse = pick(randoms, [lambda: float(whole(randoms, 0, 9)), lambda: draw(randoms, 0.0, 9.0)])
        tuning = [mode, coarse, draw(randoms, 0.0, 99.0), draw(randoms, 0.0, 14.0)]
        envelope = [rate() for _ in range(4)] + [level() for _ in range(4)]
        numbers = [whole(randoms, 0, 7), whole(randoms, 60, 99), whole(randoms, 0, 7)]
        return audio_references.operator([*tuning, *envelope, *map(float, numbers)])

    algorithm = whole(randoms, 1, 32)
    model = CLAMP if algorithm not in (4, 6) and next(randoms) & 1 else RELAXATION
    feedback = pick(randoms, [lambda: float(whole(randoms, 0, 7)), lambda: draw(randoms, 0.0, 1.0)])
    vibrato, tremolo, delay = kind in (1, 4, 5), kind in (0, 4, 5), kind == 1 or (kind == 4 and next(randoms) & 1)
    glides, driven = kind == 2 or (kind == 4 and next(randoms) & 1), kind == 3
    rate_key = 0 if driven else 1
    bends = driven or (not glides and next(randoms) & 1)
    scenario = Signal(
        scope=int(next(randoms) & 1),
        algorithm=algorithm,
        feedback=feedback,
        model=model,
        rate_key=rate_key,
        law=int(next(randoms) & 1),
        pitch_rates=[draw(randoms, 60.0, 99.0) for _ in range(4)],
        pitch_levels=[draw(randoms, 30.0, 70.0) if bends else 50.0 for _ in range(4)],
        speed=draw(randoms, 40.0, 99.0),
        wave=whole(randoms, 0, 5),
        sync=int(next(randoms) & 1),
        pmd=draw(randoms, 0.0, 99.0) if vibrato else 0.0,
        pms=float(whole(randoms, 1, 7)) if vibrato else 0.0,
        transpose=float(whole(randoms, 12, 36)),
        bend_range=draw(randoms, 0.0, 12.0),
        bend_step=pick(randoms, [lambda: 0.0, lambda: float(whole(randoms, 1, 12))]),
        wheel=draw(randoms, 0.0, 99.0) if vibrato else 0.0,
        operators=[one() for _ in range(OPERATORS)],
        rate=int(RATES[next(randoms) % len(RATES)]) if not driven else 48000,
        length=whole(randoms, 6000, 14000) if not driven else 2400,
        delay=draw(randoms, 1.0, 12.0) if delay else 0.0,
        amd=draw(randoms, 0.0, 99.0) if tremolo else 0.0,
        ams=[float(whole(randoms, 0, 3)) if tremolo else 0.0 for _ in range(OPERATORS)],
        breath=draw(randoms, 0.0, 99.0) if tremolo else 0.0,
        aftertouch=draw(randoms, 0.0, 60.0) if tremolo else 0.0,
        time=draw(randoms, 1.0, 60.0) if glides else 0.0,
    )
    if kind == 5:
        for op in scenario.operators:
            op["rates"][3], op["levels"][3] = float(whole(randoms, 80, 95)), 0.0
        scenario.events, scenario.length = silences(randoms)
    else:
        scenario.events = events_of(randoms, scenario)
    fit(scenario, algorithms)
    return scenario


def main() -> None:
    """Writes the file, the scenarios side by side."""
    mpmath.mp.prec = 400
    rate_references.LOG2_A4 = mpmath.log(440, 2)
    algorithms = read_algorithms()
    randoms = splitmix64(SEED)
    kinds = [0] * 7 + [1] * 6 + [2] * 6 + [3] * 5 + [4] * 8 + [5] * 6
    scenarios = [drawn(randoms, kind, algorithms) for kind in kinds]
    checks = [checks_of(scenario, randoms) for scenario in scenarios]
    out = [HEADER.rstrip("\n")]
    with ProcessPoolExecutor() as pool:
        for lines in pool.map(run, scenarios, checks):
            for name, *numbers in lines:
                out.append(" ".join([str(name), *(f"{to_bits(float(x)):016x}" for x in numbers)]))
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

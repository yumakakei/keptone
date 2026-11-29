#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of a voice's pitch and its operators' levels at four rates for keptone-engine's tests.

    python3 scripts/rate_references.py

Runs scenarios of a part and its input, every event on the grid of 1/300 s that 44.1, 48, 96 and 192 kHz share
(docs/MATH.md §0.3, §16), at each of the four rates as keptone-engine runs them, in exact arithmetic: the part's LFO,
keyed at every key-on, or each voice's own under `lfo.scope = voice` (§6.5); each note's voice in a slot of its own,
its pitch envelope from L4 (§5) and, while the portamento's foot switch is on, its glide from the part's previous key
under retain (§7.3); the modulation wheel's depth of the pitch, the bend, the per-note pitches and the master tune
(§2.4, §7.1). The laws are those that scripts/peg_references.py, lfo_references.py, portamento_references.py and
control_references.py compute and follow, imported from them, with the keys' pitches, the detune and the fixed pitch of
§2.1-§2.3. It records, at every third instant of the grid, at the sample after each event and after each end of a pitch
envelope's segment and at samples of each rate's own drawn at random, each voice's pitch envelope's level, its stage
and the instant at which its piece began, the LFO's wave and fade, and the pitches of OP1 in the ratio mode and OP2 in
the fixed mode.

Its level scenarios run OP1's and OP2's envelopes (§4) from their offsets at whole output levels, velocity
sensitivities and velocities (§3.2): where the rates' key holds still, under `scaling.rate_key = level` or a pitch
envelope at rest at 0, as scripts/envelope_references.py runs an envelope; and where the pitch envelope moves it, the
envelopes driven over each sample as scripts/drive_references.py drives them. It records each operator's level, its
stage and the instant at which its piece began, at every instant of the grid where the envelopes are driven and every
third elsewhere, at the sample after each event and after each end of a segment, and at samples of each rate's own.

Beside each value it gives a bound on keptone-engine's error, first order in u = 2^-53, which it follows from the
errors that keptone-engine's functions document through every piece of law, and none, a NaN, for a value that lies so
near a jump or a boundary that keptone-engine may take either side of it. The exact values are the same at every rate
where the instant is: so are the rates at the instants they share, within the sum of their bounds. It writes
crates/keptone-engine/tests/data/rate.txt, every number as the 16 hexadecimal digits of its binary64, so that the file
is the same every time.
"""

import copy
import itertools
import math
from collections.abc import Callable, Iterator
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

import mpmath

from binary64 import splitmix64, to_bits, uniform
from control_references import (
    bend,
    controllers,
    depth,
    modulation,
    nearer,
    pitch_sensitivity,
    pitch_sensitivity_error,
)
from drive_references import Driven, key_pieces
from envelope_references import Envelope as OperatorEnvelope
from level_references import offset as level_offset
from lfo_references import MASK, Lfo, streams
from peg_references import Envelope
from pitch_references import FIXED_DETUNE_STEP, MEASURED_HIGHEST, MEASURED_LOWEST, phi
from portamento_references import Glide, kappa, kappa_error

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "rate.txt"
SEED = 0x72617465
RANDOM = 6
RATES = (44100, 48000, 96000, 192000)
GRID = 300
LENGTH = 60
NAN = float("nan")

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/rate_references.py with mpmath; do not edit.
# Every number the binary64 bits in hexadecimal:
#   scenario scope R1..R4 L1..L4 of the pitch envelope, the LFO's speed delay
#     wave sync PMD PMS, TRANSPOSE, OP1's DETUNE, OP2's COARSE FINE DETUNE, the
#     bend's range and step, the modulation wheel's range, the portamento's
#     TIME, and the length in steps of 1/300 s; then its events, each at a step
#     of 1/300 s: on step key velocity | off step key | wheel step position |
#     bend step position | per-note step key keys | tune step cents |
#     foot step on
#   rate fe, then its checks: check sample slot, P_EG and its bound, the stage
#     (0 to 3 a segment, 4 held, 5 resting, NaN near an end), the instant in
#     samples at which its piece began and its bound, the wave and its bound,
#     the fade and its bound, and the pitches of OP1 and OP2 and their bounds:
#     each value the binary64 nearest to the exact one, within u/2 of it,
#     which the bound leaves out, and a NaN bound where it is not compared
#   levels driven rate_key law, R1..R4 L1..L4 of the pitch envelope,
#     TRANSPOSE, then OP1's and OP2's R1..R4 L1..L4, rate scaling, output level
#     and velocity sensitivity, and the length in steps of 1/300 s; then its
#     events: on step key velocity | off step key
#   rate fe, then its checks: level sample slot, then for OP1 and OP2 T and
#     its bound (-inf and 0 where it is silent), the stage, and the instant in
#     samples at which its piece began and its bound, NaN where they lie so
#     near the end of a segment that keptone-engine may not have taken it yet
"""

type Line = list[str | float]
type Value = tuple[mpmath.mpf, mpmath.mpf]

LOG2_A4 = mpmath.mpf(0)
LOWEST = mpmath.mpf(0)
HIGHEST = mpmath.mpf(0)


def ulps() -> mpmath.mpf:
    """u = 2^-53."""
    return mpmath.mpf(2) ** -53


def exact(value: Fraction | mpmath.mpf | float) -> mpmath.mpf:
    """A rational or a binary64 as an mpmath number at the working precision."""
    if isinstance(value, Fraction):
        return mpmath.mpf(value.numerator) / value.denominator
    return mpmath.mpf(value)


@dataclass
class Scenario:
    """A part's patch and function data as the pitch takes them, and its input on the grid."""

    scope: int
    rates: list[float]
    levels: list[float]
    speed: float
    delay: float
    wave: int
    sync: int
    pmd: float
    pms: float
    transpose: float
    detune: float
    fixed: tuple[float, float, float]
    bend_range: float
    bend_step: float
    wheel: float
    time: float
    length: int = LENGTH
    events: list[Line] = field(default_factory=list)

    def head(self) -> Line:
        """The scenario's line."""
        return [
            "scenario",
            float(self.scope),
            *self.rates,
            *self.levels,
            self.speed,
            self.delay,
            float(self.wave),
            float(self.sync),
            self.pmd,
            self.pms,
            self.transpose,
            self.detune,
            *self.fixed,
            self.bend_range,
            self.bend_step,
            self.wheel,
            self.time,
            float(self.length),
        ]


def key_pitch(key: Fraction) -> Value:
    """12-TET's pitch of a key at A4 = 440 Hz, with the bound that TwelveTet::pitch documents."""
    u = ulps()
    pitch = LOG2_A4 + exact(key - 69) / 12
    return pitch, u * (abs(pitch) + mpmath.mpf("1.62") * abs(LOG2_A4) + abs(exact(key - 69)) / 6)


def detuned(detune: float, pitch: Value) -> Value:
    """The key's pitch with its detune of §2.2, with the bound of keptone-engine's error: the
    pitch's, the detune's 18u of itself and its change with the pitch's error, and the sum's."""
    u = ulps()
    p, p_error = pitch
    clamped = min(max(p, LOWEST), HIGHEST)
    scale = mpmath.mpf("0.0209") * (exact(detune) - 7) / 7
    delta = scale * mpmath.exp(-mpmath.mpf("0.396") * clamped) * clamped
    slope = 0 if clamped != p else abs(scale * mpmath.exp(-mpmath.mpf("0.396") * p) * (1 - mpmath.mpf("0.396") * p))
    total = p + delta
    return total, p_error + 18 * u * abs(delta) + slope * p_error + u * abs(total)


def fixed_pitch(coarse: float, fine: float, detune: float) -> Value:
    """The fixed mode's pitch of §2.3 under `osc.fixed_detune = msfa`, with the bound that
    fixed_pitch documents."""
    u = ulps()
    phase = phi(Fraction(coarse))
    steps = Fraction(detune) - 7
    delta = FIXED_DETUNE_STEP * steps if steps > 0 else Fraction(0)
    sum_ = exact(phase + Fraction(fine) / 100)
    pitch = mpmath.log(10, 2) * sum_ + exact(delta)
    error = abs(pitch) + mpmath.log(10, 2) * (2 * abs(sum_) + abs(exact(phase)) + abs(exact(fine)) / 100)
    return pitch, u * (error + 2 * abs(exact(delta)))


def wave_of(wave: int, turns: mpmath.mpf, held: Fraction) -> mpmath.mpf:
    """l of MATH §6.2 at a phase in turns, the value held given."""
    if wave == 0:
        return abs(4 * turns - 2) - 1
    if wave == 1:
        return 1 - 2 * turns
    if wave == 2:
        return 2 * turns - 1
    if wave == 3:
        return mpmath.mpf(-1) if turns < mpmath.mpf(1) / 2 else mpmath.mpf(1)
    if wave == 4:
        return -mpmath.sinpi(2 * turns)
    return exact(held)


def wave_error(wave: int, value: mpmath.mpf, turns_error: mpmath.mpf) -> mpmath.mpf:
    """The bound of keptone-engine's wave at a phase within an error of its own: shape's
    documented error, and the wave's slope times the phase's."""
    u = ulps()
    if wave == 0:
        return u + 4 * turns_error
    if wave in (1, 2):
        return u / 2 + 2 * turns_error
    if wave == 4:
        return mpmath.mpf("1.46") * u * abs(value) + 2 * mpmath.pi * turns_error + mpmath.mpf(2) ** -1074
    return mpmath.mpf(0)


def jumps(wave: int, lfo: Lfo, sample: int) -> bool:
    """Whether the wave lies so near a jump, the saws' and the sample and hold's at a wrap and
    the square's there and at half a turn, that keptone-engine may take either side."""
    if wave in (0, 4):
        return False
    if lfo.near_wrap(sample):
        return True
    turns, _, error = lfo.phase(sample)
    return wave == 3 and abs(turns - mpmath.mpf(1) / 2) <= 10 * error


@dataclass
class Voice:
    """A note's voice: its slot, its key after transposition, its pitch envelope, its glide, its
    own LFO under `lfo.scope = voice` and its per-note pitch."""

    slot: int
    key: int
    transposed: Fraction
    envelope: Envelope
    glide: Glide | None
    lfo: Lfo | None
    per_note: Fraction = Fraction(0)

    def settle(self, sample: int, ends: list[mpmath.mpf]) -> None:
        """Takes the pitch envelope's ends and the glide's arrival up to a sample, the ends'
        instants recorded."""
        while (end := self.envelope.end()) is not None and end[0] <= sample:
            ends.append(end[0])
            self.envelope.next()
        if self.glide is not None and (arrival := self.glide.end()) is not None and arrival[0] <= sample:
            self.glide.next()

    def near_end(self, sample: int) -> bool:
        """Whether the sample lies within ten times their errors of the pitch envelope's
        piece's start or of its segment's end, where keptone-engine may not have taken it yet or
        may have taken it already."""
        start, start_error = self.envelope.start
        if start_error > 0 and abs(start - sample) <= 10 * start_error:
            return True
        end = self.envelope.end()
        return end is not None and abs(end[0] - sample) <= 10 * end[1]


class Part:
    """A part at a rate, as keptone-engine runs it: its LFO, its controllers' and its bend's
    positions, its foot switch, its master tune and the voices of its notes."""

    def __init__(self, scenario: Scenario, rate: int) -> None:
        """A part from sample 0, its LFO there at phase 0 with its full depth."""
        self.scenario, self.rate = scenario, rate
        seeds = streams(0, 0)
        self.voices_seed = seeds[1]
        self.lfo = Lfo(float(rate), scenario.speed, seeds[0], 0)
        self.wheel, self.position, self.foot, self.cents = 0.0, 0.0, False, 0.0
        self.previous: Fraction | None = None
        self.voices: list[Voice] = []

    def act(self, sample: int, event: Line) -> None:
        """An event at a sample."""
        scenario = self.scenario
        kind = event[0]
        if kind == "on":
            self.key_on(sample, int(event[2]))
        elif kind == "off":
            for voice in self.voices:
                if voice.key == int(event[2]):
                    voice.envelope.key_off(mpmath.mpf(sample))
        elif kind == "wheel":
            self.wheel = float(event[2])
        elif kind == "bend":
            self.position = float(event[2])
        elif kind == "per-note":
            for voice in self.voices:
                if voice.key == int(event[2]):
                    voice.per_note = Fraction(event[3])
        elif kind == "tune":
            self.cents = float(event[2])
        elif kind == "foot":
            self.foot = bool(event[2])
        else:
            message = f"an event of no kind: {kind}"
            raise ValueError(message)
        del scenario

    def key_on(self, sample: int, key: int) -> None:
        """A key-on: the part's LFO keyed under the part's scope, a voice in the next slot, its
        pitch envelope from L4 and its glide from the previous key under retain while the foot
        switch is on and TIME is above 0."""
        scenario = self.scenario
        if scenario.scope == 0:
            self.lfo.key_on(sample, bool(scenario.sync), scenario.delay)
        nth = len(self.voices)
        target = Fraction(key) + Fraction(scenario.transpose) - 24
        envelope = Envelope({"rates": scenario.rates, "levels": scenario.levels}, float(self.rate))
        envelope.key_on(mpmath.mpf(sample))
        glide = None
        speed = kappa(scenario.time)
        if self.foot and speed is not None and self.previous is not None:
            offset = exact(self.previous - target) / 12
            start = (offset, ulps() * abs(offset))
            glide = Glide(sample, start, (speed, kappa_error(scenario.time)), Fraction(1, 4), float(self.rate))
        own = self.own_lfo(sample, nth) if scenario.scope == 1 else None
        self.voices.append(Voice(nth, key, target, envelope, glide, own))
        self.previous = target

    def own_lfo(self, sample: int, nth: int) -> Lfo:
        """The part's m-th note's own LFO from the part's at its key-on, as Lfo::of_voice makes
        it: with LFO SYNC at phase 0 there, its values counted from 0; without it at the part's
        phase, its values counted from the part's there; its delay from the start."""
        scenario = self.scenario
        own = copy.copy(self.lfo)
        own.seed = self.voices_seed
        base = nth << 32
        if scenario.sync:
            own.start, own.turns, own.draws, own.base = sample, (mpmath.mpf(0), mpmath.mpf(0)), 0, base
        else:
            own.base = (base - self.lfo.count(sample)) & MASK
        own.set_fade(sample, scenario.delay, "waiting", (Fraction(0), mpmath.mpf(0)))
        return own

    def constants(self, voice: Voice) -> tuple[Value, Value]:
        """OP1's and OP2's constants: the key's pitch with OP1's detune, the bend, the per-note
        pitch and the master tune; OP2's fixed pitch with the bend and the per-note pitch."""
        u = ulps()
        scenario = self.scenario
        bent, bent_error = bend(self.position, scenario.bend_range, scenario.bend_step)
        moved = exact(bent + voice.per_note)
        moved_error = bent_error + u * abs(moved)
        moved, moved_error = moved / 12, moved_error / 12 + u * abs(moved / 12)
        tune = exact(Fraction(self.cents)) / 1200
        tune_error = u * abs(tune)
        key, key_error = detuned(scenario.detune, key_pitch(voice.transposed))
        sum_ = key + moved
        ratio = sum_ + tune
        ratio_error = key_error + moved_error + u * abs(sum_) + tune_error + u * abs(ratio)
        fixed, fixed_error = fixed_pitch(*scenario.fixed)
        total = fixed + moved
        return (ratio, ratio_error), (total, fixed_error + moved_error + u * abs(total))

    def check(self, sample: int, voice: Voice) -> Line:
        """A voice's check at a sample."""
        u = ulps()
        scenario = self.scenario
        envelope = voice.envelope
        level, level_error = envelope.level(mpmath.mpf(sample))
        near = voice.near_end(sample)
        stage = 4 if envelope.held else 5 if envelope.resting else envelope.stage
        start, start_error = envelope.start
        lfo = voice.lfo if voice.lfo is not None else self.lfo
        turns, _, turns_error = lfo.phase(sample)
        value = wave_of(scenario.wave, turns, lfo.held(sample))
        value_error = wave_error(scenario.wave, value, turns_error)
        (fade, fade_error), fading = lfo.fade(sample)
        jumped = jumps(scenario.wave, lfo, sample)
        first, second, first_error, second_error = controllers([(self.wheel, scenario.wheel)])
        found = modulation(scenario.pmd, fade, first, second)
        depth_value, depth_error = exact(found[0]), found[2] + first_error + second_error
        depth_error += (exact(depth(scenario.pmd)) + exact(depth(nearer(scenario.pmd)))) * fade_error
        sigma = exact(pitch_sensitivity(scenario.pms))
        sigma_error = pitch_sensitivity_error(scenario.pms) * abs(sigma)
        lfo_pitch = sigma * depth_value * value
        lfo_error = abs(sigma * depth_value) * value_error + abs(sigma * value) * depth_error
        lfo_error += sigma_error * abs(depth_value * value) + 2 * u * abs(lfo_pitch)
        glide, glide_error = voice.glide.value(sample) if voice.glide is not None else (mpmath.mpf(0), mpmath.mpf(0))
        moved = exact(level) + glide
        moved_error = level_error + glide_error + u * abs(moved)
        moving = moved + lfo_pitch
        moving_error = moved_error + lfo_error + u * abs(moving)
        (ratio, ratio_error), (fixed, fixed_error) = self.constants(voice)
        first_pitch = ratio + moving
        second_pitch = fixed + lfo_pitch
        compared = not (jumped or fading)
        pitches = [
            float(first_pitch),
            float(ratio_error + moving_error + u * abs(first_pitch)) if compared else NAN,
            float(second_pitch),
            float(fixed_error + lfo_error + u * abs(second_pitch)) if compared else NAN,
        ]
        return [
            "check",
            float(sample),
            float(voice.slot),
            float(exact(level)),
            float(level_error),
            NAN if near else float(stage),
            float(start),
            float(start_error),
            float(value),
            NAN if jumped else float(value_error),
            float(exact(fade)),
            NAN if fading else float(fade_error),
            *pitches,
        ]


def run(scenario: Scenario, rate: int, evaluations: set[int]) -> tuple[list[Line], list[mpmath.mpf]]:
    """A scenario's checks at a rate, at its evaluations' samples, and the instants at which
    its pitch envelopes' segments ended."""
    part = Part(scenario, rate)
    at = {(int(event[1]) * rate) // GRID for event in scenario.events}
    lines: list[Line] = [["rate", float(rate)]]
    ends: list[mpmath.mpf] = []
    for sample in sorted(at | evaluations):
        for voice in part.voices:
            voice.settle(sample, ends)
        for event in (event for event in scenario.events if (int(event[1]) * rate) // GRID == sample):
            part.act(sample, event)
        for voice in part.voices:
            voice.settle(sample, ends)
        if sample in evaluations:
            lines.extend(part.check(sample, voice) for voice in part.voices)
    return lines, ends


def evaluations_of(scenario: Scenario, rate: int, randoms: Iterator[int]) -> set[int]:
    """The samples at which a rate is checked: every third step of the grid, the sample after
    each event, and three of the rate's own drawn at random."""
    end = scenario.length * rate // GRID
    shared = {step * rate // GRID for step in range(0, scenario.length + 1, 3)}
    after = {(int(event[1]) * rate) // GRID + 1 for event in scenario.events}
    drawn = {int(next(randoms) % end) for _ in range(3)}
    return {sample for sample in shared | after | drawn if sample <= end}


def draw(randoms: Iterator[int], low: float, high: float) -> float:
    """A real of [low, high]."""
    return uniform(randoms, low, high)


def whole(randoms: Iterator[int], low: int, high: int) -> int:
    """An integer of [low, high]."""
    return low + int(next(randoms) % (high - low + 1))


def pick(randoms: Iterator[int], choices: list[Callable[[], float]]) -> float:
    """One of the choices, each as likely."""
    return choices[next(randoms) % len(choices)]()


def events_of(randoms: Iterator[int], length: int) -> list[Line]:
    """Random input over so many steps: notes, their releases, the modulation wheel, the bend,
    per-note pitches, the master tune and the portamento's foot switch, the foot switch on from
    the start in half of them."""
    events: list[Line] = []
    held: list[int] = []
    played: list[int] = []
    if next(randoms) & 1:
        events.append(["foot", 0.0, 1.0])
    notes = 0
    for step in range(length):
        roll = next(randoms) % 16
        if roll in (0, 1) and notes < 4:
            key = whole(randoms, 36, 84)
            if key in held:
                continue
            held.append(key)
            played.append(key)
            notes += 1
            events.append(["on", float(step), float(key), draw(randoms, 1.0, 127.0)])
        elif roll == 2 and held:
            key = held.pop(int(next(randoms) % len(held)))
            events.append(["off", float(step), float(key)])
        elif roll == 3:
            events.append(["wheel", float(step), draw(randoms, 0.0, 1.0)])
        elif roll == 4:
            events.append(["bend", float(step), draw(randoms, -1.0, 1.0)])
        elif roll == 5 and played:
            key = played[int(next(randoms) % len(played))]
            events.append(["per-note", float(step), float(key), draw(randoms, -2.0, 2.0)])
        elif roll == 6:
            events.append(["tune", float(step), draw(randoms, -50.0, 50.0)])
        elif roll == 7:
            events.append(["foot", float(step), float(next(randoms) & 1)])
    return events


def drawn(randoms: Iterator[int]) -> Scenario:
    """A scenario drawn at random, its parameters on their scales and beyond them."""

    def rate() -> float:
        return pick(randoms, [lambda: draw(randoms, 40.0, 99.0), lambda: float(whole(randoms, 60, 99))])

    def level() -> float:
        return pick(randoms, [lambda: draw(randoms, 0.0, 99.0), lambda: float(whole(randoms, 0, 99))])

    scenario = Scenario(
        scope=int(next(randoms) & 1),
        rates=[rate() for _ in range(4)],
        levels=[level() for _ in range(4)],
        speed=pick(randoms, [lambda: draw(randoms, 0.0, 99.0), lambda: draw(randoms, 99.0, 160.0)]),
        delay=pick(randoms, [lambda: 0.0, lambda: draw(randoms, 0.0, 99.0)]),
        wave=whole(randoms, 0, 5),
        sync=int(next(randoms) & 1),
        pmd=draw(randoms, 0.0, 99.0),
        pms=pick(randoms, [lambda: float(whole(randoms, 0, 7)), lambda: draw(randoms, 0.0, 7.0)]),
        transpose=float(whole(randoms, 12, 36)),
        detune=draw(randoms, 0.0, 14.0),
        fixed=(draw(randoms, 0.0, 3.9), draw(randoms, 0.0, 99.0), draw(randoms, 0.0, 14.0)),
        bend_range=draw(randoms, 0.0, 12.0),
        bend_step=pick(randoms, [lambda: 0.0, lambda: float(whole(randoms, 1, 12)), lambda: draw(randoms, 0.0, 6.0)]),
        wheel=draw(randoms, 0.0, 99.0),
        time=pick(randoms, [lambda: draw(randoms, 1.0, 99.0), lambda: float(whole(randoms, 20, 80))]),
    )
    scenario.events = events_of(randoms, scenario.length)
    return scenario


def designed() -> list[Scenario]:
    """Scenarios by hand: a triangle LFO with its sync and a delay under the part's scope and a
    glide; the sample and hold without sync under each voice's own; a square with the
    modulation wheel; a sine under each voice's own with sync, per-note pitches and the master
    tune; and the saws, each with notes that overlap and releases within the scenario."""
    base = {
        "rates": [70.0, 60.0, 80.0, 65.0],
        "levels": [80.0, 30.0, 55.0, 50.0],
        "detune": 10.0,
        "fixed": (2.0, 50.0, 9.0),
        "bend_range": 2.0,
        "wheel": 99.0,
        "transpose": 24.0,
    }
    notes: list[Line] = [
        ["on", 1.0, 60.0, 100.0],
        ["on", 8.0, 67.0, 90.0],
        ["off", 18.0, 60.0],
        ["on", 24.0, 55.0, 64.0],
        ["off", 36.0, 67.0],
        ["off", 48.0, 55.0],
    ]
    made = [
        Scenario(0, speed=70.0, delay=20.0, wave=0, sync=1, pmd=40.0, pms=6.0, bend_step=0.0, time=60.0, **base),
        Scenario(1, speed=80.0, delay=0.0, wave=5, sync=0, pmd=60.0, pms=5.0, bend_step=2.0, time=0.0, **base),
        Scenario(0, speed=90.0, delay=5.0, wave=3, sync=1, pmd=0.0, pms=7.0, bend_step=0.5, time=30.0, **base),
        Scenario(1, speed=60.0, delay=10.0, wave=4, sync=1, pmd=99.0, pms=4.0, bend_step=0.0, time=0.0, **base),
        Scenario(0, speed=75.0, delay=0.0, wave=1, sync=0, pmd=50.0, pms=3.5, bend_step=12.0, time=0.0, **base),
        Scenario(1, speed=95.0, delay=0.0, wave=2, sync=1, pmd=70.0, pms=7.0, bend_step=3.0, time=45.0, **base),
    ]
    controls: list[list[Line]] = [
        [["foot", 0.0, 1.0], ["bend", 12.0, 0.5], ["bend", 28.0, -1.0]],
        [["bend", 4.0, 0.75], ["bend", 20.0, -0.3]],
        [["foot", 0.0, 1.0], ["wheel", 4.0, 0.4], ["wheel", 20.0, 1.0], ["bend", 32.0, 0.9]],
        [["per-note", 12.0, 60.0, 1.5], ["tune", 16.0, 25.0], ["per-note", 28.0, 55.0, -0.75], ["tune", 40.0, -40.0]],
        [["bend", 6.0, 0.33], ["bend", 26.0, 1.0], ["wheel", 10.0, 0.8]],
        [["foot", 0.0, 1.0], ["wheel", 2.0, 0.5], ["bend", 13.0, -0.6], ["tune", 30.0, 12.5]],
    ]
    for scenario, extra in zip(made, controls, strict=True):
        scenario.events = sorted([*notes, *extra], key=lambda event: event[1])
    return made


@dataclass
class LevelScenario:
    """A part's patch as an operator's level takes it, and its notes on the grid: whether the rates' key moves, as
    the pitch envelope moves it under `scaling.rate_key = frequency` and the engine drives the envelopes' progress
    over each sample, or holds still, under `level` or where the pitch envelope rests at 0; the rates' key and the
    rate law; and OP1's and OP2's envelopes, rate scalings, output levels and velocity sensitivities."""

    driven: int
    rate_key: int
    law: int
    pitch_rates: list[float]
    pitch_levels: list[float]
    transpose: float
    operators: list[dict]
    length: int
    events: list[Line] = field(default_factory=list)

    def head(self) -> Line:
        """The scenario's line."""
        numbers: list[float] = [float(self.driven), float(self.rate_key), float(self.law)]
        numbers += [*self.pitch_rates, *self.pitch_levels, self.transpose]
        for operator in self.operators:
            numbers += [*operator["rates"], *operator["levels"], operator["scaling"]]
            numbers += [operator["output"], operator["sensitivity"]]
        return ["levels", *numbers, float(self.length)]

    def settings(self, rate: int) -> dict:
        """The envelopes' settings at a rate: `eg.clock_hz`, `eg.attack_jump` and `eg.static_segments` at their
        defaults, and the scenario's rate law."""
        return {"rate": float(rate), "clock": 49096.0, "law": self.law, "jump": 1, "waits": 1}


@dataclass
class LevelVoice:
    """A note's voice for its levels: its slot, its key and its key after transposition, its pitch envelope, OP1's
    and OP2's envelopes and offsets, and the instant at which each envelope's piece began, with its error."""

    slot: int
    key: int
    transposed: Fraction
    pitch: Envelope
    envelopes: list
    offsets: list[mpmath.mpf | None]
    since: list[Value]


class LevelPart:
    """A part at a rate as its operators' levels take it: the voices of its notes."""

    def __init__(self, scenario: LevelScenario, rate: int) -> None:
        """A part with no note yet."""
        self.scenario, self.rate = scenario, rate
        self.voices: list[LevelVoice] = []
        self.ends: list[tuple[int, int, mpmath.mpf, mpmath.mpf]] = []

    def key_on(self, sample: int, key: int, velocity: float) -> None:
        """A key-on: a voice in the next slot, its pitch envelope from L4 and each operator's envelope from its rest
        at L4's level at its offset, the rates' key k' where it holds still."""
        scenario = self.scenario
        transposed = Fraction(key) + Fraction(scenario.transpose) - 24
        pitch = Envelope({"rates": scenario.pitch_rates, "levels": scenario.pitch_levels}, float(self.rate))
        pitch.key_on(mpmath.mpf(sample))
        envelopes, offsets = [], []
        for operator in scenario.operators:
            found = level_offset([operator["output"], 0.0, 0.0, operator["sensitivity"], velocity])
            offset = None if found is None else exact(found[0])
            parameters = {"rates": operator["rates"], "levels": operator["levels"], "scaling": operator["scaling"]}
            if offset is None:
                envelopes.append(None)
            elif scenario.driven:
                driven = Driven(parameters, scenario.settings(self.rate), float(offset))
                driven.key_on()
                envelopes.append(driven)
            else:
                envelope = OperatorEnvelope(parameters, scenario.settings(self.rate), float(transposed), float(offset))
                envelope.key_on(mpmath.mpf(sample), offset)
                envelopes.append(envelope)
            offsets.append(offset)
        since = [(mpmath.mpf(sample), mpmath.mpf(0)) for _ in envelopes]
        self.voices.append(LevelVoice(len(self.voices), key, transposed, pitch, envelopes, offsets, since))

    def key_off(self, sample: int, key: int) -> None:
        """A key-off: the voices of the key in segment 3 from where they are, but where it has begun."""
        for voice in self.voices:
            if voice.key != key:
                continue
            voice.pitch.key_off(mpmath.mpf(sample))
            for k, envelope in enumerate(voice.envelopes):
                if envelope is None or envelope.stage == 3:
                    continue
                if self.scenario.driven:
                    envelope.key_off()
                else:
                    envelope.key_off(mpmath.mpf(sample), voice.offsets[k])
                voice.since[k] = (mpmath.mpf(sample), mpmath.mpf(0))

    def settle(self, sample: int) -> None:
        """Takes the still envelopes' ends up to a sample, each where the next piece begins."""
        for voice in self.voices:
            for k, envelope in enumerate(voice.envelopes):
                if envelope is None:
                    continue
                while (end := envelope.end()) is not None and end[0] <= sample:
                    voice.since[k] = end
                    self.ends.append((voice.slot, k, end[0], end[1]))
                    envelope.next(voice.offsets[k])

    def drive(self, sample: int) -> None:
        """Drives each voice's envelopes over the sample that ends at a sample, the rates' key k' + 12 P_EG on the
        pitch envelope's pieces, each end where the next piece begins."""
        for voice in self.voices:
            pieces = key_pieces(voice.pitch, sample, float(voice.transposed))
            for k, envelope in enumerate(voice.envelopes):
                if envelope is None:
                    continue
                ends: list[tuple[mpmath.mpf, mpmath.mpf]] = []
                envelope.drive(pieces, mpmath.mpf(sample - 1), ends)
                for end in ends:
                    voice.since[k] = end
                    self.ends.append((voice.slot, k, end[0], end[1]))

    def record(self, sample: int, voice: LevelVoice) -> tuple[int, int, list[tuple]]:
        """A voice's values at a sample: for OP1 and OP2 T or None with its error, the stage, and the instant at
        which its piece began with its error."""
        values = []
        for k, envelope in enumerate(voice.envelopes):
            start, start_error = voice.since[k]
            if envelope is None:
                values.append((None, mpmath.mpf(0), 5, start, start_error))
                continue
            if self.scenario.driven:
                level, error = envelope.level()
            else:
                level, error = envelope.level(mpmath.mpf(sample), voice.offsets[k])
            stage = 4 if envelope.held else 5 if envelope.resting else envelope.stage
            values.append((level, error, stage, start, start_error))
        return sample, voice.slot, values


type Record = tuple[int, int, list[tuple]]
type End = tuple[int, int, mpmath.mpf, mpmath.mpf]


def level_line(record: Record, ends: list[End]) -> Line:
    """A check's line from a voice's values at a sample, an envelope's end within ten times its error of the
    sample marking its values there, where keptone-engine may not have taken it yet or may have taken it already."""
    sample, slot, values = record
    numbers: list[float] = [float(sample), float(slot)]
    for k, (level, error, stage, start, start_error) in enumerate(values):
        close = any(s == slot and j == k and abs(instant - sample) <= 10 * bound for s, j, instant, bound in ends)
        if level is None:
            numbers += [-math.inf, NAN if close else 0.0]
        else:
            numbers += [float(level), NAN if close else float(error)]
        numbers += [NAN if close else float(stage), float(start), NAN if close else float(start_error)]
    return ["level", *numbers]


def level_run(scenario: LevelScenario, rate: int, recorded: Callable[[int], bool]) -> tuple[list[Record], list[End]]:
    """A level scenario at a rate: each voice's values at the samples that are recorded, and the envelopes' ends,
    by slot and operator; every sample where the envelopes are driven, and elsewhere the events' samples and those
    recorded."""
    part = LevelPart(scenario, rate)
    records: list[Record] = []
    end = scenario.length * rate // GRID
    at = {(int(event[1]) * rate) // GRID for event in scenario.events}
    samples = range(end + 1) if scenario.driven else sorted(at | {n for n in range(end + 1) if recorded(n)})
    for sample in samples:
        if scenario.driven:
            if sample > 0:
                part.drive(sample)
        else:
            part.settle(sample)
        for event in (event for event in scenario.events if (int(event[1]) * rate) // GRID == sample):
            if event[0] == "on":
                part.key_on(sample, int(event[2]), float(event[3]))
            else:
                part.key_off(sample, int(event[2]))
        if not scenario.driven:
            part.settle(sample)
        if recorded(sample):
            records.extend(part.record(sample, voice) for voice in part.voices)
    return records, part.ends


def level_evaluations(scenario: LevelScenario, rate: int, randoms: Iterator[int]) -> set[int]:
    """The samples at which a rate's levels are checked: every step of the grid where the envelopes are driven and
    every third elsewhere, the sample after each event, and three of the rate's own drawn at random."""
    end = scenario.length * rate // GRID
    stride = 1 if scenario.driven else 3
    shared = {step * rate // GRID for step in range(0, scenario.length + 1, stride)}
    after = {(int(event[1]) * rate) // GRID + 1 for event in scenario.events}
    drawn = {int(next(randoms) % end) for _ in range(3)}
    return {sample for sample in shared | after | drawn if sample <= end}


def operator_of(randoms: Iterator[int]) -> dict:
    """An operator's envelope drawn at random: rates fast enough that segments end within a scenario, levels, a rate
    scaling, a whole output level and velocity sensitivity."""

    def rate() -> float:
        return pick(randoms, [lambda: draw(randoms, 70.0, 99.0), lambda: float(whole(randoms, 75, 99))])

    def level() -> float:
        return pick(randoms, [lambda: draw(randoms, 0.0, 99.0), lambda: float(whole(randoms, 0, 99))])

    return {
        "rates": [rate() for _ in range(4)],
        "levels": [level() for _ in range(4)],
        "scaling": pick(randoms, [lambda: float(whole(randoms, 0, 7)), lambda: draw(randoms, 0.0, 7.0)]),
        "output": float(whole(randoms, 50, 99)),
        "sensitivity": float(whole(randoms, 0, 7)),
    }


def notes_of(randoms: Iterator[int], length: int) -> list[Line]:
    """Notes over so many steps, their whole velocities, and their releases."""
    events: list[Line] = []
    held: list[int] = []
    for step in range(length):
        roll = next(randoms) % 6
        if roll == 0 and len(held) < 3:
            key = whole(randoms, 36, 84)
            if key not in held:
                held.append(key)
                events.append(["on", float(step), float(key), float(whole(randoms, 1, 127))])
        elif roll == 1 and held:
            events.append(["off", float(step), float(held.pop(int(next(randoms) % len(held))))])
    return events


def level_drawn(randoms: Iterator[int], driven: int) -> LevelScenario:
    """A level scenario drawn at random: where the envelopes are driven, a pitch envelope that moves the rates' key,
    some of its rates far faster than their scale, under `frequency`, over 15 steps; elsewhere one under `level`, or
    one at rest at 0 under `frequency`, over 60."""
    rate_key = 0 if driven else int(next(randoms) & 1)

    def pitch_rate() -> float:
        return pick(randoms, [lambda: draw(randoms, 80.0, 99.0), lambda: float(whole(randoms, 80, 99)), lambda: 1e7])

    moving = driven or rate_key == 1
    scenario = LevelScenario(
        driven=driven,
        rate_key=rate_key,
        law=int(next(randoms) & 1),
        pitch_rates=[pitch_rate() for _ in range(4)],
        pitch_levels=[draw(randoms, 0.0, 99.0) if moving else 50.0 for _ in range(4)],
        transpose=float(whole(randoms, 12, 36)),
        operators=[operator_of(randoms), operator_of(randoms)],
        length=15 if driven else 60,
    )
    scenario.events = notes_of(randoms, scenario.length)
    if not any(event[0] == "on" for event in scenario.events):
        scenario.events.insert(0, ["on", 0.0, 60.0, 100.0])
    return scenario


def level_designed() -> list[LevelScenario]:
    """Level scenarios by hand: two whose rates' key holds still, under `level` with a pitch envelope that moves and
    under `frequency` with one at rest, the second under the exponential law; and two driven, a slow and a fast pitch
    envelope moving the key across ramps of q, each with notes that overlap and releases within it."""
    first = {"rates": [90.0, 70.0, 60.0, 75.0], "levels": [99.0, 70.0, 50.0, 0.0], "scaling": 3.0}
    second = {"rates": [85.0, 80.0, 50.0, 90.0], "levels": [80.0, 60.0, 70.0, 10.0], "scaling": 5.0}
    operators = [{**first, "output": 90.0, "sensitivity": 2.0}, {**second, "output": 70.0, "sensitivity": 5.0}]
    driven = [
        {"rates": [95.0, 90.0, 85.0, 97.0], "levels": [99.0, 60.0, 80.0, 0.0], "scaling": 7.0},
        {"rates": [92.0, 88.0, 96.0, 90.0], "levels": [90.0, 30.0, 75.0, 20.0], "scaling": 4.5},
    ]
    driven_operators = [
        {**driven[0], "output": 99.0, "sensitivity": 3.0},
        {**driven[1], "output": 80.0, "sensitivity": 7.0},
    ]
    still_notes: list[Line] = [
        ["on", 1.0, 60.0, 100.0],
        ["on", 10.0, 72.0, 64.0],
        ["off", 25.0, 60.0],
        ["off", 40.0, 72.0],
    ]
    driven_notes: list[Line] = [
        ["on", 0.0, 64.0, 110.0],
        ["on", 4.0, 52.0, 70.0],
        ["off", 8.0, 64.0],
        ["off", 12.0, 52.0],
    ]
    return [
        LevelScenario(0, 1, 0, [80.0, 70.0, 90.0, 60.0], [99.0, 20.0, 70.0, 50.0], 24.0, operators, 60, still_notes),
        LevelScenario(0, 0, 1, [80.0, 70.0, 90.0, 60.0], [50.0] * 4, 30.0, operators, 60, still_notes),
        LevelScenario(
            1, 0, 0, [90.0, 80.0, 99.0, 85.0], [99.0, 30.0, 70.0, 50.0], 24.0, driven_operators, 15, driven_notes
        ),
        LevelScenario(
            1, 0, 1, [1e7, 95.0, 1e7, 90.0], [0.0, 99.0, 40.0, 50.0], 24.0, driven_operators, 15, driven_notes
        ),
    ]


def level_scenarios(randoms: Iterator[int]) -> Iterator[Line]:
    """Each level scenario's lines: its head, its events, and its checks at each rate, run once for the instants at
    which its envelopes' segments end, to which the first sample after each end is added, and run again."""
    drawn_ones = [level_drawn(randoms, driven) for driven in (0, 0, 1, 1)]
    for scenario in [*level_designed(), *drawn_ones]:
        yield scenario.head()
        yield from scenario.events
        for rate in RATES:
            with mpmath.workdps(40):
                evaluations = level_evaluations(scenario, rate, randoms)
                end = scenario.length * rate // GRID
                if scenario.driven:
                    records, ends = level_run(scenario, rate, lambda _: True)
                else:
                    _, ends = level_run(scenario, rate, lambda n, chosen=evaluations | {end}: n in chosen)
                evaluations |= {int(mpmath.floor(instant)) + 1 for _, _, instant, _ in ends if instant < end}
                if not scenario.driven:
                    records, _ = level_run(scenario, rate, lambda n, chosen=evaluations: n in chosen)
            yield ["rate", float(rate)]
            yield from (level_line(record, ends) for record in records if record[0] in evaluations)


def scenarios(randoms: Iterator[int]) -> Iterator[Line]:
    """Each scenario's lines: its head, its events, and its checks at each rate, run once for
    the instants at which its pitch envelopes' segments end, to which the first sample after
    each end is added, and run again."""
    for scenario in [*designed(), *(drawn(randoms) for _ in range(RANDOM))]:
        yield scenario.head()
        yield from scenario.events
        for rate in RATES:
            evaluations = evaluations_of(scenario, rate, randoms)
            end = scenario.length * rate // GRID
            _, ends = run(scenario, rate, evaluations | {end})
            evaluations |= {int(mpmath.floor(instant)) + 1 for instant in ends if instant < end}
            lines, _ = run(scenario, rate, evaluations)
            yield from lines


def main() -> None:
    """Writes the file."""
    global LOG2_A4, LOWEST, HIGHEST  # noqa: PLW0603
    mpmath.mp.prec = 400
    LOG2_A4 = mpmath.log(440, 2)
    LOWEST, HIGHEST = mpmath.mpf(MEASURED_LOWEST), mpmath.mpf(MEASURED_HIGHEST)
    randoms = splitmix64(SEED)
    out = [HEADER.rstrip("\n")]
    for name, *numbers in itertools.chain(scenarios(randoms), level_scenarios(randoms)):
        out.append(" ".join([str(name), *(f"{to_bits(float(x)):016x}" for x in numbers)]))
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

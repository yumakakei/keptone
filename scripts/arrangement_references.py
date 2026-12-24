#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of what performances give the parts, and of what the parts give back.

    python3 scripts/arrangement_references.py

This is DESIGN §11.7 written a second time, for keptone-model's arrangement to be held against: the layouts of the
formats by tables of bits, the reading of a performance and of a system set-up as the first table says, what the parts
give back, and the change of one parameter. The performances, the set-ups and what is edited in the parts are draws of
SplitMix64 from a fixed seed, so that the file is the same every time, on the scales, beyond them, and at the places
where the readings turn. It writes crates/keptone-model/tests/data/arrangement.txt, whose lines its head describes.
"""

import copy
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates/keptone-model/tests/data/arrangement.txt"

HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/arrangement_references.py: what performances give the parts, and what the parts
# give back, a line each, its fields between bars.
#
# initial | <form> | <data>: the initial performance or system set-up of an instrument.
#
# tx7 | <form> | <bits>: the bits any of which a performance of the TX7's may have, every other one
# making it one of the DX1's.
#
# given | <arrangement> | <part> ...: what the arrangement gives each part.
#
# back | <arrangement> | <how> | <edits> | <writes> | <the set-up's writes> | <place> | <lost>: the
# parts, as the arrangement gives them but for the edits, give back its data with these bytes
# otherwise, numbers rounded and those beyond their scales written as <how> says, and what the parts
# have that these data do not say.
#
# change | <arrangement> | <edits> | <what> | <writes> | <the set-up's writes> | <place> | <parts>:
# the same with a change in what the parts give back, and what the parts have otherwise after it.
#
# system | <arrangement> | <how> | <system> | <the set-up's writes> | <lost>: what Keptone's own
# system set-up gives back into the instrument's, and what it has that this does not say.
#
# tuned | <arrangement> | <system> | <what> | <the set-up's writes> | <system>: a change of the
# instrument's set-up in what Keptone's own gives back, and this after it.
#
# An arrangement is its form, its data in hexadecimal digits, its system set-up's form with the
# bytes that are not 0, its place in the memory of performances, the number of parts, and the scale
# of the sensitivities. A part is its switch, channel (* for every one), lowest and highest key,
# key filter, note shift, note limit (0 for none), alternate switch and voice, and its fourteen
# function data where the performance gives them. An edit is a part's number and what it has
# otherwise. A change is of a parameter of the performance, p, of a byte of the DX7II's or the
# TX802's set-up, s, or a whole set-up, @; one that the form has no room for changes nothing, none.
# Writes are bytes and what they are then, of a set-up that was not there against the initial one. A
# system is its master tune in cents, whether program changes select anything, whether they select
# performances, the channel of those that do (* for every one), and the blocks that receive and that
# are sent. A dash stands for none.
"""

MASK = (1 << 64) - 1

# The numbers of a performance's parameters, those of its bytes in the dump of one, by what a part has of them.
SIDE_FUNCTION = [2, 3, 4, 7, 6, 5, 9, 10, 11, 12, 15, 16, 13, 14]
SENSITIVITIES = {9, 11, 13, 15}
FUNCTION_NUMBERS = list(range(64, 78))
WHOLE_FUNCTIONS = {64: 1, 67: 1, 68: 1, 71: 7, 73: 7, 75: 7, 77: 7}
# What the TX7's manual leaves unnamed of a side in the dump of one, but the voice's number.
UNNAMED = [1, 8, *range(17, 26), 27, 28, 29]

# Where the packed dump of the DX1's has each of a side's parameters: byte, lowest bit, the field's own lowest bit and
# width.
DX1_SIDE = {
    0: [(0, 0, 0, 6), (14, 6, 6, 1)],
    1: [(3, 3, 0, 4)],
    2: [(0, 6, 0, 1)],
    3: [(1, 0, 0, 4)],
    4: [(1, 4, 0, 3), (15, 6, 3, 1)],
    5: [(2, 0, 0, 7)],
    6: [(3, 0, 0, 1)],
    7: [(3, 1, 0, 1)],
    8: [(3, 2, 0, 1)],
    9: [(4, 0, 0, 4)],
    10: [(4, 4, 0, 3)],
    11: [(5, 0, 0, 4)],
    12: [(5, 4, 0, 3)],
    13: [(6, 0, 0, 4)],
    14: [(6, 4, 0, 3)],
    15: [(7, 0, 0, 4)],
    16: [(7, 4, 0, 3)],
    26: [(14, 0, 0, 3)],
    27: [(14, 3, 0, 1)],
    28: [(14, 4, 0, 1)],
    29: [(15, 0, 0, 6)],
}
DX1_WHOLE = {60: [(32, 0, 0, 2)], 61: [(32, 2, 0, 1)], 62: [(32, 3, 0, 4)], 63: [(33, 0, 0, 7)]}
# Where the packed performance of the TX802 has the first tone generator's parameters.
TX802_KINDS = [
    (0, 5, 0, 3),
    (0, 0, 0, 5),
    (8, 0, 0, 8),
    (32, 3, 0, 4),
    (24, 0, 0, 7),
    (32, 0, 0, 2),
    (40, 0, 0, 7),
    (48, 0, 0, 7),
    (56, 0, 0, 6),
    (56, 6, 0, 1),
    (32, 2, 0, 1),
    (16, 0, 0, 8),
]


def layouts() -> dict[str, dict[int, list[tuple[int, int, int, int]]]]:
    """Where each form has each parameter: a list of byte, lowest bit there, the field's own lowest bit, and width."""
    packed = {60 + n: places for n, places in enumerate(DX1_WHOLE.values())}
    for side in (0, 1):
        for number, places in DX1_SIDE.items():
            packed[30 * side + number] = [(16 * side + byte, *rest) for byte, *rest in places]
    packed |= {64 + n: [(34 + n, 0, 0, 7)] for n in range(30)}
    kinds = {8 * kind + n: [(byte + n, *rest)] for kind, (byte, *rest) in enumerate(TX802_KINDS) for n in range(8)}
    kinds |= {96 + n: [(64 + n, 0, 0, 8)] for n in range(20)}
    return {
        "Dx1": {n: [(n, 0, 0, 7)] for n in range(94)},
        "Dx1Packed": packed,
        "Dx7ii": {n: [(n, 0, 0, 7)] for n in range(51)},
        "Tx802": {n: [(n, 0, 0, 8)] for n in range(116)},
        "Tx802Packed": kinds,
    }


LAYOUTS = layouts()
LENGTHS = {"Dx1": 94, "Dx1Packed": 64, "Dx7ii": 51, "Tx802": 116, "Tx802Packed": 84}
INSTRUMENTS = {"Dx1": "DX1", "Dx1Packed": "DX1", "Dx7ii": "DX7II", "Tx802": "TX802", "Tx802Packed": "TX802"}
SETUP_LENGTHS = {"Dx7ii": 102, "Dx7s": 85, "Tx802": 263}


class SplitMix64:
    """SplitMix64, the generator of the draws."""

    def __init__(self, seed: int) -> None:
        """A generator from its seed."""
        self.state = seed & MASK

    def next(self) -> int:
        """The next output, 64 bits."""
        self.state = (self.state + 0x9E3779B97F4A7C15) & MASK
        z = self.state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
        return z ^ (z >> 31)

    def below(self, bound: int) -> int:
        """A draw from 0 to bound - 1."""
        return self.next() % bound

    def of[T](self, choices: list[T]) -> T:
        """One of the choices."""
        return choices[self.below(len(choices))]


@dataclass
class Part:
    """What a part has of its own that a performance may give it."""

    on: bool = True
    channel: int | None = None
    low: int = 0
    high: int = 127
    filter: int = 0
    shift: float = 0.0
    limit: int = 0
    alternate: bool = False
    voice: int | None = None
    function: list[float] | None = None

    def text(self) -> str:
        """The part as a line has it."""
        channel = "*" if self.channel is None else str(self.channel)
        values = [int(self.on), channel, self.low, self.high, self.filter, repr(self.shift), self.limit]
        values += [int(self.alternate), self.voice]
        values += [repr(value) for value in self.function or []]
        return ",".join(str(value) for value in values)


@dataclass
class Arrangement:
    """A performance as its bytes came, with its place in the memory and its instrument's system set-up."""

    form: str
    data: list[int]
    setup: tuple[str, list[int]] | None = None
    place: int | None = None
    firmware: bool = False

    def get(self, number: int) -> int:
        """The step of a parameter, as it came; none that the form has no place for is asked for."""
        places = LAYOUTS[self.form][number]
        return sum((self.data[byte] >> bit & ((1 << width) - 1)) << low for byte, bit, low, width in places)

    def field(self, number: int) -> int:
        """The largest step that the form has room for."""
        return (1 << sum(width for *_, width in LAYOUTS[self.form].get(number, []))) - 1

    def put(self, number: int, step: int) -> bool:
        """Writes a step, if the form has room for it."""
        places = LAYOUTS[self.form].get(number)
        if places is None or step > self.field(number):
            return False
        for byte, bit, low, width in places:
            mask = (1 << width) - 1
            self.data[byte] = self.data[byte] & ~(mask << bit) | (step >> low & mask) << bit
        return True

    def put_number(self, number: int, value: float, largest: int, how: str) -> None:
        """Writes a number as the writers do, by the rounding and what lies beyond the scale."""
        rounding, beyond = how.split("-")
        most = self.field(number) if beyond == "keep" else largest
        value = min(max(value, 0.0), 255.0)
        self.put(number, min(round(value) if rounding == "nearest" else int(value), most))

    def setup_byte(self, byte: int) -> int:
        """A byte of the DX7II's set-up by its place there, or of the TX802's; 0 for one that the DX7s's leaves out."""
        form, data = self.setup
        if form == "Dx7s":
            return data[byte] if byte < 20 else data[byte - 17] if byte >= 37 else 0
        return data[byte]

    def put_setup(self, byte: int, step: int) -> None:
        """Writes a byte of the set-up, of the initial one where there is none."""
        if self.setup is None:
            form = {"DX7II": "Dx7ii", "TX802": "Tx802"}[INSTRUMENTS[self.form]]
            self.setup = (form, initial_setup(form))
        form, data = self.setup
        if form != "Dx7s" or byte < 20:
            data[byte] = step
        elif byte >= 37:
            data[byte - 17] = step


def initial(form: str) -> list[int]:
    """The initial performance of an instrument, as its manual has it."""
    if INSTRUMENTS[form] == "DX1":
        # DX1-MANUAL p. 44: poly, a bend of 5 and no step, no portamento, its pedal on, the modulation wheel in full on
        # the pitch, no single keys but their rates, the full level, the sustain pedal on and no shift.
        side = [0, 0, 0, 5, 0, 0, 0, 0, 1, 15, 1, 0, 0, 0, 0, 0, 0, *[0] * 7, 99, 99, 7, 0, 1, 24]
        steps = [*side, 32, *side[1:], 0, 0, 0, 39, *b" " * 30]
    elif form == "Dx7ii":
        # DX7II-MANUAL p. Add-10.
        steps = [1, 0, 0, 0, 0, 0, 0, 60, 0, 3, 1, 3, 0, 24, 24, 50, 99, 0, 0, 0, 1, 0, 0]
        steps += [99] * 4 + [50] * 4 + list(b"INIT PERF".ljust(20))
    else:
        # TX802-MANUAL p. 13.
        kinds = [0, 0, 0, 7, 90, 3, 0, 127, 24, 0, 0, 0]
        steps = [step for step in kinds for _ in range(8)] + [32] * 20
    data = Arrangement(form, [0] * LENGTHS[form])
    for number, step in enumerate(steps):
        data.put(number, step)
    if form == "Dx1Packed":
        # The bytes that the packed dump has in the place of the single keys, by the DX5's factory performances.
        for side in (0, 16):
            data.data[side + 12 : side + 14] = [99, 99]
    return data.data


def initial_setup(form: str) -> list[int]:
    """The initial system set-up: the DX7II's of DX7II-MANUAL p. Add-13; and for the TX802, whose no document gives,
    every message received on the performance's channels, the tables at what they name themselves, and 64 for the tune.
    """
    if form == "Tx802":
        data = [0] * 263
        for switch in (3, 4, 5, 12):
            data[switch] = 1
        data[11] = 64
        for controller in (1, 2, 4, 5, 7, 64, 65):
            data[13 + controller] = controller
        data[135:] = range(128)
        return data
    data = [0, 1, 0, 0, 1, 12, 13, 14, 15, 0, 1, 0, 0, 0, 0, 1, 0, 2, 3, 3]
    return data + ([0] * 17 if form == "Dx7ii" else []) + [64, *range(64)]


def is_the_tx7s(kept: Arrangement) -> bool:
    """Whether everything that the TX7's manual leaves unnamed but the voices' numbers is 0."""
    if INSTRUMENTS[kept.form] != "DX1":
        return False
    packed = kept.form == "Dx1Packed"
    numbers = [30 * side + number for side in (0, 1) for number in UNNAMED if not packed or number in DX1_SIDE]
    # The packed dump's manual names the key assign mode.
    unnamed = [kept.get(number) for number in [*numbers, 62, 63, *([] if packed else [60])]]
    if packed:
        unnamed += [kept.data[side + byte] for side in (0, 16) for byte in range(8, 14)]
        unnamed += [kept.data[side + 14] >> 5 & 1 for side in (0, 16)]
    return not any(unnamed)


def sides_of(kept: Arrangement, count: int) -> list[int]:
    """The sides that the parts of a DX1's performance are."""
    single = kept.get(60) == 0
    return [kept.get(61) if single and kept.get(61) < 2 else int(single and kept.get(61) > 0)] if count == 1 else [0, 1]


def firsts(kept: Arrangement) -> list[int]:
    """The first tone generators of the TX802's instruments."""
    return [n for n in range(8) if min(kept.get(n), 7) == n]


def filter_of(kept: Arrangement) -> int:
    """The key filter of the system set-up."""
    if kept.setup is None:
        return 0
    return min(kept.setup_byte(9 if INSTRUMENTS[kept.form] == "DX7II" else 6), 2)


def function_of(kept: Arrangement, side: int) -> list[float]:
    """The function data of a side, its sensitivities as ranges."""
    values = []
    for function, number in zip(FUNCTION_NUMBERS, SIDE_FUNCTION, strict=True):
        step = kept.get(30 * side + number)
        if number in SENSITIVITIES:
            values.append(float(53 * step // 8) if kept.firmware else 99 * step / 15)
        else:
            values.append(float(min(step, WHOLE_FUNCTIONS.get(function, step))))
    return values


def given_dx1(kept: Arrangement, count: int) -> list[Part]:
    """What the sides of a DX1's performance give."""
    tx7 = is_the_tx7s(kept)
    mode = min(kept.get(60), 2)
    split = min(kept.get(63), 99) + 21
    parts = []
    for side in sides_of(kept, count):
        source = min(kept.get(30 * side + 1), 16)
        low, high = (0, 127) if mode < 2 else (split, 127) if side else (0, split - 1)
        parts.append(
            Part(
                on=mode > 0 or side == min(kept.get(61), 1),
                channel=source - 1 if source else None,
                low=low,
                high=high,
                shift=0.0 if tx7 else kept.get(30 * side + 29) - 24.0,
                voice=kept.place if tx7 and kept.place is not None else kept.get(30 * side),
                function=function_of(kept, side),
            )
        )
    return parts


def given_dx7ii(kept: Arrangement) -> list[Part]:
    """What the voices of a DX7II's performance give."""
    omni, *channels = (
        (True, 0, 0) if kept.setup is None else (kept.setup_byte(4) > 0, kept.setup_byte(2), kept.setup_byte(3))
    )
    mode, point = min(kept.get(0), 2), kept.get(7)
    channels = [min(channel, 16) for channel in channels]
    if mode < 2:
        channels[1] = channels[0]
    keys = [(0, 127), (0, 127)]
    if mode == 2 and (omni or channels[0] == channels[1]):
        keys = [(0, point), (point + 1, 127) if point < 127 else (127, 0)]
    return [
        Part(
            on=(side == 0 or mode > 0) and (omni or channels[side] < 16),
            channel=None if omni else channels[side] % 16,
            low=keys[side][0],
            high=keys[side][1],
            filter=filter_of(kept),
            shift=kept.get(13 + side) - 24.0,
            voice=kept.get(1 + side),
        )
        for side in (0, 1)
    ]


def given_tx802(kept: Arrangement) -> list[Part]:
    """What the instruments of a TX802's performance give."""
    return [
        Part(
            channel=kept.get(8 + n) if kept.get(8 + n) < 16 else None,
            low=min(kept.get(48 + n), 127),
            high=min(kept.get(56 + n), 127),
            filter=filter_of(kept),
            shift=kept.get(64 + n) - 24.0,
            limit=2 * sum(min(kept.get(other), 7) == n for other in range(8)),
            alternate=kept.get(80 + n) > 0,
            voice=kept.get(16 + n),
        )
        for n in firsts(kept)
    ]


def given(kept: Arrangement, count: int) -> list[Part]:
    """What an arrangement gives as many parts as there are."""
    match INSTRUMENTS[kept.form]:
        case "DX1":
            return given_dx1(kept, count)[:count]
        case "DX7II":
            return given_dx7ii(kept)[:count]
        case _:
            return given_tx802(kept)[:count]


def on_both(parts: list[Part]) -> tuple[bool, bool]:
    """Whether the first part is on, and the second."""
    return parts[0].on, parts[1].on


def heard(parts: list[Part], names: str) -> list[tuple[object, ...] | None]:
    """What the first two parts are heard by, nothing where they are off."""
    return [tuple(getattr(part, name) for name in names.split()) if part.on else None for part in parts[:2]]


def write_dx1(kept: Arrangement, parts: list[Part], how: str) -> None:
    """Writes the sides of a DX1's performance, and its mode."""
    was = given(kept, len(parts))
    if (
        is_the_tx7s(kept)
        and kept.place is not None
        and any(p.voice != w.voice for p, w in zip(parts, was, strict=False))
    ):
        number_the_voices(kept)
    for side, part, before in zip(sides_of(kept, len(parts)), parts, was, strict=False):
        base = 30 * side
        if part.channel != before.channel and (part.channel is None or part.channel < 16):
            kept.put(base + 1, 0 if part.channel is None else part.channel + 1)
        if part.shift != before.shift:
            kept.put_number(base + 29, part.shift + 24.0, 48, how)
        if part.voice != before.voice:
            kept.put(base, part.voice)
        for function, number, value, old in zip(
            FUNCTION_NUMBERS, SIDE_FUNCTION, part.function, before.function, strict=True
        ):
            if value != old:
                largest = (
                    15
                    if number in SENSITIVITIES
                    else {65: 12, 66: 12, 69: 99}.get(function, WHOLE_FUNCTIONS.get(function))
                )
                kept.put_number(base + number, 15.0 * value / 99.0 if number in SENSITIVITIES else value, largest, how)
    if len(parts) == 1 or heard(parts, "low high") == heard(was, "low high"):
        return
    first, second = parts[:2]
    match on_both(parts):
        case (True, True):
            if first.high < second.low:
                kept.put(63, min(max(second.low, 21), 120) - 21)
            kept.put(60, 2 if first.high < second.low else 1)
        case (True, False) | (False, True):
            kept.put(61, int(second.on))
            kept.put(60, 0)


def number_the_voices(kept: Arrangement) -> None:
    """Has a performance of the TX7's name the voice of its place by the numbers of both sides."""
    for side in (0, 30):
        kept.put(side, kept.place)
    kept.place = None


def write_dx7ii(kept: Arrangement, parts: list[Part], how: str) -> None:
    """Writes the voices of a DX7II's performance, its mode, and the channels of its set-up."""
    was = given(kept, len(parts))
    for side, (part, before) in enumerate(zip(parts, was, strict=False)):
        if part.shift != before.shift:
            kept.put_number(13 + side, part.shift + 24.0, 48, how)
        if part.voice != before.voice:
            kept.put(1 + side, part.voice)
    if len(parts) > 1 and heard(parts, "channel low high") != heard(was, "channel low high"):
        first, second = parts[:2]
        apart = None not in {first.channel, second.channel} and first.channel != second.channel
        beside = first.high < second.low or second.low > second.high
        if on_both(parts) == (True, True):
            if beside and not apart:
                kept.put(7, first.high)
            kept.put(0, 2 if apart or beside else 1)
        elif first.on and (min(kept.get(0), 2) < 2 or was[1].on):
            kept.put(0, 0)
    # The channels, by what the mode has them now.
    was = given(kept, len(parts))
    on = [part for part in parts[:2] if part.on]
    if len({part.channel is None for part in on}) == 2:
        return
    for side, (part, before) in enumerate(zip(parts, was, strict=False)):
        own = side == 0 or min(kept.get(0), 2) == 2
        if part.on and own and (not before.on or part.channel != before.channel):
            if part.channel is None:
                kept.put_setup(4, 1)
            elif part.channel < 16:
                kept.put_setup(4, 0)
                kept.put_setup(2 + side, part.channel)


def write_tx802(kept: Arrangement, parts: list[Part], how: str) -> None:
    """Writes the instruments of a TX802's performance."""
    was = given(kept, len(parts))
    for n, part, before in zip(firsts(kept), parts, was, strict=False):
        if part.channel != before.channel and (part.channel is None or part.channel < 16):
            kept.put(8 + n, 16 if part.channel is None else part.channel)
        if part.shift != before.shift:
            kept.put_number(64 + n, part.shift + 24.0, 48, how)
        for number, value, old in (
            (16, part.voice, before.voice),
            (48, part.low, before.low),
            (56, part.high, before.high),
            (80, int(part.alternate), int(before.alternate)),
        ):
            if value != old:
                kept.put(number + n, value)


def write(kept: Arrangement, parts: list[Part], how: str) -> None:
    """Writes into an arrangement what the parts have otherwise than it gives it."""
    was = given(kept, len(parts))
    {"DX1": write_dx1, "DX7II": write_dx7ii, "TX802": write_tx802}[INSTRUMENTS[kept.form]](kept, parts, how)
    filters = {part.filter for part, _ in zip(parts, was, strict=False) if part.on}
    if len(filters) == 1 and filters != {filter_of(kept)} and INSTRUMENTS[kept.form] != "DX1":
        kept.put_setup(9 if INSTRUMENTS[kept.form] == "DX7II" else 6, filters.pop())


def as_a_dx1s(kept: Arrangement) -> Arrangement:
    """A TX7's performance as a DX1's that gives the same: without shifts, and its voices by their numbers."""
    kept = copy.deepcopy(kept)
    if kept.place is not None:
        number_the_voices(kept)
    kept.put(29, 24)
    kept.put(59, 24)
    return kept


def back(kept: Arrangement, parts: list[Part], how: str) -> Arrangement:
    """What the parts give back."""
    written = copy.deepcopy(kept)
    write(written, parts, how)
    if is_the_tx7s(kept) and not is_the_tx7s(written):
        written = as_a_dx1s(kept)
        write(written, parts, how)
    return written


def lost(kept: Arrangement, parts: list[Part]) -> list[str]:
    """What the parts have and the data do not say."""
    what = []
    was = given(kept, len(parts))
    for n, part in enumerate(parts):
        before = was[n] if n < len(was) else None
        if part.on != (before is not None and before.on):
            what.append(f"{n}.on")
        elif part.on:
            pairs = [("channel", "channel"), ("keys", "low high"), ("filter", "filter"), ("shift", "shift")]
            pairs += [("limit", "limit"), ("alternate", "alternate"), ("voice", "voice")]
            for name, values in pairs:
                if any(getattr(part, value) != getattr(before, value) for value in values.split()):
                    what.append(f"{n}.{name}")
            if before.function is not None:
                functions = zip(FUNCTION_NUMBERS, part.function, before.function, strict=True)
                what += [f"{n}.f{number}" for number, value, old in functions if value != old]
    return what


def difference(before: Part | None, after: Part | None) -> list[str]:
    """What a part takes of what one reading gives otherwise than another, by the names of the edits."""
    if after is None:
        return [] if before is None else ["on=0"]
    before = before or Part(
        on=None, channel=-1, low=None, high=None, filter=None, shift=None, limit=None, alternate=None
    )
    changes = [
        f"{name}={'*' if value is None else repr(value) if name == 'shift' else int(value)}"
        for name in ("on", "channel", "low", "high", "filter", "shift", "limit", "alternate", "voice")
        for value in [getattr(after, name)]
        if value != getattr(before, name)
    ]
    if after.function is not None:
        old = before.function or [None] * 14
        functions = zip(FUNCTION_NUMBERS, after.function, old, strict=True)
        changes += [f"f{number}={value!r}" for number, value, was in functions if value != was]
    return changes


@dataclass
class Change:
    """A change of the data: a parameter of the performance (p), a byte of the set-up (s), or a whole set-up (@)."""

    kind: str
    number: int = 0
    step: int = 0
    setup: tuple[str, list[int]] | None = None

    def apply(self, kept: Arrangement) -> bool:
        """Changes the data, if they have room for it."""
        if self.kind == "p":
            return kept.put(self.number, self.step)
        if self.kind == "s":
            kept.put_setup(self.number, self.step)
        else:
            kept.setup = copy.deepcopy(self.setup)
        return True

    def text(self) -> str:
        """The change as a line has it."""
        return f"@{setup_text(self.setup)}" if self.kind == "@" else f"{self.kind}{self.number}={self.step}"


def changed(kept: Arrangement, parts: list[Part], what: Change) -> tuple[Arrangement | None, list[str]]:
    """The data after a change in what the parts give back, and what the parts have otherwise by it."""
    before = back(kept, parts, "nearest-keep")
    after = copy.deepcopy(before)
    if not what.apply(after):
        return None, []
    if is_the_tx7s(before) and not is_the_tx7s(after):
        before = as_a_dx1s(before)
        after = copy.deepcopy(before)
        what.apply(after)
    old, new = given(before, len(parts)), given(after, len(parts))
    changes = []
    for n in range(len(parts)):
        was, now = (each[n] if n < len(each) else None for each in (old, new))
        # The key filter of a system set-up is every part's.
        part = [each for each in difference(was, now) if was is None or not each.startswith("filter")]
        if filter_of(after) != filter_of(before):
            part = [each for each in part if not each.startswith("filter")] + [f"filter={filter_of(after)}"]
        changes += [f"{n}.{each}" for each in part]
    return after, changes


@dataclass
class System:
    """Keptone's own system set-up."""

    tune: float = 0.0
    on: int = 1
    performances: int = 0
    channel: int | None = None
    receive: int = 0
    transmit: int = 0

    def text(self) -> str:
        """As a line has it."""
        channel = "*" if self.channel is None else str(self.channel)
        return f"{self.tune!r},{self.on},{self.performances},{channel},{self.receive},{self.transmit}"

    def selects(self) -> int:
        """The channel that selects performances, as the TX802 numbers it, of the first group."""
        return 0 if not self.performances else 17 if self.channel is None else self.channel % 16 + 1

    def take(self, name: str, value: float) -> None:
        """Takes what a set-up says of a name."""
        if name != "selects":
            setattr(self, name, value)
            return
        self.performances = int(value > 0)
        if value > 0:
            self.channel = None if value == ALL else int(value) - 1


# The step of the TX802's for every channel; and the bytes of Keptone's own in the two set-ups.
ALL = 17
OWN = {
    "DX7II": {"tune": 37, "receive": 13, "transmit": 12},
    "TX802": {"tune": 11, "receive": 2, "on": 3, "selects": 0},
}


def own_of(kept: Arrangement) -> dict[str, float]:
    """What the instrument's set-up, or the initial one, says of Keptone's own."""
    if kept.setup is None:
        kept = copy.deepcopy(kept)
        kept.put_setup(9, kept_initial(kept)[9])
    said = {name: kept.setup_byte(byte) for name, byte in OWN[INSTRUMENTS[kept.form]].items()}
    said["tune"] = (said["tune"] - 64) * 75 / 64
    tops = {"receive": 1, "transmit": 1, "on": 1, "selects": ALL}
    return said | {name: min(said[name], top) for name, top in tops.items() if name in said}


def kept_initial(kept: Arrangement) -> list[int]:
    """The data of the initial set-up that goes with a performance."""
    return initial_setup({"DX7II": "Dx7ii", "TX802": "Tx802"}[INSTRUMENTS[kept.form]])


def write_system(kept: Arrangement, system: System, how: str) -> None:
    """Writes what Keptone's own set-up has otherwise into the instrument's."""
    said, bytes_of = own_of(kept), OWN[INSTRUMENTS[kept.form]]
    for name, byte in bytes_of.items():
        has = system.selects() if name == "selects" else getattr(system, name)
        if has == said[name]:
            continue
        if name == "tune":
            value = min(max(has * 64 / 75 + 64, 0.0), 127.0)
            has = round(value) if how.startswith("nearest") else int(value)
        kept.put_setup(byte, has if name in ("tune", "selects") else int(has > 0))


def lost_of(kept: Arrangement, system: System) -> list[str]:
    """What Keptone's own set-up has and the instrument's does not say."""
    said = own_of(kept)
    names = [name for name in ("tune", "receive", "transmit") if name in said and said[name] != getattr(system, name)]
    another = system.performances and system.channel is not None and system.channel > 15
    return [*names, *(["selects"] if "selects" in said and another else [])]


def drawn_system(random: SplitMix64) -> System:
    """A system set-up of Keptone's, of what the instruments' hold and of what they do not."""
    return System(
        tune=random.of([0.0, 0.0, 75 / 64 * (random.below(128) - 64), random.below(2000) / 8 - 125, -500.0, 1000.25]),
        on=random.below(2),
        performances=random.below(2),
        channel=random.of([None, random.below(16), random.below(256)]),
        receive=random.of([0, 0, 1, 2, 70]),
        transmit=random.of([0, 0, 1, 3]),
    )


def drawn_own(form: str, random: SplitMix64) -> list[int]:
    """A set-up of a form whose bytes of Keptone's own are any, on their scales more often."""
    data = [0] * SETUP_LENGTHS[form]
    for name, byte in OWN["TX802" if form == "Tx802" else "DX7II"].items():
        tops = {"tune": 127, "selects": ALL, "on": ALL}
        place = byte - 17 if form == "Dx7s" and byte > 20 else byte
        data[place] = random.below((tops.get(name, 1) if random.below(5) else 127) + 1)
    return data


def of_the_system(random: SplitMix64) -> list[str]:
    """The lines of Keptone's own set-up."""
    out = []
    for performance, form in (
        ("Dx7ii", None),
        ("Dx7ii", "Dx7ii"),
        ("Dx7ii", "Dx7s"),
        ("Tx802", None),
        ("Tx802", "Tx802"),
    ):
        for _ in range(60):
            kept = Arrangement(performance, initial(performance), form and (form, drawn_own(form, random)))
            how, system = random.of(["nearest-keep", "floor-keep"]), drawn_system(random)
            after = copy.deepcopy(kept)
            write_system(after, system, how)
            what = " ".join(lost_of(after, system)) or "-"
            writes = written_text(kept, after).split(" | ")[1]
            out.append(f"system | {text_of(kept, 2)} | {how} | {system.text()} | {writes} | {what}")
        for _ in range(60):
            kept = Arrangement(performance, initial(performance), form and (form, drawn_own(form, random)))
            system = drawn_system(random)
            before = copy.deepcopy(kept)
            write_system(before, system, "nearest-keep")
            after = copy.deepcopy(before)
            if random.below(3):
                byte = random.of([*OWN[INSTRUMENTS[performance]].values()])
                what = Change("s", byte, random.below(128 if byte in (37, 11) else 18 if byte == 0 else 3))
            else:
                whole = random.of(["Dx7ii", "Dx7s"]) if performance == "Dx7ii" else "Tx802"
                what = Change("@", setup=(whole, drawn_own(whole, random)))
            what.apply(after)
            line = f"tuned | {text_of(kept, 2)} | {system.text()} | {what.text()}"
            was, now = own_of(before), own_of(after)
            for name in now:
                if now[name] != was[name]:
                    system.take(name, now[name])
            out.append(f"{line} | {written_text(kept, after).split(' | ')[1]} | {system.text()}")
    return out


def setup_text(setup: tuple[str, list[int]] | None) -> str:
    """A system set-up as a line has it: its form, and the bytes that are not 0."""
    if setup is None:
        return "-"
    form, data = setup
    return f"{form}:" + ",".join(f"{place}={byte}" for place, byte in enumerate(data) if byte)


def writes(before: list[int], after: list[int]) -> str:
    """The bytes that are otherwise, and what they are."""
    return ",".join(f"{n}={now}" for n, (was, now) in enumerate(zip(before, after, strict=True)) if was != now) or "-"


def text_of(kept: Arrangement, count: int) -> str:
    """An arrangement as a line has it, for as many parts."""
    place = "-" if kept.place is None else str(kept.place)
    scale = "firmware" if kept.firmware else "linear"
    return f"{kept.form} {bytes(kept.data).hex()} {setup_text(kept.setup)} {place} {count} {scale}"


def written_text(kept: Arrangement, after: Arrangement) -> str:
    """What the data of an arrangement are otherwise after they have been written into."""
    setup = "-"
    if after.setup is not None:
        form, data = after.setup
        if kept.setup is not None and kept.setup[0] == form:
            setup = writes(kept.setup[1], data)
        elif kept.setup is None and form != "Dx7s":
            against_initial = writes(initial_setup(form), data)
            setup = "initial" if against_initial == "-" else against_initial
        else:
            setup = setup_text(after.setup)
    place = "-" if after.place is None else str(after.place)
    return f"{writes(kept.data, after.data)} | {setup} | {place}"


def drawn_performance(form: str, random: SplitMix64) -> Arrangement:
    """A performance of random steps, on their scales or beyond them, or one of the TX7's; and what goes with it."""
    kept = Arrangement(
        form, [0] * LENGTHS[form], place=random.of([None, 0, 5, 127, 200]), firmware=random.below(4) == 0
    )
    instrument = INSTRUMENTS[form]
    if instrument == "DX1":
        side = [127, 16, 1, 12, 12, 99, 1, 1, 1, 15, 7, 15, 7, 15, 7, 15, 7, *[15] * 7, 99, 99, 7, 1, 1, 48]
        tops = [*side, *side, 2, 1, 15, 99, *[126] * 30]
    elif instrument == "DX7II":
        tops = [2, 127, 127, 74, 11, 3, 7, 127, 1, 3, 3, 3, 7, 48, 48, 100, 99, 105, 109, 15, 3, 99, 2]
        tops += [99] * 8 + [126] * 20
    else:
        tops = [top for top in [7, 16, 255, 14, 99, 3, 127, 127, 48, 1, 1, 254] for _ in range(8)] + [126] * 20
    beyond = random.below(4) == 0
    for number, top in enumerate(tops):
        kept.put(number, random.below((kept.field(number) if beyond else min(top, kept.field(number))) + 1))
    if instrument == "DX1" and random.below(3) == 0:
        for number in [30 * side + number for side in (0, 1) for number in UNNAMED] + [62, 63]:
            kept.put(number, 0)
        if form == "Dx1":
            kept.put(60, 0)
    if instrument == "TX802" and random.below(2):
        # Linked to the first of a group of two or of four, as an instrument of four or of eight notes is.
        group = random.of([2, 4])
        for n in range(8):
            kept.put(n, n - n % group)
    if instrument != "DX1":
        kept.setup = drawn_setup(instrument, random)
    return kept


def drawn_setup(instrument: str, random: SplitMix64) -> tuple[str, list[int]] | None:
    """A system set-up of an instrument, of random steps where they say something of the parts; or none."""
    if random.below(3) == 0:
        return None
    if instrument == "TX802":
        data = [0] * 263
        data[6] = random.below(4)
        return "Tx802", data
    form = random.of(["Dx7ii", "Dx7s"])
    data = [0] * SETUP_LENGTHS[form]
    data[2], data[3] = (random.of([0, 3, 3, 9, 15, 16, 20]) for _ in range(2))
    data[4], data[9] = int(random.below(3) == 0), random.below(4)
    return form, data


def drawn_shift(random: SplitMix64) -> float:
    """A note shift: whole, between two semitones, or beyond the scale."""
    return random.of(
        [random.below(49) - 24.0, (random.below(400) - 200) / 8, random.of([-30.0, 25.0, 60.0, 110.0, 240.0])]
    )


class Edits:
    """Edits of parts, drawn, each said as a line has it."""

    def __init__(self, parts: list[Part], random: SplitMix64) -> None:
        """No edits yet, of these parts."""
        self.parts, self.random, self.said = parts, random, []

    def edit(self, n: int, name: str, value: object) -> None:
        """Edits a value of a part."""
        setattr(self.parts[n], name, value)
        shown = "*" if value is None else repr(value) if isinstance(value, float) else str(int(value))
        self.said.append(f"{n}.{name}={shown}")

    def sides(self) -> None:
        """Has the first two parts take the two sides of a split, or every key; on one channel, or on their own."""
        at = self.random.of([0, 20, 21, 59, 119, 120, 126, 127, self.random.below(128)])
        low = min(at + self.random.of([1, 1, 1, 5]), 127)
        keys = self.random.of([((0, at), (low, 127)), ((0, 127), (0, 127))])
        for side in (0, 1):
            self.edit(side, "on", value=True)
            self.edit(side, "low", keys[side][0])
            self.edit(side, "high", keys[side][1])
        if self.random.below(2):
            channel = self.random.of([None, self.random.below(16)])
            self.edit(0, "channel", channel)
            self.edit(1, "channel", channel)

    def function(self, n: int) -> None:
        """Edits one of a part's function data, where a performance gives them."""
        if self.parts[n].function is None:
            return
        place = self.random.below(14)
        function = FUNCTION_NUMBERS[place]
        whole = WHOLE_FUNCTIONS.get(function)
        tenth = self.random.below(1000) / self.random.of([1.0, 8.0, 10.0])
        value = float(self.random.below(whole + 1)) if whole else tenth
        self.parts[n].function[place] = value
        self.said.append(f"{n}.f{function}={value!r}")

    def one(self) -> None:
        """One edit at random, or those of a split."""
        random, n = self.random, self.random.below(len(self.parts))
        channels = [None, 0, 3, 9, 15, random.below(16), 16 + random.below(240)]
        single = [
            ("on", bool(random.below(2))),
            ("on", bool(random.below(2))),
            ("on", False),
            ("channel", random.of(channels)),
            ("channel", random.of(channels)),
            ("low", random.below(128)),
            ("high", random.below(128)),
            ("shift", drawn_shift(random)),
            ("voice", random.of([random.below(128), random.below(300)])),
            ("limit", random.below(20)),
            ("alternate", bool(random.below(2))),
        ]
        choice = random.below(len(single) + 5)
        if choice < len(single):
            self.edit(n, *single[choice])
        elif choice == len(single):
            value = random.below(3)
            for each in random.of([[n], list(range(len(self.parts)))]):
                self.edit(each, "filter", value)
        elif choice == len(single) + 1 or len(self.parts) == 1:
            self.function(n)
        else:
            self.sides()


def drawn_edits(parts: list[Part], random: SplitMix64) -> list[str]:
    """Edits parts at random, and says how."""
    edits = Edits(parts, random)
    for _ in range(random.of([0, 1, 1, 2, 3, 5])):
        edits.one()
    return edits.said


def drawn_change(kept: Arrangement, random: SplitMix64) -> Change:
    """A change of one parameter, of those that say something of the parts more often, or of a set-up."""
    instrument = INSTRUMENTS[kept.form]
    if instrument != "DX1" and random.below(3) == 0:
        setup = drawn_setup(instrument, random)
        if setup is not None:
            return Change("@", setup=setup)
        if instrument == "TX802":
            return Change("s", 6, random.below(4))
        byte = random.of([2, 3, 4, 9, 11])
        return Change("s", byte, random.below(2) if byte == 4 else random.below(17))
    numbers = {
        "DX1": [0, 1, 5, 9, 10, 20, 26, 29, 30, 31, 34, 39, 59, 60, 60, 61, 61, 62, 63, 63],
        "DX7II": [0, 0, 0, 1, 2, 6, 7, 7, 13, 14, 16],
        "TX802": [kind * 8 + random.below(8) for kind in (0, 1, 2, 3, 6, 7, 8, 10)],
    }
    number = random.of(numbers[instrument])
    tops = {60: 3, 61: 2, 0: 3} if instrument != "TX802" else {}
    top = tops.get(number, 127) if instrument != "DX1" or number >= 60 else 127
    return Change("p", number, random.below(min(top, kept.field(number)) + 1) if kept.field(number) else 1)


def parts_of(kept: Arrangement, count: int) -> list[Part]:
    """The parts that an arrangement gives, and those that it does not, which start off."""
    parts = given(kept, count)
    return parts + [Part(on=False) for _ in range(count - len(parts))]


def back_line(kept: Arrangement, parts: list[Part], edits: list[str], how: str) -> str:
    """The line of what parts give back, which an arrangement gave but for some edits."""
    case = text_of(kept, len(parts))
    after = back(kept, parts, how)
    what = lost(after, parts)
    if not edits and (what or after != kept):
        raise ValueError(f"{case} does not come back: {what}")
    if back(after, parts, how) != after:
        raise ValueError(f"{case} with {edits} is written otherwise a second time")
    fields = [case, how, " ".join(edits) or "-", written_text(kept, after), " ".join(what) or "-"]
    return f"back | {' | '.join(fields)}"


def change_line(kept: Arrangement, parts: list[Part], edits: list[str], what: Change) -> str:
    """The line of a change, where an arrangement gave the parts but for some edits."""
    case = text_of(kept, len(parts))
    after, changes = changed(kept, parts, what)
    result = "none" if after is None else f"{written_text(kept, after)} | {' '.join(changes) or '-'}"
    return f"change | {case} | {' '.join(edits) or '-'} | {what.text()} | {result}"


def bits_of_the_tx7(form: str) -> list[int]:
    """The bits of a form's data that a performance of the TX7's may have, each by itself in data that are 0."""
    bits = [0] * LENGTHS[form]
    for byte in range(LENGTHS[form]):
        for bit in range(7):
            kept = Arrangement(form, [0] * LENGTHS[form])
            kept.data[byte] = 1 << bit
            bits[byte] |= is_the_tx7s(kept) << bit
    return bits


def splits() -> list[str]:
    """Splits of the DX7II's at the ends of the keyboard, and parts of which the second has no key."""
    out = []
    for point in (0, 1, 126, 127):
        kept = Arrangement("Dx7ii", initial("Dx7ii"))
        kept.put(0, 2)
        kept.put(7, point)
        parts = parts_of(kept, 2)
        out.append(f"given | {text_of(kept, 2)} | {' '.join(part.text() for part in parts)}")
        out.append(back_line(kept, parts, [], "nearest-keep"))
    kept = Arrangement("Dx7ii", initial("Dx7ii"))
    for keys in ((127, 0), (60, 59), (60, 60)):
        edits = Edits(parts_of(kept, 2), SplitMix64(0))
        edits.edit(1, "on", value=True)
        edits.edit(1, "low", keys[0])
        edits.edit(1, "high", keys[1])
        out.append(back_line(kept, edits.parts, edits.said, "nearest-keep"))
    return out


def links() -> list[str]:
    """Changes that link a tone generator of the TX802's to the one before it, and that part them again."""
    out = []
    for before, after in ((1, 0), (0, 1)):
        for count in (3, 8):
            kept = Arrangement("Tx802", initial("Tx802"))
            for n in range(8):
                kept.put(n, n)
                kept.put(16 + n, 10 + n)
            kept.put(1, before)
            out.append(change_line(kept, parts_of(kept, count), [], Change("p", 1, after)))
    return out


def lines(random: SplitMix64) -> list[str]:
    """The lines of the file."""
    out = [f"initial | {form} | {bytes(initial(form)).hex()}" for form in LENGTHS]
    out += [f"initial | {form}Setup | {bytes(initial_setup(form)).hex()}" for form in SETUP_LENGTHS]
    out += [f"tx7 | {form} | {bytes(bits_of_the_tx7(form)).hex()}" for form in ("Dx1", "Dx1Packed")]
    out += [*splits(), *links(), *of_the_system(SplitMix64(0x7379_7374_656D_0000))]
    for form in LENGTHS:
        for _ in range(30):
            kept, count = drawn_performance(form, random), random.of([1, 2, 2, 3, 8])
            what = " ".join(part.text() for part in given(kept, count))
            out.append(f"given | {text_of(kept, count)} | {what or '-'}")
        for _ in range(140):
            kept, count = drawn_performance(form, random), random.of([1, 2, 2, 2, 3, 8])
            parts = parts_of(kept, count)
            edits = drawn_edits(parts, random)
            how = random.of(["nearest-keep", "nearest-keep", "floor-keep", "nearest-clamp"])
            out.append(back_line(kept, parts, edits, how))
        for _ in range(100):
            kept, count = drawn_performance(form, random), random.of([1, 2, 2, 2, 3, 8])
            parts = parts_of(kept, count)
            edits = drawn_edits(parts, random) if random.below(2) else []
            out.append(change_line(kept, parts, edits, drawn_change(kept, random)))
    return out


def main() -> None:
    """Write the references."""
    out = lines(SplitMix64(0x6172_7261_6E67_6500))
    OUTPUT.write_text(HEADER + "\n".join(out) + "\n")
    print(f"{OUTPUT.relative_to(ROOT)}: {len(out)} lines")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the seed inputs of the fuzz targets: made up here, and taken from nowhere.

    python3 scripts/fuzz_seeds.py

libFuzzer starts from these inputs (ci/fuzz.sh), so that it need not find by itself the headers, byte counts and
checksums that a parser checks before anything else. fuzz/seeds/syx/ holds DX7 dumps of voices whose steps are random
numbers, each within the range of its parameter, laid out as [DEXED-SYSEX] lays them out (stated again here, apart from
keptone-model and its tests): a single-voice dump, a 32-voice dump, a file of several messages among bytes that are
none, and a dump whose checksum is wrong and some of whose bytes are out of range. No voice of Yamaha's is among them
(docs/DESIGN.md §14). Beside them, the dumps of the performances of the DX1, the DX5 and the TX7, of one and of 64, laid
out as [DX5-FORMAT] and [TX7-MANUAL] lay them out, and the DX7II's dumps of supplements of voices, of one and of 32,
laid out as [DX7II-MANUAL] lays them out, and its universal bulk dumps of a performance, of 32 and of its system set-up,
and the DX7s's of its system set-up [DX7S-MANUAL], and of its micro tunings and its fractional scalings, the edit
buffer's, a memory's and cartridges', all of random steps, with the changes of a key of the one and of a parameter of
the other; and the TX802's performance edit buffer, performances of its memory and its system set-up, with changes of
its performance and its panel [TX802-SYSEX]; and a file of the DX7's other messages and its family's: parameter changes
of voice parameters, of the operators' switches and of every function parameter, the presses of the DX7's panel buttons
that make it send its bank [AJXS-ROM], switches of the DX7II's switch remote, the TX7's and the DX5's changes of a
performance, of the TX7's own settings, of the operator select and of the DX5's modes, the DX7II's changes of a
supplement, a performance and the system set-up, the DX7s's system reset, dump requests [DX7II-MANUAL] [TX7-MANUAL], a
performance under format number 2 and a condition acknowledge, with some out of range and some of no kind read.
fuzz/seeds/json/ holds JSON texts of the subset that the native state is written in: an object of settings and values
nested a few levels, with an integer of 64 bits; strings with every escape, a surrogate pair and characters of several
scripts; arrays and objects nested a few levels; and numbers at the ends of binary64's range. fuzz/seeds/scl/ and
fuzz/seeds/kbm/ hold scales and keyboard mappings of Scala's: equal steps in cents, just intonation in ratios, ratios
whose parts pass 64 bits, the three ends of a line, ISO 8859-1, a linear mapping, keys left unmapped and a mapping's
integers past 64 bits. fuzz/seeds/state/ holds native states, written by native_state.py from docs/STATE-FORMAT.md and
docs/MATH.md §17 alone: the state that Keptone starts in, a state of random values in three parts and a memory of three
voices, a state of one part, one whose patches have operators after the sixth, and patches by themselves (state_seeds).
fuzz/seeds/midi/ holds MIDI's messages, four bytes each, a group's number and the message's three, or eight a packet of
MIDI 2.0's, after four that say how the decoder starts (midi_seeds). fuzz/seeds/plugin/ holds what a host calls of the
CLAP plugin, a byte for each call and what it needs after it (plugin_seeds), fuzz/seeds/vst3/ what one calls of the VST3
plugin (vst3_seeds), and fuzz/seeds/auv2/ what one calls of the Audio Unit (auv2_seeds). fuzz/seeds/editor/ holds what a
user, a window and a host do to an editor (editor_seeds), fuzz/seeds/theme/ and fuzz/seeds/settings/ the files of themes
and of a user's settings (theme_seeds and settings_seeds), and fuzz/seeds/bus/ what a session's bus says (bus_seeds).
The script writes the same bytes every time.
"""

import json
import sys
from collections.abc import Iterator
from pathlib import Path

import native_state
from binary64 import splitmix64
from native_state import Raw

ROOT = Path(__file__).resolve().parent.parent
SEEDS = ROOT / "fuzz" / "seeds"

# The largest step of each of an operator's 21 parameters, in the order of the single-voice dump: R1-R4, L1-L4,
# the break point and depths; the curves; the rate scaling; the sensitivities; the output level; the mode; the
# coarse and fine frequency; the detune.
OPERATOR_LARGEST = (99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 3, 3, 7, 3, 7, 99, 1, 31, 99, 14)

# The largest step of each of the voice's own 19 parameters, 126 to 144: the pitch envelope; the algorithm; the
# feedback; the key sync; the LFO's speed, delay and depths, key sync and wave; the pitch sensitivity; the
# transposition.
VOICE_LARGEST = (99, 99, 99, 99, 99, 99, 99, 99, 31, 7, 1, 99, 99, 99, 99, 1, 5, 7, 48)

# Where each of an operator's parameters lies in its 17 bytes of a packed voice, and at which bit.
OPERATOR_PACKING = (
    *((byte, 0) for byte in range(11)),
    (11, 0),
    (11, 2),
    (12, 0),
    (13, 0),
    (13, 2),
    (14, 0),
    (15, 0),
    (15, 1),
    (16, 0),
    (12, 3),
)

# Where each of the voice's own parameters lies in a packed voice, and at which bit.
VOICE_PACKING = (
    *((byte, 0) for byte in range(102, 111)),
    (111, 0),
    (111, 3),
    *((byte, 0) for byte in range(112, 116)),
    (116, 0),
    (116, 1),
    (116, 4),
    (117, 0),
)


def largest(number: int) -> int:
    """The largest step of the parameter of a single-voice dump's byte of this number; a byte of the name takes
    any seven bits."""
    if number < 126:
        return OPERATOR_LARGEST[number % 21]
    if number < 145:
        return VOICE_LARGEST[number - 126]
    return 0x7F


def random_steps(numbers: Iterator[int]) -> list[int]:
    """The 155 bytes of a single-voice dump of random steps, each within its range."""
    return [next(numbers) % (largest(number) + 1) for number in range(155)]


def pack(steps: list[int]) -> list[int]:
    """The 128 bytes of a packed voice of a single-voice dump's 155."""
    packed = [0] * 128
    for number, step in enumerate(steps):
        if number < 126:
            byte, bit = OPERATOR_PACKING[number % 21]
            byte += 17 * (number // 21)
        elif number < 145:
            byte, bit = VOICE_PACKING[number - 126]
        else:
            byte, bit = number - 145 + 118, 0
        packed[byte] |= step << bit
    return packed


def dump(channel: int, format_number: int, data: list[int]) -> bytes:
    """A dump's message: its header with the channel, the format and the byte count, the data, their checksum
    and its end."""
    count = len(data)
    checksum = -sum(data) & 0x7F
    return bytes([0xF0, 0x43, channel, format_number, count >> 7, count & 0x7F, *data, checksum, 0xF7])


def main() -> int:
    """Write the seeds."""
    numbers = splitmix64(2026_11_17)
    voice = dump(0, 0, random_steps(numbers))
    bank = dump(1, 9, [byte for _ in range(32) for byte in pack(random_steps(numbers))])
    # A voice with a step beyond its range in seven parameters, each of a range of its own, and a wrong checksum.
    steps = random_steps(numbers)
    for number, step in ((0, 100), (11, 4), (17, 2), (20, 15), (134, 32), (142, 6), (144, 127)):
        steps[number] = step
    beyond = bytearray(dump(2, 0, steps))
    beyond[-2] ^= 0x01
    # A bank with unused bits set, a detune at 15 and a wave at 7.
    packed = [pack(random_steps(numbers)) for _ in range(32)]
    packed[0][11] |= 0x70
    packed[5][12] |= 0x78
    packed[31][116] |= 0x0E
    unused = dump(3, 9, [byte for voice_bytes in packed for byte in voice_bytes])
    # A file of several messages among bytes that are none: a voice, a note, a bank, a parameter change, another
    # maker's message, a message that the next one's F0 cuts short, and one that the end of the file does.
    mixed = b"".join(
        (
            b"bytes before\xf7",
            dump(4, 0, random_steps(numbers)),
            bytes([0x90, 0x3C, 0x40]),
            dump(5, 9, [byte for _ in range(32) for byte in pack(random_steps(numbers))]),
            bytes([0xF0, 0x43, 0x10, 0x01, 0x10, 0x05, 0xF7]),
            bytes([0xF0, 0x41, 0x10, 0x42, 0x12, 0xF7]),
            bytes([0xF0, 0x43, 0x00, 0x00, 0x01]),
            dump(6, 0, random_steps(numbers)),
            bytes([0xF0, 0x43, 0x00]),
        )
    )
    others = messages(numbers)
    # One performance, and 64, a number of 64 bits for what each has in the place of its sensitivities to single keys.
    performance = dump(10, 1, random_performance(numbers))
    packed = [pack_performance(random_performance(numbers), next(numbers)) for _ in range(64)]
    performances = dump(11, 2, [byte for performance_bytes in packed for byte in performance_bytes])
    # One supplement, and 32.
    supplement = dump(12, 5, random_supplement(numbers))
    supplements = dump(13, 6, [byte for _ in range(32) for byte in pack_supplement(random_supplement(numbers))])
    # The DX7II's universal bulk dumps: a performance, 32 and the system set-up;
    # and the DX7s's of its system set-up, without the 17 bytes that have no name.
    performance_edit = universal(14, b"LM  8973PE", random_dx7ii_performance(numbers))
    memory = [byte for _ in range(32) for byte in random_dx7ii_performance(numbers)]
    performance_memory = universal(14, b"LM  8973PM", memory)
    system = universal(14, b"LM  8973S ", random_system_setup(numbers))
    dx7s = random_system_setup(numbers)
    system_dx7s = universal(14, b"LM  8973S ", dx7s[:20] + dx7s[37:])
    # Its micro tunings, the edit buffer's, a memory's and a cartridge's of three, and its fractional scalings, the edit
    # buffer's and a cartridge's of two; the changes of a key of the one and of a parameter of the other, each of a
    # step in range and of one beyond it.
    tunings = [random_micro_tuning(numbers) for _ in range(5)]
    scalings = [random_scaling(numbers) for _ in range(3)]
    keys = universal(14, b"LM  MCRYE ", tunings[0]) + universal(14, b"LM  MCRYM\x01", tunings[1])
    keys += universal_groups(14, b"LM  MCRYC ", tunings[2:])
    keys += universal(14, b"LM  FKSYE ", scalings[0]) + universal_groups(14, b"LM  FKSYC ", scalings[1:])
    keys += bytes([0xF0, 0x43, 0x1E, 0x18, 0x7E, 60, 42, 85, 0xF7, 0xF0, 0x43, 0x1E, 0x18, 0x7E, 61, 85, 0, 0xF7])
    keys += bytes([0xF0, 0x43, 0x1E, 0x18, 0x7F, 2, 17, 1, 35, 0xF7, 0xF0, 0x43, 0x1E, 0x18, 0x7F, 5, 40, 2, 0, 0xF7])
    # The TX802's performance edit buffer, three performances of its memory and its system set-up; the changes of a
    # performance's volume and voice, the voice beyond its range, and a switch of its panel [TX802-SYSEX].
    edit = tx802_universal(14, b"LM  8952PE", hex_digits(random_tx802_performance(numbers)))
    packed = [hex_digits(pack_tx802(random_tx802_performance(numbers))) for _ in range(3)]
    tx802 = edit + tx802_universal(14, b"LM  8952PM", *packed)
    tx802 += universal(14, b"LM  8952S ", random_tx802_system(numbers))
    tx802 += bytes([0xF0, 0x43, 0x1E, 0x1A, 34, 80, 0xF7, 0xF0, 0x43, 0x1E, 0x1A, 17, 1, 64, 0xF7])
    tx802 += bytes([0xF0, 0x43, 0x1E, 0x1A, 16, 2, 0, 0xF7, 0xF0, 0x43, 0x1E, 0x1B, 89, 0, 0xF7])
    seeds = {
        "voice.syx": voice,
        "bank.syx": bank,
        "beyond.syx": bytes(beyond),
        "unused.syx": unused,
        "mixed.syx": mixed,
        "messages.syx": others,
        "performance.syx": performance,
        "performances.syx": performances,
        "supplement.syx": supplement,
        "supplements.syx": supplements,
        "dx7ii.syx": performance_edit + performance_memory + system + system_dx7s,
        "keys.syx": keys,
        "tx802.syx": tx802,
    }
    write_seeds(SEEDS / "syx", seeds)
    for target, own_seeds in (
        ("json", json_seeds),
        ("scl", scl_seeds),
        ("kbm", kbm_seeds),
        ("state", state_seeds),
        ("midi", midi_seeds),
        ("bus", bus_seeds),
        ("editor", editor_seeds),
        ("theme", theme_seeds),
        ("settings", settings_seeds),
    ):
        write_seeds(SEEDS / target, own_seeds())
    arranged = [performance, performance_edit, system, edit, tx802_universal(14, b"LM  8952PM", *packed)]
    for target, seeds_of in (("plugin", plugin_seeds), ("vst3", vst3_seeds), ("auv2", auv2_seeds)):
        write_seeds(SEEDS / target, seeds_of(voice, arranged))
    return 0


# The largest step of each byte of a side's thirty in the dump of one performance [DX1-SERVICE] [DX5-FORMAT]: the
# voice's number and the source select at 0 and 1; mono/poly at 2; the pitch bend's range and step at 3 and 4; the
# portamento's time, glissando, mode and pedal at 5 to 8; the sensitivity and the assignment of the modulation wheel,
# the foot controller, the aftertouch and the breath controller at 9 to 16; the seven sensitivities to single keys at 17
# to 23 and their two rates; the attenuation at 26, the program output, the sustain pedal and the key shift. And that of
# each byte of the performance's own from 60 on: the key assign mode, the voice memory select, the dual mode's detune
# and the split point.
SIDE_LARGEST = (0x7F, 16, 1, 12, 12, 99, 1, 1, 1, 15, 7, 15, 7, 15, 7, 15, 7, *(15,) * 7, 99, 99, 7, 1, 1, 48)
PERFORMANCE_LARGEST = (2, 1, 15, 99)

# Where each of a side's fields lies in its sixteen bytes of a packed performance, by its byte in the dump of one: some
# of its bits' byte, the bit there of the lowest of them, that bit's place in the field, and how many they are.
SIDE_PACKING = (
    (0, ((0, 0, 0, 6), (14, 6, 6, 1))),
    (1, ((3, 3, 0, 4),)),
    (2, ((0, 6, 0, 1),)),
    (3, ((1, 0, 0, 4),)),
    (4, ((1, 4, 0, 3), (15, 6, 3, 1))),
    (5, ((2, 0, 0, 7),)),
    (6, ((3, 0, 0, 1),)),
    (7, ((3, 1, 0, 1),)),
    (8, ((3, 2, 0, 1),)),
    (9, ((4, 0, 0, 4),)),
    (10, ((4, 4, 0, 3),)),
    (11, ((5, 0, 0, 4),)),
    (12, ((5, 4, 0, 3),)),
    (13, ((6, 0, 0, 4),)),
    (14, ((6, 4, 0, 3),)),
    (15, ((7, 0, 0, 4),)),
    (16, ((7, 4, 0, 3),)),
    (26, ((14, 0, 0, 3),)),
    (27, ((14, 3, 0, 1),)),
    (28, ((14, 4, 0, 1),)),
    (29, ((15, 0, 0, 6),)),
)


def performance_largest(number: int) -> int:
    """The largest step of the byte of this number of the dump of one performance: the sides', the performance's own,
    and the name's, which take any seven bits."""
    if number < 60:
        return SIDE_LARGEST[number % 30]
    return PERFORMANCE_LARGEST[number - 60] if number < 64 else 0x7F


def random_performance(numbers: Iterator[int]) -> list[int]:
    """The 94 bytes of the dump of one performance of random steps, each within its range."""
    return [next(numbers) % (performance_largest(number) + 1) for number in range(94)]


def pack_performance(steps: list[int], bits: int) -> list[int]:
    """The 64 bytes of a packed performance of the dump of one's 94: side A in bytes 0 to 15, side B in 16 to 31, the
    detune, the voice memory select and the key assign mode in byte 32, the split point in 33 and the name in 34 to 63.
    What a side has in the place of its sensitivities to single keys, bytes 8 to 13 and bit 5 of 14, is taken from these
    bits, side B's in the reverse of side A's order."""
    packed = [0] * 64
    for side in range(2):
        for offset, places in SIDE_PACKING:
            step = steps[30 * side + offset]
            for byte, bit, low, width in places:
                packed[16 * side + byte] |= (step >> low & ((1 << width) - 1)) << bit
        keys = [bits >> 7 * place & 0x7F for place in range(9)][:: 1 - 2 * side]
        packed[16 * side + 8 : 16 * side + 14] = keys[:6]
        packed[16 * side + 14] |= (keys[6] & 1) << 5
    packed[32] = steps[62] << 3 | steps[61] << 2 | steps[60]
    packed[33:] = steps[63:]
    return packed


# The largest step of each of the DX7II supplement's parameters, 0 to 38 and 64 to 73, in the order of the ACED format
# [DX7II-MANUAL]: the operators' scaling modes and amplitude modulation sensitivities, the pitch envelope's range, the
# LFO's key trigger, velocity's switch of the pitch envelope, mono/poly with unison, the pitch bend's range, step and
# mode, the random pitch, the portamento's mode, step and time, the controllers' ranges with two pitch biases of 0 to
# 100, the pitch envelope's rate scaling, the unison's detune and the first foot controller's switch to the slider.
SUPPLEMENT_LARGEST = (
    *(1,) * 6,
    *(7,) * 6,
    3,
    1,
    1,
    3,
    12,
    12,
    3,
    7,
    1,
    12,
    *(99,) * 11,
    100,
    99,
    99,
    99,
    100,
    7,
    *(99,) * 8,
    7,
    1,
)

# Where each of the supplement's parameters lies in a packed supplement, its byte and its lowest bit, in the order of
# the ACED format [DX7II-MANUAL] p. Add-12.
SUPPLEMENT_PLACES = (
    *((0, bit) for bit in range(6)),
    (1, 0),
    (1, 3),
    (2, 0),
    (2, 3),
    (3, 0),
    (3, 3),
    (4, 0),
    (4, 2),
    (4, 3),
    (5, 0),
    (5, 2),
    (6, 0),
    (6, 4),
    (4, 4),
    (7, 0),
    (7, 1),
    *((byte, 0) for byte in range(8, 24)),
    (24, 0),
    *((byte, 0) for byte in range(26, 34)),
    (34, 0),
    (34, 3),
)


# The largest step of each of the DX7II performance's 51 parameters [DX7II-MANUAL] [DX7S-MANUAL]: the play mode, the
# voices' numbers, the micro tuning's table, key and switches, the dual detune, the split point, the forced damp, the
# foot switches, the soft pedal's range, the note shifts, the balance and the volume, the sliders' assignments and
# switches, the pan's mode, range, assignment and envelope, and the name's twenty bytes.
DX7II_PERFORMANCE_LARGEST = (
    2,
    127,
    127,
    74,
    11,
    3,
    7,
    127,
    1,
    3,
    3,
    3,
    7,
    48,
    48,
    100,
    99,
    105,
    109,
    15,
    3,
    99,
    2,
    *(99,) * 8,
    *(0x7F,) * 20,
)

# The smallest and largest step of each of the DX7II system set-up's first 20 bytes; the other 82 take any seven bits.
SYSTEM_RANGES = (
    (0, 15),
    (0, 1),
    (0, 16),
    (0, 16),
    (0, 1),
    (0, 0x7F),
    (0, 0x7F),
    (0, 0x7F),
    (0, 0x7F),
    (0, 2),
    (0, 2),
    (0, 1),
    (0, 1),
    (0, 1),
    (0, 15),
    (0, 1),
    (0, 15),
    (0, 15),
    (0, 15),
    (0, 3),
)


def universal(channel: int, names: bytes, data: list[int]) -> bytes:
    """A universal bulk dump of one group: its byte count, its names and data, and their checksum."""
    counted = [*names, *data]
    count = len(counted)
    checksum = -sum(counted) & 0x7F
    return bytes([0xF0, 0x43, channel, 0x7E, count >> 7, count & 0x7F, *counted, checksum, 0xF7])


def universal_groups(channel: int, names: bytes, groups: list[list[int]]) -> bytes:
    """A universal bulk dump of a group for each of `groups`' data, each as `universal` writes it."""
    message = bytes([0xF0, 0x43, channel, 0x7E])
    for data in groups:
        message += universal(channel, names, data)[4:-1]
    return message + bytes([0xF7])


# The largest step of a key of a micro tuning: 84 · 128 + 42 [DX7II-MANUAL].
MICRO_TUNING_LARGEST = 10794


def random_micro_tuning(numbers: Iterator[int]) -> list[int]:
    """The 256 bytes of a micro tuning of random steps, each no more than 10794: each step's high seven bits, then its
    low seven."""
    steps = [next(numbers) % (MICRO_TUNING_LARGEST + 1) for _ in range(128)]
    return [half for step in steps for half in (step >> 7, step & 0x7F)]


def random_scaling(numbers: Iterator[int]) -> list[int]:
    """The 492 bytes of a fractional scaling of 246 random bytes: each byte's high four bits and then its low four,
    each sent as the byte 0x30 above them [DX7S-MANUAL]."""
    data = [next(numbers) % 256 for _ in range(246)]
    return [0x30 + half for byte in data for half in (byte >> 4, byte & 0x0F)]


# The largest step of each of the twelve parameters of a TX802 performance's tone generator, eight numbers each
# [TX802-SYSEX] Table 3; the name's twenty bytes take any eight bits.
TX802_LARGEST = (7, 16, 255, 14, 99, 3, 127, 127, 48, 1, 1, 254)


def random_tx802_performance(numbers: Iterator[int]) -> list[int]:
    """The 116 steps of a TX802 performance at random, each within its range."""
    largest = [TX802_LARGEST[number // 8] if number < 96 else 0xFF for number in range(116)]
    return [next(numbers) % (step + 1) for step in largest]


def pack_tx802(steps: list[int]) -> list[int]:
    """The 84 bytes of a packed TX802 performance [TX802-SYSEX] Table 5, the detune in bits 6-3 as the TX802's
    dumps hold it."""
    packed = [0] * 84
    for tone in range(8):
        step = [steps[kind * 8 + tone] for kind in range(12)]
        packed[tone] = step[0] << 5 | step[1]
        packed[8 + tone] = step[2]
        packed[16 + tone] = step[11]
        packed[24 + tone] = step[4]
        packed[32 + tone] = step[3] << 3 | step[10] << 2 | step[5]
        packed[40 + tone] = step[6]
        packed[48 + tone] = step[7]
        packed[56 + tone] = step[9] << 6 | step[8]
    return packed[:64] + steps[96:]


def hex_digits(values: list[int]) -> list[int]:
    """The hexadecimal digits of bytes, the high first, '0' to '9' and 'A' to 'F'."""
    return [digit for value in values for digit in f"{value:02X}".encode()]


def tx802_universal(channel: int, names: bytes, *groups: list[int]) -> bytes:
    """A universal bulk dump of the TX802's performances: each group's count of its data alone, the names besides
    it, and the checksum of the names and the data."""
    message = bytes([0xF0, 0x43, channel, 0x7E])
    for data in groups:
        counted = [*names, *data]
        message += bytes([len(data) >> 7, len(data) & 0x7F, *counted, -sum(counted) & 0x7F])
    return message + bytes([0xF7])


def random_tx802_system(numbers: Iterator[int]) -> list[int]:
    """The 263 bytes of a TX802 system set-up at random [TX802-SYSEX] Table 6: its first thirteen within their
    ranges, an entry of the control table one of the eight it takes, an entry of the program table any seven bits."""
    ranges = (17, 17, 1, 17, 17, 17, 2, 1, 15, 15, 15, 127, 17)
    controls = (0, 1, 2, 4, 5, 7, 64, 65)
    first = [next(numbers) % (largest + 1) for largest in ranges]
    return first + [controls[next(numbers) % 8] for _ in range(122)] + [next(numbers) % 128 for _ in range(128)]


def random_dx7ii_performance(numbers: Iterator[int]) -> list[int]:
    """The 51 bytes of a DX7II performance of random steps, each within its range."""
    return [next(numbers) % (largest + 1) for largest in DX7II_PERFORMANCE_LARGEST]


def random_system_setup(numbers: Iterator[int]) -> list[int]:
    """The 102 bytes of a DX7II system set-up of random steps, each within its range."""
    ranges = [*SYSTEM_RANGES, *((0, 0x7F),) * 82]
    return [smallest + next(numbers) % (largest - smallest + 1) for smallest, largest in ranges]


def random_supplement(numbers: Iterator[int]) -> list[int]:
    """The 49 bytes of the dump of one supplement of random steps, each within its range."""
    return [next(numbers) % (largest + 1) for largest in SUPPLEMENT_LARGEST]


def pack_supplement(steps: list[int]) -> list[int]:
    """The 35 bytes of a packed supplement of the dump of one's 49."""
    packed = [0] * 35
    for step, (byte, bit) in zip(steps, SUPPLEMENT_PLACES, strict=True):
        packed[byte] |= step << bit
    return packed


# The largest step of each function parameter, 64 to 77: mono/poly; the pitch bend's range and step; the
# portamento's mode, glissando and time; the range and the assignment of each of the four controllers.
FUNCTION_LARGEST = (1, 12, 12, 1, 1, 99, 99, 7, 99, 7, 99, 7, 99, 7)


def change(channel: int, group: int, number: int, data: int) -> bytes:
    """A parameter change: its header with the channel, the group byte, the number's low seven bits and the
    data."""
    return bytes([0xF0, 0x43, 0x10 | channel, group, number, data, 0xF7])


def request(channel: int, *body: int) -> bytes:
    """A dump request: its header with the channel, the format and, for a universal bulk dump, its names."""
    return bytes([0xF0, 0x43, 0x20 | channel, *body, 0xF7])


def messages(numbers: Iterator[int]) -> bytes:
    """A file of parameter changes and dump requests."""
    # The voice group, 0, holds the number's high bits in the group byte's low two.
    voice = [change(0, number >> 7, number & 0x7F, next(numbers) % (largest(number) + 1)) for number in (0, 121, 144)]
    switches = change(1, 0x01, 155 & 0x7F, 0b101101)
    function = [
        change(2, 0x08, number, next(numbers) % (largest + 1)) for number, largest in enumerate(FUNCTION_LARGEST, 64)
    ]
    # FUNCTION; button 8 three times, which steps from the receive channel to SYS INFO AVAIL and then to MIDI
    # TRANSMIT; and YES, each pressed and released: by these a DX7 sends its 32 voices [AJXS-ROM]. Then a switch of
    # the DX7II's at each end of their numbers.
    panel = [change(3, 0x08, button, data) for button in (39, 7, 7, 7, 41) for data in (0x7F, 0x00)]
    remote = [change(4, 0x1B, switch, data) for switch in (0, 45) for data in (0x7F, 0x00)]
    requests = [request(5, 0x00), request(6, 0x05), request(7, 0x06), request(8, 0x09)]
    requests.append(request(9, 0x7E, *b"LM  8973PE"))
    # Out of range: a rate at 100, the pitch bend's range at 13, a button's data neither 0 nor 127; and of no
    # kind read: function parameter 50, a request of format 1.
    beyond = [change(10, 0x00, 0, 100), change(11, 0x08, 65, 13), change(12, 0x08, 32, 0x40)]
    unread = [change(13, 0x08, 50, 0), request(14, 0x03)]
    # The TX7's and the DX5's: the source select, the aftertouch's sensitivity, the split point and the master tuning of
    # a performance; the TX7's lowest note and its memory protect; the operator select and the DX5's switch of its edit
    # mode; the requests; a performance under format number 2, as [DX7-MANUAL] prints it; and a condition acknowledge.
    # Then some out of range, and some of no kind read.
    tx7 = [
        change(5, 0x04, 1, 11),
        change(5, 0x04, 13, 9),
        change(5, 0x04, 33, 44),
        change(5, 0x04, 64, 64),
        change(6, 0x11, 5, 21),
        change(6, 0x11, 7, 0x7F),
        change(7, 0x01, 0x1C, 3),
        change(7, 0x01, 0x1D, 0),
        request(8, 0x01),
        request(8, 0x02),
        request(8, 0x7D),
        dump(9, 2, random_performance(numbers)),
        dump(0, 0x7D, [*b"LM  8950  ", 1, 2, 0x58, 5, 31, 0]),
        change(10, 0x04, 30, 3),
        change(11, 0x11, 0, 2),
        change(12, 0x01, 0x1C, 6),
        change(13, 0x04, 65, 0),
        change(13, 0x11, 8, 0),
    ]
    # The DX7II's: a supplement's pitch bend range, its unison's detune, its breath controller's pitch bias out of
    # range, and a reserved number.
    dx7ii = [change(14, 0x18, 16, 12), change(14, 0x18, 72, 7), change(15, 0x18, 33, 101), change(15, 0x18, 50, 0)]
    # Its performance's split point and second slider, its system set-up's first controller, below its range, and
    # the DX7s's system reset.
    dx7ii += [change(14, 0x19, 7, 60), change(14, 0x19, 18, 109), change(15, 0x19, 69, 3), change(15, 0x1B, 46, 0)]
    return b"".join((*voice, switches, *function, *panel, *remote, *requests, *beyond, *unread, *tx7, *dx7ii))


def scl_seeds() -> dict[str, bytes]:
    """The seeds of the scl target: twelve equal steps in cents, five-limit just intonation in ratios with CR and
    LF, a scale of ISO 8859-1 ending its lines with CR alone, a scale of no notes, and a scale of ratios whose parts
    pass 64 bits: 3^52/2^82, the Pythagorean comma's 52nd fifth, and the ratios of 10^60 + 1 and of 3^200 to the
    powers of 2 beside them."""
    equal = "! equal.scl\n!\nTwelve equal steps of the octave\n 12\n!\n"
    equal += "".join(f"{100 * step}.0\n" for step in range(1, 12)) + "2/1\n"
    ratios = ("16/15", "9/8", "6/5", "5/4 E", "4/3", "45/32", "3/2", "8/5", "5/3", "9/5", "15/8", "2/1")
    just = "Five-limit just intonation\r\n12\r\n" + "".join(f"{ratio}\r\n" for ratio in ratios)
    return {
        "equal.scl": equal.encode(),
        "just.scl": just.encode(),
        "latin.scl": b"Caf\xe9\r3\r-5.0\r10/20\r 3 cents\r",
        "empty.scl": b"\n0\n",
        "long.scl": f"Ratios of long parts\n3\n{3**52}/{2**82}\n{10**60 + 1}/{2**199}\n{3**200}/{2**317}\n".encode(),
    }


def kbm_seeds() -> dict[str, bytes]:
    """The seeds of the kbm target: twelve keys from middle C with A at 440 Hz, a linear mapping with CR and LF,
    a mapping of seven keys with one left unmapped and degrees below 0, and a mapping whose size, 2^64 + 3, formal
    octave, -(10^30 + 7), and entries, -2^70 and 3^60 among them, pass 64 bits, its reference key above its middle
    key, where the entries reach."""
    twelve = "! a mapping of twelve keys\n12\n0\n127\n60\n69\n440.0\n12\n! the entries\n"
    twelve += "".join(f"{degree}\n" for degree in range(12))
    long = f"{2**64 + 3}\n0\n127\n60\n61\n440\n{-(10**30 + 7)}\n0\n{-(2**70)}\n{3**60}\nx\n"
    return {
        "twelve.kbm": twelve.encode(),
        "linear.kbm": b"0\r\n0\r\n127\r\n60\r\n60\r\n261.6255653\r\n0\r\n",
        "seven.kbm": b"7\n21\n108\n60\n62\n293.66\n-7\n0\nx\n2\n-1\n",
        "long.kbm": long.encode(),
    }


def json_seeds() -> dict[str, bytes]:
    """The seeds of the json target."""
    state = (
        '{"format": 1, "voice": {"name": "SEED 1", "algorithm": 5, "operators": ['
        '{"rates": [99, 75.5, 30, 60], "levels": [99, 90, 0, 0], "output_level": 71.25}, '
        '{"rates": [80, 70, 60, 50], "levels": [99, 0, 0, 0], "output_level": 99}]}, '
        '"settings": {"lfo.seed": 18446744073709551615, "eg.clock_hz": 49096, "feedback.tau_s": 0.0009765625, '
        '"output.gain": 0.5, "voice.count": 16, "part.count": 3}, "bank": null, "unknown": {"kept": [true, false]}}'
    )
    escapes = '["\\"\\\\\\/\\b\\f\\n\\r\\t", "\\u00e9\\u3042\\ud83d\\ude00", "かな ア é 😀", ""]'
    nesting = '{"a": [[[{"b": [[], {}]}]]], "c": {"d": {"e": {"f": [1, [2, [3, [4]]]]}}}}'
    numbers = (
        "[0, -0, 1, -1, 0.1, 1e308, 1.7976931348623157e308, 2.2250738585072014e-308, 5e-324, 1E+2, -9007199254740993]"
    )
    return {
        "state.json": state.encode(),
        "escapes.json": escapes.encode(),
        "nesting.json": nesting.encode(),
        "numbers.json": numbers.encode(),
    }


def state_seeds() -> dict[str, bytes]:
    """The seeds of the state target: the state that Keptone starts in; a state of random values in three parts, the
    first with a supplement, the second with a fractional scaling and the third with both, the voices of the memory as
    well, performances of every format and an instrument's system set-up, with the Scala files of a scale and a keyboard
    mapping, voices' names of quotation marks, backslashes and control characters, and members of a later version at
    every level, among them numbers written as no writer of Keptone writes them and members of a patch, which its digest
    takes in; a state of one part, on; and one whose patches have operators after the sixth. And patches by themselves:
    the VOICE INIT, the last one of the random state's memory, with a later version's member beside those of the patch,
    and the one of the last state's."""
    initial = native_state.initial_state()
    single = native_state.initial_state()
    single["settings"]["part.count"] = 1
    single["parts"] = single["parts"][:1]
    further, random = further_state(splitmix64(9)), random_state(splitmix64(5))
    init = {name: value for name, value in initial["parts"][0].items() if name.startswith(native_state.OF_PATCH)}
    patches = {
        "patch-further.json": further["memory"][0],
        "patch-initial.json": init,
        "patch-random.json": random["memory"][2] | {"later": {"kept": [Raw("1E2"), None]}},
    }
    return {
        "further.json": native_state.write(further),
        "initial.json": native_state.write(initial),
        **{name: native_state.write(native_state.alone(patch)) for name, patch in patches.items()},
        "random.json": native_state.write(random),
        "single.json": native_state.write(single),
    }


def packets_of(message: bytes, first: int) -> list[bytes]:
    """The packets of a system-exclusive message [UMP], eight bytes each, whose first byte is one given."""
    chunks = [message[at : at + 6] for at in range(1, len(message) - 1, 6)]
    roles = [(0 if len(chunks) == 1 else 1) if at == 0 else 2 for at in range(len(chunks))]
    roles[-1] = roles[-1] if len(chunks) == 1 else 3
    pairs = zip(roles, chunks, strict=True)
    return [bytes((first, role << 4 | len(chunk))) + chunk.ljust(6, b"\0") for role, chunk in pairs]


def notes_of(first: int) -> list[bytes]:
    """Channel messages of MIDI 2.0's [UMP], eight bytes each, whose first byte is one given: two notes on pitches of
    their own, one that comes with its start, with every per-note message that Keptone reads; the channel's; a bank's
    program, a range of the bends and a zone; and a key's management."""
    messages = [(0x90, 3, 3, 0xC000_8100), (0x00, 90, 3, 0x7A80_0000), (0x90, 90, 0, 0x8000_0000)]
    messages += [(0x00, 3, number, 0x9000_0000) for number in (1, 2, 7, 11, 74, 77)]
    messages += [(0xA0, 90, 0, 0xFFFF_FFFF), (0x20, 0, 7, 0x1800_0000), (0x60, 90, 0, 0xB000_0000)]
    messages += [(0x00, 90, 3, 0x7900_0000), (0xF0, 90, 2, 0), (0x60, 90, 0, 0), (0xF0, 90, 1, 0)]
    messages += [(0xB0, 1, 0, 0x4000_0000), (0xD0, 0, 0, 0x4000_0000), (0xE0, 0, 0, 0xC000_0000)]
    messages += [(0x20, 0, 0, 0x1A00_0000), (0xC0, 0, 1, 0x0100_0001), (0xB0, 121, 0, 0), (0x80, 3, 0, 0)]
    messages += [(0x20, 0, 6, 0x0600_0000), (0x92, 64, 0, 0xFFFF_0000), (0xE2, 0, 0, 0), (0x82, 64, 0, 0)]
    return [bytes((first, *message[:3])) + message[3].to_bytes(4) for message in messages]


def midi_seeds() -> dict[str, bytes]:
    """The seeds of the midi target. Four bytes start each: the controllers that pressure and brightness move, 4 the
    aftertouch and 2 the foot controller, the first with the room for system-exclusive messages above it, and the member
    channels of the zones that the first group starts with; and then four a message, its group and its three bytes, or
    eight a packet. One has a channel's messages of every kind that Keptone reads: notes, pressures, the controllers
    with their second bytes, the bend and its range, programs of banks, and the modes; one the zones that the examples
    of [MPE] configure, its example of a note's setup, and the note's movements; and one MIDI 2.0's messages, with
    system-exclusive ones of two groups between one another's packets."""

    def seed(members: tuple[int, int], group: int, messages: list[tuple[int, ...]]) -> bytes:
        body = [byte for message in messages for byte in (group, *message, 0)[:4]]
        return bytes((4, 2, *members, *body))

    def registered(channel: int, number: int, *values: int) -> list[tuple[int, ...]]:
        status = 0xB0 | channel
        data = zip((6, 38), values, strict=False)
        return [(status, 101, 0), (status, 100, number), *((status, control, value) for control, value in data)]

    channel = [(0x92, 60, 100), (0xA2, 60, 40), (0xD2, 70), (0xE2, 1, 96)]
    channel += [(0xB2, number, 90) for number in (1, 33, 2, 34, 4, 36, 5, 37, 7, 39, 11, 43, 64, 65)]
    channel += [*registered(2, 0, 7, 50), (0xB2, 0, 1), (0xB2, 32, 3), (0xC2, 5)]
    channel += [(0x82, 60, 64), (0x92, 61, 1), (0x92, 61, 0), *((0xB2, mode, 0) for mode in range(120, 128))]
    zones: list[tuple[int, ...]] = []
    for examples in ([(0, 15)], [(0, 7), (15, 0)], [(0, 7), (15, 7)], [(15, 15)], [(0, 7), (15, 11)], [(15, 14)]):
        for manager, members in examples:
            zones += registered(manager, 6, members)
        zones += [(0xE2, 0x2B, 0x41), (0xB2, 0x4A, 0x40), (0xD2, 0x00), (0x92, 0x3C, 0x38), (0xD2, 90), (0xE2, 0, 80)]
        zones += [*registered(2, 0, 24), (0xE0, 0, 0), (0x82, 0x3C, 0x00), (0xEF, 1, 1), (0xB2, 121, 0)]
    first = packets_of(bytes((0xF0, *range(1, 20), 0xF7)), 0xC0)
    second = packets_of(bytes((0xF0, 0x43, 0x20, 0x00, 0xF7)), 0xC1)
    packets = [*notes_of(0x80), *first[:2], *second, *first[2:], first[0], notes_of(0x80)[0], first[-1]]
    return {
        "channel.bin": seed((0, 0), 1, channel),
        "zones.bin": seed((3, 0), 0, zones),
        "packets.bin": bytes((0x64, 2, 0, 0)) + b"".join(packets),
    }


def plugin_seeds(voice: bytes, arranged: list[bytes]) -> dict[str, bytes]:
    """The seeds of the plugin target, the calls of a CLAP host in the form in which the property that it checks reads
    them (`drive` in crates/keptone-clap/tests/properties/mod.rs): four bytes of settings, and then a byte for each
    call, a block's with its count of events in the low four bits, and what the call needs. One plays notes with
    expressions, values and modulation to their ends; one sends MIDI's messages, an MPE zone's among them, and one MIDI
    2.0's and a request in packets; one a voice's dump and requests for it; one saves, loads, activates and asks
    between the blocks; one gives values that a host may give by mistake and those of a part that is off, and loads
    states whose numbers lie beyond their scales; and one sends the dumps of a performance of the DX1's, of the
    DX7II's, of its system set-up, of the TX802's and of its memory's, changes of them, a program that selects one, and
    requests for them all."""

    def block(samples: int, *events: bytes, kind: int = 0) -> bytes:
        return bytes((kind | len(events), samples)) + b"".join(events)

    def note(kind: int, time: int, name: int, key: int, step: int = 200) -> bytes:
        return bytes((kind, time, name, 0, key, step))

    def sysex(time: int, message: bytes) -> bytes:
        return bytes((7, time)) + len(message).to_bytes(2, "little") + message

    attend, again, reset, restart, ask, load = (bytes((call,)) for call in range(0xD0, 0xD6))
    played = block(200, note(0, 0, 1, 60), note(0, 50, 2, 67, 120), bytes((3, 60, 6, 1, 150)), bytes((3, 90, 2, 2, 90)))
    played += block(120, bytes((4, 0, 20, 0, 90)), bytes((5, 30, 30, 0, 1, 130)), bytes((4, 60, 0, 0, 100)), kind=16)
    played += block(250, note(1, 10, 1, 60), note(2, 99, 2, 67)) + block(250) * 4 + reset + block(9, note(0, 0, 3, 48))
    midi = [(0x91, 60, 100), (0xE1, 0, 80), (0xD1, 70, 0), (0xB1, 74, 90), (0xB0, 1, 127), (0xB0, 64, 127)]
    midi += [(0xB0, 7, 90), (0xB0, 65, 127), (0xB0, 5, 30), (0x81, 60, 0), (0x90, 64, 99), (0xC0, 1, 0), (0xB0, 121, 0)]
    messages = [bytes((6, 9 * place, *message)) for place, message in enumerate(midi)]
    asked = bytes((0xF0, 0x43, 0x20, 0x00, 0xF7))
    parts = [*notes_of(0x40), *packets_of(asked, 0x30)]
    wide = [bytes((9, 8 * place)) + message for place, message in enumerate(parts)]
    packets = b"".join(block(250, *wide[at : at + 15]) for at in range(0, len(wide), 15))
    dumps = block(64, note(0, 0, 1, 57), sysex(20, voice), sysex(40, asked)) + attend + block(100) + attend
    dumps += block(99, note(0, 0, 2, 59), sysex(0, bytes((0xF0, 0x43, 0x10, 0x01, 0x06, 0x05, 0xF7))), kind=32)
    states = ask + bytes((9, 1)) + block(80, note(0, 0, 1, 72)) + again + block(80) + restart + bytes((2,))
    states += block(30, note(0, 5, 4, 36)) + load + bytes((2, 0)) + b"{}" + attend + bytes((0xC1,))
    states += bytes((4, 0, 1, 0, 99)) + ask + bytes((240, 0)) + restart + bytes((0,)) + block(40)

    def given(place: int, step: int) -> bytes:
        return bytes((0xD6,)) + place.to_bytes(2, "little") + bytes((step,))

    def put(place: int, step: int) -> bytes:
        return bytes((0xE0,)) + place.to_bytes(2, "little") + bytes((step,))

    # The gain, OP6's level, the algorithm of the part that is on, and OP6's level of the one that is off.
    gain, level, algorithm, other = 0, 3 + 16, 3 + 134, 3 + 233 + 16
    values = b"".join(
        given(place, step) for place in (gain, level, algorithm, other) for step in (90, 0, 247, *range(248, 255))
    )
    values += given(other, 120) + again + block(60, note(0, 0, 1, 60, 248), note(0, 9, 2, 64, 249))
    for step in (247, 0, 251, 252, 248):
        values += put(level, step) + ask + level.to_bytes(2, "little")
    values += put(level, 160) + put(gain, 251) + block(99, note(0, 0, 3, 60), kind=16) + block(99) + again
    dx1, dx7ii, system, tx802, memory = arranged
    # A key shift of the side A's, a split point of the DX7II's, its first receive channel and a voice of the TX802's.
    of = [change(0, 0x04, 29, 30), change(3, 0x19, 7, 60), change(3, 0x19, 66, 2)]
    of.append(bytes((0xF0, 0x43, 0x10, 0x1A, 16, 0, 5, 0xF7)))
    performed = block(64, note(0, 0, 1, 57), sysex(10, dx1), sysex(20, of[0]), note(0, 21, 2, 64), sysex(40, dx7ii))
    performed += block(64, sysex(0, of[1]), sysex(9, system), sysex(18, of[2]), note(0, 20, 3, 72), sysex(50, tx802))
    performed += block(64, sysex(0, of[3]), sysex(9, memory), bytes((6, 30, 0xC0, 1, 0)), note(0, 31, 4, 48)) + attend
    names = (b"8973PE", b"8973PM", b"8973S ", b"8952PE", b"8952PM", b"8952S ")
    formats = [b"\x01", b"\x02", *(b"\x7eLM  " + name for name in names)]
    asks = [sysex(place, request(0, *asked_for)) for place, asked_for in enumerate(formats)]
    # Few enough at once for the room that there is for them on their way to the main thread.
    for some in (asks[:4], asks[4:]):
        performed += block(20, *some) + attend + block(70)
    performed += again + block(60, note(0, 0, 5, 60))
    return {
        "notes.bin": bytes((3, 1, 0, 3)) + played,
        "midi.bin": bytes((1, 1, 8, 1)) + block(200, *messages) + block(200),
        "packets.bin": bytes((1, 1, 0, 1)) + packets + attend + block(200),
        "dumps.bin": bytes((2, 0, 0, 0)) + dumps,
        "states.bin": bytes((0, 2, 6, 4)) + states,
        "values.bin": bytes((1, 1, 0, 0)) + values,
        "performances.bin": bytes((2, 2, 0xE0, 1)) + performed,
    }


def bus_message(
    kind: int, fields: list[tuple[int, str, str | int]], types: str, body: bytes, order: str = "little"
) -> bytes:
    """A message of a session's bus of one of its kinds, by either order of bytes."""

    def number(own: int) -> bytes:
        return own.to_bytes(4, order)

    def text(own: str) -> bytes:
        return number(len(own)) + own.encode() + b"\0"

    head = bytearray()
    for code, of, own in [*fields, (8, "g", types)]:
        head += b"\0" * (-len(head) % 8) + bytes((code, 1)) + of.encode() + b"\0"
        if of == "g":
            head += bytes((len(own),)) + own.encode() + b"\0"
        else:
            head += number(own) if of == "u" else text(own)
    first = b"l" if order == "little" else b"B"
    whole = first + bytes((kind, 1, 1)) + number(len(body)) + number(9) + number(len(head)) + bytes(head)
    return whole + b"\0" * (-len(whole) % 8) + body


def method_words() -> bytes:
    """What an input method says over the bus, and what it answers."""

    def written(own: str, *looks: tuple[int, int, int, int]) -> bytes:
        """A text of an input method's, as IBus has it, with the looks of some of its parts."""

        def number(own: int) -> bytes:
            return own.to_bytes(4, "little")

        def begin(body: bytearray, types: str, name: str) -> None:
            body += bytes((len(types),)) + types.encode() + b"\0"
            body += b"\0" * (-len(body) % 8) + number(len(name)) + name.encode() + b"\0"
            body += b"\0" * (-len(body) % 4) + number(0)
            body += b"\0" * (-len(body) % 8)

        body, signs = bytearray(), own.encode()
        begin(body, "(sa{sv}sv)", "IBusText")
        body += number(len(signs)) + signs + b"\0"
        begin(body, "(sa{sv}av)", "IBusAttrList")
        place = len(body)
        body += number(0)
        for look in looks:
            begin(body, "(sa{sv}uuuu)", "IBusAttribute")
            body += b"".join(number(own) for own in look)
        body[place : place + 4] = number(len(body) - place - 4)
        return bytes(body)

    def signal(name: str, types: str, body: bytes) -> bytes:
        return bus_message(4, [(1, "o", "/org/freedesktop/IBus/InputContext_1"), (3, "s", name)], types, body)

    def composed(own: str, cursor: int, is_seen: int, *looks: tuple[int, int, int, int]) -> bytes:
        body = written(own, *looks)
        body += b"\0" * (-len(body) % 4) + cursor.to_bytes(4, "little") + is_seen.to_bytes(4, "little")
        return signal("UpdatePreeditText", "vub", body)

    path = "/org/freedesktop/IBus/InputContext_1"
    given = bus_message(2, [(5, "u", 2)], "o", len(path).to_bytes(4, "little") + path.encode() + b"\0")
    taken = [bus_message(2, [(5, "u", 6 + n)], "b", (n % 2).to_bytes(4, "little")) for n in range(4)]
    method = given + bus_message(2, [(5, "u", 4)], "", b"") + composed("おｎ", 2, 1, (1, 1, 0, 2)) + taken[1]
    method += composed("音色を", 0, 1, (1, 1, 0, 3), (3, 0, 0, 2), (4, 2, 0, 2)) + taken[3] + taken[2]
    method += signal("HidePreeditText", "", b"") + signal("ShowPreeditText", "", b"")
    method += signal("CommitText", "v", written("音色")) + composed("", 0, 0)
    method += signal("ForwardKeyEvent", "uuu", b"".join(n.to_bytes(4, "little") for n in (0xFF51, 105, 1 << 30)))
    return method


def bus_seeds() -> dict[str, bytes]:
    """The seeds of the bus target, what a session's bus says to whoever asks whether everything is to be dark, in the
    form in which the property that it checks reads it (`bus` in crates/keptone-ui/tests/said/mod.rs): the length of the
    pieces in which it comes, and then all of it. In one the desktop's portal answers by both of its functions, and says
    twice that there is another preference; in one it has the older one alone; one has a message whose bytes are in the
    other order; one has messages alone; and in one an input method says what it makes of keys."""

    def answer(call: int, own: int, order: str = "little") -> bytes:
        body = b"\x01u\0\0" + own.to_bytes(4, order)
        return bus_message(2, [(5, "u", call), (7, "s", ":1.4")], "v", body, order)

    def older(call: int, own: int) -> bytes:
        body = b"\x01v\0\x01u\0" + b"\0\0" + own.to_bytes(4, "little")
        return bus_message(2, [(5, "u", call)], "v", body)

    def change(own: int) -> bytes:
        name, key = "org.freedesktop.appearance", "color-scheme"
        body = len(name).to_bytes(4, "little") + name.encode() + b"\0" + b"\0"
        body += len(key).to_bytes(4, "little") + key.encode() + b"\0" + b"\x01u\0"
        body += b"\0" * (-len(body) % 4) + own.to_bytes(4, "little")
        fields = [(1, "o", "/org/freedesktop/portal/desktop"), (3, "s", "SettingChanged")]
        return bus_message(4, [*fields, (2, "s", "org.freedesktop.portal.Settings")], "ssv", body)

    into = b"DATA\r\nOK 0123456789abcdef0123456789abcdef\r\n"
    name = (4).to_bytes(4, "little") + b":1.7\0"
    hello = bus_message(2, [(5, "u", 1), (6, "s", ":1.7")], "s", name)
    hello += bus_message(4, [(3, "s", "NameAcquired")], "s", name) + bus_message(2, [(5, "u", 2)], "", b"")
    refused = bus_message(3, [(5, "u", 3), (4, "s", "org.freedesktop.DBus.Error.UnknownMethod")], "s", name)
    return {
        "both.bin": b"\xff" + into + hello + answer(3, 1) + older(4, 1) + change(2) + change(0),
        "older.bin": b"\x07" + into + hello + refused + older(4, 2) + change(1),
        "big.bin": b"\x1f" + into + answer(3, 2, "big") + bus_message(3, [(5, "u", 4)], "", b"", "big"),
        "messages.bin": b"\x00" + answer(3, 1) + change(2) + refused,
        "method.bin": b"\x2f" + into + hello + method_words(),
    }


def place(x: float, y: float) -> bytes:
    return bytes((round(x / 5) + 8, round(y * 240 / 760) + 8))


def click(x: float, y: float, keys: int = 0) -> bytes:
    return b"\x00" + place(x, y) + bytes((keys,))


def drag(x: float, y: float, *ways: tuple[int, int], keys: int = 0, call: int = 0x58) -> bytes:
    """One that is let go, or, by a call of 0x50, held on."""
    return (
        bytes((call | len(ways) - 1,))
        + place(x, y)
        + bytes((keys,))
        + b"".join(bytes(by & 255 for by in way) for way in ways)
    )


def move(x: float, y: float) -> bytes:
    return b"\x80" + place(x, y) + b"\0"


def wheel(x: float, y: float, notches: float) -> bytes:
    """So many notches down."""
    return b"\x90" + place(x, y) + bytes((0, 0, round(16 * notches) & 255))


def key(number: int, keys: int = 0) -> bytes:
    return bytes((0xA0, number, keys))


def write(text: str) -> bytes:
    return b"".join(bytes((0xB0, "0123456789.,-+eE kHzdBstcradmx%/".index(sign))) for sign in text)


def compose(text: str, at: tuple[int, int] = (0, 0), call: int = 0) -> bytes:
    """What the input method is about to write, by a call of 0x80 after a click on the patch's name."""
    signs = b"".join(b"\xe0" + sign.encode("utf-16-le") for sign in text)
    return bytes((0xFF, call | len(text))) + signs + bytes(at)


def paste(text: str) -> bytes:
    return bytes((0xFF, 0x40 | len(text))) + b"".join(b"\xe0" + sign.encode("utf-16-le") for sign in text)


def after(time: float) -> bytes:
    return bytes((0xC0, round(50 * time)))


def graph_acts() -> tuple[bytes, bytes, bytes]:
    """What is done to the graph of algorithm 18 in an editor of a window as it opens, a state's first bytes with a
    graph of the user's own, with what is done to that, and the same of one of twelve operators, by which that state's
    patches are played."""
    # The graph of algorithm 18, of which a line is drawn by a drag, and others by clicks: to the output and back to the
    # operator itself; one is taken elsewhere, one is selected, its factor written and its kind turned; operators are
    # moved, change places with Alt held, and their values by a button; then it is tidied and renumbered. And acts on
    # what the frame has, whatever that is, by its numbers there.
    shift, alt, enter, again = 1, 3, 2, b"\xf4"
    line, (lowest, highest) = (590.0, 236.0), ((430.0, 376.0), (590.0, 97.0))
    graph = b"".join(
        (
            *(drag(590.0, 134.0, (-110, 50), (-110, 50), (-100, 49)), click(590.0, 320.0), click(430.0, 436.0)),
            *(click(270.0, 320.0), click(270.0, 283.0), drag(*line, (-60, 30), (-90, 20)), click(590.0, 143.0), again),
            *(click(*line), click(750.0, 235.0), write("-0.25"), key(enter), click(793.0, 276.0), click(798.0, 194.0)),
            *(drag(*highest, (-90, 20), (-60, 60)), drag(*lowest, (110, 20), (50, -113), keys=alt), click(60.0, 78.0)),
            *(click(270.0, 283.0), click(590.0, 190.0, shift), click(162.0, 78.0), click(286.0, 78.0), again),
        )
    )
    numbers = splitmix64(18)

    def target() -> bytes:
        return bytes((next(numbers) % 200, 0))

    # Three in four go on to another place.
    targets = b"".join(
        bytes((0x30 | n, n % 5)) + target() + (target() if n % 4 else b"") for n in (*range(32), *range(32))
    )
    edges, heard = ((1, 0), (2, 0), (3, 1), (4, 3), (5, 4), (0, 5), (3, 3)), (0, 2)
    bits = sum(1 << 6 * one + other for one, other in edges) | sum(1 << 40 + own for own in heard) | 1 << 63
    places = bytes((16, 0, 0, 16, 32, 16, 0, 32, 16, 48, 16, 64))
    drawn = bytes((1, 1, 0, 0, 0xC0, 0)) + 2 * (bits.to_bytes(8, "little") + places)
    # OP7 to OP12: OP9 modulates OP8, that one OP7 and that one OP1; OP10 hears itself, OP11 modulates OP3 and is heard
    # as well, and OP12 has no line.
    lines, beside = bytes((1, 25, 29, 37, 201, 0)), bytes((48, 0, 48, 16, 48, 32, 64, 0, 64, 16, 80, 0))
    further = bytes((1, 1, 0, 15, 0xC0, 0)) + 2 * ((bits | 3 << 36).to_bytes(8, "little") + lines + places + beside)
    rows = b"".join(wheel(430.0, 600.0, notches) for notches in (-2.0, -1.0, 4.0))
    return graph, drawn + bytes((0,)) + targets + again, further + bytes((0,)) + rows + targets + again


def editor_seeds() -> dict[str, bytes]:
    """The seeds of the editor target, what is done to an editor of a window as it opens, 1200 by 760, in the form in
    which the property that it checks reads it (`drive` in crates/keptone-ui/tests/properties/mod.rs): four bytes of
    settings, an algorithm or a graph of the user's own with its edges and its places, a seed for the first values, a
    count of others of them with these, and then a byte for each act and what the act needs. One moves values of an
    operator by popovers and what is written in them, by drags, wheels and buttons, and pulls points of its plots; one
    does so for several operators at once, in the inspector and in the table; one opens panels and moves, stretches,
    folds and closes them; one goes through the tabs of the strip; one has windows of other sizes and scales and closes
    the editor with something held; one opens the screen of the settings and changes some there, and one those of the
    project, while the plugin is active and while it is not; one plays notes, moves values as a host does, selects
    programs and loads states between the user's steps; one plays some and has the graph, the plots, the scope and the
    spectrum show them in other ways; one does everything by keys; one gives patches names; one has dumps of voices come
    while something is open, held or begun; and three edit the graph, of an algorithm and of the user's own, the last of
    twelve operators.
    Each of them ends with all of its steps taken back and done again."""

    # Shift and Control as a byte of keys has them, and the keys by their numbers.
    shift, control = 1, 2
    up, down, enter, escape, home, end, left, back = 0, 1, 2, 3, 4, 5, 8, 10
    (third, first, fourth), (fine, output, feedback), (called, second) = (
        ((430.0, 282.0), (430.0, 375.0), (590.0, 282.0)),
        ((1020.0, 160.0), (950.0, 245.0), (1110.0, 245.0)),
        (click(300.0, 25.0), click(196.0, 25.0)),
    )
    again = b"\xf4"
    values = (
        click(*third)
        + click(*output)
        + write("44.5")
        + key(enter)
        + click(*output)
        + key(home)
        + key(up)
        + write("-12 dB")
    )
    values += (
        key(enter) + key(back) + key(escape) + drag(*output, (0, 25), (0, -60)) + drag(*output, (0, -20), keys=shift)
    )
    values += wheel(*fine, 3) + wheel(*fine, -1) + after(1.2) + wheel(*fine, 2) + click(*fine, control)
    values += click(*feedback) + key(end) + key(down) + click(1110.0, 75.0) + click(1140.0, 122.0)
    values += (
        drag(900.0, 325.0, (30, 20), (40, -10))
        + drag(1095.0, 325.0, (-40, 30))
        + click(925.0, 455.0)
        + write("60")
        + key(enter)
    )
    values += click(*output) + key(end) + key(enter) + drag(*output, (0, -40)) + drag(*output, (0, 30), call=0x50)
    values += wheel(*output, 2) + move(950.0, 150.0) + drag(*output, (0, 20))
    values += wheel(1000.0, 540.0, -5) + click(950.0, 400.0) + click(650.0, 25.0) + click(620.0, 25.0) + again
    several = (
        click(*third)
        + click(*first, shift)
        + wheel(*output, -4)
        + drag(*fine, (0, -30))
        + click(*output)
        + key(up)
        + key(enter)
    )
    several += (
        click(110.0, 470.0)
        + wheel(390.0, 500.0, 2)
        + drag(390.0, 520.0, (0, 40))
        + click(55.0, 545.0)
        + click(200.0, 497.0)
    )
    several += (
        write("3") + key(enter) + click(240.0, 570.0, control) + click(1110.0, 75.0) + click(*output, control) + again
    )
    panels = (
        click(490.0, 268.0)
        + click(*fourth)
        + click(*fourth)
        + drag(300.0, 120.0, (60, 60), (100, -40))
        + drag(700.0, 120.0, (-50, 90))
    )
    panels += (
        click(600.0, 300.0)
        + wheel(600.0, 300.0, -3)
        + drag(500.0, 560.0, (0, -90))
        + click(650.0, 90.0)
        + click(330.0, 90.0)
        + again
    )
    tabs = [(44.0, 641.0), (106.0, 641.0), (166.0, 641.0), (222.0, 641.0), (275.0, 641.0), (320.0, 641.0)]
    strip = b""
    for tab in tabs:
        strip += (
            click(*tab)
            + wheel(420.0, 700.0, 2)
            + click(700.0, 700.0)
            + key(up)
            + key(enter)
            + drag(900.0, 690.0, (0, -30))
        )
        strip += click(1000.0, 730.0) + click(420.0, 730.0) + write("7") + key(enter)
    strip += click(*tabs[-1]) + click(700.0, 740.0) + click(*tabs[1]) + again
    sizes = (
        click(*third)
        + bytes((0xCF, 0, 0, 40))
        + click(950.0, 245.0)
        + write("5")
        + bytes((0xCF, 255, 255, 255))
        + drag(400.0, 300.0, (9, 9))
    )
    sizes += (
        bytes((0xCF, 60, 30, 100)) + click(500.0, 25.0) + drag(*output, (0, -40), call=0x50) + b"\xd4" + click(*third)
    )
    sizes += (
        click(*output)
        + key(home)
        + b"\xd4"
        + drag(*output, (0, -40), call=0x50)
        + click(*fine)
        + key(up)
        + b"\xcc"
        + bytes((0xF8, 3, 60, 251, 40, 70))
        + click(*third)
        + drag(400.0, 300.0, (30, -9))
        + again
    )

    scale, on, default = (900.0, 251.0), (990.0, 251.0), (1163.0, 251.0)
    screen = b"".join(
        (
            *(click(*output), b"\xfa", click(880.0, 188.0), click(940.0, 125.0), click(*scale), write("150 %")),
            *(key(enter), click(*on), click(*scale), write("9"), click(*default), click(960.0, 331.0)),
            *(click(100.0, 141.0), click(820.0, 188.0), click(*scale[:1], 188.0), write("59.94"), key(escape)),
            *(bytes((0xCF, 0, 0, 40)), wheel(600.0, 300.0, 4), click(700.0, 300.0), b"\xfa", click(*fine), again),
        )
    )

    # A4 and the gain, which are steps, and fewer parts and voices and more of them, by the buttons and by what is
    # written.
    gear, less, field, more, parts = b"\xfa", 820.0, 900.0, 990.0, 465.0
    project = b"".join(
        (
            *(gear, click(100.0, 275.0), click(more, 125.0), click(field, 125.0), write("442.5"), key(enter)),
            *(click(100.0, 395.0), click(less, 125.0), click(100.0, 305.0), click(more, parts), b"\xf0"),
            *(click(more, 125.0), click(less, parts), b"\xf0\xf0", click(less, parts), b"\xf0"),
            *(click(field, 125.0), write("99999999"), key(enter), b"\xf0\xf0", click(900.0, 188.0)),
            *(click(field, parts), write("3"), key(enter), gear),
            *(click(*output), write("50"), key(enter), again),
        )
    )

    def host(*messages: tuple[int, ...]) -> bytes:
        return b"\xd8" + b"".join(map(bytes, messages))

    # OP3's level of the part that is on, a note, its end and a program that there is none of.
    level = (3 + 79).to_bytes(2, "little")
    note, over, program = (0, 2, 60), (0, 4, 60), (0, 5, 3)
    hosts = b"".join(
        (
            *(b"\xf0", click(*third), wheel(*output, 1), host(note, (0, 0, *level, 90))),
            *(bytes((0xE8, 60, *note)), after(0.5), wheel(*output, 1), host(over, program)),
            *(b"\xe8\xff", bytes(over), after(2.0), bytes((0xEC, 1, *level, 140)), click(*output)),
            *(key(home), bytes((0xEC, 2, *level, 30, 0, 0, 60)), key(up), b"\xf0", wheel(*fine, 1), again),
            *(b"\xf0", click(690.0, 25.0), again),
        )
    )
    # Other views of the notes: some that a user might have, the least and the largest numbers, and what none may be.
    sounds = host(note, (0, 0, *level, 90)) + bytes((0xE8, 60, *note)) + after(0.3)
    views = b"".join(
        (
            *(b"\xf0", click(*third), sounds, bytes((0xFC, 43, 48, 100, 70, 120, 1)), sounds, move(*fine)),
            *(bytes((0xFC, 253, 253, 253, 253, 60, 5)), sounds, bytes((0xFC, 251, 251, 251, 251, 252, 0xF1)), sounds),
            *(bytes((0xCF, 0, 0, 40, 0xFD, 254, 248, 249, 250, 254, 2)), sounds, host(over, over), after(2.0), again),
        )
    )
    # Everything by keys: an operator, its values one after another, a step back and forth, the tabs of the strip, and
    # the settings, one of which is written.
    left, right, letter, tab = 8, 9, 13, 14
    keys = b"".join(
        (
            *(bytes((0xFC, 43, 48, 100, 70, 120, 6)), b"\xcd", key(tab) * 2, key(right) * 3, key(enter)),
            key(tab) * 2,
            *(key(down) * 2, write("4"), key(tab), write("25"), key(tab), write("x"), key(tab), key(escape), key(up)),
            *(key(letter, control), key(letter + 2, control), key(tab, shift), key(left), key(enter), key(tab) * 2),
            *(key(end), key(home), key(right), key(enter), key(down), key(enter), key(up), key(tab), key(end)),
            *(key(enter), key(tab) * 2, key(down) * 2, key(right), write("150"), key(tab), key(escape) * 2),
            *(b"\xce\xcd", key(enter, shift), key(escape), key(enter), again),
        )
    )
    # The patch's name, taken by a key and by a click beside it, left as it was, written in the midst, and that of the
    # second part.
    names = b"".join(
        (
            *(called, write("Bass 1"), key(enter), called, write("dark"), key(back), click(*third), called, write("x")),
            *(key(escape), called, click(250.0, 25.0), write(" 2 "), drag(240.0, 25.0, (30, 0)), write("m"), key(tab)),
            *(second, called, key(back), click(*output), write("30"), called, write("ca"), second, again, b"\xf0"),
            *(called, write("Es"), after(1.0), key(enter), again),
            *(compose("おんいろ", (4, 4), 0x80), compose("音色", (0, 2)), write("1"), compose("a", (1, 1)), key(left)),
            *(paste("2\n3"), compose("x", (9, 9), 0x80), compose("y"), key(enter), again),
        )
    )

    def dump(algorithm: int) -> bytes:
        """One of a voice to the first part, with levels of its own."""
        return bytes((0xF6, algorithm - 1, 99, 50, 60, 70, 80, 90, 0))

    # A popover, a value under way, a line from OP6's port and one that is being taken elsewhere, and the list of the
    # algorithms, where the one below the pointer is heard.
    patches = b"".join(
        (
            *(b"\xf0", click(*third), click(*output), dump(18), drag(*output, (0, -40), call=0x50), dump(18)),
            *(click(590.0, 134.0), dump(18), click(270.0, 283.0), drag(350.0, 333.0, (60, -100), call=0x50), dump(18)),
            *(bytes((0xFC, 43, 48, 100, 70, 120, 48)), click(520.0, 25.0), move(300.0, 200.0), dump(9)),
            *(click(520.0, 25.0), move(500.0, 300.0), dump(4), again),
        )
    )
    (graph, drawn, further), begin = graph_acts(), bytes((1, 1, 0, 0, 17))
    return {
        "values.bin": begin + bytes((0, 0)) + values,
        "several.bin": begin + bytes((5, 0)) + several,
        "panels.bin": begin + bytes((6, 0)) + panels,
        "strip.bin": begin + bytes((7, 0)) + strip,
        "sizes.bin": bytes((1, 0, 2, 0, 4, 0, 1, *level, 251)) + sizes,
        "screen.bin": begin + bytes((8, 0)) + screen,
        "project.bin": begin + bytes((9, 0)) + project,
        "views.bin": begin + bytes((9, 77)) + views,
        "keys.bin": begin + bytes((10, 0)) + keys,
        "names.bin": begin + bytes((11, 0)) + names,
        "patches.bin": begin + bytes((13, 0)) + patches,
        "graph.bin": begin + bytes((12, 0)) + graph,
        "drawn.bin": drawn,
        "further.bin": further,
        "hosts.bin": bytes((3, 1, 0, 3, 31, 0, 0)) + hosts,
    }


def vst3_seeds(voice: bytes, arranged: list[bytes]) -> dict[str, bytes]:
    """The seeds of the vst3 target, the calls of a VST3 host in the form in which the property that it checks reads
    them (`drive` in crates/keptone-vst3/tests/properties/mod.rs): four bytes of settings, and then a byte for each
    call, a block's with its count of curves in the low two bits and of events in the three above them, and what the
    call needs. One plays notes with expressions to their ends; one moves the parts' parameters and MIDI's controllers
    along curves, by jumps and by points of every kind, and selects programs; one sends a voice's dump, with its ends
    and without them, and requests for it; one saves, loads, activates and asks between the blocks; one gives values
    that a host may give by mistake, and loads states whose numbers lie beyond their scales; and one sends the dumps of
    a performance of the DX1's, of the DX7II's, of its system set-up, of the TX802's and of its memory's, changes of
    them, a program that selects one, and requests for them all."""

    def block(samples: int, curves: tuple[bytes, ...] = (), events: tuple[bytes, ...] = (), kind: int = 0) -> bytes:
        return bytes((kind | len(events) << 2 | len(curves), samples)) + b"".join(curves + events)

    def sampled(at: int) -> int:
        """The byte that stands for a sample of a block, or for the one before its first."""
        return at + 1

    def curve(place: int, *points: tuple[int, int], count: int = 0) -> bytes:
        given = b"".join(bytes((sampled(at), step)) for at, step in points)
        return place.to_bytes(2, "little") + bytes((count or len(points),)) + given

    def midi(number: int, channel: int = 0) -> int:
        """The place that stands for a channel's controller, its pressure and its bend from 128 on, or, from 256 on, its
        registered ones."""
        return 1 << 13 | channel << 8 | number if number < 256 else 1 << 15 | channel << 8 | number >> 1

    def on(at: int, name: int, key: int, step: int = 200, tuning: int = 40) -> bytes:
        return bytes((0, sampled(at), name, 0, key, step, tuning))

    def off(at: int, name: int, key: int) -> bytes:
        return bytes((2, sampled(at), name, 0, key))

    def expression(at: int, name: int, kind: int, step: int) -> bytes:
        return bytes((4, sampled(at), name, kind, step))

    def sysex(at: int, message: bytes) -> bytes:
        return bytes((5, sampled(at), 255)) + len(message).to_bytes(2, "little") + message

    meet, again, reset, restart, look, load = (bytes((call,)) for call in range(0xD0, 0xD6))
    played = block(
        200, events=(on(0, 1, 60), on(50, 2, 67, 120, 60), expression(60, 1, 2, 90), expression(90, 2, 4, 160))
    )
    pressed = bytes((3, sampled(60), 1, 0, 60, 150))
    played += block(120, events=(expression(0, 1, 0, 120), pressed, expression(99, 1, 9, 100)), kind=0x40)
    played += (
        block(250, events=(on(10, 1, 60), off(99, 2, 67))) + block(250) * 4 + reset + block(9, events=(on(0, 3, 48),))
    )
    # The gain, OP6's level and the algorithm of the part that is on, and OP6's level of the one that is off.
    gain, level, algorithm, other = 0, 3 + 16, 3 + 134, 3 + 233 + 16
    moved = block(200, (curve(level, (50, 150), (199, 60)), curve(gain, (9, 90))), (on(0, 1, 60),))
    moved += block(200, (curve(level, (99, 60), (100, 180), (199, 40)), curve(algorithm, (3, 45), (90, 199))))
    moved += block(1, (curve(level, (0, 42)), curve(other, (0, 190)))) + block(0, (curve(level, (0, 100)),))
    moved += block(250, (curve(midi(1), (0, 40), (249, 200)), curve(midi(0x81), (80, 120), (81, 200), (200, 120))))
    moved += block(250, (curve(midi(0x80), (5, 200)), curve(midi(64), (1, 200)), curve(midi(7), (9, 100), (240, 200))))
    moved += block(99, (curve(midi(0), (0, 41)), curve(midi(32), (1, 43)), curve(midi(0x82), (2, 45))), (on(9, 2, 67),))
    moved += block(99, (curve(midi(0x100), (0, 60)), curve(midi(0x106), (1, 90)), curve(midi(101), (3, 40))))
    moved += block(
        99, (curve(midi(74, 5), (0, 90)), curve(midi(120), (50, 40)), curve(level, (90, 60), (2, 90), count=0xF2))
    )
    asked = bytes((0xF0, 0x43, 0x20, 0x00, 0xF7))
    dumps = block(64, events=(on(0, 1, 57), sysex(20, voice), sysex(40, asked))) + block(100) + block(98)
    dumps += block(
        98, events=(on(0, 2, 59), sysex(0, bytes((0xF0, 0x43, 0x10, 0x01, 0x06, 0x05, 0xF7))), sysex(5, voice[1:-1]))
    )
    states = look + bytes((9, 1)) + block(80, events=(on(0, 1, 72),)) + again + block(80) + restart + bytes((2,))
    states += block(30, events=(on(5, 4, 36),)) + load + bytes((2, 0)) + b"{}" + meet + bytes((0xCF,))
    states += block(4, events=(on(0, 1, 99),)) + look + bytes((240, 0)) + restart + bytes((0,)) + block(40)

    def shown(place: int, step: int) -> bytes:
        return bytes((0xD6,)) + place.to_bytes(2, "little") + bytes((step,))

    def put(place: int, step: int) -> bytes:
        return bytes((0xE0,)) + place.to_bytes(2, "little") + bytes((step,))

    values = b"".join(
        shown(place, step)
        for place in (gain, level, algorithm, other, midi(1), midi(0x82))
        for step in (90, 0, 247, *range(248, 255))
    )
    values += again + block(60, (curve(level, (0, 248), (5, 249), (9, 250)),), (on(0, 1, 60, 248), on(9, 2, 64, 249)))
    for step in (247, 0, 251, 252, 248):
        values += put(level, step) + look + level.to_bytes(2, "little")
    values += put(level, 160) + put(gain, 251) + block(99, events=(on(0, 3, 60),), kind=0x40) + block(98) + again
    dx1, dx7ii, system, tx802, memory = arranged
    # A key shift of the side A's, a split point of the DX7II's, its first receive channel and a voice of the TX802's.
    of = [change(0, 0x04, 29, 30), change(3, 0x19, 7, 60), change(3, 0x19, 66, 2)]
    of.append(bytes((0xF0, 0x43, 0x10, 0x1A, 16, 0, 5, 0xF7)))
    performed = block(64, events=(on(0, 1, 57), sysex(10, dx1), sysex(20, of[0]), on(21, 2, 64), sysex(40, dx7ii)))
    performed += block(
        64, events=(sysex(0, of[1]), sysex(9, system), sysex(18, of[2]), on(20, 3, 72), sysex(50, tx802))
    )
    performed += block(64, (curve(midi(0x82), (30, 42)),), (sysex(0, of[3]), sysex(9, memory), on(31, 4, 48)))
    names = (b"8973PE", b"8973PM", b"8973S ", b"8952PE", b"8952PM", b"8952S ")
    formats = [b"\x01", b"\x02", *(b"\x7eLM  " + name for name in names)]
    asks = tuple(sysex(place, request(0, *asked_for)) for place, asked_for in enumerate(formats))
    # Few enough at once for the room that there is for them on their way to the main thread.
    for some in (asks[:4], asks[4:]):
        performed += block(20, events=some) + block(70)
    performed += again + block(60, events=(on(0, 5, 60),))
    return {
        "notes.bin": bytes((3, 1, 0, 3)) + played,
        "curves.bin": bytes((1, 1, 0, 1)) + moved,
        "zone.bin": bytes((1, 1, 8, 1)) + moved,
        "dumps.bin": bytes((2, 0, 0, 0)) + dumps,
        "states.bin": bytes((0, 2, 6, 4)) + states,
        "values.bin": bytes((1, 1, 0, 0)) + values,
        "performances.bin": bytes((2, 2, 0xE0, 1)) + performed,
    }


def auv2_seeds(voice: bytes, arranged: list[bytes]) -> dict[str, bytes]:
    """The seeds of the auv2 target, the calls of a host of Audio Units in the form in which the property that it checks
    reads them (`drive` in crates/keptone-auv2/tests/properties/mod.rs): four bytes of settings, and then a byte for
    each call, a render's with its count of what the host says before it in the low three bits, and what the call needs.
    One plays notes by MIDI's messages, by packets and by the interface's own functions; one moves parameters by values
    and along lines that go through several renders; one sends a voice's dump and requests for it; one saves, loads,
    prepares and asks between the renders; one gives values that a host may give by mistake, and loads states whose
    numbers lie beyond their scales; and one sends the dumps of a performance of the DX1's, of the DX7II's, of its
    system set-up, of the TX802's and of its memory's, changes of them, a program that selects one, and requests for
    them all."""

    def render(frames: int, *said: bytes, kind: int = 0) -> bytes:
        return bytes((kind | len(said), frames)) + b"".join(said)

    def midi(at: int, *message: int) -> bytes:
        return bytes((0, at, *message, *(0,) * (3 - len(message))))

    def packets(at: int, *words: int) -> bytes:
        given = b"".join(word.to_bytes(4, "big") for word in words)
        return bytes((3, at)) + len(given).to_bytes(2, "little") + given

    def sysex(message: bytes) -> bytes:
        return bytes((4, 0)) + len(message).to_bytes(2, "little") + message

    def step(at: int, place: int, value: int) -> bytes:
        return bytes((5, at)) + place.to_bytes(2, "little") + bytes((value,))

    def line(start: int, frames: int, place: int, first: int, last: int) -> bytes:
        return bytes((6, 0)) + place.to_bytes(2, "little") + bytes((start % 256, frames, first, last))

    def on(at: int, pitch: int, velocity: int = 190, group: int = 0) -> bytes:
        return bytes((8, at, group, pitch, velocity))

    def off(at: int, name: int, group: int = 0) -> bytes:
        return bytes((9, at, group, name))

    def value(place: int, given: int, at: int = 0) -> bytes:
        return bytes((0xC0 | at,)) + place.to_bytes(2, "little") + bytes((given,))

    def put(place: int, given: int) -> bytes:
        return bytes((0xE0,)) + place.to_bytes(2, "little") + bytes((given,))

    again, reset, prepare, look, load = (bytes((call,)) for call in range(0xD1, 0xD6))
    # The gain, OP6's level and the algorithm of the part that is on, and OP6's level of the one that is off.
    gain, level, algorithm, other = 0, 3 + 16, 3 + 134, 3 + 242 + 16
    played = render(200, midi(0, 0x90, 60, 100), midi(50, 0x90, 67, 90), midi(120, 0xB0, 1, 99), midi(150, 0xE0, 0, 90))
    played += render(200, on(10, 116), on(90, 121, 100), off(150, 1), midi(180, 0x80, 60, 0), kind=0x80)
    played += render(250, packets(9, 0x20904050, 0x40904800, 0xC0000000, 0x40B00100, 0x80000000), off(99, 2))
    played += render(250) * 4 + render(9, on(0, 100), kind=0x18) + bytes((0xD0, 0)) + midi(3, 0x90, 72, 70)
    played += render(99, midi(0, 0xB0, 64, 127), midi(20, 0x80, 72, 0)) + reset + render(20)
    moved = render(200, midi(0, 0x90, 60, 100), line(20, 250, level, 118, 60), step(99, algorithm, 90))
    moved += value(gain, 90) + render(100, line(-180 % 256, 250, level, 118, 60), step(50, other, 190))
    moved += value(level, 150, 1) + value(level, 160) + value(algorithm, 45) + render(1)
    moved += render(250, midi(30, 0xB0, 7, 64), midi(60, 0xB0, 5, 30), line(5, 1, gain, 90, 40), midi(9, 0xC0, 3))
    moved += render(0, line(0, 9, level, 160, 40)) + render(99, line(0, 9, level, 160, 40), line(9, 90, level, 40, 200))
    asked = bytes((0xF0, 0x43, 0x20, 0x00, 0xF7))
    dumps = render(64, midi(0, 0x90, 57, 99), sysex(voice), sysex(asked)) + render(100) + render(98)
    wide = [0x30010000 | len(asked[1:-1]) << 16 | asked[1] << 8 | asked[2], asked[3] << 24]
    dumps += render(98, sysex(bytes((0xF0, 0x43, 0x10, 0x01, 0x06, 0x05, 0xF7))), packets(5, *wide)) + render(64) * 2
    states = look + bytes((9, 1)) + render(80, midi(0, 0x90, 72, 90)) + again + render(80) + prepare + bytes((2,))
    states += render(30, midi(5, 0x90, 36, 90)) + load + bytes((2, 0)) + b"{}" + look + bytes((240, 0))
    states += value(level, 90) + prepare + bytes((7,)) + render(40) + bytes((0xD6, 14, 0, 0, 0, 1, 0, 0))
    values = b"".join(
        value(place, step, at)
        for at, place in enumerate((gain, level, algorithm, other, 1, 2))
        for step in (90, 0, 247, *range(248, 255))
    )
    values += again + render(60, line(0, 50, level, 248, 90), line(0, 50, gain, 90, 249), on(0, 248), on(0, 90, 249))
    for given in (247, 0, 251, 252, 248):
        values += put(level, given) + look + level.to_bytes(2, "little")
    values += put(level, 160) + put(gain, 251) + render(99, midi(0, 0x90, 60, 90)) + render(98) + again
    dx1, dx7ii, system, tx802, memory = arranged
    # A key shift of the side A's, a split point of the DX7II's, its first receive channel and a voice of the TX802's.
    of = [change(0, 0x04, 29, 30), change(3, 0x19, 7, 60), change(3, 0x19, 66, 2)]
    of.append(bytes((0xF0, 0x43, 0x10, 0x1A, 16, 0, 5, 0xF7)))
    performed = render(64, midi(0, 0x90, 57, 99), sysex(dx1), sysex(of[0]), midi(21, 0x91, 64, 99), sysex(dx7ii))
    performed += render(64, sysex(of[1]), sysex(system), sysex(of[2]), midi(20, 0x90, 72, 99), sysex(tx802))
    performed += render(64, midi(30, 0xC0, 1), sysex(of[3]), sysex(memory), midi(31, 0x90, 48, 99))
    names = (b"8973PE", b"8973PM", b"8973S ", b"8952PE", b"8952PM", b"8952S ")
    formats = [b"\x01", b"\x02", *(b"\x7eLM  " + name for name in names)]
    asks = [sysex(request(0, *asked_for)) for asked_for in formats]
    # Few enough at once for the room that there is for them on their way to the main thread.
    for some in (asks[:4], asks[4:]):
        performed += render(20, *some) + render(70)
    performed += again + render(60, midi(0, 0x90, 60, 99))
    return {
        "notes.bin": bytes((3, 1, 0, 3)) + played,
        "lines.bin": bytes((1, 1, 0, 1)) + moved,
        "dumps.bin": bytes((2, 0, 0, 0)) + dumps,
        "states.bin": bytes((0, 2, 6, 4)) + states,
        "values.bin": bytes((1, 1, 0, 0)) + values,
        "performances.bin": bytes((2, 2, 0xE0, 1)) + performed,
    }


def further_state(numbers: Iterator[int]) -> dict:
    """A state of one part, played by nine operators, whose patch has nine with a graph and factors of their own, and a
    memory of a patch of which OP8 alone has other values than it starts with."""
    state = native_state.initial_state()
    state["settings"] |= {"part.count": 1, "graph.operators": 9}
    initial = {name: value for name, value in state["parts"][0].items() if name != native_state.DIGEST}

    def operators(last: int) -> dict:
        every = [member for operator in range(7, last + 1) for member in native_state.operator_members(operator)]
        return {member.name: native_state.random_value(numbers, member.kind) for member in every}

    factors = {edge.name: native_state.random_value(numbers, edge.kind) for edge in native_state.graph_members(9)}
    factors = {name: factor for name, factor in factors.items() if factor != 1 and next(numbers) % 3 == 0}
    graph = native_state.random_graph(numbers, 9) | {"graph.places": [[operator / 2, 1.5] for operator in range(4)]}
    values = initial | operators(9) | factors | graph | {"voice.algorithm": "user"}
    # OP7 as the document has an operator start: as OP2 does.
    seventh = {name.replace("op2", "op7"): value for name, value in initial.items() if name.startswith("voice.op2.")}
    eighth = {name: value for name, value in operators(8).items() if name.startswith("voice.op8.")}
    starts = {member.name: seventh[member.name] for member in native_state.operator_members(7)}
    return state | {
        "parts": [native_state.part(values, {})],
        "memory": [native_state.patch(initial | starts | eighth, {})],
    }


def random_state(numbers: Iterator[int]) -> dict:
    """A state of random values in three parts, as state_seeds says."""
    members = native_state.part_members()
    settings = {name: native_state.random_setting(numbers, written) for name, written, _ in native_state.settings()}
    settings["part.count"] = 3
    settings["later.setting"] = Raw("1.50E+1")
    # What a program change selected last for each part, the factors that edges have in some patches, and the graphs
    # that a user has drawn for some, each from draws of its own.
    programs, factors, graphs = splitmix64(6), splitmix64(7), splitmix64(8)
    parts = []
    memory = []
    for index in [0, 1, 2, 0, 1, 2]:
        values = {
            member.name: native_state.random_value(numbers, member.kind)
            for member in members
            if index != 1 or not member.name.startswith("supplement.")
        }
        values["part.program"] = [None, next(programs), next(programs) % 128][len(parts) % 3]
        values["voice.name"] = "".join(chr(next(numbers) % 128) for _ in range(7)) + '"\\\x7f'
        if index > 0:
            for operator in range(1, 7):
                offset = native_state.random_value(numbers, ("number", 0.0, 255.0)) - 128.0
                values[f"fractional_scaling.op{operator}.offset"] = offset
                levels = [native_state.random_value(numbers, ("number", 0.0, 255.0)) for _ in range(40)]
                values[f"fractional_scaling.op{operator}.levels"] = levels
            drawn = {edge.name: native_state.random_value(factors, edge.kind) for edge in native_state.graph_members()}
            values |= {name: factor for name, factor in drawn.items() if factor != 1 and next(factors) % 3}
        if next(graphs) % 3:
            values |= native_state.random_graph(graphs)
            if next(graphs) % 2:
                values["voice.algorithm"] = "user"
        later = {"part.later": [], "voice.later": Raw("-0"), "patch.later": {"b": Raw("1E2"), "a": [True, None]}}
        if len(parts) < 3:
            parts.append(native_state.part(values, later if index == 2 else {}))
        else:
            memory.append(native_state.patch(values, later if index == 2 else {}))
    system = {member.name: native_state.random_value(numbers, member.kind) for member in native_state.system_members()}

    def data(name: str, count: int) -> dict:
        largest = 256 if name.startswith("tx802") and count != 263 else 128
        return {"format": name, "data": bytes(next(numbers) % largest for _ in range(count)).hex()}

    performances = [data(name, count) for name, count in native_state.performance_formats().items()]
    performance = data("tx802", native_state.performance_formats()["tx802"]) | {"place": next(programs) % 64}
    setup = data("dx7s", native_state.setup_formats()["dx7s"])
    return {
        "format": "keptone-state",
        "version": 1,
        "settings": settings,
        "tuning": {
            "scale": scl_seeds()["equal.scl"].decode(),
            "keyboard_mapping": kbm_seeds()["twelve.kbm"].decode(),
            "later.tuning": "kept",
        },
        "system": system | {"system.later": Raw("0.10")},
        "parts": parts,
        "memory": memory,
        "performances": [*performances[1:], performances[0] | {"later.data": Raw("1E2")}],
        "performance": performance | {"later.place": {}},
        "setup": setup | {"later.setup": [Raw("-0")]},
        "later": {"kept": [Raw("1E2"), True, None, Raw("-0.0")], "nested": {"\u00e9": {}}},
    }


def theme_seeds() -> dict[str, bytes]:
    """The seeds of the theme target (docs/UI.md §6b): a file that says all of a theme, by random colours, some of which
    let something through, and random lengths; one that goes by a built-in theme and has a few things of its own; and
    one of the light variant of another, with members that no theme has at every level and a name of characters of
    several scripts and lengths."""

    numbers = splitmix64(17)

    def colour(codes: int = 3) -> str:
        """One of three codes, or of four, the last of them its opacity."""
        return "#" + "".join(f"{next(numbers) % 256:02X}" for _ in range(codes))

    def length() -> float:
        return next(numbers) % 257 / 4

    opaque = ("ground", "panel", "panel_raised", "field", "canvas", "rule", "text", "text_secondary", "accent")
    others = ("accent_ink", "edge", "bus", "node_carrier_fill", "node_modulator_fill", "node_carrier_border")
    more = ("node_modulator_border", "row_selected", "plot_fill")
    whole = {
        "format": 1,
        "name": "whole",
        "title": "All of It",
        "variant": "dark",
        "colors": {name: colour() for name in opaque}
        | {name: colour(4) for name in others + more}
        | {"operators": [colour() for _ in range(6)]},
        "geometry": {name: length() for name in ("radius", "node_radius", "stroke", "stroke_strong")},
        "type": {"ui": "Space Grotesk", "numerals": "DM Mono"},
        "style": {"labels": "as-written", "canvas": "dots", "numbers": "full", "meters": "dot"},
    }
    few = {"base": "city-night", "colors": {"accent": colour()}, "geometry": {"radius": 0}}
    light = {
        "base": "ideal-compute",
        "variant": "light",
        "name": "\u660e\u308b\u3044 \u00e9\U0001f600",
        "author": {"name": "nobody", "since": [2026, None, True]},
        "colors": {"operators": [colour(4) for _ in range(6)], "glow": colour(), "a/b~c": 1},
        "type": {"titles": "Manrope"},
        "style": {"canvas": "skyline", "shadows": []},
    }
    return {
        "whole.json": json.dumps(whole, indent=2).encode(),
        "few.json": json.dumps(few).encode(),
        "light.json": json.dumps(light, ensure_ascii=False, indent=1).encode(),
    }


def settings_seeds() -> dict[str, bytes]:
    """The seeds of the settings target (docs/DESIGN.md §7.6): a file in which every setting is other than without one,
    and one with wrong values and with what no setting has."""
    every = {
        "ui.theme": "ideal-compute",
        "ui.variant": "light",
        "ui.renderer": "cpu",
        "ui.frame_rate": 59.94,
        "ui.text.hinting": "slight",
        "ui.text.subpixel": "vrgb",
        "ui.language": "ja",
        "ui.scale": 1.25,
        "ui.size": [900, 600.5],
    }
    wrong = {
        "ui.theme": "",
        "ui.later": {"kept": [1, None, "\u00e9"]},
        "ui.frame_rate": -1,
        "ui.variant": "dim",
        "ui.text.hinting": "none",
        "ui.renderer": "gpu",
        "ui.language": "de",
        "ui.scale": "2",
        "ui.size": [1200, 0],
    }
    return {name: json.dumps(own, indent=2).encode() for name, own in (("every.json", every), ("wrong.json", wrong))}


def write_seeds(directory: Path, seeds: dict[str, bytes]) -> None:
    """Write seeds into a directory of their own."""
    directory.mkdir(parents=True, exist_ok=True)
    for name, content in seeds.items():
        (directory / name).write_bytes(content)
        print(f"wrote {directory.relative_to(ROOT) / name}, {len(content)} bytes")


if __name__ == "__main__":
    sys.exit(main())

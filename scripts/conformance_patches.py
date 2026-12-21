# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""The conformance patches of docs/MATH.md §16: native states, each the state that Keptone starts in with some of its
members changed, which `keptone-tools render` plays for the renders whose SHA-256 bench/baselines.toml holds.

    python3 scripts/conformance_patches.py

It writes conformance/patches/<name>.json through native_state.py, the same bytes each time. The patches are made up
here, none of them an instrument's factory voice. Between them they take chains, pairs, loops and six carriers, the
three models of the feedback below and above its onset, the envelopes' segments, rates and scalings, the pitch envelope,
the LFO's waves, delay and sync, the fixed mode and its detune, two parts at once, numbers beyond their scales and the
settings that choose a law, the scaling key that a pitch envelope holding still off its centre moves among them.
"""

import native_state

# Where the patches are written.
PATCHES = native_state.ROOT / "conformance" / "patches"


def written(value: object) -> object:
    """A value as the state writes it: an integer as a binary64, a switch, a choice's name or a binary64 as it is."""
    return float(value) if isinstance(value, int) and not isinstance(value, bool) else value


def operator(number: int, **members: object) -> dict:
    """An operator's members, by their names after `voice.opN.`, `eg_rates` and `eg_levels` giving its envelope's
    four."""
    changes = {}
    for name, value in members.items():
        if name in {"eg_rates", "eg_levels"}:
            kind = "rate" if name == "eg_rates" else "level"
            for step, each in enumerate(value, 1):
                changes[f"voice.op{number}.eg.{kind}.{step}"] = float(each)
        else:
            changes[f"voice.op{number}.{name}"] = written(value)
    return changes


def voice(name: str, **members: object) -> dict:
    """A voice's members other than its operators', by their names after `voice.`, `pitch_eg_rates` and
    `pitch_eg_levels` giving the pitch envelope's four, and its name, ten characters."""
    changes = {"voice.name": name.ljust(10)[:10]}
    for key, value in members.items():
        if key in {"pitch_eg_rates", "pitch_eg_levels"}:
            kind = "rate" if key == "pitch_eg_rates" else "level"
            for step, each in enumerate(value, 1):
                changes[f"voice.pitch_eg.{kind}.{step}"] = float(each)
        else:
            changes[f"voice.{key.replace('__', '.')}"] = written(value)
    return changes


def pair(**members: object) -> dict:
    """OP2 modulating OP1 on algorithm 1, a bright pair of envelopes, OP2 at twice OP1's frequency and sensitive to the
    velocity."""
    return (
        operator(1, output_level=99, eg_rates=(80, 55, 40, 62), eg_levels=(99, 88, 72, 0))
        | operator(
            2,
            output_level=82,
            coarse=2,
            detune=9,
            velocity_sensitivity=3,
            eg_rates=(92, 48, 35, 70),
            eg_levels=(99, 64, 45, 0),
        )
        | voice("PAIR", **members)
    )


def chain(algorithm: int, feedback: float, levels: dict[int, int], name: str) -> dict:
    """Every operator at an output level of its own on an algorithm at an FB, the envelopes alike."""
    changes = voice(name, algorithm=algorithm, feedback=feedback)
    for number, level in levels.items():
        changes |= operator(
            number, output_level=level, coarse=1 + number % 3, eg_rates=(85, 60, 45, 66), eg_levels=(99, 90, 80, 0)
        )
    return changes


def patches() -> dict[str, tuple[dict, list[dict]]]:
    """Every conformance patch: the settings that it changes and each part's members that it changes, the first part
    first; a second part, where it is given, is on."""
    feedback = chain(1, 7, {6: 95, 5: 78, 4: 72, 3: 99, 2: 70, 1: 90}, "FEEDBACK")
    return {
        "init": ({}, [{}]),
        "pair": ({}, [pair()]),
        "feedback": ({}, [feedback]),
        "loop3": ({}, [chain(4, 6, {6: 85, 5: 85, 4: 85, 3: 80, 2: 75, 1: 99}, "LOOP OF 3")]),
        "loop2": ({}, [chain(6, 6, {6: 86, 5: 86, 4: 80, 3: 99, 2: 75, 1: 99}, "LOOP OF 2")]),
        "envelope": (
            {},
            [
                voice(
                    "ENVELOPES", algorithm=32, feedback=3, lfo__wave="saw-down", lfo__speed=30, lfo__amplitude_depth=35
                )
                | operator(
                    1,
                    output_level=90,
                    rate_scaling=3,
                    break_point=39,
                    left_depth=40,
                    right_depth=60,
                    left_curve="-lin",
                    right_curve="+exp",
                    eg_rates=(99, 70, 40, 60),
                    eg_levels=(99, 80, 60, 0),
                )
                | operator(
                    2,
                    output_level=88,
                    rate_scaling=7,
                    amplitude_sensitivity=2,
                    eg_rates=(60, 50, 50, 50),
                    eg_levels=(75, 99, 50, 0),
                )
                | operator(3, output_level=86, eg_rates=(99, 99, 20, 40), eg_levels=(99, 0, 99, 0))
                | operator(
                    4,
                    output_level=84,
                    left_curve="-exp",
                    right_curve="+lin",
                    left_depth=70,
                    right_depth=25,
                    break_point=60,
                    eg_rates=(45.5, 33.25, 77.75, 50),
                    eg_levels=(99, 66.5, 33.25, 0),
                )
                | operator(5, output_level=82, eg_rates=(99, 0, 0, 80), eg_levels=(99, 99, 99, 0))
                | operator(
                    6,
                    output_level=80,
                    velocity_sensitivity=7,
                    amplitude_sensitivity=3,
                    eg_rates=(90, 60, 50, 70),
                    eg_levels=(90, 70, 60, 0),
                )
            ],
        ),
        "pitch_envelope": (
            {},
            [pair(pitch_eg_rates=(70, 55, 60, 45), pitch_eg_levels=(80, 30, 55, 65), oscillator_sync=False)],
        ),
        "lfo_triangle": (
            {},
            [
                pair(
                    lfo__wave="triangle",
                    lfo__speed=40,
                    lfo__delay=25,
                    lfo__pitch_depth=30,
                    lfo__amplitude_depth=20,
                    pitch_sensitivity=5,
                )
                | operator(1, amplitude_sensitivity=2)
                | operator(2, amplitude_sensitivity=1)
            ],
        ),
        "lfo_sine": (
            {},
            [pair(lfo__wave="sine", lfo__speed=70, lfo__pitch_depth=60, pitch_sensitivity=7, lfo__sync=False)],
        ),
        "lfo_sample_hold": (
            {"lfo.seed": 12345, "lfo.scope": "voice"},
            [
                pair(
                    lfo__wave="sample-hold",
                    lfo__speed=55,
                    lfo__pitch_depth=40,
                    lfo__amplitude_depth=50,
                    pitch_sensitivity=4,
                )
                | operator(1, amplitude_sensitivity=3)
            ],
        ),
        "fixed": (
            {"osc.fixed_detune": "symmetric"},
            [
                voice("FIXED", algorithm=5, lfo__wave="square", lfo__speed=25, lfo__pitch_depth=20, pitch_sensitivity=4)
                | operator(
                    1,
                    output_level=95,
                    mode="fixed",
                    coarse=2,
                    fine=30,
                    detune=3,
                    eg_rates=(90, 50, 40, 60),
                    eg_levels=(99, 80, 70, 0),
                )
                | operator(
                    2,
                    output_level=75,
                    mode="fixed",
                    coarse=3,
                    fine=0,
                    detune=11,
                    eg_rates=(95, 40, 30, 60),
                    eg_levels=(99, 60, 50, 0),
                )
                | operator(3, output_level=90, coarse=1, fine=50, eg_rates=(80, 50, 40, 60), eg_levels=(99, 80, 70, 0))
                | operator(4, output_level=70, coarse=4, eg_rates=(90, 50, 40, 60), eg_levels=(99, 70, 60, 0))
            ],
        ),
        "layered": (
            {"output.carrier_normalization": "count"},
            [
                pair(transpose=30) | {"part.note_shift": -5.0},
                chain(2, 5, {2: 85, 1: 99, 6: 70, 5: 80, 4: 75, 3: 99}, "LAYER") | {"part.note_shift": 7.0},
            ],
        ),
        "beyond": (
            {"feedback.max_substeps": 3},
            [
                voice(
                    "BEYOND",
                    algorithm=1,
                    feedback=9.5,
                    transpose=-10,
                    lfo__speed=130,
                    lfo__pitch_depth=120,
                    lfo__amplitude_depth=110,
                    pitch_sensitivity=9,
                    pitch_eg_rates=(110, 60, 50, 99),
                    pitch_eg_levels=(120, 50, 50, 50),
                )
                | operator(
                    6, output_level=104, amplitude_sensitivity=5, eg_rates=(104, 60, 50, 70), eg_levels=(99, 80, 70, 0)
                )
                | operator(5, output_level=-3, eg_rates=(90, 60, 50, 70), eg_levels=(99, 80, 70, 0))
                | operator(4, output_level=70, coarse=33.5, eg_rates=(90, 60, 50, 70), eg_levels=(99, 80, 70, 0))
                | operator(
                    3, output_level=99, velocity_sensitivity=9, eg_rates=(90, 60, 50, 70), eg_levels=(99, 80, 70, 0)
                )
                | operator(2, output_level=88, detune=16, eg_rates=(90, 60, 50, 70), eg_levels=(99, -3, 70, 0))
                | operator(1, output_level=99, eg_rates=(99, 60, 50, 70), eg_levels=(105, 80, 70, 0))
            ],
        ),
        "held_pitch": (
            {"scaling.key": "pitch", "scaling.rate_key": "level"},
            [
                pair(pitch_eg_levels=(62, 62, 62, 62))
                | operator(1, rate_scaling=6, break_point=50, right_depth=45, right_curve="+lin")
                | operator(2, rate_scaling=4)
            ],
        ),
        "swing": (
            {"scaling.key": "pitch", "scaling.rate_key": "level", "eg.rate_law": "exponential"},
            [
                pair(lfo__wave="sine", lfo__speed=60, lfo__pitch_depth=99, pitch_sensitivity=7)
                | operator(1, rate_scaling=7)
                | operator(2, rate_scaling=5)
            ],
        ),
    }


def state_of(settings: dict, parts: list[dict]) -> dict:
    """The state that Keptone starts in, with the settings and the parts' members changed so."""
    state = native_state.initial_state()
    state["settings"] |= settings
    for index, changes in enumerate(parts):
        values = {name: value for name, value in state["parts"][index].items() if name != native_state.DIGEST}
        values |= changes
        if index > 0:
            values["part.on"] = True
        state["parts"][index] = native_state.part(values, {})
    return state


def main() -> None:
    """Writes every patch."""
    PATCHES.mkdir(parents=True, exist_ok=True)
    for name, (settings, parts) in patches().items():
        path = PATCHES / f"{name}.json"
        path.write_bytes(native_state.write(state_of(settings, parts)))
        print(f"wrote {path.relative_to(native_state.ROOT)}, {path.stat().st_size} bytes")


if __name__ == "__main__":
    main()

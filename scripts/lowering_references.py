#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the amplitude modulation's lowering as a jet in time for
keptone-engine's tests.

    python3 scripts/lowering_references.py

Computes Delta T of docs/MATH.md §7.2 as a jet in time exactly at binary64 inputs, with
fractions and mpmath at 400 bits: its value, its slope and its curvature a sample from the
LFO's wave l, l' and l'', its fade w and w', and the controllers' depth c and the EG bias b
in their two evaluations of MATH §0.7 with their slopes, on a side of an instant: the depth
of the modulation, a = d w + c, held within the room that the bias leaves it, moving at a1'
before the corner at which its second evaluation meets that room and at a1' - a2' - b2' past
it, the side of that corner given. It checks
each slope and curvature against mpmath's derivatives of Delta T along l(t) = l + l't +
l''t^2/2 and the lines of w, c and b, central away from the corner and one-sided at it, taken
at the corner's exact fade. Beside each value it writes the bound of keptone-engine's error
that lowering_jet's documentation gives, first order in u = 2^-53, at the exact values. Its
inputs are drawn from SplitMix64 with a fixed seed, on the scales and beyond them, at the
corner, and where r is 0 or less, the controllers holding still or moving. It writes
crates/keptone-engine/tests/data/lowering.txt,
every number as the 16 hexadecimal digits of its binary64, so that the file is the same
every time.
"""

from collections.abc import Iterator
from fractions import Fraction
from itertools import chain
from pathlib import Path

import mpmath

import control_references as control
from binary64 import splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "lowering.txt"
SEED = 0x6C6F7765726A6574
RANDOM = 600
CORNERS = 150
# As many of each once more, whose controllers move.
MOVING = 300
MOVING_CORNERS = 150
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/lowering_references.py with mpmath; do not edit.
# Every number the binary64 bits in hexadecimal; each line's inputs, then the
# value, the slope and the curvature of Delta T, each as a double-double, then
# the bounds of their errors:
#   lowering A alpha AMD c c2 b b2 l l' l'' w w' c' c2' b' b2' past
#   where past is 1 where the depth lies past its room on the side, and 0 before it
"""

Exact = Fraction | mpmath.mpf


class Case:
    """The inputs of a jet: Delta T's scale's factors, the depth parameter, the
    controllers' depth and the bias in their two evaluations, the wave and the fade with
    their slopes, the slopes of the controllers' depth and of the bias, and the side of the
    corner, true past it."""

    def __init__(
        self,
        scale: tuple[float, float],
        depths: tuple[float, float, float],
        bias: tuple[float, float],
        laws: tuple[float, ...],
        slopes: tuple[float, ...] = (0.0, 0.0, 0.0, 0.0),
    ) -> None:
        self.maximum, self.alpha = scale
        self.parameter, self.first, self.second = depths
        self.bias, self.bias2 = bias
        self.wave, self.wave_slope, self.wave_curvature, self.fade, self.fade_slope = laws
        self.first_slope, self.second_slope, self.bias_slope, self.bias2_slope = slopes
        _, on_scale, room = held(self, Fraction(self.fade))
        self.past = on_scale >= room

    def inputs(self) -> list[float]:
        """Its inputs in the order of a line."""
        return [
            self.maximum,
            self.alpha,
            self.parameter,
            self.first,
            self.second,
            self.bias,
            self.bias2,
            self.wave,
            self.wave_slope,
            self.wave_curvature,
            self.fade,
            self.fade_slope,
            self.first_slope,
            self.second_slope,
            self.bias_slope,
            self.bias2_slope,
            float(self.past),
        ]

    def rise(self) -> Fraction:
        """How fast the depth's second evaluation goes toward the room."""
        d2 = control.depth(control.nearer(self.parameter))
        return d2 * Fraction(self.fade_slope) + Fraction(self.second_slope) + Fraction(self.bias2_slope)


def held(case: Case, fade: Exact) -> tuple[Fraction, Fraction, Fraction]:
    """The depth M that the operator's r takes at a fade, with the depth's second
    evaluation and the room: exactly, at the binary64 inputs."""
    d1, d2 = control.depth(case.parameter), control.depth(control.nearer(case.parameter))
    value = d1 * fade + Fraction(case.first)
    on_scale = d2 * fade + Fraction(case.second)
    limit = min(on_scale, control.SATURATION)
    value = limit + (value - on_scale)
    room = control.SATURATION - Fraction(case.bias2)
    return min(limit, room) + (value - limit), limit, room


def lowered(case: Case, t: mpmath.mpf, corner: Fraction | None = None) -> mpmath.mpf:
    """Delta T at t samples on, l, w, c and b moving on their lines, from the corner's exact
    fade where one is given."""
    fade = corner if corner is not None else Fraction(case.fade)
    ell = mpmath.mpf(case.wave) + mpmath.mpf(case.wave_slope) * t + mpmath.mpf(case.wave_curvature) * t * t / 2
    w = control.exact(fade) + mpmath.mpf(case.fade_slope) * t
    d1, d2 = control.exact(control.depth(case.parameter)), control.exact(control.depth(control.nearer(case.parameter)))
    value = d1 * w + mpmath.mpf(case.first) + mpmath.mpf(case.first_slope) * t
    on_scale = d2 * w + mpmath.mpf(case.second) + mpmath.mpf(case.second_slope) * t
    limit = min(on_scale, control.exact(control.SATURATION))
    value = limit + (value - on_scale)
    room = control.exact(control.SATURATION) - mpmath.mpf(case.bias2) - mpmath.mpf(case.bias2_slope) * t
    depth = min(limit, room) + (value - limit)
    r = 1 - mpmath.mpf(case.bias) - mpmath.mpf(case.bias_slope) * t - depth * (1 - ell) / 2
    scale = mpmath.mpf(case.maximum) / 8 * mpmath.mpf(case.alpha)
    return scale * -mpmath.log(r, 2)


def jet(case: Case, corner: Fraction | None = None) -> tuple[list[Exact], dict[str, Exact]]:
    """Delta T's value, slope and curvature by their laws, and the quantities that their
    bounds take."""
    fade = corner if corner is not None else Fraction(case.fade)
    depth, on_scale, room = held(case, fade)
    half = (1 - Fraction(case.wave)) / 2
    r = 1 - Fraction(case.bias) - depth * half
    scale = Fraction(case.maximum) / 8 * Fraction(case.alpha)
    parts = {"depth": depth, "room": room, "half": half, "r": r, "scale": scale, "on_scale": on_scale}
    if scale == 0:
        return [Fraction(0), Fraction(0), Fraction(0)], parts
    if r <= 0:
        return [control.LARGEST if scale > 0 else -control.LARGEST, Fraction(0), Fraction(0)], parts
    d1, d2 = control.depth(case.parameter), control.depth(control.nearer(case.parameter))
    first_rate = d1 * Fraction(case.fade_slope) + Fraction(case.first_slope)
    second_rate = d2 * Fraction(case.fade_slope) + Fraction(case.second_slope)
    moving = first_rate - second_rate - Fraction(case.bias2_slope) if case.past else first_rate
    partial = depth * Fraction(case.wave_slope) / 2 - moving * half
    slope = partial - Fraction(case.bias_slope)
    curvature = moving * Fraction(case.wave_slope) + depth * Fraction(case.wave_curvature) / 2
    value = control.exact(scale) * -mpmath.log(control.exact(r), 2)
    logarithmic = control.exact(scale) / mpmath.log(2)
    first, second = control.exact(slope) / control.exact(r), control.exact(curvature) / control.exact(r)
    parts.update(
        {
            "first_rate": first_rate,
            "second_rate": second_rate,
            "moving": moving,
            "partial": partial,
            "slope_r": slope,
            "curvature_r": curvature,
            "first": first,
            "second": second,
            "logarithmic": logarithmic,
        }
    )
    return [value, -logarithmic * first, -logarithmic * (second - first * first)], parts


def bounds(case: Case, values: list[Exact], parts: dict[str, Exact]) -> list[mpmath.mpf]:
    """The bounds of keptone-engine's error that lowering_jet documents, first order in u
    at the exact values."""
    u = control.ulps()
    a = abs
    e = control.exact
    if parts["scale"] == 0 or parts["r"] <= 0 or "first" not in parts:
        return [mpmath.mpf(0)] * 3
    _, _, a_error, a2_error = control.modulation(case.parameter, case.fade, case.first, case.second)
    depth, room, half, r = e(parts["depth"]), e(parts["room"]), e(parts["half"]), e(parts["r"])
    difference = e(parts["depth"]) - min(e(parts["on_scale"]), room)
    depth_error = a_error + a2_error + u * (a(room) + a(difference) + a(depth))
    half_error = u * a(half)
    one = 1 - mpmath.mpf(case.bias)
    r_error = a(half) * depth_error + a(depth) * half_error + u * a(one) + u * a(r)
    d1_error = control.depth_error(case.parameter)
    d2_error = control.depth_error(control.nearer(case.parameter))
    first_rate, second_rate, moving = e(parts["first_rate"]), e(parts["second_rate"]), e(parts["moving"])
    moving_error = a(case.fade_slope) * d1_error + u * a(first_rate)
    if case.past:
        moving_error += a(case.fade_slope) * d2_error + u * a(second_rate)
        moving_error += u * a(first_rate - second_rate) + u * a(moving)
    t1, t2 = depth * case.wave_slope / 2, moving * half
    slope_r = e(parts["slope_r"])
    slope_error = (
        u * a(t1)
        + a(case.wave_slope) * depth_error / 2
        + u * a(t2)
        + a(half) * moving_error
        + a(moving) * half_error
        + u * a(e(parts["partial"]))
        + u * a(slope_r)
    )
    t3, t4 = moving * case.wave_slope, depth * case.wave_curvature / 2
    curvature_r = e(parts["curvature_r"])
    curvature_error = (
        u * a(t3)
        + a(case.wave_slope) * moving_error
        + u * a(t4)
        + a(case.wave_curvature) * depth_error / 2
        + u * a(curvature_r)
    )
    first, second = parts["first"], parts["second"]
    first_error = slope_error / a(r) + a(first) * r_error / a(r) + u * a(first)
    second_error = curvature_error / a(r) + a(second) * r_error / a(r) + u * a(second)
    logarithmic = parts["logarithmic"]
    logarithmic_error = mpmath.mpf("2.5") * u * a(logarithmic)
    value_error = mpmath.mpf("3.62") * u * a(values[0]) + a(logarithmic) * r_error / a(r)
    slope = values[1]
    slope_bound = a(logarithmic) * first_error + logarithmic_error * a(first) + u * a(slope)
    inner = second - first * first
    inner_error = second_error + 2 * a(first) * first_error + u * (a(first * first) + a(inner))
    curvature_bound = a(logarithmic) * inner_error + logarithmic_error * a(inner) + u * a(values[2])
    return [value_error, slope_bound, curvature_bound]


def checked(case: Case, values: list[Exact], parts: dict[str, Exact], corner: Fraction | None) -> None:
    """The slope and the curvature against mpmath's derivatives of Delta T along the
    lines, one-sided at the corner's exact fade, and at a drawn fade at which the depth's
    second evaluation meets the room itself, on the side given: after the instant where the
    depth goes toward its room and the side is the one past it, or neither, and before it
    where one of the two is so."""
    if values[1] == 0 and values[2] == 0:
        return
    if (corner is not None or parts["on_scale"] == parts["room"]) and case.rise():
        direction = 1 if (case.rise() > 0) == case.past else -1
    else:
        direction = 0
    function = (lambda t: lowered(case, t, corner)) if corner is not None else (lambda t: lowered(case, t))
    slope = mpmath.diff(function, 0, 1, direction=direction)
    curvature = mpmath.diff(function, 0, 2, direction=direction)
    exact_values, _ = jet(case, corner)
    for derivative, law in ((slope, exact_values[1]), (curvature, exact_values[2])):
        scale = max(abs(control.exact(law)), mpmath.mpf(1))
        if abs(derivative - control.exact(law)) > mpmath.mpf(10) ** -40 * scale:
            raise ValueError(f"the law and mpmath's derivative differ: {law} {derivative}")


def draw_case(randoms: Iterator[int], *, moves: bool = False) -> Case:
    """A case drawn on the scales and beyond them, whose controllers hold still or move."""
    pick = control.pick
    maximum = pick(
        randoms,
        [lambda: 2048.0, lambda: 2048.0, lambda: 1000.0, lambda: -2048.0, lambda: uniform(randoms, -4096.0, 4096.0)],
    )
    alpha = pick(
        randoms, [lambda: 66 / 255, lambda: 109 / 255, lambda: 1.0, lambda: 1.0, lambda: uniform(randoms, -2.0, 3.0)]
    )
    parameter = control.parameter(randoms, 99)
    parameter = min(max(parameter, -200.0), 400.0)
    second = pick(randoms, [lambda: 0.0, lambda: uniform(randoms, 0.0, 255 / 256)])
    first = pick(randoms, [lambda: second, lambda: second, lambda: second + uniform(randoms, -0.5, 1.0)])
    bias2 = pick(randoms, [lambda: 0.0, lambda: uniform(randoms, 0.0, 255 / 256)])
    bias = pick(randoms, [lambda: bias2, lambda: bias2, lambda: bias2 + uniform(randoms, -0.3, 0.3)])
    wave = pick(randoms, [lambda: -1.0, lambda: 1.0, lambda: uniform(randoms, -1.0, 1.0)])
    wave_slope = pick(randoms, [lambda: 0.0, lambda: uniform(randoms, -0.05, 0.05)])
    wave_curvature = pick(randoms, [lambda: 0.0, lambda: uniform(randoms, -0.01, 0.01)])
    fade = pick(randoms, [lambda: 1.0, lambda: uniform(randoms, 0.0, 1.0)])
    fade_slope = pick(randoms, [lambda: 0.0, lambda: 1.0 / uniform(randoms, 2.0, 1e5)])
    slopes = [0.0, 0.0, 0.0, 0.0]
    if moves:
        # Of the depth and of the bias, the two evaluations' one slope or two; a bias whose
        # second evaluation is 0, its least, holds still there.
        for place in (0, 2) if bias2 else (0,):
            slope = pick(randoms, [lambda: 0.0, lambda: uniform(randoms, -0.02, 0.02)])
            slopes[place + 1] = slope
            slopes[place] = pick(randoms, [lambda: slope, lambda: slope, lambda: 1.5 * slope])  # noqa: B023
    return Case(
        (maximum, alpha),
        (parameter, first, second),
        (bias, bias2),
        (wave, wave_slope, wave_curvature, fade, fade_slope),
        tuple(slopes),
    )


def cases(
    randoms: Iterator[int], count: int, at_corners: int, *, moves: bool
) -> Iterator[tuple[Case, Fraction | None]]:
    """So many drawn cases, and so many at the corner of the depth, at its binary64 fade with
    the side drawn, each checked at the corner's exact fade."""
    drawn = 0
    while drawn < count:
        case = draw_case(randoms, moves=moves)
        _, parts = jet(case)
        if parts["r"] <= 0 and next(randoms) % 8:
            continue
        drawn += 1
        yield case, None
    corners = 0
    while corners < at_corners:
        case = draw_case(randoms, moves=moves)
        d2 = control.depth(control.nearer(case.parameter))
        room = control.SATURATION - Fraction(case.bias2)
        if d2 <= 0:
            continue
        exact_fade = (room - Fraction(case.second)) / d2
        if not 0 < exact_fade < 1 or (case.rise() == 0 if moves else case.fade_slope == 0):
            continue
        case.fade = float(exact_fade)
        case.past = next(randoms) % 2 == 1
        _, parts = jet(case)
        if parts["r"] <= 0:
            continue
        corners += 1
        yield case, exact_fade


def main() -> None:
    """Writes the file."""
    mpmath.mp.prec = 400
    randoms = splitmix64(SEED)
    out = [HEADER.rstrip("\n")]
    still = cases(randoms, RANDOM, CORNERS, moves=False)
    for case, corner in chain(still, cases(randoms, MOVING, MOVING_CORNERS, moves=True)):
        values, parts = jet(case)
        checked(case, values, parts, corner)
        errors = control.errors(*bounds(case, values, parts))
        numbers = case.inputs()
        for value in values:
            numbers += control.double_double(value)
        out.append(control.words("lowering", numbers + errors))
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

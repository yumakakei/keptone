#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the spreading of the output's kernel for keptone-math: its polynomials, and the filter that undoes it.

    python3 scripts/spreading.py

A value at any instant is spread onto a grid of quarters of a host sample by phi(s) = I0(43 sqrt(1 - (s/8)^2))/I0(43),
s the distance in steps of the grid, 0 from 8 steps on (docs/MATH.md section 12.9). This writes

  the polynomials of degree 15 that give phi at the 16 points of the grid about an instant, in u from -1 to 1 as the
  instant goes from one point to the next: phi's Chebyshev series there, cut, within 2^-62 of phi;
  the filter of 14 steps either side whose response is 1/phi's within the band, up to an eighth of the grid's rate:
  the Chebyshev series of that quotient in cos 2 pi nu, cut, within 2^-62 of it relatively, each tap as two binary64.

It checks both bounds, that the filter and the spreading together let through no more than all of any frequency, that
the spreading's response at the band's frequencies moved by any multiple of the grid's rate lies within 2^-58 of its
response within the band, and that what the output's window, of beta 36, leaks past its main lobe lies within 2^-54.
Every number is the binary64 nearest to its value at 60 digits. It writes crates/keptone-math/src/spreading.rs, the
same every time.
"""

from collections.abc import Callable
from pathlib import Path

import mpmath

import panel_rule

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "src" / "spreading.rs"
POINTS, WIDTH, SHAPE, DEGREE, STEPS = 4, 16, 43, 15, 14
WINDOW = 36
DIGITS = 60

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/spreading.py with mpmath; do not edit.

//! The spreading of the output's kernel, as [`crate::kernel`] takes it: the
//! polynomials that give a value's weights at the grid's points about it, and
//! the filter that undoes the spreading within the band, every number the
//! binary64 nearest to its value.
"""


def phi(s: mpmath.mpf) -> mpmath.mpf:
    """The spreading at a distance of s steps."""
    inside = 1 - (2 * s / WIDTH) ** 2
    if inside < 0:
        return mpmath.mpf(0)
    return mpmath.besseli(0, SHAPE * mpmath.sqrt(inside)) / mpmath.besseli(0, SHAPE)


def transform(nu: mpmath.mpf) -> mpmath.mpf:
    """Its response at nu cycles a step."""
    square = SHAPE**2 - (mpmath.pi * WIDTH * nu) ** 2
    root = mpmath.sqrt(abs(square))
    shape = mpmath.sinh(root) if square > 0 else mpmath.sin(root)
    return WIDTH * (shape / root if root else 1) / mpmath.besseli(0, SHAPE)


def chebyshev(function: Callable[[mpmath.mpf], mpmath.mpf], count: int) -> list[mpmath.mpf]:
    """The Chebyshev coefficients of a function on [-1, 1], by its values at so many of the polynomials' roots."""
    angles = [mpmath.pi * (k + mpmath.mpf(1) / 2) / count for k in range(count)]
    values = [function(mpmath.cos(angle)) for angle in angles]
    series = [
        2 * mpmath.fsum(value * mpmath.cos(j * angle) for value, angle in zip(values, angles, strict=True)) / count
        for j in range(count)
    ]
    series[0] /= 2
    return series


def polynomial(series: list[mpmath.mpf]) -> list[mpmath.mpf]:
    """The coefficients in powers of u of a sum of Chebyshev polynomials."""
    below, here = [mpmath.mpf(1)], [mpmath.mpf(0), mpmath.mpf(1)]
    out = [mpmath.mpf(0)] * len(series)
    for k, coefficient in enumerate(series):
        polynomials = below if k == 0 else here
        for power, value in enumerate(polynomials):
            out[power] += coefficient * value
        if k > 0:
            doubled = [mpmath.mpf(0)] + [2 * value for value in here]
            for power, value in enumerate(below):
                doubled[power] -= value
            below, here = here, doubled
    return out


def spread() -> list[list[mpmath.mpf]]:
    """For each of the grid's points about an instant, its polynomial's coefficients from the constant up."""
    rows = []
    for point in range(WIDTH):
        series = chebyshev(lambda u, point=point: phi(point + 1 - WIDTH // 2 - (u + 1) / 2), 40)
        if mpmath.fsum(abs(c) for c in series[DEGREE + 1 :]) > mpmath.mpf(2) ** -62:
            raise ValueError(f"point {point}: the polynomial's degree is too low")
        rows.append(polynomial(series[: DEGREE + 1]))
    return rows


def undoing() -> list[mpmath.mpf]:
    """The filter's taps at 0 to 14 steps either side."""
    # In x = cos 2 pi nu the band is [low, 1]; the cut series is a polynomial of degree 14 in x, and so a sum of
    # cosines of 0 to 14 times 2 pi nu, whose coefficients its values at 32 angles give exactly.
    band = mpmath.mpf(1) / (2 * POINTS)
    low = mpmath.cos(2 * mpmath.pi * band)

    def quotient(u: mpmath.mpf) -> mpmath.mpf:
        return 1 / transform(mpmath.acos(low + (u + 1) / 2 * (1 - low)) / (2 * mpmath.pi))

    series = polynomial(chebyshev(quotient, 60)[: STEPS + 1])
    count = 32
    angles = [mpmath.pi * (k + mpmath.mpf(1) / 2) / count for k in range(count)]
    values = [mpmath.polyval(series[::-1], (mpmath.cos(angle) - low) / (1 - low) * 2 - 1) for angle in angles]
    taps = [
        mpmath.fsum(value * mpmath.cos(j * angle) for value, angle in zip(values, angles, strict=True)) / count
        for j in range(STEPS + 1)
    ]
    for k in range(401):
        nu = mpmath.mpf(k) / 800
        response = taps[0] + 2 * mpmath.fsum(taps[j] * mpmath.cos(2 * mpmath.pi * j * nu) for j in range(1, STEPS + 1))
        both = transform(nu) * response
        least = mpmath.mpf(2) ** -62
        if abs(both) > 1 + least or (nu <= band and abs(both - 1) > least):
            raise ValueError(f"the filter does not undo the spreading at {nu}")
    return taps


def check_leaks() -> None:
    """Checks what the spreading lets through about the grid's rate, and what the window does past its main lobe."""
    # Past the main lobe the response lies below an envelope that falls with the frequency.
    for k in range(101):
        nu = mpmath.mpf(k) / (100 * 2 * POINTS)
        for image in (1 - nu, 1 + nu, 2 - nu):
            past = mpmath.sqrt((mpmath.pi * WIDTH * image) ** 2 - SHAPE**2)
            if WIDTH / past / mpmath.besseli(0, SHAPE) > mpmath.mpf(2) ** -58 * transform(nu):
                raise ValueError(f"the image of {nu} at {image} is too large")
    # From the main lobe's edge on the leak is an alternating sum of lobes that fall, and so largest there.
    leak = (mpmath.besseli(0, WINDOW) - mpmath.struvel(0, WINDOW)) / (2 * mpmath.besseli(0, WINDOW))
    if leak > mpmath.mpf(2) ** -54:
        raise ValueError("the window leaks")


def render() -> str:
    """The Rust source."""
    lines = [HEADER]

    def bits(value: mpmath.mpf) -> str:
        return f"f64::from_bits(0x{panel_rule.bits(panel_rule.nearest(value))})"

    rows = spread()
    for power in range(DEGREE + 1):
        for before, after in zip(rows, reversed(rows), strict=True):
            if panel_rule.nearest(before[power]) != panel_rule.nearest((-1) ** power * after[power]):
                raise ValueError("phi is not even")
    lines.append("/// For each power of u from 0 up, its coefficient at each of the first 8 of the 16 points of the")
    lines.append("/// grid. At the last one it is that at the first, of the other sign where the power is odd, and")
    lines.append("/// so on.")
    lines.append(f"pub(crate) static SPREAD: [[f64; {WIDTH // 2}]; {DEGREE + 1}] = [")
    for power in range(DEGREE + 1):
        lines.append("    [")
        lines.extend(f"        {bits(row[power])}," for row in rows[: WIDTH // 2])
        lines.append("    ],")
    lines.extend(["];", ""])
    lines.append("/// The taps of the filter that undoes the spreading, at 0 to 14 steps either side, each as")
    lines.append("/// the binary64 nearest to it and the one nearest to the rest.")
    lines.append(f"pub(crate) static UNDOING: [(f64, f64); {STEPS + 1}] = [")
    for tap in undoing():
        high = panel_rule.nearest(tap)
        lines.append("    (")
        lines.append(f"        {bits(tap)},")
        lines.append(f"        {bits(tap - mpmath.mpf(high))},")
        lines.append("    ),")
    lines.append("];")
    return "\n".join(lines) + "\n"


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = DIGITS
    check_leaks()
    OUTPUT.write_text(render(), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the polynomial by which keptone-render codes light as sRGB does.

    python3 scripts/srgb_curve.py

Writes crates/keptone-render/src/curve.rs: a polynomial of degree four in the
light's eighth root for sRGB's curve above its line, 1.055 x^(1/2.4) - 0.055 from
x = 0.0031308 to 1, by Chebyshev's nodes, its coefficients rounded to binary32,
and how far it lies from the curve at the furthest, in the display's codes.
"""

import struct
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-render" / "src" / "curve.rs"
mpmath.mp.dps = 40

HEADER = """\
// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/srgb_curve.py; do not edit it by hand.

//! sRGB's curve above its line as a polynomial in the light's eighth root.
"""


def curve(root: mpmath.mpf) -> mpmath.mpf:
    """The code that sRGB gives a light, as a share of the largest, by the light's eighth root."""
    return mpmath.mpf("1.055") * root ** (8 / mpmath.mpf("2.4")) - mpmath.mpf("0.055")


def bits(value: mpmath.mpf) -> int:
    """The bits of the binary32 nearest a number."""
    return int(struct.unpack("<I", struct.pack("<f", float(value)))[0])


def single(value: mpmath.mpf) -> float:
    """The binary32 nearest a number."""
    return float(struct.unpack("<f", struct.pack("<f", float(value)))[0])


def main() -> None:
    """Fit the polynomial and write it."""
    ends = [mpmath.mpf("0.0031308") ** (mpmath.mpf(1) / 8), mpmath.mpf(1)]
    exact = mpmath.chebyfit(curve, ends, 5)
    rounded = [single(c) for c in exact]
    steps = 4000
    places = [ends[0] + (ends[1] - ends[0]) * n / steps for n in range(steps + 1)]
    furthest = max(abs(mpmath.polyval([mpmath.mpf(c) for c in rounded], x) - curve(x)) for x in places) * 255
    bound = mpmath.nstr(furthest * mpmath.mpf("1.01"), 2)
    lines = [
        f"/// From the constant on; from the curve it lies {bound} of a code at the furthest.",
        "pub(crate) const CURVE: [f32; 5] = [",
        *(f"    f32::from_bits(0x{bits(c) >> 16:04x}_{bits(c) & 0xFFFF:04x}), // {c:.9g}" for c in reversed(rounded)),
        "];",
    ]
    OUTPUT.write_text(HEADER + "\n" + "\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the rule of the output's panels for keptone-math: 32 Gauss-Legendre nodes on [0, 1] and what goes with them.

    python3 scripts/panel_rule.py

The nodes are the roots of the Legendre polynomial P_32 moved from [-1, 1] to [0, 1], each as two binary64, and the
weights the integrals over [0, 1] of the polynomials of degree 31 that are 1 at one node and 0 at the others
(docs/MATH.md section 12.9).

They are those of scripts/gauss_legendre.py's method for n = 32, every number the binary64 nearest to its value at 120
digits. It writes crates/keptone-math/src/panel_rule.rs, the same every time.
"""

from pathlib import Path

import mpmath

import gauss_legendre

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "src" / "panel_rule.rs"
N = 32
DIGITS = 120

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
// Written by scripts/panel_rule.py with mpmath; do not edit.

//! The rule of the output's panels, as [`crate::panel`] takes it: the 32
//! Gauss\u2013Legendre nodes on [0, 1] and their weights, every one the binary64
//! nearest to its value.
"""


def render() -> str:
    """The Rust source."""
    pairs = gauss_legendre.rule(N)
    gauss_legendre.check(N, pairs)
    nodes, weights = [x for x, _ in pairs], [w for _, w in pairs]
    lines = [HEADER]

    def vector(name: str, doc: str, values: list[mpmath.mpf]) -> None:
        lines.append(doc)
        lines.append(f"pub(crate) static {name}: [f64; {N}] = [")
        lines.extend(f"    f64::from_bits(0x{gauss_legendre.bits(gauss_legendre.nearest(x))})," for x in values)
        lines.extend(["];", ""])

    vector("NODES", "/// The nodes on [0, 1], ascending.", nodes)
    left = [x - mpmath.mpf(gauss_legendre.nearest(x)) for x in nodes]
    vector("RESTS", "/// What the binary64 of each node leaves of it.", left)
    vector("WEIGHTS", "/// The weights, whose exact values sum to 1.", weights)
    return "\n".join(lines).rstrip("\n") + "\n"


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = DIGITS
    OUTPUT.write_text(render(), encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# General Public License, version 3 or any later version
# (LICENSES/GPL-3.0-or-later.txt).
"""Write the references of the decimators' elliptic halfbands for keptone-math's tests.

    python3 scripts/halfband_references.py

A stage that passes [0, p] cycles per input sample and stops [1/2 - p, 1/2] has the selectivity k = tan^2 pi p,
the nome q = e^(-pi K(k')/K(k)), and for an attenuation of A decibels the order N, the least odd number, at least
3, for which 4 q^(N/2)/(1 + 4 q^(N/2)) <= 10^(-A/10) (docs/MATH.md §11.2). This script computes q as
exp(-pi AGM(1, k')/AGM(1, k)) at 100 digits from the exact k of each binary64 p -- special points down to 2^-1074
and up to just below 1/4, the passbands of the defaults' last stages, the 600 transitions of MATH §11.2's sweep,
and random ones -- checked against mpmath's qfrom at 300 digits, whose own form cancels as k falls, so that at 60
digits it errs by 10^-11 at p = 2^-46; and N exactly from those nomes for attenuations from 10^-3 to 10^6 dB. It
writes crates/keptone-math/tests/data/halfband.txt: lines "nome", or "sweep" for MATH's sweep, with p and q as a
double-double, and lines "order" with p, A, N in decimal and the relative distance of the bound
2(log2 e - 2 - log2(1 - e))/log2 q from the nearest odd number, every binary64 in hexadecimal.
"""

import sys
from pathlib import Path

import mpmath

from binary64 import binades, double_double, line, splitmix64, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "tests" / "data" / "halfband.txt"
ATTENUATIONS = (1e-3, 0.5, 20.0, 60.0, 100.0, 150.0, 170.0, 200.0, 300.0, 1000.0, 1e4, 1e6)

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Written by scripts/halfband_references.py with mpmath; do not edit.
# nome or sweep, p, q (high, low); order, p, A, N (decimal), the bound's relative distance from the nearest odd number:
# binary64 bits in hexadecimal.
"""


def passbands() -> list[float]:
    """The passbands of the references: special points, the defaults' last stages and random ones."""
    out = [2.0**-j for j in range(3, 61)] + [1e-100, 1e-150, 1e-160, 1e-200, 1e-300, 2.0**-1074]
    out += [0.25 - 2.0**-j for j in range(3, 56)]
    out += [19845.0 / 88200.0, 20000.0 / 96000.0, 20000.0 / 192000.0, 20000.0 / 384000.0]
    randoms = splitmix64(0x68616C66)
    out += [uniform(randoms, 0.0, 0.25) for _ in range(200)]
    out += [abs(binades(randoms, -60, -3)) for _ in range(200)]
    return [p for p in out if 0.0 < p < 0.25]


def sweep() -> list[float]:
    """The passbands of MATH 11.2's 600 transitions, log-spaced from 1e-12 to 0.25 and linear to 0.4999."""
    deltas = [10 ** (-12 + 11.4 * i / 299) for i in range(300)] + [0.25 + 0.2499 * i / 299 for i in range(300)]
    return [(0.5 - d) / 2 for d in deltas]


def nome(p: float) -> mpmath.mpf:
    """q = exp(-pi AGM(1, k')/AGM(1, k)) from the exact k = tan^2 pi p and k' = sqrt(1 - k^2), at 100 digits, of
    which 1 - k^2 cancels at most 17 just below p = 1/4."""
    with mpmath.workdps(100):
        k = mpmath.tan(mpmath.pi * mpmath.mpf(p)) ** 2
        return +mpmath.exp(-mpmath.pi * mpmath.agm(1, mpmath.sqrt(1 - k * k)) / mpmath.agm(1, k))


def check(ps: list[float]) -> None:
    """The nomes against mpmath's qfrom at 300 digits."""
    for p in ps:
        with mpmath.workdps(300):
            exact = mpmath.qfrom(k=mpmath.tan(mpmath.pi * mpmath.mpf(p)) ** 2)
        error = abs(nome(p) / exact - 1) if exact != 0 else abs(nome(p))
        if error > mpmath.mpf(10) ** -60:
            raise ValueError(f"the nome at p = {p} errs by {error} from qfrom's")


def order(q: mpmath.mpf, attenuation: float) -> tuple[int, mpmath.mpf]:
    """The least odd N >= 3 of the condition, and the bound's relative distance from the nearest odd number."""
    epsilon = mpmath.power(10, -mpmath.mpf(attenuation) / 10)
    bound = 2 * (mpmath.log(epsilon, 2) - 2 - mpmath.log(1 - epsilon, 2)) / mpmath.log(q, 2)
    n = max(3, int(mpmath.ceil(bound)))
    if n % 2 == 0:
        n += 1
    nearest = 2 * mpmath.floor((bound - 1) / 2 + mpmath.mpf(1) / 2) + 1
    return n, abs(bound - nearest) / abs(bound) if bound != 0 else mpmath.mpf(1)


def main() -> int:
    """Write the references."""
    mpmath.mp.dps = 60
    lines = []
    ps = passbands()
    check([2.0**-3, 2.0**-46, 1e-100, 0.25 - 2.0**-20, 0.25 - 2.0**-55, 19845.0 / 88200.0])
    nomes = {}
    for kind, values in (("nome", ps), ("sweep", sweep())):
        for p in values:
            q = nome(p)
            nomes[p] = q
            lines.append(f"{kind} " + line([p, *double_double(q)]))
    chosen = [2.0**-3, 2.0**-10, 2.0**-40, 0.25 - 2.0**-20, 0.25 - 2.0**-50]
    chosen += [19845.0 / 88200.0, 20000.0 / 96000.0, 20000.0 / 192000.0, 20000.0 / 384000.0]
    chosen += ps[-400::40]
    for p in chosen:
        q = nomes[p] if p in nomes else nome(p)
        for a in ATTENUATIONS:
            n, distance = order(q, a)
            hexadecimal = line([p, a]).split(" ")
            lines.append(f"order {hexadecimal[0]} {hexadecimal[1]} {n} {line([float(distance)])}")
    OUTPUT.write_text(HEADER + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {len(lines)} references to {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

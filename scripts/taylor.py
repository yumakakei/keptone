#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the coefficients of keptone-math's two Taylor polynomials, and pi as the sum of two binary64.

    python3 scripts/taylor.py

Writes crates/keptone-math/src/coefficients.rs: every coefficient, rounded to
binary64, as its bits, with its hexadecimal value beside it, and each
polynomial's bound in its documentation. The bound is of the polynomial as it
is, its coefficients rounded: what each rounding moves it by at the interval's
end, and the first term that it leaves out, which is more than the rest of an
alternating series whose terms fall, over the least value on the interval
(docs/MATH.md §9.4, §12.2).
"""

import struct
import sys
from pathlib import Path

import mpmath

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-math" / "src" / "coefficients.rs"
mpmath.mp.prec = 300

HEADER = """\
// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/taylor.py; do not edit.

//! The coefficients of the Taylor polynomials in binary64, a leading one that has to be
//! more exact the sum of two, with an upper bound of each polynomial's relative error over
//! its interval, its coefficients as they are; and π as the sum of two.
"""


def constant(name: str, value: float, doc: str) -> list[str]:
    """A documented binary64 constant, its bits grouped as rustfmt keeps them."""
    digits = f"{struct.unpack('>Q', struct.pack('>d', value))[0]:016x}"
    bits = "0x" + "_".join(digits[i : i + 4] for i in range(0, 16, 4))
    mantissa, exponent = value.hex().split("p")
    shown = f"{mantissa.rstrip('0').rstrip('.')}p{int(exponent)}"
    return [f"/// {doc}", f"pub(crate) const {name}: f64 = f64::from_bits({bits}); // {shown}"]


def pair(name: str, value: mpmath.mpf, what: str) -> tuple[list[str], mpmath.mpf]:
    """A number as the sum of two binary64, and that sum."""
    high = float(value)
    low = float(value - high)
    lines = constant(f"{name}_HI", high, f"{what}, high part.") + constant(f"{name}_LO", low, f"{what}, low part.")
    return lines, mpmath.mpf(high) + low


def polynomial(name: str, what: str, terms: dict[int, mpmath.mpf], left: mpmath.mpf, least: mpmath.mpf) -> list[str]:
    """A polynomial's constants from its coefficients by power, each with its power of the interval's end; `left` is
    the first term left out there, `least` the function's least value. A coefficient of power 0 is the sum of two."""
    lines, off = [], left
    for power, (value, end) in terms.items():
        doc = f"The coefficient of power {power}"
        if power == 0:
            written, held = pair(f"{name}_0", value, doc)
        else:
            written, held = constant(f"{name}_{power}", float(value), f"{doc}."), mpmath.mpf(float(value))
        lines += written
        off += abs(held - value) * end
    mantissa, exponent = mpmath.nstr(off / least * mpmath.mpf("1.01"), 3).split("e")
    return [f"// {what}.", f"// Relative error ≤ {mantissa}e{int(exponent)}.", *lines, ""]


def main() -> int:
    """Write the module."""
    pi = +mpmath.pi
    end = mpmath.mpf(2) ** -6
    terms = {2 * k: ((-1) ** k * pi ** (2 * k) / mpmath.factorial(2 * k + 1), end ** (2 * k)) for k in range(1, 7)}
    left = pi**14 / mpmath.factorial(15) * end**14
    lines = polynomial(
        "SINC_TAYLOR", "sinc u - 1 on |u| < 2^-6: u^2 (c2 + c4 u^2 + ... + c12 u^10)", terms, left, mpmath.sincpi(end)
    )
    end = mpmath.mpf(1) / 4
    tau = 2 * pi
    terms = {2 * k: ((-1) ** k * tau ** (2 * k + 3) / mpmath.factorial(2 * k + 3), end ** (2 * k)) for k in range(11)}
    left = tau**25 / mpmath.factorial(25) * end**22
    what = "(2 pi t - sin 2 pi t)/t^3 on |t| <= 1/4: c0 + c2 t^2 + ... + c20 t^20"
    lines += polynomial("KEPLER", what, terms, left, (pi / 2 - 1) / end**3)
    lines += ["// π.", *pair("PI", pi, "π")[0]]
    OUTPUT.write_text(HEADER + "\n" + "\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

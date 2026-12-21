#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# This file is part of Keptone. The SPDX lines name its copyright holder and its
# license, in the machine-readable form of the REUSE specification: the GNU
# Affero General Public License, version 3 or any later version
# (LICENSES/AGPL-3.0-or-later.txt).
"""Write the references of the increments over a sample's pieces for keptone-engine's tests.

    python3 scripts/pieces_references.py

Computes the exact increments of docs/MATH.md §2.5 over pieces of every kind that keptone-engine's pieces module
integrates, at binary64 inputs: r times the integral of 2^(c + lambda) over the piece, lambda the voice's moving part
of the pitch, the pitch envelope's line, a glide toward its target and the LFO's pitch, A times l, its depth A linear
and its wave l constant, linear or a sine, in the ratio mode, or the LFO's pitch alone in the fixed mode; by mpmath's
quadrature at 40 digits, the piece split into enough intervals for it, and in closed form where lambda is linear.
Beside each it writes the bound within which keptone-engine's increment lies, from the errors that its functions
document: the closed form's 12u, the rule's truncation below 2^-60 of each part's integral, the rounding of the parts'
instants, and the errors of the pitches that the pieces give the closed form and the rule, but for the rule's own
rounding, which depends on the rule that the engine takes and which the test adds; and, for each n-point rule, n from
3 to 16, the fewest equal parts on which the rule's condition of MATH §2.5 holds, its bounds exact at the binary64
numbers. Pieces of the first of N whole periods of the LFO stand for all N: their exact value is the integral of
2^(c + lambda) S_N(z) over the piece, S_N the geometric series of the periods and z the pitch's step from one period
to the next, which for N up to 16 must agree with the N periods' integrals summed apart. It writes
crates/keptone-engine/tests/data/pieces.txt: on each line the wave's kind, the piece's numbers, the operator's, the
exact value as a double-double, the bound, the fewest parts and the periods, every number as the 16 hexadecimal
digits of its binary64. The inputs are special points and draws of SplitMix64 from a fixed seed, so that the file is
the same every time.
"""

import math
import sys
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from fractions import Fraction
from functools import cache
from pathlib import Path

import mpmath

from binary64 import binades, splitmix64, to_bits, uniform

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates" / "keptone-engine" / "tests" / "data" / "pieces.txt"
SEED = 0x7069656365
PIECES = 1200
PERIODIC = 360
CAUCHY = 1.94
DIRECT = 16
RATES = [8000.0, 22050.0, 44100.0, 48000.0, 96000.0, 192000.0]
U = 2.0**-53
TRUNCATION = 2016000.0 / 2.0**60
SAFETY = 0.999
ORDERS = range(3, 17)
KINDS = ("constant", "linear", "sine")
ERRORS = {"constant": 0.0, "linear": 1.0, "sine": 21.0}

# The head of the file written, which names its copyright holder and license as
# every file of the repository does.
HEADER = """\
# SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Written by scripts/pieces_references.py with mpmath; do not edit.
# Each line: the wave's kind (constant, linear or sine), then length pitch slope
# glide rate depth depth_slope first second ratio constant fixed, first and
# second the wave's value and slope, its value alone, or its turns and step,
# fixed 1 for the fixed mode and 0 for the ratio mode; then the exact increment
# as a double-double (high, low), the bound of keptone-engine's error but for
# the rule's own rounding, the fewest parts on which MATH §2.5's condition
# holds for each n-point rule, n from 3 to 16, and the LFO's whole periods
# that the piece stands for, N and the step s (0 and 0 for a piece that stands
# for itself), every number the binary64 bits in hexadecimal.
"""


@dataclass(frozen=True)
class Piece:
    """A piece as keptone-engine's pieces module holds it, its numbers binary64."""

    kind: str
    length: float
    pitch: float
    slope: float
    glide: float
    rate: float
    depth: float
    depth_slope: float
    first: float
    second: float
    whole: float = 0.0
    step: float = 0.0

    def periodic(self) -> bool:
        """Whether the piece stands for N whole periods of the LFO."""
        return self.whole >= 2

    def shifted(self) -> bool:
        """Whether the periods' shift moves on the piece: where the fade moves the depth and the wave moves."""
        return self.periodic() and self.kind != "constant" and self.depth_slope != 0

    def wave_at(self, t: mpmath.mpf) -> mpmath.mpf:
        """The wave at t samples into the piece, exactly at the binary64 numbers."""
        if self.kind == "constant":
            return mpmath.mpf(self.first)
        if self.kind == "linear":
            return mpmath.mpf(self.first) + mpmath.mpf(self.second) * t
        return -mpmath.sinpi(2 * (mpmath.mpf(self.first) + mpmath.mpf(self.second) * t))

    def z(self, t: mpmath.mpf, *, fixed: bool) -> mpmath.mpf:
        """The pitch's step from one period to the next at t, T(b + A'l), or T A'l in the fixed mode, exactly."""
        moved = mpmath.mpf(self.depth_slope) * self.wave_at(t)
        if not fixed:
            moved += mpmath.mpf(self.slope)
        return moved / mpmath.mpf(self.step)

    def ends(self, start: float, slope: float) -> float:
        """The largest magnitude of a linear quantity at the piece's ends, as the engine takes it."""
        return max(abs(start), abs(start + slope * self.length))

    def linear(self) -> tuple[float, float, float, float, bool] | None:
        """lambda as a line, in binary64 as the engine computes it: (lambda(0), its slope, the fixed mode's two, and
        whether a glide's offset was added), or None."""
        folded = False
        if self.glide == 0:
            pitch = self.pitch
        elif self.rate <= 0:
            pitch, folded = self.pitch + self.glide, True
        else:
            return None
        if self.depth == 0 and self.depth_slope == 0:
            lfo, lfo_slope = 0.0, 0.0
        elif self.kind == "constant":
            lfo, lfo_slope = self.depth * self.first, self.depth_slope * self.first
        elif self.kind == "linear" and self.depth_slope == 0:
            lfo, lfo_slope = self.depth * self.first, self.depth * self.second
        else:
            return None
        if self.shifted():
            return None
        return pitch + lfo, self.slope + lfo_slope, lfo, lfo_slope, folded

    def bounds(self) -> list[float]:
        """The engine's bounds a1 to a6 of lambda ln 2's derivatives, without the products' saturation."""
        bounds = [abs(self.slope), 0.0, 0.0, 0.0, 0.0, 0.0]
        if self.glide != 0 and self.rate > 0:
            term = abs(self.glide) + 0.25
            for k in range(6):
                term *= self.rate
                bounds[k] += term
        depth, depth_slope = self.ends(self.depth, self.depth_slope), abs(self.depth_slope)
        if self.kind == "constant":
            bounds[0] += depth_slope * abs(self.first)
        elif self.kind == "linear":
            wave = self.ends(self.first, self.second)
            bounds[0] += depth_slope * wave + depth * abs(self.second)
            bounds[1] += 2 * (depth_slope * abs(self.second))
        else:
            omega = 2 * math.pi * abs(self.second)
            power, below = omega, 1.0
            for k in range(6):
                bounds[k] += depth * power + (k + 1) * (depth_slope * below)
                below, power = power, power * omega
        return [bound * math.log(2) for bound in bounds]

    def count(self) -> float:
        """The engine's count of the rule's parts, within its roundings."""
        if self.linear() is not None:
            return 1.0
        x1, x2, x3, x4, x5, x6 = self.bounds()
        bell = (
            x1**6
            + 15 * x1**4 * x2
            + 20 * x1**3 * x3
            + 45 * x1**2 * x2**2
            + 15 * x1**2 * x4
            + 60 * x1 * x2 * x3
            + 6 * x1 * x5
            + 15 * x2**3
            + 15 * x2 * x4
            + 10 * x3**2
            + x6
        )
        if bell <= 0:
            return 1.0
        first = (TRUNCATION / bell) ** (1 / 6) * SAFETY
        part = first * math.exp(-x1 * first / 6)
        return max(1.0, math.ceil(self.length / part))

    def minimal(self) -> list[float]:
        """For each n-point rule, n from 3 to 16, the fewest equal parts on which MATH's condition holds,
        h^(2n) B_2n e^(a1 h) <= 2^-60 K_n, B_2n the complete Bell polynomial of the bounds a1 to a_2n of lambda ln 2's
        derivatives and K_n = (2n + 1)((2n)!)^3/(n!)^4, all exact at the binary64 numbers; 1 for a line; and beyond
        every integer where a bound or a Bell polynomial up to B_2n passes binary64's largest finite number, as
        keptone-engine takes it."""
        if self.linear() is not None:
            return [1 for _ in ORDERS]
        exact_bounds = self.exact_bounds()
        bells = complete_bell(exact_bounds)
        fewest = []
        largest = mpmath.mpf(sys.float_info.max)
        for n in ORDERS:
            bell = bells[2 * n]
            if any(value >= largest for value in [*exact_bounds[: 2 * n], *bells[: 2 * n + 1]]):
                # Beyond binary64's range, where keptone-engine takes no part of the order.
                fewest.append(math.inf)
                continue
            if bell == 0:
                fewest.append(1)
                continue
            constant = mpmath.mpf(Fraction((2 * n + 1) * math.factorial(2 * n) ** 3, math.factorial(n) ** 4))
            limit = mpmath.log(constant / mpmath.mpf(2) ** 60)
            low, high = mpmath.mpf(0), mpmath.power(constant / mpmath.mpf(2) ** 60 / bell, mpmath.mpf(1) / (2 * n))
            for _ in range(80):
                middle = (low + high) / 2
                if 2 * n * mpmath.log(middle) + mpmath.log(bell) + exact_bounds[0] * middle <= limit:
                    low = middle
                else:
                    high = middle
            fewest.append(max(1, int(mpmath.ceil(mpmath.mpf(self.length) / high))))
        return fewest

    def exact_bounds(self) -> list[mpmath.mpf]:
        """The bounds a1 to a32 in exact arithmetic."""
        m = mpmath.mpf
        length = m(self.length)
        orders = 2 * ORDERS[-1]

        def ends(start: float, slope: float) -> mpmath.mpf:
            return max(abs(m(start)), abs(m(start) + m(slope) * length))

        bounds = [abs(m(self.slope))] + [m(0)] * (orders - 1)
        if self.glide != 0 and self.rate > 0:
            for k in range(orders):
                bounds[k] += (abs(m(self.glide)) + m(1) / 4) * m(self.rate) ** (k + 1)
        depth, depth_slope = ends(self.depth, self.depth_slope), abs(m(self.depth_slope))
        if self.kind == "constant":
            bounds[0] += depth_slope * abs(m(self.first))
        elif self.kind == "linear":
            bounds[0] += depth_slope * ends(self.first, self.second) + depth * abs(m(self.second))
            bounds[1] += 2 * depth_slope * abs(m(self.second))
        else:
            omega = 2 * mpmath.pi * abs(m(self.second))
            for k in range(orders):
                bounds[k] += depth * omega ** (k + 1) + (k + 1) * depth_slope * omega**k
        bounds = [bound * mpmath.log(2) for bound in bounds]
        if self.shifted():
            bounds = [a + b for a, b in zip(bounds, self.shift_bounds(orders), strict=True)]
        return bounds

    def shift_bounds(self, orders: int) -> list[mpmath.mpf]:
        """keptone-engine's bounds of the derivatives of ln S_N(t(sigma)), the periods' shift in nepers, in exact
        arithmetic: the cumulants' bounds, N - 1 for the first and 1.94 m! (2(N - 1)/pi)^m beyond, through Faa di
        Bruno's formula, with t's derivatives T ln 2 |A'| times the wave's."""
        m = mpmath.mpf
        spread = m(self.whole) - 1
        scale = 2 * spread / mpmath.pi
        alpha = mpmath.log(2) * abs(m(self.depth_slope)) / m(self.step)

        def cumulant(order: int, x: mpmath.mpf) -> mpmath.mpf:
            if order == 1:
                return spread * x
            return m(CAUCHY) * mpmath.factorial(order) * (scale * x) ** order

        if self.kind == "linear":
            first = alpha * abs(m(self.second))
            return [cumulant(k, first) for k in range(1, orders + 1)]
        omega = 2 * mpmath.pi * abs(m(self.second))
        out = []
        for k in range(1, orders + 1):
            total = sum(stirling(k, j) * cumulant(j, alpha) for j in range(1, k + 1))
            out.append(total * omega**k)
        return out

    def moving(self, t: mpmath.mpf, *, fixed: bool) -> mpmath.mpf:
        """lambda at t samples into the piece, exactly at the binary64 numbers."""
        depth = mpmath.mpf(self.depth) + mpmath.mpf(self.depth_slope) * t
        if self.kind == "constant":
            wave = mpmath.mpf(self.first)
        elif self.kind == "linear":
            wave = mpmath.mpf(self.first) + mpmath.mpf(self.second) * t
        else:
            wave = -mpmath.sinpi(2 * (mpmath.mpf(self.first) + mpmath.mpf(self.second) * t))
        lfo = depth * wave
        if fixed:
            return lfo
        envelope = mpmath.mpf(self.pitch) + mpmath.mpf(self.slope) * t
        glide = mpmath.mpf(0)
        if self.glide != 0:
            d = mpmath.mpf(self.glide)
            sign = 1 if self.glide > 0 else -1
            glide = d + (d + mpmath.mpf(sign) / 4) * mpmath.expm1(-mpmath.mpf(self.rate) * t)
        return envelope + glide + lfo

    def splits(self) -> list[mpmath.mpf]:
        """The points at which the quadrature splits the piece: enough intervals that each holds at most a quarter of
        the sine's period, a part of the glide's fall that changes it by less than a factor of e and four octaves of
        the pitch envelope's line."""
        length = mpmath.mpf(self.length)
        intervals = max(8, math.ceil(abs(self.slope) * self.length / 4))
        if self.kind == "sine":
            intervals = max(intervals, math.ceil(4 * abs(self.second) * self.length))
        if self.glide != 0:
            intervals = max(intervals, math.ceil(self.rate * self.length))
        intervals = min(intervals, 400)
        return [length * k / intervals for k in range(intervals + 1)]


@cache
def stirling(n: int, k: int) -> int:
    """The Stirling number of the second kind S(n, k)."""
    return sum((-1) ** i * math.comb(k, i) * (k - i) ** n for i in range(k + 1)) // math.factorial(k)


def series(count: float, z: mpmath.mpf) -> mpmath.mpf:
    """S_N(z), the sum of 2^(jz) over j from 0 to N - 1, exactly."""
    if z == 0:
        return mpmath.mpf(count)
    rate = z * mpmath.log(2)
    return mpmath.expm1(mpmath.mpf(count) * rate) / mpmath.expm1(rate)


def periodic_exact(piece: Piece, ratio: float, constant: float, *, fixed: bool) -> mpmath.mpf:
    """r times the integral of 2^(c + lambda) over the piece and the N - 1 periods after it, lambda going on by z from
    one period to the next at each place of the piece: over the piece, 2^(c + lambda) times S_N(z) by quadrature;
    and for N up to 16 the N integrals summed apart, which must agree with it."""
    c = mpmath.mpf(constant)
    splits = piece.splits()
    value = mpmath.quad(
        lambda t: mpmath.power(2, c + piece.moving(t, fixed=fixed)) * series(piece.whole, piece.z(t, fixed=fixed)),
        splits,
    )
    if piece.whole <= DIRECT:
        apart = mpmath.mpf(0)
        for j in range(int(piece.whole)):
            apart += mpmath.quad(
                lambda t, j=j: mpmath.power(2, c + piece.moving(t, fixed=fixed) + j * piece.z(t, fixed=fixed)), splits
            )
        if abs(apart - value) > mpmath.mpf(10) ** -30 * abs(apart):
            message = "the periods' series against their sum"
            raise ValueError(message)
    return mpmath.mpf(ratio) * value


def complete_bell(bounds: list[mpmath.mpf]) -> list[mpmath.mpf]:
    """The complete Bell polynomials B_0 to B_m of the bounds, by B_(m+1) = sum over k of C(m, k) a_(k+1) B_(m-k)."""
    bells = [mpmath.mpf(1)]
    for order in range(len(bounds)):
        bells.append(sum(math.comb(order, k) * bounds[k] * bells[order - k] for k in range(order + 1)))
    return bells


def exact(piece: Piece, ratio: float, constant: float, *, fixed: bool) -> mpmath.mpf:
    """r times the integral of 2^(c + lambda) over the piece, by quadrature, or in closed form where lambda is a
    line."""
    if piece.periodic():
        return periodic_exact(piece, ratio, constant, fixed=fixed)
    c = mpmath.mpf(constant)
    if piece.glide == 0 and piece.kind != "sine" and (piece.depth_slope == 0 or piece.kind == "constant"):
        start = piece.moving(mpmath.mpf(0), fixed=fixed)
        slope = (piece.moving(mpmath.mpf(piece.length), fixed=fixed) - start) / mpmath.mpf(piece.length)
        rate = slope * mpmath.log(2)
        length = mpmath.mpf(piece.length)
        integral = length if rate == 0 else mpmath.expm1(rate * length) / rate
        return mpmath.mpf(ratio) * mpmath.power(2, c + start) * integral
    return mpmath.mpf(ratio) * mpmath.quad(lambda t: mpmath.power(2, c + piece.moving(t, fixed=fixed)), piece.splits())


def bound(piece: Piece, constant: float, value: mpmath.mpf, *, fixed: bool) -> float:
    """The bound of keptone-engine's error that its functions document, for the closed form or, but for the rule's
    own rounding, for the rule, beside two steps of the subnormals."""
    log2 = math.log(2)
    line = piece.linear()
    if line is not None:
        start, slope, lfo, lfo_slope, folded = line
        if fixed:
            moved, error, slope_error = lfo, U * abs(lfo), U * abs(lfo_slope)
        else:
            moved = start
            error = U * (abs(lfo) + abs(start)) + (U * abs(piece.pitch + piece.glide) if folded else 0.0)
            slope_error = U * (abs(lfo_slope) + abs(slope))
        error += U * abs(constant + moved)
        relative = 12 * U + log2 * (error + piece.length * slope_error)
    else:
        envelope = piece.ends(piece.pitch, piece.slope)
        glide = abs(piece.glide)
        depth = piece.ends(piece.depth, piece.depth_slope)
        e = ERRORS[piece.kind]
        if fixed:
            error, largest = U * depth * (2 + e), depth
        else:
            error = U * (3 * envelope + 6.35 * glide + 1.0875 + depth * (3 + e))
            largest = envelope + glide + depth
        error += U * (abs(constant) + largest)
        slope = piece.bounds()[0] / log2
        error += 3 * U * piece.length * slope
        relative = 2.0**-60 + U + log2 * error
    if piece.periodic():
        relative += log2 * shift_error(piece, constant, fixed=fixed)
    return relative * float(abs(value)) * (1 + 1e-6) + 2 * 2.0**-1074


def shift_error(piece: Piece, constant: float, *, fixed: bool) -> float:
    """The error in octaves of the periods' shift that keptone-engine adds to the pitch, as its functions document it:
    log2 S_N within u(9 + 2|log2 S_N| + |Nz|), z's three roundings moving it by 3u(|Nz| + 1.45), the wave's error moving
    z by A'/s times it and the shift by (N - 1) times that, and the shift's sum with the pitch and its sum with the
    operator's constant within u of their magnitudes each."""
    if piece.kind == "constant":
        waves = [mpmath.mpf(piece.first)]
    elif piece.kind == "linear":
        waves = [mpmath.mpf(piece.first), mpmath.mpf(piece.first) + mpmath.mpf(piece.second) * mpmath.mpf(piece.length)]
    else:
        waves = [mpmath.mpf(-1), mpmath.mpf(1)]
    moved = [mpmath.mpf(piece.depth_slope) * w + (0 if fixed else mpmath.mpf(piece.slope)) for w in waves]
    zs = [x / mpmath.mpf(piece.step) for x in moved]
    shift = max(abs(float(mpmath.log(series(piece.whole, z), 2))) for z in zs)
    nz = piece.whole * max(abs(float(z)) for z in zs)
    wave = ERRORS[piece.kind] * U
    moving = (piece.whole - 1) * abs(piece.depth_slope) / piece.step * wave
    largest = (
        abs(constant)
        + piece.ends(piece.pitch, piece.slope)
        + abs(piece.glide)
        + piece.ends(piece.depth, piece.depth_slope)
    )
    return U * (9 + 2 * shift + nz) + 3 * U * (nz + 1.45) + moving + U * (2 * shift + largest)


def draw(randoms: Iterator[int], low: float, high: float) -> float:
    """A uniform draw from [low, high)."""
    return uniform(randoms, low, high)


def pick(randoms: Iterator[int], choices: list[Callable[[], float]]) -> float:
    """One of the choices, each as likely."""
    return choices[next(randoms) % len(choices)]()


def signed(randoms: Iterator[int], value: float) -> float:
    """value with a random sign."""
    return -value if next(randoms) & 1 else value


def wave(randoms: Iterator[int], kind: str, length: float) -> tuple[float, float]:
    """The wave's numbers: a value in [-1, 1]; a line from a value that stays within [-1, 1] over the piece at an
    LFO's slopes; or a sine's turns and step, at the LFO's speeds on its scale and beyond them."""
    if kind == "constant":
        return draw(randoms, -1.0, 1.0), 0.0
    step = pick(
        randoms,
        [
            lambda: draw(randoms, 0.0, 49.25 / 8000.0),
            lambda: draw(randoms, 0.0, 49.25 / 192000.0),
            lambda: draw(randoms, 0.0, 0.25),
            lambda: abs(binades(randoms, -30, -8)),
        ],
    )
    if kind == "sine":
        return draw(randoms, 0.0, 1.0), step
    value = draw(randoms, -1.0, 1.0)
    room = (1.0 - value) if next(randoms) & 1 else (-1.0 - value)
    slope = (4.0 if next(randoms) & 1 else 2.0) * step * (1 if room > 0 else -1)
    if abs(slope) * length > abs(room):
        slope = room / length
    return value, slope


def piece_of(randoms: Iterator[int], kind: str) -> Piece:
    """A piece of a kind, as the walk gives them: a sample long or shorter, the pitch envelope's level and slope, a
    glide's offset and rate, and the LFO's depth and its fade's slope, each on the scales, far beyond them, or none."""
    length = pick(randoms, [lambda: 1.0, lambda: draw(randoms, 0.0, 1.0) or 0.5, lambda: abs(binades(randoms, -40, 0))])
    pitch = pick(randoms, [lambda: draw(randoms, -4.0, 4.0), lambda: 0.0, lambda: draw(randoms, -60.0, 60.0)])
    slope = pick(
        randoms,
        [
            lambda: 0.0,
            lambda: signed(randoms, draw(randoms, 0.0, 11.6 / 8000.0)),
            lambda: binades(randoms, -30, -2),
        ],
    )
    glide, rate = 0.0, 0.0
    if next(randoms) % 3 == 0:
        glide = pick(randoms, [lambda: draw(randoms, -4.0, 4.0), lambda: binades(randoms, -30, 4)])
        rate = pick(
            randoms, [lambda: draw(randoms, 0.0, 4 * 11.6 / 8000.0), lambda: abs(binades(randoms, -20, 3)), lambda: 0.0]
        )
    depth = pick(
        randoms,
        [lambda: draw(randoms, 0.0, 1.0), lambda: 0.0, lambda: signed(randoms, draw(randoms, 1.0, 12.0))],
    )
    depth_slope = pick(
        randoms,
        [
            lambda: 0.0,
            lambda: draw(randoms, 0.0, 1.0 / (0.038 * 8000.0)),
            lambda: binades(randoms, -20, 0),
        ],
    )
    if glide != 0 and rate > 0:
        length = min(length, arrival(glide, rate))
    first, second = wave(randoms, kind, length)
    return Piece(kind, length, pitch, slope, glide, rate, depth, depth_slope, first, second)


def arrival(glide: float, rate: float) -> float:
    """The samples within which a glide reaches its target, ln(1 + 4|d|)/rho rounded down a little: a piece ends there
    at the latest, as the walk ends it."""
    return math.log1p(4 * abs(glide)) / rate * (1 - 1e-12)


def designed() -> list[Piece]:
    """Pieces by hand: each kind with nothing else, with a glide alone, with a fade alone, and with all of them,
    on the scales; a sine at the LFO's top speed on its scale and an octave deep at 8 kHz's sample, which takes eight
    parts of the 3-point rule; one at a quarter of the engine's rate; a glide far faster than on its scale, up to its
    arrival; and two pitch envelopes of 480 octaves a sample beside a sine of almost no depth, whose first derivative's
    bound so outweighs the others that the parts' share of their first length is the one that Newton's steps take, on
    some thirty parts of the higher orders."""
    top = 49.25 / 8000.0
    return [
        Piece("constant", 1.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 1.0, 0.0),
        Piece("linear", 1.0, 1.0, 1e-4, 0.0, 0.0, 1.0, 0.0, 1.0, -4 * top),
        Piece("sine", 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, top),
        Piece("sine", 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.3, 0.25),
        Piece("constant", 1.0, 0.0, 0.0, 2.0, 4 * 11.6 / 8000.0, 0.0, 0.0, 0.0, 0.0),
        Piece("constant", 1.0, 0.0, 0.0, -2.0, 4 * 11.6 / 8000.0, 0.0, 0.0, 0.0, 0.0),
        Piece("linear", 1.0, 0.0, 0.0, 0.0, 0.0, 0.2, 1e-3, -1.0, 2 * top),
        Piece("sine", 1.0, -3.0, -1e-3, 0.5, 1e-3, 0.4, 2e-3, 0.75, top),
        Piece("constant", arrival(3.0, 50.0), 0.0, 0.0, 3.0, 50.0, 0.0, 0.0, 0.0, 0.0),
        Piece("linear", 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0, -1.0),
        Piece("sine", 1.0, -240.0, 480.0, 0.0, 0.0, 1e-9, 0.0, 0.3, 0.01),
        Piece("sine", 0.5, -120.0, 480.0, 0.0, 0.0, 1e-6, 1e-7, 0.7, 0.2),
    ]


def periodic_piece(randoms: Iterator[int]) -> Piece:
    """A piece of the first of N whole periods, as the walk gives them: N from 2 to 16 or far more, the LFO's step N
    to 4N turns a sample, so that the N periods fit within a sample, a cell of the period of a wave that holds still
    or is a line, or a part of the period of a sine, the pitch envelope's level and slope, a glide that holds still,
    and the depth and its fade's slope, on the scales and beyond them."""
    kind = KINDS[next(randoms) % 3]
    count = pick(
        randoms,
        [
            lambda: float(2 + next(randoms) % 15),
            lambda: pick(randoms, [lambda: 100.0, lambda: 1e4, lambda: 1e8, lambda: 3e12]),
        ],
    )
    step = count * draw(randoms, 1.0, 4.0)
    period = 1.0 / step
    length = draw(randoms, 0.2, 1.0) * period if kind == "sine" else draw(randoms, 0.05, 0.5) * period
    pitch = pick(randoms, [lambda: draw(randoms, -4.0, 4.0), lambda: 0.0, lambda: draw(randoms, -20.0, 20.0)])
    slope = pick(
        randoms,
        [lambda: 0.0, lambda: signed(randoms, draw(randoms, 0.0, 11.6 / 8000.0)), lambda: binades(randoms, -30, -4)],
    )
    glide = pick(randoms, [lambda: 0.0, lambda: draw(randoms, -2.0, 2.0)])
    depth = pick(randoms, [lambda: draw(randoms, 0.0, 1.0), lambda: signed(randoms, draw(randoms, 1.0, 6.0))])
    depth_slope = pick(
        randoms, [lambda: 0.0, lambda: draw(randoms, 0.0, 1.0 / (0.038 * 8000.0)), lambda: binades(randoms, -20, -3)]
    )
    if kind == "constant":
        first, second = pick(randoms, [lambda: 1.0, lambda: -1.0, lambda: draw(randoms, -1.0, 1.0)]), 0.0
    elif kind == "linear":
        first = draw(randoms, -1.0, 1.0)
        room = (1.0 - first) if next(randoms) & 1 else (-1.0 - first)
        second = (4.0 if next(randoms) & 1 else 2.0) * step * (1 if room > 0 else -1)
        if abs(second) * length > abs(room):
            length = abs(room / second)
    else:
        first, second = draw(randoms, 0.0, 1.0), step
    return Piece(kind, length, pitch, slope, glide, 0.0, depth, depth_slope, first, second, count, step)


def designed_periodic() -> list[Piece]:
    """Pieces of whole periods by hand: a pitch envelope so steep, 1500 octaves a sample, that the shift's exponent Nz
    passes 1024, beyond which the series is taken without 2^(Nz), for a wave that holds still and for two sines; one
    falling as fast, whose shift tends to 0; and a fade an octave a sample steep from no depth, a sine's and a
    triangle's, over two and three periods, whose shift's bounds outweigh the pitch's own, so that the parts follow
    from the cumulants' bounds. The pitch stays below 1023 octaves on them."""
    period = 1.0 / 120.0
    return [
        Piece("constant", 0.3 * period, -300.0, 1500.0, 0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 100.0, 120.0),
        Piece("constant", 0.3 * period, 300.0, -1500.0, 0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 100.0, 120.0),
        Piece("sine", 0.6 * period, -300.0, 1500.0, 0.0, 0.0, 0.5, 0.0, 0.1, 120.0, 100.0, 120.0),
        Piece("sine", 0.6 * period, -300.0, 1500.0, 0.0, 0.0, 0.5, 0.0, 0.6, 120.0, 100.0, 120.0),
        Piece("sine", 0.125, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.3, 4.0, 2.0, 4.0),
        Piece("sine", 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.7, 6.0, 3.0, 6.0),
        Piece("linear", 0.06, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, -0.5, 24.0, 3.0, 6.0),
        Piece("linear", 0.09, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, -0.5, 16.0, 2.0, 4.0),
    ]


def lines(randoms: Iterator[int]) -> Iterator[list[str | float]]:
    """The references: the designed pieces and drawn ones of each kind, each for a few operators, and then pieces of
    whole periods, drawn and by hand."""
    pieces = designed()
    while len(pieces) < PIECES:
        piece = piece_of(randoms, KINDS[next(randoms) % 3])
        if piece.count() <= 2000:
            pieces.append(piece)
    pieces += [periodic_piece(randoms) for _ in range(PERIODIC)]
    pieces += designed_periodic()
    for piece in pieces:
        fewest = [float(count) for count in piece.minimal()]
        for _ in range(2):
            rate = RATES[next(randoms) % len(RATES)]
            fixed = next(randoms) % 3 == 0
            ratio = (1.0 if fixed else draw(randoms, 0.5, 62.0)) / rate
            constant = draw(randoms, 0.0, 13.3) if fixed else draw(randoms, 3.0, 14.0)
            value = exact(piece, ratio, constant, fixed=fixed)
            hi = float(value)
            lo = float(value - mpmath.mpf(hi))
            numbers = [
                piece.length,
                piece.pitch,
                piece.slope,
                piece.glide,
                piece.rate,
                piece.depth,
                piece.depth_slope,
                piece.first,
                piece.second,
                ratio,
                constant,
                1.0 if fixed else 0.0,
                hi,
                lo,
                bound(piece, constant, value, fixed=fixed),
                *fewest,
                piece.whole,
                piece.step,
            ]
            yield [piece.kind, *numbers]


def main() -> None:
    """Writes the file."""
    mpmath.mp.dps = 40
    randoms = splitmix64(SEED)
    out = [HEADER.rstrip("\n")]
    for kind, *numbers in lines(randoms):
        out.append(" ".join([str(kind), *(f"{to_bits(float(x)):016x}" for x in numbers)]))
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(out) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

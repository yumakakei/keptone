// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The feedback of docs/MATH.md §9 for an operator whose own output feeds back
//! to it: a step of FB's scale κ, the loop gain β, and the operator's output by
//! the delay-free point solution of Kepler's equation up to
//! `feedback.relaxation_onset` in |β| (§9.4), and beyond by the lag of the
//! fed-back signal, the relaxation of §9.6, integrated by the trapezoidal
//! rule in substeps. Each is a function of its inputs at an engine sample and,
//! for the relaxation, at the instants of its substeps, which the voice gives
//! (MATH §0.3). Loops through several operators (§9.7) are
//! `crate::graph::evaluation`'s, which composes them and solves them by the
//! substeps' and the delay-free solution's iterations here.
//! The band-limited form also gives its slope and its curvature in time, which a
//! discontinuity's jumps take (§10.2).
//!
//! Each function documents its error against the law's exact value at its
//! binary64 inputs; tests/feedback.rs measures each against exact values
//! (`scripts/feedback_references.py`).

use std::f64::consts::TAU;

use keptone_math::kapteyn::{self, Table, tail_bound};
use keptone_math::kepler;
use keptone_math::{MinMax, cos2pi, log2, sin_cos2pi, sin2pi};

use crate::binary64::{count_f64, finite, floor_count, scaled};
use crate::jet::Jet;
use crate::steps::between;

/// 2⁻⁷, κ at FB 1, the slope of its first step.
const FIRST_STEP: f64 = 1.0 / 128.0;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// 1/(2π): where |Θ| = 1 in turns, below which the stopping rule is absolute.
const ONE_RADIAN: f64 = 1.0 / TAU;

/// κ of MATH §9.1 in turns per unit of output at a FB: 2^(FB − 8) at FB 1 to 7,
/// and at the whole FBs above as that formula gives them; linear between
/// whole FBs (§0.6), from 0 at FB 0; and along its first step below 0, where κ
/// and the feedback are inverted. At FB 0 κ is 0, its feedback edge staying
/// in the graph (§8.1), where a stage gives its operators' plain outputs.
///
/// Exact at whole FBs, binary64's largest finite number where 2^(FB − 8) lies
/// beyond it, and below 0, where it is FB·2⁻⁷, but where it is subnormal;
/// between whole FBs the steps and their difference are exact, and the fused
/// step rounds within u|κ|.
#[must_use]
pub fn kappa(fb: f64) -> f64 {
    if fb < 0.0 {
        return fb * FIRST_STEP;
    }
    between(fb, |whole| if whole <= 0.0 { 0.0 } else { scaled(1.0, whole - 8.0) })
}

/// β of MATH §9.1 in radians, the loop gain 2πκg for κ and the operator's
/// gain g, which moves with its envelope during a note: within 3u relatively,
/// 2π's rounding and the two products'. κg is formed first: where it passes
/// binary64's largest finite number, so does 2πκg, which then takes that
/// number (MATH §0.5); where β lies within binary64, no product on the way
/// leaves it, as 2πκ would where κ lies within a factor 2π of the largest.
#[must_use]
pub fn beta(kappa: f64, gain: f64) -> f64 {
    finite(TAU * finite(kappa * gain))
}

/// The operator's output y = g sin Θ of MATH §9.4, Θ − β sin Θ = Φ, at its
/// phase θ = Φ/(2π) in turns, its gain g and a loop gain β of magnitude 1 or
/// less, by Kepler's equation's solver (`keptone_math::kepler`): a negative β
/// is solved half a turn away, Θ = Ψ + π with Ψ − |β| sin Ψ = Φ − π, so that
/// y = −g sin Ψ.
///
/// The solver's residual is within 4u·max(1, |Φ|) of 0, Φ reduced to a half
/// turn, so that Θ lies within 4u·max(1, |Φ|)/(1 − |β| cos Θ) of the root; φ −
/// 1/2 for a negative β within u/2 of itself, a turn's half-ulp; sin2pi within
/// 1.46u relatively and the product with g within u: y within
/// g·(|cos Θ|·δΘ + 1.46u|sin Θ|) + u|y|.
#[must_use]
pub fn point(phase: f64, gain: f64, beta: f64) -> f64 {
    let (solved_at, magnitude) = if beta < 0.0 {
        (phase - 0.5, -beta)
    } else {
        (phase, beta)
    };
    let sine = sin2pi(kepler::solve(solved_at, magnitude).turns);
    finite(gain * if beta < 0.0 { -sine } else { sine })
}

/// The settings of the band-limited form of MATH §9.5.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    /// `feedback.series_beta_max`: the form takes a |β| below it.
    pub beta_max: f64,
    /// `feedback.series_taper`, the taper τ.
    pub taper: f64,
    /// `feedback.series_blend`, the blend's width b.
    pub blend: f64,
    /// 10^(`alias.epsilon`/20): the amplitude, relative to the operator's gain,
    /// below which the series' tail beyond its taper's start lets the point
    /// form stand for the series.
    pub alias: f64,
}

/// The weight w of a harmonic at x cycles an engine sample under a taper τ
/// (MATH §9.5): 1 up to (1 − τ)/2, then a raised cosine,
/// (1 + cos 2π(x − (1 − τ)/2)/τ)/2, from 1 there to 0 at 1/2, and 0 from 1/2
/// on; with τ = 0, 1 up to 1/2 and at it, the harmonic at the Nyquist
/// frequency kept whole; with τ of 1 or more, a fall that starts at x = 0 or
/// below it. Exactly 1 and 0 at the ends; between them within 8u
/// of its value at the binary64 x and τ, the cosine's argument rounding thrice
/// within half a turn and the cosine within 1.46u.
#[must_use]
pub fn taper(x: f64, taper: f64) -> f64 {
    let start = 0.5 * (1.0 - taper);
    if x <= start {
        1.0
    } else if x >= 0.5 {
        0.0
    } else {
        f64::midpoint(1.0, cos2pi((x - start) / taper))
    }
}

/// The blend's weight at |β| (MATH §9.5): 1 up to βₘₐₓ − b, then a raised
/// cosine, (1 + cos π(|β| − βₘₐₓ + b)/b)/2, from 1 there to 0 at βₘₐₓ, and 0
/// from βₘₐₓ on; with b = 0, 1 below βₘₐₓ, and with b at or beyond βₘₐₓ, a
/// fall that starts at |β| = 0 or below it. Exactly 1 and 0 at the ends;
/// between them within 8u of its value at the binary64 |β|, βₘₐₓ and b.
#[must_use]
pub fn blend(magnitude: f64, beta_max: f64, blend: f64) -> f64 {
    let start = beta_max - blend;
    if magnitude >= beta_max {
        0.0
    } else if magnitude <= start {
        1.0
    } else {
        f64::midpoint(1.0, cos2pi(0.5 * ((magnitude - start) / blend)))
    }
}

/// Whether the point form stands for a self-loop's band-limited form at a loop gain
/// and a frequency in cycles an engine sample ([`band_limited`]).
#[must_use]
pub fn point_stands(beta: f64, frequency: f64, band: &Band, table: &Table) -> bool {
    let (magnitude, nu) = (beta.abs(), frequency.abs());
    if !(magnitude < band.beta_max && magnitude <= table.beta_max() && nu > 0.0) {
        return true;
    }
    tail_bound(magnitude, whole_terms(nu, band)) < band.alias
}

/// Nₜ at a frequency above 0, the series' terms that the taper leaves whole, the
/// fundamental always among them.
fn whole_terms(frequency: f64, band: &Band) -> u64 {
    floor_count(0.5 * (1.0 - band.taper) / frequency).max(1)
}

/// Whether the point form stands ([`point_stands`]) at every loop gain up to one in
/// magnitude and at every frequency up to one, both taken without their signs, where one
/// bound decides for them all: the tail bound rises with |β| and falls with Nₜ, which
/// falls as the frequency rises, so that none of theirs passes the one at both. Each is
/// computed within a factor of 2 of itself, (Nₜ + 1)·2⁻⁵⁰ and a few u, below 2⁴⁸ terms.
/// False where it does not decide, as at a frequency of 0, whose terms have no end.
pub(crate) fn points_stand(beta: f64, frequency: f64, band: &Band) -> bool {
    let terms = whole_terms(frequency, band);
    terms < 1 << 48 && 2.0 * tail_bound(beta, terms) < band.alias
}

/// A self-loop's output by MATH §9.5's band-limited form, at an instant at
/// which nothing but its own output modulates it, from its point form's output
/// there (§9.4), which stands for the form where the series does not, and from
/// its phase θ in turns, its gain g,
/// its loop gain β and its frequency ν in cycles an engine sample, whose sign
/// it ignores: the point form where |β| is at or above βₘₐₓ, where ν is 0
/// or not a number, and where the tail bound beyond the taper's start, Σ over
/// n > Nₜ = max(⌊(1 − τ)/(2ν)⌋, 1) of |aₙ(|β|)| ([`tail_bound`]), lies below
/// the alias amplitude, the two forms then differing by less than that times
/// |g|; and otherwise the series g Σ aₙ(β) wₙ sin 2πnθ to
/// n = min(max(⌊1/(2ν)⌋, 1), N), N the table's terms, aₙ from the table, w₁ = 1
/// and wₙ = w(nν) from n = 2 on, w the [`taper`], and for a negative β
/// −g Σ aₙ(|β|) wₙ sin 2πn(θ − 1/2), blended with the point form by the
/// [`blend`]'s weight: point + weight·(series − point). The fundamental keeps
/// its taper's weight of 1 at every frequency, past the Nyquist frequency too,
/// where it aliases as the plain operator's sine does, so that the form tends
/// to that operator, g sin 2πθ, as β falls to 0. `room` holds the coefficients,
/// as many as it has room for.
///
/// Each coefficient gaₙwₙ is within 2u of itself and the taper's weight's 8u
/// times the product, the table's aₙ as `keptone_math::kapteyn::Table` gives
/// it; their sum within u(8.8A + 3.5B), A = Σ n|gaₙwₙ| ≤ |g|/(1 − |β|) as
/// |wₙ| ≤ 1, and B ≤ A,
/// so within 12.3u|g|/(1 − |β|) (`keptone_math::kapteyn::series`); the blend's
/// difference and fused step within u of themselves and its weight's 8u of the
/// difference. Each operation that can overflow takes binary64's largest
/// finite number (MATH §0.5); it allocates nothing.
#[expect(
    clippy::too_many_arguments,
    reason = "the form takes the point form, the operator's state and the table"
)]
#[must_use]
pub fn band_limited(
    point: f64,
    phase: f64,
    gain: f64,
    beta: f64,
    frequency: f64,
    band: &Band,
    table: &Table,
    room: &mut [f64],
) -> f64 {
    if point_stands(beta, frequency, band, table) {
        return point;
    }
    let (magnitude, nu) = (beta.abs(), frequency.abs());
    let harmonics = usize::try_from(floor_count(0.5 / nu)).unwrap_or(usize::MAX).max(1);
    let count = harmonics.min(room.len()).min(table.len());
    let room = &mut room[..count];
    let Some(held) = table.coefficients(magnitude, room) else {
        return point;
    };
    // The gain taken down by a power of two where it lies beyond 2⁹⁰⁰, and the
    // sum taken back up by it, both exactly, so that nothing is lost, while its
    // recurrence, whose terms reach 4|g| Σ n aₙ ≤ 4|g|/(1 − |β|), at most
    // 2⁵⁵|g|, holds within binary64 at any gain.
    let shift = if gain.abs() > TWO_TO_900 {
        (log2(gain.abs()) - 900.0).ceil()
    } else {
        0.0
    };
    let scale = scaled(if beta < 0.0 { -gain } else { gain }, -shift);
    for (n, coefficient) in (1_u64..).zip(room.iter_mut()) {
        let harmonic = count_f64(n) * nu;
        let weight = if n == 1 { 1.0 } else { taper(harmonic, band.taper) };
        *coefficient = finite(scale * *coefficient) * weight;
    }
    let turns = if beta < 0.0 { phase - 0.5 } else { phase };
    let series = scaled(kapteyn::series(&room[..held], turns), shift);
    finite(blend(magnitude, band.beta_max, band.blend).mul_add(finite(series - point), point))
}

/// The [`taper`]'s weight as a jet from the harmonic's frequency x as one (MATH
/// §10.2), 1 or 0, still, beyond its ends and at them.
fn taper_jet(x: Jet, taper: f64) -> Jet {
    let start = 0.5 * (1.0 - taper);
    if x.value <= start {
        Jet::constant(1.0)
    } else if x.value >= 0.5 {
        Jet::ZERO
    } else {
        fall(x - Jet::constant(start), taper)
    }
}

/// The [`blend`]'s weight as a jet from |β| as one, 1 or 0, still, beyond its ends
/// and at them.
fn blend_jet(magnitude: Jet, beta_max: f64, blend: f64) -> Jet {
    let start = beta_max - blend;
    if magnitude.value >= beta_max {
        Jet::ZERO
    } else if magnitude.value <= start {
        Jet::constant(1.0)
    } else {
        fall(magnitude - Jet::constant(start), 2.0 * blend)
    }
}

/// (1 + cos 2πx/w)/2 as a jet.
fn fall(x: Jet, width: f64) -> Jet {
    (Jet::constant(1.0) + (x / width).sine_and_cosine().1) * 0.5
}

/// A self-loop's output by MATH §9.5's band-limited form as a jet on a side of an
/// instant (§10.2), from the jets there of the point form that stands for it where
/// the series does not, its phase θ in turns, its gain g, its loop gain β and its
/// frequency ν in cycles an engine sample: `value` where [`band_limited`] gives it
/// as the output takes it, with the slope and the curvature of the form that it
/// takes, the point form's or, blended with it by the [`blend`]'s weight, the
/// series', whose harmonics' amplitudes move with β by the table's derivatives and
/// with ν by the [`taper`]'s. The form is the one that `band_limited` takes at β and
/// ν, so that a tail below the alias amplitude, a taper's end and the blend's are
/// passed by what they leave of the output's own jets.
#[must_use]
pub fn band_limited_jet(
    (value, point): (f64, Jet),
    phase: Jet,
    (gain, beta): (Jet, Jet),
    frequency: Jet,
    band: &Band,
    table: &Table,
) -> Jet {
    let signed = |jet: Jet, negative: bool| if negative { -jet } else { jet };
    let magnitude = signed(beta, beta.value < 0.0);
    let nu = signed(frequency, frequency.value < 0.0);
    let taken = Jet { value, ..point };
    if !(magnitude.value < band.beta_max && magnitude.value <= table.beta_max() && nu.value > 0.0) {
        return taken;
    }
    let first = floor_count(0.5 * (1.0 - band.taper) / nu.value).max(1);
    if tail_bound(magnitude.value, first) < band.alias {
        return taken;
    }
    let harmonics = usize::try_from(floor_count(0.5 / nu.value))
        .unwrap_or(usize::MAX)
        .max(1);
    let turns = if beta.value < 0.0 {
        phase.value - 0.5
    } else {
        phase.value
    };
    let turns = Jet {
        value: turns - turns.round_ties_even(),
        ..phase
    };
    let mut series = Jet::ZERO;
    for (n, harmonic) in (1..=harmonics.min(table.len())).zip(1_u64..) {
        let Some([value, slope, curvature]) = table.derivatives(n, magnitude.value) else {
            return taken;
        };
        let harmonic = count_f64(harmonic);
        let moving = finite(magnitude.slope * magnitude.slope);
        let coefficient = Jet {
            value,
            slope: finite(slope * magnitude.slope),
            curvature: finite(finite(curvature * moving) + finite(slope * magnitude.curvature)),
        };
        let weight = if n == 1 {
            Jet::constant(1.0)
        } else {
            taper_jet(nu * harmonic, band.taper)
        };
        series = series + coefficient * weight * (turns * harmonic).sine_and_cosine().0;
    }
    let series = signed(gain, beta.value < 0.0) * series;
    let weight = blend_jet(magnitude, band.beta_max, band.blend);
    Jet {
        value,
        ..point + weight * (series - point)
    }
}

/// τ of MATH §9.6's relaxation at a loop gain β, in seconds: 0 up to
/// |β| = `feedback.relaxation_onset`, where the operator is [`point`]'s,
/// rising linearly to `feedback.tau_s` at |β| = 1, and staying there beyond:
/// an onset below 0 lags every β, 0 included.
/// Within 2u of τ relatively where the onset lies from 1/2 on, its two
/// differences being exact there, and within 4u elsewhere.
#[must_use]
pub fn lag(beta: f64, onset: f64, tau: f64) -> f64 {
    let magnitude = beta.abs();
    if magnitude <= onset {
        0.0
    } else if magnitude >= 1.0 {
        tau
    } else {
        finite(tau * ((magnitude - onset) / (1.0 - onset)))
    }
}

/// The substeps of an engine sample for the relaxation (MATH §9.6): the fewest
/// equal ones each shorter than 2τ/(β − 1) at the sample's largest |β|, one
/// where it is at most 1, where every step's root is unique, and at most
/// `feedback.max_substeps`, beyond which the search from the previous value picks
/// the root. (β − 1)/(2τfₑ) rounds, which can take the count one off where it
/// lies within its rounding of a whole number. A count below the most is a
/// whole binary64 below its binary64, and so below it as a count too.
#[must_use]
pub fn substeps(beta_max: f64, tau: f64, sample_rate: f64, max_substeps: u64) -> u64 {
    let excess = beta_max.abs() - 1.0;
    if excess <= 0.0 || tau <= 0.0 {
        return 1;
    }
    let needed = (excess / (2.0 * tau * sample_rate)).floor() + 1.0;
    if needed >= count_f64(max_substeps) {
        max_substeps
    } else {
        floor_count(needed)
    }
}

/// 2⁹⁰⁰, beyond which a gain is taken down before the series is summed.
const TWO_TO_900: f64 = f64::from_bits((1023 + 900) << 52);

/// 2¹⁰²⁰, beyond which the relaxation's substeps and a loop's fixed point are
/// solved at an eighth of their scale.
const TWO_TO_1020: f64 = f64::from_bits((1023 + 1020) << 52);

/// x − round(x), exactly: a phase in turns reduced to a half turn.
fn reduced(turns: f64) -> f64 {
    turns - turns.round_ties_even()
}

/// The points of a search after which it halves its bracket at every step.
const STEPS: u32 = 16;

/// A search for a root inside a bracket at whose ends the function has its two signs, below 0 at
/// the lower: what is left of the bracket, and the points taken.
///
/// Each point takes the place of the end on its side of the root, and the next is where a
/// method's step leads, or the bracket's middle where that step leaves it \[ODELL-GOODING\].
/// The methods here take a few points; after [`STEPS`] of them the middle alone is taken, so
/// that the search ends for any function, at the latest where no number is left inside.
#[derive(Debug, Clone, Copy)]
struct Search {
    low: f64,
    high: f64,
    points: u32,
}

impl Search {
    /// One that has taken no point yet.
    const fn new(low: f64, high: f64) -> Self {
        Self { low, high, points: 0 }
    }

    /// Whether a point lies inside what is left of the bracket.
    fn holds(&self, point: f64) -> bool {
        self.low < point && point < self.high
    }

    /// Takes a point by the function's value there: false where it is 0, the point the root, or
    /// no number.
    fn take(&mut self, point: f64, value: f64) -> bool {
        if value > 0.0 {
            self.high = point;
        } else if value < 0.0 {
            self.low = point;
        } else {
            return false;
        }
        self.points = self.points.saturating_add(1);
        true
    }

    /// The point after the one just taken, from where a method's step leads; none where no
    /// number is left inside the bracket.
    fn next(&self, point: f64, stepped: f64) -> Option<f64> {
        let next = if self.points < STEPS && self.holds(stepped) {
            stepped
        } else {
            self.low + (self.high - self.low) / 2.0
        };
        (next.to_bits() != point.to_bits()).then_some(next)
    }
}

/// The relaxation of MATH §9.6: the fed-back signal lagged, τẎ = −Y + y with
/// y = g sin(2π(θ + κY)), the operator's output taking the lagged Y in place of
/// itself; Y is 0 for a new voice.
///
/// Each substep of h = 1/(m·fₑ) solves the trapezoidal rule's equation
/// F(Y) = (1 + a)Y − (1 − a)Yₖ − a·yₖ − a·g sin(2π(θ + κY)) = 0, a = h/(2τ),
/// taken over 1 + a, Y − d·Yₖ − c·(yₖ + g sin(2π(θ + κY))) = 0 with c = a/(1 +
/// a) and d = (1 − a)/(1 + a), whose coefficients lie within 1 of 0 for every
/// a, so that no term leaves binary64 where Y and the outputs do not, as
/// (1 + a)Y would for an a beyond 2⁶⁴: by Halley's iteration (`own_trapezoid`), up to
/// where it leaves of the equation at most 2u·max(1/(2π), |θ + κY|) turns, θ + κY
/// reduced to a half turn. Over
/// 1 + a, the equation's evaluation rounds within u(3|Y| + 4|d·Yₖ| + 5.5c|yₖ| +
/// 6.5c·g), yₖ's own rounding among them, c within 2u and d within 3u of
/// themselves, each sine's argument within u|θ + κY| turns, and a, within 3u of
/// itself, moves it by 3u|Y − Yₖ|/(1 + a): the step's Y lies within that, with what the
/// iteration leaves over κ, over |1 − c·β cos 2π(θ + κY)|, F′(Y)/(1 + a), of the root of
/// its equation at its binary64 inputs and Yₖ.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Relaxation {
    /// Y, the lagged fed-back signal, in the unit of the output.
    lagged: f64,
}

impl Relaxation {
    /// A new voice's: Y = 0.
    #[must_use]
    pub const fn new() -> Self {
        Self { lagged: 0.0 }
    }

    /// Y.
    #[must_use]
    pub const fn lagged(&self) -> f64 {
        self.lagged
    }

    /// Advances Y over an engine sample and gives the output at the sample's
    /// instant, y = g sin 2π(θ + κY): in `substeps` equal steps by the
    /// trapezoidal rule, θ and g at the substeps' instants being `at(j)` for j
    /// from 0, the sample before, to `substeps`, the sample's own; with τ = 0,
    /// [`point`]'s output at the sample, to which Y is set.
    pub fn output(
        &mut self,
        at: impl Fn(u64) -> (f64, f64),
        substeps: u64,
        kappa: f64,
        tau: f64,
        sample_rate: f64,
    ) -> f64 {
        let steps = substeps.max(1);
        if tau <= 0.0 {
            let (phase, gain) = at(steps);
            let output = point(phase, gain, beta(kappa, gain));
            self.lagged = output;
            return output;
        }
        let a = finite(1.0 / (2.0 * tau * sample_rate * count_f64(steps)));
        let (phase, gain) = at(0);
        let mut value = Relaxed {
            lagged: self.lagged,
            output: finite(gain * sin2pi(finite(kappa.mul_add(self.lagged, phase)))),
        };
        for j in 1..=steps {
            value = own_trapezoid(value, a, at(j), kappa);
        }
        self.lagged = value.lagged;
        value.output
    }

    /// Sets Y to 0 where its magnitude lies below a threshold, as MATH §13.4
    /// does at every engine sample below `engine.flush_below`.
    pub fn flush(&mut self, below: f64) {
        if self.lagged.abs() < below {
            self.lagged = 0.0;
        }
    }
}

/// Where a loop stands in the relaxation: its lagged fed-back signal Y, and the output that
/// feeds back there, G(Y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Relaxed {
    /// Y.
    pub(crate) lagged: f64,
    /// G(Y).
    pub(crate) output: f64,
}

/// What a fed-back signal Y gives at a value of it: the phase in turns of the
/// operator that it enters, θ + μ + κY, by which the stopping rules measure a
/// step; the output that feeds back, G(Y); and G′(Y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fed {
    /// θ + μ + κY of the operator that the feedback enters, in turns.
    pub(crate) turns: f64,
    /// G(Y).
    pub(crate) value: f64,
    /// G′(Y).
    pub(crate) slope: f64,
}

/// The root of a trapezoidal substep's equation F(Y) = (1 + a)Y − (1 − a)Yₖ −
/// a·yₖ − a·G(Y) = 0 of the relaxation (MATH §9.6, §9.7), from the lagged value
/// Yₖ and the output yₖ at the substep's start, a, a bound of |G| at its end
/// and κ, the equation taken over 1 + a, Y − d·Yₖ − c·(yₖ + G(Y)) = 0 with c =
/// a/(1 + a) and d = (1 − a)/(1 + a), within 1 of 0 for every a, so that no
/// term on the way leaves binary64 where Y and the outputs lie within it: by
/// Newton inside its bracket ([`Search`]), Y within c·|bound| of d·Yₖ + c·yₖ, from
/// d·Yₖ + 2c·yₖ, which it is where the output holds still, stopping where a step
/// moves the fed-back phase by at most 2u·max(1/(2π), |θ + μ + κY|) turns, that
/// phase reduced to a half turn. G at the root is its tangent's at the last point,
/// which the last step, so short, leaves by nothing but terms of its square. A
/// self-loop's G is g sin 2π(θ + κY) ([`own_trapezoid`]); a loop's, its operators
/// composed. F′/(1 + a) = 1 − c·G′ lies above 0 where a(B − 1) < 1, B a bound of
/// |G′|, which the substeps keep, so that the root is unique.
///
/// Where Yₖ, yₖ or the bound lies beyond 2¹⁰²⁰, at which d·Yₖ + c·(yₖ + G)
/// and the bracket could leave binary64 though the root does not, it solves
/// the equation for Y/8 instead, Yₖ, yₖ, the bound and G taken down by 8 and κ
/// up by 8, so that the fed-back phase κY and G′ are the same: exact, so that
/// every value on the way lies within binary64 at any gain, and the root is
/// taken up by 8 again (MATH §0.5).
pub(crate) fn trapezoid(from: Relaxed, a: f64, bound: f64, kappa: f64, mut fed: impl FnMut(f64) -> Fed) -> Relaxed {
    if within_a_substep(from, bound) {
        return substep(from, a, bound, kappa, fed);
    }
    let down = |value: f64| value / 8.0;
    let root = substep(
        Relaxed {
            lagged: down(from.lagged),
            output: down(from.output),
        },
        a,
        down(bound),
        finite(kappa * 8.0),
        |lagged| {
            let at = fed(finite(lagged * 8.0));
            Fed {
                turns: at.turns,
                value: down(at.value),
                slope: at.slope,
            }
        },
    );
    Relaxed {
        lagged: finite(root.lagged * 8.0),
        output: finite(root.output * 8.0),
    }
}

/// Whether a substep's equation can be solved as it stands, its terms within 2¹⁰²⁰.
fn within_a_substep(from: Relaxed, bound: f64) -> bool {
    from.lagged.abs().at_least(from.output.abs()).at_least(bound.abs()) <= TWO_TO_1020
}

/// A substep's equation over 1 + a, Y = d·Yₖ + c·(yₖ + G(Y)).
#[derive(Debug, Clone, Copy)]
struct Equation {
    /// Yₖ and yₖ.
    from: Relaxed,
    /// a/(1 + a) and (1 − a)/(1 + a).
    c: f64,
    d: f64,
}

impl Equation {
    fn new(from: Relaxed, a: f64) -> Self {
        Self {
            from,
            c: a / (1.0 + a),
            d: (1.0 - a) / (1.0 + a),
        }
    }

    /// The bracket of its root for a bound of |G|, and where Y goes with the output as it
    /// was at the start.
    fn bracket(self, bound: f64) -> (f64, f64, f64) {
        let Self { from, c, d } = self;
        let centre = d.mul_add(from.lagged, c * from.output);
        let reach = c * bound.abs();
        let (low, high) = (centre - reach, centre + reach);
        let start = c.mul_add(from.output, centre);
        (start.at_least(low).at_most(high), low, high)
    }

    /// What is left of it at a Y whose G is given.
    fn residual(self, lagged: f64, output: f64) -> f64 {
        let Self { from, c, d } = self;
        lagged - d.mul_add(from.lagged, c * (from.output + output))
    }
}

/// [`trapezoid`]'s root at values within 2¹⁰²⁰.
fn substep(from: Relaxed, a: f64, bound: f64, kappa: f64, mut fed: impl FnMut(f64) -> Fed) -> Relaxed {
    let equation = Equation::new(from, a);
    let (mut lagged, low, high) = equation.bracket(bound);
    let mut search = Search::new(low, high);
    loop {
        let at = fed(lagged);
        let here = Relaxed {
            lagged,
            output: at.value,
        };
        let residual = equation.residual(lagged, at.value);
        if !search.take(lagged, residual) {
            return here;
        }
        let slope = finite(1.0 - equation.c * at.slope);
        let step = -residual / slope;
        let stepped = lagged + step;
        if (step * kappa).abs() <= 2.0 * U * reduced(at.turns).abs().at_least(ONE_RADIAN) {
            return Relaxed {
                lagged: stepped.at_least(search.low).at_most(search.high),
                output: finite(at.slope.mul_add(step, at.value)),
            };
        }
        let Some(next) = search.next(lagged, stepped) else {
            return here;
        };
        lagged = next;
    }
}

/// [`trapezoid`] for a self-loop, whose G(Y) = g sin 2π(θ + κY), θ its phase with what
/// modulates it: one sine and one cosine give the equation's value and its first two
/// derivatives, and so a step of Halley's, −FF′/(F′² − FF″/2), whose error is of the
/// third order in it. With m the radians by which it moves the phase, C = c·2πκg cos and S =
/// c·2πκg sin at the phase from which it goes, it leaves (S²/(4F′) − C/6)m³ radians of the
/// equation but for terms of m⁴, 2πκF being the equation in radians; and G at the root, by
/// its Taylor polynomial of the second degree there, lies within g|m|³/6 of what it is. It
/// ends where the two together are at most 2u·max(1, 2π|θ + κY|), θ + κY reduced to a half
/// turn, what the phase itself rounds; from where [`trapezoid`] starts it takes one or two
/// points. Where the substeps keep the root unique, S²/(4F′) is at most 1/2.
pub(crate) fn own_trapezoid(from: Relaxed, a: f64, (phase, gain): (f64, f64), kappa: f64) -> Relaxed {
    let at = |lagged: f64| {
        let turns = finite(kappa.mul_add(lagged, phase));
        let (sine, cosine) = sin_cos2pi(turns);
        (turns, finite(gain * sine), cosine)
    };
    // The radians by which a unit of Y moves the phase.
    let turning = TAU * kappa;
    if !(within_a_substep(from, gain) && turning.is_finite()) {
        return trapezoid(from, a, gain, kappa, |lagged| {
            let (turns, value, cosine) = at(lagged);
            Fed {
                turns,
                value,
                slope: finite(TAU * finite(gain * (kappa * cosine))),
            }
        });
    }
    let equation = Equation::new(from, a);
    let (mut lagged, low, high) = equation.bracket(gain);
    let mut search = Search::new(low, high);
    loop {
        let (turns, output, cosine) = at(lagged);
        let here = Relaxed { lagged, output };
        let cosine = gain * cosine;
        let residual = equation.residual(lagged, output);
        if !search.take(lagged, residual) {
            return here;
        }
        let given = equation.c * turning;
        // C and S, F′, and FF″/2 over F.
        let (level, curve) = (given * cosine, given * output);
        let slope = 1.0 - level;
        let bend = 0.5 * turning * curve;
        // A step that is no number leaves the bracket, as one that leads out of it.
        let step = -residual * slope / slope.mul_add(slope, -residual * bend);
        let stepped = lagged + step;
        let moved = turning * step;
        let left = (curve * curve / (4.0 * slope) + (level.abs() + 1.0) / 6.0) * (moved * moved * moved).abs();
        let short = left <= 2.0 * U * TAU * reduced(turns).abs().at_least(ONE_RADIAN);
        if search.holds(stepped) && slope > 0.0 && short {
            return Relaxed {
                lagged: stepped,
                output: moved.mul_add(cosine - 0.5 * moved * output, output),
            };
        }
        let Some(next) = search.next(lagged, stepped) else {
            return here;
        };
        lagged = next;
    }
}

/// The delay-free solution y = G(y) of a loop through several operators
/// (MATH §9.7), y the output that feeds back: Newton on F(y) = y − G(y) inside
/// [−|bound|, |bound|], a bound of |G|, from a start ([`Search`]), stopping where a
/// step moves the fed-back phase by at most 2u·max(1/(2π), |θ + μ + κy|) turns,
/// that phase reduced to a half turn.
///
/// The loop's gain B lies below 1 wherever the engine asks for it, at or below
/// `feedback.relaxation_onset`, so that F′ = 1 − G′ ≥ 1 − B > 0: the
/// root is unique, and the last step's y lies within the residual's error, the
/// error of G at its binary64 inputs and u(|y| + |G|), over |F′|, of it, but
/// for a term of the second order in the step, which the stopping rule makes
/// negligible.
///
/// Where y's start or the bound lies beyond 2¹⁰²⁰, at which the bracket's width
/// and y − G could leave binary64 though the root does not, it solves for y/8
/// instead, as [`trapezoid`] does, and takes the root up by 8 again.
pub(crate) fn fixed_point(start: f64, bound: f64, kappa: f64, mut fed: impl FnMut(f64) -> Fed) -> f64 {
    if start.abs().at_least(bound.abs()) <= TWO_TO_1020 {
        return fixed(start, bound, kappa, fed);
    }
    let down = |value: f64| value / 8.0;
    let root = fixed(down(start), down(bound), finite(kappa * 8.0), |value| {
        let at = fed(finite(value * 8.0));
        Fed {
            turns: at.turns,
            value: down(at.value),
            slope: at.slope,
        }
    });
    finite(root * 8.0)
}

/// [`fixed_point`]'s root at values within 2¹⁰²⁰.
fn fixed(start: f64, bound: f64, kappa: f64, mut fed: impl FnMut(f64) -> Fed) -> f64 {
    let reach = bound.abs();
    let mut search = Search::new(-reach, reach);
    let mut value = start.at_least(-reach).at_most(reach);
    loop {
        let at = fed(value);
        let residual = finite(value - at.value);
        if !search.take(value, residual) {
            return value;
        }
        let slope = finite(1.0 - at.slope);
        let step = -residual / slope;
        let stepped = value + step;
        if (step * kappa).abs() <= 2.0 * U * reduced(at.turns).abs().at_least(ONE_RADIAN) {
            return stepped.at_least(search.low).at_most(search.high);
        }
        let Some(next) = search.next(value, stepped) else {
            return value;
        };
        value = next;
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::TAU;

    use keptone_math::{MinMax, cos2pi, sin2pi};

    use super::{Fed, Relaxed, STEPS, Search, own_trapezoid, trapezoid};

    /// A substep's equation with κ taken up by a power of two, and the gain, Y and the outputs
    /// down by it, is the same one in other units: it is solved alike where the gain lies beyond
    /// 2¹⁰²⁰, and where κ lies so near binary64's end that 2πκ is beyond it.
    #[test]
    fn a_substep_is_solved_alike_at_every_scale() {
        // 2^k, below the normal numbers too.
        let power = |k: i32| {
            let normal = |k: i32| f64::from_bits(u64::try_from(k + 1023).expect("a normal exponent") << 52);
            normal(k / 2) * normal(k - k / 2)
        };
        let (kappa, gain, phase, a) = (0.9, 1.25, 0.2, 0.15);
        let from = Relaxed {
            lagged: 0.5,
            output: -0.4,
        };
        let solved = |k: i32| {
            let (up, down) = (power(k), power(-k));
            let scaled = Relaxed {
                lagged: from.lagged * down,
                output: from.output * down,
            };
            let own = own_trapezoid(scaled, a, (phase, gain * down), kappa * up);
            let of_loop = trapezoid(scaled, a, gain * down, kappa * up, |lagged| {
                let turns = kappa * (lagged * up) + phase;
                Fed {
                    turns,
                    value: gain * sin2pi(turns) * down,
                    slope: TAU * kappa * gain * cos2pi(turns),
                }
            });
            [own, of_loop].map(|root| [root.lagged * up, root.output * up])
        };
        let expected = solved(0);
        for k in [-1021, -500, 1021, 1023] {
            for (given, expected) in solved(k).iter().flatten().zip(expected.iter().flatten()) {
                assert!((given - expected).abs() <= 1e-14, "2^{k}: {given:e}, {expected:e}");
            }
        }
    }

    /// A search ends at the numbers on either side of a function's change of sign whatever step a
    /// method takes from each point: none, one that creeps, one that leads out of the bracket, one
    /// back to where it was; within the points at which it takes the method's steps, and a halving for each binary
    /// place from the bracket's width to the least that a number there has.
    #[test]
    fn a_search_ends_whatever_its_steps() {
        type Step = fn(f64) -> f64;
        let steps: [Step; 6] = [
            |_| f64::NAN,
            |_| 1e-300,
            |_| -1e-9,
            |point| if point > 0.0 { -1e300 } else { 1e300 },
            |_| 0.0,
            |point| -point,
        ];
        for (n, step) in steps.into_iter().enumerate() {
            for root in [0.3, -0.7, 1e-12, 0.999_999] {
                let mut search = Search::new(-1.0, 1.0);
                let mut point = 0.5;
                let mut points = 0;
                // The last points below the change and above it.
                let mut ends = [-1.0, 1.0];
                loop {
                    points += 1;
                    assert!(points <= STEPS + 100, "step {n}, {root}: {point:e}");
                    let value = if point < root { -1.0 } else { 1.0 };
                    ends[usize::from(value > 0.0)] = point;
                    assert!(search.take(point, value));
                    match search.next(point, point + step(point)) {
                        Some(next) => point = next,
                        None => break,
                    }
                }
                let [below, above] = ends;
                assert!(below < root && root <= above, "step {n}, {root}: {ends:?}");
                assert!(above <= below.next_up().next_up(), "step {n}, {root}: {ends:?}");
            }
        }
        // A point that is the root, or whose value is no number, ends it.
        let mut search = Search::new(-1.0, 1.0);
        assert!(!search.take(0.5, 0.0) && !search.take(0.5, f64::NAN));
    }

    /// A substep whose equation has many roots, its loop gain far beyond the one up to which the
    /// substeps keep one, is solved at one of them: what is left of the equation is what the phase's
    /// rounding there leaves, the solver's u|θ + κY| turns and this check's u(|κY| + |θ + κY|), the
    /// spacing of Y, 2u|κY|, and the search's 2u, times 2πc·g, and a few u of its terms.
    #[test]
    fn a_substep_of_many_roots_is_solved_at_one() {
        const U: f64 = f64::EPSILON / 2.0;
        let mut worst = 0.0_f64;
        for (n, kappa) in [3.0, 1e2, 1e4, 1e8].into_iter().enumerate() {
            for m in 0..200_u32 {
                let (phase, a) = (f64::from(m) * 0.618_034, [0.02, 0.4, 3.0, 50.0][n]);
                let (gain, from) = (
                    1.75,
                    Relaxed {
                        lagged: 0.5 - f64::from(m) * 0.004,
                        output: -0.4,
                    },
                );
                let value = |lagged: f64| (gain * sin2pi(kappa * lagged + phase), kappa * lagged + phase);
                let of_loop = trapezoid(from, a, gain, kappa, |lagged| {
                    let (value, turns) = value(lagged);
                    Fed {
                        turns,
                        value,
                        slope: TAU * kappa * gain * cos2pi(turns),
                    }
                });
                for root in [own_trapezoid(from, a, (phase, gain), kappa), of_loop] {
                    let (output, turns) = value(root.lagged);
                    let (c, d) = (a / (1.0 + a), (1.0 - a) / (1.0 + a));
                    let left = root.lagged - d * from.lagged - c * (from.output + output);
                    let rounded = 2.0 * turns.abs() + 3.0 * (kappa * root.lagged).abs() + 2.0;
                    let bound = U * (TAU * c * gain * rounded + 8.0 * (1.0 + gain));
                    worst = worst.at_least(left.abs() / bound);
                    assert!(left.abs() <= bound, "κ {kappa}, phase {phase}: {left:e}, {bound:e}");
                }
            }
        }
        println!("the worst of what is left is {worst:.3} of its bound");
    }
}

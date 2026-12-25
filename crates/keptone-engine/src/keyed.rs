// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A note's way through the keys of a tuning of Scala's files (docs/MATH.md §2.1, §2.3):
//! under `tuning.modulation = keys` the bend, the per-note pitch and the portamento are keys
//! added to the note before the tuning, so that its pitch is the tuning's at the key to which
//! they take it.
//!
//! Between two keys next to each other the tuning is a line, so that while the note's key
//! passes no whole one, its pitch moves as the key does, a bend on its way along a line and a
//! glide by its law, the octaves of a key there for each key ([`Through::over`]). The walk of
//! a sample takes one such stretch after another (`crate::pieces`). Under 12-TET a key is a
//! twelfth of an octave wherever it lies, the two forms of `tuning.modulation` are one
//! (§2.1), and nothing here is taken.

use core::f64::consts::{LN_2, LOG2_E};

use keptone_math::{MinMax, exp2, exp2m1, log2};

use crate::binary64::finite;
use crate::configuration::Modulation;
use crate::tuning::{Place, Ramp, Tuning};

/// The most steps of the search for where a glide reaches a key.
const SEARCH: u32 = 1100;

/// The way of a note's key from an instant on, τ the samples since: k + bτ + G(τ), G a glide's
/// offset from its target in keys, d + (d + q·sgn d)·(e^(−ρτ) − 1) from its offset d at the start,
/// as a glide in keys moves (MATH §7.3), up to its arrival.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Key {
    /// k, the key at the start without the glide's offset.
    pub value: f64,
    /// b, in keys a sample.
    pub slope: f64,
    /// d, the glide's offset in keys at the start; 0 where there is no glide.
    pub glide: f64,
    /// ρ = 4κ/fₑ, the rate of the glide's law a sample.
    pub rate: f64,
}

impl Key {
    /// q, by how many keys a glide's asymptote lies beyond its target, a quarter of an octave of
    /// 12-TET's.
    pub const BEYOND: f64 = 3.0;

    /// A key that holds still.
    pub const fn still(key: f64) -> Self {
        Self {
            value: key,
            slope: 0.0,
            glide: 0.0,
            rate: 0.0,
        }
    }

    /// Whether a glide moves it.
    fn glides(&self) -> bool {
        self.glide != 0.0 && self.rate > 0.0
    }

    /// The glide's amplitude d + q·sgn d, its distance from the glide's asymptote.
    fn amplitude(&self) -> f64 {
        finite(self.glide + Self::BEYOND.copysign(self.glide))
    }

    /// The key after so many samples: k + bτ within u of itself, the glide's offset within
    /// 4.35u(|d| + q) as a glide's is (`crate::portamento`), and the sum within u of itself.
    fn at(&self, samples: f64) -> f64 {
        let line = self.slope.mul_add(samples, self.value);
        if self.glide == 0.0 {
            return line;
        }
        let from = self.glide.abs();
        let falling = exp2m1(-(self.rate * samples) * LOG2_E);
        let offset = (from + Self::BEYOND).mul_add(falling, from).at_least(0.0);
        finite(line + offset.copysign(self.glide))
    }

    /// The instant before one at which its slope b − ρg·e^(−ρτ) vanishes and it turns, g the
    /// glide's amplitude: e^(−ρτ) = b/(ρg), which only a slope and a glide of one sign reach, b
    /// below ρg; none elsewhere.
    fn turn(&self, length: f64) -> Option<f64> {
        if !self.glides() {
            return None;
        }
        let ratio = self.slope / finite(self.rate * self.amplitude());
        if !(ratio > 0.0 && ratio < 1.0) {
            return None;
        }
        let samples = -log2(ratio) * LN_2 / self.rate;
        (samples > 0.0 && samples < length).then_some(samples)
    }

    /// Its slope in keys a sample after so many samples.
    fn derivative(&self, samples: f64) -> f64 {
        if !self.glides() {
            return self.slope;
        }
        let left = finite(self.amplitude() * exp2(-(self.rate * samples) * LOG2_E));
        finite(self.slope - finite(self.rate * left))
    }

    /// The instant within [a, b] at which it reaches a key between its values there, going one way
    /// on it: (K − k)/b where it is a line, and by Newton's iteration within the bracket [a, b]
    /// where a glide moves it, bisecting where a step leaves the bracket, until that is one of
    /// binary64's steps or the key there rounds to K.
    fn crossing(&self, target: f64, a: f64, b: f64) -> f64 {
        if !self.glides() {
            return (finite(target - finite(self.value + self.glide)) / self.slope).clamp(a, b);
        }
        let rising = self.at(b) > self.at(a);
        let (mut low, mut high) = (a, b);
        let mut samples = f64::midpoint(a, b);
        for _ in 0..SEARCH {
            let error = self.at(samples) - target;
            if error == 0.0 {
                return samples;
            }
            if (error < 0.0) == rising {
                low = samples;
            } else {
                high = samples;
            }
            let middle = f64::midpoint(low, high);
            if middle <= low || middle >= high {
                break;
            }
            let next = samples - error / self.derivative(samples);
            samples = if next > low && next < high { next } else { middle };
        }
        f64::midpoint(low, high)
    }
}

/// A share of a key's magnitude, some 32u, within which it counts as having reached a whole
/// one: the way there, whose instant and whose own terms round by as much, would otherwise
/// meet that key again a rounding after it passed it.
const AT: f64 = 3.6e-15;

/// The samples, 2⁴⁰, up to which a way without an end is looked at: more than any note lasts.
const FAR: f64 = 1_099_511_627_776.0;

/// A note whose bend, per-note pitch and portamento take it through the keys of a tuning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Through<'a> {
    /// The key at which it lies where the bend and the per-note pitch go: k′ and the keys that
    /// they add there.
    rest: Place<'a>,
}

impl<'a> Through<'a> {
    /// That of a note at a key after transposition, k′, which the bend and the per-note pitch
    /// take so many keys from there where they go; none where they are intervals of pitch,
    /// nor under 12-TET, where a key is one.
    #[must_use]
    pub fn new(place: Place<'a>, keys: f64, modulation: Modulation) -> Option<Self> {
        let through = modulation == Modulation::Keys && place.tuning().is_some();
        through.then(|| Self {
            rest: place.moved(keys),
        })
    }

    /// The key where the bend and the per-note pitch go.
    #[must_use]
    pub const fn rest(&self) -> Place<'a> {
        self.rest
    }

    /// How many octaves from its pitch at rest the note lies where it is so many keys from
    /// there ([`Place::octaves`]).
    #[must_use]
    pub fn octaves(&self, keys: f64) -> f64 {
        self.rest.octaves(keys)
    }

    /// What the bend and the per-note pitch make of its pitch from an instant on, and what a
    /// portamento adds to that, both along the lines of the tuning on which they lie there: the
    /// first so many keys from where they go and moving on by so many a sample, the second a
    /// glide's offset in keys and its rate, or keys that hold still; over so many samples at
    /// most, from τ samples into a walk on, which goes on by some.
    #[must_use]
    pub fn over(&self, bent: [f64; 2], held: f64, glide: (f64, f64), (samples, length): (f64, f64)) -> Bent {
        let [keys, slope] = bent;
        let way = Key {
            slope,
            ..Key::still(finite(self.rest.key() + keys))
        };
        let fixed = along(self.rest, &way, (samples, length));
        let (offset, rate) = glide;
        let moves = offset != 0.0 || held != 0.0;
        let ratio = if moves {
            let way = Key {
                value: finite(way.value + held),
                glide: offset,
                rate: if offset == 0.0 { 0.0 } else { rate },
                ..way
            };
            along(self.rest, &way, (samples, length))
        } else {
            fixed
        };
        Bent {
            slide: fixed.value,
            slide_slope: fixed.slope,
            beside: finite(ratio.value - fixed.value),
            beside_slope: finite(ratio.slope - fixed.slope),
            per_key: ratio.per_key,
            length: fixed.length.at_most(ratio.length),
        }
    }
}

/// What [`Through::over`] gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bent {
    /// The slide, how far the bend and the per-note pitch take the pitch from where it is at
    /// rest, in octaves, and its slope a sample: all that a fixed operator takes (MATH §2.3).
    pub slide: f64,
    /// Its slope.
    pub slide_slope: f64,
    /// What an operator in the ratio mode takes beside it, without a glide's offset.
    pub beside: f64,
    /// Its slope.
    pub beside_slope: f64,
    /// The octaves of each key of a glide's offset.
    pub per_key: f64,
    /// The samples for which these hold, up to where one of the two reaches the next whole
    /// key or turns back; where neither does within so many as were asked for, more than those,
    /// or infinitely many.
    pub length: f64,
}

/// A way of a note's key along a line of its tuning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Along {
    /// The octaves from a place's pitch to the way's start, without its glide's offset.
    pub value: f64,
    /// How much its line adds a sample.
    pub slope: f64,
    /// The octaves of a key on it.
    pub per_key: f64,
    /// The samples from its start to where it leaves the line or turns back; where it does
    /// neither within so many as were asked for, more than those, or infinitely many.
    pub length: f64,
}

/// A way of a key from τ samples into a walk on, in the octaves from a place's pitch: on the
/// line of the tuning on which it goes there, up to the next whole key that it reaches, to
/// where it turns back or for so many samples at most.
///
/// Its value is within the bounds of the line's and the place's pitches and some u of their
/// magnitudes, its instants within those of [`Key::crossing`] and of the key's turn, and the tuning
/// being continuous, what lies on their wrong side errs by the second order of that. Where it
/// leaves the line does not depend on how many samples are asked for, so that a walk over a
/// part of a span splits where the span's does.
pub(crate) fn along(place: Place<'_>, way: &Key, (samples, length): (f64, f64)) -> Along {
    let on = |ramp: &Ramp, end: f64| {
        let from = ramp.slope.mul_add(finite(way.value - ramp.key), ramp.pitch);
        Along {
            value: finite(from - place.pitch()),
            slope: finite(ramp.slope * way.slope),
            per_key: ramp.slope,
            length: end,
        }
    };
    // It turns once at most, and goes one way up to there and as its slope does from there
    // on. Where the turn comes so soon that the walk does not go on by it, it has passed it.
    let there = way.turn(FAR);
    let turn = there.filter(|&turn| samples + turn > samples);
    let end = turn.unwrap_or(f64::INFINITY);
    let turned = there.is_some() && turn.is_none();
    let (from, speed) = (way.at(0.0), if turned { way.slope } else { way.derivative(0.0) });
    let up = speed > 0.0 || (speed == 0.0 && way.slope > 0.0);
    let slack = AT * (from.abs() + way.value.abs() + 2.0 * (way.glide.abs() + Key::BEYOND));
    let mut whole = (if up { from + slack } else { from - slack }).floor();
    let tuning = place.tuning();
    let ramp_at = |whole: f64| tuning.map_or_else(|| Ramp::equal(place), |tuning: &Tuning| tuning.ramp(whole));
    loop {
        let ramp = ramp_at(whole);
        let next = ramp.ends[usize::from(up)];
        let Some((key, reached)) = next.and_then(|key| Some((key, reaches(way, key, up, (turn, length))?))) else {
            return on(&ramp, end);
        };
        if samples + reached > samples {
            return on(&ramp, reached.at_most(end));
        }
        // So soon that the walk does not go on by it: it has passed it.
        whole = if up { key } else { key - 1.0 };
    }
}

/// The samples to where a way that goes up or down reaches a key ahead of it before it turns
/// back: of a line as its quotient gives it, none where it holds still, and with a glide
/// between the last of 0, 1, 2, 4 … samples at which it has not passed the key and the next
/// ([`Key::crossing`]), none where that lies past so many.
fn reaches(way: &Key, key: f64, up: bool, (turn, length): (Option<f64>, f64)) -> Option<f64> {
    if way.glide == 0.0 || way.rate <= 0.0 {
        let moves = if up { way.slope > 0.0 } else { way.slope < 0.0 };
        return moves.then(|| way.crossing(key, 0.0, f64::MAX));
    }
    let passed = |samples: f64| {
        let at = way.at(samples);
        if up { at > key } else { at < key }
    };
    let last = turn.unwrap_or(FAR);
    let (mut before, mut after) = (0.0, last.at_most(1.0));
    while !passed(after) {
        if after >= last || after >= length {
            return None;
        }
        (before, after) = (after, (2.0 * after).at_most(last));
    }
    Some(way.crossing(key, before, after))
}

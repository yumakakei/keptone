// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Tunings (docs/MATH.md §2.1): the pitch of a key, a function of real note values,
//! which 12-TET gives ([`TwelveTet`]) or, on MIDI's 128 keys, the scale and the keyboard
//! mapping of Scala's files; and what the engine asks of either: whether a note of a key
//! sounds, the key on 12-TET's scale that the keyboard scalings take (§2.6), and the
//! intervals between keys and the keys of intervals, by which a glissando sounds and
//! begins (§7.3).
//!
//! A tuning of Scala's files is made off the audio thread, for what making it allocates; it
//! is one value, without memory of its own, which can be exchanged and dropped anywhere.
//! What it gives of a key takes a time that depends on nothing, and the key of an interval
//! one that grows with the keys between, 130 at most. Each function documents its error
//! against MATH's value at its binary64 inputs, in u = 2⁻⁵³; tests/tuning.rs measures
//! each against exact arithmetic on what the files say and mpmath's logarithms
//! (`scripts/tuning_references.py`).

use core::num::NonZeroUsize;

use keptone_math::{MinMax, log2};
use keptone_model::scala::{Key, Mapping, Pitch, Scale};

use crate::binary64::{count_f64, finite, floor_count};
use crate::pitch::TwelveTet;
use crate::steps::{between, lerp};

/// A tuning.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuning {
    /// 12-TET with A4 at `tuning.a4_hz`: the tuning, or the pitches of the keys that
    /// Scala's files leave to it.
    equal: TwelveTet,
    /// What Scala's files make of the keys, none where 12-TET tunes them all.
    mapped: Option<Mapped>,
}

/// What a scale and a keyboard mapping make of MIDI's 128 keys.
#[derive(Debug, Clone, PartialEq)]
struct Mapped {
    /// What each key takes.
    keys: [Tuned; 128],
    /// log₂ of the reference key's frequency, none where it is A4 at `tuning.a4_hz`.
    anchor: Option<f64>,
    /// The reference key kᵣ.
    reference: f64,
    /// The period P in keys.
    period: f64,
    /// Whether a key has no pitch.
    partial: bool,
    /// The pitches at the whole keys from −1 to 128, 12-TET's at both ends and those of
    /// the keys without one interpolated, between which the tuning is a line.
    line: [f64; 130],
    /// How much of an octave each of those moves for each that A4 does.
    leans: [f64; 130],
}

/// What a key takes of a scale and a mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tuned {
    /// A pitch, measured from the reference key's in octaves.
    Pitch(f64),
    /// None: the mapping leaves it unmapped.
    Unmapped,
    /// 12-TET's: it lies outside the keys that the mapping retunes.
    Outside,
}

/// The index of a whole key from −1 to 128 in [`Mapped::line`].
fn place(whole: f64) -> usize {
    usize::try_from(floor_count(whole + 1.0)).unwrap_or(usize::MAX)
}

/// A pitch of a scale above its 1/1 in octaves: cents over 1200, within u of itself, or
/// log₂ of a ratio, within 0.81 ulp of it.
fn octaves(pitch: &Pitch) -> f64 {
    match pitch {
        Pitch::Cents(cents) => cents.get() / 1200.0,
        Pitch::Ratio(ratio) => log2(ratio.get()),
    }
}

impl Mapped {
    /// The keys of a scale, twelve equal steps of an octave without one, on a mapping,
    /// linear without one. A scale of no pitch is its 1/1 alone, on every key.
    fn new(scale: Option<&Scale>, mapping: Option<&Mapping>, equal: TwelveTet) -> Self {
        // P₀ to P_N, the last the period.
        let mut pitches = vec![0.0];
        match scale {
            Some(scale) => pitches.extend(scale.pitches.iter().map(octaves)),
            None => pitches.extend((1_u8..=12).map(|step| f64::from(step) / 12.0)),
        }
        let count = NonZeroUsize::new(pitches.len() - 1).unwrap_or(NonZeroUsize::MIN);
        let period = pitches.last().copied().unwrap_or(0.0);
        let linear = Mapping::linear();
        let given = mapping.unwrap_or(&linear);
        let from = given.degree(given.reference(), count);
        let mut keys = [Tuned::Outside; 128];
        let mapped = given.first().get()..=given.last().get();
        for (key, tuned) in (0_u8..).map_while(Key::new).zip(&mut keys) {
            if !mapped.contains(&key.get()) {
                continue;
            }
            let degrees = given.degree(key, count).zip(from.as_ref());
            *tuned = degrees.map_or(Tuned::Unmapped, |(degree, from)| {
                let step = |step: usize| pitches.get(step).copied().unwrap_or(0.0);
                let within = finite(step(degree.step) - step(from.step));
                let periods = degree.periods.minus(&from.periods).to_f64();
                Tuned::Pitch(finite(periods.mul_add(period, within)))
            });
        }
        let mut mapped = Self {
            partial: keys.contains(&Tuned::Unmapped),
            keys,
            anchor: mapping.map(|mapping| log2(mapping.frequency().get())),
            reference: f64::from(given.reference().get()),
            period: if given.size().is_zero() {
                count_f64(u64::try_from(count.get()).unwrap_or(u64::MAX))
            } else {
                given.size().to_f64()
            },
            line: [0.0; 130],
            leans: [0.0; 130],
        };
        mapped.draw(equal);
        let own = if mapped.anchor.is_some() { 0.0 } else { 1.0 };
        mapped.leans = mapped.drawn(|_, pitch| if pitch.is_some() { own } else { 1.0 });
        mapped
    }

    /// The pitches at the whole keys, with 12-TET as it is.
    fn draw(&mut self, equal: TwelveTet) {
        let anchor = self.anchor.unwrap_or_else(|| equal.pitch(TwelveTet::REFERENCE_KEY));
        self.line = self.drawn(|key, pitch| pitch.map_or_else(|| equal.pitch(key), |pitch| finite(anchor + pitch)));
    }

    /// A number at each whole key from −1 to 128, of the key and the pitch that the scale gives
    /// it, none where it is 12-TET's; those between two that have one, where the mapping leaves
    /// them out, on the line that joins the two's.
    fn drawn(&self, of: impl Fn(f64, Option<f64>) -> f64) -> [f64; 130] {
        let count = |keys: usize| count_f64(u64::try_from(keys).unwrap_or(u64::MAX));
        let mut line = [0.0; 130];
        // The last key that had one, and its.
        let mut last = (0, 0.0);
        for index in 0..line.len() {
            let own = index.checked_sub(1).and_then(|key| self.keys.get(key));
            let pitch = match own {
                Some(Tuned::Pitch(pitch)) => Some(*pitch),
                Some(Tuned::Unmapped) => continue,
                Some(Tuned::Outside) | None => None,
            };
            let number = of(count(index) - 1.0, pitch);
            let gap = index - last.0;
            for between in 1..gap {
                line[last.0 + between] = lerp(count(between) / count(gap), last.1, number);
            }
            line[index] = number;
            last = (index, number);
        }
        line
    }

    /// The pitch at a whole key from −1 to 128.
    fn at(&self, whole: f64) -> f64 {
        self.line.get(place(whole)).copied().unwrap_or(0.0)
    }
}

impl Tuning {
    /// 12-TET with A4 at `a4_hz` hertz, above 0 (MATH §17).
    #[must_use]
    pub fn equal(a4_hz: f64) -> Self {
        Self {
            equal: TwelveTet::new(a4_hz),
            mapped: None,
        }
    }

    /// The tuning of Scala's files: a scale on a keyboard mapping; without a mapping, each
    /// of MIDI's keys the next degree of the scale, 1/1 at key 60 and key 69 at `a4_hz`
    /// hertz; without a scale, twelve equal steps of an octave; and 12-TET, with A4 at
    /// `a4_hz`, without either, as outside the keys that the mapping retunes.
    #[must_use]
    pub fn scala(scale: Option<&Scale>, mapping: Option<&Mapping>, a4_hz: f64) -> Self {
        let equal = TwelveTet::new(a4_hz);
        let given = scale.is_some() || mapping.is_some();
        Self {
            mapped: given.then(|| Mapped::new(scale, mapping, equal)),
            equal,
        }
    }

    /// log₂ of A4's frequency in hertz.
    #[must_use]
    pub const fn a4(&self) -> f64 {
        self.equal.a4()
    }

    /// How much of an octave a key's pitch moves for each that A4 does (MATH §2.1): all of it, but
    /// where a keyboard mapping gives a key of its own a frequency, to which the keys that it
    /// retunes hold.
    #[must_use]
    pub fn leans(&self, key: f64) -> f64 {
        match &self.mapped {
            Some(mapped) if mapped.anchor.is_some() && key > -1.0 && key < 128.0 => {
                between(key, |whole| mapped.leans.get(place(whole)).copied().unwrap_or(1.0))
            }
            _ => 1.0,
        }
    }

    /// Moves A4 to `a4_hz` hertz, and with it every pitch that it gives. It neither
    /// allocates nor frees.
    pub fn set_a4(&mut self, a4_hz: f64) {
        self.equal = TwelveTet::new(a4_hz);
        if let Some(mapped) = &mut self.mapped {
            mapped.draw(self.equal);
        }
    }

    /// It with A4 at a frequency whose log₂ in hertz is so much, a copy, which has no memory of its
    /// own.
    pub(crate) fn with_a4(&self, a4: f64) -> Self {
        let equal = TwelveTet::of(a4);
        let mut mapped = self.mapped.clone();
        if let Some(mapped) = &mut mapped {
            mapped.draw(equal);
        }
        Self { equal, mapped }
    }

    /// The key whose pitch its keyboard mapping measures the others from, kᵣ (MATH §2.6), A4's
    /// under 12-TET.
    pub(crate) fn reference(&self) -> f64 {
        self.mapped
            .as_ref()
            .map_or(TwelveTet::REFERENCE_KEY, |mapped| mapped.reference)
    }

    /// The pitch of a key.
    ///
    /// Under 12-TET as [`TwelveTet::pitch`] gives it, and so at every key outside the
    /// mapping. A key to which a scale gives a pitch lies some whole periods and the
    /// difference of two of the scale's pitches from the reference key. With I the
    /// interval between them, D that difference, A log₂ of the reference key's frequency
    /// and M the sum of the magnitudes of those periods' length and of the two pitches,
    /// its pitch A + I is within u(|A + I| + 1.62|A| + |I| + |D| + 1.62M) of it, but for
    /// terms of the order of u²: the roundings of the sum, of the fused product that gives
    /// I and of D, log₂'s 0.81 ulp, and that of each of the scale's pitches, at most 1.62u
    /// of itself; and u times the periods' length more where their count lies beyond 2⁵³.
    /// Between two keys that have a pitch, and at one that has none, it is within the
    /// larger of their two bounds and 8u times the larger magnitude of their pitches, the
    /// roundings of two interpolations.
    #[must_use]
    pub fn pitch(&self, key: f64) -> f64 {
        match &self.mapped {
            Some(mapped) if key > -1.0 && key < 128.0 => between(key, |whole| mapped.at(whole)),
            _ => self.equal.pitch(key),
        }
    }

    /// Whether a note of a key sounds: at a whole key where the tuning gives the key a
    /// pitch, and always between two.
    #[must_use]
    pub fn sounds(&self, key: f64) -> bool {
        let Some(mapped) = self.mapped.as_ref().filter(|mapped| mapped.partial) else {
            return true;
        };
        let whole = (0.0..128.0).contains(&key) && key.floor() >= key;
        !whole || mapped.keys.get(place(key) - 1) != Some(&Tuned::Unmapped)
    }

    /// Whether every key has a pitch.
    #[must_use]
    pub fn full(&self) -> bool {
        self.mapped.as_ref().is_none_or(|mapped| !mapped.partial)
    }

    /// Its period P in keys, by which `tuning.transpose_octave = period` moves an octave of
    /// a shift: 12 under 12-TET, the mapping's size, or the scale's count of pitches on a
    /// linear one.
    #[must_use]
    pub fn period(&self) -> f64 {
        self.mapped.as_ref().map_or(TwelveTet::PERIOD, |mapped| mapped.period)
    }

    /// The key of 12-TET's scale that a key's pitch lies at from the reference key kᵣ (MATH
    /// §2.6): kᵣ + 12(tuning(k) − tuning(kᵣ)), and the key itself under 12-TET.
    ///
    /// Within 12 times the two pitches' bounds and u(|k| + 12|tuning(k) − tuning(kᵣ)|) of
    /// it, the difference's and the fused product's roundings.
    #[must_use]
    pub fn measured(&self, key: f64) -> f64 {
        self.mapped.as_ref().map_or(key, |mapped| {
            let interval = finite(self.pitch(key) - self.pitch(mapped.reference));
            finite(12.0_f64.mul_add(interval, mapped.reference))
        })
    }

    /// The key at which it has a pitch, in octaves as [`Tuning::pitch`] gives it (MATH
    /// §2.1), a real number: under 12-TET [`TwelveTet::key`]'s, and else the nearest to that
    /// one, on the side on which the pitch lies from that key's, that has it: the pitch there
    /// within the bounds of the pitches about it and 8u times the largest magnitude of them of
    /// the one asked for.
    #[must_use]
    pub fn key(&self, pitch: f64) -> f64 {
        let equal = self.equal.key(pitch);
        if self.mapped.is_none() {
            return equal;
        }
        finite(equal + self.toward(equal, pitch))
    }

    /// How many keys from a key the pitch lies that is some octaves from the key's
    /// ([`Tuning::toward`]).
    fn keys(&self, key: f64, octaves: f64) -> f64 {
        self.toward(key, finite(self.pitch(key) + octaves))
    }

    /// How many keys from a key a pitch lies (MATH §7.3), to the nearest key, between whole
    /// ones too, that has it: above the key where the pitch lies above its and below it where
    /// it lies below, which 12-TET's keys on either side of the mapping's always hold. The
    /// pitch there lies within the bounds of the pitches about it and 8u times the largest
    /// magnitude of them of the pitch asked for.
    fn toward(&self, key: f64, goal: f64) -> f64 {
        let start = self.pitch(key);
        let up = goal > start;
        if !up && goal >= start {
            return 0.0;
        }
        // From whole key to whole key, up to the first cell that takes the pitch.
        let (mut from, mut pitch) = (key, start);
        loop {
            let next = if up {
                (from.floor() + 1.0).at_least(-1.0)
            } else {
                (from.ceil() - 1.0).at_most(128.0)
            };
            if !(-1.0..=128.0).contains(&next) {
                return finite(self.equal.key(goal) - key);
            }
            let there = self.pitch(next);
            if (up && there >= goal) || (!up && there <= goal) {
                let part = (goal - pitch) / (there - pitch);
                return finite(part.mul_add(next - from, from) - key);
            }
            (from, pitch) = (next, there);
        }
    }
}

/// A key in a tuning: the one at which a voice's note lies, k′, whole or between two
/// (MATH §2.1), and what lies some keys or some octaves from it. Under 12-TET a key is a
/// twelfth of an octave, whatever the key, so that a key alone is a place there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place<'a> {
    /// The key.
    key: f64,
    /// The tuning, none where it is 12-TET.
    tuning: Option<&'a Tuning>,
}

impl From<f64> for Place<'_> {
    /// A key under 12-TET.
    fn from(key: f64) -> Self {
        Self { key, tuning: None }
    }
}

impl<'a> Place<'a> {
    /// A key in a tuning.
    #[must_use]
    pub fn new(key: f64, tuning: &'a Tuning) -> Self {
        Self {
            key,
            tuning: tuning.mapped.is_some().then_some(tuning),
        }
    }

    /// The key.
    #[must_use]
    pub const fn key(&self) -> f64 {
        self.key
    }

    /// The key of 12-TET's scale at its pitch ([`Tuning::measured`]).
    #[must_use]
    pub fn measured(&self) -> f64 {
        self.tuning.map_or(self.key, |tuning| tuning.measured(self.key))
    }

    /// How many octaves from it the key lies that is some keys from it: a twelfth of them
    /// under 12-TET, within u of itself; and else the difference of the two keys' pitches,
    /// within the bounds of the two and u of itself.
    #[must_use]
    pub fn octaves(&self, keys: f64) -> f64 {
        self.tuning.map_or(keys / 12.0, |tuning| {
            finite(tuning.pitch(finite(self.key + keys)) - tuning.pitch(self.key))
        })
    }

    /// How many keys of 12-TET's scale from it, twelve to an octave (MATH §2.6), the key lies
    /// that is some keys from it: those keys under 12-TET, and else twelve for each of the
    /// octaves between the two ([`Place::octaves`]), within u of itself more.
    #[must_use]
    pub fn semitones(&self, keys: f64) -> f64 {
        if self.tuning.is_none() {
            keys
        } else {
            finite(12.0 * self.octaves(keys))
        }
    }

    /// How many keys from it the pitch lies that is some octaves from its own (MATH §7.3):
    /// twelve for each octave under 12-TET, within u of themselves; and else to the nearest
    /// key that has the pitch, on the side on which it lies ([`Tuning::pitch`]'s inverse
    /// from the key on): the pitch there within the bounds of the pitches about it and 8u
    /// times the largest magnitude of them of the one asked for.
    #[must_use]
    pub fn keys(&self, octaves: f64) -> f64 {
        self.tuning
            .map_or(finite(12.0 * octaves), |tuning| tuning.keys(self.key, octaves))
    }

    /// Whether the key that lies some keys from it has a pitch of its own
    /// ([`Tuning::sounds`]).
    #[must_use]
    pub fn sounds(&self, keys: f64) -> bool {
        self.tuning.is_none_or(|tuning| tuning.sounds(finite(self.key + keys)))
    }

    /// Whether every key has a pitch ([`Tuning::full`]).
    #[must_use]
    pub fn full(&self) -> bool {
        self.tuning.is_none_or(Tuning::full)
    }

    /// Its tuning, none where it is 12-TET.
    pub(crate) const fn tuning(&self) -> Option<&'a Tuning> {
        self.tuning
    }

    /// The key that lies so many keys from it, in the same tuning.
    #[must_use]
    pub fn moved(&self, keys: f64) -> Self {
        Self {
            key: finite(self.key + keys),
            tuning: self.tuning,
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The portamento of docs/MATH.md §7.3: its speed from its time, and a voice's
//! glide toward its target, by the law dd/dt = −κ(1 + 4d) in closed form from
//! its last anchor, or, with glissando, at a constant speed in keys, the key
//! heard stepping a whole key toward the glide. Each is a function of
//! continuous time whose changes lie at instants that it gives in their order,
//! which the voice ends before it reads them (MATH §0.3). Which voices glide,
//! and from where, the part's poly and mono modes say (§7.3), as the voice
//! gives them.
//!
//! Each function documents its error against the law's exact value at its
//! binary64 inputs; tests/portamento.rs measures each against exact values
//! (`scripts/portamento_references.py`).

use std::f64::consts::{LN_2, LOG2_E};

use keptone_math::{MinMax, exp2m1, log2p1};

use crate::binary64::finite;
use crate::peg;
use crate::time::{Instant, Quantum};
use crate::tuning::Place;

/// 2⁵³: the most steps that a glissando counts at once.
const STEPS: f64 = 9_007_199_254_740_992.0;

/// κ of MATH §7.3, the portamento's speed in octaves a second at a TIME: the
/// pitch envelope's speed of the rate 99 − TIME, pr\[99 − TIME\]·F/8192 (MATH
/// §5), between and beyond its steps as §5 takes it; from TIME 1 down to 0 the
/// glide's time scale 1/κ falls linearly to 0, κ is κ(1)/TIME, taken at
/// binary64's largest finite number where it lies beyond it; and none at or
/// below 0, where there is no glide, the firmware taking its fastest rate at
/// TIME 0 \[AJXS-ROM `VOICE_ADD_POLY`\].
///
/// From TIME 1 on, the pitch envelope's speed at 99 − TIME as it rounds, exact
/// where TIME lies from 49.5 to 198 and within u|99 − TIME| of itself
/// elsewhere, within that speed's bound (`peg::speed`); below 1, the speed at
/// 98 within 3u and the quotient within u: within 4u.
#[must_use]
pub fn speed(time: f64) -> Option<f64> {
    if time <= 0.0 {
        None
    } else if time < 1.0 {
        Some(finite(peg::speed(98.0) / time))
    } else {
        Some(peg::speed(99.0 - time))
    }
}

/// The unit of a glide's offset (MATH §7.3): octaves where the portamento moves
/// the pitch, keys where it moves the note value (`tuning.modulation = keys`,
/// MATH §2.1), 12 to an octave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Octaves of pitch.
    Octaves,
    /// Keys of the note value, 12 to an octave.
    Keys,
}

impl Unit {
    /// A quarter of an octave in the unit, which scales the glide's law.
    pub(crate) const fn quarter(self) -> f64 {
        match self {
            Self::Octaves => 0.25,
            Self::Keys => 3.0,
        }
    }
}

/// A voice's portamento as its pitch takes it (MATH §7.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Portamento {
    /// None: the voice sounds its note's own pitch.
    Still,
    /// A glide, in octaves or in keys.
    Glide(Glide),
    /// A glissando, in keys.
    Glissando(Glissando),
}

impl Portamento {
    /// The instant of its next change: a glide's arrival or a glissando's next
    /// step.
    pub(crate) const fn end(&self) -> Option<Instant> {
        match self {
            Self::Still => None,
            Self::Glide(glide) => glide.end(),
            Self::Glissando(glissando) => glissando.end(),
        }
    }

    /// Its changes at or before an instant: a glide's arrival, and a
    /// glissando's steps in closed form (`Glissando::advance`).
    pub fn advance(&mut self, to: Instant) {
        match self {
            Self::Still => {}
            Self::Glide(glide) => {
                if glide.end().is_some_and(|end| end <= to) {
                    glide.next();
                }
            }
            Self::Glissando(glissando) => glissando.advance(to),
        }
    }

    /// Makes its changes up to a place in a quantum, with the one whose instant rounds to it.
    pub(crate) fn pass(&mut self, quantum: Quantum, place: f64) {
        self.advance(quantum.at(place));
        if self.end().is_some_and(|end| quantum.place(end) <= place) {
            match self {
                Self::Still => {}
                Self::Glide(glide) => glide.next(),
                Self::Glissando(glissando) => glissando.next(),
            }
        }
    }

    /// Goes on, from where it has come to over a stretch of time from an instant to another on
    /// which its TIME was on its way, at another speed in octaves a second, none where there is no
    /// glide: from so much of its law's progress ([`Glide::carry`], [`Glissando::carry`]), and
    /// whether that has brought it to its next change.
    pub(crate) fn carry(
        &mut self,
        span: (Instant, Instant),
        (made, changes): (f64, bool),
        speed: Option<f64>,
        sample_rate: f64,
        target: Place<'_>,
    ) {
        match (self, speed) {
            (Self::Still, _) => {}
            (still, None) => *still = Self::Still,
            (Self::Glide(glide), Some(speed)) => glide.carry(span, (made, changes), speed, sample_rate),
            (Self::Glissando(glissando), Some(speed)) => {
                glissando.carry(span, (made, changes), speed, sample_rate, target);
            }
        }
    }

    /// Its offset at an instant in octaves, once [`Portamento::advance`] has
    /// taken it there: a glide's, that of a glide in keys being the tuning's at the key that
    /// it has reached, or that of a glissando's key that sounds, toward the key of a place.
    #[must_use]
    pub fn octaves(&self, at: Instant, place: Place<'_>) -> f64 {
        match self {
            Self::Still => 0.0,
            Self::Glide(glide) if glide.unit() == Unit::Keys => place.octaves(glide.offset(at)),
            Self::Glide(glide) => glide.offset(at),
            Self::Glissando(glissando) => place.octaves(glissando.sounding(place)),
        }
    }

    /// How many keys from the key of a place it has its note at an instant, once
    /// [`Portamento::advance`] has taken it there: those of a glide in keys and of a
    /// glissando, and those at which the pitch of a glide in octaves lies ([`Place::keys`]).
    #[must_use]
    pub fn reached(&self, at: Instant, place: Place<'_>) -> f64 {
        match self {
            Self::Still => 0.0,
            Self::Glide(glide) if glide.unit() == Unit::Keys => glide.offset(at),
            Self::Glide(glide) => place.keys(glide.offset(at)),
            Self::Glissando(glissando) => glissando.sounding(place),
        }
    }
}

/// A glide of MATH §7.3 toward its target without glissando: the offset from
/// the target, whose distance d falls by dd/dt = −κ(1 + 4d) in octaves to 0,
/// in closed form from its anchor, d(t) = d₀ + (d₀ + q)·(e^(−4κt) − 1), q a
/// quarter of an octave in its unit, until it reaches 0 at
/// t* = ln(1 + d₀/q)/(4κ).
///
/// Its offset at an instant is within u(|d₀ + q|(2.01|m| + 3x·e^(−x)) + |d|)
/// of its exact value at its binary64 anchor, x = 4κt and m = e^(−x) − 1: 4κt
/// is within 3u of itself, the product by the samples and by log₂ e, and
/// exp2m1 within 0.504 ulp, d₀ + q within u and the fused step within u|d|;
/// so within 4.12u(d₀ + q) at most. 4κ/fₑ is within u of itself beside κ's
/// error, and the arrival within 5.02u of t* relatively, that u among them,
/// and u more where q is 3, d₀/q's rounding, beside the rounding of its
/// instant (`Instant::after`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    /// The instant of its anchor: its start or its last change.
    start: Instant,
    /// The offset from the target there, its sign the side the glide comes
    /// from.
    offset: f64,
    /// 4κ/fₑ, a sample's part of the law's rate.
    rate: f64,
    /// The unit of its offset.
    unit: Unit,
    /// The instant at which it reaches its target, if it does.
    end: Option<Instant>,
}

impl Glide {
    /// A glide from an instant on, from an offset from its target in a unit,
    /// at a speed κ in octaves a second ([`speed`]), at the engine's rate.
    #[must_use]
    pub fn new(at: Instant, offset: f64, speed: f64, unit: Unit, sample_rate: f64) -> Self {
        Self::anchored(at, offset, finite(4.0 * speed / sample_rate), unit)
    }

    /// A glide anchored at an instant at a sample's part of its rate.
    fn anchored(at: Instant, offset: f64, rate: f64, unit: Unit) -> Self {
        let distance = offset.abs();
        let end = if distance > 0.0 && rate > 0.0 {
            at.after(LN_2 * log2p1(distance / unit.quarter()) / rate)
        } else {
            None
        };
        Self {
            start: at,
            offset,
            rate,
            unit,
            end,
        }
    }

    /// The offset from the target at an instant at or after its anchor, in its
    /// unit: d₀ + (d₀ + q)·(e^(−4κt) − 1) with the offset's sign, and 0 from
    /// where it reaches the target on.
    #[must_use]
    pub fn offset(&self, at: Instant) -> f64 {
        let samples = at.samples_since(self.start).at_least(0.0);
        let from = self.offset.abs();
        let falling = exp2m1(-(self.rate * samples) * LOG2_E);
        let distance = (from + self.unit.quarter()).mul_add(falling, from).at_least(0.0);
        distance.copysign(self.offset)
    }

    /// The instant at which it reaches its target, if it has not and does:
    /// none where it lies at the target or does not move.
    #[must_use]
    pub const fn end(&self) -> Option<Instant> {
        self.end
    }

    /// The unit of its offset.
    #[must_use]
    pub const fn unit(&self) -> Unit {
        self.unit
    }

    /// 4κ/fₑ, the rate of its law a sample, at which e^(−4κt) falls.
    #[must_use]
    pub const fn rate(&self) -> f64 {
        self.rate
    }

    /// Reaches its target at its end: from there on its offset is 0.
    pub fn next(&mut self) {
        if let Some(end) = self.end {
            *self = Self {
                start: end,
                offset: 0.0,
                rate: self.rate,
                unit: self.unit,
                end: None,
            };
        }
    }

    /// A change of its target at an instant, which moves the offset by a shift
    /// in its unit (MATH §7.3): re-anchored there from the pitch there.
    pub fn retarget(&mut self, at: Instant, shift: f64) {
        *self = Self::anchored(at, finite(self.offset(at) + shift), self.rate, self.unit);
    }

    /// Goes on from the end of a stretch of time over which its speed moved, 4∫κ dt of the law's
    /// progress further, at its target where that has brought it there.
    fn carry(&mut self, (from, to): (Instant, Instant), (made, arrives): (f64, bool), speed: f64, sample_rate: f64) {
        let (offset, quarter) = (self.offset(from), self.unit.quarter());
        let distance = if arrives {
            0.0
        } else {
            let falling = exp2m1(-made * LOG2_E);
            (offset.abs() + quarter).mul_add(falling, offset.abs()).at_least(0.0)
        };
        *self = Self::new(to, distance.copysign(offset), speed, self.unit, sample_rate);
    }

    /// A change of its speed at an instant (MATH §7.3): re-anchored there from
    /// the pitch there.
    pub fn set_speed(&mut self, at: Instant, speed: f64, sample_rate: f64) {
        *self = Self::new(at, self.offset(at), speed, self.unit, sample_rate);
    }
}

/// A glissando of MATH §7.3: a glide of its own toward the target in keys at
/// a constant speed, 36κ keys a second, and the key heard, which steps a
/// whole key toward that glide each time the glide lies a whole key from it,
/// and takes the target when the glide reaches it, as the firmware moves its
/// glissando's pitch \[AJXS-ROM `PORTA_PROCESS`\]. The key heard is constant
/// between those instants, which [`Glissando::end`] gives in their order. A
/// change keeps the glide where it lies between keys and the key heard
/// (MATH §7.3). Where the tuning gives the key heard no pitch, the one that sounds is the
/// last before it that has one ([`Glissando::sounding`]).
///
/// Its speed in keys a sample, 36κ/fₑ, is within 2u of itself beside κ's
/// error; an instant at which the key heard changes lies within u(|h − g| +
/// |n|)/v of its exact value at its binary64 anchor, h and g the key heard and
/// the glide there, n the distance that the glide covers and v the speed, and
/// 3u of it relatively more, beside the rounding of its instant
/// (`Instant::after`); the glide at an instant within u(|g| + 2vΔ) of its
/// exact value; the key heard within u of itself, one sum from the anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glissando {
    /// The instant of its anchor: its start or its last change.
    start: Instant,
    /// The glide's offset from the target there, in keys.
    glide: f64,
    /// The key heard's offset from the target there.
    heard: f64,
    /// The offset from the target of the key that sounds there, the key heard's but where
    /// the tuning gives that one no pitch.
    sounded: f64,
    /// The whole keys that the key heard has stepped since the anchor.
    steps: f64,
    /// Its speed in keys a sample, 36κ/fₑ.
    step: f64,
    /// The instant at which the key heard next changes, if it does.
    end: Option<Instant>,
}

impl Glissando {
    /// A glissando from an instant on, its glide and its key heard at an offset
    /// from its target in keys, at a speed κ in octaves a second ([`speed`]),
    /// at the engine's rate.
    #[must_use]
    pub fn new(at: Instant, offset: f64, speed: f64, sample_rate: f64) -> Self {
        let step = finite(finite(36.0 * speed) / sample_rate);
        Self::anchored(at, offset, [offset; 2], step)
    }

    /// A glissando anchored at an instant with its glide, its key heard and the key that
    /// sounds.
    fn anchored(at: Instant, glide: f64, [heard, sounded]: [f64; 2], step: f64) -> Self {
        let mut glissando = Self {
            start: at,
            glide,
            heard,
            sounded,
            steps: 0.0,
            step,
            end: None,
        };
        glissando.end = glissando.next_end();
        glissando
    }

    /// The direction in which the glide moves: up where it lies below the
    /// target.
    fn direction(&self) -> f64 {
        if self.glide < 0.0 { 1.0 } else { -1.0 }
    }

    /// Whether the key heard steps before the glide reaches its target: the key
    /// after the step still lies on the glide's side of the target.
    fn steps_first(&self) -> bool {
        self.steps + 1.0 < -self.direction() * self.heard
    }

    /// The instant of the next change of the key heard: the glide a whole key
    /// beyond it, or the glide at the target; none where the glide has
    /// reached the target or does not move.
    fn next_end(&self) -> Option<Instant> {
        if self.glide == 0.0 {
            return (self.heard != 0.0).then_some(self.start);
        }
        if self.step <= 0.0 {
            return None;
        }
        if self.steps_first() {
            self.step_at(self.steps)
        } else {
            self.start.after(-self.direction() * self.glide / self.step)
        }
    }

    /// The instant of the key heard's step from a count of whole keys stepped
    /// since the anchor to one more: the glide a whole key beyond the key heard
    /// after that count. Non-decreasing in the count, as every rounding on the
    /// way is.
    fn step_at(&self, steps: f64) -> Option<Instant> {
        let samples = finite(self.direction().mul_add(finite(self.heard - self.glide), steps + 1.0)) / self.step;
        self.start.after(samples)
    }

    /// The steps that the key heard takes from the anchor's count before the
    /// glide reaches its target: from s to s + 1 while s + 1 lies short of the
    /// target, at most 2⁵³, beyond which a count is no integer of binary64's.
    fn possible(&self) -> f64 {
        let reach = -self.direction() * self.heard;
        (reach.ceil() - 1.0 - self.steps).clamp(0.0, STEPS)
    }

    /// The steps of [`Glissando::possible`] whose instants lie at or before an
    /// instant, by bisection, the instants being non-decreasing: at most 54
    /// halvings, however many steps they are. The middle of [low, high] is
    /// low + ⌊(high − low + 1)/2⌋, exact for the whole numbers of [0, 2⁵³]
    /// and above low wherever high is: ⌊(low + high + 1)/2⌋, whose sum passes
    /// 2⁵³ once the steps pass 2⁵², rounds an odd sum to an even one and can
    /// give low itself, where the bisection would not end.
    fn steps_by(&self, at: Instant) -> f64 {
        if self.glide == 0.0 || self.step <= 0.0 {
            return 0.0;
        }
        let (mut low, mut high) = (0.0, self.possible());
        while high > low {
            let middle = low + f64::midpoint(high - low, 1.0).floor();
            if self
                .step_at(self.steps + middle - 1.0)
                .is_some_and(|instant| instant <= at)
            {
                low = middle;
            } else {
                high = middle - 1.0;
            }
        }
        low
    }

    /// The changes of the key heard at or before an instant, made at once: the
    /// state that [`Glissando::next`] at each [`Glissando::end`] up to it leaves,
    /// its steps counted by bisection, so that the work does not grow with
    /// them (MATH §2.5), and then the glide's arrival, or the key heard taking
    /// the target at once, where that lies at or before the instant.
    pub fn advance(&mut self, to: Instant) {
        let steps = self.steps_by(to);
        if steps > 0.0 {
            self.steps += steps;
            self.end = self.next_end();
        }
        let arrives = self.glide == 0.0 || !self.steps_first();
        if arrives && self.end.is_some_and(|end| end <= to) {
            self.next();
        }
    }

    /// The key heard's offset from the target at an instant at or after its
    /// anchor, in keys: [`Glissando::offset`] after [`Glissando::advance`] to
    /// the instant.
    #[must_use]
    pub fn offset_at(&self, at: Instant) -> f64 {
        let mut advanced = *self;
        advanced.advance(at);
        advanced.offset()
    }

    /// The key heard's offset from the target, in keys, from its last change
    /// to its next ([`Glissando::end`]).
    #[must_use]
    pub fn offset(&self) -> f64 {
        self.stepped(self.steps)
    }

    /// The key heard's offset after so many steps from the anchor.
    fn stepped(&self, steps: f64) -> f64 {
        finite(self.direction().mul_add(steps, self.heard))
    }

    /// The offset from the target of the key that sounds, in keys, from the key heard's last
    /// change to its next (MATH §7.3): the key heard's, or, where the tuning gives it no
    /// pitch, the last's before it that has one, back to the one that sounded at the anchor.
    /// `target` is the target's key in its tuning, which sounds whether it has a pitch or
    /// not. Only MIDI's 128 keys can have none, so that it looks at 129 keys at most, from
    /// the key heard back one by one: each lies between the anchor's key and the target, so
    /// that its offset is exact, as a count of steps less one is not beyond 2⁵³.
    #[must_use]
    pub fn sounding(&self, target: Place<'_>) -> f64 {
        let heard = self.offset();
        if target.full() || (self.glide == 0.0 && self.heard == 0.0) {
            return heard;
        }
        (0..=128_u8)
            .map(f64::from)
            .take_while(|&back| back < self.steps)
            .map(|back| finite(self.direction().mul_add(-back, heard)))
            .find(|&offset| target.sounds(offset))
            .unwrap_or(self.sounded)
    }

    /// How many keys its glide goes from an instant to which it has come before the key heard next
    /// changes, none where that has the target.
    pub(crate) fn left(&self, at: Instant) -> Option<f64> {
        let (glide, heard, direction) = (self.glide(at), self.offset(), self.direction());
        if heard == 0.0 {
            None
        } else if 1.0 < -direction * heard {
            // The key after the step still lies short of the target.
            Some(direction.mul_add(heard - glide, 1.0))
        } else {
            Some(-direction * glide)
        }
    }

    /// Goes on from the end of a stretch of time over which its speed moved, its glide 36∫κ dt
    /// keys further, the key heard changed where that has brought it to its next change.
    fn carry(
        &mut self,
        (from, to): (Instant, Instant),
        (made, changes): (f64, bool),
        speed: f64,
        sample_rate: f64,
        target: Place<'_>,
    ) {
        let direction = self.direction();
        let (mut heard, mut sounded) = (self.offset(), self.sounding(target));
        let mut glide = finite(direction.mul_add(made, self.glide(from)));
        if changes && 1.0 < -direction * heard {
            heard += direction;
            glide = heard;
            if target.sounds(heard) {
                sounded = heard;
            }
        } else if changes {
            (glide, heard, sounded) = (0.0, 0.0, 0.0);
        }
        *self = Self::anchored(to, glide, [heard, sounded], finite(finite(36.0 * speed) / sample_rate));
    }

    /// The glide's offset from the target at an instant at or after its
    /// anchor, in keys: the anchor's moved at its speed toward the target, and
    /// 0 from where it reaches the target on.
    #[must_use]
    pub fn glide(&self, at: Instant) -> f64 {
        let samples = at.samples_since(self.start).at_least(0.0);
        let direction = self.direction();
        let glide = finite((direction * self.step).mul_add(samples, self.glide));
        if direction * glide >= 0.0 { 0.0 } else { glide }
    }

    /// The instant at which the key heard next changes, if it does.
    #[must_use]
    pub const fn end(&self) -> Option<Instant> {
        self.end
    }

    /// Changes the key heard at its end: a whole key toward the glide, or the
    /// target where the glide reaches it.
    pub fn next(&mut self) {
        let Some(end) = self.end else {
            return;
        };
        if self.glide != 0.0 && self.steps_first() {
            self.steps += 1.0;
            self.end = self.next_end();
        } else {
            *self = Self {
                start: end,
                glide: 0.0,
                heard: 0.0,
                sounded: 0.0,
                steps: 0.0,
                step: self.step,
                end: None,
            };
        }
    }

    /// A change of its target at an instant, which moves its offsets by a
    /// shift in keys (MATH §7.3): re-anchored there, its glide, its key
    /// heard and the key that sounds kept, `target` the one before the change.
    pub fn retarget(&mut self, at: Instant, shift: f64, target: Place<'_>) {
        let glide = finite(self.glide(at) + shift);
        let keys = [self.offset(), self.sounding(target)].map(|offset| finite(offset + shift));
        *self = Self::anchored(at, glide, keys, self.step);
    }

    /// A new tuning at an instant, `target`'s before it and after it (MATH §2.1, §7.3):
    /// re-anchored there, its glide and its key heard kept. The key heard sounds where the
    /// new tuning gives it a pitch, and else the one that sounded goes on.
    pub fn retune(&mut self, at: Instant, [old, new]: [Place<'_>; 2]) {
        let (glide, heard) = (self.glide(at), self.offset());
        let sounded = if new.sounds(heard) { heard } else { self.sounding(old) };
        *self = Self::anchored(at, glide, [heard, sounded], self.step);
    }

    /// A change of its speed at an instant (MATH §7.3): re-anchored there, its
    /// glide, its key heard and the key that sounds kept.
    pub fn set_speed(&mut self, at: Instant, speed: f64, sample_rate: f64, target: Place<'_>) {
        let (glide, keys) = (self.glide(at), [self.offset(), self.sounding(target)]);
        *self = Self::anchored(at, glide, keys, finite(finite(36.0 * speed) / sample_rate));
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The LFO (docs/MATH.md §6): its frequency from its speed, its phase in closed
//! form from its last start, its waves, the sample-and-hold values that it
//! draws from the random source at each wrap of its phase and each reset, and
//! the fade of its delay, each a function of continuous time, the speed and the
//! delay at rest or on their way to new values in lines (§0.8).
//!
//! Each function documents its error against the law's exact value at its
//! binary64 inputs; tests/lfo.rs measures each against exact values
//! (`scripts/lfo_references.py`). A part's LFO and, under `lfo.scope = voice`,
//! each voice's are values of [`Lfo`], which the part or the voice drives at
//! its key-ons and changes (MATH §6.5).

use std::f64::consts::{LN_2, LOG2_E};

use keptone_math::eft::two_product;
use keptone_math::{MinMax, exp2, exp2m1, log2, log2p1, sin2pi};
use keptone_model::voice::Wave;

use crate::binary64::{count_f64, finite, floor_count, same, scaled};
use crate::positions::{Pace, Way};
use crate::random;
use crate::steps::{lerp, scale_value};
use crate::time::Instant;

/// The rate F of the firmware's timer, 9.4265 MHz/(8·3165), correctly rounded
/// (MATH §5, §6.1).
const TICK: f64 = f64::from_bits(0x4077_44b6_cca3_6315);

/// 2⁵³ turns a sample, from which the phase stands still (MATH §6.1).
const STILL: f64 = 9_007_199_254_740_992.0;

/// The advance of the phase in turns a tick at a whole speed S of 0 or more
/// (MATH §6.1) \[AJXS-ROM `PATCH_ACTIVATE_SCALE_LFO_SPEED`\]: the firmware's
/// increment of its 16-bit phase over 2¹⁶, the increment 11·max(1, a) for
/// a = ⌊165S/64⌋ below 160 and a·(11 + ⌊(a − 160)/4⌋) from 160 on; +∞ where it
/// lies beyond binary64's largest finite number, the frequency then lying
/// beyond it too.
///
/// a takes its floor of an exact value ([`scale_value`]): it is exact below
/// 2⁵³ and within 2u of itself beyond, where ⌊(a − 160)/4⌋ is within 7u of
/// itself, its argument within 3u of the exact one and the floor of a value
/// from 2⁵¹ on at most 2⁻⁵¹ of that value from the exact one's floor, and 11
/// added within u more. So the advance is exact where the increment is below
/// 2⁵³, S below 7.36·10⁷; within u of itself, the product's rounding, where a
/// is below 2⁵³, S below 3.49·10¹⁵; and within 11u beyond.
fn advance(speed: f64) -> f64 {
    let a = scale_value(speed);
    if a < 160.0 {
        11.0 * a.at_least(1.0) / 65536.0
    } else {
        a / 65536.0 * (11.0 + ((a - 160.0) / 4.0).floor())
    }
}

/// The frequency f of MATH §6.1 at a speed S, in hertz: F times the advance of
/// the phase a tick at whole speeds, a period of 16.0 s at 0 and 49.25 Hz at
/// 99, and between them in log f (MATH §0.6); below 0 halving at each step,
/// f(0)·2^S, and above 99 the law as written. A frequency beyond binary64's
/// largest finite number, from S = 1.38·10¹⁵⁵ on, is taken at it.
///
/// Let e be the advance's error: 0 where the increments are below 2⁵³, S below
/// 7.36·10⁷; u where a is below 2⁵³, S below 3.49·10¹⁵; and 11u beyond. At a
/// whole speed F, within u of the timer's rate, and the advance multiply with
/// one rounding: within 2u + e relatively. Between whole speeds n and n + 1,
/// f = f(n)·2^(tL), t the speed's part and L the log₂ of the advances'
/// quotient, at most log₂ 2.5, from S = 1 to 2: the quotient is within 2e + u
/// of itself; its log₂ within 0.504 ulp, 1.01u|L|, of the log₂ of that, which
/// lies within (2e + u)/ln 2 of L; t times it within u·t|L|; 2 to the exponent
/// so found within ln 2 times the exponent's error of 2^(tL), and exp2 within
/// 0.505 ulp, 1.01u, of that; and the advance below within e, two products
/// within u each and F within u: within u(4.01 + t + 1.4t|L|) + e(1 + 2t)
/// relatively. Below 0, F·11/2¹⁶ within 2u, 2^S within 1.01u and their
/// product's rounding: within 4.01u relatively, and 2⁻¹⁰⁷⁴ absolutely where f
/// is subnormal, S below −1018.
#[must_use]
pub fn frequency(speed: f64) -> f64 {
    if speed < 0.0 {
        return TICK * advance(0.0) * exp2(speed);
    }
    let whole = speed.floor();
    let below = advance(whole);
    let part = speed - whole;
    let per_tick = if part > 0.0 {
        below * exp2(part * log2(advance(whole + 1.0) / below))
    } else {
        below
    };
    finite(TICK * per_tick)
}

/// ℓ of MATH §6.2 of a wave at a phase φ in [0, 1), the sample-and-hold value
/// held being `held`: triangle |4φ − 2| − 1, +1 at 0 and −1 at ½; saw down
/// 1 − 2φ; saw up 2φ − 1; square −1 below ½ and +1 from ½ on; sine −sin 2πφ;
/// sample and hold the value held. The phase counts from where the firmware's
/// key sync puts it, half a turn into the firmware's own (VERIFICATION V11).
///
/// The triangle within u absolutely: 4φ − 2 rounds only below φ = 1/4, within
/// u, Sterbenz's lemma making it exact from there on, and the subtraction of 1
/// only where it leaves a result below −1/2, within u/2. The saws within u/2,
/// rounding only below φ = 1/4; the square and the held value exact; the sine
/// within sin2pi's error, a relative 1.01u, or 4u or 4·2⁻¹⁰⁷⁴ where it lies below 2⁻⁹⁰⁰.
#[must_use]
pub fn shape(wave: Wave, turns: f64, held: f64) -> f64 {
    match wave {
        Wave::Triangle => (4.0 * turns - 2.0).abs() - 1.0,
        Wave::SawDown => 1.0 - 2.0 * turns,
        Wave::SawUp => 2.0 * turns - 1.0,
        Wave::Square => {
            if turns < 0.5 {
                -1.0
            } else {
                1.0
            }
        }
        Wave::Sine => -sin2pi(turns),
        Wave::SampleAndHold => held,
    }
}

/// t₁ and t₂ of MATH §6.4 in seconds at a whole DELAY of 1 or more:
/// a = 99 − DELAY, Euclid's a mod 16 and ⌊a/16⌋, the increment
/// i = (16 + a mod 16)·2^(2 + ⌊a/16⌋) of the counter at every tick,
/// t₁ = 2¹⁶/(i·F) and t₂ = 256/(max(1, ⌊i/256⌋)·F) \[AJXS-ROM
/// `PATCH_ACTIVATE_SCALE_LFO_DELAY`\], t₁ taken at binary64's largest finite
/// number where it lies beyond it (MATH §0.5), from DELAY 16 461 on.
///
/// a and the increment are exact wherever t₁ is not so taken, and each time
/// within 3u of itself, the constant's, the product's and the quotient's
/// roundings. Where t₁ is so taken, the increment is below 256, and t₂ is
/// 256/F, whatever a's rounding.
fn stages_at(delay: f64) -> (f64, f64) {
    let a = 99.0 - delay;
    let group = (a / 16.0).floor();
    let rest = a - 16.0 * group;
    let increment = scaled(16.0 + rest, 2.0 + group);
    let wait = finite(65536.0 / (increment * TICK));
    let rise = 256.0 / ((increment / 256.0).floor().at_least(1.0) * TICK);
    (wait, rise)
}

/// The two stages of MATH §6.4's delay at a DELAY, t₁ with no depth and t₂ in
/// which the depth rises to 1, in seconds: none at or below 0, where there is
/// no delay, as the firmware restarts none of a patch whose DELAY is 0; between
/// whole DELAYs linear, DELAY 0 taken as no delay (MATH §0.6); beyond 99 the
/// law as written, t₁ doubling every 16 steps and t₂ staying at 256/F. DELAY 99
/// gives 2.75 s and 0.69 s, and DELAY 1 38 ms each.
///
/// At a whole DELAY within 3u of each. Between them, of the steps' values,
/// which rise with DELAY, the difference and the fused step round within u of
/// the result each: within 5u relatively, and 2⁻¹⁰⁷⁵ absolutely where a
/// result is subnormal, DELAY below 5.8·10⁻³⁰⁷.
#[must_use]
pub fn stages(delay: f64) -> Option<(f64, f64)> {
    if delay <= 0.0 {
        return None;
    }
    let whole = delay.floor();
    let part = delay - whole;
    let below = if whole <= 0.0 { (0.0, 0.0) } else { stages_at(whole) };
    if part > 0.0 {
        let above = stages_at(whole + 1.0);
        Some((lerp(part, below.0, above.0), lerp(part, below.1, above.1)))
    } else {
        Some(below)
    }
}

/// t₁ or t₂ of MATH §6.4 in samples at a whole DELAY, none of either at or below 0, for the
/// stage that lasts as long.
fn length_of(stage: Stage, delay: f64, sample_rate: f64) -> f64 {
    if delay <= 0.0 {
        return 0.0;
    }
    let (wait, rise) = stages_at(delay);
    finite(if stage == Stage::Waiting { wait } else { rise } * sample_rate)
}

/// Where the fade of an LFO's delay is (MATH §6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Stage 1: no depth yet.
    Waiting,
    /// Stage 2: the depth rising linearly to 1.
    Rising,
    /// The delay over, or none: the full depth.
    Full,
}

impl Stage {
    /// The one after it.
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Waiting => Self::Rising,
            Self::Rising | Self::Full => Self::Full,
        }
    }
}

/// What an engine's settings say of its LFOs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    /// The engine's sample rate.
    pub sample_rate: f64,
    /// The most whole steps of either that a line is followed through at a time.
    pub steps: u64,
}

/// A stretch of time over which a number on its way lies between two whole steps.
#[derive(Debug, Clone, Copy)]
struct Cell {
    /// The lower of the two.
    whole: f64,
    /// Where the number lies between them at the stretch's start, from 0 to 1.
    part: f64,
    /// Its slope a sample.
    slope: f64,
    /// The stretch's length in samples.
    samples: f64,
}

/// Goes through the stretches between two whole steps each of a number that starts at a value and
/// moves by a slope a sample for so many samples, until one says that it is the last. Where they
/// are more than so many it goes through none of them; and from 2⁵³ on, where binary64 tells no
/// step from the next, it is taken to hold still.
fn follow((value, slope): (f64, f64), samples: f64, most: u64, mut visit: impl FnMut(Cell) -> bool) {
    if (slope * samples).abs() > count_f64(most) {
        return;
    }
    if slope == 0.0 || value.abs() >= STILL {
        let whole = value.floor();
        let part = value - whole;
        visit(Cell {
            whole,
            part,
            slope: 0.0,
            samples,
        });
        return;
    }
    let up = slope > 0.0;
    let mut whole = if up { value.floor() } else { value.ceil() - 1.0 };
    let (mut gone, mut part) = (0.0, value - whole);
    loop {
        // The step by which it leaves the two.
        let edge = if up { whole + 1.0 } else { whole };
        let next = ((edge - value) / slope).at_least(gone).at_most(samples);
        let last = visit(Cell {
            whole,
            part,
            slope,
            samples: next - gone,
        });
        if last || next >= samples {
            return;
        }
        gone = next;
        (whole, part) = if up { (whole + 1.0, 0.0) } else { (whole - 1.0, 1.0) };
    }
}

/// 2⁻³⁰, below which a mean is its first two terms.
const SMALL: f64 = 1.0 / 1_073_741_824.0;

/// The mean of 2^(xs) over s from 0 to 1, (2ˣ − 1)/(x ln 2), within 4u of itself.
fn mean_power(x: f64) -> f64 {
    if x.abs() < SMALL {
        (0.5 * LN_2).mul_add(x, 1.0)
    } else {
        exp2m1(x) / (x * LN_2)
    }
}

/// The mean of 1/(1 + xs) over s from 0 to 1, ln(1 + x)/x, for x above −1, within 4u of itself.
fn mean_inverse(x: f64) -> f64 {
    if x.abs() < SMALL {
        (-0.5_f64).mul_add(x, 1.0)
    } else {
        log2p1(x) * LN_2 / x
    }
}

/// The fade w of an LFO's delay (MATH §6.4): its stage at an instant, the
/// share of the stage that had passed there, its DELAY, and the stages'
/// lengths in samples at the DELAY that it has or goes to.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fade {
    /// The stage at `start`.
    stage: Stage,
    /// The instant from which it counts.
    start: Instant,
    /// The share of its stage that had passed at `start`, from 0 up to 1.
    passed: f64,
    /// DELAY.
    delay: Way,
    /// t₁ in samples.
    wait: f64,
    /// t₂ in samples.
    rise: f64,
}

impl Fade {
    /// One that is at a stage at an instant, a share of which has passed, at a DELAY: the full
    /// depth where that rests at no delay.
    fn new(at: Instant, (stage, passed): (Stage, f64), delay: Way, clock: &Clock) -> Self {
        let lengths = stages(delay.target());
        let full = lengths.is_none() && delay.end().is_none_or(|end| end <= at);
        let (wait, rise) = lengths.unwrap_or((0.0, 0.0));
        Self {
            stage: if full { Stage::Full } else { stage },
            start: at,
            passed,
            delay,
            wait: finite(wait * clock.sample_rate),
            rise: finite(rise * clock.sample_rate),
        }
    }

    /// The stage at an instant and the share of it that has passed: while DELAY is on its way, as
    /// it takes the stages there ([`Fade::along`]); and where it rests, the stage from which it
    /// does, or the rise after it once the wait's share reaches 1, or the full depth once the
    /// rise's does, a stage that rounds to no length at all being over at once.
    fn at(&self, at: Instant, clock: &Clock) -> (Stage, f64) {
        match self.delay.corner(self.start) {
            Some(corner) if self.stage != Stage::Full => {
                if at < corner {
                    return self.along(at, clock);
                }
                Self::new(corner, self.along(corner, clock), self.delay, clock).at(at, clock)
            }
            _ => self.resting(at),
        }
    }

    /// The same where DELAY rests.
    fn resting(&self, at: Instant) -> (Stage, f64) {
        let samples = at.samples_since(self.start).at_least(0.0);
        match self.stage {
            Stage::Full => (Stage::Full, 1.0),
            Stage::Waiting => {
                let left = (1.0 - self.passed) * self.wait;
                if samples < left {
                    (Stage::Waiting, self.passed + samples / self.wait)
                } else {
                    Self::rising((samples - left) / self.rise)
                }
            }
            Stage::Rising => Self::rising(self.passed + samples / self.rise),
        }
    }

    /// The same while DELAY is on its way: the share passes at 1/L a sample, L the length of the
    /// stage at the DELAY there. Between two whole steps L is a line, L₀ + lΔ, over which the share
    /// grows by ln(1 + lΔ/L₀)/l, and what is left of it, 1 − p, is gone after L₀(e^(l(1 − p)) − 1)/l
    /// samples. At no delay it is over.
    fn along(&self, at: Instant, clock: &Clock) -> (Stage, f64) {
        let samples = at.samples_since(self.start).at_least(0.0);
        let (mut stage, mut passed) = (self.stage, self.passed);
        let line = self.delay.course(self.start, 0.0);
        follow(line, samples, clock.steps, |cell| {
            let (mut part, mut left) = (cell.part, cell.samples);
            while stage != Stage::Full {
                let length = |step: f64| length_of(stage, cell.whole + step, clock.sample_rate);
                let (low, high) = (length(0.0), length(1.0));
                let (here, slope) = (lerp(part, low, high), (high - low) * cell.slope);
                let rest = 1.0 - passed;
                let over = rest * here * mean_power(rest * slope * LOG2_E);
                if over > left {
                    passed += left / here * mean_inverse(slope * left / here);
                    return false;
                }
                (stage, passed) = (stage.next(), 0.0);
                (part, left) = (cell.slope.mul_add(over, part), left - over);
            }
            true
        });
        if stage == Stage::Full {
            (Stage::Full, 1.0)
        } else {
            (stage, passed.at_most(1.0))
        }
    }

    /// The rise with a share passed, or the full depth from 1 on, and where a
    /// rise of no length leaves no share.
    fn rising(passed: f64) -> (Stage, f64) {
        if passed < 1.0 {
            (Stage::Rising, passed)
        } else {
            (Stage::Full, 1.0)
        }
    }

    /// w at an instant: 0 while it waits, the share of the rise while it rises,
    /// and 1 after.
    fn depth(&self, at: Instant, clock: &Clock) -> f64 {
        match self.at(at, clock) {
            (Stage::Waiting, _) => 0.0,
            (Stage::Rising, passed) => passed,
            (Stage::Full, _) => 1.0,
        }
    }

    /// Its form from an instant on, as from where its DELAY comes to rest.
    fn fading(&self, at: Instant, clock: &Clock) -> Fading {
        match self.delay.end() {
            Some(end) if self.stage != Stage::Full && end > self.start => {
                let resting = Way::still(self.delay.target());
                Self::new(end, self.at(end, clock), resting, clock).form(at)
            }
            _ => self.form(at),
        }
    }

    /// The same where DELAY rests: as [`Fade::resting`] takes its stages, with the samples from the
    /// instant to their ends.
    fn form(&self, at: Instant) -> Fading {
        const FULL: Fading = Fading {
            depth: 1.0,
            rise: None,
            full: None,
            length: 0.0,
        };
        let samples = at.samples_since(self.start).at_least(0.0);
        match self.stage {
            Stage::Full => FULL,
            Stage::Waiting => {
                let left = (1.0 - self.passed) * self.wait;
                if samples < left {
                    Fading {
                        depth: 0.0,
                        rise: Some(left - samples),
                        full: Some(finite(left + self.rise) - samples),
                        length: self.rise,
                    }
                } else {
                    let passed = (samples - left) / self.rise;
                    if passed < 1.0 {
                        Fading {
                            depth: passed,
                            rise: None,
                            full: Some(finite(left + self.rise) - samples),
                            length: self.rise,
                        }
                    } else {
                        FULL
                    }
                }
            }
            Stage::Rising => {
                let passed = self.passed + samples / self.rise;
                if passed < 1.0 {
                    Fading {
                        depth: passed,
                        rise: None,
                        full: Some((1.0 - self.passed) * self.rise - samples),
                        length: self.rise,
                    }
                } else {
                    FULL
                }
            }
        }
    }
}

/// The fade w of an LFO's delay from an instant on (MATH §6.4), as a voice's
/// pitch takes it within a sample (§2.5): w there, and the samples from there
/// to where its rise starts and to where it is full, over which it rises
/// linearly from 0 to 1. The instants are those at which the LFO's own fade
/// changes its stage, within the rounding of their differences from the
/// instant, u of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fading {
    /// w at the instant.
    pub depth: f64,
    /// The samples to the rise's start, none where it rises or is full.
    pub rise: Option<f64>,
    /// The samples to where it is full, none where it is.
    pub full: Option<f64>,
    /// The rise's length in samples, t₂·fₑ.
    pub length: f64,
}

/// The LFO's phase from its last start (MATH §6.1): the turns there, from 0 up
/// to 1, its SPEED, and the sample-and-hold values that it had drawn there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Phase {
    /// The instant of its last start.
    start: Instant,
    /// Its turns there.
    turns: f64,
    /// SPEED.
    speed: Way,
    /// Its advance a sample, f/fₑ, at the speed that it has or goes to.
    step: f64,
    /// The values drawn there, the first, at the engine's first sample, counted
    /// as 0, modulo 2⁶⁴.
    draws: u64,
}

/// The wraps ⌊high⌋ + carry of a phase modulo 2⁶⁴, as the random source takes
/// its indices (MATH §6.3), exactly: both are whole binary64 below 2¹¹⁷ in
/// magnitude, the step lying below 2⁵³ and the samples below 2⁶⁴, which i128
/// holds.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "whole binary64 below 2¹¹⁷ convert exactly, and the sum is taken modulo 2⁶⁴"
)]
fn wraps(whole: f64, carry: f64) -> u64 {
    ((whole as i128) + (carry as i128)) as u64
}

impl Phase {
    /// One from an instant on, at so many turns and values drawn, at a speed.
    fn new(at: Instant, (turns, draws): (f64, u64), speed: Way, clock: &Clock) -> Self {
        Self {
            start: at,
            turns,
            speed,
            step: finite(frequency(speed.target()) / clock.sample_rate),
            draws,
        }
    }

    /// The turns at an instant at or after its start, from 0 up to 1, and the values drawn by then
    /// modulo 2⁶⁴: where the speed rests φ₀ + step·Δ, Δ the samples since the start, the product
    /// formed exactly as the sum of two binary64 by a fused multiply–add and reduced to its
    /// fraction; and up to where a speed on its way comes to rest as it takes them there
    /// ([`Phase::along`]). Where the step reaches 2⁵³ turns, the phase stands still, binary64
    /// holding no fraction of a turn there, and so do its wraps.
    fn at(&self, at: Instant, clock: &Clock) -> (f64, u64) {
        let Some(corner) = self.speed.corner(self.start) else {
            return self.resting(at);
        };
        let there = self.along(if at < corner { at } else { corner }, clock);
        if at <= corner {
            return there;
        }
        Self::new(corner, there, self.speed, clock).at(at, clock)
    }

    /// The same where the speed rests.
    fn resting(&self, at: Instant) -> (f64, u64) {
        if self.step >= STILL {
            return (self.turns, self.draws);
        }
        let (turns, whole, carry) = self.after(at.samples_since(self.start));
        (turns, self.draws.wrapping_add(wraps(whole, carry)))
    }

    /// The same while the speed is on its way. Between two whole steps n and n + 1 the frequency
    /// goes from f(n) to f(n + 1) as an exponential, so that from f₀ on it makes
    /// f₀Δ(2ˣ − 1)/(x ln 2) turns in Δ samples, x the octaves by which it moves: each stretch's
    /// turns within 12u of themselves and the error of the frequencies.
    fn along(&self, at: Instant, clock: &Clock) -> (f64, u64) {
        let samples = at.samples_since(self.start).at_least(0.0);
        let (mut turns, mut draws) = (self.turns, self.draws);
        let line = self.speed.course(self.start, 0.0);
        follow(line, samples, clock.steps, |cell| {
            let (low, high) = (frequency(cell.whole), frequency(cell.whole + 1.0));
            let octaves = log2(high / low);
            let first = low * exp2(octaves * cell.part) / clock.sample_rate;
            let gone = first * cell.samples * mean_power(octaves * cell.slope * cell.samples);
            if gone < STILL {
                let sum = turns + gone;
                turns = sum - sum.floor();
                draws = draws.wrapping_add(wraps(sum.floor(), 0.0));
            }
            false
        });
        (turns, draws)
    }

    /// The turns after so many samples from its start, 0 for fewer than none, with the
    /// whole turns of the product and those that the sum with φ₀ carries, below a step
    /// of 2⁵³ turns.
    fn after(&self, samples: f64) -> (f64, f64, f64) {
        let (high, low) = two_product(self.step, samples.at_least(0.0));
        let whole = high.floor();
        let part = (high - whole) + (low + self.turns);
        let carry = part.floor();
        let turns = part - carry;
        // A part just below 0 leaves a fraction that rounds up to 1.
        if turns < 1.0 {
            (turns, whole, carry)
        } else {
            (0.0, whole, carry + 1.0)
        }
    }
}

/// The way of a number from an instant on, to a new value.
fn turned(mut way: Way, at: Instant, to: f64, pace: Pace) -> Way {
    if pace.samples <= 0.0 {
        return Way::still(to);
    }
    way.turn(at, to, pace);
    way
}

/// An LFO (MATH §6): its phase, the values that it draws, and its delay's fade.
///
/// Its phase at an instant is within 3u + 2u²·step·Δ turns of φ₀ + step·Δ at
/// the binary64 step and Δ where its speed rests: the product is exact, and its low part, at most
/// 1/2 where step·Δ is below 2⁵³ and at most u·step·Δ beyond, sums with φ₀
/// within u(1 + |low|) and that with the product's fraction within
/// u(2 + |low|) more. The step is f/fₑ within u of itself beside the
/// frequency's error ([`frequency`]), and Δ within u(|Δ| + 1/2) of the exact
/// count: the phase lies within that relative error of step·Δ more of its
/// exact value, beside its start's error, which a change of speed carries
/// over. The count of its draws is exact modulo 2⁶⁴, as the random source takes
/// its indices, wherever its phase lies farther from a wrap than its error.
///
/// Its fade's share of a stage, p₀ + Δ/L from the share p₀ at the stage's
/// start, 0 at a key-on and carried over by a change of DELAY, L the stage's
/// length in samples within ε of itself ([`stages`]'s error and u for the
/// product by the engine's rate), is within e₀ + (Δ/L)(ε + u) + u of its exact
/// value, e₀ being p₀'s error; and the share of the rise after the wait,
/// p = (Δ − (1 − p₀)L₁)/L₂, within (e₀ + (1 − p₀)(ε₁ + 2u))L₁/L₂ + p(ε₂ + 2u).
/// Its depth w, 0, p or 1, is so within the rise's error of its exact value,
/// but where its time lies within these errors of a boundary of its stages,
/// where the stage may be the neighbouring one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lfo {
    /// Its phase.
    phase: Phase,
    /// Its delay's fade.
    fade: Fade,
    /// The seed of its stream of sample-and-hold values (MATH §6.3).
    seed: u64,
    /// The index before its first value in its stream: 0, but for the LFO of a
    /// note that takes the part's phase, whose first value since its key-on is
    /// the one of index 1.
    base: u64,
    /// What the engine's settings say of it.
    clock: Clock,
}

impl Lfo {
    /// An LFO from an instant on, the engine's first sample for a part's or a
    /// voice's key-on for a voice's: at phase 0, its first value drawn, at a
    /// speed and a DELAY, the full depth until a key-on starts its delay; its
    /// values from a stream's seed, after an index (MATH §6.3).
    #[must_use]
    pub fn new(at: Instant, (speed, delay): (f64, f64), clock: Clock, stream: u64, base: u64) -> Self {
        Self {
            phase: Phase::new(at, (0.0, 0), Way::still(speed), &clock),
            fade: Fade::new(at, (Stage::Full, 1.0), Way::still(delay), &clock),
            seed: stream,
            base,
            clock,
        }
    }

    /// A key-on that restarts it (MATH §6.5): its delay from the start of its first stage, none
    /// at a DELAY that rests at 0 or below; and with LFO SYNC its phase at 0, where it draws a new
    /// value. A speed or a DELAY on its way goes on.
    pub fn key_on(&mut self, at: Instant, sync: bool) {
        self.fade = Fade::new(at, (Stage::Waiting, 0.0), self.fade.delay, &self.clock);
        if sync {
            let (_, draws) = self.phase.at(at, &self.clock);
            self.phase = Phase::new(at, (0.0, draws.wrapping_add(1)), self.phase.speed, &self.clock);
        }
    }

    /// The LFO of a voice under `lfo.scope = voice` from the key-on of the
    /// part's m-th note (MATH §6.5), at the note's own speed and DELAY, which may be others than its
    /// part's: its delay starting there; with LFO SYNC its phase starting at 0 there, and without it
    /// going on from the part's, which no key-on resets, where the note has the part's speed by the
    /// same law from the same start; along with the part's speed and DELAY where these go along a
    /// host's lines, and without LFO SYNC along with the speed on any (§0.8); and its
    /// sample-and-hold values from the note's own stream from the part's voices', its c-th value
    /// since the key-on, from 0, of index c + 1 (§6.3).
    #[must_use]
    pub fn of_voice(part: &Self, at: Instant, sync: bool, (speed, delay): (f64, f64), stream: u64, note: u64) -> Self {
        let clock = part.clock;
        let shared = &part.phase.speed;
        let (phase, base) = if sync {
            (Phase::new(at, (0.0, 0), shared.joined().ending(speed), &clock), 0)
        } else {
            let phase = if same(speed, shared.target()) {
                part.phase
            } else {
                Phase::new(at, part.phase.at(at, &clock), shared.ending(speed), &clock)
            };
            (phase, 0_u64.wrapping_sub(part.draws(at)))
        };
        let own = part.fade.delay.joined().ending(delay);
        Self {
            phase,
            fade: Fade::new(at, (Stage::Waiting, 0.0), own, &clock),
            seed: random::Streams::note(stream, note),
            base,
            clock,
        }
    }

    /// Another speed from an instant on, to which it goes in a line, or which it has at once: the
    /// phase goes on without a jump (MATH §0.8, §6.1).
    pub fn set_speed(&mut self, at: Instant, speed: f64, pace: Pace) {
        let there = self.phase.at(at, &self.clock);
        let way = turned(self.phase.speed, at, speed, pace);
        self.phase = Phase::new(at, there, way, &self.clock);
    }

    /// Another DELAY from an instant on, to which it goes in a line, or which it has at once (MATH
    /// §0.8, §6.5): the share of its stage that has passed goes on at the length that the stage
    /// has at each instant. At a DELAY of 0 or below the delay is over.
    pub fn set_delay(&mut self, at: Instant, delay: f64, pace: Pace) {
        let there = self.fade.at(at, &self.clock);
        let way = turned(self.fade.delay, at, delay, pace);
        self.fade = Fade::new(at, there, way, &self.clock);
    }

    /// What a whole patch gives it at an instant: a speed and a DELAY that are there at once, what was
    /// on its way to a value with it; or, of a voice's own, that go along with its part's where these
    /// go along a host's line (MATH §0.8).
    pub fn take(&mut self, at: Instant, part: Option<&Self>, (speed, delay): (f64, f64)) {
        let way =
            |of: fn(&Self) -> Way, to: f64| part.map_or_else(|| Way::still(to), |part| of(part).joined().ending(to));
        let (speed, delay) = (way(|lfo| lfo.phase.speed, speed), way(|lfo| lfo.fade.delay, delay));
        if self.phase.speed != speed {
            self.phase = Phase::new(at, self.phase.at(at, &self.clock), speed, &self.clock);
        }
        if self.fade.delay != delay {
            self.fade = Fade::new(at, self.fade.at(at, &self.clock), delay, &self.clock);
        }
    }

    /// Goes on from an instant to which it has come, so that what a line of its speed or its DELAY
    /// has passed by then need not be followed again.
    pub fn settle(&mut self, at: Instant) {
        // Up to there, or to where one comes to rest on the way from where it starts.
        let over = |way: &Way, start: Instant| {
            let end = way.end()?;
            Some(if end > at {
                (at, *way)
            } else {
                (if end > start { end } else { start }, Way::still(way.target()))
            })
        };
        if let Some((to, way)) = over(&self.phase.speed, self.phase.start) {
            self.phase = Phase::new(to, self.phase.at(to, &self.clock), way, &self.clock);
        }
        if let Some((to, way)) = over(&self.fade.delay, self.fade.start) {
            self.fade = Fade::new(to, self.fade.at(to, &self.clock), way, &self.clock);
        }
    }

    /// The whole steps of its speed and its DELAY that are followed to find where it is at an
    /// instant.
    #[must_use]
    pub fn passed(&self, at: Instant) -> u64 {
        let steps = |way: &Way, start: Instant| floor_count(way.moved(start, at));
        steps(&self.phase.speed, self.phase.start).saturating_add(steps(&self.fade.delay, self.fade.start))
    }

    /// The instants at which its speed and its DELAY go on otherwise or come to rest, of those that
    /// are on their way.
    pub(crate) fn ends(&self) -> impl Iterator<Item = Instant> {
        let ways = [self.phase.speed, self.fade.delay];
        ways.into_iter().flat_map(|way| way.ends()).flatten()
    }

    /// Whether its speed or its DELAY has yet to come to rest at an instant.
    pub(crate) fn moves(&self, at: Instant) -> bool {
        self.phase.speed.moves(at) || self.fade.delay.moves(at)
    }

    /// Its speed at an instant and the slope of that a sample, on the side of its end on which a
    /// place so many samples later lies.
    pub(crate) fn speed(&self, at: Instant, middle: f64) -> (f64, f64) {
        self.phase.speed.course(at, middle)
    }

    /// The same of its DELAY.
    pub(crate) fn delay(&self, at: Instant, middle: f64) -> (f64, f64) {
        self.fade.delay.course(at, middle)
    }

    /// The stage of its delay at an instant and the share of it that has passed.
    pub(crate) fn stage(&self, at: Instant) -> (Stage, f64) {
        self.fade.at(at, &self.clock)
    }

    /// The samples that a stage of its delay takes at a whole DELAY.
    pub(crate) fn length_of(&self, stage: Stage, delay: f64) -> f64 {
        length_of(stage, delay, self.clock.sample_rate)
    }

    /// The octaves of its advance a sample at a whole speed, log₂(f/fₑ).
    pub(crate) fn octaves(&self, speed: f64) -> f64 {
        log2(frequency(speed) / self.clock.sample_rate)
    }

    /// Its phase in turns at an instant at or after its last start, from 0 up to
    /// 1.
    #[must_use]
    pub fn turns(&self, at: Instant) -> f64 {
        self.phase.at(at, &self.clock).0
    }

    /// The values that it has drawn by an instant, its first counted as 0,
    /// modulo 2⁶⁴: c of MATH §6.3, whose value its sample and hold holds.
    #[must_use]
    pub fn draws(&self, at: Instant) -> u64 {
        self.phase.at(at, &self.clock).1
    }

    /// ℓ of a wave at an instant (MATH §6.2), the sample and hold holding the
    /// value of index c + 1 after its base in its stream (MATH §6.3).
    #[must_use]
    pub fn wave(&self, at: Instant, wave: Wave) -> f64 {
        let (turns, draws) = self.phase.at(at, &self.clock);
        let held = if wave == Wave::SampleAndHold {
            self.held(draws)
        } else {
            0.0
        };
        shape(wave, turns, held)
    }

    /// The fade w of its delay at an instant (MATH §6.4), from 0 to 1.
    #[must_use]
    pub fn fade(&self, at: Instant) -> f64 {
        self.fade.depth(at, &self.clock)
    }

    /// The fade of its delay from an instant on where DELAY rests: w there and where its stages
    /// end.
    #[must_use]
    pub fn fading(&self, at: Instant) -> Fading {
        self.fade.fading(at, &self.clock)
    }

    /// Its phase's advance a sample, f/fₑ in turns, at the speed that it has or goes to: from 2⁵³
    /// on the phase stands still (MATH §6.1).
    #[must_use]
    pub const fn step(&self) -> f64 {
        self.phase.step
    }

    /// The value that its sample and hold holds after a count of draws, its
    /// first counted as 0 (MATH §6.3), as [`Lfo::wave`] takes it.
    #[must_use]
    pub fn held(&self, draws: u64) -> f64 {
        random::sample_hold(random::value(self.seed, self.base.wrapping_add(draws).wrapping_add(1)))
    }
}

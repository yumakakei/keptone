// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The spectrum (docs/UI.md §4.6): how loud each frequency is in the last moments of the output, up to so many times the
//! frequency of the note that started last.
//!
//! It takes the same periods of every note, so that a partial is as wide in it whatever the note is, and its cost is the
//! same at every rate: where the output's samples lie closer than what is shown asks for, only one in so many is taken,
//! behind a filter that leaves of the others nothing that is to be seen.

use crate::paint::Paint;
use crate::scope::{bessel, index, real};
use crate::text::Face;
use keptone_host::text::number;
use keptone_math::{MinMax, cos2pi, fft, log2, sin2pi, sinc};

/// The least and the most seconds that it takes, and the least of its samples that there are in the least of them.
const SECONDS: [f64; 2] = [0.03, 1.0];
const SAMPLES: f64 = 64.0;

/// How much further than to the last harmonic it goes, so that this is there as a whole.
const FURTHER: f64 = 0.5;

/// The decibels of a power's doubling.
const DOUBLED: f64 = 10.0 * core::f64::consts::LOG10_2;

/// What it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    /// How many periods of the note it takes, but no less and no more than there is time for: `ui.spectrum.periods`.
    pub periods: f64,
    /// Up to how many times the note's frequency it goes: `ui.spectrum.harmonics`.
    pub harmonics: f64,
    /// The least level, in decibels over a sine that reaches from −1 to 1: `ui.spectrum.floor_db`.
    pub floor: Floor,
}

/// A level below 0, in decibels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floor(pub f64);

impl Default for Extent {
    fn default() -> Self {
        Self {
            periods: 16.0,
            harmonics: 48.0,
            floor: Floor(-100.0),
        }
    }
}

impl Extent {
    /// How far down a level lies, from 0 at the highest to 1 at the floor and below it.
    fn down(self, level: f64) -> f64 {
        (level / self.floor.0).at_least(0.0).at_most(1.0)
    }

    /// The levels that have a line: at round steps, no more than five of them above the floor.
    fn lines(self) -> impl Iterator<Item = f64> {
        let deep = -self.floor.0;
        let tens = core::iter::successors(Some(1e-3), |step| Some(10.0 * step));
        let mut steps = tens.flat_map(|ten| [ten, 2.0 * ten, 5.0 * ten]);
        let step = steps.find(|step| deep <= 6.0 * step).unwrap_or(deep);
        let every = (1..6u8).map(move |n| f64::from(n) * step);
        every.take_while(move |level| *level < deep).map(|level| -level)
    }
}

/// Kaiser's window, by its β, and how far its main lobe reaches on either side, over its length in seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Kaiser {
    beta: f64,
    lobe: f64,
}

impl Kaiser {
    /// The one beyond whose lobe nothing of a partial is left but what lies as far below that as a floor lies below 0: that is
    /// 0.2172 β / sinh β of it at the most. The lobe reaches as far as √(1 + (β/π)²).
    fn of(Floor(floor): Floor) -> Self {
        /// What the window leaves whose β is 0, in decibels.
        const LEFT: f64 = -13.263;
        /// What binary64 leaves of its own, for which no wider lobe is of any use.
        const LAST: f64 = -320.0;
        /// The decibels of e.
        const E: f64 = 20.0 * core::f64::consts::LOG10_E;
        // ln (sinh β / β), whose slope rises with β, so that the root is come to from above.
        let asked = (LEFT - floor.at_least(LAST)) / E;
        let mut beta = 2.0f64.mul_add(asked.at_least(0.0), 5.0);
        for _ in 0..20 {
            let there = beta - core::f64::consts::LN_2 + (-(-2.0 * beta).exp()).ln_1p() - beta.ln();
            beta = (beta - (there - asked) / (1.0 / beta.tanh() - 1.0 / beta)).at_least(1e-3);
        }
        Self {
            beta,
            lobe: (beta / core::f64::consts::PI).hypot(1.0),
        }
    }

    /// Half of it from its middle on, so many values, the last of which lies at its end.
    fn half(self, count: usize) -> Vec<f64> {
        let end = real(count.max(2) - 1);
        let whole = bessel(self.beta);
        let at = |n: usize| {
            let away = real(n) / end;
            bessel(self.beta * away.mul_add(-away, 1.0).at_least(0.0).sqrt()) / whole
        };
        (0..count).map(at).collect()
    }
}

/// What the last moments of the output are made of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spectrum {
    extent: Extent,
    kaiser: Kaiser,
    /// The levels of the frequencies that lie so many hertz apart, from 0 on, in decibels.
    levels: Vec<f64>,
    step: f64,
    /// The frequency up to which it goes, and the note's.
    most: f64,
    note: f64,
    /// Half of the filter from its middle on, and of how many samples one is taken by it.
    filter: Vec<f64>,
    every: f64,
    /// Half of the window from its middle on.
    window: Vec<f64>,
}

/// How a note is taken at so many samples a second.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Plan {
    /// The note's frequency, or the lowest for which there is time enough.
    note: f64,
    /// The one up to which the spectrum goes.
    most: f64,
    /// One of how many samples is taken.
    every: f64,
    /// How many of those.
    count: usize,
    /// How many samples lie between the last one and the end of what it asks for, as its filter reaches so far.
    after: f64,
}

impl Plan {
    fn new((rate, note): (f64, f64), extent: Extent) -> Self {
        // One that is lower than its longest stretch can tell apart is taken as the lowest that is not.
        let note = note.at_least(extent.periods / SECONDS[1]);
        let most = ((extent.harmonics + FURTHER) * note).at_most(0.5 * rate);
        // Where one of several is taken, the filter has as much room to fall as the band is wide.
        let every = (rate / (3.0 * most))
            .at_most(rate * SECONDS[0] / SAMPLES)
            .floor()
            .at_least(1.0);
        let seconds = (extent.periods / note).at_least(SECONDS[0]).at_most(SECONDS[1]);
        // An odd number, so that one lies in the window's middle.
        let half = index(0.5 * seconds * rate / every).max(1);
        let after = if every > 1.0 {
            reach(every, most / rate, Kaiser::of(extent.floor).lobe)
        } else {
            0.0
        };
        Self {
            note,
            most,
            every,
            count: 2 * half + 1,
            after,
        }
    }

    /// How many samples it asks for as a whole.
    fn samples(&self) -> usize {
        index(self.every) * (self.count - 1) + 1 + 2 * index(self.after)
    }
}

/// How far a filter reaches on either side that lets a band of so many cycles a sample pass, and nothing that would come
/// into it as one of so many samples is taken: as far as its window's main lobe takes to fall between the two.
fn reach(every: f64, band: f64, lobe: f64) -> f64 {
    let falls = 2.0f64.mul_add(-band, 1.0 / every);
    (lobe / falls).ceil()
}

impl Spectrum {
    /// How many samples before the present one asks for that shows so much of a note, at so many of them a second.
    #[must_use]
    pub fn asks_for(extent: Extent, rate: f64, note: f64) -> f64 {
        real(Plan::new((rate, note), extent).samples())
    }

    /// Has it show something from the next time on that it is worked out, and says whether that is something else.
    pub fn show(&mut self, extent: Extent) -> bool {
        // One that has shown nothing yet has no window.
        let is_other = extent != self.extent || self.kaiser == Kaiser::default();
        if is_other {
            (self.extent, self.kaiser) = (extent, Kaiser::of(extent.floor));
            self.window.clear();
            self.filter.clear();
        }
        is_other
    }

    /// Works it out for a present among the output's samples, or after them where nothing has followed.
    pub fn take(&mut self, samples: &[f64], present: f64, rate: f64, note: f64) {
        self.show(self.extent);
        let plan = Plan::new((rate, note), self.extent);
        (self.most, self.note) = (plan.most, plan.note);
        if samples.is_empty() {
            self.levels.clear();
            return;
        }
        if self.window.len() != plan.count / 2 + 1 {
            self.window = self.kaiser.half(plan.count / 2 + 1);
        }
        let reach = index(plan.after);
        if self.every.to_bits() != plan.every.to_bits() || self.filter.len() != reach + 1 {
            self.every = plan.every;
            self.filter = filter(plan.every, reach, self.kaiser);
        }
        // Silence before the first of them, and after the last.
        let (asked, end) = (plan.samples(), index(present.ceil()));
        let there = samples
            .get(end.saturating_sub(asked)..end.min(samples.len()))
            .unwrap_or(&[]);
        let mut own = vec![0.0; asked];
        for (own, sample) in own[asked.saturating_sub(end)..].iter_mut().zip(there) {
            *own = *sample;
        }
        let taken: Vec<f64> = if reach == 0 {
            own
        } else {
            let near = own.windows(2 * reach + 1).step_by(index(plan.every));
            near.map(|near| self.middle(near)).collect()
        };
        self.levels(&taken, rate / plan.every);
    }

    /// The filter's value in the middle of some samples.
    fn middle(&self, near: &[f64]) -> f64 {
        let half = near.len() / 2;
        let (before, after, weights) = (&near[..half], &near[half + 1..], &self.filter[1..]);
        // Those that lie as far on either side have the same weight. Eight sums side by side.
        let mut sums = [0.0f64; 8];
        let (eights, last) = (weights.as_chunks::<8>(), after.as_chunks::<8>().0);
        let first = before.as_rchunks::<8>().1.iter().rev();
        for ((weights, after), before) in eights.0.iter().zip(last).zip(first) {
            for (lane, sum) in sums.iter_mut().enumerate() {
                *sum = weights[lane].mul_add(before[7 - lane] + after[lane], *sum);
            }
        }
        let from = 8 * eights.0.len();
        let rest = (from..half).map(|n| weights[n] * (before[half - 1 - n] + after[n]));
        near[half].mul_add(self.filter[0], sums.iter().sum::<f64>() + rest.sum::<f64>())
    }

    /// The levels of what so many samples a second are made of.
    fn levels(&mut self, samples: &[f64], rate: f64) {
        let half = samples.len() / 2;
        let weight = |n: usize| self.window[n.abs_diff(half)];
        // Twice as many as there are at the least, so that no partial's height falls between two frequencies by more than
        // 0.19 dB.
        let length = (2 * samples.len()).next_power_of_two();
        let mut own: Vec<f64> = samples.iter().enumerate().map(|(n, value)| value * weight(n)).collect();
        own.resize(length, 0.0);
        // Two real ones make one of a transform that is half as long.
        let pairs: Vec<(f64, f64)> = own.as_chunks::<2>().0.iter().map(|[even, odd]| (*even, *odd)).collect();
        self.step = rate / real(length);
        self.levels.clear();
        let Some(bins) = fft::transform(&pairs) else { return };
        let whole: f64 = 2.0 * self.window.iter().sum::<f64>() - 1.0;
        let scale = 4.0 / (whole * whole);
        let count = index((self.most / self.step).ceil()) + 2;
        let last = bins.len();
        self.levels.extend((0..count.min(last)).map(|k| {
            let ((re, im), (other_re, other_im)) = (bins[k], bins[(last - k) % last]);
            // The even ones' transform and the odd ones', each of real numbers.
            let even = [f64::midpoint(re, other_re), f64::midpoint(im, -other_im)];
            let odd = [f64::midpoint(im, other_im), f64::midpoint(other_re, -re)];
            let turns = -real(k) / real(length);
            let [cos, sin] = [cos2pi(turns), sin2pi(turns)];
            let own = [
                cos.mul_add(odd[0], sin.mul_add(-odd[1], even[0])),
                cos.mul_add(odd[1], sin.mul_add(odd[0], even[1])),
            ];
            let power = scale * own[0].mul_add(own[0], own[1] * own[1]);
            // Silence has a level as well, far below anything else.
            DOUBLED * log2(power.at_least(f64::MIN_POSITIVE))
        }));
    }

    /// The frequency up to which it goes, and the note's.
    #[must_use]
    pub const fn ends(&self) -> [f64; 2] {
        [self.most, self.note]
    }

    /// The least level that it shows, in decibels.
    #[must_use]
    pub const fn floor(&self) -> f64 {
        self.extent.floor.0
    }

    /// The highest level between two frequencies, in decibels.
    #[must_use]
    pub fn level(&self, [from, to]: [f64; 2]) -> f64 {
        /// That of silence, about.
        const NOTHING: f64 = -3_076.0;
        if self.levels.is_empty() {
            return NOTHING;
        }
        let at = |hertz: f64| {
            let place = hertz / self.step;
            let near = |n: f64| self.levels.get(index(n)).copied().unwrap_or(NOTHING);
            let whole = place.floor();
            (place - whole).mul_add(near(whole + 1.0) - near(whole), near(whole))
        };
        let within = [from, to].map(|hertz| index((hertz / self.step).ceil()));
        let within = self.levels.get(within[0]..within[1]).unwrap_or(&[]);
        within
            .iter()
            .fold(at(from).at_least(at(to)), |most, level| most.at_least(*level))
    }
}

/// How much of its line's colour what lies below that has.
const FAINT: f32 = 0.3;

/// What stays free about the plot: at its left for the levels' numbers, above it, at its right, and below it for those of
/// the harmonics; and the least that lies between two of these.
const ABOUT: [f64; 4] = [32.0, 5.0, 8.0, 17.0];
const APART: f64 = 30.0;

/// How far the marks of two harmonics lie apart at the least.
const BESIDE: f64 = 4.0;

impl Spectrum {
    /// Draws it in a place: the levels of the frequencies as a curve, and below it the harmonics of the note by their
    /// numbers.
    pub fn draw(&self, paint: &mut Paint<'_>, place: [f64; 4]) {
        let theme = paint.theme;
        paint.field(place, theme.rule);
        let [left, top] = [place[0] + ABOUT[0], place[1] + ABOUT[1]];
        let [wide, high] = [place[2] - ABOUT[0] - ABOUT[2], place[3] - ABOUT[1] - ABOUT[3]];
        let style = paint.beside(Face::Mono, 11.0);
        for level in self.extent.lines() {
            let y = self.extent.down(level).mul_add(high, top);
            paint.rule(y, [left, left + wide]);
            let words = format!("\u{2212}{}", number(-level));
            paint.cut_before(style, [left - 5.0, y + 3.5, ABOUT[0]], &words);
        }
        self.marks(paint, [left, top + high, wide]);
        self.curve(paint, [left, top, wide, high]);
    }

    /// The marks of the harmonics below the curve, and their numbers: as many as find room, one of so many.
    fn marks(&self, paint: &mut Paint<'_>, [left, top, wide]: [f64; 3]) {
        let style = paint.beside(Face::Mono, 11.0);
        let each = self.note * wide / self.most;
        let of = |apart: f64| {
            let mut every = core::iter::successors(Some(1.0), |n| Some(2.0 * n)).take_while(|n| *n < f64::INFINITY);
            every.find(|n| n * each >= apart)
        };
        let Some((marked, named)) = of(BESIDE).zip(of(APART)) else {
            return;
        };
        let count = (self.most / self.note).at_most(self.extent.harmonics);
        for n in (1..=index(count / marked)).map(|n| real(n) * marked) {
            let x = n.mul_add(each, left);
            let is_named = (n / named).fract() == 0.0;
            let long = if is_named { 5.0 } else { 3.0 };
            paint.upright([x - 0.5, top, 1.0, long], paint.theme.text_secondary);
            if is_named {
                paint.centred(style, [x, top + 14.0, APART], &format!("{n}"));
            }
        }
    }

    /// The curve, and what lies below it.
    fn curve(&self, paint: &mut Paint<'_>, [left, top, wide, high]: [f64; 4]) {
        /// Into how many parts a pixel's width is cut where the lines go.
        const PARTS: usize = 8;
        let (grid, colour) = (paint.grid, paint.theme.accent);
        let [from, to] = [left, left + wide].map(|x| grid.at(x).round());
        let [upper, lower] = [top, top + high].map(|y| grid.at(y));
        let of = |x: f64| x / (to - from) * self.most;
        // One place a pixel, which has the highest level that lies in it.
        let y = |x: f64| {
            let level = self.level([of(x), of(x + 1.0)]);
            self.extent.down(level).mul_add(lower - upper, upper)
        };
        let heights: Vec<f64> = (0..index(to - from)).map(|n| y(real(n))).collect();
        let Some((first, last)) = heights.first().zip(heights.last()) else {
            return;
        };
        // From one pixel's middle to the next one's, and level at the two ends.
        let between = heights
            .windows(2)
            .flat_map(|two| (0..PARTS).map(move |n| (real(n) / real(PARTS)).mul_add(two[1] - two[0], two[0])));
        let ends = [first, last].map(|end| core::iter::repeat_n(*end, PARTS / 2));
        let [begin, end] = ends;
        let line: Vec<f64> = begin.chain(between).chain(end).chain([*last]).collect();
        let whole = grid.rect([left, top, wide, high]).left;
        let floor = vec![lower; line.len()];
        paint.scene.between(whole, &line, &floor, colour.faint(FAINT));
        let points: Vec<[f64; 2]> = heights
            .iter()
            .zip(0..)
            .map(|(y, n)| [from + real(n) + 0.5, *y])
            .collect();
        paint.scene.plot(&points, grid.at(1.5).at_least(1.0), colour);
    }
}

/// How far on either side of the pointer the curve is looked at for a partial, in logical pixels.
const NEAR: f64 = 4.0;

impl Spectrum {
    /// The frequency and the level of the partial that the pointer is at: of the highest of the curve's peaks near it, or
    /// where there is none, of the curve there. With `x` and the place in logical pixels.
    #[must_use]
    pub fn read(&self, x: f64, place: [f64; 4]) -> [f64; 2] {
        let [left, wide] = [place[0] + ABOUT[0], place[2] - ABOUT[0] - ABOUT[2]];
        let of = |x: f64| ((x - left) / wide).at_least(0.0).at_most(1.0) * self.most;
        let own = [of(x), self.level([of(x); 2])];
        if self.levels.is_empty() {
            return own;
        }
        let within = [x - NEAR, x + NEAR].map(|x| index(of(x) / self.step).max(1));
        // Of three side by side the middle one is the highest, and the parabola through them has its top at the partial.
        let peak = |k: usize| {
            let three = self.levels.get(k - 1..k + 2)?;
            let bend = 2.0f64.mul_add(-three[1], three[0] + three[2]);
            let is_peak = three[1] >= three[0] && three[1] > three[2] && three[1] > self.floor();
            let aside = 0.5 * (three[0] - three[2]) / bend;
            is_peak.then(|| {
                [
                    (real(k) + aside) * self.step,
                    (0.25 * (three[2] - three[0])).mul_add(aside, three[1]),
                ]
            })
        };
        let peaks = (within[0]..=within[1]).filter_map(peak);
        peaks
            .reduce(|most, one| if one[1] > most[1] { one } else { most })
            .unwrap_or(own)
    }

    /// Marks a frequency and a level in a place in which it is drawn.
    pub fn mark(&self, paint: &mut Paint<'_>, place: [f64; 4], [hertz, level]: [f64; 2]) {
        let [left, wide] = [place[0] + ABOUT[0], place[2] - ABOUT[0] - ABOUT[2]];
        let [top, high] = [place[1] + ABOUT[1], place[3] - ABOUT[1] - ABOUT[3]];
        let x = (hertz / self.most).at_least(0.0).at_most(1.0).mul_add(wide, left);
        let y = self.extent.down(level).mul_add(high, top);
        paint.upright([x - 0.5, top, 1.0, high], paint.theme.text_secondary);
        paint.disc([x, y], 3.5, paint.theme.text);
    }
}

/// Half of the filter from its middle on, of a sum of 1 as a whole, behind which one of so many samples is taken: it has
/// fallen by half in the middle between what is shown and what would come into that.
fn filter(every: f64, reach: usize, kaiser: Kaiser) -> Vec<f64> {
    let window = kaiser.half(reach + 1).into_iter().enumerate();
    let own: Vec<f64> = window.map(|(n, weight)| weight * sinc(real(n) / every)).collect();
    let whole = 2.0f64.mul_add(own.iter().sum::<f64>(), -own[0]);
    own.into_iter().map(|weight| weight / whole).collect()
}

#[cfg(test)]
mod tests {
    use super::{Extent, Floor};

    #[test]
    fn a_few_round_levels_above_the_floor_have_a_line() {
        for (floor, lines) in [
            (-100.0, &[-20.0, -40.0, -60.0, -80.0][..]),
            (-60.0, &[-10.0, -20.0, -30.0, -40.0, -50.0]),
            (-61.0, &[-20.0, -40.0, -60.0]),
            (-120.0, &[-20.0, -40.0, -60.0, -80.0, -100.0]),
            (-320.0, &[-100.0, -200.0, -300.0]),
            (-7.5, &[-2.0, -4.0, -6.0]),
        ] {
            let extent = Extent {
                floor: Floor(floor),
                ..Extent::default()
            };
            assert_eq!(extent.lines().collect::<Vec<f64>>(), lines, "{floor}");
        }
    }
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The scope (docs/UI.md §4.5): the last moments of the output, as the wave whose samples they
//! are, standing still for as long as the wave stays as it is.
//!
//! The output comes in the host's blocks, some of which take longer than a frame of the
//! display's. The scope has a present of its own, which goes on with the display's clock
//! behind the newest sample, by no more than the blocks ask for.

use crate::spectrum::{Extent, Spectrum};
use keptone_host::view::{Heard, Newest};
use keptone_math::{MinMax, sinc};
use keptone_render::colour::Colour;
use keptone_render::scene::{Rect, Scene};
use std::time::Instant;

/// How many samples a value between two of them is made of.
const TAPS: usize = 32;

/// Into how many parts the way from a sample to the next is cut, at each of which the weights of
/// those samples are worked out once.
const PARTS: usize = 256;

/// The window over the ideal interpolation's weights, Kaiser's by its β.
const WINDOW: f64 = 5.0;

/// At how many places a wave is held against the one shown before.
const PLACES: usize = 128;

/// At how many instants of a period it may begin.
const STARTS: usize = 128;

/// What of a wave is no more than nothing.
const LEVEL: f64 = 1e-6;

/// The longest that it shows, in seconds, and the longest that it stays behind the newest sample.
const LONGEST: f64 = 1.0;

/// For how long it waits for more of the output, in seconds, before it stands still.
const PATIENCE: f64 = 0.5;

/// The weights by which a signal's samples give it anywhere between two of them, within 0.005 of a
/// sine up to 0.45 of its rate, which is the output's band unless a setting says otherwise.
#[derive(Debug)]
struct Between(Vec<[f64; TAPS]>);

impl Between {
    fn new() -> Self {
        let half = real(TAPS / 2);
        let weights = |part: usize| {
            let away = |tap: usize| real(tap) - (half - 1.0) - real(part) / real(PARTS);
            let weights: [f64; TAPS] = core::array::from_fn(|tap| {
                let away = away(tap);
                let inside = (away / half).mul_add(-(away / half), 1.0).at_least(0.0);
                sinc(away) * bessel(WINDOW * inside.sqrt())
            });
            // A level signal stays as it is.
            let sum: f64 = weights.iter().sum();
            weights.map(|weight| weight / sum)
        };
        Self((0..=PARTS).map(weights).collect())
    }

    /// The signal at a place, by its samples from place 0 on, 0 beyond them.
    fn at(&self, samples: &[f64], place: f64) -> f64 {
        let whole = place.floor();
        let part = (place - whole) * real(PARTS);
        let first = part.floor();
        let (near, next) = (&self.0[index(first)], &self.0[(index(first) + 1).min(PARTS)]);
        let from = whole - (real(TAPS / 2) - 1.0);
        let within = (from >= 0.0)
            .then(|| samples.get(index(from)..index(from) + TAPS))
            .flatten();
        let own: [f64; TAPS] = match within.and_then(|own| own.try_into().ok()) {
            Some(own) => own,
            None => core::array::from_fn(|tap| sample(samples, from + real(tap))),
        };
        // Four sums side by side.
        let (mut sums, share) = ([0.0f64; 4], part - first);
        let fours = |weights: &[f64; TAPS]| -> [[f64; 4]; TAPS / 4] {
            core::array::from_fn(|n| core::array::from_fn(|lane| weights[4 * n + lane]))
        };
        for (own, (near, next)) in fours(&own).iter().zip(fours(near).iter().zip(&fours(next))) {
            for (lane, sum) in sums.iter_mut().enumerate() {
                let weight = share.mul_add(next[lane] - near[lane], near[lane]);
                *sum = weight.mul_add(own[lane], *sum);
            }
        }
        sums.iter().sum()
    }
}

/// The sample at a whole place, 0 where there is none.
fn sample(samples: &[f64], place: f64) -> f64 {
    let there = (place >= 0.0).then(|| samples.get(index(place))).flatten();
    there.copied().unwrap_or(0.0)
}

/// The signal at a place, straight between two samples, by which waves are told apart.
fn straight(samples: &[f64], place: f64) -> f64 {
    let whole = place.floor();
    let (near, next) = (sample(samples, whole), sample(samples, whole + 1.0));
    (place - whole).mul_add(next - near, near)
}

/// How far two waves lie apart, by the sum of the squares of their differences.
fn apart(one: &[f64], other: &[f64]) -> f64 {
    let mut sums = [0.0f64; 8];
    for (one, other) in one.as_chunks::<8>().0.iter().zip(other.as_chunks::<8>().0) {
        for (lane, sum) in sums.iter_mut().enumerate() {
            let apart = one[lane] - other[lane];
            *sum = apart.mul_add(apart, *sum);
        }
    }
    sums.iter().sum()
}

/// The scope.
#[derive(Debug)]
pub struct Scope {
    between: Between,
    /// How many periods it shows, and what the spectrum beside it does.
    periods: f64,
    extent: Extent,
    /// The mean of the output's channels, one sample after another, the place in the signal of the first, and
    /// whether nothing but 0 comes after the last.
    samples: Vec<f64>,
    first: u64,
    silent: bool,
    /// The output's samples a second, the note whose wave it shows, and the one whose wave comes next.
    rate: f64,
    note: Newest,
    coming: Option<Newest>,
    /// The present, in samples from the first one's place on, and when that was.
    present: f64,
    seen: Option<Instant>,
    /// The least that the newest sample was ahead of it since so many seconds ago, and for how long nothing has come.
    least: (f64, f64),
    waited: f64,
    /// Where the wave begins that it shows, from the first sample on, and its values at the places by which the next one
    /// is held against it.
    start: f64,
    picture: Vec<f64>,
    /// How far up and down it reaches.
    height: f64,
}

impl Scope {
    /// One that shows so many periods, and has heard nothing.
    #[must_use]
    pub fn new(periods: f64) -> Self {
        Self {
            between: Between::new(),
            periods,
            extent: Extent::default(),
            samples: Vec::new(),
            first: 0,
            silent: true,
            rate: 48_000.0,
            note: Newest {
                frequency: 220.0,
                from: 0,
            },
            coming: None,
            present: 0.0,
            seen: None,
            least: (f64::MAX, 0.0),
            waited: 0.0,
            start: 0.0,
            picture: Vec::new(),
            height: 1.0,
        }
    }

    /// Has it show so many periods from the next time on that it goes on, and keep what the spectrum takes that shows this.
    pub fn show(&mut self, periods: f64, extent: Extent) {
        if self.periods.to_bits() != periods.to_bits() {
            self.periods = periods;
            // The wave shown before is no longer or shorter one's.
            self.picture.clear();
        }
        self.extent = extent;
    }

    /// The place after the last sample, from the first one's on.
    fn end(&self) -> f64 {
        real(self.samples.len())
    }

    /// How many samples the wave of a frequency takes that it shows.
    fn window_of(&self, hertz: f64) -> f64 {
        (self.periods * self.rate / hertz)
            .at_most(LONGEST * self.rate)
            .at_least(8.0)
    }

    /// How many a period of it takes, among whose instants it begins: no more than it shows.
    fn period_of(&self, hertz: f64) -> f64 {
        (self.rate / hertz).at_least(2.0).at_most(self.window_of(hertz))
    }

    /// How many the wave takes that it shows.
    fn window(&self) -> f64 {
        self.window_of(self.note.frequency)
    }

    /// How many before the present it needs.
    fn reach(&self) -> f64 {
        self.window() + self.period_of(self.note.frequency) + real(TAPS)
    }

    /// The same with those of which the spectrum is made.
    fn reach_of_both(&self) -> f64 {
        self.reach()
            .at_least(Spectrum::asks_for(self.extent, self.rate, self.note.frequency))
    }

    /// The samples that it has, the present among them, how many of them there are a second, and the note's frequency.
    #[must_use]
    pub fn heard(&self) -> (&[f64], f64, f64, f64) {
        (&self.samples, self.present, self.rate, self.note.frequency)
    }

    /// A place in the signal from the first sample on, below 0 before it.
    fn place(&self, from: u64) -> f64 {
        real_place(from.saturating_sub(self.first)) - real_place(self.first.saturating_sub(from))
    }

    /// Takes a piece of the output.
    pub fn take(&mut self, piece: &Heard) {
        let end = self
            .first
            .saturating_add(u64::try_from(self.samples.len()).unwrap_or(u64::MAX));
        let lost = piece.from < end || piece.from > end && !self.silent;
        let silence = real_place(piece.from.saturating_sub(end));
        if lost || silence > self.reach() {
            // What came before has nothing to do with it, or nothing but silence is left of it: the present begins here.
            self.samples.clear();
            (self.first, self.present, self.seen) = (piece.from, 0.0, None);
            (self.note.from, self.coming) = (0, None);
        } else {
            self.samples.resize(self.samples.len() + index(silence), 0.0);
        }
        let [left, right] = &piece.samples;
        let both = left.iter().zip(right).take(piece.count);
        self.samples
            .extend(both.map(|(left, right)| f64::midpoint(*left, *right)));
        self.silent = piece.last;
        self.waited = 0.0;
        match piece.newest {
            Some(newest) if newest.from == self.note.from => (self.note, self.coming) = (newest, None),
            Some(newest) => self.coming = Some(newest),
            None => (),
        }
    }

    /// Goes on to an instant with what it has taken, at the output's samples a second, where there is any output. Whether
    /// the wave may have moved, or may move without anything more to take.
    pub fn go_on(&mut self, rate: Option<f64>, now: Instant) -> bool {
        self.rate = rate.unwrap_or(self.rate);
        self.silent |= rate.is_none();
        let passed = self
            .seen
            .map_or(0.0, |seen| now.saturating_duration_since(seen).as_secs_f64());
        self.seen = Some(now);
        self.waited += passed;
        self.present += passed * self.rate;
        let ahead = self.end() - self.present;
        if ahead > LONGEST * self.rate || !self.silent && ahead < 0.0 {
            self.present = self.end();
            self.least = (f64::MAX, 0.0);
        } else if !self.silent {
            // It lies no further behind than it has to: once a second it makes up for what it has not needed.
            self.least = (self.least.0.at_most(ahead), self.least.1 + passed);
            if self.least.1 >= 1.0 {
                self.present += self.least.0;
                self.least = (f64::MAX, 0.0);
            }
        }
        let another = self.coming.filter(|note| {
            // Once there is a period more of its wave than is shown.
            let whole = self.window_of(note.frequency) + self.period_of(note.frequency);
            self.place(note.from) + whole <= self.present
        });
        if let Some(note) = another {
            (self.note, self.coming) = (note, None);
        }
        self.choose(another.is_some());
        let shown = [self.start, self.start + self.window()].map(|place| self.near(place));
        let peak = self.samples[shown[0]..shown[1]]
            .iter()
            .fold(1.0, |peak: f64, y| peak.at_least(y.abs()));
        self.height = peak.at_least(self.height * (1.0 - passed));
        // What no wave needs any more goes.
        let needed = self.coming.map_or(f64::MAX, |note| self.place(note.from));
        let kept = self.reach_of_both().at_least(2.0 * self.reach());
        let old = (self.present.at_most(self.end()) - kept).at_most(needed).floor();
        if old > 0.0 {
            self.samples.drain(..index(old));
            self.first = self.first.saturating_add(u64::try_from(index(old)).unwrap_or(u64::MAX));
            self.present -= old;
            self.start -= old;
        }
        if !self.silent {
            return self.waited < PATIENCE;
        }
        let moves = !self.samples.is_empty() && self.present - self.reach_of_both() <= self.end();
        if !moves {
            // Nothing is left of it but silence, which goes on from here.
            self.first = self
                .first
                .saturating_add(u64::try_from(self.samples.len()).unwrap_or(u64::MAX));
            self.samples.clear();
        }
        moves
    }

    /// The first sample from a place on, or the end of them.
    fn near(&self, place: f64) -> usize {
        index(place.at_least(0.0).ceil()).min(self.samples.len())
    }

    /// The wave from a place on, at the places by which waves are told apart.
    fn wave(&self, start: f64) -> Vec<f64> {
        let step = self.window() / real(PLACES);
        (0..PLACES)
            .map(|n| self.between.at(&self.samples, step.mul_add(real(n), start)))
            .collect()
    }

    /// Finds where the wave begins, of the instants of a period from which it is over by the present: a whole number of
    /// periods after the one from which it was shown before; but where another one makes it by far more like that, from there;
    /// and that of another note, or with none before it, where it rises through 0 before the largest of the areas that it has
    /// above it.
    fn choose(&mut self, is_another: bool) {
        let (window, period) = (self.window(), self.period_of(self.note.frequency));
        let newest = self.present - window;
        // The places by which waves are told apart lie a whole number of steps from one another.
        let every = index((window * real(STARTS) / (real(PLACES) * period)).ceil()).max(1);
        let step = window / real(PLACES * every);
        let starts = index(period / step).max(3);
        let oldest = real(starts - 1).mul_add(-step, newest);
        let values: Vec<f64> = (0..starts + PLACES * every)
            .map(|n| straight(&self.samples, real(n).mul_add(step, oldest)))
            .collect();
        if is_another || self.picture.iter().all(|y| y.abs() < LEVEL) {
            let (mut first, mut most) = (real(starts - 1), 0.0);
            for n in 0..starts {
                let (low, high) = (values[n], values[n + 1]);
                if low <= 0.0 && high > 0.0 {
                    let area = values[n + 1..].iter().take_while(|y| **y > 0.0).sum();
                    if area > most {
                        (first, most) = (real(n) - low / (high - low), area);
                    }
                }
            }
            self.start = first.mul_add(step, oldest);
            self.picture = self.wave(self.start);
            return;
        }
        let mut distances = vec![0.0; starts];
        for first in 0..every.min(starts) {
            // The values that lie so many steps from one another, one after another.
            let lane: Vec<f64> = values[first..].iter().step_by(every).copied().collect();
            for (wave, distance) in lane.windows(PLACES).zip(distances[first..].iter_mut().step_by(every)) {
                *distance = apart(wave, &self.picture);
            }
        }
        let nearest = (1..starts).fold(
            0,
            |nearest, n| if distances[n] < distances[nearest] { n } else { nearest },
        );
        // The least of the parabola through it and the two beside it.
        let more = match nearest
            .checked_sub(1)
            .and_then(|before| distances.get(before..before + 3))
        {
            Some(&[before, at, after]) => {
                let bend = 2.0f64.mul_add(-at, before + after);
                if bend > 0.0 { 0.5 * (before - after) / bend } else { 0.0 }
            }
            _ => 0.0,
        };
        let another = (real(nearest) + more).mul_add(step, oldest);
        let after = period.mul_add(((newest - self.start) / period).floor(), self.start);
        let [after, another] = [after, another].map(|start| {
            let wave = self.wave(start);
            (apart(&wave, &self.picture), start, wave)
        });
        (_, self.start, self.picture) = if another.0 < 0.5 * after.0 { another } else { after };
    }

    /// Draws the wave from one side of a field to the other, by a line of a width.
    pub fn draw(&self, scene: &mut Scene, field: Rect, width: f64, colour: Colour) {
        let [left, right] = [field.left, field.right].map(f64::from);
        let (top, bottom) = (f64::from(field.top), f64::from(field.bottom));
        let (middle, up) = (f64::midpoint(top, bottom), 0.5 * (bottom - top - width) / self.height);
        let y = |value: f64| up.mul_add(-value, middle);
        // Two places a pixel.
        let count = index((2.0 * (right - left)).at_least(1.0));
        let step = self.window() / real(count);
        let mut points = Vec::with_capacity(2 * count + 1);
        for n in 0..=count {
            let (x, place) = (real(n).mul_add(0.5, left), real(n).mul_add(step, self.start));
            if step <= 1.0 {
                points.push([x, y(self.between.at(&self.samples, place))]);
                continue;
            }
            // Where samples lie closer than that, the lowest and the highest of them.
            let mut near = self.samples[self.near(place)..self.near(place + step)].iter();
            let first = near.next().copied().unwrap_or(0.0);
            let ends = near.fold([first; 2], |[low, high], value| {
                [low.at_most(*value), high.at_least(*value)]
            });
            points.push([x, y(ends[0])]);
            points.push([x + 0.25, y(ends[1])]);
        }
        scene.within(field, |scene| scene.plot(&points, width, colour));
    }
}

/// The modified Bessel function I₀, by its power series, for a small number.
pub(crate) fn bessel(x: f64) -> f64 {
    let quarter = 0.25 * x * x;
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..100 {
        term *= quarter / f64::from(n * n);
        sum += term;
    }
    sum
}

/// A count as a number.
#[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "far below 2⁵³")]
pub(crate) fn real(count: usize) -> f64 {
    count as f64
}

/// The way between two places in a signal as a number.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "what is lost of it lies far beyond what is shown"
)]
fn real_place(samples: u64) -> f64 {
    samples as f64
}

/// A whole number of 0 or more as a count.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 below 0"
)]
pub(crate) fn index(value: f64) -> usize {
    value as usize
}

#[cfg(test)]
mod tests {
    use super::{Between, PLACES, STARTS, Scope, index, real, real_place};
    use crate::spectrum::Extent;
    use keptone_host::view::{Heard, Newest, SAMPLES};
    use keptone_math::{MinMax, sin2pi};
    use keptone_render::colour::Colour;
    use keptone_render::scene::{Rect, Scene};
    use std::time::{Duration, Instant};

    const RATE: f64 = 48_000.0;

    /// A signal by its values at places, sent in pieces from a place on, of a note that has always been there.
    fn send(scope: &mut Scope, from: u64, count: usize, frequency: f64, last: bool, value: impl Fn(u64) -> f64) {
        send_note(scope, from, count, Newest { frequency, from: 0 }, last, value);
    }

    /// The same of a note from the place on at which it is in the signal.
    fn send_note(scope: &mut Scope, from: u64, count: usize, newest: Newest, last: bool, value: impl Fn(u64) -> f64) {
        let places: Vec<u64> = (from..).take(count).collect();
        for (n, places) in places.chunks(SAMPLES).enumerate() {
            let mut piece = Heard {
                from: places[0],
                count: places.len(),
                samples: [[0.0; SAMPLES]; 2],
                newest: Some(newest),
                doing: None,
                voices: 0,
                last: last && (n + 1) * SAMPLES >= count,
            };
            for (at, place) in places.iter().enumerate() {
                // What the two channels have on their own is not shown.
                let own = f64::from(u8::try_from(place % 7).unwrap()) / 7.0;
                (piece.samples[0][at], piece.samples[1][at]) = (value(*place) + own, value(*place) - own);
            }
            scope.take(&piece);
        }
    }

    /// The turns of a frequency at a place.
    fn turns(place: u64, hertz: f64) -> f64 {
        let place = u32::try_from(place).unwrap();
        f64::from(place) * hertz / RATE
    }

    #[test]
    fn a_wave_between_its_samples_is_the_signal() {
        let between = Between::new();
        for n in 0..=45 {
            let frequency = 0.01 * f64::from(n);
            let mut most: f64 = 0.0;
            let samples: Vec<f64> = (0..200).map(|n| sin2pi(frequency * f64::from(n) + 0.1)).collect();
            for n in 0..2_000 {
                let place = 0.067f64.mul_add(f64::from(n), 20.0);
                let apart = between.at(&samples, place) - sin2pi(frequency.mul_add(place, 0.1));
                most = most.at_least(apart.abs());
            }
            assert!(most <= 0.005, "{most} at {frequency}");
        }
        // Nothing beyond the samples.
        assert_eq!(between.at(&[1.0; 4], -20.0), 0.0);
        assert_eq!(between.at(&[1.0; 4], 30.0), 0.0);
        assert!((between.at(&[1.0; 40], 20.3) - 1.0).abs() < 1e-14);
    }

    /// The scope of a signal that comes in blocks of so many samples each, frame by frame, 120 a second.
    fn frames(blocks: &[usize], hertz: f64, value: impl Fn(u64) -> f64, seen: impl FnMut(&Scope, u32)) -> Scope {
        let newest = Newest {
            frequency: hertz,
            from: 0,
        };
        frames_of(blocks, |_| newest, value, seen)
    }

    /// The same of the notes that started last by the ends of the blocks.
    fn frames_of(
        blocks: &[usize],
        newest: impl Fn(u64) -> Newest,
        value: impl Fn(u64) -> f64,
        mut seen: impl FnMut(&Scope, u32),
    ) -> Scope {
        let mut scope = Scope::new(2.0);
        let begin = Instant::now();
        let frame = Duration::from_secs(1) / 120;
        let (mut sent, mut n) = (0, 0);
        for block in blocks {
            let [from, end] = [sent, sent + block].map(|place| u64::try_from(place).unwrap());
            send_note(&mut scope, from, *block, newest(end), false, &value);
            sent += block;
            let next = Duration::from_secs_f64(real(sent) / RATE);
            while frame * n < next {
                assert!(scope.go_on(Some(RATE), begin + frame * n));
                // Never beyond what has come.
                assert!(scope.present <= scope.end());
                seen(&scope, n);
                n += 1;
            }
        }
        scope
    }

    #[test]
    fn a_steady_wave_stands_still() {
        // One that rises through 0 four times a period, at pitches of which no period is a whole number of samples.
        let wave = |place: u64, hertz: f64| {
            let turns = turns(place, hertz);
            0.3f64.mul_add(sin2pi(7.0 * turns + 0.2), 0.6 * sin2pi(turns)) + 0.4 * sin2pi(3.0 * turns + 0.4)
        };
        for (hertz, block) in [(110.3, 1_024), (441.7, 64), (1_975.5, 4_096), (61.9, 480)] {
            let mut first: Vec<f64> = Vec::new();
            let mut most: f64 = 0.0;
            let scope = frames(
                &vec![block; 96_000 / block],
                hertz,
                |n| wave(n, hertz),
                |scope, n| {
                    // Once there is a whole wave.
                    if n < 60 {
                        first.clone_from(&scope.picture);
                    }
                    let apart = scope.picture.iter().zip(&first).map(|(one, other)| (one - other).abs());
                    most = most.at_least(apart.fold(0.0, f64::at_least));
                },
            );
            // A step of the search is less than a hundredth of a period, and is cut finer by the parabola.
            assert!(most < 0.03, "{most} at {hertz}");
            // The wave that it shows is the signal's.
            let (window, first) = (scope.window(), scope.first);
            for (n, y) in scope.picture.iter().enumerate() {
                let place = real(n).mul_add(window / real(PLACES), scope.start);
                let turns = (place + f64::from(u32::try_from(first).unwrap())) * hertz / RATE;
                let right =
                    0.3f64.mul_add(sin2pi(7.0 * turns + 0.2), 0.6 * sin2pi(turns)) + 0.4 * sin2pi(3.0 * turns + 0.4);
                assert!((y - right).abs() < 0.01, "{y} for {right}");
            }
        }
    }

    #[test]
    fn it_shows_as_many_periods_as_it_is_asked_for() {
        let mut scope = frames(&[480; 60], 300.0, |n| sin2pi(turns(n, 300.0)), |_, _| ());
        let begin = Instant::now();
        for periods in [2.0, 2.3, 5.0, 1.7, 0.5, 1e-9, 1e9, f64::MAX, f64::from_bits(1), 2.0] {
            scope.show(periods, Extent::default());
            scope.go_on(Some(RATE), begin);
            let window = (periods * RATE / 300.0).at_least(8.0).at_most(RATE);
            assert_eq!(scope.window(), window);
            // It begins anew where the wave rises, by whatever it was drawn before.
            if (1.5..100.0).contains(&periods) {
                let first = f64::from(u32::try_from(scope.first).unwrap());
                let [here, beyond] = [0.0, 10.0].map(|by| sin2pi((scope.start + first + by) * 300.0 / RATE));
                assert!(here.abs() < 0.01 && beyond > 0.1, "{periods}: {here} {beyond}");
            }
            // It has another picture at once, of the signal, where there is as much of that.
            let place = |n: usize| real(n).mul_add(window / real(PLACES), scope.start);
            let there = (0..PLACES).filter(|n| (20.0..scope.end() - 20.0).contains(&place(*n)));
            for n in there {
                let right = sin2pi((place(n) + f64::from(u32::try_from(scope.first).unwrap())) * 300.0 / RATE);
                assert!(
                    (scope.picture[n] - right).abs() < 0.01,
                    "{periods}: {} for {right}",
                    scope.picture[n]
                );
            }
        }
        // It keeps what a spectrum of more periods takes.
        let extent = Extent {
            periods: 200.0,
            ..Extent::default()
        };
        let before = scope.reach_of_both();
        scope.show(2.0, extent);
        assert!(scope.reach_of_both() > 10.0 * before);
    }

    #[test]
    fn it_begins_where_the_wave_rises() {
        let mut scope = frames(&[64; 20], 300.0, |n| sin2pi(turns(n, 300.0)), |_, _| ());
        scope.picture.clear();
        scope.choose(false);
        let place = scope.start + f64::from(u32::try_from(scope.first).unwrap());
        let turns = place * 300.0 / RATE;
        // To what a line between two samples makes of it.
        assert!((turns - turns.round()).abs() <= 1e-4, "{turns}");
    }

    /// A wave that rises through 0 three times a period, after a number of its periods.
    fn many(turns: f64) -> f64 {
        0.3f64.mul_add(sin2pi(7.0 * turns + 0.2), 0.6 * sin2pi(turns)) + 0.4 * sin2pi(3.0 * turns + 0.4)
    }

    /// How far a place lies from the nearest at which a wave of a frequency has a phase, in turns.
    fn away(place: f64, hertz: f64, phase: f64) -> f64 {
        let turns = place * hertz / RATE - phase;
        (turns - turns.round()).abs()
    }

    #[test]
    fn a_note_s_wave_begins_where_it_rises_to_its_largest_area_whenever_the_note_began() {
        let grid = 10_000;
        let at = |n: usize| many(real(n) / real(grid));
        let (_, rise) = (0..grid)
            .filter(|n| at(*n) <= 0.0 && at(*n + 1) > 0.0)
            .map(|n| ((n + 1..2 * grid).map(at).take_while(|y| *y > 0.0).sum::<f64>(), n))
            .reduce(|most, one| if one.0 > most.0 { one } else { most })
            .unwrap();
        for (hertz, block) in [(110.3, 1_024), (441.7, 64), (1_975.5, 4_096), (61.9, 480)] {
            // After silence, or while another note goes on, lower or far higher; at whatever place in the blocks.
            for (begin, before, old) in [
                (19_000, 0.0, 97.0),
                (20_111, 0.0, 97.0),
                (22_345, 0.8, 97.0),
                (22_345, 0.8, 3_000.0),
            ] {
                let value = |n: u64| match n.checked_sub(begin) {
                    Some(n) => many(turns(n, hertz)),
                    None => before * sin2pi(turns(n, old)),
                };
                // The plugin knows of it some samples before the signal has it.
                let newest = |end: u64| {
                    let (frequency, from) = if begin < end + 260 { (hertz, begin) } else { (old, 0) };
                    Newest { frequency, from }
                };
                let mut changes = Vec::new();
                let scope = frames_of(&vec![block; 48_000 / block], newest, value, |scope, _| {
                    if changes.last() != Some(&scope.note.from) {
                        changes.push(scope.note.from);
                    }
                    // The one before stands still for as long as it sounds.
                    let is_there = real_place(scope.first) + scope.end() > 4_096.0;
                    let is_old = is_there && scope.present <= scope.place(begin) && before > 0.0;
                    let is_whole = scope.start + scope.window() < scope.place(begin);
                    let away = away(scope.start - scope.place(0), old, 0.0);
                    assert!(!(is_old && is_whole) || away <= 2.0 / real(STARTS) + 0.5 * old / RATE);
                });
                assert_eq!(changes, [0, begin]);
                let away = away(scope.start - scope.place(begin), hertz, real(rise) / real(grid));
                // To a tenth of a sample, as it is found between two of them.
                assert!(away <= 0.1 * hertz / RATE + 1e-4, "{away} at {hertz} from {begin}");
            }
        }
    }

    #[test]
    fn the_first_note_after_what_was_lost_begins_where_it_rises() {
        // One of another activation, whose places are the first again.
        let [old, new] = [30_000, 700].map(|from| Newest { frequency: 300.0, from });
        let (blocks, begin) = ([480; 90], Instant::now());
        let mut scope = frames_of(&blocks, |_| old, |n| many(turns(n, 300.0)), |_, _| ());
        assert_eq!(scope.note, old);
        send_note(&mut scope, 0, 9_600, new, false, |n| sin2pi(turns(n, 300.0) + 0.3));
        for n in 0..20 {
            scope.go_on(
                Some(RATE),
                begin + Duration::from_secs(1) + Duration::from_millis(8) * n,
            );
        }
        assert_eq!(scope.note, new);
        let away = away(scope.start - scope.place(0), 300.0, 0.7);
        assert!(away <= 1e-3, "{away}");
    }

    #[test]
    fn a_note_that_goes_on_below_another_is_shown_again_once_that_is_over() {
        // The second note is on from a fifth of a second to two, and the first one sounds all the time.
        let [first, second] = [(150.0, 0), (400.0, 9_600)].map(|(frequency, from)| Newest { frequency, from });
        let newest = |end: u64| if (9_600..19_200).contains(&end) { second } else { first };
        let value = |n: u64| {
            let other = if (9_600..19_200).contains(&n) { 0.2 } else { 0.0 };
            sin2pi(turns(n, 150.0)) + other * sin2pi(turns(n, 400.0))
        };
        let mut notes = Vec::new();
        let scope = frames_of(&[480; 100], newest, value, |scope, _| {
            if notes.last() != Some(&scope.note) {
                notes.push(scope.note);
            }
        });
        assert_eq!(notes, [first, second, first]);
        // As the wave rises that it was then, with the last of the other's in it.
        let away = away(scope.start - scope.place(0), 150.0, 0.0);
        assert!(away <= 0.04, "{away}");
    }

    #[test]
    fn the_present_goes_on_evenly_and_no_further_behind_than_the_blocks_ask_for() {
        let mut places: Vec<f64> = Vec::new();
        let place = |scope: &Scope| scope.present + f64::from(u32::try_from(scope.first).unwrap());
        frames(
            &[2_048; 100],
            220.0,
            |n| sin2pi(turns(n, 220.0)),
            |scope, n| {
                if n >= 10 {
                    places.push(place(scope));
                }
                // A block and a frame at the most.
                assert!(scope.end() - scope.present <= 2_048.0 + 400.0 + 1e-3);
            },
        );
        let steps: Vec<f64> = places.windows(2).map(|pair| pair[1] - pair[0]).collect();
        // 400 samples a frame, but where it makes up for the rest of a frame, or waits for a block.
        let even = steps.iter().filter(|step| (**step - 400.0).abs() < 1e-3).count();
        assert!(even * 10 >= steps.len() * 9, "{even} of {}", steps.len());
        // After a second in which no frame was drawn it is where it was before.
        let begin = Instant::now();
        let mut scope = Scope::new(2.0);
        send(&mut scope, 0, 4_096, 220.0, false, |n| sin2pi(turns(n, 220.0)));
        assert!(scope.go_on(Some(RATE), begin));
        send(&mut scope, 4_096, 96_000, 220.0, false, |n| sin2pi(turns(n, 220.0)));
        assert!(scope.go_on(Some(RATE), begin + Duration::from_millis(10)));
        assert!(scope.end() - scope.present < 1.0);
    }

    #[test]
    fn a_host_that_has_been_late_or_early_is_followed_closely_again() {
        let (mut scope, begin, mut sent) = (Scope::new(2.0), Instant::now(), 0);
        let mut behind = Vec::new();
        for n in 0..1_000 {
            // A block for each frame, of which six come late and at once, and later six at once too early.
            if !(100..106).contains(&n) {
                let until = 400 * (u64::from(n) + if n < 500 { 1 } else { 7 });
                let count = usize::try_from(until - sent).unwrap();
                send(&mut scope, sent, count, 220.0, false, |n| sin2pi(turns(n, 220.0)));
                sent = until;
            }
            scope.go_on(Some(RATE), begin + Duration::from_secs(1) / 120 * n);
            behind.push(scope.end() - scope.present);
        }
        // Within a second, or two where it had been close.
        for (from, frames) in [(106, 122), (500, 242)] {
            let later = behind[from + frames];
            assert!(behind[from] > 2_000.0 && later < 1.0, "{later}");
        }
    }

    #[test]
    fn a_wave_stands_still_whose_period_is_not_quite_the_note_s() {
        let wave = |place: u64| 0.3f64.mul_add(sin2pi(7.0 * turns(place, 443.0)), sin2pi(turns(place, 443.0)));
        let mut first: Vec<f64> = Vec::new();
        frames(&[256; 200], 440.0, wave, |scope, n| {
            if n < 30 {
                first.clone_from(&scope.picture);
            }
            let apart = scope.picture.iter().zip(&first).map(|(one, other)| (one - other).abs());
            let most = apart.fold(0.0, f64::at_least);
            assert!(most < 0.06, "{most} in frame {n}");
        });
    }

    #[test]
    fn a_period_is_the_note_s_at_the_output_s_rate() {
        let mut scope = Scope::new(3.0);
        send(&mut scope, 0, 64, 440.0, false, |_| 0.5);
        scope.go_on(Some(96_000.0), Instant::now());
        assert!((scope.window() * 440.0 / 96_000.0 - 3.0).abs() < 1e-12);
        assert!((scope.period_of(440.0) * 440.0 / 96_000.0 - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_wave_that_goes_beyond_1_is_drawn_smaller_and_grows_again() {
        let value = |n: u64| (if n < 24_000 { 2.5 } else { 0.1 }) * sin2pi(turns(n, 440.0));
        let mut heights = Vec::new();
        frames(&[64; 1_875], 440.0, value, |scope, _| heights.push(scope.height));
        let near = |height: f64, right: f64| assert!((height / right - 1.0).abs() < 0.02, "{height} for {right}");
        near(heights[50], 2.5);
        // A quarter of a second after the last of it, and long after it.
        let height = heights[60 + 30];
        assert!((1.5..2.3).contains(&height), "{height}");
        near(heights[290], 1.0);
    }

    #[test]
    fn it_stands_still_once_the_wave_is_level_or_nothing_comes() {
        let begin = Instant::now();
        let at = |milliseconds: u64| begin + Duration::from_millis(milliseconds);
        let mut scope = Scope::new(2.0);
        // Nothing has come.
        assert!(!scope.go_on(None, at(0)));
        // It ends: the wave goes out of sight, and then nothing moves.
        send(&mut scope, 1_000, 2_000, 440.0, true, |n| 0.5 * sin2pi(turns(n, 440.0)));
        assert!(scope.go_on(Some(RATE), at(5_000)));
        assert!(scope.go_on(Some(RATE), at(5_010)));
        let mut n = 0;
        while scope.go_on(Some(RATE), at(5_010 + 8 * n)) {
            n += 1;
            assert!(n < 100);
        }
        assert!(n > 2 && scope.picture.iter().all(|y| *y == 0.0));
        // A note after a long silence goes on from its start.
        send(&mut scope, 900_000, 1_000, 440.0, false, |n| {
            0.5 * sin2pi(turns(n, 440.0))
        });
        assert!(scope.go_on(Some(RATE), at(9_000)));
        assert!(scope.go_on(Some(RATE), at(9_010)));
        assert!(scope.picture.iter().any(|y| *y > 0.4));
        // A host that calls no more says no end.
        assert!(scope.go_on(Some(RATE), at(9_100)));
        assert!(!scope.go_on(Some(RATE), at(9_700)));
        assert!(scope.picture.iter().any(|y| *y > 0.4));
        // Its plugin is not active any more.
        assert!(scope.go_on(None, at(9_701)));
        assert!(!scope.go_on(None, at(9_900)));
        assert!(scope.picture.iter().all(|y| *y == 0.0));
    }

    #[test]
    fn what_was_lost_is_not_joined_with_what_comes() {
        let mut scope = Scope::new(2.0);
        let begin = Instant::now();
        send(&mut scope, 0, 1_024, 440.0, false, |_| 1.0);
        assert!(scope.go_on(Some(RATE), begin));
        // Pieces for which there was no room, a few or many, and another activation, whose places begin at 0 again.
        for from in [1_100, 5_000, 0] {
            send(&mut scope, from, 640, 440.0, false, |_| 0.25);
            assert_eq!((scope.first, scope.samples.len()), (from, 640));
            assert!(scope.samples.iter().all(|y| (y - 0.25).abs() < 1e-15));
        }
        // Silence is filled in.
        send(&mut scope, 640, 64, 440.0, true, |_| 0.25);
        send(&mut scope, 800, 64, 440.0, false, |_| 0.5);
        assert_eq!((scope.first, scope.samples.len()), (0, 864));
        assert!(scope.samples[704..800].iter().all(|y| *y == 0.0));
        assert!((scope.samples[800] - 0.5).abs() < 1e-15);
    }

    #[test]
    fn it_holds_no_more_than_it_needs() {
        let scope = frames(&[512; 2_000], 200.0, |n| sin2pi(turns(n, 200.0)), |_, _| ());
        // Sixteen periods for the spectrum, and what has come since.
        assert!(scope.samples.len() < 5_000, "{}", scope.samples.len());
        // The longest wave is a second long, whatever the note.
        let mut scope = Scope::new(2.0);
        send(&mut scope, 0, 64, 1e-300, false, |_| 0.0);
        assert!(scope.window() <= RATE);
        send(&mut scope, 64, 64, 1e300, false, |_| 0.0);
        assert!(scope.window() >= 8.0);
        assert!(scope.go_on(Some(RATE), Instant::now()));
    }

    /// The sides of what a scope draws in a field.
    fn drawn(scope: &Scope, field: Rect) -> Rect {
        let mut scene = Scene::new(Rect::new(0, 0, 400, 400));
        scope.draw(&mut scene, field, 2.0, Colour([1.0; 4]));
        let every = scene.shapes().iter().map(keptone_render::scene::Shape::bounds);
        every
            .reduce(|all, one| Rect {
                left: all.left.min(one.left),
                top: all.top.min(one.top),
                right: all.right.max(one.right),
                bottom: all.bottom.max(one.bottom),
            })
            .unwrap()
    }

    #[test]
    fn a_wave_is_drawn_within_its_field_from_side_to_side() {
        let field = Rect::new(10, 20, 210, 80);
        // As many samples as pixels, more of them, and far more; and one that goes beyond 1.
        for (hertz, reach) in [(480.0, 1.0), (60.0, 1.0), (3.0, 1.0), (480.0, 2.5)] {
            let scope = frames(&[1_024; 200], hertz, |n| reach * sin2pi(turns(n, hertz)), |_, _| ());
            let Rect {
                left,
                top,
                right,
                bottom,
            } = drawn(&scope, field);
            assert_eq!((left, right), (field.left, field.right));
            // The wave's height is the field's, to a pixel.
            assert!(
                (top - field.top).abs() <= 1 && (bottom - field.bottom).abs() <= 1,
                "{top} {bottom}"
            );
        }
        assert_eq!(index(-3.0), 0);
        // What is above 0 lies above the middle, and one sample of many thousands is seen.
        let level = drawn(&frames(&[64; 100], 440.0, |_| 0.5, |_, _| ()), field);
        assert!((34..=36).contains(&level.top) && level.bottom < 40, "{level:?}");
        let spike = |n: u64| if n % 16_000 == 5_000 { 1.0 } else { 0.0 };
        let spikes = drawn(&frames(&[1_024; 100], 3.0, spike, |_, _| ()), field);
        assert!((20..=21).contains(&spikes.top) && spikes.bottom < 53, "{spikes:?}");
    }
}

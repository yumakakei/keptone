// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The axes of a plot (docs/UI.md §4.2): what lies where in it, the lines and the words of round numbers, and how a curve and
//! what lies between two of them are drawn.

use crate::meaning::Unit;
use crate::paint::Paint;
use crate::text::Face;
use keptone_math::MinMax;
use keptone_render::colour::Colour;

/// How many parts of the same height a plot has.
const PARTS: u8 = 4;

/// Round times, one after another: 1, 2 and 5 ms and their tens, as far as binary64 has them.
fn rounds() -> impl Iterator<Item = f64> {
    let tens = core::iter::successors(Some(1e-3f64), |power| Some(10.0 * power));
    let every = tens.flat_map(|power| [power, 2.0 * power, 5.0 * power]);
    every.take_while(|time| time.is_finite())
}

/// The least of them that is no less than a time, and beyond them all the last that binary64 has.
pub(crate) fn round_from(time: f64) -> f64 {
    rounds().find(|round| time <= *round).unwrap_or(f64::MAX)
}

/// Where a plot lies, and what lies where in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Axes {
    /// Its left and its upper edge, its width and its height, within its border.
    pub place: [f64; 4],
    /// What lies at its left edge and at its right one.
    pub across: [f64; 2],
    /// Whether a time lies as far from the left as its square root, so that what takes milliseconds is seen beside what takes
    /// seconds.
    pub is_root: bool,
    /// The levels at its lower edge and at its upper one.
    pub range: [f64; 2],
}

impl Axes {
    /// How far from the left something lies, at one of the edges where it is beyond them.
    pub fn x(&self, own: f64) -> f64 {
        let ([left, _, wide, _], [first, last]) = (self.place, self.across);
        let share = ((own - first) / (last - first)).at_least(0.0).at_most(1.0);
        let share = if self.is_root { share.sqrt() } else { share };
        share.mul_add(wide, left)
    }

    /// What lies at a place.
    fn back(&self, x: f64) -> f64 {
        let ([left, _, wide, _], [first, last]) = (self.place, self.across);
        let share = ((x - left) / wide).at_least(0.0).at_most(1.0);
        let share = if self.is_root { share * share } else { share };
        share.mul_add(last - first, first)
    }

    /// How far down a level lies, also beyond the edges.
    pub fn y(&self, level: f64) -> f64 {
        let ([_, top, _, high], [least, most]) = (self.place, self.range);
        ((most - level) / (most - least)).mul_add(high, top)
    }

    /// Where something is drawn with a level, at the edges where they lie beyond them.
    pub fn at(&self, [own, level]: [f64; 2]) -> [f64; 2] {
        let [_, top, _, high] = self.place;
        [self.x(own), self.y(level).at_least(top).at_most(top + high)]
    }

    /// Round times, from the last one on as many as there is room for, each with its words.
    fn times(&self) -> Vec<(f64, String)> {
        /// How far apart two of them lie at the least.
        const APART: f64 = 40.0;
        let mut times: Vec<(f64, String)> = Vec::new();
        let first = self.x(0.0) + 0.5 * APART;
        // The last of them is the end, which is one of those.
        let every: Vec<f64> = rounds().take_while(|time| *time <= self.across[1]).collect();
        for time in every.into_iter().rev() {
            let last = times.last().map_or(f64::INFINITY, |(time, _)| self.x(*time));
            if self.x(time) >= first && last - self.x(time) >= APART {
                times.push((time, Unit::Second.short(time, 6)));
            }
        }
        times
    }

    /// Draws the lines of round levels.
    pub fn levels(&self, paint: &mut Paint<'_>) {
        for part in 0..=PARTS {
            self.level(paint, f64::from(part) / f64::from(PARTS));
        }
    }

    /// The line at a share of the height.
    pub fn level(&self, paint: &mut Paint<'_>, share: f64) {
        let [left, top, wide, high] = self.place;
        paint.level([left, share.mul_add(high, top), wide, 0.0], paint.theme.raised);
    }

    /// Draws the lines of round times, with the times so far below.
    pub fn seconds(&self, paint: &mut Paint<'_>, below: f64) {
        let [_, top, _, high] = self.place;
        for (time, text) in self.times() {
            paint.upright([self.x(time), top, 0.0, high], paint.theme.raised);
            self.below(paint, time, below, &text);
        }
    }

    /// Writes so far below the plot what lies there, no further to the right than its edge.
    pub fn below(&self, paint: &mut Paint<'_>, own: f64, below: f64, text: &str) {
        let [left, top, wide, high] = self.place;
        let style = paint.beside(Face::Mono, 11.0);
        let half = 0.5 * paint.width(style, text);
        let middle = self.x(own).at_most(left + wide - half);
        paint.centred(style, [middle, top + high + below, 2.0 * half], text);
    }

    /// Draws a curve from one place across to another, as wide as the theme has a line that stands out.
    pub fn curve(
        &self,
        paint: &mut Paint<'_>,
        colour: Colour,
        [from, to]: [f64; 2],
        corners: &[f64],
        of: impl Fn(f64) -> f64,
    ) {
        /// How many places there are for each of the display's pixels.
        const PLACES: f64 = 2.0;
        let grid = paint.grid;
        let [first, last] = [from, to].map(|own| grid.at(self.x(own)));
        let steps = (0..=u16::MAX).map(|n| f64::from(n).mul_add(1.0 / PLACES, first));
        let between = steps.take_while(|x| *x < last).map(|x| self.back(x / grid.0));
        let mut every: Vec<f64> = between.chain([from, to]).collect();
        // Its corners lie between those.
        every.extend(corners.iter().filter(|corner| (from..to).contains(*corner)));
        every.sort_by(f64::total_cmp);
        self.through(paint, colour, every.into_iter().map(|own| [own, of(own)]));
    }

    /// Draws straight lines from one point to the next, as wide as a curve.
    pub fn through(&self, paint: &mut Paint<'_>, colour: Colour, points: impl Iterator<Item = [f64; 2]>) {
        let grid = paint.grid;
        let points: Vec<[f64; 2]> = points.map(|point| self.at(point).map(|side| grid.at(side))).collect();
        let width = grid.pen(paint.theme.stroke[1]);
        paint.scene.plot(&points, width, colour);
    }

    /// Draws a broken line down from a place, so far.
    pub fn broken(paint: &mut Paint<'_>, [x, top]: [f64; 2], high: f64) {
        /// How long a piece of it is, and how far the next one lies from its beginning.
        const DASH: [f64; 2] = [3.0, 6.0];
        let mut down = 0.0;
        while down < high {
            let length = DASH[0].at_most(high - down);
            paint.upright([x - 0.5, top + down, 1.0, length], paint.theme.text_secondary);
            down += DASH[1];
        }
    }

    /// Draws what lies between two curves.
    pub fn between(&self, paint: &mut Paint<'_>, colour: Colour, of: impl Fn(f64) -> [f64; 2]) {
        /// The places at which a column of pixels is asked for.
        const PLACES: u16 = 8;
        let grid = paint.grid;
        let [left, _, wide, _] = self.place;
        let first = grid.edge(left);
        let count = u16::try_from(grid.edge(left + wide) - first).unwrap_or(0);
        let mut sides = [Vec::new(), Vec::new()];
        for n in 0..=count.saturating_mul(PLACES) {
            let own = self.back((f64::from(first) + f64::from(n) / f64::from(PLACES)) / grid.0);
            let [one, other] = of(own).map(|level| grid.at(self.at([own, level])[1]));
            sides[0].push(one.at_most(other));
            sides[1].push(one.at_least(other));
        }
        let [upper, lower] = sides;
        paint.scene.between(first, &upper, &lower, colour);
    }
}

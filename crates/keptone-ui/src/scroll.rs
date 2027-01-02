// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What is higher than the view in which it lies (docs/UI.md §2.3, §2.9, §4.4): the inspector's sections, those of the
//! settings and the rows of the operators' table. A wheel moves it, a bar at the view's right side does, and so do keys
//! that go to what is not to be seen.

use crate::paint::Paint;
use crate::places::{Places, Target};
use keptone_math::MinMax;

/// How far a notch of a wheel moves it.
const NOTCH: f64 = 48.0;
/// How wide the bar is, how much of the view's right side is the pointer's to find it, and what of that stays free beside it.
const BAR: f64 = 4.0;
const WIDE: f64 = 14.0;
const ASIDE: f64 = 3.0;
/// How high it is at the least, unless that is more than half of the view.
const LEAST: f64 = 24.0;

/// How far something has been moved up in its view.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scroll {
    up: f64,
    /// How high it is, and its view, as they were shown last.
    all: f64,
    view: f64,
}

impl Scroll {
    /// Moves it by so many notches of a wheel.
    pub fn turn(&mut self, notches: f64) {
        self.go(-notches * NOTCH);
    }

    /// The same by the bar's way down, which goes through all of it between the view's ends.
    pub fn pull(&mut self, down: f64) {
        let way = self.view - self.bar();
        if way > 0.0 {
            self.go(down * self.most() / way);
        }
    }

    /// How high the bar is: as much of the view as the view is of all.
    fn bar(&self) -> f64 {
        let least = LEAST.at_most(0.5 * self.view);
        (self.view / self.all * self.view).at_least(least)
    }

    /// Moves it so far down.
    pub fn go(&mut self, by: f64) {
        self.up = (self.up + by).at_least(0.0).at_most(self.most());
    }

    /// Moves it as little as shows what lies in it from one height to another.
    pub fn show(&mut self, [from, to]: [f64; 2]) {
        let below = to - self.up - self.view;
        self.go(if below > 0.0 {
            below
        } else {
            (from - self.up).at_most(0.0)
        });
    }

    /// How far it can be moved.
    fn most(&self) -> f64 {
        (self.all - self.view).at_least(0.0)
    }

    /// Has it be so high in a view so high, and says how far it is moved up there.
    pub fn fit(&mut self, all: f64, view: f64) -> f64 {
        (self.all, self.view) = (all, view);
        self.go(0.0);
        self.up
    }

    /// Draws the bar that says what of it is to be seen in its view, where that is not all of it.
    pub fn draw(&self, paint: &mut Paint<'_>, places: &mut Places, [left, top, wide, high]: [f64; 4]) {
        if self.most() > 0.0 && high > 0.0 {
            places.note([left + wide - WIDE, top, WIDE, high], Target::Bar);
            let theme = paint.theme;
            let colour = if places.is_touched_here(Target::Bar) {
                theme.text_secondary
            } else {
                theme.rule
            };
            let bar = self.bar();
            let from = (high - bar).mul_add(self.up / self.most(), top);
            paint.upright([left + wide - ASIDE - BAR, from, BAR, bar], colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Scroll;

    #[test]
    fn what_is_moved_stays_in_its_view() {
        let mut own = Scroll::default();
        // Nothing has been shown yet that could be moved.
        own.turn(-3.0);
        own.pull(10.0);
        assert_eq!(own.fit(500.0, 200.0), 0.0);
        own.turn(-1.0);
        assert_eq!(own.fit(500.0, 200.0), 48.0);
        own.go(1_000.0);
        assert_eq!(own.fit(500.0, 200.0), 300.0);
        // The bar goes a view's height while all of it goes by.
        own.pull(-60.0);
        assert_eq!(own.fit(500.0, 200.0), 150.0);
        // Also where it is as low as it gets, in all of the way that is left for it.
        let mut rows = Scroll::default();
        rows.fit(24_000.0, 200.0);
        rows.pull(44.0);
        assert!((rows.fit(24_000.0, 200.0) - 0.25 * 23_800.0).abs() < 1e-9);
        rows.pull(132.0);
        assert!((rows.fit(24_000.0, 200.0) - 23_800.0).abs() < 1e-9);
        // As little as shows something, which may be there already.
        for (place, up) in [
            ([100.0, 130.0], 100.0),
            ([290.0, 310.0], 110.0),
            ([150.0, 180.0], 110.0),
            ([110.0, 310.0], 110.0),
            ([490.0, 520.0], 300.0),
        ] {
            own.show(place);
            assert_eq!(own.fit(500.0, 200.0), up, "{place:?}");
        }
        // Where there is less of it than before it comes down with that.
        assert_eq!(own.fit(210.0, 200.0), 10.0);
        assert_eq!(own.fit(100.0, 200.0), 0.0);
        own.turn(-5.0);
        assert_eq!(own.fit(100.0, 200.0), 0.0);
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! From the editor's own pixels to the display's (docs/UI.md §2.5): places and sizes are
//! logical, and each edge of what is drawn lies on the nearest of the display's pixels.

use keptone_math::MinMax;
use keptone_render::scene::Rect;

/// The widest that a line is drawn, in the display's pixels: wider than any window, all of which it covers then.
const WIDEST: f64 = 65_536.0;

/// So many of the display's pixels for each logical one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid(pub f64);

impl Grid {
    /// A place or a length, wherever it lies.
    #[must_use]
    pub fn at(self, logical: f64) -> f64 {
        logical * self.0
    }

    /// The nearest edge of a pixel to a place.
    #[must_use]
    pub fn edge(self, logical: f64) -> i32 {
        whole(self.at(logical).round())
    }

    /// The same as a number.
    #[must_use]
    pub fn on_edge(self, logical: f64) -> f64 {
        f64::from(self.edge(logical))
    }

    /// How wide a line is, whole pixels and one at the least.
    #[must_use]
    pub fn stroke(self, logical: f64) -> i32 {
        whole(self.pen(logical).round())
    }

    /// How wide one is that follows a curve, one pixel at the least.
    #[must_use]
    pub fn pen(self, logical: f64) -> f64 {
        self.at(logical).at_least(1.0).at_most(WIDEST)
    }

    /// The middle of a line that lies about a place and covers whole pixels.
    #[must_use]
    pub fn middle(self, logical: f64, stroke: i32) -> f64 {
        let half = 0.5 * f64::from(stroke);
        (self.at(logical) - half).round() + half
    }

    /// A rectangle by its left and its upper edge, its width and its height.
    #[must_use]
    pub fn rect(self, [left, top, wide, high]: [f64; 4]) -> Rect {
        Rect::new(
            self.edge(left),
            self.edge(top),
            self.edge(left + wide),
            self.edge(top + high),
        )
    }

    /// The size of a letter.
    #[must_use]
    pub fn letter(self, logical: f64) -> f32 {
        single(self.at(logical))
    }
}

/// A whole number of pixels.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the nearest that an i32 holds"
)]
fn whole(value: f64) -> i32 {
    value as i32
}

/// A size as the fonts have it.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the nearest that binary32 holds"
)]
fn single(value: f64) -> f32 {
    value as f32
}

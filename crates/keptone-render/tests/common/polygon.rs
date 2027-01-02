// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the shapes' formulas and the masks are held against: the area of a polygon
//! within a pixel, by cutting the polygon at the pixel's four sides (Sutherland and
//! Hodgman) and taking what is left by the shoelace formula, which shares nothing
//! with the crate's own ways.

use std::cell::RefCell;
use std::collections::HashMap;

/// What of a polygon lies where `a`·x + `b`·y is `c` at the most.
pub fn cut(polygon: &[[f64; 2]], [a, b, c]: [f64; 3]) -> Vec<[f64; 2]> {
    let beyond = |p: [f64; 2]| a.mul_add(p[0], b * p[1]) - c;
    let mut left = Vec::with_capacity(polygon.len() + 4);
    for (n, &to) in polygon.iter().enumerate() {
        let from = polygon[(n + polygon.len() - 1) % polygon.len()];
        let (before, after) = (beyond(from), beyond(to));
        if (before <= 0.0) != (after <= 0.0) {
            let at = before / (before - after);
            left.push([
                (to[0] - from[0]).mul_add(at, from[0]),
                (to[1] - from[1]).mul_add(at, from[1]),
            ]);
        }
        if after <= 0.0 {
            left.push(to);
        }
    }
    left
}

/// The area of a polygon, below 0 where it runs the other way round.
pub fn area(polygon: &[[f64; 2]]) -> f64 {
    let cross = |n: usize| {
        let (p, q) = (polygon[n], polygon[(n + 1) % polygon.len()]);
        p[0].mul_add(q[1], -(p[1] * q[0]))
    };
    0.5 * (0..polygon.len()).map(cross).sum::<f64>()
}

/// A polygon, and what of it lies within the rows of pixels that were asked for.
#[derive(Debug)]
pub struct Polygon {
    /// Its points, one after another around it.
    pub points: Vec<[f64; 2]>,
    rows: RefCell<HashMap<u64, Vec<[f64; 2]>>>,
}

impl Polygon {
    /// By its points.
    pub fn new(points: Vec<[f64; 2]>) -> Self {
        Self {
            points,
            rows: RefCell::default(),
        }
    }

    /// What of it lies within the pixel whose upper left corner is a point.
    pub fn within(&self, [x, y]: [f64; 2]) -> Vec<[f64; 2]> {
        let mut rows = self.rows.borrow_mut();
        let row = rows.entry(y.to_bits()).or_insert_with(|| {
            let below = cut(&self.points, [0.0, -1.0, -y]);
            cut(&below, [0.0, 1.0, y + 1.0])
        });
        cut(&cut(row, [-1.0, 0.0, -x]), [1.0, 0.0, x + 1.0])
    }

    /// The area of that.
    pub fn share(&self, pixel: [f64; 2]) -> f64 {
        area(&self.within(pixel))
    }
}

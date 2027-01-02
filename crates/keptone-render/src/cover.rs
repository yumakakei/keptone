// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The share of a pixel that a shape covers, by the shape's own formula
//! (docs/DESIGN.md §8.3).
//!
//! A pixel is a square of side 1, and its share is the area of the shape within
//! it. A shape stays what it is, an arc by its middle and its radius and not by
//! points along it, so that the area comes from an integral over the pixel, in
//! closed form for straight edges and by a rule of five points between the places
//! at which an arc crosses the pixel's sides. The shaders take the same formulas in
//! binary32.

use keptone_math::MinMax;

/// Gauss and Legendre's rule of five points for a mean from −1 to 1: the nodes on
/// either side of 0 and their weights, and 0's own.
const NODES: [[f64; 2]; 2] = [
    [0.538_469_310_105_683_1, 0.239_314_335_249_683_24],
    [0.906_179_845_938_664, 0.118_463_442_528_094_54],
];
const MIDDLE: f64 = 0.284_444_444_444_444_44;

/// The mean of a straight line's height over a pixel's width, held between the
/// pixel's edges, from its heights at the two sides: the share of the pixel on
/// one side of the line.
///
/// Each of its differences is one of two values as they are, so that the mean
/// of a line that lies far beyond the pixel is 0 or 1 without a rounding.
pub(crate) fn mean(from: f64, to: f64) -> f64 {
    let (low, high) = (from.clamp(0.0, 1.0), to.clamp(0.0, 1.0));
    let run = to - from;
    if run == 0.0 {
        return low;
    }
    let beyond = to.at_least(1.0) - from.at_least(1.0);
    ((high - low) * 0.5 * (low + high) + beyond) / run
}

/// The share of a pixel on the inner side of a straight line: its middle lies
/// `depth` within, along the line's normal, of length 1.
pub(crate) fn side(depth: f64, normal: [f64; 2]) -> f64 {
    let [x, y] = normal.map(f64::abs);
    let (most, least) = (x.at_least(y), x.at_most(y));
    mean(0.5 + (depth - 0.5 * least) / most, 0.5 + (depth + 0.5 * least) / most)
}

/// The share of a pixel within `half` of a straight line, on either side of it:
/// the pixel's middle lies `away` from the line along its normal.
pub(crate) fn strip(away: f64, half: f64, normal: [f64; 2]) -> f64 {
    side(half - away, normal) - side(-half - away, normal)
}

/// The share of a pixel within a corner that an arc rounds, or within a disc.
///
/// The pixel's middle lies at `[x, y]` from the arc's middle, the corner towards
/// larger numbers; beyond the arc's ends the box goes on straight, for `straight`
/// along each axis, until the next corner's arc begins, so that a disc is a
/// corner of no straight sides, and a rectangle of any sides one of no radius.
///
/// The width of the box within the pixel is integrated along the axis along
/// which its edge is the steeper: all of it where the edge lies beyond the pixel,
/// and up to the edge between the places where it crosses the pixel's two sides,
/// by the rule of five points. Of a box two pixels wide and high or more the share
/// is within 0.001 of the exact area at every radius, within 0.0002 from one of 1.5
/// on, and within 2·10⁻⁵ from 2.
pub(crate) fn corner([x, y]: [f64; 2], radius: f64, straight: [f64; 2]) -> f64 {
    let (across, up, wide, straight) = if x > y {
        (x, y, straight[0], straight[1])
    } else {
        (y, x, straight[1], straight[0])
    };
    let (near, low, high) = (across - 0.5, up - 0.5, up + 0.5);
    // Beside a straight side, or between it and the one across from it where they lie nearer to one another than a pixel.
    let beside = (radius - near).clamp(0.0, 1.0).at_most(2.0f64.mul_add(radius, wide));
    if high <= 0.0 {
        return beside;
    }
    let square = radius * radius;
    let edge = |height: f64| height.mul_add(-height, square).at_least(0.0).sqrt();
    let whole = if near + 1.0 < radius { edge(near + 1.0) } else { 0.0 };
    let end = if near > 0.0 { edge(near) } else { radius };
    let below = |height: f64| {
        let (from, to) = (height.at_most(whole), height.at_most(end));
        let (middle, half) = (f64::midpoint(from, to), 0.5 * (to - from));
        let pair = |[node, weight]: [f64; 2]| weight * (edge(middle - node * half) + edge(middle + node * half));
        let mean = MIDDLE.mul_add(edge(middle), pair(NODES[0]) + pair(NODES[1]));
        (to - from).mul_add(mean - near, from)
    };
    let rest = if low >= 0.0 {
        -below(low)
    } else {
        beside * (-low).at_most(straight) + below((-low - straight).at_least(0.0))
    };
    below(high) + rest
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Masks against the exact share of each pixel (docs/DESIGN.md §8.3): of drawn
//! outlines of lines and curves, with a hole or with a part that lies over
//! another, by a pixel or by its stripes, moved by any part of a pixel.

#[path = "common/polygon.rs"]
mod polygon;
#[path = "common/random.rs"]
mod random;

use keptone_render::outline::{Mask, Outline, Stripes};
use polygon::{Polygon, area, cut};
use random::Random;

/// How many straight pieces a curve is cut into for the polygon, the furthest of
/// which lies 16/(4·256²) of a pixel from a curve that bends by 16 pixels.
const PIECES: u32 = 256;

/// Half a code, and what the polygon and the roundings may add.
const HALF_A_CODE: f64 = 0.5 / 1023.0 + 1e-4;

/// A contour, as an outline takes it and as a polygon.
struct Contour {
    curves: Vec<([f64; 2], [f64; 2])>,
    start: [f64; 2],
    polygon: Vec<[f64; 2]>,
}

impl Contour {
    /// Around a middle, by points that bend its curves at rising angles, some
    /// of them corners, near enough to one another that it stays outside six tenths of
    /// the lesser radius and never crosses itself; the other way round for a
    /// hole.
    fn around(random: &mut Random, middle: [f64; 2], radii: [f64; 2], corners: bool, back: bool) -> Self {
        let count = 5 + random.below(6);
        let step = std::f64::consts::TAU / f64::from(u32::try_from(count).unwrap());
        let mut points: Vec<[f64; 2]> = (0..count)
            .map(|n| {
                let angle = step * (f64::from(u32::try_from(n).unwrap()) + random.between(-0.2, 0.2));
                let radius = random.between(radii[0], radii[1]);
                [
                    radius.mul_add(angle.cos(), middle[0]),
                    radius.mul_add(angle.sin(), middle[1]),
                ]
            })
            .collect();
        if back {
            points.reverse();
        }
        let halfway = |p: [f64; 2], q: [f64; 2]| [f64::midpoint(p[0], q[0]), f64::midpoint(p[1], q[1])];
        let start = halfway(points[count - 1], points[0]);
        let mut contour = Self {
            curves: Vec::new(),
            start,
            polygon: vec![start],
        };
        for (n, &by) in points.iter().enumerate() {
            let to = halfway(by, points[(n + 1) % count]);
            if corners && random.below(3) == 0 {
                contour.to(halfway(*contour.polygon.last().unwrap(), by), by);
                contour.to(halfway(by, to), to);
            } else {
                contour.to(by, to);
            }
        }
        contour
    }

    fn to(&mut self, by: [f64; 2], to: [f64; 2]) {
        let from = *self.polygon.last().unwrap();
        self.curves.push((by, to));
        for n in 1..=PIECES {
            let t = f64::from(n) / f64::from(PIECES);
            let along = |n: usize| (1.0 - t) * (1.0 - t) * from[n] + 2.0 * t * (1.0 - t) * by[n] + t * t * to[n];
            self.polygon.push([along(0), along(1)]);
        }
    }

    fn draw(&self, outline: &mut Outline) {
        outline.move_to(self.start);
        for &(by, to) in &self.curves {
            outline.quad_to(by, to);
        }
    }
}

/// The share of each pixel's colours as a mask holds it.
fn shares(mask: &Mask, x: i32, y: i32) -> [f64; 3] {
    let (Ok(column), Ok(row)) = (usize::try_from(x - mask.left), usize::try_from(y - mask.top)) else {
        return [0.0; 3];
    };
    if column >= mask.width || row * mask.width + column >= mask.pixels.len() {
        return [0.0; 3];
    }
    let word = mask.pixels[row * mask.width + column];
    [0, 10, 20].map(|shift| f64::from(word >> shift & 1023) / 1023.0)
}

/// Compares a mask with what a pixel at a point covers of the inside, everywhere
/// about it, and gives the furthest that they lie apart.
fn compare(mask: &Mask, stripes: Stripes, inside: impl Fn([f64; 2]) -> f64) -> f64 {
    let height = mask.pixels.len().checked_div(mask.width).unwrap_or(0);
    let (right, bottom) = (i32::try_from(mask.width).unwrap(), i32::try_from(height).unwrap());
    let mut worst = 0.0f64;
    for y in mask.top - 2..mask.top + bottom + 2 {
        for x in mask.left - 2..mask.left + right + 2 {
            for (stripe, share) in shares(mask, x, y).into_iter().enumerate() {
                let place = f64::from(u32::try_from(stripe).unwrap()) / 3.0 - 1.0 / 3.0;
                let [dx, dy] = match stripes {
                    Stripes::None => [0.0, 0.0],
                    Stripes::Rgb => [place, 0.0],
                    Stripes::Bgr => [-place, 0.0],
                    Stripes::VerticalRgb => [0.0, place],
                    Stripes::VerticalBgr => [0.0, -place],
                };
                let apart = (share - inside([f64::from(x) + dx, f64::from(y) + dy])).abs();
                worst = if apart > worst { apart } else { worst };
            }
        }
    }
    worst
}

const EVERY: [Stripes; 5] = [
    Stripes::None,
    Stripes::Rgb,
    Stripes::Bgr,
    Stripes::VerticalRgb,
    Stripes::VerticalBgr,
];

#[test]
fn a_mask_holds_the_share_of_each_pixel_that_an_outline_covers() {
    let mut random = Random(0x6d61_736b);
    let mut worst = 0.0f64;
    for n in 0..60 {
        let size = [1.0, 3.0, 8.0][n % 3];
        let middle = [random.between(-3.0, 3.0), random.between(-3.0, 3.0)];
        let outer = Contour::around(&mut random, middle, [0.7 * size, size], n % 2 == 0, false);
        let hole = Contour::around(&mut random, middle, [0.1 * size, 0.3 * size], n % 4 == 1, true);
        let mut outline = Outline::default();
        outer.draw(&mut outline);
        hole.draw(&mut outline);
        outline.close();
        let shift = [random.between(0.0, 1.0), random.between(0.0, 1.0)];
        let stripes = EVERY[n % 5];
        let [outer, hole] = [outer, hole].map(|contour| Polygon::new(contour.polygon));
        let inside = |[x, y]: [f64; 2]| {
            let pixel = [x - shift[0], y - shift[1]];
            outer.share(pixel) + hole.share(pixel)
        };
        let apart = compare(&outline.mask(shift, stripes), stripes, inside);
        assert!(apart <= HALF_A_CODE, "outline {n}, {stripes:?}: {apart}");
        worst = if apart > worst { apart } else { worst };
    }
    println!(
        "the furthest from the exact share: {worst:.6}, half a code {:.6}",
        0.5 / 1023.0
    );
}

#[test]
fn parts_that_lie_over_one_another_cover_a_pixel_once() {
    let mut random = Random(0x6f76_6572);
    let mut worst = 0.0f64;
    for n in 0..40 {
        let size = [2.0, 5.0][n % 2];
        // The first is convex: its points lie on a circle.
        let first = Contour::around(&mut random, [0.0, 0.0], [size, size], false, false);
        let middle = [random.between(-size, size), random.between(-size, size)];
        let second = Contour::around(&mut random, middle, [0.5 * size, size], n % 4 < 2, false);
        let mut outline = Outline::default();
        first.draw(&mut outline);
        second.draw(&mut outline);
        outline.close();
        let [first, second] = [first, second].map(|contour| Polygon::new(contour.polygon));
        let shared = |pixel: [f64; 2]| {
            let mut left = second.within(pixel);
            for pair in first.points.windows(2) {
                let (p, q) = (pair[0], pair[1]);
                left = cut(
                    &left,
                    [
                        q[1] - p[1],
                        p[0] - q[0],
                        p[0].mul_add(q[1] - p[1], p[1] * (p[0] - q[0])),
                    ],
                );
                if left.is_empty() {
                    return 0.0;
                }
            }
            area(&left)
        };
        let whole = |pixel: [f64; 2]| {
            let (one, other) = (first.share(pixel), second.share(pixel));
            let both = if one > 0.0 && other > 0.0 { shared(pixel) } else { 0.0 };
            one + other - both
        };
        let apart = compare(&outline.mask([0.0, 0.0], Stripes::None), Stripes::None, whole);
        assert!(apart <= HALF_A_CODE, "outline {n}: {apart}");
        worst = if apart > worst { apart } else { worst };
    }
    println!("the furthest from the exact share: {worst:.6}");
}

#[test]
fn an_outline_whose_sides_lie_between_pixels_fills_them_to_the_last() {
    // A box, one drawn the other way round, and corners of it cut off, with points between pixels and thirds of them.
    let contours: [&[[f64; 2]]; 4] = [
        &[[-2.0, -1.0], [3.0, -1.0], [3.0, 4.0], [-2.0, 4.0]],
        &[[-2.0, 4.0], [3.0, 4.0], [3.0, -1.0], [-2.0, -1.0]],
        &[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]],
        &[[0.0, 0.0], [2.0, 3.0], [4.0, 3.0], [4.0, 6.0], [0.0, 6.0]],
    ];
    for (n, points) in contours.into_iter().enumerate() {
        for (shift, stripes) in [0.0, 1.0, 1.0 / 3.0]
            .into_iter()
            .flat_map(|shift| EVERY.map(|stripes| (shift, stripes)))
        {
            let mut outline = Outline::default();
            outline.move_to(points[0]);
            points[1..].iter().for_each(|point| outline.line_to(*point));
            outline.close();
            let polygon = Polygon::new(points.to_vec());
            let inside = |[x, y]: [f64; 2]| polygon.share([x - shift, y - shift]).abs();
            let apart = compare(&outline.mask([shift; 2], stripes), stripes, inside);
            assert!(
                apart <= HALF_A_CODE,
                "contour {n}, moved by {shift}, {stripes:?}: {apart}"
            );
        }
    }
}

#[test]
fn a_contour_that_is_left_open_is_closed_by_a_straight_line() {
    let [mut open, mut closed] = [Outline::default(), Outline::default()];
    for start in [[1.0, 1.0], [9.0, 2.0]] {
        open.move_to(start);
        closed.move_to(start);
        for to in [[3.0, 5.0], [-2.0, 4.0]] {
            let point = [start[0] + to[0], start[1] + to[1]];
            open.line_to(point);
            closed.line_to(point);
        }
        closed.line_to(start);
    }
    open.close();
    assert_eq!(open.mask([0.0; 2], Stripes::None), closed.mask([0.0; 2], Stripes::None));
}

#[test]
fn an_outline_of_no_height_or_of_nothing_has_no_mask() {
    let mut outline = Outline::default();
    assert_eq!(outline.mask([0.0, 0.0], Stripes::Rgb), Mask::default());
    outline.move_to([1.0, 2.0]);
    outline.line_to([5.0, 2.0]);
    outline.close();
    assert_eq!(outline.mask([0.0, 0.0], Stripes::None), Mask::default());
}

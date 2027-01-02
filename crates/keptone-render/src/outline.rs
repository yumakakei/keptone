// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Outlines of letters and icons, and the masks that keep what share of each
//! pixel they cover (docs/DESIGN.md §8.3).
//!
//! An outline is straight lines and quadratic curves, as a font has them, and
//! stays so: the area to the right of a curve within a pixel is the integral of
//! a polynomial between the places at which the curve crosses the pixel's sides,
//! which a rule of three points gives exactly. Nothing is cut into short straight
//! lines, so that a mask's error is that of its codes alone, half of one in 1023.

use keptone_math::MinMax;

/// How a letter's mask tells apart the three stripes of colour that a pixel of
/// a display is made of, if at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Stripes {
    /// One share a pixel.
    #[default]
    None,
    /// Stripes side by side, red at the left.
    Rgb,
    /// Stripes side by side, blue at the left.
    Bgr,
    /// Stripes one above the other, red at the top.
    VerticalRgb,
    /// Stripes one above the other, blue at the top.
    VerticalBgr,
}

/// The shares of a rectangle's pixels that an outline covers, a word a pixel, row
/// after row: red's in the lowest ten bits, green's in the next ten and blue's in
/// the ten after them, 1023 for all of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mask {
    /// How far right of the outline's origin the first column of pixels lies.
    pub left: i32,
    /// How far below it the first row lies.
    pub top: i32,
    /// How many pixels a row has.
    pub width: usize,
    /// The words of all rows.
    pub pixels: Vec<u32>,
}

/// A part of a curve along which x and y only rise or only fall: its polynomials
/// from the upper end at 0 to the lower one at 1, and whether the outline runs
/// down it or up.
#[derive(Clone, Copy, Debug)]
struct Piece {
    x: Run,
    y: Run,
    down: bool,
}

/// A polynomial of degree two that only rises or only falls from 0 to 1.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Its value at 0, half its slope there, half its slope's growth, and its value at 1.
    from: f64,
    slope: f64,
    bend: f64,
    to: f64,
}

impl Run {
    /// By the values of a curve's three points, the middle one held between the
    /// others, so that what rounding leaves of a turn is none.
    fn new(from: f64, by: f64, to: f64) -> Self {
        let by = by.clamp(from.at_most(to), from.at_least(to));
        Self {
            from,
            slope: by - from,
            bend: (to - by) - (by - from),
            to,
        }
    }

    fn at(&self, t: f64) -> f64 {
        self.bend.mul_add(t, 2.0 * self.slope).mul_add(t, self.from)
    }

    /// Half the slope.
    fn rate(&self, t: f64) -> f64 {
        self.bend.mul_add(t, self.slope)
    }

    /// Where it has a value between its ends': the root by the form whose sum has
    /// two terms of one sign.
    fn place(&self, value: f64) -> f64 {
        let way = value - self.from;
        let root = self.bend.mul_add(way, self.slope * self.slope).at_least(0.0).sqrt();
        let below = self.slope + if self.to < self.from { -root } else { root };
        if below == 0.0 {
            0.0
        } else {
            (way / below).clamp(0.0, 1.0)
        }
    }
}

/// A closed outline of one or more contours in pixels, x to the right and y down
/// the page, whose inside is what its contours wind around, whichever way and
/// however often.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    pieces: Vec<Piece>,
    start: [f64; 2],
    at: [f64; 2],
}

impl Outline {
    /// Closes the contour that was begun last, and begins another at a point.
    pub fn move_to(&mut self, point: [f64; 2]) {
        self.close();
        (self.start, self.at) = (point, point);
    }

    /// Goes on in a straight line.
    pub fn line_to(&mut self, point: [f64; 2]) {
        let middle = std::array::from_fn(|n| f64::midpoint(self.at[n], point[n]));
        self.piece(middle, point);
        self.at = point;
    }

    /// Goes on along the quadratic curve that a point beside it bends.
    pub fn quad_to(&mut self, by: [f64; 2], point: [f64; 2]) {
        let from = self.at;
        // Where the curve turns along either axis.
        let mut turns = [0.0, 1.0, 1.0, 1.0];
        for n in 0..2 {
            let (there, back) = (by[n] - from[n], point[n] - by[n]);
            if there * back < 0.0 {
                turns[n + 1] = there / (there - back);
            }
        }
        turns.sort_by(f64::total_cmp);
        // The point that bends the part between two places, or lies at one, by the curve's polar form.
        let polar = |s: f64, t: f64| {
            let along = |n: usize| {
                let (first, second) = (
                    (by[n] - from[n]).mul_add(t, from[n]),
                    (point[n] - by[n]).mul_add(t, by[n]),
                );
                (second - first).mul_add(s, first)
            };
            [along(0), along(1)]
        };
        for pair in turns.windows(2) {
            if pair[0] < pair[1] {
                let end = if pair[1] < 1.0 { polar(pair[1], pair[1]) } else { point };
                self.piece(polar(pair[0], pair[1]), end);
                self.at = end;
            }
        }
        self.at = point;
    }

    /// Closes the contour by a straight line to its beginning.
    pub fn close(&mut self) {
        self.line_to(self.start);
    }

    /// Adds a part from where the outline is, but for a level one, which bounds no
    /// area to its right.
    fn piece(&mut self, by: [f64; 2], to: [f64; 2]) {
        let from = self.at;
        let down = to[1] > from[1];
        if down || to[1] < from[1] {
            let (upper, lower) = if down { (from, to) } else { (to, from) };
            let [x, y] = std::array::from_fn(|n| Run::new(upper[n], by[n], lower[n]));
            self.pieces.push(Piece { x, y, down });
        }
    }
}

/// The sums of a mask's rows: at each cell what the edges give it more than the
/// cell before it, so that the running total along a row is the share covered.
#[derive(Debug)]
struct Sums {
    /// The first column's and the first row's place.
    left: f64,
    top: f64,
    /// How many a row has, two more than its cells: an edge at the right side of the
    /// last one gives to the two beyond.
    wide: usize,
    cells: Vec<f64>,
}

impl Sums {
    /// Adds the area to the right of a piece between two heights within a row, or
    /// takes it away.
    fn add(&mut self, row: usize, piece: &Piece, [upper, lower]: [f64; 2], sign: f64) {
        let sums = &mut self.cells[row * self.wide..(row + 1) * self.wide];
        let (mut from, end) = (piece.y.place(upper), piece.y.place(lower));
        let (first, last) = (piece.x.at(from), piece.x.at(end));
        let right = last > first;
        let mut cell = first.floor();
        while from < end {
            // The part within a column of cells, as far as its next side.
            let side = if right { cell + 1.0 } else { cell };
            let through = if right { side < last } else { side > last };
            let to = if through {
                piece.x.place(side).at_least(from)
            } else {
                end
            };
            let middle = f64::midpoint(from, to);
            // Twice the area to the left within the cells, times the part's length: of degree three in the place.
            let left = |t: f64| (piece.x.at(t) - cell) * piece.y.rate(t);
            let moment = sign * (to - from) * (left(from) + 4.0 * left(middle) + left(to)) / 3.0;
            let height = sign * (to - from) * 2.0 * piece.y.rate(middle);
            let column = index(cell - self.left).min(sums.len() - 2);
            sums[column] += height - moment;
            sums[column + 1] += moment;
            from = to;
            cell += if right { 1.0 } else { -1.0 };
        }
    }
}

impl Piece {
    /// Where it lies at a height.
    fn across(&self, height: f64) -> f64 {
        self.x.at(self.y.place(height))
    }

    /// The same moved, and then stretched to so many cells a pixel.
    fn moved(&self, shift: [f64; 2], cells: [f64; 2]) -> Self {
        let run = |run: &Run, n: usize| Run {
            from: (run.from + shift[n]) * cells[n],
            slope: run.slope * cells[n],
            bend: run.bend * cells[n],
            to: (run.to + shift[n]) * cells[n],
        };
        Self {
            x: run(&self.x, 0),
            y: run(&self.y, 1),
            down: self.down,
        }
    }
}

/// Where the first of two pieces that lies to the left in the middle of a band lies
/// to the right at an end of it, the place between at which they meet.
fn crossing(left: &Piece, right: &Piece, [upper, middle, lower]: [f64; 3]) -> Option<f64> {
    const NEAR: f64 = 1e-9;
    let after = |height: f64| left.across(height) - right.across(height);
    [upper, lower].into_iter().find_map(|end| {
        if after(end) <= NEAR {
            return None;
        }
        let (mut out, mut within) = (end, middle);
        for _ in 0..48 {
            let half = f64::midpoint(out, within);
            *(if after(half) > 0.0 { &mut out } else { &mut within }) = half;
        }
        (within - upper > NEAR && lower - within > NEAR).then_some(within)
    })
}

impl Outline {
    /// The mask of the outline moved by a part of a pixel. With stripes, a colour's
    /// share is that of a pixel's width around the colour's own stripe, so that the
    /// three of them together cover what they would without.
    #[must_use]
    pub fn mask(&self, shift: [f64; 2], stripes: Stripes) -> Mask {
        let cells = match stripes {
            Stripes::None => [1, 1],
            Stripes::Rgb | Stripes::Bgr => [3, 1],
            Stripes::VerticalRgb | Stripes::VerticalBgr => [1, 3],
        };
        let pieces: Vec<Piece> = self
            .pieces
            .iter()
            .map(|piece| piece.moved(shift, cells.map(real)))
            .collect();
        let Some(ends) = pieces
            .iter()
            .map(|p| [p.x.from.at_most(p.x.to), p.y.from, p.x.from.at_least(p.x.to), p.y.to])
            .reduce(|a, b| {
                [
                    a[0].at_most(b[0]),
                    a[1].at_most(b[1]),
                    a[2].at_least(b[2]),
                    a[3].at_least(b[3]),
                ]
            })
        else {
            return Mask::default();
        };
        // Whole pixels around it, and with stripes the cell more on either side that a colour of theirs sees.
        let spare = cells.map(|n| if n == 1 { 0.0 } else { 1.0 });
        let first: [f64; 2] = std::array::from_fn(|n| ((ends[n].floor() - spare[n]) / real(cells[n])).floor());
        let last: [f64; 2] = std::array::from_fn(|n| ((ends[n + 2].ceil() + spare[n]) / real(cells[n])).ceil());
        let size: [usize; 2] = std::array::from_fn(|n| index(last[n] - first[n]));
        let grid: [usize; 2] = std::array::from_fn(|n| size[n] * cells[n] + 2 * index(spare[n]));
        let mut sums = Sums {
            left: first[0].mul_add(real(cells[0]), -spare[0]),
            top: first[1].mul_add(real(cells[1]), -spare[1]),
            wide: grid[0] + 2,
            cells: vec![0.0; (grid[0] + 2) * grid[1]],
        };
        sums.fill(&pieces);
        let shares = sums.shares();
        let at = |x: usize, y: usize| shares[y * grid[0] + x];
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for y in 0..size[1] {
            for x in 0..size[0] {
                // A stripe's share, by the three cells around its middle.
                let around = |stripe: usize| match cells {
                    [1, 1] => at(x, y),
                    [3, 1] => (0..3).map(|n| at(3 * x + stripe + n, y)).sum::<f64>() / 3.0,
                    _ => (0..3).map(|n| at(x, 3 * y + stripe + n)).sum::<f64>() / 3.0,
                };
                let codes = [0, 1, 2].map(|stripe| code(around(stripe)));
                pixels.push(match stripes {
                    Stripes::Bgr | Stripes::VerticalBgr => codes[2] | codes[1] << 10 | codes[0] << 20,
                    _ => codes[0] | codes[1] << 10 | codes[2] << 20,
                });
            }
        }
        Mask {
            left: whole(first[0]),
            top: whole(first[1]),
            width: size[0],
            pixels,
        }
    }
}

impl Sums {
    /// Adds the edges that bound the whole of an outline, row by row: in bands in
    /// which every piece that lies on them goes from the upper to the lower side and
    /// none changes places with another, those alone that have the inside on one of
    /// their two sides, so that parts that lie over one another count once.
    fn fill(&mut self, pieces: &[Piece]) {
        let (mut heights, mut bands, mut across) = (Vec::new(), Vec::new(), Vec::new());
        for row in 0..self.cells.len() / self.wide {
            let (top, bottom) = (self.top + real(row), self.top + real(row + 1));
            // Between two heights at which a piece ends within the row each goes on.
            let ends = pieces.iter().flat_map(|piece| [piece.y.from, piece.y.to]);
            heights.clear();
            heights.extend(ends.chain([top, bottom]).filter(|y| (top..=bottom).contains(y)));
            heights.sort_by(f64::total_cmp);
            bands.extend(
                heights
                    .windows(2)
                    .map(|pair| [pair[0], pair[1]])
                    .filter(|[upper, lower]| upper < lower),
            );
            while let Some([upper, lower]) = bands.pop() {
                let middle = f64::midpoint(upper, lower);
                let through = pieces
                    .iter()
                    .filter(|piece| piece.y.from <= upper && piece.y.to >= lower);
                across.clear();
                across.extend(through.map(|piece| (piece.across(middle), piece)));
                across.sort_by(|a: &(f64, _), b| a.0.total_cmp(&b.0));
                let cut = across
                    .windows(2)
                    .find_map(|pair| crossing(pair[0].1, pair[1].1, [upper, middle, lower]));
                if let Some(place) = cut {
                    bands.extend([[upper, place], [place, lower]]);
                    continue;
                }
                let mut turns = 0;
                for (_, piece) in &across {
                    let before = turns;
                    turns += if piece.down { 1 } else { -1 };
                    if before == 0 {
                        self.add(row, piece, [upper, lower], 1.0);
                    } else if turns == 0 {
                        self.add(row, piece, [upper, lower], -1.0);
                    }
                }
            }
        }
    }

    /// The share of each cell: the running totals along the rows.
    fn shares(&self) -> Vec<f64> {
        let totals = |row: &[f64]| {
            let running = row.iter().scan(0.0, |total, sum| {
                *total += sum;
                Some(total.clamp(0.0, 1.0))
            });
            running.take(self.wide - 2).collect::<Vec<f64>>()
        };
        self.cells.chunks_exact(self.wide).flat_map(totals).collect()
    }
}

/// A share as its code of ten bits, the nearest.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "from 0 to 1023.5"
)]
fn code(share: f64) -> u32 {
    share.mul_add(1023.0, 0.5) as u32
}

/// A count as a number.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a mask's pixels lie far below 2⁵³"
)]
fn real(count: usize) -> f64 {
    count as f64
}

/// A number that is whole or not, as a count of what lies wholly below it.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 below 0"
)]
fn index(value: f64) -> usize {
    value as usize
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

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a frame shows, as a list of shapes from the lowest to the uppermost
//! (docs/DESIGN.md §8.2).
//!
//! A shape is one of a few kinds, each given by the few numbers of its own
//! formula: a box by its middle, its sides and the radius of its corners, a line's
//! turn by the middle and the radius of its arc. A renderer works out from them
//! what share of each pixel the shape covers, at whatever scale the scene was
//! built for, so that nothing is lost between what is meant and what is drawn.
//! Letters and icons alone come as masks (`outline`), as their outlines hold too
//! many curves to be looked through for every pixel of every frame.
//!
//! Every place is in pixels of the display, x to the right and y down. The list is
//! what a graphics processor reads, in binary32 and 80 bytes a shape.

use crate::colour::Colour;
use crate::outline::Mask;
use keptone_math::MinMax;
use std::sync::atomic::{AtomicU64, Ordering};

/// A rectangle of whole pixels, up to its right and its bottom but without them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    /// The first column.
    pub left: i32,
    /// The first row.
    pub top: i32,
    /// The column after the last.
    pub right: i32,
    /// The row after the last.
    pub bottom: i32,
}

impl Rect {
    /// By its first and its last ends.
    #[must_use]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Whether it holds no pixel.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// What it shares with another.
    #[must_use]
    pub fn within(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    /// The least rectangle that holds both.
    pub(crate) fn and(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// Every pixel that a rectangle of any sides touches.
    fn about([left, top, right, bottom]: [f64; 4]) -> Self {
        Self::new(
            whole(left.floor()),
            whole(top.floor()),
            whole(right.ceil()),
            whole(bottom.ceil()),
        )
    }

    /// What of it lies around another within it: above and below it, and at its two
    /// sides; all of it where the other holds no pixel.
    fn around(self, inner: Self) -> [Self; 4] {
        if inner.is_empty() {
            return [self, Self::default(), Self::default(), Self::default()];
        }
        [
            Self {
                bottom: inner.top,
                ..self
            },
            Self {
                top: inner.bottom,
                ..self
            },
            Self {
                top: inner.top,
                bottom: inner.bottom,
                right: inner.left,
                ..self
            },
            Self {
                top: inner.top,
                bottom: inner.bottom,
                left: inner.right,
                ..self
            },
        ]
    }

    /// Its sides as a shape's bounds.
    pub(crate) fn sides(self) -> [f32; 4] {
        [self.left, self.top, self.right, self.bottom].map(|side| single(f64::from(side)))
    }
}

/// What a shape is, and with it what its numbers mean.
///
/// A graphics processor draws the first kind, the second one and all the others
/// each by a program of its own, the shorter by far the more of a frame's pixels
/// it draws.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Whole pixels of one colour: its bounds.
    Solid,
    /// A mask, by a share for each of a pixel's channels. `place` is the pixel at
    /// which it begins, `form` the length of its rows, and `first` its first word in
    /// the store.
    Mask,
    /// A part of a box with round corners and a border along its inside. `place` is
    /// the box's middle and half its sides, `form` the radius and the border, `fill`
    /// its colour and `line` the border's.
    Box,
    /// What lies between two lines within a column of pixels. `form` is the place of
    /// the uppermost height and how far down the lowest one lies from it, and `place`,
    /// `line` and `first` the heights at the column's left side, at its eighths and
    /// at its right side, the upper line's in the lower half of a word and the lower
    /// line's in the upper one, as shares of that way in 65535ths.
    Column,
    /// A straight part of a line. `place` is a point on its axis, nothing, and half
    /// its width; `line` is its direction, twice, and `form` how far along it the
    /// part begins and ends.
    Line,
    /// A turn of a line. `place` is its arc's middle, its radius and half the
    /// line's width; `line` is the direction in which the turn begins and the one in
    /// which it ends, and `form` how far along each of them it does.
    Arc,
}

/// That a straight part is the first one of its line, which ends there squarely,
/// where another begins with the pixels whose middles it has.
pub(crate) const BEGINS: u32 = 1 << 8;

/// That it is the last one.
pub(crate) const ENDS: u32 = 1 << 9;

/// One entry of the list, as the shaders read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// The pixels beyond which nothing of it is drawn: left, top, right and bottom,
    /// whole numbers.
    pub(crate) bounds: [f32; 4],
    /// Words that are binary32 numbers but in a column.
    place: [u32; 4],
    pub(crate) form: [f32; 2],
    /// Its [`Kind`], and for a line's part [`BEGINS`] and [`ENDS`].
    pub(crate) kind: u32,
    pub(crate) first: u32,
    pub(crate) fill: Colour,
    line: [u32; 4],
}

// The shaders count on it.
const _: () = assert!(size_of::<Shape>() == 80);

impl Shape {
    /// What it is.
    pub(crate) fn kind(&self) -> Kind {
        use Kind::{Arc, Box, Column, Line, Mask, Solid};
        let every = [Solid, Mask, Box, Column, Line, Arc];
        every
            .into_iter()
            .find(|kind| code(*kind) == self.kind & 0xff)
            .unwrap_or(Solid)
    }

    /// Its place as numbers.
    pub(crate) fn place(&self) -> [f64; 4] {
        self.place.map(|word| f64::from(f32::from_bits(word)))
    }

    /// Its line as numbers.
    pub(crate) fn line(&self) -> [f64; 4] {
        self.line.map(|word| f64::from(f32::from_bits(word)))
    }

    /// The words of its place and of its line, whatever they mean.
    pub(crate) fn words(&self) -> impl Iterator<Item = u32> {
        self.place.into_iter().chain(self.line)
    }

    /// The heights of a column's upper line and of its lower one.
    pub(crate) fn heights(&self) -> [[f64; EIGHTHS + 1]; 2] {
        let [top, tall] = self.form.map(f64::from);
        let word = |n: usize| {
            if n < 4 {
                self.place[n]
            } else {
                self.line.get(n - 4).copied().unwrap_or(self.first)
            }
        };
        [0, 16].map(|shift| std::array::from_fn(|n| tall.mul_add(f64::from(word(n) >> shift & 0xffff) / 65535.0, top)))
    }

    /// Whether it is whole pixels of one colour, all that lie within its bounds.
    #[must_use]
    pub fn is_solid(&self) -> bool {
        self.kind() == Kind::Solid
    }

    /// The pixels beyond which nothing of it is drawn.
    #[must_use]
    pub fn bounds(&self) -> Rect {
        let [left, top, right, bottom] = self.bounds.map(|side| whole(f64::from(side)));
        Rect::new(left, top, right, bottom)
    }
}

/// Into how many parts of straight edges a column is cut.
const EIGHTHS: usize = 8;

/// What a kind of shape holds beside its bounds and its colour.
#[derive(Debug, Default)]
struct Numbers {
    place: [u32; 4],
    form: [f32; 2],
    first: u32,
    line: [u32; 4],
}

impl Numbers {
    fn new(place: [f64; 4], form: [f64; 2], line: [f64; 4]) -> Self {
        // No renderer can be asked for a shape without an end.
        let single = |number: f64| {
            let number = single(number);
            debug_assert!(number.is_finite(), "{place:?}, {form:?}, {line:?}");
            number
        };
        let words = |numbers: [f64; 4]| numbers.map(|number| single(number).to_bits());
        Self {
            place: words(place),
            form: form.map(single),
            first: 0,
            line: words(line),
        }
    }
}

/// Where a mask lies in the store, and about its origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    first: u32,
}

/// The words of every mask that the shapes of a process draw, one mask after
/// another, as a graphics processor reads them.
#[derive(Debug)]
pub struct Masks {
    words: Vec<u32>,
    name: u64,
}

impl Default for Masks {
    /// With none.
    fn default() -> Self {
        static NAMES: AtomicU64 = AtomicU64::new(0);
        Self {
            words: Vec::new(),
            name: NAMES.fetch_add(1, Ordering::Relaxed),
        }
    }
}

impl Masks {
    /// What tells this store from every other one of the process: as long as two stores
    /// have one name, the words of the one that has more begin with the other's.
    pub(crate) const fn name(&self) -> u64 {
        self.name
    }

    /// Keeps a mask.
    ///
    /// # Panics
    ///
    /// Where the store would hold more than 2³² words, or a mask more than 2³¹ of
    /// them in a row or a column, which no display has.
    pub fn keep(&mut self, mask: &Mask) -> Placed {
        let count = |n: usize| i32::try_from(n).expect("a mask lies within a display");
        let placed = Placed {
            left: mask.left,
            top: mask.top,
            width: count(mask.width),
            height: count(mask.pixels.len().checked_div(mask.width).unwrap_or(0)),
            first: u32::try_from(self.words.len()).expect("the masks take less than 16 GiB"),
        };
        self.words.extend_from_slice(&mask.pixels);
        placed
    }

    /// The words of all of them.
    #[must_use]
    pub fn words(&self) -> &[u32] {
        &self.words
    }
}

/// The shapes of a frame, each above those before it.
#[derive(Debug, Default)]
pub struct Scene {
    shapes: Vec<Shape>,
    clip: Rect,
}

impl Scene {
    /// A scene of which nothing lies beyond a rectangle.
    #[must_use]
    pub const fn new(clip: Rect) -> Self {
        Self {
            shapes: Vec::new(),
            clip,
        }
    }

    /// The shapes from the lowest to the uppermost.
    #[must_use]
    pub const fn shapes(&self) -> &[Shape] {
        self.shapes.as_slice()
    }

    /// The same with nothing in it, by the memory that this one had.
    #[must_use]
    pub fn emptied(mut self, clip: Rect) -> Self {
        self.shapes.clear();
        Self { clip, ..self }
    }

    /// Beyond what nothing lies that is added now.
    #[must_use]
    pub const fn clip(&self) -> Rect {
        self.clip
    }

    /// Adds shapes as another scene of the same letters has them.
    pub fn join(&mut self, shapes: &[Shape]) {
        self.shapes.extend_from_slice(shapes);
    }

    /// Adds what `draw` adds, of which nothing lies beyond another rectangle too.
    pub fn within(&mut self, clip: Rect, draw: impl FnOnce(&mut Self)) {
        let before = self.clip;
        self.clip = before.within(clip);
        draw(self);
        self.clip = before;
    }

    /// Adds a shape where it lies within the clip.
    fn add(&mut self, bounds: Rect, kind: u32, fill: Colour, numbers: &Numbers) {
        let bounds = bounds.within(self.clip);
        if !bounds.is_empty() {
            let &Numbers {
                place,
                form,
                first,
                line,
            } = numbers;
            self.shapes.push(Shape {
                bounds: bounds.sides(),
                place,
                form,
                kind,
                first,
                fill,
                line,
            });
        }
    }

    /// Whole pixels of one colour.
    pub fn solid(&mut self, rect: Rect, colour: Colour) {
        self.add(rect, code(Kind::Solid), colour, &Numbers::default());
    }

    /// A rectangle whose sides may lie within pixels, as a meter's end does that
    /// moves: left, top, right and bottom.
    pub fn bar(&mut self, sides: [f64; 4], colour: Colour) {
        let [left, top, right, bottom] = sides;
        let half = [0.5 * (right - left), 0.5 * (bottom - top)];
        if half[0] > 0.0 && half[1] > 0.0 {
            let outer = Rect::about(sides);
            let inner = Rect::new(
                whole(left.ceil()),
                whole(top.ceil()),
                whole(right.floor()),
                whole(bottom.floor()),
            );
            self.solid(inner, colour);
            let numbers = Numbers::new([left + half[0], top + half[1], half[0], half[1]], [0.0; 2], [0.0; 4]);
            for rim in outer.around(inner) {
                self.add(rim, code(Kind::Box), colour, &numbers);
            }
        }
    }

    /// A box whose corners have a radius, with a border of whole pixels and of its own
    /// colour along its inside; half its lesser side for a radius makes a disc of a
    /// square.
    pub fn rounded(&mut self, rect: Rect, radius: f64, border: i32, fill: Colour, line: Colour) {
        let Rect {
            left,
            top,
            right,
            bottom,
        } = rect;
        let [wide, high] = [right - left, bottom - top];
        let half = [wide, high].map(|side| 0.5 * f64::from(side));
        let radius = radius.at_most(half[0]).at_most(half[1]);
        // The corners, which meet in the middle of a side that has no straight part.
        let size = if radius > 0.0 {
            whole(radius.ceil()).max(border)
        } else {
            0
        };
        let [across, down] = [(left, right), (top, bottom)].map(|(first, last)| {
            let middle = first + (last - first) / 2;
            [first, middle.min(first + size), middle.max(last - size), last]
        });
        let place = [f64::from(left) + half[0], f64::from(top) + half[1], half[0], half[1]];
        let numbers = Numbers::new(place, [radius, f64::from(border)], line.0.map(f64::from));
        for (x, y) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
            let corner = Rect::new(across[x], down[y], across[x + 1], down[y + 1]);
            self.add(corner, code(Kind::Box), fill, &numbers);
        }
        // What lies between them, from the top to the bottom and at the two sides: the border's where that leaves nothing.
        let inner = Rect::new(left + border, top + border, right - border, bottom - border);
        let parts = [
            Rect::new(across[1], top, across[2], bottom),
            Rect::new(left, down[1], across[1], down[2]),
            Rect::new(across[2], down[1], right, down[2]),
        ];
        for part in parts {
            self.solid(part.within(inner), fill);
            for rim in rect.around(inner) {
                self.solid(part.within(rim), line);
            }
        }
    }

    /// What lies between two lines, by their heights at every eighth of a column of
    /// pixels from the left side of the first one to the right side of the last:
    /// straight between each two of them, and nothing where the upper line lies below
    /// the lower one.
    pub fn between(&mut self, left: i32, upper: &[f64], lower: &[f64], colour: Colour) {
        let columns = |line| <[f64]>::windows(line, EIGHTHS + 1).step_by(EIGHTHS);
        self.shapes.reserve(upper.len().min(lower.len()) / EIGHTHS);
        for (x, (upper, lower)) in (left..).zip(columns(upper).zip(columns(lower))) {
            let ([top, inner], [outer, bottom]) = (ends(upper), ends(lower));
            let (top, bottom) = (lesser(top, outer), greater(inner, bottom));
            let form = [top, bottom - top].map(single);
            let [top, tall] = form.map(f64::from);
            if tall > 0.0 {
                let (upper, lower) = (codes(upper, top, tall), codes(lower, top, tall));
                let word = |n: usize| upper[n] | lower[n] << 16;
                let numbers = Numbers {
                    place: [word(0), word(1), word(2), word(3)],
                    form,
                    first: word(8),
                    line: [word(4), word(5), word(6), word(7)],
                };
                let bounds = Rect::new(x, whole(top.floor()), x + 1, whole(bottom.ceil()));
                self.add(bounds, code(Kind::Column), colour, &numbers);
            }
        }
    }

    /// The line of a function through points from left to right, straight between
    /// them: what a round pen of a width covers that is drawn along it.
    pub fn plot(&mut self, points: &[[f64; 2]], width: f64, colour: Colour) {
        let Some((first, last)) = points.first().zip(points.last()) else {
            return;
        };
        let half = 0.5 * width;
        let left = (first[0] - half).floor().at_least(f64::from(self.clip.left));
        let right = (last[0] + half).ceil().at_most(f64::from(self.clip.right));
        let count = index(real(EIGHTHS) * (right - left)) + 1;
        let places: Vec<f64> = (0..count).map(|n| real(n).mul_add(1.0 / real(EIGHTHS), left)).collect();
        let (upper, lower) = pen(points, &places, half);
        self.between(whole(left), &upper, &lower, colour);
    }

    /// A line of a width along straight ways between points, which ends squarely at
    /// the first and the last of them. At a point between, an arc of the radius takes
    /// the turn, at the least of one that leaves a pixel and a half of it within the
    /// line, and at the most of what the ways leave room for. The shares are exact
    /// along the ways, within 0.03 of it at an end that is not level or upright, and
    /// where an arc begins within 0.05 at the least radius and less the larger it is.
    pub fn route(&mut self, points: &[[f64; 2]], radius: f64, width: f64, colour: Colour) {
        let half = 0.5 * width;
        let ways: Vec<Way> = points
            .windows(2)
            .filter_map(|pair| Way::between(pair[0], pair[1]))
            .collect();
        let Some((first, last)) = ways.first().zip(ways.last()) else {
            return;
        };
        // How far from a turn an arc may reach along a way that has another turn at its other end, or none.
        let room = |n: usize| ways[n].length * if n == 0 || n + 1 == ways.len() { 1.0 } else { 0.5 };
        let mut from = first.at(0.0);
        for (n, way) in ways.iter().enumerate() {
            let begins = if n == 0 { BEGINS } else { 0 };
            let Some(next) = ways.get(n + 1) else {
                self.straight(way, [from, last.at(last.length)], half, begins | ENDS, colour);
                return;
            };
            let across = way.along[0].mul_add(next.along[1], -(way.along[1] * next.along[0]));
            // The tangent of half the turn, by which an arc of radius 1 begins before the point.
            let tangent = across.abs() / (1.0 + dot(way.along, next.along)).at_least(f64::MIN_POSITIVE);
            let reach = (radius.at_least(half + 1.5) * tangent)
                .at_most(room(n))
                .at_most(room(n + 1));
            let (begin, end) = (way.at(way.length - reach), next.at(reach));
            self.straight(way, [from, begin], half, begins, colour);
            if tangent > 0.0 {
                let bent = reach / tangent;
                let inner = [-way.along[1], way.along[0]].map(|n| n * bent.copysign(across));
                let middle = [begin[0] + inner[0], begin[1] + inner[1]];
                let numbers = Numbers::new(
                    [middle[0], middle[1], bent, half],
                    [dot(begin, way.along), dot(end, next.along)],
                    [way.along[0], way.along[1], next.along[0], next.along[1]],
                );
                self.add(about(&[begin, next.from, end], half), code(Kind::Arc), colour, &numbers);
            }
            from = end;
        }
    }

    /// A straight part of a line between two places on a way.
    fn straight(&mut self, way: &Way, [from, to]: [[f64; 2]; 2], half: f64, ends: u32, colour: Colour) {
        let numbers = Numbers::new(
            [way.from[0], way.from[1], 0.0, half],
            [dot(from, way.along), dot(to, way.along)],
            [way.along[0], way.along[1], way.along[0], way.along[1]],
        );
        self.add(about(&[from, to], half), code(Kind::Line) | ends, colour, &numbers);
    }

    /// A mask with its origin at a pixel's upper left corner.
    pub fn mask(&mut self, mask: Placed, at: [i32; 2], colour: Colour) {
        let (left, top) = (at[0].saturating_add(mask.left), at[1].saturating_add(mask.top));
        let bounds = Rect::new(
            left,
            top,
            left.saturating_add(mask.width),
            top.saturating_add(mask.height),
        );
        let place = [f64::from(left), f64::from(top), 0.0, 0.0];
        let numbers = Numbers {
            first: mask.first,
            ..Numbers::new(place, [f64::from(mask.width), 0.0], [0.0; 4])
        };
        self.add(bounds, code(Kind::Mask), colour, &numbers);
    }
}

/// A straight way from a point, of a direction of length 1.
#[derive(Debug)]
struct Way {
    from: [f64; 2],
    along: [f64; 2],
    length: f64,
}

impl Way {
    /// From a point to another, if they lie apart.
    fn between(from: [f64; 2], to: [f64; 2]) -> Option<Self> {
        let [x, y] = [to[0] - from[0], to[1] - from[1]];
        let length = x.mul_add(x, y * y).sqrt();
        (length > 0.0).then_some(Self {
            from,
            along: [x / length, y / length],
            length,
        })
    }

    fn at(&self, length: f64) -> [f64; 2] {
        std::array::from_fn(|n| self.along[n].mul_add(length, self.from[n]))
    }
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0].mul_add(b[0], a[1] * b[1])
}

/// The pixels that a line through points may touch, or whose middles lie no
/// further from it than a pixel's corner from its middle.
fn about(points: &[[f64; 2]], half: f64) -> Rect {
    let far = half + std::f64::consts::FRAC_1_SQRT_2;
    let ends = |n: usize| {
        let along = points.iter().map(|point| point[n]);
        let (least, most) = along.fold((f64::MAX, f64::MIN), |(a, b), x| (a.at_most(x), b.at_least(x)));
        (least - far, most + far)
    };
    let ((left, right), (top, bottom)) = (ends(0), ends(1));
    Rect::about([left, top, right, bottom])
}

/// How far up and down a round pen covers at each of some places, one eighth after another, that is
/// drawn along a line of points from left to right, and nothing, at the nearer end's height, where it
/// does not reach.
///
/// Its upper edge is a chain of pieces, each of which begins where the one before it ends: the arc of
/// the disc about a point, from where the disc leaves the way before to where the one after takes it
/// up, and the straight line along which it touches that way. The disc that reaches highest at a place
/// is about a point of the line from which it gets no higher on either side, which is what the piece
/// that has that place says; where the line bends the other way there are two of these, of which the
/// higher one counts. The lower edge is the same upside down.
fn pen(points: &[[f64; 2]], places: &[f64], half: f64) -> (Vec<f64>, Vec<f64>) {
    let (mut upper, mut lower) = (vec![f64::MAX; places.len()], vec![f64::MIN; places.len()]);
    let first = places.first().copied().unwrap_or(0.0);
    // The places from one on to another, both among them.
    let range = |from: f64, to: f64| {
        let end = index((real(EIGHTHS) * (to - first)).floor() + 1.0).min(places.len());
        index((real(EIGHTHS) * (from - first)).ceil()).min(end)..end
    };
    // How far to the right of a point the disc about it leaves the way before, on the upper edge and on the lower one.
    let mut left = [-half; 2];
    for (n, &[x, y]) in points.iter().enumerate() {
        let way = points.get(n + 1).map(|next| [next[0], next[0] - x, next[1] - y]);
        let taken = match way {
            Some([_, 0.0, 0.0]) => continue,
            Some([_, run, rise]) => {
                let shift = half * rise / run.mul_add(run, rise * rise).sqrt();
                [shift, -shift]
            }
            None => [half; 2],
        };
        let reach = |place: f64| {
            let away = place - x;
            greater(half.mul_add(half, -(away * away)), 0.0).sqrt()
        };
        if left[0] < taken[0] {
            let near = range(x + left[0], x + taken[0]);
            for (place, upper) in places[near.clone()].iter().zip(&mut upper[near]) {
                *upper = lesser(*upper, y - reach(*place));
            }
        }
        if left[1] < taken[1] {
            let near = range(x + left[1], x + taken[1]);
            for (place, lower) in places[near.clone()].iter().zip(&mut lower[near]) {
                *lower = greater(*lower, y + reach(*place));
            }
        }
        if let Some([next, run, rise]) = way
            && run > 0.0
        {
            let slope = rise / run;
            let reach = half * slope.mul_add(slope, 1.0).sqrt();
            let near = range(x + taken[0], next + taken[0]);
            for (place, upper) in places[near.clone()].iter().zip(&mut upper[near]) {
                *upper = lesser(*upper, slope.mul_add(place - x, y - reach));
            }
            let near = range(x + taken[1], next + taken[1]);
            for (place, lower) in places[near.clone()].iter().zip(&mut lower[near]) {
                *lower = greater(*lower, slope.mul_add(place - x, y + reach));
            }
        }
        left = taken;
    }
    let ends = points.first().zip(points.last());
    for (place, (upper, lower)) in places.iter().zip(upper.iter_mut().zip(&mut lower)) {
        if let Some((begin, end)) = ends.filter(|_| *upper > *lower) {
            let height = if *place < begin[0] { begin[1] } else { end[1] };
            (*upper, *lower) = (height, height);
        }
    }
    (upper, lower)
}

/// The least and the greatest height of a column's line.
fn ends(line: &[f64]) -> [f64; 2] {
    let (fours, rest) = line.as_chunks::<4>();
    let (mut least, mut most) = ([f64::MAX; 4], [f64::MIN; 4]);
    for four in fours {
        for n in 0..4 {
            (least[n], most[n]) = (lesser(least[n], four[n]), greater(most[n], four[n]));
        }
    }
    let least = least.iter().chain(rest).fold(f64::MAX, |least, y| lesser(least, *y));
    [
        least,
        most.iter().chain(rest).fold(f64::MIN, |most, y| greater(most, *y)),
    ]
}

/// The heights of a column's line as shares of what the column takes, in codes of sixteen bits, the nearest ones.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a whole number up to 65535 lies in the lowest bits of what adds up to 2⁵² and it"
)]
fn codes(line: &[f64], top: f64, tall: f64) -> [u32; EIGHTHS + 1] {
    let each = 65535.0 / tall;
    let mut codes = [0; EIGHTHS + 1];
    for (code, y) in codes.iter_mut().zip(line) {
        let share = greater(lesser((y - top) * each, 65535.0), 0.0);
        *code = (share + 4_503_599_627_370_496.0).to_bits() as u32;
    }
    codes
}

/// The lesser of two numbers, by one comparison, which a processor makes for several at once.
fn lesser(one: f64, other: f64) -> f64 {
    if other < one { other } else { one }
}

/// The greater of them.
fn greater(one: f64, other: f64) -> f64 {
    if other > one { other } else { one }
}

/// A kind's number.
#[expect(clippy::as_conversions, reason = "the number that the enumeration gives it")]
const fn code(kind: Kind) -> u32 {
    kind as u32
}

/// A place as the shaders have it, the nearest that binary32 holds.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a graphics processor works in binary32"
)]
fn single(value: f64) -> f32 {
    value as f32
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

/// A count as a number.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a display's columns lie far below 2⁵³"
)]
fn real(count: usize) -> f64 {
    count as f64
}

/// A whole number as a count.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 below 0"
)]
fn index(value: f64) -> usize {
    value as usize
}

#[cfg(test)]
mod tests {
    use super::{codes, ends, greater, lesser, pen};

    /// The outputs of a `SplitMix64` generator as numbers from 0 to 1.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            f64::from(u32::try_from((z ^ (z >> 31)) >> 32).unwrap()) / f64::from(u32::MAX)
        }
    }

    /// How far up and down the discs about every point of a line reach at a place, none where none does: about its points,
    /// and where one touches a straight way between two.
    fn discs(points: &[[f64; 2]], place: f64, half: f64) -> Option<[f64; 2]> {
        let (mut upper, mut lower) = (f64::MAX, f64::MIN);
        for (n, &[x, y]) in points.iter().enumerate() {
            let inside = half.mul_add(half, -((place - x) * (place - x)));
            if inside >= 0.0 {
                (upper, lower) = (lesser(upper, y - inside.sqrt()), greater(lower, y + inside.sqrt()));
            }
            if let Some(next) = points.get(n + 1).filter(|next| next[0] > x) {
                let (run, rise) = (next[0] - x, next[1] - y);
                let long = run.hypot(rise);
                let shift = half * rise / long;
                for side in [-1.0f64, 1.0] {
                    // The middle of the disc that touches the way there.
                    let middle = side.mul_add(shift, place);
                    if (x..=next[0]).contains(&middle) {
                        let height = (rise / run).mul_add(middle - x, y) + side * half * run / long;
                        (upper, lower) = (lesser(upper, height), greater(lower, height));
                    }
                }
            }
        }
        (upper <= lower).then_some([upper, lower])
    }

    #[test]
    fn a_pen_reaches_as_far_as_its_furthest_disc() {
        let (mut random, mut worst) = (Random(0x7065_6e73), 0.0);
        for n in 0..600 {
            let half = 1.5f64.mul_add(random.next(), 0.5);
            // Points that lie close to one another or far apart, over one another and in one place, which rise a little or
            // steeply, or turn slowly.
            let (apart, steep): (f64, f64) = ([0.05, 0.5, 4.0][n % 3], [0.02, 1.0, 9.0][n / 3 % 3]);
            let (mut points, mut at, mut slope) = (Vec::new(), [0.3, 0.0], 0.0);
            while at[0] < 12.0 {
                points.push(at);
                slope = if n % 2 == 0 {
                    0.9f64.mul_add(slope, random.next() - 0.5)
                } else {
                    random.next() - 0.5
                };
                match (12.0 * random.next()).floor() {
                    0.0 => {}
                    1.0 => at[1] += steep * (random.next() - 0.5),
                    _ => at = [apart.mul_add(random.next(), at[0]), steep.mul_add(slope, at[1])],
                }
            }
            let places: Vec<f64> = (0..=8 * 20).map(|n| 0.125f64.mul_add(f64::from(n), -4.0)).collect();
            let (upper, lower) = pen(&points, &places, half);
            for (place, both) in places.iter().zip(upper.into_iter().zip(lower)) {
                match discs(&points, *place, half) {
                    Some(expected) => {
                        for (one, other) in <[f64; 2]>::from(both).into_iter().zip(expected) {
                            worst = greater(worst, (one - other).abs());
                        }
                    }
                    None => assert!(both.1 - both.0 <= 0.0, "{both:?} at {place}"),
                }
            }
        }
        println!("the furthest from the furthest disc: {worst:.1e}");
        assert!(worst < 1e-7, "{worst}");
    }

    #[test]
    fn a_column_s_heights_are_held_to_half_a_code() {
        let mut random = Random(0x636f_6465);
        for _ in 0..1_000 {
            let line: [f64; 9] = std::array::from_fn(|_| 40.0 * random.next() - 20.0);
            let sorted = {
                let mut sorted = line;
                sorted.sort_by(f64::total_cmp);
                sorted
            };
            let [least, most] = ends(&line);
            assert_eq!(
                [least.to_bits(), most.to_bits()],
                [sorted[0].to_bits(), sorted[8].to_bits()]
            );
            // What lies beyond the ends, as by their rounding to binary32, is held to them.
            for beyond in [1e-6, 0.1] {
                let (top, tall) = (least + beyond, most - least - 2.0 * beyond);
                for (code, y) in codes(&line, top, tall).into_iter().zip(line) {
                    let held = y.clamp(top, top + tall);
                    let away = (f64::from(code) / 65535.0).mul_add(tall, top) - held;
                    assert!(away.abs() <= 0.5 / 65535.0 * tall + 1e-9, "{code} for {y}: {away}");
                }
            }
        }
    }
}

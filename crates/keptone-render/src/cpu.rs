// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The drawing by the processor: what the graphics processors' drawings are held
//! against, and what draws where there is none (docs/DESIGN.md §8.2).
//!
//! It goes through a frame tile by tile. A tile's pixels are light in binary32, to
//! which the shapes that lie on it are added in their order, and are coded once
//! after the last of them, so that what the display's codes round is rounded once,
//! where a graphics processor rounds to them after every shape.

use crate::colour::{Colour, coded};
use crate::cover::{corner, mean, side, strip};
use crate::scene::{BEGINS, ENDS, Kind, Rect, Shape};
use keptone_math::MinMax;

/// What a shape gives a pixel: red, green and blue light, and how much of each it
/// hides of what lies below, which differ from one another in a mask with stripes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Given {
    /// The light that it adds.
    pub light: [f64; 3],
    /// The share that it takes away of the light below.
    pub hidden: [f64; 3],
}

/// What a shape gives a pixel within its bounds: the formula of each kind, as every
/// renderer takes it.
#[must_use]
pub fn given(shape: &Shape, masks: &[u32], x: i32, y: i32) -> Given {
    let [left, top] = [x, y].map(f64::from);
    let middle = [left + 0.5, top + 0.5];
    let place = shape.place();
    let form = shape.form.map(f64::from);
    let line = shape.line();
    let all = |shares: [f64; 3]| {
        let [red, green, blue, opacity] = shape.fill.0.map(f64::from);
        let light = [red * shares[0], green * shares[1], blue * shares[2]];
        Given {
            light,
            hidden: shares.map(|share| opacity * share),
        }
    };
    match shape.kind() {
        Kind::Solid => all([1.0; 3]),
        Kind::Mask => {
            let word = masks.get(stored(shape, x, y)).copied().unwrap_or(0);
            all([0, 10, 20].map(|shift| f64::from(word >> shift & 1023) / 1023.0))
        }
        Kind::Box => {
            let within = |inset: f64| {
                let radius = (form[0] - inset).at_least(0.0);
                let half = [place[2] - inset, place[3] - inset];
                let beyond = [0, 1].map(|n: usize| (middle[n] - place[n]).abs() - half[n] + radius);
                corner(beyond, radius, half.map(|half| 2.0 * (half - radius)))
            };
            let outer = within(0.0);
            let inner = if form[1] > 0.0 { within(form[1]) } else { outer };
            let Given { light, hidden } = all([inner; 3]);
            Given {
                light: std::array::from_fn(|n| line[n].mul_add(outer - inner, light[n])),
                hidden: hidden.map(|share| line[3].mul_add(outer - inner, share)),
            }
        }
        Kind::Column => {
            let [upper, lower] = shape.heights().map(|line| line.map(|y| y - top));
            let part = |n: usize| (mean(lower[n], lower[n + 1]) - mean(upper[n], upper[n + 1])).at_least(0.0);
            all([0.125 * (0..8).map(part).sum::<f64>(); 3])
        }
        Kind::Line | Kind::Arc => {
            let along = |n: usize| line[2 * n].mul_add(middle[0], line[2 * n + 1] * middle[1]) - form[n];
            let begun = part(along(0), shape.kind & BEGINS != 0, [line[0], line[1]]);
            let ended = part(along(1), shape.kind & ENDS != 0, [line[2], line[3]]);
            let ends = begun * (1.0 - ended);
            if ends <= 0.0 {
                return Given::default();
            }
            let (from, half) = ([middle[0] - place[0], middle[1] - place[1]], place[3]);
            let whole = if shape.kind() == Kind::Line {
                let normal = [-line[1], line[0]];
                strip(normal[0].mul_add(from[0], normal[1] * from[1]), half, normal)
            } else {
                let disc = |radius: f64| {
                    if radius > 0.0 {
                        corner(from.map(f64::abs), radius, [0.0; 2])
                    } else {
                        0.0
                    }
                };
                disc(place[2] + half) - disc(place[2] - half)
            };
            all([whole * ends; 3])
        }
    }
}

/// How much of a pixel lies beyond the place at which a part of a line begins: all
/// or nothing by its middle where another part ends there, so that each pixel is
/// one part's alone, and the share of it where the line itself does.
fn part(beyond: f64, end: bool, along: [f64; 2]) -> f64 {
    if end {
        side(beyond, along)
    } else if beyond >= 0.0 {
        1.0
    } else {
        0.0
    }
}

/// Where a mask's word for a pixel lies in the store.
fn stored(shape: &Shape, x: i32, y: i32) -> usize {
    let [left, top, ..] = shape.place();
    let (column, row) = (f64::from(x) - left, f64::from(y) - top);
    count(row.mul_add(f64::from(shape.form[0]), column)).saturating_add(index(shape.first))
}

/// The columns of a part of a tile in each row of which a shape covers every pixel
/// alike: all of them of whole pixels, those between a box's corners, and none of
/// another shape's.
fn alike(shape: &Shape, part: Rect) -> [i32; 2] {
    match shape.kind() {
        Kind::Solid => [part.left, part.right],
        Kind::Box => {
            let [middle, _, half, _] = shape.place();
            let edge = f64::from(shape.form[0]).at_least(f64::from(shape.form[1]));
            let from = whole((middle - half + edge).ceil()).clamp(part.left, part.right);
            [from, whole((middle + half - edge).floor()).clamp(from, part.right)]
        }
        _ => [part.right; 2],
    }
}

/// How many columns and rows a tile has: its light takes the half of a first
/// cache.
const TILE: [usize; 2] = [128, 16];

/// The pixels of a window, and room to draw them.
#[derive(Debug)]
pub struct Canvas {
    width: usize,
    pixels: Vec<u32>,
    light: [Vec<f32>; 3],
}

impl Canvas {
    /// So many pixels wide and high, black.
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        let light = [(); 3].map(|()| vec![0.0; TILE[0] * TILE[1]]);
        Self {
            width,
            pixels: vec![0xff00_0000; width * height],
            light,
        }
    }

    /// Its rows one after another, a pixel as 0xffRRGGBB by sRGB's codes.
    #[must_use]
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// Draws a rectangle anew by all that lies on it, from black on.
    pub fn draw(&mut self, shapes: &[Shape], masks: &[u32], rect: Rect) {
        let rows = self.pixels.len().checked_div(self.width).unwrap_or(0);
        let rect = rect.within(Rect::new(0, 0, signed(self.width), signed(rows)));
        for top in (rect.top..rect.bottom).step_by(TILE[1]) {
            let band = Rect {
                top,
                bottom: rect.bottom.min(top + signed(TILE[1])),
                ..rect
            };
            let on: Vec<&Shape> = shapes
                .iter()
                .filter(|shape| !shape.bounds().within(band).is_empty())
                .collect();
            for left in (rect.left..rect.right).step_by(TILE[0]) {
                let tile = Rect {
                    left,
                    right: rect.right.min(left + signed(TILE[0])),
                    ..band
                };
                self.light.iter_mut().for_each(|channel| channel.fill(0.0));
                for shape in &on {
                    let part = shape.bounds().within(tile);
                    if !part.is_empty() {
                        self.shape(shape, masks, part, [left, top]);
                    }
                }
                self.show(tile);
            }
        }
    }

    /// Adds what of a shape lies on a part of a tile: the runs of pixels at once that
    /// it covers alike, and each of the others by its formula.
    fn shape(&mut self, shape: &Shape, masks: &[u32], part: Rect, tile: [i32; 2]) {
        let at = |x: i32, y: i32| unsigned(y - tile[1]) * TILE[0] + unsigned(x - tile[0]);
        let long = unsigned(part.right - part.left);
        match shape.kind() {
            Kind::Mask => {
                for y in part.top..part.bottom {
                    let from = stored(shape, part.left, y);
                    self.mask(
                        at(part.left, y),
                        masks.get(from..from + long).unwrap_or(&[]),
                        shape.fill,
                    );
                }
            }
            Kind::Column => {
                // Between the lowest place of the upper line and the highest of the lower one it covers all.
                let [upper, lower] = shape.heights();
                let upper = upper.into_iter().fold(f64::MIN, f64::at_least);
                let lower = lower.into_iter().fold(f64::MAX, f64::at_most);
                let from = whole(upper.ceil()).clamp(part.top, part.bottom);
                let to = whole(lower.floor()).clamp(from, part.bottom);
                for y in (part.top..from).chain(to..part.bottom) {
                    self.blend(at(part.left, y), long, given(shape, masks, part.left, y));
                }
                if from < to {
                    let all = given(shape, masks, part.left, from);
                    (from..to).for_each(|y| self.blend(at(part.left, y), long, all));
                }
            }
            Kind::Solid | Kind::Box | Kind::Line | Kind::Arc => {
                let [from, to] = alike(shape, part);
                for y in part.top..part.bottom {
                    for x in (part.left..from).chain(to..part.right) {
                        self.blend(at(x, y), 1, given(shape, masks, x, y));
                    }
                    if from < to {
                        self.blend(at(from, y), unsigned(to - from), given(shape, masks, from, y));
                    }
                }
            }
        }
    }

    /// Gives a run of pixels the light of what covers them alike, and leaves what of
    /// the light below is seen.
    fn blend(&mut self, from: usize, long: usize, given: Given) {
        for (n, channel) in self.light.iter_mut().enumerate() {
            let (light, seen) = (single(given.light[n]), single(1.0 - given.hidden[n]));
            for pixel in &mut channel[from..from + long] {
                *pixel = pixel.mul_add(seen, light);
            }
        }
    }

    /// The same for a run of a mask's words, each channel by its own share.
    fn mask(&mut self, from: usize, words: &[u32], colour: Colour) {
        let Colour([.., opacity]) = colour;
        for (n, channel) in self.light.iter_mut().enumerate() {
            let shift = [0, 10, 20][n];
            for (pixel, word) in channel[from..].iter_mut().zip(words) {
                let share = small(word >> shift & 1023) * (1.0 / 1023.0);
                *pixel = pixel.mul_add(1.0 - opacity * share, colour.0[n] * share);
            }
        }
    }

    /// Codes a tile's light.
    fn show(&mut self, tile: Rect) {
        let long = unsigned(tile.right - tile.left);
        for y in tile.top..tile.bottom {
            let from = unsigned(y - tile.top) * TILE[0];
            let to = unsigned(y) * self.width + unsigned(tile.left);
            let light = [0, 1, 2].map(|n| &self.light[n][from..from + long]);
            coded(light, &mut self.pixels[to..to + long]);
        }
    }
}

/// A share or a light in binary32.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a pixel's light is held in binary32"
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

/// One of a mask's codes.
#[expect(clippy::as_conversions, clippy::cast_precision_loss, reason = "a code has ten bits")]
const fn small(value: u32) -> f32 {
    value as f32
}

/// A place in the masks' store.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 below 0"
)]
fn count(value: f64) -> usize {
    value as usize
}

/// A place in the masks' store as the shape holds it.
#[expect(clippy::as_conversions, reason = "a usize has 64 bits on every target")]
const fn index(value: u32) -> usize {
    value as usize
}

/// A number of pixels within a window.
fn unsigned(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

/// A window's side, whose pixels lie in memory.
fn signed(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

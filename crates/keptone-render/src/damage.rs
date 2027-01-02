// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Which parts of a window a new frame changes (docs/DESIGN.md §8.3).
//!
//! A window is cut into square tiles, and of each a mark is kept of the shapes that
//! lie on it and of their order. What a tile shows follows from these alone, so that
//! one whose mark is the same shows the same. Each of a window's images has the marks
//! of the frame that was last drawn on it, and is drawn anew where they differ from
//! the next one's: nobody has to say what has changed.

use crate::scene::{Kind, Masks, Rect, Shape};

/// A tile's sides in pixels.
const TILE: i32 = 64;

/// More parts than so many are drawn as the one rectangle around them, as each of
/// them asks for a look at every shape.
const MOST: usize = 64;

/// What an image of a window shows, by a mark for each of its tiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    size: [i32; 2],
    tiles: Vec<u64>,
}

impl Marks {
    /// The marks of a frame in a window of so many pixels, whose masks lie in a store.
    #[must_use]
    pub fn new(shapes: &[Shape], masks: &Masks, size: [i32; 2]) -> Self {
        let [across, down] = size.map(|side| usize::try_from((side + TILE - 1) / TILE).unwrap_or(0));
        let mut tiles = vec![0; across * down];
        let window = Rect::new(0, 0, size[0], size[1]);
        for shape in shapes {
            let bounds = shape.bounds().within(window);
            if bounds.is_empty() {
                continue;
            }
            let own = shape.mark(masks);
            // The tiles that it lies on.
            let (rows, columns) = (
                bounds.top / TILE..=(bounds.bottom - 1) / TILE,
                bounds.left / TILE..=(bounds.right - 1) / TILE,
            );
            let skipped = [*rows.start(), *columns.start()].map(|first| usize::try_from(first).unwrap_or(0));
            for (row, tiles) in rows.zip(tiles.chunks_exact_mut(across).skip(skipped[0])) {
                for (column, tile) in columns.clone().zip(tiles.iter_mut().skip(skipped[1])) {
                    // What of the shape lies on the tile is all that it shows there.
                    let cut = bounds.within(tile_at(column, row));
                    let sides = [cut.left, cut.top, cut.right, cut.bottom].map(i32::cast_unsigned);
                    *tile = [own, pair(sides[0], sides[1]), pair(sides[2], sides[3])]
                        .into_iter()
                        .fold(*tile, mixed);
                }
            }
        }
        Self { size, tiles }
    }

    /// The parts of the window that show something else than before, of which no two
    /// share a pixel; all of it where it has another size.
    #[must_use]
    pub fn parts(&self, before: &Self) -> Vec<Rect> {
        let window = Rect::new(0, 0, self.size[0], self.size[1]);
        if self.size != before.size {
            return vec![window];
        }
        let across = (self.size[0] + TILE - 1) / TILE;
        let mut parts: Vec<Rect> = Vec::new();
        let mut place = (0, 0);
        for (now, before) in self.tiles.iter().zip(&before.tiles) {
            let (column, row) = place;
            place = if column + 1 == across {
                (0, row + 1)
            } else {
                (column + 1, row)
            };
            if now != before {
                let tile = tile_at(column, row);
                match parts
                    .last_mut()
                    .filter(|part| part.top == tile.top && part.right == tile.left)
                {
                    Some(part) => part.right = tile.right,
                    None => parts.push(tile),
                }
            }
        }
        // Rows of the same tiles one below the other are one part.
        let mut joined: Vec<Rect> = Vec::with_capacity(parts.len());
        for part in parts {
            let above =
                |other: &&mut Rect| (other.left, other.right, other.bottom) == (part.left, part.right, part.top);
            match joined.iter_mut().rev().find(above) {
                Some(other) => other.bottom = part.bottom,
                None => joined.push(part),
            }
        }
        if joined.len() > MOST {
            joined = joined.into_iter().reduce(Rect::and).into_iter().collect();
        }
        joined.iter().map(|part| part.within(window)).collect()
    }
}

/// The pixels of a tile.
const fn tile_at(column: i32, row: i32) -> Rect {
    Rect::new(column * TILE, row * TILE, (column + 1) * TILE, (row + 1) * TILE)
}

/// Two words as one.
fn pair(first: u32, second: u32) -> u64 {
    u64::from(first) | u64::from(second) << 32
}

/// A mark with another word, by the last steps of `SplitMix64` \[STEELE\], which give
/// a different number for every one that they are given.
const fn mixed(mark: u64, word: u64) -> u64 {
    let mut z = (mark ^ word).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Shape {
    /// A mark of all that it is but for its bounds.
    fn mark(&self, masks: &Masks) -> u64 {
        let [red, green, blue, opacity] = self.fill.0.map(f32::to_bits);
        let form = self.form.map(f32::to_bits);
        let store = if self.kind() == Kind::Mask { masks.name() } else { 0 };
        let numbers = [
            pair(red, green),
            pair(blue, opacity),
            pair(form[0], form[1]),
            pair(self.kind, self.first),
            store,
        ];
        numbers.into_iter().chain(self.words().map(u64::from)).fold(0, mixed)
    }
}

#[cfg(test)]
mod tests {
    use crate::colour::Colour;
    use crate::scene::{Masks, Rect, Scene, Shape};

    #[test]
    fn a_mark_has_every_number_of_a_shape() {
        let masks = Masks::default();
        let mut scene = Scene::new(Rect::new(0, 0, 90, 90));
        scene.route(&[[10.5, 20.5], [70.5, 60.5]], 5.0, 2.0, Colour([0.1, 0.2, 0.3, 0.4]));
        scene.route(&[[10.5, 20.5], [70.5, 60.0]], 5.0, 2.0, Colour([0.1, 0.2, 0.3, 0.4]));
        let [line, other] = scene.shapes() else { panic!() };
        let mark = |change: fn(&mut Shape)| {
            let mut line = *line;
            change(&mut line);
            line.mark(&masks)
        };
        let own = line.mark(&masks);
        assert_eq!(mark(|line| line.bounds[2] += 1.0), own);
        let changes: [fn(&mut Shape); 8] = [
            |line| line.fill.0[0] = 0.5,
            |line| line.fill.0[1] = 0.5,
            |line| line.fill.0[2] = 0.5,
            |line| line.fill.0[3] = 0.5,
            |line| line.form[0] += 1.0,
            |line| line.form[1] += 1.0,
            |line| line.kind ^= 1 << 9,
            |line| line.first = 1,
        ];
        assert!(changes.into_iter().all(|change| mark(change) != own));
        // Its place and its direction, which are the scene's own to change.
        let mut turned = *other;
        turned.form = line.form;
        assert_ne!(turned.mark(&masks), own);
    }
}

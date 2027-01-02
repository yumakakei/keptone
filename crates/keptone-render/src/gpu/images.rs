// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the few images of a window show, of which one is shown while the next one is
//! drawn (docs/DESIGN.md §8.3).
//!
//! An image that takes the next frame shows one of some frames ago, and the window the
//! last one. So there are two sets of parts: where the image differs from the frame, it
//! is drawn anew; and where the window does, whoever shows it takes the new image over,
//! and nowhere else.

use crate::damage::Marks;
use crate::scene::Rect;

/// What each of a window's images shows, and what the window does.
#[derive(Debug, Default)]
pub(crate) struct Images {
    each: Vec<Marks>,
    shown: Marks,
}

/// Where a frame differs from what there is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Parts {
    /// From what its image shows: drawn anew.
    pub(crate) drawn: Vec<Rect>,
    /// From what the window shows: told to whoever shows it.
    pub(crate) changed: Vec<Rect>,
}

impl Images {
    /// So many images, none of which has shown anything.
    pub(crate) fn new(count: usize) -> Self {
        Self {
            each: vec![Marks::default(); count],
            shown: Marks::default(),
        }
    }

    /// Whether the window shows a frame already.
    pub(crate) fn show(&self, frame: &Marks) -> bool {
        self.shown == *frame
    }

    /// Whether an image has shown anything.
    pub(crate) fn is_used(&self, place: usize) -> bool {
        self.each[place] != Marks::default()
    }

    /// Has a frame shown by one of the images.
    pub(crate) fn take(&mut self, place: usize, frame: Marks) -> Parts {
        let parts = Parts {
            drawn: frame.parts(&self.each[place]),
            changed: frame.parts(&self.shown),
        };
        self.each[place].clone_from(&frame);
        self.shown = frame;
        parts
    }

    /// What the window showed is lost.
    pub(crate) fn forget(&mut self) {
        self.shown = Marks::default();
    }
}

#[cfg(test)]
mod tests {
    use super::Images;
    use crate::colour::Colour;
    use crate::damage::Marks;
    use crate::scene::{Masks, Rect, Scene};

    /// Tiles across and down, and a tile's sides in pixels, as the marks have them.
    const TILES: i32 = 5;
    const SIDE: i32 = 64;

    /// A frame by a number for each of its tiles.
    fn marks(tiles: &[u8]) -> Marks {
        let mut scene = Scene::new(Rect::new(0, 0, TILES * SIDE, TILES * SIDE));
        for (n, number) in (0..).zip(tiles) {
            let [left, top] = [n % TILES * SIDE, n / TILES * SIDE];
            let colour = Colour::of_srgb([*number, 0, 0], 1.0);
            scene.solid(Rect::new(left, top, left + SIDE, top + SIDE), colour);
        }
        Marks::new(scene.shapes(), &Masks::default(), [TILES * SIDE; 2])
    }

    /// Takes the tiles that lie in some parts over from others.
    fn take_over(to: &mut [u8], from: &[u8], parts: &[Rect]) {
        for (n, (to, from)) in (0..).zip(to.iter_mut().zip(from)) {
            let [x, y] = [n % TILES * SIDE, n / TILES * SIDE];
            if parts
                .iter()
                .any(|part| !part.within(Rect::new(x, y, x + 1, y + 1)).is_empty())
            {
                *to = *from;
            }
        }
    }

    #[test]
    fn the_image_and_the_window_show_each_frame_by_their_parts() {
        let count = usize::try_from(TILES * TILES).unwrap();
        let mut state = 0x0069_6d61_6765_u64;
        let mut below = |most: u64| {
            state = state
                .wrapping_mul(0x5851_f42d_4c95_7f2d)
                .wrapping_add(0x1405_7b7e_f767_814f);
            (state >> 33) % most
        };
        for images in 1..=4 {
            let mut kept = Images::new(images);
            // What they show in truth, of which nothing is known at first.
            let (mut pictures, mut window) = (vec![vec![255; count]; images], vec![255; count]);
            let mut tiles = vec![0; count];
            for turn in 0..400 {
                // A few tiles take one of three numbers, so that many come back to what they were some frames ago.
                for _ in 0..below(4) {
                    let place = usize::try_from(below(25)).unwrap();
                    tiles[place] = u8::try_from(below(3)).unwrap();
                }
                let frame = marks(&tiles);
                if turn % 97 == 96 {
                    kept.forget();
                    window.fill(255);
                    assert!(!kept.show(&frame));
                }
                if kept.show(&frame) {
                    assert_eq!(window, tiles);
                    continue;
                }
                // Whichever image comes next.
                let place = usize::try_from(below(4)).unwrap() % images;
                let is_used = pictures[place][0] != 255;
                assert_eq!(kept.is_used(place), is_used);
                let parts = kept.take(place, frame.clone());
                take_over(&mut pictures[place], &tiles, &parts.drawn);
                assert_eq!(pictures[place], tiles);
                take_over(&mut window, &pictures[place], &parts.changed);
                assert_eq!(window, tiles, "{images} images, {turn}");
                assert!(kept.show(&frame));
                // Nothing is drawn twice.
                assert_eq!(kept.take(place, frame).drawn, []);
            }
        }
    }
}

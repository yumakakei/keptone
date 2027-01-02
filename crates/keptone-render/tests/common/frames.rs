// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Frames one after another as a window shows them, for the tests of every system's.

use crate::scenes::SIZE;
use keptone_render::colour::Colour;
use keptone_render::scene::{Rect, Scene};

/// So many squares, each in a tile of its own, so that an image that was shown some frames ago lacks more than the last
/// one.
pub fn squares(count: i32) -> Scene {
    let mut scene = Scene::new(Rect::new(0, 0, SIZE, SIZE));
    scene.solid(Rect::new(0, 0, SIZE, SIZE), Colour([0.0, 0.0, 0.0, 1.0]));
    for n in 0..count {
        let [x, y] = [64 * (n % 4) + 20, 64 * (n / 4) + 20];
        let colour = Colour::of_srgb([250, 100, 10], 1.0);
        scene.solid(Rect::new(x, y, x + 9, y + 9), colour);
    }
    scene
}

/// Two numbers for each of a few frames, of which the first comes back after two frames, three, four and five, and the
/// second is another one each time.
pub fn returning() -> Vec<[u8; 2]> {
    let turns = (2..=5).flat_map(|period| (0..3 * period).map(move |n| n % period));
    turns.zip(0..).map(|(first, second)| [first, second]).collect()
}

/// Two tiles, each of its own colour by a number.
pub fn lights(first: u8, second: u8) -> Scene {
    let mut scene = Scene::new(Rect::new(0, 0, SIZE, SIZE));
    scene.solid(Rect::new(0, 0, SIZE, SIZE), Colour([0.0, 0.0, 0.0, 1.0]));
    for (x, number) in [(20, first), (180, second)] {
        let colour = Colour::of_srgb([40 + 4 * number, 100, 10], 1.0);
        scene.solid(Rect::new(x, 20, x + 30, 50), colour);
    }
    scene
}

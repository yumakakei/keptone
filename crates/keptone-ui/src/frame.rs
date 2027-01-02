// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The bar above a floating window on a desktop that draws none (docs/DESIGN.md §8.1): the window's title, and in its
//! last square the cross that closes it.

use crate::grid::Grid;
use crate::text::{Face, Text};
use crate::theme::Theme;
use keptone_math::MinMax;
use keptone_platform::Bar;
use keptone_render::cpu::Canvas;
use keptone_render::scene::{Rect, Scene};

/// The size of the title's letters, and how far the cross reaches from its middle, in logical pixels.
const LETTERS: f64 = 12.0;
const CROSS: f64 = 4.5;

/// The bar's pixels, a row after another, at so many of them for each logical one.
pub(crate) fn bar(text: &mut Text, theme: &Theme, bar: &Bar, scale: f64) -> Vec<u32> {
    let grid = Grid(scale);
    let [wide, high] = bar.size.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
    let whole = Rect::new(0, 0, wide, high);
    let mut scene = Scene::new(whole);
    scene.solid(whole, theme.panel);
    let line = grid.stroke(theme.stroke[0]);
    scene.solid(Rect::new(0, high - line, wide, high), theme.rule);
    // The title in the middle, or from the left on where that would reach into the last square, cut off there.
    let room = Rect::new(high / 2, 0, wide - high, high);
    let letters = grid.letter(LETTERS);
    let cut = theme.cut(Face::Sans);
    let length = text.width(cut, letters, &bar.title);
    let left = (0.5 * (f64::from(wide) - length))
        .at_most(f64::from(room.right) - length)
        .at_least(f64::from(room.left));
    let base = (0.5 * f64::from(high) + grid.at(0.36 * LETTERS)).round();
    scene.within(room, |scene| {
        text.draw(
            scene,
            cut,
            letters,
            [left.round(), base],
            &bar.title,
            theme.text_secondary,
        );
    });
    let middle = [f64::from(wide) - 0.5 * f64::from(high), 0.5 * f64::from(high)];
    for slope in [1.0, -1.0] {
        let end = |along: f64| {
            [
                along.mul_add(grid.at(CROSS), middle[0]),
                (along * slope).mul_add(grid.at(CROSS), middle[1]),
            ]
        };
        scene.route(
            &[end(-1.0), end(1.0)],
            0.0,
            grid.at(1.5).at_least(1.0),
            theme.text_secondary,
        );
    }
    let sides = bar.size.map(|side| usize::try_from(side).unwrap_or(0));
    let mut canvas = Canvas::new(sides[0], sides[1]);
    canvas.draw(scene.shapes(), text.masks().words(), whole);
    canvas.pixels().to_vec()
}

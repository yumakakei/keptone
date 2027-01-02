// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a theme has behind the graph (docs/UI.md §6b.1): nothing, dots, or the roofs of a town.

use keptone_engine::random;
use keptone_math::MinMax;

use crate::contrast::upon;
use crate::paint::Paint;
use crate::theme::Backdrop;

/// From one dot to the next.
const APART: f64 = 20.0;

/// How wide a house is, how far it is to the next one, and how low the lowest is.
const HOUSE: [f64; 3] = [14.0, 3.0, 6.0];

/// How much of a side has none.
const ASIDE: f64 = 12.0;

/// How much of a house is seen.
const DARK: f32 = 0.35;

/// Draws it in a place that has the canvas's colour already.
pub(crate) fn draw(paint: &mut Paint<'_>, place: [f64; 4]) {
    match paint.theme.backdrop {
        Backdrop::Plain => {}
        Backdrop::Dots => dots(paint, place),
        Backdrop::Skyline => roofs(paint, place),
    }
}

/// So many whole steps from the first place on as lie before the last one.
fn steps([from, to]: [f64; 2], step: f64) -> impl Iterator<Item = f64> {
    let every = (0..=u16::MAX).map(move |n| f64::from(n).mul_add(step, from));
    every.take_while(move |place| *place < to)
}

/// Dots at the corners of a grid: lines down, of which everything between the rows is covered again, so that a window has
/// a shape for each row and each column and not for each dot.
fn dots(paint: &mut Paint<'_>, [left, top, wide, high]: [f64; 4]) {
    let (theme, side) = (paint.theme, 1.0);
    let half = 0.5 * APART;
    for x in steps([left + half, left + wide], APART) {
        paint.upright([x, top, side, high], theme.rule);
    }
    let canvas = upon(theme.canvas, theme.ground);
    paint.solid([left, top, wide, half], canvas);
    let grid = paint.grid;
    for y in steps([top + half, top + high], APART) {
        // As high as they are wide.
        let below = (grid.on_edge(y) + f64::from(grid.stroke(side))) / grid.0;
        let next = (y + APART).at_most(top + high);
        paint.solid([left, below, wide, next - below], canvas);
    }
}

/// Houses side by side along the lower edge, as high as chance has them, but always the same.
fn roofs(paint: &mut Paint<'_>, [left, top, wide, high]: [f64; 4]) {
    /// Of which numbers the heights are.
    const TOWN: u64 = 0x6b65_7074;
    let ([house, gap, least], colour) = (HOUSE, paint.theme.rule.faint(DARK));
    let every = steps([left + ASIDE, left + wide - ASIDE - house], house + gap);
    for (number, x) in (0..).zip(every) {
        let more = u8::try_from(random::value(TOWN, number) >> 32 & 15).unwrap_or(0);
        let up = least + f64::from(more);
        paint.solid([x, top + high - up, house, up], colour);
    }
}

#[cfg(test)]
mod tests {
    use super::draw;
    use crate::contrast::upon;
    use crate::grid::Grid;
    use crate::paint::Paint;
    use crate::text::{Hinting, Text};
    use crate::theme::{Backdrop, Theme};
    use crate::words::Language;
    use keptone_render::colour::Colour;
    use keptone_render::cpu::Canvas;
    use keptone_render::outline::Stripes;
    use keptone_render::scene::{Rect, Scene};

    /// A place that begins at no round number, and where it lies in pixels at a scale.
    const PLACE: [f64; 4] = [31.0, 17.0, 413.0, 158.0];

    /// The picture of a backdrop at a scale, of as many pixels as lie up to its place's end and some more, a row after
    /// another; how many a row has; and how many shapes it takes.
    fn picture(theme: &Theme, scale: f64) -> (Vec<u32>, usize, usize) {
        let grid = Grid(scale);
        let whole = Rect::new(0, 0, grid.edge(460.0), grid.edge(190.0));
        let (mut scene, mut text) = (Scene::new(whole), Text::new(Hinting::None, Stripes::None));
        scene.solid(whole, theme.ground);
        scene.solid(grid.rect(PLACE), theme.canvas);
        let before = scene.shapes().len();
        draw(
            &mut Paint {
                scene: &mut scene,
                text: &mut text,
                theme,
                grid,
                language: Language::English,
                lives: &mut Vec::new(),
            },
            PLACE,
        );
        let [wide, high] = [whole.right, whole.bottom].map(|side| usize::try_from(side).unwrap());
        let mut canvas = Canvas::new(wide, high);
        canvas.draw(scene.shapes(), &[], whole);
        (canvas.pixels().to_vec(), wide, scene.shapes().len() - before)
    }

    fn code(colour: Colour) -> u32 {
        let [red, green, blue, _] = colour.srgb();
        u32::from_be_bytes([0xff, red, green, blue])
    }

    fn theme(backdrop: Backdrop) -> Theme {
        let mut theme = Theme::membrane();
        theme.backdrop = backdrop;
        theme
    }

    #[test]
    fn dots_lie_at_the_corners_of_a_grid_and_nowhere_else() {
        let mut through = theme(Backdrop::Dots);
        (through.ground, through.canvas) = (
            Colour::of_srgb([255, 255, 255], 1.0),
            Colour::of_srgb([20, 40, 60], 0.5),
        );
        for theme in [theme(Backdrop::Dots), through] {
            for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
                let ((pixels, wide, shapes), grid) = (picture(&theme, scale), Grid(scale));
                let place = grid.rect(PLACE);
                // One for each column and each row.
                assert!(shapes < 32, "{shapes}");
                let dots = |from: f64, long: f64| {
                    let every = (0..).map(move |n| f64::from(n).mul_add(20.0, from + 10.0));
                    let every = every.take_while(move |at| *at < from + long);
                    every
                        .map(move |at| grid.edge(at)..grid.edge(at) + grid.stroke(1.0))
                        .collect::<Vec<_>>()
                };
                let (columns, rows) = (dots(PLACE[0], PLACE[2]), dots(PLACE[1], PLACE[3]));
                assert_eq!([columns.len(), rows.len()], [21, 8]);
                for (n, pixel) in pixels.iter().enumerate() {
                    let [x, y] = [n % wide, n / wide].map(|side| i32::try_from(side).unwrap());
                    let is_dot = columns.iter().any(|own| own.contains(&x)) && rows.iter().any(|own| own.contains(&y));
                    let is_within = (place.left..place.right).contains(&x) && (place.top..place.bottom).contains(&y);
                    let expected = match (is_within, is_dot) {
                        (false, _) => theme.ground,
                        (true, true) => theme.rule,
                        (true, false) => upon(theme.canvas, theme.ground),
                    };
                    assert_eq!(*pixel, code(expected), "{x} {y} at {scale}");
                }
            }
        }
    }

    #[test]
    fn a_town_lies_along_the_lower_edge() {
        let theme = theme(Backdrop::Skyline);
        let (pixels, wide, shapes) = picture(&theme, 1.0);
        let house = code(upon(theme.rule.faint(0.35), theme.canvas));
        let is_house = |x: usize, y: usize| pixels[y * wide + x] == house;
        // Houses of 14 pixels, each three from the next, and none within twelve of the sides.
        let bottom = 17 + 158;
        let mut heights = Vec::new();
        for n in 0..23 {
            let left = 31 + 12 + 17 * n;
            let height = (0..bottom).rev().take_while(|y| is_house(left, *y)).count();
            for x in left..left + 14 {
                let own = (0..bottom).rev().take_while(|y| is_house(x, *y)).count();
                assert_eq!(own, height, "{n}");
            }
            assert!(
                !is_house(left - 1, bottom - 1) && !is_house(left + 14, bottom - 1),
                "{n}"
            );
            heights.push(height);
        }
        assert_eq!(shapes, heights.len());
        assert_eq!(
            pixels.iter().filter(|pixel| **pixel == house).count(),
            14 * heights.iter().sum::<usize>()
        );
        assert!(heights.iter().all(|height| (6..=21).contains(height)), "{heights:?}");
        heights.sort_unstable();
        heights.dedup();
        assert!(heights.len() > 8, "{heights:?}");
    }

    #[test]
    fn a_plain_one_is_nothing() {
        assert_eq!(picture(&theme(Backdrop::Plain), 1.0).2, 0);
    }
}

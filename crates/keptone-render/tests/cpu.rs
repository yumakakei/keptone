// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The processor's drawing against what its shapes give each pixel, one after
//! another in binary64, coded by sRGB's law (docs/DESIGN.md §8.2): of drawn scenes
//! of every kind of shape, whole and in parts, and within clips.

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "common/light.rs"]
mod light;
#[path = "common/random.rs"]
mod random;
#[path = "common/scenes.rs"]
mod scenes;

use keptone_render::colour::Colour;
use keptone_render::cpu::{Canvas, given};
use keptone_render::scene::{Masks, Rect, Scene};
use light::{channels, code};
use random::Random;
use scenes::{SIZE, scene, whole};

#[test]
fn a_pixel_shows_the_light_that_its_shapes_give_it() {
    let mut random = Random(0x6472_6177);
    let mut worst = 0.0f64;
    for _ in 0..6 {
        let mut masks = Masks::default();
        let scene = scene(&mut random, &mut masks);
        let size = usize::try_from(SIZE).unwrap();
        let mut canvas = Canvas::new(size, size);
        canvas.draw(scene.shapes(), masks.words(), Rect::new(0, 0, SIZE, SIZE));
        for (n, pixel) in canvas.pixels().iter().enumerate() {
            let [x, y] = [n % size, n / size].map(|n| i32::try_from(n).unwrap());
            let at = Rect::new(x, y, x + 1, y + 1);
            let mut light = [0.0; 3];
            for shape in scene
                .shapes()
                .iter()
                .filter(|shape| !shape.bounds().within(at).is_empty())
            {
                let given = given(shape, masks.words(), x, y);
                light = std::array::from_fn(|n| light[n] * (1.0 - given.hidden[n]) + given.light[n]);
            }
            for (code, shown) in light.map(code).into_iter().zip(channels(*pixel)) {
                worst = if (code - shown).abs() > worst {
                    (code - shown).abs()
                } else {
                    worst
                };
            }
        }
    }
    println!("the furthest that a code lies from its light: {worst:.4}");
    assert!(worst <= 0.503, "{worst}");
}

#[test]
fn a_window_drawn_in_parts_shows_what_it_does_whole() {
    let mut random = Random(0x7061_7274);
    let mut masks = Masks::default();
    let scene = scene(&mut random, &mut masks);
    let size = usize::try_from(SIZE).unwrap();
    let [mut whole_one, mut parts] = [Canvas::new(size, size), Canvas::new(size, size)];
    whole_one.draw(scene.shapes(), masks.words(), Rect::new(0, 0, SIZE, SIZE));
    // Rectangles beside one another that begin and end anywhere, and one that goes beyond the window.
    let (across, down) = (whole(&mut random, 1, SIZE - 1), whole(&mut random, 1, SIZE - 1));
    for (left, right) in [(0, across), (across, SIZE + 50)] {
        for (top, bottom) in [(-30, down), (down, SIZE)] {
            parts.draw(scene.shapes(), masks.words(), Rect::new(left, top, right, bottom));
        }
    }
    let apart = |(a, b): (&u32, &u32)| {
        let far = |(a, b): (f64, f64)| (a - b).abs() > 1.0;
        channels(*a).into_iter().zip(channels(*b)).any(far)
    };
    assert_eq!(
        whole_one
            .pixels()
            .iter()
            .zip(parts.pixels())
            .filter(|pair| apart(*pair))
            .count(),
        0
    );
    // What is not drawn stays as it was.
    let mut canvas = Canvas::new(size, size);
    canvas.draw(scene.shapes(), masks.words(), Rect::new(40, 50, 60, 55));
    let drawn = canvas
        .pixels()
        .iter()
        .enumerate()
        .filter(|(_, pixel)| **pixel != 0xff00_0000);
    assert!(drawn.clone().count() > 0);
    assert!(
        drawn
            .map(|(n, _)| (n % size, n / size))
            .all(|(x, y)| (40..60).contains(&x) && (50..55).contains(&y))
    );
}

#[test]
fn a_window_is_black_where_nothing_covers_it() {
    // A veil over all of it alone, drawn twice: every pixel shows the veil's light and no more.
    let window = Rect::new(0, 0, SIZE, 40);
    let mut scene = Scene::new(window);
    scene.solid(window, Colour([0.25, 0.125, 0.0, 0.5]));
    let mut canvas = Canvas::new(usize::try_from(SIZE).unwrap(), 40);
    canvas.draw(scene.shapes(), &[], window);
    canvas.draw(scene.shapes(), &[], window);
    let near = |(light, shown): (f64, f64)| (code(light) - shown).abs() < 0.51;
    let veil = |pixel: &u32| [0.25, 0.125, 0.0].into_iter().zip(channels(*pixel)).all(near);
    assert!(canvas.pixels().iter().all(veil));
    canvas.draw(&[], &[], Rect::new(0, 0, 10, 10));
    assert_eq!(
        canvas.pixels().iter().filter(|pixel| **pixel == 0xff00_0000).count(),
        100
    );
}

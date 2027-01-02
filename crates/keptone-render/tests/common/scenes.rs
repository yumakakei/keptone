// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Drawn scenes of every kind of shape, for the tests of the renderers.

use crate::random::Random;
use keptone_render::colour::Colour;
use keptone_render::outline::{Outline, Stripes};
use keptone_render::scene::{Masks, Rect, Scene};

/// A window's sides in pixels.
pub const SIZE: i32 = 300;

/// A whole number from one to another, both of them among them.
pub fn whole(random: &mut Random, from: i32, to: i32) -> i32 {
    from + i32::try_from(random.below(u64::try_from(to - from + 1).unwrap())).unwrap()
}

/// A colour of any light and one of four opacities.
pub fn colour(random: &mut Random) -> Colour {
    let codes = [0; 3].map(|_| u8::try_from(random.below(256)).unwrap());
    let opacity = [1.0, 1.0, 0.5, 0.1][random.below(4)];
    Colour::of_srgb(codes, opacity)
}

/// A rectangle some of which may lie beyond the window.
pub fn rect(random: &mut Random) -> Rect {
    let [left, top] = [0; 2].map(|_| whole(random, -20, SIZE));
    Rect::new(left, top, left + whole(random, 1, 160), top + whole(random, 1, 90))
}

/// A shape of any kind, some of which lies beyond the window.
pub fn shape(random: &mut Random, scene: &mut Scene, masks: &mut Masks) {
    let (one, two) = (colour(random), colour(random));
    let place = |random: &mut Random| [0; 2].map(|_| random.between(-20.0, f64::from(SIZE) + 20.0));
    match random.below(7) {
        0 => scene.solid(rect(random), one),
        1 => {
            let [left, top] = place(random);
            let [right, bottom] = [left + random.between(0.1, 90.0), top + random.between(0.1, 30.0)];
            scene.bar([left, top, right, bottom], one);
        }
        2 | 3 => scene.rounded(rect(random), random.between(0.0, 30.0), whole(random, 0, 3), one, two),
        4 => {
            let points: Vec<[f64; 2]> = (0..4).map(|_| place(random)).collect();
            scene.route(&points, random.between(0.0, 40.0), random.between(1.0, 5.0), one);
        }
        5 => {
            let [left, middle] = place(random);
            let points: Vec<[f64; 2]> = (0..60)
                .map(|n| [left + 1.5 * f64::from(n), middle + random.between(-30.0, 30.0)])
                .collect();
            scene.plot(&points, random.between(1.0, 5.0), one);
        }
        _ => {
            let mut outline = Outline::default();
            outline.move_to([0.0, 0.0]);
            for _ in 0..6 {
                let [by, to] = [0; 2].map(|_| [0; 2].map(|_| random.between(-20.0, 20.0)));
                outline.quad_to(by, to);
            }
            outline.close();
            let stripes = [Stripes::None, Stripes::Rgb, Stripes::VerticalBgr][random.below(3)];
            let mask = masks.keep(&outline.mask([random.between(0.0, 1.0), 0.0], stripes));
            scene.mask(mask, [0; 2].map(|_| whole(random, 0, SIZE)), one);
        }
    }
}

/// A scene from a ground upward, some of it within clips.
pub fn scene(random: &mut Random, masks: &mut Masks) -> Scene {
    let window = Rect::new(0, 0, SIZE, SIZE);
    let mut scene = Scene::new(window);
    scene.solid(window, Colour::of_srgb([0x17, 0x13, 0x0f], 1.0));
    for _ in 0..40 {
        if random.below(3) == 0 {
            let (clip, before) = (rect(random), scene.shapes().len());
            scene.within(clip, |scene| shape(random, scene, masks));
            assert!(
                scene.shapes()[before..]
                    .iter()
                    .all(|shape| shape.bounds().within(clip) == shape.bounds())
            );
        } else {
            shape(random, &mut scene, masks);
        }
    }
    scene
}

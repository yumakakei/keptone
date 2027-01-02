// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parts of a window that a frame changes, against the pixels of both frames
//! (docs/DESIGN.md §8.3): what lies in none of them is the same.

#[path = "common/random.rs"]
mod random;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "common/scenes.rs"]
mod scenes;

use keptone_render::colour::Colour;
use keptone_render::cpu::Canvas;
use keptone_render::damage::Marks;
use keptone_render::scene::{Masks, Rect, Scene, Shape};
use random::Random;
use scenes::{SIZE, colour, scene, shape};

const WINDOW: Rect = Rect::new(0, 0, SIZE, SIZE);
const SIDE: usize = 300;

fn drawn(shapes: &[Shape], masks: &Masks) -> Vec<u32> {
    let mut canvas = Canvas::new(SIDE, SIDE);
    canvas.draw(shapes, masks.words(), WINDOW);
    canvas.pixels().to_vec()
}

/// Whether a pixel lies on one of some parts, on two of which none does.
fn on(parts: &[Rect], n: usize) -> bool {
    let [x, y] = [n % SIDE, n / SIDE].map(|n| i32::try_from(n).unwrap());
    let at = Rect::new(x, y, x + 1, y + 1);
    let count = parts.iter().filter(|part| !part.within(at).is_empty()).count();
    assert!(count < 2, "{parts:?}");
    count == 1
}

#[test]
fn what_lies_in_no_part_is_the_same() {
    let mut random = Random(0x6461_6d61);
    let mut masks = Masks::default();
    let mut least = SIDE * SIDE;
    for n in 0..40 {
        let before = scene(&mut random, &mut masks);
        // Another shape among the others, one of them left out, or two in each other's places.
        let mut other = Scene::new(WINDOW);
        shape(&mut random, &mut other, &mut masks);
        let mut after = before.shapes().to_vec();
        let place = 1 + random.below(u64::try_from(after.len() - 2).unwrap());
        match n % 4 {
            0 => drop(after.splice(place..place, other.shapes().iter().copied())),
            1 => drop(after.remove(place)),
            2 => after.swap(place, place + 1),
            _ => {}
        }
        let [first, second] = [before.shapes(), &after].map(|shapes| Marks::new(shapes, &masks, [SIZE; 2]));
        let parts = second.parts(&first);
        assert!(n % 4 != 3 || parts.is_empty(), "{n}: {parts:?}");
        let [one, two] = [before.shapes(), &after].map(|shapes| drawn(shapes, &masks));
        let changed = (0..SIDE * SIDE).filter(|n| on(&parts, *n)).count();
        least = if parts.is_empty() { least } else { least.min(changed) };
        assert!(
            (0..SIDE * SIDE).all(|n| one[n] == two[n] || on(&parts, n)),
            "{n}: {parts:?}"
        );
    }
    // A small change is a tile or two.
    assert!(least <= 64 * 64 * 2, "{least}");
}

#[test]
fn a_bar_that_grows_changes_its_end_alone() {
    let marks = |right: f64, height: i32| {
        let mut scene = Scene::new(WINDOW);
        scene.solid(WINDOW, Colour([0.1, 0.1, 0.1, 1.0]));
        scene.bar([10.0, 64.0, right, 80.0], Colour([1.0; 4]));
        Marks::new(scene.shapes(), &Masks::default(), [SIZE, height])
    };
    assert_eq!(
        marks(200.25, SIZE).parts(&marks(200.75, SIZE)),
        [Rect::new(192, 64, 256, 128)]
    );
    assert_eq!(
        marks(200.25, SIZE).parts(&marks(130.5, SIZE)),
        [Rect::new(128, 64, 256, 128)]
    );
    // An end between two tiles is the first one's alone.
    assert_eq!(
        marks(192.0, SIZE).parts(&marks(180.0, SIZE)),
        [Rect::new(128, 64, 192, 128)]
    );
    // Downwards as well.
    let upright = |bottom: i32| {
        let mut scene = Scene::new(WINDOW);
        scene.solid(Rect::new(70, 70, 80, bottom), Colour([1.0; 4]));
        Marks::new(scene.shapes(), &Masks::default(), [SIZE; 2])
    };
    assert_eq!(upright(128).parts(&upright(120)), [Rect::new(64, 64, 128, 128)]);
    // The last tiles end with the window, another size of which is new altogether.
    assert_eq!(
        marks(299.0, 75).parts(&marks(290.0, 75)),
        [Rect::new(256, 64, SIZE, 75)]
    );
    assert_eq!(marks(200.0, 75).parts(&marks(200.0, SIZE)), [Rect::new(0, 0, SIZE, 75)]);
    assert_eq!(marks(200.0, 75).parts(&Marks::default()), [Rect::new(0, 0, SIZE, 75)]);
    let nothing = Marks::new(&[], &Masks::default(), [0, 0]);
    assert_eq!(nothing.parts(&Marks::default()), []);
}

#[test]
fn two_shapes_in_each_others_places_are_another_picture_where_they_meet() {
    let scene = |swapped: bool| {
        let mut scene = Scene::new(WINDOW);
        let [red, green] = [Colour([1.0, 0.0, 0.0, 1.0]), Colour([0.0, 1.0, 0.0, 1.0])];
        let boxes = [(Rect::new(70, 0, 200, 10), red), (Rect::new(140, 0, 250, 10), green)];
        let [first, second] = if swapped { [boxes[1], boxes[0]] } else { boxes };
        scene.solid(first.0, first.1);
        scene.solid(second.0, second.1);
        Marks::new(scene.shapes(), &Masks::default(), [SIZE; 2])
    };
    // They meet from 140 to 200, on the tiles from 128 to 256.
    assert_eq!(scene(true).parts(&scene(false)), [Rect::new(128, 0, 256, 64)]);
}

#[test]
fn tiles_one_below_the_other_are_one_part_and_many_apart_are_one_around_them() {
    let window = Rect::new(0, 0, 64 * 30, 64 * 20);
    let marks = |tiles: &[(i32, i32)]| {
        let mut scene = Scene::new(window);
        for (x, y) in tiles {
            scene.solid(
                Rect::new(64 * x + 1, 64 * y + 1, 64 * x + 2, 64 * y + 2),
                Colour([1.0; 4]),
            );
        }
        Marks::new(scene.shapes(), &Masks::default(), [window.right, window.bottom])
    };
    let none = marks(&[]);
    let tiles = |left: i32, top: i32, right: i32, bottom: i32| Rect::new(64 * left, 64 * top, 64 * right, 64 * bottom);
    // Two columns of two, one beside them, and a row of three below that begins as they do.
    let some = marks(&[(3, 2), (4, 2), (3, 3), (4, 3), (6, 3), (3, 4), (4, 4), (5, 4)]);
    assert_eq!(
        some.parts(&none),
        [tiles(3, 2, 5, 4), tiles(6, 3, 7, 4), tiles(3, 4, 6, 5)]
    );
    let board: Vec<(i32, i32)> = (0..30 * 20)
        .map(|n| (n % 30, n / 30))
        .filter(|(x, y)| (x + y) % 2 == 1)
        .collect();
    assert_eq!(marks(&board[..64]).parts(&none).len(), 64);
    assert_eq!(marks(&board[..65]).parts(&none), [tiles(0, 0, 30, 5)]);
}

#[test]
fn a_mask_is_known_by_its_store_as_well() {
    let mut random = Random(0x7374_6f72);
    let colour = colour(&mut random);
    let marks = |masks: &mut Masks| {
        let mut outline = keptone_render::outline::Outline::default();
        outline.move_to([0.0, 0.0]);
        outline.line_to([9.0, 0.0]);
        outline.line_to([0.0, 9.0]);
        outline.close();
        let placed = masks.keep(&outline.mask([0.0; 2], keptone_render::outline::Stripes::None));
        let mut scene = Scene::new(WINDOW);
        scene.mask(placed, [5, 5], colour);
        Marks::new(scene.shapes(), masks, [SIZE; 2])
    };
    let (mut one, mut two) = (Masks::default(), Masks::default());
    let [first, second] = [marks(&mut one), marks(&mut two)];
    assert_eq!(first.parts(&second), [Rect::new(0, 0, 64, 64)]);
    // The same store has the letter at another place by now, which nobody can know to be the same letter.
    assert_eq!(marks(&mut one).parts(&first), [Rect::new(0, 0, 64, 64)]);
}

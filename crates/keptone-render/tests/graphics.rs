// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The drawing by a graphics processor, through Vulkan, Direct3D 12 or Metal, against
//! what the shapes give each pixel in binary64 (docs/DESIGN.md §8.3), on every one that
//! the system has, a program that stands for one among them.

#[path = "common/light.rs"]
mod light;
#[cfg(target_os = "linux")]
#[path = "common/vulkan.rs"]
mod native;
#[cfg(windows)]
#[path = "common/d3d12.rs"]
mod native;
#[cfg(target_os = "macos")]
#[path = "common/metal.rs"]
mod native;
#[path = "common/random.rs"]
mod random;
#[path = "common/scenes.rs"]
mod scenes;

use keptone_render::colour::Colour;
use keptone_render::cpu::given;
use keptone_render::gpu::devices;
use keptone_render::outline::{Outline, Stripes};
use keptone_render::scene::{Masks, Rect, Scene, Shape};
use light::{channels, code, width};
use native::{CODED, Device, System, assert_valid, missing};
use random::Random;
use scenes::{SIZE, scene};

/// Runs a test on every graphics processor of the system, of which the CI has one at
/// the least.
fn on_every_device(mut test: impl FnMut(&Device, &str)) {
    match System::new() {
        Err(failure) => missing(&failure.to_string()),
        Ok(system) => {
            if system.processors().is_empty() {
                missing("no graphics processor");
            }
            for (place, processor) in system.processors().iter().enumerate() {
                test(&system.open(place).unwrap(), processor.name());
            }
        }
    }
    assert_valid();
}

const WINDOW: Rect = Rect::new(0, 0, SIZE, SIZE);

/// The window's sides as a count and as a device has them.
const COUNT: usize = 300;
const SIDE: u32 = 300;
const _: () = assert!(WINDOW.right == 300);

/// How far a program's share of a pixel in binary32 may lie from the formula's in
/// binary64: an eighth of a code of 255.
const SHARE: f64 = 0.0005;

/// The code of each of a pixel's channels, and the least and the most that they may
/// show.
type Codes = [[f64; 3]; 3];

/// What every pixel of a scene may show, from the light that its shapes give it one
/// after another in binary64: after each of them the graphics processor has rounded
/// to the display's codes, and the next one leaves of that error what it leaves of
/// the light.
fn allowed(shapes: &[Shape], masks: &Masks) -> Vec<Codes> {
    let every = (0..SIZE * SIZE).map(|n| {
        let (x, y) = (n % SIZE, n / SIZE);
        let at = Rect::new(x, y, x + 1, y + 1);
        let (mut light, mut error) = ([0.0; 3], [0.0; 3]);
        for shape in shapes.iter().filter(|shape| !shape.bounds().within(at).is_empty()) {
            let given = given(shape, masks.words(), x, y);
            for n in 0..3 {
                let formula = SHARE * (1.0 + light[n]);
                light[n] = light[n] * (1.0 - given.hidden[n]) + given.light[n];
                error[n] = error[n] * (1.0 - given.hidden[n]) + formula + CODED * width(light[n]);
            }
        }
        std::array::from_fn(|n| [0.0, -1.0, 1.0].map(|sign| code(light[n] + sign * error[n])))
    });
    every.collect()
}

/// Holds pixels against what they may show, and gives the furthest that one of them
/// lies from its light's code, of the way to the end of it on that side.
fn hold(pixels: &[u32], allowed: impl Iterator<Item = Codes>, what: &str) -> f64 {
    let mut worst = 0.0f64;
    for (n, (pixel, allowed)) in pixels.iter().zip(allowed).enumerate() {
        for (code, [right, least, most]) in channels(*pixel).into_iter().zip(allowed) {
            let place = [n % COUNT, n / COUNT];
            assert!(
                (least..=most).contains(&code),
                "{what}, {place:?}: {code} not within {least}..{most}"
            );
            let end = if code < right { least } else { most };
            // At the blackest and the whitest code the way ends where it began.
            if end > 0.0 && end < 255.0 && (code - right) / (end - right) > worst {
                worst = (code - right) / (end - right);
            }
        }
    }
    worst
}

/// Shapes at the ends of what their numbers may be: bars far narrower than a pixel
/// and as wide as one, boxes that their borders fill, corners of no radius and of all
/// of a side, and what lies between lines from the window's top to its bottom, which
/// cross within a column of pixels.
fn ends() -> Scene {
    let mut scene = Scene::new(WINDOW);
    let [light, faint] = [Colour([0.9, 0.7, 0.5, 1.0]), Colour([0.1, 0.3, 0.45, 0.5])];
    for n in 0..20 {
        let x = 4.0 + 14.3 * f64::from(n);
        let wide = [0.05, 0.3, 0.7, 1.0, 1.6][usize::try_from(n % 5).unwrap()];
        scene.bar([x, 5.25, x + wide, 30.5], light);
        scene.bar([x, 40.1, x + 9.0, 40.1 + wide], light);
        let left = 4 + 14 * n;
        let half = 0.5 * f64::from(n % 12 + 1);
        scene.rounded(Rect::new(left, 50, left + n % 12 + 1, 62), half, n % 4, light, faint);
        scene.rounded(
            Rect::new(left, 70, left + 12, 82),
            0.1 * f64::from(n),
            n % 8,
            light,
            faint,
        );
    }
    let heights = |from: f64, to: f64| {
        (0..=8 * 290)
            .map(|n| from + (to - from) * f64::from(n) / 2320.0)
            .collect::<Vec<f64>>()
    };
    scene.between(5, &heights(299.0, 7.0), &heights(0.0, 299.0), faint);
    scene.between(5, &heights(295.0, 296.0), &heights(295.5, 296.0), light);
    scene
}

#[test]
fn it_shows_the_light_that_the_shapes_give_each_pixel() {
    let mut random = Random(0x7675_6c6b);
    let mut masks = Masks::default();
    let mut scenes: Vec<Scene> = (0..4).map(|_| scene(&mut random, &mut masks)).collect();
    scenes.push(ends());
    let allowed: Vec<Vec<Codes>> = scenes.iter().map(|scene| allowed(scene.shapes(), &masks)).collect();
    on_every_device(|device, name| {
        let mut image = device.image(SIDE, SIDE).unwrap();
        assert!(image.pixels().unwrap().iter().all(|pixel| *pixel == 0xff00_0000));
        for (n, (scene, allowed)) in scenes.iter().zip(&allowed).enumerate() {
            image.draw(scene.shapes(), &masks, &[WINDOW]).unwrap();
            let pixels = image.pixels().unwrap();
            let worst = hold(&pixels, allowed.iter().copied(), &format!("{name}, scene {n}"));
            println!("{name}, scene {n}: {worst:.3} of what the rounding allows");
        }
    });
}

#[test]
fn parts_are_drawn_anew_and_the_rest_stays() {
    let mut random = Random(0x7061_7274);
    let mut masks = Masks::default();
    let [before, after] = [(); 2].map(|()| scene(&mut random, &mut masks));
    // The second has no ground, so that black shows between its shapes.
    let (before, after) = (before.shapes(), &after.shapes()[1..]);
    let allowed = [before, after].map(|shapes| allowed(shapes, &masks));
    // Two beside one another, one apart, and one that goes beyond the window.
    let parts = [
        Rect::new(10, 20, 90, 61),
        Rect::new(90, 20, 131, 61),
        Rect::new(200, 7, 201, 299),
        Rect::new(250, 100, 340, 180),
    ];
    let anew = |n: usize| {
        let [x, y] = [n % COUNT, n / COUNT].map(|n| i32::try_from(n).unwrap());
        let at = Rect::new(x, y, x + 1, y + 1);
        parts.iter().any(|part| !part.within(at).is_empty())
    };
    on_every_device(|device, name| {
        let mut image = device.image(SIDE, SIDE).unwrap();
        // The first time all of it is drawn, whatever the parts are.
        image.draw(before, &masks, &parts[..1]).unwrap();
        let first = image.pixels().unwrap();
        hold(&first, allowed[0].iter().copied(), name);
        image.draw(after, &masks, &parts).unwrap();
        let second = image.pixels().unwrap();
        let either = (0..COUNT * COUNT).map(|n| allowed[usize::from(anew(n))][n]);
        hold(&second, either, name);
        let kept = |n: &usize| !anew(*n);
        assert!((0..COUNT * COUNT).filter(kept).all(|n| first[n] == second[n]));
        // Nothing at all to draw anew leaves all of it.
        image.draw(before, &masks, &[]).unwrap();
        assert_eq!(image.pixels().unwrap(), second);
    });
}

/// A square of so many pixels' sides, whose mask has as many words.
fn square(masks: &mut Masks, side: i32) -> keptone_render::scene::Placed {
    let far = f64::from(side);
    let mut outline = Outline::default();
    outline.move_to([0.0, 0.0]);
    for point in [[far, 0.0], [far, far], [0.0, far]] {
        outline.line_to(point);
    }
    outline.close();
    masks.keep(&outline.mask([0.0; 2], Stripes::None))
}

#[test]
fn a_device_takes_any_number_of_shapes_and_of_masks_and_one_store_after_another() {
    const RED: Colour = Colour([1.0, 0.0, 0.0, 1.0]);
    const GREEN: Colour = Colour([0.0, 1.0, 0.0, 1.0]);
    // A square of each pixel of the window, each of them a shape, in stripes of a pixel's width.
    let stripes = |scene: &mut Scene, colour: Colour, rows: i32| {
        for n in 0..SIZE * rows {
            let (x, y) = (n % SIZE, n / SIZE);
            scene.solid(
                Rect::new(x, y, x + 1, y + 1),
                if x % 2 == 0 { colour } else { Colour::CLEAR },
            );
        }
    };
    let shown = |pixels: &[u32], colours: [u32; 2]| {
        let wrong = |(n, pixel): &(usize, &u32)| **pixel != colours[n % COUNT % 2];
        let wrong = pixels.iter().enumerate().find(wrong);
        assert!(wrong.is_none(), "{wrong:x?}");
    };
    on_every_device(|device, name| {
        let (mut one, mut two) = (device.image(SIDE, SIDE).unwrap(), device.image(SIDE, SIDE).unwrap());
        // Few shapes, then many, then few again, by turns on two images.
        let mut masks = Masks::default();
        let mut few = Scene::new(WINDOW);
        let letter = square(&mut masks, 300);
        few.mask(letter, [0, 0], GREEN);
        let mut many = Scene::new(WINDOW);
        stripes(&mut many, RED, SIZE);
        // Somewhat more than what there is room for at first.
        let mut some = Scene::new(WINDOW);
        some.mask(letter, [0, 0], GREEN);
        stripes(&mut some, GREEN, 3);
        one.draw(few.shapes(), &masks, &[WINDOW]).unwrap();
        one.draw(some.shapes(), &masks, &[WINDOW]).unwrap();
        shown(&one.pixels().unwrap(), [0xff00_ff00; 2]);
        for _ in 0..2 {
            one.draw(few.shapes(), &masks, &[WINDOW]).unwrap();
            two.draw(many.shapes(), &masks, &[WINDOW]).unwrap();
            shown(&one.pixels().unwrap(), [0xff00_ff00; 2]);
            shown(&two.pixels().unwrap(), [0xffff_0000, 0xff00_0000]);
        }
        // More and more masks, each of 90000 words, past what the device has first taken room for, while the frames
        // before may still be drawn.
        for _ in 0..12 {
            let letter = square(&mut masks, 300);
            let mut scene = Scene::new(WINDOW);
            scene.mask(letter, [0, 0], RED);
            one.draw(scene.shapes(), &masks, &[WINDOW]).unwrap();
            two.draw(few.shapes(), &masks, &[WINDOW]).unwrap();
        }
        shown(&one.pixels().unwrap(), [0xffff_0000; 2]);
        shown(&two.pixels().unwrap(), [0xff00_ff00; 2]);
        // Another store, whose words are not the first one's, and the first one again.
        let mut others = Masks::default();
        let empty = others.keep(&Outline::default().mask([0.0; 2], Stripes::None));
        let half = square(&mut others, 150);
        let mut scene = Scene::new(WINDOW);
        scene.mask(empty, [0, 0], RED);
        scene.mask(half, [0, 0], RED);
        one.draw(scene.shapes(), &others, &[WINDOW]).unwrap();
        two.draw(few.shapes(), &masks, &[WINDOW]).unwrap();
        let pixels = one.pixels().unwrap();
        let inside = |n: usize| n % COUNT < 150 && n / COUNT < 150;
        let right = |(n, pixel): (usize, &u32)| (*pixel == 0xffff_0000) == inside(n);
        assert!(pixels.iter().enumerate().all(right), "{name}");
        shown(&two.pixels().unwrap(), [0xff00_ff00; 2]);
        // A frame that nobody waits for before its image and then its device go.
        one.draw(many.shapes(), &masks, &[WINDOW]).unwrap();
    });
}

#[test]
fn a_failure_says_what_it_is_of() {
    use keptone_render::gpu::Failure;
    assert_eq!(Failure::Absent("Vulkan").to_string(), "the system has no Vulkan");
    assert_eq!(
        Failure::Refused("vkCreateDevice", -9).to_string(),
        "vkCreateDevice failed with -9"
    );
    if let Ok(system) = System::new() {
        let none = system.open(system.processors().len());
        assert!(matches!(none, Err(Failure::Absent(_))));
    }
    // Images of no pixels, and of more than any device has in a row.
    on_every_device(|device, _| {
        for (width, height) in [(0, 10), (10, 0), (1 << 24, 1), (1, 1 << 24)] {
            assert!(matches!(device.image(width, height), Err(Failure::Absent(_))));
        }
    });
}

#[test]
fn hardware_goes_before_programs_that_stand_for_it() {
    let Ok(system) = System::new() else {
        assert!(devices(true).is_err());
        return;
    };
    let named = |software: bool| {
        let processors = system.processors().iter();
        processors
            .filter(|processor| processor.is_software() == software)
            .map(|processor| processor.name().to_owned())
            .collect::<Vec<_>>()
    };
    let given = |with_software: bool| {
        let devices = devices(with_software).unwrap();
        devices
            .map(|(name, device)| {
                assert!(device.is_ok(), "{name}");
                name
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(given(false), named(false));
    assert_eq!(given(true), [named(false), named(true)].concat());
}

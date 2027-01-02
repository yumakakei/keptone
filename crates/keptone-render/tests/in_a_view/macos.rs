// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The tests of what Metal draws on a view.

use crate::cocoa::{Host, children, pixels, pump, resize, until};
use keptone_platform::{Event, Window};
use keptone_render::colour::Colour;
use keptone_render::gpu::Shown;
use keptone_render::metal::{Device, Metal, Surface};
use keptone_render::scene::{Masks, Rect, Scene};
use std::time::Instant;

/// Every test by its name.
macro_rules! all {
    ($($name:ident),* $(,)?) => {
        pub const ALL: &[(&str, fn())] = &[$((stringify!($name), $name)),*];
    };
}

all! {
    a_view_shows_each_frame_that_changes_it,
    a_view_shows_the_processors_picture_where_metal_draws_no_longer,
}

/// A colour for each quarter of a view, by sRGB's codes.
const COLOURS: [[[u8; 3]; 4]; 2] = [
    [
        [0xe0, 0x20, 0x10],
        [0x10, 0xc0, 0x30],
        [0x20, 0x40, 0xe0],
        [0xf0, 0xe0, 0xa0],
    ],
    [
        [0x30, 0x30, 0x30],
        [0xd0, 0x40, 0xb0],
        [0xe0, 0x20, 0x10],
        [0x20, 0xb0, 0xc0],
    ],
];

/// Runs a test on every graphics processor, of which every Mac has one.
fn on_every_device(test: impl Fn(&Device)) {
    let system = Metal::new().unwrap();
    assert!(!system.processors().is_empty());
    for (place, processor) in system.processors().iter().enumerate() {
        let begin = Instant::now();
        let device = system.open(place).unwrap();
        println!("{}, open after {:?}", processor.name(), begin.elapsed());
        test(&device);
    }
}

fn scene(colours: &[[u8; 3]; 4], sides: [u32; 2]) -> Scene {
    let [wide, high] = sides.map(|side| i32::try_from(side).unwrap());
    let mut scene = Scene::new(Rect::new(0, 0, wide, high));
    let quarters = [
        [0, 0, wide / 2, high / 2],
        [wide / 2, 0, wide, high / 2],
        [0, high / 2, wide / 2, high],
        [wide / 2, high / 2, wide, high],
    ];
    for (colour, [left, top, right, bottom]) in colours.iter().zip(quarters) {
        scene.solid(Rect::new(left, top, right, bottom), Colour::of_srgb(*colour, 1.0));
    }
    scene
}

fn code([red, green, blue]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0xff, red, green, blue])
}

/// Places in the middle of each quarter of a view of so many points that lies at a window's lower left corner, which
/// has so many above it, and on both sides of where they meet.
fn places(colours: &[[u8; 3]; 4], [wide, high]: [f64; 2], above: f64) -> Vec<([f64; 2], u32)> {
    let parts = [0.25, 0.75, 0.499, 0.501];
    let place = |across: usize, down: usize| {
        let quarter = across % 2 + 2 * (down % 2);
        let place = [parts[across] * wide, parts[down].mul_add(high, above)];
        (place, code(colours[quarter]))
    };
    let both = |n: usize| [place(n % 2, n / 2), place(n % 2 + 2, n / 2 + 2)];
    (0..4).flat_map(both).collect()
}

fn draw(surface: &mut Surface, window: &mut Window, scene: &Scene, sides: [u32; 2]) -> Shown {
    let ask = || window.ask();
    surface.draw(scene.shapes(), &Masks::default(), sides, ask).unwrap()
}

fn a_view_shows_each_frame_that_changes_it() {
    on_every_device(|device| {
        let host = Host::new([60, 40]);
        let scale = host.scale();
        let mut window = host.within([60, 40])().unwrap();
        let mut surface = device.surface(&window).unwrap();
        let sides = window.size();
        let [first, second] = COLOURS.each_ref().map(|colours| scene(colours, sides));
        // The main thread has yet to hear that somebody draws there.
        assert_eq!(draw(&mut surface, &mut window, &first, sides), Shown::Later);
        until(|| draw(&mut surface, &mut window, &first, sides) == Shown::Drawn);
        assert_eq!(draw(&mut surface, &mut window, &first, sides), Shown::Same);
        host.shows(&places(&COLOURS[0], [60.0, 40.0], 0.0));
        until(|| draw(&mut surface, &mut window, &second, sides) == Shown::Drawn);
        host.shows(&places(&COLOURS[1], [60.0, 40.0], 0.0));
        // One that is lost is drawn again, the same as it is.
        surface.forget();
        until(|| draw(&mut surface, &mut window, &second, sides) == Shown::Drawn);
        // Many, each as the display has taken the last.
        for n in 0..30 {
            let scene = [&first, &second][n % 2];
            until(|| draw(&mut surface, &mut window, scene, sides) != Shown::Later);
        }
        // The view has another size: a frame of the one before finds no image, and one of its own does.
        let mut heard = Vec::new();
        window.events(&mut heard);
        resize(host.only(), [60.0, 30.0]);
        assert_eq!(draw(&mut surface, &mut window, &first, sides), Shown::Later);
        let sides = pixels([60.0, 30.0], scale);
        heard.clear();
        until(|| {
            window.events(&mut heard);
            heard.contains(&Event::Resized(sides))
        });
        let first = scene(&COLOURS[0], sides);
        until(|| draw(&mut surface, &mut window, &first, sides) == Shown::Drawn);
        host.shows(&places(&COLOURS[0], [60.0, 30.0], 10.0));
    });
}

fn a_view_shows_the_processors_picture_where_metal_draws_no_longer() {
    on_every_device(|device| {
        let host = Host::new([60, 40]);
        let mut window = host.within([60, 40])().unwrap();
        let sides = window.size();
        let count = sides.map(|side| usize::try_from(side).unwrap()).into_iter().product();
        let plain = |colour: [u8; 3]| [([10.0, 10.0], code(colour)), ([50.0, 30.0], code(colour))];
        let [below, other] = [[0x90, 0x60, 0x20], [0x20, 0x60, 0x90]];
        assert!(window.show(&vec![code(below); count], sides, &[]));
        host.shows(&plain(below));
        let first = scene(&COLOURS[0], sides);
        // Twice, as one goes and another comes at once.
        for _ in 0..2 {
            let mut surface = device.surface(&window).unwrap();
            until(|| draw(&mut surface, &mut window, &first, sides) == Shown::Drawn);
            host.shows(&places(&COLOURS[0], [60.0, 40.0], 0.0));
            drop(surface);
        }
        host.shows(&plain(below));
        assert!(window.show(&vec![code(other); count], sides, &[]));
        host.shows(&plain(other));
        // What a surface asks for last comes to nothing where its view has gone.
        let surface = device.surface(&window).unwrap();
        let owner = window.owner();
        drop(surface);
        drop(window);
        drop(owner);
        assert_eq!(children(host.view()), []);
        for _ in 0..5 {
            pump();
        }
    });
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Vulkan's drawing on windows (docs/DESIGN.md §8.3), on a server without a screen
//! ([`host`]): what the window shows against what the same device draws off the
//! screen.
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/compositor/mod.rs"]
mod compositor;
#[path = "common/frames.rs"]
mod frames;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod host;
#[path = "common/random.rs"]
mod random;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "common/scenes.rs"]
mod scenes;

use compositor::{ALL, Compositor, Say};
use frames::{lights, returning, squares};
use host::{Host, hear, number};
use keptone_platform::{Event, Window};
use keptone_render::colour::Colour;
use keptone_render::gpu::Shown;
use keptone_render::scene::{Masks, Rect, Scene};
use keptone_render::vulkan::{Device, Vulkan};
use random::Random;
use scenes::{SIZE, scene};
use std::ffi::CString;

/// Runs a test on every graphics processor that draws on this server's windows, one at the least, each with a host of
/// its own.
fn on_every_device(test: impl Fn(&Host, &Device, &str)) {
    if Host::new([10, 10]).is_none() {
        return;
    }
    let vulkan = Vulkan::new().unwrap();
    let mut some = false;
    for (place, processor) in vulkan.processors().iter().enumerate() {
        let host = Host::new([500, 400]).unwrap();
        let device = vulkan.open(place).unwrap();
        let window = Window::within_x11(Some(&host.display), host.window, [9, 9]).unwrap();
        if let Err(failure) = device.surface(&window) {
            eprintln!("{}: {failure}", processor.name());
        } else {
            test(&host, &device, processor.name());
            some = true;
        }
    }
    assert!(some, "nothing draws on this server's windows");
    if let Some(file) = std::env::var_os("VK_LAYER_LOG_FILENAME") {
        let said = std::fs::read_to_string(file).unwrap_or_default();
        assert!(!said.contains("Validation Error"), "{said}");
    }
}

#[test]
fn a_window_shows_each_frame_and_is_drawn_where_that_changes_it() {
    let mut random = Random(0x7769_6e64);
    let mut masks = Masks::default();
    let window_ = Rect::new(0, 0, SIZE, SIZE);
    let scenes: Vec<Scene> = (0..3).map(|_| scene(&mut random, &mut masks)).collect();
    on_every_device(|host, device, name| {
        let mut window = Window::within_x11(Some(&host.display), host.window, [300, 300]).unwrap();
        let own = number(&window);
        hear(&mut window, |heard| heard.contains(&Event::Lost));
        let mut surface = device.surface(&window).unwrap();
        let mut image = device.image(300, 300).unwrap();
        let mut asked = 0;
        for turn in 0..7 {
            // One of three, and by turns a shape more on it: what an image of the window lacks is two frames old and more.
            let mut shapes = scenes[turn / 3].shapes().to_vec();
            shapes.extend(scenes[2].shapes()[1..].iter().take(turn % 3).copied());
            image.draw(&shapes, &masks, &[window_]).unwrap();
            let right = image.pixels().unwrap();
            let mut draw = |asked: &mut u32| surface.draw(&shapes, &masks, [300, 300], || *asked += 1).unwrap();
            assert_eq!(draw(&mut asked), Shown::Drawn, "{name}, {turn}");
            assert_eq!(draw(&mut asked), Shown::Same, "{name}, {turn}");
            // An image drawn in parts has been rounded in another order nowhere: each part is drawn from its ground up.
            host.wait_for(own, [300, 300], |x, y, pixel| pixel == right[300 * y + x]);
        }
        assert_eq!(asked, 7);
        for n in 1..=14 {
            let squares = squares(n);
            image.draw(squares.shapes(), &masks, &[window_]).unwrap();
            let right = image.pixels().unwrap();
            let drawn = surface.draw(squares.shapes(), &masks, [300, 300], || ());
            assert_eq!(drawn.unwrap(), Shown::Drawn, "{name}, {n}");
            host.wait_for(own, [300, 300], |x, y, pixel| pixel == right[300 * y + x]);
        }
        // A tile that shows by turns what it did some frames ago, as many as there may be images, while others change: an
        // image that has been shown before lacks nothing there, and the window does.
        for (n, [across, down]) in returning().into_iter().enumerate() {
            let scene = lights(across, down);
            image.draw(scene.shapes(), &masks, &[window_]).unwrap();
            let right = image.pixels().unwrap();
            let drawn = surface.draw(scene.shapes(), &masks, [300, 300], || ());
            assert_eq!(drawn.unwrap(), Shown::Drawn, "{name}, {n}");
            host.wait_for(own, [300, 300], |x, y, pixel| pixel == right[300 * y + x]);
        }
        // Another size, of which the picture is another one.
        window.resize([420, 210]);
        hear(&mut window, |heard| heard.contains(&Event::Resized([420, 210])));
        let mut wide = Scene::new(Rect::new(0, 0, 420, 210));
        wide.solid(Rect::new(0, 0, 420, 210), scenes::colour(&mut Random(5)));
        wide.solid(Rect::new(400, 200, 420, 210), scenes::colour(&mut Random(6)));
        let mut image = device.image(420, 210).unwrap();
        image.draw(wide.shapes(), &masks, &[]).unwrap();
        let right = image.pixels().unwrap();
        while surface.draw(wide.shapes(), &masks, [420, 210], || ()).unwrap() != Shown::Same {}
        host.wait_for(own, [420, 210], |x, y, pixel| pixel == right[420 * y + x]);
        // What the window showed is lost, and is drawn again.
        surface.forget();
        assert_eq!(
            surface.draw(wide.shapes(), &masks, [420, 210], || ()).unwrap(),
            Shown::Drawn
        );
    });
}

#[test]
fn windows_come_and_go_and_each_shows_what_is_drawn() {
    // One after another on the same device, whose driver keeps what it knows of the server for all of them.
    on_every_device(|host, device, name| {
        for n in 0..12 {
            let mut window = Window::within_x11(Some(&host.display), host.window, [40, 30]).unwrap();
            let own = number(&window);
            hear(&mut window, |heard| heard.contains(&Event::Lost));
            let mut surface = device.surface(&window).unwrap();
            let mut scene = Scene::new(Rect::new(0, 0, 40, 30));
            scene.solid(Rect::new(0, 0, 40, 30), Colour::of_srgb([20 * n, 7, 9], 1.0));
            let drawn = surface.draw(scene.shapes(), &Masks::default(), [40, 30], || ());
            assert_eq!(drawn.unwrap(), Shown::Drawn, "{name}, {n}");
            let right = 0xff00_0709 | (20 * u32::from(n)) << 16;
            host.wait_for(own, [40, 30], |_, _, pixel| pixel == right);
        }
    });
}

#[test]
fn a_window_that_goes_fails_nobody() {
    on_every_device(|host, device, _| {
        let mut window = Window::within_x11(Some(&host.display), host.window, [200, 100]).unwrap();
        hear(&mut window, |heard| heard.contains(&Event::Lost));
        let mut surface = device.surface(&window).unwrap();
        let mut frame = |n: i32| {
            let mut scene = Scene::new(Rect::new(0, 0, 200, 100));
            scene.solid(Rect::new(0, 0, 200, n), scenes::colour(&mut Random(1)));
            surface.draw(scene.shapes(), &Masks::default(), [200, 100], || ())
        };
        assert_eq!(frame(5).unwrap(), Shown::Drawn);
        host.close();
        hear(&mut window, |heard| heard.contains(&Event::Closed));
        // Whatever becomes of the frames, the device is not lost, and nobody waits for ever.
        for n in 6..20 {
            assert!(frame(n).is_ok());
        }
        // The window's own goes before the surface that draws on it.
        drop(window);
        assert!(frame(30).is_ok());
    });
}

#[test]
fn a_window_of_waylands_shows_each_frame() {
    let mut random = Random(0x7761_796c);
    let mut masks = Masks::default();
    let scenes: Vec<Scene> = (0..3).map(|_| scene(&mut random, &mut masks)).collect();
    let vulkan = match Vulkan::new() {
        Ok(vulkan) => vulkan,
        Err(failure) => {
            assert!(std::env::var_os("KEPTONE_VULKAN").is_none(), "{failure}");
            return;
        }
    };
    // The tests' compositor takes pictures in memory that both processes see, which a program that runs on the
    // processor draws.
    for (place, processor) in vulkan.processors().iter().enumerate() {
        if !processor.is_software() {
            continue;
        }
        let compositor = Compositor::new(ALL);
        let device = vulkan.open(place).unwrap();
        let mut window = Window::on_wayland(Some(&compositor.socket), "", [300, 300]).unwrap();
        let mut surface = device.surface(&window).unwrap();
        let mut image = device.image(300, 300).unwrap();
        for (n, scene) in (1..).zip(scenes.iter().chain(&scenes[..2])) {
            image
                .draw(scene.shapes(), &masks, &[Rect::new(0, 0, 300, 300)])
                .unwrap();
            let right = image.pixels().unwrap();
            let drawn = surface
                .draw(scene.shapes(), &masks, [300, 300], || window.ask())
                .unwrap();
            assert_eq!(drawn, Shown::Drawn);
            assert_eq!(
                surface.draw(scene.shapes(), &masks, [300, 300], || panic!()).unwrap(),
                Shown::Same
            );
            hear(&mut window, |heard| heard == [Event::Due]);
            compositor.wait_for("a frame", |seen| seen.shown.count == n);
            compositor.look(|seen| {
                assert!(seen.shown.pixels == right && seen.shown.size == [300, 300]);
                assert!(seen.shown.screen == right, "a part is not told");
                assert_ne!(seen.shown.changed, [[0; 4]; 0]);
            });
        }
        let returning = returning().into_iter().map(|[first, second]| lights(first, second));
        let frames = (1..=14).map(squares).chain(returning);
        for (count, scene) in (6..).zip(frames) {
            image
                .draw(scene.shapes(), &masks, &[Rect::new(0, 0, 300, 300)])
                .unwrap();
            let right = image.pixels().unwrap();
            let drawn = surface.draw(scene.shapes(), &masks, [300, 300], || window.ask());
            assert_eq!(drawn.unwrap(), Shown::Drawn);
            hear(&mut window, |heard| heard == [Event::Due]);
            compositor.wait_for("a frame", |seen| seen.shown.count == count);
            compositor.look(|seen| {
                assert!(seen.shown.pixels == right, "{count}");
                assert!(seen.shown.screen == right, "{count}: a part is not told");
            });
        }
        let before = compositor.look(|seen| seen.shown.count);
        // An image that has shown one of them takes the next one, which differs in a corner, there alone: in the one tile
        // of 64 pixels that has it.
        let mut parts = Vec::new();
        for n in 0..16 {
            let mut scene = Scene::new(Rect::new(0, 0, 300, 300));
            scene.solid(Rect::new(0, 0, 300, 300), Colour([0.5, 0.5, 0.5, 1.0]));
            scene.solid(Rect::new(10, 130, 20, 140), scenes::colour(&mut Random(n)));
            let drawn = surface.draw(scene.shapes(), &masks, [300, 300], || window.ask());
            assert_eq!(drawn.unwrap(), Shown::Drawn);
            hear(&mut window, |heard| heard == [Event::Due]);
            let count = before + 1 + u32::try_from(n).unwrap();
            compositor.wait_for("a frame", |seen| seen.shown.count == count);
            parts.push(compositor.look(|seen| seen.shown.changed.clone()));
        }
        let small = parts.iter().filter(|parts| **parts == [[0, 128, 64, 64]]).count();
        assert!(small >= 8, "{parts:?}");
        // One and a half pixels for each of the desktop's units.
        compositor.say(Say::Scale(180));
        hear(&mut window, |heard| heard.contains(&Event::Resized([450, 450])));
        let drawn = surface
            .draw(scenes[0].shapes(), &masks, [450, 450], || window.ask())
            .unwrap();
        assert_eq!(drawn, Shown::Drawn);
        compositor.wait_for("a larger frame", |seen| {
            seen.shown.size == [450, 450] && seen.shown.destination == Some([300, 300])
        });
        // The window goes before what draws on it.
        drop(window);
        drop(surface);
        compositor.wait_for("the window's end", |seen| seen.gone);
    }
}

#[test]
fn a_compositor_of_others_shows_frames() {
    // One that ends the connection of whoever does what the protocol forbids.
    let Some(socket) = std::env::var_os("KEPTONE_WAYLAND") else {
        eprintln!("no compositor to test: KEPTONE_WAYLAND names none");
        return;
    };
    let socket = CString::new(socket.into_encoded_bytes()).unwrap();
    let vulkan = Vulkan::new().unwrap();
    let mut some = false;
    for (place, processor) in vulkan.processors().iter().enumerate() {
        let device = vulkan.open(place).unwrap();
        let mut window = Window::on_wayland(Some(&socket), "", [300, 200]).unwrap();
        let mut surface = match device.surface(&window) {
            Ok(surface) => surface,
            Err(failure) => {
                eprintln!("{}: {failure}", processor.name());
                continue;
            }
        };
        some = true;
        let mut all = Vec::new();
        for n in 0..8 {
            if n == 4 {
                window.resize([400, 250]);
                all.extend(hear(&mut window, |heard| {
                    heard.iter().any(|event| matches!(event, Event::Resized(_)))
                }));
            }
            let size = window.size();
            let [wide, high] = size.map(|side| i32::try_from(side).unwrap());
            let mut scene = Scene::new(Rect::new(0, 0, wide, high));
            scene.solid(Rect::new(0, 0, 20 * n + 10, high), scenes::colour(&mut Random(1)));
            let drawn = surface.draw(scene.shapes(), &Masks::default(), size, || window.ask());
            assert_eq!(drawn.unwrap(), Shown::Drawn, "{}, {n}", processor.name());
            all.extend(hear(&mut window, |heard| heard.contains(&Event::Due)));
        }
        assert!(!all.contains(&Event::Closed), "{}", processor.name());
    }
    assert!(some, "nothing draws on this compositor's windows");
}

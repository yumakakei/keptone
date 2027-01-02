// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Direct3D 12's drawing on windows (docs/DESIGN.md §8.3), in a host's of the tests'
//! ([`desktop`]): what the window shows against what the same device draws off the
//! screen, by its image and, where the system gives that, by the screen.
#![cfg(windows)]

#[path = "../../keptone-platform/tests/desktop/mod.rs"]
mod desktop;
#[path = "common/frames.rs"]
mod frames;
#[path = "common/random.rs"]
mod random;
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "common/scenes.rs"]
mod scenes;

use desktop::{Host, Number, hear, is_seen, is_wine, pump};
use frames::{lights, returning, squares};
use keptone_platform::{Event, Window};
use keptone_render::colour::Colour;
use keptone_render::d3d12::{Device, Direct3D, Surface};
use keptone_render::gpu::{Failure, Shown};
use keptone_render::scene::{Masks, Rect, Scene};
use random::Random;
use scenes::{SIZE, scene};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// When the screen shows a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    /// Nobody knows, as the system does not give what it shows.
    Hidden,
    /// Once the display has taken it.
    Shows,
    /// Once it has been given again, some times: Wine copies the frames of a window that lies within another one, at
    /// times before they are there.
    Lags,
}

impl Screen {
    fn of(host: &Host) -> Self {
        match (host.sees(), is_wine()) {
            (false, _) => Self::Hidden,
            (true, false) => Self::Shows,
            (true, true) => Self::Lags,
        }
    }
}

/// A window in the host's that a device draws on, and what it shows.
struct Shows<'a> {
    host: &'a Host,
    screen: Screen,
    own: Number,
    window: Window,
    surface: Surface,
    size: [u16; 2],
}

impl<'a> Shows<'a> {
    fn new(host: &'a Host, device: &Device, screen: Screen, size: [u16; 2]) -> Self {
        let mut window = Window::within(host.other(), size.map(u32::from)).unwrap();
        hear(&mut window, |heard| heard.contains(&Event::Lost));
        let surface = device.surface(&window).unwrap();
        // The window within it is seen from now on.
        hear(&mut window, |heard| heard.contains(&Event::Lost));
        Self {
            host,
            screen,
            own: host.children(host.window)[0],
            surface,
            window,
            size,
        }
    }

    /// Draws a frame, hears that the display has taken it, and holds what the window shows against pixels.
    fn draw(&mut self, scene: &Scene, masks: &Masks, right: &[u32]) {
        let size = self.size.map(u32::from);
        let window = &mut self.window;
        let mut asked = 0;
        let mut ask = || {
            asked += 1;
            window.ask();
        };
        let drawn = self.surface.draw(scene.shapes(), masks, size, &mut ask).unwrap();
        assert_eq!(drawn, Shown::Drawn);
        assert_eq!(asked, 1);
        // Nothing is drawn twice, nor asked for.
        let again = self.surface.draw(scene.shapes(), masks, size, || panic!()).unwrap();
        assert_eq!(again, Shown::Same);
        hear(&mut self.window, |heard| heard.contains(&Event::Due));
        let pixels = self.surface.pixels().unwrap().unwrap();
        assert!(pixels == right, "the image has something else");
        let is_right = match self.screen {
            Screen::Hidden => true,
            Screen::Shows => self.is_on_screen(right, Duration::from_secs(5)),
            Screen::Lags => (0..8).any(|_| {
                self.is_on_screen(right, Duration::from_millis(40)) || {
                    self.surface.forget();
                    let drawn = self.surface.draw(scene.shapes(), masks, size, || self.window.ask());
                    assert_eq!(drawn.unwrap(), Shown::Drawn);
                    hear(&mut self.window, |heard| heard.contains(&Event::Due));
                    false
                }
            }),
        };
        assert!(is_right, "the screen shows something else");
    }

    /// Whether the screen comes to show some pixels in the window's place within a time.
    fn is_on_screen(&self, pixels: &[u32], time: Duration) -> bool {
        let begin = Instant::now();
        while self.host.seen(self.own, self.size).unwrap() != pixels {
            if begin.elapsed() > time {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Takes another size over that the window has been given.
    fn resized(&mut self, size: [u16; 2]) {
        let event = Event::Resized(size.map(u32::from));
        hear(&mut self.window, |heard| heard.contains(&event));
        self.size = size;
    }
}

/// A frame of 40 by 30 pixels of one colour, and these pixels.
fn plain([red, green, blue]: [u8; 3]) -> (Scene, Vec<u32>) {
    let mut scene = Scene::new(Rect::new(0, 0, 40, 30));
    scene.solid(Rect::new(0, 0, 40, 30), Colour::of_srgb([red, green, blue], 1.0));
    (scene, vec![u32::from_be_bytes([0xff, red, green, blue]); 1200])
}

/// Runs a test on every graphics processor that the system has, one at the least, each with a host of its own and with
/// the screen to itself.
fn on_every_device(test: impl Fn(&Host, &Device, Screen)) {
    static ALONE: Mutex<()> = Mutex::new(());
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let system = Direct3D::new().unwrap();
    assert!(!system.processors().is_empty());
    for (place, processor) in system.processors().iter().enumerate() {
        let host = Host::new([500, 400]).unwrap();
        let device = system.open(place).unwrap();
        let screen = Screen::of(&host);
        println!("{}, screen: {screen:?}", processor.name());
        test(&host, &device, screen);
    }
}

#[test]
fn a_window_shows_each_frame_and_is_drawn_where_that_changes_it() {
    const WINDOW: Rect = Rect::new(0, 0, SIZE, SIZE);
    let mut random = Random(0x6368_6169);
    let mut masks = Masks::default();
    let scenes: Vec<Scene> = (0..3).map(|_| scene(&mut random, &mut masks)).collect();
    on_every_device(|host, device, screen| {
        let mut shows = Shows::new(host, device, screen, [300, 300]);
        assert!(shows.surface.pixels().unwrap().is_none());
        let mut image = device.image(300, 300).unwrap();
        let returning = returning().into_iter().map(|[first, second]| lights(first, second));
        let more: Vec<Scene> = (1..=14).map(squares).chain(returning).collect();
        for scene in scenes.iter().chain(&scenes[..2]).chain(&more) {
            image.draw(scene.shapes(), &masks, &[WINDOW]).unwrap();
            shows.draw(scene, &masks, &image.pixels().unwrap());
        }
        // What the window showed is lost, and is drawn again.
        let scene = lights(1, 2);
        image.draw(scene.shapes(), &masks, &[WINDOW]).unwrap();
        let right = image.pixels().unwrap();
        shows.draw(&scene, &masks, &right);
        shows.surface.forget();
        shows.draw(&scene, &masks, &right);
        // Other sizes, whoever gives them; one of them comes back, with the frames that it had, of which the images have
        // nothing any more.
        let sizes = [[420, 210], [31, 9], [1, 1], [1, 70], [300, 301], [31, 9], [300, 301]];
        for (n, size) in sizes.into_iter().enumerate() {
            let pixels = size.map(u32::from);
            if n % 2 == 0 {
                shows.window.resize(pixels);
            } else {
                host.resize(shows.own, size);
            }
            shows.resized(size);
            let [wide, high] = size.map(i32::from);
            let mut image = device.image(pixels[0], pixels[1]).unwrap();
            // Each of the images has the first of the frames at the beginning, and at the end.
            let seeds: &[u64] = if n == 5 { &[8] } else { &[5, 5, 5, 6, 7, 5, 5, 5] };
            for seed in seeds {
                let mut scene = Scene::new(Rect::new(0, 0, wide, high));
                scene.solid(Rect::new(0, 0, wide, high), scenes::colour(&mut Random(*seed)));
                scene.solid(
                    Rect::new(wide - 1, high - 1, wide, high),
                    scenes::colour(&mut Random(seed + 9)),
                );
                shows.surface.forget();
                image
                    .draw(scene.shapes(), &masks, &[Rect::new(0, 0, wide, high)])
                    .unwrap();
                shows.draw(&scene, &masks, &image.pixels().unwrap());
            }
            // Others are likely to have the memory of the images that have gone, and to leave something else there.
            let others = [(); 3].map(|()| device.image(300, 301).unwrap());
            for mut other in others {
                other.draw(squares(14).shapes(), &masks, &[]).unwrap();
            }
        }
    });
}

#[test]
fn a_frame_is_drawn_once_the_display_has_taken_the_last_one() {
    on_every_device(|host, device, screen| {
        let mut shows = Shows::new(host, device, screen, [40, 30]);
        let (begin, mut drawn, mut later) = (Instant::now(), 0, 0);
        for n in 0..200 {
            let (scene, _) = plain([n, 7, 9]);
            match shows.surface.draw(scene.shapes(), &Masks::default(), [40, 30], || ()) {
                Ok(Shown::Drawn) => drawn += 1,
                Ok(Shown::Later) => later += 1,
                other => panic!("{other:?}"),
            }
        }
        // No display shows a thousand of them in a second.
        let most = begin.elapsed().as_millis() + 3;
        assert!(drawn >= 1 && later >= 1 && drawn <= most, "{drawn} drawn, {later} not");
    });
}

#[test]
fn windows_come_and_go_and_each_shows_what_is_drawn() {
    on_every_device(|host, device, screen| {
        for n in 0..12 {
            let mut shows = Shows::new(host, device, screen, [40, 30]);
            for blue in [9, 200] {
                let (scene, right) = plain([20 * n, 7, blue]);
                shows.draw(&scene, &Masks::default(), &right);
            }
            let Shows {
                own,
                mut window,
                surface,
                ..
            } = shows;
            let within = host.children(own)[0];
            assert!(is_seen(within));
            if n % 2 == 0 {
                // The processor's drawing is seen from then on.
                drop(surface);
                pump();
                assert!(!is_seen(within));
                assert!(window.show(&[0xff20_4060; 1200], [40, 30], &[[0, 0, 40, 30]]));
                host.wait_for(own, [40, 30], |_, _, pixel| pixel == 0xff20_4060);
            }
        }
    });
}

#[test]
fn a_window_that_goes_fails_nobody() {
    on_every_device(|host, device, screen| {
        let mut shows = Shows::new(host, device, screen, [200, 100]);
        let surface = &mut shows.surface;
        let mut frame = |n: i32, size: [u32; 2]| {
            let mut scene = Scene::new(Rect::new(0, 0, 200, 100));
            scene.solid(Rect::new(0, 0, 200, n), scenes::colour(&mut Random(1)));
            surface.draw(scene.shapes(), &Masks::default(), size, || ())
        };
        assert_eq!(frame(5, [200, 100]).unwrap(), Shown::Drawn);
        // No image is so large.
        assert_eq!(frame(5, [200, 100_000]).unwrap(), Shown::Gone);
        host.close();
        for n in 6..20 {
            assert_eq!(frame(n, [200, 100]).unwrap(), Shown::Gone);
        }
        let none = device.surface(&shows.window);
        assert!(matches!(none, Err(Failure::Absent(_))));
        // The window's own goes before the surface that draws on it.
        let Shows {
            window, mut surface, ..
        } = shows;
        drop(window);
        let (scene, _) = plain([1, 2, 3]);
        let last = surface.draw(scene.shapes(), &Masks::default(), [40, 30], || ());
        assert_eq!(last.unwrap(), Shown::Gone);
    });
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Editors within a host's windows, on Windows and on X11, by the tests' own host: that they are there and gone
//! as the host is told so, show what they are to show, and that no two threads wait for each other.
#![cfg(any(target_os = "linux", windows))]

#[cfg(target_os = "linux")]
#[allow(dead_code, reason = "each test takes a part of it")]
#[path = "../../keptone-platform/tests/host/mod.rs"]
mod host;
#[cfg(windows)]
#[path = "../../keptone-platform/tests/desktop/mod.rs"]
mod host;
mod shows;

use host::Host;
use keptone_platform::{Event, Key, Modifiers};
use keptone_render::gpu::devices;
use keptone_ui::thread::{Editor, Place, Renderer};
use shows::{DRAWINGS, Shows, State, drawing};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The thread that draws is the process' one.
static ALONE: Mutex<()> = Mutex::new(());

fn coloured(colour: u8) -> Arc<Mutex<State>> {
    Arc::new(Mutex::new(State {
        colour,
        ..State::default()
    }))
}

#[test]
fn an_editor_lies_in_a_hosts_window() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([200, 150]) else { return };
    let devices = devices(true).into_iter().flatten();
    let names: Vec<String> = devices
        .filter_map(|(name, device)| device.is_ok().then_some(name))
        .collect();
    for renderer in DRAWINGS {
        let state = coloured(50);
        let content = Box::new(Shows(Arc::clone(&state)));
        let editor = Editor::open(
            host.within([60, 40]),
            content,
            drawing(renderer),
            Place::default(),
            || (),
        )
        .unwrap();
        // The host finds it there at once.
        let children = host.children(host.window);
        let [own] = children.as_slice() else {
            panic!("{children:?}")
        };
        let own = *own;
        let shows = |colour: u32, size: [u16; 2]| {
            let ground = 0xff00_0709 | colour << 16;
            host.wait_for(own, size, |x, y, pixel| pixel == ground || x < 16 && y < 24);
        };
        shows(50, [60, 40]);
        // By a graphics processor where one is asked for and the system has any.
        let by = state.lock().unwrap().drawn_by.clone();
        let is_graphics = renderer == Renderer::Graphics && !names.is_empty();
        assert_eq!(names.contains(&by), is_graphics, "{by}");
        let mut changes = state.lock().unwrap();
        changes.colour = 70;
        changes.wake();
        drop(changes);
        shows(70, [60, 40]);
        editor.resize([130, 90]);
        let begin = Instant::now();
        while state.lock().unwrap().size != [130, 90] {
            host::pump();
            assert!(begin.elapsed() < Duration::from_secs(5));
        }
        shows(70, [130, 90]);
        // What the window has lost is drawn again.
        host.spoil(own, [100, 80]);
        shows(70, [130, 90]);
        drop(editor);
        assert_eq!(Arc::strong_count(&state), 1);
        // The window has gone before the host is told that the editor has.
        assert_eq!(host.children(host.window), []);
    }
}

#[test]
fn an_editor_has_the_keyboard_while_its_content_takes_it() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([200, 150]) else { return };
    host.take_focus();
    let state = coloured(50);
    let content = Box::new(Shows(Arc::clone(&state)));
    let editor = Editor::open(
        host.within([60, 40]),
        content,
        drawing(Renderer::Processor),
        Place::default(),
        || (),
    )
    .unwrap();
    let own = host.children(host.window)[0];
    let until = |is_so: &dyn Fn() -> bool| {
        let begin = Instant::now();
        while !is_so() {
            host::pump();
            assert!(
                begin.elapsed() < Duration::from_secs(5),
                "{:?}",
                state.lock().unwrap().typed()
            );
        }
    };
    for _ in 0..2 {
        // From a frame on in which it says so, and until it has heard something after which it does so no longer, for
        // which nothing is drawn.
        let mut changes = state.lock().unwrap();
        changes.heard.clear();
        changes.types = true;
        changes.wake();
        drop(changes);
        until(&|| host.focus() == own);
        if !host.write("5\n") {
            return;
        }
        until(&|| host.focus() == host.window);
        let told = [
            Event::Focused(true),
            Event::Written('5'),
            Event::Key(Key::Enter, Modifiers::default()),
            Event::Focused(false),
        ];
        until(&|| state.lock().unwrap().typed().len() >= told.len());
        assert_eq!(state.lock().unwrap().typed(), told);
    }
    // What the user copies there goes to the system's clipboard, and what is pasted comes from that.
    let mut changes = state.lock().unwrap();
    (changes.copies, changes.types) = ("音色 1,\n2".into(), true);
    changes.wake();
    drop(changes);
    until(&|| host.focus() == own);
    host.write("12");
    until(&|| state.lock().unwrap().pasted.is_some());
    let pasted = state.lock().unwrap().pasted.take();
    let (text, frames) = pasted.unwrap();
    assert_eq!(text, "音色 1,\n2");
    // And is drawn.
    until(&|| state.lock().unwrap().asked.len() > frames);
    drop(editor);
}

#[test]
fn an_editor_goes_with_its_hosts_window() {
    let _alone = ALONE.lock();
    let Some(host) = Host::new([200, 150]) else { return };
    let state = coloured(50);
    let (sent, closed) = channel();
    let content = Box::new(Shows(Arc::clone(&state)));
    let tell = move || sent.send(()).unwrap();
    let editor = Editor::open(
        host.within([60, 40]),
        content,
        drawing(Renderer::Processor),
        Place::default(),
        tell,
    )
    .unwrap();
    assert_eq!(editor.size(), [60, 40]);
    host.close();
    closed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(editor.has_closed());
    // What is said to it then is said to nobody.
    editor.resize([50, 50]);
    editor.rescale(2.0);
    drop(editor);
    assert_eq!(Arc::strong_count(&state), 1);
    assert!(closed.try_recv().is_err());
}

#[cfg(windows)]
mod on_windows {
    use super::{ALONE, Host, Shows, coloured, drawing, host};
    use keptone_platform::{Event, Window};
    use keptone_render::gpu::{Device, Devices, Failure, Shown, Surface};
    use keptone_render::scene::{Masks, Shape};
    use keptone_ui::thread::{Drawing, Editor, Next, Place, Renderer};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn a_hosts_scale_goes_before_the_windows() {
        const RESCALED_WITHIN: u32 = 0x2e3;
        let _alone = ALONE.lock();
        let host = Host::new([200, 150]).unwrap();
        // The window's is 1, as the tests' program has said nothing of scales.
        for (said, own, later) in [(None, 1.0, 1.0), (Some(1.5), 1.5, 1.5)] {
            let state = coloured(50);
            let content = Box::new(Shows(Arc::clone(&state)));
            let drawing = drawing(Renderer::Processor);
            let place = Place {
                scale: said,
                ..Place::default()
            };
            let editor = Editor::open(host.within([60, 40]), content, drawing, place, || ()).unwrap();
            let is = |scale: f64| {
                let begin = Instant::now();
                while state.lock().unwrap().scale.to_bits() != scale.to_bits() {
                    host::pump();
                    assert!(begin.elapsed() < Duration::from_secs(5));
                }
            };
            is(own);
            // The next that it hears comes after what the window has heard, and so does the frame that has its size.
            let hears_and_draws = |size: [u32; 2]| {
                host::send(host.children(host.window)[0], RESCALED_WITHIN, 0, 0);
                editor.resize(size);
                let begin = Instant::now();
                while state.lock().unwrap().size != size {
                    host::pump();
                    assert!(begin.elapsed() < Duration::from_secs(5));
                }
                state.lock().unwrap().scale
            };
            assert_eq!(hears_and_draws([70, 40]).to_bits(), f64::to_bits(later));
            let heard = state.lock().unwrap().heard.contains(&Event::Rescaled(1.0));
            assert_eq!(heard, said.is_none());
            // From the host's first word on it is that one's.
            editor.rescale(2.0);
            is(2.0);
            assert_eq!(hears_and_draws([60, 40]).to_bits(), f64::to_bits(2.0));
        }
    }

    /// The window that the driver below has a word for.
    static WINDOW: AtomicUsize = AtomicUsize::new(0);

    /// A driver that asks something of the host's thread with everything that it does, as Microsoft's may, and waits for
    /// the answer.
    #[derive(Debug)]
    struct Asks;

    /// What it draws on, whose window stays as long as this.
    #[derive(Debug)]
    struct Drawn;

    fn ask() {
        let window = WINDOW.load(Ordering::Acquire);
        // Any thread's window answers this message by nothing.
        host::send(window, 0, 0, 0);
    }

    impl Device for Asks {
        fn surface(&self, _: &Window) -> Result<Box<dyn Surface>, Failure> {
            ask();
            Ok(Box::new(Drawn))
        }
    }

    impl Surface for Drawn {
        fn draw(&mut self, _: &[Shape], _: &Masks, _: [u32; 2], _: &mut dyn FnMut()) -> Result<Shown, Failure> {
            ask();
            Ok(Shown::Same)
        }

        fn forget(&mut self) {}
    }

    impl Drop for Asks {
        fn drop(&mut self) {
            ask();
        }
    }

    impl Drop for Drawn {
        fn drop(&mut self) {
            ask();
            assert!(host::has_child(WINDOW.load(Ordering::Acquire)));
        }
    }

    #[expect(clippy::unnecessary_wraps, reason = "as whoever asks for them has it")]
    fn one_that_asks(_: bool) -> Result<Devices, Failure> {
        let device: Box<dyn Device> = Box::new(Asks);
        Ok(Box::new(std::iter::once(("one".to_owned(), Ok(device)))))
    }

    #[test]
    fn a_host_s_thread_answers_while_it_waits() {
        static ENDED: AtomicBool = AtomicBool::new(false);
        let _alone = ALONE.lock();
        let host = Host::new([200, 150]).unwrap();
        WINDOW.store(host.window, Ordering::Release);
        // Two threads that wait for each other do so for ever.
        let watch = std::thread::spawn(|| {
            let begin = Instant::now();
            while !ENDED.load(Ordering::Acquire) {
                if begin.elapsed() > Duration::from_secs(20) {
                    eprintln!("the two threads wait for each other");
                    std::process::exit(1);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let drawing = Drawing {
            devices: one_that_asks,
            ..drawing(Renderer::Automatic)
        };
        for _ in 0..20 {
            // One draws all the time while another opens and both close.
            let states = [(); 2].map(|()| coloured(50));
            let editors = states.each_ref().map(|state| {
                state.lock().unwrap().next = Some(Next::Frame);
                let content = Box::new(Shows(Arc::clone(state)));
                Editor::open(host.within([60, 40]), content, drawing.clone(), Place::default(), || ()).unwrap()
            });
            let begin = Instant::now();
            while states[0].lock().unwrap().asked.len() < 2 {
                host::pump();
                assert!(begin.elapsed() < Duration::from_secs(5));
            }
            drop(editors);
            assert_eq!(host.children(host.window), []);
        }
        ENDED.store(true, Ordering::Release);
        watch.join().unwrap();
    }
}

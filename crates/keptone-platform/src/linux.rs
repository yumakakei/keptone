// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A window on Linux, whichever windowing system has it.

pub use crate::bus::Shade;
use crate::spare::{Spare, Spares};
use crate::wayland::Come;
use crate::{Bar, Composition, Event, Other, Part, System, Takes, wayland, x11};
use keptone_sys::wait::{Called, ready};
use std::cell::RefCell;
use std::convert::Infallible;
use std::ffi::{CStr, CString, OsString, c_void};
use std::os::fd::AsFd;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A window, which one thread at a time has to itself.
#[derive(Debug)]
pub struct Window(Kind);

#[derive(Debug)]
enum Kind {
    X11(Box<x11::Window>),
    Wayland(Box<wayland::Window>),
    /// One that waits for what the host's compositor has, or nothing where that has gone.
    Begun(Option<Box<wayland::Begun>>),
}

/// Whether a system has windows of a kind, of the two that there are here.
pub fn has(system: System, is_floating: bool) -> bool {
    match system {
        System::X11 => true,
        System::Wayland => is_floating,
        System::WaylandHost => !is_floating,
        System::Win32 | System::AppKit => false,
    }
}

/// The system that the process has been given, by its environment.
pub fn given(is_floating: bool) -> Option<System> {
    chosen(|name| std::env::var_os(name), is_floating)
}

/// By the names of an environment that say anything: Wayland before X11 for a floating window, and X11 before Wayland
/// where the host would have the editor in its own.
fn chosen(environment: impl Fn(&str) -> Option<OsString>, is_floating: bool) -> Option<System> {
    let says = |name: &str| environment(name).is_some_and(|value| !value.is_empty());
    let x11 = says("DISPLAY").then_some(System::X11);
    let wayland = says("WAYLAND_DISPLAY").then_some(System::Wayland);
    if is_floating { wayland.or(x11) } else { x11.or(wayland) }
}

/// The languages that the user would have the desktop speak, one rather than the next, by tags of locales such as `ja` or
/// `ja_JP.UTF-8`: none where nothing says any.
#[must_use]
pub fn languages() -> Vec<String> {
    spoken(|name| std::env::var(name).ok())
}

/// By the names of an environment, as gettext goes by them \[GETTEXT\]: those of `LANGUAGE` before the locale, but where
/// that is the one of no language.
fn spoken(environment: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let says = |name: &str| environment(name).filter(|value| !value.is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(says) else {
        return Vec::new();
    };
    if matches!(locale.split('.').next(), Some("C" | "POSIX")) {
        return Vec::new();
    }
    let first = says("LANGUAGE").unwrap_or_default();
    let every = first.split(':').chain([locale.as_str()]);
    every.filter(|one| !one.is_empty()).map(str::to_owned).collect()
}

/// The scale of a desktop on X11, which has one for all of its windows.
pub fn scale(system: System) -> Option<f64> {
    (system == System::X11).then(|| scale_on_x11(None).unwrap_or(1.0))
}

/// None, as X11 has no other one for each display.
pub const fn scale_at(_: Other) -> Option<f64> {
    None
}

/// What would have a window's own thread do something, which none has here.
#[derive(Debug, Clone)]
pub struct Attendant(Infallible);

impl Attendant {
    /// Asks for it.
    pub fn call(&self) {
        match self.0 {}
    }
}

/// A window that is to be opened, which the thread that draws does here.
#[derive(Debug)]
pub struct Opening {
    system: System,
    other: Option<Other>,
    title: Option<String>,
    size: [u32; 2],
}

impl Opening {
    /// A window of so many pixels within one of the host's, or, where it has a title, a
    /// floating one, which is kept above the host's where there is one. On the thread of
    /// the host's window; none where the system has no such window.
    #[must_use]
    pub fn new(system: System, other: Option<Other>, title: Option<&str>, size: [u32; 2]) -> Option<Self> {
        has(system, title.is_some()).then(|| Self {
            system,
            other,
            title: title.map(str::to_owned),
            size,
        })
    }

    /// None, as a window here has no thread of its own: what the host's main thread is to do it does by
    /// the host's own ways.
    #[must_use]
    pub fn attend_by(&self, _: impl Fn() + 'static) -> Option<Attendant> {
        None
    }

    /// The window, on the thread that draws.
    #[must_use]
    pub fn window(self) -> Option<Window> {
        let Self {
            system,
            other,
            title,
            size,
        } = self;
        // X11 knows a window by a number of 32 bits.
        let other = other.map(|other| u32::try_from(other.get().get()).ok());
        match (system, title) {
            (System::X11, Some(title)) => Window::on_x11(None, other.flatten(), &title, size),
            (System::X11, None) => Window::within_x11(None, other??, size),
            (System::Wayland, title) => Window::on_wayland(None, &title?, size),
            // The host's own connection has to come with one of the first ([`Window::within_wayland`]).
            (System::WaylandHost | System::Win32 | System::AppKit, _) => None,
        }
    }
}

/// What the thread that has asked for a window keeps of it: nothing here, where the thread
/// that draws opens its windows and lets them go itself.
#[derive(Debug)]
pub struct Owner(());

/// The connections by which a graphics processor's driver draws on windows: its own, to
/// be kept for as long as the driver is there ([`Window::place`]).
#[derive(Debug, Default)]
pub struct Lines(RefCell<Vec<x11::Line>>);

/// Where a window lies, for a graphics processor's driver to draw on it: the window's
/// place stays as long as this does.
#[derive(Debug)]
pub struct Place(Held);

#[derive(Debug)]
enum Held {
    X11(x11::Place),
    Wayland(Arc<wayland::Held>),
}

/// What a driver has to know of a window.
#[derive(Clone, Copy, Debug)]
pub enum Raw {
    /// XCB's connection, which nobody else reads from, and the window's number.
    X11(*mut c_void, u32),
    /// libwayland's display and the window's surface.
    Wayland(*mut c_void, *mut c_void),
}

impl Place {
    /// The windowing system's own names of it, which hold as long as this is there.
    #[must_use]
    pub fn raw(&self) -> Raw {
        match &self.0 {
            Held::X11(place) => {
                let (connection, window) = place.raw();
                Raw::X11(connection, window)
            }
            Held::Wayland(held) => {
                let (display, surface) = held.raw();
                Raw::Wayland(display, surface)
            }
        }
    }
}

impl Window {
    /// Opens a window of so many pixels within one of the host's on an X11 server, the one
    /// that the environment names where nobody else does. None where there is no server, or
    /// it takes none.
    #[must_use]
    pub fn within_x11(server: Option<&CStr>, parent: u32, size: [u32; 2]) -> Option<Self> {
        x11::Window::new(server, Some(parent), None, size).map(|window| Self(Kind::X11(Box::new(window))))
    }

    /// Opens one of its own there with a title, which the server's window manager keeps above
    /// another window where there is one.
    #[must_use]
    pub fn on_x11(server: Option<&CStr>, above: Option<u32>, title: &str, size: [u32; 2]) -> Option<Self> {
        x11::Window::new(server, above, Some(title), size).map(|window| Self(Kind::X11(Box::new(window))))
    }

    /// Opens a window of its own with a title on a Wayland compositor, the one that the
    /// environment names where nobody else gives its socket: of so many pixels for a
    /// scale of 1, and of as many more as the compositor's scale asks for. None where
    /// there is no compositor, or it takes none.
    #[must_use]
    pub fn on_wayland(socket: Option<&CStr>, title: &str, size: [u32; 2]) -> Option<Self> {
        wayland::Window::new(socket, title, size).map(|window| Self(Kind::Wayland(Box::new(window))))
    }

    /// Opens a window as a part of a surface of the host's, by a connection that the host has
    /// opened and whose compositor it is: of so many of that one's units, which are pixels at
    /// a scale of 1. Nothing here waits for the compositor, which may be the thread that waits
    /// for this one, neither now nor later. None where there is no library of Wayland's.
    ///
    /// # Safety
    ///
    /// Both are pointers of libwayland-client's, to the connection and to a surface of that one,
    /// which stay for as long as the window does.
    #[expect(unsafe_code, reason = "both are the host's word")]
    #[must_use]
    pub unsafe fn within_wayland(connection: Other, parent: Other, size: [u32; 2]) -> Option<Self> {
        let [connection, parent] = [connection, parent].map(|raw| NonNull::with_exposed_provenance(raw.get()));
        // SAFETY: the caller's.
        let begun = unsafe { wayland::Begun::within(connection, parent, size) }?;
        Some(Self(Kind::Begun(Some(Box::new(begun)))))
    }

    /// Whether a graphics processor may draw on it: a driver waits for the compositor, and where
    /// that is the host's own thread the two could wait for each other.
    #[must_use]
    pub const fn has_place(&self) -> bool {
        match &self.0 {
            Kind::X11(_) => true,
            Kind::Wayland(window) => !window.is_part(),
            Kind::Begun(_) => false,
        }
    }

    /// Whether a desktop on Wayland keeps a window above one of another program's, before there
    /// is any ([`Self::lie_above`]).
    #[must_use]
    pub fn keeps_above(socket: Option<&CStr>) -> bool {
        wayland::keeps_above(socket)
    }

    /// Keeps a floating window on Wayland above another program's, by the string that the
    /// compositor has given that one for it, or above none any more: whether it can.
    pub fn lie_above(&mut self, handle: Option<&CStr>) -> bool {
        match &mut self.0 {
            Kind::Wayland(window) => window.lie_above(handle),
            Kind::X11(_) | Kind::Begun(_) => false,
        }
    }

    /// Brings a floating window on Wayland to the front once it shows anything, by the word that
    /// the compositor has given another program for what its user has done there.
    pub fn come_forward(&mut self, token: CString) {
        if let Kind::Wayland(window) = &mut self.0 {
            window.come_forward(token);
        }
    }

    /// Whether its desktop has yet to hear something of it that goes with its next frame,
    /// whether or not that shows anything new ([`Self::tick`]).
    #[must_use]
    pub const fn is_unsettled(&self) -> bool {
        match &self.0 {
            Kind::Wayland(window) => window.is_unsettled(),
            Kind::X11(_) | Kind::Begun(_) => false,
        }
    }

    /// Its own bar, where it has its frame itself and that is to be drawn.
    #[must_use]
    pub fn bar(&self) -> Option<Bar> {
        match &self.0 {
            Kind::Wayland(window) => window.bar(),
            Kind::X11(_) | Kind::Begun(_) => None,
        }
    }

    /// Takes the bar's picture, whose rows lie one after another, each pixel as 0xffRRGGBB: it is
    /// shown with the window's next frame.
    pub fn draw_bar(&mut self, size: [u32; 2], picture: &[u32]) {
        if let Kind::Wayland(window) = &mut self.0 {
            window.draw_bar(size, picture);
        }
    }

    /// Hears that a frame has been shown on it, whoever has drawn that.
    pub fn shown(&mut self) {
        if let Kind::Wayland(window) = &mut self.0 {
            window.shown();
        }
    }

    /// Where it lies, for a driver that has these connections; none where the system has
    /// no more for it, or it has no place for one.
    #[must_use]
    pub fn place(&self, lines: &Lines) -> Option<Place> {
        match &self.0 {
            Kind::Begun(_) => None,
            Kind::Wayland(window) if window.is_part() => None,
            Kind::X11(window) => {
                let place = window.place(&mut lines.0.borrow_mut())?;
                Some(Place(Held::X11(place)))
            }
            Kind::Wayland(window) => Some(Place(Held::Wayland(Arc::clone(window.held())))),
        }
    }

    /// What the thread that has asked for it is to keep, once.
    pub const fn owner(&mut self) -> Option<Owner> {
        Some(Owner(()))
    }

    /// Its pixels across and down, as it last heard.
    #[must_use]
    pub fn size(&self) -> [u32; 2] {
        match &self.0 {
            Kind::X11(window) => window.size(),
            Kind::Wayland(window) => window.size(),
            Kind::Begun(begun) => begun.as_ref().map_or([1; 2], |begun| begun.size()),
        }
    }

    /// The pixels of the display for each of the editor's own, where the desktop says.
    #[must_use]
    pub fn scale(&self) -> Option<f64> {
        match &self.0 {
            Kind::X11(window) => window.scale(),
            Kind::Wayland(window) => Some(window.scale()),
            Kind::Begun(_) => Some(1.0),
        }
    }

    /// Adds what the window has heard since it was last asked.
    pub fn events(&mut self, heard: &mut Vec<Event>) {
        if let Kind::Begun(begun) = &mut self.0 {
            match begun.take().map(wayland::Begun::listen) {
                None => {}
                Some(Come::Not(own)) => *begun = Some(own),
                Some(Come::Gone) => heard.push(Event::Closed),
                Some(Come::There(window)) => {
                    self.0 = Kind::Wayland(window);
                    // It takes a frame at once, for which whoever has asked for one before does not have to wait.
                    heard.push(Event::Due);
                }
            }
        }
        match &mut self.0 {
            Kind::X11(window) => window.events(heard),
            Kind::Wayland(window) => window.events(heard),
            Kind::Begun(_) => {}
        }
    }

    /// Asks to be told once by [`Event::Due`] when the display takes the next frame. A
    /// frame has to be shown right after it, whose own word it is on some systems.
    pub fn ask(&mut self) {
        match &mut self.0 {
            Kind::X11(window) => window.ask(),
            Kind::Wayland(window) => window.ask(),
            Kind::Begun(_) => {}
        }
    }

    /// Takes the keyboard for as long as it is told of keys that the user has a use for in the
    /// window, and gives it back then to whoever had it before. Only meanwhile it hears of keys,
    /// by [`Event::Key`] and [`Event::Written`], and only of those: the others are the host's,
    /// the space bar first of all. Nobody can take the keyboard on Wayland, where the window hears
    /// of keys once its user has gone to it.
    pub fn take_keys(&mut self, takes: Takes) {
        match &mut self.0 {
            Kind::X11(window) => window.take_keys(takes),
            Kind::Wayland(window) => window.take_keys(takes),
            Kind::Begun(_) => {}
        }
    }

    /// Tells somebody of every key that the window hears of from now on and that no field in it has a use for, on the
    /// thread that has the window. One that is the desktop's own hears of keys whenever it has the keyboard, and one
    /// within the host's while it takes that ([`Self::take_keys`]); it then hands none of them on by itself. A window
    /// on the host's own compositor tells of none, which that has seen before it.
    pub fn give_spares(&mut self, to: impl Fn(Spare) + Send + 'static) {
        match &mut self.0 {
            Kind::X11(window) => window.give_spares(Spares::new(to)),
            Kind::Wayland(window) => window.give_spares(Spares::new(to)),
            Kind::Begun(_) => {}
        }
    }

    /// Puts a text on the clipboard, as its user has asked for by a key or a pointer just now.
    pub fn copy(&mut self, text: &str) {
        match &mut self.0 {
            Kind::X11(window) => window.copy(text),
            Kind::Wayland(window) => window.copy(text),
            Kind::Begun(_) => {}
        }
    }

    /// Asks for the clipboard's text, which comes some time after that by [`Event::Pasted`] where there is one.
    pub fn paste(&mut self) {
        match &mut self.0 {
            Kind::X11(window) => window.paste(),
            Kind::Wayland(window) => window.paste(),
            Kind::Begun(_) => {}
        }
    }

    /// That text, once.
    pub fn pasted(&mut self) -> Option<String> {
        match &mut self.0 {
            Kind::X11(window) => window.pasted(),
            Kind::Wayland(window) => window.pasted(),
            Kind::Begun(_) => None,
        }
    }

    /// Has the user write by the system's input method, for as long as there is a place at which a text of words is
    /// written: the part of the window where the cursor stands, beside which the method lays what it has to choose from.
    /// Where there is none any more, what has not been ended is lost ([`Self::composed`]).
    pub fn write_at(&mut self, place: Option<Part>) {
        match &mut self.0 {
            Kind::X11(window) => window.write_at(place),
            Kind::Wayland(window) => window.write_at(place),
            Kind::Begun(_) => {}
        }
    }

    /// Has a window on X11 look for the input method on the bus of an address, in the place of the session's.
    pub fn look_on(&mut self, bus: &str) {
        if let Kind::X11(window) = &mut self.0 {
            window.look_on(bus);
        }
    }

    /// What the user is writing by the input method, as [`Event::Composed`] has said last.
    #[must_use]
    pub fn composed(&self) -> Composition {
        match &self.0 {
            Kind::X11(window) => window.composed(),
            Kind::Wayland(window) => window.composed(),
            Kind::Begun(_) => Composition::default(),
        }
    }

    /// Asks for the same with no frame to show.
    pub fn tick(&mut self) {
        match &mut self.0 {
            Kind::X11(window) => window.ask(),
            Kind::Wayland(window) => window.tick(),
            Kind::Begun(_) => {}
        }
    }

    /// Gives it another size, of which it hears by [`Event::Resized`]: the nearest that
    /// it can have where the desktop counts in larger units than pixels. As a part of a
    /// surface of the host's it has the size in the units of that one's compositor.
    pub fn resize(&mut self, size: [u32; 2]) {
        match &mut self.0 {
            Kind::X11(window) => window.resize(size),
            Kind::Wayland(window) => window.resize(size),
            Kind::Begun(begun) => begun.iter_mut().for_each(|begun| begun.resize(size)),
        }
    }

    /// Asks for the word for the next frame and shows parts of a picture of so many
    /// pixels across and down, whose rows lie one after another, each pixel as
    /// 0xffRRGGBB: the whole of it at first and at another size. False where the window
    /// takes none at the moment.
    pub fn show(&mut self, picture: &[u32], size: [u32; 2], parts: &[Part]) -> bool {
        match &mut self.0 {
            Kind::X11(window) => {
                window.ask();
                window.show(picture, size, parts);
                true
            }
            Kind::Wayland(window) => window.show(picture, size, parts),
            Kind::Begun(_) => false,
        }
    }
}

/// The pixels of the display for each of the editor's own, as the desktop of an X11 server
/// says, the one that the environment names where nobody else does: before there is a
/// window.
#[must_use]
pub fn scale_on_x11(server: Option<&CStr>) -> Option<f64> {
    x11::scale(server)
}

/// Waits until one of some windows has heard something, until somebody calls, until the system may have another word on
/// whether everything is to be dark, or until a time. It may end before: whoever waits asks each of them.
pub fn wait(windows: &mut [&mut Window], caller: Option<&Called>, shade: Option<&Shade>, until: Option<Instant>) {
    // One whose connection has gone, as it has said, would end every wait at once.
    let mut windows: Vec<&mut Kind> = windows.iter_mut().map(|window| &mut window.0).collect();
    windows.retain(|window| match window {
        Kind::X11(window) => !window.is_over(),
        Kind::Wayland(window) => !window.is_over(),
        Kind::Begun(begun) => begun.is_some(),
    });
    let mut until = until;
    // Whether each is waited for: a connection that says so has to be read from after it.
    let said: Vec<bool> = windows
        .iter_mut()
        .map(|window| {
            let (said, due) = match window {
                Kind::X11(window) => (window.prepare(), window.due()),
                Kind::Wayland(window) => (window.prepare(), window.due()),
                Kind::Begun(begun) => begun
                    .as_mut()
                    .map_or((false, None), |begun| (begun.prepare(), begun.due())),
            };
            until = [until, due].into_iter().flatten().min();
            said
        })
        .collect();
    let files = windows.iter().filter_map(|window| match window {
        Kind::X11(window) => Some(window.file()),
        Kind::Wayland(window) => Some(window.file()),
        Kind::Begun(begun) => begun.as_ref().map(|begun| begun.client().file()),
    });
    // And the pipes by which texts go from program to program, and the bus on which an input method is.
    let pipes = windows.iter().filter_map(|window| match window {
        Kind::X11(window) => {
            let (coming, going) = window.pipes();
            Some((coming, going.into_iter().collect()))
        }
        Kind::Wayland(window) => {
            let (coming, going) = window.pipes();
            Some((coming, going.collect::<Vec<_>>()))
        }
        Kind::Begun(_) => None,
    });
    let (coming, going): (Vec<_>, Vec<_>) = pipes.unzip();
    let files: Vec<_> = files
        .chain(caller.map(AsFd::as_fd))
        .chain(shade.and_then(Shade::file))
        .chain(coming.into_iter().flatten())
        .collect();
    let going: Vec<_> = going.into_iter().flatten().collect();
    let now = Instant::now();
    let longest = if said.contains(&false) {
        Some(Duration::ZERO)
    } else {
        until.map(|until| until.saturating_duration_since(now))
    };
    let (readable, _) = ready(&files, &going, longest);
    for ((window, said), readable) in windows.iter().zip(said).zip(readable) {
        match window {
            Kind::Wayland(window) if said => window.read(readable),
            Kind::Begun(Some(begun)) if said => begun.client().read(readable),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Window, chosen, has, spoken, wait};
    use crate::{Event, System};
    use keptone_sys::wait::Called;
    use std::ffi::{CString, OsString};
    use std::time::{Duration, Instant};

    #[test]
    fn an_editors_system_is_one_that_the_process_has() {
        let (x11, wayland) = (Some(System::X11), Some(System::Wayland));
        for (display, socket, embedded, floating) in [
            (Some(":0"), Some("wayland-0"), x11, wayland),
            (Some(":0"), None, x11, x11),
            (None, Some("wayland-0"), wayland, wayland),
            (Some(""), Some("wayland-0"), wayland, wayland),
            (Some(":0"), Some(""), x11, x11),
            (None, None, None, None),
        ] {
            let environment = |name: &str| match name {
                "DISPLAY" => display.map(OsString::from),
                "WAYLAND_DISPLAY" => socket.map(OsString::from),
                _ => None,
            };
            let chosen = [false, true].map(|is_floating| chosen(environment, is_floating));
            assert_eq!(chosen, [embedded, floating]);
        }
        let has = |system| [false, true].map(|is_floating| has(system, is_floating));
        assert_eq!(has(System::X11), [true; 2]);
        assert_eq!(has(System::Wayland), [false, true]);
        assert_eq!(has(System::WaylandHost), [true, false]);
        assert_eq!([System::Win32, System::AppKit].map(has), [[false; 2]; 2]);
    }

    #[test]
    fn a_desktops_languages_are_those_of_its_environment() {
        for (values, expected) in [
            (&[][..], &[][..]),
            (&[("LANG", "ja_JP.UTF-8")], &["ja_JP.UTF-8"]),
            (
                &[("LANG", "ja_JP.UTF-8"), ("LC_MESSAGES", "de_DE.UTF-8")],
                &["de_DE.UTF-8"],
            ),
            (
                &[("LANG", "de_DE"), ("LC_MESSAGES", "de_DE"), ("LC_ALL", "ja_JP")],
                &["ja_JP"],
            ),
            (
                &[("LANG", "ja_JP.UTF-8"), ("LC_ALL", ""), ("LANGUAGE", "")],
                &["ja_JP.UTF-8"],
            ),
            // What a user would rather have goes before the locale, unless that has no language.
            (
                &[("LANG", "de_DE.UTF-8"), ("LANGUAGE", ":fr:ja")],
                &["fr", "ja", "de_DE.UTF-8"],
            ),
            (&[("LANG", "C.UTF-8"), ("LANGUAGE", "ja")], &[]),
            (&[("LANG", "ja_JP"), ("LC_ALL", "POSIX"), ("LANGUAGE", "ja")], &[]),
            (&[("LANGUAGE", "ja")], &[]),
        ] {
            let own = |name: &str| {
                let value = values.iter().find(|(own, _)| *own == name)?;
                Some(value.1.to_owned())
            };
            assert_eq!(spoken(own), expected, "{values:?}");
        }
    }

    #[test]
    fn a_wait_ends_by_a_call_by_a_time_and_by_a_windows_own_clock() {
        let Some(display) = std::env::var_os("KEPTONE_X11") else {
            return;
        };
        let display = CString::new(display.into_encoded_bytes()).unwrap();
        let mut window = Window::on_x11(Some(&display), None, "", [20, 10]).unwrap();
        // One in which nothing comes ends at its time, as one does once a new window has heard all that there is.
        let (begin, short, far) = (Instant::now(), Duration::from_millis(20), Duration::from_secs(5));
        loop {
            let now = Instant::now();
            wait(&mut [&mut window], None, None, Some(now + short));
            if now.elapsed() >= short {
                break;
            }
            window.events(&mut Vec::new());
            assert!(begin.elapsed() < far);
        }
        assert!(begin.elapsed() < far);
        let (waiting, caller) = Called::new().unwrap();
        let other = std::thread::spawn(move || {
            std::thread::sleep(short);
            caller.call();
        });
        // With no window, of which something late might end it.
        let begin = Instant::now();
        wait(&mut [], Some(&waiting), None, Some(begin + far));
        assert!(begin.elapsed() < far);
        other.join().unwrap();
        match &mut window.0 {
            Kind::X11(window) => window.go_by_the_clock(),
            Kind::Wayland(_) | Kind::Begun(_) => unreachable!("the window is X11's"),
        }
        // Some times, as something late may end the first of these waits.
        for _ in 0..4 {
            window.ask();
            let (begin, mut heard) = (Instant::now(), Vec::new());
            while !heard.contains(&Event::Due) {
                wait(&mut [&mut window], None, None, Some(begin + far));
                assert!(begin.elapsed() < far);
                window.events(&mut heard);
            }
        }
    }
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The editor, on the main thread (docs/DESIGN.md §7.1, §8.1): within a window of the host's on
//! Windows, on macOS and on X11, and a floating window on Windows, on X11 and on Wayland.
//!
//! Its window is there while it is shown, so that an editor that is hidden takes nothing of
//! anybody's time. What the thread that draws finds out of it, such as that the user has closed it,
//! the main thread hears once the host calls it ([`Instance::attend`]).

use core::ffi::{CStr, c_char};

use keptone_platform::{Other, System};
use keptone_rt::open;
use keptone_ui::held::Held;

use crate::abi;
use crate::instance::Instance;

#[cfg(target_os = "linux")]
#[path = "gui/linux.rs"]
mod drafts;
#[cfg(not(target_os = "linux"))]
#[path = "gui/none.rs"]
mod drafts;

pub(crate) use drafts::{Keys, forward, table as draft};

/// The table of the extension.
pub(crate) static TABLE: abi::PluginGui = abi::PluginGui {
    is_api_supported: Some(is_api_supported),
    get_preferred_api: Some(get_preferred_api),
    create: Some(create),
    destroy: Some(destroy),
    set_scale: Some(set_scale),
    get_size: Some(get_size),
    can_resize: Some(can_resize),
    get_resize_hints: Some(get_resize_hints),
    adjust_size: Some(adjust_size),
    set_size: Some(set_size),
    set_parent: Some(set_parent),
    set_transient: Some(set_transient),
    suggest_title: Some(suggest_title),
    show: Some(show),
    hide: Some(hide),
};

/// Whose windows an editor may have, by CLAP's names.
const SYSTEMS: [(&CStr, System); 4] = [
    (abi::WINDOW_API_WIN32, System::Win32),
    (abi::WINDOW_API_COCOA, System::AppKit),
    (abi::WINDOW_API_X11, System::X11),
    (abi::WINDOW_API_WAYLAND, System::Wayland),
];

/// The one of a name.
fn system_of(name: &CStr) -> Option<System> {
    SYSTEMS
        .into_iter()
        .find_map(|(own, system)| (own == name).then_some(system))
}

/// An editor as its host has made it.
#[derive(Debug)]
pub(crate) struct Gui {
    held: Held,
    /// The window of the host's in which it is to lie, or above which, as it is a floating one.
    other: Option<Other>,
    /// What it is told on Wayland beside that.
    words: drafts::Words,
    title: String,
    is_shown: bool,
}

impl Gui {
    fn new(held: Held) -> Self {
        Self {
            held,
            other: None,
            words: drafts::Words::default(),
            title: "Keptone".to_owned(),
            is_shown: false,
        }
    }

    /// Opens it where it is to be seen, and there is a window for it to lie in: whether nothing went wrong.
    fn open(&mut self, instance: &Instance) -> bool {
        if !self.is_shown || self.held.is_open() || !self.held.is_floating() && self.other.is_none() {
            return true;
        }
        let Some(mut view) = instance.plugin.view() else {
            return false;
        };
        let (fetcher, caller) = (instance.host.fetcher(), instance.host.caller());
        view.call_by(move || fetcher.call());
        view.attend_by(move || caller.call());
        let first = drafts::first(&mut self.words, instance);
        self.held
            .open(self.other, &self.title, first, view, move || caller.call())
    }

    /// Whether its window has closed by itself, which it says once.
    pub(crate) fn has_closed(&mut self) -> bool {
        let has_closed = self.held.has_closed();
        self.is_shown &= !has_closed;
        has_closed
    }
}

/// A string of the host's, none for a null pointer.
///
/// # Safety
///
/// The pointer is null, or one to a string that ends, which stays as long as it is borrowed.
unsafe fn text<'a>(text: *const c_char) -> Option<&'a CStr> {
    // SAFETY: the caller's.
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) })
}

/// What a function makes of the editor that a host has made of a plugin, none where it has made none.
///
/// # Safety
///
/// As [`Instance::of`] has it.
unsafe fn with<T>(plugin: *const abi::Plugin, call: impl FnOnce(&Instance, &mut Gui) -> T) -> Option<T> {
    // SAFETY: the caller's.
    let instance = unsafe { Instance::of(plugin) }?;
    instance.host.expect_main();
    let mut gui = open(&instance.gui)?;
    gui.as_mut().map(|gui| call(instance, gui))
}

/// Whether there is an editor in a system's windows.
unsafe extern "C" fn is_api_supported(_: *const abi::Plugin, api: *const c_char, is_floating: bool) -> bool {
    // SAFETY: a name of the host's.
    let system = unsafe { text(api) }.and_then(system_of);
    system.is_some_and(|system| system.has(is_floating))
}

/// The one that it had rather have.
unsafe extern "C" fn get_preferred_api(_: *const abi::Plugin, api: *mut *const c_char, is_floating: *mut bool) -> bool {
    let given = System::given(false).filter(|_| !api.is_null() && !is_floating.is_null());
    let known = SYSTEMS.into_iter().find(|(_, system)| given == Some(*system));
    let Some((name, system)) = known else {
        return false;
    };
    // SAFETY: the host's room for it.
    unsafe { api.write(name.as_ptr()) };
    // SAFETY: as above.
    unsafe { is_floating.write(!system.has(false)) };
    true
}

unsafe extern "C" fn create(plugin: *const abi::Plugin, api: *const c_char, is_floating: bool) -> bool {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of(plugin) }) else {
        return false;
    };
    instance.host.expect_main();
    // SAFETY: a name of the host's.
    let system = match unsafe { text(api) }.filter(|name| !name.is_empty()) {
        // A floating window may be of any system's, and one within the host's is of that one's.
        None => System::given(true).filter(|_| is_floating),
        Some(name) => system_of(name),
    };
    let Some(held) = system.and_then(|system| Held::new(system, is_floating, instance.plugin.last())) else {
        return false;
    };
    let Some(mut gui) = open(&instance.gui).filter(|gui| gui.is_none()) else {
        return false;
    };
    *gui = Some(Gui::new(held));
    true
}

unsafe extern "C" fn destroy(plugin: *const abi::Plugin) {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of(plugin) }) else {
        return;
    };
    instance.host.expect_main();
    if let Some(mut gui) = open(&instance.gui) {
        *gui = None;
    }
    // The plugin lets go of what it had for the editor.
    instance.attend();
}

/// Gives an editor a size that its host has not said: where it lies in a window of the host's that has a
/// size already, the host is asked for it, which may give it as soon as it is asked.
///
/// # Safety
///
/// As [`with`] has it.
unsafe fn ask_for(plugin: *const abi::Plugin, size: [u32; 2], is_in_a_window: bool) {
    // SAFETY: the caller's.
    let instance = unsafe { Instance::of(plugin) };
    if !is_in_a_window || instance.is_some_and(|instance| instance.host.request_resize(size)) {
        // SAFETY: the caller's.
        unsafe { with(plugin, |_, gui| gui.held.resize(size)) };
    }
}

/// Has the host give the editor another size, where everything in it has another one by now, and show its own menu of a
/// value where the user has asked for that.
///
/// # Safety
///
/// As [`with`] has it.
pub(crate) unsafe fn look(plugin: *const abi::Plugin) {
    let asked = |_: &Instance, gui: &mut Gui| Some((gui.held.asks()?, !gui.held.is_floating()));
    // SAFETY: the caller's.
    if let Some((size, is_in_a_window)) = unsafe { with(plugin, asked) }.flatten() {
        // SAFETY: the caller's.
        unsafe { ask_for(plugin, size, is_in_a_window) };
    }
    // SAFETY: the caller's.
    let menu = unsafe { with(plugin, |_, gui| gui.held.menu()) }.flatten();
    // SAFETY: the caller's.
    if let (Some((parameter, at)), Some(instance)) = (menu, unsafe { Instance::of(plugin) }) {
        instance.host.show_menu(parameter.id().bits(), at);
    }
}

unsafe extern "C" fn set_scale(plugin: *const abi::Plugin, scale: f64) -> bool {
    let rescaled = |_: &Instance, gui: &mut Gui| {
        let size = gui.held.rescale(scale)?;
        Some((size, gui.held.is_open() && !gui.held.is_floating()))
    };
    // SAFETY: the host gives back what it was given.
    let Some((size, is_in_a_window)) = unsafe { with(plugin, rescaled) }.flatten() else {
        return false;
    };
    // SAFETY: as above.
    unsafe { ask_for(plugin, size, is_in_a_window) };
    true
}

/// Writes a size where the host has room for it.
///
/// # Safety
///
/// Each of the pointers is null, or one to room for a number.
unsafe fn write_size([wide, high]: [u32; 2], width: *mut u32, height: *mut u32) -> bool {
    if width.is_null() || height.is_null() {
        return false;
    }
    // SAFETY: the caller's.
    unsafe { width.write(wide) };
    // SAFETY: the caller's.
    unsafe { height.write(high) };
    true
}

unsafe extern "C" fn get_size(plugin: *const abi::Plugin, width: *mut u32, height: *mut u32) -> bool {
    // SAFETY: the host gives back what it was given.
    let size = unsafe { with(plugin, |_, gui| gui.held.size()) };
    // SAFETY: the host's room for the size.
    size.is_some_and(|size| unsafe { write_size(size, width, height) })
}

unsafe extern "C" fn can_resize(plugin: *const abi::Plugin) -> bool {
    // SAFETY: the host gives back what it was given.
    unsafe { with(plugin, |_, gui| !gui.held.is_floating()) }.unwrap_or(false)
}

unsafe extern "C" fn get_resize_hints(plugin: *const abi::Plugin, hints: *mut abi::GuiResizeHints) -> bool {
    // SAFETY: the host gives back what it was given.
    if hints.is_null() || !unsafe { can_resize(plugin) } {
        return false;
    }
    let any = abi::GuiResizeHints {
        can_resize_horizontally: true,
        can_resize_vertically: true,
        preserve_aspect_ratio: false,
        aspect_ratio_width: 1,
        aspect_ratio_height: 1,
    };
    // SAFETY: the host's room for it.
    unsafe { hints.write(any) };
    true
}

unsafe extern "C" fn adjust_size(plugin: *const abi::Plugin, width: *mut u32, height: *mut u32) -> bool {
    // SAFETY: the host gives back what it was given.
    if width.is_null() || height.is_null() || !unsafe { can_resize(plugin) } {
        return false;
    }
    // SAFETY: the host's size.
    let wide = unsafe { width.read() };
    // SAFETY: as above.
    let high = unsafe { height.read() };
    // SAFETY: the host gives back what it was given.
    let size = unsafe { with(plugin, |_, gui| gui.held.adjusted([wide, high])) };
    // SAFETY: the host's room for it.
    size.is_some_and(|size| unsafe { write_size(size, width, height) })
}

unsafe extern "C" fn set_size(plugin: *const abi::Plugin, width: u32, height: u32) -> bool {
    let sized = |_: &Instance, gui: &mut Gui| !gui.held.is_floating() && gui.held.resize([width, height]);
    // SAFETY: the host gives back what it was given.
    unsafe { with(plugin, sized) }.unwrap_or(false)
}

/// A window of the host's, and whose it is.
///
/// # Safety
///
/// The pointer is null, or one to a window as the interface has it.
unsafe fn other(window: *const abi::Window) -> Option<(System, Other)> {
    // SAFETY: the caller's.
    let window = unsafe { window.as_ref() }?;
    // SAFETY: the name of a system's.
    let system = unsafe { text(window.api) }.and_then(system_of)?;
    // A number lies where the pointer of another system's window would.
    // SAFETY: a window of the host's, which is there for as long as the editor lies in it.
    let other = unsafe { Other::new(window.ptr) }?;
    Some((system, other))
}

/// Gives the editor another window to lie in, or above, as it is a floating one.
///
/// # Safety
///
/// As [`with`] and [`other`] have it.
unsafe fn set_other(plugin: *const abi::Plugin, window: *const abi::Window, is_floating: bool) -> bool {
    // SAFETY: the caller's.
    let Some((system, other)) = (unsafe { other(window) }) else {
        return false;
    };
    let given = |_: &Instance, gui: &mut Gui| {
        // Where no window lies in another client's, none of those is known either.
        if gui.held.system() != system || !system.has(false) || gui.held.is_floating() != is_floating {
            return None;
        }
        // A window has the other one from its start.
        gui.held.close();
        gui.other = Some(other);
        Some(gui.held.lies_in(other).filter(|_| !is_floating))
    };
    // SAFETY: the caller's.
    let Some(size) = unsafe { with(plugin, given) }.flatten() else {
        return false;
    };
    if let Some(size) = size {
        // The display there has another scale than the host has heard the size for.
        // SAFETY: the caller's.
        unsafe { ask_for(plugin, size, true) };
    }
    // SAFETY: the caller's.
    unsafe { with(plugin, |instance, gui| gui.open(instance)) }.unwrap_or(false)
}

unsafe extern "C" fn set_parent(plugin: *const abi::Plugin, window: *const abi::Window) -> bool {
    // SAFETY: the host gives back what it was given, and a window.
    unsafe { set_other(plugin, window, false) }
}

unsafe extern "C" fn set_transient(plugin: *const abi::Plugin, window: *const abi::Window) -> bool {
    // SAFETY: as above.
    unsafe { set_other(plugin, window, true) }
}

unsafe extern "C" fn suggest_title(plugin: *const abi::Plugin, title: *const c_char) {
    // SAFETY: a string of the host's.
    let title = unsafe { text(title) }.map(|title| title.to_string_lossy().into_owned());
    // SAFETY: the host gives back what it was given.
    unsafe {
        with(plugin, |_, gui| {
            if let Some(title) = title {
                gui.title = title;
            }
        })
    };
}

unsafe extern "C" fn show(plugin: *const abi::Plugin) -> bool {
    let shown = |instance: &Instance, gui: &mut Gui| {
        gui.is_shown = true;
        gui.is_shown = gui.open(instance);
        gui.is_shown
    };
    // SAFETY: the host gives back what it was given.
    unsafe { with(plugin, shown) }.unwrap_or(false)
}

unsafe extern "C" fn hide(plugin: *const abi::Plugin) -> bool {
    let hidden = |_: &Instance, gui: &mut Gui| {
        gui.held.close();
        gui.is_shown = false;
    };
    // SAFETY: the host gives back what it was given.
    let is_hidden = unsafe { with(plugin, hidden) }.is_some();
    // SAFETY: as above.
    if let Some(instance) = unsafe { Instance::of(plugin) }.filter(|_| is_hidden) {
        instance.attend();
    }
    is_hidden
}

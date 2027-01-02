// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A window on macOS (docs/DESIGN.md §8.1): a view within one of the host's.
//!
//! A view belongs to the main thread, on which the host calls and the system hands out what a
//! user does. So it has two halves: its methods note there what it hears, and the thread that
//! draws takes that from there. What that one wants of the view, another size or a picture to
//! show, it has the main thread do. Core Animation puts what a thread has changed of layers on
//! the display as that thread's run loop goes round \[CORE-ANIMATION\], so that what is changed
//! here goes there together with what the host changes of the window around it. The [`Owner`]
//! stays with the main thread, and the view goes with it.
//!
//! A view has a size in points, and as many pixels as its display's scale makes of them. It has
//! two layers: its own takes the processor's pixels, and one above it, which is hidden until
//! somebody draws there ([`Place`]), is Metal's, and gives the thread that draws one image after
//! another. The display's word comes from a clock of the view's, on the run loop of that thread.
//!
//! The keyboard is the host's but for as long as the view takes it. Then it is the first of its
//! window to hear of keys, hands on to the views around it and to the window every one that it
//! has no use for, as AppKit has it, and gives its place back in the end to whoever had it
//! before. The system's input methods write in it while a text of words is written there, and
//! have no part in the field of a value.

mod api;
mod board;
mod method;

use crate::{Bar, Button, Composition, Event, Key, Modifiers, Other, Part, Pointer, System, Takes};
use keptone_sys::foundation::{data, release};
use keptone_sys::objc::{Held, Known, Method, Name, Object, Point, Rect, Size, above, class, pool, register};
use keptone_sys::objc::{give_own, own};
use keptone_sys::run_loop::{run, stop};
use keptone_sys::wait::{Called, Caller};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::fmt;
use std::mem::take;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

/// How large a view is: its points across and down, and the pixels of each.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Extent {
    points: [f64; 2],
    scale: f64,
}

impl Extent {
    fn pixels(self) -> [u32; 2] {
        self.points.map(|side| pixels(side * self.scale))
    }
}

/// What the thread that draws wants of the view until the main one gives it, the last of each kind.
#[derive(Debug, Default)]
struct Asked {
    /// So many points across and down.
    points: Option<[f64; 2]>,
    /// A picture on its own layer.
    picture: Option<Picture>,
    /// Metal's layer for somebody else.
    metal: Option<Draws>,
    /// What it has been given to do.
    attend: bool,
    /// The keyboard, or that it is given back.
    keys: Option<Takes>,
    /// That the clipboard has a text, and that it gives its own.
    copies: Option<String>,
    pastes: bool,
    /// That nobody writes a text of words in it, and after that where somebody does, by its points.
    drops: bool,
    writes: Option<Rect>,
}

/// Who draws on Metal's layer.
#[derive(Debug)]
enum Draws {
    /// A device of Metal's, on images of a format, for the place of this number.
    Device(Held, usize, u32),
    /// Nobody, and it is not to be seen.
    Nobody,
}

// SAFETY: a device may be used from any thread, as Metal's documentation has it.
unsafe impl Send for Draws {}

/// What both threads have of a window.
#[derive(Debug)]
struct Shared {
    extent: Mutex<Extent>,
    asked: Mutex<Asked>,
    /// How many places there have been to draw on, and the number of the one for which Metal's layer has images, from 1
    /// on, or 0.
    places: AtomicU32,
    drawn: AtomicU32,
    heard: Mutex<Vec<Event>>,
    caller: Caller,
    /// A text that has come from the clipboard.
    pasted: Mutex<Option<String>>,
    /// What the user is writing by the system's input method.
    composition: Mutex<Composition>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Notes what is being written from now on, where that is something else.
    fn compose(&self, composition: Composition) {
        let mut own = locked(&self.composition);
        if *own != composition {
            *own = composition;
            drop(own);
            self.hear(Event::Composed);
        }
    }

    /// Notes what the window has heard.
    fn hear(&self, event: Event) {
        event.follow(&mut locked(&self.heard));
        self.caller.call();
    }
}

/// Changes something of layers on the main thread, without the movements by which Core Animation goes from one state to
/// the next.
fn change(what: impl FnOnce()) {
    let changes = class(c"CATransaction");
    // SAFETY: the class is there, and what is begun here ends below.
    unsafe { api::changes::begin(changes) };
    // SAFETY: as above.
    unsafe { api::changes::set_without_actions(changes, true) };
    what();
    // SAFETY: as above.
    unsafe { api::changes::commit(changes) };
}

/// Metal's layer, of which the thread that draws takes images.
#[derive(Clone, Debug)]
struct Images(Held);

// SAFETY: a layer of Metal's gives its images on whichever thread asks, as its documentation has it, and everything else
// of it is the main thread's.
unsafe impl Send for Images {}

/// What the main thread does when another one asks for it.
#[derive(Clone)]
struct Attends(Rc<dyn Fn()>);

impl fmt::Debug for Attends {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("Attends")
    }
}

/// What a view has, on the main thread.
#[derive(Debug)]
struct Own {
    shared: Arc<Shared>,
    /// The view's own layer.
    layer: Held,
    /// Metal's above it.
    metal: Images,
    /// Which of [`BUTTONS`] are down since they have been pressed on the view, and which the first one of the pointer's
    /// stands for.
    held: Cell<[bool; 3]>,
    first: Cell<usize>,
    is_over: Cell<bool>,
    /// What this thread does when another one asks for it, if anything.
    attends: RefCell<Option<Attends>>,
    /// Which keys the view takes, and who had the keyboard before.
    takes: Cell<Takes>,
    before: RefCell<Option<Held>>,
    /// Where the user writes a text of words, by the view's points, and whether the input method has had no use for the key
    /// of which it has heard last.
    writes: Cell<Option<Rect>>,
    is_left_to_the_view: Cell<bool>,
}

const BUTTONS: [Button; 3] = [Button::Primary, Button::Secondary, Button::Middle];

impl Own {
    fn tell(&self, pointer: Pointer) {
        self.shared.hear(Event::Pointer(pointer));
    }

    /// Where something of the pointer's happens, in pixels.
    fn place(&self, view: Object, event: Object) -> [f64; 2] {
        // SAFETY: the event is one of the pointer's, which has a place.
        let place = unsafe { api::event::place(event) };
        // SAFETY: the view is there, and the place is one in its window.
        let Point { x, y } = unsafe { api::view::from_window(view, place, Object::NONE) };
        let scale = locked(&self.shared.extent).scale;
        [x * scale, y * scale]
    }

    fn moves(&self, view: Object, event: Object) {
        self.is_over.set(true);
        self.tell(Pointer::Moved(self.place(view, event), keys(event)));
    }

    fn leaves(&self) {
        // One that has pressed a button is heard of until it lets go.
        if !self.held.get().contains(&true) && self.is_over.replace(false) {
            self.tell(Pointer::Left);
        }
    }

    fn presses(&self, view: Object, event: Object, button: usize) {
        self.moves(view, event);
        let mut held = self.held.get();
        held[button] = true;
        self.held.set(held);
        self.tell(Pointer::Pressed(BUTTONS[button], self.place(view, event), keys(event)));
    }

    fn releases(&self, view: Object, event: Object, button: usize) {
        let mut held = self.held.get();
        if !take(&mut held[button]) {
            return;
        }
        self.held.set(held);
        self.moves(view, event);
        let at = self.place(view, event);
        self.tell(Pointer::Released(BUTTONS[button], at));
        let sides = locked(&self.shared.extent).pixels().map(f64::from);
        if !at.into_iter().zip(sides).all(|(at, side)| (0.0..side).contains(&at)) {
            self.leaves();
        }
    }

    fn scrolls(&self, view: Object, event: Object) {
        // SAFETY: the event is one of a wheel's or of a surface's that fingers move on.
        let by = [unsafe { api::event::turned_across(event) }, unsafe {
            api::event::turned_up(event)
        }];
        // SAFETY: as above.
        let is_in_points = unsafe { api::event::is_in_points(event) };
        // A wheel tells its notches, and fingers how far they move, of which a notch is a line of text.
        let notch = if is_in_points { LINE } else { 1.0 };
        let by = [-by[0] / notch, -by[1] / notch];
        if by.iter().any(|by| by.abs() > 0.0) {
            self.tell(Pointer::Scrolled(by, self.place(view, event), keys(event)));
        }
    }

    /// Takes over how large the view is and at which scale, and says what has changed.
    fn takes(&self, view: Object) {
        // SAFETY: the view is there.
        let frame = unsafe { api::view::frame(view) };
        // SAFETY: as above.
        let window = unsafe { api::view::window(view) };
        // SAFETY: the window is there, or there is none.
        let scale = unsafe { api::window::scale(window) };
        let before = *locked(&self.shared.extent);
        let now = Extent {
            points: [frame.size.wide, frame.size.high],
            // Without a window nobody knows the scale, which stays as it was.
            scale: if scale > 0.0 { scale } else { before.scale },
        };
        self.fits(frame, now);
        *locked(&self.shared.extent) = now;
        if now.scale.to_bits() != before.scale.to_bits() {
            self.shared.hear(Event::Rescaled(now.scale));
        }
        if now.pixels() != before.pixels() {
            self.shared.hear(Event::Resized(now.pixels()));
        }
    }

    /// Fits the layers to the view: they lie where it does, and a pixel of what they show is one of the display's, from
    /// their upper left corner on.
    fn fits(&self, frame: Rect, extent: Extent) {
        let within = Rect {
            at: Point::default(),
            size: frame.size,
        };
        let metal = self.metal.0.object();
        change(|| {
            // SAFETY: the layer is there.
            unsafe { api::layer::set_frame(self.layer.object(), frame) };
            // SAFETY: as above.
            unsafe { api::layer::set_frame(metal, within) };
            let [wide, high] = extent.pixels().map(f64::from);
            // SAFETY: as above.
            unsafe { api::metal::set_images(metal, Size { wide, high }) };
            for layer in [self.layer.object(), metal] {
                // SAFETY: as above.
                unsafe { api::layer::set_scale(layer, extent.scale) };
                // SAFETY: as above.
                let is_flipped = unsafe { api::layer::is_flipped(layer) };
                // The names of the corners are those of a layer whose places count from below.
                // SAFETY: the names are there from the start.
                let corner = unsafe { if is_flipped { api::LOWER_LEFT } else { api::UPPER_LEFT } };
                // SAFETY: the layer is there, and so is the name.
                unsafe { api::layer::set_gravity(layer, corner) };
            }
        });
    }

    /// Takes the keyboard for as long as it is told so, or gives it back.
    fn takes_keys(&self, view: Object, which: Takes) {
        self.takes.set(which);
        let takes = which != Takes::None;
        // SAFETY: the view is there.
        let window = unsafe { api::view::window(view) };
        // SAFETY: the window is there, or it is none.
        let first = unsafe { api::window::first(window) };
        if takes && first != view {
            // SAFETY: whoever has the keyboard is there, or it is none.
            let before = unsafe { Held::of(first) };
            *self.before.borrow_mut() = before;
            // SAFETY: as above.
            if !unsafe { api::window::is_key(window) } {
                // A host's panel may have it only once one of its views asks for it.
                // SAFETY: as above.
                unsafe { api::window::make_key(window) };
            }
            // SAFETY: both are there.
            unsafe { api::window::set_first(window, view) };
        } else if !takes && first == view {
            let before = self.before.take();
            // One that has left the window meanwhile has nothing more to do there. Without another one it is the
            // window's own.
            let before = before.filter(|before| is_in(before.object(), window));
            let before = before.as_ref().map_or(Object::NONE, Held::object);
            // SAFETY: as above, or it is none.
            unsafe { api::window::set_first(window, before) };
        }
    }

    /// Writes a text that the input method has ended, of which nothing is being written any more.
    fn write(&self, text: &str) {
        for sign in text.chars().filter_map(Event::written) {
            self.shared.hear(sign);
        }
        self.shared.compose(Composition::default());
    }

    /// Hears a key that is pressed, goes on or is let go, and says whether it is one of those that the view takes.
    fn key(&self, event: Object, presses: bool) -> bool {
        let takes = self.takes.get();
        let every = if takes == Takes::None {
            Vec::new()
        } else {
            meaning(event)
        };
        let is_own = !every.is_empty() && every.iter().all(|own| takes.has(own));
        // As it is let go, it has done what it does.
        if is_own && presses {
            for event in every {
                self.shared.hear(event);
            }
        }
        is_own
    }

    /// Does what the thread that draws has asked for.
    fn gives(&self, view: Object) {
        let Asked {
            points,
            picture,
            metal,
            attend,
            keys,
            copies,
            pastes,
            drops,
            writes,
        } = take(&mut *locked(&self.shared.asked));
        // As it gives the keyboard back an input method may well end what is being written.
        if drops && self.writes.take().is_some() {
            method::drop_it(self, view);
        }
        if let Some(keys) = keys {
            self.takes_keys(view, keys);
        }
        if writes.is_some() {
            self.writes.set(writes);
        }
        if let Some(text) = copies {
            board::copy(&text);
        }
        if let Some(text) = pastes.then(board::paste).flatten() {
            *locked(&self.shared.pasted) = Some(text);
            self.shared.hear(Event::Pasted);
        }
        if let Some([wide, high]) = points {
            // SAFETY: the view is there.
            unsafe { api::view::set_frame_size(view, Size { wide, high }) };
        }
        change(|| {
            if let Some(picture) = picture {
                // SAFETY: the layer is there, and so is the picture, which the layer holds from now on.
                unsafe { api::layer::set_contents(self.layer.object(), Object::new(picture.0)) };
            }
            let Some(draws) = metal else { return };
            let layer = self.metal.0.object();
            let number = if let Draws::Device(device, format, number) = draws {
                // SAFETY: the layer and the device are there.
                unsafe { api::metal::set_device(layer, device.object()) };
                // SAFETY: the layer is there.
                unsafe { api::metal::set_format(layer, format) };
                number
            } else {
                0
            };
            // SAFETY: as above.
            unsafe { api::layer::set_hidden(layer, number == 0) };
            self.shared.drawn.store(number, Ordering::Release);
        });
        let attends = self.attends.borrow().clone();
        if let Some(Attends(attend)) = attends.filter(|_| attend) {
            // It may well close the window, whose view the message that is being handed over holds.
            attend();
        }
    }
}

/// How many points a line of text has, by which AppKit scrolls for one notch.
const LINE: f64 = 10.0;

fn keys(event: Object) -> Modifiers {
    // SAFETY: the event is one of the pointer's or of the keyboard's.
    let keys = unsafe { api::event::keys(event) };
    Modifiers {
        shift: keys & api::SHIFT != 0,
        control: keys & api::COMMAND != 0,
        alt: keys & api::OPTION != 0,
    }
}

/// Whether something that hears of keys is a window, or one of the views in it.
fn is_in(who: Object, window: Object) -> bool {
    // SAFETY: the object is there, and so is the class.
    let is_view = unsafe { api::object::is_of(who, class(c"NSView")) };
    // SAFETY: the view is there.
    who == window || is_view && unsafe { api::view::window(who) } == window
}

/// What an event of the keyboard's writes: with the keys that are held, or, where that is asked for, but for all of them
/// but Shift.
fn text(event: Object, is_plain: bool) -> String {
    let text = if is_plain {
        // SAFETY: the event is one of the keyboard's.
        unsafe { api::event::plain(event) }
    } else {
        // SAFETY: as above.
        unsafe { api::event::written(event) }
    };
    read(text).unwrap_or_default()
}

/// What a text of the system's says, where there is one.
fn read(text: Object) -> Option<String> {
    // SAFETY: the text is there, or it is none.
    let bytes = unsafe { api::text::bytes(text) };
    // SAFETY: the bytes end with a 0, and are there until the thread's pool ends, which is after this.
    (!bytes.is_null()).then(|| unsafe { CStr::from_ptr(bytes) }.to_string_lossy().into_owned())
}

/// Whether Control is held. Command does here what it does elsewhere.
fn has_control(event: Object) -> bool {
    // SAFETY: the event is one of the pointer's or of the keyboard's.
    let keys = unsafe { api::event::keys(event) };
    keys & api::CONTROL != 0
}

/// What a key does: one thing, or more where it writes several signs, and nothing where the editor knows it not. What
/// goes with Control is the system's and the host's.
fn meaning(event: Object) -> Vec<Event> {
    /// The signs that AppKit has for the keys that write none.
    const OTHERS: std::ops::RangeInclusive<u32> = 0xf700..=0xf8ff;
    if has_control(event) {
        return Vec::new();
    }
    let keys = keys(event);
    let text = text(event, keys.control);
    let Some(first) = text.chars().next() else {
        return Vec::new();
    };
    let key = match u32::from(first) {
        api::RETURN | api::ENTER => Key::Enter,
        0x1b => Key::Escape,
        api::TAB | api::TAB_BACK => Key::Tab,
        api::BACK => Key::Backspace,
        api::DELETE => Key::Delete,
        api::TO_LEFT => Key::Left,
        api::TO_RIGHT => Key::Right,
        api::UPWARDS => Key::Up,
        api::DOWNWARDS => Key::Down,
        api::TO_HOME => Key::Home,
        api::TO_END => Key::End,
        api::PAGE_UP => Key::PageUp,
        api::PAGE_DOWN => Key::PageDown,
        sign if OTHERS.contains(&sign) => return Vec::new(),
        // With Command held a letter is a shortcut's.
        _ if keys.control && !keys.alt && first.is_ascii_graphic() => Key::Letter(first.to_ascii_lowercase()),
        _ if keys.control => return Vec::new(),
        _ => return text.chars().filter_map(Event::written).collect(),
    };
    vec![Event::Key(key, keys)]
}

/// What a view has, where it is there still.
///
/// # Safety
///
/// The object is a view of this file's, on the main thread.
unsafe fn own_of<'a>(view: Object) -> Option<&'a Own> {
    // SAFETY: the view is of such a class, as the caller says.
    let own = unsafe { own(view) };
    // SAFETY: the pointer is null, or one to what the view has until it goes, which it does on this thread.
    unsafe { own.cast_const().cast::<Own>().as_ref() }
}

macro_rules! presses {
    ($($name:ident: $what:ident($button:expr);)*) => {
        $(unsafe extern "C" fn $name(view: Object, _: Name, event: Object) {
            // SAFETY: the runtime calls it for such a view, on the main thread.
            if let Some(own) = unsafe { own_of(view) } {
                let button: fn(&Own, Object) -> Option<usize> = $button;
                if let Some(button) = button(own, event) {
                    own.$what(view, event, button);
                }
            }
        })*
    };
}

/// The first button with Control held is the second one.
#[expect(clippy::unnecessary_wraps, reason = "another button may be none of the editor's")]
fn first(own: &Own, event: Object) -> Option<usize> {
    own.first.set(usize::from(has_control(event)));
    Some(own.first.get())
}

fn other(_: &Own, event: Object) -> Option<usize> {
    // SAFETY: the event is one of a button's.
    (unsafe { api::event::button(event) } == 2).then_some(2)
}

presses! {
    first_down: presses(first);
    first_up: releases(|own, _| Some(own.first.get()));
    second_down: presses(|_, _| Some(1));
    second_up: releases(|_, _| Some(1));
    other_down: presses(other);
    other_up: releases(other);
}

unsafe extern "C" fn moved(view: Object, _: Name, event: Object) {
    // SAFETY: the runtime calls it for such a view, on the main thread.
    if let Some(own) = unsafe { own_of(view) } {
        own.moves(view, event);
    }
}

unsafe extern "C" fn left(view: Object, _: Name, _: Object) {
    // SAFETY: as above.
    if let Some(own) = unsafe { own_of(view) } {
        own.leaves();
    }
}

unsafe extern "C" fn scrolled(view: Object, _: Name, event: Object) {
    // SAFETY: as above.
    if let Some(own) = unsafe { own_of(view) } {
        own.scrolls(view, event);
    }
}

/// Hands an event on that the view has no use for.
///
/// # Safety
///
/// The view is of the class, and the class above has a method of the name that takes an event.
unsafe fn passes_on(view: Object, name: Name, event: Object) {
    type Function = unsafe extern "C" fn(*const c_void, Name, Object);
    // SAFETY: the function goes on with what has come.
    let send = |function: Function, view, name| unsafe { function(view, name, event) };
    // SAFETY: the type is that of the message's method, and the view is of the class.
    unsafe { above(view, views(), name, send) };
}

unsafe extern "C" fn key_down(view: Object, name: Name, event: Object) {
    let hears = |own: &Own| own.writes.get().is_some() && method::hear(own, view, event) || own.key(event, true);
    // SAFETY: the runtime calls it for such a view, on the main thread.
    if !unsafe { own_of(view) }.is_some_and(hears) {
        // SAFETY: as above.
        unsafe { passes_on(view, name, event) };
    }
}

unsafe extern "C" fn key_up(view: Object, name: Name, event: Object) {
    // SAFETY: as above.
    if !unsafe { own_of(view) }.is_some_and(|own| own.key(event, false)) {
        // SAFETY: as above.
        unsafe { passes_on(view, name, event) };
    }
}

/// A key with Command held comes to every view in a window before it comes to the menus, which would have it else.
unsafe extern "C" fn shortcut(view: Object, name: Name, event: Object) -> bool {
    type Function = unsafe extern "C" fn(*const c_void, Name, Object) -> bool;
    // SAFETY: as above.
    let window = unsafe { api::view::window(view) };
    // SAFETY: the window is there, or it is none.
    let is_first = unsafe { api::window::first(window) } == view;
    // SAFETY: as above.
    if is_first && unsafe { own_of(view) }.is_some_and(|own| own.key(event, true)) {
        return true;
    }
    // SAFETY: the function goes on with what has come.
    let send = |function: Function, view, name| unsafe { function(view, name, event) };
    // SAFETY: the type is that of the message's method, and the view is of the class.
    unsafe { above(view, views(), name, send) }
}

/// Whether a click or whoever goes from one view to the next has the view take the keyboard.
unsafe extern "C" fn takes_keys(view: Object, _: Name) -> bool {
    // SAFETY: as above.
    unsafe { own_of(view) }.is_some_and(|own| own.takes.get() != Takes::None)
}

/// Notes that the view has the keyboard from now on or has it no longer, as far as the class above agrees.
///
/// # Safety
///
/// The view is of the class, and the class above has a method of the name that takes nothing.
unsafe fn has_keys(view: Object, name: Name, has: bool) -> bool {
    type Function = unsafe extern "C" fn(*const c_void, Name) -> bool;
    // SAFETY: the function goes on with what has come.
    let send = |function: Function, view, name| unsafe { function(view, name) };
    // SAFETY: the type is that of the message's method, and the view is of the class.
    let is_so = unsafe { above(view, views(), name, send) };
    // SAFETY: this is the main thread, on which the runtime calls such methods.
    if let Some(own) = unsafe { own_of(view) }.filter(|_| is_so) {
        own.shared.hear(Event::Focused(has));
    }
    is_so
}

unsafe extern "C" fn comes_first(view: Object, name: Name) -> bool {
    // SAFETY: the runtime calls it for such a view.
    unsafe { has_keys(view, name, true) }
}

unsafe extern "C" fn is_first_no_longer(view: Object, name: Name) -> bool {
    // SAFETY: as above.
    unsafe { has_keys(view, name, false) }
}

/// The view has another size, by the class above first.
unsafe extern "C" fn sized(view: Object, name: Name, size: Size) {
    type Function = unsafe extern "C" fn(*const c_void, Name, Size);
    // SAFETY: the function goes on with what has come, and the view is of the class.
    let send = |function: Function, view, name| unsafe { function(view, name, size) };
    // It gives the layer the size too, which is not to go there by a movement.
    // SAFETY: the type is that of the message's method.
    change(|| unsafe { above(view, views(), name, send) });
    // SAFETY: the runtime calls it for such a view, on the main thread.
    if let Some(own) = unsafe { own_of(view) } {
        own.takes(view);
    }
}

/// The view lies in another window, or that one on another display.
unsafe extern "C" fn placed(view: Object, name: Name) {
    // SAFETY: as in [`gone`].
    unsafe { goes_on(view, views(), name) };
    // SAFETY: the runtime calls it for such a view, on the main thread.
    if let Some(own) = unsafe { own_of(view) } {
        own.takes(view);
    }
    // SAFETY: the view is there.
    unsafe { note_shade(view) };
}

/// The view is to be dark where it was light, or the other way round, by its window's word or the system's.
unsafe extern "C" fn shaded(view: Object, name: Name) {
    // SAFETY: as in [`gone`].
    unsafe { goes_on(view, views(), name) };
    // SAFETY: the view is there.
    unsafe { note_shade(view) };
    // SAFETY: the runtime calls it for such a view, on the main thread.
    if let Some(own) = unsafe { own_of(view) } {
        own.shared.caller.call();
    }
}

/// Whether the views lie in windows that are dark, 2, or light, 1, as the last one of which the system has said it does: 0
/// before any.
static SHADE: AtomicU8 = AtomicU8::new(0);

/// Notes which of the two a view is.
///
/// # Safety
///
/// The view is there, on the main thread.
unsafe fn note_shade(view: Object) {
    // SAFETY: the variables of the framework's.
    let names = unsafe { [api::LIGHT, api::DARK] };
    pool(|| {
        // SAFETY: the class is there, and so are both names.
        let names = unsafe { api::lists::of(class(c"NSArray"), names.as_ptr(), names.len()) };
        // SAFETY: the view is there.
        let own = unsafe { api::view::appearance(view) };
        // The nearest of the two, as there are others of more contrast; none where the view has none.
        // SAFETY: the appearance is there, or it is none, and so is the list.
        let best = unsafe { api::appearance::best(own, names) };
        if best != Object::NONE {
            // SAFETY: the variable of the framework's, and a text.
            let is_dark = unsafe { api::text::is(best, api::DARK) };
            SHADE.store(1 + u8::from(is_dark), Ordering::Release);
        }
    });
}

/// Whether the user would have everything dark or light, by the windows in which the views lie, which go by the system's
/// word where the host has none of its own.
#[derive(Debug, Default)]
pub struct Shade(());

impl Shade {
    /// By what the views have been told.
    #[must_use]
    pub const fn new() -> Self {
        Self(())
    }

    /// Whether everything is to be dark, as the system has said last: none before the first view.
    pub fn is_dark(&mut self) -> Option<bool> {
        SHADE.load(Ordering::Acquire).checked_sub(1).map(|own| own == 1)
    }
}

/// The thread that draws has asked for something.
unsafe extern "C" fn asked(view: Object, _: Name) {
    // SAFETY: as above.
    if let Some(own) = unsafe { own_of(view) } {
        own.gives(view);
    }
}

/// Hands a message on that brings nothing and has nothing come back.
///
/// # Safety
///
/// The object is of a class of this file's, and the class above has such a method.
unsafe fn goes_on(object: Object, class: Object, name: Name) {
    type Function = unsafe extern "C" fn(*const c_void, Name);
    // SAFETY: the function goes on with what has come.
    let send = |function: Function, object, name| unsafe { function(object, name) };
    // SAFETY: the type is that of the message's method, and the object is of the class.
    unsafe { above(object, class, name, send) };
}

unsafe extern "C" fn gone(view: Object, name: Name) {
    // SAFETY: the view is of such a class.
    let own = unsafe { own(view) }.cast::<Own>();
    // SAFETY: as above.
    unsafe { give_own(view, null_mut()) };
    if !own.is_null() {
        // SAFETY: the view has had it to itself, and has it no longer.
        drop(unsafe { Box::from_raw(own) });
    }
    // SAFETY: the view is of the class, and every class above has this method.
    unsafe { goes_on(view, views(), name) };
}

unsafe extern "C" fn yes(_: Object, _: Name) -> bool {
    true
}

unsafe extern "C" fn yes_to(_: Object, _: Name, _: Object) -> bool {
    true
}

/// The message by which the thread that draws has the main one see what it wants.
static ASKED: Known = Known::new(c"keptoneAsked");

/// The class of the views, which stays with the process, as somebody of the system's may hold a view longer than its
/// window is there.
fn views() -> Object {
    static CLASS: OnceLock<usize> = OnceLock::new();
    type Alone<R> = unsafe extern "C" fn(Object, Name) -> R;
    type With<A, R> = unsafe extern "C" fn(Object, Name, A) -> R;
    let class = CLASS.get_or_init(|| {
        let own = [
            Method::of::<With<Object, ()>>(c"mouseDown:", first_down),
            Method::of::<With<Object, ()>>(c"mouseUp:", first_up),
            Method::of::<With<Object, ()>>(c"rightMouseDown:", second_down),
            Method::of::<With<Object, ()>>(c"rightMouseUp:", second_up),
            Method::of::<With<Object, ()>>(c"otherMouseDown:", other_down),
            Method::of::<With<Object, ()>>(c"otherMouseUp:", other_up),
            Method::of::<With<Object, ()>>(c"mouseMoved:", moved),
            Method::of::<With<Object, ()>>(c"mouseDragged:", moved),
            Method::of::<With<Object, ()>>(c"rightMouseDragged:", moved),
            Method::of::<With<Object, ()>>(c"otherMouseDragged:", moved),
            Method::of::<With<Object, ()>>(c"mouseEntered:", moved),
            Method::of::<With<Object, ()>>(c"mouseExited:", left),
            Method::of::<With<Object, ()>>(c"scrollWheel:", scrolled),
            Method::of::<With<Object, ()>>(c"keyDown:", key_down),
            Method::of::<With<Object, ()>>(c"keyUp:", key_up),
            Method::of::<With<Object, bool>>(c"performKeyEquivalent:", shortcut),
            Method::of::<Alone<bool>>(c"acceptsFirstResponder", takes_keys),
            Method::of::<Alone<bool>>(c"becomeFirstResponder", comes_first),
            Method::of::<Alone<bool>>(c"resignFirstResponder", is_first_no_longer),
            Method::of::<With<Size, ()>>(c"setFrameSize:", sized),
            Method::of::<Alone<()>>(c"viewDidMoveToWindow", placed),
            Method::of::<Alone<()>>(c"viewDidChangeBackingProperties", placed),
            Method::of::<Alone<()>>(c"viewDidChangeEffectiveAppearance", shaded),
            Method::of::<Alone<()>>(c"keptoneAsked", asked),
            Method::of::<Alone<()>>(c"dealloc", gone),
            // Its places count from its upper left corner, it hides what lies below, and the click that has its window
            // come to the front is one on it too.
            Method::of::<Alone<bool>>(c"isFlipped", yes),
            Method::of::<Alone<bool>>(c"isOpaque", yes),
            Method::of::<With<Object, bool>>(c"acceptsFirstMouse:", yes_to),
        ];
        let methods: Vec<Method> = own.into_iter().chain(method::messages()).collect();
        // SAFETY: each function takes what comes with its message, and stays with the process, as this file does.
        let class = unsafe { register("KeptoneView", c"NSView", &methods, &[c"NSTextInputClient"]) };
        class.unwrap_or(Object::NONE).raw().expose_provenance()
    });
    Object::new(std::ptr::with_exposed_provenance_mut(*class))
}

/// What the display's word comes to, on the thread that draws.
#[derive(Debug, Default)]
struct Ticks {
    /// Whether somebody waits for it.
    is_asked: AtomicBool,
    has_come: AtomicBool,
    is_paused: AtomicBool,
}

unsafe extern "C" fn ticks(clock: Object, _: Name, link: Object) {
    // SAFETY: the object is of the class below, whose objects have such a pointer.
    let own = unsafe { own(clock) }.cast_const().cast::<Ticks>();
    // SAFETY: the object has it until it goes, which it does not while this is called.
    let Some(ticks) = (unsafe { own.as_ref() }) else { return };
    if ticks.is_asked.swap(false, Ordering::AcqRel) {
        ticks.has_come.store(true, Ordering::Release);
        stop();
    } else {
        // Nobody has wanted this one.
        ticks.is_paused.store(true, Ordering::Release);
        // SAFETY: the clock that calls is there.
        unsafe { api::clock::set_paused(link, true) };
    }
}

unsafe extern "C" fn ticks_gone(clock: Object, name: Name) {
    // SAFETY: the object is of the class below.
    let own = unsafe { own(clock) }.cast_const().cast::<Ticks>();
    if !own.is_null() {
        // SAFETY: the object has held it, and does no longer.
        unsafe { Arc::decrement_strong_count(own) };
    }
    // SAFETY: the object is of the class, and every class above has this method.
    unsafe { goes_on(clock, listeners(), name) };
}

/// The class of what a display's clock calls.
fn listeners() -> Object {
    static CLASS: OnceLock<usize> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let methods = [
            Method::of::<unsafe extern "C" fn(Object, Name, Object)>(c"keptoneTick:", ticks),
            Method::of::<unsafe extern "C" fn(Object, Name)>(c"dealloc", ticks_gone),
        ];
        // SAFETY: as in [`views`].
        let class = unsafe { register("KeptoneTicks", c"NSObject", &methods, &[]) };
        class.unwrap_or(Object::NONE).raw().expose_provenance()
    });
    Object::new(std::ptr::with_exposed_provenance_mut(*class))
}

static TICK: Known = Known::new(c"keptoneTick:");

/// Whether a system has windows of a kind, of the one that there is here: views within the host's.
pub fn has(system: System, is_floating: bool) -> bool {
    system == System::AppKit && !is_floating
}

/// The one that there is.
pub fn given(is_floating: bool) -> Option<System> {
    (!is_floating).then_some(System::AppKit)
}

/// None, as each view has its display's.
pub const fn scale(_: System) -> Option<f64> {
    None
}

/// The languages that the user would have the system speak, one rather than the next, by tags such as `ja-JP`.
#[must_use]
pub fn languages() -> Vec<String> {
    pool(|| {
        // SAFETY: the class is there.
        let every = unsafe { api::locales::languages(class(c"NSLocale")) };
        // SAFETY: a list, or none, of which there is nothing.
        let count = unsafe { api::list::count(every) };
        let name = |place| {
            // SAFETY: a place in the list.
            let own = unsafe { api::list::at(every, place) };
            // SAFETY: a text.
            let bytes = unsafe { api::text::bytes(own) };
            // SAFETY: the bytes end with a 0, and are there as long as the pool around this.
            (!bytes.is_null()).then(|| unsafe { CStr::from_ptr(bytes) }.to_string_lossy().into_owned())
        };
        (0..count).filter_map(name).collect()
    })
}

/// None, as above.
pub const fn scale_at(_: Other) -> Option<f64> {
    None
}

/// What the main thread keeps of a window: the view goes with this, which has to be let go on
/// that thread.
#[derive(Debug)]
pub struct Owner(Held);

/// It is let go on the main thread, by whoever has it, and nothing is asked of the view anywhere else.
// SAFETY: as above.
unsafe impl Send for Owner {}

impl Drop for Owner {
    fn drop(&mut self) {
        let view = self.0.object();
        // Whoever else of the system's holds the view, as a message to it does that has yet to come, nothing is done for
        // the window any more.
        // SAFETY: the view is there, and this is the main thread.
        if let Some(own) = unsafe { own_of(view) } {
            own.takes_keys(view, Takes::None);
            drop(own.attends.take());
        }
        // SAFETY: as above.
        unsafe { api::view::remove(view) };
    }
}

/// A window that is to go to the thread that draws, and is there already on the main one.
#[derive(Debug)]
pub struct Opening(Window);

impl Opening {
    /// A view of so many points within one of the host's, on the main thread; none where the
    /// system has no such window.
    #[must_use]
    pub fn new(system: System, other: Option<Other>, title: Option<&str>, size: [u32; 2]) -> Option<Self> {
        if system != System::AppKit || title.is_some() {
            return None;
        }
        let other = Object::new(std::ptr::with_exposed_provenance_mut(other?.get().get()));
        pool(|| Window::within(other, size.map(f64::from))).map(Self)
    }

    /// Takes what the main thread, which is this one, is to do whenever another one asks for it,
    /// by what this gives: for as long as the window is there, and as the thread comes to it. None
    /// where a system's window has no thread of its own, or it has been given something before.
    #[must_use]
    pub fn attend_by(&self, attend: impl Fn() + 'static) -> Option<Attendant> {
        let view = self.0.view;
        // SAFETY: the view is there, and this is the main thread.
        let own = unsafe { own_of(view.0) }?;
        let mut attends = own.attends.borrow_mut();
        if attends.is_some() {
            return None;
        }
        *attends = Some(Attends(Rc::new(attend)));
        Some(Attendant {
            shared: Arc::clone(&self.0.shared),
            view,
        })
    }

    /// The window, on the thread that draws.
    #[must_use]
    pub fn window(self) -> Option<Window> {
        let window = self.0;
        // SAFETY: the name of the mode, which is there from the start.
        let mode = unsafe { api::DEFAULT_MODE };
        pool(|| {
            // SAFETY: the class is there.
            let run_loop = unsafe { api::run_loops::own(class(c"NSRunLoop")) };
            // SAFETY: the clock is there, and so are this thread's loop and its mode.
            unsafe { api::clock::add(window.clock.0.object(), run_loop, mode) };
        });
        Some(window)
    }
}

/// What has the main thread do what it has been given for that ([`Opening::attend_by`]). It goes
/// before the window does.
#[derive(Debug, Clone)]
pub struct Attendant {
    shared: Arc<Shared>,
    view: View,
}

impl Attendant {
    /// Asks for it, on any thread: once for all who ask before it is done.
    pub fn call(&self) {
        if !locked(&self.shared.asked).attend {
            self.view.ask(&self.shared, |asked| asked.attend = true);
        }
    }
}

/// A display's clock, which this thread alone asks for something once it is on its loop.
#[derive(Debug)]
struct Clock(Held);

// SAFETY: it goes from the main thread, which makes it, to the one that draws, and is that one's from then on.
unsafe impl Send for Clock {}

impl Drop for Clock {
    fn drop(&mut self) {
        // SAFETY: the clock is there, and this is the thread on whose loop it is.
        unsafe { api::clock::end(self.0.object()) };
    }
}

/// A window, as the thread that draws has it.
#[derive(Debug)]
pub struct Window {
    shared: Arc<Shared>,
    metal: Images,
    ticks: Arc<Ticks>,
    clock: Clock,
    called: Called,
    /// Until somebody asks for it, and the view, which stays longer than this.
    owner: Option<Owner>,
    view: View,
    extent: Extent,
    /// Which keys it has been told to take, and where the user writes.
    takes: Takes,
    writes: Option<Part>,
}

/// The view, which is sent nothing but what the main thread is to do. It is there as long as the window and whoever draws
/// on it are.
#[derive(Clone, Copy, Debug)]
struct View(Object);

// SAFETY: as above.
unsafe impl Send for View {}

impl View {
    /// Has the main thread give what is asked for, as soon as it comes to that.
    fn ask(self, shared: &Shared, what: impl FnOnce(&mut Asked)) {
        what(&mut locked(&shared.asked));
        pool(|| {
            // SAFETY: the view is there, and the message has it stay until it has been handed over; it has the method,
            // which takes nothing.
            unsafe { api::object::perform_on_main(self.0, ASKED.name(), Object::NONE, false) };
        });
    }
}

impl Window {
    fn within(other: Object, points: [f64; 2]) -> Option<Self> {
        let (mut waiting, caller) = Called::new().ok()?;
        let frame = Rect {
            at: Point::default(),
            size: Size {
                wide: points[0],
                high: points[1],
            },
        };
        let layer = |name| {
            // SAFETY: the class is there, or it is none.
            let made = unsafe { api::class::alloc(class(name)) };
            // SAFETY: what has just been made, or none.
            let made = unsafe { api::object::init(made) };
            // SAFETY: the message gives a holder of it.
            unsafe { Held::given(made) }
        };
        let (layer, metal) = (layer(c"CALayer")?, Images(layer(c"CAMetalLayer")?));
        for layer in [&layer, &metal.0].map(Held::object) {
            // SAFETY: the layer is there.
            unsafe { api::layer::set_opaque(layer, true) };
        }
        colour(metal.0.object());
        // SAFETY: as above.
        unsafe { api::layer::set_hidden(metal.0.object(), true) };
        // SAFETY: both layers are there.
        unsafe { api::layer::add(layer.object(), metal.0.object()) };
        let extent = Extent { points, scale: 1.0 };
        let shared = Arc::new(Shared {
            extent: Mutex::new(extent),
            asked: Mutex::default(),
            places: AtomicU32::new(0),
            drawn: AtomicU32::new(0),
            heard: Mutex::default(),
            caller,
            pasted: Mutex::default(),
            composition: Mutex::default(),
        });
        let own = Box::new(Own {
            shared: Arc::clone(&shared),
            layer: layer.clone(),
            metal: metal.clone(),
            held: Cell::default(),
            first: Cell::default(),
            is_over: Cell::default(),
            attends: RefCell::default(),
            takes: Cell::default(),
            before: RefCell::default(),
            writes: Cell::default(),
            is_left_to_the_view: Cell::default(),
        });
        // SAFETY: the class is there, or it is none.
        let made = unsafe { api::class::alloc(views()) };
        // SAFETY: what has just been made, or none.
        let made = unsafe { api::view::init(made, frame) };
        // SAFETY: the message gives a holder of it.
        let owner = Owner(unsafe { Held::given(made) }?);
        let view = owner.0.object();
        // SAFETY: the view is of a class that has such a pointer, and has it to itself.
        unsafe { give_own(view, Box::into_raw(own).cast()) };
        // The view's layer is the one that it is given where it has none yet as it is told to want one.
        // SAFETY: the view and the layer are there.
        unsafe { api::view::set_layer(view, layer.object()) };
        // SAFETY: the view is there.
        unsafe { api::view::set_wants_layer(view, true) };
        // Until there is a frame of the view's own size it shows the last one, which stays as large as it is and at the
        // upper left corner, and ends where the view does: by the view, as AppKit may give the layer what is the view's,
        // and by the layer.
        // SAFETY: as above.
        unsafe { api::view::set_placement(view, api::AT_THE_UPPER_LEFT) };
        // SAFETY: as above.
        unsafe { api::view::set_clips(view, true) };
        // SAFETY: the layer is there.
        unsafe { api::layer::set_clips(layer.object(), true) };
        track(view, frame)?;
        // SAFETY: both views are there, and this is the main thread, as the host calls on it.
        unsafe { api::view::add(other, view) };
        // SAFETY: the view has just been given it.
        if let Some(own) = unsafe { own_of(view) } {
            own.takes(view);
        }
        let ticks = Arc::new(Ticks::default());
        let clock = clock(view, &ticks)?;
        let extent = *locked(&shared.extent);
        // It has heard of its display as it came to lie in the host's, and nobody has to ask it for that.
        locked(&shared.heard).clear();
        waiting.take();
        Some(Self {
            shared,
            metal,
            ticks,
            clock,
            called: waiting,
            owner: Some(owner),
            view: View(view),
            extent,
            takes: Takes::None,
            writes: None,
        })
    }

    /// What the main thread is to keep, once.
    pub fn owner(&mut self) -> Option<Owner> {
        self.owner.take()
    }

    /// Its pixels across and down, as it last heard.
    #[must_use]
    pub fn size(&self) -> [u32; 2] {
        self.extent.pixels()
    }

    /// The pixels of the display for each of the editor's own, which are points.
    #[must_use]
    pub const fn scale(&self) -> Option<f64> {
        Some(self.extent.scale)
    }

    /// Not here, where the system hears of everything at once.
    #[must_use]
    pub const fn is_unsettled(&self) -> bool {
        false
    }

    /// None, as the desktop draws every window's frame here.
    #[must_use]
    pub const fn bar(&self) -> Option<Bar> {
        None
    }

    /// Nothing, as above.
    pub const fn draw_bar(&mut self, _: [u32; 2], _: &[u32]) {}

    /// Hears that a frame has been shown on it, for which nothing waits here.
    pub const fn shown(&mut self) {}

    /// Whether a graphics processor may draw on it, as on every window here.
    #[must_use]
    pub const fn has_place(&self) -> bool {
        true
    }

    /// What a renderer draws on by a graphics processor, for as long as it does.
    #[must_use]
    pub fn place(&self) -> Option<Place> {
        Some(Place {
            number: self.shared.places.fetch_add(1, Ordering::Relaxed) + 1,
            shared: Arc::clone(&self.shared),
            metal: self.metal.clone(),
            view: self.view,
        })
    }

    /// Adds what the window has heard since it was last asked.
    pub fn events(&mut self, heard: &mut Vec<Event>) {
        self.called.take();
        heard.append(&mut locked(&self.shared.heard));
        // What the view is told of its size it notes before it says so.
        self.extent = *locked(&self.shared.extent);
        if self.ticks.has_come.swap(false, Ordering::AcqRel) {
            heard.push(Event::Due);
        }
    }

    /// Asks to be told once by [`Event::Due`] when the display takes the next frame.
    pub fn ask(&mut self) {
        self.tick();
    }

    /// Asks for the same with no frame to show.
    pub fn tick(&mut self) {
        self.ticks.is_asked.store(true, Ordering::Release);
        if self.ticks.is_paused.swap(false, Ordering::AcqRel) {
            // SAFETY: the clock is there, and this is its thread.
            unsafe { api::clock::set_paused(self.clock.0.object(), false) };
        }
    }

    /// Takes the keyboard for as long as it is told of keys that the user has a use for in the
    /// window, and gives it back then to whoever had it before. Only meanwhile it hears of keys,
    /// by [`Event::Key`] and [`Event::Written`], and only of those: the others are the host's,
    /// the space bar first of all.
    pub fn take_keys(&mut self, takes: Takes) {
        if std::mem::replace(&mut self.takes, takes) != takes {
            self.view.ask(&self.shared, |asked| asked.keys = Some(takes));
        }
    }

    /// Has the system's clipboard have a text, for whoever pastes it.
    pub fn copy(&mut self, text: &str) {
        self.view
            .ask(&self.shared, |asked| asked.copies = Some(text.to_owned()));
    }

    /// Asks for the text that is on the system's clipboard: [`Event::Pasted`] says that it has come, where there is any.
    pub fn paste(&mut self) {
        self.view.ask(&self.shared, |asked| asked.pastes = true);
    }

    /// The text that has come, once.
    pub fn pasted(&mut self) -> Option<String> {
        locked(&self.shared.pasted).take()
    }

    /// Has the user write by the system's input method, for as long as there is a place at which a text of words is
    /// written: the part of the window where the cursor stands, beside which the method lays what it has to choose from.
    /// Where there is none any more, what has not been ended is lost ([`Self::composed`]).
    pub fn write_at(&mut self, place: Option<Part>) {
        if std::mem::replace(&mut self.writes, place) == place {
            return;
        }
        let point = |side: u32| f64::from(side) / self.extent.scale;
        let place = place.map(|[left, top, right, bottom]| Rect {
            at: Point {
                x: point(left),
                y: point(top),
            },
            size: Size {
                wide: point(right.saturating_sub(left)),
                high: point(bottom.saturating_sub(top)),
            },
        });
        self.view.ask(&self.shared, |asked| {
            asked.drops |= place.is_none();
            asked.writes = place;
        });
    }

    /// What the user is writing by the input method, as [`Event::Composed`] has said last.
    #[must_use]
    pub fn composed(&self) -> Composition {
        locked(&self.shared.composition).clone()
    }

    /// Gives it another size in points, of which it hears by [`Event::Resized`].
    pub fn resize(&mut self, size: [u32; 2]) {
        self.view
            .ask(&self.shared, |asked| asked.points = Some(size.map(f64::from)));
    }

    /// Asks for the word for the next frame and shows a picture of so many pixels across and
    /// down, whose rows lie one after another, each pixel as 0xffRRGGBB: all of it, whatever
    /// has changed. False where the system has no memory for it.
    pub fn show(&mut self, picture: &[u32], size: [u32; 2], _: &[Part]) -> bool {
        self.ask();
        let picture = Picture::new(picture, size);
        let is_there = picture.is_some();
        if is_there {
            self.view.ask(&self.shared, |asked| asked.picture = picture);
        }
        is_there
    }
}

/// Has Metal's layer say that its images are sRGB's, from which the system makes the display's own colours.
fn colour(metal: Object) {
    // SAFETY: the name is there from the start.
    let name = unsafe { api::SRGB };
    // SAFETY: as above.
    let space = unsafe { api::CGColorSpaceCreateWithName(name) };
    // SAFETY: the layer is there, and holds the space from now on, or there is none.
    unsafe { api::metal::set_space(metal, space) };
    // SAFETY: this has held it, and does no longer.
    unsafe { api::CGColorSpaceRelease(space) };
}

/// Has a view hear of the pointer wherever that is over it, whichever window is in front.
fn track(view: Object, frame: Rect) -> Option<()> {
    let options = api::ENTERS | api::MOVES | api::ALWAYS | api::ALL_OF_IT;
    // SAFETY: the class is there, or it is none.
    let area = unsafe { api::class::alloc(class(c"NSTrackingArea")) };
    // SAFETY: what has just been made, or none; the view is there, and holds the area rather than the other way round.
    let area = unsafe { api::area::init(area, frame, options, view, Object::NONE) };
    // SAFETY: the message gives a holder of it.
    let area = unsafe { Held::given(area) }?;
    // SAFETY: the view and the area are there.
    unsafe { api::view::track(view, area.object()) };
    Some(())
}

/// The clock of the display on which a view is.
fn clock(view: Object, ticks: &Arc<Ticks>) -> Option<Clock> {
    // SAFETY: the class is there, or it is none.
    let listener = unsafe { api::class::alloc(listeners()) };
    // SAFETY: what has just been made, or none.
    let listener = unsafe { api::object::init(listener) };
    // SAFETY: the message gives a holder of it.
    let listener = unsafe { Held::given(listener) }?;
    let ticks = Arc::into_raw(Arc::clone(ticks)).cast_mut().cast();
    // SAFETY: the object is of a class that has such a pointer, which holds what it points to.
    unsafe { give_own(listener.object(), ticks) };
    // SAFETY: the view and the object, which the clock holds, are there, and the object has the method, which takes the
    // clock.
    let clock = unsafe { api::view::clock(view, listener.object(), TICK.name()) };
    // SAFETY: the clock is there until the pool ends, or it is none.
    unsafe { Held::of(clock) }.map(Clock)
}

/// A picture of Core Graphics' of its own pixels.
#[derive(Debug)]
struct Picture(*mut c_void);

// SAFETY: a picture does not change, and may be used and let go on any thread.
unsafe impl Send for Picture {}

impl Picture {
    fn new(pixels: &[u32], [wide, high]: [u32; 2]) -> Option<Self> {
        let [wide, high] = [wide, high].map(|side| usize::try_from(side).unwrap_or(0));
        let pixels = pixels
            .get(..wide.checked_mul(high)?)
            .filter(|pixels| !pixels.is_empty())?;
        let bytes: Vec<u8> = pixels.iter().flat_map(|pixel| pixel.to_ne_bytes()).collect();
        let bytes = data(&bytes);
        // SAFETY: the bytes are there, or none.
        let provider = unsafe { api::CGDataProviderCreateWithCFData(bytes.cast()) };
        // SAFETY: this has held them, and does no longer, as whoever provides them does.
        unsafe { release(bytes.cast()) };
        // SAFETY: the name is there from the start.
        let name = unsafe { api::SRGB };
        // SAFETY: as above.
        let space = unsafe { api::CGColorSpaceCreateWithName(name) };
        let row = 4 * wide;
        // SAFETY: there are so many bytes, whose colours are of this space, or whatever is not there is null.
        let image = unsafe {
            api::CGImageCreate(
                wide,
                high,
                8,
                32,
                row,
                space,
                api::PIXELS,
                provider,
                null(),
                false,
                api::AS_IT_IS,
            )
        };
        // SAFETY: this has held it, and does no longer.
        unsafe { api::CGColorSpaceRelease(space) };
        // SAFETY: as above.
        unsafe { api::CGDataProviderRelease(provider) };
        (!image.is_null()).then_some(Self(image))
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: this has held it, and does no longer.
        unsafe { api::CGImageRelease(self.0) };
    }
}

/// What who draws by a graphics processor has of a window, which shows what is drawn there for
/// as long as this is there. The window stays longer.
#[derive(Debug)]
pub struct Place {
    number: u32,
    shared: Arc<Shared>,
    metal: Images,
    view: View,
}

impl Place {
    /// Has the layer give images that a device of Metal's draws on, in one of its formats, and the
    /// window show them.
    pub fn draw_by(&self, device: Held, format: usize) {
        let draws = Draws::Device(device, format, self.number);
        self.view.ask(&self.shared, |asked| asked.metal = Some(draws));
    }

    /// The layer, a `CAMetalLayer`, once it gives such images, each with as many pixels as the
    /// view has as the layer gives it.
    #[must_use]
    pub fn raw(&self) -> Option<Object> {
        let is_drawn = self.shared.drawn.load(Ordering::Acquire) == self.number;
        is_drawn.then(|| self.metal.0.object())
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.view.ask(&self.shared, |asked| asked.metal = Some(Draws::Nobody));
    }
}

/// Waits until one of some windows has heard something, until somebody calls, or until
/// a time. It may end before: whoever waits asks each of them. A view that is to be dark or light from now on calls for its
/// window.
pub fn wait(windows: &mut [&mut Window], caller: Option<&Called>, _: Option<&Shade>, until: Option<Instant>) {
    for called in caller.into_iter().chain(windows.iter().map(|window| &window.called)) {
        called.join();
    }
    let now = Instant::now();
    pool(|| run(until.map(|until| until.saturating_duration_since(now))));
}

/// A length in pixels, the nearest whole one.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0 below 0, and far below 2³²"
)]
fn pixels(length: f64) -> u32 {
    (length.round() as u32).max(1)
}

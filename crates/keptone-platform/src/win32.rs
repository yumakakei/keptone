// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A window on Windows (docs/DESIGN.md §8.1): a child of the host's window, or one of
//! its own.
//!
//! A window of Windows' belongs to the thread that has made it: its messages come to that
//! one alone, and nobody else can destroy it. So it is opened on the host's main thread,
//! where the host fetches the messages, and has two halves. Its procedure, on that thread,
//! notes what it hears; the thread that draws takes that from there, and shows the pixels.
//! Neither waits for the other: what the thread that draws wants of the window it sends as
//! a message. The [`Owner`] stays with the thread that has opened the window, which goes
//! with it.
//!
//! Within it lies another window, of the same size and hidden, for who draws by a graphics
//! processor: a window on which that has once shown anything shows no pixels any more that
//! are given to it otherwise \[DXGI-FLIP\]. A [`Place`] is a word that somebody draws there,
//! and as long as there is one it is seen. The pointer goes past it, as it takes no part in
//! anything.
//!
//! The keyboard is the host's but for as long as the window takes it. Then the window has the
//! system's focus, hands on to whoever had it before every key that it has no use for, and
//! gives it back to that one in the end. The system's input methods are for a text of words
//! alone: in the field of a value they would have a Japanese user write its digits in two steps.

mod api;
mod board;
mod method;
mod shade;

use crate::{Bar, Button, Composition, Event, Key, Modifiers, Other, Part, Point, Pointer, System, Takes};
use keptone_sys::wait::{Called, Caller, signalled};
pub use shade::Shade;
use std::cell::{Cell, OnceCell};
use std::ffi::c_void;
use std::fmt;
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::ptr::{null, null_mut, with_exposed_provenance, without_provenance, without_provenance_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Asks a window to have so many pixels across and down, which come with it.
const RESIZE: u32 = api::OWN;
/// Asks a window to show the one within it or to hide that, 1 or 0.
const REVEAL: u32 = api::OWN + 1;
/// Asks a window's thread to do what it has been given for that.
const ATTEND: u32 = api::OWN + 2;
/// Asks a window to take the keyboard or to give it back, 1 or 0.
const KEYS: u32 = api::OWN + 3;
/// Asks a window to have the clipboard have what has been copied in it, or to take the clipboard's text.
const COPY: u32 = api::OWN + 4;
const PASTE: u32 = api::OWN + 5;
/// Tells a window where its user writes a text of words, by the edges of that part of it, two in each of the numbers that
/// come with this, or that nobody does.
const WRITES: u32 = api::OWN + 6;
const WRITES_NOTHING: u32 = api::OWN + 7;
/// Those of which that message tells, by the number that comes with it.
const TAKES: [Takes; 5] = [Takes::None, Takes::Ways, Takes::Numbers, Takes::Text, Takes::Words];

/// What both threads have of a window.
#[derive(Debug)]
struct Shared {
    /// The window, null before it has been made and once it has gone.
    window: AtomicPtr<c_void>,
    /// The one within it for who draws by a graphics processor, null before it has been made and once it goes.
    within: AtomicPtr<c_void>,
    pace: Mutex<Option<Pace>>,
    heard: Mutex<Vec<Event>>,
    caller: Caller,
    /// Whether the window's thread has been asked to do what it has been given, and has yet to begin with it.
    is_asked: AtomicBool,
    /// A text on its way to the clipboard, and one that has come from there.
    copied: Mutex<Option<String>>,
    pasted: Mutex<Option<String>>,
    /// What the user is writing by the system's input method.
    composition: Mutex<Composition>,
}

/// What a window's thread does when another one asks for it.
struct Attends(Rc<dyn Fn()>);

impl fmt::Debug for Attends {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("Attends")
    }
}

/// What says when the display takes another frame of who draws by a graphics processor.
#[derive(Debug)]
struct Pace {
    /// Signalled once for each that it takes.
    object: Arc<OwnedHandle>,
    /// Whether it has been, and there has been no frame since.
    is_free: bool,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn window(&self) -> *mut c_void {
        self.window.load(Ordering::Acquire)
    }

    /// Whether the display takes another frame, where something says so.
    fn is_free(&self) -> Option<bool> {
        let mut pace = locked(&self.pace);
        let pace = pace.as_mut()?;
        pace.is_free = pace.is_free || signalled(&[pace.object.as_handle()], Some(Duration::ZERO)).is_some();
        Some(pace.is_free)
    }

    /// Notes that it does, by a signal that has been taken, or that it has been given one.
    fn free(&self, is_free: bool) {
        if let Some(pace) = &mut *locked(&self.pace) {
            pace.is_free = is_free;
        }
    }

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

/// What the window's procedure has, on the window's own thread.
#[derive(Debug)]
struct Own {
    shared: Arc<Shared>,
    /// Where the pointer is, if it is over the window or has pressed a button on it.
    over: Cell<Option<[i32; 2]>>,
    /// Which of [`BUTTONS`] are down since they have been pressed on the window.
    held: Cell<[bool; 3]>,
    /// What the thread does when another one asks for it, if anything.
    attends: OnceCell<Attends>,
    /// Which keys the window takes, and who had the keyboard before, null where nobody did.
    takes: Cell<Takes>,
    before: Cell<*mut c_void>,
    /// The first half of a sign that comes in two.
    half: Cell<Option<u16>>,
    /// Whether the window has the system's input method.
    has_method: Cell<bool>,
}

const BUTTONS: [Button; 3] = [Button::Primary, Button::Secondary, Button::Middle];

/// The procedure of every window here.
///
/// # Safety
///
/// The system calls it on the window's own thread, with what each message has by its documentation.
unsafe extern "system" fn hears(window: *mut c_void, what: u32, w: usize, l: isize) -> isize {
    if what == api::MADE {
        // SAFETY: the message comes with the place of what the window is made with.
        let made = unsafe { with_exposed_provenance::<api::Made>(l.cast_unsigned()).read() };
        // The one within another hears nothing.
        if !made.about.is_null() {
            // SAFETY: what [`Window::new`] gives with a window is such a thing, and is there meanwhile.
            unsafe { Rc::increment_strong_count(made.about.cast::<Own>()) };
            let own = made.about.expose_provenance().cast_signed();
            // SAFETY: the window is there, and has room for a number of its own.
            unsafe { api::SetWindowLongPtrW(window, api::USER_DATA, own) };
        }
    }
    // SAFETY: the window is there, and has room for a number of its own.
    let own = unsafe { api::GetWindowLongPtrW(window, api::USER_DATA) };
    let raw = with_exposed_provenance::<Own>(own.cast_unsigned());
    if !raw.is_null() {
        // The window may go while it hears of something, and with it what it has.
        // SAFETY: the window has a holder of it, from the message above until its last one below.
        unsafe { Rc::increment_strong_count(raw) };
        // SAFETY: this is the holder that has just been counted.
        let own = unsafe { Rc::from_raw(raw) };
        if what == api::GONE {
            // SAFETY: the window is there still.
            unsafe { api::SetWindowLongPtrW(window, api::USER_DATA, 0) };
            // SAFETY: the window's own holder, which nobody finds any more.
            unsafe { Rc::decrement_strong_count(raw) };
            own.shared.window.store(null_mut(), Ordering::Release);
            own.shared.hear(Event::Closed);
        } else if let Some(answer) = own.hear(window, what, w, l) {
            return answer;
        }
    }
    // SAFETY: the message goes on as it has come.
    unsafe { api::DefWindowProcW(window, what, w, l) }
}

impl Own {
    fn tell(&self, pointer: Pointer) {
        self.shared.hear(Event::Pointer(pointer));
    }

    /// Hears a message, and answers it where the system has nothing to do with it.
    fn hear(&self, window: *mut c_void, what: u32, w: usize, l: isize) -> Option<isize> {
        match what {
            api::PAINT => {
                // SAFETY: the window is there. All of it is to be drawn by the other thread.
                unsafe { api::ValidateRect(window, null()) };
                self.shared.hear(Event::Lost);
            }
            // Nobody draws a ground for it.
            api::ERASE => return Some(1),
            api::SIZED if w != api::MINIMIZED => {
                let size = sides_of(window);
                let [wide, high] = size.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
                let how = api::KEEP_PLACE | api::KEEP_ORDER | api::KEEP_ACTIVE;
                // SAFETY: the window within is there, or there is none, which the system passes over.
                unsafe { api::SetWindowPos(self.within(), null_mut(), 0, 0, wide, high, how) };
                self.shared.hear(Event::Resized(size));
            }
            REVEAL => {
                let how = if w == 0 { api::HIDE } else { api::SHOW_AS_IT_IS };
                // SAFETY: as above.
                unsafe { api::ShowWindow(self.within(), how) };
                // Whatever was drawn before that, nobody has seen it.
                self.shared.hear(Event::Lost);
            }
            api::GOING => {
                // The one within goes after this, and who draws on it is to know why that fails.
                self.shared.within.store(null_mut(), Ordering::Release);
                return None;
            }
            KEYS => self.takes_keys(window, TAKES.get(w).copied().unwrap_or_default()),
            COPY => {
                let text = locked(&self.shared.copied).take();
                text.and_then(|text| board::copy(window, &text));
            }
            PASTE => {
                if let Some(text) = board::paste(window) {
                    *locked(&self.shared.pasted) = Some(text);
                    self.shared.hear(Event::Pasted);
                }
            }
            api::HAS_KEYS => self.shared.hear(Event::Focused(true)),
            api::HAS_NO_KEYS => self.shared.hear(Event::Focused(false)),
            // A host whose windows are dialogues asks before it takes some of them itself.
            api::WHICH_KEYS if self.takes.get() != Takes::None => return Some(api::EVERY_KEY),
            api::KEY_DOWN | api::KEY_UP => self.key(window, what, w, l),
            api::WRITTEN => self.writes(w),
            api::MOVED => self.moves(window, place(l), keys(w)),
            api::LEFT if !self.held.get().contains(&true) => self.leaves(),
            api::PRIMARY_DOWN => self.presses(window, 0, w, l),
            api::SECONDARY_DOWN => self.presses(window, 1, w, l),
            api::MIDDLE_DOWN => self.presses(window, 2, w, l),
            api::PRIMARY_UP => self.releases(window, 0, w, l),
            api::SECONDARY_UP => self.releases(window, 1, w, l),
            api::MIDDLE_UP => self.releases(window, 2, w, l),
            // The window that has the pointer from now on may be the same one, as another button is pressed on it.
            api::TAKEN if l.cast_unsigned() != window.addr() => self.loses(),
            api::WHEEL => self.scrolls(window, [0.0, -1.0], w, l),
            api::WHEEL_ACROSS => self.scrolls(window, [1.0, 0.0], w, l),
            api::RESCALED_WITHIN => self.shared.hear(Event::Rescaled(scale_of(window))),
            api::RESCALED => {
                // SAFETY: the message comes with the place of the edges at which the window looks on the other display
                // as it did.
                let edges = unsafe { with_exposed_provenance::<api::Edges>(l.cast_unsigned()).read() };
                let [wide, high] = [edges.right - edges.left, edges.bottom - edges.top];
                let how = api::KEEP_ORDER | api::KEEP_ACTIVE;
                // SAFETY: the window is there.
                unsafe { api::SetWindowPos(window, null_mut(), edges.left, edges.top, wide, high, how) };
                self.shared.hear(Event::Rescaled(scale_of(window)));
            }
            ATTEND => {
                self.shared.is_asked.store(false, Ordering::Release);
                if let Some(Attends(attend)) = self.attends.get() {
                    // What it is given may well close the window.
                    Rc::clone(attend)();
                }
            }
            RESIZE => fit(
                window,
                [w, l.cast_unsigned()].map(|side| i32::try_from(side).unwrap_or(i32::MAX)),
            ),
            _ => return self.hear_the_method(window, what, w, l),
        }
        Some(0)
    }

    /// Hears a message of the system's input method, or where the window's user writes by that, and answers it likewise.
    fn hear_the_method(&self, window: *mut c_void, what: u32, w: usize, l: isize) -> Option<isize> {
        match what {
            WRITES => {
                if !self.has_method.replace(true) {
                    method::give(window, true);
                }
                let [[left, top], [right, bottom]] = [w, l.cast_unsigned()].map(halves);
                method::lie_beside(window, [left, top, right, bottom]);
            }
            WRITES_NOTHING => {
                if self.has_method.replace(false) {
                    method::give(window, false);
                    self.shared.compose(Composition::default());
                }
            }
            // What is being written is seen in the window itself, and nowhere else.
            api::METHOD_COMES => {
                let shown = isize::try_from(api::SHOWS_THE_TEXT).unwrap_or(0);
                // SAFETY: the message goes on as it has come, but for that.
                return Some(unsafe { api::DefWindowProcW(window, what, w, l & !shown) });
            }
            api::METHOD_BEGINS => {}
            api::METHOD_WRITES => {
                let (ended, composition) = method::said(window, l);
                for sign in ended.chars().filter_map(Event::written) {
                    self.shared.hear(sign);
                }
                if let Some(composition) = composition {
                    self.shared.compose(composition);
                }
            }
            api::METHOD_ENDS => {
                self.shared.compose(Composition::default());
                return None;
            }
            _ => return None,
        }
        Some(0)
    }

    fn within(&self) -> *mut c_void {
        self.shared.within.load(Ordering::Acquire)
    }

    fn moves(&self, window: *mut c_void, at: [i32; 2], keys: Modifiers) {
        let before = self.over.replace(Some(at));
        if before.is_none() {
            let mut track = api::Track {
                size: bytes_of::<api::Track>(),
                what: api::TELL_LEAVING,
                window,
                time: 0,
            };
            // The system says that the pointer has left where it has been asked to, once.
            // SAFETY: the window is there, and what is asked says its own size.
            unsafe { api::TrackMouseEvent(&raw mut track) };
        }
        // The system tells of the same place again and again.
        if before != Some(at) {
            self.tell(Pointer::Moved(point(at), keys));
        }
    }

    fn leaves(&self) {
        if self.over.take().is_some() {
            self.tell(Pointer::Left);
        }
    }

    /// Takes the keyboard for as long as it is told so, or gives it back.
    fn takes_keys(&self, window: *mut c_void, which: Takes) {
        self.takes.set(which);
        let takes = which != Takes::None;
        // SAFETY: the function takes nothing.
        let has = unsafe { api::GetFocus() };
        if takes && has != window {
            self.before.set(has);
            // SAFETY: the window is there, and this is its thread.
            unsafe { api::SetFocus(window) };
        } else if !takes && has == window {
            let around = self.host(window);
            self.before.set(null_mut());
            // SAFETY: the system knows whether the other is there still.
            let has_been = unsafe { api::SetFocus(around) };
            if has_been.is_null() {
                // SAFETY: the window is there.
                let parent = unsafe { api::GetParent(window) };
                // SAFETY: as above.
                unsafe { api::SetFocus(parent) };
            }
        }
    }

    /// Who had the keyboard before the window, or the window around it.
    fn host(&self, window: *mut c_void) -> *mut c_void {
        let before = self.before.get();
        if before.is_null() {
            // SAFETY: the window is there.
            unsafe { api::GetParent(window) }
        } else {
            before
        }
    }

    /// What a key does that is pressed, goes on or is let go: one of those that the window takes, or the host's. One that
    /// writes a sign says so by another message.
    fn key(&self, window: *mut c_void, what: u32, w: usize, l: isize) {
        if w == api::OF_THE_METHOD {
            return;
        }
        let keys = held();
        let own = meaning(w, keys).map(|key| Event::Key(key, keys));
        let takes = self.takes.get();
        let is_own = match (own, takes) {
            (Some(own), _) => takes.has(&own),
            (None, Takes::Text | Takes::Words) => writes(w, keys, takes),
            (None, Takes::Numbers) => sign_of(w, l).is_some_and(|sign| takes.has(&Event::Written(sign))),
            (None, Takes::None | Takes::Ways) => false,
        };
        if is_own {
            // As it is let go, it has done what it does.
            if let Some(own) = own.filter(|_| what == api::KEY_DOWN) {
                self.shared.hear(own);
            }
            return;
        }
        let host = self.host(window);
        if !host.is_null() {
            // SAFETY: the window is there or has gone, which the system knows.
            unsafe { api::PostMessageW(host, what, w, l) };
        }
    }

    /// Hears a sign that keys have written, or a half of one.
    fn writes(&self, w: usize) {
        let Ok(unit) = u16::try_from(w) else { return };
        let units = self.half.take().into_iter().chain([unit]);
        let mut half = None;
        for sign in char::decode_utf16(units) {
            match sign {
                Ok(sign) => {
                    // A half before it was half of nothing.
                    half = None;
                    let written = Event::written(sign).filter(|own| self.takes.get().has(own));
                    if let Some(written) = written {
                        self.shared.hear(written);
                    }
                }
                Err(alone) => half = Some(alone.unpaired_surrogate()),
            }
        }
        self.half.set(half);
    }

    fn presses(&self, window: *mut c_void, button: usize, w: usize, l: isize) {
        let at = place(l);
        self.moves(window, at, keys(w));
        // Whoever comes back to the window has it take the keyboard again.
        let takes = self.takes.get();
        if takes != Takes::None {
            self.takes_keys(window, takes);
        }
        // The pointer is heard of beyond the window's sides until the last button is let go.
        // SAFETY: the window is there, and this is its thread.
        unsafe { api::SetCapture(window) };
        let mut held = self.held.get();
        held[button] = true;
        self.held.set(held);
        self.tell(Pointer::Pressed(BUTTONS[button], point(at), keys(w)));
    }

    fn releases(&self, window: *mut c_void, button: usize, w: usize, l: isize) {
        let at = place(l);
        let mut held = self.held.get();
        // One that has been pressed elsewhere is none of the window's.
        if !std::mem::take(&mut held[button]) {
            return;
        }
        self.held.set(held);
        self.moves(window, at, keys(w));
        self.tell(Pointer::Released(BUTTONS[button], point(at)));
        if !held.contains(&true) {
            // SAFETY: this is the window's thread.
            unsafe { api::ReleaseCapture() };
            let is_within = at
                .into_iter()
                .zip(sides_of(window))
                .all(|(at, side)| u32::try_from(at).is_ok_and(|at| at < side));
            if !is_within {
                self.leaves();
            }
        }
    }

    /// Another window has taken the pointer to itself: what was held here is no longer.
    fn loses(&self) {
        let (held, at) = (self.held.take(), self.over.get());
        let let_go = BUTTONS
            .into_iter()
            .zip(held)
            .filter_map(|(button, held)| held.then_some(button));
        for (button, at) in let_go.zip(at.into_iter().cycle()) {
            self.tell(Pointer::Released(button, point(at)));
        }
        if held.contains(&true) {
            self.leaves();
        }
    }

    fn scrolls(&self, window: *mut c_void, [across, down]: [f64; 2], w: usize, l: isize) {
        // The place comes as one of the screen, and how far in the upper half of the other number.
        let [x, y] = place(l);
        let mut at = api::Place { x, y };
        // SAFETY: the window is there, and so is the place.
        unsafe { api::ScreenToClient(window, &raw mut at) };
        let [_, turned] = place(w.cast_signed());
        let notches = f64::from(turned) / f64::from(api::NOTCH);
        let by = [across * notches, down * notches];
        self.tell(Pointer::Scrolled(by, point([at.x, at.y]), keys(w)));
    }
}

/// The two numbers of 32 bits that one that comes with a message has.
fn halves(number: usize) -> [u32; 2] {
    let all = u64::try_from(number).unwrap_or(0);
    [all & 0xffff_ffff, all >> 32].map(|half| u32::try_from(half).unwrap_or(0))
}

/// The two numbers in the lower half of a message's, a place's in most of them.
fn place(number: isize) -> [i32; 2] {
    let [a, b, c, d, ..] = number.to_le_bytes();
    [[a, b], [c, d]].map(|half| i32::from(i16::from_le_bytes(half)))
}

fn point(at: [i32; 2]) -> Point {
    at.map(f64::from)
}

/// The keys that are held as a message of the pointer's comes.
fn keys(w: usize) -> Modifiers {
    Modifiers {
        shift: w & api::WITH_SHIFT != 0,
        control: w & api::WITH_CONTROL != 0,
        // SAFETY: the function takes any key's number.
        alt: unsafe { api::GetKeyState(api::ALT) } < 0,
    }
}

/// The keys that are held as a message of the keyboard's comes.
fn held() -> Modifiers {
    // SAFETY: the function takes any key's number.
    let [shift, control, alt] = [api::SHIFT, api::CONTROL, api::ALT].map(|key| unsafe { api::GetKeyState(key) } < 0);
    Modifiers { shift, control, alt }
}

/// What a key does by the system's number for it, where that is not to write a sign.
fn meaning(key: usize, keys: Modifiers) -> Option<Key> {
    Some(match key {
        api::RETURN => Key::Enter,
        api::ESCAPE => Key::Escape,
        api::TAB => Key::Tab,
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
        // With Control held a letter or a digit is a shortcut's, by the number that it has as a sign. With Alt as well it
        // may write another one.
        _ if keys.control && !keys.alt => {
            let sign = u8::try_from(key).ok().filter(u8::is_ascii_alphanumeric)?;
            Key::Letter(char::from(sign.to_ascii_lowercase()))
        }
        _ => return None,
    })
}

/// The sign that a key writes with no other held, 0 where it writes none; one that waits for another one to stand on has the
/// highest bit as well.
fn sign_alone(key: u32) -> u32 {
    /// Those of the block of digits, from its 0 on, of which not every map says them.
    const BLOCK: &[u8; 16] = b"0123456789*+,-./";
    let number = key.checked_sub(api::BLOCK).and_then(|own| usize::try_from(own).ok());
    if let Some(sign) = number.and_then(|own| BLOCK.get(own)) {
        return u32::from(*sign);
    }
    // SAFETY: the function takes any number.
    unsafe { api::MapVirtualKeyW(key, api::TO_SIGN) }
}

/// Whether a key writes a sign, with these held, for which a window that takes a text has a use.
fn writes(key: usize, keys: Modifiers, takes: Takes) -> bool {
    let sign = sign_alone(u32::try_from(key).unwrap_or(0));
    let is_one = sign > u32::from(' ') || sign == u32::from(' ') && takes == Takes::Words;
    is_one && (keys.alt || !keys.control)
}

/// The sign that a key writes as it comes by a message, with the keys held that are, and where it writes one alone.
fn sign_of(key: usize, l: isize) -> Option<char> {
    let mut held = [0; 256];
    // SAFETY: the place has room for the state of every key.
    unsafe { api::GetKeyboardState(held.as_mut_ptr()) };
    let [_, _, place, more, ..] = l.to_le_bytes();
    let place = u32::from(place) | u32::from(more & 1) << 8;
    let (key, mut units) = (u32::try_from(key).ok()?, [0; 4]);
    // SAFETY: the state is there, and so is the room for so many units.
    let count = unsafe { api::ToUnicode(key, place, held.as_ptr(), units.as_mut_ptr(), 4, api::KEEPS_ACCENTS) };
    (count == 1).then_some(u32::from(units[0])).and_then(char::from_u32)
}

/// The bytes of a structure, by which the system knows which one it is.
fn bytes_of<T>() -> u32 {
    u32::try_from(size_of::<T>()).unwrap_or(0)
}

/// A window's pixels across and down, without its frame.
fn sides_of(window: *mut c_void) -> [u32; 2] {
    let mut edges = EDGES;
    // SAFETY: the window is there or has gone, which the system knows, and so is the place for the edges.
    unsafe { api::GetClientRect(window, &raw mut edges) };
    [edges.right, edges.bottom].map(|side| u32::try_from(side).unwrap_or(0).max(1))
}

const EDGES: api::Edges = api::Edges {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};

/// The pixels of the display for each of the editor's own at so many dots an inch.
fn scale_by(dots: u32) -> f64 {
    let dots = if dots == 0 { api::USUAL_DOTS } else { dots };
    f64::from(dots) / f64::from(api::USUAL_DOTS)
}

fn scale_of(window: *mut c_void) -> f64 {
    // SAFETY: the window is there or has gone, which the system knows.
    scale_by(unsafe { api::GetDpiForWindow(window) })
}

/// Whether a system has windows of a kind, of the one that there is here.
pub fn has(system: System, _: bool) -> bool {
    system == System::Win32
}

/// The one that there is.
#[expect(clippy::unnecessary_wraps, reason = "another system may have none")]
pub const fn given(_: bool) -> Option<System> {
    Some(System::Win32)
}

/// The scale of the display that the desktop has first.
pub fn scale(system: System) -> Option<f64> {
    // SAFETY: the function takes nothing.
    (system == System::Win32).then(|| scale_by(unsafe { api::GetDpiForSystem() }))
}

/// The languages that the user would have the system speak, one rather than the next, by tags such as `ja-JP`.
#[must_use]
pub fn languages() -> Vec<String> {
    names().unwrap_or_default()
}

fn names() -> Option<Vec<String>> {
    let (mut count, mut long) = (0, 0);
    // SAFETY: the places for how many there are and how long their names are, and none for the names.
    let is_told = unsafe { api::GetUserPreferredUILanguages(api::BY_NAMES, &raw mut count, null_mut(), &raw mut long) };
    let mut names = vec![0; usize::try_from(long).ok().filter(|_| is_told != 0)?];
    // SAFETY: as above, with a place for the names that is as long as the system has just said.
    let is_told =
        unsafe { api::GetUserPreferredUILanguages(api::BY_NAMES, &raw mut count, names.as_mut_ptr(), &raw mut long) };
    let every = names.split(|sign| *sign == 0).filter(|name| !name.is_empty());
    (is_told != 0).then(|| every.map(String::from_utf16_lossy).collect())
}

/// The scale of the display on which a window lies.
#[expect(clippy::unnecessary_wraps, reason = "another system may have none")]
pub fn scale_at(other: Other) -> Option<f64> {
    Some(scale_of(without_provenance_mut(other.get().get())))
}

/// Gives a window so many pixels across and down, and its frame around them where it has one.
fn fit(window: *mut c_void, [wide, high]: [i32; 2]) {
    // SAFETY: the window is there.
    let [a, b, c, d, ..] = unsafe { api::GetWindowLongPtrW(window, api::STYLE) }.to_le_bytes();
    let style = u32::from_le_bytes([a, b, c, d]);
    let mut edges = api::Edges {
        right: wide.max(1),
        bottom: high.max(1),
        ..EDGES
    };
    if style & api::WITHIN == 0 {
        // SAFETY: the window is there.
        let dots = unsafe { api::GetDpiForWindow(window) };
        // SAFETY: the edges are there.
        unsafe { api::AdjustWindowRectExForDpi(&raw mut edges, style, 0, 0, dots) };
    }
    let [wide, high] = [edges.right - edges.left, edges.bottom - edges.top];
    let how = api::KEEP_PLACE | api::KEEP_ORDER | api::KEEP_ACTIVE;
    // SAFETY: the window is there.
    unsafe { api::SetWindowPos(window, null_mut(), 0, 0, wide, high, how) };
}

/// Where the plugin's file lies in memory, by which the system tells its windows' class from others' of the name.
fn module() -> *mut c_void {
    (&raw const api::__ImageBase).cast_mut().cast()
}

/// The name of the windows' class.
const NAME: [u16; 8] = [0x4b, 0x65, 0x70, 0x74, 0x6f, 0x6e, 0x65, 0];

/// A word that the windows' class is there. It comes with the first one and goes with the last, as the system keeps a
/// class for a file that has gone, and the plugin's may go right after.
#[derive(Debug)]
struct Class;

/// How many of these words there are.
static CLASS: Mutex<usize> = Mutex::new(0);

impl Class {
    fn new() -> Option<Self> {
        let mut words = locked(&CLASS);
        if *words == 0 {
            // SAFETY: the system's own arrow, by its number.
            let cursor = unsafe { api::LoadCursorW(null_mut(), without_provenance(api::ARROW)) };
            let class = api::Class {
                size: bytes_of::<api::Class>(),
                style: 0,
                procedure: hears,
                more: 0,
                more_each: 0,
                module: module(),
                icon: null_mut(),
                cursor,
                ground: null_mut(),
                menu: null(),
                name: NAME.as_ptr(),
                small: null_mut(),
            };
            // SAFETY: the class says its own size, and its name and its procedure are there for as long as the file.
            if unsafe { api::RegisterClassExW(&raw const class) } == 0 {
                return None;
            }
        }
        *words += 1;
        Some(Self)
    }
}

impl Drop for Class {
    fn drop(&mut self) {
        let mut words = locked(&CLASS);
        *words -= 1;
        if *words == 0 {
            // SAFETY: the name is there, and the class has no window left.
            unsafe { api::UnregisterClassW(NAME.as_ptr(), module()) };
        }
    }
}

/// What the thread that has opened a window keeps of it: the window goes with this, which
/// has to be let go on that thread.
#[derive(Debug)]
pub struct Owner {
    shared: Arc<Shared>,
    _class: Class,
}

impl Drop for Owner {
    fn drop(&mut self) {
        let window = self.shared.window();
        if !window.is_null() {
            // The system hides a window before it goes, and has the one around it take its keyboard then.
            // SAFETY: the window is there, as it has not said that it goes, and is this thread's.
            unsafe { api::SendMessageW(window, KEYS, 0, 0) };
            // SAFETY: as above.
            unsafe { api::DestroyWindow(window) };
        }
    }
}

/// What who draws by a graphics processor has of a window, which shows what is drawn there
/// for as long as this is there.
#[derive(Debug)]
pub struct Place(Arc<Shared>);

impl Place {
    /// The window to draw on, `HWND`, null once it goes.
    #[must_use]
    pub fn raw(&self) -> *mut c_void {
        self.0.within.load(Ordering::Acquire)
    }

    /// Takes an object of the system's that is signalled once for each frame that the
    /// display takes, by which the window says from now on when it takes the next one.
    pub fn go_by(&self, object: OwnedHandle) {
        *locked(&self.0.pace) = Some(Pace {
            object: Arc::new(object),
            is_free: false,
        });
    }

    /// Whether the display takes another frame, which it is about to be given then.
    #[must_use]
    pub fn takes(&self) -> bool {
        let takes = self.0.is_free().unwrap_or(true);
        self.0.free(false);
        takes
    }

    fn reveal(&self, is_seen: bool) {
        // SAFETY: the window is there or has gone, which the system knows.
        unsafe { api::PostMessageW(self.0.window(), REVEAL, usize::from(is_seen), 0) };
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *locked(&self.0.pace) = None;
        self.reveal(false);
    }
}

/// A window that is to go to the thread that draws, and is there already here.
#[derive(Debug)]
pub struct Opening(Window);

impl Opening {
    /// A window of so many pixels within one of the host's, or, where it has a title, a
    /// floating one, which is kept above the host's where there is one. On the thread of
    /// the host's window; none where the system has no such window.
    #[must_use]
    pub fn new(system: System, other: Option<Other>, title: Option<&str>, size: [u32; 2]) -> Option<Self> {
        let window = match title {
            _ if system != System::Win32 => None,
            Some(title) => Window::floating(other, title, size),
            None => Window::within(other?, size),
        };
        window.map(Self)
    }

    /// Takes what the window's thread, which is this one, is to do whenever another one asks for
    /// it, by what this gives: for as long as the window is there, and as its thread comes to it.
    /// None where a system's window has no thread of its own, or it has been given something
    /// before.
    #[must_use]
    pub fn attend_by(&self, attend: impl Fn() + 'static) -> Option<Attendant> {
        let window = self.0.shared.window();
        // SAFETY: the window is there, and has room for a number of its own.
        let own = unsafe { api::GetWindowLongPtrW(window, api::USER_DATA) };
        // SAFETY: the window has a holder of it until it goes, which it does on this thread, and nobody changes it.
        let own = unsafe { with_exposed_provenance::<Own>(own.cast_unsigned()).as_ref() }?;
        own.attends.set(Attends(Rc::new(attend))).ok()?;
        Some(Attendant(Arc::clone(&self.0.shared)))
    }

    /// The window, on the thread that draws.
    #[must_use]
    pub fn window(self) -> Option<Window> {
        Some(self.0)
    }
}

/// What has a window's own thread do what it has been given for that ([`Opening::attend_by`]).
#[derive(Debug, Clone)]
pub struct Attendant(Arc<Shared>);

impl Attendant {
    /// Asks for it, on any thread: once for all who ask before it is done.
    pub fn call(&self) {
        if !self.0.is_asked.swap(true, Ordering::AcqRel) {
            // SAFETY: the window is there or has gone, which the system knows.
            unsafe { api::PostMessageW(self.0.window(), ATTEND, 0, 0) };
        }
    }
}

/// A window, as the thread that draws has it.
#[derive(Debug)]
pub struct Window {
    shared: Arc<Shared>,
    called: Called,
    /// Until somebody asks for it.
    owner: Option<Owner>,
    size: [u32; 2],
    /// When the display takes the next frame, where somebody has asked to be told.
    due: Option<Due>,
    /// Which keys it has been told to take.
    takes: Takes,
    /// Where the user writes, as that one has been told last.
    writes: Option<Part>,
}

/// When the display takes the next frame.
#[derive(Clone, Copy, Debug)]
enum Due {
    /// At a time, by the desktop's word.
    At(Instant),
    /// As the window's [`Pace`] says, or at a time where that says nothing.
    Told(Instant),
}

impl Due {
    const fn latest(self) -> Instant {
        match self {
            Self::At(time) | Self::Told(time) => time,
        }
    }
}

/// How long a display may take no frame before whoever draws looks for the reason: a window that nobody sees has none
/// taken, and a graphics processor that is lost takes none.
const LONGEST: Duration = Duration::from_secs(1);

impl Window {
    /// Opens a window of so many pixels within one of the host's, by its number, on the
    /// thread of that one. None where there is no such window, or the system has no more.
    #[must_use]
    pub fn within(parent: Other, size: [u32; 2]) -> Option<Self> {
        Self::new(Some(parent), None, size)
    }

    /// Opens one of its own with a title, which the system keeps above another one where
    /// there is one.
    #[must_use]
    pub fn floating(above: Option<Other>, title: &str, size: [u32; 2]) -> Option<Self> {
        Self::new(above, Some(title), size)
    }

    fn new(other: Option<Other>, title: Option<&str>, size: [u32; 2]) -> Option<Self> {
        let class = Class::new()?;
        let (waiting, caller) = Called::new().ok()?;
        let shared = Arc::new(Shared {
            window: AtomicPtr::default(),
            within: AtomicPtr::default(),
            pace: Mutex::default(),
            heard: Mutex::default(),
            caller,
            is_asked: AtomicBool::default(),
            copied: Mutex::default(),
            pasted: Mutex::default(),
            composition: Mutex::default(),
        });
        let own = Rc::new(Own {
            shared: Arc::clone(&shared),
            over: Cell::default(),
            held: Cell::default(),
            attends: OnceCell::new(),
            takes: Cell::default(),
            before: Cell::new(null_mut()),
            half: Cell::default(),
            has_method: Cell::default(),
        });
        let is_framed = title.is_some();
        let (style, at) = if is_framed {
            (api::FRAMED, api::ANYWHERE)
        } else {
            (api::WITHIN | api::SHOWN | api::BESIDE_OTHERS, 0)
        };
        let title: Vec<u16> = title.unwrap_or_default().encode_utf16().chain([0]).collect();
        let sides = size.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
        let other = other.map_or(null_mut(), |other| without_provenance_mut(other.get().get()));
        // SAFETY: the class is there, and so are the names and what the window's procedure takes a holder of.
        let window = unsafe {
            api::CreateWindowExW(
                0,
                NAME.as_ptr(),
                title.as_ptr(),
                style,
                at,
                at,
                sides[0],
                sides[1],
                other,
                null_mut(),
                module(),
                Rc::as_ptr(&own).cast(),
            )
        };
        if window.is_null() {
            return None;
        }
        let [wide, high] = sides_of(window).map(|side| i32::try_from(side).unwrap_or(i32::MAX));
        let style = api::WITHIN | api::DEAF;
        // SAFETY: the class and the window are there, and nothing comes with this one.
        let within = unsafe {
            let (none, title) = (null_mut(), title.as_ptr());
            api::CreateWindowExW(
                api::UNTOLD,
                NAME.as_ptr(),
                title,
                style,
                0,
                0,
                wide,
                high,
                window,
                none,
                module(),
                null(),
            )
        };
        // Nobody writes in it yet.
        method::give(window, false);
        shared.within.store(within, Ordering::Release);
        shared.window.store(window, Ordering::Release);
        let owner = Owner {
            shared: Arc::clone(&shared),
            _class: class,
        };
        if is_framed {
            // Its frame's width is known once it is on a display.
            fit(window, sides);
            // SAFETY: the window is there.
            unsafe { api::ShowWindow(window, api::SHOW) };
        }
        Some(Self {
            shared,
            called: waiting,
            owner: Some(owner),
            size: sides_of(window),
            due: None,
            takes: Takes::None,
            writes: None,
        })
    }

    /// What the thread that has opened it is to keep, once.
    pub fn owner(&mut self) -> Option<Owner> {
        self.owner.take()
    }

    /// Its pixels across and down, as it last heard.
    #[must_use]
    pub const fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The pixels of the display for each of the editor's own, where the desktop says.
    #[must_use]
    pub fn scale(&self) -> Option<f64> {
        Some(scale_of(self.shared.window()))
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

    /// What a renderer draws on by a graphics processor, for as long as it does. The window hears
    /// that what it showed is lost once that is seen, and once it is seen no more. None where
    /// the window has gone.
    #[must_use]
    pub fn place(&self) -> Option<Place> {
        let place = Place(Arc::clone(&self.shared));
        place.reveal(true);
        Some(place).filter(|place| !place.raw().is_null())
    }

    /// Adds what the window has heard since it was last asked.
    pub fn events(&mut self, heard: &mut Vec<Event>) {
        self.called.take();
        let mut new = std::mem::take(&mut *locked(&self.shared.heard));
        // It hears of the size that it is opened with too.
        new.retain(|event| !matches!(event, Event::Resized(size) if *size == self.size));
        for event in &new {
            if let Event::Resized(size) = event {
                self.size = *size;
            }
        }
        heard.append(&mut new);
        let is_due = self.due.is_some_and(|due| {
            due.latest() <= Instant::now() || matches!(due, Due::Told(_)) && self.shared.is_free() != Some(false)
        });
        if is_due {
            self.due = None;
            heard.push(Event::Due);
        }
    }

    /// Asks to be told once by [`Event::Due`] when the display takes the next frame.
    pub fn ask(&mut self) {
        self.tick();
    }

    /// Asks for the same with no frame to show.
    pub fn tick(&mut self) {
        if self.due.is_none() {
            self.due = Some(if self.shared.is_free() == Some(false) {
                Due::Told(after(LONGEST))
            } else {
                Due::At(refresh())
            });
        }
    }

    /// Takes the keyboard for as long as it is told of keys that the user has a use for in the
    /// window, and gives it back then to whoever had it before. Only meanwhile it hears of keys,
    /// by [`Event::Key`] and [`Event::Written`], and only of those: the others are the host's,
    /// the space bar first of all.
    pub fn take_keys(&mut self, takes: Takes) {
        if std::mem::replace(&mut self.takes, takes) != takes {
            let which = TAKES.iter().position(|own| *own == takes).unwrap_or(0);
            // SAFETY: the window is there or has gone, which the system knows.
            unsafe { api::PostMessageW(self.shared.window(), KEYS, which, 0) };
        }
    }

    /// Has the system's clipboard have a text, for whoever pastes it.
    pub fn copy(&mut self, text: &str) {
        *locked(&self.shared.copied) = Some(text.to_owned());
        // SAFETY: the window is there or has gone, which the system knows.
        unsafe { api::PostMessageW(self.shared.window(), COPY, 0, 0) };
    }

    /// Asks for the text that is on the system's clipboard: [`Event::Pasted`] says that it has come, where there is any.
    pub fn paste(&mut self) {
        // SAFETY: as above.
        unsafe { api::PostMessageW(self.shared.window(), PASTE, 0, 0) };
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
        let both = |low: u32, high: u32| usize::try_from(u64::from(low) | u64::from(high) << 32).unwrap_or(0);
        let (what, w, l) = place.map_or((WRITES_NOTHING, 0, 0), |[left, top, right, bottom]| {
            (WRITES, both(left, top), both(right, bottom).cast_signed())
        });
        // SAFETY: the window is there or has gone, which the system knows.
        unsafe { api::PostMessageW(self.shared.window(), what, w, l) };
    }

    /// What the user is writing by the input method, as [`Event::Composed`] has said last.
    #[must_use]
    pub fn composed(&self) -> Composition {
        locked(&self.shared.composition).clone()
    }

    /// Gives it another size, of which it hears by [`Event::Resized`].
    pub fn resize(&mut self, size: [u32; 2]) {
        let [wide, high] = size.map(|side| isize::try_from(side).unwrap_or(isize::MAX));
        // SAFETY: the window is there or has gone, which the system knows.
        unsafe { api::PostMessageW(self.shared.window(), RESIZE, wide.cast_unsigned(), high) };
    }

    /// Asks for the word for the next frame and shows parts of a picture of so many pixels
    /// across and down, whose rows lie one after another, each pixel as 0xffRRGGBB: the
    /// whole of it at first and at another size. False where the window takes none at the
    /// moment.
    pub fn show(&mut self, picture: &[u32], [width, _]: [u32; 2], parts: &[Part]) -> bool {
        self.ask();
        let window = self.shared.window();
        if window.is_null() {
            return false;
        }
        // SAFETY: the window is there or has gone, which the system knows.
        let ground = unsafe { api::GetDC(window) };
        if ground.is_null() {
            return false;
        }
        let index = |place: u32| usize::try_from(place).unwrap_or(usize::MAX);
        let mut is_whole = true;
        for [left, top, right, bottom] in parts {
            let rows = index(*top).saturating_mul(index(width))..index(*bottom).saturating_mul(index(width));
            let Some(rows) = picture.get(rows).filter(|_| *right <= width) else {
                is_whole = false;
                continue;
            };
            let [wide, high] = [width, bottom - top].map(|side| i32::try_from(side).unwrap_or(0));
            let about = api::Picture {
                size: bytes_of::<api::Picture>(),
                wide,
                // Below 0 where the first row is the upper one.
                high: -high,
                planes: 1,
                bits: 32,
                coding: api::PLAIN,
                bytes: 0,
                wide_metre: 0,
                high_metre: 0,
                used: 0,
                important: 0,
            };
            let [x, y] = [left, top].map(|side| i32::try_from(*side).unwrap_or(i32::MAX));
            let (across, down) = (right - left, bottom - top);
            // SAFETY: the ground is the window's, and the picture has so many rows of so many pixels, four bytes each.
            let shown = unsafe {
                api::SetDIBitsToDevice(
                    ground,
                    x,
                    y,
                    across,
                    down,
                    x,
                    0,
                    0,
                    down,
                    rows.as_ptr().cast(),
                    &raw const about,
                    api::PLAIN_COLOURS,
                )
            };
            is_whole &= shown != 0 || across == 0 || down == 0;
        }
        // SAFETY: the ground is this thread's, from the window above.
        unsafe { api::ReleaseDC(window, ground) };
        is_whole
    }
}

/// How long a frame takes where the desktop does not say.
const FRAME: Duration = Duration::from_micros(16_667);

fn after(time: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(time).unwrap_or(now)
}

/// When the desktop next takes what the windows show, by its own word for its display.
fn refresh() -> Instant {
    after(until_refresh().unwrap_or(FRAME))
}

fn until_refresh() -> Option<Duration> {
    let (mut count, mut each) = (0, 0);
    // SAFETY: the place for the count is there.
    unsafe { api::QueryPerformanceCounter(&raw mut count) };
    // SAFETY: the place for how many of them a second has is there.
    unsafe { api::QueryPerformanceFrequency(&raw mut each) };
    let mut timing: api::Timing = [0; size_of::<api::Timing>()];
    timing[..4].copy_from_slice(&bytes_of::<api::Timing>().to_ne_bytes());
    // SAFETY: the structure is there and says its own size, and no window is named.
    let result = unsafe { api::DwmGetCompositionTimingInfo(null_mut(), &raw mut timing) };
    let number = |at: usize| Some(i64::from_ne_bytes(timing.get(at..at + 8)?.try_into().ok()?));
    let (period, last) = (number(api::TIMING_PERIOD)?, number(api::TIMING_REFRESH)?);
    // From a refresh in a thousandth of a second to one in a second.
    let is_known = result >= 0 && each > 0 && (each / 1000..=each).contains(&period) && period > 0;
    is_known.then(|| {
        let left = period - count.wrapping_sub(last).rem_euclid(period);
        Duration::from_secs_f64(real(left) / real(each))
    })
}

/// A count of the system's clock.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the clock's counts within a second are far below 2⁵³"
)]
const fn real(count: i64) -> f64 {
    count as f64
}

/// Waits until one of some windows has heard something, until somebody calls, until the system may have another word on
/// whether everything is to be dark, or until a time. It may end before: whoever waits asks each of them.
pub fn wait(windows: &mut [&mut Window], caller: Option<&Called>, shade: Option<&Shade>, until: Option<Instant>) {
    let until = windows
        .iter()
        .filter_map(|window| window.due.map(Due::latest))
        .chain(until)
        .min();
    // Those that wait for the word that their displays take a frame.
    let paces: Vec<_> = windows
        .iter()
        .filter(|window| matches!(window.due, Some(Due::Told(_))))
        .filter_map(|window| {
            let object = locked(&window.shared.pace)
                .as_ref()
                .map(|pace| Arc::clone(&pace.object));
            Some((&window.shared, object?))
        })
        .collect();
    let objects: Vec<_> = caller
        .into_iter()
        .chain(windows.iter().map(|window| &window.called))
        .map(AsHandle::as_handle)
        .chain(shade.and_then(Shade::object))
        .chain(paces.iter().map(|(_, object)| object.as_handle()))
        .collect();
    let now = Instant::now();
    let first = signalled(&objects, until.map(|until| until.saturating_duration_since(now)));
    // The signal of one of these has been taken with that.
    let pace = first.and_then(|first| first.checked_sub(objects.len() - paces.len()));
    if let Some((shared, _)) = pace.and_then(|pace| paces.get(pace)) {
        shared.free(true);
    }
}

#[cfg(test)]
mod tests {
    use super::{scale_by, until_refresh};
    use std::time::{Duration, Instant};

    #[test]
    fn a_scale_is_one_at_the_usual_dots() {
        assert_eq!([0, 96, 120, 144, 192].map(scale_by), [1.0, 1.0, 1.25, 1.5, 2.0]);
    }

    #[test]
    fn the_desktop_says_when_it_is_refreshed() {
        // The first answer may take the system some time.
        assert!(until_refresh().is_some());
        let mut last: Option<Instant> = None;
        for _ in 0..5 {
            let next = Instant::now() + until_refresh().expect("the desktop's word");
            // One comes after another, on any display between 24 and 1000 Hz.
            if let Some(last) = last {
                let between = next.saturating_duration_since(last);
                assert!(
                    (Duration::from_micros(900)..Duration::from_millis(60)).contains(&between),
                    "{between:?}"
                );
            }
            std::thread::sleep(next.saturating_duration_since(Instant::now()) + Duration::from_micros(100));
            last = Some(next);
        }
    }
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A window on Wayland, through libwayland-client (docs/DESIGN.md §8.1): one of its
//! own on the desktop, or a part of one of the host's, by a connection that the host
//! opens, whose compositor it is itself.
//!
//! What a compositor says is noted as it comes, and looked at one after another once
//! the library has given all of it, so that all but the calls themselves is safe code.
//! A window has a size in the compositor's units, whole ones, and a scale, and as many
//! pixels as the two make: with a scale that is no whole number, its pixels lie on the
//! display's one by one only so.

mod board;
#[expect(unsafe_code, reason = "libwayland's functions take pointers")]
mod client;
mod frame;
mod method;

use crate::spare::{Spare, Spares, Stroke};
use crate::xkb::Keyboard;
use crate::{Bar, Button, Composition, Event, Modifiers, Part, Point, Pointer, Takes};
use board::Board;
use client::{
    Client, Hear, Interface, Object, Value, WP_CURSOR_SHAPE_DEVICE, WP_CURSOR_SHAPE_MANAGER, WP_FRACTIONAL_SCALE,
    WP_FRACTIONAL_SCALE_MANAGER, WP_VIEWPORT, WP_VIEWPORTER, Word, XDG_ACTIVATION, XDG_SURFACE, XDG_TOPLEVEL,
    XDG_WM_BASE, ZWP_TEXT_INPUT_MANAGER, ZXDG_DECORATION_MANAGER, ZXDG_IMPORTED, ZXDG_IMPORTER,
    ZXDG_TOPLEVEL_DECORATION,
};
use frame::{Act, BAR, Frame, Makes};
use method::Method;
use std::cell::RefCell;
use std::ffi::{CStr, CString, c_void};
use std::fs::File;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the compositor has said of an object: the event's name, and what came with it.
#[derive(Debug)]
struct Said {
    object: *mut c_void,
    name: &'static CStr,
    values: Vec<Value>,
}

/// Notes what is said.
#[derive(Debug, Default)]
struct Ears(RefCell<Vec<Said>>);

impl Hear for Ears {
    fn hear(&self, object: *mut c_void, name: &'static CStr, values: Vec<Value>) {
        self.0.borrow_mut().push(Said { object, name, values });
    }
}

/// A connection and the surface that the window is, for as long as anybody draws on it.
#[derive(Debug)]
pub struct Held {
    client: Client,
    surface: Object,
}

#[expect(unsafe_code, reason = "raw pointers go along")]
// SAFETY: the pointers are the library's own, which any thread may use.
unsafe impl Send for Held {}
#[expect(unsafe_code, reason = "raw pointers go along")]
// SAFETY: as above, and several at once.
unsafe impl Sync for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        end(&self.client, self.surface);
        self.client.flush();
    }
}

impl Held {
    /// libwayland's connection and surface, for a graphics processor's driver.
    pub const fn raw(&self) -> (*mut c_void, *mut c_void) {
        (self.client.display(), self.surface.raw())
    }
}

/// Lets an object go that nobody uses after it.
#[expect(unsafe_code, reason = "whoever calls has the object to itself")]
fn end(client: &Client, object: Object) {
    // SAFETY: the window and what it holds have the only copies of their objects, and take them out as they let them
    // go.
    unsafe { client.end(object) };
}

/// Two pictures of the window's in memory that the compositor sees: it may still show one while the other is drawn.
#[derive(Debug)]
struct Pictures {
    file: File,
    size: [u32; 2],
    buffers: [Buffer; 2],
}

#[derive(Debug)]
struct Buffer {
    object: Object,
    /// Whether the compositor has it.
    busy: bool,
    /// The parts that have been shown since this was last written to.
    missing: Vec<Part>,
}

/// What a surface is to its compositor.
#[derive(Debug)]
enum Role {
    Top(Box<Top>),
    /// A part of another surface, the host's.
    Part(Object),
}

/// A window of a desktop's.
#[derive(Debug)]
struct Top {
    /// The desktop's windows, the surface as one of them, and this one as one with a frame.
    base: Object,
    role: Object,
    own: Object,
    title: String,
    /// Who draws that frame, and the one that the window has itself where the desktop leaves it to that.
    decoration: Option<Object>,
    frame: Option<Frame>,
    /// What such a one is made with, where the compositor has all of it.
    makes: Option<Makes>,
    /// What has other programs' windows, and the one above which this one lies.
    importer: Option<Object>,
    above: Option<Object>,
    /// What brings it to the front, and the word by which that is still to do so, once the window shows anything.
    activation: Option<Object>,
    token: Option<CString>,
    is_seen: bool,
}

impl Top {
    /// A surface as one with a title.
    fn new(has: &Has<'_>, surface: Object, title: &str, makes: Option<Makes>) -> Option<Self> {
        const BY_THE_DESKTOP: u32 = 2;
        let client = has.client;
        let base = has.take(&XDG_WM_BASE, 1)?;
        let words = [Word::New, Word::Object(Some(surface))];
        let role = client.make(base, c"get_xdg_surface", &XDG_SURFACE, &words)?;
        let own = client.make(role, c"get_toplevel", &XDG_TOPLEVEL, &[Word::New])?;
        if let Ok(title) = CString::new(title) {
            client.ask(own, c"set_title", &[Word::Text(&title)]);
        }
        client.ask(own, c"set_app_id", &[Word::Text(c"jp.yumakakei.keptone")]);
        let (by, request) = (&ZXDG_DECORATION_MANAGER, c"get_toplevel_decoration");
        let decoration = has.about(by, request, &ZXDG_TOPLEVEL_DECORATION, own);
        if let Some(decoration) = decoration {
            client.ask(decoration, c"set_mode", &[Word::Uint(BY_THE_DESKTOP)]);
        }
        // A desktop that knows of no such thing draws none.
        let frame = makes
            .filter(|_| decoration.is_none())
            .and_then(|makes| Frame::new(client, makes, surface));
        Some(Self {
            base,
            role,
            own,
            title: title.to_owned(),
            decoration,
            frame,
            makes,
            importer: has.take(&ZXDG_IMPORTER, 1),
            above: None,
            activation: has.take(&XDG_ACTIVATION, 1),
            token: None,
            is_seen: false,
        })
    }

    /// Its objects, each before what it was made of.
    fn objects(&self) -> [Option<Object>; 7] {
        let own = [self.own, self.role, self.base].map(Some);
        let about = [self.above, self.importer, self.activation, self.decoration];
        [about[0], about[1], about[2], about[3], own[0], own[1], own[2]]
    }
}

/// What a compositor has, to be taken by its interfaces.
struct Has<'a> {
    client: &'a Client,
    registry: Object,
    globals: &'a [Global],
}

impl Has<'_> {
    /// The number of an interface's, and its version.
    fn find(&self, of: &Interface) -> Option<(u32, u32)> {
        let is_it = |(number, name, version): &Global| (name.as_c_str() == of.name()).then_some((*number, *version));
        self.globals.iter().find_map(is_it)
    }

    /// Takes an interface's, in a version up to the most that is known here.
    fn take(&self, of: &'static Interface, most: u32) -> Option<Object> {
        let (number, version) = self.find(of)?;
        self.client.bind(self.registry, number, of, most.min(version))
    }

    /// What an interface's makes about an object, which does not need that one any more.
    fn about(
        &self,
        by: &'static Interface,
        request: &CStr,
        gives: &'static Interface,
        object: Object,
    ) -> Option<Object> {
        let by = self.take(by, 1)?;
        let made = self
            .client
            .make(by, request, gives, &[Word::New, Word::Object(Some(object))]);
        end(self.client, by);
        made
    }

    /// A surface as a part of another one.
    fn part(&self, by: Object, surface: Object, parent: Object) -> Option<Object> {
        let words = [Word::New, Word::Object(Some(surface)), Word::Object(Some(parent))];
        let gives = self.client.core.subsurface;
        let part = self.client.make(by, c"get_subsurface", gives, &words)?;
        // Its pictures are shown as they come, and do not wait for the host's own.
        self.client.ask(part, c"set_desync", &[]);
        Some(part)
    }
}

/// What the window has to do with the keyboard, which its user gives it and takes from it by the desktop's ways alone.
#[derive(Debug, Default)]
struct Typing {
    /// Of which keys the window wants to hear, and whether it has the keyboard.
    takes: Takes,
    has: bool,
    /// The text of the keyboard's map, which is read once somebody wants it, and what it says.
    text: Vec<u8>,
    map: Option<Keyboard>,
    /// The bits of the keys that change others, pressed, latched and locked, and the map's group.
    held: ([u32; 3], u32),
    /// How long a key is held before it goes on, and how long from then on: nobody but the window has it do so.
    pace: Option<[Duration; 2]>,
    /// The key that is held, and when it goes on.
    again: Option<(u32, Instant)>,
    /// Who is told of the keys that the window does not take.
    spares: Option<Spares>,
}

impl Typing {
    /// The keyboard's map, with what is held.
    fn map(&mut self) -> Option<&Keyboard> {
        if self.map.is_none() {
            self.map = Keyboard::of_text(&self.text);
        }
        let map = self.map.as_mut()?;
        map.hold(self.held.0, [0, 0, self.held.1]);
        Some(map)
    }

    /// What a key does that is pressed, goes on or is let go while the window has the keyboard: what one of those means that
    /// it takes, or none of any other, of which whoever takes those is told. A key is whose it was as it was pressed. One that
    /// never goes on leaves another one that is held to do so.
    fn strike(&mut self, key: u32, keys: Modifiers, stroke: Stroke) -> Option<Event> {
        if stroke == Stroke::Released {
            self.again = self.again.filter(|(held, _)| *held != key);
        }
        if !self.has || self.takes == Takes::None && self.spares.is_none() {
            return None;
        }
        let (takes, pace) = (self.takes, self.pace);
        let map = self.map()?;
        let own = map.press(key, keys).filter(|own| takes.has(own));
        let (symbol, repeats) = (map.symbol(key), map.repeats(key));
        if repeats && stroke != Stroke::Released {
            let wait = pace.map(|pace| pace[usize::from(stroke == Stroke::Repeated)]);
            let next = wait.and_then(|wait| Instant::now().checked_add(wait));
            self.again = next.map(|next| (key, next));
        }
        let spares = self.spares.as_mut();
        let is_told = spares.as_ref().is_some_and(|spares| spares.has(key));
        if own.is_some() && (stroke == Stroke::Pressed || !is_told) {
            return own.filter(|_| stroke != Stroke::Released);
        }
        let [pressed, latched, locked] = self.held.0;
        let held = Spare::held(pressed | latched | locked);
        let spare = Spare {
            key,
            symbol,
            held,
            stroke,
        };
        if let Some(spares) = spares {
            spares.tell(spare);
        }
        None
    }
}

/// A window.
#[derive(Debug)]
pub struct Window {
    role: Role,
    shm: Object,
    pictures: Option<Pictures>,
    seat: Option<Object>,
    pointer: Option<Object>,
    keyboard: Option<Object>,
    shapes: Option<Object>,
    shape: Option<Object>,
    viewport: Option<Object>,
    fraction: Option<Object>,
    /// Which tells that the next frame may be drawn, while it is waited for.
    word: Option<Object>,
    /// What everything else has been taken from, which goes last.
    others: [Option<Object>; 4],
    /// Whether a desktop has said what it makes of a window of its own.
    configured: bool,
    /// The window's size in the compositor's units, and the pixels for each of them.
    units: [i32; 2],
    scale: f64,
    /// Whether the compositor has been told of the size.
    placed: bool,
    /// Where the pointer is, if it is over the window.
    over: Option<Point>,
    /// The number of the event by which it came over a surface, and the one with the picture that it has been given
    /// last.
    entered: u32,
    pointed: Option<(u32, u32)>,
    keys: Modifiers,
    typing: Typing,
    /// The clipboard, and the number of the last event by which the user has done something.
    board: Option<Board>,
    acted: u32,
    method: Option<Method>,
    /// The buttons that are held since they have been pressed on the window.
    pressed: Vec<Button>,
    /// How far a wheel has turned since the last whole set of events: by its notches, and by a length.
    turned: [[f64; 2]; 2],
    gone: bool,
    /// When what has been asked for is to be sent, where some of it has not been.
    due: Option<Instant>,
    held: Arc<Held>,
    /// Goes after everything that is heard.
    ears: Box<Ears>,
}

/// A window is one thread's at a time: what it hears comes as that thread asks, and its objects are its own.
#[expect(unsafe_code, reason = "raw pointers go along")]
// SAFETY: the pointers are the library's own, which any thread may use, one at a time.
unsafe impl Send for Window {}

/// What the compositor has, by its number, its interface's name and its version.
type Global = (u32, CString, u32);

/// A window whose compositor has yet to say what it has.
#[derive(Debug)]
pub struct Begun {
    client: Client,
    ears: Box<Ears>,
    registry: Object,
    /// What says that it has.
    word: Object,
    globals: Vec<Global>,
    /// The host's surface of which the window is to be a part, if any.
    parent: Option<Object>,
    units: [u32; 2],
    /// When what has been asked for is to be sent, where some of it has not been.
    due: Option<Instant>,
}

#[expect(unsafe_code, reason = "raw pointers go along")]
// SAFETY: as of the window that comes of it.
unsafe impl Send for Begun {}

/// What a window that waits for its compositor has come to.
#[derive(Debug)]
pub enum Come {
    /// It goes on waiting.
    Not(Box<Begun>),
    /// It is there.
    There(Box<Window>),
    /// The compositor has gone, or has not what a window needs.
    Gone,
}

impl Begun {
    fn new(client: Client, parent: Option<Object>, units: [u32; 2]) -> Option<Self> {
        let ears = Box::new(Ears::default());
        let (registry, word) = (client.registry()?, client.answered()?);
        for object in [registry, word] {
            hear(&client, object, &ears);
        }
        client.flush();
        Some(Self {
            client,
            ears,
            registry,
            word,
            globals: Vec::new(),
            parent,
            units,
            due: None,
        })
    }

    /// Begins a window of so many of the compositor's units as a part of a surface of the host's, by a connection of
    /// the host's. Nothing waits for the compositor, which may be a thread that waits for this one.
    ///
    /// # Safety
    ///
    /// Both are libwayland-client's, the surface one of that connection's, and stay until what comes of this has gone.
    #[expect(unsafe_code, reason = "both are the host's word")]
    pub unsafe fn within(display: NonNull<c_void>, parent: NonNull<c_void>, units: [u32; 2]) -> Option<Self> {
        // SAFETY: the caller's.
        let client = unsafe { Client::of(display) }?;
        // SAFETY: as above.
        let parent = unsafe { client.surface(parent) };
        Self::new(client, Some(parent), units)
    }

    /// Hears what has come, and gives the window once the compositor has said what it has.
    pub fn listen(mut self: Box<Self>) -> Come {
        self.client.listen();
        let mut is_answered = false;
        for said in self.ears.0.take() {
            is_answered |= self.word.is(said.object);
            self.globals.extend(global(said));
        }
        if !self.client.is_well() {
            return Come::Gone;
        }
        if !is_answered {
            return Come::Not(self);
        }
        Window::of(*self, "").map_or(Come::Gone, |window| Come::There(Box::new(window)))
    }

    /// Its size in the compositor's units, of which each is a pixel until the compositor says a scale.
    pub const fn size(&self) -> [u32; 2] {
        self.units
    }

    /// Gives it another size, in the compositor's units.
    pub const fn resize(&mut self, units: [u32; 2]) {
        self.units = units;
    }

    /// The connection, by which the thread waits as for a window's ([`Window::prepare`]).
    pub const fn client(&self) -> &Client {
        &self.client
    }

    /// As [`Window::prepare`].
    pub fn prepare(&mut self) -> bool {
        let is_so = self.client.prepare();
        self.due = later(self.client.flush());
        is_so
    }

    /// As [`Window::due`].
    pub const fn due(&self) -> Option<Instant> {
        self.due
    }
}

/// When what the compositor has had no room for is to be sent, unless all has gone out: with the next look.
fn later(is_all: bool) -> Option<Instant> {
    (!is_all).then(|| Instant::now() + Duration::from_millis(1))
}

/// Whether a desktop keeps a window above one of another program's ([`Window::lie_above`]).
pub fn keeps_above(socket: Option<&CStr>) -> bool {
    let begun = Client::new(socket).and_then(|client| Begun::new(client, None, [1; 2]));
    begun.is_some_and(|begun| {
        begun.client.round();
        let mut globals = begun.ears.0.take().into_iter().filter_map(global);
        globals.any(|(_, name, _)| name.as_c_str() == ZXDG_IMPORTER.name())
    })
}

impl Window {
    /// Opens a window of its own with a title, of so many pixels where the scale is 1.
    pub fn new(socket: Option<&CStr>, title: &str, size: [u32; 2]) -> Option<Self> {
        let mut begun = Begun::new(Client::new(socket)?, None, size)?;
        begun.client.round();
        begun.globals = begun.ears.0.take().into_iter().filter_map(global).collect();
        let mut window = Self::of(begun, title)?;
        // The compositor says what it makes of the window before it takes a picture.
        window.commit();
        let mut heard = Vec::new();
        while !window.configured {
            if !window.held.client.round() {
                return None;
            }
            window.events(&mut heard);
        }
        Some(window)
    }

    /// The window by what the compositor has: one of its own, which has a title, or a part of the host's.
    fn of(begun: Begun, title: &str) -> Option<Self> {
        let Begun {
            client,
            ears,
            registry,
            word,
            globals,
            parent,
            units,
            ..
        } = begun;
        end(&client, word);
        let has = Has {
            client: &client,
            registry,
            globals: &globals,
        };
        let core = client.core;
        let windows = if parent.is_some() {
            core.subcompositor
        } else {
            &XDG_WM_BASE
        };
        // All that it needs, before anything is made that would stay behind on a connection of the host's. A picture's
        // changed parts are told in its own pixels from the fourth version on.
        let is_new = |(_, version): (u32, u32)| version >= 4;
        if !has.find(core.compositor).is_some_and(is_new) || [core.shm, windows].map(|of| has.find(of)).contains(&None)
        {
            return None;
        }
        let compositor = has.take(core.compositor, 6)?;
        let shm = has.take(core.shm, 1)?;
        let seat = has.take(core.seat, 8);
        let shapes = has.take(&WP_CURSOR_SHAPE_MANAGER, 1);
        let surface = client.make(compositor, c"create_surface", core.surface, &[Word::New])?;
        let (parts, sizes) = (has.take(core.subcompositor, 1), has.take(&WP_VIEWPORTER, 1));
        let makes = parts.zip(sizes).map(|(parts, sizes)| Makes {
            surfaces: compositor,
            parts,
            sizes,
            shm,
        });
        let role = match parent {
            Some(parent) => Role::Part(has.part(parts?, surface, parent)?),
            None => Role::Top(Box::new(Top::new(&has, surface, title, makes)?)),
        };
        let words = [Word::New, Word::Object(Some(surface))];
        let viewport = sizes.and_then(|sizes| client.make(sizes, c"get_viewport", &WP_VIEWPORT, &words));
        let (by, request) = (&WP_FRACTIONAL_SCALE_MANAGER, c"get_fractional_scale");
        let fraction = has.about(by, request, &WP_FRACTIONAL_SCALE, surface);
        let tops = if let Role::Top(top) = &role {
            [Some(top.base), Some(top.role), Some(top.own), top.decoration]
        } else {
            [None; 4]
        };
        for object in [Some(surface), seat, fraction].into_iter().chain(tops).flatten() {
            hear(&client, object, &ears);
        }
        let board = seat.and_then(|seat| {
            let manager = has.take(Board::interface(&client), Board::VERSION)?;
            Board::new(&client, manager, seat, &ears)
        });
        let method = seat.and_then(|seat| {
            let manager = has.take(&ZWP_TEXT_INPUT_MANAGER, 1)?;
            Method::new(&client, manager, seat, &ears)
        });
        Some(Self {
            configured: false,
            role,
            shm,
            pictures: None,
            seat,
            pointer: None,
            keyboard: None,
            shapes,
            shape: None,
            viewport,
            fraction,
            word: None,
            others: [Some(registry), Some(compositor), parts, sizes],
            units: units.map(|side| i32::try_from(side).unwrap_or(i32::MAX).max(1)),
            scale: 1.0,
            placed: false,
            over: None,
            entered: 0,
            pointed: None,
            keys: Modifiers::default(),
            typing: Typing::default(),
            board,
            acted: 0,
            method,
            pressed: Vec::new(),
            turned: [[0.0; 2]; 2],
            gone: false,
            due: None,
            held: Arc::new(Held { client, surface }),
            ears,
        })
    }

    /// Whether it is a part of the host's.
    pub const fn is_part(&self) -> bool {
        matches!(self.role, Role::Part(_))
    }

    /// The connection and the surface, for who draws on it.
    pub const fn held(&self) -> &Arc<Held> {
        &self.held
    }

    /// Its pixels across and down.
    pub fn size(&self) -> [u32; 2] {
        self.units.map(|side| pixels(f64::from(side) * self.scale))
    }

    /// The pixels for each unit of the compositor's.
    pub const fn scale(&self) -> f64 {
        self.scale
    }

    /// The connection's file, of which the thread that waits says that it does ([`Self::prepare`]).
    pub fn file(&self) -> BorrowedFd<'_> {
        self.held.client.file()
    }

    /// Says that this thread is about to wait for the file, but where something has come already.
    pub fn prepare(&mut self) -> bool {
        let is_so = self.held.client.prepare();
        self.due = later(self.held.client.flush());
        is_so
    }

    /// When it is to be looked at again at the latest.
    pub fn due(&self) -> Option<Instant> {
        let again = self.typing.again.map(|(_, next)| next);
        [self.due, again].into_iter().flatten().min()
    }

    /// Has the clipboard have a text, by what the user has done last.
    pub fn copy(&mut self, text: &str) {
        if let Some(board) = &mut self.board {
            board.copy((&self.held.client, &self.ears), self.acted, text);
        }
    }

    /// Asks for the clipboard's text.
    pub fn paste(&mut self) {
        if let Some(board) = &mut self.board {
            board.ask(&self.held.client);
        }
    }

    /// Has the user write by the seat's input method at a place, or no longer.
    pub fn write_at(&mut self, place: Option<Part>) {
        let sides =
            place.map(|[left, top, right, bottom]| [left, top, right.saturating_sub(left), bottom.saturating_sub(top)]);
        let place = sides.map(|sides| sides.map(|side| units(f64::from(side) / self.scale)));
        if let Some(method) = &mut self.method {
            method.write_at(&self.held.client, place);
        }
    }

    /// What the user is writing by it.
    pub fn composed(&self) -> Composition {
        self.method.as_ref().map_or_else(Composition::default, Method::composed)
    }

    /// The text that has come, once.
    pub fn pasted(&mut self) -> Option<String> {
        self.board.as_mut().and_then(Board::take)
    }

    /// The pipes by which texts go and come, for the thread that waits.
    pub fn pipes(&self) -> (Option<BorrowedFd<'_>>, impl Iterator<Item = BorrowedFd<'_>>) {
        let (reads, writes) = self.board.as_ref().map(Board::files).unzip();
        (reads.flatten(), writes.into_iter().flatten())
    }

    /// Tells somebody of the keys that the window does not take, whenever the window has the keyboard.
    pub fn give_spares(&mut self, spares: Spares) {
        self.typing.spares = Some(spares);
    }

    /// Hears of keys for as long as it is told so, while it has the keyboard.
    pub const fn take_keys(&mut self, takes: Takes) {
        self.typing.takes = takes;
    }

    /// Whether it has said that it is closed and hears nothing more, as its compositor has gone.
    pub fn is_over(&self) -> bool {
        self.gone && !self.held.client.is_well()
    }

    /// Takes what has come once it has waited.
    pub fn read(&self, readable: bool) {
        self.held.client.read(readable);
    }

    fn commit(&self) {
        self.held.client.ask(self.held.surface, c"commit", &[]);
    }

    /// Asks for the word that the next frame may be drawn, with the frame that is about to be shown.
    pub fn ask(&mut self) {
        let (client, surface) = (&self.held.client, self.held.surface);
        if !std::mem::replace(&mut self.placed, true) {
            let [wide, high] = self.units.map(Word::Int);
            if let Role::Top(top) = &self.role {
                // The bar is a part of the window to its desktop, and the rim is none.
                let bar = top.frame.as_ref().map_or(0, |_| BAR);
                let geometry = [0, -bar, self.units[0], self.units[1].saturating_add(bar)];
                client.ask(top.role, c"set_window_geometry", &geometry.map(Word::Int));
                if let Some(frame) = &top.frame {
                    frame.place(client, self.units);
                }
            }
            if let Some(viewport) = self.viewport {
                client.ask(viewport, c"set_destination", &[wide, high]);
            } else {
                client.ask(surface, c"set_buffer_scale", &[Word::Int(units(self.scale))]);
            }
        }
        if self.word.is_none() {
            self.word = client.make(surface, c"frame", client.core.callback, &[Word::New]);
            self.word.into_iter().for_each(|word| hear(client, word, &self.ears));
        }
    }

    /// Keeps it above a window of another program's, by the string that the compositor has given that for its own, or above
    /// none any more: whether the compositor can.
    pub fn lie_above(&mut self, handle: Option<&CStr>) -> bool {
        let (client, surface) = (&self.held.client, self.held.surface);
        let Role::Top(top) = &mut self.role else {
            return false;
        };
        // The one before lets this one go.
        if let Some(above) = top.above.take() {
            end(client, above);
        }
        if let Some((importer, handle)) = top.importer.zip(handle) {
            let words = [Word::New, Word::Text(handle)];
            top.above = client.make(importer, c"import_toplevel", &ZXDG_IMPORTED, &words);
        }
        if let Some(above) = top.above {
            hear(client, above, &self.ears);
            client.ask(above, c"set_parent_of", &[Word::Object(Some(surface))]);
        }
        client.flush();
        top.importer.is_some()
    }

    /// Brings it to the front by a word that its user's doing has given another program: at once where it shows anything,
    /// or else as it does.
    pub fn come_forward(&mut self, token: CString) {
        if let Role::Top(top) = &mut self.role {
            top.token = Some(token);
            if top.is_seen {
                self.shown();
            }
        }
    }

    /// Hears that a frame has been shown on it.
    pub fn shown(&mut self) {
        let Role::Top(top) = &mut self.role else { return };
        top.is_seen = true;
        if let Some((activation, token)) = top.activation.zip(top.token.take()) {
            let words = [Word::Text(&token), Word::Object(Some(self.held.surface))];
            self.held.client.ask(activation, c"activate", &words);
            self.held.client.flush();
        }
    }

    /// The height of its own bar, 0 where it has none.
    fn bar_height(&self) -> i32 {
        let is_there = matches!(&self.role, Role::Top(top) if top.frame.is_some());
        if is_there { BAR } else { 0 }
    }

    /// Has a frame of its own, or none any more.
    fn frame_itself(&mut self, is_own: bool) {
        let (client, surface) = (&self.held.client, self.held.surface);
        let Role::Top(top) = &mut self.role else { return };
        if is_own == top.frame.is_some() {
            return;
        }
        if let Some(mut frame) = top.frame.take() {
            frame.end(client);
        } else {
            top.frame = top.makes.and_then(|makes| Frame::new(client, makes, surface));
        }
        // It is there with the next frame, or gone.
        self.placed = false;
        self.ears.0.borrow_mut().push(Said {
            object: std::ptr::null_mut(),
            name: RESIZED,
            values: Vec::new(),
        });
    }

    /// Whether its desktop has yet to hear of its size or of its frame, which it does with the window's next frame.
    pub const fn is_unsettled(&self) -> bool {
        !self.placed
    }

    /// Its own bar, where that is to be drawn: at first, and as its pixels are others.
    pub fn bar(&self) -> Option<Bar> {
        let Role::Top(top) = &self.role else { return None };
        let size = [self.units[0], BAR].map(|side| pixels(f64::from(side) * self.scale));
        let is_drawn = top.frame.as_ref()?.drawn() == Some(size);
        (!is_drawn).then(|| Bar {
            size,
            title: top.title.clone(),
        })
    }

    /// Takes the bar's picture, which is shown with the next frame.
    pub fn draw_bar(&mut self, size: [u32; 2], picture: &[u32]) {
        let held = Arc::clone(&self.held);
        if let Some(frame) = self.frame() {
            frame.draw(&held.client, size, picture);
        }
    }

    /// Asks for it with no new frame.
    pub fn tick(&mut self) {
        self.ask();
        self.commit();
        self.held.client.flush();
    }

    /// Gives it another size: in pixels, or in the compositor's units, which are the host's own, where it is a part of the
    /// host's.
    pub fn resize(&mut self, size: [u32; 2]) {
        let scale = if self.is_part() { 1.0 } else { self.scale };
        self.place(size.map(|side| units(f64::from(side) / scale)), self.scale);
    }

    /// Takes another size or another scale, and says what has changed.
    fn place(&mut self, units: [i32; 2], scale: f64) {
        let before = (self.size(), self.scale);
        (self.units, self.scale) = (units.map(|side| side.max(1)), scale);
        let mut said = self.ears.0.borrow_mut();
        let mut say = |name| {
            said.push(Said {
                object: std::ptr::null_mut(),
                name,
                values: Vec::new(),
            });
        };
        if self.scale.to_bits() != before.1.to_bits() {
            say(RESCALED);
        }
        if self.size() != before.0 || self.scale.to_bits() != before.1.to_bits() {
            self.placed = false;
            say(RESIZED);
        }
    }

    /// Adds what the window has heard since it was last asked.
    pub fn events(&mut self, heard: &mut Vec<Event>) {
        self.held.client.listen();
        loop {
            let all = self.ears.0.take();
            if all.is_empty() {
                break;
            }
            for said in &all {
                self.said(said, heard);
            }
        }
        if let Some((key, _)) = self.typing.again.filter(|(_, next)| *next <= Instant::now()) {
            heard.extend(self.typing.strike(key, self.keys, Stroke::Repeated));
        }
        if self.board.as_mut().is_some_and(Board::go_on) {
            heard.push(Event::Pasted);
        }
        self.held.client.flush();
        if !self.held.client.is_well() {
            self.close(heard);
        }
    }

    fn close(&mut self, heard: &mut Vec<Event>) {
        if !std::mem::replace(&mut self.gone, true) {
            heard.push(Event::Closed);
        }
    }

    /// What something that the compositor has said means.
    fn said(&mut self, said: &Said, heard: &mut Vec<Event>) {
        let (name, values) = (said.name.to_bytes(), said.values.as_slice());
        let of = |object: Option<Object>| object.is_some_and(|object| object.is(said.object));
        if said.object.is_null() {
            match said.name {
                name if name == RESCALED => heard.push(Event::Rescaled(self.scale)),
                _ => {
                    Event::Resized(self.size()).follow(heard);
                }
            }
        } else if of(self.pointer) {
            self.pointed(name, values, heard);
        } else if of(self.keyboard) {
            self.typed(name, values, heard);
        } else if let Some(board) = &mut self.board
            && board.hear(&self.held.client, said)
        {
        } else if let Some(method) = &mut self.method
            && method.hear(&self.held, said, heard)
        {
        } else if let (b"done", true) = (name, of(self.word)) {
            self.word
                .take()
                .into_iter()
                .for_each(|word| end(&self.held.client, word));
            heard.push(Event::Due);
        } else if let (b"ping", [Value::Uint(serial)], Role::Top(top)) = (name, values, &self.role) {
            self.held.client.ask(top.base, c"pong", &[Word::Uint(*serial)]);
        } else if let (b"configure", [Value::Uint(serial)], Role::Top(top)) = (name, values, &self.role)
            && top.role.is(said.object)
        {
            self.held.client.ask(top.role, c"ack_configure", &[Word::Uint(*serial)]);
            self.configured = true;
        } else if let (b"configure", [Value::Int(wide), Value::Int(high), _]) = (name, values) {
            // 0 where the window is to say it itself.
            if *wide > 0 && *high > 0 {
                self.place([*wide, high - self.bar_height()], self.scale);
            }
        } else if let (b"configure", [Value::Uint(mode)]) = (name, values) {
            const BY_THE_WINDOW: u32 = 1;
            self.frame_itself(*mode == BY_THE_WINDOW);
        } else if name == b"close" {
            self.close(heard);
        } else if let (b"destroyed", Role::Top(top)) = (name, &mut self.role) {
            // The other window has gone, or is none, and this one lies above nothing. One that was taken before is not
            // heard any more.
            if let Some(above) = top.above.take() {
                end(&self.held.client, above);
            }
        } else if let (b"preferred_scale", [Value::Uint(parts)]) = (name, values) {
            // Without what gives the surface a size of its own, no scale but a whole one can be.
            if self.viewport.is_some() {
                self.place(self.units, f64::from(*parts) / 120.0);
            }
        } else if let (b"preferred_buffer_scale", [Value::Int(scale)], None) = (name, values, self.fraction) {
            self.place(self.units, f64::from(*scale));
        } else if let (b"capabilities", [Value::Uint(has)]) = (name, values) {
            if has & 2 == 0 {
                self.has_keys(false, heard);
            }
            self.sit(has & 1 != 0, has & 2 != 0);
        } else if name == b"release" {
            let buffers = self.pictures.iter_mut().flat_map(|pictures| &mut pictures.buffers);
            buffers
                .filter(|buffer| buffer.object.is(said.object))
                .for_each(|buffer| buffer.busy = false);
        }
    }

    /// Takes a pointer and a keyboard, or lets them go, as the seat has them or not.
    fn sit(&mut self, has_pointer: bool, has_keyboard: bool) {
        let client = &self.held.client;
        let Some(seat) = self.seat else { return };
        if has_pointer != self.pointer.is_some() {
            self.over = None;
            if let Some(shape) = self.shape.take() {
                end(client, shape);
            }
            if let Some(pointer) = self.pointer.take() {
                end(client, pointer);
            }
            if has_pointer {
                self.pointer = client.make(seat, c"get_pointer", client.core.pointer, &[Word::New]);
                self.pointer
                    .into_iter()
                    .for_each(|pointer| hear(client, pointer, &self.ears));
                self.shape = self.shapes.zip(self.pointer).and_then(|(shapes, pointer)| {
                    let words = [Word::New, Word::Object(Some(pointer))];
                    client.make(shapes, c"get_pointer", &WP_CURSOR_SHAPE_DEVICE, &words)
                });
            }
        }
        if has_keyboard != self.keyboard.is_some() {
            if let Some(keyboard) = self.keyboard.take() {
                end(client, keyboard);
                self.keys = Modifiers::default();
                self.typing = Typing {
                    takes: self.typing.takes,
                    spares: self.typing.spares.take(),
                    ..Typing::default()
                };
            }
            if has_keyboard {
                self.keyboard = client.make(seat, c"get_keyboard", client.core.keyboard, &[Word::New]);
                self.keyboard
                    .into_iter()
                    .for_each(|keyboard| hear(client, keyboard, &self.ears));
            }
        }
    }

    /// What the keyboard does.
    fn typed(&mut self, name: &[u8], values: &[Value], heard: &mut Vec<Event>) {
        /// What a key's number lacks of the one that every map has for it, and the only form of a map.
        const FIRST: u32 = 8;
        const TEXT: u32 = 1;
        match (name, values) {
            (b"keymap", [Value::Uint(form), Value::File(file), Value::Uint(size)]) => {
                self.typing.map = None;
                self.typing.text = text_of(file, *size).filter(|_| *form == TEXT).unwrap_or_default();
            }
            (b"enter", [_, Value::Object(surface), _]) if self.held.surface.is(*surface) => self.has_keys(true, heard),
            (b"leave", _) => self.has_keys(false, heard),
            (
                b"modifiers",
                [
                    _,
                    Value::Uint(pressed),
                    Value::Uint(latched),
                    Value::Uint(locked),
                    Value::Uint(group),
                ],
            ) => {
                // By the numbers that X11 gives them, as every keyboard's map has them.
                let bits = pressed | latched;
                self.keys = Modifiers {
                    shift: bits & 1 != 0,
                    control: bits & 1 << 2 != 0,
                    alt: bits & 1 << 3 != 0,
                };
                self.typing.held = ([*pressed, *latched, *locked], *group);
            }
            // So many times a second, never where that is 0, after so many thousandths of one.
            (b"repeat_info", [Value::Int(rate), Value::Int(delay)]) => {
                let rate = u32::try_from(*rate).ok().filter(|rate| *rate > 0);
                let delay = Duration::from_millis(u64::try_from(*delay).unwrap_or(0));
                self.typing.pace = rate.map(|rate| [delay, Duration::from_secs(1) / rate]);
            }
            (b"key", [Value::Uint(serial), _, Value::Uint(key), Value::Uint(state)]) => {
                self.acted = *serial;
                let stroke = if *state == 0 { Stroke::Released } else { Stroke::Pressed };
                heard.extend(self.typing.strike(key.saturating_add(FIRST), self.keys, stroke));
            }
            _ => {}
        }
    }

    /// Notes whether the window has the keyboard.
    fn has_keys(&mut self, has: bool, heard: &mut Vec<Event>) {
        self.typing.again = None;
        if std::mem::replace(&mut self.typing.has, has) != has {
            self.typing.spares.iter_mut().for_each(Spares::let_go);
            heard.push(Event::Focused(has));
        }
    }

    /// What the pointer does.
    fn pointed(&mut self, name: &[u8], values: &[Value], heard: &mut Vec<Event>) {
        let at = |x: &f64, y: &f64| [x, y].map(|along| along * self.scale);
        match (name, values) {
            // One connection may have several windows, and its pointers hear of all of them.
            (
                b"enter",
                [
                    Value::Uint(serial),
                    Value::Object(surface),
                    Value::Fixed(x),
                    Value::Fixed(y),
                ],
            ) => {
                self.entered = *serial;
                if self.held.surface.is(*surface) {
                    self.over = Some(at(x, y));
                    Event::Pointer(Pointer::Moved(at(x, y), self.keys)).follow(heard);
                    self.point(1);
                } else if let Some(frame) = self.frame()
                    && frame.enter(*surface, [*x, *y])
                {
                    self.point_at_the_frame();
                }
            }
            (b"leave", _) => {
                if let Some(at) = self.over.take() {
                    // Of a button that is held nothing more is heard once the compositor has taken the pointer to itself.
                    let let_go = std::mem::take(&mut self.pressed).into_iter();
                    heard.extend(let_go.map(|button| Event::Pointer(Pointer::Released(button, at))));
                    heard.push(Event::Pointer(Pointer::Left));
                }
                if let Some(frame) = self.frame() {
                    frame.leave();
                }
            }
            (b"motion", [_, Value::Fixed(x), Value::Fixed(y)]) if self.over.is_some() => {
                self.over = Some(at(x, y));
                Event::Pointer(Pointer::Moved(at(x, y), self.keys)).follow(heard);
            }
            (b"motion", [_, Value::Fixed(x), Value::Fixed(y)]) => {
                if self.frame().is_some_and(|frame| frame.go([*x, *y])) {
                    self.point_at_the_frame();
                }
            }
            (b"button", [Value::Uint(serial), _, Value::Uint(number), Value::Uint(state)]) if self.over.is_none() => {
                let units = self.units;
                let act = self.frame().and_then(|frame| frame.press(*number, *state != 0, units));
                if let Some(act) = act {
                    self.act(act, *serial, heard);
                }
            }
            (b"button", [Value::Uint(serial), _, Value::Uint(number), Value::Uint(state)]) => {
                self.acted = *serial;
                if let Some((button, at)) = button(*number).zip(self.over) {
                    self.pressed.retain(|pressed| *pressed != button);
                    heard.push(Event::Pointer(if *state == 0 {
                        Pointer::Released(button, at)
                    } else {
                        self.pressed.push(button);
                        Pointer::Pressed(button, at, self.keys)
                    }));
                }
            }
            // The first direction is down, and the second one to the right.
            (b"axis_value120", [Value::Uint(axis), Value::Int(parts)]) => {
                self.turn(0, *axis, f64::from(*parts) / 120.0);
            }
            (b"axis_discrete", [Value::Uint(axis), Value::Int(notches)]) => self.turn(0, *axis, f64::from(*notches)),
            // A wheel's notch is 15 degrees, of which a unit is one.
            (b"axis", [_, Value::Uint(axis), Value::Fixed(length)]) => self.turn(1, *axis, length / 15.0),
            (b"frame", _) => {
                let [notches, lengths] = std::mem::take(&mut self.turned);
                let is_some = |by: [f64; 2]| by.iter().any(|by| by.abs() > 0.0);
                let by = if is_some(notches) { notches } else { lengths };
                if let Some(at) = self.over.filter(|_| is_some(by)) {
                    heard.push(Event::Pointer(Pointer::Scrolled(by, at, self.keys)));
                }
            }
            _ => {}
        }
    }

    /// Its own frame, where it has one.
    fn frame(&mut self) -> Option<&mut Frame> {
        if let Role::Top(top) = &mut self.role {
            top.frame.as_mut()
        } else {
            None
        }
    }

    /// Gives the pointer one of the desktop's pictures, by its number, if it has not got it.
    fn point(&mut self, picture: u32) {
        let next = (self.entered, picture);
        if let (Some(shape), true) = (self.shape, self.pointed != Some(next)) {
            let words = [Word::Uint(self.entered), Word::Uint(picture)];
            self.held.client.ask(shape, c"set_shape", &words);
            self.pointed = Some(next);
        }
    }

    fn point_at_the_frame(&mut self) {
        let units = self.units;
        if let Some(picture) = self.frame().map(|frame| frame.picture(units)) {
            self.point(picture);
        }
    }

    /// Does what a button on the frame means, by the number of the button's event.
    fn act(&mut self, act: Act, serial: u32, heard: &mut Vec<Event>) {
        let (Role::Top(top), Some(seat)) = (&self.role, self.seat) else {
            return;
        };
        let (client, by) = (&self.held.client, [Word::Object(Some(seat)), Word::Uint(serial)]);
        match act {
            Act::Move => client.ask(top.own, c"move", &by),
            Act::Resize(edges) => client.ask(top.own, c"resize", &[by[0], by[1], Word::Uint(edges)]),
            Act::Menu([x, y]) => {
                let words = [by[0], by[1], Word::Int(x), Word::Int(y)];
                client.ask(top.own, c"show_window_menu", &words);
            }
            Act::Close => self.close(heard),
        }
    }

    fn turn(&mut self, how: usize, axis: u32, by: f64) {
        self.turned[how][usize::from(axis == 0)] += by;
    }

    /// Shows parts of a picture whose rows lie one after another, each pixel as 0xffRRGGBB, the whole of it at first and
    /// at another size. Not where the compositor still has both of the window's own.
    pub fn show(&mut self, picture: &[u32], size: [u32; 2], parts: &[Part]) -> bool {
        if self.pictures.as_ref().is_none_or(|pictures| pictures.size != size) {
            let next = self.paint(size);
            let before = std::mem::replace(&mut self.pictures, next);
            for buffer in before.into_iter().flat_map(|pictures| pictures.buffers) {
                end(&self.held.client, buffer.object);
            }
        }
        let Some(pictures) = &mut self.pictures else {
            return false;
        };
        let Some(free) = pictures.buffers.iter().position(|buffer| !buffer.busy) else {
            return false;
        };
        let start = if free == 0 { 0 } else { bytes(size) };
        let missing = std::mem::take(&mut pictures.buffers[free].missing);
        for part in missing.iter().chain(parts) {
            if write(&pictures.file, start, picture, size, *part).is_err() {
                return false;
            }
        }
        let other = &mut pictures.buffers[1 - free];
        // What it lacks is written anew before it is shown, once each however often it has changed.
        other.missing.extend_from_slice(parts);
        if other.missing.len() > 64 {
            other.missing = vec![[0, 0, size[0], size[1]]];
        }
        pictures.buffers[free].busy = true;
        let buffer = pictures.buffers[free].object;
        self.ask();
        let (client, surface) = (&self.held.client, self.held.surface);
        client.ask(
            surface,
            c"attach",
            &[Word::Object(Some(buffer)), Word::Int(0), Word::Int(0)],
        );
        for [left, top, right, bottom] in parts {
            let whole = |side: u32| Word::Int(i32::try_from(side).unwrap_or(i32::MAX));
            let words = [whole(*left), whole(*top), whole(right - left), whole(bottom - top)];
            client.ask(surface, c"damage_buffer", &words);
        }
        self.commit();
        self.held.client.flush();
        true
    }

    /// Makes two pictures of so many pixels, which have none of them yet.
    fn paint(&self, size: [u32; 2]) -> Option<Pictures> {
        const OPAQUE: u32 = 1;
        let client = &self.held.client;
        let one = bytes(size);
        let file = keptone_sys::shared::file(c"keptone", 2 * one).ok()?;
        let all = i32::try_from(2 * one).ok().filter(|all| *all > 0)?;
        let words = [Word::New, Word::File(file.as_raw_fd()), Word::Int(all)];
        let pool = client.make(self.shm, c"create_pool", client.core.shm_pool, &words)?;
        let [wide, high] = size.map(|side| i32::try_from(side).unwrap_or(0));
        let buffer = |from: i32| {
            let words = [from, wide, high, 4 * wide].map(Word::Int);
            let words = [&[Word::New], words.as_slice(), &[Word::Uint(OPAQUE)]].concat();
            let object = client.make(pool, c"create_buffer", client.core.buffer, &words)?;
            hear(client, object, &self.ears);
            Some(Buffer {
                object,
                busy: false,
                missing: Vec::new(),
            })
        };
        let buffers = [buffer(0)?, buffer(all / 2)?];
        end(client, pool);
        Some(Pictures { file, size, buffers })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let client = &self.held.client;
        let buffers = self.pictures.take().into_iter().flat_map(|pictures| pictures.buffers);
        let first = [self.shape, self.shapes, self.fraction, self.viewport];
        if let Role::Top(top) = &mut self.role {
            top.frame.iter_mut().for_each(|frame| frame.end(client));
        }
        self.board.iter_mut().for_each(|board| board.end(client, &self.ears));
        self.method.iter().for_each(|method| method.end(client));
        // The window's own after what is about it, and each before what it was made of.
        let own = match &self.role {
            Role::Top(top) => top.objects().to_vec(),
            Role::Part(part) => vec![Some(*part)],
        };
        let last = [self.word, self.pointer, self.keyboard, self.seat, Some(self.shm)];
        let all = buffers
            .map(|buffer| buffer.object)
            .chain(first.into_iter().chain(own).flatten());
        for object in all.chain(last.into_iter().chain(self.others).flatten()) {
            end(client, object);
        }
        client.flush();
    }
}

/// What a window says to itself, beside what the compositor says.
const RESIZED: &CStr = c"resized";
const RESCALED: &CStr = c"rescaled";

/// Has an object's events noted.
#[expect(unsafe_code, reason = "the library keeps where the ears are")]
fn hear(client: &Client, object: Object, ears: &Ears) {
    // SAFETY: the ears lie in a box that the window has, which lets its objects go before it. The surface may stay
    // longer, but what it hears is given out by the window's own asking alone.
    unsafe { client.hear(object, ears) };
}

/// The text of so many bytes that a file has with one after it that ends it, none where it has fewer.
fn text_of(file: &OwnedFd, size: u32) -> Option<Vec<u8>> {
    let size = usize::try_from(size).ok()?.checked_sub(1)?;
    let mut text = Vec::new();
    text.try_reserve_exact(size).ok()?;
    text.resize(size, 0);
    let file = File::from(file.try_clone().ok()?);
    file.read_exact_at(&mut text, 0).ok()?;
    Some(text)
}

/// Something that the compositor has.
fn global(said: Said) -> Option<Global> {
    let mut values = said.values.into_iter();
    match (said.name.to_bytes(), values.next(), values.next(), values.next()) {
        (b"global", Some(Value::Uint(number)), Some(Value::Text(name)), Some(Value::Uint(version))) => {
            Some((number, name, version))
        }
        _ => None,
    }
}

const fn button(number: u32) -> Option<Button> {
    // As Linux numbers them.
    match number {
        0x110 => Some(Button::Primary),
        0x111 => Some(Button::Secondary),
        0x112 => Some(Button::Middle),
        _ => None,
    }
}

/// A picture in memory that stays as it is, of pixels in one of the formats that every compositor has.
fn still(client: &Client, shm: Object, format: u32, size: [u32; 2], picture: &[u32]) -> Option<Object> {
    let file = keptone_sys::shared::file(c"keptone-frame", bytes(size)).ok()?;
    write(&file, 0, picture, size, [0, 0, size[0], size[1]]).ok()?;
    let all = i32::try_from(bytes(size)).ok()?;
    let words = [Word::New, Word::File(file.as_raw_fd()), Word::Int(all)];
    let pool = client.make(shm, c"create_pool", client.core.shm_pool, &words)?;
    let [wide, high] = size.map(|side| i32::try_from(side).unwrap_or(0));
    let words = [0, wide, high, 4 * wide].map(Word::Int);
    let words = [&[Word::New], words.as_slice(), &[Word::Uint(format)]].concat();
    let made = client.make(pool, c"create_buffer", client.core.buffer, &words);
    end(client, pool);
    made
}

/// How many bytes a picture has.
fn bytes([wide, high]: [u32; 2]) -> u64 {
    4 * u64::from(wide) * u64::from(high)
}

/// Writes a part of a picture to its place in a file where the whole of it begins at a byte.
fn write(
    file: &File,
    start: u64,
    picture: &[u32],
    [wide, _]: [u32; 2],
    [left, top, right, bottom]: Part,
) -> std::io::Result<()> {
    for row in top..bottom {
        let first = u64::from(row) * u64::from(wide) + u64::from(left);
        let from = usize::try_from(first).unwrap_or(usize::MAX);
        let count = usize::try_from(right - left).unwrap_or(0);
        let pixels = picture.get(from..from.saturating_add(count)).unwrap_or(&[]);
        let row: Vec<u8> = pixels.iter().flat_map(|pixel| pixel.to_ne_bytes()).collect();
        file.write_all_at(&row, start + 4 * first)?;
    }
    Ok(())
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

/// A length in the compositor's units, the nearest whole one.
#[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "far below 2³¹")]
fn units(length: f64) -> i32 {
    (length.round() as i32).max(1)
}

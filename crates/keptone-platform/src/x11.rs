// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A window on X11, through XCB (docs/DESIGN.md §8.1): a child of the host's window,
//! or one that the window manager has.
//!
//! The window has a connection to the server of its own, so that what it hears is its
//! own alone, and is heard by whoever has it without a word to the host. Who draws on
//! it has another one ([`Line`]): a graphics processor's driver reads from its
//! connection on threads of its own, and would take the window's events away from under
//! who waits for them. The display's word for the next frame is the Present extension's
//! that a refresh has come \[X-PRESENT\], one of another count than the last one's, since
//! Xwayland tells at once of the refresh that is over where the next one is asked for
//! \[XWAYLAND-PRESENT\]. Where a server has no such extension, a clock of 60 frames a second
//! takes its place.
//!
//! The keyboard is the host's but for as long as the window takes it. Then the window has the
//! server's focus itself, as a click gives it to one of VST3's own toolkit \[VSTGUI\]: it hands
//! on to whoever had it before every key that it has no use for, and gives it back to that one
//! in the end. By the protocol of windows within others \[XEMBED\] a host would keep the
//! focus and hand on what comes. But its shortcuts are looked for first there, so that a digit
//! or a letter that is one never comes, and the protocol has no word for a field that needs them
//! all. While a text of words is written the user's input method hears of each key before the
//! window does, over the session's bus.

mod board;
mod xcb;

use crate::bus::method::{Heard, Method};
use crate::spare::{Spare, Spares, Stroke};
use crate::xkb::Keyboard;
use crate::{Button, Composition, Event, Modifiers, Part, Point, Pointer, Takes};
use board::Board;
use std::ffi::{CStr, CString, c_int, c_void};
use std::os::fd::BorrowedFd;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use xcb::{Bytes, OfKeys, Present, Xcb};

unsafe extern "C" {
    fn free(memory: *mut c_void);
}

/// What XCB has allocated for whoever asked: a reply or an event.
#[derive(Debug)]
struct Given(NonNull<Bytes>);

impl Given {
    /// Takes what a function of XCB's gave, if it gave anything.
    ///
    /// # Safety
    ///
    /// The pointer is null or XCB's own to free, with 32 bytes at the least.
    unsafe fn new(bytes: *mut Bytes) -> Option<Self> {
        NonNull::new(bytes).map(Self)
    }

    fn bytes(&self) -> Bytes {
        // SAFETY: every reply and every event of XCB's has 32 bytes at the least, and this has it to itself.
        unsafe { self.0.read() }
    }

    /// What it is as an event.
    fn event(&self) -> Told {
        let bytes = self.bytes();
        // An extension's event says how many words of four bytes it has beyond the first 32, and XCB puts one of its own
        // before them.
        let has_more = bytes[0] & 0x7f == 35 && four(&bytes, 4) >= 2;
        let more = self.0.as_ptr().cast::<u8>().wrapping_add(36).cast::<[u8; 8]>();
        // SAFETY: where it says so, they are there to be read.
        let refresh = has_more.then(|| unsafe { more.read() });
        (bytes, refresh.map_or(0, u64::from_ne_bytes))
    }
}

/// An event's first bytes, and the count of the refresh that one of the Present extension's is of, which lies beyond
/// them.
type Told = (Bytes, u64);

impl Drop for Given {
    fn drop(&mut self) {
        // SAFETY: XCB allocates replies and events by C's own means for whoever takes them to free.
        unsafe { free(self.0.as_ptr().cast()) };
    }
}

/// Some bytes of a reply or of an event as a number, in the processor's order, in which XCB has them.
fn two(bytes: &Bytes, at: usize) -> u16 {
    u16::from_ne_bytes([bytes[at], bytes[at + 1]])
}

fn four(bytes: &Bytes, at: usize) -> u32 {
    u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn signed(bytes: &Bytes, at: usize) -> f64 {
    f64::from(two(bytes, at).cast_signed())
}

/// A connection to the server.
#[derive(Debug)]
struct Connection {
    xcb: Xcb,
    raw: NonNull<c_void>,
}

// SAFETY: XCB's functions may be called on one connection by any thread and by several at once.
unsafe impl Send for Connection {}
// SAFETY: as above.
unsafe impl Sync for Connection {}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: nobody uses the connection any more, as everybody who does holds this. The server lets its windows go
        // with it.
        unsafe { (self.xcb.xcb_disconnect)(self.raw.as_ptr()) };
    }
}

impl Connection {
    /// Connects to a display by its name, or to the one that the environment names.
    fn new(display: Option<&CStr>) -> Option<(Self, c_int)> {
        let xcb = Xcb::load()?;
        let mut screen = 0;
        // SAFETY: the name is null or a string that ends, and the place for the screen's number is there.
        let raw = unsafe { (xcb.xcb_connect)(display.map_or(null(), CStr::as_ptr), &raw mut screen) };
        // Never null by XCB's word, even where there is no server.
        let connection = Self {
            xcb,
            raw: NonNull::new(raw)?,
        };
        connection.is_well().then_some((connection, screen))
    }

    fn raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }

    /// Whether the server is there and takes what it is told.
    fn is_well(&self) -> bool {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_connection_has_error)(self.raw()) == 0 }
    }

    fn flush(&self) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_flush)(self.raw()) };
    }

    /// A new name for something of the client's.
    fn name(&self) -> u32 {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_generate_id)(self.raw()) }
    }

    /// The number of a name that the server knows; none where it does not, or is asked to learn it and cannot.
    fn atom(&self, name: &CStr, known: bool) -> Option<u32> {
        let length = u16::try_from(name.count_bytes()).ok()?;
        // SAFETY: the connection is there, and the name has so many bytes.
        let asked = unsafe { (self.xcb.xcb_intern_atom)(self.raw(), u8::from(known), length, name.as_ptr()) };
        // SAFETY: the request is this connection's, and nobody asks for the error.
        let reply = unsafe { (self.xcb.xcb_intern_atom_reply)(self.raw(), asked, null_mut()) };
        // SAFETY: the function gives a reply to free, or none.
        let reply = unsafe { Given::new(reply) }?;
        Some(four(&reply.bytes(), 8)).filter(|atom| *atom != 0)
    }

    /// The bytes of a window's property.
    fn property(&self, window: u32, name: u32) -> Option<Vec<u8>> {
        self.value(window, name, false).map(|(_, bytes)| bytes)
    }

    /// The type of a window's property and its bytes, which may be taken away with that.
    fn value(&self, window: u32, name: u32, takes: bool) -> Option<(u32, Vec<u8>)> {
        // More words of four bytes than a server has for one.
        const ALL: u32 = u32::MAX >> 3;
        // SAFETY: the connection is there. The type is any one.
        let asked = unsafe { (self.xcb.xcb_get_property)(self.raw(), u8::from(takes), window, name, 0, 0, ALL) };
        // SAFETY: the request is this connection's, and nobody asks for the error.
        let reply = unsafe { (self.xcb.xcb_get_property_reply)(self.raw(), asked, null_mut()) };
        // SAFETY: the function gives a reply to free, or none.
        let reply = unsafe { Given::new(reply) }?;
        // SAFETY: the reply is one for a property.
        let length = unsafe { (self.xcb.xcb_get_property_value_length)(reply.0.as_ptr()) };
        // SAFETY: the reply is one for a property.
        let value = unsafe { (self.xcb.xcb_get_property_value)(reply.0.as_ptr()) };
        let length = usize::try_from(length).ok().filter(|_| !value.is_null())?;
        // SAFETY: the reply has so many bytes there, and stays until they have been copied.
        let bytes = unsafe { std::slice::from_raw_parts(value, length) }.to_vec();
        Some((four(&reply.bytes(), 8), bytes))
    }

    /// The property of the window that has a selection.
    fn property_of_owner(&self, selection: &CStr, name: &CStr) -> Option<Vec<u8>> {
        let (selection, name) = (self.atom(selection, true)?, self.atom(name, true)?);
        self.property(self.owner(selection)?, name)
    }

    /// The window that has a selection.
    fn owner(&self, selection: u32) -> Option<u32> {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_get_selection_owner)(self.raw(), selection) };
        // SAFETY: the request is this connection's, and nobody asks for the error.
        let reply = unsafe { (self.xcb.xcb_get_selection_owner_reply)(self.raw(), asked, null_mut()) };
        // SAFETY: the function gives a reply to free, or none.
        let reply = unsafe { Given::new(reply) }?;
        Some(four(&reply.bytes(), 8)).filter(|owner| *owner != 0)
    }

    /// Takes a selection for a window, by the time of what the user has done for that.
    fn own(&self, window: u32, selection: u32, time: u32) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_set_selection_owner)(self.raw(), window, selection, time) };
    }

    /// Asks whoever has a selection to put it, by a target, into a property of a window.
    fn convert(&self, window: u32, [selection, target, property]: [u32; 3], time: u32) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_convert_selection)(self.raw(), window, selection, target, property, time) };
        self.flush();
    }

    /// Tells another client's window an event of these words, of which the first one is its number.
    fn tell(&self, window: u32, words: [u32; 6]) {
        let mut event: Bytes = [0; 32];
        for (place, word) in event.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *place = word.to_ne_bytes();
        }
        // Its number is one byte, the first one of all.
        event[..4].copy_from_slice(&[u8::try_from(words[0]).unwrap_or(0), 0, 0, 0]);
        // SAFETY: the connection is there, and an event has 32 bytes. A window that has gone is passed over.
        unsafe { (self.xcb.xcb_send_event)(self.raw(), 0, window, 0, event.as_ptr().cast()) };
        self.flush();
    }

    /// Asks the server for some events of a window, another client's as well.
    fn select(&self, window: u32, events: u32) {
        const BIT: u32 = 1 << 11;
        let list = (&raw const events).cast();
        // SAFETY: the connection is there, and there is a word for the one bit. A window that has gone is passed over.
        unsafe { (self.xcb.xcb_change_window_attributes)(self.raw(), window, BIT, list) };
    }

    /// How many bytes a property can be given at once.
    fn most(&self) -> usize {
        /// What says whose property it is, and how long the request.
        const HEAD: usize = 32;
        // SAFETY: the connection is there.
        let words = unsafe { (self.xcb.xcb_get_maximum_request_length)(self.raw()) };
        4 * index(words) - HEAD
    }

    /// The window that has the keyboard's focus, or one of the numbers that stand for none, and what comes after it
    /// where it goes.
    fn focus(&self) -> Option<(u32, u8)> {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_get_input_focus)(self.raw()) };
        // SAFETY: the request is this connection's, and nobody asks for the error.
        let reply = unsafe { (self.xcb.xcb_get_input_focus_reply)(self.raw(), asked, null_mut()) };
        // SAFETY: the function gives a reply to free, or none.
        let reply = unsafe { Given::new(reply) }?.bytes();
        Some((four(&reply, 8), reply[1]))
    }

    /// Has the server press a key that goes on once more each time, without letting it go before that: once it has been
    /// asked for its extension for keyboards ([`Keyboard::of_server`]).
    fn press_on(&self) {
        let Some(keys) = OfKeys::load() else { return };
        let (keyboard, bit) = (xcb::CORE_KEYBOARD, xcb::PRESSES_ON);
        // SAFETY: the connection is there.
        let asked = unsafe { (keys.xcb_xkb_per_client_flags)(self.raw(), keyboard, bit, bit, 0, 0, 0) };
        // SAFETY: as above. Nobody waits for the answer.
        unsafe { (self.xcb.xcb_discard_reply)(self.raw(), asked.sequence) };
    }

    /// Gives the focus to a window, by the time of what the user has done for that.
    fn give_focus(&self, (window, next): (u32, u8), time: u32) {
        // SAFETY: the connection is there. A window that has gone is passed over.
        unsafe { (self.xcb.xcb_set_input_focus)(self.raw(), next, window, time) };
        self.flush();
    }

    /// Sets a property of whole words, or of bytes for a format of 8.
    fn set(&self, window: u32, [name, kind]: [u32; 2], format: u8, bytes: &[u8]) {
        let count = u32::try_from(bytes.len()).unwrap_or(0) / (u32::from(format) / 8);
        let value = bytes.as_ptr().cast();
        // SAFETY: the connection is there, and the value has so many items of this format.
        unsafe { (self.xcb.xcb_change_property)(self.raw(), 0, window, name, kind, format, count, value) };
    }

    /// The number of an extension's requests and events, where the server has it.
    fn extension(&self, name: &CStr) -> Option<u8> {
        let length = u16::try_from(name.count_bytes()).ok()?;
        // SAFETY: the connection is there, and the name has so many bytes.
        let asked = unsafe { (self.xcb.xcb_query_extension)(self.raw(), length, name.as_ptr()) };
        // SAFETY: the request is this connection's, and nobody asks for the error.
        let reply = unsafe { (self.xcb.xcb_query_extension_reply)(self.raw(), asked, null_mut()) };
        // SAFETY: the function gives a reply to free, or none.
        let reply = unsafe { Given::new(reply) }?.bytes();
        (reply[8] != 0).then_some(reply[9])
    }
}

/// The colours of a window whose pixels are 0xRRGGBB, or 0xAARRGGBB where they are 32 bits deep.
#[derive(Clone, Copy, Debug)]
struct Colours {
    visual: u32,
    depth: u8,
}

/// What a screen has of use.
#[derive(Clone, Copy, Debug)]
struct Ground {
    number: c_int,
    root: u32,
    colours: Colours,
}

/// A screen by its number, and colours of it, of 24 bits where it has such.
fn ground(connection: &Connection, number: c_int) -> Option<Ground> {
    const TRUE_COLOUR: u8 = 4;
    let xcb = &connection.xcb;
    // SAFETY: the connection is there and is well, so that it has the server's description.
    let setup = unsafe { (xcb.xcb_get_setup)(connection.raw()) };
    // SAFETY: the description is the connection's.
    let mut screens = unsafe { (xcb.xcb_setup_roots_iterator)(setup) };
    for _ in 0..number {
        if screens.rem <= 1 {
            break;
        }
        // SAFETY: there is another one after it.
        unsafe { (xcb.xcb_screen_next)(&raw mut screens) };
    }
    if screens.rem < 1 {
        return None;
    }
    // SAFETY: the iterator is at a screen of the description's, which goes with the connection.
    let screen = unsafe { &*screens.data };
    let mut found: Option<Colours> = None;
    // SAFETY: the screen is the description's.
    let mut depths = unsafe { (xcb.xcb_screen_allowed_depths_iterator)(screen) };
    while depths.rem > 0 {
        // SAFETY: the iterator is at a depth of the screen's.
        let depth = unsafe { &*depths.data };
        // SAFETY: the depth is the description's.
        let mut visuals = unsafe { (xcb.xcb_depth_visuals_iterator)(depth) };
        while visuals.rem > 0 {
            // SAFETY: the iterator is at a visual of the depth's.
            let visual = unsafe { &*visuals.data };
            let known = visual.class == TRUE_COLOUR
                && [visual.red_mask, visual.green_mask, visual.blue_mask] == [0x00ff_0000, 0xff00, 0xff]
                && [24, 32].contains(&depth.depth);
            // The screen's own before others, and one that shows nothing through before one that might.
            let better = |now: Colours| {
                now.visual != screen.root_visual && (visual.visual_id == screen.root_visual || depth.depth < now.depth)
            };
            if known && found.is_none_or(better) {
                found = Some(Colours {
                    visual: visual.visual_id,
                    depth: depth.depth,
                });
            }
            // SAFETY: the iterator is at one of the depth's, or gets to the end of them.
            unsafe { (xcb.xcb_visualtype_next)(&raw mut visuals) };
        }
        // SAFETY: the iterator is at one of the screen's, or gets to the end of them.
        unsafe { (xcb.xcb_depth_next)(&raw mut depths) };
    }
    Some(Ground {
        number,
        root: screen.root,
        colours: found?,
    })
}

/// A connection and the window that it has.
#[derive(Debug)]
struct Held {
    connection: Connection,
    window: u32,
}

impl Drop for Held {
    fn drop(&mut self) {
        let connection = &self.connection;
        // SAFETY: the connection is there.
        unsafe { (connection.xcb.xcb_destroy_window)(connection.raw(), self.window) };
        // Whoever has closed the window finds it gone, as the server has done what came before this once it answers.
        let _ = connection.atom(c"WM_PROTOCOLS", true);
    }
}

/// A connection by which a graphics processor's driver draws on every window of a server's, and the name that the
/// server was given.
///
/// It stays open for as long as the driver is there: Mesa's, for one, knows a connection again by its address, and
/// passes over what a new one has to begin with where that lies at the address of one that has been closed. The server
/// then takes none of the frames \[MESA-X11\].
#[derive(Debug)]
pub struct Line {
    display: Option<CString>,
    connection: Arc<Connection>,
}

/// What draws on the window, and by which connection; the window stays as long.
#[derive(Debug)]
pub struct Place {
    connection: Arc<Connection>,
    held: Arc<Held>,
}

impl Place {
    /// XCB's connection and the window's number, for a graphics processor's driver.
    pub fn raw(&self) -> (*mut c_void, u32) {
        (self.connection.raw(), self.held.window)
    }
}

/// How the window comes to know when the display takes the next frame.
#[derive(Debug)]
enum Word {
    /// By the extension's events.
    Present(Refreshes),
    /// By a clock.
    Clock,
}

/// The display's refreshes, as the Present extension tells of them.
#[derive(Debug)]
struct Refreshes {
    present: Present,
    /// The number of the extension's events.
    number: u8,
    /// The count of the refresh that the last word was of.
    last: Option<u64>,
    /// How many after it the one is that is asked for.
    next: u64,
}

/// What the window has to do with the keyboard.
#[derive(Debug, Default)]
struct Keys {
    /// Which keys it takes, and whether it has it.
    takes: Takes,
    has: bool,
    /// What the keys mean.
    map: Option<Keyboard>,
    /// Who had the focus before it, and when a button was pressed on the window or let go last, by the server's clock: a
    /// key has been pressed there while the window had the focus, which the server takes for older than the last change.
    before: Option<(u32, u8)>,
    pointed: u32,
    /// When either was.
    acted: u32,
    /// Who is told of the keys that the window does not take.
    spares: Option<Spares>,
    /// Whether the window is one of the desktop's own, which its user gives the focus.
    is_own: bool,
}

impl Keys {
    /// Notes when a button has been pressed or let go, by the event that tells of it.
    fn point(&mut self, event: &Bytes) {
        self.pointed = four(event, 4);
        self.acted = self.pointed;
    }

    /// Whether the window hears of keys whenever it has the focus.
    const fn stays(&self) -> bool {
        self.is_own && self.spares.is_some()
    }

    /// What the server is to tell of while the window takes no keys.
    const fn events(&self) -> u32 {
        if self.stays() {
            WITH_KEYS
        } else if self.is_own {
            ON_ITS_OWN
        } else {
            EVENTS
        }
    }
}

/// A window.
#[derive(Debug)]
pub struct Window {
    held: Arc<Held>,
    /// The server's name, where somebody has given it.
    display: Option<CString>,
    /// An event that came before anybody asked.
    early: Option<Told>,
    ground: Ground,
    word: Word,
    /// Whether it has been asked for and has not come.
    asked: bool,
    /// When the clock says it, where there is no extension.
    due: Option<Instant>,
    /// What draws pixels.
    pen: u32,
    close: Option<u32>,
    size: [u32; 2],
    /// Where the pointer is, if it is over the window.
    over: Option<Point>,
    keys: Keys,
    board: Board,
    /// The input method, with the keys that wait for its word; where the user writes a text of words; and where the window's
    /// upper left corner is on the screen, by what the server has told last of the pointer or of a key.
    method: Method<(Bytes, Modifiers)>,
    writes: Option<Part>,
    corner: [i32; 2],
    gone: bool,
}

/// The window's own events, and those that the server tells of it, of its properties the last.
const EVENTS: u32 = 1 << 2 | 1 << 3 | 1 << 4 | 1 << 5 | 1 << 6 | 1 << 15 | 1 << 17 | 1 << 22;
/// Those of the keyboard as well. While they are asked for the server hands them to the window that the pointer is over
/// even if another one around it has the focus, as the host's: so only for as long as the window has the focus itself.
const WITH_KEYS: u32 = ON_ITS_OWN | 1 << 0 | 1 << 1;
/// The focus' alone, which one of the desktop's own windows may have at any time from the beginning on.
const ON_ITS_OWN: u32 = EVENTS | 1 << 21;

/// How long a frame takes where nobody says when the next one is due.
const FRAME: Duration = Duration::from_micros(16_667);

impl Window {
    /// Opens a window of so many pixels, and shows it: within another one of the server's, or, where it has a title, one
    /// of its own, which is kept above the other where there is one.
    pub fn new(display: Option<&CStr>, other: Option<u32>, title: Option<&str>, size: [u32; 2]) -> Option<Self> {
        // How many this process has opened.
        static OPENED: AtomicU32 = AtomicU32::new(0);
        let (connection, screen) = Connection::new(display)?;
        let ground = ground(&connection, screen)?;
        let (raw, xcb) = (connection.raw(), &connection.xcb);
        let Colours { visual, depth } = ground.colours;
        // The server gives its next client the numbers of one that has gone, of whose windows a window manager may still
        // be taking leave: so each of this process' has another one.
        for _ in 0..OPENED.fetch_add(1, Ordering::Relaxed) % 4096 {
            connection.name();
        }
        let (window, colormap, pen) = (connection.name(), connection.name(), connection.name());
        // SAFETY: the connection is there, and the visual is one of its screen.
        unsafe { (xcb.xcb_create_colormap)(raw, 0, colormap, ground.root, visual) };
        // No ground of the server's, the border's colour, that the picture stays at its corner as the size changes, the
        // events, and the colours: each for one bit, in the bits' order.
        let bits: u32 = 1 | 1 << 3 | 1 << 4 | 1 << 11 | 1 << 13;
        let keys = Keys {
            is_own: title.is_some(),
            ..Keys::default()
        };
        let values = [0, 0, 1, keys.events(), colormap];
        let [wide, high] = size.map(short);
        let on = other.filter(|_| title.is_none()).unwrap_or(ground.root);
        let list = values.as_ptr().cast();
        // SAFETY: the connection is there, and the list has a word for each of the bits.
        unsafe { (xcb.xcb_create_window)(raw, depth, window, on, 0, 0, wide, high, 0, 1, visual, bits, list) };
        // SAFETY: the connection is there, and there is no value to the pen's description.
        unsafe { (xcb.xcb_create_gc)(raw, pen, window, 0, null()) };
        let close = if let Some(title) = title {
            const TRANSIENT_FOR: u32 = 68;
            const WINDOW: u32 = 33;
            if let Some(other) = other {
                connection.set(window, [TRANSIENT_FOR, WINDOW], 32, &other.to_ne_bytes());
            }
            title_of(&connection, window, title);
            let protocols = connection.atom(c"WM_PROTOCOLS", false);
            let close = connection.atom(c"WM_DELETE_WINDOW", false);
            if let Some((protocols, close)) = protocols.zip(close) {
                const ATOM: u32 = 4;
                connection.set(window, [protocols, ATOM], 32, &close.to_ne_bytes());
            }
            close
        } else {
            // The protocol of windows within others: its version 0, and that the window is to be shown.
            if let Some(embedded) = connection.atom(c"_XEMBED_INFO", false) {
                connection.set(window, [embedded; 2], 32, &[0u32, 1].map(u32::to_ne_bytes).concat());
            }
            None
        };
        // SAFETY: the connection is there.
        unsafe { (xcb.xcb_map_window)(raw, window) };
        let word = present(&connection, window).map_or(Word::Clock, Word::Present);
        connection.flush();
        // Of a window that the server has not made, as where the other one is none of its own, it has no property
        // either, not even an empty one.
        let is_there = connection.property(window, NAME).is_some();
        (is_there && connection.is_well()).then(|| Self {
            held: Arc::new(Held { connection, window }),
            display: display.map(CStr::to_owned),
            early: None,
            ground,
            word,
            asked: false,
            due: None,
            pen,
            close,
            size,
            over: None,
            keys,
            board: Board::default(),
            method: Method::default(),
            writes: None,
            corner: [0; 2],
            gone: false,
        })
    }

    /// Has the clipboard have a text, by what the user has done last.
    pub fn copy(&mut self, text: &str) {
        let Held { connection, window } = &*self.held;
        self.board.copy((connection, *window), self.keys.acted, text);
    }

    /// Asks for the clipboard's text.
    pub fn paste(&mut self) {
        let Held { connection, window } = &*self.held;
        self.board.ask((connection, *window), self.keys.acted);
    }

    /// The text that has come, once.
    pub const fn pasted(&mut self) -> Option<String> {
        self.board.take()
    }

    /// Takes the keyboard for as long as it is told of keys, or gives it back.
    pub fn take_keys(&mut self, takes: Takes) {
        let before = std::mem::replace(&mut self.keys.takes, takes);
        if (before == Takes::None) == (takes == Takes::None) {
            return;
        }
        if before == Takes::None {
            // Without one no key would mean anything here, and the host keeps them.
            self.read_map();
            if self.keys.map.is_some() {
                self.take_focus();
            }
            return;
        }
        let (connection, window) = (&self.held.connection, self.held.window);
        // Only what it has still.
        let is_own = connection.focus().is_some_and(|(focus, _)| focus == window);
        if let Some(before) = self.keys.before.take().filter(|_| is_own) {
            connection.give_focus(before, 0);
        }
        // Until here the server tells of the focus.
        self.select(self.keys.events());
        self.held.connection.flush();
    }

    /// Tells somebody of the keys that the window does not take, instead of handing them to whoever had the focus: one of
    /// the desktop's own windows whenever it has that.
    pub fn give_spares(&mut self, spares: Spares) {
        self.keys.spares = Some(spares);
        if self.keys.stays() {
            self.select(self.keys.events());
            // It may have the focus already.
            if self.keys.has {
                self.read_map();
            }
            self.held.connection.flush();
        }
    }

    /// Asks for the keyboard's map, as the user may have chosen another one since the last time.
    fn read_map(&mut self) {
        // SAFETY: the connection is there.
        self.keys.map = unsafe { Keyboard::of_server(self.held.connection.raw()) };
        self.held.connection.press_on();
    }

    /// Asks the server for some of its events.
    fn select(&self, events: u32) {
        self.held.connection.select(self.held.window, events);
    }

    /// Takes the server's focus.
    fn take_focus(&mut self) {
        /// Where the window goes with the focus, the one around it has it.
        const TO_THE_PARENT: u8 = 2;
        self.select(WITH_KEYS);
        let (connection, window) = (&self.held.connection, self.held.window);
        let before = connection.focus();
        // It may have it already, though the server's word of that is still to come.
        if before.is_none_or(|(focus, _)| focus != window) {
            self.keys.before = before;
            connection.give_focus((window, TO_THE_PARENT), self.keys.pointed);
        }
    }

    /// What a key does that is pressed, goes on or is let go: one of those that the window takes, or another one, of which
    /// whoever takes those is told, or whoever had the focus before. One that an input method has it hear of has the symbol
    /// that the method says, and may have no number.
    fn key(&mut self, event: &Bytes, symbol: Option<u32>, keys: Modifiers, heard: &mut Vec<Event>) {
        let (kind, key, state) = (event[0], u32::from(event[1]), u32::from(two(event, 28)));
        let stroke = if kind & 0x7f == 2 {
            Stroke::Pressed
        } else {
            Stroke::Released
        };
        let own = &mut self.keys;
        let Some(map) = &mut own.map else { return };
        // The keys that are held and the group are the event's own.
        map.hold([state & 0xff, 0, 0], [0, 0, state >> 13 & 3]);
        // A key is whose it was as it was pressed.
        let is_told = stroke == Stroke::Released && own.spares.as_ref().is_some_and(|spares| spares.has(key));
        let takes = own.takes;
        let meaning = symbol.map_or_else(|| map.press(key, keys), |own| map.means(own, keys));
        let meaning = meaning.filter(|own| takes.has(own));
        if let Some(meaning) = meaning.filter(|_| !is_told) {
            // As it is let go, it has done what it does.
            heard.extend((stroke == Stroke::Pressed).then_some(meaning));
            return;
        }
        // Not what a host has handed on, which has had it already, nor what is no key of the keyboard's.
        if kind & 0x80 != 0 || key == 0 {
            return;
        }
        if let Some(spares) = &mut own.spares {
            let (symbol, held) = (symbol.unwrap_or_else(|| map.symbol(key)), Spare::held(state));
            spares.tell(Spare {
                key,
                symbol,
                held,
                stroke,
            });
            return;
        }
        // Nor where nobody had the focus.
        let Some((before, _)) = own.before.filter(|(before, _)| *before > 1) else {
            return;
        };
        let mut event = *event;
        // The window in which it is pressed.
        event[12..16].copy_from_slice(&before.to_ne_bytes());
        let connection = &self.held.connection;
        // SAFETY: the connection is there, and an event has 32 bytes. A window that has gone is passed over.
        unsafe { (connection.xcb.xcb_send_event)(connection.raw(), 0, before, 0, event.as_ptr().cast()) };
        connection.flush();
    }

    /// Notes whether the window has the keyboard.
    fn has_keys(&mut self, has: bool, heard: &mut Vec<Event>) {
        if std::mem::replace(&mut self.keys.has, has) != has {
            self.keys.spares.iter_mut().for_each(Spares::let_go);
            if has && self.keys.stays() {
                self.read_map();
            }
            heard.push(Event::Focused(has));
            let before = self.method.composed();
            self.tell_the_method();
            if self.method.composed() != before {
                heard.push(Event::Composed);
            }
        }
    }

    /// Where it lies, for who draws on it by one of its connections, or by a new one that comes to them.
    pub fn place(&self, lines: &mut Vec<Line>) -> Option<Place> {
        let ours = |line: &&Line| line.display == self.display && line.connection.is_well();
        let connection = if let Some(line) = lines.iter().find(ours) {
            Arc::clone(&line.connection)
        } else {
            let connection = Arc::new(Connection::new(self.display.as_deref())?.0);
            lines.push(Line {
                display: self.display.clone(),
                connection: Arc::clone(&connection),
            });
            connection
        };
        let held = Arc::clone(&self.held);
        Some(Place { connection, held })
    }

    /// Its pixels across and down, as it last heard.
    pub const fn size(&self) -> [u32; 2] {
        self.size
    }

    /// What has something to read once the window has heard anything.
    pub fn file(&self) -> BorrowedFd<'_> {
        let connection = &self.held.connection;
        // SAFETY: the connection is there.
        let file = unsafe { (connection.xcb.xcb_get_file_descriptor)(connection.raw()) };
        // SAFETY: the file is the connection's, which stays as long as this is borrowed.
        unsafe { BorrowedFd::borrow_raw(file) }
    }

    /// Whether nothing has come that waits in memory, where who waits for the file would not see it.
    pub fn prepare(&mut self) -> bool {
        if self.early.is_none() {
            let connection = &self.held.connection;
            // SAFETY: the connection is there.
            let event = unsafe { (connection.xcb.xcb_poll_for_queued_event)(connection.raw()) };
            // SAFETY: the function gives an event to free, or none.
            self.early = unsafe { Given::new(event) }.map(|event| event.event());
        }
        self.early.is_none()
    }

    /// When it is to be asked for what it has heard at the latest.
    pub fn due(&self) -> Option<Instant> {
        [self.due, self.method.due()].into_iter().flatten().min()
    }

    /// Takes a clock for the display's word.
    #[cfg(test)]
    pub fn go_by_the_clock(&mut self) {
        self.word = Word::Clock;
    }

    /// Whether it has said that it is closed and hears nothing more, as its server has gone.
    pub fn is_over(&self) -> bool {
        self.gone && !self.held.connection.is_well()
    }

    /// Asks for the display's word that it takes the next frame, where that has not been asked for yet.
    pub fn ask(&mut self) {
        if std::mem::replace(&mut self.asked, true) {
            return;
        }
        let connection = &self.held.connection;
        match &self.word {
            Word::Present(Refreshes {
                present, last, next, ..
            }) => {
                // That refresh, or the next one where it is over.
                let (target, every, rest) = (last.map_or(0, |last| last.wrapping_add(*next)), 1, 0);
                let (raw, window) = (connection.raw(), self.held.window);
                // SAFETY: the connection is there.
                unsafe { (present.xcb_present_notify_msc)(raw, window, 0, target, every, rest) };
                connection.flush();
            }
            Word::Clock => self.due = Instant::now().checked_add(FRAME),
        }
    }

    /// Has the user write by the input method at a place, or no longer.
    pub fn write_at(&mut self, place: Option<Part>) {
        self.writes = place;
        self.tell_the_method();
    }

    /// Looks for the input method on the bus of an address from now on.
    pub fn look_on(&mut self, bus: &str) {
        self.method.look_on(bus);
    }

    /// What the user is writing by it.
    pub fn composed(&self) -> Composition {
        self.method.composed()
    }

    /// The bus on which the input method is, for the thread that waits: as something comes, and as there is room for more.
    pub fn pipes(&self) -> (Option<BorrowedFd<'_>>, Option<BorrowedFd<'_>>) {
        self.method.files()
    }

    /// Tells the input method where on the screen the user writes, for as long as the window has the keyboard.
    fn tell_the_method(&mut self) {
        let side = |side: u32| i32::try_from(side).unwrap_or(i32::MAX);
        let [x, y] = self.corner;
        let place = self.writes.filter(|_| self.keys.has);
        self.method.write_at(place.map(|[left, top, right, bottom]| {
            [
                x.saturating_add(side(left)),
                y.saturating_add(side(top)),
                side(right.saturating_sub(left)),
                side(bottom.saturating_sub(top)),
            ]
        }));
    }

    /// Has the input method hear of a key first, and says whether that waits for its word.
    fn offer(&mut self, event: &Bytes, keys: Modifiers) -> bool {
        let (key, state) = (u32::from(event[1]), u32::from(two(event, 28)));
        let Some(map) = &mut self.keys.map else { return false };
        map.hold([state & 0xff, 0, 0], [0, 0, state >> 13 & 3]);
        // By the numbers that Linux has for keys.
        let own = [map.symbol(key), key.saturating_sub(8), state & 0xff];
        self.method.strike((*event, keys), own, event[0] & 0x7f == 2).is_none()
    }

    /// Goes on with what the input method says.
    fn hear_the_method(&mut self, heard: &mut Vec<Event>) {
        let mut said = Vec::new();
        self.method.go_on(&mut said);
        for own in said {
            match own {
                Heard::Event(event) => heard.push(event),
                Heard::Key((event, keys)) => self.key(&event, None, keys, heard),
                // As the server would tell of it.
                Heard::Other([symbol, number, held], is_released) => {
                    let mut event = [0; 32];
                    event[0] = 2 + u8::from(is_released);
                    let number = (number > 0).then(|| number.saturating_add(8));
                    event[1] = number.and_then(|own| u8::try_from(own).ok()).unwrap_or(0);
                    event[28..30].copy_from_slice(&u16::try_from(held & 0xff).unwrap_or(0).to_ne_bytes());
                    self.key(&event, Some(symbol), modifiers(held), heard);
                }
            }
        }
    }

    /// Adds what the window has heard since it was last asked.
    pub fn events(&mut self, heard: &mut Vec<Event>) {
        if let Some(event) = self.early.take() {
            self.hear(&event, heard);
        }
        loop {
            let connection = &self.held.connection;
            // SAFETY: the connection is there.
            let event = unsafe { (connection.xcb.xcb_poll_for_event)(connection.raw()) };
            // SAFETY: the function gives an event to free, or none.
            let Some(event) = (unsafe { Given::new(event) }) else {
                break;
            };
            self.hear(&event.event(), heard);
        }
        self.hear_the_method(heard);

        if self.due.is_some_and(|due| due <= Instant::now()) {
            self.due = None;
            self.asked = false;
            heard.push(Event::Due);
        }

        if !self.held.connection.is_well() {
            self.close(heard);
        }
    }

    fn close(&mut self, heard: &mut Vec<Event>) {
        if !std::mem::replace(&mut self.gone, true) {
            heard.push(Event::Closed);
        }
    }

    /// What an event of the server's means.
    fn hear(&mut self, (event, refresh): &Told, heard: &mut Vec<Event>) {
        let at = || [signed(event, 24), signed(event, 26)];
        let keys = modifiers(u32::from(two(event, 28)));
        if (2..=8).contains(&event[0]) {
            // Of each the server says where it is on the screen as well.
            let side = |at: usize| i32::from(i16::from_ne_bytes([event[at], event[at + 1]]));
            self.corner = [side(20) - side(24), side(22) - side(26)];
        }
        // The highest bit tells what another client has sent, as a host does that hands the keys on.
        match event[0] & 0x7f {
            2 | 3 if self.keys.takes != Takes::None || self.keys.stays() => {
                self.keys.acted = four(event, 4);
                if !self.offer(event, keys) {
                    self.key(event, None, keys, heard);
                }
            }
            4 => {
                self.keys.point(event);
                heard.extend(pressed(event[1], at(), keys));
            }
            5 => {
                self.keys.point(event);
                heard.extend(button(event[1]).map(|button| Event::Pointer(Pointer::Released(button, at()))));
                // Whoever comes back to the window has it take the keyboard again.
                if self.keys.takes != Takes::None && !self.keys.has && self.keys.map.is_some() {
                    self.take_focus();
                }
            }
            // The server tells of the same place twice as the pointer comes.
            6 | 7 if self.over.map(|over| over.map(f64::to_bits)) != Some(at().map(f64::to_bits)) => {
                self.over = Some(at());
                Event::Pointer(Pointer::Moved(at(), keys)).follow(heard);
            }
            // Left for good, as it moves or as a button is let go beyond the window's sides, and not because
            // another client has taken it to itself for a moment.
            8 if event[30] != 1 => {
                self.over = None;
                heard.push(Event::Pointer(Pointer::Left));
            }
            // Not because the pointer is where it is, nor because another client has taken the keyboard for a moment.
            9 | 10 if event[1] < 5 && ![1, 2].contains(&event[8]) => self.has_keys(event[0] & 0x7f == 9, heard),
            12 if two(event, 16) == 0 => heard.push(Event::Lost),
            17 if four(event, 8) == self.held.window => self.close(heard),
            22 if four(event, 8) == self.held.window => {
                let size = [two(event, 20), two(event, 22)].map(u32::from);
                if size != self.size {
                    self.size = size;
                    Event::Resized(size).follow(heard);
                }
            }
            33 if self.close.is_some_and(|close| close == four(event, 12)) => self.close(heard),
            17 | 28..=31 => {
                let Held { connection, window } = &*self.held;
                if self.board.hear((connection, *window), event) {
                    heard.push(Event::Pasted);
                }
            }
            35 => {
                let Word::Present(refreshes) = &mut self.word else {
                    return;
                };
                // An event of the extension's that a refresh has come, and not that a picture has been shown.
                if refreshes.number == event[1] && two(event, 8) == 1 && event[10] == 1 {
                    self.asked = false;
                    if refreshes.last.replace(*refresh) == Some(*refresh) {
                        // The one that is over: the server tells of each before its time.
                        refreshes.next = 2;
                        self.ask();
                    } else {
                        heard.push(Event::Due);
                    }
                }
            }
            _ => {}
        }
    }

    /// Gives it another size.
    pub fn resize(&mut self, size: [u32; 2]) {
        let connection = &self.held.connection;
        // Its width and its height.
        let (bits, values) = (1 << 2 | 1 << 3, size.map(|side| side.clamp(1, 32_767)));
        let (raw, window) = (connection.raw(), self.held.window);
        // SAFETY: the connection is there, and the list has a word for each of the bits.
        unsafe { (connection.xcb.xcb_configure_window)(raw, window, bits, values.as_ptr().cast()) };
        connection.flush();
    }

    /// Shows parts of a picture whose rows lie one after another, each pixel as 0xffRRGGBB.
    pub fn show(&mut self, picture: &[u32], [width, _]: [u32; 2], parts: &[Part]) {
        let connection = &self.held.connection;
        let (raw, window) = (connection.raw(), self.held.window);
        // SAFETY: the connection is there.
        let most = unsafe { (connection.xcb.xcb_get_maximum_request_length)(raw) };
        for [left, top, right, bottom] in parts.iter().flat_map(|part| strips(*part, most)) {
            let sides = [right - left, bottom - top];
            let mut pixels: Vec<u32> = Vec::with_capacity(index(sides[0]) * index(sides[1]));
            for y in top..bottom {
                let row = index(y) * index(width);
                pixels.extend_from_slice(picture.get(row + index(left)..row + index(right)).unwrap_or(&[]));
            }
            if pixels.len() != index(sides[0]) * index(sides[1]) {
                return;
            }
            let ([wide, high], [x, y]) = (sides.map(short), [left, top].map(place));
            let (depth, length, list) = (
                self.ground.colours.depth,
                4 * sides[0] * sides[1],
                pixels.as_ptr().cast(),
            );
            // SAFETY: the connection is there, and the picture has so many bytes, four for each pixel, as a server
            // has them for this depth.
            unsafe {
                (connection.xcb.xcb_put_image)(raw, 2, window, self.pen, wide, high, x, y, 0, depth, length, list)
            };
        }
        connection.flush();
    }

    /// The scale that the desktop asks for, where it says one.
    pub fn scale(&self) -> Option<f64> {
        scale_of(&self.held.connection, &self.ground)
    }
}

/// The scale that the desktop of a server asks for, where there is a server and it says one.
pub fn scale(display: Option<&CStr>) -> Option<f64> {
    let (connection, screen) = Connection::new(display)?;
    let ground = ground(&connection, screen)?;
    scale_of(&connection, &ground)
}

/// The same by a connection: the desktop's settings say it, or the server's resources.
fn scale_of(connection: &Connection, ground: &Ground) -> Option<f64> {
    const RESOURCES: u32 = 23;
    let owner = CString::new(format!("_XSETTINGS_S{}", ground.number)).ok()?;
    let settings = connection.property_of_owner(&owner, c"_XSETTINGS_SETTINGS");
    let dots = settings.as_deref().and_then(dots_of_settings).or_else(|| {
        let resources = connection.property(ground.root, RESOURCES)?;
        dots_of_resources(&resources)
    })?;
    // Of the 96 that a pixel of the usual size makes.
    Some(dots / 96.0).filter(|scale| *scale > 0.0 && scale.is_finite())
}

/// A part of a picture in strips that a request has room for, which has so many words, a few of them its own.
fn strips([left, top, right, bottom]: Part, most: u32) -> impl Iterator<Item = Part> {
    let rows = most.saturating_sub(8) / right.saturating_sub(left).max(1);
    let rows = rows.max(1);
    let strip = move |from: u32| [left, from, right, bottom.min(from.saturating_add(rows))];
    (top..bottom)
        .step_by(index(rows))
        .map(strip)
        .filter(move |_| left < right)
}

/// The property that has a window's title by the old way.
const NAME: u32 = 39;

/// Gives a window of its own a title, by the old way and by the one in UTF-8.
fn title_of(connection: &Connection, window: u32, title: &str) {
    const STRING: u32 = 31;
    connection.set(window, [NAME, STRING], 8, title.as_bytes());
    let atoms = connection
        .atom(c"_NET_WM_NAME", false)
        .zip(connection.atom(c"UTF8_STRING", false));
    if let Some((name, kind)) = atoms {
        connection.set(window, [name, kind], 8, title.as_bytes());
    }
}

/// Asks the Present extension for its events of a window, where the server has it.
fn present(connection: &Connection, window: u32) -> Option<Refreshes> {
    const COMPLETE: u32 = 1 << 1;
    let number = connection.extension(c"Present")?;
    let present = Present::load()?;
    let raw = connection.raw();
    // The server asks to be told of the version before anything else.
    // SAFETY: the connection is there.
    let asked = unsafe { (present.xcb_present_query_version)(raw, 1, 0) };
    // SAFETY: the request is this connection's, and nobody asks for the error.
    let reply = unsafe { (present.xcb_present_query_version_reply)(raw, asked, null_mut()) };
    // SAFETY: the function gives a reply to free, or none.
    unsafe { Given::new(reply) }?;
    // SAFETY: the connection is there.
    unsafe { (present.xcb_present_select_input)(raw, connection.name(), window, COMPLETE) };
    Some(Refreshes {
        present,
        number,
        last: None,
        next: 1,
    })
}

/// The keys that change others, by the server's bits.
const fn modifiers(state: u32) -> Modifiers {
    Modifiers {
        shift: state & 1 != 0,
        control: state & 1 << 2 != 0,
        alt: state & 1 << 3 != 0,
    }
}

/// What a button's press is: its own, or a notch of a wheel.
fn pressed(number: u8, at: Point, keys: Modifiers) -> Option<Event> {
    let turned = |by: [f64; 2]| Some(Event::Pointer(Pointer::Scrolled(by, at, keys)));
    match number {
        4 => turned([0.0, -1.0]),
        5 => turned([0.0, 1.0]),
        6 => turned([-1.0, 0.0]),
        7 => turned([1.0, 0.0]),
        _ => button(number).map(|button| Event::Pointer(Pointer::Pressed(button, at, keys))),
    }
}

const fn button(number: u8) -> Option<Button> {
    match number {
        1 => Some(Button::Primary),
        2 => Some(Button::Middle),
        3 => Some(Button::Secondary),
        _ => None,
    }
}

/// The dots an inch in the server's resources, by the line `Xft.dpi: 144`.
fn dots_of_resources(resources: &[u8]) -> Option<f64> {
    let text = String::from_utf8_lossy(resources);
    text.lines()
        .find_map(|line| line.strip_prefix("Xft.dpi:")?.trim().parse().ok())
}

/// The dots an inch in the desktop's settings, by the number `Xft/DPI`, of which 1024 are one: a list after 12 bytes,
/// the first of which tells the order of the others' bytes, of settings with a kind, a name and a value.
fn dots_of_settings(settings: &[u8]) -> Option<f64> {
    let number = |at: usize| -> Option<u32> {
        let bytes = settings.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if settings[0] == 0 {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    };
    let half = |at: usize| -> Option<usize> {
        let bytes = settings.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(usize::from(if settings[0] == 0 {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }))
    };
    let mut at = 12;
    for _ in 0..number(8)? {
        let kind = *settings.get(at)?;
        let length = half(at + 2)?;
        let name = settings.get(at + 4..at + 4 + length)?;
        // The name ends at a multiple of four bytes, and a number of when it was last changed lies before the value.
        let value = at + 4 + length.next_multiple_of(4) + 4;
        at = match kind {
            0 if name == b"Xft/DPI" => return Some(f64::from(number(value)?.cast_signed()) / 1024.0),
            0 => value + 4,
            1 => value + 4 + index(number(value)?).next_multiple_of(4),
            2 => value + 8,
            _ => return None,
        };
    }
    None
}

/// A side of a window as the protocol has it, one pixel at the least.
fn short(side: u32) -> u16 {
    u16::try_from(side.clamp(1, 32_767)).unwrap_or(1)
}

/// A place within a window as the protocol has it.
fn place(at: u32) -> i16 {
    i16::try_from(at).unwrap_or(i16::MAX)
}

/// A number of the protocol's as a count of things in memory.
#[expect(clippy::as_conversions, reason = "a usize has 64 bits on every target")]
const fn index(number: u32) -> usize {
    number as usize
}

#[cfg(test)]
mod tests {
    use super::{FRAME, Window, Word, dots_of_resources, dots_of_settings, strips};
    use crate::{Event, Modifiers, Pointer};
    use std::ffi::CString;
    use std::time::Instant;

    #[test]
    fn a_part_is_cut_into_strips_that_a_request_has_room_for() {
        // 8 of the words are the request's own, so that there is room for three rows of 10 pixels.
        let cut: Vec<_> = strips([5, 2, 15, 10], 47).collect();
        assert_eq!(cut, [[5, 2, 15, 5], [5, 5, 15, 8], [5, 8, 15, 10]]);
        assert_eq!(strips([5, 2, 15, 10], 88).collect::<Vec<_>>(), [[5, 2, 15, 10]]);
        assert_eq!(strips([5, 2, 15, 10], 87).count(), 2);
        // A row at the least, and nothing of nothing.
        assert_eq!(strips([5, 2, 15, 5], 0).count(), 3);
        assert_eq!(strips([5, 2, 5, 10], 88).count() + strips([5, 2, 15, 2], 88).count(), 0);
    }

    /// A window on the tests' server, where there is one.
    fn window() -> Option<Window> {
        let display = std::env::var_os("KEPTONE_X11")?;
        let display = CString::new(display.into_encoded_bytes()).unwrap();
        Some(Window::new(Some(&display), None, Some(""), [20, 10]).unwrap())
    }

    #[test]
    fn a_place_that_the_server_tells_twice_is_told_once() {
        // As the pointer comes, moves and has left, by the server's numbers.
        const COMES: u8 = 7;
        const MOVES: u8 = 6;
        const LEAVES: u8 = 8;
        let Some(mut window) = window() else {
            return;
        };
        let mut tell = |kind: u8, x: u8| {
            let (mut event, mut heard) = ([0; 32], Vec::new());
            // With Shift held.
            (event[0], event[24], event[26], event[28]) = (kind, x, 6, 1);
            window.hear(&(event, 0), &mut heard);
            heard
        };
        let keys = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let at = |x: f64| [Event::Pointer(Pointer::Moved([x, 6.0], keys))];
        assert_eq!(tell(COMES, 5), at(5.0));
        assert_eq!(tell(MOVES, 5), []);
        assert_eq!(tell(MOVES, 6), at(6.0));
        assert_eq!(tell(LEAVES, 6), [Event::Pointer(Pointer::Left)]);
        assert_eq!(tell(COMES, 6), at(6.0));
    }

    #[test]
    fn a_refresh_that_is_told_of_twice_is_one() {
        // The kinds of the event of a refresh.
        const REFRESH: [u8; 2] = [1, 1];
        let Some(mut window) = window() else {
            return;
        };
        let number = match &window.word {
            Word::Present(refreshes) => refreshes.number,
            Word::Clock => panic!("the tests' server has no such extension"),
        };
        // An extension's event, of the kind that a refresh has come or another one.
        let mut tell = |number: u8, kinds: [u8; 2], refresh: u64| {
            let (mut event, mut heard) = ([0; 32], Vec::new());
            (event[0], event[1], event[8], event[10]) = (35, number, kinds[0], kinds[1]);
            window.asked = true;
            window.hear(&(event, refresh), &mut heard);
            // One that is not the word leaves it to come, and so does one that is over, for which another is asked.
            assert_eq!(window.asked, heard.is_empty());
            heard
        };
        assert_eq!(tell(number, REFRESH, 7), [Event::Due]);
        assert_eq!(tell(number, REFRESH, 8), [Event::Due]);
        for _ in 0..2 {
            assert_eq!(tell(number, REFRESH, 8), []);
        }
        assert_eq!(tell(number, REFRESH, 9), [Event::Due]);
        // Neither another extension's, nor that a picture has been shown, nor another event of this one's.
        for (number, kinds) in [(number + 1, REFRESH), (number, [1, 0]), (number, [0, 1])] {
            assert_eq!(tell(number, kinds, 10), []);
        }
        // A server that counts anew, as after the display has been off, has a new one all the same.
        assert_eq!(tell(number, REFRESH, 1), [Event::Due]);
    }

    #[test]
    fn a_clock_takes_the_place_of_the_displays_word() {
        let Some(mut window) = window() else {
            return;
        };
        // Who draws on the window reads from another connection than its events come by, the same one for each window.
        let mut lines = Vec::new();
        let place = window.place(&mut lines).unwrap();
        assert_ne!(place.raw().0, window.held.connection.raw());
        let another = self::window().unwrap().place(&mut lines).unwrap();
        assert_eq!(another.raw().0, place.raw().0);
        assert_ne!(another.raw().1, place.raw().1);
        assert_eq!(lines.len(), 1);
        window.go_by_the_clock();
        for _ in 0..2 {
            let (begin, mut heard) = (Instant::now(), Vec::new());
            window.ask();
            window.ask();
            assert!(window.due().unwrap() >= begin + FRAME);
            while !heard.contains(&Event::Due) {
                window.events(&mut heard);
            }
            assert!(begin.elapsed() >= FRAME && window.due().is_none());
            assert_eq!(heard.iter().filter(|event| **event == Event::Due).count(), 1);
        }
    }

    /// Settings of a string, a colour and the dots an inch, by bytes in one order or the other.
    fn settings(little: bool) -> Vec<u8> {
        let four = |n: u32| if little { n.to_le_bytes() } else { n.to_be_bytes() };
        let two = |n: u16| if little { n.to_le_bytes() } else { n.to_be_bytes() };
        let head = |kind: u8, name: &str| {
            let mut bytes = vec![kind, 0];
            bytes.extend(two(u16::try_from(name.len()).unwrap()));
            bytes.extend(name.as_bytes());
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            bytes.extend(four(7));
            bytes
        };
        [
            vec![u8::from(!little), 0, 0, 0],
            four(9).to_vec(),
            four(4).to_vec(),
            head(1, "Net/ThemeName"),
            four(6).to_vec(),
            b"Breeze\0\0".to_vec(),
            head(2, "Net/Colour"),
            vec![1; 8],
            head(0, "Net/DoubleClickTime"),
            four(400).to_vec(),
            head(0, "Xft/DPI"),
            four(144 * 1024 + 512).to_vec(),
        ]
        .concat()
    }

    #[test]
    fn the_dots_an_inch_are_read_from_the_desktops_settings() {
        for little in [true, false] {
            let settings = settings(little);
            assert_eq!(dots_of_settings(&settings), Some(144.5));
            // Cut anywhere, or with any byte another, they give a number or none.
            for n in 0..settings.len() {
                assert_eq!(dots_of_settings(&settings[..n]), None);
                for byte in [0, 1, 0x7f, 0xff] {
                    let mut other = settings.clone();
                    other[n] = byte;
                    let _ = dots_of_settings(&other);
                }
            }
        }
        assert_eq!(dots_of_settings(&[]), None);
    }

    #[test]
    fn the_dots_an_inch_are_read_from_the_servers_resources() {
        let resources = b"Xcursor.size:\t24\nXft.dpi:\t120\nXft.antialias:\t1\n";
        assert_eq!(dots_of_resources(resources), Some(120.0));
        for other in ["", "Xft.dpi:", "Xft.dpi:\tmany", "XXft.dpi: 96"] {
            assert_eq!(dots_of_resources(other.as_bytes()), None);
        }
    }
}

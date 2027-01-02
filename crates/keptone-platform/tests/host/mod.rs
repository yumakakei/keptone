// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host of the tests' own on an X11 server that `KEPTONE_X11` names, and never on
//! the desktop of whoever runs them (`ci/editor.sh` starts one without a screen), by a
//! connection of its own.

use keptone_platform::{Event, Lines, Raw, Window, wait};
use keptone_sys::declared::Passed;
use keptone_sys::functions;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{null_mut, without_provenance_mut};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Cookie(u32);

impl Passed for Cookie {
    const AS: (char, usize) = ('s', 4);
}

functions! {
    /// What the tests' host calls of XCB.
    unsafe extern Xcb in c"libxcb.so.1" {
        fn xcb_connect(*const c_char, *mut c_int) -> *mut c_void;
        fn xcb_connection_has_error(*mut c_void) -> c_int;
        fn xcb_disconnect(*mut c_void);
        fn xcb_get_setup(*mut c_void) -> *const u8;
        fn xcb_generate_id(*mut c_void) -> u32;
        fn xcb_flush(*mut c_void) -> c_int;
        fn xcb_create_window(*mut c_void, u8, u32, u32, i16, i16, u16, u16, u16, u16, u32, u32, *const c_void) -> Cookie;
        fn xcb_map_window(*mut c_void, u32) -> Cookie;
        fn xcb_unmap_window(*mut c_void, u32) -> Cookie;
        fn xcb_reparent_window(*mut c_void, u32, u32, i16, i16) -> Cookie;
        fn xcb_destroy_window(*mut c_void, u32) -> Cookie;
        fn xcb_configure_window(*mut c_void, u32, u16, *const c_void) -> Cookie;
        fn xcb_get_geometry(*mut c_void, u32) -> Cookie;
        fn xcb_get_geometry_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_get_image(*mut c_void, u8, u32, i16, i16, u16, u16, u32) -> Cookie;
        fn xcb_get_image_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_grab_pointer(*mut c_void, u8, u32, u16, u8, u8, u32, u32, u32) -> Cookie;
        fn xcb_ungrab_pointer(*mut c_void, u32) -> Cookie;
        fn xcb_kill_client(*mut c_void, u32) -> Cookie;
        fn xcb_create_gc(*mut c_void, u32, u32, u32, *const c_void) -> Cookie;
        fn xcb_poly_fill_rectangle(*mut c_void, u32, u32, u32, *const u16) -> Cookie;
        fn xcb_clear_area(*mut c_void, u8, u32, i16, i16, u16, u16) -> Cookie;
        fn xcb_change_property(*mut c_void, u8, u32, u32, u32, u8, u32, *const u8) -> Cookie;
        fn xcb_delete_property(*mut c_void, u32, u32) -> Cookie;
        fn xcb_set_selection_owner(*mut c_void, u32, u32, u32) -> Cookie;
        fn xcb_get_selection_owner(*mut c_void, u32) -> Cookie;
        fn xcb_get_selection_owner_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_convert_selection(*mut c_void, u32, u32, u32, u32, u32) -> Cookie;
        fn xcb_send_event(*mut c_void, u8, u32, u32, *const u8) -> Cookie;
        fn xcb_intern_atom(*mut c_void, u8, u16, *const c_char) -> Cookie;
        fn xcb_intern_atom_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_get_property(*mut c_void, u8, u32, u32, u32, u32, u32) -> Cookie;
        fn xcb_get_property_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_query_tree(*mut c_void, u32) -> Cookie;
        fn xcb_query_tree_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_query_pointer(*mut c_void, u32) -> Cookie;
        fn xcb_get_input_focus(*mut c_void) -> Cookie;
        fn xcb_get_input_focus_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
        fn xcb_set_input_focus(*mut c_void, u8, u32, u32) -> Cookie;
        fn xcb_change_window_attributes(*mut c_void, u32, u32, *const c_void) -> Cookie;
        fn xcb_poll_for_event(*mut c_void) -> *mut u8;
        fn xcb_change_keyboard_mapping(*mut c_void, u8, u8, u8, *const u32) -> Cookie;
        fn xcb_query_pointer_reply(*mut c_void, Cookie, *mut *mut c_void) -> *mut u8;
    }
}

functions! {
    /// What it calls to do what a user does.
    unsafe extern Test in c"libxcb-xtest.so.0" {
        fn xcb_test_fake_input(*mut c_void, u8, u8, u32, u32, i16, i16, u8) -> Cookie;
    }
}

unsafe extern "C" {
    fn free(memory: *mut c_void);
}

/// So many bytes from a place on of what XCB has given.
fn bytes<const N: usize>(given: *const u8, at: usize) -> [u8; N] {
    // SAFETY: each use lies within what XCB has given.
    let from = unsafe { given.add(at) };
    // SAFETY: as above.
    unsafe { from.cast::<[u8; N]>().read() }
}

fn four(given: *const u8, at: usize) -> u32 {
    u32::from_ne_bytes(bytes(given, at))
}

fn two(given: *const u8, at: usize) -> usize {
    usize::from(u16::from_ne_bytes(bytes(given, at)))
}

/// A host with a window of its own at the screen's corner.
#[derive(Debug)]
pub struct Host {
    xcb: Xcb,
    connection: *mut c_void,
    /// The server's name.
    pub display: CString,
    /// The screen's own window.
    pub root: u32,
    /// Its window.
    pub window: u32,
    /// One host at a time: they share the server's pointer and the screen's corner.
    _alone: MutexGuard<'static, ()>,
}

static ALONE: Mutex<()> = Mutex::new(());

/// What a window is known by.
pub type Number = u32;

/// A window that there is not.
pub const NOWHERE: Number = 0x7fff_fff0;

/// A window as the plugins' formats have it, its number in the place of a pointer.
pub fn pointer(window: Number) -> *mut c_void {
    without_provenance_mut(usize::try_from(window).unwrap())
}

impl Host {
    /// None where no server is named, which the CI has to have.
    pub fn new(size: [u16; 2]) -> Option<Self> {
        let Some(display) = std::env::var_os("KEPTONE_X11") else {
            eprintln!("no X11 server to test: KEPTONE_X11 names none");
            return None;
        };
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let display = CString::new(display.into_encoded_bytes()).unwrap();
        let xcb = Xcb::load().unwrap();
        // SAFETY: the name is a string that ends.
        let connection = unsafe { (xcb.xcb_connect)(display.as_ptr(), null_mut()) };
        // SAFETY: the connection is there.
        assert_eq!(unsafe { (xcb.xcb_connection_has_error)(connection) }, 0);
        // SAFETY: the connection is there, and is well.
        let setup = unsafe { (xcb.xcb_get_setup)(connection) };
        // The first screen lies after 40 bytes, the server's name and its formats of eight bytes.
        let [formats] = bytes(setup, 29);
        let screen = 40 + two(setup, 24).next_multiple_of(4) + 8 * usize::from(formats);
        let root = four(setup, screen);
        // SAFETY: the connection is there.
        let window = unsafe { (xcb.xcb_generate_id)(connection) };
        // No window manager is to put it elsewhere.
        let (bits, value) = (1 << 9, 1u32);
        let list = (&raw const value).cast();
        let [wide, high] = size;
        // SAFETY: the connection is there, and the list has a word for the one bit.
        unsafe { (xcb.xcb_create_window)(connection, 0, window, root, 0, 0, wide, high, 0, 1, 0, bits, list) };
        // SAFETY: the connection is there.
        unsafe { (xcb.xcb_map_window)(connection, window) };
        let host = Self {
            xcb,
            connection,
            display,
            root,
            window,
            _alone: alone,
        };
        host.flush();
        Some(host)
    }

    pub fn flush(&self) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_flush)(self.connection) };
    }

    /// What opens a window of so many pixels within its own, on the thread that draws.
    pub fn within(&self, size: [u32; 2]) -> impl FnOnce() -> Option<Window> + Send + 'static {
        let (display, parent) = (self.display.clone(), self.window);
        move || Window::within_x11(Some(&display), parent, size)
    }

    /// The windows within another one, none within one that has gone.
    pub fn children(&self, window: u32) -> Vec<u32> {
        self.tree(window).1
    }

    /// The window around one, and those within it.
    fn tree(&self, window: u32) -> (u32, Vec<u32>) {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_query_tree)(self.connection, window) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_query_tree_reply)(self.connection, asked, null_mut()) };
        if reply.is_null() {
            return (0, Vec::new());
        }
        let children = (0..two(reply, 16)).map(|n| four(reply, 32 + 4 * n)).collect();
        let found = (four(reply, 12), children);
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        found
    }

    /// How many pixels a window has across and down.
    pub fn size(&self, window: u32) -> [u16; 2] {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_get_geometry)(self.connection, window) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_get_geometry_reply)(self.connection, asked, null_mut()) };
        assert!(!reply.is_null());
        let size = [16, 18].map(|at| u16::from_ne_bytes(bytes(reply, at)));
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        size
    }

    /// The pixels of a window as the server has them.
    pub fn pixels(&self, window: u32, [wide, high]: [u16; 2]) -> Vec<u32> {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_get_image)(self.connection, 2, window, 0, 0, wide, high, !0) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_get_image_reply)(self.connection, asked, null_mut()) };
        assert!(!reply.is_null(), "the server has no picture of the window");
        let count = usize::from(wide) * usize::from(high);
        let pixels = (0..count).map(|n| four(reply, 32 + 4 * n) | 0xff00_0000).collect();
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        pixels
    }

    /// The server's number of a name.
    pub fn atom(&self, name: &CStr) -> u32 {
        let length = u16::try_from(name.count_bytes()).unwrap();
        // SAFETY: the connection is there, and the name has so many bytes.
        let asked = unsafe { (self.xcb.xcb_intern_atom)(self.connection, 0, length, name.as_ptr()) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_intern_atom_reply)(self.connection, asked, null_mut()) };
        assert!(!reply.is_null());
        let atom = four(reply, 8);
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        atom
    }

    /// The bytes of a window's property, by their name, none of one that has gone.
    pub fn property(&self, window: u32, name: &CStr) -> Vec<u8> {
        self.read(window, name, false).map_or_else(Vec::new, |(_, bytes)| bytes)
    }

    /// The type of a window's property and its bytes, which goes with that; none where there is no such one.
    pub fn take(&self, window: u32, name: &CStr) -> Option<(u32, Vec<u8>)> {
        self.read(window, name, true).filter(|(kind, _)| *kind != 0)
    }

    fn read(&self, window: u32, name: &CStr, takes: bool) -> Option<(u32, Vec<u8>)> {
        let name = self.atom(name);
        // SAFETY: the connection is there.
        let asked =
            unsafe { (self.xcb.xcb_get_property)(self.connection, u8::from(takes), window, name, 0, 0, 1 << 24) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_get_property_reply)(self.connection, asked, null_mut()) };
        if reply.is_null() {
            return None;
        }
        // So many items of so many bits.
        let [bits] = bytes(reply, 1);
        let count = usize::try_from(four(reply, 16)).unwrap() * usize::from(bits) / 8;
        let value = (0..count).map(|n| bytes::<1>(reply, 32 + n)[0]).collect();
        let kind = four(reply, 8);
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        Some((kind, value))
    }

    /// Gives a window a property of a type, by their numbers: words of four bytes, but for texts.
    pub fn put(&self, window: u32, name: u32, kind: u32, value: &[u8]) {
        let is_of_bytes = kind == 31 || kind == self.atom(c"UTF8_STRING");
        let (bits, count) = if is_of_bytes {
            (8, value.len())
        } else {
            (32, value.len() / 4)
        };
        let count = u32::try_from(count).unwrap();
        // SAFETY: the connection is there, and the value has so many items.
        unsafe { (self.xcb.xcb_change_property)(self.connection, 0, window, name, kind, bits, count, value.as_ptr()) };
        self.flush();
    }

    /// Has the server tell it of the properties of a window.
    pub fn listen(&self, window: u32) {
        let (bit, events) = (1 << 11, 1u32 << 22);
        let list = (&raw const events).cast();
        // SAFETY: the connection is there, and there is a word for the one bit.
        unsafe { (self.xcb.xcb_change_window_attributes)(self.connection, window, bit, list) };
        self.flush();
    }

    /// The window that has a selection, or 0.
    pub fn owner(&self, selection: &CStr) -> u32 {
        let selection = self.atom(selection);
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_get_selection_owner)(self.connection, selection) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_get_selection_owner_reply)(self.connection, asked, null_mut()) };
        assert!(!reply.is_null());
        let owner = four(reply, 8);
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        owner
    }

    /// Asks whoever has a selection to put it, as something, into a property of its own window, or into one without a name.
    pub fn convert(&self, selection: &CStr, target: &CStr, property: Option<&CStr>) {
        let [selection, target] = [selection, target].map(|name| self.atom(name));
        let property = property.map_or(0, |name| self.atom(name));
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_convert_selection)(self.connection, self.window, selection, target, property, 0) };
        self.flush();
    }

    /// Sends a window an event of these words, of which the first is its number.
    pub fn tell(&self, window: u32, words: [u32; 6]) {
        let mut event = [0u8; 32];
        event[..24].copy_from_slice(&words.map(u32::to_ne_bytes).concat());
        event[..4].copy_from_slice(&[u8::try_from(words[0]).unwrap(), 0, 0, 0]);
        // SAFETY: the connection is there, and an event has 32 bytes.
        unsafe { (self.xcb.xcb_send_event)(self.connection, 0, window, 0, event.as_ptr()) };
        self.flush();
    }

    /// Gives a window a property of bytes, or takes it away where there are none.
    pub fn set(&self, window: u32, name: &CStr, value: &[u8]) {
        const STRING: u32 = 31;
        let (name, count) = (self.atom(name), u32::try_from(value.len()).unwrap());
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_delete_property)(self.connection, window, name) };
        if count > 0 {
            // SAFETY: the connection is there, and the value has so many bytes.
            unsafe {
                (self.xcb.xcb_change_property)(self.connection, 0, window, name, STRING, 8, count, value.as_ptr())
            };
        }
        self.flush();
    }

    /// Has its window own a selection, or nobody.
    pub fn select(&self, selection: &CStr, owns: bool) {
        let owner = if owns { self.window } else { 0 };
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_set_selection_owner)(self.connection, owner, self.atom(selection), 0) };
        self.flush();
    }

    /// Takes the pointer to itself for a moment, as a window manager does before it gives a click on.
    pub fn grab(&self) {
        // SAFETY: the connection is there. Every event goes on as it comes, and to its window.
        unsafe { (self.xcb.xcb_grab_pointer)(self.connection, 0, self.window, 0, 1, 1, 0, 0, 0) };
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_ungrab_pointer)(self.connection, 0) };
        self.flush();
    }

    /// Draws over a window at its corner, and has the server say that what was there is lost.
    pub fn spoil(&self, window: u32, [wide, high]: [u16; 2]) {
        // The pen's colour.
        let (bit, colour) = (1 << 2, 0x00ab_cdefu32);
        // SAFETY: the connection is there.
        let pen = unsafe { (self.xcb.xcb_generate_id)(self.connection) };
        // SAFETY: the connection is there, and there is a word for the one bit.
        unsafe { (self.xcb.xcb_create_gc)(self.connection, pen, window, bit, (&raw const colour).cast()) };
        let part = [0, 0, wide, high];
        // SAFETY: the connection is there, and so is the one part, four numbers.
        unsafe { (self.xcb.xcb_poly_fill_rectangle)(self.connection, window, pen, 1, part.as_ptr()) };
        // SAFETY: the connection is there. The window has no ground, so that no pixel is cleared.
        unsafe { (self.xcb.xcb_clear_area)(self.connection, 1, window, 0, 0, wide, high) };
        self.flush();
    }

    /// Gives the server so much to do for the host's own window that it looks at nobody else for a while.
    pub fn keep_busy(&self) {
        for _ in 0..20_000 {
            // SAFETY: the connection is there.
            unsafe { (self.xcb.xcb_clear_area)(self.connection, 0, self.window, 0, 0, 1, 1) };
        }
        self.flush();
    }

    /// Asks a window to close, as a window manager does.
    pub fn ask_to_close(&self, window: u32) {
        // A message's number, and that its words have 32 bits.
        const MESSAGE: u32 = 0x2021;
        let words = [
            MESSAGE,
            window,
            self.atom(c"WM_PROTOCOLS"),
            self.atom(c"WM_DELETE_WINDOW"),
            0,
            0,
            0,
            0,
        ];
        // SAFETY: the connection is there, and an event has 32 bytes.
        unsafe { (self.xcb.xcb_send_event)(self.connection, 0, window, 0, words.as_ptr().cast()) };
        self.flush();
    }

    /// Has the server let go whoever has a window, with everything of theirs.
    pub fn end_owner(&self, window: u32) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_kill_client)(self.connection, window) };
        self.flush();
    }

    /// Gives a window another size without a word to whoever has it but the server's.
    pub fn resize(&self, window: u32, size: [u16; 2]) {
        // Its width and its height.
        let (bits, sides) = (1 << 2 | 1 << 3, size.map(u32::from));
        // SAFETY: the connection is there, and there is a word for each of the bits.
        unsafe { (self.xcb.xcb_configure_window)(self.connection, window, bits, sides.as_ptr().cast()) };
        self.flush();
    }

    /// Takes a window elsewhere in the one around it.
    pub fn take_to(&self, window: u32, place: [i16; 2]) {
        // From the left and from above.
        let (bits, place) = (1 | 1 << 1, place.map(i32::from));
        // SAFETY: the connection is there, and there is a word for each of the bits.
        unsafe { (self.xcb.xcb_configure_window)(self.connection, window, bits, place.as_ptr().cast()) };
        self.flush();
    }

    /// Lets its window go.
    pub fn close(&self) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_destroy_window)(self.connection, self.window) };
        self.flush();
    }

    /// Asks for a window's pixels until each is right by its column and its row, for some seconds at the most.
    pub fn wait_for(&self, window: u32, size: [u16; 2], right: impl Fn(usize, usize, u32) -> bool) {
        let begin = Instant::now();
        loop {
            let pixels = self.pixels(window, size);
            let wide = usize::from(size[0]);
            let wrong = pixels
                .iter()
                .enumerate()
                .find(|(n, pixel)| !right(n % wide, n / wide, **pixel));
            let Some((n, pixel)) = wrong else { return };
            let place = [n % wide, n / wide];
            assert!(begin.elapsed() < Duration::from_secs(5), "{place:?} is {pixel:x}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Has a user click at a place in a window that lies at the corner of this one, with the first button: whether there
    /// is a library to do what a user does.
    pub fn click(&self, window: Number, at: [i16; 2]) -> bool {
        self.click_by(1, window, at)
    }

    /// The same with the second button, the one on the right, which is the third of X11's.
    pub fn click_right(&self, window: Number, at: [i16; 2]) -> bool {
        self.click_by(3, window, at)
    }

    fn click_by(&self, button: u8, _: Number, at: [i16; 2]) -> bool {
        // A motion, a press and a release by the numbers of X11's events.
        const MOTION: u8 = 6;
        const PRESS: u8 = 4;
        const RELEASE: u8 = 5;
        // Among what is held the first button is the ninth.
        let held_down = 1u16 << (7 + button);
        let Some(test) = Test::load() else {
            eprintln!("no library to do what a user does");
            return false;
        };
        let begin = Instant::now();
        loop {
            assert!(begin.elapsed() < Duration::from_secs(5), "{}", self.pointed());
            // Xwayland lets go of the pointer and takes it to where its compositor's is, as that comes to one of its
            // windows, which may be at any time after a new one is there.
            self.input(&test, MOTION, 0, at);
            if self.pointer(self.window).0 != at {
                continue;
            }
            self.input(&test, PRESS, button, at);
            let (there, held, _) = self.pointer(self.window);
            self.input(&test, RELEASE, button, at);
            // Pressed elsewhere it is still held there. Where it is not, it has been let go here before it went.
            if there == at || held & held_down == 0 {
                return true;
            }
        }
    }

    /// Where the pointer is in a window, which buttons and keys are held, and which of the window's own it is over.
    pub fn pointer(&self, window: u32) -> ([i16; 2], u16, u32) {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_query_pointer)(self.connection, window) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_query_pointer_reply)(self.connection, asked, null_mut()) };
        assert!(!reply.is_null(), "the window has gone");
        let at = [20, 22].map(|at| i16::from_ne_bytes(bytes(reply, at)));
        let found = (at, u16::from_ne_bytes(bytes(reply, 24)), four(reply, 12));
        // SAFETY: the reply is this one's to free.
        unsafe { free(reply.cast()) };
        found
    }

    /// Where the pointer is, for a test that has failed: in each window that it is over, from the screen's own on, with
    /// what it holds, and all that lie on the screen's own.
    pub fn pointed(&self) -> String {
        let (mut said, mut window) = (Vec::new(), self.root);
        while window != 0 {
            let (at, held, over) = self.pointer(window);
            said.push(format!("{at:?} of {window:x} with {held:x}"));
            window = over;
        }
        format!("the pointer at {said:?}, among {:x?}", self.children(self.root))
    }

    /// The window that has the keyboard's focus.
    pub fn focus(&self) -> u32 {
        self.focused().unwrap()
    }

    /// The same, or nothing where there is no server any more: what has been asked for before is done by then.
    fn focused(&self) -> Option<u32> {
        // SAFETY: the connection is there.
        let asked = unsafe { (self.xcb.xcb_get_input_focus)(self.connection) };
        // SAFETY: the request is the connection's.
        let reply = unsafe { (self.xcb.xcb_get_input_focus_reply)(self.connection, asked, null_mut()) };
        let window = (!reply.is_null()).then(|| four(reply, 8));
        // SAFETY: the reply is this one's to free, if there is one.
        unsafe { free(reply.cast()) };
        window
    }

    /// Takes the focus for its own window, and hears the keys that come there from then on.
    pub fn take_focus(&self) {
        let (bit, keys) = (1 << 11, 3u32);
        // SAFETY: the connection is there, and there is a word for the one bit.
        unsafe { (self.xcb.xcb_change_window_attributes)(self.connection, self.window, bit, (&raw const keys).cast()) };
        self.give_focus(self.window);
    }

    /// Takes a window of the desktop's own away from the window manager, which gives the focus to whom it likes.
    pub fn free(&self, window: u32) {
        let (bit, word) = (1 << 9, 1u32);
        // The manager takes a while for each of its steps, and there may be another one that leaves the window alone.
        let until = |is_so: &dyn Fn() -> bool| {
            let begin = Instant::now();
            while !is_so() && begin.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        // It puts a new window into one of its own.
        until(&|| self.tree(window).0 != self.root);
        let (around, _) = self.tree(window);
        // SAFETY: the connection is there, and so is the word for the one bit, by which no manager has the window from now on.
        unsafe { (self.xcb.xcb_change_window_attributes)(self.connection, window, bit, (&raw const word).cast()) };
        // SAFETY: as above.
        unsafe { (self.xcb.xcb_reparent_window)(self.connection, window, self.window, 0, 0) };
        // It forgets one that goes into another program's, and with that lets its own around it go.
        until(&|| !self.children(self.root).contains(&around));
        // SAFETY: as above.
        unsafe { (self.xcb.xcb_reparent_window)(self.connection, window, self.root, 0, 0) };
        // SAFETY: as above.
        unsafe { (self.xcb.xcb_map_window)(self.connection, window) };
        self.flush();
    }

    /// Gives it to another one.
    pub fn give_focus(&self, window: u32) {
        // SAFETY: the connection is there.
        unsafe { (self.xcb.xcb_set_input_focus)(self.connection, 0, window, 0) };
        self.flush();
        assert_eq!(self.focus(), window);
    }

    /// The events of its own window that have come and are of one kind.
    pub fn heard(&self, kind: u8) -> Vec<[u8; 32]> {
        self.heard_of(&[kind])
    }

    /// The same of several kinds.
    pub fn heard_of(&self, kinds: &[u8]) -> Vec<[u8; 32]> {
        // Whatever the server has had to say has come once it has answered this.
        self.focus();
        let mut heard = Vec::new();
        loop {
            // SAFETY: the connection is there.
            let event = unsafe { (self.xcb.xcb_poll_for_event)(self.connection) };
            if event.is_null() {
                return heard;
            }
            let own: [u8; 32] = bytes(event, 0);
            // SAFETY: the event is this one's to free.
            unsafe { free(event.cast()) };
            heard.extend(kinds.contains(&(own[0] & 0x7f)).then_some(own));
        }
    }

    /// Hands a key on to a window, as a host does that has the focus itself.
    pub fn hand_on(&self, window: u32, key: u8, held: u16) {
        let mut event = [0u8; 32];
        (event[0], event[1]) = (2, key);
        event[8..12].copy_from_slice(&self.root.to_ne_bytes());
        event[12..16].copy_from_slice(&window.to_ne_bytes());
        event[28..30].copy_from_slice(&held.to_ne_bytes());
        // SAFETY: the connection is there, and an event has 32 bytes.
        unsafe { (self.xcb.xcb_send_event)(self.connection, 0, window, 0, event.as_ptr()) };
        self.flush();
    }

    /// Presses keys one after another by their numbers, each of which is let go before the next: none that changes others,
    /// as Xwayland has those of its compositor alone.
    pub fn strike(&self, test: Test, keys: &[u8]) {
        for key in keys {
            self.input(&test, 2, *key, [0, 0]);
            self.input(&test, 3, *key, [0, 0]);
        }
    }

    /// Has a key write other signs from now on, alone and with Shift, and the same in a second group.
    pub fn remap(&self, key: u8, signs: [char; 4]) {
        let symbols = signs.map(u32::from);
        // SAFETY: the connection is there, and so are four symbols for the one key.
        unsafe { (self.xcb.xcb_change_keyboard_mapping)(self.connection, 1, key, 4, symbols.as_ptr()) };
        self.flush();
        // The server has done so once it has answered this.
        self.focus();
    }

    /// Has a user write digits, a line's end for Enter and an escape for Escape: whether there is a library to do so.
    pub fn write(&self, signs: &str) -> bool {
        let Some(test) = Test::load() else {
            eprintln!("no library to do what a user does");
            return false;
        };
        // A keyboard's keys have the same numbers everywhere: Escape, then the digits from 1 to 9 and 0.
        let key = |sign: char| match sign {
            '\t' => 23,
            '\n' => 36,
            '\u{1b}' => 9,
            '0' => 19,
            _ => 9 + u8::try_from(sign.to_digit(10).unwrap()).unwrap(),
        };
        self.strike(test, &signs.chars().map(key).collect::<Vec<u8>>());
        true
    }

    /// Does what a user does: a pointer's motion to a place of the screen, a button or a key.
    pub fn input(&self, test: &Test, kind: u8, detail: u8, [x, y]: [i16; 2]) {
        // SAFETY: the connection is there.
        unsafe { (test.xcb_test_fake_input)(self.connection, kind, detail, 0, self.root, x, y, 0) };
        self.flush();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // A server does nothing more of what somebody has asked for who is gone by then, and a key would be held for ever.
        self.focused();
        // SAFETY: nobody uses the connection after this.
        unsafe { (self.xcb.xcb_disconnect)(self.connection) };
    }
}

/// Hands out what has come to a thread's windows, as Windows has it: nothing here.
pub const fn pump() {}

/// Hears a window until something has come, for some seconds at the most.
#[track_caller]
pub fn hear(window: &mut Window, until: impl Fn(&[Event]) -> bool) -> Vec<Event> {
    let (begin, mut heard) = (Instant::now(), Vec::new());
    loop {
        window.events(&mut heard);
        if until(&heard) {
            return heard;
        }
        assert!(begin.elapsed() < Duration::from_secs(5), "nothing but {heard:?}");
        wait(
            &mut [window],
            None,
            None,
            Some(Instant::now() + Duration::from_millis(50)),
        );
    }
}

/// The number of a window of X11's.
pub fn number(window: &Window) -> u32 {
    match window.place(&Lines::default()).unwrap().raw() {
        Raw::X11(_, number) => number,
        Raw::Wayland(..) => panic!("a window of Wayland's"),
    }
}

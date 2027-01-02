// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host on Windows as the tests have one: a window in which others lie, the messages of its
//! thread, and what a user does. Its functions have the names of those of the one on X11
//! (tests/host), so that tests of what is above the windows take either. Each of them hands
//! out first what has come to the thread's windows, as a host does all the time.
#![allow(dead_code, reason = "each test takes a part of it")]
#![allow(
    clippy::unnecessary_wraps,
    clippy::unused_self,
    reason = "its functions are called as those of the host on X11"
)]

use keptone_platform::{Event, Other, Window, wait};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut, without_provenance_mut};
use std::time::{Duration, Instant};

/// `RECT`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges(pub [i32; 4]);

/// `POINT`.
#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

/// `BITMAPINFOHEADER`.
#[repr(C)]
#[derive(Debug, Default)]
struct Picture {
    size: u32,
    wide: i32,
    high: i32,
    planes: u16,
    bits: u16,
    rest: [u32; 6],
}

// SAFETY: the declarations of winuser.h.
#[link(name = "user32")]
unsafe extern "system" {
    fn CreateWindowExW(
        more: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        wide: i32,
        high: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        module: *mut c_void,
        about: *mut c_void,
    ) -> *mut c_void;
    fn DestroyWindow(window: *mut c_void) -> i32;
    fn FindWindowW(class: *const u16, name: *const u16) -> *mut c_void;
    fn GetWindow(window: *mut c_void, which: u32) -> *mut c_void;
    fn IsWindowVisible(window: *mut c_void) -> i32;
    fn WindowFromPoint(at: Point) -> *mut c_void;
    fn GetWindowTextW(window: *mut c_void, text: *mut u16, most: i32) -> i32;
    fn GetClientRect(window: *mut c_void, edges: *mut Edges) -> i32;
    fn SetWindowPos(window: *mut c_void, after: *mut c_void, x: i32, y: i32, wide: i32, high: i32, how: u32) -> i32;
    fn GetWindowRect(window: *mut c_void, edges: *mut Edges) -> i32;
    fn GetClassInfoExW(module: *mut c_void, name: *const u16, class: *mut [usize; 10]) -> i32;
    fn GetCapture() -> *mut c_void;
    fn SetCapture(window: *mut c_void) -> *mut c_void;
    fn SetKeyboardState(keys: *const [u8; 256]) -> i32;
    fn ClientToScreen(window: *mut c_void, place: *mut [i32; 2]) -> i32;
    fn InvalidateRect(window: *mut c_void, edges: *const Edges, erase: i32) -> i32;
    fn SendMessageW(window: *mut c_void, what: u32, w: usize, l: isize) -> isize;
    fn PeekMessageW(message: *mut [usize; 6], window: *mut c_void, from: u32, to: u32, how: u32) -> i32;
    fn DispatchMessageW(message: *const [usize; 6]) -> isize;
    fn TranslateMessage(message: *const [usize; 6]) -> i32;
    fn PostMessageW(window: *mut c_void, what: u32, w: usize, l: isize) -> i32;
    fn GetFocus() -> *mut c_void;
    fn SetFocus(window: *mut c_void) -> *mut c_void;
    fn MapVirtualKeyW(key: u32, how: u32) -> u32;
    fn GetDC(window: *mut c_void) -> *mut c_void;
    fn GetSystemMetrics(which: i32) -> i32;
    fn SetThreadDpiAwarenessContext(context: isize) -> isize;
    fn ReleaseDC(window: *mut c_void, ground: *mut c_void) -> i32;
    fn OpenClipboard(window: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
}

// SAFETY: the declaration of imm.h.
#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetContext(window: *mut c_void) -> *mut c_void;
    fn ImmReleaseContext(window: *mut c_void, context: *mut c_void) -> i32;
    fn ImmSetCompositionStringW(
        context: *mut c_void,
        what: u32,
        text: *const u16,
        bytes: u32,
        sound: *const u16,
        sound_bytes: u32,
    ) -> i32;
    fn ImmNotifyIME(context: *mut c_void, action: u32, which: u32, value: u32) -> i32;
    fn ImmGetCandidateWindow(context: *mut c_void, number: u32, place: *mut [u32; 8]) -> i32;
}

// SAFETY: the declaration of dwmapi.h.
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmFlush() -> i32;
}

// SAFETY: the declarations of synchapi.h.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateSemaphoreW(security: *const c_void, count: i32, most: i32, name: *const u16) -> *mut c_void;
    fn ReleaseSemaphore(semaphore: *mut c_void, count: i32, before: *mut i32) -> i32;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    fn GlobalAlloc(how: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(memory: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(memory: *mut c_void) -> i32;
    fn GlobalSize(memory: *mut c_void) -> usize;
}

// SAFETY: the declarations of wingdi.h.
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(ground: *mut c_void) -> *mut c_void;
    fn DeleteDC(ground: *mut c_void) -> i32;
    fn CreateDIBSection(
        ground: *mut c_void,
        about: *const Picture,
        colours: u32,
        pixels: *mut *mut u32,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(ground: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn BitBlt(
        to: *mut c_void,
        x: i32,
        y: i32,
        wide: i32,
        high: i32,
        from: *mut c_void,
        across: i32,
        down: i32,
        how: u32,
    ) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A window by its number.
fn raw(window: Number) -> *mut c_void {
    without_provenance_mut(window)
}

/// What a window is known by.
pub type Number = usize;

/// A window that there is not.
pub const NOWHERE: Number = 0x7ff0;

/// A window as the plugins' formats have it.
#[must_use]
pub fn pointer(window: Number) -> *mut c_void {
    raw(window)
}

/// Two windows of a host's, on the thread that has made them.
#[derive(Debug)]
pub struct Host {
    pub window: Number,
    /// Another one, in the place of X11's screen.
    pub root: Number,
    /// How far its window has gone to the left and up, for the part of it on the right or below to lie on the screen.
    gone: Cell<[u16; 2]>,
}

/// Where on the screen a window opens.
const HOME: [i32; 2] = [40, 30];

/// Opens a window of so many pixels, without a frame, above every other one.
fn plain(size: [u16; 2]) -> Number {
    // `WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN`, of a class that the system has: it draws nothing over what lies in it;
    // and `WS_EX_TOPMOST | WS_EX_NOACTIVATE`.
    const ABOVE: u32 = 0x0800_0008;
    let (class, style) = (wide("Static"), 0x9200_0000);
    let (none, name) = (null_mut(), wide("a host"));
    let [across, down] = size.map(i32::from);
    // SAFETY: the names are there.
    let window = unsafe {
        CreateWindowExW(
            ABOVE,
            class.as_ptr(),
            name.as_ptr(),
            style,
            HOME[0],
            HOME[1],
            across,
            down,
            none,
            none,
            none,
            none,
        )
    };
    assert!(!window.is_null());
    window.addr()
}

impl Host {
    /// Always one here.
    #[must_use]
    pub fn new(size: [u16; 2]) -> Option<Self> {
        Some(Self {
            root: plain(size),
            window: plain(size),
            gone: Cell::default(),
        })
    }

    /// Its window, as an editor has it.
    #[must_use]
    pub fn other(&self) -> Other {
        // SAFETY: Windows' handles are numbers.
        unsafe { Other::new(raw(self.window)) }.unwrap()
    }

    /// What gives the thread that draws a window of so many pixels within its own, which is opened here.
    pub fn within(&self, size: [u32; 2]) -> impl FnOnce() -> Option<Window> + Send + 'static {
        let window = Window::within(self.other(), size);
        move || window
    }

    /// The windows that lie in another one.
    #[must_use]
    pub fn children(&self, window: Number) -> Vec<Number> {
        const FIRST_CHILD: u32 = 5;
        const NEXT: u32 = 2;
        pump();
        // SAFETY: the window is there.
        let first = unsafe { GetWindow(raw(window), FIRST_CHILD) };
        let next = |window: &*mut c_void| {
            // SAFETY: the window is there.
            Some(unsafe { GetWindow(*window, NEXT) }).filter(|window| !window.is_null())
        };
        let first = Some(first).filter(|window| !window.is_null());
        std::iter::successors(first, next).map(<*mut c_void>::addr).collect()
    }

    /// How many pixels a window has across and down, without its frame.
    #[must_use]
    pub fn size(&self, window: Number) -> [u16; 2] {
        pump();
        let mut edges = Edges::default();
        // SAFETY: the place for the edges is there.
        unsafe { GetClientRect(raw(window), &raw mut edges) };
        [edges.0[2], edges.0[3]].map(|side| u16::try_from(side).unwrap())
    }

    /// The pixels of a window as the system has them, its rows one after another, each as 0xffRRGGBB: what has been
    /// given to the window itself, or what the screen shows where a graphics processor draws in the one within it.
    #[must_use]
    pub fn pixels(&self, window: Number, size: [u16; 2]) -> Vec<u32> {
        pump();
        if self.children(window).into_iter().any(is_seen) {
            // Wine copies the frames of a window that lies within another one, at times before they are there, so that
            // the last one is to be drawn again.
            if is_wine() {
                // SAFETY: the function takes any window, and all of it.
                unsafe { InvalidateRect(raw(window), null(), 0) };
            }
            if let Some(seen) = self.seen(window, size) {
                return seen;
            }
        }
        copied(raw(window), [0; 2], size).unwrap()
    }

    /// The pixels of a window's place on the screen, whoever draws them, where the system gives them: part by part where
    /// the screen has no room for all of it.
    #[must_use]
    pub fn seen(&self, window: Number, size: [u16; 2]) -> Option<Vec<u32>> {
        pump();
        let at = on_screen(window, [0; 2]);
        let room = [0, 1].map(|side| {
            // SAFETY: the function takes any number, and these are the screen's width and height.
            let screen = unsafe { GetSystemMetrics(side) };
            u16::try_from(screen - at[usize::from(side != 0)]).unwrap()
        });
        let wide = usize::from(size[0]);
        let mut pixels = vec![0; wide * usize::from(size[1])];
        for top in (0..size[1]).step_by(usize::from(room[1])) {
            for left in (0..size[0]).step_by(usize::from(room[0])) {
                self.go(window, [left, top]);
                let part = [room[0].min(size[0] - left), room[1].min(size[1] - top)];
                let seen = copied(null_mut(), at, part)?;
                for (row, seen) in (usize::from(top)..).zip(seen.chunks_exact(usize::from(part[0]))) {
                    pixels[row * wide + usize::from(left)..][..seen.len()].copy_from_slice(seen);
                }
            }
        }
        self.go(window, [0; 2]);
        Some(pixels)
    }

    /// Has its window go so far to the left and up from where it has opened, and waits until the screen shows it there,
    /// with the one within it that is looked at.
    fn go(&self, window: Number, gone: [u16; 2]) {
        // As large as it is, as it lies among others, and without a word to whoever is at the keyboard.
        const KEEP: u32 = 1 | 4 | 0x10;
        if self.gone.replace(gone) == gone {
            return;
        }
        let [x, y] = [0, 1].map(|side| HOME[side] - i32::from(gone[side]));
        // SAFETY: the window is there.
        unsafe { SetWindowPos(raw(self.window), null_mut(), x, y, 0, 0, KEEP) };
        if is_wine() {
            // X11 keeps nothing of what lies beyond the screen: it is drawn again.
            // SAFETY: the function takes any window, and all of it.
            unsafe { InvalidateRect(raw(window), null(), 0) };
            let begin = Instant::now();
            while begin.elapsed() < Duration::from_millis(60) {
                pump();
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        pump();
        // The picture of the desktop that is on its way may still have it where it was, and the next one has not.
        for _ in 0..2 {
            // SAFETY: the function takes nothing.
            unsafe { DwmFlush() };
        }
    }

    /// Whether what the screen shows can be read here, which not every system in Windows' place has.
    #[must_use]
    pub fn sees(&self) -> bool {
        const SIZE: [u16; 2] = [20, 20];
        let mut window = Window::within(self.other(), [20, 20]).unwrap();
        let _owner = window.owner();
        let own = self.children(self.window)[0];
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(1) {
            window.show(&[0xff12_9af7; 400], [20, 20], &[[0, 0, 20, 20]]);
            if self.seen(own, SIZE).is_some_and(|seen| seen == [0xff12_9af7; 400]) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Asks for a window's pixels until each is right by its column and its row, for some seconds at the most.
    pub fn wait_for(&self, window: Number, size: [u16; 2], right: impl Fn(usize, usize, u32) -> bool) {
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

    /// Has a user click at a place in a window, with the first button: always possible here.
    pub fn click(&self, window: Number, at: [i16; 2]) -> bool {
        // WM_MOUSEMOVE, WM_LBUTTONDOWN and WM_LBUTTONUP, with what is held as each of them comes.
        for (what, held) in [(0x200, 0), (0x201, 1), (0x202, 0)] {
            send(window, what, held, both(at));
        }
        true
    }

    /// The same with the second button, the one on the right.
    pub fn click_right(&self, window: Number, at: [i16; 2]) -> bool {
        // WM_RBUTTONDOWN and WM_RBUTTONUP.
        for (what, held) in [(0x200, 0), (0x204, 2), (0x205, 0)] {
            send(window, what, held, both(at));
        }
        true
    }

    /// What the system says of the pointer, for a test that has failed.
    pub fn pointed(&self) -> String {
        format!("{:x} has it to itself, before {:x}", capture(None), self.window)
    }

    /// The window of this thread's that has the keyboard, 0 where none has.
    #[must_use]
    pub fn focus(&self) -> Number {
        // SAFETY: the function takes nothing.
        unsafe { GetFocus() }.addr()
    }

    /// Takes it for its own window.
    pub fn take_focus(&self) {
        self.give_focus(self.window);
    }

    /// Gives it to another one of this thread's.
    pub fn give_focus(&self, window: Number) {
        // SAFETY: the window is this thread's.
        unsafe { SetFocus(raw(window)) };
        assert_eq!(self.focus(), window);
    }

    /// Has a user press keys one after another by the system's numbers for them, and let each go before the next, in
    /// whichever window has the keyboard then.
    pub fn strike(&self, keys: &[usize]) {
        for key in keys {
            // SAFETY: the function takes any number.
            let code = unsafe { MapVirtualKeyW(u32::try_from(*key).unwrap(), 0) };
            let place = isize::try_from(code << 16 | 1).unwrap();
            for (what, l) in [(0x100, place), (0x101, place | 0xc000_0000)] {
                // SAFETY: the window is this thread's.
                assert_ne!(unsafe { PostMessageW(raw(self.focus()), what, *key, l) }, 0);
                pump();
            }
        }
    }

    /// Has a user write digits, a line's end for Enter and an escape for Escape: whether there is a way to do so.
    pub fn write(&self, text: &str) -> bool {
        // Each has its own number as the key's.
        let keys: Vec<usize> = text
            .bytes()
            .map(|sign| usize::from(if sign == b'\n' { b'\r' } else { sign }))
            .collect();
        self.strike(&keys);
        true
    }

    /// What has come of keys to its own window since this was asked last: 0 as one is pressed and 1 as it is let go, and
    /// its number.
    #[must_use]
    pub fn struck(&self) -> Vec<[usize; 2]> {
        struck(self.window)
    }

    /// Draws over a window at its corner, and has the system say that what was there is lost.
    pub fn spoil(&self, window: Number, [across, down]: [u16; 2]) {
        const COPY: u32 = 0x00cc_0020;
        let [across, down] = [across, down].map(i32::from);
        // SAFETY: the window is there.
        let to = unsafe { GetDC(raw(window)) };
        // SAFETY: the ground is the window's, which gives its upper left corner to the rest.
        unsafe { BitBlt(to, 1, 1, across - 1, down - 1, to, 0, 0, COPY) };
        // SAFETY: the ground is the window's.
        unsafe { ReleaseDC(raw(window), to) };
        let edges = Edges([0, 0, across, down]);
        // SAFETY: the window and the edges are there.
        unsafe { InvalidateRect(raw(window), &raw const edges, 1) };
    }

    /// Gives a window another size without a word to whoever has it but the system's.
    pub fn resize(&self, window: Number, size: [u16; 2]) {
        // Where it is, and as it lies among others.
        const KEEP: u32 = 2 | 4 | 0x10;
        let [across, down] = size.map(i32::from);
        // SAFETY: the window is there.
        unsafe { SetWindowPos(raw(window), null_mut(), 0, 0, across, down, KEEP) };
    }

    /// Lets its window go.
    pub fn close(&self) {
        // SAFETY: the window is this thread's.
        unsafe { DestroyWindow(raw(self.window)) };
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The system passes over one that has gone.
        self.close();
        // SAFETY: the window is this thread's.
        unsafe { DestroyWindow(raw(self.root)) };
    }
}

/// So many pixels from a place on across and down, of a window or, where it is null, of the screen, where the system
/// gives them.
fn copied(window: *mut c_void, [left, top]: [i32; 2], [across, down]: [u16; 2]) -> Option<Vec<u32>> {
    const COPY: u32 = 0x00cc_0020;
    let count = usize::from(across) * usize::from(down);
    let [across, down] = [across, down].map(i32::from);
    // SAFETY: the window is there, or it is the screen.
    let from = unsafe { GetDC(window) };
    // SAFETY: the ground is the window's.
    let to = unsafe { CreateCompatibleDC(from) };
    let about = Picture {
        size: 40,
        wide: across,
        high: -down,
        planes: 1,
        bits: 32,
        ..Picture::default()
    };
    let mut pixels = null_mut();
    // SAFETY: the picture's description and the place for where it lies are there.
    let picture = unsafe { CreateDIBSection(to, &raw const about, 0, &raw mut pixels, null_mut(), 0) };
    assert!(!picture.is_null() && !pixels.is_null());
    // SAFETY: both are this thread's.
    let before = unsafe { SelectObject(to, picture) };
    // SAFETY: both grounds are this thread's.
    let is_given = unsafe { BitBlt(to, 0, 0, across, down, from, left, top, COPY) } != 0;
    // SAFETY: the picture has so many pixels, and nothing draws on it any more.
    let shown = unsafe { std::slice::from_raw_parts(pixels, count) }.to_vec();
    // SAFETY: the ground is this thread's, and has had the other picture before.
    unsafe { SelectObject(to, before) };
    // SAFETY: nobody has the picture any more.
    unsafe { DeleteObject(picture) };
    // SAFETY: nobody has the ground any more.
    unsafe { DeleteDC(to) };
    // SAFETY: the ground is the window's.
    unsafe { ReleaseDC(window, from) };
    is_given.then(|| shown.into_iter().map(|pixel| pixel | 0xff00_0000).collect())
}

/// Whether a window is seen, as far as the system goes by it.
#[must_use]
pub fn is_seen(window: Number) -> bool {
    // SAFETY: the function takes any number.
    unsafe { IsWindowVisible(raw(window)) != 0 }
}

/// The window that takes the pointer at a place on the screen.
#[must_use]
pub fn window_at([x, y]: [i32; 2]) -> Number {
    // SAFETY: the function takes any place.
    unsafe { WindowFromPoint(Point { x, y }) }.addr()
}

/// Which keys have been pressed and let go in which windows of this thread's, by the messages' numbers and their own.
type Keys = RefCell<Vec<(Number, [usize; 2])>>;

std::thread_local! {
    static KEYS: Keys = const { RefCell::new(Vec::new()) };
}

/// What has come of keys to a window of this thread's since anybody asked for one's last.
#[must_use]
pub fn struck(window: Number) -> Vec<[usize; 2]> {
    pump();
    let every = KEYS.take().into_iter();
    let own = every.filter_map(|(other, [what, key])| (other == window).then_some([what - 0x100, key]));
    own.collect()
}

/// What the input method of a window of this thread's is given: nothing where it has none.
pub struct Method {
    window: *mut c_void,
    raw: *mut c_void,
}

impl Method {
    /// The window's, if it has one.
    pub fn of(window: Number) -> Option<Self> {
        let window = raw(window);
        // SAFETY: the window is this thread's.
        let raw = unsafe { ImmGetContext(window) };
        (!raw.is_null()).then_some(Self { window, raw })
    }

    /// Has it be about to write a text, as if its user had written that: whether it is one that can be told so.
    pub fn compose(&self, text: &str) -> bool {
        /// `SCS_SETSTR`.
        const ITS_TEXT: u32 = 9;
        let words: Vec<u16> = text.encode_utf16().collect();
        let bytes = u32::try_from(size_of_val(&words[..])).unwrap();
        // SAFETY: the context is there, and the text has so many bytes.
        unsafe { ImmSetCompositionStringW(self.raw, ITS_TEXT, words.as_ptr(), bytes, null(), 0) != 0 }
    }

    /// Has it end the text, or drop it.
    pub fn end(&self, is_written: bool) {
        /// `NI_COMPOSITIONSTR`, `CPS_COMPLETE` and `CPS_CANCEL`.
        const OF_ITS_TEXT: u32 = 0x15;
        let how = if is_written { 1 } else { 4 };
        // SAFETY: the context is there.
        unsafe { ImmNotifyIME(self.raw, OF_ITS_TEXT, how, 0) };
    }

    /// Beside which part of the window it lays what there is to choose from, by its edges, where it has been told.
    pub fn place(&self) -> Option<[u32; 4]> {
        /// `CFS_EXCLUDE`.
        const NOT_UPON: u32 = 0x80;
        let mut form = [0; 8];
        // SAFETY: the context is there, and so is the place for the structure, which has eight numbers.
        let is_told = unsafe { ImmGetCandidateWindow(self.raw, 0, &raw mut form) };
        let [_, how, x, y, edges @ ..] = form;
        assert!(is_told == 0 || how != NOT_UPON || [x, y] == [edges[0], edges[1]]);
        (is_told != 0 && how == NOT_UPON).then_some(edges)
    }
}

impl Drop for Method {
    fn drop(&mut self) {
        // SAFETY: the window and its context are there.
        unsafe { ImmReleaseContext(self.window, self.raw) };
    }
}

/// Hands out what has come to this thread's windows, and has the system say what the keys among it write.
pub fn pump() {
    let mut message = [0; 6];
    // SAFETY: the place for a message is there.
    while unsafe { PeekMessageW(&raw mut message, null_mut(), 0, 0, 1) } != 0 {
        // The upper half of the second word is nothing.
        let (window, what, key) = (message[0], message[1] & 0xffff_ffff, message[2]);
        // `WM_KEYDOWN` and `WM_KEYUP`.
        if [0x100, 0x101].contains(&what) {
            // The fourth word says how many times it has come.
            assert_eq!(message[3] & 0xffff, 1);
            KEYS.with_borrow_mut(|keys| keys.push((window, [what, key])));
        }
        // SAFETY: the message is there.
        unsafe { TranslateMessage(&raw const message) };
        // SAFETY: as above.
        unsafe { DispatchMessageW(&raw const message) };
    }
}

/// Waits until a window of this thread's has heard something of a kind, and gives all that it has heard since.
pub fn hear(window: &mut Window, until: impl Fn(&[Event]) -> bool) -> Vec<Event> {
    let (begin, mut heard) = (Instant::now(), Vec::new());
    loop {
        pump();
        window.events(&mut heard);
        if until(&heard) {
            return heard;
        }
        assert!(begin.elapsed() < Duration::from_secs(5), "{heard:?}");
        wait(
            &mut [window],
            None,
            None,
            Some(Instant::now() + Duration::from_millis(5)),
        );
    }
}

/// The clipboard, as another program has it open for a window of its own.
pub struct Board(());

impl Board {
    /// The number of a text in UTF-16, `CF_UNICODETEXT`.
    const TEXT: u32 = 13;

    /// Opens it once nobody else has it open any more.
    pub fn open(window: Number) -> Self {
        let begin = Instant::now();
        // SAFETY: the function takes any window.
        while unsafe { OpenClipboard(raw(window)) } == 0 {
            assert!(begin.elapsed() < Duration::from_secs(5), "the clipboard is open");
            std::thread::sleep(Duration::from_millis(1));
        }
        Self(())
    }

    /// The words of its text, up to the 0 that ends them.
    #[must_use]
    pub fn words(&self) -> Option<Vec<u16>> {
        // SAFETY: this thread has the clipboard open.
        let memory = unsafe { GetClipboardData(Self::TEXT) };
        if memory.is_null() {
            return None;
        }
        // SAFETY: the memory is the system's, and there as long as the clipboard is open.
        let place = unsafe { GlobalLock(memory) }.cast::<u16>();
        // SAFETY: as above.
        let count = unsafe { GlobalSize(memory) } / 2;
        // SAFETY: it has so many words.
        let words = unsafe { std::slice::from_raw_parts(place, count) };
        let end = words.iter().position(|word| *word == 0).expect("an end");
        let words = words[..end].to_vec();
        // SAFETY: as above.
        unsafe { GlobalUnlock(memory) };
        Some(words)
    }

    /// Has it have nothing but some words of a text, or nothing at all.
    pub fn put(&self, words: Option<&[u16]>) {
        // SAFETY: this thread has the clipboard open.
        assert_ne!(unsafe { EmptyClipboard() }, 0);
        if let Some(words) = words {
            self.add(Self::TEXT, words);
        }
    }

    /// The number of a kind of things that nobody knows but the tests.
    fn another() -> u32 {
        let name: Vec<u16> = "Keptone's tests\0".encode_utf16().collect();
        // SAFETY: the name has an end.
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    }

    /// Has it have one of these beside what there is.
    pub fn add_another(&self) {
        self.add(Self::another(), &[1, 2, 3]);
    }

    /// Whether it has one.
    #[must_use]
    pub fn has_another(&self) -> bool {
        // SAFETY: any number may be asked for.
        unsafe { IsClipboardFormatAvailable(Self::another()) != 0 }
    }

    /// Has it have something of a kind beside what there is.
    fn add(&self, kind: u32, words: &[u16]) {
        const MOVABLE: u32 = 2;
        // SAFETY: the system gives so many bytes.
        let memory = unsafe { GlobalAlloc(MOVABLE, size_of_val(words)) };
        // SAFETY: the memory is this one's.
        let place = unsafe { GlobalLock(memory) }.cast::<u16>();
        // SAFETY: it has room for all of them.
        unsafe { place.copy_from_nonoverlapping(words.as_ptr(), words.len()) };
        // SAFETY: as above.
        unsafe { GlobalUnlock(memory) };
        // SAFETY: the clipboard is this thread's, and the memory the system's from here on.
        assert!(!unsafe { SetClipboardData(kind, memory) }.is_null());
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        // SAFETY: this thread has it open.
        unsafe { CloseClipboard() };
    }
}

/// Whether the system is Wine in Windows' place, which says so by a function that Windows has not.
#[must_use]
pub fn is_wine() -> bool {
    // SAFETY: the name is there.
    let module = unsafe { GetModuleHandleW(wide("ntdll").as_ptr()) };
    // SAFETY: the name is there, and the module goes with the process alone.
    unsafe { !GetProcAddress(module, c"wine_get_version".as_ptr().cast()).is_null() }
}

/// What gives the word for each frame that a display takes, in the place of the system's graphics.
#[derive(Debug)]
pub struct Word(OwnedHandle);

impl Word {
    /// One, and the object by which a window hears of it.
    #[must_use]
    pub fn new() -> (Self, OwnedHandle) {
        // SAFETY: nothing is asked of its security, and it has no name.
        let object = unsafe { CreateSemaphoreW(null(), 0, 9, null()) };
        assert!(!object.is_null());
        // SAFETY: the system has made it just now, and nobody else has it.
        let object = unsafe { OwnedHandle::from_raw_handle(object) };
        (Self(object.try_clone().unwrap()), object)
    }

    /// Gives it once.
    pub fn give(&self) {
        // SAFETY: the object is there, and nobody asks for how many words there were.
        assert_ne!(unsafe { ReleaseSemaphore(self.0.as_raw_handle(), 1, null_mut()) }, 0);
    }
}

/// Has this thread hear of the dots that the desktop's displays truly have, as a host's thread that draws for them,
/// and no longer of the 96 that the system tells who has said nothing: for the windows that it makes from now on.
pub fn hear_of_dots() {
    // `DPI_AWARENESS_CONTEXT_SYSTEM_AWARE`.
    const AWARE: isize = -2;
    // SAFETY: one of the system's own values.
    assert_ne!(unsafe { SetThreadDpiAwarenessContext(AWARE) }, 0);
}

/// Whether another window lies in one, from any thread.
#[must_use]
pub fn has_child(window: Number) -> bool {
    const FIRST_CHILD: u32 = 5;
    // SAFETY: the function takes any window.
    unsafe { !GetWindow(raw(window), FIRST_CHILD).is_null() }
}

/// Sends a window a message, and has its answer.
pub fn send(window: Number, what: u32, w: usize, l: isize) -> isize {
    // SAFETY: what comes with the message is as its documentation has it.
    unsafe { SendMessageW(raw(window), what, w, l) }
}

/// Two numbers in one, as messages have places.
#[must_use]
pub fn both(at: [i16; 2]) -> isize {
    let [lower, upper] = at.map(i16::to_le_bytes);
    isize::try_from(i32::from_le_bytes([lower[0], lower[1], upper[0], upper[1]])).unwrap()
}

/// A place in a window as one on the screen.
#[must_use]
pub fn on_screen(window: Number, at: [i32; 2]) -> [i32; 2] {
    let mut at = at;
    // SAFETY: the window and the place are there.
    unsafe { ClientToScreen(raw(window), &raw mut at) };
    at
}

/// The window that has the pointer to itself, 0 where none has, and another one after it.
pub fn capture(other: Option<usize>) -> usize {
    // SAFETY: the function takes nothing.
    let now = unsafe { GetCapture() };
    if let Some(other) = other {
        // SAFETY: the window is this thread's.
        unsafe { SetCapture(raw(other)) };
    }
    now.addr()
}

/// Has a key held or not, by its number, for this thread.
pub fn hold(key: usize, held: bool) {
    hold_all(&[key][usize::from(!held)..]);
}

/// Has some keys held and no others, and the block of digits write those.
pub fn hold_all(keys: &[usize]) {
    const DIGITS: usize = 0x90;
    let state: [u8; 256] = std::array::from_fn(|key| {
        let held = if keys.contains(&key) { 0x80 } else { 0 };
        held | u8::from(key == DIGITS)
    });
    // SAFETY: there is a byte for each key.
    unsafe { SetKeyboardState(&raw const state) };
}

/// Where a window with its frame lies on the screen.
#[must_use]
pub fn frame(window: Number) -> Edges {
    let mut edges = Edges::default();
    // SAFETY: the place for the edges is there.
    unsafe { GetWindowRect(raw(window), &raw mut edges) };
    edges
}

/// A window of its own by its title, 0 where there is none.
#[must_use]
pub fn find(title: &str) -> usize {
    // SAFETY: the name is there, and the class is any one.
    unsafe { FindWindowW(null(), wide(title).as_ptr()) }.addr()
}

/// The window above which another one is kept, 0 where there is none.
#[must_use]
pub fn owner(window: Number) -> usize {
    const OWNER: u32 = 4;
    // SAFETY: the window is there.
    unsafe { GetWindow(raw(window), OWNER) }.addr()
}

/// A window's title.
#[must_use]
pub fn title(window: Number) -> String {
    let mut text = [0; 256];
    // SAFETY: there is room for so many.
    let length = unsafe { GetWindowTextW(raw(window), text.as_mut_ptr(), 256) };
    String::from_utf16(&text[..usize::try_from(length).unwrap()]).unwrap()
}

/// Whether a file that lies at a place in memory has a class of windows of this name.
#[must_use]
pub fn has_class(module: usize, name: &str) -> bool {
    let mut class = [0; 10];
    class[0] = 80;
    // SAFETY: the name is there, and so is the room for what is known of the class, which says its size.
    unsafe { GetClassInfoExW(raw(module), wide(name).as_ptr(), &raw mut class) != 0 }
}

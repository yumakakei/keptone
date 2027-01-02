// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A Wayland compositor of the tests' own, without a screen: it speaks the protocol's
//! own bytes on a socket of its own to one client after another, notes what it is asked
//! for, and has the pixels of the pictures that are shown. The tests say what its user
//! does.

use std::collections::HashMap;
use std::ffi::{CString, c_int, c_void};
use std::fs::File;
use std::io::{ErrorKind, PipeReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a refresh of its display takes.
const REFRESH: Duration = Duration::from_millis(4);

/// What it has of the protocol, by the interfaces' names and their versions.
pub const ALL: &[(&str, u32)] = &[
    ("wl_compositor", 6),
    ("wl_shm", 1),
    ("xdg_wm_base", 5),
    ("wl_seat", 8),
    ("wp_viewporter", 1),
    ("wp_fractional_scale_manager_v1", 1),
    ("wp_cursor_shape_manager_v1", 1),
    ("zxdg_decoration_manager_v1", 1),
    ("zxdg_importer_v2", 1),
    ("xdg_activation_v1", 1),
    ("wl_subcompositor", 1),
    ("wl_data_device_manager", 3),
    ("zwp_text_input_manager_v3", 1),
];

/// What a desktop has that draws no frames.
pub const BARE: &[(&str, u32)] = &[
    ("wl_compositor", 6),
    ("wl_shm", 1),
    ("xdg_wm_base", 5),
    ("wl_seat", 8),
    ("wl_subcompositor", 1),
    ("wp_viewporter", 1),
    ("wp_fractional_scale_manager_v1", 1),
    ("wp_cursor_shape_manager_v1", 1),
];

/// What a host has that is the compositor of its plugins: no windows of a desktop's, but parts of its own.
pub const HOST: &[(&str, u32)] = &[
    ("wl_compositor", 6),
    ("wl_shm", 1),
    ("wl_seat", 8),
    ("wl_subcompositor", 1),
    ("wp_viewporter", 1),
    ("wp_fractional_scale_manager_v1", 1),
    ("wp_cursor_shape_manager_v1", 1),
    ("zwp_text_input_manager_v3", 1),
];

/// How long it rests at the most.
const REST: Duration = Duration::from_secs(30);

/// What its window shows.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub pixels: Vec<u32>,
    pub size: [u32; 2],
    /// The parts that the last picture has changed, by the client's word.
    pub changed: Vec<[i32; 4]>,
    /// What a display has that takes those parts of each picture alone.
    pub screen: Vec<u32>,
    /// The number of its pixels' format.
    pub format: u32,
    /// How large it is on the desktop, by the ways that a client has to say so.
    pub destination: Option<[i32; 2]>,
    pub geometry: Option<[i32; 4]>,
    pub whole_scale: i32,
    /// How many pictures there have been.
    pub count: u32,
    /// How often the client has said that all is to be taken over.
    pub commits: u32,
}

impl Shown {
    /// Takes a picture over.
    fn take(&mut self, pixels: Vec<u32>, size: [u32; 2], changed: Vec<[i32; 4]>) {
        if size != self.size {
            self.screen.clone_from(&pixels);
        }
        let across = usize::try_from(size[0]).unwrap();
        for [left, top, wide, high] in &changed {
            // A client may say more than there is.
            let within = |from: i32, length: i32, side: u32| {
                let last = i32::try_from(side).unwrap();
                let ends = [from, from.saturating_add(length)].map(|end| end.clamp(0, last));
                let [from, to] = ends.map(|end| usize::try_from(end).unwrap());
                from..to
            };
            for y in within(*top, *high, size[1]) {
                let row = within(*left, *wide, size[0]);
                let row = across * y + row.start..across * y + row.end;
                self.screen[row.clone()].copy_from_slice(&pixels[row]);
            }
        }
        (self.pixels, self.size, self.changed) = (pixels, size, changed);
        self.count += 1;
    }
}

/// A surface that is a part of the window's, beside that.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    /// Where it lies about the window's upper left corner, and how large it is there.
    pub at: [i32; 2],
    pub size: [i32; 2],
    pub is_below: bool,
    pub pixels: Vec<u32>,
    pub picture: [u32; 2],
}

/// What the tests see of it.
#[derive(Debug, Default)]
pub struct Seen {
    pub shown: Shown,
    pub title: String,
    pub name: String,
    /// The serials that the client has answered to.
    pub acknowledged: Vec<u32>,
    pub answered: Vec<u32>,
    pub shapes: Vec<[u32; 2]>,
    /// How many pointers the client has asked for, which hears nothing of one before.
    pub pointers: u32,
    pub decoration: Option<u32>,
    /// The surfaces beside the window's, in the order in which they were made, as they were with its last frame.
    pub sides: Vec<Side>,
    /// What the client has asked the desktop to do with the window by its user's button, and with which numbers.
    pub acts: Vec<(&'static str, Vec<i32>)>,
    /// Above which other programs' windows it has been put, one after another, or above none.
    pub above: Vec<Option<String>>,
    /// By which words it has asked to come to the front, and how many pictures there had been by then.
    pub forward: Vec<(String, u32)>,
    /// What has been copied in the window, one text after another: the types as which it is to be had.
    pub copied: Vec<Vec<String>>,
    /// What has come of the text that is there, by the type as which it has been asked for.
    pub given: Vec<(String, Vec<u8>)>,
    /// As what the client has asked for what it is offered.
    pub asked_as: Vec<String>,
    /// How many offers the client has, and how many texts of its own.
    pub offers: usize,
    pub own: usize,
    /// Where the client's user writes by the input method, as it has said last, and how often it has said anything of that.
    pub writes_at: Option<[i32; 4]>,
    pub words: u32,
    /// The number of the surface of which another is a part, and whether that one's pictures are shown as they come.
    pub part_of: (Option<u32>, bool),
    /// How much it has said of what the tests have it say.
    pub said: u32,
    /// It serves nobody.
    pub rests: bool,
    /// What the client has done against the protocol, or what this one does not know.
    pub wrong: Vec<String>,
    /// The client has gone, or has let the window go.
    pub gone: bool,
    /// It serves nobody: its client has gone, and what that has left behind has been looked for, or it has been told to
    /// go itself.
    pub ended: bool,
}

/// What its user or its desktop does.
#[derive(Clone, Copy, Debug)]
pub enum Say {
    Configure(i32, i32),
    /// Parts of 120.
    Scale(u32),
    WholeScale(i32),
    Ping(u32),
    Enter(f64, f64),
    /// Over one of the surfaces beside the window's.
    EnterSide(usize, f64, f64),
    Leave,
    Move(f64, f64),
    Button(u32, bool),
    /// A wheel's notches down and to the right, as each version has them.
    Wheel(i32, i32),
    Fingers(f64),
    Modifiers(u32),
    /// The map of the keyboard's keys, by the number of its form, which is 1 for all that there are, and its text: [`MAP`],
    /// or something else that is none.
    Map(u32, &'static str),
    /// Which keys that change others are pressed, latched and locked, and which group of the map there is.
    Held([u32; 4]),
    /// The window has the keyboard, or has it no longer.
    Focus(bool),
    /// Another surface has it, by its number.
    Elsewhere(u32),
    /// A key by Linux' number for it is pressed, or let go.
    Key(u32, bool),
    /// So many times a second a key goes on that is held for so many thousandths of one.
    Repeat(i32, i32),
    Seat(u32),
    Close,
    /// Who draws the window's frame.
    Decorated(u32),
    /// The other program's window has gone.
    Orphan,
    /// Somebody has copied something that is to be had as these types.
    Offer(&'static [&'static str], &'static [u8]),
    /// There is nothing on the clipboard.
    Nothing,
    /// Somebody wants the text that has been copied in the window, as a type: whoever reads it, or does not until it has
    /// gone.
    Fetch(&'static str),
    Ignore(&'static str),
    Gone,
    /// Something is dragged over the window, or away from it.
    Drag(bool),
    /// The input method has ended a text and has another one that is being written, with the place of its cursor by bytes:
    /// as somebody who has heard all that the client has said of it but so many of its words.
    Compose(Option<&'static str>, Option<&'static str>, [i32; 2], u32),
    /// It reads nothing until it is told something else, for half a minute at the most.
    Rest,
    /// It goes on after a rest.
    Go,
    /// It keeps the pictures that it no longer shows, or gives them back.
    Keep(bool),
    /// It goes, with no word to anybody.
    End,
}

/// A map of four keys, by the numbers that they have on every keyboard: `a`, with Shift and in a second group, the right
/// arrow, the space bar, and the left Shift, which does not go on while it is held.
pub const MAP: &str = r#"xkb_keymap {
    xkb_keycodes { <AE01> = 10; <TAB> = 23; <AC01> = 38; <LFSH> = 50; <SPCE> = 65; <RGHT> = 114; };
    xkb_types {
        type "ONE" { modifiers = none; level_name[Level1] = "Any"; };
        type "TWO" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Shift"; };
    };
    xkb_compat { };
    xkb_symbols {
        key <AC01> { type = "TWO", symbols[Group1] = [ a, A ], symbols[Group2] = [ Cyrillic_ef, Cyrillic_EF ] };
        key <AE01> { type = "ONE", [ 1 ] };
        key <TAB> { type = "ONE", [ Tab ] };
        key <LFSH> { type = "ONE", repeat = no, [ Shift_L ] };
        key <RGHT> { type = "ONE", [ Right ] };
        key <SPCE> { type = "ONE", [ space ] };
        modifier_map Shift { <LFSH> };
    };
};"#;

/// The compositor, which goes with this.
#[derive(Debug)]
pub struct Compositor {
    /// Where its socket lies.
    pub socket: CString,
    path: PathBuf,
    seen: Arc<Mutex<Seen>>,
    says: Sender<Say>,
    thread: Option<JoinHandle<()>>,
}

impl Compositor {
    /// One that has this much of the protocol.
    pub fn new(has: &'static [(&'static str, u32)]) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        // A socket's path is a hundred characters at the most.
        let path = std::env::temp_dir().join(format!("keptone-{}-{number}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let (says, heard) = channel();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let mine = Arc::clone(&seen);
        let thread = std::thread::spawn(move || {
            let mut next = None;
            loop {
                listener.set_nonblocking(false).unwrap();
                let stream = next.take().unwrap_or_else(|| listener.accept().unwrap().0);
                listener.set_nonblocking(true).unwrap();
                stream.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
                let mut server = Server::new(stream, has, Arc::clone(&mine));
                let after = server.serve(&heard, &listener);
                server.see(|seen| (seen.gone, seen.ended) = (true, true));
                match after {
                    After::Another(another) => next = another,
                    After::End => break,
                }
            }
        });
        Self {
            socket: CString::new(path.as_os_str().as_bytes()).unwrap(),
            path,
            seen,
            says,
            thread: Some(thread),
        }
    }

    /// Has it say something.
    pub fn say(&self, what: Say) {
        self.says.send(what).unwrap();
    }

    /// Has it say something, and waits until it has: what a client does after this comes after that.
    pub fn heed(&self, what: Say) {
        let before = self.look(|seen| seen.said);
        self.say(what);
        self.wait_for("its word", |seen| seen.said != before);
    }

    /// Has it rest until it is told to go on, as a host does that serves its plugins on the thread on which it calls
    /// them, for as long as one of them takes. Whoever has come is not served from here on.
    pub fn rest(&self) {
        let _ = self.says.send(Say::Rest);
        self.wait_for("its rest", |seen| seen.rests || seen.ended);
    }

    /// Has it go on after its rest, unless it has gone meanwhile.
    pub fn go(&self) {
        let _ = self.says.send(Say::Go);
    }

    /// Waits until what the tests see is so, for some seconds at the most.
    pub fn wait_for(&self, what: &str, is_so: impl Fn(&Seen) -> bool) {
        let begin = Instant::now();
        loop {
            let seen = self.seen.lock().unwrap();
            assert!(seen.wrong.is_empty(), "{:?}", seen.wrong);
            if is_so(&seen) {
                return;
            }
            assert!(begin.elapsed() < Duration::from_secs(5), "{what}");
            drop(seen);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Looks at what there is.
    pub fn look<T>(&self, at: impl Fn(&Seen) -> T) -> T {
        at(&self.seen.lock().unwrap())
    }
}

impl Drop for Compositor {
    fn drop(&mut self) {
        let _ = self.says.send(Say::End);
        // It may be waiting for another client.
        let _ = UnixStream::connect(&self.path);
        let ended = self.thread.take().unwrap().join();
        let _ = std::fs::remove_file(&self.path);
        if !std::thread::panicking() {
            ended.unwrap();
            let seen = self.seen.lock().unwrap();
            assert!(seen.wrong.is_empty(), "{:?}", seen.wrong);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Display,
    Registry,
    Callback,
    Compositor,
    Surface,
    Region,
    Shm,
    Pool,
    Buffer,
    Base,
    Role,
    Top,
    Seat,
    Pointer,
    Keyboard,
    Viewporter,
    Viewport,
    Fractions,
    Fraction,
    Shapes,
    Shape,
    Decorations,
    Decoration,
    Importer,
    Imported,
    Activation,
    Parts,
    Part,
    Boards,
    Device,
    Source,
    Offer,
    Methods,
    Method,
}

/// What is offered: a text, or one of the client's own by its number.
#[derive(Clone, Copy)]
enum Offered {
    Text(&'static [u8]),
    Own(u32),
}

/// A surface beside the window's: what its own requests have asked for so far, what it has since its last commit, which
/// shows with the window's next one, and the picture that is to come.
struct Own {
    surface: u32,
    part: u32,
    asked: Side,
    kept: Side,
    picture: Option<u32>,
}

/// Where the client's user writes by the input method, or that nothing is written.
type Writes = Option<[i32; 4]>;

/// What there is to do after a client.
enum After {
    /// Another one is served: the one that has come already, or the next that does.
    Another(Option<UnixStream>),
    End,
}

struct Server {
    stream: UnixStream,
    has: &'static [(&'static str, u32)],
    objects: HashMap<u32, Kind>,
    pools: HashMap<u32, Arc<File>>,
    pictures: HashMap<u32, Picture>,
    bytes: Vec<u8>,
    files: Vec<OwnedFd>,
    seen: Arc<Mutex<Seen>>,
    /// The window's surface, and those beside it.
    main: Option<u32>,
    sides: Vec<Own>,
    /// The surfaces to which others give a size.
    viewports: HashMap<u32, u32>,
    /// The numbers of the events of buttons that went down.
    pressed: Vec<u32>,
    /// By what other programs' windows have been taken.
    handles: HashMap<u32, String>,
    /// As what the client's texts are to be had, and the one of them that is on the clipboard.
    sources: HashMap<u32, Vec<String>>,
    copied: Option<u32>,
    /// What it has offered the client, and how often it has.
    offers: HashMap<u32, Offered>,
    offered: u32,
    /// The number of the last event by which the user has done something.
    acted: u32,
    /// By what texts come that nobody reads.
    unread: Vec<PipeReader>,
    /// Whether the input method has the window, and what the client has said of it since its last word.
    writes: bool,
    method: Option<Writes>,
    /// Those that are asked for, and those that a commit has given.
    callbacks: [Vec<u32>; 2],
    pending: Option<u32>,
    damage: Vec<[i32; 4]>,
    /// The picture that the desktop still shows.
    held: Option<u32>,
    /// Those before it that it has kept, where it keeps any.
    kept: Option<Vec<u32>>,
    serial: u32,
}

/// A picture in a file: its first byte, its sides and the bytes of a row; and the number of its format.
#[derive(Clone)]
struct Picture {
    file: Arc<File>,
    sides: [i32; 4],
    format: u32,
}

impl Picture {
    /// Its pixels, and how many there are across and down.
    fn read(&self) -> (Vec<u32>, [u32; 2]) {
        let [first, wide, high, row] = self.sides.map(|n| usize::try_from(n).unwrap());
        let mut pixels = Vec::with_capacity(wide * high);
        for y in 0..high {
            let mut bytes = vec![0; 4 * wide];
            let place = u64::try_from(first + y * row).unwrap();
            self.file.read_exact_at(&mut bytes, place).unwrap();
            let bytes = bytes.as_chunks::<4>().0.iter();
            // One of the two formats has a share of what lies below in the uppermost byte.
            let opaque = if self.format == 0 { 0 } else { 0xff00_0000 };
            pixels.extend(bytes.map(|four| u32::from_ne_bytes(*four) | opaque));
        }
        (pixels, [wide, high].map(|side| u32::try_from(side).unwrap()))
    }
}

#[repr(C)]
struct Vector {
    base: *mut c_void,
    length: usize,
}

#[repr(C)]
struct Header {
    name: *mut c_void,
    name_length: u32,
    vectors: *mut Vector,
    count: usize,
    control: *mut c_void,
    control_length: usize,
    flags: c_int,
}

unsafe extern "C" {
    fn recvmsg(socket: c_int, header: *mut Header, flags: c_int) -> isize;
    fn sendmsg(socket: c_int, header: *const Header, flags: c_int) -> isize;
}

/// The words of a message, one after another.
struct Words<'a>(&'a [u8]);

impl Words<'_> {
    fn uint(&mut self) -> u32 {
        let (word, rest) = self.0.split_first_chunk().expect("another word");
        self.0 = rest;
        u32::from_ne_bytes(*word)
    }

    fn int(&mut self) -> i32 {
        self.uint().cast_signed()
    }

    fn text(&mut self) -> String {
        let length = usize::try_from(self.uint()).unwrap();
        let (text, rest) = self.0.split_at(length.next_multiple_of(4));
        self.0 = rest;
        String::from_utf8(text[..length - 1].to_vec()).unwrap()
    }
}

/// The words of a text: its length with the zero that ends it, and its bytes up to a whole word.
fn text(text: &str) -> Vec<u32> {
    let mut bytes = [text.as_bytes(), &[0]].concat();
    let length = u32::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let words = bytes.as_chunks::<4>().0.iter().map(|four| u32::from_ne_bytes(*four));
    [length].into_iter().chain(words).collect()
}

fn fixed(number: f64) -> u32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "a small number")]
    let parts = (number * 256.0).round() as i32;
    parts.cast_unsigned()
}

impl Server {
    /// What serves a new client, of which nothing has been seen but what the ones before have done wrong.
    fn new(stream: UnixStream, has: &'static [(&'static str, u32)], seen: Arc<Mutex<Seen>>) -> Self {
        let mut own = seen.lock().unwrap();
        *own = Seen {
            wrong: std::mem::take(&mut own.wrong),
            ..Seen::default()
        };
        drop(own);
        Self {
            stream,
            has,
            objects: HashMap::from([(1, Kind::Display)]),
            pools: HashMap::new(),
            pictures: HashMap::new(),
            bytes: Vec::new(),
            files: Vec::new(),
            seen,
            main: None,
            sides: Vec::new(),
            viewports: HashMap::new(),
            pressed: Vec::new(),
            handles: HashMap::new(),
            sources: HashMap::new(),
            copied: None,
            offers: HashMap::new(),
            offered: 0,
            acted: 0,
            unread: Vec::new(),
            writes: false,
            method: None,
            callbacks: [Vec::new(), Vec::new()],
            pending: None,
            damage: Vec::new(),
            held: None,
            kept: None,
            serial: 100,
        }
    }

    /// Serves until its client has gone or it is to end. Whoever comes meanwhile is turned away, as the drivers of
    /// graphics processors do to ask which one there is.
    fn serve(&mut self, says: &Receiver<Say>, listener: &UnixListener) -> After {
        let mut refresh = Instant::now();
        loop {
            let mut next = says.try_recv().ok();
            while let Some(what) = next {
                if matches!(what, Say::End) {
                    return After::End;
                }
                self.say(what);
                self.see(|seen| seen.said += 1);
                next = if matches!(what, Say::Rest) {
                    self.see(|seen| seen.rests = true);
                    let next = says.recv_timeout(REST).ok();
                    self.see(|seen| {
                        seen.rests = false;
                        if next.is_none() {
                            seen.wrong.push("nobody has told it to go on".into());
                        }
                    });
                    next
                } else {
                    says.try_recv().ok()
                };
            }
            let mut has_gone = self.hears_the_end();
            let another = listener.accept().ok().map(|(stream, _)| stream);
            // One that has come may have come after the end of this one, which is then to be heard.
            has_gone = has_gone || another.is_some() && self.hears_the_end();
            while let Some(length) = self.whole() {
                let message: Vec<u8> = self.bytes.drain(..length).collect();
                self.asked(&message);
            }
            if has_gone {
                self.end();
                return After::Another(another);
            }
            if refresh.elapsed() >= REFRESH {
                refresh = Instant::now();
                for callback in std::mem::take(&mut self.callbacks[1]) {
                    self.done(callback);
                }
            }
        }
    }

    /// Takes all that has come, and says whether the client has gone.
    fn hears_the_end(&mut self) -> bool {
        loop {
            match self.receive() {
                Ok(0) => return true,
                Ok(_) => {}
                // An error is an end as well, where the client had not read all that it was told.
                Err(error) => return ![ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&error.kind()),
            }
        }
    }

    /// Looks at what a client that has gone has not let go before, of what it could have.
    fn end(&mut self) {
        let have_none = [
            Kind::Display,
            Kind::Registry,
            Kind::Compositor,
            Kind::Shm,
            Kind::Callback,
            Kind::Boards,
        ];
        let left: Vec<Kind> = self
            .objects
            .values()
            .copied()
            .filter(|kind| !have_none.contains(kind))
            .collect();
        if !left.is_empty() {
            self.see(|seen| seen.wrong.push(format!("left behind: {left:?}")));
        }
    }

    /// The length of the next message, once all of it is there.
    fn whole(&self) -> Option<usize> {
        let head = self.bytes.get(4..8)?;
        let length = usize::from(u16::from_ne_bytes([head[2], head[3]]));
        (self.bytes.len() >= length).then_some(length)
    }

    /// Takes what has come, with the files that came with it.
    fn receive(&mut self) -> std::io::Result<isize> {
        let (mut bytes, mut control) = ([0u8; 4096], [0u64; 32]);
        let mut vector = Vector {
            base: bytes.as_mut_ptr().cast(),
            length: bytes.len(),
        };
        let mut header = Header {
            name: std::ptr::null_mut(),
            name_length: 0,
            vectors: &raw mut vector,
            count: 1,
            control: control.as_mut_ptr().cast(),
            control_length: size_of_val(&control),
            flags: 0,
        };
        // SAFETY: the header points to room for as many bytes as it says.
        let count = unsafe { recvmsg(self.stream.as_raw_fd(), &raw mut header, 0) };
        if count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        self.bytes.extend_from_slice(&bytes[..usize::try_from(count).unwrap()]);
        // One after another a length, two numbers that say that files follow, and the files' numbers.
        let control: Vec<u8> = control.iter().flat_map(|word| word.to_ne_bytes()).collect();
        let mut at = 0;
        while at + 16 <= header.control_length {
            let length = usize::try_from(u64::from_ne_bytes(control[at..at + 8].try_into().unwrap())).unwrap();
            for file in control[at + 16..at + length].as_chunks::<4>().0 {
                // SAFETY: the system has opened the file for this process as it gave the message.
                self.files
                    .push(unsafe { OwnedFd::from_raw_fd(i32::from_ne_bytes(*file)) });
            }
            at += length.next_multiple_of(8);
        }
        Ok(count)
    }

    /// Sends an event.
    fn tell(&mut self, object: u32, event: u32, words: &[u32]) {
        let length = 8 + 4 * u32::try_from(words.len()).unwrap();
        let mut bytes: Vec<u8> = [object, length << 16 | event]
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .collect();
        bytes.extend(words.iter().flat_map(|word| word.to_ne_bytes()));
        // The client may have gone.
        let _ = self.stream.write_all(&bytes);
    }

    /// Sends an event with a file.
    fn tell_with(&mut self, object: u32, event: u32, words: &[u32], file: &File) {
        let length = 8 + 4 * u32::try_from(words.len()).unwrap();
        let head = [object, length << 16 | event];
        let words = head.iter().chain(words).flat_map(|word| word.to_ne_bytes());
        let mut bytes: Vec<u8> = words.collect();
        let mut vector = Vector {
            base: bytes.as_mut_ptr().cast(),
            length: bytes.len(),
        };
        // Its length, two numbers that say that files follow, and the file's number.
        let numbers = [1, 1, file.as_raw_fd(), 0].map(i32::to_ne_bytes).concat();
        let halves = numbers.as_chunks::<8>().0;
        let mut control = [20, u64::from_ne_bytes(halves[0]), u64::from_ne_bytes(halves[1])];
        let header = Header {
            name: std::ptr::null_mut(),
            name_length: 0,
            vectors: &raw mut vector,
            count: 1,
            control: control.as_mut_ptr().cast(),
            control_length: size_of_val(&control),
            flags: 0,
        };
        // SAFETY: the header points to as many bytes as it says.
        let sent = unsafe { sendmsg(self.stream.as_raw_fd(), &raw const header, 0) };
        assert_eq!(usize::try_from(sent), Ok(bytes.len()));
    }

    fn done(&mut self, callback: u32) {
        self.serial += 1;
        self.tell(callback, 0, &[self.serial]);
        self.forget(callback);
    }

    /// The client may use the number again.
    fn forget(&mut self, object: u32) {
        self.objects.remove(&object);
        self.tell(1, 1, &[object]);
    }

    fn find(&self, kind: Kind) -> Option<u32> {
        self.objects
            .iter()
            .find(|(_, own)| **own == kind)
            .map(|(object, _)| *object)
    }

    fn see(&self, change: impl FnOnce(&mut Seen)) {
        change(&mut self.seen.lock().unwrap());
    }

    /// Does what the client asks for.
    #[expect(clippy::too_many_lines, reason = "an arm for each request")]
    fn asked(&mut self, message: &[u8]) {
        let mut words = Words(message);
        let object = words.uint();
        let request = words.uint() & 0xffff;
        let Some(&kind) = self.objects.get(&object) else {
            self.see(|seen| {
                seen.wrong
                    .push(format!("request {request} of {object}, which there is not"));
            });
            return;
        };
        let mut make = |server: &mut Self, kind: Kind| {
            let made = words.uint();
            server.objects.insert(made, kind);
            made
        };
        match (kind, request) {
            (Kind::Display, 0) => {
                let callback = make(self, Kind::Callback);
                self.done(callback);
            }
            (Kind::Display, 1) => {
                let registry = make(self, Kind::Registry);
                for (number, (name, version)) in (1..).zip(self.has) {
                    let words = [vec![number], text(name), vec![*version]].concat();
                    self.tell(registry, 0, &words);
                }
            }
            (Kind::Registry, 0) => {
                let number = usize::try_from(words.uint()).unwrap();
                let (name, version, object) = (words.text(), words.uint(), words.uint());
                let (own, most) = self.has[number - 1];
                if own != name || version > most {
                    self.see(|seen| seen.wrong.push(format!("{name} {version} bound to {own} {most}")));
                }
                let kind = match own {
                    "wl_compositor" => Kind::Compositor,
                    "wl_shm" => Kind::Shm,
                    "xdg_wm_base" => Kind::Base,
                    "wl_seat" => Kind::Seat,
                    "wp_viewporter" => Kind::Viewporter,
                    "wp_fractional_scale_manager_v1" => Kind::Fractions,
                    "wp_cursor_shape_manager_v1" => Kind::Shapes,
                    "zxdg_importer_v2" => Kind::Importer,
                    "xdg_activation_v1" => Kind::Activation,
                    "wl_subcompositor" => Kind::Parts,
                    "wl_data_device_manager" => Kind::Boards,
                    "zwp_text_input_manager_v3" => Kind::Methods,
                    _ => Kind::Decorations,
                };
                self.objects.insert(object, kind);
                match kind {
                    Kind::Seat => self.tell(object, 0, &[3]),
                    // Its two formats that every compositor has.
                    Kind::Shm => [0, 1].iter().for_each(|format| self.tell(object, 0, &[*format])),
                    _ => {}
                }
            }
            (Kind::Compositor, 0) => drop(make(self, Kind::Surface)),
            (Kind::Compositor, 1) => drop(make(self, Kind::Region)),
            (Kind::Surface, 1) => {
                let picture = words.uint();
                match self.side(object) {
                    Some(own) => own.picture = Some(picture),
                    None => self.pending = Some(picture),
                }
            }
            (Kind::Surface, 3) => {
                let callback = make(self, Kind::Callback);
                self.callbacks[0].push(callback);
            }
            (Kind::Surface, 6) if self.main.is_none_or(|main| main == object) => self.commit(),
            (Kind::Surface, 6) => {
                let Some(picture) = self.side(object).map(|own| own.picture.take()) else {
                    return;
                };
                let picture = picture.map(|picture| self.pictures[&picture].read());
                let own = self.side(object).unwrap();
                if let Some((pixels, picture)) = picture {
                    (own.asked.pixels, own.asked.picture) = (pixels, picture);
                }
                // Where it lies is the window's own, and is there already.
                let (at, is_below) = (own.kept.at, own.kept.is_below);
                own.kept = Side {
                    at,
                    is_below,
                    ..own.asked.clone()
                };
            }
            (Kind::Parts, 1) => {
                let part = make(self, Kind::Part);
                let [surface, parent] = [words.uint(), words.uint()];
                if self.main.is_none() {
                    // The window itself is a part of a host's.
                    self.main = Some(surface);
                    self.see(|seen| seen.part_of.0 = Some(parent));
                } else {
                    self.sides.push(Own {
                        surface,
                        part,
                        asked: Side::default(),
                        kept: Side::default(),
                        picture: None,
                    });
                }
            }
            (Kind::Part, 1 | 3) => {
                let own = self.sides.iter_mut().find(|own| own.part == object);
                let kept = &mut own.expect("a surface beside the window's").kept;
                if request == 1 {
                    kept.at = [words.int(), words.int()];
                } else {
                    kept.is_below = true;
                }
            }
            (Kind::Part, 5) => self.see(|seen| seen.part_of.1 = true),
            (Kind::Surface, 8) => {
                let scale = words.int();
                self.see(|seen| seen.shown.whole_scale = scale);
            }
            (Kind::Surface, 2 | 9) => self.damage.push([words.int(), words.int(), words.int(), words.int()]),
            (Kind::Shm, 0) => {
                let pool = make(self, Kind::Pool);
                let file = Arc::new(File::from(self.files.remove(0)));
                self.pools.insert(pool, file);
            }
            (Kind::Pool, 0) => {
                let buffer = make(self, Kind::Buffer);
                let sides = [words.int(), words.int(), words.int(), words.int()];
                let picture = Picture {
                    file: Arc::clone(&self.pools[&object]),
                    sides,
                    format: words.uint(),
                };
                self.pictures.insert(buffer, picture);
            }
            (Kind::Base, 2) => {
                make(self, Kind::Role);
                self.main = Some(words.uint());
            }
            (Kind::Base, 3) => {
                let serial = words.uint();
                self.see(|seen| seen.answered.push(serial));
            }
            (Kind::Role, 1) => drop(make(self, Kind::Top)),
            (Kind::Role, 3) => {
                let geometry = [words.int(), words.int(), words.int(), words.int()];
                self.see(|seen| seen.shown.geometry = Some(geometry));
            }
            (Kind::Role, 4) => {
                let serial = words.uint();
                self.see(|seen| seen.acknowledged.push(serial));
            }
            (Kind::Top, 2) => {
                let title = words.text();
                self.see(|seen| seen.title = title);
            }
            (Kind::Top, 3) => {
                let name = words.text();
                self.see(|seen| seen.name = name);
            }
            (Kind::Seat, 0) => {
                make(self, Kind::Pointer);
                self.see(|seen| seen.pointers += 1);
            }
            (Kind::Seat, 1) => drop(make(self, Kind::Keyboard)),
            (Kind::Viewporter, 1) => {
                let viewport = make(self, Kind::Viewport);
                self.viewports.insert(viewport, words.uint());
            }
            (Kind::Viewport, 2) => {
                let size = [words.int(), words.int()];
                match self.side(self.viewports[&object]) {
                    Some(own) => own.asked.size = size,
                    None => self.see(|seen| seen.shown.destination = Some(size)),
                }
            }
            (Kind::Fractions, 1) => drop(make(self, Kind::Fraction)),
            (Kind::Shapes, 1) => drop(make(self, Kind::Shape)),
            (Kind::Shape, 1) => {
                let shape = [words.uint(), words.uint()];
                self.see(|seen| seen.shapes.push(shape));
            }
            (Kind::Decorations, 1) => drop(make(self, Kind::Decoration)),
            (Kind::Decoration, 1) => {
                let mode = words.uint();
                self.see(|seen| seen.decoration = Some(mode));
                self.tell(object, 0, &[mode]);
            }
            (Kind::Top, 4..=6) => {
                let (_, serial) = (words.uint(), words.uint());
                let numbers: Vec<i32> = std::iter::from_fn(|| (!words.0.is_empty()).then(|| words.int())).collect();
                let name = ["menu", "move", "resize"][usize::try_from(request - 4).unwrap()];
                let is_it = self.pressed.contains(&serial);
                self.see(|seen| {
                    seen.acts.push((name, numbers));
                    if !is_it {
                        seen.wrong.push(format!("{name} by the event {serial}"));
                    }
                });
            }
            (Kind::Importer, 1) => {
                let (imported, handle) = (make(self, Kind::Imported), words.text());
                self.handles.insert(imported, handle);
            }
            (Kind::Imported, 1) => {
                let handle = self.handles.get(&object).cloned();
                self.see(|seen| seen.above.push(handle));
            }
            (Kind::Imported, 0) => {
                self.forget(object);
                self.see(|seen| seen.above.push(None));
            }
            (Kind::Activation, 2) => {
                let token = words.text();
                self.see(|seen| seen.forward.push((token, seen.shown.count)));
            }
            (Kind::Boards, 0) => {
                let source = make(self, Kind::Source);
                self.sources.insert(source, Vec::new());
                self.see(|seen| seen.own += 1);
            }
            (Kind::Boards, 1) => drop(make(self, Kind::Device)),
            (Kind::Source, 0) => self.sources.get_mut(&object).unwrap().push(words.text()),
            (Kind::Device, 1) => {
                let [source, serial] = [words.uint(), words.uint()];
                if serial != self.acted {
                    self.see(|seen| seen.wrong.push(format!("a text by the event {serial}")));
                }
                self.cancel();
                self.copied = Some(source);
                let kinds = self.sources[&source].clone();
                let named: Vec<&str> = kinds.iter().map(String::as_str).collect();
                self.offer(&named, Offered::Own(source));
                self.see(|seen| seen.copied.push(kinds));
            }
            (Kind::Source, 1) => {
                self.forget(object);
                self.sources.remove(&object);
                self.copied = self.copied.filter(|copied| *copied != object);
                self.see(|seen| seen.own -= 1);
            }
            (Kind::Offer, 1) => {
                let (kind, mut file) = (words.text(), File::from(self.files.remove(0)));
                // Before any of it can have come.
                self.see(|seen| seen.asked_as.push(kind.clone()));
                match self.offers[&object] {
                    // Whoever asks may have gone before all has come.
                    Offered::Text(bytes) => drop(std::thread::spawn(move || drop(file.write_all(bytes)))),
                    Offered::Own(source) if self.objects.contains_key(&source) => {
                        self.tell_with(source, 1, &text(&kind), &file);
                    }
                    Offered::Own(_) => {}
                }
            }
            (Kind::Methods, 1) => drop(make(self, Kind::Method)),
            (Kind::Method, 1) => self.method = Some(Some([0; 4])),
            (Kind::Method, 2) => self.method = Some(None),
            (Kind::Method, 6) => {
                let place = [words.int(), words.int(), words.int(), words.int()];
                let before = self.method.unwrap_or_else(|| self.seen.lock().unwrap().writes_at);
                if before.is_none() {
                    self.see(|seen| {
                        seen.wrong
                            .push(format!("a place to write at of nothing that is written: {place:?}"));
                    });
                }
                self.method = Some(Some(place));
            }
            (Kind::Method, 7) => {
                // Who has not the keyboard is not listened to, but for how often it says anything.
                let said = self.method.take().filter(|_| self.writes);
                self.see(|seen| {
                    seen.words += 1;
                    seen.writes_at = said.unwrap_or(seen.writes_at);
                });
            }
            (Kind::Offer, 2) => {
                // Its number is this one's own to use again.
                self.objects.remove(&object);
                self.offers.remove(&object);
                self.see(|seen| seen.offers -= 1);
            }
            // What a surface shows through or hears is all the same here.
            (Kind::Surface, 4 | 5) | (Kind::Region, 1 | 2) => {}
            (Kind::Pool | Kind::Role | Kind::Base | Kind::Viewport | Kind::Fraction | Kind::Shape, request)
                if request == u32::from(kind == Kind::Pool) =>
            {
                self.forget(object);
            }
            (
                Kind::Surface
                | Kind::Region
                | Kind::Buffer
                | Kind::Viewporter
                | Kind::Shapes
                | Kind::Decoration
                | Kind::Decorations
                | Kind::Fractions
                | Kind::Importer
                | Kind::Activation
                | Kind::Methods
                | Kind::Method
                | Kind::Parts,
                0,
            )
            | (Kind::Pointer | Kind::Keyboard, _)
            | (Kind::Seat, 3)
            | (Kind::Device, 2) => self.forget(object),
            (Kind::Part, 0) if self.sides.iter().any(|own| own.part == object) => {
                self.forget(object);
                self.sides.retain(|own| own.part != object);
            }
            (Kind::Top | Kind::Part, 0) => {
                self.forget(object);
                self.see(|seen| seen.gone = true);
            }
            _ => self.see(|seen| seen.wrong.push(format!("request {request} of {kind:?}"))),
        }
    }

    /// Offers the client something that is to be had as these types, and says by which number.
    fn introduce(&mut self, kinds: &[&str], what: Offered) -> u32 {
        // From here on the numbers are this one's to give.
        let offer = 0xff00_0000 + self.offered;
        self.offered += 1;
        self.objects.insert(offer, Kind::Offer);
        self.offers.insert(offer, what);
        self.see(|seen| seen.offers += 1);
        let device = self.find(Kind::Device).unwrap();
        self.tell(device, 0, &[offer]);
        for kind in kinds {
            self.tell(offer, 0, &text(kind));
        }
        offer
    }

    /// The same as what there is on the clipboard.
    fn offer(&mut self, kinds: &[&str], what: Offered) {
        let offer = self.introduce(kinds, what);
        let device = self.find(Kind::Device).unwrap();
        self.tell(device, 5, &[offer]);
    }

    /// The client's own text is on the clipboard no longer.
    fn cancel(&mut self) {
        if let Some(source) = self.copied.take() {
            self.tell(source, 2, &[]);
        }
    }

    /// Says what others do with the clipboard.
    fn say_of_texts(&mut self, what: Say) {
        let Some(device) = self.find(Kind::Device) else { return };
        match what {
            Say::Offer(kinds, bytes) => {
                self.cancel();
                self.offer(kinds, Offered::Text(bytes));
            }
            Say::Nothing => {
                self.cancel();
                self.tell(device, 5, &[0]);
            }
            Say::Fetch(kind) | Say::Ignore(kind) => {
                let source = self.copied.expect("a text of the client's");
                let (mut reader, writer) = std::io::pipe().unwrap();
                self.tell_with(source, 1, &text(kind), &File::from(OwnedFd::from(writer)));
                if matches!(what, Say::Ignore(_)) {
                    self.unread.push(reader);
                    return;
                }
                let seen = Arc::clone(&self.seen);
                // Until the client has closed its end.
                std::thread::spawn(move || {
                    let mut all = Vec::new();
                    reader.read_to_end(&mut all).unwrap();
                    seen.lock().unwrap().given.push((kind.to_owned(), all));
                });
            }
            Say::Gone => self.unread.clear(),
            Say::Drag(true) => {
                let offer = self.introduce(&["text/plain;charset=utf-8"], Offered::Text(b"dragged"));
                let (serial, surface) = (self.serial, self.main.unwrap_or(0));
                self.tell(device, 1, &[serial, surface, fixed(3.0), fixed(4.0), offer]);
                self.tell(device, 3, &[7, fixed(5.0), fixed(6.0)]);
            }
            Say::Drag(false) => self.tell(device, 2, &[]),
            _ => {}
        }
    }

    /// Says what the input method does, of which a client hears that has the keyboard.
    fn say_of_writing(&mut self, what: Say, surface: u32) {
        let Some(method) = self.find(Kind::Method) else { return };
        let optional = |own: Option<&str>| own.map_or_else(|| vec![0], text);
        match what {
            Say::Focus(has) => {
                self.writes = has;
                self.tell(method, u32::from(!has), &[surface]);
                self.see(|seen| seen.writes_at = None);
            }
            Say::Elsewhere(surface) => self.tell(method, 0, &[surface]),
            Say::Compose(ended, own, place, unheard) => {
                let words = [optional(own), place.map(i32::cast_unsigned).to_vec()].concat();
                self.tell(method, 2, &words);
                self.tell(method, 3, &optional(ended));
                // Nobody has said what there is about the cursor, so that nothing of that can go.
                self.tell(method, 4, &[0, 0]);
                let count = self.seen.lock().unwrap().words - unheard;
                self.tell(method, 5, &[count]);
            }
            _ => {}
        }
    }

    /// Takes over what the client has asked for of its surface.
    fn commit(&mut self) {
        let asked = std::mem::take(&mut self.callbacks[0]);
        self.callbacks[1].extend(asked);
        let sides = self.sides.iter().map(|own| own.kept.clone()).collect();
        self.see(|seen| {
            seen.shown.commits += 1;
            seen.sides = sides;
        });
        let Some(buffer) = self.pending.take() else {
            if self.seen.lock().unwrap().acknowledged.is_empty() && self.find(Kind::Top).is_some() {
                self.say(Say::Configure(0, 0));
            }
            return;
        };
        if self.find(Kind::Top).is_some() && self.seen.lock().unwrap().acknowledged.is_empty() {
            self.see(|seen| seen.wrong.push("a picture before the first word".into()));
        }
        // Until it is told otherwise, the client leaves the one before as it is.
        if let Some(before) = self.held
            && self.pictures[&before].read().0 != self.seen.lock().unwrap().shown.pixels
        {
            self.see(|seen| seen.wrong.push("a picture has changed as it was shown".into()));
        }
        let picture = self.pictures[&buffer].clone();
        let ((pixels, size), changed) = (picture.read(), std::mem::take(&mut self.damage));
        self.see(|seen| {
            seen.shown.take(pixels, size, changed);
            seen.shown.format = picture.format;
        });
        // The one before is the client's again.
        if let Some(before) = self.held.replace(buffer).filter(|before| *before != buffer) {
            match &mut self.kept {
                Some(kept) => kept.push(before),
                None => self.give_back(before),
            }
        }
    }

    /// A surface beside the window's, by its number.
    fn side(&mut self, surface: u32) -> Option<&mut Own> {
        self.sides.iter_mut().find(|own| own.surface == surface)
    }

    fn give_back(&mut self, buffer: u32) {
        if self.objects.contains_key(&buffer) {
            self.tell(buffer, 0, &[]);
        }
    }

    /// Says what its user or its desktop does.
    fn say(&mut self, what: Say) {
        self.serial += 1;
        let serial = self.serial;
        let time = 7;
        let pointer = self.find(Kind::Pointer);
        let surface = self.main.unwrap_or(0);
        if let Say::Button(_, true) = what {
            self.pressed.push(serial);
        }
        if matches!(what, Say::Button(..) | Say::Key(..)) {
            self.acted = serial;
        }
        let sides: Vec<u32> = self.sides.iter().map(|own| own.surface).collect();
        let mut point = |event: u32, words: &[u32]| {
            if let Some(pointer) = pointer {
                self.tell(pointer, event, words);
            }
        };
        let both = |x: f64, y: f64| [fixed(x), fixed(y)];
        match what {
            Say::Enter(x, y) => {
                let [x, y] = both(x, y);
                point(0, &[serial, surface, x, y]);
                point(5, &[]);
            }
            Say::EnterSide(which, x, y) => {
                let [x, y] = both(x, y);
                point(0, &[serial, sides[which], x, y]);
                point(5, &[]);
            }
            Say::Leave => point(1, &[serial, surface]),
            Say::Move(x, y) => {
                let [x, y] = both(x, y);
                point(2, &[time, x, y]);
                point(5, &[]);
            }
            Say::Button(number, down) => {
                point(3, &[serial, time, number, u32::from(down)]);
                point(5, &[]);
            }
            Say::Wheel(down, right) => {
                for (axis, notches) in [(0, down), (1, right)] {
                    if notches != 0 {
                        point(9, &[axis, (120 * notches).cast_unsigned()]);
                        point(4, &[time, axis, fixed(10.0 * f64::from(notches))]);
                    }
                }
                point(5, &[]);
            }
            Say::Fingers(length) => {
                point(6, &[1]);
                point(4, &[time, 0, fixed(length)]);
                point(5, &[]);
                // An end of it, which is no turn.
                point(7, &[time, 0]);
                point(5, &[]);
            }
            Say::Configure(wide, high) => {
                if let (Some(top), Some(role)) = (self.find(Kind::Top), self.find(Kind::Role)) {
                    self.tell(top, 0, &[wide.cast_unsigned(), high.cast_unsigned(), 0]);
                    self.tell(role, 0, &[serial]);
                }
            }
            Say::Scale(parts) => {
                self.find(Kind::Fraction)
                    .into_iter()
                    .for_each(|object| self.tell(object, 0, &[parts]));
            }
            Say::WholeScale(scale) => self.tell(surface, 2, &[scale.cast_unsigned()]),
            Say::Ping(serial) => {
                self.find(Kind::Base)
                    .into_iter()
                    .for_each(|object| self.tell(object, 0, &[serial]));
            }

            Say::Seat(has) => {
                self.find(Kind::Seat)
                    .into_iter()
                    .for_each(|object| self.tell(object, 0, &[has]));
            }
            Say::Close => self
                .find(Kind::Top)
                .into_iter()
                .for_each(|object| self.tell(object, 1, &[])),
            Say::Decorated(mode) => {
                let decoration = self.find(Kind::Decoration).unwrap_or(0);
                self.tell(decoration, 0, &[mode]);
                self.say(Say::Configure(0, 0));
            }
            Say::Keep(keeps) => {
                let kept = std::mem::replace(&mut self.kept, keeps.then(Vec::new));
                kept.into_iter().flatten().for_each(|buffer| self.give_back(buffer));
            }
            Say::Orphan => {
                let imported = self.find(Kind::Imported).unwrap_or(0);
                self.tell(imported, 0, &[]);
            }
            _ => {
                self.say_of_texts(what);
                self.say_of_keys(what, surface);
                self.say_of_writing(what, surface);
            }
        }
    }

    /// The same of the keyboard.
    fn say_of_keys(&mut self, what: Say, surface: u32) {
        let Some(keyboard) = self.find(Kind::Keyboard) else {
            return;
        };
        let serial = self.serial;
        match what {
            Say::Modifiers(pressed) => self.tell(keyboard, 4, &[serial, pressed, 0, 0, 0]),
            Say::Held([pressed, latched, locked, group]) => {
                self.tell(keyboard, 4, &[serial, pressed, latched, locked, group]);
            }
            Say::Map(form, text) => {
                let size = u32::try_from(text.len() + 1).unwrap();
                let file = keptone_sys::shared::file(c"map", u64::from(size)).unwrap();
                file.write_all_at(text.as_bytes(), 0).unwrap();
                self.tell_with(keyboard, 0, &[form, size], &file);
            }
            // With no key that is held already.
            Say::Focus(true) => self.tell(keyboard, 1, &[serial, surface, 0]),
            Say::Focus(false) => self.tell(keyboard, 2, &[serial, surface]),
            Say::Elsewhere(surface) => self.tell(keyboard, 1, &[serial, surface, 0]),
            Say::Key(key, is_down) => self.tell(keyboard, 3, &[serial, 7, key, u32::from(is_down)]),
            Say::Repeat(rate, delay) => self.tell(keyboard, 5, &[rate, delay].map(i32::cast_unsigned)),
            _ => {}
        }
    }
}

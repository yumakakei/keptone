// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The session's bus, of which Keptone asks two things: whether the user would have everything dark or light, by the
//! desktop's portal (`org.freedesktop.portal.Settings`, \[PORTAL-SETTINGS\]), which says so again whenever that changes; and
//! the user's input method for a window on X11 (`method`).
//!
//! What goes over the bus is written and read here (D-Bus's messages, \[DBUS\]), as far as this takes it. The reader
//! ([`read`]) is total: any bytes are a message, the beginning of one, or none, for which nothing is taken for granted of how
//! long anything is.

pub(crate) mod method;

use crate::Composition;
use std::borrow::Cow;
use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::ops::Range;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long whoever asks waits for the first answer at the most. A later one is heard as it comes.
const PATIENCE: Duration = Duration::from_millis(100);

/// The longest message that there may be \[DBUS\].
const LONGEST: usize = 1 << 27;

/// How many values that have others a message may have within one another \[DBUS\].
const DEEPEST: u8 = 64;

/// Where the portal has it.
const PORTAL: [&str; 3] = [
    "org.freedesktop.portal.Desktop",
    "/org/freedesktop/portal/desktop",
    "org.freedesktop.portal.Settings",
];
const KEY: [&str; 2] = ["org.freedesktop.appearance", "color-scheme"];

/// The numbers of the calls that ask for it: by the newer one of its two functions and by the older one, of which a portal
/// may have either.
const ASKED: [u32; 2] = [3, 4];

/// What a message says, as far as anybody here listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// Whether everything is to be dark, none where the user has no preference: as the answer to a call of a number, or by
    /// itself.
    Dark(Option<bool>, Option<u32>),
    /// That the call of a number has failed.
    Refused(u32),
    /// That one has been done, of which nothing comes.
    Done(u32),
    /// The path of something that the call of a number has asked for.
    Given(u32, String),
    /// Whether an input method has made anything of the key of which the call of a number has told it.
    Taken(u32, bool),
    /// A text that it has ended.
    Ended(String),
    /// What is being written from now on, and whether that is to be seen.
    Composed(Composition, bool),
    /// Whether what is being written is to be seen from now on.
    Shown(bool),
    /// A key that the window is to hear of: its symbol, its number, or 0, and the keys that are held.
    Forwarded([u32; 3]),
    /// Something else.
    Else,
}

/// What bytes begin with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whole {
    /// A message of so many bytes.
    Message(usize, Said),
    /// The beginning of one.
    Part,
    /// Nothing that the bus says.
    None,
}

/// The bytes of a message, by the order of whoever has sent it.
#[derive(Debug, Clone, Copy)]
struct Bytes<'t> {
    of: &'t [u8],
    at: usize,
    is_big: bool,
}

impl<'t> Bytes<'t> {
    fn take(&mut self, count: usize) -> Option<&'t [u8]> {
        let own = self.of.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(own)
    }

    /// Goes on to the next place whose number so many divide.
    fn align(&mut self, by: usize) -> Option<()> {
        let next = self.at.checked_next_multiple_of(by)?;
        self.take(next - self.at).map(|_| ())
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn number(&mut self) -> Option<u32> {
        self.align(4)?;
        let own = self.take(4)?.try_into().ok()?;
        Some(if self.is_big {
            u32::from_be_bytes(own)
        } else {
            u32::from_le_bytes(own)
        })
    }

    /// A text, or a path.
    fn text(&mut self) -> Option<&'t [u8]> {
        let count = usize::try_from(self.number()?).ok()?;
        let own = self.take(count)?;
        (self.byte()? == 0).then_some(own)
    }

    /// The types of what comes next.
    fn types(&mut self) -> Option<&'t [u8]> {
        let count = usize::from(self.byte()?);
        let own = self.take(count)?;
        (self.byte()? == 0).then_some(own)
    }

    /// Passes over a value of one type, which has others within one another to one less than a depth.
    fn pass(&mut self, types: &[u8], depth: u8) -> Option<()> {
        let depth = depth.checked_sub(1)?;
        let (first, rest) = types.split_first()?;
        let size = |own: u8| match own {
            b'n' | b'q' => 2,
            b'b' | b'i' | b'u' | b'h' | b's' | b'o' | b'a' => 4,
            b'x' | b't' | b'd' | b'(' | b'{' => 8,
            _ => 1,
        };
        match first {
            b'y' | b'n' | b'q' | b'b' | b'i' | b'u' | b'h' | b'x' | b't' | b'd' if rest.is_empty() => {
                self.align(size(*first))?;
                self.take(size(*first)).map(|_| ())
            }
            b's' | b'o' if rest.is_empty() => self.text().map(|_| ()),
            b'g' if rest.is_empty() => self.types().map(|_| ()),
            b'v' if rest.is_empty() => {
                let own = self.types()?;
                self.pass(own, depth)
            }
            b'a' => {
                let count = usize::try_from(self.number()?).ok()?;
                self.align(size(*rest.first()?))?;
                self.take(count).map(|_| ())
            }
            b'(' | b'{' => {
                self.align(8)?;
                let mut rest = rest.strip_suffix(b")").or_else(|| rest.strip_suffix(b"}"))?;
                while !rest.is_empty() {
                    let (one, others) = first_of(rest)?;
                    self.pass(one, depth)?;
                    rest = others;
                }
                Some(())
            }
            _ => None,
        }
    }

    /// The number of a preference, within whatever says its type itself: the older function has that twice.
    fn preference(mut self) -> Option<u32> {
        loop {
            match self.types()? {
                b"v" => {}
                b"u" => return self.number(),
                _ => return None,
            }
        }
    }

    /// The beginning of one of the objects of `IBus`, which says its types itself: its name, which those tell as well, and what it
    /// has beside the rest, none of which anybody looks at.
    fn object(&mut self, types: &[u8]) -> Option<()> {
        (self.types()? == types).then_some(())?;
        self.align(8)?;
        self.text()?;
        self.pass(b"a{sv}", DEEPEST)
    }

    /// A text of an input method's: its signs, and for which of them the user is choosing others, where that is so.
    fn method_text(&mut self) -> Option<(String, Option<Range<usize>>)> {
        /// What an input method gives the part that is chosen, among the looks of the parts (`IBusAttrType`): a ground, or
        /// the word that it is the one.
        const GROUND: u32 = 3;
        const IS_CHOSEN: [u32; 2] = [4, 2];
        self.object(b"(sa{sv}sv)")?;
        let text = String::from_utf8_lossy(self.text()?).into_owned();
        self.object(b"(sa{sv}av)")?;
        let count = usize::try_from(self.number()?).ok()?;
        let end = self.at.checked_add(count)?;
        let mut chosen: Option<Range<usize>> = None;
        while self.at < end {
            self.object(b"(sa{sv}uuuu)")?;
            let [kind, value, from, to] = [self.number()?, self.number()?, self.number()?, self.number()?];
            if kind == GROUND || [kind, value] == IS_CHOSEN {
                let [from, to] = [from, to].map(|own| usize::try_from(own).unwrap_or(usize::MAX));
                let all = chosen.map_or(from..to, |own| own.start.min(from)..own.end.max(to));
                chosen = Some(all);
            }
        }
        let signs = text.chars().count();
        let chosen = chosen.map(|own| own.start.min(signs)..own.end.min(signs));
        Some((text, chosen.filter(|own| !own.is_empty())))
    }

    /// What is being written by it, with its cursor before the sign of a number, and whether that is to be seen.
    fn composition(&mut self) -> Option<(Composition, bool)> {
        let (text, chosen) = self.method_text()?;
        let cursor = usize::try_from(self.number()?)
            .unwrap_or(usize::MAX)
            .min(text.chars().count());
        let at = (!text.is_empty()).then(|| chosen.unwrap_or(cursor..cursor));
        Some((Composition { text, at }, self.number()? != 0))
    }
}

/// The first whole type of some, and the others.
fn first_of(types: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut open = 0u8;
    for (place, own) in types.iter().enumerate() {
        match own {
            b'(' | b'{' => open = open.checked_add(1)?,
            b')' | b'}' => open = open.checked_sub(1)?,
            _ => {}
        }
        // An array is one with what it has.
        if open == 0 && *own != b'a' {
            return types.split_at_checked(place + 1);
        }
    }
    None
}

/// Whether everything is to be dark by the number of a preference. Those that there may be one day are to be taken for none
/// as well.
const fn is_dark_by(preference: u32) -> Option<bool> {
    match preference {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Reads the first message of some bytes.
#[must_use]
pub fn read(bytes: &[u8]) -> Whole {
    let Some(first) = bytes.first() else {
        return Whole::Part;
    };
    if !b"lB".contains(first) {
        return Whole::None;
    }
    let mut own = Bytes {
        of: bytes,
        at: 4,
        is_big: *first == b'B',
    };
    let lengths = [own.number(), own.number(), own.number()];
    let [Some(body), Some(_), Some(fields)] = lengths.map(|own| own.and_then(|own| usize::try_from(own).ok())) else {
        return Whole::Part;
    };
    let begin = own.at.saturating_add(fields).checked_next_multiple_of(8);
    let Some((begin, end)) = begin.and_then(|begin| Some((begin, begin.checked_add(body)?))) else {
        return Whole::None;
    };
    if end > LONGEST {
        return Whole::None;
    }
    let Some(whole) = bytes.get(..end) else {
        return Whole::Part;
    };
    own.of = &whole[..own.at + fields];
    let body = Bytes {
        of: whole,
        at: begin,
        ..own
    };
    Whole::Message(end, said(own, body).unwrap_or(Said::Else))
}

/// What a message says, by its fields and what it brings.
fn said(mut fields: Bytes<'_>, mut body: Bytes<'_>) -> Option<Said> {
    let kind = *fields.of.get(1)?;
    let (mut member, mut answers, mut types): (&[u8], Option<u32>, &[u8]) = (&[], None, &[]);
    while fields.at < fields.of.len() {
        fields.align(8)?;
        let field = fields.byte()?;
        match (field, fields.types()?) {
            (5, b"u") => answers = Some(fields.number()?),
            (8, b"g") => types = fields.types()?,
            (3, b"s") => member = fields.text()?,
            // Whoever does not know a field is to pass over it.
            (_, own) => fields.pass(own, DEEPEST + 1)?,
        }
    }
    match (kind, types) {
        // An answer.
        (2, b"v") => Some(Said::Dark(is_dark_by(body.preference()?), Some(answers?))),
        (2, b"") => Some(Said::Done(answers?)),
        (2, b"o") => Some(Said::Given(answers?, String::from_utf8(body.text()?.to_vec()).ok()?)),
        (2, b"b") => Some(Said::Taken(answers?, body.number()? != 0)),
        // An error.
        (3, _) => Some(Said::Refused(answers?)),
        // The portal's own word that something has changed.
        (4, b"ssv") if member == b"SettingChanged" => {
            let key = [body.text()?, body.text()?];
            (key == KEY.map(str::as_bytes)).then_some(())?;
            Some(Said::Dark(is_dark_by(body.preference()?), None))
        }
        // An input method's.
        (4, b"v") if member == b"CommitText" => Some(Said::Ended(body.method_text()?.0)),
        (4, b"vub") if member == b"UpdatePreeditText" => {
            let (composition, is_seen) = body.composition()?;
            Some(Said::Composed(composition, is_seen))
        }
        (4, b"") if member == b"ShowPreeditText" => Some(Said::Shown(true)),
        (4, b"") if member == b"HidePreeditText" => Some(Said::Shown(false)),
        (4, b"uuu") if member == b"ForwardKeyEvent" => {
            Some(Said::Forwarded([body.number()?, body.number()?, body.number()?]))
        }
        _ => None,
    }
}

/// What goes with a call.
#[derive(Debug, Clone, Copy)]
enum Word<'t> {
    Text(&'t str),
    Number(u32),
    Whole(i32),
}

/// Writes a call of a function of somebody's on the bus.
fn call(number: u32, [name, path, interface]: [&str; 3], function: &str, words: &[Word<'_>]) -> Vec<u8> {
    let count = |own: &[u8]| u32::try_from(own.len()).unwrap_or(u32::MAX).to_le_bytes();
    let align = |own: &mut Vec<u8>, by: usize| own.resize(own.len().next_multiple_of(by), 0);
    let text = |own: &mut Vec<u8>, text: &str| {
        align(own, 4);
        own.extend(count(text.as_bytes()));
        own.extend(text.bytes().chain([0]));
    };
    let mut body = Vec::new();
    for word in words {
        align(&mut body, 4);
        match word {
            Word::Text(own) => text(&mut body, own),
            Word::Number(own) => body.extend(own.to_le_bytes()),
            Word::Whole(own) => body.extend(own.to_le_bytes()),
        }
    }
    // By the sender's order of bytes, a call, for which an answer is expected, of the first version.
    let mut whole = vec![b'l', 1, 0, 1];
    whole.extend(count(&body));
    whole.extend(number.to_le_bytes());
    // Where the fields begin, after how long they are.
    let begin = whole.len() + 4;
    whole.extend([0; 4]);
    for (field, kind, own) in [
        (1, b'o', path),
        (6, b's', name),
        (2, b's', interface),
        (3, b's', function),
    ] {
        align(&mut whole, 8);
        whole.extend([field, 1, kind, 0]);
        text(&mut whole, own);
    }
    if !words.is_empty() {
        align(&mut whole, 8);
        whole.extend([8, 1, b'g', 0, u8::try_from(words.len()).unwrap_or(u8::MAX)]);
        let types = words.iter().map(|word| match word {
            Word::Text(_) => b's',
            Word::Number(_) => b'u',
            Word::Whole(_) => b'i',
        });
        whole.extend(types.chain([0]));
    }
    let fields = count(&whole[begin..]);
    whole[begin - 4..begin].copy_from_slice(&fields);
    align(&mut whole, 8);
    whole.extend(body);
    whole
}

/// The bus itself, and what it is told before anything else: who it is that comes, by the socket itself.
const BUS: [&str; 3] = ["org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"];
const COMES: &[u8] = b"\0AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n";

/// Everything that is said to the bus by who asks for a preference: who it is, and that it would hear of each change and of
/// what there is now.
fn greeting() -> Vec<u8> {
    let [name, path, interface] = PORTAL;
    let of = format!(
        "type='signal',sender='{name}',path='{path}',interface='{interface}',member='SettingChanged',arg0='{}'",
        KEY[0]
    );
    let (key, mut own) = (KEY.map(Word::Text), COMES.to_vec());
    own.extend(call(1, BUS, "Hello", &[]));
    own.extend(call(2, BUS, "AddMatch", &[Word::Text(&of)]));
    own.extend(call(ASKED[0], PORTAL, "ReadOne", &key));
    own.extend(call(ASKED[1], PORTAL, "Read", &key));
    own
}

/// The places at which a bus's address says that it is, one rather than the next, of those on this system.
fn places(address: &str) -> Vec<SocketAddr> {
    let place = |own: &str| {
        let (key, value) = own.split_once('=')?;
        let value = plain(value)?;
        match key {
            "path" => SocketAddr::from_pathname(PathBuf::from(OsString::from_vec(value.into_owned()))).ok(),
            "abstract" => SocketAddr::from_abstract_name(value).ok(),
            _ => None,
        }
    };
    let every = address.split(';').filter_map(|own| own.strip_prefix("unix:"));
    every.filter_map(|own| own.split(',').find_map(place)).collect()
}

/// The bytes that an address means, where some are written by their numbers.
fn plain(text: &str) -> Option<Cow<'_, [u8]>> {
    if !text.contains('%') {
        return Some(text.as_bytes().into());
    }
    let mut parts = text.split('%');
    let mut own = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (number, rest) = part.split_at_checked(2)?;
        own.push(u8::from_str_radix(number, 16).ok()?);
        own.extend(rest.bytes());
    }
    Some(own.into())
}

/// Where the session's bus is, by the names of an environment.
fn address(environment: impl Fn(&str) -> Option<String>) -> Option<String> {
    let says = |name: &str| environment(name).filter(|value| !value.is_empty());
    says("DBUS_SESSION_BUS_ADDRESS").or_else(|| says("XDG_RUNTIME_DIR").map(|folder| format!("unix:path={folder}/bus")))
}

/// What a bus says to whoever has greeted it, from its first byte on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Talk {
    /// What has come and is no whole message yet.
    came: Vec<u8>,
    /// Whether it has let Keptone in, which it says by a line of text before the first message.
    is_in: bool,
}

impl Talk {
    /// Hears the next bytes, and adds what they say; false where that is nothing that a bus says, after which there is
    /// nothing to be heard of it.
    #[must_use]
    pub fn hear(&mut self, bytes: &[u8], heard: &mut Vec<Said>) -> bool {
        self.came.extend(bytes);
        while !self.is_in {
            let Some(end) = self.came.windows(2).position(|two| two == b"\r\n") else {
                return self.came.len() < LONGEST;
            };
            let line: Vec<u8> = self.came.drain(..end + 2).collect();
            self.is_in = line.starts_with(b"OK ");
            if !self.is_in && !line.starts_with(b"DATA") {
                return false;
            }
        }
        let mut from = 0;
        let is_one = loop {
            match read(&self.came[from..]) {
                Whole::Message(count, said) => {
                    from += count;
                    heard.push(said);
                }
                Whole::Part => break true,
                Whole::None => break false,
            }
        };
        self.came.drain(..from);
        is_one
    }
}

/// A connection to a session's bus, for which nobody waits: what it has no room for goes to it later.
#[derive(Debug)]
struct Line {
    stream: UnixStream,
    talk: Talk,
    /// What is still to be said, and how many calls there have been.
    going: Vec<u8>,
    calls: u32,
}

impl Line {
    /// One to the bus of an address, where there is one.
    fn new(address: &str) -> Option<Self> {
        let connect = |place: &SocketAddr| UnixStream::connect_addr(place).ok();
        let stream = places(address).iter().find_map(connect)?;
        stream.set_nonblocking(true).ok()?;
        let mut own = Self {
            stream,
            talk: Talk::default(),
            going: COMES.to_vec(),
            calls: 0,
        };
        own.call(BUS, "Hello", &[]);
        Some(own)
    }

    /// Calls a function, and says by which number that will be answered.
    fn call(&mut self, of: [&str; 3], function: &str, words: &[Word<'_>]) -> u32 {
        // No call has 0.
        self.calls = self.calls.checked_add(1).unwrap_or(1);
        self.going.extend(call(self.calls, of, function, words));
        self.calls
    }

    /// Says what there is room for, and adds what has come; false where the bus has gone, or says what nobody can read.
    fn go_on(&mut self, heard: &mut Vec<Said>) -> bool {
        while !self.going.is_empty() {
            match self.stream.write(&self.going) {
                Ok(count @ 1..) => drop(self.going.drain(..count)),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Ok(_) | Err(_) => return false,
            }
        }
        let mut some = [0; 4096];
        loop {
            match self.stream.read(&mut some) {
                Ok(count @ 1..) => {
                    if !self.talk.hear(&some[..count], heard) {
                        return false;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return true,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Ok(_) | Err(_) => return false,
            }
        }
    }
}

/// Whether the desktop would have everything dark or light, for as long as somebody asks.
#[derive(Debug, Default)]
pub struct Shade {
    /// The bus, as long as it is there.
    stream: Option<UnixStream>,
    talk: Talk,
    /// How many of the calls have failed.
    refused: usize,
    /// What the desktop has said last, and whether that was anything.
    is_dark: Option<bool>,
    has_said: bool,
}

impl Shade {
    /// By the session's bus, waiting for its word for a tenth of a second at the most.
    #[must_use]
    pub fn new() -> Self {
        address(|name| std::env::var(name).ok()).map_or_else(Self::default, |address| Self::on(&address))
    }

    /// The same by the bus of an address.
    #[must_use]
    pub fn on(address: &str) -> Self {
        let connect = |place: &SocketAddr| UnixStream::connect_addr(place).ok();
        let mut own = Self {
            stream: places(address).iter().find_map(connect),
            ..Self::default()
        };
        let until = Instant::now() + PATIENCE;
        let greet = |stream: &UnixStream| {
            stream.set_write_timeout(Some(PATIENCE))?;
            (&*stream).write_all(&greeting())
        };
        if own.stream.as_ref().is_some_and(|stream| greet(stream).is_err()) {
            own.stream = None;
        }
        while !own.is_answered() {
            let left = until.saturating_duration_since(Instant::now());
            let Some(stream) = own.stream.as_ref().filter(|_| !left.is_zero()) else {
                break;
            };
            if stream.set_read_timeout(Some(left)).is_err() {
                break;
            }
            own.hear(false);
        }
        if own
            .stream
            .as_ref()
            .is_some_and(|stream| stream.set_nonblocking(true).is_err())
        {
            own.stream = None;
        }
        own
    }

    /// Whether everything is to be dark, as the desktop has said last: none where the user has no preference, or where
    /// nobody says any.
    pub fn is_dark(&mut self) -> Option<bool> {
        self.hear(true);
        self.is_dark
    }

    /// Whether there is an answer, or none will come.
    const fn is_answered(&self) -> bool {
        self.has_said || self.refused >= ASKED.len()
    }

    /// Takes what the bus has said.
    fn note(&mut self, heard: Vec<Said>) {
        for said in heard {
            match said {
                // The first answer is as good as the second.
                Said::Dark(is_dark, answers) if answers.is_none_or(|own| ASKED.contains(&own)) => {
                    (self.is_dark, self.has_said) = (is_dark, true);
                }
                Said::Refused(own) if ASKED.contains(&own) => self.refused += 1,
                _ => {}
            }
        }
    }

    /// What there is to be read of the bus, for whoever waits.
    pub(crate) fn file(&self) -> Option<BorrowedFd<'_>> {
        self.stream.as_ref().map(AsFd::as_fd)
    }

    /// Takes what has come: all of it, or what comes next.
    fn hear(&mut self, all: bool) {
        let mut some = [0; 4096];
        while let Some(stream) = &mut self.stream {
            match stream.read(&mut some) {
                Ok(count @ 1..) => {
                    let mut heard = Vec::new();
                    if !self.talk.hear(&some[..count], &mut heard) {
                        self.stream = None;
                    }
                    self.note(heard);
                }
                Err(error) if [ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&error.kind()) => return,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                // It has gone, and what it has said last holds.
                Ok(_) | Err(_) => self.stream = None,
            }
            if !all {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ASKED, KEY, PORTAL, Said, Shade, Talk, Whole, Word, address, call, greeting, places, plain, read};
    use crate::Composition;
    use std::io::Write;
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener};

    /// A message of a kind, whose fields and body are these, by either order of bytes.
    fn message(kind: u8, fields: &[(u8, Field<'_>)], types: &str, body: &[Item<'_>], is_big: bool) -> Vec<u8> {
        let number = |own: usize| {
            let own = u32::try_from(own).unwrap();
            if is_big { own.to_be_bytes() } else { own.to_le_bytes() }
        };
        let align = |own: &mut Vec<u8>, by: usize| own.resize(own.len().next_multiple_of(by), 0);
        let text = |own: &mut Vec<u8>, text: &str| {
            align(own, 4);
            own.extend(number(text.len()));
            own.extend(text.bytes().chain([0]));
        };
        let mut rest = Vec::new();
        for item in body {
            match item {
                Item::Text(own) => text(&mut rest, own),
                Item::Number(own) => {
                    align(&mut rest, 4);
                    rest.extend(number(*own));
                }
                Item::Types(own) => {
                    rest.push(u8::try_from(own.len()).unwrap());
                    rest.extend(own.bytes().chain([0]));
                }
                Item::Bytes(own) => rest.extend(*own),
            }
        }
        let mut whole = vec![if is_big { b'B' } else { b'l' }, kind, 1, 1];
        whole.extend(number(rest.len()));
        whole.extend(number(77));
        whole.extend([0; 4]);
        let types = [(8, Field::Types(types))];
        for (code, field) in fields.iter().chain(&types) {
            align(&mut whole, 8);
            whole.push(*code);
            match field {
                Field::Text(own) => {
                    whole.extend([1, b's', 0]);
                    text(&mut whole, own);
                }
                Field::Number(own) => {
                    whole.extend([1, b'u', 0]);
                    whole.extend(number(*own));
                }
                Field::Types(own) => {
                    whole.extend([1, b'g', 0, u8::try_from(own.len()).unwrap()]);
                    whole.extend(own.bytes().chain([0]));
                }
                Field::Some(own) => {
                    whole.push(u8::try_from(own.len()).unwrap());
                    whole.extend(own.bytes().chain([0]));
                    assert_eq!(lay(&mut whole, own.as_bytes()), b"");
                }
                Field::Within(own) => {
                    whole.extend([1, b'v', 0]);
                    whole.extend(*own);
                }
            }
        }
        let long = number(whole.len() - 16);
        whole[12..16].copy_from_slice(&long);
        align(&mut whole, 8);
        whole.extend(rest);
        whole
    }

    enum Field<'t> {
        Text(&'t str),
        Number(usize),
        Types(&'t str),
        /// Some value of these types.
        Some(&'t str),
        /// One that says its types itself, by its bytes.
        Within(&'t [u8]),
    }

    #[derive(Clone, Copy)]
    enum Item<'t> {
        Text(&'t str),
        Number(usize),
        Types(&'t str),
        Bytes(&'t [u8]),
    }

    /// A text of an input method's, with the looks of some of its parts: of each what it is, a value, and from which sign on
    /// it is so up to which.
    fn method_text(own: &str, looks: &[[u32; 4]], is_big: bool) -> Vec<u8> {
        let number = |own: u32| if is_big { own.to_be_bytes() } else { own.to_le_bytes() };
        let align = |bytes: &mut Vec<u8>, by: usize| bytes.resize(bytes.len().next_multiple_of(by), 0);
        let text = |bytes: &mut Vec<u8>, own: &str| {
            align(bytes, 4);
            bytes.extend(number(u32::try_from(own.len()).unwrap()));
            bytes.extend(own.bytes().chain([0]));
        };
        // Its types, its name, and nothing of what it may have beside the rest.
        let object = |bytes: &mut Vec<u8>, types: &str, name: &str| {
            bytes.push(u8::try_from(types.len()).unwrap());
            bytes.extend(types.bytes().chain([0]));
            align(bytes, 8);
            text(bytes, name);
            align(bytes, 4);
            bytes.extend(number(0));
            align(bytes, 8);
        };
        let mut bytes = Vec::new();
        object(&mut bytes, "(sa{sv}sv)", "IBusText");
        text(&mut bytes, own);
        object(&mut bytes, "(sa{sv}av)", "IBusAttrList");
        align(&mut bytes, 4);
        let begin = bytes.len() + 4;
        bytes.extend(number(0));
        for look in looks {
            object(&mut bytes, "(sa{sv}uuuu)", "IBusAttribute");
            bytes.extend(look.iter().flat_map(|own| number(*own)));
        }
        let count = number(u32::try_from(bytes.len() - begin).unwrap());
        bytes[begin - 4..begin].copy_from_slice(&count);
        bytes
    }

    #[test]
    fn an_input_method_is_heard() {
        let signal = |member, types, body: &[Item<'_>], is_big| {
            let bytes = message(
                4,
                &[(1, Field::Text("/a")), (3, Field::Text(member))],
                types,
                body,
                is_big,
            );
            let Whole::Message(count, said) = read(&bytes) else {
                panic!("no message")
            };
            assert_eq!(count, bytes.len());
            said
        };
        let composed = |text: &str, from, to, is_seen| {
            let (text, at) = (text.to_owned(), Some(from..to));
            Said::Composed(Composition { text, at }, is_seen)
        };
        for is_big in [false, true] {
            let ended = method_text("音色 1", &[], is_big);
            let said = signal("CommitText", "v", &[Item::Bytes(&ended)], is_big);
            assert_eq!(said, Said::Ended("音色 1".to_owned()));
            // A line below the whole, a colour, and a ground, by which the part is told for which the user is choosing.
            let (line, colour) = ([1, 1, 0, 4], [2, 7, 0, 2]);
            for (looks, cursor, from, to) in [
                (&[][..], 4, 4, 4),
                (&[line, colour], 1, 1, 1),
                (&[line, colour, [3, 0, 0, 2]], 0, 0, 2),
                (&[[3, 0, 2, 3], line, [3, 9, 1, 2]], 4, 1, 3),
                // Or by the word for it, and not by the one for the whole.
                (&[[4, 1, 0, 4], [4, 2, 1, 3]], 4, 1, 3),
                (&[[4, 1, 0, 4]], 4, 4, 4),
                // One of nothing is none, and what goes beyond the text ends with it.
                (&[[3, 0, 2, 2]], 3, 3, 3),
                (&[[3, 0, 2, u32::MAX]], 3, 2, 4),
                (&[[3, 0, 9, 12]], 99, 4, 4),
            ] {
                let text = method_text("音色を1", looks, is_big);
                let body = |is_seen| [Item::Bytes(&text), Item::Number(cursor), Item::Number(is_seen)];
                for (number, is_seen) in [(0, false), (1, true)] {
                    let said = signal("UpdatePreeditText", "vub", &body(number), is_big);
                    assert_eq!(said, composed("音色を1", from, to, is_seen), "{looks:?}");
                }
            }
            let nothing = method_text("", &[], is_big);
            let body = [Item::Bytes(&nothing), Item::Number(0), Item::Number(1)];
            let said = signal("UpdatePreeditText", "vub", &body, is_big);
            assert_eq!(said, Said::Composed(Composition::default(), true));
            for (member, is_seen) in [("HidePreeditText", false), ("ShowPreeditText", true)] {
                assert_eq!(signal(member, "", &[], is_big), Said::Shown(is_seen));
            }
            let key = [0xff51, 105, 1 << 30].map(Item::Number);
            let said = signal("ForwardKeyEvent", "uuu", &key, is_big);
            assert_eq!(said, Said::Forwarded([0xff51, 105, 1 << 30]));
            // Something else, or of another form, such as what calls itself by other types, or a list that is longer than all.
            let mut other = ended.clone();
            assert_eq!(other[..12], *b"\x0a(sa{sv}sv)\0");
            other[9] = b'y';
            let mut long = ended.clone();
            let last = long.len() - 4;
            long[last..].copy_from_slice(&if is_big {
                99u32.to_be_bytes()
            } else {
                99u32.to_le_bytes()
            });
            for (member, types, body) in [
                ("UpdateLookupTable", "vb", &[Item::Bytes(&ended), Item::Number(1)][..]),
                ("CommitText", "v", &[Item::Types("s"), Item::Text("a")]),
                ("CommitText", "s", &[Item::Text("a")]),
                ("CommitText", "v", &[Item::Bytes(&other)]),
                ("CommitText", "v", &[Item::Bytes(&long)]),
            ] {
                assert_eq!(signal(member, types, body, is_big), Said::Else, "{member} {types}");
            }
            // And what its calls are answered.
            for (types, body, expected) in [
                ("o", &[Item::Text("/a/b")][..], Said::Given(7, "/a/b".to_owned())),
                ("b", &[Item::Number(1)], Said::Taken(7, true)),
                ("b", &[Item::Number(0)], Said::Taken(7, false)),
                ("", &[], Said::Done(7)),
            ] {
                let bytes = message(2, &[(5, Field::Number(7))], types, body, is_big);
                assert_eq!(read(&bytes), Whole::Message(bytes.len(), expected));
            }
        }
    }

    /// An answer to the call of a number.
    fn answer(own: usize, preference: usize, is_twice: bool, is_big: bool) -> Vec<u8> {
        let fields = [
            (7, Field::Text(":1.9")),
            (5, Field::Number(own)),
            (6, Field::Text(":1.30")),
        ];
        let twice = [Item::Types("v"), Item::Types("u"), Item::Number(preference)];
        message(2, &fields, "v", if is_twice { &twice } else { &twice[1..] }, is_big)
    }

    /// That the call of a number has failed.
    fn failure(own: usize, is_big: bool) -> Vec<u8> {
        let fields = [(4, Field::Text("a.b.Error")), (5, Field::Number(own))];
        message(3, &fields, "", &[], is_big)
    }

    /// The portal's word that something has changed.
    fn change(key: [&str; 2], member: &str, preference: usize, is_big: bool) -> Vec<u8> {
        let fields = [
            (1, Field::Text("/a")),
            (3, Field::Text(member)),
            (2, Field::Text("a.b")),
        ];
        let body = [
            Item::Text(key[0]),
            Item::Text(key[1]),
            Item::Types("u"),
            Item::Number(preference),
        ];
        message(4, &fields, "ssv", &body, is_big)
    }

    #[test]
    fn a_preference_is_read_by_either_function_and_as_it_changes() {
        for is_big in [false, true] {
            for (own, is_dark) in [(0, None), (1, Some(true)), (2, Some(false)), (3, None)] {
                for is_twice in [false, true] {
                    let bytes = answer(3, own, is_twice, is_big);
                    assert_eq!(read(&bytes), Whole::Message(bytes.len(), Said::Dark(is_dark, Some(3))));
                }
                let bytes = change(KEY, "SettingChanged", own, is_big);
                assert_eq!(read(&bytes), Whole::Message(bytes.len(), Said::Dark(is_dark, None)));
            }
            // What is said of something else, by something else, or as something else.
            for bytes in [
                change([KEY[0], "contrast"], "SettingChanged", 1, is_big),
                change(["org.kde.kdeglobals", KEY[1]], "SettingChanged", 1, is_big),
                change(KEY, "Changed", 1, is_big),
                message(
                    2,
                    &[(5, Field::Number(3))],
                    "v",
                    &[Item::Types("s"), Item::Text("dark")],
                    is_big,
                ),
                message(2, &[(5, Field::Number(3))], "s", &[Item::Text("dark")], is_big),
                message(2, &[], "v", &[Item::Types("u"), Item::Number(1)], is_big),
            ] {
                assert_eq!(read(&bytes), Whole::Message(bytes.len(), Said::Else));
            }
            let refused = failure(4, is_big);
            assert_eq!(read(&refused), Whole::Message(refused.len(), Said::Refused(4)));
        }
    }

    /// Lays some value of the first of some types behind what there is, and says what is left of these.
    fn lay<'t>(own: &mut Vec<u8>, types: &'t [u8]) -> &'t [u8] {
        let align = |own: &mut Vec<u8>, by: usize| own.resize(own.len().next_multiple_of(by), 0);
        let (first, mut rest) = types.split_first().unwrap();
        match first {
            b'n' | b'q' => {
                align(own, 2);
                own.extend([7; 2]);
            }
            b'b' | b'i' | b'u' | b'h' => {
                align(own, 4);
                own.extend([7; 4]);
            }
            b'x' | b't' | b'd' => {
                align(own, 8);
                own.extend([7; 8]);
            }
            b's' | b'o' => {
                align(own, 4);
                own.extend([2, 0, 0, 0, b'a', b'b', 0]);
            }
            b'g' => own.extend([1, b'u', 0]),
            b'v' => {
                own.extend(b"\x04(su)\0");
                lay(own, b"(su)");
            }
            b'a' => {
                // Two of them, or three bytes.
                align(own, 4);
                let place = own.len();
                own.extend([0; 4]);
                align(own, if rest[0] == b'(' || rest[0] == b'{' { 8 } else { 1 });
                let begin = own.len();
                lay(own, rest);
                rest = lay(own, rest);
                let long = u32::try_from(own.len() - begin).unwrap();
                own[place..place + 4].copy_from_slice(&long.to_le_bytes());
            }
            b'(' | b'{' => {
                align(own, 8);
                while !b")}".contains(&rest[0]) {
                    rest = lay(own, rest);
                }
                rest = &rest[1..];
            }
            _ => own.push(7),
        }
        rest
    }

    #[test]
    fn a_field_that_nobody_knows_is_passed_over() {
        for types in [
            "y",
            "q",
            "u",
            "d",
            "s",
            "o",
            "g",
            "v",
            "au",
            "ay",
            "aas",
            "a(yv)",
            "(yqd)",
            "a{sv}",
            "((y)aa(ut)x)",
        ] {
            // What comes after it is read.
            let own = message(3, &[(10, Field::Some(types)), (5, Field::Number(4))], "", &[], false);
            assert_eq!(read(&own), Whole::Message(own.len(), Said::Refused(4)), "{types}");
        }
        // What is no whole type has no end that anybody could know, nor what goes on without one.
        for types in ["", "yy", "(y", "y)", "a", "e", "r", "(a)"] {
            let mut own = message(3, &[(10, Field::Types("")), (5, Field::Number(4))], "", &[], false);
            // The place of the list that says the field's own types.
            own.splice(
                17..20,
                [&[u8::try_from(types.len()).unwrap()], types.as_bytes(), &[0]].concat(),
            );
            own.resize(own.len().next_multiple_of(8), 0);
            assert_ne!(read(&own), Whole::Message(own.len(), Said::Refused(4)), "{types}");
        }
        for (deep, said) in [(63, Said::Refused(4)), (64, Said::Else)] {
            let within = [b"\x01v\0".repeat(deep), b"\x01y\0\x07".to_vec()].concat();
            let own = message(
                3,
                &[(10, Field::Within(&within)), (5, Field::Number(4))],
                "",
                &[],
                false,
            );
            assert_eq!(read(&own), Whole::Message(own.len(), said), "{deep}");
        }
    }

    #[test]
    fn a_message_is_read_once_all_of_it_is_there() {
        let mut every = answer(3, 1, true, false);
        let first = every.len();
        for count in 0..first {
            assert_eq!(read(&every[..count]), Whole::Part, "{count}");
        }
        // Whatever comes after it.
        every.extend(change(KEY, "SettingChanged", 2, false));
        assert_eq!(read(&every), Whole::Message(first, Said::Dark(Some(true), Some(3))));
        // One that would be longer than any is none, however little of it is there.
        for (place, long) in [(4, 1 << 27), (4, u32::MAX), (12, 1 << 27), (12, u32::MAX)] {
            let mut own = every[..16].to_vec();
            own[place..place + 4].copy_from_slice(&long.to_le_bytes());
            assert_eq!(read(&own), Whole::None, "{place}, {long}");
        }
        // There may be one of 2^27 bytes, and none of more.
        for (long, whole) in [((1 << 27) - 16, Whole::Part), ((1 << 27) - 15, Whole::None)] {
            let mut own = every[..16].to_vec();
            own[4..8].copy_from_slice(&u32::to_le_bytes(long));
            own[12..].fill(0);
            assert_eq!(read(&own), whole, "{long}");
        }
        assert_eq!(read(b"REJECTED"), Whole::None);
    }

    #[test]
    fn a_talk_takes_the_answers_to_what_has_been_asked() {
        for none in [
            &b"REJECTED EXTERNAL\r\n"[..],
            b"DATA\r\nREJECTED EXTERNAL\r\nOK 12\r\n",
            b"DATA\r\nOK 12\r\nnonsense",
        ] {
            let is_one = Talk::default().hear(none, &mut Vec::new());
            assert!(!is_one, "{:?}", none.escape_ascii().to_string());
        }
        let hear = |shade: &mut Shade, bytes: &[u8]| {
            let mut heard = Vec::new();
            assert!(shade.talk.hear(bytes, &mut heard));
            shade.note(heard);
        };
        let mut shade = Shade::default();
        hear(&mut shade, b"DATA\r\nOK 12\r\n");
        // What another call has come to is nothing here, and one of the two that ask may fail.
        for bytes in [
            answer(7, 1, false, false),
            failure(7, false),
            failure(7, false),
            failure(3, false),
        ] {
            hear(&mut shade, &bytes);
            assert_eq!((shade.is_dark, shade.is_answered()), (None, false));
            // Nothing of it is kept that has been read.
            assert_eq!(shade.talk.came, b"");
        }
        let mut other = Shade {
            talk: shade.talk.clone(),
            refused: shade.refused,
            ..Shade::default()
        };
        hear(&mut other, &failure(4, false));
        assert!(other.is_answered());
        // In pieces, as a stream may bring them, and what is said last holds.
        let every = [answer(4, 1, true, false), change(KEY, "SettingChanged", 2, false)];
        for (whole, is_dark) in every.iter().zip([Some(true), Some(false)]) {
            for piece in whole.chunks(50) {
                hear(&mut shade, piece);
            }
            assert_eq!((shade.is_dark, shade.is_answered()), (is_dark, true));
        }
    }

    #[test]
    fn a_bus_that_says_nonsense_is_heard_no_more() {
        let name = format!("keptone's own bus of {}", std::process::id());
        let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name).unwrap()).unwrap();
        let bus = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let every = [&b"DATA\r\nOK 12\r\n"[..], &answer(3, 1, false, false), b"nonsense"].concat();
            stream.write_all(&every).unwrap();
            stream
        });
        let mut shade = Shade::on(&format!("unix:abstract={}", name.replace(' ', "%20")));
        let _stream = bus.join().unwrap();
        // What it has said before that holds.
        assert_eq!((shade.is_dark(), shade.file().is_none()), (Some(true), true));
    }

    #[test]
    fn what_is_said_to_the_bus_can_be_read() {
        // One of the calls, by its bytes, as [DBUS] has them.
        let own = call(1, PORTAL, "Read", &KEY.map(Word::Text));
        let fields = [
            &b"\x01\x01o\0\x1f\0\0\0/org/freedesktop/portal/desktop\0"[..],
            b"\x06\x01s\0\x1e\0\0\0org.freedesktop.portal.Desktop\0",
            b"\x02\x01s\0\x1f\0\0\0org.freedesktop.portal.Settings\0",
            b"\x03\x01s\0\x04\0\0\0Read\0",
            b"\x08\x01g\0\x02ss\0",
        ];
        assert!(own.starts_with(b"l\x01\0\x01"));
        for field in fields {
            let at = own.windows(field.len()).position(|part| part == field).unwrap();
            assert_eq!(at % 8, 0);
        }
        let body = b"\x1a\0\0\0org.freedesktop.appearance\0\0\x0c\0\0\0color-scheme\0";
        assert!(own.ends_with(body));
        assert_eq!(own[4..8], u32::try_from(body.len()).unwrap().to_le_bytes());
        assert_eq!((own.len() - body.len()) % 8, 0);
        // One call after another, whole.
        let every = greeting();
        let mut rest = &every[every.windows(7).position(|own| own == b"BEGIN\r\n").unwrap() + 7..];
        let mut numbers = Vec::new();
        while let Whole::Message(count, said) = read(rest) {
            assert_eq!(said, Said::Else);
            numbers.push(u32::from_le_bytes(rest[8..12].try_into().unwrap()));
            rest = &rest[count..];
        }
        assert_eq!((rest.len(), numbers), (0, vec![1, 2, ASKED[0], ASKED[1]]));
    }

    #[test]
    fn a_bus_is_where_its_address_says() {
        let path = |path: &str| SocketAddr::from_pathname(path).unwrap();
        let own = |address: &str| places(address).iter().map(|own| format!("{own:?}")).collect::<Vec<_>>();
        let said = |every: &[SocketAddr]| every.iter().map(|own| format!("{own:?}")).collect::<Vec<_>>();
        assert_eq!(own("unix:path=/run/user/1000/bus"), said(&[path("/run/user/1000/bus")]));
        let named = SocketAddr::from_abstract_name(b"/tmp/dbus-1").unwrap();
        let every = "tcp:host=a,port=1;unix:guid=12,abstract=/tmp/dbus%2d1;unix:path=/a%20b,guid=3;unix:dir=/tmp";
        assert_eq!(own(every), said(&[named, path("/a b")]));
        for none in [
            "",
            "unix:",
            "unix:path",
            "unix:path=%4",
            "unix:path=%zz",
            "unix:path=%\u{e9}a",
            "launchd:env=A",
        ] {
            assert_eq!(own(none), Vec::<String>::new(), "{none}");
        }
        assert_eq!(plain("a%25%41b").unwrap(), &b"a%Ab"[..]);
        for (values, expected) in [
            (
                &[
                    ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/a"),
                    ("XDG_RUNTIME_DIR", "/run"),
                ][..],
                Some("unix:path=/a"),
            ),
            (
                &[("DBUS_SESSION_BUS_ADDRESS", ""), ("XDG_RUNTIME_DIR", "/run")],
                Some("unix:path=/run/bus"),
            ),
            (&[("XDG_RUNTIME_DIR", "")], None),
        ] {
            let of = |name: &str| {
                values
                    .iter()
                    .find(|(own, _)| *own == name)
                    .map(|(_, value)| (*value).to_owned())
            };
            assert_eq!(address(of).as_deref(), expected);
        }
    }

    #[test]
    fn nobody_waits_for_a_bus_that_is_not_there() {
        for none in [
            "",
            "unix:path=/nowhere/at all",
            "unix:abstract=keptone's own, that nobody has",
        ] {
            let mut shade = Shade::on(none);
            assert_eq!((shade.is_dark(), shade.file().is_none()), (None, true));
        }
    }
}

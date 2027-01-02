// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A session's bus of the tests' own, on which the desktop's portal says whether everything is to be dark, or an input
//! method writes what its user does (`keptone_platform::bus`): as far as a program of Keptone's asks it.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// How the portal answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Has {
    /// Both functions, the newer one first.
    Both,
    /// The older one alone.
    Older,
    /// Neither, as where there is no portal.
    None,
    /// Nothing at all is ever said.
    Silence,
    /// Not even that Keptone may come in.
    NoWay,
    /// An input method, and no portal.
    Method,
}

/// What has been called on the bus that an input method has: each function, with the numbers that went with it.
pub type Called = Vec<(String, Vec<i32>)>;

/// What the tests have it do.
enum Do {
    /// Says that there is another preference.
    Change(u32),
    /// Says something that is no message.
    Nonsense,
    End,
}

/// The bus, which goes with this.
pub struct Session {
    /// Its address, as the environment of a program has it.
    pub address: String,
    path: PathBuf,
    does: Sender<Do>,
    thread: Option<JoinHandle<()>>,
    /// Whether somebody is there who listens, one after another.
    is_heard: Arc<AtomicBool>,
    called: Arc<Mutex<Called>>,
}

/// A number of four bytes, by the sender's order, which is this machine's.
fn number(own: usize) -> [u8; 4] {
    u32::try_from(own).unwrap().to_le_bytes()
}

fn align(own: &mut Vec<u8>, by: usize) {
    own.resize(own.len().next_multiple_of(by), 0);
}

fn text(own: &mut Vec<u8>, text: &str) {
    align(own, 4);
    own.extend(number(text.len()));
    own.extend(text.bytes().chain([0]));
}

/// A message of a kind, from the call that it answers or by its own name, with a body of these types.
fn message(kind: u8, answers: Option<u32>, member: Option<&str>, types: &str, body: &[u8]) -> Vec<u8> {
    let mut whole = vec![b'l', kind, 1, 1];
    whole.extend(number(body.len()));
    whole.extend(number(9));
    whole.extend([0; 4]);
    if let Some(answers) = answers {
        whole.extend([5, 1, b'u', 0]);
        whole.extend(answers.to_le_bytes());
    }
    for (code, own) in [(7, Some(":1.4")), (3, member)] {
        if let Some(own) = own {
            align(&mut whole, 8);
            whole.extend([code, 1, b's', 0]);
            text(&mut whole, own);
        }
    }
    align(&mut whole, 8);
    whole.extend([8, 1, b'g', 0, u8::try_from(types.len()).unwrap()]);
    whole.extend(types.bytes().chain([0]));
    let fields = number(whole.len() - 16);
    whole[12..16].copy_from_slice(&fields);
    align(&mut whole, 8);
    whole.extend(body);
    whole
}

/// A preference as something that says its type itself, and that within another one of the kind where the older function has
/// it so.
fn preference(own: u32, is_older: bool) -> Vec<u8> {
    let mut body = Vec::new();
    if is_older {
        body.extend([1, b'v', 0]);
    }
    body.extend([1, b'u', 0]);
    align(&mut body, 4);
    body.extend(own.to_le_bytes());
    body
}

/// What the portal says as there is another preference.
fn change(own: u32) -> Vec<u8> {
    let mut body = Vec::new();
    text(&mut body, "org.freedesktop.appearance");
    text(&mut body, "color-scheme");
    body.extend([1, b'u', 0]);
    align(&mut body, 4);
    body.extend(own.to_le_bytes());
    message(4, None, Some("SettingChanged"), "ssv", &body)
}

/// The beginning of an object as `IBus` has them, which says its types itself, without anything beside what it is.
fn object(own: &mut Vec<u8>, types: &str, name: &str) {
    own.push(u8::try_from(types.len()).unwrap());
    own.extend(types.bytes().chain([0]));
    align(own, 8);
    text(own, name);
    align(own, 4);
    own.extend(number(0));
    align(own, 8);
}

/// A text of an input method's, the whole of it with a ground where the user is choosing another one.
fn written(own: &str, is_chosen: bool) -> Vec<u8> {
    let mut body = Vec::new();
    object(&mut body, "(sa{sv}sv)", "IBusText");
    text(&mut body, own);
    object(&mut body, "(sa{sv}av)", "IBusAttrList");
    align(&mut body, 4);
    let begin = body.len() + 4;
    body.extend(number(0));
    if is_chosen {
        object(&mut body, "(sa{sv}uuuu)", "IBusAttribute");
        for own in [3, 0, 0, own.chars().count()] {
            body.extend(number(own));
        }
    }
    let count = number(body.len() - begin);
    body[begin - 4..begin].copy_from_slice(&count);
    body
}

/// What an input method is about to write, whether it says nothing any more, and the last call of which it will say
/// something later.
#[derive(Default)]
struct Writes(String, bool, Option<u32>);

/// The keys that it knows beside the letters, by their symbols: the space bar's, Enter and Escape.
const SPACE: u32 = 0x20;
const ENTER: u32 = 0xff0d;
const ESCAPE: u32 = 0xff1b;

impl Writes {
    /// What it says now, of which the user is choosing another one.
    fn says(&self, is_chosen: bool) -> Vec<u8> {
        let mut body = written(&self.0, is_chosen);
        align(&mut body, 4);
        let cursor = if is_chosen { 0 } else { self.0.chars().count() };
        body.extend([number(cursor), number(usize::from(!self.0.is_empty()))].concat());
        message(4, None, Some("UpdatePreeditText"), "vub", &body)
    }

    /// What it says of a key, and at last whether it makes anything of that: the letters are what it is about to write, a
    /// blank has the user choose another word for them, and Enter and Escape end it or drop it. A `v` hides it, and a `w`
    /// shows it again. Of a `u` it says nothing, and of a `t` as its user leaves the field. Of an `x` it says that there is
    /// nobody to hear of it, in the place of a `y` the window is to hear of an arrow and of a sign that no key of the keyboard
    /// has, and from a `z` on nothing ever comes of any key.
    fn strike(&mut self, call: u32, [symbol, _, held]: [u32; 3]) -> Vec<u8> {
        let taken = |is_so: bool| message(2, Some(call), None, "b", &number(usize::from(is_so)));
        let is_writing = !self.0.is_empty();
        let said = match char::from_u32(symbol) {
            _ if self.1 => return Vec::new(),
            Some('u') => return Vec::new(),
            Some('t') => {
                self.2 = Some(call);
                return Vec::new();
            }
            _ if held >> 30 != 0 => return taken(false),
            Some('x') => return message(3, Some(call), None, "", &[]),
            Some('z') => {
                self.1 = true;
                return Vec::new();
            }
            Some('y') => {
                let other =
                    |own: [usize; 3]| message(4, None, Some("ForwardKeyEvent"), "uuu", &own.map(number).concat());
                [[0xff51, 105, 0], [0xff51, 105, 1 << 30], [0x0100_266b, 0, 0]]
                    .map(other)
                    .concat()
            }
            Some('v') => message(4, None, Some("HidePreeditText"), "", &[]),
            Some('w') => message(4, None, Some("ShowPreeditText"), "", &[]),
            Some(letter @ 'a'..='s') => {
                self.0.push(letter);
                self.says(false)
            }
            _ if is_writing && symbol == SPACE => {
                "音色".clone_into(&mut self.0);
                self.says(true)
            }
            _ if is_writing && symbol == ENTER => {
                // With a bell, which is no sign.
                let text = std::mem::take(&mut self.0) + "\u{7}";
                let ended = message(4, None, Some("CommitText"), "v", &written(&text, false));
                [ended, self.says(false)].concat()
            }
            _ if is_writing && symbol == ESCAPE => {
                self.0.clear();
                message(4, None, Some("HidePreeditText"), "", &[])
            }
            _ => return taken(false),
        };
        [said, taken(true)].concat()
    }

    /// The answer to a call.
    fn answer(&mut self, call: u32, name: &str, words: &[i32]) -> Vec<u8> {
        match name {
            "CreateInputContext" => {
                self.0.clear();
                let mut path = Vec::new();
                text(&mut path, CONTEXT);
                message(2, Some(call), None, "o", &path)
            }
            "ProcessKeyEvent" => self.strike(call, [0, 1, 2].map(|n| words[n].cast_unsigned())),
            "Reset" => {
                // It may end by itself what its user leaves.
                let late = message(4, None, Some("CommitText"), "v", &written(&self.0, false));
                self.0.clear();
                let of_a_key = self.2.take().map(|key| message(2, Some(key), None, "b", &number(0)));
                [
                    late,
                    of_a_key.unwrap_or_default(),
                    message(2, Some(call), None, "", &[]),
                ]
                .concat()
            }
            _ => message(2, Some(call), None, "", &[]),
        }
    }
}

/// What a program of Keptone's may call: whose each function is, and of which types what goes with it is.
const CALLS: [([&str; 3], &str, &str); 11] = {
    const BUS: [&str; 3] = ["org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"];
    const DESK: [&str; 3] = [
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    ];
    const DOOR: [&str; 3] = [
        "org.freedesktop.portal.IBus",
        "/org/freedesktop/IBus",
        "org.freedesktop.IBus.Portal",
    ];
    const METHOD: [&str; 3] = [DOOR[0], CONTEXT, "org.freedesktop.IBus.InputContext"];
    [
        (BUS, "Hello", ""),
        (BUS, "AddMatch", "s"),
        (DESK, "ReadOne", "ss"),
        (DESK, "Read", "ss"),
        (DOOR, "CreateInputContext", "s"),
        (METHOD, "SetCapabilities", "u"),
        (METHOD, "FocusIn", ""),
        (METHOD, "FocusOut", ""),
        (METHOD, "SetCursorLocation", "iiii"),
        (METHOD, "ProcessKeyEvent", "uuu"),
        (METHOD, "Reset", ""),
    ]
};

/// Where the input method has what it has given.
const CONTEXT: &str = "/org/freedesktop/IBus/InputContext_1";

/// The calls of the ones who have come, by their numbers and functions and with what they bring, as far as they are whole.
fn calls(bytes: &mut Vec<u8>) -> Vec<(u32, String, Vec<u8>)> {
    let mut every = Vec::new();
    while bytes.len() >= 16 {
        let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let [body, own, fields] = [4, 8, 12].map(number);
        let size = |own: u32| usize::try_from(own).unwrap();
        let end = (16 + size(fields)).next_multiple_of(8) + size(body);
        if bytes.len() < end {
            break;
        }
        assert_eq!(bytes[..4], [b'l', 1, 0, 1]);
        let head = &bytes[..16 + size(fields)];
        let field = |text: &str| [&number_of_text(text)[..], text.as_bytes(), &[0]].concat();
        let has = |text: &str| {
            let field = field(text);
            head.windows(field.len()).any(|part| part == field)
        };
        let (of, name, types) = CALLS.into_iter().find(|(_, name, _)| has(name)).unwrap();
        assert!(of.into_iter().all(has), "{name}");
        // The types are the last of the fields, where there are any.
        let last = match u8::try_from(types.len()).unwrap() {
            0 => field(name),
            count => [&[count], types.as_bytes(), &[0]].concat(),
        };
        assert!(head.ends_with(&last), "{name}");
        every.push((own, name.to_owned(), bytes[end - size(body)..end].to_vec()));
        bytes.drain(..end);
    }
    every
}

/// How long a text is, as it stands before it.
fn number_of_text(text: &str) -> [u8; 4] {
    number(text.len())
}

/// Does what the tests want after somebody has gone; whether it is to end.
fn is_over(own: &mut u32, does: &Receiver<Do>) -> bool {
    does.try_iter().any(|what| {
        if let Do::Change(next) = what {
            *own = next;
        }
        matches!(what, Do::End)
    })
}

/// Serves whoever has come, by the preference that there is, until they go or the tests have it end; whether that is so.
fn serve(mut stream: UnixStream, has: Has, own: &mut u32, (does, called): (&Receiver<Do>, &Mutex<Called>)) -> bool {
    stream.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
    let (mut came, mut is_in, mut writes) = (Vec::new(), false, Writes::default());
    loop {
        match does.try_recv() {
            Ok(Do::Change(next)) => {
                *own = next;
                if is_in {
                    // Where whoever has come listens no more, nobody hears it.
                    drop(stream.write_all(&change(next)));
                }
            }
            Ok(Do::Nonsense) => stream.write_all(b"nonsense").unwrap(),
            Ok(Do::End) => return true,
            Err(_) => {}
        }
        let mut some = [0; 999];
        match stream.read(&mut some) {
            Ok(count @ 1..) => came.extend(&some[..count]),
            Err(error) if [ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&error.kind()) => {}
            Ok(_) | Err(_) => return is_over(own, does),
        }
        if !is_in {
            const GREETING: &[u8] = b"\0AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n";
            if came.len() < GREETING.len() || has == Has::Silence {
                continue;
            }
            assert_eq!(&came[..GREETING.len()], GREETING);
            came.drain(..GREETING.len());
            is_in = true;
            if has == Has::NoWay {
                stream.write_all(b"DATA\r\nREJECTED EXTERNAL\r\n").unwrap();
                return is_over(own, does);
            }
            stream
                .write_all(b"DATA\r\nOK 0123456789abcdef0123456789abcdef\r\n")
                .unwrap();
        }
        for (call, name, body) in calls(&mut came) {
            let refused = message(3, Some(call), None, "", &[]);
            let mut name_of = Vec::new();
            text(&mut name_of, ":1.7");
            let answer = match (name.as_str(), has) {
                ("Hello", _) => {
                    // And what the bus says to everybody who comes.
                    let own = message(4, None, Some("NameAcquired"), "s", &name_of);
                    [message(2, Some(call), None, "s", &name_of), own].concat()
                }
                ("ReadOne", Has::Both) => message(2, Some(call), None, "v", &preference(*own, false)),
                ("Read", Has::Both | Has::Older) => message(2, Some(call), None, "v", &preference(*own, true)),
                ("AddMatch", _) => message(2, Some(call), None, "", &[]),
                (_, Has::Method) => {
                    // A text is no number.
                    let words = if name == "CreateInputContext" { &[] } else { &body[..] };
                    let words: Vec<i32> = words.as_chunks().0.iter().map(|own| i32::from_le_bytes(*own)).collect();
                    let answer = writes.answer(call, &name, &words);
                    called.lock().unwrap().push((name, words));
                    answer
                }
                _ => {
                    called.lock().unwrap().push((name, Vec::new()));
                    refused
                }
            };
            // In two pieces, as a stream may bring anything.
            let (first, last) = answer.split_at(answer.len() / 2);
            if stream.write_all(first).and_then(|()| stream.write_all(last)).is_err() {
                // Whoever has asked may have gone meanwhile.
                return is_over(own, does);
            }
        }
    }
}

impl Session {
    /// One whose portal has this much, and that preference: 0 for none, 1 for dark and 2 for light.
    pub fn new(has: Has, own: u32) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("keptone-bus-{}-{number}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let (does, hears) = channel();
        let (is_heard, called) = (Arc::<AtomicBool>::default(), Arc::<Mutex<Called>>::default());
        let (says, notes) = (Arc::clone(&is_heard), Arc::clone(&called));
        let thread = std::thread::spawn(move || {
            let mut own = own;
            while let Ok((stream, _)) = listener.accept() {
                says.store(true, Ordering::Release);
                let is_over = serve(stream, has, &mut own, (&hears, &notes));
                says.store(false, Ordering::Release);
                if is_over {
                    return;
                }
            }
        });
        Self {
            address: format!("unix:path={}", path.display()),
            path,
            does,
            thread: Some(thread),
            is_heard,
            called,
        }
    }

    /// What has been called of the input method since this was asked last.
    pub fn called(&self) -> Called {
        std::mem::take(&mut self.called.lock().unwrap())
    }

    /// Whether there is somebody who listens to it.
    pub fn is_heard(&self) -> bool {
        self.is_heard.load(Ordering::Acquire)
    }

    /// Has the desktop say that there is another preference.
    pub fn change(&self, own: u32) {
        self.does.send(Do::Change(own)).unwrap();
    }

    /// Has it say something that nobody can read.
    pub fn babble(&self) {
        self.does.send(Do::Nonsense).unwrap();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.does.send(Do::End);
        // It may be waiting for another one to come.
        let _ = UnixStream::connect(&self.path);
        let ended = self.thread.take().unwrap().join();
        let _ = std::fs::remove_file(&self.path);
        if !std::thread::panicking() {
            ended.unwrap();
        }
    }
}

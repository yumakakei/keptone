// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The clipboard of an X11 server (docs/DESIGN.md §8.1), by the conventions for selections \[ICCCM\].
//!
//! The server keeps nothing of it but who has it: whoever has copied something hands it out to everybody who asks, for
//! as long as its window is there and nobody else has copied anything. So a text goes from one client to another by a
//! property of the other one's window, in one piece, or, where no request of the server's holds it, in several, each
//! once the other one has taken the one before.

use super::{Bytes, Connection, four};
use std::sync::Arc;

/// Types that every server knows by these numbers.
const ATOM: u32 = 4;
const INTEGER: u32 = 19;
const STRING: u32 = 31;

/// What the server is to tell of another client's window while a text goes there: its properties, and its end.
const OF_ANOTHER: u32 = 1 << 22 | 1 << 17;

/// What is said about a clipboard, by the numbers that the server has for it.
#[derive(Clone, Copy, Debug)]
struct Names {
    /// The selection.
    clipboard: u32,
    /// What its owner can give, several of these at once, and since when it has it.
    targets: u32,
    multiple: u32,
    timestamp: u32,
    /// A text in Unicode, by X11's name and by the one that it has elsewhere.
    utf8: u32,
    plain: u32,
    /// That a text comes in pieces.
    pieces: u32,
    /// The window's own property, to which a text comes.
    place: u32,
}

impl Names {
    fn new(connection: &Connection) -> Option<Self> {
        let atom = |name| connection.atom(name, false);
        Some(Self {
            clipboard: atom(c"CLIPBOARD")?,
            targets: atom(c"TARGETS")?,
            multiple: atom(c"MULTIPLE")?,
            timestamp: atom(c"TIMESTAMP")?,
            utf8: atom(c"UTF8_STRING")?,
            plain: atom(c"text/plain;charset=utf-8")?,
            pieces: atom(c"INCR")?,
            place: atom(c"KEPTONE_CLIPBOARD")?,
        })
    }
}

/// A text on its way to another client's window.
#[derive(Debug)]
struct Going {
    window: u32,
    property: u32,
    kind: u32,
    bytes: Arc<[u8]>,
    /// How much of it has gone.
    gone: usize,
}

/// What a window has to do with the clipboard.
#[derive(Debug, Default)]
pub struct Board {
    names: Option<Names>,
    /// What has been copied in it, and when by the server's clock, for as long as it has the clipboard.
    own: Option<(Arc<str>, u32)>,
    going: Vec<Going>,
    /// What has come of a text so far, and by which type it was asked for.
    coming: Option<(u32, Vec<u8>)>,
    /// A text that has come.
    come: Option<String>,
}

/// A text by the type under which it is asked for: one of X11's strings has signs of ISO 8859-1 alone.
fn encoded(text: &Arc<str>, is_latin: bool) -> Option<Arc<[u8]>> {
    if is_latin {
        let signs: Result<Arc<[u8]>, _> = text.chars().map(u8::try_from).collect();
        signs.ok()
    } else {
        Some(Arc::from(Arc::clone(text)))
    }
}

/// And back. What is no text in Unicode has a mark in the place of each part that is none.
fn decoded(bytes: Vec<u8>, is_latin: bool) -> String {
    if is_latin {
        bytes.into_iter().map(char::from).collect()
    } else {
        String::from_utf8(bytes).unwrap_or_else(|other| String::from_utf8_lossy(other.as_bytes()).into_owned())
    }
}

impl Board {
    /// The server's names, which are asked for once.
    fn names(&mut self, connection: &Connection) -> Option<Names> {
        self.names = self.names.or_else(|| Names::new(connection));
        self.names
    }

    /// Takes the clipboard for a window with a text that its user has copied at some time.
    pub fn copy(&mut self, (connection, window): (&Connection, u32), time: u32, text: &str) {
        let Some(names) = self.names(connection) else { return };
        connection.own(window, names.clipboard, time);
        // Nobody has it for whom somebody else was quicker.
        self.own = (connection.owner(names.clipboard) == Some(window)).then(|| (Arc::from(text), time));
    }

    /// Asks whoever has the clipboard for its text, which comes to the window.
    pub fn ask(&mut self, (connection, window): (&Connection, u32), time: u32) {
        let Some(names) = self.names(connection) else { return };
        self.coming = None;
        connection.convert(window, [names.clipboard, names.utf8, names.place], time);
    }

    /// The text that has come, once.
    pub const fn take(&mut self) -> Option<String> {
        self.come.take()
    }

    /// Hears an event of the server's that may be about the clipboard, and says whether a text has come with it.
    pub fn hear(&mut self, (connection, window): (&Connection, u32), event: &Bytes) -> bool {
        let Some(names) = self.names else { return false };
        let word = |at: usize| four(event, at);
        match event[0] & 0x7f {
            // Somebody else has copied something.
            29 if word(12) == names.clipboard => self.own = None,
            30 if word(16) == names.clipboard => {
                let [time, requestor, selection, target, property] = [4, 12, 16, 20, 24].map(word);
                // Who goes by older conventions names no property, and looks for it by the target's name.
                let property = if property == 0 { target } else { property };
                let has_it = self.give(connection, names, [requestor, target, property]);
                let property = if has_it { property } else { 0 };
                connection.tell(requestor, [31, time, requestor, selection, target, property]);
            }
            31 if word(12) == names.clipboard => {
                let [target, property] = [16, 20].map(word);
                if property == 0 {
                    // Who has nothing in Unicode may have what X11 had before.
                    if target == names.utf8 {
                        connection.convert(window, [names.clipboard, STRING, names.place], word(4));
                    }
                    return false;
                }
                // Taking what says so has the pieces come.
                let Some((kind, bytes)) = connection.value(window, property, true) else {
                    return false;
                };
                if kind == names.pieces {
                    self.coming = Some((target, Vec::new()));
                } else {
                    self.come = Some(decoded(bytes, target == STRING));
                    return true;
                }
            }
            // A piece has been put there, of which the last one is empty.
            28 if event[16] == 0 && word(4) == window && word(8) == names.place => {
                let Some((target, mut all)) = self.coming.take() else {
                    return false;
                };
                let piece = connection.value(window, names.place, true).map(|(_, piece)| piece);
                if let Some(piece) = piece.filter(|piece| !piece.is_empty()) {
                    all.extend(piece);
                    self.coming = Some((target, all));
                } else {
                    self.come = Some(decoded(all, target == STRING));
                    return true;
                }
            }
            // One has been taken.
            28 if event[16] == 1 => self.go_on(connection, [word(4), word(8)]),
            17 => self.going.retain(|going| going.window != word(8)),
            _ => {}
        }
        false
    }

    /// Puts what is asked for into another window's property, and says whether the window has that.
    fn give(&mut self, connection: &Connection, names: Names, [window, target, property]: [u32; 3]) -> bool {
        let Some((text, since)) = self.own.clone() else {
            return false;
        };
        let words = |words: &[u32]| words.iter().flat_map(|word| word.to_ne_bytes()).collect::<Vec<u8>>();
        if target == names.targets {
            let latin = encoded(&text, true).map(|_| STRING);
            let own = [names.targets, names.multiple, names.timestamp, names.utf8, names.plain];
            let own: Vec<u32> = own.into_iter().chain(latin).collect();
            connection.set(window, [property, ATOM], 32, &words(&own));
            return true;
        }
        if target == names.timestamp {
            connection.set(window, [property, INTEGER], 32, &since.to_ne_bytes());
            return true;
        }
        if target == names.multiple {
            // Pairs of a target and a property: one that is not to be had is told by its property, in the same list.
            let Some((kind, pairs)) = connection.value(window, property, false) else {
                return false;
            };
            let pairs = pairs.as_chunks::<4>().0.as_chunks::<2>().0.iter();
            let pairs: Vec<[u32; 2]> = pairs.map(|pair| pair.map(u32::from_ne_bytes)).collect();
            let had = pairs.into_iter().flat_map(|[target, place]| {
                let has_it =
                    target != names.multiple && place != 0 && self.give(connection, names, [window, target, place]);
                [target, if has_it { place } else { 0 }]
            });
            let had: Vec<u32> = had.collect();
            connection.set(window, [property, kind], 32, &words(&had));
            return true;
        }
        if ![names.utf8, names.plain, STRING].contains(&target) {
            return false;
        }
        let Some(bytes) = encoded(&text, target == STRING) else {
            return false;
        };
        if bytes.len() <= connection.most() {
            connection.set(window, [property, target], 8, &bytes);
            return true;
        }
        connection.select(window, OF_ANOTHER);
        // At the least so many bytes come.
        let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        connection.set(window, [property, names.pieces], 32, &size.to_ne_bytes());
        self.going.push(Going {
            window,
            property,
            kind: target,
            bytes,
            gone: 0,
        });
        true
    }

    /// Puts the next piece of a text into a property from which the last one has been taken; behind the last one of all an
    /// empty one.
    fn go_on(&mut self, connection: &Connection, [window, property]: [u32; 2]) {
        let is_it = |going: &Going| [going.window, going.property] == [window, property];
        let Some(place) = self.going.iter().position(is_it) else {
            return;
        };
        let going = &mut self.going[place];
        let from = going.gone;
        going.gone = going.bytes.len().min(from + connection.most());
        connection.set(window, [property, going.kind], 8, &going.bytes[from..going.gone]);
        if from == going.gone {
            self.going.swap_remove(place);
            if self.going.iter().all(|going| going.window != window) {
                connection.select(window, 0);
            }
        }
        connection.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::{decoded, encoded};
    use std::sync::Arc;

    #[test]
    fn a_text_goes_by_either_type_as_far_as_that_has_its_signs() {
        for (text, latin) in [
            ("", Some(&b""[..])),
            ("a\u{e9}\n", Some(b"a\xe9\n")),
            ("音色 1", None),
            ("\u{100}", None),
        ] {
            let text: Arc<str> = Arc::from(text);
            assert_eq!(encoded(&text, false).as_deref(), Some(text.as_bytes()));
            assert_eq!(encoded(&text, true).as_deref(), latin);
            assert_eq!(decoded(text.as_bytes().to_vec(), false), *text);
            if let Some(latin) = latin {
                assert_eq!(decoded(latin.to_vec(), true), *text);
            }
        }
        assert_eq!(decoded(b"a\xffb".to_vec(), false), "a\u{fffd}b");
    }
}

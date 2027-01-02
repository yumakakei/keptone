// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The clipboard of a Wayland compositor (docs/DESIGN.md §8.1) \[WAYLAND\].
//!
//! The compositor tells a window that gets the keyboard what there is on it, by the types as which somebody offers that,
//! and takes what its user copies there. A text itself goes from one client to the other by a pipe, as much of it at
//! once as that has room for, so that nobody here waits for whoever is at the other end.

use super::client::{Client, Interface, Object, Value, Word};
use super::{Ears, Said, end, hear};
use keptone_sys::wait::{give, ready};
use std::ffi::{CStr, CString, c_void};
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;

/// The types of a text in Unicode, the best first: by their name everywhere, and by X11's, which its own clients have of
/// a desktop that hands things on from one to the other.
const TYPES: [&CStr; 3] = [c"text/plain;charset=utf-8", c"UTF8_STRING", c"text/plain"];

/// How much goes into a pipe at once that has room for more, which is less than that has for, and how much is read at
/// once.
const PIECE: usize = 4096;

/// Something that somebody offers.
#[derive(Debug)]
struct Offer {
    object: Object,
    /// Which of the types of a text it is to be had as, by its place among them.
    best: Option<usize>,
}

/// A text that has been copied in the window, by the number of the event by which the user has asked for that.
#[derive(Debug)]
struct Own {
    source: Object,
    text: Arc<str>,
    serial: u32,
}

/// A text on its way to somebody.
#[derive(Debug)]
struct Going {
    file: File,
    text: Arc<str>,
    gone: usize,
}

/// What a window has to do with the clipboard.
#[derive(Debug)]
pub struct Board {
    /// What makes offers, and where a seat's are told and made.
    manager: Object,
    device: Object,
    /// What has been copied in the window, until somebody else copies something.
    own: Option<Own>,
    /// What is offered: of several the one that is on the clipboard is told after they have been.
    offers: Vec<Offer>,
    going: Vec<Going>,
    /// The pipe by which a text comes, and what has come of it so far.
    coming: Option<(File, Vec<u8>)>,
    come: Option<String>,
}

impl Board {
    /// The most of the protocol's version that is known here.
    pub const VERSION: u32 = 3;

    /// That of a seat, by what makes it.
    pub fn new(client: &Client, manager: Object, seat: Object, ears: &Ears) -> Option<Self> {
        let words = [Word::New, Word::Object(Some(seat))];
        let device = client.make(manager, c"get_data_device", client.core.data_device, &words)?;
        hear(client, device, ears);
        Some(Self {
            manager,
            device,
            own: None,
            offers: Vec::new(),
            going: Vec::new(),
            coming: None,
            come: None,
        })
    }

    /// The protocol's interface of what makes one.
    pub const fn interface(client: &Client) -> &'static Interface {
        client.core.data_device_manager
    }

    /// Offers a text, by the number of the event by which the user has asked for that.
    pub fn copy(&mut self, (client, ears): (&Client, &Ears), serial: u32, text: &str) {
        // A compositor may take one offer by an event and no more, as Weston does.
        if let Some(own) = self.own.as_mut().filter(|own| own.serial == serial) {
            own.text = Arc::from(text);
            return;
        }
        let source = client.make(
            self.manager,
            c"create_data_source",
            client.core.data_source,
            &[Word::New],
        );
        let Some(source) = source else { return };
        hear(client, source, ears);
        for kind in TYPES {
            client.ask(source, c"offer", &[Word::Text(kind)]);
        }
        client.ask(
            self.device,
            c"set_selection",
            &[Word::Object(Some(source)), Word::Uint(serial)],
        );
        let own = Own {
            source,
            text: Arc::from(text),
            serial,
        };
        if let Some(before) = self.own.replace(own) {
            end(client, before.source);
        }
    }

    /// Asks for the text that is on the clipboard, if there is one.
    pub fn ask(&mut self, client: &Client) {
        let offer = self
            .offers
            .last()
            .and_then(|offer| Some((offer.object, TYPES[offer.best?])));
        let Some(((offer, kind), (reader, writer))) = offer.zip(std::io::pipe().ok()) else {
            return;
        };
        client.ask(offer, c"receive", &[Word::Text(kind), Word::File(writer.as_raw_fd())]);
        // The library has copied the other end, and the text ends once nobody has one any more.
        client.flush();
        self.coming = Some((File::from(OwnedFd::from(reader)), Vec::new()));
    }

    /// The text that has come, once.
    pub const fn take(&mut self) -> Option<String> {
        self.come.take()
    }

    /// Hears what the compositor says of it, and says whether that was for it.
    pub fn hear(&mut self, client: &Client, said: &Said) -> bool {
        let (name, values) = (said.name.to_bytes(), said.values.as_slice());
        if self.device.is(said.object) {
            match (name, values) {
                (b"data_offer", [Value::New(raw)]) => {
                    let object = client.adopt(*raw, client.core.data_offer);
                    self.offers.extend(object.map(|object| Offer { object, best: None }));
                }
                // The one on the clipboard is there alone. Of what is dragged over the window nobody wants anything.
                (b"selection", [Value::Object(raw)]) => self.keep(client, *raw),
                (b"enter", [.., Value::Object(raw)]) => self.drop_one(client, *raw),
                _ => {}
            }
            return true;
        }
        if let Some(offer) = self.offers.iter_mut().find(|offer| offer.object.is(said.object)) {
            if let (b"offer", [Value::Text(kind)]) = (name, values) {
                let place = TYPES.iter().position(|own| *own == kind.as_c_str());
                offer.best = [offer.best, place].into_iter().flatten().min();
            }
            return true;
        }
        let Some(own) = self.own.as_ref().filter(|own| own.source.is(said.object)) else {
            return false;
        };
        match (name, values) {
            (b"send", [Value::Text(kind), Value::File(file)]) if TYPES.contains(&CString::as_c_str(kind)) => {
                // Of a file that is not to be had nothing comes, and the other end is closed with the event.
                self.going.extend(file.try_clone().ok().map(|file| Going {
                    file: File::from(file),
                    text: Arc::clone(&own.text),
                    gone: 0,
                }));
            }
            (b"cancelled", _) => {
                end(client, own.source);
                self.own = None;
            }
            _ => {}
        }
        true
    }

    /// Lets every offer go but one, if there is any.
    fn keep(&mut self, client: &Client, raw: *mut c_void) {
        self.offers.retain(|offer| {
            let is_it = offer.object.is(raw);
            if !is_it {
                end(client, offer.object);
            }
            is_it
        });
    }

    /// Lets one go.
    fn drop_one(&mut self, client: &Client, raw: *mut c_void) {
        let found = self.offers.iter().position(|offer| offer.object.is(raw));
        if let Some(place) = found {
            end(client, self.offers.remove(place).object);
        }
    }

    /// The pipes that it waits for: those with something to read, and those with room for more.
    pub fn files(&self) -> (Option<BorrowedFd<'_>>, impl Iterator<Item = BorrowedFd<'_>>) {
        let coming = self.coming.as_ref().map(|(file, _)| file.as_fd());
        (coming, self.going.iter().map(|going| going.file.as_fd()))
    }

    /// Takes and gives as much as the pipes have and take, and says whether a text has come as a whole.
    pub fn go_on(&mut self) -> bool {
        let now = Some(Duration::ZERO);
        self.going.retain_mut(|going| {
            while ready(&[], &[going.file.as_fd()], now).1 == [true] {
                let bytes = &going.text.as_bytes()[going.gone..];
                if bytes.is_empty() {
                    return false;
                }
                match give(&going.file, &bytes[..bytes.len().min(PIECE)]) {
                    Ok(count) => going.gone += count,
                    // Nobody reads it any more.
                    Err(_) => return false,
                }
            }
            true
        });
        while let Some((file, all)) = &mut self.coming {
            if ready(&[file.as_fd()], &[], now).0 != [true] {
                return false;
            }
            let mut piece = [0; PIECE];
            match file.read(&mut piece) {
                Ok(0) => {
                    let text = std::mem::take(all);
                    self.come = Some(String::from_utf8(text).unwrap_or_else(|other| {
                        // What is no text in Unicode has a mark in the place of each part that is none.
                        String::from_utf8_lossy(other.as_bytes()).into_owned()
                    }));
                    self.coming = None;
                    return true;
                }
                Ok(count) => all.extend_from_slice(&piece[..count]),
                Err(_) => self.coming = None,
            }
        }
        false
    }

    /// Lets all that it has of the compositor's go, with what that has offered meanwhile.
    pub fn end(&mut self, client: &Client, ears: &Ears) {
        client.listen();
        let said = ears.0.take().into_iter().flat_map(|said| said.values);
        let late = said.filter_map(|value| match value {
            Value::New(raw) => client.adopt(raw, client.core.data_offer),
            _ => None,
        });
        let own = self.own.take().map(|own| own.source);
        let offers = self.offers.drain(..).map(|offer| offer.object);
        for object in late.chain(offers).chain(own).chain([self.device, self.manager]) {
            end(client, object);
        }
    }
}

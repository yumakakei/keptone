// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The system-exclusive messages that come in packets of MIDI 2.0's (docs/DESIGN.md §7.5), six
//! bytes of one at the most in each, and those that a host gives without their first byte and their
//! last.
//!
//! A message begins with a packet that says so and ends with one that says so, and the packets
//! of other groups may come between, but no other message of its own group, a real-time one
//! apart, which would end it unfinished \[UMP\] §7.7. So [`Gather`] looks at every packet that
//! comes, and gives each message whole as its last packet does.

use core::ops::Range;

use keptone_math::room::empty;

/// The first byte and the last of a system-exclusive message as MIDI 1.0 has it, which its
/// packets leave out.
const BEGIN: u8 = 0xf0;
const END: u8 = 0xf7;

/// The least room, whatever a setting says, for a request or a change of a parameter.
const LEAST: usize = 60;

/// What puts the messages together. It allocates nothing after it is made, and takes any
/// packets.
#[derive(Debug, Clone, Default)]
pub struct Gather {
    /// The messages that have begun, one after another, and the one that was given last.
    bytes: Vec<u8>,
    /// Where each group's lies among them, none where it has none.
    places: [Option<Range<usize>>; 16],
    /// The group of the one that was given last, whose bytes go as the next packet comes.
    given: Option<usize>,
    /// How many were too long for the room.
    lost: u64,
}

impl Gather {
    /// One with room for so many bytes of messages, or for a request's where they are fewer; none
    /// where the memory cannot be had.
    #[must_use]
    pub fn new(room: usize) -> Option<Self> {
        Some(Self {
            bytes: empty(room.max(LEAST))?,
            ..Self::default()
        })
    }

    /// Forgets the messages that have begun.
    pub fn reset(&mut self) {
        self.bytes.clear();
        self.places = Default::default();
        self.given = None;
    }

    /// How many messages have found no room since this was made.
    #[must_use]
    pub const fn lost(&self) -> u64 {
        self.lost
    }

    /// Takes a packet, and gives the group and the bytes, from 0xF0 to 0xF7, of the message that
    /// ends with it, if one does.
    pub fn take(&mut self, [head, data, ..]: [u32; 4]) -> Option<(u8, &[u8])> {
        if let Some(group) = self.given.take() {
            self.end(group);
        }
        let [first, second, bytes @ ..] = head.to_be_bytes();
        let group = first & 15;
        let of = usize::from(group);
        match first >> 4 {
            // A message of no group's, or a real-time one.
            0x0 | 0xf => return None,
            0x1 if second >= 0xf8 => return None,
            0x3 => {}
            _ => {
                self.end(of);
                return None;
            }
        }
        let (role, count) = (second >> 4, usize::from(second & 15));
        // Complete in one packet, the first of several, another, or the last.
        let (begins, ends) = (matches!(role, 0 | 1), matches!(role, 0 | 3));
        if begins {
            self.end(of);
            let start = self.bytes.len();
            self.places[of] = Some(start..start);
        }
        let mut message = [0; 8];
        message[0] = BEGIN;
        message[1..3].copy_from_slice(&bytes);
        message[3..7].copy_from_slice(&data.to_be_bytes());
        // A packet that says that it holds more than it can is none.
        let whole = role <= 3 && count <= 6;
        if whole && ends {
            message[1 + count] = END;
        }
        let part = usize::from(!begins)..1 + count + usize::from(ends);
        if !whole || !message.get(part).is_some_and(|part| self.append(of, part)) {
            self.end(of);
            return None;
        }
        if !ends {
            return None;
        }
        self.given = Some(of);
        Some((group, self.bytes.get(self.places[of].clone()?)?))
    }

    /// A group's message from 0xF0 to 0xF7, which a host gave so, or without these two bytes: one
    /// that has come whole, whatever packets of the group came before. None where there is no room to
    /// put the two about it.
    pub fn whole<'a>(&'a mut self, group: u8, bytes: &'a [u8]) -> Option<&'a [u8]> {
        if bytes.first() == Some(&BEGIN) {
            return Some(bytes);
        }
        if let Some(group) = self.given.take() {
            self.end(group);
        }
        let of = usize::from(group & 15);
        self.end(of);
        let start = self.bytes.len();
        self.places[of] = Some(start..start);
        if ![&[BEGIN], bytes, &[END]].into_iter().all(|part| self.append(of, part)) {
            self.end(of);
            return None;
        }
        self.given = Some(of);
        self.bytes.get(self.places[of].clone()?)
    }

    /// Appends bytes to a group's message, before the messages that lie after it, where it has
    /// begun; whether it has and there was room.
    fn append(&mut self, group: usize, part: &[u8]) -> bool {
        let Some(place) = self.places[group].clone() else {
            return false;
        };
        let (end, before) = (place.end, self.bytes.len());
        if self.bytes.capacity() - before < part.len() {
            self.lost = self.lost.wrapping_add(1);
            return false;
        }
        self.bytes.extend_from_slice(part);
        self.bytes[end..].rotate_right(part.len());
        for other in self.places.iter_mut().flatten().filter(|other| other.start >= end) {
            *other = other.start + part.len()..other.end + part.len();
        }
        self.places[group] = Some(place.start..end + part.len());
        true
    }

    /// Forgets a group's message.
    fn end(&mut self, group: usize) {
        let Some(place) = self.places[group].take() else {
            return;
        };
        let length = place.len();
        self.bytes[place.start..].rotate_left(length);
        self.bytes.truncate(self.bytes.len() - length);
        for other in self
            .places
            .iter_mut()
            .flatten()
            .filter(|other| other.start >= place.end)
        {
            *other = other.start - length..other.end - length;
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A mailbox that keeps the latest of what its writer leaves in it.

use core::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use crate::{open, settle};

/// Beside the index of the slot in the middle, that its writer left it there and its reader
/// has not taken it.
const FRESH: u8 = 4;

/// What the two sides of a mailbox share: three slots, of which one is the writer's, one the
/// reader's and one lies in the middle, which either side exchanges for its own.
#[derive(Debug)]
struct Shared<T> {
    slots: [Mutex<T>; 3],
    /// The index of the slot in the middle, with [`FRESH`].
    middle: AtomicU8,
}

impl<T> Shared<T> {
    /// Puts a side's slot in the middle, fresh or not, and gives the index of the one that
    /// lay there.
    fn exchange(&self, own: u8, fresh: u8) -> u8 {
        self.middle.swap(own | fresh, Ordering::AcqRel) & !FRESH
    }

    /// The slot of an index.
    fn slot(&self, index: u8) -> Option<&Mutex<T>> {
        self.slots.get(usize::from(index))
    }
}

/// A mailbox's side that writes.
#[derive(Debug)]
pub struct Writer<T> {
    shared: Arc<Shared<T>>,
    /// The index of its slot.
    own: u8,
}

/// A mailbox's side that reads.
#[derive(Debug)]
pub struct Reader<T> {
    shared: Arc<Shared<T>>,
    /// The index of its slot.
    own: u8,
}

/// A mailbox with room for a value in each of its three slots, in which nothing has been left
/// yet.
#[must_use]
pub fn mailbox<T>(room: [T; 3]) -> (Writer<T>, Reader<T>) {
    let slots = room.map(Mutex::new);
    settle(&slots);
    let shared = Arc::new(Shared {
        slots,
        middle: AtomicU8::new(1),
    });
    let writer = Writer {
        shared: Arc::clone(&shared),
        own: 0,
    };
    (writer, Reader { shared, own: 2 })
}

impl<T> Writer<T> {
    /// Leaves a value, in the place of any that the reader has not taken. `leave` writes it
    /// over one that it left before, or over the room that the mailbox was made with. It
    /// allocates, frees and waits for nothing but what `leave` does.
    pub fn write(&mut self, leave: impl FnOnce(&mut T)) {
        let Some(mut slot) = self.shared.slot(self.own).and_then(open) else {
            return;
        };
        leave(&mut slot);
        drop(slot);
        self.own = self.shared.exchange(self.own, FRESH);
    }
}

impl<T> Reader<T> {
    /// Gives `take` the latest value that the writer has left, and what it makes of it; none
    /// where the writer has left none since the last. The value lies in the reader's slot, so that
    /// `take` may have it for its own and leave another there, which the writer comes to write
    /// over.
    pub fn read<R>(&mut self, take: impl FnOnce(&mut T) -> R) -> Option<R> {
        if self.shared.middle.load(Ordering::Relaxed) & FRESH == 0 {
            return None;
        }
        self.own = self.shared.exchange(self.own, 0);
        self.shared
            .slot(self.own)
            .and_then(open)
            .map(|mut slot| take(&mut slot))
    }
}

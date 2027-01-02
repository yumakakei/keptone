// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A bounded ring of one producer and one consumer.

use core::num::NonZeroUsize;
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::{open, settle};

/// What the two sides of a ring share.
#[derive(Debug)]
struct Shared<T> {
    /// The slots: the value of number n lies in the slot n modulo their count from when it is
    /// sent until it is taken, and every other slot is empty.
    slots: Vec<Mutex<Option<T>>>,
    /// How many values have been sent. The slots of the numbers from it on up to so many
    /// taken and their count more are the sender's.
    sent: AtomicU64,
    /// How many have been taken. The slots of the numbers from it on up to those sent are
    /// the receiver's.
    taken: AtomicU64,
}

impl<T> Shared<T> {
    /// The slot of a value's number.
    fn slot(&self, number: u64) -> Option<&Mutex<Option<T>>> {
        let count = u64::try_from(self.slots.len()).ok()?;
        self.slots.get(usize::try_from(number.checked_rem(count)?).ok()?)
    }
}

/// A ring's side that sends.
#[derive(Debug)]
pub struct Sender<T> {
    shared: Arc<Shared<T>>,
    /// How many values it has sent.
    sent: u64,
}

/// A ring's side that takes what was sent.
#[derive(Debug)]
pub struct Receiver<T> {
    shared: Arc<Shared<T>>,
    /// How many values it has taken.
    taken: u64,
}

/// A ring of so many slots, its memory taken now; none where it cannot be had.
#[must_use]
pub fn ring<T>(slots: NonZeroUsize) -> Option<(Sender<T>, Receiver<T>)> {
    let mut room = Vec::new();
    room.try_reserve_exact(slots.get()).ok()?;
    room.resize_with(slots.get(), || Mutex::new(None));
    settle(&room);
    let shared = Arc::new(Shared {
        slots: room,
        sent: AtomicU64::new(0),
        taken: AtomicU64::new(0),
    });
    let sender = Sender {
        shared: Arc::clone(&shared),
        sent: 0,
    };
    Some((sender, Receiver { shared, taken: 0 }))
}

impl<T> Sender<T> {
    /// How many values it can send before the other side takes one.
    #[must_use]
    pub fn room(&self) -> usize {
        let held = self.sent.saturating_sub(self.shared.taken.load(Ordering::Acquire));
        let held = usize::try_from(held).unwrap_or(usize::MAX);
        self.shared.slots.len().saturating_sub(held)
    }

    /// Sends a value. It allocates, frees and waits for nothing.
    ///
    /// # Errors
    ///
    /// The value back, where every slot holds one that the other side has yet to take.
    pub fn send(&mut self, value: T) -> Result<(), T> {
        if self.room() == 0 {
            return Err(value);
        }
        let Some(mut slot) = self.shared.slot(self.sent).and_then(open) else {
            return Err(value);
        };
        *slot = Some(value);
        drop(slot);
        self.sent = self.sent.wrapping_add(1);
        self.shared.sent.store(self.sent, Ordering::Release);
        Ok(())
    }
}

impl<T> Receiver<T> {
    /// Whether there is no value that it has not taken.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.taken == self.shared.sent.load(Ordering::Acquire)
    }

    /// Takes the value that was sent first of those that it has not taken, none where there is
    /// none. It allocates, frees and waits for nothing.
    pub fn receive(&mut self) -> Option<T> {
        if self.is_empty() {
            return None;
        }
        let value = self.shared.slot(self.taken).and_then(open)?.take();
        self.taken = self.taken.wrapping_add(1);
        self.shared.taken.store(self.taken, Ordering::Release);
        value
    }
}

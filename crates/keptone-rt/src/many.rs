// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A bounded queue of any number of producers and one consumer.

use core::num::NonZeroUsize;
use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::open;

/// A place of the queue.
#[derive(Debug)]
struct Slot<T> {
    /// The value, from when it is put in until it is taken.
    value: Mutex<Option<T>>,
    /// One more than the number of the value that was put in last: until a value's own is here, the
    /// place is its producer's.
    filled: AtomicU64,
}

/// What the two sides share.
#[derive(Debug)]
struct Shared<T> {
    /// The places: the value of number n goes into the place n modulo their count.
    slots: Vec<Slot<T>>,
    /// How many numbers have been given out. The place of each is the one's who was given it, until it
    /// is filled.
    given: AtomicU64,
    /// How many values have been taken. A place is free again once it counts among them.
    taken: AtomicU64,
}

impl<T> Shared<T> {
    /// The place of a value's number.
    fn slot(&self, number: u64) -> Option<&Slot<T>> {
        let count = u64::try_from(self.slots.len()).ok()?;
        self.slots.get(usize::try_from(number.checked_rem(count)?).ok()?)
    }

    /// The first of so many numbers in a row, none where there are not as many free places.
    fn give(&self, count: usize) -> Option<u64> {
        let (count, slots) = (u64::try_from(count).ok()?, u64::try_from(self.slots.len()).ok()?);
        let next = |given: u64| {
            let after = given.checked_add(count)?;
            // Of those that have been given out so many have been taken, and the others have places.
            (after <= self.taken.load(Ordering::Acquire).checked_add(slots)?).then_some(after)
        };
        self.given.try_update(Ordering::AcqRel, Ordering::Acquire, next).ok()
    }

    /// Puts the value of a number into its place, which is the caller's until then.
    fn fill(&self, number: u64, value: T) {
        let Some(slot) = self.slot(number) else {
            return;
        };
        if let Some(mut held) = open(&slot.value) {
            *held = Some(value);
        }
        slot.filled.store(number.wrapping_add(1), Ordering::Release);
    }
}

/// The side of a queue at which any thread puts values in.
#[derive(Debug)]
pub struct Entrance<T> {
    shared: Arc<Shared<T>>,
}

/// The side at which one takes them.
#[derive(Debug)]
pub struct Exit<T> {
    shared: Arc<Shared<T>>,
    /// How many values it has taken.
    taken: u64,
}

/// A queue of so many places, its memory taken now; none where it cannot be had.
#[must_use]
pub fn many<T>(places: NonZeroUsize) -> Option<(Entrance<T>, Exit<T>)> {
    let mut slots = Vec::new();
    slots.try_reserve_exact(places.get()).ok()?;
    slots.resize_with(places.get(), || Slot {
        value: Mutex::new(None),
        filled: AtomicU64::new(0),
    });
    for slot in &slots {
        // A system's `Mutex` may take what it needs at its first use, which is here.
        drop(open(&slot.value));
    }
    let shared = Arc::new(Shared {
        slots,
        given: AtomicU64::new(0),
        taken: AtomicU64::new(0),
    });
    let entrance = Entrance {
        shared: Arc::clone(&shared),
    };
    Some((entrance, Exit { shared, taken: 0 }))
}

impl<T> Entrance<T> {
    /// Puts a value in, after all that were in before. It allocates and frees nothing, and waits for
    /// nobody: where several threads put values in at once, each of them has its place at the first
    /// try that no other's comes before.
    ///
    /// # Errors
    ///
    /// The value back, where every place holds one that has yet to be taken.
    pub fn put(&self, value: T) -> Result<(), T> {
        let Some(number) = self.shared.give(1) else {
            return Err(value);
        };
        self.shared.fill(number, value);
        Ok(())
    }

    /// Puts so many values in, one after another with none of another thread's between them, each as a
    /// function gives it by its place among them; or none at all, which it says, where there is no
    /// room for all of them.
    #[must_use]
    pub fn put_all(&self, count: usize, mut value: impl FnMut(usize) -> T) -> bool {
        let Some(first) = self.shared.give(count) else {
            return false;
        };
        for (number, place) in (first..).zip(0..count) {
            self.shared.fill(number, value(place));
        }
        true
    }
}

impl<T> Exit<T> {
    /// Takes the value that is next, none where there is none, or where the thread that has its place
    /// has yet to put it in: those after it then wait with it. It allocates, frees and waits for
    /// nothing.
    pub fn take(&mut self) -> Option<T> {
        let slot = self.shared.slot(self.taken)?;
        if slot.filled.load(Ordering::Acquire) != self.taken.wrapping_add(1) {
            return None;
        }
        let value = open(&slot.value)?.take();
        self.taken = self.taken.wrapping_add(1);
        self.shared.taken.store(self.taken, Ordering::Release);
        value
    }
}

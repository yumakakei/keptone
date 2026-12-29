// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The queues between the audio thread and the main thread (docs/DESIGN.md §5).
//!
//! [`ring`] makes a bounded ring of one producer and one consumer, which carries
//! commands, prepared objects, messages and the objects that go back to be freed, each
//! value in the order in which it was sent; [`many`] a bounded queue into which any
//! thread puts values, for a format whose hosts send messages from several; and
//! [`mailbox`] a mailbox that keeps the latest of what its writer leaves in it alone, so
//! that nothing is lost where its reader seldom looks. Ownership only moves through them;
//! nothing is shared and mutable.
//!
//! They need no `unsafe`. Their slots are `Mutex`es, allocated beforehand, and atomics say
//! which slots are whose, so that no two sides ever reach for the same one: `try_lock`,
//! by which alone any of them takes a slot, never fails, waits or calls the system. Were it
//! to fail, a ring's slot would count as full, or as empty, a value for a queue of many
//! would be lost, and a mailbox would stay as it is. Each slot is locked once as a queue is
//! made, on the thread that makes it, since a system's `Mutex` may take what it needs from
//! the system at its first use.
#![forbid(unsafe_code)]

use std::sync::{Mutex, MutexGuard, TryLockError};

mod mailbox;
mod many;
mod ring;

pub use mailbox::{Reader, Writer, mailbox};
pub use many::{Entrance, Exit, many};
pub use ring::{Receiver, Sender, ring};

/// What a `Mutex` holds, for whoever takes it, none where another thread has it: it never waits. In
/// the queues it is a slot's content, which the other side's counts leave no way to hold at the same
/// time; in a plugin it is what one of a host's threads alone is to reach at a time, by which a host
/// that breaks that rule is refused. What a panic left in it, as a test's may, is its content still.
#[must_use]
pub fn open<T>(held: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match held.try_lock() {
        Ok(content) => Some(content),
        Err(TryLockError::Poisoned(content)) => Some(content.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Has each slot take from the system what a `Mutex` takes at its first use.
fn settle<T>(slots: &[Mutex<T>]) {
    for slot in slots {
        drop(open(slot));
    }
}

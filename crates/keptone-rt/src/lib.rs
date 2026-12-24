// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The queues between the audio thread and the main thread.
//!
//! A bounded ring of one producer and one consumer, which carries commands,
//! prepared objects, messages and the objects that go back to be freed, and a
//! mailbox in which the latest value wins (docs/DESIGN.md §5). Ownership only
//! moves through them; nothing is shared and mutable. Their slots are `Mutex`es
//! allocated beforehand, and atomics say which slots are whose, so that the two
//! sides never reach for the same one: `try_lock`, by which alone the audio
//! thread takes a slot, never fails, waits or calls the system.
//!
//! Nothing is here yet: the crate is filled in milestone M5 (docs/DESIGN.md
//! §16).
#![forbid(unsafe_code)]

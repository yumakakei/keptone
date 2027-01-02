// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone's processor, independent of the plugin format (docs/DESIGN.md §5, §7).
//!
//! It is one plugin for every format: what a host says to it and what it says to a host, in
//! terms that belong to no format, over the engine. So far, in milestone M5 (docs/DESIGN.md
//! §16):
//!
//! - [`edits`]: what a user moves in an editor, on its way to both threads and to the host;
//! - [`io`]: what a host and the processor say to each other in a block;
//! - [`midi`]: the messages of MIDI 1.0 and of MIDI 2.0 and MPE's zones, as events of the
//!   engine's and changes of the parts' parameters;
//! - [`packets`]: the system-exclusive messages that come in packets of MIDI 2.0's, put
//!   together;
//! - [`parameters`]: the parameters that a host sees, their identifiers, names, ranges and
//!   texts, and what a value beyond its scale is to a host;
//! - [`plugin`]: the two halves that a format's plugin holds, the main thread's and the audio
//!   thread's, and what goes between them;
//! - [`processor`]: the engine and the values as the audio half has them, which renders what a
//!   host sends in a block;
//! - [`steps`]: what a user has done in an editor, to be taken back and done again;
//! - [`sysex`]: what a system-exclusive message of the DX7's family does to the values;
//! - [`text`]: the numbers and the keys of those texts, written and read;
//! - [`values`]: what the audio thread owns, as values: the parts, the system set-up and the
//!   memory of voices;
//! - [`view`]: what an editor sees of the plugin, the patch and the output.
//!
//! Nothing that the audio thread can reach allocates, frees, locks, makes a system call or
//! panics (docs/DESIGN.md §9).
#![forbid(unsafe_code)]

mod answers;
pub mod edits;
pub mod groups;
pub mod io;
mod living;
mod made;
pub mod midi;
pub mod packets;
pub mod parameters;
pub mod plugin;
pub mod processor;
pub mod steps;
pub mod sysex;
pub mod text;
pub mod values;
pub mod view;

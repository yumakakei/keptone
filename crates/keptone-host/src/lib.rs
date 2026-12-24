// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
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
//! - [`io`]: what a host and the processor say to each other in a block;
//! - [`midi`]: MIDI 1.0's messages and MPE's zones, as events of the engine's and changes of
//!   the parts' parameters;
//! - [`parameters`]: the parameters that a host sees, their identifiers, names, ranges and
//!   texts, and what a value beyond its scale is to a host;
//! - [`processor`]: the audio half, which renders what a host sends in a block;
//! - [`sysex`]: what a system-exclusive message of the DX7's family does to the values;
//! - [`text`]: the numbers and the keys of those texts, written and read;
//! - [`values`]: what the audio thread owns, as values: the parts, the system set-up and the
//!   memory of voices.
//!
//! Nothing that the audio thread can reach allocates, frees, locks, makes a system call or
//! panics (docs/DESIGN.md §9).
#![forbid(unsafe_code)]

pub mod io;
mod living;
pub mod midi;
pub mod parameters;
pub mod processor;
pub mod sysex;
pub mod text;
pub mod values;

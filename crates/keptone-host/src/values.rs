// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the audio thread owns while the plugin is active, as values (docs/DESIGN.md §5): the
//! parts, the system set-up and the memory of voices. What the host, its messages and the main
//! thread change is changed here, typed, and the engine's parts are compiled from it.
//!
//! No change of a value allocates. A voice's name does not sound: the names here are those that
//! the values were made with, and only the main thread's are kept up.

use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::system::System;

/// How many voices a dump brings to the memory at once, and how many it has room for from the
/// start.
pub const BANK: usize = 32;

/// The parts, the system set-up, the memory of voices, and the two settings that move while
/// notes sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    /// `output.gain` (docs/MATH.md §14).
    pub gain: f64,
    /// `tuning.a4_hz` (MATH §2.1).
    pub a4_hz: f64,
    /// The parts.
    pub parts: Vec<Part>,
    /// The system set-up.
    pub system: System,
    /// The memory of voices.
    pub memory: Memory,
}

impl Values {
    /// The first part that is on and receives a channel, which a message for one part alone
    /// reaches (docs/DESIGN.md §11.2).
    #[must_use]
    pub fn first(&self, channel: u8) -> Option<usize> {
        self.parts.iter().position(|part| part.receives(channel))
    }

    /// A program change on a channel: gives the first part that is on and receives the channel
    /// the voice at a place of the memory, from 0, with its supplement and its fractional
    /// scaling. The part, where it took one: not where the memory holds none there, or the
    /// system set-up has program changes select nothing.
    pub fn program(&mut self, channel: u8, place: usize) -> Option<usize> {
        let part = self.first(channel).filter(|_| self.system.program_change)?;
        self.parts[part].patch.set_from(self.memory.voices().get(place)?);
        Some(part)
    }
}

/// The memory of voices, from which program changes select (docs/DESIGN.md §11.2), each a patch.
/// It has room for the [`BANK`] that a dump brings from the start, so that taking one allocates
/// nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    /// The voices that it holds, and room after them.
    voices: Vec<Patch>,
    /// How many it holds.
    count: usize,
}

impl Memory {
    /// One that holds these voices.
    #[must_use]
    pub fn new(mut voices: Vec<Patch>) -> Self {
        let count = voices.len();
        if count < BANK {
            voices.resize(BANK, Patch::init());
        }
        Self { voices, count }
    }

    /// The voices that it holds.
    #[must_use]
    pub fn voices(&self) -> &[Patch] {
        &self.voices[..self.count]
    }

    /// Lays something over so many of its first patches, those that it has yet to hold among
    /// them, as far as it has room; `voices` where it is voices, which it then holds.
    pub(crate) fn lay(&mut self, count: usize, voices: bool, mut over: impl FnMut(usize, &mut Patch)) {
        for (place, patch) in self.voices.iter_mut().enumerate().take(count) {
            over(place, patch);
        }
        if voices {
            self.count = self.count.max(count.min(self.voices.len()));
        }
    }
}

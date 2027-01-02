// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the newest note does while it sounds (docs/UI.md §3.1, §4.2): how loud its operators are, and where its envelopes
//! are.

use crate::meaning::{self, DECIBELS};
use keptone_engine::voice::Working;
use keptone_host::view::Heard;
use keptone_math::MinMax;

/// Whose loudness is shown while notes sound, `ui.activity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Activity {
    /// That of the newest note.
    #[default]
    Latest,
    /// Each operator's in whichever of the notes of its part it is the loudest.
    Max,
    /// Nobody's, and nothing else of the newest note.
    Off,
}

/// The newest note, as the output has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Alive {
    /// The part that plays it.
    part: usize,
    /// For how many seconds its key has been pressed, or was before it was let go, and for how many since then.
    held: f64,
    released: Option<f64>,
    /// Its pitch envelope's level in octaves.
    pitch: f64,
    /// What each operator of it does, the gain in the loudest of the notes where that is asked for.
    operators: Vec<Working>,
}

impl Alive {
    /// By a piece of the output at so many samples a second, and by what the operators did as it ended: none where nothing
    /// sounds after it.
    #[must_use]
    pub fn of(piece: &Heard, operators: &[Working], rate: f64) -> Option<Self> {
        let (newest, doing) = piece.newest.zip(piece.doing).filter(|_| !piece.last)?;
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a time to be seen, whose last places say nothing"
        )]
        let seconds = |from: u64, to: u64| to.saturating_sub(from) as f64 / rate;
        // The output comes to what has begun by then a latency later.
        let until = doing.until.filter(|until| *until <= piece.end());
        Some(Self {
            part: doing.part,
            held: seconds(newest.from, until.unwrap_or(piece.end())),
            released: until.map(|until| seconds(until, piece.end())),
            pitch: doing.pitch,
            operators: operators.to_vec(),
        })
    }

    /// Whether a part plays it.
    #[must_use]
    pub const fn is_of(&self, part: usize) -> bool {
        self.part == part
    }

    /// For how many seconds its key has been pressed, and for how many it has been let go since.
    #[must_use]
    pub const fn times(&self) -> (f64, Option<f64>) {
        (self.held, self.released)
    }

    /// Where an operator's envelope is, in decibels over its highest level: none where the operator is silent.
    #[must_use]
    pub fn level(&self, operator: usize) -> Option<f64> {
        let level = self.operators.get(operator)?.level;
        level.is_finite().then_some(DECIBELS * level)
    }

    /// Where the pitch's is, in cents.
    #[must_use]
    pub const fn pitch(&self) -> f64 {
        1_200.0 * self.pitch
    }

    /// How loud an operator is, as a share of the output level's scale: 1 for one at the highest level with its envelope at
    /// its highest.
    #[must_use]
    pub fn share(&self, operator: usize) -> f64 {
        (meaning::as_loud(self.gain(operator)) / 99.0)
            .at_least(0.0)
            .at_most(1.0)
    }

    /// The radians by which an operator modulates another one's phase.
    #[must_use]
    pub fn index(&self, operator: usize) -> f64 {
        core::f64::consts::TAU * self.gain(operator)
    }

    fn gain(&self, operator: usize) -> f64 {
        self.operators.get(operator).map_or(0.0, |own| own.gain)
    }
}

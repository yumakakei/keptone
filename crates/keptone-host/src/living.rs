// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What single notes have of their own (docs/DESIGN.md §7.3, §7.4): their expressions, and the
//! amounts by which a host modulates a voice's parameters for them.
//!
//! The engine asks for it as a voice begins to play a note, which may be long after the note's
//! start where a mono part holds its key in silence, and whenever the note's part takes another
//! patch. So it is kept from the note's start to its end, for as many notes at once as
//! `expression.notes` says; a note beyond them sounds, and has nothing of its own.

use keptone_engine::engine::Played;
use keptone_model::id::PartParameter;

use crate::io::Expression;

/// The expressions that move one of the four controllers.
const MOVING: [Expression; 4] = [
    Expression::Pressure,
    Expression::Brightness,
    Expression::Vibrato,
    Expression::Expression,
];

/// The place of an expression in [`MOVING`], none for the tuning and the volume.
pub(crate) fn moves(expression: Expression) -> Option<usize> {
    MOVING.iter().position(|&moving| moving == expression)
}

/// A note that lives, and its expressions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Live {
    /// The note.
    pub note: Played,
    /// The expressions that move a controller, in the order of [`moves`], each at rest at 0.
    pub moving: [f64; 4],
    /// Its per-note pitch, in keys.
    pub keys: f64,
    /// Its volume.
    pub volume: f64,
}

impl Live {
    /// Sets an expression.
    pub fn express(&mut self, expression: Expression, value: f64) {
        match (expression, moves(expression)) {
            (_, Some(place)) => self.moving[place] = value,
            (Expression::Volume, None) => self.volume = value,
            (_, None) => self.keys = value,
        }
    }
}

/// The notes that live, each in a place of its own, with the amounts of its modulation beside.
#[derive(Debug, Clone)]
pub(crate) struct Living {
    /// The notes, none in a place that is free.
    notes: Vec<Option<Live>>,
    /// For each place, the parts' parameters, one part's after another's: the amount of each, NaN
    /// where the note has none of its own.
    amounts: Vec<f64>,
    /// For each place and each part, whether any of its amounts is the note's own, and whether
    /// one has changed since the engine was told.
    own: Vec<Own>,
    /// How many parts there are.
    parts: usize,
}

/// What of a part's parameters a note modulates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Own {
    any: bool,
    changed: bool,
}

impl Living {
    /// Room for so many notes in so many parts, none where the memory cannot be had.
    pub fn new(notes: usize, parts: usize) -> Option<Self> {
        let pairs = notes.checked_mul(parts)?;
        Some(Self {
            notes: filled(notes, None)?,
            amounts: filled(pairs.checked_mul(PartParameter::COUNT)?, f64::NAN)?,
            own: filled(pairs, Own::default())?,
            parts,
        })
    }

    /// Forgets every note.
    pub fn clear(&mut self) {
        for place in 0..self.notes.len() {
            self.free(place);
        }
    }

    /// Takes a note that starts, and gives its place, none where there is no room.
    pub fn begin(&mut self, note: Played) -> Option<usize> {
        let place = self.notes.iter().position(Option::is_none)?;
        self.notes[place] = Some(Live {
            note,
            moving: [0.0; 4],
            keys: 0.0,
            volume: 1.0,
        });
        Some(place)
    }

    /// Lets a note go that has ended.
    pub fn end(&mut self, note: &Played) {
        if let Some(place) = self.place(note) {
            self.free(place);
        }
    }

    /// The place of a note.
    pub fn place(&self, note: &Played) -> Option<usize> {
        self.notes
            .iter()
            .position(|live| live.is_some_and(|live| live.note.place == note.place))
    }

    /// The note at a place.
    pub fn at(&self, place: usize) -> Option<&Live> {
        self.notes.get(place)?.as_ref()
    }

    /// The same, to change.
    pub fn at_mut(&mut self, place: usize) -> Option<&mut Live> {
        self.notes.get_mut(place)?.as_mut()
    }

    /// How many places there are.
    pub fn places(&self) -> usize {
        self.notes.len()
    }

    /// Modulates a part's parameter, by its index among them, for the note at a place.
    pub fn modulate(&mut self, place: usize, part: usize, parameter: usize, amount: f64) {
        if part >= self.parts || parameter >= PartParameter::COUNT {
            return;
        }
        let pair = place * self.parts + part;
        if let (Some(own), Some(held)) = (
            self.own.get_mut(pair),
            self.amounts.get_mut(pair * PartParameter::COUNT + parameter),
        ) && held.to_bits() != amount.to_bits()
        {
            *held = amount;
            *own = Own {
                any: true,
                changed: true,
            };
        }
    }

    /// The amounts of a part's parameters that the note at a place has of its own, NaN where it
    /// has none; none where it has none at all.
    pub fn amounts(&self, place: usize, part: usize) -> Option<&[f64]> {
        let pair = place * self.parts + part;
        self.own.get(pair).filter(|own| own.any)?;
        let first = pair * PartParameter::COUNT;
        self.amounts.get(first..first + PartParameter::COUNT)
    }

    /// The next note, by its part and itself, whose own amounts have changed since the engine was
    /// told of them, as it is now.
    pub fn changed(&mut self) -> Option<(usize, Played)> {
        let pair = self.own.iter().position(|own| own.changed)?;
        self.own[pair].changed = false;
        let note = self.notes[pair / self.parts].as_ref()?.note;
        Some((pair % self.parts, note))
    }

    /// Whether there is one.
    pub fn has_changed(&self) -> bool {
        self.own.iter().any(|own| own.changed)
    }

    /// Frees a place.
    fn free(&mut self, place: usize) {
        self.notes[place] = None;
        for pair in place * self.parts..(place + 1) * self.parts {
            if core::mem::take(&mut self.own[pair]).any {
                let first = pair * PartParameter::COUNT;
                self.amounts[first..first + PartParameter::COUNT].fill(f64::NAN);
            }
        }
    }
}

/// So many of a value, none where the memory cannot be had.
fn filled<T: Clone>(count: usize, value: T) -> Option<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(count).ok()?;
    values.resize(count, value);
    Some(values)
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A part's slots (docs/MATH.md §13.2), and which of them are awake.
//!
//! A slot rests once its voice's note has ended, or while it has had none: each
//! sample would then find the voice not sounding, give 0 for it and leave it as it is (MATH
//! §13.4), so that the engine passes the slot over, sample after sample,
//! whatever its number. Whatever changes a slot wakes it: a slot is given to be
//! changed by [`Slots::wake`] alone, and the engine's own work of a sample, by
//! [`Slots::each`] and [`Slots::at`], takes the slots that are awake.

use core::ops::Deref;

use super::{Played, Slot, zeros};
use crate::configuration::Refusal;
use crate::time::Instant;

/// A part's slots, twice `voice.count` of them, and those that are awake.
#[derive(Debug)]
pub(super) struct Slots {
    /// The slots, in their order.
    items: Vec<Slot>,
    /// The indices of those that are awake, ascending, with room for each.
    awake: Vec<usize>,
}

impl Slots {
    /// Slots that rest, none of whose voices has had a note, or
    /// [`Refusal::Memory`] where the room for their indices cannot be had.
    pub(super) fn new(items: Vec<Slot>) -> Result<Self, Refusal> {
        let mut awake = zeros(items.len(), 0)?;
        awake.clear();
        Ok(Self { items, awake })
    }

    /// How many of them come first for a note: `voice.count`. The others are for the notes that
    /// come while voices in these fade out.
    pub(super) const fn own(&self) -> usize {
        self.items.len() / 2
    }

    /// A slot to be changed at an instant, awake from there on; none beyond
    /// them.
    pub(super) fn wake(&mut self, slot: usize) -> Option<&mut Slot> {
        let given = self.items.get_mut(slot)?;
        if let Err(place) = self.awake.binary_search(&slot) {
            self.awake.insert(place, slot);
        }
        Some(given)
    }

    /// Whether every slot rests.
    pub(super) const fn rest(&self) -> bool {
        self.awake.is_empty()
    }

    /// How many are awake.
    pub(super) const fn awake(&self) -> usize {
        self.awake.len()
    }

    /// The slots that are awake, in their order, with their indices.
    pub(super) fn awakes(&self) -> impl Iterator<Item = (usize, &Slot)> {
        self.awake
            .iter()
            .filter_map(|&index| Some((index, self.items.get(index)?)))
    }

    /// Each slot that is awake, in their order, with its index.
    pub(super) fn each(&mut self, mut visit: impl FnMut(usize, &mut Slot)) {
        for &index in &self.awake {
            if let Some(slot) = self.items.get_mut(index) {
                visit(index, slot);
            }
        }
    }

    /// One that is awake, by its index.
    pub(super) fn at(&mut self, slot: usize) -> Option<&mut Slot> {
        self.items.get_mut(slot)
    }

    /// Each slot that is awake, in their order, those that `rests` says to rest
    /// from here on.
    pub(super) fn settle(&mut self, mut rests: impl FnMut(&mut Slot) -> bool) {
        let items = &mut self.items;
        self.awake
            .retain(|&slot| items.get_mut(slot).is_some_and(|slot| !rests(slot)));
    }

    /// Lets go of the note of the first slot whose voice has ended, at rest or awake, and
    /// gives it; none where each has let go of its own.
    pub(super) fn let_go(&mut self) -> Option<Played> {
        self.items
            .iter_mut()
            .find(|slot| slot.note.is_some() && slot.free())?
            .note
            .take()
    }

    /// Takes each slot back to one whose voice has had no note, from an instant
    /// on, at rest.
    pub(super) fn reset(&mut self, at: Instant) {
        self.awake.clear();
        for slot in &mut self.items {
            slot.reset(at);
        }
    }
}

/// A copy keeps the room of the indices, which a slot that wakes needs.
impl Clone for Slots {
    fn clone(&self) -> Self {
        let mut awake = Vec::with_capacity(self.items.len());
        awake.extend_from_slice(&self.awake);
        Self {
            items: self.items.clone(),
            awake,
        }
    }
}

impl Deref for Slots {
    type Target = [Slot];

    fn deref(&self) -> &[Slot] {
        &self.items
    }
}

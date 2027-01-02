// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user has done to the values, one step after another, so that it can be taken back and done again (docs/UI.md
//! §4.7). It belongs to the state whose values those are, and lasts as long as that, whether an editor is open or not.

use std::collections::BTreeMap;

use crate::parameters::Parameter;

/// Where a value belongs: to the state of this number, of those that a plugin was given, and in it to the patch of this
/// number, of those that messages have given its part since.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Origin {
    /// The state.
    pub state: u64,
    /// The patch, 0 for what belongs to no part.
    pub patch: u64,
}

/// A value that has been moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    /// Whose it is.
    pub parameter: Parameter,
    /// Where it belongs.
    pub origin: Origin,
    /// What it was, and what it is since.
    pub values: [f64; 2],
}

impl Change {
    /// Whether it is another one than it was.
    #[must_use]
    pub const fn is_one(&self) -> bool {
        self.values[0].to_bits() != self.values[1].to_bits()
    }
}

/// Another name of a part's patch, or another graph that a user has drawn for it, which the desk keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
    pub part: usize,
    /// Where the patch belongs.
    pub origin: Origin,
    /// The numbers of the one before and of the one since, among those of the desk.
    pub numbers: [u64; 2],
}

/// One thing that a user has done: each value that it has moved, the name that it has written and the graph that it has
/// drawn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    changes: Vec<Change>,
    renaming: Option<Kept>,
    redrawing: Option<Kept>,
}

impl Step {
    /// Notes that a value has been moved, from where it was before the step's first movement of it.
    pub(crate) fn note(&mut self, change: Change) {
        let of = |own: &Change| (own.parameter, own.origin);
        match self.changes.iter_mut().find(|own| of(own) == of(&change)) {
            Some(own) => own.values[1] = change.values[1],
            None => self.changes.push(change),
        }
    }

    /// Notes that a patch has another name.
    pub(crate) const fn rename(&mut self, renaming: Kept) {
        self.renaming = Some(renaming);
    }

    /// Notes that one has another graph, from the one that it had before the step's first.
    pub(crate) fn redraw(&mut self, redrawing: Kept) {
        let first = self
            .redrawing
            .filter(|own| (own.part, own.origin) == (redrawing.part, redrawing.origin));
        let before = first.map_or(redrawing.numbers[0], |own| own.numbers[0]);
        self.redrawing = Some(Kept {
            numbers: [before, redrawing.numbers[1]],
            ..redrawing
        });
    }

    /// Leaves out what a condition on where it belongs does not hold for, by the part of which it is.
    fn retain(&mut self, mut holds: impl FnMut(Option<usize>, Origin) -> bool) {
        self.changes.retain(|own| holds(part_of(own.parameter), own.origin));
        for kept in [&mut self.renaming, &mut self.redrawing] {
            *kept = kept.filter(|own| holds(Some(own.part), own.origin));
        }
    }

    /// Leaves out what does not belong to a state.
    pub(crate) fn leave(&mut self, state: u64) {
        self.retain(|_, origin| origin.state == state);
    }

    /// The values that it has moved.
    #[must_use]
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The name that it has written.
    pub(crate) const fn renaming(&self) -> Option<Kept> {
        self.renaming
    }

    /// The graph that it has drawn.
    pub(crate) const fn redrawing(&self) -> Option<Kept> {
        self.redrawing
    }

    /// The part to which it was done, the first of them where there are several; none where it was done to what belongs to
    /// no part.
    #[must_use]
    pub fn part(&self) -> Option<usize> {
        let kept = self.renaming.or(self.redrawing).map(|own| own.part);
        kept.or_else(|| part_of(self.changes.first()?.parameter))
    }

    /// Whether what it was done to is there where there are so many parts.
    fn is_of(&self, parts: usize) -> bool {
        self.part().is_none_or(|part| part < parts)
    }

    /// Whether there is nothing in it, or every value has come back to where it was.
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.renaming.is_none() && self.redrawing.is_none() && !self.changes.iter().any(Change::is_one)
    }
}

/// The part to which a parameter belongs.
fn part_of(parameter: Parameter) -> Option<usize> {
    match parameter {
        Parameter::Part(part, _) => Some(usize::from(part)),
        _ => None,
    }
}

/// The steps that there are in a state.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Steps {
    done: Vec<Step>,
    /// Those that have been taken back, the last of which was the first to go.
    undone: Vec<Step>,
    /// The number of the patch of each part that has been given another one.
    patches: BTreeMap<usize, u64>,
}

impl Steps {
    /// Keeps a step, but for what has come back to where it was, and for what belongs to another patch than its part has now.
    /// Those that were taken back can not be done again after it.
    pub(crate) fn keep(&mut self, mut step: Step) {
        let now = |part| self.patches.get(&part).copied().unwrap_or(0);
        step.changes.retain(Change::is_one);
        step.retain(|part, origin| origin.patch == part.map_or(0, now));
        if !step.is_none() {
            self.undone.clear();
            self.done.push(step);
        }
    }

    /// Notes that messages have given a part the patch of a number, and forgets what was done to the one before.
    pub(crate) fn renew(&mut self, part: usize, patch: u64) {
        self.patches.insert(part, patch);
        for steps in [&mut self.done, &mut self.undone] {
            steps.retain_mut(|step| {
                step.retain(|own, _| own != Some(part));
                !step.is_none()
            });
        }
    }

    /// The last one that was done to what there is where there are so many parts, which is taken back. One that was done to
    /// a part that is not there waits until it is again, as nothing that is done to another has to do with it.
    pub(crate) fn back(&mut self, parts: usize) -> Option<Step> {
        Self::goes(&mut self.done, &mut self.undone, parts)
    }

    /// The last one of these that was taken back, which is done again.
    pub(crate) fn forth(&mut self, parts: usize) -> Option<Step> {
        Self::goes(&mut self.undone, &mut self.done, parts)
    }

    /// Takes the last step of so many parts from the one side to the other.
    fn goes(from: &mut Vec<Step>, to: &mut Vec<Step>, parts: usize) -> Option<Step> {
        let step = from.remove(from.iter().rposition(|step| step.is_of(parts))?);
        to.push(step.clone());
        Some(step)
    }

    /// How many there are to take back, and to do again, where there are so many parts.
    pub(crate) fn count(&self, parts: usize) -> [usize; 2] {
        [&self.done, &self.undone].map(|steps| steps.iter().filter(|step| step.is_of(parts)).count())
    }

    /// How many operators the values are of that they have moved, at the most.
    pub(crate) fn operators(&self) -> usize {
        let steps = self.done.iter().chain(&self.undone);
        let every = steps.flat_map(Step::changes).map(|change| change.parameter.operators());
        every.max().unwrap_or(0)
    }
}

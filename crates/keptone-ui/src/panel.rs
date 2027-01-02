// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The panels of the operators (docs/UI.md §2.3): each has what the inspector has of one operator, in a box that a user
//! puts where they like, so that several operators lie side by side.

use crate::inspector::{HEAD, Inspector, WIDTH};
use keptone_math::MinMax;

/// What stays free between two panels, and about them.
const APART: f64 = 8.0;
/// How far one lies from the one that it would hide.
const STEP: f64 = 24.0;
/// The least that a panel has below its head.
const LEAST: f64 = 60.0;

/// The panel of an operator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Panel {
    /// Whose it is: the part, and the operator.
    part: usize,
    operator: usize,
    /// Its upper left corner as the user has put it, and its height.
    at: [f64; 2],
    high: f64,
    is_open: bool,
    is_folded: bool,
    inspector: Inspector,
}

impl Panel {
    /// The operator whose it is.
    #[must_use]
    pub const fn operator(&self) -> usize {
        self.operator
    }

    /// Whether nothing is there of it but its head.
    #[must_use]
    pub const fn is_folded(&self) -> bool {
        self.is_folded
    }

    /// What it shows below that.
    pub const fn inspector(&mut self) -> &mut Inspector {
        &mut self.inspector
    }

    /// Has it lie at another place, or as near to that as there is room.
    pub const fn go_to(&mut self, at: [f64; 2]) {
        self.at = at;
    }

    /// Gives it another height, or as much of that as there is something to show and room.
    pub const fn stretch(&mut self, high: f64) {
        self.high = high;
    }

    /// Where it lies in the room that there is, which it never leaves, with so much to show as a whole.
    #[must_use]
    pub fn place(&self, [left, top, wide, high]: [f64; 4], whole: f64) -> [f64; 4] {
        let own = if self.is_folded {
            HEAD
        } else {
            self.high.at_least(HEAD + LEAST).at_most(whole).at_most(high)
        };
        let within = |at: f64, from: f64, room: f64| at.at_most(from + room).at_least(from);
        [
            within(self.at[0], left, wide - WIDTH),
            within(self.at[1], top, high - own),
            WIDTH,
            own,
        ]
    }
}

/// Those of an editor, each above those before it. One that has been closed keeps its place, where it opens again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Panels(Vec<Panel>);

impl Panels {
    fn find(&self, part: usize, operator: usize) -> Option<usize> {
        self.0
            .iter()
            .position(|panel| (panel.part, panel.operator) == (part, operator))
    }

    /// That of an operator, where there is one that is open.
    pub fn of(&mut self, part: usize, operator: usize) -> Option<&mut Panel> {
        let at = self.find(part, operator)?;
        self.0.get_mut(at).filter(|panel| panel.is_open)
    }

    /// Those of a part that are open, from the lowest one on.
    pub fn of_part(&mut self, part: usize) -> impl Iterator<Item = &mut Panel> {
        self.0
            .iter_mut()
            .filter(move |panel| panel.is_open && panel.part == part)
    }

    /// Opens that of an operator, above the others: where it has been, and one that is new where there is none yet.
    pub fn open(&mut self, part: usize, operator: usize, graph: [f64; 4]) {
        let mut panel = if let Some(at) = self.find(part, operator) {
            self.0.remove(at)
        } else {
            Panel {
                part,
                operator,
                at: self.free(part, graph),
                high: 2.0f64.mul_add(-APART, graph[3]),
                is_open: false,
                is_folded: false,
                inspector: Inspector::default(),
            }
        };
        (panel.is_open, panel.is_folded) = (true, false);
        self.0.push(panel);
    }

    /// Where no other one of a part lies: beside those that are open, from the left of the graph on for as long as there is
    /// room, and then a bit lower.
    fn free(&self, part: usize, [left, top, wide, _]: [f64; 4]) -> [f64; 2] {
        let columns = ((wide - APART) / (WIDTH + APART)).floor().at_least(1.0);
        let is_free = |at: &[f64; 2]| {
            let mut open = self.0.iter().filter(|panel| panel.is_open && panel.part == part);
            !open.any(|panel| (panel.at[0] - at[0]).hypot(panel.at[1] - at[1]) < 0.5 * STEP)
        };
        // More of them than there are panels.
        let mut places = (0..=self.0.len()).zip(0..=u32::MAX).map(|(_, n)| {
            let down = (f64::from(n) / columns).floor().mul_add(STEP, APART);
            let across = (f64::from(n) % columns).mul_add(WIDTH + APART, down);
            [left + across, top + down]
        });
        places.find(is_free).unwrap_or([left + APART, top + APART])
    }

    /// Closes those of operators after the first so many, which there are no more.
    pub fn confine(&mut self, operators: usize) {
        self.0.retain(|panel| panel.operator < operators);
    }

    /// Closes it.
    pub fn close(&mut self, part: usize, operator: usize) {
        self.of(part, operator)
            .into_iter()
            .for_each(|panel| panel.is_open = false);
    }

    /// Has it lie above the others.
    pub fn raise(&mut self, part: usize, operator: usize) {
        if let Some(at) = self.find(part, operator) {
            self.0[at..].rotate_left(1);
        }
    }

    /// Leaves nothing of it but its head, or has all of it again.
    pub fn fold(&mut self, part: usize, operator: usize) {
        self.of(part, operator)
            .into_iter()
            .for_each(|panel| panel.is_folded = !panel.is_folded);
    }
}

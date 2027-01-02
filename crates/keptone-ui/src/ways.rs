// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Where keys go in a frame (docs/UI.md §6): from one region of the editor to the next, and in each from one place to the
//! next in the order in which they are read, or to the row above and below. The places are those that the frame has noted
//! for the pointer, also what of them lies beyond the edge of a view that moves.

use crate::places::{Noted, Region};

/// Where a key goes, onwards where that is true and backwards where it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// To another region.
    Region(bool),
    /// To the next place in the order of reading.
    Along(bool),
    /// To the row below, or above.
    Across(bool),
    /// To the last one of the region, or to the first.
    End(bool),
}

/// The places of a region to which keys go, in rows one below another, each from the left on. What lies in a view may have
/// moved beyond what stands above that, and comes behind it all the same.
fn rows(places: &[Noted], region: Region) -> Vec<Vec<Noted>> {
    let middle = |own: &Noted| own.middle()[1];
    let top = |own: &Noted| own.view.map_or(f64::NEG_INFINITY, |[_, top, ..]| top);
    let own = |own: &&Noted| own.region == region && own.target.is_goal();
    let mut every: Vec<Noted> = places.iter().filter(own).copied().collect();
    every.sort_by(|one, other| {
        let views = top(one).total_cmp(&top(other));
        views.then_with(|| middle(one).total_cmp(&middle(other)))
    });
    let (mut rows, mut end): (Vec<Vec<Noted>>, f64) = (Vec::new(), f64::NEG_INFINITY);
    for own in every {
        // What has its middle beside the first one of a row lies in that.
        let is_beside = |row: &&mut Vec<Noted>| middle(&own) < end && top(&row[0]).total_cmp(&top(&own)).is_eq();
        if let Some(row) = rows.last_mut().filter(is_beside) {
            row.push(own);
        } else {
            end = own.whole[1] + own.whole[3];
            rows.push(vec![own]);
        }
    }
    for row in &mut rows {
        row.sort_by(|one, other| one.whole[0].total_cmp(&other.whole[0]));
    }
    rows
}

/// The regions to which keys go, in the order in which the frame has noted them.
fn regions(places: &[Noted]) -> Vec<Region> {
    let mut every = Vec::new();
    for own in places.iter().filter(|own| own.target.is_goal()) {
        if own.region != Region::Popover && !every.contains(&own.region) {
            every.push(own.region);
        }
    }
    every
}

/// The next one of so many on either side, and beyond the last one the first.
fn round(at: Option<usize>, count: usize, is_forth: bool) -> usize {
    match (at, is_forth) {
        (Some(at), true) if at + 1 < count => at + 1,
        (Some(at), false) if at > 0 => at - 1,
        (_, true) => 0,
        (_, false) => count.saturating_sub(1),
    }
}

/// Where a key goes from a place of a region, or from none; none where there is nowhere to go. In a region to which it comes
/// it goes to the last one of the others there in which it has been, and else to the first.
#[must_use]
pub fn go(places: &[Noted], from: Option<Noted>, way: Way, been: &[Noted]) -> Option<Noted> {
    let is_same = |one: &Noted, other: &Noted| (one.target, one.region) == (other.target, other.region);
    let into = |region: Region| {
        let rows = rows(places, region);
        let before = been
            .iter()
            .rev()
            .find_map(|own| rows.iter().flatten().find(|other| is_same(own, other)).copied());
        before.or_else(|| rows.first()?.first().copied())
    };
    let step_to_region = |is_forth| {
        let every = regions(places);
        let at = from.and_then(|from| every.iter().position(|own| *own == from.region));
        into(*every.get(round(at, every.len(), is_forth))?)
    };
    let Some(from) = from else {
        return step_to_region(!matches!(way, Way::Region(false)));
    };
    let rows = rows(places, from.region);
    let find = |row: &Vec<Noted>| row.iter().position(|own| is_same(own, &from));
    let at = rows
        .iter()
        .enumerate()
        .find_map(|(n, row)| Some((n, find(row)?)))
        .unwrap_or((0, 0));
    let own = match way {
        Way::Region(is_forth) => return step_to_region(is_forth),
        Way::Along(is_forth) => {
            let before = rows.iter().take(at.0).map(Vec::len).sum::<usize>() + at.1;
            let to = if is_forth {
                Some(before + 1)
            } else {
                before.checked_sub(1)
            };
            to.and_then(|to| rows.iter().flatten().nth(to))
        }
        Way::Across(is_forth) => {
            let to = if is_forth { Some(at.0 + 1) } else { at.0.checked_sub(1) };
            let apart = |own: &Noted| (own.whole[0] - from.whole[0]).abs();
            let row = to.and_then(|to| rows.get(to));
            row.and_then(|row| row.iter().min_by(|one, other| apart(one).total_cmp(&apart(other))))
        }
        Way::End(is_forth) => {
            let row = if is_forth { rows.last() } else { rows.first() };
            row.and_then(|row| if is_forth { row.last() } else { row.first() })
        }
    };
    own.copied()
}

/// The next one of a kind in a region in the order of reading, and beyond the last one the first.
pub fn next_of(places: &[Noted], from: Noted, is_forth: bool, is_one: impl Fn(&Noted) -> bool) -> Option<Noted> {
    let every: Vec<Noted> = rows(places, from.region).into_iter().flatten().filter(is_one).collect();
    let at = every.iter().position(|own| own.target == from.target);
    every.get(round(at, every.len(), is_forth)).copied()
}

/// What keys are about once the place is no longer there that they were about: what lies nearest to where that was in the
/// same region, or where that is gone what they have been about last of all that is still there.
#[must_use]
pub fn instead(places: &[Noted], gone: &Noted, been: &[Noted]) -> Option<Noted> {
    let apart = |own: &Noted| {
        let ([x, y], [to_x, to_y]) = (own.middle(), gone.middle());
        (x - to_x).hypot(y - to_y)
    };
    let beside = places
        .iter()
        .filter(|own| own.region == gone.region && own.target.is_goal());
    let nearest = beside.min_by(|one, other| apart(one).total_cmp(&apart(other)));
    let is_there = |own: &&Noted| {
        places
            .iter()
            .any(|other| (other.target, other.region) == (own.target, own.region))
    };
    nearest.or_else(|| been.iter().rev().find(is_there)).copied()
}

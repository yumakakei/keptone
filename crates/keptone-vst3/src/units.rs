// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The units under which a host shows the parameters (docs/DESIGN.md §7.4): each part and what of it
//! its parameters belong to, by their paths, and MIDI's channels, each with the list of its programs.

use keptone_host::groups;
use keptone_host::parameters::{Extent, Parameter};

use crate::abi;
use crate::parameters::{CHANNELS, Target};

/// The unit of all that is MIDI's, after the parts', of which there are fewer than 2¹⁴, each with 2¹⁶
/// identifiers for its own.
const MIDI: i32 = 1 << 30;

/// A unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    pub(crate) id: i32,
    /// The one in which it is.
    pub(crate) parent: i32,
    pub(crate) name: String,
    /// The list of its programs, if it has one.
    pub(crate) programs: Option<u8>,
}

/// The identifier of one of a part's groups.
fn of_part(part: u16, group: usize) -> i32 {
    // A part has fewer than 2¹⁵ of them.
    (i32::from(part) + 1) << 16 | i32::try_from(group).unwrap_or(0)
}

/// The unit of a channel.
pub(crate) fn of_channel(channel: u8) -> i32 {
    MIDI + 1 + i32::from(channel)
}

/// The unit to which a parameter belongs.
pub(crate) fn of(target: Target) -> i32 {
    match target {
        Target::Own(Parameter::Part(part, parameter)) => of_part(part, groups::of(parameter)),
        Target::Own(_) | Target::Attention => abi::ROOT_UNIT,
        Target::Moved(channel, _) | Target::Program(channel) => of_channel(channel),
    }
}

/// How many there are.
pub(crate) fn count(extent: Extent) -> usize {
    1 + usize::from(extent.parts()) * groups::count(extent) + 1 + usize::from(CHANNELS)
}

/// The one at a place: that in which all others are, the parts' and MIDI's.
pub(crate) fn at(place: usize, extent: Extent) -> Option<Unit> {
    let Some(place) = place.checked_sub(1) else {
        return Some(Unit {
            id: abi::ROOT_UNIT,
            parent: abi::NO_PARENT_UNIT,
            name: "Keptone".to_owned(),
            programs: None,
        });
    };
    let of_a_part = groups::count(extent);
    let of_parts = usize::from(extent.parts()) * of_a_part;
    if place < of_parts {
        let part = u16::try_from(place / of_a_part).ok()?;
        let group = groups::at(place % of_a_part, part, extent)?;
        return Some(Unit {
            id: of_part(part, place % of_a_part),
            parent: group.within.map_or(abi::ROOT_UNIT, |within| of_part(part, within)),
            name: group.name,
            programs: None,
        });
    }
    let Some(channel) = (place - of_parts).checked_sub(1) else {
        return Some(Unit {
            id: MIDI,
            parent: abi::ROOT_UNIT,
            name: "MIDI".to_owned(),
            programs: None,
        });
    };
    let channel = u8::try_from(channel).ok().filter(|&channel| channel < CHANNELS)?;
    Some(Unit {
        id: of_channel(channel),
        parent: MIDI,
        name: format!("Channel {}", channel + 1),
        programs: Some(channel),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_lies_in_the_unit_of_its_path() {
        for (parts, operators) in [(1, 6), (3, 6), (2, 9)] {
            let extent = Extent::new(parts, operators);
            let units: Vec<Unit> = (0..count(extent))
                .map(|place| at(place, extent).expect("a unit"))
                .collect();
            assert_eq!(at(units.len(), extent), None);
            let find = |id: i32| units.iter().find(|unit| unit.id == id).expect("a unit");
            for (place, unit) in units.iter().enumerate() {
                assert_eq!(units.iter().filter(|other| other.id == unit.id).count(), 1, "{unit:?}");
                assert!(!unit.name.is_empty(), "{unit:?}");
                if place > 0 {
                    // Its parent comes before it.
                    assert!(units[..place].contains(find(unit.parent)), "{unit:?}");
                }
            }
            let path = |mut id: i32| {
                let mut names = Vec::new();
                while id != abi::ROOT_UNIT {
                    let unit = find(id);
                    names.insert(0, unit.name.clone());
                    id = unit.parent;
                }
                names.join("/")
            };
            for place in 0..Target::count(extent) {
                let target = Target::at(place, extent).expect("a parameter");
                let expected = match target {
                    Target::Own(parameter) => parameter.path(),
                    Target::Moved(channel, _) | Target::Program(channel) => format!("MIDI/Channel {}", channel + 1),
                    Target::Attention => String::new(),
                };
                assert_eq!(path(of(target)), expected, "{target:?}");
            }
            let lists: Vec<u8> = units.iter().filter_map(|unit| unit.programs).collect();
            assert_eq!(lists, (0..16).collect::<Vec<_>>());
        }
    }
}

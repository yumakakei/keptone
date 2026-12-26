// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The units under which a host shows the parameters (docs/DESIGN.md §7.4): each part and what of it
//! its parameters belong to, by their paths, and MIDI's channels, each with the list of its programs.

use std::sync::LazyLock;

use keptone_host::parameters::Parameter;
use keptone_model::id::PartParameter;

use crate::abi;
use crate::parameters::{CHANNELS, Target};

/// The unit of all that is MIDI's, after the parts', of which there are fewer than 2¹⁶, each with 2⁸
/// identifiers for its own.
const MIDI: i32 = 1 << 24;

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

/// What of a part its parameters belong to, the same for every part.
#[derive(Debug)]
struct Tree {
    /// Each with its name and the place of the one in which it is, itself for the part's own, the
    /// first.
    nodes: Vec<(String, usize)>,
    /// The place among them of each parameter's, in the order of [`PartParameter::all`].
    places: Vec<usize>,
}

static TREE: LazyLock<Tree> = LazyLock::new(|| {
    let mut tree = Tree {
        nodes: vec![(String::new(), 0)],
        places: Vec::new(),
    };
    for parameter in PartParameter::all() {
        let path = Parameter::Part(0, parameter).path();
        // The part itself, and then what of it.
        let at = path.split('/').skip(1).fold(0, |parent, name| {
            let found = tree
                .nodes
                .iter()
                .position(|node| (node.0.as_str(), node.1) == (name, parent));
            found.unwrap_or_else(|| {
                tree.nodes.push((name.to_owned(), parent));
                tree.nodes.len() - 1
            })
        });
        tree.places.push(at);
    }
    tree
});

/// The identifier of what of a part lies at a place of the tree.
fn of_part(part: u16, node: usize) -> i32 {
    // The tree has some thirty nodes.
    (i32::from(part) + 1) << 8 | i32::try_from(node).unwrap_or(0)
}

/// The unit of a channel.
pub(crate) fn of_channel(channel: u8) -> i32 {
    MIDI + 1 + i32::from(channel)
}

/// The unit to which a parameter belongs.
pub(crate) fn of(target: Target) -> i32 {
    match target {
        Target::Own(Parameter::Part(part, parameter)) => {
            of_part(part, TREE.places.get(parameter.index()).copied().unwrap_or(0))
        }
        Target::Own(_) | Target::Attention => abi::ROOT_UNIT,
        Target::Moved(channel, _) | Target::Program(channel) => of_channel(channel),
    }
}

/// How many there are of so many parts.
pub(crate) fn count(parts: u16) -> usize {
    1 + usize::from(parts) * TREE.nodes.len() + 1 + usize::from(CHANNELS)
}

/// The one at a place: that in which all others are, the parts' and MIDI's.
pub(crate) fn at(place: usize, parts: u16) -> Option<Unit> {
    let of_parts = 1 + usize::from(parts) * TREE.nodes.len();
    let Some(place) = place.checked_sub(1) else {
        return Some(Unit {
            id: abi::ROOT_UNIT,
            parent: abi::NO_PARENT_UNIT,
            name: "Keptone".to_owned(),
            programs: None,
        });
    };
    if place + 1 < of_parts {
        let part = u16::try_from(place / TREE.nodes.len()).ok()?;
        let node = place % TREE.nodes.len();
        let (name, parent) = &TREE.nodes[node];
        return Some(Unit {
            id: of_part(part, node),
            parent: if node == 0 {
                abi::ROOT_UNIT
            } else {
                of_part(part, *parent)
            },
            name: if node == 0 {
                format!("Part {}", u32::from(part) + 1)
            } else {
                name.clone()
            },
            programs: None,
        });
    }
    let Some(channel) = (place + 1 - of_parts).checked_sub(1) else {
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
        for parts in [1, 3] {
            let units: Vec<Unit> = (0..count(parts))
                .map(|place| at(place, parts).expect("a unit"))
                .collect();
            assert_eq!(at(units.len(), parts), None);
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
            for place in 0..Target::count(parts) {
                let target = Target::at(place, parts).expect("a parameter");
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

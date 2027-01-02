// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What of a part its parameters belong to (docs/DESIGN.md §7.4), for the formats that number it, as VST3 its units and an
//! Audio Unit its clumps: the groups that the parameters' paths name ([`Parameter::path`]), one within another, the part
//! itself the first of them. Those of the operators after a voice's six come after all others, so that a group has the same
//! number however many operators there are.

use crate::parameters::{Extent, OF_A_VOICE, Parameter};
use keptone_model::id::{Area, PartParameter};
use std::ops::Range;
use std::sync::LazyLock;

/// A group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Its name.
    pub name: String,
    /// The number of the one in which it lies, none for the part itself.
    pub within: Option<usize>,
}

/// Those of a part whose patches have six operators.
#[derive(Debug)]
struct Groups {
    all: Vec<Group>,
    /// The number of each parameter's, in the order of [`PartParameter::all`].
    numbers: Vec<usize>,
    /// The numbers of OP1's own, itself the first, as which every other operator has some.
    operator: Range<usize>,
}

impl Groups {
    fn of(&self, parameter: PartParameter) -> usize {
        let index = parameter.index(OF_A_VOICE);
        index.and_then(|index| self.numbers.get(index).copied()).unwrap_or(0)
    }
}

static GROUPS: LazyLock<Groups> = LazyLock::new(|| {
    let mut own = Groups {
        all: vec![Group {
            name: String::new(),
            within: None,
        }],
        numbers: Vec::new(),
        operator: 0..0,
    };
    for parameter in PartParameter::all(OF_A_VOICE) {
        // The part itself, and then what of it.
        let path = Parameter::Part(0, parameter).path();
        let number = path.split('/').skip(1).fold(0, |within, name| {
            let group = Group {
                name: name.to_owned(),
                within: Some(within),
            };
            let found = own.all.iter().position(|other| *other == group);
            found.unwrap_or_else(|| {
                own.all.push(group);
                own.all.len() - 1
            })
        });
        own.numbers.push(number);
    }
    let of_the_first = (0..).map_while(|field| PartParameter::of_an_operator(0, field));
    let numbers: Vec<usize> = of_the_first.map(|parameter| own.of(parameter)).collect();
    if let (Some(first), Some(last)) = (numbers.iter().min(), numbers.iter().max()) {
        own.operator = *first..last + 1;
    }
    own
});

/// How many each part has.
#[must_use]
pub fn count(extent: Extent) -> usize {
    GROUPS.all.len() + GROUPS.operator.len() * (extent.operators() - OF_A_VOICE)
}

/// The number of the one to which a parameter belongs.
#[must_use]
pub fn of(parameter: PartParameter) -> usize {
    let further = parameter.of_operator().filter(|own| own.0 >= OF_A_VOICE);
    if let Some((operator, field)) = further {
        let first = &GROUPS.operator;
        let own = PartParameter::of_an_operator(0, field).map_or(first.start, |alike| GROUPS.of(alike));
        return GROUPS.all.len() + first.len() * (operator - OF_A_VOICE) + own - first.start;
    }
    // Every edge lies with the first.
    let alike = PartParameter::of_edge(0, 0).filter(|_| parameter.area() == Area::Graph);
    GROUPS.of(alike.unwrap_or(parameter))
}

/// The one of a number, in the part of an index.
#[must_use]
pub fn at(number: usize, part: u16, extent: Extent) -> Option<Group> {
    if number == 0 {
        return Some(Group {
            name: format!("Part {}", u32::from(part) + 1),
            within: None,
        });
    }
    let Some(place) = number.checked_sub(GROUPS.all.len()) else {
        return GROUPS.all.get(number).cloned();
    };
    if number >= count(extent) {
        return None;
    }
    // As those of the first operator.
    let first = &GROUPS.operator;
    let (operator, own) = (OF_A_VOICE + place / first.len(), place % first.len());
    if own == 0 {
        return Some(Group {
            name: format!("OP{}", operator + 1),
            within: Some(0),
        });
    }
    let alike = GROUPS.all.get(first.start + own)?;
    Some(Group {
        name: alike.name.clone(),
        within: alike.within.map(|within| number - own + within - first.start),
    })
}

/// The path of the parameters of a group: its name, and before it those of the ones in which it lies, `/` between them.
#[must_use]
pub fn path(number: usize, part: u16, extent: Extent) -> Option<String> {
    let Group { name, within } = at(number, part, extent)?;
    let Some(within) = within else {
        return Some(name);
    };
    Some(format!("{}/{name}", path(within, part, extent)?))
}

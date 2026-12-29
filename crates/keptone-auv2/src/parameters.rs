// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameters as an Audio Unit has them (docs/DESIGN.md §7.4): their information, and the clumps
//! under which a host shows them, one for each path.

use std::sync::LazyLock;

use keptone_host::parameters::Parameter;
use keptone_host::plugin::Shape;
use keptone_model::id::{Area, Kind, PartParameter};

use crate::abi::{AudioUnitParameterInfo, flag, unit};
use crate::foundation;

/// What of a part its parameters belong to, the same for every part.
#[derive(Debug)]
struct Clumps {
    /// The first parameter of each.
    first: Vec<PartParameter>,
    /// The place among them of each parameter's, in the order of [`PartParameter::all`].
    places: Vec<usize>,
}

static CLUMPS: LazyLock<Clumps> = LazyLock::new(|| {
    let path = |parameter| Parameter::Part(0, parameter).path();
    let mut clumps = Clumps {
        first: Vec::new(),
        places: Vec::new(),
    };
    for parameter in PartParameter::all() {
        let own = path(parameter);
        let found = clumps.first.iter().position(|&first| path(first) == own);
        clumps.places.push(found.unwrap_or(clumps.first.len()));
        if found.is_none() {
            clumps.first.push(parameter);
        }
    }
    clumps
});

/// The clump of a parameter, none for one that belongs to no part. A clump of 0 is the system's.
fn clump(parameter: Parameter) -> Option<u32> {
    let Parameter::Part(part, of) = parameter else {
        return None;
    };
    let place = CLUMPS.places.get(of.index())?;
    u32::try_from(1 + usize::from(part) * CLUMPS.first.len() + place).ok()
}

/// The name of a clump of so many parts', the path of its parameters.
pub(crate) fn clump_name(clump: u32, parts: u16) -> Option<String> {
    let place = usize::try_from(clump).ok()?.checked_sub(1)?;
    let part = u16::try_from(place / CLUMPS.first.len())
        .ok()
        .filter(|&part| part < parts)?;
    let first = CLUMPS.first[place % CLUMPS.first.len()];
    Some(Parameter::Part(part, first).path())
}

/// The parameters that a host sees: those of a supplement alone where the part's patch has one.
pub(crate) fn listed(shape: &Shape) -> impl Iterator<Item = Parameter> {
    Parameter::all(shape.parts).filter(|parameter| match parameter {
        Parameter::Part(part, of) if of.area() == Area::Supplement => {
            shape.supplements.get(usize::from(*part)) == Some(&true)
        }
        _ => true,
    })
}

/// What a parameter is, whose name the host is to let go of; none where there is no memory for that.
pub(crate) fn info(parameter: Parameter) -> Option<AudioUnitParameterInfo> {
    let mut flags = flag::HAS_CF_NAME_STRING
        | flag::CF_NAME_RELEASE
        | flag::VALUES_HAVE_STRINGS
        | flag::IS_READABLE
        | flag::IS_WRITABLE;
    if parameter.is_number() {
        flags |= flag::CAN_RAMP | flag::IS_HIGH_RESOLUTION;
    }
    let clump = clump(parameter);
    if clump.is_some() {
        flags |= flag::HAS_CLUMP;
    }
    let (least, most) = parameter.range();
    Some(AudioUnitParameterInfo {
        name: [0; 52],
        unit_name: core::ptr::null(),
        clump_id: clump.unwrap_or(0),
        cf_name_string: foundation::text(&parameter.name())?.give(),
        unit: match (parameter, parameter.kind()) {
            (Parameter::Gain, _) => unit::LINEAR_GAIN,
            (Parameter::A4, _) => unit::HERTZ,
            (Parameter::MasterTune, _) => unit::CENTS,
            (_, Kind::Switch) => unit::BOOLEAN,
            _ if parameter.is_number() => unit::GENERIC,
            _ => unit::INDEXED,
        },
        min_value: parameter.narrowed(least),
        max_value: parameter.narrowed(most),
        default_value: parameter.narrowed(parameter.initial()),
        flags,
    })
}

/// The names of the values of a parameter, none where they have none.
pub(crate) fn names(parameter: Parameter) -> Option<&'static [&'static str]> {
    match parameter.kind() {
        Kind::Choice(names) => Some(names),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn every_parameter_lies_in_the_clump_of_its_path() {
        for parts in [1, 3] {
            let mut clumps = HashMap::new();
            for place in 0..Parameter::count(parts) {
                let parameter = Parameter::at(place, parts).expect("a parameter");
                let path = parameter.path();
                match clump(parameter) {
                    Some(clump) => {
                        assert!(clump > 0, "{parameter:?}");
                        assert_eq!(clump_name(clump, parts), Some(path.clone()), "{parameter:?}");
                        assert_eq!(*clumps.entry(path).or_insert(clump), clump, "{parameter:?}");
                    }
                    None => assert_eq!(path, "", "{parameter:?}"),
                }
            }
            // As many as there are paths, and no more have a name.
            let count = u32::try_from(clumps.len()).expect("a small number");
            assert!((1..=count).all(|clump| clump_name(clump, parts).is_some()));
            assert_eq!(
                [0, count + 1, u32::MAX].map(|clump| clump_name(clump, parts)),
                [None, None, None]
            );
        }
    }
}

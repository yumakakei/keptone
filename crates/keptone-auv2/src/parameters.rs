// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameters as an Audio Unit has them (docs/DESIGN.md §7.4): their information, and the clumps
//! under which a host shows them, one for each path.

use keptone_host::groups;
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::Shape;
use keptone_model::id::{Area, Kind};

use crate::abi::{AudioUnitParameterInfo, flag, unit};
use crate::foundation;

/// The clump of a parameter, which is the number of its group in its part and that of the part from 2¹⁶ on: none for one that
/// belongs to no part. A clump of 0 is the system's.
fn clump(parameter: Parameter) -> Option<u32> {
    let Parameter::Part(part, of) = parameter else {
        return None;
    };
    // A part has fewer than 2¹⁵ groups.
    Some((u32::from(part) + 1) << 16 | u32::try_from(groups::of(of)).ok()?)
}

/// The name of a clump, the path of its parameters.
pub(crate) fn clump_name(clump: u32, extent: Extent) -> Option<String> {
    let part = u16::try_from((clump >> 16).checked_sub(1)?).ok()?;
    let group = usize::try_from(clump & 0xffff).ok()?;
    groups::path(group, part, extent).filter(|_| part < extent.parts())
}

/// The parameters that a host sees: those of a supplement alone where the part's patch has one.
pub(crate) fn listed(shape: &Shape) -> impl Iterator<Item = Parameter> {
    Parameter::all(shape.extent).filter(|parameter| match parameter {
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
        for (parts, operators) in [(1, 6), (3, 6), (2, 9)] {
            let extent = Extent::new(parts, operators);
            let mut clumps = HashMap::new();
            for parameter in Parameter::all(extent) {
                let path = parameter.path();
                match clump(parameter) {
                    Some(clump) => {
                        assert!(clump > 0, "{parameter:?}");
                        assert_eq!(clump_name(clump, extent), Some(path.clone()), "{parameter:?}");
                        assert_eq!(*clumps.entry(path).or_insert(clump), clump, "{parameter:?}");
                    }
                    None => assert_eq!(path, "", "{parameter:?}"),
                }
            }
            // As many as there are paths, and no others have a name.
            let named = (0..=u32::from(extent.parts()) + 1).flat_map(|part| (0..100).map(move |own| part << 16 | own));
            let named = named.filter(|clump| clump_name(*clump, extent).is_some());
            assert_eq!(named.count(), clumps.len());
            assert_eq!(clump_name(u32::MAX, extent), None);
        }
    }
}

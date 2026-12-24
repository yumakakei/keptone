// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The answers to dump requests (docs/DESIGN.md §11.2), on the main thread.

use keptone_model::dx7ii::FractionalScaling;
use keptone_model::patch::Patch;
use keptone_model::state::{State, Stored};
use keptone_model::supplement::Supplement;
use keptone_model::syx::{self, Request, Requested};
use keptone_model::voice::Voice;

use crate::sysex::export;

/// The data format names of a fractional scaling's universal bulk dumps, the one of a part's
/// patch and those of the memory's.
const SCALING: [&[u8; 6]; 2] = [b"FKSYE ", b"FKSYC "];

/// The dump that answers a request that came to a group, with the data of the first part that is
/// on and receives the channel that it names, or, whatever channel that is, of the 32 voices of the
/// block of the memory that the system set-up has sent, VOICE INIT for those that it does not hold;
/// and what the dump does not hold of them as they are, in words. None where the request is for a
/// part's data and no part receives the channel, and where there is no such data: a supplement or a
/// fractional scaling that the patch has not, or one of the 32.
pub(crate) fn answer(request: &Request, group: u8, state: &State) -> Option<(Vec<u8>, Option<String>)> {
    let (channel, export) = (request.channel, export(state.settings()));
    let patch = || {
        let mut parts = state.parts().iter();
        let part = parts.find(|part| part.receives((group & 15) << 4 | channel.get()));
        part.map(|part| &part.patch)
    };
    let memory = || {
        let first = state.system.transmit_block.first_place();
        state.memory.iter().skip(first).map(Stored::value)
    };
    let (bytes, rounded, rest) = match request.requested {
        Requested::Voice => {
            let (bytes, loss) = syx::write_voice(&patch()?.voice, channel, export);
            (bytes, loss.rounded.len(), [loss.switched_off.len(), loss.renamed.len()])
        }
        Requested::Bank => {
            let mut voices = memory().map(|patch| patch.voice.clone());
            let voices: [Voice; 32] = std::array::from_fn(|_| voices.next().unwrap_or_else(Voice::init));
            let (bytes, loss) = syx::write_bank(&voices, channel, export);
            (bytes, loss.rounded.len(), [loss.switched_off.len(), loss.renamed.len()])
        }
        Requested::Supplement => {
            let (bytes, rounded) = syx::write_supplement(patch()?.supplement.as_ref()?, channel, export);
            (bytes, rounded.len(), [0; 2])
        }
        Requested::Supplements => {
            let supplements: Vec<Supplement> = first(memory(), |patch| patch.supplement.clone())?;
            let (bytes, rounded) = syx::write_supplements(&supplements.try_into().ok()?, channel, export);
            (bytes, rounded.len(), [0; 2])
        }
        Requested::Universal { format, .. } if format.bytes() == *SCALING[0] => {
            let scaling = patch()?.fractional_scaling.as_ref()?;
            let (bytes, rounded) = syx::write_fractional_scaling(scaling, channel, export);
            (bytes, rounded.len(), [0; 2])
        }
        Requested::Universal { format, .. } if format.bytes() == *SCALING[1] => {
            let scalings: Vec<FractionalScaling> = first(memory(), |patch| patch.fractional_scaling.clone())?;
            let (bytes, rounded) = syx::write_fractional_scalings(&scalings, channel, export);
            (bytes, rounded.len(), [0; 2])
        }
        Requested::Performance | Requested::Performances | Requested::Condition | Requested::Universal { .. } => {
            return None;
        }
    };
    let [switched, renamed] = rest;
    let lines = [
        (rounded, "values that are not steps of its format"),
        (switched, "voices with an operator switched off"),
        (renamed, "names that do not fit ten characters of ASCII"),
    ];
    let said: Vec<String> = lines
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, of)| format!("{count} {of}"))
        .collect();
    let lost = (!said.is_empty()).then(|| format!("the dump sent does not hold as they are {}", said.join(", ")));
    Some((bytes, lost))
}

/// What the first 32 of the patches of a memory's have, none where one of them has it not.
fn first<'a, T>(patches: impl Iterator<Item = &'a Patch>, of: impl Fn(&Patch) -> Option<T>) -> Option<Vec<T>> {
    let found: Option<Vec<T>> = patches.take(32).map(of).collect();
    found.filter(|found| found.len() == 32)
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The answers to dump requests (docs/DESIGN.md §11.2), on the main thread.

use keptone_model::arrangement::Lost;
use keptone_model::dx7ii::FractionalScaling;
use keptone_model::patch::Patch;
use keptone_model::state::{State, Stored};
use keptone_model::supplement::Supplement;
use keptone_model::syx::{self, Channel, Instrument, KeptPerformance, KeptSetup, Request, Requested, SetupForm};
use keptone_model::voice::Voice;

use crate::sysex::Rules;
use crate::values::Values;

/// The data format names of a fractional scaling's universal bulk dumps, the one of a part's
/// patch and those of the memory's.
const SCALING: [&[u8; 6]; 2] = [b"FKSYE ", b"FKSYC "];

/// The dump that answers a request that came to a group, with the data of the first part that is
/// on and receives the channel that it names, or, whatever channel that is, of the 32 voices of the
/// block of the memory that the system set-up has sent, VOICE INIT for those that it does not hold;
/// and what the dump does not hold of them as they are, in words. None where the request is for a
/// part's data and no part receives the channel, and where there is no such data: a supplement or a
/// fractional scaling that the patch has not, or one of the 32.
///
/// A request for a performance or for a system set-up is answered with what the parts and Keptone's
/// own set-up, those of `values`, give back (docs/DESIGN.md §11.7), and one for the memory of
/// performances with those of the instrument that it holds, each whatever channel it names.
pub(crate) fn answer(request: &Request, group: u8, state: &State, values: &Values) -> Option<(Vec<u8>, Vec<String>)> {
    let channel = request.channel;
    let rules = Rules::of(state.settings());
    if let Some(asked) = Asked::of(request.requested) {
        return asked.answer(channel, rules, values);
    }
    let export = rules.export;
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
            let (voice, is_whole) = patch()?.as_voice();
            let (bytes, loss) = syx::write_voice(&voice, channel, export);
            let rest = [loss.switched_off.len(), loss.renamed.len(), usize::from(!is_whole)];
            (bytes, loss.rounded.len(), rest)
        }
        Requested::Bank => {
            let (mut patches, mut others) = (memory(), 0);
            let voices: [Voice; 32] = std::array::from_fn(|_| {
                let Some((voice, is_whole)) = patches.next().map(Patch::as_voice) else {
                    return Voice::init();
                };
                others += usize::from(!is_whole);
                voice.into_owned()
            });
            let (bytes, loss) = syx::write_bank(&voices, channel, export);
            let rest = [loss.switched_off.len(), loss.renamed.len(), others];
            (bytes, loss.rounded.len(), rest)
        }
        Requested::Supplement => {
            let (bytes, rounded) = syx::write_supplement(patch()?.supplement.as_ref()?, channel, export);
            (bytes, rounded.len(), [0; 3])
        }
        Requested::Supplements => {
            let supplements: Vec<Supplement> = first(memory(), |patch| patch.supplement.clone())?;
            let (bytes, rounded) = syx::write_supplements(&supplements.try_into().ok()?, channel, export);
            (bytes, rounded.len(), [0; 3])
        }
        Requested::Universal { format, .. } if format.bytes() == *SCALING[0] => {
            let scaling = patch()?.fractional_scaling.as_ref()?;
            let (bytes, rounded) = syx::write_fractional_scaling(scaling, channel);
            (bytes, rounded.len(), [0; 3])
        }
        Requested::Universal { format, .. } if format.bytes() == *SCALING[1] => {
            let scalings: Vec<FractionalScaling> = first(memory(), |patch| patch.fractional_scaling.clone())?;
            let (bytes, rounded) = syx::write_fractional_scalings(&scalings, channel);
            (bytes, rounded.len(), [0; 3])
        }
        Requested::Performance | Requested::Performances | Requested::Condition | Requested::Universal { .. } => {
            return None;
        }
    };
    let [switched, renamed, others] = rest;
    let lines = [
        (rounded, "values that are not steps of its format"),
        (switched, "voices with an operator switched off"),
        (renamed, "names that do not fit ten characters of ASCII"),
        (
            others,
            "voices with a graph that is no algorithm's or more than six operators",
        ),
    ];
    let said: Vec<String> = lines
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, of)| format!("{count} {of}"))
        .collect();
    let lost = (!said.is_empty()).then(|| format!("the dump sent does not hold as they are {}", said.join(", ")));
    Some((bytes, lost.into_iter().collect()))
}

/// What a request asks of an instrument's performances and of its system set-up.
#[derive(Debug, Clone, Copy)]
enum Asked {
    /// The performance that it plays.
    Performance(Instrument),
    /// Those of its memory.
    Memory(Instrument),
    /// Its system set-up.
    Setup(Instrument),
}

impl Asked {
    /// What a request asks, if it is of one of these.
    fn of(requested: Requested) -> Option<Self> {
        let format = match requested {
            Requested::Performance => return Some(Self::Performance(Instrument::Dx1)),
            Requested::Performances => return Some(Self::Memory(Instrument::Dx1)),
            Requested::Universal { format, .. } => format.bytes(),
            _ => return None,
        };
        Some(match &format {
            b"8973PE" => Self::Performance(Instrument::Dx7ii),
            b"8973PM" => Self::Memory(Instrument::Dx7ii),
            b"8973S " => Self::Setup(Instrument::Dx7ii),
            b"8952PE" => Self::Performance(Instrument::Tx802),
            b"8952PM" => Self::Memory(Instrument::Tx802),
            b"8952S " => Self::Setup(Instrument::Tx802),
            _ => return None,
        })
    }

    /// The dump that answers it, and what that does not hold as it is, in words.
    fn answer(self, channel: Channel, rules: Rules, values: &Values) -> Option<(Vec<u8>, Vec<String>)> {
        let (Self::Performance(instrument) | Self::Setup(instrument) | Self::Memory(instrument)) = self;
        if let Self::Memory(_) = self {
            return memory(instrument, channel, rules, values.performances.held());
        }
        let mut lost: Vec<(Option<usize>, Lost)> = Vec::new();
        let kept = values.arrangement(instrument);
        let back = kept.back(&values.parts, &values.system, rules.export, |part, what| {
            lost.push((part, what));
        });
        let setup = matches!(self, Self::Setup(_));
        // Of the two that go together, what this one is to say: the DX7II's set-up has the channels,
        // and every set-up the key filter, which the DX1's format has not.
        lost.retain(|&(part, what)| match what {
            Lost::Channel => setup == (instrument == Instrument::Dx7ii),
            Lost::KeyFilter => setup || instrument == Instrument::Dx1,
            _ => setup == part.is_none(),
        });
        let (bytes, whole) = if setup {
            let form = match instrument {
                Instrument::Tx802 => SetupForm::Tx802,
                Instrument::Dx1 | Instrument::Dx7ii => SetupForm::Dx7ii,
            };
            let setup = back.setup().copied().unwrap_or_else(|| KeptSetup::initial(form));
            (syx::write_kept_setup(&setup, channel), true)
        } else {
            let (performance, whole) = back.performance().to_form(instrument.form(), rules.export)?;
            (syx::write_kept(&[performance], channel)?, whole)
        };
        let whole =
            (!whole).then(|| "the performance sent has no place for something of the one that is kept".to_owned());
        Some((
            bytes,
            words(&lost, if setup { "system set-up" } else { "performance" })
                .chain(whole)
                .collect(),
        ))
    }
}

/// The dump of an instrument's memory of performances, those that Keptone's holds in their places,
/// from the first on, and the initial one in every other.
fn memory(
    instrument: Instrument,
    channel: Channel,
    rules: Rules,
    held: &[KeptPerformance],
) -> Option<(Vec<u8>, Vec<String>)> {
    let (form, count) = instrument.memory();
    let (mut others, mut cut) = (0, 0);
    let performances: Vec<KeptPerformance> = (0..count)
        .map(|place| {
            let kept = held.get(place).and_then(|kept| kept.to_form(form, rules.export));
            others += usize::from(kept.is_none());
            cut += usize::from(kept.is_some_and(|(_, whole)| !whole));
            kept.map_or_else(|| KeptPerformance::initial(form), |(performance, _)| performance)
        })
        .collect();
    let lines = [
        (
            others,
            "places of the dump sent have an initial performance, as the memory holds none of the instrument there",
        ),
        (
            cut,
            "performances of the dump sent have no place for something of those that are kept",
        ),
    ];
    let lines = lines.iter().filter(|(count, _)| *count > 0);
    Some((
        syx::write_kept(&performances, channel)?,
        lines.map(|(count, of)| format!("{count} {of}")).collect(),
    ))
}

/// What a dump of these does not say, a line for each part and one for Keptone's own set-up.
fn words<'a>(lost: &'a [(Option<usize>, Lost)], sent: &'a str) -> impl Iterator<Item = String> + 'a {
    lost.chunk_by(|(part, _), (next, _)| part == next).map(move |of| {
        let what: Vec<String> = of.iter().map(|(_, what)| what.to_string()).collect();
        let what = what.join(", ");
        match of[0].0 {
            Some(part) => format!("the {sent} sent does not have part {} as it is: {what}", part + 1),
            None => format!("the {sent} sent does not have Keptone's own as it is: {what}"),
        }
    })
}

/// What the first 32 of the patches of a memory's have, none where one of them has it not.
fn first<'a, T>(patches: impl Iterator<Item = &'a Patch>, of: impl Fn(&Patch) -> Option<T>) -> Option<Vec<T>> {
    let found: Option<Vec<T>> = patches.take(32).map(of).collect();
    found.filter(|found| found.len() == 32)
}

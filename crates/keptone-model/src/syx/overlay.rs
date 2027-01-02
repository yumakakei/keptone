// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The dumps of voices, of supplements and of fractional scalings, and the parameter changes,
//! read without allocating and laid over a part's data.

use super::{
    BANK_BYTES, BANK_COUNT, BANK_FORMAT, CHANGE, Change, Channel, DUMP, Error, Findings, Group, NAME, Options,
    PACKED_BYTES, PACKED_NAME, PACKED_SUPPLEMENT_BYTES, ParameterChange, SCALING_BYTES, SUPPLEMENT_BYTES,
    SUPPLEMENT_COUNT, SUPPLEMENT_FORMAT, SUPPLEMENTS_BYTES, SUPPLEMENTS_COUNT, SUPPLEMENTS_FORMAT, UNIVERSAL_FORMAT,
    UniversalKind, VOICE_BYTES, VOICE_COUNT, VOICE_FORMAT, change_of, checksum_of, group_of, lay_scaling,
    lay_supplement, lay_voice, opened, universal_kind, unpack, unpack_supplement,
};
use crate::dx7ii::FractionalScaling;
use crate::part::Part;
use crate::patch::Patch;
use crate::supplement::Supplement;
use crate::voice::{Parameter, Voice};

/// What a dump holds one or many of, that a patch has one of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// A voice.
    Voice,
    /// The supplement of a voice.
    Supplement,
    /// The fractional scaling of a voice.
    FractionalScaling,
}

/// A dump of voices, of supplements or of fractional scalings, one or many, as its message
/// holds it and [`decode`](super::decode) reads it, to be laid over patches that are there
/// already: which allocates nothing, and takes a time in proportion to the message
/// (docs/DESIGN.md §5).
///
/// Laid over a patch, it leaves the voice its name, which is a text of its own
/// ([`Overlay::name`]), and it says nothing of what the reader reports.
#[derive(Debug, Clone, Copy)]
pub struct Overlay<'a> {
    /// The channel that the message names.
    channel: Channel,
    /// What it holds.
    data: Data<'a>,
    /// How its bytes are taken.
    options: Options,
}

/// The bytes of a group of a cartridge's fractional scalings: its count, its names, its data
/// and its checksum.
const GROUP_BYTES: usize = 2 + 10 + SCALING_BYTES + 1;

/// The bytes that a dump holds.
#[derive(Debug, Clone, Copy)]
enum Data<'a> {
    /// The dump of one voice.
    Voice(&'a [u8; VOICE_BYTES]),
    /// Of 32.
    Bank(&'a [u8; BANK_BYTES]),
    /// The dump of one supplement.
    Supplement(&'a [u8; SUPPLEMENT_BYTES]),
    /// Of 32.
    Supplements(&'a [u8; SUPPLEMENTS_BYTES]),
    /// The group of an edit buffer's fractional scaling.
    Scaling(&'a [[u8; GROUP_BYTES]]),
    /// Those of a cartridge's.
    Scalings(&'a [[u8; GROUP_BYTES]]),
}

impl<'a> Overlay<'a> {
    /// The dump of a message, if it is one of voices, of supplements or of fractional scalings
    /// that [`decode`](super::decode) reads under the same options.
    #[must_use]
    pub fn of(message: &'a [u8], options: Options) -> Option<Self> {
        let Ok((channel, DUMP, &[format, ref rest @ ..])) = opened(message) else {
            return None;
        };
        let data = if format == UNIVERSAL_FORMAT {
            Self::groups(rest, options)?
        } else {
            let &[high, low, ref rest @ ..] = rest else {
                return None;
            };
            let (&checksum, data) = rest.split_last()?;
            if checksum != checksum_of(data) && !options.accept_bad_checksum {
                return None;
            }
            match (format, [high, low]) {
                (VOICE_FORMAT, VOICE_COUNT) => Data::Voice(data.try_into().ok()?),
                (BANK_FORMAT, BANK_COUNT) => Data::Bank(data.try_into().ok()?),
                (SUPPLEMENT_FORMAT, SUPPLEMENT_COUNT) => Data::Supplement(data.try_into().ok()?),
                (SUPPLEMENTS_FORMAT, SUPPLEMENTS_COUNT) => Data::Supplements(data.try_into().ok()?),
                _ => return None,
            }
        };
        let overlay = Self { channel, data, options };
        // A message is taken whole or refused whole: every byte is tried before any is laid.
        let mut tried = (Voice::zero(), None, None);
        let mut over = |place| {
            let (voice, supplement, scaling) = &mut tried;
            overlay.over(place, (voice, supplement, scaling))
        };
        (0..overlay.count()).all(|place| over(place).is_ok()).then_some(overlay)
    }

    /// The groups of a universal bulk dump of fractional scalings.
    fn groups(bytes: &'a [u8], options: Options) -> Option<Data<'a>> {
        let (Group { names, .. }, _) = group_of(bytes).ok()?;
        let one = match universal_kind(names) {
            Ok(UniversalKind::Scaling) => true,
            Ok(UniversalKind::Scalings) => false,
            _ => return None,
        };
        let mut rest = bytes;
        while !rest.is_empty() {
            let (group, after) = group_of(rest).ok()?;
            let sound = options.accept_bad_checksum || group.checksum == checksum_of(group.counted);
            if group.names != names || group.data.len() != SCALING_BYTES || !sound {
                return None;
            }
            rest = after;
        }
        let (groups, _) = bytes.as_chunks();
        match (one, groups.len()) {
            (true, 1) => Some(Data::Scaling(groups)),
            (true, _) => None,
            (false, _) => Some(Data::Scalings(groups)),
        }
    }

    /// The channel that the message names.
    #[must_use]
    pub const fn channel(&self) -> Channel {
        self.channel
    }

    /// What it holds.
    #[must_use]
    pub const fn layer(&self) -> Layer {
        match self.data {
            Data::Voice(_) | Data::Bank(_) => Layer::Voice,
            Data::Supplement(_) | Data::Supplements(_) => Layer::Supplement,
            Data::Scaling(_) | Data::Scalings(_) => Layer::FractionalScaling,
        }
    }

    /// Whether it is a memory's or a cartridge's, of many, where it is otherwise the one that an
    /// instrument plays and edits.
    #[must_use]
    pub const fn is_bank(&self) -> bool {
        matches!(self.data, Data::Bank(_) | Data::Supplements(_) | Data::Scalings(_))
    }

    /// How many it holds.
    #[must_use]
    pub const fn count(&self) -> usize {
        match self.data {
            Data::Voice(_) | Data::Supplement(_) => 1,
            Data::Bank(_) | Data::Supplements(_) => 32,
            Data::Scaling(groups) | Data::Scalings(groups) => groups.len(),
        }
    }

    /// Lays the one at a place, from 0, over a patch's: every value of its voice but the name, its operators switched on, its
    /// algorithm's edges carrying all and no graph that a user has drawn, as a dump's voice has them; or its supplement, or
    /// its fractional scaling, one it had or a new one. Nothing where it holds none at the place.
    pub fn lay(&self, place: usize, patch: &mut Patch) {
        if self.layer() == Layer::Voice && place < self.count() {
            patch.clear_beside_the_voice();
        }
        // [`Overlay::of`] has tried it.
        let under = (&mut patch.voice, &mut patch.supplement, &mut patch.fractional_scaling);
        let _ = self.over(place, under);
    }

    /// The ten codes of the name of the voice at a place, from 0; none where it holds none there.
    #[must_use]
    pub fn name(&self, place: usize) -> Option<[u8; 10]> {
        let codes = match self.data {
            Data::Voice(steps) if place == 0 => steps.get(NAME..),
            Data::Bank(data) => data.as_chunks::<PACKED_BYTES>().0.get(place)?.get(PACKED_NAME..),
            _ => None,
        };
        codes?.try_into().ok()
    }

    /// Lays the one at a place over a voice, a supplement or a fractional scaling, or says why the options refuse it.
    fn over(
        &self,
        place: usize,
        (voice, supplement, scaling): (&mut Voice, &mut Option<Supplement>, &mut Option<FractionalScaling>),
    ) -> Result<(), Error> {
        let options = self.options;
        let findings = &mut Findings::passed_over();
        // The places that a finding would name, and none does.
        let named = 0;
        match self.data {
            Data::Voice(steps) if place == 0 => lay_voice(voice, steps, named, options, findings),
            Data::Bank(data) => match data.as_chunks::<PACKED_BYTES>().0.get(place) {
                Some(packed) => {
                    let steps = unpack(packed, named, options, findings)?;
                    lay_voice(voice, &steps, named, options, findings)
                }
                None => Ok(()),
            },
            Data::Supplement(steps) if place == 0 => {
                let supplement = supplement.get_or_insert_with(Supplement::zero);
                lay_supplement(supplement, steps, named, options, findings)
            }
            Data::Supplements(data) => match data.as_chunks::<PACKED_SUPPLEMENT_BYTES>().0.get(place) {
                Some(packed) => {
                    let steps = unpack_supplement(packed, named, options, findings)?;
                    let supplement = supplement.get_or_insert_with(Supplement::zero);
                    lay_supplement(supplement, &steps, named, options, findings)
                }
                None => Ok(()),
            },
            Data::Scaling(groups) | Data::Scalings(groups) => match groups.get(place) {
                Some([_, _, _, _, _, _, _, _, _, _, _, _, data @ .., _]) => {
                    let scaling = scaling.get_or_insert_with(FractionalScaling::zero);
                    lay_scaling(scaling, data, usize::from(named), options, findings)
                }
                None => Ok(()),
            },
            Data::Voice(_) | Data::Supplement(_) => Ok(()),
        }
    }
}

impl ParameterChange {
    /// The parameter change of a message, if it is one that [`decode`](super::decode) reads
    /// under the same options, which this does without allocating.
    #[must_use]
    pub fn of(message: &[u8], options: Options) -> Option<Self> {
        match opened(message) {
            Ok((channel, CHANGE, rest)) => change_of(channel, rest, options).ok(),
            _ => None,
        }
    }
}

impl Change {
    /// The place of the voice's name whose character the change sets, from 0, with the
    /// character's code; none for a change of anything else.
    #[must_use]
    pub fn character(self) -> Option<(usize, u8)> {
        let Self::Voice(change) = self else {
            return None;
        };
        let number = usize::from(change.parameter.number());
        let place = number.checked_sub(NAME).filter(|_| number < VOICE_BYTES)?;
        Some((place, change.step))
    }

    /// Sets in a part what the change names of its voice, of its supplement or its fractional
    /// scaling, where it has them, or of its function data, which allocates nothing; and says
    /// whether it did. A character of the voice's name it leaves ([`Change::character`]).
    pub fn lay(self, part: &mut Part) -> bool {
        match self {
            Self::Voice(change) => {
                let names = self.character().is_some();
                if !names {
                    part.patch.voice.keep_step(change.parameter, change.step);
                    if change.parameter == Parameter::ALGORITHM {
                        part.patch.play(part.patch.voice.algorithm);
                    }
                }
                !names
            }
            Self::Function(change) => {
                part.function.keep_step(change.parameter, change.step);
                true
            }
            Self::Supplement(change) => {
                let supplement = part.patch.supplement.as_mut();
                supplement
                    .map(|supplement| supplement.keep_step(change.parameter, change.step))
                    .is_some()
            }
            Self::FractionalScaling(change) => {
                let scaling = part.patch.fractional_scaling.as_mut();
                scaling
                    .map(|scaling| scaling.keep_step(change.parameter, change.step))
                    .is_some()
            }
            _ => false,
        }
    }
}

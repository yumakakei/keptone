// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The performances and the system set-ups of the DX7's family as their dumps have them, kept
//! byte for byte, and read from their messages without allocating (docs/DESIGN.md §11.7).

use super::{
    Channel, DATA_FIELD, DIGITS_FIELD, DUMP, DX7II_PERFORMANCE_BYTES, DX7II_PERFORMANCES_BYTES,
    DX7S_SYSTEM_SETUP_BYTES, Error, Findings, Group, Options, OutOfRange, PACKED_PERFORMANCE_BYTES,
    PACKED_PERFORMANCE_FIELDS, PACKED_TX802_FIELDS, PERFORMANCE_BYTES, PERFORMANCE_COUNT, PERFORMANCE_FORMAT,
    PERFORMANCES_BYTES, PERFORMANCES_COUNT, PERFORMANCES_FORMAT, SYSTEM_SETUP_BYTES, TX802_PACKED_BYTES,
    TX802_PERFORMANCE_BYTES, TX802_SYSTEM_BYTES, UNIVERSAL_FORMAT, UniversalKind, bytes_of_digits, checksum_of,
    dx7ii_performance_of, group_of, opened, pack_performance, pack_tx802, performance_of, system_setup_of,
    tx802_performance_of, tx802_system_of, universal_kind, unpack_performance, unpack_tx802,
};
use crate::dx7ii::{self, SystemParameter};
use crate::performance::{self, PackedKeys};
use crate::tx802;
use crate::voice::Rounding;

/// How many parameters a performance of the TX802 has, a byte each in its dump of one, and how
/// many bytes they are packed into in that of its memory.
const TX802_PARAMETERS: usize = 116;
const TX802_PACKED: usize = 84;

/// The most bytes that a performance's data and a system set-up's are, both the TX802's.
const PERFORMANCE_ROOM: usize = TX802_PARAMETERS;
const SETUP_ROOM: usize = TX802_SYSTEM_BYTES;

/// How what is kept is read: a number beyond its scale as it came, and anything else beyond its
/// range as its largest, which refuses nothing (docs/DESIGN.md §11.2).
const AS_IT_CAME: Options = Options {
    accept_bad_checksum: true,
    out_of_range: OutOfRange::Keep,
};

/// The form in which a dump has a performance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PerformanceForm {
    /// The DX1's, the DX5's and the TX7's dump of one: 94 bytes.
    Dx1,
    /// Their dump of 64: 64 bytes.
    Dx1Packed,
    /// The DX7II's and the DX7s's dump of one, `8973PE`, and the DX7II's of 32, `8973PM`: 51
    /// bytes.
    Dx7ii,
    /// The TX802's dump of one, `8952PE`: 116 bytes, each sent as two hexadecimal digits.
    Tx802,
    /// The TX802's dump of its memory, `8952PM`: 84 bytes, sent as digits as well.
    Tx802Packed,
}

impl PerformanceForm {
    /// Every form.
    pub const ALL: [Self; 5] = [Self::Dx1, Self::Dx1Packed, Self::Dx7ii, Self::Tx802, Self::Tx802Packed];

    /// How many bytes a performance's data are.
    #[must_use]
    pub const fn length(self) -> usize {
        match self {
            Self::Dx1 => PERFORMANCE_BYTES,
            Self::Dx1Packed => PACKED_PERFORMANCE_BYTES,
            Self::Dx7ii => DX7II_PERFORMANCE_BYTES,
            Self::Tx802 => TX802_PARAMETERS,
            Self::Tx802Packed => TX802_PACKED,
        }
    }

    /// The largest byte that the data can have: of seven bits, as a message's are, and of eight
    /// where the message has two digits for it.
    #[must_use]
    pub const fn largest(self) -> u8 {
        match self {
            Self::Dx1 | Self::Dx1Packed | Self::Dx7ii => DATA_FIELD,
            Self::Tx802 | Self::Tx802Packed => DIGITS_FIELD,
        }
    }
}

/// What a performance says, as its instrument has it.
#[derive(Debug, Clone, PartialEq)]
pub enum FamilyPerformance {
    /// The DX1's, the DX5's or the TX7's.
    Dx1(performance::Performance),
    /// The DX7II's or the DX7s's.
    Dx7ii(dx7ii::Performance),
    /// The TX802's.
    Tx802(tx802::Performance),
}

/// A performance as its dump has it, kept byte for byte (docs/DESIGN.md §11.7).
///
/// What it says is read as the typed performances have it ([`KeptPerformance::read`]), and a step
/// is written where it lies ([`KeptPerformance::put`]), which leaves every other bit as it came.
/// None of it allocates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeptPerformance {
    form: PerformanceForm,
    /// The data, and 0 after them.
    bytes: [u8; PERFORMANCE_ROOM],
}

impl KeptPerformance {
    /// The performance of these data, if they are as many as the form has and none is beyond its
    /// largest byte.
    #[must_use]
    pub fn new(form: PerformanceForm, data: &[u8]) -> Option<Self> {
        let fits = data.len() == form.length() && data.iter().all(|&byte| byte <= form.largest());
        fits.then(|| Self::of(form, data))
    }

    /// The performance of data that fit the form.
    fn of(form: PerformanceForm, data: &[u8]) -> Self {
        Self {
            form,
            bytes: roomed(data),
        }
    }

    /// The form that it is in.
    #[must_use]
    pub const fn form(&self) -> PerformanceForm {
        self.form
    }

    /// Its data.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.bytes[..self.form.length()]
    }

    /// What it says: each number as it came, beyond its scale too, and anything else beyond its
    /// range as its largest, as `syx.out_of_range = keep` reads a dump (docs/DESIGN.md §11.2).
    #[must_use]
    pub fn read(&self) -> FamilyPerformance {
        // Nothing is refused so.
        self.read_as(AS_IT_CAME)
            .unwrap_or_else(|_| FamilyPerformance::Dx1(performance::Performance::initial()))
    }

    /// What it says, each byte taken as the options say.
    fn read_as(&self, options: Options) -> Result<FamilyPerformance, Error> {
        let findings = &mut Findings::passed_over();
        let bytes = &self.bytes;
        match self.form {
            PerformanceForm::Dx1 => performance_of(&roomed(bytes), 0, options, findings).map(FamilyPerformance::Dx1),
            PerformanceForm::Dx1Packed => {
                unpack_performance(&roomed(bytes), 0, options, findings).map(FamilyPerformance::Dx1)
            }
            PerformanceForm::Dx7ii => {
                dx7ii_performance_of(&roomed(bytes), 0, options, findings).map(FamilyPerformance::Dx7ii)
            }
            PerformanceForm::Tx802 => tx802_performance_of(bytes, 0, options, findings).map(FamilyPerformance::Tx802),
            PerformanceForm::Tx802Packed => {
                let steps = unpack_tx802(&roomed(bytes), 0, options, findings)?;
                tx802_performance_of(&steps, 0, options, findings).map(FamilyPerformance::Tx802)
            }
        }
    }

    /// Writes a step where the data have the parameter of a number, which is its place in the
    /// dump of one, and leaves every other bit as it is; and says whether the form has a place
    /// that holds the step, without which it writes nothing.
    pub fn put(&mut self, number: u8, step: u8) -> bool {
        let place = usize::from(number);
        match self.form {
            PerformanceForm::Dx1 | PerformanceForm::Dx7ii | PerformanceForm::Tx802 => {
                put_byte(&mut self.bytes[..self.form.length()], place, step, self.form.largest())
            }
            PerformanceForm::Dx1Packed => {
                let without = [PackedKeys::of_packed(&[0; 16]); 2];
                put_packed(&mut self.bytes, &PACKED_PERFORMANCE_FIELDS, place, step, |steps| {
                    pack_performance(steps, without)
                })
            }
            PerformanceForm::Tx802Packed => put_packed(&mut self.bytes, &PACKED_TX802_FIELDS, place, step, pack_tx802),
        }
    }

    /// The performance as `syx.out_of_range = clamp` takes it: whatever lies beyond its
    /// parameter's range as its largest step, and the bits that no parameter has as they came.
    fn clamped(mut self) -> Self {
        let nearest = Rounding::Nearest;
        match self.read() {
            FamilyPerformance::Dx1(performance) => {
                for parameter in performance::PerformanceParameter::all() {
                    self.put(parameter.number(), performance.step(parameter, nearest));
                }
            }
            FamilyPerformance::Dx7ii(performance) => {
                for parameter in dx7ii::PerformanceParameter::all() {
                    self.put(parameter.number(), performance.step(parameter, nearest));
                }
            }
            FamilyPerformance::Tx802(performance) => {
                for parameter in tx802::PerformanceParameter::all() {
                    self.put(parameter.number(), performance.step(parameter, nearest));
                }
            }
        }
        self
    }
}

/// The first `N` of bytes, and 0 for those that they lack.
fn roomed<const N: usize>(bytes: &[u8]) -> [u8; N] {
    let mut room = [0; N];
    for (to, &from) in room.iter_mut().zip(bytes) {
        *to = from;
    }
    room
}

/// Writes a step at a place of data that have a byte for each parameter, and says whether they
/// have one there and it holds the step.
fn put_byte(data: &mut [u8], place: usize, step: u8, largest: u8) -> bool {
    let Some(byte) = data.get_mut(place).filter(|_| step <= largest) else {
        return false;
    };
    *byte = step;
    true
}

/// Writes the step of the parameter of a place into packed data, over the bits of its field, of
/// which `fields` has the largest step; and says whether there is a field and it holds the step.
fn put_packed<const PARAMETERS: usize, const BYTES: usize>(
    data: &mut [u8],
    fields: &[u8; PARAMETERS],
    place: usize,
    step: u8,
    pack: impl Fn(&[u8; PARAMETERS]) -> [u8; BYTES],
) -> bool {
    let Some(&field) = fields.get(place).filter(|&&field| field > 0 && step <= field) else {
        return false;
    };
    let alone = |step| {
        let mut steps = [0; PARAMETERS];
        steps[place] = step;
        pack(&steps)
    };
    // A field's largest step has every one of its bits.
    for ((byte, bits), written) in data.iter_mut().zip(alone(field)).zip(alone(step)) {
        *byte = *byte & !bits | written;
    }
    true
}

/// The form in which a dump has a system set-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupForm {
    /// The DX7II's, `8973S `: 102 bytes.
    Dx7ii,
    /// The DX7s's, of the same name: 85 bytes, the DX7II's without its bytes 20 to 36.
    Dx7s,
    /// The TX802's, `8952S `: 263 bytes.
    Tx802,
}

impl SetupForm {
    /// Every form.
    pub const ALL: [Self; 3] = [Self::Dx7ii, Self::Dx7s, Self::Tx802];

    /// How many bytes a system set-up's data are.
    #[must_use]
    pub const fn length(self) -> usize {
        match self {
            Self::Dx7ii => SYSTEM_SETUP_BYTES,
            Self::Dx7s => DX7S_SYSTEM_SETUP_BYTES,
            Self::Tx802 => TX802_SYSTEM_BYTES,
        }
    }
}

/// What a system set-up says, as its instrument has it.
#[derive(Debug, Clone, PartialEq)]
pub enum FamilySetup {
    /// The DX7II's, or the DX7s's, whose bytes 20 to 36 are 0.
    Dx7ii(dx7ii::SystemSetup),
    /// The TX802's.
    Tx802(tx802::SystemSetup),
}

/// A system set-up as its dump has it, kept byte for byte, as [`KeptPerformance`] keeps a
/// performance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeptSetup {
    form: SetupForm,
    /// The data, and 0 after them.
    bytes: [u8; SETUP_ROOM],
}

impl KeptSetup {
    /// The system set-up of these data, if they are as many as the form has, each of seven bits.
    #[must_use]
    pub fn new(form: SetupForm, data: &[u8]) -> Option<Self> {
        let fits = data.len() == form.length() && data.iter().all(|&byte| byte <= DATA_FIELD);
        fits.then(|| Self::of(form, data))
    }

    /// The system set-up of data that fit the form.
    fn of(form: SetupForm, data: &[u8]) -> Self {
        Self {
            form,
            bytes: roomed(data),
        }
    }

    /// The form that it is in.
    #[must_use]
    pub const fn form(&self) -> SetupForm {
        self.form
    }

    /// Its data.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.bytes[..self.form.length()]
    }

    /// What it says, as [`KeptPerformance::read`] says it of a performance.
    #[must_use]
    pub fn read(&self) -> FamilySetup {
        // Nothing is refused so.
        self.read_as(AS_IT_CAME)
            .unwrap_or_else(|_| FamilySetup::Tx802(tx802::SystemSetup::zero()))
    }

    /// What it says, each byte taken as the options say.
    fn read_as(&self, options: Options) -> Result<FamilySetup, Error> {
        let findings = &mut Findings::passed_over();
        let data = self.data();
        match self.form {
            SetupForm::Dx7ii => {
                system_setup_of(data, SystemParameter::all(), options, findings).map(FamilySetup::Dx7ii)
            }
            SetupForm::Dx7s => {
                system_setup_of(data, SystemParameter::in_dx7s_dump(), options, findings).map(FamilySetup::Dx7ii)
            }
            SetupForm::Tx802 => tx802_system_of(data, options, findings).map(FamilySetup::Tx802),
        }
    }

    /// Writes a step where the data have the parameter of a byte of the DX7II's set-up or of the
    /// TX802's, and says whether the form has a place that holds the step, without which it
    /// writes nothing.
    pub fn put(&mut self, byte: u16, step: u8) -> bool {
        let place = match self.form {
            SetupForm::Dx7ii | SetupForm::Tx802 => Some(usize::from(byte)),
            SetupForm::Dx7s => {
                SystemParameter::in_dx7s_dump().position(|parameter| u16::from(parameter.byte()) == byte)
            }
        };
        let length = self.form.length();
        place.is_some_and(|place| put_byte(&mut self.bytes[..length], place, step, DATA_FIELD))
    }

    /// The set-up as `syx.out_of_range = clamp` takes it.
    fn clamped(&self) -> Self {
        let mut clamped = *self;
        let nearest = Rounding::Nearest;
        match self.read() {
            FamilySetup::Dx7ii(setup) => {
                for parameter in SystemParameter::all() {
                    clamped.put(u16::from(parameter.byte()), setup.step(parameter, nearest));
                }
            }
            FamilySetup::Tx802(setup) => {
                for parameter in tx802::SystemParameter::all() {
                    clamped.put(parameter.byte(), setup.step(parameter, nearest));
                }
            }
        }
        clamped
    }
}

/// The bytes of a group of the TX802's dump of its memory: its count, its names, its digits and
/// its checksum.
const GROUP_BYTES: usize = 2 + 10 + TX802_PACKED_BYTES + 1;

/// The bytes that a dump holds.
#[derive(Debug, Clone, Copy)]
enum Data<'a> {
    /// The dump of one performance of the DX1's.
    Dx1(&'a [u8; PERFORMANCE_BYTES]),
    /// Of 64.
    Dx1Memory(&'a [u8; PERFORMANCES_BYTES]),
    /// The dump of one of the DX7II's.
    Dx7ii(&'a [u8; DX7II_PERFORMANCE_BYTES]),
    /// Of 32.
    Dx7iiMemory(&'a [u8; DX7II_PERFORMANCES_BYTES]),
    /// The digits of one of the TX802's.
    Tx802(&'a [u8; TX802_PERFORMANCE_BYTES]),
    /// The groups of its memory's.
    Tx802Memory(&'a [[u8; GROUP_BYTES]]),
    /// A system set-up.
    Setup(SetupForm, &'a [u8]),
}

/// A dump of performances, one or many, or of a system set-up, as its message holds it and
/// [`decode`](super::decode) reads it, each to be kept: which allocates nothing, and takes a time
/// in proportion to the message (docs/DESIGN.md §5). It says nothing of what the reader reports.
#[derive(Debug, Clone, Copy)]
pub struct KeptDump<'a> {
    /// The channel that the message names.
    channel: Channel,
    /// What it holds.
    data: Data<'a>,
    /// How its bytes are taken.
    options: Options,
}

impl<'a> KeptDump<'a> {
    /// The dump of a message, if it is one of performances or of a system set-up that
    /// [`decode`](super::decode) reads under the same options.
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
                // The dump of one under the number of that of 64 too, as [DX7-MANUAL] prints it.
                (PERFORMANCE_FORMAT | PERFORMANCES_FORMAT, PERFORMANCE_COUNT) => Data::Dx1(data.try_into().ok()?),
                (PERFORMANCES_FORMAT, PERFORMANCES_COUNT) => Data::Dx1Memory(data.try_into().ok()?),
                _ => return None,
            }
        };
        let dump = Self { channel, data, options };
        // A message is taken whole or refused whole.
        (options.out_of_range != OutOfRange::Reject || dump.is_in_range()).then_some(dump)
    }

    /// The data of a universal bulk dump of performances or of a system set-up.
    fn groups(bytes: &'a [u8], options: Options) -> Option<Data<'a>> {
        let sound = |group: &Group<'_>| options.accept_bad_checksum || group.checksum == checksum_of(group.counted);
        let (first, after) = group_of(bytes).ok()?;
        let kind = universal_kind(first.names).ok()?;
        if let UniversalKind::Tx802Performances = kind {
            let mut rest = bytes;
            while !rest.is_empty() {
                let (group, after) = group_of(rest).ok()?;
                if group.names != first.names || group.data.len() != TX802_PACKED_BYTES || !sound(&group) {
                    return None;
                }
                rest = after;
            }
            return Some(Data::Tx802Memory(bytes.as_chunks().0));
        }
        if !after.is_empty() || !sound(&first) {
            return None;
        }
        let data = first.data;
        Some(match (kind, data.len()) {
            (UniversalKind::Performance, _) => Data::Dx7ii(data.try_into().ok()?),
            (UniversalKind::Performances, _) => Data::Dx7iiMemory(data.try_into().ok()?),
            (UniversalKind::Tx802Performance, _) => Data::Tx802(data.try_into().ok()?),
            (UniversalKind::SystemSetup, SYSTEM_SETUP_BYTES) => Data::Setup(SetupForm::Dx7ii, data),
            (UniversalKind::SystemSetup, DX7S_SYSTEM_SETUP_BYTES) => Data::Setup(SetupForm::Dx7s, data),
            (UniversalKind::Tx802SystemSetup, TX802_SYSTEM_BYTES) => Data::Setup(SetupForm::Tx802, data),
            _ => return None,
        })
    }

    /// Whether nothing in it lies beyond its range, or is no digit where one is asked for, as
    /// `syx.out_of_range = reject` has it.
    fn is_in_range(&self) -> bool {
        let digits = match self.data {
            Data::Tx802(digits) => bytes_of::<TX802_PARAMETERS>(digits, self.options).is_some(),
            Data::Tx802Memory(groups) => groups
                .iter()
                .all(|group| bytes_of::<TX802_PACKED>(digits_of(group), self.options).is_some()),
            _ => true,
        };
        let mut performances = (0..self.count()).filter_map(|place| self.as_it_came(place));
        let setup = match self.data {
            Data::Setup(form, data) => KeptSetup::of(form, data).read_as(self.options).is_ok(),
            _ => true,
        };
        digits && performances.all(|performance| performance.read_as(self.options).is_ok()) && setup
    }

    /// The channel that the message names.
    #[must_use]
    pub const fn channel(&self) -> Channel {
        self.channel
    }

    /// Whether it is a memory's, of many performances, where it is otherwise the one that an
    /// instrument plays and edits, or a system set-up.
    #[must_use]
    pub const fn is_memory(&self) -> bool {
        matches!(
            self.data,
            Data::Dx1Memory(_) | Data::Dx7iiMemory(_) | Data::Tx802Memory(_)
        )
    }

    /// How many performances it holds, none where it holds a system set-up.
    #[must_use]
    pub const fn count(&self) -> usize {
        match self.data {
            Data::Dx1(_) | Data::Dx7ii(_) | Data::Tx802(_) => 1,
            Data::Dx1Memory(_) => 64,
            Data::Dx7iiMemory(_) => 32,
            Data::Tx802Memory(groups) => groups.len(),
            Data::Setup(..) => 0,
        }
    }

    /// The performance at a place, from 0, as it came, or under `syx.out_of_range = clamp` with
    /// whatever lies beyond its range as its largest; none where the dump has none there.
    #[must_use]
    pub fn performance(&self, place: usize) -> Option<KeptPerformance> {
        let performance = self.as_it_came(place)?;
        Some(match self.options.out_of_range {
            OutOfRange::Clamp => performance.clamped(),
            OutOfRange::Keep | OutOfRange::Reject => performance,
        })
    }

    /// The performance at a place, as it came.
    fn as_it_came(&self, place: usize) -> Option<KeptPerformance> {
        match self.data {
            Data::Dx1(data) if place == 0 => Some(KeptPerformance::of(PerformanceForm::Dx1, data)),
            Data::Dx1Memory(data) => {
                let (performances, _) = data.as_chunks::<PACKED_PERFORMANCE_BYTES>();
                Some(KeptPerformance::of(
                    PerformanceForm::Dx1Packed,
                    performances.get(place)?,
                ))
            }
            Data::Dx7ii(data) if place == 0 => Some(KeptPerformance::of(PerformanceForm::Dx7ii, data)),
            Data::Dx7iiMemory(data) => {
                let (performances, _) = data.as_chunks::<DX7II_PERFORMANCE_BYTES>();
                Some(KeptPerformance::of(PerformanceForm::Dx7ii, performances.get(place)?))
            }
            Data::Tx802(digits) if place == 0 => {
                let steps = bytes_of::<TX802_PARAMETERS>(digits, AS_IT_CAME)?;
                Some(KeptPerformance::of(PerformanceForm::Tx802, &steps))
            }
            Data::Tx802Memory(groups) => {
                let packed = bytes_of::<TX802_PACKED>(digits_of(groups.get(place)?), AS_IT_CAME)?;
                Some(KeptPerformance::of(PerformanceForm::Tx802Packed, &packed))
            }
            Data::Dx1(_) | Data::Dx7ii(_) | Data::Tx802(_) | Data::Setup(..) => None,
        }
    }

    /// The system set-up, as [`KeptDump::performance`] gives a performance; none where the dump
    /// has none.
    #[must_use]
    pub fn setup(&self) -> Option<KeptSetup> {
        let Data::Setup(form, data) = self.data else {
            return None;
        };
        let setup = KeptSetup::of(form, data);
        Some(match self.options.out_of_range {
            OutOfRange::Clamp => setup.clamped(),
            OutOfRange::Keep | OutOfRange::Reject => setup,
        })
    }
}

/// The digits of a group of the TX802's memory.
fn digits_of(group: &[u8; GROUP_BYTES]) -> &[u8] {
    let [_, _, _, _, _, _, _, _, _, _, _, _, digits @ .., _] = group;
    digits
}

/// The bytes that the TX802's digits write; none where the options refuse one of them.
fn bytes_of<const N: usize>(digits: &[u8], options: Options) -> Option<[u8; N]> {
    bytes_of_digits(digits, 0, options, &mut Findings::passed_over()).ok()
}

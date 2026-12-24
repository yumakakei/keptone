// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a performance of an instrument of the DX7's family gives the parts, with the
//! instrument's system set-up, and what the parts give back (docs/DESIGN.md §11.7).
//!
//! An [`Arrangement`] is a performance and the set-up that goes with it, as their bytes came. It
//! says what each part has by them ([`Arrangement::given`]) and gives it to the parts
//! ([`Arrangement::lay`]). What the parts have otherwise is written into its data where they have
//! a place for it, and nothing else of them is touched ([`Arrangement::back`]). And a change of
//! the data gives the parts what it names, and nothing else ([`Arrangement::change`]). None of it
//! allocates, as messages ask for it on the audio thread (docs/DESIGN.md §5).

use core::fmt;

use crate::dx7ii::{self, Index, PlayMode};
use crate::function::{Function, FunctionParameter};
use crate::part::{KeyFilter, NoteLimit, NoteShift, Part};
use crate::performance::{self, KeyAssign, PackedKeys, SensitivityScale, SingleKeys, VoiceSelect};
use crate::system::{Block, MasterTune, ProgramSelect, System};
use crate::syx::{
    Export, FamilyPerformance, FamilySetup, Instrument, KeptPerformance, KeptSetup, PerformanceForm, SetupForm,
};
use crate::tx802::{self, ToneGenerator};

/// The most parts that a performance gives: the TX802's eight tone generators, each an
/// instrument of its own.
pub const MOST: usize = 8;

/// The step of a performance's note shift that shifts nothing.
const NO_SHIFT: f64 = 24.0;

/// How many channels the family's instruments have: those of the first group.
const CHANNELS: u8 = 16;

/// The key of the split point's step 0 on the DX1, the DX5 and the TX7, and of its last.
const LOWEST_SPLIT: u8 = 21;
const HIGHEST_SPLIT: u8 = LOWEST_SPLIT + 99;

/// The numbers of the DX1's performance parameters that are written, side A's; side B's are
/// [`dx1::SIDE`] more.
mod dx1 {
    pub(super) const VOICE: u8 = 0;
    pub(super) const SOURCE_SELECT: u8 = 1;
    pub(super) const KEY_SHIFT: u8 = 29;
    pub(super) const SIDE: u8 = 30;
    pub(super) const KEY_ASSIGN: u8 = 60;
    pub(super) const VOICE_SELECT: u8 = 61;
    pub(super) const SPLIT_POINT: u8 = 63;

    /// A side's function data, in the order in which the DX7's function parameters have them.
    pub(super) const FUNCTION: [u8; 14] = [2, 3, 4, 7, 6, 5, 9, 10, 11, 12, 15, 16, 13, 14];

    /// Those that are sensitivities of 0 to 15, where the DX7 has ranges.
    pub(super) const SENSITIVITIES: [u8; 4] = [9, 11, 13, 15];
}

/// The numbers of the DX7II's performance parameters that are written, voice A's, voice B's being
/// one more, and the bytes of its system set-up.
mod dx7ii_place {
    pub(super) const PLAY_MODE: u8 = 0;
    pub(super) const VOICE: u8 = 1;
    pub(super) const SPLIT_POINT: u8 = 7;
    pub(super) const NOTE_SHIFT: u8 = 13;
    pub(super) const RECEIVE_CHANNEL_A: u16 = 2;
    pub(super) const RECEIVE_CHANNEL_B: u16 = 3;
    pub(super) const OMNI: u16 = 4;
    pub(super) const KEY_FILTER: u16 = 9;
    pub(super) const TRANSMIT_BLOCK: u16 = 12;
    pub(super) const RECEIVE_BLOCK: u16 = 13;
    pub(super) const MASTER_TUNE: u16 = 37;
}

/// The numbers of the TX802's performance parameters that are written, the first tone
/// generator's, and a byte of its system set-up.
mod tx802_place {
    pub(super) const RECEIVE_CHANNEL: u8 = 8;
    pub(super) const VOICE: u8 = 16;
    pub(super) const LOWEST_KEY: u8 = 48;
    pub(super) const HIGHEST_KEY: u8 = 56;
    pub(super) const NOTE_SHIFT: u8 = 64;
    pub(super) const KEY_ASSIGN_GROUP: u8 = 80;
    pub(super) const PERFORMANCE_CHANNEL: u16 = 0;
    pub(super) const VOICE_BLOCK: u16 = 2;
    pub(super) const PROGRAM_CHANGES: u16 = 3;
    pub(super) const NOTES: u16 = 6;
    pub(super) const MASTER_TUNE: u16 = 11;
}

/// The places of the voices that the parts have, by the parts' numbers, as far as a performance
/// gives parts.
type Voices = [Option<usize>; MOST];

/// A performance and its instrument's system set-up, in which its channels and its key filter
/// are, as their bytes came (docs/DESIGN.md §11.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrangement {
    performance: KeptPerformance,
    /// Its place in the memory of performances, if it came from there: a performance of the TX7's
    /// means the voice of its own place.
    place: Option<usize>,
    /// The system set-up of the same instrument, if there is one.
    setup: Option<KeptSetup>,
}

/// What a performance gives a part of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    /// Whether it is on.
    pub on: bool,
    /// The channel that it receives, of the first group; none for every channel.
    pub channel: Option<Index<15>>,
    /// Its lowest key.
    pub lowest_key: Index<127>,
    /// Its highest key, below the lowest where it takes no key.
    pub highest_key: Index<127>,
    /// Which keys in its range it takes.
    pub key_filter: KeyFilter,
    /// How far it shifts the keys that it takes.
    pub note_shift: NoteShift,
    /// Its note limit.
    pub note_limit: Option<NoteLimit>,
    /// Whether it alternates with the part before it.
    pub alternate: bool,
    /// Its function data, which the performances of the DX1's format hold, and no others.
    pub function: Option<Function>,
    /// The place of its voice in the memory of voices, from 0.
    pub voice: usize,
}

/// What a system set-up says of Keptone's own (docs/DESIGN.md §11.7).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GivenSystem {
    master_tune: MasterTune,
    /// The block of the memory of voices that receives a dump, and the one that is sent, none
    /// where the instrument sends but one.
    receive_block: Block,
    transmit_block: Option<Block>,
    /// Whether program changes select anything, and which of them select performances; none where
    /// the set-up says nothing of them.
    programs: Option<(bool, PerformanceChannel)>,
}

/// The channel whose program changes select performances, as the TX802 has it: none, one of the
/// first group's, or every one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PerformanceChannel {
    None,
    On(Index<15>),
    Every,
}

impl PerformanceChannel {
    /// That of the TX802's step, 0 to 17.
    fn from_step(step: u8) -> Self {
        match step.checked_sub(1) {
            None => Self::None,
            Some(channel @ 0..CHANNELS) => Self::On(Index::saturating(channel)),
            Some(_) => Self::Every,
        }
    }

    /// The TX802's step.
    fn step(self) -> u8 {
        match self {
            Self::None => 0,
            Self::On(channel) => 1 + channel.get(),
            Self::Every => 1 + CHANNELS,
        }
    }

    /// That of Keptone's own set-up, a channel of another group as the one of the first.
    fn of(system: &System) -> Self {
        match (system.program_select, system.performance_channel) {
            (ProgramSelect::Voice, _) => Self::None,
            (ProgramSelect::Performance, Some(channel)) => Self::On(Index::saturating(channel % CHANNELS)),
            (ProgramSelect::Performance, None) => Self::Every,
        }
    }

    /// Has Keptone's own set-up select so.
    fn lay(self, system: &mut System) {
        system.program_select = match self {
            Self::None => ProgramSelect::Voice,
            Self::On(_) | Self::Every => ProgramSelect::Performance,
        };
        match self {
            Self::None => {}
            Self::On(channel) => system.performance_channel = Some(channel.get()),
            Self::Every => system.performance_channel = None,
        }
    }
}

/// Something that a part has, or Keptone's own system set-up, and that a performance and a system
/// set-up do not say of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lost {
    /// That it is on, or that it is off.
    On,
    /// The channel that it receives, or that it receives every one.
    Channel,
    /// Its lowest and its highest key.
    Keys,
    /// Its key filter.
    KeyFilter,
    /// Its note shift.
    NoteShift,
    /// Its note limit.
    NoteLimit,
    /// Whether it alternates with the part before it.
    Alternate,
    /// The place of its voice in the memory of voices.
    Voice,
    /// One of its function data.
    Function(FunctionParameter),
    /// Keptone's master tune.
    MasterTune,
    /// The block of the memory of voices that receives a dump.
    ReceiveBlock,
    /// The block that is sent.
    TransmitBlock,
    /// The channel whose program changes select performances.
    PerformanceChannel,
}

impl fmt::Display for Lost {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::On => "whether it is on",
            Self::Channel => "channel",
            Self::Keys => "keys",
            Self::KeyFilter => "key filter",
            Self::NoteShift => "note shift",
            Self::NoteLimit => "note limit",
            Self::Alternate => "alternate group",
            Self::Voice => "voice",
            Self::Function(parameter) => return parameter.fmt(formatter),
            Self::MasterTune => "master tune",
            Self::ReceiveBlock => "block of voices that receives",
            Self::TransmitBlock => "block of voices that is sent",
            Self::PerformanceChannel => "channel that selects performances",
        })
    }
}

/// What the parts and Keptone's own system set-up take of a change: what one reading of the data
/// says otherwise than another ([`Arrangement::change`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    /// What the data give each part, without the change and with it.
    given: [[Option<Given>; MOST]; 2],
    /// The key filter of the system set-up, which is every part's, those of no performance too.
    key_filter: [KeyFilter; 2],
    /// What the system set-up says of Keptone's own, where there is one.
    system: [Option<GivenSystem>; 2],
}

impl Arrangement {
    /// The arrangement of a performance: with its place in the memory of performances, if it came
    /// from there, and with a system set-up, which is left out where it is of another instrument.
    #[must_use]
    pub fn new(performance: KeptPerformance, place: Option<usize>, setup: Option<KeptSetup>) -> Self {
        let instrument = performance.form().instrument();
        Self {
            performance,
            place,
            setup: setup.filter(|setup| setup.form().instrument() == instrument),
        }
    }

    /// The performance.
    #[must_use]
    pub const fn performance(&self) -> &KeptPerformance {
        &self.performance
    }

    /// The performance, to write into.
    pub const fn performance_mut(&mut self) -> &mut KeptPerformance {
        &mut self.performance
    }

    /// Its place in the memory of performances, if it came from there.
    #[must_use]
    pub const fn place(&self) -> Option<usize> {
        self.place
    }

    /// The system set-up, if there is one.
    #[must_use]
    pub const fn setup(&self) -> Option<&KeptSetup> {
        self.setup.as_ref()
    }

    /// The system set-up, to write into, the instrument's initial one where there was none; none
    /// for a performance of the DX1's format, which has none.
    pub fn setup_mut(&mut self) -> Option<&mut KeptSetup> {
        let form = match self.performance.form().instrument() {
            Instrument::Dx1 => return None,
            Instrument::Dx7ii => SetupForm::Dx7ii,
            Instrument::Tx802 => SetupForm::Tx802,
        };
        Some(self.setup.get_or_insert_with(|| KeptSetup::initial(form)))
    }

    /// Puts another system set-up in the place of the one that there is, or of none, and says
    /// whether it is of the performance's instrument, without which it changes nothing.
    pub fn replace_setup(&mut self, setup: KeptSetup) -> bool {
        let same = setup.form().instrument() == self.performance.form().instrument();
        if same {
            self.setup = Some(setup);
        }
        same
    }

    /// What it gives each of `count` parts, from the first on, as many as it has.
    #[must_use]
    pub fn given(&self, count: usize, scale: SensitivityScale) -> [Option<Given>; MOST] {
        let mut given = [const { None }; MOST];
        let parts = given.iter_mut().take(count);
        match self.performance.read() {
            FamilyPerformance::Dx1(performance) => {
                for (given, side) in parts.zip(sides(&performance, count)) {
                    *given = Some(self.of_side(&performance, side, scale));
                }
            }
            FamilyPerformance::Dx7ii(performance) => {
                for (given, voice) in parts.zip(self.of_voices(&performance)) {
                    *given = Some(voice);
                }
            }
            FamilyPerformance::Tx802(performance) => {
                for (given, (place, first)) in parts.zip(firsts(&performance)) {
                    *given = Some(self.of_instrument(&performance, place, first));
                }
            }
        }
        given
    }

    /// What a side of a performance of the DX1's format gives a part.
    fn of_side(&self, performance: &performance::Performance, side: VoiceSelect, scale: SensitivityScale) -> Given {
        let of_the_tx7 = is_of_the_tx7(self.performance.form(), performance);
        let from = &performance.sides[usize::from(side.step())];
        let split = LOWEST_SPLIT + performance.split_point.get();
        let (lowest_key, highest_key) = match (performance.key_assign, side) {
            (KeyAssign::Split, VoiceSelect::A) => (0, split - 1),
            (KeyAssign::Split, VoiceSelect::B) => (split, 127),
            (KeyAssign::Single | KeyAssign::Dual, _) => (0, 127),
        };
        Given {
            on: performance.key_assign != KeyAssign::Single || side == performance.voice_select,
            channel: from.source_select.get().checked_sub(1).map(Index::saturating),
            lowest_key: Index::saturating(lowest_key),
            highest_key: Index::saturating(highest_key),
            key_filter: KeyFilter::All,
            note_shift: if of_the_tx7 {
                NoteShift::NONE
            } else {
                shift(from.key_shift.get())
            },
            note_limit: None,
            alternate: false,
            function: Some(from.function(scale)),
            voice: self
                .place
                .filter(|_| of_the_tx7)
                .unwrap_or_else(|| usize::from(from.voice.get())),
        }
    }

    /// What the two voices of the DX7II give the parts.
    fn of_voices(&self, performance: &dx7ii::Performance) -> [Given; 2] {
        // Without a set-up every channel, as the initial one has it.
        let (omni, a, b) = match self.setup.as_ref().map(KeptSetup::read) {
            Some(FamilySetup::Dx7ii(setup)) => (setup.omni, setup.receive_channel_a, setup.receive_channel_b),
            _ => (true, Index::default(), Index::default()),
        };
        let split = performance.play_mode == PlayMode::Split;
        let b = if split { b } else { a };
        let point = performance.split_point.get();
        let keys = match (split && (omni || a == b), point) {
            (false, _) => [(0, 127); 2],
            // Below its lowest key, B's highest leaves it none.
            (true, 127) => [(0, 127), (127, 0)],
            (true, _) => [(0, point), (point + 1, 127)],
        };
        let voice = |channel: Index<16>, plays: bool, keys: (u8, u8), step: f64, number: Index<127>| Given {
            on: plays && (omni || channel.get() < CHANNELS),
            channel: (!omni).then(|| Index::saturating(channel.get() % CHANNELS)),
            lowest_key: Index::saturating(keys.0),
            highest_key: Index::saturating(keys.1),
            key_filter: self.key_filter(),
            note_shift: shift(step),
            note_limit: None,
            alternate: false,
            function: None,
            voice: usize::from(number.get()),
        };
        let both = performance.play_mode != PlayMode::Single;
        [
            voice(a, true, keys[0], performance.note_shift_a.get(), performance.voice_a),
            voice(b, both, keys[1], performance.note_shift_b.get(), performance.voice_b),
        ]
    }

    /// What an instrument of the TX802's gives a part, by its first tone generator, which is the
    /// one at `place`.
    fn of_instrument(&self, performance: &tx802::Performance, place: usize, first: &ToneGenerator) -> Given {
        // Two notes for each tone generator that is linked to the first, itself among them.
        let generators = performance.tone_generators.iter();
        let notes = generators
            .filter(|generator| first_of(generator) == place)
            .fold(0, |notes, _| notes + 2);
        let channel = first.receive_channel.get();
        Given {
            on: true,
            channel: (channel < CHANNELS).then(|| Index::saturating(channel)),
            lowest_key: first.note_low,
            highest_key: first.note_high,
            key_filter: self.key_filter(),
            note_shift: shift(first.note_shift.get()),
            note_limit: NoteLimit::new(notes),
            alternate: first.key_assign_group,
            function: None,
            voice: usize::from(first.voice.get()),
        }
    }

    /// The key filter of the system set-up, which is every part's; every key where there is none.
    fn key_filter(&self) -> KeyFilter {
        match self.setup.as_ref().map(KeptSetup::read) {
            Some(FamilySetup::Dx7ii(setup)) => match setup.key_filter {
                dx7ii::KeyFilter::Normal => KeyFilter::All,
                dx7ii::KeyFilter::Odd => KeyFilter::Odd,
                dx7ii::KeyFilter::Even => KeyFilter::Even,
            },
            Some(FamilySetup::Tx802(setup)) => KeyFilter::from_step(setup.notes.get()).unwrap_or_default(),
            None => KeyFilter::All,
        }
    }

    /// Gives the parts everything that they have of their own but their patches, whatever they
    /// had: each that the performance gives as it gives it, and the others switched off. `voice`
    /// is given each part of the performance's, with its number, from 0, and the place of its
    /// voice in the memory of voices: where the memory has one there, its patch is to be the
    /// part's, and the place its `program`, which is none until then.
    pub fn lay(&self, parts: &mut [Part], scale: SensitivityScale, mut voice: impl FnMut(&mut Part, usize, usize)) {
        let given = self.given(parts.len(), scale);
        for (number, part) in parts.iter_mut().enumerate() {
            match of_part(&given, number) {
                Some(given) => {
                    given.lay(part);
                    voice(part, number, given.voice);
                }
                None => part.on = false,
            }
        }
    }

    /// What the parts give back: the same data with everything that the parts have otherwise than
    /// they give it written in its place, a number as `export` says (docs/DESIGN.md §7.4), and
    /// nothing else touched. A part's voice is the one that has been selected last for it, and
    /// where none has the one that the data say.
    ///
    /// What Keptone's own set-up, `system`, has otherwise is written into the instrument's in the
    /// same way.
    ///
    /// `lost` is told of what the parts and the set-up have and the result does not say: a part's
    /// number, from 0, or none for the set-up, and what of it. Of a part that is off it is told no
    /// more than that it is.
    #[must_use]
    pub fn back(
        &self,
        parts: &[Part],
        system: &System,
        scale: SensitivityScale,
        export: Export,
        mut lost: impl FnMut(Option<usize>, Lost),
    ) -> Self {
        let voices = self.voices(parts, scale);
        let back = self.written(parts, &voices, system, scale, export);
        back.tell_lost(parts, &voices, scale, |part, what| lost(Some(part), what));
        back.tell_lost_system(system, |what| lost(None, what));
        back
    }

    /// The places of the voices that the parts have.
    fn voices(&self, parts: &[Part], scale: SensitivityScale) -> Voices {
        let given = self.given(parts.len(), scale);
        std::array::from_fn(|number| {
            let selected = parts.get(number)?.program;
            selected.or_else(|| of_part(&given, number).map(|given| given.voice))
        })
    }

    /// The same data with what the parts and Keptone's own set-up have otherwise written in its
    /// place.
    fn written(
        &self,
        parts: &[Part],
        voices: &Voices,
        system: &System,
        scale: SensitivityScale,
        export: Export,
    ) -> Self {
        let mut written = *self;
        written.write(parts, voices, scale, export);
        if self.is_of_the_tx7() && !written.is_of_the_tx7() {
            // The TX7 has no name for something that has been written.
            written = self.for_the_dx1();
            written.write(parts, voices, scale, export);
        }
        written.write_system(system, export);
        written
    }

    /// Writes what the parts have otherwise than they are given it.
    fn write(&mut self, parts: &[Part], voices: &Voices, scale: SensitivityScale, export: Export) {
        let given = self.given(parts.len(), scale);
        match self.performance.read() {
            FamilyPerformance::Dx1(performance) => self.write_sides(&performance, parts, &given, voices, export),
            FamilyPerformance::Dx7ii(performance) => {
                for ((pair, &voice), side) in pairs(parts, &given).zip(voices).zip(0..) {
                    let numbers = [dx7ii_place::NOTE_SHIFT + side, dx7ii_place::VOICE + side];
                    self.write_voice(pair, voice, numbers, export);
                }
                let mode = self.write_mode(performance.play_mode, parts, &given);
                self.write_channels(mode, parts, &self.given(parts.len(), scale));
            }
            FamilyPerformance::Tx802(performance) => {
                self.write_instruments(&performance, parts, &given, voices, export);
            }
        }
        self.write_key_filter(parts, &given);
    }

    /// Writes a part's note shift and the place of its voice, where they are otherwise than
    /// given, as the parameters of these two numbers.
    fn write_voice(
        &mut self,
        (part, given): (&Part, &Given),
        voice: Option<usize>,
        [shift, number]: [u8; 2],
        export: Export,
    ) {
        if part.note_shift != given.note_shift {
            self.performance
                .put_value(shift, part.note_shift.get() + NO_SHIFT, export);
        }
        let step = voice
            .filter(|&voice| voice != given.voice)
            .and_then(|voice| u8::try_from(voice).ok());
        if let Some(step) = step {
            self.performance.put(number, step);
        }
    }

    /// Writes the sides of a performance of the DX1's format, and its mode.
    fn write_sides(
        &mut self,
        performance: &performance::Performance,
        parts: &[Part],
        given: &[Option<Given>; MOST],
        voices: &Voices,
        export: Export,
    ) {
        let mut every = pairs(parts, given).zip(voices);
        if is_of_the_tx7(self.performance.form(), performance)
            && every.any(|((_, was), &voice)| voice != Some(was.voice))
        {
            self.number_voices();
        }
        for ((pair, &voice), side) in pairs(parts, given).zip(voices).zip(sides(performance, parts.len())) {
            let (part, was) = pair;
            let base = dx1::SIDE * side.step();
            let source = channel_step(part, 0, 1).filter(|_| channel_of(part) != was.channel());
            if let Some(source) = source {
                self.performance.put(base + dx1::SOURCE_SELECT, source);
            }
            self.write_voice(pair, voice, [base + dx1::KEY_SHIFT, base + dx1::VOICE], export);
            for (parameter, number) in FunctionParameter::all().zip(dx1::FUNCTION) {
                if was.has_function(part, parameter) {
                    continue;
                }
                let value = part.function.value(parameter);
                let sensitivity = dx1::SENSITIVITIES.contains(&number);
                let value = if sensitivity { 15.0 * value / 99.0 } else { value };
                self.performance.put_value(base + number, value, export);
            }
        }
        // One part alone leaves the mode as the data have it.
        let ([a, b, ..], [Some(was_a), Some(was_b), ..]) = (parts, given) else {
            return;
        };
        let [plays_a, plays_b] = [a, b].map(|part| part.on.then(|| keys_of(part)));
        if [plays_a, plays_b] == [was_a, was_b].map(|given| given.on.then(|| given.keys())) {
            return;
        }
        let mode = match (a.on, b.on) {
            (false, false) => return,
            (true, true) if a.highest_key < b.lowest_key => {
                let split = b.lowest_key.get().clamp(LOWEST_SPLIT, HIGHEST_SPLIT);
                self.performance.put(dx1::SPLIT_POINT, split - LOWEST_SPLIT);
                KeyAssign::Split
            }
            (true, true) => KeyAssign::Dual,
            (_, b) => {
                let side = if b { VoiceSelect::B } else { VoiceSelect::A };
                self.performance.put(dx1::VOICE_SELECT, side.step());
                KeyAssign::Single
            }
        };
        self.performance.put(dx1::KEY_ASSIGN, mode.step());
    }

    /// Writes the DX7II's play mode and its split point, by which of the two voices are on, and
    /// their channels and keys, and gives the mode that the data have then.
    fn write_mode(&mut self, mode: PlayMode, parts: &[Part], given: &[Option<Given>; MOST]) -> PlayMode {
        // One part alone leaves the mode as the data have it.
        let ([a, b, ..], [Some(was_a), Some(was_b), ..]) = (parts, given) else {
            return mode;
        };
        if [heard(a), heard(b)] == [was_a.heard(), was_b.heard()] {
            return mode;
        }
        let apart = matches!([channel_of(a), channel_of(b)], [Some(a), Some(b)] if a != b);
        let beside = a.highest_key < b.lowest_key || b.lowest_key > b.highest_key;
        let (mode, step) = match (a.on, b.on) {
            (true, true) if apart || beside => (PlayMode::Split, 2),
            (true, true) => (PlayMode::Dual, 1),
            // In the split mode voice B may be off by its own channel.
            (true, false) if mode != PlayMode::Split || was_b.on => (PlayMode::Single, 0),
            // Voice B alone has no mode, and neither voice none.
            _ => return mode,
        };
        self.performance.put(dx7ii_place::PLAY_MODE, step);
        if mode == PlayMode::Split && !apart {
            self.performance.put(dx7ii_place::SPLIT_POINT, a.highest_key.get());
        }
        mode
    }

    /// Writes into the DX7II's system set-up the channels that the two voices receive, where they
    /// are otherwise than given in the mode that the data have by now, in which voice B has one of
    /// its own if it is the split mode. Where one of the two receives every channel and the other
    /// does not, nothing is written, since the set-up has one switch for both.
    fn write_channels(&mut self, mode: PlayMode, parts: &[Part], given: &[Option<Given>; MOST]) {
        let on = || pairs(parts, given).filter(|(part, _)| part.on);
        if on().any(|(part, _)| part.omni) && !on().all(|(part, _)| part.omni) {
            return;
        }
        let bytes = [dx7ii_place::RECEIVE_CHANNEL_A, dx7ii_place::RECEIVE_CHANNEL_B];
        let own = if mode == PlayMode::Split { 2 } else { 1 };
        for ((part, was), byte) in pairs(parts, given).zip(bytes).take(own) {
            let moved = part.on && (!was.on || channel_of(part) != was.channel());
            if let Some(step) = channel_step(part, CHANNELS, 0).filter(|_| moved)
                && let Some(setup) = self.setup_mut()
            {
                setup.put(dx7ii_place::OMNI, u8::from(step == CHANNELS));
                if step < CHANNELS {
                    setup.put(byte, step);
                }
            }
        }
    }

    /// Writes the instruments of the TX802, each into its first tone generator.
    fn write_instruments(
        &mut self,
        performance: &tx802::Performance,
        parts: &[Part],
        given: &[Option<Given>; MOST],
        voices: &Voices,
        export: Export,
    ) {
        let places = firsts(performance).map(|(place, first)| (place, first.channel_offset.get()));
        for ((pair, &voice), (_, place)) in pairs(parts, given).zip(voices).zip(places) {
            let (part, was) = pair;
            let numbers = [tx802_place::NOTE_SHIFT + place, tx802_place::VOICE + place];
            self.write_voice(pair, voice, numbers, export);
            let channel = channel_step(part, CHANNELS, 0).filter(|_| channel_of(part) != was.channel());
            let steps = [
                (tx802_place::RECEIVE_CHANNEL, channel),
                (
                    tx802_place::LOWEST_KEY,
                    (part.lowest_key != was.lowest_key).then(|| part.lowest_key.get()),
                ),
                (
                    tx802_place::HIGHEST_KEY,
                    (part.highest_key != was.highest_key).then(|| part.highest_key.get()),
                ),
                (
                    tx802_place::KEY_ASSIGN_GROUP,
                    (part.alternate != was.alternate).then(|| u8::from(part.alternate)),
                ),
            ];
            for (number, step) in steps {
                if let Some(step) = step {
                    self.performance.put(number + place, step);
                }
            }
        }
    }

    /// Writes into the system set-up the key filter of the parts that are on, where it is one for
    /// all of them and not the set-up's.
    fn write_key_filter(&mut self, parts: &[Part], given: &[Option<Given>; MOST]) {
        let mut filters = pairs(parts, given)
            .filter(|(part, _)| part.on)
            .map(|(part, _)| part.key_filter);
        let Some(filter) = filters.next() else { return };
        if filter == self.key_filter() || filters.any(|other| other != filter) {
            return;
        }
        let byte = match self.performance.form().instrument() {
            Instrument::Tx802 => tx802_place::NOTES,
            Instrument::Dx1 | Instrument::Dx7ii => dx7ii_place::KEY_FILTER,
        };
        if let Some(setup) = self.setup_mut() {
            setup.put(byte, filter.step());
        }
    }

    /// Tells of what the parts have and these data do not say.
    fn tell_lost(&self, parts: &[Part], voices: &Voices, scale: SensitivityScale, mut lost: impl FnMut(usize, Lost)) {
        let given = self.given(parts.len(), scale);
        for (number, part) in parts.iter().enumerate() {
            let given = of_part(&given, number);
            if part.on != given.is_some_and(|given| given.on) {
                lost(number, Lost::On);
            }
            let Some(given) = given.filter(|given| part.on && given.on) else {
                continue;
            };
            let voice = voices.get(number).copied().flatten();
            let otherwise = [
                (channel_of(part) != given.channel(), Lost::Channel),
                (keys_of(part) != given.keys(), Lost::Keys),
                (part.key_filter != given.key_filter, Lost::KeyFilter),
                (part.note_shift != given.note_shift, Lost::NoteShift),
                (part.note_limit != given.note_limit, Lost::NoteLimit),
                (part.alternate != given.alternate, Lost::Alternate),
                (voice != Some(given.voice), Lost::Voice),
            ];
            let of_function = FunctionParameter::all()
                .map(|parameter| (!given.has_function(part, parameter), Lost::Function(parameter)));
            for (_, what) in otherwise
                .into_iter()
                .chain(of_function)
                .filter(|&(otherwise, _)| otherwise)
            {
                lost(number, what);
            }
        }
    }

    /// Changes the performance or the system set-up as `change` writes them, in what the parts and
    /// Keptone's own set-up give back at this moment ([`Arrangement::back`], whose arguments these
    /// are): the data with the change, and what they say otherwise with it than without it, which
    /// the parts and the set-up are to take, and nothing else. None where `change` finds no place
    /// to write to, and says so by false.
    #[must_use]
    pub fn change(
        &self,
        parts: &[Part],
        system: &System,
        scale: SensitivityScale,
        export: Export,
        change: impl Fn(&mut Self) -> bool,
    ) -> Option<(Self, Difference)> {
        let voices = self.voices(parts, scale);
        let mut before = self.written(parts, &voices, system, scale, export);
        let mut after = before;
        if !change(&mut after) {
            return None;
        }
        if before.is_of_the_tx7() && !after.is_of_the_tx7() {
            // The TX7 has no name for what the change writes.
            before = before.for_the_dx1();
            after = before;
            change(&mut after);
        }
        let given = [&before, &after].map(|data| data.given(parts.len(), scale));
        let difference = Difference {
            given,
            key_filter: [&before, &after].map(Self::key_filter),
            system: [&before, &after].map(Self::given_system),
        };
        Some((after, difference))
    }

    /// The part that the DX1's sides are for, of so many: none for one beyond them, and where the
    /// performance is of another instrument.
    #[must_use]
    pub fn side(&self, part: usize, count: usize) -> Option<VoiceSelect> {
        match self.performance.read() {
            FamilyPerformance::Dx1(performance) => sides(&performance, count).nth(part),
            FamilyPerformance::Dx7ii(_) | FamilyPerformance::Tx802(_) => None,
        }
    }

    /// What the system set-up, or the initial one where there is none, says of Keptone's own; none
    /// for a performance of the DX1's format.
    fn given_system(&self) -> Option<GivenSystem> {
        let mut data = *self;
        Some(match data.setup_mut()?.read() {
            FamilySetup::Dx7ii(setup) => GivenSystem {
                master_tune: MasterTune::of_value(setup.master_tune.get()),
                receive_block: block_of(setup.receive_block),
                transmit_block: Some(block_of(setup.transmit_block)),
                programs: None,
            },
            FamilySetup::Tx802(setup) => GivenSystem {
                master_tune: MasterTune::of_value(setup.master_tune.get()),
                receive_block: block_of(setup.voice_block),
                transmit_block: None,
                programs: Some((
                    setup.program_changes.get() != 0,
                    PerformanceChannel::from_step(setup.performance_channel.get()),
                )),
            },
        })
    }

    /// Writes into the system set-up what Keptone's own has otherwise than it says: of a block
    /// beyond the instrument's two the second, and of a channel of another group the one of the
    /// first.
    fn write_system(&mut self, system: &System, export: Export) {
        let Some(given) = self.given_system() else { return };
        let (tune, receive) = match given.programs {
            None => (dx7ii_place::MASTER_TUNE, dx7ii_place::RECEIVE_BLOCK),
            Some(_) => (tx802_place::MASTER_TUNE, tx802_place::VOICE_BLOCK),
        };
        let second = |block: Block| u8::from(block != Block::FIRST);
        let transmit = given.transmit_block.filter(|&block| block != system.transmit_block);
        let selected = PerformanceChannel::of(system);
        let steps = [
            (
                receive,
                (system.receive_block != given.receive_block).then(|| second(system.receive_block)),
            ),
            (
                dx7ii_place::TRANSMIT_BLOCK,
                transmit.map(|_| second(system.transmit_block)),
            ),
            (
                tx802_place::PROGRAM_CHANGES,
                given
                    .programs
                    .filter(|&(on, _)| on != system.program_change)
                    .map(|(on, _)| u8::from(!on)),
            ),
            (
                tx802_place::PERFORMANCE_CHANNEL,
                given
                    .programs
                    .filter(|&(_, channel)| channel != selected)
                    .map(|_| selected.step()),
            ),
        ];
        let tuned = system.master_tune != given.master_tune;
        if !tuned && steps.iter().all(|(_, step)| step.is_none()) {
            return;
        }
        let Some(setup) = self.setup_mut() else { return };
        for (byte, step) in steps {
            if let Some(step) = step {
                setup.put(byte, step);
            }
        }
        if tuned {
            setup.put_value(tune, system.master_tune.value(), export);
        }
    }

    /// Tells of what Keptone's own set-up has and the system set-up does not say.
    fn tell_lost_system(&self, system: &System, mut lost: impl FnMut(Lost)) {
        let Some(given) = self.given_system() else { return };
        let sent = given.transmit_block.unwrap_or(system.transmit_block);
        // Of another group than the first, whose channel of the same number is written.
        let beyond = system.program_select == ProgramSelect::Performance
            && system.performance_channel.is_some_and(|channel| channel >= CHANNELS);
        let otherwise = [
            (system.master_tune != given.master_tune, Lost::MasterTune),
            (system.receive_block != given.receive_block, Lost::ReceiveBlock),
            (system.transmit_block != sent, Lost::TransmitBlock),
            (given.programs.is_some() && beyond, Lost::PerformanceChannel),
        ];
        for (_, what) in otherwise.into_iter().filter(|&(otherwise, _)| otherwise) {
            lost(what);
        }
    }

    /// Whether the performance is one of the TX7's.
    fn is_of_the_tx7(&self) -> bool {
        match self.performance.read() {
            FamilyPerformance::Dx1(performance) => is_of_the_tx7(self.performance.form(), &performance),
            FamilyPerformance::Dx7ii(_) | FamilyPerformance::Tx802(_) => false,
        }
    }

    /// A performance of the TX7's as one of the DX1's that gives the parts the same: both of its
    /// sides without a shift, which the TX7 has not.
    fn for_the_dx1(mut self) -> Self {
        self.number_voices();
        for base in [0, dx1::SIDE] {
            self.performance
                .put_value(base + dx1::KEY_SHIFT, NO_SHIFT, Export::default());
        }
        self
    }

    /// Writes into both sides of a performance of the TX7's the number of the voice that it means
    /// by its place, and by its numbers from then on.
    fn number_voices(&mut self) {
        if let Some(Ok(number)) = self.place.take().map(u8::try_from) {
            for base in [0, dx1::SIDE] {
                self.performance.put(base + dx1::VOICE, number);
            }
        }
    }
}

impl Difference {
    /// Whether it may have something for the part of a number, from 0: for those that a performance
    /// gives, and for every one where the set-up's key filter is another.
    #[must_use]
    pub fn reaches(&self, number: usize) -> bool {
        number < MOST || self.key_filter[0] != self.key_filter[1]
    }

    /// Gives the part of a number, from 0, what the data say otherwise of it with the change, and
    /// the place of its voice where that is another, as [`Arrangement::lay`] gives it to `voice`:
    /// for the caller to give it the voice there, until when none is said to have been selected.
    #[must_use]
    pub fn lay(&self, number: usize, part: &mut Part) -> Option<usize> {
        let [before, after] = self.given.each_ref().map(|given| of_part(given, number));
        let voice = match (before, after) {
            (Some(before), Some(after)) => {
                after.lay_difference(before, part);
                let voice = (after.voice != before.voice).then_some(after.voice);
                if voice.is_some() {
                    part.program = None;
                }
                voice
            }
            (None, Some(after)) => {
                after.lay(part);
                Some(after.voice)
            }
            (Some(_), None) => {
                part.on = false;
                None
            }
            (None, None) => None,
        };
        take(&mut part.key_filter, self.key_filter[0], self.key_filter[1]);
        voice
    }

    /// Gives Keptone's own system set-up what the instrument's says otherwise with the change.
    pub fn lay_system(&self, system: &mut System) {
        let [Some(before), Some(after)] = self.system else {
            return;
        };
        take(&mut system.master_tune, before.master_tune, after.master_tune);
        take(&mut system.receive_block, before.receive_block, after.receive_block);
        if let (Some(before), Some(after)) = (before.transmit_block, after.transmit_block) {
            take(&mut system.transmit_block, before, after);
        }
        if let (Some(before), Some(after)) = (before.programs, after.programs) {
            take(&mut system.program_change, before.0, after.0);
            if after.1 != before.1 {
                after.1.lay(system);
            }
        }
    }
}

impl Given {
    /// Gives it all to a part: its function data where the performance holds them, and not its
    /// voice, after which none is said to have been selected.
    pub fn lay(&self, part: &mut Part) {
        part.on = self.on;
        self.lay_channel(part);
        part.lowest_key = self.lowest_key;
        part.highest_key = self.highest_key;
        part.key_filter = self.key_filter;
        part.note_shift = self.note_shift;
        part.note_limit = self.note_limit;
        part.alternate = self.alternate;
        part.program = None;
        if let Some(function) = &self.function {
            part.function.clone_from(function);
        }
    }

    /// Gives a part the channel that it receives; one that receives every channel has the first
    /// for its own, as a part starts.
    fn lay_channel(&self, part: &mut Part) {
        part.omni = self.channel.is_none();
        part.group = Index::default();
        part.channel = self.channel.unwrap_or_default();
    }

    /// Gives a part what is otherwise than `before` had it, but its voice and its key filter.
    fn lay_difference(&self, before: &Self, part: &mut Part) {
        take(&mut part.on, before.on, self.on);
        if self.channel != before.channel {
            self.lay_channel(part);
        }
        take(&mut part.lowest_key, before.lowest_key, self.lowest_key);
        take(&mut part.highest_key, before.highest_key, self.highest_key);
        take(&mut part.note_shift, before.note_shift, self.note_shift);
        take(&mut part.note_limit, before.note_limit, self.note_limit);
        take(&mut part.alternate, before.alternate, self.alternate);
        let (Some(before), Some(after)) = (&before.function, &self.function) else {
            return;
        };
        let to = &mut part.function;
        take(&mut to.polyphony, before.polyphony, after.polyphony);
        take(
            &mut to.pitch_bend_range,
            before.pitch_bend_range,
            after.pitch_bend_range,
        );
        take(&mut to.pitch_bend_step, before.pitch_bend_step, after.pitch_bend_step);
        take(&mut to.portamento_mode, before.portamento_mode, after.portamento_mode);
        take(&mut to.glissando, before.glissando, after.glissando);
        take(&mut to.portamento_time, before.portamento_time, after.portamento_time);
        for (to, before, after) in [
            (
                &mut to.modulation_wheel,
                before.modulation_wheel,
                after.modulation_wheel,
            ),
            (&mut to.foot_controller, before.foot_controller, after.foot_controller),
            (
                &mut to.breath_controller,
                before.breath_controller,
                after.breath_controller,
            ),
            (&mut to.aftertouch, before.aftertouch, after.aftertouch),
        ] {
            take(&mut to.range, before.range, after.range);
            take(&mut to.assign, before.assign, after.assign);
        }
    }

    /// The channel that it receives, none for every one.
    fn channel(&self) -> Option<u8> {
        self.channel.map(Index::get)
    }

    /// Its lowest and its highest key.
    const fn keys(&self) -> [Index<127>; 2] {
        [self.lowest_key, self.highest_key]
    }

    /// The channel and the keys that it is to be heard by, where it is on.
    fn heard(&self) -> Option<(Option<u8>, [Index<127>; 2])> {
        self.on.then(|| (self.channel(), self.keys()))
    }

    /// Whether a part has one of its function data as it is given; every one where the
    /// performance holds none.
    fn has_function(&self, part: &Part, parameter: FunctionParameter) -> bool {
        self.function
            .as_ref()
            .is_none_or(|function| function.value(parameter).to_bits() == part.function.value(parameter).to_bits())
    }
}

/// Sets a value to what it is after where that is not what it was before.
fn take<T: PartialEq + Copy>(to: &mut T, before: T, after: T) {
    if after != before {
        *to = after;
    }
}

/// What the part of a number is given, if it is given anything.
fn of_part(given: &[Option<Given>; MOST], number: usize) -> Option<&Given> {
    given.get(number)?.as_ref()
}

/// The first or the second of the two blocks of voices that the instruments have.
const fn block_of(second: bool) -> Block {
    if second { Block::SECOND } else { Block::FIRST }
}

/// The parts that are given something, with what they are given.
fn pairs<'a>(parts: &'a [Part], given: &'a [Option<Given>; MOST]) -> impl Iterator<Item = (&'a Part, &'a Given)> {
    // What is given is given from the first part on.
    parts.iter().zip(given.iter().flatten())
}

/// The channel that a part receives, by its number across MIDI 2.0's groups; none for every one.
fn channel_of(part: &Part) -> Option<u8> {
    (!part.omni).then(|| part.own_channel())
}

/// The step for the channel that a part receives, where `every` is the one for every channel and
/// `first` that of the first; none for a channel beyond the first group, which has none.
fn channel_step(part: &Part, every: u8, first: u8) -> Option<u8> {
    match channel_of(part) {
        None => Some(every),
        Some(channel) => (channel < CHANNELS).then_some(first + channel),
    }
}

/// A part's lowest and its highest key.
const fn keys_of(part: &Part) -> [Index<127>; 2] {
    [part.lowest_key, part.highest_key]
}

/// The channel and the keys that a part is heard by, where it is on.
fn heard(part: &Part) -> Option<(Option<u8>, [Index<127>; 2])> {
    part.on.then(|| (channel_of(part), keys_of(part)))
}

/// The note shift of a performance's step.
fn shift(step: f64) -> NoteShift {
    // The step of a byte lies within the numbers that a shift takes.
    NoteShift::new(step - NO_SHIFT).unwrap_or(NoteShift::NONE)
}

/// Whether a performance of the DX1's, read from data of this form, is one of the TX7's: everything
/// that the TX7's manual leaves unnamed but the voices' numbers is 0 \[TX7-MANUAL\].
fn is_of_the_tx7(form: PerformanceForm, performance: &performance::Performance) -> bool {
    let sides = performance.sides.iter().all(|side| {
        side.source_select.get() == 0
            && !side.portamento_pedal
            && !side.program_output
            && !side.sustain_pedal
            && side.key_shift.get() == 0.0
    });
    let whole = performance.dual_detune.get() == 0.0 && performance.split_point.get() == 0;
    // Each dump has the pressure of single keys in a way of its own, and the TX7's manual names the
    // key assign mode in the dump of 64 alone.
    let own = if form == PerformanceForm::Dx1 {
        let mut keys = performance.sides.iter().map(|side| side.single_keys);
        performance.key_assign == KeyAssign::Single && keys.all(|keys| keys == SingleKeys::ZERO)
    } else {
        performance.packed_keys == [PackedKeys::ZERO; 2]
    };
    sides && whole && own
}

/// The sides of a performance of the DX1's format that the parts are: A and B, and of one part
/// alone the side that plays in the single mode, and otherwise A.
fn sides(performance: &performance::Performance, count: usize) -> impl Iterator<Item = VoiceSelect> + use<> {
    let alone = if performance.key_assign == KeyAssign::Single {
        performance.voice_select
    } else {
        VoiceSelect::A
    };
    let sides = if count == 1 {
        [Some(alone), None]
    } else {
        [Some(VoiceSelect::A), Some(VoiceSelect::B)]
    };
    sides.into_iter().flatten()
}

/// The first tone generators of the TX802's instruments, those that name themselves by their voice
/// channel offsets, each with its place.
fn firsts(performance: &tx802::Performance) -> impl Iterator<Item = (usize, &ToneGenerator)> {
    let generators = performance.tone_generators.iter().enumerate();
    generators.filter(|&(place, generator)| first_of(generator) == place)
}

/// The place of the first tone generator of the instrument that a tone generator plays in.
fn first_of(generator: &ToneGenerator) -> usize {
    usize::from(generator.channel_offset.get())
}

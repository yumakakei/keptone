// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a system-exclusive message of the DX7's family does to the values (docs/DESIGN.md §11.2),
//! on the audio thread, at the sample at which it comes: the dumps of voices, of supplements and
//! of fractional scalings, for a part or for the memory; those of performances, for the parts or
//! for their memory, and of system set-ups (§11.7); and the changes of a part's parameters, of a
//! performance's, of a system set-up's and of the master tune.
//!
//! Nothing here allocates, and a message takes a time in proportion to its length. What it says
//! besides, a dump request and what the reader reports, the main thread makes of the message
//! itself, which it is sent as it came (§5); and a message of any other kind changes nothing
//! here.

use keptone_model::arrangement::Arrangement;
use keptone_model::dx7ii::Index;
use keptone_model::id::{Area, PartParameter};
use keptone_model::performance::{DxPerformanceParameter, SensitivityScale, VoiceSelect};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::system::{Block, MasterTune};
use keptone_model::syx::{
    Change, Export, ExportOutOfRange, FamilySetup, Instrument, KeptDump, KeptSetup, Layer, Options, OutOfRange,
    Overlay, ParameterChange, TxStep,
};
use keptone_model::voice::Rounding;

use crate::values::{self, Naming, Of, Values};

/// How the settings have messages read.
#[must_use]
pub fn options(settings: &Settings) -> Options {
    let get = |name| settings::number_of(name).and_then(|number| settings.get(number));
    Options {
        accept_bad_checksum: get("syx.accept_bad_checksum") != Some(Value::Switch(false)),
        out_of_range: match get("syx.out_of_range") {
            Some(Value::Choice(0)) => OutOfRange::Clamp,
            Some(Value::Choice(1)) => OutOfRange::Reject,
            _ => OutOfRange::Keep,
        },
    }
}

/// How the settings have messages taken, and what they say written into what is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rules {
    /// How what a message holds that is not as its format has it is taken.
    pub options: Options,
    /// How the sensitivities of a DX1's performance are.
    pub scale: SensitivityScale,
    /// How a number is written.
    pub export: Export,
}

impl Rules {
    /// Those of the settings.
    #[must_use]
    pub fn of(settings: &Settings) -> Self {
        Self {
            options: options(settings),
            scale: scale(settings),
            export: export(settings),
        }
    }
}

/// How the settings have the sensitivities of a DX1's performance taken as ranges
/// (docs/MATH.md §7.4).
#[must_use]
pub fn scale(settings: &Settings) -> SensitivityScale {
    let number = settings::number_of("syx.performance_sensitivity");
    match number.and_then(|number| settings.get(number)) {
        Some(Value::Choice(1)) => SensitivityScale::Firmware,
        _ => SensitivityScale::Linear,
    }
}

/// Why a message for one of the memories, or for the system set-up, leaves it as it is, in words,
/// none where it does not: they are protected, or there is no room for the block of the memory of
/// voices that is to receive it.
#[must_use]
pub fn refused(message: &[u8], options: Options, values: &Values) -> Option<&'static str> {
    let voices = Overlay::of(message, options).is_some_and(|overlay| overlay.is_bank());
    let kept = || KeptDump::of(message, options).is_some_and(|dump| dump.is_memory() || dump.setup().is_some());
    if !voices && !kept() {
        None
    } else if values.system.memory_protect {
        Some("the memories and the system set-up are protected")
    } else if voices && values.system.receive_block.first_place() >= values.memory.room() {
        Some("there is no memory for the block of voices that is to receive it")
    } else {
        None
    }
}

/// How the settings have messages written.
#[must_use]
pub fn export(settings: &Settings) -> Export {
    let get = |name| settings::number_of(name).and_then(|number| settings.get(number));
    Export {
        rounding: match get("syx.export_rounding") {
            Some(Value::Choice(1)) => Rounding::Floor,
            _ => Rounding::Nearest,
        },
        out_of_range: match get("syx.export_out_of_range") {
            Some(Value::Choice(1)) => ExportOutOfRange::Clamp,
            _ => ExportOutOfRange::Keep,
        },
    }
}

/// What a message has changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Changed {
    /// A parameter of a part has this value.
    Value {
        /// The part.
        part: usize,
        /// The parameter.
        parameter: PartParameter,
        /// The value.
        value: f64,
    },
    /// A part has another patch, or another fractional scaling in the one that it has, which no
    /// parameter names.
    Patch {
        /// The part.
        part: usize,
    },
    /// The patch of a part has another name.
    Name,
    /// Every part, by a performance, which gives them what a part has of its own.
    Parts,
    /// Voices of the memory, or what goes with them, or performances of theirs.
    Memory,
    /// The master tune.
    MasterTune,
    /// What is kept of an instrument, or something of Keptone's own system set-up that no parameter
    /// of the host's names.
    Kept,
}

/// Which dumps came just before the one of a voice, or of 32, and belong to it: a voice has
/// those alone, since one that comes without them is a DX7's.
#[derive(Debug, Clone, Copy, Default)]
struct Companions {
    supplement: bool,
    fractional_scaling: bool,
}

/// The reader of the messages, which keeps what came just before.
#[derive(Debug, Clone)]
pub struct Sysex {
    /// How it takes them.
    rules: Rules,
    /// For each part, and for the memory.
    parts: Vec<Companions>,
    memory: Companions,
}

impl Sysex {
    /// One for so many parts, that reads the messages as the `syx` settings say.
    #[must_use]
    pub fn new(parts: usize, rules: Rules) -> Self {
        Self {
            rules,
            parts: vec![Companions::default(); parts],
            memory: Companions::default(),
        }
    }

    /// How it takes the messages.
    #[must_use]
    pub const fn rules(&self) -> Rules {
        self.rules
    }

    /// Forgets what came before.
    pub fn reset(&mut self) {
        self.parts.fill(Companions::default());
        self.memory = Companions::default();
    }

    /// Takes a message of a group's, from its first byte, 0xF0, to its last, 0xF7, and gives
    /// what it changed to `changed`. What is for a part, the first that is on and receives the
    /// channel that it names takes, and it changes nothing where there is none; what is for the
    /// whole of Keptone, the memories, a performance, a system set-up, and a change of what these
    /// hold that is no side's, is taken on every channel.
    pub fn take(&mut self, group: u8, message: &[u8], values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        let reached = |values: &Values, channel: u8| values.first((group & 15) << 4 | channel);
        let options = self.rules.options;
        if let Some(overlay) = Overlay::of(message, options) {
            if overlay.is_bank() {
                self.lay_memory(&overlay, values, changed);
            } else if let Some(part) = reached(values, overlay.channel().get()) {
                self.lay_part(&overlay, part, values, changed);
            }
        } else if let Some(dump) = KeptDump::of(message, options) {
            self.keep(&dump, values, changed);
        } else if let Some(ParameterChange { channel, change, .. }) = ParameterChange::of(message, options) {
            let part = reached(values, channel.get());
            if let Some(tune) = master_tune(change) {
                values.system.master_tune = tune;
                changed(Changed::MasterTune);
            } else if !self.rearrange(change, part, values, changed)
                && let Some(part) = part
            {
                self.change(change, part, values, changed);
            }
        }
    }

    /// Gives a part a voice, a supplement or a fractional scaling.
    fn lay_part(&mut self, overlay: &Overlay<'_>, part: usize, values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        let (Some(companions), Some(taken)) = (self.parts.get_mut(part), values.parts.get_mut(part)) else {
            return;
        };
        let patch = &mut taken.patch;
        overlay.lay(0, patch);
        let before = companions.follow(overlay.layer());
        if overlay.layer() == Layer::Voice {
            before.keep(&mut patch.supplement, &mut patch.fractional_scaling);
        }
        if let Some(codes) = overlay.name(0) {
            values.rename(part, codes);
        }
        changed(Changed::Patch { part });
    }

    /// Gives the parts a performance; or, unless they are protected, their memory performances, or
    /// the system set-up and the parts what an instrument's has for them.
    fn keep(&mut self, dump: &KeptDump<'_>, values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        let protected = values.system.memory_protect;
        if dump.is_memory() {
            if !protected {
                values.performances.take(dump);
                changed(Changed::Memory);
            }
        } else if let Some(performance) = dump.performance(0) {
            values.perform(performance, None, self.rules.scale);
            // The voices of the memory that the parts have now came without those.
            self.parts.fill(Companions::default());
            changed(Changed::Parts);
        } else if let Some(setup) = dump.setup().filter(|_| !protected) {
            let whole = |arrangement: &mut Arrangement| arrangement.replace_setup(setup);
            let of = (setup.form().instrument(), Of::Setup);
            values.rearrange(of, self.rules, whole, changed);
        }
    }

    /// Changes a parameter of a performance or of a system set-up, or one of the TX7's own that a
    /// part has, `part` being the one that takes the message, if any does; and says whether the
    /// change is of one of these.
    fn rearrange(
        &mut self,
        change: Change,
        part: Option<usize>,
        values: &mut Values,
        changed: &mut dyn FnMut(Changed),
    ) -> bool {
        let (instrument, of, number, step) = match change {
            Change::Performance(change) => {
                let (parameter, count) = (change.parameter(), values.parts.len());
                let side = || values.arrangement(Instrument::Dx1).side(part?, count);
                let side = if parameter.is_of_a_side() {
                    side()
                } else {
                    Some(VoiceSelect::A)
                };
                let Some(parameter) = side.and_then(|side| parameter.of(side)) else {
                    return true;
                };
                let number = u16::from(parameter.number());
                (Instrument::Dx1, Of::Performance, number, change.step())
            }
            Change::Dx7iiPerformance(change) => {
                let number = u16::from(change.parameter().number());
                (Instrument::Dx7ii, Of::Performance, number, change.step())
            }
            Change::Tx802Performance(change) => {
                let number = u16::from(change.parameter().number());
                (Instrument::Tx802, Of::Performance, number, change.step())
            }
            Change::System(change) => {
                let byte = u16::from(change.parameter().byte());
                (Instrument::Dx7ii, Of::Setup, byte, change.step())
            }
            Change::Tx(change) => {
                if let Some(part) = part {
                    limit(change, part, values, changed);
                }
                return true;
            }
            _ => return false,
        };
        let write = |arrangement: &mut Arrangement| match of {
            Of::Performance => u8::try_from(number).is_ok_and(|number| arrangement.performance_mut().put(number, step)),
            Of::Setup => arrangement.setup_mut().is_some_and(|setup| setup.put(number, step)),
        };
        values.rearrange((instrument, of), self.rules, write, changed);
        if of == Of::Setup && number == PROTECT {
            // Which its change alone sets.
            if let Some(FamilySetup::Dx7ii(setup)) = values.setup.as_ref().map(KeptSetup::read) {
                values.system.memory_protect = setup.protect.internal;
            }
        }
        self.parts.fill(Companions::default());
        true
    }

    /// Gives the memory voices, supplements or fractional scalings, unless it is protected: to the
    /// places of the block that the system set-up says, as far as there is room for it.
    fn lay_memory(&mut self, overlay: &Overlay<'_>, values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        if values.system.memory_protect {
            return;
        }
        let voices = overlay.layer() == Layer::Voice;
        let before = self.memory.follow(overlay.layer());
        let block: Block = values.system.receive_block;
        let laid = values.memory.lay(block, overlay.count(), voices, |place, patch, name| {
            overlay.lay(place, patch);
            if let Some(codes) = overlay.name(place) {
                *name = Naming::of(codes);
            }
            if voices {
                before.keep(&mut patch.supplement, &mut patch.fractional_scaling);
            }
        });
        if laid {
            changed(Changed::Memory);
        }
    }

    /// Changes a parameter of a part's.
    fn change(&mut self, change: Change, part: usize, values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        let (Some(companions), Some(taken)) = (self.parts.get_mut(part), values.parts.get_mut(part)) else {
            return;
        };
        if let Some((place, code)) = change.character() {
            *companions = Companions::default();
            values.write_name(part, place, code);
            changed(Changed::Name);
            return;
        }
        let before = values::numbers(taken, PartParameter::all());
        if !change.lay(taken) {
            return;
        }
        *companions = Companions::default();
        if matches!(change, Change::FractionalScaling(_)) {
            changed(Changed::Patch { part });
            return;
        }
        values::tell_numbers((part, taken), PartParameter::all(), &before, changed);
    }
}

/// The byte of the DX7II's system set-up that holds the memories' protect.
const PROTECT: u16 = 19;

/// Gives a part one of the note limits of the TX7's, numbers 5 and 6 of its own function
/// parameters: its lowest key, or its highest.
fn limit(change: TxStep, part: usize, values: &mut Values, changed: &mut dyn FnMut(Changed)) {
    let (Some(taken), Some(key)) = (values.parts.get_mut(part), Index::new(change.step())) else {
        return;
    };
    let own = || PartParameter::all().filter(|parameter| parameter.area() == Area::Part);
    let before = values::numbers(taken, own());
    match change.parameter().number() {
        5 => taken.lowest_key = key,
        6 => taken.highest_key = key,
        _ => return,
    }
    values::tell_numbers((part, taken), own(), &before, changed);
}

impl Companions {
    /// What came just before a dump, after which it stands: nothing before what comes after a
    /// voice, and a supplement or a fractional scaling beside what came before it.
    fn follow(&mut self, layer: Layer) -> Self {
        let before = *self;
        match layer {
            Layer::Voice => *self = Self::default(),
            Layer::Supplement => self.supplement = true,
            Layer::FractionalScaling => self.fractional_scaling = true,
        }
        before
    }

    /// Leaves a voice what came just before it alone.
    fn keep<S, F>(self, supplement: &mut Option<S>, fractional_scaling: &mut Option<F>) {
        if !self.supplement {
            *supplement = None;
        }
        if !self.fractional_scaling {
            *fractional_scaling = None;
        }
    }
}

/// The master tune that a change gives, where it is one of it.
fn master_tune(change: Change) -> Option<MasterTune> {
    match change {
        Change::Performance(change) if change.parameter() == DxPerformanceParameter::MASTER_TUNE => {
            Some(MasterTune::of_step(change.step()))
        }
        _ => None,
    }
}

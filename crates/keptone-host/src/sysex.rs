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
//! for their memory (§11.7); and the changes of a part's parameters and of the master tune.
//!
//! Nothing here allocates, and a message takes a time in proportion to its length. What it says
//! besides, a dump request and what the reader reports, the main thread makes of the message
//! itself, which it is sent as it came (§5); and a message of any other kind changes nothing
//! here.

use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::performance::{DxPerformanceParameter, SensitivityScale};
use keptone_model::settings::{self, Settings, Value};
use keptone_model::system::{Block, MasterTune};
use keptone_model::syx::{
    Change, Export, ExportOutOfRange, KeptDump, Layer, Options, OutOfRange, Overlay, ParameterChange,
};
use keptone_model::voice::Rounding;

use crate::values::{Naming, Values};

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

/// Why a message for one of the memories leaves it as it is, in words, none where it does not: the
/// memories are protected, or there is no room for the block of the memory of voices that is to
/// receive it.
#[must_use]
pub fn refused(message: &[u8], options: Options, values: &Values) -> Option<&'static str> {
    let voices = Overlay::of(message, options).is_some_and(|overlay| overlay.is_bank());
    if !voices && !KeptDump::of(message, options).is_some_and(|dump| dump.is_memory()) {
        None
    } else if values.system.memory_protect {
        Some("the memories are protected")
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
    /// How it takes what a message holds that is not as its format has it, and a performance's
    /// sensitivities.
    options: Options,
    scale: SensitivityScale,
    /// For each part, and for the memory.
    parts: Vec<Companions>,
    memory: Companions,
}

impl Sysex {
    /// One for so many parts, that reads the messages as the `syx` settings say.
    #[must_use]
    pub fn new(parts: usize, options: Options, scale: SensitivityScale) -> Self {
        Self {
            options,
            scale,
            parts: vec![Companions::default(); parts],
            memory: Companions::default(),
        }
    }

    /// How it takes the sensitivities of a performance.
    #[must_use]
    pub const fn scale(&self) -> SensitivityScale {
        self.scale
    }

    /// Forgets what came before.
    pub fn reset(&mut self) {
        self.parts.fill(Companions::default());
        self.memory = Companions::default();
    }

    /// Takes a message of a group's, from its first byte, 0xF0, to its last, 0xF7, and gives
    /// what it changed to `changed`. What is for a part, the first that is on and receives the
    /// channel that it names takes, and it changes nothing where there is none; what is for the
    /// whole of Keptone, the memories, a performance and the master tune, is taken on every channel.
    pub fn take(&mut self, group: u8, message: &[u8], values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        let reached = |values: &Values, channel: u8| values.first((group & 15) << 4 | channel);
        if let Some(overlay) = Overlay::of(message, self.options) {
            if overlay.is_bank() {
                self.lay_memory(&overlay, values, changed);
            } else if let Some(part) = reached(values, overlay.channel().get()) {
                self.lay_part(&overlay, part, values, changed);
            }
        } else if let Some(dump) = KeptDump::of(message, self.options) {
            self.keep(&dump, values, changed);
        } else if let Some(ParameterChange { channel, change, .. }) = ParameterChange::of(message, self.options) {
            if let Some(tune) = master_tune(change) {
                values.system.master_tune = tune;
                changed(Changed::MasterTune);
            } else if let Some(part) = reached(values, channel.get()) {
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

    /// Gives the parts a performance, or their memory performances, unless it is protected.
    fn keep(&mut self, dump: &KeptDump<'_>, values: &mut Values, changed: &mut dyn FnMut(Changed)) {
        if dump.is_memory() {
            if !values.system.memory_protect {
                values.performances.take(dump);
                changed(Changed::Memory);
            }
        } else if let Some(performance) = dump.performance(0) {
            values.perform(performance, None, self.scale);
            // The voices of the memory that the parts have now came without those.
            self.parts.fill(Companions::default());
            changed(Changed::Parts);
        }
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
        let before = numbers(taken);
        if !change.lay(taken) {
            return;
        }
        *companions = Companions::default();
        if matches!(change, Change::FractionalScaling(_)) {
            changed(Changed::Patch { part });
            return;
        }
        for ((parameter, before), after) in PartParameter::all().zip(before).zip(numbers(taken)) {
            if before.to_bits() != after.to_bits() {
                changed(Changed::Value {
                    part,
                    parameter,
                    value: after,
                });
            }
        }
    }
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

/// The value of each of a part's parameters, 0 for a supplement's where it has none.
fn numbers(part: &Part) -> [f64; PartParameter::COUNT] {
    let mut numbers = [0.0; PartParameter::COUNT];
    for (number, parameter) in numbers.iter_mut().zip(PartParameter::all()) {
        *number = part.value(parameter).unwrap_or(0.0);
    }
    numbers
}

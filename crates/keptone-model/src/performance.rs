// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The performances of the DX1, the DX5 and the TX7, every parameter of which is
//! typed.
//!
//! A performance holds, for each of its two sides, A and B, the number of its
//! voice and what plays it, the instrument's own keyboard or a MIDI channel;
//! what the DX7 keeps as its function data ([`crate::function`]): mono or poly,
//! the pitch bend's range and step, the portamento's time, glissando and mode,
//! and the four controllers, each with a sensitivity of 0 to 15 where the DX7
//! has a range of 0 to 99; which pedals act on it, how far it shifts the keys,
//! how far its output is attenuated and whether that goes to the program output
//! too; and the DX1's sensitivities to the pressure of a single key. It holds how
//! the keys are assigned to the sides, which side plays alone, the detune of the
//! dual mode, the split point, and a name of thirty letters \[DX1-SERVICE\]
//! \[DX5-FORMAT\] \[TX7-MANUAL\]. The DX7 takes side A's as its function data
//! from a dump of one performance \[DX7-MANUAL\] \[AJXS-ROM\], and the TX7 takes
//! the side that the voice memory select names, into the function memory of its
//! voice; each of the three keeps 64 performances, and dumps them packed into 64
//! bytes each. [`Side::function`] gives a side's function data, its
//! sensitivities taken to ranges as `syx.performance_sensitivity` says
//! (docs/MATH.md §7.4), and [`Side::with_function`] the side with function data
//! in the place of its own.
//!
//! [`PerformanceParameter`] numbers a performance's parameters as the dump of
//! one performance lays them out, 0 to 93, and [`DxPerformanceParameter`]
//! those of the performance parameter change, which the three receive. As in
//! a voice, each number is a [`Value`] of its scale, which may lie between its
//! steps, each choice an enumeration, each switch a `bool`, and what names a
//! voice, a channel or a key an [`Index`].

use std::fmt;

use crate::dx7ii::Index;
use crate::function::{Assign, Controller, Function, Polyphony, PortamentoMode};
use crate::voice::{self, Rounding, Value};

/// A controller of a side: its sensitivity and what it is assigned to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Effect {
    /// How far it modulates at its fullest, 0 to 15.
    pub sensitivity: Value<15>,
    /// What it modulates.
    pub assign: Assign,
}

impl Effect {
    /// No sensitivity, assigned to nothing.
    const NONE: Self = Self {
        sensitivity: Value::ZERO,
        assign: Assign {
            pitch: false,
            amplitude: false,
            eg_bias: false,
        },
    };
}

/// How the pressure of a single key raises the level of a side's operators on
/// the DX1, whose keys each sense it: its KEY INDIVIDUAL AFTER TOUCH
/// \[DX1-MANUAL\] \[DX1-SERVICE\].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SingleKeys {
    /// The sensitivity of all the operators together, 0 to 15.
    pub sensitivity: Value<15>,
    /// Each operator's own, OP1's first, 0 to 15.
    pub operators: [Value<15>; 6],
    /// How fast the level falls once a key that is still held is no longer
    /// pressed, 0 to 99, at which it falls at once.
    pub decay_rate: Value<99>,
    /// How fast it falls once the key is released, 0 to 99.
    pub release_rate: Value<99>,
}

impl SingleKeys {
    /// Every byte 0, as a performance of the TX7's has them, which has no such sensitivity.
    pub(crate) const ZERO: Self = Self {
        sensitivity: Value::ZERO,
        operators: [Value::ZERO; 6],
        decay_rate: Value::ZERO,
        release_rate: Value::ZERO,
    };

    /// The initial performance's: no sensitivity, and rates of 99
    /// \[DX1-MANUAL\] p. 44.
    fn initial() -> Self {
        Self {
            sensitivity: Value::ZERO,
            operators: [Value::ZERO; 6],
            decay_rate: Value::saturating(99),
            release_rate: Value::saturating(99),
        }
    }
}

/// One side of a performance, A or B: its voice and what plays it, the DX7's
/// function data on the performance's scales, and what its instrument does with
/// it besides.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "a side holds four switches")]
pub struct Side {
    /// The number of its voice, 0 to 127: on the DX1, 0 to 31 one of those that
    /// it keeps for side A and 32 to 63 one of those for side B, and from 64 on a
    /// cartridge's, in the same order \[DX1-SERVICE\] \[DX5-DUMPS\].
    pub voice: Index<127>,
    /// What plays it: 0 the instrument's own keyboard, and 1 to 16 the MIDI
    /// channel that it receives.
    pub source_select: Index<16>,
    /// Mono or poly.
    pub polyphony: Polyphony,
    /// The pitch bend's range in semitones, 0 to 12.
    pub pitch_bend_range: Value<12>,
    /// The pitch bend's step, 0 to 12.
    pub pitch_bend_step: Value<12>,
    /// The portamento's time, 0 to 99.
    pub portamento_time: Value<99>,
    /// Whether the portamento moves by notes, glissando.
    pub glissando: bool,
    /// The portamento's mode.
    pub portamento_mode: PortamentoMode,
    /// Whether the portamento's pedal and knob act on it.
    pub portamento_pedal: bool,
    /// The modulation wheel.
    pub modulation_wheel: Effect,
    /// The foot controller.
    pub foot_controller: Effect,
    /// The aftertouch.
    pub aftertouch: Effect,
    /// The breath controller.
    pub breath_controller: Effect,
    /// The pressure of a single key.
    pub single_keys: SingleKeys,
    /// The level of the side's output, 0 to 7, at which it is full: the audio
    /// output level attenuator \[DX5-MANUAL\].
    pub attenuation: Value<7>,
    /// Whether its output goes to the program output as well.
    pub program_output: bool,
    /// Whether the sustain pedal acts on it.
    pub sustain_pedal: bool,
    /// How far it shifts the keys, in semitones from two octaves down: 0 to 48,
    /// 24 for none.
    pub key_shift: Value<48>,
}

impl Side {
    /// A side of the initial performance \[DX1-MANUAL\] p. 44, whose voice, which
    /// the manual does not name, is this one.
    fn initial(voice: u8) -> Self {
        Self {
            voice: Index::saturating(voice),
            source_select: Index::saturating(0),
            polyphony: Polyphony::Poly,
            pitch_bend_range: Value::saturating(5),
            pitch_bend_step: Value::ZERO,
            portamento_time: Value::ZERO,
            glissando: false,
            portamento_mode: PortamentoMode::Retain,
            portamento_pedal: true,
            modulation_wheel: Effect {
                sensitivity: Value::saturating(15),
                assign: Assign {
                    pitch: true,
                    amplitude: false,
                    eg_bias: false,
                },
            },
            foot_controller: Effect::NONE,
            aftertouch: Effect::NONE,
            breath_controller: Effect::NONE,
            single_keys: SingleKeys::initial(),
            attenuation: Value::saturating(7),
            program_output: false,
            sustain_pedal: true,
            key_shift: Value::saturating(24),
        }
    }

    /// The DX7's function data of the side: each field as it is, and each
    /// controller's range its sensitivity taken to the scale of 0 to 99 by
    /// `scale` (docs/MATH.md §7.4). The rest of the side is not function data.
    #[must_use]
    pub fn function(&self, scale: SensitivityScale) -> Function {
        let controller = |effect: Effect| Controller {
            range: scale.range(effect.sensitivity),
            assign: effect.assign,
        };
        Function {
            polyphony: self.polyphony,
            pitch_bend_range: self.pitch_bend_range,
            pitch_bend_step: self.pitch_bend_step,
            portamento_mode: self.portamento_mode,
            glissando: self.glissando,
            portamento_time: self.portamento_time,
            modulation_wheel: controller(self.modulation_wheel),
            foot_controller: controller(self.foot_controller),
            breath_controller: controller(self.breath_controller),
            aftertouch: controller(self.aftertouch),
        }
    }

    /// The side with function data in the place of its own: each field as it is,
    /// and each controller's sensitivity its range taken to the scale of 0 to 15
    /// as 15r/99, which a dump rounds to a step as `syx.export_rounding` says
    /// (docs/MATH.md §7.4).
    #[must_use]
    pub fn with_function(self, function: &Function) -> Self {
        let effect = |controller: Controller| Effect {
            sensitivity: Value::finite(15.0 * controller.range.get() / 99.0),
            assign: controller.assign,
        };
        Self {
            polyphony: function.polyphony,
            pitch_bend_range: function.pitch_bend_range,
            pitch_bend_step: function.pitch_bend_step,
            portamento_time: function.portamento_time,
            glissando: function.glissando,
            portamento_mode: function.portamento_mode,
            modulation_wheel: effect(function.modulation_wheel),
            foot_controller: effect(function.foot_controller),
            aftertouch: effect(function.aftertouch),
            breath_controller: effect(function.breath_controller),
            ..self
        }
    }

    /// A field's value: its [`Value`], or the number of an [`Index`] or the step
    /// of an enumeration, a switch or an assignment.
    fn value(&self, field: SideField) -> f64 {
        match field {
            SideField::Voice => f64::from(self.voice.get()),
            SideField::SourceSelect => f64::from(self.source_select.get()),
            SideField::Polyphony => f64::from(self.polyphony.step()),
            SideField::PitchBendRange => self.pitch_bend_range.get(),
            SideField::PitchBendStep => self.pitch_bend_step.get(),
            SideField::PortamentoTime => self.portamento_time.get(),
            SideField::Glissando => f64::from(self.glissando),
            SideField::PortamentoMode => f64::from(self.portamento_mode.step()),
            SideField::PortamentoPedal => f64::from(self.portamento_pedal),
            SideField::Sensitivity(controller) => self.effect(controller).sensitivity.get(),
            SideField::Assign(controller) => f64::from(self.effect(controller).assign.step()),
            SideField::SingleKeys => self.single_keys.sensitivity.get(),
            SideField::SingleKeysOperator(operator) => self.single_keys.operators[operator].get(),
            SideField::SingleKeysDecay => self.single_keys.decay_rate.get(),
            SideField::SingleKeysRelease => self.single_keys.release_rate.get(),
            SideField::Attenuation => self.attenuation.get(),
            SideField::ProgramOutput => f64::from(self.program_output),
            SideField::SustainPedal => f64::from(self.sustain_pedal),
            SideField::KeyShift => self.key_shift.get(),
        }
    }

    /// Sets a field to a step, or to its largest if the step is more, but for a
    /// number's where `keep`.
    fn set_step(&mut self, field: SideField, step: u8, keep: bool) {
        match field {
            SideField::Voice => self.voice = Index::saturating(step),
            SideField::SourceSelect => self.source_select = Index::saturating(step),
            SideField::Polyphony => self.polyphony = Polyphony::saturating(step),
            SideField::PitchBendRange => self.pitch_bend_range = Value::of_step(step, keep),
            SideField::PitchBendStep => self.pitch_bend_step = Value::of_step(step, keep),
            SideField::PortamentoTime => self.portamento_time = Value::of_step(step, keep),
            SideField::Glissando => self.glissando = step != 0,
            SideField::PortamentoMode => self.portamento_mode = PortamentoMode::saturating(step),
            SideField::PortamentoPedal => self.portamento_pedal = step != 0,
            SideField::Sensitivity(controller) => self.effect_mut(controller).sensitivity = Value::of_step(step, keep),
            SideField::Assign(controller) => self.effect_mut(controller).assign = Assign::saturating(step),
            SideField::SingleKeys => self.single_keys.sensitivity = Value::of_step(step, keep),
            SideField::SingleKeysOperator(operator) => {
                self.single_keys.operators[operator] = Value::of_step(step, keep);
            }
            SideField::SingleKeysDecay => self.single_keys.decay_rate = Value::of_step(step, keep),
            SideField::SingleKeysRelease => self.single_keys.release_rate = Value::of_step(step, keep),
            SideField::Attenuation => self.attenuation = Value::of_step(step, keep),
            SideField::ProgramOutput => self.program_output = step != 0,
            SideField::SustainPedal => self.sustain_pedal = step != 0,
            SideField::KeyShift => self.key_shift = Value::of_step(step, keep),
        }
    }

    /// The controller of an index, in the order of the dump: 0 for the
    /// modulation wheel, then the foot controller, the aftertouch and the
    /// breath controller.
    const fn effect(&self, controller: usize) -> &Effect {
        match controller {
            0 => &self.modulation_wheel,
            1 => &self.foot_controller,
            2 => &self.aftertouch,
            _ => &self.breath_controller,
        }
    }

    /// The controller of an index, to be set.
    const fn effect_mut(&mut self, controller: usize) -> &mut Effect {
        match controller {
            0 => &mut self.modulation_wheel,
            1 => &mut self.foot_controller,
            2 => &mut self.aftertouch,
            _ => &mut self.breath_controller,
        }
    }
}

/// How a sensitivity of 0 to 15 becomes a range of 0 to 99: the setting
/// `syx.performance_sensitivity` (docs/MATH.md §7.4, §17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SensitivityScale {
    /// In proportion, 99s/15, 15 giving 99 and the steps between giving
    /// values between the range's steps: the default.
    #[default]
    Linear,
    /// As the DX7's firmware takes it, ⌊53s/8⌋: 0, 6, 13, 19, …, 92, 99
    /// \[AJXS-ROM\].
    Firmware,
}

impl SensitivityScale {
    /// The range of a sensitivity.
    #[must_use]
    pub fn range(self, sensitivity: Value<15>) -> Value<99> {
        let s = sensitivity.get();
        // 99s and 53s are exact for every step, and so is the division by 8;
        // the division by 15 is correctly rounded, and 15 gives 99 exactly.
        let range = match self {
            Self::Linear => 99.0 * s / 15.0,
            Self::Firmware => (53.0 * s / 8.0).floor(),
        };
        Value::finite(range)
    }
}

/// One of the two sides; and, as a performance's voice memory select, 0 or 1,
/// which \[TX7-MANUAL\] names A and B in that order, the one that plays in the
/// single mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VoiceSelect {
    /// 0: side A.
    A,
    /// 1: side B.
    B,
}

impl VoiceSelect {
    /// The side of a step, if the step is 0 or 1.
    #[must_use]
    pub const fn from_step(step: u8) -> Option<Self> {
        match step {
            0 => Some(Self::A),
            1 => Some(Self::B),
            _ => None,
        }
    }

    /// The side of a step, or B if the step is more than 1.
    const fn saturating(step: u8) -> Self {
        if step == 0 { Self::A } else { Self::B }
    }

    /// Its step.
    #[must_use]
    pub const fn step(self) -> u8 {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
}

/// How the keys are assigned to the sides, by its step \[TX7-MANUAL\]: a side
/// alone, both on every key, or each on a part of the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyAssign {
    /// 0: SINGLE, the side the voice memory select names.
    Single,
    /// 1: DUAL.
    Dual,
    /// 2: SPLIT.
    Split,
}

impl KeyAssign {
    /// The mode of a step, if the step is 0 to 2.
    #[must_use]
    pub const fn from_step(step: u8) -> Option<Self> {
        match step {
            0 => Some(Self::Single),
            1 => Some(Self::Dual),
            2 => Some(Self::Split),
            _ => None,
        }
    }

    /// The mode of a step, or the last if the step is more than 2.
    pub(crate) const fn saturating(step: u8) -> Self {
        match step {
            0 => Self::Single,
            1 => Self::Dual,
            _ => Self::Split,
        }
    }

    /// Its step.
    #[must_use]
    pub const fn step(self) -> u8 {
        match self {
            Self::Single => 0,
            Self::Dual => 1,
            Self::Split => 2,
        }
    }
}

/// A performance's name: thirty bytes of seven bits, ASCII as the dumps have
/// it, kept as they come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PerformanceName([u8; 30]);

impl PerformanceName {
    /// The name of thirty bytes, if each is below 128.
    #[must_use]
    pub fn new(bytes: [u8; 30]) -> Option<Self> {
        bytes.iter().all(|&byte| byte < 0x80).then_some(Self(bytes))
    }

    /// Its bytes.
    #[must_use]
    pub const fn bytes(self) -> [u8; 30] {
        self.0
    }
}

/// What a packed performance has of a side in which the DX1 keeps the side's
/// [`SingleKeys`], in a layout that no document gives and that differs from the
/// dump's of one: the ninth to the fourteenth of its sixteen bytes, of which the
/// last two are the rates as far as the DX5's factory performances show
/// \[DX5-DUMPS\], and bit 5 of the fifteenth, a byte of its own here, which they
/// all leave clear. They are kept as they come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PackedKeys([u8; 7]);

impl PackedKeys {
    /// The initial performance's, as most of the DX5's factory performances have
    /// them: no sensitivity, and rates of 99.
    pub const INITIAL: Self = Self([0, 0, 0, 0, 99, 99, 0]);

    /// Every byte 0, as a performance of the TX7's has them, whose manual leaves them unnamed.
    pub(crate) const ZERO: Self = Self([0; 7]);

    /// The bytes, if each of the first six is below 128 and the last is 0 or 1.
    #[must_use]
    pub fn new(bytes: [u8; 7]) -> Option<Self> {
        let [keys @ .., bit] = bytes;
        (keys.iter().all(|&byte| byte < 0x80) && bit < 2).then_some(Self(bytes))
    }

    /// What the sixteen bytes of a packed side, data of a message's, have of
    /// them.
    pub(crate) const fn of_packed(side: &[u8; 16]) -> Self {
        Self([
            side[8],
            side[9],
            side[10],
            side[11],
            side[12],
            side[13],
            side[14] >> 5 & 0x01,
        ])
    }

    /// The bytes.
    #[must_use]
    pub const fn bytes(self) -> [u8; 7] {
        self.0
    }
}

/// A performance of the DX1, the DX5 and the TX7.
///
/// Either dump holds all of it but for what the other alone has a place for:
/// the dump of one performance each side's [`SingleKeys`], and the dump of 64 its
/// [`PackedKeys`]. A performance read from a dump has what that leaves out as
/// [`Performance::initial`] has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Performance {
    /// Side A, then side B.
    pub sides: [Side; 2],
    /// How the keys are assigned to the sides.
    pub key_assign: KeyAssign,
    /// Which side plays in the single mode.
    pub voice_select: VoiceSelect,
    /// The detune of the two sides in the dual mode, 0 to 15, which raises A and
    /// lowers B \[DX5-MANUAL\].
    pub dual_detune: Value<15>,
    /// Side B's lowest key in the split mode, 0 to 99 for MIDI's keys 21 to 120,
    /// as a voice's break point counts them \[DX5-MANUAL\] \[DX5-DUMPS\].
    pub split_point: Index<99>,
    /// The name.
    pub name: PerformanceName,
    /// What the dump of 64 has of each side in the place of its [`SingleKeys`].
    pub packed_keys: [PackedKeys; 2],
}

impl Performance {
    /// The DX1's initial performance \[DX1-MANUAL\] p. 44: both sides played by
    /// its own keyboard, poly, a pitch bend of five semitones, the modulation
    /// wheel on the pitch in full, both pedals on, the full level, no shift, no
    /// detune, the split point at C3 and a blank name. What the manual's list
    /// does not have is the least here: side A alone, and the first of the voices
    /// that the DX1 keeps for each side.
    #[must_use]
    pub fn initial() -> Self {
        Self {
            sides: [Side::initial(0), Side::initial(32)],
            key_assign: KeyAssign::Single,
            voice_select: VoiceSelect::A,
            dual_detune: Value::ZERO,
            split_point: Index::saturating(39),
            name: PerformanceName([b' '; 30]),
            packed_keys: [PackedKeys::INITIAL; 2],
        }
    }

    /// A parameter's value: its [`Value`], or the number of an [`Index`] or the
    /// step of an enumeration, a switch, an assignment or a byte of the name.
    #[must_use]
    pub fn value(&self, parameter: PerformanceParameter) -> f64 {
        match parameter.field() {
            Field::Side(side, field) => self.sides[side].value(field),
            Field::KeyAssign => f64::from(self.key_assign.step()),
            Field::VoiceSelect => f64::from(self.voice_select.step()),
            Field::DualDetune => self.dual_detune.get(),
            Field::SplitPoint => f64::from(self.split_point.get()),
            Field::Name(i) => f64::from(self.name.0[i]),
        }
    }

    /// The step of a parameter on its scale, as a dump carries it under
    /// `syx.export_out_of_range = clamp`: its value rounded by `rounding`, a
    /// value beyond the parameter's scale taken as its nearer end.
    #[must_use]
    pub fn step(&self, parameter: PerformanceParameter, rounding: Rounding) -> u8 {
        rounding.apply(self.value(parameter)).min(parameter.largest())
    }

    /// Whether a parameter's value is a step, an integer on its scale, which a
    /// dump holds exactly.
    #[must_use]
    pub fn is_step(&self, parameter: PerformanceParameter) -> bool {
        voice::is_step_of(self.value(parameter), parameter.largest())
    }

    /// Sets a parameter to a step. If the step is no more than the parameter's
    /// largest ([`PerformanceParameter::largest`]), the parameter takes it and
    /// the result is true; if it is more, the parameter takes its largest and
    /// the result is false.
    pub fn set_step(&mut self, parameter: PerformanceParameter, step: u8) -> bool {
        self.put_step(parameter, step, false)
    }

    /// Sets a parameter to a step as `syx.out_of_range = keep` reads it
    /// (docs/DESIGN.md §11.2): a number takes the step as its value, beyond its
    /// scale too, and anything else takes it as [`Performance::set_step`] sets
    /// it, its largest where the step is more. The result says whether the step
    /// lies within the parameter's range.
    pub fn keep_step(&mut self, parameter: PerformanceParameter, step: u8) -> bool {
        self.put_step(parameter, step, true)
    }

    /// Sets a parameter to a step, a number's beyond its scale too where `keep`.
    fn put_step(&mut self, parameter: PerformanceParameter, step: u8, keep: bool) -> bool {
        match parameter.field() {
            Field::Side(side, field) => self.sides[side].set_step(field, step, keep),
            Field::KeyAssign => self.key_assign = KeyAssign::saturating(step),
            Field::VoiceSelect => self.voice_select = VoiceSelect::saturating(step),
            Field::DualDetune => self.dual_detune = Value::of_step(step, keep),
            Field::SplitPoint => self.split_point = Index::saturating(step),
            Field::Name(i) => self.name.0[i] = step.min(0x7f),
        }
        step <= parameter.largest()
    }
}

/// A parameter of a performance, by its byte in the dump of one performance,
/// 0 to 93 \[DX5-FORMAT\] \[TX7-MANUAL\]: side A's thirty bytes, 0 to 29, with the
/// number of its voice at 0, the source select at 1, mono/poly at 2, the pitch
/// bend's range and step at 3 and 4, the portamento's time, glissando, mode and
/// pedal at 5 to 8, the sensitivity and the assignment of the modulation wheel,
/// the foot controller, the aftertouch and the breath controller at 9 to 16, the
/// sensitivity to single keys, the instrument's and OP1's to OP6's, at 17 to 23,
/// its decay and release rates at 24 and 25 \[DX1-SERVICE\], the attenuation at
/// 26, the program output and the sustain pedal at 27 and 28, and the key shift at
/// 29; side B's, 30 to 59, in the same order; the key assign mode at 60, the voice
/// memory select at 61, the dual mode's detune at 62 and the split point at 63;
/// and the name at 64 to 93.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PerformanceParameter(pub(crate) u8);

impl PerformanceParameter {
    /// The number of parameters: 94.
    pub const COUNT: u8 = 94;

    /// The parameter of a number, if the number is below 94.
    #[must_use]
    pub fn new(number: u8) -> Option<Self> {
        (number < Self::COUNT).then_some(Self(number))
    }

    /// Its number.
    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }

    /// Every parameter, in the order of their numbers.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).map(Self)
    }

    /// Whether it is a number, a side's pitch bend range and step, portamento
    /// time, sensitivities, rates, attenuation or key shift, or the dual mode's
    /// detune, which take any finite value (docs/MATH.md §0.5), and which a dump
    /// read under `syx.out_of_range = keep` holds beyond its scale as it came
    /// (docs/DESIGN.md §11.2).
    #[must_use]
    pub fn is_number(self) -> bool {
        match self.field() {
            Field::Side(_, field) => field.is_number(),
            Field::DualDetune => true,
            Field::KeyAssign | Field::VoiceSelect | Field::SplitPoint | Field::Name(_) => false,
        }
    }

    /// The largest step it takes \[DX1-SERVICE\] \[DX5-FORMAT\], 127 for a byte of
    /// the name.
    #[must_use]
    pub fn largest(self) -> u8 {
        match self.field() {
            Field::Side(_, field) => field.largest(),
            Field::KeyAssign => 2,
            Field::VoiceSelect => 1,
            Field::DualDetune => 15,
            Field::SplitPoint => 99,
            Field::Name(_) => 0x7f,
        }
    }

    /// What it names.
    fn field(self) -> Field {
        match self.0 {
            0..=59 => Field::Side(usize::from(self.0 / 30), SideField::at(self.0 % 30)),
            60 => Field::KeyAssign,
            61 => Field::VoiceSelect,
            62 => Field::DualDetune,
            63 => Field::SplitPoint,
            number => Field::Name(usize::from(number - 64)),
        }
    }
}

impl fmt::Display for PerformanceParameter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.field() {
            Field::Side(side, field) => write!(formatter, "voice {} {field}", ["A", "B"][side]),
            field => write!(formatter, "{field}"),
        }
    }
}

/// What a performance parameter's number names.
#[derive(Debug, Clone, Copy)]
enum Field {
    /// A field of the side of this index, 0 for A.
    Side(usize, SideField),
    KeyAssign,
    VoiceSelect,
    DualDetune,
    SplitPoint,
    /// The byte of the name of this index, 0 for the first.
    Name(usize),
}

impl fmt::Display for Field {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Side(_, field) => write!(formatter, "{field}"),
            Self::KeyAssign => formatter.write_str("key assign mode"),
            Self::VoiceSelect => formatter.write_str("voice memory select"),
            Self::DualDetune => formatter.write_str("dual mode detune"),
            Self::SplitPoint => formatter.write_str("split point"),
            Self::Name(i) => write!(formatter, "name byte {}", i + 1),
        }
    }
}

/// A field of a side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SideField {
    Voice,
    SourceSelect,
    Polyphony,
    PitchBendRange,
    PitchBendStep,
    PortamentoTime,
    Glissando,
    PortamentoMode,
    PortamentoPedal,
    /// The sensitivity of the controller of this index, in the order of the
    /// dump: 0 for the modulation wheel, then the foot controller, the
    /// aftertouch and the breath controller.
    Sensitivity(usize),
    /// The assignment of the controller of this index.
    Assign(usize),
    /// The sensitivity of all the operators to the pressure of a single key.
    SingleKeys,
    /// That of the operator of this index, 0 for OP1.
    SingleKeysOperator(usize),
    SingleKeysDecay,
    SingleKeysRelease,
    Attenuation,
    ProgramOutput,
    SustainPedal,
    KeyShift,
}

impl SideField {
    /// The field at an offset of a side's thirty bytes, below 30.
    fn at(offset: u8) -> Self {
        match offset {
            0 => Self::Voice,
            1 => Self::SourceSelect,
            2 => Self::Polyphony,
            3 => Self::PitchBendRange,
            4 => Self::PitchBendStep,
            5 => Self::PortamentoTime,
            6 => Self::Glissando,
            7 => Self::PortamentoMode,
            8 => Self::PortamentoPedal,
            9 | 11 | 13 | 15 => Self::Sensitivity(usize::from((offset - 9) / 2)),
            10 | 12 | 14 | 16 => Self::Assign(usize::from((offset - 10) / 2)),
            17 => Self::SingleKeys,
            18..=23 => Self::SingleKeysOperator(usize::from(offset - 18)),
            24 => Self::SingleKeysDecay,
            25 => Self::SingleKeysRelease,
            26 => Self::Attenuation,
            27 => Self::ProgramOutput,
            28 => Self::SustainPedal,
            _ => Self::KeyShift,
        }
    }

    /// Whether it is a number: the pitch bend's range and step, the
    /// portamento's time, a sensitivity, a rate, the attenuation and the key
    /// shift.
    const fn is_number(self) -> bool {
        !matches!(
            self,
            Self::Voice
                | Self::SourceSelect
                | Self::Polyphony
                | Self::Glissando
                | Self::PortamentoMode
                | Self::PortamentoPedal
                | Self::Assign(_)
                | Self::ProgramOutput
                | Self::SustainPedal
        )
    }

    /// The largest step it takes \[DX1-SERVICE\] \[DX5-FORMAT\].
    const fn largest(self) -> u8 {
        match self {
            Self::Voice => 127,
            Self::SourceSelect => 16,
            Self::Polyphony
            | Self::Glissando
            | Self::PortamentoMode
            | Self::PortamentoPedal
            | Self::ProgramOutput
            | Self::SustainPedal => 1,
            Self::PitchBendRange | Self::PitchBendStep => 12,
            Self::PortamentoTime | Self::SingleKeysDecay | Self::SingleKeysRelease => 99,
            Self::Sensitivity(_) | Self::SingleKeys | Self::SingleKeysOperator(_) => 15,
            Self::Assign(_) | Self::Attenuation => 7,
            Self::KeyShift => 48,
        }
    }
}

impl fmt::Display for SideField {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        const CONTROLLERS: [&str; 4] = ["modulation wheel", "foot controller", "aftertouch", "breath controller"];
        match *self {
            Self::Voice => formatter.write_str("number"),
            Self::SourceSelect => formatter.write_str("source select"),
            Self::Polyphony => formatter.write_str("poly/mono"),
            Self::PitchBendRange => formatter.write_str("pitch bend range"),
            Self::PitchBendStep => formatter.write_str("pitch bend step"),
            Self::PortamentoTime => formatter.write_str("portamento time"),
            Self::Glissando => formatter.write_str("portamento/glissando"),
            Self::PortamentoMode => formatter.write_str("portamento mode"),
            Self::PortamentoPedal => formatter.write_str("portamento pedal and knob assign"),
            Self::Sensitivity(controller) => write!(formatter, "{} sensitivity", CONTROLLERS[controller]),
            Self::Assign(controller) => write!(formatter, "{} assign", CONTROLLERS[controller]),
            Self::SingleKeys => formatter.write_str("single key sensitivity"),
            Self::SingleKeysOperator(operator) => write!(formatter, "OP{} single key sensitivity", operator + 1),
            Self::SingleKeysDecay => formatter.write_str("single key decay rate"),
            Self::SingleKeysRelease => formatter.write_str("single key release rate"),
            Self::Attenuation => formatter.write_str("attenuation"),
            Self::ProgramOutput => formatter.write_str("program output"),
            Self::SustainPedal => formatter.write_str("sustain pedal assign"),
            Self::KeyShift => formatter.write_str("key shift"),
        }
    }
}

/// A parameter of the performance parameter change of the DX1, the DX5 and the
/// TX7, by its number, 1 to 64: 1 to 29 a side's, at the offsets of
/// [`PerformanceParameter`]; 30 to 63 the performance's, the key assign mode, the
/// voice memory select, the dual mode's detune, the split point and the name
/// \[DX1-SERVICE\] \[DX5-FORMAT\]; and 64 the master tuning, 0 to 127 with concert
/// pitch at 64, which is none's \[DX5-FORMAT\] \[TX7-MANUAL\]. The TX7 has those of
/// the function data, the source select, the attenuation and the master tuning
/// alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DxPerformanceParameter(u8);

impl DxPerformanceParameter {
    /// The number of the master tuning.
    const MASTER_TUNING: u8 = 64;

    /// The master tuning.
    pub const MASTER_TUNE: Self = Self(Self::MASTER_TUNING);

    /// The parameter of a number, if the number names one: 1 to 64.
    #[must_use]
    pub fn new(number: u8) -> Option<Self> {
        (1..=Self::MASTER_TUNING).contains(&number).then_some(Self(number))
    }

    /// Its number.
    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }

    /// Every parameter, in the order of their numbers.
    pub fn all() -> impl Iterator<Item = Self> {
        (1..=Self::MASTER_TUNING).map(Self)
    }

    /// Whether it is a side's, 1 to 29.
    #[must_use]
    pub const fn is_of_a_side(self) -> bool {
        self.0 < 30
    }

    /// The parameter of a performance that it sets, of this side where it is a
    /// side's; none for the master tuning, which no performance has.
    #[must_use]
    pub const fn of(self, side: VoiceSelect) -> Option<PerformanceParameter> {
        match self.0 {
            number @ 1..30 => Some(PerformanceParameter(30 * side.step() + number)),
            number @ 30..Self::MASTER_TUNING => Some(PerformanceParameter(30 + number)),
            _ => None,
        }
    }

    /// The largest step it takes: that of the performance's parameter, and 127
    /// for the master tuning.
    #[must_use]
    pub fn largest(self) -> u8 {
        self.of(VoiceSelect::A).map_or(0x7f, PerformanceParameter::largest)
    }

    /// Whether it is a number, as [`PerformanceParameter::is_number`] says and as
    /// the master tuning is, which take any finite value (docs/MATH.md §0.5), and
    /// which a parameter change read under `syx.out_of_range = keep` carries
    /// beyond its scale as it came (docs/DESIGN.md §11.2).
    #[must_use]
    pub fn is_number(self) -> bool {
        self.of(VoiceSelect::A).is_none_or(PerformanceParameter::is_number)
    }
}

impl fmt::Display for DxPerformanceParameter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.of(VoiceSelect::A) {
            Some(parameter) => write!(formatter, "{}", parameter.field()),
            None => formatter.write_str("master tuning"),
        }
    }
}

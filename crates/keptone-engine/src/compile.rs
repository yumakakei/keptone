// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A part's compiled patch (DESIGN §6.1): what its voices play, its patch's
//! voice and its function data as the engine's laws take them, built on the
//! main thread from `keptone-model`'s typed values alone, so that the engine
//! takes no raw bytes or unchecked numbers (DESIGN §5). What depends on the
//! patch alone is resolved here once: the operators' frequency ratios and
//! fixed pitches, the sensitivities, the feedback's κ, the portamento's speed,
//! and the graph's strongly connected components in their order of evaluation
//! (MATH §8.2); what depends on a note, its key and velocity, a voice resolves
//! at its key-on. A supplement and a fractional scaling are held by the patch
//! and not heard until their laws are written (MATH §13.5, DESIGN §16).

use keptone_math::room;
use keptone_model::function::{Controller, Function, Polyphony, PortamentoMode};
use keptone_model::graph::Graph;
use keptone_model::part::{KeyFilter, NoteLimit, Part};
use keptone_model::patch::Patch;
use keptone_model::voice::{Algorithm, Mode, Operator, Voice, Wave};

use crate::configuration::Configuration;
use crate::control::{amplitude_sensitivity, pitch_sensitivity};
use crate::eg::envelope;
use crate::feedback::kappa;
use crate::graph::evaluation::{Plan, Planner};
use crate::level::Side;
use crate::numbers::{operator, voice as own};
use crate::peg;
use crate::pitch::{FixedDetune, fixed_pitch, ratio};
use crate::portamento;

/// An operator as its laws take it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledOperator {
    /// Its envelope's rates, levels and rate scaling (MATH §4).
    pub envelope: envelope::Parameters,
    /// Its output level OL (MATH §3.2).
    pub output_level: f64,
    /// Its keyboard level scaling's break point (MATH §3.2), a position on the
    /// keyboard (§0.7).
    pub break_point: f64,
    /// The scaling's curve and depth below the break point.
    pub left: Side,
    /// The scaling's curve and depth above it.
    pub right: Side,
    /// Its key velocity sensitivity KVS (MATH §3.2).
    pub velocity_sensitivity: f64,
    /// Its amplitude modulation sensitivity AMS.
    pub modulation_sensitivity: f64,
    /// α(AMS), its sensitivity to the amplitude modulation and the EG bias
    /// (MATH §7.2).
    pub amplitude_sensitivity: f64,
    /// Whether its frequency is a ratio to the key's or a frequency of its own.
    pub mode: Mode,
    /// Its COARSE.
    pub coarse: f64,
    /// Its FINE.
    pub fine: f64,
    /// Its frequency ratio in the ratio mode, ρ(COARSE)(1 + FINE/100) (MATH
    /// §2.2).
    pub ratio: f64,
    /// Its pitch in the fixed mode, in octaves, its detune included (MATH §2.3).
    pub fixed_pitch: f64,
    /// Its DETUNE, 0 to 14, 7 none, which the ratio mode takes at the key's
    /// pitch (MATH §2.2).
    pub detune: f64,
    /// Whether it is switched on (MATH §8.5).
    pub on: bool,
}

impl CompiledOperator {
    /// An operator of a voice, in the configuration's fixed detune.
    fn new(operator: &Operator, configuration: &Configuration) -> Self {
        let envelope = envelope::Parameters {
            rates: operator.envelope.rates.map(keptone_model::voice::Value::get),
            levels: operator.envelope.levels.map(keptone_model::voice::Value::get),
            rate_scaling: operator.rate_scaling.get(),
        };
        let (coarse, fine, detune) = (operator.coarse.get(), operator.fine.get(), operator.detune.get());
        let modulation_sensitivity = operator.amplitude_sensitivity.get();
        Self {
            envelope,
            output_level: operator.output_level.get(),
            break_point: operator.break_point.get(),
            left: Side {
                curve: operator.left_curve,
                depth: operator.left_depth.get(),
            },
            right: Side {
                curve: operator.right_curve,
                depth: operator.right_depth.get(),
            },
            velocity_sensitivity: operator.velocity_sensitivity.get(),
            modulation_sensitivity,
            amplitude_sensitivity: amplitude_sensitivity(modulation_sensitivity),
            mode: operator.mode,
            coarse,
            fine,
            ratio: ratio(coarse, fine),
            fixed_pitch: fixed_pitch(coarse, fine, detune, configuration.fixed_detune),
            detune,
            on: operator.on,
        }
    }

    /// Its numbers, by the places of [`crate::numbers::operator`].
    #[must_use]
    pub const fn numbers(&self) -> [f64; operator::COUNT] {
        let envelope::Parameters {
            rates: [r1, r2, r3, r4],
            levels: [l1, l2, l3, l4],
            rate_scaling,
        } = self.envelope;
        [
            r1,
            r2,
            r3,
            r4,
            l1,
            l2,
            l3,
            l4,
            rate_scaling,
            self.output_level,
            self.break_point,
            self.left.depth,
            self.right.depth,
            self.velocity_sensitivity,
            self.modulation_sensitivity,
            self.coarse,
            self.fine,
            self.detune,
        ]
    }

    /// Takes another value of one of its numbers, by its place, and what follows from it.
    pub fn set_number(&mut self, place: usize, value: f64, fixed_detune: FixedDetune) {
        match place {
            operator::RATE_SCALING => self.envelope.rate_scaling = value,
            operator::OUTPUT_LEVEL => self.output_level = value,
            operator::BREAK_POINT => self.break_point = value,
            operator::LEFT_DEPTH => self.left.depth = value,
            operator::RIGHT_DEPTH => self.right.depth = value,
            operator::VELOCITY_SENSITIVITY => self.velocity_sensitivity = value,
            operator::AMPLITUDE_SENSITIVITY => {
                self.modulation_sensitivity = value;
                self.amplitude_sensitivity = amplitude_sensitivity(value);
            }
            operator::COARSE | operator::FINE | operator::DETUNE => {
                let own = match place {
                    operator::COARSE => &mut self.coarse,
                    operator::FINE => &mut self.fine,
                    _ => &mut self.detune,
                };
                *own = value;
                self.ratio = ratio(self.coarse, self.fine);
                self.fixed_pitch = fixed_pitch(self.coarse, self.fine, self.detune, fixed_detune);
            }
            _ if place < operator::LEVELS => self.envelope.rates[place] = value,
            _ => self.envelope.levels[place - operator::LEVELS] = value,
        }
    }
}

/// The LFO's parameters (MATH §6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledLfo {
    /// Its speed.
    pub speed: f64,
    /// Its DELAY.
    pub delay: f64,
    /// Its pitch modulation depth PMD.
    pub pitch_depth: f64,
    /// Its amplitude modulation depth AMD.
    pub amplitude_depth: f64,
    /// Whether a key-on resets its phase: LFO SYNC (MATH §6.5).
    pub sync: bool,
    /// Its wave.
    pub wave: Wave,
}

/// A controller's range and what it is assigned to (MATH §7.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledController {
    /// Its RANGE.
    pub range: f64,
    /// Whether it modulates the pitch.
    pub pitch: bool,
    /// Whether it modulates the amplitude.
    pub amplitude: bool,
    /// Whether it biases the envelopes.
    pub eg_bias: bool,
}

impl CompiledController {
    /// A controller of the function data.
    fn new(controller: &Controller) -> Self {
        Self {
            range: controller.range.get(),
            pitch: controller.assign.pitch,
            amplitude: controller.assign.amplitude,
            eg_bias: controller.assign.eg_bias,
        }
    }
}

/// The function data as the laws take it (MATH §2.4, §7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledFunction {
    /// Whether the part plays one voice at a time (MATH §7.3).
    pub mono: bool,
    /// The pitch bend's RANGE and STEP (MATH §2.4).
    pub bend_range: f64,
    /// The pitch bend's STEP.
    pub bend_step: f64,
    /// Whether the portamento follows: FOLLOW in poly, full time in mono.
    pub follow: bool,
    /// Whether it glides with glissando.
    pub glissando: bool,
    /// The portamento's TIME.
    pub portamento_time: f64,
    /// κ of it, or none at or below 0, where there is no glide (MATH
    /// §7.3).
    pub portamento_speed: Option<f64>,
    /// The modulation wheel, the foot controller, the breath controller and
    /// aftertouch, in that order, the order in which their depths add (MATH
    /// §7.1).
    pub controllers: [CompiledController; 4],
}

impl CompiledFunction {
    /// The function data's.
    fn new(function: &Function) -> Self {
        Self {
            mono: function.polyphony == Polyphony::Mono,
            bend_range: function.pitch_bend_range.get(),
            bend_step: function.pitch_bend_step.get(),
            follow: function.portamento_mode == PortamentoMode::Follow,
            glissando: function.glissando,
            portamento_time: function.portamento_time.get(),
            portamento_speed: portamento::speed(function.portamento_time.get()),
            controllers: [
                CompiledController::new(&function.modulation_wheel),
                CompiledController::new(&function.foot_controller),
                CompiledController::new(&function.breath_controller),
                CompiledController::new(&function.aftertouch),
            ],
        }
    }
}

/// What a voice evaluates of a graph (MATH §8.2), κ aside, for so many operators and in the room of every
/// graph of these. An algorithm's has its feedback edge at every FB, κ being 0 at FB 0 (§8.1, §9.1), so
/// that FB to or from 0 changes no component (§8.3). None where the memory cannot be had.
fn planned(graph: &Graph, planner: &mut Planner, operators: usize) -> Option<Plan> {
    let mut plan = Plan::room(operators)?;
    planner.plan(graph, operators, &mut plan).then_some(plan)
}

/// A part's compiled patch.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledPatch {
    /// The operators, OP1 first, by their indices in the graph: as many as its configuration has
    /// (`graph.operators`, MATH §8.4).
    pub operators: Vec<CompiledOperator>,
    /// What a voice evaluates at each instant (MATH §8.2, §9): the graph that the patch plays,
    /// an algorithm's with its feedback edge at every FB (§8.1).
    pub plan: Plan,
    /// Its FB, whose κ the plan has (MATH §9.1).
    pub feedback: f64,
    /// The factors of its graph's edges (MATH §8.4), of which the plan has those of the edges that
    /// there are: for each ordered pair of its operators, N times the index of the one that the edge
    /// leaves and that of the one that it enters.
    pub factors: Vec<f64>,
    /// The pitch envelope's rates and levels (MATH §5).
    pub pitch_envelope: peg::Parameters,
    /// The LFO's parameters (MATH §6).
    pub lfo: CompiledLfo,
    /// Its pitch modulation sensitivity PMS.
    pub modulation_sensitivity: f64,
    /// σ(PMS), the pitch's sensitivity to the LFO and the controllers, in
    /// octaves (MATH §2.4).
    pub pitch_sensitivity: f64,
    /// Whether a key-on restarts the operators' phases: OSC KEY SYNC (MATH
    /// §2.5).
    pub key_sync: bool,
    /// TRANSPOSE, 0 to 48, 24 none (MATH §2.1).
    pub transpose: f64,
    /// The function data (MATH §7).
    pub function: CompiledFunction,
}

impl CompiledPatch {
    /// A part's patch and function data compiled in a configuration: total, as
    /// every value of `keptone-model` is one that the laws take (MATH §0.5).
    /// The part plays its own function data until the supplement's laws are
    /// written, whatever `part.function_source` says (MATH §13.5).
    #[must_use]
    pub fn new(patch: &Patch, function: &Function, configuration: &Configuration) -> Self {
        let operators = configuration.operators;
        let mut planner = Planner::room(operators);
        let plan = planner
            .as_mut()
            .and_then(|planner| planned(&patch.graph(), planner, operators));
        let plan = plan.unwrap_or_else(Plan::empty);
        Self::compiled(patch, function, configuration, (Vec::new(), Vec::new(), plan))
    }

    /// One of no operators, in the room of some and of their edges' factors, that a voice fills.
    pub(crate) const fn empty(operators: Vec<CompiledOperator>, factors: Vec<f64>) -> Self {
        let none = CompiledController {
            range: 0.0,
            pitch: false,
            amplitude: false,
            eg_bias: false,
        };
        Self {
            operators,
            plan: Plan::empty(),
            feedback: 0.0,
            factors,
            pitch_envelope: peg::Parameters {
                rates: [0.0; 4],
                levels: [0.0; 4],
            },
            lfo: CompiledLfo {
                speed: 0.0,
                delay: 0.0,
                pitch_depth: 0.0,
                amplitude_depth: 0.0,
                sync: false,
                wave: Wave::Triangle,
            },
            modulation_sensitivity: 0.0,
            pitch_sensitivity: 0.0,
            key_sync: false,
            transpose: 0.0,
            function: CompiledFunction {
                mono: false,
                bend_range: 0.0,
                bend_step: 0.0,
                follow: false,
                glissando: false,
                portamento_time: 0.0,
                portamento_speed: None,
                controllers: [none; 4],
            },
        }
    }

    /// A copy with room for every patch of its configuration, or none where the memory
    /// cannot be had.
    pub(crate) fn copied(&self, configuration: &Configuration) -> Option<Self> {
        let mut operators = room::empty(configuration.operators)?;
        operators.extend_from_slice(&self.operators);
        let mut factors = room::empty(configuration.operators.checked_mul(configuration.operators)?)?;
        factors.extend_from_slice(&self.factors);
        let mut plan = Plan::room(configuration.operators)?;
        plan.copy_from(&self.plan).then_some(Self {
            operators,
            plan,
            factors,
            ..*self
        })
    }

    /// Copies another patch into its own room, neither allocating nor freeing memory;
    /// false, and as it was, where that does not hold the other, as the room of every
    /// patch of a configuration holds every other of it.
    pub(crate) fn copy_from(&mut self, other: &Self) -> bool {
        let has_room = self.operators.capacity() >= other.operators.len()
            && self.factors.capacity() >= other.factors.len()
            && self.plan.copy_from(&other.plan);
        if has_room {
            self.copy_but_its_plan(other);
        }
        has_room
    }

    /// Copies another patch but for its plan into its own room, neither allocating nor freeing
    /// memory, as far as that room goes.
    pub(crate) fn copy_but_its_plan(&mut self, other: &Self) {
        let mut operators = core::mem::take(&mut self.operators);
        operators.clear();
        let room = operators.capacity().min(other.operators.len());
        operators.extend_from_slice(&other.operators[..room]);
        let mut factors = core::mem::take(&mut self.factors);
        factors.clear();
        let room = factors.capacity().min(other.factors.len());
        factors.extend_from_slice(&other.factors[..room]);
        let plan = core::mem::replace(&mut self.plan, Plan::empty());
        *self = Self {
            operators,
            plan,
            factors,
            ..*other
        };
    }

    /// A patch and its function data compiled about its graph's plan, in the rooms of
    /// `operators` and of `factors`.
    fn compiled(
        patch: &Patch,
        function: &Function,
        configuration: &Configuration,
        (mut operators, mut factors, mut plan): (Vec<CompiledOperator>, Vec<f64>, Plan),
    ) -> Self {
        let voice: &Voice = &patch.voice;
        operators.clear();
        let own = (0..configuration.operators).map(|k| patch.operator(k));
        operators.extend(own.map(|operator| CompiledOperator::new(operator, configuration)));
        plan.set_kappa(kappa(voice.feedback.get()));
        plan.set_factors(|from, to| patch.factors.get(from, to));
        let count = operators.len();
        factors.clear();
        factors.extend((0..count).flat_map(|from| (0..count).map(move |to| patch.factors.get(from, to))));
        Self {
            operators,
            plan,
            feedback: voice.feedback.get(),
            factors,
            pitch_envelope: peg::Parameters {
                rates: voice.pitch_envelope.rates.map(keptone_model::voice::Value::get),
                levels: voice.pitch_envelope.levels.map(keptone_model::voice::Value::get),
            },
            lfo: CompiledLfo {
                speed: voice.lfo.speed.get(),
                delay: voice.lfo.delay.get(),
                pitch_depth: voice.lfo.pitch_depth.get(),
                amplitude_depth: voice.lfo.amplitude_depth.get(),
                sync: voice.lfo.sync,
                wave: voice.lfo.wave,
            },
            modulation_sensitivity: voice.pitch_sensitivity.get(),
            pitch_sensitivity: pitch_sensitivity(voice.pitch_sensitivity.get()),
            key_sync: voice.oscillator_sync,
            transpose: voice.transpose.get(),
            function: CompiledFunction::new(function),
        }
    }
}

impl CompiledPatch {
    /// The numbers of its voice and its function data that are no operator's, by the places of
    /// [`crate::numbers::voice`], with those that it does not have as they are given: the part's
    /// note shift, the master tune and A4.
    #[must_use]
    pub fn numbers(&self, others: [f64; 3]) -> [f64; own::COUNT] {
        let mut numbers = [0.0; own::COUNT];
        numbers[own::PITCH_RATES..][..4].copy_from_slice(&self.pitch_envelope.rates);
        numbers[own::PITCH_LEVELS..][..4].copy_from_slice(&self.pitch_envelope.levels);
        numbers[own::FEEDBACK] = self.feedback;
        numbers[own::LFO_SPEED] = self.lfo.speed;
        numbers[own::LFO_DELAY] = self.lfo.delay;
        numbers[own::PITCH_DEPTH] = self.lfo.pitch_depth;
        numbers[own::AMPLITUDE_DEPTH] = self.lfo.amplitude_depth;
        numbers[own::PITCH_SENSITIVITY] = self.modulation_sensitivity;
        numbers[own::TRANSPOSE] = self.transpose;
        numbers[own::BEND_RANGE] = self.function.bend_range;
        numbers[own::BEND_STEP] = self.function.bend_step;
        numbers[own::PORTAMENTO_TIME] = self.function.portamento_time;
        for (number, controller) in numbers[own::RANGES..].iter_mut().zip(&self.function.controllers) {
            *number = controller.range;
        }
        [numbers[own::NOTE_SHIFT], numbers[own::MASTER_TUNE], numbers[own::A4]] = others;
        numbers
    }

    /// Takes another value of one of those that it has, by its place, and what follows from it but
    /// for its plan's κ.
    pub fn set_number(&mut self, place: usize, value: f64) {
        match place {
            own::FEEDBACK => self.feedback = value,
            own::LFO_SPEED => self.lfo.speed = value,
            own::LFO_DELAY => self.lfo.delay = value,
            own::PITCH_DEPTH => self.lfo.pitch_depth = value,
            own::AMPLITUDE_DEPTH => self.lfo.amplitude_depth = value,
            own::PITCH_SENSITIVITY => {
                self.modulation_sensitivity = value;
                self.pitch_sensitivity = pitch_sensitivity(value);
            }
            own::TRANSPOSE => self.transpose = value,
            own::BEND_RANGE => self.function.bend_range = value,
            own::BEND_STEP => self.function.bend_step = value,
            own::PORTAMENTO_TIME => {
                self.function.portamento_time = value;
                self.function.portamento_speed = portamento::speed(value);
            }
            _ if place < own::PITCH_LEVELS => self.pitch_envelope.rates[place] = value,
            _ if place < own::FEEDBACK => self.pitch_envelope.levels[place - own::PITCH_LEVELS] = value,
            _ => {
                if let Some(controller) = self.function.controllers.get_mut(place - own::RANGES) {
                    controller.range = value;
                }
            }
        }
    }
}

/// A part as the engine takes it (MATH §13.5): the notes it takes, and the
/// patch it plays with its function data.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledPart {
    /// Whether it takes notes at all.
    pub on: bool,
    /// Whether it receives every channel.
    pub omni: bool,
    /// The channel it receives, numbered across MIDI 2.0's groups: sixteen
    /// for each group before its own, then its channel within its group, 0 to
    /// 255.
    pub channel: u8,
    /// The lowest key it takes.
    pub lowest_key: u8,
    /// The highest key it takes.
    pub highest_key: u8,
    /// Which keys in its range it takes.
    pub key_filter: KeyFilter,
    /// The note shift s in keys (MATH §2.1).
    pub note_shift: f64,
    /// At most how many voices it holds, if it has a limit (MATH §13.5).
    pub note_limit: Option<NoteLimit>,
    /// Its compiled patch, with its function data.
    pub patch: CompiledPatch,
}

impl CompiledPart {
    /// A part compiled in a configuration: total, as every value of
    /// `keptone-model` is one that the engine takes. Until the supplement's
    /// laws are written, the part plays its own function data (MATH §13.5).
    #[must_use]
    pub fn new(part: &Part, configuration: &Configuration) -> Self {
        let patch = CompiledPatch::new(&part.patch, &part.function, configuration);
        Self::about(part, patch)
    }

    /// A part about its compiled patch.
    fn about(part: &Part, patch: CompiledPatch) -> Self {
        Self {
            on: part.on,
            omni: part.omni,
            channel: part.own_channel(),
            lowest_key: part.lowest_key.get(),
            highest_key: part.highest_key.get(),
            key_filter: part.key_filter,
            note_shift: part.note_shift.get(),
            note_limit: part.note_limit,
            patch,
        }
    }

    /// Whether it receives a channel's messages: it is on, and receives that
    /// channel or every channel (MATH §13.5).
    #[must_use]
    pub const fn receives(&self, channel: u8) -> bool {
        self.on && (self.omni || self.channel == channel)
    }

    /// Whether it takes a note of a channel and a key (MATH §13.5): it
    /// receives the channel, the key lies between its lowest key and its
    /// highest, both included, and its key filter lets the key through.
    #[must_use]
    pub const fn takes(&self, channel: u8, key: u8) -> bool {
        let filtered = match self.key_filter {
            KeyFilter::All => true,
            KeyFilter::Odd => !key.is_multiple_of(2),
            KeyFilter::Even => key.is_multiple_of(2),
        };
        self.receives(channel) && self.lowest_key <= key && key <= self.highest_key && filtered
    }
}

/// What compiles a part where a change arrives, on the audio thread (docs/DESIGN.md §5,
/// §6.1): the plans of the 32 algorithms in a configuration, made as the engine is
/// prepared, and room for making that of a graph that a user has drawn, so that compiling
/// a part computes its numbers and copies a plan or makes one, whatever has changed, and
/// neither allocates nor frees.
#[derive(Debug, Clone)]
pub struct Compiler {
    configuration: Configuration,
    /// Each algorithm's plan, by its step.
    plans: Vec<Plan>,
    /// Room for the making of others, none where the memory could not be had.
    planner: Option<Planner>,
}

impl Compiler {
    /// What compiles parts in a configuration.
    #[must_use]
    pub fn new(configuration: &Configuration) -> Self {
        Self {
            configuration: *configuration,
            plans: Self::algorithms(configuration.operators).unwrap_or_default(),
            planner: Planner::room(configuration.operators),
        }
    }

    /// The plans of the algorithms in a configuration of so many operators, none where the memory cannot be had.
    fn algorithms(operators: usize) -> Option<Vec<Plan>> {
        let mut planner = Planner::room(operators)?;
        let every = (0..).map_while(Algorithm::from_step);
        every
            .map(|algorithm| planned(&Graph::of_algorithm(algorithm, true), &mut planner, operators))
            .collect()
    }

    /// A part compiled as [`CompiledPart::new`] compiles it, into the room of one compiled
    /// before in the same configuration; false, and the other as it was, where that has no
    /// room for the part's plan or its operators, as every part that
    /// [`CompiledPart::new`] gave has.
    #[must_use]
    pub fn compile(&mut self, part: &Part, into: &mut CompiledPart) -> bool {
        let (voice, user) = (&part.patch.voice, &part.patch.user_graph);
        let room = &mut into.patch;
        let count = self.configuration.operators;
        if room.operators.capacity() < count || room.factors.capacity() < count * count {
            return false;
        }
        let is_planned = if user.is_played() {
            let planner = self.planner.as_mut();
            planner.is_some_and(|planner| planner.plan(user.graph(), count, &mut room.plan))
        } else {
            let plan = self.plans.get(usize::from(voice.algorithm.step()));
            plan.is_some_and(|plan| room.plan.copy_from(plan))
        };
        if !is_planned {
            return false;
        }
        let rooms = (
            core::mem::take(&mut room.operators),
            core::mem::take(&mut room.factors),
            core::mem::replace(&mut room.plan, Plan::empty()),
        );
        let patch = CompiledPatch::compiled(&part.patch, &part.function, &self.configuration, rooms);
        *into = CompiledPart::about(part, patch);
        true
    }
}

#[cfg(test)]
mod tests {
    use keptone_model::graph::{Edge, Graph, Kind};
    use keptone_model::part::Part;
    use keptone_model::settings::Settings;
    use keptone_model::voice::Algorithm;

    use super::{CompiledPart, CompiledPatch, Compiler};
    use crate::configuration::Configuration;
    use crate::graph::evaluation::Plan;

    /// A part of each algorithm, compiled one after another into the same room, leaves
    /// each of its vectors where it was in memory, with the room that it had, and so does
    /// its patch, copied into the room that a copy of another took.
    #[test]
    fn compiling_a_part_takes_no_memory() {
        let configuration = Configuration::new(&Settings::new(), 48_000.0).expect("a configuration");
        let mut compiler = Compiler::new(&configuration);
        let mut part = Part::initial(true);
        // The algorithm of the fewest modulators.
        part.patch.voice.algorithm = Algorithm::new(32).expect("32");
        assert!(part.patch.factors.set((1, 0), 0.25));
        let mut into = CompiledPart::new(&part, &configuration);
        let places = |patch: &CompiledPatch| {
            let (operators, factors) = (&patch.operators, &patch.factors);
            let of = [operators.as_ptr().addr(), factors.as_ptr().addr()];
            (patch.plan.places(), of, [operators.capacity(), factors.capacity()])
        };
        let mut copy = into.patch.copied(&configuration).expect("memory");
        assert_eq!(copy, into.patch);
        let before = [&into.patch, &copy].map(places);
        for algorithm in (0..).map_while(Algorithm::from_step) {
            part.patch.voice.algorithm = algorithm;
            part.patch.voice.oscillator_sync ^= true;
            assert!(part.patch.factors.set((5, 4), f64::from(algorithm.number()) / 32.0));
            assert!(compiler.compile(&part, &mut into), "{algorithm:?}");
            assert!(copy.copy_from(&into.patch), "{algorithm:?}");
            assert_eq!(copy, into.patch, "{algorithm:?}");
            assert_eq!([&into.patch, &copy].map(places), before, "{algorithm:?}");
        }
        // A graph that a user has drawn, which has as many edges as there can be.
        let pairs = (0..6).flat_map(|from| (0..6).map(move |to| (from, to)));
        let edges = pairs.map(|(from, to)| {
            let kind = if from > to { Kind::Modulation } else { Kind::Feedback };
            Edge { from, to, kind }
        });
        let graph = Graph::new(6, edges, 0..6).expect("a graph");
        assert!(part.patch.user_graph.draw(&graph));
        part.patch.play_user_graph();
        assert!(compiler.compile(&part, &mut into) && copy.copy_from(&into.patch));
        assert_eq!((&into, &copy), (&CompiledPart::new(&part, &configuration), &into.patch));
        assert_eq!(into.patch.plan.edges().count(), 36);
        assert_eq!([&into.patch, &copy].map(places), before);
        // One without room for one of them stays as it was.
        for lacks in 0..3 {
            let room = into.patch.copied(&configuration).expect("memory");
            let mut bare = CompiledPatch {
                operators: if lacks == 0 { Vec::new() } else { room.operators },
                factors: if lacks == 1 { Vec::new() } else { room.factors },
                plan: if lacks == 2 { Plan::empty() } else { room.plan },
                key_sync: !copy.key_sync,
                ..into.patch
            };
            let before = bare.clone();
            assert!(!bare.copy_from(&copy), "{lacks}");
            assert_eq!(bare, before, "{lacks}");
        }
    }
}

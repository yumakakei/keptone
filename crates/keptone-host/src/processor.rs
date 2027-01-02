// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The processor's audio half (docs/DESIGN.md §5): what a host sends in a block, each message at
//! its own sample, and the engine that renders it.
//!
//! [`Processor`] owns what sounds, the engine and the values of its parts, while the plugin is
//! active. It renders from each sample at which messages lie to the next, and makes the engine's
//! events from the messages as the engine asks for them, one after another
//! ([`Player::event`]), so that nothing has to hold them, however many a host sends at one
//! sample. What changes a value changes the typed part; the part is compiled again, once for all
//! the changes that follow one another at a sample, before anything there that sounds by it.
//!
//! Nothing here allocates, frees, locks, waits or calls the system once it is made.

use keptone_engine::compile::{CompiledPart, Compiler};
use keptone_engine::configuration::{Configuration, Refusal};
use keptone_engine::engine::{Controller, Ended, Engine, Event, Kind, Notes, Own, Played, Player, To};
use keptone_engine::time::Instant;
use keptone_engine::tuning::Tuning;
use keptone_model::graph::UserGraph;
use keptone_model::id::{Area, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};

use keptone_math::room::{empty, filled};

use crate::io::{Expressed, Expression, Input, MOVING, Message, Moved, Output, moves};
use crate::living::{Live, Living};
use crate::midi::{Act, Expressions, MOST_ACTS, MOST_EXPRESSIONS, Midi};
use crate::packets::Gather;
use crate::parameters::{Extent, Parameter};
use crate::sysex::{Changed, Rules, Sysex};
use crate::values::{Selected, Values};

/// The processor's audio half.
#[derive(Debug)]
pub struct Processor {
    engine: Engine,
    hands: Hands,
}

impl Processor {
    /// One prepared in settings at a host's rate, with the values that it is to have, as many
    /// parts as `part.count` says, those that are missing as they start; and with a tuning in
    /// the place of 12-TET at `tuning.a4_hz`. All of its memory is taken here.
    ///
    /// # Errors
    ///
    /// The refusal of the configuration or of the engine's preparation, and [`Refusal::Memory`]
    /// where the memory cannot be had.
    pub fn new(settings: &Settings, host_rate: f64, values: Values, tuning: Option<Tuning>) -> Result<Self, Refusal> {
        Self::with_room(settings, host_rate, values, tuning, 0)
    }

    /// The same with the memory for graphs of so many operators, though neither a patch has one nor so many play: a graph that
    /// a message of an editor's brings is whole then.
    pub(crate) fn with_room(
        settings: &Settings,
        host_rate: f64,
        mut values: Values,
        tuning: Option<Tuning>,
        operators: usize,
    ) -> Result<Self, Refusal> {
        let mut configuration = Configuration::new(settings, host_rate)?;
        // The output starts at the values' gain, to which it would move as the engine is told of
        // it before its first sample; what else it is told then it takes at once.
        configuration.output_gain = values.gain;
        values.resize(configuration.part_count);
        let values = values
            .confined(configuration.operators.max(operators))
            .ok_or(Refusal::Memory)?;
        let hands = Hands::new(settings, &configuration, values, tuning).ok_or(Refusal::Memory)?;
        let engine = Engine::prepared(configuration, &hands.values.parts)?;
        Ok(Self { engine, hands })
    }

    /// The engine.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The values that sound.
    #[must_use]
    pub const fn values(&self) -> &Values {
        &self.hands.values
    }

    /// How many times they have changed.
    #[must_use]
    pub const fn changes(&self) -> u64 {
        self.hands.changes
    }

    /// How many times messages have changed what no parameter names, a patch's name or its
    /// fractional scaling or the memory, or a whole patch.
    #[must_use]
    pub const fn renewals(&self) -> u64 {
        self.hands.renewals
    }

    /// The bank from which a channel's program changes select.
    #[must_use]
    pub fn bank(&self, channel: u8) -> usize {
        self.hands.midi.bank(channel)
    }

    /// How many times one has become another ([`Midi::banked`]).
    #[must_use]
    pub const fn banked(&self) -> u64 {
        self.hands.midi.banked()
    }

    /// Exchanges its values for others, of as many parts, and its tuning for another where one
    /// is given, both of which the engine takes at the next sample's start; what a note has of
    /// its own stays, and so do the amounts by which the host modulates the parts. Nothing where
    /// they have another count of parts, and it says whether it did.
    pub fn exchange(&mut self, values: &mut Values, tuning: Option<Tuning>) -> bool {
        if values.parts.len() != self.hands.values.parts.len() {
            return false;
        }
        core::mem::swap(&mut self.hands.values, values);
        self.hands.changed.fill(Some(Due::Patch));
        self.hands.sysex.reset();
        self.hands.going.clear();
        if tuning.is_some() {
            (self.hands.tuning, self.hands.untuned) = (tuning, true);
        }
        self.hands.fresh = true;
        self.hands.changes = self.hands.changes.wrapping_add(1);
        true
    }

    /// Takes everything back to where the preparation left it, but the values and what modulates
    /// them: no note, every message forgotten, and the parts' controllers where the values say
    /// that they stand.
    pub fn reset(&mut self) {
        self.engine.reset();
        self.hands.reset();
    }

    /// Whether its output gives 0 until a message comes, and the engine has been told of all that
    /// came before: where the values stand it is told with the first call.
    #[must_use]
    pub fn quiet(&self) -> bool {
        self.engine.quiet() && !self.hands.fresh && !self.hands.unsettled()
    }

    /// Lets so many samples go by for which a host let it sleep, in which its LFOs, its oscillators
    /// and its silent voices' glides go on ([`Engine::pass`]).
    pub fn pass(&mut self, samples: u64) {
        self.engine.pass(samples);
    }

    /// Renders a block into the output's channels, as long as the shortest of them, each of the
    /// messages that come with it acting at its sample, in their order: one whose sample is not
    /// one of the block's at the block's end, the instant at which the next one begins, as every
    /// message of a block of no samples does; and one that comes after one of a later sample at
    /// that later one.
    pub fn process(&mut self, input: &dyn Input, output: &mut dyn Output, channels: &mut [&mut [f64]]) {
        let length = channels.iter().map(|channel| channel.len()).min().unwrap_or(0);
        let count = input.count();
        let (mut from, mut next) = (0, 0);
        loop {
            // The messages of this sample, or of the block's end, and the sample of the first
            // after them.
            let (mut end, mut until) = (next, length);
            while end < count {
                let at = usize::try_from(input.message(end).0).unwrap_or(length).min(length);
                if at > from {
                    until = at;
                    break;
                }
                end += 1;
            }
            let mut playing = Playing {
                hands: &mut self.hands,
                input,
                output,
                next,
                ahead: 0,
                end,
                from: u32::try_from(from).unwrap_or(u32::MAX),
            };
            match channels {
                [left, right, ..] => {
                    let halves = &mut [&mut left[from..until], &mut right[from..until]];
                    self.engine.render_notes(&[], &mut [], halves, &mut playing);
                }
                [one] => {
                    let one = &mut [&mut one[from..until]];
                    self.engine.render_notes(&[], &mut [], one, &mut playing);
                }
                [] => self.engine.render_notes(&[], &mut [], &mut [], &mut playing),
            }
            (from, next) = (until, end);
            self.hands.reach(from, output);
            if from == length && next == count {
                self.hands.leave(length);
                return;
            }
        }
    }
}

/// What the engine is to take of a part that has changed (MATH §0.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    /// New values of some of its parameters, whose numbers go to them in lines.
    Values,
    /// Another patch, which it plays at once, with whatever else changes at the same instant.
    Patch,
}

/// What makes the engine's events: the values, what modulates them, and what the messages before
/// have left.
#[derive(Debug)]
struct Hands {
    values: Values,
    compiler: Compiler,
    /// The compiled part that each part is given next, none while the engine takes it.
    spares: Vec<Option<CompiledPart>>,
    /// What of each part has changed since the engine was given it, if anything, and over how many
    /// samples it all goes to its new values where the host says it.
    changed: Vec<Option<Due>>,
    due: Option<f64>,
    /// The amounts by which the parameters that belong to no part are modulated, `output.gain`,
    /// `tuning.a4_hz` and the master tune.
    amounts: [f64; 3],
    /// Those of the parts' parameters, one part's after another's, and which parameters those are.
    part_amounts: Vec<f64>,
    extent: Extent,
    /// A part as its modulation has it, and the patch that a note plays of its own.
    scratch: Part,
    patch: CompiledPart,
    midi: Midi,
    gather: Gather,
    sysex: Sysex,
    living: Living,
    /// The pitch in the place of its key's of the note that starts next, where its message gives
    /// one, and by how many keys it lies apart from that or its key.
    starts: Option<f64>,
    apart: f64,
    /// The controller that each expression moves, in the order of [`MOVING`], where it moves one.
    movers: [Option<Controller>; MOVING.len()],
    /// What a message of MIDI's does, what a system-exclusive one changes, and the events that
    /// one message of the host's makes, of which the engine has taken so many, with the samples
    /// over which that message has its numbers go to their new values.
    acts: Vec<Act>,
    changed_by: Vec<Changed>,
    queue: Vec<Kind>,
    taken: usize,
    over: Option<f64>,
    /// The parameters that messages move along lines of the host's, which is told of each where its
    /// value is reached: how many samples after the block's start that is, and the value there.
    going: Vec<(u64, Parameter, f64)>,
    /// How many notes the engine has been given since its first sample, by which it counts them.
    given: u64,
    /// Whether the engine has yet to be told where the controllers stand.
    fresh: bool,
    /// The tuning that it is given, or that it gave back for it, and whether it has yet to be
    /// given it.
    tuning: Option<Tuning>,
    untuned: bool,
    /// How many times the values have changed, and how many of these changed what no parameter
    /// names or a whole patch.
    changes: u64,
    renewals: u64,
}

impl Hands {
    /// Those of a configuration, none where the memory cannot be had.
    fn new(settings: &Settings, configuration: &Configuration, values: Values, tuning: Option<Tuning>) -> Option<Self> {
        let count = |name: &str| match settings::number_of(name).and_then(|number| settings.get(number)) {
            Some(Value::Integer(count)) => count,
            _ => 0,
        };
        let choice = |name: &str| match settings::number_of(name).and_then(|number| settings.get(number)) {
            Some(Value::Choice(choice)) => choice,
            _ => 0,
        };
        // `none`, and then the four in the function data's order (MATH §17).
        let mover = |name: &str| match choice(name) {
            1 => Some(Controller::Wheel),
            2 => Some(Controller::Foot),
            3 => Some(Controller::Breath),
            4 => Some(Controller::Aftertouch),
            _ => None,
        };
        let [pressure, brightness, vibrato, expression] =
            ["pressure", "brightness", "vibrato", "expression"].map(|name| mover(&format!("expression.{name}")));
        let movers = [
            pressure,
            brightness,
            vibrato,
            expression,
            Some(Controller::Wheel),
            Some(Controller::Breath),
        ];
        let parts = values.parts.len();
        let extent = Extent::new(parts, configuration.operators);
        let notes = usize::try_from(count("expression.notes")).ok()?;
        let compile = |part: &Part| CompiledPart::new(part, configuration);
        // A part as the engine hears it, by the operators that it plays.
        let mut scratch = Part::initial(true);
        scratch.patch = scratch.patch.confine(configuration.operators)?;
        // A message makes an event for each of its acts and each part, and one for each living
        // note and each of its expressions; and as many as there are controllers tell the engine
        // where they stand.
        let expressions = notes.checked_mul(MOST_EXPRESSIONS)?;
        let most = parts.checked_mul(MOST_ACTS)?.checked_add(expressions)?.max(1);
        Some(Self {
            compiler: Compiler::new(configuration),
            spares: values.parts.iter().map(|part| Some(compile(part))).collect(),
            changed: filled(parts, None)?,
            due: None,
            amounts: [0.0; 3],
            part_amounts: filled(parts.checked_mul(extent.of_a_part())?, 0.0)?,
            extent,
            patch: compile(&scratch),
            scratch,
            midi: Midi::new(
                Expressions { pressure, brightness },
                [count("midi.mpe_lower"), count("midi.mpe_upper")],
            )?,
            gather: Gather::new(usize::try_from(count("syx.report_bytes")).ok()?)?,
            sysex: Sysex::new(parts, Rules::of(settings)),
            living: Living::new(notes, parts, extent)?,
            starts: None,
            apart: 0.0,
            movers,
            acts: empty(MOST_ACTS)?,
            // As many as a change of a performance's makes of the parts' own and of their function
            // data, or as an instrument's message moves of a part.
            changed_by: empty(parts.checked_mul(PartParameter::OF_SIX)?.checked_add(2)?)?,
            queue: empty(most)?,
            taken: 0,
            over: None,
            going: empty(parts.checked_mul(PartParameter::OF_SIX)?)?,
            given: 0,
            fresh: true,
            untuned: tuning.is_some(),
            tuning,
            changes: 0,
            renewals: 0,
            values,
        })
    }

    /// Forgets the notes and the messages before.
    fn reset(&mut self) {
        self.midi.reset();
        self.gather.reset();
        self.sysex.reset();
        self.living.clear();
        (self.starts, self.apart) = (None, 0.0);
        self.queue.clear();
        self.taken = 0;
        self.given = 0;
        self.fresh = true;
    }

    /// Puts an event into the queue, which has room for all that one message makes.
    fn push(&mut self, kind: Kind) {
        debug_assert!(self.queue.len() < self.queue.capacity(), "{kind:?}");
        if self.queue.len() < self.queue.capacity() {
            self.queue.push(kind);
        }
    }

    /// The next event of the queue.
    fn pop(&mut self) -> Option<Kind> {
        let kind = self.queue.get(self.taken).copied();
        if kind.is_some() {
            self.taken += 1;
        } else {
            self.queue.clear();
            self.taken = 0;
        }
        kind
    }

    /// Has a message change a parameter's value, and the engine take it where it does.
    fn set(&mut self, parameter: Parameter, message: &Message<'_>) {
        if self.values.take(message) {
            self.changes = self.changes.wrapping_add(1);
            self.moved(parameter);
        }
    }

    /// Has a part's patch have a graph that a user has drawn, and the engine take it with the part: as it takes another
    /// algorithm, where the patch plays it.
    fn draw(&mut self, part: usize, graph: &UserGraph) {
        if self.values.draw(part, graph)
            && let Some(changed) = self.changed.get_mut(part)
        {
            self.changes = self.changes.wrapping_add(1);
            changed.get_or_insert(Due::Values);
            self.due = self.over;
        }
    }

    /// The amount by which the host modulates a parameter as a whole.
    fn modulate(&mut self, parameter: Parameter, amount: f64) {
        if !amount.is_finite() || !parameter.is_number() {
            return;
        }
        let held = match parameter {
            Parameter::Gain => Some(&mut self.amounts[0]),
            Parameter::A4 => Some(&mut self.amounts[1]),
            Parameter::MasterTune => Some(&mut self.amounts[2]),
            Parameter::Part(part, of) => {
                let index = of.index(self.extent.operators());
                let place = index.map(|index| usize::from(part) * self.extent.of_a_part() + index);
                place.and_then(|place| self.part_amounts.get_mut(place))
            }
        };
        if let Some(held) = held.filter(|held| held.to_bits() != amount.to_bits()) {
            *held = amount;
            self.moved(parameter);
        }
    }

    /// The amounts of a part's parameters.
    fn amounts_of(&self, part: usize) -> &[f64] {
        let count = self.extent.of_a_part();
        &self.part_amounts[part * count..][..count]
    }

    /// Has the engine take a parameter whose value or modulation has changed: by an event, or
    /// with its part.
    fn moved(&mut self, parameter: Parameter) {
        let [gain, a4, tune] = self.amounts;
        let kind = match parameter {
            Parameter::Gain => Kind::Gain {
                gain: self.values.gain + gain,
            },
            Parameter::A4 => Kind::A4 {
                hz: self.values.a4_hz + a4,
            },
            Parameter::MasterTune => Kind::MasterTune {
                cents: self.values.system.master_tune.cents() + tune,
            },
            Parameter::Part(part, of) => {
                let part = usize::from(part);
                if let Some(kind) = self.stands(part, of) {
                    kind
                } else {
                    if let Some(changed) = self.changed.get_mut(part) {
                        changed.get_or_insert(Due::Values);
                        self.due = self.over;
                    }
                    return;
                }
            }
        };
        self.push(kind);
    }

    /// The event that tells the engine where a controller of a part's stands, its modulation
    /// with it; none for a parameter that is no controller's.
    fn stands(&self, part: usize, parameter: PartParameter) -> Option<Kind> {
        if parameter.area() != Area::Controller {
            return None;
        }
        let index = parameter.index(self.extent.operators())?;
        let position = self.values.parts.get(part)?.value(parameter)? + self.amounts_of(part)[index];
        let to = To::Part(part);
        let controller = |controller| Kind::Controller {
            to,
            controller,
            position,
        };
        Some(match parameter {
            PartParameter::MODULATION_WHEEL => controller(Controller::Wheel),
            PartParameter::FOOT_CONTROLLER => controller(Controller::Foot),
            PartParameter::BREATH_CONTROLLER => controller(Controller::Breath),
            PartParameter::AFTERTOUCH => controller(Controller::Aftertouch),
            PartParameter::BEND => Kind::Bend { to, position },
            PartParameter::SUSTAIN => Kind::Sustain { to, on: position > 0.5 },
            PartParameter::PORTAMENTO => Kind::Portamento { to, on: position > 0.5 },
            PartParameter::VOLUME => Kind::PartVolume { to, position },
            _ => Kind::Expression { to, position },
        })
    }

    /// What the engine is told before its first sample, and after a reset: where every part's
    /// controllers stand, and the three that belong to no part.
    fn tell(&mut self) {
        (self.fresh, self.over) = (false, None);
        for part in 0..self.values.parts.len() {
            for parameter in PartParameter::all(6).filter(|parameter| parameter.area() == Area::Controller) {
                if let Some(kind) = self.stands(part, parameter) {
                    self.push(kind);
                }
            }
        }
        // A4 after the tuning that goes by it.
        if core::mem::take(&mut self.untuned) {
            self.push(Kind::Tuning);
        }
        for parameter in [Parameter::Gain, Parameter::A4, Parameter::MasterTune] {
            self.moved(parameter);
        }
    }

    /// Tells the host of the values that have been reached by a sample of the block, in their order.
    fn reach(&mut self, sample: usize, output: &mut dyn Output) {
        let by = u64::try_from(sample).unwrap_or(u64::MAX);
        loop {
            let first = self.going.iter().enumerate().min_by_key(|(_, going)| going.0);
            let Some((place, &(at, parameter, value))) = first.filter(|(_, going)| going.0 <= by) else {
                return;
            };
            self.going.remove(place);
            output.set(u32::try_from(at).unwrap_or(u32::MAX), parameter, value);
        }
    }

    /// Ends a block of so many samples.
    fn leave(&mut self, samples: usize) {
        for (at, ..) in &mut self.going {
            *at -= u64::try_from(samples).unwrap_or(u64::MAX);
        }
    }

    /// The next part that has changed, or the next note whose modulation has, for the engine to
    /// take.
    fn settle(&mut self) -> Option<Event> {
        for (part, changed) in self.changed.iter_mut().enumerate() {
            let index = part;
            let (kind, over) = match changed.take() {
                Some(Due::Values) => (Kind::Values { part, index }, self.due),
                Some(Due::Patch) => (Kind::Patch { part, index }, None),
                None => continue,
            };
            return Some(Event {
                over,
                ..Event::at(0, kind)
            });
        }
        let (part, note) = self.living.changed()?;
        let notes = alone(&note);
        Some(Event::at(0, Kind::Modulation { part, notes }))
    }

    /// Whether there is one.
    fn unsettled(&self) -> bool {
        self.changed.iter().any(Option::is_some) || self.living.has_changed()
    }

    /// An expression of notes, which each of them takes for itself, beside what else it has.
    fn express(&mut self, notes: Notes, expression: Expression, value: f64) {
        if value.is_finite() {
            self.move_notes(notes, |live| {
                live.own.express(expression, value);
                Some(expression)
            });
        }
    }

    /// Has each of the notes that an event names take what `moved` gives it, and the engine what
    /// then moves by the expression that it names, where it names one.
    fn move_notes(&mut self, notes: Notes, moved: impl Fn(&mut Live) -> Option<Expression>) {
        for place in 0..self.living.places() {
            let Some(live) = self.living.at_mut(place).filter(|live| live.note.named(&notes)) else {
                continue;
            };
            let Some(expression) = moved(live) else {
                continue;
            };
            let (notes, own, keys) = (alone(&live.note), live.own, live.keys());
            let kind = match (expression, moves(expression), own.pitch) {
                (Expression::Volume, ..) => Kind::Volume {
                    notes,
                    volume: own.volume,
                },
                (_, None, Some(pitch)) => Kind::Pitch { notes, pitch, keys },
                (_, None, None) => Kind::PerNote { notes, keys },
                (_, Some(place), _) => {
                    let Some(controller) = self.movers[place] else {
                        continue;
                    };
                    Kind::NoteController {
                        notes,
                        controller,
                        position: positions(self.movers, own.moving)[controller.index()],
                    }
                }
            };
            self.push(kind);
        }
    }

    /// The amount by which the host modulates a parameter for notes alone.
    fn modulate_notes(&mut self, parameter: Parameter, notes: Notes, amount: f64) {
        let Parameter::Part(part, of) = parameter else {
            return;
        };
        if !amount.is_finite() || !parameter.is_modulated_by_notes(true) {
            return;
        }
        let Some(index) = of.index(self.extent.operators()) else {
            return;
        };
        for place in 0..self.living.places() {
            if self.living.at(place).is_some_and(|live| live.note.named(&notes)) {
                self.living.modulate(place, usize::from(part), index, amount);
            }
        }
    }

    /// A part as its modulation has it, with a note's own amounts in the place of the part's
    /// where one is given, into the scratch one.
    fn modulated(&mut self, part: usize, note: Option<usize>) {
        let Some(values) = self.values.parts.get(part) else {
            return;
        };
        self.scratch.set_from(values);
        let own = note.and_then(|place| self.living.amounts(place, part));
        let count = self.extent.of_a_part();
        let whole = self.part_amounts.iter().skip(part * count).take(count);
        for (index, (parameter, &whole)) in PartParameter::all(self.extent.operators()).zip(whole).enumerate() {
            let own = own.and_then(|own| own.get(index)).copied().filter(|own| !own.is_nan());
            let amount = own.unwrap_or(whole);
            if amount != 0.0
                && let Some(value) = values.value(parameter)
            {
                self.scratch.set_value(parameter, value + amount);
            }
        }
    }
}

/// The messages of one sample, on their way to the engine.
struct Playing<'a> {
    hands: &'a mut Hands,
    input: &'a dyn Input,
    output: &'a mut dyn Output,
    /// The places of the next message in their order, of the first whose value has not been taken
    /// before its turn ([`Playing::upcoming`]), and of the first of a later sample.
    next: usize,
    ahead: usize,
    end: usize,
    /// The sample.
    from: u32,
}

impl Playing<'_> {
    /// The message at a place, where the sample has it.
    fn message(&self, place: usize) -> Option<Message<'_>> {
        self.input.message(place).1
    }

    /// The place of the message that is taken next: the next in their order, but before a note,
    /// which has from its start what the host sets at its sample (MATH §0.3), the values that
    /// the messages after it set and the amounts by which they modulate them, up to one that may
    /// change values itself.
    fn upcoming(&mut self) -> Option<usize> {
        // Those that were taken before their turn.
        while self.next < self.ahead.min(self.end) && self.message(self.next).is_some_and(|message| is_value(&message))
        {
            self.next += 1;
        }
        if self.next >= self.end {
            return None;
        }
        if self
            .message(self.next)
            .is_none_or(|message| changes_values_alone(&message))
        {
            return Some(self.next);
        }
        self.ahead = self.ahead.max(self.next + 1);
        while self.ahead < self.end {
            match self.message(self.ahead) {
                Some(message) if is_value(&message) => return Some(self.ahead),
                Some(message) if says_itself(&message) && changes_values_alone(&message) => break,
                _ => self.ahead += 1,
            }
        }
        Some(self.next)
    }

    /// Takes a message.
    fn take(&mut self, place: usize) {
        let input = self.input;
        let Some(message) = input.message(place).1 else {
            return;
        };
        self.hands.over = message.over();
        match message {
            Message::NoteOn {
                channel,
                key,
                velocity,
                id,
                tuning,
            } => {
                self.hands.apart = if tuning.is_finite() { tuning } else { 0.0 };
                self.hands.push(Kind::NoteOn {
                    channel,
                    key,
                    velocity,
                    id: id.map(u64::from),
                });
            }
            Message::NoteOff(notes) => self.hands.push(Kind::NoteOff { notes }),
            Message::Choke(notes) => self.hands.push(Kind::Choke { notes }),
            Message::Expression {
                notes,
                expression,
                value,
            } => self.hands.express(notes, expression, value),
            Message::Set { parameter, .. }
            | Message::Edited { parameter, .. }
            | Message::Normalized { parameter, .. }
            | Message::Narrowed { parameter, .. } => self.hands.set(parameter, &message),
            // Whoever looks at the values has it already.
            Message::Named { part, name } => self.hands.values.call(part, name),
            Message::Drawn { part, graph } => self.hands.draw(part, graph),
            Message::Moved {
                channel,
                moved,
                position,
                ..
            } => self.take_midi(|midi, act| midi.take_position(channel, moved, position, act)),
            Message::Program { channel, program } => {
                self.take_midi(|midi, act| midi.take_program(channel, program, act));
            }
            Message::Modulate {
                parameter,
                notes,
                amount,
            } => match notes {
                Some(notes) => self.hands.modulate_notes(parameter, notes, amount),
                None => self.hands.modulate(parameter, amount),
            },
            Message::Midi { group, bytes } => self.take_midi(|midi, act| midi.take(group, bytes, act)),
            Message::Packet(packet) => self.take_packet(packet),
            Message::Sysex { group, bytes } => {
                // It is put back as it was, whose memory it holds.
                let mut gather = core::mem::take(&mut self.hands.gather);
                if let Some(bytes) = gather.whole(group, bytes) {
                    self.take_sysex(group, bytes);
                }
                self.hands.gather = gather;
            }
        }
    }

    /// Takes a packet of MIDI 2.0's: a message of either protocol's channels, or a part of a
    /// system-exclusive one, of which the last has the whole of it taken.
    fn take_packet(&mut self, packet: [u32; 4]) {
        // It is put back as it was, whose memory it holds.
        let mut gather = core::mem::take(&mut self.hands.gather);
        if let Some((group, bytes)) = gather.take(packet) {
            self.take_sysex(group, bytes);
        }
        self.hands.gather = gather;
        let [head, data, ..] = packet;
        let [first, bytes @ ..] = head.to_be_bytes();
        match first >> 4 {
            0x2 => self.take_midi(|midi, act| midi.take(first & 15, bytes, act)),
            0x4 => self.take_midi(|midi, act| midi.take_wide([head, data], act)),
            _ => {}
        }
    }

    /// Takes a message of a channel's, which `take` has the decoder read.
    fn take_midi(&mut self, take: impl FnOnce(&mut Midi, &mut dyn FnMut(Act))) {
        let Hands { midi, acts, .. } = &mut *self.hands;
        acts.clear();
        take(midi, &mut |act| {
            debug_assert!(acts.len() < acts.capacity(), "{act:?}");
            if acts.len() < acts.capacity() {
                acts.push(act);
            }
        });
        for index in 0..self.hands.acts.len() {
            match self.hands.acts[index] {
                Act::Event(kind) => self.hands.push(kind),
                Act::Starts { pitch } => self.hands.starts = Some(pitch),
                Act::Express {
                    notes,
                    expression,
                    value,
                } => self.hands.move_notes(notes, |live| {
                    if live.detached {
                        return None;
                    }
                    live.own.express(expression, value);
                    Some(expression)
                }),
                Act::Pitch { notes, pitch } => self.hands.move_notes(notes, |live| {
                    if live.detached {
                        return None;
                    }
                    live.own.pitch = Some(pitch);
                    Some(Expression::Tuning)
                }),
                Act::Detach { notes } => self.hands.move_notes(notes, |live| {
                    live.detached = true;
                    None
                }),
                Act::Set {
                    channel,
                    own,
                    parameter,
                    value,
                } => {
                    for part in 0..self.hands.values.parts.len() {
                        let taken = &mut self.hands.values.parts[part];
                        let reached = if own {
                            taken.on && taken.own_channel() == channel
                        } else {
                            taken.receives(channel)
                        };
                        let before = taken.value(parameter);
                        if reached && taken.set_value(parameter, value) && taken.value(parameter) != before {
                            self.hands.changes = self.hands.changes.wrapping_add(1);
                            self.tell(part, parameter, value);
                        }
                    }
                }
                Act::Program { channel, place } => {
                    let Some(selected) = self.hands.values.program(channel, place) else {
                        continue;
                    };
                    self.hands.changes = self.hands.changes.wrapping_add(1);
                    match selected {
                        Selected::Voice(part) => self.renew(part),
                        Selected::Performance => self.renew_all(),
                    }
                }
            }
        }
    }

    /// Takes a system-exclusive message.
    fn take_sysex(&mut self, group: u8, bytes: &[u8]) {
        let Hands {
            sysex,
            values,
            changed_by,
            ..
        } = &mut *self.hands;
        changed_by.clear();
        sysex.take(group, bytes, values, &mut |changed| {
            if changed_by.len() < changed_by.capacity() {
                changed_by.push(changed);
            }
        });
        for index in 0..self.hands.changed_by.len() {
            self.hands.changes = self.hands.changes.wrapping_add(1);
            match self.hands.changed_by[index] {
                Changed::Value { part, parameter, value } => self.tell(part, parameter, value),
                Changed::Patch { part } => self.renew(part),
                Changed::Parts => self.renew_all(),
                Changed::Name | Changed::Memory | Changed::Kept => {
                    self.hands.renewals = self.hands.renewals.wrapping_add(1);
                }
                Changed::MasterTune => {
                    let cents = self.hands.values.system.master_tune.cents();
                    self.output.set(self.from, Parameter::MasterTune, cents);
                    self.hands.moved(Parameter::MasterTune);
                }
            }
        }
    }

    /// A value of a part's that a message has changed, for the engine and the host, which is told of
    /// it where it is reached: along a line of the host's at the line's end.
    fn tell(&mut self, part: usize, parameter: PartParameter, value: f64) {
        let Ok(part) = u16::try_from(part) else {
            return;
        };
        let parameter = Parameter::Part(part, parameter);
        let end = Instant::at(u64::from(self.from)).after(self.hands.over.unwrap_or(0.0));
        let end = end.map_or(u64::MAX, Instant::sample);
        let going = &mut self.hands.going;
        // Where it was on its way to it never comes.
        going.retain(|&(_, of, _)| of != parameter);
        if end > u64::from(self.from) && going.len() < going.capacity() {
            going.push((end, parameter, value));
        } else {
            self.output.set(self.from, parameter, value);
        }
        self.hands.moved(parameter);
    }

    /// Another patch of a part's, for the engine and the host.
    fn renew(&mut self, part: usize) {
        self.hands.renewals = self.hands.renewals.wrapping_add(1);
        self.hands.values.renew(part);
        (self.hands.changed[part], self.hands.due) = (Some(Due::Patch), None);
        self.output.renewed(self.from, part);
    }

    /// Every part as another, as a performance gives them.
    fn renew_all(&mut self) {
        for part in 0..self.hands.values.parts.len() {
            self.renew(part);
        }
    }

    /// A note that starts, with what the rest of the sample's messages give it, which belongs to
    /// its start (MATH §0.3).
    fn start(&mut self, note: Played) {
        self.hands.given = self.hands.given.saturating_add(1);
        let mut own = self.hands.midi.held(&note);
        own.pitch = self.hands.starts.take().or(own.pitch);
        let tuning = core::mem::take(&mut self.hands.apart);
        let Some(place) = self.hands.living.begin(note, own, tuning) else {
            return;
        };
        for message in self.next..self.end {
            match self.input.message(message).1 {
                Some(Message::Expression {
                    notes,
                    expression,
                    value,
                }) if value.is_finite() && note.named(&notes) => {
                    if let Some(live) = self.hands.living.at_mut(place) {
                        live.own.express(expression, value);
                    }
                }
                Some(Message::Modulate {
                    parameter: parameter @ Parameter::Part(part, of),
                    notes: Some(notes),
                    amount,
                }) if amount.is_finite() && parameter.is_modulated_by_notes(true) && note.named(&notes) => {
                    if let Some(index) = of.index(self.hands.extent.operators()) {
                        self.hands.living.modulate(place, usize::from(part), index, amount);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Player for Playing<'_> {
    fn event(&mut self) -> Option<Event> {
        loop {
            if let Some(kind) = self.hands.pop() {
                if let Kind::NoteOn { channel, key, id, .. } = kind {
                    self.start(Played {
                        channel,
                        key,
                        id,
                        place: self.hands.given,
                    });
                }
                return Some(Event {
                    over: self.hands.over,
                    ..Event::at(0, kind)
                });
            }
            if self.hands.fresh {
                self.hands.tell();
                continue;
            }
            let place = self.upcoming();
            // What has changed goes to the engine before anything but more of the same: values that
            // go to their new ones over as many samples.
            let more = place.is_some_and(|place| {
                self.message(place)
                    .is_none_or(|message| changes_values_alone(&message) && message.over() == self.hands.due)
            });
            if !more && let Some(event) = self.hands.settle() {
                return Some(event);
            }
            let place = place?;
            if place == self.next {
                self.next += 1;
            } else {
                self.ahead += 1;
            }
            self.take(place);
        }
    }

    fn compiled(&mut self, index: usize) -> Option<CompiledPart> {
        let hands = &mut *self.hands;
        let mut spare = hands.spares.get_mut(index)?.take()?;
        let part = if hands.amounts_of(index).iter().any(|amount| *amount != 0.0) {
            hands.modulated(index, None);
            &hands.scratch
        } else {
            &hands.values.parts[index]
        };
        let compiled = hands.compiler.compile(part, &mut spare);
        debug_assert!(compiled, "a part of the configuration has room for each other");
        Some(spare)
    }

    fn replaced(&mut self, index: usize, old: CompiledPart) {
        if let Some(spare) = self.hands.spares.get_mut(index) {
            *spare = Some(old);
        }
    }

    fn own(&mut self, part: usize, note: &Played) -> Own<'_> {
        let hands = &mut *self.hands;
        let place = hands.living.place(note);
        let live = place.and_then(|place| hands.living.at(place));
        let Expressed { moving, volume, .. } = live.map_or(Expressed::REST, |live| live.own);
        let mut keys = live.map_or(0.0, Live::keys);
        let mut positions = positions(hands.movers, moving);
        if let Some(touch) = hands.midi.touch(note.id) {
            keys += touch.keys;
            for (position, touched) in positions.iter_mut().zip(touch.positions) {
                *position += touched;
            }
        }
        let own = place.filter(|&place| hands.living.amounts(place, part).is_some());
        let patch = own.map(|place| {
            hands.modulated(part, Some(place));
            let compiled = hands.compiler.compile(&hands.scratch, &mut hands.patch);
            debug_assert!(compiled, "a part of the configuration has room for each other");
            &hands.patch.patch
        });
        Own {
            keys,
            positions,
            volume,
            patch,
        }
    }

    fn pitch(&mut self, note: &Played) -> Option<f64> {
        let living = &self.hands.living;
        living.at(living.place(note)?)?.own.pitch
    }

    fn ended(&mut self, ended: Ended) {
        self.hands.living.end(&ended.note);
        self.output.ended(self.from.saturating_add(ended.offset), &ended.note);
    }

    fn tuning(&mut self) -> Option<&mut Tuning> {
        self.hands.tuning.as_mut()
    }
}

/// Whether a message is the host's word on a value or on its modulation, which a note at its
/// sample has from its start: not one on where a controller stands, as a pedal, which acts on
/// the notes around it in their order.
fn is_value(message: &Message<'_>) -> bool {
    match message {
        Message::Set { parameter, .. }
        | Message::Edited { parameter, .. }
        | Message::Normalized { parameter, .. }
        | Message::Narrowed { parameter, .. }
        | Message::Modulate { parameter, .. } => {
            !matches!(parameter, Parameter::Part(_, of) if of.area() == Area::Controller)
        }
        _ => false,
    }
}

/// Whether a message is one of MIDI's or a system-exclusive one, which says itself what it does.
const fn says_itself(message: &Message<'_>) -> bool {
    matches!(
        message,
        Message::Moved { .. }
            | Message::Program { .. }
            | Message::Midi { .. }
            | Message::Packet(_)
            | Message::Sysex { .. }
    )
}

/// Whether a message changes values alone, after which others may come before the engine has to
/// have what changed: not one that starts, releases or chokes a note.
fn changes_values_alone(message: &Message<'_>) -> bool {
    // Notes' starts and releases, and the modes, of either protocol's.
    let alone = |status: u8, number: u8| match status >> 4 {
        0x8 | 0x9 => false,
        0xb => number < 120,
        _ => true,
    };
    match message {
        Message::NoteOn { .. } | Message::NoteOff(_) | Message::Choke(_) => false,
        Message::Midi {
            bytes: [status, number, _],
            ..
        } => alone(*status, *number),
        Message::Packet([head, ..]) => {
            let [first, status, number, _] = head.to_be_bytes();
            !matches!(first >> 4, 0x2 | 0x4) || alone(status, number)
        }
        Message::Moved {
            moved: Moved::Controller(number),
            ..
        } => alone(0xb0, *number),
        Message::Expression { .. }
        | Message::Set { .. }
        | Message::Edited { .. }
        | Message::Named { .. }
        | Message::Drawn { .. }
        | Message::Normalized { .. }
        | Message::Narrowed { .. }
        | Message::Modulate { .. }
        | Message::Moved { .. }
        | Message::Program { .. }
        | Message::Sysex { .. } => true,
    }
}

/// The positions of the four controllers that a note's expressions give, those that move one
/// controller added.
fn positions(movers: [Option<Controller>; MOVING.len()], moving: [f64; MOVING.len()]) -> [f64; 4] {
    let mut positions = [0.0; 4];
    for (mover, position) in movers.into_iter().zip(moving) {
        if let Some(controller) = mover {
            positions[controller.index()] += position;
        }
    }
    positions
}

/// What names a note, and no other.
const fn alone(note: &Played) -> Notes {
    Notes {
        place: Some(note.place),
        ..Notes::ALL
    }
}

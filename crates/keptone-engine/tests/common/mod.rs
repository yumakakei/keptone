// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the tests of keptone-engine share: a random source; whoever gives an
//! engine its events, as far as its notes' own pitches and patches go; and parts,
//! settings and input whose every number is drawn on its scale, between its
//! steps, beyond its ends or of any magnitude up to binary64's largest finite
//! number, of either sign, as the suite of finiteness renders them (docs/MATH.md §16).
//! [`roundings`] says how far apart two renders of one signal may lie, [`beside`]
//! holds two engines of one input to it, [`scales`] draws such input on the instruments'
//! scales, [`scenario`] reads that of the exact values, [`hand`] moves a voice's
//! controllers, and [`tunings`] draws the files of a tuning.

#![allow(dead_code, reason = "each test file takes what it needs of this module")]

pub mod beside;
pub mod hand;
pub mod roundings;
pub mod scales;
pub mod scenario;
pub mod tunings;

use keptone_engine::compile::{CompiledPart, CompiledPatch};
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Controller, Ended, Engine, Event, Key, Kind, Notes, Own, Played, Player, To};
use keptone_engine::peg;
use keptone_engine::tuning::Tuning;
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::function::{Assign, Polyphony, PortamentoMode};
use keptone_model::graph::{Edge, Graph, Kind as GraphKind, Refusal};
use keptone_model::id::{Kind as Kinds, PartParameter};
use keptone_model::part::{KeyFilter, NoteLimit, NoteShift, Part};
use keptone_model::settings::{Bounds, Kind as SettingKind, SPECS, Settings, Value, number_of};
use keptone_model::voice::{Algorithm, Curve, Mode, Value as Parameter, Wave};

/// Whether two ways of one law's value lie within so many u of each other, relatively
/// to the larger: the sum of the roundings of both.
pub fn near(a: f64, b: f64, units: f64) -> bool {
    (a - b).abs() <= units * f64::EPSILON / 2.0 * a.abs().at_least(b.abs())
}

/// Whether two readings of a level that may be silent agree: both silent, or both
/// within a distance of each other.
pub fn levels_near(a: Option<f64>, b: Option<f64>, within: f64) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= within,
        (None, None) => true,
        _ => false,
    }
}

/// How far apart two phases lie on the circle, in turns.
pub fn on_circle(a: f64, b: f64) -> f64 {
    let apart = (a - b).abs();
    apart.at_most((1.0 - apart).abs())
}

/// Whoever gives an engine its events and answers for what its notes have of their own
/// ([`Player`]): it knows each note from its start to its end, keeps the pitch in the place
/// of its key's, the per-note pitch, the positions and the volume that the events give the
/// note, whether a voice plays it or not, and the patches of its own that a test gives it, a
/// part's each, and splits a render at the samples of its events, so that what comes at a
/// note's sample belongs to its start (docs/MATH.md §0.3).
#[derive(Default, Clone)]
pub struct Host {
    /// The notes that have not ended.
    notes: Vec<Kept>,
    /// How many have started.
    given: u64,
    /// The parts and the places of the notes that the engine has asked for.
    pub asked: Vec<(usize, u64)>,
    /// The pitches that notes start with in the place of their keys', by their identifiers.
    pub pitches: Vec<(u64, f64)>,
    /// The tunings that its [`Kind::Tuning`] events put in the engine's place, in their
    /// order, each of which leaves the one before it at the end.
    pub tunings: Vec<Tuning>,
    /// The notes that have ended, each with the host sample at which it did.
    pub over: Vec<(u64, Played)>,
    /// The sample at which the host's lines end along which its parts' new values come, none where
    /// they come without.
    pub hosted: Option<u64>,
    /// The host sample from which it renders.
    from: u64,
}

/// The four controllers, in the order of their positions.
pub const CONTROLLERS: [Controller; 4] = [
    Controller::Wheel,
    Controller::Foot,
    Controller::Breath,
    Controller::Aftertouch,
];

/// A note as a [`Host`] keeps it.
#[derive(Clone)]
struct Kept {
    /// The note.
    note: Played,
    /// Its pitch in the place of its key's.
    pitch: Option<f64>,
    /// Its per-note pitch.
    keys: f64,
    /// Its positions of the controllers.
    positions: [f64; 4],
    /// Its volume.
    volume: f64,
    /// Its own patches, each with its part.
    patches: Vec<(usize, CompiledPatch)>,
}

/// A change of what modulates notes at a sample of a render: a part, the notes, and
/// their own patch in it from there on, none for the part's again.
pub type Change = (u64, usize, Notes, Option<CompiledPatch>);

impl Player for Host {
    fn own(&mut self, part: usize, note: &Played) -> Own<'_> {
        self.asked.push((part, note.place));
        let kept = self.notes.iter().find(|kept| kept.note == *note).expect("a note");
        Own {
            keys: kept.keys,
            positions: kept.positions,
            volume: kept.volume,
            patch: kept.patches.iter().find(|(of, _)| *of == part).map(|(_, patch)| patch),
        }
    }

    fn pitch(&mut self, note: &Played) -> Option<f64> {
        self.notes.iter().find(|kept| kept.note == *note).expect("a note").pitch
    }

    fn ended(&mut self, ended: Ended) {
        self.notes.retain(|kept| kept.note != ended.note);
        self.over.push((self.from + u64::from(ended.offset), ended.note));
    }

    fn tuning(&mut self) -> Option<&mut Tuning> {
        if !self.tunings.is_empty() {
            self.tunings.rotate_left(1);
        }
        self.tunings.last_mut()
    }
}

impl Host {
    /// One that has tunings for its engine.
    pub fn tuned(tunings: Vec<Tuning>) -> Self {
        Self {
            tunings,
            ..Self::default()
        }
    }

    /// One whose parts' new values come along a host's lines, which end at a sample.
    pub fn along(end: u64) -> Self {
        Self {
            hosted: Some(end),
            ..Self::default()
        }
    }

    /// Renders so many samples from the engine's next, the events and the changes at
    /// samples counted from the engine's first, each of which lies in the render or is
    /// passed over; gives the left channel.
    pub fn render(
        &mut self,
        engine: &mut Engine,
        (events, changes): (&[(u64, Kind)], &[Change]),
        patches: &mut [CompiledPart],
        samples: u64,
    ) -> Vec<f64> {
        let start = engine.sample();
        let end = start + samples;
        let mut cuts: Vec<u64> = events
            .iter()
            .map(|&(at, _)| at)
            .chain(changes.iter().map(|&(at, ..)| at))
            .chain([start, end])
            .filter(|at| (start..=end).contains(at))
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let mut output = Vec::new();
        for pair in cuts.windows(2) {
            let mut kinds: Vec<Kind> = events
                .iter()
                .filter(|&&(at, _)| at == pair[0])
                .map(|&(_, kind)| kind)
                .collect();
            for kind in &kinds {
                self.take(kind);
            }
            for (_, part, notes, patch) in changes.iter().filter(|&&(at, ..)| at == pair[0]) {
                for kept in self.notes.iter_mut().filter(|kept| kept.note.named(notes)) {
                    kept.patches.retain(|(of, _)| of != part);
                    kept.patches.extend(patch.clone().map(|patch| (*part, patch)));
                }
                kinds.push(Kind::Modulation {
                    part: *part,
                    notes: *notes,
                });
            }
            let line = |kind: &Kind| {
                let end = self.hosted.filter(|_| matches!(kind, Kind::Values { .. }))?;
                Some(f64::from(u32::try_from(end - pair[0]).expect("a line's length")))
            };
            let now: Vec<Event> = kinds
                .into_iter()
                .map(|kind| Event {
                    offset: 0,
                    over: line(&kind),
                    kind,
                })
                .collect();
            let length = usize::try_from(pair[1] - pair[0]).expect("a short render");
            let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
            self.from = pair[0];
            engine.render_notes(&now, patches, &mut [&mut left, &mut right], self);
            output.extend(left);
        }
        output
    }

    /// What an event does to the notes that it keeps.
    fn take(&mut self, kind: &Kind) {
        match *kind {
            Kind::NoteOn { channel, key, id, .. } => {
                let given = self.pitches.iter().find(|&&(of, _)| Some(of) == id);
                self.notes.push(Kept {
                    pitch: given.map(|&(_, pitch)| pitch),
                    note: Played {
                        channel,
                        key,
                        id,
                        place: self.given,
                    },
                    keys: 0.0,
                    positions: [0.0; 4],
                    volume: 1.0,
                    patches: Vec::new(),
                });
                self.given += 1;
            }
            Kind::PerNote { ref notes, keys } => {
                for kept in self.notes.iter_mut().filter(|kept| kept.note.named(notes)) {
                    kept.keys = keys;
                }
            }
            Kind::Pitch { ref notes, pitch, keys } => {
                for kept in self.notes.iter_mut().filter(|kept| kept.note.named(notes)) {
                    (kept.pitch, kept.keys) = (Some(pitch), keys);
                }
            }
            Kind::NoteController {
                ref notes,
                controller,
                position,
            } => {
                let place = CONTROLLERS
                    .iter()
                    .position(|&of| of == controller)
                    .expect("a controller");
                for kept in self.notes.iter_mut().filter(|kept| kept.note.named(notes)) {
                    kept.positions[place] = position;
                }
            }
            Kind::Volume { ref notes, volume } => {
                for kept in self.notes.iter_mut().filter(|kept| kept.note.named(notes)) {
                    kept.volume = volume;
                }
            }
            _ => {}
        }
    }
}

/// `SplitMix64`, the tests' random source.
pub struct Random(pub u64);

impl Random {
    /// The next output.
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 up to 1.
    pub fn unit(&mut self) -> f64 {
        f64::from(u32::try_from(self.next() >> 40).expect("24 bits")) / 16_777_216.0
    }

    /// A number below a count.
    pub fn below(&mut self, count: u64) -> u64 {
        self.next() % count
    }

    /// An index below a count.
    pub fn index(&mut self, count: usize) -> usize {
        usize::try_from(self.below(u64::try_from(count).expect("a count"))).expect("an index")
    }

    /// Whether a draw of one in so many comes up.
    pub fn one_in(&mut self, count: u64) -> bool {
        self.below(count) == 0
    }

    /// A finite binary64 of 0 or above, its bits drawn evenly, so that every
    /// binade from the subnormals to binary64's largest is as likely.
    pub fn magnitude(&mut self) -> f64 {
        f64::from_bits(self.below(0x7ff0_0000_0000_0000))
    }

    /// A number of a scale of 0 to `end`: on the scale, whole or between its
    /// steps, a little beyond its ends, of any magnitude of either sign, or one
    /// of binary64's extremes.
    pub fn wild(&mut self, end: f64) -> f64 {
        let unit = self.unit();
        match self.below(9) {
            0 => (unit * (end + 1.0)).floor(),
            1 => unit * end,
            2 => unit.mul_add(1.4 * end + 4.0, -0.2 * end - 2.0),
            3 | 4 => self.magnitude(),
            5 | 6 => -self.magnitude(),
            7 => [f64::MAX, -f64::MAX][self.index(2)],
            _ => [0.0, f64::MIN_POSITIVE, -f64::MIN_POSITIVE, 5e-324, end, end + 1.0][self.index(6)],
        }
    }

    /// A parameter of a scale of 0 to `MAX`, drawn as [`Random::wild`] draws.
    pub fn parameter<const MAX: u8>(&mut self) -> Parameter<MAX> {
        Parameter::new(self.wild(f64::from(MAX))).expect("a finite value")
    }

    /// A number as a drawing takes it, of any magnitude that it allows.
    pub fn within(&mut self, drawing: Drawing) -> f64 {
        let far = self.one_in(2);
        match drawing {
            Drawing::Share => self.unit().at_most(1.0 - 1e-9),
            _ if !far => 1e-3 + 10.0 * self.unit(),
            Drawing::Positive => self.magnitude().at_least(5e-324),
            Drawing::NonNegative => self.magnitude(),
        }
    }
}

/// How [`Random::within`] draws a setting's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
    /// Above 0.
    Positive,
    /// 0 or above.
    NonNegative,
    /// 0 or above and below 1.
    Share,
}

/// Settings drawn within their bounds, each one in three at its default: those that the engine
/// does not compute yet at its values (DESIGN §16), and the counts small enough for a quick
/// render.
pub fn drawn_settings(random: &mut Random) -> Settings {
    let mut settings = Settings::new();
    for (number, spec) in (0_u16..).zip(&SPECS) {
        let value = match spec.name {
            "tuning.source" => Value::Choice(0),
            "graph.operators" => Value::Integer(6),
            "voice.count" => Value::Integer(1 + random.below(8)),
            "voice.max_panels" => Value::Integer(1 + random.below(64)),
            _ if random.one_in(3) => continue,
            _ => match spec.kind {
                SettingKind::Switch => Value::Switch(random.one_in(2)),
                SettingKind::Choice(names) => Value::Choice(u8::try_from(random.index(names.len())).expect("a choice")),
                SettingKind::Number(bounds) => Value::Number(random.within(match bounds {
                    Bounds::Positive => Drawing::Positive,
                    Bounds::NonNegative | Bounds::Finite => Drawing::NonNegative,
                    Bounds::BelowOne => Drawing::Share,
                })),
                SettingKind::Count(least) => Value::Integer(least + random.below(3)),
                SettingKind::Seed => Value::Integer(random.next()),
            },
        };
        assert!(settings.set(number, value), "{}", spec.name);
    }
    settings
}

/// A part whose every number is drawn as [`Random::wild`] draws it, its
/// switches, choices, channels and keys drawn too.
pub fn drawn_part(random: &mut Random) -> Part {
    const CURVES: [Curve; 4] = [
        Curve::NegativeLinear,
        Curve::NegativeExponential,
        Curve::PositiveExponential,
        Curve::PositiveLinear,
    ];
    const WAVES: [Wave; 6] = [
        Wave::Triangle,
        Wave::SawDown,
        Wave::SawUp,
        Wave::Square,
        Wave::Sine,
        Wave::SampleAndHold,
    ];
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    for operator in &mut voice.operators {
        for k in 0..4 {
            operator.envelope.rates[k] = random.parameter();
            operator.envelope.levels[k] = random.parameter();
        }
        operator.break_point = random.parameter();
        operator.left_depth = random.parameter();
        operator.right_depth = random.parameter();
        operator.left_curve = CURVES[random.index(4)];
        operator.right_curve = CURVES[random.index(4)];
        operator.rate_scaling = random.parameter();
        operator.amplitude_sensitivity = random.parameter();
        operator.velocity_sensitivity = random.parameter();
        operator.output_level = random.parameter();
        operator.mode = if random.one_in(3) { Mode::Fixed } else { Mode::Ratio };
        operator.coarse = random.parameter();
        operator.fine = random.parameter();
        operator.detune = random.parameter();
        operator.on = !random.one_in(6);
    }
    for k in 0..4 {
        voice.pitch_envelope.rates[k] = random.parameter();
        voice.pitch_envelope.levels[k] = random.parameter();
    }
    voice.algorithm = Algorithm::new(u8::try_from(1 + random.below(32)).expect("a number")).expect("an algorithm");
    voice.feedback = random.parameter();
    voice.oscillator_sync = !random.one_in(3);
    voice.lfo.speed = random.parameter();
    voice.lfo.delay = random.parameter();
    voice.lfo.pitch_depth = random.parameter();
    voice.lfo.amplitude_depth = random.parameter();
    voice.lfo.sync = random.one_in(2);
    voice.lfo.wave = WAVES[random.index(6)];
    voice.pitch_sensitivity = random.parameter();
    voice.transpose = random.parameter();
    let function = &mut part.function;
    function.polyphony = if random.one_in(3) {
        Polyphony::Mono
    } else {
        Polyphony::Poly
    };
    function.pitch_bend_range = random.parameter();
    function.pitch_bend_step = random.parameter();
    function.portamento_mode = if random.one_in(2) {
        PortamentoMode::Follow
    } else {
        PortamentoMode::Retain
    };
    function.glissando = random.one_in(3);
    function.portamento_time = random.parameter();
    for controller in [
        &mut function.modulation_wheel,
        &mut function.foot_controller,
        &mut function.breath_controller,
        &mut function.aftertouch,
    ] {
        controller.range = random.parameter();
        let step = u8::try_from(random.below(8)).expect("a step");
        controller.assign = Assign::from_step(step).expect("an assignment");
    }
    part.omni = !random.one_in(4);
    part.channel = Index::new(u8::try_from(random.below(2)).expect("a channel")).expect("a channel");
    let (low, high) = (random.below(128), random.below(128));
    part.lowest_key = Index::new(u8::try_from(low.min(high)).expect("a key")).expect("a key");
    part.highest_key = Index::new(u8::try_from(low.max(high)).expect("a key")).expect("a key");
    part.key_filter = [KeyFilter::All, KeyFilter::Odd, KeyFilter::Even][random.index(3)];
    part.note_shift = NoteShift::new(random.wild(24.0)).expect("a finite shift");
    part.note_limit = NoteLimit::new(random.below(4));
    part
}

/// Gives the edges between a part's first so many operators factors (MATH §8.2), each drawn as given, by a source of
/// their own, so that whatever else is drawn stays as it is.
pub fn draw_factors(part: &mut Part, own: &mut Random, operators: usize, drawn: impl Fn(&mut Random) -> f64) {
    for (from, to) in (0..operators).flat_map(|from| (0..operators).map(move |to| (from, to))) {
        let factor = drawn(own);
        assert!(part.patch.factors.set((from, to), factor), "{from}, {to}: {factor}");
    }
}

/// Gives a part operators after its voice's six up to so many (MATH §8.4), their numbers drawn as [`Random::wild`] draws
/// them, and a graph of all of them, which it plays three times in four, its edges with factors of any magnitude, half of
/// them 1.
pub fn draw_operators(part: &mut Part, own: &mut Random, operators: usize) {
    let parameters =
        (6..operators).flat_map(|k| (0..22).filter_map(move |field| PartParameter::of_an_operator(k, field)));
    for parameter in parameters {
        let value = match parameter.kind() {
            Kinds::Number(end) => own.wild(end),
            Kinds::Choice(names) => f64::from(u8::try_from(own.index(names.len())).expect("a choice")),
            _ => f64::from(u8::from(!own.one_in(6))),
        };
        assert!(part.set_value(parameter, value), "{parameter}: {value}");
    }
    let one_in = [2, 4, 8][own.index(3)];
    assert!(part.patch.user_graph.draw(&drawn_graph(own, one_in, operators)));
    if !own.one_in(4) {
        part.patch.play_user_graph();
    }
    draw_factors(
        part,
        own,
        operators,
        |own| if own.one_in(2) { 1.0 } else { own.wild(1.0) },
    );
}

/// A random graph of so many operators (MATH §8.4): one pair in so many is joined, in one direction or the other or both or
/// an operator to itself, one edge in three a feedback edge, and one of each loop round which modulations alone
/// would lead.
pub fn drawn_graph(random: &mut Random, one_in: u64, operators: usize) -> Graph {
    let mut edges = Vec::new();
    for (from, to) in (0..operators).flat_map(|from| (0..operators).map(move |to| (from, to))) {
        if random.one_in(one_in) {
            let kind = if random.one_in(3) {
                GraphKind::Feedback
            } else {
                GraphKind::Modulation
            };
            edges.push(Edge { from, to, kind });
        }
    }
    let carriers: Vec<usize> = (0..operators).filter(|_| random.one_in(2)).collect();
    loop {
        match Graph::new(operators, edges.iter().copied(), carriers.iter().copied()) {
            Ok(graph) => return graph,
            Err(Refusal::Loop(round)) => {
                let own = edges.iter_mut().find(|edge| **edge == round[0]);
                own.expect("one of its edges").kind = GraphKind::Feedback;
            }
            Err(refusal) => panic!("{refusal}"),
        }
    }
}

/// A part compiled with a graph of its own in the place of its algorithm's.
pub fn compiled_with(part: &Part, graph: &Graph, configuration: &Configuration) -> CompiledPart {
    let mut part = part.clone();
    assert!(part.patch.user_graph.draw(graph));
    part.patch.play_user_graph();
    CompiledPart::new(&part, configuration)
}

/// A key.
pub fn key(random: &mut Random) -> Key {
    Key::new(u8::try_from(random.below(128)).expect("a key")).expect("a key")
}

/// Random input over so many samples, its numbers drawn as [`Random::wild`]
/// draws them: notes on two channels and their releases, the four
/// controllers, the bend, the sustain pedal, the portamento's foot switch,
/// per-note pitches, the master tune, new compiled patches and new values of a
/// part's parameters, about one event every 30 samples; and now and then what notes have of their own, the
/// output's gain, A4, and a part's volume and expression.
pub fn drawn_events(random: &mut Random, samples: u64, patches: usize, parts: usize) -> Vec<(u64, Kind)> {
    let mut events = Vec::new();
    for at in 0..samples {
        if !random.one_in(30) {
            continue;
        }
        let channel = u8::try_from(random.below(2)).expect("a channel");
        let kind = match random.below(13) {
            0..=2 => Kind::NoteOn {
                channel,
                key: key(random),
                velocity: random.wild(127.0),
                id: None,
            },
            3 | 4 => Kind::NoteOff {
                notes: Notes::on(channel, key(random)),
            },
            5 => Kind::Controller {
                to: To::Channel(channel),
                controller: CONTROLLERS[random.index(4)],
                position: random.wild(1.0),
            },
            6 => Kind::Bend {
                to: To::Channel(channel),
                position: random.wild(1.0),
            },
            7 => Kind::Sustain {
                to: To::Channel(channel),
                on: random.one_in(2),
            },
            8 => Kind::PerNote {
                notes: Notes::on(channel, key(random)),
                keys: random.wild(12.0),
            },
            9 => Kind::Portamento {
                to: To::Channel(channel),
                on: random.one_in(2),
            },
            10 => Kind::Patch {
                part: random.index(parts),
                index: random.index(patches),
            },
            11 => Kind::Values {
                part: random.index(parts),
                index: random.index(patches),
            },
            _ => Kind::MasterTune {
                cents: random.wild(100.0),
            },
        };
        events.push((at, kind));
    }
    // From streams of their own, which leave what the others draw as it is.
    events.extend(drawn_touches(Random(random.0 ^ 0x006E_6F74_6573_206F), samples));
    events.extend(drawn_gains(Random(random.0 ^ 0x0073_6574_7469_6E67), samples, parts));
    events.sort_by_key(|&(at, _)| at);
    events
}

/// What notes have of their own over so many samples, a position of a controller or a
/// volume about every 60 samples.
fn drawn_touches(mut own: Random, samples: u64) -> Vec<(u64, Kind)> {
    let mut events = Vec::new();
    for at in 0..samples {
        if !own.one_in(60) {
            continue;
        }
        let notes = Notes {
            channel: own.one_in(2).then(|| u8::from(own.one_in(2))),
            key: own.one_in(3).then(|| key(&mut own)),
            id: None,
            ..Notes::ALL
        };
        let kind = if own.one_in(3) {
            Kind::Volume {
                notes,
                volume: own.wild(2.0),
            }
        } else {
            Kind::NoteController {
                notes,
                controller: CONTROLLERS[own.index(4)],
                position: own.wild(1.0),
            }
        };
        events.push((at, kind));
    }
    events
}

/// What moves the whole output or a part's while notes sound, over so many samples: the
/// output's gain, A4, and a part's volume and expression, by its channel or its index.
fn drawn_gains(mut moving: Random, samples: u64, parts: usize) -> Vec<(u64, Kind)> {
    let mut events = Vec::new();
    for at in 0..samples {
        if moving.one_in(400) {
            events.push((
                at,
                if moving.one_in(2) {
                    Kind::Gain { gain: moving.wild(1.0) }
                } else {
                    Kind::A4 { hz: moving.wild(880.0) }
                },
            ));
        }
        if moving.one_in(400) {
            let to = if moving.one_in(2) {
                To::Channel(u8::from(moving.one_in(2)))
            } else {
                To::Part(moving.index(parts))
            };
            let position = moving.wild(1.0);
            events.push((
                at,
                if moving.one_in(2) {
                    Kind::PartVolume { to, position }
                } else {
                    Kind::Expression { to, position }
                },
            ));
        }
    }
    events
}

/// A parameter of a scale.
fn stepped<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A patch of a part of an algorithm, its numbers drawn on their scales, one in four
/// between their steps, sounding at every carrier: what modulates a note moves the
/// numbers alone, so that the wave, the curves and the switches are the algorithm's.
pub fn sounding_part(random: &mut Random, algorithm: u8) -> Part {
    let mut part = Part::initial(true);
    let mut number = |low: f64, high: f64| {
        let drawn = random.unit().mul_add(high - low, low);
        if random.next().is_multiple_of(4) {
            drawn
        } else {
            drawn.round()
        }
    };
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
    let waves = [Wave::Triangle, Wave::Sine, Wave::Square, Wave::SampleAndHold];
    voice.lfo.wave = waves[usize::from(algorithm) % 4];
    voice.oscillator_sync = algorithm.is_multiple_of(2);
    for (k, operator) in voice.operators.iter_mut().enumerate() {
        operator.envelope.rates = [(); 4].map(|()| stepped(number(40.0, 99.0)));
        operator.envelope.levels = [(); 4].map(|()| stepped(number(60.0, 99.0)));
        operator.envelope.levels[3] = stepped(0.0);
        operator.output_level = stepped(number(70.0, 99.0));
        operator.rate_scaling = stepped(number(0.0, 7.0));
        operator.velocity_sensitivity = stepped(number(0.0, 7.0));
        operator.amplitude_sensitivity = stepped(number(0.0, 3.0));
        operator.break_point = stepped(number(20.0, 60.0));
        operator.left_depth = stepped(number(0.0, 50.0));
        operator.right_depth = stepped(number(0.0, 50.0));
        operator.left_curve = [Curve::NegativeLinear, Curve::PositiveExponential][k % 2];
        operator.coarse = stepped(number(0.0, 5.0));
        operator.fine = stepped(number(0.0, 30.0));
        operator.detune = stepped(number(0.0, 14.0));
    }
    // Half the loops make less of a rounding than it is.
    let highest = if algorithm.is_multiple_of(2) { 3.0 } else { 7.0 };
    voice.feedback = stepped(number(0.0, highest));
    voice.pitch_envelope.rates = [(); 4].map(|()| stepped(number(60.0, 99.0)));
    voice.pitch_envelope.levels = [(); 4].map(|()| stepped(number(40.0, 60.0)));
    voice.lfo.speed = stepped(number(20.0, 99.0));
    voice.lfo.delay = stepped(number(0.0, 30.0));
    voice.lfo.pitch_depth = stepped(number(0.0, 50.0));
    voice.lfo.amplitude_depth = stepped(number(0.0, 60.0));
    voice.pitch_sensitivity = stepped(number(0.0, 7.0));
    voice.transpose = stepped(number(12.0, 36.0));
    part
}

/// A drawn render: its engine, prepared in drawn settings at a drawn host rate
/// with two drawn parts, those settings and parts, the compiled parts that its
/// input brings in, the input, a label that names its seed and rate, and the
/// random source, which goes on from the draws.
pub struct Drawn {
    /// The engine.
    pub engine: Engine,
    /// The settings in which it was prepared, as drawn and changed.
    pub settings: Settings,
    /// The parts with which it was prepared.
    pub parts: Vec<Part>,
    /// The compiled parts that the input's [`Kind::Patch`] events name.
    pub patches: Vec<CompiledPart>,
    /// The input, each event at its absolute sample.
    pub events: Vec<(u64, Kind)>,
    /// The seed and the host rate.
    pub label: String,
    /// The random source, after the draws.
    pub random: Random,
}

/// The drawn render of a seed over so many samples; a configuration that the
/// engine refuses, as one beyond memory, is drawn again.
pub fn drawn(seed: u64, samples: u64) -> Drawn {
    drawn_with(seed, samples, |_| {})
}

/// A render drawn as [`drawn`] draws it, its settings changed as given once
/// they are drawn.
pub fn drawn_with(seed: u64, samples: u64, change: impl Fn(&mut Settings)) -> Drawn {
    drawn_at(seed, samples, change, |random| {
        [8000.0, 22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0, 384_000.0][random.index(7)]
    })
}

/// A render drawn as [`drawn_with`] draws it, its host rate drawn as given in
/// place of one of the rates from 8 kHz to 384 kHz.
pub fn drawn_at(seed: u64, samples: u64, change: impl Fn(&mut Settings), rate: impl Fn(&mut Random) -> f64) -> Drawn {
    drawn_by(seed, samples, (change, rate), |_| {})
}

/// A render drawn as [`drawn_at`] draws it, each part changed as given once it is drawn.
pub fn drawn_by(
    seed: u64,
    samples: u64,
    (change, rate): (impl Fn(&mut Settings), impl Fn(&mut Random) -> f64),
    mut also: impl FnMut(&mut Part),
) -> Drawn {
    let mut random = Random(seed);
    let mut drawn_part = |random: &mut Random| {
        let mut part = drawn_part(random);
        also(&mut part);
        part
    };
    loop {
        let mut settings = drawn_settings(&mut random);
        change(&mut settings);
        let rate = rate(&mut random);
        // From about the shortest that leaves a band on, whatever the rate.
        let length = Value::Number(52.0f64.mul_add(random.unit(), 12.0) / rate);
        if !settings.set(number_of("output.kernel_s").expect("a setting"), length) {
            continue;
        }
        let parts: Vec<Part> = (0..2).map(|_| drawn_part(&mut random)).collect();
        let Ok(engine) = Engine::new(&settings, rate, &parts) else {
            continue;
        };
        let patches: Vec<CompiledPart> = (0..3)
            .map(|_| CompiledPart::new(&drawn_part(&mut random), engine.configuration()))
            .collect();
        let events = drawn_events(&mut random, samples, patches.len(), parts.len());
        let label = format!("seed {seed} at {rate} Hz");
        return Drawn {
            engine,
            settings,
            parts,
            patches,
            events,
            label,
            random,
        };
    }
}

/// The pitch envelope's rate at which it moves a key at so many keys a sample
/// (MATH §5), by bisection.
pub fn pitch_rate(keys: f64, sample_rate: f64) -> f64 {
    let (mut low, mut high) = (0.0, 1e9);
    for _ in 0..100 {
        let middle = f64::midpoint(low, high);
        if 12.0 * peg::speed(middle) / sample_rate < keys {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// The rooms of an engine that it writes before it reads them, which hold what was in
/// them last and are no part of its state: the fields of each type.
const ROOMS: [(&str, &[&str]); 2] = [
    ("Engine", &["desks", "steps", "queue"]),
    ("Sums", &["work", "rows", "products"]),
];

/// The state of an engine or of a part of one, as its `Debug` gives it, line by line,
/// but for its [`ROOMS`].
pub fn state(of: &impl core::fmt::Debug) -> Vec<String> {
    state_but(of, &[])
}

/// The state as [`state`] gives it, but for some fields more, each with the type that it
/// lies in.
pub fn state_but(of: &impl core::fmt::Debug, left_out: &[(&str, &str)]) -> Vec<String> {
    let text = format!("{of:#?}");
    let mut kept = Vec::new();
    // The types that the lines lie in, each with the indentation of its first and
    // its last line; and the indentation of a room while its lines are passed over.
    let mut within: Vec<(usize, &str)> = Vec::new();
    let mut room = None;
    for line in text.lines() {
        let field = line.trim_start();
        let indentation = line.len() - field.len();
        if let Some(outer) = room {
            if indentation == outer {
                room = None;
            }
            continue;
        }
        let name = field.split_once(": ").map_or("", |(name, _)| name);
        let is_room = within.last().is_some_and(|(_, outer)| {
            ROOMS
                .iter()
                .any(|(owner, rooms)| owner == outer && rooms.contains(&name))
                || left_out.contains(&(outer, name))
        });
        if is_room {
            if field.ends_with(['[', '{', '(']) {
                room = Some(indentation);
            }
            continue;
        }
        if within.last().is_some_and(|&(outer, _)| outer == indentation) {
            within.pop();
        } else if let Some(opened) = field.strip_suffix(" {") {
            within.push((indentation, opened.rsplit(' ').next().unwrap_or(opened)));
        }
        kept.push(line.to_owned());
    }
    kept
}

/// Whether two lines of a state say the same: the same words, and numbers that lie
/// within a few units of each other.
pub fn says_the_same(a: &str, b: &str) -> bool {
    let words = |line: &str| {
        line.split([' ', ',', '(', ')', '[', ']'])
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let (a, b) = (words(a), words(b));
    let alike = |a: &str, b: &str| {
        let numbers = (a.parse::<f64>(), b.parse::<f64>());
        a == b || matches!(numbers, (Ok(a), Ok(b)) if near(a, b, 4.0))
    };
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| alike(a, b))
}

/// Asserts that two values say the same in their `Debug`, line by line: the same words,
/// and numbers within a few units of each other.
#[track_caller]
pub fn assert_alike(given: &impl core::fmt::Debug, expected: &impl core::fmt::Debug, label: &str) {
    let [given, expected] = [format!("{given:#?}"), format!("{expected:#?}")];
    for (n, (given, expected)) in given.lines().zip(expected.lines()).enumerate() {
        assert!(
            says_the_same(given, expected),
            "{label}, line {n}: {given}, not {expected}"
        );
    }
    assert_eq!(given.lines().count(), expected.lines().count(), "{label}");
}

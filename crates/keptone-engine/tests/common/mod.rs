// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the tests of keptone-engine share: a random source; whoever gives an
//! engine its events, as far as its notes' own pitches and patches go; parts,
//! settings and input whose every number is drawn on its scale, between its
//! steps, beyond its ends or of any magnitude up to binary64's largest finite
//! number, of either sign, as the suites of finiteness and of subnormals
//! render them (docs/MATH.md §16); and an operator's offset as changes ramp it
//! (§4.7), which the suites of the envelope's corners and of a voice's jets
//! move beside the engine's. [`roundings`] says how far apart two renders of one
//! signal may lie, [`beside`] holds two engines of one input to it, [`scales`] draws
//! such input on the instruments' scales, [`scenario`] reads that of the exact
//! values, [`hand`] moves a voice's controllers, and [`tunings`] draws the files of a tuning.

#![allow(dead_code, reason = "each test file takes what it needs of this module")]

pub mod beside;
pub mod hand;
pub mod roundings;
pub mod scales;
pub mod scenario;
pub mod tunings;
use core::sync::atomic::{AtomicU64, Ordering};

use keptone_engine::compile::{CompiledPart, CompiledPatch};
use keptone_engine::eg::envelope::{Cut, OffsetRamp};
use keptone_engine::engine::{Controller, Ended, Engine, Event, Key, Kind, Notes, Own, Played, Player, To};
use keptone_engine::jet::Jet;
use keptone_engine::peg;
use keptone_engine::time::Instant;
use keptone_engine::tuning::Tuning;
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::function::{Assign, Polyphony, PortamentoMode};
use keptone_model::part::{KeyFilter, NoteLimit, NoteShift, Part};
use keptone_model::settings::{Bounds, Kind as SettingKind, SPECS, Settings, Value};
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

/// Whether two jets lie within a distance of each other in each of their parts.
pub fn jets_near(a: Jet, b: Jet, within: f64) -> bool {
    [a.value - b.value, a.slope - b.slope, a.curvature - b.curvature]
        .iter()
        .all(|apart| apart.abs() <= within)
}

/// A count of a context's changes that no other context has had
/// ([`keptone_engine::voice::Context::changes`]), for the contexts of voices driven
/// apart from an engine: what such a voice keeps from one sample to the next holds
/// for the samples that it takes with one context, however the test moves what it
/// makes the next one of.
pub fn changes() -> u64 {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    COUNT.fetch_add(1, Ordering::Relaxed)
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
        let factor = 1_u64 << engine.configuration().stages;
        let start = engine.sample().div_ceil(factor);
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
            let now: Vec<Event> = kinds.into_iter().map(|kind| Event { offset: 0, kind }).collect();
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
        let small = 1e-6 * self.unit();
        let value = match drawing {
            Drawing::Positive => self.magnitude().at_least(5e-324),
            Drawing::NonNegative => self.magnitude(),
            Drawing::Negative => -self.magnitude().at_least(5e-324),
            Drawing::Open => self.unit().clamp(small.at_least(5e-324), 1.0 - 1e-9),
            Drawing::HalfOpen => self.unit().at_most(1.0 - 1e-9),
        };
        if self.one_in(2) {
            value
        } else {
            match drawing {
                Drawing::Positive | Drawing::NonNegative => 1e-3 + 10.0 * self.unit(),
                Drawing::Negative => -1e-3 - 300.0 * self.unit(),
                Drawing::Open | Drawing::HalfOpen => value,
            }
        }
    }
}

/// How [`Random::within`] draws a setting's number: above 0, at 0 or above,
/// below 0, between 0 and 1, or from 0 to below 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
    /// Above 0.
    Positive,
    /// 0 or above.
    NonNegative,
    /// Below 0.
    Negative,
    /// Above 0 and below 1.
    Open,
    /// 0 or above and below 1.
    HalfOpen,
}

/// How a setting's number is drawn: within the bounds that each setting had
/// when the seeds of tests/finiteness.rs's edges were found, so that every draw
/// stays the one that they were found with; the wider bounds that some have
/// now, tests/finiteness.rs draws apart.
pub fn drawing(name: &str, bounds: Bounds) -> Drawing {
    match (name, bounds) {
        ("eg.end_db" | "alias.epsilon", _) => Drawing::Negative,
        (_, Bounds::Positive) => Drawing::Positive,
        (_, Bounds::NonNegative | Bounds::Finite) => Drawing::NonNegative,
        (_, Bounds::HalfOpen | Bounds::BelowOne) => Drawing::HalfOpen,
    }
}

/// Settings drawn within their bounds, each one in three at its default:
/// those that the engine does not compute yet at its values (DESIGN §16),
/// `feedback.series_beta_max` at 0, which spares each render the table of the
/// Kapteyn coefficients and keeps the draws of the edges that
/// tests/finiteness.rs renders (it draws the series apart), and the counts
/// small enough for a quick render.
pub fn drawn_settings(random: &mut Random) -> Settings {
    let mut settings = Settings::new();
    for (number, spec) in (0_u16..).zip(&SPECS) {
        dropped(random, spec.name);
        let value = match spec.name {
            "engine.oversampling" => Value::Integer(1),
            "tuning.source" => Value::Choice(0),
            "feedback.series_beta_max" => Value::Number(0.0),
            "graph.operators" => Value::Integer(6),
            "voice.count" => Value::Integer(1 + random.below(8)),
            "osc.max_pieces" => Value::Integer(1 + random.below(96)),
            "feedback.max_substeps" => Value::Integer(1 + random.below(24)),
            // From a stream of its own, so that every other draw, of the
            // settings, the rate, the parts and the input, is the one that the
            // seeds of tests/finiteness.rs's edges were found with.
            "feedback.substep_factor" => Value::Integer(1 + Random(random.0 ^ 0x6a09_e667_f3bc_c908).below(3)),
            // The default or `reject`, a choice of two, as when the seeds of
            // tests/finiteness.rs's edges were found: a choice of the three,
            // none of which the engine reads, would change what they draw.
            "syx.out_of_range" => {
                if random.one_in(3) {
                    continue;
                }
                if random.index(2) == 0 {
                    spec.default
                } else {
                    Value::Choice(1)
                }
            }
            // The series', the flush's, the export's, the discontinuities', the
            // positions', the expressions' and MIDI's at their defaults, drawing
            // nothing.
            "feedback.series_taper"
            | "feedback.series_blend"
            | "engine.flush_below"
            | "syx.export_out_of_range"
            | "output.discontinuity_reach"
            | "output.discontinuity_band"
            | "control.glide_s"
            | "expression.pressure"
            | "expression.brightness"
            | "expression.vibrato"
            | "expression.expression"
            | "midi.mpe_lower"
            | "midi.mpe_upper"
            | "expression.notes"
            | "syx.report_bytes" => continue,
            _ if random.one_in(3) => continue,
            _ => match spec.kind {
                SettingKind::Switch => Value::Switch(random.one_in(2)),
                SettingKind::Choice(names) => Value::Choice(u8::try_from(random.index(names.len())).expect("a choice")),
                SettingKind::Number(bounds) | SettingKind::NumberOrAutomatic(bounds) => {
                    Value::Number(random.within(drawing(spec.name, bounds)))
                }
                SettingKind::Count(least) => Value::Integer(least + random.below(3)),
                SettingKind::PowerOfTwo => Value::Integer(1),
                SettingKind::Seed => Value::Integer(random.next()),
            },
        };
        assert!(settings.set(number, value), "{}", spec.name);
    }
    settings
}

/// What a setting that is gone drew.
enum Gone {
    /// A number, as a drawing takes it.
    Number(Drawing),
    /// A choice of so many, a switch's of two.
    Choice(usize),
    /// A count, drawn at every seed, its default never kept.
    Count,
}

/// The draws of the settings that are gone, each by the setting that follows its
/// place.
const GONE: [(&str, &[Gone]); 5] = [
    ("feedback.tau_s", &[Gone::Choice(3)]),
    ("feedback.series_beta_max", &[Gone::Number(Drawing::Open), Gone::Count]),
    (
        "output.passband_hz",
        &[
            Gone::Number(Drawing::Positive),
            Gone::Choice(2),
            Gone::Choice(2),
            Gone::Choice(2),
            Gone::Choice(3),
        ],
    ),
    ("resample.stopband_db", &[Gone::Choice(2), Gone::Choice(2)]),
    ("json.max_depth", &[Gone::Choice(2), Gone::Choice(2)]),
];

/// Makes the draws of the settings that stood before one, each left at its default
/// one time in three as [`drawn_settings`] leaves them, and drops them: they keep
/// each draw after them, of the settings, the rate, the parts and the input, the
/// one with which the seeds of tests/finiteness.rs's edges were found.
fn dropped(random: &mut Random, before: &str) {
    let gone = GONE.iter().filter(|(name, _)| *name == before);
    for draw in gone.flat_map(|(_, draws)| draws.iter()) {
        match *draw {
            Gone::Count => {
                random.next();
            }
            _ if random.one_in(3) => {}
            Gone::Number(drawing) => {
                random.within(drawing);
            }
            Gone::Choice(count) => {
                random.index(count);
            }
        }
    }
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

/// A key.
pub fn key(random: &mut Random) -> Key {
    Key::new(u8::try_from(random.below(128)).expect("a key")).expect("a key")
}

/// Random input over so many samples, its numbers drawn as [`Random::wild`]
/// draws them: notes on two channels and their releases, the four
/// controllers, the bend, the sustain pedal, the portamento's foot switch,
/// per-note pitches, the master tune and new compiled patches, about one
/// event every 30 samples; and now and then what notes have of their own, the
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
            10 | 11 => Kind::Patch {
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
    let mut random = Random(seed);
    loop {
        let mut settings = drawn_settings(&mut random);
        change(&mut settings);
        let rate = rate(&mut random);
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

/// An operator's offset as changes move it (MATH §4.7): still, none where the
/// operator is silent, and then as the last change that ramps it has it.
#[derive(Debug, Clone, Copy)]
pub struct Offset {
    /// The offset before the first ramp, or after a change that acts at once.
    pub still: Option<f64>,
    /// The last change's ramp.
    pub ramp: Option<Ramped>,
}

/// A change that ramps an offset: its instant, its target, the target less the
/// offset there, its glide in samples, and whether the operator is silent from
/// its end on.
#[derive(Debug, Clone, Copy)]
pub struct Ramped {
    /// The change's instant.
    pub start: Instant,
    /// The target.
    pub target: f64,
    /// The target less the offset at the change.
    pub difference: f64,
    /// The glide in samples.
    pub glide: f64,
    /// Whether the operator is silent from the ramp's end on.
    pub silent: bool,
}

impl Ramped {
    /// The instant at which it ends.
    pub fn end(&self) -> Instant {
        self.start.after(self.glide).expect("a short glide")
    }
}

impl Offset {
    /// The offset at an instant, none where the operator is silent: on a ramp
    /// the target less (1 − r) times the ramp's difference, as a voice takes
    /// it.
    pub fn at(&self, at: Instant) -> Option<f64> {
        let Some(ramp) = self.ramp else {
            return self.still;
        };
        if at >= ramp.end() {
            return (!ramp.silent).then_some(ramp.target);
        }
        let r = at.samples_since(ramp.start) / ramp.glide;
        Some(ramp.target - (1.0 - r) * ramp.difference)
    }

    /// The offset just before an instant: the ramp's target at its end.
    pub fn before(&self, at: Instant) -> Option<f64> {
        match self.ramp {
            Some(ramp) if ramp.end() == at => Some(ramp.target),
            _ => self.at(at),
        }
    }

    /// Whether a ramp moves it at an instant, its ends included.
    pub fn moving(&self, at: Instant) -> bool {
        self.ramp.is_some_and(|ramp| at >= ramp.start && at <= ramp.end())
    }

    /// The offset's slope in steps a sample just before an instant and just
    /// after it: the ramp's while it moves.
    pub fn slopes(&self, at: Instant) -> [f64; 2] {
        let Some(ramp) = self.ramp else {
            return [0.0; 2];
        };
        let slope = ramp.difference / ramp.glide;
        [
            if at > ramp.start && at <= ramp.end() {
                slope
            } else {
                0.0
            },
            if at >= ramp.start && at < ramp.end() {
                slope
            } else {
                0.0
            },
        ]
    }

    /// An end level as the corners of an envelope take it over the sample from
    /// an instant, none where the operator is silent.
    pub fn cut(&self, from: Instant, level: f64) -> Option<Cut<'static>> {
        self.at(from)?;
        let ramp = self.ramp.filter(|ramp| from < ramp.end()).map(|ramp| OffsetRamp {
            slope: ramp.difference / ramp.glide,
            left: (1.0 - from.samples_since(ramp.start) / ramp.glide) * ramp.difference,
            end: Some(ramp.end()),
            target: ramp.target,
            silent: ramp.silent,
        });
        Some(Cut {
            level,
            ramp,
            slides: None,
        })
    }

    /// Takes a change at an instant to the offset that new parameters give,
    /// none where they silence the operator, over a glide of so many samples,
    /// as a voice does: its T there at an offset given by `level`, a side that
    /// is silent takes the offset at which T lies at the end level, and the
    /// change acts at once where T lies no higher (MATH §4.7).
    pub fn change(
        &mut self,
        at: Instant,
        next: Option<f64>,
        level: impl Fn(f64) -> Option<f64>,
        (end, glide): (f64, f64),
    ) {
        let edge = |offset: f64| {
            let level = level(offset).filter(|&level| level > end)?;
            Some(offset + (end - level))
        };
        let sides = match (self.at(at), next) {
            (Some(now), Some(next)) => Some((now, next, false)),
            (Some(now), None) => edge(now).map(|target| (now, target, true)),
            (None, Some(next)) => edge(next).map(|from| (from, next, false)),
            (None, None) => None,
        };
        self.ramp = sides.map(|(from, target, silent)| Ramped {
            start: at,
            target,
            difference: target - from,
            glide,
            silent,
        });
        self.still = next;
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
const ROOMS: [(&str, &[&str]); 7] = [
    ("Engine", &["entries", "bench"]),
    ("Ahead", &["outputs", "silences"]),
    (
        "Voice",
        &[
            "lagged",
            "values",
            "frequencies",
            "room",
            "parts",
            "keys",
            "jets",
            "loops",
        ],
    ),
    (
        "Steady",
        &[
            "rides",
            "constants",
            "steps",
            "operators",
            "values",
            "strides",
            "strided",
        ],
    ),
    ("State", &["span_parts", "span_keys"]),
    ("Discontinuities", &["scaling", "slides", "sides", "sums"]),
    ("Memory", &["scratch", "slopes", "from", "to", "instant"]),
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

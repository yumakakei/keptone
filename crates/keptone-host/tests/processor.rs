// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The processor's audio half (docs/DESIGN.md §5): what a host sends in a block beside the
//! engine's own events at the same samples; values, their echoes and what the host is told of
//! them; what modulates a part and what modulates one note, from the note's start and later; the
//! expressions of notes, those of a mono part's silent keys among them; MIDI, MPE and
//! system-exclusive messages at their samples, and dumps as the settings have them read; where a
//! processor starts, a reset and a block without samples; and drawn sessions, whose values, words
//! to the host and signal do not hang on the blocks.

use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::Refusal;
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, Notes, Played, To};
use keptone_engine::tuning::Tuning;
use keptone_host::io::{Expression, Message, Moved, Output};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::processor::Processor;
use keptone_host::values::{Memory, Values};
use keptone_model::id::PartParameter;
use keptone_model::part::{Part, Position};
use keptone_model::patch::Patch;
use keptone_model::scala::parse_kbm;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::state::State;
use keptone_model::system::{MasterTune, ProgramSelect};
use keptone_model::syx::{self, Channel, Export};
use keptone_model::voice::{Value as Level, Voice};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// How far two renders of one signal of a few thousand samples may lie apart here: each phase
/// is a sum of increments, each within 14u of itself, of less than a tenth of a turn, which
/// after 10⁴ samples makes less than 10⁻¹¹ of an output of 2 in each render. What a message
/// changes is some millions of times that.
const BETWEEN: f64 = 1e-10;

/// What the processor says.
#[derive(Debug, Default, PartialEq)]
struct Said {
    /// The sample at which the block begins, and each word at its sample from the first.
    from: u32,
    ended: Vec<(u32, Played)>,
    set: Vec<(u32, String, f64)>,
    renewed: Vec<(u32, usize)>,
}

impl Output for Said {
    fn ended(&mut self, sample: u32, note: &Played) {
        self.ended.push((self.from + sample, *note));
    }

    fn set(&mut self, sample: u32, parameter: Parameter, value: f64) {
        self.set.push((self.from + sample, parameter.name(), value));
    }

    fn renewed(&mut self, sample: u32, part: usize) {
        self.renewed.push((self.from + sample, part));
    }

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {
        panic!("a processor sends none");
    }
}

/// The values of parts, with everything else as Keptone starts.
fn values(parts: Vec<Part>) -> Values {
    let mut state = State::new();
    let count = u64::try_from(parts.len()).expect("a few");
    let number = settings::number_of("part.count").expect("a setting");
    assert!(state.set_setting(number, Value::Integer(count)));
    for (held, part) in state.parts_mut().iter_mut().zip(parts) {
        *held = part;
    }
    Values::of(&state)
}

/// The settings with changes.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    for &(name, value) in changes {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A processor of the default settings and one part.
fn processor(part: Part) -> Processor {
    Processor::new(&Settings::new(), RATE, values(vec![part]), None).expect("a processor")
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A note's start on the first channel.
fn on(number: u8, id: Option<u32>) -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 100.0,
        id,
        tuning: 0.0,
    }
}

/// The notes of an identifier.
fn of(id: u32) -> Notes {
    Notes {
        id: Some(u64::from(id)),
        ..Notes::ALL
    }
}

/// A parameter of the first part, by its name.
fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).expect("a parameter"))
}

/// What a processor renders of messages, each at its sample, in blocks of a length, and what it
/// says.
fn render(
    processor: &mut Processor,
    messages: &[(u32, Message<'_>)],
    samples: usize,
    block: usize,
) -> (Vec<f64>, Said) {
    let (mut out, mut said) = (vec![0.0; samples], Said::default());
    for (n, left) in out.chunks_mut(block).enumerate() {
        said.from = u32::try_from(n * block).expect("a short render");
        let to = said.from + u32::try_from(left.len()).expect("a short block");
        let within: Vec<(u32, Message<'_>)> = messages
            .iter()
            .filter(|(at, _)| (said.from..to).contains(at))
            .map(|&(at, message)| (at - said.from, message))
            .collect();
        let mut right = vec![0.0; left.len()];
        processor.process(&within.as_slice(), &mut said, &mut [&mut *left, &mut right]);
        assert_eq!(*left, right[..]);
    }
    said.from = 0;
    (out, said)
}

/// What an engine of the default settings and a part renders of events, with compiled parts.
fn engine(part: &Part, events: &[(u32, Kind)], parts: &[&Part], samples: usize) -> Vec<f64> {
    engine_of(std::slice::from_ref(part), events, parts, samples)
}

/// The same of an engine of several parts.
fn engine_of(sounding: &[Part], events: &[(u32, Kind)], parts: &[&Part], samples: usize) -> Vec<f64> {
    let events: Vec<Event> = events.iter().map(|&(offset, kind)| Event::at(offset, kind)).collect();
    engine_along(sounding, &events, parts, samples)
}

/// The same of events that may say over how many samples their numbers go to their new values.
fn engine_along(sounding: &[Part], events: &[Event], parts: &[&Part], samples: usize) -> Vec<f64> {
    let mut engine = Engine::new(&Settings::new(), RATE, sounding).expect("an engine");
    let mut parts: Vec<CompiledPart> = parts
        .iter()
        .map(|part| CompiledPart::new(part, engine.configuration()))
        .collect();
    let (mut left, mut right) = (vec![0.0; samples], vec![0.0; samples]);
    engine.render(events, &mut parts, &mut [&mut left, &mut right]);
    left
}

/// Asserts that two renders are one signal.
#[track_caller]
fn assert_one(given: &[f64], expected: &[f64]) {
    assert_eq!(given.len(), expected.len());
    assert!(expected.iter().any(|x| x.abs() > 0.05), "a signal that is heard");
    for (n, (a, b)) in given.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= BETWEEN, "sample {n}: {a} against {b}");
    }
}

/// Whether two renders are different signals.
fn differ(a: &[f64], b: &[f64]) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > 1e-4)
}

/// A part whose two operators, one modulating the other, both sound for as long as a key is
/// down.
fn pair() -> Part {
    let mut part = Part::initial(true);
    let set = |part: &mut Part, name: &str, value: f64| {
        assert!(part.set_value(PartParameter::of_name(name).expect("a parameter"), value));
    };
    set(&mut part, "voice.op2.output_level", 78.0);
    set(&mut part, "voice.op2.coarse", 2.0);
    set(&mut part, "voice.op1.eg.rate.4", 90.0);
    part
}

/// The kinds of the engine's events for a note.
fn starts(number: u8) -> Kind {
    Kind::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 100.0,
        id: None,
    }
}

#[test]
fn a_host_s_notes_and_values_are_the_engine_s() {
    let part = pair();
    let mut louder = part.clone();
    let level = PartParameter::of_name("voice.op2.output_level").expect("a parameter");
    assert!(louder.set_value(level, 90.25));
    let released = Notes::on(0, key(60));
    let messages = [
        (10, on(60, None)),
        (
            500,
            Message::Set {
                parameter: Parameter::Part(0, level),
                value: 90.25,
            },
        ),
        (
            900,
            Message::Set {
                parameter: named("controller.modulation_wheel"),
                value: 0.7,
            },
        ),
        (
            1200,
            Message::Set {
                parameter: Parameter::MasterTune,
                value: 30.0,
            },
        ),
        (
            1500,
            Message::Set {
                parameter: Parameter::Gain,
                value: 0.75,
            },
        ),
        (
            1700,
            Message::Set {
                parameter: Parameter::A4,
                value: 442.0,
            },
        ),
        (2000, Message::NoteOff(released)),
        (2500, on(64, Some(9))),
        (2600, Message::Choke(of(9))),
    ];
    let events = [
        (10, starts(60)),
        (500, Kind::Values { part: 0, index: 0 }),
        (
            900,
            Kind::Controller {
                to: To::Channel(5),
                controller: Controller::Wheel,
                position: 0.7,
            },
        ),
        (1200, Kind::MasterTune { cents: 30.0 }),
        (1500, Kind::Gain { gain: 0.75 }),
        (1700, Kind::A4 { hz: 442.0 }),
        (2000, Kind::NoteOff { notes: released }),
        (2500, starts(64)),
        (
            2600,
            Kind::Choke {
                notes: Notes::on(0, key(64)),
            },
        ),
    ];
    let expected = engine(&part, &events, &[&louder], 6000);
    for block in [1, 7, 480, 6000] {
        let mut processor = processor(part.clone());
        let (given, said) = render(&mut processor, &messages, 6000, block);
        assert_one(&given, &expected);
        // The host knows what it has set; it is told of the notes' ends, first of the one that
        // was choked.
        assert_eq!((said.set, said.renewed), (Vec::new(), Vec::new()));
        let ended: Vec<_> = said.ended.iter().map(|(_, note)| (note.key.get(), note.id)).collect();
        assert_eq!(ended, [(64, Some(9)), (60, None)]);
        let values = processor.values();
        assert_eq!((values.gain, values.a4_hz), (0.75, 442.0));
        assert_eq!(values.system.master_tune.cents(), 30.0);
        assert_eq!(values.parts[0].value(level), Some(90.25));
        assert_eq!(values.parts[0].controllers.modulation_wheel.get(), 0.7);
    }
}

#[test]
fn an_echo_changes_nothing() {
    let mut part = pair();
    let level = PartParameter::of_name("voice.op2.output_level").expect("a parameter");
    assert!(part.set_value(level, 120.0));
    let mut processor = processor(part.clone());
    let set = |value: f64| {
        let parameter = Parameter::Part(0, level);
        [(0, Message::Set { parameter, value })]
    };
    // The end of the scale, which the host is shown for a value beyond it; and nonsense.
    for value in [99.0, f64::NAN, f64::INFINITY] {
        render(&mut processor, &set(value), 1, 1);
        assert_eq!(processor.values().parts[0], part);
    }
    render(&mut processor, &set(98.0), 1, 1);
    assert_eq!(processor.values().parts[0].value(level), Some(98.0));
    render(&mut processor, &set(99.0), 1, 1);
    assert_eq!(processor.values().parts[0].value(level), Some(99.0));
    // A concert pitch of 0 is none.
    let silent = Message::Set {
        parameter: Parameter::A4,
        value: 0.0,
    };
    render(&mut processor, &[(0, silent)], 1, 1);
    assert_eq!(processor.values().a4_hz, 440.0);
    // One of a part that there is not.
    let beyond = Message::Set {
        parameter: Parameter::Part(7, level),
        value: 1.0,
    };
    render(&mut processor, &[(0, beyond)], 1, 1);
}

/// A part with values of its parameters changed.
fn changed(part: &Part, values: &[(&str, f64)]) -> Part {
    let mut part = part.clone();
    for &(name, value) in values {
        assert!(
            part.set_value(PartParameter::of_name(name).expect("a parameter"), value),
            "{name}"
        );
    }
    part
}

/// A modulation of the first part's.
fn modulate(name: &str, notes: Option<Notes>, amount: f64) -> Message<'static> {
    Message::Modulate {
        parameter: named(name),
        notes,
        amount,
    }
}

const LEVEL: &str = "voice.op2.output_level";
const COARSE: &str = "voice.op2.coarse";

#[test]
fn a_modulation_of_a_part_adds_to_its_value() {
    let part = pair();
    let expected = engine(
        &part,
        &[
            (0, starts(60)),
            (400, Kind::Values { part: 0, index: 0 }),
            (900, Kind::Values { part: 0, index: 1 }),
            (1300, Kind::Values { part: 0, index: 2 }),
        ],
        &[
            &changed(&part, &[(LEVEL, 68.0), (COARSE, 2.5)]),
            &changed(&part, &[(LEVEL, 80.0), (COARSE, 2.5)]),
            &changed(&part, &[(LEVEL, 90.0), (COARSE, 2.0)]),
        ],
        2000,
    );
    let mut processor = processor(part.clone());
    let set = Message::Set {
        parameter: named(LEVEL),
        value: 90.0,
    };
    let messages = [
        (0, on(60, None)),
        (400, modulate(LEVEL, None, -10.0)),
        (400, modulate(COARSE, None, 0.5)),
        (900, set),
        // What is no number is not modulated.
        (1000, modulate("voice.algorithm", None, 31.0)),
        (1000, modulate("part.on", None, -1.0)),
        // Nor by what is none.
        (1000, modulate(LEVEL, None, f64::NAN)),
        (1000, modulate(LEVEL, None, f64::NEG_INFINITY)),
        (1300, modulate(LEVEL, None, 0.0)),
        (1300, modulate(COARSE, None, 0.0)),
    ];
    let (given, _) = render(&mut processor, &messages, 2000, 300);
    assert_one(&given, &expected);
    // The values are those without it, and the controllers' take it as well.
    assert_eq!(processor.values().parts[0], changed(&part, &[(LEVEL, 90.0)]));
    // One amount that goes leaves the others.
    let messages = [
        (0, on(60, None)),
        (400, modulate(LEVEL, None, -10.0)),
        (400, modulate(COARSE, None, 0.5)),
        (900, modulate(COARSE, None, 0.0)),
    ];
    let (given, _) = render(&mut self::processor(part.clone()), &messages, 2000, 300);
    let events = [
        (0, starts(60)),
        (400, Kind::Values { part: 0, index: 0 }),
        (900, Kind::Values { part: 0, index: 1 }),
    ];
    let lower = changed(&part, &[(LEVEL, 68.0)]);
    let both = changed(&lower, &[(COARSE, 2.5)]);
    assert_one(&given, &engine(&part, &events, &[&both, &lower], 2000));
    let wheel = [
        (0, on(60, None)),
        (0, modulate("controller.modulation_wheel", None, 0.6)),
        (0, modulate("controller.bend", None, -0.5)),
    ];
    let (given, _) = render(&mut self::processor(part.clone()), &wheel, 3000, 512);
    let position = |controller| Kind::Controller {
        to: To::Part(0),
        controller,
        position: 0.6,
    };
    let bend = Kind::Bend {
        to: To::Part(0),
        position: -0.5,
    };
    let events = [(0, starts(60)), (0, position(Controller::Wheel)), (0, bend)];
    assert_one(&given, &engine(&part, &events, &[], 3000));
}

#[test]
fn what_belongs_to_no_part_is_modulated_too() {
    let part = pair();
    let modulate = |parameter, amount| Message::Modulate {
        parameter,
        notes: None,
        amount,
    };
    let messages = [
        (0, on(60, None)),
        (400, modulate(Parameter::Gain, 0.25)),
        (700, modulate(Parameter::A4, 5.0)),
        (1000, modulate(Parameter::MasterTune, -20.0)),
        (
            1300,
            Message::Set {
                parameter: Parameter::MasterTune,
                value: 30.0,
            },
        ),
    ];
    let events = [
        (0, starts(60)),
        (400, Kind::Gain { gain: 0.75 }),
        (700, Kind::A4 { hz: 445.0 }),
        (1000, Kind::MasterTune { cents: -20.0 }),
        (1300, Kind::MasterTune { cents: 10.0 }),
    ];
    let mut processor = processor(part.clone());
    let (given, _) = render(&mut processor, &messages, 2000, 250);
    assert_one(&given, &engine(&part, &events, &[], 2000));
    let values = processor.values();
    assert_eq!(
        (values.gain, values.a4_hz, values.system.master_tune.cents()),
        (0.5, 440.0, 30.0)
    );
}

#[test]
fn every_controller_of_a_part_is_the_engine_s() {
    // Each of the four lowers OP2 by as much as its range says.
    let mut assigned = vec![
        ("voice.op2.amplitude_sensitivity", 3.0),
        ("function.portamento_time", 60.0),
        ("function.modulation_wheel.assign.pitch", 0.0),
    ];
    for (range, assign, of) in [
        (
            "function.modulation_wheel.range",
            "function.modulation_wheel.assign.eg_bias",
            99.0,
        ),
        (
            "function.foot_controller.range",
            "function.foot_controller.assign.eg_bias",
            70.0,
        ),
        (
            "function.breath_controller.range",
            "function.breath_controller.assign.eg_bias",
            45.0,
        ),
        ("function.aftertouch.range", "function.aftertouch.assign.eg_bias", 20.0),
    ] {
        assigned.extend([(range, of), (assign, 1.0)]);
    }
    let part = changed(&pair(), &assigned);
    let to = To::Part(1);
    let controller = |controller| Kind::Controller {
        to,
        controller,
        position: 0.6,
    };
    for (name, value, kind) in [
        ("controller.modulation_wheel", 0.6, controller(Controller::Wheel)),
        ("controller.foot_controller", 0.6, controller(Controller::Foot)),
        ("controller.breath_controller", 0.6, controller(Controller::Breath)),
        ("controller.aftertouch", 0.6, controller(Controller::Aftertouch)),
        ("controller.bend", -0.5, Kind::Bend { to, position: -0.5 }),
        ("controller.sustain", 1.0, Kind::Sustain { to, on: true }),
        ("controller.portamento", 1.0, Kind::Portamento { to, on: true }),
        ("controller.volume", 0.6, Kind::PartVolume { to, position: 0.6 }),
        ("controller.expression", 0.4, Kind::Expression { to, position: 0.4 }),
    ] {
        // One of the second part, the first silent.
        let parameter = PartParameter::of_name(name).expect("a parameter");
        let parts = [Part::initial(false), part.clone()];
        let notes = [
            (0, on(60, None)),
            (900, Message::NoteOff(Notes::on(0, key(60)))),
            (900, on(67, None)),
        ];
        let events = [
            (0, starts(60)),
            (
                900,
                Kind::NoteOff {
                    notes: Notes::on(0, key(60)),
                },
            ),
            (900, starts(67)),
        ];
        let plain = engine_of(&parts, &events, &[], 3000);
        for at in [0, 500] {
            let expected = engine_of(&parts, &with(&events, (at, kind)), &[], 3000);
            assert!(differ(&plain, &expected), "{name}");
            let set = Message::Set {
                parameter: Parameter::Part(1, parameter),
                value,
            };
            let mut processor = processor_of(&parts);
            let (given, _) = render(&mut processor, &with(&notes, (at, set)), 3000, 300);
            assert_one(&given, &expected);
        }
        // Where the part has it from the start, the engine is told before the first sample.
        let there = [Part::initial(false), changed(&part, &[(name, value)])];
        let expected = engine_of(&parts, &with(&events, (0, kind)), &[], 3000);
        let (given, _) = render(&mut processor_of(&there), &notes, 3000, 300);
        assert_one(&given, &expected);
    }
}

/// A processor of the default settings and these parts.
fn processor_of(parts: &[Part]) -> Processor {
    Processor::new(&Settings::new(), RATE, values(parts.to_vec()), None).expect("a processor")
}

/// A list with one more, before those of its sample and after those of the samples before.
fn with<T: Copy>(list: &[(u32, T)], one: (u32, T)) -> Vec<(u32, T)> {
    let place = list.partition_point(|&(at, _)| at < one.0);
    [&list[..place], &[one], &list[place..]].concat()
}

#[test]
fn a_modulation_of_a_note_is_the_note_s_alone() {
    let part = pair();
    // One note by itself, modulated from its start: by a message after its own at the sample,
    // and in the place of the part's.
    let lower = changed(&part, &[(LEVEL, 60.0)]);
    let expected = engine(&lower, &[(100, starts(60))], &[], 2000);
    for messages in [
        &[(100, on(60, Some(1))), (100, modulate(LEVEL, Some(of(1)), -18.0))][..],
        &[
            (0, modulate(LEVEL, None, 7.0)),
            (100, on(60, Some(1))),
            (100, modulate(LEVEL, Some(of(1)), -18.0)),
        ],
        &[
            (100, on(60, None)),
            (100, modulate(LEVEL, Some(Notes::on(0, key(60))), -5.0)),
            (100, modulate(LEVEL, Some(Notes::on(0, key(60))), -18.0)),
        ],
    ] {
        let (given, _) = render(&mut processor(part.clone()), messages, 2000, 250);
        assert_one(&given, &expected);
    }
    // Later: as new values of a part that plays the note alone, the other's as it was.
    let alone = |number: u8, at: Option<&Part>| {
        let change = [(700, Kind::Values { part: 0, index: 0 })];
        let events = [&[(0, starts(number))][..], if at.is_some() { &change } else { &[] }].concat();
        let changed: Vec<&Part> = at.into_iter().collect();
        engine(&part, &events, &changed, 2000)
    };
    let both: Vec<f64> = alone(60, Some(&lower))
        .iter()
        .zip(alone(67, None))
        .map(|(a, b)| a + b)
        .collect();
    let messages = [
        (0, on(60, Some(1))),
        (0, on(67, Some(2))),
        (700, modulate(LEVEL, Some(of(1)), -18.0)),
        // A note that does not live, and what no note has of its own.
        (800, modulate(LEVEL, Some(of(3)), 20.0)),
        (800, modulate("function.pitch_bend_range", Some(of(1)), 5.0)),
    ];
    let (given, _) = render(&mut processor(part.clone()), &messages, 2000, 333);
    assert_one(&given, &both);
    // The other of the same key, which their identifiers alone tell apart.
    let layered: Vec<f64> = alone(60, Some(&lower))
        .iter()
        .zip(alone(60, None))
        .map(|(a, b)| a + b)
        .collect();
    let messages = [
        (0, on(60, Some(1))),
        (0, on(60, Some(2))),
        (700, modulate(LEVEL, Some(of(1)), -18.0)),
    ];
    let (given, _) = render(&mut processor(part.clone()), &messages, 2000, 333);
    assert_one(&given, &layered);
    // A new value of the part's reaches a note that is modulated in another of its own.
    let messages = [
        (0, on(60, Some(1))),
        (0, modulate(COARSE, Some(of(1)), 1.0)),
        (
            600,
            Message::Set {
                parameter: named(LEVEL),
                value: 60.0,
            },
        ),
    ];
    let third = changed(&part, &[(COARSE, 3.0)]);
    let expected = engine(
        &third,
        &[(0, starts(60)), (600, Kind::Values { part: 0, index: 0 })],
        &[&changed(&third, &[(LEVEL, 60.0)])],
        2000,
    );
    let (given, _) = render(&mut processor(part), &messages, 2000, 2000);
    assert_one(&given, &expected);
}

#[test]
fn the_places_of_notes_that_have_ended_are_free() {
    // Room for two notes' own things. Each note is modulated and ends before the next.
    let part = pair();
    let settings = settings(&[("expression.notes", Value::Integer(2))]);
    let mut processor = Processor::new(&settings, RATE, values(vec![part.clone()]), None).expect("a processor");
    let lower = changed(&part, &[(LEVEL, 60.0)]);
    let expected = engine(
        &lower,
        &[(0, starts(60)), (900, Kind::NoteOff { notes: Notes::ALL })],
        &[],
        16_000,
    );
    for id in 0..5 {
        let messages = [
            (0, on(60, Some(id))),
            (0, modulate(LEVEL, Some(of(id)), -18.0)),
            (900, Message::NoteOff(of(id))),
        ];
        let (given, said) = render(&mut processor, &messages, 16_000, 1000);
        assert_one(&given, &expected);
        assert_eq!(said.ended.len(), 1);
    }
    // A third at once has nothing of its own, and sounds.
    let messages = [
        (0, on(48, Some(1))),
        (0, on(50, Some(2))),
        (0, on(60, Some(3))),
        (1, Message::Choke(of(1))),
        (1, Message::Choke(of(2))),
        (1, modulate(LEVEL, Some(of(3)), -18.0)),
    ];
    let (given, _) = render(&mut processor, &messages, 3000, 3000);
    let plain = engine(&part, &[(0, starts(60))], &[], 3000);
    for (a, b) in given.iter().zip(&plain).skip(600) {
        assert!((a - b).abs() <= BETWEEN);
    }
    // None at all where the setting gives none.
    let none = self::settings(&[("expression.notes", Value::Integer(0))]);
    let mut processor = Processor::new(&none, RATE, values(vec![part.clone()]), None).expect("a processor");
    let messages = [(0, on(60, Some(3))), (0, modulate(LEVEL, Some(of(3)), -18.0))];
    assert_one(&render(&mut processor, &messages, 3000, 3000).0, &plain);
}

/// An expression of a note's.
fn express(id: u32, expression: Expression, value: f64) -> Message<'static> {
    Message::Expression {
        notes: of(id),
        expression,
        value,
    }
}

/// Messages and the engine's events that do the same.
type Case<'a> = (&'a [(u32, Message<'a>)], &'a [(u32, Kind)]);

#[test]
fn an_expression_is_the_note_s_own() {
    // The foot controller and the breath controller move the pitch and the level.
    let assigned = [
        ("function.foot_controller.range", 99.0),
        ("function.foot_controller.assign.eg_bias", 1.0),
        ("function.breath_controller.range", 50.0),
        ("function.breath_controller.assign.eg_bias", 1.0),
        ("voice.op2.amplitude_sensitivity", 3.0),
    ];
    let part = changed(&pair(), &assigned);
    let own = |controller, position| Kind::NoteController {
        notes: Notes::ALL,
        controller,
        position,
    };
    let cases: [Case<'_>; 4] = [
        // Tuning at the note's sample belongs to its start: a key higher, where no scaling
        // follows the key.
        (
            &[(0, on(60, Some(1))), (0, express(1, Expression::Tuning, 7.0))],
            &[(0, starts(67))],
        ),
        (
            &[(0, on(60, Some(1))), (500, express(1, Expression::Tuning, -2.5))],
            &[
                (0, starts(60)),
                (
                    500,
                    Kind::PerNote {
                        notes: Notes::ALL,
                        keys: -2.5,
                    },
                ),
            ],
        ),
        (
            &[
                (0, on(60, Some(1))),
                (300, express(1, Expression::Brightness, 0.8)),
                (400, express(1, Expression::Volume, 0.25)),
                (500, express(1, Expression::Expression, 0.5)),
                (600, express(1, Expression::Pressure, f64::NAN)),
            ],
            &[
                (0, starts(60)),
                (300, own(Controller::Foot, 0.8)),
                (
                    400,
                    Kind::Volume {
                        notes: Notes::ALL,
                        volume: 0.25,
                    },
                ),
                (500, own(Controller::Breath, 0.5)),
            ],
        ),
        // Another note's changes nothing.
        (
            &[(0, on(60, Some(1))), (300, express(2, Expression::Volume, 0.0))],
            &[(0, starts(60))],
        ),
    ];
    for (messages, events) in cases {
        let (given, _) = render(&mut processor(part.clone()), messages, 3000, 700);
        assert_one(&given, &engine(&part, events, &[], 3000));
    }
}

#[test]
fn an_expression_at_a_note_s_sample_belongs_to_its_start() {
    // OP2's level falls with the key at which the note starts, its tuning with it.
    let part = changed(
        &pair(),
        &[
            ("voice.op2.break_point", 30.0),
            ("voice.op2.right_depth", 60.0),
            ("voice.op2.right_curve", 0.0),
        ],
    );
    let onset = settings(&[("scaling.key", Value::Choice(1))]);
    let play = |messages: &[(u32, Message<'_>)]| {
        let mut processor = Processor::new(&onset, RATE, values(vec![part.clone()]), None).expect("a processor");
        render(&mut processor, messages, 2000, 500).0
    };
    let tuned = |notes: Notes, value: f64| Message::Expression {
        notes,
        expression: Expression::Tuning,
        value,
    };
    let higher = play(&[(100, on(76, Some(1)))]);
    let given = play(&[(100, on(60, Some(1))), (100, tuned(of(1), 16.0))]);
    assert_one(&given, &higher);
    // One that comes a sample later finds the note scaled.
    let later = play(&[(100, on(60, Some(1))), (101, tuned(of(1), 16.0))]);
    assert!(differ(&later, &higher));
    // One of another note's that starts there too, named by its key, is not this one's.
    let two = [
        (100, on(60, None)),
        (100, on(64, None)),
        (100, tuned(Notes::on(0, key(64)), 12.0)),
    ];
    let both: Vec<f64> = play(&[(100, on(60, None))])
        .iter()
        .zip(play(&[(100, on(76, None))]))
        .map(|(a, b)| a + b)
        .collect();
    assert_one(&play(&two), &both);
}

#[test]
fn expressions_of_one_controller_add() {
    let part = changed(
        &pair(),
        &[
            ("function.breath_controller.range", 99.0),
            ("function.breath_controller.assign.eg_bias", 1.0),
            ("voice.op2.amplitude_sensitivity", 3.0),
        ],
    );
    let settings = settings(&[
        ("expression.pressure", Value::Choice(3)),
        ("expression.vibrato", Value::Choice(3)),
        ("expression.brightness", Value::Choice(0)),
    ]);
    let mut processor = Processor::new(&settings, RATE, values(vec![part.clone()]), None).expect("a processor");
    let messages = [
        (0, on(60, Some(1))),
        (300, express(1, Expression::Pressure, 0.25)),
        (400, express(1, Expression::Brightness, 1.0)),
        (500, express(1, Expression::Vibrato, 0.5)),
        (900, express(1, Expression::Pressure, 0.0)),
    ];
    let own = |position| Kind::NoteController {
        notes: Notes::ALL,
        controller: Controller::Breath,
        position,
    };
    let events = [(0, starts(60)), (300, own(0.25)), (500, own(0.75)), (900, own(0.5))];
    let (given, _) = render(&mut processor, &messages, 3000, 64);
    let alone = engine(&part, &events, &[], 3000);
    assert_one(&given, &alone);
    // Another note of the same key, which its identifier tells from the first, has none of it.
    let mut processor = Processor::new(&settings, RATE, values(vec![part.clone()]), None).expect("a processor");
    let two: Vec<_> = [(0, on(60, Some(2)))].into_iter().chain(messages).collect();
    let (given, _) = render(&mut processor, &two, 3000, 64);
    let other = engine(&part, &[(0, starts(60))], &[], 3000);
    let both: Vec<f64> = alone.iter().zip(&other).map(|(a, b)| a + b).collect();
    assert_one(&given, &both);
}

#[test]
fn a_silent_key_keeps_what_comes_to_it() {
    // A mono part: the second key takes the first one's voice, and what comes to the first
    // meanwhile is there once it sounds again.
    let part = changed(&pair(), &[("function.polyphony", 1.0)]);
    let messages = [
        (0, on(60, Some(1))),
        (400, on(64, Some(2))),
        (600, express(1, Expression::Tuning, 3.0)),
        (700, express(1, Expression::Volume, 0.5)),
        (800, modulate(LEVEL, Some(of(1)), -18.0)),
        (1000, Message::NoteOff(of(2))),
    ];
    let mut processor = processor(part.clone());
    let (given, _) = render(&mut processor, &messages, 1000, 100);
    let untouched = [(0, starts(60)), (400, starts(64))];
    assert_one(&given, &engine(&part, &untouched, &[], 1000));
    let (given, _) = render(&mut processor, &[(0, Message::NoteOff(of(2)))], 2000, 100);
    let voice = processor.engine().voice(0, 0).expect("a voice");
    let note = voice.note().expect("a note");
    assert_eq!((note.key, note.per_note), (60.0, 3.0));
    // Its volume, and the patch of its own: OP2 lower.
    let context = processor.engine().context_of(0, 0).expect("a slot");
    let level = |part: &Part| {
        CompiledPart::new(part, processor.engine().configuration())
            .patch
            .operators[1]
            .output_level
    };
    assert_eq!(
        context.patch.operators[1].output_level,
        level(&changed(&part, &[(LEVEL, 60.0)]))
    );
    // Half of a note's, 2 at `output.gain` 1/2.
    let louder = |most: f64, x: &f64| if x.abs() > most { x.abs() } else { most };
    let loudest = given[1500..].iter().fold(0.0, louder);
    assert!((0.4..0.51).contains(&loudest), "{loudest}");
}

#[test]
fn midi_moves_the_parts_and_the_host_is_told() {
    let part = pair();
    let midi = |bytes| Message::Midi { group: 0, bytes };
    let messages = [
        (0, midi([0x93, 60, 100])),
        (300, midi([0xb3, 1, 127])),
        (500, midi([0xe3, 0, 0])),
        (700, midi([0xb3, 101, 0])),
        (700, midi([0xb3, 100, 0])),
        (700, midi([0xb3, 6, 12])),
        (900, midi([0x83, 60, 0])),
    ];
    let twelve = changed(&part, &[("function.pitch_bend_range", 12.0)]);
    let events = [
        (0, starts(60)),
        (
            300,
            Kind::Controller {
                to: To::Part(0),
                controller: Controller::Wheel,
                position: 1.0,
            },
        ),
        (
            500,
            Kind::Bend {
                to: To::Part(0),
                position: -1.0,
            },
        ),
        (700, Kind::Values { part: 0, index: 0 }),
        (900, Kind::NoteOff { notes: Notes::ALL }),
    ];
    let mut processor = processor(part.clone());
    let (given, said) = render(&mut processor, &messages, 4000, 77);
    assert_one(&given, &engine(&part, &events, &[&twelve], 4000));
    let told = [
        (300, "Modulation wheel", 1.0),
        (500, "Bend", -1.0),
        (700, "Pitch bend range", 12.0),
    ];
    assert_eq!(said.set, told.map(|(at, name, value)| (at, name.to_owned(), value)));
    assert_eq!(processor.values().parts[0].function, twelve.function);
    // The same again changes nothing, and nobody is told.
    let (_, said) = render(&mut processor, &[(0, midi([0xb3, 1, 127]))], 10, 10);
    assert_eq!(said.set, []);
}

#[test]
fn a_mode_is_that_of_the_channel_s_own_part() {
    // The first part receives every channel, and has the first for its own; the second the third.
    let mut second = pair();
    second.omni = false;
    assert!(second.set_value(PartParameter::of_name("part.channel").expect("a parameter"), 2.0));
    let mut processor = processor_of(&[pair(), second]);
    let polyphony = PartParameter::of_name("function.polyphony").expect("a parameter");
    let modes = |processor: &Processor| {
        let parts = &processor.values().parts;
        [&parts[0], &parts[1]].map(|part| part.value(polyphony))
    };
    let mono = |channel: u8| Message::Midi {
        group: 0,
        bytes: [0xb0 | channel, 126, 1],
    };
    let (_, said) = render(&mut processor, &[(3, mono(2))], 10, 10);
    assert_eq!(modes(&processor), [Some(0.0), Some(1.0)]);
    assert_eq!(said.set.len(), 1);
    render(&mut processor, &[(3, mono(5))], 10, 10);
    assert_eq!(modes(&processor), [Some(0.0), Some(1.0)]);
    render(&mut processor, &[(3, mono(0))], 10, 10);
    assert_eq!(modes(&processor), [Some(1.0), Some(1.0)]);
}

#[test]
fn a_master_tune_of_a_message_is_the_engine_s_and_the_host_is_told() {
    // The TX7's parameter 64 of its performance: step 127 (MATH §2.4).
    let part = pair();
    let message = [0xf0, 0x43, 0x10, 0x04, 64, 127, 0xf7];
    let mut processor = processor(part.clone());
    let messages = [
        (0, on(60, None)),
        (
            700,
            Message::Sysex {
                group: 0,
                bytes: &message,
            },
        ),
    ];
    let (given, said) = render(&mut processor, &messages, 3000, 300);
    let tuned = Kind::MasterTune { cents: 73.828_125 };
    assert_one(&given, &engine(&part, &[(0, starts(60)), (700, tuned)], &[], 3000));
    assert_eq!(said.set, [(700, Parameter::MasterTune.name(), 73.828_125)]);
    assert_eq!(processor.values().system.master_tune.cents(), 73.828_125);
}

#[test]
fn a_zone_s_note_starts_with_what_its_channel_has() {
    let part = pair();
    let settings = settings(&[("midi.mpe_lower", Value::Integer(4))]);
    let midi = |bytes| Message::Midi { group: 0, bytes };
    let render_zone = |messages: &[(u32, Message<'_>)]| {
        let mut processor = Processor::new(&settings, RATE, values(vec![part.clone()]), None).expect("a processor");
        render(&mut processor, messages, 3000, 256)
    };
    // 48 semitones over 8192 steps: an eighth of the way down is six keys.
    let (given, said) = render_zone(&[(0, midi([0xe2, 0, 0x38])), (100, midi([0x92, 66, 100]))]);
    assert_one(&given, &engine(&part, &[(100, starts(60))], &[], 3000));
    assert_eq!(said.set, []);
    let bent = [
        (100, midi([0x92, 60, 100])),
        (100, midi([0x93, 72, 100])),
        (900, midi([0xe3, 0, 0x38])),
    ];
    let (given, _) = render_zone(&bent);
    let one = engine(&part, &[(100, starts(60))], &[], 3000);
    let per_note = Kind::PerNote {
        notes: Notes::ALL,
        keys: -6.0,
    };
    let other = engine(&part, &[(100, starts(72)), (900, per_note)], &[], 3000);
    let both: Vec<f64> = one.iter().zip(other).map(|(a, b)| a + b).collect();
    assert_one(&given, &both);
}

#[test]
fn a_voice_s_dump_and_a_program_act_at_their_samples() {
    let part = pair();
    let lower = changed(&part, &[(LEVEL, 60.0)]);
    let channel = Channel::new(0).expect("a channel");
    let (dump, _) = syx::write_voice(&lower.patch.voice, channel, Export::default());
    let events = [(0, starts(60)), (800, Kind::Patch { part: 0, index: 0 })];
    let expected = engine(&part, &events, &[&lower], 3000);
    let sysex = Message::Sysex { group: 0, bytes: &dump };
    let mut processor = processor(part.clone());
    let (given, said) = render(&mut processor, &[(0, on(60, None)), (800, sysex)], 3000, 300);
    assert_one(&given, &expected);
    assert_eq!((said.renewed, said.set), (vec![(800, 0)], Vec::new()));
    assert_eq!(
        processor.values().parts[0].value(PartParameter::of_name(LEVEL).expect("a level")),
        Some(60.0)
    );
    // A value set at the same sample goes with the whole patch, whichever comes first.
    let both = changed(&lower, &[(COARSE, 2.5)]);
    let expected_both = engine(&part, &events, &[&both], 3000);
    let set = |value| Message::Set {
        parameter: named(COARSE),
        value,
    };
    let after = [(0, on(60, None)), (800, sysex), (800, set(2.5))];
    let (given, _) = render(&mut self::processor(part.clone()), &after, 3000, 300);
    assert_one(&given, &expected_both);
    let before = [(0, on(60, None)), (800, set(2.5)), (800, sysex)];
    let (given, _) = render(&mut self::processor(part.clone()), &before, 3000, 300);
    assert_one(&given, &expected);
    // The memory's second voice, by a program change of the MIDI channel that the part receives.
    let mut values = values(vec![part.clone()]);
    values.memory = Memory::new(vec![Patch::init(), lower.patch.clone()]);
    let mut processor = Processor::new(&Settings::new(), RATE, values, None).expect("a processor");
    let program = |number| Message::Midi {
        group: 0,
        bytes: [0xc0, number, 0],
    };
    let messages = [(0, on(60, None)), (800, program(1)), (900, program(5))];
    let (given, said) = render(&mut processor, &messages, 3000, 300);
    assert_one(&given, &expected);
    assert_eq!(said.renewed, [(800, 0)]);
}

#[test]
fn a_note_has_the_values_of_its_sample_from_its_start() {
    let part = pair();
    let set = |name, value| Message::Set {
        parameter: named(name),
        value,
    };
    let switch = |on| Message::Set {
        parameter: named("controller.portamento"),
        value: on,
    };
    let midi = Message::Midi {
        group: 0,
        bytes: [0x90, 64, 100],
    };
    // A ratio, a transposition, and the time of a glide that the note would not make without it.
    let (time, transpose) = ("function.portamento_time", "voice.transpose");
    let new = changed(&part, &[(COARSE, 2.5), (transpose, 31.0), (time, 50.0)]);
    let to = To::Part(0);
    let foot = (0, Kind::Portamento { to, on: true });
    let values = (900, Kind::Values { part: 0, index: 0 });
    let played = |events: &[(u32, Kind)], parts: &[&Part]| {
        let events = [&[(0, starts(50)), foot][..], events].concat();
        engine(&part, &events, parts, 3000)
    };
    let given = |messages: &[Message<'static>]| {
        let messages: Vec<(u32, Message<'_>)> = [(0, on(50, None)), (0, switch(1.0))]
            .into_iter()
            .chain(messages.iter().map(|&message| (900, message)))
            .collect();
        render(&mut processor(part.clone()), &messages, 3000, 300).0
    };
    let [a, b, c] = [set(COARSE, 2.5), set(transpose, 31.0), set(time, 50.0)];
    let expected = played(&[values, (900, starts(64))], &[&new]);
    for messages in [
        vec![a, b, c, on(64, None)],
        vec![on(64, None), a, b, c],
        vec![a, on(64, None), b, c],
        vec![b, midi, c, a],
        vec![on(64, Some(7)), modulate(COARSE, None, 0.5), b, c],
        // As a host has them that gives values from 0 to 1.
        vec![
            on(64, None),
            along(COARSE, 2.5, None),
            along(transpose, 31.0, None),
            along(time, 50.0, None),
        ],
    ] {
        assert_one(&given(&messages), &expected);
    }
    // Two notes, one of which is released where the other starts.
    let released = Kind::NoteOff {
        notes: Notes::on(0, key(50)),
    };
    let expected = played(
        &[values, (900, released), (900, starts(64)), (900, starts(67))],
        &[&new],
    );
    let off = Message::NoteOff(Notes::on(0, key(50)));
    let two = [off, set(COARSE, 9.0), on(64, None), b, on(67, None), c, a];
    assert_one(&given(&two), &expected);
    // A pedal keeps its place among the notes, before which the values come all the same.
    let pedal = |on| Kind::Sustain { to, on };
    let expected = played(
        &[values, (900, released), (900, pedal(true)), (900, starts(64))],
        &[&new],
    );
    let pressed = set("controller.sustain", 1.0);
    assert_one(&given(&[off, pressed, on(64, None), a, b, c]), &expected);
    // Nor does a mode of MIDI's that releases the notes keep them from it, here with the pedal down.
    let mode = Message::Moved {
        channel: 0,
        moved: Moved::Controller(123),
        position: 1.0,
        over: None,
    };
    let expected = played(&[(900, pedal(true)), values, (900, starts(64))], &[&new]);
    assert_one(&given(&[pressed, on(64, None), mode, a, b, c]), &expected);
    // What a message changes comes in its turn, and what the host sets after it with it.
    let channel = Channel::new(0).expect("a channel");
    let lower = changed(&part, &[(LEVEL, 60.0)]);
    let (dump, _) = syx::write_voice(&lower.patch.voice, channel, Export::default());
    let dump: &'static [u8] = dump.leak();
    let sysex = Message::Sysex { group: 0, bytes: dump };
    let both = changed(&lower, &[(COARSE, 2.5)]);
    let patch = (900, Kind::Patch { part: 0, index: 0 });
    let expected = played(&[(900, starts(64)), patch], &[&both]);
    assert_one(&given(&[on(64, None), sysex, a]), &expected);
}

/// A normalized value of the first part's, to which a number goes over so many samples.
fn along(name: &str, value: f64, over: impl Into<Option<f64>>) -> Message<'static> {
    let parameter = named(name);
    Message::Normalized {
        parameter,
        value: parameter.normalized(value),
        over: over.into(),
    }
}

/// A message whose value is a normalized one, as a format has it whose values are of 32 bits.
fn narrowed(message: Message<'static>) -> Message<'static> {
    match message {
        Message::Normalized { parameter, value, over } => Message::Narrowed {
            parameter,
            value: parameter.plain(value),
            over,
        },
        _ => message,
    }
}

#[test]
fn a_host_s_lines_are_the_engine_s() {
    // Of one part's numbers those that go there over as many samples do so together, and those that
    // go over others by an event of their own, as what takes steps does, and the values that come
    // without a line; and what belongs to no part, or tells where a controller stands, has its own.
    let part = pair();
    let one = changed(&part, &[(LEVEL, 60.0), (COARSE, 2.5)]);
    let two = changed(&one, &[("voice.op1.output_level", 80.0)]);
    let three = changed(&two, &[("voice.algorithm", 5.0), ("voice.op1.fine", 3.0)]);
    let wider = changed(&three, &[("function.pitch_bend_range", 12.0)]);
    let four = changed(&wider, &[(COARSE, 1.0)]);
    let along_of = |parameter: Parameter, value, over| Message::Normalized {
        parameter,
        value: parameter.normalized(value),
        over: Some(over),
    };
    let moved = |moved, position, over| Message::Moved {
        channel: 0,
        moved,
        position,
        over: Some(over),
    };
    let messages = [
        (0, on(60, None)),
        (400, along(LEVEL, 60.0, 1300.0)),
        (400, along(COARSE, 2.5, 1300.0)),
        (400, along("voice.op1.output_level", 80.0, 40.5)),
        // What takes steps is there at once, whatever a host says of a line.
        (400, along("voice.algorithm", 5.0, 40.5)),
        (400, along("voice.op1.fine", 3.0, None)),
        (900, along("controller.modulation_wheel", 0.75, 600.0)),
        (900, along_of(Parameter::Gain, 0.75, 700.0)),
        (900, along_of(Parameter::MasterTune, 30.0, 800.0)),
        (1000, along_of(Parameter::A4, 442.0, 900.0)),
        // Nor has a number a line that several messages make up.
        (1600, moved(Moved::Controller(101), 0.0, 333.0)),
        (1600, moved(Moved::Controller(100), 0.0, 333.0)),
        (1690, moved(Moved::Controller(6), 12.0 / 127.0, 333.0)),
        (1700, along(COARSE, 1.0, 1.0)),
        (1800, moved(Moved::Bend, 0.75, 250.0)),
        (1800, moved(Moved::Controller(1), 0.25, 333.0)),
        (1800, moved(Moved::Controller(64), 1.0, 333.0)),
        (1900, Message::NoteOff(Notes::ALL)),
        (2500, moved(Moved::Controller(7), 0.5, 200.0)),
        // Another way before the first is at its end.
        (2800, moved(Moved::Controller(1), 0.625, 400.0)),
        (3000, moved(Moved::Controller(1), 0.125, 300.0)),
    ];
    let to = To::Part(0);
    let wheel = |position| Kind::Controller {
        to,
        controller: Controller::Wheel,
        position,
    };
    let values = |index| Kind::Values { part: 0, index };
    let event = |offset, kind, over: f64| Event {
        over: Some(over),
        ..Event::at(offset, kind)
    };
    let events = [
        Event::at(0, starts(60)),
        event(400, values(0), 1300.0),
        event(400, values(1), 40.5),
        Event::at(400, values(2)),
        event(900, wheel(0.75), 600.0),
        event(900, Kind::Gain { gain: 0.75 }, 700.0),
        event(900, Kind::MasterTune { cents: 30.0 }, 800.0),
        event(1000, Kind::A4 { hz: 442.0 }, 900.0),
        Event::at(1690, values(3)),
        event(1700, values(4), 1.0),
        event(1800, Kind::Bend { to, position: 0.5 }, 250.0),
        event(1800, wheel(0.25), 333.0),
        Event::at(1800, Kind::Sustain { to, on: true }),
        Event::at(1900, Kind::NoteOff { notes: Notes::ALL }),
        event(2500, Kind::PartVolume { to, position: 0.5 }, 200.0),
        event(2800, wheel(0.625), 400.0),
        event(3000, wheel(0.125), 300.0),
    ];
    let parts = [&one, &two, &three, &wider, &four];
    let expected = engine_along(std::slice::from_ref(&part), &events, &parts, 4000);
    let narrow = messages.map(|(at, message)| (at, narrowed(message)));
    for (messages, block) in [(messages, 1), (narrow, 7), (messages, 480), (narrow, 4000)] {
        let mut processor = processor(part.clone());
        let (given, said) = render(&mut processor, &messages, 4000, block);
        assert_one(&given, &expected);
        // Of what MIDI's messages set the host is told, where it is reached, and of nothing that is not.
        let set = said.set.iter().map(|(at, name, value)| (*at, name.as_str(), *value));
        assert_eq!(
            set.collect::<Vec<_>>(),
            [
                (1690, "Pitch bend range", 12.0),
                (1800, "Sustain", 1.0),
                (2050, "Bend", 0.5),
                (2133, "Modulation wheel", 0.25),
                (2700, "Volume", 0.5),
                (3300, "Modulation wheel", 0.125),
            ]
        );
        assert_eq!(processor.values().parts[0].patch, four.patch);
    }
    // As lines they are something else than as new values.
    let at_once = events.map(|event| Event { over: None, ..event });
    assert!(differ(
        &expected,
        &engine_along(std::slice::from_ref(&part), &at_once, &parts, 4000)
    ));
}

#[test]
fn a_line_goes_from_the_values_of_its_sample() {
    // A patch that comes at the sample is there before a line that starts there, which goes from
    // its value; and a note there starts where the lines are, wherever the host has it among them.
    let part = pair();
    let channel = Channel::new(0).expect("a channel");
    let other = changed(&part, &[(LEVEL, 50.0), (COARSE, 3.0)]);
    let (dump, _) = syx::write_voice(&other.patch.voice, channel, Export::default());
    let sysex = Message::Sysex { group: 0, bytes: &dump };
    let louder = changed(&other, &[(LEVEL, 90.0)]);
    let higher = changed(&louder, &[(COARSE, 4.0)]);
    let values = |index, over: f64| Event {
        over: Some(over),
        ..Event::at(700, Kind::Values { part: 0, index })
    };
    let patch = Event::at(700, Kind::Patch { part: 0, index: 0 });
    let events = [
        Event::at(0, starts(60)),
        patch,
        values(1, 900.0),
        values(2, 500.0),
        Event::at(700, starts(67)),
    ];
    let parts = [&other, &louder, &higher];
    let expected = engine_along(std::slice::from_ref(&part), &events, &parts, 3000);
    // And a value that comes with the patch without a line is there at once, whatever line went
    // before it.
    let early = [(0, on(60, None)), (100, along("voice.op1.fine", 1.0, 200.0))];
    let merged = [early[0], early[1], (700, sysex), (700, along(LEVEL, 90.0, None))];
    let finer = changed(&part, &[("voice.op1.fine", 1.0)]);
    let line = Event {
        over: Some(200.0),
        ..Event::at(100, Kind::Values { part: 0, index: 0 })
    };
    let patch = Event::at(700, Kind::Patch { part: 0, index: 1 });
    let at_once = [Event::at(0, starts(60)), line, patch];
    let at_once = engine_along(std::slice::from_ref(&part), &at_once, &[&finer, &louder], 3000);
    let (given, _) = render(&mut processor(part.clone()), &merged, 3000, 100);
    assert_one(&given, &at_once);
    let lines = [along(LEVEL, 90.0, 900.0), along(COARSE, 4.0, 500.0)];
    let later = [
        vec![sysex, lines[0], lines[1], on(67, None)],
        vec![sysex, lines[0], on(67, None), lines[1]],
    ];
    for later in later {
        let messages: Vec<_> = [(0, on(60, None))]
            .into_iter()
            .chain(later.into_iter().map(|message| (700, message)))
            .collect();
        for block in [100, 3000] {
            let (given, _) = render(&mut processor(part.clone()), &messages, 3000, block);
            assert_one(&given, &expected);
        }
    }
}

#[test]
fn a_note_s_tuning_adds_to_its_own_pitch() {
    let part = pair();
    let tuned = |tuning| Message::NoteOn {
        channel: 0,
        key: key(60),
        velocity: 100.0,
        id: Some(4),
        tuning,
    };
    let bent = |value| express(4, Expression::Tuning, value);
    // From its start, and with what an expression says then and later.
    for (first, second) in [
        (vec![(0, tuned(0.37))], vec![(0, tuned(0.0)), (0, bent(0.37))]),
        (
            vec![(0, tuned(-0.5)), (0, bent(2.0)), (900, bent(3.0))],
            vec![(0, tuned(0.0)), (0, bent(1.5)), (900, bent(2.5))],
        ),
        (vec![(0, tuned(f64::NAN))], vec![(0, tuned(0.0))]),
    ] {
        let [given, expected] =
            [first, second].map(|messages| render(&mut processor(part.clone()), &messages, 2500, 500).0);
        assert_one(&given, &expected);
    }
    // It is that note's alone.
    let next = Message::Midi {
        group: 0,
        bytes: [0x90, 60, 100],
    };
    let later = [(0, tuned(5.0)), (10, Message::Choke(of(4))), (800, next)];
    let expected = [(0, tuned(0.0)), (10, Message::Choke(of(4))), (800, next)];
    let [given, expected] =
        [later, expected].map(|messages| render(&mut processor(part.clone()), &messages, 3000, 500).0);
    assert_one(&given[1200..], &expected[1200..]);
}

#[test]
fn a_dump_is_read_as_the_settings_say() {
    // OP1's output level beyond its scale; and a checksum that is not the data's.
    let level = PartParameter::of_name("voice.op1.output_level").expect("a parameter");
    let part = changed(&pair(), &[("voice.op1.output_level", 120.0)]);
    let channel = Channel::new(0).expect("a channel");
    let (dump, _) = syx::write_voice(&part.patch.voice, channel, Export::default());
    let mut bad = dump.clone();
    let checksum = bad.len() - 2;
    bad[checksum] ^= 1;
    for (name, value, bytes, expected) in [
        ("syx.accept_bad_checksum", Value::Switch(true), &bad, 120.0),
        ("syx.accept_bad_checksum", Value::Switch(false), &bad, 99.0),
        ("syx.accept_bad_checksum", Value::Switch(false), &dump, 120.0),
        // `clamp`, which takes the scale's end, `reject` and `keep`.
        ("syx.out_of_range", Value::Choice(0), &dump, 99.0),
        ("syx.out_of_range", Value::Choice(1), &dump, 98.0),
        ("syx.out_of_range", Value::Choice(2), &dump, 120.0),
    ] {
        // What the part has before: 99, or 98 where the dump may give it 99.
        let before = if name == "syx.out_of_range" { 98.0 } else { 99.0 };
        let before = changed(&pair(), &[("voice.op1.output_level", before)]);
        let settings = settings(&[(name, value)]);
        let mut processor = Processor::new(&settings, RATE, values(vec![before]), None).expect("a processor");
        render(&mut processor, &[(0, Message::Sysex { group: 0, bytes })], 1, 1);
        let given = processor.values().parts[0].value(level);
        assert_eq!(given, Some(expected), "{name}, {value:?}");
    }
}

#[test]
fn a_processor_starts_where_its_values_are() {
    // An output gain and an A4 other than the settings', and more parts than theirs.
    let part = pair();
    let mut other = values(vec![part.clone(), Part::initial(false), Part::initial(true)]);
    (other.gain, other.a4_hz) = (0.125, 466.0);
    let mut processor = Processor::new(&Settings::new(), RATE, other.clone(), None).expect("a processor");
    assert_eq!(processor.values().parts, other.parts[..2]);
    // No sample is on its way from the settings' gain, 1/2.
    let (given, _) = render(&mut processor, &[(0, on(60, None))], 3000, 300);
    let events = [(0, Kind::A4 { hz: 466.0 }), (0, starts(60))];
    let louder = engine(&part, &events, &[], 3000);
    let expected: Vec<f64> = louder.iter().map(|x| x / 4.0).collect();
    assert_one(&given, &expected);
}

#[test]
fn a_message_beyond_its_block_acts_where_the_next_begins() {
    let part = pair();
    let mut processor = processor(part.clone());
    let bend = Message::Set {
        parameter: named("controller.bend"),
        value: 1.0,
    };
    // And so does one of a sample within the block that comes after it.
    let messages = [(1000, on(60, None)), (50, bend)];
    let (mut left, mut right) = (vec![0.0; 100], vec![0.0; 100]);
    processor.process(&messages.as_slice(), &mut Said::default(), &mut [&mut left, &mut right]);
    let (rest, _) = render(&mut processor, &[], 2900, 2900);
    let bend = Kind::Bend {
        to: To::Part(0),
        position: 1.0,
    };
    let expected = engine(&part, &[(100, starts(60)), (100, bend)], &[], 3000);
    assert_one(&[left, rest].concat(), &expected);
}

#[test]
fn what_comes_without_samples_acts_where_the_next_block_begins() {
    let part = pair();
    let lower = changed(&part, &[(LEVEL, 60.0), ("controller.bend", 1.0)]);
    let set = |name: &str, value| Message::Set {
        parameter: named(name),
        value,
    };
    let messages = [
        (0, set(LEVEL, 60.0)),
        (0, set("controller.bend", 1.0)),
        (0, on(40, None)),
    ];
    let bend = |position| Kind::Bend {
        to: To::Part(0),
        position,
    };
    let events = [(0, bend(1.0)), (0, starts(40)), (0, starts(60))];
    let expected = engine(&lower, &events, &[], 2000);
    // With an output's channels or without them.
    for channels in [2, 0] {
        let mut processor = processor(part.clone());
        let none: &mut [&mut [f64]] = &mut [&mut [], &mut []];
        processor.process(&messages.as_slice(), &mut Said::default(), &mut none[..channels]);
        assert_eq!(processor.values().parts[0], lower);
        let (given, _) = render(&mut processor, &[(0, on(60, None))], 2000, 2000);
        assert_one(&given, &expected);
    }
    let mut said = Said::default();
    // So are those of a part that sounds, and what modulates it, however many messages there
    // are.
    let mut processor = processor(part.clone());
    let (first, _) = render(&mut processor, &[(0, on(60, None))], 500, 500);
    let mut messages: Vec<(u32, Message<'_>)> = (0..5000)
        .map(|n| (0, set("controller.bend", if n % 2 == 0 { 1.0 } else { -1.0 })))
        .collect();
    messages.push((0, modulate("controller.bend", None, 0.5)));
    messages.push((0, modulate(LEVEL, None, -18.0)));
    processor.process(&messages.as_slice(), &mut said, &mut [&mut [], &mut []]);
    let (second, _) = render(&mut processor, &[], 1500, 1500);
    let events = [
        (0, starts(60)),
        (500, bend(-0.5)),
        (500, Kind::Values { part: 0, index: 0 }),
    ];
    let expected = engine(&part, &events, &[&changed(&part, &[(LEVEL, 60.0)])], 2000);
    assert_one(&[first, second].concat(), &expected);
}

/// What comes without samples goes to its new value in a line, where it takes one, whose samples
/// are still to come: until it is there the processor is not quiet, so that a note that comes later
/// finds nothing on its way. What changes nothing leaves one that is quiet so.
#[test]
fn what_comes_without_samples_is_there_before_the_next_note() {
    let part = pair();
    let mut processor = processor(part.clone());
    let end = [(0, on(60, None)), (100, Message::Choke(Notes::ALL))];
    // Told of where everything stands with the first call.
    assert!(!processor.quiet());
    processor.process(&&[][..], &mut Said::default(), &mut []);
    assert!(processor.quiet());
    render(&mut processor, &end, 1024, 1024);
    assert!(processor.quiet());
    let bend = |value| Message::Set {
        parameter: named("controller.bend"),
        value,
    };
    let level = |value| Message::Set {
        parameter: named(LEVEL),
        value,
    };
    let gain = |value| Message::Set {
        parameter: Parameter::Gain,
        value,
    };
    let modulated = modulate("controller.bend", None, 0.5);
    // A line's samples, and those to the end of the quantum of 16 in which it ends, to which the
    // engine is awake after any event that changes something.
    let line = 480..=496;
    for (message, samples) in [
        (None, 0..=0),
        (Some(bend(0.0)), 0..=0),
        (Some(bend(1.0)), line.clone()),
        (Some(bend(1.0)), 0..=0),
        (Some(modulated), line),
        (Some(modulated), 0..=0),
        // Which take no line where nothing sounds.
        (Some(level(50.0)), 0..=16),
        (Some(level(50.0)), 0..=0),
        (Some(gain(0.25)), 0..=16),
        (Some(gain(0.25)), 0..=0),
    ] {
        let messages: Vec<(u32, Message<'_>)> = message.into_iter().map(|message| (0, message)).collect();
        processor.process(&messages.as_slice(), &mut Said::default(), &mut []);
        let mut gone = 0;
        while !processor.quiet() {
            assert!(gone < 1000, "{message:?}");
            render(&mut processor, &[], 1, 1);
            gone += 1;
        }
        assert!(samples.contains(&gone), "{message:?}: {gone} samples");
    }
    // The next note is that of a processor whose values were so from the first.
    let note = [(0, on(60, None))];
    let (given, _) = render(&mut processor, &note, 1000, 1000);
    let events = [
        (
            0,
            Kind::Bend {
                to: To::Part(0),
                // Its own and what modulates it.
                position: 1.5,
            },
        ),
        (0, Kind::Gain { gain: 0.25 }),
        (1000, starts(60)),
    ];
    let expected = engine(&changed(&part, &[(LEVEL, 50.0)]), &events, &[], 2000);
    assert!(expected[1300..].iter().any(|value| value.abs() > 0.01));
    assert_one(&given, &expected[1000..]);
}

#[test]
fn a_reset_forgets_all_but_the_values() {
    // Room for one note's own things.
    let part = pair();
    let one = settings(&[("expression.notes", Value::Integer(1))]);
    let mut processor = Processor::new(&one, RATE, values(vec![part.clone()]), None).expect("a processor");
    let midi = |bytes| Message::Midi { group: 0, bytes };
    // The DX7II's dump of a supplement, whose values and checksum are all 0.
    let supplement = [&[0xf0, 0x43, 0, 5, 0, 49][..], &[0; 50], &[0xf7]].concat();
    let sysex = |bytes| Message::Sysex { group: 0, bytes };
    let messages = [
        (0, on(60, Some(1))),
        (5, modulate(LEVEL, Some(of(1)), -5.0)),
        (10, midi([0xb0, 1, 64])),
        (20, midi([0xb0, 101, 0])),
        (20, midi([0xb0, 100, 0])),
        (
            30,
            Message::Set {
                parameter: Parameter::MasterTune,
                value: 40.0,
            },
        ),
        (40, sysex(&supplement)),
    ];
    render(&mut processor, &messages, 500, 100);
    processor.reset();
    let values = processor.values().clone();
    assert!(values.parts[0].controllers.modulation_wheel.get() > 0.5);
    assert!(values.parts[0].patch.supplement.is_some());
    let mut fresh = Processor::new(&one, RATE, values, None).expect("a processor");
    let (voice, _) = syx::write_voice(
        &part.patch.voice,
        Channel::new(0).expect("a channel"),
        Export::default(),
    );
    let messages = [
        (0, on(62, Some(2))),
        (100, modulate(LEVEL, Some(of(2)), -18.0)),
        // No registered parameter is selected any more.
        (200, midi([0xb0, 6, 12])),
        (300, midi([0xe0, 0, 0])),
        // A voice that comes without a supplement has none.
        (400, sysex(&voice)),
    ];
    let (given, said) = render(&mut processor, &messages, 4000, 400);
    let (expected, told) = render(&mut fresh, &messages, 4000, 400);
    assert_one(&given, &expected);
    assert_eq!(said, told);
    assert_eq!(said.ended, []);
    assert_eq!(processor.values().parts, fresh.values().parts);
    assert!(processor.values().parts[0].patch.supplement.is_none());
}

#[test]
fn a_tuning_comes_with_the_first_sample() {
    // An octave below 12-TET by its files, whatever A4 it was made with.
    let part = pair();
    let lower = parse_kbm(b"0\n0\n127\n60\n69\n220.0\n0\n").expect("a mapping");
    let lower = Tuning::scala(None, Some(&lower), 500.0);
    let mut processor =
        Processor::new(&Settings::new(), RATE, values(vec![part.clone()]), Some(lower)).expect("a processor");
    let (given, _) = render(&mut processor, &[(0, on(60, None))], 2000, 200);
    let equal = engine(&part, &[(0, starts(60))], &[], 2000);
    let octave = Kind::MasterTune { cents: -1200.0 };
    assert_one(&given, &engine(&part, &[(0, octave), (0, starts(60))], &[], 2000));
    assert!(differ(&given, &equal));
    // A reset keeps it, and so do new values that come without one; another takes its place.
    processor.reset();
    let (again, _) = render(&mut processor, &[(0, on(60, None))], 2000, 200);
    assert_one(&again, &given);
    let mut others = processor.values().clone();
    for (tuning, expected) in [(None, &given), (Some(Tuning::equal(500.0)), &equal)] {
        assert!(processor.exchange(&mut others, tuning));
        processor.reset();
        let (other, _) = render(&mut processor, &[(0, on(60, None))], 2000, 200);
        assert_one(&other, expected);
    }
}

#[test]
fn other_values_sound_from_the_next_sample_on() {
    // A louder part, with its wheel up, its pedal down and another master tune, in the place of
    // one that plays, whose note goes on; the values that it had come back.
    let part = pair();
    let mut other = pair();
    other.patch.voice.operators[0].output_level = Level::new(80.0).expect("a level");
    other.controllers.modulation_wheel = Position::new(0.7).expect("a position");
    other.controllers.sustain = true;
    let mut sounding = values(vec![part.clone()]);
    sounding.system.master_tune = MasterTune::new(30.0).expect("a tune");
    let mut given = values(vec![other.clone()]);
    given.system.master_tune = MasterTune::new(-20.0).expect("a tune");
    let expected = given.clone();
    let mut processor = Processor::new(
        &settings(&[("part.count", Value::Integer(1))]),
        RATE,
        sounding.clone(),
        None,
    )
    .expect("a processor");
    let changes = processor.changes();
    let (first, _) = render(&mut processor, &[(0, on(60, None))], 500, 100);
    assert!(processor.exchange(&mut given, None));
    assert_eq!((&given, &processor.values().parts), (&sounding, &expected.parts));
    assert_ne!(processor.changes(), changes);
    let released = Message::NoteOff(Notes::on(0, key(60)));
    let (second, _) = render(&mut processor, &[(100, released)], 1500, 100);
    let to = To::Part(0);
    let events = [
        (0, Kind::MasterTune { cents: 30.0 }),
        (0, starts(60)),
        (500, Kind::Patch { part: 0, index: 0 }),
        (
            500,
            Kind::Controller {
                to,
                controller: Controller::Wheel,
                position: 0.7,
            },
        ),
        (500, Kind::Sustain { to, on: true }),
        (500, Kind::MasterTune { cents: -20.0 }),
        (
            600,
            Kind::NoteOff {
                notes: Notes::on(0, key(60)),
            },
        ),
    ];
    let whole = engine(&part, &events, &[&other], 2000);
    assert_one(&[first, second].concat(), &whole);
    // Others of another count of parts are not taken.
    let before = processor.values().clone();
    assert!(!processor.exchange(&mut values(vec![Part::initial(true); 2]), None));
    assert_eq!(*processor.values(), before);
}

#[test]
fn other_values_come_without_the_line_before_them() {
    // The parts of a state stand where their controllers do, to which the notes go in Keptone's own
    // time, though a host's line of a second was the last thing that came.
    let part = pair();
    let moved = changed(&part, &[("controller.bend", 1.0)]);
    let mut processor = processor(part.clone());
    let line = along("controller.breath_controller", 0.5, RATE);
    // One of a controller of MIDI's as well, at whose end the host would be told where that stands.
    let foot = Message::Moved {
        channel: 0,
        moved: Moved::Controller(4),
        position: 0.75,
        over: Some(1500.0),
    };
    let messages = [(0, on(60, None)), (500, line), (600, foot)];
    let (first, _) = render(&mut processor, &messages, 1000, 1000);
    let mut others = processor.values().clone();
    others.parts[0] = moved;
    assert!(processor.exchange(&mut others, None));
    let (rest, said) = render(&mut processor, &[], 3000, 3000);
    assert_eq!(said.set, []);
    let bend = Kind::Bend {
        to: To::Part(0),
        position: 1.0,
    };
    let expected = engine(&part, &[(0, starts(60)), (1000, bend)], &[], 4000);
    assert_one(&[first, rest].concat(), &expected);
}

#[test]
fn what_the_engine_refuses_is_refused() {
    let refused = Processor::new(
        &settings(&[("tuning.source", Value::Choice(2))]),
        RATE,
        values(vec![Part::initial(true)]),
        None,
    );
    assert!(matches!(
        refused,
        Err(Refusal::Setting {
            name: "tuning.source",
            ..
        })
    ));
    let refused = Processor::new(&Settings::new(), f64::NAN, values(vec![Part::initial(true)]), None);
    assert!(matches!(refused, Err(Refusal::HostRate(_))));
    // As many parts as `part.count` says, the first on.
    let processor =
        Processor::new(&Settings::new(), RATE, values(vec![Part::initial(true)]), None).expect("a processor");
    let on: Vec<bool> = processor.values().parts.iter().map(|part| part.on).collect();
    assert_eq!(on, [true, false]);
    assert_eq!(processor.values().parts[0].patch.voice, Voice::init());
}

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: u32) -> u32 {
        u32::try_from(self.next() % u64::from(count)).expect("below 32 bits")
    }

    fn byte(&mut self, count: u32) -> u8 {
        u8::try_from(self.below(count)).expect("below a byte")
    }

    /// From one number to another.
    fn within(&mut self, (least, most): (f64, f64)) -> f64 {
        f64::from(self.below(1 << 20)) / 1_048_575.0 * (most - least) + least
    }
}

/// The notes that a drawn message names: of an identifier, of a key, of a channel, or all.
fn drawn_notes(random: &mut Random) -> Notes {
    match random.below(8) {
        0..=3 => of(random.below(6)),
        4 | 5 => Notes::on(random.byte(2), key(48 + 5 * random.byte(5))),
        6 => Notes {
            channel: Some(random.byte(2)),
            ..Notes::ALL
        },
        _ => Notes::ALL,
    }
}

/// A drawn packet of MIDI 2.0's: a message of a channel, most often one of a key's own, or a
/// change of a voice's parameter in a system-exclusive one, now and then without its end.
fn drawn_packet(random: &mut Random) -> [u32; 4] {
    let key = 48 + 5 * random.byte(5);
    let data = match random.below(4) {
        0 => 0,
        1 => u32::MAX,
        _ => random.below(u32::MAX),
    };
    let (status, index, last) = match random.below(14) {
        0..=3 => (0x90, key, [0, 3][usize::from(random.byte(2))]),
        4 | 5 => (0x80, key, 0),
        6 => (0x60, key, 0),
        7 => (0xa0, key, 0),
        8 => (0xf0, key, random.byte(4)),
        9 => (0xb0, random.byte(128), 0),
        10 => (0x20, 0, [0, 6, 7][usize::from(random.byte(3))]),
        11 => {
            let role = [0, 0, 1][usize::from(random.byte(3))];
            let head = u32::from_be_bytes([0x30, role << 4 | 5, 0x43, 0x10]);
            let bytes = [0, random.byte(128), random.byte(100), 0];
            return [head, u32::from_be_bytes(bytes), 0, 0];
        }
        _ => (0x00, key, [1, 2, 3, 7, 11, 74, 77][usize::from(random.byte(7))]),
    };
    let head = u32::from_be_bytes([0x40, status | random.byte(2), index, last]);
    // Two members of a zone at the most, so that a channel is left without one.
    let data = if status == 0x20 && last == 6 {
        (data % 3) << 25
    } else {
        data
    };
    [head, data, 0, 0]
}

/// A drawn message of a format whose values all lie from 0 to 1 and may come in lines.
fn drawn_normalized(random: &mut Random, parameter: Parameter) -> Message<'static> {
    let samples = random.within((1.0, 900.0)).round();
    let over = (random.below(3) > 0).then_some(samples);
    let position = random.within((0.0, 1.0));
    match random.below(8) {
        0..=4 => Message::Normalized {
            parameter,
            value: position,
            over,
        },
        5 | 6 => Message::Moved {
            channel: random.byte(2),
            moved: match random.below(8) {
                0 => Moved::Pressure,
                1 => Moved::Bend,
                2..=4 => Moved::Controller([1, 2, 4, 5, 7, 11, 64, 74][usize::from(random.byte(8))]),
                _ => Moved::Controller(random.byte(128)),
            },
            position,
            over,
        },
        _ => Message::Program {
            channel: random.byte(2),
            program: random.byte(40),
        },
    }
}

/// A drawn message, `dumps` the system-exclusive ones.
fn drawn<'a>(random: &mut Random, dumps: &'a [Vec<u8>]) -> Message<'a> {
    let parameter = loop {
        let parameter = Parameter::at(usize::try_from(random.below(500)).expect("a place"), Extent::new(2, 6));
        // No feedback, whose loops make more of a rounding than can be bounded here.
        let feeds = |parameter: &Parameter| parameter.name().ends_with("Feedback");
        if let Some(parameter) = parameter.filter(|parameter| !feeds(parameter)) {
            break parameter;
        }
    };
    let (least, most) = parameter.range();
    match random.below(30) {
        24.. => drawn_normalized(random, parameter),
        20.. => Message::Packet(drawn_packet(random)),
        0..=5 => Message::NoteOn {
            channel: random.byte(2),
            key: key(48 + 5 * random.byte(5)),
            velocity: random.within((1.0, 127.0)),
            id: Some(random.below(6)).filter(|id| *id > 0),
            tuning: if random.below(4) == 0 {
                random.within((-1.0, 1.0))
            } else {
                0.0
            },
        },
        6..=8 => Message::NoteOff(drawn_notes(random)),
        9 => Message::Choke(drawn_notes(random)),
        10 | 11 => {
            let expressions = [
                Expression::Pressure,
                Expression::Brightness,
                Expression::Vibrato,
                Expression::Expression,
                Expression::Tuning,
                Expression::Volume,
            ];
            Message::Expression {
                notes: drawn_notes(random),
                expression: expressions[usize::from(random.byte(6))],
                value: random.within((0.0, 1.0)),
            }
        }
        12..=14 => Message::Set {
            parameter,
            value: random.within((least, most)),
        },
        15 => Message::Modulate {
            parameter,
            notes: None,
            amount: random.within((-0.2, 0.2)) * (most - least),
        },
        16 => Message::Modulate {
            parameter,
            notes: Some(drawn_notes(random)),
            amount: random.within((-0.2, 0.2)) * (most - least),
        },
        17 | 18 => Message::Midi {
            group: 0,
            bytes: [0x80 | random.byte(128), random.byte(128), random.byte(128)],
        },
        _ => Message::Sysex {
            group: 0,
            bytes: &dumps[usize::try_from(random.below(u32::try_from(dumps.len()).expect("a few"))).expect("a place")],
        },
    }
}

#[test]
fn a_drawn_session_is_the_same_in_any_blocks() {
    let seeds = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    let names = [
        "voice.syx",
        "bank.syx",
        "supplement.syx",
        "keys.syx",
        "messages.syx",
        "performance.syx",
        "performances.syx",
        "dx7ii.syx",
        "tx802.syx",
    ];
    let dumps: Vec<Vec<u8>> = names
        .iter()
        .flat_map(|name| {
            let bytes = std::fs::read(seeds.join(name)).expect("a seed");
            syx::read(&bytes, syx::Options::default())
                .map(|message| bytes[message.offset..message.offset + message.length].to_vec())
                .collect::<Vec<_>>()
        })
        .collect();
    let (mut heard, mut told, mut ended) = (0, 0, 0);
    let sessions = if cfg!(debug_assertions) { 12 } else { 150 };
    for seed in 0..sessions {
        let mut random = Random(0x7365_7373 + seed);
        let mut at = 0;
        let mut messages = Vec::new();
        while at < 6000 {
            messages.push((at, drawn(&mut random, &dumps)));
            at += [0, 0, 1, 50, 400][usize::from(random.byte(5))];
        }
        let settings = settings(&[
            ("midi.mpe_upper", Value::Integer(u64::from(random.below(2) * 5))),
            ("expression.vibrato", Value::Choice(random.byte(5))),
            ("voice.count", Value::Integer(u64::from(1 + random.below(8)))),
            ("expression.notes", Value::Integer(u64::from(1 + random.below(20)))),
        ]);
        let mut both = Part::initial(true);
        both.omni = false;
        let mut values = values(vec![Part::initial(true), both]);
        values.system.program_select = [ProgramSelect::Voice, ProgramSelect::Performance][usize::from(random.byte(2))];
        let render = |blocks: &[usize]| {
            let mut processor = Processor::new(&settings, RATE, values.clone(), None).expect("a processor");
            let (mut out, mut said) = (vec![0.0; 6000], Said::default());
            let (mut from, mut n, mut rest) = (0, 0, &messages[..]);
            while from < out.len() {
                let to = (from + blocks[n % blocks.len()]).min(out.len());
                let [first, last] = [from, to].map(|at| u32::try_from(at).expect("a short render"));
                // What lies at the instant between two blocks comes at the one's end or at the
                // other's first sample.
                let ends = last + u32::from(n % 3 == 1);
                let (now, later) = rest.split_at(rest.partition_point(|(at, _)| *at < ends));
                let within: Vec<_> = now.iter().map(|&(at, message)| (at - first, message)).collect();
                said.from = first;
                let mut right = vec![0.0; to - from];
                processor.process(&within.as_slice(), &mut said, &mut [&mut out[from..to], &mut right]);
                (from, n, rest) = (to, n + 1, later);
            }
            (out, said, processor.values().clone())
        };
        let (one, said, end) = render(&[6000]);
        let blocks: Vec<usize> = (0..50).map(|_| 1 + usize::from(random.byte(200))).collect();
        let (other, others, others_end) = render(&blocks);
        assert_eq!(
            (said.set.len(), said.ended.len()),
            (others.set.len(), others.ended.len()),
            "{seed}"
        );
        assert_eq!((&said.set, &said.renewed), (&others.set, &others.renewed), "{seed}");
        assert_eq!(said.ended, others.ended, "{seed}");
        assert_eq!(end, others_end, "{seed}");
        for (n, (a, b)) in one.iter().zip(&other).enumerate() {
            assert!(a.is_finite() && b.is_finite(), "{seed}, sample {n}");
            assert!((a - b).abs() <= 1e-6, "{seed}, sample {n}: {a} against {b}");
        }
        heard += u32::from(one.iter().any(|x| x.abs() > 0.01));
        told += said.set.len();
        ended += said.ended.len();
    }
    assert!(u64::from(heard) > sessions / 2, "{heard}");
    assert!(told > 10 && ended > 50, "{told} {ended}");
}

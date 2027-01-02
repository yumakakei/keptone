// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plugin through an Audio Unit's binary interface (docs/DESIGN.md §7.2), as a host drives it: what an
//! instance says of itself; what each call and each parameter does, beside `keptone-host`, which is given
//! the same as messages, in 64 bits and in 32; a host's lines, whatever the renders into which it cuts
//! them; the values that it reads back, whether they have been rendered or not; what it is told; its
//! state as the dictionary of a preset; settings with which the instance prepares itself anew; and what
//! no host should call.

mod simulator;

use core::ffi::c_void;
use core::ptr;
use std::path::Path;

use keptone_auv2::abi::{
    self, AuChannelInfo, AuPreset, AudioComponentDescription, AudioStreamBasicDescription, AudioUnitParameterNameInfo,
    AudioUnitParameterStringFromValue, AudioUnitParameterValueFromString, OsStatus, action, error, flag, preset,
    property, scope, select, unit,
};
use keptone_auv2::foundation::{self, Dictionary, Entry, Held};
use keptone_auv2::{KIND, MANUFACTURER, SUBTYPE, editor, factory};
use keptone_engine::engine::{Key, Notes, Played};
use keptone_host::edits::Edit;
use keptone_host::io::{Message, Output, narrowed};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::Plugin;
use keptone_host::view::View;
use keptone_model::id::{Kind, PartParameter};
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::supplement::Supplement;
use keptone_model::syx::{self, Channel, Content, Export, Options, Requested, Sysex};
use keptone_model::voice::Name;
use simulator::{Block, COMPONENT, Host, NOT_READY, STATE, line, owned, step};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// Those of the first part's parameters by which the tests tell renders apart.
const LEVEL: &str = "voice.op2.output_level";
const FINE: &str = "voice.op2.fine";
const WHEEL: &str = "controller.modulation_wheel";
/// Of whole values alone, the frequency's ratio or a fixed one.
const MODE: &str = "voice.op2.mode";

/// A parameter of the first part's, by its name.
fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).expect("a parameter"))
}

/// Its identifier.
fn id(name: &str) -> u32 {
    named(name).id().bits()
}

/// A state with a setting of its own.
fn with(mut state: State, name: &str, value: Value) -> State {
    let number = settings::number_of(name).expect("a setting");
    assert!(state.set_setting(number, value), "{name}");
    state
}

/// A state whose first part has two operators, one modulating the other, whose notes end soon.
fn pair() -> State {
    let mut state = State::new();
    let part = &mut state.parts_mut()[0];
    for (name, value) in [
        (LEVEL, 78.0),
        ("voice.op2.coarse", 2.0),
        ("voice.op1.eg.rate.4", 85.0),
        ("voice.op1.velocity_sensitivity", 4.0),
        ("voice.op2.velocity_sensitivity", 3.0),
        ("function.modulation_wheel.range", 99.0),
        ("voice.pitch_sensitivity", 6.0),
        ("voice.lfo.speed", 60.0),
    ] {
        assert!(
            part.set_value(PartParameter::of_name(name).expect("a parameter"), value),
            "{name}"
        );
    }
    state
}

/// The same with so many voices in its memory, each with a level of its own and a name.
fn furnished(count: u8) -> State {
    let mut state = pair();
    let mut patch = state.parts()[0].patch.clone();
    let level = PartParameter::of_name(LEVEL).expect("a parameter");
    let number = u8::try_from(level.number()).expect("a voice's number");
    let level = keptone_model::voice::Parameter::new(number).expect("a parameter");
    for place in 0..count {
        assert!(patch.voice.set_value(level, f64::from(50 + place % 50)));
        patch.voice.name = Name::new(format!("Voice {place}"));
        state.memory.push(Stored::new(patch.clone()));
    }
    state
}

/// What `keptone-host` sends.
#[derive(Debug, Default)]
struct Words {
    set: Vec<u32>,
    sent: Vec<(u64, Vec<u8>)>,
}

impl Output for Words {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, parameter: Parameter, _: f64) {
        self.set.push(parameter.id().bits());
    }

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, sample: u32, _: u8, bytes: &[u8]) {
        self.sent.push((u64::from(sample), bytes.to_vec()));
    }
}

/// A render that `keptone-host` makes of messages, in a state.
fn hosted(state: &State, messages: &[(u32, Message<'_>)], samples: usize) -> ([Vec<f64>; 2], Words) {
    let plugin = Plugin::new();
    plugin.load(state::write(state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    let mut channels = [vec![0.0; samples], vec![0.0; samples]];
    let mut words = Words::default();
    let [left, right] = &mut channels;
    plugin
        .process(&messages, &mut words, &mut [left, right])
        .expect("an active plugin");
    (channels, words)
}

/// Asserts that two renders are one signal, each sum of whose phases rounds apart.
#[track_caller]
fn assert_one(given: &[f64], expected: &[f64]) {
    assert_eq!(given.len(), expected.len());
    assert!(expected.iter().any(|x| x.abs() > 0.05), "a signal that is heard");
    for (n, (a, b)) in given.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= 1e-9, "sample {n}: {a} against {b}");
    }
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A note's start on the first channel.
fn starts(number: u8, id: Option<u32>, velocity: f64, tuning: f64) -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity,
        id,
        tuning,
    }
}

/// A short message of MIDI's.
const fn midi(bytes: [u8; 3]) -> Message<'static> {
    Message::Midi { group: 0, bytes }
}

/// An instance in a state, ready for renders of 64 bits.
fn active(state: &State) -> Host {
    let host = Host::new();
    host.wide.set(true);
    host.take(&state::write(state));
    assert_eq!(host.activate(RATE), Ok(()));
    host.attend();
    host.told_properties();
    host.told_values();
    host
}

#[test]
fn the_factory_makes_its_component_alone() {
    let [kind, subtype, manufacturer] = [KIND, SUBTYPE, MANUFACTURER].map(u32::to_be_bytes);
    assert_eq!((&kind, &subtype, &manufacturer), (b"aumu", b"Kptn", b"YmKk"));
    let made = |description: *const AudioComponentDescription| {
        // SAFETY: null, or a description that lies there until it returns.
        unsafe { factory(description) }
    };
    for other in [
        AudioComponentDescription { kind: 1, ..COMPONENT },
        AudioComponentDescription {
            subtype: 1,
            ..COMPONENT
        },
        AudioComponentDescription {
            manufacturer: 1,
            ..COMPONENT
        },
    ] {
        assert!(made(&raw const other).is_null());
    }
    assert!(made(ptr::null()).is_null());
    // It has a function for each selector that it says, and for no other.
    let host = Host::new();
    let own = [
        select::INITIALIZE,
        select::UNINITIALIZE,
        select::GET_PROPERTY_INFO,
        select::GET_PROPERTY,
        select::SET_PROPERTY,
        select::GET_PARAMETER,
        select::SET_PARAMETER,
        select::RESET,
        select::ADD_PROPERTY_LISTENER,
        select::REMOVE_PROPERTY_LISTENER,
        select::RENDER,
        select::ADD_RENDER_NOTIFY,
        select::REMOVE_RENDER_NOTIFY,
        select::SCHEDULE_PARAMETERS,
        select::REMOVE_PROPERTY_LISTENER_WITH_USER_DATA,
        select::MIDI_EVENT,
        select::SYS_EX,
        select::START_NOTE,
        select::STOP_NOTE,
        select::MIDI_EVENT_LIST,
    ];
    let found: Vec<i16> = (i16::MIN..=i16::MAX)
        .filter(|&selector| host.lookup(selector).is_some())
        .collect();
    let mut own = own.to_vec();
    own.sort_unstable();
    assert_eq!(found, own);
}

#[test]
fn a_host_reads_the_properties() {
    let host = Host::new();
    let (global, output) = (scope::GLOBAL, scope::OUTPUT);
    // Each with its scope, its size and whether it can be set; of the first, the element is a parameter.
    let level = id(LEVEL);
    let algorithm = id("voice.lfo.wave");
    let pointer = size_of::<*const c_void>();
    let properties = [
        (property::PARAMETER_INFO, global, level, 104, false),
        (property::PARAMETER_VALUE_STRINGS, global, algorithm, pointer, false),
        (property::CLASS_INFO, global, 0, pointer, true),
        (property::SAMPLE_RATE, output, 0, 8, true),
        (property::STREAM_FORMAT, output, 0, 40, true),
        (property::LATENCY, global, 0, 8, false),
        (property::SUPPORTED_NUM_CHANNELS, global, 0, 4, false),
        (property::MAXIMUM_FRAMES_PER_SLICE, global, 0, 4, true),
        (property::TAIL_TIME, global, 0, 8, false),
        (property::LAST_RENDER_ERROR, global, 0, 4, false),
        (property::PARAMETER_STRING_FROM_VALUE, global, 0, 24, false),
        (property::PARAMETER_VALUE_FROM_STRING, global, 0, 24, false),
        (property::PARAMETER_CLUMP_NAME, global, 0, 16, false),
        (property::PRESENT_PRESET, global, 0, 16, true),
        (property::MIDI_OUTPUT_CALLBACK_INFO, global, 0, pointer, false),
        (property::MIDI_OUTPUT_CALLBACK, global, 0, 16, true),
        (property::SUPPORTS_MPE, global, 0, 4, false),
        (property::AUDIO_UNIT_MIDI_PROTOCOL, global, 0, 4, false),
        (property::INSTRUMENT_COUNT, global, 0, 4, false),
        (property::SUPPORTS_START_STOP_NOTE, global, 0, 4, false),
    ];
    // The editor's, where there is one.
    let editor = cfg!(target_os = "macos").then_some((property::COCOA_UI, global, 0, 16, false));
    let properties: Vec<_> = properties.into_iter().chain(editor).collect();
    for &(id, scope, element, size, set) in &properties {
        assert_eq!(host.info(id, scope, element), Ok((size, set)), "{id}");
        assert_eq!(host.size(id, scope, element), Ok(size), "{id}");
        // At another scope there is none, nor at another element.
        let elsewhere = if scope == global { output } else { global };
        assert_eq!(host.info(id, elsewhere, element), Err(error::INVALID_SCOPE), "{id}");
        assert!(host.info(id, scope, 7).is_err(), "{id}");
        if !set {
            assert_eq!(
                host.set(id, scope, element, &[0_u8; 128]),
                Err(error::PROPERTY_NOT_WRITABLE),
                "{id}"
            );
        }
        // Neither in less room than it has, nor from it.
        assert_eq!(
            host.ask(id, scope, element, 0_u8),
            Err(error::INVALID_PROPERTY_VALUE),
            "{id}"
        );
        if set {
            let given = host.set(id, scope, element, &0_u8);
            assert_eq!(given, Err(error::INVALID_PROPERTY_VALUE), "{id}");
        }
    }
    // A list alone comes in part where there is less room for it.
    let parameters = host.parameters();
    assert_eq!(host.size(property::PARAMETER_LIST, global, 0), Ok(4 * parameters.len()));
    assert_eq!(host.parameters_in(5), parameters[..5]);
    let own = [property::PARAMETER_LIST, property::ELEMENT_COUNT];
    let known = |id| own.contains(&id) || properties.iter().any(|&(own, ..)| own == id);
    for id in (0..2000).chain([u32::MAX]).filter(|&id| !known(id)) {
        assert_eq!(host.info(id, global, 0), Err(error::INVALID_PROPERTY), "{id}");
        assert_eq!(host.get::<[u8; 32]>(id), Err(error::INVALID_PROPERTY), "{id}");
        assert_eq!(
            host.set(id, global, 0, &[0_u8; 32]),
            Err(error::INVALID_PROPERTY),
            "{id}"
        );
    }
    // The elements of the scopes, of which the instance itself has parameters alone.
    for (scope, elements) in [(global, 1), (scope::INPUT, 0), (output, 1), (scope::GROUP, 16)] {
        assert_eq!(host.ask(property::ELEMENT_COUNT, scope, 0, 9_u32), Ok(elements));
        let size = if scope == global {
            4 * host.parameters().len()
        } else {
            0
        };
        assert_eq!(host.info(property::PARAMETER_LIST, scope, 0), Ok((size, false)));
    }
    assert_eq!(host.info(property::ELEMENT_COUNT, 4, 0), Err(error::INVALID_SCOPE));
}

#[test]
fn an_instance_starts_as_the_interface_has_it() {
    let host = Host::new();
    let (global, output) = (scope::GLOBAL, scope::OUTPUT);
    assert_eq!(host.ask(property::SAMPLE_RATE, output, 0, 0.0), Ok(44_100.0));
    let format = AudioStreamBasicDescription {
        sample_rate: 44_100.0,
        format_id: u32::from_be_bytes(*b"lpcm"),
        format_flags: 0x29,
        bytes_per_packet: 4,
        frames_per_packet: 1,
        bytes_per_frame: 4,
        channels_per_frame: 2,
        bits_per_channel: 32,
        reserved: 0,
    };
    assert_eq!(host.format(), format);
    let two = AuChannelInfo {
        in_channels: 0,
        out_channels: 2,
    };
    let channels = host.ask(
        property::SUPPORTED_NUM_CHANNELS,
        global,
        0,
        AuChannelInfo {
            in_channels: 9,
            out_channels: 9,
        },
    );
    assert_eq!(channels, Ok(two));
    assert_eq!(host.get(property::MAXIMUM_FRAMES_PER_SLICE), Ok(1156_u32));
    assert_eq!(host.get(property::TAIL_TIME), Ok(f64::INFINITY));
    assert_eq!(host.get(property::LAST_RENDER_ERROR), Ok(abi::OK));
    assert_eq!(host.get(property::SUPPORTS_MPE), Ok(1_u32));
    assert_eq!(host.get(property::AUDIO_UNIT_MIDI_PROTOCOL), Ok(abi::MIDI_2));
    assert_eq!(host.get(property::INSTRUMENT_COUNT), Ok(0_u32));
    assert_eq!(host.get(property::SUPPORTS_START_STOP_NOTE), Ok(1_u32));
    assert_eq!(
        host.texts(property::MIDI_OUTPUT_CALLBACK_INFO, 0),
        Ok(vec!["Dumps".to_owned()])
    );
    let nothing = host.ask(property::MIDI_OUTPUT_CALLBACK, global, 0, [0_usize; 2]);
    assert_eq!(nothing, Err(error::PROPERTY_NOT_IN_USE));
}

/// Whether two values are one.
fn same(a: f32, b: f64) -> bool {
    a.to_bits() == narrowed(b).to_bits()
}

#[test]
fn a_host_sees_every_parameter() {
    let host = Host::new();
    let listed = host.parameters();
    // Those of a supplement, which no part has, are not among them.
    let expected: Vec<Parameter> = (0..)
        .map_while(|place| Parameter::at(place, Extent::new(2, 6)))
        .filter(|parameter| !parameter.path().contains("Supplement"))
        .collect();
    assert_eq!(
        listed,
        expected
            .iter()
            .map(|parameter| parameter.id().bits())
            .collect::<Vec<_>>()
    );
    let mut clumps = Vec::new();
    for (&id, &parameter) in listed.iter().zip(&expected) {
        let (info, name) = host.parameter(id).expect("a parameter");
        let (least, most) = parameter.range();
        assert_eq!(name, parameter.name());
        assert!(same(info.min_value, least) && same(info.max_value, most), "{name}");
        assert!(same(info.default_value, parameter.initial()), "{name}");
        assert_eq!(
            host.value(id).map(f32::to_bits),
            Ok(info.default_value.to_bits()),
            "{name}"
        );
        let of_a_number = flag::CAN_RAMP | flag::IS_HIGH_RESOLUTION;
        let has = |flags: u32| info.flags & flags == flags;
        assert!(has(flag::IS_READABLE
            | flag::IS_WRITABLE
            | flag::HAS_CF_NAME_STRING
            | flag::CF_NAME_RELEASE));
        assert_eq!(has(of_a_number), parameter.is_number(), "{name}");
        let of_its_own = match (parameter, parameter.kind()) {
            (Parameter::Gain, _) => unit::LINEAR_GAIN,
            (Parameter::A4, _) => unit::HERTZ,
            (Parameter::MasterTune, _) => unit::CENTS,
            (_, Kind::Switch) => unit::BOOLEAN,
            (_, Kind::Number(_) | Kind::Signed(_)) => unit::GENERIC,
            _ => unit::INDEXED,
        };
        assert_eq!(info.unit, of_its_own, "{name}");
        // Its clump has the name of its path.
        assert_eq!(has(flag::HAS_CLUMP), !parameter.path().is_empty(), "{name}");
        if has(flag::HAS_CLUMP) {
            let about = AudioUnitParameterNameInfo {
                id: info.clump_id,
                desired_length: -1,
                name: ptr::null(),
            };
            let clump = host.ask(property::PARAMETER_CLUMP_NAME, scope::GLOBAL, 0, about);
            assert_eq!(owned(clump.expect("a clump").name), parameter.path(), "{name}");
            clumps.push(info.clump_id);
        }
        // The names of its values, where it has some.
        let names = host.texts(property::PARAMETER_VALUE_STRINGS, id);
        match parameter.kind() {
            Kind::Choice(own) => assert_eq!(names.expect("names"), own, "{name}"),
            _ => assert_eq!(names, Err(error::INVALID_PROPERTY), "{name}"),
        }
        // The text of a value, of the one that it has where none is said, and the value of the text.
        for value in [least, most, f64::midpoint(least, most)].map(narrowed) {
            let asked = |value: *const f32| {
                let about = AudioUnitParameterStringFromValue {
                    parameter: id,
                    value,
                    string: ptr::null(),
                };
                let text = host.ask(property::PARAMETER_STRING_FROM_VALUE, scope::GLOBAL, 0, about);
                owned(text.expect("a text").string)
            };
            let text = asked(&raw const value);
            assert_eq!(text, parameter.text(f64::from(value)), "{name}");
            assert_eq!(
                asked(ptr::null()),
                parameter.text(f64::from(info.default_value)),
                "{name}"
            );
            let given = foundation::text(&text).expect("a text");
            let about = AudioUnitParameterValueFromString {
                parameter: id,
                string: given.raw(),
                value: f32::NAN,
            };
            let read = host.ask(property::PARAMETER_VALUE_FROM_STRING, scope::GLOBAL, 0, about);
            let expected = parameter.value_of(&text).expect("a value");
            assert!(same(read.expect("a value").value, expected), "{name}: {text}");
        }
    }
    // As many clumps as there are paths, and none is the system's own.
    let mut paths: Vec<String> = expected.iter().map(|parameter| parameter.path()).collect();
    paths.retain(|path| !path.is_empty());
    paths.sort_unstable();
    paths.dedup();
    clumps.sort_unstable();
    clumps.dedup();
    assert_eq!((clumps.len(), clumps[0] > 0), (paths.len(), true));
}

#[test]
fn what_there_is_not_is_refused() {
    let host = Host::new();
    let none = id(LEVEL) | 2 << 18;
    for id in [none, u32::MAX, 0xffff_0000] {
        assert_eq!(host.value(id), Err(error::INVALID_PARAMETER));
        assert_eq!(host.move_at(id, 1.0, 0), Err(error::INVALID_PARAMETER));
        assert_eq!(host.parameter(id).map(|_| ()), Err(error::INVALID_PARAMETER));
        assert_eq!(
            host.texts(property::PARAMETER_VALUE_STRINGS, id),
            Err(error::INVALID_PARAMETER)
        );
    }
    let level = id(LEVEL);
    assert_eq!(host.value_at(level, scope::OUTPUT, 0), Err(error::INVALID_SCOPE));
    assert_eq!(host.value_at(level, scope::GLOBAL, 1), Err(error::INVALID_ELEMENT));
    assert_eq!(
        host.move_of(level, (scope::GROUP, 0), 1.0, 0),
        Err(error::INVALID_SCOPE)
    );
    assert_eq!(
        host.move_of(level, (scope::GLOBAL, 1), 1.0, 0),
        Err(error::INVALID_ELEMENT)
    );
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(host.move_at(level, value, 0), Err(error::PARAMETER));
    }
    // Texts that are no value's, and none.
    let words = foundation::text("no number").expect("a text");
    for string in [words.raw(), ptr::null()] {
        let about = AudioUnitParameterValueFromString {
            parameter: level,
            string,
            value: 0.0,
        };
        let read = host.ask(property::PARAMETER_VALUE_FROM_STRING, scope::GLOBAL, 0, about);
        assert_eq!(read.map(|_| ()), Err(error::INVALID_PROPERTY_VALUE));
    }
    for clump in [0, 10_000] {
        let about = AudioUnitParameterNameInfo {
            id: clump,
            desired_length: 5,
            name: ptr::null(),
        };
        let name = host.ask(property::PARAMETER_CLUMP_NAME, scope::GLOBAL, 0, about);
        assert_eq!(name.map(|_| ()), Err(error::INVALID_PROPERTY_VALUE));
    }
    // Without a render to come nothing waits for one, and nothing sounds that could be forgotten.
    assert_eq!(host.midi([0x90, 60, 100], 0), Err(NOT_READY));
    assert_eq!(host.sysex(&[0xf0, 0xf7]), Err(NOT_READY));
    assert_eq!(host.start(0, 60.0, 100.0, 0), Err(NOT_READY));
    assert_eq!(host.stop(0, 1, 0), Err(NOT_READY));
    assert_eq!(host.packets(&[(0, vec![0x2090_3c40])], 0), Err(NOT_READY));
    assert_eq!(host.schedule(&[line(level, 0, 10, [0.0, 1.0])]), Err(NOT_READY));
    assert_eq!(host.reset(), Ok(()));
    let block = host.render(64);
    assert_eq!((block.result, block.channels.len()), (NOT_READY, 0));
    // Notes of a group beyond the channels, and those without a pitch.
    assert_eq!(host.activate(RATE), Ok(()));
    assert_eq!(host.start(256, 60.0, 100.0, 0), Err(error::INVALID_ELEMENT));
    assert_eq!(host.stop(256, 1, 0), Err(error::INVALID_ELEMENT));
    assert_eq!(host.start(0, f32::NAN, 100.0, 0), Err(error::PARAMETER));
    assert_eq!(host.start(0, 60.0, f32::INFINITY, 0), Err(error::PARAMETER));
    assert_eq!(host.sysex(&[]), Err(error::PARAMETER));
    let mut event = step(level, 0, 1.0);
    event.kind = 3;
    assert_eq!(host.schedule(&[event]), Err(error::PARAMETER));
    assert_eq!(host.schedule(&[]), Ok(()));
    assert!(host.block(512).silent);
}

/// What a host does, and the messages that do the same, each at its sample.
type Case<'a> = (&'static str, Box<dyn Fn(&Host) + 'a>, Vec<(u32, Message<'a>)>);

/// A value of 32 bits that a message gives a parameter, along a line of so many samples or not.
fn gives(name: &str, value: f32, over: Option<f64>) -> Message<'static> {
    Message::Narrowed {
        parameter: named(name),
        value: f64::from(value),
        over,
    }
}

#[test]
#[expect(clippy::too_many_lines, reason = "each call stands beside its message")]
fn every_call_does_what_its_message_does() {
    let state = pair();
    let (dump, _) = syx::write_voice(
        &State::new().parts()[1].patch.voice,
        Channel::new(0).expect("a channel"),
        Export::default(),
    );
    let notes = |id: u64| Notes {
        channel: Some(0),
        id: Some(id),
        ..Notes::ALL
    };
    let two_wide = [0x4090_4300, 0x8000_0000];
    let cases: Vec<Case<'_>> = vec![
        (
            "messages of MIDI's, in no order",
            Box::new(|host| {
                host.midi([0x80, 60, 0], 700).expect("room");
                host.midi([0xb0, 1, 127], 300).expect("room");
                host.midi([0xe0, 0, 0x50], 300).expect("room");
            }),
            vec![
                (300, midi([0xb0, 1, 127])),
                (300, midi([0xe0, 0, 0x50])),
                (700, midi([0x80, 60, 0])),
            ],
        ),
        (
            "a note two fifths of a semitone from its key, by its identifier",
            Box::new(|host| {
                assert_eq!(host.start(0, 66.6, 77.0, 200), Ok(1));
                assert_eq!(host.start(0, 60.0, 50.0, 400), Ok(2));
                host.stop(0, 1, 900).expect("room");
            }),
            vec![
                (200, starts(67, Some(1), 77.0, f64::from(66.6_f32) - 67.0)),
                (400, starts(60, Some(2), 50.0, 0.0)),
                (900, Message::NoteOff(notes(1))),
            ],
        ),
        (
            "notes beyond the keys, which lie so far from the last",
            Box::new(|host| {
                host.start(0, 129.5, 300.0, 100).expect("room");
                host.start(0, -3.25, -30.0, 100).expect("room");
            }),
            vec![
                (100, starts(127, Some(1), 127.0, 2.5)),
                (100, starts(0, Some(2), 0.0, -3.25)),
            ],
        ),
        (
            "packets of either protocol, each at its time after the list's frame",
            Box::new(move |host| {
                let packets = [
                    (0, vec![0x20b0_0160]),
                    (50, two_wide.to_vec()),
                    // Several in one, of which the last is cut short.
                    (60, vec![0x2090_4850, 0x2080_3c00, 0x4090_4300]),
                ];
                host.packets(&packets, 500).expect("room");
            }),
            vec![
                (500, midi([0xb0, 1, 0x60])),
                (550, Message::Packet([two_wide[0], two_wide[1], 0, 0])),
                (560, midi([0x90, 0x48, 0x50])),
                (560, midi([0x80, 0x3c, 0])),
            ],
        ),
        (
            "a message at the frame at which a line begins, and so after it, of what both move",
            Box::new(|host| {
                host.midi([0xb0, 1, 127], 300).expect("room");
                host.schedule(&[line(id(WHEEL), 300, 2000, [0.0, 0.25])]).expect("room");
            }),
            vec![(300, gives(WHEEL, 0.25, Some(2000.0))), (300, midi([0xb0, 1, 127]))],
        ),
        (
            "a dump as long as many of the pieces in which it goes",
            Box::new(|host| {
                host.sysex(&dump).expect("room");
                host.midi([0x90, 72, 90], 0).expect("room");
            }),
            vec![
                (0, Message::Sysex { group: 0, bytes: &dump }),
                (0, midi([0x90, 72, 90])),
            ],
        ),
        (
            "values at their frames, before the notes there",
            Box::new(|host| {
                host.midi([0x90, 67, 100], 600).expect("room");
                host.move_at(id(LEVEL), 30.0, 100).expect("a parameter");
                host.move_at(id(LEVEL), 45.0, 200).expect("a parameter");
                host.move_at(id(LEVEL), 60.5, 600).expect("a parameter");
                host.schedule(&[step(id(FINE), 600, 12.25), step(id(MODE), 900, 1.0)])
                    .expect("room");
                // One with which the host goes back is in the place of those before it.
                for (value, at) in [(20.0, 5), (40.0, 90), (90.5, 0)] {
                    host.move_at(id("voice.op1.output_level"), value, at)
                        .expect("a parameter");
                }
            }),
            vec![
                (0, gives("voice.op1.output_level", 90.5, None)),
                (100, gives(LEVEL, 30.0, None)),
                (200, gives(LEVEL, 45.0, None)),
                (600, gives(LEVEL, 60.5, None)),
                (600, gives(FINE, 12.25, None)),
                (600, midi([0x90, 67, 100])),
                (900, gives(MODE, 1.0, None)),
            ],
        ),
        (
            "lines, one of them from another value than there is, and one of what takes steps",
            Box::new(|host| {
                host.schedule(&[
                    line(id(LEVEL), 200, 1000, [78.0, 50.0]),
                    line(id(FINE), 300, 400, [10.0, 0.0]),
                    line(id(MODE), 100, 500, [0.0, 1.0]),
                ])
                .expect("room");
            }),
            vec![
                (200, gives(LEVEL, 50.0, Some(1000.0))),
                (300, gives(FINE, 10.0, None)),
                (300, gives(FINE, 0.0, Some(400.0))),
                (600, gives(MODE, 1.0, None)),
            ],
        ),
        (
            "what has a line that is over, that has no length, or that begins past the render",
            Box::new(|host| {
                host.schedule(&[
                    line(id(LEVEL), -700, 500, [0.0, 60.0]),
                    line(id(FINE), 700, 0, [3.0, 20.0]),
                    line(id("voice.op1.output_level"), 3000, 100, [99.0, 0.0]),
                    line(id("voice.op1.fine"), 0, 100, [f32::NAN, 7.0]),
                ])
                .expect("room");
            }),
            vec![(0, gives(LEVEL, 60.0, None)), (700, gives(FINE, 20.0, None))],
        ),
    ];
    for (what, does, messages) in cases {
        for wide in [true, false] {
            let host = Host::new();
            host.wide.set(wide);
            host.take(&state::write(&state));
            assert_eq!(host.activate(RATE), Ok(()), "{what}");
            // A note at the start, which every case then changes, or adds to.
            host.midi([0x90, 60, 100], 0).expect("room");
            does(&host);
            let block = host.block(3000);
            let all: Vec<_> = [(0, midi([0x90, 60, 100]))]
                .into_iter()
                .chain(messages.clone())
                .collect();
            let (expected, _) = hosted(&state, &all, 3000);
            for (given, expected) in block.channels.iter().zip(&expected) {
                if wide {
                    assert_one(given, expected);
                } else {
                    let expected: Vec<f64> = expected.iter().map(|&x| f64::from(narrowed(x))).collect();
                    assert_one(given, &expected);
                }
            }
            assert!(!block.silent, "{what}");
        }
        // What it does is heard.
        let (alone, _) = hosted(&state, &[(0, midi([0x90, 60, 100]))], 3000);
        let (expected, _) = hosted(&state, &[vec![(0, midi([0x90, 60, 100]))], messages].concat(), 3000);
        let apart = alone[0].iter().zip(&expected[0]).any(|(a, b)| (a - b).abs() > 1e-3);
        assert!(apart, "{what}");
    }
}

#[test]
fn a_line_is_the_same_however_the_host_cuts_it() {
    // A host gives a line with each render that it goes through, whole, and from its first frame.
    let state = pair();
    let id = |name: &str| match name {
        "output.gain" => Parameter::Gain.id().bits(),
        _ => id(name),
    };
    let initial = narrowed(Parameter::Gain.initial());
    let play = |lengths: &[u32]| {
        let host = active(&state);
        host.midi([0x90, 60, 100], 0).expect("room");
        let (mut samples, mut from) = (Vec::new(), 0_i32);
        let mut values = Vec::new();
        for &length in lengths {
            let lines = [
                (id(LEVEL), 500, 2500, [78.0, 40.0]),
                (id(LEVEL), 3000, 700, [40.0, 90.0]),
                (id(FINE), 100, 3333, [0.0, 7.7]),
                (id("output.gain"), 1000, 2000, [initial, 0.25]),
                (id(MODE), 1200, 1900, [0.0, 1.0]),
            ];
            let until = from + i32::try_from(length).expect("a short render");
            let given: Vec<_> = lines
                .into_iter()
                .filter(|&(_, start, frames, _)| {
                    start < until && start + i32::try_from(frames).expect("a short line") > from
                })
                .map(|(id, start, frames, ends)| line(id, start - from, frames, ends))
                .collect();
            host.schedule(&given).expect("room");
            samples.extend(host.block(length).channels.swap_remove(0));
            values.push(host.value(id(LEVEL)).expect("a value"));
            from = until;
        }
        (samples, values)
    };
    let (whole, values) = play(&[4000]);
    assert_eq!(values, [90.0]);
    let gain = |value: f64, over| Message::Narrowed {
        parameter: Parameter::Gain,
        value,
        over: Some(over),
    };
    let messages = [
        (0, midi([0x90, 60, 100])),
        (100, gives(FINE, 7.7, Some(3333.0))),
        (500, gives(LEVEL, 40.0, Some(2500.0))),
        (1000, gain(0.25, 2000.0)),
        (3000, gives(LEVEL, 90.0, Some(700.0))),
        (3100, gives(MODE, 1.0, None)),
    ];
    assert_one(&whole, &hosted(&state, &messages, 4000).0[0]);
    for lengths in [
        vec![1500, 2500],
        vec![512; 8],
        vec![64; 63],
        vec![333, 1, 2, 1700, 64, 1000, 996],
    ] {
        let (cut, values) = play(&lengths);
        let length = whole.len().min(cut.len());
        assert_one(&cut[..length], &whole[..length]);
        // At the end of each render the host reads the value where the line is then.
        let mut from = 0;
        for (length, value) in lengths.iter().zip(values) {
            from += length;
            let at = f64::from(from);
            let expected = match from {
                0..=500 => 78.0,
                501..=3000 => (40.0 - 78.0_f64).mul_add((at - 500.0) / 2500.0, 78.0),
                3001..=3700 => (90.0 - 40.0_f64).mul_add((at - 3000.0) / 700.0, 40.0),
                _ => 90.0,
            };
            assert!(
                (f64::from(value) - expected).abs() < 1e-5,
                "{from}: {value} against {expected}"
            );
        }
    }
    // Where the host gives no more of it, it ends.
    let host = active(&state);
    host.schedule(&[line(id(LEVEL), 0, 4000, [78.0, 38.0])]).expect("room");
    host.block(1000);
    host.block(1000);
    assert_eq!(host.value(id(LEVEL)), Ok(68.0));
}

#[test]
fn a_value_reads_back_at_once() {
    let host = Host::new();
    host.take(&state::write(&pair()));
    let level = id(LEVEL);
    let saved = |host: &Host| {
        let (state, _) = state::read(&host.save(), 64).expect("a state");
        let Parameter::Part(_, level) = named(LEVEL) else {
            unreachable!("a part's")
        };
        state.parts()[0].value(level).expect("a value")
    };
    // Whether the instance is ready for renders or not, and before one has taken it.
    for (value, ready) in [(12.5_f32, false), (13.25, true), (0.1, true)] {
        if ready && host.info(property::SAMPLE_RATE, scope::OUTPUT, 0) == Ok((8, true)) {
            assert_eq!(host.activate(RATE), Ok(()));
            assert_eq!(host.value(level), Ok(12.5));
        }
        assert_eq!(host.move_at(level, value, 0), Ok(()));
        assert_eq!(host.value(level), Ok(value));
        assert_eq!(saved(&host), f64::from(value));
        if ready {
            host.block(64);
            assert_eq!(host.value(level), Ok(value));
            assert_eq!(saved(&host), f64::from(value));
        }
    }
    // One at a later frame as well.
    assert_eq!(host.move_at(level, 55.5, 30), Ok(()));
    assert_eq!(host.value(level), Ok(55.5));
    host.block(64);
    assert_eq!((host.value(level), saved(&host)), (Ok(55.5), 55.5));
    // And one that no render has taken as the instance is taken down.
    host.move_at(level, 44.5, 0).expect("a parameter");
    host.uninitialize();
    assert_eq!((host.value(level), saved(&host)), (Ok(44.5), 44.5));
    assert_eq!(host.activate(RATE), Ok(()));
    host.midi([0x90, 60, 100], 0).expect("room");
    let block = host.block(2000);
    let mut state = pair();
    let Parameter::Part(_, of) = named(LEVEL) else {
        unreachable!("a part's")
    };
    assert!(state.parts_mut()[0].set_value(of, 44.5));
    let expected: Vec<f64> = hosted(&state, &[(0, midi([0x90, 60, 100]))], 2000).0[0]
        .iter()
        .map(|&x| f64::from(narrowed(x)))
        .collect();
    assert_one(&block.channels[0], &expected);
}

#[test]
fn a_value_that_comes_back_changes_nothing() {
    // A number of 64 bits that 32 do not hold, and one beyond its scale, of which the host sees the end.
    let mut state = pair();
    let of = |name: &str| PartParameter::of_name(name).expect("a parameter");
    assert!(state.parts_mut()[0].set_value(of(LEVEL), 0.1));
    assert!(state.parts_mut()[0].set_value(of(FINE), 250.7));
    for ready in [false, true] {
        let host = Host::new();
        host.take(&state::write(&state));
        if ready {
            assert_eq!(host.activate(RATE), Ok(()));
        }
        for name in [LEVEL, FINE] {
            let value = host.value(id(name)).expect("a value");
            host.move_at(id(name), value, 0).expect("a parameter");
            if ready {
                host.move_at(id(name), value, 7).expect("a parameter");
                host.schedule(&[line(id(name), 0, 100, [value, value])]).expect("room");
                host.block(64);
            }
        }
        let (saved, _) = state::read(&host.save(), 64).expect("a state");
        let values = [LEVEL, FINE].map(|name| saved.parts()[0].value(of(name)));
        assert_eq!(values, [Some(0.1), Some(250.7)]);
    }
}

#[test]
fn a_reset_forgets_what_sounds_and_keeps_the_values() {
    let state = pair();
    let host = active(&state);
    host.midi([0x90, 60, 100], 0).expect("room");
    assert!(!host.block(500).silent);
    // What was said before it acts before it, though no render comes between.
    host.midi([0x90, 64, 100], 0).expect("room");
    host.midi([0xb0, 7, 64], 0).expect("room");
    host.move_at(id(LEVEL), 60.0, 0).expect("a parameter");
    host.move_at(id(FINE), 90.0, 50).expect("a parameter");
    host.move_at(id(FINE), 5.5, 100).expect("a parameter");
    host.schedule(&[line(id("voice.feedback"), 0, 300, [0.0, 3.5])])
        .expect("room");
    host.reset().expect("room");
    let block = host.block(2000);
    assert!(block.silent && block.channels.iter().flatten().all(|&x| x == 0.0));
    // The next note has the values that were said, and that a controller moved, of which the host is told.
    host.attend();
    assert!(host.told_values().contains(&abi::ANY_PARAMETER));
    assert_eq!(
        [FINE, "voice.feedback"].map(|name| host.value(id(name))),
        [Ok(5.5), Ok(3.5)]
    );
    let volume = host.value(id("controller.volume")).expect("a value");
    assert!((f64::from(volume) - 64.0 / 127.0).abs() < 1e-7);
    host.midi([0x90, 67, 100], 0).expect("room");
    let block = host.block(2000);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    let messages = [
        (0, gives(LEVEL, 60.0, None)),
        (0, gives(FINE, 5.5, None)),
        (0, gives("voice.feedback", 3.5, None)),
        (0, midi([0xb0, 7, 64])),
    ];
    plugin.activate(RATE).expect("an active plugin");
    plugin.flush(&&messages[..]).expect("an active plugin");
    plugin.reset().expect("an active plugin");
    let mut channels = [vec![0.0; 2000], vec![0.0; 2000]];
    let start = (0, midi([0x90, 67, 100]));
    for messages in [vec![], vec![start]] {
        let [left, right] = &mut channels;
        plugin
            .process(&messages.as_slice(), &mut Words::default(), &mut [left, right])
            .expect("an active plugin");
    }
    assert_one(&block.channels[0], &channels[0]);
}

#[test]
fn what_finds_no_room_leaves_no_note_behind() {
    let host = active(&pair());
    host.midi([0x90, 60, 100], 0).expect("room");
    host.block(500);
    // More than there is room for between two renders, the last a note's end that is not taken.
    let mut told = 0;
    while host.midi([0xb0, 1, 3], 0) == Ok(()) {
        told += 1;
        assert!(told < 100_000);
    }
    assert!(told >= 4096, "{told}");
    assert_eq!(host.midi([0x80, 60, 0], 0), Err(error::CANNOT_DO_IN_CURRENT_CONTEXT));
    assert_eq!(host.sysex(&[0xf0; 100]), Err(error::CANNOT_DO_IN_CURRENT_CONTEXT));
    // A value finds its way all the same.
    host.move_at(id(LEVEL), 33.0, 40).expect("a parameter");
    assert!(host.block(2000).silent);
    let (saved, _) = state::read(&host.save(), 64).expect("a state");
    let Parameter::Part(_, level) = named(LEVEL) else {
        unreachable!("a part's")
    };
    assert_eq!(saved.parts()[0].value(level), Some(33.0));
    // And then there is room again.
    host.midi([0x90, 60, 100], 0).expect("room");
    assert!(!host.block(500).silent);
}

#[test]
fn a_state_is_the_dictionary_of_a_preset() {
    let state = furnished(9);
    let host = Host::new();
    let empty = || AuPreset {
        number: 7,
        name: ptr::null(),
    };
    let name = |host: &Host| {
        let preset = host
            .ask(property::PRESENT_PRESET, scope::GLOBAL, 0, empty())
            .expect("a preset");
        assert_eq!(preset.number, -1);
        owned(preset.name)
    };
    assert_eq!(name(&host), "Untitled");
    assert_eq!(host.load(state::write(&state).as_bytes(), "Brass, fünf"), Ok(()));
    assert_eq!(name(&host), "Brass, fünf");
    // The host is told what is another with it, and not of the values, which it reads anew by itself. One that
    // keeps them by what it is told would else put one that comes late in the place of a later one.
    let whole = (property::CLASS_INFO, scope::GLOBAL);
    let renamed = (property::PRESENT_PRESET, scope::GLOBAL);
    assert_eq!(
        (host.told_properties(), host.told_values()),
        (vec![whole, renamed], vec![])
    );
    assert_eq!(host.load(state::write(&state).as_bytes(), "Brass, fünf"), Ok(()));
    assert_eq!((host.told_properties(), host.told_values()), (vec![whole], vec![]));
    // What it is saved as has the codes of the component, and goes into another instance.
    let whole = host.save_whole().expect("a dictionary");
    // SAFETY: a dictionary that is held here.
    let read = unsafe { Dictionary::of(whole.raw()) };
    assert_eq!(read.number(preset::VERSION), Some(0));
    for (key, code) in [
        (preset::KIND, KIND),
        (preset::SUBTYPE, SUBTYPE),
        (preset::MANUFACTURER, MANUFACTURER),
    ] {
        assert_eq!(read.number(key), Some(code.cast_signed()), "{key:?}");
    }
    assert_eq!(read.text(preset::NAME).as_deref(), Some("Brass, fünf"));
    let (saved, findings) = state::read(&read.data(STATE).expect("a state"), 64).expect("a state");
    assert_eq!((saved, findings.len()), (state, 0));
    let other = Host::new();
    assert_eq!(other.load_whole(&whole), Ok(()));
    assert_eq!((name(&other), other.save()), ("Brass, fünf".to_owned(), host.save()));
    // One without a name keeps the name; one of another component, or whose state does not read, is refused.
    let text = other.save();
    let entries = |kind: u32, state: Entry<'_>| -> Held<_> {
        let entries = [
            (preset::KIND, Entry::Number(kind.cast_signed())),
            (preset::SUBTYPE, Entry::Number(SUBTYPE.cast_signed())),
            (preset::MANUFACTURER, Entry::Number(MANUFACTURER.cast_signed())),
            (STATE, state),
        ];
        foundation::dictionary(&entries).expect("a dictionary")
    };
    assert_eq!(other.load_whole(&entries(KIND, Entry::Data(&text))), Ok(()));
    assert_eq!(name(&other), "Brass, fünf");
    for whole in [
        entries(KIND + 1, Entry::Data(&text)),
        entries(KIND, Entry::Data(b"{}")),
        entries(KIND, Entry::Text("{}")),
    ] {
        assert_eq!(other.load_whole(&whole), Err(error::INVALID_PROPERTY_VALUE));
    }
    let null: *const c_void = ptr::null();
    let given = other.set(property::CLASS_INFO, scope::GLOBAL, 0, &null);
    assert_eq!(given, Err(error::INVALID_PROPERTY_VALUE));
    assert_eq!(other.save(), text);
    // The name alone, by the preset; there are none of the instance's own.
    let own = foundation::text("Piano").expect("a text");
    let named = |number, name| AuPreset { number, name };
    let set = |preset: AuPreset| other.set(property::PRESENT_PRESET, scope::GLOBAL, 0, &preset);
    other.told_properties();
    for told in [vec![renamed], vec![]] {
        assert_eq!(set(named(-1, own.raw())), Ok(()));
        assert_eq!((name(&other), other.told_properties()), ("Piano".to_owned(), told));
    }
    assert_eq!(set(named(0, own.raw())), Err(error::INVALID_PROPERTY_VALUE));
    assert_eq!(set(named(-1, ptr::null())), Ok(()));
    assert_eq!(name(&other), "Untitled");
}

#[test]
fn a_state_comes_after_what_was_set_before_it() {
    let state = pair();
    let host = active(&state);
    // Values that no render has taken give way to the state's, and one after it does not.
    host.move_at(id(LEVEL), 10.0, 100).expect("a parameter");
    host.move_at(id(LEVEL), 20.0, 200).expect("a parameter");
    host.take(&state::write(&state));
    host.move_at(id(FINE), 9.5, 0).expect("a parameter");
    assert_eq!([LEVEL, FINE].map(|name| host.value(id(name))), [Ok(78.0), Ok(9.5)]);
    host.midi([0x90, 60, 100], 0).expect("room");
    let block = host.block(2000);
    let messages = [(0, gives(FINE, 9.5, None)), (0, midi([0x90, 60, 100]))];
    assert_one(&block.channels[0], &hosted(&state, &messages, 2000).0[0]);
    assert_eq!([LEVEL, FINE].map(|name| host.value(id(name))), [Ok(78.0), Ok(9.5)]);
}

#[test]
fn a_state_gives_back_every_value_whatever_the_host_has_set_since() {
    // Of the parts one has a supplement, whose parameters there are then as well.
    let mut state = pair();
    state.parts_mut()[1].patch.supplement = Some(supplement());
    for ready in [false, true] {
        let host = Host::new();
        host.take(&state::write(&state));
        if ready {
            assert_eq!(host.activate(RATE), Ok(()));
        }
        let parameters = host.parameters();
        let of_a_supplement = PartParameter::of_name("supplement.op1.scaling_mode").expect("a parameter");
        assert!(parameters.contains(&Parameter::Part(1, of_a_supplement).id().bits()));
        for (place, id) in parameters.into_iter().enumerate() {
            let (info, name) = host.parameter(id).expect("a parameter");
            // Two values that lie well apart, and between the whole ones where a parameter takes no others,
            // which alone knows for which of them it takes them.
            let share = f32::from(u8::try_from(place * 37 % 100).expect("a small number")) / 250.0;
            let [first, second] =
                [0.1, 0.5].map(|from| (from + share).mul_add(info.max_value - info.min_value, info.min_value));
            assert_eq!(host.move_at(id, first, 0), Ok(()), "{name}");
            let (set, whole) = (host.value(id), host.save_whole().expect("a dictionary"));
            for value in [first, second] {
                assert_eq!(host.move_at(id, value, 0), Ok(()), "{name}");
                assert_eq!(host.load_whole(&whole), Ok(()), "{name}");
                assert_eq!(host.value(id), set, "{name}: {value}");
            }
        }
    }
}

#[test]
fn what_a_message_moves_is_told() {
    let host = active(&pair());
    let wheel = id(WHEEL);
    host.midi([0xb0, 1, 96], 10).expect("room");
    let block = host.block(64);
    assert_eq!(block.told, [wheel]);
    let value = host.value(wheel).expect("a value");
    assert!((f64::from(value) - 96.0 / 127.0).abs() < 1e-7);
    // The same again is no other value, and what the host sets itself it is not told.
    host.midi([0xb0, 1, 96], 0).expect("room");
    host.move_at(id(LEVEL), 5.0, 0).expect("a parameter");
    host.move_at(id(FINE), 5.0, 9).expect("a parameter");
    host.schedule(&[line(id("voice.feedback"), 0, 30, [0.0, 6.0])])
        .expect("room");
    assert_eq!(host.block(64).told, []);
    host.attend();
    assert_eq!(host.told_values(), []);
    // Of a message and a value of the host's in one render the later holds, and the host is told where
    // that is the message's.
    for (message, own, value, told) in [(10, 20, 0.25, vec![]), (20, 10, 1.0, vec![wheel])] {
        host.midi([0xb0, 1, 127], message).expect("room");
        host.move_at(wheel, 0.25, own).expect("a parameter");
        assert_eq!((host.block(64).told, host.value(wheel)), (told, Ok(value)));
    }
    // A voice's dump changes what no message names: the main thread tells that any may be another, once
    // the render shows what they are.
    let state = furnished(3);
    let voice = &state.memory[2].value().voice;
    let (dump, _) = syx::write_voice(voice, Channel::new(0).expect("a channel"), Export::default());
    host.sysex(&dump).expect("room");
    assert_eq!(host.value(id(LEVEL)), Ok(5.0));
    assert_eq!(host.block(64).told, []);
    assert_eq!(host.value(id(LEVEL)), Ok(52.0));
    host.attend();
    assert_eq!(host.told_values(), [abi::ANY_PARAMETER]);
    assert!(host.told_properties().contains(&(property::CLASS_INFO, scope::GLOBAL)));
    // Nothing waits any longer.
    host.attend();
    assert_eq!((host.told_values(), host.told_properties()), (vec![], vec![]));
}

#[test]
fn what_a_user_moves_is_told_to_the_listeners() {
    let host = Host::new();
    let (mut view, attend) = editor::of(host.own().cast()).expect("an instance that is open");
    let (level, own) = (named(LEVEL), id(LEVEL));
    assert_eq!(host.activate(RATE), Ok(()));
    host.told_moves();
    // Two values in one movement, of which the listeners hear on the main thread, once it is called.
    for edit in [
        Edit::Begin(level),
        Edit::Value(level, 40.7),
        Edit::Value(level, 62.3),
        Edit::End(level),
    ] {
        view.edit(edit);
    }
    assert_eq!(host.told_moves(), []);
    attend();
    let kinds = [
        abi::BEGIN_PARAMETER_CHANGE_GESTURE,
        abi::PARAMETER_VALUE_CHANGE,
        abi::END_PARAMETER_CHANGE_GESTURE,
    ];
    assert_eq!(host.told_moves(), kinds.map(|kind| (own, kind)));
    assert_eq!(host.value(own), Ok(narrowed(62.3)));
    attend();
    assert_eq!(host.told_moves(), []);
    // What a host that records it gives back in 32 bits is that value, and the plugin keeps all of its bits.
    let exact = |view: &mut View| {
        view.look();
        view.seen().value(level)
    };
    assert_eq!(exact(&mut view), Some(62.3));
    for _ in 0..3 {
        assert_eq!(host.move_at(own, narrowed(62.3), 0), Ok(()));
        host.block(64);
        host.attend();
        assert_eq!(exact(&mut view), Some(62.3));
    }
    // One of its own is another.
    assert_eq!(host.move_at(own, 50.5, 0), Ok(()));
    host.block(64);
    host.attend();
    assert_eq!(exact(&mut view), Some(50.5));
    assert_eq!(host.told_moves(), []);
}

#[test]
fn a_request_is_answered_with_a_dump() {
    // One longer than a packet of most kinds, and one that is short, with the render after the one in which
    // the main thread has seen the request.
    let state = furnished(40);
    let host = active(&state);
    let channel = Channel::new(0).expect("a channel");
    for (requested, bytes) in [(Requested::Voice, 163), (Requested::Bank, 4104)] {
        host.sysex(&syx::write_request(channel, requested)).expect("room");
        assert_eq!(host.block(64).sent, []);
        host.attend();
        let sent = host.block(64).sent;
        assert_eq!((sent.len(), sent[0].0, sent[0].1.len()), (1, 0, bytes));
        assert_eq!((sent[0].1[0], sent[0].1[bytes - 1]), (0xf0, 0xf7));
    }
    let (voice, _) = syx::write_voice(&state.parts()[0].patch.voice, channel, Export::default());
    host.sysex(&syx::write_request(channel, Requested::Voice))
        .expect("room");
    host.block(64);
    host.attend();
    assert_eq!(host.block(64).sent, [(0, voice)]);
    // Without a function that takes it, it goes nowhere.
    let none = abi::AuMidiOutputCallbackStruct {
        callback: None,
        user_data: ptr::null_mut(),
    };
    assert_eq!(
        host.set(property::MIDI_OUTPUT_CALLBACK, scope::GLOBAL, 0, &none),
        Ok(())
    );
    host.sysex(&syx::write_request(channel, Requested::Voice))
        .expect("room");
    host.block(64);
    host.attend();
    assert_eq!(host.block(64).sent, []);
}

#[test]
fn a_host_gives_the_format_and_the_room() {
    let host = Host::new();
    host.take(&state::write(&pair()));
    let format = host.format();
    let set = |format: AudioStreamBasicDescription| host.set(property::STREAM_FORMAT, scope::OUTPUT, 0, &format);
    for other in [
        AudioStreamBasicDescription {
            channels_per_frame: 1,
            ..format
        },
        AudioStreamBasicDescription {
            bits_per_channel: 16,
            ..format
        },
        AudioStreamBasicDescription {
            bytes_per_frame: 8,
            ..format
        },
        AudioStreamBasicDescription {
            format_flags: 0x9,
            ..format
        },
        AudioStreamBasicDescription { format_id: 1, ..format },
        AudioStreamBasicDescription {
            sample_rate: 0.0,
            ..format
        },
        AudioStreamBasicDescription {
            sample_rate: f64::NAN,
            ..format
        },
        AudioStreamBasicDescription {
            frames_per_packet: 2,
            ..format
        },
    ] {
        assert_eq!(set(other), Err(error::FORMAT_NOT_SUPPORTED), "{other:?}");
    }
    assert_eq!(host.format(), format);
    let rate = |rate: f64| host.set(property::SAMPLE_RATE, scope::OUTPUT, 0, &rate);
    let frames = |frames: u32| host.set(property::MAXIMUM_FRAMES_PER_SLICE, scope::GLOBAL, 0, &frames);
    for wrong in [0.0, -1.0, f64::INFINITY, f64::NAN] {
        assert_eq!(rate(wrong), Err(error::INVALID_PROPERTY_VALUE));
    }
    assert_eq!(frames(0), Err(error::INVALID_PROPERTY_VALUE));
    host.told_properties();
    // Another rate is another latency in seconds.
    let latency = || host.get::<f64>(property::LATENCY).expect("a latency");
    let before = latency();
    assert_eq!(rate(96_000.0), Ok(()));
    assert!(latency() > 0.0 && (latency() - before).abs() > 1e-9);
    let told = host.told_properties();
    for property in [
        (property::SAMPLE_RATE, scope::OUTPUT),
        (property::STREAM_FORMAT, scope::OUTPUT),
        (property::LATENCY, scope::GLOBAL),
    ] {
        assert!(told.contains(&property), "{property:?}");
    }
    assert_eq!((rate(96_000.0), host.told_properties()), (Ok(()), vec![]));
    // While the instance is ready for renders they stay as they are, which can be said again.
    assert_eq!((rate(RATE), frames(1000), host.initialize()), (Ok(()), Ok(()), Ok(())));
    assert_eq!(
        (rate(96_000.0), frames(1001)),
        (Err(error::INITIALIZED), Err(error::INITIALIZED))
    );
    let wide = AudioStreamBasicDescription {
        bytes_per_packet: 8,
        bytes_per_frame: 8,
        bits_per_channel: 64,
        ..host.format()
    };
    assert_eq!(set(wide), Err(error::INITIALIZED));
    assert_eq!((rate(RATE), frames(1000), set(host.format())), (Ok(()), Ok(()), Ok(())));
    assert_eq!(host.info(property::STREAM_FORMAT, scope::OUTPUT, 0), Ok((40, false)));
    assert_eq!(host.initialize(), Ok(()));
    // More frames than was said, another output than the first, and less room than the frames take.
    host.midi([0x90, 60, 100], 0).expect("room");
    assert_eq!(host.render(1001).result, error::TOO_MANY_FRAMES);
    assert_eq!(host.render_from(1, 64, 64).result, error::INVALID_ELEMENT);
    assert_eq!(host.render_from(0, 64, 63).result, error::PARAMETER);
    // No buffer, or more than there can be channels.
    for count in [0, 3] {
        host.channels.set(count);
        assert_eq!(host.render(64).result, error::PARAMETER);
    }
    host.channels.set(2);
    // The first of these is what the host finds, once.
    assert_eq!(host.get(property::LAST_RENDER_ERROR), Ok(error::TOO_MANY_FRAMES));
    assert_eq!(host.get(property::LAST_RENDER_ERROR), Ok(abi::OK));
    // More room than they take is as good, and none has the instance give its own.
    let given = host.render_from(0, 500, 700);
    assert_eq!(given.result, abi::OK);
    host.room.set(false);
    let own = host.block(500);
    let all: Vec<f64> = [given, own].map(|mut block| block.channels.swap_remove(0)).concat();
    let expected: Vec<f64> = hosted(&pair(), &[(0, midi([0x90, 60, 100]))], 1000).0[0]
        .iter()
        .map(|&x| f64::from(narrowed(x)))
        .collect();
    assert_one(&all, &expected);
}

#[test]
fn a_failure_is_told_once() {
    let host = active(&pair());
    assert_eq!(host.render(5000).result, error::TOO_MANY_FRAMES);
    host.attend();
    let failed = (property::LAST_RENDER_ERROR, scope::GLOBAL);
    assert_eq!(host.told_properties(), [failed]);
    assert_eq!(host.render(5000).result, error::TOO_MANY_FRAMES);
    host.attend();
    assert_eq!(host.told_properties(), []);
    assert_eq!(host.get(property::LAST_RENDER_ERROR), Ok(error::TOO_MANY_FRAMES));
    assert_eq!(host.render(5000).result, error::TOO_MANY_FRAMES);
    host.attend();
    assert_eq!(host.told_properties(), [failed]);
}

/// The supplement of a dump that is a seed of the fuzzing.
fn supplement() -> Supplement {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx/supplement.syx");
    let bytes = std::fs::read(path).expect("a seed");
    let found = syx::read(&bytes, Options::default()).find_map(|message| match message.result {
        Ok(Sysex::Dump(dump)) => match dump.content {
            Content::Supplement(found) => Some(*found),
            _ => None,
        },
        _ => None,
    });
    found.expect("a supplement")
}

#[test]
fn an_instance_prepares_itself_for_other_settings() {
    let host = active(&pair());
    host.midi([0x90, 60, 100], 0).expect("room");
    host.block(100);
    let parameters = host.parameters();
    // A state with three parts, one of them with a supplement, whose output is of one channel, and whose
    // latency is another.
    let mut other = with(pair(), "part.count", Value::Integer(3));
    other = with(other, "output.channels", Value::Choice(1));
    other = with(other, "output.kernel_s", Value::Number(0.002));
    let mut patch = other.parts()[2].patch.clone();
    patch.supplement = Some(supplement());
    assert!(other.set_patch(2, patch));
    let latency = host.get::<f64>(property::LATENCY).expect("a latency");
    host.take(&state::write(&other));
    let told = host.told_properties();
    for property in [
        (property::PARAMETER_LIST, scope::GLOBAL),
        (property::PARAMETER_INFO, scope::GLOBAL),
        (property::STREAM_FORMAT, scope::OUTPUT),
        (property::SUPPORTED_NUM_CHANNELS, scope::GLOBAL),
        (property::LATENCY, scope::GLOBAL),
    ] {
        assert!(told.contains(&property), "{property:?}");
    }
    assert!(host.get::<f64>(property::LATENCY).expect("a latency") < latency);
    assert_eq!(host.format().channels_per_frame, 1);
    let now = host.parameters();
    let third = named(LEVEL).id().bits() | 2 << 18;
    assert!(now.len() > parameters.len() && now.contains(&third));
    assert_eq!(host.value(third), Ok(0.0));
    // It is ready for renders, whether the host gives one buffer or two, and plays by the new state.
    for channels in [2, 1] {
        host.channels.set(channels);
        host.midi([0x90, 60, 100], 0).expect("room");
        let block = host.block(1000);
        assert_eq!(block.channels.len(), channels);
        assert!(!block.silent);
    }
    // A value of a part that has gone goes with it.
    host.move_at(third, 50.0, 0).expect("a parameter");
    host.take(&state::write(&pair()));
    assert_eq!(host.value(third), Err(error::INVALID_PARAMETER));
    assert_eq!(host.parameters(), parameters);
    // The same while no render is to come.
    host.uninitialize();
    host.told_properties();
    host.take(&state::write(&other));
    assert_eq!((host.parameters(), host.value(third)), (now, Ok(0.0)));
    assert!(
        host.told_properties()
            .contains(&(property::PARAMETER_LIST, scope::GLOBAL))
    );
    host.take(&state::write(&pair()));
    // More operators in as many parts, by a state and by a user, each with parameters of its own from then on.
    let list = (property::PARAMETER_LIST, scope::GLOBAL);
    let ninth = named("voice.op9.output_level").id().bits();
    let (mut view, attend) = editor::of(host.own().cast()).expect("an instance that is open");
    let number = settings::number_of("graph.operators").expect("a setting");
    for (operators, by_a_user) in [(9, false), (6, false), (9, true), (6, true)] {
        host.told_properties();
        let count = Value::Integer(operators);
        if by_a_user {
            view.look();
            view.set(number, count);
            attend();
        } else {
            host.take(&state::write(&with(pair(), "graph.operators", count)));
        }
        assert!(host.told_properties().contains(&list), "{operators} {by_a_user}");
        assert_eq!(host.parameters().contains(&ninth), operators == 9);
        let set = host.move_at(ninth, 40.0, 0);
        let (expected, value) = if operators == 9 {
            (Ok(()), Ok(40.0))
        } else {
            (Err(error::INVALID_PARAMETER), Err(error::INVALID_PARAMETER))
        };
        assert_eq!((set, host.value(ninth)), (expected, value), "{operators} {by_a_user}");
    }
    // Settings that the engine does not take leave it unready, until others come.
    let more = with(pair(), "voice.count", Value::Integer(1 << 30));
    host.take(&state::write(&more));
    assert_eq!(host.initialize(), Err(error::FAILED_INITIALIZATION));
    assert_eq!(host.render(64).result, NOT_READY);
    host.take(&state::write(&pair()));
    host.channels.set(2);
    assert_eq!(host.initialize(), Ok(()));
    host.take(&state::write(&more));
    assert_eq!(host.render(64).result, NOT_READY);
    host.take(&state::write(&pair()));
    assert_eq!(host.render(64).result, abi::OK);
    assert_eq!(host.initialize(), Ok(()));
    host.midi([0x90, 60, 100], 0).expect("room");
    assert!(!host.block(1000).silent);
}

#[test]
fn a_host_is_called_about_renders() {
    let host = active(&pair());
    assert_eq!(host.notify(true), Ok(()));
    host.block(100);
    // The host says that there was silence as it calls, as a render before may have left it.
    let silent = action::OUTPUT_IS_SILENCE;
    let before = action::PRE_RENDER | silent;
    assert_eq!(
        host.told_renders(),
        [(before, 100), (action::POST_RENDER | silent, 100)]
    );
    // Twice where it asked twice, about one that fails too, but not where the instance is not ready.
    assert_eq!(host.notify(true), Ok(()));
    host.midi([0x90, 60, 100], 0).expect("room");
    host.block(50);
    let twice = [before, before, action::POST_RENDER, action::POST_RENDER];
    assert_eq!(host.told_renders(), twice.map(|flags| (flags, 50)));
    assert_eq!(host.render_from(0, 64, 63).result, error::PARAMETER);
    let failed = action::POST_RENDER | action::POST_RENDER_ERROR | silent;
    let twice = [before, before, failed, failed];
    assert_eq!(host.told_renders(), twice.map(|flags| (flags, 64)));
    // It holds as the instance is taken down and up.
    host.uninitialize();
    host.render(64);
    assert_eq!(host.told_renders(), []);
    assert_eq!(host.initialize(), Ok(()));
    host.block(64);
    assert_eq!(host.told_renders().len(), 4);
    assert_eq!(host.notify(false), Ok(()));
    host.block(64);
    assert_eq!(host.told_renders(), []);
}

#[test]
fn a_listener_hears_until_it_is_removed() {
    let host = Host::new();
    let rate = |rate: f64| host.set(property::SAMPLE_RATE, scope::OUTPUT, 0, &rate);
    let heard = |host: &Host| {
        let told = host.told_properties();
        told.iter()
            .filter(|(property, _)| *property == property::SAMPLE_RATE)
            .count()
    };
    for by_what_it_is_given in [true, false] {
        assert_eq!((rate(50_000.0), heard(&host)), (Ok(()), 1));
        assert_eq!(host.listen(property::SAMPLE_RATE), Ok(()));
        assert_eq!((rate(60_000.0), heard(&host)), (Ok(()), 2));
        assert_eq!(host.unlisten(property::SAMPLE_RATE, by_what_it_is_given), Ok(()));
        assert_eq!((rate(70_000.0), heard(&host)), (Ok(()), 0));
        assert_eq!(host.listen(property::SAMPLE_RATE), Ok(()));
    }
    // By what one is given it alone is removed, and not another who has the same function called.
    let other = Host::new();
    assert_eq!(host.listen_for(property::SAMPLE_RATE, &other), Ok(()));
    assert_eq!(host.unlisten(property::SAMPLE_RATE, true), Ok(()));
    assert_eq!((rate(80_000.0), heard(&host), heard(&other)), (Ok(()), 0, 1));
}

/// What a call gives whose instance is none.
#[test]
fn no_instance_is_none() {
    let host = Host::new();
    let found = |selector| host.lookup(selector).expect("a function");
    // SAFETY: the selector's own type.
    let initialize =
        unsafe { core::mem::transmute::<abi::AudioComponentMethod, select::Initialize>(found(select::INITIALIZE)) };
    // SAFETY: as above.
    let render = unsafe { core::mem::transmute::<abi::AudioComponentMethod, select::Render>(found(select::RENDER)) };
    // SAFETY: the plugin's function, which looks whether there is an instance.
    let result: OsStatus = unsafe { initialize(ptr::null_mut()) };
    assert_eq!(result, error::PARAMETER);
    // SAFETY: as above.
    let result = unsafe { render(ptr::null_mut(), ptr::null_mut(), ptr::null(), 0, 0, ptr::null_mut()) };
    assert_eq!(result, error::PARAMETER);
}

#[test]
fn a_render_without_frames_takes_what_waits() {
    let state = pair();
    let host = active(&state);
    host.midi([0x90, 60, 100], 0).expect("room");
    host.move_at(id(LEVEL), 60.0, 0).expect("a parameter");
    let Block { channels, result, .. } = host.render(0);
    assert_eq!((channels, result), (vec![vec![], vec![]], abi::OK));
    let block = host.block(1000);
    let messages = [(0, gives(LEVEL, 60.0, None)), (0, midi([0x90, 60, 100]))];
    assert_one(&block.channels[0], &hosted(&state, &messages, 1000).0[0]);
}

/// A message of a render may move a parameter before the frame at which the host sets it to the value that it has as the
/// render begins, and that is no less the host's word for it.
#[test]
fn a_value_that_is_there_already_acts_at_its_frame() {
    // Mono, and poly again.
    let (mono, poly) = ([0xb0, 126, 1], [0xb0, 127, 0]);
    let modes = id("function.polyphony");
    for blocks in [&[400][..], &[100, 300], &[15, 385], &[7, 20, 373]] {
        let after = |messages: &[(u32, [u8; 3])], values: &[(u32, f32)]| {
            let host = active(&pair());
            assert_eq!(host.value(modes), Ok(0.0));
            let mut from = 0;
            for &length in blocks {
                let frame = |at: u32| at.checked_sub(from).filter(|at| *at < length);
                // Each in the order of the frames: the host's calls are.
                for at in 0..length {
                    for (_, bytes) in messages.iter().filter(|own| frame(own.0) == Some(at)) {
                        host.midi(*bytes, at).expect("room");
                    }
                    for (_, value) in values.iter().filter(|own| frame(own.0) == Some(at)) {
                        host.move_at(modes, *value, at).expect("a parameter");
                    }
                }
                host.block(length);
                from += length;
            }
            host.value(modes).expect("a value")
        };
        assert_eq!(after(&[(10, mono)], &[]), 1.0);
        assert_eq!(after(&[(10, mono)], &[(20, 0.0)]), 0.0, "{blocks:?}");
        assert_eq!(after(&[(10, mono)], &[(5, 0.0)]), 1.0, "{blocks:?}");
        // Between two messages, and once more after both.
        let messages = [(10, mono), (30, mono)];
        assert_eq!(after(&messages, &[(20, 0.0)]), 1.0, "{blocks:?}");
        assert_eq!(after(&messages, &[(20, 0.0), (40, 0.0)]), 0.0, "{blocks:?}");
        assert_eq!(
            after(&[(10, mono), (30, poly)], &[(20, 1.0), (40, 1.0)]),
            1.0,
            "{blocks:?}"
        );
    }
}

// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plugin through CLAP's binary interface (docs/DESIGN.md §7.1), as a host drives it: what
//! the library and an instance say of themselves; what each kind of event does, beside
//! `keptone-host`, which is given the same as messages, in 64 bits and in 32, in blocks of any
//! length; what the plugin sends back, and what it has the host do; its state through streams
//! that move a few bytes at once; events that no host should send; and that the audio thread
//! never calls the allocator, whatever it is sent.

mod simulator;

use core::ffi::CStr;
use core::sync::atomic::{AtomicI64, Ordering};
use std::path::Path;

use keptone_clap::{abi, clap_entry};
use keptone_engine::engine::{Key, Notes, Played};
use keptone_host::io::{Expression, Message, Output};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::Plugin;
use keptone_model::id::{Kind, PartParameter};
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::syx::{self, Channel, Export, Requested};
use simulator::{Event, Format, Role, Seen, Simulator, elsewhere, string};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// A string of the library's.
fn text(raw: *const core::ffi::c_char) -> String {
    assert!(!raw.is_null());
    // SAFETY: a string of the descriptor's, which ends.
    unsafe { CStr::from_ptr(raw) }.to_str().expect("UTF-8").to_owned()
}

#[test]
fn the_library_says_what_it_holds() {
    assert_eq!(clap_entry.clap_version, abi::VERSION);
    let get = clap_entry.get_factory.expect("an entry");
    // SAFETY: the entry's function, with a string that ends.
    assert!(unsafe { get(c"clap.preset-discovery-factory/2".as_ptr()) }.is_null());
    // SAFETY: as above, or null.
    assert!(unsafe { get(core::ptr::null()) }.is_null());
    // SAFETY: as above.
    let factory = unsafe { get(abi::PLUGIN_FACTORY_ID.as_ptr()) }.cast::<abi::PluginFactory>();
    // SAFETY: the factory of that identifier.
    let table = unsafe { factory.as_ref() }.expect("a factory");
    // SAFETY: the factory's function.
    assert_eq!(unsafe { table.get_plugin_count.expect("a factory")(factory) }, 1);
    let describe = table.get_plugin_descriptor.expect("a factory");
    // SAFETY: as above.
    assert!(unsafe { describe(factory, 1) }.is_null());
    // SAFETY: as above.
    let descriptor = unsafe { describe(factory, 0) };
    // SAFETY: the plugin's descriptor, which the library keeps.
    let descriptor = unsafe { descriptor.as_ref() }.expect("a descriptor");
    assert_eq!(text(descriptor.id), "jp.yumakakei.keptone");
    assert_eq!(text(descriptor.name), "Keptone");
    assert_eq!(text(descriptor.version), env!("CARGO_PKG_VERSION"));
    assert_eq!(text(descriptor.vendor), "Yuma Kakei");
    let page = "https://github.com/yumakakei/keptone";
    assert_eq!([descriptor.url, descriptor.manual_url].map(text), [page; 2]);
    assert_eq!(text(descriptor.support_url), format!("{page}/issues"));
    assert_ne!(text(descriptor.description), "");
    // SAFETY: the features, a null pointer after the last.
    let features = unsafe { descriptor.features.cast::<[*const core::ffi::c_char; 4]>().read() };
    assert_eq!(
        features[..3].iter().map(|&raw| text(raw)).collect::<Vec<_>>(),
        ["instrument", "synthesizer", "stereo"]
    );
    assert!(features[3].is_null());
    let create = table.create_plugin.expect("a factory");
    // SAFETY: the factory's function; it makes nothing without a host, or of another identifier.
    assert!(unsafe { create(factory, core::ptr::null(), descriptor.id) }.is_null());
    let host = Simulator::new();
    assert!(host.makes(c"jp.yumakakei.keptone") && !host.makes(c"jp.yumakakei.kiral"));
}

#[test]
fn an_instance_has_its_ports() {
    let host = Simulator::new();
    let (plugin, table) = host.raw();
    // SAFETY: no extension of that identifier, whose type is any.
    assert!(unsafe { host.extension::<abi::PluginLatency>(c"clap.render") }.is_none());
    // SAFETY: the plugin's function; null is no identifier.
    assert!(unsafe { table.get_extension.expect("a plugin")(plugin, core::ptr::null()) }.is_null());
    // SAFETY: the type of that identifier.
    let audio: abi::PluginAudioPorts = unsafe { host.extension(abi::EXT_AUDIO_PORTS) }.expect("ports");
    let count = audio.count.expect("a table");
    // SAFETY: the plugin's function, with the plugin.
    assert_eq!([true, false].map(|input| unsafe { count(plugin, input) }), [0, 1]);
    let get = audio.get.expect("a table");
    let port = |place, input| {
        let mut port = core::mem::MaybeUninit::<abi::AudioPortInfo>::uninit();
        // SAFETY: the plugin's function, with the plugin and room for an answer.
        let given = unsafe { get(plugin, place, input, port.as_mut_ptr()) };
        // SAFETY: the plugin says that it has written it.
        given.then(|| unsafe { port.assume_init() })
    };
    assert!(port(1, false).is_none() && port(0, true).is_none());
    let output = port(0, false).expect("a port");
    assert_eq!((output.id, output.channel_count), (0, 2));
    assert_eq!(
        (string(&output.name), text(output.port_type)),
        ("Output".to_owned(), "stereo".to_owned())
    );
    assert_eq!((output.flags, output.in_place_pair), (0b111, abi::INVALID_ID));
    // SAFETY: the type of that identifier.
    let notes: abi::PluginNotePorts = unsafe { host.extension(abi::EXT_NOTE_PORTS) }.expect("ports");
    let count = notes.count.expect("a table");
    // SAFETY: the plugin's function, with the plugin.
    assert_eq!([true, false].map(|input| unsafe { count(plugin, input) }), [1, 1]);
    let get = notes.get.expect("a table");
    let ports = [true, false].map(|input| {
        let mut port = core::mem::MaybeUninit::<abi::NotePortInfo>::uninit();
        // SAFETY: the plugin's function, with the plugin and room for an answer.
        assert!(!unsafe { get(plugin, 1, input, port.as_mut_ptr()) });
        // SAFETY: as above.
        assert!(unsafe { get(plugin, 0, input, port.as_mut_ptr()) });
        // SAFETY: the plugin says that it has written it.
        let port = unsafe { port.assume_init() };
        (string(&port.name), port.supported_dialects, port.preferred_dialect)
    });
    assert_eq!(ports, [("Notes".to_owned(), 0b1111, 1), ("Dumps".to_owned(), 2, 2)]);
    // SAFETY: the type of that identifier.
    let tail: abi::PluginTail = unsafe { host.extension(abi::EXT_TAIL) }.expect("a tail");
    // SAFETY: the plugin's function, with the plugin.
    assert_eq!(unsafe { tail.get.expect("a table")(plugin) }, 0x7fff_ffff);
    // SAFETY: the type of that identifier.
    let voices: abi::PluginVoiceInfo = unsafe { host.extension(abi::EXT_VOICE_INFO) }.expect("voices");
    let mut info = abi::VoiceInfo {
        voice_count: 0,
        voice_capacity: 0,
        flags: 0,
    };
    // SAFETY: the type of that identifier.
    let late: abi::PluginLatency = unsafe { host.extension(abi::EXT_LATENCY) }.expect("a latency");
    // SAFETY: the plugin's function, with the plugin.
    let latency = || unsafe { late.get.expect("a table")(plugin) };
    assert_eq!(latency(), 0);
    assert!(host.activate(RATE));
    // SAFETY: the plugin's function, with the plugin and room for an answer.
    assert!(unsafe { voices.get.expect("a table")(plugin, &raw mut info) });
    assert_eq!((info.voice_count, info.voice_capacity, info.flags), (16, 16, 1));
    let hosted = Plugin::new();
    hosted.activate(RATE).expect("an active plugin");
    assert_eq!(Some(u64::from(latency())), hosted.latency());
    assert!(latency() > 0);
    host.deactivate();
}

/// The channels and the type of the output's port.
fn output_port(host: &Simulator) -> (u32, String) {
    let (plugin, _) = host.raw();
    // SAFETY: the type of that identifier.
    let audio: abi::PluginAudioPorts = unsafe { host.extension(abi::EXT_AUDIO_PORTS) }.expect("ports");
    let mut port = core::mem::MaybeUninit::<abi::AudioPortInfo>::uninit();
    // SAFETY: the plugin's function, with the plugin and room for an answer.
    assert!(unsafe { audio.get.expect("a table")(plugin, 0, false, port.as_mut_ptr()) });
    // SAFETY: the plugin says that it has written it.
    let port = unsafe { port.assume_init() };
    (port.channel_count, text(port.port_type))
}

/// The state in which the output has one channel.
fn mono(mut state: State) -> State {
    let number = settings::number_of("output.channels").expect("a setting");
    assert!(state.set_setting(number, Value::Choice(1)));
    state
}

#[test]
fn a_plugin_of_one_channel_gives_one() {
    let state = mono(pair());
    let mut host = Simulator::new();
    assert_eq!(output_port(&host), (2, "stereo".to_owned()));
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    assert_eq!(output_port(&host), (1, "mono".to_owned()));
    assert!(host.activate(RATE));
    host.channels = 1;
    let start = Message::NoteOn {
        channel: 0,
        key: key(60),
        velocity: 127.0,
        id: None,
        tuning: 0.0,
    };
    let block = host.block(&[Event::note(abi::EVENT_NOTE_ON, 0, -1, [0, 60], 1.0)], 3000);
    let (expected, _) = hosted(&state, &[(0, start)], 3000);
    assert_eq!(block.channels.len(), 1);
    assert_one(&block.channels[0], &expected[0], 1e-9);
    host.deactivate();
}

#[test]
fn a_host_that_cannot_take_other_channels_is_not_asked_to() {
    let host = Simulator::new();
    // What the host has seen, by which it is then told of changes.
    host.count();
    host.seen.fixed.store(true, Ordering::Relaxed);
    assert!(host.load(state::write(&mono(State::new())).as_bytes(), 4096, usize::MAX));
    assert_eq!(Seen::list(&host.seen.ports), []);
    assert_eq!(
        Seen::list(&host.seen.rescans),
        [abi::PARAM_RESCAN_VALUES, abi::PARAM_RESCAN_ALL]
    );
}

#[test]
fn a_call_from_another_thread_is_told_of_once() {
    let host = Simulator::new();
    let state = state::write(&State::new());
    for _ in 0..3 {
        assert!(elsewhere(|| !host.load(b"{}", 1, usize::MAX)));
    }
    let lines = Seen::list(&host.seen.lines);
    let severities: Vec<i32> = lines.iter().map(|&(severity, _)| severity).collect();
    assert_eq!(
        severities,
        [
            abi::LOG_HOST_MISBEHAVING,
            abi::LOG_ERROR,
            abi::LOG_ERROR,
            abi::LOG_ERROR
        ],
        "{lines:?}"
    );
    assert!(host.load(state.as_bytes(), 4096, usize::MAX));
    assert_eq!(Seen::list(&host.seen.lines), []);
}

/// Every parameter that a host sees of two parts.
fn parameters() -> Vec<Parameter> {
    (0..Parameter::count(Extent::new(2, 6)))
        .map(|place| Parameter::at(place, Extent::new(2, 6)).expect("a parameter"))
        .collect()
}

/// The identifier of a parameter of the first part, by its name.
fn id(name: &str) -> u32 {
    named(name).id().bits()
}

/// A parameter of the first part, by its name.
fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).expect("a parameter"))
}

#[test]
fn a_host_sees_every_parameter() {
    let host = Simulator::new();
    let all = parameters();
    assert_eq!(host.count(), u32::try_from(all.len()).expect("a few hundred"));
    assert!(host.info(host.count()).is_none() && host.info(u32::MAX).is_none());
    for (place, &parameter) in (0..).zip(&all) {
        let info = host.info(place).expect("a parameter");
        let label = format!("{parameter:?}");
        assert_eq!(info.id, parameter.id().bits(), "{label}");
        assert_eq!(string(&info.name), parameter.name(), "{label}");
        assert_eq!(string(&info.module), parameter.path(), "{label}");
        assert_eq!((info.min_value, info.max_value), parameter.range(), "{label}");
        assert_eq!(info.default_value.to_bits(), parameter.initial().to_bits(), "{label}");
        assert!(
            (info.min_value..=info.max_value).contains(&info.default_value),
            "{label}"
        );
        assert!(info.cookie.is_null());
        let has = |flag: u32| info.flags & flag != 0;
        assert!(has(abi::PARAM_IS_AUTOMATABLE), "{label}");
        assert_eq!(has(abi::PARAM_IS_MODULATABLE), parameter.is_number(), "{label}");
        assert_eq!(has(abi::PARAM_IS_STEPPED), !parameter.is_number(), "{label}");
        let words = matches!(parameter.kind(), Kind::Choice(_) | Kind::Switch);
        assert_eq!(has(abi::PARAM_IS_ENUM), words, "{label}");
        // The LFO is the part's by default, and a supplement no part's.
        let per_note = 0b1111 << 11;
        let expected = if parameter.is_modulated_by_notes(false) {
            per_note
        } else {
            0
        };
        assert_eq!(info.flags & per_note, expected, "{label}");
        assert_eq!(
            has(abi::PARAM_IS_HIDDEN),
            string(&info.module).contains("upplement"),
            "{label}"
        );
        // Its value is what Keptone starts with, and every value reads back from its text.
        let value = host.value(info.id).expect("a value");
        assert_eq!(value.to_bits(), info.default_value.to_bits(), "{label}");
        for value in [info.min_value, info.max_value, info.default_value] {
            let text = host.text(info.id, value, 256).expect("a text");
            assert_eq!(text, parameter.text(value), "{label}");
            let read = host.read(info.id, &text).expect("a value");
            assert!((read - value).abs() < 1e-3, "{label}: {read} for {text}");
        }
    }
    // One that there is not, texts that say nothing, and rooms too small for one: a text is cut
    // between two characters.
    assert!(host.value(id("part.on") | 7 << 18).is_none() && host.value(u32::MAX).is_none());
    assert!(host.text(id("part.on") | 1 << 18, 1.0, 64).is_some());
    assert!(host.text(id("part.on") | 2 << 18, 1.0, 64).is_none());
    assert!(host.text(u32::MAX, 0.0, 64).is_none() && host.read(u32::MAX, "1").is_none());
    assert!(host.read(id("voice.algorithm"), "none").is_none());
    let level = id("voice.op1.output_level");
    assert_eq!(host.text(level, 12.25, 5).as_deref(), Some("12.2"));
    assert_eq!(host.text(level, 12.25, 1).as_deref(), Some(""));
    assert!(host.text(level, 12.25, 0).is_none() && host.text(level, f64::NAN, 9).is_none());
}

/// What `keptone-host` sends.
#[derive(Debug, Default)]
struct Words {
    ended: Vec<(u32, Played)>,
    set: Vec<(u32, u32, f64)>,
}

impl Output for Words {
    fn ended(&mut self, sample: u32, note: &Played) {
        self.ended.push((sample, *note));
    }

    fn set(&mut self, sample: u32, parameter: Parameter, value: f64) {
        self.set.push((sample, parameter.id().bits(), value));
    }

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// A block that `keptone-host` renders of messages, in a state.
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
fn assert_one(given: &[f64], expected: &[f64], within: f64) {
    assert_eq!(given.len(), expected.len());
    assert!(expected.iter().any(|x| x.abs() > 0.05), "a signal that is heard");
    for (n, (a, b)) in given.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= within, "sample {n}: {a} against {b}");
    }
}

/// A state whose first part has two operators, one modulating the other, and whose notes end
/// soon.
fn pair() -> State {
    let mut state = State::new();
    let part = &mut state.parts_mut()[0];
    for (name, value) in [
        ("voice.op2.output_level", 78.0),
        ("voice.op2.coarse", 2.0),
        ("voice.op1.eg.rate.4", 85.0),
        ("voice.op1.velocity_sensitivity", 4.0),
        ("voice.op2.velocity_sensitivity", 3.0),
        ("function.modulation_wheel.range", 99.0),
        ("function.aftertouch.range", 99.0),
        ("function.aftertouch.assign.pitch", 1.0),
        ("function.breath_controller.range", 80.0),
        ("function.breath_controller.assign.pitch", 1.0),
        ("function.foot_controller.range", 60.0),
        ("function.foot_controller.assign.pitch", 1.0),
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

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// The notes of an identifier.
fn of(id: u64) -> Notes {
    Notes {
        id: Some(id),
        ..Notes::ALL
    }
}

#[test]
#[expect(clippy::too_many_lines, reason = "each event stands beside its message")]
fn every_event_does_what_its_message_does() {
    let state = pair();
    let host = Simulator::new();
    assert!(host.load(state::write(&state).as_bytes(), 1 << 20, usize::MAX));
    assert!(host.activate(RATE));
    let level = named("voice.op2.output_level");
    let fine = named("voice.op2.fine");
    let start = |key: u8, id: u32, velocity| Message::NoteOn {
        channel: 0,
        key: self::key(key),
        velocity,
        id: Some(id),
        tuning: 0.0,
    };
    let express = |expression, value| Message::Expression {
        notes: of(7),
        expression,
        value,
    };
    let dump = {
        let mut voice = state.parts()[0].patch.voice.clone();
        voice.operators[0].coarse = keptone_model::voice::Value::new(2.0).expect("a ratio");
        syx::write_voice(&voice, Channel::new(0).expect("a channel"), Export::default()).0
    };
    let pairs: Vec<(Event, (u32, Message<'_>))> = vec![
        (
            Event::note(abi::EVENT_NOTE_ON, 3, 7, [0, 60], 0.75),
            (3, start(60, 7, 95.25)),
        ),
        (
            Event::note(abi::EVENT_NOTE_ON, 100, -1, [0, 67], 0.5),
            (
                100,
                Message::NoteOn {
                    channel: 0,
                    key: key(67),
                    velocity: 63.5,
                    id: None,
                    tuning: 0.0,
                },
            ),
        ),
        (
            Event::expression(200, abi::EXPRESSION_TUNING, 7, 1.5),
            (200, express(Expression::Tuning, 1.5)),
        ),
        (
            Event::expression(300, abi::EXPRESSION_VOLUME, 7, 0.5),
            (300, express(Expression::Volume, 0.5)),
        ),
        (
            Event::expression(400, abi::EXPRESSION_PRESSURE, 7, 0.3),
            (400, express(Expression::Pressure, 0.3)),
        ),
        (
            Event::expression(500, abi::EXPRESSION_VIBRATO, 7, 0.4),
            (500, express(Expression::Vibrato, 0.4)),
        ),
        (
            Event::expression(600, abi::EXPRESSION_EXPRESSION, 7, 0.5),
            (600, express(Expression::Expression, 0.5)),
        ),
        (
            Event::expression(700, abi::EXPRESSION_BRIGHTNESS, 7, 0.6),
            (700, express(Expression::Brightness, 0.6)),
        ),
        (
            Event::value(800, level.id().bits(), 70.25),
            (
                800,
                Message::Set {
                    parameter: level,
                    value: 70.25,
                },
            ),
        ),
        (
            // Of the part's, which the note at the end has too.
            Event::modulation(900, fine.id().bits(), -1, 25.5),
            (
                900,
                Message::Modulate {
                    parameter: fine,
                    notes: None,
                    amount: 25.5,
                },
            ),
        ),
        (
            Event::modulation(1000, level.id().bits(), 7, 9.0),
            (
                1000,
                Message::Modulate {
                    parameter: level,
                    notes: Some(of(7)),
                    amount: 9.0,
                },
            ),
        ),
        (
            Event::midi(1500, [0xe0, 0x11, 0x60]),
            (
                1500,
                Message::Midi {
                    group: 0,
                    bytes: [0xe0, 0x11, 0x60],
                },
            ),
        ),
        (
            Event::packet(1700, [0x4060_3c00, 0xa000_0000, 0, 0]),
            (1700, Message::Packet([0x4060_3c00, 0xa000_0000, 0, 0])),
        ),
        (
            Event::note(abi::EVENT_NOTE_OFF, 2000, 7, [-1, -1], 0.2),
            (2000, Message::NoteOff(of(7))),
        ),
        (
            Event::sysex(2100, &dump),
            (2100, Message::Sysex { group: 0, bytes: &dump }),
        ),
        (
            Event::note(abi::EVENT_NOTE_CHOKE, 2600, -1, [0, 67], 0.0),
            (2600, Message::Choke(Notes::on(0, key(67)))),
        ),
        (
            Event::midi(2700, [0x90, 72, 90]),
            (
                2700,
                Message::Midi {
                    group: 0,
                    bytes: [0x90, 72, 90],
                },
            ),
        ),
    ];
    let (events, messages): (Vec<Event>, Vec<(u32, Message<'_>)>) = pairs.into_iter().unzip();
    let samples = 30_000;
    let (expected, words) = hosted(&state, &messages, 30_000);
    // In one block, which the plugin takes in pieces.
    let whole = host.block(&events, samples);
    assert_one(&whole.channels[0], &expected[0], 1e-9);
    assert_one(&whole.channels[1], &expected[1], 1e-9);
    assert_eq!(whole.status, abi::PROCESS_CONTINUE);
    // The notes that end, by what the host called them, and the bend, which is not to be recorded.
    let ends: Vec<Event> = words
        .ended
        .iter()
        .map(|(at, note)| {
            let id = note.id.map_or(-1, |id| i32::try_from(id).expect("an identifier"));
            Event::note(abi::EVENT_NOTE_END, *at, id, [0, i16::from(note.key.get())], 0.0)
        })
        .collect();
    assert_eq!(ends.len(), 2);
    let sent = |of: fn(&Event) -> bool| whole.sent.iter().filter(|event| of(event)).cloned().collect::<Vec<_>>();
    assert_eq!(sent(|event| matches!(event, Event::Note(_))), ends);
    let values = sent(|event| matches!(event, Event::Value(_)));
    let expected_values: Vec<Event> = words
        .set
        .iter()
        .map(|&(at, id, value)| {
            let Event::Value(mut event) = Event::value(at, id, value) else {
                unreachable!("a value")
            };
            event.header.flags = abi::EVENT_DONT_RECORD;
            Event::Value(event)
        })
        .collect();
    assert_eq!(values, expected_values);
    assert_eq!(values.len(), 1);
    assert_eq!(whole.sent.len(), 3);
    // In blocks of any length, in 64 bits and in 32.
    for (format, within) in [(Format::Wide, 1e-9), (Format::Narrow, 1e-7)] {
        host.reset();
        host.deactivate();
        assert!(host.load(state::write(&state).as_bytes(), 1 << 20, usize::MAX));
        assert!(host.activate(RATE));
        let mut channels = [Vec::new(), Vec::new()];
        let mut from = 0;
        for length in [1, 7, 90, 700, 1024, 1025, 3000, 1, 24_152] {
            let events: Vec<Event> = events
                .iter()
                .filter(|event| (from..from + length).contains(&event.header().time))
                .map(|event| event.moved(from))
                .collect();
            let block = host.render(&events, length, format, usize::MAX);
            for (channel, rendered) in channels.iter_mut().zip(&block.channels) {
                channel.extend_from_slice(rendered);
            }
            from += length;
        }
        assert_eq!(from, samples);
        assert_one(&channels[0], &expected[0], within);
        assert_one(&channels[1], &expected[1], within);
    }
    host.deactivate();
}

#[test]
fn what_is_not_for_the_plugin_is_passed_over() {
    let state = pair();
    let mut other = state.parts()[0].patch.voice.clone();
    other.operators[0].coarse = keptone_model::voice::Value::new(3.0).expect("a ratio");
    let (dump, _) = syx::write_voice(&other, Channel::new(0).expect("a channel"), Export::default());
    let start = Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 60], 1.0);
    let at = 200;
    let Event::Note(note) = Event::note(abi::EVENT_NOTE_ON, at, 2, [0, 72], 1.0) else {
        unreachable!("a note")
    };
    let Event::Midi(midi) = Event::midi(at, [0x90, 72, 100]) else {
        unreachable!("a message")
    };
    let Event::Sysex(sysex, bytes) = Event::sysex(at, &dump) else {
        unreachable!("a dump")
    };
    let Event::Packet(packet) = Event::packet(at, [0x4090_4800, 0xffff_0000, 0, 0]) else {
        unreachable!("a packet")
    };
    // Of another space than CLAP's own, of another port, or of a channel that there is not; an
    // expression that Keptone does not have, CLAP's pan; and a dump that says where nothing lies.
    let mut spaced = note;
    spaced.header.space_id = 1;
    let events = [
        Event::Note(spaced),
        Event::Note(abi::NoteEvent { port_index: 1, ..note }),
        Event::Note(abi::NoteEvent { channel: 16, ..note }),
        Event::expression(at, 1, 1, 1.0),
        Event::Midi(abi::MidiEvent { port_index: 1, ..midi }),
        Event::Packet(abi::Midi2Event {
            port_index: 1,
            ..packet
        }),
        Event::Sysex(abi::SysexEvent { port_index: 1, ..sysex }, bytes),
        Event::Sysex(
            abi::SysexEvent {
                buffer: core::ptr::null(),
                ..sysex
            },
            Vec::new(),
        ),
    ];
    let play = |events: &[Event]| {
        let host = Simulator::new();
        assert!(host.load(state::write(&state).as_bytes(), 1 << 20, usize::MAX));
        assert!(host.activate(RATE));
        let block = host.block(events, 3000);
        host.deactivate();
        block
    };
    let expected = play(core::slice::from_ref(&start));
    for event in events {
        let given = play(&[start.clone(), event]);
        assert_one(&given.channels[0], &expected.channels[0], 1e-9);
        assert_eq!(given.sent, expected.sent);
    }
}

#[test]
fn an_event_beyond_its_block_acts_where_the_next_begins() {
    let state = pair();
    let on = |time| [Event::note(abi::EVENT_NOTE_ON, time, 1, [0, 60], 1.0)];
    let play = |events: &[Event], later: &[Event]| {
        let host = Simulator::new();
        assert!(host.load(state::write(&state).as_bytes(), 1 << 20, usize::MAX));
        assert!(host.activate(RATE));
        // More than a piece, whose last one has it.
        let mut channel = host.block(events, 1100);
        let rest = host.block(later, 2000);
        host.deactivate();
        channel.channels[0].extend_from_slice(&rest.channels[0]);
        channel.channels.swap_remove(0)
    };
    let next = play(&[], &on(0));
    for time in [1100, 5000] {
        assert_one(&play(&on(time), &[]), &next, 1e-9);
    }
}

#[test]
fn a_value_beyond_its_scale_is_told_at_the_scale_s_end() {
    let host = Simulator::new();
    assert!(host.activate(RATE));
    let change = [0xf0, 0x43, 0x10, 0x00, 0x00, 120, 0xf7];
    let sent = host.block(&[Event::sysex(5, &change)], 64).sent;
    let [Event::Value(event)] = &sent[..] else {
        panic!("{sent:?}");
    };
    let told = (event.header.time, event.param_id, event.value);
    assert_eq!(told, (5, id("voice.op6.eg.rate.1"), 99.0));
    host.deactivate();
}

#[test]
fn what_the_reader_finds_is_in_the_host_s_log() {
    // A dump cut short, in a block's first piece, or in a flush: the plugin asks for the main
    // thread, whichever pieces come after.
    let short = [0xf0, 0x43, 0x00, 0x00, 0x01, 0x1b, 0xf7];
    let host = Simulator::new();
    assert!(host.activate(RATE));
    Seen::taken(&host.seen.callbacks);
    host.block(&[Event::sysex(5, &short)], 3000);
    assert!(host.attend());
    host.flush(&[Event::sysex(0, &short)], Role::Audio);
    assert!(host.attend());
    let lines = Seen::list(&host.seen.lines);
    assert_eq!(lines.len(), 2, "{lines:?}");
    for (severity, line) in lines {
        assert_eq!(severity, abi::LOG_WARNING);
        assert!(
            line.starts_with("Keptone: a system-exclusive message that came: "),
            "{line}"
        );
    }
    host.deactivate();
}

#[test]
fn a_plugin_sleeps_once_nothing_sounds() {
    let host = Simulator::new();
    assert!(host.load(state::write(&pair()).as_bytes(), 4096, usize::MAX));
    assert!(host.activate(RATE));
    assert_eq!(host.block(&[], 256).status, abi::PROCESS_SLEEP);
    let on = Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 60], 1.0);
    let off = Event::note(abi::EVENT_NOTE_OFF, 100, 1, [0, 60], 0.0);
    let block = host.render(&[on, off], 256, Format::Narrow, usize::MAX);
    assert_eq!(block.status, abi::PROCESS_CONTINUE);
    let mut blocks = 0;
    let last = loop {
        let block = host.render(&[], 256, Format::Narrow, usize::MAX);
        blocks += 1;
        // What 32 bits hold as a subnormal alone is 0.
        let smallest = f64::from(f32::MIN_POSITIVE);
        assert!(block.channels[0].iter().all(|x| *x == 0.0 || x.abs() >= smallest));
        if block.status == abi::PROCESS_SLEEP {
            break block;
        }
        assert!(blocks < 1000, "a note that does not end");
    };
    assert!(blocks > 1 && last.channels[0].last() == Some(&0.0));
    // A reset stops at once what sounds.
    host.block(&[Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 60], 1.0)], 256);
    host.reset();
    let block = host.block(&[], 256);
    assert_eq!(block.status, abi::PROCESS_SLEEP);
    assert!(block.channels[0].iter().all(|&x| x == 0.0));
    host.deactivate();
}

#[test]
fn a_plugin_that_sleeps_is_woken_for_what_changes() {
    let host = Simulator::new();
    assert!(host.activate(RATE));
    let status = |samples| host.block(&[], samples).status;
    let bend = |value| [Event::value(0, id("controller.bend"), value)];
    // It takes where everything stands with the first call.
    assert_eq!(status(0), abi::PROCESS_SLEEP);
    assert_eq!(status(256), abi::PROCESS_SLEEP);
    Seen::taken(&host.seen.processes);
    // A flush that changes something asks for blocks until it is there, in its line.
    host.flush(&bend(0.5), Role::Audio);
    assert_eq!(Seen::taken(&host.seen.processes), 1);
    assert_eq!(status(400), abi::PROCESS_CONTINUE);
    assert_eq!(status(400), abi::PROCESS_SLEEP);
    // One that changes nothing asks for none.
    host.flush(&bend(0.5), Role::Audio);
    assert_eq!(Seen::taken(&host.seen.processes), 0);
    assert_eq!(status(4), abi::PROCESS_SLEEP);
    // And a block without samples says so itself.
    assert_eq!(host.block(&bend(1.0), 0).status, abi::PROCESS_CONTINUE);
    assert_eq!(status(400), abi::PROCESS_CONTINUE);
    assert_eq!(status(400), abi::PROCESS_SLEEP);
    host.deactivate();
}

#[test]
fn the_time_for_which_a_plugin_sleeps_goes_by() {
    // A note whose pitch follows an LFO that no key starts anew, after a sleep.
    let mut state = pair();
    let voice = &mut state.parts_mut()[0].patch.voice;
    voice.lfo.sync = false;
    voice.lfo.speed = keptone_model::voice::Value::new(40.0).expect("a speed");
    voice.lfo.pitch_depth = keptone_model::voice::Value::new(99.0).expect("a depth");
    voice.pitch_sensitivity = keptone_model::voice::Value::new(7.0).expect("a sensitivity");
    let text = state::write(&state);
    let slept = 10_000;
    let played = |steady, rest: &dyn Fn(&Simulator)| {
        let mut host = Simulator::new();
        host.steady = AtomicI64::new(steady);
        assert!(host.load(text.as_bytes(), 4096, usize::MAX));
        assert!(host.activate(RATE));
        assert_eq!(host.block(&[], 256).status, abi::PROCESS_SLEEP);
        rest(&host);
        let note = Event::note(abi::EVENT_NOTE_ON, 0, 1, [0, 60], 1.0);
        let mut block = host.block(&[note], 3000);
        host.deactivate();
        block.channels.swap_remove(0)
    };
    let asked = |host: &Simulator| drop(host.block(&[], slept));
    let asleep = |host: &Simulator| host.sleep(u64::from(slept));
    let differ = |a: &[f64], b: &[f64]| a.iter().zip(b).any(|(a, b)| (a - b).abs() > 1e-3);
    let expected = played(0, &asked);
    assert_one(&played(0, &asleep), &expected, 1e-9);
    assert_one(&played(1 << 40, &asleep), &expected, 1e-9);
    let twice = |host: &Simulator| {
        host.sleep(4000);
        host.block(&[], 100);
        host.sleep(u64::from(slept) - 4100);
    };
    assert_one(&played(0, &twice), &expected, 1e-9);
    // A host without a count cannot say for how long.
    let still = played(-1, &asleep);
    assert!(differ(&still, &expected));
    // After a reset, from which on everything starts anew, it may count from elsewhere.
    let elsewhere = |host: &Simulator| {
        host.block(&[], 100);
        host.reset();
        host.sleep(1 << 20);
        host.block(&[], 256);
    };
    assert_one(&played(0, &elsewhere), &still, 1e-9);
    let back = |host: &Simulator| {
        host.reset();
        host.steady.store(5, Ordering::Relaxed);
        host.block(&[], 256);
    };
    assert_one(&played(1000, &back), &still, 1e-9);
}

#[test]
fn a_state_goes_through_streams_in_pieces() {
    let mut state = pair();
    let mut patch = state.parts()[0].patch.clone();
    patch.voice.name = keptone_model::voice::Name::new("鐘の音".to_owned());
    state.memory.push(Stored::new(patch));
    let text = state::write(&state);
    for piece in [1, 7, 4096, usize::MAX] {
        let host = Simulator::new();
        assert!(host.load(text.as_bytes(), piece, usize::MAX));
        assert_eq!(host.save(piece, usize::MAX).as_deref(), Some(text.as_bytes()));
    }
    // Streams that fail, at once or on their way, and one that takes nothing.
    let host = Simulator::new();
    let before = host.save(4096, usize::MAX).expect("a state");
    for most in [0, 1000] {
        assert!(!host.load(text.as_bytes(), 500, most));
        assert!(host.save(500, most).is_none());
    }
    assert!(host.save(0, usize::MAX).is_none());
    // And what is no state, which the host's log says.
    assert!(!host.load(b"{}", 1, usize::MAX));
    let lines = Seen::list(&host.seen.lines);
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].0 == abi::LOG_ERROR && lines[0].1.contains("a state was not taken"),
        "{lines:?}"
    );
    assert_eq!(host.save(4096, usize::MAX), Some(before));
}

#[test]
fn the_host_clears_what_it_knows_of_operators_that_are_no_more() {
    let host = Simulator::new();
    let extent = |operators| Extent::new(2, operators);
    let six: Vec<u32> = Parameter::all(extent(6)).map(|own| own.id().bits()).collect();
    assert_eq!(host.count(), u32::try_from(six.len()).expect("a few hundred"));
    let number = settings::number_of("graph.operators").expect("a setting");
    // Each has 22, and a factor for each that it goes to or comes from, all of them among the others'.
    for (operators, gone) in [
        (8, 0),
        (7, 2 * (22 + 8 * 8 - 7 * 7)),
        (6, 2 * (22 + 7 * 7 - 6 * 6)),
        (3, 0),
    ] {
        let mut state = State::new();
        assert!(state.set_setting(number, Value::Integer(operators)));
        assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
        let most = usize::try_from(operators).expect("a few");
        assert_eq!(
            host.count(),
            u32::try_from(Parameter::count(extent(most))).expect("a few hundred")
        );
        let cleared = Seen::list(&host.seen.cleared);
        assert_eq!(cleared.len(), gone, "{operators}");
        assert!(cleared.iter().all(|id| !six.contains(id)));
    }
}

#[test]
fn the_host_is_asked_for_what_has_changed() {
    let host = Simulator::new();
    let asks = |host: &Simulator| {
        [
            &host.seen.restarts,
            &host.seen.processes,
            &host.seen.flushes,
            &host.seen.changes,
            &host.seen.latencies,
        ]
        .map(Seen::taken)
    };
    assert_eq!(
        host.count(),
        u32::try_from(Parameter::count(Extent::new(2, 6))).expect("a few hundred")
    );
    let mut state = pair();
    state.memory.push(Stored::new(state.parts()[0].patch.clone()));
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    // Whatever changed before the plugin was active the main thread knows at once.
    assert_eq!(Seen::list(&host.seen.rescans), [abi::PARAM_RESCAN_VALUES]);
    assert!(host.activate(RATE));
    assert_eq!(asks(&host), [0, 0, 0, 0, 1], "a latency, which there was none of");
    // A program of the memory, and what the host has no room to be told.
    host.block(&[Event::midi(5, [0xc0, 0, 0])], 64);
    assert!(host.attend());
    assert_eq!(asks(&host), [0, 0, 0, 1, 0]);
    assert_eq!(Seen::list(&host.seen.rescans), [abi::PARAM_RESCAN_VALUES]);
    let block = host.render(&[Event::midi(5, [0xb0, 1, 64])], 64, Format::Wide, 0);
    assert!(block.sent.is_empty() && host.attend());
    assert_eq!(Seen::list(&host.seen.rescans), [abi::PARAM_RESCAN_VALUES]);
    assert!((host.value(id("controller.modulation_wheel")).expect("a value") - 64.0 / 127.0).abs() < 1e-15);
    host.block(&[], 64);
    assert!(!host.attend());
    // A state of other settings: the plugin is to be activated anew, and only then are there
    // more parameters, and one channel.
    let mut other = state.clone();
    let number = |name| settings::number_of(name).expect("a setting");
    for (name, value) in [
        ("part.count", Value::Integer(4)),
        ("output.channels", Value::Choice(1)),
        ("lfo.scope", Value::Choice(1)),
    ] {
        assert!(other.set_setting(number(name), value));
    }
    assert!(host.load(state::write(&other).as_bytes(), 4096, usize::MAX));
    assert_eq!(asks(&host), [1, 1, 1, 0, 0]);
    assert_eq!(Seen::list(&host.seen.rescans), [abi::PARAM_RESCAN_VALUES]);
    assert_eq!(
        host.count(),
        u32::try_from(Parameter::count(Extent::new(2, 6))).expect("a few hundred")
    );
    host.deactivate();
    assert_eq!(Seen::list(&host.seen.rescans), [abi::PARAM_RESCAN_ALL]);
    assert_eq!(Seen::list(&host.seen.ports), [0b1100]);
    assert_eq!(Seen::list(&host.seen.cleared), []);
    assert_eq!(
        host.count(),
        u32::try_from(Parameter::count(Extent::new(4, 6))).expect("a few hundred")
    );
    // A note has an LFO of its own now, and may modulate its speed.
    let speed = (0..host.count())
        .filter_map(|place| host.info(place))
        .find(|info| info.id == id("voice.lfo.speed"))
        .expect("a parameter");
    assert_ne!(speed.flags & abi::PARAM_IS_MODULATABLE_PER_NOTE_ID, 0);
    // And back again, by which the parameters of two parts are no more.
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    let cleared = Seen::list(&host.seen.cleared);
    assert_eq!(cleared.len(), 2 * PartParameter::OF_SIX);
    assert_eq!(
        cleared[0],
        Parameter::at(Parameter::count(Extent::new(2, 6)), Extent::new(4, 6))
            .expect("a parameter")
            .id()
            .bits()
    );
    assert_eq!(
        Seen::list(&host.seen.rescans),
        [abi::PARAM_RESCAN_VALUES, abi::PARAM_RESCAN_ALL]
    );
    assert_eq!(Seen::list(&host.seen.ports), [0b1100]);
    // The latency is as it was.
    assert!(host.activate(RATE));
    assert_eq!(asks(&host)[4], 0);
    host.deactivate();
    // One that the engine does not take.
    assert!(state.set_setting(number("tuning.source"), Value::Choice(2)));
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    assert!(!host.activate(RATE));
    let lines = Seen::list(&host.seen.lines);
    assert!(
        lines.iter().any(|(_, line)| line.contains("tuning.source")),
        "{lines:?}"
    );
}

#[test]
fn a_host_that_has_asked_is_told_of_another_count_of_voices() {
    let host = Simulator::new();
    let (plugin, _) = host.raw();
    // SAFETY: the type of that identifier.
    let voices: abi::PluginVoiceInfo = unsafe { host.extension(abi::EXT_VOICE_INFO) }.expect("voices");
    let asked = || {
        let mut info = abi::VoiceInfo {
            voice_count: 0,
            voice_capacity: 0,
            flags: 0,
        };
        // SAFETY: the plugin's function, with the plugin and room for an answer.
        assert!(unsafe { voices.get.expect("a table")(plugin, &raw mut info) });
        info.voice_count
    };
    // An activation with so many, and how many times the host was told by it.
    let told = |count: u64| {
        let mut state = State::new();
        let number = settings::number_of("voice.count").expect("a setting");
        assert!(state.set_setting(number, Value::Integer(count)));
        host.deactivate();
        assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
        assert!(host.activate(RATE));
        Seen::taken(&host.seen.voices)
    };
    assert!(host.activate(RATE));
    assert_eq!([4, 8].map(told), [0; 2], "a host that has not asked");
    assert_eq!(asked(), 8);
    assert_eq!([8, 5, 5, 8].map(told), [0, 1, 0, 1]);
    assert_eq!(asked(), 8);
    host.deactivate();
}

#[test]
fn a_supplement_shows_its_parameters() {
    let host = Simulator::new();
    let count = host.count();
    let hidden = |host: &Simulator| {
        (0..count)
            .filter(|&place| host.info(place).expect("a parameter").flags & abi::PARAM_IS_HIDDEN != 0)
            .count()
    };
    assert_eq!(hidden(&host), 100);
    assert!(host.activate(RATE));
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx/supplement.syx");
    let bytes = std::fs::read(path).expect("a seed");
    host.block(&[Event::sysex(0, &bytes[..57])], 64);
    assert!(host.attend());
    assert_eq!(
        Seen::list(&host.seen.rescans),
        [abi::PARAM_RESCAN_VALUES, abi::PARAM_RESCAN_INFO]
    );
    assert_eq!(hidden(&host), 50);
    host.deactivate();
}

#[test]
fn a_dump_request_is_answered_through_the_port() {
    let host = Simulator::new();
    let state = pair();
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    assert!(host.activate(RATE));
    host.block(&[], 64);
    host.attend();
    Seen::taken(&host.seen.flushes);
    let channel = Channel::new(2).expect("a channel");
    let request = syx::write_request(channel, Requested::Voice);
    let block = host.block(&[Event::sysex(9, &request)], 64);
    assert!(block.sent.is_empty() && host.attend());
    assert_eq!(Seen::taken(&host.seen.flushes), 1);
    let sent = host.block(&[], 64).sent;
    let expected = syx::write_voice(&state.parts()[0].patch.voice, channel, Export::default()).0;
    let [Event::Sysex(event, bytes)] = &sent[..] else {
        panic!("{sent:?}");
    };
    assert_eq!((event.header.time, event.port_index), (0, 0));
    assert_eq!(*bytes, expected);
    host.deactivate();
}

#[test]
fn a_flush_sets_values_on_either_thread() {
    let host = Simulator::new();
    let level = id("voice.op1.output_level");
    let set = |value| [Event::value(0, level, value), Event::modulation(0, level, -1, 5.0)];
    assert_eq!(host.flush(&set(40.0), Role::Main), []);
    assert_eq!(host.value(level), Some(40.0));
    assert!(host.activate(RATE));
    assert_eq!(host.flush(&set(41.0), Role::Audio), []);
    assert_eq!(host.value(level), Some(41.0));
    // Beyond its scale a host is shown its end, and does not set it by giving it back.
    host.flush(&[Event::value(0, level, 120.0)], Role::Audio);
    assert_eq!(host.value(level), Some(99.0));
    host.flush(&[Event::value(0, level, 99.0)], Role::Audio);
    let saved = host.save(4096, usize::MAX).expect("a state");
    let (state, _) = state::read(&saved, 64).expect("a state");
    assert_eq!(state.parts()[0].patch.voice.operators[0].output_level.get(), 120.0);
    host.deactivate();
}

#[test]
fn what_the_plugin_sends_lies_within_the_block() {
    // A note that no part takes ends where it starts, and here a host says that it starts where the
    // block ends, or beyond that: in a block of one piece, in one of several, and in none.
    let host = Simulator::new();
    assert!(host.activate(RATE));
    let off = Event::value(0, id("part.on"), 0.0);
    host.block(&[off], 16);
    for samples in [1, 64, 1024, 3000] {
        for time in [samples - 1, samples, samples + 7] {
            let on = Event::note(abi::EVENT_NOTE_ON, time, 5, [0, 60], 1.0);
            let sent = host.block(&[on], samples).sent;
            let ends: Vec<_> = sent
                .iter()
                .map(|event| (event.header().kind, event.header().time))
                .collect();
            assert_eq!(ends, [(abi::EVENT_NOTE_END, samples - 1)], "{time} of {samples}");
        }
    }
    host.deactivate();
}

#[test]
fn a_note_of_a_packet_ends_where_clap_has_a_name_for_it() {
    let host = Simulator::new();
    let state = pair();
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    assert!(host.activate(RATE));
    // Two notes of the first group and one of the second, whose channels no event of CLAP's
    // counts; and an event that says that it is smaller than it is, or of another port.
    let on = |time, head: u32| Event::packet(time, [head, 0xffff_0000, 0, 0]);
    let mut events = vec![on(0, 0x4093_3c00), on(0, 0x4094_3c00), on(0, 0x4193_3c00)];
    for wrong in 0..2 {
        let Event::Packet(mut event) = on(0, 0x4095_3c00) else {
            unreachable!("a packet")
        };
        if wrong == 0 {
            event.header.size -= 1;
        } else {
            event.port_index = 1;
        }
        events.push(Event::Packet(event));
    }
    events.extend([0x4083_3c00, 0x4084_3c00, 0x4183_3c00].map(|head| on(200, head)));
    let sent = host.block(&events, 40_000).sent;
    let ended: Vec<(i16, i16, i32)> = sent
        .iter()
        .map(|event| match event {
            Event::Note(note) => (note.channel, note.key, note.note_id),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(ended, [(3, 60, -1), (4, 60, -1)]);
    host.deactivate();
}

#[test]
fn an_mpe_note_ends_on_its_member_s_channel() {
    let host = Simulator::new();
    let mut state = pair();
    let number = settings::number_of("midi.mpe_lower").expect("a setting");
    assert!(state.set_setting(number, Value::Integer(5)));
    assert!(host.load(state::write(&state).as_bytes(), 4096, usize::MAX));
    assert!(host.activate(RATE));
    let events = [
        Event::midi(0, [0x93, 60, 100]),
        Event::midi(100, [0x90, 64, 100]),
        Event::midi(200, [0x83, 60, 0]),
        Event::midi(200, [0x80, 64, 0]),
    ];
    let sent = host.block(&events, 40_000).sent;
    let mut ended: Vec<(i16, i16, i32)> = sent
        .iter()
        .map(|event| match event {
            Event::Note(note) => (note.channel, note.key, note.note_id),
            other => panic!("{other:?}"),
        })
        .collect();
    ended.sort_unstable();
    assert_eq!(ended, [(0, 64, -1), (3, 60, -1)]);
    host.deactivate();
}

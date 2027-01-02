// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plugin's two halves (docs/DESIGN.md §5): what messages change, their names with it, is in
//! the state that is saved while the plugin plays and after it, and what a later version put
//! there stays where its patch does; a state that is loaded sounds from the next block on, and
//! asks to be activated anew where its settings are others; dump requests are answered with what
//! sounds; messages that find no room are counted; a call into a half that another thread is in
//! is refused; and two threads that call it at once at random agree in the end.

use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

use keptone_engine::configuration::Refusal;
use keptone_engine::engine::{Key, Notes, Played};
use keptone_host::io::{Input, Message, Output};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::{Ask, Error, Plugin, Shape, Status};
use keptone_host::processor::Processor;
use keptone_host::values::Values;
use keptone_model::dx7ii::{FractionalScaling, Index};
use keptone_model::id::PartParameter;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, ScalaFile, State, Stored};
use keptone_model::supplement::Supplement;
use keptone_model::system::MasterTune;
use keptone_model::syx::{self, Channel, Content, Export, Options, Requested, Sysex, UniversalName};
use keptone_model::voice::{Name, Voice};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// What a plugin sends its host.
#[derive(Debug, Default)]
struct Sent {
    messages: Vec<(u32, u8, Vec<u8>)>,
    renewed: u32,
}

impl Output for Sent {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn renewed(&mut self, _: u32, _: usize) {
        self.renewed += 1;
    }

    fn sysex(&mut self, sample: u32, group: u8, bytes: &[u8]) {
        self.messages.push((sample, group, bytes.to_vec()));
    }
}

/// A block of so many samples of the messages, its left channel, what it sent and how the plugin
/// is after it.
fn block(plugin: &Plugin, messages: &[(u32, Message<'_>)], samples: usize) -> (Vec<f64>, Sent, Status) {
    let (mut left, mut right) = (vec![0.0; samples], vec![0.0; samples]);
    let mut sent = Sent::default();
    let status = plugin
        .process(&messages, &mut sent, &mut [&mut left, &mut right])
        .expect("an active plugin");
    (left, sent, status)
}

/// A system-exclusive message of the first group.
const fn sysex(bytes: &[u8]) -> Message<'_> {
    Message::Sysex { group: 0, bytes }
}

/// The packets of MIDI 2.0's in which a group's system-exclusive message comes.
fn packets(group: u8, message: &[u8]) -> Vec<Message<'static>> {
    let bytes = &message[1..message.len() - 1];
    let count = bytes.len().div_ceil(6);
    let packet = |(n, chunk): (usize, &[u8])| {
        let role = match (n == 0, n + 1 == count) {
            (true, true) => 0,
            (true, false) => 1,
            (false, false) => 2,
            (false, true) => 3,
        };
        let mut packet = [0; 8];
        packet[0] = 0x30 | group;
        packet[1] = role << 4 | u8::try_from(chunk.len()).expect("a few bytes");
        packet[2..2 + chunk.len()].copy_from_slice(chunk);
        let [one, other] = [0, 4].map(|from| core::array::from_fn(|at| packet[from + at]));
        Message::Packet([u32::from_be_bytes(one), u32::from_be_bytes(other), 0, 0])
    };
    bytes.chunks(6).enumerate().map(packet).collect()
}

/// A note's start on the first channel.
fn on(number: u8) -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: Key::new(number).expect("a key"),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    }
}

/// A channel.
fn channel(number: u8) -> Channel {
    Channel::new(number).expect("a channel")
}

/// A parameter of the first part, by its name.
fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).expect("a parameter"))
}

/// A value that the host gives a parameter.
const fn set(parameter: Parameter, value: f64) -> Message<'static> {
    Message::Set { parameter, value }
}

/// A short message of MIDI's in the first group.
const fn midi(bytes: [u8; 3]) -> Message<'static> {
    Message::Midi { group: 0, bytes }
}

/// The dump of a bank of 32 voices, and what a reader has of it.
fn bank(voices: &[Voice]) -> (Vec<u8>, Vec<Voice>) {
    let voices: [Voice; 32] = voices.to_vec().try_into().expect("32 voices");
    let (bytes, _) = syx::write_bank(&voices, channel(0), Export::default());
    match syx::decode(&bytes, Options::default()) {
        Ok(Sysex::Dump(dump)) => match dump.content {
            Content::Bank(voices) => (bytes, voices.to_vec()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// A supplement and a fractional scaling of the reader's seeds.
fn companions() -> (Supplement, FractionalScaling) {
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    let (mut supplement, mut scaling) = (None, None);
    for name in ["supplement.syx", "keys.syx"] {
        let bytes = std::fs::read(seeds.join(name)).expect("a seed");
        for message in syx::read(&bytes, Options::default()) {
            let Ok(Sysex::Dump(dump)) = message.result else {
                continue;
            };
            match dump.content {
                Content::Supplement(found) => supplement = Some(*found),
                Content::FractionalScaling(found) => scaling = Some(*found),
                _ => {}
            }
        }
    }
    (supplement.expect("a supplement"), scaling.expect("a scaling"))
}

/// A setting's number.
fn number(name: &str) -> u16 {
    settings::number_of(name).expect("a setting")
}

/// The request for a universal bulk dump of the DX7II's.
fn universal(format: [u8; 6]) -> Requested {
    Requested::Universal {
        classification: UniversalName::new(*b"LM  ").expect("a name"),
        format: UniversalName::new(format).expect("a name"),
    }
}

/// The dump with which a request to a group, on the fourth channel, is answered in the block after
/// the main thread has read it, if any, and what is reported of it.
fn answered(plugin: &Plugin, group: u8, requested: Requested) -> (Option<Vec<u8>>, Vec<String>) {
    let request = syx::write_request(channel(3), requested);
    let message = Message::Sysex { group, bytes: &request };
    let (_, sent, status) = block(plugin, &[(5, message)], 32);
    assert!(status.attend && sent.messages.is_empty());
    let attention = plugin.attend().expect("a word");
    let (_, mut sent, status) = block(plugin, &[], 32);
    assert_eq!(attention.asks.contains(&Ask::Process), !sent.messages.is_empty());
    // The host may read the answer until the next block, with which it goes back to the main thread
    // to be freed.
    assert!(!status.attend);
    let (_, none, status) = block(plugin, &[], 32);
    assert_eq!((none.messages, status.attend), (vec![], !sent.messages.is_empty()));
    let dump = sent.messages.pop().map(|(time, to, dump)| {
        assert_eq!((time, to), (0, group));
        dump
    });
    assert_eq!(sent.messages, []);
    (dump, attention.reports)
}

/// The state that a plugin saves.
fn saved(plugin: &Plugin) -> State {
    let text = plugin.save().expect("a state");
    let (state, findings) = state::read(text.as_bytes(), 64).expect("a state");
    assert_eq!(findings, []);
    state
}

/// Voices that the seeds of the reader's fuzzing hold, 32 of them, no two alike.
fn voices() -> Vec<Voice> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx/bank.syx");
    let bytes = std::fs::read(path).expect("a seed");
    let bank = syx::read(&bytes, Options::default()).find_map(|message| match message.result {
        Ok(Sysex::Dump(dump)) => match dump.content {
            Content::Bank(voices) => Some(voices),
            _ => None,
        },
        _ => None,
    });
    bank.expect("a bank").to_vec()
}

/// The patch that a voice's dump brings, without what belongs to another model's.
fn of_a_dump(voice: &Voice) -> Patch {
    Patch::of_voice(voice.clone())
}

/// A state whose memory holds some voices, under names that no dump could hold, and whose first
/// part has a name of its own.
fn furnished(voices: &[Voice]) -> State {
    let mut state = State::new();
    for (place, voice) in voices.iter().enumerate() {
        let mut stored = Stored::new(Patch::init());
        let mut patch = stored.value().clone();
        patch.voice = voice.clone();
        patch.voice.name = Name::new(format!("音色 {place}, a longer name"));
        stored = Stored::new(patch);
        state.memory.push(stored);
    }
    let mut patch = state.parts()[0].patch.clone();
    patch.voice.name = Name::new("今の音色".to_owned());
    assert!(state.set_patch(0, patch));
    state
}

#[test]
fn what_messages_change_is_saved_with_its_names() {
    let voices = voices();
    let mut state = furnished(&voices[..5]);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(saved(&plugin), state, "as it was loaded");
    assert_eq!(plugin.attend().expect("a word").asks, [Ask::Values, Ask::Programs]);
    // A program, a character of its name, and parameters by the host, MIDI and a change.
    let rename = [0xf0, 0x43, 0x10, 0x01, 0x11, b'A', 0xf7];
    let feedback = [0xf0, 0x43, 0x10, 0x01, 0x07, 5, 0xf7];
    let messages = [
        (3, midi([0xc0, 2, 0])),
        (10, sysex(&rename)),
        (11, sysex(&feedback)),
        (12, midi([0xb0, 1, 64])),
        (13, set(named("voice.op3.output_level"), 12.5)),
        (14, set(Parameter::Gain, 0.75)),
        (15, set(Parameter::A4, 442.0)),
        (16, set(Parameter::MasterTune, -12.5)),
    ];
    let (_, sent, status) = block(&plugin, &messages, 64);
    assert!(status.attend && sent.renewed == 1);
    let mut patch = state.memory[2].value().clone();
    patch.voice.name.set_code(0, b'A');
    assert!(state.set_patch(0, patch));
    let part = &mut state.parts_mut()[0];
    part.program = Some(2);
    for (name, value) in [
        ("voice.feedback", 5.0),
        ("controller.modulation_wheel", 64.0 / 127.0),
        ("voice.op3.output_level", 12.5),
    ] {
        assert!(part.set_value(PartParameter::of_name(name).expect("a parameter"), value));
    }
    assert!(state.set_setting(settings::OUTPUT_GAIN, Value::Number(0.75)));
    assert!(state.set_setting(settings::A4_HZ, Value::Number(442.0)));
    state.system.master_tune = MasterTune::new(-12.5).expect("a tune");
    assert_eq!(saved(&plugin), state, "while it plays");
    assert_eq!(plugin.value(named("voice.feedback")), Some(5.0));
    let attention = plugin.attend().expect("a word");
    assert_eq!(attention.asks, [Ask::Values, Ask::Changed]);
    assert_eq!(attention.reports, Vec::<String>::new());
    // Told once: what the host itself sets then is nothing that it is told of.
    block(&plugin, &[(0, set(Parameter::Gain, 0.5))], 16);
    assert_eq!(plugin.value(Parameter::Gain), Some(0.5));
    assert_eq!(plugin.attend().expect("a word").asks, []);
    assert!(state.set_setting(settings::OUTPUT_GAIN, Value::Number(0.5)));
    // A dump for the part and one for the memory, which brings ten characters a name; the part's
    // voice is the one that was selected last all the same.
    let (all, read) = bank(&voices);
    let (one, _) = syx::write_voice(&voices[7], channel(0), Export::default());
    block(&plugin, &[(0, sysex(&all)), (1, sysex(&one))], 64);
    state.memory = read.iter().map(|voice| Stored::new(of_a_dump(voice))).collect();
    assert!(state.set_patch(0, of_a_dump(&read[7])));
    assert_eq!(saved(&plugin), state);
    // After it as while it played, and again in another activation.
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(saved(&plugin), state);
    plugin.activate(44_100.0).expect("an active plugin");
    let (.., status) = block(&plugin, &[(0, midi([0xc0, 9, 0]))], 16);
    assert!(status.attend, "a program that no message of another kind comes with");
    let patch = state.memory[9].value().clone();
    assert!(state.set_patch(0, patch));
    state.parts_mut()[0].program = Some(9);
    // Changed since the last look, which the values taken back hold.
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(saved(&plugin), state);
}

#[test]
fn what_a_later_version_put_beside_a_patch_goes_with_it() {
    let (all, read) = bank(&voices());
    // The memory's third voice is the dump's own, the two before it are others; and each patch
    // has a member that no version yet knows.
    let mut state = State::new();
    state.memory = [5, 6, 2].map(|n: usize| Stored::new(of_a_dump(&read[n]))).into();
    let text = state::write(&state).replace("\"voice.feedback\"", "\"voice.tomorrow\": 3, \"voice.feedback\"");
    let (mut state, _) = state::read(text.as_bytes(), 64).expect("a state");
    let known = |state: &State| state::write(state).matches("voice.tomorrow").count();
    let parts = state.parts().len();
    assert_eq!(known(&state), parts + 3);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(saved(&plugin), state);
    block(&plugin, &[(0, sysex(&all))], 16);
    for (place, voice) in read.iter().enumerate() {
        match state.memory.get_mut(place) {
            Some(_) if place == 2 => {}
            Some(stored) => *stored = Stored::new(of_a_dump(voice)),
            None => state.memory.push(Stored::new(of_a_dump(voice))),
        }
    }
    assert_eq!((saved(&plugin), known(&state)), (state.clone(), parts + 1));
    // A program's patch in the place of the part's.
    block(&plugin, &[(0, midi([0xc0, 2, 0]))], 16);
    assert!(state.set_patch(0, of_a_dump(&read[2])));
    state.parts_mut()[0].program = Some(2);
    assert_eq!((saved(&plugin), known(&state)), (state, parts));
}

#[test]
fn a_dump_after_a_longer_one_leaves_what_that_one_brought() {
    // Both in one block, whose end the main thread sees alone.
    let (all, read) = bank(&voices());
    let (_, scaling) = companions();
    let (three, _) = syx::write_fractional_scalings(&vec![scaling.clone(); 3], channel(0));
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    block(&plugin, &[(0, sysex(&all)), (1, sysex(&three))], 16);
    let mut state = State::new();
    for (place, voice) in read.iter().enumerate() {
        let mut patch = of_a_dump(voice);
        patch.fractional_scaling = (place < 3).then(|| scaling.clone());
        state.memory.push(Stored::new(patch));
    }
    assert_eq!(saved(&plugin), state);
}

#[test]
fn a_flush_sets_values_whether_the_plugin_is_active_or_not() {
    let plugin = Plugin::new();
    let set = |value| [(0, set(named("voice.op1.output_level"), value))];
    assert!(plugin.process(&&set(1.0)[..], &mut Sent::default(), &mut []).is_none());
    plugin.flush(&&set(40.0)[..]).expect("a flush");
    assert_eq!(plugin.value(named("voice.op1.output_level")), Some(40.0));
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(plugin.value(named("voice.op1.output_level")), Some(40.0));
    plugin.flush(&&set(41.0)[..]).expect("a flush");
    assert_eq!(plugin.value(named("voice.op1.output_level")), Some(41.0));
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(plugin.value(named("voice.op1.output_level")), Some(41.0));
    assert_eq!(
        saved(&plugin).parts()[0].patch.voice.operators[0].output_level.get(),
        41.0
    );
    assert!(plugin.reset().is_none());
}

/// What a processor of a state renders of messages in blocks of 100 samples.
fn alone(state: &State, messages: &[(u32, Message<'_>)], samples: usize) -> Vec<f64> {
    let values = Values::of(state);
    let mut processor = Processor::new(state.settings(), RATE, values, None).expect("a processor");
    let (mut left, mut right) = (vec![0.0; samples], vec![0.0; samples]);
    processor.process(&messages, &mut Sent::default(), &mut [&mut left, &mut right]);
    left
}

/// Asserts that two renders are one signal, each sum of whose phases rounds apart.
#[track_caller]
fn assert_one(given: &[f64], expected: &[f64]) {
    assert!(expected.iter().any(|x| x.abs() > 0.05), "a signal that is heard");
    for (n, (a, b)) in given.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= 1e-9, "sample {n}: {a} against {b}");
    }
}

#[test]
fn a_state_that_is_loaded_sounds_from_the_next_block_on() {
    let voices = voices();
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    let mut first = furnished(&voices[..3]);
    let mut patch = first.parts()[0].patch.clone();
    patch.voice.operators[0].coarse = keptone_model::voice::Value::new(3.0).expect("a ratio");
    assert!(first.set_patch(0, patch));
    block(&plugin, &[], 10);
    // What the audio thread leaves before it has taken the state is older than it.
    block(&plugin, &[(0, set(named("voice.feedback"), 6.0))], 10);
    plugin.load(state::write(&first).as_bytes()).expect("a state");
    assert_eq!(saved(&plugin), first);
    assert_eq!(plugin.value(named("voice.feedback")), Some(0.0));
    let attention = plugin.attend().expect("a word");
    assert_eq!(attention.asks, [Ask::Values, Ask::Programs, Ask::Process]);
    plugin.reset().expect("an active plugin");
    let (given, _, status) = block(&plugin, &[(0, on(60))], 2000);
    // Nothing of it goes back to the main thread, which has told the host of it as it was loaded.
    assert!(!status.attend && !status.quiet);
    assert_one(&given, &alone(&first, &[(0, on(60))], 2000));
    assert_eq!(saved(&plugin), first);
    // Two at once, of which the last alone sounds, by files that tune it; its settings are
    // others, three parts for two among them, for which the plugin asks to be activated anew.
    plugin.load(state::write(&first).as_bytes()).expect("a state");
    let mut patch = first.parts()[0].patch.clone();
    patch.voice.operators[0].coarse = keptone_model::voice::Value::new(2.0).expect("a ratio");
    assert!(first.set_patch(0, patch));
    let mut second = first.clone();
    assert!(second.set_setting(number("tuning.source"), Value::Choice(1)));
    assert!(second.set_setting(number("part.count"), Value::Integer(3)));
    second.tuning.keyboard_mapping =
        Some(ScalaFile::keyboard_mapping("0\n0\n127\n60\n69\n220.0\n0\n".to_owned()).expect("a mapping"));
    plugin.load(state::write(&second).as_bytes()).expect("a state");
    assert_eq!(
        plugin.attend().expect("a word").asks,
        [Ask::Values, Ask::Programs, Ask::Process, Ask::Restart]
    );
    plugin.reset().expect("an active plugin");
    let (given, ..) = block(&plugin, &[(0, on(60))], 2000);
    assert_one(&given, &alone(&first, &[(0, on(60))], 2000));
    assert_eq!(saved(&plugin), second);
    // What the host sees stays that of the activation until the next.
    let shape = |parts: u16| Shape {
        extent: Extent::new(usize::from(parts), 6),
        channels: 2,
        voices: 16,
        lfo_per_voice: false,
        supplements: vec![false; usize::from(parts)],
    };
    assert_eq!(plugin.shape(), Some(shape(2)));
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(saved(&plugin), second);
    assert_eq!(plugin.shape(), Some(shape(3)));
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(plugin.shape(), Some(shape(3)));
    let (given, ..) = block(&plugin, &[(0, on(72))], 2000);
    assert_one(&given, &alone(&first, &[(0, on(60))], 2000));
    // And while it plays by its files, a state of the same settings brings others.
    let mut third = second.clone();
    third.tuning.keyboard_mapping = None;
    plugin.load(state::write(&third).as_bytes()).expect("a state");
    assert_eq!(
        plugin.attend().expect("a word").asks,
        [Ask::Values, Ask::Programs, Ask::Process]
    );
    plugin.reset().expect("an active plugin");
    let (given, ..) = block(&plugin, &[(0, on(60))], 2000);
    assert_one(&given, &alone(&first, &[(0, on(60))], 2000));
}

#[test]
fn a_value_that_the_main_thread_is_shown_is_not_the_one_that_sounds() {
    // While the plugin is not active it is the parameter's; and while it is, the audio thread has
    // its own, which come back with the next that it changes.
    let plugin = Plugin::new();
    let (level, feedback) = (named("voice.op1.output_level"), named("voice.feedback"));
    let normalized = |parameter: Parameter, value| Message::Normalized {
        parameter,
        value: parameter.normalized(value),
        over: Some(7.0),
    };
    let show = |message| plugin.show(&&[(0, message)][..]).expect("no one else calls it");
    show(normalized(level, 49.5));
    assert_eq!(plugin.value(level), Some(49.5));
    plugin.flush(&&[(0, normalized(feedback, 3.5))][..]).expect("a flush");
    assert_eq!(plugin.value(feedback), Some(3.5));
    plugin.activate(RATE).expect("an active plugin");
    let sounding = |plugin: &Plugin| {
        block(
            plugin,
            &[(0, set(feedback, plugin.value(feedback).expect("a value") + 0.125))],
            16,
        );
        plugin.value(level)
    };
    assert_eq!(sounding(&plugin), Some(49.5));
    show(set(level, 0.0));
    assert_eq!(plugin.value(level), Some(0.0));
    assert_eq!(
        saved(&plugin).parts()[0].patch.voice.operators[0].output_level.get(),
        0.0
    );
    assert_eq!(sounding(&plugin), Some(49.5));
    // What the main thread is shown comes after what the audio thread left before.
    block(&plugin, &[(0, set(feedback, 1.0))], 16);
    show(normalized(level, 24.75));
    assert_eq!(plugin.value(level), Some(24.75));
    // Its own number that comes back changes nothing, and nor does no number.
    plugin.load(state::write(&furnished(&[])).as_bytes()).expect("a state");
    let value = plugin.value(level).expect("a value");
    show(normalized(level, value));
    show(set(level, f64::NAN));
    // Several at once, one after another, of 32 bits among them; and none of what sounds.
    let narrow = |value: f32| Message::Narrowed {
        parameter: level,
        value: f64::from(value),
        over: None,
    };
    show(narrow(level.narrowed(value)));
    show(Message::Program { channel: 0, program: 3 });
    assert_eq!(plugin.value(level), Some(value));
    let messages = [(0, narrow(12.5)), (9, set(feedback, 2.0)), (3, narrow(0.1))];
    plugin.show(&&messages[..]).expect("no one else calls it");
    assert_eq!(
        [level, feedback].map(|parameter| plugin.value(parameter)),
        [Some(f64::from(0.1_f32)), Some(2.0)]
    );
}

#[test]
fn a_state_is_seen_before_it_sounds() {
    // By a function that is called once it has read, and not where it does not read.
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    let parameter = named("voice.op1.output_level");
    let mut state = State::new();
    if let Parameter::Part(_, of) = parameter {
        assert!(state.parts_mut()[0].set_value(of, 12.25));
    }
    assert!(state.set_setting(number("syx.report_bytes"), Value::Integer(4321)));
    let mut seen = Vec::new();
    plugin
        .load_before(state::write(&state).as_bytes(), |values, number| {
            seen.push((values.value(parameter), number));
            // Until then nothing has come to the audio thread, whose values are of the state before.
            block(&plugin, &[(0, on(60)), (3, set(parameter, 50.0))], 16);
            seen.extend(plugin.sounding(|values, number| (values.value(parameter), number)));
        })
        .expect("a state");
    assert_eq!(seen, [(Some(12.25), 1), (Some(50.0), 0)]);
    assert!(plugin.load_before(b"{}", |_, _| unreachable!("no state")).is_err());
    let read = |plugin: &Plugin| plugin.read(|values, number| (values.value(parameter), number));
    let sounding = |plugin: &Plugin| plugin.sounding(|values, number| (values.value(parameter), number));
    assert_eq!(read(&plugin), Some((Some(12.25), 1)));
    let setting = |name| plugin.setting(name);
    assert_eq!(
        ["syx.report_bytes", "syx.none"].map(setting),
        [Some(Value::Integer(4321)), None]
    );
    // The number goes with the values: to the audio thread with its next call, whichever that is, and with
    // each engine.
    assert_eq!(sounding(&plugin), Some((Some(50.0), 0)));
    block(&plugin, &[], 16);
    assert_eq!(sounding(&plugin), Some((Some(12.25), 1)));
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.flush(&&[][..]).expect("a flush");
    assert_eq!(sounding(&plugin), Some((Some(12.25), 2)));
    plugin.deactivate().expect("no one else calls it");
    assert_eq!((sounding(&plugin), read(&plugin)), (None, Some((Some(12.25), 2))));
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(sounding(&plugin), Some((Some(99.0), 3)));
}

#[test]
fn a_state_has_nothing_of_what_came_before_it() {
    // A dump that the memory of the state before it took, and that the main thread has seen, so
    // often that wherever the values lie between the threads they hold it. The next call takes the
    // state, though nobody has attended to it, a flush as a block does, and what comes with that
    // call goes on from it, as does another dump after it.
    let voices = voices();
    let (all, _) = bank(&voices);
    let backwards: Vec<Voice> = voices.iter().rev().cloned().collect();
    let (others, read) = bank(&backwards);
    let feedback = named("voice.feedback");
    for flushes in [false, true] {
        let plugin = Plugin::new();
        plugin.activate(RATE).expect("an active plugin");
        block(&plugin, &[(0, sysex(&all))], 16);
        for value in [1.0, 2.0, 3.0, 4.0] {
            assert_eq!(saved(&plugin).memory.len(), 32);
            block(&plugin, &[(0, set(feedback, value))], 16);
            assert_eq!(plugin.value(feedback), Some(value));
        }
        let mut state = furnished(&voices[..3]);
        plugin.load(state::write(&state).as_bytes()).expect("a state");
        let louder = [(0, set(feedback, 6.0))];
        if flushes {
            plugin.flush(&&louder[..]).expect("a flush");
        } else {
            block(&plugin, &louder, 16);
        }
        let of = PartParameter::of_name("voice.feedback").expect("a parameter");
        assert!(state.parts_mut()[0].set_value(of, 6.0));
        assert_eq!(saved(&plugin), state, "flushes: {flushes}");
        block(&plugin, &[(0, sysex(&others))], 16);
        state.memory = read.iter().map(|voice| Stored::new(of_a_dump(voice))).collect();
        assert_eq!(saved(&plugin), state, "flushes: {flushes}");
    }
}

#[test]
fn the_latency_is_known_before_the_plugin_is_active() {
    let plugin = Plugin::new();
    let mut rates = vec![8000.0, 44_100.0, 48_000.0, 192_000.0, 768_000.0];
    for half in [None, Some(0.02)] {
        if let Some(half) = half {
            let mut state = State::new();
            assert!(state.set_setting(number("output.kernel_s"), Value::Number(half)));
            plugin.load(state::write(&state).as_bytes()).expect("a state");
            rates.push(4000.0);
        }
        for &rate in &rates {
            let expected = plugin.latency_at(rate);
            assert_eq!(plugin.latency(), Some(0));
            plugin.activate(rate).expect("an active plugin");
            assert!(plugin.latency() > Some(16), "{rate}");
            // While it is active it has the one that it has, whatever rate is asked for.
            for other in [rate, 1234.5] {
                assert_eq!(
                    (plugin.latency_at(other), plugin.latency()),
                    (expected, expected),
                    "{rate}"
                );
            }
            plugin.deactivate().expect("no one else calls it");
        }
    }
    // A rate at which there is no engine.
    for rate in [0.0, f64::NAN, -48_000.0] {
        assert_eq!(plugin.latency_at(rate), Some(0));
    }
}

#[test]
fn a_message_without_its_ends_does_what_it_does_with_them() {
    let (all, _) = bank(&voices());
    let request = syx::write_request(channel(3), Requested::Voice);
    let [whole, bare] = [true, false].map(|whole| {
        let plugin = Plugin::new();
        plugin.activate(RATE).expect("an active plugin");
        let messages = [&all, &request].map(|message| {
            let bytes = if whole {
                &message[..]
            } else {
                &message[1..message.len() - 1]
            };
            (4, Message::Sysex { group: 0, bytes })
        });
        block(&plugin, &messages, 16);
        let attention = plugin.attend().expect("a word");
        let (_, sent, _) = block(&plugin, &[], 16);
        assert_eq!(sent.messages.len(), 1);
        (saved(&plugin), attention, sent.messages)
    });
    assert_eq!(whole, bare);
    assert_eq!(whole.0.memory.len(), 32);
}

#[test]
fn a_state_between_a_supplement_and_a_voice_parts_them() {
    // The supplement belongs to the voice that comes just after it, and to the part that has it.
    let (supplement, scaling) = companions();
    let (dump, _) = syx::write_supplement(&supplement, channel(0), Export::default());
    let (voice, _) = syx::write_voice(&voices()[7], channel(0), Export::default());
    let mut state = State::new();
    let mut patch = Patch::init();
    (patch.supplement, patch.fractional_scaling) = (Some(supplement.clone()), Some(scaling));
    assert!(state.set_patch(0, patch));
    let text = state::write(&state);
    for between in [false, true] {
        let plugin = Plugin::new();
        plugin.activate(RATE).expect("an active plugin");
        block(&plugin, &[(0, sysex(&dump))], 16);
        if between {
            plugin.load(text.as_bytes()).expect("a state");
        }
        block(&plugin, &[(0, sysex(&voice))], 16);
        let found = saved(&plugin).parts()[0].patch.clone();
        assert_eq!(found.supplement, (!between).then(|| supplement.clone()));
        assert_eq!(found.fractional_scaling, None);
    }
}

#[test]
fn each_change_that_no_parameter_names_is_told_by_itself() {
    let (all, _) = bank(&voices());
    let letter = [0xf0, 0x43, 0x10, 0x01, 0x11, b'A', 0xf7];
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    for (message, programs) in [
        (sysex(&all), &[Ask::Programs][..]),
        (sysex(&letter), &[]),
        (midi([0xc0, 3, 0]), &[]),
    ] {
        let (.., status) = block(&plugin, &[(0, message)], 16);
        assert!(status.attend, "{message:?}");
        let attention = plugin.attend().expect("a word");
        let expected = [&[Ask::Values, Ask::Changed], programs].concat();
        assert_eq!(attention.asks, expected, "{message:?}");
    }
}

#[test]
fn a_value_that_comes_after_a_state_holds_whatever_waits() {
    // The host's next call takes the state that was loaded last, and then the value that comes
    // with it: where answers wait, which only a block can give the host, where the state came
    // after many others, and where nobody has attended to what went before.
    let (speed, feedback) = (named("voice.lfo.speed"), named("voice.feedback"));
    let speeds = [10.0, 20.0, 30.0];
    let states = speeds.map(|value| {
        let mut state = State::new();
        let Parameter::Part(part, of) = speed else {
            panic!("a part's")
        };
        assert!(state.parts_mut()[usize::from(part)].set_value(of, value));
        state::write(&state)
    });
    let request = syx::write_request(channel(0), Requested::Voice);
    for (answers, loads) in [(0, 1), (1, 1), (20, 1), (0, 61), (1, 61)] {
        let plugin = Plugin::new();
        plugin.activate(RATE).expect("an active plugin");
        block(&plugin, &vec![(0, sysex(&request)); answers], 16);
        plugin.attend().expect("a word");
        for round in 0..40 {
            for load in 0..loads {
                plugin.load(states[(round + load) % 3].as_bytes()).expect("a state");
            }
            let value = [0.5, 6.0, 3.25][round % 3];
            if round % 2 == 0 {
                plugin.flush(&&[(0, set(feedback, value))][..]).expect("a flush");
            } else {
                block(&plugin, &[(0, set(feedback, value))], 16);
            }
            let expected = [Some(speeds[(round + loads - 1) % 3]), Some(value)];
            let label = format!("{answers} answers, {loads} states, round {round}");
            assert_eq!([speed, feedback].map(|of| plugin.value(of)), expected, "{label}");
            // And they are what sounds.
            block(&plugin, &[], 16);
            assert_eq!([speed, feedback].map(|of| plugin.value(of)), expected, "{label}");
        }
    }
}

#[test]
fn a_gain_and_a_pitch_of_a4_ask_for_no_activation() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    let mut state = State::new();
    assert!(state.set_setting(settings::OUTPUT_GAIN, Value::Number(0.25)));
    assert!(state.set_setting(settings::A4_HZ, Value::Number(432.0)));
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    assert_eq!(
        plugin.attend().expect("a word").asks,
        [Ask::Values, Ask::Programs, Ask::Process]
    );
}

#[test]
fn a_deactivation_keeps_what_came_last() {
    // A state that no block has taken is newer than the values of the audio thread's half.
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    block(&plugin, &[(0, set(named("voice.feedback"), 6.0))], 10);
    let state = furnished(&voices()[..3]);
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(saved(&plugin), state);
    // And a message of the last block is read, though nobody has attended to it.
    plugin.activate(RATE).expect("an active plugin");
    plugin.attend().expect("a word");
    let short = [0xf0, 0x43, 0x00, 0x00, 0x01, 0x1b, 0xf7];
    block(&plugin, &[(0, sysex(&short))], 16);
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(plugin.attend().expect("a word").reports.len(), 1);
}

#[test]
fn answers_come_in_the_order_of_their_requests() {
    // More at once than lie between the threads: each block gives those that there is room for.
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    let channels: Vec<u8> = (0..40).map(|n| n % 16).collect();
    let requests: Vec<Vec<u8>> = channels
        .iter()
        .map(|&number| syx::write_request(channel(number), Requested::Voice))
        .collect();
    let messages: Vec<(u32, Message<'_>)> = requests.iter().map(|request| (0, sysex(request))).collect();
    let (_, sent, _) = block(&plugin, &messages, 16);
    assert_eq!(sent.messages.len(), 0);
    let mut answered = Vec::new();
    for _ in 0..4 {
        plugin.attend().expect("a word");
        let (_, sent, _) = block(&plugin, &[], 16);
        // The channel of a dump is in its third byte.
        answered.extend(sent.messages.iter().map(|(_, _, bytes)| bytes[2]));
    }
    assert_eq!(answered, channels);
}

#[test]
fn a_message_that_comes_in_packets_is_read_once_it_is_whole() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    // A request in the second group, whose packets come in three calls, one of them without
    // samples, among those of a parameter's change in the first.
    let request = syx::write_request(
        channel(3),
        Requested::Universal {
            classification: UniversalName::new(*b"LM  ").expect("a name"),
            format: UniversalName::new(*b"FKSYE ").expect("a name"),
        },
    );
    let change = [0xf0, 0x43, 0x10, 0x00, 0x00, 120, 0xf7];
    let asked = packets(1, &request);
    assert!(asked.len() > 2, "{asked:?}");
    let mut parts = asked.iter().map(|&packet| [(0, packet)]);
    let (_, _, status) = block(&plugin, &parts.next().expect("the first"), 16);
    assert!(!status.attend, "nothing whole yet");
    let status = plugin.flush(&&parts.next().expect("the second")[..]).expect("a flush");
    assert!(!status.attend);
    let changed: Vec<(u32, Message<'_>)> = packets(0, &change).into_iter().map(|packet| (3, packet)).collect();
    let (_, _, status) = block(&plugin, &changed, 16);
    assert!(status.attend);
    // What the reader says of the change shows that it was read, and what the request asks for
    // the patch does not have.
    assert_eq!(plugin.attend().expect("a word").reports.len(), 1);
    assert_eq!(plugin.value(named("voice.op6.eg.rate.1")), Some(120.0));
    let rest: Vec<(u32, Message<'_>)> = parts.flatten().collect();
    let (_, _, status) = block(&plugin, &rest, 16);
    assert!(status.attend);
    assert_eq!(plugin.attend().expect("a word").asks, []);
    // A voice's request is answered, to the group that asked.
    let request = syx::write_request(channel(3), Requested::Voice);
    let ask: Vec<(u32, Message<'_>)> = packets(1, &request).into_iter().map(|packet| (0, packet)).collect();
    block(&plugin, &ask, 16);
    assert_eq!(plugin.attend().expect("a word").asks, [Ask::Process]);
    let (_, sent, _) = block(&plugin, &[], 16);
    let [(0, 1, bytes)] = &sent.messages[..] else {
        panic!("{sent:?}");
    };
    assert_eq!(bytes.len(), 163);
    // One that has begun is forgotten with a reset.
    let voice = syx::write_voice(&voices()[0], channel(0), Export::default()).0;
    let dump: Vec<(u32, Message<'_>)> = packets(0, &voice).into_iter().map(|packet| (0, packet)).collect();
    let (first, last) = dump.split_at(dump.len() / 2);
    block(&plugin, first, 16);
    plugin.reset().expect("an active plugin");
    let (_, _, status) = block(&plugin, last, 16);
    assert!(!status.attend);
}

#[test]
fn a_text_that_is_no_state_changes_nothing() {
    let plugin = Plugin::new();
    let before = plugin.save();
    let Err(Error::State(error)) = plugin.load(b"{\"format\": 3}") else {
        panic!("a state of three");
    };
    assert_eq!(error.pointer, "/format");
    assert_eq!(plugin.save(), before);
    // A state whose digest is not its patch's is taken, and said to be so.
    let text = before
        .expect("a state")
        .replacen("\"patch.sha256\": \"", "\"patch.sha256\": \"00", 1);
    plugin.load(text.as_bytes()).expect("a state");
    let reports = plugin.attend().expect("a word").reports;
    assert_eq!(
        reports,
        ["the state gives the patch of part 1 a digest that is not that of its values"]
    );
    // One that the engine does not take leaves the plugin without an engine, and as it was.
    let mut state = State::new();
    assert!(state.set_setting(number("tuning.source"), Value::Choice(2)));
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    let refused = plugin.activate(RATE);
    assert!(matches!(
        refused,
        Err(Error::Refused(Refusal::Setting {
            name: "tuning.source",
            ..
        }))
    ));
    assert_eq!(saved(&plugin), state);
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(plugin.activate(RATE), Err(Error::Active));
}

#[test]
fn dump_requests_are_answered() {
    let voices = voices();
    let state = furnished(&voices[..5]);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    let export = Export::default();
    // The voice as the block of the request has it.
    let request = syx::write_request(channel(3), Requested::Voice);
    block(&plugin, &[(0, midi([0xc0, 1, 0])), (1, sysex(&request))], 32);
    let attention = plugin.attend().expect("a word");
    assert!(attention.asks.contains(&Ask::Process));
    let expected = syx::write_voice(&state.memory[1].value().voice, channel(3), export).0;
    let (_, sent, _) = block(&plugin, &[], 32);
    assert_eq!(sent.messages, [(0, 0, expected.clone())]);
    assert_eq!(
        attention.reports,
        ["the dump sent does not hold as they are 1 names that do not fit ten characters of ASCII"]
    );
    // One that waits while the host flushes alone, and then one after another.
    plugin.flush(&&[(0, sysex(&request))][..]).expect("a flush");
    assert_eq!(plugin.attend().expect("a word").asks, [Ask::Process]);
    plugin.flush(&&[(0, sysex(&request))][..]).expect("a flush");
    plugin.attend().expect("a word");
    let (_, sent, _) = block(&plugin, &[], 32);
    assert_eq!(sent.messages, [(0, 0, expected.clone()), (0, 0, expected)]);
    // The memory's 32, VOICE INIT after those that it holds.
    let bank: [Voice; 32] = std::array::from_fn(|place| {
        state
            .memory
            .get(place)
            .map_or_else(Voice::init, |stored| stored.value().voice.clone())
    });
    let (dump, reports) = answered(&plugin, 2, Requested::Bank);
    assert_eq!(dump, Some(syx::write_bank(&bank, channel(3), export).0));
    assert_eq!(reports.len(), 1);
    // What the patch has not is not sent, until it has it.
    let asked = [
        Requested::Supplement,
        universal(*b"FKSYE "),
        Requested::Supplements,
        universal(*b"FKSYC "),
    ];
    for requested in asked {
        assert_eq!(answered(&plugin, 0, requested), (None, Vec::new()), "{requested:?}");
    }
    let mut patch = state.parts()[0].patch.clone();
    assert!(patch.supplement.is_none());
    let (supplement, fractional) = companions();
    patch.supplement = Some(supplement.clone());
    patch.fractional_scaling = Some(fractional.clone());
    let mut full = state.clone();
    assert!(full.set_patch(0, patch.clone()));
    full.memory = vec![Stored::new(patch.clone()); 40];
    plugin.load(state::write(&full).as_bytes()).expect("a state");
    plugin.attend().expect("a word");
    let (first, second) = (channel(3), export);
    let expected = [
        syx::write_supplement(&supplement, first, second).0,
        syx::write_fractional_scaling(&fractional, first).0,
        syx::write_supplements(&std::array::from_fn(|_| supplement.clone()), first, second).0,
        syx::write_fractional_scalings(&vec![fractional; 32], first).0,
    ];
    for (requested, expected) in asked.into_iter().zip(expected) {
        assert_eq!(answered(&plugin, 0, requested).0, Some(expected), "{requested:?}");
    }
    // Nor is one of 32 where fewer have it, or of what comes later: a TX7's condition, and the micro
    // tunings.
    for requested in [Requested::Condition, universal(*b"MCRYE "), universal(*b"MCRYC ")] {
        assert_eq!(answered(&plugin, 0, requested).0, None, "{requested:?}");
    }
    full.memory.truncate(31);
    plugin.load(state::write(&full).as_bytes()).expect("a state");
    plugin.attend().expect("a word");
    for requested in [Requested::Supplements, universal(*b"FKSYC ")] {
        assert_eq!(answered(&plugin, 0, requested).0, None, "{requested:?}");
    }
}

#[test]
fn a_request_for_the_memory_is_answered_on_every_channel() {
    let (supplement, fractional) = companions();
    let mut patch = of_a_dump(&voices()[0]);
    (patch.supplement, patch.fractional_scaling) = (Some(supplement.clone()), Some(fractional.clone()));
    let mut state = State::new();
    assert!(state.set_patch(0, patch.clone()));
    state.memory = vec![Stored::new(patch.clone()); 32];
    // A part that receives the first group's fourth channel alone.
    let part = &mut state.parts_mut()[0];
    (part.omni, part.channel) = (false, Index::new(3).expect("a channel"));
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    let (on, export) = (channel(3), Export::default());
    let bank = std::array::from_fn(|_| patch.voice.clone());
    let supplements = std::array::from_fn(|_| supplement.clone());
    let scalings = vec![fractional.clone(); 32];
    // Each with whether it is for the memory's.
    let asked = [
        (Requested::Voice, false, syx::write_voice(&patch.voice, on, export).0),
        (Requested::Bank, true, syx::write_bank(&bank, on, export).0),
        (
            Requested::Supplement,
            false,
            syx::write_supplement(&supplement, on, export).0,
        ),
        (
            Requested::Supplements,
            true,
            syx::write_supplements(&supplements, on, export).0,
        ),
        (
            universal(*b"FKSYE "),
            false,
            syx::write_fractional_scaling(&fractional, on).0,
        ),
        (
            universal(*b"FKSYC "),
            true,
            syx::write_fractional_scalings(&scalings, on).0,
        ),
    ];
    for group in [0, 7] {
        for (requested, whole, dump) in &asked {
            let expected = (*whole || group == 0).then(|| dump.clone());
            assert_eq!(
                answered(&plugin, group, *requested).0,
                expected,
                "{group} {requested:?}"
            );
        }
    }
}

#[test]
fn an_answer_is_written_as_the_settings_say() {
    let request = syx::write_request(channel(0), Requested::Voice);
    // A level between two steps of its scale, and a rate beyond its own.
    for (beyond, expected) in [(0, [41.0, 120.0]), (1, [41.0, 99.0])] {
        let mut state = State::new();
        assert!(state.set_setting(number("syx.export_out_of_range"), Value::Choice(beyond)));
        for (name, value) in [("voice.op1.output_level", 40.7), ("voice.op1.eg.rate.1", 120.0)] {
            let parameter = PartParameter::of_name(name).expect("a parameter");
            assert!(state.parts_mut()[0].set_value(parameter, value));
        }
        let plugin = Plugin::new();
        plugin.load(state::write(&state).as_bytes()).expect("a state");
        plugin.activate(RATE).expect("an active plugin");
        block(&plugin, &[(0, sysex(&request))], 16);
        plugin.attend().expect("a word");
        let (_, sent, _) = block(&plugin, &[], 16);
        let [(_, _, bytes)] = &sent.messages[..] else {
            panic!("{sent:?}");
        };
        let Ok(Sysex::Dump(dump)) = syx::decode(bytes, Options::default()) else {
            panic!("a dump");
        };
        let Content::Voice(voice) = dump.content else {
            panic!("a voice");
        };
        let operator = &voice.operators[0];
        assert_eq!(
            [operator.output_level.get(), operator.envelope.rates[0].get()],
            expected
        );
    }
}

#[test]
fn what_the_reader_finds_is_reported_and_what_finds_no_room_is_counted() {
    let mut state = State::new();
    assert!(state.set_setting(number("syx.report_bytes"), Value::Integer(150)));
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.attend().expect("a word");
    plugin.activate(RATE).expect("an active plugin");
    let reports = || plugin.attend().expect("a word").reports;
    // A step beyond its scale, a length that is none, and another maker's.
    let beyond = [0xf0, 0x43, 0x10, 0x00, 0x00, 120, 0xf7];
    let short = [0xf0, 0x43, 0x00, 0x00, 0x01, 0x1b, 0xf7];
    let other = [0xf0, 0x41, 0x10, 0xf7];
    block(
        &plugin,
        &[(0, sysex(&beyond)), (0, sysex(&short)), (9, sysex(&other))],
        16,
    );
    let found = reports();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("a parameter change that came: "), "{found:?}");
    assert_eq!(
        found[1],
        "a system-exclusive message that came: a message of the wrong length for its kind"
    );
    // Room for three pieces of 60 bytes: a voice's dump fits, and nothing after it.
    let (voice, _) = syx::write_voice(&voices()[0], channel(0), Export::default());
    assert_eq!(voice.len(), 163);
    // One whose first value is a step beyond its scale.
    let mut dump = voice.clone();
    dump[6] = 120;
    dump[161] = dump[6..161]
        .iter()
        .fold(0_u8, |sum, &byte| sum.wrapping_add(byte))
        .wrapping_neg()
        & 0x7f;
    block(&plugin, &[(0, sysex(&dump))], 16);
    let found = reports();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("a dump that came: "), "{found:?}");
    let messages = [(0, sysex(&voice)), (1, sysex(&beyond)), (2, sysex(&beyond))];
    let (_, _, status) = block(&plugin, &messages, 16);
    assert!(status.attend);
    assert_eq!(
        reports(),
        ["2 system-exclusive messages passed by unread: more than `syx.report_bytes` came at once"]
    );
    // One that comes in packets is put together in as much room, and not read without it.
    let long: Vec<(u32, Message<'_>)> = packets(0, &voice).into_iter().map(|packet| (0, packet)).collect();
    block(&plugin, &long, 16);
    assert_eq!(
        reports(),
        ["1 system-exclusive messages passed by unread: more than `syx.report_bytes` came at once"]
    );
    // What they do is done all the same, and there is room again.
    assert_eq!(plugin.value(named("voice.op6.eg.rate.1")), Some(120.0));
    let feedback = set(named("voice.feedback"), 3.0);
    block(&plugin, &[(0, sysex(&beyond)), (1, feedback)], 16);
    assert_eq!(reports().len(), 1);
    block(&plugin, &[], 16);
    assert_eq!(reports(), Vec::<String>::new());
}

#[test]
fn a_host_sees_the_shape_that_the_settings_ask_for() {
    let mut state = State::new();
    for (name, value) in [
        ("part.count", Value::Integer(4)),
        ("voice.count", Value::Integer(7)),
        ("output.channels", Value::Choice(1)),
        ("lfo.scope", Value::Choice(1)),
    ] {
        assert!(state.set_setting(number(name), value));
    }
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    let mut shape = Shape {
        extent: Extent::new(4, 6),
        channels: 1,
        voices: 7,
        lfo_per_voice: true,
        supplements: vec![false; 4],
    };
    assert_eq!(plugin.shape(), Some(shape.clone()));
    plugin.activate(RATE).expect("an active plugin");
    // While it is active another state's shape is to come.
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
    let coming = plugin.coming_shape().expect("a shape");
    assert_eq!(
        (coming.extent, coming.channels, coming.voices, coming.lfo_per_voice),
        (Extent::new(2, 6), 2, 16, false)
    );
    assert_eq!(
        plugin.shape().map(|shape| (shape.extent.parts(), shape.channels)),
        Some((4, 1))
    );
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(plugin.shape(), plugin.coming_shape());
    assert_eq!(
        plugin.shape().map(|shape| (shape.extent.parts(), shape.channels)),
        Some((2, 2))
    );
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    // The dump of a supplement, for the first part.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx/supplement.syx");
    let bytes = std::fs::read(path).expect("a seed");
    let supplement = syx::read(&bytes, Options::default())
        .find(|message| {
            matches!(&message.result, Ok(Sysex::Dump(dump)) if matches!(dump.content, Content::Supplement(_)))
        })
        .expect("a supplement");
    let message = &bytes[supplement.offset..supplement.offset + supplement.length];
    let Ok(Sysex::Dump(dump)) = supplement.result else {
        panic!("a dump");
    };
    block(
        &plugin,
        &[(
            0,
            Message::Sysex {
                group: dump.channel.get() >> 4,
                bytes: message,
            },
        )],
        16,
    );
    shape.supplements[0] = true;
    assert_eq!(plugin.shape(), Some(shape));
}

#[test]
fn more_memory_than_there_is_is_refused_by_name() {
    // Voices of some kilobytes each, which no machine holds so many of, though a system may
    // grant them; and a kernel of a million years.
    let refused = |name: &str, value: Value| {
        let mut state = State::new();
        assert!(state.set_setting(number(name), value), "{name}");
        let plugin = Plugin::new();
        plugin.load(state::write(&state).as_bytes()).expect("a state");
        let refused = plugin.activate(RATE);
        // It plays as soon as its state asks for less.
        plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
        plugin.activate(RATE).expect("an active plugin");
        refused
    };
    let refusal = Error::Refused(Refusal::Memory);
    let expected = Err(refusal.clone());
    assert_eq!(refused("voice.count", Value::Integer(1 << 30)), expected);
    assert_eq!(refused("syx.report_bytes", Value::Integer(1 << 50)), expected);
    assert_eq!(refused("output.kernel_s", Value::Number(3e13)), expected);
    assert_eq!(refusal.to_string(), "the memory for the voices cannot be had");
}

/// Messages that call back the plugin that takes them, as a host that breaks the rules of threads
/// would from another.
struct Meddling<'a>(&'a Plugin);

impl Input for Meddling<'_> {
    fn count(&self) -> usize {
        assert!(self.0.process(&&[][..], &mut Sent::default(), &mut []).is_none());
        assert!(self.0.flush(&&[][..]).is_none());
        assert!(self.0.reset().is_none());
        assert_eq!(self.0.activate(RATE), Err(Error::Busy));
        assert_eq!(self.0.deactivate(), Err(Error::Busy));
        // The main thread's half is another's.
        assert!(self.0.save().is_some());
        0
    }

    fn message(&self, _: usize) -> (u32, Option<Message<'_>>) {
        (0, None)
    }
}

#[test]
fn a_call_into_a_half_that_is_in_use_is_refused() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    let (mut left, mut right) = (vec![0.0; 8], vec![0.0; 8]);
    let status = plugin.process(&Meddling(&plugin), &mut Sent::default(), &mut [&mut left, &mut right]);
    assert_eq!(
        status,
        Some(Status {
            quiet: true,
            attend: false
        })
    );
}

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    fn below(&mut self, count: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        u32::try_from((z ^ (z >> 31)) % u64::from(count)).expect("below 32 bits")
    }

    fn byte(&mut self, count: u32) -> u8 {
        u8::try_from(self.below(count)).expect("below a byte")
    }
}

#[test]
fn two_threads_agree_in_the_end() {
    let voices = voices();
    let states: Vec<String> = [2, 5, 9]
        .into_iter()
        .map(|count| state::write(&furnished(&voices[..count])))
        .collect();
    let (all, _) = bank(&voices);
    let request = syx::write_request(channel(0), Requested::Bank);
    let plugin = Plugin::new();
    plugin.load(states[0].as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    let blocks = if cfg!(debug_assertions) { 600 } else { 6000 };
    std::thread::scope(|scope| {
        let audio = scope.spawn(|| {
            let mut random = Random(0x0061_7564_696F);
            for _ in 0..blocks {
                let messages: Vec<(u32, Message<'_>)> = (0..random.below(4))
                    .map(|_| {
                        let message = match random.below(8) {
                            0 => sysex(&all),
                            1 | 2 => sysex(&request),
                            3 => midi([0xc0, random.byte(34), 0]),
                            4 => on(48 + random.byte(24)),
                            5 => Message::NoteOff(Notes::ALL),
                            _ => set(named("voice.feedback"), f64::from(random.below(8))),
                        };
                        (random.below(32), message)
                    })
                    .collect();
                let (left, ..) = block(&plugin, &messages, 32);
                assert!(left.iter().all(|x| x.is_finite()));
            }
        });
        let mut random = Random(0x6D61_696E);
        while !audio.is_finished() {
            match random.below(5) {
                0 => plugin
                    .load(states[usize::from(random.byte(3))].as_bytes())
                    .expect("a state"),
                1 => {
                    let state = saved(&plugin);
                    assert!(state.memory.len() >= 2);
                }
                2 => {
                    let feedback = plugin.value(named("voice.feedback")).expect("a value");
                    assert!((0.0..=7.0).contains(&feedback));
                }
                _ => {
                    plugin.attend().expect("a word");
                }
            }
        }
    });
    // The values that sound are those that are saved, once the last state has been taken.
    plugin.attend().expect("a word");
    block(&plugin, &[], 16);
    let sounding = plugin.save();
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(plugin.save(), sounding);
}

/// An answer holds the values of the block that brought its request, or later ones, wherever the
/// main thread's calls lie among the blocks: two output levels count the blocks.
#[test]
fn an_answer_is_never_older_than_its_request() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an active plugin");
    let request = syx::write_request(channel(0), Requested::Voice);
    let blocks = if cfg!(debug_assertions) { 1000 } else { 9000 };
    std::thread::scope(|scope| {
        let audio = scope.spawn(|| {
            let levels = ["voice.op1.output_level", "voice.op2.output_level"].map(named);
            let mut asked = VecDeque::new();
            let mut last = 0;
            for n in 0..blocks {
                let messages = [
                    (0, set(levels[0], f64::from(n / 100))),
                    (0, set(levels[1], f64::from(n % 100))),
                    (0, sysex(&request)),
                ];
                // Eight at most wait, for which there is room, and none for ever.
                let mut messages = &messages[..];
                let start = Instant::now();
                asked.push_back(n);
                loop {
                    let (_, sent, _) = block(&plugin, messages, 1);
                    messages = &[];
                    for (_, _, bytes) in sent.messages {
                        let Ok(Sysex::Dump(dump)) = syx::decode(&bytes, Options::default()) else {
                            panic!("a dump");
                        };
                        let Content::Voice(voice) = dump.content else {
                            panic!("a voice");
                        };
                        let [tens, ones] = [0, 1].map(|op: usize| voice.operators[op].output_level.get());
                        let held = 100.0f64.mul_add(tens, ones);
                        let from: i32 = asked.pop_front().expect("a request");
                        assert!(
                            (f64::from(from)..=f64::from(n)).contains(&held),
                            "{held} for {from} at {n}"
                        );
                        last = from;
                    }
                    if asked.len() < 8 {
                        break;
                    }
                    assert!(start.elapsed() < Duration::from_mins(1), "no answer");
                }
            }
            assert!(last >= blocks - 9, "{last}");
        });
        while !audio.is_finished() {
            plugin.attend().expect("a word");
        }
    });
}

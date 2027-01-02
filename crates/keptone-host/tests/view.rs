// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What an editor sees of a plugin (docs/DESIGN.md §5): the patch that the first part has that is
//! on, and the output's samples, each with its place in the signal.

use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use keptone_engine::engine::{Key, Notes, Played};
use keptone_engine::voice::Working;
use keptone_host::io::{Message, Output};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Plugin, Status};
use keptone_host::view::{Heard, SAMPLES, View};
use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind as Edges};
use keptone_model::id::PartParameter;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::voice::{Algorithm, Name};

const RATE: f64 = 48_000.0;

/// How many samples find room: a quarter of a second in whole pieces.
const ROOM: usize = 12_032;

/// A host that hears nothing of what the plugin says.
struct Unheard;

impl Output for Unheard {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// A block of so many samples of messages, both of its channels, and how the plugin is after it.
fn block(plugin: &Plugin, messages: &[(u32, Message<'_>)], samples: usize) -> ([Vec<f64>; 2], Status) {
    let (mut left, mut right) = (vec![0.0; samples], vec![0.0; samples]);
    let status = plugin.process(&messages, &mut Unheard, &mut [&mut left, &mut right]);
    ([left, right], status.expect("an active plugin"))
}

fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A note's start on the first channel.
fn on(number: u8) -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    }
}

/// Its release.
fn off(number: u8) -> Message<'static> {
    Message::NoteOff(Notes::on(0, key(number)))
}

/// A value that the host gives a parameter of a part, by its name.
fn set(part: u16, name: &str, value: f64) -> Message<'static> {
    let parameter = Parameter::Part(part, PartParameter::of_name(name).expect("a parameter"));
    Message::Set { parameter, value }
}

fn patch(name: &str, algorithm: u8) -> (String, Algorithm) {
    (name.into(), Algorithm::new(algorithm).expect("an algorithm"))
}

/// The name and the algorithm of the patch that the first part has that is on, as the main thread has left it last.
fn see(view: &mut View) -> (String, Algorithm) {
    view.look();
    let seen = view.seen();
    let voice = &seen.parts[seen.first()].patch.voice;
    (voice.name.as_str().into(), voice.algorithm)
}

/// The pieces that have come.
fn heard(view: &View) -> Vec<Heard> {
    let mut pieces = Vec::new();
    view.hear(|piece| pieces.push(*piece));
    pieces
}

/// The samples of pieces from a place on, one after another with nothing between them but silence after one that says
/// so.
fn joined(pieces: &[Heard], from: u64) -> [Vec<f64>; 2] {
    let (mut channels, mut place, mut silent) = ([Vec::new(), Vec::new()], from, false);
    for piece in pieces {
        assert!(
            piece.from == place || silent && piece.from > place,
            "{} at {place}",
            piece.from
        );
        assert!((1..=SAMPLES).contains(&piece.count));
        let silence = usize::try_from(piece.from - place).expect("a few");
        for (channel, samples) in channels.iter_mut().zip(&piece.samples) {
            channel.resize(channel.len() + silence, 0.0);
            channel.extend_from_slice(&samples[..piece.count]);
        }
        (place, silent) = (piece.end(), piece.last);
    }
    channels
}

/// Holds what was heard against what the host was given, and tells of the first sample that is another.
fn assert_same(heard: &[Vec<f64>; 2], given: &[&[f64]; 2]) {
    for (heard, given) in heard.iter().zip(given) {
        assert_eq!(heard.len(), given.len());
        let other = heard
            .iter()
            .zip(*given)
            .position(|(heard, given)| heard.to_bits() != given.to_bits());
        assert_eq!(other, None);
    }
}

/// The text of a state with some settings of its own.
fn state_with(changes: &[(&str, Value)]) -> String {
    let mut state = State::new();
    for (name, value) in changes {
        assert!(state.set_setting(settings::number_of(name).expect("a setting"), *value));
    }
    state::write(&state)
}

#[test]
fn an_editor_sees_the_patch_of_the_first_part_that_is_on() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    assert_eq!(see(&mut view), patch("INIT VOICE", 1));
    // A state whose first part has a patch of its own, and whose memory has a voice.
    let mut state = State::new();
    let whole = |name: &str, algorithm: u8| {
        let mut patch = Patch::init();
        patch.voice.name = Name::new(name.into());
        patch.voice.algorithm = Algorithm::new(algorithm).expect("an algorithm");
        patch
    };
    assert!(state.set_patch(0, whole("今の音色, with a longer name than a dump holds", 18)));
    state.memory.push(Stored::new(whole("In the memory", 5)));
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    let given = patch("今の音色, with a longer name than a dump holds", 18);
    assert_eq!(see(&mut view), given);
    // While the plugin is active the audio thread's values come with the main thread's next call, for which they ask.
    plugin.activate(RATE).expect("an activation");
    block(&plugin, &[], 64);
    plugin.attend().expect("the main thread's half");
    let mut change = |message: Message<'_>| {
        let (_, status) = block(&plugin, &[(3, message)], 64);
        assert!(status.attend);
        assert!(!view.look());
        plugin.attend().expect("the main thread's half");
        see(&mut view)
    };
    assert_eq!(change(set(0, "voice.algorithm", 31.0)).1, patch("", 31).1);
    let program = Message::Midi {
        group: 0,
        bytes: [0xc0, 0, 0],
    };
    assert_eq!(change(program), patch("In the memory", 5));
    assert_eq!(change(set(1, "part.on", 1.0)), patch("In the memory", 5));
    assert_eq!(change(set(0, "part.on", 0.0)), patch("INIT VOICE", 1));
    assert_eq!(change(set(1, "voice.algorithm", 12.0)), patch("INIT VOICE", 12));
    // Where none is on it is the first one.
    assert_eq!(change(set(1, "part.on", 0.0)), patch("In the memory", 5));
    // Another editor sees the same. Once all have gone, the main thread is called for no value.
    let another = plugin.view().expect("a view");
    assert_eq!(another.seen(), view.seen());
    drop((view, another));
    plugin.attend().expect("the main thread's half");
    block(&plugin, &[], 64);
    let (_, status) = block(&plugin, &[(0, set(0, "voice.algorithm", 7.0))], 64);
    assert!(!status.attend);
}

/// As many as `part.count` has of them by the settings in force: what would be done to one of a state that came meanwhile
/// with more of them would find no place where the sound is made.
#[test]
fn an_editor_sees_the_parts_that_play() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    plugin.activate(RATE).expect("an activation");
    let mut before = 2;
    for count in [3, 1, 4] {
        let state = state_with(&[("part.count", Value::Integer(count))]);
        plugin.load(state.as_bytes()).expect("a state");
        block(&plugin, &[], 64);
        plugin.attend().expect("the main thread's half");
        let count = usize::try_from(count).expect("a few");
        let another = plugin.view().expect("a view");
        view.look();
        let seen = [&view, &another].map(|view| view.seen().parts.len());
        assert_eq!(seen, [count.min(before); 2], "{count} after {before}");
        // Whatever a host sees from then on has its value, and is there for the editor.
        plugin.deactivate().expect("an end");
        let own = PartParameter::of_name("voice.op1.output_level").expect("a parameter");
        let last = Parameter::Part(u16::try_from(count - 1).expect("a few"), own);
        assert_eq!(plugin.value(last), Some(99.0));
        view.look();
        assert_eq!(view.seen().parts.len(), count);
        plugin.activate(RATE).expect("an activation");
        view.look();
        assert_eq!(view.seen().parts.len(), count);
        before = count;
    }
}

#[test]
fn an_editor_sees_the_settings_by_which_the_plugin_plays() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    let number = settings::number_of("eg.clock_hz").expect("a setting");
    let mut clock = || {
        view.look();
        view.seen().settings.get(number)
    };
    let [own, other] = [49_096.0, 60_000.0].map(|hertz| Some(Value::Number(hertz)));
    plugin.activate(48_000.0).expect("an activation");
    assert_eq!(clock(), own);
    let state = state_with(&[("eg.clock_hz", Value::Number(60_000.0))]);
    plugin.load(state.as_bytes()).expect("a state");
    // Another state's hold once the plugin is activated again.
    assert_eq!(clock(), own);
    plugin.deactivate().expect("the end of it");
    assert_eq!(clock(), other);
    plugin.activate(48_000.0).expect("an activation");
    assert_eq!(clock(), other);
}

#[test]
fn an_editor_hears_every_sample_of_the_output() {
    let plugin = Plugin::new();
    let view = plugin.view().expect("a view");
    assert_eq!(view.hear(|_| ()), None);
    plugin.activate(RATE).expect("an activation");
    assert_eq!(view.hear(|_| ()), Some(RATE));
    let mut given = [Vec::new(), Vec::new()];
    let mut pieces = Vec::new();
    // Two notes, of which the second ends first, in blocks of many lengths.
    let mut messages = vec![(100, on(69)), (9_000, on(57)), (15_000, off(57)), (22_000, off(69))];
    let mut quiet = false;
    for length in [1, 64, 65, 500, 127, 3, 1024, 0, 700].into_iter().cycle() {
        let at = given[0].len();
        let within = messages.iter().take_while(|(place, _)| *place < at + length).count();
        let mine: Vec<(u32, Message<'_>)> = messages
            .drain(..within)
            .map(|(place, message)| (u32::try_from(place - at).expect("a place"), message))
            .collect();
        let (channels, status) = block(&plugin, &mine, length);
        for (all, channel) in given.iter_mut().zip(&channels) {
            all.extend_from_slice(channel);
        }
        if length % 5 != 0 {
            pieces.extend(heard(&view));
        }
        // It ends with the block after which nothing sounds, and goes on with none.
        if quiet && length > 0 {
            break;
        }
        quiet = status.quiet && messages.is_empty();
    }
    pieces.extend(heard(&view));
    let end = pieces
        .iter()
        .position(|piece| piece.last && piece.from > 100)
        .expect("an end");
    assert_eq!(end + 1, pieces.len());
    let own = joined(&pieces, 0);
    let count = own[0].len();
    assert!(count < given[0].len() && given[0][count..].iter().all(|sample| *sample == 0.0));
    assert_same(&own, &given.each_ref().map(|channel| &channel[..count]));
    assert!(own[0].iter().any(|sample| *sample != 0.0));
    // The note that started last, as long as it sounds: the operators' envelopes end at once.
    let at = |place: u64| {
        pieces
            .iter()
            .rfind(|piece| piece.from <= place)
            .expect("a piece")
            .newest
    };
    let latency = plugin.latency().expect("the main thread's half");
    let near = |place: u64, hertz: f64, start: u64| {
        let newest = at(place).expect("a note");
        let frequency = newest.frequency;
        assert!((frequency / hertz - 1.0).abs() <= 1e-14, "{frequency} at {place}");
        assert_eq!(newest.from, start + latency);
    };
    near(5_000, 440.0, 100);
    near(12_000, 220.0, 9_000);
    near(20_000, 440.0, 100);
    assert_eq!(at(0), None);
    assert_eq!(pieces.last().expect("a piece").newest, None);
    // How many of them sound, from the first block's end after a key on.
    let voices = |place: u64| {
        pieces
            .iter()
            .rfind(|piece| piece.from <= place)
            .expect("a piece")
            .voices
    };
    assert_eq!([0, 5_000, 12_000, 20_000].map(voices), [0, 1, 2, 1]);
    assert_eq!(pieces.last().expect("a piece").voices, 0);
    // Each is held until it is let go, by the first part.
    for piece in &pieces {
        assert_eq!(piece.doing.is_some(), piece.newest.is_some());
        let own = piece.newest.zip(piece.doing);
        assert!(own.is_none_or(|(newest, doing)| {
            let ends = [(100, 22_000), (9_000, 15_000)].map(|own| (own.0 + latency, own.1 + latency));
            let is_let_go = |until| ends.contains(&(newest.from, until));
            doing.part == 0 && doing.until.is_none_or(is_let_go)
        }));
    }
}

/// What the operators of the newest note did as the last block ended, unless a view has had it.
fn operators(view: &View) -> Vec<Working> {
    let mut operators = Vec::new();
    view.hear_operators(|own| operators = own.to_vec());
    operators
}

/// Their gains.
fn gains(view: &View) -> Vec<f64> {
    operators(view).iter().map(|own| own.gain).collect()
}

#[test]
fn an_editor_hears_what_every_operator_of_the_newest_note_does() {
    for count in [6, 9, 3] {
        let plugin = Plugin::new();
        let mut view = plugin.view().expect("a view");
        let mut state = State::new();
        let number = settings::number_of("graph.operators").expect("a setting");
        assert!(state.set_setting(number, Value::Integer(count)));
        // OP9 is heard beside OP1 where it is played, by a graph of the patch's own.
        let edge = (8 < count).then_some(Edge {
            from: 8,
            to: 0,
            kind: Edges::Modulation,
        });
        let patch = &mut state.parts_mut()[0].patch;
        let graph = Graph::new(if edge.is_some() { 9 } else { 6 }, edge, [0]).expect("a graph");
        assert!(patch.user_graph.draw(&graph));
        patch.play_user_graph();
        for (operator, level) in [(1, 90.0), (9, 70.0)] {
            let own = PartParameter::of_name(&format!("voice.op{operator}.output_level")).expect("a parameter");
            assert!(state.parts_mut()[0].set_value(own, level));
        }
        plugin.load(state::write(&state).as_bytes()).expect("a state");
        plugin.activate(RATE).expect("an activation");
        assert_eq!(operators(&view), []);
        block(&plugin, &[(0, on(60))], 2_000);
        let own = operators(&view);
        // As many as are there, and those of a voice's six that are not played are silent.
        assert_eq!(own.len(), usize::try_from(count.max(6)).expect("a few"));
        let heard: Vec<usize> = (0..own.len()).filter(|k| own[*k].gain > 0.0).collect();
        assert_eq!(heard, if count == 9 { vec![0, 8] } else { vec![0] });
        assert!(heard.iter().all(|k| own[*k].level == 0.0), "{own:?}");
        assert!(own.iter().all(|own| (own.gain > 0.0) == own.level.is_finite()));
        // Once.
        assert_eq!(operators(&view), []);
        // And as many until the next activation, whoever comes while there are other settings for that.
        view.look();
        view.set(number, Value::Integer(if count == 6 { 12 } else { 6 }));
        plugin.attend().expect("the main thread's half");
        assert!(view.seen().waits());
        let another = plugin.view().expect("a view");
        block(&plugin, &[], 2_000);
        for view in [&view, &another] {
            let later = operators(view);
            assert_eq!(later.len(), own.len());
            assert!((0..own.len()).all(|k| (later[k].gain > 0.0) == heard.contains(&k)));
        }
    }
}

#[test]
fn the_voices_of_every_part_are_counted() {
    let plugin = Plugin::new();
    let view = plugin.view().expect("a view");
    let mut state = State::new();
    for part in state.parts_mut() {
        for name in ["part.on", "part.omni"] {
            assert!(part.set_value(PartParameter::of_name(name).expect("a parameter"), 1.0));
        }
    }
    let parts = state.parts().len();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an activation");
    for (keys, message) in [(1, on(60)), (2, on(64)), (1, off(60))] {
        block(&plugin, &[(0, message)], 4_096);
        assert_eq!(heard(&view).last().expect("a piece").voices, keys * parts);
    }
    // None sounds once the last note has ended, though the output goes on with it for a while.
    block(&plugin, &[(0, off(64))], 16);
    for _ in 0..200 {
        block(&plugin, &[], 16);
    }
    let counts: Vec<(usize, bool)> = heard(&view).iter().map(|piece| (piece.voices, piece.last)).collect();
    assert!(
        counts.contains(&(0, false)) && counts.last() == Some(&(0, true)),
        "{counts:?}"
    );
}

#[test]
fn an_editor_hears_from_where_on_a_note_is_let_go() {
    let plugin = Plugin::new();
    let view = plugin.view().expect("a view");
    // Whose release takes a while.
    let mut state = State::new();
    let rate = PartParameter::of_name("voice.op1.eg.rate.4").expect("a rate");
    assert!(state.parts_mut()[0].set_value(rate, 40.0));
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an activation");
    block(&plugin, &[(50, on(60))], 500);
    block(&plugin, &[(200, off(60))], 500);
    block(&plugin, &[], 500);
    let latency = plugin.latency().expect("the main thread's half");
    let mut untils: Vec<Option<u64>> = heard(&view)
        .iter()
        .filter_map(|piece| Some(piece.doing?.until))
        .collect();
    untils.dedup();
    assert_eq!(untils, [None, Some(700 + latency)]);
}

#[test]
fn the_loudest_of_the_notes_is_told_to_whoever_asks_for_it() {
    let plugin = Plugin::new();
    // Whose first operator falls while it is held.
    let mut state = State::new();
    for (name, value) in [("rate.2", 40.0), ("level.2", 60.0), ("level.3", 60.0)] {
        let own = PartParameter::of_name(&format!("voice.op1.eg.{name}")).expect("a parameter");
        assert!(state.parts_mut()[0].set_value(own, value));
    }
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    let [one, other] = [(); 2].map(|()| plugin.view().expect("a view"));
    plugin.activate(RATE).expect("an activation");
    block(&plugin, &[(0, on(60))], 20_000);
    assert_eq!(gains(&one), gains(&other));
    // The newest one is let go, whose release is over before the first one has fallen far.
    one.ask_for_the_loudest(true);
    let mut most: f64 = 0.0;
    for messages in [&[(0, on(64))][..], &[], &[(0, off(64))], &[]] {
        block(&plugin, messages, 480);
        let (loudest, own) = (operators(&one), operators(&other));
        assert!(loudest[0].gain >= own[0].gain);
        most = most.at_least(loudest[0].gain - own[0].gain);
        for (k, (loudest, own)) in loudest.iter().zip(&own).enumerate() {
            assert_eq!(loudest.level, own.level);
            assert!(k == 0 || loudest.gain == 0.0);
        }
    }
    assert!(most > 0.01, "{most}");
    one.ask_for_the_loudest(false);
    block(&plugin, &[], 480);
    assert_eq!(gains(&one), gains(&other));
}

#[test]
fn a_place_counts_the_samples_for_which_the_plugin_slept() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an activation");
    let render = |time: u64, messages: &[(u32, Message<'_>)]| {
        plugin.arrive(Some(time)).expect("the audio thread's half");
        block(&plugin, messages, 250)
    };
    render(1_000, &[]);
    // An editor that comes later has the same places.
    let view = plugin.view().expect("a view");
    render(1_250, &[(0, on(60))]);
    render(1_500, &[]);
    render(9_000, &[]);
    let pieces = heard(&view);
    let stretches: Vec<(u64, u64)> = pieces
        .chunk_by(|one, next| one.end() == next.from)
        .map(|stretch| (stretch[0].from, stretch[stretch.len() - 1].end()))
        .collect();
    // What fills no piece yet comes with what follows.
    assert_eq!(stretches, [(250, 750), (8_000, 8_192)]);
    // A note's start is such a place as well, whatever the engine counts from.
    let latency = plugin.latency().expect("the main thread's half");
    let starts = |pieces: &[Heard]| -> Vec<u64> {
        let mut starts: Vec<u64> = pieces.iter().filter_map(|piece| Some(piece.newest?.from)).collect();
        starts.dedup();
        starts
    };
    assert_eq!(starts(&pieces)[0], 250 + latency);
    plugin.reset().expect("the audio thread's half");
    block(&plugin, &[], 100);
    block(&plugin, &[(30, on(60))], 250);
    assert_eq!(starts(&heard(&view)), [8_250 + 130 + latency]);
}

#[test]
fn both_channels_are_the_one_that_there_is() {
    let plugin = Plugin::new();
    let mono = state_with(&[("output.channels", Value::Choice(1))]);
    plugin.load(mono.as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an activation");
    let view = plugin.view().expect("a view");
    let mut only = vec![0.0; 1_984];
    let messages: &[(u32, Message<'_>)] = &[(0, on(60))];
    plugin
        .process(&messages, &mut Unheard, &mut [&mut only])
        .expect("an active plugin");
    assert_same(&joined(&heard(&view), 0), &[&only, &only]);
}

#[test]
fn what_finds_no_room_is_not_sent() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an activation");
    let view = plugin.view().expect("a view");
    let mut given = [Vec::new(), Vec::new()];
    // The stretches of the output that it hears, each the host's own samples, of the blocks since it did last, of which
    // the first brings the messages.
    let mut take = |messages: &[(u32, Message<'_>)], lengths: &[usize]| -> Vec<(usize, usize)> {
        for (n, length) in lengths.iter().enumerate() {
            let (channels, _) = block(&plugin, if n == 0 { messages } else { &[] }, *length);
            for (all, channel) in given.iter_mut().zip(&channels) {
                all.extend_from_slice(channel);
            }
        }
        let place = |sample: u64| usize::try_from(sample).expect("a place");
        let pieces = heard(&view);
        let stretches = pieces.chunk_by(|one, next| one.end() == next.from);
        stretches
            .map(|stretch| {
                let (from, end) = (stretch[0].from, stretch[stretch.len() - 1].end());
                let own = given.each_ref().map(|channel| &channel[place(from)..place(end)]);
                assert_same(&joined(stretch, from), &own);
                (place(from), place(end))
            })
            .collect()
    };
    // One that takes nothing for a second has the first quarter of it, however short the blocks are, and then what
    // comes.
    let first = take(&[(0, on(60))], &vec![10; 4_800]);
    assert!(
        first.len() <= 2 && first[0].0 == 0 && first[0].1 >= ROOM - SAMPLES,
        "{first:?}"
    );
    let next = take(&[], &[128]);
    assert!(
        next.len() == 1 && (48_000 - SAMPLES..=48_000).contains(&next[0].0),
        "{next:?}"
    );
    // Of a block that is longer than that it has the end.
    assert_eq!(take(&[], &[30_000]), [(78_128 - ROOM, 78_128)]);
    // Where blocks of any length meet the last of the room, nothing comes in the place of another.
    for length in [1, 63, 65, 100, 129, 1_000] {
        for before in 0..3 {
            let stretches = take(&[], &vec![length; (ROOM + 40 * before).div_ceil(length)]);
            let count: usize = stretches.iter().map(|(from, end)| end - from).sum();
            assert!(count >= ROOM - 2 * SAMPLES, "{length}: {stretches:?}");
        }
    }
    // An end for which there was no room is said once there is some.
    for _ in 0..200 {
        block(&plugin, &[], 100);
    }
    let mut status = block(&plugin, &[(0, off(60))], 100).1;
    while !status.quiet {
        status = block(&plugin, &[], 100).1;
    }
    assert!(!heard(&view).iter().any(|piece| piece.last));
    block(&plugin, &[], 10);
    assert!(heard(&view).iter().any(|piece| piece.last));
}

#[test]
fn an_editor_that_sleeps_is_told_once_there_is_something_to_hear() {
    let plugin = Plugin::new();
    plugin.activate(RATE).expect("an activation");
    let view = plugin.view().expect("a view");
    block(&plugin, &[], 64);
    // What has come already keeps it awake.
    assert!(!view.sleep());
    heard(&view);
    assert!(view.sleep());
    // Silence is nothing to hear, nor is less than a piece, and then the plugin says so until it has woken.
    assert!(!block(&plugin, &[], 64).1.attend);
    assert!(!block(&plugin, &[(10, on(60))], 54).1.attend);
    assert!(block(&plugin, &[], 10).1.attend);
    assert!(block(&plugin, &[], 64).1.attend);
    assert_eq!(joined(&heard(&view), 128)[0].len(), 128);
    assert!(!block(&plugin, &[], 64).1.attend);
    // Of two that sleeps which does is told, and the other has what comes all the same.
    let another = plugin.view().expect("a view");
    for [sleeps, hears] in [[&view, &another], [&another, &view]] {
        block(&plugin, &[], 64);
        heard(sleeps);
        heard(hears);
        assert!(sleeps.sleep());
        assert!(block(&plugin, &[], 64).1.attend);
        assert_eq!(heard(hears).len(), 1);
    }
}

#[test]
fn an_editor_is_woken_as_there_is_something_new_for_it() {
    let plugin = Plugin::new();
    let view = plugin.view().expect("a view");
    let calls = Arc::new(AtomicU32::new(0));
    let own = Arc::clone(&calls);
    view.wake_by(move || {
        own.fetch_add(1, Ordering::Relaxed);
    });
    let called = || calls.swap(0, Ordering::Relaxed);
    // Another state, though it has the same values, and another value, but not the same once more.
    let (mut state, mut patch) = (State::new(), Patch::init());
    patch.voice.algorithm = Algorithm::new(18).expect("an algorithm");
    assert!(state.set_patch(0, patch));
    for _ in 0..2 {
        plugin.load(state::write(&state).as_bytes()).expect("a state");
        assert_eq!(called(), 1);
    }
    for count in [1, 0] {
        plugin
            .flush(&&[(0, set(0, "voice.algorithm", 17.0))][..])
            .expect("a flush");
        assert_eq!(called(), count);
    }
    // Something to hear, as the main thread comes to it, for one that sleeps.
    plugin.activate(RATE).expect("an activation");
    assert!(view.sleep());
    plugin.attend().expect("the main thread's half");
    assert_eq!(called(), 0);
    assert!(block(&plugin, &[(0, on(60))], 64).1.attend);
    assert_eq!(called(), 0);
    plugin.attend().expect("the main thread's half");
    assert_eq!(called(), 1);
    // One that is awake looks by itself.
    heard(&view);
    block(&plugin, &[], 64);
    plugin.attend().expect("the main thread's half");
    assert_eq!(called(), 0);
    // One that has gone is not woken, and what would wake it has gone with it.
    drop(view);
    assert_eq!(Arc::strong_count(&calls), 1);
    plugin.load(state::write(&State::new()).as_bytes()).expect("a state");
}

#[test]
fn an_editor_hears_each_activation_from_its_start() {
    let plugin = Plugin::new();
    let view = plugin.view().expect("a view");
    for rate in [44_100.0, 192_000.0] {
        plugin.activate(rate).expect("an activation");
        // What fills no piece waits for more.
        let (channels, _) = block(&plugin, &[(0, on(60))], 1_000);
        let mut pieces = Vec::new();
        assert_eq!(view.hear(|piece| pieces.push(*piece)), Some(rate));
        assert_same(&joined(&pieces, 0), &channels.each_ref().map(|channel| &channel[..960]));
        block(&plugin, &[], 24);
        assert_eq!(
            heard(&view).first().map(|piece| (piece.from, piece.count)),
            Some((960, 64))
        );
        plugin.deactivate().expect("the end of it");
        assert_eq!(view.hear(|_| ()), None);
        assert!(view.sleep());
    }
}

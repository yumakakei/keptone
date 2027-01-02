// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Parts that are played by any number of operators (docs/DESIGN.md §7.4): which parameters a host has for them, that
//! what it or an editor says of each of them is heard, and that what a patch has of operators that are not played stays
//! with it.

use keptone_engine::configuration::Refusal;
use keptone_engine::engine::{Key, Notes, Played};
use keptone_host::edits::Edit;
use keptone_host::io::{Message, Output};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::{Ask, Error, Plugin};
use keptone_host::steps::Step;
use keptone_host::view::View;
use keptone_math::MinMax;
use keptone_model::dx7ii::Index;
use keptone_model::graph::{Edge, Graph, Kind, UserGraph};
use keptone_model::id::PartParameter;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::voice::Name;

const RATE: f64 = 48_000.0;

/// How many samples a render has, and how far apart two of the same may lie by their roundings.
const SAMPLES: usize = 3_000;
const NEAR: f64 = 1e-12;

/// A host that hears nothing of what the plugin says.
struct Unheard;

impl Output for Unheard {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

fn number(name: &str) -> u16 {
    settings::number_of(name).expect("a setting")
}

/// A parameter of the first part's.
fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).expect("a parameter"))
}

/// A state whose first part has a graph of its own with nine operators, in which OP9 modulates OP1 and OP8 is heard beside
/// that, and which is played by so many.
fn state(operators: u64) -> State {
    let mut state = State::new();
    assert!(state.set_setting(number("graph.operators"), Value::Integer(operators)));
    let edge = Edge {
        from: 8,
        to: 0,
        kind: Kind::Modulation,
    };
    let part = &mut state.parts_mut()[0];
    assert!(
        part.patch
            .user_graph
            .draw(&Graph::new(9, [edge], [0, 7]).expect("a graph"))
    );
    part.patch.play_user_graph();
    for (name, value) in [
        ("voice.op1.output_level", 90.0),
        ("voice.op8.output_level", 85.0),
        ("voice.op8.coarse", 3.0),
        ("voice.op9.output_level", 70.0),
        ("voice.op9.coarse", 2.0),
    ] {
        assert!(part.set_value(PartParameter::of_name(name).expect("a parameter"), value));
    }
    state
}

/// A plugin that is active with a state.
fn active(state: &State) -> Plugin {
    let plugin = Plugin::new();
    plugin.load(state::write(state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an activation");
    plugin
}

fn on(key: u8) -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: Key::new(key).expect("a key"),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    }
}

/// What a plugin gives from these messages on.
fn play(plugin: &Plugin, messages: &[(u32, Message<'_>)]) -> Vec<f64> {
    let (mut left, mut right) = (vec![0.0; SAMPLES], vec![0.0; SAMPLES]);
    plugin
        .process(&messages, &mut Unheard, &mut [&mut left, &mut right])
        .expect("an active plugin");
    left
}

/// How far two renders lie apart at the most.
fn apart(one: &[f64], other: &[f64]) -> f64 {
    let each = one.iter().zip(other).map(|(one, other)| (one - other).abs());
    each.fold(0.0, f64::at_least)
}

/// The state that is saved now.
fn saved(plugin: &Plugin) -> State {
    state::read(plugin.save().expect("a state").as_bytes(), 64)
        .expect("a state")
        .0
}

fn value(state: &State, part: usize, name: &str) -> f64 {
    let parameter = PartParameter::of_name(name).expect("a parameter");
    state.parts()[part].value(parameter).expect("a value")
}

#[test]
fn a_host_has_parameters_for_each_operator_that_is_played() {
    for operators in [6, 7, 9, 40, 3] {
        let plugin = Plugin::new();
        plugin
            .load(state::write(&state(operators)).as_bytes())
            .expect("a state");
        let extent = plugin.shape().expect("a shape").extent;
        // A voice's six are there, however few are played.
        let most = usize::try_from(operators.max(6)).expect("a few");
        assert_eq!(extent, Extent::new(2, most));
        // Each value of the last one's is the host's to set, and to find as it is then.
        for parameter in Parameter::all(extent).filter(
            |own| matches!(own, Parameter::Part(1, of) if of.of_operator().is_some_and(|own| own.0 == most - 1)),
        ) {
            let to = parameter.range().1;
            plugin
                .flush(&[(0, Message::Set { parameter, value: to })].as_slice())
                .expect("the plugin");
            assert_eq!(plugin.value(parameter), Some(to), "{parameter:?}");
            let name = match parameter {
                Parameter::Part(_, of) => of.name(),
                _ => String::new(),
            };
            assert_eq!(value(&saved(&plugin), 1, &name), to, "{name}");
        }
    }
}

#[test]
fn what_a_host_says_of_any_operator_is_heard() {
    let first = play(&active(&state(9)), &[(0, on(48))]);
    for (name, to) in [
        ("voice.op9.output_level", 82.5),
        ("voice.op9.detune", 9.0),
        ("voice.op8.eg.rate.1", 40.0),
        ("voice.op8.on", 0.0),
        ("graph.op9.to.op1", -0.5),
    ] {
        let parameter = named(name);
        let mut expected = state(9);
        let Parameter::Part(_, of) = parameter else { continue };
        assert!(expected.parts_mut()[0].set_value(of, to));
        let expected = play(&active(&expected), &[(0, on(48))]);
        assert!(apart(&expected, &first) > 1e-3, "{name}");
        // By a value, and by what the host adds to it, of the part or of the note alone.
        let before = state(9).parts()[0].value(of).expect("a value");
        let set = play(
            &active(&state(9)),
            &[(0, Message::Set { parameter, value: to }), (0, on(48))],
        );
        assert!(apart(&set, &expected) <= NEAR, "{name}: {}", apart(&set, &expected));
        if !parameter.is_number() {
            continue;
        }
        for notes in [None, Some(Notes::ALL)] {
            let amount = to - before;
            let modulated = Message::Modulate {
                parameter,
                notes,
                amount,
            };
            let heard = play(&active(&state(9)), &[(0, on(48)), (0, modulated)]);
            assert!(
                apart(&heard, &expected) <= NEAR,
                "{name} {notes:?}: {}",
                apart(&heard, &expected)
            );
        }
    }
}

#[test]
fn a_part_is_modulated_by_its_own_amounts() {
    let level = PartParameter::of_name("voice.op8.output_level").expect("a parameter");
    // Two parts that play alike, each on a channel of its own.
    let both = |levels: [f64; 2]| {
        let mut state = state(9);
        let patch = state.parts()[0].patch.clone();
        for ((channel, part), value) in [0, 1].into_iter().zip(state.parts_mut()).zip(levels) {
            (part.on, part.omni) = (true, false);
            part.channel = Index::new(channel).expect("a channel");
            part.patch = patch.clone();
            assert!(part.set_value(level, value));
        }
        state
    };
    let before = value(&state(9), 0, "voice.op8.output_level");
    let modulate = |part, amount| Message::Modulate {
        parameter: Parameter::Part(part, level),
        notes: None,
        amount,
    };
    for channel in 0..2 {
        let on = Message::NoteOn {
            channel,
            key: Key::new(48).expect("a key"),
            velocity: 100.0,
            id: None,
            tuning: 0.0,
        };
        let plain = play(&active(&both([before; 2])), &[(0, on)]);
        for amounts in [[-8.0, 5.5], [0.0, -12.0], [3.0, 0.0]] {
            let expected = play(&active(&both(amounts.map(|amount| before + amount))), &[(0, on)]);
            let [first, second] = amounts;
            let messages = [(0, modulate(0, first)), (0, modulate(1, second)), (0, on)];
            let heard = play(&active(&both([before; 2])), &messages);
            assert!(apart(&heard, &expected) <= NEAR, "{amounts:?} on {channel}");
            let is_moved = amounts[usize::from(channel)] != 0.0;
            assert_eq!(apart(&heard, &plain) > 1e-3, is_moved, "{amounts:?} on {channel}");
        }
    }
}

#[test]
fn what_an_editor_says_of_any_operator_is_heard() {
    // Nine in the place of the six for which the plugin has been there first.
    let plugin = active(&state(6));
    let mut view = plugin.view().expect("a view");
    view.set(number("graph.operators"), Value::Integer(9));
    plugin.attend().expect("the main thread's half");
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    view.look();
    let mut expected = saved(&plugin);
    let of_the_last = |parameter: &PartParameter| parameter.of_operator().is_some_and(|own| own.0 == 8);
    for (index, part) in (0..).zip(expected.parts_mut()) {
        // Each value of the last one's, and then the patch's name, which goes by a way of its own beside them.
        for of in PartParameter::all(9).filter(of_the_last) {
            let parameter = Parameter::Part(index, of);
            let (least, most) = parameter.range();
            let value = if part.value(of) == Some(most) { least } else { most };
            for edit in [
                Edit::Begin(parameter),
                Edit::Value(parameter, value),
                Edit::End(parameter),
            ] {
                view.edit(edit);
            }
            assert!(part.set_value(of, value), "{parameter:?}");
        }
        part.patch.voice.name = Name::new(format!("Part {index}"));
        view.rename(&mut Step::default(), index.into(), part.patch.voice.name.clone());
    }
    plugin.attend().expect("the main thread's half");
    play(&plugin, &[]);
    assert_eq!(saved(&plugin).parts(), expected.parts());
    plugin
        .sounding(|values, _| {
            for (index, (own, part)) in (0..).zip(values.parts.iter().zip(expected.parts())) {
                for of in PartParameter::all(9) {
                    assert_eq!(own.value(of), part.value(of), "{:?}", Parameter::Part(index, of));
                }
            }
        })
        .expect("an active plugin");
}

#[test]
fn what_a_note_has_of_its_own_ends_with_it() {
    let own = |name, amount| Message::Modulate {
        parameter: named(name),
        notes: Some(Notes::ALL),
        amount,
    };
    let second = own("voice.op1.output_level", -10.0);
    let expected = play(&active(&state(9)), &[(0, on(48)), (0, second)]);
    // The line's factor is the last of all that a part has.
    for first in [own("voice.op8.output_level", -60.0), own("graph.op9.to.op1", -0.5)] {
        let plugin = active(&state(9));
        let alone = play(&plugin, &[(0, on(48)), (0, first), (100, Message::NoteOff(Notes::ALL))]);
        assert_eq!(alone.last(), Some(&0.0));
        // Another note in its place has nothing of what it had.
        let heard = play(&plugin, &[(0, on(48)), (0, second)]);
        assert!(apart(&heard, &expected) <= NEAR, "{}", apart(&heard, &expected));
        let other = play(&active(&state(9)), &[(0, on(48)), (0, second), (0, first)]);
        assert!(apart(&other, &expected) > 1e-3);
    }
}

#[test]
fn what_is_not_played_stays_with_the_patch() {
    let plugin = active(&state(9));
    let mut view = plugin.view().expect("a view");
    let level = named("voice.op9.output_level");
    play(
        &plugin,
        &[(
            0,
            Message::Set {
                parameter: level,
                value: 82.5,
            },
        )],
    );
    let all = saved(&plugin);
    let heard = play(&plugin, &[(0, on(48))]);
    // Six from the next activation on, for which the host is asked.
    plugin.attend().expect("the main thread's half");
    view.look();
    view.set(number("graph.operators"), Value::Integer(6));
    let asks = plugin.attend().expect("the main thread's half").asks;
    assert!(asks.contains(&Ask::Restart), "{asks:?}");
    let extents = |plugin: &Plugin| [plugin.shape(), plugin.coming_shape()].map(|shape| shape.expect("a shape").extent);
    assert_eq!(extents(&plugin), [Extent::new(2, 9), Extent::new(2, 6)]);
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    assert_eq!(extents(&plugin), [Extent::new(2, 6); 2]);
    assert!(apart(&play(&plugin, &[(0, on(48))]), &heard) > 1e-2);
    // All that the patch has is there, and is once more heard by nine.
    assert_eq!(saved(&plugin).parts(), all.parts());
    view.look();
    view.set(number("graph.operators"), Value::Integer(9));
    plugin.attend().expect("the main thread's half");
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    assert_eq!(extents(&plugin), [Extent::new(2, 9); 2]);
    assert_eq!((plugin.value(level), saved(&plugin)), (Some(82.5), all));
    assert!(apart(&play(&plugin, &[(0, on(48))]), &heard) <= NEAR);
}

/// Has a plugin play so many parts by so many operators, once its host has activated it again.
fn play_by(plugin: &Plugin, view: &mut View, [parts, operators]: [u64; 2]) {
    view.look();
    view.set(number("part.count"), Value::Integer(parts));
    view.set(number("graph.operators"), Value::Integer(operators));
    plugin.attend().expect("the main thread's half");
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    plugin.attend().expect("the main thread's half");
    view.look();
}

/// A block in which the audio thread is the first to take what an editor has done, and has something else to leave as well,
/// by which no value moves.
fn take(plugin: &Plugin, bank: u8) {
    let bytes = [0xbf, 0, bank];
    play(plugin, &[(0, Message::Midi { group: 0, bytes })]);
}

/// Of a patch that has nine operators, and of one that says nothing of more than six but by that step.
#[test]
fn a_step_is_taken_back_though_its_operator_plays_no_more() {
    let mut plain = State::new();
    assert!(plain.set_setting(number("graph.operators"), Value::Integer(9)));
    for (name, after) in [
        ("voice.op9.output_level", 33.0),
        ("graph.op9.to.op1", 0.5),
        ("graph.op1.to.op9", -0.25),
    ] {
        for parts in [2, 3] {
            take_back(&state(9), named(name), after, parts);
            take_back(&plain, named(name), after, parts);
        }
    }
}

/// The same of one value that a user gives a parameter, where so many parts play with fewer operators.
fn take_back(first: &State, own: Parameter, after: f64, parts: u64) {
    let plugin = active(first);
    let mut view = plugin.view().expect("a view");
    let before = plugin.value(own).expect("a value");
    let mut step = Step::default();
    view.change(&mut step, own, after);
    view.keep(step);
    assert!(view.go_back(false).is_some());
    play_by(&plugin, &mut view, [parts, 6]);
    assert_eq!(view.steps(), [0, 1]);
    for (n, (is_forth, value)) in (1..).zip([(true, after), (false, before), (true, after)]) {
        assert!(view.go_back(is_forth).is_some());
        take(&plugin, n);
        // The host does not see the parameter, and hears alone that something is otherwise.
        let told = plugin.attend().expect("the main thread's half");
        assert_eq!(told.edits, []);
        assert!(told.asks.contains(&Ask::Changed), "{:?}", told.asks);
        view.look();
        assert_eq!([plugin.value(own), view.seen().value(own)], [Some(value); 2], "{own:?}");
    }
    let Parameter::Part(_, parameter) = own else {
        panic!("a part's");
    };
    assert_eq!(saved(&plugin).parts()[0].value(parameter), Some(after));
    // Once it plays again the host is told of it as of any other.
    play_by(&plugin, &mut view, [2, 9]);
    assert!(view.go_back(false).is_some());
    take(&plugin, 9);
    let told = plugin.attend().expect("the main thread's half");
    assert_eq!(told.edits, [Edit::Begin(own), Edit::Value(own, before), Edit::End(own)]);
    assert!(!told.asks.contains(&Ask::Changed), "{:?}", told.asks);
    assert_eq!(plugin.value(own), Some(before));
}

#[test]
fn a_host_is_told_of_the_parameters_that_it_sees() {
    let plugin = active(&State::new());
    // A state of more operators than play until the next activation.
    plugin.load(state::write(&state(9)).as_bytes()).expect("a state");
    let mut view = plugin.view().expect("a view");
    let level = |operator| named(&format!("voice.op{operator}.output_level"));
    let movement = |own, value| [Edit::Begin(own), Edit::Value(own, value), Edit::End(own)];
    let told = |view: &mut View, value: f64| {
        for own in [level(9), level(1)] {
            for edit in movement(own, value) {
                view.edit(edit);
            }
        }
        plugin.attend().expect("the main thread's half").edits
    };
    assert_eq!(told(&mut view, 41.5), movement(level(1), 41.5));
    plugin.deactivate().expect("an end");
    plugin.activate(RATE).expect("an activation");
    view.look();
    assert_eq!(
        told(&mut view, 42.5),
        [movement(level(1), 42.5), movement(level(9), 42.5)].concat()
    );
}

#[test]
fn a_graph_that_is_taken_back_is_whole_though_fewer_operators_play() {
    let places: [[f64; 2]; 9] = core::array::from_fn(|n| [f64::from(u8::try_from(n).expect("a few")), 0.5]);
    for places in [&places[..], &[]] {
        take_back_graphs(places);
    }
}

/// The same of a graph of eight operators and of one of six that has such places.
fn take_back_graphs(places: &[[f64; 2]]) {
    let mut first = State::new();
    assert!(first.set_setting(number("graph.operators"), Value::Integer(9)));
    let plugin = active(&first);
    let mut view = plugin.view().expect("a view");
    // And then one by which the patch says nothing of more than six.
    let edge = |from| Edge {
        from,
        to: 0,
        kind: Kind::Modulation,
    };
    let graphs = [
        (8, [edge(1), edge(7)], &[][..]),
        (6, [edge(1), edge(3)], places),
        (6, [edge(1), edge(2)], &[]),
    ];
    let drawn = graphs.map(|(operators, edges, places)| {
        let mut own = UserGraph::initial();
        assert!(own.draw(&Graph::new(operators, edges, [0]).expect("a graph")) && own.put(places));
        let mut step = Step::default();
        view.draw(&mut step, 0, &own);
        view.keep(step);
        own
    });
    play_by(&plugin, &mut view, [2, 6]);
    assert_eq!(view.seen().parts[0].patch.user_graph, drawn[2]);
    for (n, (own, is_forth)) in (1..).zip([(1, false), (0, false), (1, true), (2, true), (1, false)]) {
        assert!(view.go_back(is_forth).is_some());
        take(&plugin, n);
        plugin.attend().expect("the main thread's half");
        assert_eq!(saved(&plugin).parts()[0].patch.user_graph, drawn[own]);
    }
}

/// As many as the settings in force have, which are others from the next activation on, though a host sees six at the
/// least.
#[test]
fn an_editor_sees_the_operators_that_play() {
    let plugin = active(&state(9));
    let mut view = plugin.view().expect("a view");
    assert_eq!(view.seen().operators, 9);
    for [asked, before, after] in [[6, 9, 6], [9, 6, 9], [3, 9, 3], [12, 3, 12]] {
        let count = u64::try_from(asked).expect("a few");
        view.set(number("graph.operators"), Value::Integer(count));
        plugin.attend().expect("the main thread's half");
        view.look();
        assert_eq!(view.seen().operators, before, "{asked}");
        plugin.deactivate().expect("an end");
        // Whatever a host then sees has its value at once.
        let last = named(&format!("voice.op{}.output_level", after.max(6)));
        assert_eq!(plugin.shape().expect("a shape").extent, Extent::new(2, after.max(6)));
        assert!(plugin.value(last).is_some(), "{asked}");
        plugin.activate(RATE).expect("an activation");
        plugin.attend().expect("the main thread's half");
        view.look();
        assert_eq!(view.seen().operators, after, "{asked}");
        assert_eq!(plugin.shape().expect("a shape").extent, Extent::new(2, after.max(6)));
    }
}

#[test]
fn a_program_brings_all_that_its_patch_has() {
    // A patch of twelve operators in the memory, for parts that are played by six.
    let mut stored = state(6);
    let further = PartParameter::of_name("voice.op12.output_level").expect("a parameter");
    let mut part = stored.parts()[0].clone();
    assert!(part.set_value(further, 33.5));
    stored.memory.push(Stored::new(part.patch.clone()));
    let first = State::new().parts()[0].patch.clone();
    stored.parts_mut()[0].patch = first;
    let plugin = active(&stored);
    let program = Message::Midi {
        group: 0,
        bytes: [0xc0, 0, 0],
    };
    play(&plugin, &[(10, program)]);
    let now = saved(&plugin);
    assert_eq!(now.parts()[0].patch, part.patch);
    assert_eq!(value(&now, 0, "voice.op12.output_level"), 33.5);
    // And so does a state that comes while the plugin is active, whose patches have more than those before it.
    let plugin = active(&state(6));
    plugin.load(state::write(&stored).as_bytes()).expect("a state");
    play(&plugin, &[(10, program)]);
    assert_eq!(saved(&plugin).parts()[0].patch, part.patch);
}

#[test]
fn more_operators_than_there_is_memory_for_are_not_there() {
    let plugin = Plugin::new();
    let mut view = plugin.view().expect("a view");
    for count in [u64::MAX, 1 << 30] {
        view.set(number("graph.operators"), Value::Integer(count));
        let told = plugin.attend().expect("the main thread's half");
        let report = format!("there is no memory for 2 parts of {count} operators each");
        assert_eq!(told.reports, [report]);
        view.look();
        let next = view.seen().next.get(number("graph.operators"));
        assert_eq!(next, Some(Value::Integer(6)));
        assert_eq!(plugin.shape().expect("a shape").extent, Extent::new(2, 6));
    }
    // A state has the word for its own, whose parts are then shown by a voice's operators, and are not played.
    plugin.load(state::write(&state(1 << 30)).as_bytes()).expect("a state");
    assert_eq!(plugin.shape().expect("a shape").extent, Extent::new(2, 6));
    assert_eq!(plugin.activate(RATE), Err(Error::Refused(Refusal::Memory)));
    assert_eq!(saved(&plugin), state(1 << 30));
    view.look();
    assert_eq!((view.seen().refused, view.seen().operators), (Some(Refusal::Memory), 6));
    view.set(number("graph.operators"), Value::Integer(9));
    assert_eq!(
        plugin.attend().expect("the main thread's half").reports,
        Vec::<String>::new()
    );
    plugin.activate(RATE).expect("an activation");
    let same = play(&active(&state(9)), &[(0, on(48))]);
    assert!(apart(&play(&plugin, &[(0, on(48))]), &same) <= NEAR);
}

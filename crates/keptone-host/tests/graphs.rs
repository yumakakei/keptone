// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The graph that a user draws for a patch in an editor (docs/DESIGN.md §5, docs/UI.md §3.2): who has it from when on,
//! that it sounds, how it is taken back, what becomes of it where programs and dumps come, and what an instrument is
//! sent of it.

use keptone_engine::engine::{Key, Played};
use keptone_host::edits::Edit;
use keptone_host::io::{Message, Output};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Plugin};
use keptone_host::steps::Step;
use keptone_host::view::View;
use keptone_model::graph::{Edge, Graph, Kind, UserGraph};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::state::{self, State, Stored};
use keptone_model::syx::{self, Channel, Content, Export, Options, Requested, Sysex};
use keptone_model::voice::{Algorithm, Value};

/// The messages that a plugin sends.
#[derive(Debug, Default)]
struct Sent(Vec<Vec<u8>>);

impl Output for Sent {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn edited(&mut self, _: u32, _: Edit) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, bytes: &[u8]) {
        self.0.push(bytes.to_vec());
    }
}

/// The parameter of the algorithm, whose 33rd value has the patch play the graph that a user has drawn.
fn algorithm(part: u16) -> Parameter {
    Parameter::Part(part, PartParameter::of_name("voice.algorithm").expect("a parameter"))
}
const USER: f64 = 33.0;

/// Graphs that none of the algorithms has, the first with one place to differ from algorithm 32.
fn graphs() -> [UserGraph; 3] {
    let edge = |from, to, kind| Edge { from, to, kind };
    let (m, f) = (Kind::Modulation, Kind::Feedback);
    let own = [
        Graph::new(6, [edge(5, 5, f), edge(1, 0, m)], 0..6),
        Graph::new(6, [edge(1, 0, m), edge(2, 1, m), edge(0, 2, f), edge(2, 2, f)], [0]),
        Graph::new(6, [edge(5, 0, m), edge(4, 0, m), edge(3, 4, m)], [0, 1]),
    ];
    own.map(|graph| {
        let mut user = UserGraph::initial();
        assert!(user.draw(&graph.expect("a graph")));
        user
    })
}

/// A state whose first part has operators that are heard, on the first channel alone, and the second the same on the
/// next.
fn state() -> State {
    let mut state = State::new();
    for (part, channel) in state.parts_mut().iter_mut().zip([0.0, 1.0]) {
        for (parameter, value) in [("part.on", 1.0), ("part.omni", 0.0), ("part.channel", channel)] {
            assert!(part.set_value(PartParameter::of_name(parameter).expect("a parameter"), value));
        }
        for (operator, level) in part
            .patch
            .voice
            .operators
            .iter_mut()
            .zip([90.0, 75.0, 70.0, 80.0, 72.0, 60.0])
        {
            operator.output_level = Value::new(level).expect("a level");
        }
        part.patch.voice.feedback = Value::new(5.0).expect("a feedback");
    }
    state
}

/// A plugin with a state.
fn plugin(state: &State) -> Plugin {
    let plugin = Plugin::new();
    plugin.load(state::write(state).as_bytes()).expect("a state");
    plugin.attend();
    plugin
}

/// Draws a graph for a part's patch, which plays it from then on, as one step.
fn draw(view: &mut View, part: u16, graph: &UserGraph) {
    let mut step = Step::default();
    view.draw(&mut step, usize::from(part), graph);
    let own = algorithm(part);
    view.edit(Edit::Begin(own));
    view.change(&mut step, own, USER);
    view.edit(Edit::End(own));
    view.keep(step);
}

/// What the first part's patch plays, where an editor sees it, in what is saved, and where the audio thread has it.
fn played(plugin: &Plugin, view: &mut View) -> [Option<(Graph, f64)>; 3] {
    let of = |part: &Part| {
        let Parameter::Part(_, own) = algorithm(0) else {
            unreachable!("a part's");
        };
        (part.patch.graph().into_owned(), part.value(own).expect("a value"))
    };
    view.look();
    let saved = plugin.save().expect("a state");
    let (saved, findings) = state::read(saved.as_bytes(), 64).expect("a state");
    assert_eq!(findings, []);
    [
        view.seen().parts.first().map(of),
        saved.parts().first().map(of),
        plugin.sounding(|values, _| values.parts.first().map(of)).flatten(),
    ]
}

/// Plays a block of some messages, and has the main thread hear of it: the left channel, and what it sends.
fn play(plugin: &Plugin, messages: &[Message<'_>], samples: usize) -> (Vec<f64>, Vec<Vec<u8>>) {
    let every: Vec<(u32, Message<'_>)> = messages.iter().map(|message| (0, *message)).collect();
    let (mut left, mut right) = (vec![0.0; samples], vec![0.0; samples]);
    let mut sent = Sent::default();
    plugin
        .process(&every.as_slice(), &mut sent, &mut [&mut left, &mut right])
        .expect("a block");
    plugin.attend();
    (left, sent.0)
}

/// The start of a note of the first part's.
fn on() -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: Key::new(57).expect("a key"),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    }
}

#[test]
fn a_graph_that_a_user_draws_is_everywhere_and_sounds() {
    for is_active in [false, true] {
        let plugin = plugin(&state());
        if is_active {
            plugin.activate(48_000.0).expect("an activation");
        }
        let (mut view, mut other) = (plugin.view().expect("a view"), plugin.view().expect("a view"));
        for graph in graphs() {
            draw(&mut view, 0, &graph);
            assert_eq!(*view.seen().parts[0].patch.graph(), *graph.graph());
            // The host hears that the state is another one, and of the parameter that says what the patch plays.
            let told = plugin.attend().expect("the main thread's half");
            assert_eq!(told.asks, [Ask::Changed]);
            let sounds = is_active.then(|| play(&plugin, &[], 64));
            let expected = (graph.graph().clone(), USER);
            let [seen, saved, sounding] = played(&plugin, &mut view);
            assert_eq!((seen.as_ref(), saved.as_ref()), (Some(&expected), Some(&expected)));
            assert_eq!(sounding, sounds.is_some().then(|| expected.clone()));
            assert_eq!(played(&plugin, &mut other)[0], Some(expected));
        }
    }
    // As a plugin sounds that was given it with its state, and not as one that plays the algorithm.
    let [_, graph, _] = graphs();
    let mut given = state();
    let drawn = plugin(&given);
    let plain = plugin(&given);
    let patch = &mut given.parts_mut()[0].patch;
    patch.user_graph.redraw(&graph);
    patch.play_user_graph();
    let given = plugin(&given);
    draw(&mut drawn.view().expect("a view"), 0, &graph);
    let sound = |plugin: &Plugin| {
        plugin.activate(48_000.0).expect("an activation");
        play(plugin, &[on()], 3_000).0
    };
    let [drawn, given, plain] = [&drawn, &given, &plain].map(sound);
    let apart = |other: &[f64]| {
        let pairs = drawn.iter().zip(other);
        pairs
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, |most: f64, apart| if apart > most { apart } else { most })
    };
    assert!(apart(&given) <= 1e-12 && apart(&plain) > 0.01);
    // And one that is drawn while it is active, before the note, as one that had it from the start.
    let late = plugin(&state());
    late.activate(48_000.0).expect("an activation");
    play(&late, &[], 480);
    draw(&mut late.view().expect("a view"), 0, &graph);
    play(&late, &[], 480);
    let late = play(&late, &[on()], 3_000).0;
    assert!(apart(&late) <= 1e-9);
}

#[test]
fn a_graph_is_taken_back_and_drawn_again() {
    for is_active in [false, true] {
        let plugin = plugin(&state());
        if is_active {
            plugin.activate(48_000.0).expect("an activation");
        }
        let mut view = plugin.view().expect("a view");
        let first = (Graph::of_algorithm(Algorithm::FIRST, true), 1.0);
        let drawn = graphs();
        let mut every = vec![first];
        for graph in &drawn {
            draw(&mut view, 0, graph);
            every.push((graph.graph().clone(), USER));
        }
        // Its operators elsewhere are a step as well, of which no parameter tells.
        let mut moved = drawn[2].clone();
        assert!(moved.put(&[[0.0, 1.5]; 6]));
        let mut step = Step::default();
        view.draw(&mut step, 0, &moved);
        // The same once more, and for a part that there is not, is nothing.
        view.draw(&mut step, 0, &moved);
        view.draw(&mut step, 7, &drawn[0]);
        assert_eq!((step.part(), step.is_none(), step.changes().len()), (Some(0), false, 0));
        view.keep(step);
        let mut none = Step::default();
        view.draw(&mut none, 0, &moved);
        assert!(none.is_none());
        let places = |view: &View| view.seen().parts[0].patch.user_graph.places().to_vec();
        for _ in 0..2 {
            assert_eq!((view.steps(), places(&view)), ([4, 0], vec![[0.0, 1.5]; 6]));
            view.go_back(false).expect("a step");
            assert_eq!(places(&view), [[0.0; 2]; 0]);
            for expected in every.iter().rev().skip(1) {
                let step = view.go_back(false).expect("a step");
                assert_eq!(step.part(), Some(0));
                if is_active {
                    play(&plugin, &[], 64);
                }
                let [seen, saved, sounding] = played(&plugin, &mut view);
                assert_eq!((seen.as_ref(), saved.as_ref()), (Some(expected), Some(expected)));
                assert_eq!(sounding.as_ref(), is_active.then_some(expected));
            }
            assert_eq!(view.steps(), [0, 4]);
            for expected in &every[1..] {
                view.go_back(true).expect("a step");
                assert_eq!(played(&plugin, &mut view)[1].as_ref(), Some(expected));
            }
            view.go_back(true).expect("a step");
        }
    }
}

/// A graph and the word to play it, which an editor gives in this order, reach the audio thread together or the graph
/// first, whenever its blocks come between: never is a graph played that the user had drawn before.
#[test]
fn no_block_plays_the_graph_before() {
    let plugin = plugin(&state());
    plugin.activate(48_000.0).expect("an activation");
    let mut view = plugin.view().expect("a view");
    let [one, two, _] = graphs();
    draw(&mut view, 0, &one);
    play(&plugin, &[], 16);
    let first = algorithm(0);
    for graph in [&two, &one] {
        view.edit(Edit::Value(first, 5.0));
        play(&plugin, &[], 16);
        let mut step = Step::default();
        view.draw(&mut step, 0, graph);
        play(&plugin, &[], 16);
        let sounding = |plugin: &Plugin| {
            let own = plugin.sounding(|values, _| values.parts[0].patch.graph().into_owned());
            own.expect("an active plugin")
        };
        assert_eq!(
            sounding(&plugin),
            Graph::of_algorithm(Algorithm::new(5).expect("5"), true)
        );
        view.change(&mut step, first, USER);
        play(&plugin, &[], 16);
        assert_eq!(sounding(&plugin), *graph.graph());
        view.keep(step);
    }
}

#[test]
fn a_graph_goes_with_its_patch() {
    let [one, two, _] = graphs();
    let mut state = state();
    let mut stored = Patch::init();
    stored.user_graph.redraw(&two);
    stored.play_user_graph();
    state.memory.push(Stored::new(stored));
    let plugin = plugin(&state);
    plugin.activate(48_000.0).expect("an activation");
    let mut view = plugin.view().expect("a view");
    // The memory's voice has its own.
    draw(&mut view, 0, &one);
    play(&plugin, &[], 16);
    let midi = |bytes| Message::Midi { group: 0, bytes };
    play(&plugin, &[midi([0xc0, 0, 0])], 16);
    let expected = Some((two.graph().clone(), USER));
    assert_eq!(played(&plugin, &mut view), [(); 3].map(|()| expected.clone()));
    assert_eq!(view.steps(), [0, 0]);
    // A host that goes to an algorithm and back leaves it there, and a dump takes it away.
    let set = |value| Message::Set {
        parameter: algorithm(0),
        value,
    };
    for value in [12.0, USER] {
        play(&plugin, &[set(value)], 16);
        let [_, saved, sounding] = played(&plugin, &mut view);
        assert_eq!((saved.as_ref().map(|own| own.1), &saved), (Some(value), &sounding));
    }
    assert_eq!(played(&plugin, &mut view)[2], expected);
    let (dump, _) = syx::write_voice(
        &Patch::init().voice,
        Channel::new(0).expect("a channel"),
        Export::default(),
    );
    play(&plugin, &[Message::Sysex { group: 0, bytes: &dump }], 16);
    play(&plugin, &[set(USER)], 16);
    let initial = Some((Graph::of_algorithm(Algorithm::FIRST, true), USER));
    assert_eq!(played(&plugin, &mut view)[2], initial);
}

#[test]
fn an_instrument_is_sent_the_algorithm_drawn_most_like_it() {
    let plugin = plugin(&state());
    plugin.activate(48_000.0).expect("an activation");
    let mut view = plugin.view().expect("a view");
    let request = syx::write_request(Channel::new(0).expect("a channel"), Requested::Voice);
    let mut answered = |graph: Option<&UserGraph>| {
        if let Some(graph) = graph {
            draw(&mut view, 0, graph);
            play(&plugin, &[], 16);
        }
        let (mut left, mut right) = ([0.0; 16], [0.0; 16]);
        let messages = [(
            0,
            Message::Sysex {
                group: 0,
                bytes: &request,
            },
        )];
        plugin
            .process(&&messages[..], &mut Sent::default(), &mut [&mut left, &mut right])
            .expect("a block");
        let reports = plugin.attend().expect("the main thread's half").reports;
        let (_, sent) = play(&plugin, &[], 16);
        let Ok(Sysex::Dump(dump)) = syx::decode(&sent[0], Options::default()) else {
            panic!("a dump");
        };
        let Content::Voice(voice) = dump.content else {
            panic!("a voice");
        };
        (voice.algorithm.number(), reports)
    };
    assert_eq!(answered(None), (1, vec![]));
    let lost = "the dump sent does not hold as they are 1 voices with a graph that is no algorithm's or more than six operators";
    assert_eq!(answered(Some(&graphs()[0])), (32, vec![lost.to_owned()]));
    // One that an algorithm has is that algorithm's.
    let mut own = UserGraph::initial();
    let fifth = Algorithm::new(5).expect("5");
    assert!(own.draw(&Graph::of_algorithm(fifth, true)));
    assert_eq!(answered(Some(&own)), (5, vec![]));
}

#[test]
fn an_instrument_is_told_how_many_graphs_of_a_bank_it_has_not() {
    let mut state = state();
    for graph in &graphs()[..2] {
        let mut own = Patch::init();
        own.user_graph.redraw(graph);
        own.play_user_graph();
        state.memory.extend([Stored::new(own), Stored::new(Patch::init())]);
    }
    let plugin = plugin(&state);
    plugin.activate(48_000.0).expect("an activation");
    let request = syx::write_request(Channel::new(0).expect("a channel"), Requested::Bank);
    let message = Message::Sysex {
        group: 0,
        bytes: &request,
    };
    let (mut left, mut right) = ([0.0; 16], [0.0; 16]);
    plugin
        .process(&&[(0, message)][..], &mut Sent::default(), &mut [&mut left, &mut right])
        .expect("a block");
    let reports = plugin.attend().expect("the main thread's half").reports;
    let lost = "the dump sent does not hold as they are 2 voices with a graph that is no algorithm's or more than six operators";
    assert_eq!(reports, [lost]);
}

/// A graph that is drawn for a patch which plays one already has no word to play it: it sounds from the next block on,
/// each part's its own.
#[test]
fn a_graph_drawn_in_the_place_of_another_sounds_at_once() {
    let [one, two, _] = graphs();
    let note = |channel| Message::NoteOn {
        channel,
        key: Key::new(57).expect("a key"),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    };
    for (part, channel) in [(0, 0), (1, 1)] {
        let sound = |redrawn: bool| {
            let plugin = plugin(&state());
            let mut view = plugin.view().expect("a view");
            draw(&mut view, part, if redrawn { &one } else { &two });
            plugin.activate(48_000.0).expect("an activation");
            play(&plugin, &[], 480);
            if redrawn {
                view.draw(&mut Step::default(), usize::from(part), &two);
            }
            play(&plugin, &[], 480);
            let own = plugin.sounding(|values, _| values.parts[usize::from(part)].patch.graph().into_owned());
            assert_eq!(own.as_ref(), Some(two.graph()), "{part} {redrawn}");
            play(&plugin, &[note(channel)], 3_000).0
        };
        let [late, given] = [true, false].map(sound);
        assert!(given.iter().any(|sample| sample.abs() > 0.1));
        for (a, b) in late.iter().zip(&given) {
            assert!((a - b).abs() <= 1e-9, "{part}: {a} for {b}");
        }
    }
}

/// What is drawn several times within one step goes back as a whole, and what is drawn as it is has no step.
#[test]
fn a_step_goes_back_to_before_the_first_of_its_graphs() {
    let plugin = plugin(&state());
    let mut view = plugin.view().expect("a view");
    let [one, two, three] = graphs();
    draw(&mut view, 0, &one);
    let mut step = Step::default();
    for graph in [&two, &three, &two] {
        view.draw(&mut step, 0, graph);
    }
    view.keep(step);
    let own = |view: &View| view.seen().parts[0].patch.user_graph.graph().clone();
    assert_eq!((view.steps(), own(&view)), ([2, 0], two.graph().clone()));
    view.go_back(false).expect("a step");
    assert_eq!(own(&view), *one.graph());
    view.go_back(true).expect("a step");
    assert_eq!(own(&view), *two.graph());
    let mut none = Step::default();
    view.draw(&mut none, 0, &two);
    assert!(none.is_none());
}

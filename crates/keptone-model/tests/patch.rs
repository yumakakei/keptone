// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A patch's graph (docs/MATH.md §8.4): its voice's algorithm or the one that a user has drawn, what an
//! instrument is given in its place, and what an instrument's messages make of it.

mod common;

use std::borrow::Cow;

use common::{dump, pack};
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::syx::{Options, Overlay, ParameterChange};
use keptone_model::voice::{Algorithm, Operator, Value, Voice};

/// The algorithm of a number.
fn algorithm(number: u8) -> Algorithm {
    Algorithm::new(number).expect("1 to 32")
}

/// A patch that plays a user's graph.
fn drawn(graph: &Graph) -> Patch {
    let mut patch = Patch::init();
    assert!(patch.user_graph.draw(graph));
    patch.play_user_graph();
    patch
}

#[test]
fn a_patch_plays_its_algorithm_or_a_user_s_graph() {
    let graph = Graph::new(
        6,
        [Edge {
            from: 3,
            to: 1,
            kind: Kind::Modulation,
        }],
        [1],
    )
    .expect("a graph");
    let mut patch = Patch::of_voice(Voice::init());
    assert_eq!(*patch.graph(), Graph::of_algorithm(algorithm(1), true));
    patch.play(algorithm(7));
    assert!(patch.user_graph.draw(&graph));
    assert_eq!(*patch.graph(), Graph::of_algorithm(algorithm(7), true));
    patch.play_user_graph();
    assert_eq!((&*patch.graph(), patch.voice.algorithm), (&graph, algorithm(1)));
    // As a host has it by the one parameter, whose 33rd value it is.
    let parameter = PartParameter::of_name("voice.algorithm").expect("a parameter");
    let mut part = Part::initial(true);
    part.patch = patch;
    assert_eq!(part.value(parameter), Some(33.0));
    assert!(part.set_value(parameter, 32.0) && part.value(parameter) == Some(32.0));
    assert_eq!(*part.patch.graph(), Graph::of_algorithm(algorithm(32), true));
    assert!(!part.set_value(parameter, 34.0) && !part.set_value(parameter, 0.0));
    assert!(part.set_value(parameter, 33.0));
    assert_eq!(*part.patch.graph(), graph);
}

/// There is no last operator of a patch: one of which it says nothing is as VOICE INIT has its second to sixth, and two
/// patches that differ in such ones alone are the same.
#[test]
fn a_patch_has_as_many_operators_as_it_is_given() {
    let mut part = Part::initial(true);
    let start = part.clone();
    let of = |operator: usize, field: u8| PartParameter::of_an_operator(operator, field).expect("a parameter");
    let (level, switch) = (16, 21);
    for k in [1, 5, 6, 99] {
        assert_eq!(part.patch.operator(k), &Voice::init().operators[1], "{k}");
    }
    assert_eq!(
        (part.value(of(99, level)), part.value(of(99, switch))),
        (Some(0.0), Some(1.0))
    );
    assert_eq!(part.patch.operators(), 6);
    // One that is given something, and those before it with it.
    assert!(part.set_value(of(8, level), 77.5));
    assert_eq!(
        (part.patch.operators(), part.patch.operator(8).output_level.get()),
        (9, 77.5)
    );
    assert_eq!(part.patch.operator(7), &Operator::INITIAL);
    assert_ne!(part, start);
    assert!(part.set_value(of(8, level), 0.0) && part.set_value(of(11, switch), 1.0));
    assert_eq!((part.patch.operators(), &part), (6, &start));
    // A switch, a value that it does not take, and what it is as its voice's own are.
    assert!(part.set_value(of(6, switch), 0.0) && !part.set_value(of(6, switch), 0.5));
    assert!(!part.set_value(of(6, level), f64::NAN) && !part.patch.operator(6).on);
    assert!(part.set_value(of(2, switch), 0.0) && !part.patch.voice.operators[2].on);
    // A line's factor, a line, a carrier and a place are of an operator too.
    let edge = Edge {
        from: 8,
        to: 0,
        kind: Kind::Modulation,
    };
    let of_graph = |edges: &[Edge], carriers: &[usize]| {
        let mut patch = Patch::init();
        let graph = Graph::new(12, edges.iter().copied(), carriers.iter().copied()).expect("a graph");
        assert!(patch.user_graph.draw(&graph));
        patch.operators()
    };
    assert_eq!(
        [of_graph(&[edge], &[0]), of_graph(&[], &[7]), of_graph(&[], &[])],
        [9, 8, 6]
    );
    for factor in [0.5, 1.0] {
        let mut patch = Patch::init();
        assert!(patch.factors.set((0, 9), factor));
        assert_eq!(patch.operators(), if factor < 1.0 { 10 } else { 6 });
    }
    let mut patch = Patch::init();
    assert!(patch.user_graph.put(&[[0.0; 2]; 7]));
    assert_eq!((patch.operators(), patch.clone().operators()), (7, 7));
}

#[test]
fn an_instrument_is_given_the_algorithm_drawn_most_like_the_graph() {
    let mut patch = Patch::init();
    assert!(matches!(patch.as_voice(), (Cow::Borrowed(voice), true) if *voice == Voice::init()));
    // What a dump does not hold of an edge, and of a pair that no edge joins nobody hears.
    assert!(patch.factors.set((0, 1), 0.5) && patch.as_voice().1);
    assert!(patch.factors.set((1, 0), 0.5) && !patch.as_voice().1);
    patch.play(algorithm(9));
    assert!(patch.factors.set((1, 0), 1.0) && patch.as_voice().1);
    assert_eq!(patch.as_voice().0.algorithm, algorithm(9));
    // Nor does it hold an operator after the sixth, heard or not.
    patch.operator_mut(6).expect("one").coarse = Value::new(2.0).expect("a number");
    assert!(!patch.as_voice().1);
    for number in 1..=32 {
        let own = Graph::of_algorithm(algorithm(number), true);
        let mut patch = drawn(&own);
        patch.voice.operators[3].on = false;
        let (voice, is_whole) = patch.as_voice();
        let expected = Voice {
            algorithm: algorithm(number),
            ..patch.voice.clone()
        };
        assert_eq!((&*voice, is_whole), (&expected, true), "{number}");
        // Another one of the same edges, but for a carrier more or less.
        let others = own.carriers().iter().copied().filter(|k| *k > 0);
        let less = Graph::new(6, own.edges().iter().copied(), others).expect("a graph");
        let patch = drawn(&less);
        let (voice, is_whole) = patch.as_voice();
        assert_eq!((voice.algorithm, is_whole), (less.nearest().0, false), "{number}");
    }
}

#[test]
fn a_dump_brings_an_algorithm_alone_and_a_change_plays_one() {
    let graph = Graph::new(6, [], [0, 5]).expect("a graph");
    let mut steps = [0; 155];
    steps[134] = 21;
    let voice = dump(0, 0, &steps);
    let bank = dump(0, 9, &vec![pack(&steps); 32].concat());
    for message in [voice, bank] {
        let mut patch = drawn(&graph);
        assert!(patch.factors.set((1, 0), 0.25));
        assert!(patch.user_graph.put(&[[1.5, 2.0]; 6]));
        patch.operator_mut(7).expect("one").on = false;
        let overlay = Overlay::of(&message, Options::default()).expect("a dump");
        overlay.lay(0, &mut patch);
        let name = patch.voice.name.clone();
        let expected = Patch::of_voice(Voice {
            name,
            ..patch.voice.clone()
        });
        assert_eq!(patch, expected);
        assert_eq!(*patch.graph(), Graph::of_algorithm(algorithm(22), true));
    }
    // Of a voice's parameters, by their numbers: the algorithm, and the feedback beside it.
    let change = |number: u8, step: u8| {
        let message = [0xf0, 0x43, 0x10, number >> 7, number & 0x7f, step, 0xf7];
        ParameterChange::of(&message, Options::default())
            .expect("a change")
            .change
    };
    let mut part = Part::initial(true);
    part.patch = drawn(&graph);
    assert!(change(135, 5).lay(&mut part) && part.patch.user_graph.is_played());
    assert!(change(134, 4).lay(&mut part) && !part.patch.user_graph.is_played());
    assert_eq!(
        (part.patch.voice.algorithm, part.patch.user_graph.graph()),
        (algorithm(5), &graph)
    );
}

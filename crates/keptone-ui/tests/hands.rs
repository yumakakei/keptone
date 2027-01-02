// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user does with the graph by hand (docs/UI.md §3.2): lines that are drawn, taken elsewhere and taken away,
//! operators that go elsewhere and that change places and values, each as one step, and the algorithm that comes of it.

mod drawn;

use drawn::{Drawn, codes, is_like, moved, part};
use keptone_host::io::Message;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::id::{Area, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Event, Key, Modifiers, Pointer};
use keptone_render::colour::Colour;
use keptone_ui::arrange::settled;
use keptone_ui::canvas::{self, Laid, Marks};
use keptone_ui::meaning::Terms;
use keptone_ui::overview::{Keyboard, LEAST, SIZE, places_of};
use keptone_ui::places::{Region, Target};
use keptone_ui::routes::{End, Route};
use keptone_ui::theme::Theme;
use keptone_ui::thread::Next;
use keptone_ui::wiring;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };
const ALT: Modifiers = Modifiers { alt: true, ..NONE };

/// The header's buttons that take a step back and do it again.
const UNDO: [f64; 2] = [694.0, 25.0];
const REDO: [f64; 2] = [722.0, 25.0];

/// The lines of algorithm 18 by the operators' numbers, and the one that leads back.
const MODULATIONS: [(usize, usize); 5] = [(2, 1), (3, 1), (4, 1), (5, 4), (6, 5)];
const FEEDBACK: (usize, usize) = (3, 3);

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// A graph by the numbers of its operators.
fn graph(modulations: &[(usize, usize)], feedbacks: &[(usize, usize)], carriers: &[usize]) -> Graph {
    let kinds = [(modulations, Kind::Modulation), (feedbacks, Kind::Feedback)];
    let edges = kinds.into_iter().flat_map(|(edges, kind)| {
        let edge = move |(from, to): &(usize, usize)| Edge {
            from: from - 1,
            to: to - 1,
            kind,
        };
        edges.iter().map(edge)
    });
    Graph::new(6, edges, carriers.iter().map(|carrier| carrier - 1)).unwrap()
}

/// The same with one more line than algorithm 18, or without one of its lines.
fn with(more: (usize, usize)) -> Graph {
    graph(&[&MODULATIONS[..], &[more]].concat(), &[FEEDBACK], &[1])
}

fn without(line: (usize, usize)) -> Graph {
    let left: Vec<(usize, usize)> = MODULATIONS.into_iter().filter(|own| *own != line).collect();
    graph(&left, &[FEEDBACK], &[1])
}

/// A plugin that plays an algorithm with values of each operator's own, and an editor.
fn editor(algorithm: u8) -> (Plugin, Drawn) {
    let mut state = State::new();
    let part = &mut state.parts_mut()[0];
    part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
    for operator in 1..=6u8 {
        for (name, value) in [("output_level", 90.0), ("coarse", 1.0), ("eg.rate.2", 30.0)] {
            let own = named(&format!("voice.op{operator}.{name}"));
            assert!(part.set_value(own, value + f64::from(operator)));
        }
    }
    for (from, to, factor) in [(5, 4, 0.5), (4, 1, -0.25), (1, 2, 0.75)] {
        assert!(part.set_value(named(&format!("graph.op{from}.to.op{to}")), factor));
    }
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// Where everything lies in the graph of what a plugin plays, beside the inspector.
fn laid(plugin: &Plugin) -> Laid {
    laid_in(plugin, SIZE)
}

/// The same in a window of a size.
fn laid_in(plugin: &Plugin, size: [f64; 2]) -> Laid {
    let (terms, part) = (Terms::new(&Settings::default(), 440.0, 0.0).unwrap(), part(plugin));
    let (place, mut laid) = (places_of(size, true).0, Laid::default());
    drop(drawn::Alone::new(&part, 1.0, |fields| {
        laid = canvas::draw(fields.paint, place, &part, Some(&terms), Marks::default());
    }));
    laid
}

fn middle([left, top, wide, high]: [f64; 4]) -> [f64; 2] {
    [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)]
}

/// The middle of an operator, by its number, and that of its port.
fn operator(plugin: &Plugin, number: usize) -> [f64; 2] {
    middle(laid(plugin).nodes[number - 1])
}

fn port(plugin: &Plugin, number: usize) -> [f64; 2] {
    middle(canvas::port_of(laid(plugin).nodes[number - 1]))
}

/// The middle of the longest part of a line.
fn line(plugin: &Plugin, from: usize, to: End) -> [f64; 2] {
    let laid = laid(plugin);
    let mut lines = laid.lines.iter();
    middle_of(lines.find(|line| (line.from, line.to) == (from - 1, to)).unwrap())
}

fn middle_of(line: &Route) -> [f64; 2] {
    let long = |pair: &&[[f64; 2]]| (pair[0][0] - pair[1][0]).abs() + (pair[0][1] - pair[1][1]).abs();
    let parts = line.way.windows(2).rev();
    let longest = parts.max_by(|one, other| long(one).total_cmp(&long(other))).unwrap();
    [0, 1].map(|n: usize| f64::midpoint(longest[0][n], longest[1][n]))
}

/// A line's end at an operator by its number.
const fn to(number: usize) -> End {
    End::Operator(number - 1)
}

/// The place beside everything in the graph.
fn beside() -> [f64; 2] {
    let [left, top, wide, _] = places_of(SIZE, true).0;
    [left + wide - 20.0, top + 60.0]
}

/// Drags something with these keys held, by way of a place between.
fn drag(drawn: &mut Drawn, from: [f64; 2], way: [f64; 2], keys: Modifiers) {
    drawn.press(from, keys);
    let between = [0, 1].map(|n: usize| f64::midpoint(from[n], way[n]));
    for at in [between, way] {
        drawn.point(Pointer::Moved(at, keys));
    }
    drawn.release(way);
}

/// Finds whether a plugin plays a graph, and whether that came by one step, which goes back to what there was and forth
/// again.
fn assert_step(plugin: &Plugin, drawn: &mut Drawn, before: &Part, expected: &Graph) {
    let after = part(plugin);
    assert_eq!(*after.patch.graph(), *expected);
    assert_ne!(after, *before);
    drawn.click(UNDO);
    assert_eq!(part(plugin), *before);
    drawn.click(REDO);
    assert_eq!(part(plugin), after);
}

#[test]
fn a_line_is_drawn_from_a_port_by_a_drag_or_by_two_clicks() {
    let carriers = |carriers: &[usize]| graph(&MODULATIONS, &[FEEDBACK], carriers);
    let back = |line: (usize, usize)| graph(&MODULATIONS, &[FEEDBACK, line], &[1]);
    for is_drag in [true, false] {
        // To an operator; to the output; to one that modulates it, which closes a loop; and to itself.
        let cases = [
            (6, to(2), with((6, 2))),
            (6, End::Output, carriers(&[1, 6])),
            (1, to(6), back((1, 6))),
            (4, to(5), back((4, 5))),
            (2, to(2), back((2, 2))),
        ];
        for (from, end, expected) in cases {
            let (plugin, mut drawn) = editor(18);
            let before = part(&plugin);
            let places = laid(&plugin).nodes;
            let end = match end {
                End::Operator(other) => middle(places[other]),
                End::Output => middle(laid(&plugin).output.unwrap()),
            };
            let port = port(&plugin, from);
            if is_drag {
                drag(&mut drawn, port, end, NONE);
            } else {
                drawn.click(port);
                // The line goes along with the pointer.
                drawn.go([300.0, 100.0]);
                drawn.click(end);
            }
            assert_step(&plugin, &mut drawn, &before, &expected);
            // The operators have stayed where they were drawn, by the chart's own places, and the algorithm is the user's.
            let after = part(&plugin);
            let chart = Graph::chart(Algorithm::new(18).unwrap()).places;
            let chart = chart.map(|place| place.map(f64::from));
            assert_eq!(after.patch.user_graph.places(), chart);
            let algorithm = Parameter::Part(0, named("voice.algorithm"));
            assert_eq!(plugin.value(algorithm), Some(33.0));
            assert!(moved(&plugin).contains(&algorithm));
            // The operator at which it has ended is not selected by that.
            assert!(found(&drawn, Target::Open(false)).is_some() && found(&drawn, Target::Panels).is_none());
        }
    }
}

#[test]
fn nothing_comes_of_a_line_that_goes_nowhere_or_where_there_is_one() {
    let (plugin, mut drawn) = editor(18);
    let before = part(&plugin);
    let from @ [x, y] = port(&plugin, 6);
    // To where it goes already, beside everything, over the inspector and the table, out of the window, and at its own port.
    let table = places_of(SIZE, true).1.unwrap();
    let ends = [
        operator(&plugin, 5),
        beside(),
        [SIZE[0] - 100.0, 300.0],
        middle(table),
        [-50.0, 100.0],
        [x + 4.0, y],
    ];
    for end in ends {
        drag(&mut drawn, from, end, NONE);
        assert_eq!(part(&plugin), before);
    }
    for end in [ends[0], ends[1], from] {
        drawn.click(from);
        drawn.click(end);
        // It has ended there, so that an operator that is clicked next is selected.
        drawn.click(operator(&plugin, 2));
        assert_eq!(part(&plugin), before);
    }
    // And where something else is clicked that does its own.
    drawn.click(from);
    drawn.click(middle([1_096.0, 60.0, 28.0, 30.0]));
    assert_eq!(moved(&plugin), [Parameter::Part(0, named("voice.op2.on"))]);
    drawn.click(operator(&plugin, 4));
    assert_eq!(*part(&plugin).patch.graph(), *before.patch.graph());
    // Nor of one that is let go where it goes already, also where it is a feedback that closes no loop.
    let (plugin, mut drawn) = editor(18);
    for is_turned in [false, true] {
        drawn.click(line(&plugin, 5, to(4)));
        if is_turned {
            press(&mut drawn, Target::Turn(true));
            assert_eq!(
                wiring::kind_of(&part(&plugin).patch.graph(), 4, 3),
                Some(Kind::Feedback)
            );
        }
        let before = part(&plugin);
        drag(&mut drawn, line(&plugin, 5, to(4)), operator(&plugin, 4), NONE);
        assert_eq!(part(&plugin), before);
    }
}

/// What has been begun with the graph goes with the patch: a line from a port, one that is being taken elsewhere, an
/// operator that goes along with the pointer, and a line that is selected.
#[test]
fn what_has_been_begun_goes_with_its_patch() {
    let mut voice = part(&editor(18).0).patch.voice;
    voice.algorithm = Algorithm::new(5).unwrap();
    for (begun, is_state) in (0..4).flat_map(|begun| [(begun, true), (begun, false)]) {
        let (plugin, mut drawn) = editor(18);
        plugin.activate(48_000.0).unwrap();
        let (from, way) = match begun {
            0 => (port(&plugin, 6), None),
            1 => (line(&plugin, 5, to(4)), Some(beside())),
            2 => (operator(&plugin, 6), Some(beside())),
            _ => (line(&plugin, 5, to(4)), None),
        };
        if let Some(way) = way {
            drawn.press(from, NONE);
            drawn.go(way);
        } else {
            drawn.click(from);
        }
        drawn::bring(&plugin, &voice, is_state);
        drawn.show(0);
        let before = part(&plugin);
        assert_eq!(before.patch.voice.algorithm.number(), 5);
        if let Some(way) = way {
            drawn.release(way);
        } else {
            assert!(found(&drawn, Target::Cut).is_none());
            drawn.click(operator(&plugin, 2));
        }
        assert_eq!(part(&plugin), before, "{begun} {is_state}");
    }
}

#[test]
fn a_line_goes_elsewhere_with_what_it_carries() {
    let factor = |plugin: &Plugin, from: usize, to: usize| part(plugin).patch.factors.get(from - 1, to - 1);
    let (plugin, mut drawn) = editor(18);
    let before = part(&plugin);
    let from = line(&plugin, 5, to(4));
    // To where it has been, which changes nothing of the algorithm.
    let end = operator(&plugin, 4);
    drag(&mut drawn, from, end, NONE);
    assert_eq!(part(&plugin), before);
    // From operator 4 to operator 2, by the line's middle.
    let end = operator(&plugin, 2);
    drag(&mut drawn, from, end, NONE);
    let lines = [&MODULATIONS[..3], &[(5, 2), (6, 5)]].concat();
    assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK], &[1]));
    assert_eq!([factor(&plugin, 5, 2), factor(&plugin, 5, 4)], [0.5, 0.5]);
    // To where there is one already, and out of the graph: nothing.
    let before = part(&plugin);
    for (from, end) in [
        (line(&plugin, 4, to(1)), operator(&plugin, 1)),
        (line(&plugin, 2, to(1)), middle(places_of(SIZE, true).1.unwrap())),
    ] {
        drag(&mut drawn, from, end, NONE);
        assert_eq!(part(&plugin), before);
    }
    // Beside everything it is no more, and what it carries is there for when it is drawn again, as by a step back.
    let from = line(&plugin, 4, to(1));
    drag(&mut drawn, from, beside(), NONE);
    let lines = [(2, 1), (3, 1), (5, 2), (6, 5)];
    assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK], &[1]));
    // One that is new carries all, and the output's line as well where that goes to an operator.
    let before = part(&plugin);
    let (from, end) = (port(&plugin, 4), operator(&plugin, 1));
    drag(&mut drawn, from, end, NONE);
    let lines = [(2, 1), (3, 1), (4, 1), (5, 2), (6, 5)];
    assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK], &[1]));
    assert_eq!(factor(&plugin, 4, 1), 1.0);
    let before = part(&plugin);
    let (from, end) = (line(&plugin, 1, End::Output), operator(&plugin, 2));
    drag(&mut drawn, from, end, NONE);
    assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK, (1, 2)], &[]));
    assert_eq!(factor(&plugin, 1, 2), 1.0);
    // One that is selected is so where it has gone as well.
    drawn.click(line(&plugin, 6, to(5)));
    assert!(found(&drawn, Target::Cut).is_some());
    let (from, end) = (line(&plugin, 6, to(5)), operator(&plugin, 4));
    drag(&mut drawn, from, end, NONE);
    press(&mut drawn, Target::Cut);
    let lines = [(2, 1), (3, 1), (4, 1), (5, 2)];
    assert_eq!(*part(&plugin).patch.graph(), graph(&lines, &[FEEDBACK, (1, 2)], &[]));
}

/// The middle of a button or a field that the last frame has, if it has it.
fn found(drawn: &Drawn, target: Target) -> Option<[f64; 2]> {
    let every = drawn.editor.places().every().filter(|own| own.0 == target);
    every.last().map(|(_, place)| middle(place))
}

fn press(drawn: &mut Drawn, target: Target) {
    let at = found(drawn, target).unwrap_or_else(|| panic!("no {target:?}"));
    drawn.click(at);
}

#[test]
fn a_line_that_is_clicked_says_what_there_is_to_do_with_it() {
    let (plugin, mut drawn) = editor(18);
    let before = part(&plugin);
    let has =
        |drawn: &Drawn| [Target::Cut, Target::Turn(false), Target::Turn(true)].map(|own| found(drawn, own).is_some());
    assert_eq!(has(&drawn), [false; 3]);
    drawn.click(line(&plugin, 5, to(4)));
    assert_eq!(has(&drawn), [true; 3]);
    assert_eq!(part(&plugin), before);
    // Each of its two kinds lies where its word is, and the one that it has is no button as the others.
    let are_buttons = |drawn: &mut Drawn| {
        let own = part(&plugin);
        drawn.go([1.0, 1.0]);
        [("Modulation", false), ("Feedback", true)].map(|(words, is_back)| {
            let target = Target::Turn(is_back);
            let every = drawn.editor.places().every().filter(|own| own.0 == target);
            let place = every.last().unwrap().1;
            drawn.has_of(&own, |fields| fields.act(place, words, target))
        })
    };
    assert_eq!(are_buttons(&mut drawn), [false, true]);
    // What it carries, by a drag and by what is written in its popover.
    let factor = named("graph.op5.to.op4");
    let value = Target::Value(Parameter::Part(0, factor));
    let [x, y] = found(&drawn, value).unwrap();
    drawn.press([x, y], NONE);
    drawn.go([x, y - 300.0]);
    drawn.release([x, y - 300.0]);
    assert_eq!(part(&plugin).value(factor), Some(1.0));
    press(&mut drawn, value);
    drawn.write("-0.125");
    drawn.key(Key::Enter, NONE);
    assert_eq!(part(&plugin).value(factor), Some(-0.125));
    // It stays selected, and is a feedback, and a modulation again.
    let before = part(&plugin);
    press(&mut drawn, Target::Turn(true));
    let lines = [(2, 1), (3, 1), (4, 1), (6, 5)];
    assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK, (5, 4)], &[1]));
    assert_eq!(are_buttons(&mut drawn), [true, false]);
    let before = part(&plugin);
    press(&mut drawn, Target::Turn(true));
    assert_eq!(part(&plugin), before);
    press(&mut drawn, Target::Turn(false));
    // Which is the algorithm again, as its operators lie where the chart has them.
    assert_step(&plugin, &mut drawn, &before, &graph(&MODULATIONS, &[FEEDBACK], &[1]));
    assert_eq!(part(&plugin).value(named("voice.algorithm")), Some(18.0));
    // Taken away, and nothing more is selected.
    let before = part(&plugin);
    press(&mut drawn, Target::Cut);
    assert_eq!(has(&drawn), [false; 3]);
    assert_step(&plugin, &mut drawn, &before, &without((5, 4)));
    assert_eq!(has(&drawn), [false; 3]);
    // One that goes back to its own operator is no modulation, whatever is clicked.
    let before = part(&plugin);
    drawn.click(line(&plugin, 3, to(3)));
    press(&mut drawn, Target::Turn(false));
    assert_eq!(part(&plugin), before);
    // The output's has nothing but what takes it away.
    drawn.click(line(&plugin, 1, End::Output));
    assert_eq!(has(&drawn), [true, false, false]);
    press(&mut drawn, Target::Cut);
    let lines = [(2, 1), (3, 1), (4, 1), (6, 5)];
    assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK], &[]));
}

#[test]
fn a_line_is_selected_until_something_else_is() {
    let (plugin, mut drawn) = editor(18);
    let own = line(&plugin, 5, to(4));
    let others = [beside(), operator(&plugin, 2), found(&drawn, Target::Part(1)).unwrap()];
    for other in others {
        drawn.click(own);
        assert!(found(&drawn, Target::Cut).is_some());
        drawn.click(other);
        assert!(found(&drawn, Target::Cut).is_none());
        drawn.click(found(&drawn, Target::Part(0)).unwrap());
        assert!(found(&drawn, Target::Cut).is_none());
    }
    // Another line, which is then the one; and none of a graph that no longer has it.
    let lower = line(&plugin, 6, to(5));
    drawn.click(own);
    drawn.click(lower);
    press(&mut drawn, Target::Cut);
    assert_eq!(*part(&plugin).patch.graph(), without((6, 5)));
    drawn.click(line(&plugin, 5, to(4)));
    let next = found(&drawn, Target::Step(Parameter::Part(0, named("voice.algorithm")), -1)).unwrap();
    drawn.click(next);
    assert_eq!(part(&plugin).value(named("voice.algorithm")), Some(32.0));
    assert!(found(&drawn, Target::Cut).is_none());
}

/// Where the operators of what a plugin plays are drawn, none where nobody has put them anywhere.
fn places(plugin: &Plugin) -> Vec<[f64; 2]> {
    part(plugin).patch.user_graph.places().to_vec()
}

#[test]
fn operators_go_where_they_are_put() {
    let (plugin, mut drawn) = editor(18);
    let before = part(&plugin);
    let Laid { nodes, pitch, .. } = laid(&plugin);
    let own = middle(nodes[1]);
    // Operator 2, two rows up and somewhat more than half a column to the left.
    let way = [0.6f64.mul_add(-pitch[0], own[0]), 2.2f64.mul_add(-pitch[1], own[1])];
    drag(&mut drawn, own, way, NONE);
    assert_step(&plugin, &mut drawn, &before, &before.patch.graph());
    let chart = Graph::chart(Algorithm::new(18).unwrap())
        .places
        .map(|place| place.map(f64::from));
    let mut expected = chart;
    expected[1] = [chart[1][0] - 0.5, chart[1][1] + 2.0];
    assert_eq!(places(&plugin), settled(&expected));
    // By less than a quarter of a column it stays, and the operator that is moved is not selected.
    let before = part(&plugin);
    let own = operator(&plugin, 2);
    drag(&mut drawn, own, [0.2f64.mul_add(pitch[0], own[0]), own[1]], NONE);
    assert_eq!(part(&plugin), before);
    assert!(found(&drawn, Target::Open(false)).is_some() && found(&drawn, Target::Panels).is_none());
    // Back where it was the patch plays the algorithm again; and the editor finds places by itself where it is asked to.
    let to = [0.5f64.mul_add(pitch[0], own[0]), 2.0f64.mul_add(pitch[1], own[1])];
    drag(&mut drawn, own, to, NONE);
    assert_eq!(part(&plugin).value(named("voice.algorithm")), Some(18.0));
    assert!(found(&drawn, Target::Tidy).is_none());
    drawn.click(UNDO);
    // Right above its port's circle an operator is pressed, and not the port.
    let [left, top, wide, high] = laid(&plugin).nodes[2];
    drawn.click([0.5f64.mul_add(wide, left), top + high - 8.0]);
    assert!(found(&drawn, Target::Panels).is_some());
    drawn.click(beside());
    press(&mut drawn, Target::Tidy);
    assert_step(&plugin, &mut drawn, &before, &before.patch.graph());
    assert_eq!(places(&plugin), [[0.0; 2]; 0]);
    assert!(found(&drawn, Target::Tidy).is_none());
}

/// Each value of an operator of a part's, by its name less the operator's number.
fn values(part: &Part, operator: usize) -> Vec<(String, f64)> {
    let before = format!("voice.op{operator}.");
    let own = PartParameter::all(6).filter(|own| own.area() == Area::Voice);
    let named = own.filter_map(|own| Some((own.name().strip_prefix(&before)?.to_owned(), part.value(own)?)));
    named.collect()
}

#[test]
fn two_operators_change_places_or_values() {
    // By a drag with Alt held, and by the inspector's button for the two that are selected.
    for is_drag in [true, false] {
        let (plugin, mut drawn) = editor(18);
        let before = part(&plugin);
        let [one, other] = [2, 5].map(|number| operator(&plugin, number));
        let select = |drawn: &mut Drawn| {
            drawn.click(one);
            drawn.press(other, SHIFT);
            drawn.release(other);
        };
        if is_drag {
            drag(&mut drawn, one, other, ALT);
        } else {
            select(&mut drawn);
            press(&mut drawn, Target::Exchange(false));
        }
        let lines = [(5, 1), (3, 1), (4, 1), (2, 4), (6, 2)];
        assert_step(&plugin, &mut drawn, &before, &graph(&lines, &[FEEDBACK], &[1]));
        // Each lies where the other one lay, and what the lines carry has gone with them, but no value of an operator's.
        let after = part(&plugin);
        let mut chart = Graph::chart(Algorithm::new(18).unwrap()).places;
        chart.swap(1, 4);
        assert_eq!(places(&plugin), chart.map(|place| place.map(f64::from)));
        let factor = |from: usize, to: usize| after.patch.factors.get(from - 1, to - 1);
        assert_eq!([factor(2, 4), factor(4, 1), factor(1, 5)], [0.5, -0.25, 0.75]);
        assert_eq!([factor(5, 4), factor(1, 2)], [1.0; 2]);
        assert_eq!(after.patch.voice.operators, before.patch.voice.operators);
        // The same graph by other numbers: with the values as well it is as it was.
        let words = found(&drawn, Target::Adopt);
        assert!(words.is_some());
        press(&mut drawn, Target::Adopt);
        let adopted = part(&plugin);
        assert_step(&plugin, &mut drawn, &after, &before.patch.graph());
        assert_eq!(adopted.value(named("voice.algorithm")), Some(18.0));
        assert_eq!(adopted.patch.factors, before.patch.factors);
        for (number, was) in [(1, 1), (2, 5), (3, 3), (4, 4), (5, 2), (6, 6)] {
            assert_eq!(values(&adopted, number), values(&before, was), "{number}");
        }
        assert!(found(&drawn, Target::Adopt).is_none());
    }
    // Their values alone.
    let (plugin, mut drawn) = editor(18);
    let before = part(&plugin);
    for (number, keys) in [(2, NONE), (5, SHIFT)] {
        let at = operator(&plugin, number);
        drawn.press(at, keys);
        drawn.release(at);
    }
    press(&mut drawn, Target::Exchange(true));
    assert_step(&plugin, &mut drawn, &before, &before.patch.graph());
    let after = part(&plugin);
    for (number, was) in [(1, 1), (2, 5), (3, 3), (4, 4), (5, 2), (6, 6)] {
        assert_eq!(values(&after, number), values(&before, was), "{number}");
    }
    assert_eq!(after.patch.factors, before.patch.factors);
}

#[test]
fn an_operator_gives_its_values_to_others() {
    let (plugin, mut drawn) = editor(18);
    let before = part(&plugin);
    let [one, other] = [6, 3].map(|number| operator(&plugin, number));
    drag(&mut drawn, one, other, CONTROL);
    assert_step(&plugin, &mut drawn, &before, &before.patch.graph());
    let after = part(&plugin);
    for (number, was) in [(1, 1), (2, 2), (3, 6), (4, 4), (5, 5), (6, 6)] {
        assert_eq!(values(&after, number), values(&before, was), "{number}");
    }
    // The last one that was selected gives them to all the others.
    for (number, keys) in [(1, NONE), (4, SHIFT), (2, SHIFT)] {
        let at = operator(&plugin, number);
        drawn.press(at, keys);
        drawn.release(at);
    }
    assert!(found(&drawn, Target::Exchange(false)).is_none());
    press(&mut drawn, Target::Copy);
    assert_step(&plugin, &mut drawn, &after, &before.patch.graph());
    let last = part(&plugin);
    for (number, was) in [(1, 2), (2, 2), (3, 6), (4, 2), (5, 5), (6, 6)] {
        assert_eq!(values(&last, number), values(&before, was), "{number}");
    }
    // With a key held over nothing that is another operator nothing is moved.
    for keys in [ALT, CONTROL] {
        for to in [beside(), [one[0] + 30.0, one[1]]] {
            drag(&mut drawn, one, to, keys);
            assert_eq!(part(&plugin), last);
        }
    }
}

/// Has the keyboard in the editor, and goes from the graph's first place on to one of its targets.
fn go_to(drawn: &mut Drawn, target: Target) {
    let region = |drawn: &Drawn| drawn.editor.places().focus().map(|own| own.1);
    while region(drawn) != Some(Region::Graph) {
        drawn.key(Key::Tab, NONE);
    }
    drawn.key(Key::Home, NONE);
    for _ in 0..200 {
        if drawn.editor.places().focus() == Some((target, Region::Graph)) {
            return;
        }
        drawn.key(Key::Right, NONE);
    }
    panic!("no way to {target:?}");
}

#[test]
fn keys_do_all_of_it_as_well() {
    let (plugin, mut drawn) = editor(18);
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.event(Event::Focused(true));
    drawn.click(operator(&plugin, 1));
    let before = part(&plugin);
    // A line from a port to an operator, and one to the output, where keys go while a line is being drawn.
    go_to(&mut drawn, Target::Port(5));
    drawn.key(Key::Enter, NONE);
    go_to(&mut drawn, Target::Operator(1));
    drawn.key(Key::Enter, NONE);
    assert_step(&plugin, &mut drawn, &before, &with((6, 2)));
    drawn.click(UNDO);
    drawn.click(operator(&plugin, 1));
    go_to(&mut drawn, Target::Port(5));
    drawn.key(Key::Enter, NONE);
    go_to(&mut drawn, Target::Output(true));
    drawn.key(Key::Enter, NONE);
    assert_eq!(*part(&plugin).patch.graph(), graph(&MODULATIONS, &[FEEDBACK], &[1, 6]));
    drawn.click(UNDO);
    drawn.click(operator(&plugin, 1));
    // Escape ends it, and the next one goes back to the host.
    go_to(&mut drawn, Target::Port(5));
    drawn.key(Key::Enter, NONE);
    drawn.key(Key::Escape, NONE);
    assert!(drawn.takes_keys());
    go_to(&mut drawn, Target::Operator(1));
    drawn.key(Key::Enter, NONE);
    assert_eq!(part(&plugin), before);
    // So it does while the pointer holds it, which then takes nothing along any more.
    let (from, end) = (port(&plugin, 6), operator(&plugin, 2));
    drawn.press(from, NONE);
    drawn.go(beside());
    drawn.key(Key::Escape, NONE);
    drawn.go(end);
    drawn.release(end);
    assert_eq!(part(&plugin), before);
    // A line goes by Delete, and by the button that Enter on it brings.
    for key in [Key::Delete, Key::Backspace] {
        go_to(&mut drawn, Target::Line(4, to(4)));
        drawn.key(key, NONE);
        assert_eq!(*part(&plugin).patch.graph(), without((5, 4)));
        drawn.key(Key::Letter('z'), CONTROL);
        assert_eq!(part(&plugin), before);
        // Where no line is, nothing.
        go_to(&mut drawn, Target::Operator(1));
        drawn.key(key, NONE);
        assert_eq!(part(&plugin), before);
    }
    go_to(&mut drawn, Target::Line(4, to(4)));
    drawn.key(Key::Enter, NONE);
    go_to(&mut drawn, Target::Cut);
    drawn.key(Key::Enter, NONE);
    assert_eq!(*part(&plugin).patch.graph(), without((5, 4)));
    drawn.key(Key::Letter('z'), CONTROL);
    drawn.key(Key::Escape, NONE);
    assert!(!drawn.takes_keys());
}

/// Whatever the pointer does elsewhere, a frame shows what has been begun there; and a key of the host's ends none of it.
#[test]
fn what_has_been_begun_goes_to_where_the_pointer_is() {
    let (plugin, mut drawn) = editor(18);
    let (port, end) = (port(&plugin, 6), operator(&plugin, 2));
    for (from, keys) in [(port, NONE), (operator(&plugin, 6), ALT)] {
        drawn.press(from, keys);
        drawn.point(Pointer::Moved(beside(), keys));
        let before = drawn.frame().0;
        // A wheel, which turns nothing while the pointer holds something, and the pointer that leaves the window.
        assert!(drawn.point(Pointer::Scrolled([0.0, 1.0], end, keys)));
        let meets = drawn.frame().0;
        assert!(meets != before, "nothing stands out by {keys:?}");
        assert!(!drawn.event(Event::Key(Key::Escape, NONE)) && drawn.frame().0 == meets);
        assert!(drawn.point(Pointer::Left) && drawn.frame().0 != meets);
        drawn.go(beside());
        drawn.release(beside());
    }
}

#[test]
fn arrows_with_shift_held_move_the_operator_where_the_keys_are() {
    let (plugin, mut drawn) = editor(18);
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.event(Event::Focused(true));
    drawn.click(operator(&plugin, 1));
    go_to(&mut drawn, Target::Operator(1));
    let chart = Graph::chart(Algorithm::new(18).unwrap())
        .places
        .map(|place| place.map(f64::from));
    // To each side it comes to lie elsewhere, and the keys stay with it.
    for (key, back) in [(Key::Left, Key::Right), (Key::Right, Key::Left), (Key::Up, Key::Down)] {
        let before = part(&plugin);
        drawn.key(key, SHIFT);
        assert_step(&plugin, &mut drawn, &before, &before.patch.graph());
        let after = places(&plugin);
        match key {
            Key::Left => assert!(after[1][0] - after[0][0] < chart[1][0] - chart[0][0], "{after:?}"),
            Key::Right => assert!(after[1][0] - after[0][0] > chart[1][0] - chart[0][0], "{after:?}"),
            _ => assert!(after[1][1] > chart[1][1], "{after:?}"),
        }
        go_to(&mut drawn, Target::Operator(1));
        drawn.key(back, SHIFT);
        drawn.click(UNDO);
        drawn.click(UNDO);
        assert_eq!(part(&plugin), before);
        go_to(&mut drawn, Target::Operator(1));
    }
    // Past one that lies beside it.
    let mut right = Vec::new();
    for _ in 0..8 {
        drawn.key(Key::Right, SHIFT);
        let places = places(&plugin);
        right.push(places[1][0] > places[2][0] && places[1][0] > places[3][0]);
    }
    assert!(right.ends_with(&[true]), "{right:?}");
    // By half a column where the one beside it lies in another row; and each time is a step.
    let (plugin, mut drawn) = editor(18);
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.event(Event::Focused(true));
    drawn.click(operator(&plugin, 1));
    go_to(&mut drawn, Target::Operator(4));
    let mut before = Vec::new();
    for count in [1.0f64, 2.0] {
        before.push(part(&plugin));
        drawn.key(Key::Left, SHIFT);
        let expected = 0.5f64.mul_add(-count, chart[4][0]);
        assert_eq!(places(&plugin)[4], [expected, chart[4][1]]);
        // Which can be taken back at once.
        assert!(drawn.has(|paint| paint.turn([UNDO[0], 25.5], -1.0, paint.theme.text)));
    }
    for before in before.iter().rev() {
        drawn.click(UNDO);
        assert_eq!(part(&plugin), *before);
    }
    // Also where no frame has shown yet what the one before it did.
    go_to(&mut drawn, Target::Operator(4));
    for _ in 0..2 {
        drawn.event(Event::Key(Key::Left, SHIFT));
    }
    assert_eq!(places(&plugin)[4], [chart[4][0] - 1.0, chart[4][1]]);
    drawn.click(operator(&plugin, 1));
    // And nowhere where no operator has the keys.
    let before = part(&plugin);
    go_to(&mut drawn, Target::Port(1));
    drawn.key(Key::Up, SHIFT);
    assert_eq!(part(&plugin), before);
}

/// Whether a picture of a frame has a colour of the theme's at a place.
fn is_of(drawn: &mut Drawn, at: [f64; 2], colour: impl Fn(&Theme) -> Colour) -> bool {
    let [colour] = codes(|theme| [colour(theme)]);
    is_like(drawn.picture().at(at), colour)
}

/// Whether a line that is being drawn comes down to a node, by its picture right above that.
fn ends_at(drawn: &mut Drawn, [left, top, wide, _]: [f64; 4]) -> bool {
    is_of(drawn, [0.5f64.mul_add(wide, left), top - 6.0], |theme| theme.text)
}

#[test]
fn a_motion_is_to_be_seen_while_a_line_is_drawn_by_clicks() {
    let (plugin, mut drawn) = editor(18);
    let moves = |drawn: &mut Drawn| {
        [0.0, 5.0, 10.0].map(|aside| {
            let [x, y] = beside();
            drawn.event(Event::Pointer(Pointer::Moved([x - aside, y], NONE)))
        })
    };
    // Where nothing lies under the pointer nothing is another thing by it.
    moves(&mut drawn);
    assert_eq!(moves(&mut drawn), [false; 3]);
    drawn.click(port(&plugin, 6));
    moves(&mut drawn);
    assert_eq!(moves(&mut drawn), [true; 3]);
    drawn.click(beside());
    assert_eq!(moves(&mut drawn), [false; 3]);
}

#[test]
fn a_line_goes_to_where_the_keys_are_or_along_with_the_pointer() {
    let (plugin, mut drawn) = editor(18);
    let nodes = laid(&plugin).nodes;
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.event(Event::Focused(true));
    drawn.click(operator(&plugin, 1));
    let ends = |drawn: &mut Drawn| [1, 2].map(|own: usize| ends_at(drawn, nodes[own]));
    go_to(&mut drawn, Target::Port(5));
    assert_eq!(ends(&mut drawn), [false, false]);
    drawn.key(Key::Enter, NONE);
    go_to(&mut drawn, Target::Operator(1));
    assert_eq!(ends(&mut drawn), [true, false]);
    // And there again once the pointer has moved, whatever the keys are at.
    drawn.go(middle(nodes[2]));
    assert_eq!(ends(&mut drawn), [false, true]);
    drawn.key(Key::Escape, NONE);
    assert_eq!(ends(&mut drawn), [false, false]);
}

#[test]
fn what_a_line_goes_to_is_looked_up_again_once_the_graph_is_another() {
    for is_held in [false, true] {
        assert_looks_again(is_held);
    }
}

/// The same for a line that a click has begun, or one that the button held draws.
fn assert_looks_again(is_held: bool) {
    let (plugin, mut drawn) = editor(18);
    let (here, there) = (laid(&plugin).nodes, laid(&editor(1).0).nodes);
    // A place at which an operator of algorithm 1 lies, and none of algorithm 18.
    let is_in = |[left, top, wide, high]: [f64; 4], [x, y]: [f64; 2]| {
        (left - 20.0..left + wide + 20.0).contains(&x) && (top - 20.0..top + high + 20.0).contains(&y)
    };
    let is_free = |at: [f64; 2]| !here.iter().any(|node| is_in(*node, at));
    let node = there.into_iter().find(|node| is_free(middle(*node))).unwrap();
    drawn.press(port(&plugin, 6), NONE);
    if !is_held {
        drawn.release(port(&plugin, 6));
    }
    drawn.go(middle(node));
    let rim = [node[0] + 28.0, node[1] + 1.0];
    assert!(!is_of(&mut drawn, rim, |theme| theme.text));
    let algorithm = Message::Set {
        parameter: Parameter::Part(0, named("voice.algorithm")),
        value: 1.0,
    };
    plugin.flush(&&[(0, algorithm)][..]).unwrap();
    // The first frame has the graph, and finds only then what lies under the pointer, which the next one shows.
    drawn.is_checked = false;
    assert_eq!(drawn.show_once(0).1, Next::Frame);
    assert_eq!(drawn.show_once(0).1, Next::Change);
    assert!(is_of(&mut drawn, rim, |theme| theme.text));
}

#[test]
fn an_operator_that_is_pressed_in_the_table_stays_where_it_is() {
    let (plugin, mut drawn) = editor(18);
    let [_, top, _, _] = places_of(SIZE, true).1.unwrap();
    let before = part(&plugin);
    let row = [20.0, 24.0f64.mul_add(4.0, top + 12.0)];
    for keys in [NONE, ALT, CONTROL] {
        for way in [[row[0], row[1] - 48.0], operator(&plugin, 2), beside()] {
            drag(&mut drawn, row, way, keys);
            assert_eq!(part(&plugin), before, "{keys:?} {way:?}");
        }
    }
}

#[test]
fn what_is_done_with_the_graph_is_to_be_seen() {
    let (plugin, mut drawn) = editor(18);
    let Laid { nodes, output, .. } = laid(&plugin);
    let [left, top, wide, high] = nodes[5];
    let at = [0.5f64.mul_add(wide, left), top + high];
    let port = |drawn: &mut Drawn| {
        // Its rim, and what is within.
        let rim = is_of(drawn, [at[0], at[1] - 4.0], |theme| theme.text);
        let within = is_of(drawn, at, |theme| theme.canvas);
        [rim, rim && !within]
    };
    // The port is there while the pointer is over its operator, and full while it is over that itself.
    drawn.go([1.0, 1.0]);
    assert_eq!(port(&mut drawn), [false, false]);
    drawn.go(middle(nodes[5]));
    assert_eq!(port(&mut drawn), [true, false]);
    drawn.go(self::port(&plugin, 6));
    assert_eq!(port(&mut drawn), [true, true]);
    drawn.go(middle(nodes[1]));
    assert_eq!(port(&mut drawn), [false, false]);
    // A line that is drawn goes along with the pointer, whether its button is held or not, and what it would go to stands
    // out: another operator, its own one and the output, but not one to which it goes already.
    let rim = |node: [f64; 4]| [node[0] + 28.0, node[1] + 1.0];
    assert!(!nodes[..5].iter().any(|node| ends_at(&mut drawn, *node)));
    let output = middle(output.unwrap());
    for is_held in [true, false] {
        let from = self::port(&plugin, 6);
        drawn.press(from, NONE);
        if !is_held {
            drawn.release(from);
        }
        for (own, is_one) in [(1, true), (4, false), (5, true), (2, true)] {
            let end = middle(nodes[own]);
            drawn.go(end);
            assert!(port(&mut drawn)[1], "{own}");
            assert_eq!(is_of(&mut drawn, rim(nodes[own]), |theme| theme.text), is_one, "{own}");
            // Down to it from between the rows, and round below the operator to that itself.
            assert!(own == 5 || ends_at(&mut drawn, nodes[own]), "{own}, {is_held}");
        }
        drawn.go(beside());
        assert!(!is_of(&mut drawn, rim(nodes[2]), |theme| theme.text));
        drawn.go(output);
        assert!(!is_of(&mut drawn, output, |theme| theme.accent));
        // And nothing of it is left once it has ended beside everything.
        if is_held {
            drawn.go(beside());
            drawn.release(beside());
        } else {
            drawn.click(beside());
        }
        drawn.go(output);
        assert!(is_of(&mut drawn, output, |theme| theme.accent));
        assert_eq!(port(&mut drawn), [false, false]);
    }
    // A line stands out where the pointer is over it and where it is selected, and is faint while it is taken elsewhere.
    let own = line(&plugin, 5, to(4));
    let near = [own[0], own[1] - 1.0];
    let is_bright = |drawn: &mut Drawn| is_of(drawn, near, |theme| theme.text);
    drawn.go(beside());
    assert!(!is_bright(&mut drawn) && is_of(&mut drawn, near, |theme| theme.edge));
    // That is 8 px to its sides, and 12 at its middle.
    for (aside, is_over) in [(11.0, true), (13.0, false)] {
        drawn.go([own[0] + aside, own[1]]);
        assert_eq!(is_bright(&mut drawn), is_over);
    }
    drawn.click(own);
    drawn.go(beside());
    assert!(is_bright(&mut drawn));
    drawn.click(beside());
    drawn.go([1.0, 1.0]);
    assert!(!is_bright(&mut drawn));
    drawn.press(own, NONE);
    drawn.go(beside());
    let [edge, ground] = codes(|theme| [theme.edge, theme.canvas]);
    let faint = drawn.picture().at(near);
    assert!(faint != edge && faint != ground && !is_bright(&mut drawn));
    drawn.release([1.0, 1.0]);
    // An operator that is moved goes along, and the other one stands out with Alt or Control held alone.
    let from = middle(nodes[1]);
    for (keys, is_one) in [(NONE, false), (ALT, true), (CONTROL, true)] {
        drawn.press(from, keys);
        let end = middle(nodes[4]);
        for at in [[from[0], from[1] - 20.0], end] {
            drawn.point(Pointer::Moved(at, keys));
        }
        // By three pixels less than the pointer, which has gone so far before it took it along.
        let edge = [nodes[4][0] + 28.0, nodes[4][1] + 4.0];
        assert!(is_of(&mut drawn, edge, |theme| theme.accent), "{keys:?}");
        assert_eq!(is_of(&mut drawn, rim(nodes[4]), |theme| theme.text), is_one, "{keys:?}");
        drawn.point(Pointer::Moved([1.0, 1.0], keys));
        drawn.release([1.0, 1.0]);
        drawn.click(UNDO);
    }
}

/// How much two places have in common.
fn shared(one: [f64; 4], other: [f64; 4]) -> f64 {
    let side = |n: usize| {
        let end = (one[n] + one[n + 2]).at_most(other[n] + other[n + 2]);
        (end - one[n].at_least(other[n])).at_least(0.0)
    };
    side(0) * side(1)
}

#[test]
fn what_there_is_to_do_lies_beside_the_operators() {
    const ALL: [usize; 6] = [0, 1, 2, 3, 4, 5];
    // Of every algorithm in a window as it opens and in the smallest one; and in how many of them the buttons lie one
    // beside another.
    let mut rows = [0; 2];
    for size in [SIZE, LEAST] {
        for algorithm in (1..=32).step_by(if cfg!(debug_assertions) { 5 } else { 1 }) {
            let (plugin, _) = editor(algorithm);
            let mut drawn = Drawn::new(&plugin, size, 1.0);
            drawn.show(0);
            let Laid { nodes, lines, .. } = laid_in(&plugin, size);
            let [left, top, wide, high] = places_of(size, true).0;
            let of = |drawn: &Drawn, is_one: &dyn Fn(Target) -> bool| -> Vec<[f64; 4]> {
                let every = drawn.editor.places().every().filter(|(target, _)| is_one(*target));
                every.map(|(_, place)| place).collect()
            };
            // In the smallest window what there is to do with a line may cover another operator than its own.
            let assert_beside = |places: &[[f64; 4]], own: &[usize]| {
                for place in places {
                    assert!(place[0] >= left + 12.0 && place[0] + place[2] <= left + wide - 12.0);
                    assert!(place[1] >= top + 12.0 && place[1] + place[3] <= top + high - 12.0);
                    for n in own {
                        let common = shared(*place, nodes[*n]);
                        assert_eq!(common, 0.0, "{algorithm} in {size:?}: {place:?} over {n}");
                    }
                }
            };
            // The buttons of two that are selected.
            for (at, keys) in [(nodes[0], NONE), (nodes[5], SHIFT)] {
                drawn.press(middle(at), keys);
                drawn.release(middle(at));
            }
            let buttons = of(&drawn, &|target| matches!(target, Target::Exchange(_) | Target::Copy));
            assert_eq!(buttons.len(), 3);
            assert_beside(&buttons, &ALL);
            let is_row = buttons.iter().all(|own| (own[1] - buttons[0][1]).abs() < 1e-9);
            rows[usize::from(size == SIZE)] += u32::from(is_row);
            // Nothing lies at the canvas's own edge.
            let edge = [left + wide - 4.0, top + 4.0];
            drawn.click(edge);
            // And what there is to do with each of the lines.
            for line in &lines {
                drawn.click(middle_of(line));
                let held = of(&drawn, &|target| target == Target::Held);
                assert_eq!(held.len(), 1, "{algorithm}: {line:?}");
                let ends = match line.to {
                    End::Operator(to) => [line.from, to],
                    End::Output => [line.from; 2],
                };
                assert_beside(&held, if size == SIZE { &ALL } else { &ends });
                drawn.click(edge);
            }
        }
    }
    assert!(rows.iter().all(|count| *count > 0));
}

// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An editor of patches whose voices play more operators than six, or fewer (docs/UI.md §3.4, §4.4): as many nodes on the
//! canvas and as many rows in the table, and the same to be done with each.

mod drawn;

use drawn::{Drawn, codes, is_like, moved, part};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::graph::{Edge, Graph, Kind};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Event, Key, Modifiers, Pointer};
use keptone_ui::canvas;
use keptone_ui::overview::{Keyboard, LEAST, SIZE};
use keptone_ui::places::{Region, Target};
use keptone_ui::plot::Whose;
use keptone_ui::routes::{End, NODE};
use std::collections::BTreeSet;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// The header's buttons that take a step back and do it again.
const UNDO: [f64; 2] = [694.0, 25.0];
const REDO: [f64; 2] = [722.0, 25.0];

/// The outputs of a `SplitMix64` generator, below a number.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((z ^ (z >> 31)) >> 33).unwrap() % count
    }

    /// A graph of so many operators that a user may have drawn.
    fn graph(&mut self, operators: usize) -> Graph {
        let mut edges: Vec<Edge> = Vec::new();
        for from in 0..operators {
            for _ in 0..self.below(3) {
                let to = self.below(operators);
                let kind = if to < from && self.below(5) > 0 {
                    Kind::Modulation
                } else {
                    Kind::Feedback
                };
                if !edges.iter().any(|edge| (edge.from, edge.to) == (from, to)) {
                    edges.push(Edge { from, to, kind });
                }
            }
        }
        Graph::new(operators, edges, (0..operators).filter(|_| self.below(4) == 0)).unwrap()
    }

    /// One of nine operators, in which one of the last three modulates one of the others, and one of those one of the three.
    fn partly_hidden(&mut self) -> Graph {
        let mut whole = self.graph(9);
        for (from, to) in [(6..9, 0..6), (0..6, 6..9)] {
            let lines = from.flat_map(|from| to.clone().map(move |to| (from, to)));
            let mut every: Vec<Graph> = lines.filter_map(|line| modulated(&whole, line)).collect();
            whole = every.swap_remove(self.below(every.len()));
        }
        whole
    }
}

/// A graph in which one operator modulates another one as well, where that closes no loop.
fn modulated(graph: &Graph, (from, to): (usize, usize)) -> Option<Graph> {
    let others = graph.edges().iter().filter(|edge| (edge.from, edge.to) != (from, to));
    let kind = Kind::Modulation;
    let edges: Vec<Edge> = others.copied().chain([Edge { from, to, kind }]).collect();
    Graph::new(9, edges, graph.carriers().iter().copied()).ok()
}

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// An operator's parameter, by its number.
fn of(operator: usize, name: &str) -> Parameter {
    Parameter::Part(0, named(&format!("voice.op{operator}.{name}")))
}

/// A state by which so many operators play, with a patch, whose operators have levels of their own.
fn state_of(operators: u64, mut patch: Patch) -> State {
    let mut state = State::new();
    assert!(state.set_setting(settings::OPERATORS, settings::Value::Integer(operators)));
    for (n, operator) in (0..12u8).zip(0..) {
        let level = keptone_model::voice::Value::new(40.0 + f64::from(n)).unwrap();
        patch.operator_mut(operator).unwrap().output_level = level;
    }
    assert!(state.set_patch(0, patch));
    state
}

fn load(plugin: &Plugin, state: &State) {
    plugin.load(state::write(state).as_bytes()).unwrap();
    plugin.attend();
}

/// A plugin with such a state, and an editor.
fn editor(operators: u64, patch: Patch, size: [f64; 2]) -> (Plugin, Drawn) {
    let plugin = Plugin::new();
    load(&plugin, &state_of(operators, patch));
    let mut drawn = Drawn::new(&plugin, size, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// A patch that plays an algorithm.
fn playing(number: u8) -> Patch {
    let mut patch = Patch::init();
    patch.voice.algorithm = Algorithm::new(number).unwrap();
    patch
}

/// One that plays a graph of its own, its operators at some places.
fn with(graph: &Graph, places: &[[f64; 2]]) -> Patch {
    let mut patch = Patch::init();
    assert!(patch.user_graph.draw(graph) && patch.user_graph.put(places));
    patch.play_user_graph();
    patch
}

/// Where the canvas has each operator, and the table, by its number.
fn lies(drawn: &Drawn, operator: usize, region: Region) -> Option<[f64; 4]> {
    drawn.editor.places().last_of(Target::Operator(operator - 1), region)
}

fn nodes(drawn: &Drawn) -> Vec<[f64; 4]> {
    (1..)
        .map_while(|operator| lies(drawn, operator, Region::Graph))
        .collect()
}

fn middle([left, top, wide, high]: [f64; 4]) -> [f64; 2] {
    [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)]
}

/// The graph that the first part plays as a plugin saves it, with the algorithm, if it plays one.
fn played(plugin: &Plugin) -> (Graph, Option<u8>) {
    let own = part(plugin).patch;
    let algorithm = (!own.user_graph.is_played()).then(|| own.voice.algorithm.number());
    (own.graph().into_owned(), algorithm)
}

#[test]
fn every_operator_that_plays_has_its_node() {
    let mut random = Random(0x006e_6f64_6573);
    for case in 0..40 {
        let operators = [1, 2, 4, 6, 7, 9, 16, 40][case % 8];
        let patch = match case / 8 {
            0 | 1 => playing(u8::try_from(1 + random.below(32)).unwrap()),
            _ => with(&random.graph(operators), &[]),
        };
        for size in [SIZE, LEAST, [1_900.0, 1_200.0]] {
            let (_, drawn) = editor(operators.try_into().unwrap(), patch.clone(), size);
            let nodes = nodes(&drawn);
            assert_eq!(nodes.len(), operators, "{case} in {size:?}");
            let canvas = drawn.editor.places().last_of(Target::Canvas, Region::Graph).unwrap();
            for (n, [x, y, wide, high]) in nodes.iter().copied().enumerate() {
                let is_within = x > canvas[0] && y > canvas[1];
                assert!(
                    is_within && x + wide < canvas[0] + canvas[2] && y + high < canvas[1] + canvas[3],
                    "{case}: {nodes:?}"
                );
                let upon = |[a, b, ..]: &[f64; 4]| (a - x).abs() < wide && (b - y).abs() < high;
                assert!(!nodes[n + 1..].iter().any(upon), "{case}: {nodes:?}");
            }
        }
    }
}

/// An algorithm's operators lie as the printed chart has them, and those beside them on their right that it does not have; of
/// fewer operators than it has those that there are lie as they do there.
#[test]
fn an_algorithm_keeps_its_chart_beside_further_operators() {
    for number in 1..=32 {
        let of = |operators| {
            let (_, drawn) = editor(operators, playing(number), [3_000.0, 1_600.0]);
            nodes(&drawn)
        };
        let [few, chart, many] = [4, 6, 13].map(of);
        let from = |nodes: &[[f64; 4]], n: usize| [nodes[n][0] - nodes[0][0], nodes[n][1] - nodes[0][1]];
        for n in 0..6 {
            assert_eq!(from(&many, n), from(&chart, n), "{number}: {n}");
        }
        for (one, other) in (0..4).flat_map(|one| (0..4).map(move |other| (one, other))) {
            // In the same order from side to side, and up and down.
            for side in [0, 1] {
                let order = |nodes: &[[f64; 4]]| nodes[one][side].total_cmp(&nodes[other][side]);
                assert!(
                    order(&few) == order(&chart) || order(&few).is_eq(),
                    "{number}: {one} {other}"
                );
            }
        }
        let last = chart.iter().zip(&many).map(|(_, own)| own[0]).fold(0.0, f64::at_least);
        let further = many[..6].iter().map(|node| node[0]).fold(last, f64::at_least);
        for (n, node) in many[6..].iter().enumerate() {
            assert!(node[0] > further + 112.0, "{number}: {n} {many:?}");
            // One above another, from the lowest row on.
            let below = if n % 3 == 0 && chart_rows(&chart) <= 3 {
                None
            } else {
                n.checked_sub(1)
            };
            if let Some(below) = below.filter(|below| many[6 + below][0].to_bits() == node[0].to_bits()) {
                assert!(node[1] < many[6 + below][1], "{number}: {n}");
            }
        }
        let lowest = many.iter().map(|node| node[1]).fold(0.0, f64::at_least);
        assert_eq!(many[6][1].to_bits(), lowest.to_bits(), "{number}");
    }
}

/// How many rows some nodes lie in.
fn chart_rows(nodes: &[[f64; 4]]) -> usize {
    nodes
        .iter()
        .map(|node| node[1].to_bits())
        .collect::<BTreeSet<u64>>()
        .len()
}

/// Scrolls the table's rows by a wheel over an operator's number, which is no value.
fn turn(drawn: &mut Drawn, notches: f64) {
    let table = drawn.editor.places().last_of(Target::Every, Region::Table).unwrap();
    drawn.turn([table[0] + 25.0, table[1] + 60.0], notches);
}

#[test]
fn the_table_goes_through_every_operator() {
    for (operators, high, rows) in [
        (3, 760.0, 3),
        (6, 760.0, 6),
        (20, 680.0, 6),
        (20, 760.0, 6),
        (20, 900.0, 8),
        (20, 1_800.0, 20),
    ] {
        let (_, mut drawn) = editor(operators, playing(5), [1_200.0, high]);
        let canvas = drawn.editor.places().last_of(Target::Canvas, Region::Graph).unwrap();
        let names = drawn.editor.places().last_of(Target::Every, Region::Table).unwrap();
        assert_eq!(names[1], canvas[1] + canvas[3], "{operators} {high}");
        let (top, bottom) = (names[1] + names[3], high - 140.0);
        assert_eq!(bottom - top, f64::from(rows) * 24.0, "{operators} {high}");
        // Those that are to be seen as a whole.
        let seen = |drawn: &Drawn| -> Vec<usize> {
            let is_seen = |operator: &usize| {
                let place = lies(drawn, *operator, Region::Table);
                place.is_some_and(|[_, y, _, tall]| y >= top && y + tall <= bottom)
            };
            (1..=60).filter(is_seen).collect()
        };
        let all = usize::try_from(operators).unwrap();
        let count = usize::try_from(rows).unwrap();
        assert_eq!(seen(&drawn), Vec::from_iter(1..=count));
        let has_bar = drawn.editor.places().last_of(Target::Bar, Region::Table).is_some();
        assert_eq!(has_bar, all > count);
        let mut every: BTreeSet<usize> = BTreeSet::new();
        for _ in 0..20 {
            every.extend(seen(&drawn));
            turn(&mut drawn, -1.0);
        }
        assert_eq!(every, BTreeSet::from_iter(1..=all));
        assert_eq!(seen(&drawn), Vec::from_iter(all + 1 - count..=all));
        // By the bar as well, which goes with the pointer.
        if let Some([left, top, wide, tall]) = drawn.editor.places().last_of(Target::Bar, Region::Table) {
            let at = |y: f64| [0.5f64.mul_add(wide, left), y];
            drawn.press(at(top + tall - 2.0), NONE);
            drawn.point(Pointer::Moved(at(top - 400.0), NONE));
            drawn.release(at(top - 400.0));
            assert_eq!(seen(&drawn), Vec::from_iter(1..=count));
        }
        // A wheel over a value turns that.
        let (place, level) = (lies(&drawn, 1, Region::Table).unwrap(), of(1, "output_level"));
        let own = drawn
            .editor
            .places()
            .last_of(Target::Value(level), Region::Table)
            .unwrap();
        assert!(own[1] >= place[1]);
        drawn.turn(middle(own), 1.0);
        assert_eq!(seen(&drawn), Vec::from_iter(1..=count));
    }
}

/// Each of several bars says for itself whether the pointer is over it.
#[test]
fn each_bar_lights_up_by_itself() {
    let (_, mut drawn) = editor(20, playing(5), SIZE);
    // Near the upper end of each, where the bar itself is while nothing has been moved.
    let bars = [Region::Table, Region::Inspector].map(|region| {
        let [left, top, ..] = drawn.editor.places().last_of(Target::Bar, region).unwrap();
        [left + 9.0, top + 12.0]
    });
    let [still, lit] = codes(|theme| [theme.rule, theme.text_secondary]);
    for over in [None, Some(0), Some(1)] {
        drawn.go(over.map_or([1.0, 1.0], |own: usize| bars[own]));
        let picture = drawn.picture();
        for (n, at) in bars.iter().enumerate() {
            let colour = if over == Some(n) { lit } else { still };
            assert!(is_like(picture.at(*at), colour), "{n}: {over:?}");
        }
    }
}

/// A click on the names of its columns selects every operator that plays, whose values are then moved together.
#[test]
fn the_names_of_the_columns_select_every_operator() {
    for operators in [3, 6, 9] {
        let (plugin, mut drawn) = editor(operators, playing(5), SIZE);
        let names = drawn.editor.places().last_of(Target::Every, Region::Table).unwrap();
        drawn.click(middle(names));
        let level = Target::Value(of(1, "output_level"));
        drawn.turn(
            middle(drawn.editor.places().last_of(level, Region::Inspector).unwrap()),
            1.0,
        );
        drawn.rest();
        let mut every = moved(&plugin);
        every.sort_by_key(|own| own.id().bits());
        let all = usize::try_from(operators).unwrap();
        let mut expected: Vec<Parameter> = (1..=all).map(|operator| of(operator, "output_level")).collect();
        expected.sort_by_key(|own| own.id().bits());
        assert_eq!(every, expected);
    }
}

#[test]
fn a_row_comes_where_it_is_to_be_seen() {
    let (plugin, mut drawn) = editor(16, playing(5), SIZE);
    // An operator that is clicked on the canvas has its row in the table.
    let row = |drawn: &Drawn, operator: usize| {
        let names = drawn.editor.places().last_of(Target::Every, Region::Table).unwrap();
        let place = lies(drawn, operator, Region::Table);
        place.is_some_and(|[_, y, ..]| y >= names[1] + 24.0 && y <= 620.0 - 24.0)
    };
    for operator in [13, 2, 16, 9, 1] {
        drawn.click(middle(lies(&drawn, operator, Region::Graph).unwrap()));
        drawn.go([1.0, 1.0]);
        drawn.show(0);
        assert!(row(&drawn, operator), "{operator}");
    }
    // The keys go from one row to the next beyond the last that is to be seen, and back.
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    drawn.event(Event::Focused(true));
    let level = |operator| (Target::Value(of(operator, "output_level")), Region::Table);
    for _ in 0..200 {
        let Some((target, region)) = drawn.editor.places().focus() else {
            drawn.key(Key::Tab, NONE);
            continue;
        };
        if (target, region) == level(1) {
            break;
        }
        drawn.key(if region == Region::Table { Key::Right } else { Key::Tab }, NONE);
    }
    for (key, operators) in [(Key::Down, Vec::from_iter(2..=16)), (Key::Up, (1..16).rev().collect())] {
        for operator in operators {
            drawn.key(key, NONE);
            assert_eq!(drawn.editor.places().focus(), Some(level(operator)), "{operator}");
            drawn.show(0);
            assert!(row(&drawn, operator), "{operator}");
        }
    }
    assert_eq!(moved(&plugin), []);
}

/// What there is to do with an operator goes for each of them: a line from one that an algorithm does not have makes a graph
/// of the user's own, which goes back as one step.
#[test]
fn a_further_operator_is_drawn_into_the_graph() {
    let (plugin, mut drawn) = editor(8, playing(5), SIZE);
    let port = middle(canvas::port_of(lies(&drawn, 8, Region::Graph).unwrap()));
    drawn.go(middle(lies(&drawn, 8, Region::Graph).unwrap()));
    drawn.click(port);
    drawn.click(middle(lies(&drawn, 3, Region::Graph).unwrap()));
    let chart = Graph::of_algorithm(Algorithm::new(5).unwrap(), true);
    let line = Edge {
        from: 7,
        to: 2,
        kind: Kind::Modulation,
    };
    let expected = Graph::new(8, [chart.edges(), &[line]].concat(), chart.carriers().to_vec()).unwrap();
    assert_eq!(played(&plugin), (expected.clone(), None));
    // Every operator stays where it was.
    let places = part(&plugin).patch.user_graph.places().to_vec();
    assert_eq!(places.len(), 8);
    drawn.click(UNDO);
    assert_eq!(played(&plugin), (chart.clone(), Some(5)));
    drawn.click(REDO);
    assert_eq!(played(&plugin), (expected, None));
    // Without that line it is the algorithm again, as its operators lie where they do beside the chart.
    drawn.go([1.0, 1.0]);
    let own = Target::Line(7, End::Operator(2));
    drawn.click(middle(drawn.editor.places().last_of(own, Region::Graph).unwrap()));
    drawn.look.settings.keyboard = Keyboard::Editor;
    let cut = drawn.editor.places().last_of(Target::Cut, Region::Graph).unwrap();
    drawn.click(middle(cut));
    assert_eq!(played(&plugin), (chart, Some(5)));
}

/// Lines of operators that do not play have no say in whether those that do are an algorithm: the button that has the patch
/// play it is there, and the last line that it has lacked makes it one.
#[test]
fn lines_of_what_does_not_play_hide_no_algorithm() {
    let draw = |drawn: &mut Drawn, from: usize, to: usize| {
        let node = lies(drawn, from, Region::Graph).unwrap();
        drawn.go(middle(node));
        drawn.click(middle(canvas::port_of(node)));
        drawn.click(middle(lies(drawn, to, Region::Graph).unwrap()));
    };
    // The others keep the places that the chart has for them while an eighth one is drawn into it.
    let (plugin, mut drawn) = editor(8, playing(5), SIZE);
    draw(&mut drawn, 8, 3);
    let whole = part(&plugin).patch;
    assert!(whole.user_graph.is_played());
    let has_button = |drawn: &Drawn| drawn.editor.places().last_of(Target::Adopt, Region::Graph).is_some();
    assert!(!has_button(&drawn));
    let (plugin, mut drawn) = editor(6, whole, SIZE);
    assert!(has_button(&drawn));
    drawn.look.settings.keyboard = Keyboard::Editor;
    let line = Target::Line(1, End::Operator(0));
    drawn.click(middle(drawn.editor.places().last_of(line, Region::Graph).unwrap()));
    drawn.click(middle(
        drawn.editor.places().last_of(Target::Cut, Region::Graph).unwrap(),
    ));
    assert_eq!(played(&plugin).1, None);
    assert!(!has_button(&drawn));
    draw(&mut drawn, 2, 1);
    let chart = Graph::of_algorithm(Algorithm::new(5).unwrap(), true);
    assert_eq!(played(&plugin), (chart, Some(5)));
}

/// Any six operators whose lines are an algorithm's get its numbers, with their values and what their lines carry, and the
/// others the numbers that are left.
#[test]
fn any_six_operators_become_an_algorithm() {
    let chart = Graph::of_algorithm(Algorithm::new(3).unwrap(), true);
    // OP1 to OP6 have become these, by their numbers, and OP4 and OP6 are without a line.
    let became = [8, 2, 7, 3, 1, 5];
    let of_edge = |edge: &Edge| Edge {
        from: became[edge.from] - 1,
        to: became[edge.to] - 1,
        kind: edge.kind,
    };
    let carriers = chart.carriers().iter().map(|own| became[*own] - 1);
    let graph = Graph::new(8, chart.edges().iter().map(of_edge), carriers).unwrap();
    let mut patch = with(&graph, &[]);
    let edge = *chart.edges().iter().find(|edge| edge.from != edge.to).unwrap();
    let own = of_edge(&edge);
    assert!(patch.factors.set((own.from, own.to), 0.25) && patch.factors.set((3, 5), -0.5));
    let (plugin, mut drawn) = editor(8, patch, SIZE);
    let before = part(&plugin);
    let adopt = drawn.editor.places().last_of(Target::Adopt, Region::Graph).unwrap();
    drawn.click(middle(adopt));
    let after = part(&plugin);
    assert_eq!(played(&plugin), (chart, Some(3)));
    let level = |part: &Part, operator: usize| part.patch.operator(operator - 1).output_level.get();
    for (number, was) in (1..).zip(became) {
        assert_eq!(level(&after, number), level(&before, was), "{number}");
    }
    assert_eq!(
        [7, 8].map(|own| level(&after, own)),
        [4, 6].map(|own| level(&before, own))
    );
    assert_eq!(after.patch.factors.get(edge.from, edge.to), 0.25);
    assert_eq!(after.patch.factors.get(6, 7), -0.5);
    assert_eq!(after.patch.factors.others().count(), 2);
    drawn.click(UNDO);
    assert_eq!(part(&plugin), before);
}

#[test]
fn a_further_operator_changes_places_and_values() {
    let mut random = Random(0x7377_6170);
    for _ in 0..12 {
        let graph = random.graph(9);
        let places: Vec<[f64; 2]> = (0..9u8).map(|n| [f64::from(n % 3), f64::from(n / 3)]).collect();
        let mut patch = with(&graph, &places);
        for _ in 0..4 {
            assert!(patch.factors.set((random.below(9), random.below(9)), 0.5));
        }
        let (plugin, mut drawn) = editor(9, patch, SIZE);
        let before = part(&plugin);
        let (one, other) = (random.below(6), 6 + random.below(3));
        drawn.click(middle(lies(&drawn, one + 1, Region::Graph).unwrap()));
        drawn.press(middle(lies(&drawn, other + 1, Region::Graph).unwrap()), SHIFT);
        drawn.release(middle(lies(&drawn, other + 1, Region::Graph).unwrap()));
        let click = |drawn: &mut Drawn, is_of_values| {
            let own = Target::Exchange(is_of_values);
            let place = drawn.editor.places().last_of(own, Region::Graph).unwrap();
            drawn.click(middle(place));
        };
        let becomes = |own: usize| match own {
            _ if own == one => other,
            _ if own == other => one,
            _ => own,
        };
        click(&mut drawn, false);
        let after = part(&plugin);
        for (from, to) in (0..9).flat_map(|from| (0..9).map(move |to| (from, to))) {
            let factor = after.patch.factors.get(becomes(from), becomes(to));
            assert_eq!(factor, before.patch.factors.get(from, to), "{from} {to}");
            let has = |part: &Part, from: usize, to: usize| {
                let every = part.patch.user_graph.graph().edges().to_vec();
                every
                    .into_iter()
                    .find(|edge| (edge.from, edge.to) == (from, to))
                    .map(|edge| edge.kind)
            };
            assert_eq!(
                has(&after, becomes(from), becomes(to)),
                has(&before, from, to),
                "{from} {to}"
            );
        }
        let level = |part: &Part, own: usize| part.patch.operator(own).output_level.get();
        assert_eq!(level(&after, one), level(&before, one));
        // And then their values, so that all is as it was but for who has which number.
        click(&mut drawn, true);
        let after = part(&plugin);
        for own in 0..9 {
            assert_eq!(level(&after, becomes(own)), level(&before, own), "{own}");
        }
    }
}

/// An operator has all that there is of any whatever its number is.
#[test]
fn an_operator_of_a_large_number_has_what_others_have() {
    let (plugin, mut drawn) = editor(300, playing(5), SIZE);
    assert_eq!(nodes(&drawn).len(), 300);
    for _ in 0..200 {
        turn(&mut drawn, -1.0);
    }
    let [left, top, ..] = lies(&drawn, 300, Region::Table).unwrap();
    drawn.click([left + 25.0, top + 12.0]);
    let of_inspector = |drawn: &Drawn, target| drawn.editor.places().last_of(target, Region::Inspector);
    for own in [
        Target::Value(of(300, "coarse")),
        Target::Plot(Whose::Operator(299)),
        Target::Switch(of(300, "on")),
    ] {
        assert!(of_inspector(&drawn, own).is_some(), "{own:?}");
    }
    let level = of_inspector(&drawn, Target::Value(of(300, "output_level"))).unwrap();
    drawn.turn(middle(level), 3.0);
    assert_eq!(part(&plugin).patch.operator(299).output_level.get(), 3.0);
}

/// A number of two figures is as large as leaves the words beside it their room.
#[test]
fn a_number_of_two_figures_ends_before_the_words() {
    let plugin = Plugin::new();
    load(&plugin, &state_of(12, playing(5)));
    let mut drawn = Drawn::new(&plugin, [1_900.0, 1_200.0], 2.0);
    let picture = drawn.picture();
    for operator in [1, 9, 10, 11, 12] {
        let [left, top, wide, _] = lies(&drawn, operator, Region::Graph).unwrap();
        let zoom = wide / NODE[0];
        let at = |x: f64, y: f64| picture.at([zoom.mul_add(x, left), zoom.mul_add(y, top)]);
        // A place in the node in which there is never anything.
        let free = at(5.0, 24.0);
        let has_ink = |from: u32, to: u32| {
            let every = (4 * from..4 * to).flat_map(|x| (32..88).map(move |y| (x, y)));
            every
                .map(|(x, y)| (0.25 * f64::from(x), 0.5 * f64::from(y)))
                .any(|(x, y)| !is_like(at(x, y), free))
        };
        assert!(has_ink(11, 32), "{operator}");
        assert!(!has_ink(33, 37), "{operator}");
    }
}

/// What belongs to operators that do not play is not to be seen, and stays.
#[test]
fn what_does_not_play_stays() {
    let whole = Random(0x7374_6179).partly_hidden();
    let patch = with(&whole, &[]);
    let (plugin, mut drawn) = editor(6, patch, SIZE);
    assert_eq!(nodes(&drawn).len(), 6);
    let lines: Vec<(usize, End)> = drawn
        .editor
        .places()
        .every()
        .filter_map(|(target, _)| match target {
            Target::Line(from, to) => Some((from, to)),
            _ => None,
        })
        .collect();
    assert!(
        lines
            .iter()
            .all(|(from, to)| *from < 6 && !matches!(to, End::Operator(6..))),
        "{lines:?}"
    );
    // A line of those that play goes, and none of the others.
    let (from, to) = (lines[0].0, lines[0].1);
    drawn.click(middle(
        drawn
            .editor
            .places()
            .last_of(Target::Line(from, to), Region::Graph)
            .unwrap(),
    ));
    drawn.click(middle(
        drawn.editor.places().last_of(Target::Cut, Region::Graph).unwrap(),
    ));
    let after = part(&plugin).patch.user_graph;
    let is_cut = |edge: &Edge| edge.from == from && to == End::Operator(edge.to);
    let left: Vec<Edge> = whole.edges().iter().filter(|edge| !is_cut(edge)).copied().collect();
    let carriers: Vec<usize> = whole
        .carriers()
        .iter()
        .filter(|own| **own != from || to != End::Output)
        .copied()
        .collect();
    assert_eq!(*after.graph(), Graph::new(9, left, carriers).unwrap());
}

/// Where two operators change places, lines to those that do not play stay at the numbers that they have, with what they
/// carry.
#[test]
fn lines_to_what_does_not_play_stay_at_their_numbers() {
    let mut random = Random(0x616c_6f6e);
    for _ in 0..12 {
        let whole = random.partly_hidden();
        let places: Vec<[f64; 2]> = (0..9u8).map(|n| [f64::from(n % 3), f64::from(n / 3)]).collect();
        let mut patch = with(&whole, &places);
        for (n, edge) in (1u8..).zip(whole.edges()) {
            assert!(patch.factors.set((edge.from, edge.to), f64::from(n) / 64.0));
        }
        let (plugin, mut drawn) = editor(6, patch, SIZE);
        let before = part(&plugin);
        let one = random.below(6);
        let other = (one + 1 + random.below(5)) % 6;
        drawn.click(middle(lies(&drawn, one + 1, Region::Graph).unwrap()));
        drawn.press(middle(lies(&drawn, other + 1, Region::Graph).unwrap()), SHIFT);
        drawn.release(middle(lies(&drawn, other + 1, Region::Graph).unwrap()));
        let button = drawn.editor.places().last_of(Target::Exchange(false), Region::Graph);
        drawn.click(middle(button.unwrap()));
        let becomes = |own: usize| match own {
            _ if own == one => other,
            _ if own == other => one,
            _ => own,
        };
        let after = part(&plugin).patch;
        let has = |graph: &Graph, line: (usize, usize)| graph.edges().iter().any(|edge| (edge.from, edge.to) == line);
        for (from, to) in (0..9).flat_map(|from| (0..9).map(move |to| (from, to))) {
            let goes = if from.max(to) < 6 {
                (becomes(from), becomes(to))
            } else {
                (from, to)
            };
            assert_eq!(
                has(after.user_graph.graph(), goes),
                has(&whole, (from, to)),
                "{from} {to}"
            );
            assert_eq!(
                after.factors.get(goes.0, goes.1),
                before.patch.factors.get(from, to),
                "{from} {to} of {whole:?}, where {one} and {other} change places"
            );
        }
        // The others stay where they have been put, too.
        assert_eq!(after.user_graph.places()[6..], places[6..]);
        drawn.click(UNDO);
        assert_eq!(part(&plugin), before);
    }
}

/// Whatever is done to the graph comes to the same whether there are operators that do not play, with lines to them, or
/// none, also where modulations would lead round through these.
#[test]
fn what_is_drawn_does_not_hang_on_what_does_not_play() {
    let mut random = Random(0x6861_6e67);
    let mut done = 0;
    for _ in 0..8 {
        let whole = random.partly_hidden();
        let mut both = [9, 6].map(|count| editor(6, with(&whole.of(count), &[]), SIZE));
        for _ in 0..12 {
            let (from, to) = (1 + random.below(6), 1 + random.below(6));
            let node = lies(&both[0].1, from, Region::Graph).unwrap();
            let ends = [middle(node), middle(canvas::port_of(node))];
            let to = middle(lies(&both[0].1, to, Region::Graph).unwrap());
            let [one, other] = both.each_mut().map(|(plugin, drawn)| {
                let before = part(plugin);
                drawn.go(ends[0]);
                drawn.click(ends[1]);
                drawn.click(to);
                let after = part(plugin);
                let graph = after.patch.graph().of(6);
                (drawn.show(0).0, graph, after != before)
            });
            assert!(one == other, "{from} to {to:?} in {whole:?}");
            done += usize::from(one.2);
        }
    }
    assert!(done > 40, "{done}");
}

/// What is seen is the same whether a patch has operators that do not play, with lines to them, or none: the graph, the
/// table, what each operator is there for and has, and what each of its values does.
#[test]
fn nothing_tells_of_what_does_not_play() {
    let mut random = Random(0x6869_6464);
    for _ in 0..8 {
        let whole = random.partly_hidden();
        let mut both = [9, 6].map(|count| editor(6, with(&whole.of(count), &[]), SIZE));
        let mut click = |target: Target, region: Region| {
            let Some(place) = both[0].1.editor.places().last_of(target, region) else {
                return;
            };
            let [one, other] = both.each_mut().map(|(_, drawn)| {
                drawn.click(middle(place));
                drawn.show(0).0
            });
            assert!(one == other, "{target:?} of {whole:?}");
        };
        for operator in 0..6 {
            click(Target::Operator(operator), Region::Graph);
            let own = ["output_level", "coarse"].map(|name| of(operator + 1, name));
            for value in own.into_iter().chain([Parameter::Part(0, named("voice.feedback"))]) {
                // A second one closes its popover.
                click(Target::Value(value), Region::Inspector);
                click(Target::Value(value), Region::Inspector);
            }
        }
    }
}

/// Once fewer operators play, none of those that do not is selected or has a panel.
#[test]
fn an_operator_that_plays_no_more_is_let_go() {
    let (plugin, mut drawn) = editor(9, playing(5), SIZE);
    drawn.click(middle(lies(&drawn, 9, Region::Graph).unwrap()));
    let gear = drawn.editor.places().last_of(Target::Panel(8), Region::Graph).unwrap();
    drawn.click(middle(gear));
    let has_panel = |drawn: &Drawn| {
        drawn
            .editor
            .places()
            .last_of(Target::Head(8), Region::Panel(8))
            .is_some()
    };
    assert!(has_panel(&drawn));
    let shows = |drawn: &Drawn, operator: usize| {
        let own = Target::Value(of(operator, "coarse"));
        drawn.editor.places().last_of(own, Region::Inspector).is_some()
    };
    assert!(shows(&drawn, 9));
    load(&plugin, &state_of(6, playing(5)));
    drawn.show(0);
    drawn.show(0);
    assert!(!has_panel(&drawn) && !shows(&drawn, 9));
    assert_eq!(nodes(&drawn).len(), 6);
}

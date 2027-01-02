// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The list of the algorithms (docs/UI.md §3.6): how it opens and closes, what it shows of each algorithm, and what a click
//! or a pointer over one has the patch play.

mod drawn;

use drawn::{Drawn, codes, codes_of, moved, part, told};
use keptone_host::edits::Edit;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_model::graph::Graph;
use keptone_model::id::PartParameter;
use keptone_model::voice::{Algorithm, Voice};
use keptone_platform::{Event, Key, Modifiers, Pointer, Takes};
use keptone_ui::canvas::Outline;
use keptone_ui::overview::{Keyboard, LEAST, Overview, SIZE};
use keptone_ui::places::{Region, Target};
use keptone_ui::routes::{End, NODE};
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::thread::Content;
use std::collections::BTreeSet;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const CONTROL: Modifiers = Modifiers { control: true, ..NONE };

/// The header's field with the algorithm, its buttons for the one before and for the next, and those that take a step back
/// and do it again.
const FIELD: [f64; 2] = [520.0, 25.0];
const BEFORE: [f64; 2] = [624.0, 25.0];
const NEXT: [f64; 2] = [652.0, 25.0];
const UNDO: [f64; 2] = [694.0, 25.0];
const REDO: [f64; 2] = [722.0, 25.0];
/// The numbers of the two parts.
const FIRST: [f64; 2] = [170.0, 25.0];
const SECOND: [f64; 2] = [197.0, 25.0];

fn algorithm_of(part: u16) -> Parameter {
    Parameter::Part(part, PartParameter::of_name("voice.algorithm").unwrap())
}

fn algorithm() -> Parameter {
    algorithm_of(0)
}

/// A plugin that plays algorithm 18 and has a graph of the user's own, and an editor.
fn editor(size: [f64; 2]) -> (Plugin, Drawn) {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, size, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// Where the last frame has a target, from its left and its upper edge on.
fn place_of(drawn: &Drawn, target: Target) -> Option<[f64; 4]> {
    let every = drawn.editor.places().every().filter(|own| own.0 == target);
    every.last().map(|(_, place)| place)
}

fn is_open(drawn: &Drawn) -> bool {
    place_of(drawn, Target::List).is_some()
}

/// Where the list has an algorithm, 33 for the user's own graph: its middle.
fn cell(drawn: &Drawn, number: u8) -> [f64; 2] {
    let [left, top, wide, high] = place_of(drawn, Target::Choice(algorithm(), number)).unwrap();
    [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)]
}

/// Where the keys are.
fn focus(drawn: &Drawn) -> Option<(Target, Region)> {
    drawn.editor.places().focus()
}

/// Has the keys, which have been nowhere yet, go to the header's field with the algorithm.
fn go_to_the_field(drawn: &mut Drawn) {
    drawn.event(Event::Focused(true));
    for _ in 0..50 {
        match focus(drawn) {
            None => drawn.key(Key::Tab, NONE),
            own if own == Some((Target::Value(algorithm()), Region::Header)) => return,
            Some(_) => drawn.key(Key::Right, NONE),
        }
    }
    panic!("no way leads to the field");
}

#[test]
fn the_list_opens_by_the_header_s_field_and_closes_by_what_lies_beside_it() {
    let (plugin, mut drawn) = editor(SIZE);
    assert!(!is_open(&drawn));
    drawn.click(FIELD);
    assert!(is_open(&drawn));
    drawn.click(FIELD);
    assert!(!is_open(&drawn));
    // What the header has for one algorithm after another leaves it open, and so does the list's own ground.
    drawn.click(FIELD);
    drawn.click(NEXT);
    drawn.click(NEXT);
    drawn.click(BEFORE);
    let [left, top, ..] = place_of(&drawn, Target::List).unwrap();
    drawn.click([left + 4.0, top + 4.0]);
    assert!(is_open(&drawn));
    assert_eq!(plugin.value(algorithm()), Some(19.0));
    assert_eq!(moved(&plugin), [algorithm()]);
    // The canvas closes it and does nothing else, and another control does what it does.
    drawn.click(cell(&drawn, 18));
    assert_eq!(moved(&plugin), [algorithm()]);
    drawn.click([20.0, 430.0]);
    assert!(!is_open(&drawn));
    drawn.click(FIELD);
    drawn.click([1_110.0, 75.0]);
    assert!(!is_open(&drawn));
    let closes = [[198.0, 25.0], [1_172.0, 25.0], [300.0, 25.0]];
    for beside in closes {
        drawn.click(FIELD);
        assert!(is_open(&drawn), "{beside:?}");
        drawn.click(beside);
        assert!(!is_open(&drawn), "{beside:?}");
        drawn.key(Key::Escape, NONE);
        if place_of(&drawn, Target::Screen).is_some() {
            drawn.click([1_172.0, 25.0]);
        }
        drawn.click([170.0, 25.0]);
    }
}

#[test]
fn a_click_has_the_patch_play_an_algorithm_or_the_user_s_own_graph() {
    let (plugin, mut drawn) = editor(SIZE);
    drawn.click(FIELD);
    let accent = codes(|theme| [theme.accent])[0];
    let is_marked = |drawn: &mut Drawn, number: u8| {
        let [left, top, ..] = place_of(drawn, Target::Choice(algorithm(), number)).unwrap();
        drawn.picture().at([left + 40.0, top]) == accent
    };
    assert!(is_marked(&mut drawn, 18));
    for number in 1..=33 {
        let (before, at) = (part(&plugin), cell(&drawn, number));
        drawn.click(at);
        drawn.go([1.0, 1.0]);
        assert_eq!(plugin.value(algorithm()), Some(f64::from(number)));
        assert!(
            is_open(&drawn) && is_marked(&mut drawn, number.min(32)) == (number < 33),
            "{number}"
        );
        if number == 18 {
            continue;
        }
        // Each is one step.
        let after = part(&plugin);
        assert_eq!(moved(&plugin), [algorithm()]);
        drawn.click(UNDO);
        assert_eq!(part(&plugin), before);
        drawn.click(REDO);
        assert_eq!(part(&plugin), after);
        moved(&plugin);
        drawn.click(FIELD);
    }
}

#[test]
fn every_algorithm_is_there_as_the_chart_has_it() {
    for size in [SIZE, LEAST] {
        let (_, mut drawn) = editor(size);
        drawn.click(FIELD);
        let [left, top, wide, high] = place_of(&drawn, Target::List).unwrap();
        assert!(
            left >= 0.0 && left + wide <= size[0] && top > 42.0 && top + high <= size[1],
            "{size:?}"
        );
        let mut cells: Vec<[f64; 4]> = Vec::new();
        for number in 1..=33 {
            let own @ [x, y, w, h] = place_of(&drawn, Target::Choice(algorithm(), number)).unwrap();
            assert!(
                x >= left && x + w <= left + wide && y >= top && y + h <= top + high,
                "{number}"
            );
            let apart = |other: &[f64; 4]| {
                x >= other[0] + other[2] || other[0] >= x + w || y >= other[1] + other[3] || other[1] >= y + h
            };
            assert!(cells.iter().all(apart), "{number}");
            cells.push(own);
        }
        // In the order of reading.
        let order = cells[..32].windows(2);
        assert!(
            order
                .into_iter()
                .all(|pair| pair[1][1] > pair[0][1] || pair[1][0] > pair[0][0])
        );
    }
    for algorithm in (1..=32).filter_map(Algorithm::new) {
        let (own, graph, chart) = (
            Outline::of(algorithm),
            Graph::of_algorithm(algorithm, true),
            Graph::chart(algorithm),
        );
        // Each operator by its column and its row, one as far from the next as from any other.
        for (one, place) in own.nodes.iter().zip(chart.places) {
            for (other, there) in own.nodes.iter().zip(chart.places) {
                let columns = f64::from(there[0]) - f64::from(place[0]);
                assert_eq!(other[0] - one[0], 132.0 * columns, "{algorithm:?}");
                let way = there[1].cmp(&place[1]);
                assert_eq!(one[1].total_cmp(&other[1]), way, "{algorithm:?}");
            }
            let within = |n: usize| one[n] >= 0.0 && one[n] + NODE[n] <= own.size[n];
            assert!(within(0) && within(1), "{algorithm:?}");
        }
        assert_eq!(own.lines.len(), graph.edges().len() + graph.carriers().len());
        let carriers = own
            .lines
            .iter()
            .filter(|line| line.to == End::Output)
            .map(|line| line.from);
        assert!(carriers.eq(graph.carriers().iter().copied()), "{algorithm:?}");
        for [x, y] in own.lines.iter().flat_map(|line| &line.way) {
            assert!(
                (0.0..=own.size[0]).contains(x) && (0.0..=own.size[1]).contains(y),
                "{algorithm:?}"
            );
        }
        // So small it has room in its place, and the number beside it, in the upper left corner.
        let small = [0.112 * own.size[0], 0.216 * own.size[1]];
        assert!(small[0] <= 90.0 && small[1] <= 89.0, "{algorithm:?}: {small:?}");
        let from = [50.0 - 0.5 * small[0], 89.0 - small[1]];
        let highest = own.nodes.iter().chain(own.lines.iter().flat_map(|line| &line.way));
        for [x, y] in highest {
            let [x, y] = [0.112f64.mul_add(*x, from[0]), 0.216f64.mul_add(*y, from[1])];
            assert!(x > 23.0 || y > 18.0, "{algorithm:?}: {x}, {y}");
        }
    }
}

#[test]
fn an_algorithm_looks_there_as_on_its_canvas() {
    let (_, mut drawn) = editor(SIZE);
    // A theme in which everything that is drawn has a colour of its own.
    let theme = Theme::built_in("city-night", Variant::Dark).unwrap();
    drawn.dress(&theme);
    drawn.click(FIELD);
    let colours = codes_of(&theme, |theme| {
        let [carrier, modulator] = [theme.carrier[0], theme.modulator[0]];
        [theme.accent, theme.edge, theme.bus, carrier, modulator]
    });
    assert_eq!(colours.iter().collect::<BTreeSet<&u32>>().len(), 5);
    let places: Vec<[f64; 4]> = (1..=33)
        .map(|number| place_of(&drawn, Target::Choice(algorithm(), number)).unwrap())
        .collect();
    let picture = drawn.picture();
    for (own, [left, top, ..]) in (1..=32).filter_map(Algorithm::new).zip(&places) {
        // Within its border, and below its number.
        let count = |colour: u32| {
            let rows = (20..92u8).flat_map(|y| (2..98u8).map(move |x| [f64::from(x), f64::from(y)]));
            rows.filter(|[x, y]| picture.at([left + x, top + y]) == colour).count()
        };
        let [accent, edge, bus, carrier, modulator] = colours.map(count);
        let graph = Graph::of_algorithm(own, true);
        // The feedback's loop, the lines of the others, the output, and both kinds of operators by how many there are.
        assert!(accent > 8 && edge > 0 && bus > 8, "{own:?}: {accent}, {edge}, {bus}");
        let carriers = graph.carriers().len();
        assert_eq!([carrier > 0, modulator > 0], [true, carriers < 6], "{own:?}");
        let is_more = carrier.cmp(&modulator);
        assert!(
            carriers == 3 || is_more == carriers.cmp(&3),
            "{own:?}: {carrier}, {modulator}"
        );
    }
    // The one under the pointer stands out, and the one that is played in the accent's colour.
    let [line, over, accent] = codes_of(&theme, |theme| [theme.rule, theme.text_secondary, theme.accent]);
    drawn.go([places[4][0] + 50.0, places[4][1] + 50.0]);
    let picture = drawn.picture();
    for (number, [left, top, ..]) in (1..=32).zip(&places) {
        let expected = match number {
            5 => over,
            18 => accent,
            _ => line,
        };
        assert_eq!(picture.at([left + 50.0, *top]), expected, "{number}");
    }
}

#[test]
fn an_algorithm_is_tried_out_where_the_settings_have_it_so() {
    let (plugin, mut drawn) = editor(SIZE);
    let before = part(&plugin);
    drawn.click(FIELD);
    drawn.go(cell(&drawn, 5));
    assert_eq!(part(&plugin), before);
    drawn.look.settings.is_tried = true;
    drawn.show(0);
    let goes = |drawn: &mut Drawn, number: u8| {
        let at = cell(drawn, number);
        drawn.go(at);
        plugin.value(algorithm())
    };
    // From one to the next, and back to what there was once the pointer is over none: one movement and no step.
    assert_eq!(goes(&mut drawn, 7), Some(7.0));
    assert_eq!(goes(&mut drawn, 32), Some(32.0));
    assert_eq!(goes(&mut drawn, 33), Some(33.0));
    drawn.go([1.0, 1.0]);
    assert_eq!(part(&plugin), before);
    let mut heard = told(&plugin);
    let [first, last] = [heard.remove(0), heard.pop().unwrap()];
    assert_eq!([first, last], [Edit::Begin(algorithm()), Edit::End(algorithm())]);
    assert_eq!(heard.last(), Some(&Edit::Value(algorithm(), 18.0)));
    assert!(heard.iter().all(|edit| matches!(edit, Edit::Value(..))), "{heard:?}");
    assert_eq!(plugin.view().unwrap().steps(), [0, 0]);
    // So it is where the pointer leaves the window, and where the list closes by a key.
    assert_eq!(goes(&mut drawn, 9), Some(9.0));
    drawn.point(Pointer::Left);
    assert_eq!(part(&plugin), before);
    assert_eq!(goes(&mut drawn, 9), Some(9.0));
    // A click leaves it that one, as one step from what there was.
    drawn.click(cell(&drawn, 9));
    drawn.go([1.0, 1.0]);
    assert_eq!(plugin.value(algorithm()), Some(9.0));
    drawn.click(UNDO);
    assert_eq!(part(&plugin), before);
}

#[test]
fn keys_go_about_in_the_list_and_take_one_of_them() {
    for is_tried in [false, true] {
        let (plugin, mut drawn) = editor(SIZE);
        drawn.look.settings.keyboard = Keyboard::Editor;
        drawn.look.settings.is_tried = is_tried;
        drawn.show(0);
        go_to_the_field(&mut drawn);
        // Nothing is written there.
        assert_eq!(drawn.editor.takes_keys(), Takes::Ways);
        drawn.key(Key::Enter, NONE);
        assert!(is_open(&drawn));
        let at = |number: u8| Some((Target::Choice(algorithm(), number), Region::List));
        assert_eq!(focus(&drawn), at(18));
        let plays = |number: f64| plugin.value(algorithm()) == Some(if is_tried { number } else { 18.0 });
        for (key, number) in [
            (Key::Down, 26),
            (Key::Left, 25),
            (Key::Up, 17),
            (Key::Right, 18),
            (Key::Right, 19),
        ] {
            drawn.key(key, NONE);
            assert_eq!(focus(&drawn), at(number));
            assert!(plays(f64::from(number)), "{number}");
        }
        drawn.key(Key::Enter, NONE);
        assert_eq!(plugin.value(algorithm()), Some(19.0));
        drawn.key(Key::Right, NONE);
        // Escape closes the list, and then goes back to the host.
        drawn.key(Key::Escape, NONE);
        assert!(!is_open(&drawn) && drawn.takes_keys());
        assert_eq!(plugin.value(algorithm()), Some(19.0));
        assert_eq!(focus(&drawn), Some((Target::Value(algorithm()), Region::Header)));
        drawn.key(Key::Escape, NONE);
        assert!(!drawn.takes_keys());
        assert_eq!(plugin.view().unwrap().steps(), [1, 0]);
    }
}

/// The keys begin at what the patch plays, the user's own graph as well.
#[test]
fn keys_begin_at_the_user_s_own_graph_where_that_is_played() {
    let (plugin, mut drawn) = editor(SIZE);
    plugin.load(drawn::state_of("One", 33).as_bytes()).unwrap();
    assert_eq!(plugin.value(algorithm()), Some(33.0));
    drawn.look.settings.keyboard = Keyboard::Editor;
    drawn.show(0);
    go_to_the_field(&mut drawn);
    drawn.key(Key::Enter, NONE);
    assert_eq!(focus(&drawn), Some((Target::Choice(algorithm(), 33), Region::List)));
}

/// A list that has been opened for a state that is there no more is closed.
#[test]
fn another_state_closes_the_list() {
    let (plugin, mut drawn) = editor(SIZE);
    drawn.click(FIELD);
    drawn.show(40);
    assert!(is_open(&drawn));
    plugin.load(drawn::state_of("Another", 18).as_bytes()).unwrap();
    drawn.show(80);
    assert!(!is_open(&drawn));
}

/// What a patch has played before one of them has been tried out goes back to that patch alone: another state's plays what it
/// brings, and so does one that a message gives the part meanwhile, also where the user goes on to the next before the
/// pointer leaves the list.
#[test]
fn what_is_tried_out_leaves_another_patch_as_it_comes() {
    for (is_state, goes_on) in [(true, false), (false, false), (false, true)] {
        let (plugin, mut drawn) = editor(SIZE);
        plugin.activate(48_000.0).unwrap();
        drawn.look.settings.is_tried = true;
        drawn.show(0);
        drawn.click(FIELD);
        drawn.go(cell(&drawn, 7));
        assert_eq!(plugin.value(algorithm()), Some(7.0));
        let mut voice = Voice::init();
        voice.algorithm = Algorithm::new(4).unwrap();
        drawn::bring(&plugin, &voice, is_state);
        drawn.show(40);
        assert_eq!(plugin.value(algorithm()), Some(4.0));
        if goes_on {
            drawn.go(cell(&drawn, 12));
            assert_eq!(plugin.value(algorithm()), Some(12.0));
        }
        drawn.go([1.0, 1.0]);
        drawn.show(80);
        assert_eq!(plugin.value(algorithm()), Some(4.0), "{is_state} {goes_on}");
        assert_eq!(plugin.view().unwrap().steps(), [0, 0]);
    }
}

/// A step that is taken back by keys goes from what the patch has played before one of them has been tried out, and so does
/// whatever is tried out after it; also where the step has been made in another part, which comes to be shown.
#[test]
fn a_step_goes_back_from_what_there_was_before_one_is_tried_out() {
    for is_of_another in [false, true] {
        let (plugin, mut drawn) = editor(SIZE);
        drawn.look.settings.keyboard = Keyboard::Editor;
        drawn.look.settings.is_tried = true;
        drawn.show(0);
        if is_of_another {
            drawn.click(SECOND);
        }
        drawn.click(NEXT);
        drawn.click(FIRST);
        let played = || [0, 1].map(|part| plugin.value(algorithm_of(part)).unwrap());
        let [was, done] = if is_of_another {
            [[18.0, 1.0], [18.0, 2.0]]
        } else {
            [[18.0, 1.0], [19.0, 1.0]]
        };
        assert_eq!(played(), done);
        go_to_the_field(&mut drawn);
        drawn.key(Key::Enter, NONE);
        drawn.key(Key::Right, NONE);
        assert_eq!(played(), [done[0] + 1.0, done[1]]);
        drawn.key(Key::Letter('z'), CONTROL);
        // The list is that of the part that has been shown.
        assert_eq!(is_open(&drawn), !is_of_another);
        if is_open(&drawn) {
            assert_eq!(played(), [19.0 + 1.0, 1.0]);
            drawn.key(Key::Escape, NONE);
        }
        assert_eq!(played(), was, "{is_of_another}");
        assert_eq!(plugin.view().unwrap().steps(), [0, 1]);
        drawn.key(Key::Letter('y'), CONTROL);
        assert_eq!(played(), done);
    }
}

/// What is tried out ends with the editor, whoever closes that.
#[test]
fn what_is_tried_out_ends_with_the_editor() {
    let (plugin, mut drawn) = editor(SIZE);
    let before = part(&plugin);
    drawn.look.settings.is_tried = true;
    drawn.show(0);
    drawn.click(FIELD);
    drawn.go(cell(&drawn, 7));
    assert_eq!(plugin.value(algorithm()), Some(7.0));
    drawn.editor = Overview::new(plugin.view().unwrap());
    assert_eq!(part(&plugin), before);
    assert_eq!(plugin.view().unwrap().steps(), [0, 0]);
    assert_eq!(told(&plugin).last(), Some(&Edit::End(algorithm())));
}

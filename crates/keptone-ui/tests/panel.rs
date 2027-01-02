// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The panels of the operators (docs/UI.md §2.3): how they are opened and closed, where they lie, and what a user does in
//! them.

mod drawn;

use drawn::{Drawn, codes, is_like, moved, points};
use keptone_engine::random;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Key, Modifiers};
use keptone_render::scene::Shape;
use keptone_ui::canvas::{self, Marks};
use keptone_ui::fields::Fields;
use keptone_ui::grid::Grid;
use keptone_ui::inspector::Inspector;
use keptone_ui::meaning::Terms;
use keptone_ui::overview::{LEAST, SIZE, Twice, places_of};
use keptone_ui::paint::Paint;
use keptone_ui::panel::Panels;
use keptone_ui::table;
use keptone_ui::text::Face;
use std::time::Duration;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// Where the first panel lies in a window as it opens, and the next one.
const FIRST: [f64; 4] = [8.0, 61.0, 340.0, 383.0];
const SECOND: [f64; 4] = [356.0, 61.0, 340.0, 383.0];

/// What lies where in a panel, from its corner on: what closes it and what folds it, its head, the output level and FINE,
/// and beside those what is no value.
const CLOSE: [f64; 2] = [314.0, 22.0];
const FOLD: [f64; 2] = [284.0, 22.0];
const HEAD: [f64; 2] = [120.0, 8.0];
const OUTPUT: [f64; 2] = [90.0, 192.0];
const FINE: [f64; 2] = [160.0, 107.0];
const GROUND: [f64; 2] = [6.0, 100.0];

/// Every operator.
static EVERY: [usize; 6] = [0, 1, 2, 3, 4, 5];

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

fn own(operator: usize, name: &str) -> Parameter {
    Parameter::Part(0, named(&format!("voice.op{operator}.{name}")))
}

fn within([left, top, ..]: [f64; 4], [x, y]: [f64; 2]) -> [f64; 2] {
    [left + x, top + y]
}

/// A plugin with a part whose operators have levels of their own, and an editor.
fn editor() -> (Plugin, Drawn) {
    let mut state = State::new();
    for part in state.parts_mut() {
        part.patch.voice.algorithm = Algorithm::new(18).unwrap();
        for (operator, level) in (1..=6).zip([99.0, 40.0, 70.0, 96.0, 70.0, 5.0]) {
            assert!(part.set_value(named(&format!("voice.op{operator}.output_level")), level));
        }
    }
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// What a plugin's first part is.
fn part(plugin: &Plugin) -> Part {
    let mut view = plugin.view().unwrap();
    view.look();
    view.seen().parts[0].clone()
}

/// Where the operators' nodes lie, from operator 1 on.
fn nodes(plugin: &Plugin) -> Vec<[f64; 4]> {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let (part, mut nodes) = (part(plugin), Vec::new());
    drop(drawn::Alone::new(&part, 1.0, |fields| {
        nodes = canvas::draw(
            fields.paint,
            places_of(SIZE, true).0,
            &part,
            Some(&terms),
            Marks::default(),
        )
        .nodes;
    }));
    nodes
}

/// The middle of an operator's node, and that of the wheel in it.
fn node(plugin: &Plugin, operator: usize) -> [f64; 2] {
    within(nodes(plugin)[operator - 1], [50.0, 50.0])
}

fn wheel(plugin: &Plugin, operator: usize) -> [f64; 2] {
    within(nodes(plugin)[operator - 1], [102.0, 12.0])
}

/// A cell of the table that is no value.
fn row(operator: u8) -> [f64; 2] {
    let [left, top, wide, _] = places_of(SIZE, true).1.unwrap();
    let column = table::columns(left, wide)
        .into_iter()
        .find(|own| own.0 == "Role")
        .unwrap();
    [column.1[0] + 8.0, 24.0f64.mul_add(f64::from(operator), top + 12.0)]
}

/// Whether an operator's panel lies at a place, its sections from the first on.
fn is_at(drawn: &mut Drawn, plugin: &Plugin, operator: usize, place: [f64; 4]) -> bool {
    drawn.go([1.0, 1.0]);
    drawn.has_of(&part(plugin), |fields| {
        let (places, part, terms) = (&mut *fields.places, fields.part, fields.terms);
        fields.paint.within(place, |paint| {
            let mut fields = Fields {
                paint,
                places,
                view: place,
                number: 0,
                part,
                selected: &EVERY[operator - 1..operator],
                terms,
                open: None,
                pull: None,
            };
            Inspector::default().panel(&mut fields, operator - 1, place[3] < 45.0);
        });
    })
}

/// Clicks so long after what was done before.
fn click_after(drawn: &mut Drawn, wait: u64, at: [f64; 2], keys: Modifiers) {
    drawn.press_after(Duration::from_millis(wait), at, keys);
    drawn.release(at);
}

fn double_click(drawn: &mut Drawn, at: [f64; 2]) {
    click_after(drawn, 1_000, at, NONE);
    click_after(drawn, 200, at, NONE);
}

fn values(plugin: &Plugin, name: &str) -> Vec<f64> {
    (1..=6)
        .map(|operator| plugin.value(own(operator, name)).unwrap())
        .collect()
}

/// Whether the inspector beside the graph has a title, which is an operator's behind its colour, or the patch's.
fn is_titled(drawn: &mut Drawn, title: &str) -> bool {
    let left = drawn.size[0] - if title == "Patch" { 326.0 } else { 306.0 };
    drawn.has(|paint| {
        let style = paint.style(Face::SansBold, 14.0);
        paint.words(style, [left, 80.0], title);
    })
}

#[test]
fn a_double_click_opens_the_panel_of_an_operator() {
    let (plugin, mut drawn) = editor();
    let (third, fourth) = (node(&plugin, 3), node(&plugin, 4));
    // None where the second click comes too late, on another one, or with a key held.
    for (at, wait, keys) in [(third, 600, NONE), (fourth, 200, NONE), (third, 200, SHIFT)] {
        click_after(&mut drawn, 1_000, third, NONE);
        click_after(&mut drawn, wait, at, keys);
        for operator in [3, 4] {
            assert!(!is_at(&mut drawn, &plugin, operator, FIRST), "{wait}");
        }
    }
    double_click(&mut drawn, third);
    assert!(is_at(&mut drawn, &plugin, 3, FIRST));
    // A third one is not the second of another two.
    click_after(&mut drawn, 100, within(FIRST, CLOSE), NONE);
    assert!(!is_at(&mut drawn, &plugin, 3, FIRST));
    click_after(&mut drawn, 100, row(3), NONE);
    assert!(!is_at(&mut drawn, &plugin, 3, FIRST));
    // The row does what the node does, together with that as well.
    click_after(&mut drawn, 100, row(3), NONE);
    assert!(is_at(&mut drawn, &plugin, 3, FIRST));
    assert_eq!(moved(&plugin), []);
}

/// Where the operators' nodes lie without the inspector beside them, from operator 1 on.
fn alone(plugin: &Plugin) -> Vec<[f64; 4]> {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let (part, mut nodes) = (part(plugin), Vec::new());
    drop(drawn::Alone::new(&part, 1.0, |fields| {
        let place = places_of(SIZE, false).0;
        nodes = canvas::draw(fields.paint, place, &part, Some(&terms), Marks::default()).nodes;
    }));
    nodes
}

#[test]
fn the_inspector_is_there_for_what_the_user_says() {
    let (plugin, mut drawn) = editor();
    let (alone, beside) = (alone(&plugin), nodes(&plugin));
    let [first, second] = [3, 4].map(|operator: usize| within(alone[operator - 1], [50.0, 50.0]));
    // What closes it, and what opens it again.
    let [close, open] = [[SIZE[0] - 26.0, 75.0], [SIZE[0] - 26.0, 79.0]];
    assert!(is_titled(&mut drawn, "Patch"));
    // As the setting changes it goes, and no click on an operator has it come.
    drawn.look.settings.docks.is_docked = false;
    drawn.show(0);
    assert!(!is_titled(&mut drawn, "Patch"));
    drawn.click(first);
    assert!(!is_titled(&mut drawn, "Operator 3"));
    // Nor does one on the names of the table's columns, by which all are selected.
    let [left, top, wide, _] = places_of(SIZE, false).1.unwrap();
    let column = table::columns(left, wide)[1].1[0];
    drawn.click([column + 8.0, top + 12.0]);
    assert!(!is_titled(&mut drawn, "Operator 3"));
    // Its own button does, and then it stays, also as another frame says the same.
    drawn.click(open);
    drawn.go([1.0, 1.0]);
    drawn.show(0);
    assert!(!is_titled(&mut drawn, "Patch"));
    drawn.click(within(beside[4], [50.0, 50.0]));
    assert!(is_titled(&mut drawn, "Operator 5"));
    drawn.click(close);
    assert!(!is_titled(&mut drawn, "Operator 5"));
    // An editor that opens so has none either, whose operators have a panel by a double click, or the inspector.
    let look = drawn.look.clone();
    let mut other = Drawn::new(&plugin, SIZE, 1.0);
    other.look = look;
    other.show(0);
    double_click(&mut other, first);
    assert!(is_at(&mut other, &plugin, 3, FIRST) && !is_titled(&mut other, "Operator 3"));
    other.click(within(FIRST, CLOSE));
    other.look.settings.docks.twice = Twice::Inspector;
    other.show(0);
    double_click(&mut other, second);
    assert!(is_titled(&mut other, "Operator 4"));
    for operator in [3, 4] {
        assert!(!is_at(&mut other, &plugin, operator, FIRST));
    }
    // Where it is there anyhow, that is all that a double click does.
    double_click(&mut other, within(beside[2], [50.0, 50.0]));
    assert!(is_titled(&mut other, "Operator 3") && !is_at(&mut other, &plugin, 3, FIRST));
    // The button in the node goes on opening the panel.
    other.click(wheel(&plugin, 3));
    assert!(is_at(&mut other, &plugin, 3, FIRST));
    // It comes as the setting does.
    drawn.look.settings.docks.is_docked = true;
    drawn.show(0);
    assert!(is_titled(&mut drawn, "Operator 5"));
    assert_eq!(moved(&plugin), []);
}

#[test]
fn a_wheel_opens_the_panel_of_its_operator_and_the_inspector_s_those_of_all_that_are_selected() {
    let (plugin, mut drawn) = editor();
    drawn.click(node(&plugin, 1));
    drawn.click(wheel(&plugin, 3));
    // Which leaves what is selected.
    assert!(is_at(&mut drawn, &plugin, 3, FIRST) && is_titled(&mut drawn, "Operator 1"));
    drawn.click(within(FIRST, CLOSE));
    drawn.click(node(&plugin, 5));
    for operator in [2, 4] {
        click_after(&mut drawn, 1_000, node(&plugin, operator), SHIFT);
    }
    drawn.click([1_144.0, 75.0]);
    // From the first operator on, the third below the first one, as there is room for two beside one another.
    assert!(is_at(&mut drawn, &plugin, 2, FIRST) && is_at(&mut drawn, &plugin, 4, SECOND));
    assert!(is_at(&mut drawn, &plugin, 5, [32.0, 85.0, 340.0, 383.0]));
    assert!(is_titled(&mut drawn, "Operators 2, 4, 5"));
    for (corner, operator) in [([32.0, 85.0], 5), ([356.0, 61.0], 4), ([8.0, 61.0], 2)] {
        drawn.click([corner[0] + CLOSE[0], corner[1] + CLOSE[1]]);
        assert!(!is_at(
            &mut drawn,
            &plugin,
            operator,
            [corner[0], corner[1], 340.0, 383.0]
        ));
    }
    // The patch has none of its own.
    drawn.click([780.0, 430.0]);
    let has_wheel = |drawn: &mut Drawn| drawn.has(|paint| paint.gear([1_144.0, 75.0], paint.theme.text));
    assert!(!has_wheel(&mut drawn));
    drawn.click(row(4));
    assert!(has_wheel(&mut drawn));
}

#[test]
fn each_node_has_its_wheel_where_the_graph_is_large_enough() {
    let (plugin, mut drawn) = editor();
    let has = |drawn: &mut Drawn, operator: usize, is_over: bool| {
        let middle = wheel(&plugin, operator);
        drawn.has(|paint| {
            let theme = paint.theme;
            paint.gear(middle, if is_over { theme.text } else { theme.text_secondary });
        })
    };
    for operator in 1..=6 {
        drawn.go(wheel(&plugin, operator));
        assert!(
            (1..=6).all(|other| has(&mut drawn, other, other == operator)),
            "{operator}"
        );
        // Which stays as it is while the pointer is over the rest of the node.
        drawn.go(node(&plugin, operator));
        assert!((1..=6).all(|other| has(&mut drawn, other, false)), "{operator}");
    }
    // In any window and for every algorithm a wheel lies in its node, beside the number: or nowhere, where that is small.
    let mut count = [0; 2];
    for number in 1..=32 {
        let mut own = part(&plugin);
        own.patch.voice.algorithm = Algorithm::new(number).unwrap();
        for size in [LEAST, SIZE, [900.0, 640.0], [1_000.0, 700.0]] {
            let mut nodes = Vec::new();
            drop(drawn::Alone::new(&own, 1.0, |fields| {
                nodes = canvas::draw(
                    fields.paint,
                    places_of(size, true).0,
                    &own,
                    fields.terms,
                    Marks::default(),
                )
                .nodes;
            }));
            for node @ [left, top, wide, high] in nodes {
                let zoom = wide / 112.0;
                let place = canvas::gear_of(node);
                assert_eq!(place.is_some(), zoom >= 0.75, "{number}: {zoom}");
                count[usize::from(place.is_some())] += 1;
                if let Some([x, y, across, down]) = place {
                    assert!(x > 40.0f64.mul_add(zoom, left) && x + across <= left + wide + 1e-9);
                    assert!(y >= top && y + down < 0.6f64.mul_add(high, top));
                }
            }
        }
    }
    assert!(count[0] >= 6 && count[1] > 500, "{count:?}");
}

#[test]
fn a_node_that_is_small_has_no_wheel() {
    let (plugin, _) = editor();
    // Algorithm 32 has six carriers side by side.
    let mut state = State::new();
    let own = &mut state.parts_mut()[0];
    own.clone_from(&part(&plugin));
    own.patch.voice.algorithm = Algorithm::new(32).unwrap();
    let own = own.clone();
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, LEAST, 1.0);
    drawn.show(0);
    let mut nodes = Vec::new();
    drop(drawn::Alone::new(&own, 1.0, |fields| {
        nodes = canvas::draw(
            fields.paint,
            places_of(LEAST, true).0,
            &own,
            fields.terms,
            Marks::default(),
        )
        .nodes;
    }));
    let [left, top, wide, _] = nodes[2];
    let zoom = wide / 112.0;
    assert!(zoom < 0.75, "{zoom}");
    let there = [102.0f64.mul_add(zoom, left), 12.0f64.mul_add(zoom, top)];
    drawn.click(there);
    assert!(is_titled(&mut drawn, "Operator 3"));
    let zoomed = |paint: &mut Paint<'_>| {
        let at = there.map(|side| side / zoom);
        let colour = paint.theme.text_secondary;
        paint.on(Grid(paint.grid.0 * zoom)).gear(at, colour);
    };
    assert!(!drawn.has(zoomed));
    let place = [8.0, 61.0, 340.0, places_of(LEAST, true).0[3] - 16.0];
    assert!(!is_there(&mut drawn, &plugin, 3, place));
    click_after(&mut drawn, 200, there, NONE);
    assert!(is_there(&mut drawn, &plugin, 3, place));
}

#[test]
fn a_panel_is_for_its_own_operator_alone() {
    let (plugin, mut drawn) = editor();
    double_click(&mut drawn, node(&plugin, 3));
    drawn.click(row(2));
    click_after(&mut drawn, 1_000, row(3), SHIFT);
    assert!(is_titled(&mut drawn, "Operators 2, 3"));
    // Its field says what operator 3 has, though the inspector's has a dash.
    assert!(is_at(&mut drawn, &plugin, 3, FIRST));
    let output = within(FIRST, OUTPUT);
    drawn.go(output);
    drawn.turn(output, 2.0);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 72.0, 96.0, 70.0, 5.0]);
    drawn.press(output, NONE);
    drawn.go([output[0], output[1] - 13.0]);
    drawn.release([1.0, 1.0]);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 77.0, 96.0, 70.0, 5.0]);
    assert_eq!(moved(&plugin), [own(3, "output_level")]);
    // So does the popover that it opens, which stands at its right, as there is no room at its left.
    drawn.click(output);
    let top_of = |drawn: &mut Drawn, left: f64, name: &str| {
        let mut tops = (0..400u16).map(|n| f64::from(n).mul_add(0.5, 53.0));
        tops.find(|top| {
            drawn.has(|paint| {
                let label = paint.label();
                paint.cut(label, [left + 18.0, top + 25.0, 310.0], name);
            })
        })
    };
    assert_eq!(top_of(&mut drawn, 358.0, "OP3 OUTPUT LEVEL +1"), None);
    let top = top_of(&mut drawn, 358.0, "OP3 OUTPUT LEVEL").unwrap();
    // Its slider, and its button for a step on.
    drawn.click([358.0 + 18.0 + 155.0, top + 106.0]);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 50.0, 96.0, 70.0, 5.0]);
    drawn.click([358.0 + 311.0, top + 170.0]);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 51.0, 96.0, 70.0, 5.0]);
    drawn.key(Key::Up, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 52.0, 96.0, 70.0, 5.0]);
    drawn.key(Key::Home, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 0.0, 96.0, 70.0, 5.0]);
    drawn.key(Key::Escape, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 40.0, 77.0, 96.0, 70.0, 5.0]);
    // Which the inspector's is not, and as much higher as that lies above the panel.
    drawn.click([950.0, 245.0]);
    assert_eq!(
        top_of(&mut drawn, 504.0, "OP3 OUTPUT LEVEL +1"),
        Some(top - FIRST[1] + 53.0)
    );
    drawn.key(Key::Down, NONE);
    drawn.key(Key::Enter, NONE);
    assert_eq!(values(&plugin, "output_level"), [99.0, 39.0, 76.0, 96.0, 70.0, 5.0]);
    drawn.press(within(FIRST, FINE), NONE);
    drawn.go(within(FIRST, [FINE[0], FINE[1] - 9.0]));
    drawn.release([1.0, 1.0]);
    assert_eq!(values(&plugin, "fine"), [0.0, 0.0, 3.0, 0.0, 0.0, 0.0]);
    // Its popover stays that of the one operator, whatever the wheel turns meanwhile elsewhere.
    drawn.click(within(FIRST, FINE));
    drawn.go([866.0, 100.0]);
    drawn.turn([866.0, 100.0], -1.0);
    drawn.key(Key::Up, NONE);
    drawn.key(Key::Enter, NONE);
    assert_eq!(values(&plugin, "fine"), [0.0, 0.0, 4.0, 0.0, 0.0, 0.0]);
    // A button that is pressed in it is let go in it, not on the inspector's, which is the same.
    let fixed = [300.0, 61.0];
    drawn.turn([866.0, 100.0], 9.0);
    drawn.press(within(FIRST, fixed), NONE);
    drawn.release([1_160.0, 114.0]);
    assert_eq!(values(&plugin, "mode"), [0.0; 6]);
    drawn.click(within(FIRST, fixed));
    assert_eq!(values(&plugin, "mode"), [0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
}

/// The pixels of a square about the middle of something that is drawn, so many for each logical one.
fn picture_of(scale: f64, draw: impl Fn(&mut Paint<'_>, [f64; 2])) -> Vec<Vec<u32>> {
    let part = Part::initial(true);
    let own = drawn::Alone::new(&part, scale, |fields| draw(fields.paint, [20.0, 20.0]));
    let picture = own.picture([40.0, 40.0]);
    let side = drawn::pixels(40.0 * scale);
    let at = |n: u32| (f64::from(n) + 0.5) / scale;
    (0..side)
        .map(|y| (0..side).map(|x| picture.at([at(x), at(y)])).collect())
        .collect()
}

/// What of it is not empty, from its first row and column on.
fn trimmed(rows: &[Vec<u32>]) -> Vec<Vec<u32>> {
    let empty = rows[0][0];
    let is_full = |row: &Vec<u32>| row.iter().any(|pixel| *pixel != empty);
    let [top, bottom] = [rows.iter().position(is_full), rows.iter().rposition(is_full)].map(Option::unwrap);
    let is_there = |x: &usize| rows.iter().any(|row| row[*x] != empty);
    let columns: Vec<usize> = (0..rows[0].len()).filter(is_there).collect();
    let (left, right) = (columns[0], *columns.last().unwrap());
    rows[top..=bottom]
        .iter()
        .map(|row| row[left..=right].to_vec())
        .collect()
}

#[test]
fn a_wheel_is_the_same_from_every_side() {
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
        let own = trimmed(&picture_of(scale, |paint, at| paint.gear(at, paint.theme.text)));
        let side = own.len();
        assert!(side >= 11 && own.iter().all(|row| row.len() == side), "{scale}");
        // Hollow in the middle but for its ring, with a tooth on every side apart from that.
        for y in 0..side {
            for x in 0..side {
                let same = [own[y][side - 1 - x], own[side - 1 - y][x], own[x][y]];
                assert_eq!(same, [own[y][x]; 3], "{scale}: {x} {y}");
            }
        }
        let empty = own[0][0];
        let middle: Vec<bool> = own[side / 2].iter().map(|pixel| *pixel != empty).collect();
        let changes = middle.windows(2).filter(|two| two[0] != two[1]).count();
        assert_eq!(
            (middle[0], middle[side / 2], changes),
            (true, false, 6),
            "{scale}: {middle:?}"
        );
    }
}

#[test]
fn what_folds_a_panel_points_up_and_what_unfolds_it_down() {
    // Which row has the angle's tip, the one that has the fewest pixels.
    let tip = |to: f64| {
        let own = trimmed(&picture_of(2.0, |paint, at| {
            paint.chevron_down(at, to, paint.theme.text);
        }));
        let empty = picture_of(2.0, |_, _| ())[0][0];
        let across = |row: &Vec<u32>| {
            let there = |pixel: &u32| *pixel != empty;
            row.iter().rposition(there).unwrap() - row.iter().position(there).unwrap()
        };
        across(&own[0]) < across(own.last().unwrap())
    };
    assert_eq!([tip(-1.0), tip(1.0)], [true, false]);
    let (plugin, mut drawn) = editor();
    double_click(&mut drawn, node(&plugin, 3));
    let points = |drawn: &mut Drawn, to: f64| {
        drawn.go([1.0, 1.0]);
        drawn.has(|paint| paint.chevron_down(within(FIRST, FOLD), to, paint.theme.text))
    };
    assert_eq!([-1.0, 1.0].map(|to| points(&mut drawn, to)), [true, false]);
    drawn.click(within(FIRST, FOLD));
    assert_eq!([-1.0, 1.0].map(|to| points(&mut drawn, to)), [false, true]);
}

#[test]
fn what_an_operator_does_leaves_its_wheel_free() {
    let mut count = 0;
    for (coarse, fine, mode) in [
        (31.0, 99.0, 0.0),
        (2.0, 0.0, 1.0),
        (3.0, 99.0, 1.0),
        (0.0, 0.0, 1.0),
        (1.0, 37.5, 1.0),
    ] {
        let (mut own, plugin) = (Part::initial(true), editor().0);
        own.patch.voice.algorithm = Algorithm::new(18).unwrap();
        for (name, value) in [("coarse", coarse), ("fine", fine), ("mode", mode)] {
            assert!(own.set_value(named(&format!("voice.op3.{name}")), value));
        }
        let [left, top, wide, high] = nodes(&plugin)[2];
        let shapes = drawn::Alone::new(&own, 1.0, |fields| {
            canvas::draw(
                fields.paint,
                places_of(SIZE, true).0,
                &own,
                fields.terms,
                Marks::default(),
            );
        });
        // Those in the upper half of its node, but for that itself.
        let bounds = shapes.shapes.iter().map(Shape::bounds);
        let bounds = bounds.map(|own| [own.left, own.top, own.right, own.bottom].map(f64::from));
        let within = bounds.filter(|own| {
            own[0] > left + 30.0
                && own[1] > top + 1.0
                && own[2] < left + wide - 1.0
                && own[3] < 0.5f64.mul_add(high, top)
        });
        for own in within {
            count += 1;
            let is_wheel = own[0] >= left + 95.0 && own[3] <= top + 20.0;
            assert!(
                is_wheel || own[2] <= left + 97.0,
                "{coarse} {fine} {mode}: {own:?} of {left}"
            );
        }
    }
    assert!(count > 50);
}

#[test]
fn a_point_of_its_plot_goes_by_its_own_axes() {
    let mut patch = Part::initial(true);
    patch.patch.voice.algorithm = Algorithm::new(18).unwrap();
    for (name, value) in [
        ("output_level", 99.0),
        ("eg.level.2", 80.0),
        ("eg.rate.2", 40.0),
        ("eg.level.3", 40.0),
        ("eg.rate.3", 30.0),
    ] {
        assert!(patch.set_value(named(&format!("voice.op3.{name}")), value));
    }
    let mut found = Vec::new();
    // Taken along by as much in the inspector and in a panel, beside which the inspector has the same plot.
    for corner in [[860.0, 53.0], [8.0, 61.0]] {
        let mut state = State::new();
        state.parts_mut()[0].clone_from(&patch);
        let plugin = Plugin::new();
        plugin.load(state::write(&state).as_bytes()).unwrap();
        let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
        drawn.show(0);
        double_click(&mut drawn, node(&plugin, 3));
        let every = points(&patch, false);
        let end = drawn::end_of(&every);
        let [time, level] = every[1];
        let at = [
            (time / end).sqrt().mul_add(296.0, corner[0] + 22.0),
            (level / -96.0).mul_add(87.0, corner[1] + 262.0),
        ];
        drawn.press(at, NONE);
        drawn.go([at[0] - 23.0, at[1] + 21.0]);
        // The point is where the pointer is, as near as whole steps come to that.
        let picture = drawn.picture();
        let near = (-4..=4).flat_map(|x| (-4..=4).map(move |y| [x, y].map(f64::from)));
        let mut near = near.map(|[x, y]| picture.at([at[0] - 21.0 + x, at[1] + 19.0 + y]));
        assert!(
            near.any(|pixel| is_like(pixel, codes(|theme| [theme.text])[0])),
            "{corner:?}"
        );
        // Both plots stay where they are, each with its curve.
        for corner in [[860.0, 53.0], [8.0, 61.0]] {
            let row = |y: u8| (0..296u16).map(move |x| [f64::from(x), f64::from(y)]);
            let every = (0..87u8).flat_map(row);
            let is_there = |[x, y]: &[f64; 2]| {
                is_like(
                    picture.at([corner[0] + 22.0 + x, corner[1] + 262.0 + y]),
                    codes(|theme| [theme.operators[2]])[0],
                )
            };
            assert!(every.filter(is_there).count() > 200, "{corner:?}");
        }
        drawn.release([1.0, 1.0]);
        found.push(["eg.level.2", "eg.rate.2"].map(|name| plugin.value(own(3, name)).unwrap()));
    }
    assert!(found[0][0] < 78.0 && found[0][1] > 42.0, "{found:?}");
    assert_eq!(found[0], found[1]);
}

#[test]
fn a_panel_goes_where_its_head_is_taken() {
    let (plugin, mut drawn) = editor();
    double_click(&mut drawn, node(&plugin, 3));
    let head = within(FIRST, HEAD);
    drawn.press(head, NONE);
    drawn.go([head[0] + 103.0, head[1]]);
    let moved_by = |across: f64, down: f64| [FIRST[0] + across, FIRST[1] + down, FIRST[2], FIRST[3]];
    assert!(is_there(&mut drawn, &plugin, 3, moved_by(100.0, 0.0)));
    drawn.go([head[0] + 203.0, head[1] + 60.0]);
    assert!(is_there(&mut drawn, &plugin, 3, moved_by(200.0, 60.0)));
    // Never beyond the window, nor over the header; and back with the pointer, from where that has left the edge.
    drawn.go([head[0] + 5_003.0, head[1] - 900.0]);
    assert!(is_there(&mut drawn, &plugin, 3, [860.0, 53.0, 340.0, 383.0]));
    drawn.go([head[0] + 903.0, head[1] + 900.0]);
    assert!(is_there(&mut drawn, &plugin, 3, [860.0, 377.0, 340.0, 383.0]));
    drawn.go([head[0] + 303.0, head[1] + 40.0]);
    assert!(is_there(&mut drawn, &plugin, 3, moved_by(300.0, 40.0)));
    drawn.go([head[0] - 900.0, head[1] + 40.0]);
    drawn.release([1.0, 1.0]);
    let there = [0.0, 101.0, 340.0, 383.0];
    assert!(is_at(&mut drawn, &plugin, 3, there));
    // The next time from where it is seen.
    let head = within(there, HEAD);
    drawn.press(head, NONE);
    drawn.go([head[0] + 13.0, head[1]]);
    drawn.release([1.0, 1.0]);
    assert!(is_at(&mut drawn, &plugin, 3, [10.0, 101.0, 340.0, 383.0]));
    // Taken beyond an edge it lies there, also once the window has more room; and where that has less, only for as long.
    let head = within([10.0, 101.0, 0.0, 0.0], HEAD);
    drawn.press(head, NONE);
    drawn.go([head[0] + 5_003.0, head[1]]);
    drawn.release([1.0, 1.0]);
    let there = [860.0, 101.0, 340.0, 383.0];
    for (size, place) in [
        (SIZE, there),
        ([1_400.0, 900.0], there),
        ([1_000.0, 900.0], [660.0, 101.0, 340.0, 383.0]),
        ([1_000.0, 460.0], [660.0, 77.0, 340.0, 383.0]),
        (SIZE, there),
    ] {
        drawn.size = size;
        assert!(is_there(&mut drawn, &plugin, 3, place), "{size:?}");
    }
}

/// The same as [`is_at`] while the pointer holds its head.
fn is_there(drawn: &mut Drawn, plugin: &Plugin, operator: usize, place: [f64; 4]) -> bool {
    drawn.has_of(&part(plugin), |fields| {
        let own = [place[0] + 14.0, place[1] + 17.0, 10.0, 10.0];
        let hue = fields.paint.theme.operators[operator - 1];
        fields.paint.boxed(own, hue, hue);
        let (panel, edge) = (fields.paint.theme.panel, fields.paint.theme.edge);
        fields.paint.boxed(place, panel, edge);
    })
}

#[test]
fn a_panel_has_as_much_to_show_as_its_lower_edge_is_taken() {
    let (plugin, mut drawn) = editor();
    double_click(&mut drawn, node(&plugin, 3));
    let whole = Inspector::height(2, &part(&plugin));
    assert!(whole > 700.0);
    let at = |high: f64| [FIRST[0], FIRST[1], FIRST[2], high];
    let foot = [170.0, FIRST[1] + FIRST[3] - 3.0];
    drawn.press(foot, NONE);
    drawn.go([170.0, foot[1] + 103.0]);
    assert!(is_there(&mut drawn, &plugin, 3, at(FIRST[3] + 100.0)));
    // No further than the window goes, and at the least something below the head.
    drawn.go([170.0, foot[1] + 5_000.0]);
    assert!(is_there(&mut drawn, &plugin, 3, at(SIZE[1] - FIRST[1])));
    drawn.go([170.0, 10.0]);
    assert!(is_there(&mut drawn, &plugin, 3, at(104.0)));
    drawn.go([170.0, foot[1] - 80.0]);
    drawn.release([1.0, 1.0]);
    assert!(is_at(&mut drawn, &plugin, 3, at(FIRST[3] - 83.0)));
    // Where the window has room for all of it, no more than that.
    drawn.size = [1_200.0, 1_500.0];
    drawn.show(0);
    let foot = [170.0, FIRST[1] + FIRST[3] - 86.0];
    drawn.press(foot, NONE);
    drawn.go([170.0, 1_450.0]);
    drawn.release([1.0, 1.0]);
    assert!(is_at(&mut drawn, &plugin, 3, at(whole)));
    // Of which a wheel then has nothing more to show, and as soon as it is any lower it has.
    let ground = within(FIRST, GROUND);
    drawn.go(ground);
    drawn.turn(ground, -2.0);
    assert!(is_at(&mut drawn, &plugin, 3, at(whole)));
    let foot = [170.0, FIRST[1] + whole - 3.0];
    drawn.press(foot, NONE);
    drawn.go([170.0, foot[1] - 8.0]);
    drawn.release([1.0, 1.0]);
    assert!(is_at(&mut drawn, &plugin, 3, at(whole - 5.0)));
    drawn.go(ground);
    drawn.turn(ground, -2.0);
    assert!(!is_at(&mut drawn, &plugin, 3, at(whole - 5.0)));
}

#[test]
fn a_panel_is_folded_and_closed_and_comes_back_to_where_it_was() {
    let (plugin, mut drawn) = editor();
    double_click(&mut drawn, node(&plugin, 3));
    let head = within(FIRST, HEAD);
    drawn.press(head, NONE);
    drawn.go([head[0] + 53.0, head[1] + 20.0]);
    drawn.release([1.0, 1.0]);
    let there = {
        let length = 53f64.hypot(20.0);
        let [across, down] = [53.0, 20.0].map(|way: f64| way - way * 3.0 / length);
        [FIRST[0] + across, FIRST[1] + down, FIRST[2], FIRST[3]]
    };
    let folded = [there[0], there[1], there[2], 44.0];
    assert!(is_at(&mut drawn, &plugin, 3, there));
    drawn.click(within(there, FOLD));
    assert!(is_at(&mut drawn, &plugin, 3, folded) && !is_at(&mut drawn, &plugin, 3, there));
    // The whole of its head takes it along.
    let lower = within(there, [120.0, 41.0]);
    drawn.press(lower, NONE);
    drawn.go([lower[0], lower[1] + 33.0]);
    drawn.release([1.0, 1.0]);
    assert!(is_at(
        &mut drawn,
        &plugin,
        3,
        [there[0], there[1] + 30.0, there[2], 44.0]
    ));
    let lower = [lower[0], lower[1] + 30.0];
    drawn.press(lower, NONE);
    drawn.go([lower[0], lower[1] - 33.0]);
    drawn.release([1.0, 1.0]);
    assert!(is_at(&mut drawn, &plugin, 3, folded));
    // What it had below its head is the graph's again.
    let below = within(there, [90.0, 200.0]);
    drawn.go(below);
    drawn.turn(below, 1.0);
    assert_eq!(moved(&plugin), []);
    drawn.click(within(there, FOLD));
    assert!(is_at(&mut drawn, &plugin, 3, there));
    drawn.click(within(there, FOLD));
    drawn.click(within(there, CLOSE));
    assert!(!is_at(&mut drawn, &plugin, 3, folded) && !is_at(&mut drawn, &plugin, 3, there));
    // Opened again it has all of it.
    double_click(&mut drawn, row(3));
    assert!(is_at(&mut drawn, &plugin, 3, there));
    // One that is folded and opened again as well.
    drawn.click(within(there, FOLD));
    double_click(&mut drawn, row(3));
    assert!(is_at(&mut drawn, &plugin, 3, there));
}

#[test]
fn the_one_that_is_touched_lies_above_the_others() {
    let (plugin, mut drawn) = editor();
    for operator in [2, 4] {
        double_click(&mut drawn, row(operator));
    }
    // Operator 4's half over operator 2's.
    let head = within(SECOND, HEAD);
    drawn.press(head, NONE);
    drawn.go([head[0] - 203.0, head[1]]);
    drawn.release([1.0, 1.0]);
    let there = [SECOND[0] - 200.0, SECOND[1], SECOND[2], SECOND[3]];
    assert!(is_at(&mut drawn, &plugin, 4, there));
    let turned = |drawn: &mut Drawn, at: [f64; 2]| {
        drawn.go(at);
        drawn.turn(at, -1.0);
        drawn.rest();
        moved(&plugin)
    };
    // A place at which both have their output level.
    let both = within(there, [30.0, 192.0]);
    assert_eq!(turned(&mut drawn, both), [own(4, "output_level")]);
    // A wheel leaves them as they lie, and a click has the lower one above.
    assert_eq!(
        turned(&mut drawn, within(FIRST, [20.0, 192.0])),
        [own(2, "output_level")]
    );
    assert_eq!(turned(&mut drawn, both), [own(4, "output_level")]);
    drawn.click(within(FIRST, GROUND));
    assert_eq!(turned(&mut drawn, both), [own(2, "output_level")]);
    // So does a drag, and what is opened.
    drawn.press(within(there, [260.0, 192.0]), NONE);
    drawn.go(within(there, [260.0, 170.0]));
    drawn.release([1.0, 1.0]);
    assert_eq!(moved(&plugin), [own(4, "output_level")]);
    assert_eq!(turned(&mut drawn, both), [own(4, "output_level")]);
    double_click(&mut drawn, row(2));
    assert_eq!(turned(&mut drawn, both), [own(2, "output_level")]);
}

#[test]
fn a_wheel_and_the_bar_move_the_sections_of_the_panel_in_which_they_are() {
    let (plugin, mut drawn) = editor();
    double_click(&mut drawn, node(&plugin, 3));
    let at_first = |drawn: &mut Drawn| (is_at(drawn, &plugin, 3, FIRST), is_beside(drawn, &plugin));
    assert_eq!(at_first(&mut drawn), (true, true));
    for place in [GROUND, HEAD, [200.0, 330.0]] {
        drawn.go(within(FIRST, place));
        drawn.turn(within(FIRST, place), -2.0);
        assert_eq!(at_first(&mut drawn), (false, true), "{place:?}");
        drawn.go(within(FIRST, GROUND));
        drawn.turn(within(FIRST, GROUND), 2.0);
        assert_eq!(at_first(&mut drawn), (true, true), "{place:?}");
    }
    let bar = within(FIRST, [335.0, 100.0]);
    drawn.press(bar, NONE);
    drawn.go([bar[0], bar[1] + 40.0]);
    drawn.release([1.0, 1.0]);
    assert_eq!(at_first(&mut drawn), (false, true));
    drawn.go([866.0, 100.0]);
    drawn.turn([866.0, 100.0], -2.0);
    assert_eq!(at_first(&mut drawn), (false, false));
    assert_eq!(moved(&plugin), []);
}

/// Whether the inspector beside the graph has operator 3's sections from the first on.
fn is_beside(drawn: &mut Drawn, plugin: &Plugin) -> bool {
    drawn.has_of(&part(plugin), |fields| {
        let view = [860.0, 53.0, 340.0, 567.0];
        let (places, part, terms) = (&mut *fields.places, fields.part, fields.terms);
        fields.paint.within(view, |paint| {
            Inspector::default().draw(&mut Fields {
                paint,
                places,
                view,
                number: 0,
                part,
                selected: &EVERY[2..3],
                terms,
                open: None,
                pull: None,
            });
        });
    })
}

#[test]
fn each_part_has_panels_of_its_own() {
    let (plugin, mut drawn) = editor();
    let parts = [[170.0, 25.0], [197.0, 25.0]];
    double_click(&mut drawn, row(3));
    drawn.click(parts[1]);
    assert!(!is_at(&mut drawn, &plugin, 3, FIRST));
    double_click(&mut drawn, row(5));
    drawn.go(within(FIRST, OUTPUT));
    drawn.turn(within(FIRST, OUTPUT), 1.0);
    drawn.rest();
    let second = Parameter::Part(1, named("voice.op5.output_level"));
    assert_eq!(moved(&plugin), [second]);
    drawn.click(parts[0]);
    assert!(is_at(&mut drawn, &plugin, 3, FIRST) && !is_at(&mut drawn, &plugin, 5, FIRST));
}

#[test]
fn panels_lie_beside_one_another_and_within_their_room() {
    let mut n = 0u64;
    let mut draw = || {
        n += 1;
        f64::from(u32::try_from(random::value(11, n) >> 32).unwrap()) / 4_294_967_296.0
    };
    for _ in 0..2_000 {
        let size = [LEAST[0] + 2_000.0 * draw(), LEAST[1] + 1_500.0 * draw()];
        let (graph, room) = (places_of(size, draw() < 0.5).0, [0.0, 53.0, size[0], size[1] - 53.0]);
        let whole = 150.0 + 900.0 * draw();
        let mut panels = Panels::default();
        for operator in 0..6 {
            panels.open(0, operator, graph);
        }
        // Another part's are not in the way.
        panels.open(1, 0, graph);
        let first = panels.of(1, 0).unwrap().place(room, whole);
        assert_eq!([first[0], first[1]], [8.0, 61.0]);
        let places: Vec<[f64; 4]> = panels.of_part(0).map(|panel| panel.place(room, whole)).collect();
        assert_eq!(places.len(), 6);
        let beside = ((graph[2] - 8.0) / 348.0).floor();
        for (n, place) in (0..6u8).map(f64::from).zip(&places) {
            let is_near = |other: &&[f64; 4]| (place[0] - other[0]).hypot(place[1] - other[1]) < 20.0;
            assert_eq!(places.iter().filter(is_near).count(), 1, "{places:?}");
            if n < beside {
                assert_eq!([place[0], place[1]], [8.0 + 348.0 * n, 61.0]);
                assert!(place[0] + place[2] <= graph[2] && place[1] + place[3] <= graph[1] + graph[3]);
            }
        }
        // Wherever it is taken, and however high, it lies in its room, and as near as it can to where it was to be.
        for _ in 0..4 {
            let to = [0, 1].map(|n| (3.0 * draw() - 1.0) * size[n]);
            let high = 2_000.0 * draw() - 500.0;
            let panel = panels.of(0, 3).unwrap();
            panel.go_to(to);
            panel.stretch(high);
            let [left, top, wide, own] = panel.place(room, whole);
            assert_eq!(
                [wide, own],
                [340.0, high.at_least(104.0).at_most(whole).at_most(room[3])]
            );
            let held = |at: f64, from: f64, room: f64| at.at_least(from).at_most(from + room);
            assert_eq!(
                [left, top],
                [held(to[0], 0.0, size[0] - wide), held(to[1], 53.0, room[3] - own)]
            );
        }
    }
}

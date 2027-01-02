// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The table of the operators (docs/UI.md §4.4): what each of its cells has, what the pointer does there, and what is left
//! of it where there is little room.

mod drawn;

use drawn::{Alone, Drawn, codes, courses, end_of, is_like, moved, points};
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
use keptone_render::scene::{Rect, Shape};
use keptone_ui::meaning::{Quantity, Terms};
use keptone_ui::overview::{LEAST, SIZE, places_of};
use keptone_ui::paint::Style;
use keptone_ui::plot::Axis;
use keptone_ui::scroll::Scroll;
use keptone_ui::table;
use keptone_ui::text::Face;
use keptone_ui::theme::Theme;
use keptone_ui::words::Language;

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// An operator's, from 0 on.
fn own(operator: usize, name: &str) -> PartParameter {
    named(&format!("voice.op{}.{name}", operator + 1))
}

/// Numbers from 0 to 1, always the same.
fn draws() -> impl FnMut() -> f64 {
    let mut count = 0;
    move || {
        count += 1;
        f64::from(u32::try_from(random::value(0x0074_6162_6c65, count) >> 32).unwrap()) / f64::from(u32::MAX)
    }
}

/// A part whose operators have any values.
fn drawn_part(draw: &mut impl FnMut() -> f64) -> Part {
    let mut part = Part::initial(true);
    let algorithm = u8::try_from(1 + drawn::pixels((31.99 * draw()).floor())).unwrap();
    part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
    for operator in 0..6 {
        for (name, most) in [
            ("coarse", 31.0),
            ("fine", 99.0),
            ("output_level", 99.0),
            ("mode", 1.0),
            ("on", 1.0),
            ("eg.rate.2", 99.0),
            ("eg.level.2", 99.0),
            ("eg.level.3", 99.0),
        ] {
            assert!(part.set_value(own(operator, name), (most * draw()).round()));
        }
    }
    part
}

/// A plugin with a part, and an editor of a size that shows it.
fn editor(part: &Part, size: [f64; 2]) -> (Plugin, Drawn) {
    let mut state = State::new();
    state.parts_mut()[0].clone_from(part);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, size, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// Where a column lies in a window as it opens, and how far down an operator's row begins.
fn column(name: &str) -> [f64; 2] {
    let [left, _, wide, _] = places_of(SIZE, true).1.unwrap();
    let columns = table::columns(left, wide);
    columns.into_iter().find(|own| own.0 == name).unwrap().1
}
fn row(operator: usize) -> f64 {
    let [_, top, ..] = places_of(SIZE, true).1.unwrap();
    24.0f64.mul_add(f64::from(u8::try_from(operator + 1).unwrap()), top)
}

#[test]
fn a_role_says_whom_an_operator_modulates_and_whether_it_is_heard() {
    let roles = |algorithm: u8| {
        let mut part = Part::initial(true);
        part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
        [0, 1, 2, 3, 4, 5].map(|operator| table::role(operator, &part.patch.graph()))
    };
    let modulates = |others: &str| format!("M\u{2192}{others}");
    let one = || modulates("1");
    assert_eq!(
        roles(18),
        ["C".into(), one(), one(), one(), modulates("4"), modulates("5")]
    );
    assert_eq!(
        roles(5),
        [
            "C".into(),
            one(),
            "C".into(),
            modulates("3"),
            "C".into(),
            modulates("5")
        ]
    );
    let heard = || "C".to_owned();
    assert_eq!(
        roles(22),
        [heard(), one(), heard(), heard(), heard(), modulates("3,4,5")]
    );
    assert_eq!(roles(32), [(); 6].map(|()| heard()));
}

#[test]
fn every_cell_has_what_its_column_says() {
    let (mut draw, theme) = (draws(), Theme::membrane());
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    for _ in 0..12 {
        let part = drawn_part(&mut draw);
        let (_, mut drawn) = editor(&part, SIZE);
        for operator in 0..6 {
            let voice = &part.patch.voice.operators[operator];
            let [frequency, level] = keptone_ui::canvas::words(operator, &part, &terms, Language::English);
            let number = |name: &str| part.value(own(operator, name)).unwrap().to_string();
            let words = [
                ("Role", table::role(operator, &part.patch.graph())),
                ("Coarse", number("coarse")),
                ("Fine", number("fine")),
                ("Frequency", frequency),
                (
                    "Hz @ A4",
                    Quantity::Frequency(operator).text(&part, &terms, Language::English),
                ),
                ("Level", number("output_level")),
                ("dB / index", level),
            ];
            for (name, words) in words {
                let ([left, wide], line) = (column(name), row(operator) + 16.0);
                let is_there = drawn.has(|paint| {
                    let mono = if voice.on {
                        paint.style(Face::Mono, 12.0)
                    } else {
                        paint.beside(Face::Mono, 12.0)
                    };
                    paint.cut(mono, [left, line, wide], &words);
                });
                assert!(is_there, "{name} of {operator}: {words}");
            }
            let is_there = drawn.has(|paint| {
                let colour = if voice.on {
                    theme.operators[operator]
                } else {
                    theme.text_secondary
                };
                let style = Style {
                    colour,
                    ..paint.style(Face::SansBold, 13.0)
                };
                paint.words(
                    style,
                    [column("Op")[0] + 2.0, row(operator) + 16.0],
                    &(operator + 1).to_string(),
                );
                let lamp = [column("On")[0] + 8.0, row(operator) + 12.0];
                // One that is off is a ring.
                if !voice.on {
                    paint.disc(lamp, 6.0, theme.edge);
                }
                paint.disc(lamp, 4.5, if voice.on { theme.accent } else { theme.panel });
            });
            assert!(is_there, "{operator}");
        }
    }
}

#[test]
fn an_envelope_s_cell_has_its_curve() {
    let mut draw = draws();
    for axis in [Axis::Root, Axis::Linear].into_iter().cycle().take(8) {
        let mut part = drawn_part(&mut draw);
        assert!(part.set_value(named("voice.op3.on"), 1.0) && part.set_value(named("voice.op3.output_level"), 99.0));
        let (_, mut drawn) = editor(&part, SIZE);
        drawn.look.settings.times.axis = axis;
        let picture = drawn.picture();
        let ([held, released], end) = (courses(&part, false, 69.0), end_of(&points(&part, false)));
        let ([left, wide], top) = (column("Envelope"), row(2) + 5.0);
        for n in 1..60u8 {
            let share = f64::from(n) / 60.0;
            let time = end * share * if axis == Axis::Root { share } else { 1.0 };
            let level = if time < 1.0 { &held } else { &released }.at(time);
            let at = [
                share.mul_add(wide, left),
                (level.at_least(-96.0) / -96.0).mul_add(14.0, top),
            ];
            // A steep one passes between two of these places.
            let near = [-1.0, 0.0, 1.0]
                .map(|across| is_like(picture.at([at[0] + across, at[1]]), codes(|theme| [theme.accent])[0]));
            assert!(near.contains(&true), "{time} {level}: {at:?}");
        }
    }
}

/// Which value a wheel moves at a place, if it does one.
fn turned(drawn: &mut Drawn, plugin: &Plugin, at: [f64; 2]) -> Option<Parameter> {
    drawn.go(at);
    drawn.turn(at, 1.0);
    drawn.turn(at, -1.0);
    drawn.rest();
    let moved = moved(plugin);
    assert!(moved.len() < 2);
    moved.first().copied()
}

#[test]
fn the_pointer_finds_each_value_in_its_cell_and_nothing_else() {
    let mut part = Part::initial(true);
    for operator in 0..6 {
        for name in ["coarse", "fine", "output_level"] {
            assert!(part.set_value(own(operator, name), 20.0));
        }
    }
    let (plugin, mut drawn) = editor(&part, SIZE);
    for operator in 0..6 {
        for x in (2..860u16).step_by(9).map(f64::from) {
            let is_in = |name: &str| {
                let [left, wide] = column(name);
                x >= left - 6.0 && x < left + wide
            };
            let cells = [("Coarse", "coarse"), ("Fine", "fine"), ("Level", "output_level")];
            let expected = cells.into_iter().find(|(name, _)| is_in(name));
            let expected = expected.map(|(_, name)| Parameter::Part(0, own(operator, name)));
            assert_eq!(
                turned(&mut drawn, &plugin, [x, row(operator) + 12.0]),
                expected,
                "{x} of {operator}"
            );
        }
    }
}

#[test]
fn a_row_goes_to_its_operator_and_its_lamp_switches_that() {
    let (plugin, mut drawn) = editor(&Part::initial(true), SIZE);
    let theme = Theme::membrane();
    for operator in 0..6 {
        // A click beside the values selects the operator, as one on its node does.
        for name in ["Op", "Role", "Hz @ A4", "Envelope", "Live"] {
            drawn.click(drawn::CANVAS);
            let title = format!("Operator {}", operator + 1);
            let says = |drawn: &mut Drawn| {
                drawn.has(|paint| {
                    let style = paint.style(Face::SansBold, 14.0);
                    paint.words(style, [894.0, 80.0], &title);
                })
            };
            assert!(!says(&mut drawn));
            drawn.click([column(name)[0] + 8.0, row(operator) + 12.0]);
            assert!(says(&mut drawn), "{name}");
        }
        drawn.go([1.0, 1.0]);
        let ground = |paint: &mut keptone_ui::paint::Paint<'_>| {
            paint.solid([0.0, row(operator), 860.0, 24.0], theme.row_selected);
        };
        assert!(drawn.has(ground));
        assert_eq!(moved(&plugin), []);
        let on = Parameter::Part(0, own(operator, "on"));
        for value in [0.0, 1.0] {
            drawn.click([column("On")[0] + 8.0, row(operator) + 12.0]);
            assert_eq!((plugin.value(on), moved(&plugin)), (Some(value), vec![on]));
        }
    }
}

/// The pointer takes an operator along on the graph alone: on its row it is a click wherever on that it is let go.
#[test]
fn a_row_stays_where_it_is_and_so_does_its_operator() {
    let (plugin, mut drawn) = editor(&Part::initial(true), SIZE);
    let before = drawn::part(&plugin);
    let at = [column("Role")[0] + 8.0, row(3) + 12.0];
    let way = |by: [f64; 2]| [at[0] + by[0], at[1] + by[1]];
    for (ways, is_click) in [
        ([[20.0, 0.0], [60.0, 30.0], [120.0, -200.0]], false),
        ([[20.0, 2.0], [60.0, 30.0], [40.0, -3.0]], true),
    ] {
        drawn.press(at, Modifiers::default());
        for by in ways {
            drawn.go(way(by));
        }
        drawn.release(way(ways[2]));
        assert_eq!(drawn::part(&plugin), before);
        let is_selected = drawn.has(|paint| {
            let style = paint.style(Face::SansBold, 14.0);
            paint.words(style, [894.0, 80.0], "Operator 4");
        });
        assert_eq!(is_selected, is_click);
    }
}

#[test]
fn a_cell_opens_its_value_s_popover() {
    let (plugin, mut drawn) = editor(&Part::initial(true), SIZE);
    let at = [column("Level")[0] + 8.0, row(4) + 12.0];
    drawn.click(at);
    drawn.go([1.0, 1.0]);
    let border = |drawn: &mut Drawn| {
        drawn.has(|paint| {
            let ([left, wide], accent) = (column("Level"), paint.theme.accent);
            paint.field([left - 6.0, row(4) + 1.0, wide + 6.0, 22.0], accent);
        })
    };
    assert!(border(&mut drawn));
    drawn.write("42");
    drawn.key(Key::Enter, Modifiers::default());
    drawn.go([1.0, 1.0]);
    let level = Parameter::Part(0, own(4, "output_level"));
    assert_eq!((plugin.value(level), border(&mut drawn)), (Some(42.0), false));
}

#[test]
fn the_columns_go_one_after_another_where_there_is_no_room() {
    let names = |wide: f64| {
        table::columns(0.0, wide)
            .into_iter()
            .map(|own| own.0)
            .collect::<Vec<_>>()
    };
    let every = names(860.0);
    assert_eq!(every.len(), 11);
    let (mut last, mut gone) = (every, Vec::new());
    for wide in (300..860u16).rev().map(f64::from) {
        let own = names(wide);
        assert!(own.iter().all(|name| last.contains(name)));
        let places: Vec<[f64; 2]> = table::columns(0.0, wide).into_iter().map(|own| own.1).collect();
        let is_beside = |two: &[[f64; 2]]| (two[1][0] - two[0][0] - two[0][1] - 10.0).abs() < 1e-9;
        assert!(places.windows(2).all(is_beside), "{places:?}");
        // They take all the room that there is, once there is enough.
        let end = places.last().map(|[left, room]| left + room).unwrap();
        assert!(
            (end - (wide - 16.0)).abs() < 1e-9 || end > wide - 16.0 && own.len() == 7,
            "{end} of {wide}"
        );
        gone.extend(last.into_iter().filter(|name| !own.contains(name)));
        for (name, [left, room]) in table::columns(0.0, wide) {
            assert!(left >= 16.0 && room >= 20.0, "{name}");
            assert!(left + room <= wide - 16.0 + 1e-9 || own.len() == 7, "{name} in {wide}");
        }
        last = own;
    }
    assert_eq!(gone, ["Hz @ A4", "Envelope", "Frequency", "dB / index"]);
    // What a user moves is there as long as there is a table.
    assert_eq!(last, ["Op", "On", "Role", "Coarse", "Fine", "Level", "Live"]);
    // The least window has room for those at the least, beside the inspector as well.
    let narrow = LEAST[0] - 340.0;
    assert!(
        table::columns(0.0, narrow)
            .iter()
            .all(|(_, [left, room])| left + room <= narrow - 16.0)
    );
}

#[test]
fn everything_of_the_table_lies_within_it_and_each_cell_within_its_column() {
    let mut draw = draws();
    for (n, wide) in [540.0, 600.0, 700.0, 860.0, 1_200.0, 2_000.0]
        .into_iter()
        .cycle()
        .take(18)
        .enumerate()
    {
        let mut part = drawn_part(&mut draw);
        if n % 2 == 0 {
            for operator in 0..6 {
                for (name, value) in [("coarse", 1e300), ("fine", -123_456.789), ("output_level", -1e-300)] {
                    assert!(part.set_value(own(operator, name), value));
                }
            }
        }
        for scale in [1.0, 1.25, 2.0] {
            let place = [0.0, 30.0, wide, table::high(6, 0.0)];
            let own = Alone::new(&part, scale, |fields| {
                table::draw(fields, place, Some(4), &mut Scroll::default());
            });
            let grid = keptone_ui::grid::Grid(scale);
            let whole = grid.rect(place);
            // But for the grounds of the rows, and the end of a line, nothing lies in the gap between two columns.
            let columns = table::columns(0.0, wide);
            let gaps: Vec<[i32; 2]> = columns
                .windows(2)
                .map(|two| {
                    let [left, room] = two[0].1;
                    [left + room + 1.5, two[1].1[0] - 6.5].map(|side| grid.edge(side))
                })
                .collect();
            for bounds in own.shapes.iter().map(Shape::bounds) {
                assert_eq!(bounds.within(whole), bounds, "{wide} {scale}");
                let is_letter = bounds.right - bounds.left < grid.stroke(20.0) && bounds.top > grid.edge(54.0);
                let is_in_a_gap = |gap: &[i32; 2]| bounds.left < gap[1] && bounds.right > gap[0] && gap[0] < gap[1];
                assert!(
                    !is_letter || !gaps.iter().any(is_in_a_gap),
                    "{wide} {scale}: {bounds:?} {gaps:?}"
                );
            }
        }
    }
}

#[test]
fn a_low_window_has_no_table() {
    let (graph, table) = places_of(SIZE, true);
    let table = table.unwrap();
    assert_eq!([graph[1] + graph[3], table[1] + table[3]], [table[1], SIZE[1] - 140.0]);
    assert_eq!((graph[2], table[2]), (860.0, 860.0));
    for (high, is_there) in [(560.0, false), (679.0, false), (680.0, true)] {
        let size = [1_000.0, high];
        for is_open in [false, true] {
            let (graph, table) = places_of(size, is_open);
            assert_eq!(table.is_some(), is_there);
            assert_eq!(
                graph[1] + graph[3],
                high - 140.0 - if is_there { table::high(6, 0.0) } else { 0.0 }
            );
        }
        let (_, mut drawn) = editor(&Part::initial(true), size);
        let row = Rect::new(0, 0, 660, 1);
        let rules = drawn
            .show(0)
            .0
            .iter()
            .filter(|shape| shape.bounds().right - shape.bounds().left == row.right)
            .count();
        assert_eq!(rules > 1, is_there, "{rules}");
    }
}

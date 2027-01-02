// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The strip below the graph (docs/UI.md §2.1): its tabs, what each of them shows, and what a user does with it.

mod drawn;

use drawn::{Drawn, codes, is_like, moved, points};
use keptone_engine::random;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::id::{Area, Kind, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::{Button, Key, Modifiers, Pointer};
use keptone_render::scene::Shape;
use keptone_ui::meaning::{self, Terms};
use keptone_ui::overview::{LEAST, SIZE};
use keptone_ui::paint::Style;
use keptone_ui::strip::{self, Tab};
use keptone_ui::text::Face;
use keptone_ui::ticks;
use keptone_ui::words::Language;
use std::collections::BTreeSet;

const NONE: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: false,
};

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

fn own(name: &str) -> Parameter {
    Parameter::Part(0, named(name))
}

/// An editor of a plugin that has a part.
fn editor(part: &Part, size: [f64; 2]) -> (Plugin, Drawn) {
    let mut state = State::new();
    state.parts_mut()[0].clone_from(part);
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, size, 1.0);
    drawn.show(0);
    (plugin, drawn)
}

/// Where the strip lies in a window.
fn place([wide, high]: [f64; 2]) -> [f64; 4] {
    [0.0, high - 140.0, wide, 140.0]
}

/// Where the names of the tabs lie from the left on, by their widths.
fn tabs(drawn: &mut Drawn) -> Vec<(Tab, [f64; 2])> {
    let (part, mut found) = (Part::initial(true), Vec::new());
    let top = drawn.size[1] - 140.0;
    drop(drawn::Alone::new(&part, 1.0, |fields| {
        let mut from = 16.0;
        for (tab, name) in Tab::ALL
            .into_iter()
            .zip(["Pitch EG", "LFO", "Controllers", "Voice", "Part", "Output"])
        {
            let style = fields.paint.beside(Face::Sans, 12.0);
            let wide = fields.paint.width(style, name);
            found.push((tab, [from + 0.5 * wide, top + 14.0]));
            from += wide + 26.0;
        }
    }));
    found
}

fn open(drawn: &mut Drawn, tab: Tab) {
    let at = tabs(drawn).into_iter().find(|own| own.0 == tab).unwrap().1;
    drawn.click(at);
}

/// Whether the strip has what a tab shows of a part, and its name with a line below it.
fn shows(drawn: &mut Drawn, part: &Part, tab: Tab) -> bool {
    let place = place(drawn.size);
    drawn.go([1.0, 1.0]);
    drawn.has_of(part, |fields| {
        let (left, top) = (place[0], place[1]);
        let content = strip::place_of(place);
        assert_eq!(content, [16.0, top + 32.0, place[2] - 32.0, 100.0]);
        fields.view = [left, top, place[2], place[3]];
        strip::names(fields, place, Some(tab));
        strip::draw(fields, content, tab);
    })
}

/// A part whose values are none of those that it begins with.
fn part() -> Part {
    let mut part = Part::initial(true);
    part.patch.voice.algorithm = Algorithm::new(18).unwrap();
    for (name, value) in [
        ("voice.feedback", 5.0),
        ("voice.transpose", 30.0),
        ("voice.pitch_eg.rate.1", 60.0),
        ("voice.pitch_eg.level.1", 70.0),
        ("voice.pitch_eg.rate.2", 50.0),
        ("voice.pitch_eg.level.2", 40.0),
        ("voice.lfo.speed", 60.0),
        ("voice.lfo.pitch_depth", 40.0),
        ("function.modulation_wheel.range", 80.0),
        ("function.pitch_bend_range", 7.0),
        ("part.lowest_key", 36.0),
        ("part.channel", 9.0),
        ("part.note_shift", -12.0),
        ("controller.volume", 0.5),
    ] {
        assert!(part.set_value(named(name), value), "{name}");
    }
    part
}

#[test]
fn a_tab_shows_what_is_its_own_and_the_shown_one_folds_the_strip() {
    let part = part();
    let (plugin, mut drawn) = editor(&part, SIZE);
    // The scope and the spectrum first, which no other tab has.
    let has_scope = |drawn: &mut Drawn| drawn.has(|paint| paint.field([16.0, 652.0, 389.0, 100.0], paint.theme.rule));
    assert!(has_scope(&mut drawn));
    for tab in [Tab::Part, Tab::Lfo, Tab::Pitch, Tab::Voice, Tab::Controllers] {
        open(&mut drawn, tab);
        for other in Tab::ALL.into_iter().filter(|other| *other != Tab::Output) {
            assert_eq!(shows(&mut drawn, &part, other), other == tab, "{other:?} under {tab:?}");
        }
        assert!(!has_scope(&mut drawn));
        // A line below its name, and below no other.
        let names = tabs(&mut drawn);
        let picture = drawn.picture();
        for (other, [x, _]) in names {
            let is_marked = is_like(picture.at([x, 646.5]), codes(|theme| [theme.accent])[0]);
            assert_eq!(is_marked, other == tab, "{other:?} under {tab:?}");
        }
    }
    open(&mut drawn, Tab::Output);
    assert!(has_scope(&mut drawn));
    // Folded it leaves its names, and the graph, the table and the inspector have its room.
    let inspector = |drawn: &mut Drawn, high: f64| {
        drawn.go([1.0, 1.0]);
        drawn.has(|paint| paint.solid([860.0, 53.0, 340.0, high], paint.theme.panel))
    };
    assert!(inspector(&mut drawn, 567.0) && !inspector(&mut drawn, 679.0));
    open(&mut drawn, Tab::Output);
    assert!(!has_scope(&mut drawn) && inspector(&mut drawn, 679.0));
    let names_at = |drawn: &mut Drawn, top: f64| {
        drawn.has(|paint| {
            let style = paint.beside(Face::Sans, 12.0);
            paint.words(style, [16.0, top + 18.5], "Pitch EG");
        })
    };
    assert!(names_at(&mut drawn, 732.0) && !names_at(&mut drawn, 620.0));
    // The table's lamps have gone down with it, and none of the names is one that is shown.
    drawn.click([54.0, 732.0 - 168.0 + 36.0]);
    assert_eq!(moved(&plugin), [own("voice.op1.on")]);
    let is_marked = |drawn: &mut Drawn| {
        let picture = drawn.picture();
        (10..400u16).any(|x| is_like(picture.at([f64::from(x), 759.0]), codes(|theme| [theme.accent])[0]))
    };
    assert!(!is_marked(&mut drawn));
    // Any of them has it back.
    let first = tabs(&mut drawn)[1].1;
    drawn.click([first[0], first[1] + 112.0]);
    let mut own = part.clone();
    assert!(own.set_value(named("voice.op1.on"), 0.0));
    assert!(shows(&mut drawn, &own, Tab::Lfo) && names_at(&mut drawn, 620.0));
    assert_eq!(moved(&plugin), []);
}

#[test]
fn the_name_that_the_pointer_is_over_stands_out() {
    let (_, mut drawn) = editor(&part(), SIZE);
    let of = |drawn: &mut Drawn, is_out: bool| {
        drawn.has(|paint| {
            let colour = if is_out {
                paint.theme.text
            } else {
                paint.theme.text_secondary
            };
            let style = Style {
                colour,
                ..paint.beside(Face::Sans, 12.0)
            };
            paint.words(style, [16.0, 638.5], "Pitch EG");
        })
    };
    assert!(of(&mut drawn, false) && !of(&mut drawn, true));
    let at = tabs(&mut drawn)[0].1;
    drawn.go(at);
    assert!(of(&mut drawn, true));
}

#[test]
fn every_value_of_the_patch_and_of_the_part_is_to_be_moved_in_its_tab() {
    let (plugin, mut drawn) = editor(&part(), SIZE);
    let mut found = BTreeSet::new();
    let mut count = 0;
    for tab in Tab::ALL.into_iter().filter(|tab| *tab != Tab::Output) {
        open(&mut drawn, tab);
        assert_eq!(moved(&plugin), []);
        let mut own_ones = BTreeSet::new();
        for (x, y) in (0..11).flat_map(|y| (0..60).map(move |x| (x, y))) {
            let at = [f64::from(x).mul_add(20.0, 6.0), f64::from(y).mul_add(10.0, 651.0)];
            // A click for the buttons, and a drag either way for the numbers, some of which are at an end.
            for way in [0.0, -25.0, 40.0] {
                let to = [at[0], at[1] + way];
                for pointer in [
                    Pointer::Pressed(Button::Primary, at, NONE),
                    Pointer::Moved(to, NONE),
                    Pointer::Released(Button::Primary, to),
                ] {
                    drawn.hear(pointer);
                }
            }
            own_ones.extend(moved(&plugin).into_iter().map(Parameter::name));
        }
        count += own_ones.len();
        found.extend(own_ones);
    }
    let is_there = |own: &PartParameter| match own.area() {
        Area::Voice => !own.name().starts_with("voice.op") && own.name() != "voice.algorithm",
        Area::Function | Area::Part | Area::Controller => true,
        _ => false,
    };
    let every: BTreeSet<String> = PartParameter::all(6)
        .filter(is_there)
        .map(|own| Parameter::Part(0, own).name())
        .collect();
    assert_eq!(&every - &found, BTreeSet::new());
    assert_eq!(&found - &every, BTreeSet::new());
    // Each of them in one tab alone.
    assert_eq!(count, every.len());
}

#[test]
fn a_popover_of_the_strip_stands_above_it() {
    let (plugin, mut drawn) = editor(&part(), SIZE);
    open(&mut drawn, Tab::Part);
    let top_of = |drawn: &mut Drawn, left: f64, name: &str| {
        let mut tops = (0..1_200u16).map(|n| f64::from(n) * 0.5);
        tops.find(|top| {
            drawn.has(|paint| {
                let label = paint.label();
                paint.cut(label, [left + 18.0, top + 25.0, 310.0], name);
            })
        })
    };
    // The channel, which is counted from 1 where a user sees it.
    drawn.click([80.0, 735.0]);
    let found = top_of(&mut drawn, 8.0, "CHANNEL").unwrap();
    // Two lines of words; ten pixels above the strip. Half a pixel is none.
    let top = 610.0 - 66.0 - 34.0 - 40.0 - 78.0 - 76.0;
    assert!((found - top).abs() <= 0.5, "{found}");
    let is_written = |drawn: &mut Drawn, text: &str| {
        drawn.has(|paint| {
            let style = paint.style(Face::Mono, 14.0);
            let mut x = 8.0 + 18.0 + 34.0 + 8.0 + 10.0 + paint.width(paint.label(), "TYPE") + 8.0;
            for sign in text.chars() {
                let sign = sign.to_string();
                paint.words(style, [x, top + 76.0 + 78.0 + 20.5], &sign);
                x += paint.width(style, &sign);
            }
        })
    };
    assert!(is_written(&mut drawn, "10"));
    drawn.write("3");
    drawn.key(Key::Enter, NONE);
    assert_eq!(plugin.value(own("part.channel")), Some(2.0));
    for (text, value) in [("16", 15.0), ("17", 15.0), ("0", 15.0), ("1", 0.0), ("4.5", 0.0)] {
        drawn.click([80.0, 735.0]);
        drawn.write(text);
        drawn.key(Key::Enter, NONE);
        assert_eq!(plugin.value(own("part.channel")), Some(value), "{text}");
        drawn.key(Key::Escape, NONE);
    }
    // A key by its name, whose field lies further to the right, and the last one's popover within the window.
    drawn.click([400.0, 675.0]);
    // The second of four columns, of which the last has seven tenths of the others' width.
    let wide = (1_168.0 - 3.0 * 18.0) / 3.7;
    let field = [16.0 + wide + 18.0, 0.5f64.mul_add(wide + 6.0, -6.0)];
    assert!(top_of(&mut drawn, 0.5f64.mul_add(field[1], field[0]) - 173.0, "LOWEST KEY").is_some());
    drawn.write("C3");
    drawn.key(Key::Enter, NONE);
    assert_eq!(plugin.value(own("part.lowest_key")), Some(60.0));
    for (text, value) in [("61.5", 60.0), ("128", 60.0), ("72", 72.0)] {
        drawn.click([400.0, 675.0]);
        drawn.write(text);
        drawn.key(Key::Enter, NONE);
        assert_eq!(plugin.value(own("part.lowest_key")), Some(value), "{text}");
        drawn.key(Key::Escape, NONE);
    }
    drawn.click([1_100.0, 675.0]);
    assert!(top_of(&mut drawn, 1_200.0 - 346.0 - 8.0, "VOLUME").is_some());
    drawn.write("-6 dB");
    drawn.key(Key::Enter, NONE);
    let volume = plugin.value(own("controller.volume")).unwrap();
    assert!((40.0f64.mul_add(volume.log10(), 6.0)).abs() < 1e-9, "{volume}");
}

#[test]
fn the_values_of_a_part_say_what_they_do() {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let mut part = part();
    for (name, value, words) in [
        ("controller.volume", 0.5, "\u{2212}12.04 dB"),
        ("controller.volume", 0.0, "silent"),
        ("controller.expression", 0.25, "\u{2212}24.08 dB"),
        ("part.note_shift", -12.0, "\u{2212}12 st"),
        ("part.note_shift", 7.0, "+7 st"),
    ] {
        // The other of the two that are alike at rest.
        for own in ["controller.volume", "controller.expression"] {
            assert!(part.set_value(named(own), 1.0));
        }
        assert!(part.set_value(named(name), value));
        let says: Vec<String> = meaning::of(named(name), &part)
            .iter()
            .map(|own| own.text(&part, &terms, Language::English))
            .collect();
        assert_eq!(says, [words], "{name}");
    }
    // A key's name stands below its number, and a channel has no other than its number.
    let (_, mut drawn) = editor(&part, SIZE);
    open(&mut drawn, Tab::Part);
    let wide = (1_168.0 - 3.0 * 18.0) / 3.7;
    let half = 0.5f64.mul_add(wide + 6.0, -6.0);
    // What stands at a field's upper right, and below that.
    let says = |drawn: &mut Drawn, [right, top]: [f64; 2], is_below: bool, words: &str| {
        drawn.has(|paint| {
            let [style, y] = if is_below { [11.0, 32.0] } else { [13.0, 16.0] };
            let style = if is_below {
                paint.beside(Face::Mono, style)
            } else {
                paint.style(Face::Mono, style)
            };
            paint.cut_before(style, [right - 7.0, top + y, 200.0], words);
        })
    };
    let [lowest, channel] = [[16.0 + wide + 18.0 + half, 652.0], [16.0 + half, 705.0]];
    assert!(says(&mut drawn, lowest, false, "36") && says(&mut drawn, lowest, true, "C1"));
    assert!(says(&mut drawn, channel, false, "10") && !says(&mut drawn, channel, true, "channel 10"));
    let words = |name: &str| {
        ticks::of_the_value(own(name))
            .into_iter()
            .map(|tick| tick.words)
            .collect::<Vec<String>>()
    };
    let [channel, key] = [words("part.channel"), words("part.lowest_key")];
    assert_eq!([channel.first().unwrap(), channel.last().unwrap()], ["1", "16"]);
    assert_eq!([key.first().unwrap(), key.last().unwrap()], ["0", "127"]);
}

#[test]
fn a_low_window_has_the_table_while_the_strip_is_folded() {
    let (_, mut drawn) = editor(&part(), [1_000.0, 600.0]);
    let has_table =
        |drawn: &mut Drawn, top: f64| drawn.has(|paint| paint.cut(paint.label(), [16.0, top + 16.0, 200.0], "OP"));
    let every = |drawn: &mut Drawn| (0..500u16).any(|top| has_table(drawn, f64::from(top)));
    assert!(!every(&mut drawn));
    open(&mut drawn, Tab::Output);
    assert!(has_table(&mut drawn, 600.0 - 28.0 - 168.0));
}

#[test]
fn a_plot_of_the_strip_goes_by_its_own_axes() {
    let part = part();
    let mut found = Vec::new();
    // The same point of the pitch's envelope taken along by the same share of the inspector's axes and of the strip's.
    for is_strip in [false, true] {
        let (plugin, mut drawn) = editor(&part, SIZE);
        open(&mut drawn, Tab::Pitch);
        let every = points(&part, true);
        let end = drawn::end_of(&every);
        // The inspector's lies below the voice's own values.
        let [left, top, wide, high] = if is_strip {
            [24.0, 660.0, 674.0, 75.0]
        } else {
            [882.0, 287.0, 296.0, 87.0]
        };
        let most = every.iter().fold(0.0, |most: f64, point| most.at_least(point[1].abs()));
        let range = [100.0, 200.0, 500.0, 1_000.0, 2_000.0, 4_800.0]
            .into_iter()
            .find(|range| *range >= most)
            .unwrap();
        let [time, level] = every[0];
        let at = [
            (time / end).sqrt().mul_add(wide, left),
            (level / range).mul_add(-0.5 * high, 0.5f64.mul_add(high, top)),
        ];
        drawn.press(at, NONE);
        let way = 0.25 * high;
        drawn.go([at[0], at[1] + way + 3.0]);
        drawn.release([1.0, 1.0]);
        assert_eq!(moved(&plugin), [own("voice.pitch_eg.level.1")], "{is_strip}");
        found.push(plugin.value(own("voice.pitch_eg.level.1")).unwrap());
    }
    assert!(found[0] < 70.0 && (found[0] - found[1]).abs() <= 1.0, "{found:?}");
}

#[test]
fn a_wheel_over_what_is_no_value_of_it_moves_nothing() {
    let part = part();
    let (plugin, mut drawn) = editor(&part, SIZE);
    // Its ground, a button and a plot, over which a wheel moves the inspector's sections where that has them.
    for (tab, at) in [
        (Tab::Voice, [700.0, 634.0]),
        (Tab::Voice, [5.0, 700.0]),
        (Tab::Part, [200.0, 675.0]),
        (Tab::Pitch, [300.0, 670.0]),
    ] {
        open(&mut drawn, tab);
        drawn.go(at);
        let before = drawn.show(0).0;
        drawn.turn(at, -3.0);
        assert_eq!(drawn.show(0).0, before, "{at:?}");
        open(&mut drawn, Tab::Output);
    }
    assert_eq!(moved(&plugin), []);
}

#[test]
fn whatever_the_values_and_the_width_are_nothing_lies_beside_its_field() {
    let mut n = 0u64;
    let mut draw = || {
        n += 1;
        f64::from(u32::try_from(random::value(21, n) >> 32).unwrap()) / 4_294_967_296.0
    };
    for round in 0..60 {
        let mut part = part();
        let is_there = |own: &PartParameter| own.area() != Area::Supplement && !own.name().starts_with("voice.op");
        for own in PartParameter::all(6).filter(is_there) {
            let (least, most) = Parameter::Part(0, own).range();
            let value = (most - least).mul_add(draw(), least);
            let value = match own.kind() {
                Kind::Number(_) | Kind::Signed(_) if round % 3 == 0 => value,
                _ => value.round(),
            };
            assert!(part.set_value(own, value), "{}", own.name());
        }
        let wide = (2_000.0 - LEAST[0]).mul_add(draw(), LEAST[0]);
        let content = [16.0, 32.0, wide - 32.0, 100.0];
        for tab in Tab::ALL {
            let own = drawn::Alone::new(&part, 1.0, |fields| {
                fields.view = [0.0, 0.0, wide, 140.0];
                strip::draw(fields, content, tab);
            });
            let bounds: Vec<_> = own.shapes.iter().map(Shape::bounds).collect();
            assert_eq!(bounds.is_empty(), tab == Tab::Output);
            // But for what a plot says of itself, which stands in the row of the tabs.
            let is_beside = |own: &&keptone_render::scene::Rect| {
                f64::from(own.left) < 15.0 || f64::from(own.right) > wide - 15.0 || own.bottom > 133 || own.top < 10
            };
            assert_eq!(bounds.iter().find(is_beside), None, "{tab:?} at {wide}");
        }
    }
}

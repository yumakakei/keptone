// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Every page of the editor at the scales that displays have, by every theme and in each language (docs/UI.md §2.5): the
//! sizes of its letters, how thick its lines are, and that nothing stays as it was once the scale is another.

mod drawn;

use drawn::{Drawn, OPERATOR, Unheard};
use keptone_engine::engine;
use keptone_host::io::Message;
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::state::{self, State};
use keptone_model::voice::{Algorithm, Value};
use keptone_platform::{Event, Key, Modifiers};
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Shape};
use keptone_ui::contrast::contrasts;
use keptone_ui::fields::Faces;
use keptone_ui::grid::Grid;
use keptone_ui::overview::{Keyboard, LEAST, SIZE};
use keptone_ui::paint::SMALLEST;
use keptone_ui::places::Target;
use keptone_ui::text::{Face, Hinting, Text};
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::words::Language;

const SCALES: [f64; 8] = [0.5, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

/// What there is to be seen of the editor: in a window of a size, after clicks at a few places, and then a few keys, and
/// while a note sounds or not.
#[derive(Debug, Clone)]
struct Page {
    size: [f64; 2],
    clicks: Vec<[f64; 2]>,
    keys: Vec<Key>,
    sounds: bool,
}

/// How everything looks, and what is said.
#[derive(Debug, Clone, Copy)]
struct Manner {
    theme: &'static str,
    variant: Variant,
    language: Language,
}

fn plugin() -> Plugin {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("One", 18).as_bytes()).unwrap();
    plugin
}

/// A page as it is drawn first, at a scale and with letters that there may be already, the pointer beside everything.
fn opened(plugin: &Plugin, page: &Page, manner: Manner, scale: f64, text: Text) -> Drawn {
    let mut drawn = Drawn::with(plugin, text, page.size, scale);
    // There are thousands of these.
    drawn.is_checked = false;
    drawn.dress(&Theme::built_in(manner.theme, manner.variant).unwrap());
    drawn.speak(manner.language);
    // What the settings have to say of a user's files and of a theme that is hard to read.
    drawn.look.folder = Some("/home/user/Keptone".into());
    drawn.look.low = contrasts(&drawn.look.theme)[..3].to_vec();
    drawn.show(0);
    if !page.keys.is_empty() {
        drawn.look.settings.keyboard = Keyboard::Editor;
        drawn.show(0);
        drawn.event(Event::Focused(true));
    }
    for at in &page.clicks {
        drawn.click(*at);
    }
    for key in &page.keys {
        drawn.key(*key, Modifiers::default());
    }
    drawn.go([1.0, 1.0]);
    if page.sounds {
        play(plugin);
        // Until the scope and the spectrum have enough of it.
        for now in 1..20 {
            drawn.show(10 * now);
        }
    }
    drawn
}

/// Plays a note for a fifth of a second.
fn play(plugin: &Plugin) {
    let note = Message::NoteOn {
        channel: 0,
        key: engine::Key::new(60).unwrap(),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    };
    // An activation that there is already goes on.
    let _ = plugin.activate(48_000.0);
    for n in 0..20 {
        let messages: &[(u32, Message<'_>)] = if n == 0 { &[(0, note)] } else { &[] };
        let mut channels = [[0.0; 480]; 2];
        let mut channels = channels.each_mut().map(|own| &mut own[..]);
        plugin.process(&messages, &mut Unheard, &mut channels).unwrap();
    }
}

/// Every page in a language: the patch as the window opens and in the least one, with popovers, a panel, the name as it is
/// written, each tab of the strip, and each section of the settings; and what shows where the keys are.
fn pages(language: Language) -> Vec<Page> {
    let gear = [SIZE[0] - 28.0, 25.0];
    let mut every: Vec<Vec<[f64; 2]>> = vec![
        vec![],
        vec![[1_000.0, 150.0]],
        vec![OPERATOR, [950.0, 245.0]],
        vec![OPERATOR, [900.0, 160.0]],
        vec![OPERATOR, [474.0, 264.0]],
        vec![[300.0, 25.0]],
    ];
    every.extend((0..10u8).map(|section| {
        let of_the_project = if section < 4 { 0.0 } else { 44.0 };
        vec![gear, [100.0, f64::from(section).mul_add(30.0, 111.0 + of_the_project)]]
    }));
    // The tabs, wherever their names end in that language: as another page comes.
    let (plugin, manner) = (
        plugin(),
        Manner {
            theme: "membrane",
            variant: Variant::Dark,
            language,
        },
    );
    let whole = |clicks: Vec<[f64; 2]>| Page {
        size: SIZE,
        clicks,
        keys: Vec::new(),
        sounds: false,
    };
    let mut drawn = opened(&plugin, &whole(Vec::new()), manner, 1.0, letters());
    let mut before = drawn.show(0).0;
    for x in (0..50u8).map(|step| f64::from(step).mul_add(12.0, 20.0)) {
        let at = [x, SIZE[1] - 126.0];
        drawn.click(at);
        drawn.go([1.0, 1.0]);
        let now = drawn.show(0).0;
        if now != before {
            every.push(vec![at]);
        }
        before = now;
    }
    let mut every: Vec<Page> = every.into_iter().map(whole).collect();
    every.push(Page {
        size: LEAST,
        ..whole(Vec::new())
    });
    every.push(Page {
        sounds: true,
        ..whole(Vec::new())
    });
    // A cursor in the name, and the line about one place and another.
    every.push(Page {
        keys: vec![Key::End],
        ..whole(vec![[300.0, 25.0]])
    });
    every.extend((1..5usize).map(|count| Page {
        keys: core::iter::repeat_n(Key::Tab, count).chain([Key::Right]).collect(),
        ..whole(vec![OPERATOR])
    }));
    every
}

fn letters() -> Text {
    Text::new(Hinting::None, Stripes::None)
}

/// Goes through every page in every manner at every scale, or through some of these where nobody has optimised the program.
fn through(mut each: impl FnMut(&Page, Manner, f64)) {
    let mut place = 0u32;
    for language in Language::ALL {
        for page in pages(language) {
            for theme in Theme::names() {
                for variant in [Variant::Dark, Variant::Light] {
                    for scale in SCALES {
                        place += 1;
                        if !cfg!(debug_assertions) || place % 11 == 0 {
                            let manner = Manner {
                                theme,
                                variant,
                                language,
                            };
                            each(&page, manner, scale);
                        }
                    }
                }
            }
        }
    }
}

/// The level and the upright lines among some shapes, by how many pixels each is thick, and where they lie: everything of
/// whole pixels that is much longer than it is thick, but for the sides of boxes between their corners.
fn lines(shapes: &[Shape], scale: f64) -> Vec<(i32, Rect)> {
    // What a curve has in one column of pixels is no corner.
    let corners = shapes.iter().filter(|own| !own.is_solid()).map(Shape::bounds);
    let corners: Vec<Rect> = corners.filter(|own| own.right - own.left > 1).collect();
    let is_of_a_box = |own: &Rect| {
        corners.iter().any(|corner| {
            let is_above = corner.bottom == own.top && (corner.right == own.right || corner.left == own.left);
            let is_beside = corner.right == own.left && corner.top < own.bottom && corner.bottom > own.top;
            is_above || is_beside
        })
    };
    let solids = shapes.iter().filter(|own| own.is_solid()).map(Shape::bounds);
    solids
        .map(|own| ((own.right - own.left).min(own.bottom - own.top), own))
        .filter(|(thick, own)| {
            let long = (own.right - own.left).max(own.bottom - own.top);
            f64::from(*thick) <= 3.0 * scale && long >= 2 * thick && !is_of_a_box(own)
        })
        .collect()
}

#[test]
fn letters_are_never_small_and_lines_that_are_alike_look_alike() {
    let plugin = plugin();
    let mut count = [0; 2];
    through(|page, manner, scale| {
        let mut drawn = opened(&plugin, page, manner, scale, letters());
        let least = f64::from(drawn.text.smallest().unwrap()) / scale;
        assert!(least > 11.0 - 1e-5, "{least} at {scale} in {page:?}, {manner:?}");
        count[0] += 1;
        // A graph for which there is little room is drawn smaller, with its lines.
        if page.size[1] < SIZE[1] {
            return;
        }
        // Every line has as many pixels as one of a whole number of logical ones has everywhere, or one alone.
        let thick = [0.0, 1.0, 2.0, 3.0].map(|own| Grid(scale).stroke(own));
        for (own, at) in lines(&drawn.show(0).0, scale) {
            assert!(
                thick.contains(&own),
                "{own} pixels at {scale}, {at:?} in {page:?}, {manner:?}"
            );
            count[1] += 1;
        }
    });
    let [pages, lines] = count;
    assert!(pages > 150 && lines > 50 * pages, "{pages}, {lines}");
}

#[test]
fn a_page_s_lines_are_as_thick_in_a_window_of_any_width() {
    let plugin = plugin();
    let manner = Manner {
        theme: "membrane",
        variant: Variant::Dark,
        language: Language::English,
    };
    let (mut text, mut count) = (letters(), 0);
    // A graph for which there is little room goes by the window's size, with its lines.
    for page in pages(manner.language).iter().filter(|page| page.size == SIZE) {
        for scale in [1.25, 1.5, 1.75] {
            let mut drawn = opened(&plugin, page, manner, scale, text);
            // With each pixel more whatever goes by the width lies elsewhere between two of them.
            let mut each = (0..5u8).map(|more| {
                drawn.size = SIZE.map(|side| side + f64::from(more) / scale);
                lines(&drawn.show(190).0, scale)
            });
            let first = each.next().unwrap();
            for own in each {
                // Where an axis has one more of them than before, those after it are others.
                let ends = |own: &Rect| [own.left, own.top, own.right, own.bottom];
                let is_near = |one: &Rect, other: &Rect| {
                    ends(one)
                        .iter()
                        .zip(ends(other))
                        .all(|(one, other)| (one - other).abs() < 6)
                };
                for (one, other) in first.iter().zip(&own).filter(|(one, other)| is_near(&one.1, &other.1)) {
                    assert_eq!(one.0, other.0, "{one:?} and {other:?} at {scale} in {page:?}");
                    count += 1;
                }
            }
            text = core::mem::replace(&mut drawn.text, letters());
        }
    }
    assert!(count > 10_000, "{count}");
}

#[test]
fn nothing_stays_as_it_was_at_another_scale() {
    let plugin = plugin();
    through(|page, manner, scale| {
        // What sounds is another piece of the note in each of them.
        if page.sounds {
            return;
        }
        // From a display of one scale to that of the other, with all of the letters that there are.
        let before = if scale > 1.5 { 1.0 } else { 2.0 };
        let mut drawn = opened(&plugin, page, manner, before, letters());
        drawn.scale = scale;
        drawn.event(Event::Rescaled(scale));
        drawn.go([1.0, 1.0]);
        let moved = drawn.show(0).0;
        let mut new = opened(
            &plugin,
            page,
            manner,
            scale,
            core::mem::replace(&mut drawn.text, letters()),
        );
        assert!(
            new.show(0).0 == moved,
            "from {before} to {scale} in {page:?}, {manner:?}"
        );
    });
}

#[test]
fn whatever_can_be_pressed_is_large_enough_for_that() {
    let plugin = plugin();
    let mut count = 0;
    through(|page, manner, scale| {
        let drawn = opened(&plugin, page, manner, scale, letters());
        for (target, [_, _, wide, high]) in drawn.editor.places().every() {
            // But for a view's bar and a panel's lower edge, by which nothing is to be had that is not had without them.
            let is_free = matches!(target, Target::Bar | Target::Foot(_));
            assert!(
                is_free || wide.at_most(high) >= 24.0,
                "{target:?}: {wide} by {high} in {page:?}, {manner:?}"
            );
            count += 1;
        }
    });
    assert!(count > 10_000, "{count}");
}

#[test]
fn buttons_side_by_side_have_one_line_between_them() {
    let part = Part::initial(true);
    let wave = PartParameter::of_name("voice.lfo.wave").unwrap();
    for scale in SCALES {
        for left in (0..40u8).map(|n| f64::from(n).mul_add(0.1, 10.0)) {
            // The first of six is the chosen one.
            let own = drawn::Alone::new(&part, scale, |fields| {
                fields.choice([left, 10.0, 151.0, 24.0], Faces::Waves, wave);
            });
            let picture = own.picture([180.0, 40.0]);
            // Above the pictures of the waves, from the second one's middle to the right end of the last.
            let [from, to] = [left + 37.0, left + 151.0].map(|x| Grid(scale).edge(x));
            let row: Vec<u32> = (from..to)
                .map(|x| picture.at([(f64::from(x) + 0.5) / scale, 14.0]))
                .collect();
            let lines: Vec<usize> = row
                .chunk_by(|one, other| one == other)
                .filter(|run| run[0] != row[0])
                .map(<[u32]>::len)
                .collect();
            let line = usize::try_from(Grid(scale).stroke(1.0)).unwrap();
            assert_eq!(lines, [line; 5], "{left} at {scale}");
        }
    }
}

#[test]
fn words_shrink_to_their_room_down_to_the_least_size() {
    let mut drawn = Drawn::new(&plugin(), SIZE, 1.0);
    for count in 1..60u8 {
        let words = "8".repeat(count.into());
        let mut size = 0.0;
        drawn.shapes_of(|paint| {
            let style = paint.style(Face::Mono, 14.0);
            size = paint.fitting(style, (100.0, SMALLEST), &words).size;
        });
        // Each sign is as wide as three fifths of its size.
        let own = 100.0 / (0.6 * f64::from(count));
        assert!(
            (size - own.at_most(14.0).at_least(11.0)).abs() < 1e-3,
            "{count}: {size}"
        );
    }
}

#[test]
fn letters_are_never_small_in_a_small_graph_whatever_it_says() {
    let (mut patch, mut text, mut cut) = (Patch::init(), letters(), 0);
    for algorithm in 1..=32 {
        patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
        // One far beyond its scale has long words, which find no room at their own size.
        for feedback in [7.0, 1.0 / 3.0, 1e7 / 3.0, 1e15 / 3.0] {
            patch.voice.feedback = Value::new(feedback).unwrap();
            let mut state = State::new();
            assert!(state.set_patch(0, patch.clone()));
            let plugin = Plugin::new();
            plugin.load(state::write(&state).as_bytes()).unwrap();
            let mut drawn = Drawn::with(&plugin, text, LEAST, 1.0);
            drawn.show(0);
            let least = f64::from(drawn.text.smallest().unwrap());
            assert!(least > 11.0 - 1e-5, "{least} with {feedback} in {algorithm}");
            cut += u32::from(least < 11.0 + 1e-5);
            text = core::mem::replace(&mut drawn.text, letters());
        }
    }
    assert!(cut > 32, "{cut}");
}

#[test]
fn a_line_is_as_thick_wherever_it_lies() {
    let mut drawn = Drawn::new(&plugin(), SIZE, 1.0);
    for scale in SCALES {
        drawn.scale = scale;
        // One of nothing is a pixel, and any other as many as its width comes to.
        for (thick, pixels) in [0.0, 1.0, 2.0, 3.0].map(|own: f64| (own, (own * scale).round().at_least(1.0))) {
            for at in (0..200u8).map(|n| f64::from(n).mul_add(0.05, 40.0)) {
                let shapes = drawn.shapes_of(|paint| {
                    paint.level([10.0, at, 30.0, thick], paint.theme.text);
                    paint.upright([at, 10.0, thick, 30.0], paint.theme.text);
                });
                let [level, upright] = [0, 1].map(|n| shapes[n].bounds());
                let of = |first: i32, last: i32| [f64::from(first), f64::from(last - first)];
                for [first, wide] in [of(level.top, level.bottom), of(upright.left, upright.right)] {
                    let is_there = (first - at * scale).abs() <= 0.5 + 1e-9;
                    assert!(
                        is_there && wide.to_bits() == pixels.to_bits(),
                        "{thick} at {at}: {first}, {wide}"
                    );
                }
            }
        }
    }
}

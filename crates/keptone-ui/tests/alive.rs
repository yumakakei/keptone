// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the editor shows of the note that sounds (docs/UI.md §3.1, §4.2): the bars of the operators, the gain of the
//! feedback's loop, and where the envelopes are.

mod drawn;

use drawn::{Drawn, Unheard};
use keptone_engine::engine::{Key, Notes};
use keptone_engine::level;
use keptone_engine::voice::Working;
use keptone_host::io::Message;
use keptone_host::plugin::Plugin;
use keptone_host::view::{Doing, Heard, Newest, SAMPLES, View};
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::{Settings, Value};
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene};
use keptone_ui::alive::{Activity, Alive};
use keptone_ui::canvas::{self, Marks};
use keptone_ui::grid::Grid;
use keptone_ui::meaning::Terms;
use keptone_ui::overview::{LEAST, SIZE, places_of};
use keptone_ui::paint::Paint;
use keptone_ui::plot::Until;
use keptone_ui::table;
use keptone_ui::text::{Face, Hinting, Text};
use keptone_ui::theme::{Meters, Numbers, Theme};
use keptone_ui::thread::Next;
use keptone_ui::words::Language;

const RATE: f64 = 48_000.0;

/// The decibels of a step of an operator's level.
const STEP: f64 = 20.0 * core::f64::consts::LOG10_2 / 256.0;

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// What the operators of a note do that has seven of them.
fn working() -> Vec<Working> {
    let gains = [2.0, 0.5, 0.0, 1.0, 1e-9, 5.0, 0.25];
    let levels = [0.0, -256.0, f64::NEG_INFINITY, -1_000.0, -4_000.0, 0.0, -8.0];
    let both = gains.into_iter().zip(levels);
    both.map(|(gain, level)| Working { gain, level }).collect()
}

/// A piece of the output that ends at a place, with a note that began at one and may have been let go at another.
fn piece(end: u64, from: u64, until: Option<u64>, last: bool) -> Heard {
    Heard {
        from: end - 64,
        count: SAMPLES,
        samples: [[0.0; SAMPLES]; 2],
        newest: Some(Newest { frequency: 440.0, from }),
        doing: Some(Doing {
            part: 1,
            until,
            pitch: -0.25,
        }),
        voices: 3,
        last,
    }
}

#[test]
fn a_piece_says_what_its_note_does() {
    let end = 96_000;
    let working = working();
    let of = |from, until| Alive::of(&piece(end, from, until, false), &working, RATE).unwrap();
    let alive = of(48_000, None);
    assert!(alive.is_of(1) && !alive.is_of(0));
    // Held for a second; held for a half and let go for as long; let go after what the output has by now; and not there yet.
    assert_eq!(alive.times(), (1.0, None));
    assert_eq!(of(48_000, Some(72_000)).times(), (0.5, Some(0.5)));
    assert_eq!(of(48_000, Some(96_100)).times(), (1.0, None));
    assert_eq!(of(96_200, None).times(), (0.0, None));
    let levels = [0, 1, 2, 3, 6, 7].map(|operator| alive.level(operator));
    let expected = [Some(0.0), Some(-256.0), None, Some(-1_000.0), Some(-8.0), None];
    assert_eq!(levels, expected.map(|level| level.map(|level| level * STEP)));
    assert_eq!((alive.pitch(), alive.index(3)), (-300.0, core::f64::consts::TAU));
    assert_eq!((alive.index(6), alive.index(7)), (0.25 * core::f64::consts::TAU, 0.0));
    // After the last one nothing sounds, and a piece without a note has nothing to say.
    assert_eq!(Alive::of(&piece(end, 48_000, None, true), &working, RATE), None);
    let silence = Heard {
        newest: None,
        doing: None,
        voices: 0,
        ..piece(end, 48_000, None, false)
    };
    assert_eq!(Alive::of(&silence, &working, RATE), None);
}

#[test]
fn a_bar_is_as_long_as_the_output_level_that_is_as_loud() {
    let gain = |output: f64| {
        let none = level::Scaling {
            value: 0.0,
            on_scale: 0.0,
        };
        let offset = level::offset(output, none, 0.0, 127.0).unwrap();
        level::gain(level::total(level::envelope(99.0).unwrap(), offset))
    };
    let share = |gains: [f64; 6]| {
        let working = gains.map(|gain| Working { gain, level: 0.0 });
        let alive = Alive::of(&piece(96_000, 0, None, false), &working, RATE).unwrap();
        [0, 1, 2, 3, 4, 5].map(|operator| alive.share(operator))
    };
    // From 20 on, where each step of the scale is as many decibels as the others.
    let outputs = [20.0, 37.0, 50.0, 74.0, 90.0, 99.0];
    for (share, output) in share(outputs.map(gain)).into_iter().zip(outputs) {
        assert!((share - output / 99.0).abs() < 1e-12, "{share} {output}");
    }
    // Nothing below that is less than nothing, and nothing is louder than the whole.
    assert_eq!(
        share([0.0, 1e-30, 1e9, f64::MAX, 0.0, 0.0]),
        [0.0, 0.0, 1.0, 1.0, 0.0, 0.0]
    );
}

/// The output levels of its operators.
const OUTPUTS: [f64; 6] = [90.0, 62.0, 80.0, 71.0, 66.0, 85.0];

/// A plugin in which a note sounds whose operators' envelopes and whose pitch take their time.
fn plugin(part: usize) -> Plugin {
    let mut state = State::new();
    for own in state.parts_mut() {
        own.on = true;
        own.omni = false;
        own.patch.voice.algorithm = Algorithm::new(18).unwrap();
        for (name, value) in [
            ("eg.level.2", 50.0),
            ("eg.level.3", 20.0),
            ("eg.rate.3", 40.0),
            ("eg.rate.4", 35.0),
        ] {
            for operator in 1..=6 {
                assert!(own.set_value(named(&format!("voice.op{operator}.{name}")), value));
            }
        }
        // No two of them do the same, and the last one is switched off.
        for (operator, level) in (1..=6u8).zip(OUTPUTS) {
            let values = [
                ("output_level", level),
                ("eg.rate.2", 5.0f64.mul_add(f64::from(operator), 20.0)),
                ("on", f64::from(u8::from(operator < 6))),
            ];
            for (name, value) in values {
                assert!(own.set_value(named(&format!("voice.op{operator}.{name}")), value));
            }
        }
        for (name, value) in [
            ("rate.1", 40.0),
            ("level.1", 60.0),
            ("rate.2", 30.0),
            ("level.2", 45.0),
            ("rate.4", 30.0),
        ] {
            assert!(own.set_value(named(&format!("voice.pitch_eg.{name}")), value));
        }
        assert!(own.set_value(named("voice.feedback"), 5.0));
    }
    state.parts_mut()[part].channel = keptone_model::dx7ii::Index::new(3).unwrap();
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    plugin.activate(RATE).unwrap();
    plugin
}

/// Gives a plugin a message, and has it render so many blocks of 10 ms.
fn play(plugin: &Plugin, message: Option<Message<'_>>, blocks: usize) {
    for n in 0..blocks {
        let messages: Vec<(u32, Message<'_>)> = message.filter(|_| n == 0).into_iter().map(|own| (0, own)).collect();
        let (mut left, mut right) = ([0.0; 480], [0.0; 480]);
        let mut channels = [&mut left[..], &mut right[..]];
        plugin
            .process(&messages.as_slice(), &mut Unheard, &mut channels)
            .unwrap();
    }
}

/// What another editor of the same plugin hears last.
fn last(view: &View) -> Option<Alive> {
    let (mut last, mut operators) = (None, Vec::new());
    let rate = view.hear(|piece| last = Some(*piece));
    view.hear_operators(|own| operators = own.to_vec());
    Alive::of(&last?, &operators, rate?)
}

fn on() -> Message<'static> {
    on_at(57)
}

/// The same of another key.
fn on_at(key: u8) -> Message<'static> {
    Message::NoteOn {
        channel: 3,
        key: Key::new(key).unwrap(),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    }
}

/// Where the nodes of a part's operators lie in the window.
fn nodes(part: &Part) -> Vec<[f64; 4]> {
    let (theme, terms) = (Theme::membrane(), Terms::new(&Settings::default(), 440.0, 0.0).unwrap());
    let (mut text, mut scene) = (
        Text::new(Hinting::None, Stripes::None),
        Scene::new(Rect::new(0, 0, 4_000, 4_000)),
    );
    let mut paint = Paint {
        scene: &mut scene,
        text: &mut text,
        theme: &theme,
        grid: Grid(1.0),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    let (place, _) = places_of(SIZE, true);
    canvas::draw(&mut paint, place, part, Some(&terms), Marks::default()).nodes
}

/// The bars of the operators that are switched on, each as long as a share of its node, and as much of its colour.
fn bars(paint: &mut Paint<'_>, nodes: &[[f64; 4]], shares: [f64; 6], strength: f32) {
    for ((node, share), colour) in nodes[..5].iter().zip(shares).zip(Theme::membrane().operators) {
        let [left, top, wide, high] = *node;
        let bar = [left, top + high - 3.0, share * wide, 3.0];
        paint.solid(bar, if strength < 1.0 { colour.faint(strength) } else { colour });
    }
}

/// The table's meters, each in a track of its own, in which there is nothing for the operator that is switched off.
fn meters(paint: &mut Paint<'_>, shares: [f64; 6]) {
    let [left, top, wide, _] = places_of(SIZE, true).1.unwrap();
    let live = table::columns(left, wide).pop().unwrap();
    assert_eq!(live.0, "Live");
    let ([left, wide], theme) = (live.1, Theme::membrane());
    for (operator, (share, colour)) in (0u8..).zip(shares.into_iter().zip(theme.operators)) {
        let bar = |share: f64| {
            [
                left,
                24.0f64.mul_add(f64::from(operator + 1), top + 9.0),
                share * wide,
                6.0,
            ]
        };
        paint.solid(bar(1.0), theme.rule);
        if operator < 5 {
            paint.solid(bar(share), colour);
        }
    }
}

#[test]
fn a_theme_may_show_a_level_by_a_dot() {
    let plugin = plugin(0);
    let other = plugin.view().unwrap();
    let nodes = nodes(&drawn::part(&plugin));
    let mut theme = Theme::membrane();
    // Corners that are rounder than the line of a level is high, between which that lies then.
    (theme.meters, theme.radius[1]) = (Meters::Dot, 11.0);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.dress(&theme);
    play(&plugin, Some(on()), 3);
    let alive = last(&other).unwrap();
    let live = {
        let [left, top, wide, _] = places_of(SIZE, true).1.unwrap();
        let [left, wide] = table::columns(left, wide).pop().unwrap().1;
        (left, top, wide)
    };
    for operator in 0..5u8 {
        let own = usize::from(operator);
        let (share, colour) = (alive.share(own), theme.operators[own]);
        let [left, top, wide, high] = nodes[own];
        assert!(drawn.has(|paint| {
            let (from, long) = (left + 11.0, wide - 22.0);
            let still = [from, top + high - 3.0, OUTPUTS[own] / 99.0 * long, 3.0];
            paint.solid(still, colour.faint(0.4));
            paint.disc([share.mul_add(long, from), top + high - 1.5], 3.0, colour);
        }));
        assert!(drawn.has(|paint| {
            let (left, top, wide) = live;
            let y = 24.0f64.mul_add(f64::from(operator + 1), top + 9.0);
            paint.solid([left, y, wide, 6.0], paint.theme.rule);
            paint.disc([share.mul_add(wide, left), y + 3.0], 4.5, colour);
        }));
    }
    // And by no line, as the first theme has it.
    assert!(!drawn.has(|paint| paint.solid(
        [live.0, live.1 + 33.0, alive.share(0) * live.2, 6.0],
        theme.operators[0]
    )));
}

#[test]
fn an_editor_shows_what_the_newest_note_of_its_part_does() {
    let plugin = plugin(0);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let other = plugin.view().unwrap();
    let own = drawn::part(&plugin);
    let (nodes, theme) = (nodes(&own), Theme::membrane());
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    drawn.show(0);
    drawn.click(drawn::OPERATOR);
    drawn.go([1.0, 1.0]);
    // What stands still: the bars of the output levels, faint, and the loop's gain by them.
    let still = OUTPUTS.map(|output| output / 99.0);
    assert!(drawn.has(|paint| bars(paint, &nodes, still, 0.4)));
    // The one that is switched off has none.
    let of_the_last = |paint: &mut Paint<'_>| {
        let ([left, top, wide, high], colour) = (nodes[5], Theme::membrane().operators[5]);
        paint.solid([left, top + high - 3.0, still[5] * wide, 3.0], colour.faint(0.4));
    };
    assert!(!drawn.has(of_the_last));
    let words = |alive: Option<&Alive>| canvas::loop_words(&own, &terms, alive, (Numbers::Compact, Language::English));
    let is_said = |drawn: &mut Drawn, words: &str| {
        drawn.has(|paint| {
            let style = paint.style(Face::Mono, 12.0);
            let [left, top, wide, _] = nodes[2];
            paint.centred(style, [0.5f64.mul_add(wide, left), top - 34.0, 140.0], words);
        })
    };
    assert!(is_said(&mut drawn, &words(None)[1]));
    let end = drawn::end_of(&drawn::points(&own, false));
    let mut seen: Vec<([f64; 2], [f64; 6])> = Vec::new();
    // Held, and let go.
    for (message, times) in [(on(), 12), (Message::NoteOff(Notes::on(3, Key::new(57).unwrap())), 6)] {
        for n in 0..times {
            play(&plugin, (n == 0).then_some(message), 3);
            let alive = last(&other).unwrap();
            let shares = [0, 1, 2, 3, 4, 5].map(|operator| alive.share(operator));
            assert!(drawn.has(|paint| bars(paint, &nodes, still, 0.4)));
            assert!(drawn.has(|paint| bars(paint, &nodes, shares, 1.0)), "{shares:?}");
            assert!(drawn.has(|paint| meters(paint, shares)), "{shares:?}");
            // The loop's gain is that of its operator now.
            let gain: f64 = words(Some(&alive))[1][3..].parse().unwrap();
            assert!((gain - 0.125 * alive.index(2)).abs() < 5.1e-4, "{gain}");
            assert!(is_said(&mut drawn, &words(Some(&alive))[1]), "{gain}");
            // The point where its envelope is lies in the plot by the same axes as the curve.
            let (held, released) = alive.times();
            let time = released.map_or(held, |released| 1.0 + released);
            let level = alive.level(2).unwrap();
            let x = (time / end).at_most(1.0).sqrt().mul_add(296.0, 882.0);
            let y = (level.at_least(-96.0) / -96.0).mul_add(87.0, 315.0);
            let dot = drawn.has(|paint| {
                paint.disc([x, y], 5.5, theme.field);
                paint.disc([x, y], 3.5, theme.text);
            });
            assert!(dot, "{time} {level}: {x} {y}");
            seen.push(([time, level], shares));
        }
    }
    // It has moved with each frame, to the right and from some time on down.
    assert!(seen.windows(2).all(|two| two[0].0[0] < two[1].0[0]), "{seen:?}");
    assert!(
        seen.windows(2).filter(|two| two[0].0[1] > two[1].0[1]).count() > 12,
        "{seen:?}"
    );
}

#[test]
fn the_loudness_is_whose_the_user_would_see() {
    let plugin = plugin(0);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let other = plugin.view().unwrap();
    let nodes = nodes(&drawn::part(&plugin));
    // What there is to be seen after so many blocks, each of which is heard.
    let goes = |drawn: &mut Drawn, message: Option<Message<'_>>, blocks: usize| {
        let mut heard = None;
        for n in 0..blocks {
            play(&plugin, message.filter(|_| n == 0), 1);
            drawn.show(0);
            heard = last(&other);
        }
        heard.unwrap()
    };
    let another = Message::NoteOn {
        channel: 3,
        key: Key::new(69).unwrap(),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    };
    let shares = |alive: &Alive| [0, 1, 2, 3, 4, 5].map(|operator| alive.share(operator));
    let shows = |drawn: &mut Drawn, shares: [f64; 6]| {
        let has = [
            drawn.has(|paint| bars(paint, &nodes, shares, 1.0)),
            drawn.has(|paint| meters(paint, shares)),
        ];
        assert_eq!(has[0], has[1]);
        has[0]
    };
    // One that has fallen a while, and one that has just begun and is louder.
    let first = goes(&mut drawn, Some(on()), 60);
    let second = goes(&mut drawn, Some(another), 1);
    assert!(shares(&second)[4] > shares(&first)[4] + 0.05);
    assert!(shows(&mut drawn, shares(&second)));
    // That is let go, and is the newest still, while the first one is the louder by then.
    let newest = goes(
        &mut drawn,
        Some(Message::NoteOff(Notes::on(3, Key::new(69).unwrap()))),
        120,
    );
    assert!(newest.times().1.is_some() && shares(&newest)[0] < shares(&first)[0] - 0.03);
    assert!(shows(&mut drawn, shares(&newest)));
    // From the next frame on it asks for the loudest, which the block after that brings, as each editor does for itself.
    other.ask_for_the_loudest(true);
    drawn.look.settings.activity = Activity::Max;
    drawn.show(0);
    let loudest = goes(&mut drawn, None, 1);
    assert!(shares(&loudest)[0] > shares(&newest)[0] + 0.02 && loudest.times().1.is_some());
    assert!(shows(&mut drawn, shares(&loudest)));
    // And nobody's, for which nothing else is to be seen of the newest note, as where its envelope is.
    drawn.click(drawn::OPERATOR);
    drawn.go([1.0, 1.0]);
    let end = drawn::end_of(&drawn::points(&drawn::part(&plugin), false));
    let is_there = |drawn: &mut Drawn, alive: &Alive| {
        let (held, released) = alive.times();
        let time = released.map_or(held, |released| 1.0 + released);
        let level = alive.level(2).unwrap().at_least(-96.0);
        let at = [
            (time / end).at_most(1.0).sqrt().mul_add(296.0, 882.0),
            (level / -96.0).mul_add(87.0, 315.0),
        ];
        drawn.has(|paint| paint.disc(at, 5.5, paint.theme.field))
    };
    assert!(is_there(&mut drawn, &loudest));
    // From wherever the plot has its key let go.
    drawn.look.settings.times.until = Until(Some(0.25));
    assert!(!is_there(&mut drawn, &loudest));
    let after = drawn::courses(&drawn::part(&plugin), false, 69.0)[0].released(0.25);
    let last = after.arrival(3, after.target(3).at_least(-96.0)).unwrap();
    let end = drawn::round_from(last.at_least(0.25));
    let share = ((0.25 + loudest.times().1.unwrap()) / end).at_most(1.0).sqrt();
    let level = loudest.level(2).unwrap().at_least(-96.0);
    let at = [share.mul_add(296.0, 882.0), (level / -96.0).mul_add(87.0, 315.0)];
    assert!(
        drawn.has(|paint| paint.disc(at, 5.5, paint.theme.field)),
        "{at:?} {end}"
    );
    drawn.look.settings.times.until = Until::default();
    drawn.look.settings.activity = Activity::Off;
    let none = goes(&mut drawn, None, 1);
    assert!(!shows(&mut drawn, shares(&none)) && !is_there(&mut drawn, &none));
}

#[test]
fn the_pitch_s_envelope_has_one_as_well() {
    let plugin = plugin(0);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let other = plugin.view().unwrap();
    let own = drawn::part(&plugin);
    drawn.show(0);
    play(&plugin, Some(on()), 40);
    let alive = last(&other).unwrap();
    let end = drawn::end_of(&drawn::points(&own, true));
    let theme = Theme::membrane();
    // Its plot goes as far up and down as its levels do, some hundred cents.
    let levels = drawn::courses(&own, true, 69.0)[0].clone();
    let most = [0, 1, 2, 3]
        .map(|point| levels.target(point).abs())
        .into_iter()
        .fold(0.0, MinMax::at_least);
    let most = [100.0, 200.0, 500.0, 1_000.0]
        .into_iter()
        .find(|round| *round >= most)
        .unwrap();
    let x = (alive.times().0 / end).sqrt().mul_add(296.0, 882.0);
    let y = ((most - alive.pitch()) / (2.0 * most)).mul_add(87.0, 287.0);
    assert!(alive.pitch().abs() > 10.0);
    let dot = drawn.has(|paint| {
        paint.disc([x, y], 5.5, theme.field);
        paint.disc([x, y], 3.5, theme.text);
    });
    assert!(dot, "{x} {y}");
}

#[test]
fn a_part_shows_no_note_of_another_and_none_that_has_ended() {
    // The second part has the note.
    let plugin = plugin(1);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let still = drawn.show(0).0;
    let nodes = nodes(&drawn::part(&plugin));
    let shows = |drawn: &mut Drawn, alive: &Alive| {
        let shares = [0, 1, 2, 3, 4, 5].map(|operator| alive.share(operator));
        drawn.has(|paint| bars(paint, &nodes, shares, 1.0))
    };
    let other = plugin.view().unwrap();
    play(&plugin, Some(on()), 5);
    let alive = last(&other).unwrap();
    assert!(alive.is_of(1) && !shows(&mut drawn, &alive));
    // Until it is gone to, by its number in the header.
    drawn.click([197.0, 25.0]);
    drawn.go([1.0, 1.0]);
    assert!(shows(&mut drawn, &alive));
    // Without an activation there is nothing to be heard.
    plugin.deactivate().unwrap();
    assert!(!shows(&mut drawn, &alive));
    drawn.click([170.0, 25.0]);
    drawn.go([1.0, 1.0]);
    for now in [1_000, 2_000, 3_000] {
        drawn.show(now);
    }
    assert_eq!(drawn.show(4_000).0.len(), still.len());
}

#[test]
fn the_header_has_how_many_voices_sound() {
    let plugin = plugin(0);
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    // The numbers end beside the button of the settings, and what they are stands before them where there is room for that.
    let shows = |drawn: &mut Drawn, words: &str, every: &str| {
        let right = drawn.size[0] - 56.0;
        let has_room = drawn.size[0] > 1_000.0;
        let is_there = drawn.has(|paint| {
            paint.cut_before(paint.style(Face::Mono, 12.0), [right, 30.0, 400.0], words);
        });
        let is_named = drawn.has(|paint| {
            let widest = paint.width(paint.style(Face::Mono, 12.0), &format!("{every} / {every}"));
            paint.cut_before(paint.label(), [right - widest - 10.0, 30.0, 400.0], "SOUNDING");
        });
        assert!(is_there && is_named == has_room, "{words}");
    };
    shows(&mut drawn, "0 / 16", "16");
    play(&plugin, Some(on()), 3);
    drawn.show(0);
    shows(&mut drawn, "1 / 16", "16");
    play(&plugin, Some(on_at(64)), 3);
    shows(&mut drawn, "2 / 16", "16");
    // Over the settings as well, as long as something sounds.
    let gear = [SIZE[0] - 28.0, 25.0];
    drawn.click(gear);
    drawn.go([1.0, 1.0]);
    play(&plugin, Some(on_at(67)), 3);
    assert_eq!(drawn.show(0).1, Next::Frame);
    shows(&mut drawn, "3 / 16", "16");
    drawn.click(gear);
    let mut narrow = Drawn::new(&plugin, LEAST, 1.0);
    play(&plugin, None, 3);
    let shapes = narrow.show(0).0;
    shows(&mut narrow, "3 / 16", "16");
    // Nothing of what they are is there either.
    let right = LEAST[0] - 56.0 - 50.0;
    let is_before = |own: Rect| own.left > 740 && f64::from(own.right) <= right && own.bottom < 50;
    assert!(!shapes.iter().any(|shape| is_before(shape.bounds())));
    // None once the plugin plays no more, of as many as it has then.
    let voices = keptone_model::settings::number_of("voice.count").unwrap();
    plugin.view().unwrap().set(voices, Value::Integer(4_096));
    plugin.attend();
    drawn.show(0);
    shows(&mut drawn, "3 / 16", "16");
    plugin.deactivate().unwrap();
    drawn.show(0);
    shows(&mut drawn, "0 / 4096", "4096");
}

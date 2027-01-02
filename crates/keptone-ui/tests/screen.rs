// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The screen of the settings as a user has it (docs/UI.md §2.8).

mod drawn;

use drawn::Drawn;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Plugin};
use keptone_model::json::{self, Value};
use keptone_model::settings::{self, Kind};
use keptone_model::state::{self, State};
use keptone_platform::{Button, Event, Key, Modifiers, Pointer};
use keptone_render::scene::{Rect, Shape};
use keptone_ui::contrast::{Contrast, contrasts};
use keptone_ui::overview::{LEAST, Overview, SIZE};
use keptone_ui::paint::{Paint, Style};
use keptone_ui::places::Target;
use keptone_ui::screen::Screen;
use keptone_ui::settings::Settings;
use keptone_ui::text::Face;
use keptone_ui::theme::{Theme, Variant};
use keptone_ui::thread::{Content, Menu, Renderer};
use std::collections::BTreeSet;
use std::time::Instant;

/// The button that opens it, the first of its sections, how far the next one lies below that, and how much further those of
/// the project do, of which the first is the fifth.
const GEAR: [f64; 2] = [SIZE[0] - 28.0, 25.0];
const SECTION: [f64; 2] = [100.0, 111.0];
const NEXT: f64 = 30.0;
const FURTHER: f64 = 44.0;
/// Where the controls of the settings begin, and the button that gives one its default, in a window as it opens.
const CONTROLS: f64 = SIZE[0] - 394.0;
const BACK: f64 = SIZE[0] - 37.0;
/// The heights of the first section's settings, from the theme to the language.
const ROWS: [f64; 4] = [125.0, 188.0, 251.0, 331.0];
/// The field of the scale, and the ground beside the settings.
const SCALE: [f64; 2] = [CONTROLS + 100.0, ROWS[2]];
const GROUND: [f64; 2] = [CONTROLS - 100.0, 600.0];

/// An editor with the screen open at one of its sections.
fn opened(plugin: &Plugin, section: u8) -> Drawn {
    opened_as_high_as(plugin, section, SIZE[1])
}

/// The same in a window of another height.
fn opened_as_high_as(plugin: &Plugin, section: u8, high: f64) -> Drawn {
    let mut drawn = Drawn::new(plugin, [SIZE[0], high], 1.0);
    drawn.show(0);
    drawn.click(GEAR);
    let further = if section < 4 { 0.0 } else { FURTHER };
    drawn.click([SECTION[0], f64::from(section).mul_add(NEXT, SECTION[1] + further)]);
    drawn
}

/// A value as a file has it.
fn value(text: &str) -> Value {
    json::parse(text.as_bytes(), 64).unwrap()
}

/// Its text there.
fn text(value: &Value) -> String {
    let own = value.as_str().map(str::to_owned);
    let own = own.or_else(|| Some(value.as_bool()?.to_string()));
    own.unwrap_or_else(|| value.as_f64().unwrap().to_string())
}

#[test]
fn every_setting_can_be_given_everything_that_it_may_be() {
    let plugin = Plugin::new();
    let names: Vec<&str> = Settings::names()
        .into_iter()
        .filter(|name| *name != "ui.size")
        .collect();
    let mut seen: Vec<BTreeSet<String>> = vec![BTreeSet::new(); names.len()];
    for section in 0..4u8 {
        // So high that all of a section is there.
        let mut drawn = opened_as_high_as(&plugin, section, 1300.0);
        for row in 0..30u8 {
            for column in 0..13u8 {
                let at = [
                    f64::from(column).mul_add(26.0, CONTROLS + 4.0),
                    f64::from(row).mul_add(20.0, 116.0),
                ];
                drawn.click(at);
                for (name, seen) in names.iter().zip(&mut seen) {
                    seen.insert(text(&drawn.look.settings.value(name)));
                }
            }
        }
    }
    for (name, seen) in names.iter().zip(&seen) {
        let few = Settings::default().few(name);
        let every: BTreeSet<String> = few.iter().map(|own| (*own).to_owned()).collect();
        match *name {
            "ui.theme" => assert_eq!(seen.len(), Theme::names().count(), "{seen:?}"),
            "ui.inspector.docked" | "ui.algorithm_preview_sound" => assert_eq!(seen.len(), 2, "{seen:?}"),
            // By its two buttons.
            _ if few.is_empty() => assert!(seen.len() > 1, "{name}: {seen:?}"),
            _ => assert_eq!(*seen, every, "{name}"),
        }
    }
}

#[test]
fn what_a_switch_is_set_to_is_what_its_button_says() {
    /// The setting of the inspector, by the height of its buttons, of which the second one lies behind the first.
    const INSPECTOR: f64 = ROWS[0] + 80.0;
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 3);
    for (words, is_there, at) in [("CLOSED", false, 90.0), ("THERE", true, 10.0)] {
        drawn.click([CONTROLS + at, INSPECTOR]);
        assert_eq!(drawn.look.settings.value("ui.inspector.docked"), Value::Bool(is_there));
        // The words of the one that stands out, in the middle of the button.
        assert!(drawn.has(|paint| {
            let wide = |paint: &mut Paint<'_>, words: &str| paint.width(paint.style(Face::Sans, 12.0), words) + 28.0;
            let left = if is_there { 0.0 } else { wide(paint, "THERE") + 6.0 };
            let middle = 0.5f64.mul_add(wide(paint, words), CONTROLS + left);
            let style = Style {
                apart: 0.4,
                colour: paint.theme.accent_ink,
                ..paint.style(Face::Sans, 11.0)
            };
            paint.centred(style, [middle, INSPECTOR + 4.0, 100.0], words);
        }));
    }
}

#[test]
fn every_setting_of_the_project_can_be_given_everything_by_which_the_engine_plays() {
    let plugin = Plugin::new();
    let names = settings::SPECS.map(|spec| spec.name);
    let mut seen: Vec<BTreeSet<String>> = vec![BTreeSet::new(); names.len()];
    for section in 4..10u8 {
        // So high that all of a section is there.
        let mut drawn = opened_as_high_as(&plugin, section, 1300.0);
        for row in 0..58u8 {
            for column in 0..13u8 {
                let at = [
                    f64::from(column).mul_add(26.0, CONTROLS + 4.0),
                    f64::from(row).mul_add(20.0, 116.0),
                ];
                drawn.click(at);
                plugin.attend();
                for ((name, spec), seen) in names.iter().zip(settings::SPECS).zip(&mut seen) {
                    let own = plugin.setting(name).unwrap();
                    seen.insert(json::write(&spec.written(own)));
                }
            }
        }
    }
    for (spec, seen) in settings::SPECS.iter().zip(&seen) {
        let every = match spec.kind {
            // The engine plays by no functions of a part's own yet, and by no master of tunings.
            _ if spec.name == "part.function_source" => 1,
            _ if spec.name == "tuning.source" => 2,
            Kind::Choice(few) => few.len(),
            Kind::Switch => 2,
            // By their two buttons.
            Kind::Number(_) | Kind::Count(_) | Kind::Seed => {
                assert!(seen.len() > 1, "{}: {seen:?}", spec.name);
                continue;
            }
        };
        assert_eq!(seen.len(), every, "{}: {seen:?}", spec.name);
    }
}

#[test]
fn the_two_that_have_parameters_are_changed_as_those_are() {
    /// The buttons of the header by which a step is taken back, and done again.
    const STEPS: [[f64; 2]; 2] = [[694.0, 25.0], [722.0, 25.0]];
    let plugin = Plugin::new();
    plugin.activate(48_000.0).unwrap();
    for (section, parameter, [less, at_first, more], typed) in [
        (4, Parameter::A4, [439.0, 440.0, 441.0], ("442.5 Hz", 442.5)),
        (8, Parameter::Gain, [0.2, 0.5, 1.0], ("0,25", 0.25)),
    ] {
        let mut drawn = opened(&plugin, section);
        let comes_to = |drawn: &mut Drawn, value: f64| {
            // The plugin goes on by it as it is, without a host's activation.
            assert!(!plugin.attend().unwrap().asks.contains(&Ask::Restart), "{parameter:?}");
            assert_eq!(plugin.value(parameter), Some(value), "{parameter:?}");
            drawn.show(0);
        };
        for (x, value) in [(180.0, more), (14.0, at_first), (14.0, less)] {
            drawn.click([CONTROLS + x, ROWS[0]]);
            comes_to(&mut drawn, value);
        }
        drawn.click([BACK, ROWS[0]]);
        comes_to(&mut drawn, at_first);
        drawn.click([CONTROLS + 100.0, ROWS[0]]);
        drawn.write(typed.0);
        drawn.key(Key::Enter, Modifiers::default());
        comes_to(&mut drawn, typed.1);
        // One that A4 does not have is none, and the host hears of nothing.
        if parameter == Parameter::A4 {
            for none in ["0", "-442.5"] {
                drawn.click([CONTROLS + 100.0, ROWS[0]]);
                drawn.write(none);
                drawn.key(Key::Enter, Modifiers::default());
                assert_eq!(plugin.attend().unwrap().edits, []);
                comes_to(&mut drawn, typed.1);
            }
        }
        // Each of them is a step of its own.
        for (button, value) in [
            (0, at_first),
            (0, less),
            (0, at_first),
            (0, more),
            (1, at_first),
            (0, more),
            (0, at_first),
        ] {
            drawn.click(STEPS[button]);
            comes_to(&mut drawn, value);
        }
    }
}

#[test]
fn a_switch_is_on_by_the_first_of_its_buttons() {
    /// The setting of dumps with a wrong checksum, by the height of its buttons.
    const CHECKSUM: f64 = ROWS[0];
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 9);
    for (x, is_on) in [(100.0, false), (10.0, true), (100.0, false)] {
        drawn.click([CONTROLS + x, CHECKSUM]);
        plugin.attend();
        let own = plugin.setting("syx.accept_bad_checksum");
        assert_eq!(own, Some(settings::Value::Switch(is_on)), "{x}");
    }
}

#[test]
fn it_says_that_a_setting_waits_for_the_host() {
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 5);
    let now = |drawn: &mut Drawn| {
        plugin.attend();
        drawn.go(GROUND);
        drawn.show(0).0.len()
    };
    let more = [CONTROLS + 180.0, ROWS[0]];
    drawn.click(more);
    // While the plugin is not active one holds at once.
    let still = now(&mut drawn);
    assert_eq!(plugin.setting("voice.count"), Some(settings::Value::Integer(32)));
    plugin.activate(48_000.0).unwrap();
    assert_eq!(now(&mut drawn), still);
    // Nothing goes away from the pointer as it comes, however soon the button is clicked again.
    for _ in 0..3 {
        drawn.click(more);
    }
    assert!(now(&mut drawn) > still + 40);
    assert_eq!(plugin.setting("voice.count"), Some(settings::Value::Integer(256)));
    plugin.deactivate().unwrap();
    plugin.activate(48_000.0).unwrap();
    // But for the third figure of the number, there and in the header.
    assert_eq!(now(&mut drawn), still + 2);
    // And in the place of that, that it cannot be had.
    let count = settings::number_of("voice.count").unwrap();
    plugin.view().unwrap().set(count, settings::Value::Integer(1 << 50));
    plugin.attend();
    plugin.deactivate().unwrap();
    assert!(plugin.activate(48_000.0).is_err());
    assert!(now(&mut drawn) > still + 30);
}

#[test]
fn what_is_chosen_is_what_the_editor_is_drawn_by_and_goes_back_to_its_default() {
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 0);
    let first = drawn.show(0).0;
    let light = [CONTROLS + 210.0, ROWS[1]];
    drawn.click(light);
    assert_eq!(drawn.look.settings.variant, Some(Variant::Light));
    drawn.go(GROUND);
    let other = drawn.show(0).0;
    // With the way back beside it.
    assert!(other.len() > first.len());
    // Whatever is chosen already changes nothing.
    drawn.click(light);
    drawn.go(GROUND);
    assert_eq!(drawn.show(0).0, other);
    drawn.click([BACK, ROWS[1]]);
    assert_eq!(drawn.look.settings, Settings::default());
    drawn.go(GROUND);
    // But for where the pointer has been.
    assert_eq!(drawn.show(0).0.len(), first.len());
    // There is no way back from there.
    drawn.click([BACK, ROWS[1]]);
    assert_eq!(drawn.look.settings, Settings::default());
    // The one that is chosen stands out from the others.
    let mut drawn = opened(&plugin, 1);
    let every = [CONTROLS + 130.0, CONTROLS + 190.0].map(|x| {
        drawn.click([x, ROWS[0]]);
        drawn.go(GROUND);
        (drawn.look.settings.renderer, drawn.show(0).0)
    });
    let [(first, one), (second, other)] = every;
    assert_eq!([first, second], [Renderer::Graphics, Renderer::Processor]);
    assert!(one != other && one.len() == other.len());
}

#[test]
fn a_number_is_written_in_its_field() {
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 0);
    let none = Modifiers::default();
    assert!(!drawn.takes_keys());
    for (written, key, scale) in [
        ("137,5 %", Key::Enter, "1.375"),
        ("nothing", Key::Enter, "1.375"),
        ("200", Key::Escape, "1.375"),
        ("0", Key::Enter, "1.375"),
        ("90", Key::Enter, "0.9"),
        ("", Key::Enter, "0.9"),
        ("123.4567", Key::Enter, "1.234567"),
        // As it is shown, which says less of it.
        ("123.457 %", Key::Enter, "1.234567"),
    ] {
        drawn.click(SCALE);
        // All of it is there to be written over.
        assert!(drawn.takes_keys(), "{written}");
        drawn.write(written);
        drawn.key(key, none);
        assert!(!drawn.takes_keys(), "{written}");
        assert_eq!(drawn.look.settings.value("ui.scale"), value(scale), "{written}");
    }
    // A click elsewhere takes it as well, on the ground, on a control of another setting, on the name of the patch, which is
    // written then, and on the button that closes it.
    for (written, at) in [
        ("150", GROUND),
        ("175", [CONTROLS + 20.0, ROWS[1]]),
        ("110", [300.0, 25.0]),
        ("225", GEAR),
    ] {
        drawn.click(SCALE);
        drawn.write(written);
        drawn.click(at);
        assert_eq!(drawn.takes_keys(), written == "110");
        let own = drawn.look.settings.value("ui.scale").as_f64().unwrap() * 100.0;
        assert_eq!(format!("{own:.0}"), written);
    }
    // The next step from there is the one beyond, whichever way.
    drawn.click(GEAR);
    drawn.click([CONTROLS + 180.0, ROWS[2]]);
    assert_eq!(drawn.look.settings.value("ui.scale"), value("2.5"));
    drawn.click([CONTROLS + 14.0, ROWS[2]]);
    assert_eq!(drawn.look.settings.value("ui.scale"), value("2"));
    // It can be changed at its end as well.
    drawn.click(SCALE);
    drawn.key(Key::End, none);
    for _ in 0..3 {
        drawn.key(Key::Backspace, none);
    }
    drawn.write("5");
    drawn.key(Key::Enter, none);
    assert_eq!(drawn.look.settings.value("ui.scale"), value("2.05"));
    // And by what the clipboard has, to which it goes as well.
    let control = Modifiers { control: true, ..none };
    drawn.click(SCALE);
    drawn.key(Key::Letter('x'), control);
    assert_eq!(drawn.board.as_deref(), Some("205 %"));
    drawn.board = Some("110 %\n".into());
    drawn.key(Key::Letter('v'), control);
    drawn.key(Key::Enter, none);
    assert_eq!(drawn.look.settings.value("ui.scale"), value("1.1"));
}

/// The parts of the state that is saved now.
fn parts(plugin: &Plugin) -> Vec<Value> {
    let every = value(&plugin.save().unwrap());
    every
        .as_object()
        .unwrap()
        .get("parts")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec()
}

#[test]
fn nothing_of_the_patch_is_reached_through_the_screen() {
    let plugin = Plugin::new();
    let before = parts(&plugin);
    let mut drawn = opened(&plugin, 1);
    for row in 0..22u8 {
        for column in 0..24u8 {
            let at = [
                f64::from(column).mul_add(48.0, 10.0),
                f64::from(row).mul_add(31.0, 60.0),
            ];
            drawn.click(at);
            drawn.turn(at, 1.0);
            drawn.press(at, Modifiers::default());
            drawn.go([at[0] + 9.0, at[1] - 40.0]);
            drawn.release([at[0] + 9.0, at[1] - 40.0]);
        }
    }
    plugin.attend();
    // As many as there are by now, one more of which is as those are at first.
    let after = parts(&plugin);
    assert!(after.iter().zip(&before).all(|(own, before)| own == before));
    // All of it is there again as soon as the screen has gone.
    drawn.click(GEAR);
    drawn.go([5.0, 5.0]);
    let after = drawn.show(0).0;
    // As in one in which it never was.
    drawn.editor = Overview::new(plugin.view().unwrap());
    drawn.go([5.0, 5.0]);
    assert_eq!(drawn.show(0).0, after);
}

#[test]
fn the_screen_lies_over_a_popover_that_goes() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    // That of a value in the inspector.
    drawn.click([900.0, 240.0]);
    assert!(drawn.takes_keys());
    drawn.click(GEAR);
    assert!(!drawn.takes_keys());
    drawn.click(GEAR);
    assert!(!drawn.takes_keys());
}

#[test]
fn all_of_it_can_be_reached_in_a_low_window() {
    const LOW: [f64; 2] = [LEAST[0], 300.0];
    let plugin = Plugin::new();
    let by = |scroll: &dyn Fn(&mut Drawn, bool)| {
        let mut drawn = Drawn::new(&plugin, LOW, 1.0);
        drawn.show(0);
        drawn.click([LOW[0] - 28.0, 25.0]);
        let ground = [LOW[0] - 500.0, 200.0];
        let seen = |drawn: &mut Drawn| {
            drawn.go(ground);
            drawn.show(0).0
        };
        let first = seen(&mut drawn);
        // No further than there is something to be seen, on either way.
        for is_up in [false, true] {
            scroll(&mut drawn, is_up);
            let there = seen(&mut drawn);
            assert_eq!(there == first, is_up);
            scroll(&mut drawn, is_up);
            assert_eq!(seen(&mut drawn), there);
        }
        // Another section is seen from its beginning on.
        drawn.click([SECTION[0], SECTION[1] + NEXT]);
        let other = seen(&mut drawn);
        for section in [0.0, 1.0] {
            drawn.click([SECTION[0], NEXT.mul_add(section, SECTION[1])]);
            scroll(&mut drawn, false);
        }
        drawn.click([SECTION[0], SECTION[1]]);
        assert_eq!(seen(&mut drawn), first);
        drawn.click([SECTION[0], SECTION[1] + NEXT]);
        assert_eq!(seen(&mut drawn), other);
        drawn.click([SECTION[0], SECTION[1]]);
        // The last setting of all is changed where it has come to lie.
        scroll(&mut drawn, false);
        let mut languages = BTreeSet::new();
        for row in 0..12u8 {
            for column in 0..12u8 {
                let at = [
                    f64::from(column).mul_add(24.0, LOW[0] - 390.0),
                    f64::from(row).mul_add(14.0, 120.0),
                ];
                drawn.click(at);
                languages.insert(text(&drawn.look.settings.value("ui.language")));
            }
        }
        assert_eq!(languages.len(), 3, "{languages:?}");
    };
    by(&|drawn, is_up| drawn.turn([400.0, 200.0], if is_up { 40.0 } else { -40.0 }));
    // By its bar, beyond both of whose ends the pointer goes.
    by(&|drawn, is_up| {
        let x = LOW[0] - 5.0;
        let far = if is_up { -900.0 } else { 900.0 };
        drawn.press([x, 200.0], Modifiers::default());
        drawn.go([x, 200.0 + far]);
        drawn.release([x, 200.0 + far]);
    });
}

#[test]
fn the_bar_goes_with_the_pointer() {
    let plugin = Plugin::new();
    let mut drawn = Drawn::new(&plugin, [LEAST[0], 300.0], 1.0);
    drawn.show(0);
    drawn.click([LEAST[0] - 28.0, 25.0]);
    // Where the bar lies: across, and from where to where.
    let bar = |drawn: &mut Drawn| {
        drawn.go([400.0, 200.0]);
        let is_bar = |own: &Rect| own.left > 860 && own.right < 880 && own.right - own.left < 8 && own.top > 60;
        let shapes = drawn.show(0).0;
        let own = shapes.iter().map(Shape::bounds).find(is_bar).unwrap();
        [own.top, own.bottom].map(f64::from)
    };
    let before = bar(&mut drawn);
    drawn.press([LEAST[0] - 5.0, 150.0], Modifiers::default());
    drawn.go([LEAST[0] - 5.0, 170.0]);
    drawn.release([LEAST[0] - 5.0, 170.0]);
    let after = bar(&mut drawn);
    // But for the few pixels by which a press is not yet a drag.
    assert!(
        (0..2).all(|end| (after[end] - before[end] - 18.0).abs() <= 2.0),
        "{before:?}, {after:?}"
    );
}

#[test]
fn many_themes_find_room_one_below_another() {
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 0);
    let long = "A theme whose title is longer than all the room that there is for the buttons of a setting";
    let themes: Vec<(String, String)> = (0..14u8)
        .map(|n| {
            (
                format!("own-{n}"),
                if n == 9 { long.to_owned() } else { format!("Theme {n}") },
            )
        })
        .collect();
    let (mut names, mut variants) = (BTreeSet::new(), BTreeSet::new());
    for row in 0..30u8 {
        for column in 0..12u8 {
            let at = [
                f64::from(column).mul_add(28.0, CONTROLS + 10.0),
                f64::from(row).mul_add(12.0, 116.0),
            ];
            drawn.look.themes.clone_from(&themes);
            drawn.show(0);
            drawn.click(at);
            names.insert(drawn.look.settings.theme.clone());
            // What lies below them has gone down as far.
            variants.insert(format!("{:?}", drawn.look.settings.variant));
        }
    }
    names.remove("membrane");
    assert_eq!((names.len(), variants.len()), (themes.len(), 3), "{names:?}");
}

#[test]
fn it_says_where_the_user_s_files_lie_and_what_is_wrong_with_them() {
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 1);
    drawn.go(GROUND);
    let mut before = drawn.show(0).0.len();
    let long = "settings.json: /ui.scale: a number above 0, at line 3, column 14 ".repeat(4);
    for (folder, wrong) in [
        (Some("/home/user/Keptone"), vec![]),
        (
            Some("/home/user/Keptone"),
            vec!["a.keptone-theme: not an object".to_owned()],
        ),
        // In more than one line where it is as long as that.
        (Some("/home/user/Keptone"), vec![long]),
    ] {
        (drawn.look.folder, drawn.look.wrong) = (folder.map(Into::into), wrong);
        let shapes = drawn.show(0).0;
        assert!(shapes.len() > before + 10);
        let right = SIZE[0] - 24.0 + 1.0;
        let is_within = |shape: &Shape| f64::from(shape.bounds().right) <= right || shape.bounds().top < 110;
        assert!(shapes.iter().all(is_within));
        before = shapes.len();
    }
}

#[test]
fn it_says_what_draws_where_the_user_sets_that() {
    let plugin = Plugin::new();
    for (section, has_it) in [(0, false), (1, true), (2, false)] {
        let shapes = ["", "a graphics processor"].map(|by| {
            let mut drawn = opened(&plugin, section);
            drawn.by = by;
            drawn.go(GROUND);
            drawn.show(0).0.len()
        });
        // A letter is a shape: those of the name, and of what stands before it.
        let more = "Whatdrawsthiswindow:agraphicsprocessor".len();
        assert_eq!(shapes[1] - shapes[0], if has_it { more } else { 0 }, "{section}");
    }
}

#[test]
fn the_two_settings_with_parameters_have_the_host_s_menu() {
    let plugin = Plugin::new();
    // By what has a button for the default too.
    let mut state = State::new();
    for (name, value) in [("output.gain", 0.25), ("tuning.a4_hz", 442.0)] {
        let number = settings::number_of(name).unwrap();
        assert!(state.set_setting(number, settings::Value::Number(value)));
    }
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut found = [0; 3];
    for section in 0..10 {
        let mut drawn = opened(&plugin, section);
        let every: Vec<(Target, [f64; 4])> = drawn.editor.places().every().collect();
        for (_, [left, top, wide, high]) in every {
            let at = [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top)];
            drawn.hear(Pointer::Pressed(Button::Secondary, at, Modifiers::default()));
            drawn.hear(Pointer::Released(Button::Secondary, at));
            let over = drawn.editor.places().over();
            let setting = over.and_then(Screen::setting);
            // The header has values too.
            let parameter = match setting {
                Some("output.gain") => Some(Parameter::Gain),
                Some("tuning.a4_hz") => Some(Parameter::A4),
                _ => over.and_then(Target::parameter),
            };
            let there = parameter.map(|parameter| Menu { parameter, at });
            assert_eq!(core::mem::take(&mut drawn.menus), Vec::from_iter(there), "{setting:?}");
            let kind = parameter.map_or(2, |own| usize::from(own == Parameter::A4));
            found[kind] += usize::from(setting.is_some());
        }
    }
    // Two buttons, the field, and the button of the default.
    assert!(found[..2] == [4, 4] && found[2] > 100, "{found:?}");
}

#[test]
fn a_theme_is_written_out_by_a_button_where_there_is_a_folder_for_it() {
    /// The least of the settings' own places, below which the button lies.
    const BELOW: f64 = ROWS[3] + 28.0;
    let plugin = Plugin::new();
    // Of every place in a column from one on, how many ask for the file.
    let asked = |drawn: &mut Drawn, from: f64| {
        let mut found = 0;
        for y in (0..40u8).map(|n| f64::from(n).mul_add(10.0, from)) {
            drawn.click([260.0, y]);
            found += usize::from(core::mem::take(&mut drawn.exports) > 0);
        }
        found
    };
    let of = |section: u8, folder: Option<&str>| {
        let mut drawn = opened(&plugin, section);
        drawn.look.folder = folder.map(Into::into);
        drawn.show(0);
        asked(&mut drawn, BELOW)
    };
    assert!((2..=3).contains(&of(0, Some("/home/user/Keptone"))));
    assert_eq!([of(0, None), of(1, Some("/home/user/Keptone"))], [0, 0]);
    // In a low window as well, once that has gone as far as it goes, and though the settings are closed at once.
    let mut low = opened_as_high_as(&plugin, 0, 300.0);
    low.look.folder = Some("/home/user/Keptone".into());
    low.show(0);
    low.turn([400.0, 200.0], -40.0);
    assert!((2..=3).contains(&asked(&mut low, 60.0)));
    let place = (0..40u8).map(|n| f64::from(n).mul_add(10.0, BELOW)).find(|y| {
        let mut drawn = opened(&plugin, 0);
        drawn.look.folder = Some("/home/user/Keptone".into());
        drawn.show(0);
        for at in [[260.0, *y], GEAR] {
            let pointers = [
                Pointer::Moved(at, Modifiers::default()),
                Pointer::Pressed(Button::Primary, at, Modifiers::default()),
                Pointer::Released(Button::Primary, at),
            ];
            for pointer in pointers {
                drawn.editor.hear(Event::Pointer(pointer), Instant::now());
            }
        }
        let settings = drawn.look.settings.clone();
        assert_eq!(drawn.editor.wishes(&settings), None);
        drawn.editor.exports()
    });
    assert!(place.is_some());
    // It says into which file, and what the theme tells apart too little.
    let mut drawn = opened(&plugin, 0);
    drawn.look.folder = Some("/home/user/Keptone".into());
    drawn.go(GROUND);
    let words = |drawn: &mut Drawn| drawn.show(0).0.len();
    let still = words(&mut drawn);
    drawn.look.written = Some("my-membrane-dark.keptone-theme".to_owned());
    let line = "Thethemehasbeenwrittenintomy-membrane-dark.keptone-theme,byanothername.".len();
    assert_eq!(words(&mut drawn), still + line);
    drawn.look.written = None;
    drawn.look.low = contrasts(&Theme::membrane())[..2].to_vec();
    let [one, other] = [0, 1].map(|n| {
        let own = drawn.look.low[n];
        format!(
            "{}on{}{:.2}(4.5)",
            own.names[0],
            own.names[1],
            (own.ratio * 100.0).floor() / 100.0
        )
    });
    let line = format!("Toldaparttoolittleinthistheme,bytheratiooftheirlight,withwhatitshouldbe:{one},{other}");
    assert_eq!(words(&mut drawn), still + line.len());
    // That stands out as whatever is wrong, in the letters that are told apart the best, and no ratio is said to be more than
    // it is.
    drawn.look.low = vec![Contrast {
        names: ["text", "ground"],
        ratio: 4.4999,
        least: 4.5,
    }];
    let shapes = drawn.show(0).0;
    let line = "Told apart too little in this theme, by the ratio of their light, with what it should be: \
                text on ground 4.49 (4.5)";
    let mut is_at = |y: u16| {
        let own = drawn.shapes_of(|paint| paint.words(paint.style(Face::Sans, 12.0), [225.0, f64::from(y)], line));
        own.len() > 80 && own.iter().all(|shape| shapes.contains(shape))
    };
    assert!((350..550).any(&mut is_at));
    // Nothing of that is said elsewhere.
    drawn.click([SECTION[0], SECTION[1] + NEXT]);
    drawn.go(GROUND);
    let there = words(&mut drawn);
    (drawn.look.written, drawn.look.low) = (Some("a file".to_owned()), Vec::new());
    assert_eq!(words(&mut drawn), there);
}

#[test]
fn it_follows_the_pointer_and_no_sound() {
    let plugin = Plugin::new();
    let mut drawn = opened(&plugin, 0);
    drawn.go(GROUND);
    let still = drawn.show(0).0;
    for at in [
        [CONTROLS + 100.0, ROWS[0]],
        [CONTROLS + 14.0, ROWS[2]],
        SCALE,
        [SECTION[0], SECTION[1] + NEXT],
    ] {
        drawn.go(at);
        assert_ne!(drawn.show(0).0, still, "{at:?}");
        drawn.hear(Pointer::Left);
        assert_eq!(drawn.show(0).0, still, "{at:?}");
    }
}

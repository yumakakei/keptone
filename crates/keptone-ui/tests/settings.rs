// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a user has set for every editor (docs/DESIGN.md §7.6): the settings that a file has, what is wrong with one, and what
//! becomes of it as some of them are changed.

use keptone_model::json::{self, Object, Value};
use keptone_render::outline::Stripes;
use keptone_ui::alive::Activity;
use keptone_ui::members::Error;
use keptone_ui::overview::{Docks, Keyboard, Twice};
use keptone_ui::plot::{Axis, Times, Until};
use keptone_ui::settings::Settings;
use keptone_ui::spectrum::{Extent, Floor};
use keptone_ui::text::Hinting;
use keptone_ui::theme::Variant;
use keptone_ui::thread::Renderer;
use keptone_ui::words::Language;

/// Those of a file with nothing wrong.
fn read(file: &str) -> Settings {
    let (settings, wrong) = Settings::read(file.as_bytes()).unwrap();
    assert_eq!(wrong, [], "{file}");
    settings
}

#[test]
fn a_setting_is_what_the_file_says_and_else_its_default() {
    let default = Settings::default();
    assert_eq!(read("{}"), default);
    assert_eq!(
        (default.theme.as_str(), default.variant),
        ("membrane", Some(Variant::Dark))
    );
    assert_eq!((default.renderer, default.frame_rate), (Renderer::Automatic, None));
    assert_eq!((default.hinting, default.stripes), (Hinting::None, Stripes::None));
    let file = r#"{"ui.theme": "city-night", "ui.variant": "light", "ui.renderer": "gpu", "ui.frame_rate": 59.94,
        "ui.text.hinting": "slight", "ui.text.subpixel": "vbgr", "ui.language": "ja", "ui.scale": 1.25,
        "ui.size": [1000, 700.5], "ui.activity": "max", "ui.eg_plot.hold": 0.25, "ui.eg_plot.time": "linear",
        "ui.scope.periods": 3, "ui.spectrum.periods": 20.5, "ui.spectrum.harmonics": 12, "ui.spectrum.floor_db": -72,
        "ui.inspector.docked": false, "ui.node_double_click": "inspector",
        "ui.keyboard_focus": "editor", "ui.algorithm_preview_sound": true}"#;
    let expected = Settings {
        theme: "city-night".to_owned(),
        variant: Some(Variant::Light),
        renderer: Renderer::Graphics,
        frame_rate: Some(59.94),
        hinting: Hinting::Slight,
        stripes: Stripes::VerticalBgr,
        language: Some(Language::Japanese),
        scale: 1.25,
        size: [1_000.0, 700.5],
        activity: Activity::Max,
        times: Times {
            until: Until(Some(0.25)),
            axis: Axis::Linear,
        },
        scope_periods: 3.0,
        spectrum: Extent {
            periods: 20.5,
            harmonics: 12.0,
            floor: Floor(-72.0),
        },
        docks: Docks {
            is_docked: false,
            twice: Twice::Inspector,
        },
        keyboard: Keyboard::Editor,
        is_tried: true,
    };
    assert_eq!(read(file), expected);
    assert_eq!(read("\u{feff}{\"ui.frame_rate\": \"unlimited\"}"), default);
    // Each of a few by its name, and what another version has besides.
    for (name, own) in [
        ("none", Stripes::None),
        ("rgb", Stripes::Rgb),
        ("bgr", Stripes::Bgr),
        ("vrgb", Stripes::VerticalRgb),
    ] {
        let file = format!(r#"{{"ui.text.subpixel": "{name}", "ui.of_another_version": [1]}}"#);
        assert_eq!(read(&file).stripes, own);
    }
    // One by one, as a user changes them.
    let mut own = Settings::default();
    for (name, value, is_one) in [
        ("ui.scale", "1.25", true),
        ("ui.scale", "0", false),
        ("ui.theme", "\"mine\"", true),
        ("ui.theme", "3", false),
        ("ui.text.hinting", "\"full\"", true),
        ("ui.text.hinting", "\"most\"", false),
        ("ui.nothing", "1", false),
    ] {
        let value = json::parse(value.as_bytes(), 1).unwrap();
        let before = own.clone();
        assert_eq!(own.set(name, &value), is_one, "{name}");
        assert_eq!(own != before, is_one, "{name}");
        assert_eq!(own.value(name) == value, is_one, "{name}");
    }
    assert_eq!(own.value("ui.nothing"), Value::Null);
    assert_eq!(own.few("ui.text.hinting"), ["none", "slight", "full"]);
    assert_eq!(own.few("ui.scale"), Vec::<&str>::new());
    for (name, own) in [
        ("auto", None),
        ("dark", Some(Variant::Dark)),
        ("light", Some(Variant::Light)),
    ] {
        assert_eq!(read(&format!(r#"{{"ui.variant": "{name}"}}"#)).variant, own);
    }
    for (name, own) in [("auto", None), ("en", Some(Language::English))] {
        assert_eq!(read(&format!(r#"{{"ui.language": "{name}"}}"#)).language, own);
    }
    for (name, own) in [("auto", Renderer::Automatic), ("cpu", Renderer::Processor)] {
        assert_eq!(read(&format!(r#"{{"ui.renderer": "{name}"}}"#)).renderer, own);
    }
    assert_eq!(read(r#"{"ui.text.hinting": "full"}"#).hinting, Hinting::Full);
    for (name, own) in [("latest", Activity::Latest), ("off", Activity::Off)] {
        assert_eq!(read(&format!(r#"{{"ui.activity": "{name}"}}"#)).activity, own);
    }
    for (value, own) in [("0", Some(0.0)), ("\"sustain\"", None), ("1", Some(1.0))] {
        assert_eq!(
            read(&format!(r#"{{"ui.eg_plot.hold": {value}}}"#)).times.until,
            Until(own)
        );
    }
    assert_eq!(read(r#"{"ui.eg_plot.time": "sqrt"}"#).times.axis, Axis::Root);
}

#[test]
fn a_value_that_a_setting_does_not_have_leaves_that_alone_at_its_default() {
    let kinds = "not one of `auto`, `dark`, `light`";
    let (number, sides) = ("not a number above 0, or `unlimited`", "not two numbers above 0");
    for (name, value, expected) in [
        ("ui.theme", "7", "not a text"),
        ("ui.theme", "\"\"", "not a text"),
        ("ui.variant", "\"dim\"", kinds),
        ("ui.variant", "null", kinds),
        ("ui.renderer", "\"d3d12\"", "not one of `auto`, `cpu`, `gpu`"),
        ("ui.frame_rate", "0", number),
        ("ui.frame_rate", "-60", number),
        ("ui.frame_rate", "1e999", number),
        ("ui.frame_rate", "\"none\"", number),
        ("ui.text.hinting", "true", "not one of `none`, `slight`, `full`"),
        (
            "ui.text.subpixel",
            "\"RGB\"",
            "not one of `none`, `rgb`, `bgr`, `vrgb`, `vbgr`",
        ),
        ("ui.language", "\"de\"", "not one of `auto`, `en`, `ja`"),
        ("ui.scale", "0", "not a number above 0"),
        ("ui.scale", "\"2\"", "not a number above 0"),
        ("ui.size", "[1200]", sides),
        ("ui.size", "[1200, 760, 1]", sides),
        ("ui.size", "[1200, 0]", sides),
        ("ui.size", "1200", sides),
        ("ui.activity", "\"on\"", "not one of `latest`, `max`, `off`"),
        ("ui.eg_plot.hold", "-1", "not a number of 0 or more, or `sustain`"),
        (
            "ui.eg_plot.hold",
            "\"never\"",
            "not a number of 0 or more, or `sustain`",
        ),
        ("ui.eg_plot.time", "\"root\"", "not one of `sqrt`, `linear`"),
        ("ui.inspector.docked", "\"on\"", "not `true` or `false`"),
        ("ui.node_double_click", "true", "not one of `panel`, `inspector`"),
        ("ui.scope.periods", "0", "not a number above 0"),
        ("ui.spectrum.floor_db", "0", "not a number below 0"),
        ("ui.spectrum.floor_db", "60", "not a number below 0"),
        ("ui.spectrum.floor_db", "-1e999", "not a number below 0"),
    ] {
        let file = format!("{{\n  \"{name}\": {value},\n  \"ui.text.hinting\": \"full\"\n}}");
        let file = if name == "ui.text.hinting" {
            format!("{{\n  \"{name}\": {value}\n}}")
        } else {
            file
        };
        let (settings, wrong) = Settings::read(file.as_bytes()).unwrap();
        let hinting = if name == "ui.text.hinting" {
            Hinting::None
        } else {
            Hinting::Full
        };
        let expected_settings = Settings {
            hinting,
            ..Settings::default()
        };
        assert_eq!(settings, expected_settings, "{file}");
        let [
            Error {
                line,
                column,
                pointer,
                message,
            },
        ] = &wrong[..]
        else {
            panic!("{wrong:?}")
        };
        assert_eq!(
            (*line, *column, pointer.as_str(), message.as_str()),
            (2, 3, &*format!("/{name}"), expected)
        );
    }
    // And a file that is none has nothing at all.
    let error = Settings::read(b"{\n  \"ui.theme\": city\n}").unwrap_err();
    assert_eq!((error.line, error.column, error.pointer.as_str()), (2, 15, ""));
    assert_eq!(Settings::read(b"[]").unwrap_err().message, "not an object");
}

#[test]
fn a_file_has_what_is_changed_and_keeps_what_others_have_written() {
    let after = |file: &str, settings: &Settings, before: &Settings| {
        let value = json::parse(file.as_bytes(), 8).unwrap();
        let put = settings.put_into(value.as_object().map_or_else(Object::new, Object::clone).iter(), before);
        json::write_canonical(&Value::Object(put))
    };
    let default = Settings::default();
    let mut own = default.clone();
    (own.variant, own.frame_rate, own.theme) = (Some(Variant::Light), Some(120.0), "own".to_owned());
    // What is as it is without a file is not written, and neither is what has not been changed.
    assert_eq!(after("{}", &default, &default), "{}");
    let expected = r#"{"ui.frame_rate":120,"ui.theme":"own","ui.variant":"light"}"#;
    assert_eq!(after("{}", &own, &default), expected);
    assert_eq!(read(expected), own);
    // Another editor has written something meanwhile, of this version or of another one.
    let file = r#"{"ui.later": {"a": 1}, "ui.variant": "dark", "ui.text.hinting": "full"}"#;
    let expected =
        r#"{"ui.frame_rate":120,"ui.later":{"a":1},"ui.text.hinting":"full","ui.theme":"own","ui.variant":"light"}"#;
    assert_eq!(after(file, &own, &default), expected);
    // Back to what it is without, it goes; and what somebody has written wrongly stays until it is changed.
    let file = r#"{"ui.variant": "light", "ui.theme": 7}"#;
    let mut dark = own.clone();
    dark.variant = Some(Variant::Dark);
    assert_eq!(after(file, &dark, &own), r#"{"ui.theme":7}"#);
    assert_eq!(
        after(file, &own, &default),
        r#"{"ui.frame_rate":120,"ui.theme":"own","ui.variant":"light"}"#
    );
    // The members stay in the order in which they are, and new ones come last.
    let value = json::parse(br#"{"z": 1, "ui.theme": "x", "a": 2}"#, 8).unwrap();
    let put = own.put_into(value.as_object().unwrap().iter(), &default);
    let names: Vec<&str> = put.iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["z", "ui.theme", "a", "ui.variant", "ui.frame_rate"]);
}

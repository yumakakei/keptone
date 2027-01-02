// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! Themes and the display's grid (docs/UI.md §2.5, §6b).

mod drawn;

use core::fmt::Write as _;
use core::time::Duration;

use drawn::{Drawn, codes_of};
use keptone_host::plugin::Plugin;
use keptone_platform::Modifiers;
use keptone_render::colour::Colour;
use keptone_render::outline::Stripes;
use keptone_render::scene::Rect;
use keptone_ui::contrast::{Contrast, contrasts};
use keptone_ui::grid::Grid;
use keptone_ui::members::Error;
use keptone_ui::overview::places_of;
use keptone_ui::paint::Style;
use keptone_ui::text::{Face, Hinting, Text};
use keptone_ui::theme::{Backdrop, Family, Labels, Meters, Numbers, Theme, Variant};

/// The built-in themes, each by its name and its variant.
fn every() -> Vec<(&'static str, Variant)> {
    let both = [Variant::Dark, Variant::Light];
    Theme::names()
        .flat_map(|name| both.map(|variant| (name, variant)))
        .collect()
}

/// The file of one of them.
fn file(name: &str, variant: Variant) -> String {
    let more = if variant == Variant::Light { "-light" } else { "" };
    let themes = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/themes");
    std::fs::read_to_string(format!("{themes}/{name}{more}.keptone-theme")).unwrap()
}

/// What is wrong with a file: where, with which member, and what.
fn wrong(file: &str) -> (usize, usize, String, String) {
    let Error {
        line,
        column,
        pointer,
        message,
    } = Theme::read(file.as_bytes(), "own").unwrap_err();
    (line, column, pointer, message)
}

#[test]
fn the_built_in_themes_are_as_their_files_say() {
    assert_eq!(every().len(), 6);
    for (name, variant) in every() {
        let file = file(name, variant);
        let (theme, others) = Theme::read(file.as_bytes(), "another").unwrap();
        assert_eq!((theme.name.as_str(), theme.variant, others.len()), (name, variant, 0));
        assert_eq!(Theme::built_in(name, variant), Some(theme.clone()));
        assert_eq!(theme.write(), file);
    }
    assert_eq!(Theme::built_in("another", Variant::Dark), None);
    let membrane = Theme::membrane();
    assert_eq!(membrane.accent, Colour::of_srgb([0x7f, 0xd9, 0xb5], 1.0));
    assert_eq!(membrane.operators[5], Colour::of_srgb([0xc5, 0xa6, 0xf0], 1.0));
    assert_eq!(membrane.carrier[1], Colour::of_srgb([0x8c, 0x7d, 0x6e], 1.0));
    assert_eq!(membrane.row_selected, Colour::of_srgb([0x2a, 0x23, 0x1c], 1.0));
    assert_eq!((membrane.radius, membrane.stroke), ([2.0, 2.0], [1.0, 2.0]));
    let night = Theme::built_in("city-night", Variant::Dark).unwrap();
    assert_eq!((night.title.as_str(), night.radius), ("City Night", [8.0, 14.0]));
    assert_eq!(night.families, [Family::Manrope, Family::DmMono]);
    let manners = (night.labels, night.backdrop, night.numbers, night.meters);
    let expected = (Labels::AsWritten, Backdrop::Skyline, Numbers::Compact, Meters::Bar);
    assert_eq!(manners, expected);
}

#[test]
fn whatever_a_built_in_theme_draws_is_told_from_what_lies_below_it() {
    for (name, variant) in every() {
        let every = contrasts(&Theme::built_in(name, variant).unwrap());
        assert_eq!(every.len(), 65);
        let low: Vec<_> = every.iter().filter(|contrast| contrast.is_low()).collect();
        assert!(low.is_empty(), "{name}, {variant:?}: {low:?}");
    }
}

#[test]
fn a_contrast_is_that_of_the_light_that_is_seen() {
    let of = |colours: &str| {
        let file = format!(r##"{{"base": "membrane", "colors": {{"ground": "#000000", {colours}}}}}"##);
        let theme = Theme::read(file.as_bytes(), "own").unwrap().0;
        contrasts(&theme)
    };
    let ratio = |every: &[Contrast], names: [&str; 2]| every.iter().find(|own| own.names == names).unwrap().ratio;
    // White on black, and the grey that WCAG's guides have as the darkest that is read on white.
    let every = of(r##""text": "#FFFFFF", "canvas": "#000000", "panel": "#FFFFFF", "text_secondary": "#767676""##);
    assert!((ratio(&every, ["text", "canvas"]) - 21.0).abs() < 1e-6);
    assert!((ratio(&every, ["text_secondary", "panel"]) - 4.54).abs() < 0.005);
    assert!((ratio(&every, ["text", "panel"]) - 1.0).abs() < 1e-6);
    let low = every.iter().filter(|contrast| contrast.is_low());
    let low: Vec<[&str; 2]> = low.map(|contrast| contrast.names).collect();
    assert!(
        low.contains(&["text", "panel"]) && !low.contains(&["text", "canvas"]),
        "{low:?}"
    );
    // Half of white over a grey is as bright as what comes through of that and the half itself, and half of black on a white
    // ground as what comes through of the ground.
    let (half, grey) = (128.0 / 255.0, ((128.0f64 / 255.0 + 0.055) / 1.055).powf(2.4));
    let seen = (1.0 - half) * grey + half;
    let over_grey = ratio(&of(r##""canvas": "#808080", "text": "#FFFFFF80""##), ["text", "canvas"]);
    assert!((over_grey - (seen + 0.05) / (grey + 0.05)).abs() < 1e-5, "{over_grey}");
    let file = br##"{"base": "membrane", "colors": {"ground": "#FFFFFF", "canvas": "#00000080", "text": "#000000"}}"##;
    let through = contrasts(&Theme::read(file, "own").unwrap().0);
    let through = ratio(&through, ["text", "canvas"]);
    assert!((through - (1.0 - half + 0.05) / 0.05).abs() < 1e-5, "{through}");
}

#[test]
fn a_file_goes_by_its_base_in_what_it_leaves_out() {
    let (theme, others) = Theme::read(
        br##"{"base": "city-night", "colors": {"accent": "#12345678"}}"##,
        "mine",
    )
    .unwrap();
    let mut expected = Theme::built_in("city-night", Variant::Dark).unwrap();
    expected.accent = Colour::of_srgb([0x12, 0x34, 0x56], 120.0 / 255.0);
    (expected.name, expected.title) = ("mine".to_owned(), "mine".to_owned());
    assert_eq!((&theme, others.len()), (&expected, 0));
    // Its variant is the base's of that name, and what it says itself comes before all.
    let file = r#"{"base": "membrane", "variant": "light", "name": "paper", "title": "Paper", "geometry": {"radius": 5.5},
        "type": {"numerals": "JetBrains Mono"}, "style": {"meters": "dot"}}"#;
    let (theme, _) = Theme::read(file.as_bytes(), "mine").unwrap();
    let mut expected = Theme::built_in("membrane", Variant::Light).unwrap();
    (expected.name, expected.title) = ("paper".to_owned(), "Paper".to_owned());
    (expected.radius[0], expected.families[1], expected.meters) = (5.5, Family::JetBrainsMono, Meters::Dot);
    assert_eq!(theme, expected);
    // What is written says all of it, without the base.
    let written = theme.write();
    assert!(!written.contains("base"));
    assert_eq!(Theme::read(written.as_bytes(), "another").unwrap().0, theme);
}

#[test]
fn what_no_theme_has_is_told_and_kept() {
    let file = r##"{"base": "membrane", "author": {"name": "K."}, "colors": {"glow": "#FFFFFF", "a/b~c": 1}, "style": {"x": []}}"##;
    let (theme, others) = Theme::read(file.as_bytes(), "own").unwrap();
    assert_eq!(others, ["/author", "/colors/glow", "/colors/a~1b~0c", "/style/x"]);
    let (again, told) = Theme::read(theme.write().as_bytes(), "own").unwrap();
    assert_eq!((again, told.len()), (theme, 4));
    // One that goes by a base has nothing of what that was read with, and a theme that has it is another.
    assert_ne!(
        Theme::read(br#"{"base": "membrane"}"#, "own").unwrap().0,
        Theme::read(file.as_bytes(), "own").unwrap().0
    );
}

#[test]
fn what_is_wrong_is_told_with_its_place() {
    let whole = file("membrane", Variant::Dark);
    let of_a_colour = "not a colour, as #RRGGBB or #RRGGBBAA has it";
    let of_a_length = "not a length, of 0 logical pixels or more";
    let six = "not six colours, as #RRGGBB or #RRGGBBAA has one";
    let missing = "is not there, and the theme has no `base` to go by";
    for (old, new, pointer, message) in [
        ("\"ground\"", "\"grounds\"", "/colors/ground", missing),
        ("#17130F", "17130F", "/colors/ground", of_a_colour),
        ("#17130F", "#17130", "/colors/ground", of_a_colour),
        ("#17130F", "#17130F0", "/colors/ground", of_a_colour),
        ("#17130F", "#17130G", "/colors/ground", of_a_colour),
        ("#17130F", "#+7130F", "/colors/ground", of_a_colour),
        ("#17130F", "#1713é", "/colors/ground", of_a_colour),
        ("\"#17130F\"", "7", "/colors/ground", of_a_colour),
        (
            "#17130F",
            "#17130FFE",
            "/colors/ground",
            "lets something through, where nothing lies below it",
        ),
        ("\"#C5A6F0\"", "\"#C5A6F0\", \"#C5A6F0\"", "/colors/operators", six),
        (", \"#C5A6F0\"", "", "/colors/operators", six),
        ("\"radius\": 2", "\"radius\": -2", "/geometry/radius", of_a_length),
        ("\"radius\": 2", "\"radius\": 1e999", "/geometry/radius", of_a_length),
        ("\"radius\": 2", "\"radius\": \"2\"", "/geometry/radius", of_a_length),
        ("\"stroke\"", "\"strokes\"", "/geometry/stroke", missing),
        ("\"colors\"", "\"colours\"", "/colors/ground", missing),
        (
            "\"colors\": {",
            "\"colors\": 1, \"more\": {",
            "/colors",
            "not an object",
        ),
        (
            "IBM Plex Sans",
            "Comic Sans",
            "/type/ui",
            "not one of the bundled families",
        ),
        ("\"plain\"", "\"waves\"", "/style/canvas", "not one that there is"),
        (
            "\"format\": 1",
            "\"format\": 2",
            "/format",
            "not 1, the only format that there is",
        ),
        ("\"dark\"", "\"dim\"", "/variant", "not `dark` or `light`"),
        ("\"title\": \"Membrane\"", "\"title\": \"\"", "/title", "not a text"),
        (
            "\"format\"",
            "\"base\": \"mine\", \"format\"",
            "/base",
            "not the name of a built-in theme",
        ),
    ] {
        assert!(whole.contains(old), "{old}");
        let (_, _, there, said) = wrong(&whole.replacen(old, new, 1));
        assert_eq!((there.as_str(), said.as_str()), (pointer, message), "{old} as {new}");
    }
    // The line and the column are those of the member, of its object where it is not there, and else of the file.
    let place = |file: &str| {
        let (line, column, ..) = wrong(file);
        [line, column]
    };
    assert_eq!(place(&whole.replacen("#E8C26A", "?", 1)), [25, 5]);
    assert_eq!(place(&whole.replacen("\"accent\"", "\"accents\"", 1)), [6, 3]);
    assert_eq!(place(&whole.replacen('}', "]", 1)), [26, 3]);
    assert_eq!(place(""), [1, 1]);
    assert_eq!(wrong("[]"), (1, 1, String::new(), "not an object".to_owned()));
    assert_eq!(
        place(&format!("\u{feff}{}", whole.replacen("#E8C26A", "?", 1))),
        [25, 5]
    );
    let nested = |deep: usize| {
        format!(
            "{{\"base\": \"membrane\", \"own\": {}{}}}",
            "[".repeat(deep),
            "]".repeat(deep)
        )
    };
    assert!(Theme::read(nested(63).as_bytes(), "own").is_ok());
    assert_eq!(
        wrong(&nested(64)).3,
        "arrays and objects nested deeper than json.max_depth"
    );
    let error = Theme::read(b"{\"variant\": 3}", "own").unwrap_err();
    assert_eq!(
        error.to_string(),
        "/variant: not `dark` or `light`, at line 1, column 2"
    );
    assert_eq!(Theme::read(b"nul", "own").unwrap_err().pointer, "");
}

#[test]
fn an_editor_has_the_colours_of_its_theme_alone() {
    // One whose every colour has red alone, each another one, so that whatever else is drawn is told by its green or blue.
    let whole = file("membrane", Variant::Dark);
    let mut parts = whole.split('#');
    let mut text = parts.next().unwrap().to_owned();
    for (n, part) in parts.enumerate() {
        write!(text, "#{:02X}0000{}", 9 * n + 20, &part[6..]).unwrap();
    }
    let (red, _) = Theme::read(text.as_bytes(), "own").unwrap();
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("red", 18).as_bytes()).unwrap();
    let is_red = |drawn: &mut Drawn, what: &str| {
        let other = drawn.picture().every().iter().position(|pixel| pixel & 0xffff != 0);
        assert_eq!(other, None, "{what}, the pixels one after another");
    };
    for size in [[1_200.0, 760.0], [860.0, 480.0]] {
        let mut drawn = Drawn::new(&plugin, size, 1.0);
        drawn.dress(&red);
        is_red(&mut drawn, "as it opens");
        // Over each of the places of a net, with what a click there opens.
        for x in (15..1_200u16).step_by(170).map(f64::from).filter(|x| *x < size[0]) {
            for y in (20..760u16).step_by(75).map(f64::from).filter(|y| *y < size[1]) {
                drawn.click([x, y]);
                drawn.go([x + 3.0, y]);
                is_red(&mut drawn, &format!("{x} {y}"));
            }
        }
    }
    // With an operator's panel, and with several operators selected.
    let mut drawn = Drawn::new(&plugin, [1_200.0, 760.0], 1.0);
    drawn.dress(&red);
    let before = drawn.frame().0.len();
    for wait in [1_000, 100] {
        drawn.press_after(Duration::from_millis(wait), drawn::OPERATOR, Modifiers::default());
        drawn.release(drawn::OPERATOR);
    }
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    drawn.press(drawn::LOWER, shift);
    drawn.release(drawn::LOWER);
    // Which has as much in it as the inspector.
    assert!(drawn.frame().0.len() > before + 500);
    is_red(&mut drawn, "with a panel");
}

#[test]
fn an_editor_goes_by_the_theme_that_it_is_given() {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("own", 18).as_bytes()).unwrap();
    for (name, variant) in every() {
        let mut drawn = Drawn::new(&plugin, [1_200.0, 760.0], 1.0);
        let theme = Theme::built_in(name, variant).unwrap();
        drawn.dress(&theme);
        let picture = drawn.picture();
        let [canvas, panel, accent] = codes_of(&theme, |theme| [theme.canvas, theme.panel, theme.accent]);
        let pixels = [[20.0, 430.0], [3.0, 3.0], [27.0, 26.0]].map(|at| picture.at(at));
        assert_eq!(pixels, [canvas, panel, accent], "{name}, {variant:?}");
        // The sign is as round as a node is: a disc, or a square with a corner of its own.
        let corner = picture.at([16.0, 15.0]);
        assert_eq!(corner == panel, theme.radius[1] > 8.0, "{name}, {variant:?}");
        assert_eq!(corner == accent, theme.radius[1] == 0.0, "{name}, {variant:?}");
        // The graph lies above what there is behind it.
        let [fill, rule, ground] = codes_of(&theme, |theme| [theme.carrier[0], theme.rule, theme.canvas]);
        let ([left, top, _, high], _) = places_of([1_200.0, 760.0], true);
        let node = [drawn::LOWER[0] + 48.0, drawn::LOWER[1] + 20.0];
        assert_eq!(picture.at(node), fill, "{name}, {variant:?}");
        let [dot, house] = [[left + 10.0, top + 10.0], [left + 14.0, top + high - 1.0]].map(|at| picture.at(at));
        assert_eq!(dot == rule, theme.backdrop == Backdrop::Dots, "{name}, {variant:?}");
        assert_eq!(
            house != ground,
            theme.backdrop == Backdrop::Skyline,
            "{name}, {variant:?}"
        );
    }
}

#[test]
fn labels_and_faces_are_the_theme_s_own() {
    let plugin = Plugin::new();
    plugin.load(drawn::state_of("own", 18).as_bytes()).unwrap();
    for (name, output, ratio, apart) in [
        ("membrane", "OUTPUT", "RATIO", 0.8),
        ("city-night", "Output", "Ratio", 0.0),
        ("ideal-compute", "OUTPUT", "RATIO", 0.8),
    ] {
        let mut drawn = Drawn::new(&plugin, [1_200.0, 760.0], 1.0);
        drawn.dress(&Theme::built_in(name, Variant::Dark).unwrap());
        drawn.frame();
        drawn.click(drawn::OPERATOR);
        drawn.go([1.0, 1.0]);
        let mut says = |face: Face, colour: fn(&Theme) -> Colour, apart: f64, left: f64, text: &str| {
            (100..260u16).any(|y| {
                drawn.has(|paint| {
                    let own = Style {
                        apart,
                        colour: colour(paint.theme),
                        ..paint.style(face, 11.0)
                    };
                    paint.words(own, [left, f64::from(y)], text);
                })
            })
        };
        // A label, in the family of words, and what a value does, in that of figures.
        assert!(
            says(Face::Sans, |theme| theme.text_secondary, apart, 883.0, output),
            "{name}"
        );
        assert!(
            !says(Face::Mono, |theme| theme.text_secondary, apart, 883.0, output),
            "{name}"
        );
        // A button's word stands in its middle, and the line between two buttons is one of both.
        let mut text = Text::new(Hinting::None, Stripes::None);
        let theme = Theme::built_in(name, Variant::Dark).unwrap();
        let letters = ratio.chars().map(|_| 0.5 * apart).sum::<f64>();
        let long = text.width(theme.cut(Face::Sans), 11.0, ratio) + letters;
        let left = 1_186.0 - 112.0 + 0.5 * (57.0 - long);
        assert!(
            says(Face::Sans, |theme| theme.accent_ink, 0.5 * apart, left, ratio),
            "{name}: {left}"
        );
    }
}

#[test]
fn edges_lie_on_the_display_s_pixels() {
    let grid = Grid(1.5);
    // Each edge for itself, so that what touches in the layout touches on the display.
    assert_eq!(grid.rect([1.0, 1.0, 1.0, 2.0]), Rect::new(2, 2, 3, 5));
    assert_eq!(grid.rect([2.0, 3.0, 5.0, 1.0]), Rect::new(3, 5, 11, 6));
    assert_eq!((grid.edge(-1.0), grid.edge(0.0)), (-2, 0));
    // A line is whole pixels wide, one at the least.
    assert_eq!([0.5, 1.0, 1.25, 3.0].map(|scale| Grid(scale).stroke(1.0)), [1, 1, 1, 3]);
    assert_eq!([0.5, 1.0, 1.25, 3.0].map(|scale| Grid(scale).stroke(2.0)), [1, 2, 3, 6]);
    assert_eq!(
        [0.0, 1e5, f64::MAX].map(|wide| Grid(1.5).stroke(wide)),
        [1, 65_536, 65_536]
    );
    // Its middle lies on a pixel's middle where it is odd, and on an edge where it is even.
    for scale in [1.0, 1.25, 1.5, 1.7, 2.0] {
        let grid = Grid(scale);
        for place in [0.0, 0.3, 7.0, 10.4, 55.5] {
            for stroke in 1..5 {
                let middle = grid.middle(place, stroke);
                let edge = middle - 0.5 * f64::from(stroke);
                assert!((edge - edge.round()).abs() < 1e-12 && (middle - scale * place).abs() <= 0.5 + 1e-12);
            }
        }
    }
}

// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The editor's text against the bundled fonts as Skrifa reads them
//! (docs/DESIGN.md §8.5): which letters there are, how long a line is, where each
//! letter lies, and what hinting and stripes change.

use keptone_render::colour::Colour;
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::members::Named;
use keptone_ui::text::{Cut, Face, Hinting, Text, Weight};
use keptone_ui::theme::{Family, Theme};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};

const WHITE: Colour = Colour([1.0; 4]);
const WEIGHTS: [Weight; 3] = [Weight::Regular, Weight::Medium, Weight::Bold];
const SANS: Cut = Cut {
    family: Family::PlexSans,
    weight: Weight::Regular,
};
const MONO: Cut = Cut {
    family: Family::PlexMono,
    weight: Weight::Regular,
};
const ENGLISH: &str = "Quick brown fox jumps over the lazy dog 0123456789 (−18.81 dB) β ×2.10 → 1";
const JAPANESE: &str =
    "音色を保存しました。「元に戻す」・フィードバックの深さ、鍵盤、変調、周波数、出力レベル、設定、検索";

fn file(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The files of each family, the one of its regular weight first.
fn files(family: Family) -> &'static [&'static str] {
    match family {
        Family::PlexSans => &["IBMPlexSans[wdth,wght].ttf"],
        Family::PlexSansJp => &["IBMPlexSansJP-Regular.ttf"],
        Family::PlexMono => &["IBMPlexMono-Regular.ttf", "IBMPlexMono-Medium.ttf"],
        Family::Manrope => &["Manrope[wght].ttf"],
        Family::DmMono => &["DMMono-Regular.ttf", "DMMono-Medium.ttf"],
        Family::SpaceGrotesk => &["SpaceGrotesk[wght].ttf"],
        Family::JetBrainsMono => &["JetBrainsMono[wght].ttf"],
    }
}

/// Every family.
fn families() -> impl Iterator<Item = Family> {
    Family::ALL.iter().map(|(family, _)| *family)
}

/// Whether its letters are all as wide as one another.
fn is_even(family: Family) -> bool {
    matches!(family, Family::PlexMono | Family::DmMono | Family::JetBrainsMono)
}

/// What a line of text draws from a place on.
fn drawn(text: &mut Text, cut: Cut, size: f32, at: [f64; 2], line: &str) -> (Vec<Shape>, f64) {
    let mut scene = Scene::new(Rect::new(-10_000, -10_000, 10_000, 10_000));
    let end = text.draw(&mut scene, cut, size, at, line, WHITE);
    (scene.shapes().to_vec(), end)
}

#[test]
fn every_family_has_the_letters_of_english_and_of_japanese() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let kana = ('ぁ'..='ゖ').chain('ァ'..='ヺ');
    let every: Vec<char> = (' '..='~')
        .chain(ENGLISH.chars())
        .chain(JAPANESE.chars())
        .chain(kana)
        .collect();
    for family in families() {
        for weight in WEIGHTS {
            let cut = Cut { family, weight };
            for character in &every {
                assert!(text.has(cut, *character), "{cut:?} has no {character}");
            }
            assert!(!text.has(cut, '\u{10ffff}'));
        }
        // Those of English by itself.
        for name in files(family) {
            let bytes = file(name);
            let own = FontRef::new(&bytes).unwrap().charmap();
            let missing: String = (' '..='~').filter(|character| own.map(*character).is_none()).collect();
            assert_eq!(missing, "", "{name}");
        }
    }
}

#[test]
fn a_theme_says_which_font_a_face_is() {
    let mut theme = Theme::membrane();
    let every = [
        (Face::Sans, Family::PlexSans, Weight::Regular),
        (Face::SansMedium, Family::PlexSans, Weight::Medium),
        (Face::SansBold, Family::PlexSans, Weight::Bold),
        (Face::Mono, Family::PlexMono, Weight::Regular),
        (Face::MonoMedium, Family::PlexMono, Weight::Medium),
    ];
    for (face, family, weight) in every {
        assert_eq!(theme.cut(face), Cut { family, weight });
    }
    theme.families = [Family::Manrope, Family::DmMono];
    let cuts = [Face::SansBold, Face::Mono].map(|face| theme.cut(face).family);
    assert_eq!(cuts, theme.families);
}

#[test]
fn no_bundled_font_has_cubic_curves() {
    struct Quadratic;
    impl OutlinePen for Quadratic {
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
            panic!("a cubic curve");
        }
        fn close(&mut self) {}
    }
    let mut count = 0;
    for name in families().flat_map(files) {
        let bytes = file(name);
        let font = FontRef::new(&bytes).unwrap();
        for (_, outline) in font.outline_glyphs().iter() {
            let settings = DrawSettings::unhinted(Size::new(16.0), LocationRef::default());
            outline.draw(settings, &mut Quadratic).unwrap();
            count += 1;
        }
    }
    assert!(count > 16_000, "{count}");
}

/// How long a line is by the fonts themselves at their regular weight: each letter by the first of some that has it.
fn long(fonts: &[&FontRef<'_>], size: f32, line: &str) -> f64 {
    let advance = |character: char| {
        let from = fonts
            .iter()
            .find(|font| font.charmap().map(character).is_some())
            .unwrap();
        let id = from.charmap().map(character).unwrap();
        let place = from.axes().location([("wght", 400.0)]);
        let metrics = from.glyph_metrics(Size::new(size), LocationRef::from(&place));
        f64::from(metrics.advance_width(id).unwrap())
    };
    line.chars().map(advance).sum()
}

#[test]
fn a_line_is_as_long_as_the_fonts_say_however_it_is_hinted() {
    let size = 13.5;
    let line = format!("{ENGLISH}{JAPANESE}");
    for family in families() {
        // What it has no letter for comes from the families of IBM's, the one that is like it first.
        let like_it = if is_even(family) {
            Family::PlexMono
        } else {
            Family::PlexSans
        };
        let every = [family, like_it, Family::PlexSans, Family::PlexSansJp].map(|family| file(files(family)[0]));
        let every = every.each_ref().map(|bytes| FontRef::new(bytes).unwrap());
        let expected = long(&every.each_ref(), size, &line);
        let cut = Cut {
            family,
            weight: Weight::Regular,
        };
        for hinting in [Hinting::None, Hinting::Slight, Hinting::Full] {
            let mut text = Text::new(hinting, Stripes::None);
            assert!(
                (text.width(cut, size, &line) - expected).abs() < 1e-9,
                "{family:?}, {hinting:?}"
            );
            let (_, end) = drawn(&mut text, cut, size, [5.25, 40.0], &line);
            assert!((end - 5.25 - expected).abs() < 1e-9, "{family:?}, {hinting:?}");
        }
        let mut text = Text::new(Hinting::None, Stripes::None);
        let once = text.width(cut, size, ENGLISH);
        assert!((text.width(cut, 2.0 * size, ENGLISH) - 2.0 * once).abs() < 1e-4 * once);
    }
}

#[test]
fn a_bolder_cut_has_more_ink_and_figures_that_are_even_stay_so() {
    let size = 13.5;
    for family in families().filter(|family| *family != Family::PlexSansJp) {
        let ink = WEIGHTS.map(|weight| {
            let (mut text, cut) = (Text::new(Hinting::None, Stripes::None), Cut { family, weight });
            let one = text.width(cut, size, "1");
            let alike = |c: char| (text.width(cut, size, &c.to_string()) - one).abs() < 1e-9;
            assert_eq!(
                "0123456789 .-WMil".chars().all(alike),
                is_even(family),
                "{family:?}, {weight:?}"
            );
            drawn(&mut text, cut, size, [0.0, 20.0], "0123456789");
            let words = text.masks().words().iter();
            words.map(|word| u64::from(word & 1023)).sum::<u64>()
        });
        assert!(ink[1] > ink[0] + ink[0] / 30, "{family:?}: {ink:?}");
        // Those that come in two weights alone have the heavier one for bold.
        if files(family).len() == 2 {
            assert_eq!(ink[2], ink[1], "{family:?}");
        } else {
            assert!(ink[2] > ink[1] + ink[1] / 30, "{family:?}: {ink:?}");
        }
    }
}

#[test]
fn what_a_family_lacks_is_as_heavy_as_the_rest() {
    let mask = |cut: Cut, character: char| {
        let mut text = Text::new(Hinting::None, Stripes::None);
        drawn(&mut text, cut, 40.0, [0.0, 50.0], &character.to_string());
        text.masks().words().to_vec()
    };
    let mut lacks = 0;
    for family in families() {
        let has = |family: Family, character: char| {
            let bytes = file(files(family)[0]);
            FontRef::new(&bytes).unwrap().charmap().map(character).is_some()
        };
        for character in "βκ→−×±∞√αЖ".chars().filter(|character| !has(family, *character)) {
            let like_it = if is_even(family) && has(Family::PlexMono, character) {
                Family::PlexMono
            } else {
                Family::PlexSans
            };
            let masks = WEIGHTS.map(|weight| {
                let [own, rest] = [family, like_it].map(|family| mask(Cut { family, weight }, character));
                assert_eq!(own, rest, "{character} of {family:?}, {weight:?}");
                own
            });
            // Which is another one for each weight that there is.
            assert!(masks[0] != masks[1], "{character} of {family:?}");
            lacks += 1;
        }
    }
    assert!(lacks > 3, "{lacks}");
}

#[test]
fn a_letter_lies_at_the_nearest_quarter_of_a_pixel() {
    let bytes = file("IBMPlexSans[wdth,wght].ttf");
    let font = FontRef::new(&bytes).unwrap();
    let mut text = Text::new(Hinting::None, Stripes::None);
    for (size, character) in [(11.0f32, 'g'), (24.0, 'Q'), (48.5, 'f')] {
        let id = font.charmap().map(character).unwrap();
        let bounds = font
            .glyph_metrics(Size::new(size), LocationRef::default())
            .bounds(id)
            .unwrap();
        for (x, quarters) in [
            (7.0, 28.0),
            (7.1, 28.0),
            (7.13, 29.0),
            (7.5, 30.0),
            (7.8, 31.0),
            (7.9, 32.0),
            (-0.3, -1.0),
        ] {
            let (shapes, _) = drawn(&mut text, SANS, size, [x, 30.4], &character.to_string());
            let [shape] = shapes[..] else {
                panic!("{} shapes", shapes.len())
            };
            let place = quarters / 4.0;
            let drawn = shape.bounds();
            // The pixels that the font's own box touches, a hair more where an edge lies on one's side.
            let near = |side: i32, exact: f64| f64::from(side) >= exact - 1e-4 && f64::from(side) <= exact + 1.0001;
            assert!(
                near(-drawn.left, -(place + f64::from(bounds.x_min))),
                "{character} at {x}: {drawn:?}"
            );
            assert!(
                near(drawn.right, place + f64::from(bounds.x_max)),
                "{character} at {x}: {drawn:?}"
            );
            assert!(
                near(-drawn.top, -(30.0 - f64::from(bounds.y_max))),
                "{character} at {x}: {drawn:?}"
            );
            assert!(
                near(drawn.bottom, 30.0 - f64::from(bounds.y_min)),
                "{character} at {x}: {drawn:?}"
            );
        }
    }
}

#[test]
fn a_mask_is_made_once_and_a_space_has_none() {
    let mut text = Text::new(Hinting::None, Stripes::Rgb);
    let (shapes, _) = drawn(&mut text, MONO, 12.0, [0.0, 20.0], "74 74");
    assert_eq!(shapes.len(), 4);
    let words = text.masks().words().len();
    let (again, _) = drawn(&mut text, MONO, 12.0, [0.0, 20.0], "74 74");
    assert_eq!((again, text.masks().words().len()), (shapes, words));
    // What no font has is drawn as a letter that stands for it.
    assert_eq!(drawn(&mut text, SANS, 12.0, [0.0, 20.0], "\u{10ffff}").0.len(), 1);
    assert!(text.masks().words().len() > words);
}

#[test]
fn hinting_and_stripes_change_the_masks_and_nothing_else() {
    let words = |hinting: Hinting, stripes: Stripes, line: &str| {
        let mut text = Text::new(hinting, stripes);
        let (shapes, _) = drawn(&mut text, SANS, 12.0, [0.0, 20.0], line);
        (shapes.len(), text.masks().words().to_vec())
    };
    let plain = words(Hinting::None, Stripes::None, JAPANESE);
    let every = [
        words(Hinting::Slight, Stripes::None, JAPANESE),
        words(Hinting::Full, Stripes::None, JAPANESE),
        words(Hinting::None, Stripes::Rgb, JAPANESE),
        words(Hinting::None, Stripes::VerticalBgr, JAPANESE),
        words(Hinting::Full, Stripes::Rgb, JAPANESE),
    ];
    for (n, other) in every.iter().enumerate() {
        assert_eq!(other.0, plain.0);
        assert!(
            other.1 != plain.1 && every[..n].iter().all(|before| before.1 != other.1),
            "{n}"
        );
    }
    // Without stripes a pixel's three shares are one.
    assert!(
        plain
            .1
            .iter()
            .all(|word| word & 1023 == word >> 10 & 1023 && word & 1023 == word >> 20)
    );
    // Slight hinting puts the foot of a letter without a curve below on the line: no pixel under it is touched.
    let mut text = Text::new(Hinting::Slight, Stripes::None);
    let (shapes, _) = drawn(&mut text, SANS, 12.0, [0.0, 20.0], "HEKLMN");
    assert!(shapes.iter().all(|shape| shape.bounds().bottom == 20));
    // Full hinting puts each letter on whole pixels, so that a line has one mask of each.
    let mut text = Text::new(Hinting::Full, Stripes::None);
    drawn(&mut text, SANS, 12.0, [0.3, 20.0], "l");
    let once = text.masks().words().len();
    drawn(&mut text, SANS, 12.0, [0.3, 20.0], "llllllll");
    assert_eq!(text.masks().words().len(), once);
}

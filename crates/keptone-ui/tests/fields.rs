// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What a field shows (docs/UI.md §4.1), whatever its value is: everything within it, nothing on anything else, and a
//! number only as a whole.

use keptone_host::parameters::Parameter;
use keptone_model::id::{Area, PartParameter};
use keptone_model::part::Part;
use keptone_model::settings::Settings;
use keptone_render::colour::Colour;
use keptone_render::cpu::Canvas;
use keptone_render::outline::Stripes;
use keptone_render::scene::{Rect, Scene, Shape};
use keptone_ui::fields::{Fields, LINE, SMALL, TALL};
use keptone_ui::grid::Grid;
use keptone_ui::meaning::Terms;
use keptone_ui::paint::Paint;
use keptone_ui::places::Places;
use keptone_ui::text::{Hinting, Text};
use keptone_ui::theme::Theme;
use keptone_ui::words::Language;

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// A theme whose accent only the line of a value has.
fn theme() -> Theme {
    let mut theme = Theme::membrane();
    theme.accent = ACCENT;
    theme
}

const ACCENT: Colour = Colour([0.0, 1.0, 0.0, 1.0]);

/// The shapes of a value's field.
fn drawn(text: &mut Text, place: [f64; 4], scale: f64, part: &Part, parameter: PartParameter) -> Vec<Shape> {
    let (theme, terms) = (theme(), Terms::new(&Settings::default(), 440.0, 0.0).unwrap());
    let far = Rect::new(-10_000, -10_000, 10_000, 10_000);
    let (mut scene, mut places) = (Scene::new(far), Places::default());
    let mut paint = Paint {
        scene: &mut scene,
        text,
        theme: &theme,
        grid: Grid(scale),
        language: Language::English,
        lives: &mut Vec::new(),
    };
    let mut fields = Fields {
        paint: &mut paint,
        places: &mut places,
        view: place,
        number: 0,
        part,
        selected: &[],
        terms: Some(&terms),
        open: None,
        pull: None,
    };
    fields.value(place, "NAME", parameter);
    scene.shapes().to_vec()
}

/// The places of the letters, which are higher than a line and narrower than a field.
fn letters(shapes: &[Shape], scale: f64) -> Vec<Rect> {
    let most = Grid(scale).stroke(16.0);
    let is_one = |rect: &Rect| rect.right - rect.left < most && (4..most).contains(&(rect.bottom - rect.top));
    // The field's own come first: four corners, and what lies between them.
    let from = shapes.iter().position(|shape| is_one(&shape.bounds())).unwrap_or(0);
    shapes[from..].iter().map(Shape::bounds).filter(is_one).collect()
}

#[test]
fn everything_of_a_field_lies_within_it() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let own = PartParameter::all(6).filter(|own| matches!(own.area(), Area::Voice | Area::Function));
    for parameter in own.filter(|own| own.number() < 21 || own.number() >= 126 || own.area() == Area::Function) {
        let (least, most) = Parameter::Part(0, parameter).range();
        for value in [least, most, 0.501 * most, 12.345_678, -7.5, 1e7, -1.234e30] {
            let mut part = Part::initial(true);
            if !part.set_value(parameter, value) {
                continue;
            }
            for (size, scale) in [
                ([100.0, TALL], 1.0),
                ([153.0, TALL], 1.5),
                ([312.0, TALL], 1.0),
                ([73.5, SMALL], 1.0),
                ([73.5, SMALL], 2.0),
                ([73.5, LINE], 1.0),
            ] {
                let place = [10.0, 20.0, size[0], size[1]];
                let shapes = drawn(&mut text, place, scale, &part, parameter);
                let field = Grid(scale).rect(place);
                let name = parameter.name();
                for shape in &shapes {
                    let bounds = shape.bounds();
                    assert_eq!(bounds.within(field), bounds, "{name} at {value} in {size:?}");
                }
                // Side by side, a pixel's edge of one on another at the most.
                let letters = letters(&shapes, scale);
                for (n, one) in letters.iter().enumerate() {
                    for other in &letters[..n] {
                        let both = one.within(*other);
                        let is_clear = both.right - both.left <= 1 || both.top >= both.bottom;
                        assert!(is_clear, "{name} at {value} in {size:?}: {one:?} on {other:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn what_a_value_does_is_shown_whole_or_not_at_all() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let level = named("voice.op1.output_level");
    let mut part = Part::initial(true);
    let mut count = |part: &Part, wide: f64| {
        let shapes = drawn(&mut text, [0.0, 0.0, wide, TALL], 1.0, part, level);
        // Below the name.
        let below = letters(&shapes, 1.0).into_iter().filter(|letter| letter.top >= 24);
        below.count()
    };
    // Two figures, and `0.00 dB` without its blank and its point, which is lower than a letter: 18 pixels and 47 with 6
    // between them, and 9 on either side.
    assert_eq!([200.0, 89.0, 88.0].map(|wide| count(&part, wide)), [2 + 5, 2 + 5, 2]);
    // What the value has more, the other has less: `98.765` and `−0.06 dB`, whose sign is as low as the point.
    assert!(part.set_value(level, 98.765));
    assert_eq!([200.0, 132.0, 130.0].map(|wide| count(&part, wide)), [5 + 5, 5 + 5, 5]);
}

#[test]
fn as_much_is_shown_as_there_is_room_for() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let mut count = |place: [f64; 2], name: &str, value: f64, from: i32| {
        let mut part = Part::initial(true);
        assert!(part.set_value(named(name), value));
        let shapes = drawn(&mut text, [0.0, 0.0, place[0], place[1]], 1.0, &part, named(name));
        let below = letters(&shapes, 1.0).into_iter().filter(|letter| letter.top >= from);
        below.count()
    };
    // Of several things that a value does the first alone where the second has no room: `×14.00` after `14`, and
    // `6160.0 Hz` where it has.
    let coarse = "voice.op1.coarse";
    assert_eq!(count([100.0, TALL], coarse, 14.0, 24), 2 + 5);
    assert_eq!(count([170.0, TALL], coarse, 14.0, 24), 2 + 5 + 7);
    // Below the name and the value of a lower field, and none in a field of one line.
    let rate = "voice.op1.eg.level.1";
    assert_eq!(count([73.5, SMALL], rate, 99.0, 18), 5);
    assert_eq!(count([73.5, LINE], rate, 99.0, 18), 0);
    // `NAME` and five figures with a point, for which there is no room but in smaller letters.
    assert_eq!(count([90.0, LINE], rate, 98.765, 0), 4 + 5);
}

#[test]
fn a_field_s_line_says_how_much_of_the_scale_there_is() {
    let mut text = Text::new(Hinting::None, Stripes::None);
    let place = [0.0, 0.0, 118.0, TALL];
    for (name, value, line) in [
        ("voice.op1.output_level", 0.0, None),
        ("voice.op1.output_level", 49.5, Some([9, 59])),
        ("voice.op1.output_level", 1e9, Some([9, 109])),
        ("voice.op1.detune", 14.0, Some([59, 109])),
        ("voice.op1.detune", 0.0, Some([9, 59])),
        ("voice.oscillator_sync", 1.0, Some([9, 109])),
    ] {
        let mut part = Part::initial(true);
        assert!(part.set_value(named(name), value));
        let shapes = drawn(&mut text, place, 1.0, &part, named(name));
        // The row of pixels amid the line.
        let mut canvas = Canvas::new(118, 54);
        canvas.draw(&shapes, text.masks().words(), Rect::new(0, 0, 118, 54));
        let row = &canvas.pixels()[47 * 118..48 * 118];
        let is_own = |pixel: &u32| *pixel == 0xff00_ff00;
        let own = row.iter().position(is_own).zip(row.iter().rposition(is_own));
        assert_eq!(own.map(|(first, last)| [first, last + 1]), line, "{name} at {value}");
    }
}

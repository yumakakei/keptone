// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The controls by which the editor shows and changes a part's values (docs/UI.md §4.1): a field with a value, what it
//! does and how much of its scale it has, the buttons of the few that there are to choose from, and a switch.

use crate::meaning::{self, Quantity, Terms};
use crate::paint::{Paint, Style};
use crate::pictures::{self, Picture};
use crate::places::{Places, Target};
use crate::plot::Pull;
use crate::text::Face;
use crate::words::Language;
use keptone_host::parameters::Parameter;
use keptone_host::text::number;
use keptone_math::MinMax;
use keptone_model::graph::Graph;
use keptone_model::id::{Kind, PartParameter};
use keptone_model::part::Part;
use keptone_render::colour::Colour;

/// How high a field is that has its name, and below that its value and what it does.
pub const TALL: f64 = 54.0;
/// How high one is that has its name and its value, and what that does below them.
pub const SMALL: f64 = 44.0;
/// How high one is that has its name and its value alone, and a button.
pub const LINE: f64 = 26.0;

/// The line that says how much of its scale a value has.
const SCALE: f64 = 2.0;

/// How what there is to choose from looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faces {
    /// By words.
    Words(&'static [&'static str]),
    /// The curves of the keyboard's scaling, on the left side of its break point or on the right one.
    Curves(Side),
    /// The LFO's waves.
    Waves,
}

/// A side of a break point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The lower keys'.
    Left,
    /// The upper keys'.
    Right,
}

/// What the controls of a part are drawn by, and where the pointer finds them.
#[derive(Debug)]
pub struct Fields<'a, 'b> {
    /// How they are drawn.
    pub paint: &'a mut Paint<'b>,
    /// Where they are noted.
    pub places: &'a mut Places,
    /// The part of the window within which they are seen.
    pub view: [f64; 4],
    /// The part's number, and what it has.
    pub number: u16,
    /// The same.
    pub part: &'a Part,
    /// The operators that are selected, the one last whose values are shown.
    pub selected: &'a [usize],
    /// What the numbers beside the values take.
    pub terms: Option<&'a Terms>,
    /// The value whose popover is open.
    pub open: Option<Parameter>,
    /// The point of a plot that a user holds.
    pub pull: Option<Pull>,
}

impl Fields<'_, '_> {
    /// The graph that the part plays, of as many operators as do, or of all where nobody knows how many that are.
    pub(crate) fn graph(&self) -> Graph {
        let whole = || self.part.patch.graph().into_owned();
        self.terms.map_or_else(whole, |terms| terms.graph_of(self.part))
    }

    /// Draws something within a view of its own, by which the pointer finds it as well.
    pub(crate) fn within(&mut self, view: [f64; 4], draw: impl FnOnce(&mut Fields<'_, '_>)) {
        let Self {
            number,
            part,
            selected,
            terms,
            open,
            pull,
            ..
        } = *self;
        let places = &mut *self.places;
        self.paint.within(view, |paint| {
            draw(&mut Fields {
                paint,
                places,
                view,
                number,
                part,
                selected,
                terms,
                open,
                pull,
            });
        });
    }

    /// What each of the other operators that are selected has of a parameter that is one of theirs, with its number.
    pub(crate) fn others(&self, parameter: PartParameter) -> Vec<(usize, f64)> {
        let others = meaning::others(parameter, self.selected).into_iter();
        others
            .filter_map(|(operator, own)| Some((operator, self.part.value(own)?)))
            .collect()
    }

    /// The least and the most that they have of it: none where all of them have the same.
    fn apart(&self, parameter: PartParameter) -> Option<[f64; 2]> {
        let own = self.part.value(parameter)?;
        let ends = self
            .others(parameter)
            .iter()
            .fold([own; 2], |[least, most], (_, value)| {
                [least.at_most(*value), most.at_least(*value)]
            });
        (ends[0] < ends[1]).then_some(ends)
    }

    /// A value in a field, whose height says how much of it there is: its name, itself, what it does, and how much of its
    /// scale it has. What is on or off is so by a click on the field.
    pub fn value(&mut self, place: [f64; 4], name: &'static str, parameter: PartParameter) {
        let Some(value) = self.part.value(parameter) else {
            return;
        };
        let own = Parameter::Part(self.number, parameter);
        let is_switch = parameter.kind() == Kind::Switch;
        let target = if is_switch {
            Target::Switch(own)
        } else {
            Target::Value(own)
        };
        self.places.note_within(self.view, place, target);
        let border = match self.places.touches(target) {
            _ if self.open == Some(own) => self.paint.theme.accent,
            [_, true] => self.paint.theme.accent,
            [true, false] => self.paint.theme.text_secondary,
            _ => self.paint.theme.rule,
        };
        self.paint.field(place, border);
        let [left, top, wide, high] = place;
        let apart = self.apart(parameter);
        let text = match apart {
            Some(_) => "\u{2014}".to_owned(),
            None if is_switch => self.paint.language.known(own.text(value)),
            None => meaning::shown(own, value),
        };
        let is_tall = high >= TALL;
        let aside = if is_tall { 9.0 } else { 7.0 };
        let (from, to) = (left + aside, left + wide - aside);
        let name = &self.paint.named(name);
        if is_tall {
            self.paint.cut(self.paint.label(), [from, top + 18.0, to - from], name);
            let style = self.paint.style(Face::Mono, 15.0);
            let own = self.paint.width(style, &text);
            let line = top + high - 15.0;
            self.paint.cut(style, [from, line, to - from], &text);
            let room = to - from - own - 6.0;
            if apart.is_none() {
                self.does([to, line, room], parameter);
            }
        } else {
            let label = self.paint.beside(Face::Mono, 11.0);
            let line = if high >= SMALL { top + 16.0 } else { top + 16.5 };
            self.paint.cut(label, [from, line, to - from], name);
            let room = to - from - self.paint.width(label, name) - 4.0;
            // Smaller where it has more figures than there is room for.
            let sizes = [13.0, 11.0].map(|size| self.paint.style(Face::Mono, size));
            let is_wide = self.paint.width(sizes[0], &text) > room;
            self.paint
                .cut_before(sizes[usize::from(is_wide)], [to, line, room], &text);
            if high >= SMALL && apart.is_none() {
                self.does([to, top + 32.0, to - from], parameter);
            }
        }
        // Of several the line goes from the one that has the least to the one that has the most.
        let share = apart.map_or_else(|| share_of(own, value), |ends| ends.map(|end| on_scale(own, end)));
        let below = top + high - if is_tall { 8.0 } else { 6.0 };
        let track = to - from;
        self.paint.level([from, below, track, SCALE], self.paint.theme.rule);
        let [begin, end] = share.map(|share| share.mul_add(track, from));
        self.paint
            .level([begin, below, end - begin, SCALE], self.paint.theme.accent);
    }

    /// A value alone in a table's cell, in a style of its own: a field is to be seen there only while the pointer has to do
    /// with it, or its popover is open.
    pub fn cell(&mut self, [left, top, wide, high]: [f64; 4], parameter: PartParameter, style: Style) {
        let Some(value) = self.part.value(parameter) else {
            return;
        };
        let own = Parameter::Part(self.number, parameter);
        let target = Target::Value(own);
        let place = [left - 6.0, top + 1.0, wide + 6.0, high - 2.0];
        // The whole of the row's height is the value's.
        self.places
            .note_within(self.view, [left - 6.0, top, wide + 6.0, high], target);
        let theme = self.paint.theme;
        let border = match self.places.touches(target) {
            [_, true] => Some(theme.accent),
            _ if self.open == Some(own) => Some(theme.accent),
            [true, false] => Some(theme.text_secondary),
            _ => None,
        };
        if let Some(border) = border {
            self.paint.field(place, border);
        }
        self.paint.cut(style, [left, top + 16.0, wide - 4.0], &number(value));
    }

    /// A lamp in a table's cell for what is on or off, by a click anywhere in the cell.
    pub fn lamp(&mut self, place: [f64; 4], parameter: PartParameter) {
        let Some(value) = self.part.value(parameter) else {
            return;
        };
        let target = Target::Switch(Parameter::Part(self.number, parameter));
        self.places.note_within(self.view, place, target);
        let ([left, top, _, high], theme) = (place, self.paint.theme);
        let middle = [left + 8.0, 0.5f64.mul_add(high, top)];
        let is_over = self.places.touches(target).contains(&true);
        let rim = if is_over { theme.text } else { theme.edge };
        let colour = if value > 0.0 { theme.accent } else { theme.panel };
        // Without a rim it is on, and nobody has to do with it.
        if is_over || value <= 0.0 {
            self.paint.disc(middle, 6.0, rim);
        }
        self.paint.disc(middle, 4.5, colour);
    }

    /// The same with a picture of what it does between its name and its value.
    pub fn pictured(
        &mut self,
        place: [f64; 4],
        name: &'static str,
        parameter: PartParameter,
        (own, picture): (usize, Picture),
    ) {
        self.value(place, name, parameter);
        let [left, top, wide, high] = place;
        let place = [left + 9.0, top + 26.0, wide - 18.0, high - TALL - 5.0];
        pictures::draw(self, place, own, picture);
    }

    /// What a value does, up to a place, as much of it as finds room there.
    fn does(&mut self, [right, y, room]: [f64; 3], parameter: PartParameter) {
        let style = self.paint.beside(Face::Mono, 11.0);
        let mut words = says(parameter, self.part, self.terms, self.paint.language);
        while !words.is_empty() {
            let text = words.join(" \u{b7} ");
            if self.paint.width(style, &text) <= room {
                self.paint.cut_before(style, [right, y, room], &text);
                return;
            }
            words.pop();
        }
    }

    /// Buttons side by side, one for each of the few values that a parameter has.
    pub fn choice(&mut self, [left, top, wide, high]: [f64; 4], faces: Faces, parameter: PartParameter) {
        let Some(value) = self.part.value(parameter) else {
            return;
        };
        let count = match faces {
            Faces::Words(words) => words.len(),
            Faces::Curves(_) => 4,
            Faces::Waves => 6,
        };
        // Where one begins and the one before it ends, the last of them at the end of all.
        let all = f64::from(u8::try_from(count).unwrap_or(1).max(1));
        let side = |n: u8| (f64::from(n) / all).mul_add(wide, left);
        // The line between two of them is one of both, and the chosen one's own.
        let grid = self.paint.grid;
        let line = f64::from(grid.stroke(self.paint.theme.stroke[0]));
        // Where they have not all the same, none of the buttons is what they have.
        let is_one = self.apart(parameter).is_none();
        let is_chosen = |index: u8| is_one && value.to_bits() == f64::from(index).to_bits();
        let mut numbers: Vec<(usize, u8)> = (0..count).filter_map(|n| Some((n, u8::try_from(n).ok()?))).collect();
        numbers.sort_by_key(|(_, index)| is_chosen(*index));
        for (n, index) in numbers {
            let more = if n + 1 < count { line } else { 0.0 };
            let (from, end) = (side(index), grid.on_edge(side(index.saturating_add(1))) + more);
            let place = [from, top, end / grid.0 - from, high];
            let target = Target::Choice(Parameter::Part(self.number, parameter), index);
            let colour = self.key(place, target, is_chosen(index));
            match faces {
                Faces::Words(words) => self.word(place, words.get(n).copied().unwrap_or_default(), colour),
                Faces::Curves(side) => self.icon(place, &curve(index, side), colour),
                Faces::Waves => self.icon(place, &wave(index), colour),
            }
        }
    }

    /// A button that is on or off.
    pub fn switch(&mut self, place: [f64; 4], name: &'static str, parameter: PartParameter) {
        let Some(value) = self.part.value(parameter) else {
            return;
        };
        let target = Target::Switch(Parameter::Part(self.number, parameter));
        let is_on = value > 0.0 && self.apart(parameter).is_none();
        let colour = self.key(place, target, is_on);
        self.word(place, name, colour);
    }

    /// A button that does something.
    pub fn act(&mut self, place: [f64; 4], name: &'static str, target: Target) {
        let colour = self.key(place, target, false);
        self.word(place, name, colour);
    }

    /// Words that stand by themselves.
    pub fn words(&mut self, [left, top, wide, high]: [f64; 4], words: &'static str) {
        let style = self.paint.label();
        self.paint.cut(
            style,
            [left, 0.5f64.mul_add(high, top + 4.0), wide],
            &self.paint.named(words),
        );
    }

    /// The ground of a button that is one of several or has two states, and the colour of what stands on it.
    pub(crate) fn key(&mut self, place: [f64; 4], target: Target, is_on: bool) -> Colour {
        key(self.paint, self.places, (self.view, place), target, is_on)
    }

    pub(crate) fn word(&mut self, place: [f64; 4], words: &'static str, colour: Colour) {
        let words = self.paint.named(words);
        word(self.paint, place, &words, colour);
    }

    /// A line through places of a square, each from 0 to 1 to the right and down, in the middle of a button.
    fn icon(&mut self, [left, top, wide, high]: [f64; 4], points: &[[f64; 2]], colour: Colour) {
        const SIDES: [f64; 2] = [14.0, 10.0];
        let from = [
            0.5f64.mul_add(wide - SIDES[0], left),
            0.5f64.mul_add(high - SIDES[1], top),
        ];
        let grid = self.paint.grid;
        let points: Vec<[f64; 2]> = points
            .iter()
            .map(|[x, y]| [x.mul_add(SIDES[0], from[0]), y.mul_add(SIDES[1], from[1])].map(|at| grid.at(at)))
            .collect();
        let width = grid.at(1.5).at_least(1.0);
        self.paint.scene.route(&points, 0.0, width, colour);
    }
}

/// The ground of a button in a place of a view, and the colour of what stands on it.
pub(crate) fn key(
    paint: &mut Paint<'_>,
    places: &mut Places,
    (view, place): ([f64; 4], [f64; 4]),
    target: Target,
    is_on: bool,
) -> Colour {
    places.note_within(view, place, target);
    let (theme, touches) = (paint.theme, places.touches(target));
    if is_on {
        paint.boxed(place, theme.accent, theme.accent);
        theme.accent_ink
    } else {
        paint.button(place, touches);
        if touches[0] { theme.text } else { theme.text_secondary }
    }
}

/// How what stands on a button is written.
pub(crate) fn of_button(paint: &Paint<'_>) -> Style {
    Style {
        apart: 0.5 * paint.label().apart,
        ..paint.style(Face::Sans, 11.0)
    }
}

/// What stands in the middle of a button.
pub(crate) fn word(paint: &mut Paint<'_>, [left, top, wide, high]: [f64; 4], words: &str, colour: Colour) {
    let style = Style {
        colour,
        ..of_button(paint)
    };
    let at = [0.5f64.mul_add(wide, left), 0.5f64.mul_add(high, top + 4.0), wide - 4.0];
    paint.centred(style, at, words);
}

/// What a value of a part does, the first of all what matters most, or what it stands for.
fn says(parameter: PartParameter, part: &Part, terms: Option<&Terms>, language: Language) -> Vec<String> {
    let mut all = meaning::of(parameter, part);
    // A level is loud or modulates, as the operator is there for the one or the other, and a step is no range.
    if let Some(Quantity::Level(_) | Quantity::Index(_) | Quantity::BendStep) = all.first() {
        all.truncate(1);
    }
    let mut words: Vec<String> = terms.map_or_else(Vec::new, |terms| {
        all.iter()
            .map(|quantity| quantity.text(part, terms, language))
            .collect()
    });
    if words.is_empty()
        && let Some(value) = part.value(parameter)
    {
        // Which says no more than the number where that is counted from 1.
        let (own, plain) = (Parameter::Part(0, parameter), number(value));
        let name = meaning::named(own, value);
        words.extend(name.filter(|_| meaning::shown(own, value) == plain));
    }
    words
}

/// From where to where a value goes on the line of its scale: from the scale's middle where that is where it does nothing,
/// and else from the start.
pub(crate) fn share_of(parameter: Parameter, value: f64) -> [f64; 2] {
    let (least, _) = parameter.range();
    let rest = match parameter {
        Parameter::Part(_, own) => meaning::rest(own).unwrap_or(least),
        _ => 0.0f64.at_least(least),
    };
    let ends = [rest, value].map(|value| on_scale(parameter, value));
    if ends[0] <= ends[1] { ends } else { [ends[1], ends[0]] }
}

/// Where a value lies on its parameter's scale, from 0 to 1.
fn on_scale(parameter: Parameter, value: f64) -> f64 {
    let (least, most) = parameter.range();
    ((value - least) / (most - least)).at_least(0.0).at_most(1.0)
}

/// A curve of the keyboard's scaling, away from the break point.
fn curve(index: u8, side: Side) -> Vec<[f64; 2]> {
    let is_up = index >= 2;
    let is_line = index == 0 || index == 3;
    let way = (0..=8u8).map(|n| {
        let x = f64::from(n) / 8.0;
        let far = if is_line { x } else { ((3.0 * x).exp2() - 1.0) / 7.0 };
        let y = if is_up { 1.0 - far } else { far };
        [if side == Side::Left { 1.0 - x } else { x }, y]
    });
    if is_line {
        let ends: Vec<[f64; 2]> = way.collect();
        [ends.first(), ends.last()].into_iter().flatten().copied().collect()
    } else {
        way.collect()
    }
}

/// A period of one of the LFO's waves.
fn wave(index: u8) -> Vec<[f64; 2]> {
    match index {
        0 => vec![[0.0, 1.0], [0.5, 0.0], [1.0, 1.0]],
        1 => vec![[0.0, 1.0], [0.0, 0.0], [1.0, 1.0], [1.0, 0.0]],
        2 => vec![[0.0, 1.0], [1.0, 0.0], [1.0, 1.0]],
        3 => vec![[0.0, 1.0], [0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [1.0, 1.0], [1.0, 0.0]],
        4 => (0..=16u8)
            .map(|n| {
                let x = f64::from(n) / 16.0;
                [x, 0.5 - 0.5 * keptone_math::sin2pi(x)]
            })
            .collect(),
        _ => vec![
            [0.0, 0.6],
            [0.25, 0.6],
            [0.25, 0.0],
            [0.5, 0.0],
            [0.5, 1.0],
            [0.75, 1.0],
            [0.75, 0.3],
            [1.0, 0.3],
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::{Side, curve, says, share_of, wave};
    use crate::meaning::Terms;
    use crate::words::Language;
    use keptone_host::parameters::Parameter;
    use keptone_model::id::PartParameter;
    use keptone_model::part::Part;
    use keptone_model::settings::Settings;

    fn named(name: &str) -> PartParameter {
        PartParameter::of_name(name).unwrap()
    }

    #[test]
    fn a_field_says_what_its_value_does() {
        let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
        for (algorithm, name, value, words) in [
            // By what the operator is there for.
            (1.0, "voice.op1.output_level", 99.0, &["0.00 dB"][..]),
            (1.0, "voice.op2.output_level", 74.0, &["1.440 rad"]),
            (1.0, "voice.op1.coarse", 14.0, &["\u{d7}14.00", "6160.0 Hz"]),
            (1.0, "voice.op1.fine", 50.0, &["+50%", "\u{d7}1.50", "660.0 Hz"]),
            (1.0, "voice.op1.detune", 7.0, &["\u{b1}0 c", "440.0 Hz"]),
            (1.0, "voice.op1.break_point", 39.0, &["C3"]),
            (1.0, "voice.op1.rate_scaling", 3.0, &[]),
            (1.0, "voice.op1.eg.level.4", 0.0, &["silent"]),
            (1.0, "voice.transpose", 12.0, &["\u{2212}12 st"]),
            (
                32.0,
                "voice.feedback",
                7.0,
                &["\u{3b2} 0.000", "full level \u{3b2} 6.283"],
            ),
            (1.0, "function.pitch_bend_step", 2.0, &["+2 st"]),
            (1.0, "function.modulation_wheel.range", 50.0, &[]),
        ] {
            let mut part = Part::initial(true);
            assert!(part.set_value(named("voice.algorithm"), algorithm));
            assert!(part.set_value(named(name), value));
            assert_eq!(
                says(named(name), &part, Some(&terms), Language::English),
                words,
                "{name}"
            );
        }
        // Without what the numbers take there are none.
        let part = Part::initial(true);
        assert_eq!(
            says(named("voice.op1.coarse"), &part, None, Language::English),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_line_goes_from_where_a_value_does_nothing() {
        for (name, value, from, to) in [
            ("voice.op1.output_level", 0.0, 0.0, 0.0),
            ("voice.op1.output_level", 49.5, 0.0, 0.5),
            ("voice.op1.output_level", 120.0, 0.0, 1.0),
            ("voice.op1.output_level", -5.0, 0.0, 0.0),
            ("voice.op1.detune", 7.0, 0.5, 0.5),
            ("voice.op1.detune", 0.0, 0.0, 0.5),
            ("voice.op1.detune", 14.0, 0.5, 1.0),
            ("voice.op1.detune", -100.0, 0.0, 0.5),
            ("voice.transpose", 36.0, 0.5, 0.75),
            ("voice.pitch_eg.level.2", 99.0, 50.0 / 99.0, 1.0),
            ("part.note_shift", -12.0, 0.25, 0.5),
            ("voice.oscillator_sync", 1.0, 0.0, 1.0),
        ] {
            let ends = share_of(Parameter::Part(0, named(name)), value);
            assert_eq!(ends, [from, to], "{name} at {value}");
        }
        assert_eq!(share_of(Parameter::MasterTune, 50.0), [0.5, 0.75]);
        assert_eq!(share_of(Parameter::A4, 440.0), [0.0, 0.5]);
    }

    #[test]
    fn pictures_lie_within_their_square_and_are_told_apart() {
        let curves = [Side::Left, Side::Right].map(|side| [0, 1, 2, 3].map(|index| curve(index, side)));
        let waves = [0, 1, 2, 3, 4, 5].map(wave);
        let every: Vec<&Vec<[f64; 2]>> = curves.iter().flatten().chain(&waves).collect();
        for (n, picture) in every.iter().enumerate() {
            assert!(
                picture.iter().flatten().all(|side| (0.0..=1.0).contains(side)),
                "{picture:?}"
            );
            assert!(every[..n].iter().all(|other| other != picture), "{n}");
        }
        // Each begins at the break point's height, below which the first two go and above which the others do.
        for (side, own) in [(1.0, &curves[0]), (0.0, &curves[1])] {
            for (index, curve) in own.iter().enumerate() {
                let (from, to) = (curve[0], curve[curve.len() - 1]);
                let heights = if index < 2 { [0.0, 1.0] } else { [1.0, 0.0] };
                assert_eq!([from, to], [[side, heights[0]], [1.0 - side, heights[1]]]);
                // Two are straight, and the others lie far below that amid their way.
                let amid = curve.get(4).map(|[_, y]| (y - 0.5).abs());
                let is_bent = amid.is_some_and(|amid| amid > 0.2);
                assert_eq!(is_bent, index == 1 || index == 2);
            }
        }
    }
}

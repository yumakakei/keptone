// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The popover of a value (docs/UI.md §4.1.1): the value large, what it does and how far it has gone since the popover was
//! opened, a slider between the scale of the value and the scale of what it does, or a button for each value where there
//! are few, a field in which the value or what it does is written, and what the value is there for.

use crate::about::about;
use crate::fields::{Fields, share_of};
use crate::grip;
use crate::meaning::{self, Quantity, Terms};
use crate::paint::{SMALLEST, Style};
use crate::places::{Region, Target};
use crate::text::Face;
use crate::ticks::{self, Tick};
use crate::words::Language;
use crate::writing::Writing;
use keptone_host::parameters::Parameter;
use keptone_host::steps::Origin;
use keptone_math::MinMax;
use keptone_model::id::{Area, Kind, PartParameter};
use keptone_model::part::Part;
use keptone_platform::{Key, Modifiers};

/// How wide it is, and what stays free at its sides.
pub const WIDE: f64 = 346.0;
const ASIDE: f64 = 18.0;
/// How far it stands from its field, and from the window's edges.
const BESIDE: f64 = 10.0;
const EDGE: f64 = 8.0;
/// How high what stands above its main control is, the slider with its scales, the field with the buttons beside it, a
/// line that says what the value is there for, and what stands below these.
const HEAD: f64 = 76.0;
const SLIDER: f64 = 78.0;
const WRITTEN: f64 = 40.0;
const LINE: f64 = 17.0;
const FOOT: f64 = 66.0;
/// How wide the two buttons are, and what lies between them and the field.
const STEP: f64 = 34.0;
const APART: f64 = 8.0;
/// How high a button is that stands for a value, by itself and with what the value does, and what lies between two.
const CELL: [f64; 2] = [28.0, 38.0];
const GAP: f64 = 4.0;
/// The slider's line and its knob.
const TRACK: f64 = 6.0;
const KNOB: f64 = 7.0;

/// Whether a value has a popover: every number of an operator, a voice, a graph's lines, the function data and a part, and
/// of where its controllers stand, but the algorithm's.
#[must_use]
pub fn has_one(parameter: Parameter) -> bool {
    let Parameter::Part(_, own) = parameter else {
        return false;
    };
    match own.area() {
        Area::Voice | Area::Function | Area::Graph => matches!(own.kind(), Kind::Number(_) | Kind::Signed(_)),
        Area::Part | Area::Controller => !matches!(own.kind(), Kind::Switch | Kind::Choice(_)),
        _ => false,
    }
}

/// Whether it is the algorithm of a part's patch, which has a list of its own in the place of a popover.
#[must_use]
pub fn is_algorithm(parameter: Parameter) -> bool {
    matches!(parameter, Parameter::Part(_, own) if own.area() == Area::Voice && own.number() == 134)
}

/// The popover of a value.
#[derive(Debug, Clone)]
pub struct Popover {
    part: u16,
    own: PartParameter,
    /// Where the value belongs, and what it was as the popover was opened.
    origin: Origin,
    was: f64,
    /// Where its field lies.
    field: [f64; 4],
    /// The part with the value that there was, and the marks of what the value does there.
    before: Option<(Part, Vec<Tick>)>,
    /// Where the slider's line begins and how long it is, and where the pointer has its knob.
    line: [f64; 2],
    at: f64,
    /// What a user writes in the field.
    writing: Writing,
}

/// The buttons of a value that has few: how many there are, and how many in a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cells {
    count: u8,
    columns: u8,
    /// Whether each of them says what its value does below that.
    is_tall: bool,
    /// Whether what they do begins again after the last one, as a fixed frequency's four do (MATH §2.3).
    is_round: bool,
}

impl Cells {
    /// Of a parameter in a part: none where a slider is the better control.
    fn of(parameter: PartParameter, part: &Part) -> Option<Self> {
        let (least, most) = meaning::one_way(parameter, part);
        let every = meaning::of(parameter, part);
        let is_round = matches!(every[..], [Quantity::Frequency(_)]) && most < 31.0;
        let is_coarse = is_round || matches!(every[..], [Quantity::Ratio(_), ..]);
        let count = (0..=31u8).find(|count| f64::from(*count) >= most)? + 1;
        (least == 0.0 && (count <= 8 || is_coarse)).then_some(Self {
            count,
            columns: count.min(8),
            is_tall: !is_coarse && !every.is_empty(),
            is_round,
        })
    }

    fn height(self) -> f64 {
        let rows = f64::from(self.count.div_ceil(self.columns));
        rows * (CELL[usize::from(self.is_tall)] + GAP) - GAP + 14.0
    }
}

impl Popover {
    /// Of a value that belongs somewhere, none where it has no popover.
    #[must_use]
    pub fn new(parameter: Parameter, origin: Origin, was: f64) -> Option<Self> {
        let Parameter::Part(part, own) = parameter else {
            return None;
        };
        has_one(parameter).then_some(Self {
            part,
            own,
            origin,
            was,
            field: [0.0; 4],
            before: None,
            line: [0.0, 1.0],
            at: 0.0,
            writing: Writing::default(),
        })
    }

    /// The parameter.
    #[must_use]
    pub const fn parameter(&self) -> Parameter {
        Parameter::Part(self.part, self.own)
    }

    /// The value that there was as it was opened.
    #[must_use]
    pub const fn was(&self) -> f64 {
        self.was
    }

    /// Whether its value belongs there.
    #[must_use]
    pub fn is_of(&self, origin: Origin) -> bool {
        self.origin == origin
    }

    /// Whether a target is one of its own, or the field beside which it stands.
    #[must_use]
    pub fn has(&self, target: Target) -> bool {
        match target {
            Target::Popover | Target::Revert | Target::Done => true,
            Target::Value(parameter)
            | Target::Slider(parameter)
            | Target::Text(parameter)
            | Target::Step(parameter, _)
            | Target::Choice(parameter, _) => parameter == self.parameter(),
            _ => false,
        }
    }

    /// The value once the pointer has pressed the slider at a place from the window's left edge.
    pub fn press(&mut self, x: f64, keys: Modifiers) -> f64 {
        self.at = x;
        self.pull(0.0, keys)
    }

    /// The same once it has gone so far to the right: a tenth as far with Shift held.
    pub fn pull(&mut self, by: f64, keys: Modifiers) -> f64 {
        self.at += if keys.shift { 0.1 * by } else { by };
        let parameter = self.parameter();
        let (least, most) = parameter.range();
        let share = (self.at - self.line[0]) / self.line[1];
        grip::nearest(parameter, share.mul_add(most - least, least), keys)
    }

    /// Writes a sign or more of them in the field, where the value's number stands until then.
    pub fn write(&mut self, text: &str, value: f64) {
        self.writing.write(text, &meaning::shown(self.parameter(), value));
    }

    /// What is selected of what is written there, where anything is.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        self.writing.selected()
    }

    /// Does what a key is there for in the field, and says whether it is there for anything: not while nobody writes in it.
    pub fn hear(&mut self, key: Key, keys: Modifiers) -> bool {
        self.writing.hear(key, keys)
    }

    /// Takes the cursor to where the pointer has pressed the field, by a place from the window's left edge. The first time
    /// everything is selected.
    pub fn touch(&mut self, x: f64, keys: Modifiers, value: f64) {
        self.writing.touch(x, keys, &meaning::shown(self.parameter(), value));
    }

    /// The same once it has gone so far to the right, with what lies between selected.
    pub fn select(&mut self, by: f64) {
        self.writing.select(by);
    }

    /// The text of the field, where another one has been written than stood there before.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        self.writing.text()
    }

    /// Leaves the field, in which the value's number stands from then on.
    pub fn leave(&mut self) {
        self.writing.leave();
    }

    /// By how many steps a key takes the value on, in a part: an arrow to the right or upwards by one, in rows of buttons
    /// upwards to the row above, and the keys of pages by ten.
    #[must_use]
    pub fn steps(&self, key: Key, part: &Part) -> Option<f64> {
        let cells = Cells::of(self.own, part).filter(|cells| cells.count > cells.columns);
        let row = cells.map_or(1.0, |cells| -f64::from(cells.columns));
        match key {
            Key::Right => Some(1.0),
            Key::Left => Some(-1.0),
            Key::Up => Some(row),
            Key::Down => Some(-row),
            Key::PageUp => Some(10.0),
            Key::PageDown => Some(-10.0),
            _ => None,
        }
    }

    /// Works out anew what the value did as it was opened and where the marks of what it does lie, where anything else of
    /// the part has changed.
    fn look(&mut self, part: &Part, terms: Option<&Terms>) {
        let mut own = part.clone();
        own.set_value(self.own, self.was);
        if self.before.as_ref().is_none_or(|(before, _)| *before != own) {
            let marks = ticks::of_what_it_does(self.own, &own, terms);
            self.before = Some((own, marks));
        }
    }

    /// Draws it above everything else, beside the panel that has its field and as high as that: by what the fields are drawn
    /// by, whose view is all in which it may stand, and with a cursor where the window has the keyboard.
    pub fn draw(&mut self, fields: &mut Fields<'_, '_>, (panel, region): ([f64; 4], Region), has_keys: bool) {
        let Some(value) = fields.part.value(self.own) else {
            return;
        };
        if let Some(field) = fields.places.place_of(Target::Value(self.parameter()), region) {
            self.field = field;
        }
        self.look(fields.part, fields.terms);
        let cells = Cells::of(self.own, fields.part);
        let main = cells.map_or(SLIDER, Cells::height);
        let (style, language) = (fields.paint.beside(Face::Sans, 12.0), fields.paint.language);
        let lines = fields.paint.lines(
            style,
            WIDE - 2.0 * ASIDE,
            &about(self.own, fields.part, &fields.graph(), language),
        );
        let said = lines.iter().map(|_| LINE).sum::<f64>();
        let high = HEAD + main + WRITTEN + said + FOOT;
        let place @ [left, top, _, _] = if matches!(region, Region::Strip | Region::Table) {
            above(panel, self.field, high, fields.view)
        } else {
            beside(panel, self.field, high, fields.view)
        };
        fields.places.note(place, Target::Popover);
        let theme = fields.paint.theme;
        fields.paint.boxed(place, theme.panel, theme.text_secondary);
        self.head(fields, [left, top], value);
        let from = top + HEAD;
        match cells {
            Some(cells) => self.cells(fields, [left, from], cells, value),
            None => self.slider(fields, [left, from], value),
        }
        self.field(fields, [left, from + main], value, has_keys);
        let mut y = from + main + WRITTEN;
        for line in &lines {
            y += LINE;
            fields.paint.words(style, [left + ASIDE, y - 4.0], line);
        }
        self.foot(fields, [left, y + FOOT - 46.0], value);
    }

    /// The value's name and how far it has gone, and below these the value and what it does.
    fn head(&self, fields: &mut Fields<'_, '_>, [left, top]: [f64; 2], value: f64) {
        let (from, to) = (left + ASIDE, left + WIDE - ASIDE);
        let (label, language) = (fields.paint.label(), fields.paint.language);
        let mut name = title(self.own, &self.parameter().name(), language);
        let more = fields.others(self.own).len();
        if more > 0 {
            name = format!("{name} +{more}");
        }
        let name = fields.paint.raised(&name);
        fields.paint.cut(label, [from, top + 25.0, to - from], &name);
        let room = to - from - fields.paint.width(label, &name) - 8.0;
        let quantities = meaning::of(self.own, fields.part);
        if value.to_bits() != self.was.to_bits() {
            let gone = || {
                let (before, terms) = (&self.before.as_ref()?.0, fields.terms?);
                let quantity = quantities.first()?;
                quantity.change(quantity.of(before, terms), quantity.of(fields.part, terms))
            };
            let was = language.with("was {1}", &[&meaning::shown(self.parameter(), self.was)]);
            let was = gone().map_or(was.clone(), |gone| format!("{was} \u{b7} {gone}"));
            let style = fields.paint.beside(Face::Mono, 11.0);
            fields
                .paint
                .cut_before(style, [to, top + 25.0, room.at_least(0.0)], &was);
        }
        // Smaller where it has more figures.
        let text = meaning::shown(self.parameter(), value);
        let mut sizes = [30.0, 22.0, 15.0]
            .map(|size| fields.paint.style(Face::MonoMedium, size))
            .into_iter();
        let mut large = fields.paint.style(Face::MonoMedium, 11.0);
        if let Some(style) = sizes.find(|style| fields.paint.width(*style, &text) <= 130.0) {
            large = style;
        }
        let y = top + 65.0;
        fields.paint.cut(large, [from, y, 130.0], &text);
        let from = from + fields.paint.width(large, &text).at_most(130.0) + 18.0;
        let mut words: Vec<String> = fields.terms.map_or_else(Vec::new, |terms| {
            let every = quantities.iter();
            every
                .map(|quantity| quantity.whole_text(fields.part, terms, language))
                .collect()
        });
        if words.is_empty() {
            words.extend(meaning::named(self.parameter(), value));
        }
        let accent = Style {
            colour: fields.paint.theme.accent,
            ..fields.paint.style(Face::Mono, 14.0)
        };
        let room = to - from;
        let mut words = words.into_iter();
        if let Some(first) = words.next() {
            let style = fields.paint.fitting(accent, (room, SMALLEST), &first);
            fields.paint.cut(style, [from, y - 18.0, room], &first);
        }
        let rest = words.collect::<Vec<String>>().join(" \u{b7} ");
        let style = fields.paint.beside(Face::Mono, 12.0);
        let style = fields.paint.fitting(style, (room, SMALLEST), &rest);
        fields.paint.cut(style, [from, y, room], &rest);
    }

    /// The slider, with the value's scale above it, and that of what the value does below it.
    fn slider(&mut self, fields: &mut Fields<'_, '_>, [left, top]: [f64; 2], value: f64) {
        let parameter = self.parameter();
        let (from, wide) = (left + ASIDE, WIDE - 2.0 * ASIDE);
        self.line = [from, wide];
        let y = top + 30.0;
        let target = Target::Slider(parameter);
        fields
            .places
            .note([from - ASIDE, y - 14.0, wide + 2.0 * ASIDE, 28.0], target);
        let theme = fields.paint.theme;
        let (least, most) = parameter.range();
        let x = |value: f64| {
            let share = ((value - least) / (most - least)).at_least(0.0).at_most(1.0);
            share.mul_add(wide, from)
        };
        let marks = self.before.as_ref().map_or(&[][..], |(_, marks)| marks);
        // The value's own scale, the default's mark on it, and the line up to the value.
        let style = fields.paint.beside(Face::Mono, 11.0);
        scale(fields, style, &ticks::of_the_value(parameter), &x, y - 16.0);
        let rest = x(parameter.initial());
        fields
            .paint
            .upright([rest - 0.5, y - 9.0, 1.0, 18.0], theme.text_secondary);
        let track = |[begin, end]: [f64; 2]| [begin, y - 0.5 * TRACK, end - begin, TRACK];
        fields.paint.boxed(track([from, from + wide]), theme.field, theme.rule);
        let ends = share_of(parameter, value).map(|share| share.mul_add(wide, from));
        if ends[1] > ends[0] {
            fields.paint.boxed(track(ends), theme.accent, theme.accent);
        }
        // What the other operators have that are selected, each in its colour.
        for (operator, other) in fields.others(self.own) {
            let hue = theme.operators[operator % theme.operators.len()];
            fields.paint.upright([x(other) - 1.5, y - 8.0, 3.0, 16.0], hue);
        }
        let [is_over, is_held] = fields.places.touches(target);
        let knob = if is_over || is_held { KNOB + 1.0 } else { KNOB };
        fields.paint.disc([x(value), y], knob, theme.accent);
        if !marks.is_empty() {
            let below = y + 16.0;
            fields.paint.rule(below, [from, from + wide]);
            for mark in marks {
                fields
                    .paint
                    .upright([x(mark.at) - 0.5, below, 1.0, 6.0], theme.text_secondary);
            }
            let style = Style {
                colour: theme.accent,
                ..style
            };
            scale(fields, style, marks, &x, below + 18.0);
        }
    }

    /// A button for each of the values.
    fn cells(&self, fields: &mut Fields<'_, '_>, [left, top]: [f64; 2], cells: Cells, value: f64) {
        let parameter = self.parameter();
        let columns = f64::from(cells.columns);
        let wide = (2.0f64.mul_add(-ASIDE, WIDE) + GAP) / columns - GAP;
        let high = CELL[usize::from(cells.is_tall)];
        let quantity = meaning::of(self.own, fields.part).into_iter().next();
        let small = fields.paint.style(Face::Mono, if cells.is_tall { 11.0 } else { 12.0 });
        let mut own = fields.part.clone();
        // What each value does, with as many decimals as all of them have room for.
        let mut does = |decimals: usize| -> Vec<String> {
            let one = |index: u8| {
                own.set_value(self.own, f64::from(index));
                let (quantity, terms) = quantity.zip(fields.terms)?;
                let (unit, number) = (quantity.unit(), quantity.of(&own, terms));
                Some(if cells.is_tall {
                    unit.rounded(number, decimals)
                } else {
                    unit.short(number, decimals).trim_start_matches('\u{d7}').to_owned()
                })
            };
            (0..cells.count).filter_map(one).collect()
        };
        let mut every = does(0);
        for decimals in 1..4 {
            let more = does(decimals);
            if more.iter().any(|text| fields.paint.width(small, text) > wide - 6.0) {
                break;
            }
            every = more;
        }
        let theme = fields.paint.theme;
        let others = fields.others(self.own);
        let is_of = |value: f64, index: u8| {
            let own = if cells.is_round {
                value.rem_euclid(f64::from(cells.count))
            } else {
                value
            };
            own.to_bits() == f64::from(index).to_bits()
        };
        for index in 0..cells.count {
            let (row, column) = (f64::from(index / cells.columns), f64::from(index % cells.columns));
            let place = [
                column.mul_add(wide + GAP, left + ASIDE),
                row.mul_add(high + GAP, top),
                wide,
                high,
            ];
            let colour = fields.key(place, Target::Choice(parameter, index), is_of(value, index));
            // Those that the other operators have that are selected have a line at the foot, in the colour of each.
            let has = others.iter().filter(|(_, other)| is_of(*other, index));
            for (n, (operator, _)) in (0..6u8).zip(has) {
                let line = [
                    f64::from(n).mul_add(5.0, place[0] + 3.0),
                    place[1] + high - 4.0,
                    4.0,
                    2.0,
                ];
                fields
                    .paint
                    .level(line, theme.operators[operator % theme.operators.len()]);
            }
            let does = every.get(usize::from(index)).map_or("", String::as_str);
            let middle = 0.5f64.mul_add(wide, place[0]);
            let mut line = |size: f64, y: f64, text: &str| {
                let style = Style {
                    colour,
                    ..fields.paint.style(Face::Mono, size)
                };
                fields.paint.centred(style, [middle, place[1] + y, wide - 2.0], text);
            };
            let number = index.to_string();
            if cells.is_tall {
                line(12.0, 16.0, &number);
                line(11.0, 30.0, does);
            } else {
                line(12.0, 18.0, if does.is_empty() { &number } else { does });
            }
        }
    }

    /// What takes the value on by a step at either side, and between them the field in which it is written, with what that
    /// comes to.
    fn field(&mut self, fields: &mut Fields<'_, '_>, [left, top]: [f64; 2], value: f64, has_keys: bool) {
        const HIGH: f64 = 32.0;
        let parameter = self.parameter();
        let (from, to) = (left + ASIDE, left + WIDE - ASIDE);
        for (steps, at, sign) in [(-1, from, "\u{2212}"), (1, to - STEP, "+")] {
            let place = [at, top, STEP, HIGH];
            let colour = fields.key(place, Target::Step(parameter, steps), false);
            fields.word(place, sign, colour);
        }
        let from = from + STEP + APART;
        let place = [from, top, to - STEP - APART - from, HIGH];
        let target = Target::Text(parameter);
        fields.places.note(place, target);
        let theme = fields.paint.theme;
        let border = match (self.writing.is_there(), fields.places.touches(target)[0]) {
            (true, _) => theme.accent,
            (false, true) => theme.text_secondary,
            (false, false) => theme.rule,
        };
        fields.paint.field(place, border);
        let (from, to, y) = (from + 10.0, place[0] + place[2] - 10.0, top + 20.5);
        let label = fields.paint.label();
        let name = fields.paint.named("Type");
        fields.paint.words(label, [from, y], &name);
        let from = from + fields.paint.width(label, &name) + 8.0;
        // What it comes to has as much room as it takes, and the text the rest.
        let mut end = to;
        if let Some(comes_to) = self.comes_to(fields) {
            let style = fields.paint.beside(Face::Mono, 11.0);
            let room = 0.5 * (to - from);
            fields.paint.cut_before(style, [to, y, room], &comes_to);
            end -= fields.paint.width(style, &comes_to).at_most(room) + 8.0;
        }
        let style = fields.paint.style(Face::Mono, 14.0);
        let own = meaning::shown(parameter, value);
        let place = ([from, end], [top, top + HIGH], y);
        self.writing.draw(fields.paint, place, (style, &own), has_keys);
    }

    /// What a text that has been written comes to: the value, or what that does where the text says the value itself.
    fn comes_to(&self, fields: &Fields<'_, '_>) -> Option<String> {
        let (text, terms, language) = (self.text()?, fields.terms?, fields.paint.language);
        let Some(value) = meaning::typed(&text, self.parameter(), fields.part, terms) else {
            return Some(language.say("not a value").to_owned());
        };
        if !meaning::is_number(&text) {
            return Some(format!("= {}", meaning::shown(self.parameter(), value)));
        }
        let mut own = fields.part.clone();
        own.set_value(self.own, value);
        let does = meaning::of(self.own, &own);
        let first = does.first().map(|quantity| quantity.text(&own, terms, language));
        first.or_else(|| meaning::named(self.parameter(), value))
    }

    /// What takes the value back to what it was, and what closes the popover.
    fn foot(&self, fields: &mut Fields<'_, '_>, [left, top]: [f64; 2], value: f64) {
        const HIGH: f64 = 30.0;
        let to = left + WIDE - ASIDE;
        let done = [to - 74.0, top, 74.0, HIGH];
        let colour = fields.key(done, Target::Done, true);
        fields.word(done, "Done", colour);
        let revert = [to - 154.0, top, 74.0, HIGH];
        let colour = fields.key(revert, Target::Revert, false);
        let is_other = value.to_bits() != self.was.to_bits();
        let colour = if is_other { colour } else { fields.paint.theme.rule };
        fields.word(revert, "Revert", colour);
    }
}

/// What a value is called in a language, by the name that a host has for it: but for that of a line, which begins with the
/// two operators between which it goes.
fn title(parameter: PartParameter, name: &str, language: Language) -> String {
    match parameter.edge() {
        Some((from, to)) => format!("OP{} \u{2192} OP{} {}", from + 1, to + 1, language.say("Factor")),
        None => named(name, language),
    }
}

/// The name that a host has for a value, in a language: that of an operator's begins with the operator, and that of one of
/// several ends with its number.
fn named(name: &str, language: Language) -> String {
    let is_number = |word: &str| word.chars().all(|sign| sign.is_ascii_digit());
    let first = name
        .split_once(' ')
        .filter(|(first, _)| first.strip_prefix("OP").is_some_and(is_number));
    let rest = first.map_or(name, |(_, rest)| rest);
    let last = rest.rsplit_once(' ').filter(|(_, last)| is_number(last));
    let words = last.map_or(rest, |(words, _)| words);
    let own = language.find(words).unwrap_or(words);
    let every = [first.map(|(first, _)| first), Some(own), last.map(|(_, last)| last)];
    every.into_iter().flatten().collect::<Vec<&str>>().join(" ")
}

/// Where a popover that is so high stands: at the left of the panel that has its field, or at the right where there is no
/// room, as high as the field and within a view.
fn beside(panel: [f64; 4], field: [f64; 4], high: f64, view: [f64; 4]) -> [f64; 4] {
    let within =
        |at: f64, n: usize, own: f64| (at.at_most(view[n] + view[n + 2] - own - EDGE)).at_least(view[n] + EDGE);
    let left = panel[0] - BESIDE - WIDE;
    let x = if left >= view[0] + EDGE {
        left
    } else {
        panel[0] + panel[2] + BESIDE
    };
    let y = 0.5f64.mul_add(field[3] - high, field[1]);
    [within(x, 0, WIDE), within(y, 1, high), WIDE, high]
}

/// Where one stands whose field lies in the table or in the strip: above that, with its middle at the field's as far as there
/// is room.
fn above(below: [f64; 4], field: [f64; 4], high: f64, view: [f64; 4]) -> [f64; 4] {
    let x = 0.5f64.mul_add(field[2] - WIDE, field[0]);
    let x = x.at_most(view[0] + view[2] - WIDE - EDGE).at_least(view[0] + EDGE);
    let y = (below[1] - BESIDE - high).at_least(view[1] + EDGE);
    [x, y, WIDE, high]
}

/// The words of marks along a scale, from the right on those that find room beside the last one.
fn scale(fields: &mut Fields<'_, '_>, style: Style, marks: &[Tick], x: &dyn Fn(f64) -> f64, y: f64) {
    let mut free = f64::INFINITY;
    for mark in marks.iter().rev() {
        let wide = fields.paint.width(style, &mark.words);
        let from = 0.5f64.mul_add(-wide, x(mark.at));
        if from + wide <= free {
            fields.paint.words(style, [from, y], &mark.words);
            free = from - 5.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{has_one, named, title};
    use crate::words::Language;
    use keptone_host::parameters::Parameter;
    use keptone_model::id::PartParameter;

    #[test]
    fn every_value_has_a_name_in_every_language() {
        let every = PartParameter::all(6).map(|own| (own, Parameter::Part(0, own)));
        for (own, parameter) in every.filter(|(_, own)| has_one(*own)) {
            let name = parameter.name();
            let is_line = own.edge().is_some();
            assert_eq!(title(own, &name, Language::English) == name, !is_line);
            assert_ne!(title(own, &name, Language::Japanese), name);
        }
        let line = PartParameter::of_edge(4, 3).unwrap();
        assert_eq!(title(line, "", Language::English), "OP5 \u{2192} OP4 Factor");
        assert_eq!(title(line, "", Language::Japanese), "OP5 \u{2192} OP4 倍率");
        for (name, own) in [
            ("OP3 EG rate 1", "OP3 EG レート 1"),
            ("OP3 output level", "OP3 出力レベル"),
            ("Pitch EG level 4", "ピッチ EG レベル 4"),
            ("Feedback", "フィードバック"),
            ("Nothing 7", "Nothing 7"),
        ] {
            assert_eq!(named(name, Language::Japanese), own);
        }
    }
}

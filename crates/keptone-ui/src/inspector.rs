// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The inspector (docs/UI.md §4): every value of the operator that is selected, or where none is, of the patch and the
//! part's function data, in sections one below another, of which a wheel or a bar shows the ones that have no room.

use crate::fields::{Faces, Fields, LINE, SMALL, Side, TALL};
use crate::pictures::{self, Picture};
use crate::places::Target;
use crate::plot::{self, Whose};
use crate::scroll::Scroll;
use crate::text::Face;
use crate::words::Language;
use keptone_math::MinMax;
use keptone_model::graph::{Graph, Kind};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;

/// How wide it is.
pub const WIDTH: f64 = 340.0;

/// Its head's height, what stays free on either side of a row, and between two controls.
pub(crate) const HEAD: f64 = 44.0;
const ASIDE: f64 = 14.0;
pub(crate) const GAP: f64 = 6.0;
/// A section's title, with what stays free above it and below, and what stays free below the last one.
const TITLE: f64 = 34.0;
const BELOW: f64 = 10.0;
/// How many columns a row has, of which each control takes some.
const COLUMNS: f64 = 12.0;

/// What stands in a row, each with how many of its columns it takes.
pub(crate) type Row = Vec<(u8, Item)>;

/// One of those.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Item {
    /// A value with its name, what it does below that.
    Value(&'static str, PartParameter),
    /// The same in less room.
    Small(&'static str, PartParameter),
    /// A value alone.
    Line(&'static str, PartParameter),
    /// One of a few.
    Choice(Faces, PartParameter),
    /// What is on or off.
    Switch(&'static str, PartParameter),
    /// What names the others.
    Words(&'static str),
    /// A value with a picture of what it does to an operator.
    Pictured(&'static str, PartParameter, (usize, Picture)),
    /// A plot.
    Plot(Whose),
}

impl Item {
    const fn height(self) -> f64 {
        match self {
            Self::Value(..) => TALL,
            Self::Small(..) => SMALL,
            Self::Line(..) | Self::Choice(..) | Self::Switch(..) | Self::Words(_) => LINE,
            Self::Pictured(..) => TALL + pictures::HIGH,
            Self::Plot(whose) => whose.high(),
        }
    }
}

/// Values that belong together.
#[derive(Debug, Clone, PartialEq)]
struct Section {
    title: &'static str,
    /// What stands beside the title, and how wide it is.
    beside: Option<(f64, Item)>,
    /// The rows, each with the columns that its controls take.
    rows: Vec<Row>,
}

impl Section {
    fn height(&self) -> f64 {
        let rows = self.rows.iter().map(|row| height_of(row) + GAP);
        TITLE + rows.sum::<f64>() - GAP
    }
}

fn height_of(row: &[(u8, Item)]) -> f64 {
    row.iter().map(|(_, item)| item.height()).fold(0.0, MinMax::at_least)
}

/// What the inspector shows of a part.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Inspector {
    /// How far the sections of an operator are moved up, and those of the patch.
    scrolls: [Scroll; 2],
}

impl Inspector {
    /// What moves the sections of an operator, or those of the patch where there is none.
    pub fn scroll(&mut self, operator: Option<usize>) -> &mut Scroll {
        &mut self.scrolls[usize::from(operator.is_none())]
    }

    /// Draws it beside the graph.
    pub fn draw(&mut self, fields: &mut Fields<'_, '_>) {
        let operator = fields.selected.last().copied();
        let whole @ [left, top, wide, high] = fields.view;
        fields.places.note(whole, Target::Inspector);
        let theme = fields.paint.theme;
        fields.paint.solid(whole, theme.panel);
        fields.paint.upright([left, top, theme.stroke[0], high], theme.rule);
        // What closes it, and what has the operators in panels of their own.
        let mut right = button(fields, left + wide - ASIDE, Target::Open(false));
        if operator.is_some() {
            right = button(fields, right, Target::Panels);
        }
        head(fields, operator, right);
        self.sections(fields, operator);
    }

    /// Draws the panel of an operator (docs/UI.md §2.3), or its head alone.
    pub fn panel(&mut self, fields: &mut Fields<'_, '_>, operator: usize, is_folded: bool) {
        const FOOT: f64 = 6.0;
        let whole @ [left, top, wide, high] = fields.view;
        fields.places.note(whole, Target::Inspector);
        fields.places.note([left, top, wide, HEAD], Target::Head(operator));
        let theme = fields.paint.theme;
        fields.paint.boxed(whole, theme.panel, theme.edge);
        let right = button(fields, left + wide - ASIDE, Target::Close(operator));
        let right = button(fields, right, Target::Fold(operator));
        head(fields, Some(operator), right);
        if !is_folded {
            // Within its border.
            fields.view = [left, top, wide, high - 1.0];
            self.sections(fields, Some(operator));
            fields.view = whole;
            fields
                .places
                .note([left, top + high - FOOT, wide, FOOT], Target::Foot(operator));
        }
    }

    /// How high all that there is of an operator is, with its head.
    #[must_use]
    pub fn height(operator: usize, part: &Part) -> f64 {
        let sections = of_operator(operator, &part.patch.graph());
        sections.iter().map(Section::height).sum::<f64>() + HEAD + BELOW + 1.0
    }

    /// Draws the sections of an operator, or of the patch where there is none, below the head.
    fn sections(&mut self, fields: &mut Fields<'_, '_>, operator: Option<usize>) {
        let [left, top, wide, high] = fields.view;
        let sections = match operator {
            Some(operator) => of_operator(operator, &fields.graph()),
            None => of_patch(),
        };
        let all = sections.iter().map(Section::height).sum::<f64>() + BELOW;
        let view = [left + 1.0, top + HEAD, wide - 1.0, (high - HEAD).at_least(0.0)];
        let scroll = self.scroll(operator);
        let mut from = view[1] - scroll.fit(all, view[3]);
        fields.within(view, |fields| {
            for section in &sections {
                section.draw(fields, [left, from]);
                from += section.height();
            }
        });
        scroll.draw(fields.paint, fields.places, view);
    }
}

impl Section {
    fn draw(&self, fields: &mut Fields<'_, '_>, [left, top]: [f64; 2]) {
        let title = [left + ASIDE, top + 0.5 * TITLE + 5.0];
        fields
            .paint
            .words(fields.paint.label(), title, &fields.paint.named(self.title));
        if let Some((wide, item)) = self.beside {
            let place = [left + WIDTH - ASIDE - wide, top + 0.5 * (TITLE - 24.0), wide, 24.0];
            item.draw(fields, place);
        }
        let mut from = top + TITLE;
        for row in &self.rows {
            let high = height_of(row);
            let mut column = 0;
            for (columns, item) in row {
                let each = (WIDTH - 2.0 * ASIDE + GAP) / COLUMNS;
                let place = [
                    f64::from(column).mul_add(each, left + ASIDE),
                    from,
                    f64::from(*columns).mul_add(each, -GAP),
                    high,
                ];
                item.draw(fields, place);
                column += columns;
            }
            from += high + GAP;
        }
    }
}

impl Item {
    pub(crate) fn draw(self, fields: &mut Fields<'_, '_>, place: [f64; 4]) {
        match self {
            Self::Value(name, parameter) | Self::Small(name, parameter) | Self::Line(name, parameter) => {
                fields.value(place, name, parameter);
            }
            Self::Choice(faces, parameter) => fields.choice(place, faces, parameter),
            Self::Switch(name, parameter) => fields.switch(place, name, parameter),
            Self::Words(words) => fields.words(place, words),
            Self::Pictured(name, parameter, own) => fields.pictured(place, name, parameter, own),
            Self::Plot(whose) => plot::draw(fields, place, whose),
        }
    }
}

/// What it shows, whether an operator is a carrier or which others it modulates, whether it is on, and what closes the
/// inspector.
fn head(fields: &mut Fields<'_, '_>, operator: Option<usize>, mut right: f64) {
    let [left, top, wide, _] = fields.view;
    let theme = fields.paint.theme;
    fields.paint.rule(top + HEAD - 1.0, [left + 1.0, left + wide - 1.0]);
    let line = top + 27.0;
    let mut from = left + ASIDE;
    let title = fields.paint.style(Face::SansBold, 14.0);
    let (name, role) = if let Some(operator) = operator {
        let hue = theme.operators[operator % theme.operators.len()];
        fields.paint.boxed([from, top + 17.0, 10.0, 10.0], hue, hue);
        from += 20.0;
        if let Some(on) = named(&format!("voice.op{}.on", operator + 1)) {
            fields.switch([right - 34.0, top + 10.0, 34.0, 24.0], "On", on);
            right -= 34.0 + GAP;
        }
        title_of(operator, fields)
    } else {
        let (patch, language) = (&fields.part.patch, fields.paint.language);
        let role = if patch.user_graph.is_played() {
            language.say("Your own graph").to_owned()
        } else {
            language.with("Algorithm {1}", &[&patch.voice.algorithm.number().to_string()])
        };
        (language.say("Patch").to_owned(), role)
    };
    fields
        .paint
        .cut(title, [from, line, (right - from).at_least(0.0)], &name);
    from += fields.paint.width(title, &name) + 10.0;
    let label = fields.paint.label();
    let role = fields.paint.raised(&role);
    fields
        .paint
        .cut(label, [from, line, (right - from).at_least(0.0)], &role);
}

/// A button in the head that ends at a place, and where the next one does beside it.
fn button(fields: &mut Fields<'_, '_>, right: f64, target: Target) -> f64 {
    let top = fields.view[1] + 10.0;
    let place = [right - 24.0, top, 24.0, 24.0];
    fields.places.note(place, target);
    let touches = fields.places.touches(target);
    fields.paint.button(place, touches);
    let (middle, theme) = ([right - 12.0, top + 12.0], fields.paint.theme);
    match target {
        Target::Panels => fields.paint.gear(middle, theme.text),
        // Up where it folds the panel, down where that is folded.
        Target::Fold(_) => {
            let down = if fields.view[3] > HEAD { -1.0 } else { 1.0 };
            fields.paint.chevron_down(middle, down, theme.text);
        }
        _ => fields.paint.cross(middle, theme.text),
    }
    right - 24.0 - GAP
}

/// What the inspector's head says of the operator that is shown: its name and what it is there for, and of several their
/// numbers.
fn title_of(operator: usize, fields: &Fields<'_, '_>) -> (String, String) {
    let language = fields.paint.language;
    if fields.selected.len() < 2 {
        let name = language.with("Operator {1}", &[&(operator + 1).to_string()]);
        return (name, role_of(operator, &fields.graph(), language));
    }
    let mut every = fields.selected.to_vec();
    every.sort_unstable();
    let every: Vec<String> = every.iter().map(|operator| (operator + 1).to_string()).collect();
    (language.with("Operators {1}", &[&language.list(&every)]), String::new())
}

/// What an operator is there for.
fn role_of(operator: usize, graph: &Graph, language: Language) -> String {
    let edges = graph.edges().iter();
    let others: Vec<String> = edges
        .filter(|edge| edge.kind == Kind::Modulation && edge.from == operator)
        .map(|edge| (edge.to + 1).to_string())
        .collect();
    let words = match (graph.carriers().contains(&operator), others.is_empty()) {
        _ if graph.heard().get(operator) != Some(&true) => "Not heard",
        (true, true) => "Carrier",
        (true, false) => "Carrier, modulator \u{2192} {1}",
        (false, _) => "Modulator \u{2192} {1}",
    };
    language.with(words, &[&language.list(&others)])
}

/// The parameter of a name.
pub(crate) fn named(name: &str) -> Option<PartParameter> {
    PartParameter::of_name(name)
}

/// A row of controls, without those that there are not.
pub(crate) fn row<const N: usize>(items: [(u8, Option<Item>); N]) -> Row {
    items
        .into_iter()
        .filter_map(|(columns, item)| Some((columns, item?)))
        .collect()
}

/// The plot of an envelope, its rates below that, and its levels.
fn envelope(whose: Whose, of: &str) -> Vec<Row> {
    let small = |label: &'static str, name: &str, n: usize| {
        (
            3,
            named(&format!("{of}.{name}.{n}")).map(|parameter| Item::Small(label, parameter)),
        )
    };
    vec![
        vec![(12, Item::Plot(whose))],
        row([("R1", 1), ("R2", 2), ("R3", 3), ("R4", 4)].map(|(label, n)| small(label, "rate", n))),
        row([("L1", 1), ("L2", 2), ("L3", 3), ("L4", 4)].map(|(label, n)| small(label, "level", n))),
    ]
}

/// The sections of an operator of a graph (docs/UI.md §4.2).
fn of_operator(operator: usize, graph: &Graph) -> Vec<Section> {
    let own = format!("voice.op{}", operator + 1);
    let of = |name: &str| named(&format!("{own}.{name}"));
    let value = |label, name| of(name).map(|parameter| Item::Value(label, parameter));
    let curve = |side, name| of(name).map(|parameter| Item::Choice(Faces::Curves(side), parameter));
    let pictured =
        |label, name, picture| of(name).map(|parameter| Item::Pictured(label, parameter, (operator, picture)));
    let feeds = |kind| {
        graph
            .edges()
            .iter()
            .any(|edge| edge.kind == kind && edge.from == operator)
    };
    let feedback = named("voice.feedback").filter(|_| feeds(Kind::Feedback));
    let level = value("Output", "output_level");
    vec![
        Section {
            title: "Frequency",
            beside: of("mode").map(|mode| (112.0, Item::Choice(Faces::Words(&["Ratio", "Fixed"]), mode))),
            rows: vec![row([
                (4, value("Coarse", "coarse")),
                (4, value("Fine", "fine")),
                (4, value("Detune", "detune")),
            ])],
        },
        Section {
            title: "Level",
            beside: None,
            rows: vec![match feedback {
                Some(feedback) => row([(6, level), (6, Some(Item::Value("Feedback", feedback)))]),
                None => row([(12, level)]),
            }],
        },
        Section {
            title: "Envelope",
            beside: None,
            rows: envelope(Whose::Operator(operator), &format!("{own}.eg")),
        },
        Section {
            title: "Keyboard scaling",
            beside: None,
            rows: vec![
                vec![(12, Item::Plot(Whose::Keys(operator)))],
                row([
                    (4, value("Break", "break_point")),
                    (4, value("Left", "left_depth")),
                    (4, value("Right", "right_depth")),
                ]),
                row([
                    (4, Some(Item::Words("Curves"))),
                    (4, curve(Side::Left, "left_curve")),
                    (4, curve(Side::Right, "right_curve")),
                ]),
            ],
        },
        Section {
            title: "Sensitivity",
            beside: None,
            rows: vec![row([
                (4, pictured("Velocity", "velocity_sensitivity", Picture::Velocity)),
                (4, pictured("LFO", "amplitude_sensitivity", Picture::Tremolo)),
                (4, pictured("Rates", "rate_scaling", Picture::Rates)),
            ])],
        },
    ]
}

/// The sections of a patch and of a part's function data (docs/UI.md §4.3).
fn of_patch() -> Vec<Section> {
    let value = |label, name| named(name).map(|parameter| Item::Value(label, parameter));
    let words = |words, name| named(name).map(|parameter| Item::Choice(Faces::Words(words), parameter));
    let controller = |label, name: &str| {
        let of = |rest: &str| named(&format!("function.{name}.{rest}"));
        let assign = |label, to: &str| of(&format!("assign.{to}")).map(|parameter| Item::Switch(label, parameter));
        row([
            (3, Some(Item::Words(label))),
            (3, of("range").map(|parameter| Item::Line("", parameter))),
            (2, assign("Pitch", "pitch")),
            (2, assign("Amp", "amplitude")),
            (2, assign("EG", "eg_bias")),
        ])
    };
    vec![
        Section {
            title: "Voice",
            beside: words(&["Poly", "Mono"], "function.polyphony").map(|item| (112.0, item)),
            rows: vec![
                row([(12, value("Feedback", "voice.feedback"))]),
                row([
                    (6, value("Transpose", "voice.transpose")),
                    (6, value("Oscillator sync", "voice.oscillator_sync")),
                ]),
            ],
        },
        Section {
            title: "Pitch envelope",
            beside: None,
            rows: envelope(Whose::Pitch, "voice.pitch_eg"),
        },
        Section {
            title: "LFO",
            beside: named("voice.lfo.wave").map(|wave| (168.0, Item::Choice(Faces::Waves, wave))),
            rows: vec![
                vec![(12, Item::Plot(Whose::Wave))],
                row([
                    (6, value("Speed", "voice.lfo.speed")),
                    (6, value("Delay", "voice.lfo.delay")),
                ]),
                row([
                    (6, value("Pitch depth", "voice.lfo.pitch_depth")),
                    (6, value("Pitch sensitivity", "voice.pitch_sensitivity")),
                ]),
                row([
                    (6, value("Amplitude depth", "voice.lfo.amplitude_depth")),
                    (6, value("Key sync", "voice.lfo.sync")),
                ]),
            ],
        },
        Section {
            title: "Pitch bend",
            beside: None,
            rows: vec![row([
                (6, value("Range", "function.pitch_bend_range")),
                (6, value("Step", "function.pitch_bend_step")),
            ])],
        },
        Section {
            title: "Portamento",
            beside: words(&["Retain", "Follow"], "function.portamento_mode").map(|item| (128.0, item)),
            rows: vec![row([
                (6, value("Time", "function.portamento_time")),
                (6, value("Glissando", "function.glissando")),
            ])],
        },
        Section {
            title: "Controllers",
            beside: None,
            rows: vec![
                controller("Wheel", "modulation_wheel"),
                controller("Foot", "foot_controller"),
                controller("Breath", "breath_controller"),
                controller("Pressure", "aftertouch"),
            ],
        },
    ]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{ASIDE, COLUMNS, GAP, Item, Section, WIDTH, of_operator, of_patch};
    use crate::fields::{Faces, TALL};
    use crate::grid::Grid;
    use crate::paint::{Paint, Style};
    use crate::text::{Face, Hinting, Text};
    use crate::theme::{Theme, Variant};
    use crate::words::Language;
    use keptone_model::part::Part;
    use keptone_model::voice::Algorithm;
    use keptone_render::outline::Stripes;
    use keptone_render::scene::{Rect, Scene};

    /// Does something with what each built-in theme draws by in each language.
    pub(crate) fn by_each_theme(mut with: impl FnMut(&mut Paint<'_>)) {
        let mut text = Text::new(Hinting::None, Stripes::None);
        for name in Theme::names() {
            let theme = Theme::built_in(name, Variant::Dark).unwrap();
            for language in Language::ALL {
                let mut scene = Scene::new(Rect::new(0, 0, 100, 100));
                with(&mut Paint {
                    scene: &mut scene,
                    text: &mut text,
                    theme: &theme,
                    grid: Grid(1.0),
                    language,
                    lives: &mut Vec::new(),
                });
            }
        }
    }

    /// Finds whether the names that an item has find room in it, where it is so wide and so high: beside a value of two
    /// figures, where that lies in the same line.
    pub(crate) fn assert_room(paint: &mut Paint<'_>, item: Item, [wide, high]: [f64; 2]) {
        let label = paint.label();
        let word = Style {
            apart: 0.5 * label.apart,
            ..paint.style(Face::Sans, 11.0)
        };
        let small = paint.beside(Face::Mono, 11.0);
        let (style, room, names): (Style, f64, &[&'static str]) = match &item {
            Item::Value(name, _) | Item::Pictured(name, ..) if high >= TALL => (label, wide - 18.0, &[*name]),
            Item::Value(name, _) | Item::Small(name, _) | Item::Line(name, _) | Item::Pictured(name, ..) => {
                let figures = paint.width(paint.style(Face::Mono, 13.0), "99");
                (small, wide - 14.0 - figures - 4.0, &[*name])
            }
            Item::Choice(Faces::Words(names), _) => {
                let count = names.iter().fold(0.0, |count, _| count + 1.0);
                (word, wide / count - 4.0, names)
            }
            Item::Switch(name, _) => (word, wide - 4.0, &[*name]),
            Item::Words(name) => (label, wide, &[*name]),
            Item::Choice(..) | Item::Plot(_) => return,
        };
        for name in names {
            let name = paint.named(name);
            let long = paint.width(style, &name);
            assert!(long <= room, "{name} by {}: {long} of {room}", paint.theme.name);
        }
    }

    fn assert_section(paint: &mut Paint<'_>, section: &Section) {
        let (label, whole) = (paint.label(), WIDTH - 2.0 * ASIDE);
        let title = paint.named(section.title);
        let long = paint.width(label, &title);
        let beside = section.beside.map_or(0.0, |(wide, item)| {
            assert_room(paint, item, [wide, 24.0]);
            wide + GAP
        });
        assert!(long + beside <= whole, "{title} by {}", paint.theme.name);
        for row in &section.rows {
            for (columns, item) in row {
                let wide = f64::from(*columns).mul_add((whole + GAP) / COLUMNS, -GAP);
                assert_room(paint, *item, [wide, item.height()]);
            }
        }
    }

    #[test]
    fn every_name_finds_room_by_every_theme() {
        by_each_theme(|paint| {
            let mut part = Part::initial(true);
            for algorithm in [1, 4, 5, 32] {
                part.patch.voice.algorithm = Algorithm::new(algorithm).unwrap();
                for operator in 0..6 {
                    for section in of_operator(operator, &part.patch.graph()) {
                        assert_section(paint, &section);
                    }
                }
            }
            for section in of_patch() {
                assert_section(paint, &section);
            }
        });
    }
}

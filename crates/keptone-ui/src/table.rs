// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The table of the operators (docs/UI.md §4.4): a row for each, with what makes one unlike the others at a glance, and the
//! values of it that a user moves the most. It lies below the graph, as wide as that.

use crate::arrange::{f64_of, nearest};
use crate::canvas;
use crate::fields::Fields;
use crate::live::Live;
use crate::meaning::Quantity;
use crate::places::Target;
use crate::plot;
use crate::scroll::Scroll;
use crate::text::Face;
use keptone_math::MinMax;
use keptone_model::graph::{Graph, Kind};
use keptone_model::id::PartParameter;

/// How high a row is, and the one above them all with what they have.
const ROW: f64 = 24.0;
const NAMES: f64 = 24.0;

/// How many rows there is room for at the least.
const ROWS: f64 = 6.0;

/// What stays free at its sides, and between two of its columns.
const ASIDE: f64 = 16.0;
const GAP: f64 = 10.0;

/// How high the meters are.
const METER: f64 = 6.0;

/// What a column has of an operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    /// Its number.
    Number,
    /// Whether it is switched on.
    On,
    /// Whether it is heard, and which ones it modulates.
    Role,
    /// A value, by the end of its parameter's name.
    Value(&'static str),
    /// Its frequency over the key's, or its own.
    Frequency,
    /// Its frequency at A4.
    Hertz,
    /// How loud it is, or by how much it modulates.
    Level,
    /// Its envelope.
    Envelope,
    /// How loud it is now.
    Live,
}

/// A column: its name, how wide it is at the least, how much of the room that is left it takes, and when it goes where there
/// is none, the highest number first and those of 0 never.
#[derive(Debug, Clone, Copy)]
struct Column {
    name: &'static str,
    wide: f64,
    share: f64,
    goes: u8,
    cell: Cell,
}

const fn column(name: &'static str, wide: f64, share: f64, goes: u8, cell: Cell) -> Column {
    Column {
        name,
        wide,
        share,
        goes,
        cell,
    }
}

const COLUMNS: [Column; 11] = [
    column("Op", 20.0, 0.0, 0, Cell::Number),
    column("On", 24.0, 0.0, 0, Cell::On),
    column("Role", 54.0, 0.0, 0, Cell::Role),
    column("Coarse", 50.0, 0.0, 0, Cell::Value("coarse")),
    column("Fine", 40.0, 0.0, 0, Cell::Value("fine")),
    column("Frequency", 72.0, 0.0, 2, Cell::Frequency),
    column("Hz @ A4", 74.0, 0.0, 4, Cell::Hertz),
    column("Level", 44.0, 0.0, 0, Cell::Value("output_level")),
    column("dB / index", 78.0, 0.0, 1, Cell::Level),
    column("Envelope", 90.0, 0.6, 3, Cell::Envelope),
    column("Live", 60.0, 0.4, 0, Cell::Live),
];

/// The columns that find room, each with where it begins and how wide it is.
fn laid(left: f64, wide: f64) -> Vec<(Column, [f64; 2])> {
    let mut own = COLUMNS.to_vec();
    let room = |own: &[Column]| {
        let every: f64 = own.iter().map(|column| column.wide + GAP).sum();
        wide - 2.0 * ASIDE + GAP - every
    };
    while room(&own) < 0.0 {
        let last = own.iter().map(|column| column.goes).max().unwrap_or(0);
        if last == 0 {
            break;
        }
        own.retain(|column| column.goes != last);
    }
    let (more, mut from) = (room(&own).at_least(0.0), left + ASIDE);
    let shares: f64 = own.iter().map(|column| column.share).sum();
    own.into_iter()
        .map(|column| {
            let wide = column.wide
                + if shares > 0.0 {
                    more * column.share / shares
                } else {
                    0.0
                };
            let begin = from;
            from += wide + GAP;
            (column, [begin, wide])
        })
        .collect()
}

/// The names of the columns that find room in a table, each with where it begins and how wide it is.
#[must_use]
pub fn columns(left: f64, wide: f64) -> Vec<(&'static str, [f64; 2])> {
    let own = laid(left, wide).into_iter();
    own.map(|(column, place)| (column.name, place)).collect()
}

/// How high the table of so many operators is, above which and of which itself there is so much room: as high as all of their
/// rows, of which it shows six at the least, and more as far as they take no more than a third of that room.
#[must_use]
pub fn high(operators: usize, room: f64) -> f64 {
    let rows = ((room / 3.0 - NAMES) / ROW).floor().at_least(ROWS);
    f64_of(operators).at_most(rows).mul_add(ROW, NAMES)
}

/// From where to where the row of an operator lies among all of them.
#[must_use]
pub fn row_of(operator: usize) -> [f64; 2] {
    [operator, operator + 1].map(|n| ROW * f64_of(n))
}

/// What an operator is there for in a graph, in short: `C` where it is heard, and the ones that it modulates.
#[must_use]
pub fn role(operator: usize, graph: &Graph) -> String {
    let mut every: Vec<String> = Vec::new();
    if graph.carriers().contains(&operator) {
        every.push("C".to_owned());
    }
    let others = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == Kind::Modulation && edge.from == operator);
    let others: Vec<String> = others.map(|edge| (edge.to + 1).to_string()).collect();
    if !others.is_empty() {
        every.push(format!("M\u{2192}{}", others.join(",")));
    }
    every.join(" ")
}

/// Draws the table in a place, with the operators that are selected standing out, and the one that the pointer is over; its
/// rows moved up as far as that is so.
pub fn draw(fields: &mut Fields<'_, '_>, [left, top, wide, high]: [f64; 4], over: Option<usize>, scroll: &mut Scroll) {
    let theme = fields.paint.theme;
    fields.paint.solid([left, top, wide, high], theme.panel);
    fields.paint.rule(top, [left, left + wide]);
    let columns = laid(left, wide);
    fields
        .places
        .note_within(fields.view, [left, top, wide, NAMES], Target::Every);
    let mut label = fields.paint.label();
    if fields.places.touches(Target::Every)[0] {
        label.colour = theme.text;
    }
    for (column, [from, wide]) in &columns {
        fields.paint.cut(
            label,
            [*from, top + 16.0, *wide + GAP - 2.0],
            &fields.paint.named(column.name),
        );
    }
    let Some(terms) = fields.terms else { return };
    let (graph, view) = (fields.graph(), [left, top + NAMES, wide, high - NAMES]);
    let up = scroll.fit(row_of(terms.operators)[0], view[3]);
    fields.within(view, |fields| {
        // Those that are to be seen, and one more on either side, to which the keys go from them.
        let [first, last] = [up, up + view[3]].map(|y| nearest((y / ROW).floor()));
        for operator in first.saturating_sub(1)..(last + 2).min(terms.operators) {
            let row = [left, row_of(operator)[0] - up + view[1], wide, ROW];
            fields.places.note_within(view, row, Target::Operator(operator));
            if fields.selected.contains(&operator) {
                fields.paint.solid(row, theme.row_selected);
            } else if over == Some(operator) {
                fields.paint.solid(row, theme.row_selected.faint(0.5));
            }
            for (column, [from, wide]) in &columns {
                cell(fields, [*from, row[1], *wide, ROW], (operator, &graph), column.cell);
            }
        }
    });
    scroll.draw(fields.paint, fields.places, view);
}

/// What a cell has of an operator.
fn cell(fields: &mut Fields<'_, '_>, place: [f64; 4], (operator, graph): (usize, &Graph), cell: Cell) {
    let ([left, top, wide, high], theme) = (place, fields.paint.theme);
    let hue = theme.operators[operator % theme.operators.len()];
    let named = |name: &str| PartParameter::of_name(&format!("voice.op{}.{name}", operator + 1));
    let line = top + 16.0;
    let is_on = fields.part.patch.operator(operator).on;
    // What a switched-off operator does is said more quietly, as nothing of it is heard.
    let mono = if is_on {
        fields.paint.style(Face::Mono, 12.0)
    } else {
        fields.paint.beside(Face::Mono, 12.0)
    };
    let quantity = |fields: &mut Fields<'_, '_>, own: Quantity| {
        let language = fields.paint.language;
        let text = fields
            .terms
            .map_or_default(|terms| own.text(fields.part, terms, language));
        fields.paint.cut(mono, [left, line, wide], &text);
    };
    match cell {
        Cell::Number => {
            let style = crate::paint::Style {
                colour: if is_on { hue } else { theme.text_secondary },
                ..fields.paint.style(Face::SansBold, 13.0)
            };
            let number = (operator + 1).to_string();
            let style = fields.paint.fitting(style, (wide, 8.0), &number);
            fields.paint.words(style, [left + 2.0, line], &number);
        }
        Cell::On => {
            if let Some(own) = named("on") {
                fields.lamp([left, top, wide, high], own);
            }
        }
        Cell::Role => fields.paint.cut(mono, [left, line, wide], &role(operator, graph)),
        Cell::Value(name) => {
            if let Some(own) = named(name) {
                fields.cell(place, own, mono);
            }
        }
        Cell::Frequency => quantity(fields, canvas::says(operator, fields.part)[0]),
        Cell::Hertz => quantity(fields, Quantity::Frequency(operator)),
        Cell::Level => quantity(fields, canvas::says(operator, fields.part)[1]),
        Cell::Envelope => plot::trace(fields, [left, top + 5.0, wide, high - 10.0], operator),
        Cell::Live => {
            let bar = |share: f64| [left, 0.5f64.mul_add(high - METER, top), share * wide, METER];
            fields.paint.level(bar(1.0), theme.rule);
            let bar = bar(1.0);
            fields.paint.leave(Live::Meter { bar, operator, hue });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, GAP};
    use crate::inspector::tests::by_each_theme;

    #[test]
    fn every_name_finds_room_by_every_theme() {
        by_each_theme(|paint| {
            for column in &COLUMNS {
                let name = paint.named(column.name);
                let (long, room) = (paint.width(paint.label(), &name), column.wide + GAP - 2.0);
                assert!(long <= room, "{name} by {}: {long} of {room}", paint.theme.name);
            }
        });
    }
}

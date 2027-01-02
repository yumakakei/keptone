// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The list of the 32 algorithms (docs/UI.md §3.6): all of them at once, each by its graph as the canvas has it, only
//! smaller, and the patch's own graph beside them.

use crate::canvas::Outline;
use crate::fields::{Fields, LINE, of_button};
use crate::paint::{Paint, Style};
use crate::places::Target;
use crate::routes::{End, NODE};
use crate::text::Face;
use keptone_host::parameters::Parameter;
use keptone_math::MinMax;
use keptone_model::voice::Algorithm;
use keptone_render::colour::Colour;

/// How many stand beside one another, how large the place of each is, and what stays free between two and about them all.
const COLUMNS: u8 = 8;
const CELL: [f64; 2] = [100.0, 94.0];
const GAP: f64 = 4.0;
const ASIDE: f64 = 12.0;
/// How high what stands above them is.
const HEAD: f64 = 46.0;
/// What stays free about a graph in its place, and how much smaller than on a canvas it is, from side to side and from top
/// to bottom: so that the widest and the highest one have room, and an operator a digit.
const WITHIN: f64 = 5.0;
const SMALL: [f64; 2] = [0.112, 0.216];
/// How thick the output is.
const BAR: f64 = 2.0;
/// What stays free between the list and what lies about it.
const BESIDE: f64 = 8.0;

/// The list, for as long as it is open.
#[derive(Debug, Clone)]
pub struct Picker {
    outlines: Vec<(Algorithm, Outline)>,
}

impl Default for Picker {
    fn default() -> Self {
        let every = (1..=32).filter_map(Algorithm::new);
        Self {
            outlines: every.map(|own| (own, Outline::of(own))).collect(),
        }
    }
}

/// How large it is.
fn size() -> [f64; 2] {
    let along = |count: u8, side: f64| f64::from(count).mul_add(side + GAP, -GAP);
    [
        2.0f64.mul_add(ASIDE, along(COLUMNS, CELL[0])),
        HEAD + along(32 / COLUMNS, CELL[1]) + ASIDE,
    ]
}

impl Picker {
    /// Draws it below a field and within the view in which it may stand, for a parameter that has one of its values.
    pub fn draw(&self, fields: &mut Fields<'_, '_>, field: [f64; 4], (parameter, value): (Parameter, f64)) {
        let ([wide, high], view) = (size(), fields.view);
        let within = |at: f64, n: usize, own: f64| {
            at.at_most(view[n] + view[n + 2] - own - BESIDE)
                .at_least(view[n] + BESIDE)
        };
        let left = within(0.5f64.mul_add(field[2] - wide, field[0]), 0, wide);
        let top = within(field[1] + field[3] + BESIDE, 1, high);
        fields.places.note([left, top, wide, high], Target::List);
        let theme = fields.paint.theme;
        fields
            .paint
            .boxed([left, top, wide, high], theme.panel, theme.text_secondary);
        let (label, title) = (fields.paint.label(), fields.paint.named("Algorithms"));
        fields.paint.words(label, [left + ASIDE, top + 27.0], &title);
        // The graph that the user has drawn, which the patch has whatever it plays.
        let is_played = |number: u8| value.to_bits() == f64::from(number).to_bits();
        let style = of_button(fields.paint);
        let own = fields.paint.width(style, &fields.paint.named("Your own graph")) + 20.0;
        let place = [left + wide - ASIDE - own, top + 0.5 * (HEAD - LINE), own, LINE];
        let colour = fields.key(place, Target::Choice(parameter, 33), is_played(33));
        fields.word(place, "Your own graph", colour);
        for (n, (algorithm, outline)) in (0..).zip(&self.outlines) {
            let (row, column) = (f64::from(n / COLUMNS), f64::from(n % COLUMNS));
            let place = [
                column.mul_add(CELL[0] + GAP, left + ASIDE),
                row.mul_add(CELL[1] + GAP, top + HEAD),
                CELL[0],
                CELL[1],
            ];
            let (number, target) = (algorithm.number(), Target::Choice(parameter, algorithm.number()));
            let (view, touches) = (fields.view, fields.places.touches(target));
            fields.places.note_within(view, place, target);
            let border = match (is_played(number), touches[0]) {
                (true, _) => theme.accent,
                (false, true) => theme.text_secondary,
                (false, false) => theme.rule,
            };
            fields.paint.boxed(place, theme.canvas, border);
            drawn(fields, place, outline);
            let style = Style {
                colour: if is_played(number) { theme.accent } else { theme.text },
                ..fields.paint.style(Face::MonoMedium, 12.0)
            };
            fields
                .paint
                .words(style, [place[0] + 7.0, place[1] + 16.0], &number.to_string());
        }
    }
}

/// Draws a graph in the middle of a place, its output at the lower edge.
fn drawn(fields: &mut Fields<'_, '_>, [left, top, wide, high]: [f64; 4], outline: &Outline) {
    let paint = &mut *fields.paint;
    let (theme, line) = (paint.theme, paint.grid.stroke(1.0));
    let from = [
        0.5f64.mul_add(-SMALL[0] * outline.size[0] + wide, left),
        SMALL[1].mul_add(-outline.size[1], top + high - WITHIN),
    ];
    let at = |[x, y]: [f64; 2]| [SMALL[0].mul_add(x, from[0]), SMALL[1].mul_add(y, from[1])];
    let route = |paint: &mut Paint<'_>, way: &[[f64; 2]], colour: Colour| {
        let grid = paint.grid;
        let on = |place: &[f64; 2]| at(*place).map(|side| grid.middle(side, line));
        let way: Vec<[f64; 2]> = way.iter().map(on).collect();
        paint.scene.route(&way, grid.at(2.0), f64::from(line), colour);
    };
    for own in outline.lines.iter().filter(|own| !own.is_back) {
        route(paint, &own.way, theme.edge);
    }
    let [[x, y], [end, _]] = outline.output.map(at);
    paint.level([x, y - 0.5 * BAR, end - x, BAR], theme.bus);
    for (operator, corner) in outline.nodes.iter().enumerate() {
        let [x, y] = at(*corner);
        let [wide, high] = [0, 1].map(|n: usize| SMALL[n] * NODE[n]);
        let is_carrier = outline
            .lines
            .iter()
            .any(|own| own.from == operator && own.to == End::Output);
        let [fill, border] = if is_carrier { theme.carrier } else { theme.modulator };
        paint.boxed([x, y, wide, high], fill, border);
        let style = Style {
            colour: theme.operators[operator % theme.operators.len()],
            ..paint.style(Face::MonoMedium, 11.0)
        };
        let digit = [0.5f64.mul_add(wide, x), 0.5f64.mul_add(high, y) + 4.0, wide];
        paint.centred(style, digit, &(operator + 1).to_string());
    }
    for own in outline.lines.iter().filter(|own| own.is_back) {
        route(paint, &own.way, theme.accent);
    }
}

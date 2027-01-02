// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What there is to do with the graph beside what the pointer does with its operators and its lines (docs/UI.md §3.2,
//! §3.5): the buttons that are about a graph of the user's own as a whole and about several operators that are selected,
//! and beside a line that is selected what it carries, its kind and what takes it away. They lie upon the graph, where they
//! cover none of its operators, so that it stays where it is whatever there is to do with it.

use crate::arrange::f64_of;
use crate::canvas::Laid;
use crate::fields::{Fields, LINE, SMALL, of_button, word};
use crate::places::Target;
use crate::routes::{End, middle};
use crate::text::Face;
use crate::wiring;
use keptone_math::MinMax;
use keptone_model::graph::Kind;
use keptone_model::id::PartParameter;
use std::borrow::Cow;

/// What stays free about the buttons, and between two of them.
const ASIDE: f64 = 12.0;
const GAP: f64 = 6.0;
/// How far one place for something lies from the next.
const STEP: f64 = 8.0;
/// How wide what there is to do with a line is.
const WIDE: f64 = 196.0;

/// What lies on the graph that is not to be covered, each with how much it counts: its operators, above all some of them,
/// and what is said at a loop.
fn covered(laid: &Laid, own: &[usize]) -> Vec<([f64; 4], f64)> {
    let nodes = laid.nodes.iter().enumerate();
    let nodes = nodes.map(|(operator, place)| (*place, if own.contains(&operator) { 8.0 } else { 1.0 }));
    nodes.chain(laid.words.map(|place| (place, 1.0))).collect()
}

/// Where something of a size lies within the graph's place: where it covers the least of some others, and of those places
/// at the one from which it is the least far. What it costs there as well.
fn beside(
    [left, top, wide, high]: [f64; 4],
    size: [f64; 2],
    others: &[([f64; 4], f64)],
    far: impl Fn([f64; 4]) -> f64,
) -> ([f64; 4], f64) {
    let covers = |place: [f64; 4]| {
        let shared = |other: &[f64; 4], n: usize| {
            let end = (place[n] + place[n + 2]).at_most(other[n] + other[n + 2]);
            (end - place[n].at_least(other[n]) + GAP).at_least(0.0)
        };
        let each = others
            .iter()
            .map(|(other, counts)| counts * shared(other, 0) * shared(other, 1));
        each.sum::<f64>()
    };
    let steps = |room: f64, size: f64| {
        let last = (room - 2.0f64.mul_add(ASIDE, size)).at_least(0.0);
        core::iter::successors(Some(0.0), move |step| Some(step + STEP).filter(|step| *step <= last))
    };
    let every = steps(high, size[1]).flat_map(|down| {
        let at = move |right: f64| [left + ASIDE + right, top + ASIDE + down, size[0], size[1]];
        steps(wide, size[0]).map(at)
    });
    let corner = [left + ASIDE, top + ASIDE, size[0], size[1]];
    every.fold((corner, f64::INFINITY), |best, place| {
        // One that is farther than all that the best one costs is none.
        let cost = Some(STEP * far(place)).filter(|far| *far < best.1);
        let cost = cost.map_or(f64::INFINITY, |far| far + covers(place));
        if cost < best.1 { (place, cost) } else { best }
    })
}

/// Draws the buttons near the upper left corner of the graph's place: what has the editor find places for the operators of
/// a graph of the user's where they have been put somewhere, what has the patch play the algorithm that the graph is, and
/// what there is to do with several operators that are selected.
pub fn draw(fields: &mut Fields<'_, '_>, whole: [f64; 4], laid: &Laid, selected: usize) {
    let (own, language) = (&fields.part.patch.user_graph, fields.paint.language);
    let mut every: Vec<(String, Target)> = Vec::new();
    if own.is_played() && !own.places().is_empty() {
        every.push((language.say("Tidy").to_owned(), Target::Tidy));
    }
    let graph = fields
        .terms
        .filter(|_| own.is_played())
        .map(|terms| terms.graph_of(fields.part));
    if let Some((algorithm, order)) = graph.and_then(|graph| wiring::algorithm_of(&graph)) {
        let words = if order.is_same() {
            "Play as algorithm {1}"
        } else {
            "Renumber to algorithm {1}"
        };
        let words = language.with(words, &[&algorithm.number().to_string()]);
        every.push((words, Target::Adopt));
    }
    if selected == 2 {
        for (words, is_of_values) in [("Swap places", false), ("Swap values", true)] {
            every.push((language.say(words).to_owned(), Target::Exchange(is_of_values)));
        }
    }
    if selected > 1 {
        every.push((language.say("Copy to the others").to_owned(), Target::Copy));
    }
    let style = of_button(fields.paint);
    let buttons: Vec<(Cow<'_, str>, f64, Target)> = every
        .iter()
        .map(|(words, target)| {
            let words = fields.paint.raised(words);
            let wide = fields.paint.width(style, &words) + 20.0;
            (words, wide, *target)
        })
        .collect();
    // One beside another, or in as many rows as leave them more room.
    let others = covered(laid, &[]);
    let corner = |place: [f64; 4]| place[0] - whole[0] + place[1] - whole[1];
    let of = |columns: usize| {
        let rows = buttons.chunks(columns);
        let wide = rows
            .clone()
            .map(|row| row.iter().fold(-GAP, |wide, own| wide + own.1 + GAP));
        let size = [
            wide.fold(0.0, f64::at_least),
            f64_of(rows.len()).mul_add(LINE + GAP, -GAP),
        ];
        (beside(whole, size, &others, corner), columns)
    };
    let best = (1..=buttons.len())
        .rev()
        .map(of)
        .reduce(|best, one| if one.0.1 < best.0.1 { one } else { best });
    let Some((([left, top, ..], _), columns)) = best else {
        return;
    };
    for (row, own) in buttons.chunks(columns).enumerate() {
        let (mut from, top) = (left, f64_of(row).mul_add(LINE + GAP, top));
        for (words, wide, target) in own {
            let place = [from, top, *wide, LINE];
            let colour = fields.key(place, *target, false);
            word(fields.paint, place, words, colour);
            from += wide + GAP;
        }
    }
}

/// Draws what there is to do with a line near it, within the graph's place, and says where: nowhere where it has no way.
pub fn line(
    fields: &mut Fields<'_, '_>,
    whole: [f64; 4],
    (from, to): (usize, End),
    (way, laid): (&[[f64; 2]], &Laid),
) -> Option<[f64; 4]> {
    let inner = 2.0f64.mul_add(-ASIDE, WIDE);
    let (tall, own) = match to {
        End::Operator(to) => (2.0f64.mul_add(ASIDE + GAP + LINE, SMALL), [from, to]),
        End::Output => (2.0f64.mul_add(ASIDE, LINE), [from, from]),
    };
    // Above all beside the two between which it goes.
    let (others, [x, y]) = (covered(laid, &own), middle(way)?);
    let far = |[left, top, wide, high]: [f64; 4]| {
        (0.5f64.mul_add(wide, left) - x).abs() + (0.5f64.mul_add(high, top) - y).abs()
    };
    let (place @ [begin, first, ..], _) = beside(whole, [WIDE, tall], &others, far);
    let theme = fields.paint.theme;
    fields.places.note_within(fields.view, place, Target::Held);
    fields.paint.boxed(place, theme.panel, theme.edge);
    let (x, mut y) = (begin + ASIDE, first + ASIDE);
    let end = match to {
        End::Operator(to) => (to + 1).to_string(),
        End::Output => fields.paint.named("Out").into_owned(),
    };
    let title = fields.paint.style(Face::SansBold, 13.0);
    let words = format!("{} \u{2192} {end}", from + 1);
    fields.paint.cut(title, [x, y + 17.0, inner - 80.0], &words);
    fields.act([x + inner - 76.0, y, 76.0, LINE], "Remove", Target::Cut);
    let End::Operator(to) = to else {
        return Some(place);
    };
    y += LINE + GAP;
    if let Some(factor) = PartParameter::of_edge(from, to) {
        fields.value([x, y, inner, SMALL], "Factor", factor);
    }
    y += SMALL + GAP;
    let graph = fields.part.patch.graph();
    let is_back = wiring::kind_of(&graph, from, to) == Some(Kind::Feedback);
    // One that would hear itself at once is no modulation.
    let may = !is_back || wiring::turned(&graph, (from, to), Kind::Modulation).is_some();
    let half = 0.5 * inner;
    for (n, (words, is_on, may)) in [("Modulation", !is_back, may), ("Feedback", is_back, true)]
        .into_iter()
        .enumerate()
    {
        let place = [if n == 0 { x } else { x + half }, y, half, LINE];
        let colour = fields.key(place, Target::Turn(n == 1), is_on);
        let colour = if may { colour } else { theme.rule };
        fields.word(place, words, colour);
    }
    Some(place)
}

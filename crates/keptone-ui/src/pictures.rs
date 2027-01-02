// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The small pictures of what an operator's sensitivities do (docs/UI.md §4.2), each within its value's field.

use crate::axes::Axes;
use crate::course::Swing;
use crate::fields::Fields;
use crate::meaning;
use crate::plot::{self, KEYS};

/// How much higher a field is that has a picture.
pub const HIGH: f64 = 48.0;

/// What a picture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    /// The level at each velocity, over the one that no velocity changes.
    Velocity,
    /// The level as the LFO takes it down, for some of its periods.
    Tremolo,
    /// How much faster the envelope goes at each key than at the lowest.
    Rates,
}

/// How many periods of the LFO are shown.
const PERIODS: f64 = 3.0;

/// Draws one of an operator's in a place.
pub fn draw(fields: &mut Fields<'_, '_>, place: [f64; 4], number: usize, picture: Picture) {
    let (part, Some(terms)) = (fields.part, fields.terms) else {
        return;
    };
    let operator = part.patch.operator(number);
    let hue = fields.paint.theme.operators[number % fields.paint.theme.operators.len()];
    // A curve at an edge is as wide as elsewhere.
    let [left, top, wide, high] = place;
    let axes = |across, range| Axes {
        place: [left, top + 1.0, wide, high - 2.0],
        across,
        is_root: false,
        range,
    };
    fields.paint.within(place, |paint| match picture {
        Picture::Velocity => {
            // From what the softest velocity takes away at the most to what the hardest one adds.
            let axes = axes([0.0, 127.0], [-40.0, 8.0]);
            axes.level(paint, 8.0 / 48.0);
            // Between whole velocities the law goes straight on, and between keys side by side as well.
            let every = (0..=127u8).map(f64::from);
            axes.through(
                paint,
                hue,
                every.map(|velocity| [velocity, meaning::of_velocity(operator, velocity)]),
            );
        }
        Picture::Tremolo => {
            let deepest = terms.deepest();
            let axes = axes([0.0, PERIODS], [-deepest, 0.0]);
            axes.level(paint, 0.0);
            let swing = Swing::of(&part.patch.voice.lfo);
            let corners = swing.corners(PERIODS * swing.period());
            let corners: Vec<f64> = corners.into_iter().map(|time| time / swing.period()).collect();
            axes.curve(paint, hue, [0.0, PERIODS], &corners, |periods| {
                -meaning::tremolo(operator, &part.patch.voice, terms, swing.wave(periods * swing.period()))
            });
        }
        Picture::Rates => {
            // Seven octaves, of which the DX7's scaling gives almost as many.
            let axes = axes(KEYS, [0.0, 7.0]);
            axes.level(paint, 1.0);
            axes.through(
                paint,
                hue,
                plot::keys().map(|key| [key, meaning::faster(operator, key, terms)]),
            );
        }
    });
}

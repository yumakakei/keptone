// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The strip below the graph (docs/UI.md §2.1): under one tab after another what belongs to the patch and to the part as a
//! whole, whatever is selected, and the scope with the spectrum.

use crate::fields::{Faces, Fields, LINE};
use crate::inspector::{GAP, Item, Row, named, row};
use crate::places::Target;
use crate::plot::Whose;
use crate::text::Face;
use keptone_math::MinMax;

/// What the strip shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    /// The envelope of the pitch.
    Pitch,
    /// The LFO.
    Lfo,
    /// What the controllers do, and where they stand.
    Controllers,
    /// What else a voice has as a whole, with the bend and the portamento.
    Voice,
    /// Which notes the part takes, and how loud it is.
    Part,
    /// The scope and the spectrum.
    #[default]
    Output,
}

impl Tab {
    /// Every one, from the left on.
    pub const ALL: [Self; 6] = [
        Self::Pitch,
        Self::Lfo,
        Self::Controllers,
        Self::Voice,
        Self::Part,
        Self::Output,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Pitch => "Pitch EG",
            Self::Lfo => "LFO",
            Self::Controllers => "Controllers",
            Self::Voice => "Voice",
            Self::Part => "Part",
            Self::Output => "Output",
        }
    }
}

/// How high the row of the tabs is.
pub const NAMES: f64 = 28.0;
/// How high the strip is as a whole, with what one of them shows.
pub const HIGH: f64 = 140.0;

/// What stays free at the sides, above what a tab shows and below it, and between two of its columns.
const ASIDE: f64 = 16.0;
const ABOVE: f64 = 4.0;
const BELOW: f64 = 8.0;
const BETWEEN: f64 = 18.0;

/// What stands in a column of a tab: how much of the width it has beside the others, and its rows, which are as high as
/// one another.
struct Column {
    share: f64,
    rows: Vec<Row>,
}

/// The place in which a tab shows what it has, in the strip's own.
#[must_use]
pub fn place_of([left, top, wide, high]: [f64; 4]) -> [f64; 4] {
    let above = NAMES + ABOVE;
    [
        left + ASIDE,
        top + above,
        2.0f64.mul_add(-ASIDE, wide),
        high - above - BELOW,
    ]
}

/// Draws the names of the tabs in the strip's place, the one that is shown standing out, and says where the last one ends.
pub fn names(fields: &mut Fields<'_, '_>, [left, top, wide, _]: [f64; 4], shown: Option<Tab>) -> f64 {
    let theme = fields.paint.theme;
    let mut from = left + ASIDE;
    for tab in Tab::ALL {
        let style = fields.paint.beside(Face::Sans, 12.0);
        let name = fields.paint.language.say(tab.name());
        let long = fields.paint.width(style, name);
        let target = Target::Tab(tab);
        fields.places.note([from - 10.0, top, long + 20.0, NAMES], target);
        let is_shown = shown == Some(tab);
        let colour = if is_shown || fields.places.touches(target)[0] {
            theme.text
        } else {
            style.colour
        };
        fields
            .paint
            .words(crate::paint::Style { colour, ..style }, [from, top + 18.5], name);
        if is_shown {
            fields
                .paint
                .level([from - 4.0, top + NAMES - 2.0, long + 8.0, 2.0], theme.accent);
        }
        from += long + 26.0;
    }
    fields.paint.rule(top + NAMES - 0.5, [left, left + wide]);
    from
}

/// Draws what a tab shows in a place, but for the scope and the spectrum.
pub fn draw(fields: &mut Fields<'_, '_>, [left, top, wide, high]: [f64; 4], tab: Tab) {
    /// How many parts the width of a column has, of which its items have some.
    const PARTS: f64 = 12.0;
    let columns = of_tab(tab);
    let shares: f64 = columns.iter().map(|column| column.share).sum();
    let room = columns.iter().skip(1).fold(wide, |room, _| room - BETWEEN);
    let mut from = left;
    for column in &columns {
        let wide = room * column.share / shares;
        let count = column.rows.iter().fold(0.0, |count, _| count + 1.0);
        let each = (GAP.mul_add(1.0 - count, high) / count).at_least(0.0);
        let mut y = top;
        for row in &column.rows {
            let part = (wide + GAP) / PARTS;
            let mut x = from;
            for (parts, item) in row {
                let own = f64::from(*parts) * part;
                // What is a line high lies in the middle of its row.
                let is_line = matches!(item, Item::Choice(..) | Item::Switch(..) | Item::Words(_));
                let tall = if is_line { LINE.at_most(each) } else { each };
                item.draw(fields, [x, 0.5f64.mul_add(each - tall, y), own - GAP, tall]);
                x += own;
            }
            y += each + GAP;
        }
        from += wide + BETWEEN;
    }
}

/// The columns of a tab.
fn of_tab(tab: Tab) -> Vec<Column> {
    match tab {
        Tab::Pitch => of_the_pitch(),
        Tab::Lfo => of_the_lfo(),
        Tab::Controllers => vec![
            of_a_controller("Wheel", "modulation_wheel"),
            of_a_controller("Foot", "foot_controller"),
            of_a_controller("Breath", "breath_controller"),
            of_a_controller("Pressure", "aftertouch"),
        ],
        Tab::Voice => of_the_voice(),
        Tab::Part => of_the_part(),
        Tab::Output => Vec::new(),
    }
}

/// A value by its parameter's name, with one that says what it is.
fn value(label: &'static str, name: &str) -> Option<Item> {
    named(name).map(|parameter| Item::Small(label, parameter))
}

/// The same of what is on or off.
fn switch(label: &'static str, name: &str) -> Option<Item> {
    named(name).map(|parameter| Item::Switch(label, parameter))
}

/// The same of one of a few.
fn choice(faces: Faces, name: &str) -> Option<Item> {
    named(name).map(|parameter| Item::Choice(faces, parameter))
}

/// A column with two rows.
fn two(share: f64, upper: Row, lower: Row) -> Column {
    Column {
        share,
        rows: vec![upper, lower],
    }
}

/// One that has a plot.
fn plot(share: f64, whose: Whose) -> Column {
    Column {
        share,
        rows: vec![vec![(12, Item::Plot(whose))]],
    }
}

fn of_the_pitch() -> Vec<Column> {
    let four = |labels: [&'static str; 4], of: &str| {
        let mut n = 0;
        row(labels.map(|label| {
            n += 1;
            (3, value(label, &format!("voice.pitch_eg.{of}.{n}")))
        }))
    };
    let numbers = two(
        1.0,
        four(["R1", "R2", "R3", "R4"], "rate"),
        four(["L1", "L2", "L3", "L4"], "level"),
    );
    vec![plot(1.5, Whose::Pitch), numbers]
}

fn of_the_lfo() -> Vec<Column> {
    let own = two(
        1.0,
        row([(12, choice(Faces::Waves, "voice.lfo.wave"))]),
        row([
            (6, value("Speed", "voice.lfo.speed")),
            (6, value("Delay", "voice.lfo.delay")),
        ]),
    );
    let does = two(
        1.3,
        row([
            (6, value("Pitch depth", "voice.lfo.pitch_depth")),
            (6, value("Pitch sens.", "voice.pitch_sensitivity")),
        ]),
        row([
            (6, value("Amp. depth", "voice.lfo.amplitude_depth")),
            (6, value("Key sync", "voice.lfo.sync")),
        ]),
    );
    vec![plot(1.2, Whose::Wave), own, does]
}

/// Where a controller stands, how far it goes, and in what.
fn of_a_controller(label: &'static str, name: &str) -> Column {
    let own = |rest: &str| format!("function.{name}.{rest}");
    two(
        1.0,
        row([
            (6, value(label, &format!("controller.{name}"))),
            (6, value("Range", &own("range"))),
        ]),
        row([
            (4, switch("Pitch", &own("assign.pitch"))),
            (4, switch("Amp", &own("assign.amplitude"))),
            (4, switch("EG", &own("assign.eg_bias"))),
        ]),
    )
}

fn of_the_voice() -> Vec<Column> {
    let whole = two(
        1.0,
        row([
            (6, value("Feedback", "voice.feedback")),
            (6, value("Transpose", "voice.transpose")),
        ]),
        row([
            (6, value("Osc. sync", "voice.oscillator_sync")),
            (6, choice(Faces::Words(&["Poly", "Mono"]), "function.polyphony")),
        ]),
    );
    let moves = two(
        1.0,
        row([
            (6, value("Bend", "function.pitch_bend_range")),
            (6, value("Step", "function.pitch_bend_step")),
        ]),
        row([
            (6, value("Glide", "function.portamento_time")),
            (6, value("Glissando", "function.glissando")),
        ]),
    );
    let stands = two(
        0.6,
        row([(12, value("Pitch wheel", "controller.bend"))]),
        row([(
            12,
            choice(Faces::Words(&["Retain", "Follow"]), "function.portamento_mode"),
        )]),
    );
    let feet = two(
        0.5,
        row([(12, switch("Sustain", "controller.sustain"))]),
        row([(12, switch("Portamento", "controller.portamento"))]),
    );
    vec![whole, moves, stands, feet]
}

fn of_the_part() -> Vec<Column> {
    let hears = two(
        1.0,
        row([(4, switch("On", "part.on")), (8, switch("All channels", "part.omni"))]),
        row([(6, value("Channel", "part.channel")), (6, value("Group", "part.group"))]),
    );
    let keys = two(
        1.0,
        row([
            (6, value("Lowest", "part.lowest_key")),
            (6, value("Highest", "part.highest_key")),
        ]),
        row([(
            12,
            choice(Faces::Words(&["All keys", "Odd", "Even"]), "part.key_filter"),
        )]),
    );
    let notes = two(
        1.0,
        row([
            (6, value("Shift", "part.note_shift")),
            (6, value("Notes", "part.note_limit")),
        ]),
        row([(12, switch("Alternate", "part.alternate"))]),
    );
    let loud = two(
        0.7,
        row([(12, value("Volume", "controller.volume"))]),
        row([(12, value("Expression", "controller.expression"))]),
    );
    vec![hears, keys, notes, loud]
}

#[cfg(test)]
mod tests {
    use super::{ABOVE, ASIDE, BELOW, BETWEEN, HIGH, NAMES, Tab, of_tab};
    use crate::inspector::GAP;
    use crate::inspector::tests::{assert_room, by_each_theme};
    use crate::overview::SIZE;
    use crate::text::Face;

    #[test]
    fn every_name_finds_room_by_every_theme() {
        by_each_theme(|paint| {
            for tab in Tab::ALL {
                let columns = of_tab(tab);
                let shares: f64 = columns.iter().map(|column| column.share).sum();
                let between = columns.iter().skip(1).map(|_| BETWEEN).sum::<f64>();
                let room = SIZE[0] - 2.0 * ASIDE - between;
                for column in &columns {
                    let count = column.rows.iter().fold(0.0, |count, _| count + 1.0);
                    let high = (GAP.mul_add(1.0 - count, HIGH - NAMES - ABOVE - BELOW)) / count;
                    let part = (room * column.share / shares + GAP) / 12.0;
                    for (parts, item) in column.rows.iter().flatten() {
                        assert_room(paint, *item, [f64::from(*parts).mul_add(part, -GAP), high]);
                    }
                }
            }
            // And the tabs' own beside one another.
            let style = paint.beside(Face::Sans, 12.0);
            let long: f64 = Tab::ALL
                .into_iter()
                .map(|tab| paint.width(style, paint.language.say(tab.name())) + 26.0)
                .sum();
            assert!(long < 0.5 * SIZE[0], "{long} by {}", paint.theme.name);
        });
    }
}

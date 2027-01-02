// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! How well what a theme draws is told from what lies below it (docs/UI.md §6): by the ratio of the two amounts of light, as
//! \[WCAG22\] has it, for every two colours that the editor draws one upon the other.

use keptone_render::colour::Colour;

use crate::theme::Theme;

/// The least ratio for what is read, and for what is seen: a control, a line of a graph and a figure as large as a node's.
const READ: f64 = 4.5;
const SEEN: f64 = 3.0;

/// Two colours of a theme's, one upon the other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contrast {
    /// The names in a theme's file of the one that is drawn and of the one below it.
    pub names: [&'static str; 2],
    /// How many times as much light the one has as the other, whichever has more, each with a twentieth for the room's.
    pub ratio: f64,
    /// How many times it has to be, to be told from it by most people.
    pub least: f64,
}

impl Contrast {
    /// Whether it is too little.
    #[must_use]
    pub fn is_low(&self) -> bool {
        self.ratio < self.least
    }
}

/// A colour upon another one, where it lets some of that through.
pub(crate) fn upon(colour: Colour, below: Colour) -> Colour {
    let through = 1.0 - colour.0[3];
    Colour(std::array::from_fn(|n| below.0[n].mul_add(through, colour.0[n])))
}

/// How bright a colour is to the eye.
pub(crate) fn brightness(Colour([red, green, blue, _]): Colour) -> f64 {
    let green_and_blue = 0.7152f64.mul_add(f64::from(green), 0.0722 * f64::from(blue));
    0.2126f64.mul_add(f64::from(red), green_and_blue)
}

/// Every two colours of a theme's that lie one upon the other.
#[must_use]
pub fn contrasts(theme: &Theme) -> Vec<Contrast> {
    let grounds = [
        ("panel", theme.panel),
        ("panel_raised", theme.raised),
        ("field", theme.field),
        ("canvas", theme.canvas),
        ("row_selected", theme.row_selected),
        ("node_carrier_fill", theme.carrier[0]),
        ("node_modulator_fill", theme.modulator[0]),
    ];
    let of = |fore: (&'static str, Colour), below: (&'static str, Colour), least: f64| {
        // Whatever lets something through lies on the ground.
        let ground = upon(below.1, theme.ground);
        let (one, other) = (brightness(upon(fore.1, ground)), brightness(ground));
        let (more, less) = if one > other { (one, other) } else { (other, one) };
        Contrast {
            names: [fore.0, below.0],
            ratio: (more + 0.05) / (less + 0.05),
            least,
        }
    };
    let mut every = Vec::new();
    for below in grounds {
        every.push(of(("text", theme.text), below, READ));
        every.push(of(("text_secondary", theme.text_secondary), below, READ));
    }
    let [panel, raised, field, canvas, row, carrier, modulator] = grounds;
    let (accent, bus, filled) = (
        ("accent", theme.accent),
        ("bus", theme.bus),
        ("plot_fill", theme.plot_fill),
    );
    every.push(of(("accent_ink", theme.accent_ink), accent, READ));
    every.extend([canvas, panel].map(|below| of(accent, below, READ)));
    every.push(of(bus, canvas, READ));
    // What is no word: the lines of values, plots and the graph, lamps, and the numbers of the operators in their nodes.
    every.extend([field, raised, row].map(|below| of(accent, below, SEEN)));
    every.extend([canvas, field, panel, row].map(|below| of(("edge", theme.edge), below, SEEN)));
    every.push(of(("node_carrier_border", theme.carrier[1]), canvas, SEEN));
    every.push(of(("node_modulator_border", theme.modulator[1]), canvas, SEEN));
    every.push(of(("text_secondary", theme.text_secondary), filled, SEEN));
    every.push(of(accent, filled, SEEN));
    for hue in theme.operators {
        let hue = ("operators", hue);
        every.extend([panel, row].map(|below| of(hue, below, READ)));
        every.extend([carrier, modulator, field, filled].map(|below| of(hue, below, SEEN)));
    }
    every
}

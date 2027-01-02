// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plots of the inspector (docs/UI.md §4.2), whose points a user takes to where they are to be, by which the values
//! follow. That of an envelope has what a held key gives, with a point where each of its segments ends, and from the time
//! on at which the key is let go what that gives, up to the last point. That of the keyboard's scaling has the level of an
//! operator at each key, with a point at the break point and one at either end.

use crate::alive::Alive;
use crate::axes::{self, Axes};
use crate::contrast::brightness;
use crate::course::{Course, Swing};
use crate::fields::Fields;
use crate::grip;
use crate::live::Live;
use crate::meaning::{self, LOWEST_KEY, Terms, Unit};
use crate::paint::Paint;
use crate::places::Target;
use crate::text::Face;
use crate::words::Language;
use keptone_host::parameters::Parameter;
use keptone_host::steps::Origin;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::voice::Operator;
use keptone_platform::Modifiers;
use keptone_render::colour::Colour;

/// How the plots of the envelopes have the time.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Times {
    /// When the key is let go.
    pub until: Until,
    /// How far from the left a time lies.
    pub axis: Axis,
}

/// After how many seconds the key is let go, or none where that is once the envelope has come to its third level:
/// `ui.eg_plot.hold`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Until(pub Option<f64>);

/// The time after which it is where nothing else is said, or where an envelope never comes to that level.
const HOLD: f64 = 1.0;

impl Default for Until {
    fn default() -> Self {
        Self(Some(HOLD))
    }
}

/// How far from the left a time lies: `ui.eg_plot.time`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Axis {
    /// By its square root, so that what takes milliseconds is seen beside what takes seconds.
    #[default]
    Root,
    /// In proportion.
    Linear,
}

/// What stays free within a plot's border above it.
const ABOVE: f64 = 8.0;

/// How far below its highest level an operator's plot goes, in decibels.
const LOWEST: f64 = -96.0;

/// How far below a plot its keyboard lies.
const AWAY: f64 = 4.0;

/// How far about a point a pointer finds it.
const REACH: f64 = 12.0;

/// How far a pointer goes along an axis before a point goes along it as well.
const STILL: f64 = 4.0;

/// The keys at which an envelope is the slowest and the fastest that a piano's keyboard has.
const ENDS: [f64; 2] = [21.0, 108.0];

/// The key of the envelope itself: A4.
const KEY: f64 = 69.0;

/// The keys that a break point can be at.
pub(crate) const KEYS: [f64; 2] = [LOWEST_KEY, LOWEST_KEY + 99.0];

/// What a plot shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Whose {
    /// An operator's envelope, from 0 on.
    Operator(usize),
    /// The pitch's.
    Pitch,
    /// The level that an operator has at each key.
    Keys(usize),
    /// The LFO's wave.
    Wave,
}

impl Whose {
    /// How high its plot is with what is written below it.
    #[must_use]
    pub const fn high(self) -> f64 {
        if matches!(self, Self::Wave) { 84.0 } else { 112.0 }
    }

    /// What stays free within a plot's border at its sides, and below it: where the time is written, or where the keys lie
    /// with their names.
    const fn beside(self) -> [f64; 2] {
        if matches!(self, Self::Keys(_)) {
            [6.0, 33.0]
        } else {
            [8.0, 17.0]
        }
    }

    /// How far below the plot the line lies on which its words stand.
    const fn below(self) -> f64 {
        self.beside()[1] - 5.0
    }

    /// The same of the others among some operators, each with its number, where it is one's.
    fn others(self, selected: &[usize]) -> Vec<(Self, usize)> {
        let (own, of_another): (usize, fn(usize) -> Self) = match self {
            Self::Operator(own) => (own, Self::Operator),
            Self::Keys(own) => (own, Self::Keys),
            Self::Pitch | Self::Wave => return Vec::new(),
        };
        let others = selected.iter().filter(|other| **other != own);
        others.map(|other| (of_another(*other), *other)).collect()
    }

    /// Where the envelope of a note that sounds is in its plot: after as long as its key is held, or from where the plot has
    /// it let go on as long as it has been let go.
    fn now(self, alive: &Alive, until: f64) -> Option<[f64; 2]> {
        let (held, released) = alive.times();
        let time = released.map_or(held, |released| until + released);
        let level = match self {
            Self::Operator(own) => alive.level(own)?,
            Self::Pitch => alive.pitch(),
            Self::Keys(_) | Self::Wave => return None,
        };
        Some([time, level])
    }

    /// The parameters that follow a point to the right and down. A point of an envelope has the rate of the segment that ends
    /// there, and its level. Those of the scaling have the left depth, the right one, and the break point.
    #[must_use]
    pub fn parameters(self, point: u8) -> [Option<PartParameter>; 2] {
        let of = |own: usize, name: &str| PartParameter::of_name(&format!("voice.op{}.{name}", own + 1));
        let n = u32::from(point) + 1;
        match self {
            Self::Operator(own) => ["rate", "level"].map(|name| of(own, &format!("eg.{name}.{n}"))),
            Self::Pitch => ["rate", "level"].map(|name| PartParameter::of_name(&format!("voice.pitch_eg.{name}.{n}"))),
            Self::Keys(own) => match point {
                0 => [None, of(own, "left_depth")],
                1 => [None, of(own, "right_depth")],
                _ => [of(own, "break_point"), None],
            },
            Self::Wave => [None, None],
        }
    }

    /// The least and the most that its plot shows, with these levels in it: decibels over an operator's highest, and cents.
    fn range(self, levels: impl Iterator<Item = f64>) -> [f64; 2] {
        /// How far the pitch may go to either side.
        const CENTS: [f64; 6] = [100.0, 200.0, 500.0, 1_000.0, 2_000.0, 4_800.0];
        match self {
            Self::Operator(_) | Self::Keys(_) => [LOWEST, 0.0],
            Self::Wave => [-1.0, 1.0],
            Self::Pitch => {
                let most = levels.fold(0.0, |most: f64, level| most.at_least(level.abs()));
                let most = CENTS.into_iter().find(|cents| *cents >= most).unwrap_or(most);
                [-most, most]
            }
        }
    }
}

/// What there is to show of a part.
#[derive(Debug, Clone)]
enum Shown {
    /// An envelope.
    Times(Both),
    /// An operator's levels.
    Keys(Operator),
    /// The LFO's wave.
    Wave(Swing),
}

/// An envelope while its key is held, and from when it is let go on, after so many seconds.
#[derive(Debug, Clone)]
struct Both {
    held: Course,
    released: Course,
    until: f64,
    axis: Axis,
}

impl Both {
    fn new(held: Course, Times { until, axis }: Times) -> Self {
        /// The longest, which is as good as for ever.
        const LONGEST: f64 = 1e18;
        let sustain = || held.segment(2).map(|[_, end]| end).filter(|end| end.is_finite());
        let until = until.0.or_else(sustain).unwrap_or(HOLD).at_most(LONGEST);
        Self {
            released: held.released(until),
            held,
            until,
            axis,
        }
    }
}

impl Shown {
    /// What a part has at a key.
    fn of(whose: Whose, part: &Part, key: f64, terms: &Terms) -> Self {
        let voice = &part.patch.voice;
        let times = |course| Self::Times(Both::new(course, terms.times));
        match whose {
            Whose::Operator(own) => times(Course::of_operator(part.patch.operator(own), key, terms)),
            Whose::Pitch => times(Course::of_pitch(&voice.pitch_envelope)),
            Whose::Keys(own) => Self::Keys(*part.patch.operator(own)),
            Whose::Wave => Self::Wave(Swing::of(&voice.lfo)),
        }
    }

    /// Where a point lies on the curve: its time or its key, and its level. None where the curve never comes to it.
    fn point(&self, point: u8) -> Option<[f64; 2]> {
        match self {
            Self::Times(both) => both.point(point),
            Self::Keys(own) => {
                let ends = [KEYS[0], KEYS[1], KEYS[0] + own.break_point.get()];
                let key = *ends.get(usize::from(point))?;
                Some([key, meaning::level_at(own, key)])
            }
            Self::Wave(_) => None,
        }
    }

    /// What lies at the left edge and at the right one, and the levels at the lower edge and at the upper one.
    fn sides(&self, whose: Whose) -> [[f64; 2]; 2] {
        match self {
            Self::Times(both) => {
                let levels = [0, 1, 2, 3].map(|point| both.held.target(point));
                [[0.0, both.end()], whose.range(levels.into_iter())]
            }
            // Each key has half of its room to either side of it.
            Self::Keys(_) => [[KEYS[0] - 0.5, KEYS[1] + 0.5], whose.range(core::iter::empty())],
            // As long as the depth rises, and two periods more, where there are any.
            Self::Wave(own) => {
                let more = Some(2.0 * own.period()).filter(|more| more.is_finite()).unwrap_or(1.0);
                [
                    [0.0, axes::round_from(own.whole() + more)],
                    whose.range(core::iter::empty()),
                ]
            }
        }
    }

    /// What a point says: of an envelope how long the segment to it takes and the level toward which that goes, and of a key
    /// its name and its level.
    fn says(&self, whose: Whose, point: u8, language: Language) -> String {
        let (first, unit, level) = match (self, whose) {
            (Self::Times(both), _) => {
                let course = if point < 3 { &both.held } else { &both.released };
                let length = course.segment(point).map_or(f64::INFINITY, |[from, end]| end - from);
                let unit = if whose == Whose::Pitch {
                    Unit::Cent
                } else {
                    Unit::Decibel
                };
                (Unit::Second.text(length), unit, course.target(point))
            }
            (Self::Keys(_), _) => {
                let [key, level] = self.point(point).unwrap_or_default();
                (meaning::key_name(key), Unit::Decibel, level)
            }
            (Self::Wave(_), _) => return String::new(),
        };
        format!("{first}  {}", unit.said(level, language))
    }
}

impl Both {
    /// When a point lies on the curve, and its level: the first two where their segments end, as others follow those at once,
    /// and the last two where the curve comes to their level or to the plot's lowest. None where the segment never ends.
    fn point(&self, point: u8) -> Option<[f64; 2]> {
        let course = if point < 3 { &self.held } else { &self.released };
        if point < 2 {
            return course.end(point);
        }
        let level = course.target(point);
        Some([course.arrival(point, level.at_least(LOWEST))?, level])
    }

    /// The least of the round times by which everything is over.
    fn end(&self) -> f64 {
        let last = (0..4)
            .filter_map(|point| Some(self.point(point)?[0]))
            .fold(self.until, MinMax::at_least);
        axes::round_from(last)
    }
}

/// A plot's axes, and what it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    whose: Whose,
    axes: Axes,
}

impl Frame {
    /// The one that has room for all that there is to show.
    fn new(whose: Whose, [left, top, wide, high]: [f64; 4], shown: &Shown) -> Self {
        let [aside, below] = whose.beside();
        let [across, range] = shown.sides(whose);
        let axes = Axes {
            place: [left + aside, top + ABOVE, wide - 2.0 * aside, high - ABOVE - below],
            across,
            is_root: matches!(shown, Shown::Times(both) if both.axis == Axis::Root),
            range,
        };
        Self { whose, axes }
    }

    /// Where a point lies, also below the lower edge and above the upper one: but for an operator's levels, all of which that
    /// are lower lie at the lower edge.
    fn beyond(&self, [own, level]: [f64; 2]) -> [f64; 2] {
        let level = match self.whose {
            Whose::Operator(_) | Whose::Keys(_) => level.at_least(self.axes.range[0]),
            Whose::Pitch | Whose::Wave => level,
        };
        [self.axes.x(own), self.axes.y(level)]
    }
}

/// A point that a user holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pull {
    /// Where its values belong.
    origin: Origin,
    frame: Frame,
    point: u8,
    /// Where it lay as it was taken, how far the pointer has gone since, and whether it goes along to the right and
    /// down.
    from: [f64; 2],
    way: [f64; 2],
    goes: [bool; 2],
}

impl Pull {
    /// Takes a point of a plot that lies at a place, as a part has it whose patch belongs somewhere: none where the envelope
    /// does not come to it.
    #[must_use]
    pub fn new(
        (whose, point): (Whose, u8),
        place: [f64; 4],
        (origin, part): (Origin, &Part),
        terms: &Terms,
    ) -> Option<Self> {
        let shown = Shown::of(whose, part, KEY, terms);
        let frame = Frame::new(whose, place, &shown);
        Some(Self {
            origin,
            frame,
            point,
            from: frame.axes.at(shown.point(point)?),
            way: [0.0; 2],
            goes: [false; 2],
        })
    }

    /// Whether its values belong there.
    #[must_use]
    pub fn is_of(&self, origin: Origin) -> bool {
        self.origin == origin
    }

    /// Takes it along with the pointer, which goes so far to the right and down, a tenth as far with Shift: what its level
    /// and its rate are then, where they go along.
    pub fn go(&mut self, by: [f64; 2], keys: Modifiers, part: &Part, terms: &Terms) -> Vec<(PartParameter, f64)> {
        let share = if keys.shift { 0.1 } else { 1.0 };
        for (n, by) in by.into_iter().enumerate() {
            self.way[n] += share * by;
            self.goes[n] |= self.way[n].abs() >= STILL * share;
        }
        let parameters = self.frame.whose.parameters(self.point);
        let mut own = part.clone();
        let mut next = Vec::new();
        // What goes along down first, by which an envelope's segment takes another time.
        for (axis, parameter) in parameters.into_iter().enumerate().rev() {
            if let Some(parameter) = parameter.filter(|_| self.goes[axis]) {
                let value = self.nearest(axis, parameter, keys, &own, terms);
                own.set_value(parameter, value);
                next.push((parameter, value));
            }
        }
        next
    }

    /// The value among those that there are with these keys held at which the point comes the nearest to the pointer along
    /// an axis, and of several the one that is the nearest to the value that there is.
    fn nearest(&self, axis: usize, parameter: PartParameter, keys: Modifiers, part: &Part, terms: &Terms) -> f64 {
        let there = part.value(parameter).unwrap_or(0.0);
        let to = self.from[axis] + self.way[axis];
        let mut own = part.clone();
        // How far to the right or down of the pointer it lies.
        let mut at = |value: f64| {
            own.set_value(parameter, value);
            // One to which the curve never comes lies behind the right edge.
            let point = Shown::of(self.frame.whose, &own, KEY, terms).point(self.point);
            point.map_or(f64::INFINITY, |point| self.frame.beyond(point)[axis] - to)
        };
        let of = Parameter::Part(0, parameter);
        let (least, most) = of.range();
        let steps = (0..=u16::MAX)
            .map(|n| least + f64::from(n))
            .take_while(|value| *value <= most);
        let mut every: Vec<(f64, f64)> = steps.map(|value| (value, at(value))).collect();
        if keys.shift {
            // Tenths of a step, between two between which the pointer lies.
            for two in 1..every.len() {
                let [(first, one), (_, other)] = [every[two - 1], every[two]];
                if (one < 0.0) != (other < 0.0) {
                    let tenths = (1..10u8).map(|n| grip::nearest(of, f64::from(n).mul_add(0.1, first), keys));
                    every.extend(tenths.map(|value| (value, at(value))));
                }
            }
        }
        every.push((there, at(there)));
        let order = |(value, away): &(f64, f64)| [away.abs(), (value - there).abs()];
        let nearest = every.iter().min_by(|one, other| {
            let ([near, one], [far, other]) = (order(one), order(other));
            near.total_cmp(&far).then(one.total_cmp(&other))
        });
        nearest.map_or(there, |(value, _)| *value)
    }
}

impl Shown {
    /// Draws what lies behind every curve: the axes, the envelopes from that of the lowest key to that of the highest one
    /// where those are others, and the keys.
    fn ground(&self, Frame { whose, axes }: &Frame, paint: &mut Paint<'_>, hue: Colour, ends: Option<&[Both; 2]>) {
        if let Some([low, high]) = ends {
            axes.between(paint, paint.theme.plot_fill, |time| [low.at(time), high.at(time)]);
        }
        axes.levels(paint);
        match self {
            Self::Times(_) | Self::Wave(_) => axes.seconds(paint, whose.below()),
            Self::Keys(own) => keyboard(axes, paint, KEYS[0] + own.break_point.get(), hue),
        }
    }

    /// Draws its curve, and what belongs to that.
    fn draw(&self, axes: &Axes, paint: &mut Paint<'_>, hue: Colour) {
        match self {
            Self::Times(both) => both.draw(axes, paint, hue),
            Self::Keys(own) => draw_keys(own, axes, paint, hue),
            Self::Wave(own) => draw_wave(own, axes, paint, hue),
        }
    }

    /// Draws its curve alone.
    fn trace(&self, axes: &Axes, paint: &mut Paint<'_>, hue: Colour) {
        match self {
            Self::Times(both) => {
                let points = [0, 1, 2, 3].map(|point| both.point(point));
                let corners: Vec<f64> = points.iter().flatten().map(|[time, _]| *time).collect();
                axes.curve(paint, hue, axes.across, &corners, |time| both.at(time));
            }
            Self::Keys(own) => axes.through(paint, hue, keys().map(|key| [key, meaning::level_at(own, key)])),
            Self::Wave(_) => {}
        }
    }
}

impl Both {
    /// What the envelope comes to at a time.
    fn at(&self, time: f64) -> f64 {
        if time < self.until {
            self.held.at(time)
        } else {
            self.released.at(time)
        }
    }
}

/// Draws a keyboard below a plot, on which one key stands out, with the names of every C.
fn keyboard(axes: &Axes, paint: &mut Paint<'_>, chosen: f64, hue: Colour) {
    /// How high it is, and how high its black keys are.
    const KEYBOARD: [f64; 2] = [13.0, 8.0];
    let ([left, top, wide, high], [white, black]) = (axes.place, KEYBOARD);
    let top = top + high + AWAY;
    let (edge, field) = (paint.theme.edge, paint.theme.field);
    let (light, dark) = if brightness(edge) > brightness(field) {
        (edge, field)
    } else {
        (field, edge)
    };
    paint.solid([left, top, wide, white], light);
    for key in (0..=127u8).filter(|key| (KEYS[0]..=KEYS[1]).contains(&f64::from(*key))) {
        let own = f64::from(key);
        let [from, to] = [own - 0.5, own + 0.5].map(|side| axes.x(side));
        let is_chosen = own.to_bits() == chosen.round().to_bits();
        match key % 12 {
            1 | 3 | 6 | 8 | 10 => {
                // The white ones beside it meet below its middle.
                paint.upright([axes.x(own), top, 0.0, white], dark);
                paint.solid([from, top, to - from, black], if is_chosen { hue } else { dark });
            }
            name => {
                if is_chosen {
                    paint.solid([from, top, to - from, white], hue);
                }
                if matches!(name, 0 | 5) {
                    paint.upright([from, top, 0.0, white], dark);
                }
            }
        }
        if key % 12 == 0 {
            axes.below(paint, own, Whose::Keys(0).below(), &meaning::key_name(own));
        }
    }
}

impl Both {
    /// Draws it.
    fn draw(&self, axes: &Axes, paint: &mut Paint<'_>, hue: Colour) {
        let ([_, top, _, high], [_, end]) = (axes.place, axes.across);
        let until = self.until;
        Axes::broken(paint, [axes.x(until), top], high);
        let points = [0, 1, 2, 3].map(|point| self.point(point));
        let corners: Vec<f64> = points.iter().flatten().map(|[time, _]| *time).collect();
        // What a longer hold goes on with lies behind.
        let later = paint.theme.text_secondary;
        axes.curve(paint, later, [until, end], &corners, |time| self.held.at(time));
        axes.curve(paint, hue, [0.0, until], &corners, |time| self.held.at(time));
        axes.curve(paint, hue, [until, end], &corners, |time| self.released.at(time));
    }
}

/// Draws the LFO's wave as deep as it is by then, or what it fills where its periods lie too near to one another.
fn draw_wave(own: &Swing, axes: &Axes, paint: &mut Paint<'_>, hue: Colour) {
    /// How wide a period is at the least that is to be seen.
    const LEAST: f64 = 3.0;
    let end = axes.across[1];
    if axes.x(own.period()) - axes.x(0.0) < LEAST {
        axes.between(paint, paint.theme.plot_fill, |time| [own.depth(time), -own.depth(time)]);
        for side in [1.0, -1.0] {
            axes.curve(paint, hue, [0.0, end], &own.corners(end), |time| side * own.depth(time));
        }
    } else {
        axes.curve(paint, hue, [0.0, end], &own.corners(end), |time| {
            own.depth(time) * own.wave(time)
        });
    }
}

/// Draws the level of an operator at each key, over the keys, with a line from the break point down to its own.
fn draw_keys(own: &Operator, axes: &Axes, paint: &mut Paint<'_>, hue: Colour) {
    let chosen = KEYS[0] + own.break_point.get();
    let ([_, top, _, high], [x, y]) = (axes.place, axes.at([chosen, meaning::level_at(own, chosen)]));
    Axes::broken(paint, [x, y], top + high + AWAY - y);
    // Between two keys side by side the law goes straight on.
    axes.through(paint, hue, keys().map(|key| [key, meaning::level_at(own, key)]));
}

/// Those keys, from the lowest on.
pub(crate) fn keys() -> impl Iterator<Item = f64> {
    let every = (0..=127u8).map(f64::from);
    every.filter(|key| (KEYS[0]..=KEYS[1]).contains(key))
}

/// Draws a plot in a place, with its points, and beside its title, in the row above, what one does that a user holds or that
/// the pointer is over.
pub fn draw(fields: &mut Fields<'_, '_>, place: [f64; 4], whose: Whose) {
    fields.places.note_within(fields.view, place, Target::Plot(whose));
    let theme = fields.paint.theme;
    fields.paint.field(place, theme.rule);
    let (part, Some(terms)) = (fields.part, fields.terms) else {
        return;
    };
    let of = |key: f64| Shown::of(whose, part, key, terms);
    let shown = of(KEY);
    let mut frame = Frame::new(whose, place, &shown);
    // The axes stay as they were while one of the points is held.
    if let Some(pull) = fields.pull.filter(|pull| pull.frame.whose == whose) {
        frame = pull.frame;
    }
    let (hue, is_scaled) = match whose {
        Whose::Operator(own) | Whose::Keys(own) => {
            let is_scaled = fields.part.patch.operator(own).rate_scaling.get() != 0.0;
            (theme.operators[own % theme.operators.len()], is_scaled)
        }
        Whose::Pitch | Whose::Wave => (theme.accent, false),
    };
    let ends = ENDS.map(|key| match of(key) {
        Shown::Times(both) if is_scaled => Some(both),
        _ => None,
    });
    let [low, high] = ends;
    let ends = low.zip(high).map(<[Both; 2]>::from);
    // Those of the other operators that are selected lie behind.
    let others = whose.others(fields.selected).into_iter().map(|(other, own)| {
        let hue = theme.operators[own % theme.operators.len()];
        (Shown::of(other, part, KEY, terms), hue)
    });
    let others: Vec<(Shown, Colour)> = others.collect();
    fields.paint.within(place, |paint| {
        shown.ground(&frame, paint, hue, ends.as_ref());
        for (other, hue) in &others {
            other.trace(&frame.axes, paint, *hue);
        }
        shown.draw(&frame.axes, paint, hue);
    });
    let points: Vec<(u8, [f64; 2])> = (0..4)
        .filter_map(|n| Some((n, frame.axes.at(shown.point(n)?))))
        .collect();
    let until = if let Shown::Times(both) = &shown {
        Some(both.until)
    } else {
        None
    };
    let mut words = until.map_or_else(String::new, |until| {
        let after = Unit::Second.short(until, 6);
        fields.paint.language.with("key off after {1}", &[&after])
    });
    for (n, (number, [x, y])) in points.iter().enumerate() {
        let target = Target::Point(whose, *number);
        // Of those that lie at one place the last is to be seen and to be taken.
        if points[n + 1..]
            .iter()
            .any(|(_, at)| at.map(f64::to_bits) == [x, y].map(|side| side.to_bits()))
        {
            continue;
        }
        let near = [x - REACH, y - REACH, 2.0 * REACH, 2.0 * REACH];
        fields.places.note_within(fields.view, near, target);
        let is_chosen = fields.places.touches(target).contains(&true);
        let (radius, colour) = if is_chosen { (5.0, theme.text) } else { (3.5, hue) };
        fields.paint.disc([*x, *y], radius, colour);
        if is_chosen {
            words = shown.says(whose, *number, fields.paint.language);
        }
    }
    if let Some(until) = until {
        let axes = frame.axes;
        fields.paint.leave(Live::Point { whose, axes, until });
    }
    let style = fields.paint.beside(Face::Mono, 11.0);
    let [left, top, wide, _] = place;
    // Its title has the rest of that row.
    let room = 0.6 * wide;
    fields.paint.cut_before(style, [left + wide, top - 12.0, room], &words);
}

/// Draws where the envelope of a note that sounds is in its plot, whose key is let go after so many seconds.
pub(crate) fn point(paint: &mut Paint<'_>, (whose, axes): (Whose, &Axes), alive: &Alive, until: f64) {
    if let Some(at) = whose.now(alive, until) {
        // With a rim, by which it is none of the points.
        let at = axes.at(at);
        paint.disc(at, 5.5, paint.theme.field);
        paint.disc(at, 3.5, paint.theme.text);
    }
}

/// Draws an operator's envelope by itself, as small as a place is: what a held key gives, and then what it does once that is
/// let go.
pub(crate) fn trace(fields: &mut Fields<'_, '_>, place: [f64; 4], operator: usize) {
    let (own, Some(terms)) = (fields.part.patch.operator(operator), fields.terms) else {
        return;
    };
    let both = Both::new(Course::of_operator(own, KEY, terms), terms.times);
    let axes = Axes {
        place,
        across: [0.0, both.end()],
        is_root: both.axis == Axis::Root,
        range: [LOWEST, 0.0],
    };
    let theme = fields.paint.theme;
    let colour = if own.on {
        theme.operators[operator % theme.operators.len()]
    } else {
        theme.edge
    };
    Shown::Times(both).trace(&axes, fields.paint, colour);
}

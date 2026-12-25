// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What moves a voice's pitch, and its operators' levels beside their envelopes (docs/MATH.md
//! §2.4, §5, §6, §7): the pitch envelope, the portamento, the LFO, the controllers, the bend and
//! the per-note pitch. [`Movers::window`] tells up to where from a place in a quantum none of
//! their laws changes its form, and [`Window`] gives over any part of that from its start what
//! they make of the pitch, of the rates' key and of what the operators keep of their amplitude,
//! as power series in time (§12.10).

use core::f64::consts::LOG2_E;

use keptone_math::eft::two_product;
use keptone_math::series::Series;
use keptone_math::{MinMax, exp2};
use keptone_model::voice::Wave;

use crate::binary64::finite;
use crate::control::{Limited, SATURATION, swell, trembles};
use crate::keyed::{Along, Bent, Key, Through, along};
use crate::lfo::{Fading, Lfo, shape};
use crate::peg::PitchEnvelope;
use crate::portamento::{Glide, Glissando, Unit};
use crate::positions::{Depths, Hands, Lines, crossing};
use crate::time::{Instant, Quantum};
use crate::tuning::Place;

/// An advance of the LFO a sample from which its phase stands still, 2⁵³ turns (MATH §6.1).
const STILL: f64 = 9_007_199_254_740_992.0;

/// 2⁶⁴.
const TWO_TO_64: f64 = 18_446_744_073_709_551_616.0;

/// A voice's portamento as its pitch takes it (MATH §7.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Portamento {
    /// None: the voice sounds its note's own pitch.
    Still,
    /// A glide, in octaves or in keys.
    Glide(Glide),
    /// A glissando, in keys.
    Glissando(Glissando),
}

impl Portamento {
    /// The instant of its next change: a glide's arrival or a glissando's next
    /// step.
    fn end(&self) -> Option<Instant> {
        match self {
            Self::Still => None,
            Self::Glide(glide) => glide.end(),
            Self::Glissando(glissando) => glissando.end(),
        }
    }

    /// Its changes at or before an instant: a glide's arrival, and a
    /// glissando's steps in closed form (`Glissando::advance`).
    pub fn advance(&mut self, to: Instant) {
        match self {
            Self::Still => {}
            Self::Glide(glide) => {
                if glide.end().is_some_and(|end| end <= to) {
                    glide.next();
                }
            }
            Self::Glissando(glissando) => glissando.advance(to),
        }
    }

    /// Makes its changes up to a place in a quantum, with the one whose instant rounds to it.
    pub(crate) fn pass(&mut self, quantum: Quantum, place: f64) {
        self.advance(quantum.at(place));
        if self.end().is_some_and(|end| quantum.place(end) <= place) {
            match self {
                Self::Still => {}
                Self::Glide(glide) => glide.next(),
                Self::Glissando(glissando) => glissando.next(),
            }
        }
    }

    /// A glide's offset at an instant in octaves and its rate, none where there
    /// is no glide: under 12-TET a key is a twelfth of an octave.
    fn glide(&self, at: Instant) -> Option<(f64, f64)> {
        match self {
            Self::Glide(glide) => {
                let offset = glide.offset(at);
                let octaves = match glide.unit() {
                    Unit::Octaves => offset,
                    Unit::Keys => offset / 12.0,
                };
                Some((octaves, glide.rate()))
            }
            Self::Still | Self::Glissando(_) => None,
        }
    }

    /// Its offset at an instant in octaves, once [`Portamento::advance`] has
    /// taken it there: a glide's, that of a glide in keys being the tuning's at the key that
    /// it has reached, or that of a glissando's key that sounds, toward the key of a place.
    #[must_use]
    pub fn octaves(&self, at: Instant, place: Place<'_>) -> f64 {
        match self {
            Self::Still => 0.0,
            Self::Glide(glide) if glide.unit() == Unit::Keys => place.octaves(glide.offset(at)),
            Self::Glide(glide) => glide.offset(at),
            Self::Glissando(glissando) => place.octaves(glissando.sounding(place)),
        }
    }

    /// How many keys from the key of a place it has its note at an instant, once
    /// [`Portamento::advance`] has taken it there: those of a glide in keys and of a
    /// glissando, and those at which the pitch of a glide in octaves lies ([`Place::keys`]).
    #[must_use]
    pub fn reached(&self, at: Instant, place: Place<'_>) -> f64 {
        match self {
            Self::Still => 0.0,
            Self::Glide(glide) if glide.unit() == Unit::Keys => glide.offset(at),
            Self::Glide(glide) => place.keys(glide.offset(at)),
            Self::Glissando(glissando) => glissando.sounding(place),
        }
    }

    /// The keys that it adds to its note at an instant where it moves the note through the
    /// tuning's: a glissando's, which hold still, and a glide's offset with its rate.
    fn through(&self, at: Instant, place: Place<'_>) -> (f64, (f64, f64)) {
        match self {
            Self::Still => (0.0, (0.0, 0.0)),
            Self::Glide(glide) => (0.0, (self.reached(at, place), glide.rate())),
            Self::Glissando(glissando) => (glissando.sounding(place), (0.0, 0.0)),
        }
    }
}

/// What a portamento adds to λ in the ratio mode at an instant beside the slide, and the
/// slide, one in twelfths of a key given.
pub(crate) fn slid(
    place: Place<'_>,
    through: Option<&Through<'_>>,
    portamento: &Portamento,
    slide: f64,
    at: Instant,
) -> (f64, f64) {
    let Some(through) = through else {
        return (portamento.octaves(at, place), slide);
    };
    let keys = finite(12.0 * slide);
    let fixed = through.octaves(keys);
    let ratio = through.octaves(finite(keys + portamento.reached(at, place)));
    (finite(ratio - fixed), fixed)
}

/// What moves a voice, its pitch envelope and its portamento taken to where a window starts.
#[derive(Debug, Clone, Copy)]
pub struct Movers<'a> {
    /// The pitch envelope.
    pub envelope: PitchEnvelope,
    /// The portamento.
    pub portamento: Portamento,
    /// The voice's key after transposition k′ in its tuning, toward which the portamento goes
    /// (MATH §2.1).
    pub place: Place<'a>,
    /// The note's way through its tuning's keys, where the bend, the per-note pitch and the
    /// portamento take it along one (MATH §2.1).
    pub through: Option<Through<'a>>,
    /// The LFO that the voice takes, its part's or its own (MATH §6.5).
    pub lfo: &'a Lfo,
    /// Its wave.
    pub wave: Wave,
    /// σ(PMS), in octaves.
    pub sensitivity: f64,
    /// PMD, the depth of its modulation of the pitch.
    pub depth: f64,
    /// AMD, the depth of its modulation of the amplitude, where an operator takes it.
    pub tremolo: Option<f64>,
    /// What the controllers give where they rest, or go to while `hands` move them.
    pub controllers: Depths,
    /// What moves the controllers, none where each has come to rest (MATH §7.1).
    pub hands: Option<Hands<'a>>,
}

/// From one place in a quantum to the next at which a law of [`Movers`] changes its form, each
/// law by its numbers at the start.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    /// Its start.
    start: f64,
    /// Its end.
    end: f64,
    /// What the pitch envelope and the portamento add to the pitch in the ratio mode, in octaves.
    moved: Way,
    /// The slide, what the bend and the per-note pitch add in either mode, in octaves: its value
    /// and its slope a sample.
    slide: [f64; 2],
    /// The depth of the LFO's modulation of the pitch, in octaves, likewise.
    depth: [f64; 2],
    /// Its wave.
    wave: Shape,
    /// What the operators keep of their amplitude, none where that is all of it.
    tremolo: Option<Tremolo>,
    /// The rates' key by the pitch envelope and the portamento, in keys (MATH §2.6).
    key: Way,
}

/// A line in the samples from a window's start, with a glide's exponential beside it.
#[derive(Debug, Clone, Copy)]
struct Way {
    /// Its value at the start, without the glide.
    value: f64,
    /// Its slope a sample.
    slope: f64,
    /// The glide's distance from its asymptote at the start, 0 where there is none.
    glide: f64,
    /// The rate at which that falls a sample.
    rate: f64,
}

impl Way {
    /// It over a part of the window so many times two samples long.
    fn over(&self, half: f64) -> Series {
        let line = Series::line(self.slope.mul_add(half, self.value), self.slope * half);
        if self.glide == 0.0 {
            return line;
        }
        let octaves = self.rate * LOG2_E * half;
        line.plus(&Series::power(self.glide * exp2(-octaves), -octaves))
    }

    /// Whether it holds still.
    fn holds(&self) -> bool {
        self.slope == 0.0 && (self.glide == 0.0 || self.rate == 0.0)
    }
}

/// The LFO's wave ℓ over a window (MATH §6.2).
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// A line in the samples from its start.
    Line { value: f64, slope: f64 },
    /// −sin 2π(turns + step·τ).
    Sine { turns: f64, step: f64 },
}

impl Shape {
    /// It over a part of the window so many times two samples long.
    fn over(self, half: f64) -> Series {
        match self {
            Self::Line { value, slope } => Series::line(slope.mul_add(half, value), slope * half),
            Self::Sine { turns, step } => {
                let (high, low) = two_product(step, half);
                let middle = (high - high.round_ties_even()) + (low + turns);
                Series::waves(middle, step * half).0.scaled(-1.0)
            }
        }
    }
}

/// What the LFO and the EG bias take of the operators' amplitude (MATH §7.2): 1 − b −
/// m·(1 − ℓ)/2, b and m lines in the samples from a window's start, each its value and its slope.
#[derive(Debug, Clone, Copy)]
struct Tremolo {
    /// b, the EG bias.
    bias: [f64; 2],
    /// m, the depth as the room that the bias leaves it lets it be.
    depth: [f64; 2],
}

impl Movers<'_> {
    /// The window from a place in a quantum on, up to another at the latest.
    ///
    /// The laws' corners and jumps are taken at their places, each the nearest that a quantum
    /// has, and one at the start or before it has passed; the window is a place long at the
    /// least, so that a corner that rounds to its start is passed there.
    #[must_use]
    pub fn window(&self, quantum: Quantum, start: f64, until: f64) -> Window {
        let at = quantum.at(start);
        let mut end = until;
        // The least of the places after the start.
        let meet = |end: &mut f64, place: f64| {
            if place > start {
                *end = end.at_most(place);
            }
        };
        let turn = self.envelope.corner().map(|corner| quantum.place(corner));
        for change in [turn, self.portamento.end().map(|end| quantum.place(end))]
            .into_iter()
            .flatten()
        {
            meet(&mut end, change);
        }
        // The LFO, where it does something.
        let swings = self.sensitivity != 0.0
            && (self.hands.is_some()
                || self.depth != 0.0
                || self.controllers.pitch.value != 0.0
                || self.controllers.pitch.on_scale != 0.0);
        let tremolo = self.tremolo.filter(|&depth| {
            self.hands.is_some()
                || trembles(depth, self.controllers.amplitude, self.controllers.bias)
                || self.controllers.bias.value != 0.0
        });
        let after = |samples: f64| Quantum::nearest(start + samples);
        let fade = Fade::new(self.lfo.fading(at));
        let wave = if swings || tremolo.is_some() {
            self.waving(at, (start, after), &fade, &mut end)
        } else {
            Shape::Line { value: 0.0, slope: 0.0 }
        };
        let given = self.given(at, (start, after), &mut end);
        let fades = |end: f64| {
            let middle = (end - start) / 2.0;
            [fade.at(middle), fade.slope(middle)]
        };
        // Where the depths meet their limits.
        let sources = |fades: [f64; 2], depth: f64, of: fn(&Depths) -> Limited| {
            [
                swell(depth, fades[0], of(&given.depths)),
                swell(depth, fades[1], of(&given.slopes)),
            ]
        };
        let meets = |end: &mut f64, [value, slope]: [f64; 2], bound: f64| {
            let magnitude = 2.0 + value.abs() + bound.abs();
            if let Some(samples) = crossing((value, slope), bound, magnitude, *end - start) {
                meet(end, after(samples));
            }
        };
        if swings {
            let [value, slope] = sources(fades(end), self.depth, |depths| depths.pitch);
            meets(&mut end, [value.on_scale, slope.on_scale], SATURATION);
        }
        let bias = [given.depths.bias, given.slopes.bias];
        if let Some(depth) = tremolo {
            let [value, slope] = sources(fades(end), depth, |depths| depths.amplitude);
            meets(&mut end, [value.on_scale, slope.on_scale], SATURATION);
            let both = [value.on_scale + bias[0].on_scale, slope.on_scale + bias[1].on_scale];
            meets(&mut end, both, SATURATION);
        }
        let (moved, slide, key) = self.moving(&given, at, (start, after), &mut end, turn);
        end = end.at_least(start + Quantum::GRAIN);
        let middle = (end - start) / 2.0;
        let depth = if swings {
            let depth = held(
                sources(fades(end), self.depth, |depths| depths.pitch),
                middle,
                [SATURATION, 0.0],
            );
            depth.map(|depth| finite(self.sensitivity * depth))
        } else {
            [0.0; 2]
        };
        let tremolo = tremolo.map(|depth| {
            let sources = sources(fades(end), depth, |depths| depths.amplitude);
            // The room that the bias leaves, or the depth's own limit where that is less.
            let room = [finite(SATURATION - bias[0].on_scale), -bias[1].on_scale];
            let within = room[1].mul_add(middle, room[0]) < SATURATION;
            Tremolo {
                bias: bias.map(|bias| bias.value),
                depth: held(sources, middle, if within { room } else { [SATURATION, 0.0] }),
            }
        });
        Window {
            start,
            end,
            moved,
            slide,
            depth,
            wave,
            tremolo,
            key,
        }
    }

    /// The LFO's wave from the window's start on, and its end where the wave or its fade has a
    /// corner or a jump before it.
    fn waving(&self, at: Instant, (start, after): (f64, impl Fn(f64) -> f64), fade: &Fade, end: &mut f64) -> Shape {
        for change in [fade.rise, fade.full].map(&after) {
            if change > start {
                *end = end.at_most(change);
            }
        }
        let grid = Grid::new(self.lfo, self.wave, at);
        let mut cell = grid.cell(0.0);
        if grid.next(cell).is_some_and(|next| after(next) <= start) {
            // However many cells end within the start's rounding.
            cell = grid.cell(Quantum::GRAIN);
        }
        if let Some(next) = grid.next(cell) {
            *end = end.at_most(after(next).at_least(start + Quantum::GRAIN));
        }
        grid.shape(self.lfo, self.wave, cell)
    }

    /// What the controllers give from the window's start on, and its end where one of their laws
    /// changes before it.
    fn given(&self, at: Instant, (start, after): (f64, impl Fn(f64) -> f64), end: &mut f64) -> Lines {
        let Some(hands) = &self.hands else {
            return Lines::still(self.controllers);
        };
        let course = hands.course(at);
        let mut stretch = course.stretch(0.0, *end - start);
        if after(stretch.end) <= start {
            // However often a law changes within the start's rounding, or seems to by that of a
            // line whose ends lie far beyond what it passes.
            stretch = course.stretch(Quantum::GRAIN, *end - start);
        }
        *end = end.at_most(after(stretch.end).at_least(start + Quantum::GRAIN));
        stretch.lines
    }

    /// What the pitch envelope, the portamento and, where they go through the tuning's keys, the
    /// bend and the per-note pitch make of the pitch and of the rates' key from an instant on,
    /// with the window's end where a way through the keys comes to another line before it. The
    /// pitch envelope moves up to its corner's place.
    fn moving(
        &self,
        given: &Lines,
        at: Instant,
        (start, after): (f64, impl Fn(f64) -> f64),
        end: &mut f64,
        turn: Option<f64>,
    ) -> (Way, [f64; 2], Way) {
        let rises = if turn.is_none_or(|turn| turn > start) {
            self.envelope.slope()
        } else {
            0.0
        };
        let level = self.envelope.level(at);
        let measured = self.place.measured();
        let Some(through) = &self.through else {
            // Octaves of pitch: a glide's own, or a glissando's key that sounds.
            let (offset, rate) = self.portamento.glide(at).unwrap_or((0.0, 0.0));
            let held = match self.portamento {
                Portamento::Glissando(glissando) => self.place.octaves(glissando.sounding(self.place)),
                Portamento::Still | Portamento::Glide(_) => 0.0,
            };
            let moved = gliding(level + held, rises, (offset, Unit::Octaves.quarter(), rate));
            let key = Way {
                value: 12.0f64.mul_add(moved.value, measured),
                slope: 12.0 * moved.slope,
                glide: 12.0 * moved.glide,
                rate: moved.rate,
            };
            return (moved, [given.slide, given.slide_slope], key);
        };
        let length = *end - start;
        let (held, (offset, rate)) = self.portamento.through(at, self.place);
        let keys = [given.slide, given.slide_slope].map(|slide| finite(12.0 * slide));
        let bent: Bent = through.over(keys, held, (offset, rate), (start, length));
        let way = Key {
            glide: offset,
            rate: if offset == 0.0 { 0.0 } else { rate },
            ..Key::still(self.place.key())
        };
        let own: Along = along(self.place, &way, (start, length));
        for samples in [bent.length, own.length] {
            let place = after(samples);
            if place > start {
                *end = end.at_most(place);
            }
        }
        let beyond = Key::BEYOND;
        let moved = gliding(
            level + bent.beside,
            rises + bent.beside_slope,
            (bent.per_key * offset, (beyond * bent.per_key).abs(), rate),
        );
        // The key that a glide has reached in the tuning, or a glissando's that sounds.
        let reached = self.portamento.octaves(at, self.place);
        let key = gliding(
            12.0f64.mul_add(level + (reached - own.per_key * offset), measured),
            12.0 * rises,
            (12.0 * own.per_key * offset, (12.0 * beyond * own.per_key).abs(), rate),
        );
        (moved, [bent.slide, bent.slide_slope], key)
    }
}

/// A line with a glide: its offset from its target at the start, by how much its asymptote lies
/// beyond that, and its rate.
fn gliding(value: f64, slope: f64, (offset, beyond, rate): (f64, f64, f64)) -> Way {
    let beyond = if offset == 0.0 { 0.0 } else { beyond.copysign(offset) };
    Way {
        value: finite(value - beyond),
        slope: finite(slope),
        glide: finite(offset + beyond),
        rate,
    }
}

/// A depth and its slope within a limit, a line too, as the window's middle has it (MATH §0.7):
/// the depth's own, or the limit's and what the first evaluation of the depth adds to it.
fn held([value, slope]: [Limited; 2], middle: f64, limit: [f64; 2]) -> [f64; 2] {
    let beyond = |of: [f64; 2]| of[1].mul_add(middle, of[0]);
    if beyond([value.on_scale, slope.on_scale]) > beyond(limit) {
        [
            finite(limit[0] + finite(value.value - value.on_scale)),
            finite(limit[1] + finite(slope.value - slope.on_scale)),
        ]
    } else {
        [value.value, slope.value]
    }
}

/// Whether a line, its value and its slope, is 0 throughout.
fn is_nothing([value, slope]: [f64; 2]) -> bool {
    value == 0.0 && slope == 0.0
}

impl Window {
    /// Its start in its quantum.
    #[must_use]
    pub const fn start(&self) -> f64 {
        self.start
    }

    /// Its end.
    #[must_use]
    pub const fn end(&self) -> f64 {
        self.end
    }

    /// What is added to an operator's constant pitch in the ratio mode and in the fixed mode over
    /// its part up to a place, in octaves (MATH §2.4).
    #[must_use]
    pub fn pitches(&self, end: f64) -> [Series; 2] {
        let half = (end - self.start) / 2.0;
        let [slide, rise] = self.slide;
        let mut fixed = Series::line(rise.mul_add(half, slide), rise * half);
        if !is_nothing(self.depth) {
            let [depth, swell] = self.depth;
            let depth = Series::line(swell.mul_add(half, depth), swell * half);
            fixed = fixed.plus(&self.wave.over(half).times(&depth));
        }
        [fixed.plus(&self.moved.over(half)), fixed]
    }

    /// Whether the pitch holds still in both modes.
    #[must_use]
    pub fn holds(&self) -> bool {
        let waves = !matches!(self.wave, Shape::Line { slope: 0.0, .. });
        let swings = self.depth[1] != 0.0 || (self.depth[0] != 0.0 && waves);
        self.moved.holds() && self.slide[1] == 0.0 && !swings
    }

    /// The rates' key by the pitch envelope and the portamento over its part up to a place (MATH
    /// §2.6).
    #[must_use]
    pub fn key(&self, end: f64) -> Series {
        self.key.over((end - self.start) / 2.0)
    }

    /// Whether that key holds still.
    #[must_use]
    pub fn key_holds(&self) -> bool {
        self.key.holds()
    }

    /// What the operators keep of their amplitude over its part up to a place (MATH §7.2), none
    /// where that is all of it.
    #[must_use]
    pub fn kept(&self, end: f64) -> Option<Series> {
        let half = (end - self.start) / 2.0;
        let Tremolo { bias, depth } = self.tremolo?;
        let line = |[value, slope]: [f64; 2]| Series::line(slope.mul_add(half, value), slope * half);
        let left = line(bias).scaled(-1.0).raised(1.0);
        if is_nothing(depth) {
            return (!is_nothing(bias)).then_some(left);
        }
        // (1 − ℓ)/2.
        let fallen = self.wave.over(half).scaled(-0.5).raised(0.5);
        Some(left.plus(&fallen.times(&line(depth)).scaled(-1.0)))
    }
}

/// The LFO's grid of corners and edges from a window's start on: half a turn for the triangle and
/// the square, a turn for the saws and the sample and hold, and none for the sine or a phase that
/// stands still (MATH §6.2).
#[derive(Debug, Clone, Copy)]
struct Grid {
    /// The phase φ at the start, in [0, 1).
    turns: f64,
    /// Its advance s a sample, 0 where it stands still.
    step: f64,
    /// The cells' width in turns, 1/2 or 1, or 0 where there are none.
    width: f64,
    /// The draws that the LFO had made by the start.
    draws: u64,
}

impl Grid {
    /// The grid of an LFO's wave from an instant on.
    fn new(lfo: &Lfo, wave: Wave, at: Instant) -> Self {
        let raw = lfo.step();
        let step = if raw < STILL { raw } else { 0.0 };
        let width = match wave {
            _ if step <= 0.0 => 0.0,
            Wave::Triangle | Wave::Square => 0.5,
            Wave::SawDown | Wave::SawUp | Wave::SampleAndHold => 1.0,
            Wave::Sine => 0.0,
        };
        Self {
            turns: lfo.turns(at),
            step,
            width,
            draws: lfo.draws(at),
        }
    }

    /// The cell that holds an instant so many samples from the start, counted from the start's
    /// period on.
    fn cell(&self, samples: f64) -> f64 {
        if self.width > 0.0 {
            (self.step.mul_add(samples, self.turns) / self.width).floor()
        } else {
            0.0
        }
    }

    /// The samples from the start to the end of a cell, none for a wave without cells: ((k + 1)w −
    /// φ)/s, the difference within u of itself and the quotient within u.
    fn next(&self, cell: f64) -> Option<f64> {
        (self.width > 0.0).then(|| finite((cell + 1.0).mul_add(self.width, -self.turns) / self.step))
    }

    /// The wave on a cell (MATH §6.2), its value at the start from the phase there held within
    /// the cell.
    fn shape(&self, lfo: &Lfo, wave: Wave, cell: f64) -> Shape {
        let still = |value: f64| Shape::Line { value, slope: 0.0 };
        if self.step <= 0.0 {
            return still(shape(wave, self.turns, lfo.held(self.draws)));
        }
        let place = cell * self.width;
        let period = place.floor();
        let first = place - period;
        // From the start of the cell's period.
        let within = (self.turns - period).clamp(first, first + self.width);
        let line = |rise: f64, start: f64| Shape::Line {
            value: rise.mul_add(within, start),
            slope: rise * self.step,
        };
        match wave {
            Wave::Triangle if first < 0.5 => line(-4.0, 1.0),
            Wave::Triangle => line(4.0, -3.0),
            Wave::SawDown => line(-2.0, 1.0),
            Wave::SawUp => line(2.0, -1.0),
            Wave::Square => still(if first < 0.5 { -1.0 } else { 1.0 }),
            Wave::SampleAndHold => still(lfo.held(self.draws.wrapping_add(whole(cell)))),
            Wave::Sine => Shape::Sine {
                turns: self.turns,
                step: self.step,
            },
        }
    }
}

/// A whole count of cells as a u64 modulo 2⁶⁴, as the random source takes its indices (MATH
/// §6.3): a binary64 at or beyond 2⁶⁴ is a multiple of 2¹², and its remainder by 2⁶⁴ is exact.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly"
)]
fn whole(cell: f64) -> u64 {
    (cell - TWO_TO_64 * (cell / TWO_TO_64).floor()) as u64
}

/// The fade w of the LFO's delay from a window's start on (MATH §6.4): 0 before its rise, a line
/// on it and 1 after it.
#[derive(Debug, Clone, Copy)]
struct Fade {
    /// The samples to the rise's start, at or below 0 where it had begun.
    rise: f64,
    /// The samples to where it is full, +∞ where it never is within any time.
    full: f64,
    /// The rise's length in samples.
    length: f64,
    /// w at the rise's anchor: 0 at its start, or w at the window's start where it rises there.
    from: f64,
}

impl Fade {
    /// The fade of an LFO from an instant on.
    fn new(fading: Fading) -> Self {
        match (fading.rise, fading.full) {
            (Some(rise), full) => Self {
                rise,
                full: full.unwrap_or(f64::INFINITY),
                length: fading.length,
                from: 0.0,
            },
            (None, Some(full)) => Self {
                rise: 0.0,
                full,
                length: fading.length,
                from: fading.depth,
            },
            (None, None) => Self {
                rise: f64::NEG_INFINITY,
                full: f64::NEG_INFINITY,
                length: 0.0,
                from: 1.0,
            },
        }
    }

    /// w at the window's start by the law of the stage that holds its middle.
    fn at(&self, middle: f64) -> f64 {
        if middle >= self.full {
            1.0
        } else if middle < self.rise {
            0.0
        } else {
            self.from - self.rise / self.length
        }
    }

    /// Its slope a sample there.
    fn slope(&self, middle: f64) -> f64 {
        if middle >= self.full || middle < self.rise || self.length <= 0.0 {
            0.0
        } else {
            finite(1.0 / self.length)
        }
    }
}

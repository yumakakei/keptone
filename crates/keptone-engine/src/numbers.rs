// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The numbers of a voice's parameters, each on its scale (docs/MATH.md §0.8), in one order, by
//! which a new value of one of them finds what it moves: those of each operator, OP1's first,
//! and those that the voice has besides, its patch's, its part's function data's and note
//! shift, and the two tunes that every part has, and then the factors of its graph's edges, one
//! for each ordered pair of its operators (§8.4), as [`CompiledPatch::factors`] has them. And the lines on which they go to their new
//! values, [`Paths`]: a sounding voice keeps its own, since a note has the values with which it
//! starts at once, but for those that go along a host's lines, which its part keeps for every note.

use keptone_math::MinMax;
use keptone_math::room::{empty, filled};

use crate::binary64::same;
use crate::compile::CompiledPatch;
use crate::graph::evaluation::copied;
use crate::positions::{Pace, Way};
use crate::time::{Instant, Quantum};
use crate::tuning::Tuning;
use crate::voice::Context;

/// The places of an operator's numbers.
pub mod operator {
    /// R1, the first of its four rates.
    pub const RATES: usize = 0;
    /// L1, the first of its four levels.
    pub const LEVELS: usize = 4;
    /// Its rate scaling KRS.
    pub const RATE_SCALING: usize = 8;
    /// Its output level OL.
    pub const OUTPUT_LEVEL: usize = 9;
    /// Its break point BP.
    pub const BREAK_POINT: usize = 10;
    /// The depth of its level scaling left of the break point.
    pub const LEFT_DEPTH: usize = 11;
    /// The depth right of it.
    pub const RIGHT_DEPTH: usize = 12;
    /// Its key velocity sensitivity KVS.
    pub const VELOCITY_SENSITIVITY: usize = 13;
    /// Its amplitude modulation sensitivity AMS.
    pub const AMPLITUDE_SENSITIVITY: usize = 14;
    /// COARSE.
    pub const COARSE: usize = 15;
    /// FINE.
    pub const FINE: usize = 16;
    /// DETUNE.
    pub const DETUNE: usize = 17;
    /// How many there are.
    pub const COUNT: usize = 18;
}

/// The places of the voice's other numbers.
pub mod voice {
    /// R1 of the pitch envelope, the first of four.
    pub const PITCH_RATES: usize = 0;
    /// L1 of the pitch envelope, the first of four.
    pub const PITCH_LEVELS: usize = 4;
    /// FB.
    pub const FEEDBACK: usize = 8;
    /// The LFO's SPEED.
    pub const LFO_SPEED: usize = 9;
    /// Its DELAY.
    pub const LFO_DELAY: usize = 10;
    /// PMD.
    pub const PITCH_DEPTH: usize = 11;
    /// AMD.
    pub const AMPLITUDE_DEPTH: usize = 12;
    /// PMS.
    pub const PITCH_SENSITIVITY: usize = 13;
    /// TRANSPOSE.
    pub const TRANSPOSE: usize = 14;
    /// The part's note shift.
    pub const NOTE_SHIFT: usize = 15;
    /// The pitch bend's RANGE.
    pub const BEND_RANGE: usize = 16;
    /// Its STEP.
    pub const BEND_STEP: usize = 17;
    /// The portamento's TIME.
    pub const PORTAMENTO_TIME: usize = 18;
    /// The RANGE of the modulation wheel, the first of the four controllers'.
    pub const RANGES: usize = 19;
    /// The master tune, in octaves.
    pub const MASTER_TUNE: usize = 23;
    /// A4's frequency in hertz.
    pub const A4: usize = 24;
    /// How many there are.
    pub const COUNT: usize = 25;
}

/// Whether a number goes to its new value in a line here, by its place in a voice of so many
/// operators: all but the LFO's speed and delay, whose lines the LFO has itself (`crate::lfo`).
const fn goes(place: usize, operators: usize) -> bool {
    let others = operators * operator::COUNT;
    place < others || !matches!(place - others, voice::LFO_SPEED | voice::LFO_DELAY)
}

/// The place of the first of the factors of the edges between so many operators.
const fn factors(operators: usize) -> usize {
    operators * operator::COUNT + voice::COUNT
}

/// How much each number of a voice moves a sample.
#[derive(Debug, Clone, PartialEq)]
pub struct Slopes {
    /// Its operators', by [`operator`]'s places.
    pub operators: Vec<[f64; operator::COUNT]>,
    /// Its others, by [`voice`]'s.
    pub voice: [f64; voice::COUNT],
    /// Its edges' factors', by the places that [`CompiledPatch::factors`] has them at.
    pub factors: Vec<f64>,
    /// Which of each operator's have moved to where the voice has come to, and of its others
    /// last.
    moved: Vec<Moved>,
}

impl Slopes {
    /// Has nothing move.
    fn clear(&mut self) {
        self.operators.fill([0.0; operator::COUNT]);
        self.voice = [0.0; voice::COUNT];
        self.factors.fill(0.0);
        self.moved.fill(Moved::default());
    }

    /// Which of an operator's numbers have moved.
    #[must_use]
    pub fn moved(&self, operator: usize) -> Moved {
        self.moved.get(operator).copied().unwrap_or_default()
    }

    /// Which of the voice's others have.
    #[must_use]
    pub fn moved_of_voice(&self) -> Moved {
        self.moved.last().copied().unwrap_or_default()
    }

    /// Whether one of an operator's numbers of some places moves from there on.
    #[must_use]
    pub fn moves(&self, operator: usize, mut places: impl Iterator<Item = usize>) -> bool {
        let slopes = self.operators.get(operator);
        slopes.is_some_and(|slopes| places.any(|place| slopes[place] != 0.0))
    }
}

/// Which of some numbers have moved, a bit for each by its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Moved(u32);

impl Moved {
    /// Whether one of those of some places has.
    #[must_use]
    pub fn any(self, mut places: impl Iterator<Item = usize>) -> bool {
        places.any(|place| self.0 >> place & 1 != 0)
    }
}

/// A patch as a voice has it where it has come to, with the numbers that its patch does not hold.
#[derive(Debug)]
struct There {
    /// The patch, but for its plan, which the voice has.
    patch: CompiledPatch,
    /// The part's note shift, the master tune in octaves and A4's frequency in hertz.
    others: [f64; 3],
    /// The part's tuning with A4 there, none where that is where the part has it.
    tuning: Option<Tuning>,
}

/// The numbers that are on their way to new values (MATH §0.8), each in a straight line of its own,
/// by its place, those of the operators first: a voice's, or of a part those that go along a
/// host's lines, which every note of it follows.
#[derive(Debug, PartialEq)]
pub struct Paths(Vec<(usize, Way)>);

/// A copy has the room of what it copies, so that it takes as many numbers on their way.
impl Clone for Paths {
    fn clone(&self) -> Self {
        Self(copied(&self.0, self.0.capacity()))
    }
}

/// Goes through the numbers that a voice's part gives it, by their places, with the value that each
/// has under one context and under another.
fn numbers((old, new): (&Context<'_>, &Context<'_>), mut take: impl FnMut(usize, [f64; 2])) {
    let count = new.patch.operators.len();
    for (k, (old, new)) in old.patch.operators.iter().zip(&new.patch.operators).enumerate() {
        for (n, (old, new)) in old.numbers().into_iter().zip(new.numbers()).enumerate() {
            take(k * operator::COUNT + n, [old, new]);
        }
    }
    let edges = old.patch.factors.iter().zip(&new.patch.factors);
    let [old, new] = [old, new].map(|context| context.patch.numbers(context.others()));
    for (n, (old, new)) in old.into_iter().zip(new).enumerate() {
        take(count * operator::COUNT + n, [old, new]);
    }
    for (place, (old, new)) in (factors(count)..).zip(edges) {
        take(place, [*old, *new]);
    }
}

impl Paths {
    /// None, and no room for any.
    pub const NONE: Self = Self(Vec::new());

    /// None, with room for those of so many operators, or no memory for them.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        let of_operators = operators.checked_mul(operator::COUNT)?;
        let of_edges = operators.checked_mul(operators)?;
        empty(of_operators.checked_add(voice::COUNT)?.checked_add(of_edges)?).map(Self)
    }

    /// Whether there is one.
    #[must_use]
    pub const fn any(&self) -> bool {
        !self.0.is_empty()
    }

    /// Lets go of them all.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Lets go of those that have come to rest by an instant.
    pub fn rest(&mut self, at: Instant) {
        self.0.retain(|(_, way)| way.end().is_some_and(|end| end > at));
    }

    /// Whether one of them has yet to come to rest at an instant.
    #[must_use]
    pub fn moves(&self, at: Instant) -> bool {
        self.0.iter().any(|(_, way)| way.moves(at))
    }

    /// Where the number of a place lies among them, none where it rests.
    fn find(&self, place: usize) -> Option<usize> {
        self.0.iter().position(|(own, _)| *own == place)
    }

    /// One of the numbers that a voice of so many operators has besides theirs, at an instant, which
    /// goes to a value or rests there: a host's line is moved by how far that lies from its end.
    #[must_use]
    pub fn there(&self, (operators, own): (usize, usize), to: f64, at: Instant) -> f64 {
        self.find(operators * operator::COUNT + own)
            .map_or(to, |index| self.0[index].1.ending(to).at(at))
    }

    /// Has a number go to a new value from an instant on, from where it is on its way or from its
    /// last value.
    fn turn(&mut self, number: usize, (at, pace): (Instant, Pace), [from, to]: [f64; 2]) {
        if let Some(index) = self.find(number) {
            self.0[index].1.turn(at, to, pace);
        } else if self.0.len() < self.0.capacity() {
            let mut way = Way::still(from);
            way.turn(at, to, pace);
            self.0.push((number, way));
        }
    }

    /// New values of a part's parameters at an instant, at which it gives `new` where it gave `old`
    /// before: each that differs goes on along a host's line, or is there where the line is none of
    /// the host's.
    pub fn follow(&mut self, (at, pace): (Instant, Pace), (old, new): (&Context<'_>, &Context<'_>)) {
        numbers((old, new), |place, [from, to]| {
            if same(from, to) || !goes(place, new.patch.operators.len()) {
                return;
            }
            if pace.hosted {
                self.turn(place, (at, pace), [from, to]);
            } else if let Some(index) = self.find(place) {
                self.0.swap_remove(index);
            }
        });
    }

    /// A whole patch of a part's of so many operators: its numbers are there, and the two tunes,
    /// which are no patch's, go on.
    pub fn leave(&mut self, operators: usize) {
        let others = operators * operator::COUNT;
        self.0.retain(|(place, _)| {
            [voice::MASTER_TUNE, voice::A4]
                .iter()
                .any(|&own| *place == others + own)
        });
    }

    /// Takes in those of a part that a voice does not have, each moved all along by how far the
    /// voice's own number lies from the part's.
    fn join(&mut self, own: &Context<'_>) {
        if !own.hosted.any() {
            return;
        }
        numbers((own, own), |place, [_, to]| {
            if let Some(index) = own.hosted.find(place)
                && self.find(place).is_none()
                && self.0.len() < self.0.capacity()
            {
                self.0.push((place, own.hosted.0[index].1.ending(to)));
            }
        });
    }
}

/// The numbers of a voice that are on their way to new values, with the patch as the voice has it
/// where it has come to.
#[derive(Debug)]
pub struct Lines {
    /// Each that is.
    paths: Paths,
    /// The patch where the voice has come to, and room for the next.
    there: [There; 2],
    /// How much each moves a sample from there on.
    slopes: Slopes,
}

/// A copy has the room of what it copies.
impl Clone for Lines {
    fn clone(&self) -> Self {
        Self {
            paths: self.paths.clone(),
            there: self.there.clone(),
            slopes: self.slopes.clone(),
        }
    }
}

/// A copy has the room of what it copies, so that it takes a patch of as many operators.
impl Clone for There {
    fn clone(&self) -> Self {
        let operators = copied(&self.patch.operators, self.patch.operators.capacity());
        let factors = copied(&self.patch.factors, self.patch.factors.capacity());
        Self {
            patch: CompiledPatch {
                operators,
                factors,
                ..self.patch.clone()
            },
            others: self.others,
            tuning: self.tuning.clone(),
        }
    }
}

impl Lines {
    /// None, and no room for any.
    pub(crate) const NONE: Self = Self {
        paths: Paths::NONE,
        there: [There::NONE; 2],
        slopes: Slopes {
            operators: Vec::new(),
            voice: [0.0; voice::COUNT],
            factors: Vec::new(),
            moved: Vec::new(),
        },
    };

    /// How much each moves a sample from where the voice has come to, and which have moved there.
    #[must_use]
    pub const fn slopes(&self) -> &Slopes {
        &self.slopes
    }

    /// None, with room for those of a voice of so many operators, or no memory for them.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        let edges = operators.checked_mul(operators)?;
        let there = || {
            Some(There {
                patch: CompiledPatch::empty(empty(operators)?, empty(edges)?),
                others: [0.0; 3],
                tuning: None,
            })
        };
        Some(Self {
            paths: Paths::new(operators)?,
            there: [there()?, there()?],
            slopes: Slopes {
                operators: filled(operators, [0.0; operator::COUNT])?,
                voice: [0.0; voice::COUNT],
                factors: filled(edges, 0.0)?,
                moved: filled(operators.checked_add(1)?, Moved::default())?,
            },
        })
    }

    /// Whether one is on its way.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.paths.any()
    }

    /// Lets go of them all, back to [`Lines::new`]'s.
    pub fn clear(&mut self) {
        let Self { paths, there, slopes } = self;
        paths.clear();
        for There { patch, others, tuning } in there {
            let mut operators = core::mem::take(&mut patch.operators);
            operators.clear();
            let mut factors = core::mem::take(&mut patch.factors);
            factors.clear();
            *patch = CompiledPatch::empty(operators, factors);
            *others = [0.0; 3];
            *tuning = None;
        }
        slopes.clear();
    }

    /// What the voice takes of its part where it has come to: its part's own, but for the numbers
    /// that are on their way.
    #[must_use]
    pub fn context<'c>(&'c self, part: &Context<'c>) -> Context<'c> {
        if self.any() {
            self.there[0].context(part, &self.slopes)
        } else {
            *part
        }
    }

    /// Gives the numbers of a voice new values at an instant to which it has come, at which its
    /// part gives it `new` where it gave it `old` before: each that differs goes to its new value
    /// from where it is, and the others go on; with no pace, of a voice that does not sound, all of
    /// them are there. A whole patch is there at once but for FB (MATH §9.1) and what goes along a
    /// host's lines, and leaves the tunes on their way.
    pub fn turn(&mut self, at: Instant, (old, new): (&Context<'_>, &Context<'_>), pace: Option<Pace>, whole: bool) {
        let count = new.patch.operators.len();
        let others = count * operator::COUNT;
        let stays = |place: usize| {
            let outside = [voice::FEEDBACK, voice::MASTER_TUNE, voice::A4];
            pace.is_some() && (!whole || outside.iter().any(|&own| place == others + own))
        };
        self.paths.0.retain(|&(place, _)| stays(place));
        if let Some(pace) = pace {
            numbers((old, new), |place, values @ [from, to]| {
                if !same(from, to) && goes(place, count) && stays(place) {
                    self.paths.turn(place, (at, pace), values);
                }
            });
            if whole {
                self.paths.join(new);
            }
        }
        self.arrive(at, new);
    }

    /// Those that a note takes with which it starts at an instant: its part's that go along a
    /// host's lines (MATH §0.8).
    pub fn start(&mut self, at: Instant, own: &Context<'_>) {
        self.clear();
        self.paths.join(own);
        if self.any() {
            self.arrive(at, own);
        }
    }

    /// Takes them to an instant with the patch to which they go from there on, that of before
    /// kept beside it.
    fn arrive(&mut self, at: Instant, new: &Context<'_>) {
        self.there.swap(0, 1);
        self.there[0].patch.copy_but_its_plan(new.patch);
        self.there[0].others = new.others();
        self.take(at, new);
    }

    /// What the voice took of its part before the last [`Lines::turn`], where one was on its way.
    #[must_use]
    pub fn before<'c>(&'c self, part: &Context<'c>) -> Context<'c> {
        self.there[1].context(part, &self.slopes)
    }

    /// Takes them to an instant, each to where its line has it there, and lets go of those that
    /// have come to their new values.
    pub fn take(&mut self, at: Instant, part: &Context<'_>) {
        let configuration = part.configuration;
        let Self { paths, there, slopes } = self;
        let There { patch, others, tuning } = &mut there[0];
        let count = patch.operators.len();
        slopes.clear();
        paths.0.retain(|(place, way)| {
            let (value, slope) = way.course(at, Quantum::GRAIN);
            // The two parts of a way may move against each other.
            let goes = way.goes(at, Quantum::GRAIN);
            let (k, n) = (place / operator::COUNT, place % operator::COUNT);
            if let Some(operator) = patch.operators.get_mut(k) {
                operator.set_number(n, value, configuration.fixed_detune);
                slopes.operators[k][n] = slope;
                slopes.moved[k].0 |= 1 << n;
            } else if let Some(edge) = place.checked_sub(factors(count)) {
                (patch.factors[edge], slopes.factors[edge]) = (value, slope);
            } else {
                let n = place - count * operator::COUNT;
                match n {
                    voice::NOTE_SHIFT => others[0] = value,
                    voice::MASTER_TUNE => others[1] = value,
                    voice::A4 => others[2] = value,
                    _ => patch.set_number(n, value),
                }
                slopes.voice[n] = slope;
                slopes.moved[count].0 |= 1 << n;
            }
            goes
        });
        let drifts = paths.find(count * operator::COUNT + voice::A4).is_some();
        *tuning = drifts.then(|| part.tuning.with_a4(others[2]));
    }

    /// The first place in a quantum after one at which a number comes to its new value, or
    /// another at the latest.
    #[must_use]
    pub fn end(&self, quantum: Quantum, (start, until): (f64, f64)) -> f64 {
        let ends = self.paths.0.iter().flat_map(|(_, way)| way.ends()).flatten();
        ends.map(|end| quantum.place(end))
            .filter(|&place| place > start)
            .fold(until, f64::at_most)
    }
}

impl There {
    /// One of no operators and no room.
    const NONE: Self = Self {
        patch: CompiledPatch::empty(Vec::new(), Vec::new()),
        others: [0.0; 3],
        tuning: None,
    };

    /// What a voice takes of its part with it.
    fn context<'c>(&'c self, part: &Context<'c>, slopes: &'c Slopes) -> Context<'c> {
        let [note_shift, master_tune, _] = self.others;
        Context {
            patch: &self.patch,
            note_shift,
            master_tune,
            tuning: self.tuning.as_ref().unwrap_or(part.tuning),
            slopes: Some(slopes),
            ..*part
        }
    }
}

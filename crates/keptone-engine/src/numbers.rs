// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The numbers of a voice's parameters, each on its scale (docs/MATH.md §0.8), in one order, by
//! which a new value of one of them finds what it moves: those of each operator, OP1's first,
//! and those that the voice has besides, its patch's, its part's function data's and note
//! shift, and the two tunes that every part has. And the lines on which they go to their new
//! values, [`Lines`]: a sounding voice keeps its own, since a note has the values with which it
//! starts at once.

use keptone_math::MinMax;
use keptone_math::room::{empty, filled};

use crate::binary64::same;
use crate::compile::CompiledPatch;
use crate::graph::evaluation::copied;
use crate::positions::{Way, movement};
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
    /// log₂ of A4's frequency in hertz.
    pub const A4: usize = 24;
    /// How many there are.
    pub const COUNT: usize = 25;
}

/// The operators' numbers that act on a sounding note at once so far, and the voice's: those of
/// the envelopes, of the pitch envelope, of the LFO's speed and delay and of the portamento, by
/// which a speed or a target changes and nothing jumps.
const fn goes(place: usize, operators: usize) -> bool {
    if place < operators * operator::COUNT {
        place % operator::COUNT > operator::RATE_SCALING
    } else {
        let place = place - operators * operator::COUNT;
        place >= voice::FEEDBACK && !matches!(place, voice::LFO_SPEED | voice::LFO_DELAY | voice::PORTAMENTO_TIME)
    }
}

/// How much each number of a voice moves a sample.
#[derive(Debug, Clone, PartialEq)]
pub struct Slopes {
    /// Its operators', by [`operator`]'s places.
    pub operators: Vec<[f64; operator::COUNT]>,
    /// Its others, by [`voice`]'s.
    pub voice: [f64; voice::COUNT],
    /// Which of each operator's have moved to where the voice has come to, and of its others
    /// last.
    moved: Vec<Moved>,
}

impl Slopes {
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
    /// The part's note shift, the master tune in octaves and log₂ of A4's frequency.
    others: [f64; 3],
    /// The part's tuning with A4 there, none where that is where the part has it.
    tuning: Option<Tuning>,
}

/// The numbers of a voice that are on their way to new values (MATH §0.8), each in a straight
/// line of its own.
#[derive(Debug)]
pub struct Lines {
    /// Each that is, by its place, those of the operators first, and its way.
    ways: Vec<(usize, Way)>,
    /// The patch where the voice has come to, and room for the next.
    there: [There; 2],
    /// How much each moves a sample from there on.
    slopes: Slopes,
}

/// A copy has the room of what it copies, so that it takes as many numbers on their way.
impl Clone for Lines {
    fn clone(&self) -> Self {
        Self {
            ways: copied(&self.ways, self.ways.capacity()),
            there: self.there.clone(),
            slopes: self.slopes.clone(),
        }
    }
}

/// A copy has the room of what it copies, so that it takes a patch of as many operators.
impl Clone for There {
    fn clone(&self) -> Self {
        let operators = copied(&self.patch.operators, self.patch.operators.capacity());
        Self {
            patch: CompiledPatch {
                operators,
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
        ways: Vec::new(),
        there: [There::NONE; 2],
        slopes: Slopes {
            operators: Vec::new(),
            voice: [0.0; voice::COUNT],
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
        let there = || {
            Some(There {
                patch: CompiledPatch::empty(empty(operators)?),
                others: [0.0; 3],
                tuning: None,
            })
        };
        let count = operators.checked_mul(operator::COUNT)?.checked_add(voice::COUNT)?;
        Some(Self {
            ways: empty(count)?,
            there: [there()?, there()?],
            slopes: Slopes {
                operators: filled(operators, [0.0; operator::COUNT])?,
                voice: [0.0; voice::COUNT],
                moved: filled(operators.checked_add(1)?, Moved::default())?,
            },
        })
    }

    /// Whether one is on its way.
    #[must_use]
    pub const fn any(&self) -> bool {
        !self.ways.is_empty()
    }

    /// Lets go of them all, back to [`Lines::new`]'s.
    pub fn clear(&mut self) {
        let Self { ways, there, slopes } = self;
        ways.clear();
        for There { patch, others, tuning } in there {
            let mut operators = core::mem::take(&mut patch.operators);
            operators.clear();
            *patch = CompiledPatch::empty(operators);
            *others = [0.0; 3];
            *tuning = None;
        }
        slopes.operators.fill([0.0; operator::COUNT]);
        slopes.voice = [0.0; voice::COUNT];
        slopes.moved.fill(Moved::default());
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
    /// in a line of so many samples from where it is, and the others go on; in none all of them are
    /// there at once. A whole patch is there at once but for FB (MATH §9.1), and leaves the tunes on
    /// their way.
    pub fn turn(&mut self, at: Instant, (old, new): (&Context<'_>, &Context<'_>), length: f64, whole: bool) {
        let others = new.patch.operators.len() * operator::COUNT;
        let stays = |place: usize| {
            let outside = [voice::FEEDBACK, voice::MASTER_TUNE, voice::A4];
            length > 0.0 && (!whole || outside.iter().any(|&own| place == others + own))
        };
        self.ways.retain(|&(place, _)| stays(place));
        self.there.swap(0, 1);
        let count = new.patch.operators.len();
        let Self { ways, there, .. } = self;
        let mut turn = |place: usize, from: f64, to: f64| {
            if same(from, to) || !goes(place, count) || !stays(place) {
                return;
            }
            let known = ways.iter().position(|(own, _)| *own == place);
            if let Some((_, way)) = known.and_then(|index| ways.get_mut(index)) {
                way.turn(at, to, length);
            } else if ways.len() < ways.capacity() {
                let mut way = Way::still(from);
                way.turn(at, to, length);
                ways.push((place, way));
            }
        };
        for (k, (from, to)) in old.patch.operators.iter().zip(&new.patch.operators).enumerate() {
            for (n, (from, to)) in from.numbers().into_iter().zip(to.numbers()).enumerate() {
                turn(k * operator::COUNT + n, from, to);
            }
        }
        let numbers = [old, new].map(|context| context.patch.numbers(context.others()));
        for (n, (from, to)) in numbers[0].into_iter().zip(numbers[1]).enumerate() {
            turn(count * operator::COUNT + n, from, to);
        }
        there[0].patch.copy_but_its_plan(new.patch);
        there[0].others = new.others();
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
        let length = movement(configuration);
        let Self { ways, there, slopes } = self;
        let there = &mut there[0];
        let count = there.patch.operators.len();
        let mut numbers = there.patch.numbers(there.others);
        slopes.operators.fill([0.0; operator::COUNT]);
        slopes.voice = [0.0; voice::COUNT];
        slopes.moved.fill(Moved::default());
        ways.retain(|(place, way)| {
            let (value, slope) = way.course(at, length, Quantum::GRAIN);
            let (k, n) = (place / operator::COUNT, place % operator::COUNT);
            if k < count {
                let operator = &mut there.patch.operators[k];
                let mut own = operator.numbers();
                own[n] = value;
                operator.set_numbers(&own, configuration.fixed_detune);
                slopes.operators[k][n] = slope;
                slopes.moved[k].0 |= 1 << n;
            } else {
                let n = place - count * operator::COUNT;
                numbers[n] = value;
                slopes.voice[n] = slope;
                slopes.moved[count].0 |= 1 << n;
            }
            slope != 0.0
        });
        there.patch.set_numbers(&numbers);
        there.others = [voice::NOTE_SHIFT, voice::MASTER_TUNE, voice::A4].map(|n| numbers[n]);
        let drifts = slopes.voice[voice::A4] != 0.0;
        there.tuning = drifts.then(|| part.tuning.with_a4(numbers[voice::A4]));
    }

    /// The first place in a quantum after one at which a number comes to its new value, or
    /// another at the latest.
    #[must_use]
    pub fn end(&self, quantum: Quantum, (start, until): (f64, f64), length: f64) -> f64 {
        let ends = self.ways.iter().filter_map(|(_, way)| way.end(length));
        ends.map(|end| quantum.place(end))
            .filter(|&place| place > start)
            .fold(until, f64::at_most)
    }
}

impl There {
    /// One of no operators and no room.
    const NONE: Self = Self {
        patch: CompiledPatch::empty(Vec::new()),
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

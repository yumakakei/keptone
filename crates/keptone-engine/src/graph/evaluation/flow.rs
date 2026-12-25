// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The feedback's lag over a stretch of time (docs/MATH.md §9.5, §9.6): what each lagging loop
//! feeds back follows τẎ = −Y + y, y the loop's output, which itself takes Y. Every operator on
//! such a loop, and every one that a loop hears, is an analytic function of the time over the
//! stretch, so that from Y at an instant each function's power series there follows, term by
//! term, to the 24th; a step goes as far as the last terms allow, and Y at its end starts the
//! next. The steps' series are what a panel's nodes take of these operators.

use core::f64::consts::TAU;

use keptone_math::panel::{self, COUNT, Values};
use keptone_math::room::{empty, filled};
use keptone_math::series::{ORDER, Series};
use keptone_math::{MinMax, exp2, log2, sin_cos2pi};

use super::panels::{Feeding, Stretch};
use super::{Loop, Plan, Stage};
use crate::binary64::finite;
use crate::feedback::{self, Fed};

/// The terms of a power series from the constant up, with zeros after the 24th to a whole count
/// of fours.
type Terms = [f64; ORDER + 4];

/// The terms the other way round, the n-th at 24 − n.
type Backward = [f64; ORDER + 1];

/// The steps that are kept at once: a panel that would take more is cut where they end.
pub(super) const STEPS: usize = 64;

/// How small a step leaves the last two terms of each output, of the operator's gain: 2⁻⁵⁶.
const GOAL: f64 = f64::from_bits((1023 - 56) << 52);

/// How many times its length a step's series may be trusted off the real line: its terms, 2⁻⁵⁶ at
/// a step's length, are as large as the gain at 5.04 times that, where it no longer converges.
const TRUSTED: f64 = 4.0;

/// 1/n for n from 1 to 25, and 0 for 0.
const INVERSES: [f64; ORDER + 2] = {
    let mut inverses = [0.0; ORDER + 2];
    let (mut n, mut whole) = (1, 1.0);
    while n < ORDER + 2 {
        inverses[n] = 1.0 / whole;
        whole += 1.0;
        n += 1;
    }
    inverses
};

/// n for n from 0 to 25.
const WHOLE: [f64; ORDER + 2] = {
    let mut numbers = [0.0; ORDER + 2];
    let mut n = 1;
    while n < ORDER + 2 {
        numbers[n] = numbers[n - 1] + 1.0;
        n += 1;
    }
    numbers
};

/// Σ aⱼbₙ₋ⱼ for j from 1 to n, b given the other way round, in four sums side by side.
#[inline]
fn folded(a: &Terms, b: &Backward, n: usize) -> f64 {
    let (a, b) = (&a[1..=n], &b[ORDER - n + 1..]);
    let ((a, a_left), (b, b_left)) = (a.as_chunks::<4>(), b.as_chunks::<4>());
    let mut sums = [0.0_f64; 4];
    for (a, b) in a.iter().zip(b) {
        for (sum, (a, b)) in sums.iter_mut().zip(a.iter().zip(b)) {
            *sum = a.mul_add(*b, *sum);
        }
    }
    let sum = (sums[0] + sums[1]) + (sums[2] + sums[3]);
    a_left.iter().zip(b_left).fold(sum, |sum, (a, b)| a.mul_add(*b, sum))
}

/// A function's terms about an instant, in a unit of time of the step's.
#[derive(Debug, Clone, Copy)]
struct Local {
    /// The terms.
    terms: Backward,
    /// How many there are from the constant on.
    count: usize,
}

impl Local {
    /// Those of a stretch's series about a place s of it, a unit of time a share of its half
    /// length.
    fn about(series: &Series, s: f64, share: f64) -> Self {
        let given = series.terms();
        let count = given.len();
        let mut terms = [0.0; ORDER + 1];
        terms[..count].copy_from_slice(given);
        for first in 0..count.saturating_sub(1) {
            for k in (first..count - 1).rev() {
                terms[k] = terms[k + 1].mul_add(s, terms[k]);
            }
        }
        let mut power = 1.0;
        for term in &mut terms[..count] {
            *term *= power;
            power *= share;
        }
        Self { terms, count }
    }

    /// The n-th term of its product with a function whose terms are given by their number.
    fn times(&self, n: usize, other: impl Fn(usize) -> f64) -> f64 {
        let last = n.min(self.count - 1);
        (0..=last)
            .rev()
            .fold(0.0, |sum: f64, j| self.terms[j].mul_add(other(n - j), sum))
    }
}

/// What a step works out of an operator.
#[derive(Debug, Clone, Copy)]
struct Working {
    /// 2πn times the n-th term of its whole phase.
    slopes: Terms,
    /// Its sine's terms.
    sines: Backward,
    /// Its cosine's.
    cosines: Backward,
    /// Its own phase's terms.
    turns: Local,
    /// Its gain's.
    gain: Local,
    /// Its output's.
    output: Terms,
    /// How much its output's constant term, or a term on its way, goes with a loop's.
    share: f64,
}

impl Working {
    const NONE: Self = {
        let local = Local {
            terms: [0.0; ORDER + 1],
            count: 1,
        };
        Self {
            slopes: [0.0; ORDER + 4],
            sines: [0.0; ORDER + 1],
            cosines: [0.0; ORDER + 1],
            turns: local,
            gain: local,
            output: [0.0; ORDER + 4],
            share: 0.0,
        }
    };

    /// The constant terms, from the phase.
    fn start(&mut self, turns: f64) -> f64 {
        let (sine, cosine) = sin_cos2pi(turns);
        (self.sines[ORDER], self.cosines[ORDER]) = (sine, cosine);
        self.output[0] = finite(self.gain.terms[0] * sine);
        self.output[0]
    }

    /// The n-th terms, n from 1 on, from the phase's.
    fn go_on(&mut self, n: usize, turns: f64) {
        self.slopes[n] = TAU * WHOLE[n] * turns;
        let sine = folded(&self.slopes, &self.cosines, n) * INVERSES[n];
        let cosine = -folded(&self.slopes, &self.sines, n) * INVERSES[n];
        (self.sines[ORDER - n], self.cosines[ORDER - n]) = (sine, cosine);
        self.output[n] = self.gain.times(n, |j| self.sines[ORDER - j]);
    }

    /// What more of the n-th term of its phase does to its n-th terms, and gives its output's.
    fn shift(&mut self, n: usize, turns: f64) -> f64 {
        let angle = TAU * turns;
        self.slopes[n] += WHOLE[n] * angle;
        self.sines[ORDER - n] += angle * self.cosines[ORDER];
        self.cosines[ORDER - n] -= angle * self.sines[ORDER];
        let more = self.gain.terms[0] * (angle * self.cosines[ORDER]);
        self.output[n] += more;
        more
    }
}

/// A step of a flow.
#[derive(Debug, Clone, Copy)]
struct Step {
    /// Its start, in samples from the stretch's.
    start: f64,
    /// Its end.
    end: f64,
    /// How far from its start its series may be trusted off the real line, in samples: a share of
    /// the distance at which its last terms would be as large as the gains.
    reach: f64,
}

/// The steps of a stretch's lagging loops, those that the panel on its way needs, and what they
/// are worked out on.
#[derive(Debug, Clone)]
pub struct Flow {
    /// The steps, in their order.
    steps: Vec<Step>,
    /// Their outputs' terms, every operator's at each step.
    outputs: Vec<Terms>,
    /// Each operator's working terms.
    working: Vec<Working>,
    /// What each loop feeds back late at the last step's end, by the operator that it enters.
    lagged: Vec<f64>,
    /// Each loop's output there, from which its delay-free part is looked for.
    given: Vec<f64>,
    /// Each operator's output there.
    last: Vec<f64>,
    /// The terms of what each loop feeds back, by the same.
    returned: Vec<Terms>,
    /// A unit of time in samples: one, or the lag where it is shorter.
    unit: f64,
}

impl Flow {
    /// Room for so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            steps: empty(STEPS)?,
            outputs: filled(operators.checked_mul(STEPS)?, [0.0; ORDER + 4])?,
            working: filled(operators, Working::NONE)?,
            lagged: filled(operators, 0.0)?,
            given: filled(operators, 0.0)?,
            last: filled(operators, 0.0)?,
            returned: filled(operators, [0.0; ORDER + 4])?,
            unit: 1.0,
        })
    }

    /// Begins a stretch from what each loop feeds back late at its start, by the operator that it
    /// enters, and from its output there.
    pub(super) fn begin(&mut self, lagged: &[f64], given: &[f64], lag: f64) {
        self.steps.clear();
        let count = self.lagged.len().min(lagged.len()).min(given.len());
        self.lagged[..count].copy_from_slice(&lagged[..count]);
        self.given[..count].copy_from_slice(&given[..count]);
        self.unit = lag.at_most(1.0);
    }

    /// What a loop feeds back late at the last step's end, by the operator that it enters, and its
    /// output there, by the one that it leaves.
    pub(super) fn ends(&self, entered: usize, left: usize) -> (f64, f64) {
        (self.lagged[entered], self.last[left])
    }

    /// An operator's output at the last step's end.
    pub(super) fn last(&self, k: usize) -> f64 {
        self.last[k]
    }

    /// Where its steps end, in samples from the stretch's start, none before the first.
    pub(super) fn reached(&self) -> Option<f64> {
        self.steps.last().map(|step| step.end)
    }

    /// Whether it holds as many steps as it has room for.
    pub(super) fn is_full(&self) -> bool {
        self.steps.len() >= STEPS
    }

    /// Lets go of the steps that end at or before a place in the stretch.
    pub(super) fn forget(&mut self, before: f64) {
        let gone = self.steps.partition_point(|step| step.end <= before);
        if gone > 0 {
            let operators = self.working.len();
            self.steps.drain(..gone);
            let kept = self.steps.len() * operators;
            self.outputs.copy_within(gone * operators..gone * operators + kept, 0);
        }
    }

    /// Takes a step from the last one's end, up to the stretch's end at most.
    pub(super) fn step(&mut self, plan: &Plan, stretch: &Stretch<'_>, flowing: &[bool]) {
        let start = self.reached().unwrap_or(0.0);
        let left = 2.0 * stretch.half - start;
        self.expand(plan, stretch, flowing, start);
        // As far as the last two terms of every output allow.
        let mut furthest = f64::INFINITY;
        for (working, flows) in self.working.iter().zip(flowing) {
            if *flows {
                let size = GOAL * working.gain.terms[0].abs();
                for n in [ORDER - 1, ORDER] {
                    let term = working.output[n].abs();
                    if term > 0.0 && size > 0.0 {
                        furthest = furthest.at_most(exp2(log2(size / term) * INVERSES[n]));
                    }
                }
            }
        }
        let length = furthest * self.unit;
        let end = if length < left {
            start + length
        } else {
            2.0 * stretch.half
        };
        let share = (end - start) / self.unit;
        for stage in &plan.stages {
            if let Stage::Feedback(stage) = stage
                && flowing[stage.to]
            {
                self.lagged[stage.to] = finite(horner(&self.returned[stage.to], share));
                self.given[stage.to] = finite(horner(&self.working[stage.from].output, share));
            }
        }
        let first = self.steps.len() * self.working.len();
        let kept = self.outputs[first..].iter_mut().zip(&mut self.last);
        for ((kept, last), (working, flows)) in kept.zip(self.working.iter().zip(flowing)) {
            if *flows {
                *kept = working.output;
                *last = finite(horner(&working.output, share));
            }
        }
        self.steps.push(Step {
            start,
            end,
            reach: TRUSTED * length,
        });
    }

    /// The terms of every flowing operator's output about a place in the stretch.
    fn expand(&mut self, plan: &Plan, stretch: &Stretch<'_>, flowing: &[bool], start: f64) {
        let (s, share) = (start / stretch.half - 1.0, self.unit / stretch.half);
        for (k, (working, flows)) in self.working.iter_mut().zip(flowing).enumerate() {
            if *flows {
                let signal = &stretch.signals[k];
                working.gain = Local::about(&signal.gain, s, share);
                working.turns = Local::about(&signal.turns.bend, s, share);
                working.turns.terms[0] += signal.turns.along(start);
                working.turns.terms[1] += signal.turns.speed.0 * self.unit;
                working.turns.count = working.turns.count.max(2);
                working.slopes = [0.0; ORDER + 4];
                working.output = [0.0; ORDER + 4];
            }
        }
        let lag = stretch.lag / self.unit;
        for n in 0..=ORDER {
            for stage in &plan.stages {
                match stage {
                    Stage::Operator(k) if flowing[*k] => {
                        let turns = self.own(*k, n) + self.heard(plan, *k, n);
                        self.take(*k, n, turns);
                    }
                    Stage::Feedback(stage) if flowing[stage.to] => {
                        self.close(plan, stage, &stretch.feedings[stage.to], (n, s, share));
                        let given = self.working[stage.from].output[n];
                        let returned = &mut self.returned[stage.to];
                        if n == 0 {
                            *returned = [0.0; ORDER + 4];
                            returned[0] = self.lagged[stage.to];
                        }
                        if n < ORDER {
                            returned[n + 1] = finite((given - returned[n]) * INVERSES[n + 1] / lag);
                        }
                    }
                    Stage::Operator(_) | Stage::Feedback(_) | Stage::Silent(_) => {}
                }
            }
        }
    }

    /// The n-th term of an operator's own phase.
    fn own(&self, k: usize, n: usize) -> f64 {
        let turns = &self.working[k].turns;
        if n < turns.count { turns.terms[n] } else { 0.0 }
    }

    /// The n-th term of what an operator's modulators give it but for a feedback edge's.
    fn heard(&self, plan: &Plan, k: usize, n: usize) -> f64 {
        plan.modulators(k)
            .fold(0.0, |sum, from| sum + self.working[from].output[n])
    }

    /// An operator's n-th terms from its whole phase's.
    fn take(&mut self, k: usize, n: usize, turns: f64) {
        if n == 0 {
            self.working[k].start(turns);
        } else {
            self.working[k].go_on(n, turns);
        }
    }

    /// The n-th terms of a loop's operators. What it feeds back of its own output at once takes
    /// that output's n-th term, which the loop's own slope at the instant gives.
    fn close(&mut self, plan: &Plan, stage: &Loop, feeding: &Feeding, (n, s, share): (usize, f64, f64)) {
        let (at_once, late) = (
            Local::about(&feeding.at_once, s, share),
            Local::about(&feeding.lagged, s, share),
        );
        if n == 0 {
            self.solve(plan, stage, at_once.terms[0], late.terms[0] * self.lagged[stage.to]);
            return;
        }
        // Without its own n-th term first, and then with what that makes.
        let returned = &self.returned[stage.to];
        let back = late.times(n, |j| returned[j]);
        let output = &self.working[stage.from].output;
        let back = back + at_once.times(n, |j| if j == n { 0.0 } else { output[j] });
        self.pass(plan, stage, back, n);
        let first = at_once.terms[0];
        if first != 0.0 {
            let slope = self.slope(plan, stage);
            let given = self.working[stage.from].output[n] / (1.0 - slope * first);
            self.shift(plan, stage, first * given, n);
        }
    }

    /// The constant terms of a loop's operators, so many turns a unit of its output fed back at
    /// once and so many turns beside.
    fn solve(&mut self, plan: &Plan, stage: &Loop, first: f64, back: f64) {
        if first == 0.0 {
            self.pass(plan, stage, back, 0);
            return;
        }
        let bound = self.working[stage.from].gain.terms[0].abs();
        let start = self.given[stage.to].clamp(-bound, bound);
        let own = self.own(stage.to, 0) + back;
        let solved = feedback::fixed_point(start, bound, first, |given| {
            self.pass(plan, stage, first.mul_add(given, back), 0);
            Fed {
                turns: first.mul_add(given, own),
                value: self.working[stage.from].output[0],
                slope: finite(self.slope(plan, stage) * first),
            }
        });
        self.pass(plan, stage, first.mul_add(solved, back), 0);
    }

    /// The loop's operators' n-th terms in their order, so many turns fed back to the one that it
    /// enters.
    fn pass(&mut self, plan: &Plan, stage: &Loop, back: f64, n: usize) {
        for &k in plan.order(stage) {
            let turns = self.own(k, n) + self.heard(plan, k, n) + if k == stage.to { back } else { 0.0 };
            self.take(k, n, turns);
        }
    }

    /// The slope of the loop's output in the phase of the operator that it enters, at the instant.
    fn slope(&mut self, plan: &Plan, stage: &Loop) -> f64 {
        self.along(plan, stage, 1.0, |working, turns| {
            finite(TAU * working.gain.terms[0] * working.cosines[ORDER] * turns)
        });
        self.working[stage.from].share
    }

    /// Adds so much to the n-th term of the phase of the operator that a loop enters, and what
    /// follows to the others'.
    fn shift(&mut self, plan: &Plan, stage: &Loop, turns: f64, n: usize) {
        self.along(plan, stage, turns, |working, turns| working.shift(n, turns));
    }

    /// Takes something through a loop from the phase of the operator that it enters: what each
    /// operator's output makes of what comes to its phase, in their order.
    fn along(&mut self, plan: &Plan, stage: &Loop, first: f64, makes: impl Fn(&mut Working, f64) -> f64) {
        let order = plan.order(stage);
        for &k in order {
            self.working[k].share = 0.0;
        }
        for &k in order {
            let entered = if k == stage.to { first } else { 0.0 };
            let heard = plan.modulators(k).filter(|from| order.contains(from));
            let turns = heard.fold(entered, |sum, from| sum + self.working[from].share);
            let share = makes(&mut self.working[k], turns);
            self.working[k].share = share;
        }
    }

    /// A flowing operator's output at the nodes of a panel that starts at a place in the stretch
    /// and is so long, all of it within the steps kept.
    pub(super) fn at_nodes(&self, k: usize, (start, length): (f64, f64), out: &mut Values) {
        let (nodes, rests) = (panel::nodes(), panel::rests());
        let mut from = 0;
        for (step, terms) in self.steps.iter().zip(self.of(k)) {
            // Each node from the step's start, so that it rounds as the step is long.
            let before = start - step.start;
            let within = |node: &f64| length.mul_add(*node, start) <= step.end;
            let to = from + nodes[from..].partition_point(within);
            for ((value, node), rest) in out[from..to].iter_mut().zip(&nodes[from..to]).zip(&rests[from..to]) {
                let gone = length.mul_add(*node, length.mul_add(*rest, before));
                *value = horner(terms, gone / self.unit);
            }
            from = to;
        }
        for value in &mut out[from..COUNT] {
            *value = 0.0;
        }
    }

    /// An operator's terms at each step.
    fn of(&self, k: usize) -> impl Iterator<Item = &Terms> {
        self.outputs.iter().skip(k).step_by(self.working.len().max(1))
    }

    /// How large the imaginary part of a flowing operator's output, and its size, are above a
    /// part of the stretch, at heights that `height` gives for places in it: at the start and at
    /// the middle of each step's part of it.
    pub(super) fn above(&self, k: usize, (from, to): (f64, f64), height: impl Fn(f64) -> f64) -> (f64, f64) {
        let (mut imaginary, mut size) = (0.0_f64, 0.0_f64);
        for (step, terms) in self.steps.iter().zip(self.of(k)) {
            let (start, end) = (step.start.at_least(from), step.end.at_most(to));
            if start > end {
                continue;
            }
            for place in [start, f64::midpoint(start, end)] {
                let (gone, up) = (place - step.start, height(place));
                if gone + up > step.reach {
                    return (f64::INFINITY, f64::INFINITY);
                }
                let (x, y) = (gone / self.unit, up / self.unit);
                let (mut re, mut im) = (0.0_f64, 0.0_f64);
                for term in terms[..=ORDER].iter().rev() {
                    (re, im) = (x.mul_add(re, (-y).mul_add(im, *term)), x.mul_add(im, y * re));
                }
                imaginary = imaginary.at_least(im.abs());
                size = size.at_least(re.abs() + im.abs());
            }
        }
        (imaginary, size)
    }
}

/// A series' value at a place, by Horner's rule.
fn horner(terms: &Terms, x: f64) -> f64 {
    terms[..=ORDER]
        .iter()
        .rev()
        .fold(0.0, |sum: f64, term| sum.mul_add(x, *term))
}
